//! 按块 ID 读块的 SQL。

use super::{BLOCK_COLUMNS, BlockRow, block_row};
use crate::infra::db::{Query, SqlError};

/// `ids` 是块 ID 的 JSON 数组。没有单元格时，查表头的那一半不扫描块表。
pub(crate) fn blocks_picked(
    view: &Query<'_>,
    document_id: &str,
    generation: u32,
    ids: &str,
) -> Result<Vec<BlockRow>, SqlError> {
    view.query_all(
        &format!(
            "WITH picked AS MATERIALIZED (SELECT seq, parent_seq FROM prs_block \
               WHERE document_id = ?1 AND generation = ?2 \
                 AND block_id IN (SELECT value FROM json_each(?3))) \
             SELECT {BLOCK_COLUMNS} FROM prs_block WHERE document_id = ?1 AND generation = ?2 \
               AND seq IN (SELECT seq FROM picked UNION \
                 SELECT h.seq FROM prs_block h WHERE h.document_id = ?1 AND h.generation = ?2 \
                   AND EXISTS (SELECT 1 FROM picked WHERE parent_seq IS NOT NULL) \
                   AND h.parent_seq IN (SELECT parent_seq FROM picked) \
                   AND h.kind = 'table_cell' AND h.attrs ->> '$.row' = 0) \
             ORDER BY seq"
        ),
        &[document_id.into(), generation.into(), ids.into()],
        block_row,
    )
}
