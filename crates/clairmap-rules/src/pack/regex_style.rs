//! 正则的写法检查（裁决 V2）与门控字面量的抽取（裁决 V4、D101 第 3 点）。
//!
//! 两个检查都只用 `regex-syntax` 解析出来的语法树，不对模式文本做字符串匹配：
//!
//! - **词边界**与**不带上界的点号重复**看 HIR：Unicode 语义的 `\b`、`\B`（以及 `\<`、`\>` 一族）在 HIR 里是
//!   `WordUnicode` 一类的环视；`.*`、`.+`、`{n,}` 在 HIR 里是对“除换行以外的全部字符”这一字符类的不带上界重复，
//!   `[^\n]*`、`[\s\S]*` 这类与点号等价的写法因此也查得出来；
//! - **Unicode 语义的 `\d`、`\w`、`\s`**（及其取反）看 AST：HIR 里的字符类只剩区间，分不出 `\d` 与 `[0-9]`，
//!   所以按 AST 里有没有关掉 Unicode 的 Perl 类来判，标志的作用域照 HIR 翻译器的规则走
//!   （`(?i)` 这类标志一直作用到所在分组结束，中间的 `|` 不重置它，分组结束时恢复）。
//!
//! 门控字面量：用 `regex-syntax` 的抽取器抽出“每次命中都必然以其中之一开头（或结尾）”的字面量，
//! 一条正则只要有一个有限的、每个字面量至少 3 字节的集合，就可以在块里没出现任何字面量时整条跳过。
//! 抽不出这样的集合时这条正则每个块都要整块扫描。
//!
//! 一条正则只解析一次：[`parse_pattern`] 给出语法树与 HIR（[`Parsed`]），写法检查、字面量抽取、预筛分析与编译
//! （`regex-automata` 从 HIR 建正则）共用这一份，不再各自解析。
//!
//! 带大小写标志的正则有两种抽法：先在去掉大小写标志的语法树上抽，得到的是模式里写出来的那个词
//! （门控自动机本来就按 ASCII 大小写不敏感匹配）；字面量里有会变大小写的非 ASCII 字符时这种抽法不成立，
//! 改在原样的语法树上抽，由抽取器把各种大小写变体列全，再按 ASCII 折成小写去重。

use std::sync::OnceLock;

use regex_syntax::ast::{self, Ast, FlagsItemKind};
use regex_syntax::hir::literal::{ExtractKind, Extractor};
use regex_syntax::hir::{self, Hir, HirKind, Look};

/// 门控字面量的最少字节数：更短的在正文里到处都是，筛不掉什么。
pub(crate) const MIN_LITERAL_BYTES: usize = 3;
/// 一条正则进入门控自动机的字面量数上限。
pub(crate) const MAX_GATE_LITERALS: usize = 128;
/// 精确的字面量抽不出可用集合时（以类开头的正则，如以数字开头的号码类，抽取器只给出第一个类展开后的单字节），
/// 改用命中开头两个字节的全集：每条命中必然以其中之一开头。命中可能不足两个字字节、或集合超过上限时不用。
pub(crate) const TRUNCATED_LITERAL_BYTES: usize = 2;
/// 截短字面量的条数上限（都是两个字节的模式，可以比精确字面量多）。
pub(crate) const MAX_TRUNCATED_LITERALS: usize = 256;
/// 前缀枚举时一个类最多展开这么多字符。
const MAX_PREFIX_CLASS_CHARS: usize = 256;

/// 写法问题。一个问题种类在一条正则里只记一次。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StyleProblem {
    /// Unicode 语义的 `\b` / `\B`。
    UnicodeBoundary,
    /// Unicode 语义的 `\d`、`\w`、`\s`（含取反）。
    UnicodeClass,
    /// 不带上界的 `.*` / `.+`（含与点号等价的字符类）。
    UnboundedRepeat,
}

/// 一条正则的写法检查结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Style {
    /// 查出的问题，按上面的顺序，每种至多一项。
    pub problems: Vec<StyleProblem>,
}

impl Style {
    pub(crate) fn has(&self, problem: StyleProblem) -> bool {
        self.problems.contains(&problem)
    }
}

