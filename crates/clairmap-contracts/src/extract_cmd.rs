//! 抽取命令与抽取结果的契约（ADR-0039 D93、D94、D99；规范回写见 docs/specs/command-api.md）。
//!
//! - [`ExtractSummary`]：一次抽取运行的结果数据。`extract run` 的输出就是它；`import`、`parse run`、`doc reparse`、
//!   `note add`、`password add` 的输出里以可选字段 `extract` 嵌入同一份结构（自动接续，D93 第 4 点）。
//! - [`ExtractStatus`]：`extract status` 的输出（按状态与原因的任务数、按类型的提及数、规则集指纹、canon_v 与
//!   ontology_revision、按旧规则集抽取的文档数），只读。
//! - [`MentionList`]、[`MentionDetail`]：`mention list`、`mention show` 的输出，带值，刻意不实现 `Debug`。
//! - [`DocExtraction`]：`doc show` 的抽取一节。
//!
//! # 约定
//!
//! - 结果数据里只有整数、字符串与枚举（[`ExtractSummary`] 派生 `Eq`，因为嵌进 [`ParseSummary`](crate::parse_cmd::ParseSummary)）；
//! - 带值的类型（[`MentionRow`]、[`MentionList`]、[`MentionDetail`]）不实现 `Debug`：原文与规范值是资料里的内容（LOG-004）；
//! - 状态与原因是字符串（读取方容忍未知值），输入里的选择项才用枚举；参数拒绝未知字段。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::common::{Evidence, Span};
use crate::ontology::{EntityType, Mention};
use crate::parse_cmd::{ReasonCount, TaskCount};

/// `extract run` 的参数（D93 第 5、7 点）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExtractRunParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 为全部有当前 IR 的文档排新代次。
    #[serde(default)]
    pub all: bool,
    /// 只为“上次抽取所用规则集指纹 ≠ 当前指纹”的文档排新代次。
    #[serde(default)]
    pub stale: bool,
    /// 只为这一份文档排新代次（文档 ID 或前缀）。
    #[serde(default)]
    pub doc: Option<String>,
    /// 先把 `failed` 的抽取任务重新入队，再消费。
    #[serde(default)]
    pub retry_failed: bool,
}

/// 抽取运行的触发方式（审计 `trigger` 同值）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExtractTrigger {
    /// 驱动解析的命令（`import`、`parse run`、`doc reparse`、`note add`、`password add`）之后自动接续。
    Auto,
    /// `extract run` 手动。
    Manual,
}

/// 抽取没有开始的原因（D94 第 6 点、D96 第 7 点）。只提醒或拒绝这一次抽取，其余功能照常。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExtractUnavailable {
    /// 库里的 `canon_v` 或 `ontology_revision` 比程序的大（新版本写过的库被旧程序打开）。
    MetaNewer,
    /// 当前规则集里有导入的包在当前引擎下加载失败（已停用），规则集不可用。
    RulesetInvalid,
}

/// 一次抽取运行里分类（YARA）阶段的结果（D92 第 4 点）。只有计数与布尔。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClassifySummary {
    /// 本次认领的分类任务数（每个文档一个任务；认领后因大小跳过或没有当前解析结果的也算）。
    pub documents: u64,
    /// 分类提交成功的文档数（因大小跳过的不算）。
    pub done: u64,
    /// 分类失败的文档数。
    pub failed: u64,
    /// 输入超过 `extract.yara_max_mb` 而不扫描的文档数。
    pub skipped_size: u64,
    /// 分类引擎是否可用（不可用时没有文档被扫描）。
    pub engine_available: bool,
    /// 不可用是因为启用的规则合起来太大：调整规则以前，再跑也做不了。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rules_too_large: bool,
}

/// 要重抽的资料按原因分开计数。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StaleReasons {
    /// 规则、词典或词表在抽取之后变过的资料数。
    pub rules_changed: u64,
    /// 规则没变、只是抽取时没用上模型词表的资料数。
    pub missing_model_terms: u64,
}

