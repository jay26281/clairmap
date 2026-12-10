//! 项目问答的私有存储。

use crate::infra::db::{Param, SqlError, Tx, parse_enum};
use crate::infra::ids::is_uuid_v7;

use super::{InterruptedCall, InterruptedTurn};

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
