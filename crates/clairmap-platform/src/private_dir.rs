//! 密钥目录权限（crypto.md 第 4 节、SEC-002、PLT-011）。
//!
//! - Windows：目录断开继承，DACL 只有当前用户一个 ACE（完全控制，可继承到文件与子目录）；
//!   创建时就带 DACL（`CreateDirectoryW` + `SECURITY_ATTRIBUTES`），不存在“先创建再收紧”的窗口。
//! - Linux / macOS：目录 0700、文件 0600，属主为当前有效用户；创建时就带模式位，建好后经已打开的句柄读回
//!   （`fstat`），不看 chmod 的返回值：vfat、exfat 对属主（含 root）的 chmod 返回成功而不生效。
//! - 两个平台都先看文件系统能不能限制访问（[`crate::volume`]），再看权限：
//!   - 能限制时按上面的要求严格执行，建好后读回核对，不符就删掉刚建的东西并报错；
//!   - 确知没有或无法确认时，照常建出目录与文件，尽力收紧一次、不看结果，并把所在文件系统的判定（[`AccessControl`]）
//!     返回给调用方，由调用方提醒用户（ADR-0033 的补充，2026-12-02：能提醒就不拒绝）。这类文件系统上的权限位与 ACL
//!     说明不了谁能访问，所以也不检查、不收紧已有目录的权限。
//!
//! 约定：设置之后立即读回验证；已有目录先检查、后决定，检查不出收紧能解决的问题就不写任何权限；
//! 新建的东西验证不通过就删掉，只删自己这次建的（先核对设备号与 inode，目录只删空的）；
//! `doctor` 只调用 [`check_private_dir`]，不修改任何东西。

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use crate::error::{PlatformError, Result};
use crate::eval::Kind;
use crate::finding::{Finding, code, has_error};
use crate::volume::{AccessControl, access_control, access_control_at};

/// 检查报告。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckReport {
    pub path: PathBuf,
    /// 路径是否存在。不存在不算 I/O 错误，由调用方决定是否要先创建。
    pub exists: bool,
    /// 所在文件系统能不能限制访问：
    /// - 目录存在时是它所在的文件系统；不是 `Enforced` 时不检查权限（这类文件系统上的权限位与 ACL 说明不了谁能访问），
    ///   `findings` 里也就没有权限类的发现。
    /// - 目录不存在时是最近的已存在上级所在的文件系统（建出来后就落在那里），是预先判断；判定出错时为 `None`。
    /// - 路径存在却不是目录、或 Unix 上是符号链接时为 `None`（由对应的发现报告）。
    pub access: Option<AccessControl>,
    pub findings: Vec<Finding>,
}

impl CheckReport {
    /// 目录存在且没有 Error 级发现（Warning 不影响）。不能限制访问的文件系统上同样为真（权限不检查）：
    /// 能不能限制访问看 [`CheckReport::access`]。
    pub fn is_ok(&self) -> bool {
        self.exists && !has_error(&self.findings)
    }

    /// 全部发现的编码，便于测试与日志。
    pub fn codes(&self) -> Vec<&'static str> {
        self.findings.iter().map(|finding| finding.code).collect()
    }
}

/// 递归深度上限：密钥目录只应有 `master.key` 这类平铺文件，深层嵌套本身就不正常。
const MAX_DEPTH: usize = 4;

/// 新建只授当前用户的目录（父目录须已存在）。目录已存在时返回 `AlreadyExists`。
///
/// 返回所在文件系统的访问控制：
/// - `Enforced`：Windows 上创建时就带 DACL；Unix 上以 0700 创建，再显式设一次（避开异常 umask），然后经句柄读回权限位与属主。
///   读回不符时返回 [`PlatformError::VerificationFailed`]，并删掉刚建的空目录（只删自己这次建的）。
/// - 确知没有或无法确认：照常建成，尽力收紧一次、不看结果。谁能访问由文件系统与挂载决定，调用方据此提醒用户。
///
/// 判定文件系统本身失败时同样删掉刚建的空目录，原样返回 I/O 错误。
pub fn create_private_dir(path: &Path) -> Result<AccessControl> {
    #[cfg(windows)]
    {
        crate::win::create_private_dir(path)?;
        // 不支持 ACL 的卷上 CreateDirectoryW 照样成功，只是 DACL 不生效：读回卷的能力，交给调用方。
        access_control(path).map_err(|error| {
            let _ = fs::remove_dir(path);
            error.into()
        })
    }
    #[cfg(unix)]
    {
        fresh::create_dir(path)
    }
}

/// [`create_private_file`] 新建的文件，以及它所在文件系统的访问控制。
#[derive(Debug)]
pub struct PrivateFile {
    /// 新建的文件（可写）。
    pub file: File,
    /// `Enforced`：已读回核对，只有当前用户可以访问；其余两种：照常建成，但没有（或无法确认）限制访问。
    pub access: AccessControl,
}

/// 新建只授当前用户读写的文件（已存在则失败，不覆盖）。密钥目录里的文件用它（`master.key` 与导入的待补记标记）。
///
/// 创建时就带 DACL / 0600，不会先以宽松权限落盘。返回的 [`PrivateFile::access`] 是所在文件系统的访问控制：
/// - `Enforced`：Unix 上再经句柄读回权限位与属主，不是恰好 0600、属主不是自己时返回 [`PlatformError::VerificationFailed`]，
///   并删掉刚建的文件（只删自己这次建的）。
/// - 确知没有或无法确认：照常建成，尽力收紧一次、不看结果，由调用方决定如何提醒。
///
/// 判定文件系统本身失败时同样删掉刚建的空文件，原样返回 I/O 错误。
pub fn create_private_file(path: &Path) -> Result<PrivateFile> {
    #[cfg(windows)]
    {
        let file = crate::win::create_private_file(path)?;
        match access_control(path) {
            Ok(access) => Ok(PrivateFile { file, access }),
            Err(error) => {
                drop(file);
                let _ = fs::remove_file(path);
                Err(error.into())
            }
        }
    }
    #[cfg(unix)]
    {
        fresh::create_file(path)
    }
}

