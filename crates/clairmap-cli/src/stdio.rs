//! 标准输入与进度的可注入抽象（`--text -` 读标准输入、导入进度在 stderr 单行刷新；PLT-018、NTE-001）。
//!
//! 与 [`crate::confirm::Console`] 同风格：真实实现读写进程的标准流，测试用脚本化的实现，不依赖测试进程的 stdin 与 stderr。
//! 两个抽象分开是因为职责不同：`Console` 管“向用户提问并等回答”，这里管“把输入读进来”与“把进度刷出去”。
//!
//! - [`Io::read_stdin`]：有界读取（`clairmap_core::text::read_limited`），读到上限加一个字节就停，`yes | clairmap note add --text -`
//!   不会读爆内存；返回的缓冲 `Zeroizing`；
//! - [`Io::read_stdin_line`]：有界读一行（`password add --stdin`），读到换行或上限加一个字节就停；返回的缓冲 `Zeroizing`；
//! - [`Io::painter`]：只有 stderr 是终端时才有（管道、重定向与测试里没有），进度与提示才会刷到屏幕上；
//! - [`Painter`]：单行刷新用回车符回到行首、补空格盖掉上一次更长的内容，不用 ANSI 转义序列（旧版 Windows 控制台默认不支持），
//!   超长的行截断，免得折行后刷新留下残影。

use std::io::{IsTerminal, Write};
use std::sync::{Arc, Mutex, PoisonError};

use clairmap_core::text::{ReadLimitedError, Zeroizing, read_limited};
use clairmap_platform::interrupt::Interrupt;

use crate::help::display_width;

/// 进度行的最大显示宽度（列）：多数终端至少 80 列，留出余量。
const MAX_LINE_WIDTH: usize = 78;

/// 把进度刷到屏幕上。实现必须 `Send + Sync`：进度回调在导入的提交线程里调用。
pub(crate) trait Painter: Send + Sync {
    /// 刷新当前这一行（不换行）：下一次刷新或 [`Painter::line`] 会把它盖掉。
    fn refresh(&self, text: &str);
    /// 写一整行（先清掉刷新行，写完换行）。
    fn line(&self, text: &str);
    /// 收尾：清掉刷新行，之后的输出从行首开始。
    fn finish(&self);
}

/// 命令行与标准输入、进度显示之间的通道。
pub(crate) trait Io {
    fn stdin_is_terminal(&self) -> bool {
        false
    }

    fn stderr_is_terminal(&self) -> bool {
        false
    }

    /// 有界地读完标准输入（至多 `max` 字节）；超过上限返回 [`ReadLimitedError::TooLarge`]，不读完整个输入。
    fn read_stdin(&self, max: usize) -> Result<Zeroizing<Vec<u8>>, ReadLimitedError>;

    /// 有界地读标准输入的一行：读到换行（含）或至多 `max + 1` 字节就停；一个字节都没有读到（输入结束）为 `None`。
    /// 超过上限返回 [`ReadLimitedError::TooLarge`]，不读完整个输入。读到的字节含行尾的换行，由调用方处理。
    fn read_stdin_line(&self, max: usize) -> Result<Option<Zeroizing<Vec<u8>>>, ReadLimitedError>;

    /// 进度显示：stderr 是终端时才有，否则 `None`（管道里不刷屏）。
    fn painter(&self) -> Option<Arc<dyn Painter>>;

    /// 安装 Ctrl-C 的处理并返回中断源（第一次 Ctrl-C 只置标志，第二次立即以 130 退出，见
    /// `clairmap_platform::interrupt`）。只在支持中断的命令执行前调用；装不上时为 `None`，Ctrl-C 保持直接结束进程。
    fn interrupt(&self) -> Option<Interrupt>;

    /// 写一条已校验的问答预览。终态仍由通用输出层写出。
    fn write_preview(&self, _text: &str) -> std::io::Result<()> {
        Ok(())
    }
}

/// 真实的标准流。
pub(crate) struct StdIo;

impl Io for StdIo {
    fn stdin_is_terminal(&self) -> bool {
        std::io::stdin().is_terminal()
    }

    fn stderr_is_terminal(&self) -> bool {
        std::io::stderr().is_terminal()
    }

    fn read_stdin(&self, max: usize) -> Result<Zeroizing<Vec<u8>>, ReadLimitedError> {
        read_limited(std::io::stdin().lock(), max)
    }

