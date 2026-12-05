//! 项目管理操作的测试（PRJ-001–PRJ-006、SEC-011、LOG-008）：新建与规范化、转正、当前项目的优先级、归档只读、
//! 彻底删除与销毁记录、项目之间的隔离。命令层（参数、错误码、CLI）的测试在 `commands/project_tests.rs`。

use std::fs;
use std::sync::Arc;
use std::time::Duration;

use clairmap_contracts::audit::{AuditAction, Via};

use super::*;
use crate::infra::crypto::keystore::{KeyError, open_project_keys};
use crate::infra::db::{AuditDetail, Db, DbError, DbKind, OpSpec, OpenOptions, Param, SqlError};
use crate::modules::audit::{ChainVerdict, EventSummary, SqlAuditor, list_events, verify_chain};
use crate::runtime::test_support::Env;
use crate::runtime::{Runtime, project_error_code};

const LOCK_WAIT: Duration = Duration::from_secs(5);

fn lock(env: &Env) -> LifecycleLock {
    LifecycleLock::acquire(&env.data_dir(), LOCK_WAIT).expect("取生命周期锁")
}

fn input(company: &str, short: &str) -> NewProject {
    NewProject {
        company_name: company.to_string(),
        short_name: short.to_string(),
        ..NewProject::default()
    }
}

fn named(company: &str, short: &str, project: &str) -> NewProject {
    NewProject {
        project_name: Some(project.to_string()),
        ..input(company, short)
    }
}

fn events_of(db: &Db, action: &str) -> Vec<EventSummary> {
    list_events(db)
        .expect("读事件")
        .into_iter()
        .filter(|event| event.action == action)
        .collect()
}

fn project_ids(runtime: &Runtime) -> Vec<String> {
    list_records(&runtime.global)
        .expect("列项目")
        .into_iter()
        .map(|record| record.id)
        .collect()
}

fn project_dirs(env: &Env) -> usize {
    fs::read_dir(env.data_dir().join(PROJECTS_DIR))
        .map(|entries| entries.count())
        .unwrap_or(0)
}

fn empty_patch() -> ProjectPatch {
    ProjectPatch::default()
}

// ---------------------------------------------------------------------------------------------
// PRJ-002：新建
// ---------------------------------------------------------------------------------------------

#[test]
fn prj_002_create_stores_tidy_names_and_defaults_the_project_name_to_the_short_name() {
    let env = Env::new();
    let runtime = env.init();
    let penv = runtime.project_env();
    let lock = lock(&env);
    let record = create(
        &penv,
        &lock,
        &NewProject {
            english_name: Some(" Walmart   China ".into()),
            aliases: vec![
                "沃尔玛中国".into(),
                " 沃尔玛中国 ".into(),
                "WALMART".into(),
                "ｗａｌｍａｒｔ".into(),
            ],
            uscc: Some("91350100m000100y43".into()),
            tags: vec!["红队".into(), " 红队 ".into(), "重点".into()],
            project_type: Some("红队演练".into()),
            period_start: Some("2026-03-01".into()),
            period_end: Some("2026-04-30".into()),
            authorization: Some("SOW-2026-017".into()),
            remark: Some("第一行\n第二行".into()),
            ..input("  沃尔玛（中国）　投资有限公司 ", " 沃尔玛 ")
        },
    )
    .expect("创建");

    let attrs = &record.attrs;
    assert_eq!(
        attrs.company_name.as_deref(),
        Some("沃尔玛（中国） 投资有限公司"),
        "展示形式：去首尾空白、空白合一，全角标点保持原样"
    );
    assert_eq!(attrs.short_name.as_deref(), Some("沃尔玛"));
    assert_eq!(
        attrs.project_name.as_deref(),
        Some("沃尔玛"),
        "项目名称缺省与公司简称相同"
    );
    assert_eq!(attrs.english_name.as_deref(), Some("Walmart China"));
    assert_eq!(attrs.uscc.as_deref(), Some("91350100M000100Y43"));
    assert_eq!(attrs.project_type.as_deref(), Some("红队演练"));
    assert_eq!(attrs.period_start.as_deref(), Some("2026-03-01"));
    assert_eq!(attrs.authorization.as_deref(), Some("SOW-2026-017"));
    assert_eq!(attrs.remark.as_deref(), Some("第一行\n第二行"));
    assert_eq!(
        record.aliases,
        vec!["WALMART".to_string(), "沃尔玛中国".to_string()],
        "别名按规范化后的键去重，保留先出现的"
    );
    assert_eq!(record.tags, vec!["红队".to_string(), "重点".to_string()]);
    assert!(!record.is_default);
    assert_eq!(record.state, ProjectState::Active);

    // 目录、密钥与库都建好了；全局链记 begin 与 done，项目链记 done。
    let dir = project_dir(&env.data_dir(), &record.id);
    assert!(dir.join("project.key").is_file() && dir.join("project.db").is_file());
    let created = events_of(&runtime.global, "project_create");
    let mine: Vec<&EventSummary> = created
        .iter()
        .filter(|event| event.target.as_deref() == Some(record.id.as_str()))
        .collect();
    let phases: Vec<&str> = mine
        .iter()
        .map(|event| {
            event.detail.as_ref().expect("有 detail")["phase"]
                .as_str()
                .expect("phase")
        })
        .collect();
    assert_eq!(phases, ["begin", "done"]);
    assert!(mine.iter().all(|event| event.outcome == "success"
        && event.detail.as_ref().expect("有 detail")["is_default"] == false));
    let project_db = open_project_db(&penv, &record.id).expect("项目库");
    assert_eq!(events_of(&project_db, "project_create").len(), 1);
}

#[test]
fn prj_002_company_and_short_name_are_required_and_nothing_is_created_on_bad_input() {
    let env = Env::new();
    let runtime = env.init();
    let penv = runtime.project_env();
    let lock = lock(&env);
    let before = project_ids(&runtime);
    let events_before = runtime.audit_event_total();

    let cases: Vec<(NewProject, &str)> = vec![
        (input("", "简称"), "company_name"),
        (input("   ", "简称"), "company_name"),
        (input("公司", ""), "short_name"),
        (input("公司", "　 "), "short_name"),
        (
            NewProject {
                uscc: Some("91350100M000100Y44".into()),
                ..input("公司", "简称")
            },
            "uscc",
        ),
        (
            NewProject {
                period_start: Some("2026-02-30".into()),
                ..input("公司", "简称")
            },
            "period_start",
        ),
        (
            NewProject {
                period_start: Some("2026-05-01".into()),
                period_end: Some("2026-04-01".into()),
                ..input("公司", "简称")
            },
            "period_end",
        ),
        (
            NewProject {
                aliases: vec!["  ".into()],
                ..input("公司", "简称")
            },
            "alias",
        ),
        (input("公\u{200B}司", "简称"), "company_name"),
    ];
    for (bad, field) in cases {
        match create(&penv, &lock, &bad) {
            Err(ProjectError::Invalid { field: found, .. }) => assert_eq!(found, field),
            other => panic!("应拒绝 {field}：{other:?}"),
        }
    }
    assert_eq!(
        project_ids(&runtime),
        before,
        "输入不合规时不得登记任何东西"
    );
    assert_eq!(project_dirs(&env), 1, "也不得建出项目目录");
    assert_eq!(
        runtime.audit_event_total(),
        events_before,
        "校验失败发生在写入之前，没有事件"
    );
}

