//! M1 的运行日志与明文落盘检查（LOG-004、SEC-006）。
//!
//! 适配层的测试里不能出现网络类型（`cargo xtask arch` 的 R15），问答一段放在核心语义分析模块的测试里：
//! `crates/clairmap-core/src/modules/llm/qa_tests.rs` 的 `log_004_sec_006_qa_run_leaves_no_plaintext_in_runtime_log_data_or_key_dir`。

mod common;

use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use common::{Sandbox, sha256_hex, write_file};
use serde_json::Value;

const BODY: &str = "M1虚构正文标记V42K";
const NAME: &str = "M1虚构文件标记W72J.txt";
const DIRECTORY: &str = "M1虚构目录标记U12P";
const SECRET: &str = "AKIAIOSFODNN7EXAMPLE";

fn logs(sandbox: &Sandbox) -> Vec<Value> {
    let log = std::fs::read_to_string(sandbox.data().join("logs/runtime.log")).expect("运行日志");
    log.lines()
        .map(|line| serde_json::from_str(line).expect("每条日志都是 JSON"))
        .collect()
}

fn assert_no_plaintext(dir: &Path, markers: &[&str]) {
    assert!(dir.is_dir(), "待扫描目录必须存在");
    let mut needles = Vec::new();
    for marker in markers {
        needles.push(marker.as_bytes().to_vec());
        needles.push(marker.encode_utf16().flat_map(u16::to_le_bytes).collect());
        needles.push(marker.encode_utf16().flat_map(u16::to_be_bytes).collect());
    }
    let mut dirs = vec![dir.to_owned()];
    while let Some(dir) = dirs.pop() {
        for entry in dir.read_dir().expect("打开待扫描目录") {
            let entry = entry.expect("读取待扫描目录");
            let name = entry.file_name();
            assert!(
                !markers
                    .iter()
                    .any(|marker| name.to_string_lossy().contains(marker)),
                "文件名残留明文标记"
            );
            let kind = entry.file_type().expect("读取文件类型");
            if kind.is_dir() {
                dirs.push(entry.path());
            } else if kind.is_file() {
                let bytes = std::fs::read(entry.path()).expect("扫描落盘文件");
                assert!(
                    needles
                        .iter()
                        .all(|needle| !bytes.windows(needle.len()).any(|part| part == needle)),
                    "文件内容残留明文标记"
                );
            }
        }
    }
}

