//! 图谱可视化查询的快照、统计与筛选回归。

use clairmap_contracts::cli::ErrorCode;

use super::*;

fn clone_relation(
    tx: &mut crate::infra::db::Tx<'_>,
    id: &str,
    source: &str,
    ty: &str,
    from: &str,
    to: &str,
) -> Result<(), SqlError> {
    tx.execute(
        "INSERT INTO grf_relation(id,relation_type,from_basis_id,to_basis_id,from_entity_id,to_entity_id,state,confidence,sources_json,created_by,created_hlc)
         SELECT ?1,?3,?4,?5,?4,?5,state,confidence,sources_json,created_by,created_hlc FROM grf_relation WHERE id=?2",
        &[id.into(), source.into(), ty.into(), from.into(), to.into()],
    )?;
    tx.execute(
        "INSERT INTO grf_relation_evidence(relation_id,mention_id,role,document_id,evidence_generation,payload_revision,payload_revision_by,source,created_by,created_hlc)
         SELECT ?1,mention_id,role,document_id,evidence_generation,payload_revision,payload_revision_by,source,created_by,created_hlc
         FROM grf_relation_evidence WHERE relation_id=?2",
        &[id.into(), source.into()],
    )?;
    Ok(())
}

#[test]
#[ignore = "规模实测：用 release 单独运行"]
fn ers_002_bench_entity_list_20k() {
    use std::time::Instant;

    let f = fixture();
    let engine = f.p.env.engine();
    write_tx(&f.p.session, |tx| {
        for ordinal in 0..19_998 {
            let entity = format!("ent_ffff{ordinal:028x}");
            resolve::seed_read_peer(tx, &f.service, &entity)?;
            if ordinal < 400 {
                let edge = format!("rel_ffff{ordinal:028x}");
                clone_relation(tx, &edge, EDGE, "has_service", &f.ip, &entity)?;
            }
        }
        Ok::<_, SqlError>(())
    });
    for (name, query, sort) in [
        ("selective_query", Some("１００.４２"), "value_asc"),
        ("broad_query", Some("ＦＩＸＴＵＲＥ"), "value_desc"),
        ("value", None, "value_desc"),
        ("confidence", None, "confidence_desc"),
        ("evidence", None, "evidence_desc"),
        ("degree", None, "degree_desc"),
    ] {
        let params = json!({"query":query, "sort":sort, "limit":50});
        let mut samples = Vec::new();
        for _ in 0..20 {
            let start = Instant::now();
            let reply = command_ok(&engine, "entity.list", params.clone());
            samples.push(start.elapsed().as_micros());
            assert_eq!(
                reply["items"].as_array().unwrap().len(),
                if name == "selective_query" { 1 } else { 50 }
            );
        }
        samples.sort_unstable();
        println!(
            "{name}: p50_us={} p95_us={} max_us={}",
            samples[9], samples[18], samples[19]
        );
        assert!(samples[18] < 1_000_000);
    }
}

#[test]
fn ers_002_entity_search_sort_and_cursor_use_verified_summaries() {
    let f = fixture();
    let engine = f.p.env.engine();
    write_tx(&f.p.session, |tx| {
        resolve::seed_named_peer(
            tx,
            &f.service,
            "ent_ffffffffffffffffffffffffffffffff",
            "service",
            "显示标签",
            None,
        )
    });
    let matching = ok(
        &engine,
        "entity.list",
        json!({"query":"ＦＩＸＴＵＲＥ","sort":"value_asc","limit":1}),
    );
    assert_eq!(matching["items"][0]["id"], f.service);
    let cursor = &matching["next_cursor"];
    let next = ok(
        &engine,
        "entity.list",
        json!({"query":"fixture","sort":"value_asc","limit":1,"cursor":cursor}),
    );
    assert_eq!(
        next["items"][0]["id"],
        "ent_ffffffffffffffffffffffffffffffff"
    );
    assert!(next["next_cursor"].is_null());
    for changed in [
        json!({"query":"fixture","sort":"value_desc","cursor":cursor}),
        json!({"query":"198","sort":"value_asc","cursor":cursor}),
    ] {
        assert!(
            engine
                .run_command("entity.list", changed)
                .is_err_and(|e| e.code == ErrorCode::Usage)
        );
    }
    let degree = |sort| ok(&engine, "entity.list", json!({"sort":sort}));
    assert_eq!(degree("degree_asc")["items"][0]["degree"], 0);
    assert_eq!(degree("degree_desc")["items"][0]["degree"], 1);
    assert_eq!(degree("value_asc")["items"][0]["id"], f.ip);
    assert_eq!(degree("value_desc")["items"][2]["id"], f.ip);
}

