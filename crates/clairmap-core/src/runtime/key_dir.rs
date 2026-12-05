//! 密钥目录与数据目录的关系（PLT-007、SEC-002；ADR-0026 第 3、5 条）。
//!
//! - **重合只警告、不拒绝**：密钥目录与数据目录相同、或其中一个在另一个之内时，`init` 照常完成并提示一次风险，`doctor` 持续警告。
//!   这时数据目录里程序自己建的条目（生命周期锁、`config.toml`、`client.json`、`global.db`、`projects`、`backups`、临时文件……）
//!   同时也在密钥目录里：创建主密钥时它们不算“无关文件”（见 [`KeyDirScope::is_data_entry`]），读取与检查密钥目录权限时
//!   它们也不按密钥的要求（只有当前用户、0600）检查，否则数据库按各自方式创建的文件会让下一次 `init` 以“权限不对”失败。
//!   不认识的条目照常拒绝：`--key-dir` 误指到普通目录时，收紧权限不得改动无关文件。
//! - **`init` 修复已有密钥目录的权限**：已存在的 `master.key` 权限不对（常见于把备份的 `master.key` “移动”进密钥目录，
//!   文件带着原来的授权），`init` 只收紧、绝不放宽，再重新检查（[`repair`]）。
//! - 提示文字：重合与权限被收紧时给用户的一次性提示。

use std::ffi::OsStr;
use std::fs;
use std::path::Path;

use clairmap_platform::location::{Overlap, normalize, overlap};
use clairmap_platform::{Probes, analyze_locations, code};

use super::{GLOBAL_DB_FILE, INIT_PENDING_FILE, KeyError, MasterKey};
use crate::config::CONFIG_FILE;
use crate::infra::crypto::keystore::{
    CLIENT_RECORD_FILE, create_master_key_tolerating, load_master_key_scoped,
    repair_key_dir_permissions,
};
use crate::infra::db::default_backup_dir;
use crate::modules::project::{LIFECYCLE_LOCK_FILE, PROJECTS_DIR};
use crate::paths::Locations;

/// 数据目录里本程序自己创建的固定名字的条目（`global.db` 的 `-wal`、`-shm` 等辅助文件与各种临时文件见 [`is_own_data_entry`]）。
const OWN_DATA_ENTRIES: &[&str] = &[
    LIFECYCLE_LOCK_FILE,
    INIT_PENDING_FILE,
    CONFIG_FILE,
    CLIENT_RECORD_FILE,
    GLOBAL_DB_FILE,
    PROJECTS_DIR,
    // crypto.md 第 5 节的布局里规划的目录。
    "rules",
    "plugins",
];

/// 目录项的名字是否是本程序自己会在数据目录里创建的：固定名字的文件与目录、`global.db` 的 `-wal`、`-shm`、`-journal`
/// 与长操作锁（`global.db.op-<ID>.lock`）、备份目录、原子写入留下的临时文件（`config.toml` 与密钥文件的 `.….tmp`）。
pub(crate) fn is_own_data_entry(name: &OsStr) -> bool {
    let Some(name) = name.to_str() else {
        return false;
    };
    if OWN_DATA_ENTRIES.contains(&name) {
        return true;
    }
    if default_backup_dir(Path::new(GLOBAL_DB_FILE)).file_name() == Some(OsStr::new(name)) {
        return true;
    }
    if let Some(rest) = name.strip_prefix(GLOBAL_DB_FILE) {
        return rest.starts_with('-') || rest.starts_with(".op-");
    }
    name.starts_with('.') && name.ends_with(".tmp")
}

/// 密钥目录与数据目录的关系，以及据此对密钥目录里的条目做的判断。
pub(crate) struct KeyDirScope<'a> {
    key_dir: &'a Path,
    data_dir: &'a Path,
    overlap: Option<Overlap>,
}

impl<'a> KeyDirScope<'a> {
    pub(crate) fn new(locations: &'a Locations) -> Self {
        Self::of(&locations.key_dir.path, &locations.data_dir.path)
    }

    pub(crate) fn of(key_dir: &'a Path, data_dir: &'a Path) -> Self {
        Self {
            key_dir,
            data_dir,
            overlap: overlap(key_dir, data_dir),
        }
    }

