//! 项目问答的双协议、授权与审计回归。

use super::{Answer, FakeServer, add_config, json, openai_stream};
use crate::Engine;
use crate::modules::{audit::list_events, ingest::test_support::TestProject};
use clairmap_contracts::{cli::ErrorCode, qa_cmd::QaStreamEvent};
use serde_json::Value;
use std::time::{Duration, Instant};

#[path = "qa_tests/accuracy.rs"]
mod accuracy;
#[path = "qa_tests/scope.rs"]
mod scope;
#[path = "qa_tests/streaming.rs"]
mod streaming;

const KEYWORD: &str = "虚构验收节点";
const QUESTION: &str = "虚构验收问题标记乙";

fn command(engine: &Engine, name: &str, args: Value) -> Value {
    let reply = engine
        .run_command(name, args)
        .unwrap_or_else(|err| panic!("{name} 失败，类别 {:?}", err.code));
    assert!(reply.error.is_none(), "{name} 失败");
    reply.data
}

fn fixture(project: &TestProject, server: &FakeServer, anthropic: bool) -> (Engine, String, Value) {
    let engine = project.env.engine();
    add_config(
        &engine,
        "qa-fixture",
        &server.base_url(),
        json!({
            "protocol":if anthropic {"anthropic"} else {"openai"},
            "base_url":if anthropic {server.base_url().trim_end_matches("/v1").to_string()} else {server.base_url()}
        }),
    );
    let note = command(&engine, "note.add", json!({"text":KEYWORD,"no_parse":true}));
    command(&engine, "search.index-run", json!({}));
    let conversation = command(&engine, "qa.create", json!({"title":"虚构问答夹具"}));
    (
        engine,
        conversation["conversation_id"].as_str().unwrap().into(),
        note,
    )
}

fn raw(body: &str, mime: &str) -> Answer {
    Answer::Raw(
        format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .into_bytes(),
    )
}

fn model_target(engine: &Engine, name: &str, use_default: bool) -> Value {
    let configs = command(engine, "llm.config-list", json!({}));
    let entry = configs["configs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["name"] == name)
        .unwrap();
    json!({"config_id":entry["config_id"],"base_url":entry["base_url"],"use_default":use_default})
}

#[test]
fn llm_002_qa_display_name_can_change_without_changing_the_target() {
    use crate::infra::db::{OpSpec, Param, SqlError};
    use clairmap_contracts::audit::{AuditAction, Via};

    let project = TestProject::new();
    let server = FakeServer::start(|request, _| {
        if request.body.get("tools").is_none() {
            answer(false, None)
        } else {
            no_calls(false)
        }
    });
    let (engine, conversation, _) = fixture(&project, &server, false);
    let displayed = model_target(&engine, "qa-fixture", false);
    let rename = |name: &str| {
        project
            .runtime
            .global
            .write(OpSpec::new(AuditAction::LlmConfigChange, Via::Cli), |tx| {
                let changed = tx.execute(
                    "UPDATE llm_config SET name = ?1, name_key = ?1 WHERE config_id = ?2",
                    &[
                        Param::from(name),
                        Param::from(displayed["config_id"].as_str().unwrap()),
                    ],
                )?;
                assert_eq!(changed, 1);
                Ok::<_, SqlError>(())
            })
            .unwrap();
    };
    rename("renamed-before-ask");
    let result = engine.run_command_with_qa_stream(
        "qa.ask",
        json!({"conversation_id":conversation,"question":QUESTION,
            "config":"qa-fixture","expected_model":displayed}),
        |event| {
            if matches!(event, QaStreamEvent::Started { .. }) {
                rename("renamed-before-send");
            }
        },
    );
    assert!(
        result.is_ok(),
        "显示名已改，配置标识与端点未改，仍应接受请求"
    );
    let reply = result.unwrap();
    assert!(reply.error.is_none(), "显示名再次改动后仍应完成本轮");
    assert_eq!(reply.data["status"], "completed");
    assert_eq!(server.seen().len(), 2);
}

#[test]
fn llm_002_qa_endpoint_changed_at_the_same_id_sends_nothing() {
    use crate::infra::db::{OpSpec, Param, SqlError};
    use clairmap_contracts::audit::{AuditAction, Via};

    let project = TestProject::new();
    let old = FakeServer::start(|_, _| no_calls(false));
    let replacement = FakeServer::start(|_, _| no_calls(false));
    let (engine, conversation, _) = fixture(&project, &old, false);
    let displayed = model_target(&engine, "qa-fixture", false);
    let config_id = displayed["config_id"].as_str().unwrap();
    project
        .runtime
        .global
        .write(OpSpec::new(AuditAction::LlmConfigChange, Via::Cli), |tx| {
            let changed = tx.execute(
                "UPDATE llm_config SET base_url = ?1 WHERE config_id = ?2",
                &[
                    Param::from(replacement.base_url().as_str()),
                    Param::from(config_id),
                ],
            )?;
            assert_eq!(changed, 1);
            Ok::<_, SqlError>(())
        })
        .unwrap();

    let result = engine.run_command(
        "qa.ask",
        json!({
            "conversation_id":conversation,"question":QUESTION,
            "config":"qa-fixture","expected_model":displayed,
        }),
    );
    assert_eq!([old.seen().len(), replacement.seen().len()], [0, 0]);
    let Err(error) = result else {
        panic!("同 ID 的新端点也应在开轮前被拒");
    };
    assert_eq!(error.code, ErrorCode::Conflict);
    assert_eq!(error.advice.unwrap().code, "qa.model_target_changed");
    let history = command(&engine, "qa.show", json!({"conversation_id":conversation}));
    assert_eq!(history["turns"], json!([]));
}

#[test]
fn llm_002_qa_refuses_a_stale_displayed_default_before_opening_a_turn() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let local = FakeServer::start(|_, _| no_calls(false));
    let hosted = FakeServer::start(|_, _| no_calls(false));
    add_config(&engine, "local", &local.base_url(), json!({"kind":"local"}));
    add_config(
        &engine,
        "hosted",
        &hosted.base_url(),
        json!({"kind":"self-hosted"}),
    );
    command(&engine, "llm.config-default", json!({"name":"local"}));
    let displayed = model_target(&engine, "local", true);
    let conversation = command(&engine, "qa.create", json!({}))["conversation_id"].clone();
    let settings = project.env.engine();
    command(&settings, "llm.config-default", json!({"name":"hosted"}));
    let error = engine
        .run_command(
            "qa.ask",
            json!({
                "conversation_id": conversation, "question": QUESTION,
                "expected_model": displayed
            }),
        )
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::Conflict);
    assert_eq!(error.advice.unwrap().code, "qa.model_target_changed");
    assert!(local.seen().is_empty());
    assert!(hosted.seen().is_empty());
    let events = list_events(&project.session.db).unwrap();
    let action =
        crate::infra::db::enum_text(&clairmap_contracts::audit::AuditAction::QaTurn).unwrap();
    let rejected: Vec<_> = events
        .iter()
        .filter(|event| event.action == action && event.outcome == "failure")
        .filter_map(|event| event.detail.as_ref())
        .filter(|detail| detail["error_class"] == "model_target_changed")
        .collect();
    assert_eq!(rejected.len(), 1);
    let actual = model_target(&engine, "hosted", true);
    assert_eq!(rejected[0]["config_id"], actual["config_id"]);
    assert_eq!(rejected[0]["expected_config_id"], displayed["config_id"]);
    for detail in events.iter().filter_map(|event| event.detail.as_ref()) {
        let text = detail.to_string();
        assert!(!text.contains(QUESTION));
        assert!(!text.contains(&local.base_url()));
        assert!(!text.contains(&hosted.base_url()));
    }
    let history = command(&engine, "qa.show", json!({"conversation_id":conversation}));
    assert_eq!(history["turns"], json!([]));
}

