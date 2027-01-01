//! 抽取命令：`extract run`、`extract status`（ADR-0039 D93、D99；契约见 `clairmap_contracts::extract_cmd`）。
//!
//! - `extract run`：一个写命令。按参数选范围（缺省消费队列并补过期事实；`--all` / `--stale` / `--doc` / `--retry-failed` 互斥），
//!   在长操作 `extract` 里跑；结果数据只有计数、枚举与规则集指纹，不含任何匹配到的值（LOG-004）；
//! - `extract status`：只读的状态查询（任务按状态与原因、提及按类型、规则集指纹、canon_v 与 ontology_revision、
//!   按旧指纹抽取的文档数）；
//! - 抽取进度走自己的阶段名（[`ProgressPhase::Extracting`]）；中断：`extract run` 把适配层接上的中断标志
//!   （`Engine::with_interrupt`，CLI 在第一次 Ctrl-C 时置起）交给 `ExtractRequest::interrupt`，置起后不再认领新任务、
//!   进行中的文档不提交，长操作以 `interrupted` 收尾，结果数据照常返回。本命令不装信号处理（那是适配层的事）；
//!   解析之后自动接续的抽取（`parse::auto_extract`）不接标志：解析的消费运行还没有中断机制，中断它只能结束进程。
//! - 图谱投影（D155）在抽取事务内登记待办、在抽取运行之后独立发布；`--all` 还会显式回填旧提及。

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use clairmap_contracts::audit::AuditAction;
use clairmap_contracts::cli::{CommandAdvice, ErrorCode};
use clairmap_contracts::config::ExtractConfig;
use clairmap_contracts::extract_cmd::{
    ExtractRunParams, ExtractStatus, ExtractStatusParams, ExtractSummary, ExtractTrigger,
    ExtractUnavailable,
};
use clairmap_contracts::ontology::CANON_VERSION;
use clairmap_contracts::rulepack::RelaxLevel;
use serde_json::Value;

#[path = "extract_relaxed.rs"]
mod relaxed_read;

use super::ingest::{read_session, write_session};
use super::project::command_error as project_command_error;
use super::{
    ArgSpec, CommandError, CommandSpec, Effect, Example, Group, PROJECT_ARG, ProgressEvent, Reply,
    Scope,
};
use crate::Engine;
use crate::config;
use crate::infra::db::{DbError, OpSpec, SqlErrorKind};
use crate::modules::extract::{
    self, ExtractProgress, ExtractRequest, ExtractRunError, ExtractScope, RelaxGrouping,
    RulesetOptions, SandboxEnv,
};
use crate::modules::graph;
use crate::modules::llm::{RELAXATION_ADMITTED, run::Models};
use crate::modules::project::{self, ProjectSession};
use crate::modules::rsk;
use crate::risk_read::RiskRules;
use crate::runtime::Runtime;

/// 命令组。
pub(super) const GROUPS: &[Group] = &[Group {
    name: "extract",
    summary: "抽取：按规则集从解析结果里抽取提及，查看抽取状态",
}];

/// 还没有抽取过任何文档时的规则集指纹（64 个 `0`）。
const EMPTY_RULESET_FP: &str = "0000000000000000000000000000000000000000000000000000000000000000";

const EXTRACT_RUN_ARGS: &[ArgSpec] = &[
    PROJECT_ARG,
    ArgSpec::flag(
        "all",
        "为全部有当前解析结果的文档各排一个新代次、消费并回填图谱（与 --stale、--doc、--retry-failed 互斥）",
    ),
    ArgSpec::flag(
        "stale",
        "为规则集指纹过期或抽取修订不一致的文档排新代次，再消费",
    ),
    ArgSpec::option(
        "doc",
        "文档",
        "只为这一份文档排新代次，再消费（文档 ID 或前缀，规则同 doc show）",
    ),
    ArgSpec::flag(
        "retry_failed",
        "先把失败的抽取任务重新入队，再消费（与 --all、--stale、--doc 互斥）",
    ),
];

