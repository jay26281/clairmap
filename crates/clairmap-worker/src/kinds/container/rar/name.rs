//! RAR 成员名的解码（ADR-0036 D64 第 2 点）。
//!
//! - RAR5 的名称是头部里的 UTF-8：严格合法就用它（不带原始字节）；不合法时按后三步退回；
//! - RAR4 的名称是本地代码页的字节：头部带 Unicode 名字段并解出了名字就用它（UTF-16LE，原始字节一律带上，
//!   与 7z 的规则一致）；否则严格 UTF-8 → 严格 GB18030 → CP437（同 ZIP 的后三步）。
//!
//! 名称与平台无关：同一个压缩包在 Windows 与 Linux 上得到同样的展示名与原始字节（成员出处的 ID 由原始字节派生）。
//! 这里只用头部里的原始字节与 RAR4 Unicode 名字段**解码后**的 UTF-16（补丁在 UnRAR 按所在平台换算之前记下的），
//! 不用 UnRAR 换算过的宽字符名——它随后被换成本平台的分隔符（Windows 上是反斜杠），在 Windows 上还会把冒号换成
//! 下划线、做 Unicode 预组合。分隔符取 UnRAR 在 Unix 上的规则：RAR5 头部里存的就是 `/`，照原样（Unix 上打的包里
//! 文件名自带的 `\` 也照原样）；RAR4 把 `\` 与 `/` 都当路径分隔符，一律写成 `/`。
//!
//! [`DecodedName::raw`] 的语义：名称的原始字节不是严格合法的 UTF-8 时都带（成员出处的 ID 由无损字节派生，
//! 契约 [`ChildRef::name_raw`](clairmap_contracts::ir::ChildRef)）；原始字节本就是严格 UTF-8 时不带。
//! CP437 不在 `encoding_rs` 里，这里用一张 128 项的映射表。只认这四种编码（D64 第 4 点）：Big5、Shift-JIS 的名称
//! 在没有 Unicode 字段的 RAR4 里会解成乱码，是已知限制。名称是不可信文本：只进 `String` 字段，从不当作路径。

use clairmap_contracts::ir::NameEncoding;

/// 解码后的成员名。
#[derive(Clone, PartialEq, Eq)]
pub(super) struct DecodedName {
    /// 展示形式（合法 UTF-8；原样保留 `../`、绝对路径、盘符与控制字符）。
    pub(super) text: String,
    /// 原始字节：名称的原始字节不是严格合法的 UTF-8 时给出（发射器只保留至多 4096 字节）。
    pub(super) raw: Option<Vec<u8>>,
    /// `raw` 解码成 `text` 时用的编码；没有 `raw` 时为 `None`。
    pub(super) encoding: Option<NameEncoding>,
}

impl DecodedName {
    /// 由给定的展示文本与原始字节构造：原始字节严格合法 UTF-8 时只留展示名（`raw` 为 `None`）。
    fn with_raw(text: String, raw: &[u8], encoding: NameEncoding) -> Self {
        if std::str::from_utf8(raw).is_ok() {
            Self {
                text,
                raw: None,
                encoding: None,
            }
        } else {
            Self {
                text,
                raw: Some(raw.to_vec()),
                encoding: Some(encoding),
            }
        }
    }

