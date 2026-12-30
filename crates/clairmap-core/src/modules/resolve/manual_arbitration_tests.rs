use clairmap_contracts::{audit::AuditAction, ontology::EntityType};
use serde_json::{Value, json};

use super::*;
use crate::Engine;
use crate::infra::db::{OpSpec, SqlError};
use crate::modules::{graph, ingest::test_support::TestProject};

fn command(engine: &Engine, name: &str, args: Value) -> Value {
    let reply = engine
        .run_command(name, args)
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    assert!(reply.error.is_none(), "{name}: {:?}", reply.error);
    reply.data
}

fn note(engine: &Engine, label: &str) -> String {
    command(engine, "note.add", json!({"text":label,"no_parse":true}))["document_id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn extract_generation(
    project: &TestProject,
    engine: &Engine,
    doc: &str,
    generation: u32,
    text: &str,
) {
    graph::stage_paragraphs(&project.session, doc, generation, false, &[text]);
    command(engine, "extract.run", json!({"doc":doc}));
}

fn publish(engine: &Engine) {
    graph::with_test_run_budget(std::time::Duration::from_secs(120), || {
        command(engine, "pipeline.run", json!({"segment":["graph"]}));
    });
}

fn rows(project: &TestProject, doc: &str) -> Vec<GraphMention> {
    project
        .session
        .db
        .read(|view| extract::graph_mentions(view, doc, MAX_MENTIONS + 1))
        .unwrap()
}

fn winner(project: &TestProject, doc: &str) -> Vec<String> {
    let ids = HmacIds::new(project.session.keys.id_key());
    project
        .session
        .db
        .read(|view| {
            let replay =
                load_replay(view, &project.project_id, &project.runtime.client, &[]).unwrap();
            let snapshot = with_manual_selections(view, &ids, &replay, doc, |locks, decisions| {
                extract::arbitrate_document(view, doc, &ids, locks, decisions)
            })
            .unwrap()
            .unwrap()
            .expect("完整仲裁");
            Ok(snapshot.winners)
        })
        .unwrap()
}

fn change_state(
    project: &TestProject,
    row: &GraphMention,
    generation: u32,
    status: Status,
) -> String {
    let ids = HmacIds::new(project.session.keys.id_key());
    let id = ids
        .entity_id(
            row.entity_type,
            row.canon_v.unwrap(),
            row.normalized.as_deref().unwrap(),
        )
        .unwrap();
    let target = DecisionTarget::Entity {
        members: vec![DecisionIdentity {
            id: id.clone(),
            entity_type: row.entity_type,
            identity_kind: EntityIdentityKind::Deterministic,
            canon_v: row.canon_v,
            supports: vec![DecisionIdentitySupport {
                role: DecisionSupportRole::Direct {},
                evidence: evidence(row, generation).unwrap(),
            }],
        }],
    };
    let payload = match status {
        Status::Rejected => DecisionPayload::Reject { target },
        Status::Confirmed => DecisionPayload::Confirm { target },
        _ => panic!("夹具只写确认或驳回"),
    };
    project
        .session
        .db
        .write(
            OpSpec::new(AuditAction::EntityDecision, project.session.via),
            |tx| {
                decision::append_local(tx, &project.runtime.client, Source::Human, payload)
                    .unwrap();
                let replay = load_replay(
                    &tx.query_view(),
                    &project.project_id,
                    &project.runtime.client,
                    &[],
                )
                .unwrap();
                assert_eq!(replay.entity_states.get(&id), Some(&status));
                Ok::<_, SqlError>(())
            },
        )
        .unwrap();
    id
}

struct RowSpec<'a> {
    kind: EntityType,
    extractor: &'a str,
    rule: Option<&'a str>,
    normalized: Option<&'a str>,
    confidence: f64,
    attributes: &'a str,
}