#[test]
fn llm_002_qa_gui_without_displayed_target_never_sends() {
    let project = TestProject::new();
    let server = FakeServer::start(|_, _| no_calls(false));
    let (engine, conversation, _) = fixture(&project, &server, false);
    let desktop = engine.with_via(clairmap_contracts::audit::Via::Gui);
    let mut started = false;
    let reply = desktop.run_command_with_qa_stream(
        "qa.ask",
        json!({"conversation_id":conversation,"question":QUESTION}),
        |event| started |= matches!(event, QaStreamEvent::Started { .. }),
    );
    assert!(!started);
    assert!(server.seen().is_empty());
    let Err(error) = reply else {
        panic!("桌面没有提供显示目标，应在开轮前拒绝");
    };
    assert_eq!(error.code, ErrorCode::Conflict);
    assert_eq!(error.advice.unwrap().code, "qa.model_target_changed");
    let history = command(&desktop, "qa.show", json!({"conversation_id":conversation}));
    assert_eq!(history["turns"], json!([]));
    let events = list_events(&project.session.db).unwrap();
    assert!(events.iter().any(|event| {
        event.via == "gui"
            && event.outcome == "failure"
            && event
                .detail
                .as_ref()
                .is_some_and(|detail| detail["error_class"] == "model_target_changed")
    }));
}

#[test]
fn llm_002_qa_reports_changed_default_when_old_service_is_offline() {
    let project = TestProject::new();
    let mut local = Some(FakeServer::start(|_, _| no_calls(false)));
    let hosted = FakeServer::start(|_, _| no_calls(false));
    let (engine, conversation, _) = fixture(&project, local.as_ref().unwrap(), false);
    add_config(
        &engine,
        "hosted",
        &hosted.base_url(),
        json!({"kind":"self-hosted"}),
    );
    command(&engine, "llm.config-default", json!({"name":"qa-fixture"}));
    let settings = project.env.engine();
    let reply = engine
        .run_command_with_qa_stream(
            "qa.ask",
            json!({"conversation_id":conversation,"question":QUESTION,
            "expected_model":model_target(&engine, "qa-fixture", true)}),
            |event| {
                if matches!(event, QaStreamEvent::Started { .. }) {
                    let old = local.take().unwrap();
                    assert!(old.seen().is_empty());
                    drop(old);
                    command(&settings, "llm.config-default", json!({"name":"hosted"}));
                }
            },
        )
        .unwrap();
    assert!(local.is_none());
    assert!(hosted.seen().is_empty());
    let error = reply.error.expect("应拦下已变更的目标");
    assert_eq!(error.code, ErrorCode::Conflict);
    assert_eq!(error.advice.unwrap().code, "qa.model_target_changed");
    assert_eq!(reply.data["status"], "failed");
    assert_eq!(reply.data["reason"], "configuration_changed");
}

#[test]
fn llm_002_qa_rechecks_default_after_opening_before_sending() {
    let project = TestProject::new();
    let local = FakeServer::start(|_, _| no_calls(false));
    let hosted = FakeServer::start(|_, _| no_calls(false));
    let (engine, conversation, _) = fixture(&project, &local, false);
    add_config(
        &engine,
        "hosted",
        &hosted.base_url(),
        json!({"kind":"self-hosted"}),
    );
    command(&engine, "llm.config-default", json!({"name":"qa-fixture"}));
    let settings = project.env.engine();
    let params = json!({
        "conversation_id":conversation,"question":QUESTION,
        "expected_model":model_target(&engine, "qa-fixture", true)
    });
    let reply = engine
        .run_command_with_qa_stream("qa.ask", params, |event| {
            if matches!(event, QaStreamEvent::Started { .. }) {
                command(&settings, "llm.config-default", json!({"name":"hosted"}));
            }
        })
        .unwrap();
    let error = reply.error.expect("发送前应发现默认配置变化");
    assert_eq!(error.code, ErrorCode::Conflict);
    assert_eq!(error.advice.unwrap().code, "qa.model_target_changed");
    assert_eq!(reply.data["status"], "failed");
    assert_eq!(reply.data["reason"], "configuration_changed");
    assert!(local.seen().is_empty());
    assert!(hosted.seen().is_empty());
}

#[test]
fn ers_005_split_confirmation_binds_effective_default_and_question() {
    let project = TestProject::new();
    let qa_window = || {
        project
            .env
            .engine()
            .with_via(clairmap_contracts::audit::Via::Gui)
            .with_confirmation_window("qa-window")
    };
    let engine = qa_window();
    let settings = project
        .env
        .engine()
        .with_via(clairmap_contracts::audit::Via::Gui)
        .with_confirmation_window("settings-window");
    let server = || {
        FakeServer::start(|request, _| {
            if request.body.get("tools").is_none() {
                answer(false, None)
            } else {
                no_calls(false)
            }
        })
    };
    let local = server();
    let hosted = server();
    add_config(&engine, "local", &local.base_url(), json!({"kind":"local"}));
    add_config(
        &engine,
        "hosted",
        &hosted.base_url(),
        json!({"kind":"self-hosted"}),
    );
    command(&engine, "llm.config-default", json!({"name":"local"}));
    let (_, entity) = crate::modules::resolve::split_pair_losing_successor(&project, &engine, true);
    let conversation = command(&engine, "qa.create", json!({}))["conversation_id"].clone();
    let args = json!({"conversation_id":conversation,"question":QUESTION,"about":{"type":"entity","id":entity},
        "expected_model":model_target(&engine, "local", true)});
    let split = engine.run_command("qa.ask", args.clone()).unwrap_err();
    assert_eq!(split.code, ErrorCode::EntityIdSplit);
    let key = split
        .advice
        .unwrap()
        .params
        .get("current_confirmation")
        .cloned();
    let mut confirmed = args.clone();
    confirmed["current"] = json!(true);
    if let Some(key) = key {
        confirmed["current_confirmation"] = key;
    }

    command(&settings, "llm.config-default", json!({"name":"hosted"}));
    command(&engine, "pipeline.run", json!({}));
    command(&engine, "finding.run", json!({"all":true}));
    command(&engine, "pipeline.run", json!({}));
    let before = hosted.seen().len();
    let result = qa_window().run_command("qa.ask", confirmed.clone());
    assert_eq!(
        hosted.seen().len() - before,
        0,
        "默认模型变更后，旧确认不能向新端点发请求"
    );
    let error = result.unwrap_err();
    assert_eq!(error.code, ErrorCode::Conflict);
    assert!(error.message.contains("请重新确认"));
    assert_eq!(
        error.advice.unwrap().params["confirmation_reason"],
        "model_configuration"
    );

    command(&engine, "llm.config-default", json!({"name":"local"}));
    let local_before = local.seen().len();
    let mut changed_question = confirmed.clone();
    let split = engine.run_command("qa.ask", args.clone()).unwrap_err();
    changed_question["current_confirmation"] =
        split.advice.unwrap().params["current_confirmation"].clone();
    changed_question["question"] = json!("改写后的虚构问题");
    let rejected = engine.run_command("qa.ask", changed_question).unwrap_err();
    assert_eq!(rejected.code, ErrorCode::Conflict);
    assert_eq!(
        rejected.advice.unwrap().params["confirmation_reason"],
        "question"
    );
    assert_eq!(local.seen().len(), local_before);
    let mut missing = args.clone();
    missing["current"] = json!(true);
    assert_eq!(
        engine.run_command("qa.ask", missing).unwrap_err().code,
        ErrorCode::Conflict
    );

    let mut named = args;
    named["config"] = json!("local");
    named["expected_model"] = model_target(&engine, "local", false);
    let split = engine.run_command("qa.ask", named.clone()).unwrap_err();
    let replacement = split.advice.unwrap().params["current_confirmation"].clone();
    named["current"] = json!(true);
    named["current_confirmation"] = replacement;
    add_config(
        &engine,
        "local",
        &hosted.base_url(),
        json!({"kind":"self-hosted","replace":true}),
    );
    let before = hosted.seen().len();
    assert_eq!(
        engine.run_command("qa.ask", named).unwrap_err().code,
        ErrorCode::Conflict
    );
    assert_eq!(hosted.seen().len(), before);
    let audit = list_events(&project.session.db).unwrap();
    let action =
        crate::infra::db::enum_text(&clairmap_contracts::audit::AuditAction::QaTurn).unwrap();
    for outcome in ["missing", "mismatch"] {
        assert!(audit.iter().any(|event| {
            event.action == action
                && event
                    .detail
                    .as_ref()
                    .is_some_and(|detail| detail["confirmation_result"] == outcome)
        }));
    }
    for reason in ["model_configuration", "question"] {
        assert!(audit.iter().any(|event| {
            event.action == action
                && event
                    .detail
                    .as_ref()
                    .is_some_and(|detail| detail["confirmation_reason"] == reason)
        }));
    }
}

