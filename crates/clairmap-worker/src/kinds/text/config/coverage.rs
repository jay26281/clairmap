//! 发块前核对解码后的源文。每个位置只有在解析器交代了对应内容后才标记。

use std::ops::Range;

use super::ConfigFormat;

#[derive(Default)]
pub(crate) struct Coverage {
    // 每个源字节只占一位。长值和长注释可以按整字设置。
    words: Vec<u64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct MissingLines {
    pub(crate) first: usize,
    pub(crate) count: usize,
}

impl Coverage {
    pub(crate) fn new(len: usize) -> Self {
        Self {
            words: vec![0; len.div_ceil(64)],
        }
    }

    /// 值、键、正文、合法的语法或已计入略去的原文区间。
    pub(crate) fn mark(&mut self, range: Range<usize>) {
        if range.is_empty() || self.words.is_empty() {
            return;
        }
        let first = range.start / 64;
        let last = (range.end - 1) / 64;
        let Some(words) = self.words.get_mut(first..=last) else {
            return;
        };
        let start_mask = u64::MAX << (range.start % 64);
        let end_mask = u64::MAX >> (63 - (range.end - 1) % 64);
        if words.len() == 1 {
            words[0] |= start_mask & end_mask;
        } else if let Some((start, rest)) = words.split_first_mut()
            && let Some((end, middle)) = rest.split_last_mut()
        {
            *start |= start_mask;
            middle.fill(u64::MAX);
            *end |= end_mask;
        }
    }

    pub(crate) fn missing(&self, text: &str, format: ConfigFormat) -> Option<MissingLines> {
        // 这些定界符只在相应格式的语法已通过解析时才算已交代；键名等仍须能对上。
        let delimiters = match format {
            ConfigFormat::Json => "{}[],:",
            ConfigFormat::Yaml => "{}[],:-?|>+",
            ConfigFormat::Toml => "{}[],=.",
            _ => "",
        };
        let mut offset = 0;
        let mut missing: Option<MissingLines> = None;
        for (index, line) in text.split_inclusive('\n').enumerate() {
            if line.char_indices().any(|(index, ch)| {
                !ch.is_whitespace()
                    && !delimiters.contains(ch)
                    && (offset + index..offset + index + ch.len_utf8())
                        .any(|byte| self.words[byte / 64] & (1 << (byte % 64)) == 0)
            }) {
                let missing = missing.get_or_insert(MissingLines {
                    first: index + 1,
                    count: 0,
                });
                missing.count += 1;
            }
            offset += line.len();
        }
        missing
    }
}
