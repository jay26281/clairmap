//! 资料没变、证据只换了编号时，处置照旧；真新增的一处不漏，数也对。

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use clairmap_contracts::audit::AuditAction;
use clairmap_contracts::finding::{EvidenceRef, EvidenceRole, FindingEvidence};
use serde_json::{Value, json};

use super::{Error, command, draft, evidence, store};
use crate::{
    Engine,
    infra::db::{OpSpec, SqlError},
    modules::{extract, graph, ingest, parse, project},
    runtime::test_support::Env,
};

const DECISIONS: [(&str, Option<&str>); 4] = [
    ("fixed", Some("access_restricted")),
    ("false_positive", Some("not_secret")),
    ("accepted", Some("business_need")),
    ("confirmed", None),
];

pub(super) struct World {
    pub(super) engine: Engine,
    pub(super) session: project::ProjectSession,
    /// 资料编号到笔记编号，注销时用。
    notes: std::cell::RefCell<std::collections::BTreeMap<String, String>>,
    env: Env,
}

/// 运行时拼出口令，仓库里不留像真口令的字面量。
pub(super) fn secret(n: u32) -> String {
    format!("password=Synthetic-{}-{n}-u73!", "Reparse")
}

impl World {
    pub(super) fn new() -> Self {
        let env = Env::new();
        let engine = env.engine();
        let runtime = engine.runtime().unwrap();
        let session =
            project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
                .unwrap();
        Self {
            engine,
            session,
            notes: Default::default(),
            env,
        }
    }

    pub(super) fn add(&self, name: &str) -> String {
        let note = command(
            &self.engine,
            "note.add",
            json!({"text":name,"no_parse":true}),
        );
        let text = |field: &str| note[field].as_str().unwrap().to_owned();
        self.notes
            .borrow_mut()
            .insert(text("document_id"), text("note_id"));
        text("document_id")
    }

    /// 导入一个文件，返回资料编号。
    fn import(&self, name: &str, content: &[u8]) -> String {
        let path = self.env.root().join(name);
        std::fs::write(&path, content).unwrap();
        let args = json!({"paths":[path],"no_parse":true,"on_duplicate":"append"});
        let batch = command(&self.engine, "import", args)["batch"]["batch_id"].clone();
        let shown = command(&self.engine, "batch.show", json!({"batch":batch}));
        shown["items"][0]["document_id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    /// 撤下资料的全部文件出处；同内容的随手记不动。
    fn delete_file(&self, doc: &str) {
        command(
            &self.engine,
            "doc.delete",
            json!({"document":doc,"yes":true}),
        );
    }

    /// 换一代解析结果。块编号由全文摘要算出，正文多一段就全部换编号。
    pub(super) fn parse(&self, doc: &str, generation: u32, paragraphs: &[&str]) {
        graph::stage_paragraphs(&self.session, doc, generation, false, paragraphs);
    }

    pub(super) fn publish(&self) {
        graph::with_test_run_budget(Duration::from_secs(120), || {
            command(
                &self.engine,
                "pipeline.run",
                json!({"segment":["extract","graph"]}),
            );
        });
    }

    pub(super) fn settle(&self) {
        self.publish();
        command(&self.engine, "finding.run", json!({}));
    }

    fn finding(&self, doc: &str, kind: &str) -> Value {
        let list = command(&self.engine, "finding.list", json!({"doc":doc}));
        let mut items = list["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| item["type"] == kind && item["subject"]["kind"] != "project");
        let item = items.next().expect("应有这一类发现").clone();
        let rest: Vec<_> = items.collect();
        assert!(rest.is_empty(), "同类发现只应有一条：{item} {rest:?}");
        item
    }

    pub(super) fn id(&self, doc: &str, kind: &str) -> String {
        self.finding(doc, kind)["id"].as_str().unwrap().to_owned()
    }

    fn decide(&self, id: &str, action: &str, reason: Option<&str>) {
        self.decide_full(id, action, reason, None, None);
    }

    fn decide_full(
        &self,
        id: &str,
        action: &str,
        reason: Option<&str>,
        note: Option<&str>,
        until: Option<&str>,
    ) {
        let mut args = json!({"id":[id],"as":action});
        if let Some(reason) = reason {
            args["reason"] = reason.into();
        }
        if let Some(note) = note {
            args["note"] = note.into();
        }
        if let Some(until) = until {
            args["until"] = until.into();
        }
        command(&self.engine, "finding.decide", args);
    }

    pub(super) fn fix(&self, id: &str) {
        self.decide(id, "fixed", Some("access_restricted"));
    }

    pub(super) fn show(&self, id: &str) -> Value {
        command(&self.engine, "finding.show", json!({"id":id,"limit":1000}))
    }

    /// 状态与“处置后新增证据”的处数。
    pub(super) fn state(&self, id: &str) -> (String, u64) {
        let item = self.show(id)["finding"].clone();
        (
            item["state"].as_str().unwrap().to_owned(),
            item["new_evidence_since_decision"].as_u64().unwrap_or(0),
        )
    }

    fn rows(&self, id: &str) -> Vec<(String, i64)> {
        self.session
            .db
            .read(|view| {
                Ok(store::evidence(view, id, "", 10_000, true)?
                    .into_iter()
                    .map(|(key, _, first)| (key, first))
                    .collect())
            })
            .unwrap()
    }

    fn keys(&self, id: &str) -> BTreeSet<String> {
        self.rows(id).into_iter().map(|(key, _)| key).collect()
    }
}

pub(super) fn unchanged() -> (String, u64) {
    ("fixed".into(), 0)
}

pub(super) fn recurred(count: u64) -> (String, u64) {
    ("recurred".into(), count)
}

pub(super) fn private_key_body() -> &'static str {
    "-----BEGIN RSA PRIVATE KEY-----\nMIIBOgIBAAJBAKj34GkxFhD90vcNLYLInFEX6Ppy1tPf9Cnzj4p4WGeKLs1Pt8Qu\n-----END RSA PRIVATE KEY-----"
}

#[test]
fn grf_008_private_key_mention_anchor_keeps_all_dispositions_after_reparse() {
    for (action, expected) in [
        ("confirmed", "confirmed"),
        ("false_positive", "false_positive"),
        ("fixed", "fixed"),
        ("accepted", "accepted"),
    ] {
        let w = World::new();
        let doc = w.add("私钥提及锚点换版");
        w.parse(&doc, 1, &[private_key_body()]);
        w.settle();
        let old = w.id(&doc, "plaintext_credential");
        let reason = match action {
            "false_positive" => Some("not_secret"),
            "fixed" => Some("access_restricted"),
            "accepted" => Some("business_need"),
            _ => None,
        };
        w.decide_full(
            &old,
            action,
            reason,
            Some("重解析保留备注"),
            (action == "accepted").then_some("2030-01-31"),
        );
        let before = w.show(&old)["finding"]["decisions"].clone();
        let first_seen = w.show(&old)["finding"]["first_seen"].clone();
        let evidence_count = w.show(&old)["finding"]["evidence_count"].clone();
        w.parse(&doc, 2, &["换版前置段", private_key_body()]);
        w.settle();
        let shown = w.show(&old)["finding"].clone();
        assert_eq!(shown["state"], expected, "{action} 处置应接回");
        assert_eq!(shown["decisions"], before, "{action} 的处置详情应接回");
        assert_eq!(
            shown["first_seen"], first_seen,
            "{action} 首次出现时间应保留"
        );
        assert_eq!(
            shown["evidence_count"], evidence_count,
            "{action} 证据数应保留"
        );
    }
}

#[test]
fn grf_008_private_key_and_password_return_after_document_deletion_keep_dispositions() {
    for (action, reason) in DECISIONS {
        let body = format!("{}\n{}", private_key_body(), secret(31));
        let w = World::new();
        let doc = w.add("注销后重新导入的资料");
        w.parse(&doc, 1, &["甲", &body]);
        w.settle();
        let items = command(&w.engine, "finding.list", json!({"doc":doc}))["items"]
            .as_array()
            .unwrap()
            .clone();
        assert_eq!(items.len(), 2, "私钥与普通口令各一条");
        let ids: BTreeMap<_, _> = items
            .iter()
            .map(|item| {
                let id = item["id"].as_str().unwrap().to_owned();
                let subkind = w.show(&id)["finding"]["subkind"]
                    .as_str()
                    .unwrap()
                    .to_owned();
                (subkind, id)
            })
            .collect();
        assert_eq!(ids.len(), 2, "私钥与普通口令的类型应各不相同");
        let before: BTreeMap<_, _> = ids
            .iter()
            .map(|(subkind, id)| {
                w.decide_full(
                    id,
                    action,
                    reason,
                    Some("注销重导入备注"),
                    (action == "accepted").then_some("2030-02-28"),
                );
                let finding = w.show(id)["finding"].clone();
                (
                    subkind.clone(),
                    (
                        finding["decisions"].clone(),
                        finding["first_seen"].clone(),
                        finding["evidence_count"].clone(),
                    ),
                )
            })
            .collect();
        w.delete(&doc);
        w.settle();
        let returned = w.add("注销后重新导入的资料");
        assert_eq!(returned, doc, "同一份资料应回到原资料编号");
        w.parse(&returned, 2, &["甲", &body]);
        w.settle();
        let current = command(&w.engine, "finding.list", json!({"doc":returned}))["items"]
            .as_array()
            .unwrap()
            .clone();
        assert_eq!(current.len(), 2, "清单不应同时留下旧发现和新发现");
        let current_ids: BTreeMap<_, _> = current
            .iter()
            .map(|item| {
                let id = item["id"].as_str().unwrap().to_owned();
                let subkind = w.show(&id)["finding"]["subkind"]
                    .as_str()
                    .unwrap()
                    .to_owned();
                (subkind, id)
            })
            .collect();
        assert_eq!(
            current_ids.keys().collect::<BTreeSet<_>>(),
            before.keys().collect()
        );
        for (subkind, id) in &current_ids {
            let (history, first_seen, evidence_count) = &before[subkind];
            let shown = w.show(id)["finding"].clone();
            assert_eq!(shown["state"], action, "{action} 的两类发现状态应保持不变");
            assert_eq!(shown["decisions"], *history, "{action} 的完整历史应保留");
            assert_eq!(shown["first_seen"], *first_seen, "首次出现时间应保留");
            assert_eq!(shown["evidence_count"], *evidence_count, "证据数应保留");
        }
        let stats = command(&w.engine, "finding.stats", json!({}));
        let stat_total: u64 = stats["by_type"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["count"].as_u64().unwrap())
            .sum();
        assert_eq!(stat_total, 2, "统计里每个发现只能算一条");
        let export_path = w.env.root().join(format!("reimport-{action}.json"));
        command(
            &w.engine,
            "finding.export",
            json!({
                "out": export_path,
                "format": "json",
                "rows": "finding",
                "without_values": true
            }),
        );
        let exported: Vec<Value> =
            serde_json::from_slice(&std::fs::read(export_path).unwrap()).unwrap();
        assert_eq!(exported.len(), 2, "导出里每个发现只能算一条");
        command(&w.engine, "finding.run", json!({"all":true}));
        for id in current_ids.values() {
            assert_eq!(w.state(id).0, action, "全量重算不能改变状态");
        }
    }
}

fn subject(document: &str) -> FindingEvidence {
    FindingEvidence {
        role: EvidenceRole::Subject,
        reference: EvidenceRef::Document {
            document_id: document.into(),
        },
        hidden: None,
        block_kind: None,
        subkind: None,
        source: None,
        origin: None,
        band: None,
        first_seen: None,
        retired: false,
        unavailable: false,
        unplaced: false,
    }
}

fn relation(relation_id: &str) -> FindingEvidence {
    FindingEvidence {
        role: EvidenceRole::Support,
        reference: EvidenceRef::Relation {
            relation_id: relation_id.into(),
        },
        hidden: None,
        block_kind: None,
        subkind: None,
        source: None,
        origin: None,
        band: None,
        first_seen: None,
        retired: false,
        unavailable: false,
        unplaced: false,
    }
}

fn support_document(document: &str) -> FindingEvidence {
    let mut evidence = subject(document);
    evidence.role = EvidenceRole::Support;
    evidence
}

fn support_finding(
    id: &str,
    password_document: &str,
    relations: &[&str],
) -> clairmap_rules::risk::FindingDraft {
    let mut finding = draft();
    finding.id = id.into();
    finding.evidence = std::iter::once(subject(password_document))
        .chain(relations.iter().copied().map(relation))
        .collect();
    finding.documents = [password_document.to_owned()].into_iter().collect();
    finding.evidence_count = finding.evidence.len() as u64;
    finding.document_count = 1;
    finding
}

fn insert_relation_evidence(
    world: &World,
    relation_id: &str,
    relation_type: &str,
    document: &str,
    ordinal: u32,
) {
    world
        .session
        .db
        .write(
            OpSpec::new(AuditAction::GraphProject, world.session.via),
            |tx| {
                let client = tx.client_id().to_owned();
                let now = tx.hlc_packed();
                let from = format!("ent_{:032x}", ordinal * 2 + 1);
                let to = format!("ent_{:032x}", ordinal * 2 + 2);
                tx.execute(
                    // xtask-allow(R1): 存储层回归测试必须写入真实关系表。
                    "INSERT INTO grf_relation(id,relation_type,from_basis_id,to_basis_id,from_entity_id,to_entity_id,
                     identity_attributes_json,attributes_json,state,confidence,sources_json,created_by,created_hlc)
                     VALUES (?1,?2,?3,?4,?3,?4,'[]','[]','candidate',0.9,'[\"rule\"]',?5,?6)",
                    &[
                        relation_id.into(),
                        relation_type.into(),
                        from.as_str().into(),
                        to.as_str().into(),
                        client.as_str().into(),
                        now.into(),
                    ],
                )?;
                tx.execute(
                    // xtask-allow(R1): 存储层回归测试必须写入真实关系证据表。
                    "INSERT INTO grf_relation_evidence(relation_id,mention_id,role,document_id,evidence_generation,
                     payload_revision,payload_revision_by,source,ingest_hlc,created_by,created_hlc)
                     VALUES (?1,?2,'support',?3,1,1,NULL,'rule',NULL,?4,?5)",
                    &[
                        relation_id.into(),
                        format!("mention_{ordinal:032x}").as_str().into(),
                        document.into(),
                        client.as_str().into(),
                        now.into(),
                    ],
                )?;
                Ok::<_, SqlError>(())
            },
        )
        .unwrap();
}

