//! 主密钥导出与导入命令的测试（SEC-014；ADR-0033 第 5 节，决策 D39）：导出文件的权限与不覆盖、先审计后出效果、
//! 导入的四种情形、解不开数据时什么也不写、延后补记的完整流程与查重、标记不符、两个崩溃点的恢复、
//! 输出与错误信息与审计里没有密钥材料（SEC-006）。

use std::fs;
use std::path::{Path, PathBuf};

use clairmap_contracts::audit::Via;
use clairmap_contracts::cli::ErrorCode;
use clairmap_contracts::keystore::{KEY_IMPORT_PENDING_VERSION, KeyImportPending};
use clairmap_contracts::system::{
    DoctorReport, FindingLevel, InitReport, InitStatus, InitStep, KeyExportResult, KeyImportAudit,
    KeyImportResult, KeyImportStatus,
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::*;
use crate::Engine;
use crate::doctor::codes;
use crate::infra::crypto::keystore::transfer::test_hooks as keystore_hooks;
use crate::infra::crypto::keystore::{
    KEY_IMPORT_PENDING_FILE, create_master_key, load_client, load_master_key, read_import_marker,
    read_master_key_file, write_import_marker,
};
use crate::modules::audit::{EventSummary, list_events};
use crate::runtime::key_transfer_hooks;
use crate::runtime::test_support::Env;

fn ok<T: DeserializeOwned>(engine: &Engine, name: &str, params: Value) -> T {
    let reply = engine
        .run_command(name, params)
        .unwrap_or_else(|error| panic!("{name} 应成功：{error}"));
    assert!(reply.error.is_none(), "{name}：{:?}", reply.error);
    serde_json::from_value(reply.data).expect("输出符合契约")
}

fn fail(engine: &Engine, name: &str, params: Value) -> CommandError {
    match engine.run_command(name, params) {
        Err(error) => error,
        Ok(reply) => panic!("{name} 应失败：{:?}", reply.data),
    }
}

fn export(engine: &Engine, file: &Path) -> KeyExportResult {
    ok(
        engine,
        "key.export",
        json!({ "file": file.display().to_string() }),
    )
}

fn import(engine: &Engine, file: &Path) -> KeyImportResult {
    ok(
        engine,
        "key.import",
        json!({ "file": file.display().to_string() }),
    )
}

/// 直接读全局链（不经引擎、不触发初始化或补记）上某个动作的事件。
fn global_events(env: &Env, action: &str) -> Vec<EventSummary> {
    events_at(&env.key_dir(), &env.data_dir(), action)
}

fn events_at(key_dir: &Path, data_dir: &Path, action: &str) -> Vec<EventSummary> {
    let master = load_master_key(key_dir).expect("读主密钥");
    let client = load_client(data_dir, &master).expect("读客户端记录");
    let global =
        crate::runtime::open_global_db(data_dir, &master, client.client_id(), Via::Cli, false)
            .expect("打开全局库");
    list_events(&global)
        .expect("读事件")
        .into_iter()
        .filter(|event| event.action == action)
        .collect()
}

/// `master.key` 里 base64 形式的主密钥（检查它不出现在任何输出里）。
fn master_key_text(path: &Path) -> String {
    let value: Value = serde_json::from_slice(&fs::read(path).expect("读密钥文件")).expect("JSON");
    value["master_key"]
        .as_str()
        .expect("master_key 字段")
        .to_string()
}

/// 一个全新的、与环境无关的主密钥备份文件。
fn fresh_backup(dir: &Path) -> PathBuf {
    let keys = dir.join("other-keys");
    create_master_key(&keys).expect("另一把主密钥");
    let backup = dir.join("other.backup");
    fs::copy(keys.join("master.key"), &backup).expect("复制备份");
    backup
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .expect("列目录")
        .map(|entry| {
            entry
                .expect("目录项")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    names.sort();
    names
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

fn assert_only_owner_can_access(path: &Path) {
    #[cfg(windows)]
    for sid in ["S-1-1-0", "S-1-5-32-545", "S-1-5-11"] {
        assert_eq!(
            clairmap_platform::win::effective_rights_for(path, sid).expect("有效权限"),
            0,
            "{sid} 不应对 {} 有任何权限",
            path.display()
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(path).expect("元数据").permissions().mode();
        assert_eq!(mode & 0o077, 0, "{}：{mode:o}", path.display());
    }
}

// ---------------------------------------------------------------------------------------------
// 导出
// ---------------------------------------------------------------------------------------------

// REQ: SEC-014
#[test]
fn sec_014_export_writes_a_private_verified_copy_and_never_overwrites() {
    let env = Env::new();
    let engine = env.engine();
    let out = env.root().join("backup");
    fs::create_dir_all(&out).expect("目标目录");
    let file = out.join("master-key.backup");

    let result = export(&engine, &file);
    assert_eq!(result.file, file.display().to_string());
    assert!(result.warnings.is_empty(), "{:?}", result.warnings);
    // 导出文件与 master.key 是同一把主密钥、同一种格式，只授当前用户；目标目录里没有临时文件残留。
    let exported = read_master_key_file(&file).expect("导出文件可读");
    let installed = read_master_key_file(&env.master_key_path()).expect("主密钥");
    assert!(exported.same_key(&installed));
    assert_eq!(result.key_id, installed.key_id());
    assert_only_owner_can_access(&file);
    assert_eq!(names(&out), ["master-key.backup"]);
    let notices = engine.take_notices();
    assert!(
        notices
            .iter()
            .any(|notice| notice.contains("主密钥已导出到") && notice.contains("明文主密钥")),
        "妥善保管的一次性提示：{notices:?}"
    );

    // 审计：全局链一条 key_export，target 是主密钥 ID，detail 只有保护方式。
    let events = global_events(&env, "key_export");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].outcome, "success");
    assert_eq!(events[0].target.as_deref(), Some(installed.key_id()));
    assert_eq!(events[0].detail, Some(json!({ "protection": "none" })));

    // 目标已存在：拒绝，文件原样，不记事件。
    let before = fs::read(&file).expect("读导出文件");
    let error = fail(
        &engine,
        "key.export",
        json!({ "file": file.display().to_string() }),
    );
    assert_eq!(error.code, ErrorCode::Conflict, "{}", error.message);
    assert_eq!(fs::read(&file).expect("读导出文件"), before);
    assert_eq!(global_events(&env, "key_export").len(), 1);
    assert_eq!(names(&out), ["master-key.backup"]);
}

// REQ: SEC-014
#[test]
fn sec_014_export_refuses_the_data_dir_the_key_dir_and_standard_output() {
    let env = Env::new();
    let engine = env.engine();
    engine.run_command("init", Value::Null).expect("初始化");
    for target in [
        env.data_dir().join("backup.key"),
        env.data_dir().join("projects").join("backup.key"),
        env.key_dir().join("backup.key"),
    ] {
        let error = fail(
            &engine,
            "key.export",
            json!({ "file": target.display().to_string() }),
        );
        assert_eq!(error.code, ErrorCode::Usage, "{}", error.message);
        assert!(!target.exists());
    }
    let error = fail(&engine, "key.export", json!({ "file": "-" }));
    assert_eq!(error.code, ErrorCode::Usage);
    let missing = env.root().join("no-such-dir").join("backup.key");
    let error = fail(
        &engine,
        "key.export",
        json!({ "file": missing.display().to_string() }),
    );
    assert_eq!(error.code, ErrorCode::NotFound);
    assert!(
        global_events(&env, "key_export").is_empty(),
        "被拒绝的导出不记事件"
    );
}

// REQ: SEC-014
#[test]
fn sec_014_export_into_a_cloud_sync_folder_still_exports_but_warns() {
    let env = Env::new();
    let engine = env.engine();
    let cloud = env.root().join("OneDrive").join("备份");
    fs::create_dir_all(&cloud).expect("目录");
    let file = cloud.join("master-key.backup");
    let result = export(&engine, &file);
    assert!(file.is_file(), "照常导出");
    assert!(
        result
            .warnings
            .iter()
            .any(|warning| warning.code.starts_with("CLOUD_SYNC_")),
        "{:?}",
        result.warnings
    );
}

// REQ: SEC-014
#[test]
fn sec_014_export_audits_first_and_records_a_failure_when_publishing_fails() {
    let env = Env::new();
    let engine = env.engine();
    engine.run_command("init", Value::Null).expect("初始化");
    let out = env.root().join("backup");
    fs::create_dir_all(&out).expect("目标目录");
    let file = out.join("master-key.backup");

    // 发布之前：事件已经提交，目标文件还没有出现。
    let (key_dir, data_dir, probe_file) = (env.key_dir(), env.data_dir(), file.clone());
    keystore_hooks::on_next_export_publish(move || {
        assert!(!probe_file.exists(), "发布之前目标不得出现");
        assert_eq!(
            events_at(&key_dir, &data_dir, "key_export").len(),
            1,
            "先审计"
        );
        Err(std::io::Error::other("测试注入的发布失败"))
    });
    let error = fail(
        &engine,
        "key.export",
        json!({ "file": file.display().to_string() }),
    );
    assert_eq!(error.code, ErrorCode::Internal, "{}", error.message);
    assert!(error.message.contains("补记"), "{}", error.message);
    assert!(!file.exists());
    assert!(names(&out).is_empty(), "临时文件已删除：{:?}", names(&out));
    let events = global_events(&env, "key_export");
    let outcomes: Vec<&str> = events.iter().map(|event| event.outcome.as_str()).collect();
    assert_eq!(outcomes, ["success", "failure"]);
    assert_eq!(
        events[1].detail.as_ref().expect("detail")["error_class"],
        "publish_failed"
    );
}

// ---------------------------------------------------------------------------------------------
// 导入
// ---------------------------------------------------------------------------------------------

// REQ: SEC-014
#[test]
fn sec_014_import_into_an_empty_key_dir_installs_and_defers_the_audit() {
    let env = Env::new();
    let engine = env.engine();
    let backup = fresh_backup(&env.root());
    let result = import(&engine, &backup);
    assert_eq!(result.status, KeyImportStatus::Installed);
    assert_eq!(result.audit, Some(KeyImportAudit::Deferred));
    assert!(!result.data_verified);
    assert!(result.master_key.exists);
    let installed = read_master_key_file(&env.master_key_path()).expect("已安装");
    assert!(installed.same_key(&read_master_key_file(&backup).expect("备份")));
    assert_only_owner_can_access(&env.master_key_path());
    // 待补记标记：只授当前用户、只有版本、key_id、导入时间与执行导入的入口。不自动初始化：数据目录没有被建出来。
    let marker_path = env.key_dir().join(KEY_IMPORT_PENDING_FILE);
    assert_only_owner_can_access(&marker_path);
    let marker = read_import_marker(&env.key_dir())
        .expect("读标记")
        .expect("有标记");
    assert_eq!(marker.key_id, installed.key_id());
    assert_eq!(marker.version, KEY_IMPORT_PENDING_VERSION);
    assert_eq!(marker.via, Some(Via::Cli));
    assert!(!env.data_dir().exists(), "key import 不自动初始化");
    assert_eq!(
        names(&env.key_dir()),
        [
            KEY_IMPORT_PENDING_FILE.to_string(),
            "master.key".to_string()
        ]
    );
    // 下一步建议是 doctor。
    let spec = find("key.import").expect("已登记");
    assert!(
        spec.suggestions(&Value::Null)
            .iter()
            .any(|step| step.starts_with("clairmap doctor"))
    );
}

// REQ: SEC-014
#[test]
fn sec_014_import_of_the_same_key_changes_nothing_and_another_key_is_a_conflict() {
    let env = Env::new();
    let engine = env.engine();
    engine.run_command("init", Value::Null).expect("初始化");
    let master_before = env.master_key_bytes();
    let events_before = global_events(&env, "key_import").len();

    // 同一把：什么也不改，不记事件。
    let same = env.root().join("same.backup");
    fs::copy(env.master_key_path(), &same).expect("复制");
    let result = import(&engine, &same);
    assert_eq!(result.status, KeyImportStatus::AlreadyPresent);
    assert_eq!(result.audit, None);
    assert_eq!(env.master_key_bytes(), master_before);
    assert_eq!(global_events(&env, "key_import").len(), events_before);

    // 另一把：拒绝，提示先把现有的移走；master.key 原样，没有标记。
    let other = fresh_backup(&env.root());
    let error = fail(
        &engine,
        "key.import",
        json!({ "file": other.display().to_string() }),
    );
    assert_eq!(error.code, ErrorCode::Conflict, "{}", error.message);
    assert!(
        error
            .hint
            .as_deref()
            .is_some_and(|hint| hint.contains("移")),
        "{error:?}"
    );
    assert_eq!(env.master_key_bytes(), master_before);
    assert!(!env.key_dir().join(KEY_IMPORT_PENDING_FILE).exists());
}

// REQ: SEC-014
#[test]
fn sec_014_import_next_to_existing_data_verifies_the_key_and_records_the_audit_at_once() {
    // 换机：源环境导出主密钥；新机器上先拷数据目录、再导入。
    let source = Env::new();
    let source_engine = source.engine();
    source_engine
        .run_command("init", Value::Null)
        .expect("源环境初始化");
    let backup = source.root().join("master-key.backup");
    export(&source_engine, &backup);
    drop(source_engine);
    let source_global = source.open_parts().2;
    let default_id = crate::modules::project::find_default_project(&source_global)
        .expect("查询")
        .expect("默认项目");
    drop(source_global);

    let env = Env::new();
    copy_dir(&source.data_dir(), &env.data_dir());
    let engine = env.engine();
    let result = import(&engine, &backup);
    assert_eq!(result.status, KeyImportStatus::Installed);
    assert!(result.data_verified, "安装之前核对了已有数据");
    assert_eq!(result.audit, Some(KeyImportAudit::Recorded));
    assert!(
        !env.key_dir().join(KEY_IMPORT_PENDING_FILE).exists(),
        "已记就删标记"
    );
    let events = global_events(&env, "key_import");
    assert_eq!(events.len(), 1);
    let detail = events[0].detail.as_ref().expect("detail");
    assert_eq!(detail["protection"], "none");
    assert_eq!(detail["deferred"], false);
    assert!(
        detail["imported_at"]
            .as_str()
            .is_some_and(|at| at.len() == 24)
    );
    // 全部项目可正常读取（SEC-014 的验收）。
    let projects: Value = ok(&engine, "project.list", json!({}));
    assert!(
        projects.to_string().contains(&default_id),
        "导入密钥并拷入数据目录后，项目照常可读：{projects}"
    );
}

// REQ: SEC-014
#[test]
fn sec_014_a_key_that_cannot_open_the_data_writes_nothing() {
    let source = Env::new();
    source
        .engine()
        .run_command("init", Value::Null)
        .expect("源环境初始化");
    let wrong = fresh_backup(&source.root());
    // 三种可核对的数据：client.json；没有它时看 global.db；都没有时看 project.key。
    for strip in [
        &[][..],
        &["client.json"][..],
        &["client.json", "global.db"][..],
    ] {
        let env = Env::new();
        copy_dir(&source.data_dir(), &env.data_dir());
        for name in strip {
            fs::remove_file(env.data_dir().join(name)).expect("移走");
            let _ = fs::remove_file(env.data_dir().join(format!("{name}-wal")));
        }
        let error = fail(
            &env.engine(),
            "key.import",
            json!({ "file": wrong.display().to_string() }),
        );
        assert_eq!(
            error.code,
            ErrorCode::Integrity,
            "{strip:?}：{}",
            error.message
        );
        assert!(
            error.message.contains("没有安装任何东西"),
            "{}",
            error.message
        );
        assert!(
            !env.key_dir().exists(),
            "{strip:?}：密钥目录一个文件都没有写"
        );
    }
}

// ---------------------------------------------------------------------------------------------
// 延后补记
// ---------------------------------------------------------------------------------------------

// REQ: SEC-014
#[test]
fn sec_014_a_deferred_import_is_recorded_by_the_first_write_command_exactly_once() {
    let env = Env::new();
    let engine = env.engine();
    let backup = fresh_backup(&env.root());
    import(&engine, &backup);
    let marker = read_import_marker(&env.key_dir())
        .expect("读")
        .expect("标记");

    // 只读命令：会自动初始化，但不补记。
    ok::<Value>(&engine, "client.info", Value::Null);
    assert!(
        env.key_dir().join(KEY_IMPORT_PENDING_FILE).exists(),
        "只读命令不补记"
    );
    assert!(global_events(&env, "key_import").is_empty());
    drop(engine);

    // init 是写命令：它建好全局状态之后、自己的报告之前补记。主密钥是导入的那把（已存在），其余在 client info 时已建好。
    let engine = env.engine();
    let report: InitReport = ok(&engine, "init", Value::Null);
    let master = report
        .steps
        .iter()
        .find(|step| step.step == InitStep::MasterKey)
        .expect("步骤");
    assert_eq!(master.status, InitStatus::Existing);
    assert!(
        !env.key_dir().join(KEY_IMPORT_PENDING_FILE).exists(),
        "补记后标记消失"
    );
    let events = global_events(&env, "key_import");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].target.as_deref(), Some(marker.key_id.as_str()));
    let detail = events[0].detail.as_ref().expect("detail");
    assert_eq!(detail["deferred"], true);
    assert_eq!(detail["imported_at"], marker.imported_at.as_str());

    // 再来写命令：不重复。
    ok::<Value>(
        &engine,
        "config.set",
        json!({ "key": "sandbox.min_level", "value": "L2" }),
    );
    ok::<Value>(&engine, "init", Value::Null);
    assert_eq!(global_events(&env, "key_import").len(), 1);
}

// REQ: SEC-014
#[test]
fn sec_014_import_first_then_copy_the_data_in_and_the_first_write_records_it() {
    let source = Env::new();
    let source_engine = source.engine();
    source_engine
        .run_command("init", Value::Null)
        .expect("源环境初始化");
    let backup = source.root().join("master-key.backup");
    export(&source_engine, &backup);
    drop(source_engine);

    // 新机器：先导入（还没有数据，审计延后），再拷入数据目录。
    let env = Env::new();
    let engine = env.engine();
    let result = import(&engine, &backup);
    assert_eq!(result.audit, Some(KeyImportAudit::Deferred));
    copy_dir(&source.data_dir(), &env.data_dir());
    let before = global_events(&env, "key_import").len();
    assert_eq!(before, 0);

    ok::<Value>(
        &engine,
        "config.set",
        json!({ "key": "sandbox.min_level", "value": "L2" }),
    );
    let events = global_events(&env, "key_import");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].detail.as_ref().expect("detail")["deferred"], true);
    assert!(!env.key_dir().join(KEY_IMPORT_PENDING_FILE).exists());
    // 补记在本命令自己的事件之前（先审计后出效果）。
    let (_, _, global) = env.open_parts();
    let all = list_events(&global).expect("事件");
    let import_seq = all
        .iter()
        .find(|event| event.action == "key_import")
        .expect("导入")
        .seq;
    let change_seq = all
        .iter()
        .rfind(|event| event.action == "config_change")
        .expect("配置")
        .seq;
    assert!(import_seq < change_seq, "{import_seq} < {change_seq}");
}