/// 同 [`create_private_file`]，但任何文件系统上都不读回核对，也不判定：`key export` 写到 U 盘等任意位置（SEC-014），
/// 以及数据目录里由主密钥包裹的 `client.json`、`project.key`。
///
/// Windows 上创建时同样带 DACL（不支持 ACL 的卷上不生效，也不报错）；Unix 上以 0600 创建，再尽力收紧一次。
/// 收紧是否生效不看 chmod 的返回值：vfat、exfat 对属主（含 root）的 chmod 返回成功而不生效，非属主得到 `EPERM`
/// （vfat 带 `quiet` 时也不报错）。需要据此警告的调用方再用 [`access_restricted`] 读回（文件系统类型、权限位与属主）。
pub fn create_private_file_best_effort(path: &Path) -> Result<File> {
    #[cfg(windows)]
    {
        Ok(crate::win::create_private_file(path)?)
    }
    #[cfg(unix)]
    {
        fresh::create_file_best_effort(path)
    }
}

/// 已有文件所在的位置能否真的把访问限制到当前用户（SEC-014：`key export` 写到 U 盘等任意位置时据此给出警告）。
///
/// 先看文件系统（[`crate::volume::access_control`]）：没有访问控制或无法确认时一律报不能限制。以 `uid=…,umask=077`
/// 挂载的 FAT 卷权限位看上去只有属主，介质插到别的机器上谁都能读；FUSE 与网络文件系统的权限位说明不了谁真的读得到。
/// 有访问控制时，Windows 上就是能限制（创建时带的 DACL 生效）；Unix 上再读回文件的权限位与属主：
/// 只有属主可以访问、且属主是当前有效用户才算能限制。
///
/// 只读，不修改任何东西；路径须存在。
pub fn access_restricted(path: &Path) -> Result<bool> {
    let enforced = access_control(path)?.is_enforced();
    #[cfg(windows)]
    {
        Ok(enforced)
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if !enforced {
            return Ok(false);
        }
        let metadata = fs::metadata(path)?;
        Ok(metadata.mode() & 0o077 == 0 && metadata.uid() == crate::unix::euid())
    }
}

/// 确保目录存在，并在能限制访问的文件系统上只有当前用户可以访问：不存在则创建（缺失的上级目录按默认权限创建）；
/// 已存在则**先检查、后决定**，然后读回验证。返回目录所在文件系统的访问控制。
///
/// 所在文件系统没有访问控制或无法确认（FAT32 / exFAT、FUSE、网络文件系统等，见 [`crate::volume`]）时照常建出目录
/// （[`create_private_dir`] 尽力收紧一次），已有的目录照常沿用，都不检查、不收紧权限，返回那个判定，由调用方提醒用户
/// （ADR-0033 的补充，2026-12-02）。
///
/// 已存在的目录先用 [`check_private_dir`] 检查：有收紧能解决的发现（[`Finding::is_repairable`]：Windows 上是 ACL 内容类，
/// Unix 上是权限位类，含“不是恰好 0700 / 0600 但没有向他人开放”）时才收紧目录及其已有子项；没有就不做任何权限写入，
/// 直接读回验证。属主不对、重解析点（符号链接、联接点）、嵌套过深这类收紧解决不了的发现不触发收紧，
/// 由读回验证与调用方处理。已经正确的目录不改写，是因为并发创建同一个密钥目录时，晚到的一方看到的子项正是先到者刚建的
/// 私有临时文件与刚用硬链接发布的 `master.key`（同一个文件对象）：去改写别人正在发布的文件的权限，会与对方的发布交错，
/// 可能留下不完整的 DACL（ADR-0026 的补充，2026-12-01）。
///
/// 检查本身没能走完时原样返回错误（Windows 上多半是与并发进程撞车的瞬时错误，由调用方重试；不能因为看不清就去改写），
/// 只有一个例外：Unix 上属主把某个子目录设成了读不了或进不去（如 0300、0600），检查报“权限不足”；这同样是权限位的问题，
/// chmod 能解决，照旧收紧，与先前“已存在就收紧”的结果一致。
///
/// 只收紧、绝不放宽：结果是“只有当前用户可访问”，不会给任何其他账户增加权限。已有的密钥目录出现权限问题时，
/// `clairmap init` 靠它修复（调用方须先确认这确是密钥目录：收紧会改动目录内全部已有文件的权限）。
/// 检查或收紧过程中目录里的条目被别的进程删掉（如另一个进程的临时文件）不算失败。
///
/// 验证不通过时返回 [`PlatformError::VerificationFailed`]，目标是符号链接时返回 [`PlatformError::SymlinkRefused`]，
/// 已存在却不是目录时返回 [`PlatformError::NotADirectory`]。
pub fn ensure_private_dir(path: &Path) -> Result<AccessControl> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
        && !parent.exists()
    {
        fs::create_dir_all(parent)?;
    }
    let created = match create_private_dir(path) {
        Ok(access) => Some(access),
        Err(error) if error.is_already_exists() => {
            let metadata = fs::symlink_metadata(path)?;
            if metadata.file_type().is_symlink() {
                return Err(PlatformError::SymlinkRefused(path.to_path_buf()));
            }
            if !metadata.is_dir() {
                return Err(PlatformError::NotADirectory(path.to_path_buf()));
            }
            if needs_tightening(path)? {
                tighten_existing(path)?;
            }
            None
        }
        Err(error) => return Err(error),
    };
    // 读回验证：存在、是目录（不是符号链接）、没有 Error 级发现，才交出所在文件系统的判定。
    // 新建时创建那一步（Unix 上经句柄）与读回各判一次，有一次不能限制访问就按不能限制交出。
    let report = check_private_dir(path)?;
    match report.access {
        Some(checked) if report.is_ok() => Ok(match created {
            Some(created) if !created.is_enforced() => created,
            _ => checked,
        }),
        _ => Err(PlatformError::VerificationFailed {
            path: path.to_path_buf(),
            findings: report.findings,
        }),
    }
}