fn add_row(project: &TestProject, base: &GraphMention, row: RowSpec<'_>) -> String {
    let id = clairmap_rules::ids::mention_id_with(
        row.extractor,
        "1",
        &base.block_id,
        base.span,
        &[],
        row.kind,
    );
    let kind = crate::infra::db::enum_text(&row.kind).unwrap();
    let quote = |s: Option<&str>| {
        s.map_or_else(
            || "NULL".to_owned(),
            |s| format!("'{}'", s.replace('\'', "''")),
        )
    };
    let rule = quote(row.rule);
    let value = quote(row.normalized);
    let canon_v = if row.normalized.is_some() {
        "1"
    } else {
        "NULL"
    };
    let attrs = quote(Some(row.attributes));
    let RowSpec {
        extractor,
        confidence,
        ..
    } = row;
    let base_id = &base.id;
    project.session.db
        // xtask-allow(R1): 夹具建立正常抽取器不会在同一位置输出的不同解释。
        .tamper_for_tests(&format!(
            // xtask-allow(R1): 以真实提及的资料、位置及修订为底稿。
            "INSERT INTO ext_mention(mention_id,document_id,block_id,span_start,span_end,entity_type,raw,normalized,canon_v,extractor_id,extractor_version,rule,confidence,attributes,created_by,created_hlc)
             SELECT '{id}',document_id,block_id,span_start,span_end,'{kind}',raw,{value},{canon_v},'{extractor}','1',{rule},{confidence},{attrs},created_by,created_hlc
             FROM ext_mention WHERE mention_id='{base_id}'"
        ))
        .unwrap();
    id
}

fn same_place(project: &TestProject, engine: &Engine, generation: u32, doc: &str) -> GraphMention {
    extract_generation(project, engine, doc, generation, "账号 fixture123");
    let account = rows(project, doc)
        .into_iter()
        .find(|row| row.entity_type == EntityType::Account)
        .unwrap();
    let id = &account.id;
    project
        .session
        .db
        .tamper_for_tests(&format!(
            // xtask-allow(R1): 同一竞争位固定结构提示和置信度。
            "UPDATE ext_mention SET attributes='[]',confidence=0.3 WHERE mention_id='{id}'"
        ))
        .unwrap();
    account
}

const MODEL_TEXT: &str = r#"[{"name":"source_partition","value":"block_extract"}]"#;

fn stamp_producer(project: &TestProject, doc: &str, generation: u32, producer: &str) {
    use crate::infra::db::{meta_get, meta_set};

    project.session.db.write(OpSpec::new(AuditAction::LlmQueueChange, project.session.via), |tx| {
        let key = format!("ext_fact_revisions_v1:{doc}");
        let mut stamps: Value = serde_json::from_str(&meta_get(&tx.query_view(), &key)?.unwrap()).unwrap();
        stamps[producer] = json!({
            "generation": generation, "revision": 0, "storage_dropped": 0, "candidates_rejected": 0
        });
        meta_set(tx, &key, &stamps.to_string())?;
        graph::invalidate_source_change(tx, doc)
    }).unwrap();
}

