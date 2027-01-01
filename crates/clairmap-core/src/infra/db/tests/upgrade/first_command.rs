//! 换新版后头一条命令：旧库先升级再算，不管先跑哪一条；真坏了的照旧报完整性失败。
//!
//! 起点是一份没升级过的旧数据目录：图谱没发布完，又有风险待办在等。每条命令用它的一份拷贝，互不影响。

use super::*;
use crate::commands::{CommandError, CommandReply, Effect};
use crate::runtime::{DB_BACKUP_FAILED, DB_DAMAGED, DB_NEWER, DB_UPGRADE_WAIT};
use clairmap_contracts::cli::{CommandAdvice, ErrorCode};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::infra::db::tests::migration_backup::{
    PausePoint, wait_for_signal_for, with_migration_pause,
};
use crate::infra::db::upgrade_lock::lock_path;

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
    _parent: Option<tempfile::TempDir>,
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
        Self {
            _parent: Some(parent),
            ..Self::opened(root)
        }
    }

    fn opened(root: PathBuf) -> Self {
        let project = fs::read_to_string(root.join("project-id.txt")).unwrap();
        Self {
            _parent: None,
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
        } else if !entry.file_name().to_string_lossy().ends_with("-shm") {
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

    /// 连同还没并回主库的日志一起再拷一份：`db` 开着时日志不会被并掉。共享内存文件不拷，打开时会重建。
    fn copy_with_log(&self) -> Self {
        let env = Env::new();
        copy_dir(&self.env.data_dir(), &env.data_dir());
        copy_dir(&self.env.key_dir(), &env.key_dir());
        Self {
            env,
            project: self.project.clone(),
        }
    }

    /// 主库与日志两个文件的内容。
    fn files(&self, database: &Path) -> (Vec<u8>, Vec<u8>) {
        let log = PathBuf::from(format!("{}-wal", database.display()));
        (
            fs::read(database).unwrap(),
            fs::read(log).unwrap_or_default(),
        )
    }

    fn project_file(&self) -> PathBuf {
        self.dir(&self.project).join(project::PROJECT_DB_FILE)
    }

    fn global_file(&self) -> PathBuf {
        self.env.data_dir().join(crate::runtime::GLOBAL_DB_FILE)
    }

    /// 整个数据目录里每个文件的内容。只读打开也可能在库旁留下空的日志与共享内存文件，里面没有内容，不算；
    /// 每条命令都写的运行日志（`logs`）也不算。
    fn everything(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        fn walk(dir: &Path, found: &mut BTreeMap<PathBuf, Vec<u8>>) {
            for entry in fs::read_dir(dir).unwrap() {
                let entry = entry.unwrap();
                let (path, name) = (entry.path(), entry.file_name());
                let name = name.to_string_lossy();
                if entry.file_type().unwrap().is_dir() {
                    if name != "logs" {
                        walk(&path, found);
                    }
                } else if !name.ends_with("-shm") {
                    let bytes = fs::read(&path).unwrap();
                    if !(name.ends_with("-wal") && bytes.is_empty()) {
                        found.insert(path, bytes);
                    }
                }
            }
        }
        let mut found = BTreeMap::new();
        walk(&self.env.data_dir(), &mut found);
        found
    }

    /// 备份目录里连临时文件也没有。
    fn no_backup_files(&self, dir: &Path) -> bool {
        fs::read_dir(dir.join("backups")).map_or(true, |mut entries| entries.next().is_none())
    }

    fn global_backups(&self) -> Vec<String> {
        backups(&self.env.data_dir(), crate::runtime::GLOBAL_DB_FILE)
    }

    fn read_only(&self) -> ReadOnlyDb {
        let master = crate::infra::crypto::keystore::load_master_key(&self.env.key_dir()).unwrap();
        project::open_project_db_inspect(&master, &self.env.data_dir(), &self.project).unwrap()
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

/// 会写的命令当头一条：先升级再做自己的事。
#[test]
fn nfr_006_a_first_writing_command_upgrades_an_old_project_first() {
    let old = Old::half_published();
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("new.txt");
    fs::write(&file, "测试样本·虚拟数据").unwrap();
    for (name, params) in [
        ("pipeline.run", json!({})),
        ("finding.run", json!({})),
        ("extract.run", json!({"stale": true})),
        ("parse.run", json!({})),
        ("import", json!({"paths": [file]})),
    ] {
        let data = old.copy();
        let engine = data.env.engine();
        let reply = data
            .run_on(&engine, name, params)
            .unwrap_or_else(|error| panic!("头一条就跑 {name}：{error:?}"));
        // 测试环境没有沙箱 worker，解析做不了是另一回事。
        assert!(
            reply
                .error
                .as_ref()
                .is_none_or(|error| error.code == ErrorCode::SandboxUnavailable),
            "{name}：{:?}",
            reply.error
        );
        assert_upgraded_once(&data, &engine, name);
    }
}

fn assert_upgraded_once(data: &Data, engine: &crate::Engine, name: &str) {
    assert_eq!(
        data.backups(&data.project).len(),
        1,
        "{name}：走正常的升级，留一份备份"
    );
    let notices = upgrade_notices(engine);
    assert_eq!(notices.len(), 1, "{name}：升级说一次：{notices:?}");
    assert_names_old_backup(name, &notices[0].message);
    assert_eq!(notices[0].params["project"], data.project);
}

/// 只读命令碰到旧库怎么办。
enum FirstRead {
    /// 先升级再答。
    Upgrades(Value),
    /// 全程只读，旧库上也答得对。
    NeverWrites(Value),
    /// 不看项目库。
    NoProject(Value),
}

/// 每条只读命令当头一条时怎么跑。新加的只读命令要在这里登记，漏了 [`every_read_only_command`] 就失败。
/// 要参数的用种子里的编号；种子里没有的（实体、关系、发现、问答）给一个不存在的。
fn first_read(name: &str) -> Option<FirstRead> {
    use FirstRead::{NeverWrites, NoProject, Upgrades};
    Some(match name {
        "doctor" | "log.query" | "log.verify" => NeverWrites(json!({})),
        "version" | "key.path" | "config.list" | "client.info" | "project.list" | "rule.list"
        | "llm.config-list" | "llm.hw" | "project.show" | "class.list" => NoProject(json!({})),
        "config.get" => NoProject(json!({"key": "display.mask_secrets"})),
        "rule.show" => NoProject(json!({"target": "clairmap.network"})),
        "rule.test" => NoProject(json!({"target": "clairmap.network", "text": "192.0.2.10"})),
        "rule.check" => NoProject(json!({"path": RULE_PACK})),
        "llm.config-show" => NoProject(json!({"name": "没有这个"})),
        "batch.list"
        | "dict.list"
        | "doc.facets"
        | "doc.list"
        | "doc.reparse-changed"
        | "entity.list"
        | "entity.stats"
        | "extract.status"
        | "finding.list"
        | "finding.stats"
        | "graph.summary"
        | "llm.dictionary-list"
        | "llm.queue"
        | "mention.list"
        | "parse.status"
        | "password.list"
        | "pipeline.status"
        | "project.stats"
        | "relation.list"
        | "search.index-status"
        | "qa.list" => Upgrades(json!({})),
        "pipeline.failures" => Upgrades(json!({"segment": "graph"})),
        "finding.marks" => Upgrades(json!({"doc": [NOTE_DOC]})),
        "search.text" | "search.project-text" | "search.filter" => {
            Upgrades(json!({"query": "报告"}))
        }
        "search.query" => Upgrades(json!({"entity_type": "ip", "normalized": "192.0.2.10"})),
        "doc.locate" => Upgrades(
            json!({"document": NOTE_DOC, "mention": "men_66666666666666666666666666666666"}),
        ),
        "doc.show" | "doc.provenance" | "llm.candidates" | "extract.relaxed-list" => {
            Upgrades(json!({"document": NOTE_DOC}))
        }
        "llm.template-preview" => Upgrades(json!({"document": NOTE_DOC, "candidate": NO_ID})),
        "note.show" | "note.history" => Upgrades(json!({"note": NO_ID})),
        "batch.show" => Upgrades(json!({"batch": NO_ID})),
        "qa.show" => Upgrades(json!({"conversation_id": NO_ID})),
        "qa.cite" => Upgrades(json!({"turn_id": NO_ID, "citation_id": "没有这条"})),
        "mention.show" => Upgrades(json!({"id": "men_66666666666666666666666666666666"})),
        "entity.selection" => Upgrades(json!({"mention": "men_66666666666666666666666666666666"})),
        "entity.show" => Upgrades(json!({"id": "ent_66666666666666666666666666666666"})),
        "graph.neighbors" => Upgrades(json!({"entity": ["ent_66666666666666666666666666666666"]})),
        "relation.show" => Upgrades(json!({"id": "rel_66666666666666666666666666666666"})),
        "finding.show" => Upgrades(json!({"id": "fnd_66666666666666666666666666666666"})),
        _ => return None,
    })
}

const NO_ID: &str = "0190aaaa-0000-7000-8000-00000000ffff";
const RULE_PACK: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../clairmap-rules/data/dict/clairmap.exclusion.dict.toml"
);

/// 登记的全部只读命令。
fn every_read_only_command() -> Vec<(&'static str, FirstRead)> {
    let (mut listed, mut missing) = (Vec::new(), Vec::new());
    for spec in crate::commands::registry() {
        if spec.is_engine() && spec.effect == Effect::ReadOnly {
            match first_read(spec.name) {
                Some(how) => listed.push((spec.name, how)),
                None => missing.push(spec.name),
            }
        }
    }
    assert!(missing.is_empty(), "没有登记碰到旧库怎么办：{missing:?}");
    listed
}

/// 旧库里各表的内容，按旧版有的列取。库的记账（迁移记录、时钟）不算；审计只会多不会少，另比。
fn contents(db: &ReadOnlyDb, columns: Option<&BTreeMap<String, String>>) -> Contents {
    db.read(|view| {
        let columns = match columns {
            Some(columns) => columns.clone(),
            None => view
                .query_all(
                    "SELECT m.name, group_concat('CASE WHEN length(' || c.name || ')>1000000 THEN length('
                         || c.name || ') ELSE quote(' || c.name || ') END', '||'',''||')
                     FROM sqlite_master m, pragma_table_info(m.name) c
                     WHERE m.type='table' AND m.name NOT GLOB 'sqlite_*' AND m.name NOT GLOB 'sys_*'
                     GROUP BY m.name",
                    &[],
                    |row| Ok((row.get_text(0)?, row.get_text(1)?)),
                )?
                .into_iter()
                .collect(),
        };
        let mut rows = BTreeMap::new();
        for (table, select) in &columns {
            let mut found =
                view.query_all(&format!("SELECT {select} FROM {table}"), &[], |row| {
                    row.get_text(0)
                })?;
            found.sort();
            rows.insert(table.clone(), found);
        }
        Ok(Contents { columns, rows })
    })
    .unwrap()
}

struct Contents {
    columns: BTreeMap<String, String>,
    rows: BTreeMap<String, Vec<String>>,
}

impl Contents {
    fn assert_kept(&self, db: &ReadOnlyDb, what: &str) {
        let now = contents(db, Some(&self.columns));
        for (table, before) in &self.rows {
            let after = &now.rows[table];
            if table.starts_with("aud_") {
                let lost = before.iter().find(|row| !after.contains(row));
                assert!(
                    table == "aud_head" || lost.is_none(),
                    "{what}：{table} 少了 {lost:?}"
                );
            } else {
                assert_eq!(before, after, "{what}：{table} 变了");
            }
        }
    }
}

fn check_first_read(old: &Old, before: &Contents, name: &str, how: FirstRead) {
    let data = old.copy();
    let engine = data.env.engine();
    let (params, upgrades) = match how {
        FirstRead::Upgrades(params) => (params, Some(true)),
        FirstRead::NeverWrites(params) => (params, Some(false)),
        FirstRead::NoProject(params) => (params, None),
    };
    let files = (upgrades == Some(false)).then(|| data.everything());
    let project_file = data.files(&data.project_file());
    let result = if upgrades == Some(true) {
        data.run_on(&engine, name, params)
    } else {
        engine.run_command(name, params)
    };
    if name == "doc.reparse-changed" {
        let reply = result.as_ref().expect("旧库升级后能读取读法名单");
        let list: clairmap_contracts::reparse_changed::ReparseChanged =
            serde_json::from_value(reply.data.clone()).unwrap();
        assert_eq!(list.project, data.project);
        assert_eq!(list.summary.documents, 0);
        assert!(list.documents.is_empty());
    }
    match result {
        // 种子不是一份完好的数据目录，自检报出问题是对的。
        Ok(reply) => assert!(
            reply.error.as_ref().is_none_or(|error| match name {
                "doctor" => error.code == ErrorCode::CheckFailed,
                // 种子里另一个项目没有密钥，它的链打不开；别的链都要核得过。
                "log.verify" => error.message.contains("0 条链有断点，1 条链打不开"),
                _ => false,
            }),
            "{name}：{:?}",
            reply.error
        ),
        // 种子里没有实体、关系、发现与问答，查一个不存在的编号，答“没有”就对；表头候选不存在时说的是冲突。
        Err(error) => assert_eq!(
            error.code,
            if name == "llm.template-preview" {
                ErrorCode::Conflict
            } else {
                ErrorCode::NotFound
            },
            "{name}：{error:?}"
        ),
    }
    if upgrades == Some(true) {
        assert_upgraded_once(&data, &engine, name);
    } else {
        assert!(
            data.files(&data.project_file()) == project_file,
            "{name}：项目库变了"
        );
        assert!(data.backups(&data.project).is_empty(), "{name}");
    }
    if upgrades == Some(false) {
        let (before, after) = (files.unwrap(), data.everything());
        let changed: Vec<_> = before
            .keys()
            .chain(after.keys())
            .filter(|path| before.get(*path) != after.get(*path))
            .collect();
        assert!(changed.is_empty(), "{name}：全程只读，却动了 {changed:?}");
    }
    before.assert_kept(&data.read_only(), name);
}

/// 每次都跑的：全程只读的一条不少，见 [`nfr_006_read_only_commands_work_first_on_an_old_project`]；先升级再答的各种打开方式，
/// 与读全局库的，至少有这些。
const FIRST_READS: [&str; 13] = [
    "pipeline.status",
    "project.stats",
    "doc.list",
    "finding.list",
    "entity.list",
    "extract.status",
    "search.query",
    "doc.show",
    "doc.reparse-changed",
    "finding.show",
    "qa.list",
    "project.show",
    "project.list",
];

/// 登记的只读命令都要写明碰到旧库怎么办，漏了就红；[`FIRST_READS`] 与全程只读的各当头一条跑一遍，其余在慢档里跑。
#[test]
fn nfr_006_read_only_commands_work_first_on_an_old_project() {
    let mut commands = every_read_only_command();
    for name in FIRST_READS {
        assert!(commands.iter().any(|(known, _)| *known == name), "{name}");
    }
    commands.retain(|(name, how)| {
        matches!(how, FirstRead::NeverWrites(_)) || FIRST_READS.contains(name)
    });
    check_first_reads(commands);
}

#[test]
fn slow_ci_nfr_006_every_read_only_command_works_first_on_an_old_project() {
    check_first_reads(every_read_only_command());
}

const FIRST_READS_ROOT: &str = "CLAIRMAP_TEST_FIRST_READS_ROOT";
const FIRST_READS_NAMES: &str = "CLAIRMAP_TEST_FIRST_READS_NAMES";

/// 每一条都当头一条跑：要么先升级再答，要么全程只读也答得对；旧库里的内容前后逐项相同。
///
/// 分给几个进程：SQLCipher 在一个进程里共用一把锁，几条线程同时升级比排着队还慢。
fn check_first_reads(commands: Vec<(&'static str, FirstRead)>) {
    const PROCESSES: usize = 4;
    let old = Old::half_published();
    let children: Vec<_> = (0..PROCESSES)
        .map(|index| {
            let names: Vec<_> = commands
                .iter()
                .skip(index)
                .step_by(PROCESSES)
                .map(|(name, _)| *name)
                .collect();
            Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "infra::db::tests::upgrade::first_command::first_reads_child_entry",
                ])
                .env(FIRST_READS_ROOT, &old.root)
                .env(FIRST_READS_NAMES, names.join(","))
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap()
        })
        .collect();
    let outputs: Vec<_> = children
        .into_iter()
        .map(|child| child.wait_with_output().unwrap())
        .collect();
    let failed: Vec<_> = outputs
        .iter()
        .filter(|output| !output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout))
        .collect();
    assert!(failed.is_empty(), "{}", failed.concat());
}

