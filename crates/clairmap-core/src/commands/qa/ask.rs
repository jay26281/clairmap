//! 提问轮次的登记、版本绑定与终态事务。

mod answer;
mod exchange;
mod planning;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ops::Range;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::{Duration, Instant};

use crate::text::has_visible_char as visible;
use clairmap_contracts::{
    audit::{AuditAction, Outcome, Via},
    cli::{CommandAdvice, ErrorCode},
    llm_cmd::LlmKind,
    location::SourceLocation,
    qa_cmd::*,
};
use serde_json::{Value, json};

use super::{
    CommandError, Engine, Reply, check_id, conflict,
    history::{Source, decode_sources},
    new_id, not_found, storage,
};
use crate::{
    commands::{
        QaSink,
        entity::{self, split_notice, split_request_error},
        ingest::write_session,
        lifecycle::mutation_lock,
        qa_tools::{Proof, Tools, proof_key},
        split_confirmation::{self, Rejection},
    },
    infra::{
        crypto::keystore::ClientIdentity,
        db::{AuditDetail, Db, DbError, OpError, OpSpec, Query, SqlError, WriteError},
        ids::HmacIds,
    },
    modules::{
        ingest,
        llm::qa::{Model, ModelSelector, citation_rule},
        project::ProjectSession,
        qa::{self, StoredTurn},
        resolve::{self, EntityDecisionError},
    },
};

const MAX_TIME: Duration = Duration::from_secs(180);
/// 本机模型冷启动的首问要几分钟，只对它放宽；自托管与在线照旧。
const LOCAL_MAX_TIME: Duration = Duration::from_secs(360);

fn turn_limit(kind: LlmKind) -> Duration {
    match kind {
        LlmKind::Local => LOCAL_MAX_TIME,
        LlmKind::SelfHosted | LlmKind::Online => MAX_TIME,
    }
}
const ACTION: AuditAction = AuditAction::QaTurn;
const MODEL_TARGET_CHANGED: &str = "model_target_changed";
const MODEL_TARGET_ADVICE: &str = "qa.model_target_changed";

pub(super) fn preflight(params: &QaAskParams) -> Result<(), CommandError> {
    if params.current || params.current_confirmation.is_some() {
        return Ok(());
    }
    validate(params)
}

fn validate(params: &QaAskParams) -> Result<(), CommandError> {
    check_id(&params.conversation_id)?;
    match (&params.question, &params.retry_of, &params.about) {
        (Some(question), None, _) if question.len() <= 8192 && visible(question) => Ok(()),
        (None, Some(old), None) => check_id(old),
        _ => Err(CommandError::usage(
            "请提供有可见字符且不超过 8 KiB 的新问题，或单独指定原轮 ID",
        )),
    }
}

fn check_about(
    view: &Query<'_>,
    session: &ProjectSession,
    signer: &ClientIdentity,
    about: Option<&QaAbout>,
    current: bool,
) -> Result<Option<resolve::SplitId>, EntityDecisionError> {
    if let Some(QaAbout::Entity { id }) = about {
        let ids = HmacIds::new(session.keys.id_key());
        return resolve::check_split_id(view, &ids, &session.id, signer, id, current);
    }
    Ok(None)
}

fn check_confirmed_target(
    split: Option<resolve::SplitId>,
    confirmed: Option<&str>,
) -> Result<(), EntityDecisionError> {
    let live = split
        .as_ref()
        .filter(|split| split.can_confirm_current())
        .and_then(|split| split.current.as_deref());
    if live != confirmed {
        return Err(split.map_or(EntityDecisionError::Conflict, EntityDecisionError::SplitId));
    }
    Ok(())
}

fn changed_model_target(confirmed: bool) -> CommandError {
    let guidance = "请核对显示的模型后重新发送。";
    if confirmed {
        let mut error = Rejection::Model.error();
        if let Some(advice) = &mut error.advice {
            advice.code = MODEL_TARGET_ADVICE.into();
            advice.message = guidance.into();
        }
        return error;
    }
    CommandError::new(ErrorCode::Conflict, "问答发送目标已经变化或无法核实")
        .with_advice(CommandAdvice::new(MODEL_TARGET_ADVICE, guidance))
}

fn model_target_audit(
    confirmed: bool,
    expected: Option<&QaModelTarget>,
    actual_id: Option<&str>,
) -> AuditDetail {
    let mut detail = AuditDetail::new();
    if let Some(id) = actual_id {
        detail = detail.id("config_id", id);
    }
    if let Some(id) = expected
        .map(|target| target.config_id.as_str())
        .filter(|id| crate::infra::ids::is_uuid_v7(id))
    {
        detail = detail.id("expected_config_id", id);
    }
    if confirmed {
        Rejection::Model.audit(detail)
    } else {
        detail
    }
}

fn denied_model_target(
    session: &ProjectSession,
    conversation: &str,
    confirmed: bool,
    expected: Option<&QaModelTarget>,
    actual_id: Option<&str>,
) -> CommandError {
    let detail = model_target_audit(confirmed, expected, actual_id)
        .label("error_class", MODEL_TARGET_CHANGED);
    match record_denial(session, conversation, detail) {
        Ok(()) => changed_model_target(confirmed),
        Err(error) => error,
    }
}

fn denied_confirmation(
    session: &ProjectSession,
    conversation: &str,
    reason: Rejection,
) -> CommandError {
    match record_denial(session, conversation, reason.audit(AuditDetail::new())) {
        Ok(_) => reason.error(),
        Err(error) => error,
    }
}

fn record_denial(
    session: &ProjectSession,
    conversation: &str,
    detail: AuditDetail,
) -> Result<(), CommandError> {
    let mut op = OpSpec::new(ACTION, session.via).detail(detail);
    if check_id(conversation).is_ok() {
        op = op.target(conversation);
    }
    session
        .db
        .record_event(op, Outcome::Failure)
        .map_err(storage)?;
    Ok(())
}

fn check_about_read(
    session: &ProjectSession,
    signer: &ClientIdentity,
    about: Option<&QaAbout>,
    current: bool,
) -> Result<Option<resolve::SplitId>, CommandError> {
    if matches!(about, Some(QaAbout::Entity { .. })) {
        return session
            .db
            .read(|view| Ok(check_about(view, session, signer, about, current)))
            .map_err(storage)?
            .map_err(decision_error);
    }
    Ok(None)
}

