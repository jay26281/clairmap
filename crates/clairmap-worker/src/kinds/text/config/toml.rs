//! TOML（`clairmap.config`）：`toml_edit` 的 `Document::parse`（非递归、带 span；只开 `parse` 特性，不要 `display`）。
//!
//! - 每个叶子值一个 `key_value`：路径由表名、点分键、`[[数组]]` 的 `[i]` 拼成；`text` 是值的文本形式——字符串给解出的内容
//!   （`as_str`），其余给原文切片（数字、布尔、日期时间照原文）；
//! - 值、空数组和空行内表的层级超过 [`CONFIG_MAX_DEPTH`]、解析错误：失败；空表头只在 64 段以内产出空值块，超过时不出块也不失败；遍历是显式的工作栈（路径随任务携带），不递归；
//! - 注释：`toml_edit` 把各项前面的注释存成不带位置的字符串，所以这里另扫一遍——字符串（含多行字符串）之外的 `#` 到行尾
//!   是一条 `paragraph`（文本去掉 `#` 与两侧空白）；
//! - 空表头（含空数组表的空元素）只在层级不超过 [`CONFIG_MAX_DEPTH`] 时产出空值块。

use clairmap_contracts::ir::FieldRecordKind;
use std::ops::Range;
use toml_edit::{Document, Item, Key, Value};

use super::CONFIG_MAX_DEPTH;
use super::common::{self, Collected, KeyPath, LineIndex};

/// 工作栈的一项：路径段与要处理的节点。
enum Task<'a> {
    Table(KeyPath, &'a toml_edit::Table),
    ArrayOfTables(KeyPath, &'a toml_edit::ArrayOfTables),
    Value(KeyPath, &'a Value),
    KeySpan(RecognizedKeySpan, u64),
}

struct RecognizedKeySpan {
    key: Range<usize>,
    separator: Option<Range<usize>>,
}

type Work<'a> = Vec<(Option<RecognizedKeySpan>, Task<'a>)>;

struct Walker<'a> {
    text: &'a str,
    lines: &'a LineIndex,
    out: &'a mut Collected,
    failed: bool,
}

pub(crate) fn parse(text: &str, lines: &LineIndex, out: &mut Collected) -> bool {
    let Ok(document) = Document::parse(text) else {
        return false;
    };
    let mut walker = Walker {
        text,
        lines,
        out,
        failed: false,
    };
    let mut stack = vec![(None, Task::Table(KeyPath::default(), document.as_table()))];
    while let Some((span, task)) = stack.pop() {
        if walker.failed {
            return false;
        }
        if let Some(span) = span {
            stack.push((None, Task::KeySpan(span, walker.out.accounted_blocks())));
        }
        walker.run(task, &mut stack);
    }
    if walker.failed {
        return false;
    }
    for (start, end) in scan_comments(text) {
        if let Some(body) = text.get(start + 1..end) {
            out.comment(body.trim(), start + 1, end, lines);
            out.coverage.mark(start..start + 1);
        }
    }
    true
}

fn push_key(path: &KeyPath, key: &str) -> KeyPath {
    let mut next = path.clone();
    next.push(key);
    next
}

fn push_index(path: &KeyPath, index: usize) -> KeyPath {
    let mut next = path.clone();
    next.push_index(index);
    next
}

