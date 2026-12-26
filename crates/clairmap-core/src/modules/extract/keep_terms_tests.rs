//! 重抽不能因为当时没有可用的模型，就退役模型词表认出的提及。

use clairmap_contracts::audit::Via;
use clairmap_contracts::cli::ErrorCode;
use clairmap_contracts::extract_cmd::ExtractTrigger;
use clairmap_contracts::ontology::EntityType;
use serde_json::{Value, json};

use super::{
    ExtractRequest, ExtractScope, RulesetOptions, active_ruleset_with_options,
    collect_model_dictionary_fixture, run_extract_committing, set_dict_source_for_test,
};
use crate::Engine;
use crate::infra::db::hex_lower;
use crate::modules::graph::stage_paragraphs;
use crate::modules::ingest::test_support::{TestProject, write_tx};

/// 只有词表认得出的虚构人名：正文里没有其他规则能用的线索。
const PERSON: &str = "程予安";
const PEOPLE_DICT: &str = "clairmap.model-dictionary.person";

/// 让项目没有可用模型的一步操作。
type Change = fn(&Case);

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

    /// 配了本地模型、收了一个人名、并按词表抽过的一份资料。
    fn collected() -> (Self, String) {
        let case = Self::new();
        case.configure(json!({"tier": "2C"}));
        let doc = case.add(1);
        case.collect(&doc);
        case.run("extract.run", json!({}));
        assert_eq!(case.people(&doc), 1, "夹具须由词表认出人名");
        (case, doc)
    }

    fn run(&self, name: &str, params: Value) -> Value {
        let reply = self
            .engine
            .run_command(name, params)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert!(reply.error.is_none(), "{name}");
        reply.data
    }

    /// 登记一个连不上的虚构模型配置，不发出任何请求。
    fn configure(&self, extra: Value) {
        let mut params = json!({
            "name": "local-map", "protocol": "openai", "base_url": "http://127.0.0.1:1/v1",
            "model": "fixture", "kind": "local",
        });
        let fields = params.as_object_mut().unwrap();
        fields.extend(extra.as_object().unwrap().clone());
        self.run("llm.config-add", params);
    }

    fn remove_model(&self) {
        self.run(
            "llm.config-remove",
            json!({"name": "local-map", "yes": true}),
        );
    }

    fn add(&self, n: usize) -> String {
        self.add_note(n).0
    }

    /// 返回文档 ID 与笔记 ID。
    fn add_note(&self, n: usize) -> (String, Value) {
        let body = format!("第 {n} 份虚构记录。登记人{PERSON}");
        let added = self.run("note.add", json!({"text": body, "no_parse": true}));
        let doc = added["document_id"].as_str().unwrap().to_owned();
        stage_paragraphs(&self.p.session, &doc, 1, false, &[&body]);
        (doc, added["note_id"].clone())
    }

    fn collect(&self, doc: &str) {
        let added = write_tx(&self.p.session, |tx| {
            collect_model_dictionary_fixture(tx, doc, [(EntityType::Person, PERSON)])
        });
        assert_eq!(added, 1);
    }

    fn people(&self, doc: &str) -> usize {
        self.run("mention.list", json!({"doc": doc, "entity_type": "person"}))["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["raw"] == PERSON)
            .count()
    }

    fn status(&self) -> Value {
        self.run("extract.status", json!({}))
    }

    fn stale(&self) -> u64 {
        self.status()["documents_stale"].as_u64().unwrap()
    }

    fn fingerprint(&self, model_dictionary: bool) -> String {
        let options = RulesetOptions {
            model_dictionary,
            ..RulesetOptions::default()
        };
        self.p
            .runtime
            .global
            .read(|global| {
                Ok(self.p.session.db.read(|project| {
                    let active = active_ruleset_with_options(global, Some(project), options)?;
                    Ok(hex_lower(&active.ruleset.fingerprint()))
                }))
            })
            .unwrap()
            .unwrap()
    }

    /// 不带词表抽取，与自动抽取的选项相同。
    fn extract_plain(&self, scope: ExtractScope) -> Value {
        let summary = run_extract_committing(
            &self.p.session,
            &self.p.runtime.global,
            &ExtractRequest {
                trigger: ExtractTrigger::Manual,
                scope,
                threads: 1,
                doc_timeout: std::time::Duration::from_secs(60),
                max_mentions: 1000,
                interrupt: None,
                yara_max_mb: 16,
                sandbox: None,
            },
            None,
            Some(&crate::modules::graph::invalidate_document),
        )
        .unwrap();
        serde_json::to_value(summary).unwrap()
    }
}