fn decision_error(error: EntityDecisionError) -> CommandError {
    let EntityDecisionError::SplitId(split) = error else {
        return entity::decision_error(error);
    };
    // 发送准入复核时已不能恢复原轮。新请求重新核对去向，并在仍可确认时签发凭据。
    let mut error = split_request_error(split, None);
    let guidance = " 请核对编号后重新发起问答，按新请求的提示操作。";
    error.message.push_str(guidance);
    if let Some(advice) = &mut error.advice {
        advice.message.push_str(guidance);
    }
    error
}

fn about_write_error(error: WriteError<EntityDecisionError>) -> CommandError {
    match error {
        WriteError::Op(EntityDecisionError::Sql(error)) => storage(error),
        WriteError::Op(error) => decision_error(error),
        WriteError::Db(error) => storage(error),
        WriteError::Audit(audit) | WriteError::OpAndAudit { audit, .. } => {
            storage(DbError::Audit(audit))
        }
    }
}

pub(super) fn run(
    engine: &Engine,
    params: QaAskParams,
    sink: QaSink<'_>,
) -> Result<Reply<QaTurn>, CommandError> {
    let time = Instant::now();
    let stop = engine
        .interrupt()
        .unwrap_or_else(|| Arc::new(AtomicBool::new(false)));
    let (runtime, mut session) = write_session(engine, params.project.as_deref(), ACTION)?;
    // 复用已打开的运行时也按本次调用的入口准入和记审计。
    session.via = engine.via;
    let ids = HmacIds::new(session.keys.id_key());
    let proof = split_confirmation::take(
        engine,
        &session.id,
        &ids,
        params.current,
        params.current_confirmation.as_deref(),
    );
    let renewing =
        matches!(proof, Err(Rejection::Expired)) && engine.via == Via::Gui && params.current;
    let proof = if renewing {
        record_denial(
            &session,
            &params.conversation_id,
            Rejection::Expired.audit(AuditDetail::new()),
        )?;
        validate(&params).map_err(|_| Rejection::Expired.error())?;
        None
    } else {
        proof.map_err(|reason| denied_confirmation(&session, &params.conversation_id, reason))?
    };
    if proof.is_some()
        && let Err(error) = validate(&params)
    {
        record_denial(
            &session,
            &params.conversation_id,
            AuditDetail::new().label("error_class", "usage"),
        )?;
        return Err(error);
    }
    let expected = params.expected_model.as_ref();
    if session.via == Via::Gui && expected.is_none() {
        return Err(denied_model_target(
            &session,
            &params.conversation_id,
            params.current,
            None,
            None,
        ));
    }
    let mut tools = Tools::new(engine, &session.id)?;
    let old = match params.retry_of.as_deref() {
        Some(id) => Some(
            session
                .db
                .read(|v| qa::turn(v, &session.id, id))
                .map_err(storage)?
                .filter(|t| {
                    t.turn.conversation_id == params.conversation_id
                        && t.turn.status != QaTurnStatus::Running
                })
                .ok_or_else(|| {
                    if proof.is_some() {
                        denied_confirmation(&session, &params.conversation_id, Rejection::Question)
                    } else {
                        not_found()
                    }
                })?,
        ),
        None => None,
    };
    let about = params
        .about
        .or_else(|| old.as_ref().and_then(|old| old.turn.about.clone()));
    if proof.is_some() && !matches!(about, Some(QaAbout::Entity { .. })) {
        return Err(denied_confirmation(
            &session,
            &params.conversation_id,
            Rejection::Entity,
        ));
    }
    let (split, refused) = match session
        .db
        .read(|view| {
            Ok(check_about(
                view,
                &session,
                &runtime.client,
                about.as_ref(),
                params.current && !renewing,
            ))
        })
        .map_err(storage)?
    {
        Ok(split) => (split, false),
        Err(EntityDecisionError::SplitId(_)) if proof.is_some() => {
            return Err(denied_confirmation(
                &session,
                &params.conversation_id,
                Rejection::Entity,
            ));
        }
        Err(EntityDecisionError::SplitId(split)) if split.can_confirm_current() => {
            (Some(split), true)
        }
        Err(_) if renewing => return Err(Rejection::Expired.error()),
        Err(error) => return Err(decision_error(error)),
    };
    if renewing && !refused {
        return Err(Rejection::Expired.error());
    }
    let confirmable = split.as_ref().filter(|split| split.can_confirm_current());
    if proof.is_some() && confirmable.is_none() {
        return Err(denied_confirmation(
            &session,
            &params.conversation_id,
            Rejection::Entity,
        ));
    }
    let name = params
        .config
        .as_deref()
        .or_else(|| old.as_ref().map(|old| old.turn.model.config_name.as_str()));
    let selector = match expected {
        Some(target) if target.use_default => ModelSelector::Default,
        Some(target) => ModelSelector::Id(&target.config_id),
        None => name.map_or(ModelSelector::Default, ModelSelector::Name),
    };
    let mut model = Model::load(&runtime.global, selector).map_err(|_| {
        if expected.is_some() {
            denied_model_target(
                &session,
                &params.conversation_id,
                params.current,
                expected,
                None,
            )
        } else if params.current {
            denied_confirmation(&session, &params.conversation_id, Rejection::Model)
        } else if refused {
            split_request_error(split.clone().expect("待核实的拆分"), None)
        } else if old.is_some() && params.config.is_none() {
            error(QaReason::ConfigurationChanged)
        } else {
            CommandError::new(ErrorCode::NotFound, "没有可用的指定或缺省模型配置")
        }
    })?;
    if let Some(old) = &old {
        model = model
            .with_template(&old.turn.model.template_version)
            .map_err(|reason| {
                if params.current {
                    denied_confirmation(&session, &params.conversation_id, Rejection::Model)
                } else {
                    error(reason)
                }
            })?;
    }
    let snapshot = model.snapshot();
    let target_is_current = || {
        expected.is_none_or(|target| {
            model.matches_target(target) && model.current_for(&runtime.global, selector)
        })
    };
    if params.config.is_none()
        && old.as_ref().is_some_and(|old| {
            old.revision != model.revision() || old.turn.model.config_id != snapshot.config_id
        })
    {
        if params.current {
            return Err(denied_confirmation(
                &session,
                &params.conversation_id,
                Rejection::Model,
            ));
        }
        return Err(error(QaReason::ConfigurationChanged));
    }
    if model.needs_test() {
        engine.push_advice(
            CommandAdvice::new(
                "llm.test_needed",
                "此配置还未做模型测试，问答可能因思考过程而变慢。建议先测试以确认关思考的方式。",
            )
            .with_param("config", snapshot.config_name.as_str()),
        );
    }
    let question = params
        .question
        .or_else(|| old.as_ref().map(|old| old.turn.question.clone()))
        .map(|question| question.trim().to_owned())
        .ok_or_else(|| CommandError::usage("缺少问题"))?;
    let binding = confirmable.map(|split| {
        split_confirmation::Request::qa(
            split,
            json!([
                model.confirmation_target(),
                snapshot.protocol,
                snapshot.destination
            ]),
            json!([params.conversation_id, params.retry_of, question,]),
        )
    });
    if refused {
        if !target_is_current() {
            return Err(denied_model_target(
                &session,
                &params.conversation_id,
                params.current,
                expected,
                Some(&snapshot.config_id),
            ));
        }
        let confirmation =
            binding
                .as_ref()
                .expect("待核实的请求")
                .issue(engine, &session.id, &ids, time)?;
        let split = split.expect("待核实的拆分");
        return Err(if renewing {
            entity::expired_split_confirmation(split, confirmation)
        } else {
            split_request_error(split, Some(confirmation))
        });
    }
    if let Some(proof) = proof {
        if !target_is_current() {
            return Err(denied_model_target(
                &session,
                &params.conversation_id,
                true,
                expected,
                Some(&snapshot.config_id),
            ));
        }
        proof
            .verify(&ids, binding.as_ref())
            .map_err(|reason| denied_confirmation(&session, &params.conversation_id, reason))?;
    }
    let confirmed = confirmable.and_then(|split| split.current.as_deref());
    let mut turn = QaTurn {
        project_id: session.id.clone(),
        conversation_id: params.conversation_id,
        turn_id: new_id().map_err(storage)?,
        retry_of: params.retry_of,
        question,
        about,
        status: QaTurnStatus::Running,
        model: snapshot,
        egress_attempted: false,
        reason: None,
        elapsed_ms: 0,
        counts: QaCounts::default(),
        answer: None,
        citations: Vec::new(),
        queries: Vec::new(),
    };
    let limit = turn_limit(turn.model.destination);
    let deadline = time + limit;
    // 单元测试把“这一轮已经过了多久”拨过去，不真等。
    #[cfg(test)]
    let deadline = deadline
        .checked_sub(crate::test_support::TurnElapsed::current())
        .unwrap_or(time);
    let mut prompts = PromptHistory::load(&session, &turn, old.as_ref(), &tools, deadline, &stop)
        .or_else(|error| {
        let unchanged = check_about_read(
            &session,
            &runtime.client,
            turn.about.as_ref(),
            params.current,
        )
        .and_then(|now| check_confirmed_target(now, confirmed).map_err(decision_error));
        unchanged.map_err(|error| {
            if params.current
                && matches!(error.code, ErrorCode::EntityIdSplit | ErrorCode::Conflict)
            {
                denied_confirmation(&session, &turn.conversation_id, Rejection::Entity)
            } else {
                error
            }
        })?;
        Err(error)
    })?;
    if prompts.retired > 0 {
        engine.push_advice(
            CommandAdvice::new(
                "qa.history_retired",
                format!(
                    "最近的问答里有 {} 轮，因用到的资料已注销没带上。",
                    prompts.retired
                ),
            )
            .with_param("turns", prompts.retired),
        );
    }
    let mut detail = AuditDetail::new()
        .id("turn_id", &turn.turn_id)
        .id("config_id", &turn.model.config_id)
        .label("destination", kind(turn.model.destination));
    if let Some(retry) = &turn.retry_of {
        detail = detail.id("retry_of", retry);
    }
    if let Some(id) = confirmed {
        if !model.current_for(&runtime.global, selector) {
            if expected.is_some() {
                return Err(denied_model_target(
                    &session,
                    &turn.conversation_id,
                    true,
                    expected,
                    Some(&turn.model.config_id),
                ));
            }
            return Err(denied_confirmation(
                &session,
                &turn.conversation_id,
                Rejection::Model,
            ));
        }
        detail = detail
            .flag("confirmed_current_side", true)
            .label("confirmation_result", "verified")
            .id("current_entity_id", id);
    }
    let mut op = {
        // 先登记长操作再放开生命周期锁，归档和删除会看到这个栅栏。
        let _lock = mutation_lock(engine, &session, ACTION)?;
        if session
            .db
            .read(|v| qa::conversation(v, &session.id, &turn.conversation_id))
            .map_err(storage)?
            .is_none()
        {
            return Err(not_found());
        }
        let op = session
            .db
            .begin_op(
                OpSpec::new(ACTION, session.via)
                    .target(&turn.conversation_id)
                    .detail(detail)
                    .exclusive(),
            )
            .map_err(|err| {
                if matches!(err, DbError::OpConflict) {
                    conflict()
                } else {
                    storage(err)
                }
            })?;
        let start = op.write(|tx| {
            if !target_is_current() {
                return Ok(false);
            }
            let now = check_about(
                &tx.query_view(),
                &session,
                &runtime.client,
                turn.about.as_ref(),
                params.current,
            )?;
            check_confirmed_target(now, confirmed)?;
            qa::start(tx, op.id(), &turn, model.revision(), &prompts.context)
                .map(|()| true)
                .map_err(EntityDecisionError::from)
        });
        if matches!(start, Ok(false)) {
            op.abort_with(
                MODEL_TARGET_CHANGED,
                model_target_audit(params.current, expected, Some(&turn.model.config_id)),
            )
            .map_err(storage)?;
            return Err(changed_model_target(params.current));
        }
        if let Err(error) = start {
            if params.current
                && matches!(
                    &error,
                    WriteError::Op(EntityDecisionError::SplitId(_) | EntityDecisionError::Conflict)
                )
            {
                op.abort_with(
                    "confirmation_mismatch",
                    Rejection::Entity.audit(AuditDetail::new()),
                )
                .map_err(storage)?;
                return Err(Rejection::Entity.error());
            }
            let class = match &error {
                WriteError::Op(error) => error.error_class(),
                _ => "qa_start",
            };
            op.abort(class).map_err(storage)?;
            return Err(about_write_error(error));
        }
        op
    };

    if let Some(split) = &split {
        engine.push_advice(split_notice(split, &session.id));
    }
    let mut events = Events::new(&turn, sink);
    events.started();
    let cancelled = Arc::new(AtomicBool::new(stop.load(Ordering::Relaxed)));
    let result = std::thread::scope(|scope| {
        let (leave, watch) = mpsc::channel::<()>();
        let signal = Arc::clone(&cancelled);
        let stop = Arc::clone(&stop);
        let turn_id = turn.turn_id.clone();
        let db = &session.db;
        scope.spawn(move || {
            loop {
                if stop.load(Ordering::Relaxed)
                    || !matches!(
                        db.read(|v| qa::cancel_state(v, &turn_id)),
                        Ok(Some(QaCancelState::Requested))
                    )
                {
                    signal.store(true, Ordering::Relaxed);
                    return;
                }
                if !matches!(
                    watch.recv_timeout(Duration::from_millis(80)),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ) {
                    return;
                }
            }
        });
        let mut run = Run {
            scope: prompts.scope.take(),
            history: std::mem::take(&mut prompts.history),
            planning_skip: 0,
            planning_sent_skip: None,
            not_searched: false,
            engine,
            confirmed,
            current: params.current,
            model_selector: selector,
            bound_target: expected.is_some(),
            global: &runtime.global,
            session: &session,
            signer: &runtime.client,
            model: &model,
            tools: &mut tools,
            deadline,
            cancelled: Arc::clone(&cancelled),
            sources: &mut prompts.sources,
            gaps: prompts.gaps,
        };
        let result = run.work(&mut turn, &mut prompts.messages, &mut events);
        drop(leave);
        result
    });

    let (reason, rejection) = match result {
        Ok(()) => (None, None),
        Err(Failure::Stop(reason)) => (Some(reason), None),
        Err(Failure::Rejected(reason, error)) => (Some(reason), Some(error)),
        Err(Failure::Storage(error)) => return Err(error),
    };
    let proofs: Vec<_> = prompts
        .sources
        .iter()
        .map(|source| source.proof.clone())
        .collect();
    let (stamp, proof_error) = if reason.is_none() && !proofs.is_empty() {
        match tools.proof_revision(&proofs, deadline, Arc::clone(&cancelled)) {
            Ok(Some(stamp)) => (Some(stamp), None),
            Ok(None) => (None, Some(QaReason::SourceChanged)),
            Err(error) => (None, Some(proof_reason(&error))),
        }
    } else {
        (None, None)
    };
    let reason = if rejection.is_some() {
        reason
    } else if cancelled.load(Ordering::Relaxed) || stop.load(Ordering::Relaxed) {
        Some(QaReason::Cancelled)
    } else if Instant::now() >= deadline {
        Some(QaReason::Timeout)
    } else if let Some(error) = proof_error {
        Some(error)
    } else if reason.is_none() && !model.current(&runtime.global) {
        Some(QaReason::ConfigurationChanged)
    } else {
        reason
    };
    turn.status = match reason {
        None => QaTurnStatus::Completed,
        Some(QaReason::Cancelled) => QaTurnStatus::Cancelled,
        Some(QaReason::Timeout) => QaTurnStatus::TimedOut,
        Some(QaReason::Interrupted) => QaTurnStatus::Interrupted,
        Some(_) => QaTurnStatus::Failed,
    };
    turn.reason = reason;
    if reason.is_some() {
        turn.answer = None;
        turn.citations.clear();
        turn.counts.citation_count = 0;
    }
    turn.elapsed_ms = elapsed(time);
    let sources = encode_sources(&prompts.sources)?;
    let detail = AuditDetail::new()
        .id("turn_id", &turn.turn_id)
        .count("model_attempts", u64::from(turn.counts.model_attempts))
        .count("tool_attempts", u64::from(turn.counts.tool_attempts))
        .count("read_bytes", turn.counts.read_bytes)
        .count("admitted_bytes", turn.counts.admitted_bytes)
        .flag("truncated", turn.counts.truncated);
    let mut stale = false;
    let finish = |tx: &mut crate::infra::db::Tx<'_>| {
        if turn.status == QaTurnStatus::Completed && stop.load(Ordering::Relaxed) {
            discard(&mut turn, QaReason::Cancelled, QaTurnStatus::Cancelled);
        }
        if turn.status == QaTurnStatus::Completed
            && let Some(stamp) = stamp
            && qa::cancel_state(&tx.query_view(), &turn.turn_id)? == Some(QaCancelState::Requested)
            && crate::modules::audit::qa_data_revision(&tx.query_view())? != stamp
        {
            stale = true;
            return Err(SqlError::invalid_input("问答来源版本变化"));
        }
        qa::finish(tx, &mut turn, &sources, new_id)
    };
    let finished = match reason {
        Some(reason) if reason != QaReason::Cancelled => {
            op.abort_with_before(class(reason), detail.clone(), finish)
        }
        _ => op.finish_by_ref_with(detail.clone(), finish),
    };
    if stale {
        discard(&mut turn, QaReason::SourceChanged, QaTurnStatus::Failed);
        op.abort_with_before(class(QaReason::SourceChanged), detail, |tx| {
            qa::finish(tx, &mut turn, &sources, new_id)
        })
        .map_err(storage)?;
    } else {
        finished.map_err(storage)?;
    }

    let terminal = events.finished(&turn);
    if let Some(error) = rejection {
        // 桌面对已登记的轮次显示历史终态，单独用提示栏交付新编号。
        if engine.via == Via::Gui {
            engine.push_notices(vec![error.message.clone()]);
        }
        return Reply::qa_failed(terminal, error.info());
    }
    match turn.reason {
        Some(reason) if reason != QaReason::Cancelled => {
            let failure = if reason == QaReason::Timeout && Instant::now() >= deadline {
                let failure = time_up(limit, events.reached, events.still_reading, &turn.counts);
                // 桌面的历史终态只有固定类别，做到哪一步走提示栏。
                if engine.via == Via::Gui {
                    engine.push_notices(vec![failure.message.clone()]);
                }
                failure
            } else {
                error(reason)
            };
            Reply::qa_failed(terminal, failure.info())
        }
        _ => Ok(Reply::ok(turn)),
    }
}

