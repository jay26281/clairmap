use super::*;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::modules::{extract, parse::reading_revision};
use clairmap_contracts::ontology::EntityType;

fn seed(env: &Env, engine: &Engine, name: &str, text: &str, markdown: bool) -> String {
    let id = import(env, engine, name, text);
    let claimed = claim(engine);
    assert_eq!(claimed.subject_id, id);
    let mut block = accepted(0, BlockKind::Paragraph, text, 1, None, TextOrigin::Native);
    block.id = format!("blk_{}", &id[4..]);
    let mut staged = ir(vec![block]);
    if markdown {
        staged.head.detected = "md".into();
    }
    settle(engine, &claimed, &done_outcome(), Some(staged));
    id
}

const TABLE: &str = "Contact: Alice Finch\n\n| A | B |\n| --- | --- |\n| 1 | 2 |";

fn register(engine: &Engine, doc: &str) -> String {
    let (_, session) = write_session(engine, None, AuditAction::Parse).unwrap();
    let mention = session
        .db
        .read(|view| extract::graph_mentions(view, doc, 100))
        .unwrap()
        .into_iter()
        .find(|mention| mention.entity_type == EntityType::Person)
        .expect("规则认出了人名");
    let entity: Value = ok(engine, "entity.create", json!({"mention": mention.id}));
    entity["basis_entity_ids"][0]
        .as_str()
        .expect("人工登记 ID")
        .into()
}

fn changed(engine: &Engine, args: Value) -> Value {
    reading_revision::with_pending(|| ok(engine, "doc.reparse-changed", args))
}

#[test]
fn acc_413_registered_and_ordinary_groups_are_separate() {
    let env = Env::new();
    let engine = env.engine();
    let registered = seed(&env, &engine, "两组甲.md", TABLE, true);
    let ordinary = seed(&env, &engine, "两组乙.md", &format!("{TABLE}\n乙"), true);
    let _: Value = ok(&engine, "extract.run", json!({}));
    register(&engine, &registered);
    let preview = changed(&engine, json!({"preview": true}));
    assert_eq!(preview["summary"]["without_registered"]["documents"], 1);
    assert_eq!(preview["summary"]["with_registered"]["documents"], 1);
    assert_eq!(preview["summary"]["with_registered"]["people"], 1);
    assert_eq!(preview["documents"][0]["document_id"], ordinary);
    assert_eq!(preview["registered"][0]["document_id"], registered);
    let denied = reading_revision::with_pending(|| {
        engine.run_command("doc.reparse-changed", json!({"include_registered":true}))
    })
    .unwrap();
    assert!(denied.error.is_some());
    let next = changed(&engine, json!({"enqueue_only": true}));
    assert_eq!(next["summary"]["without_registered"]["documents"], 0);
    assert_eq!(next["summary"]["with_registered"]["documents"], 1);
    assert_eq!(next["summary"]["queued"], 1);
    let claimed = claim(&engine);
    assert_eq!(claimed.subject_id, ordinary);
    let mut staged = ir(Vec::new());
    staged.head.detected = "md".into();
    reading_revision::with_pending(|| settle(&engine, &claimed, &done_outcome(), Some(staged)));
    let after = changed(&engine, json!({"preview": true}));
    assert_eq!(after["summary"]["queued"], 0);
    assert_eq!(after["summary"]["with_registered"]["documents"], 1);
    assert_eq!(after["registered"][0]["document_id"], registered);
}

#[test]
fn acc_413_only_ordinary_group_registers_without_confirmation() {
    let env = Env::new();
    let engine = env.engine();
    seed(&env, &engine, "普通.md", TABLE, true);
    let preview = changed(&engine, json!({"preview": true}));
    assert_eq!(preview["summary"]["without_registered"]["documents"], 1);
    assert!(preview["confirmation"].is_null());
    let status: Value =
        reading_revision::with_pending(|| ok(&engine, "pipeline.status", json!({})));
    let hint = &status["reparse_changed"];
    if hint["checking"] == true {
        assert!(hint.get("counts").is_none());
    } else {
        assert_eq!(hint["counts"]["eligible"], 1);
    }
    let queued = changed(&engine, json!({"enqueue_only": true}));
    assert_eq!(queued["summary"]["queued"], 1);
}

#[test]
fn acc_413_only_registered_group_waits_until_its_code_is_confirmed() {
    let env = Env::new();
    let engine = env.engine();
    let id = seed(&env, &engine, "登记.md", TABLE, true);
    let _: Value = ok(&engine, "extract.run", json!({}));
    register(&engine, &id);
    let preview = changed(&engine, json!({"preview": true}));
    assert_eq!(preview["summary"]["with_registered"]["documents"], 1);
    let ordinary = changed(&engine, json!({"enqueue_only": true}));
    assert_eq!(ordinary["summary"]["queued"], 0);
    let confirmed = changed(
        &engine,
        json!({
            "include_registered": true,
            "registered_confirmation": preview["confirmation"],
            "enqueue_only": true,
        }),
    );
    assert_eq!(confirmed["summary"]["queued"], 1);
}