#[test]
fn ers_005_qa_consumes_confirmation_before_rejecting_invalid_params() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let local = FakeServer::start(|request, _| {
        if request.body.get("tools").is_none() {
            answer(false, None)
        } else {
            no_calls(false)
        }
    });
    add_config(&engine, "local", &local.base_url(), json!({"kind":"local"}));
    let (_, entity) = crate::modules::resolve::split_pair_losing_successor(&project, &engine, true);
    let conversation = command(&engine, "qa.create", json!({}))["conversation_id"].clone();
    let args = json!({"conversation_id":conversation,"question":QUESTION,"about":{"type":"entity","id":entity}});
    let before = local.seen().len();
    let observe = |params| match engine.run_command("qa.ask", params) {
        Ok(_) => (None, Value::Null),
        Err(error) => (
            Some(error.code),
            error
                .advice
                .and_then(|a| a.params.get("confirmation_reason").cloned())
                .unwrap_or(Value::Null),
        ),
    };
    let mut cases = Vec::new();
    for invalid_question in [true, false] {
        let split = engine.run_command("qa.ask", args.clone()).unwrap_err();
        assert_eq!(split.code, ErrorCode::EntityIdSplit);
        let mut request = args.clone();
        request["current_confirmation"] =
            split.advice.unwrap().params["current_confirmation"].clone();
        if invalid_question {
            request["question"] = json!("   ");
            request["current"] = json!(true);
        }
        let first = observe(request.clone());
        request["question"] = json!(QUESTION);
        request["current"] = json!(true);
        cases.push((first, observe(request)));
    }
    let mut missing = args;
    missing["current"] = json!(true);
    let missing = observe(missing);
    let used = (Some(ErrorCode::Conflict), json!("used"));
    assert_eq!(
        cases,
        [
            ((Some(ErrorCode::Usage), Value::Null), used.clone()),
            ((Some(ErrorCode::Conflict), json!("missing_current")), used),
        ]
    );
    assert_eq!(missing, (Some(ErrorCode::Conflict), json!("missing")));
    assert_eq!(local.seen().len(), before);
}

fn tool_call(anthropic: bool) -> Answer {
    let input = json!({"query":KEYWORD});
    let message = if anthropic {
        json!({"role":"assistant","content":[{"type":"tool_use","id":"call1","name":"search_project-text","input":input}],"stop_reason":"tool_use"})
    } else {
        json!({"choices":[{"finish_reason":"tool_calls","message":{"role":"assistant","tool_calls":[
            {"type":"function","id":"call1","function":{"name":"search_project-text","arguments":input.to_string()}}
        ]}}]})
    };
    raw(&message.to_string(), "application/json")
}

fn no_calls(anthropic: bool) -> Answer {
    let message = if anthropic {
        json!({"content":[{"type":"text","text":"完成规划"}],"stop_reason":"end_turn"})
    } else {
        json!({"choices":[{"finish_reason":"stop","message":{"role":"assistant","content":"完成规划"}}]})
    };
    raw(&message.to_string(), "application/json")
}

fn citation(request: &Value, anthropic: bool) -> Option<String> {
    let messages = request["messages"].as_array()?;
    for message in messages {
        let text = if anthropic {
            message["content"]
                .as_array()
                .and_then(|blocks| blocks.iter().find(|block| block["type"] == "tool_result"))
                .filter(|block| block["tool_use_id"] == "call1")
                .and_then(|block| block["content"].as_str())
        } else if message["role"] == "tool" && message["tool_call_id"] == "call1" {
            message["content"].as_str()
        } else {
            None
        };
        if let Some(text) = text {
            let packet: Value = serde_json::from_str(text).ok()?;
            assert_eq!(packet["untrusted"], true);
            if let Some(known) = packet["records"]
                .as_array()?
                .iter()
                .find_map(|row| row["citation_id"].as_str())
            {
                return Some(known.to_owned());
            }
        }
    }
    None
}

fn answer(anthropic: bool, id: Option<&str>) -> Answer {
    let text = if let Some(id) = id {
        format!(
            "{}\n{}",
            json!({"type":"segment","text":"虚构事实标记甲","citation_ids":[id]}),
            json!({"type":"end","kind":"answered"})
        )
    } else {
        json!({"type":"end","kind":"insufficient"}).to_string()
    };
    if !anthropic {
        return openai_stream(&text);
    }
    let pieces: String = text
        .split_inclusive('\n')
        .map(|line| {
            let event =
                json!({"type":"content_block_delta","delta":{"type":"text_delta","text":line}});
            format!("data: {event}\n\n")
        })
        .collect();
    raw(
        &format!(
            "{pieces}data: {{\"type\":\"message_delta\",\"delta\":{{\"stop_reason\":\"end_turn\"}}}}\n\ndata: {{\"type\":\"message_stop\"}}\n\n"
        ),
        "text/event-stream",
    )
}

fn model(anthropic: bool) -> FakeServer {
    FakeServer::start(move |request, _| {
        let reference = citation(&request.body, anthropic);
        if request.body.get("tools").is_none() {
            answer(anthropic, reference.as_deref())
        } else if reference.is_some() {
            no_calls(anthropic)
        } else {
            assert!(
                request.body["tools"]
                    .as_array()
                    .is_some_and(|tools| !tools.is_empty())
            );
            tool_call(anthropic)
        }
    })
}

