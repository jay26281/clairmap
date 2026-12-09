//! 初始化与运行时的测试（PLT-005、PLT-006、SEC-002、PRJ-001、LOG-001）。

use std::collections::BTreeSet;
use std::fs;
use std::sync::{Arc, Barrier};

use clairmap_contracts::cli::ErrorCode;
use clairmap_contracts::system::{InitStatus, InitStep};

use super::test_support::Env;
use super::*;
use crate::infra::ids::{is_uuid_v7, uuid_v7};
use crate::modules::audit::{ChainVerdict, EventSummary, list_events, verify_chain};
use crate::modules::project::{self, ProjectState, RegistryEntry};

fn status_of(report: &clairmap_contracts::system::InitReport, step: InitStep) -> InitStatus {
    report
        .steps
        .iter()
        .find(|result| result.step == step)
        .map(|result| result.status)
        .expect("步骤存在")
}

fn registry(db: &Db) -> Vec<RegistryEntry> {
    db.read(|view| Ok(project::registry_entries(view)?.unwrap_or_default()))
        .expect("读注册表")
}

fn events(db: &Db) -> Vec<EventSummary> {
    list_events(db).expect("读事件")
}

fn actions(events: &[EventSummary]) -> Vec<&str> {
    events.iter().map(|event| event.action.as_str()).collect()
}