#[test]
fn prj_002_names_that_normalize_to_the_same_company_and_project_are_duplicates() {
    let env = Env::new();
    let runtime = env.init();
    let penv = runtime.project_env();
    let lock = lock(&env);
    let first =
        create(&penv, &lock, &input("沃尔玛（中国）投资有限公司", "沃尔玛")).expect("第一个");

    // 半角括号、多余空白：规范化后与第一个相同。
    for (company, short) in [
        ("沃尔玛(中国)投资有限公司", "沃尔玛"),
        ("  沃尔玛（中国）投资有限公司\u{3000}", "沃尔玛"),
        ("沃尔玛（中国）投资有限公司", " 沃尔玛 "),
    ] {
        // 第三种只是简称周围多了空白：项目名称都缺省取简称，规范化后相同。
        let attempt = create(&penv, &lock, &input(company, short));
        match attempt {
            Err(ProjectError::Duplicate { existing_id }) => assert_eq!(existing_id, first.id),
            other => panic!("{company:?}/{short:?} 应报重复：{other:?}"),
        }
    }
    // 名称中间的空白只合并、不删除：“（中国） 投资”与“（中国）投资”是两个不同的名称。
    assert!(
        create(
            &penv,
            &lock,
            &input("沃尔玛（中国） 投资有限公司", "沃尔玛")
        )
        .is_ok(),
        "中间多一个空格就是另一个名称"
    );
    // 英文名称的大小写与全角字母也算同一个。
    let acme = create(&penv, &lock, &input("Acme Corp Ltd", "Acme")).expect("英文公司");
    match create(
        &penv,
        &lock,
        &input("ＡＣＭＥ　ＣＯＲＰ　ＬＴＤ", "ａｃｍｅ"),
    ) {
        Err(ProjectError::Duplicate { existing_id }) => assert_eq!(existing_id, acme.id),
        other => panic!("应报重复：{other:?}"),
    }
    assert_eq!(
        project_ids(&runtime).len(),
        4,
        "默认项目加三个，被拒绝的没有多出来"
    );
    assert_eq!(project_dirs(&env), 4, "被拒绝的创建不留目录");

    // 同一公司可以建多个不同名的项目；不同公司可以用同一个项目名称。
    let second = create(
        &penv,
        &lock,
        &named("沃尔玛（中国）投资有限公司", "沃尔玛", "2026 年红队演练"),
    )
    .expect("同一公司的另一个项目");
    assert_ne!(second.id, first.id);
    let other_company = create(
        &penv,
        &lock,
        &named("家乐福投资有限公司", "家乐福", "沃尔玛"),
    )
    .expect("不同公司同名项目");
    assert_ne!(other_company.id, first.id);
}

#[test]
fn prj_002_renaming_into_an_existing_identity_is_rejected_with_the_existing_id() {
    let env = Env::new();
    let runtime = env.init();
    let penv = runtime.project_env();
    let lock = lock(&env);
    let first = create(&penv, &lock, &input("甲公司", "甲")).expect("甲");
    let second =
        create(&penv, &lock, &named("甲公司", "甲", "第二个项目")).expect("甲的第二个项目");

    let patch = ProjectPatch {
        project_name: Some("  甲 ".into()),
        ..empty_patch()
    };
    match edit(&penv, &lock, &second.id, &patch) {
        Err(ProjectError::Duplicate { existing_id }) => assert_eq!(existing_id, first.id),
        other => panic!("应报重复：{other:?}"),
    }
    // 没有改动，也没有 project_rename 事件。
    assert_eq!(
        get_record(&runtime.global, &second.id)
            .expect("读")
            .attrs
            .project_name
            .as_deref(),
        Some("第二个项目")
    );
    assert!(events_of(&runtime.global, "project_rename").is_empty());
}

// ---------------------------------------------------------------------------------------------
// PRJ-005：修改属性
// ---------------------------------------------------------------------------------------------

#[test]
fn prj_005_edit_changes_only_what_is_given_and_audits_field_names_not_values() {
    let env = Env::new();
    let runtime = env.init();
    let penv = runtime.project_env();
    let lock = lock(&env);
    let record = create(
        &penv,
        &lock,
        &NewProject {
            aliases: vec!["别名甲".into()],
            tags: vec!["旧标签".into()],
            remark: Some("旧备注".into()),
            ..input("乙公司有限公司", "乙公司")
        },
    )
    .expect("创建");

    let edited = edit(
        &penv,
        &lock,
        &record.id,
        &ProjectPatch {
            remark: Some("新备注：机密".into()),
            english_name: Some("Party B".into()),
            project_type: Some("渗透测试".into()),
            alias_add: vec!["别名乙".into(), "别名甲".into()],
            alias_remove: vec!["不存在的别名".into()],
            tag_add: vec!["新标签".into()],
            tag_remove: vec!["旧标签".into()],
            ..empty_patch()
        },
    )
    .expect("修改");
    assert!(!edited.promoted && edited.new_default_id.is_none());
    assert_eq!(
        edited.changed,
        ["english_name", "project_type", "remark", "aliases", "tags"]
    );
    assert_eq!(edited.record.attrs.remark.as_deref(), Some("新备注：机密"));
    assert_eq!(edited.record.aliases, ["别名乙", "别名甲"]);
    assert_eq!(edited.record.tags, ["新标签"]);
    assert_eq!(
        edited.record.attrs.company_name.as_deref(),
        Some("乙公司有限公司"),
        "没给的属性保持不变"
    );
    assert!(edited.record.updated_hlc.is_some());

    // 审计：一条 project_edit，只有属性名与个数，没有值。
    let edits = events_of(&runtime.global, "project_edit");
    assert_eq!(edits.len(), 1);
    let detail = edits[0].detail.as_ref().expect("有 detail");
    assert_eq!(detail["fields"], 5);
    assert_eq!(detail["remark"], true);
    assert_eq!(detail["aliases"], true);
    let text = detail.to_string();
    assert!(!text.contains("机密") && !text.contains("渗透") && !text.contains("乙公司"));

    // 空文本清除可选属性；清除后再改回来；正式项目的必填项不能清除。
    let cleared = edit(
        &penv,
        &lock,
        &record.id,
        &ProjectPatch {
            remark: Some("  ".into()),
            english_name: Some(String::new()),
            ..empty_patch()
        },
    )
    .expect("清除");
    assert_eq!(cleared.changed, ["english_name", "remark"]);
    assert!(cleared.record.attrs.remark.is_none() && cleared.record.attrs.english_name.is_none());
    for field in ["company_name", "short_name", "project_name"] {
        let patch = match field {
            "company_name" => ProjectPatch {
                company_name: Some(String::new()),
                ..empty_patch()
            },
            "short_name" => ProjectPatch {
                short_name: Some(String::new()),
                ..empty_patch()
            },
            _ => ProjectPatch {
                project_name: Some(String::new()),
                ..empty_patch()
            },
        };
        match edit(&penv, &lock, &record.id, &patch) {
            Err(ProjectError::Invalid { field: found, .. }) => assert_eq!(found, field),
            other => panic!("正式项目不能清空 {field}：{other:?}"),
        }
    }

    // 什么都没给：用法错误；给了但没有变化：不写库、不记事件。
    assert!(matches!(
        edit(&penv, &lock, &record.id, &empty_patch()),
        Err(ProjectError::NothingToChange)
    ));
    let before = runtime.audit_event_total();
    let same = edit(
        &penv,
        &lock,
        &record.id,
        &ProjectPatch {
            project_type: Some("渗透测试".into()),
            alias_add: vec!["别名乙".into()],
            ..empty_patch()
        },
    )
    .expect("没有变化");
    assert!(same.changed.is_empty());
    assert_eq!(runtime.audit_event_total(), before);
}

#[test]
fn prj_005_changing_a_name_is_audited_as_a_rename() {
    let env = Env::new();
    let runtime = env.init();
    let penv = runtime.project_env();
    let lock = lock(&env);
    let record = create(&penv, &lock, &input("丙公司", "丙")).expect("创建");
    let renamed = edit(
        &penv,
        &lock,
        &record.id,
        &ProjectPatch {
            company_name: Some("丙集团有限公司".into()),
            ..empty_patch()
        },
    )
    .expect("改名");
    assert_eq!(renamed.changed, ["company_name"]);
    assert_eq!(events_of(&runtime.global, "project_rename").len(), 1);
    assert!(events_of(&runtime.global, "project_edit").is_empty());
    // 改名后 ID 不变，按新名称能选到、按旧名称选不到（引用全部以 ID 为准）。
    assert_eq!(
        select(&runtime.global, "丙集团有限公司")
            .expect("新名称")
            .id,
        record.id
    );
    assert_eq!(
        select(&runtime.global, "丙")
            .expect("简称没改，仍能选到")
            .id,
        record.id
    );
    assert!(matches!(
        select(&runtime.global, "丙公司"),
        Err(ProjectError::NotFound)
    ));
}

// ---------------------------------------------------------------------------------------------
// PRJ-001：默认项目
// ---------------------------------------------------------------------------------------------

