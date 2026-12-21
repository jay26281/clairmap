//! ini / cfg / conf（`clairmap.config`）：自写。宽松的行式语法，按“能提醒就不拒绝”处理：
//!
//! - `[section]` 起一段；节名里的点当作路径分隔（`[spring.datasource]` → `spring.datasource`）；没有节名的键在根；
//! - `key = value`、`key: value`、`key value`（第一个分隔符之前是键）；键两端的空白去掉，值两端的空白去掉；
//! - 注释：行首（去空白后）的 `;` 或 `#`；行内注释只认“空白后跟 `;`”，也单独出块；值里的 `#` 原样保留；
//! - 续行（值以 `\\` 结尾）：下一行接在值的后面（不换行），直到不以 `\\` 结尾的行；
//! - SecureCRT 的 `Z:"Description"` 声明十六进制行数，缩进的描述续文随值保留；
//! - 拼不对的 `[`：当节名（到行尾），**不失败**；`]` 后的文字产出为正文段落，没有分隔符的行记一次省略；
//!   无键值的节名不能由键路径交代，入口核对时补存原文，未交代内容过多时退回行组分块；
//! - 节名层数超过 [`CONFIG_MAX_DEPTH`]：失败。

use super::CONFIG_MAX_DEPTH;
use super::common::{self, Collected, LineIndex};
use clairmap_contracts::ir::FieldRecordKind;

