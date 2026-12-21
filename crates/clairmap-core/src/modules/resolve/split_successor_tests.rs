//! 5a 的两份独立资料各有一个文件属性姓名，按真实命令登记、确认、合并和拆分。

use clairmap_contracts::ir::BlockKind;
use serde_json::{Value, json};

use crate::Engine;
use crate::modules::{graph, ingest::test_support::TestProject};

fn ok(engine: &Engine, command: &str, args: Value) -> Value {
    let reply = crate::commands::with_test_read_budget(None, || engine.run_command(command, args))
        .unwrap_or_else(|error| panic!("{command}: {error}"));
    assert!(reply.error.is_none(), "{command}: {:?}", reply.error);
    reply.data
}

fn recompute(engine: &Engine) {
    ok(engine, "pipeline.run", json!({}));
    ok(engine, "finding.run", json!({"all":true}));
    ok(engine, "pipeline.run", json!({}));
}

fn register(project: &TestProject, engine: &Engine, authors: &[&str]) -> Vec<Person> {
    let documents: Vec<_> = authors
        .iter()
        .map(|author| {
            let note = ok(engine, "note.add", json!({"text":author,"no_parse":true}));
            let doc = note["document_id"].as_str().unwrap().to_owned();
            graph::stage_model_blocks(
                &project.session,
                &doc,
                1,
                false,
                &[(
                    None,
                    BlockKind::Metadata {
                        name: "author".into(),
                    },
                    author,
                )],
            );
            doc
        })
        .collect();
    recompute(engine);
    documents
        .into_iter()
        .map(|doc| {
            let listed = ok(
                engine,
                "mention.list",
                json!({"doc":doc,"entity_type":"person"}),
            );
            let mut mentions: Vec<_> = listed["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row["id"].as_str().unwrap().to_owned())
                .collect();
            mentions.sort();
            assert!(!mentions.is_empty());
            let created = ok(engine, "entity.create", json!({"mention":mentions[0]}));
            let id = created["basis_entity_ids"][0].as_str().unwrap().to_owned();
            ok(engine, "entity.confirm", json!({"id":id}));
            Person { id, mentions }
        })
        .collect()
}

struct Person {
    id: String,
    mentions: Vec<String>,
}

pub(crate) fn split_pair(project: &TestProject, engine: &Engine) -> (String, String, String) {
    let mut people = register(project, engine, &["林知遥", "周望舒"]);
    people.sort_by(|a, b| a.id.cmp(&b.id));
    let [a, b] = people.as_slice() else {
        panic!("两位人员")
    };
    let root = merge(engine, a, b, false);
    let successor = split(engine, &root, &b.mentions);
    (root, b.id.clone(), successor)
}

fn merge(engine: &Engine, a: &Person, b: &Person, cannot_link: bool) -> String {
    if cannot_link {
        ok(engine, "entity.cannot-link", json!({"a":a.id,"b":b.id}));
    }
    let merged = ok(engine, "entity.merge", json!({"a":a.id,"b":b.id}));
    assert_eq!(
        merged["warnings"],
        if cannot_link {
            json!(["cannot_link"])
        } else {
            json!([])
        },
    );
    ok(engine, "pipeline.run", json!({}));
    let root = merged["canonical_entity_ids"][0].as_str().unwrap();
    assert_eq!(root, a.id.as_str().min(&b.id));
    root.to_owned()
}

fn split(engine: &Engine, root: &str, mentions: &[String]) -> String {
    let result = ok(
        engine,
        "entity.split",
        json!({"id":root,"mention":mentions}),
    );
    assert_eq!(result["warnings"], json!([]));
    ok(engine, "pipeline.run", json!({}));
    result["basis_entity_ids"][1].as_str().unwrap().to_owned()
}

fn detail(engine: &Engine, id: &str) -> Value {
    ok(engine, "entity.show", json!({"id":id}))
}

fn expect_split(engine: &Engine, command: &str, args: Value, successors: &[String]) {
    let error = crate::commands::with_test_read_budget(None, || engine.run_command(command, args))
        .err()
        .unwrap_or_else(|| panic!("{command} 遇到拆出的旧编号应报 ENTITY_ID_SPLIT，实际成功"));
    let envelope = serde_json::to_value(error.info()).unwrap();
    assert_eq!(envelope["code"], "ENTITY_ID_SPLIT", "{command}");
    assert_eq!(
        envelope["advice"]["params"]["successor_entity_ids"],
        json!(successors),
        "{command}",
    );
}

fn reproduce_5a(cannot_link: bool) {
    let project = TestProject::new();
    let engine = project.env.engine();
    let mut people = register(&project, &engine, &["林知遥", "周望舒"]);
    people.sort_by(|a, b| a.id.cmp(&b.id));
    let [a, b] = people.as_slice() else {
        panic!("两位人员")
    };
    let root = merge(&engine, a, b, cannot_link);
    let successor = split(&engine, &root, &b.mentions);
    assert_eq!(detail(&engine, &a.id)["entity"]["state"], "confirmed");
    assert_eq!(detail(&engine, &successor)["entity"]["state"], "candidate");
    let shown = detail(&engine, &successor);
    assert_eq!(shown["evidence"][0]["mention_id"], b.mentions[0]);
    let old_show = crate::commands::with_test_read_budget(None, || {
        engine.run_command("entity.show", json!({"id":b.id}))
    });
    recompute(&engine);
    expect_split(
        &engine,
        "entity.reject",
        json!({"id":b.id}),
        std::slice::from_ref(&successor),
    );
    assert_eq!(
        serde_json::to_value(old_show.unwrap_err().info()).unwrap()["code"],
        "ENTITY_ID_SPLIT"
    );
    expect_split(
        &engine,
        "entity.show",
        json!({"id":b.id}),
        std::slice::from_ref(&successor),
    );
    recompute(&engine);
    assert_eq!(detail(&engine, &a.id)["entity"]["state"], "confirmed");
    assert_eq!(detail(&engine, &successor)["entity"]["state"], "candidate");
}

#[test]
fn ers_005_5a_split_old_id_with_cannot_link() {
    reproduce_5a(true);
}

#[test]
fn ers_005_5a_split_old_id_without_cannot_link() {
    reproduce_5a(false);
}

#[test]
fn ers_005_split_old_id_that_is_canonical_documents_current_behavior() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let mut people = register(&project, &engine, &["林知遥", "周望舒"]);
    people.sort_by(|a, b| a.id.cmp(&b.id));
    let [b, a] = people.as_slice() else {
        panic!("两位人员")
    };
    let root = merge(&engine, a, b, false);
    assert_eq!(root, b.id);
    let successor = split(&engine, &root, &b.mentions);
    let original = detail(&engine, &b.id);
    assert_eq!(original["entity"]["state"], "confirmed");
    assert_eq!(original["evidence"][0]["mention_id"], a.mentions[0]);
    let reject = ok(&engine, "entity.reject", json!({"id":b.id}));
    assert_eq!(reject["canonical_entity_ids"], json!([b.id]));
    recompute(&engine);
    assert_eq!(detail(&engine, &a.id)["entity"]["state"], "rejected");
    assert_eq!(detail(&engine, &successor)["entity"]["state"], "candidate");
}