/// 一次抽取运行的结果数据（D93 第 10 点）。只有整数、字符串与枚举，不含任何匹配到的值。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ExtractSummary {
    /// 本次运行的操作 ID（审计 `op_id`）。
    pub op_id: String,
    /// 触发方式。
    pub trigger: ExtractTrigger,
    /// 本次认领的文档数（去重）。
    pub documents: u64,
    /// 抽取成功的文档数。
    pub done: u64,
    /// 抽取失败的文档数（不再自动重试）。
    pub failed: u64,
    /// 超时的文档数（整份不提交，不重试）。
    pub timeout: u64,
    /// 候选数达到每份文档上限而截断的文档数。
    pub truncated: u64,
    /// 新增的提及数。
    pub mentions_new: u64,
    /// 更新的提及数。
    pub mentions_updated: u64,
    /// 退役（打墓碑）的提及数。
    pub mentions_retired: u64,
    /// 被降噪压掉、不落库的候选数。
    pub suppressed: u64,
    /// 只有旧版判断、重抽后按未判断处理的命中数；没有时省略。
    #[serde(default, skip_serializing_if = "crate::ingest::is_zero")]
    pub judgements_unjudged: u64,
    /// 其中原先判真、因此暂不发布的放宽命中数；没有时省略。
    #[serde(default, skip_serializing_if = "crate::ingest::is_zero")]
    pub judgements_unpublished: u64,
    /// 新增的文档标签数。
    pub tags_new: u64,
    /// 退役的文档标签数。
    pub tags_retired: u64,
    /// 分类阶段的结果；本次没有排分类任务时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub classify: Option<ClassifySummary>,
    /// 本次所用规则集的指纹（64 位小写十六进制）。
    #[schemars(pattern(r"^[0-9a-f]{64}$"))]
    pub ruleset: String,
    /// 规范化版本（`CANON_VERSION`）。
    pub canon_v: u32,
    /// 被 Ctrl-C 中止：进行中的文档结果丢弃、不提交。
    #[serde(default, skip_serializing_if = "crate::common::is_false")]
    pub interrupted: bool,
    /// 中止或达到限制后，队列里还排着的抽取任务数（分类阶段被中断时另加还排着的分类任务数）。
    #[serde(default)]
    pub remaining: u64,
    /// `--stale` 开始之前要重抽的资料，按原因分开。项目没有生效的模型词表时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_reasons: Option<StaleReasons>,
    /// 抽取没有开始的原因；开始了（含没有任务可做）为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<ExtractUnavailable>,
    /// 人工处理过的实体因此失效的、和留下没做等确认的；都没有则省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registered_loss: Option<crate::registered::RegisteredLoss>,
}

/// `extract status` 的参数（D99 第 1 点）。只读。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExtractStatusParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 逐份核对旧版提示做的模型判断，列出要重跑的资料与命令。要读正文块，比缺省的查询慢。
    #[serde(default)]
    pub outdated_judgements: bool,
}

/// `extract status` 的输出（只读）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ExtractStatus {
    /// 抽取与分类任务按状态的计数（`queued`、`running`、`done`、`failed`）；没列出的状态为 0。
    pub tasks: Vec<TaskCount>,
    /// 失败原因的分类计数（`failed` 任务的最近一次原因，按任务数）。
    pub failures: Vec<ReasonCount>,
    /// 生效的提及按实体类型的计数（墓碑不算）。
    pub mentions: Vec<TypeCount>,
    /// 带保留标记的提及数。
    pub flags: FlagCounts,
    /// 文档标签按标签的计数（墓碑不算）。
    pub tags: Vec<TagCount>,
    /// 至少抽取过一次、且有生效结果的文档数。
    pub documents_extracted: u64,
    /// 上次抽取所用规则集指纹与当前指纹不同的文档数（提醒：`extract run --stale`）。
    pub documents_stale: u64,
    /// `documents_stale` 按原因分开。没有要重抽的资料，或项目没有生效的模型词表时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_reasons: Option<StaleReasons>,
    /// 当前规则集的指纹（64 位小写十六进制）。
    #[schemars(pattern(r"^[0-9a-f]{64}$"))]
    pub ruleset: String,
    /// 程序里的规范化版本（`CANON_VERSION`）。
    pub canon_v: u32,
    /// 程序里的本体修订号（`ONTOLOGY_REVISION`）。
    pub ontology_revision: u32,
    /// 库里记的规范化版本（`sys_meta`）；还没有抽取过为空。大于 `canon_v` 时抽取拒绝运行。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub db_canon_v: Option<u32>,
    /// 库里记的本体修订号（`sys_meta`）；还没有抽取过为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub db_ontology_revision: Option<u32>,
    /// 当前启用的 YARA 规则数。
    pub yara_rules: u32,
    /// 旧版提示做的模型判断，要重跑；没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outdated_judgements: Option<OutdatedJudgements>,
    /// 逐份核对的结果。只在要求时给；没有要处理的资料时各项都是空的。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outdated_judgement_list: Option<OutdatedJudgementList>,
}

