//! 同一提及只换了修订、没换内容时，人工决定依据的证据仍然有效（ontology.md“证据”）。

use std::collections::BTreeSet;

use clairmap_contracts::ir::BlockKind;
use clairmap_contracts::ontology::{EntityType, Source};
use clairmap_rules::engine::confidence::ModelColumnSignals;
use serde_json::{Value, json};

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
    let steps: [(&str, fn(&Sheet)); 2] = if revoke_first {
        [("撤销列", Sheet::revoke), ("重跑表头", Sheet::rerun)]
    } else {
        [("重跑表头", Sheet::rerun), ("撤销列", Sheet::revoke)]
    };
    for (step, run) in steps {
        run(&sheet);
        assert_eq!(sheet.people(), [id.clone()].into(), "{step}之后人员数");
        sheet.assert_alive(&id, step);
    }
    assert!(sheet.mention(NAMES[0], Source::Rule).revision > rule.revision);
}

fn touch(project: &TestProject, mention: &str, change: &str) {
    write_tx(&project.session, |tx| {
        let (by, hlc) = (tx.client_id().to_owned(), tx.hlc_packed());
        // xtask-allow(R1): 测试单独改一列；生产里这几列由抽取模块一起写。
        let sql = format!(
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
