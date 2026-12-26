//! 换新版后头一条命令：旧库先升级再算，不管先跑哪一条；真坏了的照旧报完整性失败。
//!
//! 起点是一份没升级过的旧数据目录：图谱没发布完，又有风险待办在等。每条命令用它的一份拷贝，互不影响。

use super::*;
use crate::commands::{CommandError, CommandReply};
use clairmap_contracts::cli::{CommandAdvice, ErrorCode};
use serde_json::{Value, json};
use std::path::PathBuf;

/// 发布过的旧版里，风险模块刚有第一步迁移的那一版。
const OLD: &str = "graph_xref";

/// 图谱发布过一版、又在等重新发布；这份资料的风险也在排队。
fn half_published(
    db: &Db,
    _: &crate::infra::crypto::keystore::ProjectKeys,
    _: &crate::infra::crypto::keystore::ClientIdentity,
    project: &str,
) {
    let input = json!({
        "policy_revision": 3, "parse_generation": 1, "ruleset_fp": "", "task_id": "",
        "partial_parse": false, "truncated": false, "latest_done": false, "removed": false,
    });
    // 资料、解析与抽取结果：没有登记过的资料不算在等发布。
    seed(db, AuditAction::Import, PROJECT_SEED_SLICE_8, project);
    seed(
        db,
        AuditAction::RiskAnalyze,
        &[
            &format!(
                "INSERT INTO grf_doc_projection
                 (document_id, state, reason, published_input, pending_input, published_generation)
                 VALUES ('{NOTE_DOC}', 'pending', 'stale_input', '{input}', '{input}', 1)"
            ),
            "UPDATE grf_projection_state SET phase='pending', reason='stale_input', policy_revision=3,
             scan_complete=1, target_documents=2, published_documents=1, pending_documents=2",
            &format!("INSERT INTO rsk_pending VALUES ('document','{NOTE_DOC}','visibility',$HLC,NULL)"),
        ],
        project,
    );
}

/// 一份没升级过的旧数据目录，只拿来复制。
struct Old {
    _parent: tempfile::TempDir,
    root: PathBuf,
    project: String,
}

impl Old {
    fn half_published() -> Self {
        Self::at(OLD, Some(half_published))
    }

    fn at(point: &str, seed: Option<LegacyProjectSeed>) -> Self {
        let parent = tempfile::tempdir().unwrap();
        run_point_with_legacy(point, seed, None, Some(parent.path()), None);
        let root = fs::read_dir(parent.path())
            .unwrap()
            .next()
            .expect("旧数据目录")
            .unwrap()
            .path();
        let project = fs::read_to_string(root.join("project-id.txt")).unwrap();
        Self {
            _parent: parent,
            root,
            project: project.trim().to_owned(),
        }
    }