    /// 密钥目录里这个条目（完整路径）是否属于数据目录：
    /// - 两个目录相同：密钥目录的直接子项里，名字是本程序自己在数据目录里创建的；
    /// - 数据目录在密钥目录之内：通往数据目录的那一串目录（其中只有这一条路）与数据目录本身；
    /// - 其余情形（分离，或密钥目录在数据目录之内）：没有条目属于数据目录。
    pub(crate) fn is_data_entry(&self, entry: &Path) -> bool {
        match self.overlap {
            Some(Overlap::Same) => {
                entry.parent() == Some(self.key_dir)
                    && entry.file_name().is_some_and(is_own_data_entry)
            }
            Some(Overlap::SecondInsideFirst) => self.leads_to_data_dir(entry),
            Some(Overlap::FirstInsideSecond) | None => false,
        }
    }

    /// 条目就是数据目录，或是通往它的目录（里面除了这条路以外什么都没有）。
    fn leads_to_data_dir(&self, entry: &Path) -> bool {
        let data = normalize(self.data_dir);
        let here = normalize(entry);
        if here == data {
            return true;
        }
        if !data.starts_with(&here) {
            return false;
        }
        let Ok(children) = fs::read_dir(entry) else {
            return false;
        };
        let mut any = false;
        for child in children {
            let Ok(child) = child else {
                return false;
            };
            if !self.leads_to_data_dir(&child.path()) {
                return false;
            }
            any = true;
        }
        any
    }
}

/// 读取主密钥：权限检查跳过属于数据目录的条目（重合时）。
pub(super) fn load_master(locations: &Locations) -> Result<MasterKey, KeyError> {
    let scope = KeyDirScope::new(locations);
    load_master_key_scoped(&locations.key_dir.path, &|entry| scope.is_data_entry(entry))
        .map(|(master, _)| master)
}

/// 创建主密钥：属于数据目录的条目（重合时）不算“无关文件”。同时交回密钥目录所在位置的判定（不能限制访问时据此提醒）。
pub(super) fn create_master(
    locations: &Locations,
) -> Result<(MasterKey, clairmap_platform::AccessControl), KeyError> {
    let scope = KeyDirScope::new(locations);
    create_master_key_tolerating(&locations.key_dir.path, &|entry| scope.is_data_entry(entry))
}

/// `init` 对已有密钥目录的权限修复：只收紧、绝不放宽。返回是否做了修复（细节见 `repair_key_dir_permissions`）。
pub(super) fn repair(locations: &Locations) -> Result<bool, KeyError> {
    let scope = KeyDirScope::new(locations);
    repair_key_dir_permissions(&locations.key_dir.path, &|entry| scope.is_data_entry(entry))
}

/// 两个目录重合或互相包含时的一次性警告；分离时为 `None`。文字取自 `doctor` 用的同一份位置分析。
pub(super) fn overlap_notice(locations: &Locations) -> Option<String> {
    let found = analyze_locations(
        &locations.key_dir.path,
        &locations.data_dir.path,
        // 只要重合判断，不查云同步（那是 doctor 的事）。
        &Probes {
            env: &|_| None,
            cloud_api: &|_| None,
        },
    );
    let finding = found.iter().find(|finding| {
        [
            code::KEY_DIR_SAME_AS_DATA_DIR,
            code::KEY_DIR_IN_DATA_DIR,
            code::DATA_DIR_IN_KEY_DIR,
        ]
        .contains(&finding.code)
    })?;
    let fix = finding
        .fix
        .as_deref()
        .map(|fix| format!("建议：{fix}。"))
        .unwrap_or_default();
    Some(format!(
        "警告：{}（密钥目录 {}，数据目录 {}）。{fix}clairmap doctor 会持续提示这一点。",
        finding.message,
        locations.key_dir.path.display(),
        locations.data_dir.path.display(),
    ))
}

