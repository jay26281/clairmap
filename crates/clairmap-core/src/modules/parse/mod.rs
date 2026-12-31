//! 解析调度：把文件交给沙箱 worker 解析、校验 IR、重算块 ID、**IR 落库**（PRS-*、SBX-*；ADR-0034、ADR-0035）。
//!
//! [`run_parse`] 是命令层的入口（触发方式见 sandbox.md 第 14.3 节）。它是一个命令内的同步循环，挂法与导入相同：取写会话（调用方）、
//! 登记独占长操作 `parse`（`target` 为项目 ID）、逐任务提交；任务记 `done` 的那个写事务里把暂存的 IR 写进本模块的表（D54 第 4 点）。
//!
//! # 表（项目库，前缀 `prs_`，迁移 `migrations/0001_prs.sql`，L 类）
//!
//! | 表 | 内容 |
//! |---|---|
//! | `prs_result` | 每个（文档、代次）一行：状态（`current` / `superseded` / `unsupported`）、解析器与版本、识别出的格式与编码、声明扩展名、是否不符、质量标记、块数与略去量、对应的任务 |
//! | `prs_block` | 块：主键（文档、代次、到达序号），（文档、代次、块 ID）唯一 |
//! | `prs_external_ref` | 外部引用（PRS-005，只记录不访问） |
//! | `prs_password` | 项目的口令本（切片 5，ADR-0036 D63 第 4 点）：候选口令、加入时间、最近一次成功的时间与累计成功数 |
//!
//! 为什么是 L 类而不是 D 类见迁移文件的头注释（D54 第 8 点的“派生、不同步”落成 L 类：与本机任务表一一对应、换代整代删除）。
//!
//! # 子模块
//!
//! - `kinds`：扩展名 → 种类的分派表与族表（D51 第 3、4 点，D52 第 7 点；切片 5 起容器类格式派给 `container`，ADR-0036 D60 第 4 点）；
//! - `inputs`：[`Inputs`] 的真实现（经 `modules::ingest::parse_input` / `document_origin` 取数）；
//! - `passwords`：口令本的加入、列出、删除、取候选、记成功，与补上口令后 `blocked` 的重排（ADR-0036 D63）；
//! - `estimate`：按本机实测拟合耗时模型、估算一棵树还排着的任务要处理多久（ADR-0036 D62 第 3 点）；消费循环在容器任务提交
//!   子文件之后用它判断要不要提醒（`run::Run::check_tree`），并给进度事件剩余时间；
//! - `lane`：消费循环与 broker 之间的一层（[`Lane`]），成功时在同一写事务里 [`commit_staged`]；
//! - `run`：消费循环（规范第 14.2 节的运行序列）；
//! - `detail`：审计 `detail`；
//! - `store`（私有）：`prs_` 表的 SQL。
//!
//! # 公开接口（切片 4 冻结）
//!
//! - 写入（只在消费循环的写事务里，经 `Lane::commit`）：[`commit_staged`]、[`commit_unsupported`]；
//! - 只读（命令层 `doc show` / `doc list` / `parse status`）：[`detail_parts`]、[`document_parse_states`]、[`status_report`]；
//! - 重新入队（命令层 `doc reparse`、`parse run --retry-failed`、D51 第 6 点的自动重排）：[`requeue_document`]、[`requeue_unsupported`]
//!   与逐族调用它的 [`requeue_all_unsupported`]，外加 `infra::jobs` 的 `requeue_failed`；
//! - 结果数据与一次性提示：[`ParseOutcome`]（规范第 14.6 节）由命令层转成契约与提示；提示文字在命令层拼，这里只有计数、枚举与
//!   产品自己的卷路径。切片 5 起另带本次运行的暂缓数、发布的子文件数与耗时估算；
//! - 切片 8 的抽取读接口（ADR-0039 D93 第 2、3 点）：[`current_ir`]、[`ir_blocks_after`]、[`ir_external_refs`]、
//!   [`is_current_generation`]、[`documents_with_ir`]；[`commit_staged`] 成功后在同一事务里排抽取任务；
//! - 切片 5 的接口：[`commit_blocked`]（`password_required` 的提交：D63 第 3 点）、[`requeue_blocked`]、[`document_hints`]、
//!   `passwords::*`、`estimate::*`（耗时估算，D62 第 3 点）；长树提醒的交互钩子是 `commands::ParsePrompts`，由命令层经
//!   [`ParseRequest`] 交来；暂缓的任务用 `infra::jobs` 的 `hold_tree` / `resume_held`。
//!
//! # 运行序列（第 14.2 节）与它对 [`Dispatcher`] 的调用约定
//!
//! 1. `prepare` 恰好一次：探测、白名单、读回、预计等级、卷自检、预启动。返回 [`RunAbort`] 时不取任何任务，记一对 begin / failed
//!    事件（`error_class` 为运行级原因），返回 [`ParseError::Unavailable`]。**`prepare` 在登记长操作之前调用**，这样 begin 事件才能记
//!    预计等级（规范第 14.5 节要求 begin 记预计等级，而第 14.2 节把探测排在登记之后，两者只能取其一：这里取“begin 事件完整”，
//!    代价是 `prepare` 中止的运行也记一对 begin / failed，而规范第 14.2 节第 5 步本来也要求如此）。
//! 2. 登记长操作；另一个消费运行存活时 [`ParseError::Conflict`]（`begin_op` 已记 `op_conflict`）。
//! 3. 循环：按取任务顺序认领（`infra::jobs::claim_next`，本次运行待重试的排在最后），为任务构造派发，`submit`；`submit` 交还任务
//!    （`Busy`）时先 `next` 取一个结果再重交；没有任何进行中的任务时仍然 `Busy`，按 `worker_unavailable` 释放任务并停止取新任务。
//!    `next` 返回的结果在一个写事务里 `finish`（带条件），成功时在同一事务里发布暂存的子文件；改派在同一事务里换一次尝试，再 `submit`
//!    派给目标种类。运行级原因的结果：不再取新任务，已认领未派出的任务放回队列，进行中的照常取完，然后以该原因中止。
//! 4. 队列空、达到数量限制或中止：`shutdown` 恰好一次（`prepare` 失败、登记冲突、数据库忙中止时同样调用），然后记 done 或 failed。
//!
//! 全部方法在调用方的同一个线程里调用；`next` 只在至少有一个已 `submit` 而未取回的任务时调用。
//!
//! # 数据库忙与中断
//!
//! 每个写事务遇到数据库忙时带退避重试，总期限与导入相同（5 分钟）；到期仍忙则 `shutdown`、以 `db_busy` 中止。`parse` 长操作收尾的事务
//! 在同一事务里把它名下仍在 `running` 的任务改回 `queued`、尝试记 `interrupted`（`infra::db::ops`），进程被杀时由启动恢复做同样的事
//! （第 12.7、14.4 节）。
//!
//! # 审计
//!
//! 每次消费运行在项目链只记 begin 与 done（或 failed）两条事件，`detail` 只含常量键、枚举与有界整数（[`detail`]）；逐任务的细节在
//! 尝试记录里（`job_attempt`，规范第 13 节）。资料的名称、路径与内容不进事件、错误信息与日志（LOG-004）。
//!
//! 业务模块（ARC-005）：任务表只经 `infra::jobs` 访问；本模块没有自己的表。

mod detail;
mod estimate;
mod inputs;
mod kinds;
mod lane;
mod ocr_cache;
mod passwords;
pub(crate) mod read_as;
pub(crate) mod reading_revision;
mod run;
mod store;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::sync::Arc;

use clairmap_contracts::config::SandboxLevel;
use clairmap_contracts::ingest::DocumentHints;
use clairmap_contracts::ir::{
    BlockKind, ExternalRefKind, HiddenReason, Locator, QualityFlag, RevisionChange, TextEncoding,
    TextOrigin,
};
use clairmap_contracts::parse_cmd::codes::{doc_parse, task as task_code};
use clairmap_contracts::parse_cmd::{
    ChainAttempt, ChainStage, DocDetailChain, DocDetailParse, FailedDocument, FailedPage,
    FormatStats, MemberCounts, ParseStatus, ReasonCount, TaskCount,
};
use clairmap_contracts::system::MinLevelSource;
use clairmap_contracts::worker::{AttemptResult, MagicFamily, Missing, NetBasis, Reason};

pub(crate) use self::estimate::Estimate;
pub(crate) use self::inputs::SessionInputs;
pub(crate) use self::kinds::{ALL_FAMILIES, extension_mismatch, kind_for_family};
#[allow(unused_imports, reason = "InputSpec 只有 inputs 与测试经这里用")]
pub(crate) use self::lane::{InputSpec, Inputs};
#[allow(unused_imports)]
pub(crate) use self::passwords::{
    PasswordAdded, PasswordError, PasswordListOutput, RemoveTarget, TaskCandidates, add_password,
    list_passwords, note_password_success, password_snapshot, remove_password, task_candidates,
    wxapkg_appids,
};
#[cfg(test)]
pub(crate) use self::run::ParseFault;
use crate::infra::db::{
    DbError, Migration, ModuleMigrations, Query, SqlError, TableClass, TableSpec, Tx,
};
use crate::infra::ids::HmacIds;
use crate::infra::jobs::{self, Claimed, LatestTask, RunCounts, TaskState, reason_class};
use crate::infra::sandbox::{AttemptOutcome, Dispatcher, RunAbort, RunContext, StagedIr};
use crate::infra::vault::Vault;
use crate::modules::ingest::{STAGING_STALE, StateProbe};
use crate::modules::project::ProjectSession;

// ---------------------------------------------------------------------------------------------
// 迁移与表登记、状态常量
// ---------------------------------------------------------------------------------------------

/// 本模块在项目库里的表与类别：五张都是 L 类（见迁移文件头注释；口令本见 `0002_password.sql`，OCR 缓存见
/// `0003_ocr_cache.sql`）。
const PROJECT_TABLES: &[TableSpec] = &[
    TableSpec::table("prs_result", TableClass::L),
    TableSpec::table("prs_block", TableClass::L),
    TableSpec::table("prs_external_ref", TableClass::L),
    TableSpec::table("prs_password", TableClass::L),
    TableSpec::table("prs_ocr_cache", TableClass::L),
];

/// 项目库里的解析模块迁移（模块键 `prs`）。
pub(crate) static PROJECT_MIGRATIONS: ModuleMigrations = ModuleMigrations {
    module: "prs",
    tables: PROJECT_TABLES,
    steps: &[
        Migration {
            version: 1,
            name: "results",
            sql: include_str!("migrations/0001_prs.sql"),
        },
        Migration {
            version: 2,
            name: "password",
            sql: include_str!("migrations/0002_password.sql"),
        },
        Migration {
            version: 3,
            name: "ocr_cache",
            sql: include_str!("migrations/0003_ocr_cache.sql"),
        },
        Migration {
            version: 4,
            name: "read_as",
            sql: include_str!("migrations/0004_read_as.sql"),
        },
        Migration {
            version: 5,
            name: "reading_revision",
            sql: include_str!("migrations/0005_reading_revision.sql"),
        },
    ],
};

/// 结果行的状态：生效（最新一代成功）。与 `clairmap_contracts::parse_cmd::codes::result::CURRENT` 同值。
pub(crate) const RESULT_CURRENT: &str = "current";
/// 结果行的状态：被新一代取代（块已删，只留摘要行）。
pub(crate) const RESULT_SUPERSEDED: &str = "superseded";
/// 结果行的状态：认得出但这一版不能解析（没有块）。
pub(crate) const RESULT_UNSUPPORTED: &str = "unsupported";

/// 消费运行的触发方式（begin 事件的 `trigger`，规范第 14.5 节）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trigger {
    /// `import` 提交之后接着消费。
    Import,
    /// `note add` 提交之后接着消费。
    Note,
    /// `parse run` 手动消费。
    Manual,
    /// `doc reparse` 重新入队后消费。
    Reparse,
    /// `password add` 之后（本项目 `blocked` 的任务以新代次入队后接着消费；ADR-0036 D63 第 4 点，切片 5）。
    Password,
    /// `parse run --resume-held`（先放回暂缓的任务再消费；ADR-0036 D62 第 3 点，切片 5）。
    Resume,
}

