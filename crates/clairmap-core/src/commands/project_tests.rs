//! 项目命令的测试（PRJ-001–PRJ-006、SEC-011、LOG-008）：经 `Engine::run_command` 执行，覆盖参数校验、错误码、
//! 当前项目与 `--project` 覆盖、转正、归档、删除确认与销毁记录。模块内部的细节测试在 `modules/project/manage_tests.rs`。

use clairmap_contracts::cli::ErrorCode;
use clairmap_contracts::project::{
    DestroyedProject, ProjectDetail, ProjectList, ProjectSetResult, ProjectSource,
    ProjectStateResult, ProjectStatus, ProjectUseResult,
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::*;
use crate::Engine;
use crate::runtime::test_support::Env;

fn run_value(engine: &Engine, name: &str, params: Value) -> Result<Value, CommandError> {
    let reply = engine.run_command(name, params)?;
    assert!(reply.error.is_none(), "{name}：{:?}", reply.error);
    Ok(reply.data)
}

fn run<T: DeserializeOwned>(engine: &Engine, name: &str, params: Value) -> Result<T, CommandError> {
    run_value(engine, name, params).map(|data| serde_json::from_value(data).expect("输出符合契约"))
}

fn ok<T: DeserializeOwned>(engine: &Engine, name: &str, params: Value) -> T {
    run(engine, name, params).unwrap_or_else(|error| panic!("{name} 应成功：{error}"))
}

fn fail(engine: &Engine, name: &str, params: Value) -> CommandError {
    match engine.run_command(name, params) {
        Err(error) => error,
        Ok(reply) => panic!("{name} 应失败：{:?}", reply.data),
    }
}

const COMPANY: &str = "临澜示例科技有限公司";

fn create(engine: &Engine, company: &str, short: &str) -> ProjectDetail {
    ok(
        engine,
        "project.create",
        json!({ "company_name": company, "short_name": short }),
    )
}

fn list(engine: &Engine) -> ProjectList {
    ok(engine, "project.list", json!({}))
}

fn show(engine: &Engine, project: Option<&str>) -> ProjectDetail {
    let params = project.map_or_else(|| json!({}), |project| json!({ "project": project }));
    ok(engine, "project.show", params)
}

// ---------------------------------------------------------------------------------------------
// PRJ-002
// ---------------------------------------------------------------------------------------------

#[test]
fn prj_002_create_requires_company_and_short_name_and_validates_the_rest() {
    let env = Env::new();
    let engine = env.engine();
    for params in [
        json!({}),
        json!({ "company_name": COMPANY }),
        json!({ "short_name": "临澜科技" }),
        json!({ "company_name": COMPANY, "short_name": "临澜科技", "bogus": 1 }),
    ] {
        let error = fail(&engine, "project.create", params);
        assert_eq!(error.code, ErrorCode::Usage);
    }
    // 空白的必填项与非法的信用代码、日期：用法错误，只说字段名，不回显输入。
    let blank = fail(
        &engine,
        "project.create",
        json!({ "company_name": "   ", "short_name": "临澜科技" }),
    );
    assert_eq!(blank.code, ErrorCode::Usage);
    assert!(blank.message.contains("company_name"), "{}", blank.message);
    let bad_code = fail(
        &engine,
        "project.create",
        json!({ "company_name": COMPANY, "short_name": "临澜科技", "uscc": "91350100M000100Y44" }),
    );
    assert_eq!(bad_code.code, ErrorCode::Usage);
    assert!(bad_code.message.contains("uscc") && bad_code.message.contains("校验位"));
    assert!(
        !bad_code.message.contains("91350100M000100Y44"),
        "不得回显输入"
    );
    let bad_date = fail(
        &engine,
        "project.create",
        json!({ "company_name": COMPANY, "short_name": "临澜科技", "period_end": "2026-13-01" }),
    );
    assert_eq!(bad_date.code, ErrorCode::Usage);
    assert_eq!(
        list(&engine).projects.len(),
        1,
        "失败的创建没有留下任何项目"
    );

    let created = create(&engine, COMPANY, "临澜科技");
    assert_eq!(created.status, ProjectStatus::Active);
    assert!(!created.is_default);
    assert_eq!(created.company_name.as_deref(), Some(COMPANY));
    assert_eq!(created.project_name.as_deref(), Some("临澜科技"));
    assert!(!created.created_at.is_empty());
    assert!(created.updated_at.is_none(), "创建不算修改");
}

#[test]
fn prj_002_a_duplicate_company_and_project_name_is_a_conflict_that_names_the_existing_project() {
    let env = Env::new();
    let engine = env.engine();
    let first = create(&engine, "沃尔玛（中国）投资有限公司", "沃尔玛");
    let error = fail(
        &engine,
        "project.create",
        json!({ "company_name": "  沃尔玛(中国)投资有限公司 ", "short_name": "沃尔玛" }),
    );
    assert_eq!(error.code, ErrorCode::Conflict);
    assert!(error.message.contains(&first.id), "{}", error.message);
    assert!(error.hint.is_some());
    assert!(
        !error.message.contains("沃尔玛"),
        "错误信息只给已有项目的 ID，不含名称：{}",
        error.message
    );
    // 同一公司可以建多个项目，只要项目名称不同。
    let second: ProjectDetail = ok(
        &engine,
        "project.create",
        json!({
            "company_name": "沃尔玛（中国）投资有限公司",
            "short_name": "沃尔玛",
            "project_name": "2026 年红队演练",
            "alias": ["WMT", "沃尔玛中国"],
            "tag": ["红队"],
            "uscc": "91350100M000100Y43",
        }),
    );
    assert_ne!(second.id, first.id);
    assert_eq!(second.aliases, ["WMT", "沃尔玛中国"]);
    assert_eq!(second.tags, ["红队"]);
    assert_eq!(second.uscc.as_deref(), Some("91350100M000100Y43"));
    assert_eq!(list(&engine).projects.len(), 3);
}

// ---------------------------------------------------------------------------------------------
// PRJ-004
// ---------------------------------------------------------------------------------------------

#[test]
fn prj_004_project_use_persists_and_the_project_argument_overrides_it() {
    let env = Env::new();
    let engine = env.engine();
    let a = create(&engine, "甲公司", "甲");
    let b = create(&engine, "乙公司", "乙");

    // 什么都没设置：当前项目是默认项目。
    let before = list(&engine);
    assert_eq!(before.current_source, Some(ProjectSource::Default));
    let default = before
        .projects
        .iter()
        .find(|project| project.is_default)
        .expect("默认项目")
        .clone();
    assert_eq!(before.current_id.as_deref(), Some(default.id.as_str()));
    assert!(show(&engine, None).is_default);

    // project use：没有 --project 的命令作用于它；换一个引擎实例（相当于下一次命令行调用）也一样。
    let used: ProjectUseResult = ok(&engine, "project.use", json!({ "project": "甲" }));
    assert_eq!(used.project.id, a.id);
    assert!(used.previous_id.is_none() && used.project.current);
    let next = env.engine();
    assert_eq!(show(&next, None).id, a.id);
    assert!(show(&next, None).current);
    let listing = list(&next);
    assert_eq!(listing.current_id.as_deref(), Some(a.id.as_str()));
    assert_eq!(listing.current_source, Some(ProjectSource::Context));
    assert_eq!(
        listing
            .projects
            .iter()
            .filter(|project| project.current)
            .count(),
        1
    );

    // --project 临时覆盖，不改变上下文。
    let overridden = show(&next, Some(&b.id));
    assert_eq!(overridden.id, b.id);
    assert!(!overridden.current, "B 不是当前项目，只是这次命令作用于它");
    assert_eq!(show(&next, None).id, a.id);
    // 按名称、按 ID 前缀都能指定。
    assert_eq!(show(&next, Some("乙")).id, b.id);
    assert_eq!(show(&next, Some(&b.id[..20])).id, b.id);

    // 写命令同样遵守：没有 --project 时改的是当前项目 A，指定 --project 时改的是 B。
    let set_current: ProjectSetResult = ok(
        &next,
        "project.set",
        json!({ "remark": "给当前项目的备注" }),
    );
    assert_eq!(set_current.project.id, a.id);
    let set_other: ProjectSetResult = ok(
        &next,
        "project.set",
        json!({ "project": b.id, "remark": "给 B 的备注" }),
    );
    assert_eq!(set_other.project.id, b.id);
    assert_eq!(
        show(&next, Some(&a.id)).remark.as_deref(),
        Some("给当前项目的备注")
    );
    assert_eq!(
        show(&next, Some(&b.id)).remark.as_deref(),
        Some("给 B 的备注")
    );
    assert!(
        show(&next, Some(&default.id)).remark.is_none(),
        "默认项目没有被改动"
    );

    // 第二次 use 返回之前的项目；不存在的项目报 NOT_FOUND 且上下文不变。
    let used: ProjectUseResult = ok(&next, "project.use", json!({ "project": b.id }));
    assert_eq!(used.previous_id.as_deref(), Some(a.id.as_str()));
    let missing = fail(&next, "project.use", json!({ "project": "不存在的项目" }));
    assert_eq!(missing.code, ErrorCode::NotFound);
    assert_eq!(show(&next, None).id, b.id);
    // 含糊的名称报冲突，并列出候选 ID。
    create(&next, "甲公司", "甲二");
    let ambiguous = fail(&next, "project.show", json!({ "project": "甲公司" }));
    assert_eq!(ambiguous.code, ErrorCode::Conflict);
    assert!(ambiguous.message.contains(&a.id), "{}", ambiguous.message);
    let empty = fail(&next, "project.show", json!({ "project": "  " }));
    assert_eq!(empty.code, ErrorCode::Usage);
}

#[test]
fn prj_004_deleting_the_current_project_falls_back_to_the_default() {
    let env = Env::new();
    let engine = env.engine();
    let a = create(&engine, "甲公司", "甲");
    ok::<ProjectUseResult>(&engine, "project.use", json!({ "project": a.id }));
    assert_eq!(show(&engine, None).id, a.id);
    ok::<DestroyedProject>(
        &engine,
        "project.delete",
        json!({ "project": a.id, "yes": true }),
    );
    let now = show(&engine, None);
    assert!(now.is_default, "上下文随项目一起清除，回到默认项目");
    assert_eq!(list(&engine).current_source, Some(ProjectSource::Default));
}

// ---------------------------------------------------------------------------------------------
// PRJ-001、PRJ-005
// ---------------------------------------------------------------------------------------------

#[test]
fn prj_001_the_default_project_is_promoted_by_filling_the_names_and_cannot_be_deleted() {
    let env = Env::new();
    let engine = env.engine();
    let default = show(&engine, None);
    assert!(default.is_default && default.company_name.is_none());

    // 删除默认项目：被策略拒绝（DENIED），即使带了 --yes。
    let denied = fail(
        &engine,
        "project.delete",
        json!({ "project": default.id, "yes": true }),
    );
    assert_eq!(denied.code, ErrorCode::Denied);
    assert!(
        denied
            .hint
            .as_deref()
            .is_some_and(|hint| hint.contains("project set"))
    );
    assert!(show(&engine, Some(&default.id)).is_default, "默认项目还在");

    // 补全公司全称与简称：转正，ID 不变；系统随即新建一个空的默认项目。
    let promoted: ProjectSetResult = ok(
        &engine,
        "project.set",
        json!({ "company_name": COMPANY, "short_name": "临澜科技" }),
    );
    assert!(promoted.promoted);
    assert_eq!(promoted.project.id, default.id);
    assert!(!promoted.project.is_default);
    assert_eq!(promoted.project.project_name.as_deref(), Some("临澜科技"));
    let new_default = promoted.new_default_id.expect("新的默认项目");
    assert_ne!(new_default, default.id);
    let listing = list(&engine);
    assert_eq!(listing.projects.len(), 2);
    let created = listing
        .projects
        .iter()
        .find(|project| project.id == new_default)
        .expect("新默认项目在列表里");
    assert!(created.is_default && created.company_name.is_none());
    assert_eq!(
        listing.current_id.as_deref(),
        Some(new_default.as_str()),
        "没有设定过上下文时，当前项目是（新的）默认项目"
    );

    // 修改后的名称立即可用于选择；旧 ID 所指的仍是同一个项目。
    assert_eq!(show(&engine, Some("临澜科技")).id, default.id);

    // 转正后的项目是普通项目：可以改名、可以删除。
    let renamed: ProjectSetResult = ok(
        &engine,
        "project.set",
        json!({ "project": default.id, "short_name": "临澜" }),
    );
    assert_eq!(renamed.changed, ["short_name"]);
    assert!(!renamed.promoted);
    ok::<DestroyedProject>(
        &engine,
        "project.delete",
        json!({ "project": default.id, "yes": true }),
    );
}

#[test]
fn prj_005_set_validates_input_and_reports_nothing_to_change_as_usage() {
    let env = Env::new();
    let engine = env.engine();
    create(&engine, "甲公司", "甲");
    let none = fail(&engine, "project.set", json!({ "project": "甲" }));
    assert_eq!(none.code, ErrorCode::Usage);
    assert!(none.message.contains("没有给出"), "{}", none.message);
    let bad = fail(
        &engine,
        "project.set",
        json!({ "project": "甲", "uscc": "123" }),
    );
    assert_eq!(bad.code, ErrorCode::Usage);
    let required = fail(
        &engine,
        "project.set",
        json!({ "project": "甲", "company_name": "" }),
    );
    assert_eq!(required.code, ErrorCode::Usage);
    assert!(required.message.contains("company_name"));
    // 没有变化：成功，changed 为空，不写库。
    let same: ProjectSetResult = ok(
        &engine,
        "project.set",
        json!({ "project": "甲", "company_name": "甲公司", "tag_remove": ["没有这个标签"] }),
    );
    assert!(same.changed.is_empty() && !same.promoted);
    // 增删别名与标签。
    let changed: ProjectSetResult = ok(
        &engine,
        "project.set",
        json!({ "project": "甲", "alias_add": ["甲方"], "tag_add": ["一", "二"] }),
    );
    assert_eq!(changed.changed, ["aliases", "tags"]);
    assert_eq!(changed.project.aliases, ["甲方"]);
    assert_eq!(changed.project.tags, ["一", "二"]);
    let removed: ProjectSetResult = ok(
        &engine,
        "project.set",
        json!({ "project": "甲", "tag_remove": ["二"] }),
    );
    assert_eq!(removed.project.tags, ["一"]);
    // 同一个标签既加又删是矛盾的请求。
    let both = fail(
        &engine,
        "project.set",
        json!({ "project": "甲", "tag_add": ["三"], "tag_remove": ["三"] }),
    );
    assert_eq!(both.code, ErrorCode::Usage);
    assert_eq!(
        show(&engine, Some("甲方")).short_name.as_deref(),
        Some("甲"),
        "别名可用来选择项目"
    );
}

// ---------------------------------------------------------------------------------------------
// PRJ-006
// ---------------------------------------------------------------------------------------------

#[test]
fn prj_006_archive_makes_the_project_read_only_with_a_denied_error_and_unarchive_restores_it() {
    let env = Env::new();
    let engine = env.engine();
    let a = create(&engine, "甲公司", "甲");
    let archived: ProjectStateResult = ok(&engine, "project.archive", json!({ "project": "甲" }));
    assert!(archived.changed && archived.project.status == ProjectStatus::Archived);

    // 写被拒绝：DENIED，错误信息指明是归档，提示怎么恢复。
    let rejected = fail(
        &engine,
        "project.set",
        json!({ "project": a.id, "remark": "归档后改备注" }),
    );
    assert_eq!(rejected.code, ErrorCode::Denied);
    assert!(rejected.message.contains("已归档"), "{}", rejected.message);
    assert!(
        rejected
            .hint
            .as_deref()
            .is_some_and(|hint| hint.contains("unarchive"))
    );
    assert_eq!(rejected.code.exit_code(), 5);

    // 读不受影响：show、list 都能看到，状态是 archived；也可以设为当前项目。
    assert_eq!(show(&engine, Some(&a.id)).status, ProjectStatus::Archived);
    assert_eq!(
        list(&engine)
            .projects
            .iter()
            .find(|project| project.id == a.id)
            .map(|project| project.status),
        Some(ProjectStatus::Archived)
    );
    ok::<ProjectUseResult>(&engine, "project.use", json!({ "project": a.id }));

    // 重复归档不报错，只是没有变化。
    let again: ProjectStateResult = ok(&engine, "project.archive", json!({ "project": a.id }));
    assert!(!again.changed);

    let restored: ProjectStateResult = ok(&engine, "project.unarchive", json!({}));
    assert!(restored.changed && restored.project.status == ProjectStatus::Active);
    assert_eq!(restored.project.id, a.id, "没有 --project 时作用于当前项目");
    ok::<ProjectSetResult>(
        &engine,
        "project.set",
        json!({ "remark": "恢复后可以改了" }),
    );
    let idle: ProjectStateResult = ok(&engine, "project.unarchive", json!({}));
    assert!(!idle.changed);
}

// ---------------------------------------------------------------------------------------------
// SEC-011、LOG-008
// ---------------------------------------------------------------------------------------------

#[test]
fn sec_011_delete_needs_explicit_confirmation_and_shows_what_will_be_destroyed() {
    let env = Env::new();
    let engine = env.engine();
    let a = create(&engine, COMPANY, "临澜科技");
    let dir = env.data_dir().join("projects").join(&a.id);

    // 没有 --yes：用法错误，什么都没有删。
    let unconfirmed = fail(&engine, "project.delete", json!({ "project": a.id }));
    assert_eq!(unconfirmed.code, ErrorCode::Usage);
    assert!(
        unconfirmed.message.contains("--yes"),
        "{}",
        unconfirmed.message
    );
    let explicit_no = fail(
        &engine,
        "project.delete",
        json!({ "project": a.id, "yes": false }),
    );
    assert_eq!(explicit_no.code, ErrorCode::Usage);
    assert!(dir.join("project.key").is_file());
    // 删除必须明确指定项目，不使用当前项目。
    assert_eq!(
        fail(&engine, "project.delete", json!({ "yes": true })).code,
        ErrorCode::Usage
    );

    // 确认内容：被删除的项目、规模与后果；默认项目与不存在的项目在这里就报错，不再询问。
    let confirmation = engine
        .confirmation("project.delete", json!({ "project": "临澜科技" }))
        .expect("确认内容")
        .expect("破坏性命令有确认内容");
    let text = &confirmation.text;
    for part in [COMPANY, "临澜科技", &a.id, "不可恢复", "加密对象"] {
        assert!(text.contains(part), "确认文本缺少 {part}：{text}");
    }
    // 确认之后要执行的参数把用户给的名称固定为解析出的完整项目 ID（RUN-13）。
    assert_eq!(
        confirmation.params,
        json!({ "project": a.id, "yes": false })
    );
    assert!(
        engine
            .confirmation("project.show", json!({}))
            .expect("查询")
            .is_none()
    );
    let default_id = list(&engine)
        .projects
        .iter()
        .find(|project| project.is_default)
        .expect("默认项目")
        .id
        .clone();
    let denied = engine
        .confirmation("project.delete", json!({ "project": default_id }))
        .expect_err("默认项目不必再询问");
    assert_eq!(denied.code, ErrorCode::Denied);
    assert_eq!(
        engine
            .confirmation("project.delete", json!({ "project": "没有这个项目" }))
            .expect_err("不存在")
            .code,
        ErrorCode::NotFound
    );
    assert!(dir.join("project.key").is_file(), "询问不改变任何东西");

    // 删除：目录与 project.key 都不存在，注册表里没有了，销毁记录在。
    std::fs::create_dir_all(dir.join("objects")).expect("objects");
    std::fs::write(dir.join("objects").join("o1"), b"12345").expect("对象");
    let destroyed: DestroyedProject = ok(
        &engine,
        "project.delete",
        json!({ "project": a.id, "yes": true }),
    );
    assert_eq!(destroyed.project_id, a.id);
    assert_eq!(destroyed.objects, 1);
    assert!(destroyed.files >= 3 && destroyed.bytes >= 5);
    assert_eq!(destroyed.manifest_digest.as_deref().map(str::len), Some(64));
    assert_eq!(destroyed.name_digest.as_deref().map(str::len), Some(64));
    assert!(!dir.exists() && !dir.join("project.key").exists());
    assert_eq!(
        fail(&engine, "project.show", json!({ "project": a.id })).code,
        ErrorCode::NotFound
    );
    assert!(
        list(&engine)
            .projects
            .iter()
            .all(|project| project.id != a.id)
    );

    // 销毁记录可以查到，且不含名称。
    let plain = list(&engine);
    assert!(plain.destroyed.is_empty(), "默认不列出销毁记录");
    let with_records: ProjectList = ok(&engine, "project.list", json!({ "destroyed": true }));
    assert_eq!(with_records.destroyed, vec![destroyed.clone()]);
    let text = serde_json::to_string(&with_records.destroyed).expect("序列化");
    assert!(
        !text.contains("临澜") && !text.contains("示例科技"),
        "{text}"
    );
    // 重复删除：已经不存在。
    assert_eq!(
        fail(
            &engine,
            "project.delete",
            json!({ "project": a.id, "yes": true })
        )
        .code,
        ErrorCode::NotFound
    );
}

#[test]
fn sec_011_an_archived_project_can_be_deleted_and_the_events_carry_no_names() {
    let env = Env::new();
    let engine = env.engine();
    let a = create(&engine, COMPANY, "临澜科技");
    ok::<ProjectStateResult>(&engine, "project.archive", json!({ "project": a.id }));
    ok::<DestroyedProject>(
        &engine,
        "project.delete",
        json!({ "project": a.id, "yes": true }),
    );
    let runtime = engine.runtime().expect("状态");
    let events = crate::modules::audit::list_events(&runtime.global).expect("读事件");
    let dump = format!("{events:?}");
    for secret in ["临澜", COMPANY] {
        assert!(!dump.contains(secret), "审计事件不得含名称：{secret}");
    }
    let actions: Vec<&str> = events.iter().map(|event| event.action.as_str()).collect();
    for expected in ["project_create", "project_archive", "project_delete"] {
        assert!(actions.contains(&expected), "缺少 {expected}：{actions:?}");
    }
}

#[test]
fn sec_011_the_confirmed_parameters_pin_the_project_that_was_shown_to_the_user() {
    // 用户在终端里看着确认文本思考的这段时间里，别的进程把 A 改了名，又新建了一个叫原来名字的 B：
    // 按用户最初给的名称再解析一次会删掉 B；按确认时固定下来的 ID 执行，删的仍是用户看到并同意的 A。
    let env = Env::new();
    let engine = env.engine();
    let a = create(&engine, "甲公司", "甲");
    let confirmation = engine
        .confirmation("project.delete", json!({ "project": "甲" }))
        .expect("确认内容")
        .expect("有确认内容");
    assert!(confirmation.text.contains(&a.id));

    ok::<ProjectSetResult>(
        &engine,
        "project.set",
        json!({ "project": a.id, "short_name": "改名后的甲", "project_name": "改名后的甲" }),
    );
    let b = create(&engine, "另一家公司", "甲");
    // 用户最初给的名称现在指向 B。
    assert_eq!(show(&engine, Some("甲")).id, b.id);

    let mut pinned = confirmation.params.clone();
    pinned["yes"] = json!(true);
    let destroyed: DestroyedProject = ok(&engine, "project.delete", pinned);
    assert_eq!(destroyed.project_id, a.id, "删的是确认时看到的 A");
    let ids: Vec<String> = list(&engine)
        .projects
        .iter()
        .map(|project| project.id.clone())
        .collect();
    assert!(ids.contains(&b.id) && !ids.contains(&a.id), "B 完好");
}

#[test]
fn sec_011_a_project_stuck_halfway_is_reported_explicitly_and_other_commands_keep_working() {
    // 删除被占用挡住（RUN-01）：别的命令与别的项目照常，针对卡住的项目得到明确的错误而不是“找不到”。
    let env = Env::new();
    let engine = env.engine();
    let a = create(&engine, "甲公司", "甲");
    let b = create(&engine, "乙公司", "乙");
    {
        let runtime = engine.runtime().expect("状态");
        crate::modules::project::set_state_for_tests(
            &runtime.global,
            &a.id,
            crate::modules::project::ProjectState::Deleting,
        )
        .expect("模拟卡在删除的第二阶段");
    }
    // 引擎已经加载（启动恢复在加载时做过），所以它停在 deleting；命令层只看注册表里的状态。
    // 真正被占用而恢复失败的端到端情形见 `modules/project/recovery_tests.rs`。
    let selected = fail(&engine, "project.show", json!({ "project": a.id }));
    assert_eq!(selected.code, ErrorCode::Conflict, "{}", selected.message);
    assert!(
        selected.message.contains(&a.id) && selected.message.contains("删除"),
        "{}",
        selected.message
    );
    assert_eq!(show(&engine, Some(&b.id)).id, b.id);
    let listed = list(&engine);
    let stuck = listed
        .projects
        .iter()
        .find(|project| project.id == a.id)
        .expect("列表里仍能看到它");
    assert_eq!(stuck.status, ProjectStatus::Deleting);
    // 按名称看不到它（它正在被删除）。
    assert_eq!(
        fail(&engine, "project.show", json!({ "project": "甲公司" })).code,
        ErrorCode::NotFound
    );
}

#[test]
fn sec_011_a_busy_database_does_not_fail_a_completed_deletion_but_the_user_is_told() {
    // 删除已经提交，只是 global.db 的 WAL 被另一个连接的读事务占着、没能截断：不算失败，提示用户（RUN-01 之外的 DB-01 后续）。
    let env = Env::new();
    let engine = env.engine();
    let a = create(&engine, COMPANY, "临澜科技");
    drop(engine.take_notices());
    let (_, _, other) = env.open_parts();
    let destroyed = other
        .read(|view| {
            // 读事务已经开始并读过数据：它的快照停在 WAL 里。
            crate::modules::project::registry_entries(view)?;
            Ok(run::<DestroyedProject>(
                &engine,
                "project.delete",
                json!({ "project": a.id, "yes": true }),
            ))
        })
        .expect("读事务")
        .expect("删除照常成功");
    assert_eq!(destroyed.project_id, a.id);
    let notices = engine.take_notices();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(
        notices[0].contains("预写日志") && notices[0].contains("占用"),
        "{}",
        notices[0]
    );
    assert!(
        !notices[0].contains(COMPANY) && !notices[0].contains("临澜"),
        "提示不含名称"
    );
    drop(other);
    // 读者走了之后，下一次删除能截断，不再提示。
    let b = create(&engine, "乙公司", "乙");
    ok::<DestroyedProject>(
        &engine,
        "project.delete",
        json!({ "project": b.id, "yes": true }),
    );
    assert!(engine.take_notices().is_empty());
}

// ---------------------------------------------------------------------------------------------
// 注册表
// ---------------------------------------------------------------------------------------------

#[test]
fn arc_007_project_commands_are_registered_with_scope_effect_and_confirmation() {
    for name in [
        "project.create",
        "project.list",
        "project.show",
        "project.stats",
        "project.use",
        "project.set",
        "project.archive",
        "project.unarchive",
        "project.delete",
    ] {
        let spec = find(name).unwrap_or_else(|| panic!("{name} 已登记"));
        assert!(spec.needs_state, "{name} 需要全局状态");
        assert!(spec.is_engine());
    }
    // 只看项目命令组：导入、批次、文档与随手记的命令也是项目作用域，在 ingest_tests.rs 里核对。
    let scoped: Vec<&str> = registry()
        .iter()
        .filter(|spec| spec.scope == Scope::Project && spec.name.starts_with("project."))
        .map(|spec| spec.name)
        .collect();
    assert_eq!(
        scoped,
        [
            "project.show",
            "project.stats",
            "project.set",
            "project.archive",
            "project.unarchive",
            "project.delete",
            "project.config-set",
            "project.config-unset"
        ]
    );
    // 项目作用域的命令都有 --project；全局的项目命令没有。
    for spec in registry()
        .iter()
        .filter(|spec| spec.scope == Scope::Project)
    {
        assert!(
            spec.args
                .iter()
                .any(|arg| arg.name == "project" && arg.kind == ArgKind::Option),
            "{} 缺少 --project",
            spec.name
        );
    }
    let delete = find("project.delete").expect("已登记");
    assert_eq!(delete.effect, Effect::Destructive);
    assert!(delete.confirm.is_some());
    assert!(
        delete
            .args
            .iter()
            .any(|arg| arg.name == "yes" && arg.kind == ArgKind::Flag)
    );
    assert!(
        delete
            .args
            .iter()
            .any(|arg| arg.name == "project" && arg.required),
        "删除必须明确指定项目"
    );
    assert_eq!(
        find("project.create").expect("已登记").audit,
        [AuditAction::ProjectCreate]
    );
    // 项目命令组中只有删除是破坏性的。
    assert_eq!(
        registry()
            .iter()
            .filter(|spec| spec.effect == Effect::Destructive && spec.name.starts_with("project."))
            .map(|spec| spec.name)
            .collect::<Vec<_>>(),
        ["project.delete"]
    );
    // 命名：MCP 工具名与本地 API 路径由规则派生。
    assert_eq!(delete.mcp_tool().as_deref(), Some("project_delete"));
    assert_eq!(delete.api_path().as_deref(), Some("/v1/project/delete"));
}

#[test]
fn arc_007_project_commands_follow_the_audit_declaration_for_each_action() {
    // 声明的审计动作都是真实会记录的：转正 / 改名 / 修改三种动作都出现在 set 的声明里。
    let set = find("project.set").expect("已登记");
    for action in [
        AuditAction::ProjectEdit,
        AuditAction::ProjectRename,
        AuditAction::ProjectPromote,
    ] {
        assert!(set.audit.contains(&action), "{action:?}");
    }
    assert_eq!(
        find("project.use").expect("已登记").audit,
        [AuditAction::ProjectUse]
    );
    assert_eq!(
        find("project.delete").expect("已登记").audit,
        [AuditAction::ProjectDelete]
    );
}

#[test]
fn prj_001_project_errors_map_to_distinct_codes_with_a_next_step() {
    use crate::modules::project::ProjectError;
    let cases = [
        (ProjectError::NotFound, ErrorCode::NotFound),
        (ProjectError::NoCurrent, ErrorCode::NotFound),
        (ProjectError::NothingToChange, ErrorCode::Usage),
        (
            ProjectError::Invalid {
                field: "uscc",
                reason: "校验位不符",
            },
            ErrorCode::Usage,
        ),
        (
            ProjectError::Duplicate {
                existing_id: "01900000-0000-7000-8000-000000000001".into(),
            },
            ErrorCode::Conflict,
        ),
        (
            ProjectError::Ambiguous {
                ids: vec!["a".into(), "b".into()],
            },
            ErrorCode::Conflict,
        ),
        (ProjectError::StateChanged, ErrorCode::Conflict),
        (
            ProjectError::Archived {
                id: "01900000-0000-7000-8000-000000000001".into(),
            },
            ErrorCode::Denied,
        ),
        (ProjectError::DefaultProtected, ErrorCode::Denied),
        (
            ProjectError::ImportRunning {
                id: "01900000-0000-7000-8000-000000000001".into(),
            },
            ErrorCode::Conflict,
        ),
        (
            ProjectError::PromotedWithoutDefault {
                source: Box::new(ProjectError::StateChanged),
            },
            ErrorCode::Conflict,
        ),
    ];
    for (error, code) in cases {
        let text = error.to_string();
        let mapped = project::command_error(error);
        assert_eq!(mapped.code, code, "{text}");
        assert!(mapped.hint.is_some(), "{text}");
        assert!(!mapped.message.is_empty());
    }
    // 转正后没能建出新的默认项目：说明转正已经生效，并告诉用户会自动补建。
    let text = ProjectError::PromotedWithoutDefault {
        source: Box::new(ProjectError::StateChanged),
    }
    .to_string();
    assert!(
        text.contains("已转为正式项目") && text.contains("自动补建"),
        "{text}"
    );
}

// REQ: PRJ-001
#[test]
fn prj_001_a_busy_project_database_is_a_retryable_conflict_and_does_not_send_the_user_to_doctor() {
    use crate::infra::db::DbError;
    use crate::modules::project::ProjectError;
    let busy = ProjectError::Db(DbError::Busy {
        path: std::path::PathBuf::from("fixture-private-directory/project.db"),
    });
    let mapped = project::command_error(busy);
    assert_eq!(mapped.code, ErrorCode::Conflict);
    assert_eq!(mapped.message, "项目库正忙，等待超时，请稍后重试。");
    let hint = mapped.hint.expect("有建议");
    assert!(
        hint.contains("后台写入") && hint.contains("稍后重试"),
        "{hint}"
    );
    assert!(
        !hint.contains("doctor"),
        "占用不是损坏，不建议运行 doctor：{hint}"
    );
    // 其余数据库错误仍建议 doctor（完整性问题、存储问题）。
    let other = project::command_error(ProjectError::Db(DbError::Integrity {
        path: std::path::PathBuf::from("project.db"),
    }));
    assert!(other.hint.expect("有建议").contains("doctor"));
}

#[test]
fn prj_006_archive_and_delete_during_a_running_import_are_conflicts_that_say_to_wait() {
    // 项目里有存活的导入（长操作的锁文件仍被持有）时，归档与删除被拒绝：CONFLICT，建议等导入结束后重试
    use crate::infra::db::OpSpec;
    use crate::modules::audit::details::batch_counts;
    use clairmap_contracts::audit::{AuditAction, Via};
    let env = Env::new();
    let engine = env.engine();
    let a = create(&engine, "甲公司", "甲");
    let runtime = engine.runtime().expect("状态");
    let db =
        crate::modules::project::open_project_db(&runtime.project_env(), &a.id).expect("项目库");
    let op = db
        .begin_op(
            OpSpec::new(AuditAction::Import, Via::Cli)
                .target("batch-live")
                .exclusive(),
        )
        .expect("开始导入");

    let archive = fail(&engine, "project.archive", json!({ "project": a.id }));
    let delete = fail(
        &engine,
        "project.delete",
        json!({ "project": a.id, "yes": true }),
    );
    for rejected in [&archive, &delete] {
        assert_eq!(rejected.code, ErrorCode::Conflict, "{rejected:?}");
        assert!(
            rejected.message.contains("正在导入"),
            "{}",
            rejected.message
        );
        assert!(
            rejected.hint.as_deref().is_some_and(
                |hint| hint.contains("等导入结束后重试") && hint.contains("确认导入进程已退出")
            ),
            "{rejected:?}"
        );
    }
    // 什么也没动：项目仍是活动的。
    assert_eq!(show(&engine, Some(&a.id)).status, ProjectStatus::Active);

    // 导入结束之后可以归档。
    op.finish(batch_counts(0, 0, 0)).expect("收尾");
    let archived: ProjectStateResult = ok(&engine, "project.archive", json!({ "project": a.id }));
    assert!(archived.changed);
}

#[test]
fn prj_006_lifecycle_lock_timeout_does_not_guess_the_lock_owner_or_expose_its_path() {
    let mapped = project::command_error(crate::modules::project::ProjectError::LockTimeout {
        path: std::path::PathBuf::from("fixture-private-directory/project.lock"),
    });
    assert_eq!(mapped.code, ErrorCode::Conflict);
    assert_eq!(
        mapped.message,
        "项目管理或后台写入仍在进行，等待超时。这次操作没有完成，请稍后重试。"
    );
    let hint = mapped.hint.as_deref().unwrap();
    assert!(hint.contains("稍后重试"));
    assert!(!hint.contains("创建或删除"));
}
