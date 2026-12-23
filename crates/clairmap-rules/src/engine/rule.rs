//! 编译好的一条规则与它的匹配器（正则、关键词、键值、YARA）。
//!
//! 这里的类型都是会话在逐块匹配时直接用的：捕获组的名字在加载时已经换成下标，属性值已经分成
//! “静态值”与“取自某个捕获组”两种，门控字面量已经登记进门控自动机（[`super::gate`]）。

use std::ops::Range;

use aho_corasick::AhoCorasick;
use clairmap_contracts::ontology::{AttributePair, EntityType};
use clairmap_contracts::rule_cmd::PackIssueCode;
use clairmap_contracts::rulepack::{ContextBoost, Examples, SiblingBinding, Validator};
use regex_automata::meta;
use regex_automata::util::captures::Captures;
use regex_automata::util::primitives::PatternID;
use regex_automata::util::syntax;
use regex_automata::{Input, Match, MatchKind};

use crate::pack::LoadLimits;

/// 规则正则的编译结果：`regex-automata` 的 meta 引擎。`regex` crate 的 `Regex` 内部就是它，编译选项按 `regex` 的映射
/// 逐项对齐（[`build_from_hir`]），复用 HIR 不改变匹配语义。它能从已经解析好的 HIR 编译（一条正则只解析一次，
/// [`crate::pack::parse_pattern`]），并能报出编译结果占的堆内存（用户包的预算，[`Regex::memory_usage`]）。
///
/// [`Regex::memory_usage`]: regex_automata::meta::Regex::memory_usage
pub(crate) type Regex = regex_automata::meta::Regex;

/// `regex::Regex::new` 的缺省：单个 NFA 至多 10 MiB、惰性 DFA 的缓存至多 2 MiB（`regex` 只给 meta 引擎设这两项）。
const REGEX_NFA_SIZE_LIMIT: usize = 10 << 20;
const REGEX_HYBRID_CACHE_CAPACITY: usize = 2 << 20;

/// 与 `regex` crate 相同的 meta 引擎构建器（它的 `build_one_string`）：最左优先、空匹配不拆 UTF-8 序列、UTF-8 模式，
/// 两项缺省限额也是它的；调用方按限额覆盖。meta 自己的 `dfa_size_limit`（编译期建完全 DFA 的上限，缺省 40 KiB）与
/// `dfa_state_limit` 它不碰，这里也不碰——`regex` 的 `dfa_size_limit` 映射的不是这一项（见 [`build_from_hir`]）。
fn meta_builder() -> meta::Builder {
    let mut builder = meta::Builder::new();
    builder
        .configure(
            meta::Config::new()
                .match_kind(MatchKind::LeftmostFirst)
                .utf8_empty(true)
                .nfa_size_limit(Some(REGEX_NFA_SIZE_LIMIT))
                .hybrid_cache_capacity(REGEX_HYBRID_CACHE_CAPACITY),
        )
        .syntax(syntax::Config::new().utf8(true));
    builder
}

/// 正则没编成：超过单条的 `size_limit`，或是别的原因。只留调用方要的这一点信息，不把引擎的错误（很大，还带着格式的消息）往下传。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BuildError {
    TooBig,
    Other,
}

impl BuildError {
    fn from_meta(error: &meta::BuildError) -> Self {
        if error.size_limit().is_some() {
            Self::TooBig
        } else {
            Self::Other
        }
    }

    /// 对应的问题代码。
    pub(crate) fn code(self) -> PackIssueCode {
        match self {
            Self::TooBig => PackIssueCode::RegexTooBig,
            Self::Other => PackIssueCode::RegexInvalid,
        }
    }
}

