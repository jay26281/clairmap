//! 规划改流式：还在算就不断、分片拼回原样、服务不认字段时退着发。

use super::*;
use crate::modules::llm::qa::{self as protocol, ReadingWatch};
use crate::test_support::{IdleLimit, TurnElapsed};
use clairmap_contracts::llm_cmd::LlmProtocol;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

fn line(value: &Value) -> Vec<u8> {
    format!("data: {value}\n\n").into_bytes()
}

fn chunk(delta: Value, finish: Option<&str>) -> Vec<u8> {
    line(&json!({"choices":[{"index":0,"delta":delta,"finish_reason":finish}]}))
}

fn call_start(index: u64, id: &str, name: &str) -> Vec<u8> {
    chunk(
        json!({"tool_calls":[{"index":index,"id":id,"type":"function",
            "function":{"name":name,"arguments":""}}]}),
        None,
    )
}

fn call_more(index: u64, piece: &str) -> Vec<u8> {
    chunk(
        json!({"tool_calls":[{"index":index,"function":{"arguments":piece}}]}),
        None,
    )
}

fn done() -> Vec<u8> {
    b"data: [DONE]\n\n".to_vec()
}

/// 先是心跳与读提示进度，之后工具调用分片到达；有一块切在汉字的字节中间。
fn slow_tool_call() -> Vec<Vec<u8>> {
    let mut parts: Vec<Vec<u8>> = vec![b": ping\n\n".to_vec(); 5];
    for processed in 1..=5 {
        parts.push(line(
            &json!({"choices":[{"index":0,"delta":{},"finish_reason":null}],
            "prompt_progress":{"total":5,"processed":processed}}),
        ));
    }
    parts.push(call_start(0, "call1", "search_project-text"));
    let arguments = json!({"query":KEYWORD}).to_string();
    let split = arguments.find(KEYWORD).unwrap();
    parts.push(call_more(0, &arguments[..split]));
    let rest = call_more(0, &arguments[split..]);
    let inside = rest.iter().position(|byte| *byte >= 0x80).unwrap() + 1;
    parts.push(rest[..inside].to_vec());
    parts.push(rest[inside..].to_vec());
    parts.push(chunk(json!({}), Some("tool_calls")));
    parts.push(done());
    parts
}

fn refused() -> Answer {
    Answer::Raw(
        b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
    )
}

/// 每个请求的（流式，带进度字段，带工具说明）。
fn shapes(server: &FakeServer) -> Vec<(bool, bool, bool)> {
    server
        .seen()
        .iter()
        .map(|request| {
            (
                request.body["stream"] == true,
                request.body.get("return_progress").is_some(),
                request.body.get("tools").is_some(),
            )
        })
        .collect()
}

#[test]
fn llm_007_qa_planning_survives_heartbeats_and_progress() {
    let project = TestProject::new();
    let server = FakeServer::start(|request, index| {
        if request.body.get("tools").is_none() {
            answer(false, citation(&request.body, false).as_deref())
        } else if index == 0 {
            // 共十几块、每块隔 250 毫秒：总时长超过空闲时限，单次间隔远小于它。
            Answer::Paced(Duration::from_millis(250), slow_tool_call())
        } else {
            no_calls(false)
        }
    });
    let (engine, conversation, _) = fixture(&project, &server, false);
    let turn = IdleLimit::with(Duration::from_secs(2), || {
        ask(&engine, &conversation, &mut Vec::new())
    });
    assert_eq!(turn["status"], "completed");
    assert_eq!(turn["counts"]["tool_attempts"], 1);
    assert_eq!(turn["answer"]["segments"][0]["text"], "虚构事实标记甲");
    let first = &server.seen()[0].body;
    assert_eq!(first["stream"], true);
    assert_eq!(first["return_progress"], true);
    assert_eq!(first["stream_options"]["include_usage"], true);
}