/// 旧版提示做的规则命中判断（`hit_judge`）的提醒。已有结果不变，重抽之后不再沿用。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OutdatedJudgements {
    /// 至多有几份资料要重跑。没有逐处核对，命中已经不在的资料也算在内；`blocked` 里的不算。
    pub documents: u64,
    /// 现在没法重判的资料，按原因计数。照命令做完以后，这些仍会留着。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub blocked: Vec<OutdatedJudgementBlockCount>,
    /// `documents_stale` 里先别重抽的份数：旧判断现在没法重判，一重抽，靠它列出的提及就没有了。大于 0 时
    /// 不要对整个项目 `extract run --stale`。
    #[serde(default, skip_serializing_if = "crate::ingest::is_zero")]
    pub hold_extract: u64,
    /// 列出逐份要跑的命令。
    pub command: String,
}

/// 一种原因下现在没法重判的资料数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OutdatedJudgementBlockCount {
    pub reason: OutdatedJudgementBlock,
    pub count: u64,
}

impl OutdatedJudgements {
    pub fn new(
        documents: u64,
        blocked: Vec<OutdatedJudgementBlockCount>,
        hold_extract: u64,
        project: Option<&str>,
    ) -> Self {
        let project = project_option(project);
        Self {
            documents,
            blocked,
            hold_extract,
            command: format!("clairmap extract status{project} --outdated-judgements"),
        }
    }
}

/// 逐份核对旧版判断的结果，按资料 ID 排。`hits`、`unjudged`、`unpublished` 只合计 `items` 里的资料。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OutdatedJudgementList {
    /// 全部查完了。为假时凑满一批就停了，后面的还没核对。
    pub complete: bool,
    /// 要重跑的资料数。查完时准确；没查完时是上限，含还没核对的。
    pub documents: u64,
    /// 列出的资料里只有旧判断的命中数。
    pub hits: u64,
    /// 其中重抽后已经退回未判断的条数。
    pub unjudged: u64,
    /// 退回的里面，原先判真、因此暂不发布的放宽命中数。
    pub unpublished: u64,
    /// 要重跑的资料，至多 20 份。
    pub items: Vec<OutdatedJudgementDocument>,
    /// 核对过的资料里，旧记录对应的命中都已不在、重抽一次就不再提示的份数。
    pub leftover_documents: u64,
    /// 其中前 20 份与各自要跑的命令。
    pub leftovers: Vec<OutdatedJudgementLeftover>,
    /// 现在没法重判的份数，不算进 `documents`。旧记录保留，以后抽得完整时再提示重判。
    pub blocked_documents: u64,
    /// 其中前 20 份与各自的原因。
    pub blocked: Vec<OutdatedJudgementBlocked>,
    /// 不逐份做、整个项目一起做时按顺序运行的命令。要重跑的不止一份、也没有现在没法重判的资料（`unanswered` 的除外）时才给：
    /// 整批重抽会收回后者靠旧判断发布的提及，再判断补不回来。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub batch_commands: Vec<String>,
}

impl OutdatedJudgementList {
    /// 一批至多列出的资料数。
    pub const LISTED: usize = 20;

    /// 没有要处理的资料。
    pub fn is_empty(&self) -> bool {
        self.items.is_empty() && self.leftovers.is_empty() && self.blocked.is_empty()
    }

    /// 整个项目一起做：先全部重抽，再全部判断。已有新判断的命中不会再送。
    pub fn batch(project: Option<&str>) -> Vec<String> {
        let project = project_option(project);
        vec![
            format!("clairmap extract run{project} --all"),
            format!("clairmap llm run{project} --all --task hit_judge"),
        ]
    }
}

/// 一份要重跑判断的资料。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OutdatedJudgementDocument {
    /// 文档 ID。
    pub document_id: String,
    /// 要先重抽。
    pub needs_extract: bool,
    /// 只有旧判断的命中数。
    pub hits: u64,
    /// 其中重抽后已经退回未判断的条数。
    pub unjudged: u64,
    /// 退回的里面，原先判真、因此暂不发布的放宽命中数。
    pub unpublished: u64,
    /// 按顺序运行的命令。
    pub commands: Vec<String>,
}

