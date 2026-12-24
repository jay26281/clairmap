//! 人工登记的实体失去证据之后：同一处能重新登记，对失效的实体做决定不许假成功。

use clairmap_contracts::cli::ErrorCode;

use super::*;
use crate::commands::CommandError;

#[track_caller]
fn refused(sheet: &Sheet, command: &str, args: Value) -> CommandError {
    match sheet.engine.run_command(command, args) {
        Err(error) => error,
        Ok(reply) => panic!("{command} 应当被拒，却返回 {}", reply.data),
    }
}

/// 内容没变、代次加一：提及编号不变，人工登记的实体失效。
fn reparse(sheet: &mut Sheet, generation: u32, names: &[&str]) {
    sheet.stage(generation, names);
    sheet.replace(generation, true, true);
    sheet.publish();
}

fn advice_param(error: &CommandError, key: &str) -> Option<String> {
    Some(error.advice.as_ref()?.params.get(key)?.as_str()?.to_owned())
}

#[test]
fn ext_010_ers_005_reparsed_mention_can_be_registered_again() {
    for dictionary in [false, true] {
        let mut sheet = Sheet::new(&NAMES[..2], dictionary);
        let first = sheet.register(NAMES[0]);
        let mention = sheet.mention(NAMES[0], Source::Model).id;
        let mut before = first;
        for generation in [2, 3] {
            reparse(&mut sheet, generation, &NAMES[..2]);
            assert_eq!(sheet.show(&before)["entity"]["retired"], true);
            assert_eq!(sheet.mention(NAMES[0], Source::Model).id, mention);
            let second = sheet.register(NAMES[0]);
            assert_ne!(second, before);
            assert_eq!(sheet.people(), [second.clone()].into());
            sheet.assert_alive(&second, "重新登记之后");
            let error = refused(&sheet, "entity.create", json!({"mention":mention}));
            assert_eq!(error.code, ErrorCode::Conflict);
            before = second;
        }
    }
}

#[test]
fn ers_005_repeated_registration_names_the_entity_and_the_next_step() {
    let sheet = Sheet::new(&NAMES[..1], true);
    let id = sheet.register(NAMES[0]);
    let signed = decisions(&sheet).len();
    for source in [Source::Model, Source::Rule] {
        let mention = sheet.mention(NAMES[0], source).id;
        let error = refused(&sheet, "entity.create", json!({"mention":mention}));
        assert_eq!(error.code, ErrorCode::Conflict);
        assert!(error.message.contains(&id), "{}", error.message);
        assert!(error.message.contains("已经登记"), "{}", error.message);
        assert_eq!(
            error.advice.as_ref().unwrap().code,
            "entity.already_registered"
        );
        assert_eq!(
            advice_param(&error, "entity_id").as_deref(),
            Some(id.as_str())
        );
    }
    assert_eq!(decisions(&sheet).len(), signed);
}

/// 提及没了又以原编号回来：换了代次的规则重抽、撤销词表都是这一类。
#[test]
fn ers_005_mention_that_went_away_and_came_back_can_be_registered_again() {
    let sheet = Sheet::new(&NAMES[..1], false);
    dictionary(&sheet, true);
    let id = sheet.register_from(NAMES[0], Source::Rule);
    dictionary(&sheet, false);
    sheet.revoke();
    assert!(sheet.people().is_empty());
    let gone = refused(&sheet, "entity.confirm", json!({"id":id}));
    assert_eq!(gone.advice.as_ref().unwrap().code, "entity.retired");
    assert_eq!(advice_param(&gone, "next").as_deref(), Some("unrecognized"));
    dictionary(&sheet, true);
    sheet.rerun();
    assert_eq!(
        sheet.people(),
        [id.clone()].into(),
        "自己回来的还是原来那个"
    );
    sheet.assert_alive(&id, "词典恢复之后");
    let error = refused(
        &sheet,
        "entity.create",
        json!({"mention":sheet.mention(NAMES[0], Source::Rule).id}),
    );
    assert_eq!(
        error.advice.as_ref().unwrap().code,
        "entity.already_registered"
    );
}

