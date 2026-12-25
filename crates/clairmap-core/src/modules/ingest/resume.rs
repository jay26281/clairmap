//! 批次状态、续导与崩溃恢复（设计 6.8；ING-004、005、012，NFR-005、LOG-003）。
//!
//! 库里只存 `running` 与 `done`。**“中断”是派生状态**：`running` 而批次 ID 不在存活的长操作里
//! （[`Db::live_op_targets`](crate::infra::db::Db::live_op_targets)：登记存在且操作锁仍被持有才算存活）。
//! **没有不记审计的写事务**：批次的每个写事务都在 `begin_op` 之后，属于一个已记账的长操作（begin / done 或 failure 两条事件）。
//!
//! # `import` 的固定序列
//!
//! 1. 校验请求（`request.rs`）：根在本机数据之内是 [`IngestError::Denied`]（`own_data`，由命令层用
//!    `record_denied` 在全局链记 `denied`，target 是项目 ID），没有可用的根是 `NotFound`，参数问题是 `Usage`——都在建批次之前，
//!    不写任何东西；
//! 2. [`Vault::sweep_staging`]：清掉过期的暂存文件（尽力而为，失败不影响导入）；
//! 3. 选批次（至多 [`SELECT_ROUNDS`] 轮）：非 `--fresh` 时在 `ing_batch_run` 找同 `request_key`、`running` 且不存活的批次，
//!    取最近一个续导；同 key 的批次都存活则 `Conflict`（它正在另一个进程里运行；被拒的这次尝试由 `begin_op` 的互斥记一条
//!    `op_conflict` 失败事件）；`--fresh` 或没有可续的就新建；
//! 4. `begin_op`：`OpSpec::new(Import, via).target(批次 ID).exclusive()`——同一批次同时只有一个进程在续
//!    （互斥检查与登记在同一个写事务里，并用锁文件确认对方存活），输了的得到 `Conflict`。登记成功之后复核一次项目在注册表里的状态
//!    （请求带了 [`StateProbe`](super::StateProbe) 时）：不是 `active`（开始之后被并发归档或删除）就 `abort` 并拒绝——
//!    先登记、后复核，补上归档与导入开始之间的检查—执行竞态（PRJ-006）；
//! 5. 第一个写事务：续导则确认行仍是 `running`（不是就 `abort("state_changed")` 回到第 3 步）并 `runs += 1`；新建则写 `ing_batch` 与
//!    `ing_batch_run`。第 4、5 步的写事务与第 7 步的收尾事务遇到数据库忙（另一个进程长时间占着写锁）时，与组提交共用
//!    [`retry_busy`](super::pipeline::retry_busy)：在 5 分钟期限内带抖动退避持续重试，期限到了才以 `db_busy` 中止；
//! 6. 遍历与处理（`pipeline.rs`）。续导时先在内存里预取已完成条目的键（命中的**不读文件、不哈希**），
//!    并对 `finished_ms` 最近的 [`RESUME_RECHECK`] 个已完成条目复核对象（`check_cheap`）：不通过的（掉电丢了最近一组）
//!    从已完成集合剔除、重新处理（对象会被重写，计入 `repaired`；源文件已消失则记 `failed(not_found)`，
//!    库里的文档行留给一致性检查报告 `missing`）；`skipped` 重新判定，`failed` 重新处理；
//! 7. 收尾：先在一个事务里从 `ing_item` 聚合重算全部计数并置 `done`，再 `OpHandle::finish`。
//!
//! 崩溃与故障的结果见设计 6.8 的崩溃点表（F1–F12，`tests/fault.rs` 逐点覆盖）。致命错误走 `OpHandle::abort(error_class)`，
//! 批次留在 `running`、已提交的各组保留，腾出空间或修好问题后重跑同一条命令即续导。
//!
//! 续导与“一次完成”的边界：失败项重试成功后，它在遍历序里早于已提交的同内容文件，“首次出现”可能对调
//! （谁是 `imported`、谁是 `duplicate`），但文档集合、出处集合、对象集合与各状态总数一致。

use std::collections::HashSet;

use clairmap_contracts::audit::AuditAction;
use clairmap_contracts::ingest::codes::{self, state};

