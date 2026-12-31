//! 导入后接着解析与 `parse run` 的黑盒测试：真实的 `clairmap` 加真实的沙箱 worker（ING-001、SBX-001）。
//!
//! 别的黑盒测试运行的 `clairmap` 旁边没有 worker，解析在准备阶段就因为起不来 worker 而结束，消费循环根本不跑；切片 5 第四轮
//! 引入的卡死（队列里有任务时，估算在读快照里再开读快照，读连接的锁不可重入，同一线程自锁）因此没有被任何测试抓住。这里把
//! `clairmap` 与生产构建的 worker 复制成沙盒里的一份安装（`common::Sandbox::with_worker`），导入一个小文件，要求命令在限定时间内
//! 返回、文件真的解析完成。
//!
//! 需要环境变量 `CLAIRMAP_TEST_PROD_WORKER_EXE` 指向生产构建的 `clairmap-worker`（`cargo xtask ci` 会设）；没设时打印一行并跳过。

mod common;

use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use common::{Sandbox, path_arg, write_file};
use serde_json::Value;

/// 生产构建的 worker（`cargo build -p clairmap-worker` 的产物）的路径。
const PROD_WORKER_ENV: &str = "CLAIRMAP_TEST_PROD_WORKER_EXE";

/// 单个命令的时限：一个小文件的解析在任何平台上都是秒级（含 worker 启动与沙箱自检）；卡住的命令到时被杀、测试失败。
const LIMIT: Duration = Duration::from_secs(120);

fn prod_worker() -> Option<PathBuf> {
    let path = std::env::var_os(PROD_WORKER_ENV)
        .map(PathBuf::from)
        .filter(|path| path.is_file());
    if path.is_none() {
        eprintln!("跳过：没有设置 {PROD_WORKER_ENV}（生产构建的 clairmap-worker 可执行文件）");
    }
    path
}

fn count(summary: &Value, key: &str) -> u64 {
    summary[key]
        .as_u64()
        .unwrap_or_else(|| panic!("parse.{key} 应是整数：{summary}"))
}

/// 某个状态的任务数（`parse status` 的 `tasks`；没列出为 0）。
fn tasks_in(status: &Value, state: &str) -> u64 {
    status["tasks"]
        .as_array()
        .expect("tasks 是数组")
        .iter()
        .find(|entry| entry["state"] == state)
        .and_then(|entry| entry["count"].as_u64())
        .unwrap_or(0)
}

