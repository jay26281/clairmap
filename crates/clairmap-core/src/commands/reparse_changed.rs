//! 旧读法名单、一次确认和流水线接续。
pub(super) mod status;

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::audit::AuditAction;
use clairmap_contracts::cli::{ErrorCode, ErrorInfo};
use clairmap_contracts::pipeline::PipelineUntil;
use clairmap_contracts::registered::HeldDocument;
use clairmap_contracts::reparse_changed::*;
use sha2::{Digest, Sha256};

use super::ingest::{read_session, write_session};
use super::pipeline::{self, Followup};
use super::registered::{self, OcrReady};
use super::{ArgSpec, CommandError, CommandSpec, Effect, Example, PROJECT_ARG, Reply, Scope};
use crate::Engine;
use crate::infra::db::{AuditDetail, OpSpec, Query, SqlError, WriteError};
use crate::infra::jobs::{self, TaskState};
use crate::modules::llm::run::{ReparseModels, reparse_models};
use crate::modules::parse::{self, reading_revision as reading};
use crate::modules::resolve::{self, Current, People, Recovery, Redo};
use crate::modules::{extract, ingest};
use crate::runtime::Runtime;

const ARGS: &[ArgSpec] = &[
    PROJECT_ARG,
    ArgSpec::flag("preview", "只列名单和待补登项"),
    ArgSpec::flag(
        "include_registered",
        "包括人工处理过的资料，须确认这一组的名单",
    ),
    ArgSpec::option("registered_confirmation", "代号", "人工登记组名单代号"),
    ArgSpec::option("limit", "份数", "每组一页的条数，缺省 50，上限 1000").integer(),
    ArgSpec::option("offset", "条数", "每组跳过的条数").integer(),
    ArgSpec::flag("enqueue_only", "登记任务，交由后台继续"),
    ArgSpec::option("dismiss_registration", "标识", "划掉一项失效的登记"),
];

pub(super) fn spec() -> CommandSpec {
    CommandSpec::engine(
        "doc.reparse-changed",
        "重新解析本版读法变了的资料，再按新规则重抽",
        run,
    )
    .args(ARGS)
    .examples(&[
        Example { note: "查看两组资料和待补登名单", command: "clairmap doc reparse-changed --preview" },
        Example { note: "重读普通组，再按新规则重抽", command: "clairmap doc reparse-changed" },
    ])
    .effect(Effect::Write)
    .scope(Scope::Project)
    .audit(pipeline::ACTIONS)
    .needs_state()
    .sample(|_, _| serde_json::json!({"dismiss_registration": "0190aaaa-0000-7000-8000-000000000021:ent_11111111111111111111111111111111"}))
}

type Candidates = BTreeMap<String, (reading::Candidate, ReparseState, Option<String>, bool)>;

struct Plan {
    candidates: Candidates,
    people: People,
    registered: BTreeSet<String>,
    runnable: BTreeSet<String>,
}

impl Plan {
    fn read(view: &Query<'_>, ocr: OcrReady, model: ReparseModels) -> Result<Self, SqlError> {
        Self::read_unless(view, ocr, model, &|| false)?.ok_or_else(|| SqlError::row_shape(0))
    }

    fn read_unless(
        view: &Query<'_>,
        ocr: OcrReady,
        model: ReparseModels,
        stop: &dyn Fn() -> bool,
    ) -> Result<Option<Self>, SqlError> {
        let Some(mut expired) = reading::expired_unless(view, None, stop)? else {
            return Ok(None);
        };
        for gone in ingest::gone_among(view, expired.keys())? {
            expired.remove(&gone);
        }
        let ids = expired.keys().cloned().collect();
        let people = People::read(view, &ids, Current::Parsed)?;
        let mut candidates = BTreeMap::new();
        let mut registered = BTreeSet::new();
        let mut runnable = BTreeSet::new();
        let affected = people.affected_documents();
        for (id, candidate) in expired {
            if stop() {
                return Ok(None);
            }
            let latest = jobs::latest_task(view, &id)?;
            let (header, model_only) = extract::changed_reading_model_sources(view, &id)?;
            let state = match latest.as_ref().map(|task| task.state) {
                Some(TaskState::Queued | TaskState::Running) => ReparseState::Queued,
                Some(TaskState::Blocked) => ReparseState::PasswordRequired,
                Some(TaskState::Held) => ReparseState::Held,
                Some(TaskState::Failed | TaskState::Unsupported) => ReparseState::Failed,
                _ if candidate.ocr && ocr == OcrReady::Disabled => ReparseState::OcrDisabled,
                _ if candidate.ocr && ocr == OcrReady::NoModel => ReparseState::OcrModelMissing,
                _ if header => ReparseState::ModelHeader,
                _ if model_only && !model_for(view, &id, model)? => ReparseState::ModelUnavailable,
                _ if affected.contains(id.as_str()) => {
                    registered.insert(id.clone());
                    ReparseState::Registered
                }
                _ => {
                    runnable.insert(id.clone());
                    ReparseState::Eligible
                }
            };
            let failure = latest
                .and_then(|task| task.error_class)
                .map(jobs::reason_key)
                .map(str::to_owned);
            candidates.insert(id, (candidate, state, failure, model_only));
        }
        Ok(Some(Self {
            candidates,
            people,
            registered,
            runnable,
        }))
    }

