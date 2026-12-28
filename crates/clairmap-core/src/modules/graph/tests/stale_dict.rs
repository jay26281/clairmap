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
        self.add_text(&format!(
            "node-{n:03} 的 op{n:03} 口令是 Vk7#Fiction{n:03}。登记人{PERSON}"
        ))
    }

    fn add_text(&self, body: &str) -> String {
        let added = self.run("note.add", json!({"text": body, "no_parse": true}));
        let doc = added["document_id"].as_str().unwrap().to_owned();
        stage_paragraphs(&self.p.session, &doc, 1, false, &[body]);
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

    /// 跑流水线，到图谱与风险都不再排队为止。两段按时间切片，机器忙时一次运行可能轮不完，
    /// 所以只在连着多次没有进展时才算停住。
    fn pipeline(&self) -> Value {
        let mut idle = 0;
        let mut last = Vec::new();
        while idle < 20 {
            let data = self.run("pipeline.run", json!({}));
            let status = self.run("pipeline.status", json!({}));
            let counts: Vec<_> = ["graph", "risk"]
                .iter()
                .map(|name| segment(&status, name))
                .map(|row| (row["done"].clone(), row["pending"].clone()))
                .collect();
            idle = if counts == last { idle + 1 } else { 0 };
            last = counts;
            if ["graph", "risk"]
                .iter()
                .all(|name| segment(&status, name)["state"] != "queued")
            {
                return data;
            }
        }
        panic!(
            "连着 20 次没有进展，仍在排队：{}",
            self.run("pipeline.status", json!({}))
        );
    }

    fn segment(&self, name: &str) -> Value {
        segment(&self.run("pipeline.status", json!({})), name)
    }

    fn stale(&self) -> u64 {
        self.run("extract.status", json!({}))["documents_stale"]
            .as_u64()
            .unwrap()
    }

    /// 各命令带出的重抽提示，没有时不列。
    fn hints(&self) -> Vec<(&'static str, String)> {
        let out = tempfile::tempdir().unwrap();
        let mut hints = Vec::new();
        for (name, params) in [
            ("finding.run", json!({})),
            ("finding.list", json!({})),
            (
                "finding.export",
                json!({"out": out.path().join("hint.json"), "format": "json"}),
            ),
            ("pipeline.status", json!({})),
            ("pipeline.run", json!({})),
        ] {
            self.engine.take_advice();
            self.run(name, params);
            for advice in self.engine.take_advice() {
                if advice.code == "extract.reextract" {
                    hints.push((name, advice.message));
                }
            }
        }
        hints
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
fn plt_019_llm_006_missing_terms_are_not_a_rule_change() {
    let case = mixed();
    case.pipeline();
    case.show("自动接续第二份之后");
    let status = case.run("extract.status", json!({}));
    assert_eq!(status["documents_stale"], 1);
    assert_eq!(
        status["stale_reasons"],
        json!({"rules_changed": 0, "missing_model_terms": 1})
    );
    // 没用上词表的照常发布，流水线各段都不等它。
    for name in ["extract", "graph", "risk"] {
        let row = case.segment(name);
        assert_eq!(waits(&row, "rules_changed"), 0, "{row}");
        assert_eq!(row["done"], 2, "{row}");
    }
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

/// 几处写的份数相同，换了词表时说明是哪一份、多少份在等，重抽以后提示消失。
#[test]
fn plt_019_llm_006_reextract_hint_names_the_dictionary_and_goes_away() {
    let case = mixed();
    case.pipeline();
    // 命令带出的提示；没有时为空。
    let advice = |name: &str| {
        case.engine.take_advice();
        case.run(name, json!({}));
        case.engine
            .take_advice()
            .into_iter()
            .find(|advice| advice.code == "extract.reextract")
            .map(|advice| (advice.message, advice.params))
    };
    let hint = |name: &str| case.run(name, json!({})).get("reextract").cloned();
    let missing = json!({"rules_changed": 0, "missing_model_terms": 1, "waiting_risk": 0});
    assert_eq!(hint("pipeline.status"), Some(missing.clone()));
    assert_eq!(hint("pipeline.run"), Some(missing));
    for name in [
        "pipeline.status",
        "pipeline.run",
        "finding.run",
        "finding.list",
    ] {
        let (message, params) = advice(name).unwrap();
        assert_eq!(message, "还有 1 份没用上模型词表，重抽后可能认出更多。");
        assert_eq!(params["missing_model_terms"], 1);
        assert!(params["project"].is_string());
    }
    let reasons = case.run("extract.status", json!({}))["stale_reasons"].clone();
    assert_eq!(reasons["missing_model_terms"], 1);

    // 收进新词，再交一份与旧资料有关联的。
    let third = case.add(3);
    case.add_term(&third, "闻人未晞");
    case.pipeline();
    let status = case.run("pipeline.status", json!({}));
    case.show("收进新词以后");
    let changed = &status["reextract"];
    assert_eq!(changed["rules_changed"], 1, "{changed}");
    assert_eq!(changed["missing_model_terms"], 2, "{changed}");
    assert_eq!(
        changed["changed"],
        json!([{"id": "clairmap.model-dictionary.person", "name": "模型词表（姓名）"}])
    );
    let waiting = waits(&segment(&status, "risk"), "upstream_publication");
    assert_eq!(changed["waiting_risk"], waiting, "{status}");
    assert!(waiting > 0, "夹具须有资料在等旧资料");
    let (message, _) = advice("finding.list").unwrap();
    assert_eq!(
        message,
        format!(
            "模型词表（姓名）变过，1 份资料要重抽，{waiting} 份资料的风险在等它们。\
             还有 2 份没用上模型词表，重抽后可能认出更多。"
        )
    );

    case.run("extract.run", json!({"stale": true}));
    case.pipeline();
    for name in ["pipeline.status", "pipeline.run"] {
        assert_eq!(hint(name), None, "{name}");
    }
    for name in [
        "pipeline.status",
        "pipeline.run",
        "finding.run",
        "finding.list",
    ] {
        assert!(advice(name).is_none(), "{name}");
    }
    let risk = case.segment("risk");
    assert_eq!(risk["done"], 3, "{risk}");
}

/// 没有过模型词表的项目：没有旧结果时什么都不提示；改了规则，各命令给出重抽，但都不提词表。
#[test]
fn plt_019_projects_without_model_terms_are_told_about_rule_changes_only() {
    let case = Case::new();
    assert_eq!(case.hints(), [], "空项目");
    case.add(1);
    assert_eq!(case.hints(), [], "只有新交的资料");
    case.pipeline();
    assert_eq!(case.hints(), [], "已追平");
    // 自检里关于重抽的说明。测试环境缺别的部件，自检带着错误返回，只看报告。
    let doctor = || {
        let report = case.engine.run_command("doctor", Value::Null).unwrap();
        report.data["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["code"] == "EXTRACT_STALE")
            .map(|row| row["message"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(case.stale(), 0);
    assert!(doctor().is_empty());

    case.run(
        "rule.disable",
        json!({"target": "clairmap.network/net.ipv4-private"}),
    );
    case.pipeline();
    let hints = case.hints();
    assert_eq!(hints.len(), 5, "{hints:?}");
    for (name, message) in &hints {
        assert!(message.contains("1 份资料要重抽"), "{name} {message}");
        assert!(!message.contains("词表"), "{name} {message}");
    }
    let hint = case.run("pipeline.status", json!({}))["reextract"].clone();
    assert_eq!(hint["rules_changed"], 1, "{hint}");
    assert_eq!(hint["missing_model_terms"], 0, "{hint}");
    assert_eq!(waits(&case.segment("extract"), "rules_changed"), 1);
    let status = case.run("extract.status", json!({}));
    assert!(status.get("stale_reasons").is_none(), "{status}");
    assert_eq!(
        doctor(),
        ["有 1 份文档按旧规则集指纹抽取：规则包或词典变化后，它们的结果可能已经过时"]
    );
}

/// 换版带来新的抽取规则时，旧证明全部失效。第一条命令就是 `finding run` 也要给出重抽，有没有词表都一样。
#[test]
fn plt_019_finding_run_points_to_reextraction_right_after_an_upgrade() {
    for terms in [false, true] {
        let case = Case::new();
        let first = case.add(1);
        if terms {
            case.add_model();
            case.add_term(&first, PERSON);
        }
        case.run("extract.run", json!({}));
        case.pipeline();
        assert_eq!(case.hints(), [], "词表={terms}，换版之前");
        // 旧版引擎留下的指纹，本版算不出来，也没有能用的证明。
        let old = "0".repeat(64);
        write_tx(&case.p.session, |tx| {
            tx.execute(
                // xtask-allow(R1): 测试造旧版引擎留下的抽取状态
                "UPDATE ext_doc_state SET ruleset_fp=?1",
                &[old.as_str().into()],
            )?;
            crate::modules::graph::rule_version::remove_proof_for_test(tx)
        });
        let hints = case.hints();
        println!("词表={terms}：{hints:?}");
        assert_eq!(hints.len(), 5, "{hints:?}");
        for (name, message) in &hints {
            assert!(message.contains("1 份资料要重抽"), "{name} {message}");
            assert!(!message.contains("没用上模型词表"), "{name} {message}");
            assert!(
                terms || message.starts_with("规则变过，"),
                "{name} {message}"
            );
        }
        // 结果里也带份数，命令行与界面据此只说重抽这一步。
        let first_step = || {
            [
                case.run("finding.run", json!({"all": true}))["reextract_first"].clone(),
                case.run("finding.list", json!({}))["coverage"]["reextract_first"].clone(),
                case.run("finding.stats", json!({}))["coverage"]["reextract_first"].clone(),
            ]
        };
        assert_eq!(first_step(), [1, 1, 1].map(Value::from), "词表={terms}");
        case.run("extract.run", json!({"stale": true}));
        case.pipeline();
        assert_eq!(case.hints(), [], "词表={terms}，重抽以后");
        assert_eq!(first_step(), [Value::Null, Value::Null, Value::Null]);
    }
}

/// 有旧版的模型判断、又没有能重判的模型：重抽会让靠它列出的提及没有，提示里要先说。两样缺一样都不说。
#[test]
fn plt_019_llm_006_reextract_hint_warns_when_old_judgements_cannot_be_redone() {
    let case = Case::new();
    let doc = case.add(1);
    case.run("extract.run", json!({}));
    case.pipeline();
    let old = "0".repeat(64);
    write_tx(&case.p.session, |tx| {
        tx.execute(
            // xtask-allow(R1): 测试造旧版引擎留下的抽取状态
            "UPDATE ext_doc_state SET ruleset_fp=?1",
            &[old.as_str().into()],
        )?;
        crate::modules::graph::rule_version::remove_proof_for_test(tx)
    });
    let risk = || case.run("pipeline.status", json!({}))["reextract"]["judgements_at_risk"].clone();
    assert_eq!(risk(), Value::Null, "没有旧判断");
    let judged = |revision: Value| {
        let text = json!({"key": {"revision": revision}}).to_string();
        write_tx(&case.p.session, |tx| {
            crate::infra::db::meta_set(tx, &format!("ext_hit_judgement_cache_v1:{doc}"), &text)
        });
    };
    judged(json!(1));
    assert_eq!(risk(), true, "有旧判断，没有模型");
    let hints = case.hints();
    assert_eq!(hints.len(), 5, "{hints:?}");
    for (name, message) in &hints {
        assert!(
            message.contains("先配好模型并测过再重抽"),
            "{name} {message}"
        );
    }
    // 配好能用的模型，重抽以后就能重判。
    case.add_model();
    assert_eq!(risk(), Value::Null, "有模型");
}

/// 点了重抽以后按真实的次序走：资料先排进队，“规则变过”的份数随即归零。做完以前仍算重抽这一步，
/// 有一份抽取失败的，与它有关联的不会自己好，要说清是抽取失败。
#[test]
fn plt_019_queued_reextraction_is_still_the_step_and_failures_are_named() {
    use crate::infra::jobs::{self, JobKind};
    let case = Case::new();
    let docs = [case.add(1), case.add(2)];
    case.run("extract.run", json!({}));
    case.pipeline();
    write_tx(
        &case.p.session,
        crate::modules::graph::rule_version::age_for_test,
    );
    let coverage = || case.run("finding.list", json!({}))["coverage"].clone();
    assert_eq!(coverage()["reextract_first"], 2);
    assert_eq!(coverage()["reextracting"], Value::Null);

    write_tx(&case.p.session, |tx| {
        for doc in &docs {
            jobs::enqueue_next(tx, JobKind::Extract, doc)?;
        }
        Ok::<_, crate::infra::db::SqlError>(())
    });
    let waiting = coverage();
    assert_eq!(waiting["reextract_first"], Value::Null, "{waiting}");
    assert_eq!(waiting["reextracting"], 2, "{waiting}");
    let hint = case.run("pipeline.status", json!({}))["reextract"].clone();
    assert_eq!(hint["reextracting"], 2, "{hint}");
    // 这时算风险，回执也说在重抽，不叫人接着算。
    let run = case.run("finding.run", json!({"all": true}));
    assert_eq!(
        (&run["documents"], &run["reextracting"]),
        (&json!(0), &json!(2)),
        "{run}"
    );

    write_tx(&case.p.session, |tx| {
        jobs::fail_latest_for_test(tx, JobKind::Extract, &docs[0])
    });
    case.run("extract.run", json!({}));
    case.pipeline();
    let run = case.run("finding.run", json!({"all": true}));
    assert_eq!(run["reextracting"], Value::Null, "{run}");
    assert!(run["waiting_upstream"].is_u64(), "失败的那份还在等：{run}");
    assert_eq!(
        run["upstream_failed"],
        json!({"extract": 1, "graph": 0}),
        "{run}"
    );
}

/// 分类任务可能因为沙箱用不了一直排着，它不会让资料按新规则重抽，不能算“正在重抽”。
#[test]
fn plt_019_queued_classification_is_not_reextraction() {
    use crate::infra::jobs::{self, JobKind};
    let case = Case::new();
    let docs = [case.add(1), case.add(2)];
    case.run("extract.run", json!({}));
    case.pipeline();
    write_tx(&case.p.session, |tx| {
        crate::modules::graph::rule_version::age_for_test(tx)?;
        for doc in &docs {
            jobs::enqueue_next(tx, JobKind::Classify, doc)?;
        }
        Ok::<_, crate::infra::db::SqlError>(())
    });
    let coverage = case.run("finding.list", json!({}))["coverage"].clone();
    assert_eq!(coverage["reextracting"], Value::Null, "{coverage}");
}

/// 有一份抽取失败，别的只是还排着队：后台还在动，不能说“不会自己好”。都停了才报，分类失败不算抽取失败。
#[test]
fn plt_019_upstream_failure_waits_until_nothing_is_moving() {
    use crate::infra::jobs::{self, JobKind};
    let case = Case::new();
    let docs = [case.add(1), case.add(2), case.add(3)];
    case.run("extract.run", json!({}));
    case.pipeline();
    write_tx(
        &case.p.session,
        crate::modules::graph::rule_version::age_for_test,
    );
    // 升级后先算风险：一份也算不了，都在等上游。
    case.run("finding.run", json!({"all": true}));
    let coverage = || {
        let coverage = case.run("finding.list", json!({}))["coverage"].clone();
        assert!(
            coverage["waiting_upstream"].is_u64(),
            "要有在等的才量得到：{coverage}"
        );
        coverage
    };
    let fail = |kind, doc: &str| {
        write_tx(&case.p.session, |tx| {
            jobs::enqueue_next(tx, kind, doc)?;
            jobs::fail_latest_for_test(tx, kind, doc)
        });
    };
    fail(JobKind::Classify, &docs[2]);
    let classified = coverage();
    assert_eq!(classified["upstream_failed"], Value::Null, "{classified}");

    fail(JobKind::Extract, &docs[0]);
    write_tx(&case.p.session, |tx| {
        jobs::enqueue_next(tx, JobKind::Extract, &docs[1])
    });
    let moving = coverage();
    assert_eq!(moving["upstream_failed"], Value::Null, "{moving}");

    fail(JobKind::Extract, &docs[1]);
    let stopped = coverage();
    assert_eq!(
        stopped["upstream_failed"],
        json!({"extract": 2, "graph": 0}),
        "{stopped}"
    );
}

/// 带与不带词表的结果各两份，换着次序跑，发布状态和风险编号都不变。
#[test]
fn plt_019_llm_006_command_order_does_not_change_publications_or_findings() {
    let case = Case::new();
    case.add_model();
    let first = case.add(1);
    case.add_term(&first, PERSON);
    case.add(2);
    case.run("extract.run", json!({}));
    case.pipeline();
    case.add(3);
    case.add(4);
    case.pipeline();
    let snapshot = || {
        let ids: std::collections::BTreeSet<_> = case.run("finding.list", json!({}))["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["id"].as_str().unwrap().to_owned())
            .collect();
        (case.facts(), ids, case.segment("graph")["done"].clone())
    };
    let before = snapshot();
    assert_eq!(before.2, 4);
    assert_eq!(case.stale(), 2, "夹具须两种结果各两份");
    for order in [
        ["pipeline.run", "extract.run", "finding.run"],
        ["finding.run", "pipeline.run", "extract.run"],
        ["extract.run", "finding.run", "pipeline.run"],
    ] {
        for command in order {
            case.run(command, json!({}));
            assert_eq!(snapshot(), before, "{order:?} 跑到 {command}");
        }
    }
}

/// 没用上词表的资料先出了风险、用户做了处置，重抽以后编号与处置都在。
#[test]
fn plt_019_llm_006_reextraction_keeps_findings_and_decisions() {
    let case = mixed();
    case.pipeline();
    let findings = || {
        case.run("finding.list", json!({}))["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                let disposition = row["disposition"].clone();
                (row["id"].clone(), disposition, row["state"].clone())
            })
            .collect::<Vec<_>>()
    };
    for (index, (id, ..)) in findings().into_iter().enumerate() {
        let decision = if index % 2 == 0 {
            json!({"id": [id], "as": "confirmed"})
        } else {
            json!({"id": [id], "as": "fixed", "reason": "rotated"})
        };
        case.run("finding.decide", decision);
    }
    let mut before = findings();
    assert!(before.len() >= 2 && before.iter().all(|row| !row.1.is_null()));
    assert_eq!(case.stale(), 1);
    case.run("extract.run", json!({"stale": true}));
    case.pipeline();
    assert_eq!(case.stale(), 0);
    let mut after = findings();
    for rows in [&mut before, &mut after] {
        rows.sort_by_key(|row| row.0.to_string());
    }
    assert_eq!(after, before);
}

/// 新交的资料没用上词表，其中的明文口令仍要马上报出来，已有的那份也不能因此停住。
#[test]
fn plt_019_llm_006_new_document_reports_risks_beside_dictionary_results() {
    new_document_reports_risks(true);
}

/// 两份资料没有相同的人名和账号，也不能互相等。
#[test]
fn plt_019_llm_006_unrelated_new_document_reports_risks_beside_dictionary_results() {
    new_document_reports_risks(false);
}

fn new_document_reports_risks(shared: bool) {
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
    let second = if shared {
        case.add(2)
    } else {
        case.add_text("另一台 host-other 的 deploy 口令是 Qx9#Fiction-other。")
    };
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
    // 只有第一份带词表里的人名。全都带的话，每发布一批都要牵连全部资料重算风险，调试版跑得很慢。
    let first = case.add(1);
    for n in 2..=documents {
        case.add_text(&format!(
            "node-{n:03} 的 op{n:03} 口令是 Vk7#Fiction{n:03}。"
        ));
    }
    case.pipeline();
    case.show("收词之前");
    case.add_term(&first, PERSON);
    // 第一份按新规则发布完，其余的只抽取。
    with_test_run_budget(Duration::from_secs(600), || {
        case.run("extract.run", json!({"doc": first}));
    });
    with_test_run_budget(budget, || {
        case.run("extract.run", json!({"stale": true}));
    });
    case.show("收词并重抽之后");
    case
}

#[test]
fn plt_019_llm_006_pipeline_alone_finishes_an_unfinished_dictionary_project() {
    // 卡住与份数无关，只看一次命令做不做得完。份数取得比一页扫描多，其余各份不给图谱时间。
    const DOCUMENTS: usize = 40;
    let case = unfinished(DOCUMENTS, Duration::ZERO);
    let started = std::time::Instant::now();
    let before = case.segment("graph")["done"].as_u64().unwrap();
    assert!(before < DOCUMENTS as u64, "夹具须留下没发布的资料");
    assert_eq!(case.stale(), 0, "夹具须已全部重抽");
    for round in 1..=3 {
        case.pipeline();
        case.show(&format!(
            "第 {round} 次 pipeline run，累计 {:?}",
            started.elapsed()
        ));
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
        ("做不完", 80, Duration::ZERO),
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
    assert_eq!(waits(&case.segment("extract"), "rules_changed"), 40);
    // 重抽之前上一版仍可浏览，但不能说已是最新。
    let list = case.run("entity.list", json!({}));
    assert!(!list["items"].as_array().unwrap().is_empty());
    assert_eq!(list["projection"]["state"], "pending", "{list}");
    let graph = case.segment("graph");
    assert_eq!(graph["pending"], 0, "{graph}");
    assert_ne!(graph["state"], "queued", "{graph}");
    case.run("extract.run", json!({"stale": true}));
    case.pipeline();
    let (target, _, _) = case.facts();
    assert_ne!(target, Some(old), "重抽之后目标应换成当前规则");
    assert_eq!(case.segment("graph")["done"], 40);
}

/// 按旧词表抽的资料，词表撤销或换了内容以后不再算有效，图谱和风险都写明在等什么。
#[test]
fn plt_019_llm_006_results_of_a_replaced_dictionary_are_no_longer_valid() {
    for revoke in [true, false] {
        let case = mixed();
        case.pipeline();
        let before = case.run("finding.list", json!({}))["items"].clone();
        if revoke {
            case.run("llm.dictionary-revoke", json!({"yes": true}));
        } else {
            let doc = case.add(3);
            case.add_term(&doc, "闻人未晞");
        }
        let settled = if revoke { 1 } else { 2 };
        for round in 1..=2 {
            case.pipeline();
            case.show(&format!("撤销={revoke}，第 {round} 次 pipeline run"));
        }
        let extract = case.segment("extract");
        assert_eq!(waits(&extract, "rules_changed"), 1, "{extract}");
        let projection = case.run("entity.list", json!({}))["projection"].clone();
        assert_eq!(projection["state"], "pending", "不能说图谱已是最新");
        // 不带词表抽的那份规则没变，已有的风险也都留着。
        let after = case.run("finding.list", json!({}))["items"].clone();
        for old in before.as_array().unwrap() {
            assert!(
                after
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|new| new["id"] == old["id"])
            );
        }
        case.run("extract.run", json!({"stale": true}));
        case.pipeline();
        let graph = case.segment("graph");
        assert_eq!(graph["done"], settled + 1, "{graph}");
        assert_eq!(graph["state"], "idle", "{graph}");
        assert_eq!(case.stale(), 0);
        let (target, _, _) = case.facts();
        let status = case.run("extract.status", json!({}));
        assert_eq!(status["ruleset"], json!(target.unwrap()));
    }
}

/// 两种结果混着时，除了没认出的人名，风险与统一重抽一遍逐条相同。
#[test]
fn plt_019_llm_006_mixed_results_match_a_full_reextraction() {
    const SECOND: &str = "闻人未晞";
    let case = Case::new();
    case.add_model();
    let first = case.add(1);
    case.add_term(&first, PERSON);
    let term = case.add_text(&format!("名单：{SECOND}"));
    case.add_term(&term, SECOND);
    with_test_run_budget(Duration::from_secs(600), || {
        case.run("extract.run", json!({}));
        case.pipeline();
    });
    // 账号与前一份相同，口令不同；另有一个前一份没有的人名。
    case.add_text(&format!(
        "node-001 的 op001 口令是 Vk7#Fiction777。登记人{SECOND}"
    ));
    case.add(3);
    case.pipeline();
    assert_eq!(case.stale(), 2);
    let findings = || {
        let mut rows = case.run("finding.list", json!({}))["items"]
            .as_array()
            .unwrap()
            .clone();
        for row in &mut rows {
            // 重抽会更新最近一次看到的时刻，其余字段都要相同。
            row.as_object_mut().unwrap().remove("last_seen").unwrap();
        }
        rows.sort_by_key(|row| row["id"].as_str().unwrap().to_owned());
        rows
    };
    // 每份资料里每种实体各有几处提及。
    let mentions = || {
        case.p
            .session
            .db
            .read(|view| {
                view.query_all(
                    // xtask-allow(R1): 测试比较两次抽取的提及
                    "SELECT document_id, entity_type, count(*) FROM ext_mention \
                     GROUP BY 1,2 ORDER BY 1,2",
                    &[],
                    |row| Ok((row.get_text(0)?, row.get_text(1)?, row.get_i64(2)?)),
                )
            })
            .unwrap()
    };
    let (mixed_findings, mixed_mentions) = (findings(), mentions());
    assert!(mixed_findings.len() >= 3);
    case.run("extract.run", json!({"stale": true}));
    case.pipeline();
    assert_eq!(case.stale(), 0);
    let unified = findings();
    for (mixed, unified) in mixed_findings.iter().zip(&unified) {
        if mixed != unified {
            println!("不同的风险：\n  混合 {mixed}\n  统一 {unified}");
        }
    }
    assert_eq!(unified, mixed_findings);
    let extra: Vec<_> = mentions()
        .into_iter()
        .filter(|row| !mixed_mentions.contains(row))
        .collect();
    println!("统一重抽后多出的提及：{extra:?}");
    assert_eq!(extra.len(), 2, "两份各多认出一个人名");
    assert!(extra.iter().all(|row| row.1 == "person" && row.2 == 1));
}

/// 追平以后再跑什么也不写，也不再装配规则集。
#[test]
fn plt_019_llm_006_settled_project_does_no_further_work() {
    let case = mixed();
    case.pipeline();
    case.pipeline();
    let generation = || {
        case.p
            .session
            .db
            .read(crate::modules::graph::publication_generation)
            .unwrap()
    };
    let (before, assemblies) = (generation(), extract::assembly_count());
    for _ in 0..5 {
        case.pipeline();
        case.run("finding.run", json!({}));
    }
    assert_eq!(generation(), before);
    assert_eq!(extract::assembly_count(), assemblies);
    assert_eq!(case.segment("graph")["state"], "idle");
}

/// 规则改了又改回去，等着的资料重新算有效，只跑流水线就能发布。
#[test]
fn plt_019_waiting_documents_publish_when_their_rules_return() {
    let case = Case::new();
    let target = json!({"target": "clairmap.network/net.ipv4-private"});
    case.add(1);
    case.pipeline();
    case.add(2);
    case.run("pipeline.run", json!({"segment": ["extract"]}));
    case.run("rule.disable", target.clone());
    case.pipeline();
    let graph = case.segment("graph");
    assert_eq!(waits(&graph, "rules_changed"), 1, "{graph}");
    assert_eq!(graph["state"], "waiting", "{graph}");
    case.run("rule.enable", target);
    case.pipeline();
    let graph = case.segment("graph");
    assert_eq!(graph["done"], 2, "{graph}");
    assert_eq!(graph["state"], "idle", "{graph}");
}

/// 别处一直在改规则时，一次运行也有终点。改动停下以后照常追平或写明等待。
#[test]
fn plt_019_pipeline_ends_while_rules_keep_changing() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    let case = mixed();
    for n in 3..=12 {
        case.add(n);
    }
    case.run("pipeline.run", json!({"segment": ["extract"]}));
    let (running, changes) = (AtomicBool::new(true), AtomicUsize::new(0));
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let engine = case.p.env.engine();
            while running.load(Ordering::Relaxed) {
                for name in ["rule.disable", "rule.enable"] {
                    let reply = engine
                        .run_command(name, json!({"target": "clairmap.network/net.ipv4-private"}));
                    if reply.is_ok_and(|reply| reply.error.is_none()) {
                        changes.fetch_add(1, Ordering::Relaxed);
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        });
        while changes.load(Ordering::Relaxed) == 0 {
            std::thread::sleep(Duration::from_millis(5));
        }
        for _ in 0..3 {
            let (before, started) = (changes.load(Ordering::Relaxed), std::time::Instant::now());
            // 忙时可能报锁冲突，这里只看有没有终点。
            let reply = with_test_read_budget(None, || {
                case.engine
                    .run_command("pipeline.run", json!({"segment": ["graph", "risk"]}))
            });
            println!(
                "改了 {} 次规则，用时 {:?}，成功 {}",
                changes.load(Ordering::Relaxed) - before,
                started.elapsed(),
                reply.is_ok_and(|reply| reply.error.is_none()),
            );
        }
        running.store(false, Ordering::Relaxed);
    });
    assert!(
        changes.load(Ordering::Relaxed) >= 3,
        "夹具须在运行中改到规则"
    );
    case.pipeline();
    let graph = case.segment("graph");
    assert_eq!(graph["done"], 12, "{graph}");
    assert_eq!(graph["state"], "idle", "{graph}");
}

/// 旧版程序只认一个指纹，会把另一半资料标成等规则。再换回新版时规则没变，证明不必重做，也要接着发布；
/// 核不过的只排一次，不占住流水线。
#[test]
fn plt_019_llm_006_documents_held_by_an_older_program_publish_again() {
    let case = mixed();
    case.pipeline();
    let done = || case.segment("graph")["done"].as_u64().unwrap();
    assert_eq!(done(), 2);
    let hold = |broken: bool| {
        write_tx(&case.p.session, |tx| {
            tx.execute(
                "UPDATE grf_doc_projection SET state='pending', reason='stale_input', attempts=0,
                        pending_input=CASE WHEN ?1 THEN
                          json_set(published_input,'$.task_id','01900000-0000-7000-8000-000000000001')
                          ELSE published_input END
                 WHERE published_ruleset<>(SELECT target_input FROM grf_projection_state)",
                &[i64::from(broken).into()],
            )?;
            tx.execute(
                "UPDATE grf_projection_state SET phase='pending', reason='stale_input',
                        pending_documents=1, published_documents=1",
                &[],
            )
        })
    };
    assert_eq!(hold(false), 1);
    assert_eq!(done(), 1);
    assert_eq!(case.segment("graph")["state"], "queued");
    case.pipeline();
    assert_eq!(done(), 2, "没有接着发布");

    // 登记的抽取任务对不上，复核时按现在的事实重新登记，照样发布。
    hold(true);
    case.pipeline();
    assert_eq!(done(), 2);

    // 抽取没做完的核不过，退回等待以后不再排队。
    write_tx(&case.p.session, |tx| {
        tx.execute(
            // xtask-allow(R1): 测试造抽取没做完的任务状态
            "UPDATE job_task SET generation=generation+1 WHERE kind='extract' AND subject_id=(
               SELECT document_id FROM grf_doc_projection
               WHERE published_ruleset<>(SELECT target_input FROM grf_projection_state))",
            &[],
        )
    });
    hold(false);
    case.pipeline();
    let generation = || {
        let read = |view: &crate::infra::db::Query<'_>| {
            view.query_i64("SELECT generation FROM grf_projection_state", &[])
        };
        case.p.session.db.read(read).unwrap()
    };
    let before = generation();
    for _ in 0..3 {
        case.run("pipeline.run", json!({}));
        assert_ne!(case.segment("graph")["state"], "queued");
    }
    assert_eq!(generation(), before, "核不过的反复排队");
}

/// 旧版程序留下的项目：证明只有不带词表的那一份，带词表抽取的资料已经移出队列。
#[test]
fn plt_019_llm_006_project_left_by_an_older_program_recovers_by_pipeline_alone() {
    let case = mixed();
    case.pipeline();
    let findings = || {
        let rows = case.run("finding.list", json!({}))["items"].clone();
        let brief = |row: &Value| (row["id"].clone(), row["type"].clone(), row["state"].clone());
        rows.as_array()
            .unwrap()
            .iter()
            .map(brief)
            .collect::<Vec<_>>()
    };
    let before = findings();
    write_tx(&case.p.session, |tx| {
        crate::modules::graph::rule_version::keep_automatic_only_for_test(tx)?;
        tx.execute(
            "UPDATE grf_doc_projection SET state='pending', reason='stale_input', attempts=0,
                    pending_input=published_input
             WHERE published_ruleset=(SELECT target_input FROM grf_projection_state)",
            &[],
        )?;
        tx.execute(
            "UPDATE grf_projection_state SET phase='pending', reason='stale_input',
                    pending_documents=1, published_documents=1,
                    target_input=(SELECT published_ruleset FROM grf_doc_projection WHERE state='current')",
            &[],
        )
    });
    case.show("旧版留下的样子");
    assert_eq!(case.facts().1, Some(false), "夹具的主证明须不带词表");
    case.pipeline();
    case.show("只跑流水线之后");
    assert_eq!(case.segment("graph")["done"], 2);
    assert_eq!(case.segment("risk")["done"], 2);
    assert_eq!(findings(), before);
}

/// 换规则再重抽，人工确认、驳回、合并的结果一起回来。
#[test]
fn plt_019_llm_006_reextraction_keeps_entity_decisions() {
    let case = mixed();
    for n in 3..=4 {
        case.add(n);
    }
    case.pipeline();
    let accounts: Vec<String> = case.run("entity.list", json!({"type": "account"}))["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["id"].as_str().unwrap().to_owned())
        .collect();
    let [confirmed, rejected, a, b] = accounts.as_slice() else {
        panic!("夹具须有四个账号：{accounts:?}");
    };
    case.run("entity.confirm", json!({"id": confirmed}));
    case.run("entity.reject", json!({"id": rejected}));
    case.run("entity.merge", json!({"a": a, "b": b}));
    case.pipeline();
    let decisions = || {
        let show = |id: &String| {
            let entity = case.run("entity.show", json!({"id": id}))["entity"].clone();
            (entity["id"].clone(), entity["state"].clone())
        };
        accounts.iter().map(show).collect::<Vec<_>>()
    };
    let before = decisions();
    assert_eq!(before[0].1, "confirmed");
    assert_eq!(before[1].1, "rejected");
    assert_eq!(before[2].0, before[3].0, "夹具须已合并");
    let first = case.run("extract.status", json!({}));
    assert_eq!(first["stale_reasons"]["rules_changed"], 0);
    case.run(
        "rule.disable",
        json!({"target": "clairmap.network/net.ipv4-private"}),
    );
    case.pipeline();
    assert_eq!(case.stale(), 4);
    case.run("extract.run", json!({"stale": true}));
    case.pipeline();
    assert_eq!(case.stale(), 0);
    assert_eq!(decisions(), before);
}

/// 词表读不出来时重抽一定失败，提示不叫人重抽，改说怎么办。
#[test]
fn plt_019_llm_006_reextract_hint_does_not_send_users_to_a_failing_command() {
    let case = mixed();
    case.pipeline();
    extract::set_dict_source_for_test(
        &case.p.session.db,
        "clairmap.model-dictionary.person",
        true,
        "这不是词表 [",
    )
    .unwrap();
    assert!(
        case.engine
            .run_command("extract.run", json!({"stale": true}))
            .is_err()
    );
    for name in [
        "pipeline.status",
        "pipeline.run",
        "finding.run",
        "finding.list",
    ] {
        case.engine.take_advice();
        case.run(name, json!({}));
        let advice = case.engine.take_advice();
        assert!(
            advice.iter().all(|row| row.code != "extract.reextract"),
            "{name}"
        );
        let row = advice
            .iter()
            .find(|row| row.code == "extract.model_dictionary_broken")
            .unwrap_or_else(|| panic!("{name} 没有说明"));
        assert!(row.message.contains("现在不能重抽"), "{}", row.message);
        assert!(!row.message.contains(PERSON));
    }
    let hint = case.run("pipeline.status", json!({}))["reextract"].clone();
    assert_eq!(hint["dictionary_unreadable"], true, "{hint}");
}

/// 10 万份资料的状态查询要用多久。资料是复制第一份的登记行造的，只供计数。
#[test]
#[ignore = "只取数用"]
fn plt_019_trace_status_time_for_100k_documents() {
    let case = mixed();
    case.pipeline();
    write_tx(&case.p.session, |tx| {
        let numbers =
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<100000)";
        for (table, id, columns, row) in [
            (
                // xtask-allow(R1): 测试成批造登记行，只供计数
                "ext_doc_state",
                "document_id",
                "document_id,parse_generation,extract_generation,ruleset_fp,canon_v,engine_version,\
                 mentions,suppressed,truncated,extracted_hlc,task_id",
                "ruleset_fp<>(SELECT target_input FROM grf_projection_state)",
            ),
            (
                "grf_doc_projection",
                "document_id",
                "document_id,published_input,state,published_generation,published_ruleset,\
                 published_extract_task",
                "published_ruleset<>(SELECT target_input FROM grf_projection_state)",
            ),
            (
                // xtask-allow(R1): 测试成批造登记行，只供计数
                "job_task",
                "subject_id",
                "task_id,kind,subject_id,generation,state,priority,attempts,created_hlc,updated_hlc,\
                 root_task_id",
                "kind='extract' AND state='done'",
            ),
        ] {
            let values = columns
                .split(',')
                .map(|name| match name {
                    name if name == id => "printf('doc_%032x',i)".to_owned(),
                    // xtask-allow(R1): 测试成批造登记行，只供计数
                    "task_id" if table == "job_task" => {
                        "printf('01900000-0000-7000-8000-%012x',i)".to_owned()
                    }
                    name => name.to_owned(),
                })
                .collect::<Vec<_>>()
                .join(",");
            let added = tx.execute(
                &format!(
                    "{numbers} INSERT INTO {table}({columns}) SELECT {values}
                     FROM n,(SELECT * FROM {table} WHERE {row} LIMIT 1)"
                ),
                &[],
            )?;
            assert_eq!(added, 100_000, "{table}");
        }
        tx.execute(
            "UPDATE grf_projection_state SET target_documents=target_documents+100000,
                    published_documents=published_documents+100000",
            &[],
        )
    });
    let measure = |label: &str| {
        let mut times = Vec::new();
        for _ in 0..6 {
            let started = std::time::Instant::now();
            let status = case.run("pipeline.status", json!({}));
            times.push(started.elapsed().as_millis());
            if times.len() == 1 {
                println!("{label}: {}", status["reextract"]);
            }
        }
        println!("{label}: 毫秒 {times:?}");
    };
    measure("都没用上词表");
    case.run(
        "rule.disable",
        json!({"target": "clairmap.network/net.ipv4-private"}),
    );
    measure("规则变过，证明没补");
    with_test_run_budget(Duration::from_secs(600), || {
        case.run("pipeline.run", json!({"segment": ["graph"]}))
    });
    measure("规则变过，证明补齐");
}

/// 有资料图谱放不下、又有资料等重抽时，两条说明各说各的：停住的风险只算到放不下的头上，不重复计。
#[test]
fn plt_019_reextract_and_unpublished_hints_do_not_claim_the_same_wait() {
    let case = Case::new();
    let first = case.add(1);
    case.add(2);
    case.pipeline();
    case.run(
        "rule.disable",
        json!({"target": "clairmap.network/net.ipv4-private"}),
    );
    case.pipeline();
    crate::modules::graph::stage_republication_budget_failure(&case.p.session, &first);
    for name in ["pipeline.status", "pipeline.run"] {
        case.engine.take_advice();
        let data = case.run(name, json!({}));
        assert_eq!(data["unpublished"]["total"], 1, "{name} {data}");
        assert_eq!(data["reextract"]["rules_changed"], 2, "{name} {data}");
        assert_eq!(data["reextract"]["waiting_risk"], 0, "{name} {data}");
        let advice = case.engine.take_advice();
        assert!(advice.iter().any(|row| row.code == "extract.reextract"));
    }
}

/// 重抽完这些资料，图谱一份也还没发布。`extract.run` 会顺手发布，所以分段跑。
fn reextract_only(case: &Case, docs: &[String]) {
    use crate::infra::jobs::{self, JobKind};
    write_tx(&case.p.session, |tx| {
        for doc in docs {
            jobs::enqueue_next(tx, JobKind::Extract, doc)?;
        }
        Ok::<_, crate::infra::db::SqlError>(())
    });
    while case.segment("extract")["pending"] != 0 {
        case.run("pipeline.run", json!({"segment": ["extract"]}));
    }
    assert_eq!(case.segment("graph")["pending"], docs.len());
}

/// 桌面反复取的几条命令，各编译了多少个查询。每条都用新的引擎，不沾上一次留下的语句。
/// `entity.stats` 不在内：它逐个核实这一页的实体，排在第一的是谁由随机编号定，在几份资料里都出现的就多查几次，和积压无关。
fn compiled_by_command(case: &Case) -> Vec<(&'static str, u64)> {
    let commands = [
        ("pipeline.status", json!({})),
        ("finding.stats", json!({})),
        ("finding.list", json!({"limit": 1})),
        ("extract.status", json!({})),
        ("project.stats", json!({})),
    ];
    commands
        .into_iter()
        .map(|(name, params)| {
            let engine = case.p.env.engine();
            let before = crate::infra::db::compiled_queries();
            with_test_read_budget(None, || command_ok(&engine, name, params));
            (name, crate::infra::db::compiled_queries() - before)
        })
        .collect()
}

// REQ: PLT-019、GRF-008
#[test]
fn plt_019_status_and_finding_reads_compile_the_same_number_of_queries_for_any_backlog() {
    let phases = |count: usize| {
        let case = Case::new();
        let docs: Vec<_> = (0..count).map(|n| case.add(n)).collect();
        case.run("extract.run", json!({}));
        case.pipeline();
        let done = compiled_by_command(&case);
        write_tx(
            &case.p.session,
            crate::modules::graph::rule_version::age_for_test,
        );
        case.run("finding.run", json!({"all": true}));
        let stale = compiled_by_command(&case);
        // 重抽以后全部资料都在等图谱发布。
        reextract_only(&case, &docs);
        let publishing = compiled_by_command(&case);
        while case.segment("graph")["pending"] != 0 {
            case.run("pipeline.run", json!({"segment": ["graph"]}));
        }
        assert_eq!(case.segment("risk")["pending"], count);
        let analysing = compiled_by_command(&case);
        [done, stale, publishing, analysing]
    };
    let (few, many) = (phases(3), phases(12));
    for (phase, (few, many)) in ["都做完", "等重抽", "等发布", "等风险"]
        .iter()
        .zip(few.iter().zip(&many))
    {
        assert_eq!(few, many, "{phase}：份数多了，编译的查询也多了");
    }
}

// REQ: PLT-019、GRF-008
#[test]
fn plt_019_backlog_checked_together_reports_the_same_status_for_every_document_state() {
    use crate::infra::jobs::{self, JobKind};
    use crate::modules::graph::maintenance;
    use crate::modules::ingest::{DocumentVisibility, visibility_fixture};
    let case = Case::new();
    let docs: Vec<_> = (0..12).map(|n| case.add(n)).collect();
    case.run("extract.run", json!({}));
    case.pipeline();
    write_tx(
        &case.p.session,
        crate::modules::graph::rule_version::age_for_test,
    );
    case.run("finding.run", json!({"all": true}));
    reextract_only(&case, &docs);
    crate::modules::graph::stage_republication_budget_failure(&case.p.session, &docs[7]);
    write_tx(&case.p.session, |tx| {
        jobs::enqueue_next(tx, JobKind::Extract, &docs[2])?;
        jobs::fail_latest_for_test(tx, JobKind::Extract, &docs[2])?;
        // 等口令、暂不支持、暂缓的，和正在重新解析的。
        for (doc, state) in [
            (3, "blocked"),
            (4, "unsupported"),
            (9, "held"),
            (8, "queued"),
        ] {
            jobs::enqueue_next(tx, JobKind::Parse, &docs[doc])?;
            tx.execute(
                // xtask-allow(R1): 测试造各种解析状态
                "UPDATE job_task SET state=?2 WHERE kind='parse' AND subject_id=?1 AND state='queued'",
                &[docs[doc].as_str().into(), state.into()],
            )?;
        }
        visibility_fixture(tx, &docs[5], DocumentVisibility::Deleted)?;
        visibility_fixture(tx, &docs[6], DocumentVisibility::History)?;
        let history = format!("grf_history_only_v1:{}", docs[10]);
        crate::infra::db::meta_set(tx, &history, "1").map(drop)
    });
    let read = || {
        ["pipeline.status", "finding.stats", "finding.list"].map(|name| {
            let engine = case.p.env.engine();
            with_test_read_budget(None, || command_ok(&engine, name, json!({})))
        })
    };
    let together = read();
    assert_eq!(together, maintenance::checking_one_by_one(read));
    let waiting = &segment(&together[0], "risk")["waiting"];
    assert!(
        waiting.as_array().is_some_and(|rows| !rows.is_empty()),
        "要有在等上游的才比得出来：{waiting}"
    );
}