/// 一条正则解析一次的结果：语法树与 HIR。
pub(crate) struct Parsed<'p> {
    /// 模式源码（翻译语法树时要用到）。
    pub(crate) pattern: &'p str,
    /// 语法树（Unicode 语义的 Perl 类要在它上面看：HIR 里的字符类只剩区间）。
    pub(crate) ast: Ast,
    /// HIR（写法检查、门控字面量、预筛分析与编译都用它）。
    pub(crate) hir: Hir,
}

/// 解析一条正则：语法树与 HIR，各一次。解析选项与 `regex` 的缺省一致（Unicode 模式、UTF-8、不允许八进制转义），
/// 只有嵌套深度上限由调用方给。语法错误（含嵌套过深、回溯引用、环视）时返回 `None`，调用方报 `RegexInvalid`。
pub(crate) fn parse_pattern(pattern: &str, nest_limit: u32) -> Option<Parsed<'_>> {
    let ast = ast::parse::ParserBuilder::new()
        .nest_limit(nest_limit)
        .build()
        .parse(pattern)
        .ok()?;
    let hir = hir::translate::TranslatorBuilder::new()
        .build()
        .translate(pattern, &ast)
        .ok()?;
    Some(Parsed { pattern, ast, hir })
}

/// 写法检查（在解析好的正则上）。
pub(crate) fn check_style(parsed: &Parsed<'_>) -> Style {
    let Parsed { ast, hir, .. } = parsed;
    let mut style = Style::default();
    let looks = hir.properties().look_set();
    if looks.contains(Look::WordUnicode)
        || looks.contains(Look::WordUnicodeNegate)
        || looks.contains(Look::WordStartUnicode)
        || looks.contains(Look::WordEndUnicode)
        || looks.contains(Look::WordStartHalfUnicode)
        || looks.contains(Look::WordEndHalfUnicode)
    {
        style.problems.push(StyleProblem::UnicodeBoundary);
    }
    if has_unbounded_dot(hir) {
        style.problems.push(StyleProblem::UnboundedRepeat);
    }
    let mut perl = PerlScan::default();
    scan_perl(ast, &mut perl);
    if perl.unicode_perl_class {
        style.problems.push(StyleProblem::UnicodeClass);
    }
    style
}

/// 必需字面量：这条正则的每次命中都必然以其中之一开头（或结尾），所以块里一个都没出现时它不可能命中。
/// 字面量已按 ASCII 折成小写，门控自动机按 ASCII 大小写不敏感匹配。抽不出可用的集合时返回 `None`。
pub(crate) fn required_literals(parsed: &Parsed<'_>) -> Option<Vec<Vec<u8>>> {
    // 没有大小写标志时，去掉标志的语法树就是原样：直接在已有的 HIR 上抽。
    if !has_case_insensitive(&parsed.ast) {
        return extract_literals(&parsed.hir);
    }
    // 先在去掉大小写标志的语法树上抽：得到的是模式里写出的那个词（要多翻译一次语法树，只有带 (?i) 的正则才要）。
    let mut stripped = parsed.ast.clone();
    strip_case_insensitive(&mut stripped);
    if let Ok(stripped_hir) = translate(parsed.pattern, &stripped)
        && let Some(set) = extract_literals(&stripped_hir)
        && !set.iter().any(|literal| has_cased_non_ascii(literal))
    {
        return Some(set);
    }
    extract_literals(&parsed.hir)
}

/// 语法树里有没有大小写标志（`(?i)`、`(?i:…)`）。
fn has_case_insensitive(ast: &Ast) -> bool {
    fn flags(flags: &ast::Flags) -> bool {
        flags
            .items
            .iter()
            .any(|item| item.kind == FlagsItemKind::Flag(ast::Flag::CaseInsensitive))
    }
    match ast {
        Ast::Flags(setting) => flags(&setting.flags),
        Ast::Group(group) => group.flags().is_some_and(flags) || has_case_insensitive(&group.ast),
        Ast::Repetition(repetition) => has_case_insensitive(&repetition.ast),
        Ast::Concat(concat) => concat.asts.iter().any(has_case_insensitive),
        Ast::Alternation(alternation) => alternation.asts.iter().any(has_case_insensitive),
        _ => false,
    }
}

