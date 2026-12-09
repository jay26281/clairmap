//! `entity` 的 CLI 接线：项目选择、结果契约、用法错误与投影尚未完成时的退出码。

use clairmap_contracts::entity::{EntityList, ProjectionState};

use super::*;

const ENTITY_ID: &str = "ent_0123456789abcdef0123456789abcdef";

#[test]
fn arc_006_arc_007_entity_reads_report_that_the_graph_requires_backfill() {
    let temp = TempDir::new("entity-cli");
    let project = create_project(&temp, "实体接口测试公司", "实体接口");
    let listed = plain(
        &temp,
        &[
            "clairmap",
            "entity",
            "list",
            "--project",
            &project,
            "--type",
            "service",
            "--json",
        ],
    );
    assert_eq!(listed.code, 0, "{}", listed.stderr);
    let data = data_of(&listed);
    assert!(data.get("masked").is_none());
    let page: EntityList = serde_json::from_value(data).expect("实体列表契约");
    assert!(page.items.is_empty() && page.next_cursor.is_none());
    assert_eq!(page.projection.state, ProjectionState::BackfillRequired);

    let text = plain(
        &temp,
        &["clairmap", "entity", "list", "--project", &project],
    );
    assert_eq!(text.code, 0, "{}", text.stderr);
    assert!(text.stdout.contains("图谱投影：待回填"));
    assert!(text.stdout.contains("本页列出 0 个实体"));

    let detail = plain(
        &temp,
        &[
            "clairmap",
            "entity",
            "show",
            ENTITY_ID,
            "--project",
            &project,
            "--json",
        ],
    );
    assert_eq!(detail.code, 4);
    assert_eq!(json_of(&detail)["error"]["code"], "CONFLICT");
}

#[test]
fn sec_012_log_004_entity_reads_reject_legacy_display_flags_and_invalid_inputs() {
    let temp = TempDir::new("entity-cli-usage");
    let project = create_project(&temp, "实体用法测试公司", "实体用法");
    let invalid = "synthetic-invalid-entity-id";
    for command in [
        &["list", "--mask"][..],
        &["list", "--reveal"],
        &["list", "--limit", "0"],
        &["show", ENTITY_ID, "--mask"],
        &["show", ENTITY_ID, "--reveal"],
        &["show", ENTITY_ID, "--limit", "0"],
        &["show", invalid],
    ] {
        let mut args = vec!["clairmap", "entity"];
        args.extend_from_slice(command);
        args.extend_from_slice(&["--project", &project, "--json"]);
        let output = plain(&temp, &args);
        assert_eq!(output.code, 2, "{command:?}");
        assert_eq!(json_of(&output)["error"]["code"], "USAGE");
        assert!(!output.stdout.contains(invalid) && !output.stderr.contains(invalid));
    }
}
