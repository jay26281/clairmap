//! 旧读法的候选名单与流水线接续。
pub(super) mod status;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use clairmap_contracts::audit::AuditAction;
use clairmap_contracts::pipeline::PipelineUntil;
use clairmap_contracts::reparse_changed::*;

use super::ingest::{read_session, write_session};
use super::pipeline::{self, Followup};
use super::registered::OcrReady;
use super::{ArgSpec, CommandError, CommandSpec, Effect, Example, PROJECT_ARG, Reply, Scope};
use crate::Engine;
use crate::infra::db::{AuditDetail, OpSpec, Query, SqlError, WriteError};
use crate::infra::jobs::{self, TaskState};
use crate::modules::llm::run::{ReparseModels, reparse_models};
use crate::modules::parse::{self, reading_revision as reading};
use crate::modules::resolve::ReparsePeople;
use crate::modules::{extract, ingest};

const ARGS: &[ArgSpec] = &[
    PROJECT_ARG,
    ArgSpec::flag("preview", "只列本版读法更新的资料"),
    ArgSpec::option("limit", "份数", "每组一页的条数，缺省 50，上限 1000").integer(),
    ArgSpec::option("offset", "条数", "每组跳过的条数").integer(),
    ArgSpec::flag("enqueue_only", "登记任务，交由后台继续"),
];

pub(super) fn spec() -> CommandSpec {
    CommandSpec::engine(
        "doc.reparse-changed",
        "重新解析本版读法变了、未受人工决定影响的资料，再按新规则重抽",
        run,
    )
    .args(ARGS)
    .examples(&[
        Example {
            note: "查看读法更新名单",
            command: "clairmap doc reparse-changed --preview",
        },
        Example {
            note: "重读可成批处理的资料，再按新规则重抽",
            command: "clairmap doc reparse-changed",
        },
    ])
    .effect(Effect::Write)
    .scope(Scope::Project)
    .audit(pipeline::ACTIONS)
    .local_only()
    .needs_state()
    .sample(|_, _| serde_json::json!({"enqueue_only": true}))
}

struct Row {
    candidate: reading::Candidate,
    state: ReparseState,
    failure: Option<String>,
    task: Option<(u32, TaskState)>,
}

