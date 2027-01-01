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
    let params = json!({"type":"credential","include_related":true,"sort":"degree_desc"});
    let reply = ok(&engine, "entity.list", params.clone());
    let reference = resolve::with_reference_entity_rank(|| ok(&engine, "entity.list", params));
    assert!(reply == reference, "已核对的凭据邻接字段和主线一致");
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
    assert!(ok(&engine, "graph.summary", json!({}))["total_relations"].is_null());
    ok(&engine, "pipeline.run", json!({"segment":["graph"]}));
    let refreshed = ok(&engine, "graph.summary", json!({}));
    assert_eq!(refreshed["total_entities"], 4);
    assert_eq!(refreshed["total_relations"], 2);
}

const TOTALS_KEY: &str = "grf_overview_totals_v1";

/// 一个口令连着 300 个账号的小项目，图谱已发布，总数还没算。
fn totals_project() -> TestProject {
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
    crate::modules::graph::with_test_run_budget(std::time::Duration::from_secs(600), || {
        ok(&engine, "extract.run", json!({}))
    });
    p
}

fn saved_totals(p: &TestProject) -> serde_json::Value {
    let text = p
        .session
        .db
        .read(|view| crate::infra::db::meta_get(view, TOTALS_KEY));
    serde_json::from_str(&text.unwrap().unwrap()).unwrap()
}

/// 算一片：问到第 `limit + 1` 次“停不停”时叫停；`at` 在第几次问时插一件别的事。
fn totals_slice(p: &TestProject, limit: u32, at: impl Fn(u32)) -> serde_json::Value {
    let calls = std::cell::Cell::new(0);
    let stop = || {
        calls.set(calls.get() + 1);
        at(calls.get());
        calls.get() > limit
    };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(600);
    crate::modules::graph::with_test_save_every_stop(|| {
        crate::modules::graph::summarize_batch(&p.session, &p.runtime, deadline, &stop).unwrap()
    });
    saved_totals(p)
}

fn totals_done(saved: &serde_json::Value) -> bool {
    saved["nodes"].is_null() && saved["edges"].is_null()
}

fn finish_totals(p: &TestProject) -> serde_json::Value {
    (0..1_000)
        .map(|_| totals_slice(p, 60, |_| ()))
        .find(totals_done)
        .expect("每片都要有进展")
}

/// 算出来的总数与逐页列出来的条数一样，`graph summary` 给的也是它。
fn totals_match_lists(p: &TestProject, saved: &serde_json::Value) {
    let engine = p.env.engine();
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
        assert_eq!(saved[field], count, "{name}");
        let shown = ok(&engine, "graph.summary", json!({}));
        assert_eq!(shown[format!("total_{field}")], count, "{name}");
    }
}

/// 只改总数的进度记录，不算图谱数据变动。
fn put_totals(p: &TestProject, saved: &serde_json::Value) {
    use crate::infra::db::{AuditDetail, OpSpec, meta_set};
    let spec = OpSpec::new(
        clairmap_contracts::audit::AuditAction::GraphProject,
        p.session.via,
    )
    .detail(AuditDetail::new().label("op", "overview_summary"));
    p.session
        .db
        .write(spec, |tx| meta_set(tx, TOTALS_KEY, &saved.to_string()))
        .unwrap();
}

fn forget_checked_documents(p: &TestProject) {
    crate::modules::graph::forget_counting(p.session.db.path());
}

/// 总数分很多片算、资料状态沿用前面各片核过的结果时，与一次算完、与逐页列出来的数一样。
#[test]
fn grf_005_totals_in_many_slices_match_a_single_pass() {
    let p = totals_project();
    let mut slices = 0;
    let many = loop {
        let saved = totals_slice(&p, 60, |_| ());
        slices += 1;
        assert!(slices < 1_000, "每片都要有进展");
        if totals_done(&saved) {
            break saved;
        }
    };
    assert!(slices > 3, "{slices} 片");
    totals_match_lists(&p, &many);
    let mut fresh = many.clone();
    fresh["nodes"] = json!("");
    fresh["edges"] = json!("");
    fresh["entities"] = json!(0);
    fresh["relations"] = json!(0);
    put_totals(&p, &fresh);
    assert_eq!(totals_slice(&p, u32::MAX, |_| ()), many);
}