/// 权限被收紧后的一次性提示：说明做了什么、动了哪里、没有放宽任何东西。
pub(super) fn repaired_notice(locations: &Locations) -> String {
    format!(
        "已收紧密钥目录 {} 及其中文件的访问权限，现在只有当前用户可以访问（只收紧，没有放宽任何权限）。\
         常见原因是把备份的 master.key 复制或移动进了这个目录，文件带着原来的授权。",
        locations.key_dir.path.display()
    )
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::fs;
    use std::path::Path;

    use clairmap_contracts::audit::Via;
    use clairmap_contracts::cli::ErrorCode;
    use clairmap_contracts::system::{InitReport, InitStatus, InitStep, PathSource};
    use clairmap_platform::{Severity, check_private_dir};
    use tempfile::TempDir;

    use crate::commands::CommandError;
    use crate::infra::crypto::keystore::KeyError;
    use crate::paths::{Locations, ResolvedDir};
    use crate::runtime::test_support::{
        Env, is_tolerated_owner_warning, loosen_permissions, std_fs_owner_is_current_user,
    };
    use crate::runtime::{RuntimeError, open, open_for_init};

    fn locations(key_dir: &Path, data_dir: &Path) -> Locations {
        let resolved = |path: &Path| ResolvedDir {
            path: path.to_path_buf(),
            source: PathSource::Argument,
        };
        Locations {
            key_dir: resolved(key_dir),
            data_dir: resolved(data_dir),
        }
    }

    fn names(dir: &Path) -> BTreeSet<String> {
        fs::read_dir(dir)
            .expect("列目录")
            .map(|entry| {
                entry
                    .expect("目录项")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect()
    }

    fn status_of(report: &InitReport, step: InitStep) -> InitStatus {
        report
            .steps
            .iter()
            .find(|result| result.step == step)
            .map(|result| result.status)
            .expect("步骤存在")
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

    /// 用户手工建的普通密钥目录，里面放着备份的 `master.key`：目录与文件带着默认（继承来的）权限，不符合密钥目录的要求。
    fn ordinary_dir_with_backup(dir: &Path, backup: &[u8]) {
        fs::create_dir_all(dir).expect("建目录");
        fs::write(dir.join("master.key"), backup).expect("放入备份");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(dir, fs::Permissions::from_mode(0o755)).expect("目录权限");
            fs::set_permissions(dir.join("master.key"), fs::Permissions::from_mode(0o644))
                .expect("文件权限");
        }
    }

    fn assert_no_one_else_has_access(path: &Path) {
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

    // REQ: SEC-002
    #[test]
    fn sec_002_init_tightens_loosened_key_dir_permissions_and_never_widens_them() {
        let env = Env::new();
        drop(env.init());
        let master_before = env.master_key_bytes();
        let expected_code = loosen_permissions(&env.master_key_path());

        // 普通命令只报错；错误里的修复建议指向 clairmap init，并给出真实路径的手动命令（没有占位符）。
        let error = env.open().expect_err("权限被放宽，读取被拒绝");
        match &error {
            RuntimeError::Key(KeyError::Permission { codes, fix, .. }) => {
                assert!(codes.contains(&expected_code), "{codes:?}");
                let fix = fix.as_deref().expect("有修复建议");
                assert!(fix.contains("clairmap init"), "{fix}");
                assert!(
                    fix.contains(&env.key_dir().display().to_string()),
                    "命令里是真实路径：{fix}"
                );
                assert!(!fix.contains("<路径>"), "{fix}");
            }
            other => panic!("预期权限错误，实际是 {other}"),
        }
        assert_eq!(env.master_key_bytes(), master_before, "拒绝时不改动文件");

        // init：只收紧、绝不放宽，成功后读取通过，报告里体现这一步，提示说明做了什么。
        let (runtime, notices) = open_for_init(&env.locations(), Via::Cli).expect("init 修复权限");
        let report = runtime.report();
        assert_eq!(
            status_of(&report, InitStep::MasterKey),
            InitStatus::Repaired
        );
        for step in [
            InitStep::DataDir,
            InitStep::ClientRecord,
            InitStep::GlobalDatabase,
            InitStep::DefaultProject,
        ] {
            assert_eq!(status_of(&report, step), InitStatus::Existing, "{step:?}");
        }
        assert!(report.changed);
        assert_eq!(notices.len(), 1, "{notices:?}");
        assert!(
            notices[0].contains("收紧")
                && notices[0].contains(&env.key_dir().display().to_string()),
            "{notices:?}"
        );
        drop(runtime);

        let check = check_private_dir(&env.key_dir()).expect("检查");
        assert!(check.findings.is_empty(), "{:?}", check.findings);
        assert_no_one_else_has_access(&env.key_dir());
        assert_no_one_else_has_access(&env.master_key_path());
        assert_eq!(env.master_key_bytes(), master_before, "内容原样");
        env.open().expect("修复后普通命令能读取");

        // 已经没有问题：再运行 init 什么都不做。
        let (again, notices) = open_for_init(&env.locations(), Via::Cli).expect("再次 init");
        assert!(notices.is_empty(), "{notices:?}");
        assert!(!again.report().changed);
        assert_eq!(
            status_of(&again.report(), InitStep::MasterKey),
            InitStatus::Existing
        );
    }

    // REQ: SEC-002
    #[test]
    fn sec_002_init_adopts_a_backup_master_key_placed_in_an_ordinary_directory() {
        // 换机恢复：数据目录是复制过来的，密钥目录是用户手工建的普通目录，备份的 master.key 复制进去。
        let source = Env::new();
        let source_runtime = source.init();
        let client_id = source_runtime.client.client_id().to_string();
        drop(source_runtime);
        let backup = source.master_key_bytes();

        let env = Env::new();
        copy_dir(&source.data_dir(), &env.data_dir());
        ordinary_dir_with_backup(&env.key_dir(), &backup);
        assert!(
            matches!(
                env.open(),
                Err(RuntimeError::Key(KeyError::Permission { .. }))
            ),
            "普通目录里的备份不符合密钥目录的要求"
        );

        let (runtime, notices) = open_for_init(&env.locations(), Via::Cli).expect("init 接纳备份");
        assert_eq!(runtime.client.client_id(), client_id, "还是原来的数据");
        assert_eq!(
            status_of(&runtime.report(), InitStep::MasterKey),
            InitStatus::Repaired
        );
        assert!(notices.iter().any(|notice| notice.contains("收紧")));
        drop(runtime);
        assert_eq!(env.master_key_bytes(), backup, "主密钥原样，不会重新生成");
        let check = check_private_dir(&env.key_dir()).expect("检查");
        // 目录与 master.key 都是 std::fs 建的：提升令牌下所有者是 Administrators，收紧不改所有者，平台层按设计各报一条
        // ACL_OWNER_MISMATCH 警告。只在那种环境里容忍这一条，普通环境下照旧要求没有任何发现。
        let unexpected: Vec<_> = check
            .findings
            .iter()
            .filter(|finding| {
                !is_tolerated_owner_warning(finding.code, finding.severity == Severity::Warning)
            })
            .collect();
        assert!(unexpected.is_empty(), "{:?}", check.findings);
        assert_no_one_else_has_access(&env.master_key_path());
    }

    // REQ: SEC-002
    #[test]
    fn sec_002_std_created_dirs_get_the_owner_warning_exactly_where_tests_tolerate_it() {
        // 测试里的容忍只在“std::fs 新建对象的默认所有者不是当前用户”的环境里生效，那也正是平台层对 std::fs 建的目录
        // 报 ACL_OWNER_MISMATCH 的环境（Unix 上两者都不会出现）；容忍的只有这一个编码的警告。
        let temp = TempDir::new().expect("临时目录");
        let dir = temp.path().join("plain");
        fs::create_dir(&dir).expect("建目录");
        let report = check_private_dir(&dir).expect("检查");
        let owner_warned = report.findings.iter().any(|finding| {
            finding.code == clairmap_platform::code::ACL_OWNER_MISMATCH
                && finding.severity == Severity::Warning
        });
        assert_eq!(
            owner_warned,
            !std_fs_owner_is_current_user(),
            "{:?}",
            report.findings
        );
        assert_eq!(
            is_tolerated_owner_warning(clairmap_platform::code::ACL_OWNER_MISMATCH, true),
            owner_warned
        );
        assert!(!is_tolerated_owner_warning(
            clairmap_platform::code::ACL_OWNER_MISMATCH,
            false
        ));
        assert!(!is_tolerated_owner_warning(
            clairmap_platform::code::ACL_EXTRA_ACE,
            true
        ));
    }

    // REQ: SEC-002
    #[test]
    fn sec_002_init_does_not_touch_a_key_dir_that_holds_unrelated_files() {
        let source = Env::new();
        drop(source.init());
        let env = Env::new();
        ordinary_dir_with_backup(&env.key_dir(), &source.master_key_bytes());
        let notes = env.key_dir().join("notes.txt");
        fs::write(&notes, b"unrelated").expect("写无关文件");
        let before = check_private_dir(&env.key_dir()).expect("检查");
        assert!(!before.is_ok(), "{:?}", before.findings);

        let error = open_for_init(&env.locations(), Via::Cli).expect_err("不自动修复");
        assert!(
            matches!(&error, RuntimeError::Key(KeyError::UnrelatedFiles { entry, .. }) if entry == "notes.txt"),
            "{error}"
        );
        let command = CommandError::from(error);
        assert_eq!(command.code, ErrorCode::Denied);
        assert!(command.message.contains("notes.txt"), "{}", command.message);
        assert!(
            command.message.contains("不会自动修复")
                && !command.message.contains("运行 clairmap init 修复"),
            "不得指回 init 造成循环：{}",
            command.message
        );
        assert!(command.hint.is_some_and(|hint| hint.contains("doctor")));

        // 什么都没动：权限问题原样，无关文件原样，数据目录没有被建出来。
        let after = check_private_dir(&env.key_dir()).expect("检查");
        assert_eq!(after.findings, before.findings, "不得收紧任何东西");
        assert_eq!(fs::read(&notes).expect("读文件"), b"unrelated");
        assert_eq!(
            names(&env.key_dir()),
            BTreeSet::from(["master.key".to_string(), "notes.txt".to_string()])
        );
        assert!(!env.data_dir().exists());
    }

    // REQ: PLT-007
    #[test]
    fn plt_007_init_succeeds_and_warns_when_the_key_dir_is_the_data_dir() {
        for pre_existing in [false, true] {
            let temp = TempDir::new().expect("临时目录");
            let both = temp.path().join("both");
            if pre_existing {
                fs::create_dir(&both).expect("预先建好的空目录");
            }
            let locations = locations(&both, &both);

            let (runtime, notices) =
                open_for_init(&locations, Via::Cli).expect("重合只警告，初始化照常完成");
            assert_eq!(
                status_of(&runtime.report(), InitStep::MasterKey),
                InitStatus::Created
            );
            let overlap: Vec<&String> = notices
                .iter()
                .filter(|notice| notice.starts_with("警告："))
                .collect();
            assert_eq!(overlap.len(), 1, "{notices:?}");
            assert!(
                overlap[0].contains(&both.display().to_string()) && overlap[0].contains("doctor"),
                "{overlap:?}"
            );
            assert!(notices.iter().any(|notice| notice.contains("主密钥文件")));
            drop(runtime);
            let created = names(&both);
            for expected in ["master.key", "client.json", "global.db", "projects"] {
                assert!(created.contains(expected), "{expected}：{created:?}");
            }
            let master_before = fs::read(both.join("master.key")).expect("master.key");

            // 再运行：快路径与慢路径都通过，主密钥原样；init 每次都重申警告，普通命令不提示。
            let (again, notices) = open_for_init(&locations, Via::Cli).expect("再次 init");
            assert!(!again.report().changed);
            assert_eq!(notices.len(), 1, "{notices:?}");
            assert!(notices[0].starts_with("警告："));
            drop(again);
            let (_, notices) = open(&locations, Via::Cli).expect("普通命令");
            assert!(notices.is_empty(), "{notices:?}");
            assert_eq!(
                fs::read(both.join("master.key")).expect("master.key"),
                master_before
            );
        }
    }

    // REQ: PLT-007
    #[test]
    fn plt_007_init_succeeds_and_warns_when_the_key_dir_contains_the_data_dir() {
        let temp = TempDir::new().expect("临时目录");
        let key_dir = temp.path().join("k");
        let data_dir = key_dir.join("data");
        let locations = locations(&key_dir, &data_dir);

        let (runtime, notices) = open_for_init(&locations, Via::Cli).expect("重合只警告");
        assert_eq!(
            status_of(&runtime.report(), InitStep::MasterKey),
            InitStatus::Created
        );
        assert!(
            notices.iter().any(|notice| notice.starts_with("警告：")),
            "{notices:?}"
        );
        drop(runtime);
        assert_eq!(
            names(&key_dir),
            BTreeSet::from(["data".to_string(), "master.key".to_string()])
        );
        assert!(data_dir.join("client.json").is_file());

        let (again, _) = open_for_init(&locations, Via::Cli).expect("再次 init");
        assert!(!again.report().changed);
        drop(again);
        open(&locations, Via::Cli).expect("普通命令");
    }

    // REQ: PLT-007
    #[test]
    fn plt_007_init_succeeds_and_warns_when_the_key_dir_is_inside_the_data_dir() {
        let temp = TempDir::new().expect("临时目录");
        let data_dir = temp.path().join("d");
        let key_dir = data_dir.join("keys");
        let locations = locations(&key_dir, &data_dir);

        let (runtime, notices) = open_for_init(&locations, Via::Cli).expect("重合只警告");
        assert!(
            notices.iter().any(|notice| notice.starts_with("警告：")),
            "{notices:?}"
        );
        drop(runtime);
        assert_eq!(names(&key_dir), BTreeSet::from(["master.key".to_string()]));
        let (again, _) = open_for_init(&locations, Via::Cli).expect("再次 init");
        assert!(!again.report().changed);
    }

    // REQ: PLT-007
    #[test]
    fn plt_007_overlap_never_excuses_unrelated_files_in_the_key_dir() {
        // 重合时程序自己的条目不算“无关文件”，但不认识的文件照常拒绝，不改动它。
        for (key_dir, data_dir, stray) in [
            ("both", "both", "both/notes.txt"),
            ("k", "k/data", "k/notes.txt"),
        ] {
            let temp = TempDir::new().expect("临时目录");
            let (key_dir, data_dir) = (temp.path().join(key_dir), temp.path().join(data_dir));
            let stray = temp.path().join(stray);
            fs::create_dir_all(stray.parent().expect("上级")).expect("建目录");
            fs::write(&stray, b"unrelated").expect("写无关文件");

            let error = open_for_init(&locations(&key_dir, &data_dir), Via::Cli)
                .expect_err("目录里有不认识的文件");
            assert!(
                matches!(error, RuntimeError::Key(KeyError::DirNotEmpty { .. })),
                "{error}"
            );
            assert!(!key_dir.join("master.key").exists(), "不得生成主密钥");
            assert_eq!(fs::read(&stray).expect("读文件"), b"unrelated");
        }
    }

    // REQ: SEC-002
    #[test]
    fn sec_002_an_interrupted_master_key_gets_a_dedicated_message_instead_of_a_backup_hunt() {
        // 上次创建被中断留下的样子：空文件、写了一半。数据目录里没有任何依赖它的数据。
        let truncated = br#"{"format":"clairmap-key-file","version":1,"key_id":"0123"#.to_vec();
        for raw in [Vec::new(), truncated] {
            let env = Env::new();
            clairmap_platform::ensure_private_dir(&env.key_dir()).expect("建私有目录");
            let mut file = clairmap_platform::create_private_file(&env.master_key_path())
                .expect("创建")
                .file;
            std::io::Write::write_all(&mut file, &raw).expect("写入");
            drop(file);

            for init in [false, true] {
                let result = if init {
                    open_for_init(&env.locations(), Via::Cli)
                } else {
                    env.open()
                };
                let error = result.expect_err("残缺的主密钥不能用");
                assert!(
                    matches!(error, RuntimeError::MasterKeyUnfinished { .. }),
                    "{} 字节：{error}",
                    raw.len()
                );
                let command = CommandError::from(error);
                assert_eq!(command.code, ErrorCode::Integrity);
                assert!(command.message.contains("上次创建"), "{}", command.message);
                assert!(
                    !command.message.contains("备份"),
                    "没有备份可找：{}",
                    command.message
                );
                let hint = command.hint.expect("有修复建议");
                let path = env.master_key_path().display().to_string();
                assert!(
                    hint.contains("删除") && hint.contains(&path) && hint.contains("clairmap init"),
                    "{hint}"
                );
                assert_eq!(env.master_key_bytes(), raw, "绝不覆盖，也不替用户删除");
            }

            // 按提示删除后重新运行，一切照常。
            fs::remove_file(env.master_key_path()).expect("删除残缺的文件");
            let (runtime, _) = open_for_init(&env.locations(), Via::Cli).expect("重新初始化");
            assert_eq!(
                status_of(&runtime.report(), InitStep::MasterKey),
                InitStatus::Created
            );
        }
    }

    // REQ: SEC-002
    #[test]
    fn sec_002_a_damaged_master_key_next_to_data_still_points_at_the_backup() {
        // 数据目录里有数据时，残缺的 master.key 不能当作“上次创建被中断”：删掉它等于永远丢掉数据。
        let env = Env::new();
        drop(env.init());
        fs::write(env.master_key_path(), b"").expect("清空 master.key");
        let error = env.open().expect_err("主密钥损坏");
        assert!(
            matches!(&error, RuntimeError::Key(KeyError::Format { .. })),
            "{error}"
        );
        assert!(error.to_string().contains("备份"), "{error}");
        let command = CommandError::from(error);
        assert_eq!(command.code, ErrorCode::Integrity);
        assert!(!command.message.contains("上次创建"), "{}", command.message);
        assert!(env.master_key_bytes().is_empty(), "不得覆盖");
    }
}
