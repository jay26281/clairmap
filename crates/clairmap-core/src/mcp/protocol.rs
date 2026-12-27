//! JSON-RPC 逐行传输、版本协商和取消通知。

use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};

use clairmap_contracts::cli::{CommandAdvice, ErrorCode};
use serde_json::{Value, json};
use zeroize::{Zeroize, Zeroizing};

use super::tools::{self, Service};
use crate::{CommandError, Engine};

const VERSION: &str = "2026-07-28";
const LEGACY: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";
const CAPABILITIES_KEY: &str = "io.modelcontextprotocol/clientCapabilities";
const SERVER_INFO_KEY: &str = "io.modelcontextprotocol/serverInfo";
const MAX_FRAME: usize = 2 * 1024 * 1024;
const MAX_QUEUED: usize = 8;
const DENIED: i32 = 5001;

fn is_id(id: &Value) -> bool {
    id.is_string() || id.is_i64() || id.is_u64()
}

fn info() -> Value {
    json!({"name":"clairmap", "version":env!("CARGO_PKG_VERSION")})
}

fn response(id: &Value, mut result: Value, modern: bool) -> Value {
    if modern {
        result["resultType"] = json!("complete");
        result["_meta"] = json!({ SERVER_INFO_KEY: info() });
    }
    json!({"jsonrpc":"2.0", "id":id, "result":result})
}

fn failure(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0", "id":id, "error":{"code":code,"message":message}})
}

fn access_error(id: &Value, error: CommandError) -> Value {
    let mut output = failure(id, DENIED, &error.message);
    output["error"]["data"] = json!({"code":error.code});
    output
}

fn tool_error(error: CommandError, upgrade_advice: &[CommandAdvice]) -> Value {
    let mut safe = json!({"code":error.code,"message":error.message});
    // 打不开库的那几种在 tools 里已经换成固定文字。
    if let Some(advice) = error.advice
        && (error.code == ErrorCode::EntityIdSplit || advice.code.starts_with("database."))
    {
        safe["advice"] = json!(advice);
    }
    if !upgrade_advice.is_empty() {
        safe["upgrade_advice"] = json!(upgrade_advice);
    }
    json!({"isError":true, "content":[{"type":"text", "text":safe.to_string()}]})
}

#[derive(Default, PartialEq, Eq)]
enum Legacy {
    #[default]
    New,
    Initialize,
    Ready,
}

#[derive(Default)]
struct Lifecycle {
    legacy: Legacy,
}

