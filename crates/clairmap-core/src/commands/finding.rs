//! 风险发现的统一命令注册和项目入口。

use std::{
    io::{BufWriter, Write},
    path::Path,
    sync::LazyLock,
    time::{Duration, Instant},
};

use clairmap_contracts::{
    audit::{AuditAction, Outcome, Via},
    cli::ErrorCode,
    finding::*,
};

use super::{
    ArgSpec, CommandError, CommandSpec, Effect, Example, Group, PROJECT_ARG, Reply, Scope, entity,
    split_confirmation,
};
use crate::{
    Engine,
    infra::{
        crypto::keystore::{MasterKey, ProjectKeys, load_client},
        db::{AuditDetail, DbKind, OpSpec, Query},
        ids::HmacIds,
    },
    modules::{
        self, graph, project, resolve,
        rsk::{self, Error, Filter, ReadContext, RunOptions},
    },
    risk_read::RiskRules,
};

pub(super) const GROUPS: &[Group] = &[Group {
    name: "finding",
    summary: "查看、分析和处置项目的风险发现",
}];

const ID: ArgSpec = ArgSpec::positional("id", "发现 ID", "完整的发现 ID").required();
const ENTITY: ArgSpec = ArgSpec::option("entity", "实体 ID", "按主体或影响范围筛选");
const DOC: ArgSpec = entity::DOC;
const GONE: ArgSpec = ArgSpec::flag("include_gone", "也列出已消失的发现");

const MARKS: &[ArgSpec] = &[PROJECT_ARG, DOC.many(), ENTITY.many()];
const RUN: &[ArgSpec] = &[
    PROJECT_ARG,
    ArgSpec::flag("all", "从全部资料重算"),
    ArgSpec::flag("stale", "重算使用旧规则的发现"),
    ArgSpec::flag("retry_failed", "重试失败待办"),
    ArgSpec::option("budget_secs", "秒", "最多运行的时间").integer(),
];