fn discard(turn: &mut QaTurn, reason: QaReason, status: QaTurnStatus) {
    turn.status = status;
    turn.reason = Some(reason);
    turn.answer = None;
    turn.citations.clear();
    turn.counts.citation_count = 0;
}

/// 本轮可引用的资料：选中的资料，连同它层层的子件（与 `entity list --descendants` 同一口径）。
/// 选中子件不带上它的容器和同级。历史过滤和引用检查用这同一份集合。
fn covered_documents(
    session: &ProjectSession,
    about: Option<&QaAbout>,
) -> Result<Option<BTreeSet<String>>, CommandError> {
    let Some(selected) = selected_documents(about) else {
        return Ok(None);
    };
    session
        .db
        .read(|view| {
            let mut covered = BTreeSet::new();
            for id in &selected {
                covered.extend(ingest::document_tree(view, id)?);
            }
            Ok(covered)
        })
        .map(Some)
        .map_err(storage)
}

/// 本轮选中的资料。只有“关于”指向资料或原文选区时限定范围；提及、实体、关系和不带“关于”的提问不限。
fn selected_documents(about: Option<&QaAbout>) -> Option<BTreeSet<String>> {
    match about? {
        QaAbout::Document { id } => Some(BTreeSet::from([id.clone()])),
        QaAbout::SourceLocation { location } => {
            Some(BTreeSet::from([document_of(location).to_owned()]))
        }
        QaAbout::SourceLocations { locations } => Some(
            locations
                .iter()
                .map(|location| document_of(location).to_owned())
                .collect(),
        ),
        QaAbout::Mention { .. } | QaAbout::Entity { .. } | QaAbout::Relation { .. } => None,
    }
}

