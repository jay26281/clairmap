//! 测试辅助：一个临时目录里的密钥目录与数据目录（只在测试构建里存在）。

use std::path::{Path, PathBuf};

use clairmap_contracts::audit::Via;
use clairmap_contracts::system::PathSource;
use tempfile::TempDir;

use super::{Runtime, RuntimeError, open, open_global_db};
use crate::Engine;
use crate::infra::crypto::keystore::{ClientIdentity, MasterKey, load_client, load_master_key};
use crate::infra::db::Db;
use crate::paths::{Locations, PathOverrides, ResolvedDir};

/// 一个独立的测试环境：临时目录里的 `keys` 与 `data`，目录在第一次初始化前不存在。
pub(crate) struct Env {
    temp: TempDir,
}

impl Env {
    pub(crate) fn new() -> Self {
        Self {
            temp: TempDir::new().expect("临时目录"),
        }
    }

    pub(crate) fn new_in(parent: &Path) -> Self {
        Self {
            temp: tempfile::Builder::new()
                .prefix("risk-v1-")
                .tempdir_in(parent)
                .expect("夹具父目录须已存在"),
        }
    }

    pub(crate) fn keep(self) -> PathBuf {
        self.temp.keep()
    }

    pub(crate) fn root(&self) -> PathBuf {
        self.temp.path().to_path_buf()
    }

    pub(crate) fn key_dir(&self) -> PathBuf {
        self.temp.path().join("keys")
    }

    pub(crate) fn data_dir(&self) -> PathBuf {
        self.temp.path().join("data")
    }

    pub(crate) fn master_key_path(&self) -> PathBuf {
        self.key_dir().join("master.key")
    }

    pub(crate) fn locations(&self) -> Locations {
        Locations {
            key_dir: ResolvedDir {
                path: self.key_dir(),
                source: PathSource::Argument,
            },
            data_dir: ResolvedDir {
                path: self.data_dir(),
                source: PathSource::Argument,
            },
        }
    }

    /// 以这个环境的两个目录构造引擎（入口 `cli`）。环境变量是空的一组：测试不受本机 `CLAIRMAP_…` 变量的影响。
    pub(crate) fn engine(&self) -> Engine {
        self.engine_with_env(&[])
    }

    /// 同 [`Env::engine`]，但带一组固定的环境变量（配置的环境变量层，ARC-013）。
    pub(crate) fn engine_with_env(&self, vars: &[(&str, &str)]) -> Engine {
        Engine::with_overrides(PathOverrides {
            key_dir: Some(self.key_dir()),
            data_dir: Some(self.data_dir()),
        })
        .with_env(crate::config::EnvSource::fixed(vars.iter().copied()))
    }

    /// 加载或初始化，返回运行时与提示。
    pub(crate) fn open(&self) -> Result<(Runtime, Vec<String>), RuntimeError> {
        open(&self.locations(), Via::Cli)
    }

    /// 加载或初始化，必须成功。
    pub(crate) fn init(&self) -> Runtime {
        self.open().expect("初始化成功").0
    }

    /// 单独读出主密钥、设备身份并打开全局库（不触发初始化与恢复以外的任何事）。
    pub(crate) fn open_parts(&self) -> (MasterKey, ClientIdentity, Db) {
        let master = load_master_key(&self.key_dir()).expect("读主密钥");
        let client = load_client(&self.data_dir(), &master).expect("读客户端记录");
        let global = open_global_db(
            &self.data_dir(),
            &master,
            client.client_id(),
            Via::Cli,
            false,
        )
        .expect("打开全局库");
        (master, client, global)
    }

    /// `master.key` 的全部字节。
    pub(crate) fn master_key_bytes(&self) -> Vec<u8> {
        std::fs::read(self.master_key_path()).expect("读 master.key")
    }
}

/// 线程内模拟的 WER 排除登记表（规范第 15.1 节）：测试构建里初始化用它代替真实的注册表（`super::wer_registry`），
/// 测试因此不改动本机注册表，结果也与本机环境无关。libtest 每个测试一个线程，所以每个测试都从空的登记表开始：
/// 第一次初始化记 `created`，之后的 `init` 记 `existing`。各平台都按 Windows 的行为模拟（非 Windows 的 `skipped`
/// 由 [`FakeWer::skip`] 模拟，平台层自己的非 Windows 行为另有测试）。
#[derive(Debug, Default)]
pub(crate) struct FakeWer {
    /// 已登记的文件名。
    pub(crate) registered: std::collections::BTreeSet<String>,
    /// 登记调用失败（模拟写注册表被拒）。
    pub(crate) fail_register: bool,
    /// 登记“成功”但读回仍缺（模拟登记被别的程序随即删掉）。
    pub(crate) lose_after_register: bool,
    /// 读回失败。
    pub(crate) fail_status: bool,
    /// 按非 Windows 回答（`Skipped`、撤销 0 个）。
    pub(crate) skip: bool,
    /// 登记被调用的次数。
    pub(crate) register_calls: u32,
}

std::thread_local! {
    static WER: std::cell::RefCell<FakeWer> = std::cell::RefCell::new(FakeWer::default());
}