#[test]
fn log_004_sec_006_import_parse_preview_and_search_leave_no_plaintext() {
    let Some(worker) = std::env::var_os("CLAIRMAP_TEST_PROD_WORKER_EXE")
        .map(PathBuf::from)
        .filter(|path| path.is_file())
    else {
        eprintln!("跳过：没有设置 CLAIRMAP_TEST_PROD_WORKER_EXE（生产构建的 worker）");
        return;
    };
    let sandbox = Sandbox::with_worker("m1-privacy", &worker);
    sandbox.init();
    sandbox.json_data(&["config", "set", "log.level", "trace"]);
    let fixture = write_file(
        &sandbox.src(),
        &format!("{DIRECTORY}/{NAME}"),
        format!("{BODY}\n访问密钥：{SECRET}\n").as_bytes(),
    );
    let imported = sandbox.import_ok(&[&fixture], &["--no-parse"]);
    let doc = imported["items"][0]["document_id"].as_str().unwrap();
    assert!(
        logs(&sandbox)
            .iter()
            .any(|entry| entry["event"] == "import.batch"
                && entry["fields"].get("file_name_hashes").is_none())
    );
    sandbox.json_data(&["config", "set", "log.hash_file_names", "true"]);
    sandbox.import_ok(&[&fixture], &["--no-parse"]);

    let parse = sandbox.json_data(&["parse", "run"]);
    assert_eq!(parse["done"], 1);
    assert_eq!(parse["extract"]["done"], 1);
    assert_eq!(sandbox.json_data(&["extract", "run", "--all"])["done"], 1);
    let preview = sandbox.json_data(&["doc", "show", doc, "--content"]);
    assert!(preview["content"].to_string().contains(BODY));
    let mentions = sandbox.json_data(&["mention", "list", "--doc", doc]);
    assert!(
        mentions["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["raw"] == SECRET)
    );
    sandbox.json_data(&["search", "index-run"]);
    let searched = sandbox.json_data(&["search", "text", BODY, "--doc", doc]);
    assert!(
        searched["hits"]
            .as_array()
            .unwrap()
            .iter()
            .any(|hit| hit["document_id"] == doc && hit["field"] == "text")
    );

    let entries = logs(&sandbox);
    for command in [
        "import",
        "parse.run",
        "extract.run",
        "doc.show",
        "search.text",
    ] {
        assert!(
            entries.iter().any(|row| row["event"] == "command.finish"
                && row["fields"]["command"] == command
                && row["fields"]["elapsed_ms"].is_number()
                && row["fields"]["error_class"].is_null()),
            "缺少命令运行日志 {command}"
        );
    }
    assert!(
        entries
            .iter()
            .any(|row| row["event"] == "command.begin" && row["level"] == "trace")
    );
    let hashes = entries
        .iter()
        .find_map(|entry| entry["fields"]["file_name_hashes"].as_array())
        .unwrap();
    assert_eq!(hashes.len(), 1);
    assert!(
        hashes[0].as_str().is_some_and(
            |hash| hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
        )
    );
    // 按项目密钥做 HMAC：不是名称的普通 SHA-256，换不出名称。
    assert_ne!(hashes[0], sha256_hex(NAME.as_bytes()).as_str());
    let markers = [BODY, NAME, DIRECTORY, SECRET];
    assert_no_plaintext(&sandbox.data().join("logs"), &markers);
    for dir in [sandbox.data(), sandbox.keys(), sandbox.tmp()] {
        assert_no_plaintext(&dir, &markers);
    }
}

#[test]
fn log_004_level_filters_events_and_failures_only_include_an_error_class() {
    let sandbox = Sandbox::new("runtime-log-level");
    sandbox.init();
    sandbox.json_data(&["config", "set", "log.level", "warn"]);
    let count = logs(&sandbox).len();
    sandbox.json_data(&["client", "info"]);
    assert_eq!(logs(&sandbox).len(), count);
    let missing = sandbox.src().join(NAME);
    let result = sandbox.import(&[&missing], &["--json"]);
    assert_eq!(result.error_code(), "NOT_FOUND");
    let entries = logs(&sandbox);
    assert_eq!(entries.len(), count + 1);
    let warning = entries.last().unwrap();
    assert_eq!(warning["level"], "warn");
    assert_eq!(warning["fields"]["error_class"], "NOT_FOUND");
    assert_no_plaintext(&sandbox.data().join("logs"), &[NAME]);

    sandbox.json_data(&["config", "set", "log.level", "error"]);
    let result = sandbox.import(&[&missing], &["--json"]);
    assert_eq!(result.error_code(), "NOT_FOUND");
    assert_eq!(logs(&sandbox).len(), entries.len());
}

#[test]
fn log_004_write_failure_only_warns_and_keeps_the_command_and_audit() {
    let sandbox = Sandbox::new("runtime-log-failure");
    sandbox.init();
    // 让日志目录的位置被一个普通文件占住：之后的每次写入都会失败。
    let logs = sandbox.data().join("logs");
    if logs.is_dir() {
        std::fs::remove_dir_all(&logs).unwrap();
    }
    std::fs::write(&logs, b"").unwrap();
    let added = sandbox
        .run_stdin(
            &["note", "add", "--text", "-", "--no-parse", "--json"],
            BODY.as_bytes(),
        )
        .success();
    assert!(added.data()["document_id"].is_string());
    assert!(
        added.stderr.contains("运行日志写入失败"),
        "{}",
        added.stderr
    );
    assert!(!added.combined().contains(BODY));
    let audit = sandbox.json_data(&["log", "query", "--action", "note_add"]);
    assert_eq!(audit["events"].as_array().unwrap().len(), 1, "审计照常记录");
    assert_eq!(std::fs::read(&logs).unwrap(), b"");
}

/// 解析中途真实强杀（SEC-006）：`parse run` 子进程在 IR 暂存文件（`staging/ir-*.tmp`）出现时被杀——worker 已交回含标记的
/// 首块、核心正在把结果写进加密暂存、尚未提交（Windows 是 `TerminateProcess`，Unix 是 `SIGKILL`）。之后扫描数据目录、
/// 密钥目录与专设的临时目录；再跑一次 `parse run` 把遗留的暂存清掉、照常提交，再扫一遍。
#[test]
fn slow_ci_sec_006_parse_killed_after_the_marker_reaches_ir_staging_leaves_no_plaintext() {
    const MARK: &str = "M1-SEC006-虚构强杀正文-Q81M";
    const FILE: &str = "M1-SEC006-虚构强杀文件-M18Q.txt";
    let Some(worker) = std::env::var_os("CLAIRMAP_TEST_PROD_WORKER_EXE")
        .map(PathBuf::from)
        .filter(|path| path.is_file())
    else {
        eprintln!("跳过：没有设置 CLAIRMAP_TEST_PROD_WORKER_EXE（生产构建的 worker）");
        return;
    };
    let sandbox = Sandbox::with_worker("m1-parse-kill", &worker);
    sandbox.init();
    // 结果大到要写进加密暂存（与核心的 `slow_ci_sec_006_parse_paused_before_commit_has_only_ciphertext_on_disk` 同一规模）。
    let text = format!(
        "{MARK}\n{}",
        "虚构列表 ScanFixtureQ81M row source payload.\n".repeat(280_000)
    );
    let fixture = write_file(&sandbox.src(), FILE, text.as_bytes());
    let imported = sandbox.import_ok(&[&fixture], &["--no-parse"]);
    let doc = imported["items"][0]["document_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let staging = sandbox.project_dir().join("staging");
    let spilled = || {
        staging.read_dir().is_ok_and(|entries| {
            entries
                .flatten()
                .any(|entry| entry.file_name().to_string_lossy().starts_with("ir-"))
        })
    };

    let mut child = sandbox.spawn_detached(&["parse", "run", "--until", "parse"]);
    let deadline = Instant::now() + Duration::from_secs(180);
    let mut seen = false;
    while Instant::now() < deadline {
        if spilled() {
            seen = true;
            break;
        }
        if child.try_wait().expect("查询子进程").is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(2));
    }
    let running = child.try_wait().expect("查询子进程").is_none();
    let _ = child.kill();
    let _ = child.wait();
    assert!(seen && running, "须在 IR 暂存之后、提交之前杀掉解析进程");
    assert!(spilled(), "被杀的进程没有机会清掉 IR 暂存");
    let markers = [MARK, FILE];
    for dir in [sandbox.data(), sandbox.keys(), sandbox.tmp()] {
        assert_no_plaintext(&dir, &markers);
    }

    let parse = sandbox.json_data(&["parse", "run", "--until", "parse"]);
    assert_eq!(parse["done"], 1);
    assert!(!spilled(), "下一次运行清掉遗留的 IR 暂存");
    let preview = sandbox.json_data(&["doc", "show", &doc, "--content"]);
    assert!(preview["content"].to_string().contains(MARK));
    for dir in [sandbox.data(), sandbox.keys(), sandbox.tmp()] {
        assert_no_plaintext(&dir, &markers);
    }
}
