//! 规则集编译与逐块匹配（ADR-0039 D91、D93、D96、D98、D101；由 s8-a2 实现）。
//!
//! [`compile`] 把规则包、停用清单、词典、平台注册表与词表编译成 [`Ruleset`]（字面量门控 + Aho-Corasick + 正则 + 键值匹配）；
//! [`Ruleset::begin`] 开一个文档的抽取会话，[`ExtractSession::feed`] 逐块喂入 IR，
//! [`ExtractSession::finish`] 产出候选提及、文档标签与统计。
//!
//! # 模块
//!
//! - [`compile`]：加载时检查与编译（规则 → 编译好的规则、门控自动机、示例值、规则集指纹）；
//! - [`matching`]：一个近邻单元里的规则匹配（门控两遍、拼接、草稿）；
//! - [`draft`]：草稿的收尾（近邻作用域、裸端口绑定、降噪、掩码、规范化、置信度、去重）；
//! - [`session`]：会话（缓冲单元、外部引用、文档标签、预算）；
//! - [`qr`]：`qr_code` 块内容的键值拆分（WIFI、MECARD、vCard、otpauth），拆出的键值对走键值匹配器（D98 第 6 点）；
//! - [`rule`]、[`gate`]、[`normalize`]、[`examples`]、[`fingerprint`]、[`util`]：编译产物与工具。
//!
//! # 作者要知道的写法约束（内置包与用户包一样）
//!
//! - 正则按 ASCII 写法（裁决 V2）：词边界写 `(?-u:\b)`，数字 `[0-9]`，空白 `[ \t]` 或 `(?-u:\s)`；
//!   Unicode 的 `\b` 不加载，Unicode 的 `\d \w \s` 与不带上界的 `.*` / `.+` 内置包是错误、用户包是告警；
//! - 抽不出必需字面量（长度 ≥ 3 的有限集合）的规则不进门控，每个块都要跑，`LoadReport::ungated_rules` 列出它们；
//! - 上下文窗口按字节、只在本块内取（`key_value` 块把键路径算在前面），命中自身不算窗口，上下文词不分 ASCII 大小写；
//! - 相邻拼接只发生在同一父块下相邻的 `paragraph` / `text_line` / `code` 块之间，接上下一块开头至多 `max_len` 字节；
//! - 关键词规则的词条先做全半角归一，最左最长（模式按长度降序排好后用 `LeftmostFirst`），`whole_word` 按 ASCII 字母数字与下划线判断。

pub mod arbitration;
mod common_forms;
mod compile;
pub mod confidence;
mod draft;
mod examples;
pub(crate) mod fingerprint;
mod gate;
pub(crate) mod matching;
mod normalize;
mod prefilter;
mod prose;
pub(crate) mod qr;
mod required;
pub(crate) mod rule;
pub(crate) mod session;
mod structure;
pub mod support;
mod util;
pub mod xref;

use std::collections::{BTreeSet, HashSet};
use std::sync::Arc;
use std::time::Instant;

use clairmap_contracts::common::Span;
use clairmap_contracts::dictionary::{Dictionary, PlatformRegistry, Vocabulary};
use clairmap_contracts::ir::{BlockKind, ExternalRefKind, HiddenReason, Locator, TextOrigin};
use clairmap_contracts::ontology::{AttributePair, EntityType, MentionPart};
use clairmap_contracts::rule_cmd::{RuleHit, SampleReport};
use clairmap_contracts::rulepack::{RelaxLevel, RulePack};

use crate::pack::{LoadLimits, LoadReport, PackOrigin};

use examples::ExampleRanges;
use gate::Gate;
pub use matching::password_assignment::UNQUOTED_PASSWORD_RULE;
pub use required::RequiredWords;
use rule::CompiledRule;
pub use session::ExtractSession;

/// 外部引用提及记的规则引用：它不来自规则。
pub(crate) const EXTERNAL_REF_RULE: &str = "ir/external_ref";

/// 编译规则集的输入。
pub struct RulesetInput<'a> {
    /// 启用的规则包（已解析）与各自的来源。
    pub packs: Vec<(RulePack, PackOrigin)>,
    /// 停用的包与规则（整包 ID 或 `<包 ID>/<规则 ID>`；词典合成的规则是 `dict/<词典 ID>`）。
    pub disabled: &'a BTreeSet<String>,
    /// 启用的词典（内置 + 全局 + 项目，同一 ID 版本高者生效）。
    pub dictionaries: Vec<Dictionary>,
    /// 平台注册表；没有时为空。
    pub registry: Option<PlatformRegistry>,
    /// 属性词表。
    pub vocabulary: &'a Vocabulary,
    /// 用户包的限额（内置包用 [`LoadLimits::BUILTIN`]）。
    pub limits_user: LoadLimits,
}

/// 编译好的规则集（会话直接用的内部形态）。
pub(crate) struct Compiled {
    pub(crate) level: RelaxLevel,
    pub(crate) rules: Vec<CompiledRule>,
    pub(crate) packs: Vec<PackInfo>,
    /// 门控自动机；一条规则都没有字面量时是空的。
    pub(crate) gate: Option<Gate>,
    /// 没有门控、但推得出必需部分（`prefilter`）的正则规则：块里缺了必需部分的字节时跳过。顺序同 `always`。
    pub(crate) ungated_rules: Vec<usize>,
    /// 没有可用字面量、每个块都要跑的规则。
    pub(crate) always: Vec<usize>,
    /// 有字面量、只在字面量出现的块上跑的规则。
    pub(crate) gated: Vec<usize>,
    /// 键值规则。
    pub(crate) key_value: Vec<usize>,
    common_forms: Vec<(usize, common_forms::Form)>,
    pub(crate) examples: Arc<ExampleRanges>,
    pub(crate) yara_digest: Option<[u8; 32]>,
    pub(crate) yara: Vec<YaraRuleRef>,
    pub(crate) fingerprint: [u8; 32],
    /// 启用的正则规则里最大的 `max_len`（跨块匹配最多接这么多字节）。
    pub(crate) max_stitch: usize,
    /// 有逐块扫描的关键词规则：只有这时才需要全半角归一。
    pub(crate) has_keywords: bool,
    /// 词典索引与编译好的平台注册表（D97 第 1、4 点）：收尾草稿时加属性用；规范值与提及 ID 不读它。
    pub(crate) dicts: Arc<crate::dict::Dictionaries>,
}

impl Compiled {
    /// 规则的拼接长度：正则规则是它的 `max_len`，其他规则不拼接。
    pub(crate) fn stitch_len(&self, rule: usize) -> usize {
        match &self.rules[rule].matcher {
            rule::Matcher::Regex(_) => self.rules[rule].max_len,
            _ => 0,
        }
    }

    pub(crate) fn rule_by_reference(&self, reference: &str) -> Option<usize> {
        self.rules
            .iter()
            .position(|rule| rule.reference == reference)
    }

    pub(crate) fn pack(&self, id: &str) -> Option<&PackInfo> {
        self.packs.iter().find(|pack| pack.id == id)
    }
}

/// 一个包在编译结果里的条目。
pub(crate) struct PackInfo {
    pub id: String,
    /// 规则下标。
    pub rules: Vec<usize>,
}

/// 编译好的规则集。
pub struct Ruleset {
    compiled: Compiled,
    relaxed: Vec<Compiled>,
    fingerprint: [u8; 32],
}

