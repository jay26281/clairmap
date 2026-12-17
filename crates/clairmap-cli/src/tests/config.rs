use super::*;
use serde_json::json;

#[test]
fn arc_013_bug_27_config_list_labels_local_scope() {
    let temp = TempDir::new("config-list-scope");
    let shown = plain(&temp, &["clairmap", "config", "list"]);
    assert_eq!(shown.code, 0);
    assert!(shown.stdout.lines().next().unwrap().contains("本机层面"));
    assert!(shown.stdout.contains("clairmap project show"));
}

#[test]
fn sec_012_registered_commands_are_reviewed_for_masking_coverage() {
    let mut actual: Vec<_> = commands::registry().iter().map(|spec| spec.name).collect();
    actual.sort_unstable();
    // 命令有增删时，核对其输出、帮助归类和 command-api.md 第 15.5 节，再更新这份命令名清单。
    let reviewed = include_str!("mask-registry.txt")
        .lines()
        .collect::<Vec<_>>();
    assert_eq!(actual, reviewed);
}

#[test]
fn sec_012_masking_help_matches_output_fields_when_the_setting_changes() {
    let temp = TempDir::new("mask-scope-behavior");
    let engine = Engine::with_overrides(PathOverrides {
        key_dir: Some(temp.0.join("keys")),
        data_dir: Some(temp.0.join("data")),
    })
    .without_clairmap_env();
    let run = |name: &str, params: Value| {
        let reply = engine
            .run_command(name, params)
            .unwrap_or_else(|_| panic!("{name} 执行失败"));
        assert!(reply.error.is_none(), "{name} 返回错误");
        reply.data
    };
    let sample = |name| commands::find(name).unwrap().sample.unwrap()(&engine, &temp.0);

    let source = "虚构来源样本";
    let marker = "虚构检索样本";
    let path = temp.0.join("sample.txt");
    write_file(&path, marker);
    let import = json!({"paths":[path], "source":source, "no_parse":true});
    let imported = run("import", import.clone());
    let batch = &imported["batch"]["batch_id"];
    let document = &imported["items"][0]["document_id"];
    let query_doc = run(
        "note.add",
        json!({"text":format!("{marker} 标注"),"no_parse":true}),
    )["document_id"]
        .clone();
    let provenance =
        run("doc.provenance", json!({"document":document}))["provenance"][0]["provenance_id"]
            .clone();
    assert!(provenance.is_string());
    let mut mention = sample("mention.show");
    mention.as_object_mut().unwrap().remove("reveal");
    let graph = sample("graph.neighbors");
    let finding = sample("finding.show");
    let password =
        clairmap_core::text::Zeroizing::new(["fictional", "archive", "phrase"].join("-"));
    let added = engine
        .run_command_with_password("password.add", json!({"stdin":true}), password)
        .unwrap_or_else(|_| panic!("添加虚构口令失败"));
    assert!(added.error.is_none());
    run("search.index-run", json!({}));

    let fields = [
        ("batch.list", json!({}), "/batches/0/batch/source"),
        ("batch.show", json!({"batch":batch}), "/batch/source"),
        (
            "doc.list",
            json!({"batch":batch}),
            "/documents/0/first_source",
        ),
        (
            "doc.show",
            json!({"document":document}),
            "/document/first_source",
        ),
        (
            "doc.provenance",
            json!({"document":document}),
            "/provenance/0/source",
        ),
        (
            "note.add",
            json!({"text":marker,"no_parse":true,"on_duplicate":"remind"}),
            "/duplicate/first_source",
        ),
        ("mention.list", json!({}), "/masked"),
        ("mention.show", mention, "/masked"),
        ("password.list", json!({}), "/entries/0/value"),
        ("rule.show", json!({"target":"clairmap.network"}), "/pack"),
        (
            "rule.test",
            json!({"target":"clairmap.network","text":"测试地址 192.0.2.1"}),
            "/masked",
        ),
        (
            "search.text",
            json!({"query":marker,"doc":query_doc}),
            "/hits/0/excerpt/text",
        ),
        (
            "search.project-text",
            json!({"query":marker,"document":query_doc}),
            "/hits/0/excerpt/text",
        ),
        (
            "doc.locate",
            json!({"document":document,"provenance":provenance,"field":"source"}),
            "/windows/0/excerpt/text",
        ),
        ("graph.neighbors", graph, "/nodes/0/label"),
        ("entity.list", json!({}), "/items/0/label"),
        ("finding.show", finding, "/finding/title"),
        // 重导可能新增出处，放在其余读命令之后。
        ("import", import, "/batch/source"),
    ];
    for spec in commands::registry() {
        if matches!(
            help::masking(spec),
            help::Masking::Mask | help::Masking::Reveal
        ) {
            assert!(
                fields.iter().any(|(name, _, _)| *name == spec.name),
                "缺少 {} 的遮挡行为测试",
                spec.name
            );
        }
    }
    let capture = || {
        fields
            .iter()
            .map(|(name, params, field)| run(name, params.clone()).pointer(field).cloned())
            .collect::<Vec<_>>()
    };
    let plain = capture();
    run(
        "project.config-set",
        json!({"key":"display.mask_secrets","value":"true"}),
    );
    let masked = capture();
    for ((name, _, field), (plain, masked)) in fields.iter().zip(plain.into_iter().zip(masked)) {
        let class = help::masking(commands::find(name).unwrap());
        let affected = matches!(class, help::Masking::Reveal | help::Masking::Mask);
        assert!(plain.is_some(), "{name} 缺少测试字段 {field}");
        assert!(
            (plain != masked) == affected,
            "{name} 的测试字段 {field} 与帮助的遮挡分类不一致"
        );
    }
}

