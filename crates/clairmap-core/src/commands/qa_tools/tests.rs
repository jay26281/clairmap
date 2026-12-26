use std::sync::{Arc, atomic::AtomicBool};
use std::time::Instant;

use clairmap_contracts::cli::ErrorCode;
use clairmap_contracts::location::{DocLocateParams, LocationField};
use serde_json::{Value, json};

use super::{CommandError, Delivery, Evidence, READ_BYTES, SENT_BYTES, Tools};
use crate::Engine;
use crate::modules::{graph, ingest::test_support::TestProject};
use crate::test_support::ReadDeadline;

fn run(engine: &Engine, name: &str, params: Value) -> Value {
    let reply = engine
        .run_command(name, params)
        .unwrap_or_else(|error| panic!("{name}: {error}"));
    assert!(reply.error.is_none(), "{name}");
    reply.data
}

fn cancel() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}

fn call(tools: &mut Tools, tool: &str, params: Value) -> Result<Delivery, CommandError> {
    ReadDeadline::Unbounded.with(|| {
        tools.execute(
            tool,
            &serde_json::to_vec(&params).unwrap(),
            Instant::now(),
            cancel(),
            READ_BYTES,
            SENT_BYTES,
        )
    })
}

fn recheck(tools: &Tools, evidence: &[Evidence]) -> Result<bool, CommandError> {
    ReadDeadline::Unbounded.with(|| tools.recheck(evidence, Instant::now(), cancel()))
}

/// 问答工具每次自己只读打开全局库：比程序新的、版本记录坏了的，照统一的说法停下，不接着读。
#[test]
fn nfr_006_qa_tools_refuse_a_newer_or_damaged_global_database() {
    for (sql, code, advice) in [
        (
            "UPDATE sys_migration SET version=99 WHERE module='aud'
             AND version=(SELECT max(version) FROM sys_migration WHERE module='aud')",
            ErrorCode::Conflict,
            crate::runtime::DB_NEWER,
        ),
        (
            "UPDATE sys_migration SET checksum=printf('%064d', 0) WHERE module='prj' AND version=1",
            ErrorCode::Integrity,
            crate::runtime::DB_DAMAGED,
        ),
    ] {
        let project = TestProject::new();
        let engine = project.env.engine();
        Tools::new(&engine, &project.project_id).unwrap();
        let (_, _, global) = project.env.open_parts();
        global.tamper_for_tests(sql).unwrap();
        let Err(error) = Tools::new(&engine, &project.project_id) else {
            panic!("{advice}：不能照常打开");
        };
        assert_eq!(error.code, code, "{error:?}");
        assert_eq!(error.advice.unwrap().code, advice);
    }
}