const EXTRACT_STATUS_ARGS: &[ArgSpec] = &[
    PROJECT_ARG,
    ArgSpec::flag(
        "outdated_judgements",
        "逐份核对旧版提示做的模型判断，列出要重跑的资料与命令（要读正文块，比不带时慢）",
    ),
];

/// 抽取、提及与规则命令的定义，顺序即完整帮助中的顺序（组顺序是 `extract`、`mention`、`rule`）。
pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::engine(
            "extract.run",
            "抽取：按当前规则集从解析结果里抽取提及、写入库里（缺省消费队列并补过期事实；可指定全部、按旧规则集、单份文档或重试失败）",
            |engine, params: ExtractRunParams| extract_run(engine, &params).map(Reply::ok),
        )
        .args(EXTRACT_RUN_ARGS)
        .examples(&[
            Example {
                note: "消费解析之后自动排下的抽取任务（通常在 import、parse run 之后已经自动跑过）",
                command: "clairmap extract run",
            },
            Example {
                note: "重抽取全部有解析结果的文档，并回填实体与关系",
                command: "clairmap extract run --all",
            },
            Example {
                note: "只为按旧规则集抽取过的文档重抽取",
                command: "clairmap extract run --stale",
            },
            Example {
                note: "重试失败的抽取任务",
                command: "clairmap extract run --retry-failed",
            },
        ])
        .effect(Effect::Write)
        .scope(Scope::Project)
        .audit(&[AuditAction::Extract, AuditAction::GraphProject])
        .needs_state()
        .sample(|_, _| Value::Object(Default::default()))
        .with_advice(extract_next_steps),
        CommandSpec::engine(
            "extract.status",
            "抽取状态：队列里的任务、失败的抽取任务、按类型的提及数、规则集指纹与按旧规则集抽取的文档数",
            |engine, params: ExtractStatusParams| extract_status(engine, &params).map(Reply::ok),
        )
        .args(EXTRACT_STATUS_ARGS)
        .examples(&[
            Example {
                note: "查看抽取队列、提及数与规则集指纹",
                command: "clairmap extract status",
            },
            Example {
                note: "以 JSON 输出，便于脚本与 agent 读取",
                command: "clairmap extract status --json",
            },
            Example {
                note: "升级后，列出模型判断要重跑的资料和逐份的命令",
                command: "clairmap extract status --outdated-judgements",
            },
        ])
        .effect(Effect::ReadOnly)
        .scope(Scope::Project)
        .needs_state(),
        relaxed_read::spec(),
    ]
}