/// 按限额从解析好的 HIR 建正则，与 `regex::RegexBuilder::new(pattern).size_limit(s).dfa_size_limit(d).nest_limit(n)` 逐项一致
/// （嵌套深度在解析时查过，这里从 HIR 建，不再解析）。`regex` 1.13 的映射是：`size_limit(s)` 是 meta 的 `nfa_size_limit`，
/// `dfa_size_limit(d)` 是 meta 的 `hybrid_cache_capacity`（匹配时惰性 DFA 的缓存上限），不是 meta 的 `dfa_size_limit`。
pub(crate) fn build_from_hir(
    hir: &regex_syntax::hir::Hir,
    limits: &LoadLimits,
) -> Result<Regex, BuildError> {
    meta_builder()
        .configure(
            meta::Config::new()
                .nfa_size_limit(Some(limits.regex_size_limit))
                .hybrid_cache_capacity(limits.dfa_size_limit),
        )
        .build_from_hir(hir)
        .map_err(|error| BuildError::from_meta(&error))
}

/// 与 `regex::Regex::new(pattern)` 逐项一致（`regex` 的缺省：单个 NFA 至多 10 MiB、惰性 DFA 的缓存至多 2 MiB、嵌套深度至多 250）：
/// 给内置包的示例值正则用，内置包不受用户包的限额与预算约束。
pub(crate) fn build_like_regex_new(pattern: &str) -> Result<Regex, BuildError> {
    meta_builder()
        .build(pattern)
        .map_err(|error| BuildError::from_meta(&error))
}

/// 规则没有设 `confidence` 时的基础置信度（ADR-0039 D96 第 2 点）。
pub(crate) const DEFAULT_CONFIDENCE: f32 = 0.5;
/// 规则没有校验器时减去的置信度。
pub(crate) const NO_VALIDATOR_PENALTY: f32 = 0.1;
/// 命中示例值时置信度的上限（★ 取舍 S4）。
pub(crate) const EXAMPLE_CONFIDENCE_CAP: f32 = 0.3;
/// 规则没有设 `max_len` 时单个匹配的字节数上限（ADR-0039 D94 第 2 点）。
pub(crate) const DEFAULT_MAX_LEN: usize = 2048;

/// 编译好的正则与作为抽取值的捕获组下标（缺省取整个匹配）。
pub(crate) struct CompiledRegex {
    pub regex: Regex,
    pub value_group: Option<usize>,
    /// 预筛用的必需部分（[`super::prefilter`]）：没有门控的规则靠它跳过不可能命中的块。
    pub mandatory: Vec<super::prefilter::ByteSet>,
    /// 抽取值组就是整条命中（正则最外层只有这一个组）：不必解捕获组，`find_iter` 就够。
    pub whole_value: bool,
}

/// 一个关键词自动机最多放这么多模式（见 [`CompiledKeywords`]）。
pub(crate) const KEYWORD_SHARD_PATTERNS: usize = 8_192;

/// 编译好的关键词匹配器：若干个自动机（每片至多 [`KEYWORD_SHARD_PATTERNS`] 个模式，长的模式在前面的片里）、
/// 每个模式（词条）附带的属性。
///
/// 分片是因为 aho-corasick 1.1.5 构建时把匹配状态挪到前面、再按交换链重映射状态，模式大量互相嵌套时是平方级的
/// （10 万个 `u0`…`u99999` 要 200 多秒）；分片后最坏情况的代价有上界。各片的命中归并后仍是最左最长。
pub(crate) struct CompiledKeywords {
    pub shards: Vec<AhoCorasick>,
    pub whole_word: bool,
    /// 每个模式命中时附带的属性（来自词典词条；规则自己的词条是空的），下标是模式在全部词条里按长度降序的位置。
    pub entry_attributes: Vec<Vec<AttributePair>>,
}

/// 编译好的键值匹配器。
pub(crate) struct CompiledKeyValue {
    /// 键路径的末段（已转小写）。
    pub keys: Vec<String>,
    /// 对整个键路径的正则。
    pub key_pattern: Option<Regex>,
    /// 对块文本的正则与抽取值的捕获组；都没有时取整个块文本（去首尾空白）。
    pub value_pattern: Option<CompiledRegex>,
}

