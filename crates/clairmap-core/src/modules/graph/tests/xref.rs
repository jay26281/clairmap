use super::*;

fn ledger(p: &TestProject, engine: &Engine, name: &str, user: &str) -> (String, String) {
    let data = ok(engine, "note.add", json!({"text":user,"no_parse":true}));
    let doc = data["document_id"].as_str().unwrap().to_owned();
    let columns = [
        "账号",
        "所在系统",
        "账号类型",
        "用途",
        user,
        name,
        "数据库应用账号",
        "每日核对",
    ];
    let mut blocks = vec![(
        None,
        BlockKind::Table {
            rows: 2,
            columns: 4,
        },
        "",
    )];
    blocks.extend(columns.into_iter().enumerate().map(|(i, text)| {
        (
            Some(0),
            BlockKind::TableCell {
                row: (i / 4) as u32,
                column: (i % 4) as u32,
                row_span: 1,
                col_span: 1,
            },
            text,
        )
    }));
    stage_model_blocks(&p.session, &doc, 1, false, &blocks);
    (doc, data["note_id"].as_str().unwrap().to_owned())
}

fn cross(engine: &Engine) -> Value {
    ok(engine, "relation.list", json!({"basis":"cross_document"}))["items"].clone()
}

fn drive(engine: &Engine) {
    let run = ok(
        engine,
        "pipeline.run",
        json!({"segment":["graph"],"budget_secs":30}),
    );
    let graph = run["segments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["segment"] == "graph")
        .unwrap();
    assert_eq!(graph["state"], "idle");
    assert_eq!(graph["remaining"], 0);
}

#[test]
fn grf_009_cross_document_publishes_evidence_and_withdraws_on_lifecycle_changes() {
    let p = TestProject::new();
    let engine = p.env.engine();
    let txt = "reportdb 上给“每日核对”用的数据库应用账号口令改成了 Dm9#Cu8_Lp";
    let memo = ok(&engine, "note.add", json!({"text":txt,"no_parse":true}));
    let memo_doc = memo["document_id"].as_str().unwrap();
    stage_body(&p, memo_doc, 1, false, txt);
    assert_eq!(ok(&engine, "extract.run", json!({}))["done"], 1);
    drive(&engine);
    assert_eq!(cross(&engine), json!([]));

    let (ledger_doc, ledger_note) = ledger(&p, &engine, "reportdb", "daily_reader");
    ledger(&p, &engine, "reportdb-test", "test_reader");
    assert_eq!(ok(&engine, "extract.run", json!({}))["done"], 2);
    drive(&engine);
    let list = cross(&engine);
    assert_eq!(list.as_array().unwrap().len(), 1);
    let edge = &list[0];
    let id = &edge["id"];
    assert_eq!(edge["cross_document"]["account_document_id"], ledger_doc);
    assert_eq!(edge["cross_document"]["credential_document_id"], memo_doc);
    assert_eq!(edge["cross_document"]["candidate_count"], 1);
    assert_eq!(edge["cross_document"]["layer"], "purpose_match");
    assert!(edge["confidence"].as_f64().unwrap() <= 0.79);
    let detail = ok(&engine, "relation.show", json!({"id":id}));
    assert_eq!(detail["evidence"].as_array().unwrap().len(), 2);
    assert_eq!(detail["xref_descriptions"].as_array().unwrap().len(), 2);
    assert_eq!(
        ok(
            &engine,
            "relation.list",
            json!({"basis":"local","type":"uses_credential"})
        )["items"],
        json!([])
    );
    // REQ: GRF-008
    let runtime = engine.runtime().unwrap();
    let documents = [memo_doc.to_owned(), ledger_doc.clone()];
    runtime
        .global
        .read(|global| {
            Ok(p.session.db.read(|view| {
                Ok(crate::modules::graph::with_risk_snapshot(
                    view,
                    global,
                    |snapshot| {
                        let relations =
                            crate::modules::graph::risk_relations(snapshot, &documents, &|| false)?;
                        assert!(relations.iter().all(|row| {
                            row.relation.relation_type
                                != clairmap_contracts::ontology::RelationType::UsesCredential
                        }));
                        Ok(())
                    },
                ))
            }))
        })
        .unwrap()
        .unwrap()
        .unwrap();
    for doc in [memo_doc, ledger_doc.as_str()] {
        assert_eq!(
            ok(
                &engine,
                "relation.list",
                json!({"doc":doc,"basis":"cross_document"})
            )["items"][0]["id"],
            *id
        );
    }

    let note = &memo["note_id"];
    let versions = ok(&engine, "note.history", json!({"note":note}));
    let version = &versions["versions"][0]["version_id"];
    ok(
        &engine,
        "note.edit",
        json!({"note":note,"base_version":version,"text":"归档旧说明","no_parse":true}),
    );
    assert_eq!(cross(&engine), json!([]));
    drive(&engine);
    assert_eq!(cross(&engine), json!([]));

    let memo_doc = document(&p, &engine, &format!("{txt}。请在本周核对。"));
    assert_eq!(ok(&engine, "extract.run", json!({}))["done"], 1);
    drive(&engine);
    let rows = cross(&engine);
    assert_eq!(
        rows[0]["cross_document"]["credential_document_id"],
        memo_doc
    );
    let new_id = &rows[0]["id"];
    ok(
        &engine,
        "note.delete",
        json!({"note":ledger_note,"yes":true}),
    );
    assert_eq!(cross(&engine), json!([]));
    drive(&engine);
    assert_eq!(cross(&engine), json!([]));
    assert!(
        engine
            .run_command("relation.show", json!({"id":new_id}))
            .is_err()
    );
}

#[test]
fn grf_009_cross_document_background_backfill_converges_with_incremental() {
    let p = TestProject::new();
    let engine = p.env.engine();
    let facts = [
        (
            "warehouse",
            "daily_reader",
            "warehouse 上给“每日核对”用的数据库应用账号口令改成了 Vq8#Rz9_Lt",
        ),
        (
            "report",
            "report_reader",
            "report 上给“每日核对”用的数据库应用账号口令改成了 Bh7#Lz3_Tn",
        ),
    ];
    // 固定种子的洗牌让回归可复现，并覆盖口令和台账分别先到。
    let mut order = [0, 1, 2, 3];
    let mut seed = 2u32;
    for i in (1..order.len()).rev() {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        order.swap(i, (seed >> 16) as usize % (i + 1));
    }
    for i in order {
        let (target, user, text) = facts[i / 2];
        if i % 2 == 0 {
            document(&p, &engine, text);
        } else {
            ledger(&p, &engine, target, user);
        }
        assert_eq!(ok(&engine, "extract.run", json!({}))["done"], 1);
        drive(&engine);
    }
    let incremental = cross(&engine);
    assert_eq!(incremental.as_array().unwrap().len(), 2);

    // 保留旧版正式发布与抽取证明，只清空本次迁移创建的派生表。
    write_tx(&p.session, |tx| {
        for sql in [
            "DELETE FROM grf_relation_evidence WHERE relation_id IN (SELECT relation_id FROM grf_xref_edge)",
            "DELETE FROM grf_relation WHERE id IN (SELECT relation_id FROM grf_xref_edge)",
            "DELETE FROM grf_xref_edge",
            "DELETE FROM grf_xref_bucket",
            "DELETE FROM grf_xref_descriptor",
            "DELETE FROM grf_xref_profile",
            "UPDATE grf_projection_state SET policy_revision=2",
            "UPDATE grf_doc_projection SET published_input=json_set(published_input,'$.policy_revision',2) WHERE published_input IS NOT NULL",
        ] {
            tx.execute(sql, &[])?;
        }
        Ok::<_, SqlError>(())
    });
    let status = ok(&engine, "pipeline.status", json!({}));
    let graph = status["segments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["segment"] == "graph")
        .unwrap();
    assert_eq!(graph["xref_backfill"], true);
    assert_eq!(graph["summary_pending"], true);
    assert_eq!(graph["state"], "queued");
    drive(&engine);
    assert_eq!(cross(&engine), incremental);
}

/// 收进词表的虚构人名。
const PERSON: &str = "程予安";
const MEMO: &str = "reportdb 上给“每日核对”用的数据库应用账号口令改成了 Dm9#Cu8_Lp";

/// 一份写口令的说明、一份账号台账，两份之间有一条跨文件关系；另有一份带词表人名的资料。
struct Linked {
    p: TestProject,
    engine: Engine,
    memo: String,
    ledger: String,
    ledger_note: String,
    named: String,
}

impl Linked {
    fn new() -> Self {
        let p = TestProject::new();
        let engine = p.env.engine();
        let memo = document(&p, &engine, MEMO);
        let (ledger, ledger_note) = ledger(&p, &engine, "reportdb", "daily_reader");
        let named = document(&p, &engine, &format!("登记人{PERSON}，复核人闻人未晞。"));
        let case = Self {
            p,
            engine,
            memo,
            ledger,
            ledger_note,
            named,
        };
        case.collect(PERSON);
        ok(&case.engine, "extract.run", json!({}));
        case.settle();
        assert_eq!(cross(&case.engine).as_array().unwrap().len(), 1);
        case
    }

    fn collect(&self, word: &str) {
        let added = write_tx(&self.p.session, |tx| {
            extract::collect_model_dictionary_fixture(tx, &self.named, [(EntityType::Person, word)])
        });
        assert_eq!(added, 1);
    }

    /// 只跑图谱，到它不再排队。换规则后要装配规则集，机器忙时一次运行可能做不完。
    fn graph(&self) {
        for _ in 0..20 {
            ok(&self.engine, "pipeline.run", json!({"segment": ["graph"]}));
            let status = ok(&self.engine, "pipeline.status", json!({}));
            let rows = status["segments"].as_array().unwrap();
            if rows
                .iter()
                .any(|row| row["segment"] == "graph" && row["state"] != "queued")
            {
                return;
            }
        }
        panic!("图谱停不下来");
    }

    /// 流水线跑到图谱与风险都不再排队。
    fn settle(&self) {
        for _ in 0..20 {
            ok(&self.engine, "pipeline.run", json!({}));
            let status = ok(&self.engine, "pipeline.status", json!({}));
            let busy = |name: &str| {
                let rows = status["segments"].as_array().unwrap();
                rows.iter()
                    .any(|row| row["segment"] == name && row["state"] == "queued")
            };
            if !busy("graph") && !busy("risk") {
                return;
            }
        }
        panic!("流水线停不下来");
    }

    /// 关系的编号、两端与状态。
    fn edges(&self) -> Vec<(Value, Value, Value, Value)> {
        cross(&self.engine)
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                (
                    row["id"].clone(),
                    row["from"]["id"].clone(),
                    row["to"]["id"].clone(),
                    row["state"].clone(),
                )
            })
            .collect()
    }

    fn risk_queue(&self) -> u64 {
        self.p
            .session
            .db
            .read(crate::modules::rsk::queued)
            .unwrap()
            .0
    }

    /// 各桶一共排过几次。
    fn bucket_revisions(&self) -> i64 {
        self.p
            .session
            .db
            .read(|view| {
                view.query_i64(
                    "SELECT coalesce(sum(pending_revision),0) FROM grf_xref_bucket",
                    &[],
                )
            })
            .unwrap()
    }
}