/// 已有目录是否需要收紧：检查出收紧能解决的发现才需要（见 [`ensure_private_dir`]）。只读，不改动任何东西。
fn needs_tightening(path: &Path) -> Result<bool> {
    match check_private_dir(path) {
        Ok(report) => Ok(report.findings.iter().any(Finding::is_repairable)),
        // Unix：属主自己的某个目录读不了或进不去，检查走不完；chmod 能解决，照旧收紧（属主不对时收紧同样失败，原样报错）。
        #[cfg(unix)]
        Err(PlatformError::Io(error)) if error.kind() == io::ErrorKind::PermissionDenied => {
            Ok(true)
        }
        Err(error) => Err(error),
    }
}

/// 收紧已有目录及其子项。只在检查出收紧能解决的发现时调用，而这类发现只出现在能限制访问的文件系统上
/// （不能限制访问时检查不看权限）。
fn tighten_existing(path: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        // 根目录：受保护 DACL，并传播到已有子项（替换它们继承来的旧 ACE）。
        crate::win::protect_existing(path)?;
        // 传播不会清除子项上显式添加的 ACE，所以逐个重置为“只继承”。符号链接与联接点不跟随。
        reset_children(path, 1)?;
        Ok(())
    }
    #[cfg(unix)]
    {
        Ok(crate::unix::tighten(path)?)
    }
}

/// 嵌套超过深度上限的警告：密钥目录只应放 `master.key` 这类平铺文件。
fn too_deep(path: &Path) -> Finding {
    Finding::warning(code::TOO_DEEP, "目录嵌套过深，未继续检查")
        .with_fix("密钥目录里只应有 master.key，不该有这么深的子目录：确认里面的内容后把多余的移走（不要删除 master.key）")
        .with_path(path)
}

/// 目录项在遍历期间被别的进程删掉：不是错误，跳过它。
fn vanished<T>(result: io::Result<T>) -> io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

#[cfg(windows)]
fn reset_children(dir: &Path, depth: usize) -> io::Result<()> {
    if depth > MAX_DEPTH {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        let Some(metadata) = vanished(fs::symlink_metadata(&path))? else {
            continue;
        };
        if metadata.file_type().is_symlink() {
            continue;
        }
        if vanished(crate::win::reset_to_inherited(&path))?.is_none() {
            continue;
        }
        if metadata.is_dir() {
            reset_children(&path, depth + 1)?;
        }
    }
    Ok(())
}

/// 检查目录及其内容的权限（只读）。
///
/// 先判所在文件系统（[`CheckReport::access`]）：不能限制访问时不看权限，`findings` 里没有权限类的发现。
/// 目录不存在时 `exists = false`，不报 I/O 错误，只按最近的已存在上级预先判断文件系统（判定出错时 `access` 为 `None`）。
pub fn check_private_dir(path: &Path) -> Result<CheckReport> {
    check_private_dir_skipping(path, &|_| false)
}

/// 同 [`check_private_dir`]，但 `skip` 返回 `true` 的条目不检查、也不进入。
///
/// 只给“数据目录与密钥目录重合或互相包含”的情形用（PLT-007：这种配置只警告、不拒绝）：数据目录里的文件
/// 由数据库等组件按各自的方式创建，不是密钥，不能按“只有当前用户、0600”去要求；`skip` 负责把它们排除在外，
/// 目录本身与其余条目（包括 `master.key`）照常检查。`skip` 收到的是条目的完整路径（根目录自己不会传入）。
pub fn check_private_dir_skipping(
    path: &Path,
    skip: &dyn Fn(&Path) -> bool,
) -> Result<CheckReport> {
    let mut report = CheckReport {
        path: path.to_path_buf(),
        exists: false,
        access: None,
        findings: Vec::new(),
    };
    let link_metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            // 预先判断：让 doctor 在 init 之前就能提醒。只是提示用，判定不了不算错误。
            report.access = access_control_at(path).ok();
            return Ok(report);
        }
        Err(error) => return Err(error.into()),
    };
    report.exists = true;
    let is_link = link_metadata.file_type().is_symlink();
    let is_dir = if is_link {
        fs::metadata(path).is_ok_and(|metadata| metadata.is_dir())
    } else {
        link_metadata.is_dir()
    };
    // Unix 上符号链接由模式位检查报 MODE_IS_SYMLINK；其余“不是目录”的情形在这里报。
    if !is_dir && !(cfg!(unix) && is_link) {
        report.findings.push(
            Finding::error(code::NOT_A_DIRECTORY, "路径存在但不是目录")
                .with_fix("删除或改名该路径后重新初始化密钥目录")
                .with_path(path),
        );
        return Ok(report);
    }
    check_platform(path, skip, &mut report)?;
    Ok(report)
}

