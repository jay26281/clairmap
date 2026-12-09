//! `relation` 的 CLI 接线：结果契约、用法错误与投影尚未完成时的退出码。

use clairmap_contracts::entity::ProjectionState;
use clairmap_contracts::relation::RelationList;

use super::*;

const RELATION_ID: &str = "rel_0123456789abcdef0123456789abcdef";

#[test]
fn arc_006_arc_007_relation_reads_report_that_the_graph_requires_backfill() {
    let temp = TempDir::new("relation-cli");
    let project = create_project(&temp, "关系接口测试公司", "关系接口");
    let used = plain(&temp, &["clairmap", "project", "use", &project]);
    assert_eq!(used.code, 0, "{}", used.stderr);
    let listed = plain(
        &temp,
        &[
            "clairmap",
            "relation",
            "list",
            "--type",
            "has_service",
            "--json",
        ],
    );
    assert_eq!(listed.code, 0, "{}", listed.stderr);
    let data = data_of(&listed);
    assert!(data.get("masked").is_none());
    let page: RelationList = serde_json::from_value(data).expect("关系列表契约");
    assert!(page.items.is_empty() && page.next_cursor.is_none());
    assert_eq!(page.projection.state, ProjectionState::BackfillRequired);

    let text = plain(&temp, &["clairmap", "relation", "list"]);
    assert_eq!(text.code, 0, "{}", text.stderr);
    assert!(text.stdout.contains("图谱投影：待回填"));
    assert!(text.stdout.contains("本页列出 0 条关系"));

    let detail = plain(
        &temp,
        &["clairmap", "relation", "show", RELATION_ID, "--json"],
    );
    assert_eq!(detail.code, 4);
    assert_eq!(json_of(&detail)["error"]["code"], "CONFLICT");
}

#[test]
fn sec_012_log_004_relation_reads_reject_legacy_display_flags_and_invalid_inputs() {
    let temp = TempDir::new("relation-cli-usage");
    let project = create_project(&temp, "关系用法测试公司", "关系用法");
    let invalid = "synthetic-invalid-relation-id";
    for command in [
        &["list", "--mask"][..],
        &["list", "--reveal"],
        &["list", "--limit", "0"],
        &["list", "--entity", invalid],
        &["show", RELATION_ID, "--mask"],
        &["show", RELATION_ID, "--reveal"],
        &["show", RELATION_ID, "--limit", "0"],
        &["show", invalid],
    ] {
        let mut args = vec!["clairmap", "relation"];
        args.extend_from_slice(command);
        args.extend_from_slice(&["--project", &project, "--json"]);
        let output = plain(&temp, &args);
        assert_eq!(output.code, 2, "{command:?}");
        assert_eq!(json_of(&output)["error"]["code"], "USAGE");
        assert!(!output.stdout.contains(invalid) && !output.stderr.contains(invalid));
    }
}
