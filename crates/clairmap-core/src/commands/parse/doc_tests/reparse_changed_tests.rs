use super::*;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use crate::modules::{extract, parse::reading_revision};
use clairmap_contracts::ontology::EntityType;

const TABLE: &str = "Contact: Alice Finch\n\n| A | B |\n| --- | --- |\n| 1 | 2 |";

fn seed(env: &Env, engine: &Engine, name: &str, text: &str, markdown: bool) -> String {
    let id = import(env, engine, name, text);
    let claimed = claim(engine);
    assert_eq!(claimed.subject_id, id);
    publish_old(engine, &claimed, text, markdown);
    id
}

fn publish_old(engine: &Engine, claimed: &Claimed, text: &str, markdown: bool) {
    let mut block = accepted(0, BlockKind::Paragraph, text, 1, None, TextOrigin::Native);
    block.id = format!("blk_{}", &claimed.subject_id[4..]);
    let mut staged = ir(vec![block]);
    if markdown {
        staged.head.detected = "md".into();
    }
    reading_revision::with_old_writer(|| settle(engine, claimed, &done_outcome(), Some(staged)));
}

fn register(engine: &Engine, doc: &str) {
    let (_, session) = write_session(engine, None, AuditAction::Parse).unwrap();
    let mention = session
        .db
        .read(|view| extract::graph_mentions(view, doc, 100))
        .unwrap()
        .into_iter()
        .find(|m| m.entity_type == EntityType::Person)
        .expect("识别出人名");
    let _: Value = ok(engine, "entity.create", json!({"mention": mention.id}));
}

fn changed(engine: &Engine) -> Value {
    reading_revision::with_pending(|| ok(engine, "doc.reparse-changed", json!({})))
}