#[cfg(windows)]
fn check_platform(
    path: &Path,
    skip: &dyn Fn(&Path) -> bool,
    report: &mut CheckReport,
) -> Result<()> {
    // 不支持 ACL 的卷上 DACL 不生效：不读、不评判，只交出判定。
    let control = access_control(path)?;
    report.access = Some(control);
    if !control.is_enforced() {
        return Ok(());
    }
    let user = crate::win::current_user_sid()?.to_sid_string()?;
    let walk = Walk {
        root: path,
        skip,
        user: &user,
    };
    walk_windows(&walk, path, 0, &mut report.findings)?;
    Ok(())
}

/// 一次遍历检查的不变参数。
#[cfg(windows)]
struct Walk<'a> {
    /// 被检查的密钥目录：修复建议针对它。
    root: &'a Path,
    skip: &'a dyn Fn(&Path) -> bool,
    user: &'a str,
}

#[cfg(windows)]
fn walk_windows(
    walk: &Walk<'_>,
    path: &Path,
    depth: usize,
    out: &mut Vec<Finding>,
) -> io::Result<()> {
    let is_root = depth == 0;
    if fs::symlink_metadata(path)?.file_type().is_symlink() {
        out.push(
            Finding::warning(
                code::IS_REPARSE_POINT,
                "路径是符号链接或联接点；权限检查的是链接指向的真实对象，链接目标可能被他人替换",
            )
            .with_fix("确认链接目标位于仅当前用户可访问的位置，或改用真实目录")
            .with_path(path),
        );
        if !is_root {
            return Ok(());
        }
    }
    let metadata = fs::metadata(path)?;
    let kind = if metadata.is_dir() {
        Kind::Dir
    } else {
        Kind::File
    };
    let snapshot = crate::win::read_snapshot(path)?;
    for finding in crate::eval::evaluate_acl(&snapshot, walk.user, kind, is_root, walk.root) {
        out.push(finding.with_path(path));
    }
    if metadata.is_dir() {
        if depth >= MAX_DEPTH {
            out.push(too_deep(path));
            return Ok(());
        }
        for entry in fs::read_dir(path)? {
            let child = entry?.path();
            if (walk.skip)(&child) {
                continue;
            }
            // 检查期间条目被别的进程删掉（如另一个进程的临时文件）：跳过。
            vanished(walk_windows(walk, &child, depth + 1, out))?;
        }
    }
    Ok(())
}

#[cfg(unix)]
fn check_platform(
    path: &Path,
    skip: &dyn Fn(&Path) -> bool,
    report: &mut CheckReport,
) -> Result<()> {
    // 文件系统先于权限位：没有访问控制或无法确认的文件系统上，权限位与属主本来就不可信（以 uid=…,umask=077 挂载的
    // FAT 卷看上去恰好是 0700），不评判，只交出判定。根是符号链接时不跟随去判定，由模式位检查报 MODE_IS_SYMLINK。
    if !fs::symlink_metadata(path)?.file_type().is_symlink() {
        let control = access_control(path)?;
        report.access = Some(control);
        if !control.is_enforced() {
            return Ok(());
        }
    }
    let walk = Walk {
        root: path,
        skip,
        euid: crate::unix::euid(),
    };
    walk_unix(&walk, path, 0, &mut report.findings)?;
    Ok(())
}

/// 一次遍历检查的不变参数。
#[cfg(unix)]
struct Walk<'a> {
    /// 被检查的密钥目录：修复建议针对它。
    root: &'a Path,
    skip: &'a dyn Fn(&Path) -> bool,
    euid: u32,
}

#[cfg(unix)]
fn walk_unix(walk: &Walk<'_>, path: &Path, depth: usize, out: &mut Vec<Finding>) -> io::Result<()> {
    let snapshot = crate::unix::snapshot(path)?;
    let kind = if fs::symlink_metadata(path)?.is_dir() {
        Kind::Dir
    } else {
        Kind::File
    };
    for finding in crate::eval::evaluate_mode(&snapshot, walk.euid, kind, walk.root) {
        out.push(finding.with_path(path));
    }
    if kind == Kind::Dir && !snapshot.is_symlink {
        if depth >= MAX_DEPTH {
            out.push(too_deep(path));
            return Ok(());
        }
        for entry in fs::read_dir(path)? {
            let child = entry?.path();
            if (walk.skip)(&child) {
                continue;
            }
            vanished(walk_unix(walk, &child, depth + 1, out))?;
        }
    }
    Ok(())
}

/// Unix：新建私有目录与文件，建好后读回，失败时清理。
///
/// 次序：先判文件系统，再显式收紧一次，最后经句柄读回权限位与属主。
/// - 能限制访问时，结论只来自读回，不来自 chmod 的返回值；读回不符就删掉刚建的东西并报错。
/// - 不能限制访问（确知没有或无法确认）时只尽力收紧一次、不看结果，交出判定：vfat、exfat 对属主（含 root）的 chmod
///   返回成功而不生效，非属主得到 `EPERM`，vfat 带 `quiet` 时非属主也不报错（2026-12-01 在内核 7.0 上实测）；
///   NFS 等无法确认的文件系统上 chmod 可能真的生效，所以仍然试一次。
#[cfg(unix)]
mod fresh {
    use std::fs::{self, File, Metadata, Permissions};
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::path::Path;

    use super::PrivateFile;
    use crate::error::{PlatformError, Result};
    use crate::eval::{Kind, ModeSnapshot, evaluate_created_mode};
    use crate::volume::{AccessControl, access_control, access_control_of};