#[test]
fn sec_012_config_help_explains_scope_and_masking_coverage() {
    let temp = TempDir::new("config-mask-help");
    for action in ["get", "list"] {
        let help = plain(&temp, &["clairmap", "config", action, "--help"]);
        assert_eq!(help.code, 0);
        assert!(help.stdout.contains("本机层面"), "config {action}");
        assert!(help.stdout.contains("project show"), "config {action}");
    }
    let help = plain(&temp, &["clairmap", "config", "set", "--help"]);
    assert!(help.stdout.contains("受 display.mask_secrets 影响的命令"));
    assert!(help.stdout.contains("batch show"));
    for (group, action) in [
        ("finding", "show"),
        ("entity", "list"),
        ("graph", "neighbors"),
        ("doc", "locate"),
        ("search", "project-text"),
    ] {
        let help = plain(&temp, &["clairmap", group, action, "--help"]);
        assert!(
            help.stdout.contains("这条命令给原值，不受遮挡设置影响"),
            "{group} {action}"
        );
    }
}

#[test]
fn sec_012_config_get_keeps_local_value_and_mentions_the_current_project_override() {
    let temp = TempDir::new("config-mask-project");
    let get = ["clairmap", "config", "get", "display.mask_secrets"];
    assert!(!plain(&temp, &get).stdout.contains("project show"));
    for value in ["true", "false"] {
        let set = plain(
            &temp,
            &[
                "clairmap",
                "project",
                "config-set",
                "display.mask_secrets",
                value,
            ],
        );
        assert_eq!(set.code, 0);
        let shown = plain(&temp, &get);
        assert_eq!(shown.code, 0);
        assert!(
            shown
                .stdout
                .contains("display.mask_secrets = false（缺省值）")
        );
        assert!(shown.stdout.contains("当前项目设置了 display.mask_secrets"));
        assert!(shown.stdout.contains("project show"));
        assert!(set.stderr.contains("clairmap config set --help"));
        let json = plain(
            &temp,
            &[
                "clairmap",
                "config",
                "get",
                "display.mask_secrets",
                "--json",
            ],
        );
        assert_eq!(data_of(&json)["value"], false);
        assert_eq!(data_of(&json)["source"], "default");
        assert!(!json.stdout.contains("当前项目设置了"));
    }
    let unset = plain(
        &temp,
        &[
            "clairmap",
            "project",
            "config-unset",
            "display.mask_secrets",
        ],
    );
    assert_eq!(unset.code, 0);
    assert!(!plain(&temp, &get).stdout.contains("project show"));
    let set = plain(
        &temp,
        &["clairmap", "config", "set", "display.mask_secrets", "true"],
    );
    assert_eq!(set.code, 0);
    assert!(set.stderr.contains("clairmap config set --help"));
}
