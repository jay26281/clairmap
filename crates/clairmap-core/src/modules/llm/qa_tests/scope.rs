//! 换了选中的资料之后，历史证据与引用只在新选中的范围里。

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use clairmap_contracts::ingest::ReadAs;
use clairmap_contracts::ir::BlockKind;

use super::accuracy::{import, publish};
use super::*;
use crate::commands::qa_tools::{Proof, Tools};
use crate::modules::ingest::{
    self, DocumentVisibility, Reparse, test_support::write_tx, visibility_fixture,
};
use crate::test_support::ReadDeadline;

/// 两份资料各自独有的原文。检索词两份都命中，模型因此能从工具结果里拿到另一份的句柄。
const FIRST: &str = "虚构验收节点甲份独有原文丙丁";
const SECOND: &str = "虚构验收节点乙份独有原文戊己";

/// 一轮里假模型要做的事。
#[derive(Default, Clone)]
struct Script {
    /// 规划阶段调用的工具（数组表示一次调用几个）；`None` 时直接结束规划。
    tool: Option<Value>,
    /// 每个标记出一个事实段，引用能看到的、原文含该标记的那条证据；`甲+乙` 是一段引用两条。
    cite: Vec<&'static str>,
}

/// 请求里模型看得见的证据：工具结果的记录、历史证据与选区。
fn evidence(body: &Value) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for message in body["messages"].as_array().unwrap() {
        let Some(content) = message["content"].as_str() else {
            continue;
        };
        let Ok(packet) = serde_json::from_str::<Value>(content) else {
            continue;
        };
        let selection = &packet["about"]["selection"];
        if let (Some(id), Some(text)) = (
            selection["citation_id"].as_str(),
            selection["text"].as_str(),
        ) {
            found.push((id.to_owned(), text.to_owned()));
        }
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
        if body.get("tools").is_some() {
            let called = body["messages"]
                .as_array()
                .unwrap()
                .iter()
                .any(|message| message["role"] == "tool");
            return match script.tool {
                Some(tool) if !called => raw(
                    &json!({"choices":[{"finish_reason":"tool_calls",
                        "message":{"role":"assistant",
                            "tool_calls":if tool.is_array() { tool } else { json!([tool]) }}}]})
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
                let ids: Vec<_> = marker
                    .split('+')
                    .map(|part| {
                        let (id, _) = seen.iter().find(|(_, text)| text.contains(part))?;
                        Some(id)
                    })
                    .collect::<Option<_>>()?;
                Some(json!({"type":"segment","text":format!("事实：{marker}"),"citation_ids":ids}))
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

const BUNDLE: &str = "虚构验收包外层说明原文子丑";
const MEMBER: &str = "虚构验收包直接成员原文寅卯";
const INNER: &str = "虚构验收包内层说明原文辰巳";
const DEEP: &str = "虚构验收包最深成员原文午未";

struct Bundle {
    root: String,
    member: String,
    inner: String,
    deep: String,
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

    /// 再导入一份资料。
    fn add(&self, name: &str, text: &str) -> String {
        let path = self.project.env.root().join(name);
        std::fs::write(&path, text).expect("写夹具");
        let document = import(
            &self.engine,
            &self.project.session,
            &path,
            [(BlockKind::Paragraph, text.to_owned())],
        );
        command(&self.engine, "search.index-run", json!({}));
        document
    }

    /// 同一项目里另开一段对话。
    fn restart(&mut self) {
        let conversation = command(&self.engine, "qa.create", json!({}));
        self.conversation = conversation["conversation_id"].as_str().unwrap().into();
    }

    /// 另开一段对话，先由 `seed` 写入记录。
    fn restart_on(&self, seed: impl FnOnce(&str)) -> String {
        let conversation = command(&self.engine, "qa.create", json!({}));
        let conversation: String = conversation["conversation_id"].as_str().unwrap().into();
        seed(&conversation);
        conversation
    }

    /// 导入一个容器：`bundle.zip` 里有 `member.txt` 和 `inner.zip`，后者里有 `deep.txt`。
    fn bundle(&self) -> Bundle {
        let path = self.project.env.root().join("bundle.zip");
        std::fs::write(&path, BUNDLE).expect("写夹具");
        let session = &self.project.session;
        let report = command(
            &self.engine,
            "import",
            json!({"project":session.id,"paths":[path],"no_parse":true}),
        );
        let root: String = report["items"][0]["document_id"].as_str().unwrap().into();
        let paragraph = |text: &str| [(BlockKind::Paragraph, text.to_owned())];
        let [member, inner] = publish(
            session,
            &root,
            BUNDLE.as_bytes(),
            paragraph(BUNDLE),
            &[("member.txt", MEMBER), ("inner.zip", INNER)],
        )
        .try_into()
        .unwrap();
        publish(session, &member, MEMBER.as_bytes(), paragraph(MEMBER), &[]);
        let [deep] = publish(
            session,
            &inner,
            INNER.as_bytes(),
            paragraph(INNER),
            &[("deep.txt", DEEP)],
        )
        .try_into()
        .unwrap();
        publish(session, &deep, DEEP.as_bytes(), paragraph(DEEP), &[]);
        command(&self.engine, "search.index-run", json!({}));
        Bundle {
            root,
            member,
            inner,
            deep,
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
fn llm_007_qa_oversized_planning_skips_the_oldest_history_and_still_queries() {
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
    // 只有规划略过了最早一轮；作答放得下，历史是全的，也就没有裁剪可说。
    let answer = requests.last().unwrap().to_string();
    assert!(answer.contains(OLDEST) && answer.contains(NEWER));
    assert_eq!(
        texts(&turn),
        [format!("事实：{OLDEST}"), format!("事实：{NEWER}")]
    );
    assert!(
        !turn["answer"]["gaps"]
            .as_array()
            .unwrap()
            .contains(&json!("context_truncated"))
    );
    let advice = pair.advice();
    assert!(!advice.iter().any(|item| item.code == "qa.history_trimmed"));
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
    // 不带历史规划也放不下：这一轮没查资料。作答不带工具说明，连历史放得下。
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
    assert!(requests[0].get("tools").is_none());
    assert!(requests[0].to_string().contains(OLDEST));
    assert_eq!(turn["counts"]["tool_attempts"], 0);
    assert_eq!(texts(&turn), [format!("事实：{OLDEST}")]);
    assert_eq!(turn["answer"]["kind"], "limited");
    assert_eq!(turn["answer"]["gaps"], json!(["budget_exceeded"]));
    let advice = pair.advice();
    assert!(
        advice
            .iter()
            .any(|item| item.code == "qa.not_searched"
                && item.message.contains("这一轮没有查资料"))
    );
    assert!(!advice.iter().any(|item| item.code == "qa.history_trimmed"));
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
    assert!(answer.get("tools").is_none());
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

#[test]
fn llm_007_qa_answer_keeps_history_that_only_a_later_planning_round_had_to_drop() {
    // 第一次规划带着历史放得下；查回另一份之后放不下。作答的请求不带工具说明，两份都要在。
    let mut pair = Pair::with_texts(1, [format!("{OLDEST}{}", "字".repeat(500)), NEWER.into()]);
    let first_request = cite_one(&pair, &pair.first, OLDEST);
    let (_, probe) = pair.ask(None, Script::default());
    let history = history_size(&probe[0]);
    pair.restart();
    cite_one(&pair, &pair.first, OLDEST);
    let question = question_with_slack(&first_request, history + 300);
    let (turn, requests) = pair.ask_question(
        &question,
        None,
        Script {
            tool: show(&pair.second),
            cite: vec![OLDEST, NEWER],
        },
    );
    assert_eq!(turn["counts"]["tool_attempts"], 1);
    let answer = requests.last().unwrap().to_string();
    assert!(answer.contains(OLDEST) && answer.contains(NEWER));
    assert_eq!(
        texts(&turn),
        [format!("事实：{OLDEST}"), format!("事实：{NEWER}")]
    );
}

#[test]
fn llm_007_qa_selected_container_covers_its_members_at_every_depth() {
    let pair = Pair::new(2);
    let bundle = pair.bundle();
    for (document_id, text) in [(&bundle.member, MEMBER), (&bundle.deep, DEEP)] {
        let (turn, _) = pair.ask(
            document(&bundle.root),
            Script {
                tool: show(document_id),
                cite: vec![text],
            },
        );
        assert_eq!(cited_documents(&turn), std::slice::from_ref(document_id));
    }
}

fn codes(advice: &[clairmap_contracts::cli::CommandAdvice]) -> Vec<&str> {
    advice.iter().map(|item| item.code.as_str()).collect()
}

/// 发给模型的“关于”信息。
fn about_of(request: &Value) -> Value {
    request["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|message| serde_json::from_str::<Value>(message["content"].as_str()?).ok())
        .find_map(|packet| packet.get("about").cloned())
        .unwrap_or(Value::Null)
}

#[test]
fn llm_007_qa_scoped_insufficient_answer_says_how_to_look_elsewhere() {
    let pair = Pair::new(2);
    let nothing = || Script {
        tool: None,
        cite: Vec::new(),
    };
    let (turn, _) = pair.ask(document(&pair.first), nothing());
    assert_eq!(turn["answer"]["kind"], "insufficient");
    let advice = pair.advice();
    let scoped = advice
        .iter()
        .find(|item| item.code == "qa.scope_insufficient")
        .expect("要说明只看了选中的资料");
    assert_eq!(
        scoped.message,
        "只看了选中的资料，要查别处请去掉“关于”（命令行是 --about）再问。"
    );
    // 问整个项目而证据不足，没有范围可说。
    let (turn, _) = pair.ask(None, nothing());
    assert_eq!(turn["answer"]["kind"], "insufficient");
    assert!(!codes(&pair.advice()).contains(&"qa.scope_insufficient"));
    // 桌面上不提命令行参数。
    let desktop = pair
        .project
        .env
        .engine()
        .with_via(clairmap_contracts::audit::Via::Gui);
    *pair.script.lock().unwrap() = Script {
        tool: search_both(),
        cite: vec![SECOND],
    };
    let ask = || {
        ReadDeadline::Unbounded.with(|| {
            command(
                &desktop,
                "qa.ask",
                json!({"conversation_id":pair.conversation,"question":QUESTION,
                    "about":{"type":"document","id":pair.first},
                    "expected_model":model_target(&desktop, "qa-scope", false)}),
            )
        })
    };
    assert_eq!(ask()["status"], "completed");
    let advice = desktop.take_advice();
    let out = advice
        .iter()
        .find(|item| item.code == "qa.citation_out_of_scope")
        .expect("要说明引用为什么被去掉");
    assert_eq!(
        out.message,
        "有 1 段回答的引用不在选中的资料里，已整段去掉。要问别处，去掉“关于”再问整个项目。"
    );
    // 已经说了引用被去掉，不再重复一条。
    assert!(!codes(&advice).contains(&"qa.scope_insufficient"));
}

#[test]
fn llm_007_qa_scoped_turn_tells_the_model_it_may_only_cite_the_selection() {
    let pair = Pair::new(2);
    let (turn, requests) = pair.ask(document(&pair.first), Script::default());
    assert_eq!(turn["model"]["template_version"], "qa-8");
    for request in &requests {
        let rule = about_of(request)["citation_rule"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(rule.contains("只能引用选中的资料"));
        assert!(rule.contains("不要说别处没有"));
    }
    let (_, requests) = pair.ask(None, Script::default());
    assert!(
        requests
            .iter()
            .all(|request| about_of(request)["citation_rule"].is_null())
    );
}

#[test]
fn llm_007_qa_turn_stored_by_the_older_template_continues_within_scope() {
    use crate::infra::db::{AuditDetail, OpSpec, SqlError};
    use crate::modules::{llm::qa as model, qa};

    let mut pair = Pair::new(2);
    // 旧版的轮：选中乙，来源里却带着历史里甲的原文。用一轮不限范围、两份都引用的真实记录改造。
    let (asked, _) = pair.ask(
        None,
        Script {
            tool: search_both(),
            cite: vec![FIRST, SECOND],
        },
    );
    let session = &pair.project.session;
    let stored = session
        .db
        .read(|view| qa::turn(view, &session.id, asked["turn_id"].as_str().unwrap()))
        .unwrap()
        .unwrap();
    let loaded = model::Model::load(
        &pair.project.runtime.global,
        model::ModelSelector::Name("qa-scope"),
    )
    .unwrap()
    .with_template("qa-7")
    .unwrap();
    let conversation = pair.restart_on(|conversation| {
        let mut old = stored.turn.clone();
        old.turn_id = crate::infra::ids::uuid_v7().unwrap();
        old.conversation_id = conversation.into();
        old.about =
            Some(serde_json::from_value(json!({"type":"document","id":pair.second})).unwrap());
        old.model = loaded.snapshot();
        let done = old.clone();
        old.status = clairmap_contracts::qa_cmd::QaTurnStatus::Running;
        old.answer = None;
        old.citations.clear();
        let mut op = session
            .db
            .begin_op(
                OpSpec::new(clairmap_contracts::audit::AuditAction::QaTurn, session.via)
                    .target(conversation),
            )
            .unwrap();
        op.write(|tx| qa::start(tx, op.id(), &old, loaded.revision(), &[]))
            .unwrap();
        let mut done = done;
        op.finish_by_ref_with(AuditDetail::new(), |tx| {
            qa::finish(tx, &mut done, &stored.sources, || {
                crate::infra::ids::uuid_v7().map_err(|_| SqlError::id_unavailable())
            })
        })
        .unwrap();
    });
    pair.conversation = conversation;
    let previous = command(
        &pair.engine,
        "qa.show",
        json!({"conversation_id":pair.conversation}),
    );
    let previous = previous["turns"][0]["turn_id"].clone();
    // 接着问：旧轮里甲的原文不再发出去。
    let (turn, requests) = pair.ask(
        document(&pair.second),
        Script {
            tool: None,
            cite: vec![FIRST, SECOND],
        },
    );
    assert!(!requests[0].to_string().contains(FIRST));
    assert_eq!(texts(&turn), [format!("事实：{SECOND}")]);
    // 重跑旧轮沿用旧模板，不加新说明，范围照样过滤。
    *pair.script.lock().unwrap() = Script {
        tool: show(&pair.second),
        cite: vec![SECOND],
    };
    let before = pair.server.seen().len();
    let retry = ReadDeadline::Unbounded.with(|| {
        command(
            &pair.engine,
            "qa.ask",
            json!({"conversation_id":pair.conversation,"retry_of":previous}),
        )
    });
    assert_eq!(retry["status"], "completed", "{}", retry["reason"]);
    assert_eq!(retry["model"]["template_version"], "qa-7");
    for request in pair.server.seen().iter().skip(before) {
        assert!(about_of(&request.body)["citation_rule"].is_null());
    }
}

#[test]
fn llm_007_qa_container_selection_stops_at_the_selected_member() {
    let pair = Pair::new(2);
    let bundle = pair.bundle();
    let all = || Script {
        tool: tool(
            "search_project-text",
            json!({"query":"虚构验收包","limit":8}),
        ),
        cite: vec![BUNDLE, MEMBER, INNER, DEEP],
    };
    // 选内层包：它和它的子件；不含外层和同级。
    let (turn, _) = pair.ask(document(&bundle.inner), all());
    assert_eq!(
        texts(&turn),
        [format!("事实：{INNER}"), format!("事实：{DEEP}")]
    );
    // 只选包里一份：只算那一份。
    let (turn, _) = pair.ask(document(&bundle.member), all());
    assert_eq!(texts(&turn), [format!("事实：{MEMBER}")]);
    // 从子件换到它的容器，子件的历史照旧可用。
    let (turn, _) = pair.ask(
        document(&bundle.root),
        Script {
            tool: None,
            cite: vec![MEMBER, DEEP],
        },
    );
    let mut cited = cited_documents(&turn);
    cited.sort();
    let mut both = [bundle.member.clone(), bundle.deep.clone()];
    both.sort();
    assert_eq!(cited, both);
    // 反过来只留那一份的。
    let (turn, requests) = pair.ask(
        document(&bundle.deep),
        Script {
            tool: None,
            cite: vec![MEMBER, DEEP],
        },
    );
    assert!(!requests[0].to_string().contains(MEMBER));
    assert_eq!(texts(&turn), [format!("事实：{DEEP}")]);
}

#[test]
fn llm_007_qa_removed_member_leaves_the_container_selection() {
    let pair = Pair::new(2);
    let bundle = pair.bundle();
    let (turn, _) = pair.ask(
        document(&bundle.root),
        Script {
            tool: show(&bundle.member),
            cite: vec![MEMBER],
        },
    );
    assert_eq!(cited_documents(&turn), std::slice::from_ref(&bundle.member));
    command(
        &pair.engine,
        "doc.delete",
        json!({"document":bundle.member,"yes":true}),
    );
    command(&pair.engine, "search.index-run", json!({}));
    let (turn, requests) = pair.ask(
        document(&bundle.root),
        Script {
            tool: show(&bundle.deep),
            cite: vec![MEMBER, DEEP],
        },
    );
    assert!(
        requests
            .iter()
            .all(|request| !request.to_string().contains(MEMBER))
    );
    assert_eq!(texts(&turn), [format!("事实：{DEEP}")]);
}

#[test]
fn llm_007_qa_multiple_selections_shut_out_a_third_document() {
    const THIRD: &str = "虚构验收节点丙份独有原文申酉";
    let pair = Pair::new(2);
    pair.add("third.txt", THIRD);
    let anchors = [(&pair.first, FIRST), (&pair.second, SECOND)].map(|(id, marker)| {
        let (turn, _) = pair.ask(
            None,
            Script {
                tool: show(id),
                cite: vec![marker],
            },
        );
        turn["citations"][0]["location"].clone()
    });
    let (turn, requests) = pair.ask(
        Some(json!({"type":"source_locations","locations":anchors})),
        Script {
            tool: search_both(),
            cite: vec![FIRST, SECOND, THIRD],
        },
    );
    assert!(requests.last().unwrap().to_string().contains(THIRD));
    assert_eq!(
        texts(&turn),
        [format!("事实：{FIRST}"), format!("事实：{SECOND}")]
    );
    assert!(codes(&pair.advice()).contains(&"qa.citation_out_of_scope"));
}

#[test]
fn llm_007_qa_history_returns_after_switching_back() {
    let pair = Pair::new(2);
    for (id, marker) in [(&pair.first, FIRST), (&pair.second, SECOND)] {
        pair.ask(
            document(id),
            Script {
                tool: show(id),
                cite: vec![marker],
            },
        );
    }
    let (turn, requests) = pair.ask(
        document(&pair.first),
        Script {
            tool: None,
            cite: vec![FIRST, SECOND],
        },
    );
    assert!(!requests[0].to_string().contains(SECOND));
    assert_eq!(cited_documents(&turn), std::slice::from_ref(&pair.first));
}

#[test]
fn llm_007_qa_segment_citing_inside_and_outside_is_dropped_whole() {
    let pair = Pair::new(2);
    let joined: &'static str = Box::leak(format!("{FIRST}+{SECOND}").into_boxed_str());
    let (turn, _) = pair.ask(
        document(&pair.first),
        Script {
            tool: search_both(),
            cite: vec![joined, FIRST],
        },
    );
    assert_eq!(texts(&turn), [format!("事实：{FIRST}")]);
    assert_eq!(cited_documents(&turn), std::slice::from_ref(&pair.first));
    let advice = pair.advice();
    let out = advice
        .iter()
        .find(|item| item.code == "qa.citation_out_of_scope")
        .unwrap();
    assert_eq!(out.params["segments"], 1);
}

#[test]
fn llm_007_qa_history_selection_spanning_two_documents_is_narrowed() {
    let pair = Pair::new(2);
    let anchors = [(&pair.first, FIRST), (&pair.second, SECOND)].map(|(id, marker)| {
        let (turn, _) = pair.ask(
            None,
            Script {
                tool: show(id),
                cite: vec![marker],
            },
        );
        turn["citations"][0]["location"].clone()
    });
    let mut pair = pair;
    pair.restart();
    // 一条引用的选区同时落在两份资料里。
    let (turn, _) = pair.ask(
        Some(json!({"type":"source_locations","locations":anchors})),
        Script {
            tool: None,
            cite: vec![FIRST],
        },
    );
    assert_eq!(
        turn["citations"][0]["row_locations"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let (turn, requests) = pair.ask(
        document(&pair.second),
        Script {
            tool: None,
            cite: vec![SECOND],
        },
    );
    assert!(requests[0].to_string().contains(SECOND));
    assert!(!requests[0].to_string().contains(FIRST));
    assert_eq!(cited_documents(&turn), std::slice::from_ref(&pair.second));
    let rows = turn["citations"][0]["row_locations"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["document_id"], pair.second.as_str());
}

/// 不带历史的作答请求除问题以外占的字节数。
fn answer_overhead(pair: &mut Pair) -> usize {
    let (_, requests) = pair.ask(None, Script::default());
    pair.restart();
    sized(requests.last().unwrap()) - QUESTION.len()
}

fn stored_sources(pair: &Pair, turn: &Value) -> Vec<Value> {
    let session = &pair.project.session;
    session
        .db
        .read(|view| crate::modules::qa::turn(view, &session.id, turn["turn_id"].as_str().unwrap()))
        .unwrap()
        .unwrap()
        .sources
}

/// 一轮记下的依赖各属哪份资料。
fn dependencies(pair: &Pair, turn: &Value) -> Vec<String> {
    stored_sources(pair, turn)
        .iter()
        .map(|source| source["proof"]["object_id"].as_str().unwrap().into())
        .collect()
}

/// 这一轮的依赖是否全部仍然可用。追问复用历史和重试前用的就是这项复核。
fn still_usable(pair: &Pair, turn: &Value) -> bool {
    let proofs: Vec<Proof> = stored_sources(pair, turn)
        .into_iter()
        .map(|source| serde_json::from_value(source["proof"].clone()).unwrap())
        .collect();
    let tools = Tools::new(&pair.engine, &pair.project.session.id).unwrap();
    ReadDeadline::Unbounded.with(|| {
        tools
            .check_proofs(
                &proofs,
                Instant::now() + Duration::from_secs(10),
                Arc::new(AtomicBool::new(false)),
            )
            .unwrap()
    })
}

fn retire(pair: &Pair, document: &str) {
    command(
        &pair.engine,
        "doc.delete",
        json!({"document":document,"yes":true}),
    );
}

fn retry(pair: &Pair, turn: &Value) -> crate::CommandError {
    ReadDeadline::Unbounded
        .with(|| {
            pair.engine.run_command(
                "qa.ask",
                json!({"conversation_id":pair.conversation,"retry_of":turn["turn_id"]}),
            )
        })
        .expect_err("重试应被拒")
}

/// 重试被拒；原回答还在、没有多出一轮；同一段对话接着问乙照常能答，甲的原文不再发出去。
/// 返回拒绝时给的话。
fn refused_retry(pair: &Pair, turn: &Value, turns: usize) -> String {
    let refused = retry(pair, turn);
    // 不落新的一轮，也就没有另外的原因代码：错误码是 CONFLICT，退出码 4。
    assert_eq!(refused.code, ErrorCode::Conflict);
    assert_eq!(refused.code.exit_code(), 4);
    let shown = command(
        &pair.engine,
        "qa.show",
        json!({"conversation_id":pair.conversation}),
    );
    let shown = shown["turns"].as_array().unwrap();
    assert_eq!(shown.len(), turns);
    let kept = shown
        .iter()
        .find(|item| item["turn_id"] == turn["turn_id"])
        .unwrap();
    assert_eq!(kept["answer"], turn["answer"]);
    assert_eq!(kept["citations"][0]["state"], "exact");
    let (next, requests) = pair.ask(
        None,
        Script {
            tool: show(&pair.second),
            cite: vec![NEWER],
        },
    );
    assert_eq!(texts(&next), [format!("事实：{NEWER}")]);
    assert_eq!(cited_documents(&next), std::slice::from_ref(&pair.second));
    assert!(
        requests
            .iter()
            .all(|request| !request.to_string().contains(OLDEST))
    );
    refused.message
}

const RETIRED_RETRY: &str = "这段对话里有一份资料已注销，这一轮不能重试。请重新问一遍。";

/// 问题长到规划放不下两轮历史：裁历史的两种做法下，下面几样都要成立。
#[test]
fn llm_007_qa_refused_retry_keeps_the_answer_and_new_questions_still_work() {
    let pair = long_pair(900);
    let first_request = cite_one(&pair, &pair.first, OLDEST);
    let second_request = cite_one(&pair, &pair.second, NEWER);
    let history = history_size(&second_request);
    let question = question_with_slack(&first_request, history * 3 / 2);
    let (turn, _) = pair.ask_question(
        &question,
        None,
        Script {
            tool: None,
            cite: vec![NEWER],
        },
    );
    assert_eq!(texts(&turn), [format!("事实：{NEWER}")]);
    retire(&pair, &pair.first);
    refused_retry(&pair, &turn, 3);
}

#[test]
fn llm_007_qa_retry_says_retired_when_the_failed_turn_was_about_that_document() {
    let pair = Pair::new(2);
    // 规划给出认不出的调用，这一轮失败，没有依赖可核。
    *pair.script.lock().unwrap() = Script {
        tool: Some(json!({"type":"nonsense"})),
        cite: Vec::new(),
    };
    let failed = ReadDeadline::Unbounded
        .with(|| {
            pair.engine.run_command(
                "qa.ask",
                json!({"conversation_id":pair.conversation,"question":QUESTION,
                    "about":document(&pair.first)}),
            )
        })
        .unwrap();
    assert_eq!(failed.data["status"], "failed");
    retire(&pair, &pair.first);
    let refused = retry(&pair, &failed.data);
    assert_eq!(refused.code, ErrorCode::Conflict);
    assert_eq!(refused.message, RETIRED_RETRY);
}

#[test]
fn llm_007_qa_retry_says_retired_only_when_a_source_was_retired() {
    for retired in [true, false] {
        let pair = Pair::new(2);
        let (turn, _) = pair.ask(
            None,
            Script {
                tool: show(&pair.first),
                cite: vec![FIRST],
            },
        );
        if retired {
            retire(&pair, &pair.first);
        } else {
            // 别的原因让来源不可用（这里是退出当前版本）：话照旧。
            write_tx(&pair.project.session, |tx| {
                visibility_fixture(tx, &pair.first, DocumentVisibility::History)
            });
        }
        let refused = retry(&pair, &turn);
        assert_eq!(refused.code, ErrorCode::Conflict);
        assert_eq!(
            refused.message,
            if retired {
                RETIRED_RETRY
            } else {
                "问答来源已变化，请另提新问题"
            }
        );
    }
}

#[test]
fn llm_007_qa_oversized_answer_drops_the_oldest_history() {
    let mut pair = long_pair(1650);
    let overhead = answer_overhead(&mut pair);
    command(
        &pair.engine,
        "config.set",
        json!({"key":"log.level","value":"trace"}),
    );
    cite_one(&pair, &pair.first, OLDEST);
    let second_request = cite_one(&pair, &pair.second, NEWER);
    let history = history_size(&second_request);
    // 另开一段。第二轮读历史时期限已过，带不上第一轮，也就没有复用它：甲只是最早一轮的依赖。
    pair.restart();
    cite_one(&pair, &pair.first, OLDEST);
    *pair.script.lock().unwrap() = Script {
        tool: show(&pair.second),
        cite: vec![NEWER],
    };
    let alone = ReadDeadline::HistoryExpired.with(|| {
        command(
            &pair.engine,
            "qa.ask",
            json!({"conversation_id":pair.conversation,"question":QUESTION}),
        )
    });
    assert_eq!(texts(&alone), [format!("事实：{NEWER}")]);
    let carried = dependencies(&pair, &alone);
    assert!(!carried.contains(&pair.first), "依赖 {carried:?}");
    pair.advice();
    // 连作答也只放得下一轮历史：规划没发出过任何请求。
    let question = "问".repeat((LIMIT - overhead - history * 3 / 2).min(8190) / 3);
    assert!(
        overhead + question.len() + history * 2 > LIMIT,
        "夹具太小：固定部分 {overhead}，历史每轮 {history}"
    );
    let (turn, requests) = pair.ask_question(
        &question,
        None,
        Script {
            tool: None,
            cite: vec![OLDEST, NEWER],
        },
    );
    assert_eq!(requests.len(), 1);
    assert!(sized(&requests[0]) <= LIMIT);
    let answer = requests[0].to_string();
    assert!(answer.contains(NEWER) && !answer.contains(OLDEST));
    assert_eq!(texts(&turn), [format!("事实：{NEWER}")]);
    assert_eq!(
        turn["answer"]["gaps"],
        json!(["budget_exceeded", "context_truncated"])
    );
    let advice = pair.advice();
    let dropped = advice
        .iter()
        .find(|item| item.code == "qa.history_trimmed")
        .expect("要说明去掉了历史证据");
    assert_eq!(
        dropped.message,
        "为放下本轮请求，去掉了较早 1 轮对话的历史证据（共 1 条）。"
    );
    assert_eq!(dropped.params["turns"], 1);
    assert_eq!(dropped.params["records"], 1);
    // 从没发给模型的来源不记为本轮的依赖。
    let kept = dependencies(&pair, &turn);
    assert!(
        !kept.is_empty() && kept.iter().all(|id| *id == pair.second),
        "依赖 {kept:?}"
    );
    assert_eq!(cited_documents(&turn), std::slice::from_ref(&pair.second));
    let session = &pair.project.session;
    // 被裁掉的原文不进审计与运行日志。
    let audit = list_events(&session.db).unwrap();
    assert!(audit.iter().all(|event| {
        !event
            .detail
            .as_ref()
            .is_some_and(|detail| detail.to_string().contains(OLDEST))
    }));
    let log = std::fs::read_to_string(pair.project.env.data_dir().join("logs").join("runtime.log"))
        .expect("运行日志");
    assert!(log.contains("qa.ask") && !log.contains(OLDEST));
    // 甲不在依赖里：注销甲不影响这一轮。
    assert!(still_usable(&pair, &turn));
    retire(&pair, &pair.first);
    assert!(still_usable(&pair, &turn));
    // 重试要重读被裁掉的最早一轮，仍会被拒。
    assert_eq!(refused_retry(&pair, &turn, 3), RETIRED_RETRY);
}

#[test]
fn llm_007_qa_oversized_answer_keeps_what_a_later_turn_inherited() {
    let mut pair = long_pair(1650);
    let overhead = answer_overhead(&mut pair);
    cite_one(&pair, &pair.first, OLDEST);
    // 第二轮带着甲的历史问，它的回答是看着甲写的。
    let (second_turn, mut second_requests) = pair.ask(
        None,
        Script {
            tool: show(&pair.second),
            cite: vec![NEWER],
        },
    );
    let second_request = second_requests.remove(0);
    assert!(second_request.to_string().contains(OLDEST));
    // 依赖里有甲，引用来源只列真引用的乙。
    assert!(dependencies(&pair, &second_turn).contains(&pair.first));
    assert_eq!(
        cited_documents(&second_turn),
        std::slice::from_ref(&pair.second)
    );
    let history = history_size(&second_request);
    let question = "问".repeat((LIMIT - overhead - history * 3 / 2).min(8190) / 3);
    let (turn, requests) = pair.ask_question(
        &question,
        None,
        Script {
            tool: None,
            cite: vec![OLDEST, NEWER],
        },
    );
    // 第三轮裁掉第一轮：甲的原文没有发出去，经第二轮继承的依赖仍在。
    assert_eq!(requests.len(), 1);
    assert!(!requests[0].to_string().contains(OLDEST));
    assert_eq!(texts(&turn), [format!("事实：{NEWER}")]);
    assert!(codes(&pair.advice()).contains(&"qa.history_trimmed"));
    assert_eq!(
        dependencies(&pair, &turn),
        [pair.first.as_str(), pair.second.as_str()]
    );
    assert_eq!(cited_documents(&turn), std::slice::from_ref(&pair.second));
    // 注销甲以后这一轮跟着失效。
    assert!(still_usable(&pair, &turn));
    retire(&pair, &pair.first);
    assert!(!still_usable(&pair, &turn));
}

#[test]
fn llm_007_qa_oversized_answer_after_tools_drops_the_oldest_history() {
    const MIDDLE: &str = "虚构验收节点居中一轮原文子寅";
    const FOUND: &str = "虚构验收节点新查到的原文卯辰";
    const ALSO: &str = "虚构验收节点另一份新查到巳午";
    // 三轮历史要都在读历史的余量之内，查回的两份再把作答顶过上限。
    let pad = "字".repeat(200);
    let large = "字".repeat(480);
    let pair = Pair::with_texts(1, [format!("{OLDEST}{pad}"), format!("{MIDDLE}{pad}")]);
    let newer = pair.add("newer.txt", &format!("{NEWER}{pad}"));
    let found = pair.add("found.txt", &format!("{FOUND}{large}"));
    let also = pair.add("also.txt", &format!("{ALSO}{large}"));
    let first_request = cite_one(&pair, &pair.first, OLDEST);
    cite_one(&pair, &pair.second, MIDDLE);
    cite_one(&pair, &newer, NEWER);
    // 规划裁光历史才放得下；查回两份之后，作答也放不下全部历史。
    let question = question_with_slack(&first_request, 100);
    let shows: Vec<Value> = [("call1", &found), ("call2", &also)]
        .iter()
        .map(|(id, document)| {
            let args = json!({"document":document,"limit":4});
            json!({"type":"function","id":id,
                "function":{"name":"doc_show","arguments":args.to_string()}})
        })
        .collect();
    let (turn, requests) = pair.ask_question(
        &question,
        None,
        Script {
            tool: Some(json!(shows)),
            cite: vec![OLDEST, NEWER, FOUND],
        },
    );
    let sizes: Vec<_> = requests.iter().map(sized).collect();
    assert_eq!(turn["counts"]["tool_attempts"], 2);
    let answer = requests.last().unwrap();
    assert!(sized(answer) <= LIMIT);
    let answer = answer.to_string();
    assert!(!answer.contains(OLDEST), "请求大小 {sizes:?}");
    assert!(answer.contains(NEWER) && answer.contains(FOUND));
    assert_eq!(
        texts(&turn),
        [format!("事实：{NEWER}"), format!("事实：{FOUND}")]
    );
    assert!(
        turn["answer"]["gaps"]
            .as_array()
            .unwrap()
            .contains(&json!("context_truncated"))
    );
    assert!(
        codes(&pair.advice()).contains(&"qa.history_trimmed"),
        "请求大小 {sizes:?}"
    );
}

/// 只在已注销那一轮问过的话。
const RETIRED_QUESTION: &str = "虚构验收节点甲那一轮问过的话申酉";

#[test]
fn llm_007_qa_retired_turn_leaves_history_even_outside_the_new_selection() {
    // 那一轮只依赖甲；同时依赖甲和乙。
    for both in [false, true] {
        let pair = Pair::new(2);
        let (about, tool, cite) = if both {
            (None, search_both(), vec![FIRST, SECOND])
        } else {
            (document(&pair.first), show(&pair.first), vec![FIRST])
        };
        let (first, _) = pair.ask_question(RETIRED_QUESTION, about, Script { tool, cite });
        let depended = dependencies(&pair, &first);
        assert!(depended.contains(&pair.first), "{depended:?}");
        assert_eq!(depended.contains(&pair.second), both, "{depended:?}");
        retire(&pair, &pair.first);
        let (turn, requests) = pair.ask(
            document(&pair.second),
            Script {
                tool: None,
                cite: vec![SECOND],
            },
        );
        for request in &requests {
            let body = request.to_string();
            assert!(!body.contains(FIRST), "同时依赖两份：{both}");
            assert!(!body.contains(RETIRED_QUESTION), "同时依赖两份：{both}");
            // 同一轮里乙的证据也随整轮退出。
            assert!(evidence(request).is_empty(), "同时依赖两份：{both}");
        }
        assert!(
            turn["answer"]["gaps"]
                .as_array()
                .unwrap()
                .contains(&json!("context_truncated"))
        );
    }
}

#[test]
fn llm_007_qa_after_a_refused_retry_the_new_turn_retries_and_the_old_one_stays_refused() {
    let pair = Pair::new(2);
    let (old, _) = pair.ask_question(
        RETIRED_QUESTION,
        document(&pair.first),
        Script {
            tool: show(&pair.first),
            cite: vec![FIRST],
        },
    );
    retire(&pair, &pair.first);
    assert_eq!(retry(&pair, &old).message, RETIRED_RETRY);
    let (new, _) = pair.ask(
        document(&pair.second),
        Script {
            tool: show(&pair.second),
            cite: vec![SECOND],
        },
    );
    assert_eq!(cited_documents(&new), std::slice::from_ref(&pair.second));
    let before = pair.server.seen().len();
    let again = ReadDeadline::Unbounded.with(|| {
        command(
            &pair.engine,
            "qa.ask",
            json!({"conversation_id":pair.conversation,"retry_of":new["turn_id"]}),
        )
    });
    assert_eq!(again["status"], "completed", "终止原因 {}", again["reason"]);
    assert_eq!(cited_documents(&again), std::slice::from_ref(&pair.second));
    for request in pair.server.seen().into_iter().skip(before) {
        let body = request.body.to_string();
        assert!(!body.contains(FIRST) && !body.contains(RETIRED_QUESTION));
    }
    assert_eq!(retry(&pair, &old).message, RETIRED_RETRY);
}

#[test]
fn llm_007_qa_scoped_turn_that_searched_nothing_does_not_claim_it_looked_at_the_selection() {
    let pair = long_pair(600);
    let first_request = cite_one(&pair, &pair.first, OLDEST);
    let fixed = sized(&first_request) - QUESTION.len();
    let question = "问".repeat((LIMIT - fixed) / 3 + 100);
    let (turn, _) = pair.ask_question(&question, document(&pair.first), Script::default());
    assert_eq!(turn["counts"]["tool_attempts"], 0);
    assert_eq!(turn["answer"]["kind"], "insufficient");
    let advice = pair.advice();
    assert!(codes(&advice).contains(&"qa.not_searched"));
    assert!(!codes(&advice).contains(&"qa.scope_insufficient"));
}

const THIRD: &str = "虚构验收节点丙份独有原文庚寅";
const FOLLOW_UP: &str = "虚构验收节点第二轮问过的话壬辰";

/// 第一轮怎么用到甲。
#[derive(Clone, Copy, Debug)]
enum Seed {
    AboutFirst,
    Both,
    SearchedOnly,
}

/// 之后甲出了什么事。
#[derive(Clone, Copy, Debug, PartialEq)]
enum Change {
    Nothing,
    Retired,
    Reparsed,
    ReadAsChanged,
}

/// 走 `doc reparse` 的登记，再提交新一代同样内容的解析结果。
fn reparse(pair: &Pair, document: &str, read_as: Option<ReadAs>) {
    let session = &pair.project.session;
    let registered = write_tx(session, |tx| ingest::reparse(tx, document, read_as));
    assert!(matches!(registered, Reparse::Queued { generation: 1, .. }));
    publish(
        session,
        document,
        FIRST.as_bytes(),
        [(BlockKind::Paragraph, FIRST.to_owned())],
        &[],
    );
}

/// 第一轮按 `seed` 用到甲，第二轮复用它（`switched` 时改选乙），之后甲按四种情形各变一次。
/// 重新解析和换读法改的是资料本身，各用一个新项目。不做任何变化的对照不动资料，
/// 和注销共用一个项目、各开一段对话；注销撤不回，放在后面。
fn assert_invalid_source_is_not_carried(seed: Seed, switched: bool) {
    let projects: [&[Change]; 3] = [
        &[Change::Nothing, Change::Retired],
        &[Change::Reparsed],
        &[Change::ReadAsChanged],
    ];
    for changes in projects {
        let mut pair = Pair::new(2);
        let third = pair.add("third.txt", THIRD);
        for &change in changes {
            let label = format!("{seed:?}/{change:?}/{switched}");
            pair.restart();
            let (about, tool, cite) = match seed {
                Seed::AboutFirst => (document(&pair.first), show(&pair.first), vec![FIRST]),
                Seed::Both => (None, search_both(), vec![FIRST, SECOND]),
                Seed::SearchedOnly => (None, show(&pair.first), vec![FIRST]),
            };
            pair.ask_question(RETIRED_QUESTION, about, Script { tool, cite });
            // 第二轮复用了第一轮，因此也依赖甲，改选了别的也一样。
            let (narrowed, tool, cite) = if switched {
                (document(&pair.second), show(&pair.second), vec![SECOND])
            } else {
                (None, None, vec![FIRST])
            };
            let (second, requests) = pair.ask_question(FOLLOW_UP, narrowed, Script { tool, cite });
            assert!(
                dependencies(&pair, &second).contains(&pair.first),
                "{label}"
            );
            if switched {
                for request in &requests {
                    assert!(!request.to_string().contains(FIRST), "{label}");
                }
                assert_eq!(
                    cited_documents(&second),
                    std::slice::from_ref(&pair.second),
                    "{label}"
                );
            }
            match change {
                Change::Nothing => {}
                Change::Retired => retire(&pair, &pair.first),
                Change::Reparsed => reparse(&pair, &pair.first, None),
                Change::ReadAsChanged => reparse(&pair, &pair.first, Some(ReadAs::Table)),
            }
            pair.advice();

            // 点重试：第二轮要重读第一轮。
            let before = pair.server.seen().len();
            if change == Change::Nothing {
                let again = ReadDeadline::Unbounded.with(|| {
                    command(
                        &pair.engine,
                        "qa.ask",
                        json!({"conversation_id":pair.conversation,"retry_of":second["turn_id"]}),
                    )
                });
                assert_eq!(again["status"], "completed", "{label}");
                assert!(
                    pair.server.seen()[before..]
                        .iter()
                        .all(|request| request.body.to_string().contains(RETIRED_QUESTION)),
                    "{label}"
                );
            } else {
                let refused = retry(&pair, &second);
                assert_eq!(refused.code, ErrorCode::Conflict, "{label}");
                assert_eq!(
                    refused.message == RETIRED_RETRY,
                    change == Change::Retired,
                    "{label}：{}",
                    refused.message
                );
                assert_eq!(pair.server.seen().len(), before, "{label}");
            }
            pair.advice();

            // 选乙问、不选资料问、选丙问。
            for about in [document(&pair.second), None, document(&third)] {
                let (_, requests) = pair.ask(
                    about,
                    Script {
                        tool: None,
                        cite: Vec::new(),
                    },
                );
                for request in &requests {
                    let body = request.to_string();
                    if change == Change::Nothing {
                        // 对照：没有失效时问题原话照旧带上。
                        assert!(body.contains(RETIRED_QUESTION), "{label}");
                        assert!(body.contains(FOLLOW_UP), "{label}");
                    } else {
                        for gone in [RETIRED_QUESTION, FOLLOW_UP, FIRST] {
                            assert!(!body.contains(gone), "{label}：带了 {gone}");
                        }
                    }
                }
                let advice = pair.advice();
                let told = advice
                    .iter()
                    .find(|item| item.code == "qa.history_retired")
                    .map(|item| item.message.as_str());
                assert_eq!(
                    told,
                    (change == Change::Retired)
                        .then_some("最近的问答里有 2 轮，因用到的资料已注销没带上。"),
                    "{label}"
                );
            }
        }
    }
}

#[test]
fn llm_007_qa_no_request_carries_invalid_source_asked_about_it() {
    assert_invalid_source_is_not_carried(Seed::AboutFirst, false);
}

#[test]
fn llm_007_qa_no_request_carries_invalid_source_asked_about_it_then_about_another() {
    assert_invalid_source_is_not_carried(Seed::AboutFirst, true);
}

#[test]
fn llm_007_qa_no_request_carries_invalid_source_searched_with_another() {
    assert_invalid_source_is_not_carried(Seed::Both, false);
}

#[test]
fn llm_007_qa_no_request_carries_invalid_source_searched_with_another_then_about_one() {
    assert_invalid_source_is_not_carried(Seed::Both, true);
}

#[test]
fn llm_007_qa_no_request_carries_invalid_source_only_read_by_a_tool() {
    assert_invalid_source_is_not_carried(Seed::SearchedOnly, false);
}

#[test]
fn llm_007_qa_no_request_carries_invalid_source_only_read_by_a_tool_then_about_another() {
    assert_invalid_source_is_not_carried(Seed::SearchedOnly, true);
}