// REQ: SEC-014
#[test]
fn sec_014_a_marker_for_another_key_is_neither_recorded_nor_removed_and_doctor_warns() {
    let env = Env::new();
    let engine = env.engine();
    engine.run_command("init", Value::Null).expect("初始化");
    write_import_marker(
        &env.key_dir(),
        &KeyImportPending {
            version: KEY_IMPORT_PENDING_VERSION,
            key_id: "0123456789abcdef".to_string(),
            imported_at: "2026-12-01T00:00:00.000Z".to_string(),
            via: Some(Via::Mcp),
        },
    )
    .expect("写标记");
    ok::<Value>(
        &engine,
        "config.set",
        json!({ "key": "sandbox.min_level", "value": "L2" }),
    );
    assert!(
        env.key_dir().join(KEY_IMPORT_PENDING_FILE).exists(),
        "不删除"
    );
    assert!(global_events(&env, "key_import").is_empty(), "不补记");
    let report: DoctorReport = serde_json::from_value(
        engine
            .run_command("doctor", Value::Null)
            .expect("doctor")
            .data,
    )
    .expect("报告");
    let finding = report
        .findings
        .iter()
        .find(|finding| finding.code == codes::KEY_IMPORT_PENDING_MISMATCH)
        .expect("报警告");
    assert_eq!(finding.level, FindingLevel::Warning);
    assert!(
        finding.message.contains("0123456789abcdef"),
        "{}",
        finding.message
    );
}