use super::check::object_id_from_hex;
use super::content::duplicate_policy_text;
use super::error::IngestError;
#[cfg(test)]
use super::fault::Fault;
use super::pipeline::{self, Completed, Faults, Run, inject, retry_busy};
use super::report::{self, RunExtras};
use super::request::{self, ImportPlan, ProtectedSet};
use super::store::{self, Counts, NewBatch, NewRun, StatusTotal};
use super::walk::WalkSummary;
use super::{
    ImportOutcome, ImportRequest, Phase, Progress, RESUME_RECHECK, SELECT_ROUNDS, STAGING_STALE,
    StateProbe,
};
use crate::infra::db::{AuditDetail, DbError, OpHandle, OpSpec};
use crate::infra::ids::{HmacIds, uuid_v7};
use crate::infra::vault::{Health, Vault, VaultError};
use crate::modules::project::{PROJECT_ARCHIVED_CLASS, ProjectError, ProjectSession, ProjectState};

/// 导入（设计 6.8 的固定序列，见模块文档）。
pub(super) fn run_import(
    session: &ProjectSession,
    request: &ImportRequest,
    progress: &(dyn Fn(Progress) + Send + Sync),
) -> Result<ImportOutcome, IngestError> {
    let ids = HmacIds::new(session.keys.id_key());
    let plan = request::prepare(request, protected_set(session, request))?;
    let key = plan.request_key(&ids)?;
    let vault = Vault::open(&session.dir, &session.keys)?;
    // 清扫失败（权限、占用）不影响导入：过期的暂存文件只是占点空间。
    let _ = vault.sweep_staging(STAGING_STALE);
    let faults = Faults::of(request);

    let Begun {
        op,
        batch_id,
        resumed,
    } = begin(
        session,
        &plan,
        &key,
        &ids,
        &Begin {
            faults,
            probe: request.state_probe.as_ref(),
            progress,
        },
    )?;

    let finished = execute(
        &Ctx {
            session,
            op: &op,
            vault: &vault,
            ids: &ids,
            plan: &plan,
            batch_id: &batch_id,
            faults,
            progress,
        },
        resumed,
    );
    match finished {
        Ok(finished) => {
            // 长操作的收尾事务也可能撞上数据库忙：与组提交共用同一套重试（`finish_by_ref` 不消费句柄，失败后还能再来）。
            let mut op = op;
            let detail = match session.db.read(|view| {
                super::read_as::audit(
                    view,
                    &batch_id,
                    plan.read_as,
                    finish_detail(&finished.counts),
                )
            }) {
                Ok(detail) => detail,
                Err(error) => {
                    let error = IngestError::from(error);
                    close_failed(op, &error, faults);
                    return Err(error);
                }
            };
            let closed = retry_busy(
                faults.busy_policy(),
                session.db.path(),
                || op.finish_by_ref(detail.clone()).map_err(IngestError::from),
                || progress(finished.last.clone()),
            );
            if let Err(error) = closed {
                close_failed(op, &error, faults);
                return Err(error);
            }
            let report = report::import_report(
                session,
                &batch_id,
                plan.max_items,
                RunExtras {
                    resumed,
                    repaired_objects: finished.repaired,
                    limits_hit: finished
                        .summary
                        .limits_hit()
                        .into_iter()
                        .map(str::to_string)
                        .collect(),
                    roots: plan.root_texts(),
                },
            )?;
            Ok(ImportOutcome { report })
        }
        Err(error) => {
            // 中断之前已经提交的登记也记进失败事件；读不出来就只记失败本身。
            let detail = session
                .db
                .read(|view| {
                    super::read_as::audit(view, &batch_id, plan.read_as, AuditDetail::new())
                })
                .unwrap_or_default();
            close_failed_with(op, &error, faults, detail);
            Err(error)
        }
    }
}

/// 受保护的本机数据：数据目录（项目目录往上两级）与密钥目录。请求里没带密钥目录时只保护数据目录。
fn protected_set(session: &ProjectSession, request: &ImportRequest) -> ProtectedSet {
    match &request.key_dir {
        Some(key_dir) => ProtectedSet::for_project(&session.dir, key_dir),
        None => ProtectedSet::for_project(&session.dir, &session.dir),
    }
}

/// 失败收尾：记 `failure`，批次留在可续状态。测试里模拟的进程被杀不记任何事件（登记与锁文件原样留下）。
fn close_failed(op: OpHandle<'_>, error: &IngestError, faults: Faults<'_>) {
    close_failed_with(op, error, faults, AuditDetail::new());
}

