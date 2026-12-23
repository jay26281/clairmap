//! 读法的回执（D201）：汇总与逐条按关联任务实际怎么读来说，不把后一次选择的结果算到前一次头上。

use clairmap_contracts::ingest::{BatchShowParams, DuplicatePolicy, ImportReport, ReadAs};
use clairmap_contracts::read_as::{DocReadAs, ItemReadAs, TableContent};
use clairmap_contracts::worker::AttemptResult;

use super::fixture::Tree;
use super::pipeline::import;
use super::read_as::{TABLE, claim, finish, latest, only_document, request, run};
use super::support::write_tx;
use crate::infra::jobs::{self, Claimed};
use crate::infra::sandbox::AttemptOutcome;
use crate::modules::ingest::read_as::reparse;
use crate::modules::ingest::read_as_report::{self, CommandContext};
use crate::modules::ingest::test_support::TestProject;
use crate::modules::ingest::{self, run_upload};
use crate::modules::parse;
use crate::modules::project::ProjectSession;

/// `batch show` 看到的回执；`project` 固定写成 `p`，好核对整条命令。
fn receipt(session: &ProjectSession, batch: &str) -> ImportReport {
    let mut report = ingest::batch_report(
        session,
        &BatchShowParams {
            batch: batch.to_string(),
            project: None,
            status: None,
            limit: None,
            offset: None,
        },
    )
    .expect("批次报告");
    let context = CommandContext {
        project: "p",
        follow: " --no-parse",
    };
    session
        .db
        .read(|view| read_as_report::fill(view, &mut report, &context))
        .expect("回执");
    report
}

fn item(report: &ImportReport, name: &str) -> ItemReadAs {
    report
        .items
        .iter()
        .find(|item| item.path.ends_with(name))
        .and_then(|item| item.read_as.clone())
        .unwrap_or_else(|| panic!("{name} 没有回执"))
}

fn detail(session: &ProjectSession, document: &str) -> DocReadAs {
    session
        .db
        .read(|view| read_as_report::document(view, "p", document))
        .expect("读")
        .expect("有读法一节")
}

/// 不经 worker 发布一代结果：任务记成功，结果行按给定的读法摘要写。
fn publish(session: &ProjectSession, claimed: &Claimed, detected: &str, content: Option<&str>) {
    let table = session
        .db
        .read(|view| ingest::reads_as_table(view, &claimed.subject_id))
        .expect("读");
    write_tx(session, |tx| {
        jobs::finish(
            tx,
            claimed,
            &AttemptOutcome::bare(AttemptResult::Done, None),
        )?;
        parse::read_as::seed_published(tx, claimed, detected, table, content)
    });
}

// REQ: ING-001、PRS-008（D201：排队、读完、只有第一列、没有变化）
#[test]
fn ing_001_read_as_receipt_follows_the_linked_task() {
    let project = TestProject::new();
    let session = &project.session;
    let tree = Tree::new();
    tree.write("a.txt", TABLE);
    tree.write("b.md", b"# other\n");
    let batch = run(session, &tree, Some(ReadAs::Table));
    let document = receipt(session, &batch)
        .items
        .iter()
        .find(|item| item.path.ends_with("a.txt"))
        .and_then(|item| item.document_id.clone())
        .expect("资料");

    let waiting = receipt(session, &batch);
    let sum = waiting.read_as.clone().expect("汇总");
    assert_eq!(sum.requested, Some(ReadAs::Table));
    let undo = sum.undo_command.expect("整批撤回的命令");
    assert!(undo.starts_with("clairmap import "), "{undo}");
    assert!(
        undo.ends_with(
            " --recursive --max-files 5000000 --on-duplicate append --read-as auto --project p \
             --no-parse"
        ),
        "{undo}"
    );
    assert_eq!((sum.registered, sum.pending), (1, 1));
    assert_eq!((sum.inapplicable, sum.parsed_as_table), (1, 0));
    assert_eq!(item(&waiting, "a.txt").state.as_deref(), Some("queued"));
    let other = item(&waiting, "b.md");
    assert_eq!(other.outcome, "inapplicable");
    assert_eq!(other.reason.as_deref(), Some("file_name"));
    let shown = detail(session, &document);
    assert!(shown.eligible && !shown.applied);
    assert_eq!(shown.choice, Some(ReadAs::Table));
    assert_eq!(shown.waiting.as_deref(), Some("queued"));

    let mut claimed = claim(session);
    if claimed.subject_id != document {
        finish(session, &claimed);
        claimed = claim(session);
    }
    publish(session, &claimed, "tsv", Some("first_column_only"));
    let done = receipt(session, &batch);
    let sum = done.read_as.clone().expect("汇总");
    assert_eq!((sum.pending, sum.parsed_as_table), (0, 1));
    assert_eq!(sum.first_column_only, 1);
    let row = item(&done, "a.txt");
    assert_eq!(row.generation, Some(0));
    assert_eq!(row.table_content, Some(TableContent::FirstColumnOnly));
    let expected = format!("clairmap doc reparse {document} --read-as auto --project p");
    assert_eq!(row.command.as_deref(), Some(expected.as_str()));
    let shown = detail(session, &document);
    assert!(shown.applied && shown.waiting.is_none());
    assert_eq!(shown.generation, Some(0));

    let again = receipt(session, &run(session, &tree, Some(ReadAs::Table)));
    let sum = again.read_as.clone().expect("汇总");
    assert_eq!((sum.registered, sum.unchanged), (0, 1));
    assert_eq!(sum.parsed_as_table, 0, "上一批读的不算这一批的");

    // 没有给选项、也没有读法不同的：整个对象都不出现。
    let plain = receipt(session, &run(session, &tree, None));
    assert!(plain.read_as.is_none());
    assert!(plain.items.iter().all(|item| item.read_as.is_none()));
}

