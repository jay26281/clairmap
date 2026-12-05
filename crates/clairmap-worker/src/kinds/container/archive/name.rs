//! 成员名的解码（ADR-0036 D64 第 1、2 点）：ZIP 条目名与注释、tar 的路径、7z 的 UTF-16 名。
//!
//! 判定顺序（D64）：
//! - ZIP：通用标志位 11（UTF-8）置位 → UTF-8；有 Info-ZIP 的 Unicode Path 扩展字段（0x7075）且它的 CRC 对得上原名 →
//!   用扩展字段里的 UTF-8 名；名称是严格合法的 UTF-8 且含非 ASCII → UTF-8；否则严格 GB18030 成功 → GB18030；否则 CP437。
//! - tar：PAX 的 `path` → UTF-8；其余同 ZIP 的后三步。
//! - 7z：UTF-16LE。
//!
//! [`DecodedName::raw`] 的语义（任务说明）：**名称的原始字节不是严格合法的 UTF-8 时都带**（不只是解码有损时——成员出处的 ID
//! 由无损字节派生，契约 [`ChildRef::name_raw`](clairmap_contracts::ir::ChildRef)）。原始字节本就是严格 UTF-8 时不带
//! `name_raw`，核心用展示名的 UTF-8 字节。7z 的原生编码是 UTF-16LE：它的字节几乎总含 NUL（严格 UTF-8 里 NUL 合法，但
//! 解出来的不是这个名称），所以一律带 UTF-16LE 原始字节与 `utf-16` 标记。
//!
//! CP437 不在 `encoding_rs` 里（WHATWG 编码表没有它），这里用一张 128 项的映射表（高位字节 → Unicode 码点）。
//! 只认这四种编码，与 D52 第 8 点一致；Big5、Shift-JIS 的名称会解成乱码，是已知限制（D64 第 4 点）。

use clairmap_contracts::ir::NameEncoding;

/// 解码后的成员名。
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct DecodedName {
    /// 展示形式（合法 UTF-8；原样保留 `../`、绝对路径、盘符与控制字符）。
    pub(crate) text: String,
    /// 原始字节：名称的原始字节不是严格合法的 UTF-8 时给出（至多 4096 字节；超出时调用方丢弃）。
    pub(crate) raw: Option<Vec<u8>>,
    /// `raw` 解码成 `text` 时用的编码；没有 `raw` 时为 `None`。
    pub(crate) encoding: Option<NameEncoding>,
}

impl DecodedName {
    /// 展示名是严格 UTF-8（没有原始字节）。
    pub(crate) fn utf8(text: String) -> Self {
        Self {
            text,
            raw: None,
            encoding: None,
        }
    }

    /// 由给定的展示文本与原始字节构造：原始字节严格合法 UTF-8 时只留展示名（`raw` 为 `None`）。
    fn with_raw(text: String, raw: Vec<u8>, encoding: NameEncoding) -> Self {
        if is_strict_utf8(&raw) {
            Self {
                text,
                raw: None,
                encoding: None,
            }
        } else {
            Self {
                text,
                raw: Some(raw),
                encoding: Some(encoding),
            }
        }
    }

    /// 截到至多 `max` 字节（在字符边界上），用于 `max_string` 限额。返回是否截断过。
    pub(crate) fn truncate_to(&mut self, max: usize) -> bool {
        if self.text.len() <= max {
            return false;
        }
        let mut end = max;
        while end > 0 && !self.text.is_char_boundary(end) {
            end -= 1;
        }
        self.text.truncate(end);
        true
    }
}

/// 严格合法 UTF-8（不做替换）。
fn is_strict_utf8(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes).is_ok()
}