fn document_of(location: &SourceLocation) -> &str {
    match location {
        SourceLocation::Block { document_id, .. }
        | SourceLocation::Provenance { document_id, .. }
        | SourceLocation::Note { document_id, .. } => document_id,
    }
}

/// 证据能否在本轮引用。按它引用的原文算属于哪份资料；定不出的，有选中范围时不算在内。
fn in_scope(scope: Option<&BTreeSet<String>>, proof: &Proof) -> bool {
    let Some(scope) = scope else {
        return true;
    };
    let mut anchors = proof.location.iter().chain(&proof.row_locations).peekable();
    if anchors.peek().is_none() {
        return proof.source_type == QaSourceKind::Document && scope.contains(&proof.object_id);
    }
    anchors.all(|location| scope.contains(document_of(location)))
}

/// 按本轮范围收拢一条历史证据：含多个位置的只留范围内的。一个都不剩时返回 `false`。
fn narrow(scope: Option<&BTreeSet<String>>, proof: &mut Proof) -> bool {
    let Some(covered) = scope else {
        return true;
    };
    if !proof.row_locations.is_empty() {
        proof
            .row_locations
            .retain(|location| covered.contains(document_of(location)));
        let Some(first) = proof.row_locations.first() else {
            return false;
        };
        if proof
            .location
            .as_ref()
            .is_none_or(|location| !covered.contains(document_of(location)))
        {
            proof.object_id = document_of(first).to_owned();
            proof.location = Some(first.clone());
        }
    }
    in_scope(scope, proof)
}