struct Plan {
    rows: BTreeMap<String, Row>,
    people: ReparsePeople,
    registered: BTreeSet<String>,
    runnable: BTreeSet<String>,
    model_followup: Vec<String>,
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
        let Some(mut expired) = reading::expired_unless(view, stop)? else {
            return Ok(None);
        };
        if !expired.is_empty() {
            for gone in ingest::gone_among(view, expired.keys())? {
                expired.remove(&gone);
            }
        }
        let ids: BTreeSet<_> = expired.keys().cloned().collect();
        let people = ReparsePeople::read(view, &ids)?;
        let latest: BTreeMap<_, _> =
            jobs::latest_tasks(view, &ids.into_iter().collect::<Vec<_>>())?
                .into_iter()
                .map(|task| (task.subject_id.clone(), task))
                .collect();
        let sources: Vec<_> = expired
            .iter()
            .map(|(id, candidate)| (id.clone(), candidate.generation))
            .collect();
        let model_sources = extract::changed_reading_model_sources(view, &sources)?;
        let mut rows = BTreeMap::new();
        let mut registered = BTreeSet::new();
        let mut runnable = BTreeSet::new();
        for (id, candidate) in expired {
            if stop() {
                return Ok(None);
            }
            let task = latest.get(&id);
            let model_evidence = model_sources.get(&id).copied().unwrap_or_default();
            let affected = people.affected(&id);
            if affected {
                registered.insert(id.clone());
            }
            let state = match task.map(|task| task.state) {
                Some(TaskState::Queued | TaskState::Running) => ReparseState::Queued,
                Some(TaskState::Blocked) => ReparseState::PasswordRequired,
                Some(TaskState::Held) => ReparseState::Held,
                Some(TaskState::Failed | TaskState::Unsupported) => ReparseState::Failed,
                _ if candidate.ocr && ocr == OcrReady::Disabled => ReparseState::OcrDisabled,
                _ if candidate.ocr && ocr == OcrReady::NoModel => ReparseState::OcrModelMissing,
                _ if model_evidence.header => ReparseState::ModelHeader,
                _ if model_evidence.body_only
                    && (!model_evidence.body_committed || !model_for(view, &id, model)?) =>
                {
                    ReparseState::ModelUnavailable
                }
                _ if affected => ReparseState::Registered,
                _ => {
                    runnable.insert(id.clone());
                    ReparseState::Eligible
                }
            };
            rows.insert(
                id,
                Row {
                    candidate,
                    state,
                    failure: task
                        .and_then(|t| t.error_class)
                        .map(jobs::reason_key)
                        .map(str::to_owned)
                        .or_else(|| {
                            (state == ReparseState::ModelUnavailable).then(|| {
                                if model_evidence.body_committed {
                                    "当前没有可用的正文抽取模型".into()
                                } else {
                                    "旧正文的模型提交记录不全，无法核对换代后的补跑".into()
                                }
                            })
                        }),
                    task: task.map(|t| (t.generation, t.state)),
                },
            );
        }
        Ok(Some(Self {
            rows,
            people,
            registered,
            runnable,
            model_followup: reading::model_followups(view)?,
        }))
    }

    fn queueable(&self, view: &Query<'_>, version: u64) -> Result<BTreeSet<String>, SqlError> {
        let mut selected = self.runnable.clone();
        if selected.is_empty() || view.write_revision()? == version {
            return Ok(selected);
        }

        // 无关的项目写入不会作废整批。只复核这次准备换代的资料，不在写锁里重扫旧块。
        for gone in ingest::gone_among(view, selected.iter())? {
            selected.remove(&gone);
        }
        let ids: Vec<_> = selected.iter().cloned().collect();
        let latest: BTreeMap<_, _> = jobs::latest_tasks(view, &ids)?
            .into_iter()
            .map(|task| (task.subject_id, (task.generation, task.state)))
            .collect();
        let people = ReparsePeople::read(view, &selected)?;
        selected.retain(|id| self.rows[id].task == latest.get(id).copied() && !people.affected(id));
        Ok(selected)
    }

    fn counts(&self) -> ReparseChangedCounts {
        let (people, minor_only) = self.people.counts();
        let eligible = self.runnable.len() as u64;
        let mut counts = ReparseChangedCounts {
            eligible,
            with_registered: ReparseGroup {
                documents: self.registered.len() as u64,
                people,
            },
            without_registered: ReparseGroup {
                documents: eligible,
                people: 0,
            },
            minor_only,
            model_followup: self.model_followup.len() as u64,
            ..Default::default()
        };
        for (id, row) in &self.rows {
            for reason in &row.candidate.reasons {
                *counts.by_reason.entry(*reason).or_default() += 1;
            }
            if self.registered.contains(id) {
                continue;
            }
            match row.state {
                ReparseState::Queued
                    if row
                        .task
                        .is_some_and(|(_, state)| state == TaskState::Running) =>
                {
                    counts.running += 1
                }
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
        project: &str,
        offset: u32,
        limit: u32,
    ) -> Result<ReparseChanged, SqlError> {
        let page = |registered| {
            self.rows
                .iter()
                .filter(move |(id, _)| self.registered.contains(*id) == registered)
                .skip(offset as usize)
                .take(limit as usize)
        };
        let item = |id: &str, row: &Row| {
            let mut item = document(view, project, id, row.state, row.candidate.reasons.clone())?;
            item.failure_reason.clone_from(&row.failure);
            if self.registered.contains(id) {
                item.people = Some(self.people.count_affected(id) as u64);
            }
            Ok(item)
        };
        Ok(ReparseChanged {
            project: project.to_owned(),
            summary: self.counts(),
            documents: page(false)
                .map(|(id, row)| item(id, row))
                .collect::<Result<_, SqlError>>()?,
            registered: page(true)
                .map(|(id, row)| item(id, row))
                .collect::<Result<_, SqlError>>()?,
            registered_guidance: (!self.registered.is_empty())
                .then(|| REGISTERED_REPARSE_GUIDANCE.to_owned()),
            completed: Vec::new(),
            model_followup: self
                .model_followup
                .iter()
                .skip(offset as usize)
                .take(limit as usize)
                .map(|id| {
                    let mut item = document(view, project, id, ReparseState::Reparsed, Vec::new())?;
                    let task = match ingest::document_origin(view, id)? {
                        Some(ingest::DocumentOrigin::Note) => "note_extract",
                        _ => "block_extract",
                    };
                    item.next = Some(format!(
                        "clairmap llm run --document {id} --task {task} --project {project}"
                    ));
                    Ok(item)
                })
                .collect::<Result<_, SqlError>>()?,
            offset,
            limit,
            reparsed: 0,
            reextracted: 0,
            registered_reextract_pending: 0,
            registered_loss: None,
        })
    }
}

fn model_for(view: &Query<'_>, document: &str, model: ReparseModels) -> Result<bool, SqlError> {
    if model.note == model.block {
        return Ok(model.note);
    }
    Ok(
        if ingest::document_origin(view, document)? == Some(ingest::DocumentOrigin::Note) {
            model.note
        } else {
            model.block
        },
    )
}

fn document(
    view: &Query<'_>,
    project: &str,
    id: &str,
    state: ReparseState,
    reasons: Vec<ReparseReason>,
) -> Result<ReparseChangedDocument, SqlError> {
    let next = match state {
        ReparseState::PasswordRequired => {
            Some(format!("clairmap password add --project {project}"))
        }
        ReparseState::Held => Some(format!(
            "clairmap parse run --resume-held {id} --project {project}"
        )),
        ReparseState::Failed | ReparseState::Registered => {
            Some(format!("clairmap doc reparse {id} --project {project}"))
        }
        ReparseState::OcrDisabled => Some("打开文字识别，再刷新名单".into()),
        ReparseState::OcrModelMissing => Some("安装可用的文字识别模型，再刷新名单".into()),
        ReparseState::ModelHeader => {
            Some("保留当前的模型表头结果，等重新解析能够保留它时再做".into())
        }
        ReparseState::ModelUnavailable => {
            Some("用通过测试的本机或自托管模型补跑这份资料的正文抽取，再刷新名单".into())
        }
        _ => None,
    };
    Ok(ReparseChangedDocument {
        document_id: id.into(),
        name: ingest::pipeline_file_name(view, id)?,
        reasons,
        state,
        failure_reason: None,
        next,
        people: None,
    })
}

pub(super) fn summary(
    view: &Query<'_>,
    ocr: OcrReady,
    model: ReparseModels,
) -> Result<Option<ReparseChangedSummary>, SqlError> {
    summary_before(view, ocr, model, None, &AtomicBool::new(false))
}

fn summary_before(
    view: &Query<'_>,
    ocr: OcrReady,
    model: ReparseModels,
    deadline: Option<Instant>,
    cut: &AtomicBool,
) -> Result<Option<ReparseChangedSummary>, SqlError> {
    let stop = || {
        if deadline.is_some_and(|end| Instant::now() >= end) {
            cut.store(true, Ordering::Relaxed);
        }
        cut.load(Ordering::Relaxed)
    };
    let Some(plan) = Plan::read_unless(view, ocr, model, &stop)? else {
        return Ok(None);
    };
    if stop() || (plan.rows.is_empty() && plan.model_followup.is_empty()) {
        return Ok(None);
    }
    Ok(Some(ReparseChangedSummary {
        checking: false,
        counts: Some(plan.counts()),
        preview_command: None,
    }))
}

fn run(
    engine: &Engine,
    params: ReparseChangedParams,
) -> Result<Reply<ReparseChanged>, CommandError> {
    let (runtime, session) = if params.preview {
        read_session(engine, params.project.as_deref())?
    } else {
        write_session(engine, params.project.as_deref(), AuditAction::Parse)?
    };
    let project = &session.id;
    let ocr = super::parse::ocr_ready(
        super::parse::ocr_config(engine, &runtime).enabled,
        &runtime.locations,
        true,
    );
    let model = runtime
        .global
        .read(reparse_models)
        .map_err(extract_failure)?;
    let offset = params.offset.unwrap_or(0);
    let limit = params.limit.unwrap_or(50).clamp(1, 1000);
    let output =
        |view: &Query<'_>| Plan::read(view, ocr, model)?.output(view, project, offset, limit);
    if params.preview {
        return session
            .db
            .read(output)
            .map(Reply::ok)
            .map_err(extract_failure);
    }
    let model_options = super::extract::ruleset_options(&runtime)?;
    let (plan, pending, stale, version) = session
        .db
        .read(|view| {
            Ok(runtime.global.read(|global| {
                let plan = Plan::read(view, ocr, model)?;
                let pending = jobs::changed_work_pending(view)?;
                let stale = extract::changed_reading_stale(view, global, model_options)?;
                Ok((plan, pending, stale, view.write_revision()?))
            }))
        })
        .map_err(extract_failure)?
        .map_err(extract_failure)?;
    let (since, queued, registered_reextract_pending) = session
        .db
        .write(
            OpSpec::new(AuditAction::Parse, session.via).target(project.clone()),
            |tx| {
                let selected = plan.queueable(&tx.query_view(), version)?;
                for id in &selected {
                    let ingest::Reparse::Queued {
                        generation,
                        reused: false,
                    } = ingest::reparse(tx, id, None)?
                    else {
                        return Err(SqlError::row_shape(0));
                    };
                    jobs::tag_changed_parse(tx, id, generation)?;
                }
                let gone = if stale.is_empty() || tx.query_view().write_revision()? == version {
                    Vec::new()
                } else {
                    ingest::gone_among(&tx.query_view(), stale.iter().map(|row| &row.document))?
                };
                let mut reextract = 0_u64;
                let mut registered_reextract_pending = 0_u64;
                let stale_ids = stale.iter().map(|row| row.document.clone()).collect();
                let people = ReparsePeople::read(&tx.query_view(), &stale_ids)?;
                for row in &stale {
                    if gone.contains(&row.document)
                        || !extract::changed_reading_still_stale(&tx.query_view(), row)?
                    {
                        continue;
                    }
                    if people.affected(&row.document) {
                        registered_reextract_pending += 1;
                    } else if !pending
                        && plan.rows.get(&row.document).is_none_or(|entry| {
                            matches!(entry.state, ReparseState::Eligible | ReparseState::Queued)
                        })
                        && jobs::enqueue_changed_extract(tx, &row.document, true)?
                    {
                        reextract += 1;
                    }
                }
                tx.set_detail(
                    AuditDetail::new()
                        .count("requeued", selected.len() as u64)
                        .count("reextract_queued", reextract),
                );
                Ok((
                    tx.hlc_packed().saturating_sub(1),
                    !selected.is_empty() || reextract != 0,
                    registered_reextract_pending,
                ))
            },
        )
        .map_err(write_failure)?;
    #[cfg(test)]
    if queued {
        crate::runtime::test_support::reparse_kill_checkpoint("confirmed");
    }
    if params.enqueue_only || (!pending && !queued) {
        return session
            .db
            .read(|view| {
                let mut result = output(view)?;
                result.registered_reextract_pending = registered_reextract_pending;
                Ok(result)
            })
            .map(Reply::ok)
            .map_err(extract_failure);
    }
    let since = if queued {
        since
    } else {
        i64::try_from(version).unwrap_or(i64::MAX)
    };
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
            let mut pending = BTreeSet::new();
            for row in &stale {
                if extract::changed_reading_still_stale(view, row)? {
                    pending.insert(row.document.clone());
                }
            }
            for gone in ingest::gone_among(view, pending.iter())? {
                pending.remove(&gone);
            }
            let people = ReparsePeople::read(view, &pending)?;
            result.registered_reextract_pending =
                pending.iter().filter(|id| people.affected(id)).count() as u64;
            let (parsed, documents) = jobs::changed_finished(view, since)?;
            result.reparsed = parsed;
            result.reextracted = extract::changed_reading_publications(view, &documents, since)?;
            for task in jobs::latest_tasks(view, &plan.rows.keys().cloned().collect::<Vec<_>>())?
                .into_iter()
                .filter(|task| {
                    task.state == TaskState::Done
                        && task.generation > plan.rows[&task.subject_id].candidate.generation
                })
                .skip(offset as usize)
                .take(limit as usize)
            {
                let reasons = plan.rows[&task.subject_id].candidate.reasons.clone();
                result.completed.push(document(
                    view,
                    project,
                    &task.subject_id,
                    ReparseState::Reparsed,
                    reasons,
                )?);
            }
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