pub(crate) enum Matcher {
    Regex(CompiledRegex),
    Keywords(CompiledKeywords),
    KeyValue(CompiledKeyValue),
    /// YARA 规则在核心里不匹配，只收集源码交给 worker（D92）。
    Yara(Box<str>),
}

/// 属性值的来源：静态值，或某个命名捕获组在本次命中里匹配到的文本。
/// 键值规则的捕获组先在值的正则里找，找不到再到键路径的正则里找。
#[derive(Debug, Clone)]
pub(crate) enum AttributeSource {
    Static(String),
    Group {
        value: Option<usize>,
        key: Option<usize>,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct CompiledAttribute {
    pub name: String,
    pub source: AttributeSource,
}

#[derive(Debug, Clone)]
pub(crate) struct CompiledNested {
    pub entity_type: EntityType,
    /// 主正则里的捕获组下标。
    pub group: usize,
    /// 属性 `nested_rel` 的取值。
    pub nested_rel: &'static str,
    pub attributes: Vec<CompiledAttribute>,
}

/// 上下文：必需词与加权词共用的自动机。模式 `0..required` 是必需词，`required..` 是加权词；
/// 自动机按 ASCII 大小写不敏感匹配，所以上下文词不分大小写。
#[derive(Clone)]
pub(crate) struct CompiledContext {
    pub ac: AhoCorasick,
    pub required: usize,
    pub window: usize,
    pub weight: f32,
}

impl CompiledContext {
    /// 编译规则包里的上下文。一并返回自动机的模式：必需词在前，加权词在后，都已转小写。
    pub fn new(context: &ContextBoost) -> (Self, Vec<String>) {
        let clean = |words: &[String]| -> Vec<String> {
            words
                .iter()
                .map(|word| word.trim().to_lowercase())
                .filter(|word| !word.is_empty())
                .collect()
        };
        let mut patterns = clean(&context.required);
        let required = patterns.len();
        patterns.extend(clean(&context.keywords));
        let ac = AhoCorasick::builder()
            .match_kind(aho_corasick::MatchKind::LeftmostFirst)
            .ascii_case_insensitive(true)
            .build(&patterns)
            .unwrap_or_else(|error| panic!("上下文词建自动机失败：{error}"));
        let compiled = Self {
            ac,
            required,
            window: context.window as usize,
            weight: context.weight as f32,
        };
        (compiled, patterns)
    }

    /// `text` 的一段里的必需词，按先后给出它们在 `text` 里的位置。
    pub fn words<'a>(
        &'a self,
        text: &'a str,
        range: Range<usize>,
    ) -> impl Iterator<Item = Range<usize>> + 'a {
        let from = range.start;
        self.ac
            .find_iter(&text[range])
            .filter(|hit| hit.pattern().as_usize() < self.required)
            .map(move |hit| from + hit.start()..from + hit.end())
    }

    /// 必需词都不在命中所在行里时，窗口内离命中最近的那一行里的必需词；一样近取上一行。
    /// 窗口与 [`Self::check`] 相同，命中自身不算。命中跨行时，它的起、止两行都算所在行。
    pub fn beside(&self, text: &str, hit: Range<usize>) -> Option<Range<usize>> {
        const BREAKS: [char; 2] = ['\n', '\r'];
        let value = text.get(hit.clone())?;
        let Range { start, end } = hit;
        // 命中自己以换行开头或结尾时，紧挨着的已经是相邻行。
        let line_start = if value.starts_with(BREAKS) {
            start
        } else {
            text[..start].rfind(BREAKS).map_or(0, |at| at + 1)
        };
        let line_end = if value.ends_with(BREAKS) {
            end
        } else {
            text[end..].find(BREAKS).map_or(text.len(), |at| end + at)
        };
        let mut own = self
            .words(text, line_start..start)
            .chain(self.words(text, end..line_end));
        if own.next().is_some() {
            return None;
        }
        let lo = super::util::floor_char_boundary(text, start.saturating_sub(self.window));
        let hi = super::util::ceil_char_boundary(text, (end + self.window).min(text.len()));
        let above = self.words(text, lo.min(line_start)..line_start).last();
        let below = self.words(text, line_end..hi.max(line_end)).next();
        let lines = |range: Range<usize>| {
            let text = &text[range];
            text.matches(BREAKS).count() - text.matches("\r\n").count()
        };
        match (above, below) {
            (Some(above), Some(below)) => {
                if lines(above.end..start) <= lines(end..below.start) {
                    Some(above)
                } else {
                    Some(below)
                }
            }
            (above, below) => above.or(below),
        }
    }

