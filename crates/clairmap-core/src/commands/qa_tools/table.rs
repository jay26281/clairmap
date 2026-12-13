//! 问答把同一表格的单元格合成一条证据，保留每一格的原文锚点。

use clairmap_contracts::{
    ir::BlockKind,
    location::{EvidenceRevision, LocationField, SourceLocation},
    qa_cmd::{QaGap, QaSourceKind},
};
use serde_json::json;

use super::{Evidence, Page, Snapshot};
use crate::modules::{parse, resolve::ReadResult, search::location};

const CELL_LIMIT: u32 = 24;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Row {
    table: u32,
    row: u32,
}

impl Row {
    pub(super) fn of(block: &parse::IrBlock) -> Option<Self> {
        match block.kind {
            BlockKind::TableCell { row, .. } => Some(Self {
                table: block.parent_seq?,
                row,
            }),
            _ => None,
        }
    }

    pub(super) fn project(
        self,
        snap: &Snapshot<'_>,
        document: &str,
        epoch: &EvidenceRevision,
        generation: u32,
        page: &mut Page,
        body_offset: Option<u32>,
    ) -> ReadResult<()> {
        let cells = parse::qa_table_cells(
            snap.view,
            document,
            generation,
            self.table,
            self.row,
            CELL_LIMIT + 1,
        )?;
        let Some(first) = cells.first() else {
            return Ok(());
        };
        if body_offset.is_some_and(|offset| first.seq != offset) {
            // 块序分页可能经过上一页已交付的同行单元格。
            return Ok(());
        }
        let mut truncated = cells.len() > CELL_LIMIT as usize;
        let mut cells_out = Vec::new();
        let mut anchors = Vec::new();
        let mut spans = Vec::new();
        let mut primary = None;
        for block in cells.iter().take(CELL_LIMIT as usize) {
            let BlockKind::TableCell {
                column,
                col_span,
                row_span,
                ..
            } = block.kind
            else {
                continue;
            };
            let Some(window) = location::block_excerpt(
                snap.project,
                document,
                epoch,
                generation,
                block,
                LocationField::Text,
            ) else {
                continue;
            };
            truncated |= window.excerpt.cut_after;
            cells_out.push(json!({
                "column": u64::from(column) + 1, "column_span": col_span, "row_span": row_span,
                "text": window.excerpt.text, "truncated": window.excerpt.cut_after,
            }));
            anchors.push(window.location.clone());
            spans.push((
                window.location.clone(),
                window.excerpt.start..window.excerpt.end,
            ));
            if !window.excerpt.text.is_empty() && primary.is_none() {
                primary = Some(window);
            }
        }
        let Some(primary) = primary else {
            return Ok(());
        };
        let mut header = Vec::new();
        if self.row != 0 {
            let headers = parse::qa_table_cells(
                snap.view,
                document,
                generation,
                self.table,
                0,
                CELL_LIMIT + 1,
            )?;
            truncated |= headers.len() > CELL_LIMIT as usize;
            for block in headers.iter().take(CELL_LIMIT as usize) {
                let BlockKind::TableCell {
                    column, col_span, ..
                } = block.kind
                else {
                    continue;
                };
                let Some(window) = location::block_excerpt(
                    snap.project,
                    document,
                    epoch,
                    generation,
                    block,
                    LocationField::Text,
                ) else {
                    continue;
                };
                truncated |= window.excerpt.cut_after;
                spans.push((window.location, window.excerpt.start..window.excerpt.end));
                header.push(json!({
                    "column": u64::from(column) + 1, "column_span": col_span, "text": window.excerpt.text,
                    "truncated": window.excerpt.cut_after,
                }));
            }
        }
        let mut evidence = Evidence::new(
            QaSourceKind::Document,
            document.into(),
            primary.location,
            primary.excerpt,
        );
        evidence.citable &= !truncated;
        evidence.row_locations = anchors;
        evidence.window_spans = spans;
        let mut object = json!({
            "table_block_seq": self.table, "row": u64::from(self.row) + 1,
            "first_row_as_header": !header.is_empty(), "header": header,
            "cells": cells_out, "truncated": truncated,
        });
        if let Some(offset) = body_offset {
            object["next_offset"] = json!(offset.saturating_add(1));
        }
        evidence.object = Some(object);
        page.rows.push(evidence);
        if truncated {
            page.truncated = true;
            page.mark_gap(QaGap::ResultsTruncated);
        }
        Ok(())
    }

    pub(super) fn from_anchor(
        snap: &Snapshot<'_>,
        anchor: &SourceLocation,
        seen: &mut std::collections::HashSet<(String, Self)>,
        page: &mut Page,
    ) -> ReadResult<bool> {
        let SourceLocation::Block {
            document_id,
            generation,
            block_id,
            doc_epoch: Some(epoch),
            ..
        } = anchor
        else {
            return Ok(false);
        };
        let Some((table, row)) =
            parse::qa_table_cell_key(snap.view, document_id, *generation, block_id)?
        else {
            return Ok(false);
        };
        let row = Self { table, row };
        if seen.insert((document_id.clone(), row)) {
            row.project(snap, document_id, epoch, *generation, page, None)?;
        }
        Ok(true)
    }
}