#[test]
fn sec_005_parallel_first_opens_in_a_fresh_process() {
    const CHILD: &str = "CLAIRMAP_DB_TEST_COLD_START_CHILD";
    if std::env::var_os(CHILD).is_none() {
        // 测试进程里的 SQLite 通常已被别的用例初始化，必须在新进程里让几个运行时一起首启。
        let output = std::process::Command::new(std::env::current_exe().expect("测试可执行文件"))
            .args([
                "--exact",
                "runtime::tests::sec_005_parallel_first_opens_in_a_fresh_process",
            ])
            .env(CHILD, "1")
            .output()
            .expect("启动子进程");
        assert!(
            output.status.success(),
            "子进程失败：{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    const OPENERS: usize = 8;
    let envs: Vec<_> = (0..OPENERS).map(|_| Env::new()).collect();
    let start = Barrier::new(OPENERS);
    std::thread::scope(|scope| {
        for env in &envs {
            let start = &start;
            scope.spawn(move || {
                start.wait();
                let runtime = env.init();
                assert!(matches!(
                    verify_chain(&runtime.global).unwrap(),
                    ChainVerdict::Intact { .. }
                ));
            });
        }
    });
}

#[test]
fn plt_005_fresh_environment_initializes_without_any_input() {
    let env = Env::new();
    assert!(!env.key_dir().exists() && !env.data_dir().exists());
    let (runtime, notices) = env.open().expect("全新环境自动初始化");

    assert!(env.master_key_path().is_file());
    assert!(env.data_dir().join("client.json").is_file());
    assert!(env.data_dir().join("global.db").is_file());
    let default_dir = env
        .data_dir()
        .join("projects")
        .join(&runtime.default_project_id);
    assert!(default_dir.join("project.key").is_file());
    assert!(default_dir.join("project.db").is_file());

    let report = runtime.report();
    assert!(report.changed);
    for step in [
        InitStep::MasterKey,
        InitStep::DataDir,
        InitStep::ClientRecord,
        InitStep::GlobalDatabase,
        InitStep::DefaultProject,
    ] {
        assert_eq!(status_of(&report, step), InitStatus::Created, "{step:?}");
    }
    assert_eq!(report.recovered_projects, 0);
    assert!(report.master_key.exists && report.key_dir.exists && report.data_dir.exists);

    // 一次性提示：位置与备份建议，不含密钥内容。
    assert_eq!(notices.len(), 1);
    assert!(notices[0].contains(&env.master_key_path().display().to_string()));
    assert!(notices[0].contains("备份"));
    let key_file: serde_json::Value =
        serde_json::from_slice(&env.master_key_bytes()).expect("master.key 是 JSON");
    let secret = key_file["master_key"].as_str().expect("有密钥字段");
    assert!(!notices[0].contains(secret), "提示不得含密钥内容");
}

#[test]
fn plt_005_second_run_keeps_every_key_file_byte_identical() {
    let env = Env::new();
    let first = env.init();
    let project_key = env
        .data_dir()
        .join("projects")
        .join(&first.default_project_id)
        .join("project.key");
    let before = (
        env.master_key_bytes(),
        fs::read(env.data_dir().join("client.json")).expect("client.json"),
        fs::read(&project_key).expect("project.key"),
    );
    let first_ids = (
        first.client.client_id().to_string(),
        first.default_project_id.clone(),
    );
    drop(first);

    for _ in 0..2 {
        let (again, notices) = env.open().expect("再次运行");
        assert!(notices.is_empty(), "只有新生成主密钥时才提示");
        let report = again.report();
        assert!(!report.changed, "{report:?}");
        assert!(
            report
                .steps
                .iter()
                .all(|result| result.status == InitStatus::Existing),
            "{report:?}"
        );
        assert_eq!(
            (
                again.client.client_id().to_string(),
                again.default_project_id.clone()
            ),
            first_ids
        );
        drop(again);
        let after = (
            env.master_key_bytes(),
            fs::read(env.data_dir().join("client.json")).expect("client.json"),
            fs::read(&project_key).expect("project.key"),
        );
        assert_eq!(before, after, "重复运行不得改动任何密钥文件");
    }
}

#[test]
fn plt_005_interrupted_initialization_is_completed_without_overwriting() {
    // 只建好了 master.key。
    let env = Env::new();
    let master = create_master_key(&env.key_dir()).expect("建主密钥");
    drop(master);
    let master_bytes = env.master_key_bytes();
    let (runtime, notices) = env.open().expect("补齐");
    assert_eq!(env.master_key_bytes(), master_bytes, "不得覆盖主密钥");
    assert!(notices.is_empty(), "主密钥不是这次生成的，不再提示");
    let report = runtime.report();
    assert_eq!(
        status_of(&report, InitStep::MasterKey),
        InitStatus::Existing
    );
    assert_eq!(
        status_of(&report, InitStep::ClientRecord),
        InitStatus::Created
    );
    assert_eq!(
        status_of(&report, InitStep::GlobalDatabase),
        InitStatus::Created
    );
    assert_eq!(
        status_of(&report, InitStep::DefaultProject),
        InitStatus::Created
    );

    // 主密钥与客户端记录都已建好，全局库还没有。
    let env = Env::new();
    let master = create_master_key(&env.key_dir()).expect("建主密钥");
    let client = create_client(&env.data_dir(), &master).expect("建客户端记录");
    let client_bytes = fs::read(env.data_dir().join("client.json")).expect("client.json");
    let client_id = client.client_id().to_string();
    drop((master, client));
    let runtime = env.init();
    assert_eq!(
        fs::read(env.data_dir().join("client.json")).expect("client.json"),
        client_bytes,
        "不得覆盖客户端记录"
    );
    assert_eq!(runtime.client.client_id(), client_id);
    assert!(is_uuid_v7(&runtime.default_project_id));
}

#[test]
fn plt_005_failed_default_project_creation_rolls_back_and_the_next_run_resumes() {
    let env = Env::new();
    // 让项目目录建不出来：数据目录里的 projects 是个文件。主密钥先建好，否则“已有数据却没有主密钥”会先被拒绝。
    drop(create_master_key(&env.key_dir()).expect("建主密钥"));
    fs::create_dir_all(env.data_dir()).expect("建数据目录");
    fs::write(env.data_dir().join("projects"), b"blocker").expect("占位");
    let error = env.open().expect_err("创建默认项目失败");
    assert!(matches!(error, RuntimeError::Project(_)), "{error}");

    // 主密钥与客户端记录已经建好并保留；注册表里没有残留的 creating。
    let master_bytes = env.master_key_bytes();
    let (_, _, global) = env.open_parts();
    assert!(registry(&global).is_empty(), "失败的创建必须回滚登记");
    let log = events(&global);
    let begin = log
        .iter()
        .find(|event| event.action == "project_create" && event.outcome == "success")
        .expect("第一阶段的 begin 事件");
    assert_eq!(begin.detail.as_ref().expect("有 detail")["phase"], "begin");
    let failed = log
        .iter()
        .find(|event| event.action == "project_create" && event.outcome == "failure")
        .expect("回滚时记 failure");
    assert_eq!(
        failed.detail.as_ref().expect("有 detail")["error_class"],
        "create_failed"
    );
    assert_eq!(failed.target, begin.target);
    drop(global);

    // 排除故障后再次运行：补齐默认项目，已有的密钥原样保留。
    fs::remove_file(env.data_dir().join("projects")).expect("移走占位");
    let (runtime, notices) = env.open().expect("补齐");
    assert!(notices.is_empty());
    assert_eq!(env.master_key_bytes(), master_bytes);
    let report = runtime.report();
    assert_eq!(
        status_of(&report, InitStep::MasterKey),
        InitStatus::Existing
    );
    assert_eq!(
        status_of(&report, InitStep::DefaultProject),
        InitStatus::Created
    );
    assert_eq!(registry(&runtime.global).len(), 1);
}

#[test]
fn plt_005_a_crash_between_the_two_phases_is_rolled_back_at_startup() {
    let env = Env::new();
    let first = env.init();
    let old_id = first.default_project_id.clone();
    // 模拟崩溃在第一阶段之后：注册行停在 creating，目录还在。
    project::set_state_for_tests(&first.global, &old_id, ProjectState::Creating).expect("改状态");
    drop(first);
    let old_dir = env.data_dir().join("projects").join(&old_id);
    assert!(old_dir.exists());

    let (runtime, _) = env.open().expect("启动恢复");
    let report = runtime.report();
    assert_eq!(report.recovered_projects, 1);
    assert_eq!(
        status_of(&report, InitStep::DefaultProject),
        InitStatus::Recovered
    );
    assert_ne!(
        runtime.default_project_id, old_id,
        "回滚后重新建了一个新的默认项目"
    );
    assert!(!old_dir.exists(), "回滚要删掉目录");
    let entries = registry(&runtime.global);
    assert_eq!(entries.len(), 1);
    assert!(entries[0].is_default && entries[0].state == ProjectState::Active);

    let log = events(&runtime.global);
    let failed = log
        .iter()
        .find(|event| event.outcome == "failure")
        .expect("回滚记 failure");
    assert_eq!(failed.action, "project_create");
    assert_eq!(failed.target.as_deref(), Some(old_id.as_str()));
    let detail = failed.detail.as_ref().expect("有 detail");
    assert_eq!(detail["phase"], "failed");
    assert_eq!(detail["error_class"], "interrupted");
}

#[test]
fn plt_005_a_crash_in_the_middle_of_deleting_is_finished_at_startup() {
    let env = Env::new();
    let first = env.init();
    let old_id = first.default_project_id.clone();
    // 模拟删除命令做完第一阶段后崩溃；global.db 的迁移备份也在。
    project::set_state_for_tests(&first.global, &old_id, ProjectState::Deleting).expect("改状态");
    drop(first);
    let backups = env.data_dir().join("backups");
    fs::create_dir_all(&backups).expect("备份目录");
    fs::write(
        backups.join("global.db.20260101T000000Z.pre-migrate.bak"),
        b"old backup",
    )
    .expect("备份");

    let (runtime, _) = env.open().expect("启动恢复");
    assert_eq!(runtime.report().recovered_projects, 1);
    assert!(
        !env.data_dir().join("projects").join(&old_id).exists(),
        "项目目录（含 project.key）已删除"
    );
    assert!(
        !backups
            .join("global.db.20260101T000000Z.pre-migrate.bak")
            .exists(),
        "global.db 的迁移备份含项目名称，销毁项目时一并清理"
    );
    let entries = registry(&runtime.global);
    assert_eq!(entries.len(), 1, "旧项目的登记已删除，新的默认项目已建好");
    assert_ne!(entries[0].id, old_id);
    let destroyed = runtime
        .global
        .read(project::destroyed_count)
        .expect("读销毁记录");
    assert_eq!(destroyed, 1);
    let log = events(&runtime.global);
    let done = log
        .iter()
        .find(|event| event.action == "project_delete")
        .expect("删除完成的事件");
    assert_eq!(done.outcome, "success");
    assert_eq!(done.target.as_deref(), Some(old_id.as_str()));
}

#[test]
fn plt_005_refuses_to_create_a_new_master_key_when_data_already_exists() {
    let env = Env::new();
    drop(env.init());
    fs::remove_file(env.master_key_path()).expect("模拟主密钥丢失");

    let error = env.open().expect_err("数据已存在时不得悄悄新建主密钥");
    assert!(
        matches!(error, RuntimeError::MasterKeyLost { .. }),
        "{error}"
    );
    assert!(
        !env.master_key_path().exists(),
        "拒绝时不得创建任何密钥文件"
    );
    let command_error = CommandError::from(error);
    assert_eq!(command_error.code, ErrorCode::NotFound);
    assert!(command_error.message.contains("master.key"));
    assert!(command_error.hint.is_some());

    // 只拷走数据目录、换一个空的密钥目录同样拒绝，也不会新建。
    let other = Env::new();
    let copy = other.data_dir();
    copy_dir(&env.data_dir(), &copy);
    let error = other.open().expect_err("只有数据目录无法解开任何内容");
    assert!(
        matches!(error, RuntimeError::MasterKeyLost { .. }),
        "{error}"
    );
    assert!(!other.master_key_path().exists());
}

/// client.json 丢了而数据目录里已有全局库或项目目录：不自动新建设备身份（新身份的签名公钥与旧的不同，已有的审计检查点会被永久
/// 判为“签名密钥不是本机设备”，`log verify` 从此每次都失败），报 `NOT_FOUND` 并指向从备份恢复；拒绝时什么也不写。
/// 只有项目目录、没有全局库时同样拒绝（那是注册表丢失之外的另一种残缺，不能先换身份）。
#[test]
fn log_002_a_lost_client_record_next_to_existing_data_is_refused_not_silently_recreated() {
    let env = Env::new();
    let original = env.init().client.fingerprint().to_string();
    let client_path = env.data_dir().join(CLIENT_RECORD_FILE);
    let saved = fs::read(&client_path).expect("读 client.json");
    fs::remove_file(&client_path).expect("模拟 client.json 丢失");
    let pending = env.data_dir().join(INIT_PENDING_FILE);

    let error = env.open().expect_err("已有数据时不得悄悄新建设备身份");
    assert!(
        matches!(error, RuntimeError::ClientRecordLost { .. }),
        "{error}"
    );
    assert!(!client_path.exists(), "拒绝时不得新建 client.json");
    assert!(!pending.exists(), "拒绝时不写初始化待办标记");
    let command_error = CommandError::from(error);
    assert_eq!(command_error.code, ErrorCode::NotFound);
    assert!(
        command_error.message.contains("client.json"),
        "{command_error:?}"
    );
    assert!(
        command_error
            .hint
            .as_deref()
            .is_some_and(|hint| hint.contains("备份")),
        "{command_error:?}"
    );
    // 经命令同样拒绝（log verify 不会因此对着一个新身份报全部检查点无效）。
    let reply = env
        .engine()
        .run_command("log.verify", serde_json::json!({}));
    assert_eq!(
        reply.expect_err("拒绝").code,
        ErrorCode::NotFound,
        "不初始化新身份"
    );
    assert!(!client_path.exists());

    // 从备份放回 client.json 之后照常工作，身份不变。
    fs::write(&client_path, &saved).expect("放回 client.json");
    assert_eq!(env.init().client.fingerprint(), original);

    // 全局库还在时，提示只说 client.json，不说全局库丢了。
    assert!(
        !command_error.message.contains("global.db"),
        "{command_error:?}"
    );

    // 只有项目目录（全局库也没了）：同样拒绝，不先换身份；提示把“全局库也不在”一并说清，建议一并恢复两者。
    fs::remove_file(&client_path).expect("再次移走 client.json");
    for name in ["global.db", "global.db-wal", "global.db-shm"] {
        let _ = fs::remove_file(env.data_dir().join(name));
    }
    let error = env.open().expect_err("拒绝");
    assert!(
        matches!(
            error,
            RuntimeError::ClientRecordLost {
                global_db_missing: true,
                ..
            }
        ),
        "{error}"
    );
    assert!(!client_path.exists());
    let command_error = CommandError::from(error);
    assert_eq!(command_error.code, ErrorCode::NotFound);
    assert!(
        command_error.message.contains("client.json")
            && command_error.message.contains("global.db")
            && command_error.message.contains("也不在"),
        "{command_error:?}"
    );
    assert!(
        command_error
            .hint
            .as_deref()
            .is_some_and(|hint| hint.contains("client.json") && hint.contains("global.db")),
        "{command_error:?}"
    );
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("建目录");
    for entry in fs::read_dir(from).expect("读目录") {
        let entry = entry.expect("目录项");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("类型").is_dir() {
            copy_dir(&entry.path(), &target);
        } else if entry.file_name() != ".lifecycle.lock" {
            fs::copy(entry.path(), target).expect("复制文件");
        }
    }
}

#[test]
fn sec_002_a_foreign_master_key_cannot_open_the_data() {
    let env = Env::new();
    drop(env.init());
    // 另一个密钥目录里有另一把主密钥：解不开 client.json，报完整性错误且不改动任何文件。
    let stranger = Env::new();
    drop(create_master_key(&stranger.key_dir()).expect("另一把主密钥"));
    let client_before = fs::read(env.data_dir().join("client.json")).expect("client.json");
    let locations = Locations {
        key_dir: stranger.locations().key_dir,
        data_dir: env.locations().data_dir,
    };
    let error = open(&locations, Via::Cli).expect_err("主密钥不对");
    assert!(
        matches!(error, RuntimeError::Key(KeyError::Integrity { .. })),
        "{error}"
    );
    assert_eq!(CommandError::from(error).code, ErrorCode::Integrity);
    assert_eq!(
        fs::read(env.data_dir().join("client.json")).expect("client.json"),
        client_before
    );
}

#[test]
fn sec_002_a_damaged_master_key_is_reported_and_never_overwritten() {
    let env = Env::new();
    drop(env.init());
    let garbage = b"this is not a key file".to_vec();
    fs::write(env.master_key_path(), &garbage).expect("损坏 master.key");
    let error = env.open().expect_err("格式错误");
    assert!(
        matches!(error, RuntimeError::Key(KeyError::Format { .. })),
        "{error}"
    );
    assert_eq!(CommandError::from(error).code, ErrorCode::Integrity);
    assert_eq!(env.master_key_bytes(), garbage, "不得覆盖已有的 master.key");
}

#[test]
fn sec_002_master_key_is_private_to_the_current_user() {
    let env = Env::new();
    drop(env.init());
    let report = clairmap_platform::check_private_dir(&env.key_dir()).expect("检查权限");
    assert!(report.exists);
    assert!(
        report.findings.is_empty(),
        "自己创建的密钥目录不应有任何权限发现：{:?}",
        report.findings
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| fs::metadata(path).expect("元数据").permissions().mode() & 0o777;
        assert_eq!(mode(&env.master_key_path()), 0o600);
        assert_eq!(mode(&env.key_dir()), 0o700);
    }
}

#[test]
fn plt_005_the_key_dir_holds_only_the_master_key() {
    let env = Env::new();
    drop(env.init());
    let names: BTreeSet<String> = fs::read_dir(env.key_dir())
        .expect("读密钥目录")
        .map(|entry| {
            entry
                .expect("目录项")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(names, BTreeSet::from(["master.key".to_string()]));
}

#[test]
fn plt_005_concurrent_first_runs_end_up_with_one_identity_and_one_default_project() {
    let env = Env::new();
    let locations = env.locations();
    let workers = 4;
    let barrier = Arc::new(Barrier::new(workers));
    let handles: Vec<_> = (0..workers)
        .map(|_| {
            let locations = locations.clone();
            let barrier = Arc::clone(&barrier);
            std::thread::spawn(move || {
                barrier.wait();
                let (runtime, notices) = open(&locations, Via::Cli).expect("并发的首次运行");
                let report = runtime.report();
                (
                    runtime.client.client_id().to_string(),
                    runtime.default_project_id.clone(),
                    status_of(&report, InitStep::MasterKey),
                    notices.len(),
                )
            })
        })
        .collect();
    let results: Vec<_> = handles
        .into_iter()
        .map(|handle| handle.join().expect("线程正常结束"))
        .collect();

    let clients: BTreeSet<&str> = results.iter().map(|r| r.0.as_str()).collect();
    let defaults: BTreeSet<&str> = results.iter().map(|r| r.1.as_str()).collect();
    assert_eq!(clients.len(), 1, "只有一个客户端身份：{results:?}");
    assert_eq!(defaults.len(), 1, "只有一个默认项目：{results:?}");
    let created = results
        .iter()
        .filter(|result| result.2 == InitStatus::Created)
        .count();
    assert_eq!(created, 1, "只有一个进程真正生成了主密钥：{results:?}");
    assert_eq!(
        results.iter().map(|r| r.3).sum::<usize>(),
        1,
        "提示只出现一次"
    );

    let (_, _, global) = env.open_parts();
    let entries = registry(&global);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].state, ProjectState::Active);
}

#[test]
fn log_001_initialization_is_audited_in_the_global_and_project_chains() {
    let env = Env::new();
    let runtime = env.init();
    let default_id = runtime.default_project_id.clone();
    let client_id = runtime.client.client_id().to_string();

    let global = events(&runtime.global);
    let init = global
        .iter()
        .find(|event| event.action == "init")
        .expect("全局链有 init 事件");
    assert_eq!(init.outcome, "success");
    assert_eq!(init.via, "cli");
    assert_eq!(init.client_id, client_id);
    assert_eq!(init.target.as_deref(), Some(client_id.as_str()));
    let detail = init.detail.as_ref().expect("有 detail");
    assert_eq!(detail["master_key_created"], true);
    assert_eq!(detail["client_created"], true);
    assert_eq!(detail["global_db_created"], true);

    let phases: Vec<&str> = global
        .iter()
        .filter(|event| event.action == "project_create")
        .filter_map(|event| event.detail.as_ref()?["phase"].as_str())
        .collect();
    assert_eq!(phases, ["begin", "done"], "创建分两阶段，各一条事件");
    assert!(
        global
            .iter()
            .filter(|event| event.action == "project_create")
            .all(|event| event.target.as_deref() == Some(default_id.as_str()))
    );
    let migrated: BTreeSet<String> = global
        .iter()
        .filter(|event| event.action == "db_migrate")
        .filter_map(|event| Some(event.detail.as_ref()?["module"].as_str()?.to_string()))
        .collect();
    assert_eq!(
        migrated,
        BTreeSet::from([
            "sys".to_string(),
            "aud".to_string(),
            "prj".to_string(),
            "ext".to_string(),
            "llm".to_string()
        ])
    );
    // 事件里没有名称或路径一类的内容。
    let text = serde_json::to_string(&global.iter().map(|e| &e.detail).collect::<Vec<_>>())
        .expect("序列化");
    assert!(!text.contains("master.key") && !text.contains(&env.root().display().to_string()));
    assert!(matches!(
        verify_chain(&runtime.global).expect("校验"),
        ChainVerdict::Intact { .. }
    ));

    // 默认项目创建同时在项目链记一条。
    let project_db =
        project::open_project_db(&runtime.project_env(), &default_id).expect("打开默认项目库");
    let chain = events(&project_db);
    let created = chain
        .iter()
        .find(|event| event.action == "project_create")
        .expect("项目链有 project_create 事件");
    assert_eq!(created.project_id.as_deref(), Some(default_id.as_str()));
    assert_eq!(created.target.as_deref(), Some(default_id.as_str()));
    assert_eq!(created.outcome, "success");
    assert!(actions(&chain).contains(&"db_migrate"));
    assert!(matches!(
        verify_chain(&project_db).expect("校验"),
        ChainVerdict::Intact { .. }
    ));
}

#[test]
fn log_001_an_already_initialized_environment_adds_no_events() {
    let env = Env::new();
    let first = env.init();
    let before = first.audit_event_total();
    assert!(before > 0);
    drop(first);
    for _ in 0..2 {
        let again = env.init();
        assert_eq!(again.audit_event_total(), before, "重复运行不记事件");
    }
}

#[test]
fn prj_001_exactly_one_default_project_exists_and_it_is_active() {
    let env = Env::new();
    let runtime = env.init();
    let entries = registry(&runtime.global);
    assert_eq!(entries.len(), 1);
    let default = &entries[0];
    assert!(default.is_default && default.state == ProjectState::Active);
    assert_eq!(default.id, runtime.default_project_id);
    assert!(is_uuid_v7(&default.id), "ID 与普通项目一样是全局唯一 ID");
    assert_ne!(default.id, runtime.client.client_id());

    // 再次确保默认项目不会新建第二个。
    let lock = LifecycleLock::acquire(&env.data_dir(), Duration::from_secs(5)).expect("取锁");
    let again = project::ensure_default_project(&runtime.project_env(), &lock).expect("确保");
    assert_eq!(again, DefaultProject::Existing(default.id.clone()));
    assert_eq!(registry(&runtime.global).len(), 1);
}

#[test]
fn plt_006_two_fresh_environments_get_different_client_ids_and_keys() {
    let a = Env::new();
    let b = Env::new();
    let (ra, rb) = (a.init(), b.init());
    let (ia, ib) = (ra.client_info(), rb.client_info());
    assert!(is_uuid_v7(&ia.client_id) && is_uuid_v7(&ib.client_id));
    assert_ne!(ia.client_id, ib.client_id);
    assert_ne!(ia.fingerprint, ib.fingerprint);
    assert_ne!(ia.signing_public_key, ib.signing_public_key);
    assert_eq!(ia.fingerprint.len(), 64);
    assert_eq!(ia.suite, CipherSuite::StdV1);
    // 重新加载得到同一份身份。
    drop(ra);
    assert_eq!(a.init().client_info(), ia);
}

#[test]
fn plt_005_lifecycle_lock_serializes_and_is_not_counted_as_data() {
    let env = Env::new();
    fs::create_dir_all(env.data_dir()).expect("建数据目录");
    let held = LifecycleLock::try_acquire(&env.data_dir())
        .expect("取锁")
        .expect("空闲时拿得到");
    assert!(
        LifecycleLock::try_acquire(&env.data_dir())
            .expect("取锁")
            .is_none(),
        "持有期间别人拿不到"
    );
    assert!(matches!(
        LifecycleLock::acquire(&env.data_dir(), Duration::from_millis(80)),
        Err(ProjectError::LockTimeout { .. })
    ));
    drop(held);
    assert!(
        LifecycleLock::try_acquire(&env.data_dir())
            .expect("取锁")
            .is_some(),
        "释放后可以再取"
    );
    // 锁文件不是数据：数据目录里只有锁文件时仍是全新环境。
    assert!(!data_present(&env.data_dir()));
}

// ---------------------------------------------------------------------------------------------
// RUN-02：一次性提示与 init 事件不依赖“本次运行是否一路成功”
// ---------------------------------------------------------------------------------------------

fn init_events(db: &Db) -> Vec<EventSummary> {
    events(db)
        .into_iter()
        .filter(|event| event.action == "init")
        .collect()
}

#[test]
fn plt_005_the_key_notice_and_the_init_event_wait_for_the_first_fully_successful_run() {
    let env = Env::new();
    // 第一次运行：主密钥、客户端记录与全局库都建好了，随后中途失败。
    fail_next_open_after_global_db();
    let error = env.open().expect_err("中途失败");
    assert!(matches!(error, RuntimeError::Io { .. }), "{error}");
    assert!(env.master_key_path().is_file());
    assert!(env.data_dir().join("client.json").is_file());
    assert!(env.data_dir().join("global.db").is_file());
    assert!(
        env.data_dir().join(INIT_PENDING_FILE).is_file(),
        "留下待办标记：提示与 init 事件还没有处理"
    );
    let marker = fs::read_to_string(env.data_dir().join(INIT_PENDING_FILE)).expect("读标记");
    let master_text = String::from_utf8(env.master_key_bytes()).expect("master.key 是 JSON 文本");
    let secret =
        serde_json::from_str::<serde_json::Value>(&master_text).expect("JSON")["master_key"]
            .as_str()
            .expect("密钥字段")
            .to_string();
    assert!(!marker.contains(&secret), "标记里没有任何秘密：{marker}");
    let master_bytes = env.master_key_bytes();
    {
        let (_, _, global) = env.open_parts();
        assert!(
            init_events(&global).is_empty(),
            "失败的那次没有记 init 事件"
        );
    }

    // 第二次运行：最终成功，提示恰好一次，init 事件恰好一条，内容是累计新建的东西。
    let (runtime, notices) = env.open().expect("重跑补齐");
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].contains(&env.master_key_path().display().to_string()));
    assert!(notices[0].contains("备份"));
    assert!(!notices[0].contains(&secret), "提示不含密钥内容");
    assert_eq!(env.master_key_bytes(), master_bytes, "不覆盖主密钥");
    assert!(
        !env.data_dir().join(INIT_PENDING_FILE).exists(),
        "成功之后标记删除"
    );
    let report = runtime.report();
    assert_eq!(
        status_of(&report, InitStep::MasterKey),
        InitStatus::Existing
    );
    assert_eq!(
        status_of(&report, InitStep::DefaultProject),
        InitStatus::Created
    );
    let recorded = init_events(&runtime.global);
    assert_eq!(recorded.len(), 1, "{recorded:?}");
    let detail = recorded[0].detail.as_ref().expect("有 detail");
    assert_eq!(detail["master_key_created"], true);
    assert_eq!(detail["client_created"], true);
    assert_eq!(detail["global_db_created"], true);
    assert_eq!(recorded[0].outcome, "success");
    drop(runtime);

    // 之后的运行：既不提示，也不再记 init 事件。
    for _ in 0..2 {
        let (again, notices) = env.open().expect("再次运行");
        assert!(notices.is_empty(), "{notices:?}");
        assert_eq!(init_events(&again.global).len(), 1);
        assert!(!again.report().changed);
    }
}

