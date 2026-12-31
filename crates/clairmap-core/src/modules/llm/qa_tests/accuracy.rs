//! 用验收语料的原文和固定协议脚本核对检索、答段、追问和引用。

use std::path::{Path, PathBuf};

use clairmap_contracts::ir::{BlockKind, ChildRelation, Locator, ParserInfo, TextOrigin};
use clairmap_contracts::worker::{AttemptResult, DoneStats};
use sha2::{Digest, Sha256};

use crate::infra::db::hex_lower;
use crate::infra::jobs::{self, JobKind, TreeBudget};
use crate::infra::sandbox::validate::{AcceptedBlock, AcceptedHead, block_id, locator_jcs};
use crate::infra::sandbox::{AttemptOutcome, StagedBlocks, StagedIr};
use crate::infra::vault::Expect;
use crate::modules::ingest::test_support::{ids_of, vault_of, write_tx};
use crate::modules::ingest::{ChildInput, ChildSpec, ExpandBatch, record_children};
use crate::modules::{parse, project::ProjectSession};
use crate::test_support::ReadDeadline;

use super::*;

const MIGRATION: &str = "civil-aviation/离港系统/离港前置机迁移割接检查清单.md";
const COUNTER: &str = "civil-aviation/离港系统/值机柜台终端/CkiClient.ini";
const GROUND: &str = "civil-aviation/地服保障/gss-sync/gss-sync.conf";
const BANK: &str = "finance-bank/信息科技部/运维/生产环境运维手册.md";
const QUESTIONS: [&str; 4] = [
    "离港前置机迁移前后各是哪台，柜台实际配置用了哪个端口？给出处。",
    "柜台登录与地服的离港同步配置有没有复用口令？给出两处证据和共用原值。",
    "其中柜台侧的前置连接指向哪台主机？如果割接反复失败，清单规定何时回退？",
    "割接负责人是谁？谁签字批准了变更？顺便查澜川银行手册。",
];

fn corpus() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/corpus")
}

fn paragraph(text: &str) -> (BlockKind, String) {
    (BlockKind::Paragraph, text.to_owned())
}

fn key_value(key: &str, value: &str) -> (BlockKind, String) {
    (BlockKind::KeyValue { key: key.into() }, value.to_owned())
}

/// 提交已知的块边界，使用正常的 IR 发布、索引失效和活证据路径。
pub(super) fn import(
    engine: &Engine,
    session: &ProjectSession,
    path: &Path,
    blocks: impl IntoIterator<Item = (BlockKind, String)>,
) -> String {
    let report = command(
        engine,
        "import",
        json!({"project":session.id,"paths":[path],"no_parse":true}),
    );
    let doc = report["items"][0]["document_id"].as_str().unwrap();
    let bytes = std::fs::read(path).expect("读验收夹具");
    publish(session, doc, &bytes, blocks, &[]);
    doc.into()
}

/// 给已登记的资料发布正文块。`members`（名字、内容）同时登记成它的压缩包成员，返回成员的资料 ID。
pub(super) fn publish(
    session: &ProjectSession,
    doc: &str,
    bytes: &[u8],
    blocks: impl IntoIterator<Item = (BlockKind, String)>,
    members: &[(&str, &str)],
) -> Vec<String> {
    let sha = hex_lower(&Sha256::digest(bytes));
    let accepted: Vec<_> = blocks
        .into_iter()
        .enumerate()
        .map(|(seq, (kind, text))| {
            let locator = Locator {
                line_start: Some(seq as u32 + 1),
                line_end: Some(seq as u32 + 1),
                ..Locator::default()
            };
            AcceptedBlock {
                index: seq as u32,
                id: block_id(&sha, "fixture@1", &locator_jcs(&locator), 0),
                parent: None,
                kind,
                text,
                locator,
                hidden: None,
                origin: TextOrigin::Native,
                confidence: None,
            }
        })
        .collect();
    let mut ir = StagedIr {
        head: AcceptedHead {
            markdown_tables: None,
            sha256: sha,
            size: bytes.len() as u64,
            detected: "text".into(),
            declared_extension: None,
            extension_mismatch: false,
            encoding: None,
            parser: ParserInfo {
                id: "fixture".into(),
                version: "1".into(),
            },
        },
        quality: Vec::new(),
        stats: DoneStats {
            blocks: accepted.len() as u32,
            ..DoneStats::default()
        },
        blocks: StagedBlocks::Memory(accepted),
        children: Vec::new(),
        external_refs: Vec::new(),
    };
    let vault = vault_of(session);
    let ids = ids_of(session);
    let inputs: Vec<_> = members
        .iter()
        .map(|(name, content)| {
            let sha256: [u8; 32] = Sha256::digest(content.as_bytes()).into();
            let expect = Expect {
                sha256,
                len: content.len() as u64,
            };
            ChildInput {
                staged: vault
                    .stage_stream(&ids.object_id(&sha256), content.as_bytes(), expect)
                    .expect("暂存成员"),
                sha256,
                size: content.len() as u64,
                spec: ChildSpec {
                    name,
                    name_raw: None,
                    relation: ChildRelation::ArchiveMember,
                    modified: None,
                },
            }
        })
        .collect();
    write_tx(session, |tx| {
        jobs::enqueue_once(tx, JobKind::Parse, doc, 0)?;
        let task = jobs::latest_task_of(&tx.query_view(), JobKind::Parse, doc)?.unwrap();
        let claimed = jobs::claim(tx, &task.task_id, "qa-fixture")?.unwrap();
        let outcome = AttemptOutcome::bare(AttemptResult::Done, None);
        jobs::finish_with_budget(tx, &claimed, &outcome, TreeBudget::ABSOLUTE)?;
        parse::commit_staged(tx, &claimed, &outcome, &mut ir)?;
        record_children(tx, &ids, &claimed, &mut ExpandBatch::new(), inputs)
    })
    .into_iter()
    .map(|child| child.document_id)
    .collect()
}