#[test]
fn llm_007_qa_planning_cuts_a_model_that_says_nothing() {
    let project = TestProject::new();
    let server = FakeServer::start(|_, _| Answer::Silent(Duration::from_secs(10)));
    let (engine, conversation, _) = fixture(&project, &server, false);
    let reply = IdleLimit::with(Duration::from_secs(1), || {
        engine.run_command(
            "qa.ask",
            json!({"conversation_id":conversation,"question":QUESTION}),
        )
    })
    .unwrap();
    let error = reply.error.expect("应报超时");
    assert_eq!(error.code, ErrorCode::QaTimeout);
    assert_eq!(error.message, "模型服务 1 秒没有回应");
    assert_eq!(reply.data["status"], "timed_out");
    assert_eq!(reply.data["reason"], "timeout");
    assert_eq!(server.seen().len(), 1);
}

#[test]
fn llm_007_qa_planning_drops_progress_fields_once_when_refused() {
    let project = TestProject::new();
    // 不认进度字段，也不理会 stream：一次回整个 JSON。
    let server = FakeServer::start(|request, _| {
        if request.body.get("return_progress").is_some() {
            refused()
        } else if request.body.get("tools").is_none() {
            answer(false, None)
        } else {
            no_calls(false)
        }
    });
    let (engine, conversation, _) = fixture(&project, &server, false);
    for _ in 0..2 {
        let turn = ask(&engine, &conversation, &mut Vec::new());
        assert_eq!(turn["status"], "completed");
    }
    // 记住之后第二问不再试。
    assert_eq!(
        shapes(&server),
        [
            (true, true, true),
            (true, false, true),
            (true, false, false),
            (true, false, true),
            (true, false, false),
        ]
    );
}

#[test]
fn llm_007_qa_planning_falls_back_to_a_whole_response_when_streaming_is_refused() {
    let project = TestProject::new();
    let server = FakeServer::start(|request, _| {
        if request.body.get("tools").is_none() {
            answer(false, None)
        } else if request.body["stream"] == true {
            refused()
        } else {
            no_calls(false)
        }
    });
    let (engine, conversation, _) = fixture(&project, &server, false);
    let turn = ask(&engine, &conversation, &mut Vec::new());
    assert_eq!(turn["status"], "completed");
    assert_eq!(
        shapes(&server),
        [
            (true, true, true),
            (true, false, true),
            (false, false, true),
            (true, false, false),
        ]
    );
}

#[test]
fn llm_007_qa_planning_does_not_fall_back_on_other_errors() {
    let project = TestProject::new();
    let server = FakeServer::start(|_, _| {
        Answer::Raw(
            b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                .to_vec(),
        )
    });
    let (engine, conversation, _) = fixture(&project, &server, false);
    let reply = engine
        .run_command(
            "qa.ask",
            json!({"conversation_id":conversation,"question":QUESTION}),
        )
        .unwrap();
    assert!(reply.error.is_some());
    assert_eq!(reply.data["reason"], "model_failed");
    assert_eq!(server.seen().len(), 1);
}

