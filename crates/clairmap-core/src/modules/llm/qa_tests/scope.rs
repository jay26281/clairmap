//! 换了选中的资料之后，历史证据与引用只在新选中的范围里。

use std::sync::{Arc, Mutex};

use clairmap_contracts::ir::BlockKind;

use super::accuracy::import;
use super::*;
use crate::test_support::ReadDeadline;

/// 两份资料各自独有的原文。检索词两份都命中，模型因此能从工具结果里拿到另一份的句柄。
const FIRST: &str = "虚构验收节点甲份独有原文丙丁";
const SECOND: &str = "虚构验收节点乙份独有原文戊己";

/// 一轮里假模型要做的事。
#[derive(Default, Clone)]
struct Script {
    /// 规划阶段调用的工具；`None` 时直接结束规划。
    tool: Option<Value>,
    /// 每个标记出一个事实段，引用能看到的、原文含该标记的那条证据。
    cite: Vec<&'static str>,
}

/// 请求里模型看得见的证据：工具结果的记录与历史证据。
fn evidence(body: &Value) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for message in body["messages"].as_array().unwrap() {
        let Some(content) = message["content"].as_str() else {
            continue;
        };
        let Ok(packet) = serde_json::from_str::<Value>(content) else {
            continue;
        };
        for key in ["records", "evidence"] {
            for record in packet[key].as_array().into_iter().flatten() {
                if let (Some(id), Some(text)) = (
                    record["citation_id"].as_str(),
                    record["excerpt"]["text"].as_str(),
                ) {
                    found.push((id.to_owned(), text.to_owned()));
                }
            }
        }
    }
    found
}

