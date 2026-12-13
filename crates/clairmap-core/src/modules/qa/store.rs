//! 项目问答的私有存储。

use crate::infra::db::{Param, SqlError, Tx, parse_enum};
use crate::infra::ids::is_uuid_v7;

use super::{ExchangeFinish, InterruptedCall, InterruptedTurn, StoredTurn};

pub(super) fn interrupt_turn(
    tx: &mut Tx<'_>,
    op_id: &str,
) -> Result<Option<InterruptedTurn>, SqlError> {
    let client_id = tx.client_id().to_owned();
    let hlc = tx.hlc_packed();
    let turn_id = tx.query_opt(
        "UPDATE qa_turn SET status = 'interrupted', reason = 'interrupted', \
                            updated_by = ?2, updated_hlc = ?3 \
         WHERE op_id = ?1 AND status = 'running' AND deleted = 0 RETURNING turn_id",
        &[
            Param::from(op_id),
            Param::from(&client_id),
            Param::from(hlc),
        ],
        |row| row.get_text(0),
    )?;
    let Some(turn_id) = turn_id else {
        return Ok(None);
    };
    if !is_uuid_v7(&turn_id) {
        return Err(SqlError::row_shape(0));
    }
    let calls = tx.query_all(
        "SELECT exchange_id, config_id, destination FROM qa_exchange \
         WHERE turn_id = ?1 AND finished_hlc IS NULL AND deleted = 0 ORDER BY ordinal",
        &[Param::from(&turn_id)],
        |row| {
            let exchange_id = row.get_text(0)?;
            let config_id = row.get_text(1)?;
            if !is_uuid_v7(&exchange_id) || !is_uuid_v7(&config_id) {
                return Err(SqlError::row_shape(0));
            }
            Ok(InterruptedCall {
                exchange_id,
                config_id,
                destination: parse_enum(&row.get_text(2)?).ok_or_else(|| SqlError::row_shape(2))?,
            })
        },
    )?;
    tx.execute(
        "UPDATE qa_exchange SET status = 'interrupted', reason = 'interrupted', \
                                finished_hlc = ?3, model_output = NULL, updated_by = ?2, updated_hlc = ?3 \
         WHERE turn_id = ?1 AND finished_hlc IS NULL AND deleted = 0",
        &[Param::from(&turn_id), Param::from(&client_id), Param::from(hlc)],
    )?;
    // 已准入的负载及未结算的预算保持原状。
    Ok(Some(InterruptedTurn { turn_id, calls }))
}

use clairmap_contracts::{common::Hlc, qa_cmd::*};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::infra::db::{Query, Row};

fn encode(value: &impl Serialize) -> Result<String, SqlError> {
    serde_json::to_string(value).map_err(|_| SqlError::row_shape(0))
}

fn decode<T: DeserializeOwned>(row: &Row<'_>, column: usize) -> Result<T, SqlError> {
    serde_json::from_str(&row.get_text(column)?).map_err(|_| SqlError::row_shape(column))
}

fn symbol<T: DeserializeOwned>(row: &Row<'_>, column: usize) -> Result<T, SqlError> {
    parse_enum(&row.get_text(column)?).ok_or_else(|| SqlError::row_shape(column))
}

fn tag(value: &impl Serialize) -> Result<String, SqlError> {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .ok_or_else(|| SqlError::row_shape(0))
}

fn count(row: &Row<'_>, column: usize) -> Result<u64, SqlError> {
    u64::try_from(row.get_i64(column)?).map_err(|_| SqlError::row_shape(column))
}

const CONVERSATION_COLUMNS: &str = "c.conversation_id, c.title, c.created_hlc, c.activity_hlc,
    (SELECT COUNT(*) FROM qa_turn t WHERE t.conversation_id = c.conversation_id AND t.deleted = 0)";

fn conversation_row(project: &str, row: &Row<'_>) -> Result<QaConversation, SqlError> {
    let stamp = |column| Hlc::unpack(row.get_i64(column)?).map_err(|_| SqlError::row_shape(column));
    Ok(QaConversation {
        project_id: project.into(),
        conversation_id: row.get_text(0)?,
        title: row.get_text(1)?,
        created_hlc: stamp(2)?,
        updated_hlc: stamp(3)?,
        turn_count: count(row, 4)?,
    })
}

