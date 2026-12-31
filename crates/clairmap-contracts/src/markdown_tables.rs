//! 表边界和整份文字回退的纯判据。worker 负责解析原件，核心只用这些判据核对已发布旧结果。

use std::ops::Range;

use crate::ir::MAX_GRAPH_DOCUMENT_BLOCKS;

const MAX_DEPTH: usize = 64;
const MAX_FRONT_MATTER: u64 = 64 * 1024;

// 等表格能认限定词表头以后，去掉这组保留同一行文字上下文的回退。
#[derive(Default)]
pub struct TableContext {
    digest: bool,
    digest_context: bool,
}

impl TableContext {
    /// 表头、数据行都按同一张表的格累计上下文。
    pub fn needs_text(&mut self, row: &str) -> bool {
        cell_ranges(row).any(|cell| self.observe(&row[cell]))
    }

    fn observe(&mut self, value: &str) -> bool {
        let normalized: String = value
            .chars()
            .filter(|ch| !ch.is_whitespace() && !matches!(ch, '_' | '-'))
            .map(|ch| ch.to_ascii_lowercase())
            .collect();
        if [
            "accesskey",
            "secretkey",
            "secretid",
            "secretaccess",
            "snmp",
            "团体",
            "community",
            "md5",
            "sha1",
            "sha256",
            "sha512",
            "bcrypt",
            "hash",
            "哈希",
            "口令摘要",
            "密码摘要",
            "ntlm",
            "shadow",
            "指纹",
        ]
        .iter()
        .any(|label| normalized.contains(label))
        {
            return true;
        }
        // 普通账号口令表仍按格读。通用口令词只与同表中的裸十六进制摘要一起触发。
        self.digest_context |= ["口令", "密码", "password", "pwd"]
            .iter()
            .any(|word| normalized.contains(word));
        self.digest |= value
            .split(|ch: char| !ch.is_ascii_hexdigit())
            .any(|part| matches!(part.len(), 32 | 40 | 64));
        self.digest && self.digest_context
    }
}

pub fn split_sql_password(left: &str, right: &str) -> bool {
    let left = left.as_bytes();
    let right = right.as_bytes();
    left.get(..6)
        .is_some_and(|s| s.eq_ignore_ascii_case(b"set v="))
        && right
            .get(..8)
            .is_some_and(|s| s.eq_ignore_ascii_case(b"where k="))
        && right
            .trim_ascii_end()
            .strip_suffix(b"'")
            .or_else(|| right.trim_ascii_end().strip_suffix(b"\""))
            .is_some_and(|key| {
                [b"password".as_slice(), b"passwd", b"pwd"]
                    .iter()
                    .any(|suffix| {
                        key.get(key.len().saturating_sub(suffix.len())..)
                            .is_some_and(|end| end.eq_ignore_ascii_case(suffix))
                    })
            })
}

pub type Scope = u64;

#[derive(Clone, Copy)]
pub struct Line<'a> {
    pub at: usize,
    pub end: usize,
    pub number: u32,
    pub body_at: usize,
    pub body: &'a str,
    pub scope: Option<Scope>,
}

/// 保留表起止位置、围栏和容器范围，只提供筛查所用的行。
pub fn table_lines(text: &str) -> impl Iterator<Item = Line<'_>> {
    let protected = front_matter(text);
    let mut contexts = Contexts::default();
    physical_lines(text)
        .map(move |(at, raw, number)| contexts.line(at, raw, number, at < protected))
}

/// SQL 口令的键和值在相邻格时，需要保留同一行的文字。
pub fn sql_password_columns(body: &str, cells: &[Range<usize>]) -> bool {
    cells.len() == 2 && &body[cells[0].clone()] == "操作" && &body[cells[1].clone()] == "条件"
}

pub fn physical_lines(text: &str) -> impl Iterator<Item = (usize, &str, u32)> {
    let mut at = 0;
    let mut number = 0;
    std::iter::from_fn(move || {
        let rest = &text[at..];
        if rest.is_empty() {
            return None;
        }
        let length = rest.find(['\r', '\n']).map_or(rest.len(), |end| {
            end + if rest[end..].starts_with("\r\n") {
                2
            } else {
                1
            }
        });
        let line = (at, &rest[..length], number + 1);
        at += length;
        number += 1;
        Some(line)
    })
}

fn front_matter(text: &str) -> usize {
    let mut lines = physical_lines(text);
    if !lines
        .next()
        .is_some_and(|(_, raw, _)| raw.trim_end() == "---")
    {
        return 0;
    }
    for (at, raw, _) in lines.take_while(|(at, _, _)| (*at as u64) < MAX_FRONT_MATTER) {
        if matches!(raw.trim_end(), "---" | "...") {
            return at + raw.len();
        }
    }
    0
}