type RuleChange = fn(&Linked);

/// 让已抽取的资料全部要重抽的四种变化。
const RULE_CHANGES: [(&str, RuleChange); 4] = [
    ("收进新词", |case| case.collect("闻人未晞")),
    ("停用规则", |case| {
        ok(
            &case.engine,
            "rule.disable",
            json!({"target": "clairmap.network/net.ipv4-private"}),
        );
    }),
    ("撤销词表", |case| {
        ok(&case.engine, "llm.dictionary-revoke", json!({"yes": true}));
    }),
    ("引擎换版", |case| {
        write_tx(&case.p.session, super::super::rule_version::age_for_test);
    }),
];

// REQ: GRF-009、PLT-019
/// 规则或词表变了、还没重抽时，跨文件关系照旧看得见，也不惊动风险；重抽以后编号不变。
#[test]
fn grf_009_cross_document_survives_rule_changes_until_reextraction() {
    for (name, change) in RULE_CHANGES {
        let case = Linked::new();
        let before = case.edges();
        assert_eq!(case.risk_queue(), 0);
        change(&case);
        case.graph();
        assert_eq!(case.edges(), before, "{name}：只跑图谱");
        assert_eq!(case.risk_queue(), 0, "{name}：旧资料又排进了风险");
        case.settle();
        assert_eq!(case.edges(), before, "{name}：跑完流水线");
        let stale = ok(&case.engine, "extract.status", json!({}))["documents_stale"].clone();
        assert_eq!(stale, 3, "{name}：夹具须全部要重抽");
        ok(&case.engine, "extract.run", json!({"stale": true}));
        case.settle();
        assert_eq!(case.edges(), before, "{name}：重抽以后");
    }
}

