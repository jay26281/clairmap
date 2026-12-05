//! 项目模块的测试（PRJ-001、ARC-005、ARC-009）：注册表的结构、唯一性、两阶段与启动恢复的边界。
//! 初始化与崩溃恢复的端到端场景在 `runtime/tests.rs`。

use clairmap_contracts::audit::{AuditAction, Via};

use super::*;
use crate::infra::db::{Db, OpSpec, WriteError, lint_schema};
use crate::infra::ids::uuid_v7;
use crate::modules::audit::{ChainVerdict, list_events, verify_chain};
use crate::runtime::test_support::Env;

fn id_text(entries: &[RegistryEntry]) -> Vec<String> {
    entries.iter().map(|entry| entry.id.clone()).collect()
}

fn entries(db: &Db) -> Vec<RegistryEntry> {
    db.read(|view| Ok(registry_entries(view)?.unwrap_or_default()))
        .expect("读注册表")
}

#[test]
fn arc_005_registry_schema_passes_the_structure_lint() {
    let env = Env::new();
    let runtime = env.init();
    let modules = global_db_modules();
    let problems = runtime
        .global
        .read(|view| lint_schema(view, &modules))
        .expect("检查结构");
    assert!(problems.is_empty(), "{problems:?}");
}

#[test]
fn arc_005_audit_is_migrated_before_the_registry() {
    let modules = global_db_modules();
    assert_eq!(modules[0].module, "aud", "审计模块必须排在最前");
    assert_eq!(modules[1].module, "prj");
    let kind = DbKind::Project {
        project_id: "0190aaaa-0000-7000-8000-0000000000b1".to_string(),
    };
    assert_eq!(project_db_modules(&kind)[0].module, "aud");
}

#[test]
fn prj_001_the_database_allows_only_one_live_default_project() {
    let env = Env::new();
    let runtime = env.init();
    let second = uuid_v7().expect("生成 ID");
    let error = runtime
        .global
        .write(
            OpSpec::new(AuditAction::ProjectCreate, Via::Cli).target(&second),
            |tx| {
                store::insert_creating(tx, &second, true, &Attrs::default())
                    .map_err(ProjectError::from)
            },
        )
        .expect_err("第二个默认项目被部分唯一索引拒绝");
    let WriteError::Op(ProjectError::Sql(sql)) = error else {
        panic!("应是注册表上的约束冲突：{error:?}");
    };
    assert!(sql.is_constraint());
    assert_eq!(entries(&runtime.global).len(), 1);
    // 失败也记账。
    let failure = list_events(&runtime.global)
        .expect("读事件")
        .into_iter()
        .find(|event| {
            event.outcome == "failure" && event.target.as_deref() == Some(second.as_str())
        })
        .expect("失败事件");
    assert_eq!(
        failure.detail.expect("有 detail")["error_class"],
        "sql_constraint"
    );
}

#[test]
fn prj_001_a_deleting_default_does_not_block_a_new_one() {
    // 部分唯一索引只管 state <> 'deleting' 的默认项目：删除的第一阶段之后，可以先有新的默认项目。
    let env = Env::new();
    let runtime = env.init();
    let old = runtime.default_project_id.clone();
    set_state_for_tests(&runtime.global, &old, ProjectState::Deleting).expect("改状态");
    let second = uuid_v7().expect("生成 ID");
    runtime
        .global
        .write(
            OpSpec::new(AuditAction::ProjectCreate, Via::Cli).target(&second),
            |tx| {
                store::insert_creating(tx, &second, true, &Attrs::default())
                    .map_err(ProjectError::from)
            },
        )
        .expect("删除中的默认项目不占位");
    assert_eq!(entries(&runtime.global).len(), 2);
}

#[test]
fn prj_001_finish_delete_refuses_a_project_that_is_not_deleting() {
    let env = Env::new();
    let runtime = env.init();
    let id = runtime.default_project_id.clone();
    let lock =
        LifecycleLock::acquire(&env.data_dir(), std::time::Duration::from_secs(5)).expect("取锁");
    let error = finish_delete(&runtime.project_env(), &id, &lock).expect_err("项目在 active");
    assert!(matches!(error, ProjectError::StateChanged), "{error}");
    assert!(
        project_dir(&env.data_dir(), &id)
            .join("project.key")
            .exists()
    );
    assert_eq!(entries(&runtime.global).len(), 1);

    let missing = uuid_v7().expect("生成 ID");
    let error = finish_delete(&runtime.project_env(), &missing, &lock).expect_err("没有这个项目");
    assert!(matches!(error, ProjectError::StateChanged), "{error}");
}

#[test]
fn prj_001_project_ids_from_the_registry_are_never_trusted_as_paths() {
    let env = Env::new();
    let runtime = env.init();
    let lock =
        LifecycleLock::acquire(&env.data_dir(), std::time::Duration::from_secs(5)).expect("取锁");
    for bad in ["..", "../keys", "a/b", "", "C:\\Windows", "not-a-uuid"] {
        let error = open_project_db(&runtime.project_env(), bad).expect_err("拒绝");
        assert!(matches!(error, ProjectError::InvalidId), "{bad:?}：{error}");
        let error = finish_delete(&runtime.project_env(), bad, &lock).expect_err("拒绝");
        assert!(matches!(error, ProjectError::InvalidId), "{bad:?}：{error}");
    }
    assert!(env.key_dir().join("master.key").exists());
}

#[test]
fn prj_001_recovery_with_nothing_pending_changes_nothing() {
    let env = Env::new();
    let runtime = env.init();
    let before = runtime.audit_event_total();
    let lock =
        LifecycleLock::acquire(&env.data_dir(), std::time::Duration::from_secs(5)).expect("取锁");
    let report = recover_pending(&runtime.project_env(), &lock).expect("恢复");
    assert_eq!(report, RecoveryReport::default());
    assert_eq!(report.total(), 0);
    assert!(!has_pending(&runtime.global).expect("查询"));
    assert_eq!(runtime.audit_event_total(), before);
    assert_eq!(
        find_default_project(&runtime.global).expect("查询"),
        Some(runtime.default_project_id.clone())
    );
}

#[test]
fn prj_001_each_project_has_its_own_independent_audit_chain() {
    let env = Env::new();
    let runtime = env.init();
    let project_db =
        open_project_db(&runtime.project_env(), &runtime.default_project_id).expect("项目库");
    for db in [&runtime.global, &project_db] {
        let ChainVerdict::Intact { events, .. } = verify_chain(db).expect("校验") else {
            panic!("审计链应完整");
        };
        assert!(events >= 1);
    }
    let seqs: Vec<u64> = list_events(&project_db)
        .expect("读事件")
        .iter()
        .map(|event| event.seq)
        .collect();
    assert_eq!(
        seqs,
        (1..=u64::try_from(seqs.len()).expect("长度")).collect::<Vec<_>>()
    );
    assert_ne!(
        id_text(&entries(&runtime.global)),
        Vec::<String>::new(),
        "注册表在全局库里，项目库里没有项目属性"
    );
}

#[test]
fn prj_001_state_names_round_trip_and_unknown_states_are_inert() {
    for state in [
        ProjectState::Creating,
        ProjectState::Active,
        ProjectState::Archived,
        ProjectState::Deleting,
    ] {
        assert_eq!(ProjectState::parse(state.as_str()), state);
    }
    assert_eq!(ProjectState::parse("from-the-future"), ProjectState::Other);
    assert!(ProjectState::Creating.is_pending() && ProjectState::Deleting.is_pending());
    assert!(!ProjectState::Active.is_pending() && !ProjectState::Other.is_pending());
}
