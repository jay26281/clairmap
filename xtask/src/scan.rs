//! 架构检查用的轻量文本扫描：Rust 源码里抹掉注释、取出字符串字面量，SQL 里抹掉注释与字符串内容。
//!
//! 目的只是让“注释或字符串里提到某个词”不被误当成代码（反之亦然），不是完整的词法分析器。
//! 骨架与清理后的 SQL 都保留全部换行，所以在它们上面算出的行号与原文一致。

/// 一个字符串字面量（普通、原始、字节、C 字符串都算）。
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Literal {
    /// 起始行（从 1 起）。
    pub line: usize,
    /// 字面量（含 `b`、`r#` 之类的前缀）在骨架里的起始字节偏移；`&skeleton[..offset]` 就是它前面的代码。
    pub offset: usize,
    /// 内容：普通字符串已处理转义，原始字符串原样。
    pub text: String,
    /// 内容里源码换行的位置：`(内容中的字符偏移, 该偏移起所在的源码行号)`，按偏移升序。
    /// 内容里的 `\n` 转义会变成真正的换行，但它在源码里并没有换行；行尾反斜杠续行则相反，吃掉了源码里的换行。
    /// 所以内容里的行号不能直接数换行符，要按这张表换算回源码行号（见 [`source_line_at`]）。
    pub breaks: Vec<(usize, usize)>,
}

/// 按换行表换算源码行号：`first` 是起始行，`breaks` 见 [`Literal::breaks`]，
/// `char_offset` 是内容里的字符偏移（不是字节偏移）。
pub(crate) fn source_line_at(first: usize, breaks: &[(usize, usize)], char_offset: usize) -> usize {
    let at = breaks.partition_point(|(start, _)| *start <= char_offset);
    if at == 0 { first } else { breaks[at - 1].1 }
}

/// 读取字符串时累积的内容：同时数字符数、记录源码换行（行号只在源码真的换行时才变）。
struct Collected {
    text: String,
    chars: usize,
    breaks: Vec<(usize, usize)>,
}

impl Collected {
    fn new() -> Self {
        Collected {
            text: String::new(),
            chars: 0,
            breaks: Vec::new(),
        }
    }

    fn push(&mut self, c: char) {
        self.text.push(c);
        self.chars += 1;
    }

    /// 源码走到了第 `line` 行：此后的内容属于这一行。
    fn new_line(&mut self, line: usize) {
        self.breaks.push((self.chars, line));
    }
}

/// 扫描 Rust 源码的结果。
#[derive(Debug)]
pub(crate) struct RustSource {
    /// 骨架：注释、字符串与字符字面量的内容都换成空格，换行保留。
    pub skeleton: String,
    /// 全部字符串字面量，按出现顺序。
    pub literals: Vec<Literal>,
}

/// 扫描 Rust 源码：抹掉行注释与（可嵌套的）块注释，取出字符串字面量。
pub(crate) fn scan_rust(source: &str) -> RustSource {
    let chars: Vec<char> = source.chars().collect();
    let mut skeleton = String::with_capacity(source.len());
    let mut literals = Vec::new();
    let mut line = 1usize;
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if c == '/' && next == Some('/') {
            while i < chars.len() && chars[i] != '\n' {
                skeleton.push(' ');
                i += 1;
            }
        } else if c == '/' && next == Some('*') {
            let mut depth = 0usize;
            while i < chars.len() {
                let here = chars[i];
                let after = chars.get(i + 1).copied();
                if here == '/' && after == Some('*') {
                    depth += 1;
                    skeleton.push_str("  ");
                    i += 2;
                } else if here == '*' && after == Some('/') {
                    depth = depth.saturating_sub(1);
                    skeleton.push_str("  ");
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    skeleton.push(blank(here));
                    if here == '\n' {
                        line += 1;
                    }
                    i += 1;
                }
            }
        } else if c == '"' {
            let token_start = skeleton.len();
            i = read_string(
                &chars,
                i,
                token_start,
                &mut skeleton,
                &mut literals,
                &mut line,
            );
        } else if c == '\'' {
            i = read_quote(&chars, i, &mut skeleton);
        } else if c.is_alphabetic() || c == '_' {
            let token_start = skeleton.len();
            let start = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let ident: String = chars[start..i].iter().collect();
            let after = chars.get(i).copied();
            match (ident.as_str(), after) {
                ("b" | "c", Some('"')) => {
                    skeleton.push_str(&ident);
                    i = read_string(
                        &chars,
                        i,
                        token_start,
                        &mut skeleton,
                        &mut literals,
                        &mut line,
                    );
                }
                ("b", Some('\'')) => {
                    skeleton.push('b');
                    i = read_quote(&chars, i, &mut skeleton);
                }
                ("r" | "br" | "cr", Some('"' | '#')) => {
                    let hashes = chars[i..].iter().take_while(|&&h| h == '#').count();
                    if chars.get(i + hashes) == Some(&'"') {
                        skeleton.push_str(&ident);
                        i = read_raw_string(
                            &chars,
                            i + hashes,
                            hashes,
                            token_start,
                            &mut skeleton,
                            &mut literals,
                            &mut line,
                        );
                    } else {
                        // `r#type` 之类的原始标识符
                        skeleton.push_str(&ident);
                    }
                }
                _ => skeleton.push_str(&ident),
            }
        } else {
            skeleton.push(c);
            if c == '\n' {
                line += 1;
            }
            i += 1;
        }
    }
    RustSource { skeleton, literals }
}