/// 按 ZIP 的后三步判定（D64 第 1 点）：严格 UTF-8 且含非 ASCII → UTF-8；严格 GB18030 → GB18030；否则 CP437。
/// 纯 ASCII 走 UTF-8（不带原始字节）。
pub(crate) fn decode_fallback(raw: &[u8]) -> DecodedName {
    if raw.is_empty() {
        return DecodedName::utf8(String::new());
    }
    if let Ok(text) = std::str::from_utf8(raw) {
        // 严格 UTF-8（含纯 ASCII）：用 UTF-8，不带原始字节。D64 的“含非 ASCII”只是说明不少工具不置标志位，
        // 纯 ASCII 本来就是 UTF-8。
        return DecodedName::utf8(text.to_owned());
    }
    if let Some(text) = crate::kinds::text::encoding::strict_gb18030(raw) {
        return DecodedName::with_raw(text, raw.to_vec(), NameEncoding::Gb18030);
    }
    DecodedName::with_raw(cp437(raw), raw.to_vec(), NameEncoding::Cp437)
}

/// ZIP 条目名（D64 第 1 点）：`utf8_flag` 是通用标志位 11；`unicode_path` 是校验过 CRC 的 Unicode Path 扩展字段里的
/// UTF-8 名字节。`unicode_path` 由调用方先验证版本与 CRC。
pub(crate) fn decode_zip(raw: &[u8], utf8_flag: bool, unicode_path: Option<&[u8]>) -> DecodedName {
    if let Some(path) = unicode_path {
        // Unicode Path 字段按 Info-ZIP 规范是 UTF-8；不合法的字节退回有名的规则，不整条丢。
        if let Ok(text) = std::str::from_utf8(path) {
            return DecodedName::utf8(text.to_owned());
        }
        if let Some(text) = crate::kinds::text::encoding::strict_gb18030(path) {
            return DecodedName::with_raw(text, path.to_vec(), NameEncoding::Gb18030);
        }
        return DecodedName::with_raw(cp437(path), path.to_vec(), NameEncoding::Cp437);
    }
    if utf8_flag {
        // 标志位说 UTF-8：不合法的字节按替换解出（`name_raw` 带上原始字节），不退回别的编码。
        let text = String::from_utf8_lossy(raw).into_owned();
        return DecodedName::with_raw(text, raw.to_vec(), NameEncoding::Utf8);
    }
    decode_fallback(raw)
}

/// 严格 UTF-8 的名字节（PAX 的 `path`、7z 之外的 UTF-8 声明）：不合法时退回 [`decode_fallback`]。
pub(crate) fn decode_declared_utf8(raw: &[u8]) -> DecodedName {
    match std::str::from_utf8(raw) {
        Ok(text) => DecodedName::utf8(text.to_owned()),
        Err(_) => decode_fallback(raw),
    }
}

/// 7z 的 UTF-16LE 名：带 BOM 不带都可；不配对的代理项换成 U+FFFD。原始字节一律带上（见模块说明）。
pub(crate) fn decode_utf16le(raw: &[u8]) -> DecodedName {
    let (pairs, rest) = raw.as_chunks::<2>();
    let mut units = Vec::with_capacity(pairs.len() + usize::from(!rest.is_empty()));
    for pair in pairs {
        units.push(u16::from_le_bytes(*pair));
    }
    // 末尾落单的字节按 U+FFFD 处理（`from_utf16_lossy` 会替换不配对的部分）
    if let [last] = rest {
        units.push(u16::from_le_bytes([*last, 0]));
    }
    let text = String::from_utf16_lossy(&units);
    DecodedName {
        text,
        raw: Some(raw.to_vec()),
        encoding: Some(NameEncoding::Utf16),
    }
}

/// Unicode Path 扩展字段（ZIP 0x7075）的解析结果：版本与 CRC 都对得上时给出 UTF-8 名字节。
pub(crate) fn unicode_path(extra: &[u8], raw_name: &[u8]) -> Option<Vec<u8>> {
    let mut rest = extra;
    while rest.len() >= 4 {
        let id = u16::from_le_bytes([rest[0], rest[1]]);
        let size = usize::from(u16::from_le_bytes([rest[2], rest[3]]));
        let body = rest.get(4..4 + size)?;
        rest = rest.get(4 + size..)?;
        if id != 0x7075 || body.len() < 5 || body[0] != 1 {
            continue;
        }
        let crc = u32::from_le_bytes([body[1], body[2], body[3], body[4]]);
        if crc == crc32(raw_name) {
            return Some(body[5..].to_vec());
        }
    }
    None
}

