//! 图谱可视化查询的快照、统计、筛选与显示回归。

use clairmap_contracts::cli::ErrorCode;
use clairmap_contracts::password_cmd::MASKED_VALUE;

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
fn grf_005_grf_001_neighbors_are_bounded_stable_and_mask_sensitive_labels() {
    let p = TestProject::new();
    let engine = p.env.engine();
    let doc = document(&p, &engine, "节点 198.51.100.42 端口 8443/tcp");
    const SECRET: &str = "SyntheticOnly-Lane9c-Example";
    document(&p, &engine, &format!("password = {SECRET}"));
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
    let secret = &credential["items"][0];
    let credential = secret["id"].as_str().unwrap();
    assert!(
        secret["label"]
            .as_str()
            .is_some_and(|label| label.contains(SECRET))
    );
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
    assert!(two.to_string().contains(SECRET));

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

    ok(
        &engine,
        "project.config-set",
        json!({"key":"display.mask_secrets","value":"true"}),
    );
    let masked = ok(
        &engine,
        "graph.neighbors",
        json!({"entity":[root],"depth":2}),
    );
    assert_eq!(masked["nodes"][2]["label"], MASKED_VALUE);
    assert!(!masked.to_string().contains(SECRET));
    let displayed = ok(&engine, "relation.list", json!({"category":"credential"}));
    assert!(!displayed.to_string().contains(SECRET));
    assert!(displayed.to_string().contains(MASKED_VALUE));
    let display_list = ok(&engine, "entity.list", json!({"type":"credential"}));
    assert_eq!(display_list["items"][0]["label"], MASKED_VALUE);
    let mut cursor = Value::Null;
    loop {
        let displayed = ok(
            &engine,
            "entity.show",
            json!({"id":credential,"cursor":cursor}),
        );
        assert_eq!(displayed["entity"]["label"], MASKED_VALUE);
        assert!(!displayed.to_string().contains(SECRET));
        cursor = displayed["next_cursor"].clone();
        if cursor.is_null() {
            break;
        }
    }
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