// REQ: SEC-014
#[test]
fn sec_014_doctor_reports_a_pending_import_without_recording_it() {
    let env = Env::new();
    let engine = env.engine();
    import(&engine, &fresh_backup(&env.root()));
    let report: DoctorReport = serde_json::from_value(
        engine
            .run_command("doctor", Value::Null)
            .expect("doctor")
            .data,
    )
    .expect("报告");
    let finding = report
        .findings
        .iter()
        .find(|finding| finding.code == codes::KEY_IMPORT_PENDING)
        .expect("报告待补记的导入");
    assert_eq!(finding.level, FindingLevel::Info);
    assert!(
        env.key_dir().join(KEY_IMPORT_PENDING_FILE).exists(),
        "doctor 只读"
    );
    assert!(!env.data_dir().exists(), "doctor 不初始化");
}

// ---------------------------------------------------------------------------------------------
// 崩溃点
// ---------------------------------------------------------------------------------------------

// REQ: SEC-014
#[test]
fn sec_014_crash_after_the_marker_before_the_key_blocks_init_and_a_rerun_completes() {
    let env = Env::new();
    let engine = env.engine();
    let backup = fresh_backup(&env.root());
    keystore_hooks::on_next_install(|| Err(std::io::Error::other("测试注入的崩溃")));
    fail(
        &engine,
        "key.import",
        json!({ "file": backup.display().to_string() }),
    );
    let first = read_import_marker(&env.key_dir())
        .expect("读")
        .expect("标记已写");
    assert!(!env.master_key_path().exists(), "密钥未发布");

    // 此时不得新建另一把主密钥：init 拒绝并指向 key import，doctor 报告中断。
    let error = fail(&engine, "init", Value::Null);
    assert_eq!(error.code, ErrorCode::Conflict, "{}", error.message);
    assert!(error.message.contains("key import"), "{}", error.message);
    assert!(!env.master_key_path().exists());
    let report: DoctorReport = serde_json::from_value(
        engine
            .run_command("doctor", Value::Null)
            .expect("doctor")
            .data,
    )
    .expect("报告");
    assert!(
        report
            .findings
            .iter()
            .any(|finding| finding.code == codes::KEY_IMPORT_INTERRUPTED),
        "{:?}",
        report.findings
    );

    // 重新导入：完成安装，沿用第一次的导入时间；随后的 init 补记，恰好一条。
    let result = import(&engine, &backup);
    assert_eq!(result.status, KeyImportStatus::Installed);
    let marker = read_import_marker(&env.key_dir())
        .expect("读")
        .expect("标记");
    assert_eq!(marker.imported_at, first.imported_at);
    ok::<Value>(&engine, "init", Value::Null);
    let events = global_events(&env, "key_import");
    assert_eq!(events.len(), 1);
    assert_eq!(
        events[0].detail.as_ref().expect("detail")["imported_at"],
        first.imported_at.as_str()
    );
}

// REQ: SEC-014
#[test]
fn sec_014_crash_after_the_event_before_the_marker_is_removed_does_not_record_twice() {
    let source = Env::new();
    let source_engine = source.engine();
    source_engine
        .run_command("init", Value::Null)
        .expect("源环境初始化");
    let backup = source.root().join("master-key.backup");
    export(&source_engine, &backup);
    drop(source_engine);

    let env = Env::new();
    copy_dir(&source.data_dir(), &env.data_dir());
    let engine = env.engine();
    // 事件提交之后、删除标记之前“崩溃”：标记留着。
    key_transfer_hooks::keep_marker_once();
    let result = import(&engine, &backup);
    assert_eq!(result.audit, Some(KeyImportAudit::Recorded));
    assert!(
        env.key_dir().join(KEY_IMPORT_PENDING_FILE).exists(),
        "标记未删"
    );
    assert_eq!(global_events(&env, "key_import").len(), 1);

    // 下一个写命令：查重发现已经记过，只删标记。
    ok::<Value>(
        &engine,
        "config.set",
        json!({ "key": "sandbox.min_level", "value": "L2" }),
    );
    assert!(!env.key_dir().join(KEY_IMPORT_PENDING_FILE).exists());
    assert_eq!(global_events(&env, "key_import").len(), 1, "不重复");
}

// ---------------------------------------------------------------------------------------------
// 审查修复（2026-12-01）：并发导入、残留文件、物理位置、不迁移全局库、核对不了、入口、直接调用 init、补记失败
// ---------------------------------------------------------------------------------------------