#[test]
fn ers_002_grf_001_entity_list_related_endpoints_preserve_account_scope() {
    let f = fixture();
    let engine = f.p.env.engine();
    let credential = "ent_22222222222222222222222222222222";
    write_tx(&f.p.session, |tx| {
        resolve::seed_named_peer(
            tx,
            &f.ip,
            credential,
            "credential",
            "合成样本",
            Some("合成样本"),
        )?;
        for i in 0..4 {
            let account = format!("ent_aaaa{i:028x}");
            let host = format!("ent_bbbb{i:028x}");
            let value = if i == 1 {
                "?doc:fixture#sample_app".to_owned()
            } else {
                format!("sample_app@sample-db{i:02}")
            };
            resolve::seed_named_peer(tx, &f.ip, &account, "account", "sample_app", Some(&value))?;
            resolve::seed_named_peer(
                tx,
                &f.ip,
                &host,
                "host",
                "夹具主机",
                Some(&format!("sample-db{i:02}")),
            )?;
            clone_relation(
                tx,
                &format!("rel_aaaa{i:028x}"),
                EDGE,
                "uses_credential",
                &account,
                credential,
            )?;
            clone_relation(
                tx,
                &format!("rel_bbbb{i:028x}"),
                EDGE,
                "has_account",
                &host,
                &account,
            )?;
            if i == 0 {
                clone_relation(
                    tx,
                    "rel_cccccccccccccccccccccccccccccccc",
                    EDGE,
                    "uses_credential",
                    &host,
                    credential,
                )?;
            }
        }
        Ok::<_, SqlError>(())
    });
    let plain = ok(&engine, "entity.list", json!({"type":"credential"}));
    assert!(plain["items"][0].get("related").is_none());
    let reply = ok(
        &engine,
        "entity.list",
        json!({"type":"credential","include_related":true}),
    );
    let item = &reply["items"][0];
    assert_eq!(item["degree"], 5);
    let related = &item["related"];
    assert!(related["accounts"][0]["normalized"] == "sample_app@sample-db00");
    assert!(related["accounts"][1]["normalized"] == "?doc:fixture#sample_app");
    assert!(related["hosts"][0]["normalized"] == "sample-db00");
    for (count, items) in [("host_count", "hosts"), ("account_count", "accounts")] {
        assert_eq!(related[count], 4);
        assert_eq!(related[items].as_array().unwrap().len(), 3);
        assert!(
            related[items][0]["id"].as_str().unwrap() < related[items][1]["id"].as_str().unwrap()
        );
    }

    // 超过 2 条就算多，一问就到点：只有这一个口令没数完，同页别的行照样有真数。
    let counting =
        |checks, name, params| resolve::with_test_counting(2, checks, || ok(&engine, name, params));
    let whole = ok(&engine, "entity.list", json!({"include_related":true}));
    for params in [
        json!({"include_related":true}),
        json!({"include_related":true,"sort":"evidence_desc"}),
        json!({"include_related":true,"sort":"degree_desc"}),
        json!({"include_related":true,"sort":"degree_asc"}),
        json!({"category":"credential","limit":50}),
        json!({"category":"identity","limit":50}),
    ] {
        let page = counting(0, "entity.list", params.clone());
        let items = page["items"].as_array().unwrap();
        assert!(!items.is_empty());
        for (place, row) in items.iter().enumerate() {
            let full = whole["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|full| full["id"] == row["id"])
                .unwrap();
            if row["id"] != credential {
                assert_eq!(row["degree"], full["degree"], "{params}");
                assert!(row.get("degree_incomplete").is_none());
                continue;
            }
            assert!(row.get("degree").is_none(), "没数完不给数，也不给 0");
            assert_eq!(row["degree_incomplete"], true);
            if params["include_related"] == true {
                let related = &row["related"];
                assert_eq!(related["counts_incomplete"], true);
                assert!(!related["accounts"].as_array().unwrap().is_empty());
            }
            // 按关系数排时排在多的那一头，不当成 0。
            match params["sort"].as_str() {
                Some("degree_desc") => assert_eq!(place, 0),
                Some("degree_asc") => assert_eq!(place, items.len() - 1),
                _ => {}
            }
        }
    }
    // 库还没读进内存、核对证据就把时间用完时，整页照常出：别的行不变，这一个写明没数完。
    for params in [
        json!({"include_related":true}),
        json!({"include_related":true,"sort":"evidence_desc"}),
        json!({"include_related":true,"sort":"degree_desc"}),
    ] {
        let page = resolve::with_test_check_time(std::time::Duration::ZERO, || {
            counting(1_000, "entity.list", params.clone())
        });
        let items = page["items"].as_array().unwrap();
        assert_eq!(items.len(), whole["items"].as_array().unwrap().len());
        for row in items {
            let full = whole["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|full| full["id"] == row["id"])
                .unwrap();
            if row["id"] != credential {
                assert_eq!(row, full, "{params}");
                continue;
            }
            assert_eq!(row["evidence_count"], full["evidence_count"]);
            assert!(row.get("degree").is_none());
            assert_eq!(row["degree_incomplete"], true);
            assert_eq!(row["related"]["counts_incomplete"], true);
        }
    }
    // 时限够时和平常一样，一条不差。
    assert_eq!(
        counting(1_000, "entity.list", json!({"include_related":true})),
        whole
    );
    let shown = counting(0, "entity.show", json!({"id":credential}));
    assert!(shown["entity"].get("degree").is_none());
    assert_eq!(shown["entity"]["degree_incomplete"], true);

    let near = json!({"entity":[credential]});
    let part = counting(0, "graph.neighbors", near.clone());
    assert_eq!(part["truncated"], true);
    let node = &part["nodes"][0];
    assert_eq!(node["counts_incomplete"], true);
    let seen = node["degree"].as_u64().unwrap();
    assert!((1..5).contains(&seen), "只是至少：{seen}");
    for other in &part["nodes"].as_array().unwrap()[1..] {
        assert!(other.get("counts_incomplete").is_none());
        assert!(other["degree"].as_u64().unwrap() > 0);
    }
    // 能给的边是完整的一条，不是聚合到一半的。
    let near_whole = ok(&engine, "graph.neighbors", near.clone());
    let edges = near_whole["edges"].as_array().unwrap();
    for edge in part["edges"].as_array().unwrap() {
        assert!(edges.contains(edge));
    }
    assert_eq!(counting(1_000, "graph.neighbors", near), near_whole);
}

#[test]
fn grf_005_grf_001_neighbors_are_bounded_and_stable() {
    let p = TestProject::new();
    let engine = p.env.engine();
    let doc = document(&p, &engine, "节点 198.51.100.42 端口 8443/tcp");
    document(&p, &engine, "password = SyntheticOnly-Lane9c-Example");
    ok(&engine, "extract.run", json!({}));
    let relation = ok(
        &engine,
        "relation.list",
        json!({"doc":doc,"type":"has_service"}),
    );
    let base = &relation["items"][0];
    let edge = base["id"].as_str().unwrap();
    let root = base["from"]["id"].as_str().unwrap();
    let service = base["to"]["id"].as_str().unwrap();
    let credential = ok(&engine, "entity.list", json!({"type":"credential"}));
    let credential = credential["items"][0]["id"].as_str().unwrap();
    write_tx(&p.session, |tx| {
        clone_relation(tx, EDGE, edge, "has_service", root, service)?;
        clone_relation(tx, UNSUPPORTED, edge, "co_occurs", service, credential)
    });

    let live = crate::modules::audit::list_events(&p.session.db)
        .unwrap()
        .len();
    let one = ok(&engine, "graph.neighbors", json!({"entity":[root]}));
    assert_eq!(one["nodes"].as_array().unwrap().len(), 2);
    assert_eq!(one["nodes"][1]["remaining_neighbors"], 1);
    assert_eq!(one["nodes"][1]["degree"], 2);
    assert_eq!(one["edges"][0]["base_edge_count"], 2);
    assert_eq!(one["truncated"], false);
    let two = ok(
        &engine,
        "graph.neighbors",
        json!({"entity":[root],"depth":2}),
    );
    assert_eq!(two["nodes"].as_array().unwrap().len(), 3);
    assert_eq!(two["nodes"][2]["id"], credential);
    assert_eq!(two["nodes"][2]["category"], "credential");
    assert_eq!(two["nodes"][2]["remaining_neighbors"], 0);
    assert_eq!(two["edges"].as_array().unwrap().len(), 2);

    let limited_args = json!({"entity":[root],"depth":2,"max_nodes":2});
    let limited = ok(&engine, "graph.neighbors", limited_args.clone());
    assert_eq!(limited, ok(&engine, "graph.neighbors", limited_args));
    assert_eq!(limited["truncated"], true);
    assert_eq!(limited["nodes"], one["nodes"]);
    let a = ok(
        &engine,
        "graph.neighbors",
        json!({"entity":[root, credential]}),
    );
    let b = ok(
        &engine,
        "graph.neighbors",
        json!({"entity":[credential, root, credential]}),
    );
    assert_eq!(a, b);
    assert_eq!(a["edges"].as_array().unwrap().len(), 2);
    let filtered = ok(
        &engine,
        "graph.neighbors",
        json!({"entity":[root], "depth":2, "type":["has_service", "has_account"]}),
    );
    assert_eq!(filtered["nodes"].as_array().unwrap().len(), 2);
    assert_eq!(filtered["nodes"][1]["degree"], 1);
    assert_eq!(filtered["nodes"][1]["remaining_neighbors"], 0);

    let list = ok(
        &engine,
        "entity.list",
        json!({"type":["ip","service","credential"],"category":"network","limit":1}),
    );
    let cursor = &list["next_cursor"];
    assert!(cursor.is_string());
    let next = ok(
        &engine,
        "entity.list",
        json!({"type":["credential","service","ip","ip"],"category":"network","cursor":cursor}),
    );
    let parallel = ok(
        &engine,
        "relation.list",
        json!({"type":["has_service","co_occurs"],"category":"network"}),
    );
    assert_eq!(parallel["items"].as_array().unwrap().len(), 2);
    let scoped = ok(
        &engine,
        "relation.list",
        json!({"type":["has_service","co_occurs"],"category":"credential"}),
    );
    assert_eq!(scoped["items"].as_array().unwrap().len(), 1);
    assert_eq!(scoped["items"][0]["type"], "co_occurs");
    assert!(
        ok(
            &engine,
            "entity.list",
            json!({"type":"credential","category":"network"})
        )["items"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    for row in [&list["items"][0], &next["items"][0]] {
        let detail = ok(&engine, "entity.show", json!({"id":row["id"]}));
        assert_eq!(detail["entity"]["degree"], row["degree"]);
        let expected = if row["id"] == root { 1 } else { 2 };
        assert_eq!(row["degree"], expected);
    }
    assert_eq!(
        crate::modules::audit::list_events(&p.session.db)
            .unwrap()
            .len(),
        live
    );
}

fn collect_summary(engine: &Engine, doc: Option<&str>, state: Option<&str>) -> (u64, u64) {
    let mut cursor = Value::Null;
    let mut nodes = 0;
    let mut edges = 0;
    loop {
        let data = ok(
            engine,
            "graph.summary",
            json!({"doc":doc,"state":state,"limit":1,"cursor":cursor}),
        );
        let page: clairmap_contracts::graph::GraphSummary = serde_json::from_value(data).unwrap();
        assert_eq!(page.projection.state, ProjectionState::Current);
        let by_type: u64 = page.by_type.into_iter().map(|row| row.count).sum();
        assert_eq!(
            by_type,
            page.by_category
                .into_iter()
                .map(|row| row.count)
                .sum::<u64>()
        );
        nodes += by_type;
        edges += page
            .by_relation
            .into_iter()
            .map(|row| row.count)
            .sum::<u64>();
        assert!(nodes + edges < 20);
        cursor = json!(page.next_cursor);
        if cursor.is_null() {
            return (nodes, edges);
        }
    }
}

#[test]
fn grf_005_summary_cursor_checks_scope_mac_and_generation() {
    let p = TestProject::new();
    let engine = p.env.engine();
    let a = document(&p, &engine, "甲节点 198.51.100.42 端口 8443/tcp");
    let b = document(&p, &engine, "乙节点 198.51.100.42 端口 8443/tcp");
    document(&p, &engine, "丙节点 198.51.100.77 端口 443/tcp");
    ok(&engine, "extract.run", json!({}));
    let stats = ok(&engine, "entity.stats", json!({}));
    assert_eq!(stats["page_count"], 4);
    assert_eq!(collect_summary(&engine, None, None), (4, 2));
    assert_eq!(collect_summary(&engine, Some(&a), None), (2, 1));
    assert_eq!(collect_summary(&engine, None, Some("rejected")), (0, 0));

    let first = ok(&engine, "graph.summary", json!({"doc":a,"limit":1}));
    let cursor = first["next_cursor"].as_str().unwrap();
    let mut forged = cursor.to_owned();
    forged.replace_range(0..1, if forged.starts_with('A') { "B" } else { "A" });
    for params in [
        json!({"doc":a,"cursor":forged}),
        json!({"doc":b,"cursor":cursor}),
        json!({"doc":a,"cursor":cursor,"state":"confirmed"}),
    ] {
        assert!(
            engine
                .run_command("graph.summary", params)
                .is_err_and(|e| e.code == ErrorCode::Usage)
        );
    }
    stage(&p, &a, 2, false);
    ok(&engine, "extract.run", json!({}));
    assert!(
        engine
            .run_command("graph.summary", json!({"doc":a,"cursor":cursor}))
            .is_err_and(|e| e.code == ErrorCode::Conflict)
    );
}

#[test]
fn grf_005_grf_001_graph_counts_follow_note_history_and_deletion() {
    let p = TestProject::new();
    let engine = p.env.engine();
    let body = "旧节点 198.51.100.42 端口 8443/tcp";
    let added = ok(&engine, "note.add", json!({"text":body,"no_parse":true}));
    let note = &added["note_id"];
    let old_doc = added["document_id"].as_str().unwrap();
    stage_body(&p, old_doc, 1, false, body);
    let active_doc = document(&p, &engine, "保留节点 198.51.100.42 端口 443/tcp");
    ok(&engine, "extract.run", json!({}));

    let history = ok(&engine, "note.history", json!({"note":note}));
    let version = &history["versions"][0]["version_id"];
    let old = ok(&engine, "relation.list", json!({"doc":old_doc}));
    let old_edge = &old["items"][0]["id"];
    let old_service = &old["items"][0]["to"]["id"];
    let root = &old["items"][0]["from"]["id"];
    let active = ok(&engine, "relation.list", json!({"doc":active_doc}));
    let active_service = &active["items"][0]["to"]["id"];
    assert_eq!(active["items"][0]["from"]["id"], *root);
    assert_ne!(old_service, active_service);

    let assert_active_counts = |nodes, edges| {
        assert_eq!(ok(&engine, "entity.stats", json!({}))["page_count"], nodes);
        let relations = ok(&engine, "relation.list", json!({}));
        assert_eq!(relations["items"].as_array().unwrap().len() as u64, edges);
        assert_eq!(collect_summary(&engine, None, None), (nodes, edges));
    };
    assert_active_counts(3, 2);
    let before = ok(&engine, "entity.show", json!({"id":root}));
    assert_eq!(before["entity"]["degree"], 2);
    engine.take_advice();

    crate::modules::graph::with_test_run_budget(std::time::Duration::ZERO, || {
        command_ok(
            &engine,
            "note.edit",
            json!({"note":note,"base_version":version,"text":"改后的笔记","no_parse":true}),
        );
    });
    let advice = engine.take_advice();
    assert_eq!(advice.len(), 1);
    assert_eq!(advice[0].code, "graph.republish_stale");
    assert_eq!(advice[0].params["project"], p.project_id);
    // 旧版退出活动邻域的时点是编辑事务提交，早于后续图谱维护。
    let historical = ok(&engine, "entity.show", json!({"id":old_service}));
    assert_eq!(historical["entity"]["retired"], true);
    assert_eq!(historical["entity"]["degree"], 0);
    assert_eq!(historical["evidence"][0]["unavailable"], true);
    assert_eq!(historical["projection"]["state"], "pending");

    let pending = crate::commands::with_test_read_budget(None, || {
        engine.run_command("graph.neighbors", json!({"entity":[old_service]}))
    })
    .unwrap();
    assert!(pending.error.is_none() && pending.data.is_null());
    assert_eq!(pending.projection.unwrap().state, ProjectionState::Pending);
    let advice = engine.take_advice();
    assert_eq!(advice.len(), 1);
    assert_eq!(advice[0].code, "graph.republish_stale");
    assert_eq!(advice[0].params["project"], p.project_id);

    let active_detail = ok(&engine, "entity.show", json!({"id":active_service}));
    assert_eq!(active_detail["projection"]["state"], "pending");
    assert_eq!(active_detail["entity"]["degree"], 0);
    let active_neighbors = ok(
        &engine,
        "graph.neighbors",
        json!({"entity":[active_service]}),
    );
    assert_eq!(active_neighbors["projection"]["state"], "pending");
    assert_eq!(active_neighbors["nodes"][0]["id"], *active_service);
    assert_eq!(active_neighbors["nodes"][0]["degree"], 0);
    assert_eq!(active_neighbors["edges"], json!([]));
    let summary = ok(&engine, "graph.summary", json!({}));
    assert_eq!(summary["projection"]["state"], "pending");

    ok(&engine, "extract.run", json!({}));
    assert_active_counts(2, 1);
    let neighbors = ok(&engine, "graph.neighbors", json!({"entity":[root]}));
    assert_eq!(neighbors["edges"].as_array().unwrap().len(), 1);
    assert_eq!(neighbors["nodes"][0]["degree"], 1);
    assert_eq!(neighbors["nodes"][0]["remaining_neighbors"], 0);
    assert_eq!(neighbors["nodes"][1]["id"], *active_service);
    let list = ok(&engine, "entity.list", json!({"type":"ip"}));
    assert_eq!(list["items"][0]["degree"], 1);
    assert_eq!(
        ok(&engine, "entity.show", json!({"id":root}))["entity"]["degree"],
        1
    );

    ok(&engine, "note.delete", json!({"note":note,"yes":true}));
    for (command, params) in [
        ("entity.show", json!({"id":old_service})),
        ("relation.show", json!({"id":old_edge})),
        ("graph.neighbors", json!({"entity":[old_service]})),
    ] {
        let result =
            crate::commands::with_test_read_budget(None, || engine.run_command(command, params));
        assert!(
            result.is_err_and(|e| e.code == ErrorCode::NotFound),
            "{command}"
        );
    }
    assert_active_counts(2, 1);
    let after = ok(&engine, "graph.neighbors", json!({"entity":[root]}));
    assert_eq!(after, neighbors);
}

#[test]
fn grf_005_neighbors_and_summary_use_injected_work_budget() {
    let f = fixture();
    let engine = f.p.env.engine();
    let no_work = crate::commands::with_test_read_budget(Some(0), || {
        engine.run_command("graph.neighbors", json!({"entity":[f.ip]}))
    });
    assert!(no_work.is_err_and(|error| error.code == ErrorCode::Conflict));
    let partial = crate::commands::with_test_read_budget(Some(1), || {
        command_ok(&engine, "graph.summary", json!({}))
    });
    assert_eq!(partial["projection"]["reason"], "budget_exceeded");
    assert_eq!(partial["by_type"][0]["count"], 1);
    let rest = ok(
        &engine,
        "graph.summary",
        json!({"cursor":partial["next_cursor"]}),
    );
    assert_eq!(rest["by_type"][0]["count"], 1);
    assert_eq!(rest["projection"]["state"], "current");

    let mcp = engine.with_via(Via::Mcp);
    assert!(
        mcp.run_command("graph.summary", json!({}))
            .is_err_and(|e| e.code == ErrorCode::Denied)
    );
    assert!(
        mcp.run_command("graph.neighbors", json!({"entity":[f.ip]}))
            .is_err_and(|e| e.code == ErrorCode::Denied)
    );
}

#[test]
fn slow_ci_grf_005_neighbor_cap_reports_exact_degree_on_thousands_of_nodes() {
    let f = fixture();
    let engine = f.p.env.engine();
    const EXTRA: usize = 2049;
    write_tx(&f.p.session, |tx| {
        for ordinal in 1..=EXTRA {
            let id = format!("ent_{ordinal:032x}");
            let edge = format!("rel_{ordinal:032x}");
            resolve::seed_read_peer(tx, &f.service, &id)?;
            clone_relation(tx, &edge, EDGE, "has_service", &f.ip, &id)?;
        }
        Ok::<_, SqlError>(())
    });
    let args = json!({"entity":[f.ip],"max_nodes":2000});
    let graph = ok(&engine, "graph.neighbors", args);
    assert_eq!(graph["nodes"].as_array().unwrap().len(), 2000);
    assert_eq!(graph["edges"].as_array().unwrap().len(), 1999);
    assert_eq!(graph["truncated"], true);
    assert_eq!(graph["nodes"][0]["degree"], EXTRA + 1);
    assert_eq!(graph["nodes"][0]["remaining_neighbors"], EXTRA + 1 - 1999);
}

#[test]
fn grf_005_summary_first_page_counts_visible_aggregated_edges() {
    let f = fixture();
    let engine = f.p.env.engine();
    let start = ok(&engine, "graph.summary", json!({"limit":1}));
    assert_eq!(start["by_relation"][0]["count"], 1);
    assert_eq!(start["by_type"][0]["count"], 1);
    let resumed = ok(
        &engine,
        "graph.summary",
        json!({"limit":1,"cursor":start["next_cursor"]}),
    );
    assert_eq!(resumed["by_type"][0]["count"], 1);
    assert_eq!(resumed["by_relation"], json!([]));
}

#[test]
fn grf_005_pipeline_backfills_exact_overview_totals_and_preserves_read_cursors() {
    let f = fixture();
    let engine = f.p.env.engine();
    write_tx(&f.p.session, |tx| {
        // 夹具直接发布了第 1 代，结束从未被 worker 消费的第 0 代任务。
        let initial =
            jobs::claim_next(tx, "fixture-old-parse", &std::collections::BTreeSet::new())?
                .expect("待办的初始代");
        assert_eq!(initial.generation, 0);
        jobs::finish(
            tx,
            &initial,
            &AttemptOutcome::bare(AttemptResult::Unsupported, None),
        )?;
        clone_relation(
            tx,
            "rel_ffffffffffffffffffffffffffffffff",
            EDGE,
            "has_service",
            &f.ip,
            &f.service,
        )
    });
    let first = ok(&engine, "graph.summary", json!({"limit":1}));
    assert!(first["total_entities"].is_null());
    assert_eq!(first["totals_missing"], "counting");
    let status = ok(&engine, "pipeline.status", json!({}));
    let graph = status["segments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["segment"] == "graph")
        .unwrap();
    assert_eq!(graph["summary_pending"], true, "图谱段 {graph}");
    assert_eq!(graph["pending"], 0);
    ok(&engine, "pipeline.run", json!({"segment":["graph"]}));
    let summary = ok(&engine, "graph.summary", json!({"limit":1}));
    let relations = ok(&engine, "relation.list", json!({}));
    assert_eq!(summary["total_entities"], 2);
    assert!(summary["totals_missing"].is_null());
    assert_eq!(relations["items"][0]["base_edge_count"], 2);
    assert_eq!(
        summary["total_relations"],
        relations["items"].as_array().unwrap().len()
    );
    let resumed = ok(
        &engine,
        "graph.summary",
        json!({"limit":1,"cursor":first["next_cursor"]}),
    );
    assert!(resumed["total_entities"].is_null());
    assert!(ok(&engine, "graph.summary", json!({"doc":f.doc}))["total_relations"].is_null());

    let text = "另一节点 198.51.100.77 端口 443/tcp";
    let note = ok(&engine, "note.add", json!({"text":text,"no_parse":true}));
    let next_doc = note["document_id"].as_str().unwrap();
    stage_body(&f.p, next_doc, 0, false, text);
    ok(&engine, "extract.run", json!({"doc":next_doc}));
    // 图谱变了而总数没重算：写明还在算，不给旧数。
    let behind = ok(&engine, "graph.summary", json!({}));
    assert!(behind["total_relations"].is_null());
    assert_eq!(behind["totals_missing"], "counting");
    ok(&engine, "pipeline.run", json!({"segment":["graph"]}));
    let refreshed = ok(&engine, "graph.summary", json!({}));
    assert_eq!(refreshed["total_entities"], 4);
    assert_eq!(refreshed["total_relations"], 2);

    // 有资料没能进图谱：跑多少次流水线都不会算，原因要分开写。
    write_tx(&f.p.session, |tx| {
        tx.execute(
            "UPDATE grf_doc_projection SET state='pending', reason='failed',
               pending_input=published_input WHERE document_id=?1",
            &[next_doc.into()],
        )?;
        tx.execute(
            "UPDATE grf_projection_state SET phase='pending', reason='failed',
               published_documents=published_documents-1, pending_documents=1 WHERE key='project'",
            &[],
        )
    });
    let failed = ok(&engine, "graph.summary", json!({}));
    assert!(failed["total_entities"].is_null());
    assert_eq!(failed["totals_missing"], "graph_failed");
}

/// 总数分很多片算、热门端点沿用前面各片核过的结果时，与一次算完、与逐页列出来的数一样。
#[test]
fn grf_005_totals_in_many_slices_reuse_checked_hot_endpoints() {
    use std::cell::Cell;
    use std::time::{Duration, Instant};

    let p = TestProject::new();
    let engine = p.env.engine();
    let lines: Vec<_> = (0..300)
        .map(|n| format!("username=slice-{n:03} password=SyntheticOnly-Lane9c-Example"))
        .collect();
    let lines: Vec<_> = lines.iter().map(String::as_str).collect();
    let note = ok(
        &engine,
        "note.add",
        json!({"text":"很多账号同一个虚构口令","no_parse":true}),
    );
    let doc = note["document_id"].as_str().unwrap();
    stage_paragraphs(&p.session, doc, 1, false, &lines);
    crate::modules::graph::with_test_run_budget(Duration::from_secs(600), || {
        ok(&engine, "extract.run", json!({}))
    });
    const KEY: &str = "grf_overview_totals_v1";
    let slice = |limit: u32| {
        let calls = Cell::new(0);
        let stop = || {
            calls.set(calls.get() + 1);
            calls.get() > limit
        };
        let deadline = Instant::now() + Duration::from_secs(600);
        crate::modules::graph::summarize_batch(&p.session, &p.runtime, deadline, &stop).unwrap();
        let text = p
            .session
            .db
            .read(|view| crate::infra::db::meta_get(view, KEY));
        serde_json::from_str::<serde_json::Value>(&text.unwrap().unwrap()).unwrap()
    };
    let (mut slices, mut reused) = (0, 0);
    let many = loop {
        let saved = slice(60);
        slices += 1;
        assert!(slices < 1_000, "每片都要有进展");
        if saved["nodes"].is_null() && saved["edges"].is_null() {
            break saved;
        }
        reused += usize::from(saved.get("heavy").is_some());
    };
    assert!(
        slices > 3 && reused > 1,
        "{slices} 片，{reused} 片带着核过的热门端点"
    );
    let mut fresh = many.clone();
    fresh["nodes"] = json!("");
    fresh["edges"] = json!("");
    fresh["entities"] = json!(0);
    fresh["relations"] = json!(0);
    write_tx(&p.session, |tx| {
        crate::infra::db::meta_set(tx, KEY, &fresh.to_string())
    });
    let once = slice(u32::MAX);
    for field in ["entities", "relations", "unavailable"] {
        assert_eq!(many[field], once[field], "{field}");
    }
    for (name, field) in [("entity.list", "entities"), ("relation.list", "relations")] {
        let (mut count, mut cursor) = (0, serde_json::Value::Null);
        loop {
            let page = ok(&engine, name, json!({"limit":1000,"cursor":cursor}));
            count += page["items"].as_array().unwrap().len();
            cursor = page["next_cursor"].clone();
            if cursor.is_null() {
                break;
            }
        }
        assert_eq!(once[field], count, "{name}");
    }
}

/// 一个值出处极多、核对证据又把时间用完时，凡是会碰到它的命令都照常给出内容，并标明没逐条核完。
#[test]
fn ers_002_grf_001_heavy_values_open_everywhere_when_checking_runs_out() {
    use std::time::Duration;

    let p = TestProject::new();
    let engine = p.env.engine();
    let secret = "username = shared-reader\npassword = SyntheticOnly-Lane9c-Example";
    let docs: Vec<_> = (0..4)
        .map(|n| {
            document(
                &p,
                &engine,
                &format!("节点 198.51.100.{n} 端口 8443/tcp\n{secret}"),
            )
        })
        .collect();
    ok(&engine, "extract.run", json!({}));
    let listed = ok(&engine, "entity.list", json!({"type":"credential"}));
    let hot = listed["items"][0].clone();
    assert_eq!(hot["evidence_count"], 4);
    let id = hot["id"].as_str().unwrap();
    // 超过两处就算极多，核对时间一开始就用完。
    let late = |name: &str, params: serde_json::Value| {
        resolve::with_test_check_time(Duration::ZERO, || {
            resolve::with_test_counting(2, 1_000, || ok(&engine, name, params))
        })
    };
    let marked = |item: &serde_json::Value| {
        assert_eq!(item["evidence_count"], 4);
        assert_eq!(
            item["evidence_count_incomplete"], true,
            "出处数也要标没核完"
        );
        assert_eq!(item["label"], hot["label"]);
    };
    let find = |page: &serde_json::Value| {
        let items = page["items"].as_array().unwrap();
        items.iter().find(|item| item["id"] == id).cloned()
    };
    for params in [
        json!({}),
        json!({"sort":"evidence_desc","include_related":true}),
        json!({"doc":docs[2]}),
        json!({"doc":docs[2],"descendants":true,"sort":"evidence_desc"}),
    ] {
        let whole = ok(&engine, "entity.list", params.clone());
        let page = late("entity.list", params.clone());
        assert_eq!(
            page["items"].as_array().unwrap().len(),
            whole["items"].as_array().unwrap().len(),
            "{params}"
        );
        let row = find(&page).unwrap();
        marked(&row);
        assert_eq!(row["in_document"], find(&whole).unwrap()["in_document"]);
        for item in page["items"].as_array().unwrap() {
            assert!(item["id"] == id || item.get("evidence_count_incomplete").is_none());
        }
    }
    // 筛到的资料里没有它的证据时，没核完也不能把它放进来。
    let other = document(&p, &engine, "节点 198.51.100.77 端口 443/tcp");
    ok(&engine, "extract.run", json!({}));
    assert!(find(&late("entity.list", json!({"doc":other}))).is_none());

    let shown = late("entity.show", json!({"id":id}));
    marked(&shown["entity"]);
    let whole = ok(&engine, "entity.show", json!({"id":id}));
    assert!(whole["entity"].get("evidence_count_incomplete").is_none());
    for part in ["evidence", "aliases", "members"] {
        assert_eq!(shown[part], whole[part]);
    }
    // 关系与邻域的两端用了登记的数也标明，别的与核完时一样。
    let listed = late("relation.list", json!({"entity":id}));
    assert!(!listed["items"].as_array().unwrap().is_empty());
    for item in listed["items"].as_array().unwrap() {
        let ends = [&item["from"], &item["to"]];
        let end = ends.into_iter().find(|end| end["id"] == id).unwrap();
        assert_eq!(end["evidence_incomplete"], true);
    }
    let around = late("graph.neighbors", json!({"entity":[id]}));
    let nodes = around["nodes"].as_array().unwrap();
    let node = nodes.iter().find(|node| node["id"] == id).unwrap();
    assert_eq!(node["evidence_incomplete"], true);
    for (name, params) in [
        ("graph.neighbors", json!({"entity":[id]})),
        ("relation.list", json!({"entity":id})),
        ("relation.list", json!({})),
        ("search.filter", json!({"entity_type":["credential"]})),
        ("doc.locate", {
            let mention = whole["evidence"][0]["mention_id"].clone();
            json!({"document":whole["evidence"][0]["document_id"],"mention":mention})
        }),
    ] {
        assert_eq!(
            unmarked(late(name, params.clone())),
            ok(&engine, name, params),
            "{name}"
        );
    }
    assert_eq!(
        late("search.filter", json!({"entity_type":["credential"]}))["documents"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    // 关系清单第一行就连着它，也能一页一页翻完。
    let mut seen = Vec::new();
    let mut cursor = serde_json::Value::Null;
    loop {
        let page = late("relation.list", json!({"limit":1,"cursor":cursor}));
        seen.extend(page["items"].as_array().unwrap().clone());
        cursor = page["next_cursor"].clone();
        if cursor.is_null() {
            break;
        }
    }
    assert_eq!(
        unmarked(json!(seen)),
        ok(&engine, "relation.list", json!({}))["items"]
    );

    let mut found = Vec::new();
    let mut cursor = serde_json::Value::Null;
    loop {
        let page = late("search.query", json!({"limit":1,"cursor":cursor}));
        found.extend(page["items"].as_array().unwrap().clone());
        cursor = page["next_cursor"].clone();
        if cursor.is_null() {
            break;
        }
    }
    let whole = ok(&engine, "search.query", json!({}));
    assert_eq!(found.len(), whole["items"].as_array().unwrap().len());
    marked(found.iter().find(|item| item["id"] == id).unwrap());
}

/// 去掉“没逐条核完”的标记，其余要与逐条核完时一样。
fn unmarked(mut value: serde_json::Value) -> serde_json::Value {
    match &mut value {
        serde_json::Value::Object(map) => {
            map.remove("evidence_incomplete");
            map.remove("evidence_count_incomplete");
            map.values_mut()
                .for_each(|item| *item = unmarked(item.take()));
        }
        serde_json::Value::Array(items) => {
            items
                .iter_mut()
                .for_each(|item| *item = unmarked(item.take()));
        }
        _ => {}
    }
    value
}

struct SharedSecret {
    p: TestProject,
    docs: Vec<String>,
    notes: Vec<String>,
    /// 口令实体的编号。
    id: String,
}

/// 四份资料共用一个口令、各连一个账号的项目。
fn shared_secret() -> SharedSecret {
    let p = TestProject::new();
    let engine = p.env.engine();
    let mut notes = Vec::new();
    let docs: Vec<_> = (0..4)
        .map(|n| {
            let body = format!(
                "节点 198.51.100.{n} 端口 8443/tcp\nusername=reader-{n} password=SyntheticOnly-Lane9c-Example"
            );
            let added = ok(&engine, "note.add", json!({"text":body,"no_parse":true}));
            notes.push(added["note_id"].as_str().unwrap().to_owned());
            let doc = added["document_id"].as_str().unwrap().to_owned();
            stage_body(&p, &doc, 1, false, &body);
            doc
        })
        .collect();
    ok(&engine, "extract.run", json!({}));
    let listed = ok(&engine, "entity.list", json!({"type":"credential"}));
    let id = listed["items"][0]["id"].as_str().unwrap().to_owned();
    assert_eq!(listed["items"][0]["evidence_count"], 4);
    let related = ok(&engine, "relation.list", json!({"entity":id}));
    assert_eq!(related["items"].as_array().unwrap().len(), 4);
    SharedSecret { p, docs, notes, id }
}

/// 会给出实体名字、别名、原值的各个出口。
fn outlets(id: &str, evidence: &serde_json::Value) -> Vec<(&'static str, serde_json::Value)> {
    vec![
        ("entity.list", json!({})),
        ("entity.list", json!({"include_related":true})),
        (
            "entity.list",
            json!({"sort":"evidence_desc","query":"lane9c"}),
        ),
        ("entity.list", json!({"doc":evidence["document_id"]})),
        ("entity.show", json!({"id":id})),
        ("search.query", json!({})),
        ("search.query", json!({"entity_type":"credential"})),
        ("search.filter", json!({"entity_type":["credential"]})),
        ("relation.list", json!({})),
        ("relation.list", json!({"entity":id})),
        ("graph.neighbors", json!({"entity":[id]})),
        ("graph.summary", json!({"limit":1000})),
        (
            "doc.locate",
            json!({"document":evidence["document_id"],"mention":evidence["mention_id"]}),
        ),
    ]
}

fn run_outlet(
    engine: &Engine,
    name: &str,
    params: serde_json::Value,
) -> Result<serde_json::Value, ErrorCode> {
    crate::commands::with_test_read_budget(None, || engine.run_command(name, params))
        .map(|reply| reply.data)
        .map_err(|error| error.code)
}

/// 核对时间一开始就用完，超过两处就算极多。
fn hurried<T>(run: impl FnOnce() -> T) -> T {
    resolve::with_test_check_time(std::time::Duration::ZERO, || {
        resolve::with_test_counting(2, 1_000, run)
    })
}

/// 资料注销、重新解析、重抽以后，图谱还没跟上或更新失败：到时限走近路时，给与不给都和逐条核一样。
#[test]
fn slow_ci_ers_002_grf_001_registered_counts_never_show_removed_or_replaced_documents() {
    let secret = "SyntheticOnly-Lane9c-Example";
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Change {
        Nothing,
        Deleted,
        AllDeleted,
        Reparsed,
        Failed,
        DeletedThenFailed,
        ReparsedAndExtracted,
    }
    use Change::*;
    for change in [
        Nothing,
        Deleted,
        AllDeleted,
        Reparsed,
        Failed,
        DeletedThenFailed,
        ReparsedAndExtracted,
    ] {
        let SharedSecret { p, docs, notes, id } = shared_secret();
        let engine = p.env.engine();
        let shown = ok(&engine, "entity.show", json!({"id":id}));
        let evidence = shown["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["document_id"] == docs[3])
            .unwrap()
            .clone();
        let fail = || {
            write_tx(&p.session, |tx| {
                tx.execute(
                    "UPDATE grf_doc_projection SET state='pending', reason='failed',
                       pending_input=published_input WHERE document_id=?1",
                    &[docs[0].as_str().into()],
                )?;
                tx.execute(
                    "UPDATE grf_projection_state SET phase='pending', reason='failed',
                       published_documents=published_documents-1, pending_documents=1 WHERE key='project'",
                    &[],
                )
            });
        };
        // 只做命令本身，图谱停在变动之前。
        let paused = |name: &str, params: serde_json::Value| {
            crate::modules::graph::with_test_run_budget(std::time::Duration::ZERO, || {
                crate::commands::with_test_read_budget(None, || command_ok(&engine, name, params))
            })
        };
        match change {
            Nothing => {}
            Deleted | DeletedThenFailed => {
                paused("note.delete", json!({"note":notes[1],"yes":true}));
                if change == DeletedThenFailed {
                    fail();
                }
            }
            AllDeleted => {
                for note in &notes {
                    paused("note.delete", json!({"note":note,"yes":true}));
                }
            }
            Failed => fail(),
            Reparsed | ReparsedAndExtracted => {
                stage_body(&p, &docs[1], 2, false, "改版后的正文，不再写口令");
                if change == ReparsedAndExtracted {
                    paused("extract.run", json!({}));
                }
            }
        }
        let state = ok(&engine, "entity.list", json!({}))["projection"]["state"].clone();
        assert_eq!(state == "current", change == Nothing, "{change:?}");
        for (name, params) in outlets(&id, &evidence) {
            let whole = run_outlet(&engine, name, params.clone());
            let quick = hurried(|| run_outlet(&engine, name, params.clone()));
            let text = format!("{change:?} {name} {params}");
            // 相连关系数另有自己的时限，没数完时如实标着，这里不比。
            let comparable = |mut data: serde_json::Value| {
                for item in data["items"].as_array_mut().into_iter().flatten() {
                    for field in ["degree", "degree_incomplete", "related"] {
                        item.as_object_mut().unwrap().remove(field);
                    }
                }
                unmarked(data)
            };
            let same = quick.clone().map(comparable) == whole.clone().map(comparable);
            assert!(same, "{text}\n{quick:?}\n{whole:?}");
            if name == "entity.list" && params == json!({}) {
                assert!(whole.is_ok(), "{text}");
            }
            // 原文窗口本来就给资料自己的正文；其余出口在图谱更新完之前一处也不给。
            if change != Nothing && name != "doc.locate" && name != "entity.show" {
                let shown = quick.as_ref().map(ToString::to_string).unwrap_or_default();
                assert!(!shown.contains(secret), "{text}");
            }
            if change == Nothing && matches!(name, "entity.list" | "search.query") {
                assert!(quick.unwrap().to_string().contains(secret), "{text}");
            }
        }
    }
}

/// 按资料查登记的数也没查完时先不给，写明是哪个；不许反过来给出去，也不拖累别的实体。
#[test]
fn ers_002_grf_001_registered_counts_not_proven_in_time_are_left_out_and_named() {
    let SharedSecret { p, id, .. } = shared_secret();
    let engine = p.env.engine();
    let shown = ok(&engine, "entity.show", json!({"id":id}));
    for (name, params) in outlets(&id, &shown["evidence"][0]) {
        let whole = run_outlet(&engine, name, params.clone()).unwrap();
        let quick = resolve::with_test_proof_time(std::time::Duration::ZERO, || {
            hurried(|| run_outlet(&engine, name, params.clone()))
        });
        let text = format!("{name} {params}");
        match name {
            "entity.show" => assert_eq!(quick, Err(ErrorCode::Conflict)),
            "graph.neighbors" => assert_eq!(quick, Err(ErrorCode::Conflict)),
            // 一份也认不出：明说没核完，不当成没有。
            "search.filter" => {
                let quick = quick.unwrap();
                assert_eq!(quick["truncated"], true, "{text}");
                assert!(quick["documents"].as_array().unwrap().is_empty());
            }
            "search.query" => {
                let mut items = Vec::new();
                let mut skipped = Vec::new();
                let mut page = quick.unwrap();
                loop {
                    items.extend(page["items"].as_array().unwrap().clone());
                    skipped.extend(
                        page["skipped_entity_ids"]
                            .as_array()
                            .cloned()
                            .unwrap_or_default(),
                    );
                    let cursor = page["next_cursor"].clone();
                    if cursor.is_null() {
                        break;
                    }
                    let mut params = params.clone();
                    params["cursor"] = cursor;
                    page = resolve::with_test_proof_time(std::time::Duration::ZERO, || {
                        hurried(|| run_outlet(&engine, name, params))
                    })
                    .unwrap();
                }
                assert_eq!(skipped, [json!(id)], "{text}");
                assert_eq!(items.len() + 1, whole["items"].as_array().unwrap().len());
            }
            _ => {
                let quick = quick.unwrap();
                assert_eq!(quick["skipped_entity_ids"], json!([id]), "{text}");
                for field in ["items", "entities", "relations"] {
                    assert!(!quick[field].to_string().contains(&id), "{text}");
                }
            }
        }
        assert!(whole.get("skipped_entity_ids").is_none());
    }
}

/// 筛资料的续页一份也核不完时报出来，不给原地不动的游标。
#[test]
fn sch_002_filter_pages_never_return_the_same_cursor() {
    let SharedSecret { p, .. } = shared_secret();
    let engine = p.env.engine();
    let params = json!({"entity_type":["credential"],"limit":1});
    let first = ok(&engine, "search.filter", params.clone());
    let mut next = params;
    next["cursor"] = first["next_cursor"].clone();
    assert!(next["cursor"].is_string());
    let stuck = resolve::with_test_proof_time(std::time::Duration::ZERO, || {
        hurried(|| run_outlet(&engine, "search.filter", next.clone()))
    });
    assert_eq!(stuck, Err(ErrorCode::Conflict));
    assert!(run_outlet(&engine, "search.filter", next).is_ok());
}

/// 首页按实数排、续页来不及数：请从首页重来，不换一种次序往下接。
#[test]
fn ers_002_degree_order_restarts_when_a_later_page_cannot_be_counted() {
    let SharedSecret { p, .. } = shared_secret();
    let engine = p.env.engine();
    let params = json!({"sort":"degree_desc","limit":2});
    let first = ok(&engine, "entity.list", params.clone());
    assert!(first.get("order_estimated").is_none());
    let mut next = params;
    next["cursor"] = first["next_cursor"].clone();
    let late = resolve::with_test_check_time(std::time::Duration::ZERO, || {
        run_outlet(&engine, "entity.list", next.clone())
    });
    assert_eq!(late, Err(ErrorCode::Conflict));
    assert!(run_outlet(&engine, "entity.list", next).is_ok());
}

/// 按关系数排序来不及逐个数时改按估数排：写明，翻页不重不漏，每行的数仍是真的。
#[test]
fn ers_002_degree_order_falls_back_to_estimates_and_keeps_paging() {
    use std::time::Duration;

    let p = TestProject::new();
    let engine = p.env.engine();
    for n in 0..3 {
        let body = format!("节点 198.51.100.{n} 端口 8443/tcp\n节点 198.51.100.{n} 端口 443/tcp");
        document(&p, &engine, &body);
    }
    ok(&engine, "extract.run", json!({}));
    let whole = ok(&engine, "entity.list", json!({"sort":"degree_desc"}));
    assert!(whole.get("order_estimated").is_none());
    let mut rows = Vec::new();
    let mut cursor = serde_json::Value::Null;
    for page in 0.. {
        let params = json!({"sort":"degree_desc","limit":2,"cursor":cursor});
        // 只有第一页来不及；后面时间够了也照第一页的排法接着翻。
        let reply = if page == 0 {
            resolve::with_test_check_time(Duration::ZERO, || ok(&engine, "entity.list", params))
        } else {
            ok(&engine, "entity.list", params)
        };
        assert_eq!(reply["order_estimated"], true);
        rows.extend(reply["items"].as_array().unwrap().clone());
        cursor = reply["next_cursor"].clone();
        if cursor.is_null() {
            break;
        }
    }
    let sorted = |rows: &[serde_json::Value]| {
        let mut rows = rows.to_vec();
        rows.sort_by_key(|row| row["id"].as_str().unwrap().to_owned());
        rows
    };
    assert_eq!(sorted(&rows), sorted(whole["items"].as_array().unwrap()));
}

#[test]
fn grf_005_neighbors_batches_roots_with_shared_neighbors_and_parallel_evidence() {
    let f = fixture();
    let engine = f.p.env.engine();
    let other = "ent_ffffffffffffffffffffffffffffffff";
    write_tx(&f.p.session, |tx| {
        resolve::seed_read_peer(tx, &f.service, other)?;
        clone_relation(
            tx,
            "rel_ffffffffffffffffffffffffffffffff",
            EDGE,
            "has_service",
            &f.ip,
            &f.service,
        )?;
        clone_relation(
            tx,
            "rel_eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee",
            EDGE,
            "has_service",
            &f.ip,
            other,
        )
    });
    let roots = json!([other, f.service]);
    let result = ok(
        &engine,
        "graph.neighbors",
        json!({"entity":roots,"max_nodes":3}),
    );
    assert_eq!(result["nodes"].as_array().unwrap().len(), 3);
    assert_eq!(result["nodes"][2]["id"], f.ip);
    assert_eq!(result["nodes"][2]["degree"], 2);
    let relation = result["edges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["to"]["id"] == f.service)
        .unwrap();
    assert_eq!(relation["base_edge_count"], 2);
    let limited = ok(
        &engine,
        "graph.neighbors",
        json!({"entity":roots,"max_nodes":2}),
    );
    assert_eq!(limited["truncated"], true);
    assert_eq!(limited["nodes"][0]["remaining_neighbors"], 1);
    assert_eq!(limited["nodes"][1]["remaining_neighbors"], 1);
    assert_eq!(limited["edges"], json!([]));
}

#[test]
fn grf_005_summary_bounds_initial_verification_and_counts_the_rest_on_resume() {
    let f = fixture();
    let engine = f.p.env.engine();
    write_tx(&f.p.session, |tx| {
        for ordinal in 1..=64 {
            let id = format!("ent_{ordinal:032x}");
            let edge = format!("rel_{ordinal:032x}");
            resolve::seed_read_peer(tx, &f.service, &id)?;
            clone_relation(tx, &edge, EDGE, "has_service", &f.ip, &id)?;
        }
        Ok::<_, SqlError>(())
    });
    let count = |page: &Value, field| {
        page[field]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["count"].as_u64().unwrap())
            .sum::<u64>()
    };

    let first = ok(&engine, "graph.summary", json!({"limit":1000}));
    assert_eq!(count(&first, "by_type"), 50);
    assert_eq!(count(&first, "by_relation"), 50);
    assert_eq!(first["projection"]["state"], "current");
    assert!(first["next_cursor"].is_string());
    let rest = ok(
        &engine,
        "graph.summary",
        json!({"limit":1000,"cursor":first["next_cursor"]}),
    );
    assert_eq!(count(&rest, "by_type"), 16);
    assert_eq!(count(&rest, "by_relation"), 15);
    assert!(rest["next_cursor"].is_null());
}

#[test]
fn grf_005_graph_paging_works_while_index_and_qa_hold_locks() {
    let f = fixture();
    let engine = f.p.env.engine();
    let doc = document(&f.p, &engine, "另一节点 198.51.100.77 端口 443/tcp");
    ok(&engine, "extract.run", json!({"doc":doc}));
    for name in ["entity.list", "relation.list", "graph.summary"] {
        let first = ok(&engine, name, json!({"limit":1}));
        let cursor = first["next_cursor"].as_str().unwrap();
        for action in [AuditAction::SearchIndex, AuditAction::QaTurn] {
            let op =
                f.p.session
                    .db
                    .begin_op(
                        OpSpec::new(action, Via::Cli)
                            .target(&f.p.session.id)
                            .exclusive(),
                    )
                    .unwrap();
            assert_eq!(ok(&engine, name, json!({"limit":1})), first);
            let next = ok(&engine, name, json!({"limit":1,"cursor":cursor}));
            assert_ne!(next, first);
            op.finish(crate::infra::db::AuditDetail::new()).unwrap();
        }
    }
}