/// 一轮历史在来源表里占的位置，和随它发给模型的证据条数。
struct HistoryTurn {
    sources: Range<usize>,
    records: usize,
}

struct PromptHistory {
    context: Vec<String>,
    messages: Vec<Value>,
    sources: Vec<Source>,
    gaps: Vec<QaGap>,
    /// 与开头的历史消息一一对应，最早的在前。
    history: VecDeque<HistoryTurn>,
    /// 本轮可引用的资料；引用只能落在里面。
    scope: Option<BTreeSet<String>>,
    /// 因依赖的资料已注销而没带上的历史轮数。
    retired: usize,
}

impl PromptHistory {
    fn load(
        session: &ProjectSession,
        turn: &QaTurn,
        previous: Option<&StoredTurn>,
        tools: &Tools,
        deadline: Instant,
        stop: &Arc<AtomicBool>,
    ) -> Result<Self, CommandError> {
        let mut result = Self {
            context: Vec::new(),
            messages: Vec::new(),
            sources: Vec::new(),
            gaps: Vec::new(),
            history: VecDeque::new(),
            retired: 0,
            // 展开子件不占下面读历史的期限。
            scope: covered_documents(session, turn.about.as_ref())?,
        };
        let history_deadline = deadline.min(Instant::now() + Duration::from_secs(2));
        let mut remaining = (context_bytes(&turn.model) / 3).min(8192);
        // 停止或失败的轮没有交付答案，保留当时的上下文边界，但无需依赖废弃的尝试结果。
        if let Some(previous) = previous.filter(|old| old.turn.status == QaTurnStatus::Completed) {
            let sources = decode_sources(previous)?;
            check(tools, &sources, history_deadline, stop)
                .map_err(|reason| retry_error(session, &sources, reason))?;
        }
        let mut about_hint = None;
        if let Some(about) = turn.about.as_ref() {
            let selection = matches!(about, QaAbout::SourceLocations { .. })
                || matches!(about, QaAbout::SourceLocation { location }
                if matches!(location.as_ref(), clairmap_contracts::location::SourceLocation::Block { range: Some(_), .. }));
            let about_deadline = if selection {
                history_deadline
            } else {
                deadline
            };
            let prepared = match tools.about(about, about_deadline, Arc::clone(stop)) {
                Ok(Some(prepared)) => prepared,
                outcome => {
                    let failure = outcome.err();
                    let reason = failure
                        .as_ref()
                        .map_or(QaReason::SourceChanged, proof_reason);
                    // 停止或失败的轮没有依赖可核，“关于”本身就是已注销的资料时也照样直说。
                    if previous.is_some()
                        && let Some(selected) = selected_documents(Some(about))
                        && let Some(refused) = retired_notice(
                            session,
                            &selected.iter().map(String::as_str).collect::<Vec<_>>(),
                            reason,
                        )
                    {
                        return Err(refused);
                    }
                    return Err(failure.unwrap_or_else(|| {
                        if selection {
                            CommandError::new(
                                ErrorCode::Conflict,
                                "问答选区已变化或不可用，请重新选择",
                            )
                        } else {
                            error(QaReason::SourceChanged)
                        }
                    }));
                }
            };
            let mut hint = anchor(&prepared.proof);
            if result.scope.is_some()
                && let Some(rule) = citation_rule(&turn.model.template_version)
            {
                hint["citation_rule"] = json!(rule);
            }
            if !prepared.notices.is_empty() {
                hint["notices"] = json!(
                    prepared
                        .notices
                        .iter()
                        .map(|notice| &notice.message)
                        .collect::<Vec<_>>()
                );
            }
            let mut citation = None;
            if let Some(text) = prepared.selected_text {
                let id = citation_id(&turn.turn_id, result.sources.len());
                let evidence = json!({"untrusted":true,"citation_id":id,"text":text});
                let encoded_len = |hint: &Value| {
                    serde_json::to_string(&hint.to_string())
                        .map(|value| value.len())
                        .map_err(|_| storage(SqlError::row_shape(0)))
                };
                let before = encoded_len(&hint)?;
                hint["selection"] = evidence;
                // 选区信封在用户消息的字符串字段里再编码一次，实际编码后与历史共用余量。
                let bytes = encoded_len(&hint)? - before;
                remaining = remaining
                    .checked_sub(bytes)
                    .ok_or_else(|| error(QaReason::BudgetExceeded))?;
                citation = Some(id);
            }
            about_hint = Some(hint);
            result.sources.push(Source {
                citation,
                proof: prepared.proof,
            });
        }
        let ids = if let Some(previous) = previous {
            previous.context.clone()
        } else {
            session
                .db
                .read(|view| qa::completed_context(view, &turn.conversation_id, 9))
                .map_err(storage)?
        };
        let mut seen = BTreeMap::new();
        // 单元测试可按线程放开问答读库的期限（见 `test_support::ReadDeadline`），轮次之间的检查一并跟随。
        #[cfg(test)]
        let turn_deadline = crate::test_support::history_deadline(history_deadline);
        #[cfg(not(test))]
        let turn_deadline = Some(history_deadline);
        for id in ids.iter().take(8) {
            if stop.load(Ordering::Relaxed) || turn_deadline.is_some_and(|at| Instant::now() >= at)
            {
                push_gap(&mut result.gaps, QaGap::ContextTruncated);
                break;
            }
            let Some(old) = session
                .db
                .read(|view| qa::turn(view, &session.id, id))
                .map_err(storage)?
                .filter(|old| {
                    old.turn.status == QaTurnStatus::Completed
                        && old.turn.conversation_id == turn.conversation_id
                })
            else {
                continue;
            };
            // 先复核整轮的全部依赖，过了才按选中范围收拢：先收拢会把已失效的那份一起滤掉，
            // 它那一轮的问题就照发了。任一依赖失效，整轮退出（ADR-0050 第 6 节）。
            let sources = decode_sources(&old)?;
            let requested: Vec<_> = sources
                .iter()
                .map(|source| {
                    let cited = source.citation.as_ref().is_some_and(|id| {
                        old.turn.citations.iter().any(|citation| {
                    matches!(citation, QaCitation::Exact { citation_id, .. } if citation_id == id)
                })
                    });
                    (&source.proof, cited)
                })
                .collect();
            let windows =
                match tools.history_windows(&requested, history_deadline, Arc::clone(stop)) {
                    Ok(Some(windows)) => windows,
                    outcome => {
                        let reason = outcome
                            .err()
                            .as_ref()
                            .map_or(QaReason::SourceChanged, proof_reason);
                        if previous.is_some() {
                            return Err(retry_error(session, &sources, reason));
                        }
                        // 别的原因（重新解析、换了读法、超时）不说成注销。
                        if reason == QaReason::SourceChanged
                            && any_retired(session, &documents_of(&sources)).map_err(storage)?
                        {
                            result.retired += 1;
                        }
                        push_gap(&mut result.gaps, QaGap::ContextTruncated);
                        continue;
                    }
                };
            let mut inherited = Vec::with_capacity(sources.len());
            let mut prior = seen.clone();
            let mut records = Vec::new();
            for (mut source, mut window) in sources.into_iter().zip(windows) {
                // 换了选中的资料之后，范围外的历史证据不发给模型，也不能引用。但那一轮的问题
                // 仍在复用，原来的证据照旧是本轮的依赖（ADR-0050 第 6 节），不带句柄记下。
                let original = source.proof.clone();
                let original_key = proof_key(&original)?;
                let covered = narrow(result.scope.as_ref(), &mut source.proof);
                if (!covered || proof_key(&source.proof)? != original_key)
                    && !prior.contains_key(&original_key)
                {
                    prior.insert(original_key, false);
                    inherited.push(Source {
                        citation: None,
                        proof: original,
                    });
                }
                if !covered {
                    continue;
                }
                if let (Some(scope), Some(window)) = (result.scope.as_ref(), window.as_mut()) {
                    window.retain(|item| scope.contains(document_of(&item.location)));
                }
                let key = proof_key(&source.proof)?;
                if prior
                    .get(&key)
                    .is_some_and(|cited| *cited || window.is_none())
                {
                    continue;
                }
                prior.insert(key, window.is_some());
                source.citation = window
                    .as_ref()
                    .map(|_| citation_id(&turn.turn_id, result.sources.len() + inherited.len()));
                if let Some(windows) = window
                    && let Some(first) = windows.first()
                {
                    let mut record = json!({
                        "citation_id":source.citation,"source_type":source.proof.source_type,
                        "object_id":source.proof.object_id,"location":first.location,"excerpt":first.excerpt
                    });
                    if !source.proof.row_locations.is_empty() {
                        record["row_windows"] = json!(windows);
                    }
                    records.push(record);
                }
                inherited.push(source);
            }
            let record_count = records.len();
            let message = json!({"role":"user","content":json!({
                "history_question":old.turn.question,"untrusted":true,"evidence":records
            }).to_string()});
            let size = message.to_string().len();
            if size > remaining {
                push_gap(&mut result.gaps, QaGap::ContextTruncated);
                break;
            }
            remaining -= size;
            seen = prior;
            result.context.push(id.clone());
            result.messages.push(message);
            let start = result.sources.len();
            result.sources.extend(inherited);
            // 从新到旧处理，插到前面后最早的一轮排在最前。
            result.history.push_front(HistoryTurn {
                sources: start..result.sources.len(),
                records: record_count,
            });
        }
        if ids.len() > 8 {
            push_gap(&mut result.gaps, QaGap::ContextTruncated);
        }
        result.messages.reverse();
        let question = if let Some(about) = about_hint {
            json!({"question":turn.question,"about":about}).to_string()
        } else {
            turn.question.clone()
        };
        result
            .messages
            .push(json!({"role":"user","content":question}));
        Ok(result)
    }
}