/// 按 L0 编译严格规则集。有问题的规则跳过那一条，冒用保留前缀的包整包跳过，问题记进报告。
pub fn compile(input: RulesetInput<'_>) -> (Ruleset, LoadReport) {
    compile_with_level(input, RelaxLevel::L0)
}

/// 编译到指定放宽上限（D122）。各级独立编译和限额；返回的报告覆盖所有选中的级别。
pub fn compile_with_level(input: RulesetInput<'_>, max_level: RelaxLevel) -> (Ruleset, LoadReport) {
    compile_with_policy(input, max_level, false)
}

/// 核心默认也收集宽窗口口令候选；普通规则调用保持原有 L0。
pub fn compile_with_contextual_passwords(
    input: RulesetInput<'_>,
    max_level: RelaxLevel,
) -> (Ruleset, LoadReport) {
    compile_with_policy(input, max_level, true)
}

fn compile_with_policy(
    input: RulesetInput<'_>,
    max_level: RelaxLevel,
    contextual: bool,
) -> (Ruleset, LoadReport) {
    let (compiled, mut report) = compile::compile_layer(&input, RelaxLevel::L0, None);
    let mut relaxed = Vec::new();
    for level in [RelaxLevel::L1, RelaxLevel::L2] {
        if level > max_level && !(contextual && level == RelaxLevel::L1) {
            break;
        }
        let (layer, issues) = compile::compile_layer(&input, level, Some(&compiled));
        report.errors.extend(issues.errors);
        report.warnings.extend(issues.warnings);
        report.ungated_rules.extend(issues.ungated_rules);
        relaxed.push(layer);
    }
    if !relaxed.is_empty() {
        report.ungated_rules.sort();
    }
    let fingerprint = if contextual && max_level == RelaxLevel::L0 {
        fingerprint::contextual_passwords(&compiled, &relaxed[0])
    } else {
        fingerprint::with_relax_level(&compiled, &relaxed, max_level)
    };
    (
        Ruleset {
            compiled,
            relaxed,
            fingerprint,
        },
        report,
    )
}

impl Ruleset {
    /// 生效的词典（匹配键索引）与编译好的平台注册表：合并建议（切片 9）经 [`crate::dict::match_keys`] 用它，
    /// 规范值与提及 ID 的计算不读它（D97 第 4 点）。
    pub fn dictionaries(&self) -> &crate::dict::Dictionaries {
        &self.compiled.dicts
    }

    /// 规则集指纹：SHA-256 覆盖按固定顺序排列的组成清单（引擎版本与修订、`CANON_VERSION`、`ONTOLOGY_REVISION`、
    /// 启用的规则包的 ID / 版本 / 结构摘要、生效的停用项、词典与注册表与词表的 ID / 版本 / 摘要），
    /// 非 L0 时额外覆盖放宽上限及各放宽层摘要；格式见 [`fingerprint`]。
    pub fn fingerprint(&self) -> [u8; 32] {
        self.fingerprint
    }

    /// 开一个文档的严格抽取会话。不论编译级别始终只跑 L0，`budget` 是严格抽取的时限与候选上限。
    pub fn begin(&self, doc: DocInput, budget: Budget) -> ExtractSession<'_> {
        ExtractSession::new(&self.compiled, &doc.document_id, budget, None, false)
    }

    /// 开一个独立的放宽会话，L0 或没有启用的放宽规则时返回 `None`。
    /// 调用方应设有限的时限与候选数；它不占用严格会话的预算。
    pub fn begin_relaxed(&self, doc: DocInput, budget: Budget) -> Option<RelaxedSession<'_>> {
        let layers: Vec<_> = self
            .relaxed
            .iter()
            .filter(|layer| layer.rules.iter().any(|rule| rule.enabled))
            .map(|layer| {
                (
                    layer.level,
                    ExtractSession::new(layer, &doc.document_id, budget, None, false),
                )
            })
            .collect();
        (!layers.is_empty()).then_some(RelaxedSession { layers, budget })
    }

    /// 默认只为已有的宽窗口口令规则收集候选，其他放宽规则仍走 D122 的准入。
    pub fn begin_contextual_passwords(
        &self,
        doc: DocInput,
        budget: Budget,
    ) -> Option<RelaxedSession<'_>> {
        let layer = self
            .relaxed
            .iter()
            .find(|layer| layer.level == RelaxLevel::L1)?;
        let rules = layer.rules_of_target(CONTEXTUAL_PASSWORD_RULE);
        let mut only = vec![false; layer.rules.len()];
        for index in rules
            .into_iter()
            .filter(|&index| layer.rules[index].enabled)
        {
            only[index] = true;
        }
        only.iter().any(|&enabled| enabled).then(|| RelaxedSession {
            layers: vec![(
                RelaxLevel::L1,
                ExtractSession::new(layer, &doc.document_id, budget, Some(only), false),
            )],
            budget,
        })
    }

    /// 启用的 YARA 规则（按引用排序；核心按它组装 `task.yara`，D92 第 2 点）。
    pub fn yara_rules(&self) -> Vec<YaraRuleRef> {
        self.compiled.yara.clone()
    }

    /// YARA 规则集的摘要；没有启用的 YARA 规则时为 `None`（`ext_doc_state.yara_digest` 记它）。
    pub fn yara_digest(&self) -> Option<[u8; 32]> {
        self.compiled.yara_digest
    }

    /// 跑已选级别的样例：`target` 是包 ID 或 `<包 ID>/<规则 ID>`（词典合成的规则是 `dict/<词典 ID>`）。
    pub fn run_samples(&self, target: &str) -> SampleReport {
        let mut report = SampleReport::default();
        for layer in std::iter::once(&self.compiled).chain(&self.relaxed) {
            let result = crate::samples::run(layer, target);
            report.passed += result.passed;
            report.failed.extend(result.failed);
        }
        report
    }

    /// `rule test --text`：对一段文本跑 `target` 里的规则（一个块；文本像 `键 = 值` 而目标是键值规则时是 `key_value` 块）。
    pub fn test_text(&self, target: &str, text: &str) -> Vec<RuleHit> {
        let mut hits: Vec<_> = std::iter::once(&self.compiled)
            .chain(&self.relaxed)
            .flat_map(|layer| crate::samples::test_text(layer, target, text))
            .collect();
        hits.sort_by(|a, b| {
            a.span
                .start
                .cmp(&b.span.start)
                .then_with(|| a.rule.cmp(&b.rule))
        });
        hits
    }
}

impl Compiled {
    /// `target`（包 ID 或 `<包 ID>/<规则 ID>`）对应的规则下标，按编译顺序。
    pub(crate) fn rules_of_target(&self, target: &str) -> Vec<usize> {
        if let Some(rule) = self.rule_by_reference(target) {
            return vec![rule];
        }
        self.pack(target)
            .map(|pack| pack.rules.clone())
            .unwrap_or_default()
    }

    /// 只跑 `target` 里的规则的会话（样例与 `rule test`）：不看 `enabled`，不限候选数，没有时限。
    pub(crate) fn begin_filtered(&self, document_id: &str, target: &str) -> ExtractSession<'_> {
        let mut only = vec![false; self.rules.len()];
        for rule in self.rules_of_target(target) {
            only[rule] = true;
        }
        ExtractSession::new(
            self,
            document_id,
            Budget {
                deadline: None,
                max_mentions: u32::MAX,
            },
            Some(only),
            true,
        )
    }
}

/// 由 D173 口径准入的内置放宽规则。
pub const CONTEXTUAL_PASSWORD_RULE: &str = "clairmap.credential/cred.password-near-cn";

pub fn known_header(text: &str) -> bool {
    structure::known_header(text)
}