/// 两个进程同时导入同一把主密钥：先写标记的一方停在发布之前，另一方沿用它的标记、抢先发布 `master.key`。
/// 先写标记的一方发布时撞上“已存在”，但那正是同一把：标记必须保留、照常成功，否则密钥装上了却没有标记，
/// 这次导入永远不会记进审计（红线 5）。随后的写命令恰好补记一条。
// REQ: SEC-014
#[test]
fn sec_014_two_concurrent_imports_of_the_same_key_keep_the_marker_and_record_once() {
    use std::sync::mpsc;

    let env = Env::new();
    let backup = fresh_backup(&env.root());
    let params = json!({ "file": backup.display().to_string() });
    let (reached_tx, reached_rx) = mpsc::channel::<()>();
    let (go_tx, go_rx) = mpsc::channel::<()>();
    std::thread::scope(|scope| {
        let first = scope.spawn(|| {
            keystore_hooks::on_next_install(move || {
                reached_tx.send(()).expect("通知：标记已写、即将发布");
                go_rx.recv().expect("等放行");
                Ok(())
            });
            env.engine().run_command("key.import", params.clone())
        });
        reached_rx
            .recv()
            .expect("第一个导入停在发布 master.key 之前");
        let marker = read_import_marker(&env.key_dir())
            .expect("读")
            .expect("第一个导入写的标记");
        // 第二个导入：沿用这个标记，抢先发布。
        let second = import(&env.engine(), &backup);
        assert_eq!(second.status, KeyImportStatus::Installed);
        assert_eq!(second.audit, Some(KeyImportAudit::Deferred));
        go_tx.send(()).expect("放行第一个导入");
        let reply = first
            .join()
            .expect("线程")
            .expect("第一个导入也成功：装上的正是它要装的那把");
        let first: KeyImportResult = serde_json::from_value(reply.data).expect("契约");
        assert_eq!(first.status, KeyImportStatus::Installed);
        assert_eq!(first.audit, Some(KeyImportAudit::Deferred));
        assert_eq!(
            read_import_marker(&env.key_dir()).expect("读"),
            Some(marker),
            "标记保留"
        );
    });
    assert!(
        read_master_key_file(&env.master_key_path())
            .expect("已安装")
            .same_key(&read_master_key_file(&backup).expect("备份"))
    );

    ok::<Value>(&env.engine(), "init", Value::Null);
    assert_eq!(global_events(&env, "key_import").len(), 1, "恰好补记一条");
    assert!(!env.key_dir().join(KEY_IMPORT_PENDING_FILE).exists());
}

/// 同上，但数据目录里已有全局库：抢先发布的一方随即补记并删掉标记；先写标记的一方随后发布撞上“已存在”（同一把），
/// 补记时标记已经不在（`Settled::Nothing`）。它必须按链上已有这次导入报告 `recorded`，不能报“待补记”——
/// 标记已经没了，“待补记”是假话，以后也不会有命令去补。全局链上恰好一条 `key_import`。
// REQ: SEC-014
#[test]
fn sec_014_a_concurrent_import_whose_marker_was_already_settled_reports_recorded() {
    use std::sync::mpsc;

    let source = Env::new();
    let source_engine = source.engine();
    source_engine
        .run_command("init", Value::Null)
        .expect("源环境");
    let backup = source.root().join("master-key.backup");
    export(&source_engine, &backup);
    drop(source_engine);
    let env = Env::new();
    copy_dir(&source.data_dir(), &env.data_dir());

    let params = json!({ "file": backup.display().to_string() });
    let (reached_tx, reached_rx) = mpsc::channel::<()>();
    let (go_tx, go_rx) = mpsc::channel::<()>();
    std::thread::scope(|scope| {
        let first = scope.spawn(|| {
            keystore_hooks::on_next_install(move || {
                reached_tx.send(()).expect("通知：标记已写、即将发布");
                go_rx.recv().expect("等放行");
                Ok(())
            });
            env.engine().run_command("key.import", params.clone())
        });
        reached_rx
            .recv()
            .expect("第一个导入停在发布 master.key 之前");
        // 第二个导入：沿用第一个写的标记，抢先发布，随即补记并删掉标记。
        let second = import(&env.engine(), &backup);
        assert_eq!(second.status, KeyImportStatus::Installed);
        assert_eq!(second.audit, Some(KeyImportAudit::Recorded));
        assert!(!env.key_dir().join(KEY_IMPORT_PENDING_FILE).exists());
        go_tx.send(()).expect("放行第一个导入");
        let reply = first
            .join()
            .expect("线程")
            .expect("第一个导入也成功：装上的正是它要装的那把");
        let first: KeyImportResult = serde_json::from_value(reply.data).expect("契约");
        assert_eq!(first.status, KeyImportStatus::Installed);
        assert_eq!(
            first.audit,
            Some(KeyImportAudit::Recorded),
            "链上已有这次导入，不是“待补记”"
        );
    });
    assert!(!env.key_dir().join(KEY_IMPORT_PENDING_FILE).exists());
    let events = global_events(&env, "key_import");
    assert_eq!(events.len(), 1, "恰好一条");
    assert_eq!(
        events[0].detail.as_ref().expect("detail")["deferred"],
        false
    );
}

/// 安装途中待补记标记被外部删除（标记不在审计链的保护之内）、链上也没有这次导入：`key import` 不能报“待补记”（没有标记，
/// 以后谁也不会补），也不能报成功了事——以 `INTEGRITY` 失败，说明密钥已经装上、这次导入没能记进审计（红线 5）。
// REQ: SEC-014
#[test]
fn sec_014_a_marker_removed_behind_the_import_is_an_integrity_failure_not_deferred() {
    let env = Env::new();
    let backup = fresh_backup(&env.root());
    let marker = env.key_dir().join(KEY_IMPORT_PENDING_FILE);
    let removed = marker.clone();
    keystore_hooks::on_next_install(move || fs::remove_file(&removed));
    let error = fail(
        &env.engine(),
        "key.import",
        json!({ "file": backup.display().to_string() }),
    );
    assert_eq!(error.code, ErrorCode::Integrity, "{}", error.message);
    assert!(error.message.contains("已安装"), "{}", error.message);
    assert!(error.message.contains("没能记进审计"), "{}", error.message);
    assert!(!marker.exists());
    assert!(
        read_master_key_file(&env.master_key_path())
            .expect("密钥确实装上了")
            .same_key(&read_master_key_file(&backup).expect("备份")),
    );
    let secret = master_key_text(&backup);
    assert!(!error.message.contains(&secret));
    assert!(!error.hint.as_deref().unwrap_or_default().contains(&secret));
}

/// 导出成功、但临时文件（内容是明文主密钥）删不掉：结果里给出它的路径（不给内容），用户才知道去删。
// REQ: SEC-014
#[test]
fn sec_014_an_export_temp_file_that_cannot_be_removed_is_reported_with_its_path() {
    let env = Env::new();
    let engine = env.engine();
    let out = env.root().join("backup");
    fs::create_dir_all(&out).expect("目标目录");
    let file = out.join("master-key.backup");
    // 先初始化：初始化发布 master.key 等文件时同样删临时名，挂钩要留给导出那一次。
    engine.run_command("init", Value::Null).expect("初始化");
    keystore_hooks::fail_next_temp_removal();
    let result = export(&engine, &file);
    assert!(file.is_file(), "照常导出");
    let left: Vec<String> = names(&out)
        .into_iter()
        .filter(|name| name.ends_with(".tmp"))
        .collect();
    assert_eq!(left.len(), 1, "临时文件留在原处：{:?}", names(&out));
    let warning = result
        .warnings
        .iter()
        .find(|warning| warning.code == "EXPORT_TEMP_LEFT")
        .expect("警告");
    assert!(
        warning
            .message
            .contains(&out.join(&left[0]).display().to_string()),
        "{}",
        warning.message
    );
    let secret = master_key_text(&env.master_key_path());
    assert!(!warning.message.contains(&secret));
    fs::remove_file(out.join(&left[0])).expect("清理");
}

