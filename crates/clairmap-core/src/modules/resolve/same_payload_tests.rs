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

const NAMES: [&str; 3] = ["林知遥", "周望舒", "陈砚秋"];

fn ok(engine: &Engine, command: &str, args: Value) -> Value {
    let reply = crate::commands::with_test_read_budget(None, || engine.run_command(command, args))
        .unwrap_or_else(|error| panic!("{command}: {error}"));
    assert!(reply.error.is_none(), "{command}: {:?}", reply.error);
    reply.data
}

/// 一张带“接收人”列的表。词典开着时，同一格另有一条不带列分数的规则提及。
struct Sheet {
    project: TestProject,
    engine: Engine,
    doc: String,
    header: String,
    cells: Vec<(u32, String, String)>,
    note: Value,
}

impl Sheet {
    fn new(names: &[&str], dictionary: bool) -> Self {
        let project = TestProject::new();
        let engine = project.env.engine();
        if dictionary {
            let path = project.env.root().join("people.dict.toml");
            let mut body = String::from(
                "format_version = 1\nid = \"example.people\"\nname = \"虚构人员\"\nversion = \"1.0.0\"\n\
                 kind = \"keywords\"\nproduces = \"person\"\n",
            );
            for name in names {
                body.push_str(&format!("\n[[entries]]\nkey = \"{name}\"\n"));
            }
            std::fs::write(&path, body).unwrap();
            ok(
                &engine,
                "dict.import",
                json!({"path":path,"to_project":true}),
            );
        }
        let note = ok(
            &engine,
            "note.add",
            json!({"text":names.join("\n"),"no_parse":true}),
        );
        let mut sheet = Self {
            doc: note["document_id"].as_str().unwrap().to_owned(),
            project,
            engine,
            header: String::new(),
            cells: Vec::new(),
            note: note["note_id"].clone(),
        };
        sheet.stage(1, names);
        // 登记之前：表头提及已有，规则提及还没有列分数。
        sheet.replace(1, true, false);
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
                kind: EntityType::Person,
                column: Some(ColumnSource {
                    header_id: self.header.clone(),
                    label: "person".into(),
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
                label: "person".into(),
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

    fn publish(&self) {
        ok(&self.engine, "extract.run", json!({}));
        assert_eq!(
            ok(&self.engine, "entity.list", json!({}))["projection"]["state"],
            "current"
        );
    }

    fn mentions(&self) -> Vec<extract::GraphMention> {
        self.project
            .session
            .db
            .read(|view| extract::graph_mentions(view, &self.doc, 5000))
            .unwrap()
            .into_iter()
            .filter(|m| m.entity_type == EntityType::Person)
            .collect()
    }

    fn mention(&self, raw: &str, source: Source) -> extract::GraphMention {
        self.mentions()
            .into_iter()
            .find(|m| m.raw == raw && m.source == source)
            .unwrap_or_else(|| panic!("缺少 {source:?} 提及"))
    }

    fn register(&self, raw: &str) -> String {
        let mention = self.mention(raw, Source::Model);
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

#[test]
fn ers_005_scored_record_host_cannot_be_registered_twice() {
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
    ok(&engine, "entity.confirm", json!({"id":host["id"]}));
    let mention = project
        .session
        .db
        .read(|view| extract::graph_mentions(view, &doc, 100))
        .unwrap()
        .into_iter()
        .find(|m| m.entity_type == EntityType::Host)
        .unwrap();
    touch(&project, &mention.id, "confidence=0.61");
    let refused = engine.run_command("entity.create", json!({"mention":mention.id}));
    assert_eq!(
        refused.err().map(|error| error.code),
        Some(clairmap_contracts::cli::ErrorCode::Conflict),
        "已确认的主机只改了分数，同一提及不能再登记成另一个"
    );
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
    let shown: Vec<_> = ids.iter().map(|id| pages(engine, id)).collect();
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
    assert!(moved_witness(&identity, &moved, &current).is_err());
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
        .map(|(group, at)| DecisionIdentity {
            id: format!(
                "ent_{}",
                crate::infra::ids::uuid_v7_at(at).unwrap().replace('-', "")
            ),
            entity_type: EntityType::Person,
            identity_kind: EntityIdentityKind::ManualSoft,
            canon_v: None,
            supports: group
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