fn entity_ids(engine: &Engine, doc: &str, kind: &str) -> Vec<String> {
    command(engine, "entity.list", json!({"doc":doc,"type":[kind]}))["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap().to_owned())
        .collect()
}

fn add_near(project: &TestProject, base: &GraphMention) -> String {
    add_row(
        project,
        base,
        RowSpec {
            kind: EntityType::Credential,
            extractor: "fixture.near",
            rule: Some("cred.password-near-cn"),
            normalized: Some("fixture123"),
            confidence: 0.99,
            attributes: "[]",
        },
    )
}

fn row_by_id(project: &TestProject, doc: &str, id: &str) -> GraphMention {
    rows(project, doc)
        .into_iter()
        .find(|row| row.id == id)
        .expect("当前提及")
}

#[test]
fn ext_012_near_password_checks_each_collocated_account() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let doc = note(&engine, "同处两个账号");
    let first = same_place(&project, &engine, 1, &doc);
    let other_id = add_row(
        &project,
        &first,
        RowSpec {
            kind: EntityType::Account,
            extractor: "fixture.account",
            rule: None,
            normalized: Some("fixture-other@fixture-system"),
            confidence: 0.8,
            attributes: "[]",
        },
    );
    let other = row_by_id(&project, &doc, &other_id);
    let near = add_near(&project, &first);
    let near_row = row_by_id(&project, &doc, &near);
    let rejected = change_state(&project, &first, 1, Status::Rejected);
    let first_winners = winner(&project, &doc);
    stamp_producer(&project, &doc, 1, "model_note");
    publish(&engine);
    let items = command(
        &engine,
        "entity.list",
        json!({"doc":doc,"type":["account"]}),
    );
    let ids = HmacIds::new(project.session.keys.id_key());
    let kept = ids
        .entity_id(
            EntityType::Account,
            other.canon_v.unwrap(),
            other.normalized.as_deref().unwrap(),
        )
        .unwrap();
    change_state(&project, &other, 1, Status::Rejected);
    assert_eq!(
        winner(&project, &doc),
        [near],
        "两个账号都驳回后回到主线竞争"
    );
    assert_eq!(first_winners, [other_id], "只驳回一个账号时另一个胜出");
    let account_ids = items["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(account_ids, [kept]);
    assert!(!account_ids.contains(&rejected.as_str()));

    // 追加决定的夹具直接写日志。再登记一个生产者版本，让图谱重发这份资料。
    stamp_producer(&project, &doc, 1, "model_text");
    publish(&engine);
    let near_entity = ids
        .entity_id(
            EntityType::Credential,
            near_row.canon_v.unwrap(),
            near_row.normalized.as_deref().unwrap(),
        )
        .unwrap();
    assert!(entity_ids(&engine, &doc, "account").is_empty());
    let rejected_accounts = command(
        &engine,
        "entity.list",
        json!({"doc":doc,"type":["account"],"state":"rejected"}),
    );
    assert!(rejected_accounts["items"].as_array().unwrap().is_empty());
    assert_eq!(entity_ids(&engine, &doc, "credential"), [near_entity]);
}

#[test]
fn ext_012_near_password_does_not_inherit_another_credentials_protection() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let doc = note(&engine, "同处两个凭据");
    let account = same_place(&project, &engine, 1, &doc);
    let near = add_near(&project, &account);
    let other = add_row(
        &project,
        &account,
        RowSpec {
            kind: EntityType::Credential,
            extractor: "fixture.credential",
            rule: None,
            normalized: Some("different-synthetic-credential"),
            confidence: 0.2,
            attributes: "[]",
        },
    );
    let confirmed = change_state(
        &project,
        &row_by_id(&project, &doc, &other),
        1,
        Status::Confirmed,
    );
    let rejected = change_state(
        &project,
        &row_by_id(&project, &doc, &near),
        1,
        Status::Rejected,
    );
    assert_ne!(confirmed, rejected);
    assert_eq!(
        winner(&project, &doc),
        [account.id],
        "另一凭据的确认不能放行近口令"
    );
    stamp_producer(&project, &doc, 1, "model_note");
    publish(&engine);
    let ids = HmacIds::new(project.session.keys.id_key());
    let expected = ids
        .entity_id(
            account.entity_type,
            account.canon_v.unwrap(),
            account.normalized.as_deref().unwrap(),
        )
        .unwrap();
    assert_eq!(entity_ids(&engine, &doc, "account"), [expected]);
    assert!(entity_ids(&engine, &doc, "credential").is_empty());
}

#[test]
fn ext_012_near_password_ignores_old_model_host_after_reextract() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let doc = note(&engine, "旧模型主机");
    let account = same_place(&project, &engine, 1, &doc);
    let host = add_row(
        &project,
        &account,
        RowSpec {
            kind: EntityType::Host,
            extractor: "clairmap.llm",
            rule: None,
            normalized: None,
            confidence: 0.8,
            attributes: MODEL_TEXT,
        },
    );
    stamp_producer(&project, &doc, 1, "model_text");
    assert!(rows(&project, &doc).iter().any(|row| row.id == host));
    let current = same_place(&project, &engine, 2, &doc);
    assert_eq!(current.block_id, account.block_id);
    project
        .session
        .db
        .read(|view| {
            let raw = extract::evidence_location(view, &host)?.expect("旧主机事实仍在库");
            assert!(!raw.retired);
            Ok(())
        })
        .unwrap();
    assert!(!rows(&project, &doc).iter().any(|row| row.id == host));
    let near = add_near(&project, &current);
    change_state(&project, &current, 2, Status::Rejected);
    assert_eq!(winner(&project, &doc), [near], "旧主机不能压当前近口令");
    stamp_producer(&project, &doc, 2, "model_note");
    publish(&engine);
    assert!(entity_ids(&engine, &doc, "account").is_empty());
    assert_eq!(entity_ids(&engine, &doc, "credential").len(), 1);
}

