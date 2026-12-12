//! M1 的运行日志与明文落盘检查。问答只连本机的虚构模型端点。

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use common::{Sandbox, write_file};
use serde_json::{Value, json};

const BODY: &str = "M1虚构正文标记V42K";
const NAME: &str = "M1虚构文件标记W72J.txt";
const DIRECTORY: &str = "M1虚构目录标记U12P";
const QUESTION: &str = "M1虚构问题标记X58D";
const ANSWER: &str = "M1虚构答案标记Z36F";
const KEY: &str = "fixture-api-key-scan-K43G";
const SECRET: &str = "AKIAIOSFODNN7EXAMPLE";

fn model_request(stream: &mut TcpStream) -> Value {
    stream
        .set_read_timeout(Some(Duration::from_secs(15)))
        .unwrap();
    let mut reader = BufReader::new(stream);
    let mut length = None;
    let mut has_key = false;
    loop {
        let mut line = String::new();
        assert_ne!(reader.read_line(&mut line).expect("读取 HTTP 头"), 0);
        let line = line.trim();
        if line.is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse::<usize>().ok();
            }
            if name.eq_ignore_ascii_case("authorization") {
                has_key = value.trim().strip_prefix("Bearer ") == Some(KEY);
            }
        }
    }
    assert!(has_key, "虚构 API Key 必须实际发给测试模型");
    let mut body = vec![
        0;
        length
            .filter(|len| *len <= 1024 * 1024)
            .expect("HTTP 正文长度")
    ];
    reader.read_exact(&mut body).expect("读取模型请求");
    serde_json::from_slice(&body).expect("模型请求是 JSON")
}

fn response(request: &Value) -> (&'static str, String) {
    let citation = request["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message["role"] == "tool")
        .filter_map(|message| serde_json::from_str::<Value>(message["content"].as_str()?).ok())
        .find_map(|packet| {
            let record = packet["records"]
                .as_array()?
                .iter()
                .find(|r| r.to_string().contains(BODY))?;
            record["citation_id"].as_str().map(str::to_owned)
        });
    if request["stream"] == true {
        let citation = citation.expect("最终模型请求应包含检索正文的引用");
        let text = format!(
            "{}\n{}\n",
            json!({"type":"segment","text":ANSWER,"citation_ids":[citation]}),
            json!({"type":"end","kind":"answered"})
        );
        let payload =
            json!({"choices":[{"index":0,"delta":{"content":text},"finish_reason":null}]});
        let stop = json!({"choices":[{"index":0,"delta":{},"finish_reason":"stop"}]});
        return (
            "text/event-stream",
            format!("data: {payload}\n\ndata: {stop}\n\ndata: [DONE]\n\n"),
        );
    }
    let message = if citation.is_some() {
        json!({"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"完成规划"}}]})
    } else {
        let args = json!({"query":BODY}).to_string();
        json!({"choices":[{"finish_reason":"tool_calls","message":{"role":"assistant","tool_calls":[
            {"type":"function","id":"call_fixture","function":{"name":"search_project-text","arguments":args}}
        ]}}]})
    };
    ("application/json", message.to_string())
}

fn run_model(listener: TcpListener) {
    listener.set_nonblocking(true).unwrap();
    let until = Instant::now() + Duration::from_secs(45);
    loop {
        let mut stream = match listener.accept() {
            Ok((stream, _)) => stream,
            Err(error)
                if error.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < until =>
            {
                thread::sleep(Duration::from_millis(5));
                continue;
            }
            Err(_) => panic!("没有收到完整的模型调用"),
        };
        let request = model_request(&mut stream);
        let (kind, body) = response(&request);
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
            .expect("写入虚构模型响应");
        if request["stream"] == true {
            break;
        }
    }
}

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
fn log_004_sec_006_import_parse_preview_search_and_qa_leave_no_plaintext() {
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

    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).expect("启动回环模型");
    let url = format!("http://{}/v1", listener.local_addr().unwrap());
    let model = thread::spawn(move || run_model(listener));
    sandbox
        .run_stdin(
            &[
                "llm",
                "config-add",
                "fixture",
                "--protocol",
                "openai",
                "--base-url",
                &url,
                "--model",
                "fixture-model",
                "--tier",
                "1",
                "--api-key-stdin",
                "--json",
            ],
            KEY.as_bytes(),
        )
        .success();
    let conversation = sandbox.json_data(&["qa", "create"]);
    let conversation = conversation["conversation_id"].as_str().unwrap();
    let asked = sandbox
        .run_stdin(
            &[
                "qa",
                "ask",
                conversation,
                "--stdin",
                "--config",
                "fixture",
                "--json",
            ],
            QUESTION.as_bytes(),
        )
        .success()
        .data();
    model.join().unwrap();
    assert_eq!(asked["status"], "completed");
    assert!(asked["answer"].to_string().contains(ANSWER));
    assert!(
        asked["citations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|cite| cite["document_id"] == doc)
    );

    let entries = logs(&sandbox);
    for command in [
        "import",
        "parse.run",
        "extract.run",
        "doc.show",
        "search.text",
        "qa.ask",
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
    let markers = [BODY, NAME, DIRECTORY, QUESTION, ANSWER, KEY, SECRET, &url];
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
    let result = sandbox.import(&[&missing], &[]);
    assert_eq!(result.error_code(), "NOT_FOUND");
    let entries = logs(&sandbox);
    assert_eq!(entries.len(), count + 1);
    let warning = entries.last().unwrap();
    assert_eq!(warning["level"], "warn");
    assert_eq!(warning["fields"]["error_class"], "NOT_FOUND");
    assert_no_plaintext(&sandbox.data().join("logs"), &[NAME]);

    sandbox.json_data(&["config", "set", "log.level", "error"]);
    let result = sandbox.import(&[&missing], &[]);
    assert_eq!(result.error_code(), "NOT_FOUND");
    assert_eq!(logs(&sandbox).len(), entries.len());
}
