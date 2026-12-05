//! 剪贴板文本（NTE-001、D33，设计第 7 节）：`clairmap note add --from-clipboard` 的平台部分。
//!
//! - **Windows**：在 `win.rs` 里读 `CF_UNICODETEXT`；扫描严格以 `GlobalSize` 为界（文本可能没有结尾 NUL），
//!   上限 [`CLIPBOARD_MAX_BYTES`]，被占用时每 20 ms 重试，最多 10 次。
//! - **Linux**：依次试 `wl-paste --no-newline`、`xclip -selection clipboard -o`、`xsel -ob`；
//!   **macOS**：`pbpaste`。只在 `/usr/bin`、`/bin` 里找，且要求文件属主是 root、组与其他人不可写；
//!   不经 shell、不查 `PATH`，`env_clear` 之后只传 `DISPLAY`、`WAYLAND_DISPLAY`、`XDG_RUNTIME_DIR`、
//!   `XAUTHORITY`（macOS 另固定 `LANG=en_US.UTF-8`，否则 `pbpaste` 会把非 ASCII 文本转坏），
//!   stdin 与 stderr 接空设备，3 秒超时后 kill 并 wait，输出限长，缓冲 `Zeroizing`。
//!
//! 剪贴板内容是用户的资料：错误类型与日志不含内容，读出的文本放在 `Zeroizing` 里，用后清零。
//! 找不到工具、没有桌面会话、剪贴板为空或不是文本，调用者统一提示“改用 stdin 或 `--text -`”。
//!
//! Linux 的 `xclip -o` 与 `wl-paste` 在剪贴板为空或没有文本类型时以非零退出码结束（stderr 已丢弃，stdout 为空），
//! 所以“在超时内结束、没有任何输出的非零退出”归为 [`ClipboardError::NoText`] 而不是 `Failed`
//! （[`classify_tool_exit`]，纯函数，所有平台可测）；非零退出却有输出、被信号终止才是 `Failed`。

use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use zeroize::Zeroizing;

/// 剪贴板文本的上限（与 `NOTE_MAX_BYTES` 一致）：UTF-8 字节数，Windows 上也限制 UTF-16 单元数。
pub const CLIPBOARD_MAX_BYTES: usize = 16 * 1024 * 1024;
/// Windows 上剪贴板被占用时的最多尝试次数。
pub const CLIPBOARD_OPEN_RETRIES: u32 = 10;
/// Windows 上两次尝试之间的间隔（总计不超过约 200 ms）。
pub const CLIPBOARD_RETRY_DELAY: Duration = Duration::from_millis(20);
/// 外部工具的超时。
pub const TOOL_TIMEOUT: Duration = Duration::from_secs(3);
/// 允许查找外部工具的目录（固定，不用 `PATH`）。
pub const TOOL_DIRS: [&str; 2] = ["/usr/bin", "/bin"];
/// 外部工具能得到的环境变量（其余一概清空）。
pub const PASSED_ENV: [&str; 4] = [
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "XDG_RUNTIME_DIR",
    "XAUTHORITY",
];

/// 读取剪贴板失败的类别。不含内容。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipboardError {
    /// 没有可用的读取途径：没有桌面会话、找不到可信的外部工具、Windows 上打不开剪贴板（非占用）。
    Unavailable,
    /// 剪贴板为空，或里面不是文本。包括 Linux 上 `wl-paste`（“Nothing is copied”）与 `xclip -o`（“target STRING not available”）
    /// 在空剪贴板或没有文本类型时的做法：在超时内以非零退出码结束、没有任何输出（见 [`classify_tool_exit`]）。
    NoText,
    /// 超过 [`CLIPBOARD_MAX_BYTES`]。
    TooLarge,
    /// 外部工具的输出不是合法 UTF-8。
    InvalidEncoding,
    /// Windows 上剪贴板被别的进程占用，重试耗尽。
    Busy,
    /// 外部工具超时（已 kill）。
    Timeout,
    /// 外部工具失败（启动失败、被信号终止、非零退出**且有输出**、输出读取失败），或 Windows 上取剪贴板数据失败。
    /// 在超时内、没有任何输出的非零退出不是这一类，而是 [`ClipboardError::NoText`]。
    Failed,
}

