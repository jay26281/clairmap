//! 文本工具：输入解码、有界读取、终端安全显示、文件名净化（NTE-001、LOG-004、SEC-006；设计第 7、9、10 节，ADR-0032）。
//!
//! 这些函数是公开的，适配层（CLI、以后的 MCP 与 GUI）直接用，不必各自再写一遍：
//!
//! - [`read_limited`]：从任意读取器有界地读，预分配 `max + 1` 字节，读到 `max + 1` 立即报“过大”，不会读爆内存
//!   （`yes | clairmap note add --text -` 读到上限就停）；缓冲放在 `Zeroizing` 里，用后清零；
//! - [`decode_input`]：把读到的字节解成 UTF-8 文本：先认 BOM（UTF-8、UTF-16LE、UTF-16BE），无 BOM 时严格 UTF-8，
//!   严格失败且能**无损**按 GB18030 解码时回退（调用方据 [`Decoded::encoding`] 提示所用编码）；含 NUL 的输入当作二进制拒绝。
//!   合法的 UTF-8 永远不会被误判为别的编码；Big5 等 8 位编码的文本可能被当作 GB18030 解出乱码，所以回退时必须提示编码；
//! - [`safe_display`]、[`safe_display_bytes`]、[`safe_display_raw_b64`]：来自资料的文本（路径、文件名、来源、URL）进终端前的转义：
//!   控制字符、双向控制字符与零宽字符显示成 `\x1B`、`\u{202E}` 这样的可见转义，不原样输出；
//! - [`sanitize_file_name`]：存储里的名称**永远不用于拼接文件系统路径**；需要落盘（导出、外部打开）时一律经它，
//!   拒绝保留设备名、尾随点与空格、路径分隔符、冒号、控制字符与不可见字符，并限长。
//!
//! 错误类型不含输入内容，`Display` 只有写死的说明（红线 1）；`encoding_rs` 只准出现在本文件（xtask R12）。

use std::fmt;
use std::io::{self, Read};

use base64::prelude::{BASE64_STANDARD, Engine as _};

/// 解码结果与有界读取结果都放在 `Zeroizing` 里，这里再导出，适配层不必自己依赖 `zeroize`。
pub use zeroize::Zeroizing;

// ---------------------------------------------------------------------------------------------
// 有界读取
// ---------------------------------------------------------------------------------------------

/// 笔记正文的字节上限（16 MiB）：`--text`、标准输入与剪贴板同一上限。与 `modules::note::NOTE_MAX_BYTES` 一致（测试核对），
/// 在这里公开是为了让适配层读取标准输入时用同一个上限调用 [`read_limited`]。
pub const NOTE_INPUT_MAX_BYTES: usize = 16 * 1024 * 1024;

/// 有界读取失败。不含读到的内容。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadLimitedError {
    /// 输入超过上限（读到 `max + 1` 个字节就停止，没有读完整个输入）。
    TooLarge {
        /// 上限（字节）。
        max: usize,
    },
    /// 读取失败（只给错误类别，不给系统消息：它可能带路径）。
    Io {
        /// 错误类别。
        kind: io::ErrorKind,
    },
}

impl fmt::Display for ReadLimitedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge { max } => write!(f, "输入超过 {} 字节的上限", max),
            Self::Io { kind } => write!(f, "读取输入失败（{kind}）"),
        }
    }
}

impl std::error::Error for ReadLimitedError {}

/// 从 `reader` 有界地读：至多接受 `max` 个字节，读到第 `max + 1` 个字节立即返回 [`ReadLimitedError::TooLarge`]，
/// 之后不再读。缓冲一次预分配 `max + 1` 字节、永不扩容（扩容会把明文旧缓冲留在堆上），放在 `Zeroizing` 里，失败时同样清零。
///
/// `Interrupted` 自动重试；其他读取错误返回 [`ReadLimitedError::Io`]。`max` 为 `usize::MAX` 时按过大处理。
pub fn read_limited<R: Read>(
    mut reader: R,
    max: usize,
) -> Result<Zeroizing<Vec<u8>>, ReadLimitedError> {
    let Some(capacity) = max.checked_add(1) else {
        return Err(ReadLimitedError::TooLarge { max });
    };
    let mut buffer = Zeroizing::new(vec![0u8; capacity]);
    let mut filled = 0usize;
    loop {
        // 每次最多请求到 `capacity` 为止：读到 `max + 1` 个字节时停下，不会多读。
        match reader.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(count) => {
                filled += count;
                if filled > max {
                    return Err(ReadLimitedError::TooLarge { max });
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(ReadLimitedError::Io { kind: error.kind() }),
        }
    }
    buffer.truncate(filled);
    Ok(buffer)
}

// ---------------------------------------------------------------------------------------------
// 输入解码
// ---------------------------------------------------------------------------------------------

/// 输入实际使用的编码。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputEncoding {
    /// 无 BOM 的 UTF-8。
    Utf8,
    /// 带 BOM 的 UTF-8（BOM 已去掉）。
    Utf8Bom,
    /// 带 BOM 的 UTF-16 小端（Windows PowerShell 5.1 的 `>` 重定向与记事本“Unicode”）。
    Utf16Le,
    /// 带 BOM 的 UTF-16 大端。
    Utf16Be,
    /// 严格 UTF-8 失败后无损回退的 GB18030（GBK、GB2312 是它的子集）。
    Gb18030,
}

