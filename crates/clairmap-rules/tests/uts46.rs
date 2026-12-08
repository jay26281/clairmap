//! UTS-46 官方测试向量（技术验证 V2；ontology.md 2.2 的域名说明）。
//!
//! `data/uts46/IdnaTestV2.txt` 是 Unicode 16.0 的 IdnaTestV2（来源与许可见同目录 README）。测试按我们的处理选项
//! （`clairmap_rules::canon::idna_to_ascii`：非过渡处理、`CheckHyphens = false` 另查标签首尾的连字符、`CheckBidi` 与
//! `CheckJoiners` 开、`UseSTD3ASCIIRules = false` 加 WHATWG 的禁止域名码点检查、`VerifyDnsLength = false`）跑每一行的
//! `toAsciiN` 列：期望出错的必须出错，期望不出错的必须得到逐字相同的结果。
//!
//! 向量共 6,389 行，按怎样核对分四类（行数见测试输出的那一行；换向量文件时同步这里）：
//!
//! - **照向量的期望核对 6,190 行**：期望出错（状态码里去掉下面两类的码之后还有别的）的必须出错，期望成功的
//!   结果必须逐字相等。其中含 `V3`（标签首尾是连字符）的 1,031 行是改判——`CheckHyphens = false` 的 UTS-46 实现应当
//!   放过它们，我们把首尾连字符单独判无效，所以照“出错”核对；带 `V4`（A 标签解码后仍以 `xn--` 开头）的 2 行库没有查、
//!   `idna_to_ascii` 自己补上；`Bn`（Bidi）、`Cn`（ContextJ）、`V6`、`V7`、`P4`、`A3` 等照向量的期望；
//! - **按选项跳过 174 行**：期望出错只是因为某个我们关着的选项，去掉那个状态码之后应当成功，结果同样逐字核对——
//!   `A4_1`（单标签超过 63 字节）8 行、`A4_1` + `A4_2` 11 行、`A4_2`（空标签或总长超过 253）141 行
//!   （`VerifyDnsLength = false`，长度由 `canonical_domain` 另查）；`U1`（`UseSTD3ASCIIRules = false`）6 行；
//!   `V2`（第 3、4 位是连字符，`CheckHyphens = false`）8 行；
//! - **我们比向量多拦的 23 行**：状态码只有 `U1`，但期望结果里有 WHATWG 的禁止域名码点
//!   （`%#/:<>?@[\]^|`、控制字符、空格、DEL）：向量按 `UseSTD3ASCIIRules = false` 放过，我们照 URL 的规则判无效；
//! - **跳过 2 行**：源里含孤立代理项（U+D900），Rust 的字符串装不下。
//!
//! 反过来（向量期望出错、我们出了结果）的情形一类都没有：Bidi 与 ContextJ 的检查库是常开的，与向量一致。

use std::collections::BTreeMap;

use clairmap_rules::canon::idna_to_ascii;

const VECTORS: &str = include_str!("data/uts46/IdnaTestV2.txt");

/// 期望出错只是因为我们关着某个选项的状态码（去掉之后这一行应当成功）。
const IGNORED_CODES: &[&str] = &["A4_1", "A4_2", "U1", "V2"];

/// 一行的 `toAsciiN` 期望：结果与状态码。
struct Expected {
    source: String,
    result: String,
    status: Vec<String>,
    /// 向量文件里的行号。
    line: usize,
}

/// 解析 `\uXXXX` 与 `\x{XXXX}` 两种转义；孤立代理项装不进 `char`，这一行跳过。
fn unescape(field: &str) -> Option<String> {
    let mut out = String::with_capacity(field.len());
    let mut chars = field.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next()? {
            '\\' => out.push('\\'),
            'u' => {
                let mut value = 0u32;
                for _ in 0..4 {
                    value = value * 16 + chars.next()?.to_digit(16)?;
                }
                out.push(char::from_u32(value)?);
            }
            'x' => {
                if chars.next()? != '{' {
                    return None;
                }
                let mut value = 0u32;
                loop {
                    let c = chars.next()?;
                    if c == '}' {
                        break;
                    }
                    value = value * 16 + c.to_digit(16)?;
                }
                out.push(char::from_u32(value)?);
            }
            _ => return None,
        }
    }
    Some(out)
}

fn status(field: &str) -> Vec<String> {
    let trimmed = field.trim();
    if trimmed.is_empty() || trimmed == "[]" {
        return Vec::new();
    }
    trimmed
        .trim_start_matches('[')
        .trim_end_matches(']')
        .split(',')
        .map(|code| code.trim().to_string())
        .filter(|code| !code.is_empty())
        .collect()
}