#[test]
fn ing_001_import_and_parse_run_with_a_real_worker_return_in_time_and_parse_the_file() {
    // REQ: SBX-001
    let Some(worker) = prod_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("parse-hang", &worker);
    sandbox.init();

    // 1. `import` 接着解析（队列里有任务）：要在时限内返回，结果数据带解析的结果，文件解析完成。
    let first = write_file(&sandbox.src(), "第一份.txt", "第一行\n第二行\n".as_bytes());
    let imported = sandbox
        .run_within(&["import", &path_arg(&first), "--json"], LIMIT)
        .success()
        .data();
    let parse = &imported["parse"];
    assert!(parse.is_object(), "import 的结果数据应带 parse：{imported}");
    assert_eq!(
        (
            count(parse, "taken"),
            count(parse, "done"),
            count(parse, "failed")
        ),
        (1, 1, 0),
        "import 接着解析了这一个文件：{parse}"
    );

    // 2. `parse run` 消费 `--no-parse` 导入时排下的任务：同样要在时限内返回并解析完成。
    let second = write_file(&sandbox.src(), "第二份.txt", "另一份资料\n".as_bytes());
    let queued = sandbox
        .run_within(
            &["import", &path_arg(&second), "--no-parse", "--json"],
            LIMIT,
        )
        .success()
        .data();
    assert!(queued["parse"].is_null(), "--no-parse 不解析：{queued}");
    let run = sandbox
        .run_within(&["parse", "run", "--json"], LIMIT)
        .success()
        .data();
    assert_eq!(
        (
            count(&run, "taken"),
            count(&run, "done"),
            count(&run, "failed")
        ),
        (1, 1, 0),
        "parse run 解析了排着的那一个文件：{run}"
    );

    // 队列清空：两份都是 done，没有排着、在跑或失败的。
    let status = sandbox
        .run_within(&["parse", "status", "--json"], LIMIT)
        .success()
        .data();
    assert_eq!(tasks_in(&status, "done"), 2, "{status}");
    for state in ["queued", "running", "failed", "held"] {
        assert_eq!(tasks_in(&status, state), 0, "{state}：{status}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn sbx_003_landlock_trial_parse_attempt_and_notice_agree() {
    let Some(worker) = prod_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("landlock-parse", &worker);
    sandbox.init();
    let doctor = sandbox.run_within(&["doctor", "--json"], LIMIT).data();
    let assessment = &doctor["sandbox"];
    if assessment["linux"]["landlock_abi"] == 0 {
        eprintln!("跳过：当前 Linux 环境没有 Landlock");
        return;
    }
    assert!(
        assessment["linux"]["landlock_abi"].is_u64(),
        "doctor 应报告 Landlock ABI"
    );
    assert_eq!(assessment["basis"], "trial");
    assert_eq!(assessment["trial"]["level"], "L2");
    let file = write_file(&sandbox.src(), "沙箱验证.txt", b"Landlock test document\n");
    sandbox.import_ok(&[&file], &["--no-parse"]);

    let output = sandbox
        .run_within(&["parse", "run", "--json"], LIMIT)
        .success();
    let run = output.data();
    assert_eq!(run["sandbox_level"], assessment["trial"]["level"]);
    assert_eq!(run["degraded"], false);
    assert_eq!(
        (
            count(&run, "taken"),
            count(&run, "done"),
            count(&run, "failed")
        ),
        (1, 1, 0)
    );
    assert!(
        !output.stderr.contains("本次解析的沙箱等级"),
        "L2 不应显示沙箱降级提示"
    );
    let listed = sandbox.json_data(&["doc", "list"]);
    let document = listed["documents"][0]["document_id"]
        .as_str()
        .expect("文档 ID");
    let shown = sandbox.json_data(&["doc", "show", document]);
    let attempt = &shown["chain"]["attempts"][0];
    assert_eq!(attempt["stage"], "parse");
    assert_eq!(attempt["result"], "done");
    assert_eq!(attempt["sandbox_level"], run["sandbox_level"]);
}

#[test]
fn slow_ci_nfr_005_killed_parse_run_requeues_and_records_one_failure() {
    let Some(worker) = prod_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("parse-kill", &worker);
    sandbox.init();
    sandbox
        .run(&["config", "set", "sandbox.workers", "1"])
        .success();
    // 留出足够长的消费窗口，看到已领取的任务再强杀。
    let root = sandbox.src();
    let text = "Synthetic content for the parse recovery test.\n".repeat(2000);
    let documents = 96;
    for index in 0..documents {
        let body = format!("Document {index}\n{text}");
        write_file(&root, &format!("{index:03}.txt"), body.as_bytes());
    }
    sandbox.import_ok(&[&root], &["--no-parse"]);
    let mut child = sandbox.spawn_detached(&["parse", "run", "--json"]);
    let until = Instant::now() + LIMIT;
    let running = loop {
        let status = sandbox.run_within(&["parse", "status", "--json"], LIMIT);
        if status.code == 0 && tasks_in(&status.data(), "running") > 0 {
            break true;
        }
        if child.try_wait().expect("查看解析进程").is_some() || Instant::now() >= until {
            break false;
        }
        thread::sleep(Duration::from_millis(30));
    };
    child.kill().expect("强杀解析进程");
    assert!(!child.wait().expect("等待解析进程退出").success());
    assert!(running, "强杀前应观察到实际领取的解析任务");

    let mut interrupted = 0;
    let status = sandbox.json_data(&["parse", "status"]);
    assert_eq!(tasks_in(&status, "running"), 0);
    assert!(tasks_in(&status, "queued") > 0);
    assert_eq!(
        tasks_in(&status, "queued") + tasks_in(&status, "done"),
        documents
    );
    let listed = sandbox.json_data(&["doc", "list", "--limit", "1000"]);
    for document in listed["documents"].as_array().expect("文档清单") {
        let id = document["document_id"].as_str().expect("文档 ID");
        let shown = sandbox.json_data(&["doc", "show", id]);
        let attempts = shown["chain"]["attempts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|attempt| attempt["stage"] == "parse" && attempt["result"] == "interrupted")
            .count();
        if attempts > 0 {
            assert_eq!(document["parse_status"], "pending");
            interrupted += attempts;
        }
    }
    assert!(interrupted > 0, "处理链应保留被打断的尝试");

    let audit_args = ["log", "query", "--action", "parse"];
    let audit = sandbox.json_data(&audit_args);
    let events = audit["events"].as_array().expect("解析审计事件");
    let begin = events
        .iter()
        .find(|event| event["detail"]["phase"] == "begin")
        .expect("解析开始事件");
    let op_id = begin["detail"]["op_id"].as_str().expect("操作 ID");
    let assert_recovered_once = |audit: &Value| {
        let events = audit["events"].as_array().expect("解析审计事件");
        let matching: Vec<_> = events
            .iter()
            .filter(|event| event["detail"]["op_id"] == op_id)
            .collect();
        assert_eq!(matching.len(), 2, "同一次运行应只有开始和失败两条事件");
        let failure = matching
            .iter()
            .find(|event| event["outcome"] == "failure")
            .expect("补记的失败事件");
        assert_eq!(failure["detail"]["error_class"], "interrupted");
        assert_eq!(failure["detail"]["reason_interrupted"], interrupted);
    };
    assert_recovered_once(&audit);
    sandbox.json_data(&["parse", "status"]);
    assert_recovered_once(&sandbox.json_data(&audit_args));
}

/// 质量标记里有没有某一项（`doc show` 的 `parse.quality`）。
fn has_flag(detail: &Value, flag: &str) -> bool {
    detail["parse"]["quality"]
        .as_array()
        .is_some_and(|flags| flags.iter().any(|item| item == flag))
}

/// `import --no-ocr` 之后 `parse run --ocr-pending` 补做 OCR（PRS-009，ADR-0037 D77 第 2 点）：真实的 `clairmap` 加真实的
/// `image` 种类 worker。设了 `CLAIRMAP_OCR_MODELS`（三份模型所在的目录）时把登记的三份模型拷进安装的 `runtime/ocr/`，补做后文档带
/// `ocr_applied`；没设时模型不可用，补做后仍是 `ocr_skipped`（降级而不是失败）。`--ocr-pending` 与 `--no-ocr` 同用是用法错误。
#[test]
fn prs_009_no_ocr_then_ocr_pending_recognizes_the_image_later() {
    // REQ: SBX-001
    let Some(worker) = prod_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("ocr-pending", &worker);
    let models = std::env::var_os("CLAIRMAP_OCR_MODELS").map(PathBuf::from);
    if let Some(models) = &models {
        let target = sandbox
            .root()
            .join("install")
            .join("runtime")
            .join(clairmap_contracts::ocr::MODEL_DIR);
        std::fs::create_dir_all(&target).expect("创建 ocr 目录");
        for model in clairmap_contracts::ocr::MODELS {
            std::fs::copy(models.join(model.file), target.join(model.file)).expect("复制模型");
        }
    }
    sandbox.init();

    // 1. `import --no-ocr`：图片照常解析，没有识别文字，文档带 `ocr_skipped`。
    let image = write_file(
        &sandbox.src(),
        "截图.png",
        include_bytes!("../../clairmap-worker/tests/data/image/ocr-lines.png"),
    );
    let imported = sandbox
        .run_within(&["import", &path_arg(&image), "--no-ocr", "--json"], LIMIT)
        .success()
        .data();
    let parse = &imported["parse"];
    assert_eq!(
        (
            count(parse, "taken"),
            count(parse, "done"),
            count(parse, "failed")
        ),
        (1, 1, 0),
        "{parse}"
    );
    let listed = sandbox.json_data(&["doc", "list"]);
    let document = listed["documents"][0]["document_id"]
        .as_str()
        .expect("文档 ID")
        .to_string();
    let before = sandbox.json_data(&["doc", "show", &document]);
    assert!(has_flag(&before, "ocr_skipped"), "{before}");
    assert!(!has_flag(&before, "ocr_applied"), "{before}");
    assert_eq!(before["parse"]["parser_id"], "clairmap.image", "{before}");

    // 2. 两个选项同用是用法错误，不动队列。
    let both = sandbox.run_within(
        &["parse", "run", "--ocr-pending", "--no-ocr", "--json"],
        LIMIT,
    );
    assert_eq!(both.error_code(), "USAGE");

    // 3. `parse run --ocr-pending`：这份文档以新代次重新入队并解析。
    let run = sandbox
        .run_within(&["parse", "run", "--ocr-pending", "--json"], LIMIT)
        .success()
        .data();
    assert_eq!(
        (
            count(&run, "taken"),
            count(&run, "done"),
            count(&run, "failed")
        ),
        (1, 1, 0),
        "{run}"
    );
    let after = sandbox.json_data(&["doc", "show", &document]);
    assert_eq!(
        after["parse"]["generation"].as_u64(),
        before["parse"]["generation"]
            .as_u64()
            .map(|generation| generation + 1),
        "{after}"
    );
    if models.is_some() {
        assert!(has_flag(&after, "ocr_applied"), "{after}");
        assert!(!has_flag(&after, "ocr_skipped"), "{after}");
    } else {
        eprintln!("没有设置 CLAIRMAP_OCR_MODELS：只核对模型不可用时的降级");
        assert!(has_flag(&after, "ocr_skipped"), "{after}");
    }

    // 4. 没有待补做的文档时 `--ocr-pending` 什么也不排（模型可用时）。
    if models.is_some() {
        let again = sandbox
            .run_within(&["parse", "run", "--ocr-pending", "--json"], LIMIT)
            .success()
            .data();
        assert_eq!(count(&again, "taken"), 0, "{again}");
    }
}

/// 把登记的三份 OCR 模型拷进沙盒安装的 `runtime/ocr/`。没设 `CLAIRMAP_OCR_MODELS` 时返回 `false`。
fn install_models(sandbox: &Sandbox) -> bool {
    let Some(models) = std::env::var_os("CLAIRMAP_OCR_MODELS").map(PathBuf::from) else {
        return false;
    };
    let target = sandbox
        .root()
        .join("install")
        .join("runtime")
        .join(clairmap_contracts::ocr::MODEL_DIR);
    std::fs::create_dir_all(&target).expect("创建 ocr 目录");
    for model in clairmap_contracts::ocr::MODELS {
        std::fs::copy(models.join(model.file), target.join(model.file)).expect("复制模型");
    }
    true
}

/// 文档的内容块（`doc show --content`）。
fn content_blocks(sandbox: &Sandbox, document: &str) -> Vec<Value> {
    let shown = sandbox.json_data(&["doc", "show", document, "--content", "--limit", "10000"]);
    shown["content"]["blocks"]
        .as_array()
        .unwrap_or_else(|| panic!("content.blocks 应是数组：{shown}"))
        .clone()
}

/// 对照真实解析块与其凭据提及。三份夹具各有一处真的明文口令。
fn check_password_status_blocks(
    sandbox: &Sandbox,
    document: &str,
    positive_kind: &str,
    expected: &[(&str, &str)],
) -> String {
    let blocks = content_blocks(sandbox, document);
    let status_blocks: Vec<_> = expected
        .iter()
        .map(|(key, status)| {
            blocks
                .iter()
                .find(|block| {
                    block["kind"]["type"] == "metadata"
                        && block["kind"]["name"] == *key
                        && block["text"] == *status
                })
                .unwrap_or_else(|| panic!("应保留状态属性 {key}"))
        })
        .collect();
    let mentions = sandbox.json_data(&["mention", "list", "--doc", document, "--mask"]);
    assert!(mentions["next_cursor"].is_null(), "应读到全部提及");
    let items = mentions["items"].as_array().expect("提及列表");
    for item in items {
        assert!(
            status_blocks
                .iter()
                .all(|block| block["id"] != item["block_id"]),
            "状态属性块不应成为任何类型提及的主块"
        );
        let id = item["id"].as_str().expect("提及 ID");
        let detail = sandbox.json_data(&["mention", "show", id, "--mask"]);
        for evidence in detail["evidence"].as_array().expect("提及证据") {
            assert!(
                status_blocks
                    .iter()
                    .all(|block| block["id"] != evidence["block_id"]),
                "状态属性块不应出现在任何类型提及的证据中"
            );
        }
    }
    let credentials: Vec<_> = items
        .iter()
        .filter(|item| item["type"] == "credential")
        .collect();
    let [credential] = credentials.as_slice() else {
        panic!("应有且只有一条真口令提及，实际 {} 条", credentials.len());
    };
    assert!(
        blocks.iter().any(|block| {
            block["id"] == credential["block_id"]
                && block["kind"]["type"] == positive_kind
                && if positive_kind == "key_value" {
                    block["kind"]["key"] == "rdp.password"
                } else {
                    block["text"] == "password = Cinder#624x"
                }
        }),
        "真口令提及应指向夹具里的正文或 rdp.password"
    );
    credential["id"].as_str().expect("真口令提及 ID").to_owned()
}

fn check_pdf_password_state(bytes: &[u8], password: Option<&[u8]>, status: &str) {
    let Some(worker) = prod_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("pdf-password-state", &worker);
    sandbox.init();
    let file = write_file(&sandbox.src(), "encrypted.pdf", bytes);
    sandbox.import_ok(&[&file], &[]);
    if let Some(password) = password {
        let added = sandbox
            .run_stdin(&["password", "add", "--stdin", "--json"], password)
            .success()
            .data();
        assert_eq!(count(&added, "requeued"), 1);
    }
    let listed = sandbox.json_data(&["doc", "list"]);
    let document = listed["documents"][0]["document_id"].as_str().unwrap();
    let detail = sandbox.json_data(&["doc", "show", document]);
    assert_eq!(detail["parse"]["parser_id"], "clairmap.pdf");
    let credential = check_password_status_blocks(
        &sandbox,
        document,
        "text_line",
        &[("pdf.encryption.user_password_state", status)],
    );
    sandbox.json_data(&["finding", "run", "--all"]);
    let findings = sandbox.json_data(&["finding", "list", "--doc", document]);
    let related: Vec<_> = findings["items"]
        .as_array()
        .expect("风险发现列表")
        .iter()
        .filter(|item| {
            matches!(
                item["type"].as_str(),
                Some(
                    "plaintext_credential"
                        | "sensitive_hidden_content"
                        | "default_or_weak_password"
                )
            )
        })
        .collect();
    let [finding] = related.as_slice() else {
        panic!("只应有正文真口令带来的一条风险，实际 {} 条", related.len());
    };
    assert_eq!(finding["type"], "plaintext_credential");
    let id = finding["id"].as_str().expect("发现 ID");
    let shown = sandbox.json_data(&["finding", "show", id]);
    assert!(
        shown["evidence"]
            .as_array()
            .expect("发现证据")
            .iter()
            .any(|evidence| { evidence["reference"]["mention_id"] == credential }),
        "明文凭据风险应指向正文里的真口令"
    );
}

#[test]
fn prs_006_ext_008_grf_002_pdf_candidate_state_is_not_a_credential() {
    check_pdf_password_state(
        include_bytes!("fixtures/pdf-password-state/candidate.pdf"),
        Some(b"OpenSyntheticPdf\n"),
        "candidate",
    );
}

#[test]
fn prs_006_ext_008_grf_002_pdf_empty_state_is_not_a_credential() {
    check_pdf_password_state(
        include_bytes!("fixtures/pdf-password-state/owner-only.pdf"),
        None,
        "empty",
    );
}

#[test]
fn prs_003_ext_008_rdp_encryption_states_are_not_credentials() {
    let Some(worker) = prod_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("rdp-password-state", &worker);
    sandbox.init();
    let names = [
        "password",
        "passwordpasswd",
        "passwordsecret",
        "passwordtoken",
        "passwordsecretkey",
        "password 51",
    ];
    let mut body = String::from("full address:s:192.0.2.80\r\npassword:s:Cinder#624x\r\n");
    for name in names {
        body.push_str(name);
        body.push_str(":b:0000\r\n");
    }
    let mut bytes = vec![0xff, 0xfe];
    bytes.extend(body.encode_utf16().flat_map(u16::to_le_bytes));
    let file = write_file(&sandbox.src(), "remote.rdp", &bytes);
    sandbox.import_ok(&[&file], &[]);
    let listed = sandbox.json_data(&["doc", "list"]);
    let document = listed["documents"][0]["document_id"].as_str().unwrap();
    let detail = sandbox.json_data(&["doc", "show", document]);
    assert_eq!(detail["parse"]["parser_id"], "clairmap.connection");
    let keys = names.map(|name| format!("rdp.{name}.encryption_state"));
    let expected = keys
        .each_ref()
        .map(|key| (key.as_str(), "含加密存储的凭据（未解密）"));
    check_password_status_blocks(&sandbox, document, "key_value", &expected);
}

#[test]
fn prs_003_ext_008_long_rdp_fields_keep_the_plaintext_credential() {
    let Some(worker) = prod_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("rdp-long-fields", &worker);
    sandbox.init();
    let cases = [
        (4075, ""),
        (4076, ""),
        (4092, ""),
        (4093, ""),
        (4075, "界"),
        (4076, "界"),
        (4092, "界"),
        (4093, "界"),
    ];
    let mut rejected = Vec::new();
    for (index, (len, end)) in cases.into_iter().enumerate() {
        let binary = format!("password{}{end}", "x".repeat(len - 8 - end.len()));
        let plain = format!("setting_{}{end}", "x".repeat(len - 8 - end.len()));
        let body = format!("{binary}:b:0000\r\n{plain}:s:retained\r\npassword:s:Cinder#624x\r\n");
        let mut bytes = vec![0xff, 0xfe];
        bytes.extend(body.encode_utf16().flat_map(u16::to_le_bytes));
        let name = format!("boundary-{index}.rdp");
        let file = write_file(&sandbox.src(), &name, &bytes);
        let imported = sandbox.import_ok(&[&file], &[]);
        if count(&imported["parse"], "done") != 1 {
            rejected.push((len, end));
            continue;
        }
        let listed = sandbox.json_data(&["doc", "list"]);
        let doc = listed["documents"]
            .as_array()
            .unwrap()
            .iter()
            .find(|doc| doc["first_file_name"] == name)
            .unwrap();
        let id = doc["document_id"].as_str().unwrap();
        let blocks = content_blocks(&sandbox, id);
        let binary_key = if len <= 4075 {
            format!("rdp.{binary}.encryption_state")
        } else {
            "rdp.long_field.encryption_state".to_owned()
        };
        let plain_key = if len <= 4092 {
            format!("rdp.{plain}")
        } else {
            "rdp.long_field".to_owned()
        };
        assert!(blocks.iter().any(|block| {
            block["kind"]["type"] == "metadata"
                && block["kind"]["name"] == binary_key
                && block["locator"]["line_start"] == 1
        }));
        assert!(blocks.iter().any(|block| {
            block["kind"]["type"] == "key_value"
                && block["kind"]["key"] == plain_key
                && block["text"] == "retained"
                && block["locator"]["line_start"] == 2
        }));
        check_password_status_blocks(
            &sandbox,
            id,
            "key_value",
            &[(&binary_key, "含加密存储的凭据（未解密）")],
        );
    }
    assert!(rejected.is_empty(), "长 RDP 字段导致整份拒收：{rejected:?}");
}

/// 以正文块命中作为 OCR 行进入全文索引的证据。
fn has_body_hit(sandbox: &Sandbox, query: &str, document: &str) -> bool {
    let result = sandbox.json_data(&["search", "text", query, "--doc", document]);
    result["hits"]
        .as_array()
        .expect("全文命中列表")
        .iter()
        .any(|hit| {
            hit["document_id"] == document
                && hit["kind"] == "body"
                && hit["field"] == "text"
                && hit["location"]["type"] == "block"
        })
}

/// 自动索引有时间预算，显式续跑后再查，避免把机器负载误判为 OCR 行缺失。
fn complete_search_index(sandbox: &Sandbox) {
    let run = sandbox.json_data(&["search", "index-run"]);
    assert_eq!(run["failed"], 0, "全文索引不能有失败项");
    assert_eq!(run["remaining"], 0, "全文索引应已追平");
}

/// OCR 缓存（ADR-0038 D86）：识别过的图片在重新解析时取自缓存，识别出的文字不变；`image` 块带 `ocr_cached`。真实的
/// `clairmap` 加真实的 `image` 种类 worker，需要 `CLAIRMAP_OCR_MODELS`（没设时跳过：没有模型就没有可缓存的结果）。
#[test]
fn prs_009_reparse_takes_ocr_lines_from_the_document_cache() {
    // REQ: SBX-001
    let Some(worker) = prod_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("ocr-cache", &worker);
    if !install_models(&sandbox) {
        eprintln!("跳过：没有设置 CLAIRMAP_OCR_MODELS");
        return;
    }
    sandbox.init();
    let image = write_file(
        &sandbox.src(),
        "截图.png",
        include_bytes!("../../clairmap-worker/tests/data/image/ocr-lines.png"),
    );
    sandbox
        .run_within(&["import", &path_arg(&image), "--json"], LIMIT)
        .success();
    let listed = sandbox.json_data(&["doc", "list"]);
    let document = listed["documents"][0]["document_id"]
        .as_str()
        .expect("文档 ID")
        .to_string();
    let lines = |blocks: &[Value]| -> Vec<String> {
        blocks
            .iter()
            .filter(|block| block["origin"] == "ocr")
            .map(|block| block["text"].as_str().expect("文本").to_string())
            .collect()
    };
    let image_of = |blocks: &[Value]| -> Value {
        blocks
            .iter()
            .find(|block| block["kind"]["type"] == "image")
            .cloned()
            .unwrap_or_else(|| panic!("没有 image 块：{blocks:?}"))
    };
    let first = content_blocks(&sandbox, &document);
    let first_lines = lines(&first);
    assert!(!first_lines.is_empty(), "{first:?}");
    let first_image = image_of(&first);
    assert!(first_image["kind"]["ocr_key"].is_string(), "{first_image}");
    assert!(
        first_image["kind"].get("ocr_cached").is_none(),
        "{first_image}"
    );

    let run = sandbox
        .run_within(&["doc", "reparse", &document, "--json"], LIMIT)
        .success()
        .data();
    assert_eq!(count(&run, "done"), 1, "{run}");
    let second = content_blocks(&sandbox, &document);
    let second_image = image_of(&second);
    assert_eq!(second_image["kind"]["ocr_cached"], true, "{second_image}");
    assert_eq!(
        second_image["kind"]["ocr_key"],
        first_image["kind"]["ocr_key"]
    );
    assert_eq!(lines(&second), first_lines);
}

/// 拼一份最小的 PDF：一页文字 `line`（ASCII，不含括号与反斜杠）、一个 URI 链接、一个嵌入文件。交叉引用表的偏移由代码现算。
fn minimal_pdf(line: &str) -> Vec<u8> {
    let content = format!("BT /F1 12 Tf 72 700 Td ({line}) Tj ET");
    let content = content.as_bytes();
    let attachment = b"TEST SAMPLE attachment password=Tz7w2Lc2026\n";
    let stream = |dict: &str, data: &[u8]| -> Vec<u8> {
        [
            format!("<< {dict} /Length {} >>\nstream\n", data.len()).as_bytes(),
            data,
            b"\nendstream",
        ]
        .concat()
    };
    let objects: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R /Names << /EmbeddedFiles << /Names [(notes.txt) 7 0 R] >> >> >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R /Annots [6 0 R] >>".to_vec(),
        stream("", content),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        b"<< /Type /Annot /Subtype /Link /Rect [0 0 10 10] /A << /S /URI /URI (https://192.0.2.1/login) >> >>".to_vec(),
        b"<< /Type /Filespec /F (notes.txt) /EF << /F 8 0 R >> >>".to_vec(),
        stream("/Type /EmbeddedFile", attachment),
    ];
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (index, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for offset in offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    out
}

/// PDF（ADR-0038 D81、D84）：真实的 `clairmap` 加真实的 `pdf` 种类 worker。`.pdf` 直接派给 `pdf` 种类；扩展名是 `.txt`
/// 的同一份 PDF 由 `text` 种类验魔数后改派过去。文本层成为内容块，URI 动作只记外部引用，嵌入文件作为子文件入库并解析。
#[test]
fn prs_003_pdf_text_layer_actions_and_attachments_with_a_real_worker() {
    // REQ: PRS-002
    // REQ: PRS-005
    let Some(worker) = prod_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("pdf", &worker);
    install_models(&sandbox);
    sandbox.init();
    let lines = [
        "TEST SAMPLE jdbc:mysql://192.0.2.15/core",
        "TEST SAMPLE disguised as txt",
    ];
    let pdf = write_file(&sandbox.src(), "报告.pdf", &minimal_pdf(lines[0]));
    let disguised = write_file(&sandbox.src(), "其实是 PDF.txt", &minimal_pdf(lines[1]));
    let imported = sandbox
        .run_within(
            &["import", &path_arg(&pdf), &path_arg(&disguised), "--json"],
            LIMIT,
        )
        .success()
        .data();
    let parse = &imported["parse"];
    assert_eq!(count(parse, "failed"), 0, "{parse}");
    assert_eq!(count(parse, "done"), count(parse, "taken"), "{parse}");
    // 两份 PDF 加附件（两份里的附件内容相同，按内容去重后是一份文档，D61）：至少三个任务都完成
    assert!(count(parse, "done") >= 3, "{parse}");

    let listed = sandbox.json_data(&["doc", "list"]);
    let documents = listed["documents"].as_array().expect("documents");
    let mut seen = Vec::new();
    for document in documents {
        let id = document["document_id"].as_str().expect("文档 ID");
        let detail = sandbox.json_data(&["doc", "show", id]);
        if detail["parse"]["parser_id"] != "clairmap.pdf" {
            continue;
        }
        let parse = &detail["parse"];
        assert_eq!(parse["detected"], "pdf");
        match document["first_file_name"].as_str() {
            Some("其实是 PDF.txt") => {
                assert_eq!(parse["declared_extension"], "txt");
                assert_eq!(parse["extension_mismatch"], true);
            }
            Some("报告.pdf") => {
                assert_eq!(parse["declared_extension"], "pdf");
                assert!(parse.get("extension_mismatch").is_none());
            }
            _ => panic!("PDF 样例应有预期的文件名"),
        }
        let blocks = content_blocks(&sandbox, id);
        let text: Vec<String> = blocks
            .iter()
            .filter(|block| block["kind"]["type"] == "text_line")
            .filter_map(|block| block["text"].as_str().map(str::to_string))
            .collect();
        assert_eq!(text.len(), 1, "{blocks:?}");
        seen.push(text[0].clone());
        assert!(
            blocks.iter().any(|block| block["kind"]["type"] == "member"),
            "附件有 member 块：{blocks:?}"
        );
        // doc show 的按格式统计（D89 第 1 点）：一页、没有扫描页与 OCR 行、一个 URI 动作、一个附件
        assert_eq!(
            detail["parse"]["stats"],
            serde_json::json!({
                "pages": 1, "scanned_pages": 0, "ocr_lines": 0, "actions": 1, "attachments": 1
            }),
            "{detail}"
        );
    }
    // `.pdf` 直接派给 pdf 种类，`.txt` 由 text 种类改派：两份都由 clairmap.pdf 解析
    seen.sort();
    let mut expected: Vec<String> = lines.iter().map(|line| (*line).to_string()).collect();
    expected.sort();
    assert_eq!(seen, expected, "{listed}");
    let status = sandbox
        .run_within(&["parse", "status", "--json"], LIMIT)
        .success()
        .data();
    for state in ["queued", "running", "failed", "held"] {
        assert_eq!(tasks_in(&status, state), 0, "{state}：{status}");
    }
}

/// 扫描件 PDF（ADR-0038 D85、D86）：语料里那份两页扫描、一页电子版的困难认定汇总表，经真实的 `clairmap` 与 `pdf` 种类
/// worker 解析。扫描页整页渲染后识别，只有扫描页上才有的两个埋入值（辅导员与复核人的签名栏）能在 OCR 行里找到；页面的
/// `image` 块带缓存键，重新解析时取自本文档的 OCR 缓存（`ocr_cached`），识别出的文字不变。需要 `CLAIRMAP_OCR_MODELS`
/// （没设时跳过）。
#[test]
fn prs_009_scanned_pdf_from_the_corpus_is_recognized_and_cached() {
    // REQ: PRS-010
    let Some(worker) = prod_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("pdf-ocr", &worker);
    if !install_models(&sandbox) {
        eprintln!("跳过：没有设置 CLAIRMAP_OCR_MODELS");
        return;
    }
    sandbox.init();
    let corpus = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/corpus/education/学生工作处/资助中心")
        .join("家庭经济困难学生认定申请汇总表（扫描件，计科2601班）.pdf");
    let bytes = std::fs::read(&corpus).expect("语料里的扫描件");
    let pdf = write_file(&sandbox.src(), "汇总表（扫描件）.pdf", &bytes);
    let imported = sandbox
        .run_within(&["import", &path_arg(&pdf), "--json"], LIMIT)
        .success()
        .data();
    let parse = &imported["parse"];
    assert_eq!(
        (count(parse, "done"), count(parse, "failed")),
        (1, 0),
        "{parse}"
    );
    let listed = sandbox.json_data(&["doc", "list"]);
    let document = listed["documents"][0]["document_id"]
        .as_str()
        .expect("文档 ID")
        .to_string();
    let detail = sandbox.json_data(&["doc", "show", &document]);
    assert_eq!(detail["parse"]["parser_id"], "clairmap.pdf", "{detail}");
    assert!(has_flag(&detail, "ocr_applied"), "{detail}");
    assert!(!has_flag(&detail, "partial_failure"), "{detail}");
    // doc show 的按格式统计（D89 第 1 点）：三页里两页是扫描页
    let stats = &detail["parse"]["stats"];
    assert_eq!(
        (&stats["pages"], &stats["scanned_pages"]),
        (&serde_json::json!(3), &serde_json::json!(2)),
        "{detail}"
    );
    assert!(
        stats["ocr_lines"].as_u64().is_some_and(|lines| lines > 0),
        "{detail}"
    );

    let ocr_text = |blocks: &[Value]| -> String {
        blocks
            .iter()
            .filter(|block| block["origin"] == "ocr")
            .filter_map(|block| block["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n")
    };
    let page_images = |blocks: &[Value]| -> Vec<Value> {
        blocks
            .iter()
            .filter(|block| block["kind"]["type"] == "image")
            .cloned()
            .collect()
    };
    let first = content_blocks(&sandbox, &document);
    let text = ocr_text(&first);
    // 这两个名字只在扫描页的签名栏里（电子版那一页没有），只能靠 OCR 找到。
    for planted in ["白若曦", "潘晓雯"] {
        assert!(text.contains(planted), "OCR 行里应有埋入值");
    }
    let query = "白若曦";
    assert!(
        !first.iter().any(|block| block["origin"] != "ocr"
            && block["text"]
                .as_str()
                .is_some_and(|text| text.contains(query))),
        "检索词只在扫描页的 OCR 行里"
    );
    complete_search_index(&sandbox);
    assert!(
        has_body_hit(&sandbox, query, &document),
        "全文索引应命中扫描页的 OCR 行"
    );
    let images = page_images(&first);
    assert_eq!(images.len(), 2, "两页扫描页各一个 image 块：{images:?}");
    // 整页渲染的 image 块框住整页（A4，pt），页码是两页扫描页。
    for (image, page) in images.iter().zip([1, 2]) {
        assert_eq!(image["kind"]["ocr"], "done", "{image}");
        assert!(image["kind"]["ocr_key"].is_string(), "{image}");
        assert_eq!(image["locator"]["page"], page, "{image}");
        assert_eq!(
            image["locator"]["bbox"],
            serde_json::json!([0, 0, 595, 842])
        );
    }

    let run = sandbox
        .run_within(&["doc", "reparse", &document, "--json"], LIMIT)
        .success()
        .data();
    assert_eq!(count(&run, "done"), 1, "{run}");
    let second = content_blocks(&sandbox, &document);
    let cached = page_images(&second);
    assert_eq!(cached.len(), 2);
    for (before, after) in images.iter().zip(&cached) {
        assert_eq!(after["kind"]["ocr_cached"], true, "{after}");
        assert_eq!(after["kind"]["ocr_key"], before["kind"]["ocr_key"]);
    }
    assert_eq!(ocr_text(&second), text);
}

/// 文档里的截图（ADR-0038 D85 第 3 点，PRS-010）：语料里一份 docx 与一份 pptx 经真实的 `clairmap` 与 worker 解析。
/// 核心把内嵌图片展开成子文件（`embedded_image`），`image` 种类识别它们；只画在截图里、正文里没有的埋入值（docx 的
/// 认证账号与口令，pptx 拓扑图里的地址与设备名）能在子文件的 OCR 行里找到。`doc show` 带文字处理与演示文稿的统计。
/// 需要 `CLAIRMAP_OCR_MODELS`（没设时跳过）。
#[test]
fn prs_010_screenshots_inside_office_documents_are_recognized() {
    // REQ: PRS-009
    let Some(worker) = prod_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("office-screenshots", &worker);
    if !install_models(&sandbox) {
        eprintln!("跳过：没有设置 CLAIRMAP_OCR_MODELS");
        return;
    }
    sandbox.init();
    let corpus = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/corpus");
    // （语料文件，写进沙盒用的名字，截图里的检索词，只在截图里的埋入值）
    let cases: [(&str, &str, &str, &[&str]); 2] = [
        (
            "education/网络中心/校园网认证系统交接说明（周博文→陈思远）.docx",
            "认证系统交接说明.docx",
            "202631010007",
            &["Lut@0007", "202631010007"],
        ),
        (
            "finance-bank/办公室/2026年信息科技工作汇报.pptx",
            "信息科技工作汇报.pptx",
            "LCB-FW-DMZ01",
            &["10.12.0.1", "10.12.31.11", "LCB-FW-DMZ01", "10.12.64.0/24"],
        ),
    ];
    for (source, name, _, _) in &cases {
        let bytes = std::fs::read(corpus.join(source)).expect("语料里的文档");
        write_file(&sandbox.src(), name, &bytes);
    }
    let imported = sandbox
        .run_within(&["import", &path_arg(&sandbox.src()), "--json"], LIMIT)
        .success()
        .data();
    let parse = &imported["parse"];
    assert_eq!(count(parse, "failed"), 0, "{parse}");
    assert_eq!(count(parse, "done"), count(parse, "taken"), "{parse}");
    complete_search_index(&sandbox);

    let listed = sandbox.json_data(&["doc", "list", "--limit", "1000"]);
    let documents = listed["documents"].as_array().expect("documents");
    for (_, name, query, planted) in cases {
        let parent = documents
            .iter()
            .find(|document| document["first_file_name"] == name)
            .and_then(|document| document["document_id"].as_str())
            .unwrap_or_else(|| panic!("没有 {name}：{listed}"))
            .to_string();
        let detail = sandbox.json_data(&["doc", "show", &parent]);
        let stats = &detail["parse"]["stats"];
        if name.ends_with(".docx") {
            assert_eq!(detail["parse"]["parser_id"], "clairmap.docx", "{detail}");
            assert!(
                stats["paragraphs"].as_u64().is_some_and(|n| n > 0),
                "{detail}"
            );
        } else {
            assert_eq!(detail["parse"]["parser_id"], "clairmap.pptx", "{detail}");
            assert!(stats["slides"].as_u64().is_some_and(|n| n > 0), "{detail}");
        }
        // 父文档的正文里没有这些值（只在截图里）。
        let native: String = content_blocks(&sandbox, &parent)
            .iter()
            .filter_map(|block| block["text"].as_str())
            .collect::<String>()
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect();
        // 直接子文件里的图片：OCR 行连起来。
        let children = sandbox.json_data(&["doc", "list", "--parent", &parent, "--limit", "1000"]);
        let mut ocr = String::new();
        let mut images = 0;
        let mut query_image = None;
        for child in children["documents"].as_array().expect("documents") {
            let id = child["document_id"].as_str().expect("文档 ID");
            let blocks = content_blocks(&sandbox, id);
            if !blocks.iter().any(|block| block["kind"]["type"] == "image") {
                continue;
            }
            images += 1;
            for block in blocks.iter().filter(|block| block["origin"] == "ocr") {
                let line = block["text"].as_str().expect("文本");
                if line.contains(query) {
                    query_image = Some(id);
                }
                ocr.extend(line.chars().filter(|ch| !ch.is_whitespace()));
            }
        }
        assert!(images > 0, "{name} 的内嵌图片展开成了子文件：{children}");
        for value in planted {
            assert!(!native.contains(value), "{name}：埋入值只在截图里");
            assert!(ocr.contains(value), "{name}：截图里的埋入值应在 OCR 行里");
        }
        let image = query_image.expect("检索词应完整出现在某个图片子文档的 OCR 行里");
        assert!(
            has_body_hit(&sandbox, query, image),
            "全文索引应命中内嵌截图的 OCR 行"
        );
    }
}

/// 整体加密的 OOXML（ADR-0038 D87 第 4 点，PRS-006）：语料里那份用 Word 口令加密的演练报告，经真实的 `clairmap` 与
/// `container` 种类 worker 解析。口令本是空的时任务 `blocked`、结果带 `password_required`、没有内容块；`password add`
/// 加一条不对的口令，任务重排后仍等口令；再加对的那条，任务重排、在 worker 进程里解密后交给 docx 解析器，正文里埋入的值
/// 都在内容块里，口令本里只有对的那条记了成功（结果只回传口令的下标）。
#[test]
fn prs_006_encrypted_docx_waits_for_a_password_and_parses_after_password_add() {
    // REQ: ING-009
    let Some(worker) = prod_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("encrypted-ooxml", &worker);
    sandbox.init();
    let corpus = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/corpus/securities/应急演练")
        .join("2026年交易系统同城灾备切换应急演练报告（加密）.docx");
    let bytes = std::fs::read(&corpus).expect("语料里的加密 docx");
    let docx = write_file(&sandbox.src(), "演练报告（加密）.docx", &bytes);
    let imported = sandbox
        .run_within(&["import", &path_arg(&docx), "--json"], LIMIT)
        .success()
        .data();
    let parse = &imported["parse"];
    assert_eq!(count(parse, "failed"), 0, "{parse}");
    let listed = sandbox.json_data(&["doc", "list"]);
    let document = listed["documents"][0]["document_id"]
        .as_str()
        .expect("文档 ID")
        .to_string();
    let blocked = sandbox.json_data(&["doc", "show", &document]);
    assert!(has_flag(&blocked, "password_required"), "{blocked}");
    assert!(content_blocks(&sandbox, &document).is_empty());
    let status = sandbox
        .run_within(&["parse", "status", "--json"], LIMIT)
        .success()
        .data();
    assert_eq!(tasks_in(&status, "blocked"), 1, "{status}");

    let add = |secret: &str| -> Value {
        let run = sandbox.run_stdin(
            &["password", "add", "--stdin", "--json"],
            format!("{secret}\n").as_bytes(),
        );
        assert!(
            !run.stdout.contains(secret) && !run.stderr.contains(secret),
            "命令的输出里没有口令"
        );
        run.success().data()
    };
    // 不对的口令：重排后仍等口令。
    let wrong = add("not-the-password");
    assert_eq!(wrong["requeued"], 1, "{wrong}");
    let still = sandbox.json_data(&["doc", "show", &document]);
    assert!(has_flag(&still, "password_required"), "{still}");
    assert!(content_blocks(&sandbox, &document).is_empty());

    // 对的口令（语料清单里作为 credential 埋在别处的那条）：重排、解密、交给 docx 解析器。
    let right_secret = "Yjyl#0613dr";
    let right = add(right_secret);
    assert_eq!(right["requeued"], 1, "{right}");
    assert_eq!(count(&right["parse"], "failed"), 0, "{right}");
    let detail = sandbox.json_data(&["doc", "show", &document]);
    assert_eq!(detail["parse"]["parser_id"], "clairmap.docx", "{detail}");
    assert!(!has_flag(&detail, "password_required"), "{detail}");
    assert!(!has_flag(&detail, "encrypted"), "{detail}");
    let text: String = content_blocks(&sandbox, &document)
        .iter()
        .filter_map(|block| block["text"].as_str())
        .collect::<String>()
        .chars()
        .filter(|ch| !ch.is_whitespace())
        .collect();
    for planted in [
        "13324194555",
        "18771462115",
        "13779409435",
        "谷雨",
        "祁海",
        "三方存管前置",
    ] {
        assert!(text.contains(planted), "没找到 {planted}");
    }
    let status = sandbox
        .run_within(&["parse", "status", "--json"], LIMIT)
        .success()
        .data();
    assert!(tasks_in(&status, "done") >= 1, "{status}");
    for state in ["queued", "running", "failed"] {
        assert_eq!(tasks_in(&status, state), 0, "{state}：{status}");
    }

    // 口令本：对的那条记了一次成功，不对的那条没有。
    let book = sandbox.json_data(&["password", "list"]);
    let entries = book["entries"].as_array().expect("entries");
    let successes = |secret: &str| {
        entries
            .iter()
            .find(|entry| entry["value"] == secret)
            .and_then(|entry| entry["success_count"].as_u64())
            .expect("口令本里有这条")
    };
    assert_eq!(successes(right_secret), 1, "{book}");
    assert_eq!(successes("not-the-password"), 0, "{book}");
}

#[test]
fn ing_017_container_members_inherit_import_classification() {
    let Some(worker) = prod_worker() else { return };
    let sandbox = Sandbox::with_worker("container-classification", &worker);
    sandbox.init();
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/corpus/insurance/备份/配置备份/sms01-etc-20261010.tar");
    let archive = write_file(
        &sandbox.src(),
        "synthetic.tar",
        &std::fs::read(fixture).unwrap(),
    );
    let imported = sandbox
        .run_within(
            &[
                "import",
                &path_arg(&archive),
                "--category",
                "plans_designs",
                "--tag",
                "虚构资料",
                "--until",
                "parse",
                "--json",
            ],
            LIMIT,
        )
        .success()
        .data();
    let batch = imported["batch"]["batch_id"].as_str().unwrap();
    let original = sandbox.json_data(&["doc", "list", "--batch", batch]);
    let parent = original["documents"][0]["document_id"].as_str().unwrap();
    let children = sandbox.json_data(&["doc", "list", "--parent", parent]);
    let children = children["documents"].as_array().unwrap();
    assert!(!children.is_empty());
    for doc in children {
        assert_eq!(doc["category"]["value"], "plans_designs");
        assert_eq!(doc["category"]["source"], "human");
        assert_eq!(doc["tags"][0]["value"], "虚构资料");
    }
    let changed =
        sandbox.json_data(&["doc", "classify", "--batch", batch, "--sensitivity", "core"]);
    assert!(changed["sensitivity_changed"].as_u64().unwrap() > 1);
}

#[test]
fn slow_ci_plt_019_one_import_catches_up_all_five_segments() {
    let Some(worker) = prod_worker() else { return };
    let sandbox = Sandbox::with_worker("pipeline-import", &worker);
    sandbox.init();
    for i in 0..2000 {
        write_file(
            &sandbox.src(),
            &format!("sample-{i:04}.txt"),
            format!("测试样本·虚拟数据 {i}\n巡检记录。地址 192.0.2.123，无异常。\n").as_bytes(),
        );
    }
    let result = sandbox
        .run_within(
            &["import", &path_arg(&sandbox.src()), "--recursive", "--json"],
            Duration::from_secs(1200),
        )
        .success()
        .data();
    assert_eq!(result["parse"]["done"], 2000);
    assert_eq!(result["pipeline"]["caught_up"], true);
    let status = sandbox
        .run_within(&["pipeline", "status", "--json"], LIMIT)
        .success()
        .data();
    for row in status["segments"].as_array().unwrap().iter().take(5) {
        assert_eq!(row["pending"], 0, "{row}");
        assert_eq!(row["running"], 0, "{row}");
        assert_eq!(row["failed"], 0, "{row}");
        assert!(row["done"].as_u64().unwrap() >= 2000, "{row}");
    }
    assert_eq!(status["caught_up"], true);
}

#[test]
fn plt_019_import_until_parse_leaves_downstream_pending() {
    let Some(worker) = prod_worker() else { return };
    let sandbox = Sandbox::with_worker("pipeline-parse-only", &worker);
    sandbox.init();
    let doc = write_file(
        &sandbox.src(),
        "sample.txt",
        "测试样本·虚拟数据。地址 192.0.2.18。".as_bytes(),
    );
    let result = sandbox
        .run_within(
            &["import", &path_arg(&doc), "--until", "parse", "--json"],
            LIMIT,
        )
        .success()
        .data();
    assert_eq!(result["parse"]["done"], 1);
    assert!(result["parse"]["extract"].is_null());
    assert_eq!(result["pipeline"]["caught_up"], false);
    let status = sandbox
        .run_within(&["pipeline", "status", "--json"], LIMIT)
        .success()
        .data();
    let segments = status["segments"].as_array().unwrap();
    assert_eq!(segments[0]["pending"], 0);
    assert!(segments[1]["pending"].as_u64().unwrap() > 0);
    assert!(segments[4]["pending"].as_u64().unwrap() > 0);
    let resumed = sandbox
        .run_within(&["pipeline", "run", "--json"], LIMIT)
        .success()
        .data();
    assert_eq!(resumed["caught_up"], true);
}

#[test]
fn plt_019_cli_note_add_completes_extraction_without_a_second_command() {
    let Some(worker) = prod_worker() else { return };
    let sandbox = Sandbox::with_worker("pipeline-note", &worker);
    sandbox.init();
    let note = sandbox
        .run_stdin(
            &["note", "add", "--text", "-", "--json"],
            "测试样本·虚拟资料。节点 192.0.2.23 端口 8443/tcp".as_bytes(),
        )
        .success()
        .data();
    assert_eq!(note["parse"]["done"], 1);
    assert_eq!(note["parse"]["extract"]["done"], 1);
    let status = sandbox.json_data(&["pipeline", "status"]);
    assert_eq!(status["segments"][1]["pending"], 0);
}

#[test]
fn sch_001_budgeted_pipeline_builds_metadata_while_parse_has_a_backlog() {
    let Some(worker) = prod_worker() else { return };
    let sandbox = Sandbox::with_worker("pipeline-fairness", &worker);
    sandbox.init();
    for i in 0..48 {
        write_file(
            &sandbox.src(),
            &format!("sample-{i}.txt"),
            format!("测试样本·虚拟资料 {i}").as_bytes(),
        );
    }
    sandbox.json_data(&[
        "import",
        &path_arg(&sandbox.src()),
        "--recursive",
        "--until",
        "none",
    ]);
    let before = Instant::now();
    let run = sandbox
        .run_within(&["pipeline", "run", "--budget-secs", "2", "--json"], LIMIT)
        .success()
        .data();
    let elapsed = before.elapsed();
    assert!(elapsed <= Duration::from_secs(7), "{elapsed:?}");
    assert!(run["segments"][4]["processed"].as_u64().unwrap() > 0);
}
