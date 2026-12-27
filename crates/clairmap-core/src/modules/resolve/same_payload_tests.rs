//! 同一提及只换了修订、没换内容时，人工决定依据的证据仍然有效（ontology.md“证据”）。

use std::collections::BTreeSet;

use clairmap_contracts::entity::{
    DecisionEvidenceRef, DecisionIdentity, DecisionIdentitySupport, DecisionPayload,
    DecisionRevision, DecisionSupportMove, DecisionSupportRole, EntityIdentityKind,
};
use clairmap_contracts::ir::BlockKind;
use clairmap_contracts::ontology::{EntityType, Source};
use clairmap_rules::engine::confidence::ModelColumnSignals;
use serde_json::{Value, json};

use super::decision::{self, VerifiedDecision};
use super::intent::EntityDecisionError;
use super::manual::moved_witness;
use super::publish::same_payload;
use super::replay::{self, ReplayInput};
use crate::Engine;
use crate::infra::db::SqlError;
use crate::modules::extract::{
    self, ColumnHint, ColumnSource, ModelPartition, SourceMention, SourceReplacement,
};
use crate::modules::ingest::test_support::{TestProject, write_tx};
use crate::modules::{graph, parse};

mod forecast;
mod reregister;

const NAMES: [&str; 3] = ["林知遥", "周望舒", "陈砚秋"];

fn ok(engine: &Engine, command: &str, args: Value) -> Value {
    let reply = crate::commands::with_test_read_budget(None, || engine.run_command(command, args))
        .unwrap_or_else(|error| panic!("{command}: {error}"));
    assert!(reply.error.is_none(), "{command}: {:?}", reply.error);
    reply.data
}

fn code(kind: EntityType) -> String {
    serde_json::to_value(kind)
        .unwrap()
        .as_str()
        .unwrap()
        .to_owned()
}

/// 一张带“接收人”列的表。词典开着时，同一格另有一条不带列分数的规则提及。
struct Sheet {
    kind: EntityType,
    project: TestProject,
    engine: Engine,
    doc: String,
    header: String,
    cells: Vec<(u32, String, String)>,
    note: Value,
}

impl Sheet {
    fn new(names: &[&str], dictionary: bool) -> Self {
        let sheet = Self::bare(names, dictionary);
        // 登记之前：表头提及已有，规则提及还没有列分数。
        sheet.replace(1, true, false);
        sheet.publish();
        sheet
    }

    /// 还没分析过表头，只可能有规则提及。
    fn bare(names: &[&str], dictionary: bool) -> Self {
        Self::of(EntityType::Person, names, dictionary)
    }

    fn of(kind: EntityType, names: &[&str], dictionary: bool) -> Self {
        let project = TestProject::new();
        let engine = project.env.engine();
        {
            let path = project.env.root().join("people.dict.toml");
            let mut body = String::from(
                "format_version = 1\nid = \"example.people\"\nname = \"虚构人员\"\nversion = \"1.0.0\"\n\
                 kind = \"keywords\"\nproduces = ",
            );
            body.push_str(&format!("\"{}\"\n", code(kind)));
            for name in names {
                body.push_str(&format!("\n[[entries]]\nkey = \"{name}\"\n"));
            }
            std::fs::write(&path, body).unwrap();
            if dictionary {
                ok(
                    &engine,
                    "dict.import",
                    json!({"path":path,"to_project":true}),
                );
            }
        }
        let note = ok(
            &engine,
            "note.add",
            json!({"text":names.join("\n"),"no_parse":true}),
        );
        let mut sheet = Self {
            kind,
            doc: note["document_id"].as_str().unwrap().to_owned(),
            project,
            engine,
            header: String::new(),
            cells: Vec::new(),
            note: note["note_id"].clone(),
        };
        sheet.stage(1, names);
        sheet.publish();
        sheet
    }

    fn stage(&mut self, generation: u32, names: &[&str]) {
        let cell = |row| BlockKind::TableCell {
            row,
            column: 0,
            row_span: 1,
            col_span: 1,
        };
        let mut blocks = vec![
            (
                None,
                BlockKind::Table {
                    rows: names.len() as u32 + 1,
                    columns: 1,
                },
                "",
            ),
            (Some(0), cell(0), "接收人"),
        ];
        blocks.extend(
            names
                .iter()
                .enumerate()
                .map(|(row, name)| (Some(0), cell(row as u32 + 1), *name)),
        );
        graph::stage_model_blocks(&self.project.session, &self.doc, generation, false, &blocks);
        let blocks = self
            .project
            .session
            .db
            .read(|view| {
                parse::ir_blocks_after(view, &self.doc, generation, None, blocks.len() as u32)
            })
            .unwrap();
        self.header = blocks[1].block_id.clone();
        self.cells = blocks[2..]
            .iter()
            .map(|block| (block.seq, block.block_id.clone(), block.text.clone()))
            .collect();
        ok(&self.engine, "extract.run", json!({}));
    }

    fn replace(&self, generation: u32, present: bool, scored: bool) {
        let mentions: Vec<_> = self
            .cells
            .iter()
            .filter(|_| present)
            .map(|(seq, block, raw)| SourceMention {
                block_seq: *seq,
                block_id: block.clone(),
                span: clairmap_contracts::common::Span {
                    start: 0,
                    end: raw.len() as u32,
                },
                kind: self.kind,
                column: Some(ColumnSource {
                    header_id: self.header.clone(),
                    label: code(self.kind),
                    signals: ModelColumnSignals::default(),
                }),
                template: "header_map.columns".into(),
                template_version: 1,
                model: "fixture".into(),
                tier: "1A".into(),
            })
            .collect();
        let hints: Vec<_> = scored
            .then(|| ColumnHint {
                header_id: self.header.clone(),
                label: code(self.kind),
            })
            .into_iter()
            .collect();
        write_tx(&self.project.session, |tx| {
            assert!(extract::replace_source_mentions(
                tx,
                SourceReplacement {
                    document_id: &self.doc,
                    parse_generation: generation,
                    partition: ModelPartition::Header,
                    mentions: &mentions,
                    collect_terms: false,
                    column_hints: &hints,
                },
                Some(&graph::invalidate_document),
            )?);
            Ok::<_, SqlError>(())
        });
    }

    /// 命中缓存的重跑：同一批表头提及，另给规则提及加列分数。
    fn rerun(&self) {
        self.replace(1, true, true);
        self.publish();
    }

    fn revoke(&self) {
        let retired = write_tx(&self.project.session, |tx| {
            extract::revoke_model_column(
                tx,
                &self.doc,
                &self.header,
                Some(&graph::invalidate_document),
            )
        });
        assert_eq!(retired, self.cells.len() as u64);
        self.publish();
    }

    #[track_caller]
    fn publish(&self) {
        ok(&self.engine, "extract.run", json!({}));
        let projection = &ok(&self.engine, "entity.list", json!({}))["projection"];
        assert_eq!(projection["state"], "current", "{projection}");
    }

    fn mentions(&self) -> Vec<extract::GraphMention> {
        self.project
            .session
            .db
            .read(|view| extract::graph_mentions(view, &self.doc, 5000))
            .unwrap()
            .into_iter()
            .filter(|m| m.entity_type == self.kind)
            .collect()
    }

    fn mention(&self, raw: &str, source: Source) -> extract::GraphMention {
        self.mentions()
            .into_iter()
            .find(|m| m.raw == raw && m.source == source)
            .unwrap_or_else(|| panic!("缺少 {source:?} 提及"))
    }

    fn register(&self, raw: &str) -> String {
        self.register_from(raw, Source::Model)
    }

    fn register_from(&self, raw: &str, source: Source) -> String {
        let mention = self.mention(raw, source);
        let created = ok(&self.engine, "entity.create", json!({"mention":mention.id}));
        let id = created["basis_entity_ids"][0].as_str().unwrap().to_owned();
        ok(&self.engine, "entity.confirm", json!({"id":id}));
        id
    }

    /// 只改一条提及的可变列，修订照常更换。
    fn touch(&self, mention: &str, change: &str) {
        touch(&self.project, mention, change);
    }

    fn show(&self, id: &str) -> Value {
        ok(&self.engine, "entity.show", json!({"id":id}))
    }

    /// 详情按证据、别名、成员分段翻页；取全部别名。
    fn alias_retired(&self, id: &str, alias: &Value) -> Option<bool> {
        pages(&self.engine, id)
            .iter()
            .flat_map(|page| page["aliases"].as_array().unwrap())
            .find(|a| a["id"] == *alias)
            .map(|a| a["retired"].as_bool().unwrap())
    }

    #[track_caller]
    fn assert_alive(&self, id: &str, step: &str) {
        let shown = self.show(id);
        assert_eq!(shown["entity"]["id"], id, "{step}");
        assert_eq!(shown["entity"]["state"], "confirmed", "{step}");
        assert_eq!(shown["entity"]["retired"], false, "{step}：人员不应退役");
        assert!(
            shown["evidence"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["retired"] == false),
            "{step}：至少一条有效证据"
        );
    }

