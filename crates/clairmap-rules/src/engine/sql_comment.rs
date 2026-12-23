//! SQL 里“确定注释掉了”的判断。只看当前块，不记状态。
//!
//! 漏掉真口令比多报一条注释里的示例严重得多，拿不准的一律照报。块注释只认这一种：
//! `/*` 是所在行第一个非空白字符（`/*!`、`/*M!`、`/*/` 除外，上一行也没有用 `-`、`\` 折行），
//! 同一块里有收尾的 `*/`、收尾在行末，中间没有另一个 `/*`。整行注释是 `--`、`#` 开头、行里没有 `*/`
//! 的行。两种都还要过 [`first_quoted`] 一关：`/*`、`--` 也可能只是多行引号里的字符。
//!
//! 压缩成一行的脚本，一行里可以有上万个口令。同一行、同一段注释的结果记在 [`Comments`] 里，
//! 只扫一遍；每个口令各扫一遍会随行长成平方增长，抽取超时后整份文档什么也留不下。

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use clairmap_contracts::ir::BlockKind;

pub(super) fn is_sql_code(kind: &BlockKind) -> bool {
    matches!(kind, BlockKind::Code { language: Some(language) } if language == "sql")
}

/// 一个块里的注释判断。传给各方法的 `text` 一直是同一个块的文本。
#[derive(Default)]
pub(super) struct Comments {
    blocks: Option<Vec<Range<usize>>>,
    /// 查过的行，按行首排。
    lines: BTreeMap<usize, Line>,
    /// `(注释开头之后, 扫到哪里)` -> [`first_quoted`] 在这段文本上的结果。
    quoted: HashMap<(usize, usize), Option<usize>>,
    /// 累计扫过的字节数。
    #[cfg(test)]
    pub(super) scanned: usize,
}

#[derive(Clone, Copy)]
struct Line {
    end: usize,
    /// 整行注释时是 `--`、`#` 后面的位置。
    marker: Option<usize>,
}

impl Comments {
    /// `span` 整个落在一段确定的块注释里时，返回那段注释。
    pub(super) fn block_comment(&mut self, text: &str, span: Range<usize>) -> Option<Range<usize>> {
        if self.blocks.is_none() {
            self.count(text.len());
            self.blocks = Some(closed_block_comments(text));
        }
        let comments = self.blocks.as_deref()?;
        let after = comments.partition_point(|comment| comment.start < span.start);
        let comment = comments[..after].last()?.clone();
        (span.start >= comment.start + 2
            && span.end + 2 <= comment.end
            && !self.quoted(text, comment.start + 2, comment.end, span.start))
        .then_some(comment)
    }

    /// 口令是不是在整行注释里；`value` 是口令的起点。
    /// 行里有 `*/` 时不算：前面有没收尾的 `/*` 的话，注释到 `*/` 就结束了，后面的语句会执行。
    pub(super) fn line_comment(&mut self, text: &str, value: usize) -> bool {
        let (_, line) = self.line(text, value);
        line.marker
            .is_some_and(|marker| marker <= value && !self.quoted(text, marker, line.end, value))
    }

    /// `at` 所在行的行首；单独的 `\r` 也换行，整行注释不能盖到它后面去。
    pub(super) fn line_start(&mut self, text: &str, at: usize) -> usize {
        self.line(text, at).0
    }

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
        let content = &text[start..end];
        let trimmed = content.trim_ascii_start();
        let opener = if trimmed.starts_with("--") {
            Some(2)
        } else {
            trimmed.starts_with('#').then_some(1)
        };
        let marker = opener
            .filter(|_| !content.contains("*/"))
            .map(|length| end - trimmed.len() + length);
        let line = Line { end, marker };
        self.lines.insert(start, line);
        (start, line)
    }

    /// `text[origin..value]` 是注释开头到口令之间的文本：按 [`first_quoted`]，口令是不是可能会执行。
    /// `limit` 是这一行、这段注释的终点；从 `origin` 到它只扫一遍。
    fn quoted(&mut self, text: &str, origin: usize, limit: usize, value: usize) -> bool {
        let Some(whole) = text.get(origin..limit) else {
            return false;
        };
        let from = match self.quoted.get(&(origin, limit)) {
            Some(&from) => from,
            None => {
                self.count(whole.len());
                let from = first_quoted(whole);
                self.quoted.insert((origin, limit), from);
                from
            }
        };
        let end = value - origin;
        // 切在一个字中间时，前半截可能成了关键字，整段扫出来的结果不管这种情况。
        from.is_some_and(|from| from <= end)
            || cut_keyword(whole, end) && first_quoted(&whole[..end]).is_some()
    }

    #[cfg_attr(not(test), allow(clippy::unused_self))]
    pub(super) fn count(&mut self, _bytes: usize) {
        #[cfg(test)]
        {
            self.scanned += _bytes;
        }
    }
}