fn persist_support_finding(
    world: &World,
    finding: &clairmap_rules::risk::FindingDraft,
    refresh: bool,
) {
    let runtime = world.engine.runtime().unwrap();
    world
        .session
        .db
        .write(
            OpSpec::new(AuditAction::RiskAnalyze, world.session.via),
            |tx| {
                store::persist(tx, finding, "test")?;
                if refresh {
                    super::super::decision::refresh(
                        tx,
                        &world.session.id,
                        &finding.id,
                        &runtime.client,
                    )?;
                }
                Ok::<_, Error>(())
            },
        )
        .unwrap();
}

fn support_case_with_action(
    password_document: &str,
    early_support_document: Option<&str>,
    late_support_document: Option<&str>,
    old_relations: &[&str],
    new_relations: &[&str],
    action: &str,
) -> (String, u64) {
    support_case_with_action_type(
        password_document,
        early_support_document,
        late_support_document,
        old_relations,
        new_relations,
        "has_account",
        action,
    )
}

fn support_case_with_action_type(
    password_document: &str,
    early_support_document: Option<&str>,
    late_support_document: Option<&str>,
    old_relations: &[&str],
    new_relations: &[&str],
    relation_type: &str,
    action: &str,
) -> (String, u64) {
    let world = World::new();
    let password_document = world.add(password_document);
    let early_support_document = early_support_document.map(|name| world.add(name));
    let id = "fnd_f00d0000000000000000000000000001";
    for (ordinal, relation_id) in old_relations.iter().enumerate() {
        insert_relation_evidence(
            &world,
            relation_id,
            relation_type,
            early_support_document
                .as_deref()
                .unwrap_or(&password_document),
            ordinal as u32,
        );
    }
    persist_support_finding(
        &world,
        &support_finding(id, &password_document, old_relations),
        false,
    );
    let reason = match action {
        "fixed" => "access_restricted",
        "false_positive" => "not_secret",
        "accepted" => "business_need",
        _ => panic!("未知处置"),
    };
    command(
        &world.engine,
        "finding.decide",
        json!({"id":[id],"as":action,"reason":reason}),
    );
    let late_support_document = late_support_document.map(|name| world.add(name));
    for (ordinal, relation_id) in new_relations.iter().enumerate() {
        insert_relation_evidence(
            &world,
            relation_id,
            relation_type,
            late_support_document
                .as_deref()
                .or(early_support_document.as_deref())
                .unwrap_or(&password_document),
            (old_relations.len() + ordinal) as u32,
        );
    }
    persist_support_finding(
        &world,
        &support_finding(id, &password_document, new_relations),
        true,
    );
    world.state(id)
}

fn support_case(
    password_document: &str,
    early_support_document: Option<&str>,
    late_support_document: Option<&str>,
    old_relations: &[&str],
    new_relations: &[&str],
) -> (String, u64) {
    support_case_with_action(
        password_document,
        early_support_document,
        late_support_document,
        old_relations,
        new_relations,
        "fixed",
    )
}

#[test]
fn grf_007_added_host_support_keeps_disposed_state() {
    assert_eq!(
        support_case_with_action_type(
            "口令资料",
            None,
            None,
            &[],
            &["rel_f00d0000000000000000000000000001"],
            "has_account",
            "fixed",
        ),
        unchanged()
    );
}

#[test]
fn grf_007_replaced_host_support_keeps_disposed_state() {
    assert_eq!(
        support_case_with_action_type(
            "口令资料",
            None,
            None,
            &["rel_f00d0000000000000000000000000002"],
            &["rel_f00d0000000000000000000000000003"],
            "has_account",
            "fixed",
        ),
        unchanged()
    );
}

#[test]
fn grf_007_removed_host_support_keeps_disposed_state() {
    assert_eq!(
        support_case_with_action_type(
            "口令资料",
            None,
            None,
            &["rel_f00d000000000000000000000000000a"],
            &[],
            "has_account",
            "fixed",
        ),
        unchanged()
    );
}

#[test]
fn grf_007_added_account_support_keeps_disposed_state() {
    assert_eq!(
        support_case_with_action_type(
            "口令资料",
            None,
            None,
            &[],
            &["rel_f00d0000000000000000000000000004"],
            "uses_credential",
            "fixed",
        ),
        unchanged()
    );
}

#[test]
fn grf_007_cross_document_old_support_keeps_disposed_state() {
    assert_eq!(
        support_case(
            "口令资料甲",
            Some("关系资料乙"),
            None,
            &[],
            &["rel_f00d0000000000000000000000000005"],
        ),
        unchanged()
    );
}

#[test]
fn grf_007_added_document_support_keeps_disposed_state() {
    let world = World::new();
    let document = world.add("带资料编号的支持");
    let id = "fnd_f00d0000000000000000000000000009";
    persist_support_finding(&world, &support_finding(id, &document, &[]), false);
    command(
        &world.engine,
        "finding.decide",
        json!({"id":[id],"as":"fixed","reason":"access_restricted"}),
    );
    let mut second = support_finding(id, &document, &[]);
    second.evidence.push(support_document(&document));
    second.evidence_count = 2;
    persist_support_finding(&world, &second, true);
    assert_eq!(world.state(id), unchanged());
}

#[test]
fn grf_007_support_documents_keep_separate_arrival_times() {
    let world = World::new();
    let password_document = world.add("口令资料");
    let id = "fnd_f00d0000000000000000000000000018";
    persist_support_finding(&world, &support_finding(id, &password_document, &[]), false);
    command(
        &world.engine,
        "finding.decide",
        json!({"id":[id],"as":"fixed","reason":"access_restricted"}),
    );
    let first_support_document = world.add("批量支持资料甲");
    let second_support_document = world.add("批量支持资料乙");
    let mut second = draft();
    second.id = id.into();
    second.evidence = vec![
        subject(&password_document),
        support_document(&first_support_document),
        support_document(&second_support_document),
    ];
    second.documents = [
        password_document.clone(),
        first_support_document.clone(),
        second_support_document.clone(),
    ]
    .into_iter()
    .collect();
    second.evidence_count = 3;
    second.document_count = 3;
    persist_support_finding(&world, &second, true);

    let documents = BTreeSet::from([
        first_support_document.clone(),
        second_support_document.clone(),
    ]);
    let expected = world
        .session
        .db
        .read(|view| ingest::document_arrival_hlcs(view, &documents))
        .unwrap();
    assert_eq!(expected.len(), 2);
    assert_ne!(
        expected[&first_support_document],
        expected[&second_support_document]
    );
    let actual: BTreeMap<_, _> = world
        .session
        .db
        .read(|view| {
            Ok(store::evidence(view, id, "", 10_000, true)?
                .into_iter()
                .filter_map(|(_, evidence, first)| match evidence.reference {
                    EvidenceRef::Document { document_id } if document_id != password_document => {
                        Some((document_id, first))
                    }
                    _ => None,
                })
                .collect())
        })
        .unwrap();
    assert_eq!(actual, expected);
    assert_eq!(world.state(id), recurred(2));
}

#[test]
fn grf_007_all_dispositions_keep_support_only_changes() {
    for action in ["fixed", "false_positive", "accepted"] {
        for (old, new) in [
            (Vec::new(), vec!["rel_f00d0000000000000000000000000010"]),
            (vec!["rel_f00d0000000000000000000000000011"], Vec::new()),
            (
                vec!["rel_f00d0000000000000000000000000012"],
                vec!["rel_f00d0000000000000000000000000013"],
            ),
            (Vec::new(), vec!["rel_f00d0000000000000000000000000014"]),
        ] {
            let expected = (action.to_owned(), 0);
            assert_eq!(
                support_case_with_action("口令资料", None, None, &old, &new, action),
                expected,
                "处置 {action}，旧证据 {old:?}，新证据 {new:?}"
            );
        }
    }
}