#[test]
fn ers_005_over_limit_arbitration_keeps_selection_and_write_errors() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let doc = note(&engine, "超限资料");
    let peer = note(&engine, "别名目标资料");
    extract_generation(&project, &engine, &peer, 1, "IP 地址 198.51.100.55");
    publish(&engine);
    let peer_ip = rows(&project, &peer)
        .into_iter()
        .find(|row| row.entity_type == EntityType::Ip)
        .unwrap();
    let ids = HmacIds::new(project.session.keys.id_key());
    let alias_owner = ids
        .entity_id(
            EntityType::Ip,
            peer_ip.canon_v.unwrap(),
            peer_ip.normalized.as_deref().unwrap(),
        )
        .unwrap();
    extract_generation(&project, &engine, &doc, 1, "IP 地址 198.51.100.56");
    publish(&engine);
    let old = rows(&project, &doc)
        .into_iter()
        .find(|row| row.entity_type == EntityType::Ip)
        .unwrap();
    let lock = command(&engine, "entity.select-mention", json!({"mention":old.id}));
    assert_eq!(
        command(&engine, "entity.selection", json!({"mention":old.id}))["state"],
        "selected"
    );

    extract_generation(&project, &engine, &doc, 2, "IP 地址 198.51.100.57");
    let current = rows(&project, &doc)
        .into_iter()
        .find(|row| row.entity_type == EntityType::Ip)
        .unwrap();
    assert_ne!(current.id, old.id);
    let person = add_row(
        &project,
        &current,
        RowSpec {
            kind: EntityType::Person,
            extractor: "fixture.person",
            rule: None,
            normalized: None,
            confidence: 0.5,
            attributes: "[]",
        },
    );
    let count = project
        .session
        .db
        .read(|view| extract::mention_count(view, &doc))
        .unwrap();
    let extra = u64::from(MAX_MENTIONS) + 1 - count;
    let current_id = &current.id;
    project.session.db
        // xtask-allow(R1): 构造 20,001 条未删除事实，同时保留完成的抽取状态和正常块数。
        .tamper_for_tests(&format!(
            // xtask-allow(R1): 填充提及借用同一处已验证的提及位置。
            "WITH RECURSIVE seq(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM seq WHERE i<{extra})
             INSERT INTO ext_mention(mention_id,document_id,block_id,span_start,span_end,entity_type,raw,normalized,canon_v,extractor_id,extractor_version,confidence,attributes,created_by,created_hlc)
             SELECT printf('men_%032x',i),document_id,block_id,span_start,span_end,entity_type,raw,normalized,canon_v,'fixture.fill','1',0.1,'[]',created_by,created_hlc
             FROM seq JOIN ext_mention ON mention_id='{current_id}'"
        ))
        .unwrap();
    project
        .session
        .db
        .read(|view| {
            assert_eq!(
                extract::mention_count(view, &doc)?,
                u64::from(MAX_MENTIONS) + 1
            );
            assert!(extract::complete_graph_input(view, &doc, 2)?.is_some());
            let replay =
                load_replay(view, &project.project_id, &project.runtime.client, &[]).unwrap();
            let lock = find_lock(view, &replay, &old.id, lock["operation_id"].as_str())
                .unwrap()
                .unwrap();
            assert!(!lock.pending);
            assert!(matches!(lock.key.slot, CandidateSelectionSlot::Default {}));
            assert!(lock.interpretation.binding_token.is_none());
            assert!(lock.interpretation.parents.is_empty());
            Ok(())
        })
        .unwrap();

    let selection = engine
        .run_command("entity.selection", json!({"mention":old.id}))
        .map(|reply| reply.data["state"].clone())
        .map_err(|error| error.info().code);
    let failures = [
        ("entity.select-mention", json!({"mention":current.id})),
        ("entity.create", json!({"mention":person})),
        (
            "entity.alias-add",
            json!({"id":alias_owner,"mention":current.id}),
        ),
    ]
    .map(|(name, args)| {
        let error = engine
            .run_command(name, args)
            .err()
            .unwrap_or_else(|| panic!("{name} 必须拒绝超限仲裁"))
            .info();
        if matches!(name, "entity.create" | "entity.alias-add") {
            assert_eq!(
                error.advice.as_ref().map(|advice| advice.code.as_str()),
                Some("entity.document_unsettled"),
                "{name} 必须报告资料还没就绪"
            );
        }
        (name, error.code)
    });
    let failures = failures.map(|(name, code)| (name, serde_json::to_value(code).unwrap()));
    assert_eq!(
        (selection, failures),
        (
            Ok(json!("pending")),
            [
                ("entity.select-mention", json!("CONFLICT")),
                ("entity.create", json!("CONFLICT")),
                ("entity.alias-add", json!("CONFLICT")),
            ]
        ),
    );
}

