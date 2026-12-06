//! 抽取长操作的执行器（ADR-0039 D93 第 3–8 点；由 s8-a1 实现）。
//!
//! 抽取在核心进程里跑：匹配线程各自一条只读连接，一个写线程按文档批量提交（一个写事务至多 64 份文档或 5 万行）；
//! 每份文档先在只读事务里取当前解析代次与块，匹配，写事务里核对代次与任务归属后写提及并结束尝试。
//! 超时（D101 第 4 点）整份不提交、记 `timeout`、不重试；Ctrl-C 中止时进行中的文档结果丢弃。
//!
//! 步骤 0 的骨架：[`run_extract`] 不认领任何任务，直接返回空的结果数据。

use std::time::Duration;

use clairmap_contracts::extract_cmd::{ExtractSummary, ExtractTrigger};

use crate::infra::db::SqlError;
use crate::infra::ids::HmacIds;
use crate::infra::vault::Vault;
use crate::modules::project::ProjectSession;

/// 抽取运行的范围（D93 第 5、7 点）。
#[allow(dead_code, reason = "切片 8 的接口冻结；s8-a1 实现并接入")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ExtractScope {
    /// 只消费队列里已排着的抽取任务（自动接续与不带选项的 `extract run`）。
    Queued,
    /// 为这一份文档排新代次，再消费（`--doc <ID>`）。
    Document(String),
    /// 为全部有当前 IR 的文档排新代次，再消费（`--all`）。
    All,
    /// 只为“上次抽取所用规则集指纹 ≠ 当前指纹”的文档排新代次，再消费（`--stale`）。
    Stale,
    /// 先把 `failed` 的抽取任务重新入队，再消费（`--retry-failed`）。
    RetryFailed,
}

/// 一次抽取运行的请求（命令层构造）。
#[allow(dead_code, reason = "切片 8 的接口冻结；s8-a1 实现并接入")]
pub(crate) struct ExtractRequest {
    /// 触发方式（审计 `trigger`）。
    pub(crate) trigger: ExtractTrigger,
    /// 范围。
    pub(crate) scope: ExtractScope,
    /// 匹配线程数（`extract.threads`；0 为自动）。
    pub(crate) threads: u32,
    /// 每份文档的时限（`extract.doc_timeout_secs`）。
    pub(crate) doc_timeout: Duration,
    /// 每份文档的候选提及数上限（`extract.max_mentions_per_doc`）。
    pub(crate) max_mentions: u32,
}

/// 抽取进度：只有计数。
#[allow(dead_code, reason = "切片 8 的接口冻结；s8-a1 实现并接入")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ExtractProgress {
    /// 本次运行认领的文档数（去重）。
    pub(crate) documents: u64,
    /// 已知总数（开始时是队列里的任务数）。
    pub(crate) total: u64,
    /// 已结束的文档数（任何结果）。
    pub(crate) completed: u64,
}

/// 抽取运行失败。错误信息是固定文字，不含资料的名称、路径与内容。
#[allow(dead_code, reason = "切片 8 的接口冻结；s8-a1 实现并接入")]
#[derive(Debug)]
pub(crate) enum ExtractRunError {
    /// 本项目已有存活的抽取长操作。
    Busy,
    /// 数据库或审计的错误。
    Store(SqlError),
    /// 库里的 `canon_v` 或 `ontology_revision` 比程序的大：拒绝运行（D94 第 6 点）。
    MetaNewer,
    /// 被 Ctrl-C 中止：进行中的文档不提交，长操作以 interrupted 收尾。
    Interrupted,
}

impl std::fmt::Display for ExtractRunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Busy => f.write_str("本项目已有一个抽取运行正在进行"),
            Self::Store(error) => write!(f, "抽取失败：{error}"),
            Self::MetaNewer => {
                f.write_str("库由更新的程序写入，抽取拒绝运行（运行 doctor 查看原因）")
            }
            Self::Interrupted => f.write_str("抽取已中止；已提交的文档保留，请稍后重试"),
        }
    }
}

impl std::error::Error for ExtractRunError {}

impl From<SqlError> for ExtractRunError {
    fn from(error: SqlError) -> Self {
        Self::Store(error)
    }
}

/// 消费本项目的抽取队列（ADR-0039 D93 第 3 点）。见模块文档。
///
/// - `session`：项目的写会话（调用方已按 `extract` 动作取得）；
/// - `vault`、`ids`：本项目的对象存储与确定性 ID 计算器（与 [`parse::run_parse`] 同样的会话与密钥参数）；
/// - `request`：触发方式、范围与预算；
/// - `progress`：进度回调，每份文档结束后调用一次；没有给时不报进度。
///
/// 步骤 0 的骨架：不认领任何任务，返回空的结果数据。TODO(s8-a1)。
///
/// [`parse::run_parse`]: crate::modules::parse::run_parse
#[allow(dead_code, reason = "切片 8 的接口冻结；s8-a1 实现并接入")]
pub(crate) fn run_extract(
    _session: &ProjectSession,
    request: &ExtractRequest,
    _vault: &Vault,
    _ids: &HmacIds,
    _progress: Option<&(dyn Fn(ExtractProgress) + Send + Sync)>,
) -> Result<ExtractSummary, ExtractRunError> {
    Ok(ExtractSummary {
        op_id: String::new(),
        trigger: request.trigger,
        documents: 0,
        done: 0,
        failed: 0,
        timeout: 0,
        truncated: 0,
        mentions_new: 0,
        mentions_updated: 0,
        mentions_retired: 0,
        suppressed: 0,
        tags_new: 0,
        tags_retired: 0,
        classify: None,
        ruleset: crate::modules::extract::status::EMPTY_RULESET_FP.to_string(),
        canon_v: clairmap_contracts::ontology::CANON_VERSION,
        interrupted: false,
        remaining: 0,
        unavailable: None,
    })
}
