//! 5a 的两份独立资料各有一个文件属性姓名，按真实命令登记、确认、合并和拆分。

use clairmap_contracts::ir::BlockKind;
use serde_json::{Value, json};

use crate::Engine;
use crate::modules::{graph, ingest::test_support::TestProject};

mod new_id;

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
        .map(|doc| register_document(engine, &doc))
        .collect()
}

fn register_document(engine: &Engine, doc: &str) -> Person {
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
}

struct Person {
    id: String,
    mentions: Vec<String>,
}

pub(crate) fn split_pair(
    project: &TestProject,
    engine: &Engine,
    smaller: bool,
) -> (String, String, String) {
    let mut people = register(project, engine, &["林知遥", "周望舒"]);
    people.sort_by(|a, b| a.id.cmp(&b.id));
    let [a, b] = people.as_slice() else {
        panic!("两位人员")
    };
    let root = merge(engine, a, b, false);
    let moved = if smaller { a } else { b };
    let successor = split(engine, &root, &moved.mentions);
    (root, moved.id.clone(), successor)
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
fn ers_005_split_old_id_that_is_canonical_warns_on_read_and_refuses_writes() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let mut people = register(&project, &engine, &["林知遥", "周望舒", "顾景行"]);
    people[..2].sort_by(|a, b| a.id.cmp(&b.id));
    let [b, a, other] = people.as_slice() else {
        panic!("三位人员")
    };
    let root = merge(&engine, a, b, false);
    assert_eq!(root, b.id);
    let alias = ok(
        &engine,
        "entity.alias-add",
        json!({"id":root,"mention":other.mentions[0]}),
    );
    let successor = split(&engine, &root, &b.mentions);
    let original = detail(&engine, &b.id);
    let notices = engine.take_notices();
    assert_eq!(original["entity"]["id"], root);
    assert_eq!(original["entity"]["state"], "confirmed");
    assert_eq!(original["evidence"][0]["mention_id"], a.mentions[0]);
    let out = tempfile::tempdir().unwrap();
    let path = out.path().join("findings.json");
    let conversation = ok(&engine, "qa.create", json!({}));
    let commands = [
        ("entity.reject", json!({"id":b.id})),
        ("entity.confirm", json!({"id":b.id})),
        (
            "finding.export",
            json!({"entity":b.id,"format":"json","out":path,"without_values":true}),
        ),
        (
            "qa.ask",
            json!({"about":{"type":"entity","id":b.id},"question":"虚构验收问题",
            "conversation_id":conversation["conversation_id"]}),
        ),
    ];
    let expected_codes = commands
        .each_ref()
        .map(|(name, _)| (*name, Some(json!("ENTITY_ID_SPLIT"))));
    let results = commands.map(|(name, args)| {
        let error = engine
            .run_command(name, args)
            .err()
            .map(|error| error.info());
        (name, error)
    });
    let codes = results.each_ref().map(|(name, error)| {
        (
            *name,
            error
                .as_ref()
                .map(|e| serde_json::to_value(e.code).unwrap()),
        )
    });
    assert_eq!(codes, expected_codes);

    let mut destinations = [root.as_str(), successor.as_str()];
    destinations.sort();
    for (_, error) in results {
        let error = error.unwrap();
        assert_eq!(
            error.advice.unwrap().params["successor_entity_ids"],
            json!(destinations)
        );
    }
    assert!(!path.exists());
    let notice = format!("编号 {root} 在拆分时换了指向，原先那一方现在是 {successor}。");
    assert!(notices.iter().any(|message| message.contains(&notice)));
    for (command, args) in [
        ("graph.neighbors", json!({"entity":[root]})),
        ("relation.list", json!({"entity":root})),
        ("finding.list", json!({"entity":root})),
        ("finding.stats", json!({"entity":root})),
        ("finding.marks", json!({"entity":[root]})),
    ] {
        ok(&engine, command, args);
        assert!(
            engine
                .take_notices()
                .iter()
                .any(|message| message.contains(&notice)),
            "{command}"
        );
    }
    for (name, args) in [
        ("entity.merge", json!({"a":root,"b":other.id})),
        ("entity.merge", json!({"a":other.id,"b":root})),
        ("entity.cannot-link", json!({"a":root,"b":other.id})),
        ("entity.cannot-link", json!({"a":other.id,"b":root})),
        ("entity.split", json!({"id":root,"mention":a.mentions})),
        (
            "entity.alias-add",
            json!({"id":root,"mention":a.mentions[0]}),
        ),
        (
            "entity.alias-remove",
            json!({"id":root,"alias":alias["alias_id"]}),
        ),
    ] {
        let expected = destinations.map(str::to_owned);
        expect_split(&engine, name, args, &expected);
    }
    assert_eq!(detail(&engine, &a.id)["entity"]["state"], "confirmed");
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

fn ip_people(project: &TestProject, engine: &Engine) -> [Person; 2] {
    let documents: Vec<_> = ["198.51.100.42", "198.51.100.77"]
        .into_iter()
        .map(|ip| {
            ["甲资料", "乙资料"].map(|label| {
                let text = format!("{label}：节点 {ip}");
                let note = ok(engine, "note.add", json!({"text":text,"no_parse":true}));
                let doc = note["document_id"].as_str().unwrap();
                graph::stage_paragraphs(&project.session, doc, 1, false, &[&text]);
                doc.to_owned()
            })
        })
        .collect();
    recompute(engine);
    let mut people: Vec<_> = documents
        .into_iter()
        .map(|[first, second]| {
            let listed = ok(engine, "entity.list", json!({"doc":first,"type":"ip"}));
            let id = listed["items"][0]["id"].as_str().unwrap().to_owned();
            let mentions = [first, second]
                .into_iter()
                .map(|doc| {
                    let found = ok(
                        engine,
                        "mention.list",
                        json!({"doc":doc,"entity_type":"ip"}),
                    );
                    found["items"][0]["id"].as_str().unwrap().to_owned()
                })
                .collect();
            ok(engine, "entity.confirm", json!({"id":id}));
            Person { id, mentions }
        })
        .collect();
    people.sort_by(|a, b| a.id.cmp(&b.id));
    let Ok(people) = people.try_into() else {
        panic!("两类 IP")
    };
    people
}

#[test]
fn ers_005_split_old_id_keeps_partial_support_and_reports_both_destinations_when_empty() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let [a, b] = ip_people(&project, &engine);
    let root = merge(&engine, &a, &b, false);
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
fn ers_005_split_canonical_id_with_same_value_on_both_sides_stays_writable() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let [a, b] = ip_people(&project, &engine);
    let root = merge(&engine, &a, &b, false);
    let successor = split(&engine, &root, &a.mentions[..1]);
    assert_eq!(detail(&engine, &root)["entity"]["id"], root);
    assert_eq!(
        detail(&engine, &successor)["evidence"][0]["mention_id"],
        a.mentions[0]
    );
    assert!(
        engine
            .take_notices()
            .iter()
            .any(|notice| notice.contains(&root) && notice.contains("拆出过 1 条"))
    );
    ok(&engine, "entity.reject", json!({"id":root}));
    assert_eq!(detail(&engine, &root)["entity"]["state"], "rejected");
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
    ok(
        &engine,
        "entity.merge",
        json!({"a":a.id,"b":intermediate,"current":true}),
    );
    assert_eq!(detail(&engine, &intermediate)["entity"]["id"], a.id);
    let successor = split(&engine, &root, &b.mentions);
    // 在断言前执行两条命令，使基线同时覆盖读与写。
    let show = crate::commands::with_test_read_budget(None, || {
        engine.run_command("entity.show", json!({"id":intermediate}))
    });
    let reject = engine.run_command("entity.reject", json!({"id":intermediate}));
    let codes = [&show, &reject].map(|r| {
        r.as_ref()
            .err()
            .map(|e| serde_json::to_value(e.code).unwrap())
    });
    assert_eq!(codes, [(); 2].map(|_| Some(json!("ENTITY_ID_SPLIT"))));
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
    ok(
        &engine,
        "entity.merge",
        json!({"a":a.id,"b":intermediate,"current":true}),
    );

    let first = split(&engine, &root, &b.mentions);
    assert_eq!(detail(&engine, &intermediate)["entity"]["id"], a.id);
    ok(
        &engine,
        "entity.confirm",
        json!({"id":intermediate,"current":true}),
    );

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
    let mut people = register(&project, &engine, &["林知遥", "周望舒", "赵明川"]);
    people.sort_by(|a, b| a.id.cmp(&b.id));
    let [a, b, c] = people.as_slice() else {
        panic!("三位人员")
    };
    merge(&engine, b, c, false);
    let root = merge(&engine, a, b, false);
    let mut mentions = b.mentions.clone();
    mentions.extend(c.mentions.iter().cloned());
    let successor = split(&engine, &root, &mentions);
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
    let args = json!({"entity":successor,"format":"json","without_values":true,"out":path});
    ok(&engine, "finding.export", args);
    assert!(path.is_file());

    // 新编号的支持又被拆走一部分，去向存疑，导出须回传凭据。
    split(&engine, &successor, &b.mentions);
    let path = output.path().join("confirmed.json");
    let mut args = json!({"entity":successor,"format":"json","without_values":true,"out":path});
    let blocked = engine
        .run_command("finding.export", args.clone())
        .unwrap_err();
    args["current"] = json!(true);
    args["current_confirmation"] = blocked.advice.unwrap().params["current_confirmation"].clone();
    ok(&engine, "finding.export", args);
    assert!(path.is_file());
}