fn collocated_model_exception(kind: EntityType) {
    let project = TestProject::new();
    let engine = project.env.engine();
    let doc = note(&engine, "旧模型例外");
    let text = if kind == EntityType::Account {
        "账号 fixture123，口令和账号一样"
    } else {
        "账号 fixture123"
    };
    let seed = |generation| {
        extract_generation(&project, &engine, &doc, generation, text);
        let base = rows(&project, &doc)
            .into_iter()
            .find(|row| row.raw == "fixture123" && row.entity_type == EntityType::Account)
            .unwrap();
        let id = &base.id;
        project
            .session
            .db
            .tamper_for_tests(&format!(
                // xtask-allow(R1): 仅保留夹具指定的竞争行，底稿不进入仲裁。
                "UPDATE ext_mention SET deleted=1 WHERE mention_id='{id}'"
            ))
            .unwrap();
        base
    };
    let base = seed(1);
    let near = add_near(&project, &base);
    let host = add_row(
        &project,
        &base,
        RowSpec {
            kind: EntityType::Host,
            extractor: "fixture.host",
            rule: None,
            normalized: Some("fixture-host"),
            confidence: 0.8,
            attributes: "[]",
        },
    );
    let metadata = if kind == EntityType::Credential {
        r#"[{"name":"source_partition","value":"block_extract"},{"name":"credential_kind","value":"password"}]"#
    } else {
        MODEL_TEXT
    };
    let exception = add_row(
        &project,
        &base,
        RowSpec {
            kind,
            extractor: "clairmap.llm",
            rule: None,
            normalized: Some("fixture-exception"),
            confidence: 0.2,
            attributes: metadata,
        },
    );
    stamp_producer(&project, &doc, 1, "model_text");
    change_state(
        &project,
        &row_by_id(&project, &doc, &exception),
        1,
        Status::Rejected,
    );
    assert_eq!(
        winner(&project, &doc).as_slice(),
        std::slice::from_ref(&near),
        "当前但驳回的行仍可触发例外"
    );
    let current = seed(2);
    assert_eq!(base.block_id, current.block_id);
    assert!(!rows(&project, &doc).iter().any(|row| row.id == exception));
    assert_eq!(
        winner(&project, &doc),
        [host],
        "旧行不能触发例外，当前主机胜出"
    );
}

#[test]
fn ext_012_near_password_same_account_phrase_needs_a_current_account() {
    collocated_model_exception(EntityType::Account);
}

#[test]
fn ext_012_near_password_direct_password_exception_needs_current_evidence() {
    collocated_model_exception(EntityType::Credential);
}

