//! ERS-005：从真实命令行校验旧编号错误。

mod common;

use common::{Sandbox, assert_matches_schema, schema_errors, split_entity_pair};
use serde_json::json;

#[test]
fn ers_005_noninteractive_split_errors_explain_how_to_confirm_and_compare() {
    let s = Sandbox::new("noninteractive-split");
    s.init();
    let (_, old, successor) = split_entity_pair(&s, true);
    let conversation = s.json_data(&["qa", "create"]);
    let conversation = conversation["conversation_id"].as_str().unwrap();
    let about = format!("entity:{old}");
    let path = s.root().join("findings.csv");
    let cases = [
        (
            vec!["qa", "ask", conversation, "--about", &about, "--stdin"],
            Some("示例问题"),
        ),
        (
            vec![
                "finding",
                "export",
                "--entity",
                &old,
                "--out",
                path.to_str().unwrap(),
                "--without-values",
            ],
            None,
        ),
    ];
    let check_guidance = |text: &str| {
        assert!(text.contains("在交互终端里重跑这条命令"), "{text}");
        assert!(text.contains("按提示确认"), "{text}");
        assert!(
            text.contains(&format!("clairmap entity show {old}")),
            "{text}"
        );
        assert!(
            text.contains(&format!("clairmap entity show {successor}")),
            "{text}"
        );
    };
    let mut destinations = [&old, &successor];
    destinations.sort_unstable();
    for (mut args, question) in cases {
        let run = |args: &[&str]| match question {
            Some(question) => s.run_stdin(args, question.as_bytes()),
            None => s.run(args),
        };
        let text = run(&args).exits(15);
        assert!(text.stdout.is_empty());
        check_guidance(&text.stderr);
        args.push("--json");
        let envelope = run(&args).exits(15).envelope();
        assert_matches_schema("cli.envelope", &envelope);
        let advice = &envelope["error"]["advice"];
        check_guidance(advice["message"].as_str().unwrap());
        assert_eq!(advice["params"]["requested_entity_id"], old);
        assert_eq!(advice["params"]["current_entity_id"], old);
        assert_eq!(
            advice["params"]["successor_entity_ids"],
            json!(destinations)
        );
    }
    assert!(!path.exists());
}

#[test]
fn ers_005_split_cli_reports_exit_text_and_successor_schema() {
    let s = Sandbox::new("resplit-cli");
    s.init();
    let (a, b, successor) = split_entity_pair(&s, false);
    let (a, b, successor) = (a.as_str(), b.as_str(), successor.as_str());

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
        if args[0] == "finding" {
            assert!(text.stderr.contains(&format!("clairmap entity show {b}")));
            assert!(
                text.stderr
                    .contains(&format!("clairmap entity show {successor}"))
            );
        }
        args.push("--json");
        let envelope = s.run(&args).exits(15).envelope();
        assert_matches_schema("cli.envelope", &envelope);
        assert_eq!(envelope["error"]["code"], "ENTITY_ID_SPLIT");
        assert_eq!(envelope["error"]["message"], message);
        assert_eq!(
            envelope["error"]["advice"]["params"]["successor_entity_ids"],
            json!([successor])
        );

        let mut uncertain = envelope.clone();
        uncertain["error"]["advice"]["params"] = json!({"successor_entity_ids":[]});
        assert_matches_schema("cli.envelope", &uncertain);
        for invalid in [
            json!({}),
            json!({"successor_entity_ids":[successor, successor]}),
            json!({"successor_entity_ids":[42]}),
        ] {
            let mut malformed = envelope.clone();
            malformed["error"]["advice"]["params"] = invalid;
            assert!(!schema_errors("cli.envelope", &malformed).is_empty());
        }
    }
    assert!(!path.exists());
    let uncertain = s
        .run(&["entity", "confirm", successor, "--json"])
        .exits(15)
        .envelope();
    assert_eq!(
        uncertain["error"]["advice"]["params"]["can_confirm_current"],
        true
    );
    s.run(&["entity", "confirm", successor, "--current", "--json"])
        .exits(0);
    assert_eq!(
        s.json_data(&["entity", "show", a])["entity"]["state"],
        "confirmed"
    );

    let export = [
        "finding",
        "export",
        "--entity",
        successor,
        "--out",
        path.to_str().unwrap(),
        "--without-values",
        "--json",
    ];
    let preflight = s.run(&export).exits(15).envelope();
    assert_matches_schema("cli.envelope", &preflight);
    let advice = &preflight["error"]["advice"];
    assert_eq!(advice["params"]["can_confirm_current"], true);
    assert!(advice["message"].as_str().unwrap().contains("并按提示确认"));
    let confirmation = preflight["error"]["advice"]["params"]["current_confirmation"]
        .as_str()
        .unwrap();
    let mut confirmed = export.to_vec();
    confirmed.push("--current");
    s.run(&confirmed).exits(4);
    assert!(!path.exists());
    let mut invalid = confirmed.clone();
    invalid.push("--current-confirmation=invalid");
    s.run(&invalid).exits(4);
    assert!(!path.exists());
    let confirmation_arg = format!("--current-confirmation={confirmation}");
    confirmed.push(&confirmation_arg);
    let other_client = s.run(&confirmed).exits(4).envelope();
    assert_eq!(
        other_client["error"]["advice"]["params"]["confirmation_reason"],
        "project_or_client"
    );
    assert!(!path.exists());
}