fn blank(c: char) -> char {
    if c == '\n' { '\n' } else { ' ' }
}

/// 读取普通字符串，`start` 指向起始的 `"`；返回字符串之后的位置。
fn read_string(
    chars: &[char],
    start: usize,
    token_start: usize,
    skeleton: &mut String,
    literals: &mut Vec<Literal>,
    line: &mut usize,
) -> usize {
    let first_line = *line;
    let mut text = Collected::new();
    skeleton.push('"');
    let mut i = start + 1;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '"' => {
                i += 1;
                break;
            }
            '\\' => {
                let escaped = chars.get(i + 1).copied();
                // 反斜杠与它后面的转义内容一共占多少个字符
                let mut consumed = 2usize;
                match escaped {
                    Some('n') => text.push('\n'),
                    Some('t') => text.push('\t'),
                    Some('r') => text.push('\r'),
                    Some('0') => text.push('\0'),
                    Some('x') => {
                        let digits: String = chars.iter().skip(i + 2).take(2).collect();
                        if let Ok(byte) = u8::from_str_radix(&digits, 16) {
                            text.push(char::from(byte));
                        }
                        consumed = 4;
                    }
                    Some('u') => {
                        // `\u{1F600}`：吃到右花括号为止
                        let mut j = i + 2;
                        let mut digits = String::new();
                        while j < chars.len() && chars[j] != '}' {
                            if chars[j] != '{' {
                                digits.push(chars[j]);
                            }
                            j += 1;
                        }
                        if let Some(decoded) = u32::from_str_radix(&digits, 16)
                            .ok()
                            .and_then(char::from_u32)
                        {
                            text.push(decoded);
                        }
                        consumed = j + 1 - i;
                    }
                    Some('\n' | '\r') => {
                        // 行尾反斜杠：吃掉换行和下一行的缩进
                        skeleton.push(' ');
                        let before = *line;
                        let mut j = i + 1;
                        while j < chars.len() && chars[j].is_whitespace() {
                            skeleton.push(blank(chars[j]));
                            if chars[j] == '\n' {
                                *line += 1;
                            }
                            j += 1;
                        }
                        if *line != before {
                            text.new_line(*line);
                        }
                        i = j;
                        continue;
                    }
                    Some(other) => text.push(other),
                    None => {}
                }
                for _ in 0..consumed {
                    skeleton.push(' ');
                }
                i += consumed;
            }
            _ => {
                text.push(c);
                skeleton.push(blank(c));
                if c == '\n' {
                    *line += 1;
                    text.new_line(*line);
                }
                i += 1;
            }
        }
    }
    skeleton.push('"');
    literals.push(Literal {
        line: first_line,
        offset: token_start,
        text: text.text,
        breaks: text.breaks,
    });
    i
}

