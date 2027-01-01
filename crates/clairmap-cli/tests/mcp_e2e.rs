//! 脚本化客户端通过真实进程验证 stdio 与本机授权。

mod common;
#[path = "mcp_e2e/registered.rs"]
mod registered;
#[path = "mcp_e2e/template_drop.rs"]
mod template_drop;

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use common::{Sandbox, assert_matches_schema, split_entity_pair, write_file};
use serde_json::{Value, json};

const TIMEOUT: Duration = Duration::from_secs(30);
const PROFILE: &str = "scripted";
const LEGACY: &str = "2025-11-25";
const MODERN: &str = "2026-07-28";

struct Client {
    process: Child,
    input: Option<ChildStdin>,
    output: Receiver<Value>,
    next: u64,
    modern: bool,
}

impl Client {
    fn start(sandbox: &Sandbox, profile: &str, modern: bool) -> Self {
        let mut process = sandbox
            .command(&["mcp", "--client", profile])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("启动真实 MCP 服务");
        let input = process.stdin.take();
        let stdout = process.stdout.take().expect("服务输出");
        let (sender, output) = mpsc::sync_channel(4);
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                let line = line.expect("消息流");
                let message = serde_json::from_str(&line).expect("stdout 只有协议消息");
                if sender.send(message).is_err() {
                    break;
                }
            }
        });
        Self {
            process,
            input,
            output,
            next: 1,
            modern,
        }
    }

    fn send(&mut self, message: Value) {
        let stdin = self.input.as_mut().expect("服务输入");
        writeln!(stdin, "{message}").expect("写 MCP 消息");
        stdin.flush().expect("交付 MCP 消息");
    }

    fn request(&mut self, method: &str, mut params: Value) -> Value {
        if self.modern {
            params["_meta"] = json!({
                "io.modelcontextprotocol/protocolVersion": MODERN,
                "io.modelcontextprotocol/clientCapabilities": {},
                "io.modelcontextprotocol/clientInfo":{"name":"self-reported", "version":"1.0"}
            });
        }
        let id = self.next;
        self.next += 1;
        self.send(json!({"jsonrpc":"2.0", "id":id, "method":method, "params":params}));
        let response = self.output.recv_timeout(TIMEOUT).expect("收到 MCP 结果");
        assert_eq!(response["id"], id);
        assert_eq!(response["jsonrpc"], "2.0");
        response
    }

    fn handshake(&mut self) -> Value {
        if self.modern {
            return self.request("server/discover", json!({}));
        }
        let result = self.request(
            "initialize",
            json!({
                "protocolVersion": LEGACY, "clientInfo": {"name": "self-reported", "version":"1.0"},
                "capabilities": {}
            }),
        );
        if result.get("result").is_some() {
            self.send(json!({"jsonrpc":"2.0", "method":"notifications/initialized"}));
        }
        result
    }

    fn tool(&mut self, name: &str, params: Value) -> Value {
        let result = self.request("tools/call", json!({"name":name,"arguments":params}));
        assert!(result["result"].is_object(), "工具调用走 MCP 结果通道");
        result["result"].clone()
    }

    fn data(&mut self, name: &str, args: Value) -> Value {
        let result = self.tool(name, args);
        let output = &result["structuredContent"];
        assert_eq!(output["untrusted"], true);
        let fallback: Value =
            serde_json::from_str(result["content"][0]["text"].as_str().expect("兼容文本"))
                .expect("文本是同一 JSON 对象");
        assert_eq!(&fallback, output);
        output["data"].clone()
    }

    fn denied(&mut self, name: &str, arguments: Value) {
        let result = self.tool(name, arguments);
        assert_eq!(result["isError"], true);
        let packet: Value =
            serde_json::from_str(result["content"][0]["text"].as_str().expect("固定错误文本"))
                .expect("工具错误");
        assert_eq!(packet["code"], "DENIED");
        assert!(result.get("structuredContent").is_none());
    }

    fn finish(mut self) {
        drop(self.input.take());
        let deadline = Instant::now() + TIMEOUT;
        loop {
            if let Some(status) = self.process.try_wait().expect("查询服务退出状态") {
                assert!(status.success(), "服务在输入流关闭后正常退出");
                break;
            }
            assert!(Instant::now() < deadline, "标准输入已关闭，服务应退出");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(self.output.try_recv().is_err(), "通知不应收到回复");
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

fn setup(sandbox: &Sandbox) -> (String, String) {
    sandbox.init();
    let list = sandbox.run(&["project", "list", "--json"]).data();
    let allowed = list["current_id"].as_str().expect("缺省项目").to_owned();
    let forbidden = sandbox
        .run(&[
            "project",
            "create",
            "--company-name",
            "隔离示例公司",
            "--short-name",
            "隔离示例",
            "--json",
        ])
        .data()["id"]
        .as_str()
        .expect("另一个项目")
        .to_owned();
    let root = sandbox.src().canonicalize().expect("导入根");
    let config = format!(
        "[mcp.clients.{PROFILE}]\nprojects = [{allowed:?}]\nroots = [{}]\n\n[mcp.clients.other]\nprojects = [{forbidden:?}]\n",
        json!(root),
    );
    fs::write(sandbox.data().join("config.toml"), config).expect("配置本地授权");
    (allowed, forbidden)
}

fn enable(sandbox: &Sandbox) {
    let engine = sandbox.engine();
    let params = json!({"key":"mcp.plaintext_confirmed", "value":"true"});
    let confirmation = engine
        .human_confirmation("config.set", &params)
        .expect("读取确认说明")
        .expect("要求人确认");
    assert!(
        confirmation
            .text
            .contains("数据将以明文提供给所连接的客户端")
    );
    assert!(confirmation.text.contains("云端"));
    engine
        .run_command_confirmed_by_human("config.set", confirmation.params)
        .expect("保存确认");
}

#[test]
// REQ: MCP-002
// REQ: MCP-004
// REQ: MCP-005
// REQ: MCP-006
// REQ: MCP-008
fn mcp_001_stdio_handshake_tool_schemas_plaintext_and_audit() {
    let sandbox = Sandbox::new("mcp-stdio");
    let (allowed, forbidden) = setup(&sandbox);
    let refused = sandbox.run_stdin(
        &["config", "set", "mcp.plaintext_confirmed", "true", "--json"],
        b"yes\n",
    );
    assert!(refused.code != 0);
    assert_eq!(
        sandbox.run(&["mcp", "--status", "--json"]).data()["plaintext_confirmed"],
        false
    );

    let mut unconfirmed = Client::start(&sandbox, PROFILE, false);
    let response = unconfirmed.handshake();
    assert_eq!(response["error"]["data"]["code"], "DENIED");
    assert!(
        response["error"]["message"]
            .as_str()
            .expect("启动说明")
            .contains("尚未确认")
    );
    unconfirmed.finish();

    enable(&sandbox);
    assert_eq!(
        sandbox.run(&["mcp", "--status", "--json"]).data()["plaintext_confirmed"],
        true
    );
    sandbox
        .run(&["config", "set", "display.mask_secrets", "true"])
        .success();
    let mut client = Client::start(&sandbox, PROFILE, false);
    assert_eq!(client.handshake()["result"]["protocolVersion"], LEGACY);
    client.send(
        json!({"jsonrpc":"2.0", "method":"notifications/cancelled","params":{"requestId":9999}}),
    );
    let list = client.request("tools/list", json!({}));
    let tools = list["result"]["tools"].as_array().expect("工具列表");
    let names: Vec<_> = tools
        .iter()
        .filter_map(|spec| spec["name"].as_str())
        .collect();
    assert_eq!(
        names,
        [
            "add_note",
            "finding_marks",
            "finding_show",
            "finding_stats",
            "get_entities",
            "get_findings",
            "get_relations",
            "ingest_path",
            "job_status",
            "list_projects",
            "llm_dictionary_revoke_unknown",
            "llm_dictionary_undo_upgrade",
            "preview_block",
            "search"
        ]
    );
    for tool in tools {
        assert_eq!(tool["inputSchema"]["type"], "object");
        assert_eq!(
            tool["outputSchema"]["properties"]["untrusted"]["const"],
            true
        );
        if matches!(tool["name"].as_str(), Some("get_findings" | "finding_show")) {
            let schema = &tool["outputSchema"]["properties"]["data"];
            assert!(schema["$defs"]["FindingSubject"].is_object());
            assert!(!schema.to_string().contains("document_places"));
            assert!(!schema.to_string().contains("FindingDocumentPlaces"));
            assert!(!schema.to_string().contains("places_incomplete"));
        }
    }
    let projects = client.data("list_projects", json!({"destroyed":true}));
    assert_matches_schema("cli.project-list", &projects);
    assert_eq!(projects["projects"].as_array().expect("授权项目").len(), 1);
    assert_eq!(projects["projects"][0]["id"], allowed);
    client.denied("get_entities", json!({"project":forbidden}));
    client.denied("add_note", json!({"project":allowed,"from_clipboard":true}));

    let marker = "mcp-fixture-plain-9276";
    let note = client.data(
        "add_note",
        json!({"project":allowed,"text":marker,"no_parse":true}),
    );
    assert_matches_schema("cli.note-add-result", &note);
    let search = client.data("search", json!({"project":allowed,"query":marker}));
    assert!(search.to_string().contains(marker));
    assert_matches_schema("cli.search-project-text", &search);
    let anchor: clairmap_contracts::location::SourceLocation =
        serde_json::from_value(search["hits"][0]["location"].clone()).expect("检索结果的原文位置");
    let locate = clairmap_contracts::location::DocLocateParams::from_location(&anchor)
        .expect("可复核的锚点");
    let preview = client.data(
        "preview_block",
        serde_json::to_value(locate).expect("定位参数"),
    );
    assert!(preview.to_string().contains(marker));
    assert_matches_schema("cli.doc-locate", &preview);
    let rel = client.data("get_relations", json!({"project":allowed}));
    assert_matches_schema("cli.relation-list", &rel);
    let findings = client.data("get_findings", json!({"project":allowed}));
    assert_matches_schema("cli.finding-list", &findings);
    let invalid_cursor = client.tool(
        "get_findings",
        json!({"project":allowed, "cursor":"invalid-cursor"}),
    );
    assert_eq!(invalid_cursor["isError"], true);
    let error: Value = serde_json::from_str(invalid_cursor["content"][0]["text"].as_str().unwrap())
        .expect("风险发现游标的固定错误");
    assert_eq!(error["code"], "USAGE");
    assert_eq!(error["message"], "风险发现列表游标无效，请从第一页重新翻");
    let unknown = client.request(
        "tools/call",
        json!({"name":"finding_decide","arguments":{}}),
    );
    assert_eq!(unknown["error"]["code"], -32602);
    client.finish();

    let audit = sandbox
        .run(&[
            "log", "query", "--global", "--action", "mcp_call", "--via", "mcp", "--json",
        ])
        .data();
    let events = audit["events"].as_array().expect("审计记录");
    assert_eq!(
        events
            .iter()
            .filter(|event| event["detail"]["stage"] == "finished")
            .count(),
        10
    );
    assert!(
        events
            .iter()
            .all(|event| event["detail"]["caller"] == PROFILE)
    );
    assert!(
        events
            .iter()
            .any(|event| event["outcome"] == "denied" && event["detail"]["tool"] == "get_entities")
    );
    assert!(events.iter().any(|event| {
        event["detail"]["tool"] == "search"
            && event["detail"]["return_level"] == "plaintext"
            && event["detail"]["return_bytes"]
                .as_u64()
                .is_some_and(|n| n > 0)
    }));
    assert!(!audit.to_string().contains(marker));
    assert!(events.iter().any(|event| event["outcome"] == "failure"
        && event["detail"]["tool"] == "unregistered"));
    sandbox.run(&["log", "verify", "--json"]).success();
}

#[test]
fn mcp_006_findings_keep_paths_local_in_actual_replies() {
    let Some(worker) = std::env::var_os("CLAIRMAP_TEST_PROD_WORKER_EXE") else {
        eprintln!("跳过：未设置 CLAIRMAP_TEST_PROD_WORKER_EXE");
        return;
    };
    let sandbox = Sandbox::with_worker("mcp-finding-places", std::path::Path::new(&worker));
    let (project, _) = setup(&sandbox);
    enable(&sandbox);
    let body = "[portal]\nuser=portal_operator\npassword=Lp6!Dvz-summer\n";
    for name in ["a.ini", "b.ini"] {
        write_file(&sandbox.src(), name, body.as_bytes());
    }
    sandbox.json_data(&[
        "import",
        "--project",
        &project,
        "--until",
        "graph",
        "--on-duplicate",
        "append",
        &common::path_arg(&sandbox.src()),
    ]);
    sandbox.json_data(&["finding", "run", "--all", "--project", &project]);
    let local = sandbox.json_data(&["finding", "list", "--project", &project]);
    let found = local["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["document_places"][0]["place_count"] == 2)
        .expect("本机有多出处发现");
    let id = &found["id"];
    let mut client = Client::start(&sandbox, PROFILE, false);
    assert_eq!(client.handshake()["result"]["protocolVersion"], LEGACY);
    let list = client.data("get_findings", json!({"project":project}));
    assert!(
        list["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == *id)
    );
    let detail = client.data("finding_show", json!({"project":project,"id":id}));
    assert_eq!(detail["finding"]["id"], *id);
    let root_json = json!(sandbox.src()).to_string();
    for result in [&list, &detail] {
        let text = result.to_string();
        for key in [
            "document_places",
            "places_incomplete",
            "place_count",
            "import_places",
        ] {
            assert!(!text.contains(key));
        }
        assert!(!text.contains(root_json.trim_matches('"')));
    }
    client.finish();
}

#[test]
// REQ: MCP-001
// REQ: MCP-007
fn mcp_003_modern_stdio_scoped_path_and_base64_jobs() {
    let sandbox = Sandbox::new("mcp-import");
    let (allowed, forbidden) = setup(&sandbox);
    enable(&sandbox);
    let outside = sandbox.root().join("outside.txt");
    fs::write(&outside, b"outside").expect("越界测试样本");
    let inside = write_file(&sandbox.src(), "inside.txt", b"test input");
    let mut client = Client::start(&sandbox, PROFILE, true);

    let discovery = client.handshake();
    assert_eq!(discovery["result"]["resultType"], "complete");
    assert_eq!(discovery["result"]["supportedVersions"][0], MODERN);
    client.send(
        json!({"jsonrpc":"2.0", "id":"incompatible", "method":"server/discover",
        "params":{"_meta":{"io.modelcontextprotocol/protocolVersion":"2099-01-01",
        "io.modelcontextprotocol/clientCapabilities":{}}}}),
    );
    let version_error = client.output.recv_timeout(TIMEOUT).expect("版本拒绝");
    assert_eq!(version_error["error"]["code"], -32022);
    assert_eq!(version_error["error"]["data"]["supported"][0], MODERN);
    client.denied("ingest_path", json!({"project":allowed,"paths":[outside]}));
    #[cfg(unix)]
    {
        let link = sandbox.src().join("alias.txt");
        std::os::unix::fs::symlink(&outside, &link).expect("测试根处链接");
        client.denied("ingest_path", json!({"project":allowed,"paths":[link]}));
    }
    let submitted = client.data(
        "ingest_path",
        json!({"project":allowed,"paths":[inside],"until":"none"}),
    );
    assert_matches_schema("mcp.job-accepted", &submitted);
    let job_id = submitted["job_id"].as_str().expect("路径导入任务 ID");
    client.denied("job_status", json!({"job_id":job_id,"project":forbidden}));
    let status = wait_for_job(&mut client, &allowed, job_id);
    assert_eq!(status["report"]["counts"]["imported"], 1);
    assert!(
        status["report"]["items"][0]["path"]
            .as_str()
            .is_some_and(|path| path.ends_with("inside.txt"))
    );

    let submitted = client.data("ingest_path", json!({
        "project":allowed,"file_name":"inline.txt","content_base64":"c21hbGwgZmlsZSBib2R5","until":"none"
    }));
    let job_id = submitted["job_id"].as_str().expect("内存导入任务 ID");
    let status = wait_for_job(&mut client, &allowed, job_id);
    assert_eq!(status["report"]["counts"]["imported"], 1);
    assert_eq!(
        status["report"]["items"][0]["path"],
        "mcp-upload://inline.txt"
    );
    // 读法与命令行、桌面同一个参数（D201）：路径导入与小文件上传都登记，非法取值是用法错误。
    let listed = write_file(&sandbox.src(), "名单.txt", b"name\tnote\nalpha\tone\n");
    for arguments in [
        json!({"project":allowed,"paths":[listed],"until":"none","read_as":"table"}),
        json!({"project":allowed,"file_name":"上传名单.txt","content_base64":"YQliCmMJZAo=","until":"none","read_as":"table"}),
    ] {
        let submitted = client.data("ingest_path", arguments.clone());
        let job_id = submitted["job_id"].as_str().expect("导入任务 ID");
        let status = wait_for_job(&mut client, &allowed, job_id);
        let sum = &status["report"]["read_as"];
        assert_eq!(sum["requested"], "table");
        assert_eq!(
            (&sum["registered"], &sum["pending"]),
            (&json!(1), &json!(1))
        );
        let mut wrong = arguments;
        wrong["read_as"] = json!("csv");
        let refused = client.tool("ingest_path", wrong);
        assert_eq!(refused["isError"], true, "{refused}");
    }
    client.finish();

    // 逐请求元数据允许直接调用。自报名称相同的另一个进程仍使用自己获准的配置。
    let mut other = Client::start(&sandbox, "other", true);
    let listed = other.data("list_projects", json!({}));
    assert_eq!(listed["projects"][0]["id"], forbidden);
    assert_eq!(listed["projects"].as_array().expect("项目数组").len(), 1);
    other.denied("job_status", json!({"project":allowed}));
    other.finish();
    sandbox.run(&["log", "verify", "--json"]).success();
}

#[test]
fn ers_005_mcp_relation_read_carries_reassigned_entity_notice() {
    let sandbox = Sandbox::new("mcp-split-canonical");
    let (project, _) = setup(&sandbox);
    enable(&sandbox);
    let (_, id, successor) = split_entity_pair(&sandbox, true);
    let mut client = Client::start(&sandbox, PROFILE, false);
    assert_eq!(client.handshake()["result"]["protocolVersion"], LEGACY);
    let result = client.tool("get_relations", json!({"project":project,"entity":id}));
    let structured = &result["structuredContent"];
    let content = result["content"].as_array().unwrap();
    let fallback: Value = serde_json::from_str(content[0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(&fallback, structured);
    assert_eq!(structured["untrusted"], true);
    assert!(structured["data"]["items"].is_array());
    let notice = content[1]["text"].as_str().unwrap();
    assert!(notice.contains(&format!(
        "编号 {id} 在拆分时换了指向，原先那一方现在是 {successor}。"
    )));
    let result = client.tool(
        "get_relations",
        json!({"project":project,"entity":successor}),
    );
    let notice = result["content"][1]["text"].as_str().unwrap();
    assert!(notice.contains(&format!("编号 {successor} 涉及拆分，支持都在当前这一方。")));
    client.finish();
}

fn wait_for_job(client: &mut Client, project: &str, job: &str) -> Value {
    wait_for(client, project, job, "completed")
}

/// 等任务收尾，状态必须是 `expected`。
fn wait_for(client: &mut Client, project: &str, job: &str, expected: &str) -> Value {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        let status = client.data("job_status", json!({"project":project,"job_id":job}));
        assert_matches_schema("mcp.pipeline-status", &status);
        match status["job"]["state"].as_str() {
            Some(state) if state == expected => return status["job"].clone(),
            Some("running") => {}
            _ => panic!("导入应以 {expected} 收尾：{}", status["job"]),
        }
        assert!(Instant::now() < deadline, "任务应在时限内收尾");
        std::thread::sleep(Duration::from_millis(20));
    }
}

// REQ: MCP-002, MCP-005, MCP-008, LLM-006, SEC-011
#[test]
fn mcp_006_stdio_unknown_dictionary_revocation_is_scoped() {
    use clairmap_core::test_support::{
        seed_model_dictionary_source, seed_unknown_model_dictionary,
    };

    const TOOL: &str = "llm_dictionary_revoke_unknown";
    let sandbox = Sandbox::new("mcp-dictionary-scope");
    let (allowed, forbidden) = setup(&sandbox);
    enable(&sandbox);
    sandbox.json_data(&[
        "llm",
        "config-add",
        "fixture",
        "--protocol",
        "openai",
        "--base-url",
        "http://127.0.0.1:9/v1",
        "--model",
        "fixture",
        "--tier",
        "1",
    ]);
    for (modern, known) in [(false, "钟青岚"), (true, "初青岚")] {
        const UNKNOWN: &str = "钟若岚";
        let engine = sandbox.engine();
        let marker = format!("{known}\n{UNKNOWN}");
        let note = engine
            .run_command("note.add", json!({"text":marker,"no_parse":true}))
            .unwrap()
            .data;
        let document = note["document_id"].as_str().expect("测试笔记资料");
        seed_unknown_model_dictionary(&engine, &[UNKNOWN, known]);
        seed_model_dictionary_source(&engine, document, &marker, known);
        let hits = || {
            sandbox.json_data(&["extract", "run", "--doc", document]);
            sandbox.json_data(&[
                "mention",
                "list",
                "--doc",
                document,
                "--entity-type",
                "person",
            ])["items"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|row| row["rule"] == "dict/clairmap.model-dictionary.person")
                .map(|row| row["raw"].as_str().unwrap().to_owned())
                .collect::<std::collections::BTreeSet<_>>()
        };
        assert_eq!(
            hits(),
            [UNKNOWN.to_owned(), known.to_owned()].into_iter().collect()
        );
        let mut client = Client::start(&sandbox, PROFILE, modern);
        let handshake = client.handshake();
        assert!(handshake["result"].is_object());
        if modern {
            assert_eq!(handshake["result"]["supportedVersions"][0], MODERN);
        } else {
            assert_eq!(handshake["result"]["protocolVersion"], LEGACY);
        }
        let list = client.request("tools/list", json!({}));
        let tools = list["result"]["tools"].as_array().unwrap();
        let scoped = tools
            .iter()
            .find(|tool| tool["name"] == TOOL)
            .expect("公开局部撤销工具");
        assert!(
            scoped["description"]
                .as_str()
                .unwrap()
                .contains("清除未知来源登记")
        );
        let undo = tools
            .iter()
            .find(|tool| tool["name"] == "llm_dictionary_undo_upgrade")
            .expect("公开撤回升级停用工具");
        for tool in [scoped, undo] {
            let description = tool["description"].as_str().unwrap();
            assert!(description.contains(clairmap_contracts::llm_cmd::MODEL_DICTIONARY_REANALYSIS));
        }
        assert_eq!(
            scoped["inputSchema"]["properties"]["unknown_only"]["const"],
            true
        );
        assert!(tools.iter().all(|tool| !matches!(
            tool["name"].as_str(),
            Some("llm_dictionary-revoke" | "llm_dictionary_revoke")
        )));
        let denied = client.tool(TOOL, json!({"project":allowed,"unknown_only":true}));
        assert_eq!(denied["isError"], true);
        let packet: Value =
            serde_json::from_str(denied["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(packet["code"], "USAGE");
        client.denied(TOOL, json!({"project":allowed,"yes":true}));
        client.denied(
            TOOL,
            json!({"project":allowed,"unknown_only":false,"yes":true}),
        );
        client.denied(
            TOOL,
            json!({"project":forbidden,"unknown_only":true,"yes":true}),
        );
        for name in ["llm_dictionary-revoke", "llm_dictionary_revoke"] {
            let result = client.request(
                "tools/call",
                json!({"name":name,"arguments":{"project":allowed,"yes":true}}),
            );
            assert_eq!(result["error"]["code"], -32602);
        }
        let result = client.data(
            TOOL,
            json!({"project":allowed,"unknown_only":true,"yes":true}),
        );
        assert_eq!(
            result,
            json!({"revoked":false,"changed":true,"discarded_unknown":2,"stopped_unknown":1})
        );
        assert_eq!(hits(), [known.to_owned()].into_iter().collect());
        assert_eq!(
            client.data(
                TOOL,
                json!({"project":allowed,"unknown_only":true,"yes":true})
            ),
            json!({"revoked":false,"changed":false,"discarded_unknown":0,"stopped_unknown":0})
        );
        assert_eq!(hits(), [known.to_owned()].into_iter().collect());
        let undo = "llm_dictionary_undo_upgrade";
        let registered = tools
            .iter()
            .find(|tool| tool["name"] == undo)
            .expect("已登记撤回升级停用");
        assert_eq!(
            registered["inputSchema"]["properties"]["yes"]["const"],
            true
        );
        let unconfirmed = client.tool(undo, json!({"project":allowed}));
        assert_eq!(unconfirmed["isError"], true);
        client.denied(undo, json!({"project":forbidden,"yes":true}));
        assert_eq!(
            client.data(undo, json!({"project":allowed,"yes":true})),
            json!({"restored":0})
        );
        client.finish();
    }
    let events = sandbox.json_data(&[
        "log",
        "query",
        "--project",
        &allowed,
        "--action",
        "rule_change",
        "--via",
        "mcp",
    ]);
    let events = events["events"].as_array().unwrap();
    let (undo, events): (Vec<_>, Vec<_>) = events
        .iter()
        .partition(|event| event["detail"]["op"] == "model_dictionary_undo_upgrade");
    assert_eq!(undo.len(), 2);
    assert!(undo.iter().all(|event| event["detail"]["restored"] == 0));
    assert_eq!(events.len(), 4);
    for (event, (discarded, stopped)) in events.iter().zip([(0, 0), (2, 1), (0, 0), (2, 1)]) {
        assert_eq!(event["detail"]["op"], "model_dictionary_revoke_unknown");
        assert_eq!(event["detail"]["stopped"], stopped);
        assert_eq!(event["detail"]["unknown_discarded"], discarded);
        assert!(
            !["钟若岚", "钟青岚", "初青岚"]
                .iter()
                .any(|word| event.to_string().contains(word))
        );
    }
    let other = sandbox.json_data(&[
        "log",
        "query",
        "--project",
        &forbidden,
        "--action",
        "rule_change",
        "--via",
        "mcp",
    ]);
    assert_eq!(other["total"], 0);
    let global = sandbox.json_data(&[
        "log", "query", "--global", "--action", "mcp_call", "--via", "mcp",
    ]);
    assert!(
        global["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|event| event["detail"]["tool"] == TOOL
                && event["detail"]["error_class"] == "denied")
    );
}