/// 先抽精确的前缀、再抽精确的后缀（更长的字面量筛得更准），都不行再枚举开头两个字节的全集；都不可用就是抽不出。
fn extract_literals(hir: &Hir) -> Option<Vec<Vec<u8>>> {
    for kind in [ExtractKind::Prefix, ExtractKind::Suffix] {
        let seq = Extractor::new()
            .kind(kind.clone())
            .limit_total(MAX_GATE_LITERALS)
            .extract(hir);
        let Some(literals) = seq.literals() else {
            continue;
        };
        // 空串说明这条正则可以在任何位置命中；短于 3 字节的字面量筛不掉什么：都不用。
        if literals.is_empty()
            || literals
                .iter()
                .any(|literal| literal.len() < MIN_LITERAL_BYTES)
        {
            continue;
        }
        return Some(fold(
            literals.iter().map(|literal| literal.as_bytes().to_vec()),
        ));
    }
    truncated_prefixes(hir, TRUNCATED_LITERAL_BYTES, MAX_TRUNCATED_LITERALS)
}

/// 这条正则每条命中的开头 `k` 个字节的全部可能（命中不足 `k` 字节时整条命中算一个）。
/// 语言里有不足两个字节的命中、类展开得太多、或集合超过 `limit` 时返回 `None`。
///
/// 做法是对 HIR 做有界的前缀枚举：状态是一组长度不超过 `k` 的字节串（都是某条命中的前缀，到了 `k` 字节就截住），
/// 顺序拼接就逐个延长，选择就取并集，重复就先走满最少次数、再对还没到 `k` 字节的多走几步（有上界的走到上界，
/// 没上界的走到没有新串为止）。状态数不超过 `limit`，所以总是能结束。
fn truncated_prefixes(hir: &Hir, k: usize, limit: usize) -> Option<Vec<Vec<u8>>> {
    let out = extend_prefixes(hir, vec![Vec::new()], k, limit)?;
    if out.iter().any(|prefix| prefix.len() < k) {
        return None;
    }
    Some(fold(out))
}

/// 把 `state` 里的每个前缀按 `hir` 能匹配的文本延长，返回新的前缀集合（长度到了 `k` 的不再变）。
fn extend_prefixes(hir: &Hir, state: Vec<Vec<u8>>, k: usize, limit: usize) -> Option<Vec<Vec<u8>>> {
    let mut out: Vec<Vec<u8>> = Vec::new();
    let mut push = |string: Vec<u8>| {
        if !out.contains(&string) {
            out.push(string);
        }
    };
    let grow = |string: &[u8], bytes: &[u8], push: &mut dyn FnMut(Vec<u8>)| {
        let mut next = string.to_vec();
        next.extend_from_slice(bytes);
        next.truncate(k);
        push(next);
    };
    // 还没到 k 字节的前缀才需要延长；到了的照原样带过去。
    match hir.kind() {
        HirKind::Empty | HirKind::Look(_) => out.extend(state.iter().cloned()),
        HirKind::Literal(literal) => {
            for string in &state {
                grow(string, &literal.0, &mut push);
            }
        }
        HirKind::Class(class) => {
            // 类展开成一个个字符；展开得太多（如 \p{Han}）就不用。
            let mut chars: Vec<char> = Vec::new();
            let mut bail = false;
            let mut add = |start: char, end: char, chars: &mut Vec<char>| {
                if bail {
                    return;
                }
                if (u32::from(end) - u32::from(start)) as usize + chars.len()
                    > MAX_PREFIX_CLASS_CHARS
                {
                    bail = true;
                    return;
                }
                chars.extend(start..=end);
            };
            match class {
                hir::Class::Unicode(unicode) => {
                    for range in unicode.ranges() {
                        add(range.start(), range.end(), &mut chars);
                    }
                }
                hir::Class::Bytes(bytes) => {
                    for range in bytes.ranges() {
                        // 非 Unicode 模式下的字节类：只接 ASCII（其余的字节不是 UTF-8 文本的开头）。
                        for byte in range.start()..=range.end() {
                            if byte.is_ascii() {
                                add(byte as char, byte as char, &mut chars);
                            }
                        }
                    }
                }
            }
            if bail {
                return None;
            }
            // 展开后的条数先估一下：超过上限就不展开（否则要做很多无用功）。
            let open = state.iter().filter(|string| string.len() < k).count();
            if open.saturating_mul(chars.len().max(1)) > limit {
                return None;
            }
            for string in &state {
                if string.len() >= k {
                    push(string.clone());
                    continue;
                }
                for c in &chars {
                    let mut buffer = [0u8; 4];
                    grow(string, c.encode_utf8(&mut buffer).as_bytes(), &mut push);
                }
            }
        }
        HirKind::Capture(capture) => return extend_prefixes(&capture.sub, state, k, limit),
        HirKind::Concat(parts) => {
            let mut current = state;
            for part in parts {
                current = extend_prefixes(part, current, k, limit)?;
            }
            out.extend(current);
        }
        HirKind::Alternation(alternates) => {
            // 各分支的结果去重后合并（分支常常给出相同的前缀）。
            for alternate in alternates {
                let extended = extend_prefixes(alternate, state.clone(), k, limit)?;
                out = merge(std::mem::take(&mut out), extended);
            }
        }
        HirKind::Repetition(repetition) => {
            let mut current = state;
            // 最少次数：还没到 k 字节的前缀必须被延长，延长不出来的（子模式不能匹配空串时）就走到头了，不再保留。
            for _ in 0..repetition.min {
                let (complete, partial) = split(current, k);
                if partial.is_empty() {
                    current = complete;
                    break;
                }
                let extended = extend_prefixes(&repetition.sub, partial, k, limit)?;
                current = merge(complete, extended);
            }
            // 多走几步：停在原地也是合法的，所以原先的前缀留着，延长出来的并进来，直到没有新串。
            let max = repetition.max.unwrap_or(u32::MAX);
            for _ in repetition.min..max {
                let partial = partials(&current, k);
                if partial.is_empty() {
                    break;
                }
                let before = current.len();
                current = merge(
                    current,
                    extend_prefixes(&repetition.sub, partial, k, limit)?,
                );
                if current.len() == before {
                    break;
                }
            }
            out.extend(current);
        }
    }
    (out.len() <= limit).then_some(out)
}

