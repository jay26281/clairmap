//! 按块 ID 读少数几个块。命中散在长资料里时，不必从头翻页。

use super::{IrBlock, ir_blocks, store};
use crate::infra::db::{Query, SqlError};

/// 一代里指定的块；其中有单元格时，连同所在表格的第 0 行。按 `seq` 升序，查不到的 ID 略过。
pub(crate) fn ir_blocks_picked(
    view: &Query<'_>,
    document_id: &str,
    generation: u32,
    ids: &[&str],
) -> Result<Vec<IrBlock>, SqlError> {
    let ids = serde_json::to_string(ids).map_err(|_| SqlError::row_shape(0))?;
    store::blocks_picked(view, document_id, generation, &ids).map(ir_blocks)
}