fn ip_note(project: &TestProject, engine: &Engine, label: &str, ip: &str) -> (Person, Value) {
    let text = format!("{label} 节点 {ip}");
    let note = ok(engine, "note.add", json!({"text":text,"no_parse":true}));
    let doc = note["document_id"].as_str().unwrap();
    graph::stage_paragraphs(&project.session, doc, 1, false, &[&text]);
    recompute(engine);
    let id = ok(engine, "entity.list", json!({"doc":doc,"type":"ip"}))["items"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let mention = ok(
        engine,
        "mention.list",
        json!({"doc":doc,"entity_type":"ip"}),
    )["items"][0]["id"]
        .as_str()
        .unwrap()
        .to_owned();
    (
        Person {
            id,
            mentions: vec![mention],
        },
        note,
    )
}

fn ip_pair(project: &TestProject, engine: &Engine) -> [(Person, Value, &'static str); 2] {
    let mut pair = ["198.51.100.42", "198.51.100.77"].map(|ip| {
        let (person, note) = ip_note(project, engine, "首份资料", ip);
        ok(engine, "entity.confirm", json!({"id":person.id}));
        (person, note, ip)
    });
    pair.sort_by(|a, b| a.0.id.cmp(&b.0.id));
    pair
}

fn revise_without_ip(engine: &Engine, note: &Value, project: Option<&TestProject>) {
    let history = ok(engine, "note.history", json!({"note":note["note_id"]}));
    let text = "本次修订移除节点信息";
    let edited = ok(
        engine,
        "note.edit",
        json!({"note":note["note_id"],"base_version":history["versions"][0]["version_id"],
        "text":text,"no_parse":true}),
    );
    if let Some(project) = project {
        let doc = edited["document_id"].as_str().unwrap();
        graph::stage_paragraphs(&project.session, doc, 1, false, &[text]);
    }
    recompute(engine);
}

/// 两个 IP 合并后拆出一个，返回它的新编号。
pub(crate) fn split_ip_pair(project: &TestProject, engine: &Engine, smaller: bool) -> String {
    let [(a, _, _), (b, _, _)] = ip_pair(project, engine);
    let root = merge(engine, &a, &b, false);
    let moved = if smaller { a } else { b };
    let new = split(engine, &root, &moved.mentions);
    recompute(engine);
    new
}

pub(crate) fn split_pair_losing_successor(
    project: &TestProject,
    engine: &Engine,
    publish_replacement: bool,
) -> (String, String) {
    let [(a, _, _), (b, old_note, _)] = ip_pair(project, engine);
    let root = merge(engine, &a, &b, false);
    split(engine, &root, &b.mentions);
    revise_without_ip(engine, &old_note, publish_replacement.then_some(project));
    (root, b.id)
}

#[test]
fn ers_005_export_renews_expired_desktop_confirmation_without_creating_file() {
    use clairmap_contracts::{audit::Via, cli::ErrorCode};

    let project = TestProject::new();
    let engine = project.env.engine().with_via(Via::Gui);
    let (current, old_id) = split_pair_losing_successor(&project, &engine, false);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("findings.json");
    let mut args = json!({"entity":old_id,"out":path,"format":"json","without_values":true});
    crate::commands::expire_next_confirmation_for_test();
    let first = engine
        .run_command("finding.export", args.clone())
        .unwrap_err();
    assert_eq!(first.code, ErrorCode::EntityIdSplit);
    let stale = first.advice.unwrap().params["current_confirmation"].clone();
    args["current"] = json!(true);
    args["current_confirmation"] = stale.clone();
    let expired = engine
        .run_command("finding.export", args.clone())
        .unwrap_err();
    assert_eq!(expired.code, ErrorCode::Conflict);
    assert_eq!(expired.message, "确认已过期，请重新确认");
    let params = expired.advice.unwrap().params;
    assert_eq!(params["confirmation_reason"], "expired");
    assert_eq!(params["current_entity_id"], current);
    assert!(!path.exists());
    assert!(params["current_confirmation"].is_string());
    assert!(params["current_confirmation"] != stale);
    args["current_confirmation"] = params["current_confirmation"].clone();
    ok(&engine, "finding.export", args);
    assert!(path.is_file());
}

#[test]
fn ers_005_split_history_blocks_old_id_after_successor_loses_support() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let (root, old_id) = split_pair_losing_successor(&project, &engine, false);
    let shown = engine.run_command("entity.show", json!({"id":old_id}));
    let notices = engine.take_notices();
    let rejected = engine.run_command("entity.reject", json!({"id":old_id}));
    assert_eq!(
        rejected.err().map(|error| error.code),
        Some(clairmap_contracts::cli::ErrorCode::EntityIdSplit)
    );
    assert!(shown.is_ok());
    assert!(
        notices
            .iter()
            .any(|notice| notice.contains(&old_id) && notice.contains("去向无法确认"))
    );
    assert_eq!(detail(&engine, &root)["entity"]["state"], "confirmed");

    let out = tempfile::tempdir().unwrap();
    let path = out.path().join("findings.json");
    let args = json!({"entity":old_id,"out":path,"format":"json","without_values":true});
    let error = engine
        .run_command("finding.export", args.clone())
        .unwrap_err();
    let params = error.advice.unwrap().params;
    assert_eq!(params["current_entity_id"], root);
    assert_eq!(params["can_confirm_current"], true);
    assert_eq!(params["successor_entity_ids"], json!([root]));
    assert!(params["current_confirmation_deadline_ms"].as_u64().unwrap() >= 299_999);
    assert!(!path.exists());
    let mut confirmed = args;
    confirmed["current"] = json!(true);
    confirmed["current_confirmation"] = params["current_confirmation"].clone();
    ok(&engine, "finding.export", confirmed);
    assert!(path.is_file());
    ok(
        &engine,
        "entity.reject",
        json!({"id":old_id,"current":true}),
    );
    assert_eq!(detail(&engine, &root)["entity"]["state"], "rejected");
    let events = crate::modules::audit::list_events(&project.session.db).unwrap();
    for action in ["export", "entity_decision"] {
        assert!(events.iter().any(|event| {
            event.action == action
                && event
                    .detail
                    .as_ref()
                    .is_some_and(|detail| detail["confirmed_current_side"] == true)
        }));
    }
}

#[test]
fn ers_005_export_confirmation_binds_filters_values_and_destination() {
    use clairmap_contracts::cli::ErrorCode;

    let project = TestProject::new();
    let engine = project.env.engine();
    let (_, entity) = split_pair_losing_successor(&project, &engine, false);
    let out = tempfile::tempdir().unwrap();
    let path = out.path().join("findings.json");
    let alternative = out.path().join("different.json");
    let args = json!({"entity":entity,"out":path,"format":"json","without_values":true});
    let issue = || {
        let split = engine
            .run_command("finding.export", args.clone())
            .unwrap_err();
        assert_eq!(split.code, ErrorCode::EntityIdSplit);
        split.advice.unwrap().params["current_confirmation"].clone()
    };
    let mut confirmed = args.clone();
    confirmed["current"] = json!(true);
    assert_eq!(
        engine
            .run_command("finding.export", confirmed.clone())
            .err()
            .map(|e| e.code),
        Some(ErrorCode::Conflict),
        "未给凭据不能建文件"
    );
    assert!(!path.exists());
    for (field, value) in [
        ("without_values", json!(false)),
        ("model_only", json!(true)),
        ("out", json!(alternative)),
    ] {
        let mut changed = confirmed.clone();
        changed["current_confirmation"] = issue();
        changed[field] = value;
        let error = engine.run_command("finding.export", changed).unwrap_err();
        assert_eq!(
            error.code,
            ErrorCode::Conflict,
            "变更 {field} 时应拒绝旧确认"
        );
        assert_eq!(
            error.advice.unwrap().params["confirmation_reason"],
            "export_options"
        );
        assert!(!path.exists() && !alternative.exists());
    }
    confirmed["current_confirmation"] = issue();
    let other = project
        .env
        .engine()
        .with_via(clairmap_contracts::audit::Via::Gui)
        .with_confirmation_window("another-window");
    let rejected = other
        .run_command("finding.export", confirmed.clone())
        .unwrap_err();
    assert_eq!(
        rejected.advice.unwrap().params["confirmation_reason"],
        "project_or_client"
    );
    assert!(!path.exists());
    ok(&engine, "finding.export", confirmed.clone());
    assert!(path.is_file());
    let replay = engine.run_command("finding.export", confirmed).unwrap_err();
    assert_eq!(replay.advice.unwrap().params["confirmation_reason"], "used");
    let audit = crate::modules::audit::list_events(&project.session.db).unwrap();
    for outcome in ["missing", "mismatch", "verified"] {
        assert!(audit.iter().any(|event| {
            event.action == "export"
                && event
                    .detail
                    .as_ref()
                    .is_some_and(|detail| detail["confirmation_result"] == outcome)
        }));
    }
    for reason in ["export_options", "project_or_client", "used"] {
        assert!(audit.iter().any(|event| {
            event.action == "export"
                && event
                    .detail
                    .as_ref()
                    .is_some_and(|detail| detail["confirmation_reason"] == reason)
        }));
    }
}

#[test]
fn ers_005_export_consumes_confirmation_before_rejecting_invalid_params() {
    use clairmap_contracts::cli::ErrorCode;

    let project = TestProject::new();
    let engine = project.env.engine();
    let (_, entity) = split_pair_losing_successor(&project, &engine, false);
    let out = tempfile::tempdir().unwrap();
    let args =
        json!({"entity":entity,"out":out.path().join("findings.json"),"without_values":true});
    let observe = |params| match engine.run_command("finding.export", params) {
        Ok(_) => (None, Value::Null),
        Err(error) => (
            Some(error.code),
            error
                .advice
                .and_then(|a| a.params.get("confirmation_reason").cloned())
                .unwrap_or(Value::Null),
        ),
    };
    let mut cases = Vec::new();
    for invalid_path in [true, false] {
        let mut request = args.clone();
        let path = out.path().join(if invalid_path {
            "invalid.csv"
        } else {
            "unpaired.csv"
        });
        request["out"] = json!(path);
        let split = engine
            .run_command("finding.export", request.clone())
            .unwrap_err();
        assert_eq!(split.code, ErrorCode::EntityIdSplit);
        request["current_confirmation"] =
            split.advice.unwrap().params["current_confirmation"].clone();
        if invalid_path {
            request["out"] = json!("");
            request["current"] = json!(true);
        }
        let first = observe(request.clone());
        request["out"] = json!(path);
        request["current"] = json!(true);
        cases.push((first, observe(request), path.exists()));
    }
    let mut missing = args;
    missing["current"] = json!(true);
    let missing = observe(missing);
    let used = (Some(ErrorCode::Conflict), json!("used"));
    assert_eq!(
        cases,
        [
            ((Some(ErrorCode::Usage), Value::Null), used.clone(), false),
            (
                (Some(ErrorCode::Conflict), json!("missing_current")),
                used,
                false
            ),
        ]
    );
    assert_eq!(missing, (Some(ErrorCode::Conflict), json!("missing")));
}

#[test]
fn ers_005_split_later_duplicate_ip_keeps_original_value_writable() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let [(a, _, ip), (b, _, _)] = ip_pair(&project, &engine);
    let root = merge(&engine, &a, &b, false);
    let (later, _) = ip_note(&project, &engine, "新增资料", ip);
    assert_eq!(later.id, root);
    let _ = split(&engine, &root, &later.mentions);
    assert!(
        detail(&engine, &root)["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["mention_id"] == a.mentions[0])
    );
    engine.take_notices();
    let confirmed = engine.run_command("entity.confirm", json!({"id":root}));
    assert_eq!(confirmed.err().map(|error| error.code), None);
    assert!(
        engine
            .take_notices()
            .iter()
            .any(|notice| notice.contains(&root) && notice.contains("拆出过 1 条"))
    );
    ok(&engine, "entity.reject", json!({"id":root}));
    assert_eq!(detail(&engine, &root)["entity"]["state"], "rejected");
}

/// 出处再多也要读完才判断去向；读不完会把仍在用的编号说成“去向无法确认”。
#[test]
fn ers_005_split_number_stays_certain_after_its_value_spreads_to_thousands_of_places() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let [(a, _, ip), (b, _, _)] = ip_pair(&project, &engine);
    let root = merge(&engine, &a, &b, false);
    let (later, _) = ip_note(&project, &engine, "新增资料", ip);
    let successor = split(&engine, &root, &later.mentions);
    let notices = |id: &str| {
        engine.take_notices();
        assert_eq!(detail(&engine, id)["entity"]["id"], id);
        engine.take_notices()
    };
    let before = (notices(&root), notices(&successor));
    assert!(before.0.iter().any(|n| n.contains("拆出过 1 条")));

    let line = format!("常见节点 {ip}");
    let note = ok(&engine, "note.add", json!({"text":line,"no_parse":true}));
    graph::stage_paragraphs(
        &project.session,
        note["document_id"].as_str().unwrap(),
        1,
        false,
        &vec![line.as_str(); 4_100],
    );
    recompute(&engine);
    assert_eq!(
        detail(&engine, &root)["entity"]["evidence_count"],
        4_102,
        "合并后的两处与新来的四千多处"
    );
    assert_eq!((notices(&root), notices(&successor)), before);
}

