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
use std::time::Duration;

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