/// 同 [`close_failed`]，另带常量键的计数。
fn close_failed_with(
    op: OpHandle<'_>,
    error: &IngestError,
    faults: Faults<'_>,
    detail: AuditDetail,
) {
    #[cfg(test)]
    if faults.crashed() {
        op.simulate_crash();
        return;
    }
    let _ = faults;
    // 记不上也没关系：下次打开项目库时启动恢复会补记。
    let _ = op.abort_with(error.class(), detail);
}

// ---------------------------------------------------------------------------------------------
// 选批次、登记长操作、第一个写事务
// ---------------------------------------------------------------------------------------------

/// 已登记的长操作与它的批次。
struct Begun<'db> {
    op: OpHandle<'db>,
    batch_id: String,
    resumed: bool,
}

/// 长操作开始时记录计数、枚举与分类标识。
fn begin_detail(
    plan: &ImportPlan,
    resumed: bool,
    ids: &HmacIds,
) -> Result<AuditDetail, IngestError> {
    let mut detail = AuditDetail::new()
        .flag("resumed", resumed)
        .count("roots", plan.given.len() as u64)
        .flag("recursive", plan.filter.recursive)
        .label("on_duplicate", duplicate_policy_text(plan.on_duplicate));
    if let Some(read_as) = plan.read_as {
        detail = detail.label("read_as", read_as.as_str());
    }
    if let Some(category) = &plan.category {
        detail = detail.id("category", category);
    }
    if !plan.tags.is_empty() {
        detail = detail.count("classification_tags", plan.tags.len() as u64);
    }
    Ok(crate::modules::classify::audit_tags(
        detail, ids, &plan.tags,
    )?)
}

/// 同请求里要续导的批次。
enum Pick {
    /// 没有中断的批次：新建。
    None,
    /// 最近的一个中断的批次（`running` 而没有存活的长操作）。
    Interrupted(String),
    /// 同请求的批次都存活（正在另一个进程里运行）：交给 `begin_op` 的互斥去拒绝并记一条失败事件（`op_conflict`），
    /// 被拒的尝试不能不留痕迹（LOG-003）。
    Live(String),
}

/// 同请求里可以续导的批次：`running` 而没有存活的长操作，取最近一个。
fn pick_candidate(session: &ProjectSession, key: &str) -> Result<Pick, IngestError> {
    let running = session
        .db
        .read(|view| store::running_by_request(view, key))?;
    let Some(newest) = running.first().map(|batch| batch.batch_id.clone()) else {
        return Ok(Pick::None);
    };
    let live = session.db.live_op_targets(AuditAction::Import)?;
    Ok(
        match running
            .into_iter()
            .find(|batch| !live.contains(&batch.batch_id))
        {
            Some(batch) => Pick::Interrupted(batch.batch_id),
            None => Pick::Live(newest),
        },
    )
}

/// `begin` 的旁路输入：故障注入、项目状态探针与进度回调。
struct Begin<'a> {
    faults: Faults<'a>,
    probe: Option<&'a StateProbe>,
    progress: &'a (dyn Fn(Progress) + Send + Sync),
}

/// 登记长操作之后复核项目的状态：只有 `active` 才继续。
///
/// 导入读到 `active` 之后、登记长操作之前，项目可能被并发归档（归档先看“有没有存活的导入”再提交，那时导入还没登记）。
/// 登记已经提交（操作锁文件可见），所以这一次读到的状态之后不会再有归档越过它：读到 `archived` 就中止登记的这个长操作
/// （`failure(project_archived)`）并返回 `Denied(project_archived)`，命令层据此在全局链记 `denied`（与开始时发现归档同一条路径）；
/// 其他状态（删除中等）与读不到状态都按冲突拒绝；注册表里已经没有这个项目按项目目录不见处理。
fn recheck_project<'db>(
    op: OpHandle<'db>,
    probe: &StateProbe,
) -> Result<OpHandle<'db>, IngestError> {
    let (class, error) = match probe.state() {
        Ok(ProjectState::Active) => return Ok(op),
        Ok(ProjectState::Archived) => (
            PROJECT_ARCHIVED_CLASS,
            IngestError::Denied {
                error_class: PROJECT_ARCHIVED_CLASS,
            },
        ),
        Ok(_) => (
            "state_changed",
            IngestError::Conflict {
                reason: "项目的状态在导入开始时发生了变化，导入没有开始",
            },
        ),
        Err(ProjectError::NotFound) => {
            ("project_gone", IngestError::Vault(VaultError::ProjectGone))
        }
        Err(_) => (
            "state_unknown",
            IngestError::Conflict {
                reason: "无法确认项目的状态，导入没有开始，请重试",
            },
        ),
    };
    let _ = op.abort(class);
    Err(error)
}