    /// 设备号与 inode：清理之前核对路径上的仍是自己建的那一个。
    type Identity = (u64, u64);

    fn identity(metadata: &Metadata) -> Identity {
        (metadata.dev(), metadata.ino())
    }

    /// 新建 0700 的目录，返回所在文件系统的判定；能限制访问而验证不通过时删掉它（只删自己建的、且为空的）。
    pub(super) fn create_dir(path: &Path) -> Result<AccessControl> {
        crate::unix::make_dir(path, 0o700)?;
        // 看不到刚建的目录时不清理：不知道路径上现在是什么。
        let created = identity(&fs::symlink_metadata(path)?);
        let outcome = finish_dir(path, created);
        if outcome.is_err() {
            remove_if_ours(path, created, Kind::Dir);
        }
        outcome
    }

    fn finish_dir(path: &Path, created: Identity) -> Result<AccessControl> {
        let tighten = || fs::set_permissions(path, Permissions::from_mode(0o700));
        // 文件系统在 chmod 之前判：这类卷上 chmod 的结果说明不了什么（见模块说明），只尽力设一次。
        let control = access_control(path)?;
        if !control.is_enforced() {
            let _ = tighten();
            return Ok(control);
        }
        // 再显式设一次 0700：umask 异常（如 0777）时刚建的目录连自己也进不去，只能按路径设（还没有句柄）。
        tighten()?;
        let dir = crate::unix::open_dir_nofollow(path)?;
        let metadata = dir.metadata()?;
        if identity(&metadata) != created {
            return Err(std::io::Error::other("新建的目录在读回之前被替换").into());
        }
        // 最终以句柄所在的文件系统为准：按路径判定与打开之间路径被换过时，如实交出句柄真正所在的那个。
        let control = access_control_of(&dir)?;
        if !control.is_enforced() {
            return Ok(control);
        }
        verify_mode(&metadata, path, Kind::Dir)?;
        Ok(AccessControl::Enforced)
    }

    /// 新建 0600 的文件（严格版），返回它与所在文件系统的判定；能限制访问而验证不通过时删掉它（只删自己建的）。
    pub(super) fn create_file(path: &Path) -> Result<PrivateFile> {
        let file = crate::unix::create_new_file(path, 0o600)?;
        // 句柄上连 fstat 都失败时不知道路径上是不是自己的文件，不删。
        let created = identity(&file.metadata()?);
        match finish_file(&file, path) {
            Ok(access) => Ok(PrivateFile { file, access }),
            Err(error) => {
                drop(file);
                remove_if_ours(path, created, Kind::File);
                Err(error)
            }
        }
    }

    fn finish_file(file: &File, path: &Path) -> Result<AccessControl> {
        // 再显式设一次 0600（避开异常 umask）。判定经句柄（fstatfs），不受路径被替换的影响。
        let tighten = file.set_permissions(Permissions::from_mode(0o600));
        let control = access_control_of(file)?;
        if !control.is_enforced() {
            return Ok(control);
        }
        tighten?;
        verify_mode(&file.metadata()?, path, Kind::File)?;
        Ok(AccessControl::Enforced)
    }

    /// 能限制访问的文件系统上经句柄读回：权限位与属主是否恰好是刚设的那样。
    fn verify_mode(metadata: &Metadata, path: &Path, kind: Kind) -> Result<()> {
        #[cfg_attr(not(test), allow(unused_mut))]
        let mut mode = metadata.mode() & 0o7777;
        #[cfg(test)]
        if let Some(forced) = test_hooks::readback_mode() {
            mode = forced;
        }
        let snapshot = ModeSnapshot {
            mode,
            uid: metadata.uid(),
            is_symlink: false,
        };
        let findings = evaluate_created_mode(&snapshot, crate::unix::euid(), kind);
        if findings.is_empty() {
            Ok(())
        } else {
            Err(PlatformError::VerificationFailed {
                path: path.to_path_buf(),
                findings,
            })
        }
    }

    /// 尽力版：以 0600 新建，再尽力收紧一次，不判定结果（由调用方用 `access_restricted` 读回）。
    pub(super) fn create_file_best_effort(path: &Path) -> Result<File> {
        let file = crate::unix::create_new_file(path, 0o600)?;
        // 返回值不说明结果（见模块说明），所以不看它；异常 umask 时这一步把 0600 补回来。
        let _ = file.set_permissions(Permissions::from_mode(0o600));
        Ok(file)
    }

    /// 删掉自己刚建的目录或文件：路径上的仍是同一个对象（设备号与 inode 相同、类型相同）才删；目录只删空的。
    pub(super) fn remove_if_ours(path: &Path, created: Identity, kind: Kind) {
        let ours = fs::symlink_metadata(path).is_ok_and(|metadata| {
            identity(&metadata) == created && metadata.is_dir() == (kind == Kind::Dir)
        });
        if ours {
            let _ = match kind {
                Kind::Dir => fs::remove_dir(path),
                Kind::File => fs::remove_file(path),
            };
        }
    }

    /// 测试用：路径（不跟随）的设备号与 inode。
    #[cfg(test)]
    pub(super) fn identity_of(path: &Path) -> Identity {
        identity(&fs::symlink_metadata(path).expect("元数据"))
    }

    /// 测试挂钩：让当前线程读回到的权限位固定为某个值，模拟“chmod 返回成功而不生效”的文件系统。
    #[cfg(test)]
    pub(super) mod test_hooks {
        use std::cell::Cell;

        thread_local! {
            static MODE: Cell<Option<u32>> = const { Cell::new(None) };
        }

        pub(in crate::private_dir) struct Forced(());