    fn impacts(&self, view: &Query<'_>, ocr: OcrReady) -> Result<Vec<resolve::Impact>, SqlError> {
        self.people.forecast(
            view,
            &Redo {
                documents: &self.registered,
                read_as: None,
                ocr_ready: ocr == OcrReady::Ready,
            },
        )
    }

    fn code(&self, project: &str, ocr: OcrReady, model: ReparseModels) -> String {
        let mut digest = Sha256::new();
        digest.update(project.as_bytes());
        digest.update([
            match ocr {
                OcrReady::Ready => 0,
                OcrReady::Disabled => 1,
                OcrReady::NoModel => 2,
            },
            u8::from(model.note),
            u8::from(model.block),
        ]);
        for id in &self.registered {
            let entry = &self.candidates[id].0;
            digest.update(id.as_bytes());
            digest.update(entry.generation.to_be_bytes());
            digest.update(entry.target.to_be_bytes());
        }
        for part in self.people.changed_reading_fingerprint(&self.registered) {
            digest.update(part.as_bytes());
            digest.update([0]);
        }
        crate::infra::db::hex_lower(&digest.finalize()[..8])
    }

    fn counts(&self, people: u64, losses: u64, model_followup: u64) -> ReparseChangedCounts {
        let mut counts = ReparseChangedCounts {
            eligible: self.runnable.len() as u64,
            with_registered: ReparseGroup {
                documents: self.registered.len() as u64,
                people,
            },
            without_registered: ReparseGroup {
                documents: self.runnable.len() as u64,
                people: 0,
            },
            lost_registrations: losses,
            model_followup,
            ..Default::default()
        };
        for (candidate, state, _, _) in self.candidates.values() {
            for reason in &candidate.reasons {
                *counts.by_reason.entry(*reason).or_default() += 1;
            }
            match state {
                ReparseState::Queued => counts.queued += 1,
                ReparseState::Failed => counts.failed += 1,
                ReparseState::Eligible | ReparseState::Registered => {}
                _ => counts.excluded += 1,
            }
        }
        counts
    }

    fn output(
        &self,
        view: &Query<'_>,
        runtime: &Runtime,
        project: &str,
        ocr: OcrReady,
        model: ReparseModels,
        page: Page,
    ) -> Result<ReparseChanged, SqlError> {
        let impacts = self.impacts(view, ocr)?;
        let people = (impacts.len() + self.people.loose(&self.registered).len()) as u64;
        let registered = self
            .registered
            .iter()
            .skip(page.offset as usize)
            .take(page.limit as usize)
            .map(|id| {
                let only = BTreeSet::from([id.clone()]);
                let entities = impacts
                    .iter()
                    .filter(|impact| impact.documents.contains(id))
                    .map(|impact| registered::shown(impact.clone(), ocr, Vec::new()))
                    .collect();
                Ok(HeldDocument {
                    document_id: id.clone(),
                    name: ingest::pipeline_file_name(view, id)?,
                    read_as: None,
                    entities,
                    selections: self
                        .people
                        .loose(&only)
                        .into_iter()
                        .map(registered::selected)
                        .collect(),
                    confirmation: None,
                    omitted: 0,
                })
            })
            .collect::<Result<_, SqlError>>()?;
        let documents = self
            .candidates
            .iter()
            .filter(|(_, (_, state, _, _))| *state != ReparseState::Registered)
            .skip(page.offset as usize)
            .take(page.limit as usize)
            .map(|(id, (candidate, state, failure_reason, model_only))| {
                item(
                    view,
                    id,
                    project,
                    candidate.reasons.clone(),
                    *state,
                    failure_reason.clone(),
                    *model_only,
                )
            })
            .collect::<Result<_, _>>()?;
        let losses = receipts(view, runtime, project)?;
        let model_followup = reading::model_followups(view)?;
        Ok(ReparseChanged {
            project: project.to_owned(),
            summary: self.counts(people, losses.len() as u64, model_followup.len() as u64),
            documents,
            completed: Vec::new(),
            model_followup: model_followup
                .into_iter()
                .skip(page.offset as usize)
                .take(page.limit as usize)
                .map(|id| {
                    item(
                        view,
                        &id,
                        project,
                        Vec::new(),
                        ReparseState::Reparsed,
                        None,
                        true,
                    )
                })
                .collect::<Result<_, _>>()?,
            registered_loss: None,
            registered,
            confirmation: (!self.registered.is_empty()).then(|| self.code(project, ocr, model)),
            lost_registrations: losses
                .into_iter()
                .skip(page.offset as usize)
                .take(page.limit as usize)
                .collect(),
            offset: page.offset,
            limit: page.limit,
            reparsed: 0,
            reextracted: 0,
        })
    }
}