#[derive(Clone, Copy)]
enum Container {
    Quote,
    List(usize),
}

impl Container {
    fn strip(self, text: &str) -> Option<&str> {
        match self {
            Self::Quote => quote_prefix(text),
            Self::List(width) => {
                let prefix = text.as_bytes().get(..width)?;
                prefix
                    .iter()
                    .all(|byte| *byte == b' ')
                    .then(|| &text[width..])
            }
        }
    }
}

#[derive(Default)]
struct Contexts {
    containers: Vec<(Container, Scope)>,
    next_scope: Scope,
    fence: Option<(u8, usize)>,
}

impl Contexts {
    fn line<'a>(&mut self, at: usize, raw: &'a str, number: u32, protected: bool) -> Line<'a> {
        let mut line = Line {
            at,
            end: at + raw.len(),
            number,
            body_at: at,
            body: raw.trim_end_matches(['\r', '\n']),
            scope: None,
        };
        if !protected {
            line.scope = self.scope(&mut line);
        }
        line
    }

    fn scope(&mut self, line: &mut Line<'_>) -> Option<Scope> {
        let mut body = line.body;
        let mut matched = 0;
        for (container, _) in &self.containers {
            if let Some(rest) = container.strip(body) {
                body = rest;
            } else if !matches!(container, Container::List(_)) || !body.trim().is_empty() {
                break;
            }
            matched += 1;
        }
        let inside_fence = matched == self.containers.len();
        if let Some((mark, count)) = self.fence {
            if inside_fence {
                if let Some(code) = strip_block_indent(body)
                    && let Some((closing, length, rest)) = fence(code)
                    && closing == mark
                    && length >= count
                    && rest.trim().is_empty()
                {
                    self.fence = None;
                }
                return None;
            }
            self.fence = None;
        }
        self.containers.truncate(matched);
        if body.trim().is_empty() {
            return None;
        }
        loop {
            let trimmed = strip_block_indent(body)?;
            let (container, rest) = if let Some(rest) = quote_prefix(body) {
                (Container::Quote, rest)
            } else if let Some(width) = list_prefix(trimmed)
                && !trimmed[width..].starts_with('|')
            {
                (
                    Container::List(body.len() - trimmed.len() + width),
                    &trimmed[width..],
                )
            } else {
                if let Some((mark, length, rest)) = fence(trimmed)
                    && (mark != b'`' || !rest.contains('`'))
                {
                    self.fence = Some((mark, length));
                    return None;
                }
                line.body_at = line.at + (line.body.len() - body.len());
                line.body = body;
                return Some(self.containers.last().map_or(0, |(_, scope)| *scope));
            };
            if self.containers.len() == MAX_DEPTH {
                return None;
            }
            self.next_scope += 1;
            self.containers.push((container, self.next_scope));
            body = rest;
        }
    }
}

fn strip_block_indent(body: &str) -> Option<&str> {
    let leading = body
        .bytes()
        .take(4)
        .take_while(|byte| *byte == b' ')
        .count();
    (leading <= 3 && !body[leading..].starts_with('\t')).then(|| &body[leading..])
}

fn quote_prefix(body: &str) -> Option<&str> {
    let indent = body
        .bytes()
        .take(4)
        .take_while(|byte| *byte == b' ')
        .count();
    let rest = body
        .get(indent..)
        .filter(|_| indent <= 3)?
        .strip_prefix('>')?;
    Some(rest.strip_prefix([' ', '\t']).unwrap_or(rest))
}

fn list_prefix(body: &str) -> Option<usize> {
    let bytes = body.as_bytes();
    let number = bytes
        .iter()
        .take(10)
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    let marker = match bytes.first() {
        Some(b'-' | b'+' | b'*') => 1,
        Some(_) if (1..=9).contains(&number) && matches!(bytes.get(number), Some(b'.' | b')')) => {
            number + 1
        }
        _ => return None,
    };
    let spaces = bytes[marker..]
        .iter()
        .take(5)
        .take_while(|byte| **byte == b' ')
        .count();
    (1..=4).contains(&spaces).then_some(marker + spaces)
}

fn fence(text: &str) -> Option<(u8, usize, &str)> {
    let mark @ (b'`' | b'~') = *text.as_bytes().first()? else {
        return None;
    };
    let count = text.bytes().take_while(|byte| *byte == mark).count();
    (count >= 3).then_some((mark, count, &text[count..]))
}

