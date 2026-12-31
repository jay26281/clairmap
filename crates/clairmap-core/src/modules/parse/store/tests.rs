//! `prs_` 存储与提交的测试（PRS-001、PRS-008、SBX-006、LOG-005；ADR-0035 D54）：落库与读回一致（块 ID、父子关系、定位、
//! 中文文本）、代次与取代、失败不留半份结果、溢出路径（加密暂存文件）、大文档分批写入。
//!
//! 任务只经 `jobs` 的公开接口建立与结束（不写别的模块的表，ARC-005）；`commit_staged` 与生产一样在任务记 `done` 的同一个
//! 写事务里调用。文件末尾是列的拆分与转换的单元测试。

use std::collections::{BTreeSet, VecDeque};
use std::marker::PhantomData;

use clairmap_contracts::audit::{AuditAction, Via};
use clairmap_contracts::common::Span;
use clairmap_contracts::ir::{
    BBox, BBoxUnit, BlockKind, ExternalRefKind, HiddenReason, Locator, ParserInfo, QualityFlag,
    RevisionChange, TextEncoding, TextOrigin,
};
use clairmap_contracts::worker::{AttemptResult, DoneStats, MagicFamily, Reason};

use super::*;
use crate::infra::db::OpSpec;
use crate::infra::jobs::{self, Claimed, Finished, JobKind, TreeBudget};
use crate::infra::sandbox::validate::{
    AcceptedBlock, AcceptedExternalRef, AcceptedHead, IrSink, StagingIrSink, block_id, locator_jcs,
};
use crate::infra::sandbox::{
    AttemptOutcome, IrSpill, IrSpillBackend, IrSpillReader, StagedBlocks, StagedIr,
};
use crate::infra::vault::{IR_STAGING_PREFIX, Vault, VaultError};
use crate::modules::ingest::test_support::{TestProject, vault_of, write_tx};
use crate::modules::parse::{
    IrBlock, RESULT_CURRENT, RESULT_SUPERSEDED, RESULT_UNSUPPORTED, commit_blocked, commit_staged,
    commit_unsupported, current_ir, detail_parts, document_parse_states, documents_with_ir,
    ir_blocks_after, ir_external_refs, is_current_generation,
};

// ---------------------------------------------------------------------------------------------
// 夹具
// ---------------------------------------------------------------------------------------------

const DOC_A: &str = "doc_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const DOC_B: &str = "doc_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const SHA_HEX: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const PARSER_TAG: &str = "clairmap.text@1";
const OP_ID: &str = "op-0000-0000";

/// 入队一个任务并认领它（同一个写事务）。此前认领过的任务仍是 `running`，不会挡路。
fn enqueue_and_claim(project: &TestProject, subject: &str, generation: u32) -> Claimed {
    write_tx(&project.session, |tx| {
        jobs::enqueue_once(tx, JobKind::Parse, subject, generation)?;
        Ok::<_, SqlError>(jobs::claim_next(tx, OP_ID, &BTreeSet::new())?.expect("刚入队的任务"))
    })
}

fn head(detected: &str, encoding: Option<TextEncoding>, ext: Option<&str>) -> AcceptedHead {
    AcceptedHead {
        markdown_tables: None,
        sha256: SHA_HEX.into(),
        size: 4096,
        detected: detected.into(),
        declared_extension: ext.map(str::to_string),
        extension_mismatch: false,
        encoding,
        parser: ParserInfo {
            id: "clairmap.text".into(),
            version: "1".into(),
        },
    }
}

fn lines(start: u32, end: u32) -> Locator {
    Locator {
        line_start: Some(start),
        line_end: Some(end),
        source_span: Some(Span {
            start: start * 100,
            end: end * 100 + 7,
        }),
        ..Locator::default()
    }
}

#[allow(
    clippy::too_many_arguments,
    reason = "测试夹具：一块的全部字段逐一给出"
)]
fn accepted(
    index: u32,
    parent: Option<u32>,
    kind: BlockKind,
    text: &str,
    locator: Locator,
    hidden: Option<HiddenReason>,
    origin: TextOrigin,
    confidence: Option<f32>,
) -> AcceptedBlock {
    AcceptedBlock {
        index,
        id: block_id(SHA_HEX, PARSER_TAG, &locator_jcs(&locator), 0),
        parent,
        kind,
        text: text.into(),
        locator,
        hidden,
        origin,
        confidence,
    }
}

/// 覆盖全部块类型、父子关系、各类定位、隐藏原因、文本来源与置信度的块集合（中文文本、长文本）。
fn rich_blocks() -> Vec<AcceptedBlock> {
    let mut blocks: Vec<AcceptedBlock> = Vec::new();
    let mut push = |kind, text: &str, locator, hidden, origin, confidence, parent| {
        let index = blocks.len() as u32;
        blocks.push(accepted(
            index, parent, kind, text, locator, hidden, origin, confidence,
        ));
    };
    push(
        BlockKind::Heading { level: 1 },
        "配置文件清单",
        lines(1, 1),
        None,
        TextOrigin::Native,
        None,
        None,
    );
    push(
        BlockKind::Paragraph,
        "口令：Admin@123，连接串 jdbc:mysql://10.0.0.1/生产库",
        lines(2, 3),
        None,
        TextOrigin::Native,
        None,
        None,
    );
    let sheet = Locator {
        sheet: Some("Sheet1".into()),
        ..Locator::default()
    };
    push(
        BlockKind::Table {
            rows: 2,
            columns: 2,
        },
        "",
        sheet.clone(),
        None,
        TextOrigin::Native,
        None,
        None,
    );
    push(
        BlockKind::TableCell {
            row: 0,
            column: 0,
            row_span: 1,
            col_span: 1,
        },
        "服务器",
        Locator {
            cell: Some("A1".into()),
            ..sheet.clone()
        },
        None,
        TextOrigin::Native,
        None,
        Some(2),
    );
    push(
        BlockKind::TableCell {
            row: 1,
            column: 1,
            row_span: 1,
            col_span: 2,
        },
        "10.0.0.1",
        Locator {
            cell: Some("B2:C2".into()),
            ..sheet.clone()
        },
        Some(HiddenReason::Row),
        TextOrigin::Native,
        None,
        Some(2),
    );
    push(
        BlockKind::Code {
            language: Some("python".into()),
        },
        "password = 'P@ssw0rd!'",
        lines(4, 4),
        None,
        TextOrigin::Native,
        None,
        None,
    );
    push(
        BlockKind::KeyValue {
            key: "spring.datasource.password".into(),
        },
        "db_secret",
        lines(5, 5),
        None,
        TextOrigin::Native,
        None,
        None,
    );
    push(
        BlockKind::Paragraph,
        "隐藏文字",
        lines(6, 6),
        Some(HiddenReason::Text),
        TextOrigin::Native,
        None,
        None,
    );
    push(
        BlockKind::Paragraph,
        "第 1 页的正文",
        Locator {
            page: Some(1),
            bbox: Some(BBox {
                x: 1.5,
                y: 2.25,
                width: 100.0,
                height: 12.5,
                unit: BBoxUnit::Pt,
            }),
            ..Locator::default()
        },
        None,
        TextOrigin::Native,
        None,
        None,
    );
    push(
        BlockKind::Image {
            width: Some(800),
            height: Some(600),
            ocr: None,
            ocr_profile: None,
            child_sha256: None,
            ocr_key: None,
            ocr_cached: false,
        },
        "",
        Locator {
            page: Some(2),
            ..Locator::default()
        },
        None,
        TextOrigin::Native,
        None,
        None,
    );
    push(
        BlockKind::Paragraph,
        "扫描件上的文字",
        Locator {
            page: Some(3),
            ..Locator::default()
        },
        None,
        TextOrigin::Ocr,
        Some(0.8734),
        None,
    );
    push(
        BlockKind::Paragraph,
        "This program cannot be run in DOS mode",
        lines(7, 7),
        None,
        TextOrigin::Strings,
        None,
        None,
    );
    push(
        BlockKind::Comment {
            author: Some("张三".into()),
        },
        "审阅意见：口令要换",
        lines(8, 8),
        None,
        TextOrigin::Native,
        None,
        None,
    );
    push(
        BlockKind::Revision {
            change: RevisionChange::Inserted,
            author: None,
            date: None,
        },
        "新增的一行",
        lines(9, 9),
        None,
        TextOrigin::Native,
        None,
        None,
    );
    push(
        BlockKind::Metadata {
            name: "author".into(),
        },
        "李四",
        Locator::default(),
        None,
        TextOrigin::Native,
        None,
        None,
    );
    push(
        BlockKind::TextLine,
        "单行",
        lines(10, 10),
        None,
        TextOrigin::Native,
        None,
        None,
    );
    push(
        BlockKind::ListItem { level: 1 },
        "列表项",
        lines(11, 11),
        None,
        TextOrigin::Native,
        None,
        None,
    );
    push(
        BlockKind::Paragraph,
        &"长文本：口令 Admin@123。".repeat(2000),
        lines(12, 12),
        Some(HiddenReason::Other),
        TextOrigin::Native,
        None,
        None,
    );
    push(
        BlockKind::Notes,
        "幻灯片 2 的备注",
        Locator {
            slide: Some(2),
            member: Some("notesSlide2.xml".into()),
            ..Locator::default()
        },
        None,
        TextOrigin::Native,
        None,
        None,
    );
    blocks
}

fn rich_refs() -> Vec<AcceptedExternalRef> {
    vec![
        AcceptedExternalRef {
            kind: ExternalRefKind::Hyperlink,
            target: "http://example.invalid/?q=口令".into(),
            block: Some(1),
        },
        AcceptedExternalRef {
            kind: ExternalRefKind::UncPath,
            target: "\\\\fileserver\\share\\机密.docx".into(),
            block: None,
        },
    ]
}

fn staged(blocks: Vec<AcceptedBlock>, refs: Vec<AcceptedExternalRef>) -> StagedIr<'static> {
    StagedIr {
        head: head("text", Some(TextEncoding::Utf8), Some("txt")),
        quality: vec![QualityFlag::PartialFailure, QualityFlag::Truncated],
        stats: DoneStats {
            blocks: blocks.len() as u32,
            external_refs: refs.len() as u32,
            omitted_blocks: 3,
            omitted_bytes: 1234,
            ..DoneStats::default()
        },
        blocks: StagedBlocks::Memory(blocks),
        children: Vec::new(),
        external_refs: refs,
    }
}