#[test]
fn llm_007_qa_context_overflow_is_not_retried_and_says_it_does_not_fit() {
    let project = TestProject::new();
    let server = FakeServer::start(|_, _| {
        let body = json!({"error":{"code":400,"type":"exceed_context_size_error",
            "message":"虚构的超限说明"}})
        .to_string();
        Answer::Raw(
            format!(
                "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .into_bytes(),
        )
    });
    let (engine, conversation, _) = fixture(&project, &server, false);
    let reply = engine
        .run_command(
            "qa.ask",
            json!({"conversation_id":conversation,"question":QUESTION}),
        )
        .unwrap();
    let error = reply.error.expect("应报放不下");
    assert_eq!(error.code, ErrorCode::QaLimit);
    assert!(error.message.contains("放不下"));
    assert!(!error.message.contains("虚构的超限说明"));
    assert_eq!(reply.data["reason"], "budget_exceeded");
    assert_eq!(server.seen().len(), 1);
}

/// 把这一轮当作已经过了 `elapsed` 再问，返回回包。
fn ask_after(engine: &Engine, conversation: &str, elapsed: u64) -> crate::CommandReply {
    TurnElapsed::with(Duration::from_secs(elapsed), || {
        engine.run_command(
            "qa.ask",
            json!({"conversation_id":conversation,"question":QUESTION}),
        )
    })
    .unwrap()
}

#[test]
fn llm_007_qa_turn_limit_is_six_minutes_only_for_a_local_model() {
    // 本机：过了 200 秒的照常答完，过了 6 分钟的断。自托管：过了 180 秒就断。
    // 在线模型做不了项目问答，按类别取时限与自托管相同。
    for (kind, elapsed, expected) in [
        ("local", 200, None),
        ("local", 361, Some(6)),
        ("self-hosted", 200, Some(3)),
    ] {
        let project = TestProject::new();
        let server = model(false);
        let (engine, conversation, _) = fixture(&project, &server, false);
        add_config(&engine, "qa-kind", &server.base_url(), json!({"kind":kind}));
        let reply = TurnElapsed::with(Duration::from_secs(elapsed), || {
            engine.run_command(
                "qa.ask",
                json!({"conversation_id":conversation,"question":QUESTION,"config":"qa-kind"}),
            )
        })
        .unwrap();
        match expected {
            None => assert_eq!(reply.data["status"], "completed", "{kind} {elapsed}"),
            Some(minutes) => {
                assert_eq!(reply.data["status"], "timed_out", "{kind} {elapsed}");
                let error = reply.error.expect("应报超时");
                assert_eq!(error.code, ErrorCode::QaTimeout);
                assert!(
                    error
                        .message
                        .starts_with(&format!("整轮时间用完（上限 {minutes} 分钟）"))
                );
            }
        }
    }
}

#[test]
fn llm_007_qa_turn_limit_says_how_far_it_got() {
    let project = TestProject::new();
    // 查过一次之后，下一次请求一直不回；整轮只剩几秒。
    let server = FakeServer::start(|_, index| match index {
        0 => tool_call(false),
        _ => Answer::Silent(Duration::from_secs(15)),
    });
    let (engine, conversation, _) = fixture(&project, &server, false);
    let reply = ask_after(&engine, &conversation, 352);
    let error = reply.error.expect("应报超时");
    assert!(error.message.contains("整轮时间用完"), "{}", error.message);
    assert!(error.message.contains("决定查什么"), "{}", error.message);
    assert!(error.message.contains("查询 1 次"), "{}", error.message);
    assert!(!error.message.contains("没有回应"));
}

#[test]
fn llm_007_qa_reading_watch_reports_progress_until_the_model_answers() {
    let stream = concat!(
        ": ping\n\n",
        "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":null}}]}\n\n",
        "data: {\"choices\":[],\"prompt_progress\":{\"total\":200,\"processed\":50}}\n\n",
        ": ping\n\n",
        "data: {\"choices\":[],\"prompt_progress\":{\"total\":200,\"processed\":200}}\n\n",
        "data: {\"choices\":[{\"delta\":{\"content\":\"答\"}}]}\n\n",
        ": ping\n\n",
    );
    // 逐字节喂，跨片的行与汉字都要照认。
    for size in [1, 7, stream.len()] {
        let mut watch = ReadingWatch::default();
        let mut seen = Vec::new();
        for chunk in stream.as_bytes().chunks(size) {
            watch.feed(chunk, &mut |reading| {
                seen.push(reading.map(|reading| reading.percent));
            });
        }
        assert_eq!(
            seen,
            [Some(None), Some(Some(25)), Some(Some(100)), None],
            "{size}"
        );
    }
}

#[test]
fn llm_007_qa_answer_asks_for_progress_only_when_planning_proved_it() {
    let project = TestProject::new();
    let server = model(false);
    let (engine, conversation, _) = fixture(&project, &server, false);
    assert!(ask(&engine, &conversation).error.is_none());
    let requests = server.seen();
    assert!(
        requests
            .iter()
            .any(|request| request.body.get("tools").is_none())
    );
    for request in requests {
        assert_eq!(request.body["return_progress"], true);
    }
}