/// 读回校验不通过而导出文件又删不掉：错误信息如实说“没能删除”并给出路径，不说“已删除它”；删得掉时照旧说已删除。
// REQ: SEC-014
#[test]
fn sec_014_a_failed_readback_reports_whether_the_file_was_really_removed() {
    let env = Env::new();
    let engine = env.engine();
    let out = env.root().join("backup");
    fs::create_dir_all(&out).expect("目标目录");

    let stuck = out.join("stuck.backup");
    key_transfer_hooks::fail_next_export_readback();
    key_transfer_hooks::keep_next_export_target();
    let error = fail(
        &engine,
        "key.export",
        json!({ "file": stuck.display().to_string() }),
    );
    assert_eq!(error.code, ErrorCode::Integrity, "{}", error.message);
    assert!(error.message.contains("没能删除"), "{}", error.message);
    assert!(
        error.message.contains(&stuck.display().to_string()),
        "{}",
        error.message
    );
    assert!(!error.message.contains("已删除它"), "{}", error.message);
    assert!(stuck.exists(), "确实还在");

    let removed = out.join("removed.backup");
    key_transfer_hooks::fail_next_export_readback();
    let error = fail(
        &engine,
        "key.export",
        json!({ "file": removed.display().to_string() }),
    );
    assert!(error.message.contains("已删除它"), "{}", error.message);
    assert!(!removed.exists());
    let classes: Vec<String> = global_events(&env, "key_export")
        .iter()
        .filter(|event| event.outcome == "failure")
        .map(|event| event.detail.as_ref().expect("detail")["error_class"].to_string())
        .collect();
    assert_eq!(classes, ["\"verify_failed\"", "\"verify_failed\""]);
}