/// 把前缀集合分成到了 `k` 字节的与还没到的。
fn split(state: Vec<Vec<u8>>, k: usize) -> (Vec<Vec<u8>>, Vec<Vec<u8>>) {
    state.into_iter().partition(|string| string.len() >= k)
}

/// 还没到 `k` 字节的前缀。
fn partials(state: &[Vec<u8>], k: usize) -> Vec<Vec<u8>> {
    state
        .iter()
        .filter(|string| string.len() < k)
        .cloned()
        .collect()
}

/// 并集（去重）。
fn merge(mut into: Vec<Vec<u8>>, from: Vec<Vec<u8>>) -> Vec<Vec<u8>> {
    for string in from {
        if !into.contains(&string) {
            into.push(string);
        }
    }
    into
}

/// 按 ASCII 折成小写、排序、去重。
fn fold(literals: impl IntoIterator<Item = Vec<u8>>) -> Vec<Vec<u8>> {
    let mut folded: Vec<Vec<u8>> = literals
        .into_iter()
        .map(|literal| ascii_lower(&literal))
        .collect();
    folded.sort_unstable();
    folded.dedup();
    folded
}

/// 把语法树里的大小写标志全部去掉（`(?i)` 与 `(?i:…)` 里的 `i`），其余标志不动。
fn strip_case_insensitive(ast: &mut Ast) {
    fn strip(flags: &mut ast::Flags) {
        flags
            .items
            .retain(|item| item.kind != FlagsItemKind::Flag(ast::Flag::CaseInsensitive));
    }
    match ast {
        Ast::Flags(flags) => strip(&mut flags.flags),
        Ast::Group(group) => {
            if let ast::GroupKind::NonCapturing(flags) = &mut group.kind {
                strip(flags);
            }
            strip_case_insensitive(&mut group.ast);
        }
        Ast::Repetition(repetition) => strip_case_insensitive(&mut repetition.ast),
        Ast::Concat(concat) => concat.asts.iter_mut().for_each(strip_case_insensitive),
        Ast::Alternation(alternation) => {
            alternation.asts.iter_mut().for_each(strip_case_insensitive)
        }
        _ => {}
    }
}

/// 字面量里是否有会随大小写标志变化的非 ASCII 字符（汉字、假名这类没有大小写的字符不算）。
fn has_cased_non_ascii(bytes: &[u8]) -> bool {
    let valid = match std::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => std::str::from_utf8(&bytes[..error.valid_up_to()]).unwrap_or(""),
    };
    valid.chars().any(|c| !c.is_ascii() && is_cased(c))
}

/// 这个字符有没有大小写映射（小写或大写形式与自身不同，或映射成多个字符）。
fn is_cased(c: char) -> bool {
    let mut lower = c.to_lowercase();
    let mut upper = c.to_uppercase();
    lower.next() != Some(c)
        || lower.next().is_some()
        || upper.next() != Some(c)
        || upper.next().is_some()
}

