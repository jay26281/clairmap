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
