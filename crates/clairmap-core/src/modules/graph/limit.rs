//! 一份资料能不能发布进图谱的大小判断：给导入与重新解析的回执、流水线状态用。上限只取自 [`extract::MAX_BLOCKS`] 与 [`extract::MAX_MENTIONS`]。

use clairmap_contracts::read_as::{OverLimit, SplitTable};

use super::maintenance::FAILED_PROJECTION;
use crate::infra::db::{Query, SqlError};
use crate::infra::jobs::{self, JobKind};
use crate::modules::{extract, ingest, parse};

/// 平均一格连同分隔符不少于几个字节，只用来在读完之前估“可能太大”。
const CELL_BYTES: u64 = 4;

/// 内容这么短的不可能超过：一格至少占一个字节（分隔符）。
pub(crate) fn may_exceed(bytes: u64) -> bool {
    bytes >= extract::MAX_BLOCKS
}

/// 按表格读的资料放不放得下。`parsed` 为真是要问的那一代已经读完；没读完时按文件大小估。
pub(crate) fn over_limit(
    view: &Query<'_>,
    document: &str,
    parsed: bool,
    bytes: u64,
) -> Result<Option<OverLimit>, SqlError> {
    let (certain, split) = if !parsed {
        if bytes < extract::MAX_BLOCKS * CELL_BYTES {
            return Ok(None);
        }
        (false, Some(cells_only()))
    } else {
        let Some(head) = parse::current_ir(view, document)? else {
            return Ok(None);
        };
        let split = split_table(view, document)?;
        if head.blocks > extract::MAX_BLOCKS {
            (true, split)
        } else if extract::graph_input(view, document, head.generation)?.latest_done {
            // 段与提及都没超、图谱试过仍放不下的（关系太多等），以图谱的结论为准。
            if split.is_none()
                && extract::mention_count(view, document)? <= extract::MAX_MENTIONS.into()
                && !refused(view, document)?
            {
                return Ok(None);
            }
            (true, split)
        } else if head.blocks > u64::from(extract::MAX_MENTIONS / 2) {
            // 一格可以认出不止一条提及，抽取完才知道。
            (false, None)
        } else {
            return Ok(None);
        }
    };
    Ok(Some(OverLimit {
        certain,
        holds_others: published(view, document)?,
        split,
    }))
}

fn cells_only() -> SplitTable {
    SplitTable {
        cells: extract::MAX_BLOCKS,
        columns: None,
        rows: None,
    }
}

/// 表格太大时怎么拆：当前这一代的内容块或提及超过上限才有，别的原因放不下的拆了没用。
/// 与是不是用户指定的读法无关，哪种表格都能问。
pub(crate) fn split_table(
    view: &Query<'_>,
    document: &str,
) -> Result<Option<SplitTable>, SqlError> {
    let Some(head) = parse::current_ir(view, document)? else {
        return Ok(None);
    };
    let mentions = if extract::graph_input(view, document, head.generation)?.latest_done {
        extract::mention_count(view, document)?
    } else {
        0
    };
    if head.blocks <= extract::MAX_BLOCKS && mentions <= extract::MAX_MENTIONS.into() {
        return Ok(None);
    }
    Ok(parse::table_columns(view, document, head.generation)?
        .map(|columns| split(head.blocks, mentions, columns)))
}

/// 内容块与提及哪个先到上限就按哪个算行数，扣掉表头再往下取整到两位有效数字。
fn split(blocks: u64, mentions: u64, columns: u32) -> SplitTable {
    let width = u64::from(columns.max(1));
    // 表格自己占一块。
    let by_cells = extract::MAX_BLOCKS.saturating_sub(1) / width;
    let actual = (blocks.saturating_sub(1) / width).max(1);
    let by_mentions = (u64::from(extract::MAX_MENTIONS) * actual)
        .checked_div(mentions)
        .unwrap_or(u64::MAX);
    let mut rows = by_cells.min(by_mentions).saturating_sub(1).max(1);
    let mut unit = 1;
    while rows / unit >= 100 {
        unit *= 10;
    }
    rows -= rows % unit;
    SplitTable {
        cells: extract::MAX_BLOCKS,
        columns: Some(columns),
        rows: Some(rows),
    }
}