impl Trigger {
    /// 审计 detail 里的枚举值。
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Import => "import",
            Self::Note => "note",
            Self::Manual => "manual",
            Self::Reparse => "reparse",
            Self::Password => "password",
            Self::Resume => "resume",
        }
    }
}

/// 解析小批的计时及协作信号。
pub(crate) struct ParseSlice<'a> {
    /// 从沙箱准备与长操作登记完成后计时。
    pub(crate) time: std::time::Duration,
    /// 让行或总预算到期时停止认领，收尾已派发的任务。
    pub(crate) stop: Option<&'a (dyn Fn() -> bool + Sync)>,
}

/// 一次消费运行的请求（命令层构造）。
pub(crate) struct ParseRequest<'a> {
    /// 触发方式。
    pub(crate) trigger: Trigger,
    /// 至多认领多少个不同的任务（`parse run` 的数量限制）；`None` 为直到队列空。本次运行里的重试不另算。
    pub(crate) limit: Option<u64>,
    /// 流水线时间片；普通解析消费没有此限制。
    pub(crate) batch_time: Option<ParseSlice<'a>>,
    /// 交给 broker 的运行上下文（产品位置、项目目录、生效的沙箱配置）。
    pub(crate) run: RunContext<'a>,
    /// `sandbox.min_level` 来自哪一层（审计的 `min_level_source`）。
    pub(crate) min_level_source: MinLevelSource,
    /// 项目状态探针：登记长操作之后复核项目没有被并发归档或删除（规则同导入，见 `ingest::StateProbe`）；没有给时不复核。
    pub(crate) state_probe: Option<StateProbe>,
    /// 进度回调（D55 第 7 点）：每个任务结束后调用一次；没有给时不报进度。
    pub(crate) progress: Option<&'a (dyn Fn(ParseProgress) + Send + Sync)>,
    /// 交互钩子（ADR-0036 D62 第 3 点、D63 第 5 点）：长树的确认与结束前的口令提示。命令层给适配层接上的那一个，或按配置键
    /// `parse.on_long_tree` 构造的非交互实现。
    pub(crate) prompts: Arc<dyn crate::commands::ParsePrompts>,
    /// `parse.confirm_minutes` 的生效值（分钟；0 为从不提醒）。
    pub(crate) confirm_minutes: u32,
    /// 故障注入（只在测试构建里存在）。
    #[cfg(test)]
    pub(crate) fault: Option<Arc<ParseFault>>,
}

/// 消费运行的结果数据（规范第 14.6 节）：触发解析的命令据此填结果数据与一次性提示。只有枚举、有界整数与产品自己的卷路径。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParseOutcome {
    /// 本次运行的操作 ID（审计 `detail.op_id`）。
    pub(crate) op_id: String,
    /// 汇总计数（与 done 事件相同）。
    pub(crate) counts: RunCounts,
    /// 本次最低的实际等级；本次没有任何 worker 结束时取预计等级。
    pub(crate) sandbox_level: SandboxLevel,
    /// 是否低于本平台在 M1 能达到的最高等级（Windows L3，Linux L2）。为真时命令层给一条提示（第 5.4 节）。
    pub(crate) degraded: bool,
    /// 缺失项代号（实际的并集；没有 worker 时为预计），有序。
    pub(crate) missing: Vec<Missing>,
    /// 本次各 worker 里最弱的 N 的依据；没有 worker 为 `None`。
    pub(crate) net_basis: Option<NetBasis>,
    /// Windows：沙箱挡不住的卷的盘符或挂载路径（第 3.8 节规则 1，只提醒）；没有时为空。不进审计。
    pub(crate) exposed_volumes: Vec<String>,
    /// 与 `exposed_volumes` 同序的文件系统名（如 `FAT32`；取不到为空）：只给一次性提示用，不进结果数据与审计。
    pub(crate) exposed_file_systems: Vec<Option<String>>,
    /// Windows：第二次卷自检（另插着的卷）没有答复的根数；不为 0 时提醒“有卷未能检查”（第 3.8 节）。Linux 恒为 0。
    pub(crate) unchecked_roots: u32,
    /// Windows：要检查的根目录超过 256 项，超出的部分没有检查（第 3.8 节）。只在提示里说明。
    pub(crate) volume_list_truncated: bool,
    /// 因数量限制停止，且队列里确实还有任务。
    pub(crate) limit_reached: bool,
    /// 本次运行里被暂缓（进 `held`）的任务数（ADR-0036 D62 第 3 点；交互终端里用户选了“暂缓”，或非交互且
    /// `parse.on_long_tree = hold`）。
    pub(crate) held: u64,
    /// 本次运行里展开并发布为文档的子文件数（ADR-0036 D61 第 1 点）。
    pub(crate) children_published: u64,
    /// 耗时估算（ADR-0036 D62 第 3 点）：本次运行有容器任务提交过子文件、且报进度或提醒阈值不为 0 时才有；是整个队列里
    /// 还排着的任务（含暂缓的）的预计耗时。
    pub(crate) estimate: Option<Estimate>,
}

/// 解析进度（D55 第 7 点、D68 第 6 点）：每次消费运行在每个任务结束后发一次（回调在消费循环的线程上）。只有计数。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ParseProgress {
    /// 本次运行认领过的任务数（去重）。
    pub(crate) taken: u64,
    /// 已知总数：开始时是队列里的任务数，运行期间新入队的子文件累计上去，只增不减（已结束的尝试数 + 进行中的任务数 +
    /// 还排着的任务数的最大值）。
    pub(crate) total: u64,
    /// 已结束的任务数（任何结果）。
    pub(crate) completed: u64,
    /// 按本机速度估算的剩余时间（秒，已按并发数折算；不报进度或估算不可用时为 0）。
    pub(crate) remaining_secs: u64,
}

/// 消费运行失败。错误信息是固定文字，不含资料的名称、路径与内容。
#[derive(Debug)]
pub(crate) enum ParseError {
    /// 沙箱拒绝（`prepare` 中止：`sandbox_unavailable`、`location_unprotected`、`worker_unavailable`）：没有取任何任务，任务留在
    /// `queued`。命令层错误码 `SANDBOX_UNAVAILABLE`；自动消费只给提示（第 14.3 节）。
    Unavailable {
        /// broker 给出的中止原因与情形。
        abort: RunAbort,
    },
    /// 运行中途某次启动遇到运行级原因：不再取新任务，进行中的已取完。已处理的任务保留。命令层错误码 `SANDBOX_UNAVAILABLE`。
    Stopped {
        /// 运行级原因。
        reason: Reason,
        /// 已经处理的部分。
        partial: Box<ParseOutcome>,
    },
    /// 本项目已有存活的消费运行（`op_conflict`）。命令层：`parse run` 报 `CONFLICT`，自动消费只给提示。
    Conflict,
    /// 登记之后复核发现项目已归档（`project_archived`，命令层在全局链记 `denied`）。
    Archived,
    /// 登记之后复核发现项目状态变了或读不到（`state_changed`、`state_unknown`、`project_gone`）。
    StateChanged {
        /// 失败事件的 `error_class`。
        error_class: &'static str,
    },
    /// 数据库忙到期限（`db_busy`）：已提交的任务保留，进行中的回到队列。可重试。
    Busy,
    /// 数据库或审计的其他错误。
    Db(DbError),
    /// 测试：模拟进程在运行中途被杀（不记任何事件，长操作的登记与锁文件原样留下）。
    #[cfg(test)]
    Crashed,
}

impl ParseError {
    /// 失败的短标识；登记之后复核项目状态失败时它就是失败事件的 `error_class`，测试核对其余情形与事件里写的一致。
    pub(crate) fn class(&self) -> &'static str {
        match self {
            Self::Unavailable { abort } => reason_class(abort.reason),
            Self::Stopped { reason, .. } => reason_class(*reason),
            Self::Conflict => "op_conflict",
            Self::Archived => crate::modules::project::PROJECT_ARCHIVED_CLASS,
            Self::StateChanged { error_class } => error_class,
            Self::Busy => "db_busy",
            Self::Db(DbError::Audit(_)) => "audit_error",
            Self::Db(_) => "db_error",
            #[cfg(test)]
            Self::Crashed => "interrupted",
        }
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable { .. } => {
                f.write_str("沙箱不可用，文件解析没有开始（运行 doctor 查看原因）")
            }
            Self::Stopped { .. } => f.write_str(
                "解析中途沙箱或 worker 不可用，已停止；已完成的结果保留（运行 doctor 查看原因）",
            ),
            Self::Conflict => f.write_str("本项目已有一个解析运行正在进行"),
            Self::Archived => f.write_str("项目已归档，不能解析"),
            Self::StateChanged { .. } => {
                f.write_str("项目的状态在解析开始时发生了变化，解析没有开始")
            }
            Self::Busy => {
                f.write_str("项目库长时间被占用，解析已中止；已完成的结果保留，请稍后重试")
            }
            Self::Db(error) => write!(f, "解析失败：{error}"),
            #[cfg(test)]
            Self::Crashed => f.write_str("模拟的进程中断"),
        }
    }
}

impl std::error::Error for ParseError {}

impl From<DbError> for ParseError {
    fn from(error: DbError) -> Self {
        match error {
            DbError::Busy { .. } => Self::Busy,
            DbError::OpConflict => Self::Conflict,
            other => Self::Db(other),
        }
    }
}

/// 消费本项目的解析队列（规范第 14 节）。见模块文档的运行序列与对 [`Dispatcher`] 的调用约定。
///
/// - `session`：项目的写会话（调用方已按 `parse` 动作取得，归档项目在那里被拒绝）；
/// - `vault`、`ids`：本项目的对象存储与确定性 ID 计算器，派发与暂存的子文件借用它们（所以由调用方持有，活得比 `dispatcher` 长）；
/// - `inputs`：按文档 ID 查输入对象与 worker 种类、按魔数族查改派目标（种类登记随切片 4）；
/// - `dispatcher`：broker（真实现是 `infra::sandbox::pool::Broker`）。
pub(crate) fn run_parse<'v, D: Dispatcher<'v>>(
    session: &ProjectSession,
    request: &ParseRequest<'_>,
    vault: &'v Vault,
    ids: &'v HmacIds,
    inputs: &dyn Inputs,
    dispatcher: &mut D,
) -> Result<ParseOutcome, ParseError> {
    // 清扫失败（权限、占用）不影响解析：崩溃运行遗留的暂存文件只是占点空间（规范第 12.7 节）。
    let _ = vault.sweep_staging(STAGING_STALE);
    let mut lane =
        lane::DispatcherLane::new(dispatcher, &request.run, vault, ids, inputs, &session.db);
    // `expand` 批次的收尾（D61 第 4 点）在消费循环收尾长操作的同一个写事务里（`Lane::settle_run`）：记 `done` 与批次记 `done`
    // 要么都成、要么都不成；运行以任何方式中止（含冲突、沙箱不可用）也在那里收尾（模拟崩溃的测试路径除外，那与真崩溃一样
    // 留给启动恢复）。
    run::execute(session, request, &mut lane)
}

// ---------------------------------------------------------------------------------------------
// 提交（D54 第 4、5 点；只在消费循环把任务记 done / unsupported 的写事务里调用）
// ---------------------------------------------------------------------------------------------