/// 规则按表头能给类型的列（物理列号），见 `structure::rule_typed_columns`。
pub fn rule_typed_columns(cells: &[(u32, u32, &str)]) -> std::collections::BTreeSet<u32> {
    structure::rule_typed_columns(cells)
}

pub fn access_header_type(text: &str) -> Option<clairmap_contracts::ontology::EntityType> {
    structure::access_header_type(text)
}

/// 一份文档的放宽会话。与严格会话独立，不接收外部引用、不产出文档标签。
pub struct RelaxedSession<'a> {
    layers: Vec<(RelaxLevel, ExtractSession<'a>)>,
    budget: Budget,
}

impl RelaxedSession<'_> {
    /// 喂与严格会话相同的一块。
    pub fn feed(&mut self, block: &BlockInput<'_>) -> Result<(), ExtractError> {
        for (_, session) in &mut self.layers {
            session.feed(block)?;
        }
        Ok(())
    }

    /// 结束放宽会话。按提及 ID 去重，原有严格提及优先、其次保留最低级别。
    /// 正文裸口令留到提交时与有效的历史判真仲裁。
    /// 严格结果若已截断，调用方应跳过放宽；放宽某级截断后，不再使用更高一级的结果。
    /// 超时则放宽结果整份舍弃；不会修改严格提及或其统计。
    pub fn finish(self, strict: &[CandidateMention]) -> Result<RelaxedExtraction, ExtractError> {
        let mut seen: HashSet<String> = strict
            .iter()
            .filter(|mention| mention.rule != UNQUOTED_PASSWORD_RULE)
            .map(|mention| mention.id.clone())
            .collect();
        let mut result = RelaxedExtraction::default();
        for (level, session) in self.layers {
            let layer = session.finish()?;
            result.truncated |= layer.truncated;
            for mention in layer.mentions {
                if self
                    .budget
                    .deadline
                    .is_some_and(|deadline| Instant::now() >= deadline)
                {
                    return Err(ExtractError::Timeout);
                }
                if seen.insert(mention.id.clone()) {
                    if result.candidates.len() == self.budget.max_mentions as usize {
                        result.truncated = true;
                        break;
                    }
                    result.candidates.push(RelaxedCandidate { mention, level });
                }
            }
            // 较低级没扫全时，高一级的候选不一定真需要这个级别。
            if result.truncated {
                break;
            }
        }
        Ok(result)
    }
}

/// 与严格抽取分开的待判断候选。任何一项都不是正式命中。
#[derive(Clone, Default, PartialEq)]
pub struct RelaxedExtraction {
    /// 每个提及 ID 只保留最低的放宽级别。
    pub candidates: Vec<RelaxedCandidate>,
    /// 放宽候选达到独立预算上限而截断。
    pub truncated: bool,
}

/// 一条待判断候选与使它出现的最低级别。不实现 `Debug`（LOG-004）。
#[derive(Clone, PartialEq)]
pub struct RelaxedCandidate {
    pub mention: CandidateMention,
    pub level: RelaxLevel,
}

/// 一个文档的输入。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocInput {
    /// 文档 ID（作用域不明时的 `?doc:<document_id>#` 前缀用，D95 第 4 点）。
    pub document_id: String,
}

/// 一份文档的预算（D101 第 4 点）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budget {
    /// 时限；块与块之间以及单元里每条规则之前检查，超时整份不提交（[`ExtractError::Timeout`]）。
    pub deadline: Option<Instant>,
    /// 候选提及数上限；到了就停、标截断、照常提交。
    pub max_mentions: u32,
}

/// 喂给会话的一块 IR。
///
/// 刻意不实现 `Debug`：块文本是资料内容（LOG-004）。
#[derive(Clone, Copy)]
pub struct BlockInput<'a> {
    /// 到达序号。
    pub seq: u32,
    /// 块 ID。
    pub block_id: &'a str,
    /// 父块的到达序号。
    pub parent_seq: Option<u32>,
    /// 块类型与属性。
    pub kind: &'a BlockKind,
    /// 块文本。
    pub text: &'a str,
    /// 定位。
    pub locator: &'a Locator,
    /// 隐藏原因。
    pub hidden: Option<HiddenReason>,
    /// 文本来源。
    pub origin: TextOrigin,
    /// OCR 置信度，0–1。
    pub confidence: Option<f32>,
}

/// 喂给会话的一条外部引用（解析器记录的 `prs_external_ref`，D98 第 6 点）。
///
/// 刻意不实现 `Debug`：目标是资料里的内容（LOG-004）。
#[derive(Clone, Copy)]
pub struct ExternalRefInput<'a> {
    /// 引用类型。
    pub kind: ExternalRefKind,
    /// 引用目标，原样记录、绝不访问。
    pub target: &'a str,
    /// 出现该引用的块的到达序号。
    pub block_seq: Option<u32>,
}

/// 一份文档的抽取结果。
///
/// 刻意不实现 `Debug`：候选提及带原文与规范值（LOG-004）。
#[derive(Clone, PartialEq)]
pub struct Extraction {
    /// 候选提及（已去重：同一区间同一类型只留一行）。
    pub mentions: Vec<CandidateMention>,
    /// 文档级标签。
    pub tags: Vec<DocTagHit>,
    /// 统计。
    pub stats: ExtractStats,
    /// 候选数达到上限而截断。
    pub truncated: bool,
}

/// 一条候选提及。
///
/// 刻意不实现 `Debug`（LOG-004）。
#[derive(Clone, PartialEq)]
pub struct CandidateMention {
    /// 提及 ID（[`crate::ids::mention_id`]）。
    pub id: String,
    /// 块 ID。
    pub block_id: String,
    /// 主区间。
    pub span: Span,
    /// 复合提及的附加区间。
    pub parts: Vec<MentionPart>,
    /// 实体类型。
    pub entity_type: EntityType,
    /// 原文。
    pub raw: String,
    /// 规范值；没有时为空。
    pub normalized: Option<String>,
    /// 规范值所用的规范化版本；`normalized` 为空时为空。
    pub canon_v: Option<u32>,
    /// 命中的规则（`<包 ID>/<规则 ID>`；外部引用是 `ir/external_ref`）。
    pub rule: String,
    /// 规则包版本。
    pub pack_version: String,
    /// 置信度，0–1。
    pub confidence: f32,
    /// 属性（含保留属性 `example`、`partial`、`unbound`）。
    pub attributes: Vec<AttributePair>,
    /// 账号描述只在内存里携带原文，提交时转成键。
    pub description: Option<Box<xref::AccountDescription>>,
    /// 示例值或占位符。
    pub example: bool,
    /// 掩码值。
    pub partial: bool,
    /// 裸端口（没有绑定到主机）。
    pub unbound: bool,
    /// 父提及 ID（嵌套提及）。
    pub parent: Option<String>,
}

/// 一个文档级标签。
#[derive(Clone, PartialEq, Eq)]
pub struct DocTagHit {
    /// 标签 ID（[`crate::ids::doc_tag_id`]）。
    pub id: String,
    /// 标签。
    pub tag: String,
    /// 命中的规则（`<包 ID>/<规则 ID>`；外部引用的标签没有规则）。
    pub rule: String,
    /// 规则包版本。
    pub pack_version: String,
}

