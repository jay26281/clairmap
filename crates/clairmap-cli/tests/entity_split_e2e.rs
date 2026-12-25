//! ERS-005：从真实命令行校验旧编号错误。

mod common;

use std::sync::{Arc, OnceLock};

use clairmap_core::test_support::{LoopbackModel, ModelFixtureResponse, stage_graph_fixture_note};
use common::{
    Run, Sandbox, assert_matches_schema, path_arg, schema_errors, split_entity_pair, write_file,
};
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
        if question.is_some() {
            assert!(
                text.stderr
                    .contains("同时去掉 --stdin，在终端里重新输入问题")
            );
        }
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
fn ers_005_qa_split_during_turn_keeps_json_terminal_and_fresh_request_guidance() {
    let (run, old, destination) = qa_split_during_turn(false);
    let envelope = run.exits(15).envelope();
    assert_matches_schema("cli.envelope", &envelope);
    assert_eq!(envelope["data"]["status"], "failed");
    assert_eq!(envelope["data"]["reason"], "source_changed");
    assert!(
        envelope["error"]["message"]
            .as_str()
            .unwrap()
            .contains("重新发起问答")
    );
    assert_eq!(envelope["error"]["code"], "ENTITY_ID_SPLIT");
    let advice = &envelope["error"]["advice"];
    assert_eq!(
        advice["params"]["successor_entity_ids"],
        json!([destination])
    );
    assert!(advice["params"]["current_confirmation"].is_null());
    assert_ne!(advice["params"]["can_confirm_current"], true);
    check_qa_split_retry_text(advice["message"].as_str().unwrap(), &old, &destination);
}

#[test]
fn ers_005_qa_smaller_id_split_during_turn_keeps_text_terminal_and_guidance() {
    let (run, old, destination) = qa_split_during_turn(true);
    let run = run.exits(15);
    assert!(run.stdout.contains("本轮未提交回答"), "{}", run.stdout);
    check_qa_split_retry_text(&run.stderr, &old, &destination);
    assert_eq!(
        run.stderr.matches("重新发起问答").count(),
        1,
        "{}",
        run.stderr
    );
}

#[test]
fn llm_002_qa_desktop_default_changed_by_another_process_sends_nothing() {
    use clairmap_contracts::{audit::Via, cli::ErrorCode};

    let sandbox = Sandbox::new("qa-model-target");
    sandbox.init();
    let local =
        LoopbackModel::start(|_, _| ModelFixtureResponse::Silent(std::time::Duration::ZERO));
    let hosted =
        LoopbackModel::start(|_, _| ModelFixtureResponse::Silent(std::time::Duration::ZERO));
    for (name, kind, endpoint) in [
        ("local", "local", local.base_url()),
        ("hosted", "self-hosted", hosted.base_url()),
    ] {
        sandbox.json_data(&[
            "llm",
            "config-add",
            name,
            "--kind",
            kind,
            "--base-url",
            &endpoint,
            "--protocol",
            "openai",
            "--model",
            name,
        ]);
    }
    sandbox.json_data(&["llm", "config-default", "local"]);
    let desktop = sandbox.engine().with_via(Via::Gui);
    let listed = desktop
        .run_command("llm.config-list", json!({}))
        .unwrap()
        .data;
    let shown = listed["configs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|config| config["is_default"] == true)
        .unwrap();
    let conversation = sandbox.json_data(&["qa", "create"])["conversation_id"].clone();
    sandbox.json_data(&["llm", "config-default", "hosted"]);
    for selected in [None, Some("local")] {
        let error = desktop
            .run_command(
                "qa.ask",
                json!({
                    "conversation_id": conversation, "question": "示例问题", "config": selected,
                    "expected_model": {"config_id": shown["config_id"], "base_url": shown["base_url"], "use_default": true}
                }),
            )
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::Conflict);
        assert_eq!(error.code.exit_code(), 4);
        assert_eq!(error.advice.unwrap().code, "qa.model_target_changed");
    }
    let error = desktop
        .run_command(
            "qa.ask",
            json!({
                "conversation_id": conversation, "question": "示例问题"
            }),
        )
        .unwrap_err();
    assert_eq!(error.advice.unwrap().code, "qa.model_target_changed");
    assert!(local.seen().is_empty());
    assert!(hosted.seen().is_empty());
    let history = sandbox.json_data(&["qa", "show", conversation.as_str().unwrap()]);
    assert_eq!(history["turns"], json!([]));
}