/// 旧版把实体弄丢、内容和代次都没变：不重抽也能登记；之后再重抽，一处仍只有一个人。
#[test]
fn ers_005_new_registration_and_later_reextract_leave_one_person() {
    for dictionary in [false, true] {
        let sheet = Sheet::new(&NAMES[..1], dictionary);
        let old = sheet.register(NAMES[0]);
        let mention = sheet.mention(NAMES[0], Source::Model);
        sheet.touch(&mention.id, "confidence=0.61");
        retire_as_older_version(&sheet, &old);
        assert!(sheet.people().is_empty());
        let created = sheet
            .engine
            .run_command("entity.create", json!({"mention":mention.id}))
            .unwrap();
        let new = created.data["basis_entity_ids"][0]
            .as_str()
            .unwrap()
            .to_owned();
        let notice = sheet.engine.take_advice();
        assert!(
            notice
                .iter()
                .any(|a| a.code == "entity.superseded_registration"
                    && a.message
                        .starts_with(&format!("原来登记的 {old} 本来还能找回"))),
            "{notice:?}"
        );
        assert_eq!(sheet.people(), [new.clone()].into());
        ok(&sheet.engine, "entity.confirm", json!({"id":new}));
        ok(&sheet.engine, "extract.run", json!({"doc":sheet.doc}));
        sheet.publish();
        assert_eq!(sheet.people(), [new.clone()].into(), "一处不许冒出两个人");
        sheet.assert_alive(&new, "再重抽");
    }
}

/// 旧版发布后留下的派生状态：证据与实体都退役，决定仍在。
fn retire_as_older_version(sheet: &Sheet, id: &str) {
    write_tx(&sheet.project.session, |tx| {
        tx.execute(
            "UPDATE ers_entity_mention SET deleted=1,effective_entity_id=NULL WHERE basis_entity_id=?1",
            &[id.into()],
        )?;
        tx.execute("UPDATE ers_entity SET deleted=1 WHERE id=?1", &[id.into()])?;
        Ok::<_, SqlError>(())
    });
}

#[test]
fn ers_005_decisions_on_a_retired_entity_are_refused_and_leave_no_record() {
    let mut sheet = Sheet::new(&NAMES[..3], false);
    let ids = [0, 1].map(|n| sheet.register(NAMES[n]));
    let alias = sheet.mention(NAMES[2], Source::Model).id;
    let added = ok(
        &sheet.engine,
        "entity.alias-add",
        json!({"id":ids[0],"mention":alias}),
    );
    reparse(&mut sheet, 2, &NAMES[..3]);
    let live = sheet.register(NAMES[2]);
    let mention = sheet.mention(NAMES[0], Source::Model).id;
    let signed = decisions(&sheet).len();
    for (command, args) in [
        ("entity.confirm", json!({"id":ids[0]})),
        ("entity.reject", json!({"id":ids[0]})),
        ("entity.merge", json!({"a":ids[0],"b":ids[1]})),
        ("entity.merge", json!({"a":live,"b":ids[0]})),
        ("entity.cannot-link", json!({"a":live,"b":ids[0]})),
        ("entity.alias-add", json!({"id":ids[0],"mention":alias})),
        ("entity.split", json!({"id":ids[0],"mention":[mention]})),
    ] {
        let error = refused(&sheet, command, args);
        assert_eq!(error.code, ErrorCode::Conflict, "{command}");
        assert!(
            error.message.contains("这个实体已经失效") && error.message.contains(&ids[0]),
            "{command}: {}",
            error.message
        );
        assert_eq!(error.advice.as_ref().unwrap().code, "entity.retired");
        assert_eq!(advice_param(&error, "next").as_deref(), Some("register"));
        assert_eq!(advice_param(&error, "mention_id"), Some(mention.clone()));
        assert_eq!(decisions(&sheet).len(), signed, "{command} 不许留下决定");
    }
    // 撤销以前的决定照旧能做。
    ok(
        &sheet.engine,
        "entity.alias-remove",
        json!({"id":ids[0],"alias":added["alias_id"]}),
    );
    // 照提示登记能成。
    sheet.register(NAMES[0]);
}

