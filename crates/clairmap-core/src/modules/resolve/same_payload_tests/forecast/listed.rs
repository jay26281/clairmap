//! 重新解析以后决定不会自己回来的人都要列；都还在的，回执要说一句（EXT-010、NTE-003）。只经命令核对。

use super::*;

fn line(name: &'static str, beside: &str, ocr: bool) -> Line {
    Line {
        name,
        beside: beside.into(),
        ocr,
    }
}

/// 一份表格，每行姓名带手机号：各自动认出一个人。
fn recognized(rows: &[(&'static str, &str)]) -> World {
    let mut world = World::empty(Rng(1), EntityType::Person);
    let lines = rows
        .iter()
        .map(|(name, phone)| line(name, phone, false))
        .collect();
    world.import(0, lines, true);
    world.publish();
    world
}

fn canonical(done: &Value) -> String {
    done["canonical_entity_ids"][0].as_str().unwrap().into()
}

fn evidence(world: &World, id: &str) -> Vec<String> {
    ok(&world.engine, "entity.show", json!({"id":id}))["evidence"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["retired"] == false)
        .map(|e| e["mention_id"].as_str().unwrap().to_owned())
        .collect()
}

fn owner(world: &World, name: &str) -> String {
    let list = ok(
        &world.engine,
        "entity.list",
        json!({"type":"person","limit":100}),
    );
    list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["label"] == name)
        .map(|item| item["id"].as_str().unwrap().to_owned())
        .unwrap()
}

fn listed(world: &World, args: Value) -> Vec<Value> {
    held(world, args)["items"][0]["entities"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

fn has(rows: &[Value], id: &str) -> bool {
    rows.iter().any(|row| row["entity_id"] == id)
}

/// 做完排着的那一份，返回推进时给的回执。
fn done(world: &mut World, n: usize) -> Value {
    world.stage(n, true);
    ok(&world.engine, "extract.run", json!({}))["registered_loss"].clone()
}

/// 只做过一种决定、没有登记过的人：改读法要先列，做完没了要点名。
fn one_decision(decide: impl FnOnce(&World, &str, &str) -> Vec<String>) {
    let mut world = recognized(&[(NAMES[0], "13800138001"), (NAMES[1], "13800138002")]);
    let (a, b) = (owner(&world, NAMES[0]), owner(&world, NAMES[1]));
    let touched = decide(&world, &a, &b);
    let rows = listed(&world, json!({"read_as":"auto"}));
    for id in &touched {
        assert!(has(&rows, id), "{id} 没列：{rows:?}");
    }
    assert_eq!(rows.len(), touched.len(), "没动过的不列：{rows:?}");
    let list = held(&world, json!({"read_as":"auto"}));
    assert_eq!(
        redo(&world, json!({"read_as":"auto"}), &list["confirmation"]),
        None
    );
    world.docs[0].table = false;
    let loss = done(&mut world, 0);
    for id in &touched {
        assert!(world.now(id).1, "换了读法认不出来");
        assert!(
            has(loss["entities"].as_array().unwrap(), id),
            "回执没点名：{loss}"
        );
    }
}

#[test]
fn ext_010_nte_003_a_confirmed_person_is_listed() {
    one_decision(|world, a, _| {
        ok(&world.engine, "entity.confirm", json!({"id":a}));
        vec![a.into()]
    });
}

#[test]
fn ext_010_nte_003_a_rejected_person_is_listed() {
    one_decision(|world, a, _| {
        ok(&world.engine, "entity.reject", json!({"id":a}));
        vec![a.into()]
    });
}

#[test]
fn ext_010_nte_003_a_person_with_an_added_alias_is_listed() {
    one_decision(|world, a, b| {
        let other = evidence(world, b)[0].clone();
        ok(
            &world.engine,
            "entity.alias-add",
            json!({"id":a,"mention":other}),
        );
        vec![a.into()]
    });
}

#[test]
fn ext_010_nte_003_recognized_people_merged_by_hand_are_listed() {
    one_decision(|world, a, b| {
        let made = ok(&world.engine, "entity.merge", json!({"a":a,"b":b}));
        vec![canonical(&made)]
    });
}

#[test]
fn ext_010_nte_003_both_sides_of_a_cannot_link_are_listed() {
    one_decision(|world, a, b| {
        ok(&world.engine, "entity.cannot-link", json!({"a":a,"b":b}));
        vec![a.into(), b.into()]
    });
}

#[test]
fn ext_010_nte_003_a_person_with_a_selected_candidate_is_listed() {
    one_decision(|world, a, _| {
        let own = evidence(world, a)[0].clone();
        ok(
            &world.engine,
            "entity.select-mention",
            json!({"mention":own}),
        );
        vec![a.into()]
    });
}

/// 拆分不论类型两边都列：留下的一方是手机号，编号按值固定也一样。只确认过的手机号不列，决定自己回来。
#[test]
fn ext_010_nte_003_both_sides_of_a_split_are_listed() {
    let mut world = recognized(&[
        (NAMES[0], "13800138001"),
        (NAMES[1], "13800138001"),
        (NAMES[2], "13800138003"),
    ]);
    let phones = ok(
        &world.engine,
        "entity.list",
        json!({"type":"phone","limit":100}),
    )["items"]
        .as_array()
        .unwrap()
        .clone();
    let phone = |count: usize| {
        phones
            .iter()
            .map(|item| item["id"].as_str().unwrap().to_owned())
            .find(|id| evidence(&world, id).len() == count)
            .unwrap()
    };
    let (shared, single) = (phone(2), phone(1));
    ok(&world.engine, "entity.confirm", json!({"id":single}));
    assert!(listed(&world, json!({})).is_empty(), "确认过的手机号不列");
    let moved = evidence(&world, &shared)[0].clone();
    let split = ok(
        &world.engine,
        "entity.split",
        json!({"id":shared,"mention":[moved]}),
    );
    let sides: Vec<_> = split["canonical_entity_ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_str().unwrap().to_owned())
        .collect();
    assert_eq!(sides.len(), 2, "{split}");
    let rows = listed(&world, json!({}));
    for side in &sides {
        assert!(has(&rows, side), "{side} 没列：{rows:?}");
    }
    let list = held(&world, json!({}));
    assert_eq!(redo(&world, json!({}), &list["confirmation"]), None);
    done(&mut world, 0);
    let kept = ok(&world.engine, "entity.show", json!({"id":single}));
    assert_eq!(kept["entity"]["state"], "confirmed", "确认自己回来了");
}

/// 甲只有自动认出的人、排着重做：这时不许把登记在乙上的人合并进来。别的资料排着不拦。
#[test]
fn ext_010_ers_005_nobody_is_merged_into_a_queued_document() {
    let mut world = recognized(&[(NAMES[0], "13800138001")]);
    for n in 1..4 {
        world.import(n, vec![line(NAMES[0], "", false)], false);
    }
    world.publish();
    let auto = owner(&world, NAMES[0]);
    let register = |n: usize| {
        let mention = world.mentions(n)[0].id.clone();
        canonical(&ok(
            &world.engine,
            "entity.create",
            json!({"mention":mention}),
        ))
    };
    let (one, two) = (register(1), register(2));
    let queue = |n: usize, args: Value| {
        let mut args = args;
        args["document"] = world.docs[n].id.clone().into();
        args["until"] = "none".into();
        ok(&world.engine, "doc.reparse", args);
    };
    queue(3, json!({}));
    let merge = |a: &str, b: &str| {
        world
            .engine
            .run_command("entity.merge", json!({"a":a,"b":b,"current":true}))
            .map(|reply| canonical(&reply.data))
    };
    let whole = merge(&one, &two).expect("排着的那份与这两个人无关");
    queue(0, json!({"read_as":"auto"}));
    let error = merge(&whole, &auto).expect_err("甲还排着");
    assert_eq!(error.code, ErrorCode::Conflict);
    assert!(error.message.contains("还在等重新解析"), "{error:?}");
    // 确认这个还没人处理过的，也一样等做完。
    let error = world
        .engine
        .run_command("entity.confirm", json!({"id":auto}))
        .map(|_| ())
        .expect_err("甲还排着");
    assert_eq!(error.code, ErrorCode::Conflict);
}

/// 登记的人因为撤了词条暂时没显示：重新解析以后就不能靠重抽找回了，照列并写明。
#[test]
fn ext_010_nte_003_a_registration_not_shown_for_now_is_listed() {
    let mut world = World::empty(Rng(1), EntityType::Person);
    world.import(0, vec![line(NAMES[0], "", false)], false);
    world.publish();
    let mention = world.mentions(0)[0].id.clone();
    let person = canonical(&ok(
        &world.engine,
        "entity.create",
        json!({"mention":mention}),
    ));
    let path = world.project.env.root().join("names.dict.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace(NAMES[0], "欧阳若水")).unwrap();
    ok(
        &world.engine,
        "dict.import",
        json!({"path":path,"to_project":true}),
    );
    ok(&world.engine, "extract.run", json!({"stale":true}));
    assert!(world.now(&person).1, "现在没显示");
    let rows = listed(&world, json!({}));
    assert!(has(&rows, &person), "{rows:?}");
    assert_eq!(rows[0]["dormant"], true, "{rows:?}");
}

/// 甲上自动认出、乙上登记的同一个人，只重做甲：认不认得回来，他都还在，回执说一句。
#[test]
fn ext_010_nte_003_a_person_who_stays_is_told_to_be_still_there() {
    for read_as in ["table", "auto"] {
        let mut world = recognized(&[(NAMES[0], "13800138001")]);
        world.import(1, vec![line(NAMES[0], "", false)], false);
        world.publish();
        let auto = owner(&world, NAMES[0]);
        let mention = world.mentions(1)[0].id.clone();
        let one = canonical(&ok(
            &world.engine,
            "entity.create",
            json!({"mention":mention}),
        ));
        let whole = canonical(&ok(
            &world.engine,
            "entity.merge",
            json!({"a":one,"b":auto}),
        ));
        let args = json!({"read_as":read_as});
        let list = held(&world, args.clone());
        assert_eq!(list["entities"], 1, "{list}");
        assert_eq!(redo(&world, args, &list["confirmation"]), None);
        world.docs[0].table = read_as == "table";
        let loss = done(&mut world, 0);
        assert!(!world.now(&whole).1);
        assert_eq!(
            (&loss["kept"], &loss["total"]),
            (&1.into(), &0.into()),
            "{read_as}：{loss}"
        );
    }
}

/// 51 个人全在名单数据里，代号照样能确认。
#[test]
fn ext_010_more_than_fifty_people_are_all_in_the_list() {
    let mut world = World::empty(Rng(1), EntityType::Person);
    let lines = (0..51)
        .map(|n| line(NAMES[0], &format!("138001390{n:02}"), false))
        .collect();
    world.import(0, lines, true);
    world.publish();
    let people = world.alive();
    assert_eq!(people.len(), 51);
    for id in &people {
        ok(&world.engine, "entity.confirm", json!({"id":id}));
    }
    let list = held(&world, json!({}));
    let rows = list["items"][0]["entities"].as_array().unwrap();
    assert_eq!((rows.len(), &list["entities"]), (51, &51.into()));
    assert!(people.iter().all(|id| has(rows, id)));
    assert_eq!(redo(&world, json!({}), &list["confirmation"]), None);
    let loss = done(&mut world, 0);
    assert_eq!((&loss["kept"], &loss["total"]), (&51.into(), &0.into()));
}

/// 补做识别与自动重排各留下一份：整批的代号只管补做识别的，确认得下去；另一份照旧逐份问。
#[test]
fn ext_010_prs_009_the_batch_code_covers_only_what_the_command_catches_up() {
    let mut world = World::empty(Rng(1), EntityType::Person);
    world.ocr = false;
    crate::commands::set_test_ocr(false);
    world.import(
        0,
        vec![line(NAMES[0], "", false), line(NAMES[1], "", true)],
        false,
    );
    world.import(1, vec![line(NAMES[1], "", false)], false);
    world.publish();
    for n in 0..2 {
        let mention = world.mentions(n)[0].id.clone();
        ok(&world.engine, "entity.create", json!({"mention":mention}));
    }
    write_tx(&world.project.session, |tx| {
        parse::requeue_document(tx, &world.docs[1].id)
    });
    graph::stage_unsupported(&world.project.session, &world.docs[1].id);
    world.ocr = true;
    crate::commands::set_test_ocr(true);
    let run = |args: Value| world.engine.run_command("parse.run", args).unwrap().data;
    let args = json!({"ocr_pending":true,"until":"none"});
    let first = run(args)["registered_loss"]["held"].clone();
    assert_eq!(
        (&first["documents"], &first["confirmation_documents"]),
        (&2.into(), &1.into()),
        "{first}"
    );
    let second = run(json!({
        "ocr_pending":true,"until":"none",
        "invalidate_registered":true,"registered_confirmation":first["confirmation"],
    }))["registered_loss"]["held"]
        .clone();
    assert!(world.queued(0).is_some(), "补做识别的排上了：{second}");
    assert!(world.queued(1).is_none(), "自动重排的没跟着放行");
    assert_eq!(second["documents"], 1, "{second}");
}
