//! 一份资料能不能发布进图谱的大小判断：给导入与重新解析的回执、流水线状态用。上限只取自 [`extract::MAX_BLOCKS`] 与 [`extract::MAX_MENTIONS`]。

use clairmap_contracts::read_as::{OverLimit, SplitTable};

use super::maintenance::FAILED_PROJECTION;
use crate::infra::db::{Query, SqlError};
use crate::modules::{extract, parse};

/// 图谱放不下时登记的原因代码。
pub(crate) const OVER_LIMIT: &str = "budget_exceeded";

/// 一份表格最多的格数：表格自己占一块。
const MAX_CELLS: u64 = extract::MAX_BLOCKS - 1;

/// 算行数时每隔几格取一个样；取样带来的误差都算成少给几行，最多约 1%。
const SAMPLE_STEP: u64 = 200;

/// 算行数时一份最多几条提及：拆开以后认出的条数可能略有出入，留 5%。
const SPLIT_MENTIONS: usize = extract::MAX_MENTIONS as usize / 100 * 95;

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
        cells: MAX_CELLS,
        columns: None,
        rows: None,
        estimated: true,
    }
}

/// 表格太大时怎么拆：当前这一代的内容块或提及超过上限才有，别的原因放不下的拆了没用。
/// 与是不是用户指定的读法无关，哪种表格都能问。
///
/// 行数按最密的一段算：从哪一行起取连续这么多行、加上表头都放得下。按整份平均算，内容集中在一处的表拆出来仍会超过。
pub(crate) fn split_table(
    view: &Query<'_>,
    document: &str,
) -> Result<Option<SplitTable>, SqlError> {
    let Some(head) = parse::current_ir(view, document)? else {
        return Ok(None);
    };
    let extracted = extract::graph_input(view, document, head.generation)?.latest_done;
    let mentions = if extracted {
        extract::mention_count(view, document)?
    } else {
        0
    };
    if head.blocks <= extract::MAX_BLOCKS && mentions <= extract::MAX_MENTIONS.into() {
        return Ok(None);
    }
    let Some(shape) = parse::table_shape(view, document, head.generation)? else {
        return Ok(None);
    };
    // 表头每份都要带。
    let fits = MAX_CELLS.saturating_sub(shape.header_cells);
    let by_cells = if fits <= SAMPLE_STEP {
        Some(0)
    } else {
        parse::fewest_rows_spanned(
            view,
            document,
            head.generation,
            head.blocks,
            fits - SAMPLE_STEP,
            SAMPLE_STEP,
        )?
    };
    let by_mentions = if mentions > extract::MAX_MENTIONS.into() {
        let blocks = extract::mention_blocks(view, document)?;
        let rows = parse::rows_of_cells(view, document, head.generation, &blocks)?;
        fewest_rows_holding(&rows, shape.header, SPLIT_MENTIONS)
    } else {
        None
    };
    let rows = by_cells.into_iter().chain(by_mentions).min();
    Ok(match rows {
        // 一行就放不下，按行拆没有用。
        Some(0) => None,
        // 每张表单独都放得下，合在一份里才超过。
        None => Some(SplitTable {
            estimated: !extracted,
            ..cells_only()
        }),
        Some(rows) => Some(SplitTable {
            cells: MAX_CELLS,
            columns: Some(shape.columns),
            rows: Some(round_down(rows)),
            estimated: !extracted,
        }),
    })
}

/// 任取连续多少行，提及都不超过 `limit` 条。`rows` 是每条提及所在的（表，行），已排好；表头的每份都要算上。
/// 怎么取都超不过时为 `None`。
fn fewest_rows_holding(rows: &[(u32, u32)], header: (u32, u32), limit: usize) -> Option<u64> {
    let repeated = rows.iter().filter(|row| **row == header).count();
    let limit = limit.saturating_sub(repeated);
    rows.iter()
        .zip(rows.get(limit..)?)
        .filter(|(first, over)| first.0 == over.0)
        .map(|(first, over)| u64::from(over.1 - first.1))
        .min()
}