        impl Drop for Forced {
            fn drop(&mut self) {
                MODE.with(|cell| cell.set(None));
            }
        }

        pub(in crate::private_dir) fn force_readback_mode(mode: u32) -> Forced {
            MODE.with(|cell| cell.set(Some(mode)));
            Forced(())
        }

        pub(super) fn readback_mode() -> Option<u32> {
            MODE.with(Cell::get)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::volume::test_hooks;

    // REQ: SEC-002
    #[test]
    fn sec_002_check_report_is_ok_only_for_existing_dirs_without_errors() {
        let mut report = CheckReport {
            path: PathBuf::from("keys"),
            exists: false,
            access: None,
            findings: Vec::new(),
        };
        assert!(!report.is_ok(), "不存在的目录不算通过");
        report.exists = true;
        assert!(report.is_ok());
        report
            .findings
            .push(Finding::warning(code::ACL_OWNER_MISMATCH, "w"));
        assert!(report.is_ok(), "Warning 不影响通过");
        report
            .findings
            .push(Finding::error(code::ACL_EXTRA_ACE, "e"));
        assert!(!report.is_ok());
        assert_eq!(report.codes(), ["ACL_OWNER_MISMATCH", "ACL_EXTRA_ACE"]);
    }

    // REQ: PLT-011
    #[test]
    fn plt_011_missing_dir_is_reported_not_errored() {
        let missing = std::env::temp_dir().join(format!(
            "clairmap-platform-missing-{}-{}",
            std::process::id(),
            line!()
        ));
        let report = check_private_dir(&missing).map_err(|error| error.to_string());
        assert!(matches!(&report, Ok(report) if !report.exists && report.findings.is_empty()));
    }

    #[test]
    fn plt_011_plain_file_is_reported_as_not_a_directory() {
        let file = std::env::temp_dir().join(format!(
            "clairmap-platform-file-{}-{}",
            std::process::id(),
            line!()
        ));
        assert!(fs::write(&file, b"x").is_ok());
        let result = check_private_dir(&file);
        let _ = fs::remove_file(&file);
        let report = result.map_err(|error| error.to_string());
        assert!(
            matches!(&report, Ok(report) if report.exists && report.codes() == ["NOT_A_DIRECTORY"]),
            "{report:?}"
        );
    }

    /// 每个测试一个独立的临时目录，结束时删除。
    struct Temp(PathBuf);

    impl Temp {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "clairmap-platform-unit-{label}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("建临时目录");
            Temp(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }

        fn names(&self) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(&self.0)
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
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// 临时目录所在的文件系统能限制访问时返回 true；不能时说明原因并返回 false，由调用方跳过需要本机卷的那部分
    /// （测试套件可能以 TMPDIR 指向 FAT 卷的方式运行）。
    fn on_local_volume(temp: &Temp, what: &str) -> bool {
        match access_control(temp.path()) {
            Ok(control) if control.is_enforced() => true,
            outcome => {
                eprintln!(
                    "跳过（{what}）：临时目录所在的文件系统不能限制访问（{outcome:?}），这一项要在本机卷上测"
                );
                false
            }
        }
    }

    /// 两类不能限制访问的文件系统：确知没有（vfat）与无法确认（FUSE）。两者的处理必须完全相同。
    const WITHOUT_ACCESS_CONTROL: [AccessControl; 2] = [
        AccessControl::Absent("vfat / msdos"),
        AccessControl::Unverifiable("FUSE（含 fuseblk、virtiofs）"),
    ];

    /// 对象的权限描述（Windows 是 SDDL，Unix 是权限位、属主与 ctime），用来断言“没有被改动”。
    fn descriptor(path: &Path) -> String {
        #[cfg(windows)]
        {
            crate::win::sddl_of(path).expect("SDDL")
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let metadata = fs::symlink_metadata(path).expect("元数据");
            format!(
                "{:04o} uid={} ctime={}.{}",
                metadata.mode() & 0o7777,
                metadata.uid(),
                metadata.ctime(),
                metadata.ctime_nsec()
            )
        }
    }

    /// 给已有文件加上“其他人可读”的授权：普通卷上收紧能消除它，借此看出有没有发生收紧。
    fn loosen(path: &Path) {
        #[cfg(windows)]
        {
            let me = crate::win::current_user_sid()
                .and_then(|sid| sid.to_sid_string())
                .expect("当前用户 SID");
            crate::win::set_dacl_from_sddl(path, &format!("D:P(A;;FA;;;{me})(A;;FR;;;WD)"))
                .expect("加上 Everyone 的读权限");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o644)).expect("放宽为 0644");
        }
    }

    /// 文件系统不能限制访问时，密钥目录照常建出（含缺失的上级目录），交出判定，由调用方提醒（ADR-0033 的补充，2026-12-02）。
    /// 直接调用 `create_private_dir` 同样建成；再建一次是“已存在”，不覆盖；已有的目录再确保一次照常交出判定。
    // REQ: SEC-002
    #[test]
    fn sec_002_key_dirs_on_such_volumes_are_created_and_report_the_missing_access_control() {
        for control in WITHOUT_ACCESS_CONTROL {
            let temp = Temp::new("unrestricted-dir");
            let nested = temp.path().join("a").join("b").join("keys");
            let direct = temp.path().join("keys");
            let _forced = test_hooks::force(control);
            assert_eq!(
                ensure_private_dir(&nested).map_err(|error| error.to_string()),
                Ok(control)
            );
            assert!(
                nested.is_dir(),
                "{control:?}：密钥目录与缺失的上级都建出来了"
            );
            assert_eq!(
                create_private_dir(&direct).map_err(|error| error.to_string()),
                Ok(control)
            );
            assert!(direct.is_dir());
            assert!(
                create_private_dir(&direct).is_err_and(|error| error.is_already_exists()),
                "{control:?}"
            );
            assert_eq!(
                ensure_private_dir(&direct).map_err(|error| error.to_string()),
                Ok(control)
            );
            assert_eq!(temp.names(), ["a", "keys"]);
        }
    }