impl<'a> Walker<'a> {
    fn run(&mut self, task: Task<'a>, stack: &mut Work<'a>) {
        match task {
            Task::Table(mut path, table) => {
                if path.is_empty() {
                    path.set_record(FieldRecordKind::Section, 0);
                } else if let Some(span) = table.span() {
                    path.set_record(FieldRecordKind::Section, span.start);
                    stack.push((
                        None,
                        Task::KeySpan(
                            RecognizedKeySpan {
                                key: span,
                                separator: None,
                            },
                            self.out.accounted_blocks(),
                        ),
                    ));
                } else {
                    path.restore_record(None);
                }
                if !path.is_empty()
                    && path.len() <= CONFIG_MAX_DEPTH
                    && table.is_empty()
                    && let Some(span) = table.span()
                {
                    common::emit_leaf(self.out, self.lines, &path, "", span.start, span.end);
                }
                // 反着压，弹出来的顺序才与源文件一致（indexmap 保插入序）
                for (key, item) in table.iter().collect::<Vec<_>>().into_iter().rev() {
                    let next = push_key(&path, key);
                    // 用子树自己的计数判定键是否由叶子交代，不能借后续兄弟的块抵账。
                    let (task, span) = match item {
                        Item::Value(value) => {
                            let key_span = table.key(key).and_then(Key::span);
                            let span = match value {
                                Value::InlineTable(inline) if !inline.is_empty() => {
                                    key_span.map(|span| self.recognized_key_span(span, &next))
                                }
                                _ => key_span.map(|span| self.recognized_key_span(span, &next)),
                            };
                            (Task::Value(next.clone(), value), span)
                        }
                        Item::Table(sub) => (
                            Task::Table(next.clone(), sub),
                            table
                                .key(key)
                                .and_then(Key::span)
                                .map(|span| self.recognized_key_span(span, &next)),
                        ),
                        Item::ArrayOfTables(array) => (
                            Task::ArrayOfTables(next.clone(), array),
                            table
                                .key(key)
                                .and_then(Key::span)
                                .map(|span| self.recognized_key_span(span, &next)),
                        ),
                        Item::None => continue,
                    };
                    stack.push((span, task));
                }
            }
            Task::ArrayOfTables(path, array) => {
                let items: Vec<_> = array.iter().collect();
                for (i, item) in items.into_iter().enumerate().rev() {
                    let next = push_index(&path, i);
                    // 每个数组元素自己的表头注释在它的 decor 前缀里
                    stack.push((None, Task::Table(next, item)));
                }
            }
            Task::Value(mut path, value) => {
                if path.len() > CONFIG_MAX_DEPTH {
                    self.failed = true;
                    return;
                }
                match value {
                    Value::InlineTable(inline) => {
                        if let Some(span) = inline.span() {
                            path.set_record(FieldRecordKind::Object, span.start);
                        }
                        if inline.is_empty()
                            && let Some(span) = inline.span()
                        {
                            common::emit_leaf(
                                self.out, self.lines, &path, "", span.start, span.end,
                            );
                        }
                        for (key, inner) in inline.iter().collect::<Vec<_>>().into_iter().rev() {
                            let next = push_key(&path, key);
                            let key_span = inline.key(key).and_then(Key::span);
                            let span = match inner {
                                Value::InlineTable(child) if !child.is_empty() => {
                                    key_span.map(|span| self.recognized_key_span(span, &next))
                                }
                                _ => key_span.map(|span| self.recognized_key_span(span, &next)),
                            };
                            stack.push((span, Task::Value(next, inner)));
                        }
                    }
                    Value::Array(array) => {
                        if array.is_empty()
                            && let Some(span) = value.span()
                        {
                            common::emit_leaf(
                                self.out, self.lines, &path, "", span.start, span.end,
                            );
                        }
                        let items: Vec<_> = array.iter().collect();
                        for (i, inner) in items.into_iter().enumerate().rev() {
                            let mut next = push_index(&path, i);
                            if let Some(span) = inner.span() {
                                next.set_record(FieldRecordKind::ArrayElement, span.start);
                            }
                            stack.push((None, Task::Value(next, inner)));
                        }
                    }
                    _ => self.emit_value(&path, value),
                }
            }
            Task::KeySpan(span, before) => {
                if self.out.accounted_blocks() > before {
                    self.out.coverage.mark(span.key);
                    if let Some(separator) = span.separator {
                        self.out.coverage.mark(separator);
                    }
                }
            }
        }
    }

    fn emit_value(&mut self, path: &KeyPath, value: &Value) {
        let (start, end) = match value.span() {
            Some(span) => (span.start, span.end),
            None => (0, 0),
        };
        let (start, end) = (start.min(self.text.len()), end.min(self.text.len()));
        let text = match value.as_str() {
            Some(decoded) => decoded.to_owned(),
            None => self.text.get(start..end).unwrap_or("").to_owned(),
        };
        common::emit_leaf(self.out, self.lines, path, &text, start, end);
    }