pub(crate) fn parse(text: &str, lines: &LineIndex, out: &mut Collected) -> bool {
    let bytes = text.as_bytes();
    let mut section = common::KeyPath::default();
    section.set_record(FieldRecordKind::Section, 0);
    let mut section_header = None;
    let mut pos = 0usize;
    let mut keys = 0usize;
    // 续行：还没发出去的键（键起点、已攒的值）
    let mut pending: Option<(common::KeyPath, usize, String)> = None;
    while pos <= bytes.len() {
        if pos >= bytes.len() {
            break;
        }
        let line_end = eol(bytes, pos);
        let raw = &bytes[pos..line_end];
        let lead = raw.len() - trim_ws(raw).len();
        let body = &raw[lead.min(raw.len())..];
        let body = trim_end(body);
        let line_start = pos;
        let next = pos
            + (bytes[pos..]
                .iter()
                .position(|b| *b == b'\n')
                .map_or(bytes.len() - pos, |i| i + 1));
        pos = next;

        // 续行：接上去
        if let Some((path, key_start, mut value)) = pending.take() {
            let piece = String::from_utf8_lossy(body).into_owned();
            if let Some(without) = piece.strip_suffix('\\') {
                value.push_str(without);
                pending = Some((path, key_start, value));
                continue;
            }
            value.push_str(&piece);
            common::emit_leaf(out, lines, &path, &value, key_start, line_end);
            keys += 1;
            continue;
        }

        if body.is_empty() {
            continue;
        }
        if body[0] == b';' || body[0] == b'#' {
            let content_start = line_start + lead + 1;
            out.coverage.mark(content_start - 1..content_start);
            let content = String::from_utf8_lossy(&body[1..]).into_owned();
            out.comment(
                content.trim(),
                content_start,
                line_start + lead + body.len(),
                lines,
            );
            continue;
        }
        if body[0] == b'[' {
            let inner = &body[1..];
            section_header = None;
            let inner = match inner.iter().position(|b| *b == b']') {
                Some(at) => {
                    let start = line_start + lead;
                    let end = start + at + 2;
                    let name = std::str::from_utf8(&inner[..at]).unwrap_or_default();
                    let tail = String::from_utf8_lossy(&inner[at + 1..]);
                    // 只认能还原为路径的节名和一个尾段。多列分号记录的节首需要保留原文。
                    let multiple_fields = tail
                        .trim_start()
                        .strip_prefix(';')
                        .is_some_and(|rest| rest.contains(';'));
                    if !multiple_fields
                        && name
                            .trim()
                            .split(['.', ':'])
                            .all(|part| bare_name(part.trim()))
                    {
                        section_header = Some(start..end);
                    }
                    let content = tail.trim();
                    if !content.is_empty() {
                        let start =
                            line_start + lead + at + 2 + (tail.len() - tail.trim_start().len());
                        out.comment(content, start, start + content.len(), lines);
                    }
                    &inner[..at]
                }
                None => inner,
            };
            let name = String::from_utf8_lossy(inner).into_owned();
            section = common::KeyPath::default();
            section.set_record(FieldRecordKind::Section, line_start + lead);
            for segment in name
                .trim()
                .split('.')
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                section.push(segment);
            }
            if section.len() >= CONFIG_MAX_DEPTH {
                return false;
            }
            continue;
        }

        // 键值分隔：第一个 `=` 或 `:`；都没有时第一个空白
        let line_str = String::from_utf8_lossy(body).into_owned();
        let sep = line_str
            .find(['=', ':'])
            .or_else(|| line_str.find(char::is_whitespace));
        let Some(at) = sep else {
            // 没有分隔符的行多半是散落的文字，记一次省略。
            out.note_omitted(line_str.len());
            out.coverage
                .mark(line_start + lead..line_start + lead + body.len());
            continue;
        };
        let (k, v) = line_str.split_at(at);
        // 分隔符可能是多字节的空白字符（如 U+3000 全角空格），按它自己的长度跳过，不能写死 1
        let sep_len = v.chars().next().map_or(0, char::len_utf8);
        let v = &v[sep_len..];
        let v_lead = v.len() - v.trim_start().len();
        let (key, value, value_offset) = (
            k.trim().to_owned(),
            v.trim_start().to_owned(),
            at + sep_len + v_lead,
        );
        let mut path = section.clone();
        if key.starts_with(['"', '\''])
            || key
                .split('.')
                .any(|part| part.is_empty() || part.starts_with('['))
        {
            path.push(&key);
        } else {
            for segment in key.split('.') {
                path.push(segment);
            }
        }
        // 行内注释：空白后跟 `;`
        let comment = value.find(" ;").or_else(|| value.find("\t;"));
        let (value_text, value_len) = comment.map_or((value.as_str(), value.len()), |at| {
            (value[..at].trim_end(), at)
        });
        let value_start = line_start + lead + value_offset;
        let explicit_assignment = line_str.as_bytes()[at] == b'=';
        if bare_name(&key)
            || quoted_name(&key)
            || (explicit_assignment && !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit()))
        {
            out.coverage.mark(line_start + lead..value_start);
            if let Some(header) = section_header.take() {
                out.coverage.mark(header);
            }
        }
        if lead == 0
            && let Some((end, next)) = securecrt_description_end(&line_str, &text[pos..])
        {
            common::emit_leaf(
                out,
                lines,
                &path,
                &text[value_start..pos + end],
                value_start,
                pos + end,
            );
            pos += next;
            keys += 1;
            continue;
        }
        if let Some(piece) = value_text.strip_suffix('\\')
            && comment.is_none()
        {
            pending = Some((path, value_start, piece.to_owned()));
            continue;
        }
        common::emit_leaf(
            out,
            lines,
            &path,
            value_text,
            value_start,
            value_start + value_len,
        );
        if let Some(at) = comment {
            let comment = &value[at + 1..];
            let comment_start = value_start + at + 1;
            out.comment(comment, comment_start, comment_start + comment.len(), lines);
        }
        keys += 1;
    }
    if let Some((path, key_start, value)) = pending.take() {
        common::emit_leaf(out, lines, &path, &value, key_start, text.len());
        keys += 1;
    }
    keys > 0
}