    fn people(&self) -> BTreeSet<String> {
        ok(&self.engine, "entity.list", json!({"type":"person"}))["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap().to_owned())
            .collect()
    }
}

fn both_orders(revoke_first: bool) {
    let sheet = Sheet::new(&NAMES[..1], true);
    let rule = sheet.mention(NAMES[0], Source::Rule);
    assert!(
        !rule
            .attributes
            .iter()
            .any(|a| a.name == "_clairmap_column_score_v1"),
        "登记时规则提及还没有列分数"
    );
    let id = sheet.register(NAMES[0]);
    assert_eq!(sheet.show(&id)["evidence"].as_array().unwrap().len(), 2);
    for revoke in [revoke_first, !revoke_first] {
        let step = if revoke {
            sheet.revoke();
            "撤销列"
        } else {
            sheet.rerun();
            "重跑表头"
        };
        assert_eq!(sheet.people(), [id.clone()].into(), "{step}之后人员数");
        sheet.assert_alive(&id, step);
    }
    assert!(sheet.mention(NAMES[0], Source::Rule).revision > rule.revision);
}

fn touch(project: &TestProject, mention: &str, change: &str) {
    write_tx(&project.session, |tx| {
        let (by, hlc) = (tx.client_id().to_owned(), tx.hlc_packed());
        let sql = format!(
            // xtask-allow(R1): 测试单独改一列；生产里这几列由抽取模块一起写。
            "UPDATE ext_mention SET {change}, updated_by=?2, updated_hlc=?3 WHERE mention_id=?1"
        );
        assert_eq!(
            tx.execute(&sql, &[mention.into(), by.as_str().into(), hlc.into()])?,
            1
        );
        Ok::<_, SqlError>(())
    });
}

fn pages(engine: &Engine, id: &str) -> Vec<Value> {
    let mut pages = vec![ok(engine, "entity.show", json!({"id":id}))];
    while let Some(cursor) = pages.last().unwrap().get("next_cursor").cloned() {
        pages.push(ok(engine, "entity.show", json!({"id":id,"cursor":cursor})));
    }
    pages
}

#[test]
fn ers_005_llm_006_person_survives_column_revoke_then_header_rerun() {
    both_orders(true);
}

#[test]
fn ers_005_llm_006_person_survives_header_rerun_then_column_revoke() {
    both_orders(false);
}

#[test]
fn ers_005_confidence_only_change_keeps_the_registered_person() {
    let sheet = Sheet::new(&NAMES[..1], false);
    let id = sheet.register(NAMES[0]);
    let before = sheet.mention(NAMES[0], Source::Model);
    sheet.touch(&before.id, "confidence=0.61");
    // 对同一人的确认会重新发布这份资料。
    ok(&sheet.engine, "entity.confirm", json!({"id":id}));
    sheet.assert_alive(&id, "只改置信度");
    assert!(sheet.mention(NAMES[0], Source::Model).revision > before.revision);
}

#[test]
fn ers_005_column_score_only_change_keeps_the_registered_person() {
    let sheet = Sheet::new(&NAMES[..1], false);
    let id = sheet.register(NAMES[0]);
    let before = sheet.mention(NAMES[0], Source::Model);
    sheet.touch(
        &before.id,
        "attributes=json_insert(attributes,'$[#]',json('{\"name\":\"_clairmap_column_score_v1\",\"value\":\"{}\"}'))",
    );
    ok(&sheet.engine, "entity.confirm", json!({"id":id}));
    sheet.assert_alive(&id, "只改列分数");
}

#[test]
fn ers_005_same_content_revival_restores_the_registered_person() {
    let sheet = Sheet::new(&NAMES[..1], false);
    let id = sheet.register(NAMES[0]);
    sheet.revoke();
    // 唯一的提及退役、还没复活：不能算支持。
    assert!(sheet.people().is_empty());
    let retired = sheet.show(&id);
    assert_eq!(retired["entity"]["retired"], true);
    assert_eq!(retired["entity"]["state"], "confirmed");
    sheet.rerun();
    assert_eq!(sheet.people(), [id.clone()].into());
    sheet.assert_alive(&id, "同内容复活");
}

#[test]
fn ers_004_manual_alias_survives_a_score_change() {
    let sheet = Sheet::new(&NAMES[..2], false);
    let id = sheet.register(NAMES[0]);
    let alias = sheet.mention(NAMES[1], Source::Model);
    let added = ok(
        &sheet.engine,
        "entity.alias-add",
        json!({"id":id,"mention":alias.id}),
    );
    let live = |sheet: &Sheet| sheet.alias_retired(&id, &added["alias_id"]) == Some(false);
    assert!(live(&sheet));
    sheet.touch(&alias.id, "confidence=0.61");
    ok(&sheet.engine, "entity.confirm", json!({"id":id}));
    assert!(live(&sheet), "提及只改了分数，人工别名应保留");
    ok(
        &sheet.engine,
        "entity.alias-remove",
        json!({"id":id,"alias":added["alias_id"]}),
    );
    assert!(!live(&sheet));
}

/// 主机清单里一台已确认的主机：项目、主机编号、它的提及。
fn confirmed_host() -> (TestProject, String, extract::GraphMention) {
    let project = TestProject::new();
    let engine = project.env.engine();
    let note = ok(
        &engine,
        "note.add",
        json!({"text":"主机清单","no_parse":true}),
    );
    let doc = note["document_id"].as_str().unwrap().to_owned();
    let cell = |row, column| BlockKind::TableCell {
        row,
        column,
        row_span: 1,
        col_span: 1,
    };
    graph::stage_model_blocks(
        &project.session,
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
            (Some(0), cell(0, 0), "主机名"),
            (Some(0), cell(0, 1), "IP 地址"),
            (Some(0), cell(1, 0), "fixtureapp01"),
            (Some(0), cell(1, 1), "10.0.0.8"),
        ],
    );
    ok(&engine, "extract.run", json!({}));
    let listed = ok(&engine, "entity.list", json!({"type":"host"}));
    let host = &listed["items"][0];
    assert_eq!(host["identity_kind"], "record_scoped");
    let host = host["id"].as_str().unwrap().to_owned();
    ok(&engine, "entity.confirm", json!({"id":host}));
    let mention = project
        .session
        .db
        .read(|view| extract::graph_mentions(view, &doc, 100))
        .unwrap()
        .into_iter()
        .find(|m| m.entity_type == EntityType::Host)
        .unwrap();
    (project, host, mention)
}

#[test]
fn ers_005_scored_record_host_cannot_be_registered_twice() {
    let (project, _, mention) = confirmed_host();
    let engine = project.env.engine();
    touch(&project, &mention.id, "confidence=0.61");
    let refused = engine.run_command("entity.create", json!({"mention":mention.id}));
    assert_eq!(
        refused.err().map(|error| error.code),
        Some(clairmap_contracts::cli::ErrorCode::Conflict),
        "已确认的主机只改了分数，同一提及不能再登记成另一个"
    );
}