/// 一份只剩用不上的旧记录的资料。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OutdatedJudgementLeftover {
    /// 文档 ID。
    pub document_id: String,
    /// 重抽一次就不再提示。
    pub command: String,
}

/// 一份现在重判不了的资料。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OutdatedJudgementBlocked {
    /// 文档 ID。
    pub document_id: String,
    pub reason: OutdatedJudgementBlock,
}

/// 旧判断现在重判不了的原因。
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum OutdatedJudgementBlock {
    /// 项目已归档，不能重抽，也不能判断。
    ProjectArchived,
    /// 没有能做判断的模型：没配、只有在线服务，或档位没测、不够。
    NoModel,
    /// 没有解析结果，或者最近一次解析的结论是不支持。
    NotParsed,
    /// 最近一次抽取失败，例如超时。
    ExtractFailed,
    /// 按当前规则抽取，结果被截断或有丢弃。
    ExtractIncomplete,
    /// 按当前规则抽取，放宽扫描没做完。
    RelaxedIncomplete,
    /// 命中太多，或有命中在正文里找不到，旧判断对不上号。
    HitsUnchecked,
    /// 判断记录损坏，读不出来。
    CacheUnreadable,
    /// 已经重抽、重判过，剩下的几处现有模型试过多轮一直答得不合规，按未判断处理。换了模型再提示。
    Unanswered,
}

fn project_option(project: Option<&str>) -> String {
    project.map_or_else(String::new, |id| format!(" --project {id}"))
}

impl OutdatedJudgementDocument {
    pub fn extract_command(document_id: &str, project: Option<&str>) -> String {
        let project = project_option(project);
        format!("clairmap extract run{project} --doc {document_id}")
    }

    /// 已经判真发布的放宽命中不会直接重判，要先重抽退回候选，再重跑判断。
    pub fn commands(document_id: &str, project: Option<&str>, needs_extract: bool) -> Vec<String> {
        let judge = format!(
            "clairmap llm run{} --document {document_id} --task hit_judge",
            project_option(project)
        );
        needs_extract
            .then(|| Self::extract_command(document_id, project))
            .into_iter()
            .chain([judge])
            .collect()
    }
}

/// 某个实体类型的提及数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TypeCount {
    /// 实体类型。
    #[serde(rename = "type")]
    pub entity_type: EntityType,
    /// 提及数。
    pub count: u64,
}

/// 带保留标记的提及数（D94 第 4 点）。三个标记既在 `attributes` 里、也在同名的整数列里。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FlagCounts {
    /// 示例值与占位符（EXT-005、EXT-008）。
    pub example: u64,
    /// 掩码值（EXT-012）。
    pub partial: u64,
    /// 裸端口（没有绑定到主机）。
    pub unbound: u64,
}

/// 某个标签的文档数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TagCount {
    /// 标签。
    pub tag: String,
    /// 文档数。
    pub count: u64,
}

/// 提及的保留标记（`mention list --flag` 的取值）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MentionFlag {
    /// 示例值与占位符。
    Example,
    /// 掩码值。
    Partial,
    /// 裸端口。
    Unbound,
}

/// 放宽候选的独立读取入口；待判与判真候选不在本列表。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RelaxedListParams {
    pub project: Option<String>,
    pub document: String,
    #[serde(default)]
    pub state: RelaxedView,
    /// 只和判假一起用：也查询被后续抽取替代的判假记录。
    #[serde(default)]
    pub history: bool,
    pub limit: Option<u32>,
    pub cursor: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RelaxedView {
    #[default]
    Uncertain,
    False,
}

/// 一条尚未成为正式提及的规则候选；值不进入日志或错误。
#[derive(Clone, Serialize, Deserialize, JsonSchema)]
pub struct RelaxedItem {
    pub mention_id: String,
    pub block_id: String,
    pub span: Span,
    #[serde(rename = "type")]
    pub entity_type: EntityType,
    pub level: crate::rulepack::RelaxLevel,
    #[schemars(extend("x-untrusted" = true))]
    pub raw: String,
    pub rule: String,
    pub state: RelaxedView,
    /// 产生候选的规则抽取任务 ID。
    pub extract_task: String,
    /// 该条记录是否已被一次新的抽取收回。
    pub retired: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence_evidence: Option<ConfidenceEvidence>,
}