#[test]
fn ers_005_reassigned_cli_warns_on_read_and_reports_both_current_ids() {
    let s = Sandbox::new("split-canonical-cli");
    s.init();
    let (root, x, successor) = split_entity_pair(&s, true);
    assert_eq!(root, x);
    let notice = format!("编号 {x} 在拆分时换了指向，原先那一方现在是 {successor}。");
    let plain = s.run(&["entity", "show", &x]).exits(0);
    assert!(plain.stderr.contains(&notice) || plain.stdout.contains(&notice));
    let shown = s.run(&["entity", "show", &x, "--json"]).exits(0).envelope();
    assert_eq!(shown["data"]["entity"]["id"], x);
    assert!(shown["advice"].as_array().unwrap().iter().any(|advice| {
        advice["message"]
            .as_str()
            .is_some_and(|message| message.contains(&notice))
    }));

    let text = s.run(&["entity", "reject", &x]).exits(15);
    assert!(text.stderr.contains(&x));
    assert!(text.stderr.contains(&successor));
    let mut rejected = s
        .run(&["entity", "reject", &x, "--json"])
        .exits(15)
        .envelope();
    assert_matches_schema("cli.envelope", &rejected);
    let mut ids = [x.as_str(), successor.as_str()];
    ids.sort();
    assert_eq!(rejected["error"]["code"], "ENTITY_ID_SPLIT");
    assert_eq!(
        rejected["error"]["advice"]["params"]["successor_entity_ids"],
        json!(ids)
    );
    assert_eq!(
        rejected["error"]["advice"]["params"]["current_entity_id"],
        x
    );
    rejected["error"]["advice"]["params"]["current_entity_id"] = json!(42);
    assert!(!schema_errors("cli.envelope", &rejected).is_empty());
}

#[test]
fn ers_005_split_schema_requires_a_target_when_confirmation_is_offered() {
    let id = "ent_0123456789abcdef0123456789abcdef";
    let envelope = |params| {
        json!({
            "schema_version":1,
            "ok":false,
            "error":{
                "code":"ENTITY_ID_SPLIT",
                "message":"编号涉及拆分",
                "advice":{"code":"entity.split_reassigned_id","message":"核对当前编号","params":params}
            }
        })
    };
    for params in [
        json!({"successor_entity_ids":[]}),
        json!({"can_confirm_current":false,"successor_entity_ids":[]}),
        json!({"can_confirm_current":true,"current_entity_id":id,"successor_entity_ids":[]}),
        json!({"can_confirm_current":true,"successor_entity_ids":[id]}),
    ] {
        assert_matches_schema("cli.envelope", &envelope(params));
    }
    let impossible = envelope(json!({"can_confirm_current":true,"successor_entity_ids":[]}));
    assert!(
        !schema_errors("cli.envelope", &impossible).is_empty(),
        "无当前编号和后继时，Schema 应拒绝确认"
    );
    for (schema, mut input) in [
        (
            "cli.qa-ask-params",
            json!({"conversation_id":id,"question":"示例问题","about":{"type":"entity","id":id},"current":true}),
        ),
        (
            "cli.finding-export-params",
            json!({"out":"findings.csv","entity":id,"current":true}),
        ),
    ] {
        assert!(!schema_errors(schema, &input).is_empty());
        input["current_confirmation"] = json!("A".repeat(75));
        assert_matches_schema(schema, &input);
        input.as_object_mut().unwrap().remove("current");
        assert!(
            !schema_errors(schema, &input).is_empty(),
            "{schema} 放行了单独的凭据"
        );
        input["current"] = json!(false);
        assert!(!schema_errors(schema, &input).is_empty());
        input["current_confirmation"] = json!(null);
        assert_matches_schema(schema, &input);
        input["current"] = json!(true);
        assert!(!schema_errors(schema, &input).is_empty());
    }
}

#[test]
fn ers_005_cli_help_explains_interactive_confirmation() {
    let s = Sandbox::new("split-help");
    for command in [["qa", "ask"], ["finding", "export"]] {
        let help = s.run(&[command[0], command[1], "--help"]).exits(0);
        assert!(help.stdout.contains("用原参数在交互终端发起"));
        assert!(help.stdout.contains("输入 yes"));
        assert!(help.stdout.contains("实体命令可直接使用 --current"));
    }
    let help = s.run(&["entity", "confirm", "--help"]).exits(0);
    assert!(help.stdout.contains("--current"));
}