fn refused(view: &Query<'_>, document: &str) -> Result<bool, SqlError> {
    Ok(unpublished(view)?
        .iter()
        .any(|row| row.document == document && row.reason == "budget_exceeded"))
}

fn published(view: &Query<'_>, document: &str) -> Result<bool, SqlError> {
    if !crate::infra::db::has_migration(view, "grf", 1)? {
        return Ok(false);
    }
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM grf_doc_projection
                       WHERE document_id=?1 AND published_input IS NOT NULL)",
        &[document.into()],
    )? != 0)
}

/// 图谱没能更新的一份资料。
pub(crate) struct Unpublished {
    pub(crate) document: String,
    pub(crate) reason: String,
    /// 以前发布过。没有发布过的不影响别的资料。
    pub(crate) published: bool,
}

impl Unpublished {
    /// 内容块或提及超过一份资料的上限。同是放不下，值出现得太多的不算在内。
    pub(crate) fn too_large(&self, view: &Query<'_>) -> Result<bool, SqlError> {
        if self.reason != "budget_exceeded" {
            return Ok(false);
        }
        let Some(head) = parse::current_ir(view, &self.document)? else {
            return Ok(false);
        };
        Ok(head.blocks > extract::MAX_BLOCKS
            || extract::mention_count(view, &self.document)? > extract::MAX_MENTIONS.into())
    }

    /// 提及没有存全：按设置的上限丢掉了一部分，图谱因此不收。
    pub(crate) fn mentions_dropped(&self, view: &Query<'_>) -> Result<bool, SqlError> {
        let Some(head) = parse::current_ir(view, &self.document)? else {
            return Ok(false);
        };
        Ok(extract::graph_input(view, &self.document, head.generation)?
            .producers
            .values()
            .any(|producer| producer.storage_dropped != 0))
    }
}

/// 抽取失败的资料在 [`unpublished`] 里的原因代码。
pub(crate) const EXTRACT_FAILED: &str = "extract_failed";