#[derive(Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct RelaxedList {
    pub items: Vec<RelaxedItem>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// `mention list` 的参数（D99 第 1 点）。只读。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MentionListParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 只列这一份文档的提及（文档 ID 或前缀）。
    #[serde(default)]
    pub doc: Option<String>,
    /// 只列这一类型的提及。
    #[serde(default)]
    pub entity_type: Option<EntityType>,
    /// 只列这条规则命中的提及（`<包 ID>/<规则 ID>`）。
    #[serde(default)]
    pub rule: Option<String>,
    /// 只列带这个保留标记的提及。
    #[serde(default)]
    pub flag: Option<MentionFlag>,
    /// 也列出已退役（墓碑）的提及。
    #[serde(default)]
    pub include_retired: bool,
    /// 至多列出多少条；缺省与上限由命令层定。
    #[serde(default)]
    pub limit: Option<u32>,
    /// 上一页的 `next_cursor`；缺省从头开始。
    #[serde(default)]
    pub cursor: Option<String>,
    /// 仅本次开启遮挡。
    #[serde(default)]
    pub mask: bool,
    /// 仅本次解除遮挡；和 `mask` 互斥，需提交项目审计。
    #[serde(default)]
    pub reveal: bool,
}

/// `mention list` 的输出。
///
/// 刻意不实现 `Debug`：原文与规范值是资料里的内容（LOG-004）。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MentionList {
    /// 本页的提及。
    pub items: Vec<MentionRow>,
    /// 下一页的游标；本页已是最后一页时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    /// 输出是否按遮挡模式处理（秘密类型的原文与规范值整值替换为固定占位）。
    pub masked: bool,
}

/// 提及列表里的一行。
///
/// 刻意不实现 `Debug`（LOG-004）。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MentionRow {
    /// 提及 ID（`men_` 加 32 位十六进制）。
    pub id: String,
    /// 文档 ID。
    pub document_id: String,
    /// 主块的导航标识。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_id: Option<String>,
    /// 原文坐标，仅在不会泄露被遮挡的文本时提供。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub span: Option<Span>,
    /// 实体类型。
    #[serde(rename = "type")]
    pub entity_type: EntityType,
    /// 原始值（untrusted：资料内容，显示前须转义）。
    #[schemars(extend("x-untrusted" = true))]
    pub raw: String,
    /// 规范值；没有时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub normalized: Option<String>,
    /// 命中的规则（`<包 ID>/<规则 ID>`）；非规则抽取器为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
    /// 置信度，0–1。
    pub confidence: f32,
    /// 保留标记。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flags: Vec<MentionFlag>,
    /// 父提及 ID（嵌套提及）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// 已退役（墓碑）。
    pub retired: bool,
}

/// `mention show` 的参数（D99 第 1 点）。只读。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MentionShowParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 提及 ID。
    pub id: String,
    /// 仅本次开启遮挡。
    #[serde(default)]
    pub mask: bool,
    /// 仅本次解除遮挡；和 `mask` 互斥，需提交项目审计。
    #[serde(default)]
    pub reveal: bool,
}

/// 提及置信度的档位。数值仍以提及的 confidence 为准。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConfidenceBand {
    Low,
    Medium,
    High,
}

impl ConfidenceBand {
    pub fn of(score: f32) -> Self {
        if score >= 0.80 {
            Self::High
        } else if score >= 0.50 {
            Self::Medium
        } else {
            Self::Low
        }
    }
}

/// 可供展示的有符号证据分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConfidenceSignal {
    LabelExact,
    LabelAlias,
    LabelFuzzy,
    Model,
    ValueShape,
    ColumnConsistency,
    RecordRole,
    SheetContext,
    Hidden,
    DocumentClassification,
    IndependentExactMatch,
    ValidatorPassed,
    ValidatorNotConfigured,
    ValidatorSkipped,
    RuleContext,
    OcrConfidence,
    StoredScore,
    RecordStructure,
    LegacySiblingBinding,
    UniqueRecordRoles,
    ColumnModel,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConfidenceContribution {
    pub signal: ConfidenceSignal,
    /// 对数几率的增量。
    pub delta: f32,
}

/// 只含分数、枚举和版本。供候选排序及解释，示例上限在融合之后应用。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConfidenceEvidence {
    pub version: u32,
    pub prior: f32,
    pub band: ConfidenceBand,
    pub contributions: Vec<ConfidenceContribution>,
    pub example_capped: bool,
}