    fn copy(&self) -> Data {
        let env = Env::new();
        copy_dir(&self.root.join("data"), &env.data_dir());
        copy_dir(&self.root.join("keys"), &env.key_dir());
        Data {
            env,
            project: self.project.clone(),
        }
    }
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    clairmap_platform::ensure_private_dir(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// 一份拷贝，连同里面那个旧项目。
struct Data {
    env: Env,
    project: String,
}

impl Data {
    /// 新起一个命令行进程跑一条命令。
    fn run(&self, name: &str) -> Result<CommandReply, CommandError> {
        self.run_on(&self.env.engine(), name, json!({}))
    }

    fn run_on(
        &self,
        engine: &crate::Engine,
        name: &str,
        mut params: Value,
    ) -> Result<CommandReply, CommandError> {
        params["project"] = json!(self.project);
        engine.run_command(name, params)
    }

    fn dir(&self, project: &str) -> PathBuf {
        project::project_dir(&self.env.data_dir(), project)
    }

    fn database(&self, project: &str) -> Vec<u8> {
        fs::read(self.dir(project).join(project::PROJECT_DB_FILE)).unwrap()
    }

    fn backups(&self, project: &str) -> Vec<String> {
        backups(&self.dir(project), project::PROJECT_DB_FILE)
    }

    /// 直接打开一个项目的库，各模块停在 `versions`。
    fn open_at(&self, project: &str, versions: &[(&str, u32)]) -> Db {
        let kind = DbKind::Project {
            project_id: project.into(),
        };
        let (master, client, global) = self.env.open_parts();
        drop(global);
        let dir = self.dir(project);
        let keys =
            crate::infra::crypto::keystore::open_project_keys(&master, &dir, project).unwrap();
        let modules: Vec<_> = current_project(&kind)
            .into_iter()
            .filter_map(|module| {
                let version = versions.iter().find(|(name, _)| *name == module.module)?.1;
                Some(ModuleMigrations {
                    steps: &module.steps[..version as usize],
                    ..*module
                })
            })
            .collect();
        Db::open(
            &dir.join(project::PROJECT_DB_FILE),
            &keys.db_key(),
            OpenOptions::new(kind, client.client_id()),
            Arc::new(SqlAuditor::new()),
            &modules.iter().collect::<Vec<_>>(),
        )
        .unwrap()
    }
}

/// 旧版各模块停在第几步。
fn old() -> Versions {
    FREEZE_POINTS
        .iter()
        .find(|point| point.name == OLD)
        .unwrap()
        .project
}

fn latest() -> Versions {
    FREEZE_POINTS.last().unwrap().project
}

/// 照真实的升级次序只做前 `steps` 步，各模块停在哪。
fn halfway(steps: u32) -> Vec<(&'static str, u32)> {
    let kind = DbKind::Project {
        project_id: OTHER_PROJECT.into(),
    };
    let mut left = steps;
    let versions = current_project(&kind)
        .into_iter()
        .map(|module| {
            let from = version_in(old(), module.module);
            let taken = left.min(u32::try_from(module.steps.len()).unwrap() - from);
            left -= taken;
            (module.module, from + taken)
        })
        .filter(|(_, version)| *version > 0)
        .collect();
    assert_eq!(left, 0, "没有这么多步可做");
    versions
}

/// 备份文件名里的版本：模块按字母排，各带停在第几步。
fn version_text(versions: &[(&str, u32)]) -> String {
    let mut versions = versions.to_vec();
    versions.sort_unstable();
    versions
        .iter()
        .map(|(module, version)| format!("{module}-{version}"))
        .collect::<Vec<_>>()
        .join("_")
}

/// 升级那一次给出的提示，没升级时为空。
fn upgrade_notices(engine: &crate::Engine) -> Vec<CommandAdvice> {
    let mut advice = engine.take_advice();
    advice.retain(|advice| advice.code == "project.upgraded");
    advice
}

/// 提示写明后果，并指这次升级前的那份完整备份。
fn assert_names_old_backup(what: &str, message: &str) {
    assert!(
        message.contains("旧版程序以后打不开") && message.contains("旧版窗口还开着的话，请关掉"),
        "{what}：{message}"
    );
    assert!(
        message.contains(&format!(".v{}.pre", version_text(old()))),
        "{what}：{message}"
    );
}

/// 三个只读入口（流水线与检索、发现、实体与关系）、直接打开项目库的，各有命令在内。
#[test]
fn nfr_006_any_first_command_upgrades_an_old_project_first() {
    let old = Old::half_published();
    for (name, params) in [
        ("pipeline.status", json!({})),
        ("pipeline.run", json!({})),
        ("pipeline.failures", json!({"segment": "graph"})),
        ("finding.run", json!({})),
        ("finding.list", json!({})),
        ("extract.run", json!({"stale": true})),
        ("doc.list", json!({})),
        ("entity.list", json!({})),
        ("search.project-text", json!({"query": "报告"})),
    ] {
        let data = old.copy();
        let engine = data.env.engine();
        let reply = data
            .run_on(&engine, name, params)
            .unwrap_or_else(|error| panic!("头一条就跑 {name}：{error:?}"));
        assert!(reply.error.is_none(), "{name}：{:?}", reply.error);
        assert_eq!(
            data.backups(&data.project).len(),
            1,
            "{name}：走正常的升级，留一份备份"
        );
        let notices = upgrade_notices(&engine);
        assert_eq!(notices.len(), 1, "{name}：升级说一次：{notices:?}");
        assert_names_old_backup(name, &notices[0].message);
        assert_eq!(notices[0].params["project"], data.project);
        if name == "pipeline.status" {
            data.run_on(&engine, name, json!({})).unwrap();
            assert!(upgrade_notices(&engine).is_empty(), "不再说第二次");
        }
    }
}

#[test]
fn nfr_006_gui_reads_leave_the_upgrade_to_the_opening_step() {
    let data = Old::half_published().copy();
    let gui = data.env.engine().with_via(Via::Gui);
    for (name, params) in [
        ("pipeline.status", json!({})),
        ("finding.marks", json!({"doc": [NOTE_DOC]})),
        ("entity.list", json!({})),
    ] {
        let error = data.run_on(&gui, name, params).unwrap_err();
        assert_eq!(error.code, ErrorCode::Conflict, "{name}");
        assert!(error.hint.unwrap().contains("project stats"), "{name}");
    }
    assert!(data.backups(&data.project).is_empty());
    data.run_on(&gui, "project.stats", json!({})).unwrap();
    data.run_on(&gui, "pipeline.status", json!({})).unwrap();
}

/// 自检、审计查询始终只读；不靠新表结构的检索在旧库上照样能用，也不为它升级。
#[test]
fn nfr_006_log_and_doctor_and_plain_search_never_upgrade() {
    let data = Old::half_published().copy();
    let project = json!(data.project);
    // 自检看的是当前项目。
    data.env
        .engine()
        .run_command("project.use", json!({"project": project}))
        .unwrap();
    let before = data.database(&data.project);
    for (name, params) in [
        ("doctor", json!({})),
        ("log.query", json!({"project": project})),
        ("log.verify", json!({})),
        ("search.text", json!({"project": project, "query": "报告"})),
        ("search.index-status", json!({"project": project})),
        ("doc.facets", json!({"project": project})),
    ] {
        let engine = data.env.engine();
        engine
            .run_command(name, params)
            .unwrap_or_else(|error| panic!("{name}：{error:?}"));
        assert!(
            data.database(&data.project) == before,
            "{name} 不能改项目库"
        );
        assert!(data.backups(&data.project).is_empty(), "{name}");
        assert!(upgrade_notices(&engine).is_empty(), "{name}");
    }
}

/// 经 MCP 与 `doc.list` 一样升级；提示交给这次请求，不带本机路径。没授权的项目碰不到。
#[test]
fn nfr_006_mcp_upgrades_like_doc_list_and_only_when_allowed() {
    let old = Old::half_published();
    for name in ["doc.list", "pipeline.status", "finding.list", "entity.list"] {
        let data = old.copy();
        let engine = |allowed: &str| {
            let mut engine = data.env.engine().with_via(Via::Mcp);
            engine.mcp_access = Some(Arc::new(clairmap_contracts::mcp::McpClientConfig {
                projects: vec![allowed.into()],
                ..Default::default()
            }));
            engine
        };
        let before = data.database(&data.project);
        data.run_on(&engine(OTHER_PROJECT), name, json!({}))
            .unwrap_err();
        assert!(
            data.database(&data.project) == before,
            "{name}：没授权的项目不动"
        );

        let (reply, advice) = project::capture_upgrade_advice(|| {
            data.run_on(&engine(&data.project), name, json!({}))
        });
        reply.unwrap_or_else(|error| panic!("{name}：{error:?}"));
        assert_eq!(advice.len(), 1, "{name}：{advice:?}");
        assert_eq!(advice[0].params["project"], data.project);
        assert!(advice[0].message.contains("旧版程序以后打不开"), "{name}");
        let root = data.env.root().display().to_string();
        assert!(!advice[0].message.contains(&root), "{name}：不给本机路径");
    }
}

/// 只升这条命令要读的项目，别的旧项目原样不动。
#[test]
fn nfr_006_only_the_requested_project_is_upgraded() {
    let data = Old::half_published().copy();
    let created = data
        .env
        .engine()
        .run_command(
            "project.create",
            json!({"company_name": "临澜示例科技有限公司", "short_name": "临澜科技"}),
        )
        .unwrap();
    let other = created.data["id"].as_str().unwrap();
    // 另一个项目也换成旧结构的库。
    for suffix in ["", "-wal", "-shm"] {
        let path = data
            .dir(other)
            .join(format!("{}{suffix}", project::PROJECT_DB_FILE));
        if path.exists() {
            fs::remove_file(path).unwrap();
        }
    }
    drop(data.open_at(other, old()));
    let before = data.database(other);
    for name in ["pipeline.status", "finding.list", "entity.list"] {
        data.run(name).unwrap();
    }
    assert_eq!(data.backups(&data.project).len(), 1);
    assert!(data.database(other) == before, "别的项目不动");
    assert!(data.backups(other).is_empty());
}

/// 上次升级做到一半被杀：接着做完。退回旧版要用最初那份完整的备份，不是半路留的。
#[test]
fn nfr_006_first_command_finishes_an_interrupted_upgrade() {
    let old = Old::half_published();
    for (steps, name) in [
        (1, "pipeline.status"),
        (4, "pipeline.run"),
        (8, "finding.list"),
        (12, "entity.list"),
    ] {
        let data = old.copy();
        let db = data.open_at(&data.project, &halfway(steps));
        // 目标记的是这一版，步骤只做了一部分。
        db.write(OpSpec::new(AuditAction::DbMigrate, Via::Cli), |tx| {
            crate::infra::db::meta_set(
                tx,
                "migration_upgrade",
                &format!("{}/", version_text(latest())),
            )
        })
        .unwrap();
        drop(db);
        let engine = data.env.engine();
        data.run_on(&engine, name, json!({}))
            .unwrap_or_else(|error| panic!("做了 {steps} 步后跑 {name}：{error:?}"));
        assert_names_old_backup(name, &upgrade_notices(&engine)[0].message);
    }
}

/// 备份目录里还有别的版本留下的更新的备份：提示指这次升级前的那份，不是最新的一份。
#[test]
fn nfr_006_the_upgrade_notice_names_the_matching_backup() {
    let data = Old::half_published().copy();
    let dir = data.dir(&data.project).join("backups");
    fs::create_dir_all(&dir).unwrap();
    clairmap_platform::ensure_private_dir(&dir).unwrap();
    fs::write(
        dir.join("project.db.29990101T000000Z.vaud-2_rsk-9.pre-migrate.bak"),
        "别的版本留下的",
    )
    .unwrap();
    let engine = data.env.engine();
    data.run_on(&engine, "pipeline.status", json!({})).unwrap();
    assert_names_old_backup("升级", &upgrade_notices(&engine)[0].message);
}

#[test]
fn nfr_006_two_first_commands_at_once_both_succeed() {
    let data = Old::half_published().copy();
    let barrier = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        for name in ["pipeline.status", "pipeline.run"] {
            let (data, barrier) = (&data, &barrier);
            scope.spawn(move || {
                let engine = data.env.engine();
                barrier.wait();
                data.run_on(&engine, name, json!({}))
                    .unwrap_or_else(|error| panic!("{name}：{error:?}"));
            });
        }
    });
}