#[test]
fn ers_005_split_omits_current_side_when_its_evidence_is_retired() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let [(a, _, _), (b, kept_note, _)] = ip_pair(&project, &engine);
    let root = merge(&engine, &a, &b, false);
    let successor = split(&engine, &root, &a.mentions);
    revise_without_ip(&engine, &kept_note, None);
    assert_eq!(detail(&engine, &root)["entity"]["retired"], true);
    let error = engine
        .run_command("entity.reject", json!({"id":root}))
        .unwrap_err();
    assert_eq!(
        error.code,
        clairmap_contracts::cli::ErrorCode::EntityIdSplit
    );
    let advice = error.advice.unwrap();
    assert!(
        !advice.params.contains_key("current_entity_id"),
        "退役一方不能标为当前编号"
    );
    assert_eq!(advice.params["successor_entity_ids"], json!([successor]));
}

#[test]
fn ers_005_split_keeps_writes_when_manual_birth_slot_stays() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let mut people = ["甲资料", "乙资料"].map(|text| {
        let note = ok(
            &engine,
            "note.add",
            json!({"text":format!("林知遥\n{text}"),"no_parse":true}),
        );
        let doc = note["document_id"].as_str().unwrap();
        graph::stage_model_blocks(
            &project.session,
            doc,
            1,
            false,
            &[
                (
                    None,
                    BlockKind::Metadata {
                        name: "author".into(),
                    },
                    "林知遥",
                ),
                (None, BlockKind::Paragraph, text),
            ],
        );
        recompute(&engine);
        register_document(&engine, doc)
    });
    people.sort_by(|a, b| a.id.cmp(&b.id));
    let [a, b] = people;
    let root = merge(&engine, &a, &b, false);
    let successor = split(&engine, &root, &b.mentions);
    assert_eq!(
        detail(&engine, &root)["evidence"][0]["mention_id"],
        a.mentions[0]
    );
    assert_eq!(
        detail(&engine, &successor)["evidence"][0]["mention_id"],
        b.mentions[0]
    );
    engine.take_advice();
    ok(
        &engine,
        "graph.neighbors",
        json!({"entity":[root,successor]}),
    );
    let ids: std::collections::BTreeSet<_> = engine
        .take_advice()
        .into_iter()
        .filter(|advice| advice.code == super::REASSIGNED_ID_ADVICE)
        .map(|advice| {
            advice.params["requested_entity_id"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    assert_eq!(ids, [root.clone(), successor.clone()].into());
    engine.take_advice();
    for operation in ["entity.confirm", "entity.reject"] {
        ok(&engine, operation, json!({"id":root}));
        assert!(
            engine
                .take_advice()
                .iter()
                .any(|advice| advice.message.contains("拆出过 1 条")
                    && advice.params["requested_entity_id"] == root)
        );
    }
    assert_eq!(detail(&engine, &root)["entity"]["state"], "rejected");
    let blocked = engine
        .run_command("entity.reject", json!({"id":b.id,"current":true}))
        .unwrap_err();
    assert_eq!(
        blocked.code,
        clairmap_contracts::cli::ErrorCode::EntityIdSplit
    );
    assert_eq!(detail(&engine, &successor)["entity"]["state"], "candidate");
}

#[test]
fn ers_005_retired_id_error_precedes_the_class_document_budget() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let [(a, _, ip), (b, original_note, _)] = ip_pair(&project, &engine);
    let root = merge(&engine, &a, &b, false);
    let successor = split(&engine, &root, &b.mentions);

    let mut last_note = Value::Null;
    for number in 0..64 {
        let text = format!("资料第{number}份 节点 {ip}");
        let note = ok(&engine, "note.add", json!({"text":text,"no_parse":true}));
        graph::stage_paragraphs(
            &project.session,
            note["document_id"].as_str().unwrap(),
            1,
            false,
            &[&text],
        );
        last_note = note;
    }
    recompute(&engine);
    let count = project
        .session
        .db
        .read(|view| Ok(super::store::decision_documents(view, &[&b.id])?.len()))
        .unwrap();
    assert_eq!(count, 65);
    let error = engine
        .run_command("entity.reject", json!({"id":b.id}))
        .unwrap_err();
    assert_eq!(
        error.code.exit_code(),
        15,
        "旧号的拆分错误优先于当前类的预算"
    );
    assert_eq!(
        error.advice.unwrap().params["successor_entity_ids"],
        json!([successor])
    );
    let allowed = engine
        .run_command("entity.reject", json!({"id":a.id}))
        .unwrap_err();
    assert_eq!(allowed.code.exit_code(), 4);

    revise_without_ip(&engine, &original_note, None);
    let reject = |docs| {
        // 直接数这一类在预算索引里的活跃资料，避免 65 条的预算探测上限掩盖 66 的夹具。
        let count = project
            .session
            .db
            .read(|view| {
                view.query_row(
                    "SELECT count(DISTINCT s.document_id) FROM ers_entity_mention s \
                 JOIN ers_entity e ON e.id=coalesce(s.partition_entity_id,s.basis_entity_id) \
                 WHERE e.canonical_id=?1 AND s.deleted=0",
                    &[(&root).into()],
                    |row| row.get_i64(0),
                )
            })
            .unwrap();
        assert_eq!(count, docs);
        let error = engine
            .run_command("entity.reject", json!({"id":b.id}))
            .unwrap_err();
        (
            error.code.exit_code(),
            error
                .advice
                .map(|advice| advice.params["current_entity_id"].clone()),
        )
    };
    // 先核对 64 份的对照组，随后重新给原类补一份资料。
    revise_without_ip(&engine, &last_note, None);
    let mut observed = vec![reject(64)];
    for docs in [65, 66] {
        let text = format!("补到{docs}份资料 节点 {ip}");
        let note = ok(&engine, "note.add", json!({"text":text,"no_parse":true}));
        graph::stage_paragraphs(
            &project.session,
            note["document_id"].as_str().unwrap(),
            1,
            false,
            &[&text],
        );
        recompute(&engine);
        observed.push(reject(docs));
    }
    assert_eq!(
        observed,
        vec![(15, Some(json!(root))); 3],
        "64、65、66 份资料的存疑编号都应先返回拆分错误"
    );
    let budget = engine
        .run_command("entity.reject", json!({"id":b.id,"current":true}))
        .unwrap_err();
    assert_eq!(budget.code.exit_code(), 4);
}

#[test]
fn ers_005_split_count_only_increments_for_the_class_that_loses_support() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let mut people = register(&project, &engine, &["周望舒", "林知遥", "顾景行"]);
    people.sort_by(|a, b| a.id.cmp(&b.id));
    let [a, b, d] = people.as_slice() else {
        panic!("三位人员")
    };
    merge(&engine, b, d, false);
    merge(&engine, a, b, false);
    let mut both = b.mentions.clone();
    both.extend(d.mentions.iter().cloned());
    let c = split(&engine, &a.id, &both);
    let read_count = || {
        engine.take_advice();
        let evidence = detail(&engine, &a.id)["evidence"].clone();
        let message = engine
            .take_advice()
            .into_iter()
            .find(|notice| notice.params["requested_entity_id"] == a.id)
            .unwrap()
            .message;
        (evidence, message)
    };
    let (before, count) = read_count();
    assert!(count.contains("拆出过 2 条"), "{count}");
    ok(
        &engine,
        "entity.split",
        json!({"id":c,"mention":b.mentions,"current":true}),
    );
    recompute(&engine);
    let (after, count) = read_count();
    assert_eq!(before, after);
    assert!(count.contains("拆出过 2 条"), "{count}");
}