#[test]
fn ext_012_near_password_row_decisions_match_position_scan_without_collisions() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let doc = note(&engine, "近口令逐行对照");
    let labels = [
        "驳回账号",
        "确认口令",
        "合并口令",
        "拆出",
        "拆后留下",
        "合并受阻",
        "只加别名",
        "无编号主机",
        "选定",
    ];
    let lines = (0..labels.len())
        .map(|i| format!("账号 fixture{i}123"))
        .collect::<Vec<_>>();
    graph::stage_paragraphs(
        &project.session,
        &doc,
        1,
        false,
        &lines.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    command(&engine, "extract.run", json!({"doc":doc}));
    let input = rows(&project, &doc);
    let accounts = (0..labels.len())
        .map(|i| {
            input
                .iter()
                .find(|row| {
                    row.raw == format!("fixture{i}123") && row.entity_type == EntityType::Account
                })
                .unwrap()
        })
        .collect::<Vec<_>>();

    // 先指定每块哪条是近口令，再从真实抽取库取回行核对，避免共用筛选漏掉一块。
    let near_ids = accounts.iter().enumerate().map(|(i, account)| {
        let value = format!("candidate-{}", if i == 4 { 3 } else { i });
        let id = add_row(&project, account, RowSpec {
            kind: EntityType::Credential, extractor: "fixture.near",
            rule: Some("cred.password-near-cn"), normalized: Some(&value), confidence: 0.99, attributes: "[]",
        });
        let account_id = &account.id;
        project.session.db
            // xtask-allow(R1): 固定作为压制者的账号分数和结构提示。
            .tamper_for_tests(&format!("UPDATE ext_mention SET attributes='[]',confidence=0.3 WHERE mention_id='{account_id}'"))
            .unwrap();
        id
    }).collect::<Vec<_>>();
    let confirmed_id = &near_ids[1];
    project
        .session
        .db
        .tamper_for_tests(&format!(
            // xtask-allow(R1): 确认的是行内非缺省规范版本。
            "UPDATE ext_mention SET canon_v=2 WHERE mention_id='{confirmed_id}'"
        ))
        .unwrap();
    let host_id = add_row(
        &project,
        accounts[7],
        RowSpec {
            kind: EntityType::Host,
            extractor: "fixture.host",
            rule: None,
            normalized: None,
            confidence: 0.8,
            attributes: "[]",
        },
    );
    let current = rows(&project, &doc);
    let near = (0..labels.len())
        .map(|i| {
            let row = current.iter().find(|row| row.id == near_ids[i]).unwrap();
            assert_eq!(row.block_id, accounts[i].block_id, "{}", labels[i]);
            assert_eq!(row.span, accounts[i].span, "{}", labels[i]);
            row
        })
        .collect::<Vec<_>>();
    let host = current.iter().find(|row| row.id == host_id).unwrap();
    assert!(host.canon_v.is_none() && host.normalized.is_none());
    let ids = HmacIds::new(project.session.keys.id_key());
    let token = |row: &GraphMention| {
        ids.entity_id(
            row.entity_type,
            row.canon_v.unwrap(),
            row.normalized.as_deref().unwrap(),
        )
        .unwrap()
    };

    let mut replay = Replay::default();
    for i in [0, 7] {
        let account = token(accounts[i]);
        replay.canonical.insert(account.clone(), account.clone());
        replay.entity_states.insert(account, Status::Rejected);
    }
    let confirmed = token(near[1]);
    replay
        .canonical
        .insert(confirmed.clone(), confirmed.clone());
    replay.entity_states.insert(confirmed, Status::Confirmed);

    let merged = token(near[2]);
    let member = ids
        .entity_id(EntityType::Credential, 1, "merged-fixture-member")
        .unwrap();
    replay.canonical.insert(member, merged.clone());
    replay.canonical.insert(merged.clone(), merged);

    let original = token(near[3]);
    assert_eq!(original, token(near[4]));
    let split = "ent_00000000000000000000000000000091".to_owned();
    replay.canonical.insert(original.clone(), original.clone());
    replay.canonical.insert(split.clone(), split.clone());
    replay.assignments.insert(
        SupportSlot {
            basis_entity_id: original,
            mention_id: near[3].id.clone(),
            role: "direct".into(),
        },
        replay::Assignment {
            entity_id: split,
            operation_id: "fixture-split".into(),
        },
    );

    let blocked = token(near[5]);
    let separate = ids
        .entity_id(EntityType::Credential, 1, "separate-fixture-member")
        .unwrap();
    replay.canonical.insert(blocked.clone(), blocked);
    replay.canonical.insert(separate.clone(), separate);
    replay
        .outcomes
        .insert("fixture-blocked".into(), replay::Outcome::Blocked);

    let alias_owner = token(accounts[6]);
    replay
        .canonical
        .insert(alias_owner.clone(), alias_owner.clone());
    replay.aliases.insert(
        "fixture-alias".into(),
        replay::AliasOverride {
            owner_entity_id: alias_owner,
            basis: DecisionAliasBasis::Name {
                evidence: evidence(accounts[6], 1).unwrap(),
                provenance_id: None,
            },
            present: true,
            operation_id: "fixture-alias".into(),
            source: Source::Human,
        },
    );

    project
        .session
        .db
        .read(|view| {
            for i in [1, 2, 8] {
                let key = candidate_key(near[i]);
                replay.candidate_locks.insert(
                    replay::CandidateKey::new(&key),
                    CandidateLock {
                        key,
                        interpretation: candidate(view, &ids, near[i], 1).unwrap(),
                        operation_id: format!("fixture-lock-{i}"),
                        pending: false,
                    },
                );
            }
            for clear in [false, true] {
                if clear {
                    for i in [1, 2] {
                        replay
                            .candidate_locks
                            .remove(&replay::CandidateKey::new(&candidate_key(near[i])))
                            .unwrap();
                    }
                }
                let locks = replay.candidate_locks.values().collect::<Vec<_>>();
                let old = super::tests::near_password_decisions_per_mention(
                    view, &ids, &replay, &doc, &locks,
                )
                .unwrap();
                let location = |row: &GraphMention| {
                    (
                        row.block_id.clone(),
                        u64::from(row.span.start),
                        u64::from(row.span.end),
                        row.entity_type,
                    )
                };
                assert_eq!(old.protected.len(), 3);
                assert_eq!(old.rejected.len(), 2);
                assert_eq!(old.selected.len(), if clear { 1 } else { 3 });
                assert!(old.selected.contains(&location(near[8])));
                let old_by_id: BTreeMap<_, _> = current
                    .iter()
                    .map(|row| (row.id.as_str(), location(row)))
                    .collect();
                let old_decision = NearPasswordDecisions {
                    selected: old.selected,
                    lookup: &|_, mention| {
                        let key = &old_by_id[mention];
                        if old.rejected.contains(key) {
                            NearPasswordDecision::Rejected
                        } else if old.protected.contains(key) {
                            NearPasswordDecision::Protected
                        } else {
                            NearPasswordDecision::None
                        }
                    },
                };
                with_manual_selections(view, &ids, &replay, &doc, |locks, decisions| {
                    let run = |decisions| {
                        extract::arbitrate_document(view, &doc, &ids, locks, decisions)
                            .unwrap()
                            .unwrap()
                    };
                    let before = run(&old_decision);
                    let after = run(decisions);
                    let expected = [true, true, true, true, false, false, false, false, true];
                    for (i, row) in near.iter().enumerate() {
                        let old_won = before.winners.contains(&row.id);
                        let new_won = after.winners.contains(&row.id);
                        assert_eq!(new_won, old_won, "{}，撤锁={clear}", labels[i]);
                        assert_eq!(new_won, expected[i], "{}，撤锁={clear}", labels[i]);
                    }
                    for i in [1, 2, 3] {
                        assert_eq!(
                            (decisions.lookup)(&token(near[i]), &near[i].id),
                            NearPasswordDecision::Protected
                        );
                    }
                    for i in [0, 7] {
                        assert_eq!(
                            (decisions.lookup)(&token(accounts[i]), &accounts[i].id),
                            NearPasswordDecision::Rejected
                        );
                    }
                })
                .unwrap();
            }
            Ok(())
        })
        .unwrap();
}

#[test]
fn ext_012_current_near_password_replaces_the_selected_old_mention() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let doc = note(&engine, "替补旧选定");
    let base = same_place(&project, &engine, 1, &doc);
    let alternate = add_near(&project, &base);
    let selected = add_row(
        &project,
        &base,
        RowSpec {
            kind: EntityType::Credential,
            extractor: "clairmap.llm",
            rule: Some("cred.password-near-cn"),
            normalized: Some("fixture123"),
            confidence: 0.5,
            attributes: MODEL_TEXT,
        },
    );
    stamp_producer(&project, &doc, 1, "model_text");
    publish(&engine);
    command(
        &engine,
        "entity.select-mention",
        json!({"mention":selected}),
    );
    assert_eq!(
        winner(&project, &doc).as_slice(),
        std::slice::from_ref(&selected)
    );
    let current = same_place(&project, &engine, 2, &doc);
    assert_eq!(base.block_id, current.block_id);
    assert!(!rows(&project, &doc).iter().any(|row| row.id == selected));
    assert_eq!(winner(&project, &doc), [alternate]);
}