impl Lifecycle {
    fn message(&mut self, service: &mut Service<'_>, input: Frame) -> Option<Value> {
        let Frame {
            mut value,
            cancelled,
            duplicate,
        } = input;
        let id = value
            .get("id")
            .filter(|id| is_id(id))
            .cloned()
            .unwrap_or(Value::Null);
        let call = value.get("method").and_then(Value::as_str) == Some("tools/call");
        let valid = value["jsonrpc"] == "2.0"
            && value.get("method").is_some_and(Value::is_string)
            && (value.get("id").is_none() || !id.is_null());
        let invalid_params = value
            .get("params")
            .is_some_and(|params| !params.is_object());
        let params = value
            .as_object_mut()
            .and_then(|frame| frame.remove("params"))
            .unwrap_or_else(|| json!({}));
        let mut upgrade_advice = Vec::new();
        if !valid || duplicate || invalid_params {
            if call {
                let _ = service.call(
                    params,
                    Some(ErrorCode::Usage),
                    &cancelled,
                    &mut upgrade_advice,
                );
            }
            return if valid && id.is_null() {
                None
            } else {
                Some(failure(
                    &id,
                    if invalid_params { -32602 } else { -32600 },
                    "无效的 JSON-RPC 请求",
                ))
            };
        }
        let method = value["method"].as_str()?;
        if id.is_null() {
            if method == "notifications/initialized" && self.legacy == Legacy::Initialize {
                self.legacy = Legacy::Ready;
            } else if call {
                let _ = service.call(
                    params,
                    Some(ErrorCode::Usage),
                    &cancelled,
                    &mut upgrade_advice,
                );
            }
            return None;
        }

        let modern = method == "server/discover" || params["_meta"].get(VERSION_KEY).is_some();
        if modern {
            let version = params["_meta"][VERSION_KEY].as_str();
            let error = if let Some(version) = version.filter(|version| date_version(version)) {
                if version != VERSION {
                    let mut error = failure(&id, -32022, "Unsupported protocol version");
                    error["error"]["data"] = json!({"requested":version, "supported":[VERSION]});
                    Some(error)
                } else if !params["_meta"][CAPABILITIES_KEY].is_object() {
                    Some(failure(&id, -32602, "缺少协议客户端能力"))
                } else {
                    None
                }
            } else {
                Some(failure(&id, -32602, "缺少有效的 MCP 协议版本"))
            };
            if let Some(error) = error {
                if call {
                    let _ = service.call(
                        params,
                        Some(ErrorCode::Usage),
                        &cancelled,
                        &mut upgrade_advice,
                    );
                }
                return Some(error);
            }
        }
        let reply = match method {
            "server/discover" => match service.check_access() {
                Ok(_) => response(
                    &id,
                    json!({"supportedVersions":[VERSION], "capabilities":{"tools":{}}}),
                    true,
                ),
                Err(error) => access_error(&id, error),
            },
            "initialize" if !modern && self.legacy == Legacy::New => match service.check_access() {
                Err(error) => access_error(&id, error),
                Ok(_) => match negotiate(&params) {
                    Some(version) => {
                        self.legacy = Legacy::Initialize;
                        response(
                            &id,
                            json!({
                                "protocolVersion":version, "capabilities":{"tools":{}}, "serverInfo":info()
                            }),
                            false,
                        )
                    }
                    None => failure(&id, -32602, "无效的 MCP 握手参数"),
                },
            },
            "ping" => response(&id, json!({}), modern),
            "tools/list" | "tools/call" if !modern && self.legacy != Legacy::Ready => {
                if call {
                    let _ = service.call(
                        params,
                        Some(ErrorCode::Denied),
                        &cancelled,
                        &mut upgrade_advice,
                    );
                }
                failure(&id, -32602, "请先完成 MCP 握手或提供有效的逐请求版本元数据")
            }
            "tools/list" => match service.check_access() {
                Err(error) => access_error(&id, error),
                Ok(_) if params.get("cursor").is_some() => failure(&id, -32602, "工具列表只有一页"),
                Ok(_) => response(&id, tools::list(), modern),
            },
            "tools/call" => {
                let valid = tools::valid_call(&params);
                match service.call(params, None, &cancelled, &mut upgrade_advice) {
                    Ok(result) => response(&id, result, modern),
                    Err(error) if !valid && error.code == ErrorCode::Usage => {
                        failure(&id, -32602, "无效的 MCP 工具名或调用形态")
                    }
                    Err(error) => response(&id, tool_error(error, &upgrade_advice), modern),
                }
            }
            _ => failure(&id, -32601, "MCP 方法未开放"),
        };
        (!cancelled.load(Ordering::Relaxed)).then_some(reply)
    }
}

fn date_version(version: &str) -> bool {
    version.len() == 10
        && version.bytes().enumerate().all(|(index, ch)| {
            if matches!(index, 4 | 7) {
                ch == b'-'
            } else {
                ch.is_ascii_digit()
            }
        })
}

fn negotiate(params: &Value) -> Option<&str> {
    let offered = params.get("protocolVersion")?.as_str()?;
    if !date_version(offered)
        || !params["capabilities"].is_object()
        || !params["clientInfo"]["name"].is_string()
        || !params["clientInfo"]["version"].is_string()
    {
        return None;
    }
    Some(if LEGACY.contains(&offered) {
        offered
    } else {
        LEGACY[0]
    })
}

type Inflight = Mutex<HashMap<String, Arc<AtomicBool>>>;

