//! 按资料聚合已核对的窗口。先选词距最短的区间，再从中挑能覆盖各查询组的原文。

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::{
    location::{LocationField, SourceLocation},
    search::{ByteRange, LocatedTextHit},
};

const MAX_PER_DOCUMENT: usize = 8;

pub(super) struct Witness {
    pub(super) hit: LocatedTextHit,
    pub(super) groups: u16,
}

impl Witness {
    fn anchor(&self) -> (u64, &str, LocationField, ByteRange) {
        let fallback = ByteRange {
            start: self.hit.excerpt.start,
            end: self.hit.excerpt.end,
        };
        match &self.hit.location {
            SourceLocation::Block {
                block_seq,
                block_id,
                field,
                range,
                ..
            } => (
                u64::from(block_seq.unwrap_or_default()) + 1,
                block_id,
                *field,
                range.unwrap_or(fallback),
            ),
            SourceLocation::Note {
                version_id,
                field,
                range,
                ..
            } => (1, version_id, *field, range.unwrap_or(fallback)),
            SourceLocation::Provenance {
                provenance_id,
                field,
                range,
                ..
            } => (0, provenance_id, *field, range.unwrap_or(fallback)),
        }
    }

    fn key(&self) -> (u64, &str, u8, usize, usize) {
        let (block, source, field, range) = self.anchor();
        (block, source, field as u8, range.start, range.end)
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Distance {
    blocks: u64,
    crosses_field: bool,
    bytes: usize,
}

fn best_span(windows: &[Witness], all: u16) -> Option<(Distance, std::ops::RangeInclusive<usize>)> {
    let mut best = None;
    for (start, first) in windows.iter().enumerate() {
        let (block, source, field, range) = first.anchor();
        let mut covered = 0;
        let mut right = range.end;
        for (end, last) in windows.iter().enumerate().skip(start) {
            covered |= last.groups;
            let (next_block, next_source, next_field, next_range) = last.anchor();
            right = right.max(next_range.end);
            if covered == all {
                let blocks = next_block - block;
                let crosses_field = blocks == 0 && (source, field) != (next_source, next_field);
                let bytes = if blocks == 0 && !crosses_field && all.count_ones() > 1 {
                    right - range.start
                } else {
                    0
                };
                let distance = Distance {
                    blocks,
                    crosses_field,
                    bytes,
                };
                if best.as_ref().is_none_or(|(prior, _)| distance < *prior) {
                    best = Some((distance, start..=end));
                }
                break;
            }
        }
    }
    best
}

pub(super) fn flatten(
    documents: BTreeMap<String, Vec<Witness>>,
    all: u16,
) -> (Vec<LocatedTextHit>, bool) {
    let mut ranked = Vec::new();
    let mut truncated = false;
    for (document, mut windows) in documents {
        windows.sort_by(|a, b| a.key().cmp(&b.key()));
        windows.dedup_by(|next, prior| {
            if next.key() == prior.key() {
                prior.groups |= next.groups;
                true
            } else {
                false
            }
        });
        let Some((distance, span)) = best_span(&windows, all) else {
            continue;
        };
        let blocks = windows
            .iter()
            .map(|row| row.anchor().0)
            .collect::<BTreeSet<_>>()
            .len();
        let mut covered = 0;
        let mut selected = Vec::new();
        let mut extras = Vec::new();
        for (index, row) in windows.into_iter().enumerate() {
            if span.contains(&index) && row.groups & !covered != 0 {
                covered |= row.groups;
                selected.push(row.hit);
            } else {
                extras.push(row.hit);
            }
        }
        let remaining = MAX_PER_DOCUMENT - selected.len();
        truncated |= extras.len() > remaining;
        extras.truncate(remaining);
        ranked.push(((distance, Reverse(blocks), document), selected, extras));
    }
    ranked.sort_by(|(a, ..), (b, ..)| a.cmp(b));
    let mut primary = Vec::new();
    let mut supplemental = Vec::new();
    for (_, covering, extra) in ranked {
        primary.extend(covering);
        supplemental.extend(extra);
    }
    primary.extend(supplemental);
    (primary, truncated)
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::search::{SearchExcerpt, SearchKind};

    use super::*;

    fn hit(doc: &str, seq: u32, span: std::ops::Range<usize>, groups: u16) -> Witness {
        Witness {
            hit: LocatedTextHit {
                context: None,
                hidden: None,
                kind: SearchKind::Body,
                location: SourceLocation::Block {
                    project_id: "test".into(),
                    document_id: doc.into(),
                    doc_epoch: None,
                    generation: 0,
                    block_id: format!("block{seq}"),
                    block_seq: Some(seq),
                    field: LocationField::Text,
                    range: Some(ByteRange {
                        start: span.start,
                        end: span.end,
                    }),
                    locator: None,
                },
                excerpt: SearchExcerpt {
                    text: "夹具窗口".into(),
                    start: 0,
                    end: 12,
                    cut_before: false,
                    cut_after: false,
                },
            },
            groups,
        }
    }

    fn document(hit: &LocatedTextHit) -> &str {
        match &hit.location {
            SourceLocation::Block { document_id, .. } => document_id,
            _ => panic!("预期块锚点"),
        }
    }

    #[test]
    fn sch_001_qa_ranks_by_anchor_distance_then_distinct_blocks() {
        let documents = BTreeMap::from([
            ("a".into(), vec![hit("a", 0, 0..1, 1), hit("a", 2, 0..1, 2)]),
            ("b".into(), vec![hit("b", 0, 0..1, 1), hit("b", 1, 0..1, 2)]),
            (
                "c".into(),
                vec![
                    hit("c", 0, 0..1, 1),
                    hit("c", 1, 0..1, 2),
                    hit("c", 4, 0..1, 2),
                ],
            ),
            ("d".into(), vec![hit("d", 0, 0..1, 1), hit("d", 0, 6..7, 2)]),
            ("e".into(), vec![hit("e", 0, 1..2, 1), hit("e", 0, 3..4, 2)]),
            ("f".into(), vec![hit("f", 0, 1..2, 1)]),
            ("g".into(), vec![hit("g", 0, 1..2, 2)]),
        ]);
        let (hits, truncated) = flatten(documents, 3);
        assert!(!truncated);
        assert_eq!(
            hits.iter().map(document).collect::<Vec<_>>(),
            ["e", "e", "d", "d", "c", "c", "b", "b", "a", "a", "c"]
        );
    }

    #[test]
    fn sch_001_qa_keeps_covering_windows_before_bounded_extras() {
        let windows = (0..12)
            .map(|seq| hit("a", seq, 0..1, if seq < 11 { 1 } else { 2 }))
            .collect();
        let (hits, truncated) = flatten(BTreeMap::from([("a".into(), windows)]), 3);
        assert!(truncated);
        assert_eq!(hits.len(), MAX_PER_DOCUMENT);
        let sequences: Vec<_> = hits
            .iter()
            .map(|hit| match hit.location {
                SourceLocation::Block { block_seq, .. } => block_seq.unwrap(),
                _ => panic!("预期块锚点"),
            })
            .collect();
        assert_eq!(sequences, [10, 11, 0, 1, 2, 3, 4, 5]);
    }
}
