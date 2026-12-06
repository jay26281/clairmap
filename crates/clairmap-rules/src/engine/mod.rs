//! 规则集编译与逐块匹配（ADR-0039 D91、D93、D96、D98、D101；由 s8-a2 实现）。
//!
//! [`compile`] 把规则包、停用清单、词典、平台注册表与词表编译成 [`Ruleset`]（字面量预筛 + Aho-Corasick + 正则 + 键值匹配）；
//! [`Ruleset::begin`] 开一个文档的抽取会话，[`ExtractSession::feed`] 逐块喂入 IR，
//! [`ExtractSession::finish`] 产出候选提及、文档标签与统计。
//!
//! 步骤 0 的骨架：编译不做任何事，会话什么都不产出；全部由 s8-a2 实现。

use std::collections::BTreeSet;
use std::marker::PhantomData;
use std::time::Instant;

use clairmap_contracts::common::Span;
use clairmap_contracts::dictionary::{Dictionary, PlatformRegistry, Vocabulary};
use clairmap_contracts::ir::{BlockKind, ExternalRefKind, HiddenReason, Locator, TextOrigin};
use clairmap_contracts::ontology::{AttributePair, EntityType, MentionPart};
use clairmap_contracts::rule_cmd::{RuleHit, SampleReport};
use clairmap_contracts::rulepack::RulePack;

use crate::pack::{LoadLimits, LoadReport, PackOrigin};

/// 编译规则集的输入。
pub struct RulesetInput<'a> {
    /// 启用的规则包（已解析）与各自的来源。
    pub packs: Vec<(RulePack, PackOrigin)>,
    /// 停用的包与规则（整包 ID 或 `<包 ID>/<规则 ID>`）。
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

/// 编译好的规则集。
pub struct Ruleset {
    fingerprint: [u8; 32],
}

/// 编译规则集：出错的包整包跳过并记在报告里，不让一个坏包拖垮全部。
///
/// 步骤 0 的骨架：不编译任何规则。TODO(s8-a2)：编译与规则集指纹（D93 第 6 点）。
pub fn compile(_input: RulesetInput<'_>) -> (Ruleset, LoadReport) {
    (
        Ruleset {
            fingerprint: [0u8; 32],
        },
        LoadReport::default(),
    )
}

impl Ruleset {
    /// 规则集指纹：SHA-256 覆盖按固定顺序排列的组成清单（引擎版本、`CANON_VERSION`、`ONTOLOGY_REVISION`、
    /// 启用的规则包的 ID / 版本 / 文本摘要、停用的规则清单、词典与注册表与词表的 ID / 版本 / 摘要）。
    /// 步骤 0 的骨架返回全零。
    pub fn fingerprint(&self) -> [u8; 32] {
        self.fingerprint
    }

    /// 开一个文档的抽取会话。`budget` 是这份文档的时限与候选上限（D101 第 4 点）。
    pub fn begin(&self, _doc: DocInput, _budget: Budget) -> ExtractSession<'_> {
        ExtractSession {
            ruleset: PhantomData,
        }
    }

    /// 启用的 YARA 规则（按包内顺序；核心按它组装 `task.yara`，D92 第 2 点）。步骤 0 的骨架返回空。
    pub fn yara_rules(&self) -> Vec<YaraRuleRef> {
        Vec::new()
    }

    /// YARA 规则集的摘要；没有启用的 YARA 规则时为 `None`（`ext_doc_state.yara_digest` 记它）。步骤 0 的骨架返回 `None`。
    pub fn yara_digest(&self) -> Option<[u8; 32]> {
        None
    }

    /// 跑样例：`target` 是包 ID 或 `<包 ID>/<规则 ID>`。步骤 0 的骨架返回空报告。
    pub fn run_samples(&self, _target: &str) -> SampleReport {
        SampleReport::default()
    }

    /// `rule test --text`：对一段文本跑规则。步骤 0 的骨架返回空。
    pub fn test_text(&self, _target: &str, _text: &str) -> Vec<RuleHit> {
        Vec::new()
    }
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
    /// 时限；块与块之间检查，超时整份不提交（[`ExtractError::Timeout`]）。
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

/// 一个文档的抽取会话。
pub struct ExtractSession<'r> {
    ruleset: PhantomData<&'r Ruleset>,
}

impl ExtractSession<'_> {
    /// 喂一块。步骤 0 的骨架什么都不做。
    pub fn feed(&mut self, _block: &BlockInput<'_>) -> Result<(), ExtractError> {
        Ok(())
    }

    /// 喂一条外部引用。步骤 0 的骨架什么都不做。
    pub fn feed_external_ref(&mut self, _r: &ExternalRefInput<'_>) -> Result<(), ExtractError> {
        Ok(())
    }

    /// 结束会话，产出结果。步骤 0 的骨架返回空结果。
    pub fn finish(self) -> Result<Extraction, ExtractError> {
        Ok(Extraction {
            mentions: Vec::new(),
            tags: Vec::new(),
            stats: ExtractStats::default(),
            truncated: false,
        })
    }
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
    /// 命中的规则（`<包 ID>/<规则 ID>`）。
    pub rule: String,
    /// 规则包版本。
    pub pack_version: String,
    /// 置信度，0–1。
    pub confidence: f32,
    /// 属性（含保留属性 `example`、`partial`、`unbound`）。
    pub attributes: Vec<AttributePair>,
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
    /// 命中的规则（`<包 ID>/<规则 ID>`）。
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
    /// 因校验器或规范化失败丢弃的候选数。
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