fn outcome(result: AttemptResult) -> AttemptOutcome {
    let mut outcome = AttemptOutcome::bare(result, None);
    outcome.omitted_blocks = 3;
    outcome
}

/// 与消费循环一样：同一个写事务里先结束任务（条件提交），再把暂存的 IR 写进 `prs_*`。
fn commit(project: &TestProject, claimed: &Claimed, ir: StagedIr<'static>) -> Finished {
    let mut ir = ir;
    write_tx(&project.session, |tx| {
        let finished = jobs::finish_with_budget(
            tx,
            claimed,
            &outcome(AttemptResult::Done),
            TreeBudget::ABSOLUTE,
        )?;
        commit_staged(tx, claimed, &outcome(AttemptResult::Done), &mut ir)?;
        Ok::<_, SqlError>(finished)
    })
}

fn commit_unsupported_row(
    project: &TestProject,
    claimed: &Claimed,
    family: MagicFamily,
    ext: Option<&str>,
) {
    write_tx(&project.session, |tx| {
        let outcome = AttemptOutcome::bare(AttemptResult::Unsupported, None);
        jobs::finish_with_budget(tx, claimed, &outcome, TreeBudget::ABSOLUTE)?;
        commit_unsupported(tx, claimed, &outcome, family, ext)
    })
}

fn blocks_of(project: &TestProject, doc: &str, generation: u32) -> Vec<BlockRow> {
    project
        .session
        .db
        .read(|view| list_blocks(view, doc, generation, 0, 100_000))
        .expect("读块")
}

fn results_of(project: &TestProject, doc: &str) -> Vec<ResultRow> {
    project
        .session
        .db
        .read(|view| list_results(view, doc))
        .expect("读结果")
}

fn block_count(project: &TestProject, doc: &str, generation: u32) -> u64 {
    project
        .session
        .db
        .read(|view| count_blocks(view, doc, generation))
        .expect("块数")
}

fn refs_of(project: &TestProject, doc: &str, generation: u32) -> Vec<ExternalRefRow> {
    project
        .session
        .db
        .read(|view| list_external_refs(view, doc, generation))
        .expect("外部引用")
}

fn import_op() -> OpSpec {
    OpSpec::new(AuditAction::Import, Via::Cli)
}

fn row_for<'a>(block: &'a AcceptedBlock, document_id: &'a str, generation: u32) -> NewBlock<'a> {
    NewBlock {
        document_id,
        generation,
        seq: block.index,
        block_id: &block.id,
        parent_seq: block.parent,
        kind: &block.kind,
        text: &block.text,
        locator: &block.locator,
        hidden: block.hidden,
        origin: block.origin,
        confidence: block.confidence,
    }
}

fn assert_block_eq(row: &BlockRow, block: &AcceptedBlock) {
    assert_eq!(row.seq, block.index);
    assert_eq!(row.block_id, block.id);
    assert_eq!(row.parent_seq, block.parent);
    assert!(row.kind == block.kind, "第 {} 块的类型", block.index);
    assert_eq!(row.text, block.text, "第 {} 块的文本", block.index);
    assert!(row.locator == block.locator, "第 {} 块的定位", block.index);
    assert_eq!(row.hidden, block.hidden);
    assert_eq!(row.origin, block.origin);
    match (row.confidence, block.confidence) {
        (None, None) => {}
        (Some(read), Some(written)) => assert!((read - written).abs() < 1e-6),
        other => panic!("置信度往返不一致：{other:?}"),
    }
}

fn simple_blocks(count: u32) -> Vec<AcceptedBlock> {
    (0..count)
        .map(|index| {
            accepted(
                index,
                None,
                BlockKind::Paragraph,
                &format!(
                    "第 {index} 段：口令 Admin@{index}，连接串 jdbc:mysql://10.0.0.{index}/db"
                ),
                lines(index + 1, index + 1),
                None,
                TextOrigin::Native,
                None,
            )
        })
        .collect()
}

/// 某份文档的抽取任务的状态，按代次升序（`tasks_for_tests` 按主体与代次排序；`enqueue_next` 的代次从 0 起连续，
/// 所以第 n 行就是代次 n）。代次本身在消费任务时经 `Claimed::generation` 核对。
fn extract_tasks(project: &TestProject, doc: &str) -> Vec<String> {
    project
        .session
        .db
        .read(|view| jobs::tasks_for_tests(view, JobKind::Extract))
        .expect("抽取任务")
        .into_iter()
        .filter(|(subject, ..)| subject == doc)
        .map(|(_, state, ..)| state)
        .collect()
}

// ---------------------------------------------------------------------------------------------
// 抽取任务的入队与抽取用的读接口（切片 8，ADR-0039 D93 第 2、3 点）
// ---------------------------------------------------------------------------------------------

/// `commit_staged` 成功写入 IR 之后，在同一个写事务里排一个抽取任务（代次从 0 起）；已有排队的抽取任务时不重复入队，
/// 它被消费之后下一次解析提交排新的代次；`unsupported` 与 `blocked` 的结果没有可抽取的当前代，不入队；
/// 解析的消费循环不认领抽取任务。
// REQ: LOG-005
#[test]
fn log_005_parse_commit_enqueues_extract() {
    let project = TestProject::new();
    // `unsupported`：没有块，不入队。
    let gen0 = enqueue_and_claim(&project, DOC_A, 0);
    commit_unsupported_row(&project, &gen0, MagicFamily::Pdf, Some("txt"));
    assert!(extract_tasks(&project, DOC_A).is_empty());

    // 成功提交：排一条抽取任务（代次 0，排队）。
    let gen1 = enqueue_and_claim(&project, DOC_A, 1);
    commit(&project, &gen1, staged(simple_blocks(3), Vec::new()));
    assert_eq!(extract_tasks(&project, DOC_A), ["queued"]);
    // 解析的消费循环只认 `parse`：队列里只有抽取任务时没有可认领的。
    assert!(
        write_tx(&project.session, |tx| {
            jobs::claim_next(tx, OP_ID, &BTreeSet::new())
        })
        .is_none()
    );

    // 已有排队的抽取任务时不重复入队：下一代解析提交后仍只有那一条。
    let gen2 = enqueue_and_claim(&project, DOC_A, 2);
    commit(&project, &gen2, staged(simple_blocks(2), Vec::new()));
    assert_eq!(extract_tasks(&project, DOC_A), ["queued"]);

    // 抽取任务被消费（done）之后，下一次解析提交排新的代次。
    write_tx(&project.session, |tx| {
        let claimed =
            jobs::claim_next_excluding(tx, OP_ID, &[JobKind::Extract], &BTreeSet::new(), &[])?
                .expect("抽取任务");
        assert_eq!(claimed.kind, JobKind::Extract);
        assert_eq!(
            (claimed.subject_id.as_str(), claimed.generation),
            (DOC_A, 0)
        );
        jobs::finish(tx, &claimed, &outcome(AttemptResult::Done))?;
        Ok::<_, SqlError>(())
    });
    let gen3 = enqueue_and_claim(&project, DOC_A, 3);
    commit(&project, &gen3, staged(simple_blocks(1), Vec::new()));
    assert_eq!(extract_tasks(&project, DOC_A), ["done", "queued"]);
    // 新排的那条是代次 1（已有的最大代次加 1）。
    write_tx(&project.session, |tx| {
        let claimed =
            jobs::claim_next_excluding(tx, OP_ID, &[JobKind::Extract], &BTreeSet::new(), &[])?
                .expect("代次 1 的抽取任务");
        assert_eq!(
            (claimed.subject_id.as_str(), claimed.generation),
            (DOC_A, 1)
        );
        jobs::finish(tx, &claimed, &outcome(AttemptResult::Done))?;
        Ok::<_, SqlError>(())
    });

    // `blocked`：任务记 `blocked`，结果行不取代上一代，不入队。
    let blocked = enqueue_and_claim(&project, DOC_B, 0);
    let mut ir = staged(simple_blocks(1), Vec::new());
    write_tx(&project.session, |tx| {
        let outcome = AttemptOutcome::bare(AttemptResult::Blocked, None);
        jobs::finish_with_budget(tx, &blocked, &outcome, TreeBudget::ABSOLUTE)?;
        commit_blocked(tx, &blocked, &outcome, &mut ir)
    });
    assert!(extract_tasks(&project, DOC_B).is_empty());
}

