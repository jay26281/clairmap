//! 导入、批次、文档与随手记命令的测试（ING-001、002、004、005，NTE-001、002，PRJ-006，PLT-018，ARC-007，LOG-001）：
//! 经 `Engine::run_command` 执行，覆盖结果契约、错误码、部分失败、分页、下一步建议、进度与审计里没有名称。
//! 流水线、续导与故障注入的细节测试在 `modules/ingest/tests/`，笔记模块的在 `modules/note/tests/`。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use clairmap_contracts::cli::ErrorCode;
use clairmap_contracts::ingest::{
    BatchList, DocumentDetail, DocumentList, DocumentProvenance, ImportParams, ImportReport,
};
use clairmap_contracts::note::NoteAddResult;
use clairmap_contracts::system::HelpText;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::*;
use crate::modules::audit::list_events;
use crate::modules::project;
use crate::runtime::test_support::Env;
use crate::{Engine, ProgressEvent, ProgressPhase};

fn ok<T: DeserializeOwned>(engine: &Engine, name: &str, params: Value) -> T {
    let reply = engine
        .run_command(name, params)
        .unwrap_or_else(|error| panic!("{name} 应成功：{error}"));
    assert!(reply.error.is_none(), "{name}：{:?}", reply.error);
    serde_json::from_value(reply.data).expect("输出符合契约")
}

fn fail(engine: &Engine, name: &str, params: Value) -> CommandError {
    match engine.run_command(name, params) {
        Err(error) => error,
        Ok(reply) => panic!("{name} 应失败：{:?}", reply.data),
    }
}

/// 在 `dir` 下写一个文件（父目录自动建），返回路径。
fn write(dir: &Path, rel: &str, body: &str) -> PathBuf {
    let path = dir.join(rel);
    fs::create_dir_all(path.parent().expect("有父目录")).expect("建目录");
    fs::write(&path, body).expect("写文件");
    path
}

fn text(path: &Path) -> String {
    path.display().to_string()
}

/// 资料目录（与密钥目录、数据目录并列，不在它们之内）：三个文件，其中两个内容相同。
fn corpus(env: &Env) -> PathBuf {
    let root = env.root().join("资料");
    write(&root, "合同.txt", "合同正文");
    write(&root, "报价/报价单.txt", "报价单正文");
    write(&root, "报价/合同副本.txt", "合同正文");
    root
}

fn import_dir(engine: &Engine, root: &Path) -> ImportReport {
    ok(
        engine,
        "import",
        json!({ "paths": [text(root)], "recursive": true }),
    )
}

#[test]
fn sch_004_batch_navigation_matches_full_refresh() {
    use crate::modules::ingest::test_support::write_tx;
    use crate::modules::navigation;

    let env = Env::new();
    let engine = env.engine();
    let first_dir = env.root().join("first");
    let other_dir = env.root().join("other");
    write(
        &first_dir,
        "a/first.bin",
        "clairmap-bench-0000000000000000\n",
    );
    write(
        &first_dir,
        "b/second.bin",
        "clairmap-bench-0000000000000001\n",
    );
    write(
        &first_dir,
        "b/copy.bin",
        "clairmap-bench-0000000000000000\n",
    );
    write(
        &other_dir,
        "renamed.txt",
        "clairmap-bench-0000000000000000\n",
    );
    write(
        &other_dir,
        "second.bin",
        "clairmap-bench-0000000000000001\n",
    );

    let first: ImportReport = ok(
        &engine,
        "import",
        json!({
            "paths":[first_dir], "recursive":true, "until":"none", "source":"first"
        }),
    );
    assert_eq!((first.counts.imported, first.counts.duplicate), (2, 1));
    let document = first
        .items
        .iter()
        .find_map(|item| item.document_id.as_ref())
        .unwrap();
    let _: Value = ok(
        &engine,
        "doc.classify",
        json!({"documents":[document], "tag":["manual"]}),
    );
    let repeated: ImportReport = ok(
        &engine,
        "import",
        json!({
            "paths":[other_dir], "recursive":true, "until":"none", "source":"second"
        }),
    );
    assert_eq!(repeated.counts.duplicate, 2);

    let snapshot = || -> (Value, Value, Value) {
        (
            ok(
                &engine,
                "doc.facets",
                json!({"facet":["dir","source","batch","format","status","category","sensitivity","tag"]}),
            ),
            ok(
                &engine,
                "doc.list",
                json!({"batch":repeated.batch.batch_id,"format_group":["other"]}),
            ),
            ok(&engine, "doc.list", json!({"tag":["manual"]})),
        )
    };
    let before = snapshot();
    assert_eq!(before.0["total"], 2);
    assert_eq!(before.1["page"]["total"], 2);
    assert_eq!(before.2["page"]["total"], 1);
    let (_, session) = crate::commands::ingest::read_session(&engine, None).unwrap();
    write_tx(&session, |tx| {
        for id in crate::modules::ingest::search_document_ids(&tx.query_view(), "", 2)? {
            navigation::refresh(tx, &id, false)?;
        }
        Ok::<_, crate::infra::db::SqlError>(())
    });
    assert_eq!(snapshot(), before);
}

#[test]
fn plt_019_import_navigation_survives_pipeline_budget_cutoff() {
    let env = Env::new();
    let engine = env.engine().with_progress(|event| {
        if matches!(event.phase, ProgressPhase::Indexing { .. }) && event.completed > 0 {
            // 在进度回调中耗尽预算，断言截止后的结果，耗时本身不作断言。
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
    });
    let source = write(
        &env.root(),
        "sample.bin",
        "clairmap-bench-0000000000000000\n",
    );
    let _: Value = ok(&engine, "import", json!({"paths":[source],"until":"none"}));
    let query = || {
        ok::<Value>(
            &engine,
            "doc.facets",
            json!({"facet":["dir","format","batch"]}),
        )
    };
    let before = query();
    assert_eq!(before["total"], 1);
    let bounded: Value = ok(
        &engine,
        "pipeline.run",
        json!({"segment":["index"],"budget_secs":1}),
    );
    assert_eq!(bounded["budget_reached"], true);
    assert_eq!(query(), before);
    let _: Value = ok(&engine, "pipeline.run", json!({"segment":["index"]}));
    assert_eq!(query(), before);
}

// ---------------------------------------------------------------------------------------------
// ING-001、ING-004
// ---------------------------------------------------------------------------------------------

#[test]
fn ing_001_import_files_and_folders_report_matches_the_contract() {
    let env = Env::new();
    let engine = env.engine();
    let root = corpus(&env);
    let report: ImportReport = ok(
        &engine,
        "import",
        json!({ "paths": [text(&root)], "recursive": true, "source": "客户提供" }),
    );
    assert_eq!(report.counts.files_seen, 3);
    assert_eq!(report.counts.imported, 2);
    assert_eq!(report.counts.duplicate, 1);
    assert_eq!((report.counts.skipped, report.counts.failed), (0, 0));
    assert_eq!(report.batch.kind, "import");
    assert_eq!(report.batch.state, "done");
    assert_eq!(report.batch.source.as_deref(), Some("客户提供"));
    assert_eq!(report.batch.roots, vec![text(&root)]);
    assert!(!report.resumed && report.omitted == 0);
    assert_eq!(report.items.len(), 3);
    assert!(
        report
            .items
            .iter()
            .all(|item| item.document_id.is_some() && item.path.starts_with(&text(&root)))
    );

    // 文档是内容级的：三个文件两个文档。
    let docs: DocumentList = ok(&engine, "doc.list", json!({}));
    assert_eq!(docs.documents.len(), 2);
    assert_eq!(docs.page.total, 2);

    // 单个文件作为根。
    let file = write(&root, "单个.txt", "单个文件的正文");
    let single: ImportReport = ok(&engine, "import", json!({ "paths": [text(&file)] }));
    assert_eq!(single.counts.imported, 1);
    assert_eq!(single.counts.files_seen, 1);

    // 多个根一次导入。
    let a = write(&root, "多根/甲.txt", "甲");
    let b = write(&root, "多根/乙.txt", "乙");
    let both: ImportReport = ok(&engine, "import", json!({ "paths": [text(&a), text(&b)] }));
    assert_eq!(both.counts.imported, 2);
}

#[test]
fn ing_001_missing_roots_are_partial_and_all_missing_is_not_found_without_a_batch() {
    let env = Env::new();
    let engine = env.engine();
    let root = corpus(&env);
    let missing = env.root().join("不存在的资料");

    let reply = engine
        .run_command(
            "import",
            json!({ "paths": [text(&root), text(&missing)], "recursive": true }),
        )
        .expect("部分失败也有完整结果");
    let error = reply.error.expect("有失败条目：PARTIAL");
    assert_eq!(error.code, ErrorCode::Partial);
    assert!(error.message.contains("1 个条目失败"), "{}", error.message);
    let report: ImportReport = serde_json::from_value(reply.data).expect("数据仍是完整报告");
    assert_eq!(report.counts.failed, 1);
    assert_eq!(report.counts.imported, 2, "好的根照常导入");
    assert!(
        report
            .items
            .iter()
            .any(|item| item.status == "failed" && item.reason.as_deref() == Some("not_found"))
    );
    let hint = error.hint.expect("有修复建议");
    assert!(
        hint.contains(&format!(
            "clairmap batch show {} --status failed",
            report.batch.batch_id
        )),
        "{hint}"
    );
    // 错误信息与建议里没有路径。
    assert!(!error.message.contains("不存在的资料") && !hint.contains("不存在的资料"));

    // 所有根都不存在：NOT_FOUND，且不建批次。
    let before: BatchList = ok(&engine, "batch.list", json!({ "kind": "all" }));
    let error = fail(&engine, "import", json!({ "paths": [text(&missing)] }));
    assert_eq!(error.code, ErrorCode::NotFound);
    let after: BatchList = ok(&engine, "batch.list", json!({ "kind": "all" }));
    assert_eq!(after.total, before.total, "没有建批次");
}

#[test]
fn ing_001_bad_import_arguments_are_usage_errors_that_do_not_echo_the_input() {
    let env = Env::new();
    let engine = env.engine();
    let root = corpus(&env);
    for params in [
        json!({}),
        json!({ "paths": [] }),
        json!({ "paths": [text(&root)], "bogus": 1 }),
        json!({ "paths": [text(&root)], "max_size": "很大很大SECRET" }),
        json!({ "paths": [text(&root)], "include": ["[SECRET"] }),
        json!({ "paths": [text(&root)], "max_items": 10001 }),
        json!({ "paths": [text(&root)], "depth": "三层" }),
        json!({ "paths": [text(&root)], "source": "含控制字符\u{1b}SECRET" }),
        json!({ "paths": [text(&root)], "source_for": ["没有等号SECRET"] }),
        json!({ "paths": [text(&root)], "on_duplicate": "skip" }),
    ] {
        let error = fail(&engine, "import", params.clone());
        assert_eq!(error.code, ErrorCode::Usage, "{params}：{}", error.message);
        assert!(
            !error.message.contains("SECRET"),
            "错误信息不得回显输入：{}",
            error.message
        );
    }
}

#[test]
fn ing_004_import_report_lists_at_most_max_items_per_status_and_batch_show_pages_the_rest() {
    let env = Env::new();
    let engine = env.engine();
    let root = env.root().join("二十个文件");
    for index in 0..20 {
        write(
            &root,
            &format!("f{index:02}.txt"),
            &format!("第 {index} 个文件"),
        );
    }
    let report: ImportReport = ok(
        &engine,
        "import",
        json!({ "paths": [text(&root)], "max_items": 5 }),
    );
    assert_eq!(report.counts.imported, 20);
    assert_eq!(report.items.len(), 5, "每种状态最多列 max_items 条");
    assert_eq!(report.omitted, 15);
    assert_eq!(
        (report.page.offset, report.page.limit, report.page.total),
        (0, 5, 20)
    );
    let id = report.batch.batch_id.clone();

    // batch show 分页取回全部，顺序稳定，没有重复也没有遗漏。
    let mut seen: Vec<String> = Vec::new();
    for offset in [0, 7, 14] {
        let page: ImportReport = ok(
            &engine,
            "batch.show",
            json!({ "batch": id, "limit": 7, "offset": offset }),
        );
        assert_eq!(page.page.total, 20);
        assert_eq!(page.batch.batch_id, id);
        seen.extend(page.items.iter().map(|item| item.path.clone()));
    }
    assert_eq!(seen.len(), 20);
    let mut unique = seen.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), 20, "分页没有重复");
    assert_eq!(seen, {
        let mut sorted = seen.clone();
        sorted.sort();
        sorted
    });

    // 状态过滤。
    let imported: ImportReport = ok(
        &engine,
        "batch.show",
        json!({ "batch": id, "status": "imported", "limit": 3 }),
    );
    assert_eq!((imported.items.len(), imported.page.total), (3, 20));
    let failed: ImportReport = ok(
        &engine,
        "batch.show",
        json!({ "batch": id, "status": "failed" }),
    );
    assert!(failed.items.is_empty() && failed.page.total == 0);

    // 批次的几种指定方式：@last、随机后缀、完整 ID 得到同一个批次。
    let suffix = id.rsplit('-').next().expect("随机后缀").to_string();
    for given in [
        "@last".to_string(),
        suffix,
        id.to_uppercase(),
        format!(" {id} "),
    ] {
        let shown: ImportReport = ok(&engine, "batch.show", json!({ "batch": given }));
        assert_eq!(shown.batch.batch_id, id, "{given}");
    }
}