/// 把一个任务成功暂存的 IR 写进 `prs_*`（任务记 `done` 的同一个写事务里；条件提交已经成功）：
///
/// 1. 写结果行 `prs_result`（状态 `current`；解析器、识别出的格式与编码取自 `ir.head`，质量标记取自 `ir.quality`，块数与略去量
///    取自 `ir.stats` 与 `outcome`）；
/// 2. 逐块写 `prs_block`：块按到达顺序从暂存里流式读出（内存或加密暂存文件），一批至多 64 块且文本合计至多 1 MiB 就写出去，
///    内存只有一批；`parent` 的到达序号落成 `parent_seq`。暂存读回失败（认证、文件被删）为 `SqlError::row_shape`
///    （[`store_reason`] 映射成原因，调用方放弃这次结果，事务回滚）；
/// 3. 写 `prs_external_ref`；
/// 4. 把上一代（代次小于本代、状态 `current` 的那一行）改成 `superseded` 并**删掉它的块与外部引用**（D54 第 5 点）；
///    上一代的 `unsupported` 行同样让位（删掉，它没有块）；`superseded` 的更旧各行不动。
///
/// 不改任务表：那由 `jobs::finish_with_budget` 在同一事务的前面做了。本函数不读 `ing_` / `job_` 表（排抽取任务只写 `job_` 表）。
///
/// `read_as_table` 是派发时的快照：用户指定按表格读（D201）。读法摘要与 IR 在同一事务写下。
pub(crate) fn commit_staged_read_as(
    tx: &mut Tx<'_>,
    claimed: &Claimed,
    outcome: &AttemptOutcome,
    ir: &mut StagedIr<'_>,
    read_as_table: bool,
) -> Result<(), SqlError> {
    // 边界要与被取代的那一代比较，先于写入与取代读出。
    let from = store::read_as_boundary(
        &tx.query_view(),
        &claimed.subject_id,
        claimed.generation,
        read_as_table,
    )?;
    let changed = jobs::is_changed_parse(&tx.query_view(), &claimed.task_id)?;
    let old_ocr = if changed {
        reading_revision::source(&tx.query_view(), &claimed.subject_id)?
            .map_or(0, |(_, count)| count)
    } else {
        0
    };
    let cells = write_staged(tx, claimed, outcome, ir, RESULT_CURRENT, true)?;
    reading_revision::record(
        tx,
        &claimed.subject_id,
        claimed.generation,
        &ir.head.parser.id,
    )?;
    if old_ocr != 0
        && (ir.quality.contains(&QualityFlag::OcrSkipped)
            || reading_revision::ocr_blocks(
                &tx.query_view(),
                &claimed.subject_id,
                claimed.generation,
            )? < old_ocr)
    {
        return Err(SqlError::row_shape(0));
    }
    let content = (read_as_table && ir.head.detected == "tsv").then(|| cells.content());
    if read_as_table || from.is_some() {
        store::set_read_as(
            tx,
            &claimed.subject_id,
            claimed.generation,
            read_as_table,
            from,
            content,
        )?;
    }
    // IR 写入成功之后、在同一个写事务里排抽取任务（ADR-0039 D93 第 2 点）：解析模块只多这一行，不依赖抽取模块。
    // 已有排队的抽取任务时不重复入队；`unsupported`、`blocked` 的结果没有可抽取的当前代，不入队。
    if changed {
        jobs::enqueue_changed_extract(tx, &claimed.subject_id, false)?;
    } else {
        jobs::enqueue_next(tx, jobs::JobKind::Extract, &claimed.subject_id)?;
    }
    crate::modules::search::invalidate(
        tx,
        &claimed.subject_id,
        &[crate::modules::search::Channel::Ir],
    )?;
    Ok(())
}

/// 同 [`commit_staged_read_as`]，按默认规则派发的结果（示例数据与测试用）。
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn commit_staged(
    tx: &mut Tx<'_>,
    claimed: &Claimed,
    outcome: &AttemptOutcome,
    ir: &mut StagedIr<'_>,
) -> Result<(), SqlError> {
    commit_staged_read_as(tx, claimed, outcome, ir, false)
}

/// 逐块落库时顺带记下的单元格情况（D201）：有没有非空单元格、有没有落在第一列之后的。
#[derive(Debug, Default, Clone, Copy)]
struct TableCells {
    any: bool,
    later: bool,
}

impl TableCells {
    fn note(&mut self, kind: &BlockKind, text: &str) {
        if let BlockKind::TableCell { column, .. } = kind
            && !text.is_empty()
        {
            self.any = true;
            self.later |= *column > 0;
        }
    }

    /// `prs_result.read_as_table_content` 的取值。
    fn content(self) -> &'static str {
        match (self.any, self.later) {
            (_, true) => "other_columns",
            (true, false) => "first_column_only",
            (false, false) => "empty",
        }
    }
}

/// 把暂存的 IR 写进 `prs_*` 的公共部分（[`commit_staged`] 与 [`commit_blocked`] 共用）：结果行、逐块的 `prs_block`、
/// `prs_external_ref`；`supersede` 为真时把上一代改成 `superseded` 并删它的块。
fn write_staged(
    tx: &mut Tx<'_>,
    claimed: &Claimed,
    outcome: &AttemptOutcome,
    ir: &mut StagedIr<'_>,
    state: &str,
    supersede: bool,
) -> Result<TableCells, SqlError> {
    let document_id = claimed.subject_id.as_str();
    let generation = claimed.generation;
    let quality = serde_json::to_string(&ir.quality).unwrap_or_else(|_| "[]".to_string());
    store::insert_result(
        tx,
        &store::NewResult {
            document_id,
            generation,
            state,
            task_id: &claimed.task_id,
            parser_id: Some(&ir.head.parser.id),
            parser_version: Some(&ir.head.parser.version),
            detected: Some(&ir.head.detected),
            // 二进制文档没有编码（列为空），不是空串
            encoding: ir.head.encoding.map(TextEncoding::as_str),
            declared_extension: ir.head.declared_extension.as_deref(),
            extension_mismatch: ir.head.extension_mismatch,
            quality: Some(&quality),
            blocks: u64::from(ir.blocks.len()),
            omitted_blocks: outcome.omitted_blocks,
            omitted_bytes: ir.stats.omitted_bytes,
            external_refs: ir.external_refs.len() as u64,
        },
    )?;
    let mut cells = TableCells::default();
    let mut batch = store::BlockBatch::new();
    for block in ir
        .iter_blocks()
        .map_err(|_| corrupt("prs_block", "暂存读回失败"))?
    {
        let block = block.map_err(|_| corrupt("prs_block", "暂存读回失败"))?;
        cells.note(&block.kind, &block.text);
        batch.add(
            tx,
            &store::NewBlock {
                document_id,
                generation,
                seq: block.index,
                block_id: &block.id,
                parent_seq: block.parent,
                kind: &block.kind,
                text: &block.text,
                locator: &block.locator,
                hidden: block.hidden,
                origin: block.origin,
                confidence: block.confidence,
            },
        )?;
    }
    batch.flush(tx)?;
    for (seq, reference) in ir.external_refs.iter().enumerate() {
        store::insert_external_ref(
            tx,
            &store::NewExternalRef {
                document_id,
                generation,
                seq: seq as u32,
                kind: reference.kind,
                target: &reference.target,
                block_seq: reference.block,
            },
        )?;
    }
    if supersede {
        supersede_previous(tx, document_id, generation)?;
    }
    Ok(cells)
}

/// 任务以 `unsupported` 结束且 worker 给出了识别出的族（D51 第 5 点）：写一行没有块的结果行（状态 `unsupported`，`detected` 是族名，
/// `extension_mismatch` 按 `kinds::extension_mismatch` 算），不碰上一代生效的结果（新一代失败时旧结果原样保留）。
pub(crate) fn commit_unsupported(
    tx: &mut Tx<'_>,
    claimed: &Claimed,
    outcome: &AttemptOutcome,
    family: MagicFamily,
    declared_extension: Option<&str>,
) -> Result<(), SqlError> {
    let _ = outcome;
    let detected = serde_json::to_value(family)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_default();
    store::insert_result(
        tx,
        &store::NewResult {
            document_id: &claimed.subject_id,
            generation: claimed.generation,
            state: RESULT_UNSUPPORTED,
            task_id: &claimed.task_id,
            parser_id: None,
            parser_version: None,
            detected: Some(&detected),
            encoding: None,
            declared_extension,
            extension_mismatch: extension_mismatch(declared_extension, family),
            quality: None,
            blocks: 0,
            omitted_blocks: 0,
            omitted_bytes: 0,
            external_refs: 0,
        },
    )
}

/// 任务以 `password_required` 结束（文件已加密、候选口令都不对或没有；ADR-0036 D63 第 3 点）：把已经发出的 IR 与子文件落库，
/// **任务记 `blocked`**（不是 `done`；条件满足后以新代次重新展开）。与 [`commit_staged`] 的区别：
///
/// - 结果行写 `prs_result`，`state = current`、质量标记含 `password_required`，块与外部引用照常写入（部分加密的容器先展开
///   能展开的：成员清单就是线索）；但**不取代上一代**（[`supersede_previous`] 不调用）：旧一代的结果原样保留，
///   `doc show` 仍显示旧一代；没有旧一代时这一行就是最新结果（`detected`、质量标记可读）；
/// - 子文件照常发布并登记（未加密的成员），`record_children` 同样调用；
/// - 任务状态由调用方在同一事务里经 `jobs::finish_with_budget` 记 `blocked`，尝试结果 `blocked`；
///   `done.password_index` 有值时，调用方先在同一事务里 `passwords::note_password_success`。
///
pub(crate) fn commit_blocked(
    tx: &mut Tx<'_>,
    claimed: &Claimed,
    outcome: &AttemptOutcome,
    ir: &mut StagedIr<'_>,
) -> Result<(), SqlError> {
    // 质量标记必含 `password_required`（会话已按协议核对；这里再兜底一次，结果行里一定有）。
    if !ir.quality.contains(&QualityFlag::PasswordRequired) {
        ir.quality.push(QualityFlag::PasswordRequired);
    }
    // 与 `commit_staged` 相同的写入，但不取代上一代：旧一代的结果原样保留，`doc show` 仍显示旧一代。
    // 等口令的结果不记读法，也不推进读法的边界（D201）。
    write_staged(tx, claimed, outcome, ir, RESULT_CURRENT, false).map(|_| ())
}

/// 补上口令之后以新代次重新入队（ADR-0036 D63 第 4 点，`password add` 之后调用）：把本项目 `blocked` 的任务里“最新一代仍是
/// `blocked`”的文档各以代次加一重新入队（同 [`requeue_document`] 的规则），`document` 为 `Some` 时只重排那个文档。
/// 已有排队或运行中的新一代的文档不动（`blocked_subjects` 只给“最新一代仍是 `blocked`”的）。返回重新入队的文档数。
pub(crate) fn requeue_blocked(
    tx: &mut Tx<'_>,
    document: Option<&str>,
    limit: u64,
) -> Result<u64, SqlError> {
    let subjects = jobs::blocked_subjects(&tx.query_view(), document, limit)?;
    let mut requeued = 0;
    for (subject, generation) in subjects {
        let next = generation.saturating_add(1);
        let changed = jobs::changed_parse_generation(&tx.query_view(), &subject, generation)?;
        if jobs::requeue(tx, &subject, next)? {
            if changed {
                jobs::tag_changed_parse(tx, &subject, next)?;
            }
            crate::modules::navigation::refresh(tx, &subject, false)?;
            requeued += 1;
        }
    }
    Ok(requeued)
}

/// 新一代写入之后处理旧代次：比 `generation` 小的各行里，`current` 的改成 `superseded` 并删掉它的块与外部引用（D54 第 5 点），
/// `unsupported` 的删掉（它没有块，让位给新的结果）。更旧各代只留摘要行。
fn supersede_previous(tx: &mut Tx<'_>, document_id: &str, generation: u32) -> Result<(), SqlError> {
    let previous: Vec<(u32, String)> = tx.query_all(
        "SELECT generation, state FROM prs_result WHERE document_id = ?1 AND generation < ?2 \
         AND state IN ('current', 'unsupported')",
        &[
            crate::infra::db::Param::from(document_id),
            crate::infra::db::Param::from(i64::from(generation)),
        ],
        |row| Ok((store::to_u32(row.get_i64(0)?), row.get_text(1)?)),
    )?;
    for (previous_generation, state) in previous {
        if state == RESULT_UNSUPPORTED {
            store::delete_generation(tx, document_id, previous_generation)?;
        } else {
            store::mark_superseded(tx, document_id, previous_generation)?;
            store::delete_blocks(tx, document_id, previous_generation)?;
        }
    }
    Ok(())
}

/// 库里的列不合契约或暂存读回失败：按 `Other` 报错（只带列号，不带行内容），调用方映射为 `internal`（事务回滚，下一次重来）。
fn corrupt(table: &'static str, why: &'static str) -> SqlError {
    let _ = (table, why);
    SqlError::row_shape(0)
}