/// 建一个目录链接：Windows 用联接点（`mklink /J` 不需要管理员权限），Unix 用符号链接。
fn link_dir(link: &Path, target: &Path) {
    #[cfg(windows)]
    {
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .stdout(std::process::Stdio::null())
            .status()
            .expect("mklink");
        assert!(status.success(), "建联接点");
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(target, link).expect("建符号链接");
}

/// 目标在物理上落进数据目录（经目录链接、Unix 上“符号链接后接 ..”、Windows 上 `\\localhost\C$\…` 这类 UNC 回环）同样拒绝：
/// 字面比较认不出这些写法，按文件身份逐级比对认得出。
// REQ: SEC-014
#[test]
fn sec_014_export_refuses_targets_that_physically_resolve_into_the_data_dir() {
    let env = Env::new();
    let engine = env.engine();
    engine.run_command("init", Value::Null).expect("初始化");
    let mut targets = Vec::new();

    let alias = env.root().join("alias");
    link_dir(&alias, &env.data_dir());
    targets.push(alias.join("backup.key"));

    #[cfg(unix)]
    {
        // 内核按物理路径解析 lnk/..：lnk 指向 data/projects，lnk/.. 就是数据目录本身。
        let lnk = env.root().join("lnk");
        link_dir(&lnk, &env.data_dir().join("projects"));
        targets.push(lnk.join("..").join("backup.key"));
    }

    #[cfg(windows)]
    {
        // \\localhost\C$\… 指回同一个目录。这一项依赖管理共享（C$ 等）：不可用的机器（某些 CI 运行器、关了管理共享的主机）上跳过，
        // 并在测试输出里明确写一行（直接写进程的 stderr，不经测试框架的输出捕获，测试通过时也看得到），不静默跳过。
        let text = env.data_dir().display().to_string();
        let bytes = text.as_bytes();
        if bytes.len() > 2 && bytes[1] == b':' {
            let unc = PathBuf::from(format!(r"\\localhost\{}$\{}", &text[..1], &text[3..]));
            if unc.is_dir() {
                targets.push(unc.join("backup.key"));
            } else {
                use std::io::Write as _;
                let _ = writeln!(
                    std::io::stderr(),
                    "[跳过] sec_014_export_refuses_targets_that_physically_resolve_into_the_data_dir：\
                     管理共享不可用，UNC 回环（{}）这一项没有测",
                    unc.display()
                );
            }
        }
    }

    for target in &targets {
        let error = fail(
            &engine,
            "key.export",
            json!({ "file": target.display().to_string() }),
        );
        assert_eq!(
            error.code,
            ErrorCode::Usage,
            "{}：{}",
            target.display(),
            error.message
        );
    }
    assert!(
        !env.data_dir().join("backup.key").exists(),
        "数据目录里没有导出文件"
    );
    assert!(
        global_events(&env, "key_export").is_empty(),
        "被拒绝的导出不记事件"
    );
}

/// 换机时新版程序遇到旧版的全局库：`key import` 只读判断出它有待执行的迁移，就**不打开写连接**——不迁移它（库文件逐字节不变、
/// 迁移状况不变、没有新的 `db_migrate` 事件、`backups` 下没有新文件），审计留标记（`deferred`）；随后第一个写命令走正常路径
/// 迁移它（先备份、每步记 `db_migrate`）并恰好补记一条（ADR-0033 第 7.4 节，PLT-005 第三类“只写密钥目录”）。
/// 全局库是空文件（打开会把它建成新库，那就成了自动初始化）或打不开时同样只留标记，文件原样不动。
// REQ: SEC-014
#[test]
fn sec_014_import_never_migrates_or_creates_the_global_database() {
    use std::sync::Arc;

    use crate::infra::crypto::keystore::create_client;
    use crate::infra::db::{Db, DbKind, ModuleMigrations, OpenOptions, ReadOnlyDb, SYS};
    use crate::modules::audit::{EventFilter, SqlAuditor, count_events};

    // 旧版的数据目录：全局库的 prj 停在第 3 步。备份的主密钥放在密钥目录之外。
    let env = Env::new();
    let keys = env.root().join("old-keys");
    let master = create_master_key(&keys).expect("主密钥");
    let backup = keys.join("master.key");
    fs::create_dir_all(env.data_dir()).expect("数据目录");
    let client = create_client(&env.data_dir(), &master).expect("客户端记录");
    // 旧版全局库没有抽取模块（`ext`）与语义分析模块（`llm`）：后两个模块不参与建库。
    let [audit, prj, _ext, _llm] = crate::modules::project::global_db_modules();
    let prj_v3 = ModuleMigrations {
        module: prj.module,
        tables: prj.tables,
        steps: &prj.steps[..3],
    };
    let global_path = env.data_dir().join("global.db");
    drop(
        Db::open(
            &global_path,
            &master.global_db_key(),
            OpenOptions::new(DbKind::Global, client.client_id()),
            Arc::new(SqlAuditor::new()),
            &[&SYS, audit, &prj_v3],
        )
        .expect("旧版全局库"),
    );
    // 只读观察：迁移状况与 db_migrate 事件数（只读打开不迁移、不写任何东西）。
    let read_only = || {
        ReadOnlyDb::open(&global_path, &master.global_db_key(), DbKind::Global).expect("只读打开")
    };
    let pending = || {
        read_only()
            .migration_status(&crate::modules::project::global_db_modules())
            .expect("迁移状态")
            .pending
            .len()
    };
    let migrate_events = || {
        let actions = ["db_migrate".to_string()];
        read_only()
            .read(|view| {
                count_events(
                    view,
                    &EventFilter {
                        actions: &actions,
                        ..EventFilter::default()
                    },
                )
            })
            .expect("计数")
    };
    let backups = || {
        fs::read_dir(env.data_dir().join("backups"))
            .map(|entries| entries.count())
            .unwrap_or(0)
    };
    let pending_before = pending();
    assert!(pending_before > 0, "旧版全局库有待执行的迁移");
    let migrations_before = migrate_events();
    let bytes_before = fs::read(&global_path).expect("读全局库");
    let backups_before = backups();

    let result = import(&env.engine(), &backup);
    assert_eq!(result.status, KeyImportStatus::Installed);
    assert!(result.data_verified, "安装之前照样核对了数据");
    assert_eq!(
        result.audit,
        Some(KeyImportAudit::Deferred),
        "不能立即记：留标记"
    );
    assert!(
        env.key_dir().join(KEY_IMPORT_PENDING_FILE).exists(),
        "标记保留"
    );
    assert_eq!(
        fs::read(&global_path).expect("读全局库"),
        bytes_before,
        "全局库文件逐字节不变"
    );
    assert_eq!(pending(), pending_before, "没有被迁移");
    assert_eq!(
        migrate_events(),
        migrations_before,
        "没有新的 db_migrate 事件"
    );
    assert_eq!(backups(), backups_before, "没有新的迁移前备份");

    // 随后第一个写命令：走正常路径迁移（先备份、每步记 db_migrate），并恰好补记一条。
    ok::<Value>(
        &env.engine(),
        "config.set",
        json!({ "key": "sandbox.min_level", "value": "L2" }),
    );
    assert_eq!(pending(), 0, "写命令按正常路径迁移");
    assert!(migrate_events() > migrations_before, "迁移照常记事件");
    assert!(backups() > backups_before, "迁移前照常备份");
    assert!(!env.key_dir().join(KEY_IMPORT_PENDING_FILE).exists());
    let events = global_events(&env, "key_import");
    assert_eq!(events.len(), 1, "恰好补记一条");
    let detail = events[0].detail.as_ref().expect("detail");
    assert_eq!(detail["deferred"], true);
    assert_eq!(detail["recorded_via"], "cli");
    ok::<Value>(&env.engine(), "init", Value::Null);
    assert_eq!(global_events(&env, "key_import").len(), 1, "不重复");

    // 全局库是空文件（打开会把它建成新库）、或打不开：同样只留标记，文件原样不动。
    let source = Env::new();
    source
        .engine()
        .run_command("init", Value::Null)
        .expect("源环境");
    let exported = source.root().join("master-key.backup");
    export(&source.engine(), &exported);
    for (case, content) in [("空文件", Vec::new()), ("打不开", vec![0x42_u8; 8192])] {
        let target = Env::new();
        copy_dir(&source.data_dir(), &target.data_dir());
        for name in ["global.db-wal", "global.db-shm"] {
            let _ = fs::remove_file(target.data_dir().join(name));
        }
        let path = target.data_dir().join("global.db");
        fs::write(&path, &content).expect("改写全局库");
        let result = import(&target.engine(), &exported);
        assert_eq!(result.status, KeyImportStatus::Installed, "{case}");
        assert_eq!(result.audit, Some(KeyImportAudit::Deferred), "{case}");
        assert_eq!(
            fs::read(&path).expect("读全局库"),
            content,
            "{case}：原样不动"
        );
        assert!(
            target.key_dir().join(KEY_IMPORT_PENDING_FILE).exists(),
            "{case}：标记保留"
        );
    }
}

/// 导入时数据目录里还没有全局库（判定“不能立即记”），而在读待补记标记之前，另一方恰好完成了初始化并补记、删掉了标记：
/// 标记不在不等于丢了——只读打开此刻已经出现的全局库，链上有同一 `key_id`、同一 `imported_at` 的 `key_import` 就报 `recorded`，
/// 不误报 `INTEGRITY`（查不到才是 `INTEGRITY`，见 `sec_014_a_marker_removed_behind_the_import_is_an_integrity_failure_not_deferred`）。
// REQ: SEC-014
#[test]
fn sec_014_a_marker_settled_while_the_import_found_no_global_database_reports_recorded() {
    use std::sync::mpsc;

    let env = Env::new();
    let backup = fresh_backup(&env.root());
    let params = json!({ "file": backup.display().to_string() });
    let (reached_tx, reached_rx) = mpsc::channel::<()>();
    let (go_tx, go_rx) = mpsc::channel::<()>();
    std::thread::scope(|scope| {
        let importer = scope.spawn(|| {
            key_transfer_hooks::on_next_deferral(move || {
                reached_tx
                    .send(())
                    .expect("通知：已判定不能立即记、即将读标记");
                go_rx.recv().expect("等放行");
            });
            env.engine()
                .with_via(Via::Mcp)
                .run_command("key.import", params.clone())
        });
        reached_rx.recv().expect("导入停在读标记之前");
        assert!(
            !env.data_dir().join("global.db").exists(),
            "此刻还没有全局库"
        );
        // 另一方：初始化（建出全局库）并补记这次导入、删掉标记。
        ok::<Value>(&env.engine(), "init", Value::Null);
        assert!(!env.key_dir().join(KEY_IMPORT_PENDING_FILE).exists());
        go_tx.send(()).expect("放行导入");
        let reply = importer
            .join()
            .expect("线程")
            .expect("导入成功：链上已有这次导入，不是 INTEGRITY");
        let result: KeyImportResult = serde_json::from_value(reply.data).expect("契约");
        assert_eq!(result.status, KeyImportStatus::Installed);
        assert_eq!(result.audit, Some(KeyImportAudit::Recorded));
    });
    let events = global_events(&env, "key_import");
    assert_eq!(events.len(), 1, "恰好一条");
    assert_eq!(events[0].via, "mcp", "入口取标记里的");
    let detail = events[0].detail.as_ref().expect("detail");
    assert_eq!(detail["deferred"], true);
    assert_eq!(detail["recorded_via"], "cli");
}

/// 数据目录里只有项目目录而列不出来：与“解不开”一样当作无法核对，不安装（ADR-0033 第 5 节第 4 条）。
// REQ: SEC-014
#[test]
fn sec_014_a_projects_dir_that_cannot_be_listed_blocks_the_install() {
    let source = Env::new();
    let source_engine = source.engine();
    source_engine
        .run_command("init", Value::Null)
        .expect("源环境");
    let backup = source.root().join("master-key.backup");
    export(&source_engine, &backup);
    drop(source_engine);

    let env = Env::new();
    copy_dir(&source.data_dir(), &env.data_dir());
    for name in ["client.json", "global.db", "global.db-wal", "global.db-shm"] {
        let _ = fs::remove_file(env.data_dir().join(name));
    }
    key_transfer_hooks::fail_next_project_listing();
    let error = fail(
        &env.engine(),
        "key.import",
        json!({ "file": backup.display().to_string() }),
    );
    assert_eq!(error.code, ErrorCode::Integrity, "{}", error.message);
    assert!(error.message.contains("projects"), "{}", error.message);
    assert!(
        error.message.contains("没有安装任何东西"),
        "{}",
        error.message
    );
    assert!(!env.key_dir().exists(), "密钥目录一个文件都没有写");
    // 列得出来时照常核对、安装。
    let result = import(&env.engine(), &backup);
    assert!(result.data_verified);
}

/// `key_import` 事件的入口是**执行导入的入口**（LOG-001；`log query --via mcp` 查得到经 MCP 做的导入）：
/// - 延后补记的，入口取待补记标记里记下的（标记四项：格式版本、`key_id`、导入时间、入口，ADR-0033 第 5 节第 5 条），
///   补记它的命令的入口放进 `detail.recorded_via`；
/// - 较早写下、没有入口的标记照旧可读，补记时事件的入口取补记它的命令的；
/// - 立即记下的，入口就是导入的入口，没有 `recorded_via`。
// REQ: SEC-014
#[test]
fn sec_014_the_entry_point_of_an_import_event_is_the_importing_one() {
    use crate::modules::audit::{EventFilter, count_events};

    let env = Env::new();
    let backup = fresh_backup(&env.root());
    import(&env.engine().with_via(Via::Mcp), &backup);
    let marker = fs::read_to_string(env.key_dir().join(KEY_IMPORT_PENDING_FILE)).expect("标记");
    let fields: Value = serde_json::from_str(&marker).expect("JSON");
    let mut keys: Vec<&str> = fields
        .as_object()
        .expect("对象")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        ["imported_at", "key_id", "version", "via"],
        "标记只有这四项，没有秘密"
    );
    assert_eq!(fields["via"], "mcp");
    ok::<Value>(&env.engine().with_via(Via::Gui), "init", Value::Null);
    let events = global_events(&env, "key_import");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].via, "mcp", "延后补记：入口是执行导入的入口");
    let detail = events[0].detail.as_ref().expect("detail");
    assert_eq!(detail["deferred"], true);
    assert_eq!(detail["recorded_via"], "gui", "补记它的命令的入口");
    // log query --via mcp 的筛选（同一条 SQL 下推）查得到它。
    let runtime = env.engine().runtime().expect("状态");
    let (actions, via) = (["key_import".to_string()], Some("mcp"));
    let found = runtime
        .global
        .read(|view| {
            count_events(
                view,
                &EventFilter {
                    actions: &actions,
                    via,
                    ..EventFilter::default()
                },
            )
        })
        .expect("计数");
    assert_eq!(found, 1, "按入口 mcp 查得到");
    drop(runtime);

    // 较早的标记（没有入口）：照旧可读，事件的入口取补记它的命令的。
    let old = Env::new();
    let old_backup = fresh_backup(&old.root());
    import(&old.engine(), &old_backup);
    let marker_path = old.key_dir().join(KEY_IMPORT_PENDING_FILE);
    let mut fields: Value =
        serde_json::from_slice(&fs::read(&marker_path).expect("标记")).expect("JSON");
    fields.as_object_mut().expect("对象").remove("via");
    fs::write(
        &marker_path,
        serde_json::to_vec_pretty(&fields).expect("序列化"),
    )
    .expect("写回");
    assert_eq!(
        read_import_marker(&old.key_dir())
            .expect("没有入口的标记照旧可读")
            .expect("标记")
            .via,
        None
    );
    ok::<Value>(&old.engine().with_via(Via::Gui), "init", Value::Null);
    let events = global_events(&old, "key_import");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].via, "gui", "没有入口的旧标记：取补记它的命令的");
    assert_eq!(
        events[0].detail.as_ref().expect("detail")["recorded_via"],
        "gui"
    );

    // 立即记下：导入的入口。
    let source = Env::new();
    source
        .engine()
        .run_command("init", Value::Null)
        .expect("源环境");
    let exported = source.root().join("master-key.backup");
    export(&source.engine(), &exported);
    let target = Env::new();
    copy_dir(&source.data_dir(), &target.data_dir());
    let result = import(&target.engine().with_via(Via::Mcp), &exported);
    assert_eq!(result.audit, Some(KeyImportAudit::Recorded));
    let events = global_events(&target, "key_import");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].via, "mcp");
    let detail = events[0].detail.as_ref().expect("detail");
    assert_eq!(detail["deferred"], false);
    assert!(
        detail.get("recorded_via").is_none(),
        "立即记的没有 recorded_via"
    );
}