/// 返回描述续文的结束位置和下一条记录的起点，均相对于续文的开头。
/// 只有声明的行数全部匹配时才消费续文，避免错误的行数吞掉后续字段。
fn securecrt_description_end(header: &str, rest: &str) -> Option<(usize, usize)> {
    let count = header.strip_prefix("Z:\"Description\"=")?;
    if count.len() != 8 || !count.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let count = u32::from_str_radix(count, 16).ok()?;
    if count == 0 {
        return None;
    }

    let mut rows = rest.split_inclusive('\n');
    let mut end = 0;
    let mut next = 0;
    for _ in 0..count {
        let row = rows.next()?;
        let line = row.strip_suffix('\n').unwrap_or(row);
        let line = line.strip_suffix('\r').unwrap_or(line);
        if !line.starts_with([' ', '\t']) {
            return None;
        }
        end = next + line.len();
        next += row.len();
    }
    Some((end, next))
}

fn bare_name(name: &str) -> bool {
    name.chars()
        .next()
        .is_some_and(|first| first.is_alphabetic() || first == '_')
        && name
            .chars()
            .all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.' | ' ' | '\t'))
}

fn quoted_name(name: &str) -> bool {
    ['"', '\''].into_iter().any(|quote| {
        name.strip_prefix(quote)
            .and_then(|body| body.strip_suffix(quote))
            .is_some_and(|body| !body.is_empty())
    })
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

fn trim_ws(bytes: &[u8]) -> &[u8] {
    let mut start = 0;
    while start < bytes.len() && (bytes[start] == b' ' || bytes[start] == b'\t') {
        start += 1;
    }
    &bytes[start..]
}

fn trim_end(bytes: &[u8]) -> &[u8] {
    let mut end = bytes.len();
    while end > 0 && (bytes[end - 1] == b' ' || bytes[end - 1] == b'\t' || bytes[end - 1] == b'\r')
    {
        end -= 1;
    }
    &bytes[..end]
}

#[cfg(test)]
mod tests {
    use super::*;
    use clairmap_contracts::ir::QualityFlag;

    #[test]
    fn prs_007_securecrt_description_requires_all_declared_rows() {
        let rows = " 第一行\r\n \r\n S:\"样例描述\"=第三行";
        let rest = format!("{rows}\r\nS:\"Hostname\"=lab.example");
        assert_eq!(
            securecrt_description_end("Z:\"Description\"=00000003", &rest),
            Some((rows.len(), rows.len() + 2))
        );
        assert_eq!(
            securecrt_description_end("Z:\"Description\"=00000004", &rest),
            None
        );
        assert_eq!(
            securecrt_description_end("Z:\"Description\"=00000000", rows),
            None
        );
        assert_eq!(
            securecrt_description_end("Z:\"Description\"=00000004", rows),
            None
        );
    }

    #[test]
    fn prs_001_ini_preserves_section_suffix_and_reports_bare_line() {
        let text = "[main] 尾文\r\n  散文  \r\n[child] \t\r\n\r\nkey = value\r\n";
        let mut out = Collected::default();
        out.max_blocks = 16;
        out.max_bytes = 1024;

        assert!(parse(text, &LineIndex::new(text), &mut out));
        assert_eq!(out.omitted, 1, "只略去无分隔符的行");
        assert_eq!(out.omitted_bytes, "散文".len() as u64);
        assert!(out.quality.contains(&QualityFlag::Truncated));
        assert_eq!(out.blocks.len(), 2);
        let tail = &out.blocks[0].spec;
        assert!(matches!(
            tail.kind,
            clairmap_contracts::ir::BlockKind::Paragraph
        ));
        assert_eq!(tail.text, "尾文");
        assert_eq!(tail.locator.line_start, Some(1));
        let spec = &out.blocks[1].spec;
        assert!(matches!(
            &spec.kind,
            clairmap_contracts::ir::BlockKind::KeyValue { key } if key == "child.key"
        ));
        assert_eq!(spec.locator.line_start, Some(5));

        let text = "[main] 尾文\n散文\n";
        assert!(!parse(
            text,
            &LineIndex::new(text),
            &mut Collected::default()
        ));
    }
}
