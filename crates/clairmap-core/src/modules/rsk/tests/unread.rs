//! 没读全、没算风险的资料照实写：几份、哪几份、为什么（FND-001）。

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{command, queue_risk_document, risk_row};
use crate::infra::db::{OpSpec, Param, SqlError};
use crate::infra::ids::HmacIds;
use crate::modules::{graph, ingest, parse, project};
use crate::runtime::test_support::Env;
use clairmap_contracts::audit::AuditAction;

struct Fixture {
    env: Env,
    session: project::ProjectSession,
    /// 资料编号对应的随手记编号。
    notes: std::cell::RefCell<std::collections::HashMap<String, String>>,
}

impl Fixture {
    fn new() -> Self {
        Self::open(Env::new())
    }

    fn open(env: Env) -> Self {
        let engine = env.engine();
        let runtime = engine.runtime().unwrap();
        let session =
            project::open_session_for_write(&runtime.project_env(), &runtime.default_project_id)
                .unwrap();
        drop(engine);
        Self {
            env,
            session,
            notes: Default::default(),
        }
    }

    fn document(&self, name: &str, truncated: bool, lines: &[&str]) -> String {
        let note = command(
            &self.env.engine(),
            "note.add",
            json!({"text": name, "no_parse": true}),
        );
        let doc = note["document_id"].as_str().unwrap().to_owned();
        let id = note["note_id"].as_str().unwrap().to_owned();
        self.notes.borrow_mut().insert(doc.clone(), id);
        // 块编号由内容算出：两份资料的文字相同时，开头要各有一行不同的。
        let mut lines = lines.to_vec();
        lines.insert(0, name);
        graph::stage_paragraphs(&self.session, &doc, 1, truncated, &lines);
        doc
    }

    /// 起一个名字，让这份随手记的编号符合要求。编号由内容与项目密钥算出，每次运行都不同。
    fn name_with_id(&self, prefix: &str, wanted: impl Fn(&str) -> bool) -> String {
        let ids = HmacIds::new(self.session.keys.id_key());
        (0..1_000_000)
            .map(|n| format!("{prefix}{n}"))
            .find(|name| {
                let object = ids.object_id(&Sha256::digest(name).into());
                wanted(&ingest::document_id_of(&object))
            })
            .expect("总能找到")
    }

    fn settle(&self) {
        graph::with_test_run_budget(std::time::Duration::from_secs(600), || {
            command(&self.env.engine(), "pipeline.run", json!({}));
        });
    }

    fn run(&self, name: &str, args: Value) -> Value {
        command(&self.env.engine(), name, args)
    }