/// 别的程序正在写这个项目：说明正忙，不改库，等它用完就好。
#[test]
fn nfr_006_a_busy_old_project_is_reported_as_busy() {
    let data = Old::half_published().copy();
    let other = data.open_at(&data.project, old());
    let error = other
        .write(OpSpec::new(AuditAction::Import, Via::Cli), |_| {
            Ok::<_, SqlError>(data.run("pipeline.status").unwrap_err())
        })
        .unwrap();
    drop(other);
    assert_eq!(error.code, ErrorCode::Conflict, "{error:?}");
    assert!(!error.message.contains("完整性"), "{error:?}");
    assert!(
        error.hint.as_ref().unwrap().contains("没有改动"),
        "{error:?}"
    );
    assert!(data.backups(&data.project).is_empty());
    data.run("pipeline.status").unwrap();
}

/// 留不下备份（盘满、不能写）就停下说清，库一个字节不动；腾出地方再跑就好。
#[test]
fn nfr_006_an_impossible_upgrade_explains_itself_and_changes_nothing() {
    let old = Old::half_published();
    for name in ["pipeline.status", "finding.list", "entity.list"] {
        let data = old.copy();
        let before = data.database(&data.project);
        let blocker = data.dir(&data.project).join("backups");
        fs::write(&blocker, "占住备份目录的名字").unwrap();
        let error = data.run(name).unwrap_err();
        assert_eq!(error.code, ErrorCode::Internal, "{name}：{error:?}");
        assert!(!error.message.contains("完整性"), "{name}：{error:?}");
        let hint = error.hint.unwrap();
        assert!(
            hint.contains("项目库没有改动") && hint.contains("备份"),
            "{name}：{hint}"
        );
        assert!(data.database(&data.project) == before, "{name}");
        fs::remove_file(&blocker).unwrap();
        data.run(name)
            .unwrap_or_else(|error| panic!("{name} 重来：{error:?}"));
    }
}

