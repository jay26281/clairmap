//! 任务队列：解析、OCR、模型任务的排队、进度、暂停与恢复、断点续导（ING-012、LLM-009）。
//!
//! - 入队：新文档入库的同一个事务里 [`enqueue_once`]，重复内容不入队（ING-005 以 `job_task` 行数断言）；子文件派生的任务用
//!   [`enqueue_child`]（切片 5 起由消费循环调用）。
//! - 任务状态机与尝试记录（切片 3，docs/specs/sandbox.md 第 12、13 节）：消费运行 [`claim`] / [`claim_next_excluding`] 一个 `queued` 的任务
//!   （同一事务插入一行未结束的尝试记录），任务结束时 [`finish`] / [`finish_with_budget`]（带条件的提交）；长操作的启动恢复判定某个
//!   消费运行（`Parse` 或 `Extract`）已崩溃时，在同一个写事务里 [`recover_op`]（`infra::db::ops` 的 `recover_one`；长操作收尾的事务也调用它，
//!   所以一个消费运行结束之后不会留下它名下的 `running` 任务）。
//! - 任务种类（切片 8，ADR-0039 D93 第 1 点）：[`JobKind::Parse`]、[`JobKind::Extract`]、[`JobKind::Classify`]；解析提交时在同一事务里
//!   [`enqueue_next`] 排抽取任务（解析模块只多这一行，不依赖抽取模块）。解析的消费循环只认领 `parse`，抽取只认领 `extract` 与 `classify`。
//! - 汇总：[`run_counts`] 按操作 ID 从尝试记录汇总 `parse` done 事件与启动恢复补记的 failed 事件共用的计数，[`RunCounts::detail`]
//!   把它变成审计 `detail`（只有常量键、枚举与有界整数）。
//!
//! 全部更新都带条件（规范第 12.4 节）：认领要求 `queued`；提交要求 `running`、`op_id` 等于本次运行、尝试记录未结束，条件不满足就放弃
//! 这次结果（[`Finished::Lost`]），什么也不改。
//!
//! 表 `job_task`、`job_attempt` 在 `infra/db/migrations/job_000{1,2}_*.sql`，都是 L 类（本机状态，不同步，不随项目导出）。
//! 业务模块只能经这里的函数使用任务表（xtask R1：`job_` 开头的表只有 infra 可以引用）。

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::config::SandboxLevel;
use clairmap_contracts::worker::{AttemptResult, DoneWarnings, Missing, Reason};

use crate::infra::db::{AuditDetail, Param, Query, SqlError, Tx, enum_text, parse_enum};
use crate::infra::ids::uuid_v7;
use crate::infra::sandbox::AttemptOutcome;

/// 每个任务至多尝试的次数（规范第 6.2、12.5 节：至多重试 1 次）；可重试的原因同样计入。
pub(crate) const MAX_ATTEMPTS: u32 = 2;

/// 容器层数上限（规范第 10 节）：层数为它的任务不得回传子文件。
pub(crate) const MAX_DEPTH: u32 = 8;

/// 子文件预算（规范第 10 节，切片 5 定稿，ADR-0036 D62 第 1 点）：单个任务回传的子文件数上限（一次提交的事务与暂存过大）。
pub(crate) const MAX_TASK_CHILDREN: u64 = 200_000;

/// 子文件预算：整棵树的子文件数上限（库与队列被灌爆；正常资料碰不到）。
pub(crate) const MAX_TREE_CHILDREN: u64 = 1_000_000;

/// 子文件预算：整棵树的子文件累计字节的绝对下限（1 GiB）——累计字节超过根任务输入长度的
/// [`TREE_CHILD_BYTES_FACTOR`] 倍**且**超过它才算超限（多层嵌套的炸弹，每层都不显眼，乘起来很大）。所以整棵树的上限是
/// `max(根任务输入长度 × 1000, 1 GiB)`，由调用方按根任务的输入长度算进 [`TreeBudget`]（这里不知道根任务的输入长度）。
pub(crate) const MAX_TREE_CHILD_BYTES: u64 = 1024 * 1024 * 1024;

/// 子文件累计字节相对根任务输入长度的倍数（规范第 10 节）：超过它且超过 [`MAX_TREE_CHILD_BYTES`] 即 `archive_limit`。
pub(crate) const TREE_CHILD_BYTES_FACTOR: u64 = 1_000;

/// 取任务时一页的行数（[`claim_next`] 按页跳过本次运行待重试的任务）。
const CLAIM_PAGE: i64 = 64;

/// 任务种类。写进 `job_task.kind` 的文本是 [`JobKind::as_str`]。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum JobKind {
    /// 解析一个文档（切片 3 起有消费者）。
    Parse,
    /// 抽取一份文档的 IR（切片 8，ADR-0039 D93 第 1 点）：`subject_id` 为文档 ID，`generation` 是该文档的抽取代次。
    Extract,
    /// 对一份文档的原始字节做 YARA 分类（切片 8，ADR-0039 D92 第 2 点）。
    Classify,
    /// 项目内检索索引的持久唤醒（ADR-0044 D142）。
    Index,
}

impl JobKind {
    /// 存进数据库的文本（小写，永不改名）。
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Parse => "parse",
            Self::Extract => "extract",
            Self::Classify => "classify",
            Self::Index => "index",
        }
    }

    /// 数据库里的文本转回种类；本程序不认识的种类（更新的程序写入的）为 `None`。
    fn from_db(text: &str) -> Option<Self> {
        match text {
            "parse" => Some(Self::Parse),
            "extract" => Some(Self::Extract),
            "classify" => Some(Self::Classify),
            "index" => Some(Self::Index),
            _ => None,
        }
    }
}

/// 本程序认识、可以认领的任务种类（SQL 片段，与 [`JobKind::as_str`] 一致）：不认识的种类留给更新的程序。
/// 按任务 ID 认领（[`claim`]）时用；按种类取任务用 [`claim_next_excluding`] 的 `kinds` 参数。
const KNOWN_KINDS_SQL: &str = "kind IN ('parse', 'extract', 'classify', 'index')";

/// `kinds` 对应的 SQL 片段（种类文本是常量，不来自输入）。空列表返回 `None`：没有可认领的种类。
fn kinds_sql(kinds: &[JobKind]) -> Option<String> {
    if kinds.is_empty() {
        return None;
    }
    let mut unique: Vec<&str> = kinds.iter().map(|kind| kind.as_str()).collect();
    unique.sort_unstable();
    unique.dedup();
    Some(format!(
        "kind IN ({})",
        unique
            .iter()
            .map(|kind| format!("'{kind}'"))
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

/// 任务状态（`job_task.state`，规范第 12.1 节）。写进库的文本是 [`TaskState::as_str`]，永不改名。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum TaskState {
    /// 等待消费。
    Queued,
    /// 已被某次消费运行认领（`op_id` 是那次运行的操作 ID）。
    Running,
    /// 成功（终态）。
    Done,
    /// 失败且不再自动重试（终态；可手动重新入队，尝试次数清零）。
    Failed,
    /// 没有可用的解析器（终态）。
    Unsupported,
    /// 需要外部条件，如加密文件的口令（终态；条件满足后以新代次入队）。
    Blocked,
    /// 已暂缓（ADR-0036 D62 第 3 点，切片 5）：**不是终态**。长树的预计耗时超过阈值、用户选了“暂缓”或非交互下
    /// `parse.on_long_tree = hold` 时，这棵树还排着的任务进 `held`；消费时跳过（[`claim_next`] 只取 `queued`），
    /// [`resume_held`] 放回 `queued`，代次与尝试次数不变。
    Held,
    /// 资料退出后撤销，不能重试。
    Retired,
}

impl TaskState {
    /// 存进数据库的文本。
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Unsupported => "unsupported",
            Self::Blocked => "blocked",
            Self::Held => "held",
            Self::Retired => "retired",
        }
    }

    /// 数据库里的文本转回状态。
    pub(crate) fn from_db(text: &str) -> Option<Self> {
        [
            Self::Queued,
            Self::Running,
            Self::Done,
            Self::Failed,
            Self::Unsupported,
            Self::Blocked,
            Self::Held,
            Self::Retired,
        ]
        .into_iter()
        .find(|state| state.as_str() == text)
    }
}

