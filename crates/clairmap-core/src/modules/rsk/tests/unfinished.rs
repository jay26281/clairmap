//! 资料还没处理完时，清单、统计、运行与导出的回执都不说“算完了”。
// REQ: GRF-008

use serde_json::{Value, json};

use clairmap_contracts::audit::AuditAction;

use super::{command, queue_risk_document};
use crate::{infra::db::OpSpec, modules::project, runtime::test_support::Env};

fn session(engine: &crate::Engine) -> project::ProjectSession {
    let runtime = engine.runtime().unwrap();
    project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id).unwrap()
}

fn caveats(item: &Value) -> Vec<String> {
    serde_json::from_value(item["caveats"].clone()).unwrap()
}

/// 五处报的还没处理完的份数，要一致。没有时为 0，这时风险须已追平。
fn unfinished(env: &Env, engine: &crate::Engine) -> u64 {
    let list = command(engine, "finding.list", json!({}))["coverage"].clone();
    let count = list["unfinished"].as_u64().unwrap_or(0);
    let stats = command(engine, "finding.stats", json!({}))["coverage"].clone();
    let out = env.root().join(format!("out-{}.csv", uuid::Uuid::now_v7()));
    let args = json!({"out":out,"without_values":true});
    let export = command(engine, "finding.export", args);
    for (name, item) in [("清单", &list), ("统计", &stats), ("导出", &export)] {
        assert_eq!(
            item["unfinished"].as_u64().unwrap_or(0),
            count,
            "{name}：{item}"
        );
        assert_eq!(item["risk"] == "current", count == 0, "{name}：{item}");
        assert_eq!(
            caveats(item).contains(&"unfinished".into()),
            count != 0,
            "{name}：{item}"
        );
    }
    let status = command(engine, "pipeline.status", json!({}));
    assert_eq!(
        status["unfinished"].as_u64().unwrap_or(0),
        count,
        "{status}"
    );
    count
}

/// 流水线状态里解析、抽取、图谱、风险几段还没做的份数；测试里没有沙箱，待解析的记在等待里。
fn left(engine: &crate::Engine) -> u64 {
    command(engine, "pipeline.status", json!({}))["segments"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| {
            ["parse", "extract", "graph", "risk"].contains(&row["segment"].as_str().unwrap())
        })
        .map(|row| {
            let blocked = row["waiting"].as_array().into_iter().flatten();
            let blocked = blocked.filter(|wait| wait["condition"] == "sandbox_unavailable");
            row["pending"].as_u64().unwrap()
                + row["running"].as_u64().unwrap()
                + blocked
                    .map(|wait| wait["count"].as_u64().unwrap())
                    .sum::<u64>()
        })
        .sum()
}

fn segment(engine: &crate::Engine, name: &str) -> Value {
    crate::modules::graph::with_test_run_budget(std::time::Duration::from_secs(60), || {
        command(engine, "pipeline.run", json!({"segment":[name]}))
    })
}

#[test]
fn grf_008_registered_documents_are_not_reported_as_analyzed() {
    let env = Env::new();
    let engine = env.engine();
    // 只登记、没解析，也没有后台：一直排着。
    for text in ["甲", "乙", "丙"] {
        command(&engine, "note.add", json!({"text":text,"no_parse":true}));
    }
    assert_eq!(unfinished(&env, &engine), 3);
    assert_eq!(left(&engine), 3);
    let run = command(&engine, "finding.run", json!({"all":true}));
    assert_eq!(run["caught_up"], false);
    assert_eq!(run["unfinished"], 3);
    assert_eq!(caveats(&run), ["unfinished", "sandbox_unavailable"]);
    // 测试里没有沙箱：写明是哪几份在等它。
    assert_eq!(run["unfinished_sandbox"], 3);
    let list = command(&engine, "finding.list", json!({}))["coverage"].clone();
    assert_eq!(list["unfinished_sandbox"], 3);
}

#[test]
fn grf_008_unfinished_count_matches_the_pipeline_and_only_falls() {
    let env = Env::new();
    let engine = env.engine();
    let session = session(&engine);
    assert_eq!(unfinished(&env, &engine), 0, "没有资料的项目就是算完了");
    for n in [10, 13] {
        queue_risk_document(&engine, &session, n);
    }
    let mut before = u64::MAX;
    for name in ["", "extract", "graph", "risk"] {
        if !name.is_empty() {
            segment(&engine, name);
        }
        let count = unfinished(&env, &engine);
        assert_eq!(count, left(&engine), "做完 {name} 以后");
        assert!(count <= before, "只减不增：{before} → {count}");
        before = count;
    }
    assert_eq!(before, 0);
    let known = command(&engine, "finding.list", json!({}))["items"].clone();
    assert!(!known.as_array().unwrap().is_empty());

    // 算过以后又来一份在排队的：已经算出来的照列，但不说最新。
    command(
        &engine,
        "note.add",
        json!({"text":"又一份","no_parse":true}),
    );
    assert_eq!(unfinished(&env, &engine), 1);
    assert_eq!(command(&engine, "finding.list", json!({}))["items"], known);
}