#[test]
fn acc_413_reading_list_paginates_and_leaves_tasks_and_audit_unchanged() {
    let env = Env::new();
    let engine = env.engine();
    let registered = seed(&env, &engine, "甲.md", TABLE, true);
    let ordinary = seed(&env, &engine, "乙.md", &format!("{TABLE}\n乙"), true);
    let _: Value = ok(&engine, "extract.run", json!({}));
    register(&engine, &registered);
    let before = engine.runtime().unwrap().audit_chain_counts();
    let tasks = || -> Value { ok(&engine, "parse.status", json!({})) };
    let before_tasks = tasks();
    let list = changed(&engine);
    assert_eq!(list["summary"]["documents"], 2);
    assert_eq!(
        list["summary"]["with_registered"],
        json!({"documents":1,"people":1})
    );
    assert_eq!(
        list["registered_guidance"],
        "做一份，就照提示补登一份，再做下一份。"
    );
    let page = |after| -> Value {
        reading_revision::with_pending(|| {
            ok(
                &engine,
                "doc.reparse-changed",
                json!({"limit":1,"after":after}),
            )
        })
    };
    let first = page(Value::Null);
    let second = page(first["next_cursor"].clone());
    assert_eq!(first["documents"].as_array().unwrap().len(), 1);
    assert_eq!(second["documents"].as_array().unwrap().len(), 1);
    assert_ne!(
        first["documents"][0]["document_id"],
        second["documents"][0]["document_id"]
    );
    assert!(second.get("next_cursor").is_none());
    assert_eq!(
        page(second["documents"][0]["document_id"].clone())["documents"],
        json!([])
    );
    for (doc, affected) in [(registered, true), (ordinary, false)] {
        let item = list["documents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["document_id"] == doc)
            .unwrap();
        assert_eq!(item.get("people").is_some(), affected);
        assert_eq!(
            item["next"],
            format!(
                "clairmap doc reparse {doc} --project {}",
                list["project"].as_str().unwrap()
            )
        );
    }
    assert_eq!(engine.runtime().unwrap().audit_chain_counts(), before);
    assert_eq!(tasks(), before_tasks);
    for flag in ["preview", "enqueue_only", "include_registered"] {
        let mut args = json!({});
        args[flag] = json!(true);
        assert!(engine.run_command("doc.reparse-changed", args).is_err());
    }
}

fn names(env: &Env, engine: &Engine, people: &[&str]) {
    let path = env.root().join("names.toml");
    let mut dictionary = String::from(
        "format_version = 1\nid = 'example.reparse-names'\nname = '虚构人名'\nversion = '1.0.0'\nkind = 'keywords'\nproduces = 'person'\n",
    );
    for person in people {
        dictionary.push_str(&format!("\n[[entries]]\nkey = '{person}'\n"));
    }
    std::fs::write(&path, dictionary).unwrap();
    let _: Value = ok(
        engine,
        "dict.import",
        json!({"path": path, "to_project": true}),
    );
}

fn people_mentions(engine: &Engine, doc: &str) -> Value {
    ok(
        engine,
        "mention.list",
        json!({"doc": doc, "entity_type": "person"}),
    )
}

fn rerun_old_reading(engine: &Engine, doc: &str, text: &str) {
    let _: Value = ok(
        engine,
        "doc.reparse",
        json!({"document": doc, "until": "none", "invalidate_registered": true}),
    );
    let task = claim(engine);
    assert_eq!(task.subject_id, doc);
    assert_eq!(task.generation, 1);
    publish_old(engine, &task, text, true);
    let _: Value = ok(engine, "pipeline.run", json!({}));
}

fn check_history_kept(env: &Env, engine: &Engine, doc: &str) {
    names(env, engine, &["顾岚青"]);
    let _: Value = ok(engine, "extract.run", json!({"stale": true}));
    let _: Value = ok(engine, "pipeline.run", json!({}));
    assert_eq!(people_mentions(engine, doc)["items"], json!([]));
    let _: Value = ok(
        engine,
        "doc.reparse",
        json!({"document": doc, "list_registered": true}),
    );
    let ordinary = seed(
        env,
        engine,
        "普通.md",
        "| 项 | 值 |\n| --- | --- |\n| A | B |",
        true,
    );
    let result = changed(engine);
    assert_eq!(result["summary"]["documents"], 2);
    let rows = result["documents"].as_array().unwrap();
    assert!(
        rows.iter()
            .any(|row| row["document_id"] == ordinary && row.get("people").is_none())
    );
    assert!(
        rows.iter()
            .any(|row| row["document_id"] == doc && row["people"] == 1)
    );
}

#[test]
fn ext_010_reading_list_keeps_selection_from_an_older_generation() {
    let env = Env::new();
    let engine = env.engine();
    names(&env, &engine, &["林知遥", "顾岚青"]);
    let text = "值班记录：林知遥\n\n| 项 | 值 |\n| --- | --- |\n| 检查 | 完成 |";
    let doc = seed(&env, &engine, "选定.md", text, true);
    let _: Value = ok(&engine, "pipeline.run", json!({}));
    let mentions = people_mentions(&engine, &doc);
    let mention = &mentions["items"][0]["id"];
    let _: Value = ok(
        &engine,
        "entity.select-mention",
        json!({"mention": mention}),
    );
    rerun_old_reading(&engine, &doc, text);
    let selection: Value = ok(&engine, "entity.selection", json!({"mention": mention}));
    assert_eq!(selection["state"], "selected");
    check_history_kept(&env, &engine, &doc);
}

#[test]
fn ext_010_reading_list_keeps_the_source_of_a_removed_alias() {
    let env = Env::new();
    let engine = env.engine();
    names(&env, &engine, &["林知遥", "沈雨浦", "顾岚青"]);
    let home = seed(&env, &engine, "登记.txt", "值班记录：林知遥", false);
    let text = "值班记录：沈雨浦\n\n| 项 | 值 |\n| --- | --- |\n| 检查 | 完成 |";
    let doc = seed(&env, &engine, "别名.md", text, true);
    let _: Value = ok(&engine, "pipeline.run", json!({}));
    let home_mentions = people_mentions(&engine, &home);
    let source_mentions = people_mentions(&engine, &doc);
    let created: Value = ok(
        &engine,
        "entity.create",
        json!({"mention": home_mentions["items"][0]["id"]}),
    );
    let id = &created["canonical_entity_ids"][0];
    let alias: Value = ok(
        &engine,
        "entity.alias-add",
        json!({"id": id, "mention": source_mentions["items"][0]["id"]}),
    );
    let _: Value = ok(
        &engine,
        "entity.alias-remove",
        json!({"id": id, "alias": alias["alias_id"]}),
    );
    rerun_old_reading(&engine, &doc, text);
    check_history_kept(&env, &engine, &doc);
}

#[test]
fn acc_413_reextract_first_keeps_the_reparse_hint() {
    let env = Env::new();
    let engine = env.engine();
    let doc = seed(&env, &engine, "普通.md", TABLE, true);
    let _: Value = ok(&engine, "extract.run", json!({}));
    disable_rule(&engine);
    let run: Value = ok(&engine, "extract.run", json!({"stale":true}));
    assert_eq!(run["done"], 1);
    let status = changed(&engine);
    assert_eq!(status["summary"]["documents"], 1);
    assert_eq!(status["documents"][0]["document_id"], doc);
}

#[test]
fn acc_413_unrelated_pdf_and_rdp_values_are_not_old_readings() {
    let env = Env::new();
    let engine = env.engine();
    for (name, parser, detected, kind, value) in [
        (
            "假键.pdf",
            "clairmap.pdf",
            "pdf",
            BlockKind::KeyValue {
                key: "pdf.encryption.user_password".into(),
            },
            "required",
        ),
        (
            "普通.rdp",
            "clairmap.connection",
            "connection",
            BlockKind::Metadata {
                name: "RDP.Password 51".into(),
            },
            "普通说明",
        ),
        (
            "开关启用前用新版导入.rdp",
            "clairmap.connection",
            "connection",
            BlockKind::Metadata {
                name: "rdp.Password 51.encryption_state".into(),
            },
            "含加密存储的凭据（未解密）",
        ),
    ] {
        let id = import(&env, &engine, name, &format!("测试资料：{name}"));
        let task = claim(&engine);
        assert_eq!(task.subject_id, id);
        let mut block = accepted(0, kind, value, 1, None, TextOrigin::Native);
        block.id = format!("blk_{}", &id[4..]);
        let mut staged = ir(vec![block]);
        staged.head.detected = detected.into();
        staged.head.parser.id = parser.into();
        reading_revision::with_old_writer(|| settle(&engine, &task, &done_outcome(), Some(staged)));
    }
    let preview = changed(&engine);
    assert_eq!(preview["summary"]["by_reason"], json!({}));
    assert_eq!(preview["documents"], json!([]));
}

#[test]
fn acc_413_completed_status_ignores_markdown_with_unrelated_punctuation() {
    let env = Env::new();
    let engine = env.engine();
    seed(&env, &engine, "普通.md", "格式举例：A | B - C", true);
    let _: Value = ok(&engine, "pipeline.run", json!({}));
    let engine = env.engine().with_via(clairmap_contracts::audit::Via::Gui);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let status: Value =
            reading_revision::with_pending(|| ok(&engine, "pipeline.status", json!({})));
        let Some(hint) = status.get("reparse_changed") else {
            break;
        };
        assert_eq!(hint["checking"], true);
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[test]
fn acc_413_background_status_checks_before_showing_exact_counts() {
    let env = Env::new();
    let engine = env.engine();
    let protected = seed(&env, &engine, "登记.md", TABLE, true);
    seed(&env, &engine, "普通.md", &format!("{TABLE}\n另一份"), true);
    let _: Value = ok(&engine, "pipeline.run", json!({}));
    register(&engine, &protected);
    let engine = env.engine().with_via(clairmap_contracts::audit::Via::Gui);
    let read = || -> Value {
        reading_revision::with_pending(|| ok(&engine, "pipeline.status", json!({})))
    };
    let first = read();
    assert_eq!(first["reparse_changed"]["checking"], true);
    assert!(first["reparse_changed"].get("counts").is_none());
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let hint = &read()["reparse_changed"];
        if hint["checking"] == false {
            assert_eq!(hint["counts"]["documents"], 2);
            assert_eq!(
                hint["counts"]["with_registered"],
                json!({"documents":1,"people":1})
            );
            break;
        }
        assert!(Instant::now() < deadline, "读法状态超过检查期限");
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn disable_rule(engine: &Engine) {
    let _: Value = ok(
        engine,
        "rule.disable",
        json!({"target": "clairmap.system/sys.person-before-email"}),
    );
}

fn baseline() -> Option<PathBuf> {
    std::env::var_os("CLAIRMAP_TEST_BASELINE_EXE").map(PathBuf::from)
}

fn old_command(env: &Env, old: &Path, args: &[&str]) -> Value {
    let output = Command::new(old)
        .args(args)
        .arg("--json")
        .env("CLAIRMAP_DATA_DIR", env.data_dir())
        .env("CLAIRMAP_KEY_DIR", env.key_dir())
        .output()
        .expect("运行基线程序");
    assert!(
        output.status.success() || output.status.code() == Some(10),
        "基线命令未成功：{}",
        args[0]
    );
    let data: Value = serde_json::from_slice(&output.stdout).expect("基线 JSON");
    data["data"].clone()
}

fn old_documents(env: &Env, old: &Path, files: &[(&str, &[u8])]) -> Value {
    old_command(env, old, &["init"]);
    let src = env.root().join("资料");
    std::fs::create_dir(&src).unwrap();
    for (name, bytes) in files {
        std::fs::write(src.join(name), bytes).unwrap();
    }
    old_command(env, old, &["import", src.to_str().unwrap(), "--recursive"]);
    old_command(env, old, &["doc", "list"])
}

fn doc_id(list: &Value, filename: &str) -> String {
    list["documents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|doc| doc["first_file_name"] == filename)
        .unwrap_or_else(|| panic!("基线导入缺少测试样本 {filename}"))["document_id"]
        .as_str()
        .unwrap()
        .into()
}

#[test]
fn acc_413_real_old_worker_lists_markdown_word_and_mixed_case_rdp() {
    let Some(old) = baseline() else {
        eprintln!("跳过基线升级用例：未提供基线程序");
        return;
    };
    let env = Env::new();
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/corpus/insurance/档案/2018年核心业务系统上线移交清单.doc");
    let word = std::fs::read(corpus).unwrap();
    let rdp: Vec<u8> = "\u{feff}full address:s:10.95.0.2\r\nPassword 51:B:01000000\r\n"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let list = old_documents(
        &env,
        &old,
        &[
            ("表格.md", TABLE.as_bytes()),
            ("纯文本.md", b"Just a paragraph"),
            ("旧版.doc", &word),
            ("远程.rdp", &rdp),
        ],
    );
    let engine = env.engine();
    let _: Value = ok(&engine, "init", json!({}));
    let reparse = changed(&engine);
    for (file, reason) in [
        ("表格.md", "markdown_tables"),
        ("旧版.doc", "legacy_word_tables"),
        ("远程.rdp", "rdp_credential_state"),
    ] {
        let id = doc_id(&list, file);
        assert!(
            reparse["documents"]
                .as_array()
                .unwrap()
                .iter()
                .any(|item| item["document_id"] == id && item["reasons"] == json!([reason])),
            "{file}: {reparse}"
        );
    }
    assert_eq!(reparse["summary"]["documents"], 3);
}

fn publish_blocked(engine: &Engine, task: &Claimed, detected: &str) {
    let (_, session) = write_session(engine, None, AuditAction::Parse).unwrap();
    session
        .db
        .write(OpSpec::new(AuditAction::Parse, session.via), |tx| {
            let attempt = AttemptOutcome::bare(AttemptResult::Blocked, None);
            jobs::finish_with_budget(tx, task, &attempt, TreeBudget::ABSOLUTE)?;
            let mut staged = ir(Vec::new());
            staged.head.detected = detected.into();
            parse::commit_blocked(tx, task, &attempt, &mut staged)
        })
        .unwrap();
}

#[test]
fn ext_010_reading_list_keeps_a_dormant_registration_after_password_retries() {
    let env = Env::new();
    let engine = env.engine();
    names(&env, &engine, &["沈雨浦", "顾岚青"]);
    let text = "虚构值班记录：沈雨浦";
    let doc = import(&env, &engine, "口令.pdf", text);
    let publish_pdf = |task: &Claimed| {
        let mut body = accepted(0, BlockKind::Paragraph, text, 1, None, TextOrigin::Native);
        body.id = format!("blk_{}", &doc[4..]);
        let marker = accepted(
            1,
            BlockKind::Metadata {
                name: "pdf.encryption.user_password".into(),
            },
            "required",
            1,
            None,
            TextOrigin::Native,
        );
        let mut staged = ir(vec![body, marker]);
        staged.head.detected = "pdf".into();
        staged.head.parser.id = "clairmap.pdf".into();
        reading_revision::with_old_writer(|| settle(&engine, task, &done_outcome(), Some(staged)));
    };
    publish_pdf(&claim(&engine));
    let _: Value = ok(&engine, "pipeline.run", json!({}));
    register(&engine, &doc);
    names(&env, &engine, &["顾岚青"]);
    let _: Value = ok(&engine, "extract.run", json!({"stale": true}));
    let _: Value = ok(&engine, "pipeline.run", json!({}));
    assert_eq!(people_mentions(&engine, &doc)["items"], json!([]));
    let _: Value = ok(
        &engine,
        "doc.reparse",
        json!({"document": doc, "until":"none", "invalidate_registered": true}),
    );
    publish_blocked(&engine, &claim(&engine), "pdf");
    let add = |value: &str| {
        let result = engine
            .run_command_with_password(
                "password.add",
                json!({"until":"none"}),
                zeroize::Zeroizing::new(value.into()),
            )
            .unwrap();
        assert_eq!(result.data["requeued"], 1);
    };
    add("fictional-wrong");
    publish_blocked(&engine, &claim(&engine), "pdf");
    let waiting = changed(&engine);
    assert_eq!(waiting["documents"][0]["state"], "password_required");
    add("fictional-right");
    publish_pdf(&claim(&engine));
    let _: Value = ok(&engine, "pipeline.run", json!({}));
    let result = changed(&engine);
    assert_eq!(result["documents"][0]["document_id"], doc);
    assert_eq!(result["documents"][0]["people"], 1);
    let status: Value = ok(&engine, "doc.show", json!({"document": doc}));
    assert_eq!(status["parse"]["generation"], 3);
    assert_eq!(status["parse"]["task_state"], "done");
}

#[test]
fn llm_004_header_commit_without_mentions_protects_old_reading() {
    let env = Env::new();
    let engine = env.engine();
    let doc = seed(&env, &engine, "表头.md", TABLE, true);
    let (_, session) = write_session(&engine, None, AuditAction::Parse).unwrap();
    session
        .db
        .write(OpSpec::new(AuditAction::LlmCall, session.via), |tx| {
            assert!(extract::replace_source_mentions(
                tx,
                extract::SourceReplacement {
                    document_id: &doc,
                    parse_generation: 0,
                    partition: extract::ModelPartition::Header,
                    mentions: &[],
                    collect_terms: false,
                    column_hints: &[],
                },
                None
            )?);
            Ok::<(), crate::infra::db::SqlError>(())
        })
        .unwrap();
    let preview = changed(&engine);
    assert_eq!(preview["documents"][0]["state"], "model_header");
    assert_eq!(preview["summary"]["documents"], 1);
}

#[test]
fn llm_004_reading_list_reports_a_model_only_mention_when_no_model_is_available() {
    let env = Env::new();
    let engine = env.engine();
    let person = "柳韵禾";
    let doc = seed(
        &env,
        &engine,
        "只有模型认出.md",
        &format!("{person}\n\n{TABLE}"),
        true,
    );
    let (_, session) = write_session(&engine, None, AuditAction::LlmCall).unwrap();
    session
        .db
        .write(OpSpec::new(AuditAction::LlmCall, session.via), |tx| {
            let mentions = [extract::SourceMention {
                block_seq: 0,
                block_id: format!("blk_{}", &doc[4..]),
                span: Span {
                    start: 0,
                    end: person.len() as u32,
                },
                kind: EntityType::Person,
                column: None,
                template: "block_extract.entities".into(),
                template_version: 1,
                model: "fixture".into(),
                tier: "1A".into(),
            }];
            assert!(extract::replace_source_mentions(
                tx,
                extract::SourceReplacement {
                    document_id: &doc,
                    parse_generation: 0,
                    partition: extract::ModelPartition::Text,
                    mentions: &mentions,
                    collect_terms: false,
                    column_hints: &[],
                },
                None
            )?);
            Ok::<(), crate::infra::db::SqlError>(())
        })
        .unwrap();
    let result = changed(&engine);
    assert_eq!(result["documents"][0]["state"], "model_unavailable");
    assert_eq!(result["summary"]["documents"], 1);
    let mentions = people_mentions(&engine, &doc);
    assert!(
        mentions["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["raw"] == person)
    );
    assert_eq!(
        session
            .db
            .read(|v| parse::settled_generation(v, &doc))
            .unwrap(),
        Some(0)
    );
}

#[test]
fn prs_010_ocr_blocks_without_a_model_stay_on_the_old_generation() {
    let env = Env::new();
    let engine = env.engine();
    let doc = import(&env, &engine, "之前做过识别.md", TABLE);
    let task = claim(&engine);
    let mut staged = ir(vec![accepted(
        0,
        BlockKind::Paragraph,
        TABLE,
        1,
        None,
        TextOrigin::Ocr,
    )]);
    staged.head.detected = "md".into();
    reading_revision::with_old_writer(|| settle(&engine, &task, &done_outcome(), Some(staged)));
    super::super::set_test_ocr(false);
    let report = changed(&engine);
    assert_eq!(report["summary"]["documents"], 1);
    assert_eq!(report["documents"][0]["document_id"], doc);
    assert_eq!(report["documents"][0]["state"], "ocr_model_missing");
}

#[test]
fn acc_413_first_waiting_pdf_is_not_a_reading_change() {
    let env = Env::new();
    let engine = env.engine();
    import(&env, &engine, "首次等口令.pdf", "测试资料");
    let task = claim(&engine);
    let (_, session) = write_session(&engine, None, AuditAction::Parse).unwrap();
    session
        .db
        .write(OpSpec::new(AuditAction::Parse, session.via), |tx| {
            let attempt = AttemptOutcome::bare(AttemptResult::Blocked, None);
            jobs::finish_with_budget(tx, &task, &attempt, TreeBudget::ABSOLUTE)?;
            let mut staged = ir(vec![accepted(
                0,
                BlockKind::Metadata {
                    name: "pdf.encryption.user_password".into(),
                },
                "required",
                1,
                None,
                TextOrigin::Native,
            )]);
            staged.head.detected = "pdf".into();
            staged.head.parser.id = "clairmap.pdf".into();
            parse::commit_blocked(tx, &task, &attempt, &mut staged)
        })
        .unwrap();
    assert_eq!(changed(&engine)["summary"]["documents"], 0);
    let status: Value =
        reading_revision::with_pending(|| ok(&engine, "pipeline.status", json!({})));
    assert!(status.get("reparse_changed").is_none());
}

#[test]
fn ext_010_final_reading_query_failure_preserves_published_loss() {
    let env = Env::new();
    let engine = env.engine();
    names(&env, &engine, &["沈雨浦"]);
    let doc = seed(&env, &engine, "待换代.md", "值班人：沈雨浦", true);
    let other = seed(&env, &engine, "仍待重读.md", TABLE, true);
    let _: Value = ok(&engine, "pipeline.run", json!({}));
    register(&engine, &doc);

    let held = engine
        .run_command("doc.reparse", json!({"document":doc,"until":"none"}))
        .unwrap();
    let code = held.data["registered_loss"]["held"]["items"][0]["confirmation"]
        .as_str()
        .unwrap();
    let _: Value = ok(
        &engine,
        "doc.reparse",
        json!({"document":doc,"until":"none","registered_confirmation":code}),
    );
    let task = claim(&engine);
    assert_eq!(
        (task.subject_id.as_str(), task.generation),
        (doc.as_str(), 1)
    );
    publish_old(&engine, &task, "新的读法没有识别人名", true);
    assert_eq!(changed(&engine)["documents"][0]["document_id"], other);

    let run = reading_revision::with_pending(|| {
        crate::commands::pipeline::with_final_reading_failure(|| {
            engine
                .run_command("pipeline.run", json!({}))
                .expect("已发布的流水线结果须返回")
        })
    });
    assert!(run.error.is_none(), "{:?}", run.error);
    let graph = run.data["segments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["segment"] == "graph")
        .unwrap();
    assert_eq!(graph["processed"], 1);
    assert_eq!(graph["failed"], 0);
    assert_eq!(run.data["registered_loss"]["total"], 1);
    assert_eq!(
        run.data["registered_loss"]["entities"][0]["documents"],
        json!([doc])
    );
    assert_eq!(run.data["reparse_changed"]["unavailable"], true);
}

#[test]
fn acc_413_idle_cli_finishes_reading_count_even_with_no_inline_budget() {
    let env = Env::new();
    let engine = env.engine();
    seed(&env, &engine, "有表格.md", TABLE, true);
    let _: Value = ok(&engine, "pipeline.run", json!({}));
    reading_revision::with_pending(|| {
        crate::commands::reparse_changed::status::with_zero_budget(|| {
            for command in ["pipeline.status", "pipeline.run"] {
                let result: Value = ok(&engine, command, json!({}));
                assert_eq!(result["reparse_changed"]["checking"], false, "{command}");
                assert_eq!(
                    result["reparse_changed"]["counts"]["documents"], 1,
                    "{command}"
                );
            }
        });
    });
}