#[test]
fn ing_004_batch_and_document_commands_report_unknown_and_malformed_selectors() {
    let env = Env::new();
    let engine = env.engine();
    let root = corpus(&env);
    let first = import_dir(&engine, &root);
    let second = import_dir(&engine, &root);

    for (name, params, code) in [
        (
            "batch.show",
            json!({ "batch": "01900000-0000-7000-8000-000000000000" }),
            ErrorCode::NotFound,
        ),
        ("batch.show", json!({ "batch": "" }), ErrorCode::Usage),
        (
            "batch.show",
            json!({ "batch": "@last", "limit": 0 }),
            ErrorCode::Usage,
        ),
        ("batch.list", json!({ "limit": 0 }), ErrorCode::Usage),
        (
            "doc.show",
            json!({ "document": "doc_ffffffffffffffffffffffffffffffff" }),
            ErrorCode::NotFound,
        ),
        (
            "doc.show",
            json!({ "document": "doc_12" }),
            ErrorCode::Usage,
        ),
        (
            "doc.list",
            json!({ "batch": "不存在的批次" }),
            ErrorCode::NotFound,
        ),
        (
            "doc.provenance",
            json!({ "document": "doc_ffffffffffffffffffffffffffffffff" }),
            ErrorCode::NotFound,
        ),
    ] {
        let error = fail(&engine, name, params.clone());
        assert_eq!(error.code, code, "{name} {params}：{}", error.message);
    }

    // 含糊的前缀：两个批次共享前 8 个字符时报冲突并列出候选（跨过时间戳进位的那一刻两个前缀不同，不断言）。
    let (a, b) = (&first.batch.batch_id, &second.batch.batch_id);
    if a[..8] == b[..8] {
        let error = fail(&engine, "batch.show", json!({ "batch": &a[..8] }));
        assert_eq!(error.code, ErrorCode::Conflict);
        assert!(error.message.contains(a.as_str()) && error.message.contains(b.as_str()));
    }
    // @last 指向最近的一个。
    let last: ImportReport = ok(&engine, "batch.show", json!({ "batch": "@last" }));
    assert_eq!(&last.batch.batch_id, b);
}

// ---------------------------------------------------------------------------------------------
// ING-005、文档命令
// ---------------------------------------------------------------------------------------------

#[test]
fn ing_005_reimport_appends_provenance_and_remind_only_reports() {
    let env = Env::new();
    let engine = env.engine();
    let root = env.root().join("一份资料");
    write(&root, "口令.txt", "同一份内容");

    let first = import_dir(&engine, &root);
    assert_eq!(first.counts.imported, 1);
    let document = first.items[0].document_id.clone().expect("文档 ID");

    // 再导一次：重复，追加出处，重复项说明它第一次是什么时候、以什么名字进来的。
    let again = import_dir(&engine, &root);
    assert_eq!((again.counts.imported, again.counts.duplicate), (0, 1));
    let item = &again.items[0];
    assert_eq!(item.status, "duplicate");
    assert_eq!(item.document_id.as_deref(), Some(document.as_str()));
    assert!(item.provenance_id.is_some(), "append：追加出处");
    let first_seen = item.duplicate_of.as_ref().expect("重复项带首次信息");
    assert_eq!(first_seen.first_batch_id, first.batch.batch_id);
    assert_eq!(first_seen.first_file_name.as_deref(), Some("口令.txt"));
    assert_eq!(first_seen.first_method, "folder");

    let provenance: DocumentProvenance =
        ok(&engine, "doc.provenance", json!({ "document": document }));
    assert_eq!(provenance.page.total, 2);
    assert!(!provenance.provenance[0].appended_duplicate);
    assert!(provenance.provenance[1].appended_duplicate);
    assert_eq!(provenance.provenance[0].batch_id, first.batch.batch_id);

    // remind：不追加出处，只提醒。
    let remind: ImportReport = ok(
        &engine,
        "import",
        json!({ "paths": [text(&root)], "recursive": true, "on_duplicate": "remind" }),
    );
    assert_eq!(remind.counts.duplicate, 1);
    assert!(remind.items[0].provenance_id.is_none());
    assert!(remind.items[0].duplicate_of.is_some());
    let provenance: DocumentProvenance =
        ok(&engine, "doc.provenance", json!({ "document": document }));
    assert_eq!(provenance.page.total, 2, "remind 不追加出处");

    // 文档详情与前缀。
    let detail: DocumentDetail = ok(&engine, "doc.show", json!({ "document": &document[..12] }));
    assert_eq!(detail.document.document_id, document);
    assert_eq!(detail.document.provenance_count, 2);
    assert_eq!(detail.document.sha256.len(), 64);
    assert_eq!(detail.document.size, "同一份内容".len() as u64);
    assert!(detail.object.is_some_and(|object| object.stored_size > 0));
    let origin = detail.first_provenance.expect("首次出处");
    assert_eq!(origin.file_name.as_deref(), Some("口令.txt"));
    assert_eq!(origin.method, "folder");
}

