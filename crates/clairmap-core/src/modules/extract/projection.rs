//! 同一项目库快照中的遮挡证据。选择全部候选，不依赖实体仲裁或展示分页。

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use clairmap_contracts::common::Span;
use clairmap_contracts::ir::QualityFlag;
use clairmap_contracts::ontology::{EntityType, MentionPart};

use super::store::{self, StoredMention};
use crate::display::{self, MAX_RANGES, MAX_SOURCE_BYTES, Projected, Projection};
use crate::infra::db::{Query, SqlError, parse_enum};
use crate::infra::jobs::{self, JobKind, TaskState};
use crate::modules::parse;

const MAX_CANDIDATES: u32 = 20_000;
const MIN_REPEAT_CHARS: usize = 4;
// 限制单块内遍历候选和逐字比较的总工作量。超限时沿用整块遮挡及提示。
const MAX_MATCH_WORK: usize = 8 * MAX_SOURCE_BYTES;

#[derive(Default)]
struct Ranges {
    secret: Vec<Range<usize>>,
    url: Vec<Range<usize>>,
}

/// 一份当前文档的有界证据；没有证明覆盖时不生成此值。
#[derive(Default)]
pub(crate) struct SensitiveSpans {
    by_block: HashMap<String, Ranges>,
    // 长值按前四字节分组。短值用于判断是否还有未遮住的重复出现。
    repeated: HashMap<[u8; MIN_REPEAT_CHARS], HashSet<String>>,
    short: HashSet<String>,
}

impl SensitiveSpans {
    pub(crate) fn project<'a>(&self, block_id: &str, text: &'a str) -> (Projected<'a>, bool) {
        let plan = self.plan(block_id, text);
        let has_unmasked_short = self.has_unmasked_short(&plan, text, 0..text.len());
        (plan.full(), has_unmasked_short)
    }

    pub(super) fn plan<'a>(&self, block_id: &str, text: &'a str) -> Projection<'a> {
        let (secret, url) = self
            .by_block
            .get(block_id)
            .map_or((&[][..], &[][..]), |ranges| {
                (ranges.secret.as_slice(), ranges.url.as_slice())
            });
        if self.repeated.is_empty() {
            return Projection::new(text, secret, url);
        }
        let Some(mut repeated) = self.repeated_ranges(text) else {
            return Projection::closed();
        };
        repeated.extend_from_slice(secret);
        Projection::new(text, &repeated, url)
    }

    fn repeated_ranges(&self, text: &str) -> Option<Vec<Range<usize>>> {
        if text.len() > MAX_SOURCE_BYTES {
            return None;
        }
        let bytes = text.as_bytes();
        let mut budget = MAX_MATCH_WORK;
        let mut ranges: Vec<Range<usize>> = Vec::new();
        for (start, prefix) in bytes.windows(MIN_REPEAT_CHARS).enumerate() {
            let Some(values) = self.repeated.get(prefix) else {
                continue;
            };
            // 比剩余正文长的候选虽无需比较字节，也占用遍历预算。
            budget = budget.checked_sub(values.len())?;
            let mut end = start;
            for value in values {
                if let Some(candidate) = bytes[start..].get(..value.len()) {
                    budget = budget.checked_sub(value.len())?;
                    if candidate == value.as_bytes() {
                        end = end.max(start + value.len());
                    }
                }
            }
            if start == end {
                continue;
            }
            // 按起点扫描，立即合并相邻或重叠的匹配。UTF-8 字符串精确匹配后必在字符边界。
            if let Some(last) = ranges.last_mut()
                && start <= last.end
            {
                last.end = last.end.max(end);
            } else {
                if ranges.len() == MAX_RANGES {
                    return None;
                }
                ranges.push(start..end);
            }
        }
        Some(ranges)
    }

    pub(super) fn has_unmasked_short(
        &self,
        plan: &Projection<'_>,
        text: &str,
        window: Range<usize>,
    ) -> bool {
        if self.short.is_empty() || text.len() > MAX_SOURCE_BYTES {
            return false;
        }
        let Some(slice) = text.get(window.clone()) else {
            return false;
        };
        slice.char_indices().any(|(start, _)| {
            slice[start..]
                .char_indices()
                .take(MIN_REPEAT_CHARS - 1)
                .any(|(offset, ch)| {
                    let end = start + offset + ch.len_utf8();
                    self.short.contains(&slice[start..end])
                        && !plan.masks_any(&(window.start + start..window.start + end))
                })
        })
    }

    fn add(&mut self, row: StoredMention) -> Option<()> {
        let entity_type = parse_enum::<EntityType>(&row.entity_type)?;
        let whole = display::mask_whole(entity_type);
        if !whole && entity_type != EntityType::Url {
            return Some(());
        }
        let parts = parts(&row).ok()?;
        let main = Span {
            start: u32::try_from(row.span_start).ok()?,
            end: u32::try_from(row.span_end).ok()?,
        };
        // 多段 URL 无法单独验证每个 authority 或查询段：按整值遮挡。
        let secret = whole || !parts.is_empty();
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
        if whole && !row.raw.is_empty() {
            if row.raw.chars().nth(MIN_REPEAT_CHARS - 1).is_some() {
                let prefix = *row.raw.as_bytes().first_chunk()?;
                self.repeated.entry(prefix).or_default().insert(row.raw);
            } else {
                self.short.insert(row.raw);
            }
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
    for row in rows {
        if spans.add(row).is_none() {
            return Ok(None);
        }
    }
    Ok(Some(spans))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sec_012_repeat_scan_over_budget_masks_the_block() {
        let spans = SensitiveSpans {
            repeated: HashMap::from([(*b"XXXX", HashSet::from(["X".repeat(24)]))]),
            ..SensitiveSpans::default()
        };
        let text = "X".repeat(MAX_SOURCE_BYTES);
        let (projected, _) = spans.project("block", &text);
        assert!(projected.text == display::MASK);
        assert!(projected.incomplete);
    }
}