/// `u64` 计数写进 INTEGER 列：超过 `i64::MAX` 的（实际不可能）按 `i64::MAX` 记，不 panic。
fn sql_int(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

/// INTEGER 列读回 `u64`：负数（约束不允许，实际不可能）按 0。
fn from_sql_int(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

/// INTEGER 列读回 `u32`：越界按边界值。
fn from_sql_u32(value: i64) -> u32 {
    u32::try_from(value.max(0)).unwrap_or(u32::MAX)
}

/// 契约枚举在库里的文本（与 JSON 序列化一致）。
fn text_of<T: serde::Serialize>(value: &T) -> Option<String> {
    enum_text(value)
}

#[cfg(test)]
thread_local! {
    static PARSE_REGISTRATIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// 取出当前测试线程发出的解析待办插入语句次数。
#[cfg(test)]
pub(crate) fn take_parse_registration_count() -> usize {
    PARSE_REGISTRATIONS.with(|count| count.replace(0))
}

/// 在 `tx` 里为 `(kind, subject_id, generation)` 入队一个任务，已经有就什么也不做。返回是否新建了任务。
///
/// `generation` 缺省 0；重解析、重抽取用新的 generation 追加新任务。`subject_id` 是被处理对象的 ID（文档 ID），不得是名称或路径。
/// 任务 ID 是 UUIDv7；写入与调用方的业务写入在同一个事务里提交或回滚，所以不会出现“文档入库了而任务没排上”。
/// 入队的是根任务：`root_task_id` 等于自身 `task_id`，`depth` 为 0（子文件派生的任务用 [`enqueue_child`]）。
pub(crate) fn enqueue_once(
    tx: &mut Tx<'_>,
    kind: JobKind,
    subject_id: &str,
    generation: u32,
) -> Result<bool, SqlError> {
    let task_id = uuid_v7().map_err(|_| SqlError::id_unavailable())?;
    let hlc = tx.hlc_packed();
    #[cfg(test)]
    if kind == JobKind::Parse {
        PARSE_REGISTRATIONS.with(|count| count.set(count.get() + 1));
    }
    let inserted = tx.execute(
        "INSERT OR IGNORE INTO job_task \
         (task_id, kind, subject_id, generation, state, priority, attempts, error_class, \
          created_hlc, updated_hlc, root_task_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, 0, 0, NULL, ?6, ?6, ?1)",
        &[
            Param::from(&task_id),
            Param::from(kind.as_str()),
            Param::from(subject_id),
            Param::from(generation),
            Param::from(TaskState::Queued.as_str()),
            Param::from(hlc),
        ],
    )?;
    Ok(inserted == 1)
}

/// 文件导入在同一个写事务里合批插入初代解析任务。任务 ID 仍在登记每个新文档时生成。
#[derive(Default)]
pub(crate) struct ParseEnqueue {
    pending: Vec<(String, String)>,
}

impl ParseEnqueue {
    pub(crate) fn add(&mut self, document: &str) -> Result<(), SqlError> {
        let task = uuid_v7().map_err(|_| SqlError::id_unavailable())?;
        self.pending.push((task, document.to_owned()));
        Ok(())
    }

    /// 本组已登记而还没写进库的任务 ID。
    pub(crate) fn task_of(&self, document: &str) -> Option<&str> {
        self.pending
            .iter()
            .rev()
            .find(|(_, pending)| pending == document)
            .map(|(task, _)| task.as_str())
    }

    pub(crate) fn flush(&mut self, tx: &mut Tx<'_>) -> Result<(), SqlError> {
        for group in self.pending.chunks(256) {
            let rows = serde_json::to_string(group).map_err(|_| SqlError::row_shape(0))?;
            #[cfg(test)]
            PARSE_REGISTRATIONS.with(|count| count.set(count.get() + 1));
            tx.execute(
                "INSERT OR IGNORE INTO job_task
                 (task_id, kind, subject_id, generation, state, priority, attempts, error_class,
                  created_hlc, updated_hlc, root_task_id)
                 SELECT value->>0, ?2, value->>1, 0, ?3, 0, 0, NULL, ?4, ?4, value->>0
                 FROM json_each(?1) ORDER BY key",
                &[
                    rows.as_str().into(),
                    JobKind::Parse.as_str().into(),
                    TaskState::Queued.as_str().into(),
                    tx.hlc_packed().into(),
                ],
            )?;
        }
        self.pending.clear();
        Ok(())
    }
}

/// 为 `parent` 的一个子文件（已入库为文档 `subject_id`）入队一个解析任务，已经有就什么也不做。返回是否新建了任务。
///
/// 子任务指向整棵树的根（`root_task_id` 取父任务的），层数为父任务加 1（规范第 10 节）。整棵树的子文件累计在父任务提交时已加到根任务行上
/// （[`finish_with_budget`]），这里不再计。子文件的文档记录由导入模块建（切片 5 起 `modules::ingest::record_children`）。
pub(crate) fn enqueue_child(
    tx: &mut Tx<'_>,
    parent: &Claimed,
    subject_id: &str,
    generation: u32,
) -> Result<bool, SqlError> {
    let task_id = uuid_v7().map_err(|_| SqlError::id_unavailable())?;
    let hlc = tx.hlc_packed();
    let inserted = tx.execute(
        "INSERT OR IGNORE INTO job_task \
         (task_id, kind, subject_id, generation, state, priority, attempts, error_class, \
          created_hlc, updated_hlc, root_task_id, depth) \
         VALUES (?1, ?2, ?3, ?4, 'queued', 0, 0, NULL, ?5, ?5, ?6, ?7)",
        &[
            Param::from(&task_id),
            Param::from(parent.kind.as_str()),
            Param::from(subject_id),
            Param::from(generation),
            Param::from(hlc),
            Param::from(&parent.root_task_id),
            Param::from(parent.depth.saturating_add(1)),
        ],
    )?;
    Ok(inserted == 1)
}

/// 为 `subject_id` 排下一个代次的任务（切片 8，ADR-0039 D93 第 2 点）：已有同 `(kind, subject_id)` 的 `queued` 任务时不入队、
/// 返回 `None`；否则以“已有最大代次加 1”（没有则 0）入队一个根任务，返回代次。`running` 的照样入队：它可能读的是旧 IR。
///
/// 解析模块在 IR 写入成功的同一个写事务里调用它排抽取任务；`unsupported`、`blocked` 的解析结果没有块，不入队。
/// 抽取代次与解析代次各自计数（`job_task` 的唯一键是 `(kind, subject_id, generation)`）。
pub(crate) fn enqueue_next(
    tx: &mut Tx<'_>,
    kind: JobKind,
    subject_id: &str,
) -> Result<Option<u32>, SqlError> {
    let queued = tx.query_view().query_opt(
        "SELECT 1 FROM job_task WHERE kind = ?1 AND subject_id = ?2
           AND (state = 'queued' OR kind = 'extract' AND state = 'held' AND priority=?3) LIMIT 1",
        &[
            Param::from(kind.as_str()),
            Param::from(subject_id),
            AFTER_CHANGED_READING.into(),
        ],
        |row| row.get_i64(0),
    )?;
    if queued.is_some() {
        return Ok(None);
    }
    let last = tx.query_view().query_i64(
        "SELECT coalesce(max(generation), -1) FROM job_task WHERE kind = ?1 AND subject_id = ?2",
        &[Param::from(kind.as_str()), Param::from(subject_id)],
    )?;
    // `last` 是 -1（还没有任务）时得 0；超过 u32 的代次（实际不可能）饱和到 u32::MAX，那一行已存在，入不了队。
    let generation = from_sql_u32(last.saturating_add(1));
    if enqueue_once(tx, kind, subject_id, generation)? {
        Ok(Some(generation))
    } else {
        Ok(None)
    }
}

/// 某种任务的总数（含已完成与失败的）。只有测试按行数断言（ING-005）；任务状态命令随切片 4 加入时再去掉 `cfg(test)`。
#[cfg(test)]
pub(crate) fn count(view: &Query<'_>, kind: JobKind) -> Result<i64, SqlError> {
    view.query_i64(
        "SELECT count(*) FROM job_task WHERE kind = ?1",
        &[Param::from(kind.as_str())],
    )
}

/// 测试：一行任务（文档 ID，状态，尝试次数，`error_class`，`op_id`）。
#[cfg(test)]
pub(crate) type TaskRowForTests = (String, String, i64, Option<String>, Option<String>);

/// 测试：一行尝试记录（序号，结果，原因，操作 ID）。
#[cfg(test)]
pub(crate) type AttemptRowForTests = (i64, Option<String>, Option<String>, String);

/// 测试：某种任务的全部行，按文档 ID 与代次排序。业务模块的测试不能直接写 `job_` 表（xtask R1），经它读。
#[cfg(test)]
pub(crate) fn tasks_for_tests(
    view: &Query<'_>,
    kind: JobKind,
) -> Result<Vec<TaskRowForTests>, SqlError> {
    view.query_all(
        "SELECT subject_id, state, attempts, error_class, op_id FROM job_task \
         WHERE kind = ?1 ORDER BY subject_id, generation",
        &[Param::from(kind.as_str())],
        |row| {
            Ok((
                row.get_text(0)?,
                row.get_text(1)?,
                row.get_i64(2)?,
                row.get_opt_text(3)?,
                row.get_opt_text(4)?,
            ))
        },
    )
}

/// 测试：文档 `subject_id` 的全部尝试记录，按序号。
#[cfg(test)]
pub(crate) fn attempts_for_tests(
    view: &Query<'_>,
    subject_id: &str,
) -> Result<Vec<AttemptRowForTests>, SqlError> {
    view.query_all(
        "SELECT a.ordinal, a.result, a.reason, a.op_id FROM job_attempt a \
         JOIN job_task t ON t.task_id = a.task_id WHERE t.subject_id = ?1 ORDER BY a.ordinal",
        &[Param::from(subject_id)],
        |row| {
            Ok((
                row.get_i64(0)?,
                row.get_opt_text(1)?,
                row.get_opt_text(2)?,
                row.get_text(3)?,
            ))
        },
    )
}

/// 一条尝试的（序号，解析器 / 抽取器标识，版本，耗时毫秒）。
#[cfg(test)]
pub(crate) type AttemptParser = (i64, Option<String>, Option<String>, Option<u64>);

/// 测试：文档 `subject_id` 的尝试记录里的解析器 / 抽取器标识与耗时，按序号：（序号，标识，版本，耗时毫秒）。
/// 抽取的尝试记 `clairmap.rules` 与引擎版本（ADR-0039 D93 第 7 点）；同一种类的尝试经 `t.kind` 过滤。
#[cfg(test)]
pub(crate) fn attempt_parsers_for_tests(
    view: &Query<'_>,
    subject_id: &str,
    kind: JobKind,
) -> Result<Vec<AttemptParser>, SqlError> {
    view.query_all(
        "SELECT a.ordinal, a.parser_id, a.parser_version, a.duration_ms FROM job_attempt a \
         JOIN job_task t ON t.task_id = a.task_id \
         WHERE t.subject_id = ?1 AND t.kind = ?2 ORDER BY a.ordinal",
        &[Param::from(subject_id), Param::from(kind.as_str())],
        |row| {
            Ok((
                row.get_i64(0)?,
                row.get_opt_text(1)?,
                row.get_opt_text(2)?,
                row.get_opt_i64(3)?.map(from_sql_int),
            ))
        },
    )
}

/// 测试：一行尝试记录的实际等级与缺失项（`sandbox_level`、`missing` 列）。
#[cfg(test)]
pub(crate) type AttemptLevelForTests = (Option<String>, Option<String>);

/// 测试：文档 `subject_id` 的 `kind` 尝试的实际等级与缺失项，按序号。
#[cfg(test)]
pub(crate) fn attempt_levels_for_tests(
    view: &Query<'_>,
    subject_id: &str,
    kind: JobKind,
) -> Result<Vec<AttemptLevelForTests>, SqlError> {
    view.query_all(
        "SELECT a.sandbox_level, a.missing FROM job_attempt a \
         JOIN job_task t ON t.task_id = a.task_id \
         WHERE t.subject_id = ?1 AND t.kind = ?2 ORDER BY a.ordinal",
        &[Param::from(subject_id), Param::from(kind.as_str())],
        |row| Ok((row.get_opt_text(0)?, row.get_opt_text(1)?)),
    )
}

/// 测试：一行尝试记录的耗时（尝试 ID，结果，尝试耗时，槽位时间）。
#[cfg(test)]
pub(crate) type SlotRowForTests = (String, Option<String>, Option<u64>, Option<u64>);

/// 测试：文档 `subject_id` 的尝试记录的耗时，按序号。
#[cfg(test)]
pub(crate) fn slots_for_tests(
    view: &Query<'_>,
    subject_id: &str,
) -> Result<Vec<SlotRowForTests>, SqlError> {
    view.query_all(
        "SELECT a.attempt_id, a.result, a.duration_ms, a.slot_ms FROM job_attempt a \
         JOIN job_task t ON t.task_id = a.task_id WHERE t.subject_id = ?1 ORDER BY a.ordinal",
        &[Param::from(subject_id)],
        |row| {
            Ok((
                row.get_text(0)?,
                row.get_opt_text(1)?,
                row.get_opt_i64(2)?.map(from_sql_int),
                row.get_opt_i64(3)?.map(from_sql_int),
            ))
        },
    )
}

/// 任务 `task_id` 的被处理对象 ID（文档 ID）；没有这个任务为 `None`。消费循环用它找根任务的输入长度（子文件预算的 200 倍上限）。
pub(crate) fn subject_of(view: &Query<'_>, task_id: &str) -> Result<Option<String>, SqlError> {
    view.query_opt(
        "SELECT subject_id FROM job_task WHERE task_id = ?1",
        &[Param::from(task_id)],
        |row| row.get_text(0),
    )
}

// ---------------------------------------------------------------------------------------------
// 认领
// ---------------------------------------------------------------------------------------------

/// 认领成功（[`claim`]）：任务已由 `queued` 改为 `running`，同一事务里插入了一行未结束的尝试记录。
///
/// 字段是认领那一刻库里的值；消费循环据此构造派发（`infra::sandbox::Dispatch`）并在结束时 [`finish`]。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Claimed {
    /// 任务 ID（`job_task.task_id`）。
    pub(crate) task_id: String,
    /// 认领它的消费运行的操作 ID（`job_task.op_id` 与 `job_attempt.op_id`）。
    pub(crate) op_id: String,
    /// 本次尝试的 ID（`job_attempt.attempt_id`，UUIDv7）。
    pub(crate) attempt_id: String,
    /// 本次尝试的序号（`job_attempt.ordinal`）：该任务已有尝试记录数加 1，从 1 起，含 `interrupted` 与 `redirected`。
    pub(crate) ordinal: u32,
    /// 本次尝试的开始 HLC（`job_attempt.started_hlc`，打包形式，即认领事务的 HLC）。
    pub(crate) started_hlc: i64,
    /// 任务种类（`job_task.kind`）。
    pub(crate) kind: JobKind,
    /// 被处理对象的 ID（`job_task.subject_id`，文档 ID）。
    pub(crate) subject_id: String,
    /// 代次（`job_task.generation`）。
    pub(crate) generation: u32,
    /// 认领之前已计入的尝试次数（`job_task.attempts`：已结束、结果不是 `interrupted` 也不是 `redirected` 的尝试数）。
    pub(crate) attempts: u32,
    /// 根任务的 ID（`job_task.root_task_id`；根任务等于 `task_id`）。
    pub(crate) root_task_id: String,
    /// 容器层数（`job_task.depth`；根任务 0）。
    pub(crate) depth: u32,
    /// 认领那一刻根任务行上整棵树已发布的子文件个数（`tree_children`）：算本任务的子文件额度用，提交时再带条件地核对。
    pub(crate) tree_children: u64,
    /// 认领那一刻根任务行上整棵树已发布的子文件明文字节数（`tree_child_bytes`）。
    pub(crate) tree_child_bytes: u64,
}

/// 在 `tx` 里插入任务 `task_id` 的下一次未结束的尝试记录，返回（尝试 ID，序号）。序号取已有记录的最大序号加 1
/// （运行级原因删去的记录不占序号；与“已有记录数加 1”在没有删除时相同）。
fn open_attempt(
    tx: &mut Tx<'_>,
    task_id: &str,
    op_id: &str,
    started_hlc: i64,
) -> Result<(String, u32), SqlError> {
    let attempt_id = uuid_v7().map_err(|_| SqlError::id_unavailable())?;
    let last = tx.query_view().query_i64(
        "SELECT coalesce(max(ordinal), 0) FROM job_attempt WHERE task_id = ?1",
        &[Param::from(task_id)],
    )?;
    let ordinal = from_sql_u32(last.saturating_add(1));
    tx.execute(
        "INSERT INTO job_attempt (attempt_id, task_id, op_id, ordinal, started_hlc) \
         VALUES (?1, ?2, ?3, ?4, ?5)",
        &[
            Param::from(&attempt_id),
            Param::from(task_id),
            Param::from(op_id),
            Param::from(ordinal),
            Param::from(started_hlc),
        ],
    )?;
    Ok((attempt_id, ordinal))
}

/// 认领任务 `task_id`（规范第 12.4 节）：条件是任务 ID 匹配、状态为 `queued`、种类是本程序认识的，把状态改为 `running`、写入 `op_id`，
/// 并在同一事务里插入一行未结束的尝试记录（`ordinal` 为已有尝试记录的最大序号加 1）。改动行数不为 1 时返回 `Ok(None)`，调用方跳过这个任务。
pub(crate) fn claim(
    tx: &mut Tx<'_>,
    task_id: &str,
    op_id: &str,
) -> Result<Option<Claimed>, SqlError> {
    let hlc = tx.hlc_packed();
    let changed = tx.execute(
        &format!(
            "UPDATE job_task SET state = 'running', op_id = ?2, updated_hlc = ?3 \
             WHERE task_id = ?1 AND state = 'queued' AND {KNOWN_KINDS_SQL}
               AND (kind <> 'extract' OR NOT EXISTS (
                 SELECT 1 FROM job_task other WHERE other.subject_id=job_task.subject_id
                   AND ((other.kind='extract' AND other.state='running')
                    OR (other.kind='parse' AND other.priority={CHANGED_READING} AND other.state IN ('queued','running')))))"
        ),
        &[Param::from(task_id), Param::from(op_id), Param::from(hlc)],
    )?;
    if changed != 1 {
        return Ok(None);
    }
    let row = tx.query_opt(
        "SELECT t.kind, t.subject_id, t.generation, t.attempts, t.root_task_id, t.depth, \
                r.tree_children, r.tree_child_bytes \
         FROM job_task t LEFT JOIN job_task r ON r.task_id = t.root_task_id \
         WHERE t.task_id = ?1",
        &[Param::from(task_id)],
        |row| {
            Ok((
                row.get_text(0)?,
                row.get_text(1)?,
                row.get_i64(2)?,
                row.get_i64(3)?,
                row.get_text(4)?,
                row.get_i64(5)?,
                row.get_opt_i64(6)?,
                row.get_opt_i64(7)?,
            ))
        },
    )?;
    let Some((kind, subject_id, generation, attempts, root_task_id, depth, tree_n, tree_b)) = row
    else {
        return Ok(None); // 刚改过的行不可能读不到；万一读不到，不派发
    };
    // 上面的更新只认领本程序认识的种类，所以这里总能转回来。
    let kind = JobKind::from_db(&kind).unwrap_or(JobKind::Parse);
    let (attempt_id, ordinal) = open_attempt(tx, task_id, op_id, hlc)?;
    Ok(Some(Claimed {
        task_id: task_id.to_string(),
        op_id: op_id.to_string(),
        attempt_id,
        ordinal,
        started_hlc: hlc,
        kind,
        subject_id,
        generation: from_sql_u32(generation),
        attempts: from_sql_u32(attempts),
        root_task_id,
        depth: from_sql_u32(depth),
        // 根任务行不见了（应用层保证不会）：按整棵树还没有子文件算，提交时的带条件更新会落空，结果按 archive_limit 失败。
        tree_children: tree_n.map_or(0, from_sql_int),
        tree_child_bytes: tree_b.map_or(0, from_sql_int),
    }))
}

/// 按取任务顺序（规范第 12.6 节：`priority` 降序、`created_hlc` 升序、`task_id` 升序）认领下一个 `queued` 的任务，跳过 `skip`
/// 里的任务（本次运行里待重试的任务排在全部其他任务之后，由调用方最后逐个 [`claim`]）。没有可认领的任务为 `None`。
///
/// 每次都重新查询，所以运行期间别的进程新入队的任务也能取到。消费循环用 [`claim_next_excluding`]；这一个给测试用（只认解析任务）。
#[cfg(test)]
pub(crate) fn claim_next(
    tx: &mut Tx<'_>,
    op_id: &str,
    skip: &BTreeSet<String>,
) -> Result<Option<Claimed>, SqlError> {
    claim_next_excluding(tx, op_id, &[JobKind::Parse], skip, &[])
}

/// 同 [`claim_next`]，只认领 `kinds` 里的种类（解析的消费循环传 `&[JobKind::Parse]`，抽取只认 `extract` 与 `classify`；
/// ADR-0039 D93 第 1 点），另跳过 `roots` 里那些树（`root_task_id`）的任务：长树的提醒还在等回答时，这棵树的任务先不取
/// （ADR-0036 D62 第 3 点：只有这棵树的任务等回答，别的树照常处理）。`kinds` 为空时没有可认领的任务。
pub(crate) fn claim_next_excluding(
    tx: &mut Tx<'_>,
    op_id: &str,
    kinds: &[JobKind],
    skip: &BTreeSet<String>,
    roots: &[String],
) -> Result<Option<Claimed>, SqlError> {
    // 每种只取队首，再按原顺序比较。索引可同时满足种类与排序，不必读取其他队列或排序整段优先级。
    let exclude_sql = if roots.is_empty() {
        String::new()
    } else {
        let marks = (7..7 + roots.len())
            .map(|index| format!("?{index}"))
            .collect::<Vec<_>>()
            .join(", ");
        format!(" AND (root_task_id IS NULL OR root_task_id NOT IN ({marks}))")
    };
    let sql = format!(
        "SELECT task_id, priority, created_hlc FROM job_task INDEXED BY job_task_queued_kind \
         WHERE state = 'queued' AND kind = ?6{exclude_sql} \
           AND (?6 <> 'extract' OR NOT EXISTS (SELECT 1 FROM job_task p WHERE p.subject_id=job_task.subject_id
                AND ((p.kind='parse' AND p.priority={CHANGED_READING} AND p.state IN ('queued','running'))
                 OR (p.kind='extract' AND p.state='running')))) \
           AND (?1 = 0 OR priority < ?2 OR (priority = ?2 AND (created_hlc, task_id) > (?3, ?4))) \
         ORDER BY priority DESC, created_hlc, task_id LIMIT ?5"
    );
    let mut head = None;
    for kind in kinds {
        if let Some(next) = claim_candidate(tx, *kind, skip, roots, &sql)?
            && head.as_ref().is_none_or(|old| &next < old)
        {
            head = Some(next);
        }
    }
    match head {
        Some((_, _, task_id)) => claim(tx, &task_id, op_id),
        None => Ok(None),
    }
}