impl ClipboardError {
    /// 稳定的类别码。
    pub const fn code(self) -> &'static str {
        match self {
            Self::Unavailable => "unavailable",
            Self::NoText => "no_text",
            Self::TooLarge => "too_large",
            Self::InvalidEncoding => "invalid_encoding",
            Self::Busy => "busy",
            Self::Timeout => "timeout",
            Self::Failed => "failed",
        }
    }

    /// 多个途径都失败时取哪一个报告：越能说明“确实读到了但不能用”的越优先。
    #[cfg_attr(not(unix), allow(dead_code))]
    const fn rank(self) -> u8 {
        match self {
            Self::NoText => 6,
            Self::TooLarge => 5,
            Self::InvalidEncoding => 4,
            Self::Timeout => 3,
            Self::Busy => 2,
            Self::Failed => 1,
            Self::Unavailable => 0,
        }
    }
}

impl std::fmt::Display for ClipboardError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Unavailable => {
                "没有可用的剪贴板读取途径（无桌面会话或缺少 wl-paste / xclip / xsel）"
            }
            Self::NoText => "剪贴板为空或不是文本",
            Self::TooLarge => "剪贴板文本超过大小上限",
            Self::InvalidEncoding => "剪贴板文本不是合法的 UTF-8",
            Self::Busy => "剪贴板被其他程序占用",
            Self::Timeout => "读取剪贴板超时",
            Self::Failed => "读取剪贴板失败",
        })
    }
}

impl std::error::Error for ClipboardError {}

/// 读取剪贴板里的文本。
///
/// 返回的文本放在 `Zeroizing` 里，调用者用完即丢；本函数不记录、不缓存内容。
pub fn read_text() -> Result<Zeroizing<String>, ClipboardError> {
    #[cfg(windows)]
    {
        let units = crate::win::read_clipboard_utf16()?;
        text_from_utf16_buffer(&units)
    }
    #[cfg(unix)]
    {
        read_text_with_tools()
    }
}

// ---------- 纯函数 ----------

/// 把剪贴板里取到的 UTF-16 缓冲转成文本：到第一个 NUL 为止，没有 NUL 就用到缓冲结尾
/// （`CF_UNICODETEXT` 的内存里不一定有结尾 NUL）。孤立代理项换成 U+FFFD。
/// 空返回 [`ClipboardError::NoText`]；超过上限（单元数或 UTF-8 字节数）返回 [`ClipboardError::TooLarge`]。
pub fn text_from_utf16_buffer(units: &[u16]) -> Result<Zeroizing<String>, ClipboardError> {
    let end = units
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(units.len());
    let units = &units[..end];
    if units.is_empty() {
        return Err(ClipboardError::NoText);
    }
    // 每个 UTF-16 单元至少对应 1 个 UTF-8 字节，所以单元数超限时字节数一定超限，不必解码。
    if units.len() > CLIPBOARD_MAX_BYTES {
        return Err(ClipboardError::TooLarge);
    }
    let chars = || {
        char::decode_utf16(units.iter().copied())
            .map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER))
    };
    let size: usize = chars().map(char::len_utf8).sum();
    if size > CLIPBOARD_MAX_BYTES {
        return Err(ClipboardError::TooLarge);
    }
    // 容量一次给足：增长会把旧缓冲里的明文留在堆上。
    let mut text = String::with_capacity(size);
    text.extend(chars());
    Ok(Zeroizing::new(text))
}

/// 把外部工具的输出转成文本：严格 UTF-8；空返回 [`ClipboardError::NoText`]，超限返回 [`ClipboardError::TooLarge`]，
/// 非法 UTF-8 返回 [`ClipboardError::InvalidEncoding`]。不去掉结尾换行（工具参数已保证不加）。
pub fn text_from_utf8_output(bytes: &[u8]) -> Result<Zeroizing<String>, ClipboardError> {
    if bytes.is_empty() {
        return Err(ClipboardError::NoText);
    }
    if bytes.len() > CLIPBOARD_MAX_BYTES {
        return Err(ClipboardError::TooLarge);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| ClipboardError::InvalidEncoding)?;
    let mut owned = String::with_capacity(text.len());
    owned.push_str(text);
    Ok(Zeroizing::new(owned))
}