fn import_paragraphs(engine: &Engine, session: &ProjectSession, path: &Path) -> String {
    let body = std::fs::read_to_string(path).expect("读验收夹具");
    import(
        engine,
        session,
        path,
        body.lines().filter(|line| !line.is_empty()).map(paragraph),
    )
}

fn counter_blocks(path: &Path) -> Vec<(BlockKind, String)> {
    // INI 夹具为 GBK。测试只对照需要的行前缀，直接取原文件内的 ASCII 值。
    let bytes = std::fs::read(path).expect("读柜台夹具");
    let lines: Vec<_> = bytes.split(|byte| *byte == b'\n').collect();
    assert!(lines[1].starts_with(b"; \xd6\xb5\xbb\xfa\xb9\xf1\xcc\xa8"));
    let fields = [
        (4, &b"\xb5\xd8\xd6\xb7="[..], "前置机.地址"),
        (5, &b"\xb6\xcb\xbf\xda="[..], "前置机.端口"),
        (10, &b"\xc3\xdc\xc2\xeb="[..], "登录.密码"),
    ];
    let mut blocks = vec![paragraph("; 值机柜台客户端配置（LZY-CKI-07）")];
    blocks.extend(fields.map(|(line, prefix, key)| {
        let value = lines[line].strip_prefix(prefix).expect("柜台配置字段");
        key_value(key, std::str::from_utf8(value).expect("配置值编码").trim())
    }));
    blocks
}

fn packet(body: &Value, id: &str) -> Vec<Value> {
    let text = body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .find(|message| message["role"] == "tool" && message["tool_call_id"] == id)
        .and_then(|message| message["content"].as_str())
        .expect("模拟服务收到了工具回包");
    let result: Value = serde_json::from_str(text).expect("工具回包形状");
    assert_eq!(result["untrusted"], true);
    assert!(
        result["gaps"].is_null(),
        "模拟服务收到的工具缺口 {}",
        result["gaps"]
    );
    assert_eq!(result["truncated"], false);
    result["records"].as_array().unwrap().clone()
}

fn row(body: &Value, id: &str, field: &str, contains: &str) -> Value {
    packet(body, id)
        .into_iter()
        .find(|row| {
            row["location"]["field"] == field
                && row["excerpt"]["text"]
                    .as_str()
                    .is_some_and(|text| text.contains(contains))
                && row["citation_id"].is_string()
        })
        .unwrap_or_else(|| panic!("缺工具 {id} 的活证据，字段 {field}"))
}

fn search(id: &str, query: &str) -> Value {
    call(id, "search_project-text", json!({"query":query,"limit":8}))
}

fn paired_value(body: &Value, id: &str, key: &str) -> Value {
    let found = row(body, id, "key_value_key", key);
    packet(body, id)
        .into_iter()
        .find(|row| {
            row["location"]["field"] == "text"
                && row["location"]["block_id"] == found["location"]["block_id"]
                && row["citation_id"].is_string()
        })
        .expect("配置键应附同块原值")
}

fn call(id: &str, name: &str, args: Value) -> Value {
    json!({"type":"function","id":id,"function":{"name":name,"arguments":args.to_string()}})
}

fn calls(tool_calls: &[Value]) -> Answer {
    raw(
        &json!({"choices":[{"finish_reason":"tool_calls",
            "message":{"role":"assistant","tool_calls":tool_calls}}]})
        .to_string(),
        "application/json",
    )
}