    /// 失败项里“能做的”那句。
    fn next_step(&self, doc: &str) -> String {
        let failures = self.run("pipeline.failures", json!({"segment": "graph"}));
        failures["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["document_id"] == doc)
            .and_then(|item| item["next_step"].as_str())
            .unwrap_or_else(|| panic!("没有写能做的：{failures}"))
            .to_owned()
    }

    fn assert_nothing_unread(&self) {
        for (name, value) in self.everywhere() {
            for field in ["unpublished", "ocr_skipped", "partly_read", "not_read"] {
                assert!(value.get(field).is_none(), "{name}: {value}");
            }
        }
    }

    /// 最近一次抽取改成超时失败。
    fn fail_extraction(&self, doc: &str) {
        self.session
            .db
            .write(
                OpSpec::new(AuditAction::Parse, self.session.via),
                |tx| -> Result<(), SqlError> {
                    let changed = tx.execute(
                        // xtask-allow(R1): 测试造抽取失败的任务状态
                        "UPDATE job_task SET state='failed',error_class='timeout' \
                     WHERE kind='extract' AND subject_id=?1",
                        &[doc.into()],
                    )?;
                    assert_eq!(changed, 1);
                    Ok(())
                },
            )
            .unwrap();
    }

    /// 清单、统计、运行回执、流水线状态与导出回执里的同一份说明。
    fn everywhere(&self) -> Vec<(&'static str, Value)> {
        let engine = self.env.engine();
        let run = |name, args| command(&engine, name, args);
        // 目标已存在时不覆盖，每次先删。
        let out = self.env.root().join("findings.csv");
        let _ = std::fs::remove_file(&out);
        vec![
            (
                "finding.list",
                run("finding.list", json!({}))["coverage"].clone(),
            ),
            (
                "finding.stats",
                run("finding.stats", json!({}))["coverage"].clone(),
            ),
            ("finding.run", run("finding.run", json!({}))),
            ("pipeline.status", run("pipeline.status", json!({}))),
            ("pipeline.run", run("pipeline.run", json!({}))),
            ("finding.export", run("finding.export", json!({"out": out}))),
        ]
    }
}

fn assert_not_analyzed(fixture: &Fixture, doc: &str, reason: &str, cause: &str) {
    for (name, value) in fixture.everywhere() {
        let hint = &value["unpublished"];
        assert_eq!(hint["total"], 1, "{name}: {value}");
        assert_eq!(hint["not_analyzed"], 1, "{name}: {value}");
        assert_eq!(
            hint["not_analyzed_by_cause"],
            json!([{"cause": cause, "count": 1}]),
            "{name}: {value}"
        );
        let row = &hint["documents"][0];
        assert_eq!(row["document_id"], doc, "{name}: {value}");
        assert_eq!(row["reason"], reason, "{name}: {value}");
        assert_eq!(row["not_analyzed"], cause, "{name}: {value}");
    }
}

// REQ: FND-001（头一次导入就只读了一部分：从没发布过，也要说没有算风险）
#[test]
fn fnd_001_a_truncated_document_never_published_is_listed_as_not_analyzed() {
    let fixture = Fixture::new();
    queue_risk_document(&fixture.env.engine(), &fixture.session, 1);
    let doc = fixture.document("只读了一部分", true, &["password=Synthetic-Cut-7319!"]);
    fixture.settle();
    assert_not_analyzed(&fixture, &doc, "partial_parse", "partial_parse");
    // 再跑多少次都一样：不算还有活，免得后台空转。
    assert_eq!(risk_row(&fixture.env.engine())["pending"], 0);
}

// REQ: FND-001（同一个值太多、图谱放不下，不是按表格读的，也从没发布过）
#[test]
fn fnd_001_a_document_with_one_value_too_often_is_listed_as_not_analyzed() {
    let fixture = Fixture::new();
    let lines = vec!["password=Synthetic-Same-7319!"; 4_200];
    let doc = fixture.document("同一个值太多", false, &lines);
    fixture.settle();
    assert_not_analyzed(&fixture, &doc, "budget_exceeded", "value_too_frequent");
    // 单份自己就超的，另建项目没有用，不许这样劝。
    let step = fixture.next_step(&doc);
    assert!(
        step.contains("自己就有一个值") && step.contains("拆成几份"),
        "{step}"
    );
    assert!(
        !step.contains("clairmap"),
        "没有一条命令能让它放得下：{step}"
    );

    // 照说的拆开、放进别的项目，就放得下。
    let half = Fixture::new();
    half.document("拆出来的一半", false, &lines[..2_100]);
    half.settle();
    half.assert_nothing_unread();
}

// REQ: FND-001（图片没有识别：和没有算风险分开计数）
#[test]
fn fnd_001_images_without_ocr_are_counted_apart_from_unanalyzed_documents() {
    let fixture = Fixture::new();
    let doc = fixture.document("扫描件", false, &["正文里没有口令"]);
    let partly = fixture.document("有的部分没读出来", false, &["正文里也没有"]);
    fixture
        .session
        .db
        .write(
            OpSpec::new(AuditAction::Parse, fixture.session.via),
            |tx| -> Result<(), SqlError> {
                tx.execute(
                    // xtask-allow(R1): 测试造图片没识别的解析结果
                    "UPDATE prs_result SET quality='[\"ocr_skipped\"]' WHERE document_id=?1",
                    &[(&doc).into()],
                )?;
                // 部分失败的照常算风险；识别过、没认出字的没有这个标记，不算。
                tx.execute(
                    // xtask-allow(R1): 测试造有的部分没读出来的解析结果
                    "UPDATE prs_result SET quality='[\"ocr_applied\",\"partial_failure\"]' \
                     WHERE document_id=?1",
                    &[(&partly).into()],
                )?;
                Ok(())
            },
        )
        .unwrap();
    fixture.settle();
    for (name, value) in fixture.everywhere() {
        let hint = &value["ocr_skipped"];
        assert_eq!(hint["total"], 1, "{name}: {value}");
        assert_eq!(hint["documents"][0]["document_id"], doc, "{name}: {value}");
        assert_eq!(value["partly_read"]["total"], 1, "{name}: {value}");
        assert_eq!(
            value["partly_read"]["documents"][0]["document_id"], partly,
            "{name}: {value}"
        );
        assert!(
            hint["command"]
                .as_str()
                .is_some_and(|command| command.starts_with("clairmap parse run --ocr-pending")),
            "{name}: {value}"
        );
        assert!(value.get("unpublished").is_none(), "{name}: {value}");
    }
}

// REQ: FND-001（全部读全的项目不多一句话）
#[test]
fn fnd_001_fully_read_projects_carry_no_unread_notes() {
    let fixture = Fixture::new();
    queue_risk_document(&fixture.env.engine(), &fixture.session, 1);
    fixture.settle();
    fixture.assert_nothing_unread();
}

// REQ: FND-001（内容块超过上限的和值太多的分开说；没有专门说法的归到别的原因，不漏）
#[test]
fn fnd_001_every_unpublished_reason_has_a_stated_cause() {
    let fixture = Fixture::new();
    let lines = vec!["虚构的一行"; 20_001];
    let large = fixture.document("太大", false, &lines);
    fixture.settle();
    assert_not_analyzed(&fixture, &large, "budget_exceeded", "too_large");

    for (reason, cause) in [
        ("partial_parse", "partial_parse"),
        ("truncated_extraction", "truncated_extraction"),
        ("budget_exceeded", "too_large"),
        ("failed", "other"),
    ] {
        fixture
            .session
            .db
            .write(
                OpSpec::new(AuditAction::Parse, fixture.session.via),
                |tx| -> Result<(), SqlError> {
                    tx.execute(
                        // xtask-allow(R1): 测试逐个造图谱的失败原因
                        "UPDATE grf_doc_projection SET reason=?1 WHERE document_id=?2",
                        &[reason.into(), (&large).into()],
                    )?;
                    Ok(())
                },
            )
            .unwrap();
        let status = command(&fixture.env.engine(), "pipeline.status", json!({}));
        assert_eq!(
            status["unpublished"]["not_analyzed_by_cause"],
            json!([{"cause": cause, "count": 1}]),
            "{status}"
        );
        let failures = command(
            &fixture.env.engine(),
            "pipeline.failures",
            json!({"segment": "graph"}),
        );
        let item = &failures["items"][0];
        // 重排没有用的写能做的事，别的失败照旧可以重排。
        let retryable = reason == "failed";
        assert_eq!(item["retryable"], retryable, "{failures}");
        assert_eq!(item.get("next_step").is_none(), retryable, "{failures}");
    }
}

// REQ: FND-001（抽取失败的不进图谱登记，照样要说没有算风险）
#[test]
fn fnd_001_a_document_whose_extraction_failed_is_listed_as_not_analyzed() {
    let fixture = Fixture::new();
    let doc = fixture.document("抽取超时", false, &["password=Synthetic-Slow-7319!"]);
    fixture.fail_extraction(&doc);
    fixture.settle();
    assert_not_analyzed(&fixture, &doc, "extract_failed", "extract_failed");
}

// REQ: FND-001（提及上限设得很低：没存全的说成只抽取了一部分，不漏也不归到别的原因）
#[test]
fn fnd_001_a_document_over_a_lowered_mention_limit_is_listed_as_not_analyzed() {
    let env = Env::new();
    let engine = env.engine();
    command(
        &engine,
        "config.set",
        json!({"key": "extract.max_mentions_per_doc", "value": "1000"}),
    );
    drop(engine);
    let fixture = Fixture::open(env);
    let lines: Vec<_> = (0..1_500)
        .map(|n| format!("password=Synthetic-Low-{n:05}!"))
        .collect();
    let lines: Vec<_> = lines.iter().map(String::as_str).collect();
    let doc = fixture.document("上限很低", false, &lines);
    fixture.settle();
    let status = command(&fixture.env.engine(), "pipeline.status", json!({}));
    let reason = status["unpublished"]["documents"][0]["reason"]
        .as_str()
        .unwrap_or_else(|| panic!("应当没有发布：{status}"))
        .to_owned();
    assert_not_analyzed(&fixture, &doc, &reason, "truncated_extraction");
}

// REQ: FND-001（几份加起来才超的：照“能做的”注销一份、重来一次，真能放得下）
#[test]
fn fnd_001_following_the_advice_for_a_value_shared_between_documents_works() {
    let fixture = Fixture::new();
    let lines = vec!["password=Synthetic-Same-7319!"; 2_500];
    let first = fixture.document("第一份", false, &lines);
    fixture.settle();
    fixture.assert_nothing_unread();
    let name = fixture.name_with_id("第二份", |id| id < first.as_str());
    let second = fixture.document(&name, false, &lines);
    assert!(second < first);
    fixture.settle();
    assert_not_analyzed(&fixture, &second, "budget_exceeded", "value_too_frequent");
    let step = fixture.next_step(&second);
    assert!(
        step.contains("加起来") && step.contains("另一个项目"),
        "{step}"
    );
    assert!(
        step.contains("clairmap pipeline retry --segment graph --reason budget_exceeded"),
        "{step}"
    );

    // 注销时会顺手推进一次图谱，放不下的也按资料编号的先后再试一次，所以两种先后各走一遍。
    let delete = |doc: &str| {
        let note = fixture.notes.borrow()[doc].clone();
        graph::with_test_run_budget(std::time::Duration::from_secs(600), || {
            fixture.run("note.delete", json!({"note": note, "yes": true}));
        });
    };
    let retry = |args| fixture.run("pipeline.retry", args)["requeued"].clone();
    let named = json!({"segment": "graph", "reason": ["budget_exceeded"]});

    // 排在注销那份前面：试的时候还放不下，要照说明重来一次。“全部重试”不带它，点名原因的才照排。
    delete(&first);
    assert_eq!(retry(json!({"segment": "graph", "all": true})), 0);
    assert_eq!(retry(named.clone()), 1);
    fixture.settle();
    fixture.assert_nothing_unread();

    // 排在后面：注销时当场就放进去了，再照说明做没有可重来的，也不出错。
    let name = fixture.name_with_id("第三份", |id| id > second.as_str());
    let third = fixture.document(&name, false, &lines);
    assert!(third > second);
    fixture.settle();
    assert!(fixture.next_step(&third).contains("加起来"));
    delete(&second);
    assert_eq!(retry(named), 0);
    fixture.settle();
    fixture.assert_nothing_unread();
}

// REQ: FND-001（发布过又抽取失败：说停在上一次，不把写着同一口令的别的资料说成也停住了，也不改变追平）
#[test]
fn fnd_001_a_published_document_whose_new_extraction_failed_does_not_hold_others() {
    let fixture = Fixture::new();
    let lines = ["username=review-shared", "password=Synthetic-Shared-7319!"];
    let first = fixture.document("甲", false, &lines);
    fixture.document("乙", false, &lines);
    fixture.settle();
    let before = fixture.run("pipeline.status", json!({}));
    assert_eq!(before["caught_up"], true, "{before}");
    fixture.fail_extraction(&first);
    let status = fixture.run("pipeline.status", json!({}));
    let hint = &status["unpublished"];
    assert_eq!(hint["total"], 1, "{status}");
    assert_eq!(hint["tables"], 0, "{status}");
    assert_eq!(hint["waiting_risk"], 0, "{status}");
    assert!(hint.get("not_analyzed").is_none(), "{status}");
    assert_eq!(status["caught_up"], true, "{status}");
}

// REQ: FND-001（旧版登记的没有细分原因：归到别的原因，再试一次就说得出）
#[test]
fn fnd_001_a_failure_recorded_by_an_older_version_gets_its_cause_after_a_retry() {
    let fixture = Fixture::new();
    let lines = vec!["虚构的一行"; 20_001];
    let doc = fixture.document("太大", false, &lines);
    fixture.settle();
    fixture
        .session
        .db
        .write(OpSpec::new(AuditAction::Parse, fixture.session.via), |tx| {
            crate::infra::db::meta_set(tx, &format!("grf_limit_cause_v1:{doc}"), "")
        })
        .unwrap();
    assert_not_analyzed(&fixture, &doc, "budget_exceeded", "other");
    let step = fixture.next_step(&doc);
    assert!(
        step.contains("重抽一次") && !step.contains("clairmap"),
        "{step}"
    );
    fixture.run(
        "pipeline.retry",
        json!({"segment": "graph", "reason": ["budget_exceeded"]}),
    );
    fixture.settle();
    assert_not_analyzed(&fixture, &doc, "budget_exceeded", "too_large");
    assert!(fixture.next_step(&doc).contains("拆成几份"));
}

// REQ: FND-001（上一次补做识别没有成功的，补做命令不会再带上，要先重试）
#[test]
fn fnd_001_a_failed_ocr_catch_up_says_to_retry_first() {
    let fixture = Fixture::new();
    let doc = fixture.document("扫描件", false, &["正文里没有口令"]);
    fixture.settle();
    fixture
        .session
        .db
        .write(
            OpSpec::new(AuditAction::Parse, fixture.session.via),
            |tx| -> Result<(), SqlError> {
                tx.execute(
                    // xtask-allow(R1): 测试造图片没识别的解析结果
                    "UPDATE prs_result SET quality='[\"ocr_skipped\"]' WHERE document_id=?1",
                    &[(&doc).into()],
                )?;
                parse::requeue_document(tx, &doc)?;
                tx.execute(
                    // xtask-allow(R1): 测试造补做识别失败的任务状态
                    "UPDATE job_task SET state='failed' \
                     WHERE kind='parse' AND subject_id=?1 AND state='queued'",
                    &[(&doc).into()],
                )?;
                Ok(())
            },
        )
        .unwrap();
    let hint = fixture.run("finding.list", json!({}))["coverage"]["ocr_skipped"].clone();
    assert_eq!((&hint["total"], &hint["failed"]), (&json!(1), &json!(1)));
    assert!(
        hint["retry_command"]
            .as_str()
            .is_some_and(|command| command.starts_with("clairmap parse run --retry-failed")),
        "{hint}"
    );
}

/// 登记一份还没解析的资料，把它的解析任务直接放到 `state`。
fn unread_document(fixture: &Fixture, name: &str, state: &str) -> String {
    let note = fixture.run("note.add", json!({"text": name, "no_parse": true}));
    let doc = note["document_id"].as_str().unwrap().to_owned();
    fixture
        .session
        .db
        .write(
            OpSpec::new(AuditAction::Parse, fixture.session.via),
            |tx| -> Result<(), SqlError> {
                parse::requeue_document(tx, &doc)?;
                let changed = tx.execute(
                    // xtask-allow(R1): 测试造没读成的解析任务
                    "UPDATE job_task SET state=?2 WHERE kind='parse' AND subject_id=?1",
                    &[(&doc).into(), state.into()],
                )?;
                assert_eq!(changed, 1);
                Ok(())
            },
        )
        .unwrap();
    doc
}

// REQ: FND-001（没读成的几种分开计数；还不支持的格式另算；不改变追平）
#[test]
fn fnd_001_documents_that_were_never_read_are_counted_by_kind() {
    let fixture = Fixture::new();
    queue_risk_document(&fixture.env.engine(), &fixture.session, 1);
    fixture.settle();
    let caught_up = fixture.run("pipeline.status", json!({}))["caught_up"].clone();
    for (name, state) in [
        ("坏文件", "failed"),
        ("加密一", "blocked"),
        ("加密二", "blocked"),
        ("长树", "held"),
        ("程序", "unsupported"),
    ] {
        unread_document(&fixture, name, state);
    }
    for (name, value) in fixture.everywhere() {
        let hint = &value["not_read"];
        for (field, count) in [
            ("total", 4),
            ("parse_failed", 1),
            ("awaiting_password", 2),
            ("held", 1),
            ("unsupported", 1),
        ] {
            assert_eq!(hint[field], count, "{name} {field}: {value}");
        }
        assert!(hint.get("nothing_read").is_none(), "{name}: {value}");
        assert!(value.get("unpublished").is_none(), "{name}: {value}");
    }
    assert_eq!(
        fixture.run("pipeline.status", json!({}))["caught_up"],
        caught_up
    );
}

// REQ: FND-001（以前读成过、这次没读成的，结果还是上一次的，不说成没读成）
#[test]
fn fnd_001_a_failed_reparse_of_a_read_document_is_not_counted_as_never_read() {
    let fixture = Fixture::new();
    let doc = fixture.document("读成过", false, &["正文"]);
    fixture.settle();
    fixture
        .session
        .db
        .write(
            OpSpec::new(AuditAction::Parse, fixture.session.via),
            |tx| -> Result<(), SqlError> {
                parse::requeue_document(tx, &doc)?;
                tx.execute(
                    // xtask-allow(R1): 测试造重新解析失败的任务
                    "UPDATE job_task SET state='failed' \
                     WHERE kind='parse' AND subject_id=?1 AND state='queued'",
                    &[(&doc).into()],
                )?;
                Ok(())
            },
        )
        .unwrap();
    let status = fixture.run("pipeline.status", json!({}));
    assert!(status.get("not_read").is_none(), "{status}");
}

// REQ: FND-001（一份都没读成，或按那一份筛：不许写没有发现）
#[test]
fn fnd_001_a_project_or_document_with_nothing_read_never_claims_no_findings() {
    let fixture = Fixture::new();
    let doc = unread_document(&fixture, "程序", "unsupported");
    let list = fixture.run("finding.list", json!({}));
    let hint = &list["coverage"]["not_read"];
    assert_eq!(
        (&hint["total"], &hint["unsupported"]),
        (&json!(0), &json!(1))
    );
    assert_eq!(hint["nothing_read"], true, "{list}");

    let read = queue_risk_document(&fixture.env.engine(), &fixture.session, 1);
    fixture.settle();
    let list = fixture.run("finding.list", json!({"doc": doc}));
    assert!(list["coverage"]["not_read"].get("nothing_read").is_none());
    assert_eq!(list["document_not_read"], true, "{list}");
    let list = fixture.run("finding.list", json!({"doc": read}));
    assert!(list.get("document_not_read").is_none(), "{list}");
}

// REQ: FND-001（分卷压缩包、只识别不解密的整份加密文件算没读成；读出过内容的加密文件不算）
#[test]
fn fnd_001_encrypted_and_multi_volume_files_count_as_unread_only_when_nothing_was_read() {
    let fixture = Fixture::new();
    let volume = fixture.document("分卷", false, &["成员名"]);
    let encrypted = fixture.document("整份加密", false, &["版本"]);
    let partly = fixture.document("加密的演示文稿，正文读出来了", false, &["正文"]);
    let key = fixture.document("加密的私钥", false, &["指纹"]);
    let program = fixture.document("一段文字也没有的程序", false, &["占位"]);
    let strings = fixture.document("找到过文字的程序", false, &["文字"]);
    fixture
        .session
        .db
        .write(
            OpSpec::new(AuditAction::Parse, fixture.session.via),
            |tx| -> Result<(), SqlError> {
                for (doc, flag, detected) in [
                    (&volume, "multi_volume", "zip"),
                    (&encrypted, "encrypted", "encrypted_office"),
                    (&partly, "encrypted", "ppt"),
                    (&key, "encrypted", "text"),
                    (&program, "unparsed_format", "pe"),
                    (&strings, "unparsed_format", "pe"),
                ] {
                    tx.execute(
                        // xtask-allow(R1): 测试造整份加密与分卷的解析结果
                        "UPDATE prs_result SET quality=?2,detected=?3 WHERE document_id=?1",
                        &[
                            doc.into(),
                            format!("[\"{flag}\"]").as_str().into(),
                            detected.into(),
                        ],
                    )?;
                }
                tx.execute(
                    // xtask-allow(R1): 测试造一段文字也没找到的解析结果
                    "UPDATE prs_result SET blocks=0 WHERE document_id=?1",
                    &[(&program).into()],
                )?;
                tx.execute(
                    // xtask-allow(R1): 测试造一段文字也没找到的解析结果
                    "DELETE FROM prs_block WHERE document_id=?1",
                    &[(&program).into()],
                )?;
                for doc in [&encrypted, &key] {
                    tx.execute(
                        // xtask-allow(R1): 测试造只有元数据的内容块
                        "UPDATE prs_block SET kind='metadata' WHERE document_id=?1",
                        &[doc.into()],
                    )?;
                }
                Ok(())
            },
        )
        .unwrap();
    let list = fixture.run("finding.list", json!({"doc": volume}));
    let hint = &list["coverage"]["not_read"];
    assert_eq!(
        (&hint["total"], &hint["unreadable"], &hint["unsupported"]),
        (&json!(2), &json!(2), &json!(1))
    );
    assert!(hint.get("nothing_read").is_none(), "{list}");
    assert_eq!(list["document_not_read"], true, "{list}");
    let list = fixture.run("finding.list", json!({"doc": program}));
    assert_eq!(list["document_not_read"], true, "{list}");
    for doc in [&partly, &strings] {
        let list = fixture.run("finding.list", json!({"doc": doc}));
        assert!(list.get("document_not_read").is_none(), "{list}");
    }
}

/// 把一份资料的解析结果改成给定的解析器、种类与质量标记，内容块都改成 `kind`。
fn set_result(
    fixture: &Fixture,
    doc: &str,
    parser: &str,
    detected: &str,
    quality: Option<&str>,
    kind: &str,
) {
    fixture
        .session
        .db
        .write(
            OpSpec::new(AuditAction::Parse, fixture.session.via),
            |tx| -> Result<(), SqlError> {
                tx.execute(
                    // xtask-allow(R1): 测试造没读到内容的解析结果
                    "UPDATE prs_result SET parser_id=?2,detected=?3,quality=?4 WHERE document_id=?1",
                    &[doc.into(), parser.into(), detected.into(), quality.into()],
                )?;
                tx.execute(
                    // xtask-allow(R1): 测试造只有元数据或成员名的内容块
                    "UPDATE prs_block SET kind=?2 WHERE document_id=?1",
                    &[doc.into(), kind.into()],
                )?;
                Ok(())
            },
        )
        .unwrap();
}

// REQ: FND-001（口令填错几次都还是等口令：前几代也只是等口令的结果，不算以前读成过）
#[test]
fn fnd_001_documents_still_waiting_after_wrong_passwords_stay_counted() {
    let fixture = Fixture::new();
    let doc = unread_document(&fixture, "加密包", "blocked");
    for generation in 1_i64..=3 {
        fixture
            .session
            .db
            .write(
                OpSpec::new(AuditAction::Parse, fixture.session.via),
                |tx| -> Result<(), SqlError> {
                    tx.execute(
                        // xtask-allow(R1): 测试造又一代等口令的任务
                        "UPDATE job_task SET generation=?2 WHERE kind='parse' AND subject_id=?1",
                        &[(&doc).into(), generation.into()],
                    )?;
                    tx.execute(
                        // xtask-allow(R1): 测试造又一代等口令的结果，前一代仍是生效的
                        "INSERT INTO prs_result(document_id,generation,state,task_id,parser_id,\
                         detected,quality,created_hlc,created_by) \
                         VALUES(?1,?2,'current','t','clairmap.archive','zip',\
                         '[\"password_required\"]',1,'c')",
                        &[(&doc).into(), generation.into()],
                    )?;
                    Ok(())
                },
            )
            .unwrap();
        for (name, value) in fixture.everywhere() {
            let hint = &value["not_read"];
            assert_eq!(hint["awaiting_password"], 1, "{name} {generation}: {value}");
            assert_eq!(hint["total"], 1, "{name} {generation}: {value}");
            assert_eq!(hint["nothing_read"], true, "{name} {generation}: {value}");
        }
        let list = fixture.run("finding.list", json!({"doc": doc}));
        assert_eq!(list["document_not_read"], true, "{generation}: {list}");
    }
}

// REQ: FND-001（没有标记、只列了内部流名的，与只写了一条 format 元数据的：都没读到内容，归到还不支持的格式）
#[test]
fn fnd_001_results_without_any_content_fall_back_to_unsupported() {
    let fixture = Fixture::new();
    let unparsed = Some("[\"unparsed_format\"]");
    for (name, parser, detected, quality, kind) in [
        ("安装包", "clairmap.identify", "ole", None, "member"),
        (
            "认不出的二进制",
            "clairmap.identify",
            "unknown",
            unparsed,
            "metadata",
        ),
        ("认不出的证书", "clairmap.keys", "der", unparsed, "metadata"),
        (
            "以后新加的解析器",
            "clairmap.later",
            "later",
            None,
            "metadata",
        ),
    ] {
        let doc = fixture.document(name, false, &["占位"]);
        set_result(&fixture, &doc, parser, detected, quality, kind);
        let list = fixture.run("finding.list", json!({"doc": doc}));
        assert_eq!(list["document_not_read"], true, "{name}: {list}");
    }
    // 整份加密的 Office 会列出内部流名，仍是没读到内容。
    let office = fixture.document("整份加密", false, &["EncryptedPackage"]);
    set_result(
        &fixture,
        &office,
        "clairmap.identify",
        "encrypted_office",
        Some("[\"encrypted\"]"),
        "member",
    );
    let hint = fixture.run("pipeline.status", json!({}))["not_read"].clone();
    assert_eq!(hint["unsupported"], 4, "{hint}");
    assert_eq!(hint["unreadable"], 1, "{hint}");
    assert_eq!(hint["nothing_read"], true, "{hint}");
    // 读得懂的种类里，证书这类本来就只交出元数据的算读成。
    let certificate = fixture.document("证书", false, &["CN"]);
    set_result(
        &fixture,
        &certificate,
        "clairmap.keys",
        "der",
        None,
        "metadata",
    );
    let hint = fixture.run("pipeline.status", json!({}))["not_read"].clone();
    assert_eq!(hint["unsupported"], 4, "{hint}");
    assert!(hint.get("nothing_read").is_none(), "{hint}");
}

// REQ: FND-001（只装东西的自己不算读成；空文件、识别过没有字的图片、有正文的邮件算）
#[test]
fn fnd_001_containers_do_not_count_as_read_by_themselves() {
    for (name, parser, detected, quality, kind, read) in [
        ("压缩包", "clairmap.archive", "zip", None, "member", false),
        (
            "没有正文的邮件",
            "clairmap.mail",
            "eml",
            None,
            "metadata",
            false,
        ),
        (
            "有正文的邮件",
            "clairmap.mail",
            "eml",
            None,
            "paragraph",
            true,
        ),
        (
            "没有字的图片",
            "clairmap.image",
            "png",
            Some("[\"ocr_applied\"]"),
            "image",
            true,
        ),
        ("空文件", "clairmap.text", "text", None, "", true),
    ] {
        let fixture = Fixture::new();
        unread_document(&fixture, "程序", "unsupported");
        let doc = fixture.document(name, false, &["占位"]);
        set_result(&fixture, &doc, parser, detected, quality, kind);
        if kind.is_empty() {
            fixture
                .session
                .db
                .write(
                    OpSpec::new(AuditAction::Parse, fixture.session.via),
                    |tx| -> Result<(), SqlError> {
                        tx.execute(
                            // xtask-allow(R1): 测试造空文件的解析结果
                            "DELETE FROM prs_block WHERE document_id=?1",
                            &[(&doc).into()],
                        )?;
                        Ok(())
                    },
                )
                .unwrap();
        }
        let list = fixture.run("finding.list", json!({"doc": doc}));
        let hint = &list["coverage"]["not_read"];
        assert_eq!(hint["nothing_read"] == true, !read, "{name}: {list}");
        assert_eq!(list["document_not_read"] == true, !read, "{name}: {list}");
    }
}

// REQ: FND-001（列出是哪几份，至多 20 份，写明还有几份没列；给的命令列得出全部）
#[test]
fn fnd_001_unread_documents_are_named_up_to_a_limit_and_all_listed_by_the_command() {
    let fixture = Fixture::new();
    let volume = fixture.document("分卷", false, &["成员名"]);
    set_result(
        &fixture,
        &volume,
        "clairmap.archive",
        "zip",
        Some("[\"multi_volume\"]"),
        "member",
    );
    let program = fixture.document("安装包", false, &["流名"]);
    set_result(
        &fixture,
        &program,
        "clairmap.identify",
        "ole",
        None,
        "member",
    );
    let failed = unread_document(&fixture, "坏文件", "failed");
    let hint = fixture.run("pipeline.status", json!({}))["not_read"].clone();
    let listed: Vec<_> = hint["documents"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| {
            (
                row["document_id"].as_str().unwrap(),
                row["kind"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        listed,
        [
            (failed.as_str(), "parse_failed"),
            (volume.as_str(), "unreadable"),
            (program.as_str(), "unsupported")
        ],
        "{hint}"
    );
    assert!(hint.get("unlisted").is_none(), "{hint}");

    for n in 0..22 {
        unread_document(&fixture, &format!("坏文件 {n}"), "failed");
    }
    let hint = fixture.run("pipeline.status", json!({}))["not_read"].clone();
    assert_eq!(hint["documents"].as_array().unwrap().len(), 20, "{hint}");
    assert_eq!(hint["unlisted"], 5, "{hint}");
    // 每种至少列得出一份，不被排在前面的一种占满。
    for kind in ["parse_failed", "unreadable", "unsupported"] {
        assert!(
            hint["documents"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["kind"] == kind),
            "{kind}: {hint}"
        );
    }
    let all = fixture.run("parse.status", json!({"failed": true}))["failed"].clone();
    assert_eq!(all["page"]["total"], 25, "{all}");
    for (doc, reason) in [(&volume, "unreadable"), (&program, "unparsed_format")] {
        let row = all["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["document_id"] == **doc)
            .unwrap_or_else(|| panic!("没有列出：{all}"));
        assert_eq!(row["state"], "done", "{all}");
        assert_eq!(row["reason"], reason, "{all}");
    }
}

// REQ: FND-001（加密的旧版 Word 只交得出宏代码：正文没读，不算读成，宏里的风险照常报；没加密、只有宏的算读成）
#[test]
fn fnd_001_an_encrypted_word_file_with_macros_is_still_unread() {
    let fixture = Fixture::new();
    let lines = ["username=review-macro", "password=Synthetic-Macro-7319!"];
    let doc = fixture.document("带宏", false, &lines);
    fixture.settle();
    fixture.assert_nothing_unread();
    let found = fixture.run("finding.list", json!({"doc": doc}))["items"].clone();
    assert!(!found.as_array().unwrap().is_empty(), "{found}");

    set_result(&fixture, &doc, "clairmap.doc", "doc", None, "code");
    fixture.assert_nothing_unread();

    let quality = Some("[\"encrypted\"]");
    set_result(&fixture, &doc, "clairmap.doc", "doc", quality, "code");
    for (name, value) in fixture.everywhere() {
        let hint = &value["not_read"];
        assert_eq!(hint["total"], 1, "{name}: {value}");
        assert_eq!(hint["unreadable"], 1, "{name}: {value}");
        assert_eq!(hint["macros_only"], 1, "{name}: {value}");
        assert_eq!(hint["nothing_read"], true, "{name}: {value}");
        assert_eq!(hint["documents"][0]["document_id"], *doc, "{name}: {value}");
    }
    let list = fixture.run("finding.list", json!({"doc": doc}));
    assert_eq!(list["items"], found, "宏里的发现照常报：{list}");
    assert_eq!(list["document_not_read"], true, "{list}");
}

// REQ: FND-001（压缩包里的还在排队：按这个包筛时写还在处理，做完了才说没读成）
#[test]
fn fnd_001_a_container_whose_members_are_queued_is_still_processing() {
    let fixture = Fixture::new();
    let archive = fixture.document("压缩包", false, &["成员名"]);
    set_result(
        &fixture,
        &archive,
        "clairmap.archive",
        "zip",
        None,
        "member",
    );
    let member = unread_document(&fixture, "成员", "queued");
    let set = |sql: &str, params: &[Param<'_>]| {
        fixture
            .session
            .db
            .write(
                OpSpec::new(AuditAction::Parse, fixture.session.via),
                |tx| -> Result<(), SqlError> {
                    assert_eq!(tx.execute(sql, params)?, 1);
                    Ok(())
                },
            )
            .unwrap();
    };
    set(
        // xtask-allow(R1): 测试造压缩包里的成员
        "UPDATE ing_provenance SET method='member',parent_document_id=?2 WHERE document_id=?1",
        &[(&member).into(), (&archive).into()],
    );
    // 最后一轮是里面的都做完了，压缩包自己填了口令、排着重新展开。
    for (doc, state, processing) in [
        (&member, "queued", true),
        (&member, "unsupported", false),
        (&archive, "queued", true),
    ] {
        set(
            // xtask-allow(R1): 测试造成员或压缩包的解析状态
            "UPDATE job_task SET state=?2 WHERE kind='parse' AND subject_id=?1 AND generation=\
             (SELECT max(generation) FROM job_task WHERE kind='parse' AND subject_id=?1)",
            &[doc.into(), state.into()],
        );
        let list = fixture.run("finding.list", json!({"doc": archive}));
        assert_eq!(
            list["document_processing"] == true,
            processing,
            "{state}: {list}"
        );
        assert_eq!(
            list["document_not_read"] == true,
            !processing,
            "{state}: {list}"
        );
    }
}