/// 读取原始字符串，`quote` 指向起始的 `"`，`hashes` 是 `#` 的个数；返回字符串之后的位置。
fn read_raw_string(
    chars: &[char],
    quote: usize,
    hashes: usize,
    token_start: usize,
    skeleton: &mut String,
    literals: &mut Vec<Literal>,
    line: &mut usize,
) -> usize {
    let first_line = *line;
    let mut text = Collected::new();
    // 起始的 #...#" 在骨架里留一个引号
    for _ in 0..hashes {
        skeleton.push(' ');
    }
    skeleton.push('"');
    let mut i = quote + 1;
    while i < chars.len() {
        if chars[i] == '"' && chars[i + 1..].iter().take_while(|&&h| h == '#').count() >= hashes {
            i += 1 + hashes;
            break;
        }
        text.push(chars[i]);
        skeleton.push(blank(chars[i]));
        if chars[i] == '\n' {
            *line += 1;
            text.new_line(*line);
        }
        i += 1;
    }
    skeleton.push('"');
    literals.push(Literal {
        line: first_line,
        offset: token_start,
        text: text.text,
        breaks: text.breaks,
    });
    i
}

/// 处理 `'`：字符字面量整体换成空格；生命周期与标签（`'a`）原样保留。返回之后的位置。
fn read_quote(chars: &[char], start: usize, skeleton: &mut String) -> usize {
    let first = chars.get(start + 1).copied();
    let end = if first == Some('\\') {
        // `'\n'`、`'\''`、`'\u{1F600}'`：从转义字符之后找右引号
        (start + 3..chars.len()).find(|&j| chars[j] == '\'')
    } else if chars.get(start + 2) == Some(&'\'') && first != Some('\'') {
        Some(start + 2)
    } else {
        None
    };
    match end {
        Some(end) => {
            for _ in start..=end {
                skeleton.push(' ');
            }
            end + 1
        }
        None => {
            skeleton.push('\'');
            start + 1
        }
    }
}

/// 后面跟单引号时，那个单引号括起来的是对象名而不是字符串的关键字：SQLite 接受 `FROM 'aud_event'`
/// 这样把单引号当标识符用，所以这种位置的单引号内容不能抹掉。
const OBJECT_NAME_INTRODUCERS: &[&str] = &[
    "FROM",
    "JOIN",
    "INTO",
    "UPDATE",
    "TABLE",
    "INDEX",
    "TRIGGER",
    "VIEW",
    "EXISTS",
    "ON",
    "TO",
    "REFERENCES",
];

/// `out` 末尾（跳过空白后）的单词是不是 [`OBJECT_NAME_INTRODUCERS`] 之一。
fn follows_object_keyword(out: &str) -> bool {
    let trimmed = out.trim_end();
    let word_start = trimmed
        .char_indices()
        .rev()
        .find(|(_, c)| !(c.is_ascii_alphanumeric() || *c == '_'))
        .map_or(0, |(at, c)| at + c.len_utf8());
    let word = &trimmed[word_start..];
    OBJECT_NAME_INTRODUCERS
        .iter()
        .any(|keyword| keyword.eq_ignore_ascii_case(word))
}