#[test]
fn ext_010_registration_after_enqueue_makes_the_claim_ineligible() {
    let env = Env::new();
    let engine = env.engine();
    let id = seed(&env, &engine, "中途登记.md", TABLE, true);
    let _: Value = ok(&engine, "extract.run", json!({}));
    assert_eq!(
        changed(&engine, json!({"enqueue_only": true}))["summary"]["queued"],
        1
    );
    register(&engine, &id);
    let claimed = claim(&engine);
    let (_, session) = write_session(&engine, None, AuditAction::Parse).unwrap();
    session
        .db
        .write(OpSpec::new(AuditAction::Parse, session.via), |tx| {
            assert!(!reading_revision::claim_allowed(
                &tx.query_view(),
                &claimed,
                |_, _, _| true,
            )?);
            jobs::cancel_changed_task(tx, &claimed)
        })
        .unwrap();
    let left = changed(&engine, json!({"preview": true}));
    assert_eq!(left["registered"][0]["document_id"], id);
    assert_eq!(left["summary"]["queued"], 0);
}

const CHILD: &str =
    "commands::parse::doc_tests::reparse_changed_tests::log_003_changed_reparse_child";
const ROOT: &str = "CLAIRMAP_REPARSE_TEST_ROOT";
const CODE: &str = "CLAIRMAP_REPARSE_TEST_CODE";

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
    let args = std::env::var(CODE).map_or_else(
        |_| json!({}),
        |code| json!({"include_registered": true, "registered_confirmation": code}),
    );
    let result = changed(&engine, args);
    assert_eq!(result["summary"]["queued"], 0, "{result}");
}

fn spawn_copy(
    exe: &Path,
    root: &Path,
    code: Option<&str>,
    phase: Option<&str>,
) -> std::process::Child {
    let mut command = Command::new(exe);
    command
        .args(["--exact", CHILD, "--nocapture"])
        .env(ROOT, root)
        .stdin(Stdio::null());
    if let Some(code) = code {
        command.env(CODE, code);
    }
    if let Some(phase) = phase {
        command
            .env("CLAIRMAP_REPARSE_TEST_PHASE", phase)
            .env("CLAIRMAP_REPARSE_TEST_READY", root.join("ready"));
    }
    command.spawn().expect("启动消费者")
}

