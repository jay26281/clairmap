//! 旧读法的只读名单与流水线提示。
pub(super) mod status;

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound::{Excluded, Unbounded};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use clairmap_contracts::reparse_changed::*;

use super::ingest::read_session;
use super::registered::OcrReady;
use super::{ArgSpec, CommandError, CommandSpec, Effect, Example, PROJECT_ARG, Reply, Scope};
use crate::Engine;
use crate::infra::db::{Query, SqlError};
use crate::infra::jobs::{self, TaskState};
use crate::modules::llm::run::{ReparseModels, reparse_models};
use crate::modules::parse::reading_revision as reading;
use crate::modules::resolve::ReparsePeople;
use crate::modules::{extract, ingest};

const ARGS: &[ArgSpec] = &[
    PROJECT_ARG,
    ArgSpec::option("limit", "份数", "每页的条数，缺省 50，上限 1000").integer(),
    ArgSpec::option("after", "资料编号", "从这个完整资料编号之后接着列"),
];

pub(super) fn spec() -> CommandSpec {
    CommandSpec::engine("doc.reparse-changed", "列出本版需要逐份重新解析的资料", run)
        .args(ARGS)
        .examples(&[Example {
            note: "查看读法更新名单",
            command: "clairmap doc reparse-changed",
        }])
        .effect(Effect::ReadOnly)
        .scope(Scope::Project)
        .local_only()
        .needs_state()
        .sample(|_, _| serde_json::json!({}))
}

struct Row {
    candidate: reading::Candidate,
    state: ReparseState,
    failure: Option<String>,
}

struct Plan {
    rows: BTreeMap<String, Row>,
    people: ReparsePeople,
    registered: BTreeSet<String>,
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
                _ if candidate.ocr && ocr == OcrReady::Disabled => ReparseState::OcrDisabled,
                _ if candidate.ocr && ocr == OcrReady::NoModel => ReparseState::OcrModelMissing,
                _ if model_evidence.header => ReparseState::ModelHeader,
                _ if model_evidence.body_only
                    && (!model_evidence.body_committed || !model_for(view, &id, model)?) =>
                {
                    ReparseState::ModelUnavailable
                }
                Some(TaskState::Failed | TaskState::Unsupported) => ReparseState::Failed,
                _ if affected => ReparseState::Registered,
                _ => ReparseState::Eligible,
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
                },
            );
        }
        Ok(Some(Self {
            rows,
            people,
            registered,
        }))
    }

    fn counts(&self) -> ReparseChangedCounts {
        let (people, minor_only) = self.people.counts();
        let mut counts = ReparseChangedCounts {
            documents: self.rows.len() as u64,
            with_registered: ReparseGroup {
                documents: self.registered.len() as u64,
                people,
            },
            minor_only,
            ..Default::default()
        };
        for row in self.rows.values() {
            for reason in &row.candidate.reasons {
                *counts.by_reason.entry(*reason).or_default() += 1;
            }
        }
        counts
    }

    fn output(
        &self,
        view: &Query<'_>,
        project: &str,
        after: Option<&str>,
        limit: u32,
    ) -> Result<ReparseChanged, SqlError> {
        let item = |id: &str, row: &Row| {
            let mut item = document(view, project, id, row.state, row.candidate.reasons.clone())?;
            item.failure_reason.clone_from(&row.failure);
            if self.registered.contains(id) {
                item.people = Some(self.people.count_affected(id) as u64);
            }
            Ok(item)
        };
        let start = after.map_or(Unbounded, Excluded);
        let mut rows = self.rows.range::<str, _>((start, Unbounded));
        let documents = rows
            .by_ref()
            .take(limit as usize)
            .map(|(id, row)| item(id, row))
            .collect::<Result<Vec<_>, SqlError>>()?;
        let next_cursor = rows
            .next()
            .and_then(|_| documents.last().map(|row| row.document_id.clone()));
        Ok(ReparseChanged {
            project: project.to_owned(),
            summary: self.counts(),
            documents,
            registered_guidance: (!self.registered.is_empty())
                .then(|| REGISTERED_REPARSE_GUIDANCE.to_owned()),
            next_cursor,
            limit,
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
        ReparseState::Failed | ReparseState::Registered | ReparseState::Eligible => {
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
    if stop() || plan.rows.is_empty() {
        return Ok(None);
    }
    Ok(Some(ReparseChangedSummary {
        checking: false,
        unavailable: false,
        counts: Some(plan.counts()),
        list_command: None,
    }))
}

fn run(
    engine: &Engine,
    params: ReparseChangedParams,
) -> Result<Reply<ReparseChanged>, CommandError> {
    let after = params.after.as_deref();
    if after.is_some_and(|id| {
        !id.strip_prefix("doc_").is_some_and(|suffix| {
            suffix.len() == 32
                && suffix
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        })
    }) {
        return Err(CommandError::usage("after 必须是完整的资料编号"));
    }
    let (runtime, session) = read_session(engine, params.project.as_deref())?;
    let ocr = super::parse::ocr_ready(
        super::parse::ocr_config(engine, &runtime).enabled,
        &runtime.locations,
        true,
    );
    let model = runtime.global.read(reparse_models).map_err(read_failure)?;
    let limit = params.limit.unwrap_or(50).clamp(1, 1000);
    session
        .db
        .read(|view| Plan::read(view, ocr, model)?.output(view, &session.id, after, limit))
        .map(Reply::ok)
        .map_err(read_failure)
}

fn read_failure(error: crate::infra::db::DbError) -> CommandError {
    super::extract::store_failure(error)
}