type QueueEntry = (std::cmp::Reverse<i64>, i64, String);

fn claim_candidate(
    tx: &Tx<'_>,
    kind: JobKind,
    skip: &BTreeSet<String>,
    roots: &[String],
    sql: &str,
) -> Result<Option<QueueEntry>, SqlError> {
    let mut after: Option<QueueEntry> = None;
    let limit = if skip.is_empty() { 1 } else { CLAIM_PAGE };
    loop {
        let (has_after, priority, created, last_id) = match &after {
            Some((priority, created, id)) => (1_i64, priority.0, *created, id.as_str()),
            None => (0, 0, 0, ""),
        };
        let mut params = vec![
            Param::from(has_after),
            Param::from(priority),
            Param::from(created),
            Param::from(last_id),
            Param::from(limit),
            Param::from(kind.as_str()),
        ];
        params.extend(roots.iter().map(Param::from));
        let page = tx.query_all(sql, &params, |row| {
            Ok((
                std::cmp::Reverse(row.get_i64(1)?),
                row.get_i64(2)?,
                row.get_text(0)?,
            ))
        })?;
        let Some(last) = page.last() else {
            return Ok(None);
        };
        after = Some(last.clone());
        if let Some(entry) = page.into_iter().find(|entry| !skip.contains(&entry.2)) {
            return Ok(Some(entry));
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 提交
// ---------------------------------------------------------------------------------------------

/// [`finish`] 的结果（规范第 12.3、12.4 节）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Finished {
    /// 条件不满足：任务已不是本运行名下的 `running`，或尝试记录已结束（改动行数不为 1）。什么也没改，尝试记录不动；
    /// 调用方放弃这次结果、删除暂存。
    Lost,
    /// 运行级原因（`sandbox_unavailable`、`location_unprotected`、`worker_unavailable`）：不算尝试。本次插入的未结束尝试记录
    /// 已删除，任务回到 `queued`、清空 `op_id`；调用方不再提交新任务，取完进行中的结果后中止本次运行。
    Released,
    /// 改派（`AttemptOutcome.result` 为 `redirected`；是否允许改派由调用方事先判定）：本次尝试记 `redirected`，任务仍是
    /// `running`、`op_id` 不变；同一事务里插入了下一次尝试的未结束记录，调用方把任务派给改派目标的种类。
    Redirected {
        /// 下一次尝试（`ordinal` 加 1）。
        next: Claimed,
    },
    /// 已提交：尝试记录已结束（`ended_hlc`、各列），任务进入 `state`；`state` 为 `queued` 时排到本次运行队尾重试
    /// （可重试的原因且已计入的尝试次数小于 2），离开 `running` 时清空 `op_id`。
    Committed {
        /// 任务的新状态。
        state: TaskState,
        /// 最终写进尝试记录的结果。通常等于 `AttemptOutcome.result`；成功的结果在提交时整棵树的子文件额度已被并发的兄弟任务
        /// 用掉（带条件的更新落空），则改记 `failed`（规范第 10 节）——调用方只在这里为 `done` 时发布暂存的子文件、保留结果。
        result: AttemptResult,
        /// 最终写进尝试记录的原因（上述情形为 `archive_limit`）。
        reason: Option<Reason>,
    },
}

/// 整棵树的子文件预算（规范第 10 节）：提交成功的结果时，根任务行上的累计加上本任务的子文件后不得超过它。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TreeBudget {
    /// 子文件个数上限（整棵树合计）。
    pub(crate) max_children: u64,
    /// 子文件累计字节上限（整棵树合计）：`max(根任务输入长度 × 1000, 1 GiB)`。
    pub(crate) max_child_bytes: u64,
}

impl TreeBudget {
    /// 只有绝对上限（不知道根任务的输入长度时，[`finish`] 用它）：个数照整棵树的上限，字节取 [`MAX_TREE_CHILD_BYTES`]——
    /// 根长度未知就无从比较倍数，按新规则里最保守的那一档（1 GiB）执行，不比任何已知根长度的预算宽。
    pub(crate) const ABSOLUTE: Self = Self {
        max_children: MAX_TREE_CHILDREN,
        max_child_bytes: MAX_TREE_CHILD_BYTES,
    };

    /// 按根任务的输入长度算出的预算：累计字节的上限是 `max(根长度 × 1000, 1 GiB)`（D62 第 1 点：两个条件都满足才超限）。
    pub(crate) fn for_root_len(root_len: u64) -> Self {
        Self {
            max_children: MAX_TREE_CHILDREN,
            max_child_bytes: root_len
                .saturating_mul(TREE_CHILD_BYTES_FACTOR)
                .max(MAX_TREE_CHILD_BYTES),
        }
    }
}

/// 结束一次尝试并按结果迁移任务（规范第 12.3–12.5 节），整棵树的预算只用绝对上限。见 [`finish_with_budget`]。
/// 消费循环用带预算的版本；这个冻结签名留给不知道根任务输入长度的调用方。
#[cfg_attr(
    not(test),
    allow(dead_code, reason = "冻结的签名；消费循环用 finish_with_budget")
)]
pub(crate) fn finish(
    tx: &mut Tx<'_>,
    claimed: &Claimed,
    outcome: &AttemptOutcome,
) -> Result<Finished, SqlError> {
    finish_with_budget(tx, claimed, outcome, TreeBudget::ABSOLUTE)
}

/// 结束一次尝试并按结果迁移任务（规范第 12.3–12.5 节）。全部更新带条件：任务状态为 `running` 且 `op_id` 等于 `claimed.op_id`，
/// 尝试记录的 `ended_hlc` 为空；条件不满足为 [`Finished::Lost`]，什么也不改。
///
/// - 成功：`done`，清空 `error_class`；带子文件时在根任务行上带条件地增加整棵树的累计，超出 `budget` 则改记 `archive_limit` 失败；
/// - `unsupported`、`blocked`：对应终态；
/// - 可重试的原因（`crashed`、`internal`、`locked`、`insufficient_space`）且计入本次后尝试次数小于 2：回到 `queued`；
///   否则与不可重试的原因一样进 `failed`，`error_class` 写原因；`failed` 而没有原因按 `internal`；
/// - `interrupted`（运行中途因数据库忙等中止）：回到 `queued`，尝试次数不变；
/// - 运行级原因：[`Finished::Released`]；改派：[`Finished::Redirected`]。
///
/// 状态变化与任务结果（切片 4 起含 IR）在同一个写事务里提交；IR 的写入与子文件的发布不在这里。
pub(crate) fn finish_with_budget(
    tx: &mut Tx<'_>,
    claimed: &Claimed,
    outcome: &AttemptOutcome,
    budget: TreeBudget,
) -> Result<Finished, SqlError> {
    let hlc = tx.hlc_packed();
    // 条件：任务仍是本运行名下的 running，且本次尝试未结束。先做这一条“只改 updated_hlc”的条件更新，落空则什么也没改。
    let owned = tx.execute(
        "UPDATE job_task SET updated_hlc = ?4 \
         WHERE task_id = ?1 AND state = 'running' AND op_id = ?2 \
           AND EXISTS (SELECT 1 FROM job_attempt \
                       WHERE attempt_id = ?3 AND task_id = ?1 AND ended_hlc IS NULL)",
        &[
            Param::from(&claimed.task_id),
            Param::from(&claimed.op_id),
            Param::from(&claimed.attempt_id),
            Param::from(hlc),
        ],
    )?;
    if owned != 1 {
        return Ok(Finished::Lost);
    }

    if let Some(reason) = outcome.reason
        && reason.is_run_level()
    {
        tx.execute(
            "DELETE FROM job_attempt WHERE attempt_id = ?1 AND ended_hlc IS NULL",
            &[Param::from(&claimed.attempt_id)],
        )?;
        tx.execute(
            "UPDATE job_task SET state = 'queued', op_id = NULL \
             WHERE task_id = ?1 AND state = 'running' AND op_id = ?2",
            &[Param::from(&claimed.task_id), Param::from(&claimed.op_id)],
        )?;
        return Ok(Finished::Released);
    }

    if outcome.result == AttemptResult::Redirected {
        end_attempt(tx, claimed, outcome, AttemptResult::Redirected, None, hlc)?;
        let (attempt_id, ordinal) = open_attempt(tx, &claimed.task_id, &claimed.op_id, hlc)?;
        return Ok(Finished::Redirected {
            next: Claimed {
                attempt_id,
                ordinal,
                started_hlc: hlc,
                ..claimed.clone()
            },
        });
    }

    let (mut result, mut reason) = normalize(outcome);
    // 带子文件的两种结果（`done` 与 `blocked`：部分加密的容器先展开能展开的成员，D63 第 3 点）都计入整棵树的累计。
    if matches!(result, AttemptResult::Done | AttemptResult::Blocked)
        && (outcome.children > 0 || outcome.child_bytes > 0)
    {
        let charged = tx.execute(
            "UPDATE job_task SET tree_children = tree_children + ?2, \
                                 tree_child_bytes = tree_child_bytes + ?3 \
             WHERE task_id = ?1 AND tree_children + ?2 <= ?4 AND tree_child_bytes + ?3 <= ?5",
            &[
                Param::from(&claimed.root_task_id),
                Param::from(sql_int(outcome.children)),
                Param::from(sql_int(outcome.child_bytes)),
                Param::from(sql_int(budget.max_children)),
                Param::from(sql_int(budget.max_child_bytes)),
            ],
        )?;
        if charged != 1 {
            result = AttemptResult::Failed;
            reason = Some(Reason::ArchiveLimit);
        }
    }

    let attempts = tx.query_view().query_i64(
        "SELECT attempts FROM job_task WHERE task_id = ?1",
        &[Param::from(&claimed.task_id)],
    )?;
    let counted =
        from_sql_u32(attempts).saturating_add(u32::from(result != AttemptResult::Interrupted));
    let (state, error_class) = match result {
        AttemptResult::Done => (TaskState::Done, ErrorClass::Clear),
        AttemptResult::Unsupported => (TaskState::Unsupported, ErrorClass::Keep),
        AttemptResult::Blocked => (TaskState::Blocked, ErrorClass::Keep),
        AttemptResult::Interrupted => (TaskState::Queued, ErrorClass::Keep),
        // `normalize` 已把改派之外的结果收拢，这里只剩 Failed。
        AttemptResult::Failed | AttemptResult::Redirected => {
            let why = reason.unwrap_or(Reason::Internal);
            let state = if why.is_retryable() && counted < MAX_ATTEMPTS {
                TaskState::Queued
            } else {
                TaskState::Failed
            };
            (state, ErrorClass::Set(why))
        }
    };
    let (set_class, class_text) = match error_class {
        ErrorClass::Keep => (0_i64, None),
        ErrorClass::Clear => (1, None),
        ErrorClass::Set(why) => (1, text_of(&why)),
    };
    tx.execute(
        "UPDATE job_task SET state = ?3, op_id = NULL, attempts = ?4, \
                             error_class = CASE ?5 WHEN 1 THEN ?6 ELSE error_class END \
         WHERE task_id = ?1 AND state = 'running' AND op_id = ?2",
        &[
            Param::from(&claimed.task_id),
            Param::from(&claimed.op_id),
            Param::from(state.as_str()),
            Param::from(counted),
            Param::from(set_class),
            Param::from(class_text.as_ref()),
        ],
    )?;
    end_attempt(tx, claimed, outcome, result, reason, hlc)?;
    Ok(Finished::Committed {
        state,
        result,
        reason,
    })
}

/// `job_task.error_class` 怎么改。
enum ErrorClass {
    /// 不动（`unsupported`、`blocked`、`interrupted`）。
    Keep,
    /// 清空（成功）。
    Clear,
    /// 写这个原因（失败）。
    Set(Reason),
}

