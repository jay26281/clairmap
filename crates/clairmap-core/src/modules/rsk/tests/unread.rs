//! 没读全、没算风险的资料照实写：几份、哪几份、为什么（FND-001）。

use serde_json::{Value, json};

use super::{command, queue_risk_document, risk_row};
use crate::infra::db::{OpSpec, SqlError};
use crate::modules::{graph, project};
use crate::runtime::test_support::Env;
use clairmap_contracts::audit::AuditAction;

struct Fixture {
    env: Env,
    session: project::ProjectSession,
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
        Self { env, session }
    }

    fn document(&self, name: &str, truncated: bool, lines: &[&str]) -> String {
        let note = command(
            &self.env.engine(),
            "note.add",
            json!({"text": name, "no_parse": true}),
        );
        let doc = note["document_id"].as_str().unwrap().to_owned();
        graph::stage_paragraphs(&self.session, &doc, 1, truncated, lines);
        doc
    }

    fn settle(&self) {
        graph::with_test_run_budget(std::time::Duration::from_secs(600), || {
            command(&self.env.engine(), "pipeline.run", json!({}));
        });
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
    // 和这个值沾边的小资料也放不下，同样说得出原因。
    let small = fixture.document("只提到一次", false, &["password=Synthetic-Same-7319!"]);
    fixture.settle();
    let status = command(&fixture.env.engine(), "pipeline.status", json!({}));
    let rows = status["unpublished"]["documents"].as_array().unwrap();
    if let Some(row) = rows.iter().find(|row| row["document_id"] == small.as_str()) {
        assert_eq!(row["not_analyzed"], "value_too_frequent", "{status}");
    }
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
    for (name, value) in fixture.everywhere() {
        assert!(value.get("unpublished").is_none(), "{name}: {value}");
        assert!(value.get("ocr_skipped").is_none(), "{name}: {value}");
        assert!(value.get("partly_read").is_none(), "{name}: {value}");
    }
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
    fixture
        .session
        .db
        .write(
            OpSpec::new(AuditAction::Parse, fixture.session.via),
            |tx| -> Result<(), SqlError> {
                let changed = tx.execute(
                    // xtask-allow(R1): 测试造抽取失败的任务状态
                    "UPDATE job_task SET state='failed',error_class='timeout' \
                     WHERE kind='extract' AND subject_id=?1",
                    &[(&doc).into()],
                )?;
                assert_eq!(changed, 1);
                Ok(())
            },
        )
        .unwrap();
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