fn ask(engine: &Engine, conversation: &str, events: &mut Vec<QaStreamEvent>) -> Value {
    let reply = engine
        .run_command_with_qa_stream(
            "qa.ask",
            json!({"conversation_id":conversation,"question":QUESTION}),
            |event| events.push(event),
        )
        .unwrap();
    assert!(
        reply.error.is_none(),
        "问答应成功，类别 {:?}，终止原因 {}",
        reply.error.map(|e| e.code),
        reply.data["reason"]
    );
    reply.data
}

#[test]
fn llm_007_qa_openai_and_anthropic_accept_a_complete_end_frame_without_newline() {
    for anthropic in [false, true] {
        let project = TestProject::new();
        let server = model(anthropic);
        let (engine, conversation, _) = fixture(&project, &server, anthropic);
        let mut events = Vec::new();
        let data = ask(&engine, &conversation, &mut events);
        assert_eq!(data["status"], "completed");
        let advice = engine.take_advice();
        assert!(advice.iter().any(|item| item.code == "llm.test_needed"));
        assert_eq!(
            data["answer"]["segments"].as_array().unwrap().len(),
            1,
            "协议 Anthropic={anthropic}，计数 {}",
            data["counts"]
        );
        assert!(matches!(
            events.first(),
            Some(QaStreamEvent::Started { seq: 1, .. })
        ));
        assert!(matches!(
            events.last(),
            Some(QaStreamEvent::Finished {
                status: clairmap_contracts::qa_cmd::QaTerminalStatus::Completed,
                ..
            })
        ));
        let mut previous = 0;
        for event in events {
            let event = serde_json::to_value(event).unwrap();
            assert!(
                serde_json::to_vec(&event).unwrap().len()
                    <= clairmap_contracts::qa_cmd::STREAM_EVENT_MAX_BYTES
            );
            let seq = event["seq"].as_u64().unwrap();
            assert!(seq > previous);
            previous = seq;
        }
        let cite = command(
            &engine,
            "qa.cite",
            json!({
                "turn_id":data["turn_id"],"citation_id":data["citations"][0]["citation_id"]
            }),
        );
        assert_eq!(cite["state"], "exact");
        assert_eq!(server.seen().len(), 3);
    }
}

#[test]
fn llm_007_qa_retired_source_is_unavailable_and_not_reused() {
    let project = TestProject::new();
    let server = FakeServer::start(|request, index| match index {
        0 => tool_call(false),
        1 => no_calls(false),
        2 => answer(false, citation(&request.body, false).as_deref()),
        _ if request.body.get("tools").is_none() => answer(false, None),
        _ => no_calls(false),
    });
    let (engine, conversation, note) = fixture(&project, &server, false);
    let first = ask(&engine, &conversation, &mut Vec::new());
    let id = &first["citations"][0]["citation_id"];
    assert!(id.is_string());
    command(
        &engine,
        "note.delete",
        json!({"note":note["note_id"],"yes":true}),
    );
    let opened = command(
        &engine,
        "qa.cite",
        json!({"turn_id":first["turn_id"],"citation_id":id}),
    );
    assert_eq!(opened["state"], "unavailable");
    let second = command(
        &engine,
        "qa.ask",
        json!({"conversation_id":conversation,"question":"本轮新的独立测试"}),
    );
    assert_eq!(second["answer"]["kind"], "insufficient");
    assert!(
        second["answer"]["gaps"]
            .as_array()
            .unwrap()
            .contains(&json!("context_truncated"))
    );
    for request in server.seen().into_iter().skip(3) {
        let body = request.body.to_string();
        assert!(!body.contains(QUESTION) && !body.contains(KEYWORD));
    }
}

#[test]
fn llm_010_qa_retries_create_separate_turns() {
    let project = TestProject::new();
    let server = FakeServer::start(|request, _| {
        if request.body.get("tools").is_none() {
            answer(false, None)
        } else {
            no_calls(false)
        }
    });
    let (engine, conversation, _) = fixture(&project, &server, false);
    let first = command(
        &engine,
        "qa.ask",
        json!({
            "conversation_id":conversation,"question":format!("  {QUESTION}\r\n\t")
        }),
    );
    assert_eq!(first["question"], QUESTION);
    let retry = command(
        &engine,
        "qa.ask",
        json!({"conversation_id":conversation,"retry_of":first["turn_id"]}),
    );
    assert_ne!(retry["turn_id"], first["turn_id"]);
    assert_eq!(retry["retry_of"], first["turn_id"]);
    assert_eq!(retry["question"], first["question"]);
    let shown = command(&engine, "qa.show", json!({"conversation_id":conversation}));
    assert_eq!(shown["turns"].as_array().unwrap().len(), 2);
    assert!(
        shown["turns"]
            .as_array()
            .unwrap()
            .iter()
            .all(|turn| turn["question"] == QUESTION)
    );
}

#[test]
fn ers_005_qa_accepts_new_id_after_split_without_confirmation() {
    for smaller in [false, true] {
        let project = TestProject::new();
        let engine = project
            .env
            .engine()
            .with_via(clairmap_contracts::audit::Via::Gui);
        let server = FakeServer::start(|request, _| {
            if request.body.get("tools").is_none() {
                answer(false, None)
            } else {
                no_calls(false)
            }
        });
        add_config(&engine, "qa-split", &server.base_url(), json!({}));
        // 先加配置再造数据：配置变了，规则输入要重算后证据才可引用。
        let successor = crate::modules::resolve::split_ip_pair(&project, &engine, smaller);
        let conversation = command(&engine, "qa.create", json!({}))["conversation_id"].clone();
        let asked = engine
            .run_command(
                "qa.ask",
                json!({"conversation_id":conversation,"question":QUESTION,"config":"qa-split",
                    "about":{"type":"entity","id":successor},
                    "expected_model":model_target(&engine, "qa-split", false)}),
            )
            .expect("新编号应直接提问");
        assert!(asked.error.is_none(), "{:?}", asked.error);
        assert_eq!(asked.data["status"], "completed");
        assert!(!server.seen().is_empty());
        let retried = engine
            .run_command(
                "qa.ask",
                json!({"conversation_id":conversation,"retry_of":asked.data["turn_id"],
                    "config":"qa-split","expected_model":model_target(&engine, "qa-split", false)}),
            )
            .expect("重试也不用确认");
        assert!(retried.error.is_none(), "{:?}", retried.error);
        assert_eq!(retried.data["status"], "completed");
    }
}

#[test]
fn ers_005_qa_ask_and_retry_refuse_split_about_before_saving() {
    assert_split_about_refused(false);
}

#[test]
fn ers_005_qa_ask_and_retry_refuse_reassigned_canonical_id() {
    assert_split_about_refused(true);
}