#[test]
fn llm_005_qa_tool_input_cannot_write_or_switch_project() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let other = project.create_project("虚构测试企业", "虚构测试");
    let mut tools = Tools::new(&engine, &project.project_id).unwrap();
    let names: Vec<_> = tools.advertised().map(|tool| tool.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "doc_locate",
            "doc_show",
            "entity_list",
            "entity_show",
            "relation_list",
            "relation_show",
            "search_project-text",
            "search_query",
        ]
    );
    for tool in tools.advertised() {
        let keys = tool.parameters["properties"].as_object().unwrap();
        for forbidden in [
            "project",
            "yes",
            "reveal",
            "all_projects",
            "stdin",
            "paths",
            "path",
            "mask",
            "include_retired",
        ] {
            assert!(!keys.contains_key(forbidden));
        }
    }
    let before = crate::modules::audit::list_events(&project.session.db)
        .unwrap()
        .len();
    for query in [
        json!({"query":"例子","project":other}),
        json!({"query":"例子","all_projects":true}),
        json!({"query":"例子","yes":true}),
        json!({"query":"例子","path":"假路径"}),
        json!({"query":"例子","cursor":"未签发"}),
        json!({"query":"例子","limit":9}),
        json!({"query":"例子","limit":"1"}),
    ] {
        assert!(call(&mut tools, "search_project-text", query).is_err());
    }
    assert!(call(&mut tools, "doc_delete", json!({"yes":true})).is_err());
    assert!(call(&mut tools, "search_text", json!({"query":"例子"})).is_err());
    assert!(call(&mut tools, "relation_list", json!({"include_retired":true})).is_err());
    assert!(
        call(
            &mut tools,
            "relation_list",
            json!({"type":["has_service",123]})
        )
        .is_err()
    );
    assert!(
        tools
            .execute(
                "search_project-text",
                br#"{"query":"x","query":"y"}"#,
                Instant::now(),
                cancel(),
                READ_BYTES,
                SENT_BYTES,
            )
            .is_err()
    );
    assert!(
        tools
            .execute(
                "relation_list",
                br#"{"type":[{"key":"a","key":"b"}]}"#,
                Instant::now(),
                cancel(),
                READ_BYTES,
                SENT_BYTES,
            )
            .is_err()
    );
    let too_deep = format!("{{\"query\":{}0{}}}", "[".repeat(20), "]".repeat(20));
    assert!(
        tools
            .execute(
                "search_project-text",
                too_deep.as_bytes(),
                Instant::now(),
                cancel(),
                READ_BYTES,
                SENT_BYTES
            )
            .is_err()
    );
    assert_eq!(
        crate::modules::audit::list_events(&project.session.db)
            .unwrap()
            .len(),
        before
    );
}

#[test]
fn llm_005_qa_views_only_disclose_live_evidence_and_are_bounded() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let text = "节点 198.51.100.42 端口 8443/tcp";
    let added = run(&engine, "note.add", json!({"text":text,"no_parse":true}));
    let doc = added["document_id"].as_str().unwrap();
    graph::stage_paragraphs(&project.session, doc, 1, false, &[text]);
    run(&engine, "extract.run", json!({}));
    run(&engine, "search.index-run", json!({}));
    let listed = run(&engine, "entity.list", json!({"doc":doc,"type":"ip"}));
    let entity = listed["items"][0]["id"].as_str().unwrap();
    let listed = run(
        &engine,
        "relation.list",
        json!({"doc":doc,"type":"has_service"}),
    );
    let relation = listed["items"][0]["id"].as_str().unwrap();
    let shown = run(&engine, "entity.show", json!({"id":entity}));
    let mention = shown["evidence"][0]["mention_id"].as_str().unwrap();
    let mut tools = Tools::new(&engine, &project.project_id).unwrap();
    let calls = [
        (
            "search_project-text",
            json!({"query":"198.51.100.42", "document":doc}),
        ),
        (
            "search_query",
            json!({"doc":doc,"entity_type":"ip","normalized":"198.51.100.42"}),
        ),
        ("doc_locate", json!({"document":doc,"mention":mention})),
        ("entity_show", json!({"id":entity})),
        ("relation_list", json!({"doc":doc,"type":"has_service"})),
        ("relation_show", json!({"id":relation})),
    ];
    for (tool, query) in &calls {
        let delivery =
            call(&mut tools, tool, query.clone()).unwrap_or_else(|error| panic!("{tool}: {error}"));
        assert!(
            delivery.evidence.iter().any(|row| row.citable),
            "{tool}: {}",
            delivery.evidence.len()
        );
        assert!(delivery.bytes_read <= READ_BYTES && delivery.json.len() <= SENT_BYTES);
        assert!(recheck(&tools, &delivery.evidence).expect(tool), "{tool}");
        let mut bounded_tools = Tools::new(&engine, &project.project_id).unwrap();
        let bounded = ReadDeadline::Unbounded
            .with(|| {
                bounded_tools.execute(
                    tool,
                    &serde_json::to_vec(query).unwrap(),
                    Instant::now(),
                    cancel(),
                    1,
                    256,
                )
            })
            .unwrap();
        assert!(bounded.truncated && bounded.evidence.is_empty() && bounded.bytes_read <= 1);
        let mut query = query.clone();
        query["limit"] = json!(9);
        assert!(call(&mut tools, tool, query).is_err(), "{tool}");
    }

    let original = call(&mut tools, "search_project-text", calls[0].1.clone()).unwrap();
    let old = original
        .evidence
        .iter()
        .find(|row| {
            DocLocateParams::from_location(&row.location).and_then(|loc| loc.field)
                == Some(LocationField::Text)
        })
        .expect("块锚点")
        .clone();
    let block = DocLocateParams::from_location(&old.location).unwrap();
    let full = call(
        &mut tools,
        "doc_locate",
        json!({
            "document":doc, "generation":block.generation, "block":block.block, "field":"text"
        }),
    )
    .unwrap();
    let row = &full.evidence[0];
    assert!(row.citable);
    assert_eq!(
        DocLocateParams::from_location(&row.location).unwrap().end,
        Some(text.len())
    );
    assert!(recheck(&tools, &full.evidence).unwrap());
    // 另一个调用在读出证据和披露复核之间注销笔记。
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                run(
                    &project.env.engine(),
                    "note.delete",
                    json!({"note":added["note_id"],"yes":true}),
                );
            })
            .join()
            .unwrap();
    });
    assert!(!recheck(&tools, &[old]).unwrap());
    for (tool, query) in &calls {
        if let Ok(delivery) = call(&mut tools, tool, query.clone()) {
            assert!(delivery.evidence.is_empty(), "{tool}");
        }
    }
}