pub(crate) fn conversation(
    view: &Query<'_>,
    project: &str,
    id: &str,
) -> Result<Option<QaConversation>, SqlError> {
    view.query_opt(
        &format!("SELECT {CONVERSATION_COLUMNS} FROM qa_conversation c WHERE c.conversation_id = ?1 AND c.deleted = 0"),
        &[id.into()],
        |row| conversation_row(project, row),
    )
}

pub(crate) fn conversations(
    view: &Query<'_>,
    project: &str,
    before: (i64, &str),
    limit: u32,
) -> Result<Vec<(i64, QaConversation)>, SqlError> {
    view.query_all(
        &format!(
            "SELECT {CONVERSATION_COLUMNS} FROM qa_conversation c WHERE c.deleted = 0
                  AND (c.activity_hlc, c.conversation_id) < (?1, ?2)
                  ORDER BY c.activity_hlc DESC, c.conversation_id DESC LIMIT ?3"
        ),
        &[before.0.into(), before.1.into(), i64::from(limit).into()],
        |row| Ok((row.get_i64(3)?, conversation_row(project, row)?)),
    )
}

pub(crate) fn create(tx: &mut Tx<'_>, id: &str, title: &str) -> Result<(), SqlError> {
    let by = tx.client_id().to_owned();
    tx.execute(
        "INSERT INTO qa_conversation (conversation_id, title, activity_hlc, created_by, created_hlc)
         VALUES (?1, ?2, ?3, ?4, ?3)",
        &[id.into(), title.into(), tx.hlc_packed().into(), by.as_str().into()],
    )?;
    Ok(())
}

pub(crate) fn rename(tx: &mut Tx<'_>, id: &str, title: &str) -> Result<bool, SqlError> {
    let by = tx.client_id().to_owned();
    Ok(tx.execute(
        "UPDATE qa_conversation SET title = ?2, activity_hlc = ?3, updated_hlc = ?3, updated_by = ?4
         WHERE conversation_id = ?1 AND deleted = 0",
        &[id.into(), title.into(), tx.hlc_packed().into(), by.as_str().into()],
    )? == 1)
}

pub(crate) fn running(view: &Query<'_>, conversation: &str) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT EXISTS (SELECT 1 FROM qa_turn WHERE conversation_id = ?1 AND status = 'running' AND deleted = 0)",
        &[conversation.into()],
    )? != 0)
}

