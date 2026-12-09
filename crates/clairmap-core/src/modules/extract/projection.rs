//! 同一项目库快照中的遮挡证据。选择全部候选，不依赖实体仲裁或展示分页。

use std::collections::HashMap;
use std::ops::Range;

use clairmap_contracts::common::Span;
use clairmap_contracts::ir::QualityFlag;
use clairmap_contracts::ontology::{EntityType, MentionPart};

use super::store::{self, StoredMention};
use crate::display::{self, Projected, Projection};
use crate::infra::db::{Query, SqlError, parse_enum};
use crate::infra::jobs::{self, JobKind, TaskState};
use crate::modules::parse;

const MAX_CANDIDATES: u32 = 20_000;

#[derive(Default)]
struct Ranges {
    secret: Vec<Range<usize>>,
    url: Vec<Range<usize>>,
}

/// 一份当前文档的有界证据；没有证明覆盖时不生成此值。
#[derive(Default)]
pub(crate) struct SensitiveSpans {
    by_block: HashMap<String, Ranges>,
}

impl SensitiveSpans {
    pub(crate) fn project<'a>(&self, block_id: &str, text: &'a str) -> Projected<'a> {
        self.plan(block_id, text).full()
    }

    pub(super) fn plan<'a>(&self, block_id: &str, text: &'a str) -> Projection<'a> {
        match self.by_block.get(block_id) {
            Some(ranges) => Projection::new(text, &ranges.secret, &ranges.url),
            None => Projection::new(text, &[], &[]),
        }
    }

    fn add(&mut self, row: &StoredMention) -> Option<()> {
        let entity_type = parse_enum::<EntityType>(&row.entity_type)?;
        let secret = display::mask_whole(entity_type);
        if !secret && entity_type != EntityType::Url {
            return Some(());
        }
        let parts = parts(row).ok()?;
        let main = Span {
            start: u32::try_from(row.span_start).ok()?,
            end: u32::try_from(row.span_end).ok()?,
        };
        // 多段 URL 无法单独验证每个 authority 或查询段：按整值遮挡。
        let secret = secret || !parts.is_empty();
        for (block, span) in std::iter::once((row.block_id.as_str(), main))
            .chain(parts.iter().map(|part| (part.block_id.as_str(), part.span)))
        {
            if span.start >= span.end {
                return None;
            }
            let ranges = self.by_block.entry(block.to_owned()).or_default();
            let target = if secret {
                &mut ranges.secret
            } else {
                &mut ranges.url
            };
            target.push(span.start as usize..span.end as usize);
        }
        Some(())
    }
}

pub(super) fn parts(row: &StoredMention) -> Result<Vec<MentionPart>, SqlError> {
    row.parts
        .as_deref()
        .map(|parts| serde_json::from_str(parts).map_err(|_| SqlError::row_shape(5)))
        .transpose()
        .map(Option::unwrap_or_default)
}

/// 检查使用者刚读的代次与已完成抽取一致，且没有已知截断、缺块或存储弃行。
pub(crate) fn document_spans(
    view: &Query<'_>,
    document: &str,
    generation: u32,
) -> Result<Option<SensitiveSpans>, SqlError> {
    let Some(state) = store::state_of(view, document)?.filter(|state| {
        state.parse_generation == generation && !state.truncated && state.dropped == 0
    }) else {
        return Ok(None);
    };
    if !jobs::latest_task_of(view, JobKind::Extract, document)?
        .is_some_and(|task| task.state == TaskState::Done && task.task_id == state.task_id)
    {
        return Ok(None);
    }
    let current = parse::detail_parts(view, document, None, None)?.parse;
    if !current.is_some_and(|head| {
        head.generation == generation
            && head.state == "current"
            && head.omitted_blocks == 0
            && head.omitted_bytes == 0
            && !head.quality.contains(&QualityFlag::Truncated)
    }) {
        return Ok(None);
    }
    let rows = store::active_for_document(view, document, MAX_CANDIDATES + 1)?;
    if rows.len() > MAX_CANDIDATES as usize {
        return Ok(None);
    }
    let mut spans = SensitiveSpans::default();
    for row in &rows {
        if spans.add(row).is_none() {
            return Ok(None);
        }
    }
    Ok(Some(spans))
}