#[test]
fn grf_008_late_cross_document_support_is_new_evidence() {
    assert_eq!(
        support_case(
            "口令资料甲",
            None,
            Some("处置后导入的关系资料乙"),
            &[],
            &["rel_f00d0000000000000000000000000015"],
        ),
        recurred(1)
    );
}

#[test]
fn grf_008_support_without_document_falls_back_to_now() {
    let world = World::new();
    let document = world.add("无法查资料的支持");
    let id = "fnd_f00d0000000000000000000000000016";
    persist_support_finding(&world, &support_finding(id, &document, &[]), false);
    command(
        &world.engine,
        "finding.decide",
        json!({"id":[id],"as":"fixed","reason":"access_restricted"}),
    );
    persist_support_finding(
        &world,
        &support_finding(id, &document, &["rel_f00d0000000000000000000000000017"]),
        true,
    );
    assert_eq!(world.state(id), recurred(1));
}

fn mention_subject(document: &str, mention: &str, start: u32) -> FindingEvidence {
    serde_json::from_value(json!({
        "role":"subject",
        "reference": {
            "kind":"mention",
            "mention_id":mention,
            "document_id":document,
            "block_id":"block_fixture",
            "span":{"start":start,"end":start + 4},
            "revision":{"hlc":{"wall_ms":0,"counter":0},"client_id":"fixture"}
        }
    }))
    .unwrap()
}

#[test]
fn grf_008_new_subject_in_same_document_still_recurred_once() {
    let world = World::new();
    let document = world.add("同资料新增口令位置");
    let id = "fnd_f00d0000000000000000000000000006";
    let mut first = draft();
    first.id = id.into();
    first.evidence = vec![mention_subject(&document, "mention_old", 0)];
    first.documents.insert(document.clone());
    first.evidence_count = 1;
    first.document_count = 1;
    persist_support_finding(&world, &first, false);
    command(
        &world.engine,
        "finding.decide",
        json!({"id":[id],"as":"fixed","reason":"access_restricted"}),
    );
    let mut second = first;
    second
        .evidence
        .push(mention_subject(&document, "mention_new", 20));
    second.evidence_count = 2;
    persist_support_finding(&world, &second, true);
    assert_eq!(world.state(id), recurred(1));
}

#[test]
fn grf_008_compressed_member_reimport_uses_returned_arrival_for_support() {
    use crate::modules::ingest::test_support::expand_member;

    let world = World::new();
    let outer = world.import("support-reimport.zip", b"synthetic archive");
    let document = expand_member(&world.session, &outer, "config.txt", b"support member");
    let id = "fnd_f00d0000000000000000000000000007";
    persist_support_finding(&world, &support_finding(id, &document, &[]), false);
    command(
        &world.engine,
        "finding.decide",
        json!({"id":[id],"as":"fixed","reason":"access_restricted"}),
    );
    world.delete_file(&outer);
    assert_eq!(
        expand_member(
            &world.session,
            &world.import("support-reimport.zip", b"synthetic archive"),
            "config.txt",
            b"support member"
        ),
        document
    );
    insert_relation_evidence(
        &world,
        "rel_f00d0000000000000000000000000008",
        "has_account",
        &document,
        40,
    );
    persist_support_finding(
        &world,
        &support_finding(id, &document, &["rel_f00d0000000000000000000000000008"]),
        true,
    );
    assert_eq!(world.state(id), recurred(1));
}

#[test]
fn grf_008_renumbered_evidence_keeps_every_disposition_and_first_seen() {
    let w = World::new();
    let texts: Vec<_> = (0..4)
        .map(|n| format!("username=reparse-{n}\n{}", secret(n)))
        .collect();
    let docs: Vec<_> = (0..4).map(|n| w.add(&format!("处置资料{n}"))).collect();
    for (doc, text) in docs.iter().zip(&texts) {
        w.parse(doc, 1, &[text]);
    }
    w.settle();
    let kind = "plaintext_credential";
    let ids: Vec<_> = docs.iter().map(|doc| w.id(doc, kind)).collect();
    let mut before = Vec::new();
    for (id, (action, reason)) in ids.iter().zip(DECISIONS) {
        w.decide(id, action, reason);
        let shown = w.show(id);
        before.push((w.rows(id), shown["decisions"].clone(), w.state(id)));
    }
    for generation in [2, 3] {
        let padding = format!("第 {generation} 代多读出的空话");
        for (doc, text) in docs.iter().zip(&texts) {
            w.parse(doc, generation, &[&padding, text]);
        }
        w.settle();
        if generation == 3 {
            command(&w.engine, "finding.run", json!({"all":true}));
        }
        for ((id, (rows, history, state)), doc) in ids.iter().zip(&before).zip(&docs) {
            let now = w.rows(id);
            assert!(
                now.iter()
                    .all(|(key, _)| rows.iter().all(|(k, _)| k != key)),
                "夹具要让全部证据换编号"
            );
            assert_eq!(&w.state(id), state);
            assert_eq!(&w.show(id)["decisions"], history);
            assert_eq!(now.len(), rows.len());
            let times = |rows: &[(String, i64)]| {
                let mut times: Vec<_> = rows.iter().map(|(_, first)| *first).collect();
                times.sort_unstable();
                times
            };
            assert_eq!(times(&now), times(rows), "首次出现时间应沿用");
            assert_eq!(&w.id(doc, kind), id);
        }
    }
}

#[test]
fn grf_008_renumbered_credential_reuse_stays_fixed() {
    let w = World::new();
    let texts = [0, 1].map(|n| format!("username=reuse-{n}\n{}", secret(7)));
    let docs = [w.add("复用资料甲"), w.add("复用资料乙")];
    for (doc, text) in docs.iter().zip(&texts) {
        w.parse(doc, 1, &[text]);
    }
    w.settle();
    let id = w.id(&docs[0], "password_reuse");
    let before = w.keys(&id);
    w.fix(&id);
    for (doc, text) in docs.iter().zip(&texts) {
        w.parse(doc, 2, &["多读出一段", text]);
        w.settle();
        assert_eq!(w.state(&id), unchanged());
    }
    assert!(w.keys(&id).is_disjoint(&before));
}

#[test]
fn grf_008_real_evidence_still_recurs_while_old_evidence_is_renumbered() {
    // 新资料与旧资料的重新解析在同一次计算里发生，数要与没有重新解析时一样。
    let run = |renumber: bool| {
        let w = World::new();
        let text = format!("username=added\n{}", secret(1));
        let a = w.add("旧资料");
        w.parse(&a, 1, &[&text]);
        w.settle();
        let id = w.id(&a, "plaintext_credential");
        w.fix(&id);
        if renumber {
            w.parse(&a, 2, &["多读出一段", &text]);
        }
        let b = w.add("新资料");
        w.parse(&b, 1, &["新资料的开头", &text]);
        w.settle();
        let state = w.state(&id);
        assert_eq!(state.0, "recurred");
        state
    };
    let control = run(false);
    assert!(control.1 > 0);
    assert_eq!(run(true), control);
}

#[test]
fn grf_008_one_more_occurrence_in_the_same_document_counts_once() {
    let w = World::new();
    let text = secret(2);
    let doc = w.add("多读出一处");
    w.parse(&doc, 1, &[&text]);
    w.settle();
    let id = w.id(&doc, "plaintext_credential");
    assert_eq!(w.rows(&id).len(), 1);
    w.fix(&id);
    w.parse(&doc, 2, &[&text, "中间一段", &text]);
    w.settle();
    assert_eq!(w.rows(&id).len(), 2);
    assert_eq!(w.state(&id), recurred(1));
    // 复现之后再换一次编号，还是新增 1 处。
    w.parse(&doc, 3, &["又一段", &text, "中间一段", &text]);
    w.settle();
    assert_eq!(w.state(&id), recurred(1));
    w.fix(&id);
    w.parse(&doc, 4, &["再一段", &text, "中间一段", &text]);
    w.settle();
    assert_eq!(w.state(&id), unchanged());
}

#[test]
fn grf_008_occurrence_skipped_by_one_parse_is_not_new_when_the_same_one_returns() {
    let w = World::new();
    let text = secret(3);
    let whole = [text.as_str(), "中间一段", text.as_str()];
    let doc = w.add("少读一段又读回来");
    let other = w.add("另一份资料");
    w.parse(&doc, 1, &whole);
    w.settle();
    let id = w.id(&doc, "plaintext_credential");
    w.fix(&id);
    w.parse(&doc, 2, &["少读", &text]);
    w.settle();
    assert_eq!(w.state(&id), unchanged());
    // 少掉时又处置过一次，也一样：看的是首次出现的时间。
    w.fix(&id);
    // 内容与第一代相同，编号也就相同。
    w.parse(&doc, 3, &whole);
    w.settle();
    assert_eq!(w.rows(&id).len(), 2);
    assert_eq!(w.state(&id), unchanged(), "读回来的就是以前那一处");

    w.parse(&doc, 4, &["又少读", &text]);
    w.settle();
    w.parse(&doc, 5, &whole);
    w.parse(&other, 1, &["另一份", &text]);
    w.settle();
    assert_eq!(w.state(&id), recurred(1), "读回来一处、同时真新增一处");
}

#[test]
fn grf_008_returning_occurrence_that_cannot_be_recognised_counts_as_new() {
    let w = World::new();
    let text = secret(13);
    let doc = w.add("少读一段，读回来时换了编号");
    w.parse(&doc, 1, &[&text, "中间一段", &text]);
    w.settle();
    let id = w.id(&doc, "plaintext_credential");
    w.fix(&id);
    w.parse(&doc, 2, &["少读", &text]);
    w.settle();
    w.parse(&doc, 3, &["读全", &text, "中间一段", &text]);
    w.settle();
    assert_eq!(w.state(&id), recurred(1));
    let shown = w.show(&id);
    assert_eq!(shown["unplaced_evidence"][0]["new_count"], 1);
    assert_eq!(shown["unplaced_evidence"][0]["candidate_count"], 2);
}

#[test]
fn grf_008_finding_gone_during_a_bad_parse_comes_back_unchanged() {
    let w = World::new();
    let text = secret(4);
    let doc = w.add("整份没读出来");
    w.parse(&doc, 1, &["正文", &text]);
    w.settle();
    let id = w.id(&doc, "plaintext_credential");
    w.fix(&id);
    w.parse(&doc, 2, &["这一代什么都没有"]);
    w.settle();
    w.parse(&doc, 3, &["正文", &text]);
    w.settle();
    assert_eq!(w.state(&id), unchanged());
}