/// 外部工具所属的平台。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolFlavor {
    Linux,
    MacOs,
}

/// 一个外部工具：文件名（在 [`TOOL_DIRS`] 里找）与固定参数。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ToolSpec {
    pub file_name: &'static str,
    pub args: &'static [&'static str],
}

/// 按顺序尝试的外部工具。参数里没有任何来自用户或环境的内容。
pub const fn tool_specs(flavor: ToolFlavor) -> &'static [ToolSpec] {
    match flavor {
        ToolFlavor::Linux => &[
            ToolSpec {
                file_name: "wl-paste",
                args: &["--no-newline"],
            },
            ToolSpec {
                file_name: "xclip",
                args: &["-selection", "clipboard", "-o"],
            },
            ToolSpec {
                file_name: "xsel",
                args: &["-ob"],
            },
        ],
        ToolFlavor::MacOs => &[ToolSpec {
            file_name: "pbpaste",
            args: &[],
        }],
    }
}

/// 外部工具文件是否可信：普通文件、属主是 root（uid 0）、组与其他人不可写、有执行位。
/// `mode` 是 `st_mode`（含文件类型位也可，只看低 9 位）。
pub const fn tool_is_trusted(is_file: bool, uid: u32, mode: u32) -> bool {
    is_file && uid == 0 && mode & 0o022 == 0 && mode & 0o111 != 0
}

/// 外部工具能得到的环境变量：只有 [`PASSED_ENV`] 里存在（且非空）的那几个。`lookup` 取环境变量，便于测试。
pub fn passed_environment(
    lookup: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Vec<(&'static str, std::ffi::OsString)> {
    PASSED_ENV
        .iter()
        .filter_map(|name| {
            lookup(name)
                .filter(|value| !value.is_empty())
                .map(|value| (*name, value))
        })
        .collect()
}

// ---------- 外部工具的退出归类 ----------

/// 外部工具结束后的归类（[`classify_tool_exit`] 的结果）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolExit {
    /// 退出码 0：输出交给调用方解码（输出为空时解码得到 [`ClipboardError::NoText`]）。
    Completed,
    /// 在超时内以非零退出码结束，且没有任何输出：剪贴板是空的或里面不是文本（`xclip -o`、`wl-paste` 的做法），
    /// 或者没有可连接的显示服务。对应 [`ClipboardError::NoText`]。
    NoText,
    /// 工具本身出了问题：被信号终止（没有退出码），或者非零退出却有输出。对应 [`ClipboardError::Failed`]。
    Failed,
    /// 超过了超时。对应 [`ClipboardError::Timeout`]。
    TimedOut,
}

impl ToolExit {
    /// 对应的错误；[`ToolExit::Completed`] 没有错误。
    pub const fn error(self) -> Option<ClipboardError> {
        match self {
            Self::Completed => None,
            Self::NoText => Some(ClipboardError::NoText),
            Self::Failed => Some(ClipboardError::Failed),
            Self::TimedOut => Some(ClipboardError::Timeout),
        }
    }
}

/// 外部工具结束后怎么归类（纯函数，所有平台可测）。
///
/// - `exit_code`：退出码；被信号终止时为 `None`；
/// - `output_len`：已读到的 stdout 字节数；
/// - `timed_out`：是否超过了超时（此时工具已被 kill，退出状态不再有意义）。
///
/// 超时优先；退出码 0 是 [`ToolExit::Completed`]；非零退出码且**没有任何输出**是 [`ToolExit::NoText`]
/// （空剪贴板、没有文本类型，剪贴板工具都以退出码 1 结束，且 stderr 已丢弃、stdout 为空）；
/// 非零退出但有输出、或没有退出码（信号）是 [`ToolExit::Failed`]。
pub const fn classify_tool_exit(
    exit_code: Option<i32>,
    output_len: usize,
    timed_out: bool,
) -> ToolExit {
    if timed_out {
        return ToolExit::TimedOut;
    }
    match exit_code {
        Some(0) => ToolExit::Completed,
        Some(_) if output_len == 0 => ToolExit::NoText,
        _ => ToolExit::Failed,
    }
}