/// SQL 失败 → 尝试原因（规范第 12.5 节）：忙与约束之外的失败按 `internal`（可重试，任务回队列）；`corrupt` 的那些也是 `internal`
/// 与 `integrity` 之间取 `internal`（事务回滚，下一次重来）。
pub(crate) fn store_reason(error: &SqlError) -> Reason {
    match error.kind() {
        crate::infra::db::SqlErrorKind::Busy => Reason::Internal,
        _ => Reason::Internal,
    }
}

// ---------------------------------------------------------------------------------------------
// 只读接口（命令层：doc show、doc list、parse status）
// ---------------------------------------------------------------------------------------------

/// `doc show` 的三块扩展数据（D55 第 5 点）：解析摘要、处理链、可选的一页内容。不实现 `Debug`（内容块的文本是资料内容）。
#[derive(Clone, PartialEq)]
pub(crate) struct DetailParts {
    /// 最新一代的解析摘要；没有任何结果行为空。
    pub parse: Option<DocDetailParse>,
    /// 处理链；文档从没入过队为空。入过队而尚无尝试记录（任务还在队列里）时 `attempts` 为空。
    pub chain: Option<DocDetailChain>,
    /// `--content`：一页内容块（`content` 给了页码范围、且有生效的结果时才有）。
    pub content: Option<clairmap_contracts::parse_cmd::ContentPage>,
}

/// `doc show <文档>` 的解析部分：摘要（最新一代）、处理链（入过队就有：全部尝试，可能还没有）、`content` 给了
/// `(offset, limit)` 时的一页块。
///
/// 只读；不读 `ing_` 表（首次出处的导入时间由调用方经 `ingest` 取并传进来：`imported_at`）。
/// 文档不存在结果也不报错（各部分为空），由调用方先确认文档存在。分页上限 `limit` 由调用方钳制（缺省 200，上限 10000）。
pub(crate) fn detail_parts(
    view: &Query<'_>,
    document_id: &str,
    imported_at: Option<&str>,
    content: Option<(u32, u32)>,
) -> Result<DetailParts, SqlError> {
    let latest = store::latest_result(view, document_id)?;
    let task = jobs::latest_task(view, document_id)?;
    // 容器的条目（D61 第 7 点）：只有结果行里列了条目（有 `member` 块）的文档有。
    let members = match latest.as_ref().filter(|row| row.state == RESULT_CURRENT) {
        // 纯文本解析器只发布元数据与正文行组，不包含容器成员。
        Some(row) if row.parser_id.as_deref() != Some("clairmap.text") => {
            member_counts(view, document_id, row.generation)?
        }
        _ => None,
    };
    // 按格式的统计（ADR-0038 D89 第 1 点）：只有 PDF、文字处理与演示文稿解析器的生效结果行有。
    let stats = match latest.as_ref().filter(|row| row.state == RESULT_CURRENT) {
        Some(row) => format_stats(view, document_id, row)?,
        None => None,
    };
    let parse = latest.clone().map(|row| DocDetailParse {
        generation: row.generation,
        state: row.state,
        parser_id: row.parser_id,
        parser_version: row.parser_version,
        detected: row.detected,
        encoding: row
            .encoding
            .and_then(|text| serde_json::from_value(serde_json::Value::String(text)).ok()),
        declared_extension: row.declared_extension,
        extension_mismatch: row.extension_mismatch,
        quality: store::quality_from_json(row.quality.as_deref()),
        blocks: row.blocks,
        omitted_blocks: row.omitted_blocks,
        omitted_bytes: row.omitted_bytes,
        task_id: Some(row.task_id),
        task_state: task
            .as_ref()
            .map_or(String::new(), |task| task.state.as_str().to_string()),
        failure_reason: task.as_ref().and_then(|task| task.error_class),
        members,
        stats,
    });
    let attempts = jobs::attempts_for_subject(
        view,
        document_id,
        &[
            jobs::JobKind::Parse,
            jobs::JobKind::Extract,
            jobs::JobKind::Classify,
        ],
    )?;
    // 处理链：入过队就有——有任务（哪怕还在队列里、没有任何尝试记录，`attempts` 为空），或只剩尝试记录（旧代次被取代后
    // 任务行不在了）。从没入过队（两者都没有）为空。渲染层据“有处理链、没有尝试”说“已入队，尚无尝试记录”。
    let chain = (task.is_some() || !attempts.is_empty()).then(|| DocDetailChain {
        imported_at: imported_at.unwrap_or_default().to_string(),
        attempts: attempts
            .iter()
            .map(|record| ChainAttempt {
                task_id: record.task_id.clone(),
                // 解析、抽取与分类的尝试都列出来（切片 8，ADR-0039 D93 第 9 点），阶段如实标注。
                stage: match record.kind {
                    jobs::JobKind::Parse => Some(ChainStage::Parse),
                    jobs::JobKind::Extract => Some(ChainStage::Extract),
                    jobs::JobKind::Classify => Some(ChainStage::Classify),
                    jobs::JobKind::Index => None,
                },
                generation: record.generation,
                ordinal: record.ordinal,
                result: record.result.unwrap_or(AttemptResult::Interrupted),
                reason: record.reason,
                worker_kind: record.worker_kind.as_deref().and_then(|text| {
                    serde_json::from_value(serde_json::Value::String(text.to_string())).ok()
                }),
                parser_id: record.parser_id.clone(),
                parser_version: record.parser_version.clone(),
                duration_ms: record.duration_ms,
                sandbox_level: record.sandbox_level.map(|level| {
                    serde_json::to_value(level)
                        .ok()
                        .and_then(|v| v.as_str().map(str::to_string))
                        .unwrap_or_default()
                }),
                missing: record.missing.clone(),
                started_at: hlc_text(record.started_hlc),
                ended_at: record.ended_hlc.map(hlc_text),
            })
            .collect(),
    });
    let content = match (
        content,
        latest.as_ref().filter(|row| row.state == RESULT_CURRENT),
    ) {
        (Some((offset, limit)), Some(row)) => {
            let blocks = store::list_blocks(view, document_id, row.generation, offset, limit)?;
            // 块和计数在同一事务发布，旧代的块在改为 superseded 时一并删除。
            let total = row.blocks;
            Some(clairmap_contracts::parse_cmd::ContentPage {
                generation: row.generation,
                blocks: blocks
                    .into_iter()
                    .map(|block| clairmap_contracts::parse_cmd::ContentBlock {
                        id: block.block_id,
                        kind: block.kind,
                        text: block.text,
                        locator: clairmap_contracts::parse_cmd::LocatorText {
                            page: block.locator.page,
                            sheet: block.locator.sheet,
                            cell: block.locator.cell,
                            slide: block.locator.slide,
                            line_start: block.locator.line_start,
                            line_end: block.locator.line_end,
                            member: block.locator.member,
                            record: block.locator.record,
                            source_span: block.locator.source_span,
                            bbox: block.locator.bbox.map(|bbox| {
                                [bbox.x, bbox.y, bbox.width, bbox.height]
                                    .map(|value| value.round() as i64)
                            }),
                        },
                        parent: None,
                        hidden: block.hidden,
                        origin: block.origin,
                    })
                    .collect(),
                page: clairmap_contracts::ingest::PageInfo {
                    offset,
                    limit,
                    total,
                },
            })
        }
        _ => None,
    };
    Ok(DetailParts {
        parse,
        chain,
        content,
    })
}

/// `doc list` 每行的解析状态（D55 第 6 点）。调用方在同一快照内选出可见文档；没有有效任务时省略状态。
pub(crate) fn document_parse_states(
    view: &Query<'_>,
    document_ids: &[String],
) -> Result<Vec<(String, String)>, SqlError> {
    let tasks = jobs::latest_tasks(view, document_ids)?;
    let mut out = Vec::with_capacity(tasks.len());
    for task in tasks {
        let has_result = task.state == TaskState::Done
            && store::find_result(view, &task.subject_id, task.generation)?
                .is_some_and(|row| row.state != RESULT_SUPERSEDED);
        if let Some(state) = document_parse_state(task.state, has_result) {
            out.push((task.subject_id, state.to_string()));
        }
    }
    Ok(out)
}

fn document_parse_state(state: TaskState, has_result: bool) -> Option<&'static str> {
    Some(match state {
        TaskState::Done if has_result => doc_parse::PARSED,
        TaskState::Done | TaskState::Queued | TaskState::Running => doc_parse::PENDING,
        TaskState::Failed => doc_parse::FAILED,
        TaskState::Unsupported => doc_parse::UNSUPPORTED,
        TaskState::Blocked => doc_parse::BLOCKED,
        TaskState::Held => doc_parse::HELD,
        TaskState::Retired => return None,
    })
}

/// 按文档 ID 分批访问可见文档最新一代的有效解析任务。选定代次后才排除退役任务，避免回退到旧代。
fn visit_current_tasks(
    view: &Query<'_>,
    mut visit: impl FnMut(LatestTask) -> Result<(), SqlError>,
) -> Result<(), SqlError> {
    let mut after = String::new();
    loop {
        let ids = crate::modules::ingest::search_document_ids(view, &after, 500)?;
        let Some(last) = ids.last() else {
            return Ok(());
        };
        for task in jobs::latest_tasks(view, &ids)? {
            if task.state != TaskState::Retired {
                visit(task)?;
            }
        }
        after.clone_from(last);
    }
}

/// 可见文档的解析状态（ADR-0043 D136），口径同 [`document_parse_states`]。生效的结果行一次读出。
pub(crate) fn all_document_parse_states(
    view: &Query<'_>,
) -> Result<HashMap<String, &'static str>, SqlError> {
    let live = store::live_result_keys(view)?;
    let mut out = HashMap::new();
    visit_current_tasks(view, |task| {
        let has_result = task.state == TaskState::Done
            && live.contains(&(task.subject_id.clone(), task.generation));
        if let Some(state) = document_parse_state(task.state, has_result) {
            out.insert(task.subject_id, state);
        }
        Ok(())
    })?;
    Ok(out)
}

/// 容器文档的条目计数（`doc show` 的“成员数与已展开数”，ADR-0036 D61 第 7 点）：`listed` 是这一代里 `member` 块的个数，
/// `published` 是以本文档为容器、已展开成文档的子文件数（备用数据流不算）。一个 `member` 块都没有时返回 `None`
/// （不是容器）。
fn member_counts(
    view: &Query<'_>,
    document_id: &str,
    generation: u32,
) -> Result<Option<MemberCounts>, SqlError> {
    let listed = store::count_kind(view, document_id, generation, "member")?;
    if listed == 0 {
        return Ok(None);
    }
    let published = crate::modules::ingest::count_children(view, document_id, false)
        .map_err(|_| SqlError::row_shape(0))?;
    Ok(Some(MemberCounts { listed, published }))
}

/// 解析器 ID 到按格式统计的类别（`doc show`，ADR-0038 D89 第 1 点）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StatsFamily {
    Pdf,
    WordProcessing,
    Presentation,
}

fn stats_family(parser_id: Option<&str>) -> Option<StatsFamily> {
    match parser_id? {
        "clairmap.pdf" => Some(StatsFamily::Pdf),
        "clairmap.docx" | "clairmap.doc" => Some(StatsFamily::WordProcessing),
        "clairmap.pptx" | "clairmap.ppt" => Some(StatsFamily::Presentation),
        _ => None,
    }
}