#[test]
fn grf_008_many_occurrences_renumber_cleanly_and_one_more_counts_once() {
    for count in [20, 21, 200] {
        let w = World::new();
        let text = secret(5);
        let doc = w.add("处数多");
        let mut paragraphs: Vec<&str> = vec![&text; count];
        w.parse(&doc, 1, &paragraphs);
        w.settle();
        let id = w.id(&doc, "plaintext_credential");
        assert_eq!(w.rows(&id).len(), count);
        w.fix(&id);
        paragraphs.insert(0, "多读出一段");
        w.parse(&doc, 2, &paragraphs);
        w.settle();
        assert_eq!(w.state(&id), unchanged(), "{count} 处");
        paragraphs.insert(count / 2, &text);
        w.parse(&doc, 3, &paragraphs);
        w.settle();
        assert_eq!(w.rows(&id).len(), count + 1);
        assert_eq!(w.state(&id), recurred(1), "{count} 处");
    }
}

impl World {
    /// 把同一口令的一处拆出去，返回两边的实体编号。
    fn split_one(&self, finding: &str) -> (String, String) {
        let mention = self.show(finding)["evidence"][0]["reference"]["mention_id"]
            .as_str()
            .unwrap()
            .to_owned();
        self.split(finding, &mention)
    }

    fn split(&self, finding: &str, mention: &str) -> (String, String) {
        let entity = self.show(finding)["finding"]["anchor"]["key"]
            .as_str()
            .unwrap()
            .to_owned();
        let split = command(
            &self.engine,
            "entity.split",
            json!({"id":entity,"mention":[mention]}),
        );
        let new = split["basis_entity_ids"][1].as_str().unwrap().to_owned();
        (entity, new)
    }
}

#[test]
fn grf_008_withdrawn_occurrence_never_lends_its_time_to_a_new_one() {
    let w = World::new();
    let text = secret(6);
    let doc = w.add("撤下一处同时冒出一处");
    w.parse(&doc, 1, &[&text, "中间一段", &text]);
    w.settle();
    let id = w.id(&doc, "plaintext_credential");
    assert_eq!(w.rows(&id).len(), 2);
    w.fix(&id);
    w.split_one(&id);
    // 拆出去的一处按旧编号记，重新解析后两处都算在原来的口令上，其中一处是新增。
    w.parse(&doc, 2, &["换编号", &text, "中间一段", &text]);
    w.settle();
    assert_eq!(w.rows(&id).len(), 2);
    assert_eq!(w.state(&id), recurred(1));
    let shown = w.show(&id);
    let evidence = shown["evidence"].as_array().unwrap();
    assert!(
        evidence
            .iter()
            .all(|item| item["unplaced"] == true && item["first_seen"].is_null()),
        "指不准是哪一处时，两处都要列出，也不给首次出现时间"
    );
    assert_eq!(
        shown["unplaced_evidence"],
        json!([{"document_id":doc,"new_count":1,"candidate_count":2}])
    );
}

#[test]
fn grf_008_occurrence_withdrawn_after_renumbering_still_leaves_the_new_one_new() {
    let w = World::new();
    let text = secret(7);
    let doc = w.add("换了编号，算风险之前又拆出一处");
    w.parse(&doc, 1, &[&text]);
    w.settle();
    let id = w.id(&doc, "plaintext_credential");
    w.fix(&id);
    w.parse(&doc, 2, &["换编号", &text, "中间一段", &text]);
    w.publish();
    let mentions = command(
        &w.engine,
        "mention.list",
        json!({"doc":doc,"entity_type":"credential"}),
    );
    let renumbered = mentions["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["retired"] == false)
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(!w.keys(&id).iter().any(|key| key.contains(&renumbered)));
    w.split(&id, &renumbered);
    w.settle();
    assert_eq!(w.rows(&id).len(), 1);
    assert_eq!(w.state(&id), recurred(1));
}

#[test]
fn grf_008_document_deleted_and_imported_again_recurs_when_renumbered() {
    // 用户让内容离开过，回来就算复现，中间重没重算都一样。编号没变的目前仍沿用原来的时间。
    for (settled_between, renumbered) in
        [(true, true), (false, true), (true, false), (false, false)]
    {
        let w = World::new();
        let text = secret(8);
        let doc = w.add("注销后又导入");
        w.parse(&doc, 1, &["甲", &text, "中间一段", &text]);
        w.settle();
        let id = w.id(&doc, "plaintext_credential");
        w.fix(&id);
        let history = w.show(&id)["decisions"].clone();
        w.delete(&doc);
        if settled_between {
            w.settle();
        }
        assert_eq!(w.add("注销后又导入"), doc);
        let head = if renumbered { "换编号" } else { "甲" };
        w.parse(&doc, 2, &[head, &text, "中间一段", &text]);
        w.settle();
        assert_eq!(w.rows(&id).len(), 2);
        let expected = if renumbered { recurred(2) } else { unchanged() };
        let context = format!("中间算过：{settled_between}，换了编号：{renumbered}");
        assert_eq!(w.state(&id), expected, "{context}");
        assert_eq!(w.show(&id)["decisions"], history, "处置的历史还在");
        // 看过再标，之后只重新解析的照旧不变；少读过又读回来的仍只认位置。
        w.fix(&id);
        w.parse(&doc, 3, &["又换编号", &text, "中间一段", &text]);
        w.settle();
        assert_eq!(w.state(&id), unchanged(), "{context}");
        w.parse(&doc, 4, &["少读", &text]);
        w.settle();
        w.parse(&doc, 5, &["读全", &text, "中间一段", &text]);
        w.settle();
        assert_eq!(w.state(&id), recurred(1), "{context}");
    }
}

#[test]
fn grf_008_note_edited_away_and_back_recurs_when_renumbered() {
    let w = World::new();
    let text = secret(29);
    let doc = w.add("改掉又贴回");
    w.parse(&doc, 1, &["甲", &text]);
    w.settle();
    let id = w.id(&doc, "plaintext_credential");
    w.fix(&id);
    let note = w.notes.borrow()[&doc].clone();
    for (body, back) in [("先改成别的", false), ("改掉又贴回", true)] {
        let shown = command(&w.engine, "note.show", json!({"note":note}));
        let version = shown["version"]["version_id"].clone();
        let edited = command(
            &w.engine,
            "note.edit",
            json!({"note":note,"base_version":version,"text":body,"no_parse":true}),
        );
        assert_eq!(edited["document_id"] == json!(doc), back);
        if !back {
            w.settle();
            assert_eq!(w.rows(&id).len(), 0);
        }
    }
    w.parse(&doc, 2, &["换编号", &text]);
    w.settle();
    assert_eq!(w.rows(&id).len(), 1);
    assert_eq!(w.state(&id), recurred(1));
}

#[test]
fn grf_008_losing_one_of_two_origins_keeps_every_disposition() {
    // 同一份内容既有文件又有随手记，只撤下其中一个，不算离开。
    for note_leaves in [true, false] {
        let w = World::new();
        // 口令各不相同，免得四份并成一条发现。
        let text = |n: usize| format!("username=origin-{n}\n{}", secret(40 + n as u32));
        let docs = [0, 1, 2, 3].map(|n| {
            let name = format!("两个出处{n}");
            let doc = w.add(&name);
            assert_eq!(w.import(&format!("{name}.txt"), name.as_bytes()), doc);
            w.parse(&doc, 1, &["甲", &text(n)]);
            doc
        });
        w.settle();
        let ids = docs.each_ref().map(|doc| w.id(doc, "plaintext_credential"));
        for (id, (action, reason)) in ids.iter().zip(DECISIONS) {
            w.decide(id, action, reason);
        }
        let states = || ids.each_ref().map(|id| w.state(id));
        let before = states();
        let histories = ids.each_ref().map(|id| w.show(id)["decisions"].clone());
        for doc in &docs {
            if note_leaves {
                w.delete(doc);
            } else {
                w.delete_file(doc);
            }
        }
        w.settle();
        assert_eq!(states(), before, "撤下的是随手记：{note_leaves}");
        for (n, doc) in docs.iter().enumerate() {
            w.parse(doc, 2, &["换编号", &text(n)]);
        }
        w.settle();
        assert_eq!(states(), before, "换了编号，撤下的是随手记：{note_leaves}");
        for (id, history) in ids.iter().zip(&histories) {
            assert_eq!(&w.show(id)["decisions"], history);
        }
    }
}

#[test]
fn grf_008_model_evidence_survives_when_only_the_note_is_deleted() {
    // 撤下随手记时，按随手记抽出的模型结果随它一起退役，等模型按文件重跑；资料并没有离开。
    for settled_between in [false, true] {
        let w = World::new();
        let text = ("值班时重启了星原测试主机一次", "星原测试主机");
        let name = "模型证据的两个出处";
        let doc = w.add(name);
        assert_eq!(w.import("同一份内容.txt", name.as_bytes()), doc);
        let id = draft().id;
        w.parse(&doc, 1, &["说明", text.0]);
        w.publish();
        w.model_hosts(&doc, text, 1, &[1], extract::ModelPartition::Note);
        w.publish();
        w.persist_model(&doc);
        assert_eq!(w.rows(&id).len(), 2, "资料与模型提及各一条");
        w.fix(&id);

        w.delete(&doc);
        w.publish();
        if settled_between {
            w.persist_model(&doc);
            assert_eq!(w.rows(&id).len(), 1, "模型还没有按文件重跑");
        }
        w.parse(&doc, 2, &["换编号", text.0]);
        w.publish();
        w.model_hosts(&doc, text, 2, &[1], extract::ModelPartition::Text);
        w.publish();
        w.persist_model(&doc);
        assert_eq!(w.rows(&id).len(), 2);
        assert_eq!(w.state(&id), unchanged(), "中间算过：{settled_between}");
    }
}

#[test]
fn grf_008_model_evidence_deleted_by_an_old_version_before_calculation_recurs() {
    // 旧版里注销以后没算风险就升级：升级后头一次计算才撤下证据，也按离开过算。
    let w = World::new();
    let text = ("值班时重启了星原测试主机一次", "星原测试主机");
    let name = "旧版注销、没算就升级";
    let doc = w.add(name);
    let id = draft().id;
    let persist = || {
        use clairmap_contracts::finding::{AnchorKind, FindingAnchor};
        let anchor = FindingAnchor {
            kind: AnchorKind::Document,
            key: doc.clone(),
        };
        w.persist_model_at(&doc, anchor);
    };
    w.parse(&doc, 1, &["说明", text.0]);
    w.publish();
    w.model_hosts(&doc, text, 1, &[1], extract::ModelPartition::Note);
    w.publish();
    persist();
    assert_eq!(w.rows(&id).len(), 2, "资料与模型提及各一条");
    w.fix(&id);

    w.delete(&doc);
    w.as_left_by_old_version();
    assert_eq!(w.rows(&id).len(), 2, "旧版还没把证据撤下");
    w.settle();
    assert_eq!(w.rows(&id).len(), 0);

    assert_eq!(w.add(name), doc);
    w.parse(&doc, 2, &["换编号", text.0]);
    w.publish();
    w.model_hosts(&doc, text, 2, &[1], extract::ModelPartition::Note);
    w.publish();
    persist();
    assert_eq!(w.rows(&id).len(), 2);
    assert_eq!(w.state(&id), recurred(1));
}

#[test]
fn grf_008_archive_deleted_and_imported_again_treats_members_like_single_files() {
    use crate::modules::ingest::test_support::expand_member;
    for (renumbered, elsewhere) in [(true, false), (false, false), (true, true)] {
        let w = World::new();
        let text = secret(32);
        let archive = ("资料.zip", b"synthetic archive".as_slice());
        let body = "压缩包里的配置".as_bytes();
        let outer = w.import(archive.0, archive.1);
        let doc = expand_member(&w.session, &outer, "目录/配置.txt", body);
        if elsewhere {
            assert_eq!(w.import("另外一份.txt", body), doc);
        }
        w.parse(&doc, 1, &["甲", &text]);
        w.settle();
        let id = w.id(&doc, "plaintext_credential");
        w.fix(&id);
        w.delete_file(&outer);
        w.settle();
        assert_eq!(w.rows(&id).len(), usize::from(elsewhere));
        assert_eq!(w.import(archive.0, archive.1), outer);
        assert_eq!(
            expand_member(&w.session, &outer, "目录/配置.txt", body),
            doc
        );
        w.parse(&doc, 2, &[if renumbered { "换编号" } else { "甲" }, &text]);
        w.settle();
        assert_eq!(w.rows(&id).len(), 1);
        let left = renumbered && !elsewhere;
        assert_eq!(
            w.state(&id),
            if left { recurred(1) } else { unchanged() },
            "换了编号：{renumbered}，另有出处：{elsewhere}"
        );
    }
}

#[test]
fn grf_008_scan_deleted_while_recognition_was_skipped_recurs_when_it_returns() {
    // 识别关着，用户又注销了，再导入：按用户让它离开过算。旧版里这样做过的也一样。
    for old_version in [false, true] {
        let w = World::new();
        let text = secret(30);
        let doc = w.add("关着识别又注销");
        w.parse(&doc, 1, &["第一页", &text]);
        w.settle();
        let id = w.id(&doc, "plaintext_credential");
        w.fix(&id);
        w.tamper("UPDATE rsk_finding_evidence SET payload=json_set(payload,'$.origin','ocr')");
        w.parse(&doc, 2, &["别的页照常有字"]);
        // xtask-allow(R1): 只在测试里造“识别关着”的状态，夹具没有写质量标记的入口。
        w.tamper("UPDATE prs_result SET quality='[\"ocr_skipped\"]' WHERE state='current'");
        w.settle();
        w.delete(&doc);
        w.settle();
        if old_version {
            w.as_left_by_old_version();
        }
        w.add("关着识别又注销");
        w.parse(&doc, 3, &["第五页", &text]);
        w.settle();
        assert_eq!(w.state(&id), recurred(1), "旧版做的：{old_version}");
    }
}

#[test]
fn grf_008_scanned_occurrence_returns_by_count_only_when_recognition_was_skipped() {
    for (skipped, expected) in [(true, unchanged()), (false, recurred(1))] {
        let w = World::new();
        let text = secret(14);
        let doc = w.add("扫描件");
        w.parse(&doc, 1, &["第一页", &text]);
        w.settle();
        let id = w.id(&doc, "plaintext_credential");
        w.fix(&id);
        // 夹具只会写文本块，这里把来源改成识别文字。
        w.tamper("UPDATE rsk_finding_evidence SET payload=json_set(payload,'$.origin','ocr')");
        w.parse(&doc, 2, &["别的页照常有字"]);
        if skipped {
            // xtask-allow(R1): 只在测试里造“识别关着”的状态，夹具没有写质量标记的入口。
            w.tamper("UPDATE prs_result SET quality='[\"ocr_skipped\"]' WHERE state='current'");
        }
        w.settle();
        w.parse(&doc, 3, &["第五页", &text]);
        w.settle();
        assert_eq!(w.state(&id), expected, "识别没做：{skipped}");
    }
}

#[test]
fn grf_008_merged_then_separated_findings_keep_their_dispositions() {
    let w = World::new();
    let texts = [secret(15), secret(16)];
    let docs = [w.add("甲"), w.add("乙")];
    for (doc, text) in docs.iter().zip(&texts) {
        w.parse(doc, 1, &["正文", text]);
    }
    w.settle();
    let ids = docs.each_ref().map(|doc| w.id(doc, "plaintext_credential"));
    ids.iter().for_each(|id| w.fix(id));
    let entity = |id: &String| w.show(id)["finding"]["anchor"]["key"].clone();
    let pair = json!({"a":entity(&ids[0]),"b":entity(&ids[1])});
    let merged = command(&w.engine, "entity.merge", pair);
    let root = merged["canonical_entity_ids"][0].clone();
    w.settle();
    for (doc, text) in docs.iter().zip(&texts) {
        w.parse(doc, 2, &["换编号", "多一段", text]);
    }
    w.settle();
    let kept = w.id(&docs[0], "plaintext_credential");
    assert_eq!(kept, w.id(&docs[1], "plaintext_credential"), "已经合成一条");
    assert_eq!(w.state(&kept), unchanged());
    let evidence = w.show(&kept)["evidence"].clone();
    assert_eq!(evidence.as_array().unwrap().len(), 2);
    let mention = evidence[1]["reference"]["mention_id"].clone();
    // 拆出的一处换了新的实体编号，成为另一条发现；留下的一条处置照旧。
    command(
        &w.engine,
        "entity.split",
        json!({"id":root,"mention":[mention]}),
    );
    w.settle();
    let list = command(&w.engine, "finding.list", json!({}));
    let mut states: Vec<_> = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["type"] == "plaintext_credential")
        .map(|item| item["state"].as_str().unwrap())
        .collect();
    states.sort_unstable();
    states.dedup();
    assert_eq!(
        states,
        ["fixed", "new"],
        "拆出的是新的一条，已处置的不变复现"
    );
    assert_eq!(w.state(&kept), unchanged());
}

