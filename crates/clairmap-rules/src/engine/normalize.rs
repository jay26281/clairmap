//! 全半角归一与偏移对照（裁决 V5）。
//!
//! 关键词匹配前把文本里的全角 ASCII（U+FF01–U+FF5E）换成对应的半角、全角空格（U+3000）换成空格，
//! 词条在加载时做同样的归一；原文不改，命中位置映射回原文的 UTF-8 字节偏移。
//! 每个被替换的字符在原文里占 3 字节、在归一后的文本里占 1 字节，所以某个归一后的偏移换回原文，
//! 只要看它之前有多少个被替换的字符：每个加 2。

#[cfg(test)]
use std::ops::Range;

/// 归一后的文本与它到原文的偏移对照。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Normalized {
    /// 归一后的文本；原文没有全角字符时它是空的，直接用原文。
    pub text: String,
    /// 被替换的字符在归一后的文本里的起点，递增。
    replaced_at: Vec<usize>,
    /// 原文的字节数。
    original_len: usize,
}

impl Normalized {
    /// 归一 `text`。没有全角字符时返回的 `text` 是空的（调用方直接用原文，偏移不必换算）。
    pub fn new(text: &str) -> Self {
        let mut out = String::with_capacity(text.len());
        let mut replaced_at = Vec::new();
        if has_fullwidth(text) {
            for (_, c) in text.char_indices() {
                match fullwidth_to_ascii(c) {
                    Some(ascii) => {
                        replaced_at.push(out.len());
                        out.push(ascii);
                    }
                    None => out.push(c),
                }
            }
        }
        Self {
            text: out,
            replaced_at,
            original_len: text.len(),
        }
    }

    /// 文本是否变了。
    #[cfg(test)]
    pub fn changed(&self) -> bool {
        !self.replaced_at.is_empty()
    }

    /// 归一后的偏移换回原文的偏移；越界的偏移夹到原文末尾。
    pub fn original(&self, offset: usize) -> usize {
        if self.replaced_at.is_empty() {
            return offset;
        }
        if offset >= self.text.len() {
            return self.original_len;
        }
        let replaced_before = self.replaced_at.partition_point(|&at| at < offset);
        offset + 2 * replaced_before
    }

    /// 归一后的区间换回原文的区间。
    #[cfg(test)]
    pub fn original_span(&self, range: Range<usize>) -> Range<usize> {
        self.original(range.start)..self.original(range.end)
    }
}

/// 文本里是否有需要归一的字符。
pub(crate) fn has_fullwidth(text: &str) -> bool {
    text.chars()
        .any(|c| ('\u{FF01}'..='\u{FF5E}').contains(&c) || c == '\u{3000}')
}

/// 全角 ASCII 换半角：U+FF01–U+FF5E 减去 0xFEE0，全角空格换成空格。其余字符返回 `None`。
fn fullwidth_to_ascii(c: char) -> Option<char> {
    match c {
        '\u{3000}' => Some(' '),
        '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0),
        _ => None,
    }
}

/// 词条的归一形式（加载时做一次）：没有全角字符时借用原词。
pub(crate) fn normalize_term(term: &str) -> std::borrow::Cow<'_, str> {
    if has_fullwidth(term) {
        std::borrow::Cow::Owned(Normalized::new(term).text)
    } else {
        std::borrow::Cow::Borrowed(term)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ext_001_fullwidth_normalization_maps_offsets_back() {
        let original = "Ｐａｓｓｗｏｒｄ：Ａｄｍｉｎ　abc密码";
        assert_eq!(original.len(), 54);
        let normalized = Normalized::new(original);
        assert!(normalized.changed());
        assert_eq!(normalized.text, "Password:Admin abc密码");
        // 每个全角字符 3 字节换成 1 字节：9 + 5 + 1 = 15 个。
        assert_eq!(normalized.replaced_at.len(), 15);
        assert_eq!(
            normalized.replaced_at,
            [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14]
        );
        // 归一后的 "Admin" 在 9..14，换回原文是 27..42。
        let admin = normalized.text.find("Admin").expect("Admin");
        let back = normalized.original_span(admin..admin + 5);
        assert_eq!(back, 27..42);
        assert_eq!(&original[back.clone()], "Ａｄｍｉｎ");
        assert_eq!(normalized.original(0), 0);
        assert_eq!(normalized.original(8), 24, "全角冒号的起点");
        assert_eq!(
            &original[normalized.original(8)..normalized.original(9)],
            "："
        );
        // 归一后的 14 是空格（原文的全角空格），之后是半角的 abc 与汉字。
        assert_eq!(normalized.original(14), 42);
        assert_eq!(normalized.original(15), 45);
        assert_eq!(normalized.original(16), 46);
        assert_eq!(normalized.original(18), 48, "密码的起点");
        assert_eq!(normalized.original(21), 51);
        assert_eq!(normalized.original(1000), 54, "越界的偏移夹到末尾");
        assert_eq!(normalized.original(normalized.text.len()), 54);
        // 逐个字符边界核对。
        let mut at = 0;
        for c in normalized.text.chars() {
            let start = normalized.original(at);
            assert!(original.is_char_boundary(start), "{at}");
            let end = normalized.original(at + c.len_utf8());
            let source = original[start..].chars().next().expect("字符");
            if end - start == c.len_utf8() {
                assert_eq!(source, c, "归一不改变半角与汉字字符");
            } else {
                assert_eq!(end - start, source.len_utf8());
                assert_eq!(
                    fullwidth_to_ascii(source),
                    Some(c),
                    "全角 ASCII 换成对应的半角"
                );
            }
            at += c.len_utf8();
        }
    }

    #[test]
    fn ext_001_text_without_fullwidth_is_untouched() {
        let normalized = Normalized::new("password: Admin 密码");
        assert!(!normalized.changed());
        assert!(normalized.text.is_empty());
        assert_eq!(normalized.original(3), 3);
        assert_eq!(normalize_term("ＡＫＩＡ"), "AKIA");
        assert!(matches!(
            normalize_term("AKIA"),
            std::borrow::Cow::Borrowed("AKIA")
        ));
        assert!(has_fullwidth("xＡy"));
        assert!(!has_fullwidth("xAy 中文"));
        assert!(has_fullwidth("全角　空格"));
        assert_eq!(Normalized::new("ａ！ｚ").text, "a!z");
    }
}