#[test]
fn ing_004_batch_list_shows_counts_and_defaults_to_imports_only() {
    let env = Env::new();
    let engine = env.engine();
    let root = corpus(&env);
    let report = import_dir(&engine, &root);
    let _: NoteAddResult = ok(&engine, "note.add", json!({ "text": "一条笔记" }));

    let imports: BatchList = ok(&engine, "batch.list", json!({}));
    assert_eq!(imports.total, 1, "缺省只列导入");
    assert_eq!(imports.batches[0].batch.batch_id, report.batch.batch_id);
    assert_eq!(imports.batches[0].counts.imported, 2);
    let notes: BatchList = ok(&engine, "batch.list", json!({ "kind": "note" }));
    assert_eq!(notes.total, 1);
    assert_eq!(notes.batches[0].batch.kind, "note");
    let all: BatchList = ok(&engine, "batch.list", json!({ "kind": "all", "limit": 1 }));
    assert_eq!((all.total, all.batches.len()), (2, 1));

    // 文档列表按批次筛选。
    let by_batch: DocumentList = ok(
        &engine,
        "doc.list",
        json!({ "batch": report.batch.batch_id, "limit": 1, "offset": 1 }),
    );
    assert_eq!((by_batch.page.total, by_batch.documents.len()), (2, 1));
}

// ---------------------------------------------------------------------------------------------
// ING-002、PRJ-006：拒绝与记账
// ---------------------------------------------------------------------------------------------

fn denied_events(engine: &Engine, action: &str) -> Vec<crate::modules::audit::EventSummary> {
    let runtime = engine.runtime().expect("状态");
    list_events(&runtime.global)
        .expect("读全局链")
        .into_iter()
        .filter(|event| event.action == action && event.outcome == "denied")
        .collect()
}

#[test]
fn ing_002_roots_inside_the_data_or_key_dir_are_denied_and_recorded_in_the_global_chain() {
    let env = Env::new();
    let engine = env.engine();
    let _ = import_dir(&engine, &corpus(&env));
    let project_id = engine.runtime().expect("状态").default_project_id.clone();
    let before: BatchList = ok(&engine, "batch.list", json!({ "kind": "all" }));

    for dir in [
        env.data_dir(),
        env.data_dir().join("projects"),
        env.key_dir(),
    ] {
        let error = fail(
            &engine,
            "import",
            json!({ "paths": [text(&dir)], "recursive": true }),
        );
        assert_eq!(error.code, ErrorCode::Denied, "{}", dir.display());
        assert!(
            !error.message.contains(&text(&dir)),
            "错误信息不得回显路径：{}",
            error.message
        );
    }
    let events = denied_events(&engine, "import");
    assert_eq!(events.len(), 3, "每次拒绝在全局链记一条 denied：{events:?}");
    for event in &events {
        assert_eq!(event.target.as_deref(), Some(project_id.as_str()));
        assert!(
            event
                .detail
                .as_ref()
                .is_some_and(|detail| detail.to_string().contains("own_data")),
            "{event:?}"
        );
    }
    let after: BatchList = ok(&engine, "batch.list", json!({ "kind": "all" }));
    assert_eq!(after.total, before.total, "被拒绝时不建批次");
}

#[test]
fn prj_006_archived_projects_reject_import_and_note_add_with_denied_events_but_still_read() {
    let env = Env::new();
    let engine = env.engine();
    let root = corpus(&env);
    let report = import_dir(&engine, &root);
    let note: NoteAddResult = ok(&engine, "note.add", json!({ "text": "归档前的笔记" }));
    let _ = ok::<Value>(&engine, "project.archive", json!({}));

    let rejected = fail(
        &engine,
        "import",
        json!({ "paths": [text(&root)], "recursive": true }),
    );
    assert_eq!(rejected.code, ErrorCode::Denied);
    assert!(
        rejected
            .hint
            .as_deref()
            .is_some_and(|hint| hint.contains("unarchive")),
        "{rejected:?}"
    );
    let rejected = fail(&engine, "note.add", json!({ "text": "归档后的笔记" }));
    assert_eq!(rejected.code, ErrorCode::Denied);
    assert_eq!(denied_events(&engine, "import").len(), 1);
    assert_eq!(denied_events(&engine, "note_add").len(), 1);

    // 读命令照常可用。
    let batches: BatchList = ok(&engine, "batch.list", json!({ "kind": "all" }));
    assert_eq!(batches.total, 2);
    let shown: ImportReport = ok(
        &engine,
        "batch.show",
        json!({ "batch": report.batch.batch_id }),
    );
    assert_eq!(shown.counts.imported, 2);
    let detail: DocumentDetail = ok(&engine, "doc.show", json!({ "document": note.document_id }));
    assert_eq!(detail.document.provenance_count, 1);

    // 恢复归档之后写入又可以了。
    let _ = ok::<Value>(&engine, "project.unarchive", json!({}));
    let again: NoteAddResult = ok(&engine, "note.add", json!({ "text": "恢复后的笔记" }));
    assert!(again.created_note);
}

// ---------------------------------------------------------------------------------------------
// NTE-001、NTE-002
// ---------------------------------------------------------------------------------------------

#[test]
fn nte_001_note_add_rejects_bad_input_before_touching_any_state() {
    let env = Env::new();
    let engine = env.engine();
    // 输入检查先于初始化：没有输入、两个输入源、字面的 "-" 都不创建任何目录。
    for (params, needle) in [
        (json!({}), "没有给出笔记内容"),
        (json!({ "source": "只有来源" }), "没有给出笔记内容"),
        (json!({ "text": "x", "from_clipboard": true }), "只能给一个"),
        (json!({ "text": "-" }), "标准输入"),
    ] {
        let error = fail(&engine, "note.add", params.clone());
        assert_eq!(error.code, ErrorCode::Usage, "{params}");
        assert!(error.message.contains(needle), "{}", error.message);
    }
    assert!(
        !env.key_dir().exists() && !env.data_dir().exists(),
        "用法错误不得触发初始化"
    );
    let error = fail(&engine, "note.add", json!({}));
    assert!(
        error
            .hint
            .as_deref()
            .is_some_and(|hint| hint.contains("--text -")),
        "没有输入时提示标准输入：{error:?}"
    );

    // 进入核心之后的输入问题：空白、含控制字符的来源、超过 16 MiB。
    for (params, hint_needle) in [
        (json!({ "text": "  \n\t " }), "不能为空"),
        // 只有零宽字符、BOM 与双向控制字符：看不见任何东西，按空处理（K11）。
        (
            json!({ "text": "\u{200B}\u{FEFF}\u{200D}\u{202E} " }),
            "不能为空",
        ),
        (
            json!({ "text": "内容", "source": "含\u{1b}控制字符" }),
            "来源说明",
        ),
        (
            json!({ "text": "x".repeat(16 * 1024 * 1024 + 1) }),
            "clairmap import",
        ),
        (json!({ "text": "内容", "unknown": 1 }), "参数"),
    ] {
        let error = fail(&engine, "note.add", params.clone());
        assert_eq!(error.code, ErrorCode::Usage, "{}", error.message);
        assert!(
            error.message.contains(hint_needle)
                || error
                    .hint
                    .as_deref()
                    .is_some_and(|hint| hint.contains(hint_needle)),
            "{error:?}"
        );
        assert!(!error.message.contains("控制字符\u{1b}"), "不回显来源");
    }
}

#[test]
fn nte_001_note_add_stores_the_text_as_a_document_shared_with_imported_files() {
    let env = Env::new();
    let engine = env.engine();
    let body = "OA 管理员账号待核实\r\n第二行（不改写换行）\n";
    let added: NoteAddResult = ok(
        &engine,
        "note.add",
        json!({ "text": body, "source": "现场访谈" }),
    );
    assert!(added.created_note && added.created_document);
    assert!(added.note_id.is_some() && added.batch_id.is_some() && added.provenance_id.is_some());
    assert!(added.duplicate.is_none());
    assert_eq!(added.size, body.len() as u64);

    let detail: DocumentDetail = ok(
        &engine,
        "doc.show",
        json!({ "document": added.document_id }),
    );
    assert_eq!(
        detail.document.size,
        body.len() as u64,
        "原样保存，不改写换行"
    );
    let origin = detail.first_provenance.expect("首次出处");
    assert_eq!(origin.method, "note");
    assert_eq!(origin.source.as_deref(), Some("现场访谈"));
    assert!(origin.path.is_none() && origin.file_name.is_none());

    // 笔记批次与导入批次分开列。
    let notes: BatchList = ok(&engine, "batch.list", json!({ "kind": "note" }));
    assert_eq!(notes.total, 1);
    let imports: BatchList = ok(&engine, "batch.list", json!({}));
    assert_eq!(imports.total, 0);

    // 同样内容的文件再导入：重复，首次是随手记。
    let root = env.root().join("同样的内容");
    write(&root, "口令.txt", body);
    let report = import_dir(&engine, &root);
    assert_eq!((report.counts.imported, report.counts.duplicate), (0, 1));
    let first = report.items[0]
        .duplicate_of
        .as_ref()
        .expect("重复项带首次信息");
    assert_eq!(first.first_method, "note");
    assert_eq!(first.document_id, added.document_id);

    // 同样的笔记再记一次（缺省 append）：新建笔记，结果带首次信息，建议查看出处（这里数建议的条数，所以不接着解析）。
    let reply = engine
        .run_command("note.add", json!({ "text": body, "no_parse": true }))
        .expect("成功");
    let again: NoteAddResult = serde_json::from_value(reply.data.clone()).expect("契约");
    assert!(again.created_note && !again.created_document);
    assert_eq!(
        again.duplicate.as_ref().map(|d| d.first_method.as_str()),
        Some("note")
    );
    let spec = find("note.add").expect("已登记");
    let steps = spec.suggestions(&reply.data);
    assert_eq!(steps.len(), 1, "{steps:?}");
    assert!(steps[0].contains(&format!("clairmap doc provenance {}", again.document_id)));
}