impl World {
    pub(super) fn tamper(&self, sql: &str) {
        self.session.db.tamper_for_tests(sql).unwrap();
    }

    pub(super) fn delete(&self, doc: &str) {
        let note = self.notes.borrow()[doc].clone();
        command(&self.engine, "note.delete", json!({"note":note,"yes":true}));
    }

    /// 改写成旧版留下的样子：换编号当成新增写入，规则指纹也是旧的。
    fn as_left_by_old_version(&self) {
        for sql in [
            "UPDATE rsk_finding_evidence SET last_seen=created_hlc WHERE last_seen<=0",
            "UPDATE rsk_finding_evidence AS e SET created_hlc=last_seen WHERE deleted=0 AND EXISTS(
               SELECT 1 FROM rsk_finding_evidence o WHERE o.finding_id=e.finding_id
                 AND o.deleted=1 AND o.updated_hlc=e.last_seen)",
            "UPDATE rsk_finding SET fingerprint='old'",
            "UPDATE rsk_finding_evidence SET absent=NULL",
        ] {
            self.session.db.tamper_for_tests(sql).unwrap();
        }
    }
}

#[test]
fn grf_008_upgrade_recovers_findings_that_an_old_version_marked_recurred() {
    let w = World::new();
    let same = secret(9);
    let more = secret(10);
    let docs = [w.add("只换了编号"), w.add("同时多出一处")];
    w.parse(&docs[0], 1, &["甲", &same]);
    w.parse(&docs[1], 1, &["乙", &more]);
    w.settle();
    let ids = docs.each_ref().map(|doc| w.id(doc, "plaintext_credential"));
    for id in &ids {
        w.fix(id);
    }
    w.parse(&docs[0], 2, &["甲又一段", &same]);
    w.parse(&docs[1], 2, &["乙又一段", &more, "中间一段", &more]);
    w.settle();
    w.as_left_by_old_version();
    assert_eq!(w.state(&ids[0]), recurred(1));
    assert_eq!(w.state(&ids[1]), recurred(2));

    command(&w.engine, "finding.run", json!({"all":true}));
    assert_eq!(w.state(&ids[0]), unchanged(), "只换编号的认回");
    assert_eq!(w.state(&ids[1]), recurred(2), "处数对不上的不猜");
}

#[test]
fn grf_008_reparse_right_after_upgrade_recovers_and_keeps_the_disposition() {
    let w = World::new();
    let text = secret(11);
    let doc = w.add("先升级再重新解析");
    w.parse(&doc, 1, &["甲", &text]);
    w.settle();
    let id = w.id(&doc, "plaintext_credential");
    w.fix(&id);
    w.parse(&doc, 2, &["甲又一段", &text]);
    w.settle();
    w.as_left_by_old_version();
    assert_eq!(w.state(&id), recurred(1));
    w.parse(&doc, 3, &["甲再一段", &text]);
    w.settle();
    command(&w.engine, "finding.run", json!({"all":true}));
    assert_eq!(w.state(&id), unchanged());
}

#[test]
fn grf_008_model_occurrence_waits_for_the_model_to_run_again() {
    let w = World::new();
    let label = "星原测试主机";
    let line = "值班时重启了星原测试主机一次";
    let doc = w.add("模型抽出一处");
    // 模型重跑：在当前一代里写回同一处。
    let model = |generation: u32, seqs: &[usize]| {
        w.model_hosts(
            &doc,
            (line, label),
            generation,
            seqs,
            extract::ModelPartition::Note,
        );
    };
    let persist = || w.persist_model(&doc);
    let id = draft().id;
    w.parse(&doc, 1, &["说明", line]);
    w.publish();
    model(1, &[1]);
    w.publish();
    persist();
    assert_eq!(w.rows(&id).len(), 2, "资料与模型提及各一条");
    w.fix(&id);

    w.parse(&doc, 2, &["换编号", line]);
    w.publish();
    persist();
    assert_eq!(w.rows(&id).len(), 1, "模型还没有重跑");
    assert_eq!(w.state(&id), unchanged());
    persist();
    model(2, &[1]);
    w.publish();
    persist();
    assert_eq!(w.rows(&id).len(), 2);
    assert_eq!(w.state(&id), unchanged(), "模型重跑后还是原来那一处");

    w.parse(&doc, 3, &["再换编号", line, "隔一段", line]);
    w.publish();
    persist();
    model(3, &[1, 3]);
    w.publish();
    persist();
    assert_eq!(w.state(&id), recurred(1), "多出来的一处照旧提示");
}

#[test]
fn grf_008_rule_update_does_not_undo_a_correct_recurrence() {
    let w = World::new();
    let text = secret(17);
    let doc = w.add("新版判对的复现");
    w.parse(&doc, 1, &[&text, "中间一段", &text]);
    w.settle();
    let id = w.id(&doc, "plaintext_credential");
    w.fix(&id);
    w.parse(&doc, 2, &["少读", &text]);
    w.settle();
    w.parse(&doc, 3, &["读全", &text, "中间一段", &text]);
    w.settle();
    assert_eq!(w.state(&id), recurred(1));
    w.tamper("UPDATE rsk_finding SET fingerprint='old'");
    command(&w.engine, "finding.run", json!({"all":true}));
    assert_eq!(w.state(&id), recurred(1), "只认回旧版写的行");
}

