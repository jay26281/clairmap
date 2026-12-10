//! 命令注册表、可重复选项以及图谱结果的 CLI 接线。

use serde_json::json;

use super::*;

const ENTITY_A: &str = "ent_0123456789abcdef0123456789abcdef";
const ENTITY_B: &str = "ent_abcdef0123456789abcdef0123456789";

#[test]
fn grf_005_arc_007_graph_cli_options_and_empty_summary() {
    let temp = TempDir::new("graph-cli");
    let summary = plain(
        &temp,
        &[
            "clairmap",
            "graph",
            "summary",
            "--state",
            "confirmed",
            "--json",
        ],
    );
    assert_eq!(summary.code, 0);
    let data = data_of(&summary);
    assert_eq!(data["by_type"], json!([]));
    assert_eq!(data["by_category"], json!([]));
    assert_eq!(data["by_relation"], json!([]));
    assert_eq!(data["projection"]["state"], "current");
    assert!(data.get("next_cursor").is_none());
    let text = plain(&temp, &["clairmap", "graph", "summary"]);
    assert_eq!(text.code, 0);
    assert!(text.stdout.contains("本页核实 0 个节点、0 条聚合关系"));

    let neighbors = plain(
        &temp,
        &[
            "clairmap",
            "graph",
            "neighbors",
            ENTITY_A,
            ENTITY_B,
            "--depth",
            "2",
            "--type",
            "has_service",
            "--type",
            "co_occurs",
            "--state",
            "candidate",
            "--max-nodes",
            "2",
            "--json",
        ],
    );
    assert_eq!(json_of(&neighbors)["error"]["code"], "NOT_FOUND");
    for args in [
        &[
            "entity",
            "list",
            "--type",
            "ip",
            "--type",
            "service",
            "--category",
            "network",
        ][..],
        &[
            "relation",
            "list",
            "--type",
            "has_service",
            "--type",
            "co_occurs",
            "--category",
            "network",
        ],
    ] {
        let mut command = vec!["clairmap"];
        command.extend_from_slice(args);
        command.push("--json");
        assert_eq!(plain(&temp, &command).code, 0);
    }
}

#[test]
fn grf_005_graph_cli_validates_bounds_and_does_not_echo_bad_ids() {
    let temp = TempDir::new("graph-cli-usage");
    let synthetic = "synthetic-invalid-selector";
    for args in [
        &["neighbors"][..],
        &["neighbors", ENTITY_A, "--depth", "3"],
        &["neighbors", ENTITY_A, "--max-nodes", "5001"],
        &["neighbors", synthetic],
        &["summary", "--limit", "0"],
    ] {
        let mut command = vec!["clairmap", "graph"];
        command.extend_from_slice(args);
        command.push("--json");
        let reply = plain(&temp, &command);
        assert_eq!(json_of(&reply)["error"]["code"], "USAGE");
        assert!(!reply.stdout.contains(synthetic) && !reply.stderr.contains(synthetic));
    }
}