#[test]
fn nte_002_remind_keeps_the_existing_note_and_the_configured_default_applies() {
    let env = Env::new();
    let engine = env.engine();
    let first: NoteAddResult = ok(&engine, "note.add", json!({ "text": "提醒用的笔记" }));
    let note_id = first.note_id.clone().expect("笔记 ID");

    let remind: NoteAddResult = ok(
        &engine,
        "note.add",
        json!({ "text": "提醒用的笔记", "on_duplicate": "remind" }),
    );
    assert!(!remind.created_note && !remind.created_document);
    assert_eq!(
        remind.note_id.as_deref(),
        Some(note_id.as_str()),
        "返回已有的笔记"
    );
    assert!(remind.batch_id.is_none() && remind.provenance_id.is_none());
    assert!(remind.duplicate.is_some());

    // 配置里的缺省策略：命令行选项优先于它。
    let _ = ok::<Value>(
        &engine,
        "config.set",
        json!({ "key": "import.on_duplicate", "value": "remind" }),
    );
    let by_config: NoteAddResult = ok(&engine, "note.add", json!({ "text": "提醒用的笔记" }));
    assert!(!by_config.created_note, "配置 remind 生效");
    let explicit: NoteAddResult = ok(
        &engine,
        "note.add",
        json!({ "text": "提醒用的笔记", "on_duplicate": "append" }),
    );
    assert!(explicit.created_note, "命令行的 append 优先于配置");
    let batches: BatchList = ok(&engine, "batch.list", json!({ "kind": "note" }));
    assert_eq!(batches.total, 2, "只有 append 建了批次");
}

#[test]
fn nte_001_clipboard_input_matches_the_text_input_when_a_desktop_session_exists() {
    // 没有桌面会话（CI、无头环境）读不到剪贴板：跳过。
    let Ok(clipboard) = clairmap_platform::clipboard::read_text() else {
        eprintln!("没有可用的剪贴板，跳过");
        return;
    };
    if clipboard.trim().is_empty() || clipboard.len() > 1024 * 1024 {
        eprintln!("剪贴板为空或过大，跳过");
        return;
    }
    let env = Env::new();
    let engine = env.engine();
    let by_clipboard: NoteAddResult = ok(&engine, "note.add", json!({ "from_clipboard": true }));
    let by_text: NoteAddResult = ok(&engine, "note.add", json!({ "text": clipboard.as_str() }));
    assert_eq!(
        by_clipboard.document_id, by_text.document_id,
        "两种输入入库的内容一致"
    );
    assert!(by_clipboard.created_document && !by_text.created_document);
    let detail: DocumentDetail = ok(
        &engine,
        "doc.show",
        json!({ "document": by_text.document_id }),
    );
    let digest = Sha256::digest(clipboard.as_bytes());
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    assert_eq!(detail.document.sha256, hex);
}

// ---------------------------------------------------------------------------------------------
// PLT-018：下一步建议与进度
// ---------------------------------------------------------------------------------------------

#[test]
fn plt_018_id_text_accepts_only_plain_identifiers() {
    let data = |value: &str| json!({ "id": value });
    for good in [
        "01900000-0000-7000-8000-000000000000",
        "doc_0192f3c17a2e7b108c3d5e4f60718293",
        "a",
    ] {
        assert_eq!(id_text(&data(good), "/id").as_deref(), Some(good));
    }
    let long = "a".repeat(65);
    for bad in [
        "",
        "a b",
        "a;b",
        "a`b",
        "$(x)",
        "x\n",
        "\u{1b}[31m",
        "含中文",
        "a'b",
        "a\"b",
        "a&b",
        "a|b",
        "../x",
        long.as_str(),
    ] {
        assert_eq!(id_text(&data(bad), "/id"), None, "{bad:?}");
    }
    assert_eq!(id_text(&json!({}), "/id"), None);
    assert_eq!(id_text(&json!({ "id": 7 }), "/id"), None);
}

#[test]
fn plt_018_import_next_steps_hold_only_ids_never_names() {
    let env = Env::new();
    let engine = env.engine();
    // 故意取含 shell 元字符与中文的名称：它们不得出现在建议里。
    let hostile_names = [
        "客户机密$(calc).txt",
        "危险'目录",
        "a;b&c.txt",
        "反引号`x`.txt",
    ];
    let root = env.root().join("敏感;资料目录");
    write(&root, hostile_names[0], "第一份");
    write(&root, hostile_names[2], "第一份");
    write(&root, &format!("{}/内部.txt", hostile_names[1]), "第二份");
    write(&root, hostile_names[3], "第三份");
    let missing = env.root().join("缺失的`根`");
    let hostile_source = "来源;rm -rf /";

    // 不递归（子目录被跳过）、有重复、有失败（缺失的根）：三类建议都会出现。
    let reply = engine
        .run_command(
            "import",
            json!({ "paths": [text(&root), text(&missing)], "source": hostile_source }),
        )
        .expect("部分失败也有结果");
    assert_eq!(
        reply.error.as_ref().map(|error| error.code),
        Some(ErrorCode::Partial)
    );
    let report: ImportReport = serde_json::from_value(reply.data.clone()).expect("契约");
    let id = report.batch.batch_id.clone();
    let steps = find("import").expect("已登记").suggestions(&reply.data);
    assert!(steps.len() >= 4, "{steps:#?}");
    let known = [
        "clairmap",
        "import",
        "batch",
        "show",
        "doc",
        "list",
        "--status",
        "failed",
        "duplicate",
        "--batch",
        "--recursive",
        "--max-files",
        // 接着解析的结果给出的建议（测试环境里没有 worker：文件解析不可用 → doctor）
        "doctor",
        "parse",
        "status",
        "run",
        "--retry-failed",
    ];
    for step in &steps {
        assert!(step.starts_with("clairmap "), "{step}");
        let command = step.split("  # ").next().expect("命令部分");
        for token in command.split_whitespace() {
            assert!(
                known.contains(&token) || token == id || token.starts_with('<'),
                "建议里出现了不该有的内容 {token:?}：{step}"
            );
        }
        for hostile in hostile_names
            .iter()
            .chain([&hostile_source, &"敏感", &"缺失的"])
        {
            assert!(!step.contains(hostile), "{hostile}：{step}");
        }
    }
    assert!(
        steps
            .iter()
            .any(|step| step.contains("--status failed") && step.contains(&id))
    );
    assert!(steps.iter().any(|step| step.contains("--status duplicate")));
    assert!(steps.iter().any(|step| step.contains("--recursive")));
    assert!(
        steps
            .iter()
            .any(|step| step.contains(&format!("clairmap doc list --batch {id}")))
    );
}

#[test]
fn plt_018_next_steps_drop_tampered_ids_and_stay_quiet_when_there_is_nothing_to_say() {
    let spec = find("import").expect("已登记");
    // ID 里夹带了命令：整组建议丢掉，不输出。
    let tampered = json!({
        "batch": { "batch_id": "0190; rm -rf /" },
        "counts": { "failed": 1, "duplicate": 1 },
        "items": [],
    });
    assert!(spec.suggestions(&tampered).is_empty());
    assert!(spec.suggestions(&Value::Null).is_empty());
    // 没有 next_steps 的命令什么也没有。
    assert!(
        find("doctor")
            .expect("已登记")
            .suggestions(&json!({}))
            .is_empty()
    );
    // 命中限额才有提高上限的建议。
    let limited = json!({
        "batch": { "batch_id": "01900000-0000-7000-8000-000000000000" },
        "counts": { "failed": 0, "duplicate": 0 },
        "items": [],
        "limits_hit": ["too_many_files"],
    });
    assert!(
        spec.suggestions(&limited)
            .iter()
            .any(|step| step.contains("--max-files"))
    );
}

#[test]
fn plt_018_project_create_suggests_importing_into_the_new_project_by_id_only() {
    let env = Env::new();
    let engine = env.engine();
    let reply = engine
        .run_command(
            "project.create",
            json!({ "company_name": "机密客户示例有限公司", "short_name": "机密客户" }),
        )
        .expect("成功");
    let id = reply.data["id"].as_str().expect("项目 ID").to_string();
    let steps = find("project.create")
        .expect("已登记")
        .suggestions(&reply.data);
    assert_eq!(steps.len(), 2, "{steps:?}");
    assert!(
        steps[0].starts_with("clairmap import <路径>")
            && steps[0].contains(&format!("--project {id}"))
    );
    assert!(steps[1].starts_with(&format!("clairmap project use {id}")));
    for step in &steps {
        assert!(!step.contains("机密"), "建议里不得有名称：{step}");
    }
    // 已经是当前项目时不必带 --project。
    let current = json!({ "id": id, "current": true });
    let steps = find("project.create")
        .expect("已登记")
        .suggestions(&current);
    assert_eq!(steps.len(), 1);
    assert!(!steps[0].contains("--project"));
}