#[test]
fn grf_008_export_marks_evidence_like_the_detail_view() {
    let w = World::new();
    let text = secret(18);
    let doc = w.add("导出与详情");
    w.parse(&doc, 1, &[&text, "中间一段", &text]);
    w.settle();
    let id = w.id(&doc, "plaintext_credential");
    w.fix(&id);
    w.parse(&doc, 2, &["少读", &text]);
    w.settle();
    w.parse(&doc, 3, &["读全", &text, "中间一段", &text]);
    w.settle();
    let dir = tempfile::tempdir().unwrap();
    let marks = |items: Vec<Value>| -> BTreeSet<String> {
        items
            .iter()
            .map(|item| {
                format!(
                    "{} {} {}",
                    item["reference"]["mention_id"], item["unplaced"], item["first_seen"]
                )
            })
            .collect()
    };
    let compare = |name: &str| {
        let file = dir.path().join(name);
        command(
            &w.engine,
            "finding.export",
            json!({"out":file,"format":"json","rows":"evidence","without_values":true}),
        );
        let rows: Vec<Value> = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        let exported = rows
            .iter()
            .filter(|row| row["id"] == id.as_str())
            .map(|row| row["evidence"].clone())
            .collect();
        let shown = w.show(&id)["evidence"].as_array().unwrap().clone();
        assert_eq!(shown.len(), 2);
        assert_eq!(marks(exported), marks(shown.clone()));
        shown.iter().filter(|item| item["unplaced"] == true).count()
    };
    assert_eq!(compare("before.json"), 2, "两处都指不准");
    w.fix(&id);
    assert_eq!(compare("after.json"), 0, "再处置以后不再提示");
}

#[test]
fn grf_008_skipped_recognition_returns_after_another_document_was_calculated() {
    let w = World::new();
    let text = secret(19);
    let docs = [w.add("先算的一份"), w.add("扫描的一份")];
    w.parse(&docs[0], 1, &["甲", &text]);
    w.parse(&docs[1], 1, &["第一页", &text]);
    w.settle();
    let id = w.id(&docs[0], "plaintext_credential");
    assert_eq!(w.rows(&id).len(), 2);
    w.fix(&id);
    w.tamper(&format!(
        "UPDATE rsk_finding_evidence SET payload=json_set(payload,'$.origin','ocr') WHERE document_id='{}'",
        docs[1]
    ));
    w.parse(&docs[1], 2, &["别的页照常有字"]);
    w.tamper(&format!(
        // xtask-allow(R1): 只在测试里造“识别关着”的状态，夹具没有写质量标记的入口。
        "UPDATE prs_result SET quality='[\"ocr_skipped\"]' WHERE state='current' AND document_id='{}'",
        docs[1]
    ));
    w.settle();
    assert_eq!(w.rows(&id).len(), 1);
    // 补做已经抽取完、还没算，另一份资料先把这条发现算了一遍。
    w.parse(&docs[1], 3, &["第五页", &text]);
    w.publish();
    w.tamper(&format!(
        // xtask-allow(R1): 只取抽取时刻的最大值，用来造先后次序。
        "UPDATE rsk_finding_evidence SET last_seen=(SELECT max(coalesce(updated_hlc,created_hlc))+1 FROM ext_mention)
         WHERE finding_id='{id}'"
    ));
    w.settle();
    assert_eq!(w.rows(&id).len(), 2);
    assert_eq!(w.state(&id), unchanged());
}

#[test]
fn grf_008_document_deleted_right_after_upgrade_recurs_when_it_returns() {
    let w = World::new();
    let text = secret(20);
    let doc = w.add("旧版错成复现，升级后先注销");
    w.parse(&doc, 1, &["甲", &text]);
    w.settle();
    let id = w.id(&doc, "plaintext_credential");
    w.fix(&id);
    w.parse(&doc, 2, &["甲又一段", &text]);
    w.settle();
    w.as_left_by_old_version();
    assert_eq!(w.state(&id), recurred(1));
    w.delete(&doc);
    w.settle();
    w.add("旧版错成复现，升级后先注销");
    w.parse(&doc, 3, &["再导入", &text]);
    w.settle();
    assert_eq!(w.state(&id), recurred(1));
}

#[test]
fn grf_008_rows_of_an_old_version_are_recovered_only_once() {
    let w = World::new();
    let text = secret(21);
    let doc = w.add("只认回一次");
    w.parse(&doc, 1, &["甲", &text]);
    w.settle();
    let id = w.id(&doc, "plaintext_credential");
    w.fix(&id);
    w.parse(&doc, 2, &["甲又一段", &text]);
    w.settle();
    w.as_left_by_old_version();
    let old = || {
        w.session
            .db
            .read(|view| {
                view.query_i64(
                    "SELECT count(*) FROM rsk_finding_evidence WHERE absent IS NULL",
                    &[],
                )
            })
            .unwrap()
    };
    assert_ne!(old(), 0);
    command(&w.engine, "finding.run", json!({"all":true}));
    assert_eq!(w.state(&id), unchanged());
    assert_eq!(old(), 0, "认回以后不再是空");
    // 同样的时刻痕迹出现在新版写的行上，不再认回。
    w.tamper(
        "UPDATE rsk_finding_evidence SET last_seen=created_hlc WHERE last_seen=0;
         UPDATE rsk_finding_evidence AS e SET created_hlc=last_seen WHERE deleted=0;
         UPDATE rsk_finding_evidence AS o SET updated_hlc=(SELECT max(e.created_hlc)
           FROM rsk_finding_evidence e WHERE e.finding_id=o.finding_id AND e.deleted=0) WHERE deleted=1;
         UPDATE rsk_finding SET fingerprint='old'",
    );
    command(&w.engine, "finding.run", json!({"all":true}));
    assert_eq!(w.state(&id), recurred(1));
}

impl World {
    /// 模型在这一代的这些段里各抽出一处主机名。`text` 是整行与其中的主机名。
    fn model_hosts(
        &self,
        doc: &str,
        text: (&str, &str),
        generation: u32,
        seqs: &[usize],
        partition: extract::ModelPartition,
    ) {
        use clairmap_contracts::{common::Span, ontology::EntityType};

        let start = text.0.find(text.1).unwrap() as u32;
        self.session
            .db
            .write(
                OpSpec::new(AuditAction::GraphProject, self.session.via),
                |tx| {
                    let blocks =
                        parse::ir_blocks_after(&tx.query_view(), doc, generation, None, 9)?;
                    let source: Vec<_> = seqs
                        .iter()
                        .map(|seq| extract::SourceMention {
                            block_seq: blocks[*seq].seq,
                            block_id: blocks[*seq].block_id.clone(),
                            span: Span {
                                start,
                                end: start + text.1.len() as u32,
                            },
                            kind: EntityType::Host,
                            column: None,
                            template: "note_extract.entities".into(),
                            template_version: 1,
                            model: "fixture".into(),
                            tier: "1A".into(),
                        })
                        .collect();
                    assert!(extract::replace_source_mentions(
                        tx,
                        extract::SourceReplacement {
                            document_id: doc,
                            parse_generation: generation,
                            partition,
                            mentions: &source,
                            collect_terms: false,
                            column_hints: &[],
                        },
                        Some(&graph::invalidate_document)
                    )?);
                    Ok::<_, SqlError>(())
                },
            )
            .unwrap();
    }

    /// 按当前有效的模型提及重写这条发现，另带一条不变的资料证据。
    fn persist_model(&self, doc: &str) {
        self.persist_model_at(doc, draft().anchor);
    }

    /// 同上，另指定挂在哪里。正式计算只撤下挂在资料、实体或目标上的，挂在项目上的另走一路。
    fn persist_model_at(&self, doc: &str, anchor: clairmap_contracts::finding::FindingAnchor) {
        use clairmap_contracts::{
            common::Hlc,
            finding::{EvidenceRef, FindingType},
            location::EvidenceRevision,
            ontology::Source,
        };

        self.session
            .db
            .write(
                OpSpec::new(AuditAction::RiskAnalyze, self.session.via),
                |tx| {
                    let mut finding = draft();
                    finding.finding_type = FindingType::SensitiveHiddenContent;
                    finding.anchor = anchor.clone();
                    finding.evidence.push(evidence(doc));
                    for item in extract::graph_mentions(&tx.query_view(), doc, 100)? {
                        if item.source != Source::Model {
                            continue;
                        }
                        let mut one = evidence(doc);
                        one.reference = EvidenceRef::Mention {
                            mention_id: item.id.clone(),
                            document_id: doc.to_owned(),
                            block_id: item.block_id.clone(),
                            span: item.span,
                            revision: EvidenceRevision {
                                hlc: Hlc {
                                    wall_ms: 0,
                                    counter: 0,
                                },
                                client_id: "fixture".into(),
                            },
                        };
                        finding.evidence.push(one);
                    }
                    store::persist(tx, &finding, "test")?;
                    Ok::<_, Error>(())
                },
            )
            .unwrap();
    }

    /// 表头分析在这一代的这些列里各抽出一处，列号从 0 起。
    fn model_columns(&self, doc: &str, columns: &[usize]) {
        use clairmap_contracts::{common::Span, ontology::EntityType};
        self.session
            .db
            .write(
                OpSpec::new(AuditAction::GraphProject, self.session.via),
                |tx| {
                    let blocks = parse::ir_blocks_after(&tx.query_view(), doc, 1, None, 9)?;
                    let source: Vec<_> = columns
                        .iter()
                        .map(|column| {
                            let cell = &blocks[3 + column];
                            extract::SourceMention {
                                block_seq: cell.seq,
                                block_id: cell.block_id.clone(),
                                span: Span {
                                    start: 0,
                                    end: cell.text.len() as u32,
                                },
                                kind: EntityType::Person,
                                column: Some(extract::ColumnSource {
                                    header_id: blocks[1 + column].block_id.clone(),
                                    label: "person".into(),
                                    signals: Default::default(),
                                }),
                                template: "header_map.columns".into(),
                                template_version: 1,
                                model: "fixture".into(),
                                tier: "1A".into(),
                            }
                        })
                        .collect();
                    assert!(extract::replace_source_mentions(
                        tx,
                        extract::SourceReplacement {
                            document_id: doc,
                            parse_generation: 1,
                            partition: extract::ModelPartition::Header,
                            mentions: &source,
                            collect_terms: false,
                            column_hints: &[],
                        },
                        Some(&graph::invalidate_document)
                    )?);
                    Ok::<_, SqlError>(())
                },
            )
            .unwrap();
        self.publish();
    }

    /// 旧版里重新解析过一次，换编号当成新增写入，随后注销，两行都已撤下。
    fn as_deleted_by_old_version(&self) {
        self.tamper(
            "UPDATE rsk_finding_evidence AS e SET created_hlc=(SELECT max(o.updated_hlc)
               FROM rsk_finding_evidence o WHERE o.finding_id=e.finding_id AND o.last_seen=0)
             WHERE last_seen<>0;
             UPDATE rsk_finding_evidence SET last_seen=created_hlc WHERE last_seen<=0;
             UPDATE rsk_finding_evidence SET absent=NULL;
             UPDATE rsk_finding SET fingerprint='old'",
        );
    }
}