pub(crate) fn delete(tx: &mut Tx<'_>, id: &str) -> Result<bool, SqlError> {
    let by = tx.client_id().to_owned();
    let p = &[id.into(), tx.hlc_packed().into(), Param::from(by.as_str())];
    let deleted = tx.execute(
        "UPDATE qa_conversation SET deleted = 1, updated_hlc = ?2, updated_by = ?3
         WHERE conversation_id = ?1 AND deleted = 0",
        p,
    )? != 0;
    if deleted {
        for table in ["qa_segment", "qa_citation", "qa_exchange", "qa_budget"] {
            tx.execute(
                &format!("UPDATE {table} SET deleted = 1, updated_hlc = ?2, updated_by = ?3
                          WHERE deleted = 0 AND turn_id IN (SELECT turn_id FROM qa_turn WHERE conversation_id = ?1)"),
                p,
            )?;
        }
        tx.execute(
            "UPDATE qa_turn SET deleted = 1, updated_hlc = ?2, updated_by = ?3
             WHERE conversation_id = ?1 AND deleted = 0",
            p,
        )?;
    }
    Ok(deleted)
}

pub(crate) fn turn_page(
    view: &Query<'_>,
    conversation: &str,
    before: (i64, &str),
    limit: u32,
) -> Result<Vec<(i64, String)>, SqlError> {
    view.query_all(
        "SELECT created_hlc, turn_id FROM qa_turn WHERE conversation_id = ?1 AND deleted = 0
         AND (created_hlc, turn_id) < (?2, ?3) ORDER BY created_hlc DESC, turn_id DESC LIMIT ?4",
        &[
            conversation.into(),
            before.0.into(),
            before.1.into(),
            i64::from(limit).into(),
        ],
        |row| Ok((row.get_i64(0)?, row.get_text(1)?)),
    )
}

/// 提示上下文只从有提交答案的轮选择，未完成的轮不占历史限额。
pub(super) fn completed_context(
    view: &Query<'_>,
    conversation: &str,
    limit: u32,
) -> Result<Vec<String>, SqlError> {
    view.query_all(
        "SELECT turn_id FROM qa_turn
         WHERE conversation_id = ?1 AND deleted = 0 AND status = 'completed'
         ORDER BY created_hlc DESC, turn_id DESC LIMIT ?2",
        &[conversation.into(), i64::from(limit).into()],
        |row| row.get_text(0),
    )
}

pub(crate) fn turn(
    view: &Query<'_>,
    project: &str,
    id: &str,
) -> Result<Option<StoredTurn>, SqlError> {
    view.query_opt(
        "SELECT t.conversation_id, t.retry_of, t.question, t.about_json, t.status, t.model_snapshot_json,
                t.egress_attempted, t.reason, COALESCE(t.elapsed_ms, 0), t.counts_json, t.answer_kind,
                t.answer_gaps_json, t.queries_json, t.config_revision, t.context_turn_ids_json, t.source_versions_json
         FROM qa_turn t JOIN qa_conversation c ON t.conversation_id = c.conversation_id
         WHERE t.turn_id = ?1 AND t.deleted = 0 AND c.deleted = 0",
        &[id.into()],
        |row| {
            let answer = match row.get_opt_text(10)? {
                Some(kind) => {
                    let mut kind = parse_enum(&kind).ok_or_else(|| SqlError::row_shape(10))?;
                    let gaps: Vec<QaGap> = decode(row, 11)?;
                    if kind == QaAnswerKind::Limited && gaps.is_empty() {
                        kind = QaAnswerKind::Answered;
                    }
                    Some(QaAnswer {
                    kind,
                    label: QaAnswer::label(kind, &gaps),
                    gaps,
                    segments: view.query_all(
                        "SELECT text, citation_ids_json FROM qa_segment WHERE turn_id = ?1 AND deleted = 0 ORDER BY ordinal",
                        &[id.into()],
                        |row| Ok(QaSegment { text: row.get_text(0)?, citation_ids: decode(row, 1)? }),
                    )?,
                    })
                }
                None => None,
            };
            Ok(StoredTurn {
                turn: QaTurn {
                    project_id: project.into(),
                    conversation_id: row.get_text(0)?,
                    turn_id: id.into(),
                    retry_of: row.get_opt_text(1)?,
                    question: row.get_text(2)?,
                    about: row.get_opt_text(3)?.map(|s| serde_json::from_str(&s)).transpose()
                        .map_err(|_| SqlError::row_shape(3))?,
                    status: symbol(row, 4)?,
                    model: decode(row, 5)?,
                    egress_attempted: row.get_i64(6)? != 0,
                    reason: row.get_opt_text(7)?.map(|s| parse_enum(&s).ok_or_else(|| SqlError::row_shape(7))).transpose()?,
                    elapsed_ms: count(row, 8)?,
                    counts: decode(row, 9)?,
                    answer,
                    citations: citations(view, id)?,
                    queries: decode(row, 12)?,
                },
                revision: row.get_i64(13)?,
                context: decode(row, 14)?,
                sources: decode(row, 15)?,
            })
        },
    )
}

fn citations(view: &Query<'_>, id: &str) -> Result<Vec<QaCitation>, SqlError> {
    view.query_all(
        "SELECT citation_id, source_type, object_id, source_location_json
         FROM qa_citation WHERE turn_id = ?1 AND deleted = 0 ORDER BY citation_record_id",
        &[id.into()],
        |row| {
            Ok(QaCitation::Exact {
                citation_id: QaCitationId(row.get_text(0)?),
                source_type: symbol(row, 1)?,
                object_id: row.get_text(2)?,
                location: decode(row, 3)?,
                window: None,
                row_locations: Vec::new(),
                row_windows: Vec::new(),
            })
        },
    )
}

pub(crate) fn start(
    tx: &mut Tx<'_>,
    op: &str,
    qa: &QaTurn,
    revision: i64,
    context: &[String],
) -> Result<(), SqlError> {
    let by = tx.client_id().to_owned();
    let hlc = tx.hlc_packed();
    tx.execute(
        "INSERT INTO qa_turn (turn_id, conversation_id, op_id, retry_of, question, about_json,
         model_snapshot_json, config_revision, context_turn_ids_json, status, counts_json, created_by, created_hlc)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,'running',?10,?11,?12)",
        &[qa.turn_id.as_str().into(), qa.conversation_id.as_str().into(), op.into(), qa.retry_of.as_deref().into(),
          qa.question.as_str().into(), qa.about.as_ref().map(encode).transpose()?.as_deref().into(),
          encode(&qa.model)?.as_str().into(), revision.into(), encode(&context)?.as_str().into(),
          encode(&qa.counts)?.as_str().into(), by.as_str().into(), hlc.into()],
    )?;
    touch(tx, &qa.conversation_id)?;
    Ok(())
}