// ---------- 外部工具的运行 ----------

mod capture {
    //! 带超时与限长地运行一个外部命令并捕获 stdout。在所有平台编译（测试用），生产上只有 Unix 调用。
    #![cfg_attr(not(unix), allow(dead_code))]

    use super::*;

    /// 读线程的结果。
    enum Outcome {
        Data(Zeroizing<Vec<u8>>),
        TooLarge,
        Failed,
    }

    /// 给 `data` 腾出至少 `extra` 字节的空间：不够时换一个更大的新缓冲，旧缓冲随 `Zeroizing` 清零。
    pub(super) fn grow(data: &mut Zeroizing<Vec<u8>>, extra: usize, max: usize) {
        if data.capacity() - data.len() >= extra {
            return;
        }
        let needed = data.len() + extra;
        let wanted = needed
            .max(data.capacity().saturating_mul(2))
            .min(max.max(needed));
        let mut bigger = Zeroizing::new(Vec::with_capacity(wanted));
        bigger.extend_from_slice(data);
        *data = bigger;
    }

    fn read_bounded(mut stream: impl Read, max: usize) -> Outcome {
        let mut chunk = Zeroizing::new(vec![0u8; 16 * 1024]);
        let mut data = Zeroizing::new(Vec::with_capacity(chunk.len().min(max.saturating_add(1))));
        loop {
            match stream.read(&mut chunk) {
                Ok(0) => return Outcome::Data(data),
                Ok(count) => {
                    if data.len() + count > max {
                        return Outcome::TooLarge;
                    }
                    grow(&mut data, count, max);
                    data.extend_from_slice(&chunk[..count]);
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => return Outcome::Failed,
            }
        }
    }

    fn stop(child: &mut std::process::Child) {
        let _ = child.kill();
        let _ = child.wait();
    }

    /// 运行 `command`：stdin 与 stderr 接空设备，只捕获 stdout，至多 `max` 字节；超过 `timeout` 就 kill 并 wait。
    /// 创建子进程时持有进程内共用的创建锁（[`crate::sandbox::spawn_guard`]），不让它继承到 worker 的管道端。
    ///
    /// 启动失败、被信号终止、非零退出且有输出返回 [`ClipboardError::Failed`]（找不到程序为 [`ClipboardError::Unavailable`]），
    /// 在超时内没有任何输出的非零退出返回 [`ClipboardError::NoText`]（归类见 [`classify_tool_exit`]），
    /// 超时 [`ClipboardError::Timeout`]，输出超限 [`ClipboardError::TooLarge`]（立即 kill）。
    /// 输出缓冲是 `Zeroizing`；读线程在子进程退出后若 500 ms 内仍未读完（孙进程占着管道）就放弃等待。
    pub(super) fn run_capture(
        mut command: Command,
        max: usize,
        timeout: Duration,
    ) -> Result<Zeroizing<Vec<u8>>, ClipboardError> {
        command
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::piped());
        let spawned = {
            let _guard = crate::sandbox::spawn_guard();
            command.spawn()
        };
        let mut child = spawned.map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                ClipboardError::Unavailable
            } else {
                ClipboardError::Failed
            }
        })?;
        let Some(stdout) = child.stdout.take() else {
            stop(&mut child);
            return Err(ClipboardError::Failed);
        };
        let (sender, receiver) = mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("clipboard-reader".into())
            .spawn(move || {
                let _ = sender.send(read_bounded(stdout, max));
            });
        if spawned.is_err() {
            stop(&mut child);
            return Err(ClipboardError::Failed);
        }
        let deadline = Instant::now() + timeout;
        let mut output: Option<Outcome> = None;
        let (exit_code, timed_out) = loop {
            if output.is_none() {
                match receiver.try_recv() {
                    Ok(outcome) => output = Some(outcome),
                    Err(mpsc::TryRecvError::Empty) => {}
                    Err(mpsc::TryRecvError::Disconnected) => output = Some(Outcome::Failed),
                }
            }
            if matches!(output, Some(Outcome::TooLarge)) {
                stop(&mut child);
                return Err(ClipboardError::TooLarge);
            }
            match child.try_wait() {
                Ok(Some(status)) => break (status.code(), false),
                Ok(None) => {}
                Err(_) => {
                    stop(&mut child);
                    return Err(ClipboardError::Failed);
                }
            }
            if Instant::now() >= deadline {
                stop(&mut child);
                break (None, true);
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        // 超时：工具已被 kill，不再等读线程
        let outcome = if timed_out {
            None
        } else {
            Some(match output {
                Some(outcome) => outcome,
                None => receiver
                    .recv_timeout(Duration::from_millis(500))
                    .map_err(|_| ClipboardError::Timeout)?,
            })
        };
        let output_len = match &outcome {
            Some(Outcome::Data(data)) => data.len(),
            // 输出超限：当作有输出（非空），非零退出时按“工具失败”处理
            Some(Outcome::TooLarge) => max.saturating_add(1),
            // 读线程自己出了错：不知道输出有多少，按工具失败处理，不当作“没有文本”
            Some(Outcome::Failed) => return Err(ClipboardError::Failed),
            None => 0,
        };
        if let Some(error) = classify_tool_exit(exit_code, output_len, timed_out).error() {
            return Err(error);
        }
        match outcome {
            Some(Outcome::Data(data)) => Ok(data),
            Some(Outcome::TooLarge) => Err(ClipboardError::TooLarge),
            Some(Outcome::Failed) | None => Err(ClipboardError::Failed),
        }
    }
}

