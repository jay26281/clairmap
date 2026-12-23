//! SQL 里“注释掉的登录语句”的判断。只看口令所在的那一行。
//!
//! 漏掉真口令比多报一条注释里的示例严重得多，拿不准的一律照报。算注释的只有整行：`--`、`#` 开头、
//! 行里没有 `*/` 的行；整段 `/* … */` 就在这一行、前面只有空白、后面只有空白或分号、中间没有另一个
//! `/*` 的行（`/*!`、`/*+`、`/*M!`、`/*/` 开头的除外）。多行的块注释不认：行首的 `/*` 是不是注释的
//! 开头要看前面整篇，它可能只是字符串、带引号的名字里的字符，认错了就把要执行的语句丢掉了。
//! 两种整行注释都还要过 [`first_quoted`] 一关：`--`、`/*` 也可能只是多行引号里的字符。
//!
//! 四条 SQL 账号语句规则只认行首开头的语句，注释行本来就匹配不上；这里管的是通用规则认出的口令。
//!
//! 压缩成一行的脚本，一行里可以有上万个口令。每一行的结果记在 [`Comments`] 里，只扫一遍；每个口令
//! 各扫一遍会随行长成平方增长，抽取超时后整份文档什么也留不下。

use std::collections::BTreeMap;
use std::ops::Range;

use clairmap_contracts::ir::BlockKind;

pub(super) fn is_sql_code(kind: &BlockKind) -> bool {
    matches!(kind, BlockKind::Code { language: Some(language) } if language == "sql")
}

/// 一个块里查过的行。传给各方法的 `text` 一直是同一个块的文本。
#[derive(Default)]
pub(super) struct Comments {
    /// 按行首排。
    lines: BTreeMap<usize, Line>,
    /// 累计扫过的字节数。
    #[cfg(test)]
    pub(super) scanned: usize,
}

#[derive(Clone, Copy)]
struct Line {
    end: usize,
    /// 整行是注释时才有。
    comment: Option<Comment>,
}

#[derive(Clone, Copy)]
struct Comment {
    /// 开头的 `--`、`#`、`/*` 后面的位置。
    origin: usize,
    /// 行尾，或收尾的 `*/`。
    close: usize,
    /// [`first_quoted`] 在 `origin..close` 上的结果。
    quoted_from: Option<usize>,
}

impl Comments {
    /// 值 `span` 整个在一行注释里时，返回那一行的行首。
    pub(super) fn commented_line(&mut self, text: &str, span: Range<usize>) -> Option<usize> {
        let (start, line) = self.line(text, span.start);
        let comment = line.comment?;
        if span.start < comment.origin || span.end > comment.close {
            return None;
        }
        let whole = text.get(comment.origin..comment.close)?;
        let end = span.start - comment.origin;
        // 记下的结果是整段扫出来的；切在一个字中间时，前半截可能成了关键字。
        let quoted = comment.quoted_from.is_some_and(|from| from <= end)
            || cut_keyword(whole, end) && first_quoted(&whole[..end]).is_some();
        (!quoted).then_some(start)
    }

    /// `at` 所在的行与行首；单独的 `\r` 也换行，整行注释不能盖到它后面去。
    fn line(&mut self, text: &str, at: usize) -> (usize, Line) {
        if let Some((&start, &line)) = self.lines.range(..=at).next_back()
            && at <= line.end
        {
            return (start, line);
        }
        let at = at.min(text.len());
        let bytes = text.as_bytes();
        let start = bytes[..at]
            .iter()
            .rposition(|&byte| matches!(byte, b'\n' | b'\r'))
            .map_or(0, |found| found + 1);
        let end = bytes[at..]
            .iter()
            .position(|&byte| matches!(byte, b'\n' | b'\r'))
            .map_or(bytes.len(), |found| at + found);
        self.count(end - start);
        let comment = whole_line_comment(&text[start..end]).map(|inside| {
            let (origin, close) = (start + inside.start, start + inside.end);
            self.count(close - origin);
            Comment {
                origin,
                close,
                quoted_from: first_quoted(&text[origin..close]),
            }
        });
        let line = Line { end, comment };
        self.lines.insert(start, line);
        (start, line)
    }