/// 读出全部向量行，返回（行，因孤立代理项跳过的行数，向量总行数）。
fn load() -> (Vec<Expected>, usize, usize) {
    let mut rows = Vec::new();
    let mut skipped = 0;
    let mut total = 0;
    for (index, line) in VECTORS.lines().enumerate() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        total += 1;
        let line = line.split_once('#').map_or(line, |(before, _)| before);
        let mut fields = line.split(';').map(str::trim);
        let (
            Some(source),
            Some(to_unicode),
            Some(to_unicode_status),
            Some(to_ascii),
            Some(to_ascii_status),
        ) = (
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
            fields.next(),
        )
        else {
            continue;
        };
        let (Some(source), Some(to_unicode), Some(to_ascii)) =
            (unescape(source), unescape(to_unicode), unescape(to_ascii))
        else {
            skipped += 1;
            continue;
        };
        let to_unicode = if to_unicode.is_empty() {
            source.clone()
        } else {
            to_unicode
        };
        let result = if to_ascii.is_empty() {
            to_unicode
        } else {
            to_ascii
        };
        let status = if to_ascii_status.is_empty() {
            status(to_unicode_status)
        } else {
            status(to_ascii_status)
        };
        rows.push(Expected {
            source,
            result,
            status,
            line: index + 1,
        });
    }
    (rows, skipped, total)
}

/// WHATWG 的禁止域名码点（`AsciiDenyList::URL`）：空格与其下的控制字符、DEL，以及这几个 ASCII 符号。
fn is_forbidden_domain_code_point(c: char) -> bool {
    matches!(
        c,
        '%' | '#' | '/' | ':' | '<' | '>' | '?' | '@' | '[' | '\\' | ']' | '^' | '|'
    ) || (c as u32) <= 0x20
        || c == '\x7f'
}

// REQ: EXT-007
#[test]
fn ext_007_idna_uts46_official_vectors() {
    let (rows, skipped, total) = load();
    assert_eq!((total, rows.len(), skipped), (6_389, 6_387, 2));
    let mut as_expected = 0usize;
    let mut by_option = 0usize;
    let mut stricter = 0usize;
    let mut hyphen_edges = 0usize;
    let mut nested_a_label = 0usize;
    // 按选项跳过与我们多拦的两类里，各状态码集合的行数（只为了打印）。
    let mut by_status: BTreeMap<(bool, Vec<&str>), usize> = BTreeMap::new();
    for row in &rows {
        let actual = idna_to_ascii(&row.source);
        // 期望的状态码去掉我们关着的选项对应的那几类之后，还剩的才是我们应当报的错。
        let enforced: Vec<&str> = {
            let mut codes: Vec<&str> = row
                .status
                .iter()
                .map(String::as_str)
                .filter(|code| !IGNORED_CODES.contains(code))
                .collect();
            codes.sort_unstable();
            codes
        };
        if row.status.iter().any(|code| code == "V3") {
            hyphen_edges += 1;
        }
        if enforced.first() == Some(&"V4") {
            nested_a_label += 1;
        }
        // 失败信息只带行号、状态码与有没有结果；期望值来自公开的测试向量，可以带。
        if !enforced.is_empty() {
            assert!(
                actual.is_err(),
                "向量第 {} 行期望出错（状态码 {:?}），实际得到了结果",
                row.line,
                row.status
            );
            as_expected += 1;
        } else if row.result.chars().any(is_forbidden_domain_code_point) {
            assert!(
                actual.is_err(),
                "向量第 {} 行的期望结果里有禁止域名码点（状态码 {:?}），我们应当判无效",
                row.line,
                row.status
            );
            *by_status
                .entry((true, {
                    let mut codes: Vec<&str> = row.status.iter().map(String::as_str).collect();
                    codes.sort_unstable();
                    codes
                }))
                .or_default() += 1;
            stricter += 1;
        } else {
            assert_eq!(
                actual.as_deref(),
                Ok(row.result.as_str()),
                "向量第 {} 行的 toAsciiN 结果不符（状态码 {:?}）",
                row.line,
                row.status
            );
            if row.status.is_empty() {
                as_expected += 1;
            } else {
                let mut codes: Vec<&str> = row.status.iter().map(String::as_str).collect();
                codes.sort_unstable();
                *by_status.entry((false, codes)).or_default() += 1;
                by_option += 1;
            }
        }
    }
    println!(
        "UTS-46 IdnaTestV2：共 {total} 行；照向量的期望核对 {as_expected}（含标签首尾连字符的 V3 改判 {hyphen_edges} 行、\
         嵌套 A 标签的 V4 {nested_a_label} 行），按关着的选项跳过 {by_option}，我们多拦的 {stricter}，\
         孤立代理项跳过 {skipped}"
    );
    for ((is_stricter, codes), count) in &by_status {
        println!(
            "  {} {:?}: {count}",
            if *is_stricter {
                "我们多拦的"
            } else {
                "按选项跳过"
            },
            codes
        );
    }
    assert_eq!(as_expected + by_option + stricter, rows.len());
    assert_eq!(
        (by_option, stricter),
        (174, 23),
        "分类的行数变了：换向量文件时要同步本文件开头的注释"
    );
}