/// `doc show` 按格式的统计（ADR-0038 D89 第 1 点）：由生效结果行这一代落库的块数出来。PDF 的页数与扫描页数、演示文稿的
/// 幻灯片数取解析器自己算出的 `metadata`（`page_count`、`scanned_page_count`、`slide_count`；旧结果没有时页数与扫描页数
/// 不给，幻灯片数按带块的幻灯片数）；PDF 的动作数是这一代的外部引用数（PDF 解析器只从动作记外部引用）。只读。
fn format_stats(
    view: &Query<'_>,
    document_id: &str,
    row: &store::ResultRow,
) -> Result<Option<FormatStats>, SqlError> {
    let Some(family) = stats_family(row.parser_id.as_deref()) else {
        return Ok(None);
    };
    let generation = row.generation;
    let tallies = store::block_tallies(view, document_id, generation)?;
    let count = |filter: &dyn Fn(&store::BlockTally) -> bool| -> u64 {
        tallies
            .iter()
            .filter(|tally| filter(tally))
            .map(|tally| tally.count)
            .sum()
    };
    let stats = match family {
        StatsFamily::Pdf => FormatStats {
            pages: store::metadata_count(view, document_id, generation, "page_count")?,
            scanned_pages: store::metadata_count(
                view,
                document_id,
                generation,
                "scanned_page_count",
            )?,
            ocr_lines: Some(count(&|tally| {
                tally.kind == "text_line" && tally.origin == Some(TextOrigin::Ocr)
            })),
            actions: Some(row.external_refs),
            attachments: Some(count(&|tally| tally.kind == "member")),
            ..FormatStats::default()
        },
        StatsFamily::WordProcessing => FormatStats {
            paragraphs: Some(count(&|tally| {
                matches!(tally.kind.as_str(), "paragraph" | "heading" | "list_item")
            })),
            tables: Some(count(&|tally| tally.kind == "table")),
            comments: Some(count(&|tally| tally.kind == "comment")),
            revisions_inserted: Some(store::count_revisions(
                view,
                document_id,
                generation,
                RevisionChange::Inserted,
            )?),
            revisions_deleted: Some(store::count_revisions(
                view,
                document_id,
                generation,
                RevisionChange::Deleted,
            )?),
            hidden_text: Some(count(&|tally| tally.hidden == Some(HiddenReason::Text))),
            ..FormatStats::default()
        },
        StatsFamily::Presentation => FormatStats {
            slides: Some(
                match store::metadata_count(view, document_id, generation, "slide_count")? {
                    Some(slides) => slides,
                    None => store::count_slides(view, document_id, generation, None)?,
                },
            ),
            hidden_slides: Some(store::count_slides(
                view,
                document_id,
                generation,
                Some(HiddenReason::Slide),
            )?),
            notes: Some(count(&|tally| tally.kind == "notes")),
            ..FormatStats::default()
        },
    };
    Ok(Some(stats))
}

/// `doc show` 的提示（ADR-0036 D62 第 3 点、D63 第 5 点）：`awaiting_credentials` 是等待口令的任务数（本文档自己的任务在等口令时
/// 是 1；本文档是容器时另加它展开出的子文件里在等口令的任务数），`held_tasks` 是本文档所在树里被暂缓的任务数（含本文档自己的）。
/// 两者都是 0 时返回 `None`；为 0 的那一项本身是 `None`。只读。
///
/// “展开出的子文件里在等口令的任务”数的是整棵子树（嵌套的容器里等口令的也算）：先取本项目全部在等口令的文档，再从本文档
/// 往下按 `modules::ingest::list_children` 逐层翻页（每页 [`HINT_CHILDREN_PAGE`] 个），用访问过的集合去重（同一份内容可以
/// 出现在多个容器里）。
pub(crate) fn document_hints(
    view: &Query<'_>,
    document_id: &str,
) -> Result<Option<DocumentHints>, SqlError> {
    let mut awaiting = jobs::blocked_count(view, Some(document_id))?;
    let blocked: std::collections::HashSet<String> = jobs::blocked_subjects(view, None, u64::MAX)?
        .into_iter()
        .map(|(subject, _)| subject)
        .collect();
    if !blocked.is_empty() {
        let mut seen = std::collections::HashSet::new();
        seen.insert(document_id.to_string());
        let mut frontier = vec![document_id.to_string()];
        while !frontier.is_empty() {
            let mut next = Vec::new();
            for parent in &frontier {
                let mut offset = 0_u32;
                loop {
                    let (rows, total) = crate::modules::ingest::list_children(
                        view,
                        parent,
                        HINT_CHILDREN_PAGE,
                        offset,
                    )
                    .map_err(|_| SqlError::row_shape(0))?;
                    for row in rows {
                        if seen.insert(row.document_id.clone()) {
                            if blocked.contains(&row.document_id) {
                                awaiting = awaiting.saturating_add(1);
                            }
                            next.push(row.document_id);
                        }
                    }
                    offset = offset.saturating_add(HINT_CHILDREN_PAGE);
                    if u64::from(offset) >= total {
                        break;
                    }
                }
            }
            frontier = next;
        }
    }
    let held = match jobs::root_task_of(view, document_id)? {
        Some(root) => jobs::held_count(view, Some(&root))?,
        None => 0,
    };
    if awaiting == 0 && held == 0 {
        return Ok(None);
    }
    Ok(Some(DocumentHints {
        awaiting_credentials: (awaiting > 0).then_some(awaiting),
        held_tasks: (held > 0).then_some(held),
    }))
}

/// [`document_hints`] 翻子文件时每页的行数。
const HINT_CHILDREN_PAGE: u32 = 10_000;

/// `parse status`（D55 第 3 点，只读）：只统计可见文档最新一代的有效任务，分页也使用同一快照。
/// `running` 由调用方按长操作是否存活填（`Db::live_op_targets`）。
pub(crate) fn status_report(
    view: &Query<'_>,
    failed_page: Option<(u32, u32)>,
) -> Result<ParseStatus, SqlError> {
    let mut counts = HashMap::new();
    let mut reasons: BTreeMap<Reason, u64> = BTreeMap::new();
    let mut failed = failed_page.map(|(offset, limit)| FailedPage {
        items: Vec::new(),
        page: clairmap_contracts::ingest::PageInfo {
            offset,
            limit,
            total: 0,
        },
    });
    // 任务做完了、却没有读到内容的，也列在清单里。
    let mut unread = HashMap::new();
    if failed.is_some() {
        let flagged = flagged(view)?;
        unread.extend(flagged.unreadable.into_iter().map(|id| (id, "unreadable")));
        unread.extend(
            flagged
                .unparsed
                .into_iter()
                .map(|id| (id, "unparsed_format")),
        );
    }
    visit_current_tasks(view, |task| {
        *counts.entry(task.state.as_str()).or_insert(0) += 1;
        if task.state == TaskState::Failed
            && let Some(reason) = task.error_class
        {
            *reasons.entry(reason).or_insert(0) += 1;
        }
        let empty = (task.state == TaskState::Done)
            .then(|| unread.get(&task.subject_id).copied())
            .flatten();
        if let Some(page) = &mut failed
            && (empty.is_some()
                || matches!(
                    task.state,
                    TaskState::Failed
                        | TaskState::Unsupported
                        | TaskState::Blocked
                        | TaskState::Held
                ))
        {
            if page.page.total >= u64::from(page.page.offset)
                && page.items.len() < page.page.limit as usize
            {
                let mut item = failed_document(view, task)?;
                if let Some(reason) = empty {
                    item.reason = Some(reason.to_owned());
                }
                page.items.push(item);
            }
            page.page.total += 1;
        }
        Ok(())
    })?;
    let tasks = task_code::ALL
        .iter()
        .filter_map(|&state| {
            counts.get(state).map(|&count| TaskCount {
                state: state.to_string(),
                count,
            })
        })
        .collect();
    let over_limit = reasons.get(&Reason::ArchiveLimit).copied().unwrap_or(0);
    let failures = reasons
        .into_iter()
        .map(|(reason, count)| ReasonCount {
            reason: reason_class(reason).to_string(),
            count,
        })
        .collect();
    Ok(ParseStatus {
        tasks,
        failures,
        running: false,
        awaiting_credentials: counts.get(task_code::BLOCKED).copied().unwrap_or(0),
        over_limit,
        held: counts.get(task_code::HELD).copied().unwrap_or(0),
        failed,
    })
}

fn failed_document(view: &Query<'_>, task: LatestTask) -> Result<FailedDocument, SqlError> {
    let detected_family = if task.state == TaskState::Unsupported {
        store::find_result(view, &task.subject_id, task.generation)?
            .filter(|row| row.state == RESULT_UNSUPPORTED)
            .and_then(|row| row.detected)
    } else {
        None
    };
    Ok(FailedDocument {
        document_id: task.subject_id,
        state: task.state.as_str().to_string(),
        reason: task
            .error_class
            .map(|reason| reason_class(reason).to_string()),
        detected_family,
        generation: task.generation,
        attempts: task.attempts,
    })
}

// ---------------------------------------------------------------------------------------------
// 抽取用的读接口（切片 8，ADR-0039 D93 第 3 点；s8-a1 在它们之上实现抽取）
// ---------------------------------------------------------------------------------------------
//
// 抽取在核心进程里对 IR 文本匹配：只读事务里取当前解析代次与块（按 `seq` 分页），匹配，写事务里先核对
// “该文档的当前解析代次仍是读到的那一代”再写提及。这些接口只读 `prs_` 表。

/// 文档当前（最新成功）那一代 IR 的摘要。
#[allow(dead_code, reason = "切片 8 的抽取读接口；s8-a1 接入")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IrHead {
    /// 解析代次。
    pub(crate) generation: u32,
    /// 解析器 ID。
    pub(crate) parser_id: Option<String>,
    /// 解析器版本。
    pub(crate) parser_version: Option<String>,
    /// 这一代落库的块数。
    pub(crate) blocks: u64,
    pub(crate) task_id: String,
    pub(crate) partial: bool,
}

/// 抽取用的一块 IR。
///
/// 刻意不实现 `Debug`：块文本是资料内容（LOG-004）。
#[allow(dead_code, reason = "切片 8 的抽取读接口；s8-a1 接入")]
#[derive(Clone, PartialEq)]
pub(crate) struct IrBlock {
    /// 到达序号。
    pub(crate) seq: u32,
    /// 块 ID。
    pub(crate) block_id: String,
    /// 父块的到达序号。
    pub(crate) parent_seq: Option<u32>,
    /// 块类型与属性。
    pub(crate) kind: BlockKind,
    /// 块文本。
    pub(crate) text: String,
    /// 定位。
    pub(crate) locator: Locator,
    /// 隐藏原因。
    pub(crate) hidden: Option<HiddenReason>,
    /// 文本来源。
    pub(crate) origin: TextOrigin,
    /// OCR 置信度，0–1。
    pub(crate) confidence: Option<f32>,
}

/// 抽取用的一条外部引用（解析器记录的 `prs_external_ref`，原样记录、绝不访问）。
///
/// 刻意不实现 `Debug`：目标是资料里的内容（LOG-004）。
#[allow(dead_code, reason = "切片 8 的抽取读接口；s8-a1 接入")]
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct IrExternalRef {
    /// 引用类型。
    pub(crate) kind: ExternalRefKind,
    /// 引用目标。
    pub(crate) target: String,
    /// 出现该引用的块的到达序号。
    pub(crate) block_seq: Option<u32>,
}

/// 文档当前的结果，包含更新的等口令结果。
#[allow(dead_code, reason = "切片 8 的抽取读接口；s8-a1 接入")]
pub(crate) fn current_ir(view: &Query<'_>, document_id: &str) -> Result<Option<IrHead>, SqlError> {
    ir_head(view, document_id, "state='current'")
}

const EXTRACTABLE_IR: &str =
    "state='current' AND coalesce(quality,'') NOT LIKE '%\"password_required\"%'";

/// 抽取与发布抽取事实以最后成功的解析结果为准。等口令的半份仍可在解析详情查看。
pub(crate) fn extraction_ir(
    view: &Query<'_>,
    document_id: &str,
) -> Result<Option<IrHead>, SqlError> {
    ir_head(view, document_id, EXTRACTABLE_IR)
}

fn ir_head(view: &Query<'_>, document_id: &str, valid: &str) -> Result<Option<IrHead>, SqlError> {
    view.query_opt(
        &format!("SELECT generation,parser_id,parser_version,blocks,task_id,
                    omitted_blocks<>0 OR omitted_bytes<>0 OR coalesce(quality,'') LIKE '%\"truncated\"%'
                  FROM prs_result WHERE document_id=?1 AND {valid} ORDER BY generation DESC LIMIT 1"),
        &[crate::infra::db::Param::from(document_id)],
        |row| {
            Ok(IrHead {
                generation: store::to_u32(row.get_i64(0)?),
                parser_id: row.get_opt_text(1)?,
                parser_version: row.get_opt_text(2)?,
                blocks: store::to_u64(row.get_i64(3)?),
                task_id: row.get_text(4)?,
                partial: row.get_i64(5)? != 0,
            })
        },
    )
}

/// 生效结果是不是在识别关着或不可用时解析的，图片还等着补做。
pub(crate) fn ocr_skipped(view: &Query<'_>, document_id: &str) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM prs_result WHERE document_id = ?1 AND state = 'current' \
         AND quality LIKE '%\"ocr_skipped\"%')",
        &[crate::infra::db::Param::from(document_id)],
    )? != 0)
}