#[test]
fn grf_008_a_document_queued_twice_is_counted_once() {
    let env = Env::new();
    let engine = env.engine();
    let session = session(&engine);
    let doc = queue_risk_document(&engine, &session, 10);
    segment(&engine, "extract");
    assert_eq!(unfinished(&env, &engine), 1, "等着整理图谱");
    // 图谱还排着上一次的结果，又重新排了解析。
    session
        .db
        .write(OpSpec::new(AuditAction::Parse, session.via), |tx| {
            crate::infra::jobs::enqueue_next(tx, crate::infra::jobs::JobKind::Parse, &doc)
        })
        .unwrap();
    let rows = command(&engine, "pipeline.status", json!({}))["segments"].clone();
    let mut graph = rows.as_array().unwrap().iter();
    let graph = graph.find(|row| row["segment"] == "graph").unwrap();
    assert_eq!(graph["pending"], 1, "图谱里还排着");
    assert_eq!(unfinished(&env, &engine), 1, "还是那一份");
}

#[test]
fn grf_008_an_archived_project_reports_no_unfinished_count() {
    let env = Env::new();
    let engine = env.engine();
    command(&engine, "note.add", json!({"text":"甲","no_parse":true}));
    assert_eq!(unfinished(&env, &engine), 1);
    let project = engine.runtime().unwrap().default_project_id.clone();
    command(&engine, "project.archive", json!({"project":project}));
    let list = command(&engine, "finding.list", json!({"project":project}))["coverage"].clone();
    let stats = command(&engine, "finding.stats", json!({"project":project}))["coverage"].clone();
    let status = command(&engine, "pipeline.status", json!({"project":project}));
    assert_eq!(status["archived_unfinished"], true, "{status}");
    for item in [&list, &stats, &status] {
        assert!(item.get("unfinished").is_none(), "{item}");
    }
    for item in [&list, &stats] {
        assert_eq!(caveats(item), ["archived"], "{item}");
        assert_ne!(item["risk"], "current", "不能说最新：{item}");
    }
}

#[test]
fn grf_008_a_deleted_document_is_not_counted_but_results_wait_for_the_cleanup() {
    let env = Env::new();
    let engine = env.engine();
    let session = session(&engine);
    let docs = [10, 13].map(|n| queue_risk_document(&engine, &session, n));
    for name in ["extract", "graph", "risk"] {
        segment(&engine, name);
    }
    assert_eq!(unfinished(&env, &engine), 0);
    let note = session
        .db
        .read(|view| crate::modules::note::search_version(view, &docs[0], None))
        .unwrap()
        .unwrap();
    command(
        &engine,
        "note.delete",
        json!({"note":note.note_id,"yes":true}),
    );
    let look = |queued: u64, cleaning: bool| {
        let out = env.root().join(format!("out-{}.csv", uuid::Uuid::now_v7()));
        let list = command(&engine, "finding.list", json!({}))["coverage"].clone();
        let stats = command(&engine, "finding.stats", json!({}))["coverage"].clone();
        let export = command(
            &engine,
            "finding.export",
            json!({"out":out,"without_values":true}),
        );
        let status = command(&engine, "pipeline.status", json!({}));
        for item in [&list, &stats, &export, &status] {
            assert_eq!(item["unfinished"].as_u64().unwrap_or(0), queued, "{item}");
            assert_eq!(item["cleaning"] == true, cleaning, "{item}");
        }
        for item in [&list, &stats, &export] {
            assert_eq!(
                caveats(item).contains(&"cleaning".into()),
                cleaning,
                "{item}"
            );
            assert_eq!(
                item["risk"] == "current",
                queued == 0 && !cleaning,
                "{item}"
            );
        }
    };
    look(0, true);
    // 又来一份在排队的：两样都有，份数里不带删掉的那份。
    command(
        &engine,
        "note.add",
        json!({"text":"又一份","no_parse":true}),
    );
    look(1, true);
    for _ in 0..3 {
        for name in ["graph", "risk"] {
            segment(&engine, name);
        }
    }
    look(1, false);
}