/// 当前块里形态上是注释的区间，从 `/*` 起到 `*/` 止，按起点排列、互不重叠。对文本长度是线性的。
/// 落在区间里的值是不是真的注释掉了，由 [`Comments::block_comment`] 判。
fn closed_block_comments(text: &str) -> Vec<Range<usize>> {
    let mut comments: Vec<Range<usize>> = Vec::new();
    // 下一个 `*/` 与下一个 `/*` 的位置，只向后移动。
    let mut close = 0;
    let mut open = 0;
    let mut line_start = 0;
    let mut continued = false;
    for line in text.split_inclusive(['\n', '\r']) {
        let first = line_start + (line.len() - line.trim_ascii_start().len());
        line_start += line.len();
        // `\r\n` 的第二段是空行，不打断折行。
        let after_continuation = continued;
        if line != "\n" {
            continued = continues_next_line(line);
        }
        if comments.last().is_some_and(|comment| first < comment.end) {
            continue;
        }
        let Some(body) = text.get(first..).and_then(|rest| rest.strip_prefix("/*")) else {
            continue;
        };
        // `/*/` 在注释里是收掉上一段的 `*/`；折行的下一行是上一行命令的一部分。
        if body.starts_with(['!', '/']) || body.starts_with("M!") || after_continuation {
            continue;
        }
        let from = first + 2;
        if close < from {
            let Some(found) = text[from..].find("*/") else {
                break;
            };
            close = from + found;
        }
        if open < from {
            open = text[from..]
                .find("/*")
                .map_or(text.len(), |found| from + found);
        }
        // 中间还有 `/*`（含 `/*/` 这种与收尾共用星号的）：这个开头可能只是路径或字符串里的字符。
        if open <= close {
            continue;
        }
        let end = close + 2;
        let tail = text[end..].split(['\n', '\r']).next().unwrap_or_default();
        if matches!(tail.trim_ascii(), "" | ";") {
            comments.push(first..end);
        }
    }
    comments
}