/// 清理 SQL 文本：抹掉 `--` 与 `/* */` 注释，单引号字符串的内容换成空格（引号保留）。
/// 双引号、反引号与方括号里的标识符原样保留；紧跟在 `FROM`、`JOIN`、`INTO`、`UPDATE`、`TABLE` 等
/// 关键字后的单引号内容也保留（SQLite 把它当标识符，见 [`OBJECT_NAME_INTRODUCERS`]）。
///
/// 输出与输入的字符数相同、换行位置相同（多字节字符被抹掉时换成一个空格，字节数会变）。
pub(crate) fn clean_sql(text: &str) -> String {
    #[derive(PartialEq)]
    enum State {
        Normal,
        LineComment,
        BlockComment,
        Single,
        /// 单引号括起来的对象名：内容原样保留。
        SingleName,
        Double,
        Tick,
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut state = State::Normal;
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        match state {
            State::Normal => {
                if c == '-' && next == Some('-') {
                    state = State::LineComment;
                    out.push_str("  ");
                    i += 2;
                } else if c == '/' && next == Some('*') {
                    state = State::BlockComment;
                    out.push_str("  ");
                    i += 2;
                } else {
                    state = match c {
                        '\'' if follows_object_keyword(&out) => State::SingleName,
                        '\'' => State::Single,
                        '"' => State::Double,
                        '`' => State::Tick,
                        _ => State::Normal,
                    };
                    out.push(c);
                    i += 1;
                }
            }
            State::LineComment => {
                if c == '\n' {
                    state = State::Normal;
                    out.push('\n');
                } else {
                    out.push(' ');
                }
                i += 1;
            }
            State::BlockComment => {
                if c == '*' && next == Some('/') {
                    state = State::Normal;
                    out.push_str("  ");
                    i += 2;
                } else {
                    out.push(blank(c));
                    i += 1;
                }
            }
            State::Single => {
                if c == '\'' && next == Some('\'') {
                    // `''` 是字符串里的单引号
                    out.push_str("  ");
                    i += 2;
                } else {
                    if c == '\'' {
                        state = State::Normal;
                        out.push('\'');
                    } else {
                        out.push(blank(c));
                    }
                    i += 1;
                }
            }
            State::SingleName => {
                if c == '\'' && next == Some('\'') {
                    out.push_str("''");
                    i += 2;
                } else {
                    if c == '\'' {
                        state = State::Normal;
                    }
                    out.push(c);
                    i += 1;
                }
            }
            State::Double | State::Tick => {
                let closing = if state == State::Double { '"' } else { '`' };
                if c == closing {
                    state = State::Normal;
                }
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

/// 偏移量所在的行号（从 1 起）。
pub(crate) fn line_at(text: &str, offset: usize) -> usize {
    text[..offset.min(text.len())].matches('\n').count() + 1
}

#[cfg(test)]
mod tests {
    use super::{clean_sql, line_at, scan_rust, source_line_at};

    #[test]
    fn arc_005_scan_blanks_comments_but_keeps_line_numbers() {
        let source = "fn a() {} // rusqlite 在行注释里\n/* 块注释 rusqlite\n   /* 嵌套 */ 还在注释里 */\nfn b() {}\n/// 文档注释 rusqlite\nfn c() {}\n";
        let scanned = scan_rust(source);
        assert!(
            !scanned.skeleton.contains("rusqlite"),
            "{}",
            scanned.skeleton
        );
        assert_eq!(
            scanned.skeleton.matches('\n').count(),
            source.matches('\n').count()
        );
        assert!(scanned.skeleton.contains("fn b()"));
        assert_eq!(
            line_at(&scanned.skeleton, scanned.skeleton.find("fn c").unwrap()),
            6
        );
    }

    #[test]
    fn arc_005_scan_extracts_literals_and_blanks_them_in_the_skeleton() {
        let source = concat!(
            "let a = \"SELECT * FROM aud_event\";\n",
            "let b = r#\"含 \"引号\" 与 rusqlite\"#;\n",
            "let c = \"a\\\"b\\n行\";\n",
            "let d = b\"bytes\";\n",
            "let url = \"http://example.invalid\"; // 行尾注释\n",
            "let e = \"续行\\\n      接着\";\n",
        );
        let scanned = scan_rust(source);
        let texts: Vec<&str> = scanned.literals.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "SELECT * FROM aud_event",
                "含 \"引号\" 与 rusqlite",
                "a\"b\n行",
                "bytes",
                "http://example.invalid",
                "续行接着",
            ]
        );
        assert_eq!(
            scanned.literals.iter().map(|l| l.line).collect::<Vec<_>>(),
            [1, 2, 3, 4, 5, 6]
        );
        assert!(!scanned.skeleton.contains("aud_event"));
        assert!(!scanned.skeleton.contains("rusqlite"));
        assert!(scanned.skeleton.contains("let url"));
        assert!(!scanned.skeleton.contains("行尾注释"));
    }

    #[test]
    fn arc_005_scan_tells_chars_lifetimes_and_raw_identifiers_apart() {
        let source = "fn f<'a>(x: &'a str) -> char { let q = '\"'; let n = '\\n'; let e = '\\''; r#type(x); 'x' }\n// 这行注释不能被字符字面量吞掉\nfn g() {}\n";
        let scanned = scan_rust(source);
        assert!(scanned.literals.is_empty(), "{:?}", scanned.literals);
        assert!(scanned.skeleton.contains("<'a>"));
        assert!(scanned.skeleton.contains("&'a str"));
        assert!(scanned.skeleton.contains("fn g()"));
        assert!(scanned.skeleton.contains("r#type"));
        assert!(!scanned.skeleton.contains("注释"));
    }

    #[test]
    fn arc_005_clean_sql_drops_comments_and_string_contents() {
        let sql = "-- 注释里的 aud_event\nSELECT 'prj_registry', \"quoted_ident\" /* 块 */ FROM t WHERE x = 'it''s';\n";
        let cleaned = clean_sql(sql);
        assert!(!cleaned.contains("aud_event"), "{cleaned}");
        assert!(!cleaned.contains("prj_registry"), "{cleaned}");
        assert!(!cleaned.contains("块"), "{cleaned}");
        assert!(cleaned.contains("\"quoted_ident\""), "{cleaned}");
        assert!(cleaned.contains("FROM t WHERE x = '"), "{cleaned}");
        assert_eq!(cleaned.matches('\n').count(), sql.matches('\n').count());
    }

    #[test]
    fn arc_005_clean_sql_keeps_single_quoted_object_names() {
        // SQLite 接受把单引号当标识符：紧跟在 FROM、JOIN、INTO、UPDATE、TABLE 等之后的内容要保留
        for sql in [
            "SELECT * FROM 'aud_event'",
            "select * from\n  'aud_event' where 1",
            "SELECT 1 FROM t JOIN 'aud_event' ON 1",
            "INSERT INTO 'aud_event' (a) VALUES (1)",
            "UPDATE 'aud_event' SET a = 1",
            "CREATE TABLE IF NOT EXISTS 'plain name' (a TEXT)",
            "CREATE INDEX 'idx' ON 'aud_event' (a)",
            "ALTER TABLE t RENAME TO 'aud_x'",
        ] {
            let cleaned = clean_sql(sql);
            assert_eq!(cleaned, sql, "单引号对象名应原样保留");
        }
        // 取值位置的单引号照旧抹掉，哪怕前一个词只是以关键字结尾
        let cleaned = clean_sql(
            "SELECT 'aud_event', a FROM t WHERE x = 'prj_a' AND y IN ('job_b') AND from_to 'sys_c'",
        );
        assert!(!cleaned.contains("aud_event"), "{cleaned}");
        assert!(!cleaned.contains("prj_a"), "{cleaned}");
        assert!(!cleaned.contains("job_b"), "{cleaned}");
        assert!(!cleaned.contains("sys_c"), "{cleaned}");
        // 保留的单引号里也要处理 `''`，且字符数、换行数不变
        let sql = "FROM 'a''b' WHERE x = 'c'\n";
        let cleaned = clean_sql(sql);
        assert!(cleaned.contains("'a''b'"), "{cleaned}");
        assert_eq!(cleaned.chars().count(), sql.chars().count());
    }

    #[test]
    fn arc_005_literal_lines_count_source_lines_not_decoded_newlines() {
        let source = concat!(
            "let a = \"a\\nb\\nc\";\n",
            "let b = \"d\n",
            "e\\\n",
            "   f g\";\n",
            "let c = r#\"h\n",
            "i\"#;\n",
        );
        let scanned = scan_rust(source);
        let [a, b, c] = scanned.literals.as_slice() else {
            panic!("应有三个字面量：{:?}", scanned.literals);
        };
        // `\n` 转义在源码里没有换行：整个字面量都在第 1 行
        assert_eq!(a.text, "a\nb\nc");
        let line =
            |literal: &super::Literal, at: usize| source_line_at(literal.line, &literal.breaks, at);
        assert_eq!((a.line, line(a, 0), line(a, 4)), (1, 1, 1));
        // 真换行与行尾反斜杠续行
        assert_eq!(b.text, "d\nef g");
        assert_eq!([0, 1, 2, 3, 5].map(|at| line(b, at)), [2, 2, 3, 4, 4]);
        // 原始字符串里的换行
        assert_eq!(c.text, "h\ni");
        assert_eq!([0, 1, 2].map(|at| line(c, at)), [5, 5, 6]);
    }
}