/// 注销再导入后照提示去做：到实体清单里按名称找到，再确认成功。
#[test]
fn ers_005_split_id_hints_lead_to_a_usable_id_after_reimport() {
    const KEPT: &str = "欧阳志远";
    const MOVED: &str = "上官文博";
    const BY_NAME: &str = "请到实体清单里按名称找";
    let Some(worker) = std::env::var_os("CLAIRMAP_TEST_PROD_WORKER_EXE") else {
        eprintln!("跳过：没有设置 CLAIRMAP_TEST_PROD_WORKER_EXE（生产构建的 worker）");
        return;
    };
    // 注销划入的一方后，这个人另成一个编号；注销留下的一方后，新编号恢复。
    for moved_deleted in [true, false] {
        let s = Sandbox::with_worker("split-reimport", std::path::Path::new(&worker));
        s.init();
        let files = [(KEPT, "13912345078"), (MOVED, "13812345079")].map(|(name, phone)| {
            let body = format!("姓名,手机号码\n{name},{phone}\n");
            write_file(&s.src(), &format!("{phone}.csv"), body.as_bytes())
        });
        let import = |index: usize| {
            let data = s.json_data(&["import", &path_arg(&files[index]), "--source", "虚构"]);
            s.json_data(&["pipeline", "run"]);
            data["items"][0]["document_id"].as_str().unwrap().to_owned()
        };
        let docs = [import(0), import(1)];
        let people = docs.each_ref().map(|doc| {
            let listed = s.json_data(&["mention", "list", "--doc", doc, "--entity-type", "person"]);
            let items = listed["items"].as_array().unwrap();
            assert_eq!(items.len(), 1, "{listed}");
            let mention = items[0]["id"].as_str().unwrap().to_owned();
            let created = s.json_data(&["entity", "create", &mention]);
            let id = created["basis_entity_ids"][0].as_str().unwrap().to_owned();
            (id, mention)
        });
        let [(kept, _), (moved, mention)] = &people;
        let merged = s.json_data(&["entity", "merge", kept, moved]);
        let root = merged["canonical_entity_ids"][0].as_str().unwrap();
        let split = s.json_data(&["entity", "split", root, "--mention", mention]);
        let new = split["basis_entity_ids"][1].as_str().unwrap();
        s.json_data(&["entity", "confirm", new]);

        let out = path_arg(&s.root().join("findings.csv"));
        let refused = |wanted: &str| {
            let mut export = vec!["finding", "export", "--entity", new];
            export.extend(["--out", &out, "--without-values"]);
            for args in [
                vec!["entity", "confirm", new],
                vec!["entity", "confirm", new, "--current"],
                export,
            ] {
                let text = s.run(&args).exits(15).stderr;
                assert!(text.contains(wanted), "{text}");
                assert!(text.contains(BY_NAME), "{text}");
                assert!(!text.contains("entity show"), "{text}");
                assert!(!text.contains("重跑"), "{text}");
                assert!(!text.contains("--current"), "{text}");
            }
            let shown = s.run(&["entity", "show", new]).stderr;
            assert!(shown.contains(wanted), "{shown}");
        };
        let deleted = usize::from(moved_deleted);
        s.json_data(&["doc", "delete", &docs[deleted], "--yes"]);
        s.json_data(&["pipeline", "run"]);
        refused("资料已注销");
        import(deleted);
        if moved_deleted {
            refused("这个编号已经没有有效证据");
        }

        let found = s.json_data(&["entity", "list", "--type", "person", "--query", MOVED]);
        let items = found["items"].as_array().unwrap();
        assert_eq!(items.len(), 1, "{found}");
        let id = items[0]["id"].as_str().unwrap();
        s.run(&["entity", "confirm", id]).exits(0);
        let shown = s.json_data(&["entity", "show", id]);
        assert_eq!(shown["entity"]["state"], "confirmed");
        if moved_deleted {
            assert_ne!(id, new);
        } else {
            // 恢复后原来的新编号直接能用。
            s.run(&["entity", "confirm", new]).exits(0);
        }
    }
}

fn check_qa_split_retry_text(text: &str, old: &str, destination: &str) {
    assert!(text.contains("重新发起问答"), "{text}");
    assert!(text.contains("在交互终端里重跑这条命令"), "{text}");
    assert!(
        text.contains("同时去掉 --stdin，在终端里重新输入问题"),
        "{text}"
    );
    for id in [old, destination] {
        assert!(
            text.contains(&format!("clairmap entity show {id}")),
            "{text}"
        );
    }
    assert!(!text.contains("--current"), "{text}");
}