/// 只重抽了一头时，关系按两份资料各自上次完整发布的内容算，编号与人工决定都不变。
#[test]
fn grf_009_cross_document_survives_reextracting_one_end() {
    for memo_first in [true, false] {
        let case = Linked::new();
        let account = cross(&case.engine)[0]["from"]["id"].clone();
        ok(&case.engine, "entity.confirm", json!({"id": account}));
        // 关系的人工决定还没有命令，直接写进状态列。
        write_tx(&case.p.session, |tx| {
            tx.execute(
                "UPDATE grf_relation SET state='confirmed'
                 WHERE id IN (SELECT relation_id FROM grf_xref_edge)",
                &[],
            )
        });
        case.settle();
        let before = case.edges();
        assert_eq!(before[0].3, "confirmed");
        case.collect("闻人未晞");
        case.settle();
        let (first, second) = if memo_first {
            (&case.memo, &case.ledger)
        } else {
            (&case.ledger, &case.memo)
        };
        for doc in [first, second] {
            ok(&case.engine, "extract.run", json!({"doc": doc}));
            case.settle();
            assert_eq!(case.edges(), before, "先抽说明={memo_first}");
            let shown = ok(&case.engine, "entity.show", json!({"id": account}));
            assert_eq!(shown["entity"]["state"], "confirmed", "{shown}");
        }
    }
}

