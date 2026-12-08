//! 编译好的一条规则与它的匹配器（正则、关键词、键值、YARA）。
//!
//! 这里的类型都是会话在逐块匹配时直接用的：捕获组的名字在加载时已经换成下标，属性值已经分成
//! “静态值”与“取自某个捕获组”两种，门控字面量已经登记进门控自动机（[`super::gate`]）。

use aho_corasick::AhoCorasick;
use clairmap_contracts::ontology::{AttributePair, EntityType};
use clairmap_contracts::rule_cmd::PackIssueCode;
use clairmap_contracts::rulepack::{Examples, SiblingBinding, Validator};
use regex_automata::meta;
use regex_automata::util::captures::Captures;
use regex_automata::util::primitives::PatternID;
use regex_automata::util::syntax;
use regex_automata::{Input, Match, MatchKind};

use crate::pack::LoadLimits;

/// 规则正则的编译结果：`regex-automata` 的 meta 引擎。`regex` crate 的 `Regex` 内部就是它，编译选项在
/// [`super::compile`] 里按 `regex` 的缺省逐项对齐，所以匹配语义与匹配速度都不变；选它是因为它能从已经解析好的 HIR
/// 编译（一条正则只解析一次，[`crate::pack::parse_pattern`]），并能报出编译结果占的内存（用户包的预算，[`Regex::memory_usage`]）。
///
/// [`Regex::memory_usage`]: regex_automata::meta::Regex::memory_usage
pub(crate) type Regex = regex_automata::meta::Regex;

/// `regex` crate 给 meta 引擎的缺省里，惰性 DFA 缓存的上限不是 meta 自己的缺省：对齐它，匹配时的内存行为才不变。
const HYBRID_CACHE_CAPACITY: usize = 2 << 20;

/// 与 `regex` crate 相同的 meta 引擎构建器：匹配语义（最左优先、空匹配不拆 UTF-8 序列）、UTF-8 模式与缓存上限都对齐，
/// 各项限额由调用方给。
fn meta_builder() -> meta::Builder {
    let mut builder = meta::Builder::new();
    builder
        .configure(
            meta::Config::new()
                .match_kind(MatchKind::LeftmostFirst)
                .utf8_empty(true)
                .hybrid_cache_capacity(HYBRID_CACHE_CAPACITY),
        )
        .syntax(syntax::Config::new().utf8(true));
    builder
}

/// 正则没编成：超过单条的限额（`size_limit` / `dfa_size_limit`），或是别的原因。只留调用方要的这一点信息，
/// 不把引擎的错误（很大，还带着格式的消息）往下传。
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

/// 按限额从解析好的 HIR 建正则：与 `regex::RegexBuilder::new(pattern).size_limit(..).dfa_size_limit(..).nest_limit(..)`
/// 逐项一致（嵌套深度在解析时查过，这里从 HIR 建，不再解析）。
pub(crate) fn build_from_hir(
    hir: &regex_syntax::hir::Hir,
    limits: &LoadLimits,
) -> Result<Regex, BuildError> {
    meta_builder()
        .configure(
            meta::Config::new()
                .nfa_size_limit(Some(limits.regex_size_limit))
                .dfa_size_limit(Some(limits.dfa_size_limit)),
        )
        .build_from_hir(hir)
        .map_err(|error| BuildError::from_meta(&error))
}

/// 与 `regex::Regex::new(pattern)` 逐项一致（`regex` 的缺省：单个 NFA 至多 10 MiB、嵌套深度至多 250）：
/// 给内置包的示例值正则用，内置包不受用户包的限额与预算约束。
pub(crate) fn build_like_regex_new(pattern: &str) -> Result<Regex, BuildError> {
    meta_builder()
        .configure(meta::Config::new().nfa_size_limit(Some(10 << 20)))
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
pub(crate) struct CompiledContext {
    pub ac: AhoCorasick,
    pub required: usize,
    pub window: usize,
    pub weight: f32,
}

impl CompiledContext {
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
    pub exclude: Vec<Regex>,
    /// 规则声明的基础置信度（缺省 0.5）。
    pub confidence: f32,
    pub max_len: usize,
    /// 现在是否参与抽取（包没被停用、规则没被停用、自身 `enabled`）。
    pub enabled: bool,
    /// 规则的静态属性里有 `partial = "true"`。
    pub declares_partial: bool,
    pub gate: RuleGate,
    /// 正样例与负样例（样例执行用）。
    pub examples: Examples,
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
}