#[test]
fn plt_018_the_engine_forwards_progress_events_without_names() {
    let env = Env::new();
    let events: Arc<Mutex<Vec<ProgressEvent>>> = Arc::default();
    let sink = Arc::clone(&events);
    let engine = env
        .engine()
        .with_progress(move |event| sink.lock().expect("锁").push(event));
    assert!(format!("{engine:?}").contains("has_progress: true"));
    let root = corpus(&env);
    let report = import_dir(&engine, &root);

    let events = events.lock().expect("锁").clone();
    assert!(events.len() >= 2, "{events:?}");
    let first = &events[0];
    assert_eq!(first.phase, ProgressPhase::Scanning);
    assert_eq!(first.completed, 0);
    let imported: Vec<_> = events
        .iter()
        .filter(|event| !event.batch_id.is_empty())
        .collect();
    let last = imported.last().expect("有导入事件");
    assert_eq!(last.phase, ProgressPhase::Finishing);
    assert_eq!(last.files_seen, 3);
    assert_eq!(last.completed, 3);
    assert!(
        imported
            .iter()
            .all(|event| event.batch_id == report.batch.batch_id)
    );
    assert!(
        imported
            .windows(2)
            .all(|pair| pair[0].completed <= pair[1].completed),
        "已处理数单调不减"
    );
    let shown = format!("{events:?}");
    for name in ["合同", "报价", "资料"] {
        assert!(!shown.contains(name), "进度事件不含名称：{shown}");
    }
    // 没有回调的引擎照常工作。
    assert!(format!("{:?}", env.engine()).contains("has_progress: false"));
}

// ---------------------------------------------------------------------------------------------
// LOG-001：审计里没有名称
// ---------------------------------------------------------------------------------------------