static FILTER: LazyLock<Vec<ArgSpec>> = LazyLock::new(|| {
    vec![
        PROJECT_ARG,
        DOC,
        ENTITY,
        GONE,
        ArgSpec::option("type", "发现类型", "按风险类型筛选")
            .many()
            .choices(entity::type_choices(FindingType::ALL)),
        ArgSpec::option("severity", "严重度", "按严重度筛选")
            .many()
            .choices(&["critical", "high", "medium", "low", "info"]),
        ArgSpec::option("band", "置信度档", "按置信度档筛选")
            .many()
            .choices(&["high", "medium", "low"]),
        ArgSpec::option("state", "状态", "按发现状态筛选")
            .many()
            .choices(entity::type_choices(FindingState::ALL))
            .choice_aliases(&[("false-positive", "false_positive")]),
        ArgSpec::option("rule", "风险规则", "按规则标识筛选"),
        ArgSpec::flag("model_only", "只列出仅有模型证据的发现"),
        ArgSpec::option(
            "examples",
            "示例值",
            "包含、排除或只列出示例发现（缺省包含）",
        )
        .choices(&["include", "exclude", "only"]),
    ]
});
static LIST: LazyLock<Vec<ArgSpec>> = LazyLock::new(|| {
    let mut args = FILTER.clone();
    args.extend([
        ArgSpec::option("sort", "排序", "选择严重度、评分或最近时间")
            .choices(&["severity", "score", "recent"]),
        entity::LIMIT,
        entity::CURSOR,
    ]);
    args
});
static EXPORT: LazyLock<Vec<ArgSpec>> = LazyLock::new(|| {
    let mut args = FILTER.clone();
    args.extend([
        ArgSpec::option("out", "文件", "写入尚不存在的目标文件").required(),
        ArgSpec::option("format", "格式", "输出 CSV 或 JSON").choices(&["csv", "json"]),
        ArgSpec::option("rows", "行粒度", "每个发现或每处证据一行")
            .choices(&["finding", "evidence"]),
        ArgSpec::flag("without_values", "省略值字段"),
        entity::CURRENT,
        split_confirmation::ARG,
    ]);
    args
});
static DECIDE: LazyLock<Vec<ArgSpec>> = LazyLock::new(|| {
    vec![
        PROJECT_ARG,
        ID.many(),
        ArgSpec::option("as", "处置", "设置或清除处置")
            .required()
            .choices(entity::type_choices(FindingDecisionAction::ALL))
            .choice_aliases(&[("false-positive", "false_positive")]),
        ArgSpec::option("reason", "原因", "使用与处置相配的原因")
            .choices(entity::type_choices(DispositionReason::ALL)),
        ArgSpec::option("note", "备注", "加密库中保存的备注，最多 1 KiB"),
        ArgSpec::option("until", "日期", "接受风险期限 YYYY-MM-DD，含本地当天"),
    ]
});

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::engine("finding.list", "列出风险发现及当前覆盖情况", list)
            .needs_state().scope(Scope::Project).args(&LIST).mcp("get_findings").overview(10)
            .examples(&[Example { note: "列出严重与高风险", command: "clairmap finding list --severity critical --severity high" }]),
        CommandSpec::engine("finding.stats", "统计发现与排除原因", stats)
            .needs_state().mcp_derived().scope(Scope::Project).args(&[PROJECT_ARG, DOC, ENTITY, GONE])
            .examples(&[Example { note: "查看项目风险计数", command: "clairmap finding stats" }]),
        CommandSpec::engine("finding.show", "查看证据、评分、影响范围和处置历史", show)
            .needs_state().mcp_derived().scope(Scope::Project).args(&[PROJECT_ARG, ID, entity::LIMIT, entity::CURSOR]).overview(11)
            .sample(|engine, _| serde_json::json!({"id": sample_finding(engine)}))
            .examples(&[Example { note: "按完整 ID 查看风险发现", command: "clairmap finding show fnd_0123456789abcdef0123456789abcdef" }]),
        CommandSpec::engine("finding.marks", "批量查询资料或实体的风险标识", marks)
            .needs_state().mcp_derived().scope(Scope::Project).args(MARKS)
            .sample(|_, _| serde_json::json!({"doc":["doc_0123456789abcdef0123456789abcdef"]}))
            .examples(&[Example { note: "查询资料的最高严重度", command: "clairmap finding marks --doc doc_0123456789abcdef0123456789abcdef" }]),
        CommandSpec::engine_checked("finding.decide", "记录风险处置决定", validate_decision, &[], decide)
            .needs_state().scope(Scope::Project).effect(Effect::Write).local_only()
            .args(&DECIDE).audit(&[AuditAction::FindingDecision])
            .sample(|engine, _| serde_json::json!({"id":[sample_finding(engine)],"as":"confirmed"}))
            .examples(&[Example { note: "记录已更换口令", command: "clairmap finding decide fnd_0123456789abcdef0123456789abcdef --as fixed --reason rotated" }]),
        CommandSpec::engine_checked("finding.export", "将发现或证据及导入时的位置导出到指定文件", preflight_export, &[], export)
            .needs_state().scope(Scope::Project).effect(Effect::Write).local_only()
            .args(&EXPORT).audit(&[AuditAction::Export])
            .sample(|_, scratch| serde_json::json!({"out":scratch.join("findings.csv"),"without_values":true}))
            .examples(&[Example { note: "导出管理清单", command: "clairmap finding export --out findings.csv --without-values" }]),
        CommandSpec::engine_checked("finding.run", "推进风险分析，可重算并续跑", validate_run, &[], run)
            .needs_state().scope(Scope::Project).effect(Effect::Write).local_only().audit(&[AuditAction::RiskAnalyze])
            .args(RUN)
            .sample(|engine, _| { sample_finding(engine); serde_json::json!({"all":true}) })
            .examples(&[Example { note: "首次分析全部资料", command: "clairmap finding run --all" }]),
    ]
}