/// `extract run`。
fn extract_run(engine: &Engine, params: &ExtractRunParams) -> Result<ExtractSummary, CommandError> {
    let chosen = [
        params.all,
        params.stale,
        params.doc.is_some(),
        params.retry_failed,
    ]
    .into_iter()
    .filter(|chosen| *chosen)
    .count();
    if chosen > 1 {
        return Err(CommandError::usage(
            "--all、--stale、--doc 与 --retry-failed 至多给一个：它们选的是不同的抽取范围",
        ));
    }
    if params
        .doc
        .as_deref()
        .is_some_and(|doc| doc.trim().is_empty())
    {
        return Err(CommandError::usage("--doc 不能为空"));
    }
    let (runtime, session) =
        write_session(engine, params.project.as_deref(), AuditAction::Extract)?;
    let scope = if params.all {
        ExtractScope::All
    } else if params.stale {
        ExtractScope::Stale
    } else if params.retry_failed {
        ExtractScope::RetryFailed
    } else if let Some(document) = &params.doc {
        ExtractScope::Document(super::parse::resolve_document(&session, document)?)
    } else {
        ExtractScope::Queued
    };
    let sandbox = super::parse::sandbox_env(engine, &runtime);
    let people = super::registered::Before::read(&session).map_err(store_failure)?;
    let options = ruleset_options(&runtime)?;
    // 重抽会改写各份资料的指纹，原因要按开始之前的算。
    let before = if params.stale {
        session
            .db
            .read(extract::fingerprint_counts)
            .map_err(store_failure)?
    } else {
        Vec::new()
    };
    if params.stale || params.all {
        settle_left_behind(&runtime, &session).map_err(store_failure)?;
    }
    match run_extract(
        engine,
        &session,
        &runtime,
        ExtractTrigger::Manual,
        scope,
        sandbox,
        options,
    ) {
        Ok(mut summary) => {
            summary.registered_loss = people.loss(&runtime, &session).map_err(store_failure)?;
            if let Some(loss) = &mut summary.registered_loss {
                super::registered::redact(engine, loss);
            }
            // 抽取已经提交，原因读不出来只是少一句说明。
            summary.stale_reasons = session
                .db
                .read(|project| {
                    Ok(runtime.global.read(|global| {
                        extract::stale_reasons(project, global, &before, &summary.ruleset)
                    }))
                })
                .and_then(|result| result)
                .unwrap_or_default();
            Ok(summary)
        }
        Err(ExtractRunError::MetaNewer) => {
            // 库由更新的程序写入：抽取拒绝运行，其余功能照常（D94 第 6 点）。结果数据里说明原因，doctor 给修法。
            Ok(unavailable_summary(
                ExtractTrigger::Manual,
                ExtractUnavailable::MetaNewer,
            ))
        }
        Err(error) => Err(extract_failure(error)),
    }
}

/// 用户启动重抽时，旧版里注销过、没重算过风险的资料也登记上，流水线一并算掉，不用再点全部重算。
/// 只在用户启动时做，自动接续不走这里（D155）。先在写锁外面找，没有这种资料时不写库。
fn settle_left_behind(runtime: &Runtime, session: &ProjectSession) -> Result<(), DbError> {
    let (fingerprint, found) = runtime.global.read(|global| {
        Ok(session.db.read(|view| {
            let fingerprint = RiskRules::fingerprint(global, view)?;
            let found = rsk::left_behind(view, &fingerprint)?;
            Ok((fingerprint, found))
        }))
    })??;
    if !found.is_empty() {
        session.db.write(
            OpSpec::new(AuditAction::RiskAnalyze, session.via).target(&session.id),
            |tx| rsk::enqueue_left_behind(tx, &fingerprint, &found),
        )?;
    }
    Ok(())
}

/// 手工和自动抽取共用的编排：与提及同事务登记，抽取结束后再尝试发布图谱（D155）。
pub(super) enum RuleInput<'a> {
    Options(RulesetOptions),
    Prepared(&'a extract::PreparedRules),
}

impl From<RulesetOptions> for RuleInput<'_> {
    fn from(options: RulesetOptions) -> Self {
        Self::Options(options)
    }
}