fn kill_and_resume(phase: &str) {
    let Some(worker) = std::env::var_os("CLAIRMAP_TEST_PROD_WORKER_EXE")
        .map(PathBuf::from)
        .filter(|path| path.is_file())
    else {
        eprintln!("跳过：没有设置 CLAIRMAP_TEST_PROD_WORKER_EXE");
        return;
    };
    let env = Env::new();
    let engine = env.engine();
    let changed_doc = seed(&env, &engine, "真正重读.md", TABLE, true);
    let stale_doc = seed(&env, &engine, "只重抽.txt", "测试资料 198.51.100.42", false);
    let _: Value = ok(&engine, "extract.run", json!({}));
    let person = register(&engine, &changed_doc);
    let _: Value = ok(
        &engine,
        "rule.disable",
        json!({"target": "clairmap.system/sys.person-before-email"}),
    );
    let preview = changed(&engine, json!({"preview": true}));
    let code = preview["confirmation"].as_str().expect("整组确认代号");

    let bin = env.root().join("程序");
    let runtime = bin.join("runtime");
    std::fs::create_dir_all(&runtime).unwrap();
    std::fs::copy(worker, crate::infra::sandbox::worker_exe(&runtime)).unwrap();
    let current = std::env::current_exe().unwrap();
    let exe = bin.join(current.file_name().unwrap());
    std::fs::hard_link(&current, &exe)
        .or_else(|_| std::fs::copy(&current, &exe).map(|_| ()))
        .unwrap();

    let mut child = spawn_copy(&exe, &env.root(), Some(code), Some(phase));
    let ready = env.root().join("ready");
    let until = Instant::now() + Duration::from_secs(120);
    while std::fs::read_to_string(&ready).as_deref().ok() != Some(phase) && Instant::now() < until {
        assert!(
            child.try_wait().unwrap().is_none(),
            "强杀前消费者已经结束：{phase}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    child.kill().expect("强杀消费者");
    assert!(!child.wait().unwrap().success());
    assert_eq!(std::fs::read_to_string(&ready).expect("到达强杀点"), phase);
    println!("强杀点 {phase}：已确认进程终止");

    if matches!(phase, "published" | "before_release" | "after_release") {
        let reopened = changed(&env.engine(), json!({"preview": true}));
        assert_eq!(reopened["lost_registrations"][0]["registration_id"], person);
    }
    let status = spawn_copy(&exe, &env.root(), None, None).wait().unwrap();
    assert!(status.success(), "重开恢复失败：{phase}");
    let engine = env.engine();
    let (_, session) = write_session(&engine, None, AuditAction::Parse).unwrap();
    for (doc, parses) in [(&changed_doc, 2), (&stale_doc, 1)] {
        for (kind, done) in [(jobs::JobKind::Parse, parses), (jobs::JobKind::Extract, 2)] {
            let tasks = session
                .db
                .read(|view| jobs::tasks_for_tests(view, kind))
                .unwrap()
                .into_iter()
                .filter(|row| &row.0 == doc)
                .collect::<Vec<_>>();
            assert_eq!(tasks.len(), done, "{phase} {kind:?}");
            assert!(tasks.iter().all(|row| row.1 == "done"), "{tasks:?}");
        }
    }
    let after = changed(&engine, json!({"preview": true}));
    assert_eq!(after["summary"]["eligible"], 0);
    assert_eq!(after["summary"]["with_registered"]["documents"], 0);
    assert_eq!(after["lost_registrations"][0]["registration_id"], person);
    println!("强杀点 {phase}：恢复后换代与两份抽取各提交一次，失效登记可见");
    if phase == "after_release" {
        let receipt = &after["lost_registrations"][0]["receipt_id"];
        assert_eq!(
            changed(&engine, json!({"dismiss_registration": receipt}))["lost_registrations"],
            json!([])
        );
    }
    if phase == "published" {
        register(&engine, &changed_doc);
        assert_eq!(
            changed(&engine, json!({"preview": true}))["lost_registrations"],
            json!([])
        );
    }
}

#[test]
fn log_003_nfr_005_kill_after_batch_consent() {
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
fn acc_413_ocr_and_model_protections_leave_the_old_generation_in_place() {
    let env = Env::new();
    let engine = env.engine();
    let body = "| A | B |\n| --- | --- |\n| 1 | 2 |";
    let ocr_doc = import(&env, &engine, "做过文字识别.md", body);
    let old = claim(&engine);
    let mut staged = ir(vec![accepted(
        0,
        BlockKind::Paragraph,
        body,
        1,
        None,
        TextOrigin::Ocr,
    )]);
    staged.head.detected = "md".into();
    staged
        .quality
        .push(clairmap_contracts::ir::QualityFlag::OcrApplied);
    settle(&engine, &old, &done_outcome(), Some(staged));
    super::super::set_test_ocr(false);

    let model_body = format!("柳韵禾\n{body}");
    let model_doc = seed(&env, &engine, "只有模型认出.md", &model_body, true);
    let (_, session) = write_session(&engine, None, AuditAction::Parse).unwrap();
    session
        .db
        .write(OpSpec::new(AuditAction::LlmCall, session.via), |tx| {
            let mentions = [extract::SourceMention {
                block_seq: 0,
                block_id: format!("blk_{}", &model_doc[4..]),
                span: Span {
                    start: 0,
                    end: "柳韵禾".len() as u32,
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
                    document_id: &model_doc,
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

    let result = changed(&engine, json!({"enqueue_only": true}));
    assert_eq!(result["summary"]["eligible"], 0);
    assert_eq!(result["summary"]["excluded"], 2);
    let state = |id: &str| {
        result["documents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["document_id"] == id)
            .unwrap()["state"]
            .as_str()
            .unwrap()
    };
    assert_eq!(state(&ocr_doc), "ocr_model_missing");
    assert_eq!(state(&model_doc), "model_unavailable");
    for id in [ocr_doc, model_doc] {
        let latest = session
            .db
            .read(|view| jobs::latest_task(view, &id))
            .unwrap()
            .unwrap();
        assert_eq!(latest.generation, 0);
        assert_eq!(latest.state, jobs::TaskState::Done);
    }
}

#[test]
fn acc_413_background_status_checks_before_showing_a_count() {
    let env = Env::new();
    let engine = env.engine();
    seed(&env, &engine, "后台检查.md", TABLE, true);
    let engine = env.engine().with_via(clairmap_contracts::audit::Via::Gui);
    let status = || -> Value {
        reading_revision::with_pending(|| ok(&engine, "pipeline.status", json!({})))
    };
    let first = status();
    assert_eq!(first["reparse_changed"]["checking"], true);
    assert!(first["reparse_changed"].get("counts").is_none());
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let next = status();
        if next["reparse_changed"]["checking"] == false {
            assert_eq!(next["reparse_changed"]["counts"]["eligible"], 1);
            break;
        }
        assert!(Instant::now() < deadline, "读法状态超过检查期限");
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[test]
fn llm_004_model_followup_remains_visible_after_reopening() {
    let env = Env::new();
    let engine = env.engine();
    let doc = seed(&env, &engine, "等模型补跑.md", TABLE, true);
    let (_, session) = write_session(&engine, None, AuditAction::Parse).unwrap();
    // 单独检查解析成功后给模型的待办，模型路由与旧代保护由各自的测试覆盖。
    session
        .db
        .write(OpSpec::new(AuditAction::Parse, session.via), |tx| {
            assert_eq!(parse::requeue_document(tx, &doc)?, Some(1));
            jobs::tag_changed_parse(tx, &doc, 1)?;
            reading_revision::save_consent(
                tx,
                &doc,
                0,
                &reading_revision::Consent {
                    generation: 1,
                    model: true,
                    ..Default::default()
                },
            )
        })
        .unwrap();
    let claimed = claim(&engine);
    let mut staged = ir(vec![accepted(
        0,
        BlockKind::Paragraph,
        TABLE,
        1,
        None,
        TextOrigin::Native,
    )]);
    staged.head.detected = "md".into();
    reading_revision::with_pending(|| settle(&engine, &claimed, &done_outcome(), Some(staged)));

    let repeated = changed(&env.engine(), json!({"preview": true}));
    assert_eq!(repeated["summary"]["model_followup"], 1);
    assert_eq!(repeated["model_followup"][0]["document_id"], doc);
    assert!(
        repeated["model_followup"][0]["next"]
            .as_str()
            .unwrap()
            .contains("llm run --document")
    );

    session
        .db
        .write(OpSpec::new(AuditAction::LlmCall, session.via), |tx| {
            assert!(extract::replace_source_mentions(
                tx,
                extract::SourceReplacement {
                    document_id: &doc,
                    parse_generation: 1,
                    partition: extract::ModelPartition::Text,
                    mentions: &[],
                    collect_terms: false,
                    column_hints: &[],
                },
                None
            )?);
            Ok::<(), crate::infra::db::SqlError>(())
        })
        .unwrap();
    assert_eq!(
        changed(&env.engine(), json!({"preview": true}))["summary"]["model_followup"],
        0
    );
}

#[test]
fn ext_012_redundant_deferred_extraction_preserves_the_published_task() {
    let env = Env::new();
    let engine = env.engine();
    let document = seed(
        &env,
        &engine,
        "已按当前规则抽过.txt",
        "测试资料 198.51.100.12",
        false,
    );
    let _: Value = ok(&engine, "extract.run", json!({}));
    let (_, session) = write_session(&engine, None, AuditAction::Extract).unwrap();
    let latest = || {
        session
            .db
            .read(|view| jobs::latest_task_of(view, jobs::JobKind::Extract, &document))
            .unwrap()
            .unwrap()
    };
    let published = latest().task_id;
    session
        .db
        .write(OpSpec::new(AuditAction::Extract, session.via), |tx| {
            jobs::enqueue_changed_extract(tx, &document, true)
        })
        .unwrap();
    let _: Value = ok(&engine, "extract.run", json!({"all": true}));
    assert_eq!(latest().state, jobs::TaskState::Held);
    let _: Value = ok(&engine, "pipeline.run", json!({"segment": ["extract"]}));
    let effective = latest();
    assert_eq!(effective.task_id, published);
    assert_eq!(effective.state, jobs::TaskState::Done);
}

#[test]
fn acc_413_running_stale_extraction_first_leaves_the_reading_update_visible() {
    let env = Env::new();
    let engine = env.engine();
    let markdown = seed(&env, &engine, "要先重读.md", TABLE, true);
    seed(
        &env,
        &engine,
        "只需重抽.txt",
        "测试资料 198.51.100.63",
        false,
    );
    let _: Value = ok(&engine, "extract.run", json!({}));
    let _: Value = ok(
        &engine,
        "rule.disable",
        json!({"target": "clairmap.system/sys.person-before-email"}),
    );
    let extracted: Value =
        reading_revision::with_pending(|| ok(&engine, "extract.run", json!({"stale": true})));
    assert_eq!(extracted["done"], 1);
    let pending = changed(&engine, json!({"preview": true}));
    assert_eq!(pending["summary"]["eligible"], 1);
    assert_eq!(pending["documents"][0]["document_id"], markdown);
}