pub(super) fn error(error: Error) -> CommandError {
    let (code, message) = match error {
        Error::Usage => (ErrorCode::Usage, "风险发现参数、日期或游标无效"),
        Error::InvalidListCursor => (ErrorCode::Usage, rsk::INVALID_LIST_CURSOR_MESSAGE),
        Error::ListCursorStalled => (ErrorCode::Internal, rsk::LIST_CURSOR_STALLED_MESSAGE),
        Error::NotFound => (ErrorCode::NotFound, "找不到指定风险发现"),
        Error::Integrity => (ErrorCode::Integrity, "风险证据或签名决定校验失败"),
        Error::Damaged => (
            ErrorCode::Integrity,
            "项目库的完整性检查失败，运行 clairmap doctor 查看详情",
        ),
        Error::Busy => (ErrorCode::Conflict, "风险分析输入变化或项目库正忙"),
        Error::RelationLimit => (ErrorCode::Conflict, "风险证据的平行关系超过读取上限"),
        Error::Unreadable(reason) => return crate::runtime::unreadable("项目库", reason),
        Error::Internal => (ErrorCode::Internal, "无法完成风险发现操作"),
    };
    CommandError::new(code, message)
}

fn validate_scope(doc: Option<&str>, entity: Option<&str>) -> Result<(), CommandError> {
    if doc.is_some() && entity.is_some() {
        return Err(CommandError::usage("--doc 与 --entity 只能给一种"));
    }
    Ok(())
}

fn validate_decision(params: &FindingDecideParams) -> Result<(), CommandError> {
    rsk::validate_decision(params).map_err(error)?;
    for id in &params.id {
        check_id(id)?;
    }
    Ok(())
}

fn check_id(id: &str) -> Result<(), CommandError> {
    entity::check_id(id, "fnd_").map_err(|_| CommandError::usage("请提供完整的发现 ID"))
}

fn preflight_export(params: &FindingExportParams) -> Result<(), CommandError> {
    if params.current || params.current_confirmation.is_some() {
        return Ok(());
    }
    validate_export(params)
}

fn validate_export(params: &FindingExportParams) -> Result<(), CommandError> {
    validate_scope(params.doc.as_deref(), params.entity.as_deref())?;
    if params.out.is_empty() {
        return Err(CommandError::usage("请指定导出目标"));
    }
    Ok(())
}

fn validate_run(params: &FindingRunParams) -> Result<(), CommandError> {
    if [params.all, params.stale, params.retry_failed]
        .into_iter()
        .filter(|flag| *flag)
        .count()
        > 1
        || params.budget_secs == Some(0)
    {
        return Err(CommandError::usage("重算选项只能给一种，预算须为正整数"));
    }
    Ok(())
}

impl From<&FindingListParams> for Filter {
    fn from(p: &FindingListParams) -> Self {
        Self {
            types: p.finding_type.clone(),
            severity: p.severity.iter().map(|s| *s as i64).collect(),
            band: p.band.clone(),
            state: p.state.clone(),
            doc: p.doc.clone(),
            entity: p.entity.clone(),
            rule: p.rule.clone(),
            model_only: p.model_only,
            examples: p.examples,
            include_gone: p.include_gone,
        }
    }
}

impl From<&FindingExportParams> for Filter {
    fn from(p: &FindingExportParams) -> Self {
        Self {
            types: p.finding_type.clone(),
            severity: p.severity.iter().map(|s| *s as i64).collect(),
            band: p.band.clone(),
            state: p.state.clone(),
            doc: p.doc.clone(),
            entity: p.entity.clone(),
            rule: p.rule.clone(),
            model_only: p.model_only,
            examples: p.examples,
            include_gone: p.include_gone,
        }
    }
}