/// 往下取整到两位有效数字。
fn round_down(rows: u64) -> u64 {
    let mut unit = 1;
    while rows / unit >= 100 {
        unit *= 10;
    }
    rows - rows % unit
}

fn refused(view: &Query<'_>, document: &str) -> Result<bool, SqlError> {
    if !crate::infra::db::has_migration(view, "grf", 1)? {
        return Ok(false);
    }
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM grf_doc_projection
                       WHERE document_id=?1 AND state='pending' AND reason=?2)",
        &[document.into(), OVER_LIMIT.into()],
    )? != 0)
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

/// 等着更新、而最近一次已经失败的资料；重排以后不在里面。
pub(crate) fn unpublished(view: &Query<'_>) -> Result<Vec<Unpublished>, SqlError> {
    if !crate::infra::db::has_migration(view, "grf", 1)? {
        return Ok(Vec::new());
    }
    view.query_all(
        &format!(
            "SELECT document_id,reason,published_input IS NOT NULL FROM grf_doc_projection
             WHERE state='pending' AND reason IN ({FAILED_PROJECTION}) ORDER BY document_id"
        ),
        &[],
        |row| {
            Ok(Unpublished {
                document: row.get_text(0)?,
                reason: row.get_text(1)?,
                published: row.get_i64(2)? != 0,
            })
        },
    )
}