#[test]
fn plt_005_a_run_that_fails_twice_still_shows_one_notice_and_records_one_init_event() {
    let env = Env::new();
    for _ in 0..2 {
        fail_next_open_after_global_db();
        env.open().expect_err("中途失败");
    }
    let (runtime, notices) = env.open().expect("终于成功");
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(init_events(&runtime.global).len(), 1);
    assert_eq!(
        init_events(&runtime.global)[0]
            .detail
            .as_ref()
            .expect("有 detail")["master_key_created"],
        true
    );
}

/// 主密钥是前一次没做完的运行在不能限制访问的密钥目录里建的（ADR-0033 的补充，2026-12-02）：最终成功的那次重新判定密钥目录，
/// 照样提醒一次，同一条进报告的 `warnings`；之后的运行不再提醒。
// REQ: SEC-002
#[test]
fn sec_002_a_key_dir_without_access_control_is_warned_about_in_the_run_that_finally_succeeds() {
    let env = Env::new();
    let _forced = crate::test_support::force_no_access_control_under(&env.key_dir());
    fail_next_open_after_global_db();
    env.open().expect_err("中途失败");
    assert!(env.master_key_path().is_file());
    let (runtime, notices) = env.open().expect("重跑补齐");
    let reminders: Vec<&String> = notices
        .iter()
        .filter(|notice| notice.starts_with("风险提醒："))
        .collect();
    assert_eq!(reminders.len(), 1, "{notices:?}");
    let report = runtime.report();
    assert_eq!(report.warnings.len(), 1, "{:?}", report.warnings);
    assert_eq!(
        reminders[0],
        &format!("风险提醒：{}", report.warnings[0].message)
    );
    drop(runtime);
    let (again, notices) = env.open().expect("再次运行");
    assert!(notices.is_empty(), "{notices:?}");
    assert!(again.report().warnings.is_empty());
}

