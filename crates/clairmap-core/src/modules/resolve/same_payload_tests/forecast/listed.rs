//! 这份资料上有过任何人工决定的都要列，不论类型；做完少了哪个决定都要点名，都还在的说一句（EXT-010、NTE-003）。只经命令核对。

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

/// 拆分两边都列，留下的一方是手机号也一样。只确认过的手机号也列，另归“多半会自动接上”一段，排在最后。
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
    let rows = listed(&world, json!({}));
    assert!(has(&rows, &single), "{rows:?}");
    assert_eq!(rows[0]["returns"], true, "{rows:?}");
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
    assert_eq!(rows.len(), 3, "{rows:?}");
    for (at, row) in rows.iter().enumerate() {
        // 拆开的两方在前，只确认过的在后。
        let id = row["entity_id"].as_str().unwrap().to_owned();
        assert_eq!(sides.contains(&id), at < 2, "{rows:?}");
        assert_eq!(row["returns"] == true, at == 2, "{rows:?}");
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

/// 甲排着改读法，上面自动认出的人还没人动过：选定候选、加别名、驳回都等做完。
#[test]
fn ext_010_ers_005_no_first_decision_slips_onto_a_queued_document() {
    let world = recognized(&[(NAMES[0], "13800138001")]);
    let auto = owner(&world, NAMES[0]);
    let mention = evidence(&world, &auto)[0].clone();
    let args = json!({"document":world.docs[0].id,"read_as":"auto","until":"none"});
    ok(&world.engine, "doc.reparse", args);
    // 没人动过的没有别名可撤；撤别名和加别名走同一处检查。
    for (command, args) in [
        ("entity.select-mention", json!({"mention":mention})),
        ("entity.alias-add", json!({"id":auto,"mention":mention})),
        ("entity.reject", json!({"id":auto})),
    ] {
        let error = world
            .engine
            .run_command(command, args)
            .map(|_| ())
            .expect_err(command);
        assert_eq!(error.code, ErrorCode::Conflict, "{command}");
        assert!(error.message.contains(&world.docs[0].id), "{error:?}");
    }
}

/// 一个手机号在三份资料上，没人动过；甲排着的时候不能拆：拆开的两方甲的名单里都没有。
#[test]
fn ext_010_ers_005_a_first_split_waits_for_the_queued_document() {
    let mut world = recognized(&[(NAMES[0], "13800138001")]);
    for (n, name) in NAMES.into_iter().enumerate().skip(1) {
        world.import(n, vec![line(name, "13800138001", false)], true);
    }
    world.publish();
    let list = ok(
        &world.engine,
        "entity.list",
        json!({"type":"phone","limit":100}),
    );
    let phone = list["items"][0]["id"].as_str().unwrap().to_owned();
    assert_eq!(evidence(&world, &phone).len(), 3);
    let on_last = ok(&world.engine, "entity.show", json!({"id":phone}))["evidence"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["document_id"] == world.docs[2].id.as_str())
        .unwrap()["mention_id"]
        .clone();
    let args = json!({"document":world.docs[0].id,"until":"none"});
    ok(&world.engine, "doc.reparse", args);
    let split = json!({"id":phone,"mention":[on_last]});
    let error = world
        .engine
        .run_command("entity.split", split)
        .map(|_| ())
        .expect_err("甲还排着");
    assert_eq!(error.code, ErrorCode::Conflict);
}

/// 表格靠列名认出的账号，编号带着旁边那格的主机：改回文本就认不出来。不论读法都列，做完没了的点名。
#[test]
fn ext_010_nte_003_confirmed_and_rejected_accounts_are_listed_whatever_the_reading() {
    let mut world = World::empty(Rng(1), EntityType::Account);
    let lines = vec![
        line(ACCOUNTS[0], "192.0.2.11", false),
        line(ACCOUNTS[2], "", false),
    ];
    world.import(0, lines, true);
    world.publish();
    let list = ok(
        &world.engine,
        "entity.list",
        json!({"type":"account","limit":100}),
    );
    let find = |value: &str| {
        list["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["normalized"] == value)
            .unwrap_or_else(|| panic!("没有 {value}：{list}"))["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let (borrowed, own) = (find("oracle@192.0.2.11"), find(ACCOUNTS[2]));
    ok(&world.engine, "entity.confirm", json!({"id":borrowed}));
    ok(&world.engine, "entity.reject", json!({"id":own}));
    for args in [json!({}), json!({"read_as":"auto"})] {
        let rows = listed(&world, args);
        assert!(has(&rows, &borrowed) && has(&rows, &own), "{rows:?}");
        assert!(rows.iter().all(|row| row["returns"] == true), "{rows:?}");
    }
    let code = held(&world, json!({"read_as":"auto"}))["confirmation"].clone();
    assert_eq!(redo(&world, json!({"read_as":"auto"}), &code), None);
    world.docs[0].table = false;
    let loss = done(&mut world, 0);
    let gone = loss["entities"].as_array().cloned().unwrap_or_default();
    let mut lost = 0;
    for id in [&borrowed, &own] {
        if world.now(id).1 {
            lost += 1;
            assert!(has(&gone, id), "回执没点名：{loss}");
        }
    }
    assert!(lost > 0, "改回文本以后靠列名认的没了");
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
    // 看过还是要做：真找不回来了，回执点名。
    let list = held(&world, json!({}));
    assert_eq!(redo(&world, json!({}), &list["confirmation"]), None);
    let loss = done(&mut world, 0);
    let gone = loss["entities"].as_array().cloned().unwrap_or_default();
    assert!(has(&gone, &person), "{loss}");
    let again = ok(&world.engine, "extract.run", json!({}));
    assert!(again.get("registered_loss").is_none(), "只说一次：{again}");
}

/// 甲上自动认出、乙上登记的同一个人，只重做甲：认得回来就说都还在；认不回来，人还在、合并没了，写明。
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
        if read_as == "table" {
            assert_eq!(
                (&loss["kept"], &loss["total"]),
                (&1.into(), &0.into()),
                "{loss}"
            );
        } else {
            // 自动认出的那一方没认回来：人还在，合并没了。
            let row = &loss["entities"][0];
            assert_eq!(row["impact"], "partial", "{loss}");
            assert_eq!(row["lost"], json!(["merge"]), "{loss}");
        }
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

/// 人还在、做过的决定却没了：确认落在失效的登记那一方、别名的出处换了，都要写明是哪几样。
#[test]
fn ext_010_nte_003_decisions_lost_on_a_surviving_person_are_told() {
    let mut world = recognized(&[(NAMES[0], "13800138001"), (NAMES[1], "13800138002")]);
    world.import(1, vec![line(NAMES[0], "", false)], false);
    world.publish();
    let auto = owner(&world, NAMES[0]);
    let mention = world.mentions(1)[0].id.clone();
    let one = canonical(&ok(
        &world.engine,
        "entity.create",
        json!({"mention":mention}),
    ));
    let other = evidence(&world, &owner(&world, NAMES[1]))[0].clone();
    // 别名的出处在要重做的那份上。
    ok(
        &world.engine,
        "entity.alias-add",
        json!({"id":one,"mention":other}),
    );
    let whole = canonical(&ok(
        &world.engine,
        "entity.merge",
        json!({"a":one,"b":auto}),
    ));
    let args = json!({"read_as":"auto"});
    let list = held(&world, args.clone());
    assert_eq!(redo(&world, args, &list["confirmation"]), None);
    world.docs[0].table = false;
    let loss = done(&mut world, 0);
    assert!(!world.now(&whole).1);
    let row = &loss["entities"][0];
    assert_eq!(row["impact"], "partial", "{loss}");
    let lost: Vec<_> = row["lost"]
        .as_array()
        .unwrap()
        .iter()
        .map(|what| what.as_str().unwrap())
        .collect();
    assert_eq!(lost, ["merge", "alias_added"], "{loss}");
    assert!(loss.get("kept").is_none(), "{loss}");
}

/// 甲、乙两份纯文本，人登记在乙上；返回（这个人，甲上那条提及）。甲上写的是另一个名字，没有实体。
fn person_beside_a_named_document() -> (World, String, String) {
    let mut world = World::empty(Rng(1), EntityType::Person);
    world.import(0, vec![line(NAMES[1], "", false)], false);
    world.import(1, vec![line(NAMES[0], "", false)], false);
    world.publish();
    let registered = world.mentions(1)[0].id.clone();
    let person = canonical(&ok(
        &world.engine,
        "entity.create",
        json!({"mention":registered}),
    ));
    let name = world.mentions(0)[0].id.clone();
    assert!(world.owner_of(&name).is_empty(), "甲上的名字没有实体");
    (world, person, name)
}

/// 别名取自甲上的提及，人只在乙上有证据：重做甲要列他；甲做完别名没了，回执点名。
#[test]
fn ext_010_nte_003_an_alias_taken_from_the_document_is_listed_and_told() {
    let (mut world, person, name) = person_beside_a_named_document();
    ok(
        &world.engine,
        "entity.alias-add",
        json!({"id":person,"mention":name}),
    );
    let args = json!({"read_as":"table"});
    let list = held(&world, args.clone());
    let rows = list["items"][0]["entities"].as_array().cloned();
    let was_listed = has(&rows.unwrap_or_default(), &person);
    assert_eq!(redo(&world, args, &list["confirmation"]), None);
    world.docs[0].table = true;
    let loss = done(&mut world, 0);
    let aliases = ok(&world.engine, "entity.show", json!({"id":person}))["aliases"].clone();
    assert!(
        aliases
            .as_array()
            .unwrap()
            .iter()
            .all(|a| a["retired"] == true),
        "别名没了：{aliases}"
    );
    let gone = loss["entities"].as_array().cloned().unwrap_or_default();
    let told = gone
        .iter()
        .any(|row| row["entity_id"] == person.as_str() && row["lost"] == json!(["alias_added"]));
    assert!(
        was_listed && told,
        "事前列了={was_listed} 回执说了={told}：{loss}"
    );
}

/// 甲已经排着：这时不许给别处的人加一个出处在甲上的别名，也不许撤。
#[test]
fn ext_010_ers_005_no_alias_is_taken_from_a_queued_document() {
    let (world, person, name) = person_beside_a_named_document();
    let made = ok(
        &world.engine,
        "entity.alias-add",
        json!({"id":person,"mention":name}),
    );
    let list = held(&world, json!({}));
    assert_eq!(redo(&world, json!({}), &list["confirmation"]), None);
    let mut slipped = Vec::new();
    for (command, args) in [
        (
            "entity.alias-remove",
            json!({"id":person,"alias":made["alias_id"]}),
        ),
        ("entity.alias-add", json!({"id":person,"mention":name})),
    ] {
        if world.engine.run_command(command, args).is_ok() {
            slipped.push(command);
        }
    }
    assert!(slipped.is_empty(), "没拦住：{slipped:?}");
}

/// 选定的候选没有对应的实体：重做要按提及列出来，换了读法不管用了，回执要说。
#[test]
fn ext_010_nte_003_a_selection_without_an_entity_is_listed_and_told() {
    let (mut world, _, name) = person_beside_a_named_document();
    ok(
        &world.engine,
        "entity.select-mention",
        json!({"mention":name}),
    );
    let args = json!({"read_as":"table"});
    let list = held(&world, args.clone());
    let was_listed = list.to_string().contains(&name);
    assert_eq!(redo(&world, args, &list["confirmation"]), None);
    world.docs[0].table = true;
    let loss = done(&mut world, 0);
    let told = loss.to_string().contains(&name);
    assert!(
        was_listed && told,
        "事前列了={was_listed} 回执说了={told}：{loss}"
    );
}

/// 甲已经排着：没有实体的提及也不许选定候选。
#[test]
fn ext_010_ers_005_no_selection_without_an_entity_on_a_queued_document() {
    let (world, _, name) = person_beside_a_named_document();
    let list = held(&world, json!({}));
    assert_eq!(redo(&world, json!({}), &list["confirmation"]), None);
    let reply = world
        .engine
        .run_command("entity.select-mention", json!({"mention":name}));
    assert_eq!(reply.err().map(|e| e.code), Some(ErrorCode::Conflict));
}

/// 登记在乙、丙上的一个人，乙上那处因为撤了词条没显示、丙上的还在，什么都没重新解析：回执不许每次推进都报一遍。
#[test]
fn ext_010_nte_003_a_registration_not_shown_is_not_told_again_and_again() {
    let mut world = World::empty(Rng(1), EntityType::Person);
    // 乙上的名字只有词典认得；丙是带手机号的表格，靠表头也认得。
    world.import(0, vec![line(NAMES[0], "", false)], false);
    world.import(
        1,
        vec![
            line(NAMES[2], "13800138003", false),
            line(NAMES[2], "", false),
        ],
        true,
    );
    world.publish();
    let register = |mention: &str| {
        canonical(&ok(
            &world.engine,
            "entity.create",
            json!({"mention":mention}),
        ))
    };
    let first = register(&world.mentions(0)[0].id);
    let auto = evidence(&world, &owner(&world, NAMES[2]));
    let free = world
        .mentions(1)
        .into_iter()
        .find(|m| !auto.contains(&m.id))
        .unwrap();
    let second = register(&free.id);
    let whole = canonical(&ok(
        &world.engine,
        "entity.merge",
        json!({"a":first,"b":second}),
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
    assert!(!world.now(&whole).1, "丙上的还在");
    let again: Vec<_> = (0..2)
        .map(|_| ok(&world.engine, "pipeline.run", json!({}))["registered_loss"].clone())
        .collect();
    assert_eq!(again, [Value::Null, Value::Null], "什么都没变");
}

/// 整个没显示的登记，资料已经重新解析、图谱一直没换代：只点名一次，不是每推进一次说一次。
#[test]
fn ext_010_nte_003_a_loss_is_told_once_while_the_graph_is_behind() {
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
    let list = held(&world, json!({}));
    assert_eq!(redo(&world, json!({}), &list["confirmation"]), None);
    world.stage(0, true);
    let told: Vec<_> = (0..3)
        .map(|_| {
            let run = || ok(&world.engine, "extract.run", json!({}));
            graph_behind(run)["registered_loss"]
                .to_string()
                .contains(&person)
        })
        .chain([
            ok(&world.engine, "extract.run", json!({}))["registered_loss"]
                .to_string()
                .contains(&person),
        ])
        .filter(|told| *told)
        .collect();
    assert_eq!(told.len(), 1, "一共说了 {} 次", told.len());
}

/// 图谱换代弄没了一处登记，收尾前正好要让行：收尾的状态不算了，弄没的照样点名。下一轮拿新的作底，就再也说不出来。
#[test]
fn ext_010_plt_019_a_loss_is_told_even_when_the_run_gives_way() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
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
    let list = held(&world, json!({}));
    assert_eq!(redo(&world, json!({}), &list["confirmation"]), None);
    world.stage(0, true);
    // 图谱刚发布完一份，前台就来了。
    let flag = Arc::new(AtomicBool::new(false));
    let raise = flag.clone();
    let engine = world
        .project
        .env
        .engine()
        .with_pipeline_yield(flag)
        .with_progress(move |event| {
            if matches!(
                event.phase,
                crate::commands::ProgressPhase::Projecting { .. }
            ) && event.completed > 0
            {
                raise.store(true, Ordering::Relaxed);
            }
        });
    let run = ok(
        &engine,
        "pipeline.run",
        json!({"segment":["extract","graph"]}),
    );
    assert_eq!(run["yielded"], true, "{run}");
    assert_eq!(run["caught_up"], false, "{run}");
    assert!(
        run["registered_loss"].to_string().contains(&person),
        "让行也要说：{run}"
    );
    let later = ok(&world.engine, "pipeline.run", json!({}));
    assert!(later.get("registered_loss").is_none(), "只说一次：{later}");
}

/// 反过来：决定写在乙上，人的证据只在甲上。重做甲也要列他；乙换过读法、别名早没了，就不再列。
#[test]
fn ext_010_nte_003_an_alias_from_elsewhere_lists_its_owner_while_it_stands() {
    let mut world = World::empty(Rng(1), EntityType::Person);
    world.import(0, vec![line(NAMES[2], "13800138003", false)], true);
    world.import(1, vec![line(NAMES[1], "", false)], false);
    world.publish();
    // 自动认出的，除了别名没有别的决定。
    let person = owner(&world, NAMES[2]);
    let name = world.mentions(1)[0].id.clone();
    ok(
        &world.engine,
        "entity.alias-add",
        json!({"id":person,"mention":name}),
    );
    assert!(
        has(&listed(&world, json!({})), &person),
        "决定写在乙，证据在甲"
    );
    let doc = world.docs[1].id.clone();
    ok(
        &world.engine,
        "doc.reparse",
        json!({"document":doc,"read_as":"table","invalidate_registered":true,"until":"none"}),
    );
    world.docs[1].table = true;
    done(&mut world, 1);
    assert!(
        !has(&listed(&world, json!({})), &person),
        "别名早没了，不再列"
    );
}

/// 从词典里撤掉、放回第一个名字，全部重抽。
fn dictionary(world: &World, listed: bool) {
    let name = World::names(world.kind)[0];
    let gone = "ebankdb99-欧阳若水";
    let path = world.project.env.root().join("names.dict.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    let text = if listed {
        text.replace(gone, name)
    } else {
        text.replace(name, gone)
    };
    std::fs::write(&path, text).unwrap();
    ok(
        &world.engine,
        "dict.import",
        json!({"path":path,"to_project":true}),
    );
    ok(&world.engine, "extract.run", json!({"stale":true}));
}

/// 拆出来又确认过的账号，撤掉词条以后重做：列过、回执点过名，他已经失效。
/// 失效期间再重做一次不再列（他不是现在还管用的）；读法没变，放回词条他自己回来，什么都没丢。
#[test]
fn ext_010_nte_003_a_split_party_already_told_gone_may_still_come_back() {
    for read_as in [None, Some("table")] {
        let mut world = World::empty(Rng(1), EntityType::Account);
        let name = World::names(EntityType::Account)[0];
        world.import(0, vec![line(name, "", false)], false);
        world.import(1, vec![line(name, "192.0.2.12", false)], false);
        world.publish();
        let (a, b) = (
            world.mentions(0)[0].id.clone(),
            world.mentions(1)[0].id.clone(),
        );
        let (one, two) = (world.owner_of(&a)[0].clone(), world.owner_of(&b)[0].clone());
        let whole = canonical(&ok(
            &world.engine,
            "entity.merge",
            json!({"a":one,"b":two,"current":true}),
        ));
        ok(
            &world.engine,
            "entity.split",
            json!({"id":whole,"mention":[a],"current":true}),
        );
        let party = world.owner_of(&a)[0].clone();
        ok(
            &world.engine,
            "entity.confirm",
            json!({"id":party,"current":true}),
        );
        let list = held(&world, json!({}));
        assert!(has(&listed(&world, json!({})), &party), "第一次列了");
        assert_eq!(redo(&world, json!({}), &list["confirmation"]), None);
        dictionary(&world, false);
        let loss = done(&mut world, 0);
        let told = has(
            &loss["entities"].as_array().cloned().unwrap_or_default(),
            &party,
        );
        let mut args = json!({});
        if let Some(read_as) = read_as {
            args["read_as"] = read_as.into();
        }
        args["document"] = world.docs[0].id.clone().into();
        args["invalidate_registered"] = true.into();
        args["until"] = "none".into();
        ok(&world.engine, "doc.reparse", args);
        world.docs[0].table = read_as.is_some();
        done(&mut world, 0);
        dictionary(&world, true);
        let gone = world.now(&party).1;
        assert!(told, "第一次失效时点过名");
        assert_eq!(gone, read_as.is_some(), "读法没变就回来，变了回不来");
    }
}

/// 同一个人这一次少了两处登记：甲因为换了一代，丁因为同时重抽。人还在，两处都要点到。
#[test]
fn ext_010_nte_003_both_registrations_lost_at_once_are_told() {
    let mut world = World::empty(Rng(1), EntityType::Person);
    for n in 0..2 {
        world.import(n, vec![line(NAMES[0], "", false)], false);
    }
    // 靠表头也认得，撤掉词条不影响。
    world.import(2, vec![line(NAMES[0], "13800138003", false)], true);
    world.publish();
    let mut whole = owner(&world, NAMES[0]);
    let mut sides = Vec::new();
    for n in 0..2 {
        let mention = world.mentions(n)[0].id.clone();
        let one = canonical(&ok(
            &world.engine,
            "entity.create",
            json!({"mention":mention}),
        ));
        whole = canonical(&ok(
            &world.engine,
            "entity.merge",
            json!({"a":whole,"b":one}),
        ));
        sides.push(world.docs[n].id.clone());
    }
    let list = held(&world, json!({}));
    assert_eq!(redo(&world, json!({}), &list["confirmation"]), None);
    world.stage(0, true);
    let path = world.project.env.root().join("names.dict.toml");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace(NAMES[0], "欧阳若水")).unwrap();
    graph_behind(|| {
        ok(
            &world.engine,
            "dict.import",
            json!({"path":path,"to_project":true}),
        )
    });
    let loss = ok(&world.engine, "extract.run", json!({"stale":true}))["registered_loss"].clone();
    assert!(!world.now(&whole).1, "丙上的还在");
    let told = &loss["entities"][0];
    sides.sort();
    assert_eq!(told["documents"], json!(sides), "{loss}");
    assert_eq!(told["next"].as_array().map(Vec::len), Some(2), "{loss}");
}
