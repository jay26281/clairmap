//! ERS-005：从真实命令行校验旧编号错误。

mod common;

use clairmap_core::commands;
use common::{Sandbox, assert_matches_schema, schema_errors};
use serde_json::json;

#[test]
fn ers_005_split_cli_reports_exit_text_and_successor_schema() {
    let s = Sandbox::new("resplit-cli");
    s.init();
    let sample = commands::find("entity.merge").unwrap().sample.unwrap();
    let pair = sample(&s.engine(), s.root());
    let mut ids = [pair["a"].as_str().unwrap(), pair["b"].as_str().unwrap()];
    ids.sort_unstable();
    let [a, b] = ids;
    let detail = s.json_data(&["entity", "show", b]);
    let mut split = vec!["entity", "split", a];
    for evidence in detail["evidence"].as_array().unwrap() {
        split.extend(["--mention", evidence["mention_id"].as_str().unwrap()]);
    }
    assert!(split.len() > 3);
    s.json_data(&["entity", "confirm", a]);
    s.json_data(&["entity", "merge", a, b]);
    let split_result = s.json_data(&split);
    let successor = split_result["basis_entity_ids"][1].as_str().unwrap();

    let path = s.root().join("findings.json");
    for mut args in [
        vec!["entity", "show", b],
        vec!["entity", "reject", b],
        vec![
            "finding",
            "export",
            "--entity",
            b,
            "--format",
            "json",
            "--without-values",
            "--out",
            path.to_str().unwrap(),
        ],
    ] {
        let message = format!("这个编号已经拆分，请用 {successor}");
        let text = s.run(&args).exits(15);
        assert!(text.stderr.contains(&message));
        args.push("--json");
        let envelope = s.run(&args).exits(15).envelope();
        assert_matches_schema("cli.envelope", &envelope);
        assert_eq!(envelope["error"]["code"], "ENTITY_ID_SPLIT");
        assert_eq!(envelope["error"]["message"], message);
        assert_eq!(
            envelope["error"]["advice"]["params"]["successor_entity_ids"],
            json!([successor])
        );

        for invalid in [
            json!({}),
            json!({"successor_entity_ids":[]}),
            json!({"successor_entity_ids":[successor, successor]}),
            json!({"successor_entity_ids":[42]}),
        ] {
            let mut malformed = envelope.clone();
            malformed["error"]["advice"]["params"] = invalid;
            assert!(!schema_errors("cli.envelope", &malformed).is_empty());
        }
    }
    assert!(!path.exists());
    assert_eq!(
        s.json_data(&["entity", "show", a])["entity"]["state"],
        "confirmed"
    );
}