    #[cfg_attr(not(test), allow(clippy::unused_self))]
    pub(super) fn count(&mut self, _bytes: usize) {
        #[cfg(test)]
        {
            self.scanned += _bytes;
        }
    }
}

/// 整行都是注释时，返回注释开头之后到收尾之前的区间（相对行首）。
fn whole_line_comment(line: &str) -> Option<Range<usize>> {
    let trimmed = line.trim_ascii_start();
    let indent = line.len() - trimmed.len();
    if let Some(body) = trimmed.strip_prefix("/*") {
        // `/*!`、`/*M!` 数据库会执行，`/*+` 是提示；`/*/` 在别的注释里是收尾。
        if body.starts_with(['!', '+', '/']) || body.starts_with("M!") {
            return None;
        }
        let close = body.find("*/")?;
        // 中间还有 `/*`（含与收尾共用星号的 `/*/`）：开头那个可能只是路径或字符串里的字符。
        let alone =
            !body[..=close].contains("/*") && matches!(body[close + 2..].trim_ascii(), "" | ";");
        return alone.then(|| indent + 2..indent + 2 + close);
    }
    let marker = if trimmed.starts_with("--") {
        2
    } else if trimmed.starts_with('#') {
        1
    } else {
        return None;
    };
    // 行里有 `*/`：前面有没收尾的 `/*` 的话，注释到 `*/` 就结束了，后面的语句会执行。
    (!line.contains("*/")).then(|| indent + marker..line.len())
}

const KEYWORDS: [&[u8]; 4] = [b"CREATE", b"ALTER", b"SET", b"GRANT"];

/// 假如注释开头其实是引号里的字符：引号在 `text` 中间收掉，之后又出现建账号、改口令一类语句的
/// 关键字，后面的口令就可能是会执行的。返回最早这样的关键字的终点。
/// 各家数据库对反斜杠与注释的规定不同，几种读法里有一种成立就算。
fn first_quoted(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    [false, true]
        .into_iter()
        .flat_map(|backslash| {
            (*b"'\"`")
                .into_iter()
                .filter_map(move |quote| quoted_end(bytes, 0, quote, backslash))
                .chain(dollar_end(bytes))
                .flat_map(move |from| {
                    [false, true].into_iter().filter_map(move |comments| {
                        statement_in_code(bytes, from, backslash, comments)
                    })
                })
        })
        .min()
}

/// `text[..end]` 的末尾像一个关键字，而整段文本里这个字还没完。
fn cut_keyword(text: &str, end: usize) -> bool {
    let bytes = text.as_bytes();
    bytes.get(end).is_some_and(|&byte| is_word(byte))
        && KEYWORDS.iter().any(|keyword| {
            end.checked_sub(keyword.len())
                .is_some_and(|at| bytes[at..end].eq_ignore_ascii_case(keyword))
        })
}

/// 从 `from` 起找收掉引号的那个字符，返回它后面的位置。
fn quoted_end(bytes: &[u8], mut from: usize, quote: u8, backslash: bool) -> Option<usize> {
    while let Some(&byte) = bytes.get(from) {
        if byte == quote {
            return Some(from + 1);
        }
        from += if backslash && byte == b'\\' { 2 } else { 1 };
    }
    None
}

/// PostgreSQL 的美元引号：第一个 `$标签$` 后面的位置。
fn dollar_end(bytes: &[u8]) -> Option<usize> {
    let mut from = 0;
    while let Some(found) = bytes.get(from..)?.iter().position(|&byte| byte == b'$') {
        let tag = from + found + 1;
        let end = tag + bytes[tag..].iter().take_while(|&&b| is_word(b)).count();
        if bytes.get(end) == Some(&b'$') {
            return Some(end + 1);
        }
        from = tag;
    }
    None
}

