//! TOML（`clairmap.config`）：`toml_edit` 的 `Document::parse`（非递归、带 span；只开 `parse` 特性，不要 `display`）。
//!
//! - 每个叶子值一个 `key_value`：路径由表名、点分键、`[[数组]]` 的 `[i]` 拼成；`text` 是值的文本形式——字符串给解出的内容
//!   （`as_str`），其余给原文切片（数字、布尔、日期时间照原文）；
//! - 嵌套（表 / 数组 / 内联表的层级）超过 [`CONFIG_MAX_DEPTH`]、解析错误：失败；遍历是显式的工作栈（路径随任务携带），不递归；
//! - 注释：`toml_edit` 把各项前面的注释存成不带位置的字符串，所以这里另扫一遍——字符串（含多行字符串）之外的 `#` 到行尾
//!   是一条 `paragraph`（文本去掉 `#` 与两侧空白）；
//! - 空表（没有键）不产出。

use clairmap_contracts::ir::FieldRecordKind;
use std::ops::Range;
use toml_edit::{Document, Item, Value};

use super::CONFIG_MAX_DEPTH;
use super::common::{self, Collected, KeyPath, LineIndex};

/// 工作栈的一项：路径段与要处理的节点。
enum Task<'a> {
    Table(KeyPath, &'a toml_edit::Table),
    ArrayOfTables(KeyPath, &'a toml_edit::ArrayOfTables),
    Value(KeyPath, &'a Value),
    KeySpan(Range<usize>, u64),
}

type Work<'a> = Vec<(Option<Range<usize>>, Task<'a>)>;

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
                    stack.push((None, Task::KeySpan(span, self.out.accounted_blocks())));
                } else {
                    path.restore_record(None);
                }
                // 反着压，弹出来的顺序才与源文件一致（indexmap 保插入序）
                for (key, item) in table.iter().collect::<Vec<_>>().into_iter().rev() {
                    let next = push_key(&path, key);
                    // 用子树自己的计数判定键是否由叶子交代，不能借后续兄弟的块抵账。
                    let task = match item {
                        Item::Value(value) => Task::Value(next, value),
                        Item::Table(sub) => Task::Table(next, sub),
                        Item::ArrayOfTables(array) => Task::ArrayOfTables(next, array),
                        Item::None => continue,
                    };
                    stack.push((table.key(key).and_then(toml_edit::Key::span), task));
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
                        for (key, inner) in inline.iter().collect::<Vec<_>>().into_iter().rev() {
                            stack.push((
                                inline.key(key).and_then(toml_edit::Key::span),
                                Task::Value(push_key(&path, key), inner),
                            ));
                        }
                    }
                    Value::Array(array) => {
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
                    self.out.coverage.mark(span);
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
