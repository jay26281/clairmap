use super::*;
use crate::infra::jobs::TaskState;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use crate::modules::{extract, parse::reading_revision};
use clairmap_contracts::ontology::EntityType;

const TABLE: &str = "Contact: Alice Finch\n\n| A | B |\n| --- | --- |\n| 1 | 2 |";
const CHILD: &str =
    "commands::parse::doc_tests::reparse_changed_tests::log_003_changed_reparse_child";
const ROOT: &str = "CLAIRMAP_REPARSE_TEST_ROOT";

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

fn changed(engine: &Engine, args: Value) -> Value {
    reading_revision::with_pending(|| ok(engine, "doc.reparse-changed", args))
}

#[test]
fn acc_413_registered_documents_are_only_listed() {
    let env = Env::new();
    let engine = env.engine();
    let registered = seed(&env, &engine, "甲.md", TABLE, true);
    let ordinary = seed(&env, &engine, "乙.md", &format!("{TABLE}\n乙"), true);
    let _: Value = ok(&engine, "extract.run", json!({}));
    register(&engine, &registered);
    let preview = changed(&engine, json!({"preview": true}));
    assert_eq!(preview["summary"]["with_registered"]["people"], 1);
    assert_eq!(preview["registered"][0]["document_id"], registered);
    assert_eq!(preview["registered"][0]["people"], 1);
    assert_eq!(
        preview["registered_guidance"],
        "做一份，就照提示补登一份，再做下一份。"
    );
    assert_eq!(preview["documents"][0]["document_id"], ordinary);
    for (forbidden, value) in [
        ("include_registered", json!(true)),
        ("registered_confirmation", json!("0123456789abcdef")),
        ("dismiss_registration", json!("任务:登记")),
    ] {
        let mut args = json!({});
        args[forbidden] = value;
        assert!(engine.run_command("doc.reparse-changed", args).is_err());
    }
    let queued = changed(&engine, json!({"enqueue_only": true}));
    assert_eq!(queued["summary"]["queued"], 1);
    assert_eq!(queued["summary"]["eligible"], 0);
    assert_eq!(queued["registered"][0]["document_id"], registered);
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
    let result = changed(engine, json!({"enqueue_only": true}));
    assert_eq!(result["summary"]["queued"], 1);
    assert_eq!(result["documents"][0]["document_id"], ordinary);
    assert_eq!(result["registered"][0]["document_id"], doc);
    assert_eq!(result["registered"][0]["people"], 1);
    let task = claim(engine);
    assert_eq!(task.subject_id, ordinary);
}