/// 改动当前线程的模拟登记表。
pub(crate) fn with_fake_wer<T>(change: impl FnOnce(&mut FakeWer) -> T) -> T {
    WER.with(|wer| change(&mut wer.borrow_mut()))
}

/// 读写当前线程模拟登记表的 [`super::WerRegistry`]。
pub(crate) struct ThreadWer;

impl super::WerRegistry for ThreadWer {
    fn register(
        &self,
        names: &[&str],
    ) -> std::io::Result<clairmap_platform::sandbox::RegisterOutcome> {
        use clairmap_platform::sandbox::RegisterOutcome;
        with_fake_wer(|wer| {
            wer.register_calls += 1;
            if wer.skip {
                return Ok(RegisterOutcome::Skipped);
            }
            if wer.fail_register {
                return Err(std::io::Error::other("模拟的登记失败"));
            }
            let missing = names
                .iter()
                .filter(|name| !wer.registered.contains(**name))
                .count();
            if !wer.lose_after_register {
                wer.registered
                    .extend(names.iter().map(|name| (*name).to_string()));
            }
            Ok(if missing == 0 {
                RegisterOutcome::Exists
            } else if missing == names.len() {
                RegisterOutcome::Created
            } else {
                RegisterOutcome::Repaired
            })
        })
    }

    fn status(&self, names: &[&str]) -> std::io::Result<Vec<(String, bool)>> {
        with_fake_wer(|wer| {
            if wer.fail_status {
                return Err(std::io::Error::other("模拟的读回失败"));
            }
            Ok(names
                .iter()
                .map(|name| ((*name).to_string(), wer.registered.contains(*name)))
                .collect())
        })
    }

    fn unregister(&self, names: &[&str]) -> std::io::Result<usize> {
        with_fake_wer(|wer| {
            if wer.skip {
                return Ok(0);
            }
            Ok(names
                .iter()
                .filter(|name| wer.registered.remove(**name))
                .count())
        })
    }
}

/// 线程内模拟的 `runtime` 子目录授权（规范第 3.3 节）：测试构建里初始化用它代替真实的访问控制（`super::runtime_acl_target`），
/// 测试因此不改动任何目录的授权。缺省没有 `runtime` 子目录（相当于取不到程序目录，记 `skipped`）；按 Windows 的行为模拟
/// （[`FakeRuntimeAcl::not_windows`] 模拟非 Windows）。
#[derive(Debug)]
pub(crate) struct FakeRuntimeAcl {
    /// 初始化要处理的 `runtime` 子目录；`None` 相当于取不到程序目录。
    pub(crate) runtime_dir: Option<PathBuf>,
    /// 按非 Windows 回答。
    pub(crate) not_windows: bool,
    /// 当前的读回。
    pub(crate) status: clairmap_platform::sandbox::RuntimeDirStatus,
    /// 授权调用失败（模拟没有修改 DACL 的权限）。
    pub(crate) fail_grant: bool,
    /// 授权“成功”但读回不变（模拟授权被别的程序随即撤销）。
    pub(crate) grant_ineffective: bool,
    /// 每次授权调用的目标目录。
    pub(crate) grants: Vec<PathBuf>,
}

impl Default for FakeRuntimeAcl {
    fn default() -> Self {
        use clairmap_platform::sandbox::{Observed, RuntimeDirStatus};
        Self {
            runtime_dir: None,
            not_windows: false,
            status: RuntimeDirStatus {
                capability_read: Observed::Value(false),
                restricted_read: Observed::Value(false),
                granted_on_ancestor: Observed::Value(false),
            },
            fail_grant: false,
            grant_ineffective: false,
            grants: Vec::new(),
        }
    }
}

std::thread_local! {
    static RUNTIME_ACL: std::cell::RefCell<FakeRuntimeAcl> =
        std::cell::RefCell::new(FakeRuntimeAcl::default());
}

/// 改动当前线程的模拟授权。
pub(crate) fn with_fake_runtime_acl<T>(change: impl FnOnce(&mut FakeRuntimeAcl) -> T) -> T {
    RUNTIME_ACL.with(|acl| change(&mut acl.borrow_mut()))
}

/// 读写当前线程模拟授权的 [`super::RuntimeDirAcl`]。
pub(crate) struct ThreadRuntimeAcl;

impl super::RuntimeDirAcl for ThreadRuntimeAcl {
    fn status(
        &self,
        _runtime_dir: &std::path::Path,
    ) -> clairmap_platform::sandbox::RuntimeDirStatus {
        with_fake_runtime_acl(|acl| acl.status.clone())
    }

    fn grant(&self, runtime_dir: &std::path::Path) -> std::io::Result<()> {
        use clairmap_platform::sandbox::Observed;
        with_fake_runtime_acl(|acl| {
            acl.grants.push(runtime_dir.to_path_buf());
            if acl.fail_grant {
                return Err(std::io::Error::other("模拟的授权失败"));
            }
            if !acl.grant_ineffective {
                // 授权只加在 runtime 子目录自己身上：授在上级目录上的那一项改不了。
                acl.status.capability_read = Observed::Value(true);
                acl.status.restricted_read = Observed::Value(true);
            }
            Ok(())
        })
    }
}