pub(super) fn run_extract<'a>(
    engine: &Engine,
    session: &ProjectSession,
    runtime: &Runtime,
    trigger: ExtractTrigger,
    scope: ExtractScope,
    sandbox: Option<SandboxEnv>,
    rules: impl Into<RuleInput<'a>>,
) -> Result<ExtractSummary, ExtractRunError> {
    let backfill = matches!(scope, ExtractScope::All | ExtractScope::Stale);
    let pipeline_batch = matches!(scope, ExtractScope::Batch(_));
    let config = extract_config(engine, runtime, session);
    let request = ExtractRequest {
        trigger,
        scope,
        threads: config.threads,
        doc_timeout: Duration::from_secs(u64::from(config.doc_timeout_secs)),
        max_mentions: config.max_mentions_per_doc,
        interrupt: if trigger == ExtractTrigger::Manual {
            engine.interrupt()
        } else {
            None
        },
        // 分类（YARA）用：输入超过 `extract.yara_max_mb` 的文档不扫描；沙箱环境取不到时分类留到下一次运行。
        yara_max_mb: config.yara_max_mb,
        sandbox,
    };
    let progress = |progress: ExtractProgress| {
        engine.emit_progress(ProgressEvent::extracting(
            progress.completed,
            progress.total,
        ));
    };
    let model = super::pipeline::configured_model(engine, runtime, session)
        .ok()
        .and_then(Result::ok);

    let publish = |tx: &mut crate::infra::db::Tx<'_>, event: extract::FactCommit<'_>| {
        let (document, producer, coverage) = (event.document, event.producer, event.coverage);
        graph::invalidate_document(tx, event)?;
        crate::modules::navigation::refresh(tx, document, true)?;
        if let Some(config) = &model
            && producer == extract::FactProducer::Rules
            && coverage == extract::FactCoverage::Complete
        {
            crate::modules::llm::run::enqueue_automatic(tx, document, config)?;
        }
        Ok(())
    };
    let (mut summary, options) = match rules.into() {
        RuleInput::Options(options) => (
            extract::run_extract_configured(
                session,
                &runtime.global,
                &request,
                Some(&progress),
                Some(&publish),
                options,
            )?,
            options,
        ),
        RuleInput::Prepared(prepared) => (
            prepared.run(
                session,
                &runtime.global,
                &request,
                Some(&progress),
                Some(&publish),
            )?,
            prepared.proof.options,
        ),
    };
    if !pipeline_batch && !summary.interrupted {
        // 即使没有抽取任务，也可继续处理已登记的图谱待办。
        maintain_graph(
            engine,
            session,
            runtime,
            backfill,
            options,
            request.interrupt.as_deref(),
        );
        // 图谱阶段也响应 Ctrl-C，已提交的抽取结果仍然保留。
        summary.interrupted = request
            .interrupt
            .is_some_and(|flag| flag.load(Ordering::SeqCst));
    }
    Ok(summary)
}

/// 图谱有独立的发布结果。失败不反转已提交的事实。提示只含固定文字、项目 ID 与计数。
pub(super) fn maintain_graph(
    engine: &Engine,
    session: &ProjectSession,
    runtime: &Runtime,
    backfill: bool,
    options: impl Into<Option<RulesetOptions>>,
    interrupt: Option<&AtomicBool>,
) {
    use clairmap_contracts::entity::ProjectionState;
    let notice = match graph::maintain_session(session, runtime, backfill, options, interrupt) {
        Ok(report)
            if backfill
                || report.published > 0
                || report.failed > 0
                || report.projection.state != ProjectionState::Current =>
        {
            let pending = report
                .projection
                .pending
                .map_or_else(|| "未确定".into(), |count| count.to_string());
            let summary = format!(
                "图谱投影：本次发布 {}，失败 {}，待处理 {}。",
                report.published, report.failed, pending
            );
            let (code, next) = match report.projection.state {
                ProjectionState::BackfillRequired => {
                    ("graph.backfill", "首次发布需要对整个项目重新抽取。")
                }
                ProjectionState::Pending => (
                    "graph.republish_stale",
                    "图谱尚未完整，可以继续发布。规则变更后可重新抽取过期资料。",
                ),
                ProjectionState::Failed => (
                    "graph.projection_failed",
                    "图谱有资料处理失败，可用 pipeline failures --segment graph 查看原因。",
                ),
                ProjectionState::Current => ("graph.projection_updated", ""),
            };
            let mut notice = CommandAdvice::new(code, summary + next)
                .with_param("published", report.published)
                .with_param("failed", report.failed);
            if let Some(pending) = report.projection.pending {
                notice = notice.with_param("pending", pending);
            }
            if let Some(failed) = report.projection.failed {
                notice = notice.with_param("failed_total", failed);
            }
            notice
        }
        Ok(_) => return,
        Err(_) => CommandAdvice::new(
            "graph.retry_projection",
            "图谱投影没有完成，已提交的提及保留。可以稍后重试。首次发布需要对整个项目重新抽取。",
        ),
    };
    engine.push_advice(notice.with_param("project", session.id.as_str()));
}

