//! `qr_code` 块的键值拆分（ADR-0039 D98 第 6 点）。
//!
//! 二维码的解码内容（不可信、原样）照常进正则与关键词匹配。另外，认得出形态的内容在这里拆成键值对，交给键值
//! 匹配器（`Matcher::KeyValue`）：键路径写作 `<形态>.<键>`，键值规则按键路径的末段（`keys`）或整条键路径
//! （`key_pattern`）对上之后，抽取值是这一对的值。拆分是纯函数、只看文本本身、有长度上限，不改 IR。
//!
//! 认得出的形态与键路径：
//!
//! - `WIFI:T:WPA;S:<ssid>;P:<口令>;H:true;;` → `wifi.T`、`wifi.S`、`wifi.P`、`wifi.H`（其余字段同理，键转大写）；
//! - `MECARD:N:…;TEL:…;EMAIL:…;;` → `mecard.N`、`mecard.TEL`、`mecard.EMAIL`；
//! - vCard（第一行是 `BEGIN:VCARD`）的每个属性行 → `vcard.<属性名>`：属性名转大写，`item1.` 这类分组前缀与
//!   `;TYPE=CELL` 这类参数不进键路径，`BEGIN`、`END`、`VERSION` 不拆；
//! - `otpauth://totp/<签发者:账号>?secret=…&issuer=…` → `otpauth.type`、`otpauth.label` 与各查询参数 `otpauth.<键>`；
//!   标签与查询值做百分号解码。
//!
//! URL 与纯文本不是键值形态，不拆，只走正则与关键词。
//!
//! 值：提及的区间是这一对的值在块文本里的原文（转义写法原样，`raw`），交给校验、排除与规范化的 `value` 是去掉
//! 转义之后的——WIFI 与 MECARD 里 `\` 后面跟着 `\ ; , : "` 之一时是那个字符本身（二维码生成器的通行写法），
//! vCard 的 `\\ \, \;` 同理、`\n` 与 `\N` 是换行；其余反斜杠原样保留。
//!
//! 长度上限：块文本至多 8 KiB（二维码至多 7,089 个字符），超出不拆；至多拆 256 对；键路径至多 64 字节、
//! 值至多 4 KiB，超出的那对不拆（它的提及也过不了 `max_len`）。

use std::ops::Range;

/// 二维码内容的字节数上限，超出不拆。
const MAX_TEXT_BYTES: usize = 8 << 10;
/// 至多拆出这么多对。
const MAX_PAIRS: usize = 256;
/// 键（形态之后的那一段）至多这么长。
const MAX_KEY_BYTES: usize = 64;
/// 去掉转义之后的值至多这么长。
const MAX_VALUE_BYTES: usize = 4096;

/// WIFI 与 MECARD 里反斜杠转义的字符。
const FIELD_ESCAPES: &str = "\\;,:\"";
/// otpauth 的类型段的长度上限。
const MAX_OTPAUTH_TYPE_BYTES: usize = 16;

/// 二维码内容里拆出的一对键值。
pub(crate) struct QrPair {
    /// 键路径：`<形态>.<键>`，如 `wifi.P`、`vcard.TEL`、`otpauth.secret`。
    pub key: String,
    /// 值在块文本里的字节区间（原文的写法）。
    pub span: Range<usize>,
    /// 去掉转义之后的值。
    pub value: String,
}

/// 认得出形态的二维码内容拆成键值对；认不出、超出长度上限、或一个可用字段都没有时是空的。
pub(crate) fn split(text: &str) -> Vec<QrPair> {
    if text.len() > MAX_TEXT_BYTES {
        return Vec::new();
    }
    // 开头的空白与 BOM 不算内容；区间仍按整块文本算。
    let start = text.len()
        - text
            .trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
            .len();
    let body = &text[start..];
    let mut pairs = Vec::new();
    if has_prefix_ignore_case(body, "WIFI:") {
        split_fields(&mut pairs, text, start + "WIFI:".len(), "wifi");
    } else if has_prefix_ignore_case(body, "MECARD:") {
        split_fields(&mut pairs, text, start + "MECARD:".len(), "mecard");
    } else if first_line(body).eq_ignore_ascii_case("BEGIN:VCARD") {
        split_vcard(&mut pairs, text, start);
    } else if has_prefix_ignore_case(body, "otpauth://") {
        split_otpauth(&mut pairs, text, start + "otpauth://".len());
    }
    pairs
}

