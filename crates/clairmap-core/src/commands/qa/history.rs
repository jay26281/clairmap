//! 历史读取与会话操作。引用用原版本证明重新鉴权。

use std::sync::{Arc, atomic::AtomicBool};
use std::time::{Duration, Instant};

use clairmap_contracts::{audit::AuditAction, qa_cmd::*};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{
    CommandError, Confirmation, Engine, Reply, check_id, conflict, new_id, not_found, storage,
};
use crate::commands::{
    ingest::write_session,
    lifecycle::mutation_lock,
    qa_tools::{Proof, Tools},
    search::read_target,
};
use crate::infra::{
    db::{AuditDetail, OpSpec, Query, SqlError, hex_lower},
    ids::HmacIds,
};
use crate::modules::qa::{self, StoredTurn};

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Source {
    pub(super) citation: Option<QaCitationId>,
    pub(super) proof: Proof,
}

fn title(raw: &str) -> Result<&str, CommandError> {
    let text = raw.trim();
    if text.is_empty()
        || text.len() > 256
        || raw.chars().any(char::is_control)
        || text.contains(['\u{2028}', '\u{2029}'])
    {
        return Err(CommandError::usage(
            "会话标题须为不超过 256 字节的非空单行文本",
        ));
    }
    Ok(text)
}

pub(super) fn read<R>(
    engine: &Engine,
    selection: Option<&str>,
    f: impl FnOnce(&str, &Query<'_>, &HmacIds) -> Result<R, CommandError>,
) -> Result<R, CommandError> {
    let target = read_target(engine, selection)?;
    let db = target.open_current(engine, super::super::search::upgrades_on_read(engine))?;
    target.check_migrations(&db)?;
    let ids = HmacIds::new(target.keys()?.id_key());
    let result = db
        .read(|view| Ok(f(&target.project, view, &ids)))
        .map_err(storage)?;
    target.recheck()?;
    result
}

const CHANGE: AuditAction = AuditAction::QaConversationChange;

pub(super) fn create(
    engine: &Engine,
    params: QaCreateParams,
) -> Result<Reply<QaConversation>, CommandError> {
    let title = title(params.title.as_deref().unwrap_or("新对话"))?;
    let (_, session) = write_session(engine, params.project.as_deref(), CHANGE)?;
    let _lock = mutation_lock(engine, &session, CHANGE)?;
    let id = new_id().map_err(storage)?;
    let data = session
        .db
        .write(
            OpSpec::new(CHANGE, session.via)
                .target(&id)
                .detail(AuditDetail::new().label("op", "create")),
            |tx| {
                qa::create(tx, &id, title)?;
                qa::conversation(&tx.query_view(), &session.id, &id)?
                    .ok_or_else(|| SqlError::row_shape(0))
            },
        )
        .map_err(storage)?;
    Ok(Reply::ok(data))
}

pub(super) fn rename(
    engine: &Engine,
    params: QaRenameParams,
) -> Result<Reply<QaConversation>, CommandError> {
    check_id(&params.conversation_id)?;
    let title = title(&params.title)?;
    let id = &params.conversation_id;
    let (_, session) = write_session(engine, params.project.as_deref(), CHANGE)?;
    let _lock = mutation_lock(engine, &session, CHANGE)?;
    if session
        .db
        .read(|v| qa::conversation(v, &session.id, id))
        .map_err(storage)?
        .is_none()
    {
        return Err(not_found());
    }
    let data = session
        .db
        .write(
            OpSpec::new(CHANGE, session.via)
                .target(id)
                .detail(AuditDetail::new().label("op", "rename")),
            |tx| {
                qa::rename(tx, id, title)?;
                qa::conversation(&tx.query_view(), &session.id, id)?
                    .ok_or_else(|| SqlError::row_shape(0))
            },
        )
        .map_err(storage)?;
    Ok(Reply::ok(data))
}

pub(super) fn delete(
    engine: &Engine,
    params: QaDeleteParams,
) -> Result<Reply<QaDelete>, CommandError> {
    check_id(&params.conversation_id)?;
    let id = &params.conversation_id;
    let (_, session) = write_session(engine, params.project.as_deref(), CHANGE)?;
    let _lock = mutation_lock(engine, &session, CHANGE)?;
    if session.db.read(|v| qa::running(v, id)).map_err(storage)? {
        return Err(conflict());
    }
    let deleted = session
        .db
        .write(
            OpSpec::new(CHANGE, session.via)
                .target(id)
                .detail(AuditDetail::new().label("op", "delete")),
            |tx| qa::delete(tx, id),
        )
        .map_err(storage)?;
    if !deleted {
        return Err(not_found());
    }
    Ok(Reply::ok(QaDelete {
        conversation_id: params.conversation_id,
        deleted,
    }))
}

pub(super) fn confirm_delete(engine: &Engine, raw: &Value) -> Result<Confirmation, CommandError> {
    let params: QaDeleteParams =
        serde_json::from_value(raw.clone()).map_err(|_| CommandError::usage("会话删除参数无效"))?;
    check_id(&params.conversation_id)?;
    read(engine, params.project.as_deref(), |project, view, _| {
        let conversation = qa::conversation(view, project, &params.conversation_id)
            .map_err(storage)?
            .ok_or_else(not_found)?;
        if qa::running(view, &params.conversation_id).map_err(storage)? {
            return Err(conflict());
        }
        Ok(Confirmation {
            text: format!(
                "删除会话“{}”及其 {} 轮问答？",
                crate::text::safe_display(&conversation.title),
                conversation.turn_count
            ),
            params: json!({"project":project,"conversation_id":params.conversation_id}),
        })
    })
}

fn page_limit(limit: Option<u32>) -> Result<u32, CommandError> {
    let limit = limit.unwrap_or(20);
    if (1..=100).contains(&limit) {
        Ok(limit)
    } else {
        Err(CommandError::usage("每页条数须在 1–100 之间"))
    }
}

fn cursor(ids: &HmacIds, binding: &str, stamp: i64, id: &str) -> Result<String, CommandError> {
    let position = format!("{stamp}.{id}");
    let mac = ids
        .labelled("qa-history-v1", &[binding.as_bytes(), position.as_bytes()])
        .map_err(|_| {
            CommandError::new(
                clairmap_contracts::cli::ErrorCode::Internal,
                "无法签发问答游标",
            )
        })?;
    Ok(format!("{position}.{}", hex_lower(&mac)))
}

fn position<'a>(
    ids: &HmacIds,
    binding: &str,
    token: Option<&'a str>,
) -> Result<(i64, &'a str), CommandError> {
    let Some(token) = token else {
        return Ok((i64::MAX, ""));
    };
    let invalid = || CommandError::usage("问答游标无效或不属于此列表");
    if token.len() > 122 {
        return Err(invalid());
    }
    let (stamp, rest) = token.split_once('.').ok_or_else(invalid)?;
    let (id, _) = rest.split_once('.').ok_or_else(invalid)?;
    let stamp = stamp
        .parse::<i64>()
        .ok()
        .filter(|n| *n >= 0)
        .ok_or_else(invalid)?;
    if !crate::infra::ids::is_uuid_v7(id) || cursor(ids, binding, stamp, id)? != token {
        return Err(invalid());
    }
    Ok((stamp, id))
}