/// 某一时刻生效的那一代是不是在识别关着或不可用时解析的。换代后摘要行仍留着，所以以前的也查得到。
pub(crate) fn ocr_skipped_at(
    view: &Query<'_>,
    document_id: &str,
    at: i64,
) -> Result<bool, SqlError> {
    Ok(view
        .query_opt(
            "SELECT coalesce(quality,'') LIKE '%\"ocr_skipped\"%' FROM prs_result
             WHERE document_id = ?1 AND state IN ('current','superseded') AND created_hlc <= ?2
             ORDER BY generation DESC LIMIT 1",
            &[document_id.into(), at.into()],
            |row| row.get_i64(0),
        )?
        .is_some_and(|skipped| skipped != 0))
}

/// 这份资料有比当前更新的一代在等着解析（排队、解析中、等口令、暂缓）。旧一代在它提交之前照常可用，提交时才换掉。
pub(crate) fn reparse_pending(
    view: &Query<'_>,
    document_id: &str,
) -> Result<Option<TaskState>, SqlError> {
    let Some(current) = current_ir(view, document_id)? else {
        return Ok(None);
    };
    Ok(jobs::latest_task(view, document_id)?
        .filter(|task| match task.state {
            // 等口令的那一代已经写下读到的部分，它自己就是最新的结果。
            TaskState::Blocked => task.generation >= current.generation,
            TaskState::Queued | TaskState::Running | TaskState::Held => {
                task.generation > current.generation
            }
            _ => false,
        })
        .map(|task| task.state))
}

/// 图谱与决定现在依据的那一代：最新的结果；最新的一代在等口令时是它之前的那一代。
pub(crate) fn settled_generation(
    view: &Query<'_>,
    document_id: &str,
) -> Result<Option<u32>, SqlError> {
    view.query_opt(
        &format!(
            "SELECT generation FROM prs_result WHERE document_id=?1 AND {EXTRACTABLE_IR}
                  ORDER BY generation DESC LIMIT 1"
        ),
        &[document_id.into()],
        |row| Ok(store::to_u32(row.get_i64(0)?)),
    )
}

/// 每份资料最新的结果是哪一代。
pub(crate) fn settled_generations(
    view: &Query<'_>,
) -> Result<std::collections::BTreeMap<String, u32>, SqlError> {
    Ok(view
        .query_all(
            "SELECT document_id,max(generation) FROM prs_result WHERE state='current' GROUP BY document_id",
            &[],
            |row| Ok((row.get_text(0)?, store::to_u32(row.get_i64(1)?))),
        )?
        .into_iter()
        .collect())
}

/// 当前一代里的这个块是不是文字识别读出来的。
pub(crate) fn block_from_ocr(
    view: &Query<'_>,
    document_id: &str,
    block_id: &str,
) -> Result<bool, SqlError> {
    let Some(head) = current_ir(view, document_id)? else {
        return Ok(false);
    };
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM prs_block WHERE document_id=?1 AND generation=?2 AND block_id=?3 AND origin='ocr')",
        &[document_id.into(), i64::from(head.generation).into(), block_id.into()],
    )? != 0)
}

/// 这一代解析时跳过了文字识别（关着或不可用）。
pub(crate) fn ocr_was_skipped(
    view: &Query<'_>,
    document_id: &str,
    generation: u32,
) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM prs_result WHERE document_id=?1 AND generation=?2 AND quality LIKE '%\"ocr_skipped\"%')",
        &[document_id.into(), i64::from(generation).into()],
    )? != 0)
}

/// 一份表格的形状。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TableShape {
    /// 几列：看开头的一段单元格，取最多的行有的列数，个别特别宽的行不算。只用来显示，算行数不用它。
    pub(crate) columns: u32,
    /// 第一行（当作表头）的单元格的到达序号范围，不含末尾。
    pub(crate) header: std::ops::Range<u32>,
}

/// 第一张表格的形状；没有单元格的为 `None`。
pub(crate) fn table_shape(
    view: &Query<'_>,
    document_id: &str,
    generation: u32,
) -> Result<Option<TableShape>, SqlError> {
    let key = [document_id.into(), generation.into()];
    let first = view.query_opt(
        "SELECT seq,parent_seq,json_extract(attrs,'$.row') FROM prs_block \
         WHERE document_id=?1 AND generation=?2 AND kind='table_cell' AND parent_seq IS NOT NULL \
         ORDER BY seq LIMIT 1",
        &key,
        |row| Ok((row.get_i64(0)?, row.get_i64(1)?, row.get_i64(2)?)),
    )?;
    let Some((seq, table, header)) = first else {
        return Ok(None);
    };
    // 开头一大段都不是单元格时看不出列数。
    let columns = view.query_opt(
        "SELECT last FROM ( \
           SELECT max(json_extract(attrs,'$.column')) AS last FROM ( \
             SELECT kind,parent_seq,attrs FROM prs_block \
             WHERE document_id=?1 AND generation=?2 ORDER BY seq LIMIT 4096) \
           WHERE kind='table_cell' GROUP BY parent_seq,json_extract(attrs,'$.row')) \
         GROUP BY last ORDER BY count(*) DESC,last DESC LIMIT 1",
        &key,
        |row| row.get_i64(0),
    )?;
    let Some(last) = columns else {
        return Ok(None);
    };
    let end = view.query_i64(
        "SELECT coalesce( \
           (SELECT seq FROM prs_block WHERE document_id=?1 AND generation=?2 AND seq>?3 \
            AND NOT (kind='table_cell' AND parent_seq=?4 AND json_extract(attrs,'$.row')=?5) \
            ORDER BY seq LIMIT 1), \
           (SELECT max(seq)+1 FROM prs_block WHERE document_id=?1 AND generation=?2))",
        &[
            document_id.into(),
            generation.into(),
            seq.into(),
            table.into(),
            header.into(),
        ],
    )?;
    Ok(Some(TableShape {
        columns: store::to_u32(last).saturating_add(1),
        header: store::to_u32(seq)..store::to_u32(end),
    }))
}

/// 这些位置各在哪张表的哪一行，次序与给的一样；不是单元格的为 `None`。
pub(crate) fn rows_at(
    view: &Query<'_>,
    document_id: &str,
    generation: u32,
    seqs: &[u32],
) -> Result<Vec<Option<(u32, u32)>>, SqlError> {
    let seqs = serde_json::to_string(seqs).map_err(|_| SqlError::row_shape(0))?;
    view.query_all(
        "SELECT b.parent_seq,json_extract(b.attrs,'$.row') \
         FROM json_each(?3) j LEFT JOIN prs_block b \
           ON b.document_id=?1 AND b.generation=?2 AND b.seq=j.value AND b.kind='table_cell' \
         ORDER BY j.key",
        &[document_id.into(), generation.into(), seqs.as_str().into()],
        |row| {
            Ok(row
                .get_opt_i64(0)?
                .zip(row.get_opt_i64(1)?)
                .map(|(table, line)| (store::to_u32(table), store::to_u32(line))))
        },
    )
}

/// 这些块的到达序号，从小到大；重复的块照样重复。只读索引，不读块本身。
pub(crate) fn seqs_of(
    view: &Query<'_>,
    document_id: &str,
    generation: u32,
    mut blocks: Vec<String>,
) -> Result<Vec<u32>, SqlError> {
    // 按索引的次序查，同一页只读一次。
    blocks.sort_unstable();
    let mut seqs = Vec::with_capacity(blocks.len());
    for part in blocks.chunks(5_000) {
        let ids = serde_json::to_string(part).map_err(|_| SqlError::row_shape(0))?;
        seqs.extend(view.query_all(
            "SELECT b.seq FROM json_each(?3) j CROSS JOIN prs_block b \
             WHERE b.document_id=?1 AND b.generation=?2 AND b.block_id=j.value",
            &[document_id.into(), generation.into(), ids.as_str().into()],
            |row| row.get_i64(0).map(store::to_u32),
        )?);
    }
    seqs.sort_unstable();
    Ok(seqs)
}

/// 某一代里 `seq > after_seq` 的块，按 `seq` 升序至多 `limit` 块（键集分页；`after_seq` 为 `None` 时从头读）。
#[allow(dead_code, reason = "切片 8 的抽取读接口；s8-a1 接入")]
pub(crate) fn ir_blocks_after(
    view: &Query<'_>,
    document_id: &str,
    generation: u32,
    after_seq: Option<u32>,
    limit: u32,
) -> Result<Vec<IrBlock>, SqlError> {
    store::blocks_after(view, document_id, generation, after_seq, limit).map(ir_blocks)
}

pub(crate) struct RiskBlock {
    pub(crate) seq: u32,
    pub(crate) id: String,
    pub(crate) kind: BlockKind,
    pub(crate) hidden: Option<HiddenReason>,
    pub(crate) origin: TextOrigin,
}

pub(crate) fn risk_blocks_after(
    view: &Query<'_>,
    document: &str,
    generation: u32,
    after: Option<u32>,
) -> Result<Vec<RiskBlock>, SqlError> {
    store::risk_blocks_after(view, document, generation, after)
}

pub(crate) fn qa_body_after(
    view: &Query<'_>,
    document: &str,
    generation: u32,
    after: Option<u32>,
    limit: u32,
) -> Result<Vec<IrBlock>, SqlError> {
    store::qa_body_after(
        view,
        document,
        generation,
        after.map_or(-1, i64::from),
        limit,
    )
    .map(ir_blocks)
}

pub(crate) fn qa_table_cell_key(
    view: &Query<'_>,
    document: &str,
    generation: u32,
    block: &str,
) -> Result<Option<(u32, u32)>, SqlError> {
    store::qa_table_cell_key(view, document, generation, block)
}

pub(crate) fn qa_table_cells(
    view: &Query<'_>,
    document: &str,
    generation: u32,
    table: u32,
    row: u32,
    limit: u32,
) -> Result<Vec<IrBlock>, SqlError> {
    store::qa_table_cells(view, document, generation, table, row, limit).map(ir_blocks)
}

pub(crate) fn search_neighbors(
    view: &Query<'_>,
    document: &str,
    generation: u32,
    block: &IrBlock,
    before: bool,
) -> Result<Vec<String>, SqlError> {
    store::search_neighbors(view, document, generation, block, before)
}

fn ir_blocks(rows: Vec<store::BlockRow>) -> Vec<IrBlock> {
    rows.into_iter().map(ir_block).collect()
}

fn ir_block(row: store::BlockRow) -> IrBlock {
    IrBlock {
        seq: row.seq,
        block_id: row.block_id,
        parent_seq: row.parent_seq,
        kind: row.kind,
        text: row.text,
        locator: row.locator,
        hidden: row.hidden,
        origin: row.origin,
        confidence: row.confidence,
    }
}

/// 某一代的全部外部引用，按到达序号。
#[allow(dead_code, reason = "切片 8 的抽取读接口；s8-a1 接入")]
pub(crate) fn ir_external_refs(
    view: &Query<'_>,
    document_id: &str,
    generation: u32,
) -> Result<Vec<IrExternalRef>, SqlError> {
    Ok(store::list_external_refs(view, document_id, generation)?
        .into_iter()
        .map(|row| IrExternalRef {
            kind: row.kind,
            target: row.target,
            block_seq: row.block_seq,
        })
        .collect())
}

/// `generation` 是否仍是该文档当前（最新成功）的那一代：抽取提交前在写事务里核对，代次已变就放弃结果
/// （新代次的解析提交时已经排了新任务）。
#[allow(dead_code, reason = "切片 8 的抽取读接口；s8-a1 接入")]
pub(crate) fn is_current_generation(
    view: &Query<'_>,
    document_id: &str,
    generation: u32,
) -> Result<bool, SqlError> {
    view.query_opt(
        "SELECT 1 FROM prs_result WHERE document_id = ?1 AND generation = ?2 AND state = 'current'",
        &[
            crate::infra::db::Param::from(document_id),
            crate::infra::db::Param::from(i64::from(generation)),
        ],
        |row| row.get_i64(0),
    )
    .map(|found| found.is_some())
}