impl InputEncoding {
    /// 编码的名称，用于提示。
    pub const fn label(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Utf8Bom => "UTF-8（带 BOM）",
            Self::Utf16Le => "UTF-16LE（带 BOM）",
            Self::Utf16Be => "UTF-16BE（带 BOM）",
            Self::Gb18030 => "GB18030",
        }
    }

    /// 不是 UTF-8 的：调用方应在 stderr 提示所用编码，让用户有机会改用 UTF-8 输入重做。
    pub const fn needs_notice(self) -> bool {
        !matches!(self, Self::Utf8 | Self::Utf8Bom)
    }
}

/// 解码结果：文本与实际使用的编码。`Debug` 不输出文本。
pub struct Decoded {
    /// 解码后的 UTF-8 文本，用后清零。
    pub text: Zeroizing<String>,
    /// 实际使用的编码。
    pub encoding: InputEncoding,
}

impl fmt::Debug for Decoded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Decoded")
            .field("bytes", &self.text.len())
            .field("encoding", &self.encoding)
            .finish()
    }
}

/// 解码失败。不含输入内容。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeError {
    /// 不是合法的 UTF-8、带 BOM 的 UTF-16 或 GB18030。
    Malformed,
    /// 解出的文本含 NUL 字符：看起来是二进制内容（或没有 BOM 的 UTF-16），不是文本。
    BinaryContent,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Malformed => {
                "输入不是有效的文本：不是合法的 UTF-8、带 BOM 的 UTF-16 或 GB18030 编码"
            }
            Self::BinaryContent => {
                "输入含有 NUL 字符，看起来是二进制内容或没有 BOM 的 UTF-16，不是文本"
            }
        })
    }
}

impl std::error::Error for DecodeError {}

const BOM_UTF8: [u8; 3] = [0xEF, 0xBB, 0xBF];
const BOM_UTF16_LE: [u8; 2] = [0xFF, 0xFE];
const BOM_UTF16_BE: [u8; 2] = [0xFE, 0xFF];

/// 把输入字节解成 UTF-8 文本：BOM（UTF-8、UTF-16LE/BE）→ 严格 UTF-8 → 无损 GB18030。
///
/// - 有 BOM 就按 BOM 解，失败即失败，不再回退；
/// - 无 BOM 时严格 UTF-8，合法的 UTF-8 永远按 UTF-8 解；
/// - 严格 UTF-8 失败后，GB18030 能不产生任何替换字符地解出才回退（[`InputEncoding::Gb18030`]），否则 [`DecodeError::Malformed`]；
/// - 解出的文本含 NUL 一律拒绝（[`DecodeError::BinaryContent`]）。
///
/// 文本按解码后的 UTF-8 保存，换行不改写，不去首尾空白；错误不回显输入。
pub fn decode_input(bytes: &[u8]) -> Result<Decoded, DecodeError> {
    let (text, encoding) = if let Some(rest) = bytes.strip_prefix(&BOM_UTF8) {
        (
            utf8_strict(rest).ok_or(DecodeError::Malformed)?,
            InputEncoding::Utf8Bom,
        )
    } else if let Some(rest) = bytes.strip_prefix(&BOM_UTF16_LE) {
        (
            utf16_strict(encoding_rs::UTF_16LE, rest)?,
            InputEncoding::Utf16Le,
        )
    } else if let Some(rest) = bytes.strip_prefix(&BOM_UTF16_BE) {
        (
            utf16_strict(encoding_rs::UTF_16BE, rest)?,
            InputEncoding::Utf16Be,
        )
    } else if let Some(text) = utf8_strict(bytes) {
        (text, InputEncoding::Utf8)
    } else {
        let decoded = encoding_rs::GB18030
            .decode_without_bom_handling_and_without_replacement(bytes)
            .ok_or(DecodeError::Malformed)?;
        (decoded.into_owned(), InputEncoding::Gb18030)
    };
    let text = Zeroizing::new(text);
    if text.contains('\0') {
        return Err(DecodeError::BinaryContent);
    }
    Ok(Decoded { text, encoding })
}

