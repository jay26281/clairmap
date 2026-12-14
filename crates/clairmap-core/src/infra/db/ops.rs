//! 长操作（ADR-0028 第 3 条）：导入批次、解析任务等跨越许多事务的操作。
//!
//! `begin_op` 提交一条 `phase=begin` 事件，后续文档级事务经 [`OpHandle::write`] 提交、不逐个记事件，
//! `finish` 记 `phase=done` 与计数，`abort` 记 `failure`。每个写事务仍然属于一个已记账的操作。
//!
//! 崩溃遗留的操作由启动恢复收尾：`begin` 与 `sys_open_op` 的登记在同一事务里，`done` / `failure` 与删除登记在同一事务里，
//! 所以打开库时仍留在 `sys_open_op` 的就是没有收尾的操作，补记 `failure`。
//! 为了不把另一个进程里仍在运行的长操作误判为崩溃，操作持有期间在库文件旁边持有一个独占锁文件
//! （`<库文件名>.op-<操作 ID>.lock`，只含锁，没有内容）：进程崩溃时操作系统释放锁，启动恢复能拿到锁才算崩溃。
//!
//! # 一个操作只记一次账（DB-04）
//!
//! 收尾与恢复都在**同一个写事务里**先 `DELETE` 登记行、确认恰好删到一行，才追加事件：
//!
//! - 收尾：登记行已不在，说明本操作已被别的进程当作崩溃恢复过（并记了 `failure`），本次不再记 `done`，返回 [`DbError::OpNotOpen`]；
//! - 恢复：先读行、再检查锁、最后写事务——读到的行可能已被收尾，所以写事务里重新确认；两个进程同时恢复同一个操作，
//!   后到者在写事务里发现行已被删，什么也不记。
//!
//! 恢复期间持有锁文件上的独占锁，所以也不会与另一个恢复者交错。
//!
//! # 消费运行（`parse`、`extract`）的任务
//!
//! 消费运行的长操作认领的任务（`job_task.op_id` 等于操作 ID 的 `running` 任务）在操作结束时必须回到队列或进入终态。所以凡是删掉一个
//! `parse` 或 `extract` 操作登记行的写事务——收尾（done、failure、句柄丢弃）与启动恢复——都在**同一个事务里**调用 [`jobs::recover_op`]：
//! 它名下仍在 `running` 的任何种类的任务改回 `queued`、未结束的尝试记 `interrupted`（规范 sandbox.md 第 12.7 节；ADR-0039 D93 第 8 点）。
//! 启动恢复补记的 failed 事件另带按操作 ID 从尝试记录汇总的计数（第 14.5 节）。存活的消费运行（锁仍被持有）不会被判为崩溃，它的任务不动。
//!
//! # 互斥的长操作
//!
//! [`OpSpec::exclusive`] 的长操作（导入批次的续导）同一动作、同一 `target` 同时只能有一个存活。检查与登记在**同一个写事务**里：
//! `begin_op` 先取得自己的锁文件，再在登记事务里读出同动作同 `target` 的已有登记，对其锁文件逐个试锁，任何一个仍被持有就返回
//! [`DbError::OpConflict`]。两个进程同时开始时，写事务把它们串行化，后到者一定看得到先到者的登记，而先到者的锁在登记之前已经取得，
//! 所以不会两个都成功。“存活”以锁为准、不以登记为准：崩溃遗留的登记锁已释放，不会挡住重跑。
//!
//! [`Db::live_op_targets`] 与 [`project_has_live_ops`] 用同样的试锁判断存活，后者只看库文件旁的锁文件、不打开加密库
//! （项目删除与归档在不打开项目库的情况下判断“有没有导入正在跑”）。

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use clairmap_contracts::audit::{AuditAction, Outcome};

use super::Db;
use super::audit_api::OpSpec;
use super::detail::{AuditDetail, enum_text, parse_enum};
use super::engine::{Core, EventPlan};
use super::error::{DbError, DbWarning, DbWarningKind, OpError, SqlError, WriteError};
use super::sql::Param;
use super::tx::Tx;
use crate::infra::ids::uuid_v7;
use crate::infra::jobs;
use crate::modules::{llm::config::kind_label, qa};

/// 孤儿锁文件（没有登记行、也没有人持有）至少放了这么久才清理：新建的锁文件在 `begin_op` 提交登记之前
/// 有一小段时间既没有登记也还没被锁住，不能当孤儿删掉。
const ORPHAN_LOCK_MIN_AGE: Duration = Duration::from_secs(60);