#[test]
fn plt_005_the_pending_marker_is_not_data_and_forces_the_slow_path_until_it_is_cleared() {
    let env = Env::new();
    fail_next_open_after_global_db();
    env.open().expect_err("中途失败");
    // 标记不算“已有数据”：它不含用户内容，也不依赖主密钥。
    assert!(!DATA_MARKERS.contains(&INIT_PENDING_FILE));
    // 重合的目录布局里，标记是本程序自己的条目，不会被当作密钥目录里的无关文件。
    assert!(key_dir::is_own_data_entry(std::ffi::OsStr::new(
        INIT_PENDING_FILE
    )));
    // 有标记就走慢路径（才会补提示与事件）：本次成功后标记没了，下一次走快路径。
    drop(env.open().expect("补齐"));
    let (_, notices) = env.open().expect("快路径");
    assert!(notices.is_empty());
}

// ---------------------------------------------------------------------------------------------
// RUN-05：注册表丢失时不悄悄新建
// ---------------------------------------------------------------------------------------------

fn remove_global_db(env: &Env) {
    for name in ["global.db", "global.db-wal", "global.db-shm"] {
        let _ = fs::remove_file(env.data_dir().join(name));
    }
}

#[test]
fn plt_005_a_missing_global_database_next_to_project_directories_is_not_silently_rebuilt() {
    let env = Env::new();
    let first = env.init();
    let old_default = first.default_project_id.clone();
    drop(first);
    remove_global_db(&env);

    let error = env.open().expect_err("注册表丢了，不能悄悄新建");
    assert!(
        matches!(error, RuntimeError::RegistryLost { projects: 1, .. }),
        "{error}"
    );
    assert!(
        !env.data_dir().join("global.db").exists(),
        "拒绝时不新建全局库"
    );
    assert!(
        env.data_dir()
            .join("projects")
            .join(&old_default)
            .join("project.key")
            .is_file(),
        "旧项目原样保留"
    );
    let command_error = CommandError::from(error);
    assert_eq!(command_error.code, ErrorCode::Integrity);
    let hint = command_error.hint.expect("有恢复建议");
    assert!(
        hint.contains("global.db") && hint.contains("备份"),
        "{hint}"
    );
}