    /// 压栈时认键，认不出时只保留解析库给出的最后一段键。
    fn recognized_key_span(&self, span: Range<usize>, path: &KeyPath) -> RecognizedKeySpan {
        let Some((start, end)) = key_range(self.text, &span) else {
            return RecognizedKeySpan {
                key: span,
                separator: None,
            };
        };
        let Some(raw_key) = self.text.get(start..end) else {
            return RecognizedKeySpan {
                key: span,
                separator: None,
            };
        };
        if raw_key.len() > common::MAX_KEY_BYTES {
            return RecognizedKeySpan {
                key: span,
                separator: None,
            };
        }
        if raw_key.contains(['"', '\'']) && raw_key.contains([',', '{']) {
            if let Ok(parsed) = Key::parse(raw_key)
                && let Some(last) = parsed.last().and_then(Key::span)
            {
                return RecognizedKeySpan {
                    key: start + last.start..start + last.end,
                    separator: separator_range(self.text, start),
                };
            }
            return RecognizedKeySpan {
                key: span,
                separator: None,
            };
        }
        let Ok(parsed) = Key::parse(raw_key) else {
            return RecognizedKeySpan {
                key: span,
                separator: raw_key
                    .contains(['"', '\''])
                    .then(|| separator_range(self.text, start))
                    .flatten(),
            };
        };
        let names: Vec<_> = parsed.iter().map(Key::get).collect();
        if path.matches_key_suffix(&names) {
            RecognizedKeySpan {
                key: start..end,
                separator: None,
            }
        } else {
            RecognizedKeySpan {
                key: span,
                separator: None,
            }
        }
    }
}

/// 从最后一段键自己的 span 向前走到当前键表达式边界，不按每个值重新扫描整行。
fn key_range(text: &str, span: &Range<usize>) -> Option<(usize, usize)> {
    let end = span.end.min(text.len());
    let mut start = span.start.min(end);
    if start == end {
        return None;
    }
    let bytes = text.as_bytes();
    while start > 0 {
        match bytes[start - 1] {
            b'\n' | b'\r' | b'{' | b',' => break,
            _ => start -= 1,
        }
    }
    while start < end && bytes[start].is_ascii_whitespace() {
        start += 1;
    }
    let mut key_end = end;
    while key_end > start && bytes[key_end - 1].is_ascii_whitespace() {
        key_end -= 1;
    }
    (start < key_end).then_some((start, key_end))
}

fn separator_range(text: &str, start: usize) -> Option<Range<usize>> {
    let bytes = text.as_bytes();
    let line_start = text[..start.min(text.len())]
        .rfind('\n')
        .map_or(0, |offset| offset + 1);
    let quote = if matches!(bytes.get(start), Some(b'"' | b'\'')) {
        start
    } else {
        bytes[line_start..start]
            .iter()
            .rposition(|byte| matches!(byte, b'"' | b'\''))
            .map(|offset| line_start + offset)?
    };
    let mut boundary = quote;
    while boundary > line_start && bytes[boundary - 1].is_ascii_whitespace() {
        boundary -= 1;
    }
    (boundary > line_start && matches!(bytes[boundary - 1], b'{' | b','))
        .then(|| boundary - 1..quote)
}

/// TOML 的注释扫描（`toml_edit` 解析后把各项前面的注释存成显式字符串、不带 span，拿不到位置，所以自己扫）：
/// 字符串（`"`、`'`、三引号）之外的 `#` 到行尾是一条注释。
fn scan_comments(text: &str) -> Vec<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut result = Vec::new();
    // 多行字符串的结束定界符（内容行里的 `#` 不是注释）
    const DOUBLE: &[u8] = b"\"\"\"";
    const SINGLE: &[u8] = b"'''";
    let mut multiline: Option<&'static [u8]> = None;
    let mut pos = 0usize;
    while pos < bytes.len() {
        let line_end = eol(bytes, pos);
        let line = &bytes[pos..line_end];
        let mut i = 0usize;
        if let Some(delim) = multiline {
            // 内容行：去掉缩进后以结束定界符开头才结束
            let k = skip_ws(line);
            if line[k..].starts_with(delim) {
                i = k + delim.len();
                multiline = None;
            } else {
                pos = line_end + 1;
                continue;
            }
        }
        while i < line.len() {
            match line[i] {
                b'#' => {
                    let end = trim_end(line);
                    result.push((pos + i, pos + end));
                    i = line.len();
                }
                b'"' | b'\'' => {
                    let q = line[i];
                    let triple: &'static [u8] = if q == b'"' { DOUBLE } else { SINGLE };
                    if line[i..].starts_with(triple) {
                        // 多行字符串：本行后面没有结束定界符就进入多行状态
                        match find_after(&line[i + 3..], triple) {
                            Some(after) => i += 3 + after + 3,
                            None => {
                                multiline = Some(triple);
                                i = line.len();
                            }
                        }
                    } else {
                        // 单行字符串：找配对的引号（基本字符串里的反斜杠转义跳过）
                        let mut j = i + 1;
                        while j < line.len() {
                            if q == b'"' && line[j] == b'\\' {
                                j += 2;
                                continue;
                            }
                            if line[j] == q {
                                break;
                            }
                            j += 1;
                        }
                        i = j + 1;
                    }
                }
                _ => i += 1,
            }
        }
        pos = line_end + 1;
    }
    result
}