/// 锁文件路径：`<库文件>.op-<操作 ID>.lock`。
fn lock_path(db_path: &Path, op_id: &str) -> PathBuf {
    let mut name = db_path.as_os_str().to_owned();
    name.push(format!(".op-{op_id}.lock"));
    PathBuf::from(name)
}

/// 长操作持有的锁文件。
struct OpLock {
    file: fs::File,
    path: PathBuf,
}

impl OpLock {
    fn acquire(db_path: &Path, op_id: &str) -> Result<Self, DbError> {
        let path = lock_path(db_path, op_id);
        let file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(&path)
            .map_err(|source| DbError::Io {
                path: path.clone(),
                source,
            })?;
        file.try_lock().map_err(|err| match err {
            fs::TryLockError::Error(source) => DbError::Io {
                path: path.clone(),
                source,
            },
            fs::TryLockError::WouldBlock => DbError::Io {
                path: path.clone(),
                source: io::Error::new(io::ErrorKind::WouldBlock, "操作锁已被占用"),
            },
        })?;
        Ok(Self { file, path })
    }

    /// 释放锁并删除锁文件。
    fn release(self) {
        drop(self.file);
        let _ = fs::remove_file(&self.path);
    }

    /// 只释放锁、保留文件：测试里模拟进程崩溃。
    #[cfg(test)]
    fn leak_file_without_cleanup(self) {
        drop(self.file);
    }
}

/// 启动恢复对一个操作的锁文件的判定。
enum Claim {
    /// 另一个进程仍持有锁：操作还在运行。
    Held,
    /// 没有人持有。`Some` 是本进程刚拿到的锁（恢复期间一直持有）；`None` 是锁文件已经不存在。
    Free(Option<fs::File>),
}

/// 试着取该操作的锁。读不了锁文件（权限、共享冲突）返回 `DbError::Io`，调用方按“无法判断”处理。
fn claim_lock(db_path: &Path, op_id: &str) -> Result<Claim, DbError> {
    claim_lock_at(lock_path(db_path, op_id))
}

/// 同 [`claim_lock`]，直接给锁文件路径。
fn claim_lock_at(path: PathBuf) -> Result<Claim, DbError> {
    let file = match fs::OpenOptions::new().write(true).open(&path) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Claim::Free(None)),
        Err(source) => return Err(DbError::Io { path, source }),
    };
    match file.try_lock() {
        Ok(()) => Ok(Claim::Free(Some(file))),
        Err(fs::TryLockError::WouldBlock) => Ok(Claim::Held),
        Err(fs::TryLockError::Error(source)) => Err(DbError::Io { path, source }),
    }
}

/// 已记过 `begin` 事件的长操作。
///
/// 用 [`OpHandle::finish`] 或 [`OpHandle::abort`] 收尾；没有收尾就离开作用域（含 panic）时按 `abort("dropped")` 尽力记账，
/// 记不上也没关系，下次打开库时启动恢复会补记。
pub(crate) struct OpHandle<'db> {
    db: &'db Db,
    spec: OpSpec,
    op_id: String,
    lock: Option<OpLock>,
    closed: bool,
}

/// 长操作收尾事务（[`OpHandle::close`]）里的失败：调用方在记事件之前要做的那件事的错误，或数据库与审计的错误。
enum CloseStep<E> {
    Before(E),
    Db(DbError),
}

impl<E: OpError> OpError for CloseStep<E> {
    fn error_class(&self) -> &'static str {
        match self {
            Self::Before(error) => error.error_class(),
            Self::Db(error) => error.error_class(),
        }
    }
}