/// ZIP / gzip 用的 CRC-32（ISO-HDLC，反射多项式 0xEDB88320）：Unicode Path 的校验、ZipCrypto 的密钥更新与
/// 成员数据的校验共用一张表。
pub(crate) fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for byte in bytes {
        crc = (crc >> 8) ^ CRC_TABLE[((crc ^ u32::from(*byte)) & 0xFF) as usize];
    }
    !crc
}

/// 逐字节的 CRC-32 状态（ZipCrypto 的密钥更新与成员流校验用）。
pub(crate) struct Crc32 {
    value: u32,
}

impl Crc32 {
    pub(crate) fn update(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.value =
                (self.value >> 8) ^ CRC_TABLE[((self.value ^ u32::from(*byte)) & 0xFF) as usize];
        }
    }

    /// 单个字节的原始状态推进（ZipCrypto 的两个密钥都用它；本版只有测试用它）。
    #[cfg(test)]
    pub(crate) fn update_byte(value: u32, byte: u8) -> u32 {
        (value >> 8) ^ CRC_TABLE[((value ^ u32::from(byte)) & 0xFF) as usize]
    }
}

/// CRC-32 的查表（反射多项式 0xEDB88320），编译期生成。
const CRC_TABLE: [u32; 256] = {
    let mut table = [0_u32; 256];
    let mut i = 0_usize;
    while i < 256 {
        let mut crc = i as u32;
        let mut bit = 0;
        while bit < 8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
            bit += 1;
        }
        table[i] = crc;
        i += 1;
    }
    table
};

/// CP437 的高位（0x80–0xFF）映射，下标是 `byte - 0x80`。来自 Unicode 的 IBM437 映射表（纯数据）。
const CP437_HIGH: [char; 128] = [
    'Ç', 'ü', 'é', 'â', 'ä', 'à', 'å', 'ç', 'ê', 'ë', 'è', 'ï', 'î', 'ì', 'Ä', 'Å', 'É', 'æ', 'Æ',
    'ô', 'ö', 'ò', 'û', 'ù', 'ÿ', 'Ö', 'Ü', '¢', '£', '¥', '₧', 'ƒ', 'á', 'í', 'ó', 'ú', 'ñ', 'Ñ',
    'ª', 'º', '¿', '⌐', '¬', '½', '¼', '¡', '«', '»', '░', '▒', '▓', '│', '┤', '╡', '╢', '╖', '╕',
    '╣', '║', '╗', '╝', '╜', '╛', '┐', '└', '┴', '┬', '├', '─', '┼', '╞', '╟', '╚', '╔', '╩', '╦',
    '╠', '═', '╬', '╧', '╨', '╤', '╥', '╙', '╘', '╒', '╓', '╫', '╪', '┘', '┌', '█', '▄', '▌', '▐',
    '▀', 'α', 'ß', 'Γ', 'π', 'Σ', 'σ', 'µ', 'τ', 'Φ', 'Θ', 'Ω', 'δ', '∞', 'φ', 'ε', '∩', '≡', '±',
    '≥', '≤', '⌠', '⌡', '÷', '≈', '°', '∙', '·', '√', 'ⁿ', '²', '■', '\u{A0}',
];