#[test]
fn ext_010_batch_protects_selection_from_an_older_generation() {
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
fn ext_010_batch_protects_the_source_of_a_removed_alias() {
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
fn ext_010_registered_documents_can_still_be_reextracted() {
    let env = Env::new();
    let engine = env.engine();
    let id = seed(&env, &engine, "登记.md", TABLE, true);
    let _: Value = ok(&engine, "extract.run", json!({}));
    register(&engine, &id);
    disable_rule(&engine);
    let queued = changed(&engine, json!({"enqueue_only": true}));
    assert_eq!(queued["registered"][0]["document_id"], id);
    assert_eq!(queued["summary"]["queued"], 0);
    assert_eq!(queued["registered_reextract_pending"], 1);
    let extract: Value =
        reading_revision::with_pending(|| ok(&engine, "extract.run", json!({"stale":true})));
    assert_eq!(extract["done"], 1, "{extract}");
    let status: Value = ok(&engine, "extract.status", json!({}));
    assert_eq!(status["documents_stale"], 0, "{status}");
    assert_eq!(
        changed(&engine, json!({"preview":true}))["registered"][0]["document_id"],
        id
    );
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
    let status = changed(&engine, json!({"preview":true}));
    assert_eq!(status["summary"]["eligible"], 1);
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
    let preview = changed(&engine, json!({"preview":true}));
    assert_eq!(preview["summary"]["by_reason"], json!({}));
    assert_eq!(preview["documents"], json!([]));
    let (_, session) = write_session(&engine, None, AuditAction::Parse).unwrap();
    assert!(
        !session
            .db
            .read(|view| reading_revision::with_pending(|| {
                reading_revision::has_work_to_check(view)
            }))
            .unwrap()
    );
}

#[test]
fn acc_413_completed_status_ignores_markdown_with_unrelated_punctuation() {
    let env = Env::new();
    let engine = env.engine();
    seed(&env, &engine, "普通.md", "格式举例：A | B - C", true);
    let _: Value = ok(&engine, "pipeline.run", json!({}));
    let engine = env.engine().with_via(clairmap_contracts::audit::Via::Gui);
    let status: Value =
        reading_revision::with_pending(|| ok(&engine, "pipeline.status", json!({})));
    assert!(status.get("reparse_changed").is_none());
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
            assert_eq!(hint["counts"]["eligible"], 1);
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
    let reparse = changed(&engine, json!({"preview":true}));
    for (file, reason) in [
        ("表格.md", "markdown_tables"),
        ("旧版.doc", "legacy_word_tables"),
        ("远程.rdp", "rdp_password_state"),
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
    assert_eq!(reparse["summary"]["eligible"], 3);
}

#[test]
fn log_003_changed_reparse_child() {
    let Some(root) = std::env::var_os(ROOT).map(PathBuf::from) else {
        return;
    };
    let engine = Engine::with_overrides(crate::paths::PathOverrides {
        data_dir: Some(root.join("data")),
        key_dir: Some(root.join("keys")),
    });
    let _: Value = ok(&engine, "init", json!({}));
    let result = match std::env::var("CLAIRMAP_REPARSE_TEST_PHASE").as_deref() {
        Ok("old_extract_claimed") => ok(&engine, "extract.run", json!({})),
        Ok("pipeline_only") => {
            reading_revision::with_pending(|| ok(&engine, "pipeline.run", json!({})))
        }
        _ => changed(&engine, json!({})),
    };
    if let Some(path) = std::env::var_os("CLAIRMAP_REPARSE_TEST_REPLY") {
        std::fs::write(path, serde_json::to_vec(&result).unwrap()).unwrap();
    }
}

fn spawn_copy(exe: &Path, root: &Path, phase: Option<&str>) -> Child {
    let mut command = Command::new(exe);
    command
        .args(["--exact", CHILD, "--nocapture"])
        .env(ROOT, root)
        .stdin(Stdio::null());
    if let Some(phase) = phase {
        command.env("CLAIRMAP_REPARSE_TEST_PHASE", phase).env(
            "CLAIRMAP_REPARSE_TEST_READY",
            root.join(format!("ready-{phase}")),
        );
    }
    command.spawn().expect("启动消费者")
}

fn wait_at(child: &mut Child, root: &Path, phase: &str) {
    let ready = root.join(format!("ready-{phase}"));
    let until = Instant::now() + Duration::from_secs(120);
    while std::fs::read_to_string(&ready).as_deref().ok() != Some(phase) && Instant::now() < until {
        assert!(
            child.try_wait().unwrap().is_none(),
            "消费者提前结束：{phase}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(std::fs::read_to_string(&ready).expect("到达强杀点"), phase);
}

fn copy_reply(exe: &Path, root: &Path, phase: &str) -> Value {
    let reply = root.join("test-reparse-reply.json");
    let status = Command::new(exe)
        .args(["--exact", CHILD])
        .env(ROOT, root)
        .env("CLAIRMAP_REPARSE_TEST_PHASE", phase)
        .env("CLAIRMAP_REPARSE_TEST_REPLY", &reply)
        .status()
        .unwrap();
    assert!(status.success());
    serde_json::from_slice(&std::fs::read(reply).unwrap()).unwrap()
}

fn test_install(env: &Env) -> Option<PathBuf> {
    let worker = std::env::var_os("CLAIRMAP_TEST_PROD_WORKER_EXE")
        .map(PathBuf::from)
        .filter(|p| p.is_file());
    let Some(worker) = worker else {
        eprintln!("跳过：没有设置 CLAIRMAP_TEST_PROD_WORKER_EXE");
        return None;
    };
    let bin = env.root().join("程序");
    let runtime = bin.join("runtime");
    std::fs::create_dir_all(&runtime).unwrap();
    std::fs::copy(worker, crate::infra::sandbox::worker_exe(&runtime)).unwrap();
    let current = std::env::current_exe().unwrap();
    let exe = bin.join(current.file_name().unwrap());
    std::fs::hard_link(&current, &exe)
        .or_else(|_| std::fs::copy(&current, &exe).map(|_| ()))
        .unwrap();
    Some(exe)
}

fn kill_and_resume(phase: &str) {
    let env = Env::new();
    let Some(exe) = test_install(&env) else {
        return;
    };
    let engine = env.engine();
    let old = "测试资料 10.96.0.1";
    let (changed_doc, stale_doc) = if let Some(baseline) = baseline() {
        let docs = old_documents(
            &env,
            &baseline,
            &[
                ("真正重读.md", TABLE.as_bytes()),
                ("只重抽.txt", old.as_bytes()),
            ],
        );
        let _: Value = ok(&engine, "init", json!({}));
        (doc_id(&docs, "真正重读.md"), doc_id(&docs, "只重抽.txt"))
    } else {
        let changed_doc = seed(&env, &engine, "真正重读.md", TABLE, true);
        let stale_doc = seed(&env, &engine, "只重抽.txt", old, false);
        let _: Value = ok(&engine, "extract.run", json!({}));
        (changed_doc, stale_doc)
    };
    disable_rule(&engine);
    let overlap = phase == "old_extract_claimed";
    if overlap {
        let (_, session) = write_session(&engine, None, AuditAction::Extract).unwrap();
        session
            .db
            .write(OpSpec::new(AuditAction::Extract, session.via), |tx| {
                jobs::enqueue_next(tx, jobs::JobKind::Extract, &changed_doc).map(|_| ())
            })
            .unwrap();
    }

    let mut child = spawn_copy(&exe, &env.root(), Some(phase));
    wait_at(&mut child, &env.root(), phase);
    if overlap {
        let mut parsing = spawn_copy(&exe, &env.root(), Some("published"));
        wait_at(&mut parsing, &env.root(), "published");
        parsing.kill().unwrap();
        parsing.wait().unwrap();
    }
    child.kill().expect("强杀消费者");
    assert!(!child.wait().unwrap().success());
    println!("强杀点 {phase}：已确认进程终止");
    if phase == "before_release" {
        copy_reply(&exe, &env.root(), "pipeline_only");
    } else {
        assert!(
            spawn_copy(&exe, &env.root(), None)
                .wait()
                .unwrap()
                .success()
        );
    }

    let (_, session) = write_session(&engine, None, AuditAction::Parse).unwrap();
    session
        .db
        .read(|view| {
            let new = crate::infra::db::meta_scan(
                view,
                &format!("test_reparse_publications:{changed_doc}:1:"),
                |value| Ok(Some(value.to_owned())),
            )?;
            let stale = crate::infra::db::meta_scan(
                view,
                &format!("test_reparse_publications:{stale_doc}:0:"),
                |value| Ok(Some(value.to_owned())),
            )?;
            assert_eq!(
                new.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>(),
                ["1"],
                "{phase} 新代"
            );
            assert_eq!(
                stale.iter().map(|(_, n)| n.as_str()).collect::<Vec<_>>(),
                ["1"],
                "{phase} 旧代"
            );
            assert_eq!(
                parse::current_ir(view, &changed_doc)?.unwrap().generation,
                1
            );
            if overlap {
                let latest =
                    jobs::latest_task_of(view, jobs::JobKind::Extract, &changed_doc)?.unwrap();
                assert_eq!(latest.state, TaskState::Done);
                assert_eq!(latest.generation, 1);
            }
            assert!(!reading_revision::with_pending(|| {
                reading_revision::has_work_to_check(view)
            })?);
            Ok(())
        })
        .unwrap();
    assert_eq!(
        changed(&engine, json!({"preview":true}))["summary"]["eligible"],
        0
    );
    println!("强杀点 {phase}：新代和只重抽资料的规则结果各提交一次");
}

#[test]
fn ext_010_member_import_cannot_revive_a_cancelled_batch_parse() {
    let env = Env::new();
    let Some(exe) = test_install(&env) else {
        return;
    };
    let engine = env.engine();
    let id = import(&env, &engine, "受保护.md", TABLE);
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
    let _: Value = ok(&engine, "pipeline.run", json!({}));
    super::super::set_test_ocr(true);
    assert_eq!(
        changed(&engine, json!({"enqueue_only":true}))["summary"]["queued"],
        1
    );
    copy_reply(&exe, &env.root(), "pipeline_only");
    let (_, session) = write_session(&engine, None, AuditAction::Parse).unwrap();
    let cancelled = session
        .db
        .read(|view| jobs::latest_task(view, &id))
        .unwrap()
        .unwrap();
    assert_eq!(cancelled.state, TaskState::Retired);
    drop(session);
    let mention = people_mentions(&engine, &id)["items"][0]["id"].clone();
    let created: Value = ok(&engine, "entity.create", json!({"mention": mention}));
    let entity = &created["canonical_entity_ids"][0];
    let archive = env.root().join("same.zip");
    std::fs::write(
        &archive,
        include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../clairmap-cli/tests/data/reparse-same-member.zip"
        )),
    )
    .unwrap();
    let imported: Value = ok(
        &engine,
        "import",
        json!({"paths":[archive],"no_parse":true}),
    );
    copy_reply(&exe, &env.root(), "pipeline_only");
    let members: Value = ok(
        &engine,
        "doc.list",
        json!({"parent": imported["items"][0]["document_id"]}),
    );
    assert_eq!(members["page"]["total"], 1);
    assert_eq!(members["documents"][0]["document_id"], id);
    let (_, session) = write_session(&engine, None, AuditAction::Parse).unwrap();
    session
        .db
        .read(|view| {
            assert_eq!(
                jobs::latest_task(view, &id)?.unwrap().task_id,
                cancelled.task_id
            );
            assert_eq!(parse::settled_generation(view, &id)?, Some(0));
            Ok(())
        })
        .unwrap();
    assert_eq!(
        changed(&engine, json!({"preview":true}))["registered"][0]["document_id"],
        id
    );
    let state: Value = ok(&engine, "entity.show", json!({"id": entity}));
    assert_eq!(state["entity"]["retired"], false);
}

#[test]
fn ext_010_batch_keeps_a_registered_csv_for_explicit_reextract() {
    keeps_registered_for_explicit_reextract("同事.csv", "姓名,轮次\n林知遥,日班\n", false);
}

#[test]
fn ext_010_batch_keeps_a_registered_old_markdown_for_explicit_reextract() {
    keeps_registered_for_explicit_reextract(
        "同事.md",
        "值班记录：林知遥\n\n| 项 | 值 |\n| --- | --- |\n| 检查 | 完成 |",
        true,
    );
}

fn keeps_registered_for_explicit_reextract(name: &str, body: &str, markdown: bool) {
    let env = Env::new();
    let Some(exe) = test_install(&env) else {
        return;
    };
    let engine = env.engine();
    names(&env, &engine, &["林知遥", "顾岚青"]);
    let id = if markdown {
        seed(&env, &engine, name, body, true)
    } else {
        import(&env, &engine, name, body)
    };
    copy_reply(&exe, &env.root(), "pipeline_only");
    let mention = people_mentions(&engine, &id)["items"][0]["id"].clone();
    let created: Value = ok(&engine, "entity.create", json!({"mention": mention}));
    let entity = &created["canonical_entity_ids"][0];
    names(&env, &engine, &["顾岚青"]);
    seed(&env, &engine, "普通.md", TABLE, true);
    let run = copy_reply(&exe, &env.root(), "batch");
    assert_eq!(run["reparsed"], 1);
    assert_eq!(run["registered_reextract_pending"], 1);
    if markdown {
        assert_eq!(
            run["summary"]["with_registered"],
            json!({"documents":1,"people":1})
        );
        assert_eq!(run["registered"][0]["document_id"], id);
    } else {
        assert_eq!(run["registered"], json!([]));
    }
    assert!(run.get("registered_loss").is_none());
    let state: Value = ok(&engine, "entity.show", json!({"id": entity}));
    assert_eq!(state["entity"]["retired"], false);
    assert_eq!(people_mentions(&engine, &id)["items"][0]["id"], mention);
    let explicit: Value = ok(&engine, "extract.run", json!({"stale": true}));
    assert_eq!(explicit["done"], 1);
    assert_eq!(
        explicit["registered_loss"]["entities"][0]["entity_id"],
        *entity
    );
    assert_eq!(people_mentions(&engine, &id)["items"], json!([]));
}

#[test]
fn ext_010_batch_passes_through_loss_from_an_already_confirmed_single_reparse() {
    let env = Env::new();
    let Some(exe) = test_install(&env) else {
        return;
    };
    let engine = env.engine();
    let id = seed(&env, &engine, "已确认.md", TABLE, true);
    let _: Value = ok(&engine, "pipeline.run", json!({}));
    let mention = people_mentions(&engine, &id)["items"][0]["id"].clone();
    let created: Value = ok(&engine, "entity.create", json!({"mention": mention}));
    let entity = &created["canonical_entity_ids"][0];
    seed(&env, &engine, "普通.md", &format!("{TABLE}\n另一份"), true);
    let _: Value = ok(
        &engine,
        "doc.reparse",
        json!({"document": id, "until":"none", "invalidate_registered":true}),
    );
    let run = copy_reply(&exe, &env.root(), "batch");
    assert_eq!(run["reparsed"], 1);
    assert_eq!(run["registered_loss"]["entities"][0]["entity_id"], *entity);
}

#[test]
fn log_003_nfr_005_kill_after_batch_enqueue() {
    kill_and_resume("confirmed");
}
#[test]
fn log_003_nfr_005_kill_after_batch_claim() {
    kill_and_resume("claimed");
}
#[test]
fn log_003_nfr_005_kill_after_batch_publish() {
    kill_and_resume("published");
}
#[test]
fn log_003_nfr_005_kill_before_reextract_release() {
    kill_and_resume("before_release");
}
#[test]
fn log_003_nfr_005_kill_after_reextract_release() {
    kill_and_resume("after_release");
}
#[test]
fn log_003_nfr_005_kill_old_extraction_while_batch_publishes() {
    kill_and_resume("old_extract_claimed");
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
fn ext_010_batch_protects_a_dormant_registration_after_password_retries() {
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
    let waiting = changed(&engine, json!({"preview":true}));
    assert_eq!(waiting["registered"][0]["state"], "password_required");
    add("fictional-right");
    publish_pdf(&claim(&engine));
    let _: Value = ok(&engine, "pipeline.run", json!({}));
    let result = changed(&engine, json!({"enqueue_only":true}));
    assert_eq!(result["registered"][0]["document_id"], doc);
    assert_eq!(result["registered"][0]["people"], 1);
    let status: Value = ok(&engine, "doc.show", json!({"document": doc}));
    assert_eq!(status["parse"]["generation"], 3);
    assert_eq!(status["parse"]["task_state"], "done");
}

#[test]
fn ext_010_password_retry_still_protects_manual_decisions() {
    let env = Env::new();
    let Some(exe) = test_install(&env) else {
        return;
    };
    let engine = env.engine();
    let doc = seed(
        &env,
        &engine,
        "口令续排.md",
        &format!("{TABLE}\nIP: 10.96.0.8"),
        true,
    );
    let _: Value = ok(&engine, "extract.run", json!({}));
    register(&engine, &doc);
    let (_, session) = write_session(&engine, None, AuditAction::Parse).unwrap();
    // 模拟旧工作已进队列、随后因口令失效而停住。恢复不应相信当时的名单。
    session
        .db
        .write(OpSpec::new(AuditAction::Parse, session.via), |tx| {
            let ingest::Reparse::Queued { generation, .. } = ingest::reparse(tx, &doc, None)?
            else {
                return Err(crate::infra::db::SqlError::row_shape(0));
            };
            jobs::tag_changed_parse(tx, &doc, generation)
        })
        .unwrap();
    let blocked = claim(&engine);
    publish_blocked(&engine, &blocked, "md");
    let waiting = changed(&engine, json!({"preview":true}));
    assert_eq!(waiting["registered"][0]["document_id"], doc);
    assert_eq!(waiting["registered"][0]["state"], "password_required");
    assert_eq!(waiting["registered"][0]["people"], 1);
    let added = engine
        .run_command_with_password(
            "password.add",
            json!({"until":"none"}),
            zeroize::Zeroizing::new("fixture-entry".into()),
        )
        .unwrap();
    assert_eq!(added.data["requeued"], 1);
    assert!(
        session
            .db
            .read(|view| jobs::changed_parse_generation(view, &doc, 2))
            .unwrap()
    );
    drop(session);
    assert!(
        spawn_copy(&exe, &env.root(), None)
            .wait()
            .unwrap()
            .success()
    );
    let left = changed(&engine, json!({"preview":true}));
    assert_eq!(left["registered"][0]["document_id"], doc);
    let (_, session) = write_session(&engine, None, AuditAction::Parse).unwrap();
    assert_eq!(
        session
            .db
            .read(|view| parse::settled_generation(view, &doc))
            .unwrap(),
        Some(0)
    );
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
    let preview = changed(&engine, json!({"preview":true}));
    assert_eq!(preview["documents"][0]["state"], "model_header");
    assert_eq!(preview["summary"]["eligible"], 0);
}

#[test]
fn llm_004_batch_preserves_a_model_only_mention_when_no_model_is_available() {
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
    let result = changed(&engine, json!({"enqueue_only":true}));
    assert_eq!(result["documents"][0]["state"], "model_unavailable");
    assert_eq!(result["summary"]["queued"], 0);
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
fn llm_004_new_model_generation_clears_followup() {
    let env = Env::new();
    let engine = env.engine();
    let doc = seed(&env, &engine, "模型.md", TABLE, true);
    let (_, session) = write_session(&engine, None, AuditAction::Parse).unwrap();
    let publish = |generation| {
        session
            .db
            .write(OpSpec::new(AuditAction::LlmCall, session.via), |tx| {
                extract::replace_source_mentions(
                    tx,
                    extract::SourceReplacement {
                        document_id: &doc,
                        parse_generation: generation,
                        partition: extract::ModelPartition::Text,
                        mentions: &[],
                        collect_terms: false,
                        column_hints: &[],
                    },
                    None,
                )
            })
            .unwrap()
    };
    assert!(publish(0));
    changed(&engine, json!({"enqueue_only": true}));
    let claimed = claim(&engine);
    let mut stage = ir(Vec::new());
    stage.head.detected = "md".into();
    reading_revision::with_pending(|| settle(&engine, &claimed, &done_outcome(), Some(stage)));
    let reopened = changed(&env.engine(), json!({"preview":true}));
    assert_eq!(reopened["model_followup"][0]["document_id"], doc);
    assert!(
        reopened["model_followup"][0]["next"]
            .as_str()
            .unwrap()
            .contains("--task block_extract")
    );
    assert!(publish(1));
    assert_eq!(
        changed(&env.engine(), json!({"preview":true}))["model_followup"],
        json!([])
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
    let report = changed(&engine, json!({"enqueue_only":true}));
    assert_eq!(report["summary"]["queued"], 0);
    assert_eq!(report["documents"][0]["document_id"], doc);
    assert_eq!(report["documents"][0]["state"], "ocr_model_missing");
}

#[test]
fn log_001_batch_preview_is_read_only_and_empty_execution_is_audited() {
    let env = Env::new();
    let engine = env.engine();
    let _: Value = ok(&engine, "init", json!({}));
    let before = engine.runtime().unwrap().audit_chain_counts();
    let _ = changed(&engine, json!({"preview":true}));
    assert_eq!(engine.runtime().unwrap().audit_chain_counts(), before);
    let _ = changed(&engine, json!({"enqueue_only":true}));
    assert_ne!(engine.runtime().unwrap().audit_chain_counts(), before);
}