/// 五种没有可用模型的情形。两种由配置命令造不出来：配置没有停用开关，本地配置最低 1 档就能分类。
/// 4 档只有在线配置能手工设，本地与自托管会被拒。
#[test]
fn llm_006_reextract_keeps_dictionary_people_without_a_usable_model() {
    let changes: [(&str, Change); 5] = [
        ("删掉配置", |case| case.remove_model()),
        ("只剩在线配置", |case| {
            case.remove_model();
            case.configure(json!({"kind": "online"}));
        }),
        ("没测过档位", |case| {
            case.remove_model();
            case.configure(json!({}));
        }),
        ("改了配置没重测", |case| {
            case.configure(json!({"model": "fixture-2", "replace": true}));
        }),
        ("手工设 4 档", |case| {
            case.configure(json!({"kind": "online", "tier": 4, "replace": true}));
        }),
    ];
    for (name, change) in changes {
        let (case, doc) = Case::collected();
        change(&case);
        assert_eq!(case.stale(), 0, "{name}：带词表抽好的不该叫人重抽");
        let run = case.run("extract.run", json!({"stale": true}));
        assert_eq!(run["documents"], 0, "{name}");
        assert_eq!(case.people(&doc), 1, "{name}：--stale 丢了人名");
        let run = case.run("extract.run", json!({"all": true}));
        assert_eq!(run["documents"], 1, "{name}");
        assert_eq!(run["mentions_retired"], 0, "{name}");
        assert_eq!(case.people(&doc), 1, "{name}：--all 丢了人名");
    }
}

/// 没有词条时带不带词表都是同一个指纹，旧项目换版后不会被要求重抽。
#[test]
fn llm_006_empty_dictionary_layer_keeps_the_plain_fingerprint() {
    let case = Case::new();
    let plain = case.fingerprint(false);
    assert_eq!(case.fingerprint(true), plain, "从没收过词");
    let (doc, note) = case.add_note(1);
    case.extract_plain(ExtractScope::Queued);
    let status = case.status();
    assert_eq!(status["ruleset"], plain);
    assert_eq!(status["documents_stale"], 0);
    assert!(status.get("stale_reasons").is_none());

    case.collect(&doc);
    assert_ne!(case.fingerprint(true), plain);
    case.run("note.delete", json!({"note": note, "yes": true}));
    assert_eq!(case.fingerprint(true), plain, "词条全部停用");

    let doc = case.add(2);
    case.collect(&doc);
    assert_ne!(case.fingerprint(true), plain);
    case.run("llm.dictionary-revoke", json!({"yes": true}));
    assert_eq!(case.fingerprint(true), plain, "整层撤销");
    assert_eq!(case.fingerprint(false), plain);
}

/// 旧版已经丢掉的，不配模型重抽一次就能重新认出。撤销过的词表不会因此复活。
#[test]
fn llm_006_stale_run_finds_lost_people_again_but_respects_revocation() {
    let (case, doc) = Case::collected();
    case.remove_model();
    case.extract_plain(ExtractScope::Document(doc.clone()));
    assert_eq!(case.people(&doc), 0, "夹具须先丢掉人名");
    let run = case.run("extract.run", json!({"stale": true}));
    assert_eq!(run["documents"], 1);
    assert_eq!(
        run["stale_reasons"],
        json!({"rules_changed": 0, "missing_model_terms": 1})
    );
    assert_eq!(case.people(&doc), 1);

    case.run("llm.dictionary-revoke", json!({"yes": true}));
    assert_eq!(case.stale(), 1);
    case.run("extract.run", json!({"stale": true}));
    assert_eq!(case.people(&doc), 0, "撤销之后照旧退役");
}