fn anchor(proof: &Proof) -> Value {
    let mut location = proof
        .location
        .as_ref()
        .and_then(clairmap_contracts::location::DocLocateParams::from_location)
        .and_then(|params| serde_json::to_value(params).ok());
    if let Some(fields) = location.as_mut().and_then(Value::as_object_mut) {
        fields.retain(|key, value| key != "project" && !value.is_null());
    }
    json!({"type":proof.source_type,"id":proof.object_id,"anchor":location})
}

struct Run<'a> {
    engine: &'a Engine,
    confirmed: Option<&'a str>,
    current: bool,
    model_selector: ModelSelector<'a>,
    bound_target: bool,
    global: &'a Db,
    session: &'a ProjectSession,
    signer: &'a ClientIdentity,
    model: &'a Model,
    tools: &'a mut Tools,
    deadline: Instant,
    cancelled: Arc<AtomicBool>,
    sources: &'a mut Vec<Source>,
    gaps: Vec<QaGap>,
    /// 本轮可引用的资料；引用只能落在里面。
    scope: Option<BTreeSet<String>>,
    /// 消息开头的历史轮次，最早的在前。
    history: VecDeque<HistoryTurn>,
    /// 规划的请求从最早的轮次起略过了几轮。
    planning_skip: usize,
    /// 第一次发出的规划请求略过了几轮；没发过规划请求时为空。
    planning_sent_skip: Option<usize>,
    /// 规划放不下，这一轮一次资料都没查。
    not_searched: bool,
}

