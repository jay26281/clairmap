//! 每次联网独立取得名额。在 HTTP 写出之前，提交来源复核和出机审计。

use std::time::Instant;

use clairmap_contracts::{
    audit::AuditAction,
    cli::ErrorCode,
    llm_cmd::AddressClass,
    qa_cmd::{QaReason, QaTurn},
};
use sha2::{Digest, Sha256};

use super::{
    Failure, Run, about_write_error, check_about, check_about_read, check_confirmed_target, class,
    decision_error, elapsed, encode_sources, kind, new_id, storage,
};
use crate::{
    infra::db::{AuditDetail, OpSpec, SqlError, WriteError, hex_lower},
    modules::{
        llm::{
            dispatch::{Dispatch, Lane},
            qa::{SendError, Usage, idle_limit},
        },
        qa,
        resolve::EntityDecisionError,
    },
};

pub(super) struct Exchange {
    id: String,
    started: Instant,
    pub(super) reason: Option<QaReason>,
    /// 服务以 400 拒绝了请求。
    pub(super) bad_request: bool,
    /// 这次请求失败要用自己的话时给出：一直没数据、超出模型上下文。
    pub(super) own_words: Option<crate::commands::CommandError>,
}

impl Run<'_> {
    fn model_target_error(&self) -> Option<crate::commands::CommandError> {
        if !(self.bound_target || self.current)
            || self.model.current_for(self.global, self.model_selector)
        {
            return None;
        }
        Some(if self.bound_target {
            super::changed_model_target(self.current)
        } else {
            super::Rejection::Model.error()
        })
    }

    pub(super) fn attempt(
        &self,
        turn: &QaTurn,
        body: &str,
        max_body: usize,
        sink: &mut dyn FnMut(&[u8]) -> bool,
    ) -> Result<(Exchange, bool), Failure> {
        self.checkpoint()?;
        let id = new_id().map_err(storage)?;
        let started = Instant::now();
        let model = &turn.model;
        let dispatch = Dispatch::new(
            self.global,
            &model.config_id,
            self.model.slots(),
            self.session.via,
        )
        .map_err(|_| QaReason::ModelUnavailable)?;
        let detail = || {
            AuditDetail::new()
                .id("exchange_id", &id)
                .id("config_id", &model.config_id)
                .label("destination", kind(model.destination))
        };
        let spec = || OpSpec::new(AuditAction::QaSend, self.session.via).target(&turn.turn_id);
        let stop = || self.checkpoint().is_err();
        let mut denial = None;
        let mut audit_error = None;
        let mut request_error = None;
        let mut admitted = false;
        let mut confirmation_failure = None;
        let mut before = |address| {
            if let Some(error) = self.model_target_error() {
                confirmation_failure = self.current.then_some(super::Rejection::Model);
                request_error = Some(error);
                denial = Some(QaReason::ConfigurationChanged);
                return false;
            }
            let refusal = self.checkpoint().err().or_else(|| {
                (!self.model.current(self.global)).then_some(QaReason::ConfigurationChanged)
            });
            if let Some(reason) = refusal {
                denial = Some(reason);
                return false;
            }
            if let Err(reason) = self.check_sources() {
                match check_about_read(self.session, self.signer, turn.about.as_ref(), self.current)
                    .and_then(|split| {
                        check_confirmed_target(split, self.confirmed).map_err(decision_error)
                    }) {
                    Err(error)
                        if self.current
                            && matches!(
                                error.code,
                                ErrorCode::EntityIdSplit | ErrorCode::Conflict
                            ) =>
                    {
                        confirmation_failure = Some(super::Rejection::Entity);
                        request_error = Some(super::Rejection::Entity.error());
                        denial = Some(QaReason::SourceChanged);
                    }
                    Err(error) if error.code == ErrorCode::EntityIdSplit => {
                        request_error = Some(error);
                        denial = Some(QaReason::SourceChanged);
                    }
                    Err(error) => audit_error = Some(error),
                    Ok(()) => denial = Some(reason),
                }
                return false;
            }
            let values = match encode_sources(self.sources) {
                Ok(values) => values,
                Err(error) => {
                    audit_error = Some(error);
                    return false;
                }
            };
            let digest = hex_lower(&Sha256::digest(body.as_bytes()));
            let written = self.session.db.write(spec().detail(detail()), |tx| {
                let split = check_about(
                    &tx.query_view(),
                    self.session,
                    self.signer,
                    turn.about.as_ref(),
                    self.current,
                )?;
                let confirmed = split
                    .as_ref()
                    .is_some_and(|split| split.can_confirm_current());
                check_confirmed_target(split, self.confirmed)?;
                // 取消标记若先提交，整个准入事务回滚。
                if !qa::admit(tx, turn, &id, self.model.revision(), body, &digest, &values)? {
                    return Err(SqlError::invalid_input("问答已经停止").into());
                }
                let mut audit = detail()
                    .label("status", "admitted")
                    .label("address", address_label(address))
                    .count("request_bytes", body.len() as u64)
                    .count("source_count", values.len() as u64)
                    .count("project_items", values.len() as u64 + 1);
                if confirmed {
                    audit = audit
                        .flag("confirmed_current_side", true)
                        .label("confirmation_result", "verified");
                }
                tx.set_detail(audit);
                Ok(())
            });
            match written {
                Ok(()) => {
                    admitted = true;
                    true
                }
                Err(WriteError::Op(
                    EntityDecisionError::SplitId(_) | EntityDecisionError::Conflict,
                )) if self.current => {
                    confirmation_failure = Some(super::Rejection::Entity);
                    request_error = Some(super::Rejection::Entity.error());
                    denial = Some(QaReason::SourceChanged);
                    false
                }
                Err(WriteError::Op(error @ EntityDecisionError::SplitId(_))) => {
                    request_error = Some(decision_error(error));
                    denial = Some(QaReason::SourceChanged);
                    false
                }
                Err(error) => {
                    if matches!(
                        self.session
                            .db
                            .read(|view| qa::cancel_state(view, &turn.turn_id)),
                        Ok(Some(
                            clairmap_contracts::qa_cmd::QaCancelState::AlreadyRequested
                        ))
                    ) {
                        denial = Some(QaReason::Cancelled);
                    } else {
                        audit_error = Some(about_write_error(error));
                    }
                    false
                }
            }
        };
        let permit = if model.destination == clairmap_contracts::llm_cmd::LlmKind::Online {
            None
        } else {
            dispatch
                .acquire(Lane::Foreground, Some(self.deadline), &stop)
                .map_err(|_| QaReason::ModelUnavailable)?
        };
        // 等到名额后、建连前核对，避免旧服务离线时由连接错误盖过目标变化。
        let pre_connect_error = permit.as_ref().and_then(|_| self.model_target_error());
        let outcome = if pre_connect_error.is_some() {
            Err(SendError::Rejected)
        } else if permit.is_some() {
            self.model.send(
                self.global,
                body.as_bytes(),
                max_body,
                self.deadline,
                &stop,
                &mut before,
                sink,
            )
        } else if model.destination == clairmap_contracts::llm_cmd::LlmKind::Online {
            Err(SendError::Online)
        } else {
            Err(SendError::Cancelled)
        };
        if let Some(error) = pre_connect_error {
            confirmation_failure = self.current.then_some(super::Rejection::Model);
            request_error = Some(error);
            denial = Some(QaReason::ConfigurationChanged);
        }
        if outcome == Err(SendError::RateLimited) {
            dispatch
                .rate_limited()
                .map_err(|_| QaReason::ModelUnavailable)?;
        }
        drop(permit);
        if let Some(error) = audit_error {
            return Err(error.into());
        }
        let mut reason = denial.or_else(|| self.checkpoint().err()).or_else(|| {
            outcome.err().map(|err| match err {
                SendError::Cancelled => QaReason::Cancelled,
                SendError::Timeout => QaReason::Timeout,
                SendError::Online => QaReason::GateOnline,
                SendError::Invalid | SendError::Rejected | SendError::BadRequest => {
                    QaReason::InvalidOutput
                }
                SendError::ContextOverflow => QaReason::BudgetExceeded,
                SendError::RateLimited | SendError::Connection => QaReason::ModelFailed,
            })
        });
        if !admitted {
            let denied = reason.unwrap_or(QaReason::ModelFailed);
            reason = Some(denied);
            let mut denied_detail = detail()
                .label("status", "denied")
                .label("reason", class(denied));
            if request_error.as_ref().is_some_and(|error| {
                error
                    .advice
                    .as_ref()
                    .is_some_and(|advice| advice.code == super::MODEL_TARGET_ADVICE)
            }) {
                denied_detail = denied_detail.label("error_class", super::MODEL_TARGET_CHANGED);
            }
            if let Some(failure) = confirmation_failure {
                denied_detail = failure.audit(denied_detail);
            }
            self.session
                .db
                .write_recording_failure(spec().detail(denied_detail), |tx| {
                    qa::reject(tx, turn, &id, self.model.revision())
                })
                .map_err(storage)?;
        }
        if let Some(error) = request_error {
            return Err(Failure::Rejected(
                reason.unwrap_or(QaReason::SourceChanged),
                error,
            ));
        }
        let bad_request =
            reason == Some(QaReason::InvalidOutput) && outcome == Err(SendError::BadRequest);
        let idle = idle_limit();
        let own_words = match (reason, outcome) {
            // 到整轮期限的不算“没有回应”。
            (Some(QaReason::Timeout), Err(SendError::Timeout))
                if started.elapsed() >= idle && Instant::now() < self.deadline =>
            {
                Some((
                    ErrorCode::QaTimeout,
                    format!("模型服务 {} 秒没有回应", idle.as_secs()),
                ))
            }
            (Some(QaReason::BudgetExceeded), Err(SendError::ContextOverflow)) => Some((
                ErrorCode::QaLimit,
                "请求超过了模型的上下文上限，放不下。可缩短问题、新建对话，或换用上下文更大的模型。"
                    .to_string(),
            )),
            _ => None,
        }
        .map(|(code, message)| crate::commands::CommandError::new(code, message));
        Ok((
            Exchange {
                id,
                started,
                reason,
                bad_request,
                own_words,
            },
            admitted,
        ))
    }

    pub(super) fn close_exchange(
        &self,
        turn: &QaTurn,
        exchange: Exchange,
        verdict: Result<Option<&str>, QaReason>,
        usage: Usage,
    ) -> Result<(), Failure> {
        let ms = elapsed(exchange.started);
        let (status, reason, output) = match verdict {
            Ok(output) => ("done", None, output),
            Err(reason) => (
                if reason == QaReason::Cancelled {
                    "cancelled"
                } else {
                    "failed"
                },
                Some(class(reason)),
                None,
            ),
        };
        let mut detail = AuditDetail::new()
            .id("exchange_id", &exchange.id)
            .id("config_id", &turn.model.config_id)
            .label("destination", kind(turn.model.destination))
            .label("status", status)
            .count("elapsed_ms", ms);
        if let Some(reason) = reason {
            detail = detail.label("reason", reason);
        }
        if let Some(count) = usage.input {
            detail = detail.count("input_tokens", count);
        }
        if let Some(count) = usage.output {
            detail = detail.count("output_tokens", count);
        }
        let spec = OpSpec::new(AuditAction::LlmCall, self.session.via)
            .target(&turn.turn_id)
            .detail(detail);
        let close = |tx: &mut crate::infra::db::Tx<'_>| {
            qa::close_exchange(
                tx,
                &exchange.id,
                qa::ExchangeFinish {
                    status,
                    reason,
                    output,
                    elapsed_ms: ms,
                    input_tokens: usage.input,
                    output_tokens: usage.output,
                },
            )
        };
        if reason.is_some() {
            self.session.db.write_recording_failure(spec, close)
        } else {
            self.session.db.write(spec, close)
        }
        .map_err(storage)?;
        Ok(())
    }
}

fn address_label(address: AddressClass) -> &'static str {
    match address {
        AddressClass::Loopback => "loopback",
        AddressClass::Private => "private",
        AddressClass::Public => "public",
    }
}