#[test]
fn plt_005_an_empty_global_database_next_to_project_directories_is_not_silently_rebuilt() {
    // 只拷了没带 -wal 的 global.db：库是空的（刚迁移、没有任何登记），projects 下却有旧项目。
    let env = Env::new();
    let first = env.init();
    let old_default = first.default_project_id.clone();
    drop(first);
    remove_global_db(&env);
    drop(env.open_parts()); // 新建一个空的、已迁移的全局库
    assert!(env.data_dir().join("global.db").is_file());

    let error = env.open().expect_err("空库不能当作注册表");
    assert!(
        matches!(error, RuntimeError::RegistryLost { projects: 1, .. }),
        "{error}"
    );
    let (_, _, global) = env.open_parts();
    assert!(registry(&global).is_empty(), "没有新建默认项目");
    drop(global);
    assert!(
        env.data_dir().join("projects").join(&old_default).is_dir(),
        "旧项目目录没有被动过"
    );

    // 确认旧项目可以丢弃：移走 projects 目录之后，才会重新建默认项目。
    fs::rename(
        env.data_dir().join("projects"),
        env.data_dir().join("projects-moved"),
    )
    .expect("移走");
    let runtime = env.init();
    assert_ne!(runtime.default_project_id, old_default);
}

#[test]
fn plt_005_a_stray_unregistered_directory_next_to_a_healthy_registry_does_not_stop_the_run() {
    // 注册表是好的，只是 projects 下多了一个没登记的目录：运行时不拒绝（doctor 报告 PROJECT_ORPHAN_DIR）。
    let env = Env::new();
    drop(env.init());
    let orphan = uuid_v7().expect("ID");
    fs::create_dir_all(env.data_dir().join("projects").join(&orphan)).expect("孤儿目录");
    let (runtime, notices) = env.open().expect("照常运行");
    assert!(notices.is_empty(), "{notices:?}");
    assert_eq!(registry(&runtime.global).len(), 1);
}

