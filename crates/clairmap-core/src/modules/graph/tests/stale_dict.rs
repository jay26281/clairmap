//! 项目有模型词表时，自动抽取（不带词表）与手动抽取（带词表）的产物并存，图谱与风险仍要能追平或说明等待原因。

use std::time::Duration;

use super::*;
use crate::commands::with_test_read_budget;
use crate::modules::graph::with_test_run_budget;

/// 收进词表的虚构人名。
const PERSON: &str = "程予安";

/// 检查点目标、证明是否带词表、投影按状态与原因的计数。
type Facts = (Option<String>, Option<bool>, Vec<(String, String, i64)>);

struct Case {
    p: TestProject,
    engine: Engine,
}

impl Case {
    fn new() -> Self {
        let p = TestProject::new();
        let engine = p.env.engine();
        Self { p, engine }
    }

    fn run(&self, name: &str, params: Value) -> Value {
        with_test_read_budget(None, || command_ok(&self.engine, name, params))
    }

    /// 一份等着抽取的资料，带一处明文口令与一个词表里的人名。
    fn add(&self, n: usize) -> String {
        let body = format!("node-{n:03} 的 op{n:03} 口令是 Vk7#Fiction{n:03}。登记人{PERSON}");
        let added = self.run("note.add", json!({"text": body, "no_parse": true}));
        let doc = added["document_id"].as_str().unwrap().to_owned();
        stage_paragraphs(&self.p.session, &doc, 1, false, &[&body]);
        doc
    }

    /// 登记一个不连服务的本地模型配置。
    fn add_model(&self) {
        let params = serde_json::from_value(json!({
            "name": "local-map", "protocol": "openai", "base_url": "http://127.0.0.1:1/v1",
            "model": "fixture", "kind": "local", "tier": "2C",
        }))
        .unwrap();
        crate::modules::llm::config::add(&self.p.runtime.global, Via::Cli, &params, None).unwrap();
    }

    fn add_term(&self, doc: &str, word: &str) {
        let added = write_tx(&self.p.session, |tx| {
            extract::collect_model_dictionary_fixture(tx, doc, [(EntityType::Person, word)])
        });
        assert_eq!(added, 1);
    }

    fn pipeline(&self) -> Value {
        self.run("pipeline.run", json!({}))
    }

    fn segment(&self, name: &str) -> Value {
        segment(&self.run("pipeline.status", json!({})), name)
    }

    fn stale(&self) -> u64 {
        self.run("extract.status", json!({}))["documents_stale"]
            .as_u64()
            .unwrap()
    }

    /// 图谱检查点的目标、所存证明的选项，和逐份投影按状态与原因的计数。
    fn facts(&self) -> Facts {
        self.p
            .session
            .db
            .read(|view| {
                let target = view.query_row(
                    "SELECT target_input FROM grf_projection_state WHERE key='project'",
                    &[],
                    |row| row.get_opt_text(0),
                )?;
                let proof = crate::modules::graph::rule_version::stored(view)?
                    .map(|proof| proof.options.model_dictionary);
                let rows = view.query_all(
                    "SELECT state, coalesce(reason,''), count(*) FROM grf_doc_projection
                     GROUP BY 1,2 ORDER BY 1,2",
                    &[],
                    |row| Ok((row.get_text(0)?, row.get_text(1)?, row.get_i64(2)?)),
                )?;
                Ok((target, proof, rows))
            })
            .unwrap()
    }

    fn show(&self, step: &str) {
        let (target, dictionary, rows) = self.facts();
        let brief = |name| {
            let row = self.segment(name);
            format!(
                "{} done={} pending={} waiting={}",
                row["state"], row["done"], row["pending"], row["waiting"]
            )
        };
        println!(
            "[{step}] 目标={} 证明带词表={dictionary:?} 投影={rows:?}\n    graph {}\n    risk {}\n    extract {} stale={}",
            target.map_or_else(|| "-".into(), |fp| fp[..8].to_owned()),
            brief("graph"),
            brief("risk"),
            brief("extract"),
            self.stale(),
        );
    }
}

