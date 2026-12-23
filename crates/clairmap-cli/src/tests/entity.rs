//! `entity` 的 CLI 接线：项目选择、参数校验、人工决定和选择状态。

use clairmap_contracts::entity::{
    EntityDecisionOperation, EntityDecisionResult, EntityList, EntitySelection,
    EntitySelectionState, ProjectionReason, ProjectionState, ProjectionStatus,
};

use super::*;

const ENTITY_ID: &str = "ent_0123456789abcdef0123456789abcdef";
const MENTION_ID: &str = "men_0123456789abcdef0123456789abcdef";
const OPERATION_ID: &str = "019ab632-4600-7000-8000-000000000002";

#[test]
fn arc_006_arc_007_entity_reads_report_empty_current_graph() {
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
    assert_eq!(page.projection.state, ProjectionState::Current);

    let text = plain(
        &temp,
        &["clairmap", "entity", "list", "--project", &project],
    );
    assert_eq!(text.code, 0, "{}", text.stderr);
    assert!(text.stdout.contains("图谱投影：最新"));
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
    assert_eq!(detail.code, 3);
    assert_eq!(json_of(&detail)["error"]["code"], "NOT_FOUND");
}

#[test]
fn grf_001_plt_009_pending_detail_has_no_payload_and_renders_projection() {
    let spec = commands::find("entity.show").unwrap();
    let reply = CommandReply {
        data: Value::Null,
        error: None,
        projection: Some(ProjectionStatus {
            state: ProjectionState::Pending,
            reason: Some(ProjectionReason::Queued),
            pending: Some(1),
            failed: None,
        }),
    };
    let notice = CommandAdvice::new("graph.republish_stale", "图谱投影待更新。");
    let json = reply_output(
        spec,
        reply.clone(),
        true,
        false,
        render::Invocation::default(),
        std::slice::from_ref(&notice),
    );
    assert_eq!(json.code, 0);
    let envelope = json_of(&json);
    assert_eq!(envelope["ok"], true);
    assert_eq!(envelope["projection"]["state"], "pending");
    assert_eq!(envelope["advice"][0]["code"], "graph.republish_stale");
    assert!(envelope.get("data").is_none() && envelope.get("error").is_none());
    let plain = reply_output(
        spec,
        reply,
        false,
        false,
        render::Invocation::default(),
        &[notice],
    );
    assert_eq!(plain.code, 0);
    assert!(plain.stdout.contains("图谱投影：待更新"));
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

#[test]
fn ers_005_entity_decisions_validate_without_echoing_selectors_or_accepting_yes() {
    let temp = TempDir::new("entity-decision-usage");
    let invalid = "synthetic-invalid-selector";
    for command in [
        &["create", invalid][..],
        &["merge", ENTITY_ID, invalid],
        &["split", ENTITY_ID],
        &[
            "split",
            ENTITY_ID,
            "--mention",
            MENTION_ID,
            "--mention",
            invalid,
        ],
        &["confirm", ENTITY_ID, "--yes"],
        &["alias-add", ENTITY_ID, MENTION_ID, invalid],
        &["alias-remove", ENTITY_ID, invalid],
        &["select-mention", MENTION_ID, "--operation", OPERATION_ID],
        &[
            "select-mention",
            MENTION_ID,
            "--clear",
            "--operation",
            invalid,
        ],
        &["selection", MENTION_ID, "--operation", invalid],
    ] {
        let mut args = vec!["clairmap", "entity"];
        args.extend_from_slice(command);
        args.push("--json");
        let output = plain(&temp, &args);
        assert_eq!(output.code, 2, "{command:?}");
        assert_eq!(json_of(&output)["error"]["code"], "USAGE");
        assert!(!output.stdout.contains(invalid) && !output.stderr.contains(invalid));
    }
    assert!(!temp.0.join("data").exists());
}

#[test]
fn ers_005_ext_012_entity_selection_round_trips_through_cli() {
    let temp = TempDir::new("entity-selection");
    let engine = Engine::with_overrides(PathOverrides {
        key_dir: Some(temp.0.join("keys")),
        data_dir: Some(temp.0.join("data")),
    })
    .without_clairmap_env();
    let spec = commands::find("entity.select-mention").expect("已登记选择命令");
    let sample = spec.sample.expect("选择命令的测试示例")(&engine, &temp.0);
    let mention = sample["mention"].as_str().expect("示例提及 ID");

    let status = |operation: Option<&str>| {
        let mut args = vec!["clairmap", "entity", "selection", mention, "--json"];
        if let Some(id) = operation {
            args.extend_from_slice(&["--operation", id]);
        }
        let output = plain(&temp, &args);
        assert_eq!(output.code, 0, "{}", output.stderr);
        serde_json::from_value::<EntitySelection>(data_of(&output)).expect("选择状态契约")
    };
    assert_eq!(status(None).state, EntitySelectionState::Automatic);

    let selected = plain(
        &temp,
        &["clairmap", "entity", "select-mention", mention, "--json"],
    );
    assert_eq!(selected.code, 0, "{}", selected.stderr);
    let receipt: EntityDecisionResult =
        serde_json::from_value(data_of(&selected)).expect("选择回执契约");
    assert_eq!(receipt.operation, EntityDecisionOperation::SelectCandidate);
    assert_eq!(
        receipt.selection_state,
        Some(EntitySelectionState::Selected)
    );

    let selection = status(Some(&receipt.operation_id));
    assert_eq!(selection.mention_id, mention);
    assert_eq!(selection.state, EntitySelectionState::Selected);
    assert_eq!(
        selection.operation_id.as_deref(),
        Some(receipt.operation_id.as_str())
    );
    let clear = plain(
        &temp,
        &[
            "clairmap",
            "entity",
            "select-mention",
            mention,
            "--clear",
            "--operation",
            &receipt.operation_id,
            "--json",
        ],
    );
    assert_eq!(clear.code, 0, "{}", clear.stderr);
    let cleared: EntityDecisionResult =
        serde_json::from_value(data_of(&clear)).expect("清除回执契约");
    assert_eq!(
        cleared.operation,
        EntityDecisionOperation::ClearCandidateSelection
    );
    assert_eq!(
        cleared.selection_state,
        Some(EntitySelectionState::Automatic)
    );
    assert_eq!(status(None).state, EntitySelectionState::Automatic);
}

#[test]
fn ers_005_export_split_confirmation_retries_in_the_same_terminal_call() {
    let temp = TempDir::new("split-confirmation-terminal");
    let engine = Engine::with_overrides(PathOverrides {
        key_dir: Some(temp.0.join("keys")),
        data_dir: Some(temp.0.join("data")),
    })
    .without_clairmap_env();
    let pair = commands::find("entity.merge").unwrap().sample.unwrap()(&engine, &temp.0);
    let mut ids = [pair["a"].as_str().unwrap(), pair["b"].as_str().unwrap()];
    ids.sort_unstable();
    let [root, other] = ids;
    let shown = engine
        .run_command("entity.show", serde_json::json!({"id":other}))
        .unwrap()
        .data;
    let mentions = shown["evidence"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| &row["mention_id"])
        .collect::<Vec<_>>();
    engine
        .run_command("entity.merge", serde_json::json!({"a":root,"b":other}))
        .unwrap();
    let run_split = |id: &str, mentions: &[&serde_json::Value]| {
        let split = engine
            .run_command(
                "entity.split",
                serde_json::json!({"id":id,"mention":mentions}),
            )
            .unwrap()
            .data;
        split["basis_entity_ids"][1].as_str().unwrap().to_owned()
    };
    let entity = run_split(root, &mentions);

    // 拆分新生成的编号直接导出，一次都不问。
    let direct = temp.arg("direct.csv");
    let silent = ScriptedConsole::interactive(&[]);
    let result = clairmap(
        &temp,
        &silent,
        &[
            "clairmap",
            "finding",
            "export",
            "--entity",
            &entity,
            "--out",
            &direct,
            "--without-values",
        ],
    );
    assert_eq!(result.code, 0, "{}", result.stderr);
    assert_eq!(silent.asked(), 0);
    assert!(std::path::Path::new(&direct).is_file());

    // 合回后拆出两条，再拆走其中一条，剩下的新编号去向存疑，仍要确认。
    engine
        .run_command("entity.merge", serde_json::json!({"a":root,"b":entity}))
        .unwrap();
    let merged = engine
        .run_command("entity.show", serde_json::json!({"id":root}))
        .unwrap()
        .data;
    let mentions = merged["evidence"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| &row["mention_id"])
        .collect::<Vec<_>>();
    assert!(mentions.len() > 2);
    let entity = run_split(root, &mentions[..2]);
    run_split(&entity, &mentions[..1]);
    let out = temp.arg("findings.csv");
    let args = [
        "clairmap",
        "finding",
        "export",
        "--entity",
        &entity,
        "--out",
        &out,
        "--without-values",
    ];

    let declined = ScriptedConsole::interactive(&["no"]);
    assert_eq!(clairmap(&temp, &declined, &args).code, 15);
    assert_eq!(declined.asked(), 1);
    assert!(!std::path::Path::new(&out).exists());
    let yes = ScriptedConsole::interactive(&["yes"]);
    let result = clairmap(&temp, &yes, &args);
    assert_eq!(result.code, 0, "{}", result.stderr);
    assert_eq!(yes.asked(), 1);
    assert!(std::path::Path::new(&out).is_file());
}

#[test]
fn prj_006_entity_decisions_target_project_and_deny_writes_after_archive() {
    let temp = TempDir::new("entity-decision-project");
    let project = create_project(&temp, "实体决定测试公司", "实体决定");
    for command in [&["confirm", ENTITY_ID][..], &["selection", MENTION_ID]] {
        let mut args = vec!["clairmap", "entity"];
        args.extend_from_slice(command);
        args.extend_from_slice(&["--project", &project, "--json"]);
        let output = plain(&temp, &args);
        assert_eq!(output.code, 3, "{}", output.stderr);
    }
    assert_eq!(
        plain(
            &temp,
            &["clairmap", "project", "archive", "--project", &project]
        )
        .code,
        0
    );
    let denied = plain(
        &temp,
        &[
            "clairmap",
            "entity",
            "confirm",
            ENTITY_ID,
            "--project",
            &project,
            "--json",
        ],
    );
    assert_eq!(denied.code, 5);
    assert_eq!(json_of(&denied)["error"]["code"], "DENIED");
    let read = plain(
        &temp,
        &[
            "clairmap",
            "entity",
            "selection",
            MENTION_ID,
            "--project",
            &project,
            "--json",
        ],
    );
    assert_eq!(read.code, 3);
    assert_eq!(json_of(&read)["error"]["code"], "NOT_FOUND");
}