pub enum TableStart {
    Valid(Vec<Range<usize>>),
    Invalid,
    TooWide(usize),
}

pub fn table_start(header: Line<'_>, divider: Line<'_>) -> Option<TableStart> {
    if header.scope.is_none()
        || header.scope != divider.scope
        || is_heading(header.body.trim_start())
    {
        return None;
    }
    let mut count = 0;
    let mut ascii = true;
    for range in cell_ranges(divider.body) {
        let cell = &divider.body[range];
        let marks = cell.strip_prefix(':').unwrap_or(cell);
        let marks = marks.strip_suffix(':').unwrap_or(marks);
        if marks.is_empty()
            || !marks
                .chars()
                .all(|mark| matches!(mark, '-' | '－' | '—' | '–' | '−'))
        {
            return None;
        }
        ascii &= marks.bytes().all(|mark| mark == b'-');
        count += 1;
    }
    if count == 0 {
        return None;
    }
    let limit = MAX_GRAPH_DOCUMENT_BLOCKS as usize;
    let mut ranges = cell_ranges(header.body);
    let cells: Vec<_> = ranges.by_ref().take(limit).collect();
    let mut width = cells.len();
    let mut has_text = cells.iter().any(|cell| !cell.is_empty());
    for cell in ranges {
        width += 1;
        has_text |= !cell.is_empty();
    }
    if !has_text {
        return None;
    }
    if !ascii || count != width {
        return Some(TableStart::Invalid);
    }
    if width > limit {
        return Some(TableStart::TooWide(width));
    }
    Some(TableStart::Valid(cells))
}

fn is_heading(body: &str) -> bool {
    let marks = body
        .bytes()
        .take(7)
        .take_while(|byte| *byte == b'#')
        .count();
    (1..=6).contains(&marks)
        && body
            .as_bytes()
            .get(marks)
            .is_none_or(u8::is_ascii_whitespace)
}

pub enum Cells {
    Within(Vec<Range<usize>>),
    TooWide,
}

pub fn split_cells(value: &str, width: usize) -> Option<Cells> {
    let mut cells = cell_ranges(value);
    let kept: Vec<_> = cells.by_ref().take(width).collect();
    if cells.next().is_some() {
        Some(Cells::TooWide)
    } else {
        (!kept.is_empty()).then_some(Cells::Within(kept))
    }
}

/// 只切未转义的管线；无管线的行没有格。分隔行可用这一路逐格验形，无须攒进内存。
pub fn cell_ranges(value: &str) -> impl Iterator<Item = Range<usize>> {
    let left = value.len() - value.trim_start().len();
    let right = value.trim_end().len().max(left);
    let mut bytes = (left..right).zip(value.as_bytes()[left..right].iter().copied());
    let mut start = left;
    let mut escaped = false;
    let mut saw_pipe = false;
    std::iter::from_fn(move || {
        for (at, byte) in bytes.by_ref() {
            let pipe = byte == b'|' && !escaped;
            escaped = byte == b'\\' && !escaped;
            if pipe {
                saw_pipe = true;
                let begin = std::mem::replace(&mut start, at + 1);
                if at != left {
                    return Some(trim_range(value, begin..at));
                }
            }
        }
        if saw_pipe && start < right {
            let begin = std::mem::replace(&mut start, right);
            Some(trim_range(value, begin..right))
        } else {
            None
        }
    })
}

fn trim_range(text: &str, range: Range<usize>) -> Range<usize> {
    let raw = &text[range.clone()];
    let start = range.end - raw.trim_start().len();
    start..(range.start + raw.trim_end().len()).max(start)
}

// 地址可以另起一行。列表、引用、围栏里的定义也保守计入。
pub fn reference_definition(mut line: &str) -> bool {
    loop {
        line = line.trim_start();
        if let Some(rest) = line.strip_prefix('>') {
            line = rest;
        } else if let Some((marker, rest)) = line.split_once(char::is_whitespace)
            && (matches!(marker, "-" | "+" | "*")
                || marker.strip_suffix(['.', ')']).is_some_and(|digits| {
                    !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
                }))
        {
            line = rest;
        } else {
            break;
        }
    }
    line.starts_with('[') && line.contains("]:")
}

pub fn may_contain_link(row: &str, has_reference_definition: bool) -> bool {
    row.contains("](")
        || row.contains("![")
        || row.contains("][")
        || has_reference_definition
            && row.contains('[')
            && row.contains(']')
            && cell_ranges(row).any(|cell| {
                row[cell].split('[').skip(1).any(|part| {
                    part.split_once(']')
                        .is_some_and(|(label, _)| !label.trim().is_empty())
                })
            })
}
