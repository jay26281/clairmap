//! 会话配额以持久预留记录为准，成功结算退回未用的字节和用时。

use crate::infra::db::{Param, SqlError, Tx};

use super::super::Reservation;

pub(crate) fn reserve(
    tx: &mut Tx<'_>,
    turn: &str,
    conversation: &str,
    id: String,
    ordinal: u32,
    bytes: usize,
    ms: u64,
) -> Result<Option<Reservation>, SqlError> {
    let Some((attempts, used_bytes, used_ms)) = tx.query_view().query_opt(
        "SELECT tool_attempts, tool_read_bytes, tool_elapsed_ms FROM qa_conversation
         WHERE conversation_id = ?1 AND deleted = 0",
        &[conversation.into()],
        |row| Ok((row.get_i64(0)?, row.get_i64(1)?, row.get_i64(2)?)),
    )?
    else {
        return Ok(None);
    };
    if attempts >= 96 || used_bytes >= 2 * 1024 * 1024 || used_ms >= 600_000 {
        return Ok(None);
    }
    let bytes = (bytes as i64).min(2 * 1024 * 1024 - used_bytes);
    let ms = (ms as i64).min(600_000 - used_ms);
    let by = tx.client_id().to_owned();
    let hlc = tx.hlc_packed();
    tx.execute(
        "INSERT INTO qa_budget (reservation_id,turn_id,tool_ordinal,reserved_read_bytes,reserved_elapsed_ms,created_by,created_hlc)
         VALUES (?1,?2,?3,?4,?5,?6,?7)",
        &[id.as_str().into(), turn.into(), i64::from(ordinal).into(), bytes.into(), ms.into(), by.as_str().into(), hlc.into()],
    )?;
    tx.execute(
        "UPDATE qa_conversation SET tool_attempts=tool_attempts+1, tool_read_bytes=tool_read_bytes+?2,
         tool_elapsed_ms=tool_elapsed_ms+?3, updated_hlc=?4, updated_by=?5 WHERE conversation_id=?1",
        &[conversation.into(), bytes.into(), ms.into(), hlc.into(), by.as_str().into()],
    )?;
    Ok(Some(Reservation {
        id,
        bytes: bytes as usize,
        ms: ms as u64,
    }))
}

pub(crate) fn settle(
    tx: &mut Tx<'_>,
    r: &Reservation,
    conversation: &str,
    bytes: usize,
    ms: u64,
    admitted: usize,
) -> Result<(), SqlError> {
    let bytes = bytes.min(r.bytes);
    let ms = ms.min(r.ms);
    let by = tx.client_id().to_owned();
    let hlc = tx.hlc_packed();
    let changed = tx.execute(
        "UPDATE qa_budget SET read_bytes=?2,elapsed_ms=?3,admitted_bytes=?4,settled_hlc=?5,
         updated_hlc=?5,updated_by=?6 WHERE reservation_id=?1 AND settled_hlc IS NULL",
        &[
            r.id.as_str().into(),
            Param::from(bytes as i64),
            (ms as i64).into(),
            (admitted as i64).into(),
            hlc.into(),
            by.as_str().into(),
        ],
    )?;
    if changed == 1 {
        tx.execute(
            "UPDATE qa_conversation SET tool_read_bytes=tool_read_bytes-?2, tool_elapsed_ms=tool_elapsed_ms-?3,
             updated_hlc=?4, updated_by=?5 WHERE conversation_id=?1",
            &[conversation.into(), ((r.bytes-bytes) as i64).into(), ((r.ms-ms) as i64).into(), hlc.into(), by.as_str().into()],
        )?;
    }
    Ok(())
}