/// `extract status`。
fn extract_status(
    engine: &Engine,
    params: &ExtractStatusParams,
) -> Result<ExtractStatus, CommandError> {
    let (runtime, session) = read_session(engine, params.project.as_deref())?;
    let archived = project::registry_state(&runtime.project_env(), &session.id)
        .map_err(super::project::command_error)?
        == project::ProjectState::Archived;
    let nested = session.db.read(|project| {
        Ok(runtime.global.read(|global| {
            Ok((|| {
                let options = RulesetOptions {
                    model_dictionary: true,
                    relax_level: crate::modules::llm::read_relaxation_level(global)
                        .map_err(|error| global_status_failure(error.into()))?,
                };
                let mut status = extract::status_configured(project, global, options, archived)
                    .map_err(|error| store_failure(error.into()))?;
                if params.outdated_judgements {
                    status.outdated_judgement_list = Some(
                        extract::outdated_judgement_list(project, global, options, archived)
                            .map_err(|error| store_failure(error.into()))?,
                    );
                }
                Ok(status)
            })())
        }))
    });
    match nested {
        Ok(Ok(status)) => status,
        Ok(Err(error)) => Err(global_status_failure(error)),
        Err(error) => Err(store_failure(error)),
    }
}

fn global_status_failure(error: DbError) -> CommandError {
    if let DbError::Sql(sql) = &error
        && let Some(problem) = crate::runtime::query_problem(sql, "全局库")
    {
        return problem;
    }
    crate::runtime::fixed_database_error(&error, "全局库的完整性检查失败", "全局库读写错误")
}

/// 装配参数只由命令层决定；`extract` 不读取 `llm` 配置或发起网络请求。
pub(super) fn ruleset_options(runtime: &Runtime) -> Result<RulesetOptions, CommandError> {
    let models = Models::load(&runtime.global)?;
    Ok(model_ruleset_options(&models))
}

/// 用户发起的抽取一律带上模型词表，不看现在有没有可用的模型：词条已经收好，用它不需要模型。
/// 少带一次，重抽就会退役只由词表认出的提及。没有词条时，指纹与不带词表时相同。
pub(super) fn model_ruleset_options(models: &Models<'_>) -> RulesetOptions {
    let policy = admitted_relaxation(RELAXATION_ADMITTED, || models.relaxation_level());
    RulesetOptions {
        model_dictionary: true,
        // 判断方式随所选配置走；抽取与过期比较只使用级别，不读取模型配置。
        relax_level: policy.map_or(RelaxLevel::L0, |(level, _)| level),
    }
}

/// D122 的内部准入。识别到合适的档位不等于已经通过放宽评测；它不是命令参数或用户设置。
fn admitted_relaxation(
    admitted: bool,
    select: impl FnOnce() -> Option<(RelaxLevel, RelaxGrouping)>,
) -> Option<(RelaxLevel, RelaxGrouping)> {
    if admitted { select() } else { None }
}

/// 抽取没有开始的理由（`MetaNewer`）：一份只有指纹与版本的占位结果数据（`unavailable` 非空）。
pub(super) fn unavailable_summary(
    trigger: ExtractTrigger,
    reason: ExtractUnavailable,
) -> ExtractSummary {
    ExtractSummary {
        op_id: String::new(),
        trigger,
        documents: 0,
        done: 0,
        failed: 0,
        timeout: 0,
        truncated: 0,
        mentions_new: 0,
        mentions_updated: 0,
        mentions_retired: 0,
        suppressed: 0,
        judgements_unjudged: 0,
        judgements_unpublished: 0,
        tags_new: 0,
        tags_retired: 0,
        classify: None,
        ruleset: EMPTY_RULESET_FP.to_string(),
        canon_v: CANON_VERSION,
        interrupted: false,
        remaining: 0,
        stale_reasons: None,
        unavailable: Some(reason),
        registered_loss: None,
    }
}