impl OpHandle<'_> {
    /// 操作 ID（UUIDv7），也出现在 begin / done / failure 事件的 `detail.op_id` 里。消费运行用它认领任务（`job_task.op_id`）。
    pub(crate) fn id(&self) -> &str {
        &self.op_id
    }

    /// 长操作期间的一个写事务：原子，取各自的 HLC，不逐个记事件。失败只回滚这一个事务，由调用方决定继续、`finish` 还是 `abort`。
    pub(crate) fn write<R, E: OpError>(
        &self,
        f: impl FnOnce(&mut Tx<'_>) -> Result<R, E>,
    ) -> Result<R, WriteError<E>> {
        self.db.core.run_tx(None, false, f)
    }

    /// 成功收尾：记 `phase=done` 与 `detail` 里的计数。
    // 生产代码用 `finish_by_ref`（收尾遇到数据库忙要能重试）；这里留给不需要重试的调用方，目前只有测试使用
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn finish(mut self, detail: AuditDetail) -> Result<(), DbError> {
        self.finish_by_ref(detail)
    }

    /// 同 [`OpHandle::finish`]，但不消费句柄：收尾事务遇到数据库忙（[`DbError::Busy`]，等写锁或提交超时）时，操作还没有收尾、
    /// 句柄仍然有效，调用方可以稍后重试（导入的忙重试助手用它）。收尾成功之后不要再调用（登记行已删，再调会得到 [`DbError::OpNotOpen`]）。
    pub(crate) fn finish_by_ref(&mut self, detail: AuditDetail) -> Result<(), DbError> {
        let done = detail.merge(
            AuditDetail::new()
                .label("phase", "done")
                .id("op_id", &self.op_id),
        );
        self.close(Outcome::Success, done, |_tx| {
            Ok::<(), std::convert::Infallible>(())
        })
        .map_err(DbError::from)
    }

    /// 同 [`finish_by_ref`]，但记 `done` 的那个写事务里先做 `before`（消费运行在这里收尾 `expand` 批次：批次记 `done` 与长操作记
    /// `done` 是同一件事的两半，要么都成，要么都不成）。`before` 失败时事务回滚、操作没有收尾、句柄仍然有效，错误原样带回
    /// （[`WriteError::Op`]），调用方可以改用不带 `before` 的收尾；数据库忙同样可以重试。
    pub(crate) fn finish_by_ref_with<E: OpError>(
        &mut self,
        detail: AuditDetail,
        before: impl FnOnce(&mut Tx<'_>) -> Result<(), E>,
    ) -> Result<(), WriteError<E>> {
        let done = detail.merge(
            AuditDetail::new()
                .label("phase", "done")
                .id("op_id", &self.op_id),
        );
        self.close(Outcome::Success, done, before)
    }

    /// 失败收尾：记 `failure`，`error_class` 是写死的短标识。
    pub(crate) fn abort(self, error_class: &'static str) -> Result<(), DbError> {
        self.abort_with(error_class, AuditDetail::new())
    }

    /// 同 [`OpHandle::abort`]，`detail` 另带 `extra`（只能是常量键、枚举与有界整数；不得含 `phase`、`op_id`、`error_class`，
    /// 键重复时审计写入失败、操作留给启动恢复补记）。消费运行的失败事件用它带上最低等级、预计或实际等级与缺失项（sandbox.md 第 14.5 节）。
    pub(crate) fn abort_with(
        mut self,
        error_class: &'static str,
        extra: AuditDetail,
    ) -> Result<(), DbError> {
        self.abort_with_before(error_class, extra, |_tx| {
            Ok::<(), std::convert::Infallible>(())
        })
        .map_err(DbError::from)
    }

    /// 同 [`abort_with`]，但记 `failure` 的那个写事务里先做 `before`（同 [`finish_by_ref_with`]）。消费运行以任何方式中止时也在
    /// 这里收尾 `expand` 批次，批次不会留在 `running`。不消费句柄：`before` 失败或数据库忙时操作没有收尾、句柄仍然有效，
    /// 调用方可以改用不带 `before` 的收尾；收尾成功之后句柄只剩下释放（丢弃时不再记账）。
    pub(crate) fn abort_with_before<E: OpError>(
        &mut self,
        error_class: &'static str,
        extra: AuditDetail,
        before: impl FnOnce(&mut Tx<'_>) -> Result<(), E>,
    ) -> Result<(), WriteError<E>> {
        let failed = failed_detail(&self.op_id, error_class).merge(extra);
        self.close(Outcome::Failure, failed, before)
    }

    /// 收尾：同一个写事务里删登记、（消费运行）恢复它名下的任务、做 `before`、追加事件。登记行已不在时不记事件，
    /// 返回 [`DbError::OpNotOpen`]。
    fn close<E: OpError>(
        &mut self,
        outcome: Outcome,
        detail: AuditDetail,
        before: impl FnOnce(&mut Tx<'_>) -> Result<(), E>,
    ) -> Result<(), WriteError<E>> {
        let core = &self.db.core;
        let spec = &self.spec;
        let op_id = &self.op_id;
        // 登记与事件在同一个事务里：先删登记并确认恰好删到一行，才追加事件。
        let recorded = core
            .run_tx(None, false, |tx| -> Result<bool, CloseStep<E>> {
                let removed = tx
                    .execute(
                        "DELETE FROM sys_open_op WHERE op_id = ?1",
                        &[Param::from(op_id)],
                    )
                    .map_err(|error| CloseStep::Db(error.into()))?;
                if removed != 1 {
                    return Ok(false);
                }
                if is_job_op(spec.action) {
                    // 本操作名下仍在 running 的任务回到队列（见模块文档“消费运行的任务”）。
                    jobs::recover_op(tx, op_id).map_err(|error| CloseStep::Db(error.into()))?;
                }
                before(tx).map_err(CloseStep::Before)?;
                let detail = if spec.action == AuditAction::QaTurn && outcome == Outcome::Failure {
                    recover_qa_turn(core, tx, spec, op_id, detail).map_err(CloseStep::Db)?
                } else {
                    detail
                };
                core.append_event(tx, spec, outcome, Some(detail))
                    .map_err(|error| CloseStep::Db(DbError::Audit(error)))?;
                Ok(true)
            })
            .map_err(|error| match error {
                // 收尾事务没有事件计划：闭包失败只有 `Op`；`Db`（开始事务、提交）与 `Audit` 原样带回。
                WriteError::Op(CloseStep::Before(error)) => WriteError::Op(error),
                WriteError::Op(CloseStep::Db(error)) => WriteError::Db(error),
                WriteError::Db(error) => WriteError::Db(error),
                WriteError::Audit(error) => WriteError::Audit(error),
                WriteError::OpAndAudit { op, audit } => match op {
                    CloseStep::Before(error) => WriteError::OpAndAudit { op: error, audit },
                    // 数据库的错误带不出去（类型是 `E`）：保留审计的错误，两者都是“没有收尾”。
                    CloseStep::Db(_) => WriteError::Audit(audit),
                },
            })?;
        self.closed = true;
        if let Some(lock) = self.lock.take() {
            lock.release();
        }
        if recorded {
            Ok(())
        } else {
            Err(WriteError::Db(DbError::OpNotOpen))
        }
    }

    /// 测试：模拟进程在长操作中途崩溃。不记任何事件，锁被释放（操作系统在进程退出时会做同样的事），登记与锁文件留在原处。
    #[cfg(test)]
    pub(crate) fn simulate_crash(mut self) {
        self.closed = true;
        if let Some(lock) = self.lock.take() {
            lock.leak_file_without_cleanup();
        }
    }
}

impl Drop for OpHandle<'_> {
    fn drop(&mut self) {
        if !self.closed {
            let failed = failed_detail(&self.op_id, "dropped");
            let _ = self.close(Outcome::Failure, failed, |_tx| {
                Ok::<(), std::convert::Infallible>(())
            });
        }
    }
}

/// 是不是消费运行（`parse` 或 `extract`，ADR-0039 D93 第 3 点）：删它的登记行时要在同一事务里恢复它名下的任务。
fn is_job_op(action: AuditAction) -> bool {
    matches!(
        action,
        AuditAction::Parse | AuditAction::Extract | AuditAction::SearchIndex
    )
}

/// 封口活跃问答及未结束的模型调用，和操作登记的删除、补记审计共用事务。
fn recover_qa_turn(
    core: &Core,
    tx: &mut Tx<'_>,
    spec: &OpSpec,
    op_id: &str,
    detail: AuditDetail,
) -> Result<AuditDetail, DbError> {
    let Some(turn) = qa::interrupt_turn(tx, op_id)? else {
        return Ok(detail);
    };
    let call = OpSpec::new(AuditAction::LlmCall, spec.via).target(&turn.turn_id);
    for exchange in turn.calls {
        core.append_event(
            tx,
            &call,
            Outcome::Failure,
            Some(
                AuditDetail::new()
                    .id("exchange_id", &exchange.exchange_id)
                    .id("config_id", &exchange.config_id)
                    .label("kind", kind_label(exchange.destination))
                    .label("status", "interrupted"),
            ),
        )?;
    }
    Ok(detail
        .id("turn_id", &turn.turn_id)
        .label("status", "interrupted"))
}

fn failed_detail(op_id: &str, error_class: &'static str) -> AuditDetail {
    AuditDetail::new()
        .label("phase", "failed")
        .id("op_id", op_id)
        .label("error_class", error_class)
}

impl Db {
    /// 开始一个长操作：先提交一条 `phase=begin` 事件（含 `spec.detail`），返回操作句柄。
    ///
    /// `spec` 声明了 [`OpSpec::exclusive`] 时，同一动作、同一 `target` 已有存活的长操作则返回 [`DbError::OpConflict`]
    /// （没有登记、没有开始；失败事件的 `error_class` 为 `op_conflict`）。
    pub(crate) fn begin_op(&self, spec: OpSpec) -> Result<OpHandle<'_>, DbError> {
        let op_id = uuid_v7()?;
        let action = enum_text(&spec.action).ok_or(DbError::InvalidOptions("动作无法序列化"))?;
        let via = enum_text(&spec.via).ok_or(DbError::InvalidOptions("入口无法序列化"))?;
        if spec.exclusive && spec.target.is_none() {
            return Err(DbError::InvalidOptions("互斥的长操作必须指定 target"));
        }
        let lock = OpLock::acquire(&self.core.path, &op_id)?;

        let begin_detail = spec.detail.clone().unwrap_or_default().merge(
            AuditDetail::new()
                .label("phase", "begin")
                .id("op_id", &op_id),
        );
        let plan = EventPlan {
            spec: &spec,
            outcome: Outcome::Success,
            detail: Some(begin_detail),
            failure_base: AuditDetail::new()
                .label("phase", "failed")
                .id("op_id", &op_id),
        };
        let registered = self
            .core
            .run_tx(Some(&plan), false, |tx| -> Result<usize, BeginError> {
                if spec.exclusive
                    && let Some(target) = spec.target.as_deref()
                {
                    self.ensure_no_live_twin(tx, &action, target)?;
                }
                let started = tx.hlc_packed();
                Ok(tx.execute(
                    "INSERT INTO sys_open_op (op_id, action, via, target, client_id, started_hlc) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    &[
                        Param::from(&op_id),
                        Param::from(&action),
                        Param::from(&via),
                        Param::from(spec.target.as_ref()),
                        Param::from(self.core.client_id.as_str()),
                        Param::from(started),
                    ],
                )?)
            });
        match registered {
            Ok(_) => Ok(OpHandle {
                db: self,
                spec,
                op_id,
                lock: Some(lock),
                closed: false,
            }),
            Err(err) => {
                lock.release();
                Err(match err {
                    WriteError::Op(op) | WriteError::OpAndAudit { op, .. } => op.into_db_error(),
                    WriteError::Audit(err) => DbError::Audit(err),
                    WriteError::Db(err) => err,
                })
            }
        }
    }

    /// 互斥检查（在登记事务里调用）：同动作、同 `target` 的已有登记里，只要有一个的锁仍被持有就是冲突。
    /// 试锁成功的（崩溃遗留）立即释放，不影响后续的恢复；读不了锁文件无法判断，原样报错，不当作没有冲突。
    fn ensure_no_live_twin(
        &self,
        tx: &mut Tx<'_>,
        action: &str,
        target: &str,
    ) -> Result<(), BeginError> {
        let others = tx.query_all(
            "SELECT op_id FROM sys_open_op WHERE action = ?1 AND target = ?2 \
             ORDER BY started_hlc, op_id",
            &[Param::from(action), Param::from(target)],
            |row| row.get_text(0),
        )?;
        for other in others {
            match claim_lock(&self.core.path, &other) {
                Ok(Claim::Held) => return Err(BeginError::Conflict),
                Ok(Claim::Free(_probe)) => {}
                Err(err) => return Err(BeginError::Lock(err)),
            }
        }
        Ok(())
    }

    /// 动作为 `action` 的长操作里仍然存活的那些的 `target`：登记存在、且操作锁仍被持有（持有者还在运行）。
    ///
    /// 崩溃遗留的登记（锁已释放）、已收尾的操作都不算。导入批次用它把“`running` 且无存活的长操作”显示为 `interrupted`。
    /// 没有 `target` 的操作不出现在结果里；读不了某个锁文件时无法判断，返回那个 `DbError::Io`，不猜。
    pub(crate) fn live_op_targets(&self, action: AuditAction) -> Result<BTreeSet<String>, DbError> {
        let mut live = BTreeSet::new();
        for (op_id, target) in self.registered_targets(action)? {
            if let Claim::Held = claim_lock(&self.core.path, &op_id)? {
                live.insert(target);
            }
        }
        Ok(live)
    }

    /// 同 [`Db::live_op_targets`]，但读不了某个操作锁文件（权限、共享冲突）时不让整个调用失败：那个操作无法判断是否存活，
    /// 它的 `target` 记进 [`LiveTargets::unknown`]（其余照常判断）。只读展示（批次列表、批次报告）用它，把那个批次显示为“未知”；
    /// 要据此做决定（续导、归档、删除）的调用方仍用严格的 [`Db::live_op_targets`]，不猜。读数据库本身失败照常返回错误。
    pub(crate) fn live_op_targets_lenient(
        &self,
        action: AuditAction,
    ) -> Result<LiveTargets, DbError> {
        let mut targets = LiveTargets::default();
        for (op_id, target) in self.registered_targets(action)? {
            match claim_lock(&self.core.path, &op_id) {
                Ok(Claim::Held) => {
                    targets.live.insert(target);
                }
                Ok(Claim::Free(_)) => {}
                Err(DbError::Io { .. }) => {
                    targets.unknown.insert(target);
                }
                Err(other) => return Err(other),
            }
        }
        // 同一个 target 有一个确定存活的登记，就不算未知。
        targets
            .unknown
            .retain(|target| !targets.live.contains(target));
        Ok(targets)
    }

    /// 动作为 `action`、仍登记着、带 `target` 的长操作：`(操作 ID, target)`，按开始顺序（读连接的一个快照）。
    fn registered_targets(&self, action: AuditAction) -> Result<Vec<(String, String)>, DbError> {
        let action = enum_text(&action).ok_or(DbError::InvalidOptions("动作无法序列化"))?;
        self.read(|view| {
            view.query_all(
                "SELECT op_id, target FROM sys_open_op WHERE action = ?1 AND target IS NOT NULL \
                 ORDER BY started_hlc, op_id",
                &[Param::from(&action)],
                |row| Ok((row.get_text(0)?, row.get_text(1)?)),
            )
        })
    }

    /// 启动恢复：给没有收尾、且持有者已不在的长操作补记 `failure`，并清理孤儿锁文件。
    ///
    /// 锁文件读不了、孤儿锁删不掉这类问题只记为警告（见 [`Db::warnings`]），不让打开失败；审计写入失败仍然是错误。
    pub(super) fn recover_open_ops(&self, search_only: bool) -> Result<Recovery, DbError> {
        let mut report = Recovery::default();
        for op in self.open_ops()? {
            if search_only && parse_enum(&op.action) != Some(AuditAction::SearchIndex) {
                continue;
            }
            match self.recover_one(&op)? {
                Recovered::Recorded => report.recovered += 1,
                Recovered::Skipped => {}
                Recovered::Unreadable(path) => report.warnings.push(DbWarning {
                    kind: DbWarningKind::OpLockUnreadable,
                    path,
                }),
            }
        }
        if !search_only {
            self.remove_orphan_locks(&mut report.warnings)?;
        }
        Ok(report)
    }

    /// 仍登记着的长操作，按开始顺序（读连接的一个快照）。
    pub(super) fn open_ops(&self) -> Result<Vec<OpenOp>, DbError> {
        self.read(|view| {
            view.query_all(
                "SELECT op_id, action, via, target FROM sys_open_op ORDER BY started_hlc, op_id",
                &[],
                |row| {
                    Ok(OpenOp {
                        op_id: row.get_text(0)?,
                        action: row.get_text(1)?,
                        via: row.get_text(2)?,
                        target: row.get_opt_text(3)?,
                    })
                },
            )
        })
    }

    /// 恢复一个操作：持有者已不在才补记。快照里的行可能已被收尾或被别的进程恢复，所以在写事务里重新确认。
    pub(super) fn recover_one(&self, op: &OpenOp) -> Result<Recovered, DbError> {
        let (Some(action), Some(via)) = (parse_enum(&op.action), parse_enum(&op.via)) else {
            return Ok(Recovered::Skipped); // 更新的程序写入的动作，本程序不认识，留给它自己恢复
        };
        let lock = match claim_lock(&self.core.path, &op.op_id) {
            Ok(Claim::Held) => return Ok(Recovered::Skipped), // 另一个进程里仍在运行
            Ok(Claim::Free(lock)) => lock,
            Err(DbError::Io { path, .. }) => return Ok(Recovered::Unreadable(path)),
            Err(other) => return Err(other),
        };
        let spec = OpSpec {
            action,
            via,
            target: op.target.clone(),
            detail: None,
            exclusive: false,
        };
        let detail = failed_detail(&op.op_id, "interrupted");
        let core = &self.core;
        let recorded = core
            .run_tx(None, false, |tx| -> Result<bool, DbError> {
                let removed = tx.execute(
                    "DELETE FROM sys_open_op WHERE op_id = ?1",
                    &[Param::from(&op.op_id)],
                )?;
                if removed != 1 {
                    return Ok(false); // 已被收尾，或已被另一个进程恢复
                }
                let detail = if is_job_op(spec.action) {
                    // 崩溃的消费运行：它名下的任务回到队列，失败事件带按操作 ID 汇总的计数（sandbox.md 第 12.7、14.5 节）。
                    let recovered = jobs::recover_op(tx, &op.op_id)?;
                    detail.merge(recovered.counts.detail())
                } else if spec.action == AuditAction::QaTurn {
                    recover_qa_turn(core, tx, &spec, &op.op_id, detail)?
                } else {
                    detail
                };
                core.append_event(tx, &spec, Outcome::Failure, Some(detail))?;
                Ok(true)
            })
            .map_err(DbError::from)?;
        drop(lock);
        let _ = fs::remove_file(lock_path(&self.core.path, &op.op_id));
        Ok(if recorded {
            Recovered::Recorded
        } else {
            Recovered::Skipped
        })
    }

    /// 清理孤儿锁文件：没有登记行、没有人持有、且已放了一阵的 `<库文件名>.op-*.lock`。
    ///
    /// `begin_op` 先锁文件后登记、`close` 先提交后删锁，两个窗口里进程崩溃都会留下这样的文件。
    fn remove_orphan_locks(&self, warnings: &mut Vec<DbWarning>) -> Result<(), DbError> {
        let registered: HashSet<String> = self.open_ops()?.into_iter().map(|op| op.op_id).collect();
        let (Some(dir), Some(file_name)) = (self.core.path.parent(), self.core.path.file_name())
        else {
            return Ok(());
        };
        let dir = if dir.as_os_str().is_empty() {
            Path::new(".")
        } else {
            dir
        };
        let Ok(entries) = fs::read_dir(dir) else {
            return Ok(()); // 读不了目录不影响使用
        };
        let prefix = format!("{}.op-", file_name.to_string_lossy());
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(op_id) = name
                .strip_prefix(&prefix)
                .and_then(|rest| rest.strip_suffix(".lock"))
            else {
                continue;
            };
            let path = entry.path();
            let old_enough = fs::symlink_metadata(&path).is_ok_and(|meta| {
                meta.file_type().is_file()
                    && meta
                        .modified()
                        .ok()
                        .and_then(|modified| SystemTime::now().duration_since(modified).ok())
                        .is_some_and(|age| age >= ORPHAN_LOCK_MIN_AGE)
            });
            // 固定名称的保留锁一直复用同一个文件，避免两个推进者各自锁住不同的文件。
            if matches!(op_id, IndexReservation::NAME | GraphReservation::NAME)
                || registered.contains(op_id)
                || !old_enough
            {
                continue;
            }
            match claim_lock(&self.core.path, op_id) {
                Ok(Claim::Free(Some(lock))) => {
                    drop(lock);
                    if fs::remove_file(&path).is_err() {
                        warnings.push(DbWarning {
                            kind: DbWarningKind::OrphanLockNotRemoved,
                            path,
                        });
                    }
                }
                Ok(Claim::Free(None) | Claim::Held) => {}
                Err(_) => warnings.push(DbWarning {
                    kind: DbWarningKind::OrphanLockNotRemoved,
                    path,
                }),
            }
        }
        Ok(())
    }
}