#[test]
fn prj_001_the_default_project_cannot_be_deleted_and_the_refusal_is_audited_as_denied() {
    let env = Env::new();
    let runtime = env.init();
    let penv = runtime.project_env();
    let lock = lock(&env);
    let id = runtime.default_project_id.clone();
    let error = delete_project(&penv, &id, &lock).expect_err("默认项目不可删除");
    assert!(matches!(error, ProjectError::DefaultProtected), "{error}");

    let dir = project_dir(&env.data_dir(), &id);
    assert!(dir.join("project.key").is_file() && dir.join("project.db").is_file());
    assert_eq!(
        get_record(&runtime.global, &id).expect("还在").state,
        ProjectState::Active
    );
    let denied = events_of(&runtime.global, "project_delete");
    assert_eq!(denied.len(), 1);
    assert_eq!(denied[0].outcome, "denied");
    assert_eq!(denied[0].target.as_deref(), Some(id.as_str()));
    assert_eq!(
        denied[0].detail.as_ref().expect("有 detail")["error_class"],
        "default_project_protected"
    );
    assert_eq!(destroyed_records(&runtime.global).expect("读").len(), 0);
}

#[test]
fn prj_001_promoting_the_default_keeps_id_data_and_history_and_creates_a_new_empty_default() {
    let env = Env::new();
    let runtime = env.init();
    let penv = runtime.project_env();
    let lock = lock(&env);
    let id = runtime.default_project_id.clone();
    let dir = project_dir(&env.data_dir(), &id);
    let key_before = fs::read(dir.join("project.key")).expect("读 project.key");
    let history_before: Vec<u64> = {
        let db = open_project_db(&penv, &id).expect("项目库");
        list_events(&db)
            .expect("读")
            .iter()
            .map(|e| e.seq)
            .collect()
    };
    // 往项目里放一个对象，转正后它必须还在原处。
    fs::create_dir_all(dir.join("objects")).expect("objects");
    fs::write(dir.join("objects").join("obj-1"), b"ciphertext").expect("写对象");

    // 只补一个公司全称：仍是默认项目（还不够转正），ID 不变。
    let partial = edit(
        &penv,
        &lock,
        &id,
        &ProjectPatch {
            company_name: Some("临澜示例科技有限公司".into()),
            ..empty_patch()
        },
    )
    .expect("部分填写");
    assert!(!partial.promoted && partial.record.is_default && partial.new_default_id.is_none());
    assert_eq!(project_ids(&runtime).len(), 1);

    // 补全简称：转正。
    let promoted = edit(
        &penv,
        &lock,
        &id,
        &ProjectPatch {
            short_name: Some("临澜科技".into()),
            ..empty_patch()
        },
    )
    .expect("转正");
    assert!(promoted.promoted);
    assert_eq!(promoted.record.id, id, "ID 不变");
    assert!(!promoted.record.is_default);
    assert_eq!(promoted.record.state, ProjectState::Active);
    assert_eq!(
        promoted.record.attrs.project_name.as_deref(),
        Some("临澜科技"),
        "项目名称缺省取简称"
    );
    assert!(promoted.changed.contains(&"short_name") && promoted.changed.contains(&"project_name"));

    // 数据与历史原样保留：密钥文件逐字节相同、对象还在、项目链的历史是原来的前缀。
    assert_eq!(fs::read(dir.join("project.key")).expect("读"), key_before);
    assert_eq!(
        fs::read(dir.join("objects").join("obj-1")).expect("对象"),
        b"ciphertext"
    );
    let history_after: Vec<u64> = {
        let db = open_project_db(&penv, &id).expect("项目库");
        list_events(&db)
            .expect("读")
            .iter()
            .map(|e| e.seq)
            .collect()
    };
    assert_eq!(history_after, history_before);

    // 新的空默认项目随即出现，且恰好一个。
    let new_id = promoted.new_default_id.expect("新的默认项目");
    assert_ne!(new_id, id);
    let new_default = get_record(&runtime.global, &new_id).expect("新默认项目");
    assert!(new_default.is_default && new_default.state == ProjectState::Active);
    assert_eq!(new_default.attrs, Attrs::default(), "新的默认项目是空的");
    assert!(
        project_dir(&env.data_dir(), &new_id)
            .join("project.key")
            .is_file()
    );
    let defaults = list_records(&runtime.global)
        .expect("列")
        .into_iter()
        .filter(|record| record.is_default)
        .count();
    assert_eq!(defaults, 1);
    assert_eq!(
        find_default_project(&runtime.global).expect("查"),
        Some(new_id.clone())
    );

    // 审计：一条 project_promote（只含属性名），新默认项目的创建另有 begin 与 done。
    let promotes = events_of(&runtime.global, "project_promote");
    assert_eq!(promotes.len(), 1);
    assert_eq!(promotes[0].target.as_deref(), Some(id.as_str()));
    assert_eq!(
        promotes[0].detail.as_ref().expect("有 detail")["promoted"],
        true
    );
    let creates: Vec<String> = events_of(&runtime.global, "project_create")
        .iter()
        .filter(|event| event.target.as_deref() == Some(new_id.as_str()))
        .map(|event| {
            event.detail.as_ref().expect("有 detail")["phase"]
                .as_str()
                .expect("phase")
                .to_string()
        })
        .collect();
    assert_eq!(creates, ["begin", "done"]);

    // 转正后它是普通项目：可以被删除；新的默认项目仍不可删除。
    assert!(matches!(
        delete_project(&penv, &new_id, &lock),
        Err(ProjectError::DefaultProtected)
    ));
    delete_project(&penv, &id, &lock).expect("转正后的项目可以删除");
}

#[test]
fn prj_001_a_default_that_was_not_finished_after_a_promotion_is_rebuilt_at_the_next_start() {
    let env = Env::new();
    let runtime = env.init();
    let id = runtime.default_project_id.clone();
    let unfinished = {
        let penv = runtime.project_env();
        let lock = lock(&env);
        let promoted = edit(
            &penv,
            &lock,
            &id,
            &ProjectPatch {
                company_name: Some("甲公司".into()),
                short_name: Some("甲".into()),
                ..empty_patch()
            },
        )
        .expect("转正");
        promoted.new_default_id.expect("新的默认项目")
    };
    // 模拟转正之后、新的默认项目建好之前崩溃：新的默认项目停在 creating。
    set_state_for_tests(&runtime.global, &unfinished, ProjectState::Creating).expect("改状态");
    drop(runtime);

    let (runtime, _) = env.open().expect("启动恢复");
    assert_eq!(
        runtime.report().recovered_projects,
        1,
        "回滚了未完成的默认项目"
    );
    let defaults: Vec<ProjectRecord> = list_records(&runtime.global)
        .expect("列")
        .into_iter()
        .filter(|record| record.is_default)
        .collect();
    assert_eq!(defaults.len(), 1, "恰好一个默认项目");
    assert_eq!(defaults[0].state, ProjectState::Active);
    assert_ne!(defaults[0].id, unfinished);
    assert_ne!(defaults[0].id, id);
    let promoted = get_record(&runtime.global, &id).expect("转正的项目还在");
    assert!(!promoted.is_default && promoted.state == ProjectState::Active);
    assert!(matches!(
        get_record(&runtime.global, &unfinished),
        Err(ProjectError::NotFound)
    ));
}

#[test]
fn prj_001_promoting_into_an_existing_identity_is_rejected_and_the_default_stays_default() {
    let env = Env::new();
    let runtime = env.init();
    let penv = runtime.project_env();
    let lock = lock(&env);
    let existing = create(&penv, &lock, &input("丁公司", "丁")).expect("已有项目");
    let default_id = runtime.default_project_id.clone();
    match edit(
        &penv,
        &lock,
        &default_id,
        &ProjectPatch {
            company_name: Some("丁公司".into()),
            short_name: Some("丁".into()),
            ..empty_patch()
        },
    ) {
        Err(ProjectError::Duplicate { existing_id }) => assert_eq!(existing_id, existing.id),
        other => panic!("应报重复：{other:?}"),
    }
    let record = get_record(&runtime.global, &default_id).expect("读");
    assert!(record.is_default && record.attrs == Attrs::default());
}

// ---------------------------------------------------------------------------------------------
// PRJ-004：当前项目
// ---------------------------------------------------------------------------------------------