/// 直接登记一次没能更新，测说明文字用。
#[cfg(test)]
pub(crate) fn set_failure_for_tests(
    tx: &mut crate::infra::db::Tx<'_>,
    document: &str,
    reason: &str,
    published: Option<&str>,
) -> Result<(), SqlError> {
    tx.execute(
        "INSERT INTO grf_doc_projection (document_id,published_input,state,reason)
         VALUES (?1,?2,'pending',?3) ON CONFLICT (document_id) DO UPDATE
         SET published_input=excluded.published_input,reason=excluded.reason",
        &[document.into(), published.into(), reason.into()],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::extract::{
        ExtractRequest, ExtractScope, RulesetOptions, run_extract_committing,
    };
    use crate::modules::graph::{
        invalidate_document, maintain_session, stage_model_blocks, stage_paragraphs,
    };
    use crate::modules::ingest::test_support::TestProject;
    use clairmap_contracts::extract_cmd::ExtractTrigger;
    use clairmap_contracts::ir::BlockKind;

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

    /// 登记一份表：`rows` 是每行有内容的列号，第一行是表头。
    fn staged_table(rows: &[Vec<u32>]) -> (TestProject, String) {
        let project = TestProject::new();
        let reply = project
            .env
            .engine()
            .run_command(
                "note.add",
                serde_json::json!({"text": "虚构的大表", "no_parse": true}),
            )
            .expect("登记资料");
        let doc = reply.data["document_id"].as_str().expect("文档 ID").to_owned();
        let mut blocks = vec![(
            None,
            BlockKind::Table {
                rows: rows.len() as u32,
                columns: 0,
            },
            "",
        )];
        for (row, columns) in rows.iter().enumerate() {
            blocks.extend(columns.iter().map(|column| {
                (
                    Some(0),
                    BlockKind::TableCell {
                        row: row as u32,
                        column: *column,
                        row_span: 1,
                        col_span: 1,
                    },
                    "甲",
                )
            }));
        }
        stage_model_blocks(&project.session, &doc, 1, false, &blocks);
        (project, doc)
    }

    // REQ: ING-001（D201：照给的行数真的拆一次，每一份都放得下；空单元格、特别宽的行、内容集中在一处都一样）
    #[test]
    fn ing_001_a_table_cut_by_the_told_rows_fits_in_every_part() {
        let filled = |columns: u32| (0..columns).collect::<Vec<_>>();
        // 前 `kept` 列都有内容，后面的列按 `has` 决定。
        let shaped = |total: u32, columns: u32, kept: u32, has: &dyn Fn(u32) -> bool| {
            let mut rows = vec![filled(columns)];
            rows.extend((0..total).map(|row| filled(if has(row) { columns } else { kept })));
            rows
        };
        let mut wide = shaped(4_000, 10, 10, &|_| true);
        wide[2_000] = filled(6_000);
        for (case, columns, rows) in [
            ("填满", 10, shaped(4_000, 10, 10, &|_| true)),
            ("末列一成", 9, shaped(4_000, 10, 9, &|row| row % 10 == 0)),
            ("末列四成", 9, shaped(4_000, 10, 9, &|row| row % 5 < 2)),
            ("末两列四成半", 8, shaped(4_000, 10, 8, &|row| row % 20 < 9)),
            ("4 列末列四成", 3, shaped(9_000, 4, 3, &|row| row % 5 < 2)),
            ("备注集中在前半截", 9, shaped(4_800, 10, 9, &|row| row < 2_300)),
            ("一行特别宽", 10, wide),
        ] {
            let (project, doc) = staged_table(&rows);
            let split = project
                .session
                .db
                .read(|view| split_table(view, &doc))
                .expect("读")
                .expect("放不下的表");
            assert_eq!(split.columns, Some(columns), "{case}");
            assert!(split.estimated, "{case}：还没抽取");
            let told = split.rows.expect("行数") as usize;
            for part in rows[1..].chunks(told) {
                let mut part = part.to_vec();
                part.insert(0, rows[0].clone());
                let (project, doc) = staged_table(&part);
                project
                    .session
                    .db
                    .read(|view| {
                        let blocks = parse::current_ir(view, &doc)?.expect("已读完").blocks;
                        assert!(blocks <= extract::MAX_BLOCKS, "{case} {told} 行 {blocks} 块");
                        assert_eq!(split_table(view, &doc)?, None, "{case}");
                        Ok(())
                    })
                    .expect("读");
            }
            // 不过分保守：最密的地方再多一成多就放不下了。
            let more = told + told / 7;
            let densest = rows[1..]
                .windows(more)
                .map(|part| part.iter().map(Vec::len).sum::<usize>())
                .max()
                .expect("够长");
            assert!(
                densest + rows[0].len() > MAX_CELLS as usize,
                "{case} {told} 行"
            );
        }
        // 一行就放不下的，按行拆没有用。
        let (project, doc) = staged_table(&[filled(3), filled(20_100), filled(3)]);
        project
            .session
            .db
            .read(|view| {
                assert_eq!(split_table(view, &doc)?, None);
                Ok(())
            })
            .expect("读");
    }

    // REQ: ING-001（D201：提及先到上限时也按最密的一段算，表头里的每份都算上）
    #[test]
    fn ing_001_split_rows_follow_where_the_mentions_are_densest() {
        // 前 1,000 行每行 8 条，后面每行 1 条；表头有 2 条。
        let mut rows = vec![(0, 0); 2];
        for row in 1..=9_000 {
            rows.extend(vec![(0, row); if row <= 1_000 { 8 } else { 1 }]);
        }
        let told = fewest_rows_holding(&rows, (0, 0), 4_000).expect("放不下");
        let most = |count: u64| {
            (1..=9_000 - count as u32)
                .map(|first| {
                    let last = first + count as u32;
                    2 + rows.iter().filter(|row| (first..last).contains(&row.1)).count()
                })
                .max()
        };
        assert_eq!(told, 499);
        assert!(most(told) <= Some(4_000));
        assert!(most(told + 1) > Some(4_000));
        // 怎么取都不超过的不受它限制；不同表之间不算连续。
        assert_eq!(fewest_rows_holding(&rows, (0, 0), 20_000), None);
        assert_eq!(fewest_rows_holding(&[(0, 9), (1, 1)], (0, 0), 1), None);
        assert_eq!([7, 99, 1_994, 10_050].map(round_down), [7, 99, 1_900, 10_000]);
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