// REQ: PRS-008（D201：旧回执如实说后来又改了读法；上一代失败不算这一批的失败）
#[test]
fn prs_008_a_replaced_choice_is_never_reported_as_applied() {
    let project = TestProject::new();
    let session = &project.session;
    let tree = Tree::new();
    tree.write("a.txt", TABLE);
    run(session, &tree, None);
    let document = only_document(session);
    let table = run(session, &tree, Some(ReadAs::Table));
    let auto = run(session, &tree, Some(ReadAs::Auto));
    for published in [false, true] {
        if published {
            publish(session, &claim(session), "text", None);
        }
        let first = receipt(session, &table);
        let sum = first.read_as.clone().expect("汇总");
        assert_eq!((sum.registered, sum.replaced), (1, 1), "{published}");
        assert_eq!((sum.pending, sum.parsed_as_table), (0, 0));
        let row = item(&first, "a.txt");
        assert_eq!(row.reason.as_deref(), Some("replaced"));
        let expected = format!("clairmap doc reparse {document} --read-as table --project p");
        assert_eq!(row.command.as_deref(), Some(expected.as_str()));
        let second = receipt(session, &auto).read_as.expect("汇总");
        assert_eq!(second.pending, u64::from(!published));
        assert_eq!(second.replaced, 0);
    }

    // 指定了表格，实际识别成别的格式。
    let batch = run(session, &tree, Some(ReadAs::Table));
    publish(session, &claim(session), "pdf", None);
    let report = receipt(session, &batch);
    assert_eq!(report.read_as.clone().expect("汇总").parsed_as_table, 0);
    assert_eq!(item(&report, "a.txt").reason.as_deref(), Some("not_table"));

    write_tx(session, |tx| reparse(tx, &document, None));
    finish(session, &claim(session));
    let report = receipt(session, &run(session, &tree, Some(ReadAs::Table)));
    let sum = report.read_as.clone().expect("汇总");
    assert_eq!((sum.unchanged, sum.previous_failed), (1, 1));
    assert_eq!(sum.failed, 0);
    let expected = format!("clairmap doc reparse {document} --project p");
    assert_eq!(
        item(&report, "a.txt").command.as_deref(),
        Some(expected.as_str())
    );
}

// REQ: PRS-008（D201：读法当时没有变化、后来又改了的，旧回执不再说“没有变化”就完事）
#[test]
fn prs_008_an_unchanged_reading_changed_later_is_reported() {
    let project = TestProject::new();
    let session = &project.session;
    let tree = Tree::new();
    tree.write("a.txt", TABLE);
    run(session, &tree, Some(ReadAs::Table));
    let document = only_document(session);
    let batch = run(session, &tree, Some(ReadAs::Table));
    let same = receipt(session, &batch);
    let sum = same.read_as.clone().expect("汇总");
    assert_eq!((sum.unchanged, sum.replaced), (1, 0));
    assert_eq!(item(&same, "a.txt").reason, None);

    run(session, &tree, Some(ReadAs::Auto));
    let changed = receipt(session, &batch);
    let sum = changed.read_as.clone().expect("汇总");
    assert_eq!((sum.unchanged, sum.replaced), (1, 1));
    let row = item(&changed, "a.txt");
    assert_eq!(row.outcome, "unchanged");
    assert_eq!(row.reason.as_deref(), Some("replaced"));
    let expected = format!("clairmap doc reparse {document} --read-as table --project p");
    assert_eq!(row.command.as_deref(), Some(expected.as_str()));
}