#[test]
fn llm_007_qa_cancel_while_the_model_is_reading_closes_the_connection() {
    let project = TestProject::new();
    let closed = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&closed);
    let server = FakeServer::start(move |_, _| {
        let progress = json!({"choices":[],"prompt_progress":{"total":200,"processed":80}});
        Answer::UntilClosed(line(&progress), Arc::clone(&flag))
    });
    let (engine, conversation, _) = fixture(&project, &server, false);
    let (send, recv) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        let asker = scope.spawn(|| {
            engine
                .run_command_with_qa_stream(
                    "qa.ask",
                    json!({"conversation_id":conversation,"question":QUESTION}),
                    move |event| {
                        if let QaStreamEvent::Phase {
                            turn_id,
                            reading: Some(reading),
                            ..
                        } = event
                        {
                            send.send((turn_id, reading.percent)).unwrap();
                        }
                    },
                )
                .unwrap()
        });
        let (turn, percent) = recv.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(percent, Some(40));
        assert!(!closed.load(Ordering::Relaxed));
        let at = Instant::now();
        command(&project.env.engine(), "qa.cancel", json!({"turn_id":turn}));
        while !closed.load(Ordering::Relaxed) && at.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(closed.load(Ordering::Relaxed), "停止后 2 秒内应关掉连接");
        assert_eq!(asker.join().unwrap().data["status"], "cancelled");
    });
}

fn parsed(response: &Value) -> Vec<(String, String, Vec<u8>)> {
    protocol::plan(LlmProtocol::Openai, response)
        .expect("可解析")
        .into_iter()
        .map(|call| (call.id, call.name, call.input))
        .collect()
}

#[test]
fn llm_007_qa_streamed_tool_calls_parse_like_a_whole_response() {
    // 两个调用交错到达，参数逐字到达；第二个的参数不是合法 JSON，原样交给工具层。
    let first = json!({"query":KEYWORD}).to_string();
    let second = "{\"query\":\"节点";
    let whole = json!({"choices":[{"finish_reason":"tool_calls","message":{"role":"assistant",
    "tool_calls":[
        {"type":"function","id":"a","function":{"name":"search_project-text","arguments":first}},
        {"type":"function","id":"b","function":{"name":"doc_show","arguments":second}}
    ]}}]});
    let mut raw = b": ping\n\n".to_vec();
    raw.extend(line(
        &json!({"choices":[],"prompt_progress":{"total":10,"processed":5}}),
    ));
    raw.extend(call_start(0, "a", "search_project-text"));
    raw.extend(call_start(1, "b", "doc_show"));
    let mut pieces = [first.chars(), second.chars()];
    loop {
        let mut more = false;
        for (index, rest) in pieces.iter_mut().enumerate() {
            if let Some(piece) = rest.next() {
                raw.extend(call_more(index as u64, &piece.to_string()));
                more = true;
            }
        }
        if !more {
            break;
        }
    }
    raw.extend(chunk(json!({}), Some("tool_calls")));
    let unfinished = raw.clone();
    raw.extend(done());
    let assembled = protocol::assemble(&raw, 1024).expect("可拼装");
    assert_eq!(parsed(&assembled), parsed(&whole));
    assert_eq!(parsed(&assembled).len(), 2);
    // 超过内容上限、没有结束标记、流里报错，都不算数。
    assert!(protocol::assemble(&raw, 16).is_none());
    assert!(protocol::assemble(&unfinished, 1024).is_none());
    let mut failed = unfinished;
    failed.extend(line(&json!({"error":{"message":"虚构错误"}})));
    failed.extend(done());
    assert!(protocol::assemble(&failed, 1024).is_none());
}

#[test]
fn llm_007_qa_streamed_planning_without_tool_calls_ends_planning() {
    let mut raw = chunk(json!({"role":"assistant","content":null}), None);
    raw.extend(chunk(json!({"content":"完成规划"}), Some("stop")));
    raw.extend(done());
    assert!(parsed(&protocol::assemble(&raw, 1024).expect("可拼装")).is_empty());
}