fn segment(status: &Value, name: &str) -> Value {
    status["segments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["segment"] == name)
        .unwrap()
        .clone()
}

fn waits(row: &Value, condition: &str) -> u64 {
    row["waiting"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|wait| wait["condition"] == condition)
        .map(|wait| wait["count"].as_u64().unwrap())
        .sum()
}

/// 第一份手动抽取（带词表）并发布，第二份自动接续（不带词表）。
fn mixed() -> Case {
    let case = Case::new();
    case.add_model();
    let first = case.add(1);
    case.add_term(&first, PERSON);
    with_test_run_budget(Duration::from_secs(600), || {
        case.run("extract.run", json!({}));
        case.pipeline();
    });
    case.show("手动抽取第一份之后");
    case.add(2);
    case
}

#[test]
fn plt_019_llm_006_extract_and_pipeline_agree_on_documents_to_reextract() {
    let case = mixed();
    case.pipeline();
    case.show("自动接续第二份之后");
    assert_eq!(case.stale(), 1);
    assert_eq!(waits(&case.segment("extract"), "rules_changed"), 1);
}

#[test]
fn plt_019_llm_006_mixed_results_settle_or_say_what_they_wait_for() {
    let case = mixed();
    let mut targets = std::collections::BTreeSet::new();
    let mut proofs = std::collections::BTreeSet::new();
    for round in 1..=3 {
        for command in ["pipeline.run", "finding.run", "extract.run"] {
            case.run(command, json!({}));
            case.show(&format!("第 {round} 轮 {command}"));
            let (target, proof, _) = case.facts();
            targets.insert(target);
            proofs.insert(proof);
        }
    }
    assert_eq!(targets.len(), 1, "检查点目标来回翻");
    assert_eq!(proofs.len(), 1, "规则证明的选项来回翻");
    let graph = case.segment("graph");
    let risk = case.segment("risk");
    assert_ne!(graph["state"], "queued", "{graph}");
    assert_ne!(risk["state"], "queued", "{risk}");
}

/// 新交的资料没用上词表，其中的明文口令仍要马上报出来，已有的那份也不能因此停住。
#[test]
fn plt_019_llm_006_new_document_reports_risks_beside_dictionary_results() {
    let case = Case::new();
    case.add_model();
    let first = case.add(1);
    case.add_term(&first, PERSON);
    case.run("extract.run", json!({}));
    case.pipeline();
    let findings = |doc: &str| {
        case.run("finding.list", json!({"doc": doc}))["items"]
            .as_array()
            .unwrap()
            .len()
    };
    let before = findings(&first);
    assert!(before > 0, "夹具须报出明文口令");
    let second = case.add(2);
    case.pipeline();
    case.show("只跑流水线");
    assert!(findings(&second) > 0, "新交的那份没有报出风险");
    assert_eq!(findings(&first), before);
    let risk = case.segment("risk");
    assert_eq!(risk["done"], 2, "{risk}");
    assert_eq!(waits(&risk, "upstream_publication"), 0, "{risk}");
}

/// 删掉最后一个模型配置，带词表抽好的结果仍有效，按新规则重抽也不能丢掉认出的人名。
#[test]
fn llm_006_removing_the_model_keeps_dictionary_results() {
    let case = Case::new();
    case.add_model();
    let first = case.add(1);
    case.add_term(&first, PERSON);
    case.run("extract.run", json!({}));
    case.pipeline();
    let people = || {
        case.run(
            "mention.list",
            json!({"doc": first, "entity_type": "person"}),
        )["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["raw"] == PERSON)
            .count()
    };
    assert_eq!(people(), 1, "夹具须由词表认出人名");
    case.run(
        "llm.config-remove",
        json!({"name": "local-map", "yes": true}),
    );
    case.show("删掉模型配置");
    case.pipeline();
    case.show("再跑 pipeline run");
    let stale = case.stale();
    let reextracted = case.run("extract.run", json!({"stale": true}))["documents"].clone();
    case.show("再跑 --stale");
    println!(
        "删后过期 {stale}，--stale 重抽 {reextracted}，人名剩 {}",
        people()
    );
    assert_eq!(people(), 1, "重抽把词表认出的人名丢了");
    assert_eq!(stale, 0);
    assert_eq!(reextracted, 0);
}

/// 收词以后重抽，图谱在时限内只发布一部分。
fn unfinished(documents: usize, budget: Duration) -> Case {
    let case = Case::new();
    case.add_model();
    let first = case.add(1);
    for n in 2..=documents {
        case.add(n);
    }
    case.pipeline();
    case.show("收词之前");
    case.add_term(&first, PERSON);
    with_test_run_budget(budget, || {
        case.run("extract.run", json!({"stale": true}));
    });
    case.show("收词并重抽之后");
    case
}

#[test]
fn plt_019_llm_006_pipeline_alone_finishes_a_large_dictionary_project() {
    const DOCUMENTS: usize = 300;
    let case = unfinished(DOCUMENTS, Duration::from_millis(1500));
    let before = case.segment("graph")["done"].as_u64().unwrap();
    assert!(before < DOCUMENTS as u64, "夹具须留下没发布的资料");
    assert_eq!(case.stale(), 0, "夹具须已全部重抽");
    for round in 1..=3 {
        case.pipeline();
        case.show(&format!("第 {round} 次 pipeline run"));
    }
    let graph = case.segment("graph");
    assert_eq!(graph["done"], DOCUMENTS as u64, "{graph}");
    let risk = case.segment("risk");
    assert_eq!(waits(&risk, "upstream_publication"), 0, "{risk}");
    assert_eq!(risk["done"], DOCUMENTS as u64, "{risk}");
}

/// 说明 `extract run --stale` 为什么能救回小项目，救不回一次做不完的项目。
#[test]
#[ignore = "只打印过程，供人工核对"]
fn plt_019_llm_006_trace_reextract_recovery() {
    for (label, documents, budget) in [
        ("做得完", 6, Duration::from_secs(600)),
        ("做不完", 80, Duration::from_millis(400)),
    ] {
        println!("== {label}");
        let case = unfinished(documents, budget);
        for round in 1..=2 {
            case.pipeline();
            case.show(&format!("第 {round} 次 pipeline run"));
        }
        case.add(documents + 1);
        for round in 1..=2 {
            case.pipeline();
            case.show(&format!("新交一份后第 {round} 次 pipeline run"));
        }
        with_test_run_budget(budget, || case.run("extract.run", json!({"stale": true})));
        case.show("再跑 --stale");
        case.pipeline();
        case.show("再跑 pipeline run");
    }
}

#[test]
fn plt_019_interrupted_backfill_restarts_when_rules_change() {
    let case = Case::new();
    // 比一页扫描多，时限用完时扫描停在半途。
    for n in 1..=40 {
        case.add(n);
    }
    case.pipeline();
    let (old, _, _) = case.facts();
    let old = old.expect("已有目标");
    write_tx(&case.p.session, |tx| {
        tx.execute(
            "UPDATE grf_projection_state SET phase='pending', reason='queued', scan_complete=0,
                    scan_after_document_id=(SELECT min(document_id) FROM grf_doc_projection)
             WHERE key='project'",
            &[],
        )
    });
    case.run(
        "rule.disable",
        json!({"target": "clairmap.network/net.ipv4-private"}),
    );
    case.show("扫到一半改规则");
    for round in 1..=2 {
        case.pipeline();
        case.show(&format!("第 {round} 次 pipeline run"));
    }
    let (target, _, _) = case.facts();
    assert_ne!(target, Some(old), "扫描应改按当前规则继续");
    let graph = case.segment("graph");
    assert_eq!(graph["pending"], 0, "{graph}");
    assert_ne!(graph["state"], "queued", "{graph}");
}