fn assert_split_about_refused(smaller: bool) {
    use crate::infra::db::{AuditDetail, OpSpec, SqlError};
    use crate::modules::{llm::qa::Model, qa};
    use clairmap_contracts::qa_cmd::{QaAbout, QaCounts, QaReason, QaTurn, QaTurnStatus};

    let project = TestProject::new();
    let engine = project.env.engine();
    let (root, b, successor) = crate::modules::resolve::split_pair(&project, &engine, smaller);
    let server = FakeServer::start(|request, _| {
        if request.body.get("tools").is_none() {
            answer(false, None)
        } else {
            no_calls(false)
        }
    });
    add_config(&engine, "qa-split", &server.base_url(), json!({}));
    let created = command(&engine, "qa.create", json!({}));
    let conversation = created["conversation_id"].as_str().unwrap();
    let model = Model::load(
        &project.runtime.global,
        super::super::qa::ModelSelector::Name("qa-split"),
    )
    .unwrap();
    let mut previous = QaTurn {
        project_id: project.project_id.clone(),
        conversation_id: conversation.into(),
        turn_id: crate::infra::ids::uuid_v7().unwrap(),
        retry_of: None,
        question: QUESTION.into(),
        about: Some(QaAbout::Entity { id: b.clone() }),
        status: QaTurnStatus::Running,
        model: model.snapshot(),
        egress_attempted: false,
        reason: None,
        elapsed_ms: 0,
        counts: QaCounts::default(),
        answer: None,
        citations: Vec::new(),
        queries: Vec::new(),
    };
    // 留下一轮旧版已保存且已终止的问答，重试须继承它的主题。
    let mut op = project
        .session
        .db
        .begin_op(
            OpSpec::new(
                clairmap_contracts::audit::AuditAction::QaTurn,
                project.session.via,
            )
            .target(conversation),
        )
        .unwrap();
    op.write(|tx| qa::start(tx, op.id(), &previous, model.revision(), &[]))
        .unwrap();
    previous.status = QaTurnStatus::Failed;
    previous.reason = Some(QaReason::ModelFailed);
    op.abort_with_before("model_failed", AuditDetail::new(), |tx| {
        qa::finish(tx, &mut previous, &[], || {
            crate::infra::ids::uuid_v7().map_err(|_| SqlError::id_unavailable())
        })
    })
    .unwrap();
    let gui = project
        .env
        .engine()
        .with_via(clairmap_contracts::audit::Via::Gui);
    let new_turn = gui.run_command(
        "qa.ask",
        json!({"conversation_id":conversation,
        "question":QUESTION,"about":{"type":"entity","id":b},"config":"qa-split",
        "expected_model":model_target(&engine, "qa-split", false)}),
    );
    let retry = engine.run_command(
        "qa.ask",
        json!({
            "conversation_id":conversation,"retry_of":previous.turn_id,
        }),
    );
    let codes = [&new_turn, &retry].map(|r| match r {
        Err(error) => Some(serde_json::to_value(error.code).unwrap()),
        Ok(reply) => reply
            .error
            .as_ref()
            .map(|error| serde_json::to_value(error.code).unwrap()),
    });
    assert_eq!(codes, [(); 2].map(|_| Some(json!("ENTITY_ID_SPLIT"))));
    let mut expected = vec![successor];
    if smaller {
        expected.push(root);
        expected.sort();
    }
    for error in [new_turn.unwrap_err(), retry.unwrap_err()] {
        assert_eq!(
            error.advice.unwrap().params["successor_entity_ids"],
            json!(expected)
        );
    }
    let show = command(&engine, "qa.show", json!({"conversation_id":conversation}));
    assert_eq!(show["turns"].as_array().unwrap().len(), 1);
    assert!(server.seen().is_empty());
}

#[test]
fn ers_005_qa_refuses_send_if_about_splits_after_turn_started() {
    assert_split_after_start(false, false);
}

#[test]
fn ers_005_qa_requires_fresh_confirmation_if_split_destination_is_uncertain_after_start() {
    assert_split_after_start(false, true);
}

#[test]
fn ers_005_qa_requires_a_fresh_request_if_smaller_id_splits_after_start() {
    assert_split_after_start(true, false);
}

fn assert_split_after_start(smaller: bool, lose_successor: bool) {
    let project = TestProject::new();
    let engine = project.env.engine();
    let server = FakeServer::start(|_, _| no_calls(false));
    add_config(&engine, "qa-split", &server.base_url(), json!({}));
    let notes = ["测试节点 198.51.100.42", "测试节点 198.51.100.77"].map(|text| {
        let note = command(&engine, "note.add", json!({"text":text,"no_parse":true}));
        crate::modules::graph::stage_paragraphs(
            &project.session,
            note["document_id"].as_str().unwrap(),
            1,
            false,
            &[text],
        );
        note
    });
    command(&engine, "pipeline.run", json!({}));
    let mut pair = notes.map(|note| {
        let entities = command(
            &engine,
            "entity.list",
            json!({"doc":note["document_id"],"type":"ip"}),
        );
        (
            entities["items"][0]["id"].as_str().unwrap().to_owned(),
            note["note_id"].clone(),
        )
    });
    pair.sort_by(|a, b| a.0.cmp(&b.0));
    let [(a, note_a), (b, note_b)] = pair;
    let (old, note_id) = if smaller { (&a, note_a) } else { (&b, note_b) };
    let detail = command(&engine, "entity.show", json!({"id":old}));
    let mention = detail["evidence"][0]["mention_id"].as_str().unwrap();
    command(&engine, "entity.merge", json!({"a":a,"b":b}));
    command(&engine, "pipeline.run", json!({}));
    let created = command(&engine, "qa.create", json!({}));
    let conversation = created["conversation_id"].as_str().unwrap();

    let mut successor = None;
    let gui = project
        .env
        .engine()
        .with_via(clairmap_contracts::audit::Via::Gui);
    let params = json!({"conversation_id":conversation,"question":QUESTION,
        "about":{"type":"entity","id":old},"config":"qa-split",
        "expected_model":model_target(&engine, "qa-split", false)});
    let reply = gui
        .run_command_with_qa_stream(
            "qa.ask",
            params.clone(),
            |event| {
                if matches!(event, QaStreamEvent::Started { .. }) {
                    let split =
                        command(&engine, "entity.split", json!({"id":a,"mention":[mention]}));
                    successor = Some(split["basis_entity_ids"][1].clone());
                    if lose_successor {
                        let history = command(&engine, "note.history", json!({"note":note_id}));
                        command(&engine, "note.edit", json!({"note":note_id,
                            "base_version":history["versions"][0]["version_id"], "text":"修订移除节点信息","no_parse":true}));
                        command(&engine, "pipeline.run", json!({}));
                        command(&engine, "finding.run", json!({"all":true}));
                        command(&engine, "pipeline.run", json!({}));
                    }
                }
            },
        )
        .unwrap_or_else(|error| panic!("问答未进入发送准入，类别 {:?}", error.code));
    let successor = successor.expect("已登记的问答轮次与拆分");
    let error = reply.error.expect("发送前应拒绝旧编号");
    assert_eq!(serde_json::to_value(error.code).unwrap(), "ENTITY_ID_SPLIT");
    assert!(gui.take_notices().contains(&error.message));
    let advice = error.advice.unwrap();
    let mut destinations = if lose_successor {
        vec![json!(a)]
    } else {
        vec![successor]
    };
    if smaller {
        destinations.push(json!(a));
        destinations.sort_by(|a, b| a.as_str().cmp(&b.as_str()));
    }
    assert_eq!(advice.params["successor_entity_ids"], json!(destinations));
    assert_ne!(advice.params.get("can_confirm_current"), Some(&json!(true)));
    assert!(!advice.params.contains_key("current_confirmation"));
    assert!(
        advice.message.contains("重新发起问答"),
        "{}",
        advice.message
    );
    assert!(!advice.message.contains("--current"));
    assert!(server.seen().is_empty());
    assert_eq!(reply.data["status"], "failed");
    let show = command(&engine, "qa.show", json!({"conversation_id":conversation}));
    assert_eq!(show["turns"][0]["status"], "failed");
    assert_eq!(show["turns"][0]["egress_attempted"], false);
    if lose_successor {
        let fresh = gui.run_command("qa.ask", params).unwrap_err();
        let advice = fresh.advice.unwrap();
        assert_eq!(advice.params["can_confirm_current"], true);
        assert!(advice.params["current_confirmation"].is_string());
    }
}