/// 抽取用的读接口：`ir_blocks_after` 的键集分页与 `list_blocks` 读到的整代一致（内容、顺序、边界）；`current_ir`、
/// `is_current_generation`、`documents_with_ir`、`ir_external_refs` 给出当前那一代。
// REQ: EXT-001
#[test]
fn ext_001_ir_blocks_after_pages_match_list_blocks() {
    let project = TestProject::new();
    let blocks = rich_blocks();
    let refs = rich_refs();
    let claimed = enqueue_and_claim(&project, DOC_A, 0);
    commit(&project, &claimed, staged(blocks.clone(), rich_refs()));
    let session = &project.session;
    let all = blocks_of(&project, DOC_A, 0);
    assert!(all.len() > 8, "夹具要有足够多的块来分页");

    // 每页 4 块，键集分页逐页拼接。
    let mut paged: Vec<IrBlock> = Vec::new();
    let mut after = None;
    loop {
        let page = session
            .db
            .read(|view| ir_blocks_after(view, DOC_A, 0, after, 4))
            .expect("一页");
        if page.is_empty() {
            break;
        }
        assert!(page.len() <= 4);
        after = page.last().map(|block| block.seq);
        paged.extend(page);
    }
    assert_eq!(paged.len(), all.len());
    for (block, row) in paged.iter().zip(&all) {
        assert_eq!(
            (
                block.seq,
                block.block_id.as_str(),
                block.text.as_str(),
                block.parent_seq,
                block.origin,
                block.hidden,
                block.confidence,
            ),
            (
                row.seq,
                row.block_id.as_str(),
                row.text.as_str(),
                row.parent_seq,
                row.origin,
                row.hidden,
                row.confidence,
            ),
            "第 {} 块",
            row.seq
        );
        assert!(block.kind == row.kind, "第 {} 块的类型", row.seq);
        assert!(block.locator == row.locator, "第 {} 块的定位", row.seq);
    }

    // 边界：`after_seq` 在最后一块之后、每页 0 块、指向不存在的序号、不存在的代次。
    let last = all.last().expect("有块").seq;
    for (after_seq, limit) in [(Some(last), 4), (None, 0), (Some(1), 4)] {
        let page = session
            .db
            .read(|view| ir_blocks_after(view, DOC_A, 0, after_seq, limit))
            .expect("一页");
        let expected: Vec<u32> = all
            .iter()
            .filter(|row| after_seq.is_none_or(|seq| row.seq > seq))
            .take(limit as usize)
            .map(|row| row.seq)
            .collect();
        assert_eq!(
            page.iter().map(|block| block.seq).collect::<Vec<_>>(),
            expected,
            "after_seq={after_seq:?} limit={limit}"
        );
    }
    assert!(
        session
            .db
            .read(|view| ir_blocks_after(view, DOC_A, 1, None, 4))
            .expect("不存在的代次")
            .is_empty()
    );

    let head = session
        .db
        .read(|view| current_ir(view, DOC_A))
        .expect("当前代")
        .expect("有当前代");
    assert_eq!(
        (
            head.generation,
            head.parser_id.as_deref(),
            head.parser_version.as_deref(),
            head.blocks
        ),
        (0, Some("clairmap.text"), Some("1"), blocks.len() as u64)
    );
    assert!(
        session
            .db
            .read(|view| is_current_generation(view, DOC_A, 0))
            .expect("当前代")
    );
    assert!(
        !session
            .db
            .read(|view| is_current_generation(view, DOC_A, 1))
            .expect("不是当前代")
    );
    assert!(
        session
            .db
            .read(|view| current_ir(view, DOC_B))
            .expect("没有结果行")
            .is_none()
    );
    assert_eq!(
        session
            .db
            .read(|view| documents_with_ir(view, None, 10))
            .expect("有 IR 的文档"),
        [DOC_A.to_string()]
    );
    assert_eq!(
        session
            .db
            .read(|view| documents_with_ir(view, Some(DOC_A), 10))
            .expect("之后"),
        Vec::<String>::new()
    );
    let external = session
        .db
        .read(|view| ir_external_refs(view, DOC_A, 0))
        .expect("外部引用");
    assert_eq!(external.len(), refs.len());
    for (read, written) in external.iter().zip(&refs) {
        assert_eq!(read.kind, written.kind);
        assert_eq!(read.target, written.target);
        assert_eq!(read.block_seq, written.block);
    }
}

// ---------------------------------------------------------------------------------------------
// 落库与读回
// ---------------------------------------------------------------------------------------------

/// 提交后结果行、每一块（块 ID、父块序号、类型与属性、文本、定位的各列、隐藏原因、来源、置信度）与外部引用都原样读回；
/// 按 `doc show` 的分页读也一致；处理链里有这次 `done` 的尝试。
#[test]
fn prs_001_commit_staged_writes_blocks_and_reads_them_back_unchanged() {
    let project = TestProject::new();
    let blocks = rich_blocks();
    let refs = rich_refs();
    let claimed = enqueue_and_claim(&project, DOC_A, 0);
    assert!(matches!(
        commit(&project, &claimed, staged(blocks.clone(), rich_refs())),
        Finished::Committed {
            state: jobs::TaskState::Done,
            ..
        }
    ));

    let session = &project.session;
    let rows = blocks_of(&project, DOC_A, 0);
    assert_eq!(rows.len(), blocks.len());
    for (row, block) in rows.iter().zip(&blocks) {
        assert_block_eq(row, block);
    }
    // 表格 → 单元格的父子关系与定位
    assert_eq!((rows[3].parent_seq, rows[4].parent_seq), (Some(2), Some(2)));
    assert_eq!(rows[3].locator.cell.as_deref(), Some("A1"));
    assert_eq!(rows[3].locator.sheet.as_deref(), Some("Sheet1"));
    assert!(rows[1].text.contains("口令") && rows[1].text.contains("生产库"));
    assert_eq!(rows[8].locator.page, Some(1));
    assert_eq!(
        rows[8]
            .locator
            .bbox
            .map(|bbox| (bbox.x, bbox.height, bbox.unit)),
        Some((1.5, 12.5, BBoxUnit::Pt))
    );
    assert!(
        rows[9].kind
            == (BlockKind::Image {
                width: Some(800),
                height: Some(600),
                ocr: None,
                ocr_profile: None,
                child_sha256: None,
                ocr_key: None,
                ocr_cached: false,
            })
    );
    assert_eq!(rows[9].locator.page, Some(2));
    assert_eq!(rows[10].origin, TextOrigin::Ocr);
    assert!(
        rows[13].kind
            == (BlockKind::Revision {
                change: RevisionChange::Inserted,
                author: None,
                date: None,
            })
    );
    assert_eq!(rows[18].locator.member.as_deref(), Some("notesSlide2.xml"));

    let result = session
        .db
        .read(|view| find_result(view, DOC_A, 0))
        .expect("结果行")
        .expect("有结果行");
    assert_eq!(result.state, RESULT_CURRENT);
    assert_eq!(result.task_id, claimed.task_id);
    assert_eq!(result.parser_id.as_deref(), Some("clairmap.text"));
    assert_eq!(result.parser_version.as_deref(), Some("1"));
    assert_eq!(result.detected.as_deref(), Some("text"));
    assert_eq!(result.encoding.as_deref(), Some("utf-8"));
    assert_eq!(result.declared_extension.as_deref(), Some("txt"));
    assert!(!result.extension_mismatch);
    assert_eq!(
        quality_from_json(result.quality.as_deref()),
        [QualityFlag::PartialFailure, QualityFlag::Truncated]
    );
    assert_eq!(
        (
            result.blocks,
            result.omitted_blocks,
            result.omitted_bytes,
            result.external_refs
        ),
        (blocks.len() as u64, 3, 1234, 2)
    );
    assert!(result.created_hlc > 0);

    let external = session
        .db
        .read(|view| list_external_refs(view, DOC_A, 0))
        .expect("外部引用");
    assert_eq!(external.len(), 2);
    assert_eq!(external[0].kind, ExternalRefKind::Hyperlink);
    assert_eq!(external[0].target, refs[0].target);
    assert_eq!(external[0].block_seq, Some(1));
    assert_eq!(external[1].block_seq, None);
    assert_eq!(block_count(&project, DOC_A, 0), blocks.len() as u64);

    // 分页：按到达序号
    let (page, total) = session
        .db
        .read(|view| {
            Ok((
                list_blocks(view, DOC_A, 0, 3, 2)?,
                count_blocks(view, DOC_A, 0)?,
            ))
        })
        .expect("分页");
    assert_eq!(page.iter().map(|row| row.seq).collect::<Vec<_>>(), [3, 4]);
    assert_eq!(total, blocks.len() as u64);

    // 命令层的读接口：摘要、处理链、内容页、状态列
    let parts = session
        .db
        .read(|view| detail_parts(view, DOC_A, None, Some((0, 200))))
        .expect("doc show 的数据");
    let summary = parts.parse.as_ref().expect("摘要");
    assert_eq!((summary.state.as_str(), summary.blocks), ("current", 19));
    assert_eq!(
        summary.quality,
        [QualityFlag::PartialFailure, QualityFlag::Truncated]
    );
    let chain = parts.chain.as_ref().expect("处理链");
    assert_eq!(chain.attempts.len(), 1);
    assert_eq!(chain.attempts[0].result, AttemptResult::Done);
    let content = parts.content.as_ref().expect("内容页");
    assert_eq!(content.blocks.len(), blocks.len());
    assert_eq!(content.page.total, blocks.len() as u64);
    assert!(content.blocks[1].text.contains("Admin@123"));
    assert_eq!(
        session
            .db
            .read(|view| document_parse_states(view, &[DOC_A.to_string()]))
            .expect("状态"),
        [(DOC_A.to_string(), "parsed".to_string())]
    );
    assert!(staging_has_no_ir_files(&project), "提交后不留暂存");
}

fn staging_has_no_ir_files(project: &TestProject) -> bool {
    let Ok(entries) = std::fs::read_dir(project.session.dir.join(crate::infra::vault::STAGING_DIR))
    else {
        return true;
    };
    entries.filter_map(Result::ok).all(|entry| {
        !entry
            .file_name()
            .to_string_lossy()
            .starts_with(IR_STAGING_PREFIX)
    })
}

/// 二进制兜底（`clairmap.strings`）的结果：编码为空而不是空串，解析器与检测出的格式照记，`strings` 来源的块原样读回。
#[test]
fn prs_011_commit_staged_stores_a_binary_result_without_encoding() {
    let project = TestProject::new();
    let blocks = vec![
        accepted(
            0,
            None,
            BlockKind::Paragraph,
            "kernel32.dll",
            lines(1, 1),
            None,
            TextOrigin::Strings,
            None,
        ),
        accepted(
            1,
            None,
            BlockKind::Paragraph,
            "软件名称：某某管理系统",
            lines(2, 2),
            None,
            TextOrigin::Strings,
            None,
        ),
    ];
    let mut ir = staged(blocks.clone(), Vec::new());
    ir.head = head("pe", None, Some("dll"));
    ir.head.extension_mismatch = true;
    ir.quality = vec![QualityFlag::UnparsedFormat];
    ir.stats = DoneStats {
        blocks: 2,
        ..DoneStats::default()
    };
    let claimed = enqueue_and_claim(&project, DOC_B, 0);
    let outcome = AttemptOutcome::bare(AttemptResult::Done, None);
    write_tx(&project.session, |tx| {
        jobs::finish_with_budget(tx, &claimed, &outcome, TreeBudget::ABSOLUTE)?;
        commit_staged(tx, &claimed, &outcome, &mut ir)
    });
    let result = project
        .session
        .db
        .read(|view| find_result(view, DOC_B, 0))
        .expect("结果行")
        .expect("有结果行");
    assert_eq!(result.encoding, None, "二进制没有编码");
    assert_eq!(result.detected.as_deref(), Some("pe"));
    assert_eq!(result.parser_version.as_deref(), Some("1"));
    assert!(result.extension_mismatch);
    assert_eq!(
        (result.blocks, result.omitted_blocks, result.omitted_bytes),
        (2, 0, 0)
    );
    assert_eq!(
        quality_from_json(result.quality.as_deref()),
        [QualityFlag::UnparsedFormat]
    );
    let rows = blocks_of(&project, DOC_B, 0);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].origin, TextOrigin::Strings);
    assert!(rows[1].text.contains("管理系统"));
    // 第二次读回：同一代只写一次
    let latest = project
        .session
        .db
        .read(|view| latest_result(view, DOC_B))
        .expect("最新一代")
        .expect("有");
    assert_eq!(
        (latest.generation, latest.state.as_str()),
        (0, RESULT_CURRENT)
    );
}