#[test]
fn ers_005_split_old_id_rejects_all_writes_that_take_entity_ids() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let mut people = register(&project, &engine, &["林知遥", "周望舒", "顾景行"]);
    people[..2].sort_by(|a, b| a.id.cmp(&b.id));
    let [a, b, c] = people.as_slice() else {
        panic!("三位人员")
    };
    let alias = ok(
        &engine,
        "entity.alias-add",
        json!({"id":a.id,"mention":c.mentions[0]}),
    );
    let root = merge(&engine, a, b, false);
    assert_eq!(detail(&engine, &b.id)["entity"]["id"], a.id);
    let successor = split(&engine, &root, &b.mentions);

    for (command, args) in [
        ("entity.confirm", json!({"id":b.id})),
        ("entity.reject", json!({"id":b.id})),
        ("entity.merge", json!({"a":b.id,"b":c.id})),
        ("entity.merge", json!({"a":c.id,"b":b.id})),
        ("entity.cannot-link", json!({"a":b.id,"b":c.id})),
        ("entity.cannot-link", json!({"a":c.id,"b":b.id})),
        ("entity.split", json!({"id":b.id,"mention":a.mentions})),
        (
            "entity.alias-add",
            json!({"id":b.id,"mention":c.mentions[0]}),
        ),
        (
            "entity.alias-remove",
            json!({"id":b.id,"alias":alias["alias_id"]}),
        ),
    ] {
        expect_split(&engine, command, args, std::slice::from_ref(&successor));
        assert_eq!(
            detail(&engine, &a.id)["entity"]["state"],
            "confirmed",
            "{command}"
        );
    }
    assert_eq!(detail(&engine, &successor)["entity"]["state"], "candidate");
}