#[test]
fn llm_005_qa_lists_live_entities_and_pages_current_document_text() {
    let project = TestProject::new();
    let engine = project.env.engine();
    let evidence = "节点 198.51.100.42 端口 8443/tcp";
    let mut docs = Vec::new();
    for title in ["甲记录", "乙记录"] {
        let added = run(&engine, "note.add", json!({"text":title,"no_parse":true}));
        let doc = added["document_id"].as_str().unwrap().to_owned();
        let mut blocks = vec![title, evidence];
        if title == "乙记录" {
            blocks.push("节点 198.51.100.43 端口 8443/tcp");
        }
        graph::stage_paragraphs(&project.session, &doc, 1, false, &blocks);
        docs.push(doc);
    }
    run(&engine, "extract.run", json!({}));
    let listed = run(&engine, "entity.list", json!({"type":"ip"}));
    assert_eq!(listed["items"].as_array().unwrap().len(), 2);
    let mut tools = Tools::new(&engine, &project.project_id).unwrap();
    let found = call(&mut tools, "entity_list", json!({"type":"ip","limit":1})).unwrap();
    assert!(!found.evidence.is_empty(), "实体工具缺口 {:?}", found.gaps);
    let page: Value = serde_json::from_slice(&found.json).unwrap();
    let cursor = page["next_cursor"].as_str().expect("实体列表还有一页");
    let next_page = call(
        &mut tools,
        "entity_list",
        json!({"type":"ip","limit":1,"cursor":cursor}),
    )
    .unwrap();
    let mut counts = Vec::new();
    for result in [found, next_page] {
        let summary = result.evidence[0].object.as_ref().unwrap();
        counts.push(summary["document_count"].as_u64().unwrap());
        assert!(summary["degree"].is_number());
        assert!(!result.evidence[0].citable);
        assert!(recheck(&tools, &result.evidence).unwrap());
    }
    counts.sort_unstable();
    assert_eq!(counts, [1, 2]);

    let first = call(
        &mut tools,
        "doc_show",
        json!({"document":docs[0],"limit":1}),
    )
    .unwrap();
    assert_eq!(first.evidence[0].excerpt.text, "甲记录");
    let next = &first.evidence[0].object.as_ref().unwrap()["next_offset"];
    let second = call(
        &mut tools,
        "doc_show",
        json!({"document":docs[0],"offset":next,"limit":1}),
    )
    .unwrap();
    assert_eq!(second.evidence[0].excerpt.text, evidence);
    assert!(second.evidence[0].citable);
    assert!(
        call(
            &mut tools,
            "doc_show",
            json!({"document":docs[0],"content":true})
        )
        .is_err()
    );
}