/// `doc show` 按格式的统计（ADR-0038 D89 第 1 点）：PDF 的页数、扫描页数、OCR 行数、动作与附件数；docx 的段落、表格、
/// 批注、修订（插入 / 删除）与隐藏文字的块数；pptx 的幻灯片数、隐藏幻灯片与备注；别的解析器没有统计。修订按 `change`
/// 计数，作者里写着同样字样的不误计；演示文稿没有 `slide_count` 时按带块的幻灯片数。
#[test]
fn prs_003_doc_show_counts_pdf_word_and_presentation_blocks() {
    const DOC_C: &str = "doc_cccccccccccccccccccccccccccccccc";
    const DOC_D: &str = "doc_dddddddddddddddddddddddddddddddd";
    const DOC_E: &str = "doc_eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
    let project = TestProject::new();
    // 每块的定位不同（块 ID 由定位算出，同一代里不重复）。
    let build = |specs: Vec<(BlockKind, &str, Locator, Option<HiddenReason>, TextOrigin)>| {
        specs
            .into_iter()
            .enumerate()
            .map(|(index, (kind, text, locator, hidden, origin))| {
                let index = index as u32;
                let locator = Locator {
                    line_start: Some(index + 1),
                    line_end: Some(index + 1),
                    ..locator
                };
                accepted(index, None, kind, text, locator, hidden, origin, None)
            })
            .collect::<Vec<_>>()
    };
    let page = |page: u32| Locator {
        page: Some(page),
        ..Locator::default()
    };
    let slide = |slide: u32| Locator {
        slide: Some(slide),
        ..Locator::default()
    };
    let metadata = |name: &str| BlockKind::Metadata { name: name.into() };
    let revision = |change, author: Option<&str>| BlockKind::Revision {
        change,
        author: author.map(str::to_string),
        date: None,
    };
    let native = TextOrigin::Native;
    let store = |doc: &str, parser: &str, blocks: Vec<AcceptedBlock>, refs| {
        let mut ir = staged(blocks, refs);
        ir.head.parser.id = parser.into();
        let claimed = enqueue_and_claim(&project, doc, 0);
        commit(&project, &claimed, ir);
        project
            .session
            .db
            .read(|view| detail_parts(view, doc, None, None))
            .expect("doc show 的数据")
            .parse
            .expect("摘要")
            .stats
    };

    let pdf = build(vec![
        (metadata("page_count"), "3", page(1), None, native),
        (metadata("scanned_page_count"), "1", page(1), None, native),
        (BlockKind::Paragraph, "", page(1), None, native),
        (BlockKind::TextLine, "电子版正文", page(1), None, native),
        (
            BlockKind::Image {
                width: None,
                height: None,
                ocr: None,
                ocr_profile: None,
                child_sha256: None,
                ocr_key: None,
                ocr_cached: false,
            },
            "",
            page(2),
            None,
            native,
        ),
        (
            BlockKind::TextLine,
            "扫描页第一行",
            page(2),
            None,
            TextOrigin::Ocr,
        ),
        (
            BlockKind::TextLine,
            "扫描页第二行",
            page(2),
            None,
            TextOrigin::Ocr,
        ),
        (
            BlockKind::Member {
                entry: clairmap_contracts::ir::MemberEntry::File,
                size: Some(10),
                packed_size: None,
                modified: None,
                encrypted: None,
            },
            "附件.txt",
            page(3),
            None,
            native,
        ),
    ]);
    let actions = vec![
        AcceptedExternalRef {
            kind: ExternalRefKind::PdfUri,
            target: "https://example.invalid/".into(),
            block: None,
        },
        AcceptedExternalRef {
            kind: ExternalRefKind::PdfLaunch,
            target: "calc.exe".into(),
            block: None,
        },
    ];
    let stats = store(DOC_A, "clairmap.pdf", pdf, actions).expect("PDF 有统计");
    assert_eq!(
        (
            stats.pages,
            stats.scanned_pages,
            stats.ocr_lines,
            stats.actions,
            stats.attachments
        ),
        (Some(3), Some(1), Some(2), Some(2), Some(1))
    );
    assert_eq!(
        (stats.paragraphs, stats.slides),
        (None, None),
        "只有 PDF 的项"
    );

    let docx = build(vec![
        (
            BlockKind::Heading { level: 1 },
            "标题",
            Locator::default(),
            None,
            native,
        ),
        (
            BlockKind::Paragraph,
            "正文一",
            Locator::default(),
            None,
            native,
        ),
        (
            BlockKind::ListItem { level: 0 },
            "列表",
            Locator::default(),
            None,
            native,
        ),
        (
            BlockKind::Paragraph,
            "隐藏的口令",
            Locator::default(),
            Some(HiddenReason::Text),
            native,
        ),
        (
            BlockKind::Table {
                rows: 1,
                columns: 1,
            },
            "",
            Locator::default(),
            None,
            native,
        ),
        (
            BlockKind::TableCell {
                row: 0,
                column: 0,
                row_span: 1,
                col_span: 1,
            },
            "格",
            Locator::default(),
            None,
            native,
        ),
        (
            BlockKind::Comment {
                author: Some("审阅人".into()),
            },
            "批注",
            Locator::default(),
            None,
            native,
        ),
        (
            revision(RevisionChange::Inserted, None),
            "插入",
            Locator::default(),
            None,
            native,
        ),
        (
            revision(RevisionChange::Inserted, Some("\"change\":\"deleted\"")),
            "作者名里写着删除",
            Locator::default(),
            None,
            native,
        ),
        (
            revision(RevisionChange::Deleted, Some("甲")),
            "删除",
            Locator::default(),
            Some(HiddenReason::Revision),
            native,
        ),
    ]);
    let stats = store(DOC_B, "clairmap.docx", docx, Vec::new()).expect("docx 有统计");
    assert_eq!(
        (
            stats.paragraphs,
            stats.tables,
            stats.comments,
            stats.revisions_inserted,
            stats.revisions_deleted,
            stats.hidden_text
        ),
        (Some(4), Some(1), Some(1), Some(2), Some(1), Some(1))
    );
    assert_eq!((stats.pages, stats.notes), (None, None), "只有文字处理的项");

    let pptx = |with_count: bool| {
        let mut specs = vec![
            (
                BlockKind::Heading { level: 1 },
                "封面",
                slide(1),
                None,
                native,
            ),
            (
                BlockKind::Paragraph,
                "隐藏页正文",
                slide(2),
                Some(HiddenReason::Slide),
                native,
            ),
            (
                BlockKind::Notes,
                "隐藏页备注",
                slide(2),
                Some(HiddenReason::Slide),
                native,
            ),
            (BlockKind::Notes, "第三页备注", slide(3), None, native),
        ];
        if with_count {
            specs.insert(
                0,
                (
                    metadata("slide_count"),
                    "5",
                    Locator::default(),
                    None,
                    native,
                ),
            );
        }
        build(specs)
    };
    let stats = store(DOC_C, "clairmap.pptx", pptx(true), Vec::new()).expect("pptx 有统计");
    assert_eq!(
        (stats.slides, stats.hidden_slides, stats.notes),
        (Some(5), Some(1), Some(2)),
        "幻灯片数取解析器的 slide_count（空幻灯片也算）"
    );
    let stats = store(DOC_D, "clairmap.ppt", pptx(false), Vec::new()).expect("ppt 有统计");
    assert_eq!(stats.slides, Some(3), "没有 slide_count 时按带块的幻灯片数");

    assert_eq!(
        store(DOC_E, "clairmap.text", simple_blocks(2), Vec::new()),
        None,
        "别的解析器没有按格式的统计"
    );
}

// ---------------------------------------------------------------------------------------------
// 代次与取代
// ---------------------------------------------------------------------------------------------

/// 新一代成功后：上一代改成 `superseded`、块与外部引用删掉、摘要行留着；再一代成功时更旧的那行不动。
#[test]
fn prs_008_a_new_generation_supersedes_the_previous_one_and_deletes_its_blocks() {
    let project = TestProject::new();
    let first = simple_blocks(5);
    let second = simple_blocks(3);
    let third = vec![simple_blocks(1)[0].clone()];
    let gen0 = enqueue_and_claim(&project, DOC_A, 0);
    commit(&project, &gen0, staged(first.clone(), rich_refs()));
    let gen1 = enqueue_and_claim(&project, DOC_A, 1);
    commit(&project, &gen1, staged(second.clone(), Vec::new()));

    let all = results_of(&project, DOC_A);
    assert_eq!(
        all.iter()
            .map(|row| (row.generation, row.state.clone()))
            .collect::<Vec<_>>(),
        [
            (0, RESULT_SUPERSEDED.to_string()),
            (1, RESULT_CURRENT.to_string())
        ]
    );
    assert_eq!(block_count(&project, DOC_A, 0), 0, "上一代的块删掉");
    assert_eq!(block_count(&project, DOC_A, 1), 3);
    assert!(
        refs_of(&project, DOC_A, 0).is_empty(),
        "上一代的外部引用删掉"
    );
    assert_eq!(
        all[0].parser_id.as_deref(),
        Some("clairmap.text"),
        "摘要行留着"
    );
    assert_eq!(all[0].blocks, 5, "摘要行的块数是当时的块数");
    assert_eq!(all[1].task_id, gen1.task_id);
    for (row, block) in blocks_of(&project, DOC_A, 1).iter().zip(&second) {
        assert_block_eq(row, block);
    }

    // 第三代：第二代取代，第一代的 superseded 行不动
    let gen2 = enqueue_and_claim(&project, DOC_A, 2);
    commit(&project, &gen2, staged(third.clone(), Vec::new()));
    let all = results_of(&project, DOC_A);
    assert_eq!(
        all.iter()
            .map(|row| (row.generation, row.state.clone()))
            .collect::<Vec<_>>(),
        [
            (0, RESULT_SUPERSEDED.to_string()),
            (1, RESULT_SUPERSEDED.to_string()),
            (2, RESULT_CURRENT.to_string())
        ]
    );
    assert_eq!(block_count(&project, DOC_A, 1), 0);
    assert_eq!(block_count(&project, DOC_A, 2), 1);
    let latest = project
        .session
        .db
        .read(|view| latest_result(view, DOC_A))
        .expect("最新")
        .expect("有");
    assert_eq!(latest.generation, 2);
    // `doc list` 的状态列
    let states = project
        .session
        .db
        .read(|view| latest_states(view, &[DOC_A.to_string()]))
        .expect("状态");
    assert_eq!(
        states,
        [(
            DOC_A.to_string(),
            RESULT_CURRENT.to_string(),
            gen2.task_id.clone()
        )]
    );
}