/// 启动恢复登记在 `sys_open_op` 里的一个未收尾操作。
pub(super) struct OpenOp {
    pub(super) op_id: String,
    action: String,
    via: String,
    target: Option<String>,
}

/// 恢复一个操作的结果。
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Recovered {
    /// 补记了 `failure`（`interrupted`）并删除了登记。
    Recorded,
    /// 什么也没做：操作还在运行、已经收尾、已被别人恢复，或本程序不认识它的动作。
    Skipped,
    /// 锁文件读不了，无法判断；留给下次打开。
    Unreadable(PathBuf),
}

/// [`Db::live_op_targets_lenient`] 的结果。
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct LiveTargets {
    /// 登记存在且操作锁仍被持有的 `target`：确定存活。
    pub(crate) live: BTreeSet<String>,
    /// 登记存在、但读不了操作锁文件因而无法判断是否存活的 `target`（已在 `live` 里的不重复列出）。
    pub(crate) unknown: BTreeSet<String>,
}

/// 启动恢复的结果。
#[derive(Debug, Default)]
pub(super) struct Recovery {
    /// 补记 `failure` 的操作个数。
    pub(super) recovered: usize,
    /// 不影响打开的问题。
    pub(super) warnings: Vec<DbWarning>,
}

/// `begin_op` 登记事务里的失败。
enum BeginError {
    /// SQL 失败。
    Sql(SqlError),
    /// 互斥的长操作已有存活的同伴。
    Conflict,
    /// 读不了某个同伴的锁文件，无法判断它是否存活。
    Lock(DbError),
}