/// 批量找出解析结果已换代的发布输入。
pub(crate) fn replaced_risk_generations(
    view: &Query<'_>,
    published: &[(String, u32)],
) -> Result<Vec<String>, SqlError> {
    if published.is_empty() {
        return Ok(Vec::new());
    }
    let inputs = serde_json::to_string(published).map_err(|_| SqlError::row_shape(0))?;
    view.query_all(
        "SELECT json_extract(j.value,'$[0]') FROM json_each(?1) j
         WHERE NOT EXISTS (SELECT 1 FROM prs_result p
           WHERE p.document_id=json_extract(j.value,'$[0]')
             AND p.generation=json_extract(j.value,'$[1]') AND p.state='current')",
        &[inputs.as_str().into()],
        |row| row.get_text(0),
    )
}

/// 有当前 IR 的文档 ID，按 ID 升序、键集分页（`extract run --all` 用）：`after` 之后（不含）的至多 `limit` 个。
#[allow(dead_code, reason = "切片 8 的抽取读接口；s8-a1 接入")]
pub(crate) fn documents_with_ir(
    view: &Query<'_>,
    after: Option<&str>,
    limit: u32,
) -> Result<Vec<String>, SqlError> {
    documents_among_ir(view, after, limit, "state='current'")
}

pub(crate) fn documents_for_extraction(
    view: &Query<'_>,
    after: Option<&str>,
    limit: u32,
) -> Result<Vec<String>, SqlError> {
    documents_among_ir(view, after, limit, EXTRACTABLE_IR)
}

fn documents_among_ir(
    view: &Query<'_>,
    after: Option<&str>,
    limit: u32,
    valid: &str,
) -> Result<Vec<String>, SqlError> {
    view.query_all(
        &format!(
            "SELECT DISTINCT document_id FROM prs_result WHERE {valid}
                  AND document_id > ?1 ORDER BY document_id LIMIT ?2"
        ),
        &[
            crate::infra::db::Param::from(after.unwrap_or("")),
            crate::infra::db::Param::from(i64::from(limit)),
        ],
        |row| row.get_text(0),
    )
}

/// 旧版误把只有等口令结果的资料也记作抽过。按成功结果的口径排除它们。
pub(crate) fn password_only_documents(view: &Query<'_>) -> Result<Vec<String>, SqlError> {
    if jobs::blocked_count(view, None)? == 0 {
        return Ok(Vec::new());
    }
    view.query_all(
        &format!("SELECT DISTINCT p.document_id FROM prs_result p
                  WHERE p.state='current' AND p.quality LIKE '%\"password_required\"%'
                    AND NOT EXISTS (SELECT 1 FROM prs_result WHERE document_id=p.document_id AND {EXTRACTABLE_IR})"),
        &[], |row| row.get_text(0),
    )
}

// ---------------------------------------------------------------------------------------------
// 重新入队（命令层：doc reparse、parse run --retry-failed、unsupported 的自动重排）
// ---------------------------------------------------------------------------------------------

/// 撤下旧 IR、任务及缓存。同一事务中的尝试围栏也覆盖可发布子件的 blocked 结果。
pub(crate) fn retire_document(tx: &mut Tx<'_>, document: &str) -> Result<(), SqlError> {
    jobs::retire_document(tx, document)?;
    store::retire_document(tx, document)
}

pub(crate) fn hold_tree(tx: &mut Tx<'_>, root: &str) -> Result<u64, SqlError> {
    let docs = jobs::hold_tree(tx, root)?;
    crate::modules::navigation::refresh_status(tx, &docs)?;
    Ok(docs.len() as u64)
}

pub(crate) fn resume_held(tx: &mut Tx<'_>, root: Option<&str>) -> Result<u64, SqlError> {
    let docs = jobs::resume_held(tx, root)?;
    crate::modules::navigation::refresh_status(tx, &docs)?;
    Ok(docs.len() as u64)
}

/// 重新入队与失败统计使用同一批当前任务，在写事务里再次核对资料可见性和代次。
/// `admit` 说不的留在失败里：重试会换掉还在用的旧一代。
pub(crate) fn retry_failed(
    tx: &mut Tx<'_>,
    mut admit: impl FnMut(&str) -> bool,
) -> Result<u64, SqlError> {
    let mut failed = Vec::new();
    visit_current_tasks(&tx.query_view(), |task| {
        if task.state == TaskState::Failed {
            failed.push((task.task_id, task.subject_id));
        }
        Ok(())
    })?;
    let mut requeued = 0;
    for (task, document) in failed {
        if admit(&document) && jobs::retry_failed_parse_task(tx, &task)? {
            crate::modules::navigation::refresh(tx, &document, false)?;
            requeued += 1;
        }
    }
    Ok(requeued)
}

/// `doc reparse`（规范第 12.8 节）：代次加一入队一个新任务。最新一代的任务仍是 `queued` 或 `running` 时不新建，返回 `Ok(None)`
/// （命令层报告已有的任务）；文档没有任何任务时入队代次 0。返回新建任务的（任务 ID 不在这里给出）代次。
pub(crate) fn requeue_document(
    tx: &mut Tx<'_>,
    document_id: &str,
) -> Result<Option<u32>, SqlError> {
    match jobs::latest_task(&tx.query_view(), document_id)? {
        Some(task) if matches!(task.state, TaskState::Queued | TaskState::Running) => Ok(None),
        Some(task) => {
            let generation = task
                .generation
                .checked_add(1)
                .ok_or_else(|| SqlError::row_shape(0))?;
            jobs::requeue(tx, document_id, generation)?;
            crate::modules::navigation::refresh(tx, document_id, false)?;
            Ok(Some(generation))
        }
        None => {
            jobs::requeue(tx, document_id, 0)?;
            crate::modules::navigation::refresh(tx, document_id, false)?;
            Ok(Some(0))
        }
    }
}

/// `unsupported` 的自动重排（D51 第 6 点）：识别出的族 `family` 已有登记种类时（`kind_for_family` 为 `Some`），把该族全部
/// `unsupported` 的文档（最新一代是 `unsupported` 行）各以代次加一重新入队，至多 `limit` 个。族还没有种类为什么都不做。
/// `admit` 说不的不动：以前成功过的资料，旧一代还在用，重排会换掉它。返回重新入队的文档数。`parse run` 开始前调用。
pub(crate) fn requeue_unsupported(
    tx: &mut Tx<'_>,
    family: MagicFamily,
    limit: u64,
    admit: impl FnMut(&str) -> bool,
) -> Result<u64, SqlError> {
    requeue_unsupported_where(
        tx,
        family,
        limit,
        |family| kind_for_family(family).is_some(),
        admit,
    )
}

/// `parse run` 开始前的自动重排（D51 第 6 点）：对每个可能产生 `unsupported` 结果行的族（[`ALL_FAMILIES`]）各调用一次
/// [`requeue_unsupported`]，各族至多 `limit` 个。本切片没有任何族登记种类，所以什么都不做。返回重新入队的文档总数。
pub(crate) fn requeue_all_unsupported(
    tx: &mut Tx<'_>,
    limit: u64,
    mut admit: impl FnMut(&str) -> bool,
) -> Result<u64, SqlError> {
    let mut requeued = 0;
    for family in ALL_FAMILIES {
        requeued += requeue_unsupported(tx, *family, limit, &mut admit)?;
    }
    Ok(requeued)
}

/// 自动重排现在有没有可能做事：有任何一个族登记了种类（`parse run` 据此决定要不要开重排的事务）。
pub(crate) fn unsupported_requeue_possible() -> bool {
    ALL_FAMILIES
        .iter()
        .any(|family| kind_for_family(*family).is_some())
}

/// `parse run --ocr-pending`（ADR-0037 D77 第 2 点）：生效结果带 `ocr_skipped`（OCR 关闭或不可用时解析的图片）、且最新一代
/// 任务就是那一代并已 `done` 的文档，各以代次加一重新入队；已有新一代排队、运行或失败的不动。重解析不改文档 ID，块 ID 按
/// locator 计算，已有的块不变，只多出 OCR 的文字行。返回重新入队的文档数。`rows` 取自同一事务里的 [`ocr_pending`]。
pub(crate) fn requeue_ocr_pending(
    tx: &mut Tx<'_>,
    rows: Vec<(String, u32)>,
    mut admit: impl FnMut(&str) -> bool,
) -> Result<u64, SqlError> {
    let mut requeued = 0;
    for (document_id, generation) in rows {
        if admit(&document_id) && jobs::requeue(tx, &document_id, generation.saturating_add(1))? {
            crate::modules::navigation::refresh(tx, &document_id, false)?;
            requeued += 1;
        }
    }
    Ok(requeued)
}

/// 没有读全的几种，各按文档 ID 排序。
#[derive(Default)]
pub(crate) struct Flagged {
    /// 图片没有识别文字。
    pub(crate) ocr_skipped: Vec<String>,
    /// 有的部分没读出来；有截断或省略的不算，那些进不了图谱，另有说明。
    pub(crate) partly_read: Vec<String>,
    /// 本版只识别、不解密的整份加密文件，与分卷压缩包：任务照常做完，但没有读到内容。
    pub(crate) unreadable: Vec<String>,
    /// 上一项里正文加密、只读到了宏代码的。
    pub(crate) macros_only: Vec<String>,
    /// 没有读到内容、又对不上别的说法的：认不出的格式、只列了内部流名的。任务照常做完，等于没有读。
    pub(crate) unparsed: Vec<String>,
}

/// 现行结果里没有读全的资料，按原因分开。
pub(crate) fn flagged(view: &Query<'_>) -> Result<Flagged, SqlError> {
    store::flagged_documents(view)
}

/// 没有读到内容的资料与停在哪一步。以前读成过、这次没读成的不在里面，它们的结果还是上一次的。
/// 等口令的压缩包可能列出了成员，仍算没读成。
pub(crate) fn not_read(view: &Query<'_>) -> Result<Vec<(String, TaskState)>, SqlError> {
    let tasks = jobs::unread_parses(view)?;
    if tasks.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<_> = tasks
        .iter()
        .map(|(id, _, generation)| (id.clone(), *generation))
        .collect();
    let kept = store::with_earlier_result(view, &ids)?;
    Ok(tasks
        .into_iter()
        .filter(|(id, _, _)| !kept.contains(id))
        .map(|(id, state, _)| (id, state))
        .collect())
}

/// 有没有读成的资料，见 [`store::any_read`]。
pub(crate) fn any_read(
    view: &Query<'_>,
    unread: &[&String],
    among: Option<&[String]>,
) -> Result<bool, SqlError> {
    store::any_read(view, unread, among)
}

/// 按一份资料筛、没有匹配时要另说的情形。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DocumentGap {
    /// 没有读到内容：没读成的、加密或分卷的、还不支持的，与里面一份都没读成的压缩包。
    NotRead,
    /// 它或它里面的资料还在排队、正在做。
    Processing,
}

/// 这份资料属于上面哪一种；都不是时为空。
pub(crate) fn document_gap(
    view: &Query<'_>,
    flagged: &Flagged,
    document: &str,
) -> Result<Option<DocumentGap>, SqlError> {
    let unread: Vec<_> = flagged.unreadable.iter().chain(&flagged.unparsed).collect();
    if unread.iter().any(|id| *id == document)
        || not_read(view)?.iter().any(|(id, _)| id == document)
    {
        return Ok(Some(DocumentGap::NotRead));
    }
    let container = store::is_container(view, document)?;
    let mut inside = crate::modules::ingest::document_tree(view, document)?;
    let mut processing = false;
    if container {
        // 填了口令、正等着重新展开的，里面还会多出资料；它自己的抽取没有内容可读，不算。
        processing = jobs::latest_task(view, document)?
            .is_some_and(|task| matches!(task.state, TaskState::Queued | TaskState::Running));
        inside.retain(|id| id != document);
    }
    if processing || jobs::processing_any(view, &inside)? {
        return Ok(Some(DocumentGap::Processing));
    }
    Ok((container && !any_read(view, &unread, Some(&inside))?).then_some(DocumentGap::NotRead))
}

