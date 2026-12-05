//! 邮件附件名与成员名的编码（ADR-0036 D64 第 3 点、D61 第 6 点）：RFC 2047 编码字、RFC 2231 扩展参数（含续段）、
//! 裸 8 位字节；msg 的名称是 UTF-16。解码有损时保留原始字节（`name_raw`），编码只认契约里的四种。
//!
//! 与 ZIP 的规则一致（D64：没有声明时同 ZIP 的后三步）：严格 UTF-8 → 严格 GB18030 → CP437。声明了字符集时按声明解
//! （gb2312、gbk 按 GB18030）；声明不对（严格解码失败）时退回后三步。

use clairmap_contracts::ir::{NameEncoding, TextEncoding};

use crate::kinds::text::encoding;

/// 解码后的名称：展示形式与（有损时的）原始字节、所用编码。不实现 `Debug`：名称是资料内容。
pub(crate) struct DecodedName {
    pub(crate) name: String,
    /// 名称不是严格合法的 UTF-8 时的无损原始字节。
    pub(crate) raw: Option<Vec<u8>>,
    /// `raw` 解码成 `name` 时用的编码（没有 `raw` 时为 `None`）。
    pub(crate) encoding: Option<NameEncoding>,
}

impl DecodedName {
    /// 名称本来就是严格 UTF-8：不带原始字节。
    fn utf8(name: String) -> Self {
        Self {
            name,
            raw: None,
            encoding: None,
        }
    }

    /// 按编码解码出来的名称；`raw` 是原始字节，只有它不是严格 UTF-8 时才带上。
    fn decoded(name: String, raw: Vec<u8>, encoding: NameEncoding) -> Self {
        if std::str::from_utf8(&raw).is_ok() {
            Self::utf8(name)
        } else {
            Self {
                name,
                raw: Some(raw),
                encoding: Some(encoding),
            }
        }
    }
}

/// CP437 的高半区（0x80–0xFF）。
const CP437_HIGH: &str = "ÇüéâäàåçêëèïîìÄÅÉæÆôöòûùÿÖÜ¢£¥₧ƒáíóúñÑªº¿⌐¬½¼¡«»░▒▓│┤╡╢╖╕╣║╗╝╜╛┐└┴┬├─┼╞╟╚╔╩╦╠═╬╧╨╤╥╙╘╒╓╫╪┘┌█▄▌▐▀αßΓπΣσµτΦΘΩδ∞φε∩≡±≥≤⌠⌡÷≈°∙·√ⁿ²■\u{00A0}";

/// 按 D64 的后三步解码裸字节：严格 UTF-8 → 严格 GB18030 → CP437。
pub(super) fn decode_name_bytes(raw: &[u8]) -> DecodedName {
    if let Ok(text) = std::str::from_utf8(raw) {
        return DecodedName::utf8(text.to_string());
    }
    if let Some(text) = encoding::strict_gb18030(raw) {
        return DecodedName::decoded(text, raw.to_vec(), NameEncoding::Gb18030);
    }
    DecodedName::decoded(cp437(raw), raw.to_vec(), NameEncoding::Cp437)
}

/// CP437 解码（0x00–0x7F 照 ASCII，0x80–0xFF 查表；表长为 128）。
fn cp437(raw: &[u8]) -> String {
    let high: Vec<char> = CP437_HIGH.chars().collect();
    let mut out = String::with_capacity(raw.len());
    for byte in raw {
        if *byte < 0x80 {
            out.push(char::from(*byte));
        } else {
            out.push(high[(usize::from(*byte) - 0x80).min(high.len().saturating_sub(1))]);
        }
    }
    out
}

/// msg 的属性名（PT_UNICODE）：UTF-16LE 解码；不成对代理用替换字符，原始字节照留。
pub(super) fn decode_utf16_name(raw: &[u8]) -> DecodedName {
    let units: Vec<u16> = raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    let text = String::from_utf16_lossy(&units);
    let text = text.trim_end_matches('\0').to_string();
    DecodedName::decoded(text, raw.to_vec(), NameEncoding::Utf16)
}

/// 解码一段 MIME 参数值（`filename=` / `name=`）：有 RFC 2047 编码字时按编码字解，否则按 D64 的后三步。
pub(super) fn decode_parameter(raw: &[u8]) -> DecodedName {
    if raw.windows(2).any(|window| window == b"=?") {
        return decode_rfc2047(raw);
    }
    decode_name_bytes(raw)
}