fn qa_split_during_turn(smaller: bool) -> (Run, String, String) {
    let s = Arc::new(Sandbox::new("qa-split-during-turn"));
    s.init();
    let split_setup = Arc::new(OnceLock::<[String; 3]>::new());
    let destination = Arc::new(OnceLock::new());
    let model = {
        let s = Arc::clone(&s);
        let split_setup = Arc::clone(&split_setup);
        let destination = Arc::clone(&destination);
        LoopbackModel::start(move |request, _| {
            assert!(request.body.get("tools").is_some());
            let [root, note, mention] = split_setup.get().expect("已准备拆分夹具");
            let split = s.json_data(&["entity", "split", root, "--mention", mention]);
            let id = if smaller {
                split["basis_entity_ids"][1].as_str().unwrap().to_owned()
            } else {
                let history = s.json_data(&["note", "history", note]);
                let base = history["versions"][0]["version_id"].as_str().unwrap();
                s.run_stdin(
                    &[
                        "note",
                        "edit",
                        note,
                        "--base-version",
                        base,
                        "--text",
                        "-",
                        "--no-parse",
                        "--json",
                    ],
                    "修订移除节点信息".as_bytes(),
                )
                .success();
                s.json_data(&["pipeline", "run"]);
                s.json_data(&["finding", "run", "--all"]);
                s.json_data(&["pipeline", "run"]);
                root.clone()
            };
            assert!(destination.set(id).is_ok(), "只应收到规划请求");
            let response = r#"{"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"done"}}]}"#;
            ModelFixtureResponse::Raw(format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}",
                response.len()
            ).into_bytes())
        })
    };
    let endpoint = model.base_url();
    s.json_data(&[
        "llm",
        "config-add",
        "fixture",
        "--base-url",
        &endpoint,
        "--protocol",
        "openai",
        "--model",
        "fixture",
        "--tier",
        "1",
    ]);
    let notes = ["测试节点 198.51.100.42", "测试节点 198.51.100.77"].map(|text| {
        let note = s
            .run_stdin(
                &["note", "add", "--text", "-", "--no-parse", "--json"],
                text.as_bytes(),
            )
            .success()
            .data();
        stage_graph_fixture_note(&s.engine(), note["document_id"].as_str().unwrap(), text);
        note
    });
    s.json_data(&["pipeline", "run"]);
    let mut pair = notes.map(|note| {
        let doc = note["document_id"].as_str().unwrap();
        let entities = s.json_data(&["entity", "list", "--type", "ip", "--doc", doc]);
        let id = entities["items"][0]["id"].as_str().unwrap().to_owned();
        (id, note["note_id"].as_str().unwrap().to_owned())
    });
    pair.sort_by(|a, b| a.0.cmp(&b.0));
    let [(a, note_a), (b, note_b)] = pair;
    let (old, note) = if smaller {
        (&a, &note_a)
    } else {
        (&b, &note_b)
    };
    let detail = s.json_data(&["entity", "show", old]);
    let mention = detail["evidence"][0]["mention_id"].as_str().unwrap();
    s.json_data(&["entity", "merge", &a, &b]);
    s.json_data(&["pipeline", "run"]);
    let merged = s.json_data(&["entity", "show", old]);
    let first = &merged["evidence"][0];
    let located = s.json_data(&[
        "doc",
        "locate",
        first["document_id"].as_str().unwrap(),
        "--mention",
        first["mention_id"].as_str().unwrap(),
    ]);
    assert_eq!(located["state"], "exact", "需有可定位的问答证据：{located}");
    let conversation = s.json_data(&["qa", "create"]);
    let conversation = conversation["conversation_id"].as_str().unwrap();
    let about = format!("entity:{old}");
    let mut args = vec!["qa", "ask", conversation, "--about", &about, "--stdin"];
    if !smaller {
        args.push("--json");
    }
    split_setup
        .set([a.clone(), note.clone(), mention.to_owned()])
        .unwrap();
    let run = s.run_stdin(&args, "示例问题".as_bytes());
    assert_eq!(model.seen().len(), 1, "拆分后本轮只应发送规划请求");
    let destination = destination
        .get()
        .unwrap_or_else(|| panic!("模型未完成规划请求，CLI 回包：{run:?}"));
    let history = s.json_data(&["qa", "show", conversation]);
    assert_eq!(history["turns"].as_array().unwrap().len(), 1);
    assert_eq!(history["turns"][0]["status"], "failed");
    (run, old.clone(), destination.clone())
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

    // 新编号的支持都在当前一方，直接可用。
    let shown = s.run(&["entity", "show", successor]).exits(0);
    let notice = format!("编号 {successor} 涉及拆分，支持都在当前这一方。");
    assert!(shown.stderr.contains(&notice) || shown.stdout.contains(&notice));
    s.run(&["entity", "confirm", successor, "--json"]).exits(0);
    let direct = s.root().join("direct.json");
    s.run(&[
        "finding",
        "export",
        "--entity",
        successor,
        "--out",
        direct.to_str().unwrap(),
        "--without-values",
        "--json",
    ])
    .exits(0);
    assert!(direct.is_file());

    // 合回后拆出两条，再拆走其中一条，得到去向存疑的新编号。
    // 证据按提及编号排，次序不固定；给 a 留一条它自己的，免得碰巧把 a 整个拆走。
    let own = s.json_data(&["entity", "show", a]);
    let kept = own["evidence"][0]["mention_id"].as_str().unwrap();
    s.json_data(&["entity", "merge", a, successor]);
    let merged = s.json_data(&["entity", "show", a]);
    let mentions: Vec<_> = merged["evidence"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["mention_id"].as_str().unwrap())
        .filter(|mention| *mention != kept)
        .collect();
    assert_eq!(mentions.len(), 2);
    let split = s.json_data(&[
        "entity",
        "split",
        a,
        "--mention",
        mentions[0],
        "--mention",
        mentions[1],
    ]);
    let partial = split["basis_entity_ids"][1].as_str().unwrap();
    s.json_data(&["entity", "split", partial, "--mention", mentions[0]]);
    let state = |id: &str| s.json_data(&["entity", "show", id])["entity"]["state"].clone();
    assert_eq!(state(partial), "candidate");
    let uncertain = s
        .run(&["entity", "confirm", partial, "--json"])
        .exits(15)
        .envelope();
    assert_eq!(
        uncertain["error"]["advice"]["params"]["can_confirm_current"],
        true
    );
    s.run(&["entity", "confirm", partial, "--current", "--json"])
        .exits(0);
    assert_eq!(state(partial), "confirmed");

    let export = [
        "finding",
        "export",
        "--entity",
        partial,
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
    assert!(
        advice["params"]["current_confirmation_deadline_ms"]
            .as_u64()
            .unwrap()
            >= 299_999
    );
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
    let mut dated = json!({"can_confirm_current":true,"successor_entity_ids":[id],
        "current_confirmation":"A".repeat(75),"current_confirmation_deadline_ms":302_250});
    assert_matches_schema("cli.envelope", &envelope(dated.clone()));
    for invalid in [json!(-1), json!(12.5), json!("302250")] {
        dated["current_confirmation_deadline_ms"] = invalid;
        assert!(!schema_errors("cli.envelope", &envelope(dated.clone())).is_empty());
    }
    dated["current_confirmation_deadline_ms"] = json!(302_250);
    dated
        .as_object_mut()
        .unwrap()
        .remove("current_confirmation");
    assert!(!schema_errors("cli.envelope", &envelope(dated)).is_empty());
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
fn ers_005_expired_renewal_schema_checks_confirmation_deadline() {
    let envelope = |reason, code, mut params: serde_json::Value| {
        params["confirmation_reason"] = json!(reason);
        json!({"ok":false,"error":{"code":"CONFLICT","message":"确认被拒绝",
            "advice":{"code":code,"message":"请重新核对","params":params}}})
    };
    let advice = "entity.confirmation_rejected";
    let mut renewed = json!({"can_confirm_current":true,
        "successor_entity_ids":["ent_0123456789abcdef0123456789abcdef"],
        "current_confirmation":"A".repeat(75),"current_confirmation_deadline_ms":302_250});
    assert_matches_schema(
        "cli.envelope",
        &envelope("expired", advice, renewed.clone()),
    );
    for invalid in [
        json!(-1),
        json!(12.5),
        json!("302250"),
        json!(9_007_199_254_740_992_u64),
    ] {
        renewed["current_confirmation_deadline_ms"] = invalid;
        assert!(
            !schema_errors(
                "cli.envelope",
                &envelope("expired", advice, renewed.clone())
            )
            .is_empty()
        );
    }
    renewed["current_confirmation_deadline_ms"] = json!(302_250);
    renewed
        .as_object_mut()
        .unwrap()
        .remove("current_confirmation");
    assert!(!schema_errors("cli.envelope", &envelope("expired", advice, renewed)).is_empty());
    assert_matches_schema("cli.envelope", &envelope("expired", advice, json!({})));
    assert_matches_schema("cli.envelope", &envelope("used", advice, json!({})));
    assert_matches_schema(
        "cli.envelope",
        &envelope(
            "expired",
            "fixture.other_conflict",
            json!({
                "current_confirmation_deadline_ms": "原有建议中的其他值"
            }),
        ),
    );
    assert_matches_schema(
        "cli.envelope",
        &json!({"ok":false,"error":{"code":"CONFLICT","message":"项目重名"}}),
    );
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