fn touch(tx: &mut Tx<'_>, conversation: &str) -> Result<(), SqlError> {
    let by = tx.client_id().to_owned();
    tx.execute(
        "UPDATE qa_conversation SET activity_hlc = ?2, updated_hlc = ?2, updated_by = ?3
         WHERE conversation_id = ?1 AND deleted = 0",
        &[
            conversation.into(),
            tx.hlc_packed().into(),
            by.as_str().into(),
        ],
    )?;
    Ok(())
}

pub(crate) fn cancel_state(view: &Query<'_>, id: &str) -> Result<Option<QaCancelState>, SqlError> {
    view.query_opt(
        "SELECT status, cancel_requested FROM qa_turn WHERE turn_id = ?1 AND deleted = 0",
        &[id.into()],
        |row| {
            Ok(if row.get_text(0)? != "running" {
                QaCancelState::Finished
            } else if row.get_i64(1)? != 0 {
                QaCancelState::AlreadyRequested
            } else {
                QaCancelState::Requested
            })
        },
    )
}

pub(crate) fn cancel(tx: &mut Tx<'_>, id: &str) -> Result<(), SqlError> {
    let by = tx.client_id().to_owned();
    tx.execute(
        "UPDATE qa_turn SET cancel_requested = 1, updated_hlc = ?2, updated_by = ?3
         WHERE turn_id = ?1 AND status = 'running' AND cancel_requested = 0 AND deleted = 0",
        &[id.into(), tx.hlc_packed().into(), by.as_str().into()],
    )?;
    Ok(())
}

pub(crate) fn finish(
    tx: &mut Tx<'_>,
    qa: &mut QaTurn,
    sources: &[Value],
    new_id: fn() -> Result<String, SqlError>,
) -> Result<(), SqlError> {
    match cancel_state(&tx.query_view(), &qa.turn_id)? {
        Some(QaCancelState::AlreadyRequested) => {
            qa.status = QaTurnStatus::Cancelled;
            qa.reason = Some(QaReason::Cancelled);
            qa.answer = None;
            qa.citations.clear();
            qa.counts.citation_count = 0;
        }
        Some(QaCancelState::Requested) => {}
        _ => return Err(SqlError::row_shape(0)),
    }
    let by = tx.client_id().to_owned();
    let hlc = tx.hlc_packed();
    let id = qa.turn_id.as_str();
    if let Some(answer) = &qa.answer {
        for (ordinal, segment) in answer.segments.iter().enumerate() {
            tx.execute(
                "INSERT INTO qa_segment (segment_id, turn_id, ordinal, text, citation_ids_json, created_by, created_hlc)
                 VALUES (?1,?2,?3,?4,?5,?6,?7)",
                &[new_id()?.as_str().into(), id.into(), (ordinal as i64).into(), segment.text.as_str().into(),
                  encode(&segment.citation_ids)?.as_str().into(), by.as_str().into(), hlc.into()],
            )?;
        }
        for citation in &qa.citations {
            let QaCitation::Exact {
                citation_id,
                source_type,
                object_id,
                location,
                ..
            } = citation
            else {
                return Err(SqlError::row_shape(0));
            };
            tx.execute(
                "INSERT INTO qa_citation (citation_record_id,turn_id,citation_id,source_type,object_id,source_location_json,created_by,created_hlc)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
                &[new_id()?.as_str().into(), id.into(), citation_id.0.as_str().into(), tag(source_type)?.as_str().into(),
                  object_id.as_str().into(), encode(location)?.as_str().into(), by.as_str().into(), hlc.into()],
            )?;
        }
    }
    tx.execute(
        "UPDATE qa_turn SET status=?2, reason=?3, elapsed_ms=?4, counts_json=?5, answer_kind=?6,
         answer_gaps_json=?7, queries_json=?8, source_versions_json=?9, updated_hlc=?10, updated_by=?11
         WHERE turn_id=?1 AND status='running' AND deleted=0",
        &[id.into(), tag(&qa.status)?.as_str().into(), qa.reason.map(|r| tag(&r)).transpose()?.as_deref().into(),
          (qa.elapsed_ms as i64).into(), encode(&qa.counts)?.as_str().into(),
          qa.answer.as_ref().map(|a| tag(&a.kind)).transpose()?.as_deref().into(),
          encode(&qa.answer.as_ref().map(|a| a.gaps.as_slice()).unwrap_or_default())?.as_str().into(),
          encode(&qa.queries)?.as_str().into(), encode(&sources)?.as_str().into(), hlc.into(), by.as_str().into()],
    )?;
    touch(tx, &qa.conversation_id)
}

