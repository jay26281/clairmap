//! `clairmap.ppt`：ppt、pps、dps（OLE 的 `PowerPoint Document` 流，ADR-0038 D81 第 5 点、D82 第 4 点）。

use clairmap_contracts::ir::QualityFlag;
use clairmap_contracts::worker::{DoneStats, DoneStatus};

use super::emit::ChildSink;
use super::input::{BlockSource, SeekableInput};
use super::{Outcome, ParserContext};
use crate::frame::{ConnError, IrSink};
use crate::kinds::text::blocks::BlockEmitter;

/// 解析一份文档。
pub(crate) fn parse<S, Sink, Children>(
    _source: &mut SeekableInput<S>,
    _emitter: &mut BlockEmitter<'_, Sink>,
    _sink: &mut Sink,
    _children: &mut Children,
    _context: &ParserContext<'_>,
) -> Result<Outcome, ConnError>
where
    S: BlockSource,
    Sink: IrSink,
    Children: ChildSink,
{
    Ok(Outcome {
        status: DoneStatus::Ok,
        redirect_to: None,
        quality: vec![QualityFlag::PartialFailure],
        stats: DoneStats::default(),
        password_index: None,
    })
}