#[test]
fn plt_005_transient_database_errors_are_retryable_conflicts_with_a_matching_hint() {
    let busy = RuntimeError::Db(DbError::Busy {
        path: PathBuf::from("global.db"),
    });
    let command_error = CommandError::from(busy);
    assert_eq!(command_error.code, ErrorCode::Conflict);
    let hint = command_error.hint.expect("有建议");
    assert!(
        hint.contains("稍后重试") && !hint.contains("从备份恢复"),
        "占用不是损坏，不建议恢复备份：{hint}"
    );
    let storage = RuntimeError::Db(DbError::Storage {
        path: PathBuf::from("global.db"),
        reason: "磁盘已满",
    });
    let command_error = CommandError::from(storage);
    assert_eq!(command_error.code, ErrorCode::Internal);
    assert!(
        command_error.hint.expect("有建议").contains("剩余空间"),
        "存储问题不建议恢复备份"
    );
}

// ---------------------------------------------------------------------------------------------
// WER 排除登记（docs/specs/sandbox.md 第 15.1 节）。测试构建里登记表是线程内的模拟（`test_support::ThreadWer`），
// 不改动本机注册表。
// ---------------------------------------------------------------------------------------------

/// 首次运行的自动初始化登记一次（`created`）；之后的显式 `init` 读回已有（`existing`），不算改动；快路径不登记。
// REQ: SBX-002
#[test]
fn sbx_002_init_registers_the_wer_exclusion_once_and_reports_existing_afterwards() {
    use super::test_support::with_fake_wer;
    let env = Env::new();
    let (first, _) = open_for_init(&env.locations(), Via::Cli).expect("首次初始化");
    let report = first.report();
    assert_eq!(
        status_of(&report, InitStep::WerExclusion),
        InitStatus::Created
    );
    assert_eq!(
        report.steps.iter().rev().nth(1).map(|result| result.step),
        Some(InitStep::WerExclusion),
        "排在 runtime_acl 之前、其余步骤之后"
    );
    assert!(with_fake_wer(|wer| wer
        .registered
        .contains(&worker_exe_names()[0])));
    drop(first);

    // 快路径（其他需要状态的命令）不登记。
    let calls = with_fake_wer(|wer| wer.register_calls);
    let (fast, _) = env.open().expect("快路径");
    assert!(
        fast.report()
            .steps
            .iter()
            .all(|result| result.step != InitStep::WerExclusion)
    );
    assert_eq!(with_fake_wer(|wer| wer.register_calls), calls);
    drop(fast);

    // 显式的 init 每次都登记并读回。
    let (again, _) = open_for_init(&env.locations(), Via::Cli).expect("再次 init");
    let report = again.report();
    assert_eq!(
        status_of(&report, InitStep::WerExclusion),
        InitStatus::Existing
    );
    assert!(!report.changed, "{report:?}");
    assert_eq!(with_fake_wer(|wer| wer.register_calls), calls + 1);
}

/// 这一步失败（登记被拒、读回失败、读回仍缺）只记 `failed`：`init` 照常成功，其余步骤照常完成，不算改动。
// REQ: SBX-002
#[test]
fn sbx_002_a_failed_wer_exclusion_does_not_fail_init() {
    use super::test_support::{FakeWer, with_fake_wer};
    let cases: [fn(&mut FakeWer); 3] = [
        |wer| wer.fail_register = true,
        |wer| wer.fail_status = true,
        |wer| wer.lose_after_register = true,
    ];
    for setup in cases {
        with_fake_wer(|wer| *wer = FakeWer::default());
        with_fake_wer(setup);
        let env = Env::new();
        let (runtime, _) = open_for_init(&env.locations(), Via::Cli).expect("init 照常成功");
        let report = runtime.report();
        assert_eq!(
            status_of(&report, InitStep::WerExclusion),
            InitStatus::Failed
        );
        assert_eq!(status_of(&report, InitStep::MasterKey), InitStatus::Created);
        assert_eq!(
            status_of(&report, InitStep::DefaultProject),
            InitStatus::Created
        );
        drop(runtime);
        let (again, _) = open_for_init(&env.locations(), Via::Cli).expect("再次 init");
        let report = again.report();
        assert_eq!(
            status_of(&report, InitStep::WerExclusion),
            InitStatus::Failed
        );
        assert!(!report.changed, "失败不算改动：{report:?}");
    }
    with_fake_wer(|wer| *wer = FakeWer::default());
}

/// 非 Windows 记 `skipped`，不算改动。
// REQ: SBX-002
#[test]
fn sbx_002_the_wer_exclusion_is_skipped_off_windows() {
    use super::test_support::with_fake_wer;
    with_fake_wer(|wer| wer.skip = true);
    let env = Env::new();
    drop(env.init());
    let (again, _) = open_for_init(&env.locations(), Via::Cli).expect("init");
    let report = again.report();
    assert_eq!(
        status_of(&report, InitStep::WerExclusion),
        InitStatus::Skipped
    );
    assert!(!report.changed, "{report:?}");
    // 平台层在非 Windows 上真的回答“跳过”，不碰任何东西；Windows 上真实登记的往返由平台层的测试覆盖。
    #[cfg(not(windows))]
    {
        assert_eq!(wer_exclusion_step(&SystemWer), InitStatus::Skipped);
        assert_eq!(revoke_wer_exclusion(&SystemWer).expect("非 Windows"), 0);
    }
}

