//! 用验收语料的原文和固定协议脚本核对检索、答段、追问和引用。

use std::path::{Path, PathBuf};

use clairmap_contracts::ir::{BlockKind, Locator, ParserInfo, TextOrigin};
use clairmap_contracts::worker::{AttemptResult, DoneStats};
use sha2::{Digest, Sha256};

use crate::infra::db::hex_lower;
use crate::infra::jobs::{self, JobKind, TreeBudget};
use crate::infra::sandbox::validate::{AcceptedBlock, AcceptedHead, block_id, locator_jcs};
use crate::infra::sandbox::{AttemptOutcome, StagedBlocks, StagedIr};
use crate::modules::{ingest::test_support::write_tx, parse, project::ProjectSession};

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
fn import(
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
    let sha = hex_lower(&Sha256::digest(&bytes));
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
    write_tx(session, |tx| {
        jobs::enqueue_once(tx, JobKind::Parse, doc, 0)?;
        let task = jobs::latest_task_of(&tx.query_view(), JobKind::Parse, doc)?.unwrap();
        let claimed = jobs::claim(tx, &task.task_id, "qa-fixture")?.unwrap();
        let outcome = AttemptOutcome::bare(AttemptResult::Done, None);
        jobs::finish_with_budget(tx, &claimed, &outcome, TreeBudget::ABSOLUTE)?;
        parse::commit_staged(tx, &claimed, &outcome, &mut ir)
    });
    doc.into()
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

fn locate(body: &Value, id: &str, target: &str, key: &str) -> Value {
    let location = row(body, target, "key_value_key", key);
    let source = &location["location"];
    call(
        id,
        "doc_locate",
        json!({"document":source["document_id"],"generation":source["generation"],
            "block":source["block_id"],"field":"text"}),
    )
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
        assert_eq!(body["stream"], matches!(index, 3 | 7 | 11 | 14));
        if body["stream"] == true {
            assert!(body.get("tools").is_none());
        }
        match index {
            0 => calls(&[
                search("migration", "老机房 虚拟化平台"),
                search("ini", "CkiClient.ini 端口"),
            ]),
            1 => calls(&[locate(body, "port", "ini", "前置机.端口")]),
            2 | 6 | 10 | 13 => no_calls(false),
            3 => stream(&[
                segment(
                    "离港前置机从 lzy-dcsfe00 迁至 lzy-dcsfe01。",
                    &[row(body, "migration", "text", "从老机房")],
                ),
                segment(
                    "柜台实际配置端口为 1521。",
                    &[row(body, "port", "text", "1521")],
                ),
                json!({"type":"end","kind":"limited"}),
            ]),
            4 => calls(&[
                search("login", "柜台 登录 口令"),
                search("ground", "dcs.pass"),
            ]),
            5 => calls(&[
                locate(body, "counter_value", "login", "登录.密码"),
                locate(body, "ground_value", "ground", "dcs.pass"),
            ]),
            7 => {
                let counter = row(body, "counter_value", "text", "");
                let ground = row(body, "ground_value", "text", "");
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
            8 => {
                assert!(
                    body["messages"].as_array().unwrap().iter().any(|message| {
                        message["content"]
                            .as_str()
                            .and_then(|text| serde_json::from_str::<Value>(text).ok())
                            .is_some_and(|message| message["history_question"] == QUESTIONS[1])
                    }),
                    "追问缺前轮问题"
                );
                calls(&[
                    search("address_key", "前置机.地址"),
                    search("rollback", "仍有任一检查项不通过"),
                ])
            }
            9 => calls(&[locate(body, "address", "address_key", "前置机.地址")]),
            11 => stream(&[
                segment(
                    "柜台前置连接指向 10.101.50.11。",
                    &[row(body, "address", "text", "10.101.50.11")],
                ),
                segment(
                    "04:30 仍有任一检查项不通过就回退到 lzy-dcsfe00。",
                    &[row(body, "rollback", "text", "04:30")],
                ),
                json!({"type":"end","kind":"answered"}),
            ]),
            12 => calls(&[
                search("owner", "负责人"),
                search("other_project", "生产环境运维手册"),
            ]),
            14 => {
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
    let other_result = command(
        &engine,
        "search.project-text",
        json!({"project":other_project,"query":"生产环境运维手册"}),
    );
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
            assert_eq!(turn["model"]["template_version"], "qa-3");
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
    assert_eq!(server.seen().len(), 15);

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