/// `at` 处在开头、空白或分号后面。口令里常有 `#`，紧贴着字的不当注释，否则会把后面的引号读错位。
fn starts_word(bytes: &[u8], at: usize) -> bool {
    at.checked_sub(1)
        .is_none_or(|before| bytes[before].is_ascii_whitespace() || bytes[before] == b';')
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// 从 `from` 起按代码读同一行（`comments` 为真时跳过注释），返回引号外第一个语句关键字的终点。
fn statement_in_code(
    bytes: &[u8],
    mut from: usize,
    backslash: bool,
    comments: bool,
) -> Option<usize> {
    while let Some(&byte) = bytes.get(from) {
        let rest = &bytes[from..];
        if matches!(byte, b'\'' | b'"' | b'`') {
            from = quoted_end(bytes, from + 1, byte, backslash)?;
        } else if comments && (rest.starts_with(b"--") || byte == b'#' && starts_word(bytes, from))
        {
            return None;
        } else if comments && rest.starts_with(b"/*") && !rest.starts_with(b"/*!") {
            from += rest[2..].windows(2).position(|pair| pair == b"*/")? + 4;
        } else if is_word(byte) {
            let word = &rest[..rest.iter().take_while(|&&b| is_word(b)).count()];
            from += word.len();
            if KEYWORDS
                .iter()
                .any(|keyword| word.eq_ignore_ascii_case(keyword))
            {
                return Some(from);
            }
        } else {
            from += 1;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 抽取时会不会因为注释丢掉标记 `PW`。
    fn dropped(block: &str) -> bool {
        let start = block.find("PW").expect("样例里有标记");
        Comments::default()
            .commented_line(block, start..start + 2)
            .is_some()
    }

    #[test]
    fn ext_008_sql_certain_comments_are_dropped() {
        for text in [
            "/* PW */",
            "  \t/* PW */  ",
            "/* PW */;\nSELECT 1;",
            "SELECT 1;\r\n/** 说明 PW **/\r\nSELECT 2;",
            "SELECT 1;\r/* PW */\rSELECT 2;",
            "-- CREATE LOGIN a WITH PASSWORD = 'PW';",
            "  # CREATE LOGIN a WITH PASSWORD = 'PW';",
            "#PW",
            "/*\n-- PW\n*/",
        ] {
            assert!(dropped(text), "{text:?}");
        }
    }

    #[test]
    fn ext_008_sql_uncertain_comment_keeps_the_password() {
        for text in [
            // 多行的块注释。
            "/*\nPW\n*/",
            "/*\r\nPW\r\n*/\r\n",
            "/*\rPW\r*/\r",
            "SELECT 1;\n/** 说明\n * PW\n **/\nSELECT 2;",
            "/* PW\n*/",
            "/*\nPW */",
            "--------\n/*\nPW\n*/",
            // 优化提示。
            "/*+ PW */",
            // 收尾后面同一行还有语句，或中间还有 `/*`、`*/`。
            "/* a */ /* PW */",
            "/* PW */ SELECT 1;",
            "/* a /* PW */",
            "/* x */ PW */",
            // 没有收尾。
            "/*\nPW",
            // 行中间起头。
            "SELECT 1; /*\nPW\n*/",
            "SELECT 1; -- PW",
            "HOST rm -f /u01/dump/*\nPW\n/* end */",
            "PROMPT /* step 1\nPW\n*/",
            ":!!del /data/bk/*\nPW\n*/",
            // 引号里的定界符。
            "SELECT '/data/*';\nPW\n/* end */",
            "SELECT N'D:\\Backup\\';\nSELECT '/data/*';\nPW\n/* end */",
            // 行首的 `/*` 是折行的路径：后面的 `*/` 属于另一段注释，或者根本没有开头。
            "HOST rm -f -\n/*.tmp\nPW\n/* end */",
            "HOST rm -f -\n/*.tmp\nPW\n--*/",
            "HOST rm -f -\r\n/*.tmp\r\nPW\r\n--*/",
            "! rm -f \\\n/*.tmp\nPW\n*/",
            // 行首的 `/*` 是多行引号里的一行：引号在口令之前收掉了。
            "INSERT INTO t VALUES ('a\n/* b');\nCREATE USER u PW\n--*/",
            "SELECT 'a\n/* b';\nCREATE USER u PW\n*/",
            "SELECT 'a\n/* b\n';\n-- don't\nCREATE USER u PW\n*/",
            "SELECT \"a\n/* b\";\nALTER USER u PW\n*/",
            "SELECT `a\n/* b`;\nSET PASSWORD PW\n*/",
            "SELECT $q$a\n/* b$q$;\nGRANT x PW\n*/",
            "SELECT 'a\n/* \\'';\nCREATE USER u PW\n*/",
            "x = 'a\n-- '; CREATE LOGIN u PW",
            "SELECT 'a\n/* b';\nSELECT 1; # it's\nCREATE USER u PW\n*/",
            "SELECT 'a\n/* b';\nSELECT 1; -- it's\nCREATE USER u PW\n*/",
            // `/*/` 收掉上一段注释，不是新开头。
            "/*\nx\n/*/\nPW\n--*/",
            "/*/\nPW\n/*/*/",
            "/*/ PW */",
            // 整行注释里有 `*/`：注释在那里关掉，后面会执行。
            "/*\n-- */ PW",
            "/*\n# */ PW",
            "-- PW */",
            // 收尾后面同一行还有内容。
            "/*\nPW\n*/ SELECT 1;",
            "HOST rm -f -\n/*.tmp\nPW\nSELECT '*/5 * * * *';",
            // MySQL、MariaDB 会执行。
            "/*!50706\nPW\n*/",
            "/*M!100100\nPW\n*/",
            "/*! PW */",
            // 注释先关掉了。
            "/* 提示 */ PW",
            "/*+ hint */\nPW",
            "/*\n header\n*/\nPW",
        ] {
            assert!(!dropped(text), "{text:?}");
        }
        // 值跨过收尾。
        assert!(
            Comments::default()
                .commented_line("/* PW*/", 3..7)
                .is_none()
        );
    }

    /// 按行记下来的结果要和每个口令单独扫一遍相同：随机拼一行注释，逐个位置比。
    #[test]
    fn ext_008_sql_cached_quote_check_matches_a_fresh_scan() {
        const PIECES: [&str; 20] = [
            "'", "\"", "`", "$$", "$q$", "\\", "--", "#", "/*!", " ", ";", "CREATE", "Alter",
            "SET", "GRANT", "x", "_", "1", "口", "-",
        ];
        let mut state = 0x2545_F491_4F6C_DD1D_u64;
        let mut pick = |bound: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % bound as u64) as usize
        };
        let (mut quoted, mut commented) = (0, 0);
        for at in 0..20_000 {
            let body: String = (0..1 + pick(24))
                .map(|_| PIECES[pick(PIECES.len())])
                .collect();
            let (open, close) = [("-- ", ""), ("/* ", " */")][at % 2];
            let text = format!("{open}{body}{close}");
            if whole_line_comment(&text).is_none() {
                continue;
            }
            let origin = 2;
            let mut comments = Comments::default();
            for value in (origin..=open.len() + body.len()).filter(|&at| text.is_char_boundary(at))
            {
                let fresh = first_quoted(&text[origin..value]).is_some();
                assert_eq!(
                    comments.commented_line(&text, value..value).is_none(),
                    fresh,
                    "{text:?} {value}"
                );
                quoted += usize::from(fresh);
                commented += usize::from(!fresh);
            }
        }
        assert!(
            quoted > 1000 && commented > 1000,
            "随机文本要能比到两种结果：{quoted} {commented}"
        );
    }

    // 下面是穷举：用整行拼出脚本，和照数据库注释、引号规则写的对照比。

    /// 对照按哪一家的规则读。
    #[derive(Clone, Copy)]
    struct Dialect {
        backslash: bool,
        hash: bool,
        client: bool,
        dollar: bool,
        nested: bool,
        brackets: bool,
        q_quote: bool,
    }

    /// 从头读整篇，`at` 处是不是会执行的代码。行首的 `#` 一律当整行注释。
    /// 单独的 `\r` 也当换行。
    fn runs(doc: &[u8], at: usize, d: Dialect) -> bool {
        let line_end = |from: usize| {
            doc[from..]
                .iter()
                .position(|&b| matches!(b, b'\n' | b'\r'))
                .map_or(doc.len(), |found| from + found)
        };
        let mut i = 0;
        while i < at {
            let rest = &doc[i..];
            let at_line_start = || {
                doc[..i]
                    .iter()
                    .rev()
                    .take_while(|&&b| !matches!(b, b'\n' | b'\r'))
                    .all(|b| b.is_ascii_whitespace())
            };
            if d.client && rest.starts_with(b"HOST ") && at_line_start() {
                let mut end = line_end(i);
                while end < doc.len() && doc[..end].ends_with(b"-") {
                    end = line_end(end + 1);
                }
                i = end;
            } else if rest.starts_with(b"--") || (rest[0] == b'#' && (d.hash || at_line_start())) {
                i = line_end(i);
            } else if rest.starts_with(b"/*!") || rest.starts_with(b"/*M!") {
                // 可执行注释：里面按代码读，收尾的 `*/` 在下面当两个普通字符越过。
                i += 3;
            } else if rest.starts_with(b"/*") {
                let mut depth = 1;
                i += 2;
                while depth > 0 {
                    if i >= doc.len() {
                        return false;
                    }
                    if doc[i..].starts_with(b"*/") {
                        depth -= 1;
                        i += 2;
                    } else if d.nested && doc[i..].starts_with(b"/*") {
                        depth += 1;
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
            } else if d.q_quote
                && (rest.starts_with(b"q'[") || rest.starts_with(b"Q'["))
                && i.checked_sub(1).is_none_or(|before| !is_word(doc[before]))
            {
                let Some(found) = rest[3..].windows(2).position(|pair| pair == b"]'") else {
                    return false;
                };
                i += found + 5;
            } else if d.brackets && rest[0] == b'[' {
                i += 1;
                loop {
                    let Some(&byte) = doc.get(i) else {
                        return false;
                    };
                    i += 1;
                    // `]]` 是名字里的一个 `]`。
                    if byte == b']' {
                        if doc.get(i) != Some(&b']') {
                            break;
                        }
                        i += 1;
                    }
                }
            } else if matches!(rest[0], b'\'' | b'"' | b'`') {
                i += 1;
                loop {
                    let Some(&byte) = doc.get(i) else {
                        return false;
                    };
                    i += if d.backslash && byte == b'\\' { 2 } else { 1 };
                    if byte == rest[0] {
                        break;
                    }
                }
            } else if d.dollar && rest.starts_with(b"$$") {
                let Some(found) = rest[2..].windows(2).position(|pair| pair == b"$$") else {
                    return false;
                };
                i += found + 4;
            } else {
                i += 1;
            }
        }
        i == at
    }

    /// 任一种读法里会执行。
    fn runs_somewhere(doc: &str, at: usize) -> bool {
        // 脚本里没有相关字符的读法开不开结果一样，不重复跑。
        let relevant = u8::from(doc.contains('\\'))
            | u8::from(doc.contains('#')) << 1
            | u8::from(doc.contains("HOST ")) << 2
            | u8::from(doc.contains("$$")) << 3
            | u8::from(doc.matches("/*").nth(1).is_some()) << 4
            | u8::from(doc.contains('[')) << 5
            | u8::from(doc.contains("q'[")) << 6;
        (0..128_u8)
            .filter(|bits| bits & !relevant == 0)
            .any(|bits| {
                runs(
                    doc.as_bytes(),
                    at,
                    Dialect {
                        backslash: bits & 1 != 0,
                        hash: bits & 2 != 0,
                        client: bits & 4 != 0,
                        dollar: bits & 8 != 0,
                        nested: bits & 16 != 0,
                        brackets: bits & 32 != 0,
                        q_quote: bits & 64 != 0,
                    },
                )
            })
    }

    /// 不带口令的行。折行的客户端命令连同下一行算一个，分块不从它中间切。
    const NOISE: [&str; 34] = [
        "/*",
        "*/",
        "/*/",
        "/**/",
        "/* x",
        "x */",
        "/* x */",
        "*/;",
        "--*/",
        "-- */",
        "# */",
        "-- x",
        "-- '",
        "'",
        "';",
        "/* '",
        "/* ';",
        "'*/'",
        "\"",
        "/* \";",
        "`",
        "/* `",
        "$$",
        "/* $$;",
        "/*!50706",
        "/*M!1",
        "/*+ h */",
        "SELECT '/*';",
        "SELECT 1; /*",
        "HOST rm -\n/*.tmp",
        "HOST x */",
        "/* it's",
        "-- /*",
        "SELECT '\\';",
    ];

    /// 另一组不带口令的行：紧贴着字的 `#`、单独的 `\r`、`[…]` 与 `q'[…]'`、从折行命令中间切开。
    const MORE_NOISE: [&str; 25] = [
        "/*it's#'",
        "it'sx*/",
        "p#'",
        "x#*/",
        "a#/*",
        "-- x\r/*",
        "x */\r-- '",
        "'\r/* x",
        "-- a\r*/",
        "a\r/*.tmp",
        "SELECT [a'b];",
        "SELECT [a/*b];",
        "SELECT [a]]'b];",
        "SELECT q'[it's]';",
        "SELECT q'[a/*b]';",
        "SELECT q'[']';",
        "SELECT [a",
        "/* b];",
        "/* b'c];",
        "SELECT q'[a",
        "/* b]';",
        "/* it's]';",
        "it's",
        "HOST rm -",
        "/*.tmp",
    ];

    fn all_noise() -> Vec<&'static str> {
        NOISE.iter().chain(&MORE_NOISE).copied().collect()
    }

    /// 带口令的行。
    const STATEMENTS: [&str; 17] = [
        "CREATE USER u IDENTIFIED BY 'PW';",
        "CREATE USER u IDENTIFIED BY \"PW\";",
        "x */ CREATE USER u IDENTIFIED BY 'PW';",
        "-- */ CREATE USER u IDENTIFIED BY 'PW';",
        "/* CREATE USER u IDENTIFIED BY 'PW';",
        "CREATE USER u IDENTIFIED BY 'PW'; */",
        "/* CREATE USER u IDENTIFIED BY 'PW'; */",
        "'; CREATE USER u IDENTIFIED BY 'PW';",
        "'\\''; CREATE USER u IDENTIFIED BY 'PW';",
        "-- CREATE USER u IDENTIFIED BY 'PW';",
        "-- '; CREATE USER u IDENTIFIED BY 'PW';",
        "/*/ CREATE USER u IDENTIFIED BY 'PW';",
        "*/ CREATE USER u IDENTIFIED BY 'PW';",
        "/*! CREATE USER u IDENTIFIED BY 'PW'; */",
        "/* '; CREATE USER u IDENTIFIED BY 'PW';",
        "# CREATE USER u IDENTIFIED BY 'PW';",
        "CREATE USER u IDENTIFIED BY 'PW'; -- */",
    ];

    /// 一篇脚本的每一种分块（含口令行的连续几行）都查一遍：丢掉的口令，对照里不能会执行。
    /// 返回查过的分块数与丢掉的分块数。
    fn check_document(lines: &[&str], secret: usize) -> (u64, u64) {
        let doc = lines.join("\n");
        let before: usize = lines[..secret].iter().map(|line| line.len() + 1).sum();
        let create = before + lines[secret].find("CREATE").expect("语句行");
        let mut executed = None;
        let (mut blocks, mut drops) = (0, 0);
        for from in 0..=secret {
            for to in secret..lines.len() {
                blocks += 1;
                if dropped(&lines[from..=to].join("\n")) {
                    drops += 1;
                    let runs = *executed.get_or_insert_with(|| runs_somewhere(&doc, create));
                    assert!(
                        !runs,
                        "会执行的语句被丢掉：{doc:?}，分块是第 {from} 到 {to} 行"
                    );
                }
            }
        }
        (blocks, drops)
    }

    /// 最容易和注释、引号搅在一起的行，缺省穷举用它拼两行以上的组合。
    const CORE: [&str; 16] = [
        "/*",
        "*/",
        "/*/",
        "/* x",
        "x */",
        "--*/",
        "-- */",
        "-- '",
        "'",
        "/* ';",
        "\"",
        "/* \";",
        "/*!50706",
        "SELECT '/*';",
        "SELECT 1; /*",
        "HOST rm -\n/*.tmp",
    ];

    /// 长度不超过 `max` 的全部行序列。
    fn sequences(alphabet: &[&'static str], max: usize) -> Vec<Vec<&'static str>> {
        let mut all = vec![Vec::new()];
        let mut from = 0;
        for _ in 0..max {
            let to = all.len();
            for at in from..to {
                for &line in alphabet {
                    let mut next = all[at].clone();
                    next.push(line);
                    all.push(next);
                }
            }
            from = to;
        }
        all
    }

    /// 累计查过的脚本、分块与丢掉的分块。
    #[derive(Default)]
    struct Tally {
        docs: u64,
        blocks: u64,
        drops: u64,
    }

    impl Tally {
        fn document(&mut self, lines: &[&str], secret: usize) {
            let (blocks, drops) = check_document(lines, secret);
            self.docs += 1;
            self.blocks += blocks;
            self.drops += drops;
        }

        /// 语句前后各接全部行序列。
        fn exhaustive(&mut self, alphabet: &[&'static str], prefix: usize, suffix: usize) {
            let (prefixes, suffixes) = (sequences(alphabet, prefix), sequences(alphabet, suffix));
            for before in &prefixes {
                for statement in STATEMENTS {
                    for after in &suffixes {
                        let mut lines = before.clone();
                        lines.push(statement);
                        lines.extend(after);
                        self.document(&lines, before.len());
                    }
                }
            }
        }

        /// 固定种子的随机长脚本。
        fn random(&mut self, count: u64) {
            let mut state = 0x9E37_79B9_7F4A_7C15_u64;
            let mut pick = |bound: usize| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state % bound as u64) as usize
            };
            let noise = all_noise();
            for _ in 0..count {
                let length = 3 + pick(10);
                let mut lines: Vec<&str> = (0..length).map(|_| noise[pick(noise.len())]).collect();
                let secret = pick(length);
                lines[secret] = STATEMENTS[pick(STATEMENTS.len())];
                self.document(&lines, secret);
            }
        }
    }

    /// 行首的 `/*` 其实不是注释开头、后面又有行末的 `*/`。当多行块注释认的话，这几种会丢。
    #[test]
    fn ext_008_sql_false_multi_line_comments_keep_the_password() {
        for text in [
            // MySQL：`#` 紧贴着字也是注释，那一行的引号不算数。
            "'\n/*it's#'\nCREATE USER u IDENTIFIED BY \"PW\";it'sx*/",
            // SQL Server 的跨行方括号名字、Oracle 的跨行 `q'[…]'`。
            "SELECT [a\n/* b];\nCREATE USER u IDENTIFIED BY 'PW';\n*/",
            "SELECT q'[a\n/* it's]';\nCREATE USER u IDENTIFIED BY 'PW';\n*/",
            // 多行字符串里的行首 `/*`，之后的单行 `q'[…]'`、`[…]` 带一个撇号。
            "SELECT 'x\n/* y';\nSELECT q'[it's]';\nCREATE USER u IDENTIFIED BY 'PW';\n*/",
            "SELECT 'x\n/* y';\nSELECT [it's];\nCREATE USER u IDENTIFIED BY 'PW';\n*/",
            // 分块正好从 `HOST rm -` 与下一行之间切开。
            "/*.tmp\nCREATE USER u IDENTIFIED BY 'PW';\n*/",
        ] {
            assert!(!dropped(text), "{text:?}");
        }
    }

    // 分成三条并行跑。
    #[test]
    fn ext_008_sql_comments_never_drop_a_statement_around_one_line() {
        let mut tally = Tally::default();
        tally.exhaustive(&all_noise(), 1, 1);
        assert!(tally.drops > 100, "对照要能比到丢掉的情况：{}", tally.drops);
    }

    #[test]
    fn ext_008_sql_comments_never_drop_a_statement_after_two_lines() {
        let mut tally = Tally::default();
        tally.exhaustive(&CORE, 2, 1);
        assert!(
            tally.drops > 1000,
            "对照要能比到丢掉的情况：{}",
            tally.drops
        );
    }

    #[test]
    fn ext_008_sql_comments_never_drop_a_statement_in_random_scripts() {
        let mut tally = Tally::default();
        tally.random(10_000);
        assert!(tally.drops > 100, "对照要能比到丢掉的情况：{}", tally.drops);
    }

    /// 更大的一次性穷举，改判断时手工跑：
    /// `cargo test --release -p clairmap-rules --lib sql_comment -- --ignored --nocapture`。
    #[test]
    #[ignore = "要跑几分钟"]
    fn ext_008_sql_comments_never_drop_a_statement_that_runs_at_length() {
        let mut tally = Tally::default();
        tally.exhaustive(&NOISE, 3, 1);
        tally.exhaustive(&NOISE, 2, 2);
        tally.random(10_000_000);
        println!(
            "脚本 {}，分块 {}，丢掉 {}",
            tally.docs, tally.blocks, tally.drops
        );
    }
}