#[test]
fn prj_004_context_and_override_have_the_documented_priority() {
    let env = Env::new();
    let runtime = env.init();
    let penv = runtime.project_env();
    let lock = lock(&env);
    let a = create(&penv, &lock, &input("甲公司", "甲")).expect("甲");
    let b = create(&penv, &lock, &input("乙公司", "乙")).expect("乙");
    let default_id = runtime.default_project_id.clone();

    // 没有设定过：默认项目。
    let now = current(&runtime.global, None).expect("当前");
    assert_eq!(
        (now.record.id.as_str(), now.source),
        (default_id.as_str(), CurrentSource::Default)
    );

    // project use：上下文生效，并持久在全局库里。
    let (_, previous) = use_project(&penv, &a.id).expect("use A");
    assert_eq!(previous, None);
    let now = current(&runtime.global, None).expect("当前");
    assert_eq!(
        (now.record.id.as_str(), now.source),
        (a.id.as_str(), CurrentSource::Context)
    );

    // 命令级覆盖优先于上下文，且不改变上下文。
    let over = current(&runtime.global, Some(&b.id)).expect("覆盖");
    assert_eq!(
        (over.record.id.as_str(), over.source),
        (b.id.as_str(), CurrentSource::Argument)
    );
    assert_eq!(
        current(&runtime.global, None).expect("当前").record.id,
        a.id
    );

    // 再切换：返回之前的项目。
    let (_, previous) = use_project(&penv, &b.id).expect("use B");
    assert_eq!(previous.as_deref(), Some(a.id.as_str()));
    assert_eq!(
        current(&runtime.global, None).expect("当前").record.id,
        b.id
    );

    // 每次切换都有审计事件，只含项目 ID。
    let uses = events_of(&runtime.global, "project_use");
    assert_eq!(uses.len(), 2);
    assert_eq!(uses[1].target.as_deref(), Some(b.id.as_str()));
    assert!(uses.iter().all(|event| event.detail.is_none()));

    // 上下文所指的项目被删除后回退到默认项目，而不是报错。
    delete_project(&penv, &b.id, &lock).expect("删除当前项目");
    let now = current(&runtime.global, None).expect("回退");
    assert_eq!(
        (now.record.id.as_str(), now.source),
        (default_id.as_str(), CurrentSource::Default)
    );
    // 切换到不存在的项目失败，上下文不变。
    assert!(matches!(
        use_project(&penv, &b.id),
        Err(ProjectError::NotFound)
    ));
}

#[test]
fn prj_004_selectors_match_id_prefix_or_normalized_names_and_never_guess() {
    let env = Env::new();
    let runtime = env.init();
    let penv = runtime.project_env();
    let lock = lock(&env);
    let a = create(
        &penv,
        &lock,
        &NewProject {
            aliases: vec!["Walmart".into()],
            english_name: Some("Walmart China Co".into()),
            ..input("沃尔玛（中国）投资有限公司", "沃尔玛")
        },
    )
    .expect("A");
    let a2 = create(
        &penv,
        &lock,
        &named("沃尔玛（中国）投资有限公司", "沃尔玛", "二期项目"),
    )
    .expect("A2");
    let c = create(&penv, &lock, &input("家乐福投资有限公司", "家乐福")).expect("C");

    // 完整 ID（不区分大小写）、8 位以上的前缀。
    assert_eq!(select(&runtime.global, &c.id).expect("ID").id, c.id);
    assert_eq!(
        select(&runtime.global, &c.id.to_uppercase())
            .expect("大写 ID")
            .id,
        c.id
    );
    assert_eq!(select(&runtime.global, &c.id[..20]).expect("前缀").id, c.id);
    // 短于 8 位的不当作前缀：当作名称，找不到。
    assert!(matches!(
        select(&runtime.global, &c.id[..4]),
        Err(ProjectError::NotFound)
    ));
    // 名称：简称、全称（半角括号）、项目名称、别名、英文名称，规范化后相等即可。
    assert_eq!(select(&runtime.global, "家乐福").expect("简称").id, c.id);
    assert_eq!(
        select(&runtime.global, " 家乐福投资有限公司 ")
            .expect("全称")
            .id,
        c.id
    );
    assert_eq!(
        select(&runtime.global, "二期项目").expect("项目名称").id,
        a2.id
    );
    assert_eq!(select(&runtime.global, "WALMART").expect("别名").id, a.id);
    assert_eq!(
        select(&runtime.global, "walmart china co")
            .expect("英文名称")
            .id,
        a.id
    );
    // 同一公司有两个项目：公司名称、简称都匹配到两个，报含糊并列出两个 ID，不替用户挑。
    for text in ["沃尔玛", "沃尔玛(中国)投资有限公司"] {
        match select(&runtime.global, text) {
            Err(ProjectError::Ambiguous { ids }) => {
                assert_eq!(ids.len(), 2, "{text}");
                assert!(ids.contains(&a.id) && ids.contains(&a2.id));
            }
            other => panic!("{text} 应含糊：{other:?}"),
        }
    }
    assert!(matches!(
        select(&runtime.global, "   "),
        Err(ProjectError::Invalid {
            field: "project",
            ..
        })
    ));
    assert!(matches!(
        select(&runtime.global, "没有这个项目"),
        Err(ProjectError::NotFound)
    ));
}

/// 只含 ID 的假记录，用来单独检查选择规则。
fn fake(id: &str, short: &str) -> ProjectRecord {
    ProjectRecord {
        id: id.to_string(),
        state: ProjectState::Active,
        is_default: false,
        attrs: Attrs {
            company_name: Some(format!("{short}公司")),
            short_name: Some(short.to_string()),
            project_name: Some(short.to_string()),
            ..Attrs::default()
        },
        aliases: Vec::new(),
        tags: Vec::new(),
        created_hlc: 1,
        updated_hlc: None,
    }
}

#[test]
fn prj_004_a_prefix_shared_by_several_projects_is_ambiguous_not_guessed() {
    let records = [
        fake("0192f3c1-aaaa-7000-8000-000000000001", "甲"),
        fake("0192f3c1-bbbb-7000-8000-000000000002", "乙"),
        fake("0192f3d2-cccc-7000-8000-000000000003", "丙"),
    ];
    match manage::pick(&records, "0192f3c1") {
        Err(ProjectError::Ambiguous { ids }) => assert_eq!(ids.len(), 2),
        other => panic!("共用的前缀应含糊：{other:?}"),
    }
    assert_eq!(
        manage::pick(&records, "0192f3c1-aaaa")
            .expect("更长的前缀")
            .short_name(),
        "甲"
    );
    assert_eq!(
        manage::pick(&records, "0192F3D2")
            .expect("大写前缀")
            .short_name(),
        "丙"
    );
    // 7 位不够：不当作前缀。
    assert!(matches!(
        manage::pick(&records, "0192f3c"),
        Err(ProjectError::NotFound)
    ));
}

impl ProjectRecord {
    fn short_name(&self) -> &str {
        self.attrs.short_name.as_deref().unwrap_or_default()
    }
}

#[test]
fn prj_004_creating_and_deleting_projects_are_not_selectable() {
    let env = Env::new();
    let runtime = env.init();
    let penv = runtime.project_env();
    let lock = lock(&env);
    let a = create(&penv, &lock, &input("甲公司", "甲")).expect("甲");
    set_state_for_tests(&runtime.global, &a.id, ProjectState::Creating).expect("改状态");
    // 按名称看不到；按 ID 指到它时得到明确的“上次的创建被中断”，不是含糊的“找不到”。
    assert!(matches!(
        select(&runtime.global, "甲"),
        Err(ProjectError::NotFound)
    ));
    assert!(matches!(
        select(&runtime.global, &a.id),
        Err(ProjectError::Pending {
            deleting: false,
            ..
        })
    ));
    set_state_for_tests(&runtime.global, &a.id, ProjectState::Deleting).expect("改状态");
    assert!(matches!(
        select(&runtime.global, "甲"),
        Err(ProjectError::NotFound)
    ));
    assert!(matches!(
        select(&runtime.global, &a.id),
        Err(ProjectError::Pending { deleting: true, .. })
    ));
}

// ---------------------------------------------------------------------------------------------
// PRJ-006：归档
// ---------------------------------------------------------------------------------------------