fn scripted(script: Arc<Mutex<Script>>) -> FakeServer {
    FakeServer::start(move |request, _| {
        let script = script.lock().unwrap().clone();
        let body = &request.body;
        if body["stream"] != true {
            let called = body["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|message| message["role"] == "tool");
            return match script.tool {
                Some(tool) if !called => raw(
                    &json!({"choices":[{"finish_reason":"tool_calls",
                        "message":{"role":"assistant","tool_calls":[tool]}}]})
                    .to_string(),
                    "application/json",
                ),
                _ => no_calls(false),
            };
        }
        let seen = evidence(body);
        let mut frames: Vec<_> = script
            .cite
            .iter()
            .filter_map(|marker| {
                let (id, _) = seen.iter().find(|(_, text)| text.contains(marker))?;
                Some(json!({"type":"segment","text":format!("事实：{marker}"),"citation_ids":[id]}))
            })
            .collect();
        let kind = if frames.is_empty() {
            "insufficient"
        } else {
            "answered"
        };
        frames.push(json!({"type":"end","kind":kind}));
        let lines: Vec<_> = frames.iter().map(Value::to_string).collect();
        openai_stream(&lines.join("\n"))
    })
}

fn tool(name: &str, args: Value) -> Option<Value> {
    Some(json!({"type":"function","id":"call1",
        "function":{"name":name,"arguments":args.to_string()}}))
}

fn show(document: &str) -> Option<Value> {
    tool("doc_show", json!({"document":document,"limit":4}))
}

fn search_both() -> Option<Value> {
    tool(
        "search_project-text",
        json!({"query":"虚构验收节点","limit":8}),
    )
}

struct Pair {
    project: TestProject,
    engine: Engine,
    server: FakeServer,
    script: Arc<Mutex<Script>>,
    conversation: String,
    first: String,
    second: String,
}

impl Pair {
    fn new(tier: u8) -> Self {
        Self::with_texts(tier, [FIRST.into(), SECOND.into()])
    }

    fn with_texts(tier: u8, texts: [String; 2]) -> Self {
        let project = TestProject::new();
        let engine = project.env.engine();
        let [first, second] =
            [("first.txt", &texts[0]), ("second.txt", &texts[1])].map(|(name, text)| {
                let path = project.env.root().join(name);
                std::fs::write(&path, text).expect("写夹具");
                import(
                    &engine,
                    &project.session,
                    &path,
                    [(BlockKind::Paragraph, text.clone())],
                )
            });
        command(&engine, "search.index-run", json!({}));
        let script = Arc::new(Mutex::new(Script::default()));
        let server = scripted(Arc::clone(&script));
        add_config(
            &engine,
            "qa-scope",
            &server.base_url(),
            json!({"tier":tier}),
        );
        let conversation = command(&engine, "qa.create", json!({}));
        let conversation = conversation["conversation_id"].as_str().unwrap().into();
        Self {
            project,
            engine,
            server,
            script,
            conversation,
            first,
            second,
        }
    }

    /// 问一轮，返回整轮与这一轮发给模型的请求体。
    fn ask(&self, about: Option<Value>, script: Script) -> (Value, Vec<Value>) {
        self.ask_question(QUESTION, about, script)
    }

    fn ask_question(
        &self,
        question: &str,
        about: Option<Value>,
        script: Script,
    ) -> (Value, Vec<Value>) {
        *self.script.lock().unwrap() = script;
        let before = self.server.seen().len();
        let mut params = json!({"conversation_id":self.conversation,"question":question});
        if let Some(about) = about {
            params["about"] = about;
        }
        self.engine.take_advice();
        // 读历史有 2 秒期限，并行跑测试时会超，整轮历史因此丢掉；这里验的是历史里放什么，放开期限。
        let turn = ReadDeadline::Unbounded.with(|| command(&self.engine, "qa.ask", params));
        assert_eq!(turn["status"], "completed", "终止原因 {}", turn["reason"]);
        let requests = self
            .server
            .seen()
            .into_iter()
            .skip(before)
            .map(|request| request.body)
            .collect();
        (turn, requests)
    }

    fn advice(&self) -> Vec<clairmap_contracts::cli::CommandAdvice> {
        self.engine.take_advice()
    }
}

fn document(id: &str) -> Option<Value> {
    Some(json!({"type":"document","id":id}))
}

fn cited_documents(turn: &Value) -> Vec<String> {
    turn["citations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|citation| citation["location"]["document_id"].as_str().unwrap().into())
        .collect()
}

fn texts(turn: &Value) -> Vec<&str> {
    turn["answer"]["segments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|segment| segment["text"].as_str().unwrap())
        .collect()
}

#[test]
fn llm_007_qa_switched_document_neither_sends_nor_cites_the_previous_one() {
    // 两个方向都要成立。
    for reverse in [false, true] {
        let pair = Pair::new(2);
        let mut order = [(&pair.first, FIRST), (&pair.second, SECOND)];
        if reverse {
            order.reverse();
        }
        let [(old, old_text), (new, new_text)] = order;
        let (turn, _) = pair.ask(
            document(old),
            Script {
                tool: show(old),
                cite: vec![old_text],
            },
        );
        assert_eq!(cited_documents(&turn), std::slice::from_ref(old));
        let (turn, requests) = pair.ask(
            document(new),
            Script {
                tool: search_both(),
                cite: vec![old_text, new_text],
            },
        );
        // 第一次规划时还没有工具结果，请求里只可能从历史带进旧原文。
        assert!(!requests[0].to_string().contains(old_text));
        assert!(evidence(&requests[0]).is_empty());
        assert_eq!(texts(&turn), [format!("事实：{new_text}")]);
        assert_eq!(cited_documents(&turn), std::slice::from_ref(new));
        assert_eq!(turn["answer"]["kind"], "limited");
        assert_eq!(turn["answer"]["gaps"], json!(["insufficient_evidence"]));
        let advice = pair.advice();
        let out = advice
            .iter()
            .find(|item| item.code == "qa.citation_out_of_scope")
            .expect("要说明引用为什么被去掉");
        assert_eq!(
            out.message,
            "有 1 段回答的引用不在选中的资料里，已整段去掉。要问别处，去掉“关于”（命令行是 --about）再问整个项目。"
        );
    }
}

#[test]
fn llm_007_qa_answer_with_only_out_of_scope_citations_is_insufficient() {
    let pair = Pair::new(2);
    let (turn, _) = pair.ask(
        document(&pair.second),
        Script {
            tool: search_both(),
            cite: vec![FIRST],
        },
    );
    assert_eq!(turn["answer"]["kind"], "insufficient");
    assert_eq!(turn["answer"]["label"], "insufficient");
    assert_eq!(turn["answer"]["segments"], json!([]));
    assert_eq!(turn["answer"]["gaps"], json!(["insufficient_evidence"]));
    assert_eq!(turn["citations"], json!([]));
    assert!(
        pair.advice()
            .iter()
            .any(|item| item.code == "qa.citation_out_of_scope")
    );
}

#[test]
fn llm_007_qa_history_stays_usable_when_the_selection_still_covers_it() {
    let pair = Pair::new(2);
    let (first, _) = pair.ask(
        document(&pair.first),
        Script {
            tool: show(&pair.first),
            cite: vec![FIRST],
        },
    );
    // 没有换资料：历史证据照旧可引用，不用重新查。
    let (turn, _) = pair.ask(
        document(&pair.first),
        Script {
            tool: None,
            cite: vec![FIRST],
        },
    );
    assert_eq!(
        cited_documents(&turn),
        std::slice::from_ref(&pair.first),
        "缺口 {}",
        turn["answer"]["gaps"]
    );
    // 不带“关于”问整个项目：不受限。
    let (turn, _) = pair.ask(
        None,
        Script {
            tool: None,
            cite: vec![FIRST],
        },
    );
    assert_eq!(cited_documents(&turn), std::slice::from_ref(&pair.first));
    let (second, _) = pair.ask(
        document(&pair.second),
        Script {
            tool: show(&pair.second),
            cite: vec![SECOND],
        },
    );
    // 范围扩大到两份资料（跨资料的多处选区）：两边的历史证据都可引用。
    let anchors = [&first, &second].map(|turn| turn["citations"][0]["location"].clone());
    let (turn, _) = pair.ask(
        Some(json!({"type":"source_locations","locations":anchors})),
        Script {
            tool: None,
            cite: vec![FIRST, SECOND],
        },
    );
    // 引用按历史的先后排，这里只看两份都在。
    let mut cited = cited_documents(&turn);
    cited.sort();
    let mut both = [pair.first.clone(), pair.second.clone()];
    both.sort();
    assert_eq!(cited, both);
    // 单处选区按它所在的资料算范围。
    let (turn, requests) = pair.ask(
        Some(json!({"type":"source_location","location":anchors[1]})),
        Script {
            tool: None,
            cite: vec![SECOND],
        },
    );
    assert!(!requests[0].to_string().contains(FIRST));
    assert_eq!(cited_documents(&turn), std::slice::from_ref(&pair.second));
    assert!(
        !pair
            .advice()
            .iter()
            .any(|item| item.code == "qa.citation_out_of_scope")
    );
    let _ = &pair.project;
}

/// 上下文 8192 时一次请求的上限（字节）。
const LIMIT: usize = (8192 - 1024) * 2;
const OLDEST: &str = "虚构验收节点最早一轮原文庚辛";
const NEWER: &str = "虚构验收节点较近一轮原文壬癸";

fn sized(body: &Value) -> usize {
    body.to_string().len()
}

/// 两份各约 `bytes` 字节的资料。
fn long_pair(bytes: usize) -> Pair {
    let pad = "字".repeat(bytes / 3);
    Pair::with_texts(1, [format!("{OLDEST}{pad}"), format!("{NEWER}{pad}")])
}

/// 问一个短问题并引用一份资料。返回这一轮第一次规划的请求。
fn cite_one(pair: &Pair, document: &str, marker: &'static str) -> Value {
    let (turn, mut requests) = pair.ask(
        None,
        Script {
            tool: show(document),
            cite: vec![marker],
        },
    );
    assert_eq!(texts(&turn), [format!("事实：{marker}")]);
    requests.remove(0)
}

/// 让不带历史的首次规划请求离上限还差 `slack` 字节的问题。
fn question_with_slack(first_request: &Value, slack: usize) -> String {
    let fixed = sized(first_request) - QUESTION.len();
    "问".repeat((LIMIT - fixed - slack) / 3)
}

/// 一轮历史消息在请求里占的字节数：第二轮的首次规划里只有第一轮这一条历史。
fn history_size(second_request: &Value) -> usize {
    sized(&second_request["messages"][1])
}

#[test]
fn llm_007_qa_oversized_planning_drops_the_oldest_history_first_and_still_queries() {
    let pair = long_pair(900);
    let first_request = cite_one(&pair, &pair.first, OLDEST);
    let second_request = cite_one(&pair, &pair.second, NEWER);
    // 放得下一轮历史，放不下两轮。
    let history = history_size(&second_request);
    let question = question_with_slack(&first_request, history * 3 / 2);
    let (turn, requests) = pair.ask_question(
        &question,
        None,
        Script {
            tool: tool("search_project-text", json!({"query":"查无此词","limit":1})),
            cite: vec![OLDEST, NEWER],
        },
    );
    assert!(sized(&requests[0]) <= LIMIT);
    let planning = requests[0].to_string();
    assert!(planning.contains(NEWER) && !planning.contains(OLDEST));
    assert_eq!(turn["counts"]["tool_attempts"], 1);
    assert_eq!(texts(&turn), [format!("事实：{NEWER}")]);
    assert!(
        requests
            .iter()
            .all(|request| !request.to_string().contains(OLDEST))
    );
    let advice = pair.advice();
    let dropped = advice
        .iter()
        .find(|item| item.code == "qa.history_trimmed")
        .expect("要说明去掉了历史证据");
    assert_eq!(
        dropped.message,
        "为放下本轮请求，去掉了前 1 轮的历史证据（共 1 条）。"
    );
    assert_eq!(dropped.params["turns"], 1);
    assert_eq!(dropped.params["records"], 1);
    assert!(!advice.iter().any(|item| item.code == "qa.not_searched"));
    let audit = list_events(&pair.project.session.db).unwrap();
    assert!(audit.iter().all(|event| {
        !event
            .detail
            .as_ref()
            .is_some_and(|detail| detail.to_string().contains(OLDEST))
    }));
}

#[test]
fn llm_007_qa_planning_that_cannot_fit_says_nothing_was_searched() {
    let pair = long_pair(600);
    let first_request = cite_one(&pair, &pair.first, OLDEST);
    // 不带历史也超限，但不带工具说明的作答请求还放得下。
    let fixed = sized(&first_request) - QUESTION.len();
    let question = "问".repeat((LIMIT - fixed) / 3 + 100);
    let (turn, requests) = pair.ask_question(
        &question,
        None,
        Script {
            tool: show(&pair.first),
            cite: vec![OLDEST],
        },
    );
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0]["stream"], true);
    assert!(!requests[0].to_string().contains(OLDEST));
    assert_eq!(turn["counts"]["tool_attempts"], 0);
    assert_eq!(turn["answer"]["kind"], "insufficient");
    assert!(
        turn["answer"]["gaps"]
            .as_array()
            .unwrap()
            .contains(&json!("budget_exceeded"))
    );
    let advice = pair.advice();
    assert!(
        advice
            .iter()
            .any(|item| item.code == "qa.not_searched"
                && item.message.contains("这一轮没有查资料"))
    );
    assert!(advice.iter().any(|item| item.code == "qa.history_trimmed"));
}

#[test]
fn llm_007_qa_history_is_kept_for_the_answer_when_dropping_it_cannot_help_planning() {
    let pair = Pair::with_texts(1, [OLDEST.into(), format!("{NEWER}{}", "字".repeat(800))]);
    let first_request = cite_one(&pair, &pair.first, OLDEST);
    // 带着一轮历史，首次规划放得下；加上长资料的工具结果后，去掉历史也放不下。
    let question = question_with_slack(&first_request, 1600);
    let (turn, requests) = pair.ask_question(
        &question,
        None,
        Script {
            tool: show(&pair.second),
            cite: vec![NEWER],
        },
    );
    assert_eq!(turn["counts"]["tool_attempts"], 1);
    assert_eq!(requests.len(), 2);
    let answer = &requests[1];
    assert_eq!(answer["stream"], true);
    assert!(answer.to_string().contains(OLDEST));
    assert_eq!(texts(&turn), [format!("事实：{NEWER}")]);
    assert_eq!(turn["answer"]["gaps"], json!(["budget_exceeded"]));
    assert!(
        !pair
            .advice()
            .iter()
            .any(|item| item.code == "qa.history_trimmed")
    );
}
