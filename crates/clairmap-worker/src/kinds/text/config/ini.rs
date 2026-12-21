//! ini / cfg / conf（`clairmap.config`）：自写。宽松的行式语法，按“能提醒就不拒绝”处理：
//!
//! - `[section]` 起一段；节名里的点当作路径分隔（`[spring.datasource]` → `spring.datasource`）；没有节名的键在根；
//! - `key = value`、`key: value`、`key value`（第一个分隔符之前是键）；键两端的空白去掉，值两端的空白去掉；
//! - 注释：行首（去空白后）的 `;` 或 `#`；行内注释只认“空白后跟 `;`”——行内 `#` 不算（值里常见 `#`，如颜色）；
//! - 续行（值以 `\\` 结尾）：下一行接在值的后面（不换行），直到不以 `\\` 结尾的行；
//! - 拼不对的 `[`：当节名（到行尾），**不失败**；`]` 后的文字产出为正文段落，没有分隔符的行记一次省略；
//!   只有整份文件一个键值都读不出时才算失败（调用方退回行组分块）；
//! - 节名层数超过 [`CONFIG_MAX_DEPTH`]：失败。

use super::CONFIG_MAX_DEPTH;
use super::common::{self, Collected, LineIndex};
use clairmap_contracts::ir::FieldRecordKind;

pub(crate) fn parse(text: &str, lines: &LineIndex, out: &mut Collected) -> bool {
    let bytes = text.as_bytes();
    let mut section = common::KeyPath::default();
    section.set_record(FieldRecordKind::Section, 0);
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
            let inner = match inner.iter().position(|b| *b == b']') {
                Some(at) => {
                    let tail = String::from_utf8_lossy(&inner[at + 1..]);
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
        let (value, value_len) = match value.find(" ;").or_else(|| value.find("\t;")) {
            Some(at) => (value[..at].trim_end().to_owned(), at),
            None => (value.clone(), value.len()),
        };
        let value_start = line_start + lead + value_offset;
        if value.ends_with('\\') {
            pending = Some((path, value_start, value.trim_end_matches('\\').to_owned()));
            continue;
        }
        common::emit_leaf(
            out,
            lines,
            &path,
            &value,
            value_start,
            value_start + value_len,
        );
        keys += 1;
    }
    if let Some((path, key_start, value)) = pending.take() {
        common::emit_leaf(out, lines, &path, &value, key_start, text.len());
        keys += 1;
    }
    keys > 0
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