struct Frame {
    value: Value,
    cancelled: Arc<AtomicBool>,
    duplicate: bool,
}

enum Input {
    Frame(Frame),
    InvalidJson,
    Io(io::Error),
}

enum ReadFrame {
    End,
    Complete,
    Oversized,
}

fn read_frame(reader: &mut impl BufRead, line: &mut Vec<u8>) -> io::Result<ReadFrame> {
    line.zeroize();
    let mut oversized = false;
    loop {
        let buffer = reader.fill_buf()?;
        if buffer.is_empty() {
            return Ok(if oversized {
                ReadFrame::Oversized
            } else if line.is_empty() {
                ReadFrame::End
            } else {
                ReadFrame::Complete
            });
        }
        let end = buffer.iter().position(|&byte| byte == b'\n');
        let len = end.map_or(buffer.len(), |end| end + 1);
        if !oversized {
            oversized = line.len() + len > MAX_FRAME;
            if !oversized {
                line.extend_from_slice(&buffer[..len]);
            }
        }
        reader.consume(len);
        if end.is_some() {
            return Ok(if oversized {
                ReadFrame::Oversized
            } else {
                ReadFrame::Complete
            });
        }
    }
}

fn read_input(mut stdin: impl BufRead, sender: mpsc::SyncSender<Input>, inflight: Arc<Inflight>) {
    let mut line = Zeroizing::new(Vec::new());
    loop {
        let input = match read_frame(&mut stdin, &mut line) {
            Ok(ReadFrame::End) => break,
            Ok(ReadFrame::Oversized) => Input::InvalidJson,
            Err(error) => {
                let _ = sender.send(Input::Io(error));
                break;
            }
            Ok(ReadFrame::Complete) => match serde_json::from_slice::<Value>(&line) {
                Err(_) => Input::InvalidJson,
                Ok(value) => {
                    if value["jsonrpc"] == "2.0"
                        && value.get("id").is_none()
                        && value["method"] == "notifications/cancelled"
                    {
                        if let Some(id) = value["params"].get("requestId").filter(|id| is_id(id))
                            && let Some(cancel) = inflight
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner)
                                .get(&id.to_string())
                        {
                            cancel.store(true, Ordering::Relaxed);
                        }
                        continue;
                    }
                    let cancelled = Arc::new(AtomicBool::new(false));
                    let mut duplicate = false;
                    if value["jsonrpc"] == "2.0"
                        && value.get("method").is_some_and(Value::is_string)
                        && let Some(id) = value.get("id").filter(|id| is_id(id))
                    {
                        let mut pending = inflight.lock().unwrap_or_else(PoisonError::into_inner);
                        match pending.entry(id.to_string()) {
                            std::collections::hash_map::Entry::Occupied(_) => duplicate = true,
                            std::collections::hash_map::Entry::Vacant(slot) => {
                                slot.insert(Arc::clone(&cancelled));
                            }
                        }
                    }
                    Input::Frame(Frame {
                        value,
                        cancelled,
                        duplicate,
                    })
                }
            },
        };
        if sender.send(input).is_err() {
            break;
        }
    }
}