/// `mention show` 的输出：提及、证据、同区间的其他候选、子提及。
///
/// 刻意不实现 `Debug`（LOG-004）。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MentionDetail {
    /// 提及。
    pub mention: Mention,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence_evidence: Option<ConfidenceEvidence>,
    /// 证据：复合提及的每个区间各一条。
    pub evidence: Vec<Evidence>,
    /// 同一区间上其他类型的候选提及（全部保留，仲裁在切片 9）。
    pub candidates: Vec<MentionRow>,
    /// 子提及（以本提及为父提及的嵌套提及）。
    pub children: Vec<MentionRow>,
    /// 已退役（墓碑）。
    pub retired: bool,
    /// 输出是否按遮挡模式处理。
    pub masked: bool,
}

/// `mention show` 的版本化输出：明文仍按旧契约，遮挡结果不再使用事实 `Mention` 的必填源坐标。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum MentionShowOutput {
    Projected(MentionDisplayV1),
    Plain(MentionDetail),
}

/// 遮挡的提及详情（展示版 v1）。块 ID 可导航，不表示原始区间。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MentionDisplayV1 {
    pub projection: MentionProjectionVersion,
    pub mention: MentionRow,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence_evidence: Option<ConfidenceEvidence>,
    pub evidence: Vec<Evidence>,
    pub candidates: Vec<MentionRow>,
    pub children: Vec<MentionRow>,
    pub retired: bool,
    pub masked: bool,
}

/// 显式的展示版本标记，不与存储本体版本混用。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MentionProjectionVersion {
    MentionDisplayV1,
}

/// `doc show` 的抽取一节（D99 第 1 点）：状态、按类型的提及数、文档标签。只有计数、枚举与指纹。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DocExtraction {
    /// 最近一次抽取任务的状态；文档从没排过抽取任务为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("examples" = ["queued", "running", "done", "failed"]))]
    pub state: Option<String>,
    /// 最近一次抽取所用规则集的指纹；还没抽取过为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(pattern(r"^[0-9a-f]{64}$"))]
    pub ruleset: Option<String>,
    /// 生效的提及按实体类型的计数（墓碑不算）。
    #[serde(default)]
    pub mentions: Vec<TypeCount>,
    /// 带保留标记的提及数。
    #[serde(default)]
    pub flags: FlagCounts,
    /// 文档标签（墓碑不算）。
    #[serde(default)]
    pub tags: Vec<String>,
    /// 候选数达到每份文档上限而截断。
    #[serde(default)]
    pub truncated: bool,
    /// 被降噪压掉、不落库的候选数。
    #[serde(default)]
    pub suppressed: u64,
    /// 是否已做过分类（YARA）。
    #[serde(default)]
    pub classified: bool,
}

