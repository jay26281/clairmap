//! 启动恢复与被中断的删除的测试（RUN-01、RUN-03；PRJ-006、SEC-011、LOG-008、ADR-0028 第 4 条）：
//! 一个项目的恢复失败不拖垮其余命令；恢复重做时销毁记录用删除之前测得的规模；删除之后 global.db 的 WAL 被截断。

use std::fs;
use std::path::Path;
use std::time::Duration;

use clairmap_contracts::cli::ErrorCode;
use clairmap_contracts::system::{InitStatus, InitStep};

use super::*;
use crate::modules::audit::{EventSummary, list_events};
use crate::runtime::test_support::Env;
use crate::runtime::{Runtime, RuntimeError, project_error_code};

fn lock(env: &Env) -> LifecycleLock {
    LifecycleLock::acquire(&env.data_dir(), Duration::from_secs(5)).expect("取生命周期锁")
}

fn new_project(env: &Env, runtime: &Runtime, company: &str, short: &str) -> String {
    create(
        &runtime.project_env(),
        &lock(env),
        &NewProject {
            company_name: company.to_string(),
            short_name: short.to_string(),
            ..NewProject::default()
        },
    )
    .expect("创建项目")
    .id
}

fn events_of(runtime: &Runtime, action: &str) -> Vec<EventSummary> {
    list_events(&runtime.global)
        .expect("读事件")
        .into_iter()
        .filter(|event| event.action == action)
        .collect()
}

/// 占住项目目录里的东西，让删除这个目录失败（模拟杀毒软件、索引服务、资源管理器占用）；离开作用域时放开。
struct Blocker {
    #[cfg(windows)]
    _file: fs::File,
    #[cfg(unix)]
    dir: std::path::PathBuf,
}

/// 让 `dir` 删不掉。无法做到（比如以 root 运行，目录权限拦不住）时返回 `None`，调用的测试直接跳过。
fn block_removal(dir: &Path) -> Option<Blocker> {
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // 共享读写、不共享删除：别人删这个文件会得到“正在被另一个进程使用”（os error 32）。
        let file = fs::OpenOptions::new()
            .read(true)
            .share_mode(1 | 2)
            .open(dir.join(PROJECT_DB_FILE))
            .expect("占用 project.db");
        Some(Blocker { _file: file })
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o500)).expect("去掉写权限");
        let probe = dir.join(".probe");
        if fs::File::create(&probe).is_ok() {
            // 拦不住（root）：还原并放弃。
            let _ = fs::remove_file(&probe);
            let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
            return None;
        }
        Some(Blocker {
            dir: dir.to_path_buf(),
        })
    }
}

#[cfg(unix)]
impl Drop for Blocker {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&self.dir, fs::Permissions::from_mode(0o700));
    }
}