/// 把结果与原因收拢成一致的一对：成功、`unsupported`、`blocked` 没有原因；`interrupted` 的原因是 `interrupted`；
/// `failed` 没有原因按 `internal`，原因为 `interrupted` 的 `failed` 按中断处理。改派与运行级原因由调用方先处理。
fn normalize(outcome: &AttemptOutcome) -> (AttemptResult, Option<Reason>) {
    match (outcome.result, outcome.reason) {
        (AttemptResult::Done | AttemptResult::Unsupported | AttemptResult::Blocked, _) => {
            (outcome.result, None)
        }
        (AttemptResult::Interrupted, _) | (_, Some(Reason::Interrupted)) => {
            (AttemptResult::Interrupted, Some(Reason::Interrupted))
        }
        (_, reason) => (
            AttemptResult::Failed,
            Some(reason.unwrap_or(Reason::Internal)),
        ),
    }
}

/// 缺失项写进 `missing` 列的 JSON 数组：按声明顺序、去重。
fn missing_json(missing: &[Missing]) -> Option<String> {
    let sorted: BTreeSet<Missing> = missing.iter().copied().collect();
    serde_json::to_string(&sorted.into_iter().collect::<Vec<_>>()).ok()
}

/// 结束尝试记录（带条件：结束时间为空），写入核心测量与判定的全部列（规范第 13 节）。
fn end_attempt(
    tx: &mut Tx<'_>,
    claimed: &Claimed,
    outcome: &AttemptOutcome,
    result: AttemptResult,
    reason: Option<Reason>,
    ended_hlc: i64,
) -> Result<usize, SqlError> {
    let level = outcome.level.as_ref();
    let level_text = level.and_then(|assessment| text_of(&assessment.level));
    let missing = level.and_then(|assessment| missing_json(&assessment.missing));
    let parser = outcome
        .parser
        .as_ref()
        .filter(|_| result == AttemptResult::Done);
    let warnings = outcome
        .warnings
        .as_ref()
        .and_then(|warnings| serde_json::to_string(warnings).ok());
    let exit_kind = outcome.exit.map(|exit| exit.kind.as_str());
    let exit_code = outcome.exit.and_then(|exit| exit.code).map(i64::from);
    let result_text = text_of(&result);
    let reason_text = reason.and_then(|reason| text_of(&reason));
    let worker_kind = outcome.worker_kind.as_ref().map(|kind| kind.as_str());
    tx.execute(
        "UPDATE job_attempt SET ended_hlc = ?2, duration_ms = ?3, result = ?4, reason = ?5, \
             sandbox_level = ?6, missing = ?7, worker_kind = ?8, worker_version = ?9, \
             parser_id = ?10, parser_version = ?11, peak_memory = ?12, bytes_read = ?13, \
             read_charged = ?14, output_bytes = ?15, children = ?16, child_bytes = ?17, \
             truncated = ?18, omitted_blocks = ?19, omitted_children = ?20, warnings = ?21, \
             stderr_bytes = ?22, exit_kind = ?23, exit_code = ?24 \
         WHERE attempt_id = ?1 AND ended_hlc IS NULL",
        &[
            Param::from(&claimed.attempt_id),
            Param::from(ended_hlc),
            Param::from(outcome.duration_ms.map(sql_int)),
            Param::from(result_text.as_ref()),
            Param::from(reason_text.as_ref()),
            Param::from(level_text.as_ref()),
            Param::from(missing.as_ref()),
            Param::from(worker_kind),
            Param::from(outcome.worker_version.as_ref()),
            Param::from(parser.map(|info| info.id.as_str())),
            Param::from(parser.map(|info| info.version.as_str())),
            Param::from(outcome.peak_memory.map(sql_int)),
            Param::from(sql_int(outcome.bytes_read)),
            Param::from(sql_int(outcome.read_charged)),
            Param::from(sql_int(outcome.output_bytes)),
            Param::from(sql_int(outcome.children)),
            Param::from(sql_int(outcome.child_bytes)),
            Param::from(outcome.truncated),
            Param::from(sql_int(outcome.omitted_blocks)),
            Param::from(sql_int(outcome.omitted_children)),
            Param::from(warnings.as_ref()),
            Param::from(sql_int(outcome.stderr_bytes)),
            Param::from(exit_kind),
            Param::from(exit_code),
        ],
    )
}

// ---------------------------------------------------------------------------------------------
// 启动恢复与汇总
// ---------------------------------------------------------------------------------------------

/// 一次消费运行的汇总计数：`parse` done 事件与启动恢复补记的 failed 事件共用同一组键（规范第 14.5 节）。只含有界整数与枚举。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RunCounts {
    /// 本次运行认领过的任务数（去重）。
    pub(crate) taken: u64,
    /// 结果为 `done` 的尝试数。
    pub(crate) done: u64,
    /// 结果为 `failed` 且任务因此进了 `failed` 的尝试数（不含回到队列重试的）。
    pub(crate) failed: u64,
    /// 结果为 `unsupported` 的尝试数。
    pub(crate) unsupported: u64,
    /// 结果为 `blocked` 的尝试数。
    pub(crate) blocked: u64,
    /// 因可重试的原因回到 `queued` 的尝试数。
    pub(crate) retried: u64,
    /// 结果为 `redirected` 的尝试数。
    pub(crate) redirected: u64,
    /// `truncated` 为 1 的尝试数。
    pub(crate) truncated: u64,
    /// 各失败原因的尝试数（`reason` 列，含重试的与 `interrupted`）。
    pub(crate) reasons: BTreeMap<Reason, u64>,
    /// 各告警类别的合计（`warnings` 列的四个固定键：`truncated`、`nul_removed`、`external_refs`、`hidden_content`）。
    pub(crate) warnings: BTreeMap<&'static str, u64>,
    /// 本次各 worker 里最低的实际等级（`sandbox_level` 列）；还没有 worker 为 `None`。
    pub(crate) lowest_level: Option<SandboxLevel>,
    /// 各 worker 实际缺失项的并集（`missing` 列）：审计 detail 的逐项布尔标志。
    pub(crate) missing: BTreeSet<Missing>,
}

/// 告警类别的固定键（`done.warnings` 的字段名）与它在审计 detail 里的键。
const WARNING_KEYS: [(&str, &str); 4] = [
    ("truncated", "warn_truncated"),
    ("nul_removed", "warn_nul_removed"),
    ("external_refs", "warn_external_refs"),
    ("hidden_content", "warn_hidden_content"),
];

/// 全部缺失项，按声明顺序（审计 detail 的逐项布尔标志，键名固定）。
pub(crate) const ALL_MISSING: [Missing; 29] = [
    Missing::W,
    Missing::N,
    Missing::P,
    Missing::K,
    Missing::D,
    Missing::H,
    Missing::S,
    Missing::R,
    Missing::FReadWide,
    Missing::FLockOnly,
    Missing::FNone,
    Missing::Win32k,
    Missing::DynamicCode,
    Missing::StrictHandle,
    Missing::ExtensionPoint,
    Missing::Font,
    Missing::ImageRemote,
    Missing::ImageLowIl,
    Missing::Aslr,
    Missing::HeapTerminate,
    Missing::Cfg,
    Missing::Cet,
    Missing::ProcDacl,
    Missing::JobDie,
    Missing::ErrorMode,
    Missing::Cgroup,
    Missing::Pidfd,
    Missing::LandlockNet,
    Missing::LandlockScope,
];

/// 缺失项在审计 detail 里的布尔标志键（`missing_` 加代号）。
pub(crate) const fn missing_key(item: Missing) -> &'static str {
    match item {
        Missing::W => "missing_w",
        Missing::N => "missing_n",
        Missing::P => "missing_p",
        Missing::K => "missing_k",
        Missing::D => "missing_d",
        Missing::H => "missing_h",
        Missing::S => "missing_s",
        Missing::R => "missing_r",
        Missing::FReadWide => "missing_f_read_wide",
        Missing::FLockOnly => "missing_f_lock_only",
        Missing::FNone => "missing_f_none",
        Missing::Win32k => "missing_win32k",
        Missing::DynamicCode => "missing_dynamic_code",
        Missing::StrictHandle => "missing_strict_handle",
        Missing::ExtensionPoint => "missing_extension_point",
        Missing::Font => "missing_font",
        Missing::ImageRemote => "missing_image_remote",
        Missing::ImageLowIl => "missing_image_low_il",
        Missing::Aslr => "missing_aslr",
        Missing::HeapTerminate => "missing_heap_terminate",
        Missing::Cfg => "missing_cfg",
        Missing::Cet => "missing_cet",
        Missing::ProcDacl => "missing_proc_dacl",
        Missing::JobDie => "missing_job_die",
        Missing::ErrorMode => "missing_error_mode",
        Missing::Cgroup => "missing_cgroup",
        Missing::Pidfd => "missing_pidfd",
        Missing::LandlockNet => "missing_landlock_net",
        Missing::LandlockScope => "missing_landlock_scope",
    }
}

/// 失败原因在审计 detail 里的计数键（`reason_` 加原因）。
pub(crate) const fn reason_key(reason: Reason) -> &'static str {
    match reason {
        Reason::Crashed => "reason_crashed",
        Reason::Internal => "reason_internal",
        Reason::Locked => "reason_locked",
        Reason::InsufficientSpace => "reason_insufficient_space",
        Reason::Timeout => "reason_timeout",
        Reason::MemoryLimit => "reason_memory_limit",
        Reason::OutputLimit => "reason_output_limit",
        Reason::ProtocolViolation => "reason_protocol_violation",
        Reason::SchemaInvalid => "reason_schema_invalid",
        Reason::ArchiveLimit => "reason_archive_limit",
        Reason::SandboxViolation => "reason_sandbox_violation",
        Reason::ParseError => "reason_parse_error",
        Reason::Integrity => "reason_integrity",
        Reason::SandboxUnavailable => "reason_sandbox_unavailable",
        Reason::LocationUnprotected => "reason_location_unprotected",
        Reason::WorkerUnavailable => "reason_worker_unavailable",
        Reason::Interrupted => "reason_interrupted",
        Reason::YaraCompile => "reason_yara_compile",
    }
}

/// 原因的短标识（`error_class` 的取值，与库里的文本一致）。
pub(crate) const fn reason_class(reason: Reason) -> &'static str {
    match reason {
        Reason::Crashed => "crashed",
        Reason::Internal => "internal",
        Reason::Locked => "locked",
        Reason::InsufficientSpace => "insufficient_space",
        Reason::Timeout => "timeout",
        Reason::MemoryLimit => "memory_limit",
        Reason::OutputLimit => "output_limit",
        Reason::ProtocolViolation => "protocol_violation",
        Reason::SchemaInvalid => "schema_invalid",
        Reason::ArchiveLimit => "archive_limit",
        Reason::SandboxViolation => "sandbox_violation",
        Reason::ParseError => "parse_error",
        Reason::Integrity => "integrity",
        Reason::SandboxUnavailable => "sandbox_unavailable",
        Reason::LocationUnprotected => "location_unprotected",
        Reason::WorkerUnavailable => "worker_unavailable",
        Reason::Interrupted => "interrupted",
        Reason::YaraCompile => "yara_compile",
    }
}

/// 等级在审计 detail 里的枚举值（小写）。
pub(crate) const fn level_label(level: SandboxLevel) -> &'static str {
    match level {
        SandboxLevel::L0 => "l0",
        SandboxLevel::L1 => "l1",
        SandboxLevel::L2 => "l2",
        SandboxLevel::L3 => "l3",
    }
}

impl RunCounts {
    /// 审计 detail（规范第 14.5 节）：计数、非零的各失败原因计数、四个告警类别的合计；有 worker 时另有 `sandbox_level`（本次最低的
    /// 实际等级）、`below_l2` 与全部缺失项的逐项布尔标志（键名固定）。只有常量键、枚举与有界整数。
    pub(crate) fn detail(&self) -> AuditDetail {
        let mut detail = AuditDetail::new()
            .count("taken", self.taken)
            .count("done", self.done)
            .count("failed", self.failed)
            .count("unsupported", self.unsupported)
            .count("blocked", self.blocked)
            .count("retried", self.retried)
            .count("redirected", self.redirected)
            .count("truncated", self.truncated);
        for (reason, count) in &self.reasons {
            if *count > 0 {
                detail = detail.count(reason_key(*reason), *count);
            }
        }
        for (name, key) in WARNING_KEYS {
            detail = detail.count(key, self.warnings.get(name).copied().unwrap_or(0));
        }
        if let Some(level) = self.lowest_level {
            detail = detail
                .label("sandbox_level", level_label(level))
                .flag("below_l2", level < SandboxLevel::L2)
                .merge(missing_flags(&self.missing));
        }
        detail
    }
}

/// 全部缺失项的逐项布尔标志（键名固定）。
pub(crate) fn missing_flags(missing: &BTreeSet<Missing>) -> AuditDetail {
    ALL_MISSING
        .into_iter()
        .fold(AuditDetail::new(), |detail, item| {
            detail.flag(missing_key(item), missing.contains(&item))
        })
}

/// 一次消费运行里成功结束的任务。
pub(crate) fn tasks_done_by(view: &Query<'_>, op_id: &str) -> Result<Vec<String>, SqlError> {
    view.query_all(
        "SELECT DISTINCT task_id FROM job_attempt WHERE op_id = ?1 AND result = 'done'",
        &[Param::from(op_id)],
        |row| row.get_text(0),
    )
}