fn snapshot<T>(
    view: &Query<'_>,
    global: &Query<'_>,
    id: &str,
    ids: &HmacIds,
    signer: &crate::infra::crypto::keystore::ClientIdentity,
    apply: impl FnOnce(&ReadContext<'_, '_, '_>) -> Result<T, Error>,
) -> Result<T, Error> {
    let fingerprint = RiskRules::fingerprint(global, view)?;
    graph::with_snapshot(view, global, |graph| {
        Ok(
            ReadContext::new(graph, global, ids, id, &fingerprint, signer)
                .and_then(|context| apply(&context)),
        )
    })
    .map_err(rsk::snapshot_error)?
}

fn read<T>(
    engine: &Engine,
    explicit: Option<&str>,
    entity_ids: &[String],
    apply: impl FnOnce(&ReadContext<'_, '_, '_>) -> Result<T, Error>,
) -> Result<Reply<T>, CommandError> {
    read_project(
        engine,
        explicit,
        |keys, master, data_dir| {
            let signer = load_client(data_dir, master)
                .map_err(|e| super::project::command_error(e.into()))?;
            Ok((HmacIds::new(keys.id_key()), signer))
        },
        |view, global, project, (ids, signer)| {
            snapshot(view, global, project, &ids, &signer, |ctx| {
                entity::notice_reassigned_ids(
                    engine,
                    ctx.graph,
                    entity_ids.iter().map(String::as_str),
                    ctx.ids,
                    ctx.project,
                    || Ok(ctx.signer),
                )
                .map_err(rsk::snapshot_error)?;
                apply(ctx)
            })
        },
    )
}

fn read_project<T, Prepared>(
    engine: &Engine,
    explicit: Option<&str>,
    prepare: impl FnOnce(&ProjectKeys, &MasterKey, &Path) -> Result<Prepared, CommandError>,
    apply: impl FnOnce(&Query<'_>, &Query<'_>, &str, Prepared) -> Result<T, Error>,
) -> Result<Reply<T>, CommandError> {
    if !super::human_entry(engine.via) && engine.mcp_access.is_none() {
        return Err(CommandError::new(
            ErrorCode::Denied,
            "此入口未开放风险发现原值",
        ));
    }
    let loc = engine.locations()?;
    if !crate::runtime::data_present(&loc.data_dir.path) {
        engine.runtime()?;
    }
    let (master, global) = super::search::open_registry(engine, &loc, CommandError::from)?;
    let project = project::search_current(&global, explicit)
        .map_err(super::project::command_error)?
        .id;
    engine.check_mcp_project(explicit, &project)?;
    let (db, keys) = super::search::open_upgraded(
        engine,
        &project,
        super::search::upgrades_on_read(engine),
        || {
            project::open_project_db_inspect_with_keys(&master, &loc.data_dir.path, &project)
                .map_err(super::project::command_error)
        },
        |(db, _)| db,
    )?;
    let modules = modules::project_db_modules(&DbKind::Project {
        project_id: project.clone(),
    });
    let status = db.migration_status(&modules).map_err(|e| error(e.into()))?;
    if let Some(problem) = super::search::project_version_problem(&status, &project) {
        return Err(problem);
    }
    let prepared = prepare(&keys, &master, &loc.data_dir.path)?;
    let result = global
        .read(|g| Ok(db.read(|v| Ok(apply(v, g, &project, prepared)))))
        .map_err(|e| error(e.into()))?
        .map_err(|e| error(e.into()))?;
    if !project::search_readable(&global, &project).map_err(super::project::command_error)? {
        return Err(error(Error::Busy));
    }
    result.map(Reply::ok).map_err(error)
}

fn normalized(context: &ReadContext<'_, '_, '_>, mut filter: Filter) -> Result<Filter, Error> {
    if let Some(id) = filter.doc.as_mut() {
        *id = context.document_id(id)?;
    }
    if let Some(id) = filter.entity.as_mut() {
        *id = context.canonical_entity(id)?;
    }
    filter.normalize();
    Ok(filter)
}

/// 覆盖里要看抽取段与沙箱的几样，和据此列出的缘由。清单、统计与导出都经这里。
fn complete(
    engine: &Engine,
    ctx: &ReadContext<'_, '_, '_>,
    coverage: &mut FindingCoverage,
) -> Result<(), Error> {
    let waiting = coverage.waiting_upstream.unwrap_or(0);
    let next = advise_reextract(engine, ctx.view(), ctx.global, ctx.project, waiting);
    coverage.reextract_first = next.first;
    coverage.reextracting = next.running;
    coverage.upstream_failed = next.failed;
    if coverage.unfinished.is_some() {
        let blocked = super::pipeline::sandbox_blocked(ctx.view())?;
        coverage.unfinished_sandbox = (blocked != 0).then_some(blocked);
    }
    coverage.caveats = Some(coverage.caveats());
    Ok(())
}

fn list(engine: &Engine, p: FindingListParams) -> Result<Reply<FindingList>, CommandError> {
    validate_scope(p.doc.as_deref(), p.entity.as_deref())?;
    let limit = entity::page_limit(p.limit)?;
    read(engine, p.project.as_deref(), p.entity.as_slice(), |ctx| {
        let mut list = ctx.list(
            &normalized(ctx, Filter::from(&p))?,
            p.sort,
            limit,
            p.cursor.as_deref(),
            super::human_entry(engine.via),
        )?;
        if let Some(coverage) = &mut list.coverage {
            complete(engine, ctx, coverage)?;
        }
        Ok(list)
    })
}

fn stats(engine: &Engine, p: FindingStatsParams) -> Result<Reply<FindingStats>, CommandError> {
    validate_scope(p.doc.as_deref(), p.entity.as_deref())?;
    read(engine, p.project.as_deref(), p.entity.as_slice(), |ctx| {
        let mut stats = ctx.stats(&normalized(
            ctx,
            Filter {
                doc: p.doc.clone(),
                entity: p.entity.clone(),
                include_gone: p.include_gone,
                ..Filter::default()
            },
        )?)?;
        complete(engine, ctx, &mut stats.coverage)?;
        Ok(stats)
    })
}

fn show(engine: &Engine, p: FindingShowParams) -> Result<Reply<FindingShow>, CommandError> {
    check_id(&p.id)?;
    let limit = entity::page_limit(p.limit)?;
    read(engine, p.project.as_deref(), &[], |ctx| {
        ctx.show(
            &p.id,
            limit,
            p.cursor.as_deref(),
            super::human_entry(engine.via),
        )
    })
}

fn marks(engine: &Engine, p: FindingMarksParams) -> Result<Reply<FindingMarks>, CommandError> {
    let document = !p.doc.is_empty();
    if document == !p.entity.is_empty() || p.doc.len().max(p.entity.len()) > 500 {
        return Err(CommandError::usage("请给一至 500 个资料 ID 或实体 ID"));
    }
    let ids = if document { &p.doc } else { &p.entity };
    if document {
        return read_project(
            engine,
            p.project.as_deref(),
            |_, _, _| Ok(()),
            |view, _, _, ()| ReadContext::marks(view, ids, true),
        );
    }
    read(engine, p.project.as_deref(), ids, |ctx| {
        let canonical = ids
            .iter()
            .map(|id| ctx.canonical_entity(id))
            .collect::<Result<Vec<_>, _>>()?;
        let mut marks = ctx.entity_marks(&canonical)?;
        for (mark, requested) in marks.items.iter_mut().zip(ids) {
            mark.id.clone_from(requested);
        }
        Ok(marks)
    })
}

fn decide(
    engine: &Engine,
    p: FindingDecideParams,
) -> Result<Reply<FindingDecideResult>, CommandError> {
    let runtime = engine.runtime()?;
    let env = runtime.project_env();
    let _lock = project::LifecycleLock::acquire(env.data_dir, Duration::from_secs(30))
        .map_err(super::project::command_error)?;
    let project = project::current(&runtime.global, p.project.as_deref())
        .map_err(super::project::command_error)?;
    let session =
        project::open_session_for_write_as(&env, &project.record.id, AuditAction::FindingDecision)
            .map_err(super::project::command_error)?;
    rsk::decide(&session, &runtime.client, p)
        .map(Reply::ok)
        .map_err(error)
}

fn run(engine: &Engine, p: FindingRunParams) -> Result<Reply<FindingRun>, CommandError> {
    let runtime = engine.runtime()?;
    let env = runtime.project_env();
    let lock = project::LifecycleLock::acquire(env.data_dir, Duration::from_secs(30))
        .map_err(super::project::command_error)?;
    let project = project::current(&runtime.global, p.project.as_deref())
        .map_err(super::project::command_error)?;
    let session =
        project::open_session_for_write_as(&env, &project.record.id, AuditAction::RiskAnalyze)
            .map_err(super::project::command_error)?;
    let mode = if p.all {
        RiskRunMode::All
    } else if p.stale {
        RiskRunMode::Stale
    } else if p.retry_failed {
        RiskRunMode::RetryFailed
    } else {
        RiskRunMode::Incremental
    };
    let interrupt = engine.interrupt();
    rsk::run(
        &session,
        &runtime.global,
        &runtime.client,
        RunOptions {
            mode,
            budget: p.budget_secs.map(Duration::from_secs),
            interrupt: interrupt.as_deref(),
            yield_now: &|| engine.pipeline_should_yield(),
            pipeline_batch_size: None,
            loaded: None,
        },
        lock,
    )
    .map(|outcome| {
        let waiting = outcome.summary.waiting_upstream.unwrap_or(0);
        let mut summary = outcome.summary;
        // 分析已经写好，提示取不到不算失败。
        let next = runtime
            .global
            .read(|global| {
                Ok(session.db.read(|view| {
                    let next = advise_reextract(engine, view, global, &session.id, waiting);
                    Ok((next, super::pipeline::sandbox_blocked(view)?))
                }))
            })
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        let (next, blocked) = next;
        summary.unfinished_sandbox = summary.unfinished.and((blocked != 0).then_some(blocked));
        summary.reextract_first = next.first;
        summary.reextracting = next.running;
        summary.upstream_failed = next.failed;
        summary.caveats = Some(run_caveats(&summary));
        Reply::ok(summary)
    })
    .map_err(error)
}

/// `finding run` 的回执没有风险段的状态：没追平而别的缘由都不是的，就是没算完。归档项目不能运行。
fn run_caveats(run: &FindingRun) -> Vec<FindingCaveat> {
    FindingCaveat::of(CaveatBasis {
        archived: false,
        risk: if run.caught_up {
            RiskCoverage::Current
        } else {
            RiskCoverage::Pending
        },
        unfinished: run.unfinished.is_some(),
        cleaning: run.cleaning,
        sandbox: run.unfinished_sandbox.is_some(),
        reextract: run.reextract_first.is_some() || run.reextracting.is_some(),
        rules_changed: run.rules_changed.is_some(),
        blocked: run.upstream_failed.is_some(),
        failed: run.failed != 0,
        not_read: run.not_read.as_ref(),
        partly: run.unpublished.is_some() || run.ocr_skipped.is_some() || run.partly_read.is_some(),
    })
}

/// 发现还不全时先做什么。
#[derive(Default)]
struct NextStep {
    /// 要先重抽的份数（规则变过的）。
    first: Option<u64>,
    /// 正在重抽的份数。
    running: Option<u64>,
    /// 在等的资料里，上游有失败的。
    failed: Option<UpstreamFailed>,
}

/// 发现不全可能是因为资料值得重抽，在结果后面提示，并给出份数。
/// 算不出来时不提示，不影响命令本身的结果。归档项目什么都不能做，不提。
fn advise_reextract(
    engine: &Engine,
    view: &Query<'_>,
    global: &Query<'_>,
    project: &str,
    waiting_risk: u64,
) -> NextStep {
    if project::archived_in(global, project).unwrap_or(false) {
        return NextStep::default();
    }
    let failed = if waiting_risk == 0 {
        None
    } else {
        super::pipeline::upstream_failed(view).unwrap_or_default()
    };
    let Ok(Some(hint)) = super::pipeline::reextract(view, global, waiting_risk) else {
        return NextStep {
            failed,
            ..NextStep::default()
        };
    };
    super::pipeline::advise_reextract(engine, project, &hint);
    NextStep {
        first: (hint.rules_changed != 0).then_some(hint.rules_changed),
        running: (hint.reextracting != 0).then_some(hint.reextracting),
        failed,
    }
}

fn export(
    engine: &Engine,
    p: FindingExportParams,
) -> Result<Reply<FindingExportResult>, CommandError> {
    let started = Instant::now();
    let runtime = engine.runtime()?;
    let env = runtime.project_env();
    let _lock = project::LifecycleLock::acquire(env.data_dir, Duration::from_secs(30))
        .map_err(super::project::command_error)?;
    let selected = project::current(&runtime.global, p.project.as_deref())
        .map_err(super::project::command_error)?;
    let session = project::open_session_for_read(&env, &selected.record.id)
        .map_err(super::project::command_error)?;
    if p.rows == FindingExportRows::Evidence {
        // 多行共用读快照并反复执行定位查询，保留这一批的预编译语句。
        session.db.set_statement_cache_capacity(96);
        session.db.set_reader_page_cache_kib(8 * 1024);
    }
    let ids = HmacIds::new(session.keys.id_key());
    let proof = split_confirmation::take(
        engine,
        &session.id,
        &ids,
        p.current,
        p.current_confirmation.as_deref(),
    );
    let mut confirmation_rejection = proof.as_ref().err().copied();
    let expired = split_confirmation::Rejection::Expired;
    let renewing = confirmation_rejection == Some(expired) && engine.via == Via::Gui && p.current;
    let proof = if renewing { Ok(None) } else { proof };
    let prepared = proof
        .map_err(split_confirmation::Rejection::error)
        .and_then(|proof| {
            if renewing {
                validate_export(&p).map_err(|_| expired.error())?;
            } else if proof.is_some() {
                validate_export(&p)?;
            }
            let path = std::path::absolute(Path::new(&p.out)).map_err(|_| error(Error::Usage))?;
            Ok((proof, path))
        });
    let mut created = false;
    let mut split_notice = None;
    let mut confirmed = false;
    let mut coverage = None;
    let rows = match &prepared {
        Err(error) => Ok(Err(error.clone())),
        Ok((proof, path)) => runtime
            .global
            .read(|g| {
                Ok(session.db.read(|v| {
                    Ok(snapshot(v, g, &session.id, &ids, &runtime.client, |ctx| {
                        let split = p
                            .entity
                            .as_deref()
                            .map(|id| {
                                ctx.graph
                                    .split_id(id, ctx.ids, ctx.project, || Ok(ctx.signer))
                                    .map_err(rsk::snapshot_error)
                            })
                            .transpose()?
                            .flatten();
                        let request = if let Some(split) = &split
                            && split.can_confirm_current()
                        {
                            match export_confirmation(&p, path, split) {
                                Ok(request) => Some(request),
                                Err(error) => return Ok(Err(error)),
                            }
                        } else {
                            None
                        };
                        if let Some(split) = &split
                            && (renewing || (!split.permits(p.current) && proof.is_none()))
                        {
                            let confirmation = match request
                                .as_ref()
                                .map(|request| request.issue(engine, &session.id, &ids, started))
                                .transpose()
                            {
                                Ok(confirmation) => confirmation,
                                Err(error) => return Ok(Err(error)),
                            };
                            let error = match (renewing, confirmation) {
                                (true, Some(confirmation)) => {
                                    entity::expired_split_confirmation(split.clone(), confirmation)
                                }
                                (true, None) => expired.error(),
                                (false, confirmation) => {
                                    entity::split_request_error(split.clone(), confirmation)
                                }
                            };
                            return Ok(Err(error));
                        }
                        if renewing {
                            return Ok(Err(expired.error()));
                        }
                        if let Some(proof) = proof {
                            match proof.verify(&ids, request.as_ref()) {
                                Ok(()) => confirmed = true,
                                Err(reason) => {
                                    confirmation_rejection = Some(reason);
                                    return Ok(Err(reason.error()));
                                }
                            }
                        }
                        split_notice = split;
                        let filter = normalized(ctx, Filter::from(&p))?;
                        let file = clairmap_platform::create_private_file_best_effort(path)
                            .map_err(|e| {
                                if e.is_already_exists() {
                                    Error::Busy
                                } else {
                                    Error::Usage
                                }
                            })?;
                        created = true;
                        let mut writer = BufWriter::new(file);
                        let count = rsk::write_export(ctx, &filter, &p, &mut writer)?;
                        let mut now = ctx.coverage()?;
                        complete(engine, ctx, &mut now)?;
                        coverage = Some(now);
                        writer
                            .flush()
                            .and_then(|()| writer.get_ref().sync_all())
                            .map_err(|_| Error::Internal)?;
                        Ok(Ok(count))
                    }))
                }))
            })
            .map_err(Error::from)
            .and_then(|r| r.map_err(Error::from))
            .and_then(|r| r),
    };
    let mut detail = AuditDetail::new()
        .label("scope", "findings")
        .label(
            "format",
            if p.format == FindingExportFormat::Csv {
                "csv"
            } else {
                "json"
            },
        )
        .label(
            "rows",
            if p.rows == FindingExportRows::Finding {
                "finding"
            } else {
                "evidence"
            },
        )
        .flag("with_values", !p.without_values)
        .counts(
            "filters",
            &[
                ("type", p.finding_type.len()),
                ("severity", p.severity.len()),
                ("band", p.band.len()),
                ("state", p.state.len()),
                ("doc", usize::from(p.doc.is_some())),
                ("entity", usize::from(p.entity.is_some())),
                ("rule", usize::from(p.rule.is_some())),
                ("model_only", usize::from(p.model_only)),
                (
                    "examples",
                    usize::from(p.examples != FindingExamples::Include),
                ),
                ("include_gone", usize::from(p.include_gone)),
            ],
        );
    if let Some(reason) = confirmation_rejection {
        detail = reason.audit(detail);
    }
    if confirmed {
        detail = detail
            .flag("confirmed_current_side", true)
            .label("confirmation_result", "verified");
    }
    let outcome = match &rows {
        Ok(Ok(count)) => {
            detail = detail.count("items", *count);
            Outcome::Success
        }
        Ok(Err(error)) => {
            let class = match error.code {
                ErrorCode::EntityIdSplit => "entity_id_split",
                ErrorCode::Usage => "usage",
                _ => "export_confirmation",
            };
            detail = detail.label("error_class", class);
            Outcome::Failure
        }
        Err(e) => {
            detail = detail.label("error_class", crate::infra::db::OpError::error_class(e));
            Outcome::Failure
        }
    };
    let audit = session.db.record_event(
        OpSpec::new(AuditAction::Export, engine.via)
            .target(&session.id)
            .detail(detail),
        outcome,
    );
    let result = audit.map_err(Error::from).and(rows);
    if result.is_err()
        && created
        && let Ok((_, path)) = prepared
    {
        std::fs::remove_file(path).map_err(|_| error(Error::Internal))?;
    }
    let items = result.map_err(|err| {
        if matches!(err, Error::Busy) && !created {
            CommandError::new(ErrorCode::Conflict, "导出目标已存在或库正忙")
        } else {
            error(err)
        }
    })??;
    if let Some(split) = &split_notice {
        engine.push_advice(entity::split_notice(split, &session.id));
    }
    let coverage = coverage.ok_or_else(|| error(Error::Internal))?;
    Ok(Reply::ok(FindingExportResult {
        items,
        format: p.format,
        rows: p.rows,
        with_values: !p.without_values,
        risk: Some(coverage.risk),
        unfinished: coverage.unfinished,
        unfinished_sandbox: coverage.unfinished_sandbox,
        cleaning: coverage.cleaning,
        caveats: coverage.caveats,
        unpublished: coverage.unpublished,
        ocr_skipped: coverage.ocr_skipped,
        partly_read: coverage.partly_read,
        not_read: coverage.not_read,
    }))
}

fn export_confirmation(
    params: &FindingExportParams,
    path: &Path,
    split: &resolve::SplitId,
) -> Result<split_confirmation::Request, CommandError> {
    let mut scope = serde_json::to_value(params).map_err(|_| split_confirmation::unavailable())?;
    let fields = scope.as_object_mut().expect("导出参数是对象");
    for field in ["project", "current", split_confirmation::FIELD, "out"] {
        fields.remove(field);
    }
    let path = serde_json::to_value(path).map_err(|_| split_confirmation::unavailable())?;
    Ok(split_confirmation::Request::export(
        split,
        serde_json::json!([path, scope]),
    ))
}

#[cfg(any(test, feature = "test-support"))]
fn sample_finding(engine: &Engine) -> String {
    let runtime = engine.runtime().expect("初始化示例项目");
    let env = runtime.project_env();
    let project = project::current(&runtime.global, None).expect("示例项目");
    let session = project::open_session_for_read(&env, &project.record.id).expect("示例项目库");
    rsk::seed_sample(&session).expect("写入示例发现")
}

#[cfg(not(any(test, feature = "test-support")))]
fn sample_finding(_engine: &Engine) -> String {
    String::new()
}