/// [`check_first_reads`] 起的子进程，单独跑时什么也不做。
#[test]
fn first_reads_child_entry() {
    let Some(root) = std::env::var_os(FIRST_READS_ROOT) else {
        return;
    };
    let old = Old::opened(root.into());
    let before = contents(&old.copy().read_only(), None);
    let names = std::env::var(FIRST_READS_NAMES).unwrap();
    let mut failed = Vec::new();
    for name in names.split(',') {
        let how = first_read(name).unwrap();
        let check = || check_first_read(&old, &before, name, how);
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(check)).is_err() {
            failed.push(name);
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}

/// 主密钥、客户端记录丢了或坏了，查审计照实说，不借着“重新初始化”升级旧库。
#[test]
fn nfr_006_log_never_writes_even_when_the_identity_is_broken() {
    let old = Old::half_published();
    for (what, broken) in [
        ("主密钥丢了", None),
        ("主密钥坏了", Some("乱写的")),
        ("客户端记录丢了", None),
        ("客户端记录坏了", Some("乱写的")),
    ] {
        let data = old.copy();
        let master = what.starts_with("主密钥");
        let file = if master {
            data.env.key_dir().join("master.key")
        } else {
            data.env.data_dir().join("client.json")
        };
        match broken {
            Some(text) => fs::write(&file, text).unwrap(),
            None => fs::remove_file(&file).unwrap(),
        }
        let before = data.everything();
        for (name, params) in [
            ("log.verify", json!({})),
            ("log.query", json!({"global": true})),
        ] {
            let result = data.env.engine().run_command(name, params);
            // 查事件用不着客户端记录。
            assert_eq!(
                result.is_err(),
                master || name == "log.verify",
                "{what} {name}：{:?}",
                result.err()
            );
            assert!(data.everything() == before, "{what} {name}：全程只读");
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

/// 自检与审计查询在最早的旧库上也全程只读：全局库的登记表还不全，照样查得出来，两个库都不动。
#[test]
fn nfr_006_log_and_doctor_never_write_to_the_oldest_data() {
    let old = Old::at("slice_1b", None);
    let before = contents(&old.copy().read_only(), None);
    for name in ["doctor", "log.query", "log.verify"] {
        check_first_read(&old, &before, name, first_read(name).unwrap());
    }
}

/// 桌面上检索不升级项目库，旧库照样能搜。
#[test]
fn nfr_006_gui_search_reads_an_old_project_as_it_is() {
    let data = Old::half_published().copy();
    let before = data.files(&data.project_file());
    let gui = data.env.engine().with_via(Via::Gui);
    data.run_on(&gui, "search.text", json!({"query": "报告"}))
        .unwrap();
    assert!(data.files(&data.project_file()) == before);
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
    let source = Old::half_published();
    for (steps, name) in [
        (1, "pipeline.status"),
        (4, "pipeline.run"),
        (8, "finding.list"),
        (12, "entity.list"),
    ] {
        let data = source.copy();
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
        let notice = upgrade_notices(&engine).remove(0).message;
        assert_names_old_backup(name, &notice);
        // 留了两份：最初的完整一份，接着做之前的半成品一份。提示指前一份，旧版真能打开它。
        let backups = data.backups(&data.project);
        let (partial, whole): (Vec<_>, Vec<_>) =
            backups.iter().partition(|file| file.contains("-partial."));
        assert_eq!((partial.len(), whole.len()), (1, 1), "{name}：{backups:?}");
        assert!(notice.contains(whole[0].as_str()), "{name}：{notice}");
        assert!(!notice.contains("-partial."), "{name}：{notice}");
        let restored = data.copy_with_log();
        let dir = restored.dir(&restored.project);
        for suffix in ["", "-wal"] {
            let _ = fs::remove_file(dir.join(format!("{}{suffix}", project::PROJECT_DB_FILE)));
        }
        fs::copy(dir.join("backups").join(whole[0]), restored.project_file()).unwrap();
        drop(restored.open_at(&restored.project, old()));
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

/// 旧库带着一份没并回主库的日志：最近的写入只在日志里。
fn with_unmerged_log() -> Data {
    let data = Old::half_published().copy();
    let db = data.open_at(&data.project, old());
    db.write(OpSpec::new(AuditAction::Import, Via::Cli), |tx| {
        tx.execute("UPDATE rsk_pending SET reason='evidence'", &[])
    })
    .unwrap();
    let copy = data.copy_with_log();
    drop(db);
    assert!(!copy.files(&copy.project_file()).1.is_empty(), "要有日志");
    copy
}

/// 备份留不成的几种办法：目录建不出，盘上放不下。返回撤掉它的办法。
fn block_backup(dir: &Path, how: &str) -> Box<dyn FnOnce()> {
    let full = &crate::infra::db::migrate::TEST_FREE_SPACE;
    if how == "盘满" {
        full.set(Some(1024));
        return Box::new(|| full.set(None));
    }
    let blocker = dir.join("backups");
    fs::write(&blocker, "占住备份目录的名字").unwrap();
    Box::new(move || fs::remove_file(blocker).unwrap())
}

/// 留不下备份就停下说清：主库与日志一个字节不动，旧版照常打开；腾出地方再跑就好。
#[test]
fn nfr_006_an_impossible_upgrade_explains_itself_and_changes_nothing() {
    let source = with_unmerged_log();
    for (how, name) in [
        ("目录", "pipeline.status"),
        ("盘满", "finding.list"),
        ("目录", "entity.list"),
        // 桌面升级项目库走的是这一条。
        ("盘满", "project.stats"),
    ] {
        let data = source.copy_with_log();
        let before = data.files(&data.project_file());
        assert!(!before.1.is_empty());
        let unblock = block_backup(&data.dir(&data.project), how);
        let error = data.run(name).unwrap_err();
        unblock();
        assert_eq!(error.code, ErrorCode::Internal, "{how} {name}：{error:?}");
        assert!(!error.message.contains("完整性"), "{how} {name}：{error:?}");
        let advice = error.advice.as_ref().unwrap();
        assert_eq!(advice.code, DB_BACKUP_FAILED, "{how} {name}");
        assert_eq!(advice.params.get("resuming"), Some(&json!(false)));
        assert!(
            advice.message.contains("没有改动")
                && advice.message.contains("backups")
                && advice.message.contains("MB"),
            "{how} {name}：{advice:?}"
        );
        assert!(
            data.files(&data.project_file()) == before,
            "{how} {name}：主库与日志都要原样"
        );
        assert!(
            data.no_backup_files(&data.dir(&data.project)),
            "{how} {name}"
        );
        let again = data.copy_with_log();
        drop(again.open_at(&again.project, old()));
        data.run(name)
            .unwrap_or_else(|error| panic!("{how} {name} 重来：{error:?}"));
    }
}

/// 预先看过留得下，真复制时还是写不下（别的程序恰好把盘占满）：日志这时已经并进主库，内容逐条不变，没有升级，
/// 半份备份不留，旧版照常打开。
#[test]
fn nfr_006_a_backup_that_fails_while_copying_leaves_the_old_content() {
    let data = with_unmerged_log();
    let before = contents(&data.read_only(), None);
    let steps = |data: &Data| {
        data.read_only()
            .read(|view| {
                view.query_opt(
                    "SELECT group_concat(module || version) FROM sys_migration",
                    &[],
                    |row| row.get_text(0),
                )
            })
            .unwrap()
    };
    let versions = steps(&data);
    crate::infra::db::migrate::TEST_COPY_FAILS.set(true);
    let error = data.run("project.stats").unwrap_err();
    assert!(
        !crate::infra::db::migrate::TEST_COPY_FAILS.take(),
        "走到了复制那一步"
    );
    assert_eq!(error.advice.unwrap().code, DB_BACKUP_FAILED);
    assert!(data.no_backup_files(&data.dir(&data.project)));
    before.assert_kept(&data.read_only(), "复制失败以后");
    assert_eq!(steps(&data), versions, "一步也没有升");
    let again = data.copy_with_log();
    drop(again.open_at(&again.project, old()));
    data.run("project.stats").unwrap();
}

/// 普通的大项目，四五千份资料就到这个大小：备份是完整的，退回去旧版打得开，升级后内容逐条不变。
#[test]
#[ignore = "占 3 GB 多的盘、跑几分钟，动了迁移与备份时手工跑"]
fn nfr_006_a_database_over_one_gigabyte_upgrades_with_a_whole_backup() {
    let data = Old::half_published().copy();
    let db = data.open_at(&data.project, old());
    // SQLite 的文件锁占着 1 GB 处的几百个字节，超过它才试得出来。
    for part in 0..20 {
        db.tamper_for_tests(&format!(
            "INSERT INTO prs_ocr_cache VALUES ('{NOTE_DOC}', randomblob(32), 'filler-{part}',
             printf('%.*c', 64000000, 'x'), 0, 1);
             PRAGMA wal_checkpoint(TRUNCATE);"
        ))
        .unwrap();
    }
    drop(db);
    let size = fs::metadata(data.project_file()).unwrap().len();
    assert!(size > 1200 << 20, "{size}");
    let old_file = fs::read(data.project_file()).unwrap();
    let before = contents(&data.read_only(), None);
    let started = std::time::Instant::now();
    let engine = data.env.engine();
    data.run_on(&engine, "pipeline.status", json!({})).unwrap();
    println!("{} MB 的库升级用了 {:?}", size >> 20, started.elapsed());
    assert_upgraded_once(&data, &engine, "pipeline.status");
    before.assert_kept(&data.read_only(), "升级后");
    let backup = data
        .dir(&data.project)
        .join("backups")
        .join(&data.backups(&data.project)[0]);
    assert!(
        fs::read(&backup).unwrap() == old_file,
        "备份逐字节是升级前的库"
    );
    drop(old_file);
    fs::rename(&backup, data.project_file()).unwrap();
    for suffix in ["-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{suffix}", data.project_file().display()));
    }
    drop(data.open_at(&data.project, old()));
    before.assert_kept(&data.read_only(), "退回旧版");
}

/// 登记过的项目，库文件没了、空了、只剩空壳，都是坏了：不能当成新库从头建，用户看到的会是一个空项目。
#[test]
fn nfr_006_an_emptied_project_database_is_not_taken_for_a_new_one() {
    let source = Old::half_published();
    for what in ["文件没了", "文件空了", "只剩空壳"] {
        let data = source.copy();
        let file = data.project_file();
        fs::remove_file(&file).unwrap();
        match what {
            "文件空了" => fs::write(&file, []).unwrap(),
            "只剩空壳" => {
                let (master, client, _) = data.env.open_parts();
                let keys = crate::infra::crypto::keystore::open_project_keys(
                    &master,
                    &data.dir(&data.project),
                    &data.project,
                )
                .unwrap();
                let opts = OpenOptions::new(DbKind::Global, client.client_id());
                drop(
                    crate::infra::db::open::open_writer(
                        &file,
                        &keys.db_key(),
                        false,
                        opts.busy_timeout,
                        false,
                        false,
                    )
                    .unwrap(),
                );
                assert!(fs::metadata(&file).unwrap().len() > 0);
            }
            _ => {}
        }
        let before = fs::read(&file).ok();
        for name in [
            "project.stats",
            "doc.list",
            "pipeline.status",
            "pipeline.run",
        ] {
            let error = data.run(name).err();
            let error = error.unwrap_or_else(|| panic!("{what}：{name} 不能当作空项目"));
            if matches!(name, "project.stats" | "doc.list") {
                assert_eq!(error.code, ErrorCode::Integrity, "{what} {name}：{error:?}");
                assert_eq!(error.advice.unwrap().code, DB_DAMAGED, "{what} {name}");
            }
            assert!(fs::read(&file).ok() == before, "{what} {name}：没有重建");
        }
    }
}

/// 全局库空了而项目还在：是登记表丢了，说清楚，不往空文件里建新的。
#[test]
fn nfr_006_an_emptied_global_database_is_not_taken_for_a_new_one() {
    let data = Old::half_published().copy();
    let file = data.global_file();
    fs::write(&file, []).unwrap();
    for name in ["project.list", "pipeline.status", "log.verify"] {
        let error = data.env.engine().run_command(name, json!({})).unwrap_err();
        assert_ne!(error.code, ErrorCode::Conflict, "{name}：{error:?}");
        assert!(fs::read(&file).unwrap().is_empty(), "{name}：没有重建");
    }
}

/// 全局库旧而留不下备份：说的是全局库，两个文件都原样。
#[test]
fn nfr_006_an_impossible_global_upgrade_explains_itself() {
    let source = Old::at("first_commit", None);
    for (how, name) in [("目录", "pipeline.status"), ("盘满", "project.stats")] {
        let data = source.copy();
        let before = data.files(&data.global_file());
        let unblock = block_backup(&data.env.data_dir(), how);
        let error = data.run(name).unwrap_err();
        unblock();
        assert_eq!(error.code, ErrorCode::Internal, "{how}：{error:?}");
        assert!(error.message.contains("全局库"), "{how}：{error:?}");
        let advice = error.advice.as_ref().unwrap();
        assert_eq!(advice.code, DB_BACKUP_FAILED, "{how}");
        assert!(advice.message.contains("没有改动"), "{how}：{advice:?}");
        assert!(data.files(&data.global_file()) == before, "{how}");
        assert!(data.no_backup_files(&data.env.data_dir()), "{how}");

        let engine = data.env.engine();
        data.run_on(&engine, name, json!({})).unwrap();
        let notice = engine
            .take_advice()
            .into_iter()
            .find(|advice| advice.code == "data.upgraded")
            .expect("全局库升级了也说一句");
        assert!(notice.message.contains("旧版程序以后打不开"));
        assert!(notice.message.contains(&data.global_backups()[0]));
    }
}

const FIRST_OPEN_ROOT: &str = "CLAIRMAP_TEST_FIRST_OPEN";
const FIRST_OPEN_PROJECT: &str = "CLAIRMAP_TEST_FIRST_PROJECT";
const FIRST_OPEN_READY: &str = "CLAIRMAP_TEST_FIRST_OPEN_READY";
const FIRST_OPEN_RESUME: &str = "CLAIRMAP_TEST_FIRST_OPEN_RESUME";
const FIRST_OPEN_MODE: &str = "CLAIRMAP_TEST_FIRST_OPEN_MODE";
const FIRST_OPEN_VIA_GUI: &str = "CLAIRMAP_TEST_FIRST_OPEN_GUI";

// 协调还要包括真实迁移、备份和进程退出。整组并跑时单个同类用例实测超过 60 秒，
// 给子进程四倍命令开库预算；产品的超时用例另有短期限。
const FIRST_OPEN_PROCESS_WAIT: Duration = Duration::from_secs(4 * 30);

fn wait_for_signal(path: &Path) {
    wait_for_signal_for(path, FIRST_OPEN_PROCESS_WAIT);
}

struct FirstOpenChild {
    mode: &'static str,
    process: Child,
}

impl FirstOpenChild {
    fn wait(&mut self) -> ExitStatus {
        let deadline = Instant::now() + FIRST_OPEN_PROCESS_WAIT;
        loop {
            if let Some(status) = self.process.try_wait().unwrap() {
                return status;
            }
            assert!(
                Instant::now() < deadline,
                "打开旧库的子进程（{}）超过测试时限",
                self.mode
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn assert_succeeded(mut self) {
        let status = self.wait();
        if !status.success() {
            let mut output = String::new();
            self.process
                .stdout
                .take()
                .unwrap()
                .read_to_string(&mut output)
                .unwrap();
            panic!("打开旧库的子进程（{}）失败：{output}", self.mode);
        }
    }

    fn kill(mut self) {
        self.process.kill().unwrap();
        assert!(!self.wait().success());
    }
}

impl Drop for FirstOpenChild {
    fn drop(&mut self) {
        if self.process.try_wait().ok().flatten().is_none() {
            let _ = self.process.kill();
            let _ = self.process.wait();
        }
    }
}

fn first_open_child(
    data: &Data,
    via: Via,
    mode: &'static str,
    ready: Option<&Path>,
    resume: Option<&Path>,
) -> FirstOpenChild {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "infra::db::tests::upgrade::first_command::nfr_006_two_processes_can_open_an_old_global_database_at_once",
        ])
        .env(FIRST_OPEN_ROOT, data.env.root())
        .env(FIRST_OPEN_PROJECT, &data.project)
        .env(FIRST_OPEN_MODE, mode)
        .stdout(std::process::Stdio::piped());
    if let Some(ready) = ready {
        command.env(FIRST_OPEN_READY, ready);
    }
    if let Some(resume) = resume {
        command.env(FIRST_OPEN_RESUME, resume);
    }
    if via == Via::Gui {
        command.env(FIRST_OPEN_VIA_GUI, "1");
    }
    FirstOpenChild {
        mode,
        process: command.spawn().unwrap(),
    }
}

fn hold_upgrade_lock(data: &Data) -> fs::File {
    let path = lock_path(&data.project_file());
    let file = fs::File::create(path).unwrap();
    file.try_lock().unwrap();
    file
}

fn test_upgrade_child(root: PathBuf) {
    let (via, command) = if std::env::var_os(FIRST_OPEN_VIA_GUI).is_some() {
        (Via::Gui, "project.stats")
    } else {
        (Via::Cli, "pipeline.status")
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let engine = crate::Engine::with_overrides(crate::paths::PathOverrides {
        key_dir: Some(root.join("keys")),
        data_dir: Some(root.join("data")),
    })
    .with_env(EnvSource::fixed([]))
    .with_via(via)
    .with_interrupt(Arc::clone(&cancel));
    let project = std::env::var(FIRST_OPEN_PROJECT).unwrap();
    let run = || engine.run_command(command, json!({"project": project}));
    let mode = std::env::var(FIRST_OPEN_MODE).unwrap();
    let point = match mode.as_str() {
        "normal" => {
            run().unwrap();
            return;
        }
        "late-default" | "invalid-lock" => {
            let error = run().unwrap_err();
            if mode == "late-default" {
                assert_eq!(error.code, ErrorCode::Conflict, "{error:?}");
                assert_eq!(error.advice.unwrap().code, DB_UPGRADE_WAIT);
                assert!(error.message.contains("另一个 clairmap 正在升级这个项目"));
            } else {
                assert_eq!(
                    error.message,
                    format!(
                        "升级锁文件不对，请删掉 {} 再开",
                        PathBuf::from(std::env::var_os(FIRST_OPEN_READY).unwrap()).display()
                    )
                );
            }
            return;
        }
        "queue" | "held-open" | "timeout" | "cancel" => PausePoint::SearchFenceWaiting,
        "exclusive" => PausePoint::SearchFenceExclusive,
        "acquired" => PausePoint::SearchFenceAcquired,
        "late" => PausePoint::BeforeInitialOpenWait,
        "between" => PausePoint::BetweenSteps,
        _ => panic!("不认识的子进程模式 {mode}"),
    };
    let ready = std::env::var_os(FIRST_OPEN_READY).unwrap();
    let resume = std::env::var_os(FIRST_OPEN_RESUME);
    let should_cancel = mode == "cancel";
    // 先打开全局库，项目开库才开始使用下面的预算。
    let _ = engine.runtime().unwrap();
    let wait_budget = match mode.as_str() {
        "timeout" => Some(Duration::from_secs(2)),
        // SQLite 自己的初次等待结束后，两个入口都要到达文件锁同步点。
        "late" | "queue" => Some(Duration::from_secs(30)),
        // 这个用例故意在同步点等第一条连接做完真实升级。
        "held-open" => Some(FIRST_OPEN_PROCESS_WAIT),
        _ => None,
    };
    let _wait =
        wait_budget.map(|budget| crate::infra::db::OpenWaitScope::until(Instant::now() + budget));
    let result = with_migration_pause(
        point,
        move || {
            fs::write(ready, []).unwrap();
            if let Some(resume) = resume {
                wait_for_signal(Path::new(&resume));
            }
            if should_cancel {
                cancel.store(true, Ordering::Relaxed);
            }
        },
        run,
    );
    match mode.as_str() {
        "timeout" | "cancel" => {
            let error = result.unwrap_err();
            assert_eq!(error.code, ErrorCode::Conflict, "{error:?}");
            assert_eq!(error.advice.as_ref().unwrap().code, DB_UPGRADE_WAIT);
            let expected = if should_cancel {
                "已取消等待"
            } else {
                "另一个 clairmap 正在升级这个项目，等它做完再开"
            };
            assert!(error.message.contains(expected), "{error:?}");
        }
        _ => {
            result.unwrap();
        }
    }
}

/// 两个进程同时头一次打开旧的全局库：都成功，步骤只做一遍，留得下升级前的那份备份。
#[test]
fn nfr_006_two_processes_can_open_an_old_global_database_at_once() {
    if let Some(root) = std::env::var_os(FIRST_OPEN_ROOT) {
        test_upgrade_child(PathBuf::from(root));
        return;
    }
    let data = Old::at("first_commit", None).copy();
    let old_file = fs::read(data.global_file()).unwrap();
    for child in [
        first_open_child(&data, Via::Cli, "normal", None, None),
        first_open_child(&data, Via::Cli, "normal", None, None),
    ] {
        child.assert_succeeded();
    }
    // 完整的备份恰好一份，就是升级前的那个文件；后到的进程至多另留一份标着半成品的。
    let start = FREEZE_POINTS
        .iter()
        .find(|point| point.name == "first_commit")
        .unwrap()
        .global;
    let found = data.global_backups();
    let (partial, whole): (Vec<_>, Vec<_>) =
        found.iter().partition(|name| name.contains("-partial."));
    assert_eq!(whole.len(), 1, "{found:?}");
    assert!(partial.len() <= 1, "{found:?}");
    assert!(whole[0].contains(&format!(".v{}.pre", version_text(start))));
    let backup = data.env.data_dir().join("backups").join(whole[0]);
    assert!(fs::read(backup).unwrap() == old_file, "逐字节是升级前的库");
    let (_, _, global) = data.env.open_parts();
    let steps = migrations(&global);
    let distinct: BTreeSet<_> = steps.iter().map(|step| (&step.0, step.2)).collect();
    assert_eq!(steps.len(), distinct.len(), "每一步只做一遍：{steps:?}");
    assert!(matches!(
        verify_chain(&global).unwrap(),
        ChainVerdict::Intact { .. }
    ));
}

#[test]
fn nfr_006_two_old_project_openers_queue_before_the_exclusive_connection() {
    let data = Old::at("m2_llm_adaptation", None).copy();
    drop(data.env.open_parts());
    let old_file = fs::read(data.project_file()).unwrap();
    let queue = hold_upgrade_lock(&data);
    let ready = [
        data.env.root().join("first-queued"),
        data.env.root().join("second-queued"),
    ];
    let children = [
        first_open_child(&data, Via::Gui, "queue", Some(&ready[0]), None),
        first_open_child(&data, Via::Cli, "queue", Some(&ready[1]), None),
    ];
    // 让两边都读到旧版本并排队，再让其中一个真正做升级。
    for signal in &ready {
        wait_for_signal(signal);
    }
    assert_eq!(fs::read(data.project_file()).unwrap(), old_file);
    drop(queue);
    for child in children {
        child.assert_succeeded();
    }
    let backups = data.backups(&data.project);
    assert_eq!(backups.len(), 1, "{backups:?}");
    assert_eq!(
        fs::read(data.dir(&data.project).join("backups").join(&backups[0])).unwrap(),
        old_file
    );
    let kind = DbKind::Project {
        project_id: data.project.clone(),
    };
    let db = data.read_only();
    assert!(
        db.migration_status(&crate::modules::project_db_modules(&kind))
            .unwrap()
            .is_clean()
    );
}

#[test]
fn nfr_006_opening_a_current_project_compiles_the_usual_statements() {
    use crate::infra::db::authorizer::{compiled_queries, compiled_transactions};

    let data = Old::at("first_commit", None).copy();
    drop(data.open_at(&data.project, latest()));
    let (queries, transactions) = (compiled_queries(), compiled_transactions());
    data.run("project.stats").unwrap();
    assert_eq!(
        (
            compiled_queries() - queries,
            compiled_transactions() - transactions
        ),
        (39, 24),
        "普通开库编译的查询和事务语句数应与主线相同"
    );
}

/// Windows 的手工检查项，也可在其他平台运行。SQLite 文件锁在 1 GiB 附近，项目必须超过它。
#[test]
#[ignore = "手工验证大库独占升级，至少需要 4 GiB 可用空间"]
fn nfr_006_exclusive_upgrade_over_one_gibibyte_has_a_whole_backup() {
    let frozen = FREEZE_POINTS
        .iter()
        .find(|point| point.name == "first_commit")
        .unwrap();
    let data = Old::at(frozen.name, None).copy();
    let db = data.open_at(&data.project, frozen.project);
    for part in 0..20 {
        db.tamper_for_tests(&format!(
            "INSERT INTO sys_meta(key,value) VALUES ('backup_padding_{part}', printf('%.*c', 64000000, 'x'));
             PRAGMA wal_checkpoint(TRUNCATE);"
        ))
        .unwrap();
    }
    drop(db);
    let original = data.env.root().join("before.db");
    let path = data.project_file();
    assert!(fs::metadata(&path).unwrap().len() > 1 << 30);
    fs::copy(&path, &original).unwrap();

    data.run("project.stats").unwrap();
    let backups = data.backups(&data.project);
    assert_eq!(backups.len(), 1, "{backups:?}");
    let backup = data.dir(&data.project).join("backups").join(&backups[0]);
    assert!(crate::infra::db::migrate::same_content(&original, &backup).unwrap());
}

#[test]
fn nfr_006_upgrade_queue_deadline_and_cancel_leave_the_project_unchanged() {
    let data = Old::at("first_commit", None).copy();
    drop(data.env.open_parts());
    let before = data.files(&data.project_file());
    let lock = hold_upgrade_lock(&data);
    for mode in ["timeout", "cancel"] {
        let ready = data.env.root().join(mode);
        let child = first_open_child(&data, Via::Gui, mode, Some(&ready), None);
        child.assert_succeeded();
        assert!(ready.exists());
        assert_eq!(data.files(&data.project_file()), before);
        assert!(data.no_backup_files(&data.dir(&data.project)));
    }
    drop(lock);
    data.run("project.stats").unwrap();
}

#[test]
fn nfr_006_queued_upgrade_rechecks_while_the_first_opener_remains_connected() {
    let data = Old::at("m2_llm_adaptation", None).copy();
    drop(data.env.open_parts());
    let lock = hold_upgrade_lock(&data);
    let ready = data.env.root().join("queued");
    let resume = data.env.root().join("resume");
    let waiter = first_open_child(&data, Via::Gui, "held-open", Some(&ready), Some(&resume));
    wait_for_signal(&ready);
    drop(lock);
    let first = data.open_at(&data.project, latest());
    fs::write(resume, []).unwrap();
    waiter.assert_succeeded();
    assert_eq!(data.backups(&data.project).len(), 1);
    drop(first);
}

#[test]
fn nfr_006_late_open_waits_for_exclusive_upgrade_or_recovers_after_owner_dies() {
    let source = Old::at("m2_llm_adaptation", None);
    for (holder_mode, waiter_mode, via, kill) in [
        ("exclusive", "late", Via::Cli, false),
        ("exclusive", "late", Via::Gui, true),
        ("acquired", "queue", Via::Gui, true),
    ] {
        let data = source.copy();
        drop(data.env.open_parts());
        let before = fs::read(data.project_file()).unwrap();
        let root = data.env.root();
        let holding = root.join("holding");
        let release = root.join("release");
        let late = root.join("late");
        let holder = first_open_child(&data, Via::Gui, holder_mode, Some(&holding), Some(&release));
        wait_for_signal(&holding);
        let waiter = first_open_child(&data, via, waiter_mode, Some(&late), None);
        wait_for_signal(&late);
        if kill {
            holder.kill();
        } else {
            fs::write(release, []).unwrap();
            holder.assert_succeeded();
        }
        waiter.assert_succeeded();
        let found = data.backups(&data.project);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(
            fs::read(data.dir(&data.project).join("backups").join(&found[0])).unwrap(),
            before
        );
    }
}

#[test]
fn nfr_006_desktop_late_open_uses_the_default_deadline() {
    let data = Old::at("m2_llm_adaptation", None).copy();
    drop(data.env.open_parts());
    let ready = data.env.root().join("exclusive");
    let release = data.env.root().join("release");
    let holder = first_open_child(&data, Via::Gui, "exclusive", Some(&ready), Some(&release));
    wait_for_signal(&ready);
    first_open_child(&data, Via::Gui, "late-default", None, None).assert_succeeded();
    fs::write(release, []).unwrap();
    holder.assert_succeeded();
    data.run_on(
        &data.env.engine().with_via(Via::Gui),
        "project.stats",
        json!({}),
    )
    .unwrap();
}

#[test]
fn nfr_006_special_upgrade_lock_files_are_rejected() {
    let data = Old::at("m2_llm_adaptation", None).copy();
    drop(data.env.open_parts());
    let path = lock_path(&data.project_file());
    let rejected =
        || first_open_child(&data, Via::Gui, "invalid-lock", Some(&path), None).assert_succeeded();
    fs::create_dir(&path).unwrap();
    rejected();
    fs::remove_dir(&path).unwrap();

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(data.project_file(), &path).unwrap();
        rejected();
        fs::remove_file(&path).unwrap();

        assert!(
            Command::new("mkfifo")
                .arg(&path)
                .status()
                .unwrap()
                .success()
        );
        rejected();
        fs::remove_file(path).unwrap();
    }
    data.run("project.stats").unwrap();
}

#[test]
fn nfr_006_project_commands_preserve_upgrade_lock_errors() {
    use crate::infra::db::upgrade_lock::TEST_LOCK_OPEN_ERROR;
    use std::io;

    let data = Old::at("m2_llm_adaptation", None).copy();
    drop(data.env.open_parts());
    let engine = data.env.engine();
    let _ = engine.runtime().unwrap();
    let original = data.files(&data.project_file());
    let sample = data.env.root().join("test.txt");
    fs::write(&sample, "测试样本").unwrap();
    let entity = "ent_0123456789abcdef0123456789abcdef";
    let other = "ent_123456789abcdef0123456789abcdef0";
    let mention = "men_0123456789abcdef0123456789abcdef";
    for (command, params) in [
        ("entity.confirm", json!({"id": entity})),
        ("entity.reject", json!({"id": entity})),
        ("entity.merge", json!({"a": entity, "b": other})),
        ("entity.split", json!({"id": entity, "mention": [mention]})),
        (
            "finding.decide",
            json!({"id": ["fnd_0123456789abcdef0123456789abcdef"], "as": "fixed", "reason": "rotated"}),
        ),
        ("note.add", json!({"text": "测试样本"})),
        ("import", json!({"paths": [sample]})),
        ("graph.summary", json!({})),
        ("pipeline.run", json!({})),
        ("search.index-run", json!({})),
    ] {
        for kind in [
            io::ErrorKind::PermissionDenied,
            io::ErrorKind::StorageFull,
            io::ErrorKind::Unsupported,
        ] {
            TEST_LOCK_OPEN_ERROR.set(Some(kind));
            let error = data.run_on(&engine, command, params.clone()).unwrap_err();
            assert_eq!(error.code, ErrorCode::Internal, "{command}：{error:?}");
            assert!(
                error.message.contains("项目升级锁读写失败"),
                "{command}：{error:?}"
            );
            assert!(
                error.message.contains(&io::Error::from(kind).to_string()),
                "{command}：{error:?}"
            );
            assert!(error.hint.is_some(), "{command}：{error:?}");
        }

        let gate = hold_upgrade_lock(&data);
        let _wait =
            crate::infra::db::OpenWaitScope::until(Instant::now() + Duration::from_millis(200));
        let error = data.run_on(&engine, command, params).unwrap_err();
        assert_eq!(error.code, ErrorCode::Conflict, "{command}：{error:?}");
        assert!(
            error.message.contains("另一个 clairmap 正在升级这个项目"),
            "{command}：{error:?}"
        );
        assert_eq!(error.advice.unwrap().code, DB_UPGRADE_WAIT, "{command}");
        drop(gate);
    }
    assert_eq!(data.files(&data.project_file()), original);
}

#[test]
fn nfr_006_search_reports_the_upgrade_lock_storage_error() {
    use crate::infra::db::upgrade_lock::TEST_LOCK_OPEN_ERROR;
    use std::io;

    let data = Old::at("first_commit", None).copy();
    drop(data.env.open_parts());
    let before = data.files(&data.project_file());
    for kind in [
        io::ErrorKind::PermissionDenied,
        io::ErrorKind::StorageFull,
        io::ErrorKind::Unsupported,
    ] {
        TEST_LOCK_OPEN_ERROR.set(Some(kind));
        let error = data.run("search.index-run").unwrap_err();
        assert_eq!(error.code, ErrorCode::Internal, "{error:?}");
        assert!(error.message.contains("项目升级锁读写失败"), "{error:?}");
        assert!(
            error.message.contains(&io::Error::from(kind).to_string()),
            "{error:?}"
        );
        let hint = error.hint.as_deref().unwrap();
        for word in ["权限", "空间", "文件系统"] {
            assert!(hint.contains(word), "{error:?}");
        }
        assert_eq!(data.files(&data.project_file()), before);
    }
    data.run("search.index-run").unwrap();
}

#[test]
fn nfr_006_resuming_after_a_kill_reports_backup_failure_without_promising_rollback() {
    let data = Old::at("first_commit", None).copy();
    drop(data.env.open_parts());
    let root = data.env.root();
    let ready = root.join("step-committed");
    let resume = root.join("resume");
    let holder = first_open_child(&data, Via::Gui, "between", Some(&ready), Some(&resume));
    wait_for_signal(&ready);
    holder.kill();

    let dir = data.dir(&data.project);
    let saved = dir.join("backups-saved");
    fs::rename(dir.join("backups"), &saved).unwrap();
    let restore = block_backup(&dir, "目录");
    let before = data.files(&data.project_file());
    let error = data.run("project.stats").unwrap_err();
    let advice = error.advice.unwrap();
    assert_eq!(advice.code, DB_BACKUP_FAILED);
    assert!(advice.message.contains("本次没有改动"));
    assert!(advice.message.contains("再用新版程序继续升级"));
    assert_eq!(advice.params.get("resuming"), Some(&json!(true)));
    assert!(!advice.message.contains("旧版程序照常能用"));
    assert_eq!(data.files(&data.project_file()), before);
    restore();
    fs::rename(saved, dir.join("backups")).unwrap();
    data.run("project.stats").unwrap();
}

/// 前提做不出来：这个账号不受权限限制。检查机器上算没过，跳过了就等于没测；别处打印一行。
fn skip(why: &str) {
    assert!(
        std::env::var_os("CI").is_none(),
        "检查机器上不许跳过：{why}"
    );
    println!("跳过：{why}");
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
        return skip("这个账号不受目录权限限制");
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

/// 说的是读写不了，写明原因和怎么办，不说库坏了。
fn assert_unreadable(result: Result<CommandReply, CommandError>, reason: &str, name: &str) {
    let error = result
        .err()
        .unwrap_or_else(|| panic!("{name} 读不了库，不能照常答"));
    assert_eq!(error.code, ErrorCode::Internal, "{name}：{error:?}");
    let said = format!("{} {}", error.message, error.hint.unwrap_or_default());
    assert!(
        said.contains(reason) && said.contains("检查") && !said.contains("完整性"),
        "{name}：{said}"
    );
}

/// 日志文件建不出来，每条只读命令都说读写不了，不说库坏了；换成一份真的读不出来的库，每条都报完整性失败。
/// 日志的位置用同名的文件夹占住，不靠文件权限，哪个账号、哪个系统上都一样。
#[test]
fn nfr_006_every_read_only_command_tells_an_unusable_log_from_damage() {
    let source = Old::half_published();
    let log_blocked = |file: fn(&Data) -> PathBuf| {
        let data = source.copy();
        let log = PathBuf::from(format!("{}-wal", file(&data).display()));
        let _ = fs::remove_file(&log);
        fs::create_dir(&log).unwrap();
        data
    };
    let project_log = log_blocked(Data::project_file);
    let global_log = log_blocked(Data::global_file);
    let damaged = source.copy();
    let mut bytes = fs::read(damaged.project_file()).unwrap();
    bytes[..64].fill(0x5a);
    fs::write(damaged.project_file(), bytes).unwrap();

    let commands = every_read_only_command()
        .into_iter()
        .filter_map(|(name, how)| match how {
            FirstRead::Upgrades(params) => Some((name, params)),
            _ => None,
        })
        .chain([("log.query", json!({}))]);
    let mut count = 0;
    for (name, params) in commands {
        for data in [&project_log, &global_log] {
            let result = data.run_on(&data.env.engine(), name, params.clone());
            assert_unreadable(result, "无法打开", name);
        }
        let error = damaged
            .run_on(&damaged.env.engine(), name, params)
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::Integrity, "{name}：{error:?}");
        assert!(error.message.contains("完整性"), "{name}：{error:?}");
        count += 1;
    }
    assert!(count > FIRST_READS.len(), "只跑了 {count} 条");

    // 库的位置也被文件夹占着：打不开，不是空库。
    let folder = source.copy();
    fs::remove_file(folder.project_file()).unwrap();
    fs::create_dir(folder.project_file()).unwrap();
    for name in ["project.stats", "pipeline.status"] {
        assert_unreadable(folder.run(name), "没有被判定为损坏", name);
    }

    let global = |name| global_log.env.engine().run_command(name, json!({}));
    for name in ["log.verify", "project.list"] {
        assert_unreadable(global(name), "无法打开", name);
    }
    for (data, issue) in [(&project_log, "cannot_open"), (&damaged, "integrity")] {
        let report = data
            .env
            .engine()
            .run_command("log.verify", json!({}))
            .unwrap();
        let chains = report.data["chains"].as_array().unwrap();
        let scope = format!("project:{}", data.project);
        let chain = chains.iter().find(|chain| chain["scope"] == scope).unwrap();
        assert_eq!(chain["issue"], issue, "{chain}");
        let found = data.env.engine().doctor().unwrap().findings;
        assert_eq!(
            found.iter().any(|finding| {
                finding.code == crate::doctor::codes::PROJECT_DB_INTEGRITY
                    && finding.message.contains(&data.project)
            }),
            issue == "integrity",
            "自检：{found:?}"
        );
    }
}

/// 库文件只读：旧库升级不了，说没有写入权限，没有留备份，库一个字节不动；照提示改回可写就能用。项目库与全局库一样。
#[test]
fn nfr_006_a_read_only_database_file_is_not_called_damage() {
    for (what, source, file, names) in [
        (
            "项目库",
            Old::half_published(),
            Data::project_file as fn(&Data) -> PathBuf,
            &[
                "pipeline.status",
                "pipeline.run",
                "entity.list",
                "finding.list",
                "project.stats",
            ][..],
        ),
        (
            "全局库",
            Old::at("first_commit", None),
            Data::global_file,
            &["pipeline.status", "doc.list"],
        ),
    ] {
        for name in names {
            let data = source.copy();
            let file = file(&data);
            let writable = fs::metadata(&file).unwrap().permissions();
            let mut read_only = writable.clone();
            read_only.set_readonly(true);
            fs::set_permissions(&file, read_only).unwrap();
            if fs::OpenOptions::new().write(true).open(&file).is_ok() {
                fs::set_permissions(&file, writable).unwrap();
                return skip("这个账号不受文件权限限制");
            }
            let before = fs::read(&file).unwrap();
            let result = data.run(name);
            // Linux 上日志与共享内存文件的权限跟着库文件走：库只读时建出来的也只读，照提示一起改回来。
            for suffix in ["", "-wal", "-shm"] {
                let path = format!("{}{suffix}", file.display());
                if fs::exists(&path).unwrap() {
                    fs::set_permissions(&path, writable.clone()).unwrap();
                }
            }
            assert_unreadable(result, "没有写入权限", &format!("{what}只读，{name}"));
            assert!(fs::read(&file).unwrap() == before, "{what}：{name} 改了库");
            assert!(
                data.no_backup_files(file.parent().unwrap()),
                "{what}：{name}"
            );
            data.run(name)
                .unwrap_or_else(|error| panic!("{what}改回可写，{name}：{error:?}"));
        }
    }
}

fn assert_newer(result: Result<CommandReply, CommandError>, what: &str, name: &str) {
    let error = result
        .err()
        .unwrap_or_else(|| panic!("{what}：{name} 不能照常答"));
    assert_eq!(error.code, ErrorCode::Conflict, "{name}：{error:?}");
    assert!(
        error.message.starts_with(what) && error.message.contains("升级程序"),
        "{name}：{error:?}"
    );
    assert_eq!(error.advice.unwrap().code, DB_NEWER, "{name}");
}

/// 库比程序新：请用户升级程序，不叫他去升级项目库，库不动。项目库与全局库一样。
#[test]
fn nfr_006_a_newer_database_asks_for_a_newer_program() {
    let names = [
        "pipeline.status",
        "pipeline.run",
        "finding.list",
        "entity.list",
        "search.text",
        "project.stats",
        "doc.list",
    ];
    let source = Old::half_published();
    let params = |name| match name {
        "search.text" => json!({"query": "报告"}),
        _ => json!({}),
    };
    let data = source.copy();
    let db = data.open_at(&data.project, latest());
    db.pretend_newer_for_tests();
    drop(db);
    let before = data.files(&data.project_file());
    for name in names {
        assert_newer(
            data.run_on(&data.env.engine(), name, params(name)),
            "项目库",
            name,
        );
    }
    assert!(data.files(&data.project_file()) == before);

    let data = source.copy();
    let (_, _, global) = data.env.open_parts();
    global.pretend_newer_for_tests();
    drop(global);
    let before = data.files(&data.global_file());
    for name in names {
        assert_newer(
            data.run_on(&data.env.engine(), name, params(name)),
            "全局库",
            name,
        );
    }
    assert!(data.files(&data.global_file()) == before);
}

/// 升级之前就查得出来的坏库：照旧报完整性失败，没有留备份、没写迁移记录与审计，文件原样。
fn assert_reported_as_damaged(data: &Data, what: &str) {
    let before = data.files(&data.project_file());
    for name in [
        "pipeline.status",
        "pipeline.run",
        "finding.list",
        "project.stats",
    ] {
        let error = data.run(name).err();
        let error = error.unwrap_or_else(|| panic!("{what}：{name} 不能当作正常"));
        assert_eq!(
            error.code,
            ErrorCode::Integrity,
            "{what}：{name}：{error:?}"
        );
        if name == "project.stats" {
            assert_eq!(error.advice.unwrap().code, DB_DAMAGED, "{what}：桌面分得清");
        }
    }
    assert!(
        data.files(&data.project_file()) == before,
        "{what}：文件变了"
    );
    assert!(
        data.no_backup_files(&data.dir(&data.project)),
        "{what}：不备份坏库"
    );
}

/// 把项目库里一张表连同它的索引占的头几页改坏。
fn damage(data: &Data, versions: &[(&str, u32)], table: &str) {
    let db = data.open_at(&data.project, versions);
    damage_file(db, &data.project_file(), table);
}

/// 同 [`damage`]。`db` 是开着的那个库，改之前先关掉。
fn damage_file(db: Db, file: &Path, table: &str) {
    let pages = db
        .read(|view| {
            view.query_all(
                &format!(
                    "SELECT rootpage FROM sqlite_schema WHERE tbl_name='{table}' AND rootpage>0"
                ),
                &[],
                |row| row.get_i64(0),
            )
        })
        .unwrap();
    drop(db);
    assert!(!pages.is_empty(), "{table}");
    let mut bytes = fs::read(file).unwrap();
    for page in pages {
        let start = usize::try_from(page - 1).unwrap() * PAGE_SIZE;
        for byte in &mut bytes[start + 64..start + 128] {
            *byte ^= 0x5a;
        }
    }
    fs::write(file, bytes).unwrap();
}

/// 库真的坏了：可以说坏了，也可以只说这一步没做成，不能说成权限、空间的事而没有判定为损坏。
fn assert_not_called_sound(result: &Result<CommandReply, CommandError>, what: &str) {
    let said = match result {
        Ok(reply) => format!("{} {:?}", reply.data, reply.error),
        Err(error) => format!("{error:?}"),
    };
    assert!(!said.contains("没有被判定为损坏"), "{what}：{said}");
}

/// 解不开一页之后，那个连接从此写不了，SQLCipher 报的却是“只读”或“内存不足”。同一个窗口里先碰到坏页、再接着写，
/// 说的还得是库坏了。
#[test]
fn nfr_006_writing_after_a_damaged_page_is_still_called_damage() {
    let source = Old::half_published();
    let upgraded = source.copy();
    drop(upgraded.open_at(&upgraded.project, latest()));

    // 全局库一直开着：配置写进它的审计，模型配置是另一张表。
    let data = upgraded.copy_with_log();
    let (_, _, global) = data.env.open_parts();
    damage_file(global, &data.global_file(), "llm_config");
    let engine = data.env.engine().with_via(Via::Gui);
    let set = |value: &str| {
        let params = json!({"key": "display.mask_secrets", "value": value});
        engine.run_command("config.set", params)
    };
    let add = || {
        engine.run_command(
            "llm.config-add",
            json!({"name": "local-test", "protocol": "openai", "base_url": "http://127.0.0.1:9/v1",
                   "model": "虚构", "kind": "local"}),
        )
    };
    set("true").expect("还没碰到坏的那一页，照常写");
    for _ in 0..3 {
        for (name, result) in [("llm.config-add", add()), ("config.set", set("false"))] {
            assert_not_called_sound(&result, name);
            // 审计事件写不进去的，错误码是内部错误，也要写明是读不出的页。
            let error = result.err().unwrap_or_else(|| panic!("{name} 写不了"));
            assert!(error.message.contains("读不出的页"), "{name}：{error:?}");
        }
    }

    // 项目库每条命令各开各的：碰到坏页之后，随手记照常能写。
    let data = upgraded.copy_with_log();
    damage(&data, latest(), "ext_ruleset");
    let engine = data.env.engine().with_via(Via::Gui);
    let error = data
        .run_on(&engine, "extract.run", json!({"all": true}))
        .unwrap_err();
    assert_eq!(error.code, ErrorCode::Integrity, "{error:?}");
    let note = json!({"text": "虚构的一句", "no_parse": true});
    assert_not_called_sound(&data.run_on(&engine, "note.add", note), "note.add");
}

/// 流水线一段碰到坏页，收尾和后面的段还用那个连接接着写，说的也得是库坏了。各段的表各坏一次。
#[test]
fn nfr_006_a_run_that_meets_a_damaged_page_still_says_so() {
    let source = Old::half_published();
    let upgraded = source.copy();
    // 新进来一份，每一段都有活。
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("new.txt");
    fs::write(&file, "测试样本·虚拟数据").unwrap();
    let import = json!({"paths": [file], "until": "none"});
    upgraded
        .run_on(&upgraded.env.engine(), "import", import)
        .unwrap();
    for (table, name) in [
        ("prs_result", "pipeline.run"),
        ("ext_doc_state", "pipeline.run"),
        ("grf_doc_projection", "pipeline.run"),
        ("rsk_doc_profile", "finding.run"),
        ("sch_block_map", "pipeline.run"),
    ] {
        let data = upgraded.copy_with_log();
        damage(&data, latest(), table);
        let result = data.run(name);
        assert_not_called_sound(&result, &format!("{table} 坏了，{name}"));
        let error = result
            .err()
            .unwrap_or_else(|| panic!("{table} 坏了，{name} 不能当作正常"));
        assert_eq!(error.code, ErrorCode::Integrity, "{table}：{error:?}");
    }
}

/// 自检报得出这个项目的库坏了。桌面一进设置页就自检，不逐页核对。
fn assert_doctor_reports_damage(data: &Data, what: &str) {
    let found = |via| {
        let report = data.env.engine().with_via(via).doctor().unwrap();
        report.findings.iter().any(|finding| {
            finding.code == crate::doctor::codes::PROJECT_DB_INTEGRITY
                && finding.message.contains(&data.project)
        })
    };
    assert!(found(Via::Cli), "{what}：自检要报出来");
    assert!(!found(Via::Gui), "{what}：桌面的自检不逐页核对");
}

#[test]
fn nfr_006_a_damaged_page_is_still_reported() {
    let source = Old::half_published();
    let data = source.copy();
    damage(&data, old(), "grf_doc_projection");
    assert_doctor_reports_damage(&data, "旧库");
    assert_reported_as_damaged(&data, "旧库");
    // 不用升级的库平时不逐页核对：碰到坏的那一处，要报坏，不能答成“没有”。
    let mut wrong = Vec::new();
    let upgraded = source.copy();
    drop(upgraded.open_at(&upgraded.project, latest()));
    for (name, table) in [
        ("pipeline.status", "grf_doc_projection"),
        ("pipeline.run", "grf_doc_projection"),
        ("finding.list", "rsk_finding"),
        ("project.stats", "ing_document"),
        ("doc.list", "ing_document"),
        ("extract.status", "ext_doc_state"),
        ("entity.list", "grf_projection_state"),
        ("qa.list", "qa_conversation"),
    ] {
        let data = upgraded.copy_with_log();
        damage(&data, latest(), table);
        let error = data.run(name).err();
        if error.as_ref().map(|error| error.code) != Some(ErrorCode::Integrity) {
            wrong.push(format!("{name}（{table} 坏了）：{error:?}"));
        }
    }
    let data = upgraded.copy_with_log();
    damage(&data, latest(), "ing_document");
    assert_doctor_reports_damage(&data, "已是当前版本的库");
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// SQLCipher 的缺省页大小，项目库没有另设。
const PAGE_SIZE: usize = 4096;

/// 缺表、缺索引，或版本记录、身份掉了：是库坏了，不能当成新库从头建，也不能照着残缺的记录往上迁移。
#[test]
fn nfr_006_missing_records_or_structure_are_still_reported() {
    let source = Old::half_published();
    let tampered = |versions, sql| {
        let data = source.copy();
        let db = data.open_at(&data.project, versions);
        db.tamper_for_tests(sql).unwrap();
        drop(db);
        data
    };
    for (what, sql) in [
        ("缺索引", "DROP INDEX rsk_finding_evidence_document"),
        ("缺表", "DROP TABLE qa_turn"),
        ("没有版本记录", "DELETE FROM sys_migration"),
        ("没有版本记录的表", "DROP TABLE sys_migration"),
        (
            "掉了一个模块的记录",
            "DELETE FROM sys_migration WHERE module='ing'",
        ),
        (
            "掉了最后一步的记录",
            "DELETE FROM sys_migration WHERE module='grf' AND version=3",
        ),
        ("没有身份", "DELETE FROM sys_meta WHERE key='kind'"),
        ("没有身份的表", "DROP TABLE sys_meta"),
    ] {
        assert_reported_as_damaged(&tampered(old(), sql), what);
    }
    // 不用升级的库平时不核对有没有缺索引，用到它的命令报坏。
    let data = tampered(latest(), "DROP INDEX rsk_doc_profile_rules");
    for name in ["pipeline.status", "pipeline.run"] {
        let error = data.run(name).unwrap_err();
        assert_eq!(error.code, ErrorCode::Integrity, "{name}：{error:?}");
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

/// 旧版本的几种形态：头一条命令走的路不一样的才分开。每一版归进第一个对得上的；每种有一版在每次都跑的这一档。
type Shape = (&'static str, fn(&FreezePoint) -> bool, &'static str);
const SHAPES: &[Shape] = &[
    (
        "全局库的项目登记表不齐",
        |p| version_in(p.global, "prj") < 4,
        "slice_1b",
    ),
    (
        "全局库没有规则的表",
        |p| version_in(p.global, "ext") == 0,
        "slice_7",
    ),
    (
        "全局库没有模型的表",
        |p| version_in(p.global, "llm") == 0,
        "slice_8",
    ),
    (
        "全局库的模型表旧",
        |p| version_in(p.global, "llm") < 3,
        "slice_10b_lifecycle",
    ),
    (
        "项目库没有风险的表",
        |p| version_in(p.project, "rsk") == 0,
        "pipeline_current",
    ),
    (
        "风险停在第一步",
        |p| version_in(p.project, "rsk") == 1,
        "graph_xref",
    ),
    (
        "风险升到一半",
        |p| version_in(p.project, "rsk") < version_in(latest(), "rsk"),
        "risk_2",
    ),
    (
        "项目库没有读法号",
        |p| version_in(p.project, "prs") < version_in(latest(), "prs"),
        "counted_values",
    ),
    (
        "项目库没有实体或关系分页索引",
        |p| {
            version_in(p.project, "ers") < version_in(latest(), "ers")
                || version_in(p.project, "grf") < version_in(latest(), "grf")
        },
        "reading_revision",
    ),
    (
        "项目库没有提及计数索引",
        |p| version_in(p.project, "ext") < version_in(MENTION_STATUS_COUNTS_PROJECT, "ext"),
        "reading_revision_entity_page_keys",
    ),
    (
        "最新一版，不用升级",
        |p| p.project == latest(),
        "mention_status_counts",
    ),
];

fn shape_of(point: &FreezePoint) -> &'static str {
    SHAPES
        .iter()
        .find(|(_, matches, _)| matches(point))
        .unwrap_or_else(|| panic!("{} 不属于任何一种形态：在 SHAPES 里补一种", point.name))
        .0
}

#[test]
fn nfr_006_every_frozen_version_has_a_shape_with_a_representative() {
    for point in FREEZE_POINTS {
        shape_of(point);
    }
    for (shape, _, representative) in SHAPES {
        let point = FREEZE_POINTS
            .iter()
            .find(|point| point.name == *representative)
            .unwrap();
        assert_eq!(shape_of(point), *shape, "{representative} 代表不了它");
    }
}

const ENTRANCES: [&str; 3] = ["pipeline.status", "finding.list", "entity.list"];

/// 每种形态取一版。三个只读入口各自打开全局库，最旧的那版三个都跑，其余轮着来。
#[test]
fn nfr_006_the_first_command_works_from_older_versions() {
    for (index, (_, _, representative)) in SHAPES.iter().enumerate() {
        match index {
            0 => assert_works_from(representative, &ENTRANCES),
            _ => assert_works_from(representative, &[ENTRANCES[index % 3]]),
        }
    }
    assert_works_from("reading_revision_entity_page_keys", &["extract.status"]);
}

#[test]
fn slow_ci_nfr_006_the_first_command_works_from_every_frozen_version() {
    for (index, point) in FREEZE_POINTS.iter().enumerate() {
        assert_works_from(point.name, &[ENTRANCES[index % 3]]);
    }
}