/// 按操作 ID 从尝试记录汇总计数（规范第 14.5 节）。未结束的尝试只计入 `taken`。
///
/// `retried`：结果为 `failed`、原因可重试、且算上这一次该任务已计入的尝试数小于 [`MAX_ATTEMPTS`] 的尝试（即任务因此回到了队列）；
/// 其余 `failed` 计入 `failed`。手动重试（切片 4）会把尝试次数清零，那之后的历史按尝试记录重算，可能把清零前的尝试也算进去。
pub(crate) fn run_counts(view: &Query<'_>, op_id: &str) -> Result<RunCounts, SqlError> {
    let rows = view.query_all(
        "SELECT a.task_id, a.result, a.reason, a.truncated, a.warnings, a.sandbox_level, a.missing, \
                (SELECT count(*) FROM job_attempt b \
                 WHERE b.task_id = a.task_id AND b.ended_hlc IS NOT NULL \
                   AND b.result NOT IN ('interrupted', 'redirected') AND b.ordinal <= a.ordinal) \
         FROM job_attempt a WHERE a.op_id = ?1",
        &[Param::from(op_id)],
        |row| {
            Ok((
                row.get_text(0)?,
                row.get_opt_text(1)?,
                row.get_opt_text(2)?,
                row.get_i64(3)?,
                row.get_opt_text(4)?,
                row.get_opt_text(5)?,
                row.get_opt_text(6)?,
                row.get_i64(7)?,
            ))
        },
    )?;
    let mut counts = RunCounts::default();
    let mut tasks = BTreeSet::new();
    for (task_id, result, reason, truncated, warnings, level, missing, counted) in rows {
        tasks.insert(task_id);
        let Some(result) = result.as_deref().and_then(parse_enum::<AttemptResult>) else {
            continue; // 未结束
        };
        let reason = reason.as_deref().and_then(parse_enum::<Reason>);
        match result {
            AttemptResult::Done => counts.done += 1,
            AttemptResult::Unsupported => counts.unsupported += 1,
            AttemptResult::Blocked => counts.blocked += 1,
            AttemptResult::Redirected => counts.redirected += 1,
            AttemptResult::Interrupted => {}
            AttemptResult::Failed => {
                if reason.is_some_and(Reason::is_retryable)
                    && from_sql_int(counted) < u64::from(MAX_ATTEMPTS)
                {
                    counts.retried += 1;
                } else {
                    counts.failed += 1;
                }
            }
        }
        if let Some(reason) = reason {
            *counts.reasons.entry(reason).or_insert(0) += 1;
        }
        if truncated == 1 {
            counts.truncated += 1;
        }
        if let Some(parsed) = warnings
            .as_deref()
            .and_then(|text| serde_json::from_str::<DoneWarnings>(text).ok())
        {
            for (name, value) in [
                ("truncated", parsed.truncated),
                ("nul_removed", parsed.nul_removed),
                ("external_refs", parsed.external_refs),
                ("hidden_content", parsed.hidden_content),
            ] {
                *counts.warnings.entry(name).or_insert(0) += u64::from(value);
            }
        }
        if let Some(level) = level.as_deref().and_then(parse_enum::<SandboxLevel>) {
            counts.lowest_level = Some(counts.lowest_level.map_or(level, |low| low.min(level)));
        }
        if let Some(items) = missing
            .as_deref()
            .and_then(|text| serde_json::from_str::<Vec<Missing>>(text).ok())
        {
            counts.missing.extend(items);
        }
    }
    counts.taken = tasks.len() as u64;
    Ok(counts)
}

/// [`recover_op`] 的结果：启动恢复在补记的 failed 事件（`error_class = interrupted`）里写的计数（规范第 12.7、14.5 节）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RecoveredCounts {
    /// 改回 `queued` 的任务数：`running` 且 `op_id` 等于该操作的任务（尝试次数不变，`op_id` 清空）。
    pub(crate) requeued: u64,
    /// 记为 `interrupted` 的未结束尝试记录数（写结束时间）。
    pub(crate) interrupted: u64,
    /// 按操作 ID 从尝试记录汇总的各类计数（含刚记为 `interrupted` 的），键同 done 事件。
    pub(crate) counts: RunCounts,
}

/// 启动恢复（规范第 12.7 节）：长操作的启动恢复判定消费运行（`Parse` 或 `Extract`）`op_id` 已崩溃时，在**同一个写事务**里
/// （`infra::db::ops` 的 `recover_one`）调用：只改 `op_id` 等于它的 `running` 任务——**任何种类**——改回 `queued`、清空 `op_id`、
/// 尝试次数不变；它的未结束尝试记录记 `interrupted`、写结束时间；返回补记 failed 事件要用的计数。不做“凡 running 一律回退”。
///
/// 消费运行的长操作收尾（done、failure、句柄丢弃）的事务里也调用它：运行中途因数据库忙等原因中止时，进行中的任务同样回到队列。
pub(crate) fn recover_op(tx: &mut Tx<'_>, op_id: &str) -> Result<RecoveredCounts, SqlError> {
    let hlc = tx.hlc_packed();
    let requeued = tx.execute(
        "UPDATE job_task SET state = 'queued', op_id = NULL, updated_hlc = ?2 \
         WHERE state = 'running' AND op_id = ?1",
        &[Param::from(op_id), Param::from(hlc)],
    )?;
    let interrupted = tx.execute(
        "UPDATE job_attempt SET ended_hlc = max(?2, started_hlc), result = 'interrupted', \
                                reason = 'interrupted' \
         WHERE op_id = ?1 AND ended_hlc IS NULL",
        &[Param::from(op_id), Param::from(hlc)],
    )?;
    let counts = run_counts(&tx.query_view(), op_id)?;
    Ok(RecoveredCounts {
        requeued: requeued as u64,
        interrupted: interrupted as u64,
        counts,
    })
}

// ---------------------------------------------------------------------------------------------
// 命令层与解析模块的查询、重新入队（切片 4；规范 sandbox.md 第 12.8 节、ADR-0035 D51 第 6 点、D55）
// ---------------------------------------------------------------------------------------------

/// 一个主体的最新一代任务（`job_task` 的一行，只列命令层要的列）。没有任务为 `None`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LatestTask {
    pub(crate) task_id: String,
    pub(crate) subject_id: String,
    pub(crate) generation: u32,
    pub(crate) state: TaskState,
    /// 已计入的尝试次数。
    pub(crate) attempts: u32,
    /// 最近一次失败的原因（`error_class`）；成功、`unsupported`、`blocked` 为空。
    pub(crate) error_class: Option<Reason>,
}

/// 主体的最新一代任务：`generation` 最大的那一行（同一主体同一代次只有一个任务）。
pub(crate) fn latest_task(
    view: &Query<'_>,
    subject_id: &str,
) -> Result<Option<LatestTask>, SqlError> {
    latest_task_of(view, JobKind::Parse, subject_id)
}

/// 这份资料有没有任何一代解析任务在运行（较早的一代可能还在跑，只看最新一代会漏掉）。
pub(crate) fn parse_running(view: &Query<'_>, document: &str) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM job_task \
         WHERE kind = 'parse' AND subject_id = ?1 AND state = 'running')",
        &[document.into()],
    )? == 1)
}

/// 还有解析没做完的资料：排队、在跑、暂缓、等口令的。
pub(crate) fn unfinished_parses(view: &Query<'_>) -> Result<Vec<String>, SqlError> {
    parses_in(view, "'queued','running','held','blocked'")
}

/// 解析失败过或不支持的资料，可能被重新排上；较早的一代失败、后来成功的也在内。
pub(crate) fn unsuccessful_parses(view: &Query<'_>) -> Result<Vec<String>, SqlError> {
    parses_in(view, "'failed','unsupported'")
}

fn parses_in(view: &Query<'_>, states: &str) -> Result<Vec<String>, SqlError> {
    view.query_all(
        &format!(
            "SELECT DISTINCT subject_id FROM job_task WHERE kind='parse' AND state IN ({states})"
        ),
        &[],
        |row| row.get_text(0),
    )
}

#[cfg(test)]
pub(crate) fn set_state_for_tests(
    tx: &mut Tx<'_>,
    subject: &str,
    state: TaskState,
) -> Result<(), SqlError> {
    tx.execute(
        "UPDATE job_task SET state = ?2 WHERE subject_id = ?1",
        &[subject.into(), state.as_str().into()],
    )?;
    Ok(())
}

/// 里面哪些还有解析或抽取任务没做完（排队、运行、暂缓）。只看最新一代，和流水线的计数一致：
/// 已经有更新一代的旧任务不会再做。
pub(crate) fn reprocessing_among(
    view: &Query<'_>,
    documents: &[String],
) -> Result<std::collections::BTreeSet<String>, SqlError> {
    let ids = serde_json::to_string(documents).map_err(|_| SqlError::row_shape(0))?;
    Ok(view
        .query_all(
            &format!(
                "SELECT DISTINCT t.subject_id FROM json_each(?1) j CROSS JOIN job_task t \
                   ON t.kind IN ('parse', 'extract') AND t.subject_id = j.value \
                 WHERE t.state IN ('queued', 'running', 'held') AND {CURRENT_GENERATION}"
            ),
            &[ids.as_str().into()],
            |row| row.get_text(0),
        )?
        .into_iter()
        .collect())
}

/// 这些资料里，有没有解析或抽取还在排队、正在做的；暂缓的不算。
pub(crate) fn processing_any(view: &Query<'_>, documents: &[String]) -> Result<bool, SqlError> {
    let ids = serde_json::to_string(documents).map_err(|_| SqlError::row_shape(0))?;
    Ok(view.query_i64(
        &format!(
            "SELECT EXISTS(SELECT 1 FROM json_each(?1) j CROSS JOIN job_task t \
               ON t.kind IN ('parse', 'extract') AND t.subject_id = j.value \
             WHERE t.state IN ('queued', 'running') AND {CURRENT_GENERATION})"
        ),
        &[ids.as_str().into()],
    )? != 0)
}

/// 同 [`latest_task`]，按任务种类（抽取模块用它查某份文档最新一代的抽取任务，`doc show` 的抽取一节）。
pub(crate) fn latest_task_of(
    view: &Query<'_>,
    kind: JobKind,
    subject_id: &str,
) -> Result<Option<LatestTask>, SqlError> {
    view.query_opt(
        "SELECT task_id, subject_id, generation, state, attempts, error_class FROM job_task \
         WHERE kind = ?2 AND subject_id = ?1 AND priority <> -30 ORDER BY generation DESC LIMIT 1",
        &[Param::from(subject_id), Param::from(kind.as_str())],
        latest_task_from_row,
    )
}

/// 最近一代任务以失败结束的对象。一次查完，给要看很多份文档的调用方用。
pub(crate) fn failed_subjects(
    view: &Query<'_>,
    kind: JobKind,
) -> Result<std::collections::HashSet<String>, SqlError> {
    let rows = view.query_all(
        "SELECT t.subject_id FROM job_task t WHERE t.kind = ?1 AND t.state = 'failed' \
         AND NOT EXISTS (SELECT 1 FROM job_task n WHERE n.kind = t.kind \
             AND n.subject_id = t.subject_id AND n.generation > t.generation)",
        &[Param::from(kind.as_str())],
        |row| row.get_text(0),
    )?;
    Ok(rows.into_iter().collect())
}

/// 测试：把一个对象最近一代任务改成超时失败。
#[cfg(test)]
pub(crate) fn fail_latest_for_test(
    tx: &mut Tx<'_>,
    kind: JobKind,
    subject: &str,
) -> Result<(), SqlError> {
    tx.execute(
        "UPDATE job_task SET state = 'failed', error_class = 'timeout' \
         WHERE kind = ?1 AND subject_id = ?2 AND generation = \
             (SELECT MAX(generation) FROM job_task WHERE kind = ?1 AND subject_id = ?2)",
        &[Param::from(kind.as_str()), Param::from(subject)],
    )?;
    Ok(())
}

/// 注销会把所有解析任务改成 retired。只有保存了成功或等待口令的尝试，
/// 才能从这样的任务恢复已发布的解析代次。
pub(crate) fn legacy_dictionary_parse_generation(
    view: &Query<'_>,
    document: &str,
) -> Result<Option<u32>, SqlError> {
    view.query_opt(
        "SELECT t.generation FROM job_task t WHERE t.kind='parse' AND t.subject_id=?1
         AND (t.state IN ('done', 'blocked') OR (t.state='retired' AND EXISTS (
             SELECT 1 FROM job_attempt a WHERE a.task_id=t.task_id
               AND a.ended_hlc IS NOT NULL AND a.result IN ('done', 'blocked')
         ))) ORDER BY t.generation DESC LIMIT 1",
        &[document.into()],
        |row| Ok(from_sql_u32(row.get_i64(0)?)),
    )
}

/// 旧词表升级核对解析摘要。成功和等待口令的任务都可能发布过解析输入。
pub(crate) fn published_parse_generations_after(
    view: &Query<'_>,
    after: &str,
    limit: u32,
) -> Result<Vec<(String, u32)>, SqlError> {
    view.query_all(
        "SELECT subject_id, MAX(generation) FROM job_task
         WHERE kind='parse' AND state IN ('done', 'blocked') AND subject_id>?1
         GROUP BY subject_id ORDER BY subject_id LIMIT ?2",
        &[after.into(), limit.into()],
        |row| Ok((row.get_text(0)?, from_sql_u32(row.get_i64(1)?))),
    )
}

/// 多个主体各自的最新一代任务，按主体 ID 排序（`doc list` 的解析状态列用；一次至多 500 个主体）。
/// 没有任务的主体不在结果里。
pub(crate) fn latest_tasks(
    view: &Query<'_>,
    subject_ids: &[String],
) -> Result<Vec<LatestTask>, SqlError> {
    let mut out = Vec::new();
    for chunk in subject_ids.chunks(500) {
        let placeholders: Vec<String> = (0..chunk.len()).map(|i| format!("?{}", i + 1)).collect();
        let params: Vec<Param<'_>> = chunk.iter().map(Param::from).collect();
        let sql = format!(
            "SELECT t.task_id, t.subject_id, t.generation, t.state, t.attempts, t.error_class \
             FROM (SELECT subject_id, MAX(generation) AS g FROM job_task \
                   WHERE kind = 'parse' AND subject_id IN ({}) GROUP BY subject_id) m \
             CROSS JOIN job_task t ON t.kind = 'parse' AND t.subject_id = m.subject_id AND t.generation = m.g \
             ORDER BY t.subject_id",
            placeholders.join(", ")
        );
        out.extend(view.query_all(&sql, &params, latest_task_from_row)?);
    }
    Ok(out)
}

/// 一份资料某一代的解析任务。
pub(crate) fn parse_task_of(
    view: &Query<'_>,
    document: &str,
    generation: u32,
) -> Result<Option<LatestTask>, SqlError> {
    view.query_opt(
        "SELECT task_id, subject_id, generation, state, attempts, error_class FROM job_task \
         WHERE kind = 'parse' AND subject_id = ?1 AND generation = ?2",
        &[document.into(), Param::from(i64::from(generation))],
        latest_task_from_row,
    )
}

/// 按任务 ID 取解析任务（不限最新一代）；不认识的不在结果里。
pub(crate) fn parse_tasks(
    view: &Query<'_>,
    task_ids: &[String],
) -> Result<Vec<LatestTask>, SqlError> {
    let mut out = Vec::new();
    for chunk in task_ids.chunks(500) {
        let ids = serde_json::to_string(chunk).map_err(|_| SqlError::row_shape(0))?;
        out.extend(view.query_all(
            "SELECT t.task_id, t.subject_id, t.generation, t.state, t.attempts, t.error_class \
             FROM json_each(?1) j CROSS JOIN job_task t ON t.task_id = j.value \
             WHERE t.kind = 'parse'",
            &[ids.as_str().into()],
            latest_task_from_row,
        )?);
    }
    Ok(out)
}