    /// 截到至多 `max` 字节（在字符边界上），用于 `max_string` 限额。返回是否截断过。
    pub(super) fn truncate_to(&mut self, max: usize) -> bool {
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

/// 后三步（D64 第 2 点）：严格 UTF-8 → UTF-8；严格 GB18030 → GB18030；否则 CP437。纯 ASCII 走 UTF-8。
pub(super) fn decode_fallback(raw: &[u8]) -> DecodedName {
    if let Ok(text) = std::str::from_utf8(raw) {
        return DecodedName {
            text: text.to_owned(),
            raw: None,
            encoding: None,
        };
    }
    if let Some(text) = crate::kinds::text::encoding::strict_gb18030(raw) {
        return DecodedName::with_raw(text, raw, NameEncoding::Gb18030);
    }
    DecodedName::with_raw(cp437(raw), raw, NameEncoding::Cp437)
}

/// RAR5 的名称（头部里声明为 UTF-8）。
pub(super) fn decode_rar5(raw: &[u8]) -> DecodedName {
    decode_fallback(raw)
}

/// RAR4 的名称：`unicode` 是 Unicode 名字段解码后的 UTF-16LE 字节（有且解出了名字才给）。两条路都把分隔符写成 `/`。
pub(super) fn decode_rar4(raw: &[u8], unicode: Option<&[u8]>) -> DecodedName {
    match unicode {
        Some(units) => {
            let mut text = utf16le(units);
            slash_separators(&mut text);
            DecodedName {
                text,
                raw: Some(units.to_vec()),
                encoding: Some(NameEncoding::Utf16),
            }
        }
        None => {
            let mut name = decode_fallback(raw);
            slash_separators(&mut name.text);
            name
        }
    }
}

/// RAR4 的分隔符：UnRAR 在 Unix 上的规则，`\` 与 `/` 都是路径分隔符，一律写成 `/`（Windows 上打的包存的是 `\`）。
/// 只动展示名：原始字节照压缩包里存的。
fn slash_separators(text: &mut String) {
    if text.contains('\\') {
        *text = text.replace('\\', "/");
    }
}

/// UTF-16LE 解码：不配对的代理项换成 U+FFFD；末尾落单的一个字节按低字节处理。不 panic。
pub(super) fn utf16le(raw: &[u8]) -> String {
    let mut units = Vec::with_capacity(raw.len() / 2 + 1);
    let (pairs, rest) = raw.as_chunks::<2>();
    for pair in pairs {
        units.push(u16::from_le_bytes(*pair));
    }
    if let [last] = rest {
        units.push(u16::from_le_bytes([*last, 0]));
    }
    String::from_utf16_lossy(&units)
}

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
pub(super) fn cp437(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for byte in bytes {
        out.push(if *byte < 0x80 {
            char::from(*byte)
        } else {
            CP437_HIGH[usize::from(*byte - 0x80)]
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // REQ: ING-010（RAR4 的名称：有 Unicode 名字段用它；没有则严格 UTF-8 → GB18030 → CP437，D64 第 2 点）
    #[test]
    fn ing_010_rar4_names_prefer_the_unicode_field_then_fall_back() {
        let gbk = [0xB1, 0xA8, 0xB8, 0xE6, b'.', b't', b'x', b't'];
        // 没有 Unicode 字段：GB18030 解码成功，原始字节带上
        let plain = decode_rar4(&gbk, None);
        assert_eq!(plain.text, "报告.txt");
        assert_eq!(plain.encoding, Some(NameEncoding::Gb18030));
        assert_eq!(plain.raw.as_deref(), Some(&gbk[..]));
        // 纯 ASCII：UTF-8，没有原始字节
        let ascii = decode_rar4(b"a.txt", None);
        assert_eq!(ascii.text, "a.txt");
        assert!(ascii.raw.is_none());
        // GB18030 也解不了的字节（0x82 后面没有合法的尾字节）：CP437
        let cp = [0x82_u8];
        let decoded = decode_rar4(&cp, None);
        assert_eq!(decoded.text, "é");
        assert_eq!(decoded.encoding, Some(NameEncoding::Cp437));
        // 有 Unicode 名字段（Shift-JIS 的本地名 + UTF-16 的 Unicode 名）：用 Unicode 字段，原始字节是 UTF-16LE
        let units: Vec<u8> = "新しいフォルダ.txt"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let decoded = decode_rar4(&gbk, Some(&units));
        assert_eq!(decoded.text, "新しいフォルダ.txt");
        assert_eq!(decoded.encoding, Some(NameEncoding::Utf16));
        assert_eq!(decoded.raw.as_deref(), Some(&units[..]));
        // Unicode 字段是纯 ASCII 时也带 UTF-16LE 原始字节（字节里全是 NUL，本来就不是这个名称的 UTF-8 形式）
        let decoded = decode_rar4(b"test.txt", Some(&[b't', 0, b'e', 0, b's', 0, b't', 0]));
        assert_eq!(decoded.text, "test");
        assert_eq!(decoded.encoding, Some(NameEncoding::Utf16));
    }

    // REQ: ING-010（RAR5 的名称是 UTF-8；不合法时按后三步退回）
    #[test]
    fn ing_010_rar5_names_are_utf8_with_the_fallback_chain() {
        let utf8 = decode_rar5("报告.txt".as_bytes());
        assert_eq!(utf8.text, "报告.txt");
        assert!(utf8.raw.is_none());
        let gbk = [0xB1, 0xA8, 0xB8, 0xE6];
        let decoded = decode_rar5(&gbk);
        assert_eq!(decoded.text, "报告");
        assert_eq!(decoded.encoding, Some(NameEncoding::Gb18030));
        // 不配对的代理项换成 U+FFFD，不 panic
        assert_eq!(utf16le(&[0x00, 0xD8, b'a', 0]), "\u{FFFD}a");
        assert_eq!(utf16le(b"a"), "a");
        assert_eq!(cp437(b"hello"), "hello");
        assert_eq!(cp437(&[0xFF]), "\u{A0}");
    }

    // REQ: ING-010（成员名与平台无关：RAR4 的 `\` 在哪个平台上都写成 `/`，Unicode 名字段与原始字节两条路同一个规则，
    // 原始字节不换；RAR5 照原样，Unix 文件名自带的 `\` 也照原样。不依赖 UnRAR 换算过的宽字符名）
    #[test]
    fn ing_010_rar4_separators_are_slashes_on_every_platform() {
        let raw = b"dir\\sub\\file.txt";
        let units: Vec<u8> = "表だよ\\新しいフォルダ\\ファイル.txt"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        let from_field = decode_rar4(raw, Some(&units));
        assert_eq!(from_field.text, "表だよ/新しいフォルダ/ファイル.txt");
        assert_eq!(from_field.raw.as_deref(), Some(&units[..]));
        assert_eq!(from_field.encoding, Some(NameEncoding::Utf16));
        let fallback = decode_rar4(raw, None);
        assert_eq!(fallback.text, "dir/sub/file.txt");
        assert!(fallback.raw.is_none(), "纯 ASCII 的原始字节不跟");
        // 本来就是 `/` 的不变；GBK 的退回路径也换分隔符
        assert_eq!(decode_rar4(b"a/b", None).text, "a/b");
        let gbk = [0xB1, 0xA8, 0xB8, 0xE6, b'\\', b'a', b'.', b't', b'x', b't'];
        assert_eq!(decode_rar4(&gbk, None).text, "报告/a.txt");
        // RAR5：头部里存的是什么就是什么
        assert_eq!(
            decode_rar5(b"dir\\sub\\file.txt").text,
            "dir\\sub\\file.txt"
        );
        assert_eq!(decode_rar5(b"dir/sub/file.txt").text, "dir/sub/file.txt");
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