/// 在 `root` 下建一个 `runtime` 子目录，放一个占位的 worker 可执行文件（只有文件名，内容不是程序），返回子目录。
pub(crate) fn runtime_dir_with_worker(root: &std::path::Path) -> PathBuf {
    let runtime = root.join(crate::infra::sandbox::RUNTIME_SUBDIR);
    std::fs::create_dir_all(&runtime).expect("建 runtime 子目录");
    std::fs::write(
        runtime.join(crate::infra::sandbox::worker_file_name()),
        b"placeholder",
    )
    .expect("放占位的 worker");
    runtime
}

/// 当前环境下用 `std::fs` 新建的文件与目录，默认所有者是不是当前用户。
///
/// Windows 上以提升后的管理员令牌运行时（GitHub 托管的 Windows 运行器就是这样），令牌的默认所有者是 Administrators 组
/// （S-1-5-32-544）：`std::fs` 建出来的对象所有者不是用户本人，权限检查按设计对它们报一条 `Warning` 级的
/// `ACL_OWNER_MISMATCH`（ADR-0026：所有者不是当前用户只给警告）。平台层自己创建的目录与文件显式把所有者设为当前用户，
/// 不受影响。判断办法：在系统临时目录新建一个临时文件，读它的所有者与当前用户的 SID 比较（结果在进程内缓存）。
/// Unix 上恒为是：新建对象的属主就是有效用户。
pub(crate) fn std_fs_owner_is_current_user() -> bool {
    #[cfg(windows)]
    {
        static ANSWER: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *ANSWER.get_or_init(|| {
            let probe = tempfile::NamedTempFile::new().expect("探测所有者用的临时文件");
            let owner = clairmap_platform::win::read_snapshot(probe.path())
                .expect("读临时文件的所有者")
                .owner;
            let me = clairmap_platform::win::current_user_sid()
                .expect("当前用户 SID")
                .to_sid_string()
                .expect("SID 文本");
            owner.is_some_and(|owner| owner.eq_ignore_ascii_case(&me))
        })
    }
    #[cfg(unix)]
    {
        true
    }
}

/// 测试可以容忍的那一种权限发现：`std::fs` 建出的对象在提升令牌下所有者是 Administrators，平台层按设计报的
/// `ACL_OWNER_MISMATCH` 警告。只在 [`std_fs_owner_is_current_user`] 为否的环境里、且只对这一个编码的 `Warning` 返回真；
/// 普通环境下恒为假，断言保持原样严格。
pub(crate) fn is_tolerated_owner_warning(code: &str, is_warning: bool) -> bool {
    is_warning
        && code == clairmap_platform::code::ACL_OWNER_MISMATCH
        && !std_fs_owner_is_current_user()
}

/// 把文件或目录的访问权限放宽到“其他人可读”（模拟备份的 `master.key` 带着原来的授权被移进来），
/// 返回平台层的权限检查应当报出的错误编码。
pub(crate) fn loosen_permissions(path: &std::path::Path) -> &'static str {
    #[cfg(windows)]
    {
        let me = clairmap_platform::win::current_user_sid()
            .expect("当前用户 SID")
            .to_sid_string()
            .expect("SID 文本");
        let sddl = if path.is_dir() {
            format!("D:P(A;OICI;FA;;;{me})(A;OICI;GR;;;WD)")
        } else {
            format!("D:P(A;;FA;;;{me})(A;;FR;;;WD)")
        };
        clairmap_platform::win::set_dacl_from_sddl(path, &sddl).expect("放宽权限");
        "ACL_EXTRA_ACE"
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = if path.is_dir() { 0o755 } else { 0o644 };
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).expect("放宽权限");
        "MODE_TOO_OPEN"
    }
}

pub(crate) fn reparse_kill_checkpoint(phase: &str) {
    if std::env::var("CLAIRMAP_REPARSE_TEST_PHASE").as_deref() == Ok(phase) {
        let ready = std::env::var_os("CLAIRMAP_REPARSE_TEST_READY").expect("握手路径");
        std::fs::write(ready, phase).expect("写入握手");
        loop {
            std::thread::park();
        }
    }
}

/// 仅在强杀子进程中，记下真正发布的规则结果。计数与提及及提交证明同事务。
pub(crate) fn record_reparse_extraction(
    tx: &mut crate::infra::db::Tx<'_>,
    document: &str,
    generation: u32,
    fingerprint: &str,
) -> Result<(), crate::infra::db::SqlError> {
    use crate::infra::db::{SqlError, meta_get, meta_set};
    if std::env::var_os("CLAIRMAP_REPARSE_TEST_ROOT").is_some() {
        let key = format!("test_reparse_publications:{document}:{generation}:{fingerprint}");
        let before = meta_get(&tx.query_view(), &key)?
            .map_or(Ok(0_u64), |n| n.parse().map_err(|_| SqlError::row_shape(0)))?;
        meta_set(tx, &key, &(before + 1).to_string())?;
    }
    Ok(())
}