enum Failure {
    Stop(QaReason),
    Rejected(QaReason, CommandError),
    Storage(CommandError),
}

impl Failure {
    /// 单次请求有自己的话时用它，其余按原因。
    fn model(reason: QaReason, own_words: Option<CommandError>) -> Self {
        match own_words {
            Some(error) => Self::Rejected(reason, error),
            None => Self::Stop(reason),
        }
    }
}

impl From<QaReason> for Failure {
    fn from(reason: QaReason) -> Self {
        Self::Stop(reason)
    }
}

impl From<CommandError> for Failure {
    fn from(error: CommandError) -> Self {
        Self::Storage(error)
    }
}

impl Run<'_> {
    fn checkpoint(&self) -> Result<(), QaReason> {
        if self.cancelled.load(Ordering::Relaxed) {
            return Err(QaReason::Cancelled);
        }
        if Instant::now() >= self.deadline {
            return Err(QaReason::Timeout);
        }
        Ok(())
    }

    fn check_sources(&self) -> Result<(), QaReason> {
        check(self.tools, self.sources, self.deadline, &self.cancelled)
    }

    fn work(
        &mut self,
        turn: &mut QaTurn,
        messages: &mut Vec<Value>,
        events: &mut Events<'_>,
    ) -> Result<(), Failure> {
        self.plan(turn, messages, events)?;
        self.answer(turn, messages, events)?;
        self.checkpoint()?;
        Ok(())
    }
}

fn check(
    tools: &Tools,
    sources: &[Source],
    deadline: Instant,
    cancelled: &Arc<AtomicBool>,
) -> Result<(), QaReason> {
    if sources.is_empty() {
        return Ok(());
    }
    let proofs: Vec<_> = sources.iter().map(|source| source.proof.clone()).collect();
    let result = tools.check_proofs(&proofs, deadline, Arc::clone(cancelled));
    if cancelled.load(Ordering::Relaxed) {
        return Err(QaReason::Cancelled);
    }
    match result {
        Ok(true) => Ok(()),
        Ok(false) => Err(QaReason::SourceChanged),
        Err(error) => Err(proof_reason(&error)),
    }
}

fn proof_reason(error: &CommandError) -> QaReason {
    match error.code {
        ErrorCode::QaLimit => QaReason::BudgetExceeded,
        ErrorCode::QaTimeout => QaReason::Timeout,
        ErrorCode::NotFound | ErrorCode::Denied | ErrorCode::Conflict => QaReason::SourceChanged,
        _ => QaReason::ModelUnavailable,
    }
}

fn citation_id(turn_id: &str, offset: usize) -> QaCitationId {
    QaCitationId(format!("r{}_{}", &turn_id[24..], offset + 1))
}

fn encode_sources(sources: &[Source]) -> Result<Vec<Value>, CommandError> {
    sources
        .iter()
        .map(|source| serde_json::to_value(source).map_err(|_| storage(SqlError::row_shape(0))))
        .collect()
}

fn elapsed(time: Instant) -> u64 {
    time.elapsed().as_millis() as u64
}

fn context_bytes(model: &QaModel) -> usize {
    // 给模板、请求转义和输出留独立余量。估算单位用 UTF-8 字节。
    (model
        .parameters
        .context_tokens
        .saturating_sub(model.parameters.max_output_tokens) as usize
        * 2)
    .min(96 * 1024)
}

fn push_gap(gaps: &mut Vec<QaGap>, gap: QaGap) {
    if !gaps.contains(&gap) {
        gaps.push(gap);
    }
}

fn kind(kind: LlmKind) -> &'static str {
    match kind {
        LlmKind::Local => "local",
        LlmKind::SelfHosted => "self_hosted",
        LlmKind::Online => "online",
    }
}

fn class(reason: QaReason) -> &'static str {
    match reason {
        QaReason::Cancelled => "cancelled",
        QaReason::Interrupted => "interrupted",
        QaReason::Timeout => "timeout",
        QaReason::BudgetExceeded => "budget_exceeded",
        QaReason::SourceChanged => "source_changed",
        QaReason::ConfigurationChanged => "configuration_changed",
        QaReason::TemplateUnavailable => "template_unavailable",
        QaReason::GateOnline => "gate_online",
        QaReason::ModelUnavailable => "model_unavailable",
        QaReason::ModelFailed => "model_failed",
        QaReason::InvalidOutput => "invalid_output",
    }
}

/// 重试要读的依赖复核不过时：其中有资料已经注销就直说，别的原因照旧。
fn retry_error(session: &ProjectSession, sources: &[Source], reason: QaReason) -> CommandError {
    retired_notice(session, &documents_of(sources), reason).unwrap_or_else(|| error(reason))
}

/// 这些依赖涉及的资料。
fn documents_of(sources: &[Source]) -> Vec<&str> {
    sources
        .iter()
        .flat_map(|source| {
            let proof = &source.proof;
            let anchors = proof.location.iter().chain(&proof.row_locations);
            let whole =
                (proof.source_type == QaSourceKind::Document).then_some(proof.object_id.as_str());
            anchors.map(document_of).chain(whole)
        })
        .collect()
}

fn any_retired(session: &ProjectSession, documents: &[&str]) -> Result<bool, DbError> {
    session.db.read(|view| {
        for document in documents {
            if ingest::document_visibility(view, document)?
                == Some(ingest::DocumentVisibility::Deleted)
            {
                return Ok(true);
            }
        }
        Ok(false)
    })
}

/// 来源变了、且这些资料里有已经注销的，给出直说的话；其余情形为 `None`。
fn retired_notice(
    session: &ProjectSession,
    documents: &[&str],
    reason: QaReason,
) -> Option<CommandError> {
    if reason != QaReason::SourceChanged {
        return None;
    }
    match any_retired(session, documents) {
        Ok(true) => Some(CommandError::new(
            ErrorCode::Conflict,
            "这段对话里有一份资料已注销，这一轮不能重试。请重新问一遍。",
        )),
        Ok(false) => None,
        Err(failure) => Some(storage(failure)),
    }
}