#[cfg(unix)]
#[test]
fn nfr_006_a_read_only_project_directory_is_not_called_damage() {
    use std::os::unix::fs::PermissionsExt as _;

    let data = Old::half_published().copy();
    let dir = data.dir(&data.project);
    let before = data.database(&data.project);
    let set = |mode| fs::set_permissions(&dir, fs::Permissions::from_mode(mode)).unwrap();
    set(0o500);
    if fs::write(dir.join("probe"), "").is_ok() {
        set(0o700);
        println!("跳过：这个账号不受目录权限限制");
        return;
    }
    let errors = ["pipeline.status", "finding.list", "entity.list"].map(|name| data.run(name));
    set(0o700);
    for error in errors {
        let error = error.unwrap_err();
        assert_ne!(error.code, ErrorCode::Integrity, "{error:?}");
        assert!(!error.message.contains("完整性"), "{error:?}");
    }
    assert!(data.database(&data.project) == before);
}

/// 库比程序新：请用户升级程序，不叫他去升级项目库，库不动。
#[test]
fn nfr_006_a_newer_project_asks_for_a_newer_program() {
    let data = Old::half_published().copy();
    let db = data.open_at(&data.project, latest());
    db.tamper_for_tests(
        "UPDATE sys_migration SET version=99 WHERE module='rsk'
         AND version=(SELECT max(version) FROM sys_migration WHERE module='rsk')",
    )
    .unwrap();
    drop(db);
    let before = data.database(&data.project);
    for name in [
        "pipeline.status",
        "pipeline.run",
        "finding.list",
        "entity.list",
    ] {
        let error = data.run(name).unwrap_err();
        assert_eq!(error.code, ErrorCode::Conflict, "{name}：{error:?}");
        assert!(error.message.contains("升级程序"), "{name}：{error:?}");
        assert!(error.hint.is_none(), "{name}：{error:?}");
    }
    assert!(data.database(&data.project) == before);
}