/// 按 CP437 解码（0x00–0x7F 原样，0x80–0xFF 查表）。控制字符保留原值。
pub(crate) fn cp437(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for byte in bytes {
        if *byte < 0x80 {
            out.push(char::from(*byte));
        } else {
            out.push(CP437_HIGH[usize::from(*byte - 0x80)]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // REQ: ING-010（ZIP 条目名的判定顺序：标志位、Unicode Path、严格 UTF-8、GB18030、CP437，D64 第 1 点）
    #[test]
    fn ing_010_zip_names_follow_the_four_step_order() {
        // 标志位 11：UTF-8
        let utf8 = decode_zip("报告.txt".as_bytes(), true, None);
        assert_eq!(utf8.text, "报告.txt");
        assert_eq!(utf8.encoding, None);
        // 不置位但严格 UTF-8 且含非 ASCII：仍按 UTF-8（不少工具不置位）
        let naive = decode_zip("报告.txt".as_bytes(), false, None);
        assert_eq!(naive.text, "报告.txt");
        assert_eq!(naive.encoding, None, "严格 UTF-8 不带 name_raw");
        // 纯 ASCII：UTF-8，没有原始字节
        let ascii = decode_zip(b"a.txt", false, None);
        assert_eq!(ascii.text, "a.txt");
        assert!(ascii.raw.is_none());
        // GBK（不置位）：GB18030 解码成功，原始字节带上
        let gbk = [0xB1, 0xA8, 0xB8, 0xE6, b'.', b't', b'x', b't'];
        let decoded = decode_zip(&gbk, false, None);
        assert_eq!(decoded.text, "报告.txt");
        assert_eq!(decoded.encoding, Some(NameEncoding::Gb18030));
        assert_eq!(decoded.raw.as_deref(), Some(&gbk[..]));
        // CP437 退路：GB18030 解不了的字节（0x82 后没有合法的尾字节）
        let cp = [0x82_u8];
        let decoded = decode_zip(&cp, false, None);
        assert_eq!(decoded.text, "é");
        assert_eq!(decoded.encoding, Some(NameEncoding::Cp437));
        assert_eq!(decoded.raw.as_deref(), Some(&cp[..]));
    }

    // REQ: ING-010（Info-ZIP Unicode Path 扩展字段：版本与 CRC 都对得上才用）
    #[test]
    fn ing_010_unicode_path_extra_field_is_used_only_with_a_matching_crc() {
        let raw = [0xB1, 0xA8, 0xB8, 0xE6, b'.', b't', b'x', b't'];
        let mut body = vec![1];
        body.extend_from_slice(&crc32(&raw).to_le_bytes());
        body.extend_from_slice("报告.txt".as_bytes());
        let mut extra = Vec::new();
        extra.extend_from_slice(&0x7075_u16.to_le_bytes());
        extra.extend_from_slice(&(body.len() as u16).to_le_bytes());
        extra.extend_from_slice(&body);
        let found = unicode_path(&extra, &raw).expect("CRC 对得上");
        assert_eq!(found, "报告.txt".as_bytes());

        let decoded = decode_zip(&raw, false, Some(&found));
        assert_eq!(decoded.text, "报告.txt");
        assert!(decoded.raw.is_none(), "Unicode Path 是严格 UTF-8");

        // CRC 不对：不用
        assert!(unicode_path(&extra, b"other").is_none());
        // 版本不是 1：不用
        let mut wrong_version = extra.clone();
        wrong_version[4] = 2;
        assert!(unicode_path(&wrong_version, &raw).is_none());
    }

    // REQ: ING-010（CP437 表与 7z 的 UTF-16LE）
    #[test]
    fn ing_010_cp437_table_and_utf16_names() {
        assert_eq!(cp437(b"hello"), "hello");
        assert_eq!(cp437(&[0x80]), "Ç");
        assert_eq!(cp437(&[0xE1]), "ß");
        assert_eq!(cp437(&[0xFF]), "\u{A0}");
        let raw: Vec<u8> = "报告.txt"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let decoded = decode_utf16le(&raw);
        assert_eq!(decoded.text, "报告.txt");
        assert_eq!(decoded.encoding, Some(NameEncoding::Utf16));
        assert_eq!(decoded.raw.as_deref(), Some(&raw[..]));
        // 不配对的代理项换成 U+FFFD，不 panic
        let broken = [0x00, 0xD8, b'a', 0];
        assert_eq!(decode_utf16le(&broken).text, "\u{FFFD}a");
    }

    // REQ: ING-010（超长名称在字符边界上截断）
    #[test]
    fn ing_010_names_are_truncated_on_character_boundaries() {
        let mut decoded = decode_fallback("甲乙丙".as_bytes());
        assert!(decoded.truncate_to(7));
        assert_eq!(decoded.text, "甲乙");
        assert!(!decoded.truncate_to(64));
    }
}