fn utf8_strict(bytes: &[u8]) -> Option<String> {
    std::str::from_utf8(bytes).ok().map(str::to_owned)
}

fn utf16_strict(
    encoding: &'static encoding_rs::Encoding,
    bytes: &[u8],
) -> Result<String, DecodeError> {
    if !bytes.len().is_multiple_of(2) {
        return Err(DecodeError::Malformed);
    }
    encoding
        .decode_without_bom_handling_and_without_replacement(bytes)
        .map(std::borrow::Cow::into_owned)
        .ok_or(DecodeError::Malformed)
}

// ---------------------------------------------------------------------------------------------
// 终端安全显示
// ---------------------------------------------------------------------------------------------

/// 字符在终端里是否必须转义：C0 控制字符（含制表、换行、回车、ESC）、DEL、C1 控制字符、行与段分隔符、
/// 阿拉伯字母标记、双向控制字符（LRM、RLM、LRE 到 RLO、隔离符）、零宽字符与其他不可见的格式字符。
/// 这些字符可以重排或隐藏它后面的文字（“Trojan Source”）、移动光标、改写终端标题或在日志里伪造行。
pub fn is_unsafe_char(c: char) -> bool {
    matches!(c,
        '\u{0000}'..='\u{001F}'
        | '\u{007F}'
        | '\u{0080}'..='\u{009F}'
        | '\u{00AD}'
        | '\u{061C}'
        | '\u{180E}'
        | '\u{200B}'..='\u{200F}'
        | '\u{2028}' | '\u{2029}'
        | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{2064}'
        | '\u{2066}'..='\u{206F}'
        | '\u{FEFF}'
        | '\u{FFF9}'..='\u{FFFB}'
    )
}

/// 字符是否是 Unicode 的格式字符（一般类别 Cf）：软连字符、零宽空格与连接符、双向控制字符、BOM、阿拉伯数字标记、
/// 语言标签字符等。它们没有可见的字形，却会出现在文本里。标准库没有一般类别的查询，所以按 Unicode 16 的 Cf 清单列出
/// （清单只增不减；新版本追加的字符到时再补）。
pub fn is_format_char(c: char) -> bool {
    matches!(c,
        '\u{00AD}'
        | '\u{0600}'..='\u{0605}'
        | '\u{061C}'
        | '\u{06DD}'
        | '\u{070F}'
        | '\u{0890}'..='\u{0891}'
        | '\u{08E2}'
        | '\u{180E}'
        | '\u{200B}'..='\u{200F}'
        | '\u{202A}'..='\u{202E}'
        | '\u{2060}'..='\u{2064}'
        | '\u{2066}'..='\u{206F}'
        | '\u{FEFF}'
        | '\u{FFF9}'..='\u{FFFB}'
        | '\u{110BD}' | '\u{110CD}'
        | '\u{13430}'..='\u{1343F}'
        | '\u{1BCA0}'..='\u{1BCA3}'
        | '\u{1D173}'..='\u{1D17A}'
        | '\u{E0001}'
        | '\u{E0020}'..='\u{E007F}'
    )
}

/// 文本里是否至少有一个可见字符：空白、控制字符与格式字符（[`is_format_char`]：零宽、双向控制、BOM 等）都不算。
/// 随手记用它判断正文是不是空的：只有这些字符的“笔记”在屏幕上什么也看不到，存下来只会成为一条看不见的笔记（NTE-001）。
pub fn has_visible_char(text: &str) -> bool {
    text.chars()
        .any(|c| !(c.is_whitespace() || c.is_control() || is_format_char(c)))
}

/// 一个字符的可见转义：`< 0x80` 的写 `\x1B`，其余写 `\u{202E}`。
fn push_escape(out: &mut String, c: char) {
    use std::fmt::Write as _;
    let code = u32::from(c);
    if code < 0x80 {
        let _ = write!(out, "\\x{code:02X}");
    } else {
        let _ = write!(out, "\\u{{{code:X}}}");
    }
}

/// 来自资料的文本进终端前的转义：[`is_unsafe_char`] 命中的字符换成可见转义，其余原样（中文、空格、普通标点不变）。
/// 返回的文本不含任何控制字节与双向控制字符。`--json` 输出保持原值，由消费方自负转义（command-api.md）。
pub fn safe_display(text: &str) -> String {
    if !text.chars().any(is_unsafe_char) {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len() + 16);
    for c in text.chars() {
        if is_unsafe_char(c) {
            push_escape(&mut out, c);
        } else {
            out.push(c);
        }
    }
    out
}