fn translate(pattern: &str, ast: &Ast) -> Result<Hir, ()> {
    hir::translate::TranslatorBuilder::new()
        .build()
        .translate(pattern, ast)
        .map_err(|_| ())
}

fn ascii_lower(bytes: &[u8]) -> Vec<u8> {
    bytes
        .iter()
        .map(|byte| match byte {
            b'A'..=b'Z' => byte + 0x20,
            _ => *byte,
        })
        .collect()
}

// ---------------------------------------------------------------------------
// 不带上界的点号重复
// ---------------------------------------------------------------------------

/// HIR 里默认写法的点号：除 `\n` 以外的全部字符。
fn dot_class() -> &'static hir::ClassUnicode {
    static DOT: OnceLock<hir::ClassUnicode> = OnceLock::new();
    DOT.get_or_init(|| {
        hir::ClassUnicode::new([
            hir::ClassUnicodeRange::new('\0', '\t'),
            hir::ClassUnicodeRange::new('\u{b}', char::MAX),
        ])
    })
}

/// `(?s).`：全部字符。
fn any_class() -> &'static hir::ClassUnicode {
    static ANY: OnceLock<hir::ClassUnicode> = OnceLock::new();
    ANY.get_or_init(|| hir::ClassUnicode::new([hir::ClassUnicodeRange::new('\0', char::MAX)]))
}

fn same_ranges(left: &hir::ClassUnicode, right: &hir::ClassUnicode) -> bool {
    left.ranges().len() == right.ranges().len()
        && left
            .ranges()
            .iter()
            .zip(right.ranges())
            .all(|(a, b)| a.start() == b.start() && a.end() == b.end())
}

fn is_dot_like(class: &hir::Class) -> bool {
    match class {
        hir::Class::Unicode(cls) => same_ranges(cls, dot_class()) || same_ranges(cls, any_class()),
        // 字节类：`(?-u)` 下的点号。能匹配非 ASCII 字节的写法在 UTF-8 模式下编译不过，这里只是把它认全。
        hir::Class::Bytes(cls) => {
            let ranges: Vec<(u8, u8)> = cls
                .ranges()
                .iter()
                .map(|range| (range.start(), range.end()))
                .collect();
            ranges == vec![(0, b'\n' - 1), (b'\n' + 1, 0xff)] || ranges == vec![(0, 0xff)]
        }
    }
}

/// 去掉外面的捕获组包装。
fn unwrap_capture(mut hir: &Hir) -> &Hir {
    while let HirKind::Capture(cap) = hir.kind() {
        hir = &cap.sub;
    }
    hir
}