pub(super) fn list(engine: &Engine, params: QaListParams) -> Result<Reply<QaList>, CommandError> {
    let limit = page_limit(params.limit)?;
    read(engine, params.project.as_deref(), |project, view, ids| {
        let pos = position(ids, "list", params.cursor.as_deref())?;
        let mut rows = qa::conversations(view, project, pos, limit + 1).map_err(storage)?;
        let next_cursor = if rows.len() > limit as usize {
            rows.pop();
            let (stamp, item) = rows.last().ok_or_else(not_found)?;
            Some(cursor(ids, "list", *stamp, &item.conversation_id)?)
        } else {
            None
        };
        Ok(Reply::ok(QaList {
            conversations: rows.into_iter().map(|(_, row)| row).collect(),
            next_cursor,
        }))
    })
}

pub(super) fn show(engine: &Engine, params: QaShowParams) -> Result<Reply<QaShow>, CommandError> {
    check_id(&params.conversation_id)?;
    if let Some(turn) = &params.turn {
        check_id(turn)?;
        if params.limit.is_some() || params.cursor.is_some() {
            return Err(CommandError::usage("指定轮次时不可分页"));
        }
    }
    let limit = page_limit(params.limit)?;
    let (conversation, turns, next_cursor) =
        read(engine, params.project.as_deref(), |project, view, ids| {
            let id = &params.conversation_id;
            let conversation = qa::conversation(view, project, id)
                .map_err(storage)?
                .ok_or_else(not_found)?;
            let (ids_page, next) = if let Some(turn) = params.turn.as_ref() {
                (vec![turn.clone()], None)
            } else {
                let pos = position(ids, id, params.cursor.as_deref())?;
                let mut rows = qa::turn_page(view, id, pos, limit + 1).map_err(storage)?;
                let next = if rows.len() > limit as usize {
                    rows.pop();
                    rows.last()
                        .map(|(stamp, key)| cursor(ids, id, *stamp, key))
                        .transpose()?
                } else {
                    None
                };
                (rows.into_iter().map(|(_, key)| key).collect(), next)
            };
            let turns = ids_page
                .iter()
                .map(|turn| {
                    qa::turn(view, project, turn)
                        .map_err(storage)?
                        .filter(|row| row.turn.conversation_id == *id)
                        .ok_or_else(not_found)
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok((conversation, turns, next))
        })?;
    let tools = Tools::new(engine, &conversation.project_id)?;
    let deadline = Instant::now() + Duration::from_secs(10);
    let turns = turns
        .into_iter()
        .map(|row| {
            let sources = decode_sources(&row)?;
            let mut data = row.turn;
            for citation in &mut data.citations {
                *citation = recheck(citation.clone(), &sources, &tools, deadline);
            }
            Ok(data)
        })
        .collect::<Result<Vec<_>, CommandError>>()?;
    Ok(Reply::ok(QaShow {
        conversation,
        turns,
        next_cursor,
    }))
}

pub(super) fn cancel(
    engine: &Engine,
    params: QaCancelParams,
) -> Result<Reply<QaCancel>, CommandError> {
    check_id(&params.turn_id)?;
    let id = &params.turn_id;
    let (_, session) = write_session(engine, params.project.as_deref(), AuditAction::QaCancel)?;
    let _lock = mutation_lock(engine, &session, AuditAction::QaCancel)?;
    if session
        .db
        .read(|v| qa::cancel_state(v, id))
        .map_err(storage)?
        .is_none()
    {
        return Err(not_found());
    }
    let state = session
        .db
        .write(
            OpSpec::new(AuditAction::QaCancel, session.via).target(id),
            |tx| {
                let state = qa::cancel_state(&tx.query_view(), id)?
                    .ok_or_else(|| SqlError::row_shape(0))?;
                tx.set_detail(AuditDetail::new().label(
                    "status",
                    match state {
                        QaCancelState::Requested => "requested",
                        QaCancelState::AlreadyRequested => "already_requested",
                        QaCancelState::Finished => "finished",
                    },
                ));
                if state == QaCancelState::Requested {
                    qa::cancel(tx, id)?;
                }
                Ok::<_, SqlError>(state)
            },
        )
        .map_err(storage)?;
    Ok(Reply::ok(QaCancel {
        turn_id: params.turn_id,
        state,
    }))
}

pub(super) fn cite(
    engine: &Engine,
    params: QaCiteParams,
) -> Result<Reply<QaCitation>, CommandError> {
    check_id(&params.turn_id)?;
    if params.citation_id.0.len() > 48 {
        return Err(not_found());
    }
    let row = read(engine, params.project.as_deref(), |project, view, _| {
        qa::turn(view, project, &params.turn_id)
            .map_err(storage)?
            .ok_or_else(not_found)
    })?;
    let citation =
        row.turn
            .citations
            .iter()
            .find(|citation| match citation {
                QaCitation::Exact { citation_id, .. }
                | QaCitation::Unavailable { citation_id, .. } => *citation_id == params.citation_id,
            })
            .ok_or_else(not_found)?;
    let tools = Tools::new(engine, &row.turn.project_id)?;
    let mut citation = citation.clone();
    let QaCitation::Exact {
        citation_id,
        window,
        row_locations,
        row_windows,
        ..
    } = &mut citation
    else {
        return Ok(Reply::ok(citation));
    };
    let sources = decode_sources(&row)?;
    if let Some(source) = sources
        .iter()
        .find(|source| source.citation.as_ref() == Some(citation_id))
        && let Ok(Some(located)) =
            tools.citation_windows(&source.proof, Instant::now() + Duration::from_secs(10))
    {
        *window = located
            .iter()
            .find(|entry| !entry.excerpt.text.is_empty())
            .or(located.first())
            .cloned()
            .map(Box::new);
        if !source.proof.row_locations.is_empty() {
            row_locations.clone_from(&source.proof.row_locations);
            *row_windows = located;
        }
        return Ok(Reply::ok(citation));
    }
    Ok(Reply::ok(QaCitation::Unavailable {
        citation_id: citation_id.clone(),
        hint: QaCitationHint::SourceUnavailable,
    }))
}

pub(super) fn decode_sources(row: &StoredTurn) -> Result<Vec<Source>, CommandError> {
    row.sources
        .iter()
        .map(|value| {
            serde_json::from_value(value.clone()).map_err(|_| storage(SqlError::row_shape(0)))
        })
        .collect()
}

fn recheck(
    mut citation: QaCitation,
    sources: &[Source],
    tools: &Tools,
    deadline: Instant,
) -> QaCitation {
    if let QaCitation::Exact {
        citation_id,
        row_locations,
        ..
    } = &mut citation
    {
        if let Some(source) = sources
            .iter()
            .find(|source| source.citation.as_ref() == Some(citation_id))
            && tools
                .check_proofs(
                    std::slice::from_ref(&source.proof),
                    deadline,
                    Arc::new(AtomicBool::new(false)),
                )
                .unwrap_or(false)
        {
            row_locations.clone_from(&source.proof.row_locations);
        } else {
            return QaCitation::Unavailable {
                citation_id: citation_id.clone(),
                hint: QaCitationHint::SourceUnavailable,
            };
        }
    }
    citation
}