/// 新一代是 `unsupported`（认得出、这一版不能解析）：只写一行没有块的结果行，带族名与“扩展名不符”标志；上一代生效的
/// 结果原样保留。再一代成功时，`unsupported` 那行让位（删掉），旧的 `current` 被取代。
#[test]
fn prs_008_an_unsupported_generation_leaves_the_previous_result_in_place() {
    let project = TestProject::new();
    let first = simple_blocks(4);
    let gen0 = enqueue_and_claim(&project, DOC_A, 0);
    commit(&project, &gen0, staged(first.clone(), Vec::new()));
    let gen1 = enqueue_and_claim(&project, DOC_A, 1);
    commit_unsupported_row(&project, &gen1, MagicFamily::Pdf, Some("txt"));

    let all = results_of(&project, DOC_A);
    assert_eq!(
        all.iter()
            .map(|row| (row.generation, row.state.clone()))
            .collect::<Vec<_>>(),
        [
            (0, RESULT_CURRENT.to_string()),
            (1, RESULT_UNSUPPORTED.to_string())
        ]
    );
    assert_eq!(block_count(&project, DOC_A, 0), 4, "旧结果的块原样保留");
    let unsupported = &all[1];
    assert_eq!(unsupported.detected.as_deref(), Some("pdf"));
    assert!(unsupported.extension_mismatch, ".txt 实为 PDF");
    assert!(unsupported.parser_id.is_none() && unsupported.encoding.is_none());
    assert_eq!(
        (
            unsupported.blocks,
            unsupported.omitted_blocks,
            unsupported.omitted_bytes,
            unsupported.external_refs
        ),
        (0, 0, 0, 0)
    );
    assert!(unsupported.quality.is_none());
    let latest = project
        .session
        .db
        .read(|view| latest_result(view, DOC_A))
        .expect("最新")
        .expect("有");
    assert_eq!(
        (latest.generation, latest.state.as_str()),
        (1, RESULT_UNSUPPORTED)
    );
    // D51 第 6 点的自动重排按族名找得到它
    let found = project
        .session
        .db
        .read(|view| unsupported_with_family(view, "pdf", 10))
        .expect("查询");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].0, DOC_A);
    // 同一个文档：任务已是终态 unsupported
    assert_eq!(
        project
            .session
            .db
            .read(|view| document_parse_states(view, &[DOC_A.to_string()]))
            .expect("状态"),
        [(DOC_A.to_string(), "unsupported".to_string())]
    );

    // 第二代成功：旧的一代被取代，unsupported 那行删掉
    let gen2 = enqueue_and_claim(&project, DOC_A, 2);
    commit(&project, &gen2, staged(simple_blocks(2), Vec::new()));
    let all = results_of(&project, DOC_A);
    assert_eq!(
        all.iter()
            .map(|row| (row.generation, row.state.clone()))
            .collect::<Vec<_>>(),
        [
            (0, RESULT_SUPERSEDED.to_string()),
            (2, RESULT_CURRENT.to_string())
        ]
    );
    assert_eq!(block_count(&project, DOC_A, 0), 0);
    assert_eq!(block_count(&project, DOC_A, 2), 2);
    assert!(
        project
            .session
            .db
            .read(|view| unsupported_with_family(view, "pdf", 10))
            .expect("查询")
            .is_empty()
    );
}

/// 新一代**失败**：不写结果行，旧结果原样生效、继续可读；失败的尝试只留尝试记录。
#[test]
fn prs_008_a_failed_new_generation_leaves_the_old_result_untouched() {
    let project = TestProject::new();
    let first = simple_blocks(4);
    let gen0 = enqueue_and_claim(&project, DOC_A, 0);
    commit(&project, &gen0, staged(first.clone(), rich_refs()));
    let gen1 = enqueue_and_claim(&project, DOC_A, 1);
    // 消费循环对失败的处理：只结束任务，不碰 prs_*
    write_tx(&project.session, |tx| {
        let outcome = AttemptOutcome::bare(AttemptResult::Failed, Some(Reason::Timeout));
        let finished: Result<Finished, SqlError> =
            jobs::finish_with_budget(tx, &gen1, &outcome, TreeBudget::ABSOLUTE);
        finished
    });
    let all = results_of(&project, DOC_A);
    assert_eq!(all.len(), 1, "失败不写结果行");
    assert_eq!(
        (all[0].generation, all[0].state.as_str()),
        (0, RESULT_CURRENT)
    );
    assert_eq!(block_count(&project, DOC_A, 0), 4);
    assert_eq!(refs_of(&project, DOC_A, 0).len(), 2);
    let latest = project
        .session
        .db
        .read(|view| latest_result(view, DOC_A))
        .expect("最新")
        .expect("有");
    assert_eq!(latest.generation, 0);
    let states = project
        .session
        .db
        .read(|view| latest_states(view, &[DOC_A.to_string()]))
        .expect("状态");
    assert_eq!(states.len(), 1);
    assert_eq!(states[0].1, RESULT_CURRENT, "doc list 仍显示有生效的结果");
}

// ---------------------------------------------------------------------------------------------
// 失败不留半份结果
// ---------------------------------------------------------------------------------------------

/// 读到一半失败的暂存后端：前几行正常，然后报告认证失败。
struct FailingBackend {
    lines: VecDeque<Vec<u8>>,
}

struct FailingReader {
    lines: VecDeque<Vec<u8>>,
}

impl IrSpillBackend for FailingBackend {
    fn append(&mut self, _: &[u8]) -> Result<(), VaultError> {
        unreachable!("测试不写入")
    }

    fn seal(&mut self) -> Result<(), VaultError> {
        Ok(())
    }

    fn open(&mut self) -> Result<Box<dyn IrSpillReader + '_>, VaultError> {
        Ok(Box::new(FailingReader {
            lines: self.lines.clone(),
        }))
    }
}

impl IrSpillReader for FailingReader {
    fn next_line(&mut self) -> Result<Option<Vec<u8>>, VaultError> {
        match self.lines.pop_front() {
            Some(line) => Ok(Some(line)),
            None => Err(VaultError::Integrity),
        }
    }
}

/// 暂存文件读回中途失败（认证失败）：提交返回错误，事务回滚，结果行、已写进去的块与外部引用一行都不留；
/// 块 ID 重复触发唯一约束时同样整体回滚。
#[test]
fn prs_001_a_commit_that_fails_halfway_leaves_no_result() {
    let project = TestProject::new();
    let blocks = simple_blocks(10);
    let claimed = enqueue_and_claim(&project, DOC_A, 0);

    // 读回中途失败
    let mut lines: VecDeque<Vec<u8>> = blocks[..4]
        .iter()
        .map(|block| {
            let mut line = serde_json::to_vec(block).expect("序列化");
            line.push(b'\n');
            line
        })
        .collect();
    let spilled = StagedBlocks::Spilled(IrSpill {
        vault: PhantomData,
        inner: Box::new(FailingBackend {
            lines: std::mem::take(&mut lines),
        }),
        count: 10,
    });
    let mut ir = staged(Vec::new(), rich_refs());
    ir.blocks = spilled;
    let outcome = AttemptOutcome::bare(AttemptResult::Done, None);
    let failed = project.session.db.write(import_op(), |tx| {
        jobs::finish_with_budget(tx, &claimed, &outcome, TreeBudget::ABSOLUTE)?;
        commit_staged(tx, &claimed, &outcome, &mut ir)
    });
    assert!(
        matches!(failed, Err(crate::infra::db::WriteError::Op(_))),
        "{failed:?}"
    );
    assert!(find_result_for(&project, DOC_A, 0).is_none(), "结果行不留");
    assert_eq!(block_count(&project, DOC_A, 0), 0, "已写的前几块也不留");
    assert!(refs_of(&project, DOC_A, 0).is_empty());
    // 任务的状态变化与 IR 在同一个事务里回滚：任务仍是 running（消费循环会以 internal 重记一次失败）
    assert_eq!(
        project
            .session
            .db
            .read(|view| jobs::tasks_for_tests(view, jobs::JobKind::Parse))
            .expect("任务")[0]
            .1,
        "running"
    );

    // 块 ID 重复：唯一约束在第二批里才触发，前面的批次同样回滚
    let mut duplicated = simple_blocks(70);
    duplicated[69].id = duplicated[10].id.clone();
    let gen1 = enqueue_and_claim(&project, DOC_B, 0);
    let mut ir = staged(duplicated, Vec::new());
    let outcome = AttemptOutcome::bare(AttemptResult::Done, None);
    let failed = project.session.db.write(import_op(), |tx| {
        jobs::finish_with_budget(tx, &gen1, &outcome, TreeBudget::ABSOLUTE)?;
        commit_staged(tx, &gen1, &outcome, &mut ir)
    });
    assert!(
        matches!(failed, Err(crate::infra::db::WriteError::Op(_))),
        "{failed:?}"
    );
    assert!(find_result_for(&project, DOC_B, 0).is_none());
    assert_eq!(block_count(&project, DOC_B, 0), 0);
}

