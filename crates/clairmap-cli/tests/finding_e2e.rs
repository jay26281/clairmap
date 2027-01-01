//! GRF-002：真实 worker 导入九类虚构样本，风险证据可经 CLI 定位。

mod common;

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use clairmap_core::test_support::{LoopbackModel, ModelFixtureResponse};
use common::{Sandbox, path_arg, stored_zip, write_file};
use serde_json::Value;

fn production(tag: &str) -> Option<Sandbox> {
    let Some(worker) = std::env::var_os("CLAIRMAP_TEST_PROD_WORKER_EXE")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
    else {
        eprintln!("跳过：没有设置 CLAIRMAP_TEST_PROD_WORKER_EXE");
        return None;
    };
    let sandbox = Sandbox::with_worker(tag, &worker);
    sandbox.init();
    Some(sandbox)
}

#[test]
fn ing_009_grf_002_finding_shows_imported_places_through_real_containers() {
    let Some(sandbox) = production("finding-import-places") else {
        return;
    };
    let input = sandbox.root().join("input");
    let config = |suffix| format!("[portal]\nuser=portal_operator\npassword=Lp6!Dvz-{suffix}\n");
    let direct = config("summer");
    let inner = stored_zip("old/nested.ini", config("winter").as_bytes());
    let outer = stored_zip("backup/inner.zip", &inner);
    let mail = format!(
        "From: ops@example.test\r\nTo: admin@example.test\r\nSubject: Handoff\r\n\
         MIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=handoff\r\n\r\n\
         --handoff\r\nContent-Type: text/plain\r\n\r\nPlease review.\r\n\
         --handoff\r\nContent-Type: application/octet-stream\r\n\
         Content-Disposition: attachment; filename=attached.ini\r\n\r\n{}\r\n--handoff--\r\n",
        config("spring").replace('\n', "\r\n")
    );
    for (name, bytes) in [
        ("first.ini", direct.as_bytes()),
        ("second.ini", direct.as_bytes()),
        (
            "archive.zip",
            stored_zip("old/handoff.ini", direct.as_bytes()).as_slice(),
        ),
        ("outer-a.zip", outer.as_slice()),
        ("outer-b.zip", outer.as_slice()),
        ("mail-a.eml", mail.as_bytes()),
        ("mail-b.eml", mail.as_bytes()),
        ("single.ini", config("autumn").as_bytes()),
    ] {
        write_file(&input, name, bytes);
    }
    let imported = sandbox.json_data(&[
        "import",
        "--no-ocr",
        "--until",
        "graph",
        "--on-duplicate",
        "append",
        &path_arg(&input),
    ]);
    assert_eq!(
        sandbox.json_data(&["finding", "run", "--all"])["caught_up"],
        true
    );
    let root_id = |name: &str| {
        imported["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| {
                item["path"]
                    .as_str()
                    .is_some_and(|path| path.ends_with(name))
            })
            .unwrap()["document_id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let child_id = |parent: &str| {
        sandbox.json_data(&["doc", "list", "--parent", parent])["documents"][0]["document_id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let outer = root_id("outer-a.zip");
    let nested = child_id(&child_id(&outer));
    let attached = child_id(&root_id("mail-a.eml"));
    let direct = root_id("first.ini");
    let archive = root_id("archive.zip");
    let single = root_id("single.ini");
    for (doc, required_paths) in [
        (
            direct.as_str(),
            &["first.ini", "second.ini", "archive.zip › old/handoff.ini"][..],
        ),
        (
            nested.as_str(),
            &[
                "outer-a.zip › backup/inner.zip › old/nested.ini",
                "outer-b.zip › backup/inner.zip › old/nested.ini",
            ][..],
        ),
        (
            attached.as_str(),
            &["mail-a.eml › attached.ini", "mail-b.eml › attached.ini"][..],
        ),
        (single.as_str(), &["single.ini"][..]),
    ] {
        let result = sandbox.json_data(&[
            "finding",
            "list",
            "--doc",
            doc,
            "--type",
            "plaintext_credential",
        ]);
        let finding = &result["items"][0];
        let id = finding["id"].as_str().expect("资料有明文凭据发现");
        let places = sandbox.json_data(&["doc", "show", doc, "--places"]);
        assert_eq!(places["import_places"]["place_count"], required_paths.len());
        let locations = places["import_places"]["places"].as_array().unwrap();
        for path in required_paths {
            assert!(
                locations
                    .iter()
                    .any(|item| item.as_str().is_some_and(|s| s.ends_with(path)))
            );
        }
        for text in [
            sandbox
                .run(&[
                    "finding",
                    "list",
                    "--doc",
                    doc,
                    "--type",
                    "plaintext_credential",
                ])
                .success()
                .combined(),
            sandbox.run(&["finding", "show", id]).success().combined(),
        ] {
            if required_paths.len() == 1 {
                assert!(!text.contains("查看导入时的位置"));
                assert!(!text.contains("共 1 处"));
            } else {
                assert!(text.contains(&format!("共 {} 处", required_paths.len())));
                assert!(text.contains(&format!("clairmap doc show {doc}")));
            }
        }
        if doc == direct {
            let warning = sandbox
                .run(&[
                    "finding", "decide", id, "--as", "fixed", "--reason", "removed",
                ])
                .success()
                .combined();
            assert!(warning.contains("在导入时有多处位置"));
            for path in required_paths {
                assert!(warning.contains(path));
            }
        }
    }
    sandbox.run(&["doc", "delete", &archive, "--yes"]).success();
    let reduced = sandbox.json_data(&["doc", "show", &direct, "--places"]);
    assert_eq!(reduced["import_places"]["place_count"], 2);
    let text = sandbox
        .run(&["finding", "list", "--doc", &direct])
        .success()
        .combined();
    assert!(text.contains("共 2 处"));
}

#[test]
fn grf_002_finding_list_pages_through_energy_sample() {
    assert_energy_finding_pages(21..=23);
}

#[test]
fn slow_ci_grf_002_finding_list_pages_through_energy_sample() {
    assert_energy_finding_pages(1..=33);
}

fn assert_energy_finding_pages(limits: std::ops::RangeInclusive<usize>) {
    let Some(sandbox) = production("findings-energy-pages") else {
        return;
    };
    let workbook = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/corpus/energy/信息中心/重要信息系统及工控设备账号台账.xlsx");
    let imported = sandbox.json_data(&[
        "import",
        "--no-ocr",
        "--until",
        "graph",
        &path_arg(&workbook),
    ]);
    assert_eq!(imported["parse"]["done"], 1);
    assert_eq!(
        sandbox.json_data(&["finding", "run", "--all"])["caught_up"],
        true
    );

    let list = |limit: usize, cursor: Option<&str>| {
        let limit = limit.to_string();
        let mut args = vec![
            "finding",
            "list",
            "--severity",
            "critical",
            "--limit",
            &limit,
        ];
        if let Some(cursor) = cursor {
            args.extend(["--cursor", cursor]);
        }
        sandbox.json_data(&args)
    };
    let ids = |page: &Value| {
        page["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    let full = list(1000, None);
    let expected = ids(&full);
    assert_eq!(expected.len(), 33);
    assert_eq!(expected.iter().collect::<BTreeSet<_>>().len(), 33);
    assert!(full["next_cursor"].is_null());

    for limit in limits {
        let mut cursor = None;
        let mut seen = Vec::new();
        loop {
            let page = list(limit, cursor.as_deref());
            let items = ids(&page);
            assert!(!items.is_empty());
            seen.extend(items);
            let Some(next) = page["next_cursor"].as_str() else {
                break;
            };
            assert!(
                cursor.as_deref() != Some(next),
                "每页 {limit} 条时，续页游标重复"
            );
            assert!(seen.len() < expected.len(), "超过预期条数仍有下一页");
            cursor = Some(next.to_owned());
        }
        assert_eq!(seen, expected, "每页 {limit} 条时的发现 ID 与顺序");
    }
}

#[test]
fn grf_002_all_nine_types_have_locatable_evidence_from_real_worker() {
    let Some(sandbox) = production("findings-nine") else {
        return;
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/risk-samples");
    let fixture = [
        ("plaintext_credential", "positive-0.json"),
        ("password_reuse", "positive-0-a.json"),
        ("password_reuse", "positive-0-b.json"),
        ("privileged_account_exposure", "positive-0.json"),
        ("default_or_weak_password", "positive-0.json"),
        ("bulk_pii_exposure", "positive-0.txt"),
        ("sensitive_hidden_content", "positive-0.xlsx"),
        ("external_reference_honeytoken", "positive-0.docx"),
        ("password_hash_exposure", "positive-0.txt"),
        ("bulk_credential_exposure", "positive-0.json"),
    ];
    let copies: Vec<_> = fixture
        .iter()
        .enumerate()
        .map(|(index, (kind, source))| {
            let output = sandbox.src().join(format!("{index}-{source}"));
            std::fs::copy(root.join(kind).join(source), &output).expect("复制虚构风险样本");
            output
        })
        .collect();
    let paths: Vec<_> = copies.iter().map(|path| path_arg(path)).collect();
    let mut args = vec!["import", "--no-ocr", "--until", "graph"];
    args.extend(paths.iter().map(String::as_str));
    let imported = sandbox.json_data(&args);
    assert_eq!(
        imported["parse"]["done"],
        fixture.len(),
        "生产 worker 必须解析全部所选样本"
    );
    let run = sandbox.json_data(&["finding", "run", "--all"]);
    assert_eq!(run["caught_up"], true);
    let list = sandbox.json_data(&["finding", "list", "--limit", "1000"]);
    let items = list["items"].as_array().expect("发现列表");
    for kind in fixture
        .iter()
        .map(|(kind, _)| *kind)
        .collect::<BTreeSet<_>>()
    {
        let mut located = false;
        for entry in items.iter().filter(|entry| entry["type"] == kind) {
            let id = entry["id"].as_str().expect("风险发现 ID");
            let details = sandbox.json_data(&["finding", "show", id]);
            for evidence in details["evidence"].as_array().expect("发现证据") {
                if evidence["unavailable"] != false || evidence["retired"] != false {
                    continue;
                }
                let reference = &evidence["reference"];
                if reference["kind"] == "external_reference"
                    && kind == "external_reference_honeytoken"
                {
                    located = reference["target_key"].as_str().is_some();
                    break;
                }
                if reference["kind"] != "mention" {
                    continue;
                }
                let revision = &reference["revision"];
                let stamp = format!(
                    "{}:{}",
                    revision["hlc"]["wall_ms"], revision["hlc"]["counter"]
                );
                let result = sandbox.json_data(&[
                    "doc",
                    "locate",
                    reference["document_id"].as_str().unwrap(),
                    "--mention",
                    reference["mention_id"].as_str().unwrap(),
                    "--expect-mention-hlc",
                    &stamp,
                    "--expect-mention-by",
                    revision["client_id"].as_str().unwrap(),
                ]);
                if result["state"] == "exact" {
                    located = true;
                    break;
                }
            }
            if located {
                break;
            }
        }
        assert!(located, "{kind} 必须给出可复核的证据");
    }
}

fn import_note(sandbox: &Sandbox, name: &str, secret: &str) -> String {
    let path = sandbox.src().join(name);
    std::fs::write(
        &path,
        format!("{{\"note\":\"测试样本·虚拟数据 {name}\",\"password\":\"{secret}\"}}"),
    )
    .expect("写虚构测试资料");
    let imported = sandbox.json_data(&["import", "--no-ocr", "--until", "graph", &path_arg(&path)]);
    imported["items"][0]["document_id"]
        .as_str()
        .unwrap()
        .to_owned()
}

struct AccountEvidence {
    id: String,
    mention: String,
    label: String,
}

fn account_in_document(sandbox: &Sandbox, document: &str) -> AccountEvidence {
    let list = sandbox.json_data(&["entity", "list", "--doc", document, "--type", "account"]);
    assert_eq!(list["items"].as_array().unwrap().len(), 1);
    let entity = &list["items"][0];
    let id = entity["id"].as_str().unwrap().to_owned();
    let detail = sandbox.json_data(&["entity", "show", &id]);
    let mention = detail["evidence"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| {
            e["document_id"] == document && e["retired"] == false && e["unavailable"] == false
        })
        .expect("当前账号应有可定位的资料证据");
    AccountEvidence {
        id,
        mention: mention["mention_id"].as_str().unwrap().to_owned(),
        label: entity["label"].as_str().unwrap().to_owned(),
    }
}

fn active_findings(sandbox: &Sandbox, kind: &str) -> Value {
    sandbox.json_data(&["finding", "list", "--type", kind])["items"].clone()
}

fn recompute_findings(sandbox: &Sandbox, all: bool) -> Value {
    let mut args = vec!["finding", "run"];
    if all {
        args.push("--all");
    }
    let run = sandbox.json_data(&args);
    assert_eq!(run["caught_up"], true, "{run}");
    run
}

fn hit_judge_answer() -> ModelFixtureResponse {
    let body = r#"{"choices":[{"delta":{"content":"{\"j\":\"t\"}"},"finish_reason":"stop"}]}"#;
    ModelFixtureResponse::Raw(
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n\
             data: {body}\n\ndata: [DONE]\n\n"
        )
        .into_bytes(),
    )
}

fn active_high_findings(sandbox: &Sandbox, document: &str) -> Vec<(String, String, String)> {
    let list = sandbox.json_data(&["finding", "list", "--doc", document]);
    list["items"]
        .as_array()
        .expect("资料发现列表")
        .iter()
        .filter(|item| item["state"] != "gone")
        .filter(|item| item["severity"] == "high" || item["severity"] == "critical")
        .map(|item| {
            (
                item["id"].as_str().expect("发现 ID").to_owned(),
                item["type"].as_str().expect("发现类型").to_owned(),
                item["severity"].as_str().expect("发现严重度").to_owned(),
            )
        })
        .collect()
}

fn assert_corpus_review_state(
    sandbox: &Sandbox,
    document: &str,
    account_ids: &[String],
    confirmed: bool,
    baseline_high: &[(String, String, String)],
) {
    let accounts = sandbox.json_data(&["entity", "list", "--doc", document, "--type", "account"]);
    let current_ids = accounts["items"]
        .as_array()
        .expect("账号实体列表")
        .iter()
        .filter_map(|item| item["id"].as_str().map(str::to_owned))
        .collect::<BTreeSet<_>>();
    assert!(!current_ids.is_empty(), "资料中至少保留一个账号实体");
    assert!(
        account_ids.iter().all(|id| current_ids.contains(id)),
        "账号实体不能在复核或重抽后消失：原有 {account_ids:?}，现在 {current_ids:?}"
    );
    if confirmed {
        assert!(account_ids.iter().any(|id| {
            sandbox.json_data(&["entity", "show", id])["entity"]["state"] == "confirmed"
        }));
    }

    let current_high = active_high_findings(sandbox, document);
    assert!(
        baseline_high.len() >= 3,
        "样本应有至少三条严重风险：{baseline_high:?}"
    );
    assert!(
        baseline_high.iter().all(|(id, kind, severity)| {
            current_high
                .iter()
                .any(|(current_id, current_kind, current_severity)| {
                    current_id == id && current_kind == kind && current_severity == severity
                })
        }),
        "复核或重抽不能让严重风险消失或降级：原有 {baseline_high:?}，现在 {current_high:?}"
    );
    assert!(
        current_high.len() <= baseline_high.len(),
        "复核或重抽不能新增高危风险：原有 {baseline_high:?}，现在 {current_high:?}"
    );
}

#[test]
fn grf_002_corpus_near_password_accounts_survive_fake_review_and_reextract() {
    let Some(worker) = std::env::var_os("CLAIRMAP_TEST_PROD_WORKER_EXE") else {
        eprintln!("跳过：没有设置 CLAIRMAP_TEST_PROD_WORKER_EXE");
        return;
    };
    let worker = PathBuf::from(worker);
    let samples = [
        "运维手册/产线环网交换机巡检手册.rst",
        "信息管理部/生产与业务系统账号台账（2026Q3）.xlsx",
    ];
    for sample in samples {
        for confirmed in [false, true] {
            let model = LoopbackModel::start(|_, _| hit_judge_answer());
            let sandbox = Sandbox::with_worker("corpus-near-password", &worker);
            sandbox.init();
            let endpoint = model.base_url();
            sandbox.json_data(&[
                "llm",
                "config-add",
                "judge",
                "--protocol",
                "openai",
                "--base-url",
                &endpoint,
                "--model",
                "fake-4b",
                "--tier",
                "2A",
            ]);
            let source = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../testdata/corpus/manufacturing")
                .join(sample);
            let imported =
                sandbox.json_data(&["import", "--no-ocr", "--until", "graph", &path_arg(&source)]);
            assert_eq!(imported["parse"]["done"], 1, "{sample}");
            let document = imported["items"][0]["document_id"]
                .as_str()
                .expect("资料 ID")
                .to_owned();
            sandbox.json_data(&["llm", "run", "--document", &document, "--task", "hit_judge"]);
            sandbox.json_data(&["extract", "run", "--doc", &document]);
            sandbox.json_data(&["pipeline", "run", "--segment", "graph"]);
            recompute_findings(&sandbox, true);

            let accounts =
                sandbox.json_data(&["entity", "list", "--doc", &document, "--type", "account"]);
            let account_ids = accounts["items"]
                .as_array()
                .expect("账号实体列表")
                .iter()
                .filter_map(|item| item["id"].as_str().map(str::to_owned))
                .collect::<Vec<_>>();
            assert!(!account_ids.is_empty(), "{sample} 应抽出账号");
            let baseline_high = active_high_findings(&sandbox, &document);
            assert_corpus_review_state(&sandbox, &document, &account_ids, false, &baseline_high);
            if confirmed {
                sandbox.json_data(&["entity", "confirm", &account_ids[0]]);
                sandbox.json_data(&["pipeline", "run", "--segment", "graph"]);
                recompute_findings(&sandbox, true);
                assert_corpus_review_state(&sandbox, &document, &account_ids, true, &baseline_high);
            }

            sandbox.json_data(&["extract", "run", "--doc", &document]);
            sandbox.json_data(&["pipeline", "run", "--segment", "graph"]);
            recompute_findings(&sandbox, true);
            assert_corpus_review_state(
                &sandbox,
                &document,
                &account_ids,
                confirmed,
                &baseline_high,
            );

            sandbox.json_data(&[
                "llm",
                "config-add",
                "judge",
                "--replace",
                "--protocol",
                "openai",
                "--base-url",
                &endpoint,
                "--model",
                "fake-4b-revision-2",
                "--tier",
                "2A",
            ]);
            sandbox.json_data(&["extract", "run", "--doc", &document]);
            sandbox.json_data(&["llm", "run", "--document", &document, "--task", "hit_judge"]);
            sandbox.json_data(&["extract", "run", "--doc", &document]);
            sandbox.json_data(&["pipeline", "run", "--segment", "graph"]);
            recompute_findings(&sandbox, true);
            assert_corpus_review_state(
                &sandbox,
                &document,
                &account_ids,
                confirmed,
                &baseline_high,
            );
        }
    }
}

fn import_account(sandbox: &Sandbox, name: &str, user: &str, password: &str) -> String {
    import_scoped_account(sandbox, name, user, password, None)
}

fn import_scoped_account(
    sandbox: &Sandbox,
    name: &str,
    user: &str,
    password: &str,
    host: Option<&str>,
) -> String {
    let path = sandbox.src().join(name);
    // 用不同的正文区分资料，避免文件扩展名进入抽取上下文。
    let label = name
        .strip_suffix(".json")
        .unwrap_or(name)
        .to_ascii_uppercase();
    let mut fixture = serde_json::json!({
        "note": format!("测试样本·虚拟数据 {label}"),
        "username": user,
    });
    if !password.is_empty() {
        fixture["password"] = password.into();
    }
    if let Some(host) = host {
        fixture["host"] = host.into();
    }
    std::fs::write(&path, fixture.to_string()).expect("写虚构账号资料");
    let result = sandbox.json_data(&["import", "--no-ocr", "--until", "graph", &path_arg(&path)]);
    assert_eq!(result["parse"]["done"], 1);
    result["items"][0]["document_id"]
        .as_str()
        .unwrap()
        .to_owned()
}

fn merge_then_split_account(sandbox: &Sandbox, moved: &AccountEvidence, stays: &AccountEvidence) {
    let merge = sandbox.json_data(&["entity", "merge", &moved.id, &stays.id]);
    recompute_findings(sandbox, false);
    let merged = merge["canonical_entity_ids"][0].as_str().unwrap();
    sandbox.json_data(&["entity", "split", merged, "--mention", &moved.mention]);
    recompute_findings(sandbox, false);
}

fn write_current_account(sandbox: &Sandbox, args: &[&str]) -> Value {
    let mut command = args.to_vec();
    command.push("--json");
    let result = sandbox.run(&command);
    if result.code == 0 {
        return result.data();
    }
    let reply = result.envelope();
    assert_eq!(reply["error"]["code"], "ENTITY_ID_SPLIT");
    assert_eq!(
        reply["error"]["advice"]["params"]["can_confirm_current"],
        true
    );
    // 调用者刚用当前证据核对了操作对象，可以显式确认当前一方。
    command.push("--current");
    sandbox.run(&command).success().data()
}

#[test]
fn grf_002_privileged_account_name_follows_its_split_evidence() {
    let Some(sandbox) = production("split-privileged") else {
        return;
    };
    let admin = import_account(&sandbox, "admin.json", "admin", "Fict!4t1r9-zHx8");
    let other = import_account(&sandbox, "operator.json", "operator", "Fict!9j6n2-eQx3");
    let moved = account_in_document(&sandbox, &admin);
    let stays = account_in_document(&sandbox, &other);
    let kind = "privileged_account_exposure";
    let assert_admin = |expected: &AccountEvidence| {
        let current = active_findings(&sandbox, kind);
        assert_eq!(current.as_array().unwrap().len(), 1);
        assert_eq!(current[0]["subkind"], "with_secret");
        assert_eq!(current[0]["subject"]["entity_id"], expected.id);
    };
    recompute_findings(&sandbox, true);
    assert_admin(&moved);
    merge_then_split_account(&sandbox, &moved, &stays);
    let current = account_in_document(&sandbox, &admin);
    assert_ne!(current.id, moved.id);
    assert_admin(&current);
}

#[test]
fn grf_002_weak_password_uses_the_current_account_after_split() {
    let Some(sandbox) = production("split-weak-password") else {
        return;
    };
    let same = "reviewer-77mx";
    let doc = import_account(&sandbox, "same.json", same, same);
    let other = import_account(&sandbox, "different.json", "operator", "Fict!9j6n2-eQx3");
    let moved = account_in_document(&sandbox, &doc);
    let stays = account_in_document(&sandbox, &other);
    let kind = "default_or_weak_password";
    recompute_findings(&sandbox, true);
    let original = active_findings(&sandbox, kind);
    assert_eq!(original.as_array().unwrap().len(), 1);
    assert_eq!(original[0]["subkind"], "equals_account");
    merge_then_split_account(&sandbox, &moved, &stays);
    let current = active_findings(&sandbox, kind);
    assert_eq!(current.as_array().unwrap().len(), 1);
    assert_eq!(original[0]["id"], current[0]["id"]);
    assert_eq!(current[0]["subkind"], "equals_account");
}

fn equals_account_findings(sandbox: &Sandbox) -> usize {
    active_findings(sandbox, "default_or_weak_password")
        .as_array()
        .unwrap()
        .iter()
        .filter(|finding| finding["subkind"] == "equals_account")
        .count()
}

#[test]
fn grf_002_equals_account_uses_every_current_username_in_either_order() {
    for reverse in [false, true] {
        let Some(sandbox) = production("equals-current-usernames") else {
            return;
        };
        // 每份资料的口令只匹配另一边的用户名，第二个口令带规则包中的后缀。
        let fixtures = [
            ("a.json", "fictwillowoperator", "fictsprucereviewer@123"),
            ("b.json", "fictsprucereviewer", "fictwillowoperator"),
        ];
        let order = if reverse { [1, 0] } else { [0, 1] };
        let [left, right] = order.map(|i| {
            let (file, user, password) = fixtures[i];
            let doc = import_account(&sandbox, file, user, password);
            account_in_document(&sandbox, &doc)
        });
        recompute_findings(&sandbox, true);
        assert_eq!(equals_account_findings(&sandbox), 0);
        let merged = sandbox.json_data(&["entity", "merge", &left.id, &right.id]);
        for all in [false, true] {
            recompute_findings(&sandbox, all);
            assert_eq!(
                equals_account_findings(&sandbox),
                2,
                "合并后两个当前用户名都应参与 equals_account"
            );
        }
        let canonical = merged["canonical_entity_ids"][0].as_str().unwrap();
        sandbox.json_data(&["entity", "split", canonical, "--mention", &left.mention]);
        for all in [false, true] {
            recompute_findings(&sandbox, all);
            assert_eq!(
                equals_account_findings(&sandbox),
                0,
                "拆开后只用各自的用户名"
            );
        }
    }
}

#[test]
fn grf_002_example_account_split_preserves_d190_findings() {
    let Some(sandbox) = production("split-example-account") else {
        return;
    };
    let pack = sandbox.src().join("fixture-account-examples.rules.toml");
    std::fs::write(
        &pack,
        r#"
format_version = 1
id = "fixture.account-examples"
name = "虚构示例账号"
version = "1.0.0"
rules = []

[[example_ranges]]
type = "account"
method = "exact"
value = "fict-example-reader@192.0.2.81"
description = "虚构示例用户名"
"#,
    )
    .unwrap();
    sandbox.run(&["rule", "import", &path_arg(&pack)]).success();
    let example = import_scoped_account(
        &sandbox,
        "sample.json",
        "fict-example-reader",
        "xxx",
        Some("192.0.2.81"),
    );
    let ordinary = import_account(&sandbox, "ordinary.json", "fictcurrentreader", "");
    let sample_account = account_in_document(&sandbox, &example);
    let ordinary_account = account_in_document(&sandbox, &ordinary);
    let mentions = sandbox.json_data(&["mention", "list", "--doc", &example, "--mask"]);
    let accounts: Vec<_> = mentions["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|mention| mention["type"] == "account")
        .collect();
    assert_eq!(accounts.len(), 1);
    assert!(
        accounts[0]["flags"]
            .as_array()
            .unwrap()
            .iter()
            .any(|flag| flag == "example")
    );

    recompute_findings(&sandbox, true);
    let before = finding_state(&sandbox);
    let listed = active_findings(&sandbox, "plaintext_credential");
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(listed[0]["example_only"], true);
    assert_eq!(listed[0]["severity"], "medium");
    merge_then_split_account(&sandbox, &sample_account, &ordinary_account);
    assert_eq!(
        finding_state(&sandbox),
        before,
        "只含示例的资料拆开后继续按 D190 判定"
    );
    recompute_findings(&sandbox, true);
    assert_eq!(finding_state(&sandbox), before);
}

#[derive(Debug, PartialEq)]
struct FindingState {
    id: String,
    kind: String,
    subkind: String,
    severity: String,
    state: String,
    confidence: Value,
    evidence: Vec<String>,
}

impl FindingState {
    fn outcome(&self) -> (&str, &str, &str, &str, &str, &Value, usize) {
        (
            &self.id,
            &self.kind,
            &self.subkind,
            &self.severity,
            &self.state,
            &self.confidence,
            self.evidence.len(),
        )
    }
}

fn finding_state(sandbox: &Sandbox) -> Vec<FindingState> {
    let list = sandbox.json_data(&["finding", "list", "--include-gone"]);
    let path = sandbox.tmp().join("finding-state.json");
    sandbox.json_data(&[
        "finding",
        "export",
        "--include-gone",
        "--without-values",
        "--rows",
        "evidence",
        "--format",
        "json",
        "--out",
        &path_arg(&path),
    ]);
    let evidence: Vec<Value> = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    std::fs::remove_file(path).unwrap();
    let mut usable = BTreeMap::<_, Vec<_>>::new();
    for row in &evidence {
        if row["evidence"]["retired"] == false && row["evidence"]["unavailable"] == false {
            let mut reference = row["evidence"]["reference"].clone();
            assert!(reference.is_object());
            reference.sort_all_objects();
            usable
                .entry(row["id"].as_str().unwrap())
                .or_default()
                .push(reference.to_string());
        }
    }
    let mut state = Vec::new();
    for item in list["items"].as_array().unwrap() {
        let id = item["id"].as_str().unwrap();
        let field = |key: &str| item[key].as_str().unwrap().to_owned();
        let mut evidence = usable.remove(id).unwrap_or_default();
        evidence.sort_unstable();
        let confidence = item["confidence"].clone();
        assert!(!confidence.is_null());
        state.push(FindingState {
            id: id.into(),
            kind: field("type"),
            subkind: field("subkind"),
            severity: field("severity"),
            state: field("state"),
            confidence,
            evidence,
        });
    }
    state.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    state
}

#[test]
fn grf_002_grf_008_nested_password_reuse_refreshes_when_support_is_replaced() {
    assert_nested_password_reuse_refreshes(true);
}

#[test]
fn grf_002_grf_008_nested_password_reuse_refreshes_when_support_is_deleted() {
    assert_nested_password_reuse_refreshes(false);
}

fn assert_nested_password_reuse_refreshes(edit: bool) {
    let Some(first) = production("nested-password-support") else {
        return;
    };
    let (sandbox, a, left, right, note) = std::iter::once(first)
        .chain(std::iter::from_fn(|| production("nested-password-support")))
        .take(32)
        .find_map(|sandbox| {
            let text = "测试样本·虚拟数据 A\n账号 fictoperator 主机 192.0.2.81\n";
            let (a, note) = if edit {
                let note = sandbox
                    .run_stdin(&["note", "add", "--text", "-", "--json"], text.as_bytes())
                    .success()
                    .data();
                (note["document_id"].as_str().unwrap().to_owned(), Some(note))
            } else {
                let a = import_scoped_account(
                    &sandbox,
                    "a.json",
                    "fictoperator",
                    "",
                    Some("192.0.2.81"),
                );
                (a, None)
            };
            let b = import_nested_password(&sandbox, "B", "fictreviewer", " ", "192.0.2.50");
            let left = account_in_document(&sandbox, &a);
            let right = account_in_document(&sandbox, &b);
            (left.id < right.id).then_some((sandbox, a, left, right, note))
        })
        .expect("取得预期顺序的账号代表成员");
    // 与 B 使用同一台主机，合并账号后该口令复用应不再满足跨主机条件。
    import_nested_password(&sandbox, "C", "fictoperator", "\n", "192.0.2.50");
    recompute_findings(&sandbox, true);
    let reuse = active_findings(&sandbox, "password_reuse");
    assert_eq!(reuse[0]["subkind"], "cross_account");
    let id = reuse[0]["id"].as_str().unwrap();
    let merged = sandbox.json_data(&["entity", "merge", &left.id, &right.id]);
    assert_eq!(merged["canonical_entity_ids"][0], left.id);
    recompute_findings(&sandbox, true);
    assert_eq!(
        active_findings(&sandbox, "password_reuse"),
        serde_json::json!([])
    );

    if let Some(note) = note {
        let note = note["note_id"].as_str().unwrap();
        let history = sandbox.json_data(&["note", "history", note]);
        let version = history["versions"][0]["version_id"].as_str().unwrap();
        let edited = sandbox
            .run_stdin(
                &[
                    "note",
                    "edit",
                    note,
                    "--base-version",
                    version,
                    "--text",
                    "-",
                    "--no-parse",
                    "--json",
                ],
                "测试样本·虚拟数据 A 改版：本条不再记录任何账号。\n".as_bytes(),
            )
            .success()
            .data();
        // 编辑命令的自动推进有时限。显式完成上游，风险留给下面那次增量来算。
        let upstream = sandbox.json_data(&[
            "pipeline",
            "run",
            "--segment",
            "parse",
            "--segment",
            "extract",
            "--segment",
            "graph",
        ]);
        for segment in ["parse", "extract", "graph"] {
            let row = upstream["segments"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["segment"] == segment)
                .unwrap();
            assert_eq!(row["remaining"], 0, "{row}");
            assert_eq!(row["failed"], 0, "{row}");
        }
        let current = sandbox.json_data(&["doc", "show", edited["document_id"].as_str().unwrap()]);
        assert_eq!(current["parse"]["state"], "current");
    } else {
        sandbox.json_data(&["doc", "delete", &a, "--yes"]);
    }
    let run = recompute_findings(&sandbox, false);
    if edit {
        assert!(
            run["documents"].as_u64().unwrap() > 0,
            "增量要真的算：{run}"
        );
    }
    let incremental = finding_state(&sandbox);
    recompute_findings(&sandbox, true);
    let full = finding_state(&sandbox);
    let expected = full.iter().find(|row| row.id == id).unwrap();
    assert_eq!(expected.state, "new");
    assert_eq!(
        (expected.subkind.as_str(), expected.severity.as_str()),
        if edit {
            ("cross_account", "high")
        } else {
            ("suspected", "medium")
        }
    );
    assert_eq!(incremental, full, "账号支持变化后，增量与全量须一致");
}

#[test]
fn grf_002_grf_008_nested_password_reuse_keeps_distinct_hosts_after_account_merge() {
    let Some(sandbox) = production("nested-password-distinct-hosts") else {
        return;
    };
    let a = import_nested_password(&sandbox, "A", "fictoperator", " ", "192.0.2.50");
    let b = import_nested_password(&sandbox, "B", "fictreviewer", " ", "192.0.2.51");
    let a_account = account_in_document(&sandbox, &a);
    let b_account = account_in_document(&sandbox, &b);

    recompute_findings(&sandbox, true);
    let reuse = active_findings(&sandbox, "password_reuse");
    assert_eq!(reuse.as_array().unwrap().len(), 1);
    assert_eq!(reuse[0]["subkind"], "cross_account");
    assert_eq!(reuse[0]["severity"], "high");

    let (left, right) = if a_account.id < b_account.id {
        (a_account, b_account)
    } else {
        (b_account, a_account)
    };
    let merged = sandbox.json_data(&["entity", "merge", &left.id, &right.id]);
    assert_eq!(merged["canonical_entity_ids"][0], left.id);
    recompute_findings(&sandbox, true);
    let reuse = active_findings(&sandbox, "password_reuse");
    assert_eq!(reuse.as_array().unwrap().len(), 1);
    assert_eq!(reuse[0]["subkind"], "cross_account");
    assert_eq!(reuse[0]["severity"], "high");

    sandbox.json_data(&["doc", "delete", &a, "--yes"]);
    recompute_findings(&sandbox, false);
    let incremental = finding_state(&sandbox);
    recompute_findings(&sandbox, true);
    assert_eq!(incremental, finding_state(&sandbox));
}

fn import_nested_password(
    sandbox: &Sandbox,
    side: &str,
    user: &str,
    separator: &str,
    host: &str,
) -> String {
    let path = sandbox.src().join(format!("{side}.txt"));
    let body = format!(
        "测试样本·虚拟数据 {side}\n账号 {user}{separator}缓存 redis://:Fict!Nest-73nZq@{host}:6379/0\n"
    );
    std::fs::write(&path, body).unwrap();
    let result = sandbox.json_data(&["import", "--no-ocr", "--until", "graph", &path_arg(&path)]);
    assert_eq!(result["parse"]["done"], 1);
    result["items"][0]["document_id"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn grf_002_grf_008_account_risk_agrees_after_reparsing_the_last_document() {
    assert_account_risk_agrees_after_reparsing(&[4]);
}

#[test]
fn slow_ci_grf_002_grf_008_account_risk_agrees_after_reparsing_each_document_subset() {
    assert_account_risk_agrees_after_reparsing(&[4, 1, 2, 3, 5, 6, 7]);
}

fn assert_account_risk_agrees_after_reparsing(subsets: &[u8]) {
    for (case, a_name, b_name, c_name, c_host, password, split) in [
        (
            "same",
            "fictoperator",
            "fictoperator",
            "fictoperator",
            Some("192.0.2.82"),
            "Fict-Only-73nZ!",
            false,
        ),
        (
            "case",
            "FictOperator",
            "fictoperator",
            "fictoperator",
            None,
            "Fict-Only-73nZ!",
            false,
        ),
        (
            "weak",
            "auditmarker",
            "fictoperator",
            "fictoperator",
            None,
            "auditmarker",
            false,
        ),
        (
            "false",
            "fictoperator",
            "fictops",
            "fictoperator",
            None,
            "Fict-Only-73nZ!",
            false,
        ),
        (
            "split",
            "admin",
            "fictoperator",
            "fictviewer",
            Some("192.0.2.82"),
            "Fict-Only-73nZ!",
            true,
        ),
    ] {
        // 复现的代表成员须是带已知作用域的 A。实体 ID 按项目隔离。
        let Some(first) = production(case) else {
            return;
        };
        let (sandbox, a, b, left, right) = std::iter::once(first)
            .chain(std::iter::from_fn(|| production(case)))
            .take(32)
            .find_map(|sandbox| {
                let a = import_scoped_account(
                    &sandbox,
                    "a.json",
                    a_name,
                    "Fict-Other-41kT!",
                    Some("192.0.2.81"),
                );
                let b = import_account(&sandbox, "b.json", b_name, password);
                let left = account_in_document(&sandbox, &a);
                let right = account_in_document(&sandbox, &b);
                (left.id < right.id).then_some((sandbox, a, b, left, right))
            })
            .unwrap_or_else(|| panic!("未取得样例 {case} 的代表成员顺序"));
        let merge = sandbox.json_data(&["entity", "merge", &left.id, &right.id]);
        assert_eq!(merge["canonical_entity_ids"][0], left.id);
        recompute_findings(&sandbox, false);
        let c = import_scoped_account(&sandbox, "c.json", c_name, password, c_host);
        if split {
            write_current_account(
                &sandbox,
                &["entity", "split", &left.id, "--mention", &left.mention],
            );
            let current = account_in_document(&sandbox, &a);
            let third = account_in_document(&sandbox, &c);
            write_current_account(&sandbox, &["entity", "merge", &current.id, &third.id]);
        }
        recompute_findings(&sandbox, true);
        let expected = finding_state(&sandbox);
        let reuse = active_findings(&sandbox, "password_reuse");
        match case {
            "false" => assert_eq!(reuse.as_array().unwrap().len(), 0),
            "same" | "case" | "weak" => assert_eq!(reuse[0]["subkind"], "cross_account"),
            _ => {}
        }
        if case == "weak" {
            let weak = active_findings(&sandbox, "default_or_weak_password");
            assert_eq!(weak[0]["subkind"], "equals_account");
            assert_eq!(weak[0]["severity"], "high");
        }
        for &mask in subsets {
            for (i, doc) in [&a, &b, &c].into_iter().enumerate() {
                if mask & (1 << i) != 0 {
                    let result = sandbox.json_data(&[
                        "doc",
                        "reparse",
                        doc,
                        "--until",
                        "graph",
                        "--invalidate-registered",
                    ]);
                    assert_eq!(result["done"], 1);
                }
            }
            recompute_findings(&sandbox, false);
            let incremental = finding_state(&sandbox);
            recompute_findings(&sandbox, true);
            assert_eq!(
                incremental,
                finding_state(&sandbox),
                "{case}，重解析子集 {mask:03b}"
            );
            assert!(
                incremental
                    .iter()
                    .map(FindingState::outcome)
                    .eq(expected.iter().map(FindingState::outcome)),
                "{case}，重解析前后判定应一致"
            );
        }
    }
}

#[test]
fn grf_002_grf_008_account_risk_keeps_privilege_in_a_partition_with_multiple_names() {
    for split_first in [true, false] {
        let Some(sandbox) = production("split-privileged-third") else {
            return;
        };
        let a = import_account(&sandbox, "a.json", "admin", "Fict-Only-73nZ!");
        let b = import_account(&sandbox, "b.json", "fictuser", "Fict-Only-73nZ!");
        let c = import_scoped_account(
            &sandbox,
            "c.json",
            "fictviewer",
            "Fict-Other-41kT!",
            Some("192.0.2.44"),
        );
        let [left, right, third] = [&a, &b, &c].map(|doc| account_in_document(&sandbox, doc));
        let assert_privilege = || {
            let current = account_in_document(&sandbox, &a);
            let list = active_findings(&sandbox, "privileged_account_exposure");
            assert_eq!(
                list.as_array().unwrap().len(),
                1,
                "高权限当前证据应保留发现"
            );
            assert_eq!(list[0]["subkind"], "with_secret");
            assert_eq!(list[0]["severity"], "high");
            assert_eq!(list[0]["subject"]["entity_id"], current.id);
        };
        recompute_findings(&sandbox, true);
        assert_privilege();
        sandbox.json_data(&["entity", "merge", &left.id, &right.id]);
        if split_first {
            let merged = account_in_document(&sandbox, &a);
            write_current_account(
                &sandbox,
                &["entity", "split", &merged.id, "--mention", &left.mention],
            );
            recompute_findings(&sandbox, false);
            assert_privilege();
        }
        let partition = account_in_document(&sandbox, &a);
        write_current_account(&sandbox, &["entity", "merge", &partition.id, &third.id]);
        for all in [false, true] {
            recompute_findings(&sandbox, all);
            assert_privilege();
        }

        if split_first {
            continue;
        }
        let current = account_in_document(&sandbox, &a);
        write_current_account(
            &sandbox,
            &[
                "entity",
                "split",
                &current.id,
                "--mention",
                &left.mention,
                "--mention",
                &third.mention,
            ],
        );
        for all in [false, true] {
            recompute_findings(&sandbox, all);
            assert_privilege();
        }
    }
}

#[test]
fn grf_002_grf_008_reuse_returns_after_splitting_either_account_twice() {
    let root =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/risk-samples/password_reuse");
    let paths = ["positive-0-a.json", "positive-0-b.json"].map(|name| root.join(name));
    for split_representative in [false, true] {
        let Some(sandbox) = production("split-reuse") else {
            return;
        };
        // 两组反转导入和合并次序。按实际代表成员选择搬移方向。
        let mut order = [&paths[0], &paths[1]];
        if split_representative {
            order.reverse();
        }
        let documents = order.map(|path| {
            let result =
                sandbox.json_data(&["import", "--no-ocr", "--until", "graph", &path_arg(path)]);
            assert_eq!(result["parse"]["done"], 1);
            result["items"][0]["document_id"]
                .as_str()
                .unwrap()
                .to_owned()
        });
        let accounts = documents
            .each_ref()
            .map(|doc| account_in_document(&sandbox, doc));
        recompute_findings(&sandbox, true);
        let kind = "password_reuse";
        let initial = active_findings(&sandbox, kind);
        assert_eq!(initial.as_array().unwrap().len(), 1);
        assert_eq!(initial[0]["subkind"], "cross_account");
        let finding_id = initial[0]["id"].as_str().unwrap();
        let mut endpoints = [&accounts[0].id, &accounts[1].id];
        let mut fresh_id;
        let mut moved = 0;
        for round in 0..2 {
            let merge =
                write_current_account(&sandbox, &["entity", "merge", endpoints[0], endpoints[1]]);
            let merged = merge["canonical_entity_ids"][0].as_str().unwrap();
            recompute_findings(&sandbox, false);
            assert_eq!(active_findings(&sandbox, kind).as_array().unwrap().len(), 0);
            let gone = sandbox.json_data(&["finding", "show", finding_id]);
            assert_eq!(gone["finding"]["state"], "gone");
            assert_eq!(
                gone["evidence"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|e| e["retired"] == true)
                    .count(),
                6
            );

            if round == 0 {
                let representative = accounts.iter().position(|a| a.id == merged).unwrap();
                moved = if split_representative {
                    representative
                } else {
                    1 - representative
                };
            }
            let receipt = write_current_account(
                &sandbox,
                &[
                    "entity",
                    "split",
                    merged,
                    "--mention",
                    &accounts[moved].mention,
                ],
            );
            fresh_id = receipt["canonical_entity_ids"]
                .as_array()
                .unwrap()
                .iter()
                .find_map(|id| id.as_str().filter(|id| *id != merged))
                .unwrap()
                .to_owned();
            endpoints = [&accounts[1 - moved].id, &fresh_id];
            for all in [false, true] {
                recompute_findings(&sandbox, all);
                let current = active_findings(&sandbox, kind);
                assert_eq!(
                    current.as_array().unwrap().len(),
                    1,
                    "第 {} 轮拆分后应恢复口令复用",
                    round + 1
                );
                assert_eq!(current[0]["id"], finding_id);
                let show = sandbox.json_data(&["finding", "show", finding_id]);
                assert_eq!(
                    show["evidence"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|e| e["retired"] == false && e["unavailable"] == false)
                        .count(),
                    6
                );
                let impact = show["impact"].as_array().unwrap();
                assert_eq!(
                    impact
                        .iter()
                        .filter(|item| item["reference"]["role"] == "account")
                        .count(),
                    2
                );
                for (i, doc) in documents.iter().enumerate() {
                    let current = account_in_document(&sandbox, doc);
                    assert!(
                        impact
                            .iter()
                            .any(|item| item["reference"]["id"] == current.id
                                && item["label"] == accounts[i].label)
                    );
                }
            }
        }
    }
}

#[test]
fn grf_008_plt_019_pipeline_refreshes_findings_after_entity_reject_and_reparse() {
    let Some(sandbox) = production("findings-reject") else {
        return;
    };
    let rejected_doc = import_note(&sandbox, "reject.json", "Fict!9v4p2-kNgt8");
    let retained_doc = import_note(&sandbox, "keep.json", "Fict!7k3m6-rPdw2");
    assert_eq!(sandbox.json_data(&["pipeline", "run"])["caught_up"], true);

    let finding_id = |doc: &str| {
        let reply = sandbox.json_data(&[
            "finding",
            "list",
            "--doc",
            doc,
            "--type",
            "plaintext_credential",
        ]);
        let findings = reply["items"].as_array().unwrap();
        assert_eq!(findings.len(), 1);
        findings[0]["id"].as_str().unwrap().to_owned()
    };
    let rejected_finding = finding_id(&rejected_doc);
    let retained_finding = finding_id(&retained_doc);
    let entities = sandbox.json_data(&[
        "entity",
        "list",
        "--doc",
        &rejected_doc,
        "--type",
        "credential",
    ]);
    let items = entities["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    let entity = items[0]["id"].as_str().unwrap();
    let decision = sandbox.json_data(&["entity", "reject", entity]);
    assert_eq!(decision["operation"], "reject");

    let assert_current = || {
        let visible = sandbox.json_data(&["finding", "list", "--type", "plaintext_credential"]);
        let findings = visible["items"].as_array().unwrap();
        assert_eq!(findings.len(), 1, "普通流水线应撤下驳回实体对应的发现");
        assert_eq!(findings[0]["id"], retained_finding);
        assert_eq!(visible["coverage"]["risk"], "current");
        let detail = sandbox.json_data(&["finding", "show", &rejected_finding]);
        assert_eq!(detail["finding"]["state"], "gone");
    };

    let run = sandbox.json_data(&["pipeline", "run"]);
    assert_current();
    assert_eq!(run["caught_up"], true);

    let reparse = sandbox.json_data(&[
        "doc",
        "reparse",
        &rejected_doc,
        "--until",
        "graph",
        "--invalidate-registered",
    ]);
    assert_eq!(reparse["done"], 1);
    let run = sandbox.json_data(&["pipeline", "run"]);
    assert_current();
    assert_eq!(run["caught_up"], true);
    let current = sandbox.json_data(&["entity", "show", entity]);
    assert_eq!(current["entity"]["state"], "rejected");
}

#[test]
fn grf_002_rpt_001_example_findings_can_be_listed_filtered_and_exported() {
    let Some(sandbox) = production("finding-example") else {
        return;
    };
    let example_document = import_note(&sandbox, "example.json", "xxx");
    import_note(&sandbox, "normal.json", "Fict!9v4p2-kNgt8");
    assert_eq!(
        sandbox.json_data(&["finding", "run", "--all"])["caught_up"],
        true
    );

    let list = |examples: &[&str]| {
        let mut args = vec!["finding", "list", "--type", "plaintext_credential"];
        args.extend(examples);
        sandbox.json_data(&args)["items"]
            .as_array()
            .unwrap()
            .clone()
    };
    assert_eq!(list(&[]).len(), 2);
    let examples = list(&["--examples", "only"]);
    assert_eq!(examples.len(), 1);
    assert_eq!(examples[0]["example_only"], true);
    assert_eq!(examples[0]["severity"], "medium");
    assert_eq!(examples[0]["band"], "low");
    let normal = list(&["--examples", "exclude"]);
    assert_eq!(normal.len(), 1);
    assert_eq!(normal[0]["example_only"], false);
    assert_eq!(normal[0]["severity"], "high");

    let id = examples[0]["id"].as_str().unwrap();
    let show = sandbox.json_data(&["finding", "show", id]);
    assert_eq!(
        show["finding"]["severity_details"]["factors"][0]["factor"],
        "example_value"
    );
    assert_eq!(
        show["finding"]["confidence_details"]["signals"],
        serde_json::json!([])
    );
    assert!(
        sandbox
            .run(&["finding", "show", id])
            .success()
            .stdout
            .contains("示例值")
    );
    let marks = sandbox.json_data(&["finding", "marks", "--doc", &example_document]);
    assert_eq!(marks["items"][0]["highest"], "medium");

    for (format, mode, name) in [
        ("json", "only", "examples.json"),
        ("csv", "exclude", "normal.csv"),
    ] {
        let path = sandbox.root().join(name);
        let export = sandbox.json_data(&[
            "finding",
            "export",
            "--format",
            format,
            "--examples",
            mode,
            "--type",
            "plaintext_credential",
            "--without-values",
            "--out",
            &path_arg(&path),
        ]);
        assert_eq!(export["items"], 1);
        let output = std::fs::read_to_string(path).unwrap();
        if format == "json" {
            let rows: Value = serde_json::from_str(&output).unwrap();
            assert_eq!(rows[0]["example_only"], true);
            assert!(rows[0].get("value").is_none());
        } else {
            assert!(
                output
                    .lines()
                    .next()
                    .unwrap()
                    .split(',')
                    .any(|name| name == "\"example_only\"")
            );
            assert!(output.lines().nth(1).unwrap().contains(",\"false\","));
        }
    }
}

#[test]
fn grf_008_finding_run_is_not_caught_up_while_an_edited_note_is_queued() {
    let Some(sandbox) = production("finding-note-queued") else {
        return;
    };
    let text = "测试样本·虚拟数据 甲\n账号 fictoperator 主机 192.0.2.81\n";
    let note = sandbox
        .run_stdin(&["note", "add", "--text", "-", "--json"], text.as_bytes())
        .success()
        .data();
    let note = note["note_id"].as_str().unwrap();
    sandbox.json_data(&["pipeline", "run"]);
    let run = recompute_findings(&sandbox, false);
    assert!(run.get("unfinished").is_none(), "{run}");

    let history = sandbox.json_data(&["note", "history", note]);
    let version = history["versions"][0]["version_id"].as_str().unwrap();
    // 不解析：新版本一直排着，不看机器快慢。
    sandbox
        .run_stdin(
            &[
                "note",
                "edit",
                note,
                "--base-version",
                version,
                "--text",
                "-",
                "--no-parse",
                "--json",
            ],
            "测试样本·虚拟数据 甲 改版。\n".as_bytes(),
        )
        .success();
    let run = sandbox.json_data(&["finding", "run"]);
    assert_eq!(run["caught_up"], false, "{run}");
    assert_eq!(run["unfinished"], 1, "{run}");

    sandbox.json_data(&["pipeline", "run"]);
    let run = recompute_findings(&sandbox, false);
    assert!(run.get("unfinished").is_none(), "{run}");
}

#[test]
fn grf_008_plt_019_pipeline_retires_finding_after_editing_note() {
    let Some(sandbox) = production("finding-note-edit") else {
        return;
    };
    let note = sandbox
        .run_stdin(
            &["note", "add", "--text", "-", "--no-parse", "--json"],
            b"username=fixture-reader\npassword=Fict!9v4p2-kNgt8",
        )
        .success()
        .data();
    let note_id = note["note_id"].as_str().unwrap();
    sandbox.json_data(&["pipeline", "run"]);
    let find = || sandbox.json_data(&["finding", "list", "--type", "plaintext_credential"]);
    let before = find();
    assert_eq!(before["items"].as_array().unwrap().len(), 1);
    let finding_id = before["items"][0]["id"].as_str().unwrap();

    let history = sandbox.json_data(&["note", "history", note_id]);
    let version = history["versions"][0]["version_id"].as_str().unwrap();
    let edit = sandbox
        .run_stdin(
            &[
                "note",
                "edit",
                note_id,
                "--base-version",
                version,
                "--text",
                "-",
                "--no-parse",
                "--json",
            ],
            "虚构运维记录，资料已更新。".as_bytes(),
        )
        .success()
        .data();
    assert_ne!(edit["current_version_id"], version);
    sandbox.json_data(&["pipeline", "run"]);

    assert_eq!(
        sandbox.json_data(&["finding", "show", finding_id])["finding"]["state"],
        "gone"
    );
    assert!(find()["items"].as_array().unwrap().is_empty());
}

// REQ: RPT-002
#[test]
fn grf_007_grf_008_decision_recurrence_incremental_and_atomic_export() {
    let Some(sandbox) = production("findings-lifecycle") else {
        return;
    };
    let value = "Fict!9v4p2-kNgt8";
    let first = import_note(&sandbox, "first.json", value);
    sandbox.json_data(&["finding", "run", "--all"]);
    let list = sandbox.json_data(&["finding", "list", "--type", "plaintext_credential"]);
    let id = list["items"][0]["id"].as_str().expect("明文凭据发现");
    let absent = "fnd_0123456789abcdef0123456789abcdef";
    let rejected = sandbox.run(&[
        "finding", "decide", id, absent, "--as", "fixed", "--reason", "rotated", "--json",
    ]);
    assert_eq!(rejected.error_code(), "NOT_FOUND");
    let show = sandbox.json_data(&["finding", "show", id]);
    assert_eq!(show["decisions"].as_array().map(Vec::len), Some(0));

    let fixed = sandbox.json_data(&[
        "finding",
        "decide",
        id,
        "--as",
        "fixed",
        "--reason",
        "rotated",
        "--note",
        "虚构备注",
    ]);
    assert_eq!(fixed["items"][0]["state"], "fixed");
    assert!(!fixed.to_string().contains("虚构备注"));
    assert_eq!(
        sandbox.json_data(&["finding", "run", "--all"])["findings_changed"],
        0
    );
    assert_eq!(
        sandbox.json_data(&["finding", "show", id])["finding"]["state"],
        "fixed"
    );

    // 中断后上游又发布一份资料，续跑要重新核对计划的图谱代次。
    let interrupted = sandbox
        .engine()
        .with_interrupt(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
            true,
        )))
        .run_command("finding.run", serde_json::json!({"all":true}))
        .unwrap();
    assert_eq!(interrupted.data["interrupted"], true);
    assert_eq!(interrupted.data["pending"], 1);
    let second = import_note(&sandbox, "second.json", value);
    assert_ne!(first, second);
    let resumed = sandbox.json_data(&["finding", "run"]);
    assert_eq!(resumed["caught_up"], true);
    assert_eq!(resumed["documents"], 2);
    let recurred = sandbox.json_data(&["finding", "show", id, "--limit", "1"]);
    assert_eq!(recurred["finding"]["state"], "recurred");
    assert_eq!(recurred["finding"]["new_evidence_since_decision"], 1);
    assert_eq!(recurred["decisions"].as_array().map(Vec::len), Some(1));
    let cursor = recurred["next_cursor"].as_str().expect("证据次页游标");
    let other = sandbox.json_data(&["finding", "show", id, "--cursor", cursor, "--limit", "1"]);
    assert_ne!(
        recurred["evidence"][0]["reference"]["document_id"],
        other["evidence"][0]["reference"]["document_id"]
    );
    assert_eq!(
        sandbox.json_data(&["finding", "marks", "--doc", &second])["items"][0]["highest"],
        "high"
    );
    let stats = sandbox.json_data(&["finding", "stats", "--doc", &second]);
    assert!(!stats["by_type"].as_array().unwrap().is_empty());

    let out = path_arg(&sandbox.root().join("findings.json"));
    let args = [
        "finding",
        "export",
        "--type",
        "plaintext_credential",
        "--format",
        "json",
        "--rows",
        "evidence",
        "--without-values",
        "--out",
        &out,
    ];
    let exported = sandbox.json_data(&args);
    assert_eq!(exported["items"], 2);
    let bytes = std::fs::read(&out).expect("导出文件");
    let rows: Value = serde_json::from_slice(&bytes).expect("证据行");
    assert!(
        rows.as_array()
            .unwrap()
            .iter()
            .all(|row| row.get("value").is_none())
    );
    let repeated = sandbox.run(&[&args[..], &["--json"]].concat());
    assert_eq!(repeated.error_code(), "CONFLICT");
    assert_eq!(std::fs::read(&out).unwrap(), bytes);

    for name in ["fourth.json", "third.json"] {
        import_note(&sandbox, name, value);
        let run = sandbox.json_data(&["pipeline", "run", "--segment", "risk"]);
        let risk = run["segments"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["segment"] == "risk")
            .unwrap();
        assert_eq!(risk["processed"], 1);
        assert_eq!(risk["remaining"], 0);
    }
    let export_all = |name| {
        let path = path_arg(&sandbox.root().join(name));
        sandbox.json_data(&[
            "finding",
            "export",
            "--format",
            "json",
            "--rows",
            "evidence",
            "--without-values",
            "--out",
            &path,
        ]);
        std::fs::read(path).unwrap()
    };
    let incremental = export_all("incremental.json");
    let full = sandbox.json_data(&["finding", "run", "--all"]);
    assert_eq!(full["findings_new"], 0);
    assert_eq!(full["findings_changed"], 0);
    assert_eq!(full["findings_gone"], 0);
    assert_eq!(incremental, export_all("full.json"));

    let log = sandbox.json_data(&["log", "query", "--action", "finding_decision"]);
    assert!(!log.to_string().contains("虚构备注"));
}