fn assert_reported_as_damaged(data: &Data, what: &str) {
    for name in ["pipeline.status", "pipeline.run"] {
        let error = data
            .run(name)
            .err()
            .unwrap_or_else(|| panic!("{what}：{name} 不能当作正常"));
        assert_eq!(
            error.code,
            ErrorCode::Integrity,
            "{what}：{name}：{error:?}"
        );
    }
}

#[test]
fn nfr_006_a_damaged_page_is_still_reported() {
    let source = Old::half_published();
    for (what, versions) in [("旧库", old()), ("升级过的库", latest())] {
        let data = source.copy();
        let db = data.open_at(&data.project, versions);
        let page = db
            .read(|view| {
                view.query_i64(
                    "SELECT rootpage FROM sqlite_schema WHERE name='grf_doc_projection'",
                    &[],
                )
            })
            .unwrap();
        drop(db);
        let path = data.dir(&data.project).join(project::PROJECT_DB_FILE);
        let mut bytes = fs::read(&path).unwrap();
        let start = usize::try_from(page - 1).unwrap() * PAGE_SIZE;
        for byte in &mut bytes[start + 64..start + 128] {
            *byte ^= 0x5a;
        }
        fs::write(&path, bytes).unwrap();
        assert_reported_as_damaged(&data, what);
    }
}

/// SQLCipher 的缺省页大小，项目库没有另设。
const PAGE_SIZE: usize = 4096;

#[test]
fn nfr_006_a_missing_index_is_still_reported() {
    let source = Old::half_published();
    for (what, versions, index) in [
        // 升级途中有一步要先删掉这个索引再重建。
        ("旧库", old(), "rsk_finding_evidence_document"),
        ("升级过的库", latest(), "rsk_doc_profile_rules"),
    ] {
        let data = source.copy();
        let db = data.open_at(&data.project, versions);
        db.tamper_for_tests(&format!("DROP INDEX {index}")).unwrap();
        drop(db);
        assert_reported_as_damaged(&data, what);
    }
}

fn assert_works_from(point: &str, commands: &[&str]) {
    let old = Old::at(point, None);
    for name in commands {
        old.copy()
            .run(name)
            .unwrap_or_else(|error| panic!("从 {point} 起，头一条就跑 {name}：{error:?}"));
    }
}

/// 几种旧法各取一版：项目登记的表还不全、全局库还没有规则与模型的表、全局库的模型表旧、任务表旧。
#[test]
fn nfr_006_the_first_command_works_from_older_versions() {
    assert_works_from(
        "first_commit",
        &["pipeline.status", "finding.list", "entity.list"],
    );
    for point in ["slice_7", "m2_llm", "slice_10b_lifecycle"] {
        assert_works_from(point, &["pipeline.status"]);
    }
}

#[test]
fn slow_ci_nfr_006_the_first_command_works_from_every_frozen_version() {
    for point in FREEZE_POINTS {
        assert_works_from(point.name, &["pipeline.status"]);
    }
}