// REQ: ING-005（D201：一批里有好几份资料时，各说各的读法，不串到别的资料上）
#[test]
fn ing_005_several_documents_each_report_their_own_reading() {
    let project = TestProject::new();
    let session = &project.session;
    let (first, again) = (Tree::new(), Tree::new());
    // 最早的出处分别是 .csv、.tsv、.txt；正文各不相同，都再以 .txt 与 .csv 交来一次。
    for (index, name) in ["a.csv", "b.tsv", "c.txt"].into_iter().enumerate() {
        let body = [TABLE, format!("行{index}\tx\n").as_bytes()].concat();
        first.write(name, &body);
        again.write(&format!("{}.txt", &name[..1]), &body);
        again.write(&format!("again-{}.csv", &name[..1]), &body);
    }
    run(session, &first, None);
    run(session, &again, Some(ReadAs::Table));
    // c 已经按表格读：以 .csv 交来的那一条不必提醒；a 是 .csv，说明指定不起作用；b 本来就一样。
    let report = receipt(session, &run(session, &again, Some(ReadAs::Table)));
    let reasons = |name: &str| item(&report, name).reason;
    assert_eq!(reasons("a.txt").as_deref(), Some("table_by_file_name"));
    assert_eq!(reasons("b.txt"), None);
    assert_eq!(reasons("c.txt"), None);
    assert_eq!(report.read_as.expect("汇总").unchanged, 3);

    // 改回文本之后，只有 c 以 .csv 交来的那一条要提醒。
    run(session, &again, Some(ReadAs::Auto));
    let report = receipt(session, &run(session, &again, None));
    let told: Vec<&str> = report
        .items
        .iter()
        .filter(|item| {
            let reason = item.read_as.as_ref().and_then(|row| row.reason.as_deref());
            reason == Some("read_as_text")
        })
        .map(|item| item.path.rsplit(['/', '\\']).next().unwrap_or(&item.path))
        .collect();
    assert_eq!(told, ["again-c.csv", "c.txt"]);
}

// REQ: ING-001（D201：整批撤回要带齐原来的选项；有一处不能原样照抄就不给命令，写明原因）
#[test]
fn ing_001_the_undo_command_is_exact_or_absent_with_a_reason() {
    let project = TestProject::new();
    let session = &project.session;
    let tree = Tree::new();
    tree.write("a.txt", TABLE);
    let summary = |max_files, exclude: &str| {
        let mut asked = request(&tree, Some(ReadAs::Table));
        asked.params.max_files = max_files;
        asked.params.exclude = vec![exclude.to_string()];
        let batch = import(session, &asked).report.batch.batch_id;
        receipt(session, &batch).read_as.expect("汇总")
    };
    let limited = summary(Some(7), "-old*");
    let undo = limited.undo_command.expect("命令");
    assert!(undo.contains(" --max-files 7 "), "{undo}");
    let quote = if cfg!(windows) { '"' } else { '\'' };
    assert!(
        undo.contains(&format!(" --exclude={quote}-old*{quote} ")),
        "以 - 开头的条件不能被当成选项：{undo}"
    );
    assert_eq!(limited.undo_unavailable, None);
    // 看不见的方向控制符，与名字不是合法文字时存下的替换字符。
    for pattern in ["\u{202e}gpj.*", "\u{fffd}*"] {
        let hidden = summary(None, pattern);
        assert_eq!(hidden.undo_command, None);
        assert_eq!(hidden.undo_unavailable.as_deref(), Some("path"));
    }
}

// REQ: ING-005（D201：正在解析时给完整命令；没有适用出处的给重新导入的命令）
#[test]
fn ing_005_conflicts_and_reminded_duplicates_get_a_command_that_works() {
    let project = TestProject::new();
    let session = &project.session;
    let log = Tree::new();
    log.write("a.log", TABLE);
    run(session, &log, None);
    let document = only_document(session);
    let busy = claim(session);
    let tree = Tree::new();
    let path = tree.write("a.txt", TABLE);
    let mut remind = request(&tree, Some(ReadAs::Table));
    remind.params.on_duplicate = Some(DuplicatePolicy::Remind);
    let batch = import(session, &remind).report.batch.batch_id;
    let report = receipt(session, &batch);
    assert_eq!(report.read_as.clone().expect("汇总").conflicts, 1);
    let row = item(&report, "a.txt");
    assert_eq!(row.outcome, "conflict");
    let command = row.command.expect("命令");
    assert!(command.starts_with("clairmap import "), "{command}");
    assert!(
        command.ends_with(" --read-as table --project p --on-duplicate remind --no-parse"),
        "{command}"
    );
    let name = path.file_name().and_then(|name| name.to_str()).expect("名");
    assert!(command.contains(name));

    // 有适用出处之后改给逐份重解析。
    let batch = run(session, &tree, Some(ReadAs::Table));
    let expected = format!("clairmap doc reparse {document} --read-as table --project p");
    assert_eq!(
        item(&receipt(session, &batch), "a.txt").command.as_deref(),
        Some(expected.as_str())
    );
    finish(session, &busy);
    assert_eq!(
        latest(session, &document).generation,
        0,
        "冲突没有排新的一代"
    );
}

