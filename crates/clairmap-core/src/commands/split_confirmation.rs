//! 问答和导出的拆分确认只在签发的项目和客户端内有效。

use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use clairmap_contracts::{
    audit::Via,
    cli::{CommandAdvice, ErrorCode},
};
use serde_json::{Value, json};

use super::{ArgSpec, CommandError};
use crate::{
    Engine,
    infra::{
        db::{AuditDetail, enum_text},
        ids::{HmacIds, IdError, uuid_v7},
    },
    modules::resolve::SplitId,
};

pub(super) const FIELD: &str = "current_confirmation";
pub(super) const DEADLINE_FIELD: &str = "current_confirmation_deadline_ms";
pub(super) const ARG: ArgSpec = ArgSpec::option(FIELD, "凭据", "本客户端的拆分确认凭据");
const LIFETIME_MS: u64 = 300_000;
const BODY_BYTES: usize = 8 + 16;
const TAG_BYTES: usize = 32;
const TOKEN_BYTES: usize = BODY_BYTES + TAG_BYTES;
const TOKEN_CHARS: usize = 75;
const LABEL: &str = "split-confirmation-session-v2";
type Tag = [u8; TAG_BYTES];

#[cfg(test)]
thread_local! {
    static EXPIRE_NEXT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub(crate) fn expire_next_confirmation_for_test() {
    EXPIRE_NEXT.with(|flag| flag.set(true));
}

pub(super) struct Request {
    entity: Value,
    inputs: Inputs,
}

pub(super) struct Issued {
    pub credential: String,
    /// 距签发命令开始执行的单调毫秒数。
    pub deadline_ms: u64,
}

enum Inputs {
    Qa { model: Value, question: Value },
    Export(Value),
}

impl Request {
    pub(super) fn qa(split: &SplitId, model: Value, question: Value) -> Self {
        Self {
            entity: json!([split.requested, split.current]),
            inputs: Inputs::Qa { model, question },
        }
    }

    pub(super) fn export(split: &SplitId, inputs: Value) -> Self {
        Self {
            entity: json!([split.requested, split.current]),
            inputs: Inputs::Export(inputs),
        }
    }

    fn fingerprint(&self, ids: &HmacIds) -> Result<Proof, CommandError> {
        let tag = |label, value: &Value| {
            let mut canonical = value.clone();
            canonical.sort_all_objects();
            let bytes = serde_json::to_vec(&canonical).map_err(|_| unavailable())?;
            ids.labelled(label, &[&bytes]).map_err(|_| unavailable())
        };
        let inputs = match &self.inputs {
            Inputs::Qa { model, question } => Fingerprints::Qa {
                model: tag("split-confirmation-model", model)?,
                question: tag("split-confirmation-question", question)?,
            },
            Inputs::Export(options) => {
                Fingerprints::Export(tag("split-confirmation-export", options)?)
            }
        };
        Ok(Proof {
            entity: tag("split-confirmation-entity", &self.entity)?,
            inputs,
        })
    }

    pub(super) fn issue(
        &self,
        engine: &Engine,
        project: &str,
        ids: &HmacIds,
        command_started: Instant,
    ) -> Result<Issued, CommandError> {
        let ledger = ledger().map_err(|_| unavailable())?;
        let (credential, expires) =
            ledger.issue_at(ids, Scope::new(engine, project), self, ledger.now())?;
        let deadline_ms = ledger.command_deadline(expires, command_started)?;
        Ok(Issued {
            credential,
            deadline_ms,
        })
    }
}

pub(super) struct Proof {
    entity: Tag,
    inputs: Fingerprints,
}

enum Fingerprints {
    Qa { model: Tag, question: Tag },
    Export(Tag),
}

impl Proof {
    pub(super) fn verify(&self, ids: &HmacIds, request: Option<&Request>) -> Result<(), Rejection> {
        let now = request
            .ok_or(Rejection::Entity)?
            .fingerprint(ids)
            .map_err(|_| Rejection::Invalid)?;
        if self.entity != now.entity {
            return Err(Rejection::Entity);
        }
        match (&self.inputs, now.inputs) {
            (
                Fingerprints::Qa { model, question },
                Fingerprints::Qa {
                    model: actual,
                    question: actual_question,
                },
            ) => {
                if *model != actual {
                    return Err(Rejection::Model);
                }
                if *question != actual_question {
                    return Err(Rejection::Question);
                }
            }
            (Fingerprints::Export(options), Fingerprints::Export(actual)) => {
                if *options != actual {
                    return Err(Rejection::ExportOptions);
                }
            }
            _ => return Err(Rejection::Operation),
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Scope<'a> {
    project: &'a str,
    via: Via,
    window: &'a str,
}

impl<'a> Scope<'a> {
    fn new(engine: &'a Engine, project: &'a str) -> Self {
        Self {
            project,
            via: engine.via,
            window: &engine.confirmation_window,
        }
    }
}

struct Grant {
    expires: u64,
    // 取走时保留耗用记录至过期，以便区分凭据被使用和作用域不符。
    proof: Option<Proof>,
}

struct Ledger {
    start: Instant,
    process: String,
    grants: Mutex<HashMap<Tag, Grant>>,
}

fn ledger() -> Result<&'static Ledger, IdError> {
    static LEDGER: OnceLock<Result<Ledger, IdError>> = OnceLock::new();
    LEDGER
        .get_or_init(|| {
            Ok(Ledger {
                start: Instant::now(),
                process: uuid_v7()?,
                grants: Mutex::new(HashMap::new()),
            })
        })
        .as_ref()
        .map_err(|error| *error)
}

impl Ledger {
    fn now(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn command_deadline(
        &self,
        expires: u64,
        command_started: Instant,
    ) -> Result<u64, CommandError> {
        let cutoff = self
            .start
            .checked_add(Duration::from_millis(expires))
            .ok_or_else(unavailable)?;
        u64::try_from(
            cutoff
                .saturating_duration_since(command_started)
                .as_millis(),
        )
        .map_err(|_| unavailable())
    }

    fn issue_at(
        &self,
        ids: &HmacIds,
        scope: Scope<'_>,
        request: &Request,
        now: u64,
    ) -> Result<(String, u64), CommandError> {
        let lifetime = LIFETIME_MS;
        #[cfg(test)]
        let lifetime = if EXPIRE_NEXT.with(|flag| flag.replace(false)) {
            0
        } else {
            lifetime
        };
        let expires = now.checked_add(lifetime).ok_or_else(unavailable)?;
        let nonce = uuid_v7().map_err(|_| unavailable())?;
        let nonce = uuid::Uuid::try_parse(&nonce).map_err(|_| unavailable())?;
        let mut bytes = [0; TOKEN_BYTES];
        bytes[..8].copy_from_slice(&expires.to_be_bytes());
        bytes[8..BODY_BYTES].copy_from_slice(nonce.as_bytes());
        let payload = URL_SAFE_NO_PAD.encode(&bytes[..BODY_BYTES]);
        let via = enum_text(&scope.via).ok_or_else(unavailable)?;
        let parts = [
            self.process.as_bytes(),
            scope.project.as_bytes(),
            via.as_bytes(),
            scope.window.as_bytes(),
            payload.as_bytes(),
        ];
        let tag = ids.labelled(LABEL, &parts).map_err(|_| unavailable())?;
        bytes[BODY_BYTES..].copy_from_slice(&tag);
        let proof = request.fingerprint(ids)?;
        let mut grants = self.grants.lock().map_err(|_| unavailable())?;
        grants.retain(|_, grant| grant.expires > now);
        if grants.contains_key(&tag) {
            return Err(unavailable());
        }
        grants.insert(
            tag,
            Grant {
                expires,
                proof: Some(proof),
            },
        );
        Ok((URL_SAFE_NO_PAD.encode(bytes), expires))
    }

    fn take_at(
        &self,
        ids: &HmacIds,
        scope: Scope<'_>,
        credential: &str,
        now: u64,
    ) -> Result<Proof, Rejection> {
        if credential.len() != TOKEN_CHARS {
            return Err(Rejection::Invalid);
        }
        let bytes = URL_SAFE_NO_PAD
            .decode(credential)
            .map_err(|_| Rejection::Invalid)?;
        let bytes: [u8; TOKEN_BYTES] = bytes.try_into().map_err(|_| Rejection::Invalid)?;
        let (body, tag) = bytes.split_at(BODY_BYTES);
        let payload = URL_SAFE_NO_PAD.encode(body);
        let via = enum_text(&scope.via).ok_or(Rejection::Invalid)?;
        let parts = [
            self.process.as_bytes(),
            scope.project.as_bytes(),
            via.as_bytes(),
            scope.window.as_bytes(),
            payload.as_bytes(),
        ];
        if !ids.labelled_verifies(LABEL, &parts, tag).unwrap_or(false) {
            return Err(Rejection::Scope);
        }
        let expires = u64::from_be_bytes(body[..8].try_into().expect("到期编码长度固定"));
        if now >= expires {
            return Err(Rejection::Expired);
        }
        let mut grants = self.grants.lock().map_err(|_| Rejection::Invalid)?;
        grants.retain(|_, grant| grant.expires > now);
        grants
            .get_mut(tag)
            .and_then(|grant| grant.proof.take())
            .ok_or(Rejection::Used)
    }
}

pub(super) fn take(
    engine: &Engine,
    project: &str,
    ids: &HmacIds,
    current: bool,
    credential: Option<&str>,
) -> Result<Option<Proof>, Rejection> {
    let Some(credential) = credential else {
        return if current {
            Err(Rejection::Missing)
        } else {
            Ok(None)
        };
    };
    let ledger = ledger().map_err(|_| Rejection::Invalid)?;
    // 先认证作用域并消耗，再检查重试开关。缺少开关也算提交了一次凭据。
    let proof = ledger.take_at(ids, Scope::new(engine, project), credential, ledger.now())?;
    if !current {
        return Err(Rejection::MissingCurrent);
    }
    Ok(Some(proof))
}

pub(super) fn unavailable() -> CommandError {
    CommandError::new(ErrorCode::Internal, "无法生成拆分确认凭据")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Rejection {
    Missing,
    MissingCurrent,
    Invalid,
    Expired,
    Used,
    Scope,
    Model,
    Question,
    Entity,
    ExportOptions,
    Operation,
}

impl Rejection {
    pub(super) fn label(self) -> &'static str {
        if matches!(self, Self::Missing | Self::MissingCurrent) {
            "missing"
        } else {
            "mismatch"
        }
    }

    fn item(self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::MissingCurrent => "missing_current",
            Self::Invalid => "invalid",
            Self::Expired => "expired",
            Self::Used => "used",
            Self::Scope => "project_or_client",
            Self::Model => "model_configuration",
            Self::Question => "question",
            Self::Entity => "entity",
            Self::ExportOptions => "export_options",
            Self::Operation => "operation",
        }
    }

    pub(super) fn audit(self, detail: AuditDetail) -> AuditDetail {
        detail
            .label("confirmation_result", self.label())
            .label("confirmation_reason", self.item())
    }

    pub(super) fn error(self) -> CommandError {
        let reason = match self {
            Self::Missing => "缺少本次请求的拆分确认凭据",
            Self::MissingCurrent => "提交拆分确认凭据时须同时选择按当前一方执行",
            Self::Invalid => "拆分确认凭据无效",
            Self::Expired => "拆分确认凭据已过期",
            Self::Used => "拆分确认凭据已用过",
            Self::Scope => "拆分确认凭据不属于本项目或客户端",
            Self::Model => "确认之后模型配置变了",
            Self::Question => "确认之后题目或原轮变了",
            Self::Entity => "确认之后实体编号或去向变了",
            Self::ExportOptions => "确认之后导出选项或筛选变了",
            Self::Operation => "拆分确认凭据对应的操作变了",
        };
        CommandError::new(ErrorCode::Conflict, format!("{reason}，请重新确认"))
            .with_advice(
                CommandAdvice::new("entity.confirmation_rejected", reason)
                    .with_param("confirmation_reason", self.item()),
            )
            .with_hint("在当前客户端按现有参数重新发起，再核对当前一方。")
    }
}

#[cfg(test)]
mod tests;
