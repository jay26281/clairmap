//! 规范化共用的小工具：输入检查、宽度折叠、十六进制与 base64。

use base64::Engine;

use super::CanonError;

/// 规范值输入的字节上限（ADR-0039 D95、任务书：16 KiB）。
pub(crate) const MAX_INPUT_BYTES: usize = 16 * 1024;

/// 检查原始值、作用域与指纹的公共约束：长度与 `0x00`。
pub(crate) fn check_input(raw: &str) -> Result<(), CanonError> {
    if raw.len() > MAX_INPUT_BYTES {
        return Err(CanonError::TooLong);
    }
    if raw.contains('\0') {
        return Err(CanonError::ContainsNul);
    }
    Ok(())
}

/// 检查作用域与 worker 指纹的长度与 `0x00`（它们也进入规范值）。
pub(crate) fn check_auxiliary(value: &str) -> Result<(), CanonError> {
    if value.len() > MAX_INPUT_BYTES {
        return Err(CanonError::TooLong);
    }
    if value.contains('\0') {
        return Err(CanonError::ContainsNul);
    }
    Ok(())
}

/// 全角 ASCII（U+FF01–U+FF5E）转半角，全角空格（U+3000）转半角空格。
pub(crate) fn fold_width(c: char) -> char {
    match c {
        '\u{3000}' => ' ',
        '\u{FF01}'..='\u{FF5E}' => char::from_u32(u32::from(c) - 0xFEE0).unwrap_or(c),
        _ => c,
    }
}

/// 全角转半角。
pub(crate) fn fold(text: &str) -> String {
    text.chars().map(fold_width).collect()
}

/// 去掉首尾的 ASCII 空白（含全角空格折叠后的半角空格）。
pub(crate) fn trim_ascii_ws(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_ascii_whitespace())
}

/// 去掉首尾空白（Unicode），用于口令、连接串等「只去首尾空白」的类型。
pub(crate) fn trim_unicode_ws(text: &str) -> &str {
    text.trim()
}

/// 是否含有控制字符或内部空白。
pub(crate) fn has_space_or_control(text: &str) -> bool {
    text.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// 小写十六进制串。
pub(crate) fn is_hex(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// 把十六进制串转成小写；不合法时返回 `None`。
pub(crate) fn hex_lower(text: &str) -> Option<String> {
    if is_hex(text) {
        Some(text.to_ascii_lowercase())
    } else {
        None
    }
}

/// 宽松的 base64 解码：去掉全部 ASCII 空白，先按标准字母表（允许缺填充）解码，
/// 再试 URL 安全字母表。SSH 指纹与证书正文都用标准字母表。
pub(crate) fn decode_base64_loose(text: &str) -> Option<Vec<u8>> {
    let compact: String = text.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    if compact.is_empty() {
        return None;
    }
    let padded = match compact.len() % 4 {
        0 => compact.clone(),
        2 => format!("{compact}=="),
        3 => format!("{compact}="),
        _ => return None,
    };
    if let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(&padded) {
        return Some(bytes);
    }
    if let Ok(bytes) = base64::engine::general_purpose::URL_SAFE.decode(&padded) {
        return Some(bytes);
    }
    None
}

/// base64 标准字母表、无填充（SSH 指纹的写法）。
pub(crate) fn encode_base64_no_pad(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD_NO_PAD.encode(bytes)
}
