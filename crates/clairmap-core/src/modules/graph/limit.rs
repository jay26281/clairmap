//! 一份资料能不能发布进图谱的大小判断：给导入与重新解析的回执、流水线状态用。上限只取自 [`extract::MAX_BLOCKS`] 与 [`extract::MAX_MENTIONS`]。

use clairmap_contracts::read_as::{OverLimit, SplitTable};

use super::maintenance::FAILED_PROJECTION;
use crate::infra::db::{Query, SqlError, Tx, meta_get, meta_scan, meta_set};
use crate::infra::jobs::{self, JobKind};
use crate::modules::{extract, parse, resolve};

/// 图谱放不下时登记的原因代码。
pub(crate) const OVER_LIMIT: &str = "budget_exceeded";

/// 一份表格最多的格数：表格自己占一块。
const MAX_CELLS: u64 = extract::MAX_BLOCKS - 1;

/// 算行数时大约取多少个样，隔几个取一个。误差都算成少给几行：20 万格以内约 1%，200 万格以上约 10%。
const SAMPLES: u64 = 2_000;
const MIN_STEP: u64 = 100;
const MAX_STEP: u64 = 1_000;

/// 算行数时一份最多几条提及：拆开以后认出的条数可能略有出入，留 5%。
const SPLIT_MENTIONS: u64 = extract::MAX_MENTIONS as u64 / 100 * 95;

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
        let Some(head) = parse::extraction_ir(view, document)? else {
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
fn split_table(view: &Query<'_>, document: &str) -> Result<Option<SplitTable>, SqlError> {
    let Some(head) = parse::extraction_ir(view, document)? else {
        return Ok(None);
    };
    let input = extract::graph_input(view, document, head.generation)?;
    let extracted = input.latest_done;
    // 没读完整或抽取被截断的，只看得到前面的部分，后面可能更密。
    let estimated = !extracted
        || input.truncated
        || parse::read_as::current(view, document)?.is_some_and(|reading| reading.partial);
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
    let rows_at = |seqs: &[u32]| parse::rows_at(view, document, head.generation, seqs);
    // 表头每份都要带。
    let fits = MAX_CELLS.saturating_sub(shape.header.len() as u64);
    let by_cells = fewest_rows_holding(head.blocks, fits, |n| n as u32, rows_at)?;
    let by_mentions = if mentions > extract::MAX_MENTIONS.into() {
        let blocks = extract::mention_blocks(view, document)?;
        let seqs = parse::seqs_of(view, document, head.generation, blocks)?;
        let header = seqs.iter().filter(|seq| shape.header.contains(seq)).count() as u64;
        let fits = SPLIT_MENTIONS.saturating_sub(header);
        fewest_rows_holding(seqs.len() as u64, fits, |n| seqs[n as usize], rows_at)?
    } else {
        None
    };
    let rows = by_cells.into_iter().chain(by_mentions).min();
    Ok(match rows {
        // 一行就放不下，按行拆没有用。
        Some(0) => None,
        // 每张表单独都放得下，合在一份里才超过。
        None => Some(SplitTable {
            estimated,
            ..cells_only()
        }),
        Some(rows) => Some(SplitTable {
            cells: MAX_CELLS,
            columns: Some(shape.columns),
            rows: Some(round_down(rows)),
            estimated,
        }),
    })
}

/// 任取连续多少行，里面的格子（或提及）都不超过 `fits` 个；怎么取都超不过时为 `None`，一行就超过时为 0。
/// 一共 `total` 个，`seq_of` 给第几个在哪个位置（从小到大），`rows_at` 给这些位置在哪张表的哪一行。
///
/// 只查取样处的行号，不逐个查。从任何一处起的 `fits + 1` 个里都包着一段两头都是取样点的，它跨几行是下限，所以结果只会少给。
fn fewest_rows_holding(
    total: u64,
    fits: u64,
    seq_of: impl Fn(u64) -> u32,
    rows_at: impl Fn(&[u32]) -> Result<Vec<Option<(u32, u32)>>, SqlError>,
) -> Result<Option<u64>, SqlError> {
    let step = (total / SAMPLES).clamp(MIN_STEP, MAX_STEP);
    let steps = (fits + 1).saturating_sub(step) / step;
    if steps == 0 {
        return Ok(Some(0));
    }
    let seqs: Vec<u32> = (0..total).step_by(step as usize).map(seq_of).collect();
    let rows = rows_at(&seqs)?;
    Ok(rows
        .iter()
        .zip(rows.iter().skip(steps as usize))
        .filter_map(|(first, last)| first.zip(*last))
        .filter(|(first, last)| first.0 == last.0)
        .map(|(first, last)| u64::from(last.1.saturating_sub(first.1)))
        .min())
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

impl Unpublished {
    /// 是不是因为太大。大到读不完整、抽取被截断的，登记的是那两种原因，拆开或改回来一样能好。
    /// 流水线状态会反复问：只看已登记的块数与提及数，不逐条读。
    pub(crate) fn oversized(&self, view: &Query<'_>) -> Result<bool, SqlError> {
        if self.reason == OVER_LIMIT {
            return Ok(true);
        }
        if !matches!(
            self.reason.as_str(),
            "partial_parse" | "truncated_extraction"
        ) {
            return Ok(false);
        }
        let Some(head) = parse::extraction_ir(view, &self.document)? else {
            return Ok(false);
        };
        Ok(head.blocks > extract::MAX_BLOCKS
            || extract::recorded_mentions(view, &self.document, head.generation)?
                > extract::MAX_MENTIONS.into())
    }
}

/// 抽取失败的资料在 [`unpublished`] 里的原因代码。
pub(crate) const EXTRACT_FAILED: &str = "extract_failed";

/// 等着更新、而最近一次已经失败的资料；重排以后不在里面。抽取失败的不通知图谱，登记里可能没有它或还是旧的，
/// 所以另按抽取任务查一遍，原因写 [`EXTRACT_FAILED`]。资料退出时任务一起撤下，这里不会有它们。
pub(crate) fn unpublished(view: &Query<'_>) -> Result<Vec<Unpublished>, SqlError> {
    if !crate::infra::db::has_migration(view, "grf", 1)? {
        return Ok(Vec::new());
    }
    let mut rows: std::collections::BTreeMap<_, _> = view
        .query_all(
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
        )?
        .into_iter()
        .map(|row| (row.document.clone(), row))
        .collect();
    for failure in jobs::pipeline_failures(view, &[JobKind::Extract])? {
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

/// 图谱放不下的细分原因。拒收时就判好记下，状态反复查时只汇总。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LimitCause {
    /// 内容块或提及超过一份资料的上限。
    TooLarge,
    /// 提及没有存全。
    MentionsDropped,
    /// 这一份自己就有一个值超过上限，放到哪个项目都放不下。
    ValueInDocument,
    /// 几份加起来，有一个值超过上限。
    ValueInProject,
    /// 别的上限，例如关系太多。
    Other,
}

impl LimitCause {
    const fn code(self) -> &'static str {
        match self {
            Self::TooLarge => "too_large",
            Self::MentionsDropped => "mentions_dropped",
            Self::ValueInDocument => "value_in_document",
            Self::ValueInProject => "value_in_project",
            Self::Other => "other",
        }
    }

    fn parse(code: &str) -> Option<Self> {
        [
            Self::TooLarge,
            Self::MentionsDropped,
            Self::ValueInDocument,
            Self::ValueInProject,
            Self::Other,
        ]
        .into_iter()
        .find(|cause| cause.code() == code)
    }
}

/// 每份资料一个键，下一次再放不下时覆盖。只在登记的原因是 [`OVER_LIMIT`] 时有意义；旧版登记的没有。
const LIMIT_CAUSE: &str = "grf_limit_cause_v1:";

/// 与登记失败同一个写事务里记下细分原因。`frequent_value` 是图谱因为一个值的出处太多而拒收。
pub(super) fn record_cause(
    tx: &mut Tx<'_>,
    document: &str,
    frequent_value: bool,
) -> Result<(), SqlError> {
    let view = tx.query_view();
    let cause = match parse::extraction_ir(&view, document)? {
        Some(head)
            if head.blocks > extract::MAX_BLOCKS
                || extract::mention_count(&view, document)? > extract::MAX_MENTIONS.into() =>
        {
            LimitCause::TooLarge
        }
        Some(head)
            if extract::graph_input(&view, document, head.generation)?
                .producers
                .values()
                .any(|producer| producer.storage_dropped != 0) =>
        {
            LimitCause::MentionsDropped
        }
        _ if frequent_value => {
            if extract::most_repeated_value(&view, document)? > resolve::MAX_SUPPORTS.into() {
                LimitCause::ValueInDocument
            } else {
                LimitCause::ValueInProject
            }
        }
        _ => LimitCause::Other,
    };
    meta_set(tx, &format!("{LIMIT_CAUSE}{document}"), cause.code())?;
    Ok(())
}

pub(crate) fn limit_cause(
    view: &Query<'_>,
    document: &str,
) -> Result<Option<LimitCause>, SqlError> {
    Ok(meta_get(view, &format!("{LIMIT_CAUSE}{document}"))?
        .as_deref()
        .and_then(LimitCause::parse))
}

/// 全部记过的细分原因，按资料编号。
pub(crate) fn limit_causes(
    view: &Query<'_>,
) -> Result<std::collections::HashMap<String, LimitCause>, SqlError> {
    Ok(
        meta_scan(view, LIMIT_CAUSE, |code| Ok(LimitCause::parse(code)))?
            .into_iter()
            .map(|(key, cause)| (key[LIMIT_CAUSE.len()..].to_owned(), cause))
            .collect(),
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
    use crate::modules::ingest::test_support::{TestProject, write_tx};
    use clairmap_contracts::extract_cmd::ExtractTrigger;
    use clairmap_contracts::ir::BlockKind;

    fn extract_all(project: &TestProject) {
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
    }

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
        extract_all(&project);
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
        staged_partial(rows, false)
    }

    /// 同上；`truncated` 为真时后面没有读完。
    fn staged_partial(rows: &[Vec<u32>], truncated: bool) -> (TestProject, String) {
        let project = TestProject::new();
        let reply = project
            .env
            .engine()
            .run_command(
                "note.add",
                serde_json::json!({"text": "虚构的大表", "no_parse": true}),
            )
            .expect("登记资料");
        let doc = reply.data["document_id"]
            .as_str()
            .expect("文档 ID")
            .to_owned();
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
        stage_model_blocks(&project.session, &doc, 1, truncated, &blocks);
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
            (
                "备注集中在前半截",
                10,
                shaped(4_800, 10, 9, &|row| row < 2_300),
            ),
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
                        let blocks = parse::extraction_ir(view, &doc)?.expect("已读完").blocks;
                        assert!(
                            blocks <= extract::MAX_BLOCKS,
                            "{case} {told} 行 {blocks} 块"
                        );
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

    // REQ: ING-001（D201：大到读不完整、抽取被截断的也算放不下；不大的是别的失败）
    #[test]
    fn ing_001_a_table_too_large_to_read_in_full_counts_as_oversized() {
        let blocks = extract::MAX_BLOCKS as usize;
        for (rows, large) in [(blocks, true), (3, false)] {
            let (project, doc) = staged_table(&vec![vec![0]; rows]);
            for (reason, expected) in [
                ("budget_exceeded", true),
                ("partial_parse", large),
                ("truncated_extraction", large),
                ("failed", false),
            ] {
                write_tx(&project.session, |tx| {
                    set_failure_for_tests(tx, &doc, reason, None)
                });
                project
                    .session
                    .db
                    .read(|view| {
                        let failed = unpublished(view)?;
                        assert_eq!(failed.len(), 1);
                        assert_eq!(failed[0].oversized(view)?, expected, "{rows} {reason}");
                        Ok(())
                    })
                    .expect("读");
            }
        }
    }

    // REQ: ING-001（D201：没读完整的表只看得到前面的部分，行数标成估算）
    #[test]
    fn ing_001_split_rows_of_a_partly_read_table_are_estimates() {
        for truncated in [false, true] {
            let (project, doc) = staged_partial(&vec![(0..10).collect(); 2_000], truncated);
            extract_all(&project);
            let split = project
                .session
                .db
                .read(|view| split_table(view, &doc))
                .expect("读")
                .expect("放不下");
            assert_eq!(split.estimated, truncated);
            assert_eq!(split.message().contains("没读到的部分可能更密"), truncated);
        }
    }

    // REQ: ING-001（D201：格数没超、抽取被提及上限截断的，按登记的提及数认）
    #[test]
    fn ing_001_a_table_truncated_by_its_mentions_counts_as_oversized() {
        let (project, doc) = staged_table(&vec![vec![0]; 3]);
        for (mentions, expected) in [
            (extract::MAX_MENTIONS, false),
            (extract::MAX_MENTIONS + 1, true),
        ] {
            write_tx(&project.session, |tx| {
                extract::set_recorded_mentions_for_tests(tx, &doc, 1, mentions)?;
                set_failure_for_tests(tx, &doc, "truncated_extraction", None)
            });
            let oversized = project
                .session
                .db
                .read(|view| unpublished(view)?[0].oversized(view))
                .expect("读");
            assert_eq!(oversized, expected, "{mentions}");
        }
    }

    // REQ: ING-001（D201：提及先到上限时也按最密的一段算）
    #[test]
    fn ing_001_split_rows_follow_where_the_mentions_are_densest() {
        // 前 1,000 行每行 8 条，后面每行 1 条。
        let mut rows = Vec::new();
        for row in 1..=9_000 {
            rows.extend(vec![Some((0, row)); if row <= 1_000 { 8 } else { 1 }]);
        }
        let told = |rows: &[Option<(u32, u32)>], fits| {
            fewest_rows_holding(
                rows.len() as u64,
                fits,
                |n| n as u32,
                |seqs| Ok(seqs.iter().map(|n| rows[*n as usize]).collect()),
            )
            .expect("算行数")
        };
        let found = told(&rows, 4_000).expect("放不下");
        let most = |count: u32| {
            (1..=9_000 - count)
                .map(|first| {
                    rows.iter()
                        .flatten()
                        .filter(|row| (first..first + count).contains(&row.1))
                        .count()
                })
                .max()
        };
        assert!((480..=500).contains(&found), "{found}");
        assert!(most(found as u32) <= Some(4_000));
        // 怎么取都不超过的不受它限制；不同表之间不算连续；一行就超过的没有办法。
        assert_eq!(told(&rows, 20_000), None);
        let two: Vec<_> = (0..4_000).map(|n| Some((n / 2_000, n % 2_000))).collect();
        assert_eq!(told(&two, 2_100), None);
        assert_eq!(told(&[Some((0, 1)); 3_000], 2_000), Some(0));
        assert_eq!(
            [7, 99, 1_994, 10_050].map(round_down),
            [7, 99, 1_900, 10_000]
        );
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