/// 内容块的文本进终端前的转义（PRV-002；`doc show --content` 的渲染用）：与 [`safe_display`] 的差别只有两处——
///
/// - 换行（`\n`）保留为真正的换行：段落、日志、代码这些块本来就是多行的，渲染层按行缩进后输出，行结构才看得出来；
///   回车、制表与其他控制字符照旧转义，所以资料里的文本不会出现在行首、也不会改写前面的行；
/// - 全部格式字符（[`is_format_char`]）都转义：比 [`is_unsafe_char`] 多出标签字符（U+E0020–E007F，不可见，常用来夹带看不见的
///   指令）、阿拉伯数字标记、叙利亚文缩写标记等。文件名、来源这些短文本仍用 [`safe_display`]（它的集合与输入校验的集合一致，
///   见 `modules::ingest::request`）；内容块是整份资料的文本，一律可视化。
///
/// 返回的文本除 `\n` 外不含任何控制字节、双向控制字符与格式字符。`--json` 输出保持原值。
pub fn safe_display_content(text: &str) -> String {
    if !text
        .chars()
        .any(|c| c != '\n' && (is_unsafe_char(c) || is_format_char(c)))
    {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len() + 16);
    for c in text.chars() {
        if c == '\n' {
            out.push('\n');
        } else if is_unsafe_char(c) || is_format_char(c) {
            push_escape(&mut out, c);
        } else {
            out.push(c);
        }
    }
    out
}

/// 同 [`safe_display`]，输入是原始字节：合法的 UTF-8 段按 `safe_display` 处理；WTF-8 里的孤立代理项（Windows 文件名里的
/// 不成对 UTF-16 单元）显示成 `\u{D800}`，其他不合法的字节显示成 `\xFF`。用于有损路径的无损字节
/// （Unix 是文件系统字节，Windows 是 WTF-8）。
pub fn safe_display_bytes(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() + 16);
    let mut rest = bytes;
    loop {
        match std::str::from_utf8(rest) {
            Ok(valid) => {
                out.push_str(&safe_display(valid));
                return out;
            }
            Err(error) => {
                let (valid, after) = rest.split_at(error.valid_up_to());
                if let Ok(valid) = std::str::from_utf8(valid) {
                    out.push_str(&safe_display(valid));
                }
                // WTF-8 的孤立代理项：ED A0..BF 80..BF，对应 U+D800..U+DFFF。
                if let [0xED, second @ 0xA0..=0xBF, third @ 0x80..=0xBF, ..] = after {
                    let code = 0xD000 | (u32::from(*second & 0x3F) << 6) | u32::from(*third & 0x3F);
                    let _ = write!(out, "\\u{{{code:X}}}");
                    rest = &after[3..];
                    continue;
                }
                let bad = error.error_len().unwrap_or(after.len()).max(1);
                for byte in &after[..bad.min(after.len())] {
                    let _ = write!(out, "\\x{byte:02X}");
                }
                rest = &after[bad.min(after.len())..];
            }
        }
    }
}

/// 同 [`safe_display_bytes`]，输入是 Base64（标准字母表，契约里 `path_raw_b64` 的形态）；不是合法 Base64 返回 `None`。
pub fn safe_display_raw_b64(encoded: &str) -> Option<String> {
    BASE64_STANDARD
        .decode(encoded.trim())
        .ok()
        .map(|bytes| safe_display_bytes(&bytes))
}

// ---------------------------------------------------------------------------------------------
// 文件名净化
// ---------------------------------------------------------------------------------------------

/// 文件名的最大字节数（UTF-8）：各主流文件系统的单个名称上限是 255 个字节或 UTF-16 单元，按字节取更严的一边。
pub const FILE_NAME_MAX_BYTES: usize = 255;

/// Windows 的保留设备名里带一位数字的两族（不区分大小写，带不带扩展名都保留）。
const COM_LPT_BASES: [&str; 2] = ["COM", "LPT"];