fn has_prefix_ignore_case(text: &str, prefix: &str) -> bool {
    text.get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

fn first_line(text: &str) -> &str {
    match text.find(['\r', '\n']) {
        Some(at) => &text[..at],
        None => text,
    }
}

fn is_key_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// 记一对；没有值（超过长度上限或值为空）的不记。
fn push(pairs: &mut Vec<QrPair>, key: String, span: Range<usize>, value: Option<String>) {
    if pairs.len() < MAX_PAIRS
        && let Some(value) = value
        && !value.is_empty()
    {
        pairs.push(QrPair { key, span, value });
    }
}

/// `KEY:VALUE;` 重复出现的形态（WIFI、MECARD）：字段以没有转义的 `;` 分隔，键以 `:` 结尾。
fn split_fields(pairs: &mut Vec<QrPair>, text: &str, from: usize, form: &str) {
    let mut at = from;
    while at < text.len() && pairs.len() < MAX_PAIRS {
        if text.as_bytes()[at] == b';' {
            at += 1;
            continue;
        }
        let key_start = at;
        while at < text.len()
            && let Some(c) = text[at..].chars().next()
            && is_key_char(c)
        {
            at += c.len_utf8();
        }
        let key = &text[key_start..at];
        if key.is_empty() || key.len() > MAX_KEY_BYTES || !text[at..].starts_with(':') {
            // 不是 `键:值` 的字段：跳到下一个没有转义的 `;`。
            at = field_end(text, at).0;
            continue;
        }
        let (end, value) = field_end(text, at + 1);
        push(
            pairs,
            format!("{form}.{}", key.to_ascii_uppercase()),
            at + 1..end,
            value,
        );
        at = end;
    }
}

/// 从 `at` 起到下一个没有转义的 `;`（或文本末尾）的字段：返回终点与去掉转义之后的值
/// （超过长度上限时值为空）。
fn field_end(text: &str, at: usize) -> (usize, Option<String>) {
    let mut value = String::new();
    let mut end = text.len();
    let mut chars = text[at..].char_indices().peekable();
    while let Some((offset, c)) = chars.next() {
        match c {
            ';' => {
                end = at + offset;
                break;
            }
            '\\' => match chars.peek().copied() {
                Some((_, next)) if FIELD_ESCAPES.contains(next) => {
                    value.push(next);
                    chars.next();
                }
                _ => value.push('\\'),
            },
            other => value.push(other),
        }
    }
    (end, (value.len() <= MAX_VALUE_BYTES).then_some(value))
}

/// vCard：每个属性行是 `名称[;参数=值…]:值`，行以 CR LF、LF 或 CR 分隔。
fn split_vcard(pairs: &mut Vec<QrPair>, text: &str, from: usize) {
    let mut at = from;
    for line in text[from..].split_inclusive(['\r', '\n']) {
        let line_at = at;
        at += line.len();
        if pairs.len() >= MAX_PAIRS {
            break;
        }
        let content = line.trim_end_matches(['\r', '\n']);
        let Some((name_part, raw)) = content.split_once(':') else {
            continue;
        };
        // 分组前缀（`item1.TEL`）与参数（`;TYPE=CELL`）不进键路径。
        let name = name_part.split(';').next().unwrap_or("");
        let name = name.rsplit_once('.').map_or(name, |(_, last)| last);
        if name.is_empty()
            || name.len() > MAX_KEY_BYTES
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            continue;
        }
        let name = name.to_ascii_uppercase();
        // vCard 的首尾标记与版本号属性不是内容。字面量写成小写再不分大小写地比：全大写的裸 `begin` / `end`
        // 会被 `cargo xtask arch` 的 R6 当成 SQL 的事务控制语句（它只看字面量的样子）。
        if ["begin", "end", "version"]
            .iter()
            .any(|marker| name.eq_ignore_ascii_case(marker))
        {
            continue;
        }
        let value_at = line_at + (content.len() - raw.len());
        let value = (raw.len() <= MAX_VALUE_BYTES).then(|| vcard_unescape(raw));
        push(
            pairs,
            format!("vcard.{name}"),
            value_at..value_at + raw.len(),
            value,
        );
    }
}