    fn read_stdin_line(&self, max: usize) -> Result<Option<Zeroizing<Vec<u8>>>, ReadLimitedError> {
        use std::io::{BufRead, Read as _};
        let mut buffer: Zeroizing<Vec<u8>> = Zeroizing::new(Vec::new());
        let mut limited = std::io::stdin().lock().take(max as u64 + 1);
        match limited.read_until(b'\n', &mut buffer) {
            Ok(0) => Ok(None),
            Ok(_) if buffer.len() > max => Err(ReadLimitedError::TooLarge { max }),
            Ok(_) => Ok(Some(buffer)),
            Err(error) => Err(ReadLimitedError::Io { kind: error.kind() }),
        }
    }

    fn painter(&self) -> Option<Arc<dyn Painter>> {
        self.stderr_is_terminal()
            .then(|| Arc::new(StderrPainter::default()) as Arc<dyn Painter>)
    }

    fn interrupt(&self) -> Option<Interrupt> {
        clairmap_platform::interrupt::install().ok()
    }

    fn write_preview(&self, text: &str) -> std::io::Result<()> {
        let mut out = std::io::stdout().lock();
        out.write_all(text.as_bytes())?;
        out.flush()
    }
}

/// 在 stderr 上单行刷新。
#[derive(Default)]
struct StderrPainter {
    /// 当前刷新行的显示宽度（列）；0 表示光标在行首。
    width: Mutex<usize>,
}

impl StderrPainter {
    fn width(&self) -> std::sync::MutexGuard<'_, usize> {
        self.width.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 盖掉当前刷新行，光标回到行首。
    fn erase(out: &mut impl Write, width: &mut usize) {
        if *width > 0 {
            let _ = write!(out, "\r{}\r", " ".repeat(*width));
            *width = 0;
        }
    }
}

impl Painter for StderrPainter {
    fn refresh(&self, text: &str) {
        let shown = clip(text);
        let columns = display_width(&shown);
        let mut width = self.width();
        let mut err = std::io::stderr().lock();
        let pad = width.saturating_sub(columns);
        let _ = write!(err, "\r{shown}{}", " ".repeat(pad));
        let _ = err.flush();
        // 记下可见内容的宽度：后面补的空格是空白，下一次刷新与收尾只需要盖到这里。
        *width = columns;
    }

    fn line(&self, text: &str) {
        let mut width = self.width();
        let mut err = std::io::stderr().lock();
        Self::erase(&mut err, &mut width);
        let _ = writeln!(err, "{text}");
        let _ = err.flush();
    }

    fn finish(&self) {
        let mut width = self.width();
        let mut err = std::io::stderr().lock();
        Self::erase(&mut err, &mut width);
        let _ = err.flush();
    }
}

/// 超过 [`MAX_LINE_WIDTH`] 列的行截断，末尾加省略号。
fn clip(text: &str) -> String {
    if display_width(text) <= MAX_LINE_WIDTH {
        return text.to_string();
    }
    let mut out = String::new();
    let mut columns = 0;
    for c in text.chars() {
        let step = display_width(c.encode_utf8(&mut [0; 4]));
        if columns + step > MAX_LINE_WIDTH - 1 {
            break;
        }
        out.push(c);
        columns += step;
    }
    out.push('…');
    out
}

#[cfg(test)]
pub(crate) mod fake {
    //! 测试用的脚本化标准输入与进度。

    use std::cell::{Cell, RefCell};
    use std::io::Read;
    use std::sync::{Arc, Mutex, PoisonError};

    use clairmap_core::text::{ReadLimitedError, Zeroizing, read_limited};
    use clairmap_platform::interrupt::Interrupt;

    use super::{Io, Painter};

    /// 记录刷出的内容的画笔：每次 `refresh` 与 `line` 各记一项，`finish` 记一个空串。
    #[derive(Default)]
    pub(crate) struct RecordingPainter {
        /// 按时间顺序的记录：`(种类, 文本)`，种类为 `refresh`、`line`、`finish`。
        pub(crate) events: Mutex<Vec<(&'static str, String)>>,
    }

    impl RecordingPainter {
        pub(crate) fn events(&self) -> Vec<(&'static str, String)> {
            self.events
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
        }

        /// 某一种记录的全部文本。
        pub(crate) fn texts(&self, kind: &str) -> Vec<String> {
            self.events()
                .into_iter()
                .filter(|(found, _)| *found == kind)
                .map(|(_, text)| text)
                .collect()
        }