#[test]
fn grf_008_revoked_header_column_never_lends_its_time_to_a_new_one() {
    use clairmap_contracts::ir::BlockKind;

    // 先算一次再冒出另一处；同一次里撤一处、冒一处；旧版撤列没留记号，只能看先后。
    // 整条发现先撤下、以后才冒出另一处的也算。
    for (settled_between, marked, retired) in [
        (true, true, false),
        (false, true, false),
        (true, false, false),
        (true, true, true),
        (true, false, true),
    ] {
        let w = World::new();
        let doc = w.add("两列都写着同一个人");
        let cell = |row, column| BlockKind::TableCell {
            row,
            column,
            row_span: 1,
            col_span: 1,
        };
        let name = "林若溪";
        graph::stage_model_blocks(
            &w.session,
            &doc,
            1,
            false,
            &[
                (
                    None,
                    BlockKind::Table {
                        rows: 2,
                        columns: 2,
                    },
                    "",
                ),
                (Some(0), cell(0, 0), "接收人"),
                (Some(0), cell(0, 1), "经办人"),
                (Some(0), cell(1, 0), name),
                (Some(0), cell(1, 1), name),
            ],
        );
        w.publish();
        w.model_columns(&doc, &[0]);
        w.persist_model(&doc);
        let id = draft().id;
        assert_eq!(w.rows(&id).len(), 2, "资料与模型提及各一条");
        w.fix(&id);
        let header = w
            .session
            .db
            .read(|view| parse::ir_blocks_after(view, &doc, 1, None, 9))
            .unwrap()[1]
            .block_id
            .clone();
        let done = command(
            &w.engine,
            "llm.column-revoke",
            json!({"document":doc,"header":header}),
        );
        assert_eq!(done["retired"], 1, "{done}");
        w.publish();
        if !marked {
            // xtask-allow(R1): 只在测试里去掉撤列的记号，造旧版留下的样子。
            w.tamper("DELETE FROM sys_meta WHERE key LIKE 'llm:header_revocation_v1:%'");
        }
        if retired {
            w.session
                .db
                .write(OpSpec::new(AuditAction::RiskAnalyze, w.session.via), |tx| {
                    store::retire(tx, &id)
                })
                .unwrap();
            assert_eq!(w.rows(&id).len(), 0);
        } else if settled_between {
            w.persist_model(&doc);
            assert_eq!(w.rows(&id).len(), 1);
            assert_eq!(w.state(&id), unchanged());
        }
        w.model_columns(&doc, &[1]);
        w.persist_model(&doc);
        assert_eq!(w.rows(&id).len(), 2);
        assert_eq!(
            w.state(&id),
            recurred(1),
            "中间算过：{settled_between}，有记号：{marked}，整条撤下：{retired}"
        );
    }
}

#[test]
fn grf_008_document_deleted_by_an_old_version_and_imported_after_upgrade() {
    // 旧版里已处置再注销；旧版先错成“复现”再注销。升级后再导入，编号全换，都算复现。
    for wrong in [false, true] {
        let w = World::new();
        let text = secret(22);
        let doc = w.add("旧版里就注销了");
        w.parse(&doc, 1, &["甲", &text]);
        w.settle();
        let id = w.id(&doc, "plaintext_credential");
        w.fix(&id);
        if wrong {
            w.parse(&doc, 2, &["甲又一段", &text]);
            w.settle();
        }
        w.delete(&doc);
        w.settle();
        if wrong {
            w.as_deleted_by_old_version();
        } else {
            w.as_left_by_old_version();
        }
        w.add("旧版里就注销了");
        w.parse(&doc, 3, &["再导入", &text]);
        w.settle();
        assert_eq!(w.rows(&id).len(), 1);
        assert_eq!(w.state(&id), recurred(1), "旧版错成复现：{wrong}");
        w.fix(&id);
        w.parse(&doc, 4, &["再导入", &text, "真新增", &text]);
        w.settle();
        assert_eq!(w.state(&id), recurred(1), "旧版错成复现：{wrong}");
    }
}

#[test]
fn grf_008_scan_left_without_recognition_by_an_old_version_returns_after_upgrade() {
    // 分得清是识别关着的才认；只是那一代没读到的照旧提醒，不猜。
    for (skipped, expected) in [(true, unchanged()), (false, recurred(1))] {
        let w = World::new();
        let text = secret(23);
        let doc = w.add("旧版里关着识别重新解析");
        w.parse(&doc, 1, &["第一页", &text]);
        w.settle();
        let id = w.id(&doc, "plaintext_credential");
        w.fix(&id);
        w.tamper("UPDATE rsk_finding_evidence SET payload=json_set(payload,'$.origin','ocr')");
        w.parse(&doc, 2, &["别的页照常有字"]);
        if skipped {
            // xtask-allow(R1): 只在测试里造“识别关着”的状态，夹具没有写质量标记的入口。
            w.tamper("UPDATE prs_result SET quality='[\"ocr_skipped\"]' WHERE state='current'");
        }
        w.settle();
        w.as_left_by_old_version();
        w.parse(&doc, 3, &["第五页", &text]);
        w.settle();
        assert_eq!(w.state(&id), expected, "识别没做：{skipped}");
    }
}

#[test]
fn grf_008_old_skipped_scan_that_lost_one_of_two_origins_reminds_once() {
    // 已知限制，不是漏改：旧版没留下足够的痕迹，分不清资料离没离开过，宁可多提醒一次，不漏。
    let w = World::new();
    let text = secret(33);
    let name = "旧版关着识别，又撤掉一个出处";
    let doc = w.add(name);
    assert_eq!(w.import("同一份内容.txt", name.as_bytes()), doc);
    w.parse(&doc, 1, &["第一页", &text]);
    w.settle();
    let id = w.id(&doc, "plaintext_credential");
    w.fix(&id);
    w.tamper("UPDATE rsk_finding_evidence SET payload=json_set(payload,'$.origin','ocr')");
    w.parse(&doc, 2, &["别的页照常有字"]);
    // xtask-allow(R1): 只在测试里造“识别关着”的状态，夹具没有写质量标记的入口。
    w.tamper("UPDATE prs_result SET quality='[\"ocr_skipped\"]' WHERE state='current'");
    w.settle();
    w.delete_file(&doc);
    w.settle();
    w.as_left_by_old_version();
    w.parse(&doc, 3, &["第五页", &text]);
    w.settle();
    assert_eq!(w.state(&id), recurred(1), "多提醒一次");
    w.fix(&id);
    w.parse(&doc, 4, &["又换编号", &text]);
    w.settle();
    assert_eq!(w.state(&id), unchanged(), "再标一次以后不再提醒");
}

#[test]
fn grf_008_rejected_value_confirmed_after_a_reparse_counts_as_new() {
    let w = World::new();
    let text = secret(24);
    let doc = w.add("先驳回，再重新解析，再确认");
    w.parse(&doc, 1, &["甲", &text]);
    w.settle();
    let id = w.id(&doc, "plaintext_credential");
    let entity = w.show(&id)["finding"]["anchor"]["key"].clone();
    w.fix(&id);
    command(&w.engine, "entity.reject", json!({"id":entity}));
    w.settle();
    w.parse(&doc, 2, &["甲又一段", &text]);
    w.settle();
    command(&w.engine, "entity.confirm", json!({"id":entity}));
    w.settle();
    assert_eq!(w.rows(&id).len(), 1);
    assert_eq!(w.state(&id), recurred(1), "驳回的一处不拿来抵");
}

#[test]
fn grf_008_upgrade_does_not_recover_from_an_occurrence_the_user_split_off() {
    let w = World::new();
    let text = secret(25);
    let doc = w.add("旧版同一次里换编号又拆出一处");
    w.parse(&doc, 1, &[&text]);
    w.settle();
    let id = w.id(&doc, "plaintext_credential");
    w.fix(&id);
    w.parse(&doc, 2, &["换编号", &text, "中间一段", &text]);
    w.publish();
    let mentions = command(
        &w.engine,
        "mention.list",
        json!({"doc":doc,"entity_type":"credential"}),
    );
    let renumbered = mentions["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["retired"] == false)
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    w.split(&id, &renumbered);
    w.settle();
    w.as_left_by_old_version();
    command(&w.engine, "finding.run", json!({"all":true}));
    assert_eq!(w.rows(&id).len(), 1);
    assert_eq!(w.state(&id), recurred(1));
}

#[test]
fn grf_008_calculation_killed_halfway_continues_with_the_same_result() {
    let w = World::new();
    let texts = [secret(26), secret(27)];
    let docs = [w.add("先写的一份"), w.add("写到一半的一份")];
    for (doc, text) in docs.iter().zip(&texts) {
        w.parse(doc, 1, &["甲", text]);
    }
    w.settle();
    let ids = docs.each_ref().map(|doc| w.id(doc, "plaintext_credential"));
    for id in &ids {
        w.fix(id);
    }
    let before = ids.each_ref().map(|id| w.rows(id));
    // 第一份只换编号，第二份另多一处。
    w.parse(&docs[0], 2, &["甲又一段", &texts[0]]);
    w.parse(&docs[1], 2, &["甲又一段", &texts[1], "真新增", &texts[1]]);
    w.publish();
    // 证据行已改、发现还没写完时出错，整批退回。
    w.tamper(
        "CREATE TRIGGER rsk_fixture_kill BEFORE UPDATE OF deleted ON rsk_finding_evidence
         WHEN NEW.deleted=1 BEGIN SELECT RAISE(ABORT,'fixture'); END",
    );
    assert!(w.engine.run_command("finding.run", json!({})).is_err());
    for (id, rows) in ids.iter().zip(&before) {
        assert_eq!(&w.rows(id), rows, "写到一半的要整批退回");
        assert_eq!(w.state(id), unchanged());
    }
    w.tamper("DROP TRIGGER rsk_fixture_kill");
    // 出错的那份记成失败待办，要重试才接着算。
    for args in [json!({"retry_failed":true}), json!({})] {
        let run = command(&w.engine, "finding.run", args);
        assert_eq!(run["caught_up"], true, "两份都要算完：{run}");
        assert_eq!(w.state(&ids[0]), unchanged());
        assert_eq!(w.state(&ids[1]), recurred(1));
    }
}

#[test]
fn grf_008_split_before_calculation_then_merged_back_reminds_once_more() {
    // 已知限制：宁可多提醒一次。
    let w = World::new();
    let text = secret(28);
    let doc = w.add("换编号后拆出，算过再并回");
    w.parse(&doc, 1, &["甲", &text, "中间一段", &text]);
    w.settle();
    let id = w.id(&doc, "plaintext_credential");
    w.fix(&id);
    w.parse(&doc, 2, &["换编号", &text, "中间一段", &text]);
    w.publish();
    let mentions = command(
        &w.engine,
        "mention.list",
        json!({"doc":doc,"entity_type":"credential"}),
    );
    let renumbered = mentions["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["retired"] == false)
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let (entity, new) = w.split(&id, &renumbered);
    w.settle();
    assert_eq!(w.state(&id), unchanged());
    command(
        &w.engine,
        "entity.merge",
        json!({"a":entity,"b":new,"current":true}),
    );
    w.settle();
    assert_eq!(w.state(&id), recurred(1));
}

fn stage_password_table(world: &World, doc: &str, generation: u32, rows: &[(&str, &str)]) {
    let cells: Vec<_> = std::iter::once(["账号", "密码"])
        .chain(rows.iter().map(|&(user, password)| [user, password]))
        .collect();
    stage_risk_table(world, doc, generation, &cells);
}

fn stage_risk_table<const N: usize>(world: &World, doc: &str, generation: u32, rows: &[[&str; N]]) {
    use clairmap_contracts::ir::BlockKind;

    let mut blocks = vec![(
        None,
        BlockKind::Table {
            rows: rows.len() as u32,
            columns: N as u32,
        },
        "",
    )];
    for (row, fields) in rows.iter().enumerate() {
        for (column, &text) in fields.iter().enumerate() {
            blocks.push((
                Some(0),
                BlockKind::TableCell {
                    row: row as u32,
                    column: column as u32,
                    row_span: 1,
                    col_span: 1,
                },
                text,
            ));
        }
    }
    graph::stage_model_blocks(&world.session, doc, generation, false, &blocks);
}

fn password_findings(world: &World, doc: &str) -> Vec<(String, String, u64, bool, f64)> {
    let list = command(&world.engine, "finding.list", json!({"doc":doc}));
    let mut findings: Vec<_> = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            let show = world.show(item["id"].as_str().unwrap());
            let accounts = ["impact", "non_client_impact"]
                .into_iter()
                .flat_map(|key| show[key].as_array().unwrap())
                .filter(|entry| entry["reference"]["role"] == "account")
                .count() as u64;
            (
                item["type"].as_str().unwrap().to_owned(),
                item["severity"].as_str().unwrap().to_owned(),
                accounts,
                item["example_only"].as_bool().unwrap(),
                item["score"].as_f64().unwrap(),
            )
        })
        .collect();
    findings.sort_by(|a, b| {
        (&a.0, &a.1, a.2, a.3)
            .cmp(&(&b.0, &b.1, b.2, b.3))
            .then_with(|| a.4.total_cmp(&b.4))
    });
    findings
}

