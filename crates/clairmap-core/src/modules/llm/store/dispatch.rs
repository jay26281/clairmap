//! 配置级调度的持久时间状态。

use crate::infra::db::{Param, Query, SqlError, Tx};

pub(in crate::modules::llm) fn times(
    view: &Query<'_>,
    config: &str,
) -> Result<(i64, i64), SqlError> {
    Ok(view
        .query_opt(
            "SELECT next_start_ms, backoff_until_ms FROM llm_dispatch WHERE config_id = ?1",
            &[config.into()],
            |row| Ok((row.get_i64(0)?, row.get_i64(1)?)),
        )?
        .unwrap_or_default())
}

pub(in crate::modules::llm) fn set_times(
    tx: &mut Tx<'_>,
    config: &str,
    start: i64,
    backoff: i64,
) -> Result<(), SqlError> {
    tx.execute(
        "INSERT INTO llm_dispatch (config_id, next_start_ms, backoff_until_ms) VALUES (?1, ?2, ?3) \
         ON CONFLICT (config_id) DO UPDATE SET next_start_ms = excluded.next_start_ms, \
         backoff_until_ms = excluded.backoff_until_ms",
        &[
            Param::from(config),
            Param::from(start),
            Param::from(backoff),
        ],
    )?;
    Ok(())
}