/// 抽取的失败映射：长操作冲突 `CONFLICT`；审计失败是 `INTERNAL`；库的完整性问题是 `INTEGRITY`。
pub(super) fn extract_failure(error: ExtractRunError) -> CommandError {
    match error {
        ExtractRunError::Busy => CommandError::new(
            ErrorCode::Conflict,
            "本项目已有一个抽取运行正在进行；等它结束后重试",
        )
        .with_advice(CommandAdvice::new(
            "extract.continue",
            "解析后会自动继续抽取，也可稍后手动继续。",
        )),
        ExtractRunError::MetaNewer => {
            CommandError::new(ErrorCode::Denied, "库由更新的程序写入，抽取拒绝运行").with_advice(
                CommandAdvice::new("extract.upgrade", "可查看诊断了解原因，升级后再抽取。"),
            )
        }
        ExtractRunError::WorkerFailed => CommandError::new(
            ErrorCode::Internal,
            "抽取线程异常结束；进行中的文档没有提交，任务已放回队列，请稍后重试",
        ),
        ExtractRunError::Store(error) => store_failure(error),
    }
}

/// 数据库错误的命令层映射（不含路径与内容）。
pub(super) fn store_failure(error: DbError) -> CommandError {
    match error {
        DbError::Audit(_) => CommandError::new(ErrorCode::Internal, "审计写入失败，操作没有完成"),
        DbError::Busy { .. } | DbError::OpConflict => CommandError::new(
            ErrorCode::Conflict,
            "项目库被另一个进程长时间占用，操作没有完成",
        )
        .with_advice(CommandAdvice::new(
            "extract.retry_later",
            "请稍后重试，已完成的结果保留。",
        )),
        DbError::Integrity { .. } | DbError::WrongDatabase { .. } => {
            CommandError::new(ErrorCode::Integrity, "项目库完整性检查失败").with_advice(
                CommandAdvice::new("extract.diagnose", "请查看数据目录与项目库的诊断结果。"),
            )
        }
        DbError::Sql(error) if error.is_integrity() => {
            super::project::command_error(crate::modules::project::ProjectError::Sql(error))
        }
        DbError::Sql(error) if error.kind() == SqlErrorKind::MissingIndex => CommandError::new(
            ErrorCode::Integrity,
            "项目库缺了一个索引，请从备份恢复或重新导入",
        ),
        DbError::Sql(error) if error.message() == Some(extract::MODEL_DICTIONARY_BROKEN) => {
            CommandError::new(
                ErrorCode::Integrity,
                "模型词表读不出来：可能已损坏，或由更新的程序写入。抽取没有开始，已有的结果保留",
            )
            .with_advice(CommandAdvice::new(
                "extract.model_dictionary_broken",
                "由更新的程序写入时，请升级后再抽取。确认损坏时，可整层撤销词表再重新收集，撤销后重抽会去掉词表认出的结果。",
            ))
        }
        _ => match error.environment() {
            Some(reason) => crate::runtime::unreadable("项目库", reason),
            None => CommandError::new(ErrorCode::Internal, "项目库读写错误").with_advice(
                CommandAdvice::new("extract.diagnose", "请查看数据目录与项目库的诊断结果。"),
            ),
        },
    }
}

/// 一个项目生效的 `extract.*` 配置（缺省 → 全局文件 → 该项目的项目层 → 环境变量，`config::resolve`）。
fn extract_config(engine: &Engine, runtime: &Runtime, session: &ProjectSession) -> ExtractConfig {
    let stored = project::config_values(&runtime.global, &session.id).unwrap_or_default();
    config::resolve(
        &runtime.locations.data_dir.path,
        engine.env(),
        Some(&stored),
    )
    .map(|resolved| resolved.config.extract)
    .unwrap_or_default()
}