fn find_after(bytes: &[u8], needle: &[u8]) -> Option<usize> {
    bytes.windows(needle.len()).position(|w| w == needle)
}

fn eol(bytes: &[u8], start: usize) -> usize {
    let mut j = start;
    while j < bytes.len() && bytes[j] != b'\n' {
        j += 1;
    }
    if j > start && bytes[j - 1] == b'\r' {
        j -= 1;
    }
    j
}

fn skip_ws(bytes: &[u8]) -> usize {
    let mut i = 0;
    while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    i
}

fn trim_end(bytes: &[u8]) -> usize {
    let mut end = bytes.len();
    while end > 0 && (bytes[end - 1] == b' ' || bytes[end - 1] == b'\t') {
        end -= 1;
    }
    end
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::ir::{BlockKind, QualityFlag};

    use super::super::ConfigFormat;
    use super::super::common::{Collected, LineIndex};
    use super::*;

    fn missing_ranges(text: &str) -> Vec<(usize, String)> {
        let lines = LineIndex::new(text);
        let mut out = Collected::default();
        out.max_blocks = 128;
        out.max_bytes = 1 << 20;
        out.coverage = super::super::coverage::Coverage::new(text.len());
        assert!(parse(text, &lines, &mut out));
        let mut result = Vec::new();
        let mut offset = 0;
        for raw in text.split_inclusive('\n') {
            let line = raw.trim_end_matches(['\r', '\n']);
            out.coverage
                .visit_line(line, offset, ConfigFormat::Toml, |range| {
                    result.push((offset, text[range].to_owned()));
                });
            offset += raw.len();
        }
        result
    }

    fn key_paths(text: &str) -> Vec<String> {
        let lines = LineIndex::new(text);
        let mut out = Collected::default();
        out.max_blocks = 128;
        out.max_bytes = 1 << 20;
        out.coverage = super::super::coverage::Coverage::new(text.len());
        assert!(parse(text, &lines, &mut out));
        out.blocks
            .into_iter()
            .filter_map(|block| match block.spec.kind {
                BlockKind::KeyValue { key } => Some(key),
                _ => None,
            })
            .collect()
    }

    fn missing_texts(text: &str) -> Vec<String> {
        missing_ranges(text)
            .into_iter()
            .map(|(_, range)| range)
            .collect()
    }

    fn parses(text: &str) -> bool {
        let lines = LineIndex::new(text);
        let mut out = Collected::default();
        out.max_blocks = 128;
        out.max_bytes = 1 << 20;
        out.coverage = super::super::coverage::Coverage::new(text.len());
        parse(text, &lines, &mut out)
    }

    fn dotted_path(segments: usize) -> String {
        (0..segments)
            .map(|index| format!("a{index}"))
            .collect::<Vec<_>>()
            .join(".")
    }

    #[test]
    fn prs_007_toml_dotted_key_forms_keep_verified_coverage() {
        for (name, text, expected) in [
            (
                "top-level",
                "app.db.host = \"db-probe.corp.example\"\napp.db.username = \"svc_probe\"\napp.db.password = \"Pr#Probe2026\"\n",
                vec!["app.db.host", "app.db.username", "app.db.password"],
            ),
            (
                "section",
                "[app]\ndb.host = \"db-section-probe.corp.example\"\ndb.username = \"svc_section_probe\"\ndb.password = \"Ps#Probe2026\"\n",
                vec!["app.db.host", "app.db.username", "app.db.password"],
            ),
            (
                "split-prefix",
                "app.db.host = \"db-split-probe.corp.example\"\n# 同一个前缀在另一处继续出现\napp.db.username = \"svc_split_probe\"\napp.db.password = \"Pt#Probe2026\"\n",
                vec!["app.db.host", "app.db.username", "app.db.password"],
            ),
            (
                "header",
                "[app.db]\nhost = \"db-header-probe.corp.example\"\nusername = \"svc_header_probe\"\npassword = \"Ph#Probe2026\"\n",
                vec!["app.db.host", "app.db.username", "app.db.password"],
            ),
            (
                "inline",
                "app = { db.host = \"db-inline-probe.corp.example\", db.username = \"svc_inline_probe\", db.password = \"Pi#Probe2026\" }\n",
                vec!["app.db.host", "app.db.username", "app.db.password"],
            ),
            (
                "array-table",
                "[[app]]\ndb.host = \"db-array-probe.corp.example\"\ndb.username = \"svc_array_probe\"\ndb.password = \"Pa#Probe2026\"\n",
                vec!["app[0].db.host", "app[0].db.username", "app[0].db.password"],
            ),
            (
                "mixed",
                "app.db.host = \"db-mixed-dotted.corp.example\"\napp.db.username = \"svc_mixed_dotted\"\napp.db.password = \"Pm#ProbeDotted2026\"\n[header.db]\nhost = \"db-mixed-header.corp.example\"\nusername = \"svc_mixed_header\"\npassword = \"Pm#ProbeHeader2026\"\n",
                vec![
                    "app.db.host",
                    "app.db.username",
                    "app.db.password",
                    "header.db.host",
                    "header.db.username",
                    "header.db.password",
                ],
            ),
        ] {
            assert!(missing_ranges(text).is_empty(), "{name}");
            assert_eq!(
                key_paths(text),
                expected.into_iter().map(str::to_owned).collect::<Vec<_>>(),
                "{name}"
            );
        }
    }

    #[test]
    fn prs_007_toml_quoted_dotted_keys_keep_verified_coverage() {
        let text = "\"app.db\".host = \"db-quoted-probe.corp.example\"\n\"app.db\".username = \"svc_quoted_probe\"\n\"app.db\".password = \"Pq#Probe2026\"\n";
        assert!(missing_ranges(text).is_empty());
        assert_eq!(
            key_paths(text),
            vec![
                "app.db.host".to_owned(),
                "app.db.username".to_owned(),
                "app.db.password".to_owned()
            ]
        );
    }

    #[test]
    fn prs_007_toml_inline_quoted_comma_key_remains_uncovered() {
        let text = "app = { \"db,x\".host = \"db-unrecognized-probe.corp.example\", \"db,x\".username = \"svc_unrecognized_probe\", \"db,x\".password = \"Pu#Probe2026\" }\n";
        let lines = LineIndex::new(text);
        let mut out = Collected::default();
        out.max_blocks = 128;
        out.max_bytes = 1 << 20;
        out.coverage = super::super::coverage::Coverage::new(text.len());
        assert!(parse(text, &lines, &mut out));
        let missing = out
            .coverage
            .missing(text, ConfigFormat::Toml)
            .expect("认不出的行内键应有缺口");
        assert!(missing.needs_plain_text(), "认不出的行内键应退回纯文本");
    }

    #[test]
    fn prs_007_toml_empty_containers_keep_line_coverage() {
        let text = "[app.db]\nhost = \"db-empty-probe.corp.example\"\nusername = \"svc_empty_probe\"\npassword = \"Pe#Probe2026\"\ntags = []\nopts = {}\n[other]\n";
        assert!(missing_ranges(text).is_empty());
        assert_eq!(
            key_paths(text),
            vec![
                "app.db.host".to_owned(),
                "app.db.username".to_owned(),
                "app.db.password".to_owned(),
                "app.db.tags".to_owned(),
                "app.db.opts".to_owned(),
                "other".to_owned(),
            ]
        );
    }

    #[test]
    fn prs_007_toml_assignment_positions_cover_edge_forms() {
        let cases = [
            (
                "equals",
                "app.db.host = \"db=probe.corp.example\"\napp.db.username = 'svc=probe'\napp.db.password = \"Peq#Probe2026\" # note=x=y\n",
                vec!["app.db.host", "app.db.username", "app.db.password"],
            ),
            (
                "multiline-array",
                "app.db.host = \"db-array-lines.corp.example\"\napp.db.username = \"svc_array_lines\"\napp.db.password = \"Pma#Probe2026\"\napp.db.ports = [\n  5432,\n  5433,\n]\n",
                vec![
                    "app.db.host",
                    "app.db.username",
                    "app.db.password",
                    "app.db.ports[0]",
                    "app.db.ports[1]",
                ],
            ),
            (
                "windows",
                "\"应用\" . \"数据库\" . \"主机\" = \"db-windows.corp.example\"\r\n\"应用\" . \"数据库\" . \"用户名\" = \"svc_windows\"\r\n\"应用\" . \"数据库\" . \"口令\" = \"Pw#Probe2026\"\r\n",
                vec!["应用.数据库.主机", "应用.数据库.用户名", "应用.数据库.口令"],
            ),
        ];
        for (name, text, expected) in cases {
            let lines = LineIndex::new(text);
            let mut out = Collected::default();
            out.max_blocks = 128;
            out.max_bytes = 1 << 20;
            assert!(parse(text, &lines, &mut out), "{name}");
            assert!(missing_ranges(text).is_empty(), "{name}");
            assert_eq!(
                key_paths(text),
                expected.into_iter().map(str::to_owned).collect::<Vec<_>>(),
                "{name}"
            );
        }
    }

    #[test]
    fn prs_007_toml_array_table_second_element_and_repeated_table_name() {
        let array_text = "[[app]]\ndb.host = \"db-a.corp.example\"\ndb.username = \"svc_a\"\ndb.password = \"Pa#Probe2026\"\n[[app]]\ndb.host = \"db-b.corp.example\"\ndb.username = \"svc_b\"\ndb.password = \"Pb#Probe2026\"\n";
        assert!(missing_ranges(array_text).is_empty());
        assert_eq!(
            key_paths(array_text),
            vec![
                "app[0].db.host".to_owned(),
                "app[0].db.username".to_owned(),
                "app[0].db.password".to_owned(),
                "app[1].db.host".to_owned(),
                "app[1].db.username".to_owned(),
                "app[1].db.password".to_owned(),
            ]
        );

        let repeated =
            "[app]\nhost = \"db-repeat.corp.example\"\n[app]\nusername = \"svc_repeat\"\n";
        let lines = LineIndex::new(repeated);
        let mut out = Collected::default();
        out.max_blocks = 128;
        out.max_bytes = 1 << 20;
        assert!(!parse(repeated, &lines, &mut out));
    }

    #[test]
    fn prs_007_toml_inline_many_values_keep_coverage() {
        let values = (0..2_000)
            .map(|index| format!("k{index:04} = \"v{index}\""))
            .collect::<Vec<_>>()
            .join(", ");
        let text = format!("app = {{ {values} }}\n");
        assert!(missing_ranges(&text).is_empty());
    }

    #[test]
    fn prs_007_toml_empty_table_and_array_table_depth_limits_match_the_gate() {
        let within = dotted_path(64);
        assert_eq!(key_paths(&format!("[{within}]\n")), vec![within.clone()]);
        let array_within = dotted_path(63);
        assert_eq!(
            key_paths(&format!("[[{array_within}]]\n")),
            vec![format!("{array_within}[0]")]
        );

        let over = dotted_path(65);
        assert!(key_paths(&format!("[{over}]\n")).is_empty());
        let array_over = dotted_path(64);
        assert!(key_paths(&format!("[[{array_over}]]\n")).is_empty());

        let mut text = String::new();
        for index in 0..6 {
            text.push_str(&format!("ok{index} = {index}\n"));
        }
        text.push_str(&format!("[{over}]\n# only comment\n"));
        assert_eq!(
            key_paths(&text),
            (0..6).map(|index| format!("ok{index}")).collect::<Vec<_>>()
        );

        let mut array_text = String::new();
        for index in 0..6 {
            array_text.push_str(&format!("ok{index} = {index}\n"));
        }
        array_text.push_str(&format!("[[{over}]]\n# only comment\n"));
        assert_eq!(
            key_paths(&array_text),
            (0..6).map(|index| format!("ok{index}")).collect::<Vec<_>>()
        );
    }

    #[test]
    fn prs_007_toml_depth_safe_values_and_inline_forms_stay_structured() {
        let path = dotted_path(64);
        assert!(parses(&format!("{path} = 1\n")));
        assert_eq!(key_paths(&format!("{path} = []\n")), vec![path.clone()]);
        assert_eq!(key_paths(&format!("{path} = {{}}\n")), vec![path]);

        let over = dotted_path(65);
        for value in ["1", "[]", "{}"] {
            assert!(!parses(&format!("{over} = {value}\n")), "{value}");
        }

        let nested = "a = { b = { c.d = 1, c.e = [] } }\n";
        assert_eq!(
            key_paths(nested),
            ["a.b.c.d".to_owned(), "a.b.c.e".to_owned()]
        );
        let inline_arrays = "a = [{ b.c = 1, b.d = 2 }, { b.c = 3 }]\n";
        assert_eq!(
            key_paths(inline_arrays),
            [
                "a[0].b.c".to_owned(),
                "a[0].b.d".to_owned(),
                "a[1].b.c".to_owned()
            ]
        );
    }

    #[test]
    fn prs_007_toml_empty_nested_containers_and_table_order_keep_blocks() {
        assert_eq!(
            key_paths("a = [[], {}]\n"),
            ["a[0]".to_owned(), "a[1]".to_owned()]
        );
        assert_eq!(key_paths("a = [[[]]]\n"), ["a[0][0]".to_owned()]);
        assert_eq!(key_paths("[a]\n[a.b]\n"), ["a.b".to_owned()]);
        assert_eq!(key_paths("[a.b]\n[a]\n"), ["a.b".to_owned()]);
        let only_comment = "[a]\n# only comment";
        assert_eq!(key_paths(only_comment), ["a".to_owned()]);
        assert!(missing_ranges(only_comment).is_empty());
        assert_eq!(
            key_paths("password = []\npassword2 = {}\n[password3]\n"),
            [
                "password".to_owned(),
                "password2".to_owned(),
                "password3".to_owned(),
            ]
        );
    }

    #[test]
    fn prs_007_toml_empty_container_limits_and_comments_follow_existing_budgets() {
        let long_key = "k".repeat(super::super::common::MAX_KEY_BYTES + 128);
        let long_text = format!("{long_key} = []\n");
        let lines = LineIndex::new(&long_text);
        let mut long_out = Collected::default();
        long_out.max_blocks = 128;
        long_out.max_bytes = 1 << 20;
        long_out.coverage = super::super::coverage::Coverage::new(long_text.len());
        assert!(parse(&long_text, &lines, &mut long_out));
        assert!(long_out.quality.contains(&QualityFlag::Truncated));

        let budget_text = "a = []\nb = []\n";
        let lines = LineIndex::new(budget_text);
        let mut budget_out = Collected::default();
        budget_out.max_blocks = 1;
        budget_out.max_bytes = 1 << 20;
        budget_out.coverage = super::super::coverage::Coverage::new(budget_text.len());
        assert!(parse(budget_text, &lines, &mut budget_out));
        assert!(budget_out.omitted > 0);
        assert!(
            budget_out
                .coverage
                .missing(budget_text, ConfigFormat::Toml)
                .is_none()
        );

        let comment_array = "a = [\n# inside empty array\n]\n";
        let lines = LineIndex::new(comment_array);
        let mut comment_out = Collected::default();
        comment_out.max_blocks = 128;
        comment_out.max_bytes = 1 << 20;
        comment_out.coverage = super::super::coverage::Coverage::new(comment_array.len());
        assert!(parse(comment_array, &lines, &mut comment_out));
        assert!(
            comment_out
                .blocks
                .iter()
                .any(|block| matches!(block.spec.kind, BlockKind::Paragraph))
        );
    }

    #[test]
    fn prs_007_toml_quoted_comma_prefix_is_accounted_by_occurrence() {
        let once = "app = { \"db,x\".host = \"v\" }\n";
        assert!(missing_ranges(once).is_empty());

        let twice = "app = { \"db,x\".host = \"v\", \"db,x\".port = 1 }\n";
        assert_eq!(missing_texts(twice), vec!["\"db,x\".".to_owned()]);
        assert!(
            !missing_texts(twice)
                .iter()
                .any(|range| range.contains("port"))
        );
    }

    #[test]
    fn prs_007_toml_quoted_comma_inline_container_is_covered() {
        let text = "app = { \"a,b\" = { x = 1 } }\n";
        assert!(missing_ranges(text).is_empty());
        assert_eq!(key_paths(text), ["app.a,b.x".to_owned()]);
    }

    #[test]
    fn prs_007_toml_quoted_brace_inline_container_is_covered() {
        let text = "app = { \"a{b\" = { x = 1 } }\n";
        assert!(missing_ranges(text).is_empty());
        assert_eq!(key_paths(text), ["app.a{b.x".to_owned()]);
    }

    #[test]
    fn prs_007_toml_quoted_equals_inline_container_is_covered() {
        let text = "users = { \"cn=app,dc=x\" = { username = \"svc\", password = \"secret\" } }\n";
        assert!(missing_ranges(text).is_empty());
        assert_eq!(
            key_paths(text),
            [
                "users.cn=app,dc=x.username".to_owned(),
                "users.cn=app,dc=x.password".to_owned(),
            ]
        );
    }

    #[test]
    fn prs_007_toml_long_key_inline_container_is_covered() {
        let key = "k".repeat(super::super::common::MAX_KEY_BYTES + 128);
        let text = format!("app = {{ {key} = {{ x = 1 }} }}\n");
        assert!(missing_ranges(&text).is_empty());
        let paths = key_paths(&text);
        assert_eq!(paths.len(), 1);
        assert!(!paths[0].is_empty());
        assert!(paths[0].len() <= super::super::common::MAX_KEY_BYTES);
    }

    #[test]
    fn prs_007_toml_table_child_container_is_covered() {
        let text = "[app.\"a,b\"]\nx = 1\n";
        assert!(missing_ranges(text).is_empty());
        assert_eq!(key_paths(text), ["app.a,b.x".to_owned()]);
    }

    #[test]
    fn prs_007_toml_array_table_child_container_is_covered() {
        let text = "[[app.\"a,b\"]]\nx = 1\n";
        assert!(missing_ranges(text).is_empty());
        assert_eq!(key_paths(text), ["app.a,b[0].x".to_owned()]);
    }

    #[test]
    fn prs_007_toml_nested_inline_container_is_covered() {
        let text = "app = { outer = { \"a,b\" = { x = 1 } } }\n";
        assert!(missing_ranges(text).is_empty());
        assert_eq!(key_paths(text), ["app.outer.a,b.x".to_owned()]);
    }

    #[test]
    fn prs_007_toml_top_level_quoted_comma_prefix_is_accounted_by_occurrence() {
        let once = "\"db,x\".host = \"v\"\n";
        assert!(missing_ranges(once).is_empty());
        let twice = "\"db,x\".host = \"v\"\n\"db,x\".port = 1\n";
        assert_eq!(missing_texts(twice), vec!["\"db,x\".".to_owned()]);
        assert_eq!(
            key_paths(twice),
            ["db,x.host".to_owned(), "db,x.port".to_owned()]
        );
    }

    #[test]
    fn prs_007_toml_table_quoted_comma_prefix_is_accounted_by_occurrence() {
        let once = "[app]\n\"db,x\".host = \"v\"\n";
        assert!(missing_ranges(once).is_empty());
        let twice = "[app]\n\"db,x\".host = \"v\"\n\"db,x\".port = 1\n";
        assert_eq!(missing_texts(twice), vec!["\"db,x\".".to_owned()]);
        assert_eq!(
            key_paths(twice),
            ["app.db,x.host".to_owned(), "app.db,x.port".to_owned()]
        );
    }

    #[test]
    fn prs_007_toml_array_table_quoted_comma_prefix_is_accounted_by_occurrence() {
        let once = "[[app]]\n\"db,x\".host = \"v\"\n";
        assert!(missing_ranges(once).is_empty());
        let twice = "[[app]]\n\"db,x\".host = \"v\"\n\"db,x\".port = 1\n";
        assert_eq!(missing_texts(twice), vec!["\"db,x\".".to_owned()]);
        assert_eq!(
            key_paths(twice),
            ["app[0].db,x.host".to_owned(), "app[0].db,x.port".to_owned()]
        );
    }

    #[test]
    fn prs_007_toml_six_keys_then_64_segment_array_header_keeps_partial_failure() {
        let path = dotted_path(64);
        let mut text = String::new();
        for index in 0..6 {
            text.push_str(&format!("ok{index} = {index}\n"));
        }
        text.push_str(&format!("[[{path}]]\n# only comment\n"));
        assert_eq!(
            key_paths(&text),
            (0..6).map(|index| format!("ok{index}")).collect::<Vec<_>>()
        );
        assert!(!missing_ranges(&text).is_empty());
    }

    #[test]
    fn prs_007_toml_empty_array_at_byte_budget_is_omitted_but_verified() {
        let probe_text = "a = []\n";
        let lines = LineIndex::new(probe_text);
        let mut probe = Collected::default();
        probe.max_blocks = 128;
        probe.max_bytes = 1 << 20;
        probe.coverage = super::super::coverage::Coverage::new(probe_text.len());
        assert!(parse(probe_text, &lines, &mut probe));
        let budget = match &probe.blocks[0].spec.kind {
            BlockKind::KeyValue { key } => key.len() + probe.blocks[0].spec.text.len(),
            _ => panic!("探针应产出键值块"),
        };

        let text = "a = []\nb = []\n";
        let lines = LineIndex::new(text);
        let mut out = Collected::default();
        out.max_blocks = 128;
        out.max_bytes = budget;
        out.coverage = super::super::coverage::Coverage::new(text.len());
        assert!(parse(text, &lines, &mut out));
        assert_eq!(out.blocks.len(), 1);
        assert_eq!(out.omitted, 1);
        assert!(out.quality.contains(&QualityFlag::Truncated));
        assert!(out.coverage.missing(text, ConfigFormat::Toml).is_none());
    }
}