fn model_for(view: &Query<'_>, document: &str, model: ReparseModels) -> Result<bool, SqlError> {
    Ok(
        if ingest::document_origin(view, document)? == Some(ingest::DocumentOrigin::Note) {
            model.note
        } else {
            model.block
        },
    )
}

#[derive(Clone, Copy)]
struct Page {
    offset: u32,
    limit: u32,
}

fn item(
    view: &Query<'_>,
    id: &str,
    project: &str,
    reasons: Vec<ReparseReason>,
    state: ReparseState,
    failure_reason: Option<String>,
    model: bool,
) -> Result<ReparseChangedDocument, SqlError> {
    let next = match state {
        ReparseState::PasswordRequired => {
            Some(format!("clairmap password add --project {project}"))
        }
        ReparseState::Held => Some(format!(
            "clairmap parse run --resume-held --project {project}"
        )),
        ReparseState::Failed => Some(format!("clairmap doc reparse {id} --project {project}")),
        ReparseState::OcrDisabled => Some("打开文字识别，再刷新名单".into()),
        ReparseState::OcrModelMissing => Some("安装可用的文字识别模型，再刷新名单".into()),
        ReparseState::ModelHeader => Some(
            "这份资料用模型认过表头。先保留旧结果，等批量重新解析能够保留模型表头后再做".into(),
        ),
        ReparseState::ModelUnavailable => {
            Some("先配置并测试可用的本机或自托管模型，再刷新名单".into())
        }
        _ if model => Some(format!(
            "clairmap llm run --document {id} --project {project}"
        )),
        _ => None,
    };
    Ok(ReparseChangedDocument {
        document_id: id.into(),
        name: ingest::pipeline_file_name(view, id)?,
        reasons,
        state,
        failure_reason,
        next,
    })
}

fn receipts(
    view: &Query<'_>,
    runtime: &Runtime,
    project: &str,
) -> Result<Vec<ReparseRegistration>, SqlError> {
    let losses = reading::losses(view, None)?;
    if losses.is_empty() {
        return Ok(Vec::new());
    }
    let recoveries = resolve::recoveries(
        view,
        project,
        &runtime.client,
        losses.iter().map(|(_, _, id)| id),
    )
    .map_err(registered::decision_sql)?;
    let mut out = Vec::new();
    for (receipt_id, document_id, registration_id) in losses {
        let recovery = &recoveries[&registration_id];
        if matches!(recovery, Recovery::Automatic | Recovery::Reextract { .. }) {
            continue;
        }
        if let Recovery::Register { mention, .. } = recovery
            && resolve::replacement_registered(view, &registration_id, mention)?
        {
            continue;
        }
        let name = resolve::described(view, &registration_id)
            .ok()
            .and_then(|impact| impact.name);
        out.push(ReparseRegistration {
            receipt_id,
            document_id,
            registration_id,
            name,
            next: registered::next_step(recovery),
        });
    }
    Ok(out)
}

pub(super) fn summary(
    view: &Query<'_>,
    ocr: OcrReady,
    model: ReparseModels,
) -> Result<Option<ReparseChangedSummary>, SqlError> {
    summary_before(
        view,
        ocr,
        model,
        None,
        &std::sync::atomic::AtomicBool::new(false),
    )
}