#[test]
fn ers_005_decision_on_a_recoverable_entity_points_at_reextraction() {
    let sheet = Sheet::new(&NAMES[..1], false);
    let id = sheet.register(NAMES[0]);
    let mention = sheet.mention(NAMES[0], Source::Model);
    sheet.touch(&mention.id, "confidence=0.61");
    retire_as_older_version(&sheet, &id);
    let error = refused(&sheet, "entity.confirm", json!({"id":id}));
    assert_eq!(advice_param(&error, "next").as_deref(), Some("reextract"));
    assert_eq!(advice_param(&error, "document_id"), Some(sheet.doc.clone()));
    ok(&sheet.engine, "extract.run", json!({"doc":sheet.doc}));
    ok(&sheet.engine, "entity.confirm", json!({"id":id}));
}

/// 判断和入队在同一个写事务里核一次：确认之后、动手之前才登记的人不会被弄没；入队之后不许再登记。
#[test]
fn ext_010_registration_after_the_confirmation_is_never_lost() {
    let sheet = Sheet::new(&NAMES[..3], false);
    write_tx(&sheet.project.session, |tx| {
        // xtask-allow(R1): 测试夹具不真的解析，只把建资料时排的那条任务置为做完
        tx.execute("UPDATE job_task SET state='done'", &[])
    });
    let held = |code: Option<&str>| {
        let reply = sheet
            .engine
            .run_command(
                "doc.reparse",
                json!({"document":sheet.doc,"registered_confirmation":code}),
            )
            .unwrap();
        assert_eq!(reply.error.map(|error| error.code), Some(ErrorCode::Usage));
        reply.data["registered_loss"]["held"].clone()
    };
    let first = sheet.register(NAMES[0]);
    let seen = held(None);
    assert_eq!(seen["entities"], 1);
    let code = seen["confirmation"].as_str().unwrap().to_owned();
    // 看过名单之后又登记了一个：旧代号不算数，重新列出来，一个都没弄没。
    let second = sheet.register(NAMES[1]);
    let again = held(Some(&code));
    assert_eq!(again["entities"], 2);
    assert_ne!(again["confirmation"], seen["confirmation"]);
    assert_eq!(sheet.people(), [first.clone(), second.clone()].into());
    // 名单没变才入队。测试环境没有沙箱，任务留在队列里，旧结果照常可用。
    let queued = sheet
        .engine
        .run_command(
            "doc.reparse",
            json!({"document":sheet.doc,"registered_confirmation":again["confirmation"]}),
        )
        .unwrap();
    assert!(
        queued.data.get("registered_loss").is_none(),
        "{}",
        queued.data
    );
    assert_eq!(sheet.people(), [first, second].into());
    let signed = decisions(&sheet).len();
    let mention = sheet.mention(NAMES[2], Source::Model).id;
    let error = refused(&sheet, "entity.create", json!({"mention":mention}));
    assert_eq!(error.advice.unwrap().code, "entity.document_unsettled");
    assert_eq!(decisions(&sheet).len(), signed);
}

/// 同名在一份里本来就写了两处，登记的那处没了：不许说成“挪到了”另一处。
#[test]
fn ext_010_a_name_already_written_elsewhere_is_not_where_it_moved() {
    let mut sheet = Sheet::new(&[NAMES[0], NAMES[1], NAMES[0]], false);
    let places: Vec<_> = sheet.mentions().into_iter().collect();
    let first = &sheet.cells[0].1;
    let mention = places.iter().find(|m| m.block_id == *first).unwrap();
    let created = ok(
        &sheet.engine,
        "entity.create",
        json!({"mention":mention.id}),
    );
    let id = created["basis_entity_ids"][0].as_str().unwrap().to_owned();
    reparse(&mut sheet, 2, &[NAMES[2], NAMES[1], NAMES[0]]);
    let shown = sheet.show(&id);
    assert_eq!(shown["entity"]["retired"], true);
    assert_eq!(
        shown["recovery"][0]["action"], "find",
        "{}",
        shown["recovery"]
    );
    // 真的只挪了位置：旧的一处没了、新的一处才出现。
    let mut sheet = Sheet::new(&NAMES[..2], false);
    let id = sheet.register(NAMES[0]);
    reparse(&mut sheet, 2, &[NAMES[2], NAMES[1], NAMES[0]]);
    let shown = sheet.show(&id);
    assert_eq!(
        shown["recovery"][0]["action"], "register",
        "{}",
        shown["recovery"]
    );
    assert_eq!(shown["recovery"][0]["moved"], true);
}