/// 等着更新、而最近一次已经失败的资料；重排以后不在里面。抽取失败的不通知图谱，登记里可能没有它或还是旧的，
/// 所以另按抽取任务查一遍，原因写 [`EXTRACT_FAILED`]。
pub(crate) fn unpublished(view: &Query<'_>) -> Result<Vec<Unpublished>, SqlError> {
    let mut rows = std::collections::BTreeMap::new();
    if crate::infra::db::has_migration(view, "grf", 1)? {
        for row in view.query_all(
            &format!(
                "SELECT document_id,reason,published_input IS NOT NULL FROM grf_doc_projection
                 WHERE state='pending' AND reason IN ({FAILED_PROJECTION})"
            ),
            &[],
            |row| {
                Ok(Unpublished {
                    document: row.get_text(0)?,
                    reason: row.get_text(1)?,
                    published: row.get_i64(2)? != 0,
                })
            },
        )? {
            rows.insert(row.document.clone(), row);
        }
    }
    for failure in jobs::pipeline_failures(view, &[JobKind::Extract])? {
        if !ingest::search_document(view, &failure.document)? {
            continue;
        }
        let published = published(view, &failure.document)?;
        rows.insert(
            failure.document.clone(),
            Unpublished {
                document: failure.document,
                reason: EXTRACT_FAILED.into(),
                published,
            },
        );
    }
    Ok(rows.into_values().collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::extract::{
        ExtractRequest, ExtractScope, RulesetOptions, run_extract_committing,
    };
    use crate::modules::graph::{invalidate_document, maintain_session, stage_paragraphs};
    use crate::modules::ingest::test_support::TestProject;
    use clairmap_contracts::extract_cmd::ExtractTrigger;

    /// 抽取并真的发布一次；回（图谱拒收了没有，按大小判断的结论）。
    fn publish(paragraphs: &[&str]) -> (bool, Option<OverLimit>) {
        let project = TestProject::new();
        let reply = project
            .env
            .engine()
            .run_command(
                "note.add",
                serde_json::json!({"text": "虚构的大表", "no_parse": true}),
            )
            .expect("登记资料");
        let doc = reply.data["document_id"].as_str().expect("文档 ID");
        stage_paragraphs(&project.session, doc, 1, false, paragraphs);
        let summary = run_extract_committing(
            &project.session,
            &project.runtime.global,
            &ExtractRequest {
                trigger: ExtractTrigger::Manual,
                scope: ExtractScope::Queued,
                threads: 1,
                doc_timeout: std::time::Duration::from_secs(300),
                max_mentions: 50_000,
                interrupt: None,
                yara_max_mb: 1,
                sandbox: None,
            },
            None,
            Some(&invalidate_document),
        )
        .expect("抽取");
        assert_eq!((summary.failed, summary.truncated), (0, 0));
        // 要验的是大小，不是机器快慢。
        super::super::maintenance::with_test_run_budget(
            std::time::Duration::from_secs(3_600),
            || {
                maintain_session(
                    &project.session,
                    &project.runtime,
                    false,
                    RulesetOptions::default(),
                    None,
                )
            },
        )
        .expect("推进图谱");
        project
            .session
            .db
            .read(|view| {
                let refused = refused(view, doc)?;
                assert_ne!(refused, published(view, doc)?, "要么发布，要么报超过");
                Ok((refused, over_limit(view, doc, true, 0)?))
            })
            .expect("读")
    }

    // 这里的夹具是段落不是表格，没有拆表的办法。
    const TOO_LARGE: Option<OverLimit> = Some(OverLimit {
        certain: true,
        holds_others: false,
        split: None,
    });

    // REQ: ING-001（D201：拆表的行数按先到的那个上限算，照它拆就放得下）
    #[test]
    fn ing_001_split_rows_follow_whichever_limit_comes_first() {
        for (columns, rows, per_row) in [(3, 30_000, 2), (10, 2_000, 8), (2, 9_000, 3), (1, 1, 0)] {
            let width = u64::from(columns);
            let found = split((rows + 1) * width + 1, rows * per_row, columns);
            assert_eq!(found.columns, Some(columns));
            let fits = found.rows.expect("行数");
            let blocks = (fits + 1) * width + 1;
            assert!(blocks <= extract::MAX_BLOCKS, "{columns} 列 {fits} 行");
            assert!(fits * per_row <= u64::from(extract::MAX_MENTIONS));
            // 往下取整，但不过分保守。
            let twice = 2 * fits;
            assert!(
                (twice + 1) * width + 1 > extract::MAX_BLOCKS
                    || twice * per_row > u64::from(extract::MAX_MENTIONS)
            );
        }
        assert_eq!(split(90_004, 60_000, 3).rows, Some(6_600));
        assert_eq!(split(18_003, 27_000, 2).rows, Some(6_600));
    }

    // REQ: ING-001、GRF-001（D201：回执说的“太大”与图谱真正拒收的界线是同一个数，按内容块）
    #[test]
    fn ing_001_grf_001_the_block_limit_told_is_the_limit_enforced() {
        let limit = extract::MAX_BLOCKS as usize;
        assert_eq!(publish(&vec!["甲"; limit]), (false, None));
        assert_eq!(publish(&vec!["甲"; limit + 1]), (true, TOO_LARGE));
    }

    // REQ: ING-001、GRF-001（D201：同上，按提及）
    #[test]
    fn ing_001_grf_001_the_mention_limit_told_is_the_limit_enforced() {
        let limit = extract::MAX_MENTIONS as usize;
        let addresses: Vec<String> = (0..=limit)
            .map(|n| format!("10.20.{}.{}", n / 200, n % 200 + 1))
            .collect();
        let lines = |count: usize| -> Vec<String> {
            addresses[..count]
                .chunks(8)
                .map(|chunk| chunk.join(" , "))
                .collect()
        };
        for (count, expected) in [(limit, (false, None)), (limit + 1, (true, TOO_LARGE))] {
            let lines = lines(count);
            let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
            assert_eq!(publish(&lines), expected, "{count} 条提及");
        }
    }
}