    /// 严格版在这类文件系统上照常建出文件并交出判定，绝不覆盖已有文件；尽力版照常写成，读回判定为不能限制（导出据此警告）。
    // REQ: SEC-014
    #[test]
    fn sec_014_strict_files_on_such_volumes_are_created_report_it_and_never_overwrite() {
        for control in WITHOUT_ACCESS_CONTROL {
            let temp = Temp::new("unrestricted-file");
            let strict = temp.path().join("master.key");
            let exported = temp.path().join("exported.key");
            let _forced = test_hooks::force(control);
            let mut created = create_private_file(&strict).expect("严格版照常创建");
            assert_eq!(created.access, control);
            std::io::Write::write_all(&mut created.file, b"fake").expect("写入");
            drop(created);
            assert!(
                create_private_file(&strict).is_err_and(|error| error.is_already_exists()),
                "{control:?}：不覆盖"
            );
            assert_eq!(fs::read(&strict).expect("读回"), b"fake");
            let mut file = create_private_file_best_effort(&exported).expect("尽力版照常创建");
            std::io::Write::write_all(&mut file, b"fake").expect("写入");
            drop(file);
            assert_eq!(
                access_restricted(&exported).map_err(|error| error.to_string()),
                Ok(false),
                "{control:?}"
            );
            assert_eq!(temp.names(), ["exported.key", "master.key"]);
        }
    }

    /// 密钥目录还不存在时，检查按最近的已存在上级预先判断（`doctor` 在 `init` 之前据此提醒），不报 I/O 错误，也不建任何东西。
    // REQ: SEC-002
    #[test]
    fn sec_002_missing_key_dirs_are_judged_in_advance_by_their_nearest_existing_ancestor() {
        let temp = Temp::new("missing");
        let missing = temp.path().join("a").join("keys");
        let real = check_private_dir(&missing).expect("检查");
        assert!(!real.exists && real.findings.is_empty() && !real.is_ok());
        assert_eq!(
            real.access,
            Some(access_control(temp.path()).expect("临时目录的判定"))
        );
        for control in WITHOUT_ACCESS_CONTROL {
            let _forced = test_hooks::force_under(temp.path(), control);
            let report = check_private_dir(&missing).expect("检查");
            assert!(!report.exists && report.findings.is_empty());
            assert_eq!(report.access, Some(control));
        }
        assert!(temp.names().is_empty(), "检查不建任何东西");
    }

    /// 已有的密钥目录在这类文件系统上：检查不看权限（文件系统先于权限位，没有 `MODE_TOO_OPEN` 之类的发现，判定在 `access` 里），
    /// `ensure_private_dir` 照常交出判定，不收紧任何东西。判定恢复正常后，同一个目录照常被检查出问题并收紧。
    // REQ: SEC-002
    #[test]
    fn sec_002_existing_key_dirs_on_such_volumes_are_used_as_they_are_and_never_tightened() {
        let temp = Temp::new("existing");
        if !on_local_volume(&temp, "先在本机卷上建好密钥目录") {
            return;
        }
        let dir = temp.path().join("keys");
        create_private_dir(&dir).expect("在本机卷上建");
        let master = dir.join("master.key");
        drop(create_private_file(&master).expect("建私有文件"));
        loosen(&master);
        let before = descriptor(&master);
        for control in WITHOUT_ACCESS_CONTROL {
            let _forced = test_hooks::force(control);
            let report = check_private_dir(&dir).expect("检查");
            assert!(
                report.findings.is_empty(),
                "{control:?}：{:?}",
                report.findings
            );
            assert!(report.is_ok());
            assert_eq!(report.access, Some(control));
            assert_eq!(
                ensure_private_dir(&dir).map_err(|error| error.to_string()),
                Ok(control)
            );
            assert_eq!(descriptor(&master), before, "{control:?}：不得收紧");
        }
        let report = check_private_dir(&dir).expect("检查");
        assert!(!report.is_ok());
        assert_eq!(report.access, Some(AccessControl::Enforced));
        assert_eq!(
            ensure_private_dir(&dir).map_err(|error| error.to_string()),
            Ok(AccessControl::Enforced)
        );
        assert!(check_private_dir(&dir).expect("检查").is_ok());
    }

    /// 路径已存在却不是目录（或是符号链接）时，照旧报更具体的错误，不被文件系统判定盖住。
    // REQ: SEC-002
    #[test]
    fn sec_002_existing_non_directories_keep_their_specific_errors() {
        let temp = Temp::new("not-dir");
        let file = temp.path().join("plain");
        fs::write(&file, b"x").expect("写文件");
        let _forced = test_hooks::force(AccessControl::Absent("vfat / msdos"));
        assert!(matches!(
            ensure_private_dir(&file),
            Err(PlatformError::NotADirectory(_))
        ));
        assert_eq!(
            check_private_dir(&file).expect("检查").codes(),
            ["NOT_A_DIRECTORY"]
        );
        #[cfg(unix)]
        {
            let real = temp.path().join("real");
            fs::create_dir(&real).expect("建目录");
            let link = temp.path().join("link");
            if let Err(error) = std::os::unix::fs::symlink(&real, &link) {
                eprintln!("跳过符号链接那一半：临时目录所在的文件系统建不了符号链接（{error}）");
                return;
            }
            assert!(matches!(
                ensure_private_dir(&link),
                Err(PlatformError::SymlinkRefused(_))
            ));
            assert_eq!(
                check_private_dir(&link).expect("检查").codes(),
                ["MODE_IS_SYMLINK"]
            );
        }
    }