        fn push(&self, kind: &'static str, text: &str) {
            self.events
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((kind, text.to_string()));
        }
    }

    impl Painter for RecordingPainter {
        fn refresh(&self, text: &str) {
            self.push("refresh", text);
        }

        fn line(&self, text: &str) {
            self.push("line", text);
        }

        fn finish(&self) {
            self.push("finish", "");
        }
    }

    /// 可配置标准输入内容、是否有进度画笔与中断源。缺省：标准输入是空的，没有画笔；中断源是一个没有置起的手动中断源
    /// （不装真的信号处理），记下命令要求安装的次数。
    #[derive(Default)]
    pub(crate) struct ScriptedIo {
        stdin: RefCell<Option<Box<dyn Read>>>,
        painter: Option<Arc<RecordingPainter>>,
        interrupt: Option<Interrupt>,
        interrupt_installs: Cell<usize>,
    }

    impl ScriptedIo {
        /// 标准输入是这些字节。
        pub(crate) fn with_stdin(bytes: &[u8]) -> Self {
            Self::with_reader(std::io::Cursor::new(bytes.to_vec()))
        }

        /// 标准输入是任意读取器（如无限读取器，检验有界读取）。
        pub(crate) fn with_reader(reader: impl Read + 'static) -> Self {
            Self {
                stdin: RefCell::new(Some(Box::new(reader))),
                ..Self::default()
            }
        }

        /// 中断已经要求过（模拟命令开始前用户就按了一次 Ctrl-C）。
        pub(crate) fn with_interrupt_requested(mut self) -> Self {
            let interrupt = Interrupt::manual();
            interrupt.request();
            self.interrupt = Some(interrupt);
            self
        }

        /// 命令要求安装中断处理的次数。
        pub(crate) fn interrupt_installs(&self) -> usize {
            self.interrupt_installs.get()
        }

        /// 有进度画笔（模拟 stderr 是终端），返回它以便检查。
        pub(crate) fn with_painter(mut self) -> (Self, Arc<RecordingPainter>) {
            let painter = Arc::new(RecordingPainter::default());
            self.painter = Some(Arc::clone(&painter));
            (self, painter)
        }
    }

    impl Io for ScriptedIo {
        fn read_stdin(&self, max: usize) -> Result<Zeroizing<Vec<u8>>, ReadLimitedError> {
            match self.stdin.borrow_mut().take() {
                Some(reader) => read_limited(reader, max),
                None => read_limited(std::io::empty(), max),
            }
        }

        fn read_stdin_line(
            &self,
            max: usize,
        ) -> Result<Option<Zeroizing<Vec<u8>>>, ReadLimitedError> {
            use std::io::Read as _;
            let Some(mut reader) = self.stdin.borrow_mut().take() else {
                return Ok(None);
            };
            // 脚本化的输入是 `Read`（不保证带缓冲）：逐字节读到换行或上限加一个字节。
            let mut buffer: Zeroizing<Vec<u8>> = Zeroizing::new(Vec::new());
            let mut byte = [0_u8; 1];
            loop {
                match reader.read(&mut byte) {
                    Ok(0) => break,
                    Ok(_) => {
                        buffer.push(byte[0]);
                        if byte[0] == b'\n' {
                            break;
                        }
                        if buffer.len() > max {
                            return Err(ReadLimitedError::TooLarge { max });
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(error) => return Err(ReadLimitedError::Io { kind: error.kind() }),
                }
            }
            if buffer.is_empty() {
                Ok(None)
            } else {
                Ok(Some(buffer))
            }
        }

        fn painter(&self) -> Option<Arc<dyn Painter>> {
            self.painter
                .as_ref()
                .map(|painter| Arc::clone(painter) as Arc<dyn Painter>)
        }

        fn interrupt(&self) -> Option<Interrupt> {
            self.interrupt_installs
                .set(self.interrupt_installs.get() + 1);
            Some(self.interrupt.clone().unwrap_or_else(Interrupt::manual))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plt_018_long_progress_lines_are_clipped_to_one_terminal_row() {
        let short = "扫描 12 个文件，已处理 3";
        assert_eq!(clip(short), short);
        let long = "字".repeat(100);
        let clipped = clip(&long);
        assert!(display_width(&clipped) <= MAX_LINE_WIDTH, "{clipped}");
        assert!(clipped.ends_with('…'));
        let ascii = "x".repeat(200);
        assert!(display_width(&clip(&ascii)) <= MAX_LINE_WIDTH);
    }
}