pub(super) fn serve(engine: Engine, profile: Option<&str>) -> io::Result<()> {
    let inflight = Arc::new(Inflight::default());
    let (sender, receiver) = mpsc::sync_channel(MAX_QUEUED);
    let read_pending = Arc::clone(&inflight);
    std::thread::Builder::new()
        .spawn(move || read_input(io::stdin().lock(), sender, read_pending))?;
    let mut stdout = io::stdout().lock();
    let mut service = Service::new(engine, profile);
    let mut lifecycle = Lifecycle::default();
    for input in receiver {
        let output = match input {
            Input::Io(error) => return Err(error),
            Input::InvalidJson => Some(failure(&Value::Null, -32700, "无法读取 MCP JSON 消息")),
            Input::Frame(frame) => {
                let id = frame
                    .value
                    .get("id")
                    .filter(|id| is_id(id))
                    .map(Value::to_string);
                let cancelled = Arc::clone(&frame.cancelled);
                let output = lifecycle.message(&mut service, frame);
                if let Some(id) = id {
                    let mut pending = inflight.lock().unwrap_or_else(PoisonError::into_inner);
                    if pending
                        .get(&id)
                        .is_some_and(|flag| Arc::ptr_eq(flag, &cancelled))
                    {
                        pending.remove(&id);
                    }
                }
                output.filter(|_| !cancelled.load(Ordering::Relaxed))
            }
        };
        if let Some(output) = output {
            serde_json::to_writer(&mut stdout, &output)?;
            stdout.write_all(b"\n")?;
            stdout.flush()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ers_005_tool_error_carries_split_successors() {
        use clairmap_contracts::cli::CommandAdvice;

        let successor = "ent_00000000000000000000000000000001";
        let error = CommandError::new(
            ErrorCode::EntityIdSplit,
            format!("这个编号已经拆分，请用 {successor}"),
        )
        .with_advice(
            CommandAdvice::new("entity.use_split_successor", "可打开新编号的详情核对证据。")
                .with_param("successor_entity_ids", json!([successor])),
        );
        let tool = tool_error(tools::command_error("entity.show", error), &[]);
        let payload: Value =
            serde_json::from_str(tool["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(tool["isError"], true);
        assert_eq!(payload["code"], "ENTITY_ID_SPLIT");
        assert_eq!(
            payload["message"],
            format!("这个编号已经拆分，请用 {successor}")
        );
        assert_eq!(
            payload["advice"]["params"]["successor_entity_ids"],
            json!([successor])
        );
    }

    #[test]
    fn nfr_006_tool_error_tells_database_problems_apart_without_paths() {
        for (code, kind, says) in [
            (ErrorCode::Conflict, "database.newer", "升级程序"),
            (ErrorCode::Internal, "database.backup_failed", "没有改动"),
            (ErrorCode::Integrity, "database.damaged", "doctor"),
        ] {
            let error = CommandError::new(code, "D:/虚构/project.db 打不开")
                .with_advice(CommandAdvice::new(kind, "备份放在 D:/虚构/backups"));
            let text =
                tool_error(tools::command_error("finding.list", error), &[])["content"][0]["text"]
                    .to_string();
            assert!(text.contains(kind) && text.contains(says), "{text}");
            assert!(!text.contains("虚构"), "不给本机路径：{text}");
        }
    }

    #[test]
    fn llm_006_mcp_error_keeps_upgrade_advice_separate() {
        use clairmap_contracts::llm_cmd::LlmModelDictionaryUpgrade;

        let error = CommandError::new(ErrorCode::EntityIdSplit, "编号已拆分").with_advice(
            CommandAdvice::new("entity.use_split_successor", "核对新编号"),
        );
        let upgrade = LlmModelDictionaryUpgrade::first_advice(1, "project");
        let tool = tool_error(error, std::slice::from_ref(&upgrade));
        let payload: Value =
            serde_json::from_str(tool["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(payload["advice"]["code"], "entity.use_split_successor");
        assert_eq!(payload["upgrade_advice"], json!([upgrade]));
    }

    #[test]
    fn mcp_001_cancel_notification_marks_only_the_matching_pending_request() {
        let input = concat!(
            r#"{"jsonrpc":"2.0","method":"tools/call","id":"1"}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"tools/call","id":1}"#,
            "\n",
            r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":"1"}}"#,
            "\n",
        );
        let (sender, receiver) = mpsc::sync_channel(4);
        read_input(input.as_bytes(), sender, Arc::new(Inflight::default()));
        let frames: Vec<_> = receiver.into_iter().collect();
        assert_eq!(frames.len(), 2);
        assert!(
            matches!(&frames[0], Input::Frame(frame) if frame.cancelled.load(Ordering::Relaxed))
        );
        assert!(
            matches!(&frames[1], Input::Frame(frame) if !frame.cancelled.load(Ordering::Relaxed))
        );
    }
}