#[test]
fn log_003_qa_audit_failure_prevents_send() {
    let project = TestProject::new();
    let server = model(false);
    let (engine, conversation, _) = fixture(&project, &server, false);
    project.session.db.tamper_for_tests(
        // xtask-allow(R1): 测试库触发器模拟准入审计失败，不读取审计内容。
        "CREATE TRIGGER llm_test_fail_qa_send BEFORE INSERT ON aud_event WHEN NEW.action = 'qa_send'
         BEGIN SELECT RAISE(ABORT, '测试审计故障'); END;"
    ).unwrap();
    let mut events = Vec::new();
    let result = engine.run_command_with_qa_stream(
        "qa.ask",
        json!({"conversation_id":conversation,"question":QUESTION}),
        |event| events.push(event),
    );
    assert!(result.is_err());
    assert!(server.seen().is_empty());
    assert!(!events.iter().any(|e| matches!(
        e,
        QaStreamEvent::Segment { .. } | QaStreamEvent::Finished { .. }
    )));
}

#[test]
fn sec_006_qa_plaintext_stays_out_of_logs_and_tempfiles() {
    let project = TestProject::new();
    let server = model(false);
    let (engine, conversation, _) = fixture(&project, &server, false);
    ask(&engine, &conversation, &mut Vec::new());
    for db in [&project.session.db, &project.runtime.global] {
        for event in list_events(db).unwrap() {
            let audit = event
                .detail
                .map_or_else(String::new, |detail| detail.to_string());
            for marker in [KEYWORD, QUESTION, "虚构事实标记甲", "虚构问答夹具"] {
                assert!(!audit.contains(marker));
            }
        }
    }
    fn scan(dir: &std::path::Path) {
        for item in std::fs::read_dir(dir).unwrap().flatten() {
            let path = item.path();
            if path.is_dir() {
                scan(&path);
            } else if item.file_type().is_ok_and(|ty| ty.is_file()) {
                let bytes = std::fs::read(path).unwrap();
                for marker in [KEYWORD, QUESTION, "虚构事实标记甲", "虚构问答夹具"] {
                    assert!(
                        !bytes
                            .windows(marker.len())
                            .any(|window| window == marker.as_bytes())
                    );
                }
            }
        }
    }
    scan(&project.env.data_dir());
}

/// 问答一段的运行日志与明文落盘检查（LOG-004、SEC-006）。导入、解析、预览与检索的一段在
/// `crates/clairmap-cli/tests/m1_privacy_e2e.rs`；网络类型只能出现在本模块，回环上的虚构模型端点因此放在这里。
#[test]
fn log_004_sec_006_qa_run_leaves_no_plaintext_in_runtime_log_data_or_key_dir() {
    const KEY: &str = "fixture-api-key-qa-log-K43G";
    const ANSWER: &str = "虚构事实标记甲";
    const TITLE: &str = "虚构问答夹具";
    let project = TestProject::new();
    let server = model(false);
    let engine = project.env.engine();
    command(
        &engine,
        "config.set",
        json!({"key":"log.level","value":"trace"}),
    );
    {
        let engine = project
            .env
            .engine()
            .with_password_input(zeroize::Zeroizing::new(KEY.to_string()));
        command(
            &engine,
            "llm.config-add",
            json!({"name":"qa-fixture","protocol":"openai","base_url":server.base_url(),
                   "model":"fake-4b","tier":1,"api_key_stdin":true}),
        );
    }
    command(&engine, "note.add", json!({"text":KEYWORD,"no_parse":true}));
    command(&engine, "search.index-run", json!({}));
    let conversation = command(&engine, "qa.create", json!({"title":TITLE}));
    let conversation = conversation["conversation_id"].as_str().unwrap();
    let asked = ask(&engine, conversation, &mut Vec::new());
    assert_eq!(asked["status"], "completed");
    assert!(asked.to_string().contains(ANSWER));
    assert!(
        server
            .seen()
            .iter()
            .any(|request| request.header("authorization") == Some(format!("Bearer {KEY}"))),
        "虚构 API Key 须真的发给模型"
    );

    let log = std::fs::read_to_string(project.env.data_dir().join("logs").join("runtime.log"))
        .expect("运行日志");
    let rows: Vec<Value> = log
        .lines()
        .map(|line| serde_json::from_str(line).expect("每行一条 JSON"))
        .collect();
    for name in [
        "llm.config-add",
        "note.add",
        "search.index-run",
        "qa.create",
        "qa.ask",
    ] {
        assert!(
            rows.iter().any(|row| row["event"] == "command.finish"
                && row["fields"]["command"] == name
                && row["fields"]["error_class"].is_null()),
            "缺少命令运行日志 {name}"
        );
    }
    assert!(rows.iter().any(|row| row["event"] == "command.begin"
        && row["fields"]["command"] == "qa.ask"
        && row["level"] == "trace"));

    let url = server.base_url();
    let markers = [KEYWORD, QUESTION, ANSWER, TITLE, KEY, url.as_str()];
    let needles: Vec<Vec<u8>> = markers
        .iter()
        .flat_map(|marker| {
            [
                marker.as_bytes().to_vec(),
                marker.encode_utf16().flat_map(u16::to_le_bytes).collect(),
            ]
        })
        .collect();
    fn scan(dir: &std::path::Path, needles: &[Vec<u8>], files: &mut usize) {
        for item in std::fs::read_dir(dir).unwrap().flatten() {
            let path = item.path();
            if path.is_dir() {
                scan(&path, needles, files);
            } else if item.file_type().is_ok_and(|ty| ty.is_file()) {
                *files += 1;
                let bytes = std::fs::read(&path).unwrap();
                assert!(
                    needles
                        .iter()
                        .all(|needle| !bytes.windows(needle.len()).any(|part| part == needle)),
                    "落盘文件残留明文标记"
                );
            }
        }
    }
    for dir in [project.env.data_dir(), project.env.key_dir()] {
        let mut files = 0;
        scan(&dir, &needles, &mut files);
        assert!(files > 0, "待扫描目录里应有文件");
    }
}