fn latest_task_from_row(row: &crate::infra::db::Row<'_>) -> Result<LatestTask, SqlError> {
    let state = row.get_text(3)?;
    Ok(LatestTask {
        task_id: row.get_text(0)?,
        subject_id: row.get_text(1)?,
        generation: from_sql_u32(row.get_i64(2)?),
        // 不认识的状态（更新的程序写入的）按 `queued` 显示：读取方容忍未知值
        state: TaskState::from_db(&state).unwrap_or(TaskState::Queued),
        attempts: from_sql_u32(row.get_i64(4)?),
        error_class: row
            .get_opt_text(5)?
            .and_then(|text| serde_json::from_value(serde_json::Value::String(text)).ok()),
    })
}

/// 一行尝试记录（处理链，LOG-005）：只含枚举与有界整数。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AttemptRecord {
    pub(crate) task_id: String,
    /// 任务种类（`parse`、`extract`、`classify`）：`doc show` 的处理链据此写阶段。
    pub(crate) kind: JobKind,
    pub(crate) generation: u32,
    pub(crate) ordinal: u32,
    pub(crate) result: Option<AttemptResult>,
    pub(crate) reason: Option<Reason>,
    pub(crate) sandbox_level: Option<SandboxLevel>,
    pub(crate) missing: Vec<Missing>,
    pub(crate) worker_kind: Option<String>,
    pub(crate) worker_version: Option<String>,
    pub(crate) parser_id: Option<String>,
    pub(crate) parser_version: Option<String>,
    pub(crate) duration_ms: Option<u64>,
    pub(crate) started_hlc: i64,
    pub(crate) ended_hlc: Option<i64>,
}

/// 主体全部代次的尝试记录，按时间顺序（代次、任务、序号）。给 `doc show` 的处理链用：`kinds` 选出要列出的阶段
/// （解析、抽取、分类）；空列表返回空。
pub(crate) fn attempts_for_subject(
    view: &Query<'_>,
    subject_id: &str,
    kinds: &[JobKind],
) -> Result<Vec<AttemptRecord>, SqlError> {
    let Some(kinds_sql) = kinds_sql(kinds) else {
        return Ok(Vec::new());
    };
    let sql = format!(
        "SELECT a.task_id, t.kind, t.generation, a.ordinal, a.result, a.reason, a.sandbox_level, a.missing, \
             a.worker_kind, a.worker_version, a.parser_id, a.parser_version, a.duration_ms, \
             a.started_hlc, a.ended_hlc \
         FROM job_attempt a JOIN job_task t ON t.task_id = a.task_id \
         WHERE {kinds_sql} AND t.subject_id = ?1 \
         ORDER BY t.generation, a.started_hlc, a.ordinal"
    );
    view.query_all(&sql, &[Param::from(subject_id)], |row| {
        fn opt_enum<T: serde::de::DeserializeOwned>(text: Option<String>) -> Option<T> {
            text.and_then(|text| serde_json::from_value(serde_json::Value::String(text)).ok())
        }
        let kind = row.get_text(1)?;
        Ok(AttemptRecord {
            task_id: row.get_text(0)?,
            // 调用方的 `kinds` 只含本程序认识的种类；读不出来按拼写错误处理（库被改过）。
            kind: JobKind::from_db(&kind).ok_or_else(|| SqlError::row_shape(1))?,
            generation: from_sql_u32(row.get_i64(2)?),
            ordinal: from_sql_u32(row.get_i64(3)?),
            result: opt_enum(row.get_opt_text(4)?),
            reason: opt_enum(row.get_opt_text(5)?),
            sandbox_level: opt_enum(row.get_opt_text(6)?),
            missing: row
                .get_opt_text(7)?
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or_default(),
            worker_kind: row.get_opt_text(8)?,
            worker_version: row.get_opt_text(9)?,
            parser_id: row.get_opt_text(10)?,
            parser_version: row.get_opt_text(11)?,
            duration_ms: row.get_opt_i64(12)?.map(from_sql_int),
            started_hlc: row.get_i64(13)?,
            ended_hlc: row.get_opt_i64(14)?,
        })
    })
}

/// 各代次的解析任务数，用于验证迁移前后保留的任务。
#[cfg(test)]
pub(crate) fn state_counts(view: &Query<'_>) -> Result<Vec<(TaskState, u64)>, SqlError> {
    state_counts_of(view, &[JobKind::Parse])
}

/// 按种类统计各代次的任务（`extract status`，ADR-0039 D99 第 1 点）。
pub(crate) fn state_counts_of(
    view: &Query<'_>,
    kinds: &[JobKind],
) -> Result<Vec<(TaskState, u64)>, SqlError> {
    let Some(kinds_sql) = kinds_sql(kinds) else {
        return Ok(Vec::new());
    };
    let rows: Vec<(String, i64)> = view.query_all(
        &format!("SELECT state, count(*) FROM job_task WHERE {kinds_sql} GROUP BY state"),
        &[],
        |row| Ok((row.get_text(0)?, row.get_i64(1)?)),
    )?;
    let mut out = Vec::new();
    for state in [
        TaskState::Queued,
        TaskState::Running,
        TaskState::Done,
        TaskState::Failed,
        TaskState::Unsupported,
        TaskState::Blocked,
        TaskState::Held,
    ] {
        let count = rows
            .iter()
            .filter(|(text, _)| text == state.as_str())
            .map(|(_, count)| from_sql_int(*count))
            .sum::<u64>();
        if count > 0 {
            out.push((state, count));
        }
    }
    Ok(out)
}

/// 各任务种类的失败原因计数（`extract status`）。只有 `error_class` 非空的失败行计入。
pub(crate) fn failure_counts_of(
    view: &Query<'_>,
    kinds: &[JobKind],
) -> Result<Vec<(Reason, u64)>, SqlError> {
    let Some(kinds_sql) = kinds_sql(kinds) else {
        return Ok(Vec::new());
    };
    let rows: Vec<(Option<String>, i64)> = view.query_all(
        &format!(
            "SELECT error_class, count(*) FROM job_task WHERE {kinds_sql} AND state = 'failed' \
             GROUP BY error_class"
        ),
        &[],
        |row| Ok((row.get_opt_text(0)?, row.get_i64(1)?)),
    )?;
    let mut counts: BTreeMap<Reason, u64> = BTreeMap::new();
    for (text, count) in rows {
        if let Some(reason) =
            text.and_then(|text| serde_json::from_value(serde_json::Value::String(text)).ok())
        {
            counts.insert(reason, from_sql_int(count));
        }
    }
    Ok(counts.into_iter().collect())
}

/// 一次成功尝试的耗时样本（[`recent_successful_attempts`]）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AttemptSample {
    /// 任务的主体（文档 ID）。
    pub(crate) subject_id: String,
    /// 按解密块计的取数字节（`bytes_read`）。
    pub(crate) bytes_read: u64,
    /// 尝试本身的墙钟耗时（`duration_ms`，发出 `task` 帧到 `done`）；测不到为空。
    pub(crate) duration_ms: Option<u64>,
    /// 任务占用并发槽位的时间（`slot_ms`，从认领到结果提交完成，`job` 第 3 步起）；之前的行与没测到的为空。
    pub(crate) slot_ms: Option<u64>,
}

/// 成功尝试的样本（耗时估算的拟合用，ADR-0036 D62 第 3 点）：`worker_kind` 是核心启动时登记的种类标识；`duration_ms` 与
/// `slot_ms` 至少有一个的才算，按结束时间从新到旧，至多 `limit` 个。只读 `job_` 表（文档大小在 `ing_document`，由调用方按
/// 文档 ID 去取）。只取解析任务（`kind = 'parse'`）：抽取与分类的尝试不是解析耗时的样本。重新解析过的文档会出现多条（各代次各一条），拟合时由调用方决定是否去重。
pub(crate) fn recent_successful_attempts(
    view: &Query<'_>,
    worker_kind: &str,
    limit: u32,
) -> Result<Vec<AttemptSample>, SqlError> {
    view.query_all(
        "SELECT t.subject_id, a.bytes_read, a.duration_ms, a.slot_ms FROM job_attempt a          JOIN job_task t ON t.task_id = a.task_id          WHERE t.kind = 'parse' AND a.result = 'done' AND a.worker_kind = ?1            AND (a.duration_ms IS NOT NULL OR a.slot_ms IS NOT NULL)          ORDER BY a.ended_hlc DESC, a.attempt_id DESC LIMIT ?2",
        &[Param::from(worker_kind), Param::from(i64::from(limit))],
        |row| {
            Ok(AttemptSample {
                subject_id: row.get_text(0)?,
                bytes_read: from_sql_int(row.get_i64(1)?),
                duration_ms: row.get_opt_i64(2)?.map(from_sql_int),
                slot_ms: row.get_opt_i64(3)?.map(from_sql_int),
            })
        },
    )
}

/// 记下一次已结束的尝试占用并发槽位的时间（`slot_ms`，毫秒；ADR-0036 D62 第 3 点的估算样本）。消费循环在提交这次结果的
/// **同一个写事务**的最后调用（IR 落库与子文件发布之后），时间从本次运行认领这个任务时算起。只改这一列；尝试已不在
/// （运行级原因删去了未结束的记录）时什么也不改。返回改到的行数。
pub(crate) fn record_slot(
    tx: &mut Tx<'_>,
    attempt_id: &str,
    slot_ms: u64,
) -> Result<usize, SqlError> {
    tx.execute(
        "UPDATE job_attempt SET slot_ms = ?2 WHERE attempt_id = ?1 AND ended_hlc IS NOT NULL",
        &[Param::from(attempt_id), Param::from(sql_int(slot_ms))],
    )
}

/// 把一棵树里还排着的任务改成 `held`（`queued → held`；ADR-0036 D62 第 3 点）。`root_task_id` 是树根任务的 ID
/// （[`Claimed::root_task_id`]）。正在运行的任务不动（它们照常结束）；已经终态的不动。返回改到的文档 ID。
pub(crate) fn hold_tree(tx: &mut Tx<'_>, root_task_id: &str) -> Result<Vec<String>, SqlError> {
    let hlc = tx.hlc_packed();
    tx.query_all(
        "UPDATE job_task SET state = 'held', updated_hlc = ?2 \
         WHERE kind = 'parse' AND root_task_id = ?1 AND state = 'queued' RETURNING subject_id",
        &[Param::from(root_task_id), Param::from(hlc)],
        |row| row.get_text(0),
    )
}

/// 把 `held` 的任务放回 `queued`（`parse run --resume-held [<文档>]`）：`root_task_id` 为 `Some` 时只放回那一棵树，
/// 为 `None` 时放回本项目的全部。代次与尝试次数不变。返回放回的文档 ID。
///
/// 只放回“最新一代仍是 `held`”的任务：暂缓期间被 `doc reparse` 重新解析过的文档，旧的那一代 `held` 行留着但不再放回
/// （它的最新一代已是别的任务，由那条任务负责）。
pub(crate) fn resume_held(
    tx: &mut Tx<'_>,
    root_task_id: Option<&str>,
) -> Result<Vec<String>, SqlError> {
    let hlc = tx.hlc_packed();
    tx.query_all(
        "UPDATE job_task SET state = 'queued', updated_hlc = ?2 \
         WHERE kind = 'parse' AND state = 'held' AND (?1 IS NULL OR root_task_id = ?1) \
           AND NOT EXISTS (SELECT 1 FROM job_task newer WHERE newer.kind = 'parse' \
                AND newer.subject_id = job_task.subject_id AND newer.generation > job_task.generation)
         RETURNING subject_id",
        &[Param::from(root_task_id), Param::from(hlc)],
        |row| row.get_text(0),
    )
}

/// 文档所在树的根任务 ID（`--resume-held <文档>`：树根的容器或树里任一成员的文档都行）：取该文档最新一代任务的
/// `root_task_id`；根任务的 `root_task_id` 是它自己。文档没有任何任务时为 `None`。
pub(crate) fn root_task_of(
    view: &Query<'_>,
    document_id: &str,
) -> Result<Option<String>, SqlError> {
    view.query_opt(
        "SELECT root_task_id FROM job_task WHERE kind = 'parse' AND subject_id = ?1 \
         ORDER BY generation DESC, created_hlc DESC, task_id DESC LIMIT 1",
        &[Param::from(document_id)],
        |row| row.get_text(0),
    )
}

/// `held` 的任务数（`parse status` 的“已暂缓”、`doc show` 的提示）：`root_task_id` 为 `Some` 时只数那一棵树。
pub(crate) fn held_count(view: &Query<'_>, root_task_id: Option<&str>) -> Result<u64, SqlError> {
    view.query_i64(
        "SELECT count(*) FROM job_task WHERE kind = 'parse' AND state = 'held' \
         AND (?1 IS NULL OR root_task_id = ?1)",
        &[Param::from(root_task_id)],
    )
    .map(from_sql_int)
}

/// 还排着的任务数（`queued` 与 `held`；耗时估算先用它做便宜的判定，ADR-0036 D62 第 3 点）：`root_task_id` 为 `Some` 时
/// 只数那一棵树，为 `None` 时数本项目的全部。
pub(crate) fn pending_count(view: &Query<'_>, root_task_id: Option<&str>) -> Result<u64, SqlError> {
    let count = match root_task_id {
        Some(root) => view.query_i64(
            "SELECT count(*) FROM job_task INDEXED BY job_task_root WHERE root_task_id = ?1 \
             AND kind = 'parse' AND state IN ('queued', 'held')",
            &[root.into()],
        ),
        None => view.query_i64(
            "SELECT count(*) FROM job_task WHERE kind = 'parse' AND state IN ('queued', 'held')",
            &[],
        ),
    }?;
    Ok(from_sql_int(count))
}

/// 还排着的任务（`queued` 与 `held`，同 [`pending_count`]）的总数与主体 ID：按入队顺序至多 `limit` 个，超过的总数由第一项给出
/// （调用方按已给部分的平均值外推）。耗时估算用。
pub(crate) fn pending_subjects(
    view: &Query<'_>,
    root_task_id: Option<&str>,
    limit: u32,
) -> Result<(u64, Vec<String>), SqlError> {
    let total = pending_count(view, root_task_id)?;
    if total == 0 {
        return Ok((0, Vec::new()));
    }
    let read = |row: &crate::infra::db::Row<'_>| row.get_text(0);
    let subjects = match root_task_id {
        Some(root) => view.query_all(
            "SELECT subject_id FROM job_task INDEXED BY job_task_root WHERE root_task_id = ?1 \
             AND kind = 'parse' AND state IN ('queued', 'held') ORDER BY created_hlc, task_id LIMIT ?2",
            &[root.into(), limit.into()],
            read,
        ),
        None => view.query_all(
            "SELECT subject_id FROM job_task WHERE kind = 'parse' AND state IN ('queued', 'held') \
             ORDER BY created_hlc, task_id LIMIT ?1",
            &[limit.into()],
            read,
        ),
    }?;
    Ok((total, subjects))
}