/// 选批次并登记长操作，完成第一个写事务（设计 6.8 第 3–5 步）。
fn begin<'db>(
    session: &'db ProjectSession,
    plan: &ImportPlan,
    key: &str,
    ids: &HmacIds,
    side: &Begin<'_>,
) -> Result<Begun<'db>, IngestError> {
    let faults = side.faults;
    let policy = faults.busy_policy();
    for _ in 0..SELECT_ROUNDS {
        let pick = if plan.fresh {
            Pick::None
        } else {
            pick_candidate(session, key)?
        };
        let (batch_id, resumed) = match pick {
            Pick::None => (uuid_v7()?, false),
            Pick::Interrupted(id) | Pick::Live(id) => (id, true),
        };
        inject!(faults, Fault::BeforeBegin);
        // 等数据库忙的期间也发进度（批次 ID 已定，只有计数）。
        let waiting = || {
            (side.progress)(Progress {
                batch_id: batch_id.clone(),
                phase: Phase::Scanning,
                files_seen: 0,
                completed: 0,
                bytes_done: 0,
                stalled: 0,
            });
        };
        let registered = retry_busy(
            policy,
            session.db.path(),
            || {
                let spec = OpSpec::new(AuditAction::Import, session.via)
                    .target(batch_id.clone())
                    .exclusive()
                    .detail(begin_detail(plan, resumed, ids)?);
                match session.db.begin_op(spec) {
                    Ok(op) => Ok(op),
                    // 同一个批次正在另一个进程里运行（要么本来就存活，要么刚被抢先续了）：互斥拒绝并记了失败事件。
                    // 另一个进程已经在续同一个请求，所以是冲突，不再重选。
                    Err(DbError::OpConflict) => Err(IngestError::Conflict {
                        reason: "同一个导入请求正在另一个进程里运行。等它结束后重跑，或加 --fresh 另起一个新批次",
                    }),
                    Err(error) => Err(error.into()),
                }
            },
            waiting,
        );
        let op = registered?;
        #[cfg(test)]
        if let Some(error) = faults.at(Fault::AfterBegin) {
            close_failed(op, &error, faults);
            return Err(error);
        }
        // 登记已经提交：复核项目没有在读状态与登记之间被并发归档或删除。
        let op = match side.probe {
            Some(probe) => recheck_project(op, probe)?,
            None => op,
        };
        let first = retry_busy(
            policy,
            session.db.path(),
            || {
                op.write(|tx| -> Result<bool, IngestError> {
                    if resumed {
                        return Ok(store::bump_runs(tx, &batch_id)?);
                    }
                    let now_ms = i64::try_from(tx.hlc().wall_ms).unwrap_or(i64::MAX);
                    store::insert_batch(
                        tx,
                        &NewBatch {
                            batch_id: &batch_id,
                            kind: codes::kind::IMPORT,
                            source: plan.batch_source.as_deref(),
                            on_duplicate: duplicate_policy_text(plan.on_duplicate),
                        },
                    )?;
                    crate::modules::classify::save_batch(
                        tx,
                        &batch_id,
                        plan.category.as_deref(),
                        &plan.tags,
                    )?;
                    store::insert_run(
                        tx,
                        &NewRun {
                            batch_id: &batch_id,
                            state: state::RUNNING,
                            request: Some(plan.canonical_json()),
                            request_key: Some(key),
                            started_ms: now_ms,
                            finished_ms: None,
                            counts: Counts::default(),
                        },
                    )?;
                    Ok(true)
                })
                .map_err(IngestError::from)
            },
            waiting,
        );
        match first {
            Ok(true) => {
                return Ok(Begun {
                    op,
                    batch_id,
                    resumed,
                });
            }
            // 批次的状态已被别的进程改变（比如它刚刚完成）：放弃这次登记，重选。
            Ok(false) => {
                let _ = op.abort("state_changed");
            }
            Err(error) => {
                let _ = op.abort(error.class());
                return Err(error);
            }
        }
    }
    Err(IngestError::Conflict {
        reason: "批次状态在选择期间被改变，请重试",
    })
}

// ---------------------------------------------------------------------------------------------
// 续导的准备
// ---------------------------------------------------------------------------------------------