#[test]
fn llm_007_qa_cancel_stops_model_read_and_fences_completion() {
    let project = TestProject::new();
    let server = FakeServer::start(|_, _| Answer::Silent(Duration::from_secs(15)));
    let (engine, conversation, _) = fixture(&project, &server, false);
    std::thread::scope(|scope| {
        let (send, recv) = std::sync::mpsc::channel();
        let asker = scope.spawn(|| {
            engine
                .run_command_with_qa_stream(
                    "qa.ask",
                    json!({"conversation_id":conversation,"question":QUESTION}),
                    move |event| {
                        if let QaStreamEvent::Started { turn_id, .. } = event {
                            send.send(turn_id).unwrap();
                        }
                    },
                )
                .unwrap()
        });
        let turn = recv.recv_timeout(Duration::from_secs(5)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while server.seen().is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(server.seen().len(), 1);
        let stopped = command(&project.env.engine(), "qa.cancel", json!({"turn_id":turn}));
        assert_eq!(stopped["state"], "requested");
        let result = asker.join().unwrap();
        assert!(result.error.is_none());
        assert_eq!(result.data["status"], "cancelled");
        assert!(result.data.get("answer").is_none());
        let again = command(&engine, "qa.cancel", json!({"turn_id":turn}));
        assert_eq!(again["state"], "finished");
    });
}

#[test]
fn llm_007_qa_unissued_handles_never_publish() {
    let project = TestProject::new();
    let server = FakeServer::start(|request, _| {
        if request.body.get("tools").is_none() {
            answer(false, Some("r_invalid"))
        } else {
            no_calls(false)
        }
    });
    let (engine, conversation, _) = fixture(&project, &server, false);
    let mut events = Vec::new();
    let reply = engine
        .run_command_with_qa_stream(
            "qa.ask",
            json!({"conversation_id":conversation,"question":QUESTION}),
            |event| events.push(event),
        )
        .unwrap();
    assert_eq!(reply.error.unwrap().code, ErrorCode::QaModelFailed);
    assert_eq!(reply.data["reason"], "invalid_output");
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, QaStreamEvent::Segment { .. }))
    );
}

#[test]
fn llm_007_qa_source_changed_after_preview_prevents_commit() {
    let project = TestProject::new();
    let server = model(false);
    let (engine, conversation, note) = fixture(&project, &server, false);
    let mut previewed = false;
    let reply = engine
        .run_command_with_qa_stream(
            "qa.ask",
            json!({"conversation_id":conversation,"question":QUESTION}),
            |event| {
                if matches!(event, QaStreamEvent::Segment { .. }) {
                    previewed = true;
                    command(
                        &project.env.engine(),
                        "note.delete",
                        json!({"note":note["note_id"],"yes":true}),
                    );
                }
            },
        )
        .unwrap();
    assert!(previewed);
    assert_eq!(reply.error.unwrap().code, ErrorCode::Conflict);
    assert_eq!(reply.data["reason"], "source_changed");
    let saved = command(
        &engine,
        "qa.show",
        json!({"conversation_id":conversation,"turn":reply.data["turn_id"]}),
    );
    assert_eq!(saved["turns"][0]["status"], "failed");
    assert!(saved["turns"][0].get("answer").is_none());
}

#[test]
fn llm_007_qa_incomplete_stream_cannot_commit_a_buffered_end_frame() {
    let project = TestProject::new();
    let server = FakeServer::start(|request, _| {
        if request.body.get("tools").is_some() {
            return no_calls(false);
        }
        let Answer::Raw(mut bytes) = openai_stream(r#"{"type":"end","kind":"insufficient"}"#)
        else {
            panic!("模拟响应");
        };
        let end = b"data: [DONE]\n\n";
        assert!(bytes.ends_with(end));
        bytes.truncate(bytes.len() - end.len());
        Answer::Raw(bytes)
    });
    let (engine, conversation, _) = fixture(&project, &server, false);
    let reply = engine
        .run_command(
            "qa.ask",
            json!({
                "conversation_id":conversation,"question":QUESTION
            }),
        )
        .unwrap();
    assert_eq!(reply.error.unwrap().code, ErrorCode::QaModelFailed);
    assert_eq!(reply.data["reason"], "invalid_output");
    let shown = command(&engine, "qa.show", json!({"conversation_id":conversation}));
    assert!(shown["turns"][0].get("answer").is_none());
}

#[test]
fn ers_005_qa_model_and_receipt_get_notice_when_tool_queries_reassigned_id() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let selected_id = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let model_id = selected_id.clone();
    let server = FakeServer::start(move |req, index| {
        if req.body.get("tools").is_none() {
            answer(false, citation(&req.body, false).as_deref())
        } else if index == 0 {
            let id = model_id.lock().unwrap();
            let entity = json!({"id":id.as_str(),"limit":1});
            let relations = json!({"entity":id.as_str(),"limit":1});
            raw(&json!({"choices":[{"finish_reason":"tool_calls","message":{"role":"assistant","tool_calls":[
                {"type":"function","id":"call1","function":{"name":"entity_show","arguments":entity.to_string()}},
                {"type":"function","id":"call2","function":{"name":"relation_list","arguments":relations.to_string()}}
            ]}}]}).to_string(), "application/json")
        } else {
            no_calls(false)
        }
    });
    add_config(&engine, "qa-fixture", &server.base_url(), json!({}));
    let conversation = command(&engine, "qa.create", json!({}))["conversation_id"].clone();
    let (x, _, successor) = crate::modules::resolve::split_pair(&project, &engine, true);
    *selected_id.lock().unwrap() = x.clone();
    let reply = engine
        .run_command(
            "qa.ask",
            json!({"conversation_id":conversation,
        "question":format!("核对人员 {x} 的证据")}),
        )
        .unwrap();
    let seen = server.seen();
    for id in ["call1", "call2"] {
        let packet = seen
            .iter()
            .flat_map(|req| req.body["messages"].as_array().unwrap())
            .find(|message| message["role"] == "tool" && message["tool_call_id"] == id)
            .and_then(|message| message["content"].as_str())
            .expect("模型应收到工具回包");
        assert!(
            packet.contains("换了指向") && packet.contains(&x) && packet.contains(&successor),
            "模型收到的工具回包应同时说明旧号和新号"
        );
    }
    assert!(
        engine
            .take_notices()
            .iter()
            .any(|notice| notice.contains("换了指向")
                && notice.contains(&x)
                && notice.contains(&successor)),
        "用户应收到换向提示"
    );
    assert_eq!(reply.data["status"], "completed");
}