#[test]
fn llm_005_qa_projection_stops_on_records_and_revalidates_cursors() {
    let project = TestProject::new();
    let engine = project.env.engine();
    for suffix in ["甲", "乙"] {
        run(
            &engine,
            "note.add",
            json!({"text":format!("共同关键词 {suffix} {}", "字".repeat(260)), "no_parse":true}),
        );
    }
    run(&engine, "search.index-run", json!({}));
    let mut tools = Tools::new(&engine, &project.project_id).unwrap();
    let first = call(
        &mut tools,
        "search_project-text",
        json!({"query":"共同关键词","limit":1}),
    )
    .unwrap();
    let body: Value = serde_json::from_slice(&first.json).unwrap();
    assert_eq!(body["count"], 1);
    let cursor = body["next_cursor"].as_str().expect("会话游标");
    let next = json!({"query":"共同关键词","limit":1,"cursor":cursor});
    // 同一轮的工具审计与共享调度只推进审计链，不能使刚交付的游标失效。
    use crate::infra::db::{OpSpec, SqlError};
    use clairmap_contracts::audit::{AuditAction, Via};
    for (db, action) in [
        (&project.session.db, AuditAction::QaTool),
        (&project.runtime.global, AuditAction::LlmDispatch),
    ] {
        db.write(OpSpec::new(action, Via::Gui), |_| Ok::<(), SqlError>(()))
            .unwrap();
    }

    assert!(
        call(&mut tools, "search_project-text", next.clone())
            .unwrap()
            .evidence
            .len()
            == 1
    );
    let mut another = Tools::new(&engine, &project.project_id).unwrap();
    assert!(call(&mut another, "search_project-text", next).is_err());
    let limited = ReadDeadline::Unbounded.with(|| {
        tools.execute(
            "search_project-text",
            br#"{"query":"x"}"#,
            Instant::now(),
            cancel(),
            READ_BYTES,
            1,
        )
    });
    assert!(limited.is_err());

    let page = super::Page {
        rows: first.evidence,
        truncated: true,
        more: Some(true),
        ..super::Page::default()
    };
    let exact = super::project::encode(
        super::Page {
            rows: page.rows.clone(),
            truncated: page.truncated,
            more: page.more,
            ..super::Page::default()
        },
        Some(cursor),
        SENT_BYTES,
        0,
    )
    .unwrap();
    assert!(exact.truncated && exact.cursor_delivered);
    let clipped = super::project::encode(page, Some(cursor), exact.json.len() - 96, 0).unwrap();
    assert!(clipped.truncated);
    assert!(!clipped.cursor_delivered);
    assert!(!clipped.evidence[0].citable);
    assert!(std::str::from_utf8(&clipped.json).is_ok());
}

#[test]
fn prv_003_qa_history_version_is_not_live_evidence() {
    let project = TestProject::new();
    let engine = project.env.engine();
    run(
        &engine,
        "note.add",
        json!({"text":"历史标记甲", "no_parse":true}),
    );
    run(&engine, "search.index-run", json!({}));
    let mut tools = Tools::new(&engine, &project.project_id).unwrap();
    let found = call(
        &mut tools,
        "search_project-text",
        json!({"query":"历史标记甲"}),
    )
    .unwrap();
    let row = found
        .evidence
        .iter()
        .find(|row| {
            matches!(
                row.location,
                clairmap_contracts::location::SourceLocation::Note { .. }
            )
        })
        .expect("活笔记锚点");
    let old = DocLocateParams::from_location(&row.location).unwrap();
    run(
        &engine,
        "note.edit",
        json!({
            "note":old.note,
            "base_version":old.version,
            "text":"当前标记乙",
            "no_parse":true,
        }),
    );
    assert!(!recheck(&tools, std::slice::from_ref(row)).unwrap());
    let mut old = serde_json::to_value(old).unwrap();
    old.as_object_mut()
        .unwrap()
        .retain(|key, value| key != "project" && !value.is_null());
    let result = call(&mut tools, "doc_locate", old).unwrap();
    assert!(result.evidence.is_empty());
    assert!(result.json.len() <= SENT_BYTES);
}