#[test]
fn ers_005_split_old_id_keeps_partial_support_and_reports_both_destinations_when_empty() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let documents: Vec<_> = ["198.51.100.42", "198.51.100.77"]
        .into_iter()
        .map(|ip| {
            ["甲资料", "乙资料"].map(|label| {
                let text = format!("{label}：节点 {ip}");
                let note = ok(&engine, "note.add", json!({"text":text,"no_parse":true}));
                let doc = note["document_id"].as_str().unwrap();
                graph::stage_paragraphs(&project.session, doc, 1, false, &[&text]);
                doc.to_owned()
            })
        })
        .collect();
    recompute(&engine);
    let mut people: Vec<_> = documents
        .into_iter()
        .map(|[first, second]| {
            let listed = ok(&engine, "entity.list", json!({"doc":first,"type":"ip"}));
            let id = listed["items"][0]["id"].as_str().unwrap().to_owned();
            let mentions = [first, second]
                .into_iter()
                .map(|doc| {
                    let found = ok(
                        &engine,
                        "mention.list",
                        json!({"doc":doc,"entity_type":"ip"}),
                    );
                    found["items"][0]["id"].as_str().unwrap().to_owned()
                })
                .collect();
            ok(&engine, "entity.confirm", json!({"id":id}));
            Person { id, mentions }
        })
        .collect();
    people.sort_by(|a, b| a.id.cmp(&b.id));
    let [a, b] = people.as_slice() else {
        panic!("两类 IP")
    };
    let root = merge(&engine, a, b, false);
    let first = split(&engine, &root, &b.mentions[..1]);
    assert_eq!(detail(&engine, &b.id)["entity"]["id"], a.id);
    ok(&engine, "entity.confirm", json!({"id":b.id}));
    let second = split(&engine, &root, &b.mentions[1..]);
    let mut successors = vec![first, second];
    successors.sort();
    expect_split(&engine, "entity.show", json!({"id":b.id}), &successors);
    expect_split(&engine, "entity.reject", json!({"id":b.id}), &successors);
    assert_eq!(detail(&engine, &a.id)["entity"]["state"], "confirmed");
}

#[test]
fn ers_005_resplit_rejects_reads_and_writes_using_the_intermediate_id() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let mut people = register(&project, &engine, &["林知遥", "周望舒"]);
    people.sort_by(|a, b| a.id.cmp(&b.id));
    let [a, b] = people.as_slice() else {
        panic!("两位人员")
    };
    let root = merge(&engine, a, b, false);
    let intermediate = split(&engine, &root, &b.mentions);
    assert!(a.id < intermediate);
    ok(&engine, "entity.merge", json!({"a":a.id,"b":intermediate}));
    assert_eq!(detail(&engine, &intermediate)["entity"]["id"], a.id);
    let successor = split(&engine, &root, &b.mentions);
    // 在断言前执行两条命令，使基线同时覆盖读与写。
    let show = crate::commands::with_test_read_budget(None, || {
        engine.run_command("entity.show", json!({"id":intermediate}))
    });
    let reject = engine.run_command("entity.reject", json!({"id":intermediate}));
    let codes = [&show, &reject].map(|r| r.as_ref().err().map(|e| e.code));
    assert_eq!(
        codes,
        [Some(clairmap_contracts::cli::ErrorCode::EntityIdSplit); 2]
    );
    for error in [show.unwrap_err(), reject.unwrap_err()] {
        assert_eq!(
            error.advice.unwrap().params["successor_entity_ids"],
            json!([successor])
        );
    }
    expect_split(
        &engine,
        "entity.show",
        json!({"id":b.id}),
        std::slice::from_ref(&successor),
    );
    assert_eq!(detail(&engine, &a.id)["entity"]["state"], "confirmed");
}

#[test]
fn ers_005_resplit_keeps_intermediate_id_until_its_last_support_moves() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let mut people = register(&project, &engine, &["林知遥", "周望舒", "赵明川"]);
    people.sort_by(|a, b| a.id.cmp(&b.id));
    let [a, b, c] = people.as_slice() else {
        panic!("三位人员")
    };
    merge(&engine, b, c, false);
    let root = merge(&engine, a, b, false);
    let mut mentions = b.mentions.clone();
    mentions.extend(c.mentions.iter().cloned());
    let intermediate = split(&engine, &root, &mentions);
    ok(&engine, "entity.merge", json!({"a":a.id,"b":intermediate}));

    let first = split(&engine, &root, &b.mentions);
    assert_eq!(detail(&engine, &intermediate)["entity"]["id"], a.id);
    ok(&engine, "entity.confirm", json!({"id":intermediate}));

    let second = split(&engine, &root, &c.mentions);
    let mut successors = [first, second];
    successors.sort();
    expect_split(
        &engine,
        "entity.show",
        json!({"id":intermediate}),
        &successors,
    );
    expect_split(
        &engine,
        "entity.reject",
        json!({"id":intermediate}),
        &successors,
    );
    assert_eq!(detail(&engine, &a.id)["entity"]["state"], "confirmed");
}

#[test]
fn ers_005_finding_export_refuses_split_id_before_creating_file() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let mut people = register(&project, &engine, &["林知遥", "周望舒"]);
    people.sort_by(|a, b| a.id.cmp(&b.id));
    let [a, b] = people.as_slice() else {
        panic!("两位人员")
    };
    let root = merge(&engine, a, b, false);
    let successor = split(&engine, &root, &b.mentions);
    let output = tempfile::tempdir().unwrap();
    let path = output.path().join("findings.json");
    let gui = project
        .env
        .engine()
        .with_via(clairmap_contracts::audit::Via::Gui);
    expect_split(
        &gui,
        "finding.export",
        json!({
            "entity":b.id,"format":"json","without_values":true,"out":path,
        }),
        std::slice::from_ref(&successor),
    );
    assert!(!path.exists());
    ok(
        &engine,
        "finding.export",
        json!({
            "entity":successor,"format":"json","without_values":true,"out":path,
        }),
    );
    assert!(path.is_file());
}