/// 抽取过程的统计（D93 第 10 点的审计计数、D94 的 `ext_doc_state`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ExtractStats {
    /// 喂入的块数。
    pub blocks: u64,
    /// 喂入的文本字节数。
    pub bytes: u64,
    /// 匹配器产出的候选数（去重前）。
    pub candidates: u64,
    /// 被降噪压掉、不落库的候选数。
    pub suppressed: u64,
    /// 因超过 `max_len` 丢弃的候选数。
    pub dropped_oversize: u64,
    /// 因校验器不通过、不到熵值下限（`min_entropy`）或规范化失败丢弃的候选数。
    pub dropped_invalid: u64,
    /// 同一区间同一类型被多条规则命中而去重的数。
    pub duplicates: u64,
}

/// 抽取会话的失败。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtractError {
    /// 超过时限：整份不提交。
    Timeout,
    /// 内部错误。
    Internal,
}

/// 一条启用的 YARA 规则。
///
/// 刻意不实现 `Debug`：源码是规则内容（LOG-004）。
#[derive(Clone, PartialEq, Eq)]
pub struct YaraRuleRef {
    /// 全局引用：`<包 ID>/<规则 ID>`。
    pub reference: String,
    /// 规则包版本。
    pub pack_version: String,
    /// 规则包里声明的标签（核心按它生成 `ext_doc_tag`，不读 YARA 源码里的 tag）。
    pub tags: Vec<String>,
    /// 规则源码。
    pub source: String,
}

#[cfg(test)]
pub(crate) mod test_support {
    //! 单元测试用的规则包与词表。

    use std::collections::BTreeSet;

    use clairmap_contracts::dictionary::Vocabulary;

    use super::{Ruleset, RulesetInput, compile};
    use crate::pack::{LoadLimits, LoadReport, PackOrigin, parse_pack};

    pub(crate) fn vocabulary() -> Vocabulary {
        toml::from_str(include_str!("../../data/vocab.toml")).expect("词表可以解析")
    }

    /// 用用户包的限额解析一个规则包。
    pub(crate) fn pack(text: &str) -> clairmap_contracts::rulepack::RulePack {
        parse_pack(text, &LoadLimits::USER).expect("规则包可以解析")
    }

    pub(crate) fn ruleset(
        packs: &[clairmap_contracts::rulepack::RulePack],
    ) -> (Ruleset, LoadReport) {
        compile(RulesetInput {
            packs: packs
                .iter()
                .cloned()
                .map(|pack| (pack, PackOrigin::Imported { signed: true }))
                .collect(),
            disabled: &BTreeSet::new(),
            dictionaries: Vec::new(),
            registry: None,
            vocabulary: &vocabulary(),
            limits_user: LoadLimits::USER,
        })
    }
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::ir::BlockKind;

    use super::session::UNIT_MAX_BLOCKS;
    use super::test_support::{pack, ruleset};
    use super::*;
    use crate::ENGINE_ID;

    #[test]
    fn ext_012_user_sibling_endpoint_warning_keeps_rule_running() {
        let pack = pack(
            r#"
format_version = 1
id = "user.invalid-binding"
name = "用户同级绑定"
version = "1.0.0"

[[rules]]
id = "password"
name = "口令"
category = "credential"
severity = "high"
produces = "credential"

[rules.matcher]
type = "key_value"
keys = ["password"]
value_pattern = '(?P<value>[^ \t\r\n][^\r\n]{1,63})'
value_group = "value"

[[rules.bind_siblings]]
key = "username"
type = "account"
relation = "part_of"

[[rules.bind_siblings]]
key = "url"
type = "url"
relation = "part_of"

[[rules.examples.positive]]
text = "password = Cedar#329"
expect = "Cedar#329"
expect_normalized = "Cedar#329"

[[rules.examples.negative]]
text = "password = ${DB_PASSWORD}"
"#,
        );
        let (ruleset, report) = ruleset(&[pack]);
        assert!(report.errors.is_empty(), "用户包不应因同级端点告警失败");
        assert_eq!(report.warnings.len(), 1);
        assert_eq!(
            serde_json::to_value(&report.warnings[0]).expect("告警可序列化"),
            serde_json::json!({
                "code": "schema",
                "rule": "password",
                "field": "rules[0].bind_siblings[1]"
            })
        );

        let mut session = ruleset.begin(
            DocInput {
                document_id: "doc_user_rule".into(),
            },
            Budget {
                deadline: None,
                max_mentions: 16,
            },
        );
        let locator = Locator::default();
        let password = BlockKind::KeyValue {
            key: "password".into(),
        };
        let username = BlockKind::KeyValue {
            key: "username".into(),
        };
        for (seq, kind, text) in [(0, &password, "Cedar#329"), (1, &username, "opsadmin")] {
            session
                .feed(&BlockInput {
                    seq,
                    block_id: if seq == 0 {
                        "blk_password"
                    } else {
                        "blk_username"
                    },
                    parent_seq: None,
                    kind,
                    text,
                    locator: &locator,
                    hidden: None,
                    origin: TextOrigin::Native,
                    confidence: None,
                })
                .expect("用户规则可以运行");
        }
        let extraction = session.finish().expect("结束用户规则会话");
        assert!(
            extraction
                .mentions
                .iter()
                .any(|mention| mention.entity_type == EntityType::Credential),
            "用户规则仍应产出口令提及"
        );
        assert!(
            extraction
                .mentions
                .iter()
                .any(|mention| mention.entity_type == EntityType::Account),
            "映射得上的账号同级绑定仍应产出账号提及"
        );
    }

    /// 候选数到上限之后，后面的块只计数、不再缓冲：缓冲不再随文档增长（内存有界），
    /// 块数与字节数照常统计，结果标 `truncated`。
    // REQ: EXT-001
    #[test]
    fn ext_001_after_truncation_blocks_are_counted_not_buffered() {
        let pack = pack(
            r#"
format_version = 1
id = "example.ip"
name = "ip"
version = "1.0.0"

[[rules]]
id = "ipv4"
name = "ipv4"
category = "network"
severity = "info"
produces = "ip"
[rules.matcher]
type = "regex"
pattern = "(?-u:\\b)(?:\\d{1,3}\\.){3}\\d{1,3}(?-u:\\b)"
[[rules.examples.positive]]
text = "192.0.2.1"
[[rules.examples.negative]]
text = "999.1.1.1"
"#,
        );
        let (ruleset, report) = ruleset(&[pack]);
        assert!(report.errors.is_empty(), "{report:?}");
        let mut session = ruleset.begin(
            DocInput {
                document_id: "doc_test".into(),
            },
            Budget {
                deadline: None,
                max_mentions: 2,
            },
        );
        let locator = Locator::default();
        let text = "192.0.2.1 192.0.2.2";
        let mut buffered_after_stop = None;
        for seq in 0..1000u32 {
            session
                .feed(&BlockInput {
                    seq,
                    block_id: "blk",
                    parent_seq: None,
                    kind: &BlockKind::Paragraph,
                    text,
                    locator: &locator,
                    hidden: None,
                    origin: TextOrigin::Native,
                    confidence: None,
                })
                .expect("喂块");
            if session.truncated && buffered_after_stop.is_none() {
                buffered_after_stop = Some(session.buffer.len());
            }
        }
        // 封口的单元（至多 256 块）加触发封口的那一块。
        let buffered = buffered_after_stop.expect("第一个单元就到上限");
        assert!(buffered <= UNIT_MAX_BLOCKS + 1, "截断时的缓冲：{buffered}");
        assert_eq!(session.buffer.len(), buffered, "截断后缓冲不再增长");
        let extraction = session.finish().expect("结束");
        assert!(extraction.truncated);
        assert_eq!(extraction.mentions.len(), 2);
        assert_eq!(extraction.mentions[0].raw, "192.0.2.1");
        assert_eq!(extraction.mentions[1].raw, "192.0.2.2");
        assert_eq!(extraction.stats.blocks, 1000);
        assert_eq!(extraction.stats.bytes, 19_000);
    }