#[test]
fn prj_006_an_archived_project_rejects_writes_with_an_explicit_denial() {
    let env = Env::new();
    let runtime = env.init();
    let penv = runtime.project_env();
    let lock = lock(&env);
    let record = create(&penv, &lock, &input("戊公司", "戊")).expect("创建");

    // 活动项目可以为写入打开。
    drop(open_project_for_write(&penv, &record.id).expect("可写"));

    let (archived, changed) = set_archived(&penv, &record.id, true).expect("归档");
    assert!(changed && archived.state == ProjectState::Archived);
    let archive_events = events_of(&runtime.global, "project_archive");
    assert_eq!(archive_events.len(), 1);
    assert_eq!(
        archive_events[0].detail.as_ref().expect("有 detail")["state"],
        "archived"
    );

    // 写：打开项目库用于写入、修改属性，都被拒绝，且明确是“已归档”。
    assert!(matches!(
        open_project_for_write(&penv, &record.id),
        Err(ProjectError::Archived { id }) if id == record.id
    ));
    let patch = ProjectPatch {
        remark: Some("归档后想改备注".into()),
        ..empty_patch()
    };
    assert!(matches!(
        edit(&penv, &lock, &record.id, &patch),
        Err(ProjectError::Archived { .. })
    ));
    assert!(
        get_record(&runtime.global, &record.id)
            .expect("读")
            .attrs
            .remark
            .is_none(),
        "被拒绝的修改没有生效"
    );
    // 被策略拒绝记 denied，不是 failure。
    let denied: Vec<EventSummary> = events_of(&runtime.global, "project_edit")
        .into_iter()
        .filter(|event| event.outcome == "denied")
        .collect();
    assert_eq!(denied.len(), 1);
    assert_eq!(
        denied[0].detail.as_ref().expect("有 detail")["error_class"],
        "project_archived"
    );

    // 读不受影响：能选到、能读记录、能为读取打开项目库；归档的项目带着状态出现在列表里。
    assert_eq!(
        select(&runtime.global, "戊").expect("仍可选择").state,
        ProjectState::Archived
    );
    let db = open_project_for_read(&penv, &record.id).expect("可读");
    assert!(matches!(
        verify_chain(&db).expect("校验"),
        ChainVerdict::Intact { .. }
    ));
    drop(db);

    // 重复归档：状态没变，不写库、不记事件。
    let before = runtime.audit_event_total();
    let (_, changed) = set_archived(&penv, &record.id, true).expect("重复归档");
    assert!(!changed);
    assert_eq!(runtime.audit_event_total(), before);

    // 恢复归档后重新可写。
    let (restored, changed) = set_archived(&penv, &record.id, false).expect("恢复");
    assert!(changed && restored.state == ProjectState::Active);
    drop(open_project_for_write(&penv, &record.id).expect("恢复后可写"));
    assert!(
        edit(&penv, &lock, &record.id, &patch).is_ok(),
        "恢复后可以修改属性"
    );
    let (_, changed) = set_archived(&penv, &record.id, false).expect("重复恢复");
    assert!(!changed);
}

#[test]
fn prj_006_an_archived_project_can_still_be_deleted_and_projects_in_transition_cannot_be_archived()
{
    let env = Env::new();
    let runtime = env.init();
    let penv = runtime.project_env();
    let lock = lock(&env);
    let record = create(&penv, &lock, &input("己公司", "己")).expect("创建");
    set_archived(&penv, &record.id, true).expect("归档");
    delete_project(&penv, &record.id, &lock).expect("归档的项目可以被删除");
    assert!(matches!(
        get_record(&runtime.global, &record.id),
        Err(ProjectError::NotFound)
    ));

    let other = create(&penv, &lock, &input("庚公司", "庚")).expect("创建");
    set_state_for_tests(&runtime.global, &other.id, ProjectState::Deleting).expect("改状态");
    assert!(matches!(
        set_archived(&penv, &other.id, true),
        Err(ProjectError::StateChanged)
    ));
}

// ---------------------------------------------------------------------------------------------
// SEC-011、LOG-008：彻底删除与销毁记录
// ---------------------------------------------------------------------------------------------

/// 销毁记录里每一列的文本，拼在一起。
fn destroyed_rows_as_text(db: &Db) -> String {
    db.read(|view| {
        view.query_all(
            "SELECT project_id, destroyed_at, object_count, file_count, byte_count, \
             coalesce(manifest_digest, ''), coalesce(name_digest, ''), coalesce(proof, ''), \
             created_by FROM prj_destroyed",
            &[],
            |row| {
                Ok(format!(
                    "{}|{}|{}|{}|{}|{}|{}|{}|{}",
                    row.get_text(0)?,
                    row.get_text(1)?,
                    row.get_i64(2)?,
                    row.get_i64(3)?,
                    row.get_i64(4)?,
                    row.get_text(5)?,
                    row.get_text(6)?,
                    row.get_text(7)?,
                    row.get_text(8)?,
                ))
            },
        )
    })
    .expect("读销毁记录")
    .join("\n")
}

fn count_rows(db: &Db, table_sql: &str, id: &str) -> i64 {
    db.read(|view| view.query_i64(table_sql, &[Param::from(id)]))
        .expect("计数")
}

#[test]
fn sec_011_delete_removes_files_key_and_registry_rows_and_keeps_a_name_free_record() {
    let env = Env::new();
    let runtime = env.init();
    let penv = runtime.project_env();
    let lock = lock(&env);
    let record = create(
        &penv,
        &lock,
        &NewProject {
            aliases: vec!["机密别名".into()],
            tags: vec!["机密标签".into()],
            english_name: Some("Secret Client Ltd".into()),
            ..input("机密客户示例有限公司", "机密客户")
        },
    )
    .expect("创建");
    let id = record.id.clone();
    let dir = project_dir(&env.data_dir(), &id);
    fs::create_dir_all(dir.join("objects").join("ab")).expect("objects");
    fs::write(dir.join("objects").join("ab").join("o1"), b"12345").expect("对象 1");
    fs::write(dir.join("objects").join("o2"), b"678").expect("对象 2");
    use_project(&penv, &id).expect("设为当前项目");
    // global.db 的迁移前备份含项目名称，销毁时一并清理。
    let backups = env.data_dir().join("backups");
    fs::create_dir_all(&backups).expect("备份目录");
    fs::write(
        backups.join("global.db.20260101T000000Z.pre-migrate.bak"),
        b"old",
    )
    .expect("备份");

    let destroyed = delete_project(&penv, &id, &lock).expect("删除").record;

    // 项目目录与 project.key 都不存在；注册行、别名、标签、上下文都没了。
    assert!(!dir.exists(), "项目目录必须不存在");
    assert!(!dir.join("project.key").exists(), "project.key 必须不存在");
    assert!(matches!(
        get_record(&runtime.global, &id),
        Err(ProjectError::NotFound)
    ));
    for sql in [
        "SELECT count(*) FROM prj_registry WHERE id = ?1",
        "SELECT count(*) FROM prj_alias WHERE project_id = ?1",
        "SELECT count(*) FROM prj_tag WHERE project_id = ?1",
        "SELECT count(*) FROM prj_context WHERE project_id = ?1",
    ] {
        assert_eq!(count_rows(&runtime.global, sql, &id), 0, "{sql}");
    }
    assert!(
        !backups
            .join("global.db.20260101T000000Z.pre-migrate.bak")
            .exists()
    );
    // 上下文随之清除：当前项目回到默认项目。
    assert_eq!(
        current(&runtime.global, None).expect("当前").source,
        CurrentSource::Default
    );
    // 项目目录已经不存在，打开项目库只能是“找不到项目密钥”。这条只说明文件没了；
    // “没有项目密钥就解不开密文”这个性质由下面的 `sec_011_a_copy_of_the_ciphertext_...` 证明。
    assert!(matches!(
        open_project_db(&penv, &id),
        Err(ProjectError::Key(KeyError::NotFound { .. }))
    ));

    // 销毁记录：ID、时间、计数与摘要；没有名称。
    assert_eq!(destroyed.project_id, id);
    assert_eq!(destroyed.object_count, 2);
    assert!(
        destroyed.file_count >= 4,
        "两个对象、project.key、project.db：{destroyed:?}"
    );
    assert!(destroyed.byte_count >= 8);
    let listed = destroyed_records(&runtime.global).expect("读");
    assert_eq!(listed, vec![destroyed.clone()]);
    assert_eq!(
        runtime.global.read(destroyed_count).expect("计数"),
        1,
        "全局库里恰有一条销毁记录"
    );
}