/// `Engine::init` 被直接调用（不经命令层）时同样先补记：init 本身就是写命令，自己开写作用域。
// REQ: SEC-014
#[test]
fn sec_014_engine_init_called_directly_records_a_deferred_import() {
    let env = Env::new();
    let engine = env.engine();
    import(&engine, &fresh_backup(&env.root()));
    assert!(env.key_dir().join(KEY_IMPORT_PENDING_FILE).exists());
    engine.init().expect("初始化");
    assert!(
        !env.key_dir().join(KEY_IMPORT_PENDING_FILE).exists(),
        "直接调用 init 也补记"
    );
    let events = global_events(&env, "key_import");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].detail.as_ref().expect("detail")["deferred"], true);
}

/// 补记失败时写命令不执行（先审计后出效果）：返回可重试的错误（全局库被占着是 `CONFLICT`），命令自身的效果没有发生，
/// 标记还在；下一次重试补记成功、命令照常执行。
// REQ: SEC-014
#[test]
fn sec_014_a_failed_settle_stops_the_write_command_before_its_effect() {
    let env = Env::new();
    let engine = env.engine();
    engine.run_command("init", Value::Null).expect("初始化");
    let key_id = read_master_key_file(&env.master_key_path())
        .expect("主密钥")
        .key_id()
        .to_string();
    write_import_marker(
        &env.key_dir(),
        &KeyImportPending {
            version: KEY_IMPORT_PENDING_VERSION,
            key_id,
            imported_at: "2026-12-01T00:00:00.000Z".to_string(),
            via: None,
        },
    )
    .expect("写标记");
    let config = env.data_dir().join("config.toml");
    assert!(!config.exists());

    key_transfer_hooks::fail_next_settle();
    let error = fail(
        &engine,
        "config.set",
        json!({ "key": "sandbox.min_level", "value": "L2" }),
    );
    assert_eq!(error.code, ErrorCode::Conflict, "{}", error.message);
    assert!(error.message.contains("没能补记"), "{}", error.message);
    assert!(!config.exists(), "命令自身的效果没有发生");
    assert!(global_events(&env, "config_change").is_empty());
    assert!(global_events(&env, "key_import").is_empty());
    assert!(
        env.key_dir().join(KEY_IMPORT_PENDING_FILE).exists(),
        "标记还在"
    );

    ok::<Value>(
        &engine,
        "config.set",
        json!({ "key": "sandbox.min_level", "value": "L2" }),
    );
    assert!(config.exists());
    assert_eq!(global_events(&env, "key_import").len(), 1);
    assert!(!env.key_dir().join(KEY_IMPORT_PENDING_FILE).exists());
}

/// 密钥目录里有另一把主密钥的待补记标记、或标记读不出：`key import` 拒绝（`CONFLICT`），密钥目录原样不动。
// REQ: SEC-014
#[test]
fn sec_014_import_refuses_while_another_import_is_pending_or_its_marker_is_unreadable() {
    let env = Env::new();
    fs::create_dir_all(env.key_dir()).expect("密钥目录");
    write_import_marker(
        &env.key_dir(),
        &KeyImportPending {
            version: KEY_IMPORT_PENDING_VERSION,
            key_id: "0123456789abcdef".to_string(),
            imported_at: "2026-12-01T00:00:00.000Z".to_string(),
            via: None,
        },
    )
    .expect("写标记");
    let marker_path = env.key_dir().join(KEY_IMPORT_PENDING_FILE);
    let backup = fresh_backup(&env.root());
    for round in ["另一把", "读不出"] {
        let before = fs::read(&marker_path).expect("标记");
        let error = fail(
            &env.engine(),
            "key.import",
            json!({ "file": backup.display().to_string() }),
        );
        assert_eq!(
            error.code,
            ErrorCode::Conflict,
            "{round}：{}",
            error.message
        );
        assert_eq!(
            names(&env.key_dir()),
            [KEY_IMPORT_PENDING_FILE.to_string()],
            "{round}"
        );
        assert_eq!(
            fs::read(&marker_path).expect("标记"),
            before,
            "{round}：标记原样"
        );
        assert!(!env.master_key_path().exists());
        // 第二轮：把标记改坏。
        fs::write(&marker_path, b"{ not json").expect("改坏标记");
    }
}

// ---------------------------------------------------------------------------------------------
// 没有密钥材料（SEC-006）
// ---------------------------------------------------------------------------------------------

// REQ: SEC-014
#[test]
fn sec_014_outputs_errors_notices_markers_and_audit_never_contain_key_material() {
    let source = Env::new();
    let source_engine = source.engine();
    source_engine
        .run_command("init", Value::Null)
        .expect("初始化");
    let secret = master_key_text(&source.master_key_path());
    let mut texts: Vec<String> = Vec::new();

    let backup = source.root().join("master-key.backup");
    let reply = source_engine
        .run_command(
            "key.export",
            json!({ "file": backup.display().to_string() }),
        )
        .expect("导出");
    texts.push(reply.data.to_string());
    texts.extend(source_engine.take_notices());
    let conflict = fail(
        &source_engine,
        "key.export",
        json!({ "file": backup.display().to_string() }),
    );
    texts.push(format!("{conflict:?}"));
    let other = fresh_backup(&source.root());
    texts.push(format!(
        "{:?}",
        fail(
            &source_engine,
            "key.import",
            json!({ "file": other.display().to_string() })
        )
    ));
    drop(source_engine);

    // 新机器：导入（延后）、标记、补记之后的审计事件。
    let env = Env::new();
    let engine = env.engine();
    let reply = engine
        .run_command(
            "key.import",
            json!({ "file": backup.display().to_string() }),
        )
        .expect("导入");
    texts.push(reply.data.to_string());
    texts.push(
        String::from_utf8(fs::read(env.key_dir().join(KEY_IMPORT_PENDING_FILE)).expect("标记"))
            .expect("UTF-8"),
    );
    // 解不开数据时的错误。
    let wrong_env = Env::new();
    copy_dir(&source.data_dir(), &wrong_env.data_dir());
    texts.push(format!(
        "{:?}",
        fail(
            &wrong_env.engine(),
            "key.import",
            json!({ "file": other.display().to_string() })
        )
    ));
    engine
        .run_command("init", Value::Null)
        .expect("初始化并补记");
    for chain in [&source, &env] {
        let (_, _, global) = chain.open_parts();
        for event in list_events(&global).expect("事件") {
            texts.push(format!("{event:?}"));
        }
    }

    let other_secret = master_key_text(&other);
    for text in &texts {
        assert!(!text.contains(&secret), "主密钥出现在：{text}");
        assert!(!text.contains(&other_secret), "主密钥出现在：{text}");
    }
    assert!(texts.iter().any(|text| text.contains("key_import")));
}

// ---------------------------------------------------------------------------------------------
// 不能限制访问的位置：允许存放、存放时提醒一次（ADR-0033 的补充，2026-12-02）
// ---------------------------------------------------------------------------------------------

/// 一次性提示里的风险提醒（`风险提醒：` 开头的那几条）。
fn reminders(notices: &[String]) -> Vec<String> {
    notices
        .iter()
        .filter(|notice| notice.starts_with("风险提醒："))
        .cloned()
        .collect()
}

