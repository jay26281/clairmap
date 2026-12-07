//! PDF 文本串的解码（ISO 32000-2 7.9.2.2）：`FE FF` 开头的是 UTF-16BE，`EF BB BF` 开头的是 UTF-8（PDF 2.0），
//! 其余按 PDFDocEncoding。不带 BOM、但本身是合法 UTF-8 且含非 ASCII 字节的，按 UTF-8 解（不少国产工具这样写）。
//! UTF-16 里的语言标记（`U+001B` 包起来的一段）去掉。

/// 解一个文本串。
pub(crate) fn text_string(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let units: Vec<u16> = rest
            .chunks(2)
            .map(|pair| u16::from_be_bytes([pair[0], *pair.get(1).unwrap_or(&0)]))
            .collect();
        return strip_language_marks(&String::from_utf16_lossy(&units));
    }
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return strip_language_marks(&String::from_utf8_lossy(rest));
    }
    if !bytes.is_ascii()
        && let Ok(text) = std::str::from_utf8(bytes)
    {
        return text.to_string();
    }
    bytes.iter().map(|&byte| pdf_doc_char(byte)).collect()
}

/// 去掉 `ESC 语言码 ESC` 的语言标记。
fn strip_language_marks(text: &str) -> String {
    if !text.contains('\u{1B}') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut inside = false;
    for c in text.chars() {
        if c == '\u{1B}' {
            inside = !inside;
        } else if !inside {
            out.push(c);
        }
    }
    out
}

/// PDFDocEncoding 的一个字节（附录 D.2）；未定义的码位记为 U+FFFD。
fn pdf_doc_char(byte: u8) -> char {
    const HIGH: [char; 32] = [
        '\u{2022}', '\u{2020}', '\u{2021}', '\u{2026}', '\u{2014}', '\u{2013}', '\u{0192}',
        '\u{2044}', '\u{2039}', '\u{203A}', '\u{2212}', '\u{2030}', '\u{201E}', '\u{201C}',
        '\u{201D}', '\u{2018}', '\u{2019}', '\u{201A}', '\u{2122}', '\u{FB01}', '\u{FB02}',
        '\u{0141}', '\u{0152}', '\u{0160}', '\u{0178}', '\u{017D}', '\u{0131}', '\u{0142}',
        '\u{0153}', '\u{0161}', '\u{017E}', '\u{FFFD}',
    ];
    const LOW: [char; 8] = [
        '\u{02D8}', '\u{02C7}', '\u{02C6}', '\u{02D9}', '\u{02DD}', '\u{02DB}', '\u{02DA}',
        '\u{02DC}',
    ];
    match byte {
        0x18..=0x1F => LOW[usize::from(byte - 0x18)],
        0x7F => '\u{FFFD}',
        0x80..=0x9F => HIGH[usize::from(byte - 0x80)],
        0xA0 => '\u{20AC}',
        _ => char::from(byte),
    }
}

/// 文件规格里的字符串（`UF` 是文本串；`F` 在老文件里常是平台编码的字节串，按文本串规则尽量解）。
pub(crate) fn file_name(bytes: &[u8]) -> String {
    text_string(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    // REQ: PRS-003（PDF 文本串的三种编码：UTF-16BE 带 BOM、UTF-8 带 BOM、PDFDocEncoding；语言标记去掉）
    #[test]
    fn prs_003_text_strings_decode_bom_and_pdfdoc() {
        assert_eq!(text_string(&[0xFE, 0xFF, 0x4E, 0x2D, 0x65, 0x87]), "中文");
        assert_eq!(text_string(&[0xEF, 0xBB, 0xBF, b'a', 0xC3, 0xA9]), "aé");
        assert_eq!(text_string(b"plain"), "plain");
        assert_eq!(
            text_string(&[0x80, 0x93, 0xA0, 0xE9]),
            "\u{2022}\u{FB01}\u{20AC}é"
        );
        // 没有 BOM 的 UTF-8
        assert_eq!(text_string("口令".as_bytes()), "口令");
        // 语言标记
        assert_eq!(
            text_string(&[
                0xFE, 0xFF, 0x00, 0x1B, 0x00, b'z', 0x00, b'h', 0x00, 0x1B, 0x4E, 0x2D
            ]),
            "中"
        );
    }
}