/// 用 `key` 打开 `dir` 里的项目库副本（不经项目目录与 project.key，模拟拿到密文文件的人）。
fn open_ciphertext_copy(
    runtime: &Runtime,
    dir: &std::path::Path,
    project_id: &str,
    key: &[u8; 32],
) -> Result<Db, DbError> {
    let kind = DbKind::Project {
        project_id: project_id.to_string(),
    };
    Db::open(
        &dir.join(PROJECT_DB_FILE),
        key,
        OpenOptions::new(kind.clone(), runtime.client.client_id()),
        Arc::new(SqlAuditor::new()),
        &project_db_modules(&kind),
    )
}

#[test]
fn sec_011_a_copy_of_the_ciphertext_cannot_be_opened_once_the_project_key_is_destroyed() {
    // SEC-011〔T〕“删除后项目目录与项目密钥均不存在，该项目的任何对象都无法再被解密”：
    // 删除前复制一份密文（项目库）与一份 project.key（模拟备份走的密钥文件），删除后证明——
    // 手里只有密文副本时，主密钥能派生出的任何密钥、别的项目的密钥、全零密钥都打不开它；
    // 而正向对照：只要还有 project.key 的副本，同一份密文副本照常打得开，所以失败确实是因为密钥没了，不是副本本身坏了。
    let env = Env::new();
    let runtime = env.init();
    let penv = runtime.project_env();
    let lock = lock(&env);
    let a = create(&penv, &lock, &input("机密客户示例有限公司", "机密客户")).expect("创建");
    let other = create(&penv, &lock, &input("乙公司", "乙")).expect("另一个项目");
    let id = a.id.clone();
    let dir = project_dir(&env.data_dir(), &id);

    let leaked = env.root().join("leaked-ciphertext");
    let saved_key = env.root().join("saved-project-key");
    fs::create_dir_all(&leaked).expect("目录");
    fs::create_dir_all(&saved_key).expect("目录");
    fs::copy(dir.join(PROJECT_DB_FILE), leaked.join(PROJECT_DB_FILE)).expect("复制密文");
    fs::copy(dir.join("project.key"), saved_key.join("project.key")).expect("复制密钥文件");

    // 删除之前的正向对照：有项目密钥文件，密文副本打得开，里面是完整的审计链。
    let db_key = open_project_keys(&runtime.master, &saved_key, &id)
        .expect("备份的密钥文件")
        .db_key();
    let copy = open_ciphertext_copy(&runtime, &leaked, &id, &db_key).expect("有密钥时副本能打开");
    assert!(matches!(
        verify_chain(&copy).expect("校验"),
        ChainVerdict::Intact { .. }
    ));
    drop(copy);

    delete_project(&penv, &id, &lock).expect("删除");
    assert!(!dir.exists() && !dir.join("project.key").exists());

    // 没有 project.key 时，能拿到的所有候选密钥都打不开密文副本，且错误不区分“密钥不对”与“文件坏”。
    let other_key = open_project_keys(
        &runtime.master,
        &project_dir(&env.data_dir(), &other.id),
        &other.id,
    )
    .expect("另一个项目的密钥")
    .db_key();
    let candidates: [(&str, [u8; 32]); 3] = [
        ("由主密钥派生的全局库密钥", *runtime.master.global_db_key()),
        ("另一个项目的库密钥", *other_key),
        ("全零密钥", [0u8; 32]),
    ];
    for (what, key) in &candidates {
        let opened = open_ciphertext_copy(&runtime, &leaked, &id, key);
        assert!(
            matches!(opened, Err(DbError::Integrity { .. })),
            "{what} 不得打开已销毁项目的密文：{:?}",
            opened.map(|_| ())
        );
    }
    // 项目目录里也没有任何办法重新得到密钥。
    assert!(matches!(
        open_project_db(&penv, &id),
        Err(ProjectError::Key(KeyError::NotFound { .. }))
    ));

    // 正向对照：被备份走的 project.key（删除之后它只存在于测试的暂存目录里）仍能打开同一份副本。
    let recovered = open_project_keys(&runtime.master, &saved_key, &id)
        .expect("备份的密钥文件还在暂存目录")
        .db_key();
    drop(open_ciphertext_copy(&runtime, &leaked, &id, &recovered).expect("有密钥副本就能打开"));
}

#[test]
fn log_008_the_destruction_record_and_audit_chain_never_contain_names() {
    let env = Env::new();
    let runtime = env.init();
    let penv = runtime.project_env();
    let lock = lock(&env);
    let record = create(
        &penv,
        &lock,
        &NewProject {
            aliases: vec!["机密别名".into()],
            english_name: Some("Secret Client Ltd".into()),
            uscc: Some("91350100M000100Y43".into()),
            ..input("机密客户示例有限公司", "机密客户")
        },
    )
    .expect("创建");
    let id = record.id.clone();
    let company_norm = record.attrs.company_norm().expect("全称");
    let project_norm = record.attrs.project_norm().expect("项目名称");
    delete_project(&penv, &id, &lock).expect("删除");

    let text = destroyed_rows_as_text(&runtime.global);
    for secret in [
        "机密",
        "客户",
        "Secret",
        "91350100M000100Y43",
        "示例有限公司",
    ] {
        assert!(
            !text.contains(secret),
            "销毁记录不得含名称：{secret}\n{text}"
        );
    }
    assert!(text.starts_with(&id), "记录以项目 ID 开头：{text}");
    // 全局审计链：整条链序列化后也没有名称或信用代码。
    let chain = format!("{:?}", list_events(&runtime.global).expect("读事件"));
    for secret in ["机密", "Secret", "91350100M000100Y43", "客户"] {
        assert!(!chain.contains(secret), "审计事件不得含名称：{secret}");
    }
    // 删除的两条事件：begin 与 done，done 带计数。
    let deletes = events_of(&runtime.global, "project_delete");
    assert_eq!(deletes.len(), 2);
    assert_eq!(
        deletes[0].detail.as_ref().expect("有 detail")["phase"],
        "begin"
    );
    let done = deletes[1].detail.as_ref().expect("有 detail");
    assert_eq!(done["phase"], "done");
    assert!(done["objects"].is_number() && done["files"].is_number() && done["bytes"].is_number());
    // 即使把全局库文件的原始字节翻出来也没有名称（SEC-005：库是加密的）。
    for file in ["global.db", "global.db-wal"] {
        if let Ok(bytes) = fs::read(env.data_dir().join(file)) {
            assert!(
                !bytes.windows("机密".len()).any(|w| w == "机密".as_bytes()),
                "{file} 的原始字节里不应出现名称"
            );
        }
    }

    // 名称摘要 = 域前缀 + 规范化后的全称与项目名称的哈希：知道名称的人可以核对，名称本身不在记录里。
    let digest = destroyed_records(&runtime.global).expect("读")[0]
        .name_digest
        .clone()
        .expect("有名称摘要");
    assert_eq!(digest, name_digest(&company_norm, &project_norm));
    assert_eq!(digest.len(), 64);
    assert!(text.contains(&digest), "名称摘要写进了销毁记录");
}

#[test]
fn log_008_the_default_project_has_no_name_digest_when_it_is_destroyed_by_recovery() {
    // 默认项目不能被删除命令删除，但崩溃恢复可能做完一个 deleting 的默认项目（例如转正前的状态残留）：没有名称，摘要为空。
    let env = Env::new();
    let first = env.init();
    let id = first.default_project_id.clone();
    set_state_for_tests(&first.global, &id, ProjectState::Deleting).expect("改状态");
    drop(first);
    let (runtime, _) = env.open().expect("启动恢复");
    let records = destroyed_records(&runtime.global).expect("读");
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].project_id, id);
    assert!(records[0].name_digest.is_none());
    assert_eq!(
        records[0].manifest_digest.as_deref().map(str::len),
        Some(64)
    );
}