/// RFC 2047 编码字（`=?charset?B|Q?text?=`）。编码字之间的空白丢弃；其余部分按 UTF-8（有损）保留。
pub(super) fn decode_rfc2047(raw: &[u8]) -> DecodedName {
    let mut out = String::new();
    let mut decoded_bytes: Vec<u8> = Vec::new();
    let mut name_encoding: Option<NameEncoding> = None;
    let mut index = 0;
    while index < raw.len() {
        if raw[index..].starts_with(b"=?")
            && let Some(word) = decode_word(&raw[index..])
        {
            match encoding::decode_labeled(&word.bytes, &word.charset) {
                Some(decoded) if !decoded.invalid => {
                    out.push_str(&decoded.text);
                    decoded_bytes.extend_from_slice(&word.bytes);
                    if name_encoding.is_none() {
                        name_encoding = encoding_of(decoded.encoding);
                    }
                }
                _ => out.push_str(&decode_name_bytes(&word.bytes).name),
            }
            index += word.consumed;
            continue;
        }
        let next = raw[index..]
            .iter()
            .position(|byte| *byte == b'=')
            .map(|offset| index + offset)
            .unwrap_or(raw.len());
        if next == index {
            // 当前位置是 `=` 但不是可解的编码字（如孤立的 `=`）：原样保留并前进，否则会原地打转。
            out.push('=');
            index += 1;
            continue;
        }
        out.push_str(&String::from_utf8_lossy(&raw[index..next]));
        index = next;
    }
    if out.is_empty() {
        return decode_name_bytes(raw);
    }
    match name_encoding {
        Some(encoding) => DecodedName::decoded(out, decoded_bytes, encoding),
        // 全是 UTF-8 或 ASCII 的编码字：展示形式是合法 UTF-8，不带原始字节。
        None => DecodedName::utf8(out),
    }
}

/// 解析一个 RFC 2047 编码字。
struct EncodedWord {
    /// 消耗的字节数。
    consumed: usize,
    /// 编码字声明的字符集。
    charset: String,
    /// 解码出的字节。
    bytes: Vec<u8>,
}

/// 解析一个 RFC 2047 编码字；不是编码字时为 `None`。
fn decode_word(raw: &[u8]) -> Option<EncodedWord> {
    let start = 2;
    let first = raw[start..].iter().position(|byte| *byte == b'?')? + start;
    let charset = std::str::from_utf8(&raw[start..first]).ok()?.to_string();
    let rest = &raw[first + 1..];
    let second = rest.iter().position(|byte| *byte == b'?')?;
    let coding = &rest[..second];
    let data = &rest[second + 1..];
    let end = find_bytes(data, b"?=")?;
    let encoded = &data[..end];
    let decoded = match coding {
        b"B" | b"b" => base64_decode(encoded),
        b"Q" | b"q" => quoted_printable_word(encoded),
        _ => None,
    }?;
    Some(EncodedWord {
        consumed: first + 1 + second + 1 + end + 2,
        charset,
        bytes: decoded,
    })
}