/// 补齐了缺的文件名记 `repaired`；读回里缺任何一个都记 `failed`；撤销返回实际撤销的个数，本来没有的不算错误。
// REQ: SBX-002
#[test]
fn sbx_002_wer_exclusion_outcomes_map_to_init_statuses_and_can_be_revoked() {
    use clairmap_platform::sandbox::RegisterOutcome;

    use super::test_support::{ThreadWer, with_fake_wer};

    struct Scripted(RegisterOutcome, bool);
    impl WerRegistry for Scripted {
        fn register(&self, _: &[&str]) -> io::Result<RegisterOutcome> {
            Ok(self.0)
        }
        fn status(&self, names: &[&str]) -> io::Result<Vec<(String, bool)>> {
            Ok(names
                .iter()
                .map(|name| ((*name).to_string(), self.1))
                .collect())
        }
        fn unregister(&self, _: &[&str]) -> io::Result<usize> {
            Ok(0)
        }
    }
    for (outcome, status) in [
        (RegisterOutcome::Created, InitStatus::Created),
        (RegisterOutcome::Exists, InitStatus::Existing),
        (RegisterOutcome::Repaired, InitStatus::Repaired),
        (RegisterOutcome::Skipped, InitStatus::Skipped),
    ] {
        assert_eq!(wer_exclusion_step(&Scripted(outcome, true)), status);
    }
    assert_eq!(
        wer_exclusion_step(&Scripted(RegisterOutcome::Repaired, false)),
        InitStatus::Failed
    );
    assert!(step_changed(InitStatus::Repaired) && !step_changed(InitStatus::Skipped));
    assert!(!step_changed(InitStatus::Failed) && !step_changed(InitStatus::Existing));

    with_fake_wer(|wer| wer.registered.clear());
    assert_eq!(wer_exclusion_step(&ThreadWer), InitStatus::Created);
    assert_eq!(revoke_wer_exclusion(&ThreadWer).expect("撤销"), 1);
    assert_eq!(revoke_wer_exclusion(&ThreadWer).expect("再撤销"), 0);
    let names = worker_exe_names();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    assert_eq!(
        ThreadWer.status(&names).expect("读回"),
        vec![(names[0].to_string(), false)]
    );
    assert!(names[0].starts_with(crate::product::WORKER_BIN_NAME));
    if cfg!(windows) {
        assert_eq!(names, ["clairmap-worker.exe"]);
    }
}

// ---------------------------------------------------------------------------------------------
// runtime 子目录的授权（docs/specs/sandbox.md 第 3.3、15.1 节）。测试构建里授权是线程内的模拟
// （`test_support::ThreadRuntimeAcl`），不改动任何目录的访问控制；真实授权的往返只在 Windows 上、只对临时目录做。
// ---------------------------------------------------------------------------------------------

/// 步骤函数的各种情形（替身）：跳过、已有、新授、补齐、失败；已正确时不调用授权；任何情形下授权只对 `runtime` 子目录自己。
// REQ: SBX-001
#[test]
fn sbx_001_runtime_acl_step_outcomes() {
    use clairmap_platform::sandbox::{Observed, RuntimeDirStatus};

    use super::test_support::{
        FakeRuntimeAcl, ThreadRuntimeAcl, runtime_dir_with_worker, with_fake_runtime_acl,
    };

    struct Case {
        name: &'static str,
        windows: bool,
        dir: PathBuf,
        setup: fn(&mut FakeRuntimeAcl),
        before: RuntimeDirStatus,
        expected: InitStatus,
        grants: usize,
    }
    let status = |capability: bool, restricted: bool, ancestor: Observed<bool>| RuntimeDirStatus {
        capability_read: Observed::Value(capability),
        restricted_read: Observed::Value(restricted),
        granted_on_ancestor: ancestor,
    };
    let ok = || Observed::Value(false);

    let temp = tempfile::TempDir::new().expect("临时目录");
    let runtime = runtime_dir_with_worker(&temp.path().join("app"));
    let missing_dir = temp.path().join("absent").join("runtime");
    let empty_dir = temp.path().join("empty").join("runtime");
    fs::create_dir_all(&empty_dir).expect("没有 worker 的 runtime");
    let file_not_dir = temp.path().join("file").join("runtime");
    fs::create_dir_all(file_not_dir.parent().expect("上级")).expect("上级目录");
    fs::write(&file_not_dir, b"not a dir").expect("同名文件");

    let case = |name, windows, dir: &PathBuf, before, expected, grants| Case {
        name,
        windows,
        dir: dir.clone(),
        setup: |_| {},
        before,
        expected,
        grants,
    };
    let cases = [
        case(
            "非 Windows",
            false,
            &runtime,
            status(false, false, ok()),
            InitStatus::Skipped,
            0,
        ),
        case(
            "目录不存在",
            true,
            &missing_dir,
            status(false, false, ok()),
            InitStatus::Skipped,
            0,
        ),
        case(
            "没有 worker",
            true,
            &empty_dir,
            status(false, false, ok()),
            InitStatus::Skipped,
            0,
        ),
        case(
            "不是目录",
            true,
            &file_not_dir,
            status(false, false, ok()),
            InitStatus::Skipped,
            0,
        ),
        case(
            "已正确",
            true,
            &runtime,
            status(true, true, ok()),
            InitStatus::Existing,
            0,
        ),
        case(
            "两项都缺",
            true,
            &runtime,
            status(false, false, ok()),
            InitStatus::Created,
            1,
        ),
        case(
            "缺 Users 读权限",
            true,
            &runtime,
            status(true, false, ok()),
            InitStatus::Repaired,
            1,
        ),
        case(
            "缺 capability 读权限",
            true,
            &runtime,
            status(false, true, ok()),
            InitStatus::Repaired,
            1,
        ),
        Case {
            setup: |fake| fake.fail_grant = true,
            ..case(
                "授权失败",
                true,
                &runtime,
                status(false, false, ok()),
                InitStatus::Failed,
                1,
            )
        },
        Case {
            setup: |fake| fake.grant_ineffective = true,
            ..case(
                "授权后读回仍不对",
                true,
                &runtime,
                status(false, false, ok()),
                InitStatus::Failed,
                1,
            )
        },
        case(
            "授在上级目录",
            true,
            &runtime,
            status(true, true, Observed::Value(true)),
            InitStatus::Failed,
            1,
        ),
        case(
            "读不出来",
            true,
            &runtime,
            status(false, false, Observed::Unreadable),
            InitStatus::Failed,
            1,
        ),
    ];
    for case in cases {
        with_fake_runtime_acl(|fake| {
            *fake = FakeRuntimeAcl::default();
            fake.status = case.before.clone();
            (case.setup)(fake);
        });
        assert_eq!(
            runtime_acl_step(case.windows, &case.dir, &ThreadRuntimeAcl),
            case.expected,
            "{}",
            case.name
        );
        let grants = with_fake_runtime_acl(|fake| std::mem::take(&mut fake.grants));
        assert_eq!(grants.len(), case.grants, "{}：授权调用次数", case.name);
        assert!(
            grants.iter().all(|target| *target == case.dir),
            "{}：授权只对 runtime 子目录自己，不对上级目录：{grants:?}",
            case.name
        );
    }
    assert!(!missing_dir.exists(), "不建目录");
    assert!(file_not_dir.is_file(), "不动同名文件");
    with_fake_runtime_acl(|fake| *fake = FakeRuntimeAcl::default());
}