// REQ: ING-005（D201：内容已在库、读法不同，不管有没有给选项都说明）
#[test]
fn ing_005_the_same_content_under_another_extension_reports_the_existing_reading() {
    let project = TestProject::new();
    let session = &project.session;
    let text = Tree::new();
    text.write("a.txt", TABLE);
    run(session, &text, None);
    let document = only_document(session);
    let table = Tree::new();
    table.write("a.tsv", TABLE);
    let report = receipt(session, &run(session, &table, None));
    let sum = report.read_as.clone().expect("汇总");
    assert_eq!((sum.requested, sum.existing_other_reading), (None, 1));
    let row = item(&report, "a.tsv");
    assert_eq!(row.outcome, "existing");
    assert_eq!(row.reason.as_deref(), Some("read_as_text"));
    let expected = format!("clairmap doc reparse {document} --read-as table --project p");
    assert_eq!(row.command.as_deref(), Some(expected.as_str()));

    let project = TestProject::new();
    let session = &project.session;
    run(session, &table, None);
    let kept = receipt(session, &run(session, &text, Some(ReadAs::Auto)));
    assert_eq!(
        kept.read_as.clone().expect("汇总").existing_other_reading,
        1
    );
    assert_eq!(
        item(&kept, "a.txt").reason.as_deref(),
        Some("table_by_file_name")
    );
    let same = receipt(session, &run(session, &text, Some(ReadAs::Table)));
    assert_eq!(same.read_as.expect("汇总").existing_other_reading, 0);
}

// REQ: ING-009、ING-001（D201：压缩包里的 .txt 不继承；上传的回执也认得明写的读法）
#[test]
fn ing_009_archive_members_are_counted_and_uploads_keep_the_request() {
    let project = TestProject::new();
    let session = &project.session;
    let tree = Tree::new();
    tree.write("外层.zip", b"PK\x03\x04 outer");
    tree.write("inner.bin", b"PK\x03\x04 inner");
    tree.write("one.md", b"# one\n");
    let batch = run(session, &tree, Some(ReadAs::Table));
    let report = receipt(session, &batch);
    let id = |name: &str| {
        report
            .items
            .iter()
            .find(|item| item.path.ends_with(name))
            .and_then(|item| item.document_id.clone())
            .expect("资料")
    };
    let member = |parent: &str, child: &str, name: &str| {
        write_tx(session, |tx| {
            let (hlc, client) = (tx.hlc_packed(), tx.client_id().to_string());
            let id = crate::infra::ids::uuid_v7().expect("ID");
            tx.execute(
                "INSERT INTO ing_provenance (provenance_id, batch_id, document_id, method, ordinal, \
                 file_name, parent_document_id, relation, size, created_by, created_hlc) \
                 VALUES (?1, ?2, ?3, 'member', 0, ?4, ?5, 'member', 5, ?6, ?7)",
                &[
                    format!("prv_{}", id.replace('-', "")).as_str().into(),
                    batch.as_str().into(),
                    child.into(),
                    name.into(),
                    parent.into(),
                    client.as_str().into(),
                    hlc.into(),
                ],
            )
            .map(|_| ())
        });
    };
    let (outer, inner, leaf) = (id("外层.zip"), id("inner.bin"), id("one.md"));
    member(&outer, &inner, "内层.zip");
    member(&outer, &leaf, "甲.TXT");
    member(&inner, &leaf, "乙.txt");
    member(&inner, &leaf, "丙.md");
    let sum = receipt(session, &batch).read_as.expect("汇总");
    assert_eq!(sum.archive_txt_not_inherited, 2);
    assert_eq!(sum.archives_pending, 2, "外层与内层都还没展开");

    let upload = run_upload(
        session,
        "名单.txt",
        TABLE,
        None,
        DuplicatePolicy::Append,
        Some(ReadAs::Table),
    )
    .expect("上传");
    let report = receipt(session, &upload.batch.batch_id);
    let sum = report.read_as.expect("汇总");
    assert_eq!(sum.requested, Some(ReadAs::Table));
    assert_eq!((sum.registered, sum.pending), (1, 1));
}