// xtask-allow(R1): 测试夹具要直接摆出任务的状态
const NEWEST: &str = "FROM job_task WHERE kind='parse' ORDER BY generation DESC LIMIT 1"; // xtask-allow(R1): 同上

/// 排一个更新的一代，直接置成 `state`：测试夹具不真的解析。
fn new_generation(sheet: &Sheet, state: &str) {
    write_tx(&sheet.project.session, |tx| {
        // xtask-allow(R1): 建资料时排的那条置为做完，新排的一代才会是最新的
        tx.execute("UPDATE job_task SET state='done'", &[])?;
        crate::modules::parse::requeue_document(tx, &sheet.doc)?;
        let newest = format!("task_id=(SELECT task_id {NEWEST})");
        // xtask-allow(R1): 测试夹具要直接摆出任务的状态
        let update = format!("UPDATE job_task SET state=?1 WHERE {newest}");
        tx.execute(&update, &[state.into()])
    });
}

fn newest_state(sheet: &Sheet) -> String {
    write_tx(&sheet.project.session, |tx| {
        tx.query_view()
            .query_row(&format!("SELECT state {NEWEST}"), &[], |row| {
                row.get_text(0)
            })
    })
}

/// 重试失败的一代成功后同样换掉还在用的旧一代：两条重试命令都先问，没有确认就不入队。
#[test]
fn ext_010_retrying_a_failed_reparse_asks_first() {
    for (command, args) in [
        ("parse.run", json!({"retry_failed":true,"until":"none"})),
        ("pipeline.retry", json!({"segment":"parse","all":true})),
    ] {
        let sheet = Sheet::new(&NAMES[..2], false);
        let id = sheet.register(NAMES[0]);
        new_generation(&sheet, "failed");
        // 旧的一代还在用，照常能登记。
        let second = sheet.register(NAMES[1]);
        let reply = sheet.engine.run_command(command, args).unwrap();
        assert_eq!(
            newest_state(&sheet),
            "failed",
            "{command} 没有得到确认就入队了"
        );
        assert_eq!(
            reply.error.map(|error| error.code),
            Some(ErrorCode::Partial),
            "{command}"
        );
        let loss = &reply.data["registered_loss"];
        assert_eq!(loss["held"]["entities"], 2, "{command}：{loss}");
        assert!(loss["project"].is_string(), "{command}：{loss}");
        assert!(loss["held"]["items"][0]["confirmation"].is_string());
        assert_eq!(sheet.people(), [id, second].into());
    }
}

/// 重新解析以“不支持”结束时旧的一代还在用。随便哪次 `parse run` 都会自动重排这样的资料，成功后旧的就换掉了：
/// 有登记在上面的留着先问。
#[test]
fn ext_010_an_unsupported_reparse_is_not_requeued_without_asking() {
    let sheet = Sheet::new(&NAMES[..2], false);
    let id = sheet.register(NAMES[0]);
    new_generation(&sheet, "queued");
    graph::stage_unsupported(&sheet.project.session, &sheet.doc);
    // 旧的一代还在用，照常能登记。
    let second = sheet.register(NAMES[1]);
    let reply = sheet
        .engine
        .run_command("parse.run", json!({"until":"none"}))
        .unwrap();
    assert_eq!(newest_state(&sheet), "unsupported", "没有得到确认就入队了");
    assert_eq!(
        reply.error.map(|error| error.code),
        Some(ErrorCode::Partial)
    );
    let held = &reply.data["registered_loss"]["held"];
    assert_eq!(held["entities"], 2, "{held}");
    assert_eq!(sheet.people(), [id, second].into());
    // 照名单上那一份的代号确认，才重新排上。
    let code = &held["items"][0]["confirmation"];
    let args = json!({"document":sheet.doc,"registered_confirmation":code,"until":"none"});
    ok(&sheet.engine, "doc.reparse", args);
    assert_eq!(newest_state(&sheet), "queued");
}

/// 没有人工登记的照旧自动重排。
#[test]
fn prs_008_an_unsupported_reparse_without_registrations_is_requeued() {
    let sheet = Sheet::new(&NAMES[..1], false);
    new_generation(&sheet, "queued");
    graph::stage_unsupported(&sheet.project.session, &sheet.doc);
    ok(&sheet.engine, "parse.run", json!({"until":"none"}));
    assert_eq!(newest_state(&sheet), "queued");
}