/// 算到一半撤一份、导入一份、改一次合并：发布的都是新的数，不混旧的。
#[test]
fn grf_005_totals_changed_halfway_are_counted_again() {
    let p = totals_project();
    let engine = p.env.engine();
    let text = "节点 198.51.100.77 端口 443/tcp";
    let extra = ok(&engine, "note.add", json!({"text":text,"no_parse":true}));
    stage_paragraphs(
        &p.session,
        extra["document_id"].as_str().unwrap(),
        1,
        false,
        &[text],
    );
    ok(&engine, "extract.run", json!({}));
    let half = || {
        let saved = (0..1_000)
            .map(|_| totals_slice(&p, 60, |_| ()))
            .find(|saved| saved["nodes"].is_null())
            .unwrap();
        assert!(!totals_done(&saved));
        saved
    };
    half();
    ok(
        &engine,
        "note.delete",
        json!({"note":extra["note_id"],"yes":true}),
    );
    ok(&engine, "extract.run", json!({}));
    let removed = finish_totals(&p);
    totals_match_lists(&p, &removed);

    document(&p, &engine, "节点 198.51.100.78 端口 8443/tcp");
    ok(&engine, "extract.run", json!({}));
    half();
    document(&p, &engine, "节点 198.51.100.79 端口 9443/tcp");
    ok(&engine, "extract.run", json!({}));
    let added = finish_totals(&p);
    totals_match_lists(&p, &added);
    assert!(added["entities"].as_u64() > removed["entities"].as_u64());

    let ids = |ty: &str| {
        let list = ok(&engine, "entity.list", json!({"type":[ty],"limit":2}));
        let items = list["items"].as_array().unwrap().clone();
        items
            .iter()
            .map(|item| item["id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    ok(&engine, "entity.confirm", json!({"id":ids("ip")[0]}));
    half();
    let pair = ids("ip");
    ok(&engine, "entity.merge", json!({"a":pair[0],"b":pair[1]}));
    let merged = finish_totals(&p);
    totals_match_lists(&p, &merged);
    assert_eq!(
        merged["entities"].as_u64().unwrap() + 1,
        added["entities"].as_u64().unwrap()
    );
}

/// 换了进程：资料状态重核，对得上就接着算，对不上就从头算；核完到发布之间别人提交过就不发布。
#[test]
fn grf_005_totals_recheck_documents_before_publishing() {
    let p = totals_project();
    let engine = p.env.engine();
    let mut saved = totals_slice(&p, 60, |_| ());
    let mut slices = 0;
    while !totals_done(&saved) {
        forget_checked_documents(&p);
        let next = totals_slice(&p, 60, |_| ());
        assert!(next["entities"].as_u64() >= saved["entities"].as_u64());
        saved = next;
        slices += 1;
        assert!(slices < 1_000, "换了进程也要接着往前");
    }
    assert!(slices > 3);
    totals_match_lists(&p, &saved);
    let whole = saved.clone();

    // 进度里的资料状态对不上：旧的一半不算数。
    let mut stale = whole.clone();
    stale["documents"] = json!("00");
    stale["nodes"] = json!("");
    stale["entities"] = json!(7);
    put_totals(&p, &stale);
    forget_checked_documents(&p);
    assert_eq!(finish_totals(&p), whole);

    // 沿用的状态到最后重核时对不上，同样从头算。
    stale["documents"] = whole["documents"].clone();
    stale["entities"] = json!(0);
    stale["edges"] = json!("");
    stale["relations"] = json!(0);
    put_totals(&p, &stale);
    assert!(!totals_done(&totals_slice(&p, 60, |_| ())));
    crate::modules::graph::set_counting_digest(p.session.db.path(), "00");
    assert_eq!(totals_slice(&p, u32::MAX, |_| ()), whole);

    // 最后重核时又有人提交：即使与图谱无关，这一片也不发布，下一片再核。
    stale["nodes"] = json!("");
    put_totals(&p, &stale);
    forget_checked_documents(&p);
    let blocked = totals_slice(&p, u32::MAX, |call| {
        if call == 2 {
            ok(&engine, "search.index-run", json!({}));
        }
    });
    assert!(!totals_done(&blocked));
    assert_eq!(finish_totals(&p), whole);
}

/// 数了很多片也只在被叫停、隔够时间和发布时写库，不是每片记一条审计；没重核完不当成已发布。
#[test]
fn grf_005_totals_do_not_audit_every_slice() {
    let p = totals_project();
    let events = || {
        let page = ok(
            &p.env.engine(),
            "log.query",
            json!({"action":["graph_project"],"limit":1000}),
        );
        let events = page["events"].as_array().unwrap().clone();
        events
            .iter()
            .filter(|event| event["detail"]["op"] == "overview_summary")
            .count()
    };
    let published = || {
        let text = p
            .session
            .db
            .read(|view| crate::infra::db::meta_get(view, TOTALS_KEY));
        text.unwrap()
            .is_some_and(|text| totals_done(&serde_json::from_str(&text).unwrap()))
    };
    let before = events();
    let mut slices = 0_u32;
    while !published() {
        // 没有人叫停，只是时限短。从 1 毫秒起逐片翻倍：机器再快也分成好几片，再慢也数得完。
        let time = std::time::Duration::from_millis(1 << slices);
        let deadline = std::time::Instant::now() + time;
        crate::modules::graph::summarize_batch(&p.session, &p.runtime, deadline, &|| false)
            .unwrap();
        slices += 1;
        assert!(slices < 20);
    }
    assert!(slices > 1, "{slices} 片");
    assert_eq!(events(), before + 1, "{slices} 片只记发布那一条");
    totals_match_lists(&p, &saved_totals(&p));
}

/// 每次只跑一小会儿就退出的进程，不论停在核资料、数数还是最后重核，都一次比一次往前。
#[test]
fn grf_005_totals_advance_across_short_runs() {
    let p = totals_project();
    let engine = p.env.engine();
    // 测试里一批核两份，核一遍要好几批。
    for n in 0..7 {
        document(&p, &engine, &format!("节点 198.51.100.{n} 端口 443/tcp"));
    }
    ok(&engine, "extract.run", json!({}));
    // 问到第几次就停，停下进程就退出。核资料时一问就停，数数时给够走一格的时间。
    let run = |limit: u32| {
        let calls = std::cell::Cell::new(0);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(600);
        crate::modules::graph::summarize_batch(&p.session, &p.runtime, deadline, &|| {
            calls.set(calls.get() + 1);
            calls.get() > limit
        })
        .unwrap();
        forget_checked_documents(&p);
        let saved = saved_totals(&p);
        // 没重核完时，不认识新字段的旧版程序也看得出没完。
        assert_eq!(
            totals_done(&saved),
            saved["counted"].is_null() && saved["edges"].is_null()
        );
        saved
    };
    let mut saved = run(1);
    let mut checking = 1;
    while saved["documents"].is_null() {
        saved = run(1);
        checking += 1;
        assert!(checking < 100, "核资料也要核得完");
    }
    assert!(checking > 2, "{checking} 次");
    let mut counting = 0;
    while !totals_done(&saved) {
        saved = run(60);
        counting += 1;
        assert!(counting < 200, "数也要数得完：{saved}");
    }
    let whole = saved;
    totals_match_lists(&p, &whole);

    // 从数完、还没重核开始。
    let mut counted = whole.clone();
    counted["edges"] = json!("");
    counted["relations"] = json!(0);
    counted["counted"] = json!({
        "entities": whole["entities"], "relations": whole["relations"], "unavailable": false,
    });
    put_totals(&p, &counted);
    let mut rechecking = 0;
    while !totals_done(&counted) {
        counted = run(1);
        rechecking += 1;
        assert!(rechecking < 100, "重核也要核得完");
    }
    assert!(rechecking > 2, "{rechecking} 次");
    assert_eq!(counted, whole);
}

/// 存盘时库正忙：报忙，但内存里的进度留着，下一片接着数。
#[test]
fn grf_005_totals_keep_progress_when_the_database_is_busy() {
    let p = totals_project();
    let position = || crate::modules::graph::counting_position(p.session.db.path());
    totals_slice(&p, 60, |_| ());
    let before = position().expect("数到一半");
    let other =
        crate::modules::project::open_session_for_read(&p.runtime.project_env(), &p.session.id)
            .unwrap();
    let spec = crate::infra::db::OpSpec::new(
        clairmap_contracts::audit::AuditAction::EntityDecision,
        p.session.via,
    );
    let busy = other.db.write(spec, |_| {
        let calls = std::cell::Cell::new(0);
        let stop = || {
            calls.set(calls.get() + 1);
            calls.get() > 60
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(600);
        Ok::<_, SqlError>(crate::modules::graph::with_test_save_every_stop(|| {
            crate::modules::graph::summarize_batch(&p.session, &p.runtime, deadline, &stop).is_err()
        }))
    });
    assert!(busy.unwrap(), "别人占着写锁时存不进去");
    assert!(position().expect("进度还在") > before);
    totals_match_lists(&p, &finish_totals(&p));
}

/// 没数完时叫人跑流水线；这一版数不出来时不叫，免得跑了也没用。
#[test]
fn grf_005_totals_advice_tells_pending_from_unavailable() {
    let p = totals_project();
    let engine = p.env.engine();
    let advice = || {
        engine.take_advice();
        ok(&engine, "graph.summary", json!({}));
        let advice = engine.take_advice();
        advice
            .into_iter()
            .filter(|advice| advice.code.starts_with("graph.totals"))
            .map(|advice| {
                assert_eq!(advice.params["project"], p.session.id.as_str());
                advice.code
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(advice(), ["graph.totals_pending"]);
    let mut done = finish_totals(&p);
    assert!(advice().is_empty());
    done["unavailable"] = json!(true);
    put_totals(&p, &done);
    assert_eq!(advice(), ["graph.totals_unavailable"]);
}

/// 大项目刚有变动时先等一等再数；数过一部分的接着数；小项目随时数。等着的时候不算追平。
#[test]
fn grf_005_large_totals_wait_until_changes_settle() {
    use crate::modules::graph::{SummaryTiming, summary_timing};

    let p = totals_project();
    let engine = p.env.engine();
    let timing = || p.session.db.read(summary_timing).unwrap();
    assert!(matches!(timing(), SummaryTiming::Now));
    let whole = finish_totals(&p);
    let mut large = whole.clone();
    large["entities"] = json!(5_000);
    put_totals(&p, &large);
    document(&p, &engine, "节点 198.51.100.90 端口 443/tcp");
    ok(&engine, "extract.run", json!({}));
    assert!(matches!(timing(), SummaryTiming::Settling));
    let status = ok(&engine, "pipeline.status", json!({}));
    assert_eq!(status["caught_up"], false);
    let shown = ok(&engine, "graph.summary", json!({}));
    assert!(shown["total_entities"].is_null());

    // 等够了就开始，数到一半也不再等。
    let started = std::time::Instant::now();
    while matches!(timing(), SummaryTiming::Settling) {
        assert!(started.elapsed() < std::time::Duration::from_secs(30));
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(matches!(timing(), SummaryTiming::Long));
    totals_slice(&p, 60, |_| ());
    assert!(matches!(timing(), SummaryTiming::Long));
    let done = finish_totals(&p);
    totals_match_lists(&p, &done);
    assert_eq!(done["size"], 0);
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

#[test]
fn ers_002_sorted_rows_keep_adjacency_group_limits_during_pending() {
    let f = fixture();
    let engine = f.p.env.engine();
    let add = |start: u32, end: u32| {
        write_tx(&f.p.session, |tx| {
            for ordinal in start..end {
                clone_relation(
                    tx,
                    &format!("rel_bbbb{ordinal:028x}"),
                    EDGE,
                    "has_service",
                    &f.ip,
                    &f.service,
                )?;
            }
            Ok::<_, SqlError>(())
        });
    };
    add(0, 128);
    write_tx(&f.p.session, |tx| {
        tx.execute(
            "UPDATE grf_projection_state SET phase='pending',reason='queued' WHERE key='project'",
            &[],
        )?;
        // 无证边自成一组，不能算进显示数字。
        tx.execute(
            "UPDATE grf_relation SET relation_type='maps_to' WHERE id=?1",
            &[UNSUPPORTED.into()],
        )?;
        Ok::<_, SqlError>(())
    });
    let params = json!({"type":"ip","sort":"degree_desc"});
    let result = ok(&engine, "entity.list", params.clone());
    assert_eq!(result["items"][0]["degree"], 1);
    assert!(
        engine
            .take_advice()
            .iter()
            .any(|a| a.code == "graph.degree_order_pending")
    );
    add(128, 256);
    let err =
        crate::commands::with_test_read_budget(None, || engine.run_command("entity.list", params))
            .unwrap_err();
    assert_eq!(err.code, ErrorCode::Conflict);
    assert_eq!(err.message, "资料太多，这种排法算不完，先换一种排法");
}

#[test]
fn ers_002_rank_reports_damaged_relationship_attributes() {
    let f = fixture();
    let engine = f.p.env.engine();
    write_tx(&f.p.session, |tx| {
        tx.execute(
            "UPDATE grf_relation SET attributes_json='[' WHERE id=?1",
            &[EDGE.into()],
        )?;
        Ok::<_, SqlError>(())
    });
    for sort in ["degree_desc", "evidence_desc"] {
        let read = || {
            crate::commands::with_test_read_budget(None, || {
                engine.run_command("entity.list", json!({"type":"ip","sort":sort}))
            })
        };
        let checked = read().unwrap_err();
        let reference = resolve::with_reference_entity_rank(read).unwrap_err();
        assert_eq!(checked.code, reference.code);
        assert_eq!(checked.message, reference.message);
    }
}