fn has_unbounded_dot(hir: &Hir) -> bool {
    match hir.kind() {
        HirKind::Repetition(rep) => {
            (rep.max.is_none()
                && matches!(unwrap_capture(&rep.sub).kind(), HirKind::Class(class) if is_dot_like(class)))
                || has_unbounded_dot(&rep.sub)
        }
        HirKind::Capture(cap) => has_unbounded_dot(&cap.sub),
        HirKind::Concat(subs) | HirKind::Alternation(subs) => subs.iter().any(has_unbounded_dot),
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// Unicode 语义的 Perl 类
// ---------------------------------------------------------------------------

#[derive(Debug, Default)]
struct PerlScan {
    /// 当前位置 Unicode 模式是否开着（缺省开着）。
    unicode: bool,
    /// 是否见过 Unicode 语义的 `\d`、`\w`、`\s`。
    unicode_perl_class: bool,
}

/// 一组标志里 Unicode 模式的新取值：`-` 之后的是关闭，一直作用到这组标志的末尾。
fn flag_unicode(flags: &ast::Flags, current: bool) -> bool {
    let mut enable = true;
    let mut unicode = current;
    for item in &flags.items {
        match item.kind {
            FlagsItemKind::Negation => enable = false,
            FlagsItemKind::Flag(ast::Flag::Unicode) => unicode = enable,
            _ => {}
        }
    }
    unicode
}

fn scan_perl(ast: &Ast, scan: &mut PerlScan) {
    scan.unicode = true;
    scan_perl_in(ast, scan);
}

fn scan_perl_in(ast: &Ast, scan: &mut PerlScan) {
    match ast {
        // 标志指令：从这里一直作用到所在分组结束。
        Ast::Flags(flags) => scan.unicode = flag_unicode(&flags.flags, scan.unicode),
        Ast::Group(group) => {
            let saved = scan.unicode;
            if let Some(flags) = group.flags() {
                scan.unicode = flag_unicode(flags, scan.unicode);
            }
            scan_perl_in(&group.ast, scan);
            scan.unicode = saved;
        }
        Ast::Repetition(repetition) => scan_perl_in(&repetition.ast, scan),
        // 各分支依次扫：标志跨分支延续，与 HIR 翻译器一致。
        Ast::Concat(concat) => concat.asts.iter().for_each(|ast| scan_perl_in(ast, scan)),
        Ast::Alternation(alternation) => alternation
            .asts
            .iter()
            .for_each(|ast| scan_perl_in(ast, scan)),
        Ast::ClassPerl(_) => {
            if scan.unicode {
                scan.unicode_perl_class = true;
            }
        }
        Ast::ClassBracketed(class) => scan_perl_set(&class.kind, scan),
        _ => {}
    }
}

fn scan_perl_set(set: &ast::ClassSet, scan: &mut PerlScan) {
    match set {
        ast::ClassSet::Item(item) => scan_perl_item(item, scan),
        ast::ClassSet::BinaryOp(op) => {
            scan_perl_set(&op.lhs, scan);
            scan_perl_set(&op.rhs, scan);
        }
    }
}

fn scan_perl_item(item: &ast::ClassSetItem, scan: &mut PerlScan) {
    match item {
        ast::ClassSetItem::Perl(_) => {
            if scan.unicode {
                scan.unicode_perl_class = true;
            }
        }
        ast::ClassSetItem::Bracketed(class) => scan_perl_set(&class.kind, scan),
        ast::ClassSetItem::Union(union) => union
            .items
            .iter()
            .for_each(|item| scan_perl_item(item, scan)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style(pattern: &str) -> Style {
        check_style(&parse_pattern(pattern, 250).unwrap_or_else(|| panic!("{pattern} 应能解析")))
    }

    #[test]
    fn ext_004_unicode_word_boundaries_are_detected_from_the_hir() {
        for pattern in [
            r"\bfoo\b",
            r"(?-u:\b)foo\b",
            r"\Bfoo",
            r"\<foo\>",
            r"x(?-u:\b)y\B",
        ] {
            assert!(
                style(pattern).has(StyleProblem::UnicodeBoundary),
                "{pattern}"
            );
        }
        for pattern in [
            r"(?-u:\b)foo(?-u:\b)",
            r"(?-u:\b)[0-9]{1,3}(?:\.[0-9]{1,3}){3}(?-u:\b)",
            r"foo",
            r"^foo$",
            r"(?m)^foo$",
            r"(?-u)foo\b(?u)bar",
        ] {
            assert!(
                !style(pattern).has(StyleProblem::UnicodeBoundary),
                "{pattern}"
            );
        }
    }

    #[test]
    fn ext_004_unicode_perl_classes_are_detected_with_flag_scoping() {
        for pattern in [
            r"\d+",
            r"\w+@\w+",
            r"\s*",
            r"\D",
            r"[^\W_]",
            r"[\w.-]+",
            r"[\d\s]",
            r"\p{Han}\d",
            // 分组里的 (?-u) 不外溢：分组之后的 \w 又是 Unicode 语义。
            r"(?:(?-u)\d)\w",
            r"(?-u:\d)\s",
        ] {
            assert!(style(pattern).has(StyleProblem::UnicodeClass), "{pattern}");
        }
        for pattern in [
            r"[0-9]+",
            r"(?-u:\d)",
            r"(?-u:\s)*",
            r"(?-u:\w+)",
            r"\p{Han}+",
            r"[0-9A-Za-z_]+",
            r"(?-u)[\d\s][\w]",
            r"(?-u)\d(?u)[0-9]",
        ] {
            assert!(!style(pattern).has(StyleProblem::UnicodeClass), "{pattern}");
        }
        // 标志跨分支延续到所在分组结束，与 HIR 翻译器一致：`x(?-u)y|\d` 的 \d 在 (?-u) 之下，
        // `\d|(?-u)x` 的 \d 在它之前。
        assert!(!style(r"x(?-u)y|\d").has(StyleProblem::UnicodeClass));
        assert!(style(r"\d|(?-u)x").has(StyleProblem::UnicodeClass));
    }

    #[test]
    fn ext_004_unbounded_dot_repeats_are_detected_semantically() {
        for pattern in [
            r"a.*b",
            r".+",
            r"(?s).*",
            r"[^\n]*x",
            r"[\s\S]*",
            r"x.{2,}y",
            r"(?s:a.*)b",
            r"a(.)*b",
            r"start.*?end",
            r"[^\n]+?",
        ] {
            assert!(
                style(pattern).has(StyleProblem::UnboundedRepeat),
                "{pattern}"
            );
        }
        for pattern in [
            r"a.{0,100}b",
            r"a[^ ]*b",
            r"\S*x",
            r"x{2,}",
            r"[0-9]{1,3}(\.[0-9]{1,3}){3}",
        ] {
            assert!(
                !style(pattern).has(StyleProblem::UnboundedRepeat),
                "{pattern}"
            );
        }
        // 解析不了的模式没有写法结论。
        assert!(parse_pattern(r"(a)\1", 250).is_none());
        assert!(parse_pattern(r"(?=x)", 250).is_none());
        // 嵌套深度超过上限也是解析不了。
        assert!(
            parse_pattern(&format!("{}a{}", "(".repeat(70), ")".repeat(70)), 64).is_none(),
            "nest_limit"
        );
        assert!(parse_pattern(&format!("{}a{}", "(".repeat(70), ")".repeat(70)), 250).is_some());
    }

    #[test]
    fn ext_004_required_literals_cover_prefix_and_suffix_sets() {
        let lits = |pattern: &str| {
            required_literals(&parse_pattern(pattern, 250)?).map(|set| {
                set.iter()
                    .map(|l| String::from_utf8_lossy(l).into_owned())
                    .collect::<Vec<_>>()
            })
        };
        assert_eq!(
            lits(r#"(?i)(?:password|passwd|pwd|口令|密码)\s*[:=：]\s*(?P<value>[^\s'"]{4,64})"#),
            Some(vec![
                "passwd".into(),
                "password".into(),
                "pwd".into(),
                "口令".into(),
                "密码".into()
            ])
        );
        assert_eq!(
            lits(r#"(?i)https?://[^\s"'<>]+"#),
            Some(vec!["http://".into(), "https://".into()])
        );
        assert_eq!(
            lits(r"-----BEGIN [A-Z ]*PRIVATE KEY-----"),
            Some(vec!["-----begin ".into()])
        );
        assert_eq!(
            lits(r"(?i)token[=:]\s*(?P<v>[A-Za-z0-9_\-\.=]{16,})"),
            Some(vec!["token:".into(), "token=".into()])
        );
        // 去掉大小写标志后抽：得到的是模式里写出的词，不是各种大小写变体的截短前缀。
        assert_eq!(
            lits(r"(?i)authorization:\s*bearer\s+(?P<v>\S+)"),
            Some(vec!["authorization:".into()])
        );
        assert_eq!(
            lits(r"(?i)(abcdef|ghijkl)\d"),
            Some(vec!["abcdef".into(), "ghijkl".into()])
        );
        // 汉字没有大小写：照常在去掉大小写标志的语法树上抽。
        assert_eq!(
            lits(r"(?i)密码[：:]\S+"),
            Some(vec!["密码:".into(), "密码：".into()])
        );
        // 字面量里有会变大小写的非 ASCII 字符：改在原样的语法树上抽，由抽取器把变体列全。
        // （K 在大小写折叠里还对应开尔文符号，所以是四个变体。）
        let cased = lits(r"(?i)Ä-KEY").expect("能抽出字面量");
        assert_eq!(cased.len(), 4, "{cased:?}");
        assert!(
            cased.contains(&"Ä-key".to_string()) && cased.contains(&"ä-key".to_string()),
            "{cased:?}"
        );
        // 开头抽不出可用的字面量（可以空匹配、字面量太短）时用结尾的。
        assert_eq!(
            lits(r"\s*(?P<v>SUFFIX-END)"),
            Some(vec!["suffix-end".into()])
        );
        assert_eq!(lits(r"[^\n]*xEND"), Some(vec!["xend".into()]));
        // 以类开头的正则抽不出精确字面量（抽取器只给出第一个类展开后的单字节）：枚举开头两个字节的全集。
        let ip_prefixes: Vec<String> = (0..=99)
            .map(|n| format!("{n:02}"))
            .chain((0..=9).map(|n| format!("{n}.")))
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        assert_eq!(
            lits(r"(?-u:\b)[0-9]{1,3}(?:\.[0-9]{1,3}){3}(?-u:\b)"),
            Some(ip_prefixes)
        );
        let phone_prefixes: Vec<String> = (3..=9).map(|digit| format!("1{digit}")).collect();
        assert_eq!(lits(r"1[3-9][0-9]{9}"), Some(phone_prefixes));
        assert_eq!(
            lits(r"x{2,}"),
            Some(vec!["xx".into()]),
            "两个字节的字面量截短后照用"
        );
        assert_eq!(
            lits(r"\b[0-9a-f]{32}\b").map(|set| set.len()),
            Some(16 * 16),
            "MD5 形态：两位十六进制的全集"
        );
        assert_eq!(
            lits(r"AKIA|ASIA"),
            Some(vec!["akia".into(), "asia".into()]),
            "精确的优先"
        );
        assert_eq!(lits(r"(?:ab|cd)+"), Some(vec!["ab".into(), "cd".into()]));
        assert_eq!(
            lits(r"[0-9]{2}(?:[.:-][0-9]{2})+").map(|set| set.len()),
            Some(100),
            "两位数字的全集"
        );
        assert_eq!(
            lits(r"[0-9A-Za-z]{8}"),
            None,
            "两位的全集有 3,844 个，超过上限"
        );
        assert_eq!(
            lits(r"[1-9][0-9]{5}(?:19|20)[0-9]{2}(?:0[1-9]|1[0-2])(?:0[1-9]|[12][0-9]|3[01])[0-9]{3}[0-9Xx]")
                .map(|set| set.len()),
            Some(90),
            "分支给出的相同前缀只算一次"
        );
        assert_eq!(
            lits(r"(?:ab|cd)*xy"),
            Some(vec!["ab".into(), "cd".into(), "xy".into()]),
            "重复里可以一步都不走时，后面的字面量也是开头"
        );
        assert_eq!(
            lits(r"(?:ab|cd)*x"),
            None,
            "命中可以只有一个字节：两个字节的门控不成立"
        );
        // 抽不出可用的字面量：可以空匹配、没有上界、截短后仍然太多的。
        for pattern in [
            r"\s*(?P<v>\S+)",
            r"a.*b",
            r"\p{Han}+",
            r"[a-z0-9_-]{3,}:[a-z0-9_-]{3,}",
            r"(a+)+$",
            r"[a-z]",
            r"a?b?",
            r"[0-9]{1,2}",
        ] {
            assert_eq!(lits(pattern), None, "{pattern}");
        }
        // 解析不了的模式抽不出字面量。
        assert_eq!(lits(r"(a)\1"), None);
    }

    #[test]
    fn ext_004_literals_and_style_are_the_same_whether_or_not_the_pattern_was_parsed_once() {
        // 只解析一次（共用语法树与 HIR）与原来各查各的（每次重新解析）结论一致：带与不带大小写标志的写法都对。
        for pattern in [
            r"(?i)(?:password|passwd|pwd)[ \t]*[:=][ \t]*(?P<v>[!-~]{4,64})",
            r#"(?i)https?://[^\s"'<>]+"#,
            r"(?i:token)[=:](?P<v>[A-Za-z0-9]{16,})",
            r"(?i)Ä-KEY",
            r"(?-i)[a-z](?i)K(?-i)x",
            r"(?-u:\b)[0-9]{1,3}(?:\.[0-9]{1,3}){3}(?-u:\b)",
            r"-----BEGIN [A-Z ]*PRIVATE KEY-----",
        ] {
            let parsed = parse_pattern(pattern, 64).unwrap();
            let ast = ast::parse::Parser::new().parse(pattern).unwrap();
            let mut stripped = ast.clone();
            strip_case_insensitive(&mut stripped);
            let expected = if let Ok(stripped_hir) = translate(pattern, &stripped)
                && let Some(set) = extract_literals(&stripped_hir)
                && !set.iter().any(|literal| has_cased_non_ascii(literal))
            {
                Some(set)
            } else {
                extract_literals(&translate(pattern, &ast).unwrap())
            };
            assert_eq!(required_literals(&parsed), expected, "{pattern}");
            assert_eq!(
                has_case_insensitive(&parsed.ast),
                pattern.contains("(?i"),
                "{pattern}"
            );
        }
    }
}