#[test]
fn llm_006_status_separates_changed_rules_from_missing_terms() {
    let (case, _) = Case::collected();
    case.add(2);
    case.extract_plain(ExtractScope::Queued);
    let status = case.status();
    assert_eq!(status["documents_stale"], 1);
    assert_eq!(
        status["stale_reasons"],
        json!({"rules_changed": 0, "missing_model_terms": 1})
    );

    // 换规则后再自动抽一份：前两份是规则变了，新的一份只是没用上词表。
    super::import_dict(
        &case.p.runtime.global,
        Via::Cli,
        r#"
format_version = 1
id = "example.keep-terms"
name = "换规则夹具"
version = "1.0.0"
kind = "keywords"
produces = "department"
[[entries]]
key = "虚构部门甲"
"#,
        false,
    )
    .unwrap();
    case.add(3);
    case.extract_plain(ExtractScope::Queued);
    let expected = json!({"rules_changed": 2, "missing_model_terms": 1});
    let status = case.status();
    assert_eq!(status["documents_stale"], 3);
    assert_eq!(status["stale_reasons"], expected);
    let run = case.run("extract.run", json!({"stale": true}));
    assert_eq!(run["documents"], 3);
    assert_eq!(run["stale_reasons"], expected);
    let status = case.status();
    assert_eq!(status["documents_stale"], 0);
    assert!(status.get("stale_reasons").is_none());
}

/// 词表读不出来时停下，不按没有词表重抽，也不让新收的词盖掉它。
#[test]
fn llm_006_unreadable_dictionary_stops_reextraction_and_keeps_results() {
    let (case, doc) = Case::collected();
    set_dict_source_for_test(&case.p.session.db, PEOPLE_DICT, true, "这不是词表 [").unwrap();
    for (command, params) in [
        ("extract.run", json!({"stale": true})),
        ("extract.run", json!({"all": true})),
        ("extract.run", json!({"doc": doc})),
        ("extract.status", json!({})),
        ("llm.run", json!({"all": true})),
        ("llm.queue-resume", json!({})),
    ] {
        let error = case
            .engine
            .run_command(command, params.clone())
            .expect_err("词表读不出来应停下");
        assert_eq!(error.code, ErrorCode::Integrity, "{command} {params}");
        assert!(error.message.contains("模型词表读不出来"), "{command}");
        assert!(!error.message.contains(PERSON));
        assert_eq!(case.people(&doc), 1, "{command} {params}");
    }
    // 测试环境另有错误级的发现，命令整体算失败，报告照样有。
    let report = case.engine.run_command("doctor", Value::Null).unwrap().data;
    let found = report["findings"].as_array().unwrap().iter();
    let broken = found.filter(|row| {
        row["code"] == "RULE_PACK_INVALID" && row["message"].as_str().unwrap().contains("模型词表")
    });
    assert_eq!(broken.count(), 1, "{report}");

    // 自动抽取本来就不读词表，新资料照常。
    let next = case.add(2);
    let second_extract = case.extract_plain(ExtractScope::Queued);
    assert_eq!(second_extract["failed"], 0, "{second_extract}");
    assert_eq!(case.people(&next), 0);
    // 状态照样看得到，新资料照样进图谱。
    case.run("pipeline.status", json!({}));
    // 要装配规则集，机器忙时一次运行可能做不完。
    let mut graph = Value::Null;
    for _ in 0..20 {
        case.run("pipeline.run", json!({"segment": ["graph"]}));
        let status = case.run("pipeline.status", json!({}));
        let mut rows = status["segments"].as_array().unwrap().iter();
        graph = rows.find(|row| row["segment"] == "graph").unwrap().clone();
        if graph["state"] != "queued" {
            break;
        }
    }
    assert!(
        case.p
            .session
            .db
            .read(|view| crate::modules::graph::published_generation(view, &next))
            .unwrap()
            .is_some(),
        "第二份没有发布：{graph}"
    );
    assert_eq!(graph["total"], 2, "{graph}");
    assert!(graph["done"].as_u64().unwrap() >= 1, "{graph}");
    assert_eq!(graph["pending"], 0, "{graph}");
    // 整层撤销是出路。
    case.run("llm.dictionary-revoke", json!({"yes": true}));
    case.run("extract.run", json!({"stale": true}));
    assert_eq!(case.stale(), 0);
}