#[test]
fn log_001_import_and_note_events_hold_only_counts_ids_and_flags() {
    let env = Env::new();
    let engine = env.engine();
    let root = env.root().join("机密资料目录");
    write(&root, "机密客户-口令清单.txt", "NOTE-SECRET-TEXT 的内容");
    let _ = ok::<ImportReport>(
        &engine,
        "import",
        json!({ "paths": [text(&root)], "source": "机密来源标记" }),
    );
    let _ = ok::<NoteAddResult>(
        &engine,
        "note.add",
        json!({ "text": "NOTE-SECRET-TEXT 的笔记", "source": "机密来源标记" }),
    );

    let runtime = engine.runtime().expect("状态");
    let db = project::open_project_db(&runtime.project_env(), &runtime.default_project_id)
        .expect("打开项目库");
    let mut dump = String::new();
    let mut actions = Vec::new();
    for chain in [
        list_events(&db).expect("项目链"),
        list_events(&runtime.global).expect("全局链"),
    ] {
        for event in chain {
            actions.push(event.action.clone());
            dump.push_str(&format!("{event:?}\n"));
        }
    }
    for action in ["import", "note_add"] {
        assert!(
            actions.iter().any(|found| found == action),
            "{action}：{actions:?}"
        );
    }
    for secret in [
        "机密客户",
        "口令清单",
        "NOTE-SECRET",
        "机密来源",
        "机密资料目录",
    ] {
        assert!(
            !dump.contains(secret),
            "审计事件里不得出现 {secret}：{dump}"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// ARC-007：整数选项与注册表
// ---------------------------------------------------------------------------------------------

#[test]
fn arc_007_new_commands_are_registered_with_groups_scope_audit_and_integer_options() {
    for name in [
        "import",
        "batch.list",
        "batch.show",
        "doc.list",
        "doc.show",
        "doc.provenance",
        "doc.locate",
        "search.project-text",
        "search.query",
        "search.filter",
        "note.add",
        "extract.run",
        "extract.status",
        "extract.relaxed-list",
        "mention.list",
        "mention.show",
        "finding.list",
        "finding.stats",
        "finding.show",
        "finding.marks",
        "finding.decide",
        "finding.export",
        "finding.run",
        "rule.list",
        "rule.show",
        "rule.test",
        "rule.check",
        "rule.import",
        "rule.enable",
        "rule.disable",
    ] {
        let spec = find(name).unwrap_or_else(|| panic!("{name} 未登记"));
        assert!(
            spec.is_engine() && spec.needs_state && spec.scope == Scope::Project,
            "{name}"
        );
        assert!(spec.args.iter().any(|arg| arg.name == "project"), "{name}");
        assert!(!spec.examples.is_empty(), "{name}");
    }
    for group in ["batch", "doc", "note", "finding"] {
        assert!(
            group_summary(group).is_some_and(|text| !text.is_empty()),
            "{group}"
        );
    }
    assert_eq!(
        find("import").expect("已登记").audit,
        [
            AuditAction::Import,
            AuditAction::Parse,
            AuditAction::Extract,
            AuditAction::GraphProject,
            AuditAction::SearchIndex,
            AuditAction::PasswordAdd,
        ]
    );
    assert_eq!(
        find("note.add").expect("已登记").audit,
        [AuditAction::NoteAdd]
    );
    assert_eq!(find("import").expect("已登记").effect, Effect::Write);
    assert_eq!(find("batch.show").expect("已登记").effect, Effect::ReadOnly);

    // 整数选项恰是 Schema 里的整数字段。
    let mut integers: Vec<String> = registry()
        .iter()
        .flat_map(|spec| {
            spec.args
                .iter()
                .filter(|arg| arg.integer)
                .map(move |arg| format!("{}.{}", spec.name, arg.name))
        })
        .collect();
    integers.sort();
    assert_eq!(
        integers,
        [
            "batch.list.limit",
            "batch.show.limit",
            "batch.show.offset",
            "doc.gc.limit",
            "doc.list.limit",
            "doc.list.offset",
            "doc.locate.end",
            "doc.locate.expect_generation",
            "doc.locate.generation",
            "doc.locate.limit",
            "doc.locate.start",
            "doc.provenance.limit",
            "doc.provenance.offset",
            "doc.show.limit",
            "doc.show.offset",
            "entity.list.limit",
            "entity.show.limit",
            "entity.stats.limit",
            "extract.relaxed-list.limit",
            "finding.list.limit",
            "finding.run.budget_secs",
            "finding.show.limit",
            "graph.neighbors.depth",
            "graph.neighbors.max_nodes",
            "graph.summary.limit",
            "import.depth",
            "import.max_files",
            "import.max_items",
            "llm.config-add.relation_precision_holdout",
            "llm.config-add.relation_precision_main",
            "llm.run.note_max_chars",
            "llm.test.relation_precision_holdout",
            "llm.test.relation_precision_main",
            "log.query.limit",
            "log.query.offset",
            "mention.list.limit",
            "note.history.limit",
            "note.show.limit",
            "note.show.offset",
            "parse.run.limit",
            "parse.status.limit",
            "parse.status.offset",
            "pipeline.failures.limit",
            "pipeline.run.budget_secs",
            "qa.list.limit",
            "qa.show.limit",
            "relation.list.limit",
            "relation.show.limit",
            "search.filter.limit",
            "search.index-run.budget_secs",
            "search.project-text.limit",
            "search.query.limit",
            "search.text.limit",
        ]
    );

    // import 的 paths 是必填的位置参数，可重复；doc show 的 document 必填。
    let paths = find("import")
        .expect("已登记")
        .args
        .iter()
        .find(|arg| arg.name == "paths")
        .expect("paths");
    assert!(paths.kind == ArgKind::Positional && paths.many && paths.required);
    // --text 的帮助写明会进入 shell 历史与进程列表。
    let text_arg = find("note.add")
        .expect("已登记")
        .args
        .iter()
        .find(|arg| arg.name == "text")
        .expect("text");
    assert!(text_arg.help.contains("shell 历史") && text_arg.help.contains("进程列表"));
}

fn import_like(args: &'static [ArgSpec]) -> CommandSpec {
    let mut spec = CommandSpec::engine("import", "导入", |_: &Engine, _: ImportParams| {
        Ok(Reply::ok(HelpText {
            text: String::new(),
        }))
    });
    spec.args = args;
    spec.examples = &[Example {
        note: "导入",
        command: "clairmap import x",
    }];
    spec
}

#[test]
fn arc_007_validate_flags_integer_options_that_disagree_with_the_schema() {
    const STRING_FOR_INTEGER: &[ArgSpec] = &[ArgSpec::option("depth", "层数", "最大深度")];
    let text = validate(&[import_like(STRING_FOR_INTEGER)], &[]).join("\n");
    assert!(
        text.contains("参数 depth 在命令行是 string，Schema 中是 integer"),
        "{text}"
    );

    const INTEGER_FOR_STRING: &[ArgSpec] =
        &[ArgSpec::option("source", "来源", "来源说明").integer()];
    let text = validate(&[import_like(INTEGER_FOR_STRING)], &[]).join("\n");
    assert!(
        text.contains("参数 source 在命令行是 integer，Schema 中是 string"),
        "{text}"
    );

    const GOOD: &[ArgSpec] = &[ArgSpec::option("depth", "层数", "最大深度").integer()];
    let text = validate(&[import_like(GOOD)], &[]).join("\n");
    assert!(!text.contains("参数 depth"), "{text}");

    const INTEGER_FLAG: &[ArgSpec] = &[ArgSpec::flag("recursive", "递归").integer()];
    const INTEGER_MANY: &[ArgSpec] = &[ArgSpec::option("include", "模式", "模式").many().integer()];
    const INTEGER_CHOICES: &[ArgSpec] = &[ArgSpec::option("depth", "层数", "深度")
        .integer()
        .choices(&["1", "2"])];
    for args in [INTEGER_FLAG, INTEGER_MANY, INTEGER_CHOICES] {
        let text = validate(&[import_like(args)], &[]).join("\n");
        assert!(
            text.contains("整数只能用于取单个值、不限定可选值的选项"),
            "{text}"
        );
    }
}

#[test]
fn arc_007_the_registry_orders_the_new_groups_between_projects_and_config() {
    let names: Vec<&str> = registry().iter().map(|spec| spec.name).collect();
    let at = |name: &str| {
        names
            .iter()
            .position(|candidate| *candidate == name)
            .expect(name)
    };
    assert!(at("project.delete") < at("import"));
    assert!(at("import") < at("batch.list") && at("batch.list") < at("batch.show"));
    assert!(at("batch.show") < at("doc.list") && at("doc.provenance") < at("note.add"));
    assert!(at("note.add") < at("config.get"));
    // 命令组的先后：只断言本模块的三个组夹在 project 与 config 之间（完整的相对先后见注册表的测试
    // `arc_007_published_groups_keep_their_relative_order`；这里不抄全表，免得每加一个组都要改到同一行）。
    let group_at = |name: &str| {
        groups()
            .iter()
            .position(|group| group.name == name)
            .unwrap_or_else(|| panic!("{name} 组已声明"))
    };
    assert!(group_at("project") < group_at("batch") && group_at("batch") < group_at("doc"));
    assert!(group_at("doc") < group_at("note") && group_at("note") < group_at("config"));
}

#[test]
fn arc_007_the_overview_lists_the_common_commands_in_order() {
    let mut common: Vec<&CommandSpec> = registry()
        .iter()
        .filter(|spec| spec.overview.is_some())
        .collect();
    common.sort_by_key(|spec| spec.overview);
    let names: Vec<&str> = common.iter().map(|spec| spec.name).collect();
    assert_eq!(
        names,
        [
            "init",
            "project.create",
            "import",
            "note.add",
            "project.list",
            "doctor",
            "help",
            "pipeline.status",
            "pipeline.run",
            "finding.list",
            "finding.show",
        ]
    );
}

#[test]
fn arc_007_global_options_include_the_quiet_switch() {
    let quiet = GLOBAL_OPTIONS
        .iter()
        .find(|option| option.name == "quiet")
        .expect("--quiet 是全局选项");
    assert_eq!(quiet.kind, ArgKind::Flag);
    assert!(!quiet.help.is_empty());
}

#[test]
fn log_001_write_commands_declare_what_the_consistency_test_needs() {
    // `log_001_every_write_command_adds_audit_events`（commands/mod.rs）会自动执行 import 与 note.add 的示例参数；
    // 这里单独核对：示例参数里的路径在 scratch 下、导入成功、再导一次全部重复（示例参数可重复执行）。
    let env = Env::new();
    let engine = env.engine();
    let scratch = env.root().join("scratch");
    fs::create_dir_all(&scratch).expect("建目录");
    let params = find("import").expect("已登记").sample.expect("有示例")(&engine, &scratch);
    let first: ImportReport = ok(&engine, "import", params.clone());
    assert_eq!(first.counts.failed, 0);
    assert!(first.counts.imported >= 1);
    let second: ImportReport = ok(&engine, "import", params);
    assert_eq!(second.counts.imported, 0);
    // 三个有必填位置参数的只读命令的示例先造出一次导入再取 ID，能真的执行。
    for name in ["batch.show", "doc.show", "doc.provenance"] {
        let sample = find(name).expect("已登记").sample.expect("有示例")(&engine, &scratch);
        let reply = engine
            .run_command(name, sample)
            .unwrap_or_else(|error| panic!("{name}：{error}"));
        assert!(reply.error.is_none(), "{name}");
    }
}

use super::ingest::{config_key_of, import_request, ingest_error, write_session};
use crate::infra::db::DbError;
use crate::infra::vault::VaultError;
use crate::modules::ingest::IngestError;
use clairmap_contracts::config::ImportConfig;

// ---------------------------------------------------------------------------------------------
// CLI-02：来自配置的非法值，报错写明配置键与来源
// ---------------------------------------------------------------------------------------------

#[test]
fn ing_011_a_bad_value_from_the_config_names_the_config_key_and_suggests_get_and_unset() {
    let env = Env::new();
    let engine = env.engine();
    let root = corpus(&env);
    let set = |key: &str, value: &str| {
        let _ = ok::<Value>(&engine, "config.set", json!({ "key": key, "value": value }));
    };
    // `config set` 只按类型校验：0 与会溢出的大小都写得进去，导入时才拒绝（既定设计）。
    for (key, value, message, hint_key) in [
        (
            "import.max_files",
            "0",
            "import.max_files（配置）至少为 1",
            "import.max_files",
        ),
        (
            "import.max_file_size_mb",
            "99999999999999",
            "import.max_file_size_mb（配置）太大",
            "import.max_file_size_mb",
        ),
    ] {
        set(key, value);
        let error = fail(&engine, "import", json!({ "paths": [text(&root)] }));
        assert_eq!(error.code, ErrorCode::Usage, "{key}");
        assert!(error.message.contains(message), "{}", error.message);
        let hint = error.hint.expect("有建议");
        for expected in [
            format!("clairmap config get {hint_key}"),
            format!("clairmap config unset {hint_key}"),
            "不是命令行参数".to_string(),
        ] {
            assert!(hint.contains(&expected), "{hint}");
        }
        assert!(!hint.contains("-h 查看用法"), "不再指向无关的帮助：{hint}");
        // 按建议 unset 之后导入恢复正常。
        let _ = ok::<Value>(&engine, "config.unset", json!({ "key": key }));
        let report = import_dir(&engine, &root);
        assert_eq!(report.counts.files_seen, 3, "{key}");
    }
    // 命令行上给的非法值不是配置的问题：保持“看用法”的建议，报错也不带配置键。
    let error = fail(
        &engine,
        "import",
        json!({ "paths": [text(&root)], "max_files": 0 }),
    );
    assert_eq!(error.code, ErrorCode::Usage);
    assert!(
        error.message.contains("max_files（命令参数）") && !error.message.contains("import."),
        "{}",
        error.message
    );
    assert!(
        error
            .hint
            .as_deref()
            .is_some_and(|hint| hint.contains("-h 查看用法") && !hint.contains("config unset")),
        "{error:?}"
    );
    // 命令行给了合法值时，配置里的 0 不起作用。
    set("import.max_files", "0");
    let report: ImportReport = ok(
        &engine,
        "import",
        json!({ "paths": [text(&root)], "max_files": 100, "recursive": true }),
    );
    assert_eq!(report.counts.files_seen, 3);
}

#[test]
fn ing_011_config_key_of_only_accepts_import_keys_written_in_the_config_form() {
    assert_eq!(
        config_key_of("import.max_files（配置）至少为 1"),
        Some("import.max_files")
    );
    assert_eq!(
        config_key_of("import.max_file_size_mb（配置）太大"),
        Some("import.max_file_size_mb")
    );
    for other in [
        "max_files（命令参数）至少为 1",
        "来源说明太长（最多 200 个字符）",
        "（配置）没有键",
        "ocr.enabled（配置）无效",
        "import.max files（配置）含空格",
        "",
    ] {
        assert_eq!(config_key_of(other), None, "{other:?}");
    }
}

// ---------------------------------------------------------------------------------------------
// 错误映射：数据库忙、对象存储连续读写失败、含糊的匹配
// ---------------------------------------------------------------------------------------------

#[test]
fn nfr_005_a_busy_project_database_is_a_retryable_conflict_and_object_store_io_failures_point_at_the_data_dir()
 {
    use std::path::PathBuf;

    let busy = ingest_error(IngestError::Db(DbError::Busy {
        path: PathBuf::from("project.db"),
    }));
    assert_eq!(busy.code, ErrorCode::Conflict);
    let hint = busy.hint.expect("有建议");
    assert!(
        hint.contains("长时间占用项目库") && hint.contains("重跑同一条命令即续导"),
        "{hint}"
    );
    assert!(!hint.contains("doctor"), "占用不是损坏：{hint}");

    // 对象存储自己的读写连续失败（storage_io）：内部错误，建议检查数据目录的权限与磁盘，修好后重跑即续导。
    let io = ingest_error(IngestError::Vault(VaultError::Io {
        kind: std::io::ErrorKind::PermissionDenied,
        os_code: Some(5),
    }));
    assert_eq!(io.code, ErrorCode::Internal);
    let hint = io.hint.expect("有建议");
    assert!(
        hint.contains("权限") && hint.contains("剩余空间") && hint.contains("重跑同一条命令即续导"),
        "{hint}"
    );
    // 对象文件被别的程序占用：暂时的冲突，不是损坏，不建议运行 doctor。
    let locked = ingest_error(IngestError::Vault(VaultError::Locked));
    assert_eq!(locked.code, ErrorCode::Conflict);
    let hint = locked.hint.expect("有建议");
    assert!(hint.contains("占用") && hint.contains("稍后重跑"), "{hint}");
    assert!(!hint.contains("doctor"), "占用不是损坏：{hint}");
    // 磁盘写满与对象损坏的映射不变。
    assert_eq!(
        ingest_error(IngestError::Vault(VaultError::StorageFull)).code,
        ErrorCode::Internal
    );
    assert_eq!(
        ingest_error(IngestError::Vault(VaultError::Integrity)).code,
        ErrorCode::Integrity
    );
}

#[test]
fn ing_004_an_ambiguous_match_reports_the_real_total_and_how_to_narrow_it_down() {
    let ids: Vec<String> = (0..10)
        .map(|i| format!("01900000-0000-7000-8000-00000000000{i}"))
        .collect();
    let truncated = ingest_error(IngestError::Ambiguous {
        ids: ids.clone(),
        total: 37,
    });
    assert_eq!(truncated.code, ErrorCode::Conflict);
    assert!(
        truncated.message.contains("共 37 个匹配") && truncated.message.contains("列出前 10 个"),
        "{}",
        truncated.message
    );
    let hint = truncated.hint.expect("有建议");
    assert!(
        hint.contains("共 37 个") && hint.contains("前 10 个") && hint.contains("更长的 ID"),
        "{hint}"
    );
    // 候选已经列全：不说“只列出了前几个”。
    let complete = ingest_error(IngestError::Ambiguous {
        ids: ids[..3].to_vec(),
        total: 3,
    });
    let hint = complete.hint.expect("有建议");
    assert!(
        hint.contains("更长的 ID") && !hint.contains("只列出了"),
        "{hint}"
    );
}

// ---------------------------------------------------------------------------------------------
// PIP-04：命令层接上项目状态探针
// ---------------------------------------------------------------------------------------------

#[test]
fn prj_006_the_import_request_carries_a_state_probe_that_sees_the_registry() {
    use crate::modules::project::ProjectState;

    let env = Env::new();
    let engine = env.engine();
    let (runtime, session) =
        write_session(&engine, None, AuditAction::Import).expect("默认项目可写");
    let request = import_request(
        &runtime,
        &session,
        serde_json::from_value(json!({ "paths": ["x"] })).expect("参数"),
        ImportConfig::default(),
    );
    let probe = request
        .state_probe
        .as_ref()
        .expect("请求带状态探针：导入登记长操作之后才有这一道复核");
    assert_eq!(probe.state().expect("读得到状态"), ProjectState::Active);
    // 开始导入之后项目被并发归档：探针读到新状态，导入据此拒绝（核心侧的拒绝由 prj_006_* 的故障注入测试覆盖）。
    drop(session);
    let _ = ok::<Value>(&engine, "project.archive", json!({}));
    assert_eq!(probe.state().expect("读得到状态"), ProjectState::Archived);
}

// ---------------------------------------------------------------------------------------------
// CLI-07、CLI-08：下一步建议按计数判断
// ---------------------------------------------------------------------------------------------

fn steps_of(engine: &Engine, params: Value) -> (ImportReport, Vec<String>) {
    let reply = engine.run_command("import", params).expect("导入有结果");
    let report: ImportReport = serde_json::from_value(reply.data.clone()).expect("契约");
    let steps = find("import").expect("已登记").suggestions(&reply.data);
    (report, steps)
}

#[test]
fn ing_002_the_recursive_suggestion_follows_the_count_not_the_listed_items() {
    let env = Env::new();
    let engine = env.engine();
    let root = corpus(&env);
    // `--max-items 0`：报告里一条目录条目也没有列出，计数仍是 1，建议仍然有。
    let (report, steps) = steps_of(&engine, json!({ "paths": [text(&root)], "max_items": 0 }));
    assert!(report.items.is_empty());
    assert_eq!(report.counts.dirs_not_recursive, 1);
    assert!(
        steps.iter().any(|step| step.contains("--recursive")),
        "{steps:?}"
    );
    // 加了 --recursive：没有被跳过的子目录，没有这条建议。
    let (report, steps) = steps_of(
        &engine,
        json!({ "paths": [text(&root)], "recursive": true, "max_items": 0 }),
    );
    assert_eq!(report.counts.dirs_not_recursive, 0);
    assert!(
        !steps.iter().any(|step| step.contains("--recursive")),
        "{steps:?}"
    );
    // 同一个批次里被别的原因跳过的目录（排除模式）不是“没有进入”，不建议 --recursive。
    let (_, steps) = steps_of(
        &engine,
        json!({ "paths": [text(&root)], "recursive": true, "exclude": ["报价"] }),
    );
    assert!(
        !steps.iter().any(|step| step.contains("--recursive")),
        "{steps:?}"
    );
}

#[test]
fn ing_004_doc_list_for_the_batch_is_only_suggested_when_the_batch_has_provenance_records() {
    let env = Env::new();
    let engine = env.engine();
    let root = corpus(&env);
    let listed = |steps: &[String]| steps.iter().any(|step| step.contains("doc list --batch"));
    // 新增了内容：建议。
    let (report, steps) = steps_of(
        &engine,
        json!({ "paths": [text(&root)], "recursive": true }),
    );
    assert!(report.counts.imported > 0);
    assert!(listed(&steps), "{steps:?}");
    // 全是重复，append 策略追加了出处：建议。
    let (report, steps) = steps_of(
        &engine,
        json!({ "paths": [text(&root)], "recursive": true }),
    );
    assert_eq!((report.counts.imported, report.counts.duplicate), (0, 3));
    assert!(listed(&steps), "追加了出处的批次有记录：{steps:?}");
    // 全是重复，remind 策略没有追加出处：不建议（列出来只会是空的）；重复项的建议仍在。
    let (report, steps) = steps_of(
        &engine,
        json!({ "paths": [text(&root)], "recursive": true, "on_duplicate": "remind" }),
    );
    assert_eq!((report.counts.imported, report.counts.duplicate), (0, 3));
    assert!(!listed(&steps), "{steps:?}");
    assert!(
        steps.iter().any(|step| step.contains("--status duplicate")),
        "{steps:?}"
    );
    let batch = ok::<DocumentList>(
        &engine,
        "doc.list",
        json!({ "batch": report.batch.batch_id }),
    );
    assert_eq!(batch.page.total, 0, "建议的命令确实会得到空列表");
    // 只有跳过项（全被排除）：也没有出处记录，不建议。
    let (report, steps) = steps_of(
        &engine,
        json!({ "paths": [text(&root)], "recursive": true, "exclude": ["*.txt"] }),
    );
    assert_eq!(report.counts.skipped, 3);
    assert!(!listed(&steps), "{steps:?}");
}

// ---------------------------------------------------------------------------------------------
// ADR-0043 D136：doc list 的筛选、排序与按名查找（界面要的能力改在统一的命令定义里，CLI 同样得到）
// ---------------------------------------------------------------------------------------------

/// 名字按排序。
fn names(list: &DocumentList) -> Vec<String> {
    list.documents
        .iter()
        .map(|document| {
            document
                .first_file_name
                .clone()
                .unwrap_or_else(|| "（随手记）".to_string())
        })
        .collect()
}

// REQ: ARC-007
#[test]
fn arc_007_doc_list_filters_by_kind_type_source_and_name() {
    let env = Env::new();
    let engine = env.engine();
    let root = env.root().join("筛选");
    write(&root, "方案甲.PDF", "甲");
    write(&root, "方案乙.docx", "乙乙");
    write(&root, "日志.txt", "丙丙丙");
    write(&root, "README", "丁丁丁丁");
    let _: ImportReport = ok(
        &engine,
        "import",
        json!({ "paths": [text(&root)], "recursive": true, "source": "客户运维部", "no_parse": true }),
    );
    let _: NoteAddResult = ok(
        &engine,
        "note.add",
        json!({ "text": "现场记的一条", "no_parse": true }),
    );

    let all: DocumentList = ok(&engine, "doc.list", json!({}));
    assert_eq!(all.page.total, 5);

    let notes: DocumentList = ok(&engine, "doc.list", json!({ "kind": "note" }));
    assert_eq!(names(&notes), vec!["（随手记）"]);
    let files: DocumentList = ok(&engine, "doc.list", json!({ "kind": "file" }));
    assert_eq!(files.page.total, 4);

    // 扩展名不分大小写，可带点；“-”是没有扩展名的（含随手记）。
    let typed: DocumentList = ok(
        &engine,
        "doc.list",
        json!({ "type": ["pdf", ".DOCX"], "sort": "name" }),
    );
    assert_eq!(names(&typed), vec!["方案乙.docx", "方案甲.PDF"]);
    let bare: DocumentList = ok(
        &engine,
        "doc.list",
        json!({ "type": ["-"], "sort": "name" }),
    );
    assert_eq!(bare.page.total, 2, "README 与随手记都没有扩展名");

    // 按名查找：子串，不分大小写；随手记没有文件名，不会被列出。
    let found: DocumentList = ok(&engine, "doc.list", json!({ "name": "方案" }));
    assert_eq!(found.page.total, 2);
    let found: DocumentList = ok(&engine, "doc.list", json!({ "name": "readme" }));
    assert_eq!(names(&found), vec!["README"]);
    // 名字里的 % 与 _ 不是通配符。
    let found: DocumentList = ok(&engine, "doc.list", json!({ "name": "%" }));
    assert_eq!(found.page.total, 0);

    // 来源：子串，不分大小写；随手记没有填来源。
    let sourced: DocumentList = ok(&engine, "doc.list", json!({ "source": "运维" }));
    assert_eq!(sourced.page.total, 4);
    let sourced: DocumentList = ok(&engine, "doc.list", json!({ "source": "别的部门" }));
    assert_eq!(sourced.page.total, 0);

    // 多个条件取交集。
    let both: DocumentList = ok(
        &engine,
        "doc.list",
        json!({ "kind": "file", "type": ["txt"], "name": "日志" }),
    );
    assert_eq!(names(&both), vec!["日志.txt"]);
}

// REQ: ARC-007
#[test]
fn arc_007_doc_list_sorts_by_name_size_type_and_time_in_both_directions() {
    let env = Env::new();
    let engine = env.engine();
    let root = env.root().join("排序");
    // 依次导入，导入时间与文件名、大小、类型的先后都不同。
    for (name, body) in [
        ("b.txt", "1234"),
        ("a.pdf", "12"),
        ("c.csv", "123456"),
        ("d.txt", "1"),
    ] {
        let path = write(&root, name, body);
        let _: ImportReport = ok(
            &engine,
            "import",
            json!({ "paths": [text(&path)], "no_parse": true }),
        );
    }
    let sorted = |params: Value| -> Vec<String> {
        let list: DocumentList = ok(&engine, "doc.list", params);
        names(&list)
    };
    assert_eq!(sorted(json!({})), vec!["b.txt", "a.pdf", "c.csv", "d.txt"]);
    assert_eq!(
        sorted(json!({ "desc": true })),
        vec!["d.txt", "c.csv", "a.pdf", "b.txt"]
    );
    assert_eq!(
        sorted(json!({ "sort": "name" })),
        vec!["a.pdf", "b.txt", "c.csv", "d.txt"]
    );
    assert_eq!(
        sorted(json!({ "sort": "size", "desc": true })),
        vec!["c.csv", "b.txt", "a.pdf", "d.txt"]
    );
    assert_eq!(
        sorted(json!({ "sort": "type" })),
        vec!["c.csv", "a.pdf", "b.txt", "d.txt"]
    );
    // 排序与分页一起：翻页稳定。
    assert_eq!(
        sorted(json!({ "sort": "name", "limit": 2, "offset": 2 })),
        vec!["c.csv", "d.txt"]
    );
    let page: DocumentList = ok(
        &engine,
        "doc.list",
        json!({ "sort": "name", "type": ["txt"], "limit": 1 }),
    );
    assert_eq!(
        (page.page.total, names(&page)),
        (2, vec!["b.txt".to_string()])
    );

    // --parent 列的是容器的直接子文件，不与筛选、排序同用。
    let first = names(&ok::<DocumentList>(&engine, "doc.list", json!({})));
    assert_eq!(first.len(), 4);
    let all: DocumentList = ok(&engine, "doc.list", json!({}));
    let error = fail(
        &engine,
        "doc.list",
        json!({ "parent": all.documents[0].document_id, "sort": "name" }),
    );
    assert_eq!(error.code, ErrorCode::Usage);
    // 不认识的排序键与状态按参数 Schema 拒绝。
    assert_eq!(
        fail(&engine, "doc.list", json!({ "sort": "colour" })).code,
        ErrorCode::Usage
    );
    assert_eq!(
        fail(&engine, "doc.list", json!({ "status": ["done"] })).code,
        ErrorCode::Usage
    );
}

// REQ: SEC-012
#[test]
fn sec_012_document_and_write_reports_project_all_copies_and_keep_the_stored_values() {
    use crate::display::MASK;

    const BODY: &str = "只用于此测试的资料内容";
    const HOST: &str =
        "https://name:host-fixture@example.test/down?token=download-fixture&public=1";
    const REFERRER: &str = "https://example.test/ref?key=referrer-fixture";
    let env = Env::new();
    let engine = env.engine();
    let path = write(&env.root(), "source-fixture.txt", BODY);
    let first: ImportReport = ok(
        &engine,
        "import",
        json!({ "paths": [text(&path)], "no_parse": true }),
    );
    let document = first.items[0].document_id.as_deref().expect("文档 ID");
    let provenance = first.items[0].provenance_id.as_deref().expect("出处 ID");
    let batch = first.batch.batch_id.as_str();
    let runtime = engine.runtime().expect("状态");
    let db = project::open_project_db(&runtime.project_env(), &runtime.default_project_id)
        .expect("打开项目库");
    // 不依赖 Windows：把 Zone.Identifier 入库后的形态装到临时项目的这一行。
    db.tamper_for_tests(&format!(
        // xtask-allow(R1): 仅在临时测试库模拟 Windows Zone.Identifier 入库后的出处和有损路径。
        "UPDATE ing_provenance SET origin_url = '{HOST}', referrer_url = '{REFERRER}', \
         zone_id = 3, zone_raw = x'616263', path_raw = x'ff' WHERE provenance_id = '{provenance}'"
    ))
    .expect("补入原始字节和来源地址");
    let safe_host = format!("https://{MASK}@example.test/down?token={MASK}&public=1");
    let safe_referrer = format!("https://example.test/ref?key={MASK}");
    let audit_before = list_events(&db).expect("项目链");
    let baseline: Value = ok(&engine, "doc.provenance", json!({"document": document}));
    assert_eq!(baseline["provenance"][0]["source"], HOST);
    assert_eq!(baseline["provenance"][0]["origin_url"], HOST);
    assert_eq!(baseline["provenance"][0]["zone_raw_b64"], "YWJj");
    assert_eq!(baseline["provenance"][0]["path_raw_b64"], "/w==");
    let entry_is_masked = |entry: &Value| {
        assert_eq!(entry["source"], safe_host);
        assert_eq!(entry["origin_url"], safe_host);
        assert_eq!(entry["source_auto"], true);
        assert_eq!(entry["referrer_url"], safe_referrer);
        assert_eq!(entry["file_name"], MASK);
        assert_eq!(entry["path"], MASK);
        assert_eq!(entry["zone_id"], 3);
        assert!(entry.get("zone_raw_b64").is_none());
        assert!(entry.get("path_raw_b64").is_none());
    };
    let masked: Value = ok(
        &engine,
        "doc.provenance",
        json!({"document": document, "mask": true, "limit": 1}),
    );
    assert_eq!(masked["page"]["total"], 1);
    assert_eq!(masked["document_id"], document);
    entry_is_masked(&masked["provenance"][0]);
    let detail: Value = ok(
        &engine,
        "doc.show",
        json!({ "document": document, "mask": true }),
    );
    entry_is_masked(&detail["first_provenance"]);
    assert_eq!(detail["document"]["first_source"], safe_host);
    let docs: Value = ok(&engine, "doc.list", json!({ "batch": batch, "mask": true }));
    assert_eq!(docs["documents"][0]["first_source"], safe_host);
    assert_eq!(docs["documents"][0]["first_file_name"], MASK);
    assert_eq!(docs["documents"][0]["document_id"], document);
    assert_eq!(list_events(&db).expect("项目链"), audit_before);
    let restored: Value = ok(
        &engine,
        "doc.provenance",
        json!({"document": document, "mask": false}),
    );
    assert_eq!(restored, baseline, "临时遮挡不更改资料");

    let _: Value = ok(
        &engine,
        "project.config-set",
        json!({"key": "display.mask_secrets", "value": "true"}),
    );
    let permanent: Value = ok(
        &engine,
        "doc.provenance",
        json!({"document": document, "mask": false, "limit": 1}),
    );
    assert_eq!(permanent, masked, "显式 false 不能关闭项目层遮挡");
    let note: Value = ok(&engine, "note.add", json!({"text": BODY, "no_parse": true}));
    assert_eq!(note["duplicate"]["first_source"], safe_host);
    assert_eq!(note["duplicate"]["first_file_name"], MASK);
    assert_eq!(note["document_id"], document);

    let missing = env.root().join("missing-path-fixture.txt");
    let partial = engine.run_command(
        "import",
        json!({ "paths": [text(&path), text(&missing)], "source": "explicit-source-fixture", "no_parse": true }),
    )
    .expect("部分成功也返回报告");
    assert_eq!(
        partial.error.as_ref().expect("部分成功").code,
        ErrorCode::Partial
    );
    let batch = partial.data["batch"]["batch_id"].as_str().expect("批次 ID");
    let copies: [Value; 2] = [
        partial.data.clone(),
        ok(&engine, "batch.show", json!({"batch": batch})),
    ];
    for copy in copies {
        assert_eq!(copy["batch"]["source"], MASK);
        assert_eq!(copy["batch"]["roots"], json!([MASK, MASK]));
        assert_eq!(copy["counts"]["duplicate"], 1);
        assert_eq!(copy["counts"]["failed"], 1);
        let items = copy["items"].as_array().expect("报告条目");
        assert!(items.iter().all(|item| item["path"] == MASK));
        let duplicate = items
            .iter()
            .find(|item| item["status"] == "duplicate")
            .expect("重复项");
        assert_eq!(duplicate["duplicate_of"]["first_source"], safe_host);
        assert_eq!(duplicate["duplicate_of"]["first_file_name"], MASK);
        assert_eq!(duplicate["document_id"], document);
        let wire = copy.to_string();
        for secret in [
            "host-fixture",
            "download-fixture",
            "missing-path-fixture",
            "explicit-source-fixture",
        ] {
            assert!(!wire.contains(secret));
        }
    }
    let batches: Value = ok(&engine, "batch.list", json!({"limit": 1}));
    assert_eq!(batches["batches"][0]["batch"]["batch_id"], batch);
    assert_eq!(batches["batches"][0]["batch"]["source"], MASK);
    assert_eq!(batches["batches"][0]["batch"]["roots"], json!([MASK, MASK]));
}