/// 在固定目录里找可信的外部工具。
#[cfg(unix)]
fn find_trusted_tool(file_name: &str) -> Option<std::path::PathBuf> {
    use std::os::unix::fs::MetadataExt;
    TOOL_DIRS.iter().find_map(|directory| {
        let candidate = std::path::Path::new(directory).join(file_name);
        // metadata 跟随符号链接：检查的是最终文件的属主与权限。
        let meta = std::fs::metadata(&candidate).ok()?;
        tool_is_trusted(meta.is_file(), meta.uid(), meta.mode()).then_some(candidate)
    })
}

#[cfg(unix)]
fn run_tool(
    path: &std::path::Path,
    spec: &ToolSpec,
    flavor: ToolFlavor,
) -> Result<Zeroizing<String>, ClipboardError> {
    let mut command = Command::new(path);
    command.args(spec.args).env_clear();
    for (name, value) in passed_environment(|name| std::env::var_os(name)) {
        command.env(name, value);
    }
    if flavor == ToolFlavor::MacOs {
        command.env("LANG", "en_US.UTF-8");
    }
    let output = capture::run_capture(command, CLIPBOARD_MAX_BYTES, TOOL_TIMEOUT)?;
    text_from_utf8_output(&output)
}

#[cfg(unix)]
fn read_text_with_tools() -> Result<Zeroizing<String>, ClipboardError> {
    let flavor = if cfg!(target_os = "macos") {
        ToolFlavor::MacOs
    } else {
        ToolFlavor::Linux
    };
    if flavor == ToolFlavor::Linux {
        let has_session = ["DISPLAY", "WAYLAND_DISPLAY"]
            .iter()
            .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()));
        if !has_session {
            return Err(ClipboardError::Unavailable);
        }
    }
    let mut worst: Option<ClipboardError> = None;
    for spec in tool_specs(flavor) {
        let Some(path) = find_trusted_tool(spec.file_name) else {
            continue;
        };
        match run_tool(&path, spec, flavor) {
            Ok(text) => return Ok(text),
            Err(error) => {
                if worst.is_none_or(|current| error.rank() > current.rank()) {
                    worst = Some(error);
                }
            }
        }
    }
    Err(worst.unwrap_or(ClipboardError::Unavailable))
}

#[cfg(test)]
mod tests {
    use super::capture::run_capture;
    use super::*;