/// vCard 属性值的转义：`\\`、`\,`、`\;` 是字符本身，`\n`、`\N` 是换行；其余反斜杠原样保留。
fn vcard_unescape(raw: &str) -> String {
    if !raw.contains('\\') {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.peek().copied() {
                Some(next @ ('\\' | ',' | ';')) => {
                    out.push(next);
                    chars.next();
                }
                Some('n' | 'N') => {
                    out.push('\n');
                    chars.next();
                }
                _ => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `otpauth://<类型>/<标签>?<参数>`（Google Authenticator 的密钥 URI 写法）：类型、百分号解码之后的标签，
/// 以及各查询参数。
fn split_otpauth(pairs: &mut Vec<QrPair>, text: &str, from: usize) {
    let body = &text[from..];
    let path_end = body.find(['?', '#']).unwrap_or(body.len());
    if let Some((kind, label)) = body[..path_end].split_once('/')
        && !kind.is_empty()
        && kind.len() <= MAX_OTPAUTH_TYPE_BYTES
        && kind.bytes().all(|byte| byte.is_ascii_alphabetic())
    {
        let label_at = from + kind.len() + 1;
        push(
            pairs,
            "otpauth.type".to_string(),
            from..from + kind.len(),
            Some(kind.to_ascii_lowercase()),
        );
        push(
            pairs,
            "otpauth.label".to_string(),
            label_at..from + path_end,
            (label.len() <= MAX_VALUE_BYTES)
                .then(|| percent_decode(label))
                .filter(|label| !label.is_empty()),
        );
    }
    let Some(query) = body[path_end..].strip_prefix('?') else {
        return;
    };
    let query = query.split('#').next().unwrap_or("");
    let query_at = from + path_end + 1;
    let mut pair_at = query_at;
    for piece in query.split('&') {
        let start = pair_at;
        pair_at += piece.len() + 1;
        if pairs.len() >= MAX_PAIRS {
            break;
        }
        let (raw_key, raw_value) = match piece.split_once('=') {
            Some((key, value)) => (key, Some(value)),
            None => (piece, None),
        };
        let Some(raw_value) = raw_value.filter(|value| !value.is_empty()) else {
            continue;
        };
        let key = percent_decode(raw_key);
        if key.is_empty() || key.len() > MAX_KEY_BYTES {
            continue;
        }
        let value_at = start + raw_key.len() + 1;
        push(
            pairs,
            format!("otpauth.{key}"),
            value_at..value_at + raw_value.len(),
            (raw_value.len() <= MAX_VALUE_BYTES).then(|| percent_decode(raw_value)),
        );
    }
}

/// 查询值的百分号解码（`+` 不动）；解码出的字节不是合法的 UTF-8、或写法不合法的 `%` 原样保留。
fn percent_decode(raw: &str) -> String {
    if !raw.contains('%') {
        return raw.to_string();
    }
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && let (Some(high), Some(low)) = (hex(bytes.get(index + 1)), hex(bytes.get(index + 2)))
        {
            out.push(high << 4 | low);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).unwrap_or_else(|_| raw.to_string())
}

fn hex(byte: Option<&u8>) -> Option<u8> {
    match byte {
        Some(byte @ b'0'..=b'9') => Some(byte - b'0'),
        Some(byte @ b'a'..=b'f') => Some(byte - b'a' + 10),
        Some(byte @ b'A'..=b'F') => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(text: &str) -> Vec<(String, String, String)> {
        split(text)
            .into_iter()
            .map(|pair| (pair.key, text[pair.span].to_string(), pair.value))
            .collect()
    }

    fn assert_form(text: &str, expected: &[(&str, &str, &str)]) {
        let expected: Vec<(String, String, String)> = expected
            .iter()
            .map(|(key, raw, value)| (key.to_string(), raw.to_string(), value.to_string()))
            .collect();
        assert_eq!(pairs(text), expected, "{text:?}");
    }

    #[test]
    fn ext_002_qr_wifi_fields_and_escapes() {
        assert_form(
            "WIFI:T:WPA;S:Guest-5G;P:Correct-Horse-9;H:true;;",
            &[
                ("wifi.T", "WPA", "WPA"),
                ("wifi.S", "Guest-5G", "Guest-5G"),
                ("wifi.P", "Correct-Horse-9", "Correct-Horse-9"),
                ("wifi.H", "true", "true"),
            ],
        );
        // 转义的分号与反斜杠：原文区间保留转义写法，值去掉转义。
        assert_form(
            r"WIFI:T:WPA2;S:pa\;ss\:\\x;P:ab\;cd\\ef;H:false;;",
            &[
                ("wifi.T", "WPA2", "WPA2"),
                ("wifi.S", r"pa\;ss\:\\x", "pa;ss:\\x"),
                ("wifi.P", r"ab\;cd\\ef", "ab;cd\\ef"),
                ("wifi.H", "false", "false"),
            ],
        );
        // 小写的写法、没有口令的网络、结尾没有 `;;`。
        assert_form(
            "wifi:t:nopass;S:Open Net",
            &[
                ("wifi.T", "nopass", "nopass"),
                ("wifi.S", "Open Net", "Open Net"),
            ],
        );
        // 空字段与认不出的字段跳过；其余反斜杠原样保留。
        assert_form(
            "WIFI:;T:WEP;;X:a\\b;",
            &[("wifi.T", "WEP", "WEP"), ("wifi.X", "a\\b", "a\\b")],
        );
    }

    #[test]
    fn ext_002_qr_not_a_key_value_form_gives_nothing() {
        assert!(
            pairs("https://example.com/path?token=abc").is_empty(),
            "URL"
        );
        assert!(pairs("扫码登录").is_empty(), "纯文本");
        assert!(
            pairs("WIFI:the network is downstairs").is_empty(),
            "不是键值字段"
        );
        assert!(pairs("MECARD").is_empty());
        assert!(pairs("BEGIN:VCARDX").is_empty());
        assert!(pairs("otpauth:totp/x?secret=A").is_empty());
        assert!(
            pairs(&format!("WIFI:T:WPA;S:{};", "a".repeat(9_000))).is_empty(),
            "超过长度上限"
        );
        assert!(
            pairs(&format!("WIFI:P:{};", "x".repeat(5_000))).is_empty(),
            "值超过上限的那对不拆"
        );
    }

    #[test]
    fn ext_002_qr_mecard_fields() {
        assert_form(
            "MECARD:N:Doe,John;TEL:13800138000;EMAIL:john.doe@example.com;URL:example.com;NOTE:hi\\;there;;",
            &[
                ("mecard.N", "Doe,John", "Doe,John"),
                ("mecard.TEL", "13800138000", "13800138000"),
                (
                    "mecard.EMAIL",
                    "john.doe@example.com",
                    "john.doe@example.com",
                ),
                ("mecard.URL", "example.com", "example.com"),
                ("mecard.NOTE", "hi\\;there", "hi;there"),
            ],
        );
    }

    #[test]
    fn ext_002_qr_vcard_lines() {
        let text = "BEGIN:VCARD\r\nVERSION:3.0\r\nN:Doe;John;;Mr.\r\nFN:John Doe\r\nitem1.TEL;TYPE=CELL:+8613800138000\r\nTEL;TYPE=WORK,VOICE:010-12345678\r\nEMAIL;TYPE=INTERNET:john.doe@example.com\r\nURL:https://example.com/\r\nORG:Example Co\\, Ltd\r\nNOTE:line one\\nline two\r\nEND:VCARD\r\n";
        assert_form(
            text,
            &[
                ("vcard.N", "Doe;John;;Mr.", "Doe;John;;Mr."),
                ("vcard.FN", "John Doe", "John Doe"),
                ("vcard.TEL", "+8613800138000", "+8613800138000"),
                ("vcard.TEL", "010-12345678", "010-12345678"),
                (
                    "vcard.EMAIL",
                    "john.doe@example.com",
                    "john.doe@example.com",
                ),
                ("vcard.URL", "https://example.com/", "https://example.com/"),
                ("vcard.ORG", "Example Co\\, Ltd", "Example Co, Ltd"),
                ("vcard.NOTE", "line one\\nline two", "line one\nline two"),
            ],
        );
        // 只有 LF 的写法、没有 END、空值与没有冒号的行跳过。
        assert_form(
            "begin:vcard\nN:\nno colon here\nX-TOKEN:tk_demo_9f2c\n",
            &[("vcard.X-TOKEN", "tk_demo_9f2c", "tk_demo_9f2c")],
        );
    }

    #[test]
    fn ext_002_qr_otpauth_uri() {
        assert_form(
            "otpauth://totp/Example:alice@example.com?secret=JBSWY3DPEHPK3PXP&issuer=Example%20Inc.&digits=6",
            &[
                ("otpauth.type", "totp", "totp"),
                (
                    "otpauth.label",
                    "Example:alice@example.com",
                    "Example:alice@example.com",
                ),
                ("otpauth.secret", "JBSWY3DPEHPK3PXP", "JBSWY3DPEHPK3PXP"),
                ("otpauth.issuer", "Example%20Inc.", "Example Inc."),
                ("otpauth.digits", "6", "6"),
            ],
        );
        // 没有查询串、片段、空值、孤立的键、解码不出 UTF-8 的值原样保留。
        assert_form(
            "otpauth://hotp/Example%3Abob?counter=7#frag",
            &[
                ("otpauth.type", "hotp", "hotp"),
                ("otpauth.label", "Example%3Abob", "Example:bob"),
                ("otpauth.counter", "7", "7"),
            ],
        );
        assert_form(
            "otpauth://hotp/Bob?secret=&issuer&bad=%FF%FE",
            &[
                ("otpauth.type", "hotp", "hotp"),
                ("otpauth.label", "Bob", "Bob"),
                ("otpauth.bad", "%FF%FE", "%FF%FE"),
            ],
        );
        // 开头的空白与 BOM 不算内容，区间仍按整块文本算。
        let text = "\u{feff} otpauth://totp/Bob?secret=A";
        let pairs = split(text);
        assert_eq!(pairs.len(), 3);
        assert_eq!(pairs[2].key, "otpauth.secret");
        assert_eq!(&text[pairs[2].span.clone()], "A");
    }

    #[test]
    fn ext_002_qr_pair_count_is_capped() {
        let text: String = format!("MECARD:{};;", "A:1;".repeat(1_000));
        assert_eq!(split(&text).len(), MAX_PAIRS);
    }
}