    /// 命中（`start..end`，在 `text` 里的偏移）前后 `window` 字节内必需词是否满足、有没有加权词。
    /// 规则没有写必需词时第一项恒为真（只有加权词的上下文不拦命中）。
    /// 命中自身不算窗口，窗口不越过 `limit`（本块自己的文本末尾）。
    pub fn check(&self, text: &str, start: usize, end: usize, limit: usize) -> (bool, bool) {
        let start = super::util::floor_char_boundary(text, start);
        let end = super::util::ceil_char_boundary(text, end);
        let lo = super::util::floor_char_boundary(text, start.saturating_sub(self.window));
        let hi = super::util::ceil_char_boundary(text, (end + self.window).min(limit));
        let mut required = self.required == 0;
        let mut keyword = false;
        for window in [&text[lo..start], &text[end.min(hi)..hi]] {
            for hit in self.ac.find_iter(window) {
                if hit.pattern().as_usize() < self.required {
                    required = true;
                } else {
                    keyword = true;
                }
            }
        }
        (required, keyword)
    }
}

/// 规则的门控：`Literals` 里的模式只要有一个在块里出现，这条规则才需要跑；`None` 是没有可用的字面量。
#[derive(Debug, Clone)]
pub(crate) enum RuleGate {
    None,
    Literals,
}

pub(crate) struct CompiledRule {
    pub index: usize,
    /// `<包 ID>/<规则 ID>`；词典合成的规则是 `dict/<词典 ID>`。
    pub reference: String,
    pub pack_version: String,
    pub produces: Option<EntityType>,
    pub tags: Vec<String>,
    pub matcher: Matcher,
    pub validators: Vec<Validator>,
    pub context: Option<CompiledContext>,
    pub attributes: Vec<CompiledAttribute>,
    pub nested: Vec<CompiledNested>,
    pub bind_siblings: Vec<SiblingBinding>,
    pub describes: Option<DescriptionGroups>,
    pub exclude: Vec<Regex>,
    /// 规则声明的基础置信度（缺省 0.5）。
    pub confidence: f32,
    pub max_len: usize,
    /// 抽取值的香农熵下限（bit/字符）；None 不检查。
    pub min_entropy: Option<f64>,
    /// 现在是否参与抽取（包没被停用、规则没被停用、自身 `enabled`）。
    pub enabled: bool,
    /// 规则的静态属性里有 `partial = "true"`。
    pub declares_partial: bool,
    pub gate: RuleGate,
    /// 正样例与负样例（样例执行用）。
    pub examples: Examples,
}

pub(crate) struct DescriptionGroups {
    pub target: usize,
    pub class: usize,
    pub purpose: Option<usize>,
}

impl CompiledRule {
    /// 加权之前的置信度：基础值，没有校验器时减 0.1。
    pub fn base_confidence(&self) -> f32 {
        if self.validators.is_empty() {
            (self.confidence - NO_VALIDATOR_PENALTY).max(0.0)
        } else {
            self.confidence
        }
    }

