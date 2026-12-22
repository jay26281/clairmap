//! 发块前核对解码后的源文。每个位置只有在解析器交代了对应内容后才标记。

use std::ops::Range;

use clairmap_contracts::ir::{BlockKind, Locator};

use super::super::blocks::BlockSpec;
use super::ConfigFormat;

// 通常至少五行已交代的正文才支持一行补文。无日志迹象、且有可信赋值的 INI 可以保留一半未覆盖的原文。
const DEFAULT_RATIO_DENOMINATOR: usize = 6;
const ASSIGNMENT_RATIO_DENOMINATOR: usize = 2;

#[derive(Default)]
pub(crate) struct Coverage {
    // 每个源字节只占一位。长值和长注释可以按整字设置。
    words: Vec<u64>,
    ini_assignments: u8,
    ini_log_prefix: bool,
    omitted_rows: Vec<u64>,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct MissingLines {
    pub(crate) first: usize,
    pub(crate) count: usize,
    total: usize,
    ratio_denominator: usize,
    // 先决定是否保留结构，再为有缺口的行出补文。每行只用一位。
    rows: Vec<u64>,
}

impl MissingLines {
    pub(crate) fn needs_plain_text(&self) -> bool {
        self.count > self.total / self.ratio_denominator
    }

    pub(crate) fn rows(&self) -> impl Iterator<Item = usize> + '_ {
        self.rows.iter().enumerate().flat_map(|(index, word)| {
            (0..64).filter_map(move |bit| (word & (1 << bit) != 0).then_some(index * 64 + bit))
        })
    }

    pub(crate) fn notice(self, action: &str) -> BlockSpec {
        BlockSpec::new(
            BlockKind::Metadata {
                name: "config.line_coverage".to_owned(),
            },
            format!(
                "结构化解析没通过逐行核对，{action}。首个未交代行 {}，共 {} 行。",
                self.first, self.count,
            ),
            Locator::default(),
        )
    }
}

impl Coverage {
    pub(crate) fn new(len: usize) -> Self {
        Self {
            words: vec![0; len.div_ceil(64)],
            ..Self::default()
        }
    }

    pub(crate) fn ini_assignment(&mut self) {
        self.ini_assignments = self.ini_assignments.saturating_add(1);
    }

    pub(crate) fn ini_log_prefix(&mut self) {
        self.ini_log_prefix = true;
    }

    pub(crate) fn omit_line(&mut self, row: usize, range: Range<usize>) {
        self.mark(range);
        set_row(&mut self.omitted_rows, row);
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

    /// 逐行核对，记录有未交代原文的行。
    pub(crate) fn missing(&self, text: &str, format: ConfigFormat) -> Option<MissingLines> {
        let delimiters = delimiters(format);
        let mut offset = 0;
        let mut first = 0;
        let mut count = 0;
        let mut total = 0;
        let mut rows = Vec::new();
        let ratio_denominator =
            if format == ConfigFormat::Ini && self.ini_assignments >= 2 && !self.ini_log_prefix {
                ASSIGNMENT_RATIO_DENOMINATOR
            } else {
                DEFAULT_RATIO_DENOMINATOR
            };
        for (index, raw) in text.split_inclusive('\n').enumerate() {
            let line = raw.trim_end_matches(['\r', '\n']);
            let source = line.trim_start();
            let missing = line.char_indices().any(|(index, ch)| {
                !ch.is_whitespace() && !delimiters.contains(ch) && !self.marked(offset + index, ch)
            });
            if missing {
                if count == 0 {
                    first = index + 1;
                }
                count += 1;
                set_row(&mut rows, index);
            }
            // 空行、已交代的 INI 整行注释及明确省略的行都不为结构提供证据。
            let omitted = self
                .omitted_rows
                .get(index / 64)
                .is_some_and(|word| word & (1 << (index % 64)) != 0);
            if missing
                || (!omitted
                    && !source.is_empty()
                    && !(format == ConfigFormat::Ini && source.starts_with([';', '#'])))
            {
                total += 1;
            }
            offset += raw.len();
        }
        (count > 0).then_some(MissingLines {
            first,
            count,
            total,
            ratio_denominator,
            rows,
        })
    }

    /// 只补一行中还未交代的原文。同一行可以有几个相隔的区间。
    pub(crate) fn visit_line(
        &self,
        line: &str,
        offset: usize,
        format: ConfigFormat,
        mut visit: impl FnMut(Range<usize>),
    ) {
        let delimiters = delimiters(format);
        let mut start = offset;
        let mut text_missing = false;
        for (index, ch) in line.char_indices() {
            let at = offset + index;
            if self.marked(at, ch) {
                if text_missing {
                    visit(start..at);
                    text_missing = false;
                }
                start = at + ch.len_utf8();
            } else {
                text_missing |= !ch.is_whitespace() && !delimiters.contains(ch);
            }
        }
        if text_missing {
            visit(start..offset + line.len());
        }
    }

    fn marked(&self, at: usize, ch: char) -> bool {
        (at..at + ch.len_utf8()).all(|byte| self.words[byte / 64] & (1 << (byte % 64)) != 0)
    }
}

fn set_row(rows: &mut Vec<u64>, index: usize) {
    let word = index / 64;
    if rows.len() <= word {
        rows.resize(word + 1, 0);
    }
    rows[word] |= 1 << (index % 64);
}

/// 定界符仅在相应格式成功解析后算作合法语法，键名等仍须对上源文。
fn delimiters(format: ConfigFormat) -> &'static str {
    match format {
        ConfigFormat::Json => "{}[],:",
        ConfigFormat::Yaml => "{}[],:-?|>+",
        ConfigFormat::Toml => "{}[],=.",
        _ => "",
    }
}