/// 只把密钥目录（可以还不存在）判为“不能限制访问”：数据目录与其余位置照常判定。
fn key_dir_without_access_control(env: &Env) -> crate::test_support::ForcedAccessControl {
    crate::test_support::force_no_access_control_under(&env.key_dir())
}

fn doctor_report(engine: &Engine) -> DoctorReport {
    serde_json::from_value(
        engine
            .run_command("doctor", Value::Null)
            .expect("doctor")
            .data,
    )
    .expect("报告")
}

/// `init` 在不能限制访问的密钥目录上照常完成：主密钥照常写成、读得回来；报告的 `warnings` 与一次性提示各一条，内容相同。
/// 之后的命令（再次 `init`、`client info`、写命令、新的引擎）不再提醒；`doctor` 持续显示，是警告不是错误。
// REQ: SEC-002
#[test]
fn sec_002_init_on_a_key_dir_without_access_control_succeeds_and_warns_exactly_once() {
    let env = Env::new();
    let _forced = key_dir_without_access_control(&env);
    let engine = env.engine();
    let report: InitReport = ok(&engine, "init", Value::Null);
    let master = report
        .steps
        .iter()
        .find(|step| step.step == InitStep::MasterKey)
        .expect("步骤");
    assert_eq!(master.status, InitStatus::Created);
    assert_eq!(report.warnings.len(), 1, "{:?}", report.warnings);
    let warning = &report.warnings[0];
    assert_eq!(warning.code, "NO_ACL_SUPPORT");
    assert!(
        warning
            .message
            .contains(&env.key_dir().display().to_string()),
        "{}",
        warning.message
    );
    let notices = engine.take_notices();
    assert_eq!(
        reminders(&notices),
        [format!("风险提醒：{}", warning.message)],
        "{notices:?}"
    );
    assert!(
        notices
            .iter()
            .any(|notice| notice.contains("已生成主密钥文件")),
        "主密钥的位置提示照旧：{notices:?}"
    );
    assert!(env.master_key_path().is_file());
    load_master_key(&env.key_dir()).expect("照常读取主密钥");

    // 其他命令不重复提醒。
    let again: InitReport = ok(&engine, "init", Value::Null);
    assert!(again.warnings.is_empty(), "{:?}", again.warnings);
    ok::<Value>(&engine, "client.info", Value::Null);
    ok::<Value>(&engine, "key.path", Value::Null);
    ok::<Value>(
        &engine,
        "config.set",
        json!({ "key": "sandbox.min_level", "value": "L2" }),
    );
    assert!(reminders(&engine.take_notices()).is_empty());
    let fresh = env.engine();
    ok::<Value>(&fresh, "client.info", Value::Null);
    let third: InitReport = ok(&fresh, "init", Value::Null);
    assert!(third.warnings.is_empty());
    assert!(reminders(&fresh.take_notices()).is_empty());

    // doctor 持续显示：警告级，带目录、风险与消除办法。
    let doctor = doctor_report(&fresh);
    let found: Vec<_> = doctor
        .findings
        .iter()
        .filter(|finding| finding.code == "NO_ACL_SUPPORT")
        .collect();
    assert_eq!(found.len(), 1, "{:?}", doctor.findings);
    assert_eq!(found[0].level, FindingLevel::Warning);
    assert_eq!(
        found[0].path.as_deref(),
        Some(env.key_dir().display().to_string().as_str())
    );
    assert!(
        found[0]
            .fix
            .as_deref()
            .is_some_and(|fix| fix.contains("--key-dir")),
        "{:?}",
        found[0]
    );
}

/// 首次运行需要数据的命令时的自动初始化同样照常完成，并在那一次提醒一次（结果数据是 `client info` 的，提醒只在一次性提示里）。
// REQ: SEC-002
#[test]
fn sec_002_auto_init_on_a_key_dir_without_access_control_warns_once_in_the_notices() {
    let env = Env::new();
    let _forced = key_dir_without_access_control(&env);
    let engine = env.engine();
    ok::<Value>(&engine, "client.info", Value::Null);
    let notices = engine.take_notices();
    let found = reminders(&notices);
    assert_eq!(found.len(), 1, "{notices:?}");
    assert!(
        found[0].contains(&env.key_dir().display().to_string()) && found[0].contains("--key-dir"),
        "{}",
        found[0]
    );
    ok::<Value>(&engine, "client.info", Value::Null);
    let report: InitReport = ok(&engine, "init", Value::Null);
    assert!(report.warnings.is_empty(), "主密钥已经存在，不再提醒");
    assert!(reminders(&engine.take_notices()).is_empty());
}

/// 能限制访问的位置上没有任何提醒（行为不变）。
// REQ: SEC-002
#[test]
fn sec_002_init_on_an_ordinary_volume_has_no_location_warning() {
    let env = Env::new();
    let engine = env.engine();
    let report: InitReport = ok(&engine, "init", Value::Null);
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert!(reminders(&engine.take_notices()).is_empty());
    let json = serde_json::to_value(&report).expect("序列化");
    assert!(json.get("warnings").is_none(), "没有提醒时不输出这个字段");
}

/// `key import` 装到不能限制访问的密钥目录里：照常安装、核对与审计；结果的 `warnings` 与一次性提示各一条；
/// 已是这把主密钥时什么也不改，也不再提醒。
// REQ: SEC-014
#[test]
fn sec_014_import_into_a_key_dir_without_access_control_installs_and_warns_once() {
    let env = Env::new();
    let backup = fresh_backup(&env.root());
    let _forced = key_dir_without_access_control(&env);
    let engine = env.engine();
    let result = import(&engine, &backup);
    assert_eq!(result.status, KeyImportStatus::Installed);
    assert_eq!(result.audit, Some(KeyImportAudit::Deferred));
    assert_eq!(result.warnings.len(), 1, "{:?}", result.warnings);
    assert_eq!(result.warnings[0].code, "NO_ACL_SUPPORT");
    let notices = engine.take_notices();
    assert_eq!(
        reminders(&notices),
        [format!("风险提醒：{}", result.warnings[0].message)],
        "{notices:?}"
    );
    assert_eq!(
        read_master_key_file(&env.master_key_path())
            .expect("读回")
            .key_id(),
        result.key_id
    );
    assert!(env.key_dir().join(KEY_IMPORT_PENDING_FILE).is_file());

    let again = import(&engine, &backup);
    assert_eq!(again.status, KeyImportStatus::AlreadyPresent);
    assert!(again.warnings.is_empty());
    assert!(reminders(&engine.take_notices()).is_empty());
    // 之后第一个写命令照常补记，不再提醒。
    let report: InitReport = ok(&engine, "init", Value::Null);
    assert!(report.warnings.is_empty());
    assert!(reminders(&engine.take_notices()).is_empty());
    assert_eq!(global_events(&env, "key_import").len(), 1);
}

/// `doctor` 在 `init` 之前就按最近的已存在上级预先判断密钥目录：警告级、说明目录还没有建立，同时照旧提示尚未初始化；
/// 只有警告与提示时没有错误（退出码 0）。
// REQ: SEC-002
#[test]
fn sec_002_doctor_warns_about_a_key_dir_without_access_control_before_init() {
    let env = Env::new();
    let _forced = crate::test_support::force_no_access_control_under(&env.root());
    let engine = env.engine();
    let reply = engine.run_command("doctor", Value::Null).expect("doctor");
    let report: DoctorReport = serde_json::from_value(reply.data).expect("报告");
    let key_dir = env.key_dir().display().to_string();
    let found = report
        .findings
        .iter()
        .find(|finding| {
            finding.code == "NO_ACL_SUPPORT" && finding.path.as_deref() == Some(key_dir.as_str())
        })
        .unwrap_or_else(|| panic!("{:?}", report.findings));
    assert_eq!(found.level, FindingLevel::Warning);
    assert!(found.message.contains("还没有建立"), "{}", found.message);
    assert!(
        report
            .findings
            .iter()
            .any(|finding| finding.code == codes::NOT_INITIALIZED)
    );
    assert!(
        report
            .findings
            .iter()
            .filter(|finding| finding.code == "NO_ACL_SUPPORT")
            .all(|finding| finding.level == FindingLevel::Warning),
        "{:?}",
        report.findings
    );
    assert!(!env.key_dir().exists(), "doctor 不建任何东西");
}