    /// 一个输出固定文本、可以指定退出码或睡眠的命令。
    fn shell(script: &str) -> Command {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            let mut command = Command::new("cmd");
            command.raw_arg(format!("/C {script}"));
            command
        }
        #[cfg(unix)]
        {
            let mut command = Command::new("sh");
            command.arg("-c").arg(script);
            command
        }
    }

    fn echo_hello() -> &'static str {
        if cfg!(windows) {
            "echo hello"
        } else {
            "printf 'hello\\r\\n'"
        }
    }

    // REQ: NTE-001
    #[test]
    fn nte_001_run_capture_returns_stdout_and_zeroizing_buffer() {
        let output =
            run_capture(shell(echo_hello()), 1024, Duration::from_secs(10)).expect("echo 应当成功");
        assert!(output.starts_with(b"hello"), "{:?}", output.len());
    }

    // REQ: NTE-001
    #[test]
    fn nte_001_run_capture_reports_a_silent_non_zero_exit_as_no_text_and_a_noisy_one_as_failed() {
        // 空剪贴板：xclip、wl-paste 以非零退出码结束且没有任何输出
        let error =
            run_capture(shell("exit 3"), 1024, Duration::from_secs(10)).expect_err("非零退出");
        assert_eq!(error, ClipboardError::NoText);
        // 非零退出却有输出：工具自己出了问题
        let script = if cfg!(windows) {
            "echo oops & exit 3"
        } else {
            "printf oops; exit 3"
        };
        let error = run_capture(shell(script), 1024, Duration::from_secs(10))
            .expect_err("非零退出且有输出");
        assert_eq!(error, ClipboardError::Failed);
        // 退出码 0：输出（可能为空）交给调用方
        let output = run_capture(shell("exit 0"), 1024, Duration::from_secs(10)).expect("成功");
        assert!(output.is_empty());
    }

    #[test]
    fn nte_001_run_capture_missing_program_is_unavailable() {
        let command = Command::new("clairmap-no-such-clipboard-tool-0xdeadbeef");
        let error = run_capture(command, 1024, Duration::from_secs(10)).expect_err("找不到程序");
        assert_eq!(error, ClipboardError::Unavailable);
    }

    #[test]
    fn nte_001_run_capture_kills_a_tool_that_exceeds_the_timeout() {
        let script = if cfg!(windows) {
            "ping -n 20 127.0.0.1 >nul"
        } else {
            "sleep 20"
        };
        let started = Instant::now();
        let error =
            run_capture(shell(script), 1024, Duration::from_millis(300)).expect_err("应当超时");
        assert_eq!(error, ClipboardError::Timeout);
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "超时后应立即 kill 并返回，用时 {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn nte_001_run_capture_stops_reading_when_output_exceeds_the_limit() {
        let script = if cfg!(windows) {
            "for /L %i in (1,1,5000) do @echo 0123456789abcdef"
        } else {
            "yes 0123456789abcdef | head -c 200000"
        };
        let error =
            run_capture(shell(script), 1000, Duration::from_secs(20)).expect_err("输出应超限");
        assert_eq!(error, ClipboardError::TooLarge);
    }

    #[test]
    fn nte_001_run_capture_accepts_output_exactly_at_the_limit() {
        // 输出恰好等于上限：不算超限（Windows 的 echo 会多输出一个 CRLF）。
        let (script, expected): (&str, &[u8]) = if cfg!(windows) {
            ("echo abcde", b"abcde\r\n")
        } else {
            ("printf abcde", b"abcde")
        };
        let output = run_capture(shell(script), expected.len(), Duration::from_secs(10))
            .expect("刚好等于上限");
        assert_eq!(&output[..], expected);
        let error = run_capture(shell(script), expected.len() - 1, Duration::from_secs(10))
            .expect_err("少一个字节就超限");
        assert_eq!(error, ClipboardError::TooLarge);
    }

    #[test]
    fn nte_001_grow_replaces_the_buffer_without_exceeding_the_bound() {
        let mut data = Zeroizing::new(Vec::with_capacity(4));
        data.extend_from_slice(b"abcd");
        capture::grow(&mut data, 3, 100);
        assert!(
            data.capacity() >= 7 && data.capacity() <= 100,
            "{}",
            data.capacity()
        );
        assert_eq!(&data[..], b"abcd");
    }
}