    /// 换单元时处理上一单元可能压缩缓冲（丢掉已处理的前缀）：新单元必须记压缩之后的下标，
    /// 否则处理它时下标越界；压缩也不能丢块。这里把保留量调到 0，让每个单元结束时都压缩。
    // REQ: EXT-001
    #[test]
    fn ext_001_compaction_between_units_keeps_buffer_indices_valid() {
        let pack = pack(
            r#"
format_version = 1
id = "example.compact"
name = "compact"
version = "1.0.0"
[[rules]]
id = "ip"
name = "ip"
category = "network"
severity = "low"
produces = "ip"
[rules.matcher]
type = "regex"
pattern = "(?:[0-9]{1,3}[.]){3}[0-9]{1,3}"
[[rules]]
id = "port"
name = "port"
category = "network"
severity = "low"
produces = "service"
[rules.matcher]
type = "regex"
pattern = "^(?P<v>[0-9]{1,5})$"
value_group = "v"
"#,
        );
        let (ruleset, report) = ruleset(&[pack]);
        assert!(report.errors.is_empty(), "{:?}", report.errors);
        let mut session = ruleset.begin(
            DocInput {
                document_id: "doc_test".into(),
            },
            Budget {
                deadline: None,
                max_mentions: 10_000,
            },
        );
        session.set_retain_bytes(0);
        let locator = Locator::default();
        let cell = |row: u32, column: u32| BlockKind::TableCell {
            row,
            column,
            row_span: 1,
            col_span: 1,
        };
        // 段落单元 → 两行表格（每行一个单元）→ 段落单元：单元之间各压缩一次。
        let blocks = [
            ("b0", BlockKind::Paragraph, None, "192.0.2.1"),
            (
                "b1",
                BlockKind::Table {
                    rows: 2,
                    columns: 2,
                },
                None,
                "",
            ),
            ("b2", cell(0, 0), Some(1), "192.0.2.10"),
            ("b3", cell(0, 1), Some(1), "8080"),
            ("b4", cell(1, 0), Some(1), "192.0.2.11"),
            ("b5", cell(1, 1), Some(1), "8081"),
            ("b6", BlockKind::Paragraph, None, "192.0.2.2"),
        ];
        for (seq, (block_id, kind, parent_seq, text)) in blocks.iter().enumerate() {
            session
                .feed(&BlockInput {
                    seq: seq as u32,
                    block_id,
                    parent_seq: *parent_seq,
                    kind,
                    text,
                    locator: &locator,
                    hidden: None,
                    origin: TextOrigin::Native,
                    confidence: None,
                })
                .expect("喂块");
        }
        assert!(session.buffer.len() <= 2, "压缩后只剩没处理的块");
        let extraction = session.finish().expect("结束");
        let mut raws: Vec<&str> = extraction
            .mentions
            .iter()
            .filter(|mention| mention.entity_type == EntityType::Ip)
            .map(|mention| mention.raw.as_str())
            .collect();
        raws.sort_unstable();
        assert_eq!(raws, ["192.0.2.1", "192.0.2.10", "192.0.2.11", "192.0.2.2"]);
        let services = extraction
            .mentions
            .iter()
            .filter(|mention| mention.entity_type == EntityType::Service)
            .collect::<Vec<_>>();
        assert_eq!(services.len(), 4, "两行各一条 unbound、一条绑定后的");
        assert_eq!(
            services
                .iter()
                .filter(|mention| mention.unbound)
                .map(|mention| mention.normalized.as_deref())
                .collect::<Vec<_>>(),
            [
                Some("?doc:doc_test#8080/tcp"),
                Some("?doc:doc_test#8081/tcp")
            ]
        );
        let bound: Vec<Option<&str>> = services
            .iter()
            .filter(|mention| !mention.unbound)
            .map(|mention| mention.normalized.as_deref())
            .collect();
        assert_eq!(
            bound,
            [Some("192.0.2.10:8080/tcp"), Some("192.0.2.11:8081/tcp")]
        );
        assert_eq!(extraction.stats.blocks, 7);
    }

    // REQ: EXT-001
    #[test]
    fn ext_001_blocks_and_bytes_are_counted() {
        let pack = pack(
            r#"
format_version = 1
id = "example.count"
name = "count"
version = "1.0.0"
[[rules]]
id = "ip"
name = "ip"
category = "network"
severity = "low"
produces = "ip"
[rules.matcher]
type = "regex"
pattern = "(?:[0-9]{1,3}[.]){3}[0-9]{1,3}"
[[rules.examples.positive]]
text = "192.0.2.1"
[[rules.examples.negative]]
text = "none"
"#,
        );
        let (ruleset, _) = ruleset(&[pack]);
        let mut session = ruleset.begin(
            DocInput {
                document_id: "doc_1".into(),
            },
            Budget {
                deadline: None,
                max_mentions: 10,
            },
        );
        let locator = Locator::default();
        let feed = |session: &mut ExtractSession<'_>,
                    seq: u32,
                    block_id: &str,
                    kind: &BlockKind,
                    text: &str| {
            session.feed(&BlockInput {
                seq,
                block_id,
                parent_seq: None,
                kind,
                text,
                locator: &locator,
                hidden: None,
                origin: TextOrigin::Native,
                confidence: None,
            })
        };
        feed(&mut session, 0, "blk_1", &BlockKind::Paragraph, "192.0.2.1").expect("喂块");
        feed(
            &mut session,
            1,
            "blk_2",
            &BlockKind::Heading { level: 1 },
            "中文",
        )
        .expect("喂块");
        let extraction = session.finish().expect("结束");
        assert_eq!(extraction.stats.blocks, 2);
        assert_eq!(extraction.stats.bytes, 9 + 6);
        assert_eq!(extraction.mentions.len(), 1);
        assert_eq!(extraction.mentions[0].block_id, "blk_1");
        assert!(!extraction.truncated);
        assert_eq!(ENGINE_ID, "clairmap.rules");
    }

