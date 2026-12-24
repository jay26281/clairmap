//! 常见的值（口令、网关地址）全项目归一个实体，处数随资料一直涨，不许让哪一份资料进不了图谱。

use super::*;

const HOT: &str = "198.51.100.42";
const BIG: usize = 4_100;
const SMALL: usize = 7;

fn add(p: &TestProject, engine: &Engine, name: &str, lines: usize) -> Value {
    let note = ok(engine, "note.add", json!({"text":name,"no_parse":true}));
    let line = format!("{name} 节点 {HOT}");
    stage_paragraphs(
        &p.session,
        note["document_id"].as_str().unwrap(),
        1,
        false,
        &vec![line.as_str(); lines],
    );
    note
}

/// 重抽、发布到追平，核对没有一份失败。
fn settle(engine: &Engine, documents: u64) {
    ok(engine, "extract.run", json!({}));
    ok(engine, "pipeline.run", json!({"segment":["graph"]}));
    let status = ok(engine, "pipeline.status", json!({}));
    let graph = status["segments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["segment"] == "graph")
        .unwrap()
        .clone();
    assert_eq!(graph["failed"], 0, "{graph}");
    assert_eq!(graph["done"], documents, "{graph}");
}

/// 除编号以外、与导入次序无关的部分。
fn hot(engine: &Engine) -> (String, Value) {
    let list = ok(engine, "entity.list", json!({"type":"ip"}));
    let items = list["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    let mut item = items[0].clone();
    let id = item["id"].as_str().unwrap().to_owned();
    item.as_object_mut().unwrap().remove("id");
    (id, item)
}

#[test]
fn ers_004_grf_001_a_value_in_over_four_thousand_places_is_counted_and_blocks_no_document() {
    let p = TestProject::new();
    let engine = p.env.engine();
    add(&p, &engine, "甲资料", BIG);
    settle(&engine, 1);
    let small = add(&p, &engine, "乙资料", SMALL);
    settle(&engine, 2);
    let (id, both) = hot(&engine);
    assert_eq!(both["evidence_count"], BIG + SMALL);
    // 单看小的那一份，也找得到这个值。
    let listed = ok(
        &engine,
        "entity.list",
        json!({"doc":small["document_id"],"type":"ip"}),
    );
    assert_eq!(listed["items"][0]["id"], id);

    // 人工决定的上限没有动，但要写明是哪一道、现在多少、重试没有用。
    for command in ["entity.confirm", "entity.reject"] {
        let error = engine.run_command(command, json!({"id":id})).unwrap_err();
        assert_eq!(error.code, clairmap_contracts::cli::ErrorCode::Conflict);
        for part in [
            (BIG + SMALL + 1).to_string().as_str(),
            "2048",
            "这个对象的证据太多",
            "重试也一样",
        ] {
            assert!(error.message.contains(part), "{command}: {}", error.message);
        }
    }

    // 倒过来导入，结果一样。
    let reversed = TestProject::new();
    let other = reversed.env.engine();
    add(&reversed, &other, "乙资料", SMALL);
    add(&reversed, &other, "甲资料", BIG);
    settle(&other, 2);
    assert_eq!(hot(&other).1, both);

    // 撤掉小的那份，数跟着减；与从来没有过它一样。
    let history = ok(&engine, "note.history", json!({"note":small["note_id"]}));
    let edited = ok(
        &engine,
        "note.edit",
        json!({"note":small["note_id"],"base_version":history["versions"][0]["version_id"],
            "text":"本次修订移除节点信息","no_parse":true}),
    );
    stage_body(
        &p,
        edited["document_id"].as_str().unwrap(),
        1,
        false,
        "本次修订移除节点信息",
    );
    settle(&engine, 2);
    assert_eq!(hot(&engine).1["evidence_count"], BIG);
}

/// 全项目的决定攒满和单个对象太大是两回事，报错要分得开；攒满以后新资料照常进图谱。
#[test]
fn ers_005_a_full_project_decision_log_is_told_apart_from_an_oversized_object() {
    let p = TestProject::new();
    let engine = p.env.engine();
    add(&p, &engine, "甲资料", 3);
    settle(&engine, 1);
    let (id, _) = hot(&engine);
    resolve::with_test_max_refs(5, || {
        ok(&engine, "entity.confirm", json!({"id":id}));
        let error = engine
            .run_command("entity.reject", json!({"id":id}))
            .unwrap_err();
        assert_eq!(error.code, clairmap_contracts::cli::ErrorCode::Conflict);
        for part in [
            "全项目的人工决定攒满了",
            "已记 3 处证据",
            "还要加 3 处证据",
            "全项目最多 5",
            "还剩 2 处证据的余量",
            "重试也一样",
        ] {
            assert!(error.message.contains(part), "{part}: {}", error.message);
        }
        assert!(!error.message.contains("证据太多"), "{}", error.message);
        // 被拒的那次没有留下痕迹。
        assert_eq!(hot(&engine).1["state"], "confirmed");
        add(&p, &engine, "乙资料", 2);
        settle(&engine, 2);
        assert_eq!(hot(&engine).1["evidence_count"], 5);
    });
}