/// 读出上次已经完成的条目键，并复核最近完成的那些条目的对象（`check_cheap`）：不通过的要重做。
fn load_completed(
    session: &ProjectSession,
    vault: &Vault,
    batch_id: &str,
) -> Result<Completed, IngestError> {
    let mut keys: Vec<u128> = Vec::new();
    session.db.read(|view| {
        store::for_each_completed_key(view, batch_id, |key| {
            if let Some(parsed) = Completed::parse_key(key) {
                keys.push(parsed);
            }
            true
        })
    })?;
    let recent = session
        .db
        .read(|view| store::recent_completed(view, batch_id, RESUME_RECHECK))?;
    let mut redo: HashSet<String> = HashSet::new();
    // 宿主文件已完成、而它的某条备用数据流失败或对象要重做时，按遍历序号重新枚举宿主的流（流的条目与宿主同号，ADR-0036 D67）。
    let mut stream_seqs: HashSet<u64> = session
        .db
        .read(|view| store::failed_seqs(view, batch_id))?
        .into_iter()
        .collect();
    for row in recent {
        let healthy = object_id_from_hex(&row.object_id)
            .is_some_and(|id| matches!(vault.check_cheap(&id, row.size), Health::Ok(_)));
        if !healthy {
            redo.insert(row.item_key);
            stream_seqs.insert(row.seq);
        }
    }
    Ok(Completed::new(keys, redo).with_stream_retries(stream_seqs))
}

// ---------------------------------------------------------------------------------------------
// 处理与收尾
// ---------------------------------------------------------------------------------------------

/// 一次运行的各部分。
struct Ctx<'a> {
    session: &'a ProjectSession,
    op: &'a OpHandle<'a>,
    vault: &'a Vault,
    ids: &'a HmacIds,
    plan: &'a ImportPlan,
    batch_id: &'a str,
    faults: Faults<'a>,
    progress: &'a (dyn Fn(Progress) + Send + Sync),
}

/// 处理完并置 `done` 的结果。
struct Finished {
    counts: Counts,
    summary: WalkSummary,
    repaired: u64,
    /// 最后一次发出的收尾进度（`OpHandle::finish` 遇到数据库忙重试期间原样重发）。
    last: Progress,
}

fn event(batch_id: &str, phase: Phase, completed: u64) -> Progress {
    Progress {
        batch_id: batch_id.to_string(),
        phase,
        files_seen: 0,
        completed,
        bytes_done: 0,
        stalled: 0,
    }
}

/// 处理完之后的收尾事件：带上最终的计数。
fn finishing(ctx: &Ctx<'_>, outcome: &pipeline::RunOutcome) -> Progress {
    Progress {
        files_seen: outcome.summary.files_seen,
        bytes_done: outcome.bytes_done,
        ..event(ctx.batch_id, Phase::Finishing, outcome.completed)
    }
}

/// 设计 6.8 的第 6、7 步：续导准备、遍历与处理、置 `done` 并重算计数。
fn execute(ctx: &Ctx<'_>, resumed: bool) -> Result<Finished, IngestError> {
    (ctx.progress)(event(ctx.batch_id, Phase::Scanning, 0));
    let completed = if resumed {
        let completed = load_completed(ctx.session, ctx.vault, ctx.batch_id)?;
        (ctx.progress)(event(
            ctx.batch_id,
            Phase::Resuming {
                done: completed.confirmed(),
            },
            completed.confirmed(),
        ));
        completed
    } else {
        Completed::none()
    };
    let outcome = pipeline::run(&Run {
        db: &ctx.session.db,
        project_dir: &ctx.session.dir,
        op: ctx.op,
        vault: ctx.vault,
        ids: ctx.ids,
        plan: ctx.plan,
        batch_id: ctx.batch_id,
        completed: &completed,
        progress: ctx.progress,
        faults: ctx.faults,
    })?;
    let last = finishing(ctx, &outcome);
    (ctx.progress)(last.clone());
    inject!(ctx.faults, Fault::BeforeDone);
    let counts = retry_busy(
        ctx.faults.busy_policy(),
        ctx.session.db.path(),
        || finish_batch(ctx.op, ctx.batch_id, &outcome.summary),
        || (ctx.progress)(last.clone()),
    )?;
    inject!(ctx.faults, Fault::AfterDone);
    Ok(Finished {
        counts,
        summary: outcome.summary,
        repaired: outcome.repaired,
        last,
    })
}