    /// 规则编译失败时撤回它已经登记进门控的字面量：排在最后的 32 条好规则之后一条 `exclude` 编译失败的规则，下标与
    /// 下一条规则相同（这里没有下一条），规则数正好是 32 的倍数。不撤回的话，块里出现它的字面量就写到门控位图之外。
    #[test]
    fn ext_004_failed_rule_withdraws_its_gate_literals() {
        let mut text = String::from(
            "format_version = 1\nid = \"example.withdraw\"\nname = \"withdraw\"\nversion = \"1.0.0\"\n",
        );
        for index in 0..32_u32 {
            text.push_str(&format!(
                "[[rules]]\nid = \"net{index}\"\nname = \"net {index}\"\ncategory = \"network\"\nseverity = \"low\"\nproduces = \"ip\"\n[rules.matcher]\ntype = \"regex\"\npattern = '10[.]{index}[.][0-9]{{1,3}}[.][0-9]{{1,3}}'\n"
            ));
        }
        // 排在最后的一条：`exclude` 的正则编译不过，整条规则跳过。
        text.push_str(
            "[[rules]]\nid = \"broken\"\nname = \"broken\"\ncategory = \"network\"\nseverity = \"low\"\nproduces = \"ip\"\nexclude = [\"(\"]\n[rules.matcher]\ntype = \"regex\"\npattern = '10[.]99[.][0-9]{1,3}[.][0-9]{1,3}'\n",
        );
        let (ruleset, report) = ruleset(&[pack(&text)]);
        assert!(
            report
                .errors
                .iter()
                .any(|issue| issue.rule.as_deref() == Some("broken")),
            "坏规则的错误照常报告"
        );
        assert_eq!(ruleset.compiled.rules.len(), 32);
        let mut session = ruleset.begin(
            DocInput {
                document_id: "doc_1".into(),
            },
            Budget {
                deadline: None,
                max_mentions: 10,
            },
        );
        let locator = Locator::default();
        // 块里带上坏规则的字面量：修复之前门控位图按 32 条规则建，这一位落在图外。
        session
            .feed(&BlockInput {
                seq: 0,
                block_id: "blk_1",
                parent_seq: None,
                kind: &BlockKind::Paragraph,
                text: "10.3.1.2 then 10.99.5.6 then 10.31.7.8",
                locator: &locator,
                hidden: None,
                origin: TextOrigin::Native,
                confidence: None,
            })
            .expect("喂块");
        let extraction = session.finish().expect("结束");
        let mut rules: Vec<&str> = extraction
            .mentions
            .iter()
            .map(|m| m.rule.as_str())
            .collect();
        rules.sort();
        assert_eq!(
            rules,
            ["example.withdraw/net3", "example.withdraw/net31"],
            "前面的规则照常命中，坏规则不产出"
        );
    }
}

/// 粗测吞吐用的规则：形态接近内置包（地址、域名、邮箱、URL、号码、令牌、密钥、路径、哈希），写法按裁决 V2。
#[cfg(test)]
pub(crate) const BENCH_RULES: &str = r#"
[[rules]]
id = "ipv4"
name = "ipv4"
category = "network"
severity = "low"
produces = "ip"
[rules.matcher]
type = "regex"
pattern = "(?-u:\\b)(?:[0-9]{1,3}[.]){3}[0-9]{1,3}(?-u:\\b)"
[[rules]]
id = "cidr"
name = "cidr"
category = "network"
severity = "low"
produces = "cidr"
[rules.matcher]
type = "regex"
pattern = "(?-u:\\b)(?:[0-9]{1,3}[.]){3}[0-9]{1,3}/[0-9]{1,2}(?-u:\\b)"
[[rules]]
id = "ipv6"
name = "ipv6"
category = "network"
severity = "low"
produces = "ip"
[rules.matcher]
type = "regex"
pattern = "(?-u:\\b)(?:[0-9A-Fa-f]{0,4}:){2,7}[0-9A-Fa-f]{0,4}(?-u:\\b)"
[[rules]]
id = "mac"
name = "mac"
category = "network"
severity = "low"
produces = "mac"
[rules.matcher]
type = "regex"
pattern = "(?-u:\\b)(?:[0-9A-Fa-f]{2}:){5}[0-9A-Fa-f]{2}(?-u:\\b)"
[[rules]]
id = "domain"
name = "domain"
category = "network"
severity = "low"
produces = "domain"
[rules.matcher]
type = "regex"
pattern = "(?-u:\\b)(?:[0-9A-Za-z-]+[.])+(?:com|net|org|cn|io|cloud|invalid|example)(?-u:\\b)"
[[rules]]
id = "email"
name = "email"
category = "identity"
severity = "medium"
produces = "email"
[rules.matcher]
type = "regex"
pattern = "(?-u:\\b)[0-9A-Za-z._%+-]+@(?:[0-9A-Za-z-]+[.])+[A-Za-z]{2,}(?-u:\\b)"
[[rules]]
id = "url"
name = "url"
category = "web"
severity = "low"
produces = "url"
[rules.matcher]
type = "regex"
pattern = "https?://[0-9A-Za-z.-]+(?::[0-9]{2,5})?(?:/[0-9A-Za-z._~%!$&'()*+,;=:@/-]*)?"
[[rules]]
id = "web_path"
name = "web_path"
category = "web"
severity = "low"
produces = "web_path"
[rules.matcher]
type = "regex"
pattern = "(?P<v>/(?:api|admin|login|v[0-9]+|static|upload)(?:/[0-9A-Za-z._~-]+){1,6})(?:[ ?#]|$)"
value_group = "v"
[rules.context]
required = ["url", "请求", "接口"]
window = 64
weight = 0.1
[[rules]]
id = "phone"
name = "phone"
category = "identity"
severity = "medium"
produces = "phone"
[rules.matcher]
type = "regex"
pattern = "(?-u:\\b)(?P<v>1[3-9][0-9]{9})(?-u:\\b)"
value_group = "v"
[[rules]]
id = "id_card"
name = "id_card"
category = "identity"
severity = "high"
produces = "id_card"
[rules.matcher]
type = "regex"
pattern = "(?-u:\\b)(?P<v>[1-9][0-9]{5}(?:19|20)[0-9]{2}(?:0[1-9]|1[0-2])(?:0[1-9]|[12][0-9]|3[01])[0-9]{3}[0-9Xx])(?-u:\\b)"
value_group = "v"
[[rules]]
id = "bank_card"
name = "bank_card"
category = "finance"
severity = "high"
produces = "bank_card"
[rules.matcher]
type = "regex"
pattern = "(?-u:\\b)(?P<v>62[0-9]{14,17})(?-u:\\b)"
value_group = "v"
[[rules]]
id = "uscc"
name = "uscc"
category = "organization"
severity = "low"
produces = "uscc"
[rules.matcher]
type = "regex"
pattern = "(?-u:\\b)(?P<v>[0-9A-HJ-NPQRTUWXY]{2}[0-9]{6}[0-9A-HJ-NPQRTUWXY]{10})(?-u:\\b)"
value_group = "v"
[[rules]]
id = "password"
name = "password"
category = "credential"
severity = "high"
produces = "credential"
[rules.matcher]
type = "regex"
pattern = "(?i)(?:password|passwd|pwd|口令|密码)[ \\t]*[:=：][ \\t]*(?P<v>[^ \\t\\r\\n,;]{4,64})"
value_group = "v"
[[rules]]
id = "aws_ak"
name = "aws_ak"
category = "credential"
severity = "high"
produces = "access_key"
[rules.matcher]
type = "regex"
pattern = "(?-u:\\b)(?:AKIA|ASIA)[0-9A-Z]{16}(?-u:\\b)"
[[rules]]
id = "jwt"
name = "jwt"
category = "credential"
severity = "high"
produces = "credential"
[rules.matcher]
type = "regex"
pattern = "(?-u:\\b)eyJ[0-9A-Za-z_-]{10,}\\.[0-9A-Za-z_-]{10,}\\.[0-9A-Za-z_-]{10,}(?-u:\\b)"
[[rules]]
id = "uuid"
name = "uuid"
category = "system"
severity = "low"
produces = "data_asset"
[rules.matcher]
type = "regex"
pattern = "(?i)(?-u:\\b)[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}(?-u:\\b)"
[[rules]]
id = "sha256"
name = "sha256"
category = "system"
severity = "low"
produces = "file_hash"
[rules.matcher]
type = "regex"
pattern = "(?i)(?P<v>sha256[:=][ \\t]*)(?P<h>[0-9a-f]{64})"
value_group = "h"
[[rules]]
id = "cve"
name = "cve"
category = "compliance"
severity = "medium"
produces = "vulnerability"
[rules.matcher]
type = "regex"
pattern = "(?i)(?-u:\\b)CVE-[0-9]{4}-[0-9]{4,}(?-u:\\b)"
[[rules]]
id = "pem"
name = "pem"
category = "credential"
severity = "critical"
produces = "private_key"
max_len = 16384
[rules.matcher]
type = "regex"
pattern = "-----BEGIN [A-Z ]*PRIVATE KEY-----[^-]*-----END [A-Z ]*PRIVATE KEY-----"
[[rules]]
id = "file_path"
name = "file_path"
category = "system"
severity = "low"
produces = "file_path"
[rules.matcher]
type = "regex"
pattern = "(?P<v>(?:[A-Za-z]:\\\\(?:[0-9A-Za-z_. -]+\\\\)*[0-9A-Za-z_. -]+|/(?:etc|var|home|opt|usr|tmp)/(?:[0-9A-Za-z_.-]+/)*[0-9A-Za-z_.-]+))(?:[ \\t\\r\\n,;]|$)"
value_group = "v"
[[rules]]
id = "conn"
name = "conn"
category = "credential"
severity = "high"
produces = "connection_string"
[rules.matcher]
type = "regex"
pattern = "(?:mysql|postgres|mongodb|redis|sqlserver)://[^ \\t\\r\\n\"']{4,256}"
[[rules]]
id = "keywords"
name = "keywords"
category = "classification"
severity = "info"
produces = "business_system"
[rules.matcher]
type = "keywords"
terms = ["OA系统", "ERP系统", "财务系统", "人事系统", "网关", "单点登录", "堡垒机", "VPN", "数据库", "对象存储"]
case_insensitive = true
whole_word = true
[[rules]]
id = "tag"
name = "tag"
category = "classification"
severity = "info"
tags = ["customer-a"]
[rules.matcher]
type = "keywords"
terms = ["客户甲", "甲公司"]
"#;