/// 因撤销列退役的人，重新分析表头找回后再问，答得上来、有出处，图谱里仍是“已确认”。
#[test]
fn ers_005_llm_006_qa_answers_about_people_restored_by_header_rerun() {
    let selected = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let model_id = selected.clone();
    let server = FakeServer::start(move |req, _| {
        let reference = citation(&req.body, false);
        if req.body.get("tools").is_none() {
            answer(false, reference.as_deref())
        } else if reference.is_some() {
            no_calls(false)
        } else {
            let args = json!({"id":model_id.lock().unwrap().as_str(),"limit":5});
            raw(&json!({"choices":[{"finish_reason":"tool_calls","message":{"role":"assistant","tool_calls":[
                {"type":"function","id":"call1","function":{"name":"entity_show","arguments":args.to_string()}}
            ]}}]}).to_string(), "application/json")
        }
    });
    let about = |engine: &Engine, id: &str, name: &str| {
        let conversation = command(engine, "qa.create", json!({}))["conversation_id"].clone();
        json!({"conversation_id":conversation,"question":format!("核对人员 {name} 的状态"),
            "about":{"type":"entity","id":id}})
    };
    crate::modules::resolve::people_restored_after_column_revoke(
        |engine| {
            add_config(engine, "qa-fixture", &server.base_url(), json!({}));
        },
        |engine, [_, (split, name)]| {
            // 拆出的编号此时没有有效证据，不外送。
            let error = engine
                .run_command("qa.ask", about(engine, split, name))
                .unwrap_err();
            assert_eq!(error.code, ErrorCode::EntityIdSplit);
            // 清单里此时也找不到，要指出 entity show 里有找回的办法。
            assert!(
                error.message.contains(
                    "这个编号已经没有有效证据，请到实体清单里按名称找；\
                     找不到，用 entity show 看这个编号怎么找回。"
                ),
                "{}",
                error.message
            );
            assert!(server.seen().is_empty());
        },
        |engine, people| {
            for (id, name) in people {
                selected.lock().unwrap().clone_from(id);
                let before = server.seen().len();
                let reply = engine
                    .run_command("qa.ask", about(engine, id, name))
                    .expect("找回后不用确认就能提问");
                assert!(reply.error.is_none(), "{:?}", reply.error);
                assert_eq!(reply.data["status"], "completed", "{}", reply.data);
                let seen = server.seen();
                let packet = seen[before..]
                    .iter()
                    .flat_map(|req| req.body["messages"].as_array().unwrap())
                    .find(|message| message["role"] == "tool" && message["tool_call_id"] == "call1")
                    .and_then(|message| message["content"].as_str())
                    .expect("模型应收到工具回包");
                assert!(packet.contains(id.as_str()), "{packet}");
                assert!(packet.contains(name), "{packet}");
                // 有出处的段落才算答上来了。
                assert!(
                    citation(&seen.last().unwrap().body, false).is_some(),
                    "{packet}"
                );
                assert_eq!(
                    reply.data["answer"]["segments"][0]["text"], "虚构事实标记甲",
                    "{}",
                    reply.data
                );
                assert_eq!(reply.data["citations"].as_array().unwrap().len(), 1);
                // 问答的工具只交原文与出处，不带人工状态；状态在图谱里核。
                let shown = command(engine, "entity.show", json!({"id":id}));
                assert_eq!(shown["entity"]["state"], "confirmed");
                assert_eq!(shown["entity"]["retired"], false);
            }
        },
    );
}

#[test]
fn ers_005_qa_renews_expired_desktop_confirmation_without_sending() {
    use clairmap_contracts::{audit::Via, cli::ErrorCode};

    let project = TestProject::new();
    let engine = project.env.engine().with_via(Via::Gui);
    let model = FakeServer::start(|request, _| {
        if request.body.get("tools").is_none() {
            answer(false, None)
        } else {
            no_calls(false)
        }
    });
    add_config(&engine, "local", &model.base_url(), json!({"kind":"local"}));
    let (current, old_id) =
        crate::modules::resolve::split_pair_losing_successor(&project, &engine, true);
    let conversation = command(&engine, "qa.create", json!({}))["conversation_id"].clone();
    let mut args = json!({"conversation_id":conversation,"config":"local","question":QUESTION,
        "about":{"type":"entity","id":old_id},"expected_model":model_target(&engine, "local", false)});
    crate::commands::expire_next_confirmation_for_test();
    let first = engine.run_command("qa.ask", args.clone()).unwrap_err();
    assert_eq!(first.code, ErrorCode::EntityIdSplit);
    let stale = first.advice.unwrap().params["current_confirmation"].clone();
    args["current"] = json!(true);
    args["current_confirmation"] = stale.clone();
    let expired = engine.run_command("qa.ask", args.clone()).unwrap_err();
    assert_eq!(expired.code, ErrorCode::Conflict);
    assert_eq!(expired.message, "确认已过期，请重新确认");
    let params = expired.advice.unwrap().params;
    assert_eq!(params["confirmation_reason"], "expired");
    assert_eq!(params["current_entity_id"], current);
    assert!(model.seen().is_empty());
    assert!(params["current_confirmation"].is_string());
    assert!(params["current_confirmation"] != stale);
    args["current_confirmation"] = params["current_confirmation"].clone();
    let reply = engine.run_command("qa.ask", args).unwrap();
    assert_eq!(reply.data["status"], "completed");
    assert_eq!(model.seen().len(), 2);
}

#[test]
fn ers_005_qa_current_confirmation_is_audited_and_not_inherited_by_retry() {
    use clairmap_contracts::{
        audit::{AuditAction, Via},
        cli::ErrorCode,
    };

    let project = TestProject::new();
    let engine = project.env.engine().with_via(Via::Gui);
    let server = || {
        FakeServer::start(|request, _| {
            if request.body.get("tools").is_none() {
                answer(false, None)
            } else {
                no_calls(false)
            }
        })
    };
    let hosted = server();
    let local = server();
    add_config(
        &engine,
        "qa-current",
        &hosted.base_url(),
        json!({"kind":"self-hosted"}),
    );
    add_config(&engine, "local", &local.base_url(), json!({"kind":"local"}));
    command(&engine, "llm.config-default", json!({"name":"local"}));
    let (root, old_id) =
        crate::modules::resolve::split_pair_losing_successor(&project, &engine, true);
    let conversation = command(&engine, "qa.create", json!({}))["conversation_id"].clone();
    let mut args = json!({"conversation_id":conversation,"config":"qa-current","question":QUESTION,
        "about":{"type":"entity","id":old_id},"expected_model":model_target(&engine, "qa-current", false)});
    let error = engine.run_command("qa.ask", args.clone()).unwrap_err();
    assert_eq!(error.code, ErrorCode::EntityIdSplit);
    let advice = error.advice.unwrap();
    assert_eq!(advice.params["can_confirm_current"], true);
    assert_eq!(advice.params["current_entity_id"], root);
    assert!(
        advice.params["current_confirmation_deadline_ms"]
            .as_u64()
            .unwrap()
            >= 299_999
    );
    assert!(hosted.seen().is_empty());
    args["current"] = json!(true);
    args["current_confirmation"] = advice.params["current_confirmation"].clone();
    let accepted = engine
        .run_command("qa.ask", args)
        .expect("首问应按确认的当前一方执行");
    assert!(accepted.error.is_none(), "{:?}", accepted.error);
    let accepted = accepted.data;
    assert_eq!(accepted["status"], "completed");
    let before_retry = hosted.seen().len();
    let mut retry = json!({"conversation_id":conversation,"retry_of":accepted["turn_id"],"config":"local",
            "expected_model":model_target(&engine, "local", false)});
    let blocked = engine.run_command("qa.ask", retry.clone()).unwrap_err();
    assert_eq!(blocked.code, ErrorCode::EntityIdSplit);
    assert_eq!(hosted.seen().len(), before_retry);
    assert!(local.seen().is_empty());
    retry["current"] = json!(true);
    retry["current_confirmation"] = blocked.advice.unwrap().params["current_confirmation"].clone();
    let confirmed_retry = engine
        .run_command("qa.ask", retry)
        .expect("重试应按再次确认的当前一方执行");
    assert!(
        confirmed_retry.error.is_none(),
        "{:?}",
        confirmed_retry.error
    );
    let confirmed_retry = confirmed_retry.data;
    assert_eq!(confirmed_retry["status"], "completed");
    assert_eq!(confirmed_retry["retry_of"], accepted["turn_id"]);
    assert_eq!(hosted.seen().len(), before_retry);
    assert_eq!(local.seen().len(), 2);
    let events = list_events(&project.session.db).unwrap();
    for action in [AuditAction::QaTurn, AuditAction::QaSend] {
        let action = crate::infra::db::enum_text(&action).unwrap();
        assert!(events.iter().any(|event| {
            event.action == action
                && event.detail.as_ref().is_some_and(|detail| {
                    detail["confirmed_current_side"] == true
                        && detail["confirmation_result"] == "verified"
                })
        }));
    }
}