#[test]
fn log_008_manifest_and_name_digests_have_known_answers_and_ignore_input_order() {
    // 已知答案由 Python 的 hashlib 独立算出：
    // sha256(b"clairmap/v1/destroy-manifest" + b"\0" + b"objects/a\x003\n" + b"project.db\x00100\n")
    let entries = vec![
        ("project.db".to_string(), 100),
        ("objects/a".to_string(), 3),
    ];
    assert_eq!(
        manifest_digest(&entries),
        "b5535fabfd191935f8634ec42e09c6739877278586772a53d536cfd8294254b3"
    );
    let reversed: Vec<(String, u64)> = entries.iter().rev().cloned().collect();
    assert_eq!(manifest_digest(&reversed), manifest_digest(&entries));
    // 空清单只有域前缀。
    assert_eq!(
        manifest_digest(&[]),
        "1611a640af2c82760d110342138e35fa8c93031d28292a6eee7152c2571ed51c"
    );
    // 大小或路径变了，摘要就变。
    let mut changed = entries.clone();
    changed[0].1 = 101;
    assert_ne!(manifest_digest(&changed), manifest_digest(&entries));
    // sha256(b"clairmap/v1/project-name\0" + 全称比较键 + b"\0" + 项目名称比较键)
    assert_eq!(
        name_digest("沃尔玛(中国)投资有限公司", "沃尔玛"),
        "75fd02e9417ff10ed80ad7d378c89e47b1ac1e17737596f7a4dc45d45895543f"
    );
    // 全角、空白、大小写不同的写法规范化后得到同一个摘要。
    let a = Attrs {
        company_name: Some("沃尔玛（中国）投资有限公司".into()),
        project_name: Some("沃尔玛".into()),
        ..Attrs::default()
    };
    assert_eq!(
        name_digest(
            &a.company_norm().expect("全称"),
            &a.project_norm().expect("项目")
        ),
        "75fd02e9417ff10ed80ad7d378c89e47b1ac1e17737596f7a4dc45d45895543f"
    );
}

// ---------------------------------------------------------------------------------------------
// PRJ-003：隔离
// ---------------------------------------------------------------------------------------------

#[test]
fn prj_003_a_project_database_cannot_be_opened_with_another_projects_key() {
    let env = Env::new();
    let runtime = env.init();
    let penv = runtime.project_env();
    let lock = lock(&env);
    let a = create(&penv, &lock, &input("甲公司", "甲")).expect("A");
    let b = create(&penv, &lock, &input("乙公司", "乙")).expect("B");
    let (dir_a, dir_b) = (
        project_dir(&env.data_dir(), &a.id),
        project_dir(&env.data_dir(), &b.id),
    );

    // B 的数据库密钥打不开 A 的库；错误不区分“密钥错”与“文件坏”。
    let key_b = open_project_keys(&runtime.master, &dir_b, &b.id)
        .expect("B 的密钥")
        .db_key();
    let kind_a = DbKind::Project {
        project_id: a.id.clone(),
    };
    let opened = Db::open(
        &dir_a.join(PROJECT_DB_FILE),
        &key_b,
        OpenOptions::new(kind_a.clone(), runtime.client.client_id()),
        Arc::new(SqlAuditor::new()),
        &project_db_modules(&kind_a),
    );
    assert!(
        matches!(opened, Err(DbError::Integrity { .. })),
        "B 的密钥不得打开 A 的库：{:?}",
        opened.map(|_| ())
    );
    // A 自己的密钥能打开。
    drop(open_project_db(&penv, &a.id).expect("A 的库"));

    // A 的 project.key 的项目 ID 绑定在密文里：不能拿它冒充 B 的密钥。
    let fake_dir = env.root().join("fake-b");
    fs::create_dir_all(&fake_dir).expect("目录");
    fs::copy(dir_a.join("project.key"), fake_dir.join("project.key")).expect("复制");
    assert!(matches!(
        open_project_keys(&runtime.master, &fake_dir, &b.id),
        Err(KeyError::ProjectMismatch { .. })
    ));
    assert!(matches!(
        open_project_keys(&runtime.master, &dir_a, &b.id),
        Err(KeyError::ProjectMismatch { .. })
    ));
}

#[test]
fn prj_003_nothing_of_project_b_is_visible_in_project_as_context() {
    let env = Env::new();
    let runtime = env.init();
    let penv = runtime.project_env();
    let lock = lock(&env);
    let a = create(&penv, &lock, &input("甲公司", "甲")).expect("A");
    let b = create(&penv, &lock, &input("乙公司", "乙")).expect("B");
    // 在 B 的库里记一条可识别的事件。
    let marker = "marker-only-in-project-b";
    {
        let db_b = open_project_for_write(&penv, &b.id).expect("B 的库");
        db_b.write(
            OpSpec::new(AuditAction::Import, Via::Cli).target(marker),
            |_tx| Ok::<(), SqlError>(()),
        )
        .expect("在 B 里写");
    }
    use_project(&penv, &a.id).expect("切到 A");
    let current = current(&runtime.global, None).expect("当前");
    assert_eq!(current.record.id, a.id);

    // A 的库只有 A 自己的链：没有 B 的项目 ID、没有那条事件；库的身份是 A。
    let db_a = open_project_for_read(&penv, &current.record.id).expect("A 的库");
    let events = list_events(&db_a).expect("读 A 的事件");
    assert!(!events.is_empty());
    for event in &events {
        assert_eq!(event.project_id.as_deref(), Some(a.id.as_str()));
        assert_ne!(event.target.as_deref(), Some(marker));
    }
    assert_eq!(
        db_a.kind(),
        &DbKind::Project {
            project_id: a.id.clone()
        }
    );
    let dump = format!("{events:?}");
    assert!(!dump.contains(&b.id) && !dump.contains(marker));
    // A 的库文件的原始字节里也没有 B 的任何东西（B 的 ID 与标记）。
    drop(db_a);
    for entry in fs::read_dir(project_dir(&env.data_dir(), &a.id)).expect("读目录") {
        let bytes = fs::read(entry.expect("项").path()).expect("读");
        for needle in [b.id.as_bytes(), marker.as_bytes()] {
            assert!(
                !bytes.windows(needle.len()).any(|window| window == needle),
                "A 的目录里不应有 B 的数据"
            );
        }
    }
    // B 的事件确实在 B 的链里，B 的链也完整。
    let db_b = open_project_for_read(&penv, &b.id).expect("B 的库");
    assert!(
        events_of(&db_b, "import")
            .iter()
            .any(|e| e.target.as_deref() == Some(marker))
    );
    assert!(matches!(
        verify_chain(&db_b).expect("校验"),
        ChainVerdict::Intact { .. }
    ));
}

#[test]
fn prj_003_each_project_lives_in_its_own_directory_with_its_own_key_and_database() {
    let env = Env::new();
    let runtime = env.init();
    let penv = runtime.project_env();
    let lock = lock(&env);
    let a = create(&penv, &lock, &input("甲公司", "甲")).expect("A");
    let b = create(&penv, &lock, &input("乙公司", "乙")).expect("B");
    let read =
        |id: &str, file: &str| fs::read(project_dir(&env.data_dir(), id).join(file)).expect("读");
    assert_ne!(
        read(&a.id, "project.key"),
        read(&b.id, "project.key"),
        "每个项目有独立的 DEK"
    );
    assert_ne!(read(&a.id, PROJECT_DB_FILE), read(&b.id, PROJECT_DB_FILE));
    // 删除 B 不影响 A：A 的库照常打开、链完整。
    delete_project(&penv, &b.id, &lock).expect("删除 B");
    let db_a = open_project_db(&penv, &a.id).expect("A 仍可打开");
    assert!(matches!(
        verify_chain(&db_a).expect("校验"),
        ChainVerdict::Intact { .. }
    ));
}

// ---------------------------------------------------------------------------------------------
// 项目会话：归档只读、被拒绝记账（PRJ-006）；导入进行中不能归档与删除（SEC-011）
// ---------------------------------------------------------------------------------------------

const BATCH: &str = "0190aaaa-0000-7000-8000-0000000000b1";

fn denied_events(db: &Db, action: &str) -> Vec<EventSummary> {
    events_of(db, action)
        .into_iter()
        .filter(|event| event.outcome == "denied")
        .collect()
}