/// 粗测吞吐（正式基准由 s8-a6 做）：1 MiB 的合成日志，预筛开 / 关各跑一次，打印 MB/s。
/// 手动跑：`cargo test -p clairmap-rules --lib ext_001_throughput -- --ignored --nocapture`。
#[cfg(test)]
#[test]
#[ignore = "粗测吞吐，手动跑"]
fn ext_001_throughput_on_synthetic_log() {
    use crate::pack::{LoadLimits, PackOrigin};
    use std::collections::BTreeSet;
    use test_support::{pack, vocabulary};

    let pack = pack(&format!(
        "format_version = 1\nid = \"example.bench\"\nname = \"bench\"\nversion = \"1.0.0\"\n{BENCH_RULES}"
    ));
    let disabled = BTreeSet::new();
    let vocabulary = vocabulary();
    let input = || RulesetInput {
        packs: vec![(pack.clone(), PackOrigin::Imported { signed: true })],
        disabled: &disabled,
        dictionaries: Vec::new(),
        registry: None,
        vocabulary: &vocabulary,
        limits_user: LoadLimits::USER,
    };
    let (gated, report) = compile::compile_layer(&input(), RelaxLevel::L0, None);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let (mut open, _) = compile::compile_layer(&input(), RelaxLevel::L0, None);
    // 预筛关：没有可用字面量的规则列表换成全部逐块扫描的规则，门控自动机去掉。
    open.always = open
        .rules
        .iter()
        .filter(|rule| rule.scans_text())
        .map(|rule| rule.index)
        .collect();
    open.gated.clear();
    open.gate = None;
    eprintln!(
        "规则 {} 条，逐块都跑的 {} 条，进门控的 {} 条，缺字面量的 {:?}",
        open.rules.len(),
        open.always.len(),
        gated.gated.len(),
        report.ungated_rules
    );

    let run = |compiled: &Compiled, label: &str, lines: &[&str], ids: &[String]| {
        let mut session = ExtractSession::new(
            compiled,
            "doc_bench",
            Budget {
                deadline: None,
                max_mentions: u32::MAX,
            },
            None,
            false,
        );
        let bytes: usize = lines.iter().map(|line| line.len()).sum();
        let started = Instant::now();
        for (seq, line) in lines.iter().enumerate() {
            session
                .feed(&BlockInput {
                    seq: seq as u32,
                    block_id: &ids[seq],
                    parent_seq: None,
                    kind: &BlockKind::TextLine,
                    text: line,
                    locator: &Locator::default(),
                    hidden: None,
                    origin: TextOrigin::Native,
                    confidence: None,
                })
                .expect("喂块");
        }
        let extraction = session.finish().expect("结束");
        let elapsed = started.elapsed().as_secs_f64();
        eprintln!(
            "{label}: {} 块 {:.3} 秒 {:.1} MB/s，候选 {}，留下 {}",
            lines.len(),
            elapsed,
            bytes as f64 / 1_048_576.0 / elapsed,
            extraction.stats.candidates,
            extraction.mentions.len()
        );
    };
    let corpus = |text: String| -> (Vec<&str>, Vec<String>) {
        let lines: Vec<String> = text.lines().map(str::to_string).collect();
        let ids: Vec<String> = (0..lines.len()).map(|seq| format!("blk_{seq}")).collect();
        // 借测试的生命周期把行存成 'static。
        let lines: Vec<&'static str> = lines
            .into_iter()
            .map(|line| Box::leak(line.into_boxed_str()) as &'static str)
            .collect();
        (lines, ids)
    };
    eprintln!("== 合成日志（密集：每行都有地址、编号或账号）==");
    let (lines, ids) = corpus(synthetic_log(1 << 20));
    run(&gated, "热身（预筛开）", &lines, &ids);
    run(&open, "热身（预筛关）", &lines, &ids);
    for round in 0..3 {
        run(&gated, &format!("预筛开 第 {} 轮", round + 1), &lines, &ids);
        run(&open, &format!("预筛关 第 {} 轮", round + 1), &lines, &ids);
    }
    eprintln!("== 合成公文（稀疏：每十段一段带地址或邮箱，其余是正文）==");
    let (lines, ids) = corpus(synthetic_prose(1 << 20));
    run(&gated, "热身（预筛开）", &lines, &ids);
    run(&open, "热身（预筛关）", &lines, &ids);
    for round in 0..3 {
        run(&gated, &format!("预筛开 第 {} 轮", round + 1), &lines, &ids);
        run(&open, &format!("预筛关 第 {} 轮", round + 1), &lines, &ids);
    }
}

/// 合成公文：段落为主，中英混排，每十段里一段带保留段的地址、保留域名的邮箱或 URL，其余只有日期与金额。
#[cfg(test)]
pub(crate) fn synthetic_prose(bytes: usize) -> String {
    let sentences = [
        "项目组于本月完成了需求评审，下一阶段进入开发与联调。",
        "The migration plan was reviewed by the architecture board last week.",
        "会议室预约已确认，请各位准时参加，并提前阅读材料。",
        "财务部门核对了上一季度的费用明细，未发现异常。",
        "We expect the vendor to deliver the hardware by the end of the quarter.",
        "系统升级窗口定于周末凌晨，期间服务可能短暂中断。",
        "人事部通知：年度体检安排在下月，请自行选择时间。",
        "The training materials have been uploaded to the shared folder.",
        "安全基线检查共核查 128 项，其中 3 项待整改。",
        "客户反馈的问题已全部关闭，工单编号见附件。",
    ];
    let mut out = String::with_capacity(bytes + 4096);
    let mut index = 0usize;
    while out.len() < bytes {
        let mut paragraph = String::new();
        for _ in 0..6 {
            paragraph.push_str(sentences[index % sentences.len()]);
            paragraph.push_str(if index.is_multiple_of(2) { "" } else { " " });
            index += 1;
        }
        match index % 10 {
            0 => paragraph.push_str(&format!(
                " 测试环境地址 192.0.2.{}，请联系 admin@example.com。",
                1 + index % 250
            )),
            1 => paragraph.push_str(&format!(
                " 详情见 https://docs.example.invalid/guide/{} 。",
                index % 500
            )),
            2 => paragraph.push_str(&format!(" 联系人电话 1391234{:04}。", index % 10_000)),
            _ => paragraph.push_str(&format!(
                " 本周例会时间：2026 年 {} 月 {} 日 10:30。",
                1 + index % 12,
                1 + index % 28
            )),
        }
        out.push_str(&paragraph);
        out.push('\n');
    }
    out
}

/// 合成日志：中英混合的行，夹杂文档保留段的地址、保留域名、虚构的令牌与密钥。
#[cfg(test)]
pub(crate) fn synthetic_log(bytes: usize) -> String {
    let mut out = String::with_capacity(bytes + 4096);
    let mut index = 0usize;
    while out.len() < bytes {
        let host = 1 + index % 200;
        let user = index % 97;
        let line = match index % 12 {
            0 => format!(
                "2026-01-15 10:23:{:02} INFO  [worker-{}] 订单服务：用户 user{}@example.com 从 192.0.2.{} 访问 https://api.example.invalid/v1/orders/{} 耗时 {}ms",
                index % 60,
                index % 8,
                user,
                host,
                index % 10_000,
                index % 300
            ),
            1 => format!(
                "2026-01-15 10:23:{:02} WARN  [worker-{}] 网关 192.0.2.{}:8443 上游超时：jdbc:mysql://db-{}.internal.example:3306/orders?connectTimeout=3000",
                index % 60,
                index % 8,
                host,
                index % 40
            ),
            2 => format!(
                "2026-01-15 10:23:{:02} ERROR [worker-{}] 文件 /var/log/app/worker-{}.log 第 {} 行：sha256: {:064x}",
                index % 60,
                index % 8,
                index % 8,
                index % 500,
                index
            ),
            3 => format!(
                "2026-01-15 10:23:{:02} INFO  [worker-{}] 堡垒机登录成功：账号 ops{} 来源 198.51.100.{} MAC 02:00:5e:{:02x}:{:02x}:{:02x}",
                index % 60,
                index % 8,
                user,
                host,
                index % 256,
                (index / 256) % 256,
                (index / 65536) % 256
            ),
            4 => format!(
                "2026-01-15 10:23:{:02} INFO  [worker-{}] 请求 https://portal.example.cn/api/users/{} 带 Authorization: Bearer {}.{}",
                index % 60,
                index % 8,
                index % 1000,
                "eyJhbGciOiJIUzI1NiJ9",
                "eyJzdWIiOiJ1c2VyIn0"
            ),
            5 => format!(
                "2026-01-15 10:23:{:02} DEBUG [worker-{}] 配置 spring.datasource.password = Xk{}!admin 已脱敏，uuid {:08x}-1234-4abc-8def-{:012x}",
                index % 60,
                index % 8,
                index % 10_000,
                index,
                index
            ),
            6 => format!(
                "2026-01-15 10:23:{:02} INFO  [worker-{}] 云存储 ak = AKIA{:016X} 区域 cn-north-1 桶 logs-{}",
                index % 60,
                index % 8,
                index % 1_000_000_000,
                index % 30
            ),
            7 => format!(
                "2026-01-15 10:23:{:02} INFO  [worker-{}] 漏洞扫描：CVE-2025-{:04X} 影响 {} 台主机，网段 10.{}.{}.0/24",
                index % 60,
                index % 8,
                index % 9999,
                index % 50,
                index % 250,
                index % 250
            ),
            8 => format!(
                "2026-01-15 10:23:{:02} INFO  [worker-{}] 联系人张三 电话 1391234{:04} 邮箱 zhangsan{}@example.org 部门 财务系统",
                index % 60,
                index % 8,
                index % 10_000,
                user
            ),
            9 => format!(
                "2026-01-15 10:23:{:02} INFO  [worker-{}] OA系统 单点登录回调 https://sso.example.invalid/callback?code={:032x} 状态 200",
                index % 60,
                index % 8,
                index
            ),
            10 => format!(
                "2026-01-15 10:23:{:02} TRACE [worker-{}] 对象存储 数据块处理完毕，批次 {}，条目 {}，耗时 {} 微秒，缓存命中率 {:.2}%",
                index % 60,
                index % 8,
                index / 12,
                index % 7,
                index % 900,
                50.0 + (index % 500) as f64 / 10.0
            ),
            _ => format!(
                "2026-01-15 10:23:{:02} INFO  [worker-{}] 客户甲 的订单 {} 已同步到 ERP系统，金额 {} 元，备注：{}",
                index % 60,
                index % 8,
                index % 100_000,
                index % 50_000,
                "无"
            ),
        };
        out.push_str(&line);
        out.push('\n');
        index += 1;
    }
    out
}

/// 逐条规则粗测（手动跑）：找出哪条规则最耗时。
#[cfg(test)]
#[test]
#[ignore = "逐条规则的粗测，手动跑"]
fn ext_001_throughput_per_rule() {
    use crate::pack::{LoadLimits, PackOrigin};
    use std::collections::BTreeSet;
    use test_support::pack;
    let pack = pack(&format!(
        "format_version = 1\nid = \"example.bench\"\nname = \"bench\"\nversion = \"1.0.0\"\n{BENCH_RULES}"
    ));
    let disabled = BTreeSet::new();
    let vocabulary = test_support::vocabulary();
    let (compiled, report) = compile(RulesetInput {
        packs: vec![(pack, PackOrigin::Imported { signed: true })],
        disabled: &disabled,
        dictionaries: Vec::new(),
        registry: None,
        vocabulary: &vocabulary,
        limits_user: LoadLimits::USER,
    });
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let compiled = compiled.compiled;
    let text = synthetic_log(1 << 20);
    let lines: Vec<String> = text.lines().map(str::to_string).collect();
    let ids: Vec<String> = (0..lines.len()).map(|seq| format!("blk_{seq}")).collect();
    let mut total = std::time::Duration::ZERO;
    for rule in &compiled.rules {
        let mut only = vec![false; compiled.rules.len()];
        only[rule.index] = true;
        let mut session = ExtractSession::new(
            &compiled,
            "doc_bench",
            Budget {
                deadline: None,
                max_mentions: u32::MAX,
            },
            Some(only),
            false,
        );
        let started = Instant::now();
        for (seq, line) in lines.iter().enumerate() {
            session
                .feed(&BlockInput {
                    seq: seq as u32,
                    block_id: &ids[seq],
                    parent_seq: None,
                    kind: &BlockKind::TextLine,
                    text: line,
                    locator: &Locator::default(),
                    hidden: None,
                    origin: TextOrigin::Native,
                    confidence: None,
                })
                .expect("喂块");
        }
        let extraction = session.finish().expect("结束");
        let elapsed = started.elapsed();
        total += elapsed;
        eprintln!(
            "{}: {:.3} 秒，候选 {}，留下 {}（{}）",
            rule.reference,
            elapsed.as_secs_f64(),
            extraction.stats.candidates,
            extraction.mentions.len(),
            if matches!(rule.gate, rule::RuleGate::None) {
                "逐块"
            } else {
                "门控"
            }
        );
    }
    eprintln!("合计 {:.3} 秒", total.as_secs_f64());
}