    /// 这条正则规则的每次命中只用到整条命中的区间：抽取值组就是整条命中，没有嵌套，属性不从捕获组取值。
    /// 这时不解捕获组（`find_iter` 而不是 `captures_iter`）。
    pub fn whole_value_only(&self) -> bool {
        match &self.matcher {
            Matcher::Regex(regex) => {
                regex.whole_value
                    && self.nested.is_empty()
                    && self.describes.is_none()
                    && !self.attributes.iter().any(|attribute| {
                        matches!(
                            &attribute.source,
                            AttributeSource::Group { value: Some(_), .. }
                        )
                    })
            }
            _ => false,
        }
    }

    /// 在块的正文上逐块扫描的匹配器（正则与关键词）；键值规则只看键，YARA 不在核心里跑。
    pub fn scans_text(&self) -> bool {
        matches!(self.matcher, Matcher::Regex(_) | Matcher::Keywords(_))
    }

    /// 命中后只给文档打标签（没有 `produces`）。
    pub fn tag_only(&self) -> bool {
        self.produces.is_none()
    }
}

/// 取命名捕获组的下标。
pub(crate) fn capture_index(regex: &Regex, name: &str) -> Option<usize> {
    regex.group_info().to_index(PatternID::ZERO, name)
}

/// 一次命中里的某个捕获组（整个匹配是第 0 组）：这个组没有参加时是 `None`。
pub(crate) fn capture(captures: &Captures, group: usize) -> Option<Match> {
    let span = if group == 0 {
        captures.get_match()?.span()
    } else {
        captures.get_group(group)?
    };
    Some(Match::new(PatternID::ZERO, span))
}

/// 对 `text` 找第一次带捕获组的命中：对上时给出捕获（区间相对 `text`，取文本用 [`capture_text`]）。
pub(crate) fn first_captures(regex: &Regex, text: &str) -> Option<Captures> {
    let mut captures = regex.create_captures();
    regex.captures(Input::new(text), &mut captures);
    captures.is_match().then_some(captures)
}