/// 主机失去记录角色、已经退役，提及还在：可以登记成人工实体；角色恢复后也只有登记的那一个。
#[test]
fn ers_005_retired_record_host_yields_its_mention_to_a_registration() {
    let (project, host, mention) = confirmed_host();
    let engine = project.env.engine();
    let hosts = || -> Vec<String> {
        ok(&engine, "entity.list", json!({"type":"host"}))["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap().to_owned())
            .collect()
    };
    touch(&project, &mention.id, "attributes='[]'");
    ok(&engine, "entity.confirm", json!({"id":host}));
    assert!(hosts().is_empty(), "没有记录角色就不再是记录范围主机");
    let created = ok(&engine, "entity.create", json!({"mention":mention.id}));
    let registered = created["basis_entity_ids"][0].as_str().unwrap().to_owned();
    assert_eq!(hosts(), std::slice::from_ref(&registered));
    let attributes = serde_json::to_string(&mention.attributes).unwrap();
    touch(
        &project,
        &mention.id,
        &format!("attributes='{}'", attributes.replace('\'', "''")),
    );
    ok(&engine, "entity.confirm", json!({"id":registered}));
    assert_eq!(hosts(), [registered], "角色恢复后不能变成两台");
}

fn person_mentions(sheet: &Sheet, raw: &str) -> Vec<String> {
    sheet
        .mentions()
        .into_iter()
        .filter(|m| m.raw == raw)
        .map(|m| m.id)
        .collect()
}

fn merge(sheet: &Sheet, a: &str, b: &str) -> String {
    let merged = ok(
        &sheet.engine,
        "entity.merge",
        json!({"a":a,"b":b,"current":true}),
    );
    merged["canonical_entity_ids"][0]
        .as_str()
        .unwrap()
        .to_owned()
}

fn split(sheet: &Sheet, id: &str, mentions: &[String]) -> String {
    let result = ok(
        &sheet.engine,
        "entity.split",
        json!({"id":id,"mention":mentions,"current":true}),
    );
    result["basis_entity_ids"][1].as_str().unwrap().to_owned()
}

fn decisions(sheet: &Sheet) -> Vec<VerifiedDecision> {
    let signer = &sheet.project.runtime.client;
    sheet
        .project
        .session
        .db
        .read(|view| {
            Ok(decision::load(view, &sheet.project.project_id, |client| {
                (client == signer.client_id()).then(|| signer.signing_public_key())
            })
            .unwrap())
        })
        .unwrap()
}

/// 决定里出现过的全部证据引用。
fn references(value: &Value, out: &mut Vec<DecisionEvidenceRef>) {
    match value {
        Value::Object(map) if map.contains_key("mention_id") && map.contains_key("revision") => {
            let found = serde_json::from_value(value.clone()).unwrap();
            if !out.contains(&found) {
                out.push(found);
            }
        }
        Value::Object(map) => map.values().for_each(|v| references(v, out)),
        Value::Array(items) => items.iter().for_each(|v| references(v, out)),
        _ => {}
    }
}

/// 换决定与证据的到达次序，重放结果都一样。
fn assert_order_free(sheet: &Sheet) {
    let mut signed = decisions(sheet);
    let mut evidence = Vec::new();
    for item in &signed {
        references(
            &serde_json::to_value(item.envelope()).unwrap(),
            &mut evidence,
        );
    }
    let relations = BTreeSet::new();
    let run = |evidence: &[DecisionEvidenceRef], signed: &[VerifiedDecision]| {
        replay::replay(
            ReplayInput {
                identities: &[],
                evidence,
                relations: &relations,
            },
            signed,
        )
        .unwrap()
    };
    let first = run(&evidence, &signed);
    signed.reverse();
    evidence.reverse();
    assert!(first == run(&evidence, &signed));
    signed.rotate_left(2);
    assert!(first == run(&evidence, &signed));
    assert!(
        first
            .outcomes
            .values()
            .all(|o| !matches!(o, replay::Outcome::Pending))
    );
}

/// 界面与命令行能看到的人员全貌，重开前后逐字比较。
fn picture(engine: &Engine, ids: &[&str]) -> Value {
    let mut shown: Vec<_> = ids.iter().map(|id| pages(engine, id)).collect();
    // 游标绑定审计序号，被拒绝的操作也记审计；它不是图谱内容。
    for page in shown.iter_mut().flatten() {
        page.as_object_mut().unwrap().remove("next_cursor");
    }
    json!([ok(engine, "entity.list", json!({"type":"person"})), shown])
}

fn live_mentions(sheet: &Sheet, id: &str) -> BTreeSet<String> {
    sheet.show(id)["evidence"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["retired"] == false)
        .map(|e| e["mention_id"].as_str().unwrap().to_owned())
        .collect()
}

/// 每份决定里，一个身份的一个槽带了几个修订。
fn witness_counts(payload: &DecisionPayload) -> Vec<usize> {
    let DecisionPayload::Split { original, .. } = payload else {
        return Vec::new();
    };
    original
        .iter()
        .flat_map(|identity| {
            let mut slots = std::collections::BTreeMap::<_, usize>::new();
            for support in &identity.supports {
                *slots.entry(&support.evidence.mention_id).or_default() += 1;
            }
            slots.into_values().collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn ers_005_scored_people_merge_and_split_twice_with_stable_replay() {
    let sheet = Sheet::new(&NAMES, true);
    let ids = NAMES.map(|name| sheet.register(name));
    sheet.rerun();
    let root = merge(&sheet, &ids[0], &ids[1]);
    let second = person_mentions(&sheet, NAMES[1]);
    assert_eq!(second.len(), 2);
    let moved = split(&sheet, &root, &second);
    assert_eq!(
        live_mentions(&sheet, &moved),
        second.iter().cloned().collect()
    );
    let signed = decisions(&sheet);
    let last = signed.last().unwrap().envelope();
    // 只有规则提及改过分，只给搬走的那一条补见证。
    assert_eq!(witness_counts(&last.payload).iter().sum::<usize>(), 5);
    assert_order_free(&sheet);

    // 第二轮：再改分，把拆出的一方与第三人合回去，再把两人依次拆开。
    sheet.revoke();
    sheet.rerun();
    let root = merge(&sheet, &moved, &ids[2]);
    let again = split(&sheet, &root, &second);
    let signed = decisions(&sheet);
    let DecisionPayload::Split { moves, .. } = &signed.last().unwrap().envelope().payload else {
        panic!("拆分决定")
    };
    assert!(moves.iter().all(|m| m.previous_operation_id.is_some()));
    assert_eq!(
        live_mentions(&sheet, &again),
        second.iter().cloned().collect()
    );
    let root = merge(&sheet, &again, &ids[2]);
    let third = person_mentions(&sheet, NAMES[2]);
    let apart = split(&sheet, &root, &third);
    assert_eq!(
        live_mentions(&sheet, &apart),
        third.iter().cloned().collect()
    );
    assert_order_free(&sheet);

    let people = sheet.people();
    assert_eq!(people.len(), 3);
    let ids: Vec<_> = people.iter().map(String::as_str).collect();
    let before = picture(&sheet.engine, &ids);
    let reopened = sheet.project.env.engine();
    assert_eq!(before, picture(&reopened, &ids));
    // 重放再发布一次也不变。
    ok(&reopened, "extract.run", json!({"doc":sheet.doc}));
    assert_eq!(sheet.people(), people);
    assert_eq!(
        live_mentions(&sheet, &apart),
        third.iter().cloned().collect()
    );
}

#[test]
fn ers_005_revived_mention_follows_the_side_its_twin_was_split_to() {
    let sheet = Sheet::new(&NAMES[..2], true);
    let ids = [0, 1].map(|n| sheet.register(NAMES[n]));
    sheet.revoke();
    let root = merge(&sheet, &ids[0], &ids[1]);
    // 表头提及此时已退役，只拆得到同一格的规则提及。
    let moved = split(&sheet, &root, &person_mentions(&sheet, NAMES[1]));
    sheet.rerun();
    for (id, name) in [(&root, NAMES[0]), (&moved, NAMES[1])] {
        let expected: BTreeSet<_> = person_mentions(&sheet, name).into_iter().collect();
        assert_eq!(expected.len(), 2);
        assert_eq!(live_mentions(&sheet, id), expected);
    }
    assert_eq!(sheet.people().len(), 2);
}

/// 停用或重新启用人员词典并重抽这份资料；规则提及随之退役或复活。
fn dictionary(sheet: &Sheet, enabled: bool) {
    if enabled {
        let path = sheet.project.env.root().join("people.dict.toml");
        ok(
            &sheet.engine,
            "dict.import",
            json!({"path":path,"to_project":true}),
        );
    } else {
        ok(
            &sheet.engine,
            "dict.remove",
            json!({"id":"example.people","from_project":true}),
        );
    }
    ok(&sheet.engine, "extract.run", json!({"doc":sheet.doc}));
    sheet.publish();
}

/// 让一种来源的提及全部退役或复活。
fn switch(sheet: &Sheet, source: Source, alive: bool) {
    match (source, alive) {
        (Source::Model, true) => sheet.rerun(),
        (Source::Model, false) => sheet.revoke(),
        (_, alive) => dictionary(sheet, alive),
    }
}

/// 拆分时 `absent` 来源的提及已退役，只签得到另一来源的那条；之后不论哪条退役、复活、改分，
/// 被拆出的人的提及都不能算到合并方名下。
fn split_side_keeps_its_slot(absent: Source, present: Source) {
    let sheet = Sheet::new(&NAMES[..2], true);
    let ids = [0, 1].map(|n| sheet.register(NAMES[n]));
    switch(&sheet, absent, false);
    let root = merge(&sheet, &ids[0], &ids[1]);
    let moved = split(&sheet, &root, &person_mentions(&sheet, NAMES[1]));
    ok(
        &sheet.engine,
        "entity.confirm",
        json!({"id":moved,"current":true}),
    );
    let sides = [(root.as_str(), NAMES[0]), (moved.as_str(), NAMES[1])];
    let check = |engine: &Engine, step: &str| {
        let mut alive = 0;
        for (id, name) in sides {
            let expected: BTreeSet<_> = person_mentions(&sheet, name).into_iter().collect();
            assert_eq!(live_mentions(&sheet, id), expected, "{step}：{name}");
            alive += usize::from(!expected.is_empty());
        }
        let listed = ok(engine, "entity.list", json!({"type":"person"}));
        let listed = listed["items"].as_array().unwrap();
        assert_eq!(listed.len(), alive, "{step}");
        assert!(listed.iter().all(|p| p["state"] == "confirmed"), "{step}");
    };
    check(&sheet.engine, "拆分");
    for (source, alive, step) in [
        (absent, true, "没签过的提及复活"),
        (present, false, "签过的提及退役"),
        (absent, false, "两条都退役"),
        (absent, true, "只有没签过的复活"),
    ] {
        switch(&sheet, source, alive);
        check(&sheet.engine, step);
    }
    let left = person_mentions(&sheet, NAMES[1]);
    assert_eq!(left.len(), 1);
    sheet.touch(&left[0], "confidence=0.61");
    // 对合并方的决定会按签名重放并改写这份资料以外的归属，再发布这份资料。
    ok(
        &sheet.engine,
        "entity.confirm",
        json!({"id":root,"current":true}),
    );
    check(&sheet.engine, "没签过的提及改分");
    // 重开项目、按签名重放再发布一次，结果一样。
    let before = picture(&sheet.engine, &[&root, &moved]);
    let reopened = sheet.project.env.engine();
    assert_eq!(before, picture(&reopened, &[&root, &moved]));
    ok(&reopened, "extract.run", json!({"doc":sheet.doc}));
    check(&reopened, "重开后重放");
    switch(&sheet, present, true);
    check(&sheet.engine, "签过的提及复活");
    assert_order_free(&sheet);
}

#[test]
fn ers_005_split_side_keeps_its_slot_when_the_signed_rule_mention_retires() {
    split_side_keeps_its_slot(Source::Model, Source::Rule);
}

#[test]
fn ers_005_split_side_keeps_its_slot_when_the_signed_model_mention_retires() {
    split_side_keeps_its_slot(Source::Rule, Source::Model);
}

/// 重开项目、按签名重放再发布一次，每一方的活证据都不变。
#[track_caller]
fn assert_same_after_reopen(sheet: &Sheet, ids: &[&str]) {
    let live = || -> Vec<_> { ids.iter().map(|id| live_mentions(sheet, id)).collect() };
    let (before, sides, people) = (picture(&sheet.engine, ids), live(), sheet.people());
    let reopened = sheet.project.env.engine();
    assert_eq!(before, picture(&reopened, ids));
    ok(&reopened, "extract.run", json!({"doc":sheet.doc}));
    sheet.publish();
    assert_eq!(live(), sides, "重放再发布");
    assert_eq!(sheet.people(), people, "重放再发布");
}

fn mentions_of(sheet: &Sheet, names: &[&str]) -> BTreeSet<String> {
    names
        .iter()
        .flat_map(|name| person_mentions(sheet, name))
        .collect()
}

/// 拆出去又合回来：签过的搬移仍在，但两方是同一个人，不能留在旧去向。
#[test]
fn ers_005_split_side_merged_back_keeps_everything_together() {
    let sheet = Sheet::new(&NAMES[..2], true);
    let ids = [0, 1].map(|n| sheet.register(NAMES[n]));
    sheet.revoke();
    let root = merge(&sheet, &ids[0], &ids[1]);
    let moved = split(&sheet, &root, &person_mentions(&sheet, NAMES[1]));
    let root = merge(&sheet, &root, &moved);
    sheet.rerun();
    for enabled in [true, false] {
        if !enabled {
            dictionary(&sheet, false);
        }
        assert_eq!(sheet.people(), [root.clone()].into());
        let expected = mentions_of(&sheet, &NAMES[..2]);
        assert_eq!(expected.len(), if enabled { 4 } else { 2 });
        assert_eq!(live_mentions(&sheet, &root), expected);
        assert_same_after_reopen(&sheet, &[&root]);
    }
}

/// 同一格先搬到 P 再搬到 Q：没签过的提及跟着最后生效的那次。
#[test]
fn ers_005_twice_moved_slot_follows_the_last_move() {
    let sheet = Sheet::new(&NAMES, true);
    let ids = NAMES.map(|name| sheet.register(name));
    sheet.revoke();
    let root = merge(&sheet, &ids[0], &ids[1]);
    let root = merge(&sheet, &root, &ids[2]);
    let both: Vec<_> = mentions_of(&sheet, &NAMES[1..]).into_iter().collect();
    let first = split(&sheet, &root, &both);
    let last = split(&sheet, &first, &person_mentions(&sheet, NAMES[2]));
    let sides = [&*root, &*first, &*last];
    let check = |alive: usize| {
        for (id, name) in sides.iter().zip(&NAMES) {
            let expected = mentions_of(&sheet, &[name]);
            assert_eq!(expected.len(), alive);
            assert_eq!(live_mentions(&sheet, id), expected);
        }
        assert_same_after_reopen(&sheet, &sides);
    };
    check(1);
    sheet.rerun();
    check(2);
    dictionary(&sheet, false);
    check(1);
}

/// 在刚签的拆分旁边再签一份：同样的前序、只搬 `keep` 选中的提及、去向另起一个编号。
fn sign_rival_split(sheet: &Sheet, base: &DecisionPayload, keep: impl Fn(&str) -> bool) -> String {
    let DecisionPayload::Split {
        original,
        separated_from,
        new_entity,
        moves,
    } = base.clone()
    else {
        panic!("拆分决定")
    };
    let mut rival = new_entity;
    rival.id = format!(
        "ent_{}",
        crate::infra::ids::uuid_v7_at(1_700_000_000_000)
            .unwrap()
            .replace('-', "")
    );
    rival
        .supports
        .retain(|support| keep(&support.evidence.mention_id));
    let id = rival.id.clone();
    let payload = DecisionPayload::Split {
        original,
        separated_from,
        new_entity: rival,
        moves: moves
            .into_iter()
            .filter(|item| keep(&item.evidence.mention_id))
            .collect(),
    };
    write_tx(&sheet.project.session, |tx| {
        decision::append_local(
            tx,
            &sheet.project.runtime.client,
            Source::Human,
            payload.clone(),
        )
        .unwrap();
        Ok::<_, SqlError>(())
    });
    id
}

fn last_payload(sheet: &Sheet) -> DecisionPayload {
    decisions(sheet).last().unwrap().envelope().payload.clone()
}

/// 被后来的拆分取代、或证据还没到齐而待定的拆分，都不能作依据。
#[test]
fn ers_005_superseded_or_pending_split_does_not_route_the_slot() {
    let sheet = Sheet::new(&NAMES[..2], true);
    let ids = [0, 1].map(|n| sheet.register(NAMES[n]));
    sheet.revoke();
    let root = merge(&sheet, &ids[0], &ids[1]);
    let old = split(&sheet, &root, &person_mentions(&sheet, NAMES[1]));
    let base = last_payload(&sheet);
    let winner = sign_rival_split(&sheet, &base, |_| true);
    sheet.rerun();
    for alive in [2, 1] {
        if alive == 1 {
            dictionary(&sheet, false);
        }
        let expected = mentions_of(&sheet, &NAMES[1..2]);
        assert_eq!(expected.len(), alive);
        assert_eq!(live_mentions(&sheet, &winner), expected);
        assert_eq!(
            live_mentions(&sheet, &root),
            mentions_of(&sheet, &NAMES[..1])
        );
        assert_eq!(sheet.people(), [root.clone(), winner.clone()].into());
        assert!(!sheet.people().contains(&old));
        assert_same_after_reopen(&sheet, &[&root, &winner]);
    }

    // 搬移引用的证据还没到本机：决定待定，不产生任何去向。
    let DecisionPayload::Split { moves, .. } = &base else {
        panic!("拆分决定")
    };
    let signed = decisions(&sheet);
    let mut evidence = Vec::new();
    for item in &signed {
        references(
            &serde_json::to_value(item.envelope()).unwrap(),
            &mut evidence,
        );
    }
    evidence.retain(|item| moves.iter().all(|m| m.evidence != *item));
    let result = replay::replay(
        ReplayInput {
            identities: &[],
            evidence: &evidence,
            relations: &BTreeSet::new(),
        },
        &signed,
    )
    .unwrap();
    assert!(result.assignments.is_empty());
    assert!(matches!(
        result.outcomes[&signed.last().unwrap().envelope().id],
        replay::Outcome::Pending
    ));
}

/// 同一格的两条提及被两份拆分搬去不同的人：第三条提及不归任何人，也不退回合并方。
#[test]
fn ers_005_slot_moved_to_two_sides_leaves_new_mentions_unowned() {
    let sheet = Sheet::new(&NAMES[..2], true);
    let ids = [0, 1].map(|n| sheet.register(NAMES[n]));
    let root = merge(&sheet, &ids[0], &ids[1]);
    let rule = sheet.mention(NAMES[1], Source::Rule).id;
    let model = sheet.mention(NAMES[1], Source::Model).id;
    split(&sheet, &root, &[rule.clone(), model.clone()]);
    let base = last_payload(&sheet);
    let left = sign_rival_split(&sheet, &base, |id| id == rule);
    let right = sign_rival_split(&sheet, &base, |id| id == model);
    sheet.rerun();
    assert_eq!(live_mentions(&sheet, &left), [rule.clone()].into());
    assert_eq!(live_mentions(&sheet, &right), [model.clone()].into());
    // 现在每格每种来源只有一条提及；抽取器换版本后才会多一条，这里照抄一行、换个编号模拟。
    let fresh = format!("men_{:032x}", 7);
    write_tx(&sheet.project.session, |tx| {
        // xtask-allow(R1): 测试模拟抽取器换版本后同一格的另一条提及，列照抄。
        let sql = "INSERT INTO ext_mention(mention_id,document_id,block_id,span_start,span_end,\
             entity_type,raw,extractor_id,extractor_version,confidence,attributes,example,partial,\
             unbound,created_by,created_hlc,deleted) SELECT ?1,document_id,block_id,span_start,span_end,\
             entity_type,raw,extractor_id,'2',confidence,attributes,example,partial,unbound,created_by,\
             created_hlc,deleted FROM ext_mention WHERE mention_id=?2";
        assert_eq!(
            tx.execute(sql, &[fresh.as_str().into(), model.as_str().into()])?,
            1
        );
        Ok::<_, SqlError>(())
    });
    ok(
        &sheet.engine,
        "entity.confirm",
        json!({"id":root,"current":true}),
    );
    assert!(person_mentions(&sheet, NAMES[1]).contains(&fresh));
    // 同来源的一格只发布一条，新的顶掉原来那条；它不归任何一方，签过的规则提及不受影响。
    assert_eq!(
        live_mentions(&sheet, &root),
        mentions_of(&sheet, &NAMES[..1])
    );
    assert_eq!(live_mentions(&sheet, &left), [rule].into());
    assert!(live_mentions(&sheet, &right).is_empty());
    assert_eq!(sheet.people(), [root.clone(), left.clone()].into());
    let before = picture(&sheet.engine, &[&root, &left, &right]);
    let reopened = sheet.project.env.engine();
    ok(
        &reopened,
        "entity.confirm",
        json!({"id":root,"current":true}),
    );
    assert_eq!(before, picture(&reopened, &[&root, &left, &right]));
}

/// 重新解析换代后，旧一代的登记与搬移都不替新一代的提及决定归属。
#[test]
fn ers_005_split_of_an_older_generation_does_not_adopt_reparsed_mentions() {
    let mut sheet = Sheet::new(&NAMES[..2], true);
    let ids = [0, 1].map(|n| sheet.register(NAMES[n]));
    sheet.revoke();
    let root = merge(&sheet, &ids[0], &ids[1]);
    split(&sheet, &root, &person_mentions(&sheet, NAMES[1]));
    sheet.stage(2, &NAMES[..2]);
    for scored in [false, true] {
        sheet.replace(2, true, scored);
        sheet.publish();
        assert!(sheet.people().is_empty());
        dictionary(&sheet, scored);
        assert!(sheet.people().is_empty());
    }
}

/// 拆分之后那一格才第一次出现的提及：跟着拆出的一方，或者不归任何人，不能归到合并方。
fn first_seen_after_split(registered: Source) {
    let by_rule = registered == Source::Rule;
    let sheet = if by_rule {
        Sheet::bare(&NAMES[..2], true)
    } else {
        Sheet::new(&NAMES[..2], false)
    };
    assert_eq!(sheet.mentions().len(), 2, "登记时每格只有一条提及");
    let ids = [0, 1].map(|n| sheet.register_from(NAMES[n], registered));
    let root = merge(&sheet, &ids[0], &ids[1]);
    let moved = split(&sheet, &root, &person_mentions(&sheet, NAMES[1]));
    ok(
        &sheet.engine,
        "entity.confirm",
        json!({"id":moved,"current":true}),
    );
    let fresh = if by_rule { Source::Model } else { Source::Rule };
    switch(&sheet, fresh, true);
    assert_eq!(sheet.mentions().iter().filter(|m| !m.retired).count(), 4);
    for (id, name) in [(&root, NAMES[0]), (&moved, NAMES[1])] {
        assert_eq!(live_mentions(&sheet, id), mentions_of(&sheet, &[name]));
    }
    assert_same_after_reopen(&sheet, &[&root, &moved]);
    // 签过的那条退役后，新提及不在登记里，两边都不再有人；仍然不会算到合并方。
    switch(&sheet, registered, false);
    assert!(sheet.people().is_empty());
    for id in [&root, &moved] {
        assert!(live_mentions(&sheet, id).is_empty());
    }
    assert_same_after_reopen(&sheet, &[&root, &moved]);
    switch(&sheet, registered, true);
    for (id, name) in [(&root, NAMES[0]), (&moved, NAMES[1])] {
        assert_eq!(live_mentions(&sheet, id), mentions_of(&sheet, &[name]));
    }
}

#[test]
fn ers_005_header_mention_first_seen_after_a_split_never_joins_the_merged_side() {
    first_seen_after_split(Source::Rule);
}

#[test]
fn ers_005_rule_mention_first_seen_after_a_split_never_joins_the_merged_side() {
    first_seen_after_split(Source::Model);
}

/// 三人合并、一次拆出两人，之后表头提及复活跟着归过去；这时再拆一人目前报冲突。
/// 固定现在的行为：什么都没改，其他人工操作照常，撤销那一列以后可以拆。
#[test]
fn ers_005_followed_mention_refuses_another_split_without_changing_anything() {
    let sheet = Sheet::new(&NAMES, true);
    let ids = NAMES.map(|name| sheet.register(name));
    sheet.revoke();
    let root = merge(&sheet, &ids[0], &ids[1]);
    let root = merge(&sheet, &root, &ids[2]);
    let both: Vec<_> = mentions_of(&sheet, &NAMES[1..]).into_iter().collect();
    let moved = split(&sheet, &root, &both);
    sheet.rerun();
    let sides = [&*root, &*moved];
    let (before, signed) = (picture(&sheet.engine, &sides), decisions(&sheet).len());
    let refused = |mentions: &[String]| {
        let error = sheet
            .engine
            .run_command(
                "entity.split",
                json!({"id":moved,"mention":mentions,"current":true}),
            )
            .map(|_| ())
            .expect_err("目前应报冲突");
        assert_eq!(error.code, clairmap_contracts::cli::ErrorCode::Conflict);
        assert!(error.message.contains("上次拆分之后才归过来"));
        assert!(error.message.contains("llm column-revoke"));
        assert_eq!(decisions(&sheet).len(), signed);
        assert_eq!(picture(&sheet.engine, &sides), before, "报错不改任何东西");
    };
    let third = person_mentions(&sheet, NAMES[2]);
    refused(&third);
    for one in &third {
        refused(std::slice::from_ref(one));
    }
    assert_same_after_reopen(&sheet, &sides);
    // 重抽这份资料没有用。
    ok(&sheet.engine, "extract.run", json!({"doc":sheet.doc}));
    refused(&third);

    // 确认、驳回、加减别名照常成功。
    for id in sides {
        for command in ["entity.reject", "entity.confirm"] {
            ok(&sheet.engine, command, json!({"id":id,"current":true}));
        }
        let shown = sheet.show(id);
        assert_eq!(shown["entity"]["state"], "confirmed");
        assert_eq!(shown["entity"]["retired"], false);
    }
    let alias = ok(
        &sheet.engine,
        "entity.alias-add",
        json!({"id":moved,"mention":third[0],"current":true}),
    );
    ok(
        &sheet.engine,
        "entity.alias-remove",
        json!({"id":moved,"alias":alias["alias_id"],"current":true}),
    );
    assert_eq!(
        live_mentions(&sheet, &root),
        mentions_of(&sheet, &NAMES[..1])
    );
    assert_eq!(
        live_mentions(&sheet, &moved),
        mentions_of(&sheet, &NAMES[1..])
    );

    // 能走的路：撤销表头识别的那一列，拆完再重跑表头。
    sheet.revoke();
    let last = split(&sheet, &moved, &person_mentions(&sheet, NAMES[2]));
    sheet.rerun();
    for (id, name) in [&root, &moved, &last].into_iter().zip(NAMES) {
        let expected = mentions_of(&sheet, &[name]);
        assert_eq!(expected.len(), 2);
        assert_eq!(live_mentions(&sheet, id), expected);
    }
    assert_order_free(&sheet);
}

/// 对称的次序：拆分时词典停用着，之后启用，规则提及跟着归过去。先停用词典再拆就可以。
#[test]
fn ers_005_followed_rule_mention_splits_after_the_dictionary_is_removed() {
    let sheet = Sheet::new(&NAMES, true);
    let ids = NAMES.map(|name| sheet.register(name));
    dictionary(&sheet, false);
    let root = merge(&sheet, &ids[0], &ids[1]);
    let root = merge(&sheet, &root, &ids[2]);
    let both: Vec<_> = mentions_of(&sheet, &NAMES[1..]).into_iter().collect();
    let moved = split(&sheet, &root, &both);
    dictionary(&sheet, true);
    let error = sheet
        .engine
        .run_command(
            "entity.split",
            json!({"id":moved,"mention":person_mentions(&sheet, NAMES[2]),"current":true}),
        )
        .map(|_| ())
        .expect_err("目前应报冲突");
    assert!(error.message.contains("dict remove"));
    dictionary(&sheet, false);
    let last = split(&sheet, &moved, &person_mentions(&sheet, NAMES[2]));
    dictionary(&sheet, true);
    for (id, name) in [&root, &moved, &last].into_iter().zip(NAMES) {
        let expected = mentions_of(&sheet, &[name]);
        assert_eq!(expected.len(), 2);
        assert_eq!(live_mentions(&sheet, id), expected);
    }
}

/// 合回去再逐个拆：同一格里没签过的那条仍然没有搬移记录，照样拆不动。
#[test]
fn ers_005_merging_back_does_not_unlock_a_followed_mention() {
    let sheet = Sheet::new(&NAMES, true);
    let ids = NAMES.map(|name| sheet.register(name));
    sheet.revoke();
    let root = merge(&sheet, &ids[0], &ids[1]);
    let root = merge(&sheet, &root, &ids[2]);
    let both: Vec<_> = mentions_of(&sheet, &NAMES[1..]).into_iter().collect();
    let moved = split(&sheet, &root, &both);
    sheet.rerun();
    let root = merge(&sheet, &root, &moved);
    let before = picture(&sheet.engine, &[&root]);
    let error = sheet
        .engine
        .run_command(
            "entity.split",
            json!({"id":root,"mention":person_mentions(&sheet, NAMES[2]),"current":true}),
        )
        .map(|_| ())
        .expect_err("目前应报冲突");
    assert!(error.message.contains("上次拆分之后才归过来"));
    assert_eq!(picture(&sheet.engine, &[&root]), before);
}

#[test]
fn ers_005_split_adds_no_witness_when_the_current_revision_is_already_signed() {
    let sheet = Sheet::new(&NAMES[..2], true);
    let ids = [0, 1].map(|n| sheet.register(NAMES[n]));
    let root = merge(&sheet, &ids[0], &ids[1]);
    split(&sheet, &root, &person_mentions(&sheet, NAMES[1]));
    let signed = decisions(&sheet);
    let counts = witness_counts(&signed.last().unwrap().envelope().payload);
    assert_eq!(counts, [1; 4]);
}

#[test]
fn ers_005_scored_person_accepts_every_manual_decision() {
    let sheet = Sheet::new(&NAMES, true);
    let ids = NAMES.map(|name| sheet.register(name));
    sheet.revoke();
    sheet.rerun();
    sheet.assert_alive(&ids[0], "改分之后");
    ok(&sheet.engine, "entity.reject", json!({"id":ids[0]}));
    sheet.revoke();
    sheet.rerun();
    assert_eq!(
        sheet.show(&ids[0])["entity"]["state"],
        "rejected",
        "放宽不翻案"
    );
    ok(&sheet.engine, "entity.confirm", json!({"id":ids[0]}));
    sheet.assert_alive(&ids[0], "重新确认");
    let mention = sheet.mention(NAMES[2], Source::Model).id;
    let alias = ok(
        &sheet.engine,
        "entity.alias-add",
        json!({"id":ids[0],"mention":mention}),
    );
    ok(
        &sheet.engine,
        "entity.alias-remove",
        json!({"id":ids[0],"alias":alias["alias_id"]}),
    );
    ok(
        &sheet.engine,
        "entity.cannot-link",
        json!({"a":ids[0],"b":ids[2]}),
    );
    let root = merge(&sheet, &ids[0], &ids[1]);
    sheet.assert_alive(&root, "合并");
    sheet.rerun();
    sheet.assert_alive(&root, "合并后重抽");
    assert_order_free(&sheet);
}

/// 冻结在登记决定里的模型提及证据。
fn frozen(sheet: &Sheet, id: &str, mention: &str) -> (DecisionIdentity, DecisionEvidenceRef) {
    decisions(sheet)
        .iter()
        .find_map(|item| match &item.envelope().payload {
            DecisionPayload::CreateSoft { entity } if entity.id == id => {
                let support = entity
                    .supports
                    .iter()
                    .find(|s| s.evidence.mention_id == mention)?;
                Some((entity.clone(), support.evidence.clone()))
            }
            _ => None,
        })
        .expect("登记决定")
}

#[test]
fn ers_005_same_payload_requires_a_covered_revision_of_the_same_mention() {
    let sheet = Sheet::new(&NAMES[..2], false);
    let id = sheet.register(NAMES[0]);
    let fact = sheet.mention(NAMES[0], Source::Model);
    let (_, evidence) = frozen(&sheet, &id, &fact.id);
    assert!(same_payload(&evidence, &fact));
    // 修订相同而客户端不同：分不出先后，不认。
    let mut other = sheet.mention(NAMES[0], Source::Model);
    other.revision_by = "0190aaaa-0000-7000-8000-0000000000ff".into();
    assert!(!same_payload(&evidence, &other));
    // 冻结的严格早于当前，才不比客户端。
    other.revision += 1;
    assert!(same_payload(&evidence, &other));
    other.retired = true;
    assert!(!same_payload(&evidence, &other));
    other.retired = false;
    other.created_hlc = other.revision;
    assert!(!same_payload(&evidence, &other), "早于创建的修订不认");
    let mut early = sheet.mention(NAMES[0], Source::Model);
    early.revision -= 1;
    early.created_hlc -= 2;
    assert!(!same_payload(&evidence, &early), "还没到本机的修订不认");
    // 位置、类型、抽取器不同就是另一个提及 ID。
    assert!(!same_payload(
        &evidence,
        &sheet.mention(NAMES[1], Source::Model)
    ));
}

/// 四种不许放过的情形：人工实体不得活着，拆分也不能靠补见证混进来。
fn assert_not_restored(change: impl FnOnce(&mut Sheet), generation: Option<u32>) {
    let mut sheet = Sheet::new(&NAMES[..2], false);
    let ids = [0, 1].map(|n| sheet.register(NAMES[n]));
    let root = merge(&sheet, &ids[0], &ids[1]);
    let old = sheet.mention(NAMES[1], Source::Model);
    let (identity, evidence) = frozen(&sheet, &ids[1], &old.id);
    let signed = decisions(&sheet).len();
    change(&mut sheet);
    assert!(sheet.people().is_empty(), "人工实体不能被新载荷冒充");
    let refused = sheet.engine.run_command(
        "entity.split",
        json!({"id":root,"mention":[old.id],"current":true}),
    );
    assert!(refused.is_err(), "拆分不能成功");
    assert_eq!(decisions(&sheet).len(), signed, "不留下签名决定");
    let Some(generation) = generation else {
        return;
    };
    // 绕过发布状态直接问补见证的判断，同样不认。
    let current = sheet
        .mentions()
        .into_iter()
        .find(|m| m.id == old.id)
        .unwrap_or(extract::GraphMention {
            retired: true,
            revision: old.revision + 1,
            ..old
        });
    let mut moved = DecisionSupportMove {
        basis_entity_id: identity.id.clone(),
        role: DecisionSupportRole::Direct {},
        evidence,
        from_entity_id: identity.id.clone(),
        previous_operation_id: None,
    };
    moved.evidence.generation = generation;
    moved.evidence.revision = DecisionRevision {
        hlc: clairmap_contracts::common::Hlc::unpack(current.revision).unwrap(),
        client_id: current.revision_by.clone(),
    };
    assert!(matches!(
        moved_witness(&identity, &moved, &current, |_| false),
        Err(EntityDecisionError::Integrity)
    ));
}

#[test]
fn ers_005_replaced_text_does_not_restore_or_split_the_person() {
    assert_not_restored(
        |sheet| {
            sheet.stage(2, &["许清和", "沈听澜"]);
            sheet.replace(2, true, false);
            sheet.publish();
        },
        Some(2),
    );
}

#[test]
fn ers_005_reparsed_document_does_not_restore_or_split_the_person() {
    assert_not_restored(
        |sheet| {
            sheet.stage(2, &NAMES[..2]);
            sheet.replace(2, true, true);
            sheet.publish();
        },
        Some(2),
    );
}

/// 界面靠这一项分清两种退役：重新解析后旧证据不可用；提及退役而解析没变时仍可用。
#[test]
fn ers_005_retired_evidence_tells_reparse_from_a_retired_mention() {
    for reparse in [false, true] {
        let mut sheet = Sheet::new(&NAMES[..1], false);
        let id = sheet.register(NAMES[0]);
        if reparse {
            sheet.stage(2, &NAMES[..1]);
            sheet.replace(2, true, true);
            sheet.publish();
        } else {
            sheet.revoke();
        }
        let shown = sheet.show(&id);
        assert_eq!(shown["entity"]["retired"], true);
        assert_eq!(shown["projection"]["state"], "current");
        for item in shown["evidence"].as_array().unwrap() {
            assert_eq!(item["retired"], true);
            assert_eq!(item["unavailable"], reparse);
        }
    }
}

#[test]
fn ers_005_retired_mention_does_not_support_or_split_the_person() {
    assert_not_restored(|sheet| sheet.revoke(), Some(1));
}

#[test]
fn ers_005_deleted_document_does_not_support_or_split_the_person() {
    assert_not_restored(
        |sheet| {
            ok(
                &sheet.engine,
                "note.delete",
                json!({"note":sheet.note,"yes":true}),
            );
            ok(&sheet.engine, "extract.run", json!({}));
        },
        None,
    );
}

#[test]
fn ers_004_manual_alias_retires_when_a_new_generation_changes_the_mention() {
    let mut sheet = Sheet::new(&NAMES[..2], false);
    let id = sheet.register(NAMES[0]);
    let alias = sheet.mention(NAMES[1], Source::Model);
    let added = ok(
        &sheet.engine,
        "entity.alias-add",
        json!({"id":id,"mention":alias.id}),
    );
    sheet.stage(2, &NAMES[..2]);
    sheet.replace(2, true, false);
    sheet.publish();
    sheet.touch(&alias.id, "confidence=0.61");
    // 登记别名所在的提及会重新发布这份资料。
    ok(&sheet.engine, "entity.create", json!({"mention":alias.id}));
    assert_eq!(sheet.alias_retired(&id, &added["alias_id"]), Some(true));
}

/// 同一格后来才出现的那条提及从哪来。
#[derive(Clone, Copy, PartialEq)]
enum Late {
    Dictionary,
    Header,
    Pack,
}

impl Late {
    /// 按报错给的办法让这条提及出现或退役。
    fn set(self, sheet: &Sheet, present: bool) {
        match self {
            Self::Dictionary => return dictionary(sheet, present),
            Self::Header => return switch(sheet, Source::Model, present),
            Self::Pack => {}
        }
        let command = if present {
            "rule.enable"
        } else {
            "rule.disable"
        };
        ok(
            &sheet.engine,
            command,
            json!({"target":"example.names/name"}),
        );
        ok(&sheet.engine, "extract.run", json!({"doc":sheet.doc}));
        sheet.publish();
    }
}

fn first_seen_after_registration(late: Late) {
    let sheet = Sheet::new(&NAMES[..2], late == Late::Header);
    let (seen, source) = if late == Late::Header {
        sheet.revoke();
        (Source::Rule, Source::Model)
    } else {
        (Source::Model, Source::Rule)
    };
    if late == Late::Pack {
        let path = sheet.project.env.root().join("names.rules.toml");
        let [a, b, _] = NAMES;
        let pack = format!(
            "format_version = 1\nid = \"example.names\"\nname = \"虚构姓名\"\nversion = \"1.0.0\"\n\
             [[rules]]\nid = \"name\"\nname = \"虚构姓名\"\ncategory = \"identity\"\nseverity = \"info\"\n\
             produces = \"person\"\n[rules.matcher]\ntype = \"regex\"\npattern = \"{a}|{b}\"\n\
             [[rules.examples.positive]]\ntext = \"{a}\"\nexpect = \"{a}\"\n\
             [[rules.examples.negative]]\ntext = \"没有\"\n"
        );
        std::fs::write(&path, pack).unwrap();
        ok(&sheet.engine, "rule.import", json!({"path":path}));
        late.set(&sheet, false);
    }
    let ids = [0, 1].map(|n| sheet.register_from(NAMES[n], seen));
    // 登记时只有一条提及；另一条后来才出现在同一格，随登记归进来。
    late.set(&sheet, true);
    let added = sheet.mention(NAMES[1], source);
    assert!(live_mentions(&sheet, &ids[1]).contains(&added.id));
    let root = merge(&sheet, &ids[0], &ids[1]);
    let signed = decisions(&sheet).len();
    let refused = sheet
        .engine
        .run_command(
            "entity.split",
            json!({"id":root,"mention":person_mentions(&sheet, NAMES[1]),"current":true}),
        )
        .err()
        .unwrap();
    assert_eq!(refused.code, clairmap_contracts::cli::ErrorCode::Conflict);
    assert!(refused.message.contains("登记之后才出现"));
    for way in ["llm column-revoke", "dict remove", "rule disable"] {
        assert!(refused.message.contains(way), "{way}");
    }
    assert!(!refused.message.contains("完整性"));
    assert_eq!(decisions(&sheet).len(), signed);

    // 照报错的办法：先让后来的那条退役，就能拆；拆完再恢复，它跟着各自的一方。
    late.set(&sheet, false);
    let moved = split(&sheet, &root, &person_mentions(&sheet, NAMES[1]));
    late.set(&sheet, true);
    for (id, name) in [(&root, NAMES[0]), (&moved, NAMES[1])] {
        let expected = mentions_of(&sheet, &[name]);
        assert_eq!(expected.len(), 2);
        assert_eq!(live_mentions(&sheet, id), expected);
    }
    assert_same_after_reopen(&sheet, &[&root, &moved]);
}

#[test]
fn ers_005_mention_first_seen_after_registration_explains_the_refused_split() {
    first_seen_after_registration(Late::Dictionary);
}

#[test]
fn ers_005_header_mention_after_registration_splits_once_the_column_is_revoked() {
    first_seen_after_registration(Late::Header);
}

#[test]
fn ers_005_pack_mention_after_registration_splits_once_the_rule_is_disabled() {
    first_seen_after_registration(Late::Pack);
}

#[test]
fn ers_005_only_registered_people_take_an_added_split_witness() {
    let sheet = Sheet::new(&NAMES[..2], true);
    let id = sheet.register(NAMES[0]);
    let mention = sheet.mention(NAMES[0], Source::Rule);
    let (identity, evidence) = frozen(&sheet, &id, &mention.id);
    sheet.rerun();
    let current = sheet.mention(NAMES[0], Source::Rule);
    assert!(current.revision > mention.revision);
    let mut moved = DecisionSupportMove {
        basis_entity_id: id.clone(),
        role: DecisionSupportRole::Direct {},
        evidence,
        from_entity_id: id,
        previous_operation_id: None,
    };
    moved.evidence.revision = DecisionRevision {
        hlc: clairmap_contracts::common::Hlc::unpack(current.revision).unwrap(),
        client_id: current.revision_by.clone(),
    };
    let ask = |identity: &DecisionIdentity, fact: &extract::GraphMention, peer: bool| {
        moved_witness(identity, &moved, fact, |_| peer)
    };
    let added = ask(&identity, &current, false).ok().flatten().unwrap();
    assert!(added.evidence == moved.evidence);
    // 自动身份的见证总是现取的，修订对不上就是数据不一致。
    for kind in [
        EntityIdentityKind::RecordScoped,
        EntityIdentityKind::ManualPartition,
    ] {
        let mut other = identity.clone();
        other.identity_kind = kind;
        assert!(matches!(
            ask(&other, &current, true),
            Err(EntityDecisionError::Integrity)
        ));
    }
    // 登记里有这条提及，但没有一份盖得住当前修订：仍是数据不一致。
    let mut wrong = identity.clone();
    for support in &mut wrong.supports {
        support.evidence.generation += 1;
    }
    assert!(matches!(
        ask(&wrong, &current, true),
        Err(EntityDecisionError::Integrity)
    ));
    // 登记里没有这条提及：同格有登记过的，是后来才出现；没有，就是数据不一致。
    wrong = identity;
    wrong
        .supports
        .retain(|support| support.evidence.mention_id != mention.id);
    assert!(matches!(
        ask(&wrong, &current, true),
        Err(EntityDecisionError::UnregisteredEvidence)
    ));
    assert!(matches!(
        ask(&wrong, &current, false),
        Err(EntityDecisionError::Integrity)
    ));
}

#[test]
fn ers_005_split_counts_added_witnesses_against_the_frozen_limit() {
    let sheet = Sheet::new(&NAMES[..2], true);
    sheet.revoke();
    sheet.rerun();
    let people = [0, 1].map(|n| {
        let supports: Vec<_> = [Source::Rule, Source::Model]
            .into_iter()
            .flat_map(|source| {
                let m = sheet.mention(NAMES[n], source);
                // 第一人的规则提及带许多份较早的修订，合起来正好到冻结上限。
                let copies = if n == 0 && source == Source::Rule {
                    2043
                } else {
                    1
                };
                assert!(m.revision - copies > m.created_hlc);
                (0..copies).map(move |back| DecisionIdentitySupport {
                    role: DecisionSupportRole::Direct {},
                    evidence: DecisionEvidenceRef {
                        mention_id: m.id.clone(),
                        document_id: m.document_id.clone(),
                        generation: 1,
                        revision: DecisionRevision {
                            hlc: clairmap_contracts::common::Hlc::unpack(m.revision - back)
                                .unwrap(),
                            client_id: m.revision_by.clone(),
                        },
                    },
                })
            })
            .collect();
        DecisionIdentity {
            id: format!(
                "ent_{}",
                crate::infra::ids::uuid_v7_at(1_700_000_000_000 + n as u64)
                    .unwrap()
                    .replace('-', "")
            ),
            entity_type: EntityType::Person,
            identity_kind: EntityIdentityKind::ManualSoft,
            canon_v: None,
            supports,
        }
    });
    let frozen: usize = people.iter().map(|p| 1 + p.supports.len()).sum();
    assert_eq!(frozen, 2048);
    write_tx(&sheet.project.session, |tx| {
        let signer = &sheet.project.runtime.client;
        let [left, right] = people.clone();
        for payload in [
            DecisionPayload::CreateSoft {
                entity: left.clone(),
            },
            DecisionPayload::CreateSoft {
                entity: right.clone(),
            },
            DecisionPayload::Merge {
                left: vec![left],
                right: vec![right],
            },
        ] {
            decision::append_local(tx, signer, Source::Human, payload).unwrap();
        }
        Ok::<_, SqlError>(())
    });
    sheet.revoke();
    sheet.rerun();
    let root = &people[0].id;
    assert_eq!(sheet.people(), [root.clone()].into());
    let signed = decisions(&sheet).len();
    let refused = sheet
        .engine
        .run_command(
            "entity.split",
            json!({"id":root,"mention":person_mentions(&sheet, NAMES[1]),"current":true}),
        )
        .err()
        .unwrap();
    assert!(refused.message.contains("超过单次工作预算"));
    assert_eq!(decisions(&sheet).len(), signed, "签名之前就报");
    // 没签下去，这一方仍可操作。
    ok(&sheet.engine, "entity.confirm", json!({"id":root}));
}

#[test]
fn ers_004_manual_alias_follows_an_unchanged_revision_across_a_reparse() {
    let mut sheet = Sheet::new(&NAMES[..2], false);
    let id = sheet.register(NAMES[0]);
    let alias = sheet.mention(NAMES[1], Source::Model);
    let added = ok(
        &sheet.engine,
        "entity.alias-add",
        json!({"id":id,"mention":alias.id}),
    );
    sheet.stage(2, &NAMES[..2]);
    sheet.replace(2, true, false);
    sheet.publish();
    let current = sheet.mention(NAMES[1], Source::Model);
    assert_eq!(
        (&current.id, current.revision),
        (&alias.id, alias.revision),
        "同样的内容重新解析，提及与修订都没变"
    );
    assert_eq!(sheet.alias_retired(&id, &added["alias_id"]), Some(false));
}

#[test]
fn ers_004_manual_alias_retires_with_its_mention_and_document() {
    let sheet = Sheet::new(&NAMES[..2], true);
    let id = sheet.register(NAMES[0]);
    let note = ok(
        &sheet.engine,
        "note.add",
        json!({"text":NAMES[1],"no_parse":true}),
    );
    graph::stage_model_blocks(
        &sheet.project.session,
        note["document_id"].as_str().unwrap(),
        1,
        false,
        &[(None, BlockKind::Paragraph, NAMES[1])],
    );
    ok(&sheet.engine, "extract.run", json!({}));
    let elsewhere = sheet
        .project
        .session
        .db
        .read(|view| extract::graph_mentions(view, note["document_id"].as_str().unwrap(), 5000))
        .unwrap()
        .into_iter()
        .find(|m| m.raw == NAMES[1])
        .unwrap();
    let [column, other] = [sheet.mention(NAMES[1], Source::Model).id, elsewhere.id].map(|m| {
        ok(
            &sheet.engine,
            "entity.alias-add",
            json!({"id":id,"mention":m}),
        )["alias_id"]
            .clone()
    });
    assert_eq!(sheet.alias_retired(&id, &column), Some(false));
    assert_eq!(sheet.alias_retired(&id, &other), Some(false));
    sheet.revoke();
    sheet.assert_alive(&id, "规则提及还在");
    assert_ne!(sheet.alias_retired(&id, &column), Some(false), "提及退役");
    assert_eq!(sheet.alias_retired(&id, &other), Some(false));
    ok(
        &sheet.engine,
        "note.delete",
        json!({"note":note["note_id"],"yes":true}),
    );
    sheet.publish();
    sheet.assert_alive(&id, "删的是另一份资料");
    assert_ne!(sheet.alias_retired(&id, &other), Some(false), "资料删除");
}

#[test]
fn llm_006_changed_score_reaches_the_graph_and_risk() {
    let sheet = Sheet::new(&NAMES[..1], true);
    let mention = sheet.mention(NAMES[0], Source::Rule);
    let created = ok(
        &sheet.engine,
        "entity.create",
        json!({"mention":mention.id}),
    );
    let id = created["basis_entity_ids"][0].as_str().unwrap();
    // 撤掉表头提及，只看规则提及自己的分数。
    sheet.rerun();
    let scored = sheet.mention(NAMES[0], Source::Rule);
    assert!(scored.confidence > mention.confidence);
    assert!(scored.revision > mention.revision, "改分照常换写入戳");
    sheet.replace(1, false, true);
    sheet.publish();
    let shown = sheet.show(id);
    let confidence = shown["entity"]["confidence"].as_f64().unwrap();
    assert!((confidence - f64::from(scored.confidence)).abs() < 1e-5);
    let evidence = shown["evidence"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["mention_id"] == mention.id.as_str())
        .unwrap()
        .clone();
    let current = sheet.mention(NAMES[0], Source::Rule);
    assert_eq!(
        evidence["payload_revision"],
        serde_json::to_value(clairmap_contracts::common::Hlc::unpack(current.revision).unwrap())
            .unwrap()
    );
    ok(&sheet.engine, "finding.run", json!({"all":true}));
    let seen = sheet
        .project
        .session
        .db
        .read(|view| {
            view.query_row(
                // xtask-allow(R1): 测试只读核对风险分析看到的提及修订。
                "SELECT input_revision FROM rsk_doc_profile WHERE document_id=?1",
                &[sheet.doc.as_str().into()],
                |row| row.get_text(0),
            )
        })
        .unwrap();
    assert!(
        seen >= format!("{:019}", current.revision),
        "风险输入已更新"
    );
}

#[test]
fn ers_005_single_document_extract_recovers_a_person_retired_by_an_older_version() {
    let sheet = Sheet::new(&NAMES[..1], false);
    let id = sheet.register(NAMES[0]);
    let mention = sheet.mention(NAMES[0], Source::Model);
    sheet.touch(&mention.id, "confidence=0.61");
    // 旧版发布后留下的派生状态：证据与实体都退役，人工状态仍在。
    write_tx(&sheet.project.session, |tx| {
        tx.execute(
            "UPDATE ers_entity_mention SET deleted=1,effective_entity_id=NULL WHERE basis_entity_id=?1",
            &[id.as_str().into()],
        )?;
        tx.execute(
            "UPDATE ers_entity SET deleted=1 WHERE id=?1",
            &[id.as_str().into()],
        )?;
        Ok::<_, SqlError>(())
    });
    assert!(sheet.people().is_empty());
    ok(&sheet.engine, "extract.run", json!({}));
    assert!(sheet.people().is_empty(), "不重新发布就不会自己回来");
    ok(&sheet.engine, "extract.run", json!({"doc":sheet.doc}));
    assert_eq!(sheet.people(), [id.clone()].into());
    sheet.assert_alive(&id, "重抽这一份");
}

/// 几百人都改过分的一类，一次拆出一半：决定不超限，后续决定仍可做。
/// 与逐人登记同样内容的身份，供直接签决定用。
fn registered_person(id: String, mentions: &[&extract::GraphMention]) -> DecisionIdentity {
    DecisionIdentity {
        id,
        entity_type: EntityType::Person,
        identity_kind: EntityIdentityKind::ManualSoft,
        canon_v: None,
        supports: mentions
            .iter()
            .map(|m| DecisionIdentitySupport {
                role: DecisionSupportRole::Direct {},
                evidence: DecisionEvidenceRef {
                    mention_id: m.id.clone(),
                    document_id: m.document_id.clone(),
                    generation: 1,
                    revision: DecisionRevision {
                        hlc: clairmap_contracts::common::Hlc::unpack(m.revision).unwrap(),
                        client_id: m.revision_by.clone(),
                    },
                },
            })
            .collect(),
    }
}

#[test]
fn ers_005_large_scored_class_splits_within_decision_limits() {
    let names: Vec<_> = (0..300)
        .map(|n| {
            let digit =
                |n: usize| ["清", "望", "听", "知", "砚", "舒", "澜", "秋", "遥", "和"][n % 10];
            format!(
                "{}{}{}",
                ["林", "周", "陈"][n / 100],
                digit(n / 10),
                digit(n)
            )
        })
        .collect();
    let refs: Vec<_> = names.iter().map(String::as_str).collect();
    let sheet = Sheet::new(&refs, true);
    let mentions = sheet.mentions();
    assert_eq!(mentions.len(), 600);
    let signer = &sheet.project.runtime.client;
    let mut groups = std::collections::BTreeMap::<String, Vec<_>>::new();
    for m in &mentions {
        groups.entry(m.raw.clone()).or_default().push(m);
    }
    // 逐人登记与合并太慢，直接签同样内容的决定。
    // 编号按时间递增，合并后的最小编号固定留在原方。
    let people: Vec<_> = groups
        .values()
        .zip(1_700_000_000_000..)
        .map(|(group, at)| {
            let id = crate::infra::ids::uuid_v7_at(at).unwrap();
            registered_person(format!("ent_{}", id.replace('-', "")), group)
        })
        .collect();
    write_tx(&sheet.project.session, |tx| {
        for entity in &people {
            decision::append_local(
                tx,
                signer,
                Source::Human,
                DecisionPayload::CreateSoft {
                    entity: entity.clone(),
                },
            )
            .unwrap();
        }
        let (left, right) = people.split_at(150);
        decision::append_local(
            tx,
            signer,
            Source::Human,
            DecisionPayload::Merge {
                left: left.to_vec(),
                right: right.to_vec(),
            },
        )
        .unwrap();
        Ok::<_, SqlError>(())
    });
    // 两条提及的修订都换掉：表头提及退役再复活，规则提及加列分数。
    sheet.revoke();
    sheet.rerun();
    let root = people.iter().map(|p| p.id.clone()).min().unwrap();
    assert_eq!(sheet.people(), [root.clone()].into());
    let half: Vec<_> = people[150..]
        .iter()
        .flat_map(|p| p.supports.iter().map(|s| s.evidence.mention_id.clone()))
        .collect();
    let moved = split(&sheet, &root, &half);
    let signed = decisions(&sheet);
    let last = signed.last().unwrap().envelope();
    assert_eq!(
        witness_counts(&last.payload).iter().sum::<usize>(),
        600 + half.len()
    );
    let bytes = serde_json::to_vec(last).unwrap().len();
    eprintln!("300 人 600 条提及拆出一半：决定 {bytes} 字节");
    assert!(bytes < 1024 * 1024);
    for id in [&root, &moved] {
        ok(
            &sheet.engine,
            "entity.confirm",
            json!({"id":id,"current":true}),
        );
    }
    assert_order_free(&sheet);
}

/// 账号的编号由值算出，不靠登记，所以换代以后仍是同两个账号；去向只看签过名的搬移。
/// `present` 是拆分时签到的来源，`by_root` 表示拆走的正好是规范编号自己的那个账号。
fn account_split_side_keeps_its_slot(present: Source, by_root: bool) {
    let absent = if present == Source::Rule {
        Source::Model
    } else {
        Source::Rule
    };
    let names = ["fixture_ops", "fixture_pay"];
    let mut sheet = Sheet::of(EntityType::Account, &names, true);
    sheet.replace(1, true, false);
    sheet.publish();
    assert_eq!(sheet.mentions().len(), 4, "每格一条词典提及、一条表头提及");
    switch(&sheet, absent, false);
    let owner = |sheet: &Sheet, name: &str| {
        let listed = ok(&sheet.engine, "entity.list", json!({"type":"account"}));
        listed["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap().to_owned())
            .find(|id| live_mentions(sheet, id) == mentions_of(sheet, &[name]))
            .unwrap()
    };
    let ids = names.map(|name| owner(&sheet, name));
    let root = merge(&sheet, &ids[0], &ids[1]);
    let gone = usize::from((ids[1] == root) == by_root);
    let (stay, gone) = (names[1 - gone], names[gone]);
    let moved = split(&sheet, &root, &person_mentions(&sheet, gone));
    let check = |sheet: &Sheet, step: &str| {
        assert_eq!(
            live_mentions(sheet, &root),
            mentions_of(sheet, &[stay]),
            "{step}：留下的一方"
        );
        assert_eq!(
            live_mentions(sheet, &moved),
            mentions_of(sheet, &[gone]),
            "{step}：拆出的一方"
        );
        assert_same_after_reopen(sheet, &[&root, &moved]);
    };
    check(&sheet, "拆分");
    for (source, alive, step) in [
        (absent, true, "另一来源出现"),
        (present, false, "签过的提及退役"),
        (present, true, "签过的提及复活"),
    ] {
        switch(&sheet, source, alive);
        check(&sheet, step);
    }

    // 内容没变的重新解析：编号不变，代次换了。
    sheet.stage(2, &names);
    sheet.publish();
    sheet.replace(2, true, true);
    sheet.publish();
    assert_eq!(sheet.mentions().iter().filter(|m| !m.retired).count(), 4);
    check(&sheet, "换代，两条都在");
    match present {
        Source::Model => sheet.revoke(),
        _ => dictionary(&sheet, false),
    }
    let left = mentions_of(&sheet, &[gone]);
    assert_eq!(left.len(), 1);
    assert_eq!(
        live_mentions(&sheet, &root),
        mentions_of(&sheet, &[stay]),
        "换代后签过的提及退役，剩下的不能算到留下的一方"
    );
    assert!(
        live_mentions(&sheet, &moved).is_empty(),
        "旧一代的搬移也不替新一代的提及决定去向"
    );
    assert_same_after_reopen(&sheet, &[&root, &moved]);
    match present {
        Source::Model => {
            sheet.replace(2, true, true);
            sheet.publish();
        }
        _ => dictionary(&sheet, true),
    }
    check(&sheet, "签过的提及复活");

    // 两方再合回去：不论哪一代，都在一起。拆走的是留下编号自己的提及时，
    // 这个编号换过指向，合并另有保护，不在这里测。
    if by_root {
        return;
    }
    let root = merge(&sheet, &root, &moved);
    match present {
        Source::Model => sheet.revoke(),
        _ => dictionary(&sheet, false),
    }
    assert_eq!(live_mentions(&sheet, &root), mentions_of(&sheet, &names));
}

#[test]
fn ers_005_account_split_from_the_header_mention_keeps_its_slot() {
    account_split_side_keeps_its_slot(Source::Model, false);
    account_split_side_keeps_its_slot(Source::Model, true);
}

#[test]
fn ers_005_account_split_from_the_dictionary_mention_keeps_its_slot() {
    account_split_side_keeps_its_slot(Source::Rule, false);
    account_split_side_keeps_its_slot(Source::Rule, true);
}

/// 同一格先后登记过两个人：以后登记的为准，先登记的那个不会随提及复活顶掉它。
#[test]
fn ers_005_later_registration_of_the_same_slot_stays_in_charge() {
    let sheet = Sheet::new(&NAMES[..1], false);
    let first = sheet.register(NAMES[0]);
    dictionary(&sheet, true);
    sheet.revoke();
    assert!(sheet.people().is_empty(), "登记里没有后来的规则提及");
    let second = sheet.register_from(NAMES[0], Source::Rule);
    assert_ne!(first, second);
    assert_eq!(sheet.people(), [second.clone()].into());
    sheet.rerun();
    assert_eq!(sheet.people(), [second.clone()].into());
    sheet.assert_alive(&second, "表头提及复活");
    assert_eq!(
        live_mentions(&sheet, &second),
        mentions_of(&sheet, &NAMES[..1])
    );
    assert!(live_mentions(&sheet, &first).is_empty());
    assert_same_after_reopen(&sheet, &[&first, &second]);
}

/// 四次大拆分都已签过名：每次发布都要重放它们，工作量不能按人数相乘。
/// 直接签决定、不经命令发布，等于在旧版里签完再换新版。
#[test]
fn ers_005_four_large_signed_splits_still_publish() {
    const SPLITS: usize = 4;
    const MOVED: usize = 150;
    let digit = |n: usize| ["清", "望", "听", "知", "砚", "舒", "澜", "秋", "遥", "和"][n % 10];
    let names: Vec<_> = (0..SPLITS * (MOVED + 1))
        .map(|n| {
            let family = ["林", "周", "陈", "许", "沈", "江", "顾"][n / 100];
            format!("{family}{}{}", digit(n / 10), digit(n))
        })
        .collect();
    let refs: Vec<_> = names.iter().map(String::as_str).collect();
    let sheet = Sheet::new(&refs, true);
    let mentions = sheet.mentions();
    assert_eq!(mentions.len(), names.len() * 2);
    let mut groups = std::collections::BTreeMap::<String, Vec<_>>::new();
    for m in &mentions {
        groups.entry(m.raw.clone()).or_default().push(m);
    }
    let allocate = |at| {
        let id = crate::infra::ids::uuid_v7_at(at).unwrap();
        format!("ent_{}", id.replace('-', ""))
    };
    let people: Vec<_> = groups
        .values()
        .zip(1_700_000_000_000..)
        .map(|(group, at)| registered_person(allocate(at), group))
        .collect();
    let signer = &sheet.project.runtime.client;
    let mut sides = Vec::new();
    // 每条决定各用一个事务，先后才分得清。
    let sign = |payload| {
        write_tx(&sheet.project.session, |tx| {
            decision::append_local(tx, signer, Source::Human, payload).unwrap();
            Ok::<_, SqlError>(())
        });
    };
    for entity in &people {
        sign(DecisionPayload::CreateSoft {
            entity: entity.clone(),
        });
    }
    for (class, at) in people.chunks(MOVED + 1).zip(1_710_000_000_000..) {
        let (left, right) = class.split_at(1);
        sign(DecisionPayload::Merge {
            left: left.to_vec(),
            right: right.to_vec(),
        });
        let moves: Vec<_> = right
            .iter()
            .flat_map(|p| {
                p.supports.iter().map(|s| DecisionSupportMove {
                    basis_entity_id: p.id.clone(),
                    role: s.role.clone(),
                    evidence: s.evidence.clone(),
                    from_entity_id: p.id.clone(),
                    previous_operation_id: None,
                })
            })
            .collect();
        let new_entity = DecisionIdentity {
            id: allocate(at),
            entity_type: EntityType::Person,
            identity_kind: EntityIdentityKind::ManualPartition,
            canon_v: None,
            supports: right.iter().flat_map(|p| p.supports.clone()).collect(),
        };
        sides.push((left[0].id.clone(), new_entity.id.clone()));
        sign(DecisionPayload::Split {
            original: class.to_vec(),
            separated_from: Vec::new(),
            new_entity,
            moves,
        });
    }
    ok(&sheet.engine, "extract.run", json!({"doc":sheet.doc}));
    sheet.publish();
    let expected: BTreeSet<_> = sides.iter().flat_map(|(a, b)| [a, b]).cloned().collect();
    assert_eq!(sheet.people(), expected);
}

/// 撤销列只退掉划入的一条提及时，拆出的新编号要确认；重跑表头后同一提及复活，又直接可用。
#[test]
fn ers_005_llm_006_split_new_id_is_usable_again_after_header_rerun() {
    let sheet = Sheet::new(&NAMES[..2], true);
    let ids = [0, 1].map(|n| sheet.register(NAMES[n]));
    let root = merge(&sheet, &ids[0], &ids[1]);
    let second = person_mentions(&sheet, NAMES[1]);
    assert_eq!(second.len(), 2);
    let new = split(&sheet, &root, &second);
    ok(&sheet.engine, "entity.confirm", json!({"id":new}));

    sheet.revoke();
    let error = sheet
        .engine
        .run_command("entity.confirm", json!({"id":new}))
        .unwrap_err();
    assert_eq!(
        error.code,
        clairmap_contracts::cli::ErrorCode::EntityIdSplit
    );
    let params = error.advice.unwrap().params;
    assert_eq!(params["can_confirm_current"], true);
    assert_eq!(params["current_entity_id"], new);

    sheet.rerun();
    ok(&sheet.engine, "entity.confirm", json!({"id":new}));
    sheet.assert_alive(&new, "重跑表头");
    for (id, name) in [(&root, NAMES[0]), (&new, NAMES[1])] {
        let expected: BTreeSet<_> = person_mentions(&sheet, name).into_iter().collect();
        assert_eq!(expected.len(), 2);
        assert_eq!(live_mentions(&sheet, id), expected);
    }
}

/// 一位登记过的人、一位拆出的人，都只有表头提及，撤销列后一起退役，再照提示重新分析表头找回。
pub(crate) fn people_restored_after_column_revoke(
    prepare: impl FnOnce(&Engine),
    retired: impl FnOnce(&Engine, &[(String, &str); 2]),
    restored: impl FnOnce(&Engine, &[(String, &str); 2]),
) {
    let sheet = Sheet::new(&NAMES, false);
    prepare(&sheet.engine);
    // 加模型配置会改变规则输入，重算后才能登记。
    sheet.publish();
    let ids = NAMES.map(|name| sheet.register(name));
    let root = merge(&sheet, &ids[1], &ids[2]);
    let new = split(&sheet, &root, &person_mentions(&sheet, NAMES[2]));
    ok(&sheet.engine, "entity.confirm", json!({"id":new}));
    let people = [(ids[0].clone(), NAMES[0]), (new, NAMES[2])];
    sheet.revoke();
    assert!(sheet.people().is_empty());
    retired(&sheet.engine, &people);
    sheet.rerun();
    for (id, _) in &people {
        sheet.assert_alive(id, "重跑表头");
    }
    ok(&sheet.engine, "finding.run", json!({"all":true}));
    ok(&sheet.engine, "pipeline.run", json!({}));
    restored(&sheet.engine, &people);
}