/// 在等口令的任务数（`blocked`）：`document_id` 为 `Some` 时只数那个文档的最新一代。`parse status` 与 `doc show` 的提示用。
pub(crate) fn blocked_count(view: &Query<'_>, document_id: Option<&str>) -> Result<u64, SqlError> {
    let sql = "SELECT count(*) FROM job_task t \
         WHERE t.kind = 'parse' AND t.state = 'blocked' AND (?1 IS NULL OR t.subject_id = ?1)";
    view.query_i64(sql, &[Param::from(document_id)])
        .map(from_sql_int)
}

/// 以新代次重新入队的候选：`blocked` 的任务里最新一代仍是 `blocked` 的主体（文档 ID，代次），按文档 ID 排序，至多 `limit` 个。
/// `document_id` 为 `Some` 时只看那个文档。`password add` 之后与 `requeue_blocked` 用。
pub(crate) fn blocked_subjects(
    view: &Query<'_>,
    document_id: Option<&str>,
    limit: u64,
) -> Result<Vec<(String, u32)>, SqlError> {
    view.query_all(
        "SELECT t.subject_id, t.generation FROM job_task t \
         JOIN (SELECT subject_id, MAX(generation) AS g FROM job_task WHERE kind = 'parse' GROUP BY subject_id) m \
             ON m.subject_id = t.subject_id AND m.g = t.generation \
         WHERE t.kind = 'parse' AND t.state = 'blocked' AND (?1 IS NULL OR t.subject_id = ?1) \
         ORDER BY t.subject_id LIMIT ?2",
        &[Param::from(document_id), Param::from(sql_int(limit))],
        |row| Ok((row.get_text(0)?, from_sql_u32(row.get_i64(1)?))),
    )
}

/// `queued` 的任务数（解析进度事件的总数；规范第 14.5 节的 `taken` 是本次运行认领的去重数）。
pub(crate) fn queued_count(view: &Query<'_>) -> Result<u64, SqlError> {
    queued_count_of(view, &[JobKind::Parse])
}

/// 同 [`queued_count`]，按任务种类（抽取运行的进度与 `remaining`：队列里还排着的抽取任务数）。
pub(crate) fn queued_count_of(view: &Query<'_>, kinds: &[JobKind]) -> Result<u64, SqlError> {
    let Some(kinds_sql) = kinds_sql(kinds) else {
        return Ok(0);
    };
    view.query_i64(
        &format!("SELECT coalesce(sum(queued), 0) FROM job_queue_count WHERE {kinds_sql}"),
        &[],
    )
    .map(from_sql_int)
}

/// `op_id` 名下仍是 `running` 的任务数（消费运行收尾前算“还没放回队列的任务”：抽取的 `remaining` 用）。
pub(crate) fn running_count_of(view: &Query<'_>, op_id: &str) -> Result<u64, SqlError> {
    view.query_i64(
        "SELECT count(*) FROM job_task WHERE state = 'running' AND op_id = ?1",
        &[Param::from(op_id)],
    )
    .map(from_sql_int)
}

/// 撤销全部解析及抽取、分类代次的任务和未结束尝试，防止旧任务再次发布或被批量重试。
pub(crate) fn retire_document(tx: &mut Tx<'_>, document: &str) -> Result<(), SqlError> {
    let hlc = tx.hlc_packed();
    let params = [document.into(), hlc.into()];
    tx.execute(
        "UPDATE job_attempt SET ended_hlc=?2,result='interrupted',reason='interrupted' \
         WHERE ended_hlc IS NULL AND task_id IN (SELECT task_id FROM job_task \
         WHERE subject_id=?1 AND kind IN ('parse','extract','classify'))",
        &params,
    )?;
    tx.execute(
        "UPDATE job_task SET state='retired',op_id=NULL,error_class='stale_document',updated_hlc=?2 \
         WHERE subject_id=?1 AND kind IN ('parse','extract','classify') AND state<>'retired'", &params,
    )?;
    Ok(())
}

/// 缓存结果允许随最近一次有效尝试迟到，已被取代或撤销的尝试不能补写。
pub(crate) fn accepts_ocr_cache(
    view: &Query<'_>,
    document: &str,
    attempt: &str,
) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM job_attempt a JOIN job_task t ON t.task_id=a.task_id \
         WHERE a.attempt_id=?2 AND t.subject_id=?1 AND t.kind='parse' \
         AND t.state IN ('running','done','blocked','failed') \
         AND (a.result IS NULL OR a.result IN ('done','blocked','failed')) \
         AND NOT EXISTS(SELECT 1 FROM job_task n WHERE n.kind=t.kind AND n.subject_id=t.subject_id AND n.generation>t.generation) \
         AND NOT EXISTS(SELECT 1 FROM job_attempt n WHERE n.task_id=t.task_id AND n.ordinal>a.ordinal))",
        &[document.into(), attempt.into()],
    )? == 1)
}

/// 重新入队（规范第 12.8 节）：为 `(subject_id, generation)` 入队一个 `queued` 的任务（[`enqueue_once`]，已有则什么也不做）。
/// 调用方先判断“最新一代仍是 `queued` 或 `running` 时不新建一代”。返回是否新建了任务。
pub(crate) fn requeue(
    tx: &mut Tx<'_>,
    subject_id: &str,
    generation: u32,
) -> Result<bool, SqlError> {
    enqueue_once(tx, JobKind::Parse, subject_id, generation)
}

/// 把解析模块在同一写事务里选定的失败任务放回队列，重置尝试次数。
pub(crate) fn retry_failed_parse_task(tx: &mut Tx<'_>, task_id: &str) -> Result<bool, SqlError> {
    let hlc = tx.hlc_packed();
    Ok(tx.execute(
        "UPDATE job_task SET state = 'queued', attempts = 0, op_id = NULL, updated_hlc = ?2 \
         WHERE task_id = ?1 AND kind = 'parse' AND state = 'failed'",
        &[task_id.into(), hlc.into()],
    )? == 1)
}

/// 按种类把失败的任务放回队列（`extract run --retry-failed`，ADR-0039 D93 第 7 点）。
pub(crate) fn requeue_failed_of(tx: &mut Tx<'_>, kind: JobKind) -> Result<u64, SqlError> {
    let hlc = tx.hlc_packed();
    let changed = tx.execute(
        "UPDATE job_task SET state = 'queued', attempts = 0, op_id = NULL, updated_hlc = ?2 \
         WHERE kind = ?1 AND state = 'failed'",
        &[Param::from(kind.as_str()), Param::from(hlc)],
    )?;
    Ok(changed as u64)
}

/// 权威关联：指定代次必须精确对应指定的成功解析任务。
pub(crate) fn parse_done(
    view: &Query<'_>,
    document: &str,
    generation: u32,
    task: &str,
) -> Result<Option<TaskState>, SqlError> {
    view.query_opt(
        "SELECT state FROM job_task WHERE kind = 'parse' AND subject_id = ?1 AND generation = ?2 AND task_id = ?3",
        &[document.into(), generation.into(), task.into()],
        |row| TaskState::from_db(&row.get_text(0)?).ok_or_else(|| SqlError::row_shape(0)),
    )
}

/// 对正在运行且尚未结束的尝试作精确栅栏核对。
pub(crate) fn owns_attempt(view: &Query<'_>, claimed: &Claimed) -> Result<bool, SqlError> {
    Ok(view.query_opt(
        "SELECT 1 FROM job_task t JOIN job_attempt a ON a.task_id = t.task_id AND a.op_id = t.op_id \
         WHERE t.task_id = ?1 AND t.op_id = ?2 AND t.state = 'running' AND a.attempt_id = ?3 AND a.ended_hlc IS NULL",
        &[(&claimed.task_id).into(), (&claimed.op_id).into(), (&claimed.attempt_id).into()],
        |row| row.get_i64(0),
    )?.is_some())
}

pub(crate) fn index_queued(view: &Query<'_>, document: &str) -> Result<Option<String>, SqlError> {
    view.query_opt("SELECT task_id FROM job_task WHERE kind = 'index' AND subject_id = ?1 AND state = 'queued' ORDER BY generation DESC LIMIT 1", &[document.into()], |r| r.get_text(0))
}

/// 已登记目标的失败事实。时间使用最近一次失败写入的 HLC。
pub(crate) struct FailureRow {
    pub document: String,
    pub id: String,
    pub reason: String,
    pub stamp: i64,
    pub attempts: u32,
    pub channel: Option<String>,
}

// -30 保留重抽跳过的历史。它从未替换上一份抽取证明。
const CURRENT_GENERATION: &str = "t.priority <> -30 AND NOT EXISTS (SELECT 1 FROM job_task newer
    WHERE newer.kind=t.kind AND newer.subject_id=t.subject_id AND newer.generation>t.generation AND newer.priority <> -30)";

/// 流水线按当前代次计数，退役代次不计入。
pub(crate) fn pipeline_counts(
    view: &Query<'_>,
    kinds: &[JobKind],
) -> Result<Vec<(String, Option<String>, u64)>, SqlError> {
    pipeline_counts_for(view, kinds, None)
}

/// 当前代次有抽取或分类任务不是做完的资料：在排队、在做、失败、在等，或已退役。
pub(crate) fn pipeline_unsettled_extractions(view: &Query<'_>) -> Result<Vec<String>, SqlError> {
    extractions_in(
        view,
        &[JobKind::Extract, JobKind::Classify],
        "'queued','running','failed','blocked','held','retired'",
    )
}

/// 当前代次的抽取在排队、在做的资料。分类不算：它不会让资料按新规则重抽，沙箱用不了时还会一直排着。
pub(crate) fn pipeline_moving_extractions(view: &Query<'_>) -> Result<Vec<String>, SqlError> {
    extractions_in(view, &[JobKind::Extract], "'queued','running'")
}

/// 还在排队、正在解析或抽取的资料。分类不算：它不影响风险，沙箱用不了时还会一直排着。
pub(crate) fn unfinished_documents(view: &Query<'_>) -> Result<Vec<String>, SqlError> {
    extractions_in(
        view,
        &[JobKind::Parse, JobKind::Extract],
        "'queued','running'",
    )
}

/// `states` 是写死的状态名单。
fn extractions_in(
    view: &Query<'_>,
    kinds: &[JobKind],
    states: &'static str,
) -> Result<Vec<String>, SqlError> {
    if !crate::infra::db::has_migration(view, "job", 1)? {
        return Ok(Vec::new());
    }
    let Some(kinds) = kinds_sql(kinds) else {
        return Ok(Vec::new());
    };
    // 没做完的通常很少，按状态取。不指定时会改走资料索引，把做完的也逐行看一遍。
    view.query_all(
        &format!(
            "SELECT DISTINCT subject_id FROM job_task t INDEXED BY job_task_queue
             WHERE state IN ({states})
               AND {kinds} AND {CURRENT_GENERATION}"
        ),
        &[],
        |row| row.get_text(0),
    )
}

/// 最近一次解析没有读成、也不在做的资料：失败、等口令、暂缓、还不支持。每行是资料、状态、代次。
pub(crate) fn unread_parses(view: &Query<'_>) -> Result<Vec<(String, TaskState, u32)>, SqlError> {
    if !crate::infra::db::has_migration(view, "job", 1)? {
        return Ok(Vec::new());
    }
    view.query_all(
        &format!(
            "SELECT subject_id,state,generation FROM job_task t INDEXED BY job_task_queue
             WHERE state IN ('failed','blocked','held','unsupported')
               AND kind='parse' AND {CURRENT_GENERATION}"
        ),
        &[],
        |row| {
            Ok((
                row.get_text(0)?,
                TaskState::from_db(&row.get_text(1)?).ok_or_else(|| SqlError::row_shape(1))?,
                u32::try_from(row.get_i64(2)?).map_err(|_| SqlError::row_shape(2))?,
            ))
        },
    )
}

/// 已完成并且没有其它抽取或分类任务优先处理的资料数。
pub(crate) fn pipeline_completed_extractions(
    view: &Query<'_>,
    documents: &[String],
) -> Result<u64, SqlError> {
    let subjects = serde_json::to_string(documents).map_err(|_| SqlError::row_shape(0))?;
    Ok(pipeline_counts_for(
        view,
        &[JobKind::Extract, JobKind::Classify],
        Some(&subjects),
    )?
    .into_iter()
    .filter(|(state, _, _)| matches!(state.as_str(), "done" | "unsupported"))
    .map(|(_, _, count)| count)
    .sum())
}

fn pipeline_counts_for(
    view: &Query<'_>,
    kinds: &[JobKind],
    subjects: Option<&str>,
) -> Result<Vec<(String, Option<String>, u64)>, SqlError> {
    if !crate::infra::db::has_migration(view, "job", 1)? {
        return Ok(Vec::new());
    }
    let Some(kinds) = kinds_sql(kinds) else {
        return Ok(Vec::new());
    };
    let (scope, params) = if let Some(subjects) = subjects {
        (
            "AND subject_id IN (SELECT value FROM json_each(?1))",
            vec![subjects.into()],
        )
    } else {
        ("", Vec::new())
    };
    let rows = format!(
        "SELECT subject_id, kind, state, error_class FROM job_task t
                         WHERE {kinds} AND state<>'retired' AND {CURRENT_GENERATION} {scope}"
    );
    // 分类与抽取共享资料单位，先取每份资料中最需要关注的状态。
    let rows = if kinds.contains("'classify'") {
        format!(
            "SELECT state, error_class FROM (SELECT state, error_class,
                   row_number() OVER (PARTITION BY subject_id ORDER BY
                     CASE state WHEN 'running' THEN 0 WHEN 'queued' THEN 1
                       WHEN 'failed' THEN 2 WHEN 'blocked' THEN 3 WHEN 'held' THEN 4 ELSE 5 END,
                     kind DESC) AS rank FROM ({rows})) WHERE rank=1"
        )
    } else {
        rows
    };
    view.query_all(
        &format!(
            "SELECT state, CASE WHEN state='failed' THEN error_class END, count(*)
                  FROM ({rows}) GROUP BY 1, 2"
        ),
        &params,
        |r| {
            Ok((
                r.get_text(0)?,
                r.get_opt_text(1)?,
                from_sql_int(r.get_i64(2)?),
            ))
        },
    )
}