fn find_result_for(project: &TestProject, doc: &str, generation: u32) -> Option<ResultRow> {
    project
        .session
        .db
        .read(|view| find_result(view, doc, generation))
        .expect("查询")
}

// ---------------------------------------------------------------------------------------------
// 溢出路径：块来自加密暂存文件
// ---------------------------------------------------------------------------------------------

/// 落库接口溢出到真的加密暂存文件（内存阈值调小），提交时逐块解密读出写进库里，与写进去的块一致；提交后暂存文件删除。
#[test]
fn sbx_006_commit_reads_blocks_from_the_encrypted_spill_file() {
    let project = TestProject::new();
    let vault: &'static Vault = Box::leak(Box::new(vault_of(&project.session)));
    let blocks = simple_blocks(300);
    let mut sink = StagingIrSink::new(
        1024,
        Box::new(move || {
            vault
                .open_ir_staging()
                .map(|staging| Box::new(staging) as Box<dyn IrSpillBackend + 'static>)
        }),
    );
    IrSink::head(
        &mut sink,
        head("log", Some(TextEncoding::Gb18030), Some("log")),
    )
    .expect("头部");
    for block in &blocks {
        IrSink::block(&mut sink, block.clone()).expect("块");
    }
    IrSink::done_stats(
        &mut sink,
        &DoneStats {
            blocks: 300,
            ..DoneStats::default()
        },
    )
    .expect("统计");
    IrSink::finish(&mut sink, &[QualityFlag::Truncated]).expect("结束");
    assert!(sink.spilled());
    assert!(!staging_has_no_ir_files(&project), "提交前暂存文件还在");
    let mut ir = sink.into_ir().expect("finish 过");
    assert!(matches!(ir.blocks, StagedBlocks::Spilled(_)));
    // 结果行的编码、质量标记、略去量来自头与 done
    ir.stats.omitted_blocks = 7;
    ir.stats.omitted_bytes = 4096;
    let claimed = enqueue_and_claim(&project, DOC_A, 0);
    let mut ir = ir;
    write_tx(&project.session, |tx| {
        let outcome = AttemptOutcome::bare(AttemptResult::Done, None);
        jobs::finish_with_budget(tx, &claimed, &outcome, TreeBudget::ABSOLUTE)?;
        commit_staged(tx, &claimed, &outcome, &mut ir)
    });
    let rows = blocks_of(&project, DOC_A, 0);
    assert_eq!(rows.len(), 300);
    for (row, block) in rows.iter().zip(&blocks) {
        assert_block_eq(row, block);
    }
    let result = find_result_for(&project, DOC_A, 0).expect("结果行");
    assert_eq!(result.encoding.as_deref(), Some("gb18030"));
    assert_eq!(result.declared_extension.as_deref(), Some("log"));
    assert_eq!(
        quality_from_json(result.quality.as_deref()),
        [QualityFlag::Truncated]
    );
    assert_eq!(
        (result.blocks, result.omitted_blocks, result.omitted_bytes),
        (300, 0, 4096)
    );
    drop(ir);
    assert!(staging_has_no_ir_files(&project), "提交后暂存文件删除");
}

// ---------------------------------------------------------------------------------------------
// 大文档：分批写入
// ---------------------------------------------------------------------------------------------

/// 几万块分批写入：每批至多 64 块（一条多行 INSERT）或文本合计 1 MiB，最后不足一批的逐行写；全部块都落库且顺序不变。
#[test]
fn prs_001_large_documents_insert_in_bounded_batches() {
    let project = TestProject::new();
    // 64 行 × 21 列（切片 5 起块多了 `record` 一列）＝ 1344 个参数，远在 SQLite 的 32,766 之下。
    assert_eq!(BLOCK_BATCH_ROWS * BLOCK_COLUMN_COUNT, 1344);
    let blocks = simple_blocks(10_000);
    let claimed = enqueue_and_claim(&project, DOC_A, 0);
    commit(&project, &claimed, staged(blocks.clone(), Vec::new()));
    assert_eq!(block_count(&project, DOC_A, 0), 10_000);
    let rows = blocks_of(&project, DOC_A, 0);
    assert_eq!(rows.len(), 10_000);
    for index in [0, 1, 63, 64, 65, 127, 128, 4999, 9998, 9999] {
        assert_block_eq(&rows[index], &blocks[index]);
    }
    assert!(rows.windows(2).all(|pair| pair[0].seq + 1 == pair[1].seq));

    // 批次的边界：64 块一批；文本合计超过 1 MiB 时提前满
    let mut sizes: Vec<usize> = Vec::new();
    let big = (0..3)
        .map(|index| {
            accepted(
                index + 130,
                None,
                BlockKind::Paragraph,
                &format!("{}{}", index, "x".repeat(600 * 1024)),
                lines(index + 1000, index + 1000),
                None,
                TextOrigin::Native,
                None,
            )
        })
        .collect::<Vec<_>>();
    let small = (0..130)
        .map(|index| {
            accepted(
                index,
                None,
                BlockKind::Paragraph,
                "短",
                lines(index + 1, index + 1),
                None,
                TextOrigin::Native,
                None,
            )
        })
        .collect::<Vec<_>>();
    let gen1 = enqueue_and_claim(&project, DOC_B, 0);
    write_tx(&project.session, |tx| {
        let outcome = AttemptOutcome::bare(AttemptResult::Done, None);
        jobs::finish_with_budget(tx, &gen1, &outcome, TreeBudget::ABSOLUTE)?;
        insert_result(
            tx,
            &NewResult {
                document_id: DOC_B,
                generation: 0,
                state: RESULT_CURRENT,
                task_id: &gen1.task_id,
                parser_id: Some("clairmap.text"),
                parser_version: Some("1"),
                detected: Some("text"),
                encoding: Some("utf-8"),
                declared_extension: Some("txt"),
                extension_mismatch: false,
                quality: None,
                blocks: 133,
                omitted_blocks: 0,
                omitted_bytes: 0,
                external_refs: 0,
            },
        )?;
        let mut batch = BlockBatch::new();
        for block in &small {
            batch.add(tx, &row_for(block, DOC_B, 0))?;
            sizes.push(batch.len());
        }
        for block in &big {
            batch.add(tx, &row_for(block, DOC_B, 0))?;
            sizes.push(batch.len());
        }
        batch.flush(tx)
    });
    let ascending = (1..=64).collect::<Vec<_>>();
    assert_eq!(&sizes[..64], &ascending[..], "第 64 块后满");
    assert_eq!(&sizes[64..128], &ascending[..], "满后先写出去再加");
    assert_eq!(&sizes[128..130], &[1, 2][..]);
    assert_eq!(&sizes[130..], &[3, 1, 1][..], "文本合计超过 1 MiB 时提前满");
    assert_eq!(block_count(&project, DOC_B, 0), 133);
}

// ---------------------------------------------------------------------------------------------
// 列的拆分与转换（单元测试）
// ---------------------------------------------------------------------------------------------

// REQ: PRS-001
#[test]
fn prs_001_kind_columns_round_trip_every_variant() {
    use clairmap_contracts::ir::{BBox, BBoxUnit, RevisionChange};
    let kinds = [
        BlockKind::Paragraph,
        BlockKind::Heading { level: 2 },
        BlockKind::ListItem { level: 1 },
        BlockKind::Table {
            rows: 3,
            columns: 4,
        },
        BlockKind::TableCell {
            row: 1,
            column: 2,
            row_span: 1,
            col_span: 2,
        },
        BlockKind::Code {
            language: Some("rust".into()),
        },
        BlockKind::Code { language: None },
        BlockKind::KeyValue {
            key: "spring.datasource.password".into(),
        },
        BlockKind::Image {
            width: Some(10),
            height: None,
            ocr: None,
            ocr_profile: None,
            child_sha256: None,
            ocr_key: None,
            ocr_cached: false,
        },
        BlockKind::TextLine,
        BlockKind::Comment {
            author: Some("甲".into()),
        },
        BlockKind::Revision {
            change: RevisionChange::Inserted,
            author: None,
            date: None,
        },
        BlockKind::Notes,
        BlockKind::Metadata {
            name: "author".into(),
        },
    ];
    for kind in &kinds {
        let (tag, attrs) = kind_columns(kind);
        assert!(!tag.is_empty());
        let back = kind_from_columns(&tag, attrs.as_deref()).expect("重组");
        assert!(back == *kind, "{tag} 往返不一致");
    }
    let (tag, attrs) = kind_columns(&BlockKind::Paragraph);
    assert_eq!(tag, "paragraph");
    assert!(attrs.is_none(), "单元变体没有属性");
    // 不合契约：未知变体、缺字段、未知字段
    assert!(kind_from_columns("colour", None).is_none());
    assert!(kind_from_columns("heading", None).is_none(), "缺 level");
    assert!(kind_from_columns("heading", Some(r#"{"level":1,"x":2}"#)).is_none());
    assert!(
        kind_from_columns("heading", Some(r#"{"level":300}"#)).is_none(),
        "level 是 u8"
    );
    // 定位里的 JSON 列也能往返（bbox 与 source_span 走 serde_json）
    let bbox = BBox {
        x: 1.0,
        y: 2.0,
        width: 3.5,
        height: 4.0,
        unit: BBoxUnit::Pt,
    };
    let text = serde_json::to_string(&bbox).expect("序列化");
    let back: BBox = serde_json::from_str(&text).expect("反序列化");
    assert_eq!(back, bbox);
}

#[test]
fn prs_001_structure_survives_parse_storage_with_legacy_attrs() {
    let kind = BlockKind::KeyValue {
        key: "account".into(),
    };
    let field = clairmap_contracts::ir::FieldStructure {
        version: clairmap_contracts::ir::FIELD_STRUCTURE_VERSION,
        path: vec![clairmap_contracts::ir::FieldPathSegment::Key {
            name: "account".into(),
        }],
        label: None,
        record: clairmap_contracts::ir::FieldRecord {
            kind: clairmap_contracts::ir::FieldRecordKind::Object,
            start: 4,
        },
    };
    let (tag, attrs) = block_columns(&kind, Some(&field));
    let (stored_kind, stored_field) = block_kind_from_columns(&tag, attrs.as_deref()).unwrap();
    assert!(kind == stored_kind);
    assert!(stored_field == Some(field));
    let (tag, attrs) = block_columns(&kind, None);
    let (stored_kind, stored_field) = block_kind_from_columns(&tag, attrs.as_deref()).unwrap();
    assert!(kind == stored_kind && stored_field.is_none());
}

#[test]
fn prs_001_enum_text_is_plain_and_reads_back_both_forms() {
    assert_eq!(enum_text(&TextOrigin::Strings), "strings");
    assert_eq!(
        enum_text(&HiddenReason::VeryHiddenSheet),
        "very_hidden_sheet"
    );
    let plain: TextOrigin = enum_from_text("native").expect("纯文本");
    let quoted: TextOrigin = enum_from_text("\"native\"").expect("JSON 字符串");
    assert_eq!((plain, quoted), (TextOrigin::Native, TextOrigin::Native));
    assert!(enum_from_text::<TextOrigin>("Native").is_none());
}

#[test]
fn prs_001_quality_json_and_saturating_conversions() {
    assert!(quality_from_json(None).is_empty());
    assert!(quality_from_json(Some("null")).is_empty());
    assert!(quality_from_json(Some("not json")).is_empty());
    let flags = quality_from_json(Some(r#"["truncated","unparsed_format"]"#));
    assert_eq!(
        flags,
        vec![QualityFlag::Truncated, QualityFlag::UnparsedFormat]
    );
    assert_eq!(to_i64(u64::MAX), i64::MAX);
    assert_eq!(to_u64(-1), 0);
    assert_eq!(to_u64(i64::MAX), i64::MAX as u64);
}

// ---------------------------------------------------------------------------------------------
// 口令本（切片 5，ADR-0036 D63 第 4 点）
// ---------------------------------------------------------------------------------------------

// REQ: PRS-006（口令本存储：加入、按口令与按 ID 查、列表顺序、记成功、删除；`Debug` 不输出口令）
#[test]
fn prs_006_password_book_store_round_trips_and_orders_by_last_success() {
    let project = TestProject::new();
    let session = &project.session;
    let ids = ["pw_1", "pw_2", "pw_3"];
    let secrets: [&[u8]; 3] = [b"first", b"second", "第三个".as_bytes()];
    assert_eq!(session.db.read(count_passwords).expect("查询"), 0);
    for (id, secret) in ids.iter().zip(secrets) {
        write_tx(session, |tx| insert_password(tx, id, secret));
    }
    assert_eq!(session.db.read(count_passwords).expect("查询"), 3);

    // 列表顺序：没用过的按加入时间从新到旧。
    let order = |view: &crate::infra::db::Query<'_>| {
        list_passwords(view).map(|rows| rows.into_iter().map(|row| row.id).collect::<Vec<_>>())
    };
    assert_eq!(
        session.db.read(order).expect("列表"),
        ["pw_3", "pw_2", "pw_1"]
    );

    // 记一次成功：计数加一、记下时间，并排到没用过的前面；按 ID 查得到、不存在的查不到。
    assert!(write_tx(session, |tx| mark_password_success(tx, "pw_2")));
    assert!(!write_tx(session, |tx| mark_password_success(
        tx,
        "pw_missing"
    )));
    assert_eq!(
        session.db.read(order).expect("列表"),
        ["pw_2", "pw_3", "pw_1"]
    );
    let used = session
        .db
        .read(|view| find_password(view, "pw_2"))
        .expect("查询")
        .expect("有条目");
    assert_eq!(used.success_count, 1);
    assert!(used.last_success_hlc.is_some());
    assert_eq!(&*used.secret, secrets[1]);
    assert!(
        session
            .db
            .read(|view| find_password(view, "pw_missing"))
            .expect("查询")
            .is_none()
    );
    // 同一个口令再成功一次。
    assert!(write_tx(session, |tx| mark_password_success(tx, "pw_2")));
    assert_eq!(
        session
            .db
            .read(|view| find_password(view, "pw_2"))
            .expect("查询")
            .expect("有条目")
            .success_count,
        2
    );

    // 按口令本身查（加入时判重）：字节完全相同才命中。
    let by_secret = |secret: &[u8]| {
        session
            .db
            .read(|view| find_password_by_secret(view, secret))
            .expect("查询")
            .map(|row| row.id)
    };
    assert_eq!(by_secret(b"second").as_deref(), Some("pw_2"));
    assert_eq!(by_secret("第三个".as_bytes()).as_deref(), Some("pw_3"));
    assert_eq!(by_secret(b"Second"), None);

    // `Debug` 只报长度，不输出口令（红线 1、LOG-004）。
    let shown = format!("{used:?} {used:#?}");
    assert!(shown.contains("secret_bytes: 6"), "{shown}");
    assert!(
        !shown.contains("second") && !shown.contains("第三个"),
        "{shown}"
    );

    // 约束：空口令与超过 256 字节的口令写不进去。
    for bad in [b"".as_slice(), &vec![b'x'; 257]] {
        let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            write_tx(session, |tx| insert_password(tx, "pw_bad", bad));
        }));
        assert!(failed.is_err(), "违反约束的写入应当失败");
    }
    assert_eq!(session.db.read(count_passwords).expect("查询"), 3);

    // 删除：按 ID 删一条（返回是否删到），再删全部。
    assert!(write_tx(session, |tx| delete_password(tx, "pw_1")));
    assert!(!write_tx(session, |tx| delete_password(tx, "pw_1")));
    assert_eq!(session.db.read(count_passwords).expect("查询"), 2);
    assert_eq!(write_tx(session, delete_all_passwords), 2);
    assert_eq!(session.db.read(count_passwords).expect("查询"), 0);
    assert!(session.db.read(list_passwords).expect("列表").is_empty());
}

// REQ: PRS-007（`password_required` 带结果：IR 落库、质量标记含 `password_required`、不取代上一代；ADR-0036 D63 第 3 点）
#[test]
fn prs_007_commit_blocked_keeps_the_previous_generation_and_marks_password_required() {
    let project = TestProject::new();
    // 第 0 代成功：结果行 `current`，有块。
    let gen0 = enqueue_and_claim(&project, DOC_A, 0);
    let first = staged(simple_blocks(3), Vec::new());
    commit(&project, &gen0, first);
    assert_eq!(block_count(&project, DOC_A, 0), 3);

    // 第 1 代以 `password_required` 结束：条件提交把任务记 `blocked`，同一个事务里落库已经发出的 IR。
    let gen1 = enqueue_and_claim(&project, DOC_A, 1);
    let mut ir = staged(simple_blocks(1), Vec::new());
    // worker 没带 `password_required` 标记时核心补上（会话按协议核对；这里验证兜底）。
    ir.quality = vec![QualityFlag::PartialFailure];
    let blocked = outcome(AttemptResult::Blocked);
    let finished = write_tx(&project.session, |tx| {
        let finished = jobs::finish_with_budget(tx, &gen1, &blocked, TreeBudget::ABSOLUTE)?;
        commit_blocked(tx, &gen1, &blocked, &mut ir)?;
        Ok::<_, SqlError>(finished)
    });
    assert!(matches!(
        finished,
        Finished::Committed {
            state: jobs::TaskState::Blocked,
            ..
        }
    ));

    // 两代都是 `current`：旧一代的结果与块原样保留（`doc show` 仍显示旧一代），新一代是“等口令”的那一版。
    let results = results_of(&project, DOC_A);
    assert_eq!(results.len(), 2);
    assert!(results.iter().all(|row| row.state == "current"));
    assert_eq!(block_count(&project, DOC_A, 0), 3, "上一代的块没有被删");
    assert_eq!(block_count(&project, DOC_A, 1), 1);
    let latest = find_result_for(&project, DOC_A, 1).expect("第 1 代的结果行");
    let quality = quality_from_json(latest.quality.as_deref());
    assert!(quality.contains(&QualityFlag::PasswordRequired));
    assert!(quality.contains(&QualityFlag::PartialFailure));

    // 头部加密的容器：只有 `ir-head`，没有块——照样写一行结果行。
    let gen2 = enqueue_and_claim(&project, DOC_A, 2);
    let mut empty = staged(Vec::new(), Vec::new());
    empty.quality = vec![QualityFlag::PasswordRequired];
    write_tx(&project.session, |tx| {
        jobs::finish_with_budget(tx, &gen2, &blocked, TreeBudget::ABSOLUTE)?;
        commit_blocked(tx, &gen2, &blocked, &mut empty)
    });
    let head_only = find_result_for(&project, DOC_A, 2).expect("第 2 代的结果行");
    assert_eq!(head_only.blocks, 0);
    assert_eq!(head_only.state, "current");
}

/// 一个只有给定单元格的表格结果；`detected` 由用例给。
fn table_ir(detected: &str, cells: &[(u32, u32, &str)]) -> StagedIr<'static> {
    let mut kinds = vec![(
        BlockKind::Table {
            rows: 9,
            columns: 9,
        },
        "",
        None,
    )];
    for (row, column, text) in cells {
        let kind = BlockKind::TableCell {
            row: *row,
            column: *column,
            row_span: 1,
            col_span: 1,
        };
        kinds.push((kind, *text, Some(0)));
    }
    let blocks = kinds
        .into_iter()
        .enumerate()
        .map(|(index, (kind, text, parent))| AcceptedBlock {
            index: index as u32,
            id: format!("blk_{index:032x}"),
            parent,
            kind,
            text: text.into(),
            locator: Locator::default(),
            hidden: None,
            origin: TextOrigin::Native,
            confidence: None,
        })
        .collect();
    let mut ir = staged(blocks, Vec::new());
    ir.head = head(detected, Some(TextEncoding::Utf8), Some("txt"));
    ir
}

#[test]
fn prs_007_markdown_notice_stays_with_the_published_attempt() {
    use clairmap_contracts::parse_cmd::MarkdownTableNotice;
    use clairmap_contracts::worker::DoneWarnings;

    let project = TestProject::new();
    let notice = MarkdownTableNotice {
        skipped_line_count: 1,
        skipped_lines: vec![3],
        fallback: None,
    };
    for (generation, expected) in [(0, Some(notice)), (1, None)] {
        let claimed = enqueue_and_claim(&project, DOC_A, generation);
        let mut ir = table_ir("md", &[(0, 0, "字段"), (1, 0, "数据")]);
        ir.head.declared_extension = Some("md".into());
        ir.head.markdown_tables = expected.clone();
        ir.stats.omitted_blocks = 0;
        ir.stats.omitted_bytes = 0;
        ir.quality.clear();
        let mut outcome = AttemptOutcome::bare(AttemptResult::Done, None);
        outcome.warnings = Some(DoneWarnings {
            nul_removed: 2,
            ..DoneWarnings::default()
        });
        write_tx(&project.session, |tx| {
            jobs::finish_with_budget(tx, &claimed, &outcome, TreeBudget::ABSOLUTE)?;
            commit_staged(tx, &claimed, &outcome, &mut ir)
        });
        project
            .session
            .db
            .read(|view| {
                let parse = detail_parts(view, DOC_A, None, None)?
                    .parse
                    .expect("解析结果");
                assert_eq!(parse.generation, generation);
                assert_eq!(parse.markdown_tables, expected);
                assert_eq!((parse.omitted_blocks, parse.omitted_bytes), (0, 0));
                assert!(parse.quality.is_empty());
                let counts = jobs::run_counts(view, OP_ID)?;
                assert_eq!(
                    counts.warnings["nul_removed"],
                    2 * u64::from(generation + 1)
                );
                Ok(())
            })
            .expect("读法提示与原有告警");
    }
}

/// 提交 `DOC_A` 的一代，返回（读法，起始代次，单元格情况）。
fn commit_read_as(
    project: &TestProject,
    generation: u32,
    table: bool,
    ir: StagedIr<'static>,
) -> (Option<String>, Option<i64>, Option<String>) {
    let claimed = enqueue_and_claim(project, DOC_A, generation);
    let mut ir = ir;
    write_tx(&project.session, |tx| {
        let outcome = outcome(AttemptResult::Done);
        jobs::finish_with_budget(tx, &claimed, &outcome, TreeBudget::ABSOLUTE)?;
        super::super::commit_staged_read_as(tx, &claimed, &outcome, &mut ir, table)
    });
    read_as_of(project, generation)
}

fn read_as_of(
    project: &TestProject,
    generation: u32,
) -> (Option<String>, Option<i64>, Option<String>) {
    project
        .session
        .db
        .read(|view| {
            view.query_opt(
                "SELECT read_as, read_as_from_generation, read_as_table_content FROM prs_result \
                 WHERE document_id = ?1 AND generation = ?2",
                &[DOC_A.into(), i64::from(generation).into()],
                |row| {
                    Ok((
                        row.get_opt_text(0)?,
                        row.get_opt_i64(1)?,
                        row.get_opt_text(2)?,
                    ))
                },
            )
        })
        .expect("读")
        .expect("结果行")
}

// REQ: PRS-008（D201：成功代次记读法、起始代次与非空单元格的位置；旧代让位，摘要留着）
#[test]
fn prs_008_read_as_summary_follows_successful_generations() {
    let project = TestProject::new();
    let text = |value: &str| Some(value.to_string());
    let first_only = || table_ir("tsv", &[(0, 0, "a"), (0, 1, ""), (1, 0, "b")]);

    let gen0 = commit_read_as(&project, 0, false, table_ir("text", &[(0, 1, "x")]));
    assert_eq!(gen0, (None, None, None), "默认读法不记");
    let gen1 = commit_read_as(&project, 1, true, first_only());
    assert_eq!(gen1, (text("table"), Some(1), text("first_column_only")));
    let gen2 = commit_read_as(
        &project,
        2,
        true,
        table_ir("tsv", &[(0, 0, "a"), (3, 1, " ")]),
    );
    assert_eq!(gen2, (text("table"), Some(1), text("other_columns")));
    let gen3 = commit_read_as(&project, 3, true, table_ir("tsv", &[(0, 1, "")]));
    assert_eq!(gen3, (text("table"), Some(1), text("empty")));
    // 指定了表格，实际识别成别的格式：不给单元格摘要。
    let gen4 = commit_read_as(&project, 4, true, table_ir("text", &[(0, 0, "a")]));
    assert_eq!(gen4, (text("table"), Some(1), None));

    // 等口令的一代不记读法，也不推进边界。
    let blocked = enqueue_and_claim(&project, DOC_A, 5);
    write_tx(&project.session, |tx| {
        let outcome = outcome(AttemptResult::Blocked);
        jobs::finish_with_budget(tx, &blocked, &outcome, TreeBudget::ABSOLUTE)?;
        commit_blocked(tx, &blocked, &outcome, &mut first_only())
    });
    assert_eq!(read_as_of(&project, 5), (None, None, None));
    let gen6 = commit_read_as(&project, 6, true, first_only());
    assert_eq!(gen6.1, Some(1));

    // 撤回：从本代起算，之后同读法沿用。
    let gen7 = commit_read_as(&project, 7, false, table_ir("text", &[]));
    assert_eq!(gen7, (None, Some(7), None));
    let gen8 = commit_read_as(&project, 8, false, table_ir("text", &[]));
    assert_eq!(gen8, (None, Some(7), None));

    // 注销之后没有生效代次：与注销前最后成功的一代比，读法变了照样从新的一代算起。
    let gen9 = commit_read_as(&project, 9, true, first_only());
    assert_eq!(gen9.1, Some(9));
    write_tx(&project.session, |tx| {
        tx.execute(
            "UPDATE prs_result SET state = 'superseded' WHERE document_id = ?1",
            &[DOC_A.into()],
        )
    });
    let gen10 = commit_read_as(&project, 10, false, table_ir("text", &[]));
    assert_eq!(gen10, (None, Some(10), None));

    // 旧代让位的规则不变，摘要还能读到。
    let current = |generation| {
        project
            .session
            .db
            .read(|view| is_current_generation(view, DOC_A, generation))
            .expect("读")
    };
    assert!(current(10) && (0..10).all(|generation| !current(generation)));
    // 风险判定按“发布时的那一代还是不是当前代”决定要不要等：换过读法的旧代都要等，新代不用。
    let replaced = |generation: u32| {
        project
            .session
            .db
            .read(|view| {
                super::super::replaced_risk_generations(view, &[(DOC_A.into(), generation)])
            })
            .expect("读")
    };
    assert!((0..10).all(|generation| replaced(generation) == [DOC_A]));
    assert!(replaced(10).is_empty());
    assert_eq!(read_as_of(&project, 1), gen1);
}

// REQ: FND-001（每个解析器、每种质量标记、有没有内容逐个对一遍：没读到内容的一定有说法，漏一种就红）
#[test]
fn fnd_001_every_result_without_content_has_a_stated_outcome() {
    use super::{ENCRYPTED_WHOLE, FORMAT_PARSERS, Reading, reading};
    use crate::infra::sandbox::parsers::{
        container_parsers, image_parsers, pdf_parsers, text_parsers,
    };

    /// 没有内容时该怎么说；`None` 是标记自己另有一行说明，或不改变算不算读成。
    fn stated(flag: QualityFlag, detected: &str) -> Option<Reading> {
        match flag {
            QualityFlag::PasswordRequired => Some(Reading::Waiting),
            QualityFlag::MultiVolume => Some(Reading::Unreadable),
            QualityFlag::Encrypted => ENCRYPTED_WHOLE
                .contains(&detected)
                .then_some(Reading::Unreadable),
            QualityFlag::UnparsedFormat => Some(Reading::Unparsed),
            QualityFlag::PartialFailure
            | QualityFlag::Truncated
            | QualityFlag::OcrSkipped
            | QualityFlag::NoTextLayer
            | QualityFlag::PossiblyOutOfOrder
            | QualityFlag::OcrApplied
            | QualityFlag::GarbledTextLayer => None,
        }
    }
    let flags = [
        QualityFlag::PasswordRequired,
        QualityFlag::MultiVolume,
        QualityFlag::Encrypted,
        QualityFlag::UnparsedFormat,
        QualityFlag::PartialFailure,
        QualityFlag::Truncated,
        QualityFlag::OcrSkipped,
        QualityFlag::NoTextLayer,
        QualityFlag::PossiblyOutOfOrder,
        QualityFlag::OcrApplied,
        QualityFlag::GarbledTextLayer,
    ];
    let mut parsers: Vec<_> = [
        text_parsers(),
        container_parsers(),
        image_parsers(),
        pdf_parsers(),
    ]
    .into_iter()
    .flatten()
    .map(|parser| parser.id)
    .collect();
    parsers.push("clairmap.later".to_owned());
    for parser in &parsers {
        // 只识别的、只找文字的，与以后新加的：没有内容就是没有读。
        let fallback = match parser.as_str() {
            "clairmap.identify" | "clairmap.strings" | "clairmap.later" => Reading::Unparsed,
            "clairmap.archive" | "clairmap.mail" => Reading::Container,
            known => {
                assert!(FORMAT_PARSERS.contains(&known), "{known} 没有归类");
                Reading::Read
            }
        };
        assert_eq!(
            reading(parser, "ole", |_| false, false),
            fallback,
            "{parser}"
        );
        assert_eq!(
            reading(parser, "ole", |_| false, true),
            Reading::Read,
            "{parser}"
        );
        for flag in flags {
            let text = enum_text(&flag);
            for detected in ENCRYPTED_WHOLE.iter().copied().chain(["ole", ""]) {
                let got = |content| reading(parser, detected, |name| name == text, content);
                assert_eq!(
                    got(false),
                    stated(flag, detected).unwrap_or(fallback),
                    "{parser} {text} {detected}"
                );
                let with_content = match flag {
                    QualityFlag::PasswordRequired => Reading::Waiting,
                    QualityFlag::MultiVolume => Reading::Unreadable,
                    // 加密的旧版 Word 只交得出宏代码，正文没有读。
                    QualityFlag::Encrypted if detected == "doc" => Reading::Unreadable,
                    _ => Reading::Read,
                };
                assert_eq!(got(true), with_content, "{parser} {text} {detected}");
            }
        }
    }
}