/// 捕获组匹配到的文本（这个组没有参加时是 `None`）。`regex-automata` 的捕获只给区间，文本由调用方给。
pub(crate) fn capture_text<'h>(
    captures: &Captures,
    group: usize,
    text: &'h str,
) -> Option<&'h str> {
    let found = capture(captures, group)?;
    Some(&text[found.start()..found.end()])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context(required: &[&str], keywords: &[&str], window: usize) -> CompiledContext {
        let mut patterns: Vec<String> = required.iter().map(|p| p.to_lowercase()).collect();
        patterns.extend(keywords.iter().map(|p| p.to_lowercase()));
        CompiledContext {
            ac: AhoCorasick::builder()
                .ascii_case_insensitive(true)
                .build(&patterns)
                .expect("自动机"),
            required: required.len(),
            window,
            weight: 0.2,
        }
    }

    #[test]
    fn ext_002_required_word_beside_the_line_of_the_hit() {
        let ctx = context(&["口令", "Password"], &["交接"], 60);
        let beside = |text: &str| {
            let start = text.find("Fic1").expect("命中");
            ctx.beside(text, start..start + 4)
                .map(|at| (at.start, text[at].to_string()))
        };
        // 本行有必需词就不看别的行；加权词不算。
        assert_eq!(beside("口令\n口令 Fic1"), None);
        assert_eq!(beside("口令\nFic1 password"), None);
        assert_eq!(beside("交接\nFic1\n交接"), None);
        assert_eq!(beside("口令\n交接 Fic1"), Some((0, "口令".into())));
        // 取近的一行；一样近取上一行；同一行里取靠近命中的。
        assert_eq!(
            beside("口令\n\nFic1\npassword"),
            Some((13, "password".into()))
        );
        assert_eq!(beside("口令\r\nFic1\r\npassword"), Some((0, "口令".into())));
        assert_eq!(beside("甲\n口令 口令\nFic1"), Some((11, "口令".into())));
        assert_eq!(beside("Fic1\n甲\n口令 口令"), Some((9, "口令".into())));
        // 窗口外的不算，和匹配时一样。
        let far = format!("口令{}\nFic1", "x".repeat(60));
        assert_eq!(beside(&far), None);
        assert_eq!(ctx.check(&far, 67, 71, far.len()), (false, false));
        // 命中自己带着换行，或者区间不合正文。
        assert_eq!(ctx.beside("口令\nFic1", 6..11), Some(0..6));
        assert_eq!(ctx.beside("口令", 1..3), None);
    }

    #[test]
    fn ext_002_context_window_is_in_bytes_and_case_insensitive() {
        let text = "DataSource 配置：url=jdbc:mysql://192.0.2.5/db 用户 root 口令 Abc12345";
        let start = text.find("Abc12345").expect("口令");
        assert_eq!(start, 69);
        let end = start + 8;
        // 前面 50 字节内有 jdbc（不分大小写），窗口内有 root。
        let ctx = context(&["jdbc", "数据库"], &["root"], 50);
        assert_eq!(ctx.check(text, start, end, text.len()), (true, true));
        let ctx = context(&["数据库"], &[], 50);
        assert_eq!(ctx.check(text, start, end, text.len()), (false, false));
        // 窗口按字节算，落在字符边界上。
        let ctx = context(&["jdbc"], &[], 8);
        assert_eq!(ctx.check(text, start, end, text.len()), (false, false));
        // 命中自身不算窗口。
        let ctx = context(&[], &["Abc12345"], 0);
        assert_eq!(ctx.check(text, start, end, text.len()), (true, false));
        // 没有必需词、只有加权词：不拦命中，窗口内有加权词时加权。
        let ctx = context(&[], &["口令"], 6);
        assert_eq!(ctx.check(text, start, end, text.len()), (true, true));
        let ctx = context(&[], &["不存在"], 6);
        assert_eq!(ctx.check(text, start, end, text.len()), (true, false));
        // 窗口不越过本块的末尾；区间落在字符边界上（不是的先夹到边界）。
        let ctx = context(&["其后"], &[], 100);
        assert_eq!(ctx.check("命中其后", 0, 6, 6), (false, false));
        assert_eq!(ctx.check("命中其后", 0, 6, 12), (true, false));
        assert_eq!(
            ctx.check("命中其后", 0, 2, 12),
            (true, false),
            "不是字符边界的终点先夹到边界"
        );
        let ctx = context(&["命中"], &[], 100);
        assert_eq!(
            ctx.check("命中其后", 6, 12, 12),
            (true, false),
            "命中之前的窗口"
        );
    }

    fn assert_regex_config(regex: &Regex, size: usize, cache: usize) {
        let config = regex.get_config();
        let default = meta::Config::new();
        assert_eq!(config.get_nfa_size_limit(), Some(size));
        assert_eq!(config.get_hybrid_cache_capacity(), cache);
        // regex crate 不覆盖完全 DFA 的两项限额。
        assert_eq!(config.get_dfa_size_limit(), default.get_dfa_size_limit());
        assert_eq!(config.get_dfa_state_limit(), default.get_dfa_state_limit());
    }

    fn assert_match_spans(expected: &regex::Regex, built: &Regex, text: &str, input: usize) {
        let expected_spans: Vec<_> = expected.find_iter(text).map(|hit| hit.range()).collect();
        let spans: Vec<_> = built
            .find_iter(text)
            .map(|hit| hit.start()..hit.end())
            .collect();
        assert_eq!(spans, expected_spans, "输入 {input} 的命中区间");

        let expected_groups: Vec<_> = expected
            .captures_iter(text)
            .map(|caps| {
                (0..caps.len())
                    .map(|group| caps.get(group).map(|hit| hit.range()))
                    .collect::<Vec<_>>()
            })
            .collect();
        let groups: Vec<_> = built
            .captures_iter(text)
            .map(|caps| {
                (0..caps.group_len())
                    .map(|group| caps.get_group(group).map(|span| span.start..span.end))
                    .collect::<Vec<_>>()
            })
            .collect();
        assert_eq!(groups, expected_groups, "输入 {input} 的捕获区间");
    }

    #[test]
    fn ext_004_build_from_hir_matches_the_regex_crate() {
        use crate::pack::parse_pattern;

        let cases: &[(&str, &[&str])] = &[
            (
                r"(?-u:\b)(?:[0-9]{1,3}\.){3}[0-9]{1,3}(?-u:\b)",
                &["见 192.0.2.55 与 198.51.100.1", "没有地址"],
            ),
            (
                r"(?i)(?P<kind>tag)(?:-(?P<suffix>[a-z]{2,4}))?",
                &["见 TAG-abc 与 tag", "other"],
            ),
            (
                r"^(?P<value>[^ \t\r\n][^\r\n]{1,511})$",
                &["甲乙 123", " a b"],
            ),
            (
                r"host\.example|host\.example\.net",
                &["见 host.example.net 与 host.example"],
            ),
            (r"(?P<letter>a)?", &["汉a字", "", "aa"]),
            (r"\p{Han}{2,8}", &["汉字汉字 汉字 abc"]),
        ];
        for (case, &(pattern, texts)) in cases.iter().enumerate() {
            let user = LoadLimits::USER;
            let parsed = parse_pattern(pattern, user.nest_limit).expect("测试正则可以解析");
            let reference = |size, cache| {
                regex::RegexBuilder::new(pattern)
                    .size_limit(size)
                    .dfa_size_limit(cache)
                    .nest_limit(user.nest_limit)
                    .build()
            };
            // 用 regex crate 二分出精确的 NFA 门槛；纯字面量若不建 NFA，门槛就是 0。
            let mut threshold = 0;
            if reference(0, user.dfa_size_limit).is_err() {
                let mut rejected = 0;
                let mut accepted = REGEX_NFA_SIZE_LIMIT;
                assert!(reference(accepted, user.dfa_size_limit).is_ok());
                while accepted - rejected > 1 {
                    let middle = rejected + (accepted - rejected) / 2;
                    if reference(middle, user.dfa_size_limit).is_ok() {
                        accepted = middle;
                    } else {
                        rejected = middle;
                    }
                }
                threshold = accepted;
            }
            for size in [
                threshold.saturating_sub(1),
                threshold,
                threshold + 1,
                user.regex_size_limit,
                LoadLimits::BUILTIN.regex_size_limit,
            ] {
                for cache in [
                    64 << 10,
                    user.dfa_size_limit,
                    LoadLimits::BUILTIN.dfa_size_limit,
                ] {
                    let expected = reference(size, cache);
                    let built = build_from_hir(
                        &parsed.hir,
                        &LoadLimits {
                            regex_size_limit: size,
                            dfa_size_limit: cache,
                            ..user
                        },
                    );
                    assert_eq!(expected.is_ok(), size >= threshold);
                    assert_eq!(
                        built.is_ok(),
                        expected.is_ok(),
                        "正则 {case}：size_limit {size}、缓存 {cache}"
                    );
                    let (Ok(expected), Ok(built)) = (expected, built) else {
                        continue;
                    };
                    assert_regex_config(&built, size, cache);
                    for (input, text) in texts.iter().enumerate() {
                        assert_match_spans(&expected, &built, text, input);
                    }
                }
            }
        }

        // 内置包的示例值正则用 Regex::new 的缺省，而不是规则正则的限额。
        let built = build_like_regex_new(r"[0-9a-f]{32}").expect("编译");
        assert_regex_config(&built, 10 << 20, 2 << 20);
        let too_big = r"(?:[0-9a-f]{2000}){200}";
        assert!(matches!(
            build_like_regex_new(too_big),
            Err(BuildError::TooBig)
        ));
        assert!(matches!(
            regex::Regex::new(too_big),
            Err(regex::Error::CompiledTooBig(_))
        ));
    }
}