fn segment(text: &str, rows: &[Value]) -> Value {
    let ids: Vec<_> = rows.iter().map(|row| &row["citation_id"]).collect();
    json!({"type":"segment","text":text,"citation_ids":ids})
}

fn stream(frames: &[Value]) -> Answer {
    openai_stream(
        &frames
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

fn fixed_protocol(bank: String) -> FakeServer {
    FakeServer::start(move |request, index| {
        let body = &request.body;
        assert!(!body.to_string().contains(&bank), "出现另一项目的资料 ID");
        assert_eq!(body.get("tools").is_none(), matches!(index, 2 | 5 | 8 | 11));
        match index {
            0 => calls(&[
                search("migration", "老机房 虚拟化平台"),
                search("ini", "CkiClient.ini 端口"),
            ]),
            1 | 4 | 7 | 10 => no_calls(false),
            2 => stream(&[
                segment(
                    "离港前置机从 lzy-dcsfe00 迁至 lzy-dcsfe01。",
                    &[row(body, "migration", "text", "从老机房")],
                ),
                segment(
                    "柜台实际配置端口为 1521。",
                    &[paired_value(body, "ini", "前置机.端口")],
                ),
                json!({"type":"end","kind":"limited"}),
            ]),
            3 => calls(&[
                search("login", "柜台 登录 口令"),
                search("ground", "dcs.pass"),
            ]),
            5 => {
                let counter = paired_value(body, "login", "登录.密码");
                let ground = paired_value(body, "ground", "dcs.pass");
                let value = counter["excerpt"]["text"].as_str().unwrap();
                assert!(
                    !value.is_empty() && ground["excerpt"]["text"] == value,
                    "两处活原文值应一致"
                );
                stream(&[
                    segment(
                        &format!("柜台登录和地服离港同步配置复用同一口令，原值为 {value}。"),
                        &[counter, ground],
                    ),
                    json!({"type":"end","kind":"answered"}),
                ])
            }
            6 => {
                assert!(
                    body["messages"].as_array().unwrap().iter().any(|message| {
                        message["content"]
                            .as_str()
                            .and_then(|text| serde_json::from_str::<Value>(text).ok())
                            .is_some_and(|message| {
                                if message["history_question"] != QUESTIONS[1] {
                                    return false;
                                }
                                let evidence = message["evidence"].as_array().expect("追问证据");
                                assert_eq!(message["untrusted"], true);
                                assert_eq!(evidence.len(), 2);
                                assert!(
                                    evidence[0]["excerpt"]["text"].is_string()
                                        && evidence[0]["excerpt"]["text"]
                                            == evidence[1]["excerpt"]["text"]
                                        && evidence
                                            .iter()
                                            .all(|row| row["citation_id"].is_string())
                                );
                                true
                            })
                    }),
                    "追问缺前轮问题"
                );
                calls(&[
                    search("address_key", "前置机.地址"),
                    search("rollback", "仍有任一检查项不通过"),
                ])
            }
            8 => stream(&[
                segment(
                    "柜台前置连接指向 10.101.50.11。",
                    &[paired_value(body, "address_key", "前置机.地址")],
                ),
                segment(
                    "04:30 仍有任一检查项不通过就回退到 lzy-dcsfe00。",
                    &[row(body, "rollback", "text", "04:30")],
                ),
                json!({"type":"end","kind":"answered"}),
            ]),
            9 => calls(&[
                search("owner", "负责人"),
                search("other_project", "生产环境运维手册"),
            ]),
            11 => {
                assert!(packet(body, "other_project").is_empty());
                stream(&[
                    segment(
                        "负责人是窦立伟和樊静怡。",
                        &[row(body, "owner", "text", "窦立伟")],
                    ),
                    json!({"type":"insufficient"}),
                    json!({"type":"end","kind":"answered"}),
                ])
            }
            _ => panic!("固定协议脚本收到了意外请求"),
        }
    })
}

fn opened(engine: &Engine, turn: &Value, segment: usize, index: usize, doc: &str) -> String {
    let citation_id = &turn["answer"]["segments"][segment]["citation_ids"][index];
    assert!(citation_id.is_string());
    let cite = command(
        engine,
        "qa.cite",
        json!({"turn_id":turn["turn_id"],"citation_id":citation_id}),
    );
    assert_eq!(cite["state"], "exact");
    assert_eq!(cite["location"]["document_id"], doc);
    let window = &cite["window"];
    assert!(
        window["ranges"]
            .as_array()
            .is_some_and(|ranges| !ranges.is_empty())
    );
    window["excerpt"]["text"].as_str().unwrap().into()
}

#[test]
fn llm_007_llm_010_qa_accuracy_first_four_acceptance_questions() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let corpus = corpus();
    let checklist = import_paragraphs(&engine, &project.session, &corpus.join(MIGRATION));
    let ini = corpus.join(COUNTER);
    let counter = import(&engine, &project.session, &ini, counter_blocks(&ini));
    let conf = corpus.join(GROUND);
    let ground_text = std::fs::read_to_string(&conf).expect("读地服夹具");
    let ground = import(
        &engine,
        &project.session,
        &conf,
        ground_text.lines().filter_map(|line| {
            let (key, value) = line.split_once('=')?;
            matches!(key, "dcs.host" | "dcs.pass" | "gss.pass").then(|| key_value(key, value))
        }),
    );
    let other_project = project.create_project("虚构银行验收", "虚构银行");
    let other = project.session_of(&other_project);
    let bank = import_paragraphs(&engine, &other, &corpus.join(BANK));
    for id in [&project.project_id, &other_project] {
        command(&engine, "search.index-run", json!({"project":id}));
        let state = command(&engine, "search.index-status", json!({"project":id}));
        assert_eq!(state["state"], "ready");
        assert_eq!(state["pending"], 0);
    }
    let other_result = ReadDeadline::Unbounded.with(|| {
        command(
            &engine,
            "search.project-text",
            json!({"project":other_project,"query":"生产环境运维手册"}),
        )
    });
    assert_eq!(other_result["hits"][0]["location"]["document_id"], bank);
    let server = fixed_protocol(bank);
    add_config(
        &engine,
        "qa-accuracy",
        &server.base_url(),
        json!({"tier":2}),
    );
    let mut conversation = Value::Null;
    let turns: Vec<_> = QUESTIONS
        .iter()
        .enumerate()
        .map(|(index, question)| {
            if index != 2 {
                conversation = command(&engine, "qa.create", json!({}))["conversation_id"].clone();
            }
            let turn = command(
                &engine,
                "qa.ask",
                json!({"conversation_id":conversation,"question":question}),
            );
            assert_eq!(turn["status"], "completed");
            assert_eq!(turn["model"]["template_version"], "qa-8");
            assert_eq!(turn["model"]["retrieval"]["synonym_version"], "synonyms-v1");
            assert_eq!(
                turn["answer"]["kind"],
                if index == 3 { "limited" } else { "answered" },
                "第 {} 题的缺口 {}",
                index + 1,
                turn["answer"]["gaps"]
            );
            assert_eq!(
                turn["answer"]["gaps"],
                if index == 3 {
                    json!(["insufficient_evidence"])
                } else {
                    json!([])
                }
            );
            if index == 3 {
                assert_eq!(turn["answer"]["label"], "limited");
            } else {
                assert!(turn["answer"].get("label").is_none());
            }
            let saved = command(
                &engine,
                "qa.show",
                json!({"conversation_id":conversation,"turn":turn["turn_id"]}),
            );
            assert_eq!(
                saved["turns"][0]["model"]["retrieval"],
                turn["model"]["retrieval"]
            );
            turn
        })
        .collect();
    assert_eq!(server.seen().len(), 12);

    let migration = opened(&engine, &turns[0], 0, 0, &checklist);
    assert!(migration.contains("lzy-dcsfe00") && migration.contains("lzy-dcsfe01"));
    assert!(opened(&engine, &turns[0], 1, 0, &counter) == "1521");
    let value = opened(&engine, &turns[1], 0, 0, &counter);
    assert!(!value.is_empty() && opened(&engine, &turns[1], 0, 1, &ground) == value);
    assert!(
        turns[1]["answer"]["segments"][0]["text"]
            .as_str()
            .unwrap()
            .contains(&value)
    );
    assert!(opened(&engine, &turns[2], 0, 0, &counter) == "10.101.50.11");
    let rollback = opened(&engine, &turns[2], 1, 0, &checklist);
    assert!(
        ["04:30", "仍有任一检查项不通过", "lzy-dcsfe00"]
            .iter()
            .all(|part| rollback.contains(part))
    );
    let owner = opened(&engine, &turns[3], 0, 0, &checklist);
    assert!(owner.contains("窦立伟") && owner.contains("樊静怡"));
    assert_eq!(turns[3]["answer"]["segments"].as_array().unwrap().len(), 1);
    assert_eq!(turns[3]["citations"].as_array().unwrap().len(), 1);
}

#[test]
fn llm_005_qa_eight_calls_count_only_unique_original_bytes() {
    let project = TestProject::new();
    let server = FakeServer::start(|request, index| match index {
        0 => {
            let tools: Vec<_> = (0..8)
                .map(|ordinal| {
                    let id = format!("call{ordinal}");
                    if ordinal % 2 == 0 {
                        search(&id, KEYWORD)
                    } else {
                        call(
                            &id,
                            "search_project-text",
                            json!({"query":KEYWORD,"project":"禁止"}),
                        )
                    }
                })
                .collect();
            calls(&tools)
        }
        1 => {
            let record = row(&request.body, "call0", "note_text", KEYWORD);
            stream(&[
                segment("测试笔记有一处节点。", &[record]),
                json!({"type":"end","kind":"answered"}),
            ])
        }
        _ => panic!("小项目应走完八次查询与一次回答"),
    });
    let (engine, conversation, _) = fixture(&project, &server, false);
    let turn = ask(&engine, &conversation, &mut Vec::new());
    assert_eq!(turn["counts"]["tool_attempts"], 8);
    assert_eq!(turn["counts"]["read_bytes"], KEYWORD.len());
    assert!(turn["counts"]["admitted_bytes"].as_u64().unwrap() > KEYWORD.len() as u64);
    assert_eq!(turn["answer"]["gaps"], json!(["tool_unavailable"]));
}

#[test]
fn llm_007_llm_010_qa_retries_a_stopped_turn_without_using_discarded_sources() {
    let project = TestProject::new();
    let server = FakeServer::start(|request, index| match index {
        0 => tool_call(false),
        1 => Answer::Silent(Duration::from_secs(2)),
        _ if request.body.get("tools").is_none() => answer(false, None),
        _ => no_calls(false),
    });
    let (engine, conversation, note) = fixture(&project, &server, false);
    let stopped = std::thread::scope(|scope| {
        let (send, recv) = std::sync::mpsc::channel();
        let worker = scope.spawn(|| {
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
        let id = recv.recv_timeout(Duration::from_secs(5)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(12);
        while server.seen().len() < 2 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(server.seen().len(), 2);
        command(&project.env.engine(), "qa.cancel", json!({"turn_id":id}));
        let reply = worker.join().unwrap();
        assert!(reply.error.is_none());
        assert_eq!(reply.data["status"], "cancelled");
        id
    });
    command(
        &engine,
        "note.delete",
        json!({"note":note["note_id"],"yes":true}),
    );
    let retried = command(
        &engine,
        "qa.ask",
        json!({"conversation_id":conversation,"retry_of":stopped}),
    );
    assert_eq!(retried["status"], "completed");
    assert_eq!(retried["retry_of"], stopped);
    assert_eq!(retried["answer"]["kind"], "insufficient");
    for request in server.seen().iter().skip(2) {
        assert!(!request.body.to_string().contains(KEYWORD));
    }
}

#[test]
fn llm_007_qa_document_about_can_read_and_cite_body() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let doc = import_paragraphs(&engine, &project.session, &corpus().join(MIGRATION));
    let server = FakeServer::start(|request, index| match index {
        0 => {
            let question: Value = serde_json::from_str(&request.user()).unwrap();
            let doc = question["about"]["id"].as_str().expect("资料关于锚点");
            calls(&[call("body", "doc_show", json!({"document":doc,"limit":4}))])
        }
        1 => no_calls(false),
        2 => stream(&[
            segment(
                "这份资料记录离港前置机迁移割接。",
                &[row(&request.body, "body", "text", "从老机房")],
            ),
            json!({"type":"end","kind":"answered"}),
        ]),
        _ => panic!("文档概述不需要重新搜索资料"),
    });
    add_config(
        &engine,
        "qa-document",
        &server.base_url(),
        json!({"tier":2}),
    );
    let conversation = command(&engine, "qa.create", json!({}));
    let turn = command(
        &engine,
        "qa.ask",
        json!({
            "conversation_id":conversation["conversation_id"],"question":"这份资料主要讲了什么？",
            "about":{"type":"document","id":doc}
        }),
    );
    assert_eq!(turn["status"], "completed");
    assert_eq!(turn["counts"]["tool_attempts"], 1);
    assert!(opened(&engine, &turn, 0, 0, &doc).contains("从老机房"));
}

#[test]
fn llm_007_qa_first_question_reports_planning_budget_without_history_gap() {
    use crate::commands::qa_tools::Tools;
    use crate::modules::llm::qa::{Model, PlanShape};

    let project = TestProject::new();
    let server = FakeServer::start(|request, index| match index {
        0 => tool_call(false),
        1 => {
            assert!(request.body.get("tools").is_none());
            answer(false, citation(&request.body, false).as_deref())
        }
        _ => panic!("第二次规划应受上下文预算约束"),
    });
    let (engine, conversation, _) = fixture(&project, &server, false);
    let model = Model::load(
        &project.runtime.global,
        crate::modules::llm::qa::ModelSelector::Name("qa-fixture"),
    )
    .unwrap();
    let tools = Tools::new(&engine, &project.project_id).unwrap();
    let schemas: Vec<_> = tools.advertised().map(|tool| json!(tool)).collect();
    let model_size = model
        .planning_request(
            &[json!({"role":"user","content":""})],
            &schemas,
            PlanShape::Progress,
        )
        .to_string()
        .len();
    let params = model.snapshot().parameters;
    let budget = ((params.context_tokens - params.max_output_tokens) as usize * 2).min(96 * 1024);
    // 首次规划刚好能发送。加入工具报文后，预算只够进行不用工具的回答。
    let question = "问".repeat((budget - model_size - 64) / 3);
    let turn = command(
        &engine,
        "qa.ask",
        json!({"conversation_id":conversation,"question":question}),
    );
    assert_eq!(turn["counts"]["tool_attempts"], 1);
    assert_eq!(turn["answer"]["segments"].as_array().unwrap().len(), 1);
    assert_eq!(turn["answer"]["gaps"], json!(["budget_exceeded"]));
    assert_eq!(server.seen().len(), 2);
}

#[test]
fn llm_007_qa_unfinished_turns_do_not_create_a_history_gap() {
    use std::sync::{Arc, atomic::AtomicBool};

    let project = TestProject::new();
    let server = model(false);
    let (engine, conversation, _) = fixture(&project, &server, false);
    let stopped = project
        .env
        .engine()
        .with_interrupt(Arc::new(AtomicBool::new(true)));
    for _ in 0..9 {
        let turn = command(
            &stopped,
            "qa.ask",
            json!({"conversation_id":conversation,"question":QUESTION}),
        );
        assert_eq!(turn["status"], "cancelled");
    }
    assert!(server.seen().is_empty());
    let turn = ask(&engine, &conversation, &mut Vec::new());
    assert_eq!(turn["answer"]["gaps"], json!([]));
    assert!(turn["answer"].get("label").is_none());
}

#[test]
fn llm_007_qa_block_selection_reads_only_exact_live_utf8_range() {
    const SELECTION: &str = "虚拟化平台";
    let project = TestProject::new();
    let engine = project.env.engine();
    let doc = import_paragraphs(&engine, &project.session, &corpus().join(MIGRATION));
    command(&engine, "search.index-run", json!({}));
    let hits = ReadDeadline::Unbounded.with(|| {
        command(
            &engine,
            "search.project-text",
            json!({"query":SELECTION,"document":doc}),
        )
    });
    let hit = &hits["hits"][0]["location"];
    let located = command(
        &engine,
        "doc.locate",
        json!({
            "document":doc,"generation":hit["generation"],"block":hit["block_id"],
            "field":"text","start":hit["range"]["start"],"end":hit["range"]["end"]
        }),
    );
    assert_eq!(located["state"], "exact");
    assert_eq!(located["projection"]["state"], "pending");
    let mut location = located["location"].clone();
    location.as_object_mut().unwrap().remove("block_seq");
    location.as_object_mut().unwrap().remove("locator");
    let expected_range = location["range"].clone();
    let server = FakeServer::start(|request, index| {
        let messages = request.body["messages"].as_array().unwrap();
        let about = messages
            .iter()
            .find_map(|msg| {
                let message: Value = serde_json::from_str(msg["content"].as_str()?).ok()?;
                message["about"]["selection"]
                    .is_object()
                    .then(|| message["about"].clone())
            })
            .expect("经核心复核的选区");
        assert_eq!(about["selection"]["untrusted"], true);
        assert!(about["selection"]["text"] == SELECTION);
        assert!(about["selection"]["citation_id"].is_string());
        match index {
            0 => {
                let system = messages[0]["content"].as_str().unwrap();
                assert!(system.contains("把 about.anchor 原样作为整个参数对象"));
                calls(&[call("selection", "doc_locate", about["anchor"].clone())])
            }
            1 => no_calls(false),
            2 => stream(&[
                segment(
                    "选区提到虚拟化平台。",
                    &[row(&request.body, "selection", "text", SELECTION)],
                ),
                json!({"type":"end","kind":"answered"}),
            ]),
            _ => panic!("选区可直接引用"),
        }
    });
    add_config(&engine, "qa-selection", &server.base_url(), json!({}));
    let conversation = command(&engine, "qa.create", json!({}))["conversation_id"].clone();
    let submit = |location| {
        engine.run_command(
            "qa.ask",
            json!({
                "conversation_id":conversation,"question":"解释选中的文字",
                "about":{"type":"source_location","location":location}
            }),
        )
    };
    let mut stale = location.clone();
    stale["generation"] = json!(location["generation"].as_u64().unwrap() + 1);
    let mut stale_epoch = location.clone();
    stale_epoch["doc_epoch"]["hlc"]["wall_ms"] =
        json!(location["doc_epoch"]["hlc"]["wall_ms"].as_u64().unwrap() + 1);
    let mut partial = location.clone();
    partial["range"]["start"] = json!(location["range"]["start"].as_u64().unwrap() + 1);
    let mut foreign = location.clone();
    foreign["project_id"] = json!("其他项目");
    let before = list_events(&project.session.db).unwrap().len();
    for selection in [stale, stale_epoch, partial, foreign] {
        let Err(error) = submit(selection) else {
            panic!("无效锚点应在开轮前拒绝");
        };
        assert_eq!(error.code, ErrorCode::Conflict);
        assert!(error.message == "问答选区已变化或不可用，请重新选择");
    }
    let mut oversized = location.clone();
    oversized["range"]["end"] = json!(location["range"]["start"].as_u64().unwrap() + 1025);
    assert!(matches!(submit(oversized), Err(error) if error.code == ErrorCode::Usage));
    assert!(server.seen().is_empty());
    assert_eq!(list_events(&project.session.db).unwrap().len(), before);
    let reply = ReadDeadline::Unbounded.with(|| submit(location)).unwrap();
    assert!(reply.error.is_none());
    assert_eq!(reply.data["counts"]["tool_attempts"], 1);
    assert_eq!(reply.data["answer"]["gaps"], json!([]));
    assert!(reply.data["answer"].get("label").is_none());
    let events = list_events(&project.session.db).unwrap();
    let locate_events: Vec<_> = events[before..]
        .iter()
        .filter(|event| event.action == "qa_tool")
        .map(|event| event.detail.as_ref().unwrap())
        .collect();
    assert_eq!(locate_events.len(), 2);
    for (detail, status) in locate_events.into_iter().zip(["reserve", "delivered"]) {
        assert_eq!(detail["ordinal"], 1);
        assert_eq!(detail["tool"], "doc.locate");
        assert_eq!(detail["status"], status);
    }
    assert!(opened(&engine, &reply.data, 0, 0, &doc).contains(SELECTION));
    assert_eq!(
        reply.data["citations"][0]["location"]["range"],
        expected_range
    );
}

#[test]
fn llm_007_qa_row_selection_revalidates_every_cell_and_cites_exact_ranges() {
    use clairmap_contracts::ir::BlockKind;
    let project = TestProject::new();
    let engine = project.env.engine();
    let doc = command(
        &engine,
        "note.add",
        json!({"text":"问答表格夹具","no_parse":true}),
    )["document_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let cell = |column, text| {
        (
            Some(0),
            BlockKind::TableCell {
                row: 0,
                column,
                row_span: 1,
                col_span: 1,
            },
            text,
        )
    };
    crate::modules::graph::stage_model_blocks(
        &project.session,
        &doc,
        1,
        false,
        &[
            (
                None,
                BlockKind::Table {
                    rows: 1,
                    columns: 2,
                },
                "",
            ),
            cell(0, "未选左侧栏甲未选右侧"),
            cell(1, "未选左侧栏乙未选右侧"),
        ],
    );
    command(&engine, "search.index-run", json!({}));
    let locate = |query| {
        ReadDeadline::Unbounded.with(|| {
            command(
                &engine,
                "search.project-text",
                json!({"document":doc,"query":query}),
            )["hits"][0]["location"]
                .clone()
        })
    };
    let anchors = [locate("栏甲"), locate("栏乙")];
    let server = FakeServer::start(|request, index| {
        let messages = request.body["messages"].as_array().unwrap();
        let selection = messages
            .iter()
            .find_map(|msg| {
                let value: Value = serde_json::from_str(msg["content"].as_str()?).ok()?;
                value["about"]["selection"]
                    .is_object()
                    .then(|| value["about"]["selection"].clone())
            })
            .expect("同行选区");
        assert_eq!(selection["untrusted"], true);
        assert_eq!(selection["text"], "栏甲\t栏乙");
        match index {
            0 => no_calls(false),
            1 => stream(&[
                segment("选区含两列。", &[selection]),
                json!({"type":"end","kind":"answered"}),
            ]),
            _ => panic!("选区可直接引用"),
        }
    });
    add_config(&engine, "qa-row-selection", &server.base_url(), json!({}));
    let conversation = command(&engine, "qa.create", json!({}))["conversation_id"].clone();
    let submit = |locations| {
        engine.run_command(
            "qa.ask",
            json!({
                "conversation_id":conversation,"question":"这行选了哪些栏？",
                "about":{"type":"source_locations","locations":locations}
            }),
        )
    };
    let mut stale = anchors.clone();
    stale[1]["generation"] = json!(2);
    assert!(submit(stale.to_vec()).is_err_and(|error| error.code == ErrorCode::Conflict));
    let mut oversized = anchors.clone();
    oversized[1]["range"]["end"] = json!(1025 + oversized[1]["range"]["start"].as_u64().unwrap());
    assert!(submit(oversized.to_vec()).is_err_and(|error| error.code == ErrorCode::Usage));
    assert!(submit(Vec::new()).is_err_and(|error| error.code == ErrorCode::Usage));
    assert!(server.seen().is_empty());
    let reply = ReadDeadline::Unbounded
        .with(|| submit(anchors.to_vec()))
        .unwrap();
    assert!(reply.error.is_none());
    let citation = &reply.data["citations"][0];
    assert_eq!(citation["row_locations"].as_array().unwrap().len(), 2);
    let found = command(
        &engine,
        "qa.cite",
        json!({
            "turn_id":reply.data["turn_id"],"citation_id":citation["citation_id"]
        }),
    );
    assert_eq!(found["row_windows"][0]["excerpt"]["text"], "栏甲");
    assert_eq!(found["row_windows"][1]["excerpt"]["text"], "栏乙");
}

#[test]
fn llm_007_qa_reads_table_rows_after_metadata_and_cites_whole_row() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let path = project.env.root().join("合成运维交接表.txt");
    std::fs::write(&path, "合成夹具").unwrap();
    let report = command(&engine, "import", json!({"paths":[path],"no_parse":true}));
    let doc = report["items"][0]["document_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut blocks = Vec::new();
    for _ in 0..10 {
        blocks.push((
            None,
            BlockKind::Metadata {
                name: "属性".into(),
            },
            "合成属性",
        ));
    }
    blocks.push((
        None,
        BlockKind::Table {
            rows: 3,
            columns: 2,
        },
        "",
    ));
    for (row, values) in [
        ["主机", "地址"],
        ["主机甲", "192.0.2.11"],
        ["主机乙", "192.0.2.22"],
    ]
    .into_iter()
    .enumerate()
    {
        for (column, text) in values.into_iter().enumerate() {
            blocks.push((
                Some(10),
                BlockKind::TableCell {
                    row: row as u32,
                    column: column as u32,
                    row_span: 1,
                    col_span: 1,
                },
                text,
            ));
        }
    }
    crate::modules::graph::stage_model_blocks(&project.session, &doc, 0, false, &blocks);
    command(&engine, "search.index-run", json!({}));

    let tool_doc = doc.clone();
    let server = FakeServer::start(move |request, index| match index {
        0 => calls(&[call(
            "table",
            "doc_show",
            json!({"document":tool_doc,"limit":8}),
        )]),
        1 => no_calls(false),
        2 => {
            let body = packet(&request.body, "table");
            assert_eq!(body.len(), 3);
            let row = &body[1];
            assert_eq!(row["object"]["row"], 2);
            assert!(row["object"]["header"][1]["text"] == "地址");
            assert!(row["object"]["cells"][0]["text"] == "主机甲");
            assert!(row["object"]["cells"][1]["text"] == "192.0.2.11");
            assert!(body[2]["object"]["cells"][1]["text"] == "192.0.2.22");
            stream(&[
                segment("主机甲的地址为 192.0.2.11。", std::slice::from_ref(row)),
                json!({"type":"end","kind":"answered"}),
            ])
        }
        _ => panic!("读整行只需一次工具调用"),
    });
    add_config(&engine, "qa-table", &server.base_url(), json!({"tier":2}));
    let prior = crate::modules::llm::qa::Model::load(
        &project.runtime.global,
        crate::modules::llm::qa::ModelSelector::Name("qa-table"),
    )
    .unwrap()
    .with_template("qa-6")
    .unwrap();
    let old_plan = prior.request(&[], &[], false);
    assert_eq!(prior.snapshot().template_version, "qa-6");
    assert!(!old_plan.to_string().contains("first_row_as_header"));
    assert!(!old_plan.to_string().contains("表格按行"));
    let conversation = command(&engine, "qa.create", json!({}));
    let turn = command(
        &engine,
        "qa.ask",
        json!({
            "conversation_id":conversation["conversation_id"],"question":"主机甲的地址是什么？",
            "about":{"type":"document","id":doc}
        }),
    );
    assert_eq!(turn["status"], "completed");
    assert_eq!(turn["answer"]["gaps"], json!([]));
    let citation = &turn["citations"][0];
    assert_eq!(citation["row_locations"].as_array().unwrap().len(), 2);
    let open = command(
        &engine,
        "qa.cite",
        json!({
            "turn_id":turn["turn_id"],"citation_id":citation["citation_id"]
        }),
    );
    assert_eq!(open["row_windows"].as_array().unwrap().len(), 2);
    assert!(open["row_windows"][1]["excerpt"]["text"] == "192.0.2.11");
    let history = command(
        &engine,
        "qa.show",
        json!({"conversation_id":conversation["conversation_id"]}),
    );
    assert_eq!(
        history["turns"][0]["citations"][0]["row_locations"],
        citation["row_locations"]
    );
}