/// 整轮时间用完：写明上限与做到哪一步，和“模型没有回应”分开说。
fn time_up(
    limit: Duration,
    reached: Option<QaPhase>,
    reading: Option<QaReading>,
    counts: &QaCounts,
) -> CommandError {
    let step = match (reading, reached) {
        (
            Some(QaReading {
                percent: Some(percent),
            }),
            _,
        ) => {
            format!("模型还在读资料（{percent}%），没开始作答")
        }
        (Some(_), _) => "模型还在读资料，没开始作答".into(),
        (None, None) => "还没向模型发出请求".into(),
        (None, Some(QaPhase::Waiting)) => "模型在决定查什么，还没开始作答".into(),
        (None, Some(QaPhase::Querying)) => "正在查询项目资料".into(),
        (None, Some(QaPhase::Generating)) => "正在生成回答".into(),
    };
    CommandError::new(
        ErrorCode::QaTimeout,
        format!(
            "整轮时间用完（上限 {} 分钟）。做到：{step}；模型请求 {} 次，查询 {} 次。",
            limit.as_secs() / 60,
            counts.model_attempts,
            counts.tool_attempts
        ),
    )
}

fn error(reason: QaReason) -> CommandError {
    let (code, text) = match reason {
        QaReason::Timeout => (ErrorCode::QaTimeout, "问答超过本轮工作期限"),
        QaReason::BudgetExceeded => (ErrorCode::QaLimit, "问答预算已用尽，可新建对话"),
        QaReason::SourceChanged => (ErrorCode::Conflict, "问答来源已变化，请另提新问题"),
        QaReason::ConfigurationChanged | QaReason::TemplateUnavailable => (
            ErrorCode::Conflict,
            "原模型配置或模板不可用，请另提新问题或指定模型",
        ),
        QaReason::GateOnline => (ErrorCode::Denied, "当前阶段在线模型不可处理项目问答"),
        QaReason::InvalidOutput => (
            ErrorCode::QaModelFailed,
            "模型未返回可验证的问答结构，请检查模型能力",
        ),
        _ => (ErrorCode::QaModelFailed, "本轮未能取得模型回答"),
    };
    CommandError::new(code, text)
}

struct Events<'a> {
    project: String,
    conversation: String,
    turn: String,
    seq: u64,
    sink: QaSink<'a>,
    /// 最近报过的阶段。
    reached: Option<QaPhase>,
    /// 模型还在读资料时最近报过的进度。
    still_reading: Option<QaReading>,
}

impl<'a> Events<'a> {
    fn new(turn: &QaTurn, sink: QaSink<'a>) -> Self {
        Self {
            project: turn.project_id.clone(),
            conversation: turn.conversation_id.clone(),
            turn: turn.turn_id.clone(),
            seq: 0,
            sink,
            reached: None,
            still_reading: None,
        }
    }

    fn started(&mut self) {
        self.seq += 1;
        (self.sink)(QaStreamEvent::Started {
            project_id: self.project.clone(),
            conversation_id: self.conversation.clone(),
            turn_id: self.turn.clone(),
            seq: self.seq,
        });
    }

    fn phase(&mut self, phase: QaPhase, counts: &QaCounts) {
        self.reading(phase, counts, None);
    }

    /// 同一阶段里模型读资料的进度变了。
    fn reading(&mut self, phase: QaPhase, counts: &QaCounts, reading: Option<QaReading>) {
        self.reached = Some(phase);
        self.still_reading = reading;
        self.seq += 1;
        (self.sink)(QaStreamEvent::Phase {
            project_id: self.project.clone(),
            conversation_id: self.conversation.clone(),
            turn_id: self.turn.clone(),
            seq: self.seq,
            phase,
            counts: counts.clone(),
            reading,
        });
    }

    fn segment(
        &mut self,
        segment: &QaSegment,
        db: &Db,
        cancelled: &AtomicBool,
    ) -> Result<(), QaReason> {
        let event = QaStreamEvent::Segment {
            project_id: self.project.clone(),
            conversation_id: self.conversation.clone(),
            turn_id: self.turn.clone(),
            seq: self.seq + 1,
            segment: segment.clone(),
        };
        if serde_json::to_vec(&event).map_or(true, |bytes| bytes.len() > STREAM_EVENT_MAX_BYTES) {
            return Err(QaReason::InvalidOutput);
        }
        // 授权这次发布前直接读已提交的取消标记。快照先关闭，再调用适配层。
        match db.read(|view| qa::cancel_state(view, &self.turn)) {
            Ok(Some(QaCancelState::Requested)) => {}
            Ok(Some(QaCancelState::AlreadyRequested)) => {
                cancelled.store(true, Ordering::Relaxed);
                return Err(QaReason::Cancelled);
            }
            _ => return Err(QaReason::Interrupted),
        }
        if cancelled.load(Ordering::Relaxed) {
            return Err(QaReason::Cancelled);
        }
        self.seq += 1;
        (self.sink)(event);
        Ok(())
    }

    fn finished(&mut self, turn: &QaTurn) -> QaTerminal {
        let status = match turn.status {
            QaTurnStatus::Completed => QaTerminalStatus::Completed,
            QaTurnStatus::Cancelled => QaTerminalStatus::Cancelled,
            QaTurnStatus::TimedOut => QaTerminalStatus::TimedOut,
            QaTurnStatus::Failed => QaTerminalStatus::Failed,
            QaTurnStatus::Interrupted | QaTurnStatus::Running => QaTerminalStatus::Interrupted,
        };
        self.seq += 1;
        (self.sink)(QaStreamEvent::Finished {
            project_id: self.project.clone(),
            conversation_id: self.conversation.clone(),
            turn_id: self.turn.clone(),
            seq: self.seq,
            status,
            reason: turn.reason,
            counts: turn.counts.clone(),
        });
        QaTerminal {
            project_id: self.project.clone(),
            conversation_id: self.conversation.clone(),
            turn_id: self.turn.clone(),
            status,
            reason: turn.reason,
            counts: turn.counts.clone(),
        }
    }
}

#[cfg(test)]
mod scope_tests {
    use super::*;

    #[test]
    fn llm_007_qa_graph_subjects_do_not_limit_the_scope() {
        for about in [
            QaAbout::Mention { id: "m".into() },
            QaAbout::Entity { id: "e".into() },
            QaAbout::Relation { id: "r".into() },
        ] {
            assert!(selected_documents(Some(&about)).is_none());
        }
        assert!(selected_documents(None).is_none());
    }
}