fn summary_before(
    view: &Query<'_>,
    ocr: OcrReady,
    model: ReparseModels,
    deadline: Option<std::time::Instant>,
    cut: &std::sync::atomic::AtomicBool,
) -> Result<Option<ReparseChangedSummary>, SqlError> {
    let stop = || {
        if deadline.is_some_and(|end| std::time::Instant::now() >= end) {
            cut.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        cut.load(std::sync::atomic::Ordering::Relaxed)
    };
    let Some(plan) = Plan::read_unless(view, ocr, model, &stop)? else {
        return Ok(None);
    };
    let losses = reading::losses(view, None)?.len() as u64;
    let model_followup = reading::model_followups(view)?.len() as u64;
    if plan.candidates.is_empty() && losses == 0 && model_followup == 0 {
        return Ok(None);
    }
    if stop() {
        return Ok(None);
    }
    let people = plan.people.affected_count(&plan.registered);
    Ok(Some(ReparseChangedSummary {
        checking: false,
        counts: Some(plan.counts(people as u64, losses, model_followup)),
    }))
}

fn run(
    engine: &Engine,
    params: ReparseChangedParams,
) -> Result<Reply<ReparseChanged>, CommandError> {
    if params.registered_confirmation.is_some() && (!params.include_registered || params.preview) {
        return Err(CommandError::usage(
            "名单代号要和 --include-registered 一起用于实际执行",
        ));
    }
    if params.dismiss_registration.is_some()
        && (params.preview || params.include_registered || params.enqueue_only)
    {
        return Err(CommandError::usage("--dismiss-registration 单独使用"));
    }
    let page = Page {
        offset: params.offset.unwrap_or(0),
        limit: params.limit.unwrap_or(50).clamp(1, 1000),
    };
    let (runtime, session) = if params.preview {
        read_session(engine, params.project.as_deref())?
    } else {
        write_session(engine, params.project.as_deref(), AuditAction::Parse)?
    };
    let project = &session.id;
    let ocr = super::parse::ocr_ready(
        super::parse::ocr_config(engine, &runtime).enabled,
        &runtime.locations,
        !params.preview,
    );
    let model = runtime
        .global
        .read(reparse_models)
        .map_err(extract_failure)?;
    let output = |view: &Query<'_>| {
        Plan::read(view, ocr, model)?.output(view, &runtime, project, ocr, model, page)
    };
    let audit = || OpSpec::new(AuditAction::Parse, session.via).target(project.clone());
    if let Some(id) = &params.dismiss_registration {
        if !id.contains(':') {
            return Err(CommandError::usage("请使用待补登名单里的标识"));
        }
        session
            .db
            .write(audit(), |tx| reading::dismiss(tx, id))
            .map_err(write_failure)?;
        return session
            .db
            .read(output)
            .map(Reply::ok)
            .map_err(extract_failure);
    }
    if params.preview {
        return session
            .db
            .read(output)
            .map(Reply::ok)
            .map_err(extract_failure);
    }
    let options = super::extract::ruleset_options(&runtime)?;
    let (plan, pending, stale, started, impacts) = session
        .db
        .read(|view| {
            Ok(runtime.global.read(|global| {
                let plan = Plan::read(view, ocr, model)?;
                let pending = jobs::changed_work_pending(view)?;
                let stale = if !pending
                    && (!plan.runnable.is_empty()
                        || (params.include_registered && !plan.registered.is_empty()))
                {
                    extract::changed_reading_stale(view, global, options, plan.candidates.keys())?
                } else {
                    Vec::new()
                };
                let impacts = if params.include_registered {
                    plan.impacts(view, ocr)?
                } else {
                    Vec::new()
                };
                Ok((
                    plan,
                    pending,
                    stale,
                    i64::try_from(view.write_revision()?).unwrap_or(i64::MAX),
                    impacts,
                ))
            }))
        })
        .map_err(extract_failure)?
        .map_err(extract_failure)?;
    if params.include_registered
        && !plan.registered.is_empty()
        && params.registered_confirmation.as_deref() != Some(&plan.code(project, ocr, model))
    {
        return confirmation_needed(&session, output);
    }
    let planned =
        !plan.runnable.is_empty() || (params.include_registered && !plan.registered.is_empty());
    let mut since = None;
    if planned && !pending {
        since = session
            .db
            .write(audit(), |tx| {
                let view = tx.query_view();
                // 名单在只读快照上计算。期间有项目写入就重列，避免持写锁扫描旧块。
                if view.write_revision()?
                    != u64::try_from(started).map_err(|_| SqlError::row_shape(0))?
                {
                    return Ok(None);
                }
                let mut selected = plan.runnable.clone();
                if params.include_registered {
                    selected.extend(plan.registered.iter().cloned());
                }
                for id in &selected {
                    let (source, _, _, model_only) = &plan.candidates[id];
                    let ingest::Reparse::Queued {
                        generation,
                        reused: false,
                    } = ingest::reparse(tx, id, None)?
                    else {
                        return Err(SqlError::row_shape(0));
                    };
                    let people = plan
                        .people
                        .changed_reading_fingerprint(&BTreeSet::from([id.clone()]));
                    let registrations = impacts
                        .iter()
                        .filter(|impact| impact.documents.contains(id))
                        .flat_map(|impact| impact.registrations.iter().cloned())
                        .collect::<BTreeSet<_>>()
                        .into_iter()
                        .collect();
                    let ocr_blocks = if source.ocr {
                        reading::ocr_blocks(&tx.query_view(), id, source.generation)?.max(1)
                    } else {
                        0
                    };
                    reading::save_consent(
                        tx,
                        id,
                        source.generation,
                        &reading::Consent {
                            generation,
                            people,
                            registrations,
                            ocr_blocks,
                            model: *model_only,
                        },
                    )?;
                    jobs::tag_changed_parse(tx, id, generation)?;
                }
                for row in &stale {
                    if extract::changed_reading_still_stale(&tx.query_view(), row)? {
                        jobs::enqueue_changed_extract(tx, &row.document, true)?;
                    }
                }
                tx.set_detail(AuditDetail::new().count("requeued", selected.len() as u64));
                Ok(Some(tx.hlc_packed().saturating_sub(1)))
            })
            .map_err(write_failure)?;
        if since.is_none() {
            return confirmation_needed(&session, output);
        }
    }
    #[cfg(test)]
    if since.is_some() {
        crate::runtime::test_support::reparse_kill_checkpoint("confirmed");
    }
    if params.enqueue_only || (!pending && since.is_none()) {
        return session
            .db
            .read(output)
            .map(Reply::ok)
            .map_err(extract_failure);
    }
    let followed = pipeline::follow(
        engine,
        &runtime,
        &session,
        &Followup {
            until: PipelineUntil::Index,
            trigger: parse::Trigger::Reparse,
            no_ocr: false,
            parse_limit: None,
        },
    )?;
    let mut result = session
        .db
        .read(|view| {
            let mut result = output(view)?;
            (result.reparsed, result.reextracted) =
                jobs::changed_finished(view, since.unwrap_or(started))?;
            result.completed = plan
                .candidates
                .iter()
                .filter_map(|(id, (candidate, _, _, model_only))| {
                    match jobs::latest_task(view, id) {
                        Ok(Some(task))
                            if task.state == TaskState::Done
                                && task.generation > candidate.generation =>
                        {
                            Some(item(
                                view,
                                id,
                                project,
                                candidate.reasons.clone(),
                                ReparseState::Reparsed,
                                None,
                                *model_only,
                            ))
                        }
                        Ok(_) => None,
                        Err(error) => Some(Err(error)),
                    }
                })
                .skip(page.offset as usize)
                .take(page.limit as usize)
                .collect::<Result<_, _>>()?;
            Ok(result)
        })
        .map_err(extract_failure)?;
    result.registered_loss = followed.run.registered_loss;
    if let Some(error) = followed.parse_error {
        return Ok(Reply::failed(
            result,
            super::parse::parse_failure(error).info(),
        ));
    }
    Ok(Reply::ok(result))
}

fn confirmation_needed(
    session: &crate::modules::project::ProjectSession,
    output: impl FnOnce(&Query<'_>) -> Result<ReparseChanged, SqlError>,
) -> Result<Reply<ReparseChanged>, CommandError> {
    Ok(Reply::failed(
        session.db.read(output).map_err(extract_failure)?,
        ErrorInfo {
            code: ErrorCode::Usage,
            message: "请先查看人工登记组的名单并确认。本次名单有变时请重新确认。".into(),
            hint: None,
            advice: None,
        },
    ))
}

fn extract_failure(error: crate::infra::db::DbError) -> CommandError {
    super::extract::store_failure(error)
}

fn write_failure(error: WriteError<SqlError>) -> CommandError {
    use crate::infra::db::DbError;
    extract_failure(match error {
        WriteError::Db(error) => error,
        WriteError::Op(error) => error.into(),
        WriteError::Audit(error) | WriteError::OpAndAudit { audit: error, .. } => {
            DbError::Audit(error)
        }
    })
}