/// 重新解析在等口令：推进流水线轮不到它，要说清先做哪一步。
#[test]
fn ext_010_registration_names_what_the_pending_reparse_waits_for() {
    let sheet = Sheet::new(&NAMES[..1], false);
    let mention = sheet.mention(NAMES[0], Source::Model).id;
    for (state, needs) in [
        ("queued", None),
        ("blocked", Some("password")),
        ("held", Some("resume")),
    ] {
        new_generation(&sheet, state);
        let error = refused(&sheet, "entity.create", json!({"mention":mention}));
        assert_eq!(advice_param(&error, "needs").as_deref(), needs, "{state}");
    }
}

/// 等不到的三种状态：登记、确认、驳回、合并、拆分都以退出码 4 拒绝，写明先做哪一步，不留决定。
#[test]
fn ers_005_decisions_name_the_step_that_waiting_cannot_replace() {
    for (needs, words) in [
        ("retry_extract", "上次抽取失败了"),
        ("reextract", "还没按现在的重抽"),
        ("incomplete", "没有完整读进来"),
    ] {
        let sheet = Sheet::new(&[NAMES[0], NAMES[1], NAMES[2], "顾明远"], false);
        let ids = [0, 1].map(|n| sheet.register(NAMES[n]));
        let root = merge(&sheet, &ids[0], &ids[1]);
        let part = person_mentions(&sheet, NAMES[1]);
        let free = sheet.mention("顾明远", Source::Model).id;
        let third = sheet.register(NAMES[2]);
        match needs {
            "retry_extract" => write_tx(&sheet.project.session, |tx| {
                // xtask-allow(R1): 测试夹具要直接摆出任务的状态
                let failed = "UPDATE job_task SET state='failed' WHERE kind='extract'";
                tx.execute(failed, &[])?;
                Ok::<_, SqlError>(())
            }),
            "reextract" => {
                let path = sheet.project.env.root().join("people.dict.toml");
                ok(
                    &sheet.engine,
                    "dict.import",
                    json!({"path":path,"to_project":true}),
                );
            }
            _ => write_tx(&sheet.project.session, |tx| {
                // xtask-allow(R1): 测试夹具要直接摆出没抽全的状态
                tx.execute("UPDATE ext_doc_state SET truncated=1", &[])?;
                Ok::<_, SqlError>(())
            }),
        }
        let signed = decisions(&sheet).len();
        for (command, args) in [
            ("entity.create", json!({"mention":free})),
            ("entity.confirm", json!({"id":root})),
            ("entity.reject", json!({"id":root})),
            ("entity.merge", json!({"a":root,"b":third})),
            ("entity.split", json!({"id":root,"mention":part})),
        ] {
            let error = refused(&sheet, command, args);
            assert_eq!(
                error.code.exit_code(),
                4,
                "{needs} {command}：{}",
                error.message
            );
            assert!(
                error.message.contains(words),
                "{command}：{}",
                error.message
            );
            assert_eq!(
                advice_param(&error, "needs").as_deref(),
                Some(needs),
                "{command}"
            );
            assert_eq!(advice_param(&error, "document_id"), Some(sheet.doc.clone()));
        }
        assert_eq!(decisions(&sheet).len(), signed, "{needs}：不许留下决定");
    }
}

/// 拆分出来的一方失效之后，也要写明怎么接回。
#[test]
fn ers_005_retired_split_side_shows_how_to_register_again() {
    let mut sheet = Sheet::new(&NAMES[..2], false);
    let ids = [0, 1].map(|n| sheet.register(NAMES[n]));
    let root = merge(&sheet, &ids[0], &ids[1]);
    let side = split(&sheet, &root, &person_mentions(&sheet, NAMES[1]));
    reparse(&mut sheet, 2, &NAMES[..2]);
    let shown = sheet.show(&side);
    assert_eq!(shown["entity"]["retired"], true);
    assert_eq!(shown["entity"]["identity_kind"], "manual_partition");
    assert_eq!(shown["recovery"][0]["action"], "register", "{shown}");
    assert_eq!(
        shown["recovery"][0]["mention_id"],
        sheet.mention(NAMES[1], Source::Model).id
    );
    assert!(shown["recovery_project"].is_string());
}