/// 收尾事务：从 `ing_item` 聚合重算全部计数，置 `done`。
fn finish_batch(
    op: &OpHandle<'_>,
    batch_id: &str,
    summary: &WalkSummary,
) -> Result<Counts, IngestError> {
    op.write(|tx| -> Result<Counts, IngestError> {
        let now_ms = i64::try_from(tx.hlc().wall_ms).unwrap_or(i64::MAX);
        let (totals, repaired, streams) = {
            let view = tx.query_view();
            let totals = store::status_totals(&view, batch_id)?;
            // `repaired` 与 `streams` 不能由条目推出，取库里已累计的值。
            let (repaired, streams) = store::find_batch(&view, batch_id)?
                .and_then(|batch| batch.run)
                .map_or((0, 0), |run| (run.counts.repaired, run.counts.streams));
            (totals, repaired, streams)
        };
        let mut counts = recompute(&totals, summary, repaired);
        counts.streams = streams;
        // 因为没有加 `--recursive` 而没有进入的子目录：落库的条目数加上超出持久化上限而没有逐条记录的。
        counts.dirs_not_recursive = store::count_with_reason(
            &tx.query_view(),
            batch_id,
            codes::entry::DIR,
            codes::status::SKIPPED,
            codes::reason::NOT_RECURSIVE,
        )? + summary.omitted_not_recursive_dirs;
        if !store::finish_run(tx, batch_id, now_ms, &counts)? {
            return Err(IngestError::Conflict {
                reason: "批次已不在运行中，无法收尾",
            });
        }
        Ok(counts)
    })
    .map_err(IngestError::from)
}

/// 由条目聚合与遍历汇总重算批次的全部计数（收尾以它为准，增量计数只用于运行中的实时显示）。
///
/// - `imported`、`duplicate`、`skipped`、`failed` 数文件与链接条目；失败的目录与不可用的根也算 `failed`；
/// - `dirs_skipped` 是被整棵跳过的目录（条目里的，加上超出持久化上限而没有逐条记录的）；
/// - 超出持久化上限的被跳过的文件只计数（`omitted_skipped`），它们也属于 `skipped`；
/// - `files_seen = imported + duplicate + skipped + failed`（与遍历器的枚举数一致）；
/// - `restored` 是 `duplicate` 的一部分；有一条重复项没有标记（旧版记下的）就分不出来；
/// - `repaired` 与 `streams` 不能由条目推出（条目表不区分文件与备用数据流），调用方取库里已累计的值。
pub(super) fn recompute(totals: &[StatusTotal], summary: &WalkSummary, repaired: u64) -> Counts {
    use codes::status;
    let mut counts = Counts::default();
    for total in totals {
        let is_dir = total.entry == codes::entry::DIR;
        match total.status.as_str() {
            status::IMPORTED if !is_dir => {
                counts.imported += total.count;
                counts.bytes_new += total.bytes;
            }
            status::DUPLICATE if !is_dir => {
                counts.duplicate += total.count;
                counts.restored += total.restored;
                counts.restored_unknown |= total.unmarked > 0;
                counts.bytes_dup += total.bytes;
            }
            status::SKIPPED if is_dir => counts.dirs_skipped += total.count,
            status::SKIPPED => counts.skipped += total.count,
            status::FAILED => counts.failed += total.count,
            _ => {}
        }
    }
    counts.dirs_skipped += summary.omitted_skipped_dirs;
    counts.skipped += summary.omitted_skipped_files;
    counts.omitted_skipped = summary.omitted_skipped_files;
    counts.files_seen = counts.imported + counts.duplicate + counts.skipped + counts.failed;
    counts.repaired = repaired;
    counts
}

/// 长操作结束时的审计 detail：只有计数。
fn finish_detail(counts: &Counts) -> AuditDetail {
    let detail = AuditDetail::new()
        .count("files_seen", counts.files_seen)
        .count("imported", counts.imported)
        .count("duplicate", counts.duplicate)
        .count("skipped", counts.skipped)
        .count("failed", counts.failed)
        .count("dirs_skipped", counts.dirs_skipped)
        .count("bytes_new", counts.bytes_new)
        .count("bytes_dup", counts.bytes_dup)
        .count("repaired", counts.repaired);
    // 只在有的时候记：旧的记录没有这一项，不改它们的读法。
    if counts.restored > 0 {
        detail.count("restored", counts.restored)
    } else {
        detail
    }
}