#[test]
fn grf_002_password_table_notes_match_the_masked_example() {
    let world = World::new();
    let mask_doc = world.add("虚构的星号台账");
    let rows = |value| [("root", value), ("admin", value), ("demo_ops", value)];
    stage_password_table(&world, &mask_doc, 1, &rows("******"));
    let cases = [
        "无",
        "暂无",
        "-",
        "--",
        "—",
        "——",
        "/",
        "已修改",
        "已更改",
        "已更换",
        "已改",
        "已重置",
        "已交接",
        "未启用",
        "不适用",
        "走统一登录",
        "统一登录",
        "单点登录",
        "同堡垒机",
        "同域账号",
        "动态口令",
        "动态令牌",
        "短信验证码",
        "见密码本",
        "详见密码库",
        "参见口令本",
        "请见台账",
        "存于表",
        "存放于附件",
        "保存在附表",
        "见附录",
        "见备注",
        "见文档",
        "见手册",
        "见说明",
        "见工单",
        "见保险柜",
        "见信封",
        "见邮件",
        "见系统",
        "见平台",
        "见堡垒机",
        "见密码.xlsx",
        "详见密码.docx",
        "参见密码.pdf",
        "请见密码.txt",
        "见工单INC20260912",
        "见表3",
        "见附表（2）",
        "（IT托管）",
        "已交给李四",
        "已移交管理员",
        "已转交张三",
        "( 同堡垒机 )",
        "见2026年度生产环境密码本",
        "已交给IT2组",
        "  （\u{3000}无\u{3000}）  ",
        "已移交",
        "已转交",
        "见口令库",
        "见OA系统",
        "见IT部密码本",
        "见2026年台账",
        "见《应急交接表》",
        "见交接用登记表3",
        "见交接用账号表",
        "见交接用密码表",
        "见交接用口令表",
        "见交接用资产表",
        "见交接用信息表",
        "见交接用明细表",
        "见交接用汇总表",
        "见交接用交接表",
        "见交接用权限表",
        "见交接用总表",
        "见工单inc20260912",
        "见表３",
        "见工单（AB-123-456）",
        "见工单(ab#123-456)",
        "见密码本123456789012",
        "见表1-1234567890123",
        "见最新管理项目交接清单2026年第三次修订最终确认版.xlsx",
        "见server01.xlsx",
        "见Kx7mQ2p.xlsx",
        "见交接.v2.xlsx",
        "存于交接.xls",
        "参见交接.doc",
        "保存在交接.csv",
        "已交给(IT-2)",
        "(IT-2)托管",
        "Ab12龙Cd34托管",
        "已交给李四Ab12龙Cd34",
        "已交给李四123456",
    ];
    let docs: Vec<_> = cases
        .iter()
        .enumerate()
        .map(|(i, value)| {
            let doc = world.add(&format!("虚构的口令台账 {i}"));
            stage_password_table(&world, &doc, 1, &rows(value));
            doc
        })
        .collect();
    world.settle();
    let masked = password_findings(&world, &mask_doc);
    assert!(
        masked
            .iter()
            .any(|x| x.0 == "plaintext_credential" && x.1 == "medium" && x.3)
    );
    assert!(
        masked
            .iter()
            .any(|x| x.0 == "privileged_account_exposure" && x.1 == "low")
    );
    assert!(masked.iter().all(|x| matches!(
        x.0.as_str(),
        "plaintext_credential" | "privileged_account_exposure"
    )));

    let mut max_score_delta = 0.0f64;
    for (doc, value) in docs.iter().zip(cases) {
        let actual = password_findings(&world, doc);
        assert_eq!(actual.len(), masked.len(), "{value}");
        for (a, b) in actual.iter().zip(&masked) {
            assert_eq!((&a.0, &a.1, a.2, a.3), (&b.0, &b.1, b.2, b.3), "{value}");
            let delta = (a.4 - b.4).abs();
            assert!(delta <= 0.2, "{value}: {} != {}", a.4, b.4);
            max_score_delta = max_score_delta.max(delta);
        }
    }
    eprintln!(
        "说明格对照 {} 组，最大分差 {max_score_delta:.6}",
        cases.len()
    );
}

#[test]
fn grf_002_confirmed_password_notes_do_not_count_as_bulk_credentials() {
    // 不同说明分开归并。六种已确认的说明超过集中存放的计数门槛。
    let world = World::new();
    let different = [
        ("root", "见密码本"),
        ("admin", "无"),
        ("demo_a", "已修改"),
        ("demo_b", "单点登录"),
        ("demo_c", "动态令牌"),
        ("demo_d", "已交给李四"),
    ];
    let doc = world.add("虚构的混排口令台账");
    stage_password_table(&world, &doc, 1, &different);
    world.settle();
    let page = command(
        &world.engine,
        "entity.list",
        json!({"doc":doc,"type":["credential"]}),
    );
    let entities = page["items"].as_array().unwrap();
    assert_eq!(entities.len(), different.len());
    for entity in entities {
        command(&world.engine, "entity.confirm", json!({"id":entity["id"]}));
    }
    world.settle();
    let confirmed = command(
        &world.engine,
        "entity.list",
        json!({"doc":doc,"type":["credential"],"state":"confirmed"}),
    );
    assert_eq!(
        confirmed["items"].as_array().unwrap().len(),
        different.len()
    );
    let findings = password_findings(&world, &doc);
    assert_eq!(
        findings
            .iter()
            .filter(|x| x.0 == "plaintext_credential" && x.1 == "medium" && x.3)
            .count(),
        different.len()
    );
    assert!(findings.iter().all(|x| matches!(
        x.0.as_str(),
        "plaintext_credential" | "privileged_account_exposure"
    )));
}

#[test]
fn grf_002_password_note_column_matches_ten_masked_cells() {
    let world = World::new();
    let masked = world.add("星号口令列");
    let notes = world.add("工单说明列");
    for (doc, value) in [(&masked, "******"), (&notes, "见工单INC20260912")] {
        let rows: Vec<_> = std::iter::once(["登录密码"])
            .chain(std::iter::repeat_n([value], 10))
            .collect();
        stage_risk_table(&world, doc, 1, &rows);
    }
    world.settle();
    let left = password_findings(&world, &masked);
    let right = password_findings(&world, &notes);
    assert_eq!(left.len(), 1);
    assert_eq!(left.len(), right.len());
    assert_eq!(
        (&left[0].0, &left[0].1, left[0].2, left[0].3),
        (&right[0].0, &right[0].1, right[0].2, right[0].3)
    );
    assert!(
        (left[0].4 - right[0].4).abs() <= 0.2,
        "{} != {}",
        left[0].4,
        right[0].4
    );
    eprintln!(
        "十格口令列的分数，星号 {:.6}，说明 {:.6}",
        left[0].4, right[0].4
    );
}

#[test]
fn grf_002_password_note_file_keeps_two_accounts_and_dispositions() {
    let world = World::new();
    let doc = world.add("两台机器的虚构台账");
    let table = |value| {
        [
            ["账号", "密码", "管理地址"],
            ["root", value, "10.0.0.1"],
            ["root", value, "10.0.0.2"],
        ]
    };
    stage_risk_table(&world, &doc, 1, &table("******"));
    world.settle();
    let masked = password_findings(&world, &doc);
    let privileged = || {
        command(&world.engine, "finding.list", json!({"doc":doc}))["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| item["type"] == "privileged_account_exposure")
            .map(|item| item["id"].as_str().unwrap().to_owned())
            .collect::<BTreeSet<_>>()
    };
    let ids = privileged();
    assert_eq!(ids.len(), 2);
    let decisions: Vec<_> = ids
        .iter()
        .map(|id| {
            world.decide_full(
                id,
                "false_positive",
                Some("not_secret"),
                Some("已核对原记录"),
                None,
            );
            let history = world.show(id)["decisions"].clone();
            assert!(history.to_string().contains("已核对原记录"));
            history
        })
        .collect();
    stage_risk_table(&world, &doc, 2, &table("见密码.xlsx"));
    world.settle();
    assert_eq!(privileged(), ids);
    let current = password_findings(&world, &doc);
    assert_eq!(masked.len(), current.len());
    for (a, b) in masked.iter().zip(&current) {
        assert_eq!((&a.0, &a.1, a.2, a.3), (&b.0, &b.1, b.2, b.3));
        assert!((a.4 - b.4).abs() <= 0.2);
    }
    eprintln!("同名账号各自保留发现，{} 条高权限发现", ids.len());
    for (id, history) in ids.iter().zip(decisions) {
        let shown = world.show(id);
        assert_eq!(shown["finding"]["state"], "false_positive");
        assert_eq!(shown["decisions"], history);
    }
}