/// 本文件登记的契约（ARC-006）。新增对外类型时在这里加一行，再运行 `cargo xtask schema`。
pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::cli::ENVELOPE_VERSION;
    use crate::contract;
    vec![
        contract::<ExtractRunParams>("cli.extract-run-params", ENVELOPE_VERSION),
        contract::<ExtractSummary>("cli.extract-run", ENVELOPE_VERSION),
        contract::<ExtractStatusParams>("cli.extract-status-params", ENVELOPE_VERSION),
        contract::<ExtractStatus>("cli.extract-status", ENVELOPE_VERSION),
        contract::<RelaxedListParams>("cli.extract-relaxed-list-params", ENVELOPE_VERSION),
        contract::<RelaxedList>("cli.extract-relaxed-list", ENVELOPE_VERSION),
        contract::<MentionListParams>("cli.mention-list-params", ENVELOPE_VERSION),
        contract::<MentionList>("cli.mention-list", ENVELOPE_VERSION),
        contract::<MentionShowParams>("cli.mention-show-params", ENVELOPE_VERSION),
        contract::<MentionDetail>("cli.mention-show", ENVELOPE_VERSION),
        contract::<MentionDisplayV1>("cli.mention-display", 1),
        contract::<MentionShowOutput>("cli.mention-show-output", 1),
    ]
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn summary() -> ExtractSummary {
        ExtractSummary {
            op_id: "01900000-0000-7000-8000-0000000000bb".into(),
            trigger: ExtractTrigger::Manual,
            documents: 3,
            done: 2,
            failed: 1,
            timeout: 1,
            truncated: 0,
            mentions_new: 40,
            mentions_updated: 3,
            mentions_retired: 2,
            suppressed: 7,
            judgements_unjudged: 0,
            judgements_unpublished: 0,
            tags_new: 1,
            tags_retired: 0,
            classify: None,
            ruleset: "ab".repeat(32),
            canon_v: 1,
            interrupted: false,
            remaining: 0,
            stale_reasons: None,
            unavailable: None,
            registered_loss: None,
        }
    }

    #[test]
    fn ext_001_extract_summary_is_eq_and_round_trips() {
        // 只有整数、字符串与枚举：能派生 Eq（嵌进 ParseSummary）。
        fn assert_eq_impl<T: Eq>() {}
        assert_eq_impl::<ExtractSummary>();
        let value = serde_json::to_value(summary()).expect("序列化");
        assert!(value.get("classify").is_none());
        assert!(value.get("interrupted").is_none());
        assert!(value.get("unavailable").is_none());
        assert!(value.get("judgements_unjudged").is_none());
        assert!(value.get("stale_reasons").is_none());
        assert_eq!(value["remaining"], 0);
        assert_eq!(value["trigger"], "manual");
        assert_eq!(
            serde_json::from_value::<ExtractSummary>(value).expect("反序列化"),
            summary()
        );

        let mut full = summary();
        full.trigger = ExtractTrigger::Auto;
        full.classify = Some(ClassifySummary {
            documents: 2,
            done: 2,
            failed: 0,
            skipped_size: 1,
            engine_available: true,
            rules_too_large: false,
        });
        full.interrupted = true;
        full.remaining = 5;
        full.stale_reasons = Some(StaleReasons {
            rules_changed: 1,
            missing_model_terms: 2,
        });
        full.unavailable = Some(ExtractUnavailable::MetaNewer);
        full.judgements_unjudged = 3;
        full.judgements_unpublished = 1;
        let value = serde_json::to_value(&full).expect("序列化");
        assert_eq!(value["trigger"], "auto");
        assert_eq!(value["classify"]["skipped_size"], 1);
        assert_eq!(value["interrupted"], true);
        assert_eq!(value["unavailable"], "meta_newer");
        assert_eq!(
            serde_json::from_value::<ExtractSummary>(value).expect("反序列化"),
            full
        );
        for (unavailable, name) in [
            (ExtractUnavailable::MetaNewer, "meta_newer"),
            (ExtractUnavailable::RulesetInvalid, "ruleset_invalid"),
        ] {
            assert_eq!(
                serde_json::to_value(unavailable).expect("序列化"),
                json!(name)
            );
        }
    }

    #[test]
    fn ext_001_extract_params_reject_unknown_fields_and_default_to_optional() {
        assert_eq!(
            serde_json::from_value::<ExtractRunParams>(json!({})).expect("全部可省略"),
            ExtractRunParams::default()
        );
        assert!(
            serde_json::from_value::<ExtractRunParams>(json!({ "retry": true })).is_err(),
            "拒绝未知字段"
        );
        let params: ExtractRunParams =
            serde_json::from_value(json!({ "all": true, "stale": false, "doc": "doc_1" }))
                .expect("解析");
        assert!(params.all && !params.stale && params.doc.as_deref() == Some("doc_1"));
        assert_eq!(
            serde_json::from_value::<ExtractStatusParams>(json!({})).expect("全部可省略"),
            ExtractStatusParams::default()
        );
        assert!(serde_json::from_value::<ExtractStatusParams>(json!({ "x": 1 })).is_err());
        assert!(
            serde_json::from_value::<MentionShowParams>(json!({})).is_err(),
            "ID 必填"
        );
    }

    #[test]
    fn ers_002_extract_status_and_doc_extraction_round_trip() {
        let status = ExtractStatus {
            tasks: vec![TaskCount {
                state: "queued".into(),
                count: 2,
            }],
            failures: vec![ReasonCount {
                reason: "timeout".into(),
                count: 1,
            }],
            mentions: vec![TypeCount {
                entity_type: EntityType::Ip,
                count: 9,
            }],
            flags: FlagCounts {
                example: 1,
                partial: 2,
                unbound: 3,
            },
            tags: vec![TagCount {
                tag: "pii".into(),
                count: 4,
            }],
            documents_extracted: 5,
            documents_stale: 1,
            stale_reasons: None,
            ruleset: "cd".repeat(32),
            canon_v: 1,
            ontology_revision: 1,
            db_canon_v: Some(1),
            db_ontology_revision: None,
            yara_rules: 0,
            outdated_judgements: None,
            outdated_judgement_list: None,
        };
        let value = serde_json::to_value(&status).expect("序列化");
        assert!(value.get("outdated_judgements").is_none());
        assert!(value.get("outdated_judgement_list").is_none());
        assert_eq!(value["mentions"][0]["type"], "ip");
        assert_eq!(
            value["flags"],
            json!({ "example": 1, "partial": 2, "unbound": 3 })
        );
        assert!(value.get("db_ontology_revision").is_none());
        assert_eq!(
            serde_json::from_value::<ExtractStatus>(value).expect("反序列化"),
            status
        );

        let extraction = DocExtraction {
            state: Some("done".into()),
            ruleset: Some("ef".repeat(32)),
            mentions: vec![TypeCount {
                entity_type: EntityType::Credential,
                count: 2,
            }],
            flags: FlagCounts::default(),
            tags: vec!["pii".into()],
            truncated: false,
            suppressed: 0,
            classified: true,
        };
        let value = serde_json::to_value(&extraction).expect("序列化");
        assert_eq!(
            serde_json::from_value::<DocExtraction>(value).expect("反序列化"),
            extraction
        );
        assert_eq!(
            serde_json::from_value::<DocExtraction>(json!({})).expect("空的抽取一节"),
            DocExtraction::default()
        );
    }

    #[test]
    fn ers_002_mention_rows_round_trip_without_debug() {
        let row = MentionRow {
            id: "men_00000000000000000000000000000000".into(),
            document_id: "doc_11111111111111111111111111111111".into(),
            block_id: None,
            span: None,
            entity_type: EntityType::Phone,
            raw: "138****1234".into(),
            normalized: None,
            rule: Some("clairmap.identity/phone-masked".into()),
            confidence: 0.3,
            flags: vec![MentionFlag::Partial],
            parent: None,
            retired: false,
        };
        let list = MentionList {
            items: vec![row],
            next_cursor: None,
            masked: false,
        };
        let value = serde_json::to_value(&list).expect("序列化");
        assert_eq!(value["items"][0]["type"], "phone");
        assert_eq!(value["items"][0]["flags"], json!(["partial"]));
        assert!(value["items"][0].get("normalized").is_none());
        assert!(value.get("next_cursor").is_none());
        assert!(
            serde_json::from_value::<MentionList>(value).expect("反序列化") == list,
            "列表往返一致"
        );
        for (flag, name) in [
            (MentionFlag::Example, "example"),
            (MentionFlag::Partial, "partial"),
            (MentionFlag::Unbound, "unbound"),
        ] {
            assert_eq!(serde_json::to_value(flag).expect("序列化"), json!(name));
        }

        let detail = MentionDetail {
            mention: Mention {
                id: "men_00000000000000000000000000000000".into(),
                document_id: "doc_11111111111111111111111111111111".into(),
                block_id: "blk_00000000000000000000000000000000".into(),
                span: crate::common::Span { start: 0, end: 11 },
                entity_type: EntityType::Phone,
                raw: "138****1234".into(),
                normalized: String::new(),
                extractor: crate::ontology::Extractor {
                    id: "clairmap.rules".into(),
                    version: "1".into(),
                    rule: Some("clairmap.identity/phone-masked".into()),
                },
                confidence: 0.3,
                attributes: Vec::new(),
                parts: Vec::new(),
                parent: None,
                pack_version: Some("1.0.0".into()),
                canon_v: None,
            },
            evidence: vec![Evidence {
                document_id: "doc_11111111111111111111111111111111".into(),
                block_id: "blk_00000000000000000000000000000000".into(),
                span: Some(crate::common::Span { start: 0, end: 11 }),
            }],
            confidence_evidence: None,
            candidates: Vec::new(),
            children: Vec::new(),
            retired: false,
            masked: true,
        };
        let value = serde_json::to_value(&detail).expect("序列化");
        assert_eq!(value["mention"]["pack_version"], "1.0.0");
        assert!(value["mention"].get("canon_v").is_none());
        assert!(
            serde_json::from_value::<MentionDetail>(value).expect("反序列化") == detail,
            "详情往返一致"
        );

        let params: MentionListParams = serde_json::from_value(json!({
            "entity_type": "phone",
            "flag": "partial",
            "include_retired": true,
            "limit": 50
        }))
        .expect("解析");
        assert_eq!(params.entity_type, Some(EntityType::Phone));
        assert_eq!(params.flag, Some(MentionFlag::Partial));
        assert!(params.include_retired && params.limit == Some(50));
        assert!(
            serde_json::from_value::<MentionListParams>(json!({ "type": "phone" })).is_err(),
            "拒绝未知字段"
        );
    }
}