    /// 读回与刚设的不符（文件系统悄悄不执行 chmod 的情形）：严格版报错并删掉刚建的东西；只删自己建的、目录只删空的。
    // REQ: SEC-002
    #[cfg(unix)]
    #[test]
    fn sec_002_unix_read_back_mismatches_are_refused_and_cleaned_up() {
        let temp = Temp::new("readback");
        if !on_local_volume(&temp, "读回不符要在本机卷上模拟") {
            return;
        }
        for (mode, code) in [(0o755, "MODE_TOO_OPEN"), (0o700, "MODE_NOT_EXACT")] {
            let _forced = fresh::test_hooks::force_readback_mode(mode);
            let file = temp.path().join("master.key");
            match create_private_file(&file) {
                Err(PlatformError::VerificationFailed { findings, .. }) => {
                    assert_eq!(
                        findings
                            .iter()
                            .map(|finding| finding.code)
                            .collect::<Vec<_>>(),
                        [code],
                        "{mode:o}"
                    );
                }
                other => panic!("{mode:o}：读回不符必须失败：{other:?}"),
            }
            let dir = temp.path().join("keys");
            let refused = create_private_dir(&dir);
            if mode == 0o700 {
                // 目录期望的就是 0700：读回相符，照常建成。
                assert!(refused.is_ok(), "{refused:?}");
                fs::remove_dir(&dir).expect("删除");
            } else {
                assert!(
                    matches!(refused, Err(PlatformError::VerificationFailed { .. })),
                    "{refused:?}"
                );
            }
            assert!(temp.names().is_empty(), "{mode:o}：{:?}", temp.names());
        }
    }

    /// 清理只删自己建的：路径上换成了别的对象、或目录里已经有东西时都不删。
    // REQ: SEC-002
    #[cfg(unix)]
    #[test]
    fn sec_002_unix_cleanup_only_removes_what_it_created() {
        let temp = Temp::new("cleanup");
        let dir = temp.path().join("keys");
        fs::create_dir(&dir).expect("建目录");
        let created = fresh::identity_of(&dir);
        let other = temp.path().join("other");
        fs::create_dir(&other).expect("建目录");
        fresh::remove_if_ours(&dir, fresh::identity_of(&other), Kind::Dir);
        assert!(dir.exists(), "标识不同不删");
        fresh::remove_if_ours(&dir, created, Kind::File);
        assert!(dir.exists(), "类型不同不删");
        fs::write(dir.join("x"), b"x").expect("写文件");
        fresh::remove_if_ours(&dir, created, Kind::Dir);
        assert!(dir.exists(), "非空目录不删");
        fs::remove_file(dir.join("x")).expect("删除");
        fresh::remove_if_ours(&dir, created, Kind::Dir);
        assert!(!dir.exists(), "自己建的空目录删掉");
    }

    /// 两种创建都不覆盖已有文件；读回的结论跟着临时目录实际所在的文件系统走：本机卷上只授当前用户，
    /// 临时目录在 FAT、FUSE 等文件系统上时判定为不能限制（不因为环境假设而失败）。
    // REQ: SEC-014
    #[test]
    fn sec_014_best_effort_private_files_are_private_on_ordinary_volumes_and_never_overwrite() {
        let temp = Temp::new("best-effort");
        let path = temp.path().join("exported.key");
        let created = create_private_file_best_effort(&path);
        assert!(created.is_ok(), "{:?}", created.err());
        drop(created);
        let again = create_private_file_best_effort(&path);
        assert!(
            again.is_err_and(|error| error.is_already_exists()),
            "不覆盖"
        );
        let volume = access_control(temp.path()).expect("临时目录的文件系统");
        let restricted = access_restricted(&path).map_err(|error| error.to_string());
        if volume.is_enforced() {
            // Windows 用 NTFS 的 ACL，Unix 是 0600 且属主是自己。
            assert_eq!(restricted, Ok(true));
        } else {
            eprintln!(
                "临时目录所在的文件系统不能限制访问（{volume:?}）：按这种情形断言读回为不能限制"
            );
            assert_eq!(restricted, Ok(false));
        }
    }

    /// 读回还要核对属主：权限位只授属主、属主却不是当前有效用户的文件不算能限制（导出据此警告）。
    /// 只有 root 能把文件改成别人所有；非 root 时只断言自己的文件，并说明跳过的一半。
    // REQ: SEC-014
    #[cfg(unix)]
    #[test]
    fn sec_014_private_looking_files_owned_by_someone_else_are_not_restricted() {
        let temp = Temp::new("owner");
        if !on_local_volume(&temp, "属主的读回要在本机卷上测") {
            return;
        }
        let path = temp.path().join("exported.key");
        drop(create_private_file_best_effort(&path).expect("创建"));
        assert_eq!(
            access_restricted(&path).map_err(|error| error.to_string()),
            Ok(true)
        );
        if crate::unix::euid() != 0 {
            eprintln!("跳过属主不符的一半：只有 root 能把文件改成别人所有");
            return;
        }
        std::os::unix::fs::chown(&path, Some(65534), Some(65534)).expect("改属主");
        assert_eq!(
            access_restricted(&path).map_err(|error| error.to_string()),
            Ok(false),
            "权限位是 0600，但属主不是当前有效用户"
        );
    }
}