/// 客户端命令（`HOST`、`!`）可以用行末的 `-`、`\` 接到下一行。注释行末尾的横线不算。
fn continues_next_line(line: &str) -> bool {
    let line = line.trim_ascii();
    line.ends_with(['-', '\\']) && !line.starts_with("--") && !line.starts_with('#')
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

/// 从 `from` 起按代码读（`comments` 为真时跳过注释），返回引号外第一个语句关键字的终点。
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
            from += rest
                .iter()
                .position(|&b| matches!(b, b'\n' | b'\r'))
                .unwrap_or(rest.len());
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
    use super::super::util::floor_char_boundary;
    use super::*;

    /// 抽取时会不会因为注释丢掉标记 `PW`：块注释与整行注释任一条成立。
    fn dropped(block: &str) -> bool {
        let start = block.find("PW").expect("样例里有标记");
        let mut comments = Comments::default();
        comments.block_comment(block, start..start + 2).is_some()
            || comments.line_comment(block, start)
    }

    #[test]
    fn ext_008_sql_certain_comments_are_dropped() {
        for text in [
            "/* PW */",
            "  \t/* PW */  ",
            "/* PW */;\nSELECT 1;",
            "/*\nPW\n*/",
            "/*\r\nPW\r\n*/\r\n",
            "/*\rPW\r*/\r",
            "SELECT 1;\n/** 说明\n * PW\n **/\nSELECT 2;",
            "/* a */\n/*\nPW\n*/",
            "/*+ PW */",
            "--------\n/*\nPW\n*/",
            "/*\nCREATE USER 'a'@'%' IDENTIFIED BY 'x';\nCREATE USER 'b' IDENTIFIED BY 'PW';\n*/",
            "/*\n-- 只读账号\nCREATE USER a IDENTIFIED BY \"x\";\nCREATE USER b IDENTIFIED BY \"PW\";\n*/",
            "/*\nCREATE USER 'a' IDENTIFIED BY 'p#1';\nCREATE USER 'b' IDENTIFIED BY 'PW#2';\n*/",
            "-- CREATE LOGIN a WITH PASSWORD = 'PW';",
            "  # CREATE LOGIN a WITH PASSWORD = 'PW';",
            "#PW",
        ] {
            assert!(dropped(text), "{text:?}");
        }
    }

    #[test]
    fn ext_008_sql_uncertain_comment_keeps_the_password() {
        for text in [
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
        let text = "/*\nPW*/";
        assert!(Comments::default().block_comment(text, 3..7).is_none());
    }

    /// 记下来的结果要和每次从头扫一遍相同：随机拼一段文本，任取切点比两种算法。
    #[test]
    fn ext_008_sql_cached_quote_check_matches_a_fresh_scan() {
        const PIECES: [&str; 24] = [
            "'", "\"", "`", "$$", "$q$", "\\", "--", "#", "/*", "*/", "/*!", "\n", "\r", " ", ";",
            "CREATE", "Alter", "SET", "GRANT", "x", "_", "1", "口", "-",
        ];
        let mut state = 0x2545_F491_4F6C_DD1D_u64;
        let mut pick = |bound: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % bound as u64) as usize
        };
        let mut quoted = 0;
        for _ in 0..20_000 {
            let text: String = (0..1 + pick(24))
                .map(|_| PIECES[pick(PIECES.len())])
                .collect();
            let origin = floor_char_boundary(&text, pick(text.len()));
            let mut comments = Comments::default();
            for value in (origin..=text.len()).filter(|&at| text.is_char_boundary(at)) {
                let fresh = first_quoted(&text[origin..value]).is_some();
                assert_eq!(
                    comments.quoted(&text, origin, text.len(), value),
                    fresh,
                    "{text:?} {origin}..{value}"
                );
                quoted += usize::from(fresh);
            }
        }
        assert!(quoted > 1000, "随机文本要能比到两种结果：{quoted}");
    }

    #[test]
    fn ext_008_sql_comment_scan_is_linear_on_many_openers() {
        let text = "/*\n".repeat(200_000);
        assert!(closed_block_comments(&text).is_empty());
        let nested = format!("{}*/", "/*\n".repeat(200_000));
        assert_eq!(closed_block_comments(&nested).len(), 1);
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

    /// MySQL 把紧贴着字的 `#` 当注释，判断函数不当（口令里常有 `#`）。这种 `#` 后面同一行还有引号时，
    /// 两边的引号读法会错开，是已知会丢的一种。
    fn glued_hash_before_quote(doc: &str) -> bool {
        doc.split(['\n', '\r']).any(|line| {
            line.match_indices('#').any(|(at, _)| {
                line[..at]
                    .bytes()
                    .next_back()
                    .is_some_and(|before| !before.is_ascii_whitespace() && before != b';')
                    && line[at..].contains(['\'', '"', '`'])
            })
        })
    }

    /// 判断函数不认 `[…]`、`q'[…]'` 是引号。里面有不成对的引号时，后面的引号读法会错开，
    /// 前面又有多行字符串里的行首 `/*` 的话，是已知会丢的另一种。
    fn odd_quote_in_brackets(doc: &str) -> bool {
        doc.split(['\n', '\r']).any(|line| {
            line.find('[')
                .zip(line.rfind(']'))
                .and_then(|(open, close)| line.get(open..close))
                .is_some_and(|inside| inside.matches(['\'', '"', '`']).count() % 2 == 1)
        })
    }

    /// 任一种读法里会执行。`hash` 为假时不算行中间的 `#` 是注释的读法，`brackets` 为假时不算
    /// `[…]`、`q'[…]'` 是引号的读法。
    fn runs_somewhere(doc: &str, at: usize, hash: bool, brackets: bool) -> bool {
        // 脚本里没有相关字符的读法开不开结果一样，不重复跑。
        let relevant = u8::from(doc.contains('\\'))
            | u8::from(hash && doc.contains('#')) << 1
            | u8::from(doc.contains("HOST ")) << 2
            | u8::from(doc.contains("$$")) << 3
            | u8::from(doc.matches("/*").nth(1).is_some()) << 4
            | u8::from(brackets && doc.contains('[')) << 5
            | u8::from(brackets && doc.contains("q'[")) << 6;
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

    /// 另一组不带口令的行：紧贴着字的 `#`、单独的 `\r`、单行里的 `[…]` 与 `q'[…]'`。
    ///
    /// 有两类写法没有放进来，判断函数在它们上面会丢掉要执行的语句，只看当前一块、不解析整篇的做法
    /// 认不出，例子见 `ext_008_sql_known_misses`：跨行的 `[…]`、`q'[…]'` 里有行首的 `/*`；
    /// 分块从折行的客户端命令中间切开。
    const MORE_NOISE: [&str; 16] = [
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
                    let runs = *executed.get_or_insert_with(|| {
                        runs_somewhere(
                            &doc,
                            create,
                            !glued_hash_before_quote(&doc),
                            !odd_quote_in_brackets(&doc),
                        )
                    });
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

    /// 已知会丢的几种，都要几个少见的条件凑在一起。改了判断、哪一种不丢了，把它从这里挪走。
    #[test]
    fn ext_008_sql_known_misses() {
        for text in [
            // MySQL：`#` 紧贴着字也是注释，那一行的引号不算数。
            "'\n/*it's#'\nCREATE USER u IDENTIFIED BY \"PW\";it'sx*/",
            // SQL Server 的跨行方括号名字、Oracle 的跨行 `q'[…]'`。
            "SELECT [a\n/* b];\nCREATE USER u IDENTIFIED BY 'PW';\n*/",
            "SELECT q'[a\n/* it's]';\nCREATE USER u IDENTIFIED BY 'PW';\n*/",
            // 多行字符串里的行首 `/*`，之后的单行 `q'[…]'`、`[…]` 带一个撇号。
            "SELECT 'x\n/* y';\nSELECT q'[it's]';\nCREATE USER u IDENTIFIED BY 'PW';\n*/",
            "SELECT 'x\n/* y';\nSELECT [it's];\nCREATE USER u IDENTIFIED BY 'PW';\n*/",
            // 分块正好从 `HOST rm -` 与下一行之间切开，这一块看不到上一行。
            "/*.tmp\nCREATE USER u IDENTIFIED BY 'PW';\n*/",
        ] {
            assert!(dropped(text), "{text:?}");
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