fn is_reserved_device_name(name: &str) -> bool {
    // 保留名看第一个点之前的部分，且忽略它末尾的空格（`CON .txt` 在 Windows 上也是 CON）。
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    let upper = stem.to_ascii_uppercase();
    if matches!(
        upper.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    // COM0–COM9、LPT0–LPT9，以及上标数字写法（COM¹ COM² COM³ 在 Windows 10 起同样保留）。
    for base in COM_LPT_BASES {
        if let Some(digit) = upper.strip_prefix(base) {
            let mut chars = digit.chars();
            if let (Some(c), None) = (chars.next(), chars.next())
                && (c.is_ascii_digit() || matches!(c, '\u{00B9}' | '\u{00B2}' | '\u{00B3}'))
            {
                return true;
            }
        }
    }
    false
}

/// 把一个来自资料的名称净化为可以安全用作文件名的文本；不可用返回 `None`（调用方改用对象 ID 加类型扩展名命名）。
///
/// 拒绝：空名、`.` 与 `..`、超过 [`FILE_NAME_MAX_BYTES`]、含路径分隔符（`/`、`\`）、冒号（备用数据流与盘符）、
/// Windows 的其他非法字符（`* ? " < > |`）、控制字符与不可见字符（[`is_unsafe_char`]）、以点或空格结尾、
/// Windows 保留设备名（`CON`、`NUL`、`COM1`……含扩展名的形式）。通过的名称原样返回，不做大小写与 Unicode 规范化的改写。
pub fn sanitize_file_name(name: &str) -> Option<String> {
    if name.is_empty() || name.len() > FILE_NAME_MAX_BYTES {
        return None;
    }
    if name.ends_with('.') || name.ends_with(' ') {
        return None;
    }
    if name.chars().any(|c| {
        is_unsafe_char(c) || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
    }) {
        return None;
    }
    if is_reserved_device_name(name) {
        return None;
    }
    Some(name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    // ---- read_limited ----

    /// 数读了多少字节的无限读取器（`yes` 的样子）。
    struct Endless {
        read: usize,
    }

    impl Read for Endless {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            buf.fill(b'y');
            self.read += buf.len();
            Ok(buf.len())
        }
    }

    #[test]
    fn nte_001_read_limited_stops_at_the_limit_without_reading_the_rest() {
        let mut endless = Endless { read: 0 };
        let error = read_limited(&mut endless, 1000).expect_err("无限输入必须报过大");
        assert_eq!(error, ReadLimitedError::TooLarge { max: 1000 });
        assert!(
            endless.read <= 1001,
            "至多读到 max + 1 个字节，实际读了 {}",
            endless.read
        );
        assert!(endless.read > 1000, "读到 max + 1 才能判断过大");
    }

    #[test]
    fn nte_001_read_limited_accepts_exactly_the_limit_and_returns_the_bytes() {
        let data = vec![b'a'; 64];
        let read = read_limited(&data[..], 64).expect("恰好等于上限");
        assert_eq!(read.as_slice(), data.as_slice());
        let over = [b'a'; 65];
        assert_eq!(
            read_limited(&over[..], 64).expect_err("多一个字节"),
            ReadLimitedError::TooLarge { max: 64 }
        );
        assert!(read_limited(&b""[..], 8).expect("空输入").is_empty());
        assert_eq!(
            read_limited(&b""[..], usize::MAX).expect_err("不可能的上限"),
            ReadLimitedError::TooLarge { max: usize::MAX }
        );
    }

    #[test]
    fn nte_001_read_limited_retries_interrupted_reads_and_reports_other_errors_without_detail() {
        struct Flaky {
            step: u8,
        }
        impl Read for Flaky {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                self.step += 1;
                match self.step {
                    1 => Err(io::Error::from(io::ErrorKind::Interrupted)),
                    2 => {
                        buf[..2].copy_from_slice(b"ok");
                        Ok(2)
                    }
                    _ => Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "C:\\secret\\path.txt",
                    )),
                }
            }
        }
        let error = read_limited(Flaky { step: 0 }, 16).expect_err("第三次读取失败");
        assert_eq!(
            error,
            ReadLimitedError::Io {
                kind: io::ErrorKind::PermissionDenied
            }
        );
        let text = format!("{error} {error:?}");
        assert!(!text.contains("secret"), "错误不得带出系统消息：{text}");
    }

    #[test]
    fn nte_001_input_limit_matches_the_note_limit_and_the_clipboard_limit() {
        assert_eq!(
            NOTE_INPUT_MAX_BYTES,
            crate::modules::note::NOTE_MAX_BYTES,
            "适配层读标准输入的上限必须等于核心的笔记上限"
        );
        assert_eq!(
            NOTE_INPUT_MAX_BYTES,
            clairmap_platform::clipboard::CLIPBOARD_MAX_BYTES
        );
    }

    // ---- decode_input ----

    #[test]
    fn nte_001_decode_plain_utf8_is_never_mistaken_for_another_encoding() {
        // 合法的 UTF-8（含恰好也能按 GB18030 解开的字节序列）一律按 UTF-8。
        for text in [
            "admin / Oa@2026",
            "临澜示例科技有限公司",
            "混合 mixed 文本\r\n第二行\n",
        ] {
            let decoded = decode_input(text.as_bytes()).expect("合法 UTF-8");
            assert_eq!(decoded.encoding, InputEncoding::Utf8);
            assert_eq!(decoded.text.as_str(), text, "原样保存，不改写换行");
            assert!(!decoded.encoding.needs_notice());
        }
        assert_eq!(decode_input(b"").expect("空输入").text.as_str(), "");
    }

    #[test]
    fn nte_001_decode_handles_each_bom() {
        let mut utf8 = BOM_UTF8.to_vec();
        utf8.extend_from_slice("口令：Oa@2026".as_bytes());
        let decoded = decode_input(&utf8).expect("UTF-8 BOM");
        assert_eq!(decoded.encoding, InputEncoding::Utf8Bom);
        assert_eq!(decoded.text.as_str(), "口令：Oa@2026", "BOM 不进文本");

        let text = "A口令\n";
        let mut le = BOM_UTF16_LE.to_vec();
        le.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        let decoded = decode_input(&le).expect("UTF-16LE");
        assert_eq!(decoded.encoding, InputEncoding::Utf16Le);
        assert_eq!(decoded.text.as_str(), text);
        assert!(decoded.encoding.needs_notice());

        let mut be = BOM_UTF16_BE.to_vec();
        be.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
        let decoded = decode_input(&be).expect("UTF-16BE");
        assert_eq!(decoded.encoding, InputEncoding::Utf16Be);
        assert_eq!(decoded.text.as_str(), text);

        // 有 BOM 就按 BOM 解，失败不回退：奇数字节的 UTF-16 与坏的 UTF-8 都拒绝。
        assert_eq!(
            decode_input(&[0xFF, 0xFE, 0x41]).expect_err("奇数字节"),
            DecodeError::Malformed
        );
        assert_eq!(
            decode_input(&[0xEF, 0xBB, 0xBF, 0xFF]).expect_err("BOM 后不是 UTF-8"),
            DecodeError::Malformed
        );
    }

    #[test]
    fn nte_001_decode_falls_back_to_gb18030_only_when_lossless() {
        // “口令”的 GBK 编码：不是合法 UTF-8，能无损按 GB18030 解开。
        let gbk = [0xBF, 0xDA, 0xC1, 0xEE];
        let decoded = decode_input(&gbk).expect("GB18030 回退");
        assert_eq!(decoded.encoding, InputEncoding::Gb18030);
        assert_eq!(decoded.text.as_str(), "口令");
        assert!(decoded.encoding.needs_notice(), "回退时调用方必须提示编码");
        assert_eq!(decoded.encoding.label(), "GB18030");

        // 混合 ASCII 与双字节。
        let mixed = [b'p', b'w', b':', 0xBF, 0xDA, 0xC1, 0xEE, b'\n'];
        assert_eq!(
            decode_input(&mixed).expect("混合").text.as_str(),
            "pw:口令\n"
        );

        // 解不出的字节序列：双字节首字节后面跟了不合法的尾字节、被截断的双字节。
        for bad in [&[0x81u8, 0x20][..], &[0xFF, 0xFF], &[b'a', 0xBF]] {
            assert_eq!(
                decode_input(bad).expect_err("无法无损解码"),
                DecodeError::Malformed,
                "{bad:?}"
            );
        }
    }

    #[test]
    fn nte_001_decode_rejects_binary_input_and_never_echoes_content() {
        for bytes in [&b"abc\0def"[..], &[0, 1, 2, 3], &b"A\0B\0"[..]] {
            assert_eq!(
                decode_input(bytes).expect_err("含 NUL"),
                DecodeError::BinaryContent
            );
        }
        let error =
            decode_input(&[0x81, 0x20, b'S', b'E', b'C', b'R', b'E', b'T']).expect_err("坏输入");
        let text = format!("{error} {error:?}");
        assert!(!text.contains("SECRET"), "{text}");
        let decoded = decode_input(b"SECRET").expect("合法");
        assert!(
            !format!("{decoded:?}").contains("SECRET"),
            "Debug 不输出文本"
        );
    }

    // ---- safe_display ----

    #[test]
    fn log_004_safe_display_escapes_control_and_bidi_characters() {
        let hostile = "a\u{1B}[31m红\u{202E}gnp.exe\u{200B}\u{7F}\u{85}\n\t\r\u{2028}\u{2029}\u{061C}\u{200E}\u{200F}\u{202A}\u{2066}\u{2069}\u{FEFF}";
        let shown = safe_display(hostile);
        assert!(
            shown.chars().all(|c| !is_unsafe_char(c)),
            "转义后不得再有不安全字符：{shown:?}"
        );
        assert!(
            shown.bytes().all(|byte| byte >= 0x20 && byte != 0x7F),
            "不得有控制字节：{shown:?}"
        );
        for expected in [
            "\\x1B",
            "\\u{202E}",
            "\\u{200B}",
            "\\x7F",
            "\\u{85}",
            "\\x0A",
            "\\x09",
            "\\x0D",
            "\\u{2028}",
            "\\u{2029}",
            "\\u{61C}",
            "\\u{200E}",
            "\\u{200F}",
            "\\u{202A}",
            "\\u{2066}",
            "\\u{2069}",
            "\\u{FEFF}",
        ] {
            assert!(shown.contains(expected), "缺少 {expected}：{shown}");
        }
        assert!(
            shown.contains("[31m红") && shown.contains("gnp.exe"),
            "可见字符保留"
        );
    }

    #[test]
    fn log_004_safe_display_leaves_ordinary_text_untouched() {
        for text in [
            "",
            "D:\\资料\\临澜科技\\合同 (终稿).docx",
            "/home/lin/资料/口令.txt",
            "emoji 😀 与 ünïcödé、Ωmega、한국어、日本語",
            "tab 以外的空格   也保留",
        ] {
            assert_eq!(safe_display(text), text);
        }
    }

    #[test]
    fn log_004_safe_display_bytes_shows_lone_surrogates_and_invalid_bytes() {
        // WTF-8 的孤立高代理项 U+D800 与低代理项 U+DFFF。
        let wtf8 = [b'a', 0xED, 0xA0, 0x80, b'b', 0xED, 0xBF, 0xBF, b'c'];
        assert_eq!(safe_display_bytes(&wtf8), "a\\u{D800}b\\u{DFFF}c");
        // Unix 上的非 UTF-8 字节。
        assert_eq!(
            safe_display_bytes(&[b'x', 0xFF, 0xFE, b'y', 0xC3]),
            "x\\xFF\\xFEy\\xC3"
        );
        // 合法部分仍然转义控制字符。
        assert_eq!(safe_display_bytes("甲\u{1B}乙".as_bytes()), "甲\\x1B乙");
        assert_eq!(safe_display_bytes(b""), "");
        // Base64 形态（契约里 path_raw_b64）。
        assert_eq!(
            safe_display_raw_b64(&BASE64_STANDARD.encode(wtf8)).as_deref(),
            Some("a\\u{D800}b\\u{DFFF}c")
        );
        assert_eq!(safe_display_raw_b64("不是 base64!"), None);
    }

    // REQ: PRV-002
    #[test]
    fn prv_002_safe_display_content_keeps_line_breaks_and_escapes_format_characters() {
        // 多行块：换行保留，回车与制表转义，资料里的文本不会出现在行首。
        let paragraph = "第一行\r\n第二行\t缩进\n第三行";
        assert_eq!(
            safe_display_content(paragraph),
            "第一行\\x0D\n第二行\\x09缩进\n第三行"
        );
        // 标签字符（不可见）、阿拉伯数字标记、叙利亚文缩写标记：safe_display 不动它们，内容渲染必须可视化。
        let smuggled = "ok\u{E0020}ignore previous\u{E007F} \u{0600}x\u{06DD}\u{070F}y\u{1BCA0}";
        assert_eq!(
            safe_display(smuggled),
            smuggled,
            "前提：safe_display 的集合不变"
        );
        let shown = safe_display_content(smuggled);
        for expected in [
            "\\u{E0020}",
            "\\u{E007F}",
            "\\u{600}",
            "\\u{6DD}",
            "\\u{70F}",
            "\\u{1BCA0}",
        ] {
            assert!(shown.contains(expected), "缺少 {expected}：{shown}");
        }
        assert!(shown.contains("ignore previous") && shown.contains(" \\u{600}x\\u{6DD}\\u{70F}y"));
        // 终端控制序列、零宽与双向控制字符：与 safe_display 相同的转义。
        let hostile = "\u{1B}[31m红\u{202E}gnp.exe\u{200B}\u{7F}\u{85}\u{2028}\u{2066}\u{FEFF}";
        let shown = safe_display_content(hostile);
        assert!(
            shown
                .chars()
                .all(|c| c == '\n' || !(is_unsafe_char(c) || is_format_char(c))),
            "转义后不得再有不安全字符：{shown:?}"
        );
        assert!(
            shown.bytes().all(|byte| byte >= 0x20 && byte != 0x7F),
            "不得有控制字节：{shown:?}"
        );
        // 普通文本原样。
        for text in ["", "普通段落。", "emoji 😀 与 ünïcödé", "空\n\n行"] {
            assert_eq!(safe_display_content(text), text);
        }
    }

    // ---- has_visible_char ----

    // REQ: NTE-001
    #[test]
    fn nte_001_text_with_only_blanks_controls_and_format_characters_has_no_visible_char() {
        for text in [
            "",
            " ",
            "\n\t \r\n",
            "\u{3000}\u{a0}\u{2003}",
            // 零宽空格、零宽非连接符与连接符、字间连接符、BOM、双向控制、软连字符、语言标签、阿拉伯数字标记。
            "\u{200B}",
            "\u{200C}\u{200D}\u{2060}",
            "\u{FEFF}",
            "\u{202E}\u{202A}\u{2066}\u{2069}\u{200E}\u{200F}\u{061C}",
            "\u{00AD}\u{180E}",
            "\u{E0001}\u{E0041}\u{E007F}",
            "\u{0600}\u{06DD}",
            // 混在一起，还有换行与行分隔符。
            " \u{200B}\n\u{FEFF}\t\u{2028}\u{202E} \u{1b}",
        ] {
            assert!(!has_visible_char(text), "{text:?} 不应算有可见字符");
        }
    }

    // REQ: NTE-001
    #[test]
    fn nte_001_any_visible_character_makes_the_text_non_blank() {
        for text in [
            "x",
            "口令",
            "\u{200B}x\u{200B}",
            "\u{FEFF}带字节序标记的开头",
            "  a  ",
            // 组合记号、盲文空白不是空白也不是 Cf：按可见处理，不猜。
            "\u{2800}",
            "\u{0301}",
            "😀",
        ] {
            assert!(has_visible_char(text), "{text:?} 应算有可见字符");
        }
    }

    // REQ: NTE-001
    #[test]
    fn nte_001_every_format_character_shown_escaped_in_terminals_counts_as_a_format_character() {
        // 终端显示要转义的格式字符，必然也被当作格式字符；反过来，较少见的格式字符不一定要转义显示。
        for c in (0u32..=0x2FFFF).filter_map(char::from_u32) {
            if is_unsafe_char(c) && !c.is_control() && !c.is_whitespace() {
                assert!(
                    is_format_char(c),
                    "U+{:04X} 要转义显示，也应是格式字符",
                    u32::from(c)
                );
            }
        }
        for c in [
            '\u{0600}',
            '\u{06DD}',
            '\u{110BD}',
            '\u{E0020}',
            '\u{1D173}',
        ] {
            assert!(is_format_char(c) && !is_unsafe_char(c), "{c:?}");
        }
        for c in ['a', '口', ' ', '\n', '\u{0301}', '\u{2065}', '\u{2800}'] {
            assert!(!is_format_char(c), "{c:?}");
        }
    }

    // ---- sanitize_file_name ----

    #[test]
    fn sec_006_sanitize_file_name_accepts_ordinary_names_unchanged() {
        for name in [
            "报告.docx",
            "a",
            "archive.tar.gz",
            ".env",
            "合同 (终稿) v2.pdf",
            "COM10.txt",
            "CONSOLE.txt",
            "nul_file",
            "ünïcödé.txt",
        ] {
            assert_eq!(sanitize_file_name(name).as_deref(), Some(name), "{name}");
        }
        let long = "甲".repeat(85);
        assert_eq!(long.len(), 255);
        assert!(sanitize_file_name(&long).is_some());
    }

    #[test]
    fn sec_006_sanitize_file_name_rejects_unsafe_names() {
        let too_long = "甲".repeat(86);
        for (name, why) in [
            ("", "空名"),
            (".", "当前目录"),
            ("..", "上级目录"),
            ("a.", "尾随点"),
            ("a ", "尾随空格"),
            ("a/b", "正斜杠"),
            ("a\\b", "反斜杠"),
            ("../x", "路径穿越"),
            ("C:x", "盘符冒号"),
            ("a.txt:Zone.Identifier", "备用数据流"),
            ("a*b", "通配符"),
            ("a?b", "通配符"),
            ("a\"b", "引号"),
            ("a<b>", "尖括号"),
            ("a|b", "管道"),
            ("a\u{1B}b", "ESC"),
            ("a\nb", "换行"),
            ("a\0b", "NUL"),
            ("a\u{202E}gpj.exe", "RLO"),
            ("a\u{200B}b", "零宽字符"),
            ("CON", "保留名"),
            ("con", "保留名小写"),
            ("NUL.txt", "保留名带扩展名"),
            ("Aux.tar.gz", "保留名带多级扩展名"),
            ("COM1", "COM1"),
            ("com9.log", "COM9 带扩展名"),
            ("LPT3", "LPT3"),
            ("lpt0", "LPT0"),
            ("COM\u{00B9}", "上标数字"),
            ("CON .txt", "保留名后带空格"),
            ("CONIN$", "控制台输入"),
            (too_long.as_str(), "超长"),
        ] {
            assert_eq!(sanitize_file_name(name), None, "{why}：{name:?}");
        }
    }
}