pub(crate) fn admit(
    tx: &mut Tx<'_>,
    turn: &QaTurn,
    exchange: &str,
    revision: i64,
    payload: &str,
    digest: &str,
    sources: &[Value],
) -> Result<bool, SqlError> {
    if cancel_state(&tx.query_view(), &turn.turn_id)? != Some(QaCancelState::Requested) {
        return Ok(false);
    }
    insert_exchange(
        tx,
        turn,
        exchange,
        revision,
        Some(payload),
        Some(digest),
        sources,
    )?;
    let hlc = tx.hlc_packed();
    let by = tx.client_id().to_owned();
    tx.execute(
        "UPDATE qa_turn SET egress_attempted = 1, updated_hlc = ?2, updated_by = ?3 WHERE turn_id = ?1",
        &[turn.turn_id.as_str().into(), hlc.into(), by.as_str().into()],
    )?;
    Ok(true)
}

pub(crate) fn reject(
    tx: &mut Tx<'_>,
    turn: &QaTurn,
    exchange: &str,
    revision: i64,
) -> Result<(), SqlError> {
    insert_exchange(tx, turn, exchange, revision, None, None, &[])
}

fn insert_exchange(
    tx: &mut Tx<'_>,
    turn: &QaTurn,
    exchange: &str,
    revision: i64,
    payload: Option<&str>,
    digest: Option<&str>,
    sources: &[Value],
) -> Result<(), SqlError> {
    let model = &turn.model;
    let tool_version = model.retrieval.as_ref().map_or("qa-tools-v1", |version| {
        version.tool_contract_version.as_str()
    });
    let by = tx.client_id().to_owned();
    let hlc = tx.hlc_packed();
    tx.execute(
        "INSERT INTO qa_exchange (exchange_id,turn_id,ordinal,config_id,config_revision,protocol,model,
         template_version,tool_contract_version,structured,parameters_json,context_tokens,max_output_tokens,
         destination,input_digest,admitted_payload_json,source_versions_json,status,created_by,created_hlc)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?19,?9,?10,?11,?12,?13,?14,?15,?16,'sending',?17,?18)",
        &[exchange.into(), turn.turn_id.as_str().into(), i64::from(turn.counts.model_attempts).into(),
          model.config_id.as_str().into(), revision.into(), tag(&model.protocol)?.as_str().into(), model.model.as_str().into(),
          model.template_version.as_str().into(), tag(&model.structured)?.as_str().into(), encode(&model.parameters)?.as_str().into(),
          i64::from(model.parameters.context_tokens).into(), i64::from(model.parameters.max_output_tokens).into(),
          tag(&model.destination)?.as_str().into(), digest.into(), payload.into(), encode(&sources)?.as_str().into(),
          by.as_str().into(), hlc.into(), tool_version.into()],
    )?;
    Ok(())
}

pub(super) fn close_exchange(
    tx: &mut Tx<'_>,
    id: &str,
    finish: ExchangeFinish<'_>,
) -> Result<(), SqlError> {
    let by = tx.client_id().to_owned();
    let tokens = |n: Option<u64>| n.map(|n| i64::try_from(n).unwrap_or(i64::MAX));
    tx.execute(
        "UPDATE qa_exchange SET status=?2, reason=?3, model_output=?4, elapsed_ms=?5, finished_hlc=?6,
         updated_hlc=?6, updated_by=?7, input_tokens=?8, output_tokens=?9 WHERE exchange_id=?1 AND finished_hlc IS NULL",
        &[id.into(), finish.status.into(), finish.reason.into(), finish.output.into(), (finish.elapsed_ms as i64).into(),
          tx.hlc_packed().into(), by.as_str().into(), tokens(finish.input_tokens).into(),tokens(finish.output_tokens).into()],
    )?;
    Ok(())
}

pub(crate) use budget::{reserve, settle};

mod budget;