/// 等着补做文字识别的（文档，生效代次），按文档 ID 升序。
pub(crate) fn ocr_pending(view: &Query<'_>) -> Result<Vec<(String, u32)>, SqlError> {
    let mut out = Vec::new();
    for (document_id, generation) in store::ocr_skipped_current(view, u64::MAX)? {
        if latest_done(view, &document_id, generation)? {
            out.push((document_id, generation));
        }
    }
    Ok(out)
}

fn latest_done(view: &Query<'_>, document_id: &str, generation: u32) -> Result<bool, SqlError> {
    Ok(jobs::latest_task(view, document_id)?
        .is_some_and(|task| task.generation == generation && task.state == TaskState::Done))
}

/// `parse clear-cache`（ADR-0038 D86 第 4 点）：清空本项目的 OCR 缓存，返回删掉的项数。调用方在审计写入口的事务里调用。
pub(crate) fn clear_ocr_cache(tx: &mut Tx<'_>) -> Result<u64, SqlError> {
    ocr_cache::clear(tx)
}

/// OCR 缓存的统计（`doctor`，ADR-0038 D89）：（项数，行数，字节数）。只读，只有计数。
pub(crate) fn ocr_cache_stats(view: &Query<'_>) -> Result<(u64, u64, u64), SqlError> {
    ocr_cache::stats(view)
}

/// 测试：直接写一项 OCR 缓存（`lines` 是 OCR 行数组的 JSON），不经解析。命令层与 `doctor` 的用例用它准备缓存。
#[cfg(test)]
pub(crate) fn insert_ocr_cache_for_tests(
    tx: &mut Tx<'_>,
    document_id: &str,
    key: &[u8; 32],
    lines: &str,
    line_count: u64,
) -> Result<(), SqlError> {
    store::upsert_cache(
        tx,
        document_id,
        key,
        clairmap_contracts::ocr::PROFILE,
        lines,
        line_count,
    )
    .map(|_| ())
}

/// [`requeue_unsupported`] 的实现，`has_kind` 判断一个族有没有登记的种类（真实现是 `kinds::kind_for_family`；测试注入分派表）。
fn requeue_unsupported_where(
    tx: &mut Tx<'_>,
    family: MagicFamily,
    limit: u64,
    has_kind: impl Fn(MagicFamily) -> bool,
    mut admit: impl FnMut(&str) -> bool,
) -> Result<u64, SqlError> {
    if !has_kind(family) {
        return Ok(0);
    }
    let family_name = store::enum_text(&family);
    let rows = store::unsupported_with_family(&tx.query_view(), &family_name, limit)?;
    let mut requeued = 0;
    for (document_id, generation, _) in rows {
        // 只重排“最新一代就是这条 unsupported 行”的文档：被重新解析过（最新一代的代次更大，或任务已是别的状态）的不动。
        let latest = jobs::latest_task(&tx.query_view(), &document_id)?;
        let is_latest_unsupported = latest.as_ref().is_some_and(|task| {
            task.generation == generation && task.state == TaskState::Unsupported
        });
        if !is_latest_unsupported || !admit(&document_id) {
            continue;
        }
        jobs::requeue(tx, &document_id, generation.saturating_add(1))?;
        crate::modules::navigation::refresh(tx, &document_id, false)?;
        requeued += 1;
    }
    Ok(requeued)
}

// ---------------------------------------------------------------------------------------------
// 给语义分析的窄接口（ADR-0041 D112；ARC-005：llm 模块不读 prs_ 的表）
// ---------------------------------------------------------------------------------------------

/// 一个文本块（当前代次），只带语义分析用得到的字段。
#[derive(Clone)]
pub(crate) struct TextBlock {
    /// 块序号（从 0 起，文档内的顺序）。
    pub(crate) seq: u32,
    /// 块 ID（候选的落地位置）。
    pub(crate) block_id: String,
    /// 父块序号（表格单元格的父块是表格）。
    pub(crate) parent_seq: Option<u32>,
    /// 块种类。
    pub(crate) kind: clairmap_contracts::ir::BlockKind,
    /// 块文本。
    pub(crate) text: String,
}

/// 文档当前代次（`current`）的前 `limit` 个块，按块序号；文档还没解析出 `current` 结果（没解析、不支持、被阻塞）时为 `None`。
pub(crate) fn current_text_blocks(
    view: &Query<'_>,
    document_id: &str,
    limit: u32,
) -> Result<Option<Vec<TextBlock>>, SqlError> {
    let Some(result) = store::latest_result(view, document_id)? else {
        return Ok(None);
    };
    if result.state != RESULT_CURRENT {
        return Ok(None);
    }
    Ok(Some(text_blocks_at(
        view,
        document_id,
        result.generation,
        limit,
    )?))
}

/// 指定解析代次的同一文本投影，供旧词表升级核对仍可能参与收词的输入。
pub(crate) fn text_blocks_at(
    view: &Query<'_>,
    document_id: &str,
    generation: u32,
    limit: u32,
) -> Result<Vec<TextBlock>, SqlError> {
    let rows = store::list_blocks(view, document_id, generation, 0, limit)?;
    Ok(rows
        .into_iter()
        .map(|row| TextBlock {
            seq: row.seq,
            block_id: row.block_id,
            parent_seq: row.parent_seq,
            kind: row.kind,
            text: row.text,
        })
        .collect())
}

/// 测试：再写一代“不支持”的结论。
#[cfg(test)]
pub(crate) fn seed_unsupported(tx: &mut Tx<'_>, document_id: &str) -> Result<(), SqlError> {
    store::seed_unsupported(tx, document_id)
}

/// 测试：直接写一代 `current` 的解析结果（见 [`store::seed_current_text`]）。
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn seed_current_text(
    tx: &mut Tx<'_>,
    document_id: &str,
    blocks: &[(&str, Option<&str>, &str, Option<u32>)],
) -> Result<(), SqlError> {
    store::seed_current_text(tx, document_id, blocks, false)
}

/// 重交同一夹具资料时按文档和块序号复用块 ID，模拟真实解析器。
#[cfg(any(test, feature = "test-support"))]
pub(crate) fn seed_stable_current_text(
    tx: &mut Tx<'_>,
    document_id: &str,
    blocks: &[(&str, Option<&str>, &str, Option<u32>)],
) -> Result<(), SqlError> {
    store::seed_current_text(tx, document_id, blocks, true)
}

/// 最近一次解析的结论是不支持的文档；[`current_text_blocks`] 对它们返回空，即使更早的解析结果还在。
pub(crate) fn unsupported_documents(
    view: &Query<'_>,
) -> Result<std::collections::HashSet<String>, SqlError> {
    store::unsupported_documents(view)
}

/// 有当前解析结果的文档（给 `llm run --all`）。同一文档后来又有了新代次的，[`current_text_blocks`] 会再核对。
pub(crate) fn current_documents(view: &Query<'_>, limit: u32) -> Result<Vec<String>, SqlError> {
    store::current_documents(view, limit)
}

/// 分页读取曾发布解析输入的资料，并报告是否有未能排除的历史缺口。
pub(crate) fn legacy_model_inputs_after(
    view: &Query<'_>,
    after: &str,
    reset: (i64, Option<&str>),
    limit: u32,
) -> Result<Vec<(String, bool)>, SqlError> {
    let mut summaries: BTreeMap<_, _> =
        store::legacy_model_inputs_after(view, after, reset, limit)?
            .into_iter()
            .map(|(document, generation, incomplete)| (document, (generation, incomplete)))
            .collect();
    for (document, generation) in jobs::published_parse_generations_after(view, after, limit)? {
        let (last, incomplete) = summaries.entry(document).or_insert((0, true));
        *incomplete |= generation > *last;
    }
    Ok(summaries
        .into_iter()
        .take(limit as usize)
        .map(|(document, (_, incomplete))| (document, incomplete))
        .collect())
}

/// 解析摘要与任务独立验证。早于另一类证明的记录无法覆盖最后一次已发布输入。
pub(crate) fn legacy_dictionary_parse_evidence(
    view: &Query<'_>,
    document: &str,
) -> Result<(bool, bool), SqlError> {
    let summary = store::legacy_dictionary_summary_generation(view, document)?;
    let task = jobs::legacy_dictionary_parse_generation(view, document)?;
    Ok((
        summary.is_some() && summary >= task,
        task.is_some() && task >= summary,
    ))
}

/// 分页核实历史后，逐代返回仍有效的解析结果及声明块数。
pub(crate) fn legacy_model_current_generations(
    view: &Query<'_>,
    document: &str,
) -> Result<Vec<(u32, u64)>, SqlError> {
    store::legacy_model_current_generations(view, document)
}

/// HLC 的打包值 → RFC 3339（UTC，毫秒），与导入报告同一写法。
fn hlc_text(packed: i64) -> String {
    crate::modules::ingest::rfc3339_hlc(packed)
}

/// 检索用的有效代：较新的 blocked 行不能替换已成功发布的 IR。
pub(crate) fn search_generation(view: &Query<'_>, document: &str) -> Result<Option<u32>, SqlError> {
    use crate::infra::db::Param;
    let mut before = i64::MAX;
    loop {
        let row = view.query_opt(
            "SELECT generation, task_id FROM prs_result WHERE document_id = ?1 AND state = 'current' \
             AND generation < ?2 ORDER BY generation DESC LIMIT 1",
            &[document.into(), Param::from(before)],
            |row| Ok((row.get_i64(0)?, row.get_text(1)?)),
        )?;
        let Some((generation, task)) = row else {
            return Ok(None);
        };
        let generation = u32::try_from(generation).map_err(|_| SqlError::row_shape(0))?;
        match jobs::parse_done(view, document, generation, &task)? {
            Some(jobs::TaskState::Done) => return Ok(Some(generation)),
            Some(jobs::TaskState::Blocked) => before = i64::from(generation),
            _ => return Err(SqlError::row_shape(1)),
        }
    }
}

/// 从指定代按完整块 ID 读取。块序不是定位锚点；调用方另验有效代。
pub(crate) fn location_block(
    view: &Query<'_>,
    document: &str,
    generation: u32,
    block_id: &str,
) -> Result<Option<IrBlock>, SqlError> {
    store::block_by_id(view, document, generation, block_id).map(|row| row.map(ir_block))
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn pad_block_text_for_test(
    tx: &mut Tx<'_>,
    document: &str,
    generation: u32,
    block_id: &str,
    prefix: &str,
    suffix: &str,
) -> Result<usize, SqlError> {
    tx.execute(
        "UPDATE prs_block SET text=?4 || text || ?5 WHERE document_id=?1 AND generation=?2 AND block_id=?3",
        &[document.into(), generation.into(), block_id.into(), prefix.into(), suffix.into()],
    )
}

/// 当前代的解析状态与已识别格式，供导航摘要读取。
pub(crate) fn navigation_state(
    view: &Query<'_>,
    doc: &str,
) -> Result<(String, Option<String>), SqlError> {
    let Some(task) = jobs::latest_task(view, doc)? else {
        return Ok(("none".into(), None));
    };
    let result = store::find_result(view, doc, task.generation)?;
    let state = document_parse_state(
        task.state,
        result
            .as_ref()
            .is_some_and(|row| row.state != RESULT_SUPERSEDED),
    );
    let detected = match result {
        Some(row) if row.state != RESULT_SUPERSEDED => row.detected,
        _ => store::latest_result(view, doc)?.and_then(|row| row.detected),
    };
    Ok((state.unwrap_or("none").into(), detected))
}

pub(crate) fn navigation_blocks(
    view: &Query<'_>,
    doc: &str,
    generation: u32,
) -> Result<std::collections::BTreeSet<String>, SqlError> {
    Ok(view
        .query_all(
            "SELECT block_id FROM prs_block WHERE document_id=?1 AND generation=?2",
            &[doc.into(), generation.into()],
            |r| r.get_text(0),
        )?
        .into_iter()
        .collect())
}