/// 编码字里的 Base64（允许空白）。
fn base64_decode(input: &[u8]) -> Option<Vec<u8>> {
    fn value(byte: u8) -> Option<u8> {
        match byte {
            b'A'..=b'Z' => Some(byte - b'A'),
            b'a'..=b'z' => Some(byte - b'a' + 26),
            b'0'..=b'9' => Some(byte - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let mut out = Vec::new();
    let mut chunk = [0_u8; 4];
    let mut filled = 0;
    for byte in input
        .iter()
        .copied()
        .filter(|byte| !byte.is_ascii_whitespace())
    {
        if byte == b'=' {
            break;
        }
        chunk[filled] = value(byte)?;
        filled += 1;
        if filled == 4 {
            out.push((chunk[0] << 2) | (chunk[1] >> 4));
            out.push((chunk[1] << 4) | (chunk[2] >> 2));
            out.push((chunk[2] << 6) | chunk[3]);
            filled = 0;
        }
    }
    match filled {
        2 => out.push((chunk[0] << 2) | (chunk[1] >> 4)),
        3 => {
            out.push((chunk[0] << 2) | (chunk[1] >> 4));
            out.push((chunk[1] << 4) | (chunk[2] >> 2));
        }
        _ => {}
    }
    Some(out)
}

/// 编码字里的 Q 编码（`_` 是空格，`=XX` 是字节）。
fn quoted_printable_word(input: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len());
    let mut index = 0;
    while index < input.len() {
        match input[index] {
            b'_' => out.push(b' '),
            b'=' => {
                let hex = input.get(index + 1..index + 3)?;
                let high = (hex[0] as char).to_digit(16)?;
                let low = (hex[1] as char).to_digit(16)?;
                out.push((high * 16 + low) as u8);
                index += 2;
            }
            byte => out.push(byte),
        }
        index += 1;
    }
    Some(out)
}

/// RFC 2231 扩展参数：`charset'lang'percent-encoded`（也用于续段拼起来之后的值）。
pub(super) fn decode_extended_parameter(raw: &[u8]) -> DecodedName {
    let Some(first) = raw.iter().position(|byte| *byte == b'\'') else {
        return decode_parameter(raw);
    };
    let Some(second) = raw[first + 1..].iter().position(|byte| *byte == b'\'') else {
        return decode_parameter(raw);
    };
    let charset = String::from_utf8_lossy(&raw[..first]).trim().to_string();
    let value = percent_decode(&raw[first + 1 + second + 1..]);
    if let Some(decoded) = encoding::decode_labeled(&value, &charset)
        && !decoded.invalid
    {
        let encoding = encoding_of(decoded.encoding).unwrap_or(NameEncoding::Cp437);
        return DecodedName::decoded(decoded.text, value, encoding);
    }
    decode_name_bytes(&value)
}

/// 从 `Content-Location` 取最后一段作为文件名（mht 的非 HTML 部分常没有 filename）。
pub(super) fn name_from_location(location: &str) -> Option<DecodedName> {
    let location = location.trim();
    let location = location.split(['?', '#']).next().unwrap_or(location);
    let last = location
        .rsplit(['/', '\\'])
        .find(|segment| !segment.is_empty())?;
    if last.is_empty() || last == "." || last == ".." {
        return None;
    }
    let bytes = percent_decode(last.as_bytes());
    if bytes.is_empty() {
        return None;
    }
    Some(decode_name_bytes(&bytes))
}

/// MIME 类型 → 无名字附件的扩展名。
pub(super) fn extension_for(mime: &str) -> &'static str {
    let mime = mime.trim().to_ascii_lowercase();
    match mime.split(';').next().unwrap_or("").trim() {
        "text/plain" => "txt",
        "text/html" => "html",
        "text/calendar" => "ics",
        "text/csv" => "csv",
        "text/xml" => "xml",
        "text/css" => "css",
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/bmp" => "bmp",
        "image/tiff" => "tif",
        "image/svg+xml" => "svg",
        "application/pdf" => "pdf",
        "application/zip" => "zip",
        "application/json" => "json",
        "application/xml" => "xml",
        "application/msword" => "doc",
        "application/vnd.ms-excel" => "xls",
        "application/vnd.ms-powerpoint" => "ppt",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => "docx",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => "xlsx",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation" => "pptx",
        "message/rfc822" => "eml",
        _ => "bin",
    }
}

/// `TextEncoding` 对应的名称编码（`name_raw` 的标记）。
fn encoding_of(encoding: Option<TextEncoding>) -> Option<NameEncoding> {
    match encoding {
        Some(TextEncoding::Utf8) => Some(NameEncoding::Utf8),
        Some(TextEncoding::Gb18030) => Some(NameEncoding::Gb18030),
        Some(TextEncoding::Utf16Le | TextEncoding::Utf16Be) => Some(NameEncoding::Utf16),
        None => None,
    }
}

/// `%XX` 解码；不是合法百分号的字节原样保留。
pub(super) fn percent_decode(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut index = 0;
    while index < input.len() {
        if input[index] == b'%' && index + 2 < input.len() {
            let high = (input[index + 1] as char).to_digit(16);
            let low = (input[index + 2] as char).to_digit(16);
            if let (Some(high), Some(low)) = (high, low) {
                out.push((high * 16 + low) as u8);
                index += 3;
                continue;
            }
        }
        out.push(input[index]);
        index += 1;
    }
    out
}

/// 字节子串查找。
fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    // REQ: ING-010（D64：没有声明时严格 UTF-8 → 严格 GB18030 → CP437）
    #[test]
    fn ing_010_names_decode_utf8_gbk_then_cp437() {
        let utf8 = decode_name_bytes("报告.pdf".as_bytes());
        assert_eq!(utf8.name, "报告.pdf");
        assert!(utf8.raw.is_none());

        // GBK 的“报告.pdf”
        let mut gbk = vec![0xB1, 0xA8, 0xB8, 0xE6];
        gbk.extend_from_slice(b".pdf");
        let decoded = decode_name_bytes(&gbk);
        assert_eq!(decoded.name, "报告.pdf");
        assert_eq!(decoded.encoding, Some(NameEncoding::Gb18030));
        assert_eq!(decoded.raw.as_deref(), Some(gbk.as_slice()));

        // 0x82 在 GB18030 里是两字节序列的首字节，配 0x20 不合法，落到 CP437（é）
        let cp437 = decode_name_bytes(&[0x82, b'.', b't', b'x', b't']);
        assert_eq!(cp437.name, "é.txt");
        assert_eq!(cp437.encoding, Some(NameEncoding::Cp437));
    }

    // REQ: ING-010（CP437 表覆盖 0x80–0xFF）
    #[test]
    fn ing_010_cp437_table_has_128_entries() {
        assert_eq!(CP437_HIGH.chars().count(), 128);
        assert_eq!(cp437(&[0x80]), "Ç");
        assert_eq!(cp437(&[0xA5]), "Ñ");
        assert_eq!(cp437(&[0xFF]), "\u{00A0}");
    }

    // REQ: ING-010（RFC 2047 的 B 与 Q 编码、gbk 按 GB18030）
    #[test]
    fn ing_010_rfc2047_words_decode_gbk_names() {
        // =?gb2312?B?sai45g==?= 是 “报告” 的 GBK 字节 B1 A8 B8 E6
        let decoded = decode_parameter(b"=?gb2312?B?sai45g==?=.pdf");
        assert_eq!(decoded.name, "报告.pdf");
        assert_eq!(decoded.encoding, Some(NameEncoding::Gb18030));
        assert!(decoded.raw.is_some());

        let decoded = decode_parameter(b"=?utf-8?Q?caf=C3=A9.txt?=");
        assert_eq!(decoded.name, "café.txt");
        assert!(decoded.raw.is_none(), "UTF-8 编码字不带原始字节");

        let decoded = decode_parameter(b"report final.pdf");
        assert_eq!(decoded.name, "report final.pdf");
    }

    // REQ: ING-010（RFC 2231 扩展参数）
    #[test]
    fn ing_010_rfc2231_extended_parameters_decode() {
        let decoded = decode_extended_parameter(b"gb2312''%B1%A8%B8%E6.doc");
        assert_eq!(decoded.name, "报告.doc");
        assert_eq!(decoded.encoding, Some(NameEncoding::Gb18030));

        let decoded = decode_extended_parameter(b"utf-8''na%C3%AFve.txt");
        assert_eq!(decoded.name, "naïve.txt");
        assert!(decoded.raw.is_none());
    }

    // REQ: ING-010（msg 的名称是 UTF-16）
    #[test]
    fn ing_010_msg_names_decode_as_utf16() {
        let mut raw = Vec::new();
        for unit in "报告.docx".encode_utf16() {
            raw.extend_from_slice(&unit.to_le_bytes());
        }
        let decoded = decode_utf16_name(&raw);
        assert_eq!(decoded.name, "报告.docx");
        assert_eq!(decoded.encoding, Some(NameEncoding::Utf16));
        assert_eq!(decoded.raw.as_deref(), Some(raw.as_slice()));
    }

    // REQ: ING-010（Content-Location 的最后一段；百分号解码）
    #[test]
    fn ing_010_content_location_gives_the_last_segment() {
        assert_eq!(
            name_from_location("https://example.invalid/assets/logo%20v2.png?x=1").map(|n| n.name),
            Some("logo v2.png".to_string())
        );
        assert!(name_from_location("  ").is_none());
        assert_eq!(extension_for("image/png"), "png");
        assert_eq!(extension_for("application/octet-stream"), "bin");
        assert_eq!(extension_for("message/rfc822"), "eml");
    }

    // REQ: ING-009（孤立 `=` 不能让 RFC 2047 解码原地打转；长跑变异用例 4226 暴露的挂住）
    #[test]
    fn ing_009_lone_equals_terminates_rfc2047_decoding() {
        assert_eq!(decode_rfc2047(b"a=b").name, "a=b");
        assert_eq!(decode_rfc2047(b"=").name, "=");
        assert_eq!(decode_rfc2047(b"=X=?").name, "=X=?");
        // 正常编码字仍然解得开，且前后原文保留
        let decoded = decode_rfc2047(b"pre =?UTF-8?B?5oql5ZGK?= post =");
        assert!(decoded.name.contains("报告"), "{}", decoded.name);
        assert!(decoded.name.starts_with("pre "));
        assert!(decoded.name.ends_with(" post ="));
    }
}