impl From<SqlError> for BeginError {
    fn from(err: SqlError) -> Self {
        Self::Sql(err)
    }
}

impl BeginError {
    fn into_db_error(self) -> DbError {
        match self {
            Self::Sql(err) => DbError::Sql(err),
            Self::Conflict => DbError::OpConflict,
            Self::Lock(err) => err,
        }
    }
}

impl OpError for BeginError {
    fn error_class(&self) -> &'static str {
        match self {
            Self::Sql(err) => err.error_class(),
            Self::Conflict => "op_conflict",
            Self::Lock(_) => "op_lock_unreadable",
        }
    }
}

/// 库文件旁边是否有任何仍被持有的长操作锁（`<库文件名>.op-*.lock`），**不打开加密库**。
///
/// 项目删除与归档用它判断“有没有导入正在跑”：只枚举目录、对每个锁文件试锁，不需要密钥，也不触发启动恢复。
/// 锁文件的存在不算，要看锁是否仍被持有（崩溃遗留的锁文件无人持有）；`begin_op` 取得锁到登记提交之间也算存活（保守）。
/// 目录不存在返回 `false`；读不了目录或某个锁文件时无法判断，返回 `DbError::Io`，调用方应按“拒绝继续”处理。
pub(crate) fn project_has_live_ops(db_path: &Path) -> Result<bool, DbError> {
    let (Some(dir), Some(file_name)) = (db_path.parent(), db_path.file_name()) else {
        return Ok(false);
    };
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(source) => {
            return Err(DbError::Io {
                path: dir.to_path_buf(),
                source,
            });
        }
    };
    let prefix = format!("{}.op-", file_name.to_string_lossy());
    for entry in entries {
        let entry = entry.map_err(|source| DbError::Io {
            path: dir.to_path_buf(),
            source,
        })?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let is_lock = name
            .strip_prefix(&prefix)
            .and_then(|rest| rest.strip_suffix(".lock"))
            .is_some_and(|op_id| !op_id.is_empty());
        if !is_lock {
            continue;
        }
        if let Claim::Held = claim_lock_at(entry.path())? {
            return Ok(true);
        }
    }
    Ok(false)
}