#[test]
fn llm_005_qa_project_text_matches_all_words_in_one_window_in_any_order() {
    let project = TestProject::new();
    let engine = project.env.engine();
    for text in ["pass 模拟值，柜台登录", "柜台登记", "pass 模拟值"] {
        run(&engine, "note.add", json!({"text":text,"no_parse":true}));
    }
    run(&engine, "search.index-run", json!({}));

    let query = "柜台\t登录　PASS";
    let result = ReadDeadline::Unbounded
        .with(|| run(&engine, "search.project-text", json!({"query":query})));
    assert_eq!(result["hits"].as_array().unwrap().len(), 1);
    let mut tools = Tools::new(&engine, &project.project_id).unwrap();
    let delivery = call(&mut tools, "search_project-text", json!({"query":query})).unwrap();
    assert_eq!(delivery.evidence.len(), 1);
    assert!(delivery.evidence[0].citable);
    assert!(recheck(&tools, &delivery.evidence).unwrap());
    let literal = ReadDeadline::Unbounded
        .with(|| run(&engine, "search.text", json!({"query":"柜台 登录 PASS"})));
    assert!(literal["hits"].as_array().unwrap().is_empty());
}

#[test]
fn sch_001_llm_005_project_text_deadlines_truncate_command_and_stop_tool() {
    let project = TestProject::new();
    let engine = project.env.engine();
    for text in ["读期限样例甲", "读期限样例乙"] {
        run(&engine, "note.add", json!({"text":text,"no_parse":true}));
    }
    run(&engine, "search.index-run", json!({}));
    let query = json!({"query":"读期限样例","limit":1});
    let normal =
        ReadDeadline::Unbounded.with(|| run(&engine, "search.project-text", query.clone()));
    assert_eq!(normal["hits"].as_array().unwrap().len(), 1);
    assert_eq!(normal["truncated"], false);
    assert!(normal.get("truncation_reasons").is_none());

    let mut continued = query.clone();
    continued["cursor"] = normal["next_cursor"].clone();
    assert!(continued["cursor"].is_string());
    for params in [query.clone(), continued.clone()] {
        let expired = ReadDeadline::Expired.with(|| run(&engine, "search.project-text", params));
        assert_eq!(expired["truncated"], true);
        assert_eq!(expired["truncation_reasons"], json!(["other"]));
        assert_eq!(expired["coverage"]["budget"], true);
        assert_eq!(expired["coverage"]["state"], "budget");
        assert!(expired["hits"].as_array().unwrap().is_empty());
        assert!(expired.get("next_cursor").is_none());
    }
    let retried = ReadDeadline::Unbounded.with(|| run(&engine, "search.project-text", continued));
    assert_eq!(retried["hits"].as_array().unwrap().len(), 1);
    assert_eq!(retried["truncated"], false);

    let mut tools = Tools::new(&engine, &project.project_id).unwrap();
    let expired = ReadDeadline::Expired.with(|| {
        tools.execute(
            "search_project-text",
            &serde_json::to_vec(&query).unwrap(),
            Instant::now(),
            cancel(),
            READ_BYTES,
            SENT_BYTES,
        )
    });
    let Err(expired) = expired else {
        panic!("问答工具应停止读取");
    };
    assert_eq!(expired.code, ErrorCode::QaTimeout);
    assert_eq!(
        call(&mut tools, "search_project-text", query)
            .unwrap()
            .evidence
            .len(),
        1
    );
}