#[test]
fn prj_006_a_write_session_is_refused_for_an_archived_project_and_the_refusal_is_recorded() {
    let env = Env::new();
    let runtime = env.init();
    let penv = runtime.project_env();
    let lock = lock(&env);
    let record = create(&penv, &lock, &input("辛公司", "辛")).expect("创建");

    // 活动项目：会话带着项目 ID、目录、库与密钥；Debug 只含 ID、客户端与入口，不含密钥与路径。
    let session = open_session_for_write(&penv, &record.id).expect("可写会话");
    assert_eq!(session.id, record.id);
    assert_eq!(session.client_id, runtime.client.client_id());
    assert_eq!(session.dir, project_dir(&env.data_dir(), &record.id));
    assert_eq!(
        session.db.kind(),
        &DbKind::Project {
            project_id: record.id.clone()
        }
    );
    let shown = format!("{session:?}");
    assert!(shown.contains(&record.id));
    assert!(!shown.contains(session.keys.dek_id()), "{shown}");
    assert!(
        !shown.contains(&env.root().display().to_string()),
        "{shown}"
    );
    drop(session);

    set_archived(&penv, &record.id, true).expect("归档");

    // 不带动作的取会话：被拒绝，但不记账（调用方自己记）。
    assert!(matches!(
        open_session_for_write(&penv, &record.id),
        Err(ProjectError::Archived { id }) if id == record.id
    ));
    assert!(denied_events(&runtime.global, "import").is_empty());

    // 带动作的取会话：被拒绝并在全局链记一条 denied 事件（导入与随手记各自的动作）。
    for (action, name) in [
        (AuditAction::Import, "import"),
        (AuditAction::NoteAdd, "note_add"),
    ] {
        assert!(matches!(
            open_session_for_write_as(&penv, &record.id, action),
            Err(ProjectError::Archived { .. })
        ));
        let denied = denied_events(&runtime.global, name);
        assert_eq!(denied.len(), 1, "{name}");
        assert_eq!(denied[0].target.as_deref(), Some(record.id.as_str()));
        assert_eq!(
            denied[0].detail.as_ref().expect("有 detail")["error_class"],
            "project_archived"
        );
    }

    // 读不受影响：归档的项目有只读会话，链完整。
    let reader = open_session_for_read(&penv, &record.id).expect("可读会话");
    assert!(matches!(
        verify_chain(&reader.db).expect("校验"),
        ChainVerdict::Intact { .. }
    ));
    drop(reader);

    // 恢复归档后重新可写；不存在的项目取不到会话。
    set_archived(&penv, &record.id, false).expect("恢复");
    drop(open_session_for_write(&penv, &record.id).expect("恢复后可写"));
    assert!(matches!(
        open_session_for_write(&penv, "0190aaaa-0000-7000-8000-0000000000ff"),
        Err(ProjectError::NotFound)
    ));
    assert!(matches!(
        open_session_for_read(&penv, "0190aaaa-0000-7000-8000-0000000000ff"),
        Err(ProjectError::NotFound)
    ));
}

#[test]
fn prj_006_record_denied_records_any_policy_refusal_on_the_global_chain() {
    let env = Env::new();
    let runtime = env.init();
    let penv = runtime.project_env();
    let id = runtime.default_project_id.clone();

    // 导入根落在本机自己的数据目录里（own_data）：不是归档，错误是 Denied，事件带它的类别。
    let error = record_denied(&penv, AuditAction::Import, &id, "own_data");
    assert!(matches!(
        error,
        ProjectError::Denied {
            error_class: "own_data"
        }
    ));
    assert_eq!(
        project_error_code(&error),
        clairmap_contracts::cli::ErrorCode::Denied
    );
    let denied = denied_events(&runtime.global, "import");
    assert_eq!(denied.len(), 1);
    assert_eq!(denied[0].target.as_deref(), Some(id.as_str()));
    assert_eq!(
        denied[0].detail.as_ref().expect("有 detail")["error_class"],
        "own_data"
    );
    assert!(
        !error
            .to_string()
            .contains(&env.root().display().to_string())
    );
    assert!(matches!(
        verify_chain(&runtime.global).expect("校验"),
        ChainVerdict::Intact { .. }
    ));
}

#[test]
fn sec_011_delete_and_archive_are_refused_while_an_import_is_running() {
    let env = Env::new();
    let runtime = env.init();
    let penv = runtime.project_env();
    let lock = lock(&env);
    let record = create(&penv, &lock, &input("壬公司", "壬")).expect("创建");
    let dir = project_dir(&env.data_dir(), &record.id);

    let session = open_session_for_write(&penv, &record.id).expect("会话");
    let op = session
        .db
        .begin_op(
            OpSpec::new(AuditAction::Import, Via::Cli)
                .target(BATCH)
                .exclusive(),
        )
        .expect("开始导入");

    // 归档与删除都被拒绝：CONFLICT，信息只说“正在导入”，不含路径。
    let archive = set_archived(&penv, &record.id, true).expect_err("导入中不能归档");
    let delete = delete_project(&penv, &record.id, &lock).expect_err("导入中不能删除");
    for error in [&archive, &delete] {
        assert!(
            matches!(error, ProjectError::ImportRunning { id } if *id == record.id),
            "{error:?}"
        );
        assert_eq!(
            project_error_code(error),
            clairmap_contracts::cli::ErrorCode::Conflict
        );
        let text = error.to_string();
        assert!(text.contains("正在导入"), "{text}");
        assert!(!text.contains(&env.root().display().to_string()), "{text}");
    }
    // 什么也没动：项目仍是 active，密钥与库文件都在，没有进入 deleting。
    assert_eq!(
        get_record(&runtime.global, &record.id).expect("读").state,
        ProjectState::Active
    );
    assert!(dir.join("project.key").is_file() && dir.join(PROJECT_DB_FILE).is_file());
    // 拒绝记在全局链：失败事件，类别 import_running，目标是项目 ID。
    for name in ["project_archive", "project_delete"] {
        let refused: Vec<EventSummary> = events_of(&runtime.global, name)
            .into_iter()
            .filter(|event| event.outcome == "failure")
            .collect();
        assert_eq!(refused.len(), 1, "{name}");
        assert_eq!(refused[0].target.as_deref(), Some(record.id.as_str()));
        assert_eq!(
            refused[0].detail.as_ref().expect("有 detail")["error_class"],
            "import_running"
        );
    }
    // 恢复归档不受影响（本来就没有归档）。
    let (_, changed) = set_archived(&penv, &record.id, false).expect("恢复");
    assert!(!changed);

    // 导入结束之后：可以归档、恢复，也可以删除。
    op.finish(AuditDetail::new().count("files_seen", 0))
        .expect("导入完成");
    set_archived(&penv, &record.id, true).expect("导入结束后可以归档");
    set_archived(&penv, &record.id, false).expect("恢复");
    drop(session);
    delete_project(&penv, &record.id, &lock).expect("导入结束后可以删除");
    assert!(!dir.exists());
}

#[test]
fn sec_011_a_crashed_import_and_an_import_in_another_project_do_not_block_delete() {
    let env = Env::new();
    let runtime = env.init();
    let penv = runtime.project_env();
    let lock = lock(&env);
    let busy = create(&penv, &lock, &input("癸公司", "癸")).expect("创建");
    let crashed = create(&penv, &lock, &input("子公司", "子")).expect("创建");

    // 另一个项目里有导入在跑：不影响这个项目。
    let busy_session = open_session_for_write(&penv, &busy.id).expect("会话");
    let busy_op = busy_session
        .db
        .begin_op(
            OpSpec::new(AuditAction::Import, Via::Cli)
                .target(BATCH)
                .exclusive(),
        )
        .expect("开始导入");

    // 崩溃的导入（进程没了：登记还在，锁已释放）不算“正在导入”。
    let crashed_session = open_session_for_write(&penv, &crashed.id).expect("会话");
    crashed_session
        .db
        .begin_op(
            OpSpec::new(AuditAction::Import, Via::Cli)
                .target(BATCH)
                .exclusive(),
        )
        .expect("开始导入")
        .simulate_crash();
    set_archived(&penv, &crashed.id, true).expect("崩溃遗留的登记不挡归档");
    set_archived(&penv, &crashed.id, false).expect("恢复");
    drop(crashed_session);
    delete_project(&penv, &crashed.id, &lock).expect("崩溃遗留的登记不挡删除");
    assert!(!project_dir(&env.data_dir(), &crashed.id).exists());

    // 另一个项目的导入仍在，它自己的项目照常拒绝。
    assert!(matches!(
        set_archived(&penv, &busy.id, true),
        Err(ProjectError::ImportRunning { .. })
    ));
    busy_op.finish(AuditDetail::new()).expect("完成");
}