/// 首次运行的自动初始化与显式 `init` 都带 `runtime_acl` 一步（排在 WER 之后），快路径不做；
/// 显式 `init` 在快路径之后补做，读回已正确时记 `existing`、不再授权。
// REQ: SBX-001
#[test]
fn sbx_001_init_reports_the_runtime_acl_step_and_fast_path_skips_it() {
    use super::test_support::{FakeRuntimeAcl, runtime_dir_with_worker, with_fake_runtime_acl};

    // 缺省（取不到 runtime 子目录）：记 skipped，不算改动。
    with_fake_runtime_acl(|fake| *fake = FakeRuntimeAcl::default());
    let env = Env::new();
    let (first, _) = open_for_init(&env.locations(), Via::Cli).expect("首次初始化");
    let report = first.report();
    assert_eq!(
        status_of(&report, InitStep::RuntimeAcl),
        InitStatus::Skipped
    );
    assert_eq!(
        report.steps.last().map(|result| result.step),
        Some(InitStep::RuntimeAcl),
        "排在最后"
    );
    drop(first);

    // 有 runtime 子目录与 worker 的环境：首次运行（走慢路径的 open）授权。
    let env = Env::new();
    let runtime = runtime_dir_with_worker(&env.root().join("app"));
    with_fake_runtime_acl(|fake| fake.runtime_dir = Some(runtime.clone()));
    let (first, _) = env.open().expect("首次运行");
    assert_eq!(
        status_of(&first.report(), InitStep::RuntimeAcl),
        InitStatus::Created
    );
    drop(first);
    assert_eq!(with_fake_runtime_acl(|fake| fake.grants.len()), 1);

    // 快路径不做。
    let (fast, _) = env.open().expect("快路径");
    assert!(
        fast.report()
            .steps
            .iter()
            .all(|result| result.step != InitStep::RuntimeAcl)
    );
    drop(fast);
    assert_eq!(with_fake_runtime_acl(|fake| fake.grants.len()), 1);

    // 显式 init 在快路径之后补做：已正确，记 existing，不再授权，不算改动。
    let (again, _) = open_for_init(&env.locations(), Via::Cli).expect("再次 init");
    let report = again.report();
    assert_eq!(
        status_of(&report, InitStep::RuntimeAcl),
        InitStatus::Existing
    );
    assert_eq!(
        report.steps.last().map(|result| result.step),
        Some(InitStep::RuntimeAcl)
    );
    assert!(!report.changed, "{report:?}");
    assert_eq!(with_fake_runtime_acl(|fake| fake.grants.len()), 1);
    drop(again);
    with_fake_runtime_acl(|fake| *fake = FakeRuntimeAcl::default());
}

/// 这一步失败只记 `failed`：`init` 照常成功，其余步骤照常完成，不算改动；不进审计链。
// REQ: SBX-001
#[test]
fn sbx_001_a_failed_runtime_acl_does_not_fail_init() {
    use super::test_support::{FakeRuntimeAcl, runtime_dir_with_worker, with_fake_runtime_acl};

    let env = Env::new();
    let runtime = runtime_dir_with_worker(&env.root().join("app"));
    with_fake_runtime_acl(|fake| {
        *fake = FakeRuntimeAcl::default();
        fake.runtime_dir = Some(runtime.clone());
        fake.fail_grant = true;
    });
    let (state, _) = open_for_init(&env.locations(), Via::Cli).expect("init 照常成功");
    let report = state.report();
    assert_eq!(status_of(&report, InitStep::RuntimeAcl), InitStatus::Failed);
    assert_eq!(status_of(&report, InitStep::MasterKey), InitStatus::Created);
    assert_eq!(
        status_of(&report, InitStep::DefaultProject),
        InitStatus::Created
    );
    let events_before = state.audit_event_total();
    drop(state);

    let (again, _) = open_for_init(&env.locations(), Via::Cli).expect("再次 init");
    let report = again.report();
    assert_eq!(status_of(&report, InitStep::RuntimeAcl), InitStatus::Failed);
    assert!(!report.changed, "失败不算改动：{report:?}");
    assert_eq!(again.audit_event_total(), events_before, "不进审计链");
    drop(again);
    with_fake_runtime_acl(|fake| *fake = FakeRuntimeAcl::default());
}

/// 平台层在非 Windows 上没有要授的权限：生产实现的授权什么也不做，这一步记 `skipped`。
// REQ: SBX-001
#[cfg(not(windows))]
#[test]
fn sbx_001_runtime_acl_is_skipped_off_windows() {
    let temp = tempfile::TempDir::new().expect("临时目录");
    let runtime = super::test_support::runtime_dir_with_worker(temp.path());
    assert_eq!(
        runtime_acl_step(cfg!(windows), &runtime, &SystemRuntimeAcl),
        InitStatus::Skipped
    );
    SystemRuntimeAcl
        .grant(&runtime)
        .expect("非 Windows 无事可做");
}

/// 真实的授权往返（只在 Windows 上；只动临时目录里的 `runtime` 子目录，它归当前用户，不需要提升，不改机器级设置）：
/// 第一次授权（原来没有 Users 读权限记 `created`，有则 `repaired`），第二次 `existing`；读回三项都对。
// REQ: SBX-001
#[cfg(windows)]
#[test]
fn sbx_001_runtime_acl_step_grants_a_real_runtime_dir_once() {
    use clairmap_platform::sandbox::{Observed, runtime_dir_status};

    let temp = tempfile::TempDir::new().expect("临时目录");
    let runtime = super::test_support::runtime_dir_with_worker(&temp.path().join("app"));
    let capability = crate::infra::sandbox::RUNTIME_CAPABILITY;
    let before = runtime_dir_status(&runtime, capability);
    assert_eq!(before.capability_read, Observed::Value(false), "{before:?}");
    let expected = if before.restricted_read.is(&true) {
        InitStatus::Repaired
    } else {
        InitStatus::Created
    };
    assert_eq!(
        runtime_acl_step(true, &runtime, &SystemRuntimeAcl),
        expected
    );
    assert_eq!(
        runtime_acl_step(true, &runtime, &SystemRuntimeAcl),
        InitStatus::Existing
    );
    let after = runtime_dir_status(&runtime, capability);
    assert_eq!(after.capability_read, Observed::Value(true), "{after:?}");
    assert_eq!(after.restricted_read, Observed::Value(true), "{after:?}");
    assert_eq!(
        after.granted_on_ancestor,
        Observed::Value(false),
        "{after:?}"
    );
    temp.close().expect("删掉临时目录");
}