impl super::ReadOnlyDb {
    /// 轮询状态只认仍然持锁的长操作；崩溃后未恢复的登记不代表正在运行。
    pub(crate) fn live_actions(&self) -> Result<Vec<AuditAction>, DbError> {
        let rows = self.read(|view| {
            view.query_all("SELECT op_id, action FROM sys_open_op", &[], |row| {
                Ok((row.get_text(0)?, row.get_text(1)?))
            })
        })?;
        let mut actions = Vec::new();
        for (id, action) in rows {
            if let Some(action) = super::parse_enum(&action)
                && matches!(claim_lock(self.path(), &id), Ok(Claim::Held))
            {
                actions.push(action);
            }
        }
        Ok(actions)
    }
}

/// 图谱投影按事务记审计。事务之间的存活由这把项目专用锁表示。
pub(crate) struct GraphReservation {
    _lock: OpLock,
}

impl GraphReservation {
    const NAME: &str = "graph-projection-reservation";

    pub(crate) fn acquire(path: &Path) -> Result<Self, DbError> {
        match OpLock::acquire(path, Self::NAME) {
            Ok(lock) => Ok(Self { _lock: lock }),
            Err(DbError::Io { source, .. }) if source.kind() == io::ErrorKind::WouldBlock => {
                Err(DbError::OpConflict)
            }
            Err(error) => Err(error),
        }
    }

    pub(crate) fn live(path: &Path) -> Result<bool, DbError> {
        Ok(matches!(claim_lock(path, Self::NAME)?, Claim::Held))
    }
}

/// 已经拿到生命周期锁、尚未打开项目库期间的检索维护保留。
/// 文件名进入现有归档/删除探测域；成功取锁之后一直持有到会话释放。
pub(crate) struct IndexReservation(OpLock);

impl IndexReservation {
    const NAME: &str = "search-index-reservation";

    pub(crate) fn acquire(path: &Path) -> Result<Self, DbError> {
        let reservation = lock_path(path, Self::NAME);
        if matches!(claim_lock_at(reservation)?, Claim::Held) {
            return Err(DbError::OpConflict);
        }
        Ok(Self(OpLock::acquire(path, Self::NAME)?))
    }

    pub(crate) fn live(path: &Path) -> Result<bool, DbError> {
        Ok(matches!(
            claim_lock_at(lock_path(path, Self::NAME))?,
            Claim::Held
        ))
    }
}

// 这把锁的文件名是固定的：释放不能删除，否则并发打开者可能取得不同的 inode。
impl Drop for IndexReservation {
    fn drop(&mut self) {
        let _ = self.0.file.unlock();
    }
}