/// 项目目录里每个文件的（相对路径，字节数），用来独立算清单摘要。
fn listing(dir: &Path) -> Vec<(String, u64)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, u64)>) {
        for entry in fs::read_dir(dir).expect("读目录").flatten() {
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).expect("元数据");
            if meta.is_dir() {
                walk(root, &path, out);
            } else {
                let relative = path
                    .strip_prefix(root)
                    .expect("在目录之内")
                    .components()
                    .map(|part| part.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/");
                out.push((relative, meta.len()));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out
}

#[test]
fn prj_006_a_deletion_blocked_by_an_open_file_does_not_block_other_commands() {
    let env = Env::new();
    let runtime = env.init();
    let a = new_project(&env, &runtime, "甲公司", "甲");
    let b = new_project(&env, &runtime, "乙公司", "乙");
    let dir_a = project_dir(&env.data_dir(), &a);
    fs::create_dir_all(dir_a.join("objects")).expect("objects");
    fs::write(dir_a.join("objects").join("o1"), b"12345").expect("对象");
    let before = project_size(&runtime.project_env(), &a).expect("规模");
    let Some(guard) = block_removal(&dir_a) else {
        return;
    };

    // 删除的第二阶段被占用挡住：明确的错误，说明密钥是否已销毁，登记留在 deleting。
    let error = delete_project(&runtime.project_env(), &a, &lock(&env)).expect_err("目录被占用");
    assert!(
        matches!(error, ProjectError::DeleteIncomplete { .. }),
        "{error}"
    );
    assert_eq!(project_error_code(&error), ErrorCode::Conflict);
    #[cfg(windows)]
    {
        // Windows 上先删的 project.key 没被占用，已经销毁；占用的只是 project.db。
        assert!(
            matches!(
                error,
                ProjectError::DeleteIncomplete {
                    key_destroyed: true,
                    ..
                }
            ),
            "{error}"
        );
        assert!(!dir_a.join("project.key").exists());
        assert!(error.to_string().contains("项目密钥已经销毁"), "{error}");
    }
    drop(runtime);

    // 下一次运行：启动恢复重试失败，但运行时照常加载，别的项目与全局命令都能用。
    let (runtime, notices) = env.open().expect("一个项目卡住不拖垮运行时");
    assert_eq!(runtime.report().recovered_projects, 0);
    assert!(
        notices
            .iter()
            .any(|notice| notice.contains(&a) && notice.contains("删除")),
        "应提示卡住的项目：{notices:?}"
    );
    assert!(
        notices.iter().all(|notice| !notice.contains("甲公司")),
        "提示不含名称：{notices:?}"
    );
    assert_eq!(select(&runtime.global, &b).expect("B 照常").id, b);
    current(&runtime.global, None).expect("当前项目照常");
    let stuck = list_records(&runtime.global)
        .expect("列项目")
        .into_iter()
        .find(|record| record.id == a)
        .expect("卡住的项目仍有登记");
    assert_eq!(stuck.state, ProjectState::Deleting);
    // 针对卡住的项目：明确的错误，不是含糊的“找不到”；按名称看不到它。
    assert!(
        matches!(
            select(&runtime.global, &a),
            Err(ProjectError::Pending { ref id, deleting: true }) if *id == a
        ),
        "完整 ID"
    );
    // UUIDv7 的前几位是时间：相近时间创建的 A 与 B 共用 8 位前缀。前缀同时指到可用的 B 与卡住的 A 时必须报含糊，
    // 不能因为 A 暂时不可选就悄悄落到 B 上。
    if b[..8] == a[..8] {
        assert!(
            matches!(
                select(&runtime.global, &a[..8]),
                Err(ProjectError::Ambiguous { ref ids }) if ids.contains(&a) && ids.contains(&b)
            ),
            "共用前缀"
        );
    }
    assert!(matches!(
        select(&runtime.global, "甲公司"),
        Err(ProjectError::NotFound)
    ));
    assert!(matches!(
        current(&runtime.global, Some(&a)),
        Err(ProjectError::Pending { .. })
    ));
    // 写操作也照常：归档 B。
    let (_, changed) = set_archived(&runtime.project_env(), &b, true).expect("归档 B");
    assert!(changed);
    drop(runtime);

    // 占用放开之后的下一次运行：恢复做完，销毁记录是删除之前的规模（含已经删掉的 project.key）。
    drop(guard);
    let (runtime, notices) = env.open().expect("恢复");
    assert!(notices.is_empty(), "{notices:?}");
    assert_eq!(runtime.report().recovered_projects, 1);
    assert!(!dir_a.exists());
    let records = destroyed_records(&runtime.global).expect("销毁记录");
    assert_eq!(records.len(), 1);
    assert_eq!(
        (
            records[0].object_count as u64,
            records[0].file_count as u64,
            records[0].byte_count as u64
        ),
        before,
        "销毁记录是删除之前的规模，不是残缺目录的"
    );
}

#[test]
fn prj_001_a_creating_project_whose_rollback_is_blocked_does_not_block_other_commands() {
    let env = Env::new();
    let runtime = env.init();
    let a = new_project(&env, &runtime, "甲公司", "甲");
    // 模拟崩溃在创建的两阶段之间。
    set_state_for_tests(&runtime.global, &a, ProjectState::Creating).expect("改状态");
    let dir_a = project_dir(&env.data_dir(), &a);
    let Some(guard) = block_removal(&dir_a) else {
        return;
    };
    drop(runtime);

    let (runtime, notices) = env.open().expect("一个项目卡住不拖垮运行时");
    assert_eq!(runtime.report().recovered_projects, 0);
    assert!(
        notices
            .iter()
            .any(|notice| notice.contains(&a) && notice.contains("创建")),
        "{notices:?}"
    );
    assert!(matches!(
        select(&runtime.global, &a),
        Err(ProjectError::Pending {
            deleting: false,
            ..
        })
    ));
    assert!(dir_a.exists(), "回滚没做完，目录还在");
    // 其余照常：新建项目。
    new_project(&env, &runtime, "乙公司", "乙");
    drop(runtime);

    drop(guard);
    let (runtime, notices) = env.open().expect("恢复");
    assert!(notices.is_empty(), "{notices:?}");
    assert_eq!(runtime.report().recovered_projects, 1);
    assert!(!dir_a.exists());
    assert!(
        !list_records(&runtime.global)
            .expect("列项目")
            .iter()
            .any(|record| record.id == a)
    );
    let failed = events_of(&runtime, "project_create")
        .into_iter()
        .find(|event| event.outcome == "failure" && event.target.as_deref() == Some(a.as_str()))
        .expect("回滚记 failure");
    assert_eq!(
        failed.detail.expect("有 detail")["error_class"],
        "interrupted"
    );
}

#[test]
fn prj_001_a_default_project_that_cannot_be_rolled_back_is_reported_clearly_and_retried() {
    // 默认项目自己停在 creating 且回滚被挡住：没有可用的默认项目，也不能再建第二个——
    // 这是唯一让整个运行时失败的情形，但错误明确，释放占用后下次运行自动恢复。
    let env = Env::new();
    let first = env.init();
    let id = first.default_project_id.clone();
    set_state_for_tests(&first.global, &id, ProjectState::Creating).expect("改状态");
    drop(first);
    let dir = project_dir(&env.data_dir(), &id);
    let Some(guard) = block_removal(&dir) else {
        return;
    };

    let error = env.open().expect_err("默认项目卡住");
    let RuntimeError::DefaultProjectStuck { id: stuck, reason } = &error else {
        panic!("应是 DefaultProjectStuck：{error}");
    };
    assert_eq!(*stuck, id);
    assert!(!reason.is_empty());
    assert!(error.to_string().contains(&id), "{error}");
    let command_error = crate::commands::CommandError::from(error);
    assert_eq!(command_error.code, ErrorCode::Conflict);
    assert!(command_error.hint.is_some());

    drop(guard);
    let (runtime, _) = env.open().expect("放开之后自动恢复");
    assert_ne!(runtime.default_project_id, id, "回滚之后重新建了默认项目");
    let report = runtime.report();
    assert_eq!(report.recovered_projects, 1);
    assert!(report.steps.iter().any(|result| {
        result.step == InitStep::DefaultProject && result.status == InitStatus::Recovered
    }));
}

#[test]
fn log_008_an_interrupted_deletion_still_records_the_original_size() {
    let env = Env::new();
    let runtime = env.init();
    let penv = runtime.project_env();
    let id = new_project(&env, &runtime, "甲公司", "甲");
    let dir = project_dir(&env.data_dir(), &id);
    fs::create_dir_all(dir.join("objects").join("ab")).expect("objects");
    fs::write(dir.join("objects").join("ab").join("o1"), b"12345").expect("对象 1");
    fs::write(dir.join("objects").join("o2"), b"678").expect("对象 2");
    let (objects, files, bytes) = project_size(&penv, &id).expect("规模");
    let expected_digest = manifest_digest(&listing(&dir));

    // 第一阶段提交之后崩溃在第二阶段的中途：project.key 与一个对象已经删掉。
    begin_delete(&penv, &id, &lock(&env)).expect("第一阶段");
    fs::remove_file(dir.join("project.key")).expect("模拟已删 project.key");
    fs::remove_file(dir.join("objects").join("o2")).expect("模拟已删一个对象");
    assert_ne!(
        manifest_digest(&listing(&dir)),
        expected_digest,
        "此刻的目录已经残缺"
    );

    let deleted = finish_delete(&penv, &id, &lock(&env)).expect("恢复做完");
    let record = &deleted.record;
    assert_eq!(
        (
            record.object_count as u64,
            record.file_count as u64,
            record.byte_count as u64
        ),
        (objects, files, bytes),
        "销毁记录是删除之前的规模"
    );
    assert_eq!(
        record.manifest_digest.as_deref(),
        Some(expected_digest.as_str()),
        "清单摘要对应真实被销毁的文件清单"
    );
    let done = events_of(&runtime, "project_delete")
        .into_iter()
        .find(|event| event.detail.as_ref().is_some_and(|d| d["phase"] == "done"))
        .expect("done 事件");
    let detail = done.detail.expect("有 detail");
    assert_eq!(detail["objects"], objects);
    assert!(
        detail.get("measured_after_partial").is_none(),
        "测量值来自第一阶段，不是事后量的：{detail}"
    );
}

#[test]
fn log_008_a_deletion_without_a_saved_measure_is_measured_late_and_says_so() {
    // 旧数据（本迁移之前就停在 deleting 的行）或只是被改了状态：没有第一阶段存下的测量值，退回现场测量并在事件里标明。
    let env = Env::new();
    let runtime = env.init();
    let id = new_project(&env, &runtime, "甲公司", "甲");
    set_state_for_tests(&runtime.global, &id, ProjectState::Deleting).expect("改状态");
    let deleted = finish_delete(&runtime.project_env(), &id, &lock(&env)).expect("做完");
    assert!(deleted.record.file_count >= 2);
    let done = events_of(&runtime, "project_delete")
        .into_iter()
        .find(|event| event.detail.as_ref().is_some_and(|d| d["phase"] == "done"))
        .expect("done 事件");
    assert_eq!(
        done.detail.expect("有 detail")["measured_after_partial"],
        true
    );
}

#[test]
fn sec_011_the_wal_of_the_global_database_is_truncated_after_a_project_is_destroyed() {
    let env = Env::new();
    let runtime = env.init();
    let id = new_project(&env, &runtime, "机密客户示例有限公司", "机密客户");
    let deleted = delete_project(&runtime.project_env(), &id, &lock(&env)).expect("删除");
    assert!(deleted.wal_truncated);
    let wal = env.data_dir().join("global.db-wal");
    assert!(
        fs::metadata(&wal).map_or(true, |meta| meta.len() == 0),
        "删除之后 -wal 已截断，被删项目的旧页不留在里面"
    );
}

#[test]
fn prj_001_the_registry_lost_guard_ignores_stray_files_and_non_id_names() {
    let env = Env::new();
    let runtime = env.init();
    let projects = env.data_dir().join(PROJECTS_DIR);
    fs::write(projects.join("README.txt"), b"stray").expect("杂项");
    fs::create_dir_all(projects.join("not-a-project-id")).expect("非 ID 的目录");
    let dirs = project_dirs_on_disk(&env.data_dir()).expect("列目录");
    assert_eq!(dirs, std::slice::from_ref(&runtime.default_project_id));
    assert!(
        !registry_is_empty(&runtime.global).expect("读注册表"),
        "默认项目已登记"
    );
}