/// 规则变了以后真删掉的资料，关系照常去掉。
#[test]
fn grf_009_cross_document_still_drops_deleted_documents_after_rule_changes() {
    for (name, change) in RULE_CHANGES {
        let case = Linked::new();
        change(&case);
        case.graph();
        ok(
            &case.engine,
            "note.delete",
            json!({"note": case.ledger_note, "yes": true}),
        );
        case.graph();
        assert_eq!(cross(&case.engine), json!([]), "{name}");
        let live = case.p.session.db.read(|view| {
            view.query_i64(
                "SELECT count(*) FROM grf_xref_edge WHERE candidate IS NOT NULL",
                &[],
            )
        });
        assert_eq!(live.unwrap(), 0, "{name}");
    }
}

/// 加、删模型配置会让规则证明重做，但有效规则没变，跨文件关系不必重算。
#[test]
fn grf_009_cross_document_is_not_recalculated_when_valid_rules_are_the_same() {
    let case = Linked::new();
    let before = case.bucket_revisions();
    assert!(before > 0);
    ok(
        &case.engine,
        "llm.config-add",
        json!({"name": "local-map", "protocol": "openai", "base_url": "http://127.0.0.1:1/v1",
               "model": "fixture", "kind": "local", "tier": "2C"}),
    );
    case.settle();
    assert_eq!(case.bucket_revisions(), before, "加配置");
    ok(
        &case.engine,
        "llm.config-remove",
        json!({"name": "local-map", "yes": true}),
    );
    case.settle();
    assert_eq!(case.bucket_revisions(), before, "删配置");
}

/// 旧版程序重算过的桶会漏掉按另一个指纹发布的资料。再换回新版时规则没变，也要补回来，编号不变，只补一次。
#[test]
fn grf_009_cross_document_returns_after_an_older_program_dropped_it() {
    let case = Linked::new();
    let before = case.edges();
    write_tx(&case.p.session, |tx| {
        for sql in [
            "UPDATE grf_xref_edge SET candidate=NULL,deleted=1",
            "UPDATE grf_relation SET deleted=1 WHERE id IN (SELECT relation_id FROM grf_xref_edge)",
            "UPDATE grf_xref_bucket SET pending_revision=pending_revision+1,
                    published_revision=pending_revision+1",
        ] {
            tx.execute(sql, &[])?;
        }
        Ok::<_, SqlError>(())
    });
    assert!(case.edges().is_empty());
    case.settle();
    assert_eq!(case.edges(), before);
    let revisions = case.bucket_revisions();
    case.settle();
    assert_eq!(case.bucket_revisions(), revisions, "反复重算");
}