pub(crate) fn pipeline_failures(
    view: &Query<'_>,
    kinds: &[JobKind],
) -> Result<Vec<FailureRow>, SqlError> {
    if !crate::infra::db::has_migration(view, "job", 1)? {
        return Ok(Vec::new());
    }
    let Some(kinds) = kinds_sql(kinds) else {
        return Ok(Vec::new());
    };
    view.query_all(
        &format!(
            "SELECT subject_id, task_id, coalesce(error_class, 'internal'), updated_hlc, attempts
                  FROM job_task t WHERE {kinds} AND state='failed' AND {CURRENT_GENERATION}"
        ),
        &[],
        |r| {
            Ok(FailureRow {
                document: r.get_text(0)?,
                id: r.get_text(1)?,
                reason: r.get_text(2)?,
                stamp: r.get_i64(3)?,
                attempts: u32::try_from(r.get_i64(4)?).map_err(|_| SqlError::row_shape(4))?,
                channel: None,
            })
        },
    )
}

pub(crate) fn retry_pipeline_task(tx: &mut Tx<'_>, task: &str) -> Result<bool, SqlError> {
    Ok(tx.execute(
        &format!(
            "UPDATE job_task AS t SET state='queued', attempts=0, op_id=NULL, updated_hlc=?2
                  WHERE task_id=?1 AND state='failed' AND {CURRENT_GENERATION}"
        ),
        &[task.into(), tx.hlc_packed().into()],
    )? == 1)
}

pub(crate) fn attempt_stamp(view: &Query<'_>, task: &str) -> Result<Option<(i64, u32)>, SqlError> {
    view.query_opt(
        "SELECT updated_hlc, attempts FROM job_task WHERE task_id=?1",
        &[task.into()],
        |r| {
            Ok((
                r.get_i64(0)?,
                u32::try_from(r.get_i64(1)?).map_err(|_| SqlError::row_shape(1))?,
            ))
        },
    )
}

pub(crate) fn running_tasks(view: &Query<'_>, kind: JobKind) -> Result<Vec<String>, SqlError> {
    view.query_all(
        "SELECT task_id FROM job_task WHERE state='running' AND kind=?1",
        &[kind.as_str().into()],
        |r| r.get_text(0),
    )
}

// 本版读法更新的解析与对应抽取排在普通任务之后。只需重抽的资料等这两路结束。
const CHANGED_READING: i64 = -10;
const AFTER_CHANGED_READING: i64 = -20;

pub(crate) fn tag_changed_parse(
    tx: &mut Tx<'_>,
    document: &str,
    generation: u32,
) -> Result<(), SqlError> {
    tx.execute("UPDATE job_task SET priority=?3 WHERE kind='parse' AND subject_id=?1 AND generation=?2 AND state='queued'",
        &[document.into(), generation.into(), CHANGED_READING.into()])?;
    Ok(())
}

pub(crate) fn changed_parse_generation(
    view: &Query<'_>,
    subject: &str,
    generation: u32,
) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM job_task WHERE kind='parse' AND subject_id=?1 AND generation=?2 AND priority=?3)",
        &[subject.into(), generation.into(), CHANGED_READING.into()],
    )? != 0)
}

pub(crate) fn changed_parse_publications(view: &Query<'_>) -> Result<Vec<(String, u32)>, SqlError> {
    view.query_all(
        "SELECT subject_id,generation FROM job_task WHERE kind='parse' AND state='done' AND priority=?1",
        &[CHANGED_READING.into()],
        |row| Ok((row.get_text(0)?, from_sql_u32(row.get_i64(1)?))),
    )
}

pub(crate) fn has_changed_publication(view: &Query<'_>) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM job_task WHERE kind='parse' AND state='done' AND priority=?1)",
        &[CHANGED_READING.into()],
    )? != 0)
}

pub(crate) fn is_changed_parse(view: &Query<'_>, task: &str) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM job_task WHERE task_id=?1 AND priority=?2)",
        &[task.into(), CHANGED_READING.into()],
    )? != 0)
}

pub(crate) fn cancel_changed_task(tx: &mut Tx<'_>, claimed: &Claimed) -> Result<(), SqlError> {
    let finished = finish_with_budget(
        tx,
        claimed,
        &AttemptOutcome::bare(AttemptResult::Interrupted, None),
        TreeBudget::ABSOLUTE,
    )?;
    if !matches!(
        finished,
        Finished::Committed {
            state: TaskState::Queued,
            ..
        }
    ) {
        return Ok(());
    }
    tx.execute(
        "UPDATE job_task SET state='retired', priority=CASE WHEN kind='extract' THEN -30 ELSE priority END
         WHERE task_id=?1 AND state='queued'",
        &[claimed.task_id.as_str().into()],
    )?;
    Ok(())
}

pub(crate) fn enqueue_changed_extract(
    tx: &mut Tx<'_>,
    document: &str,
    after: bool,
) -> Result<bool, SqlError> {
    // 已登记的重抽沿用原任务。新解析成功可以提前取回原先暂缓的重抽。
    let existing = tx.query_opt(
        "SELECT task_id,state='queued' FROM job_task WHERE kind='extract' AND subject_id=?1
         AND (state='queued' OR (state='held' AND priority=?2)) ORDER BY generation DESC LIMIT 1",
        &[document.into(), AFTER_CHANGED_READING.into()],
        |row| Ok((row.get_text(0)?, row.get_i64(1)? != 0)),
    )?;
    let task = if let Some((task, queued)) = existing {
        if after && queued {
            // 普通待办已有自己的来源，批量入口不改变它的优先级和执行权限。
            return Ok(false);
        }
        task
    } else {
        let Some(generation) = enqueue_next(tx, JobKind::Extract, document)? else {
            return Ok(false);
        };
        latest_task_of(&tx.query_view(), JobKind::Extract, document)?
            .filter(|task| task.generation == generation)
            .ok_or_else(|| SqlError::row_shape(0))?
            .task_id
    };
    let (state, priority) = if after {
        ("held", AFTER_CHANGED_READING)
    } else {
        ("queued", CHANGED_READING)
    };
    tx.execute(
        "UPDATE job_task SET state=?2,priority=?3 WHERE task_id=?1",
        &[task.as_str().into(), state.into(), priority.into()],
    )?;
    Ok(true)
}

pub(crate) fn is_after_changed_extract(view: &Query<'_>, task: &str) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM job_task WHERE task_id=?1 AND priority=?2)",
        &[task.into(), AFTER_CHANGED_READING.into()],
    )? != 0)
}

/// 用户明确要求重抽，放行这份只需重抽的资料。等待新解析结果的同一份仍不能提前抽取。
pub(crate) fn release_explicit_extract(tx: &mut Tx<'_>, document: &str) -> Result<(), SqlError> {
    tx.execute(
        "UPDATE job_task SET state='queued',priority=0 WHERE kind='extract' AND subject_id=?1 AND state IN ('held','queued') AND priority=?2
         AND NOT EXISTS(SELECT 1 FROM job_task p WHERE p.kind='parse' AND p.subject_id=?1
           AND p.priority=?3 AND p.state IN ('queued','running'))",
        &[document.into(), AFTER_CHANGED_READING.into(), CHANGED_READING.into()],
    )?;
    Ok(())
}

pub(crate) fn changed_extract_waiting(view: &Query<'_>) -> Result<bool, SqlError> {
    Ok(view.query_i64("SELECT EXISTS(SELECT 1 FROM job_task WHERE kind='extract' AND state='held' AND priority=?1)
      AND NOT EXISTS(SELECT 1 FROM job_task WHERE kind IN ('parse','extract') AND state IN ('queued','running') AND priority=?2)",
        &[AFTER_CHANGED_READING.into(), CHANGED_READING.into()])? != 0)
}

pub(crate) fn release_changed_extract(tx: &mut Tx<'_>) -> Result<(), SqlError> {
    if changed_extract_waiting(&tx.query_view())? {
        tx.execute("UPDATE job_task SET state='queued' WHERE kind='extract' AND state='held' AND priority=?1", &[AFTER_CHANGED_READING.into()])?;
    }
    Ok(())
}

pub(crate) fn changed_work_pending(view: &Query<'_>) -> Result<bool, SqlError> {
    Ok(view.query_i64("SELECT EXISTS(SELECT 1 FROM job_task WHERE kind IN ('parse','extract')
        AND (priority IN (?1,?2) AND state IN ('queued','running') OR kind='extract' AND priority=?2 AND state='held'))",
        &[CHANGED_READING.into(), AFTER_CHANGED_READING.into()])? != 0)
}

pub(crate) fn changed_extract_queued(view: &Query<'_>) -> Result<bool, SqlError> {
    Ok(view.query_i64("SELECT EXISTS(SELECT 1 FROM job_task WHERE kind='extract' AND state='queued' AND priority IN (?1,?2))",
        &[CHANGED_READING.into(), AFTER_CHANGED_READING.into()])? != 0)
}

pub(crate) fn changed_finished(
    view: &Query<'_>,
    since: i64,
) -> Result<(u64, Vec<String>), SqlError> {
    let parsed = view.query_i64(
        "SELECT count(*) FROM job_task WHERE kind='parse' AND priority=?1 AND state='done' AND updated_hlc>?2",
        &[CHANGED_READING.into(), since.into()],
    )?;
    let documents = view.query_all(
        "SELECT DISTINCT subject_id FROM job_task WHERE kind='extract' AND updated_hlc>?3
         AND (priority IN (?1,?2) AND state='done' OR priority=-30 AND state='retired')",
        &[
            CHANGED_READING.into(),
            AFTER_CHANGED_READING.into(),
            since.into(),
        ],
        |row| row.get_text(0),
    )?;
    Ok((from_sql_int(parsed), documents))
}

pub(crate) fn held_changed_extract_count(view: &Query<'_>) -> Result<u64, SqlError> {
    view.query_i64(
        "SELECT count(*) FROM job_task WHERE kind='extract' AND state='held' AND priority=?1",
        &[AFTER_CHANGED_READING.into()],
    )
    .map(from_sql_int)
}

/// 普通旧任务与批量任务并存时，两者都检查已有的抽取提交。
pub(crate) fn shares_changed_extract(view: &Query<'_>, task: &Claimed) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM job_task WHERE kind='extract' AND subject_id=?1
         AND generation>=?2 AND priority IN (?3,?4) AND state IN ('queued','running','done'))",
        &[
            task.subject_id.as_str().into(),
            task.generation.into(),
            CHANGED_READING.into(),
            AFTER_CHANGED_READING.into(),
        ],
    )? != 0)
}

pub(crate) fn changed_parse_queued(view: &Query<'_>) -> Result<bool, SqlError> {
    Ok(view.query_i64("SELECT EXISTS(SELECT 1 FROM job_task WHERE kind='parse' AND state='queued' AND priority=?1)",
        &[CHANGED_READING.into()])? != 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_004_detail_keys_are_fixed_names_for_every_reason_missing_item_and_level() {
        // 每个键都是合规的 detail 键名（小写字母、数字、下划线），且互不重复。
        let mut keys = BTreeSet::new();
        for item in ALL_MISSING {
            assert!(keys.insert(missing_key(item)));
            let text = text_of(&item).expect("缺失项代号");
            assert_eq!(missing_key(item), format!("missing_{text}"));
        }
        for reason in [
            Reason::Crashed,
            Reason::Internal,
            Reason::Locked,
            Reason::InsufficientSpace,
            Reason::Timeout,
            Reason::MemoryLimit,
            Reason::OutputLimit,
            Reason::ProtocolViolation,
            Reason::SchemaInvalid,
            Reason::ArchiveLimit,
            Reason::SandboxViolation,
            Reason::ParseError,
            Reason::Integrity,
            Reason::SandboxUnavailable,
            Reason::LocationUnprotected,
            Reason::WorkerUnavailable,
            Reason::Interrupted,
        ] {
            let text = text_of(&reason).expect("原因");
            assert_eq!(reason_class(reason), text);
            assert_eq!(reason_key(reason), format!("reason_{text}"));
            assert!(keys.insert(reason_key(reason)));
        }
        let all = RunCounts {
            lowest_level: Some(SandboxLevel::L1),
            missing: ALL_MISSING.into_iter().collect(),
            reasons: [(Reason::Crashed, 1)].into_iter().collect(),
            ..RunCounts::default()
        };
        let value = all
            .detail()
            .into_value()
            .expect("detail 合规")
            .expect("非空");
        assert_eq!(value["sandbox_level"], "l1");
        assert_eq!(value["below_l2"], true);
        assert_eq!(value["missing_landlock_scope"], true);
        assert_eq!(value["reason_crashed"], 1);
        assert!(value.get("reason_timeout").is_none(), "为 0 的原因不写");
        assert_eq!(value["warn_truncated"], 0);
    }

    #[test]
    fn sbx_005_results_and_reasons_are_normalized_before_they_are_written() {
        let bare = |result, reason| normalize(&AttemptOutcome::bare(result, reason));
        assert_eq!(
            bare(AttemptResult::Done, Some(Reason::Crashed)),
            (AttemptResult::Done, None)
        );
        assert_eq!(
            bare(AttemptResult::Failed, None),
            (AttemptResult::Failed, Some(Reason::Internal))
        );
        assert_eq!(
            bare(AttemptResult::Failed, Some(Reason::Interrupted)),
            (AttemptResult::Interrupted, Some(Reason::Interrupted))
        );
        assert_eq!(
            bare(AttemptResult::Interrupted, None),
            (AttemptResult::Interrupted, Some(Reason::Interrupted))
        );
        // 整棵树的子文件字节上限：根长度 × 1000，且不低于 1 GiB（ADR-0036 D62 第 2 点）。
        assert_eq!(
            TreeBudget::for_root_len(1024).max_child_bytes,
            MAX_TREE_CHILD_BYTES
        );
        assert_eq!(
            TreeBudget::for_root_len(2 * 1024 * 1024).max_child_bytes,
            2 * 1024 * 1024 * TREE_CHILD_BYTES_FACTOR
        );
        // 根长度大到乘 1000 会溢出时饱和（不会回绕成小数）。
        assert_eq!(TreeBudget::for_root_len(u64::MAX).max_child_bytes, u64::MAX);
        for state in [
            TaskState::Queued,
            TaskState::Running,
            TaskState::Done,
            TaskState::Failed,
            TaskState::Unsupported,
            TaskState::Blocked,
            TaskState::Held,
        ] {
            assert_eq!(TaskState::from_db(state.as_str()), Some(state));
        }
        assert_eq!(TaskState::Held.as_str(), "held");
        assert!(!matches!(
            TaskState::Held,
            TaskState::Blocked | TaskState::Failed
        ));
    }
}