/// 遮挡模式的最终值（SEC-012）：按项目层取生效值（项目层只能打开，不能关闭本机已开启的）。
pub(super) fn mask_secrets(
    engine: &Engine,
    runtime: &Runtime,
    session: &ProjectSession,
) -> Result<bool, CommandError> {
    let stored =
        project::config_values(&runtime.global, &session.id).map_err(project_command_error)?;
    config::resolve(
        &runtime.locations.data_dir.path,
        engine.env(),
        Some(&stored),
    )
    .map(|resolved| resolved.config.display.mask_secrets)
    .map_err(|error| super::config::command_error(&error))
}

/// `extract run` 的下一步建议（PLT-018）：只插值系统生成的 ID 或固定文字。
pub(super) fn extract_next_steps(data: &Value) -> Vec<CommandAdvice> {
    let count = |name: &str| data.get(name).and_then(Value::as_u64).unwrap_or(0);
    let mut steps = Vec::new();
    if data.get("unavailable").is_some() {
        return vec![CommandAdvice::new(
            "extract.diagnose",
            "抽取尚未开始，可查看规范化版本和本体版本的诊断结果。",
        )];
    }
    if count("mentions_new") + count("mentions_updated") > 0 {
        steps.push(CommandAdvice::new(
            "extract.view_mentions",
            "查看抽取到的提及。",
        ));
    }
    if count("failed") > 0 {
        steps.push(CommandAdvice::new(
            "extract.retry_failed",
            "重试失败的抽取任务。",
        ));
    }
    if count("remaining") > 0 {
        steps.push(CommandAdvice::new(
            "extract.continue",
            "继续处理队列里的抽取任务。",
        ));
    }
    if steps.is_empty() {
        steps.push(CommandAdvice::new(
            "extract.view_status",
            "查看抽取队列与按类型统计的提及数。",
        ));
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn llm_006_extract_admission_is_closed_by_default() {
        assert_eq!(
            admitted_relaxation(RELAXATION_ADMITTED, || Some((
                RelaxLevel::L2,
                RelaxGrouping::Individual
            ))),
            None,
        );
        assert_eq!(
            admitted_relaxation(false, || panic!("没有准入时不应选择放宽配置")),
            None,
        );
    }

    #[test]
    fn llm_006_extract_ruleset_does_not_relax_with_a_configured_model() {
        use clairmap_contracts::audit::Via;

        let project = crate::modules::ingest::test_support::TestProject::new();
        let runtime = &project.runtime;
        let default = ruleset_options(runtime).expect("没有模型的装配参数");
        assert_eq!(default.relax_level, RelaxLevel::L0);
        assert!(default.model_dictionary, "没有模型也要带上已收好的词表");
        let params = serde_json::from_value(serde_json::json!({
            "name": "local-judge", "protocol": "openai", "base_url": "http://127.0.0.1:1/v1",
            "model": "fixture", "kind": "local", "tier": "2C",
        }))
        .expect("构造模型配置");
        crate::modules::llm::config::add(&runtime.global, Via::Cli, &params, None)
            .expect("保存离线测试配置");
        let models = Models::load(&runtime.global).expect("模型配置");
        assert_eq!(
            models.relaxation_level(),
            Some((RelaxLevel::L2, RelaxGrouping::Individual))
        );
        let options = ruleset_options(runtime).expect("有模型的装配参数");
        assert_eq!(options.relax_level, RelaxLevel::L0);
        assert!(options.model_dictionary, "放宽准入不关闭已有的词表配置");
    }

    #[test]
    fn llm_006_extract_admission_preserves_selected_level_and_grouping() {
        assert_eq!(admitted_relaxation(true, || None), None);
        for policy in [
            (RelaxLevel::L1, RelaxGrouping::Grouped),
            (RelaxLevel::L1, RelaxGrouping::SecretsIndividual),
            (RelaxLevel::L2, RelaxGrouping::SecretsIndividual),
            (RelaxLevel::L2, RelaxGrouping::Individual),
        ] {
            assert_eq!(admitted_relaxation(true, || Some(policy)), Some(policy));
        }
    }
}
