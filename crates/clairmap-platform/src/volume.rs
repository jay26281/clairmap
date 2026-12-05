//! 路径所在的文件系统能不能把访问限制到当前用户（SEC-002、SEC-014，ADR-0033 第 7 节第 6 条与补充 2026-12-02）。
//!
//! 分三类（[`AccessControl`]）：
//! - **有**：Windows 上卷支持持久 ACL；Unix 上是本机的普通文件系统，权限位与属主存在介质上，由内核按存的值执行。
//! - **确知没有**：权限位与属主由挂载参数给出，介质上不存（FAT 系列、exFAT 等）。以 `uid=…,umask=077` 挂载时
//!   权限位看上去只有属主，介质插到别的机器上谁都能读；属主自己（含 root）做 chmod 只返回成功、不生效。
//! - **无法确认**：权限由用户态程序（FUSE）、远端服务器（NFS、SMB、9p、集群文件系统）或挂载参数与介质一起决定
//!   （ntfs3、hfsplus、udf、iso9660 等），本机看到的权限位说明不了谁真的读得到。
//!
//! 后两类同样对待：不能限制访问。这类位置上照常建密钥目录与文件、尽力收紧，并把判定交给调用方，由调用方提醒用户
//! （用户 2026-12-02 决定：能提醒就不拒绝）；`key export` 照常写出并警告。这里只看文件系统类型，调用方在看权限位之前先问这里：
//! 在这类文件系统上权限位本来就不可信。
//!
//! 类型的依据：Linux 用 `statfs` 的 `f_type`（见 [`linux_magic`]）；macOS 用 `statfs` 的 `f_fstypename`
//! 与“忽略所有权”标志 `MNT_IGNORE_OWNERSHIP`；Windows 用卷的 `FILE_PERSISTENT_ACLS` 标志。

use std::fs;
use std::io;
use std::path::Path;

/// 文件系统能不能把访问限制到当前用户。后两种的参数是给人看的类型名。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccessControl {
    /// 有真实的访问控制。
    Enforced,
    /// 确知没有：权限位与属主来自挂载参数，介质上不存。
    Absent(&'static str),
    /// 无法确认：权限由用户态程序、远端服务器或挂载参数决定。
    Unverifiable(&'static str),
}

impl AccessControl {
    /// 只有确实有访问控制时为真；“无法确认”与“没有”同样对待。
    pub fn is_enforced(self) -> bool {
        matches!(self, Self::Enforced)
    }

    /// 给人看的说明，接在“所在的”之后读，如“密钥目录 F:\keys 所在的卷不支持访问控制（……）”。
    /// “确知没有”与“无法确认”说法不同：无法确认的不说成没有。
    pub fn describe(self) -> String {
        match self {
            Self::Enforced => "文件系统能限制访问".to_string(),
            Self::Absent(WINDOWS_NO_ACL) => {
                "卷不支持访问控制（如 FAT32、exFAT 格式的 U 盘、移动硬盘或存储卡）".to_string()
            }
            Self::Absent(MACOS_IGNORED_OWNERSHIP) => {
                "卷勾选了“忽略此宗卷上的所有权”，没有访问控制".to_string()
            }
            Self::Absent(kind) => {
                format!("文件系统（{kind}）没有访问控制，文件权限是挂载时统一设定的")
            }
            Self::Unverifiable(kind) => format!(
                "文件系统（{kind}）能否限制访问无法确认，谁能读取由文件服务器、驱动程序或挂载方式决定"
            ),
        }
    }
}

/// 路径所在文件系统的访问控制（跟随符号链接；路径须存在）。
pub fn access_control(path: &Path) -> io::Result<AccessControl> {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(forced) = test_hooks::forced_for_path(path) {
        return Ok(forced);
    }
    #[cfg(windows)]
    {
        Ok(if crate::win::volume_supports_acls(path)? {
            AccessControl::Enforced
        } else {
            AccessControl::Absent(WINDOWS_NO_ACL)
        })
    }
    #[cfg(target_os = "linux")]
    {
        Ok(classify_linux_magic(crate::unix::statfs_type(path)?))
    }
    #[cfg(target_os = "macos")]
    {
        let (name, flags) = crate::unix::statfs_name_and_flags(path)?;
        Ok(classify_macos(&name, flags & MNT_IGNORE_OWNERSHIP != 0))
    }
    #[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
    {
        let _ = path;
        Ok(AccessControl::Unverifiable(UNKNOWN_PLATFORM))
    }
}

/// 路径所在文件系统的访问控制；路径还不存在时看最近的已存在上级（还不存在的上级不可能是挂载点，
/// 所以将来建出来的目录一定落在这个上级所在的文件系统上）。跟随符号链接；一个已存在的上级都没有时返回 `NotFound`。
///
/// `doctor` 在密钥目录、数据目录建出来之前用它预先判断，让用户在 `init` 之前就看到提醒。
pub fn access_control_at(path: &Path) -> io::Result<AccessControl> {
    let existing = path
        .ancestors()
        .map(|ancestor| {
            if ancestor.as_os_str().is_empty() {
                Path::new(".")
            } else {
                ancestor
            }
        })
        .find(|ancestor| fs::symlink_metadata(ancestor).is_ok())
        .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
    access_control(existing)
}

/// 已打开对象所在文件系统的访问控制（`fstatfs`）：判定的是这个句柄真正指向的对象，不受路径被替换的影响。
#[cfg(unix)]
pub(crate) fn access_control_of(file: &std::fs::File) -> io::Result<AccessControl> {
    #[cfg(any(test, feature = "test-support"))]
    if let Some(forced) = test_hooks::forced_for_handle() {
        return Ok(forced);
    }
    #[cfg(target_os = "linux")]
    {
        Ok(classify_linux_magic(crate::unix::fstatfs_type(file)?))
    }
    #[cfg(target_os = "macos")]
    {
        let (name, flags) = crate::unix::fstatfs_name_and_flags(file)?;
        Ok(classify_macos(&name, flags & MNT_IGNORE_OWNERSHIP != 0))
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = file;
        Ok(AccessControl::Unverifiable(UNKNOWN_PLATFORM))
    }
}

/// 能限制访问的本机位置，给提醒里的消除办法用，接在“在”之后、“上新建一个目录”之前读。
/// 只举本平台判为有访问控制的类型（Unix 上不建议 NTFS：ntfs3 本身也无法确认）。
pub fn local_volume_hint() -> &'static str {
    if cfg!(windows) {
        "本机 NTFS 磁盘（如 C 盘）"
    } else if cfg!(target_os = "macos") {
        "本机 APFS 磁盘（不是 U 盘、移动硬盘或网络共享）"
    } else {
        "本机 ext4、XFS、Btrfs 等文件系统（不是 U 盘或网络共享；df -T <目录> 可以查看目录所在的文件系统）"
    }
}

/// Windows 上不支持 ACL 的卷的说明。
#[cfg_attr(not(windows), allow(dead_code))]
const WINDOWS_NO_ACL: &str = "不支持 ACL 的卷，如 FAT32、exFAT";

/// macOS 上勾选了“忽略此宗卷上的所有权”的卷。
const MACOS_IGNORED_OWNERSHIP: &str = "忽略所有权的卷";

/// 既不是 Linux 也不是 macOS 的 Unix：没有判定依据，按无法确认处理。
#[cfg_attr(
    not(all(unix, not(any(target_os = "linux", target_os = "macos")))),
    allow(dead_code)
)]
const UNKNOWN_PLATFORM: &str = "这个系统上无法识别的类型";

/// Linux `statfs` 的 `f_type`（只看低 32 位）。
///
/// 出处：
/// - 多数取自内核头文件 `linux/magic.h`（Ubuntu 26.04 的 linux-libc-dev 7.0.0-38）。
/// - 不在其中的五个，从内核模块的反汇编核对了 `s_magic` 的赋值（2026-12-01，Ubuntu 26.04 测试机的内核 7.0、
///   Ubuntu 24.04 测试机的内核 6.8）：`NTFS3`、`HFS`、`HFSPLUS`、`VBOXSF` 来自内核 7.0 的模块，`NTFS_OLD` 来自内核 6.8 的旧 ntfs 模块。
/// - `BEFS`、`OMFS`、`ORANGEFS` 也不在 `magic.h` 里：2026-12-02 在 Ubuntu 26.04 测试机（内核 7.0）上反汇编对应模块核对，
///   befs、omfs 是 `statfs` 写入 `f_type` 的立即数，orangefs 是 `orangefs_get_tree` 写入 `s_magic`、`statfs` 再原样拷给 `f_type`；
///   befs 另见 statfs(2) 手册的类型表。
/// - 不在内核源码树里的五个（`PRL_FS`、`VMHGFS`、`LUSTRE`、`GPFS`、`BEEGFS`）取自 GNU coreutils `src/stat.c` 的
///   `human_fstype`（coreutils 标为 remote），并在 Ubuntu 26.04 的 GNU coreutils 9.7（`gnustat`）二进制里找到了同样的立即数与类型名。
pub mod linux_magic {
    /// `MSDOS_SUPER_MAGIC`：msdos 与 vfat 共用。
    pub const MSDOS: u64 = 0x4d44;
    /// `EXFAT_SUPER_MAGIC`：内核 exfat 驱动（5.7 起）。
    pub const EXFAT: u64 = 0x2011_bab0;
    /// 旧的内核 ntfs 驱动（`NTFS_SB_MAGIC`，6.9 起移除）。不在 `magic.h` 里。
    pub const NTFS_OLD: u64 = 0x5346_544e;
    /// `HFS_SUPER_MAGIC`。不在 `magic.h` 里。
    pub const HFS: u64 = 0x4244;
    /// VirtualBox 共享文件夹（`VBOXSF_SUPER_MAGIC`）。不在 `magic.h` 里。
    pub const VBOXSF: u64 = 0x786f_4256;
    /// `OMFS_MAGIC`（omfs）。不在 `magic.h` 里。
    pub const OMFS: u64 = 0xc299_3d87;
    /// `FUSE_SUPER_MAGIC`：fuse 与 fuseblk 共用，virtiofs 也是它。
    pub const FUSE: u64 = 0x6573_5546;
    /// ntfs3 驱动（5.15 起）。不在 `magic.h` 里。
    pub const NTFS3: u64 = 0x7366_746e;
    /// `HFSPLUS_SUPER_MAGIC`。不在 `magic.h` 里。
    pub const HFSPLUS: u64 = 0x482b;
    /// `UDF_SUPER_MAGIC`。
    pub const UDF: u64 = 0x1501_3346;
    /// `ISOFS_SUPER_MAGIC`（iso9660）。
    pub const ISOFS: u64 = 0x9660;
    /// `HPFS_SUPER_MAGIC`。
    pub const HPFS: u64 = 0xf995_e849;
    /// `ADFS_SUPER_MAGIC`。
    pub const ADFS: u64 = 0xadf5;
    /// `AFFS_SUPER_MAGIC`。
    pub const AFFS: u64 = 0xadff;
    /// `BEFS_SUPER_MAGIC`（befs）。不在 `magic.h` 里。
    pub const BEFS: u64 = 0x4246_5331;
    /// `V9FS_MAGIC`（9p；WSL 的 `/mnt/c` 也是它）。
    pub const V9FS: u64 = 0x0102_1997;
    /// `NFS_SUPER_MAGIC`。
    pub const NFS: u64 = 0x6969;
    /// `SMB_SUPER_MAGIC`（旧 smbfs）。
    pub const SMB: u64 = 0x517b;
    /// `CIFS_SUPER_MAGIC`。
    pub const CIFS: u64 = 0xff53_4d42;
    /// `SMB2_SUPER_MAGIC`。
    pub const SMB2: u64 = 0xfe53_4d42;
    /// `CEPH_SUPER_MAGIC`。
    pub const CEPH: u64 = 0x00c3_6400;
    /// `CODA_SUPER_MAGIC`。
    pub const CODA: u64 = 0x7375_7245;
    /// `AFS_SUPER_MAGIC`（kAFS）。
    pub const AFS: u64 = 0x5346_414f;
    /// `AFS_FS_MAGIC`。
    pub const AFS_FS: u64 = 0x6b41_4653;
    /// `ORANGEFS_SUPER_MAGIC`。不在 `magic.h` 里。
    pub const ORANGEFS: u64 = 0x2003_0528;
    /// Lustre（coreutils 的 `S_MAGIC_LUSTRE`）。不在内核源码树里。
    pub const LUSTRE: u64 = 0x0bd0_0bd0;
    /// IBM Storage Scale / GPFS（coreutils 的 `S_MAGIC_GPFS`）。不在内核源码树里。
    pub const GPFS: u64 = 0x4750_4653;
    /// BeeGFS，旧名 FhGFS（coreutils 的 `S_MAGIC_FHGFS`）。不在内核源码树里。
    pub const BEEGFS: u64 = 0x1983_0326;
    /// Parallels 共享文件夹 prl_fs（coreutils 的 `S_MAGIC_PRL_FS`）。不在内核源码树里。
    pub const PRL_FS: u64 = 0x7c7c_6673;
    /// VMware 的旧共享文件夹模块 vmhgfs（coreutils 的 `S_MAGIC_VMHGFS`）。不在内核源码树里。
    pub const VMHGFS: u64 = 0xbacb_acbc;
}

/// 按 Linux `statfs` 的 `f_type` 判定。所有平台都编译，便于在任何开发机上做表驱动的单元测试。
///
/// - 确知没有：vfat / msdos、exfat、旧 ntfs 驱动、hfs、vboxsf、omfs。权限位与属主只来自挂载参数（`uid`、`gid`、`umask` 等）。
/// - 无法确认：FUSE（含 fuseblk、virtiofs：exfat-fuse、ntfs-3g、sshfs 等，权限位由用户态程序给出，没有 `default_permissions`
///   时内核不检查）；ntfs3（Windows ACL 与 Unix 权限位的对应取决于挂载选项）；hfsplus（介质上存权限，但 macOS 的外置盘常
///   忽略所有权，Linux 上没有权限信息的文件按挂载参数）；udf（挂载参数可以覆盖介质上的属主与权限）；iso9660（只读，没有
///   Rock Ridge 时权限来自挂载参数）；hpfs、adfs、affs、befs（介质上的属性与挂载参数一起决定）；9p（宿主机按它的安全模型处理）；
///   nfs（服务器执行权限，`AUTH_SYS` 下 uid 由客户端自报，内容经网络传输）；smb / cifs（权限位多由挂载参数 `file_mode`、
///   `dir_mode` 给出，服务器按挂载凭据执行）；ceph、coda、afs、orangefs、lustre、gpfs、beegfs（网络与集群文件系统）；
///   prl_fs、vmhgfs（虚拟机的共享文件夹，权限由宿主机与挂载参数决定）。
/// - 其余（ext2/3/4、xfs、btrfs、f2fs、tmpfs、overlayfs、ecryptfs、bcachefs 等）按有访问控制处理，再看权限位与属主。
pub fn classify_linux_magic(f_type: u64) -> AccessControl {
    use linux_magic as m;
    match f_type & 0xFFFF_FFFF {
        m::MSDOS => AccessControl::Absent("vfat / msdos"),
        m::EXFAT => AccessControl::Absent("exfat"),
        m::NTFS_OLD => AccessControl::Absent("ntfs（旧内核驱动）"),
        m::HFS => AccessControl::Absent("hfs"),
        m::VBOXSF => AccessControl::Absent("vboxsf"),
        m::OMFS => AccessControl::Absent("omfs"),
        m::FUSE => AccessControl::Unverifiable("FUSE（含 fuseblk、virtiofs）"),
        m::NTFS3 => AccessControl::Unverifiable("ntfs3"),
        m::HFSPLUS => AccessControl::Unverifiable("hfsplus"),
        m::UDF => AccessControl::Unverifiable("udf"),
        m::ISOFS => AccessControl::Unverifiable("iso9660"),
        m::HPFS => AccessControl::Unverifiable("hpfs"),
        m::ADFS => AccessControl::Unverifiable("adfs"),
        m::AFFS => AccessControl::Unverifiable("affs"),
        m::BEFS => AccessControl::Unverifiable("befs"),
        m::V9FS => AccessControl::Unverifiable("9p"),
        m::NFS => AccessControl::Unverifiable("nfs"),
        m::SMB | m::CIFS | m::SMB2 => AccessControl::Unverifiable("smb / cifs"),
        m::CEPH => AccessControl::Unverifiable("ceph"),
        m::CODA => AccessControl::Unverifiable("coda"),
        m::AFS | m::AFS_FS => AccessControl::Unverifiable("afs"),
        m::ORANGEFS => AccessControl::Unverifiable("orangefs"),
        m::LUSTRE => AccessControl::Unverifiable("lustre"),
        m::GPFS => AccessControl::Unverifiable("gpfs"),
        m::BEEGFS => AccessControl::Unverifiable("beegfs"),
        m::PRL_FS => AccessControl::Unverifiable("prl_fs（Parallels 共享文件夹）"),
        m::VMHGFS => AccessControl::Unverifiable("vmhgfs（VMware 共享文件夹）"),
        _ => AccessControl::Enforced,
    }
}

/// macOS `<sys/mount.h>` 的 `MNT_IGNORE_OWNERSHIP`（与 libc crate 的值相同）：卷上的属主被忽略，所有文件都显示为当前用户所有。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const MNT_IGNORE_OWNERSHIP: u32 = 0x0020_0000;

/// 按 macOS `statfs` 的 `f_fstypename` 与“忽略所有权”标志判定。所有平台都编译，便于单元测试。
///
/// - 卷勾选了“忽略此宗卷上的所有权”（外置盘常见）：不论类型，确知没有。
/// - 确知没有：msdos（FAT 系列）、exfat、ntfs（系统自带的只读驱动）。
/// - 无法确认：smbfs、nfs、afpfs、webdav（网络）；cd9660、udf（光盘格式）；macfuse、osxfuse（macFUSE 的两代名字）。
/// - 其余（apfs、hfs 等）按有访问控制处理。
///
/// macOS 没有实机：这里只做到类型检查与纯函数测试。
pub fn classify_macos(fstypename: &str, ignore_ownership: bool) -> AccessControl {
    if ignore_ownership {
        return AccessControl::Absent(MACOS_IGNORED_OWNERSHIP);
    }
    match fstypename {
        "msdos" => AccessControl::Absent("msdos"),
        "exfat" => AccessControl::Absent("exfat"),
        "ntfs" => AccessControl::Absent("ntfs"),
        "smbfs" => AccessControl::Unverifiable("smbfs"),
        "nfs" => AccessControl::Unverifiable("nfs"),
        "afpfs" => AccessControl::Unverifiable("afpfs"),
        "webdav" => AccessControl::Unverifiable("webdav"),
        "cd9660" => AccessControl::Unverifiable("cd9660"),
        "udf" => AccessControl::Unverifiable("udf"),
        "macfuse" | "osxfuse" => AccessControl::Unverifiable("macFUSE"),
        _ => AccessControl::Enforced,
    }
}

/// 测试挂钩：让当前线程看到的文件系统判定固定为某个值，在任何开发机上测“不能限制访问”的流程。
///
/// 本 crate 的单元测试，以及开了 `test-support` 特性的构建（clairmap-core 的测试经它测初始化、导入与 `doctor`）里才有；
/// 只经函数调用设置、只对当前线程生效，守卫释放时恢复。发布构建里没有它（`cargo xtask arch` 检查特性只在测试里启用）。
#[cfg(any(test, feature = "test-support"))]
pub mod test_hooks {
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};

    use super::AccessControl;

    /// 固定的判定与它的范围：`None` 表示全部路径与句柄，`Some(根)` 表示只管这个根与它下面的路径。
    type Forcing = (AccessControl, Option<PathBuf>);

    thread_local! {
        static FORCED: RefCell<Option<Forcing>> = const { RefCell::new(None) };
    }

    /// 守卫：存活期间当前线程的判定固定为设定的值，释放时恢复。
    #[must_use = "守卫一释放，判定就恢复"]
    pub struct Forced(());

    impl Drop for Forced {
        fn drop(&mut self) {
            FORCED.with(|cell| *cell.borrow_mut() = None);
        }
    }

    /// 当前线程的全部判定（按路径与按句柄）一律是 `control`。
    pub fn force(control: AccessControl) -> Forced {
        FORCED.with(|cell| *cell.borrow_mut() = Some((control, None)));
        Forced(())
    }

    /// 只有按路径判定、且路径是 `root` 或在它下面时才是 `control`（按句柄的判定不受影响）：
    /// 测“只有密钥目录（或只有数据目录）在这类位置上”的情形。
    pub fn force_under(root: &Path, control: AccessControl) -> Forced {
        FORCED.with(|cell| *cell.borrow_mut() = Some((control, Some(root.to_path_buf()))));
        Forced(())
    }

    pub(super) fn forced_for_path(path: &Path) -> Option<AccessControl> {
        FORCED.with(|cell| match &*cell.borrow() {
            Some((control, None)) => Some(*control),
            Some((control, Some(root))) if path.starts_with(root) => Some(*control),
            _ => None,
        })
    }

    #[cfg(unix)]
    pub(super) fn forced_for_handle() -> Option<AccessControl> {
        FORCED.with(|cell| match &*cell.borrow() {
            Some((control, None)) => Some(*control),
            _ => None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 真实魔数的表驱动测试：每一项都写出类型名与出处里的值，不依赖测试机上有没有这类卷。
    // REQ: SEC-014
    #[test]
    fn sec_014_linux_magic_numbers_are_classified_by_the_documented_table() {
        let absent: [(u64, &str); 6] = [
            (0x4d44, "vfat / msdos"),
            (0x2011_bab0, "exfat"),
            (0x5346_544e, "ntfs（旧内核驱动）"),
            (0x4244, "hfs"),
            (0x786f_4256, "vboxsf"),
            (0xc299_3d87, "omfs"),
        ];
        for (magic, kind) in absent {
            assert_eq!(
                classify_linux_magic(magic),
                AccessControl::Absent(kind),
                "{magic:#x}"
            );
        }
        let unverifiable: [(u64, &str); 26] = [
            (0x6573_5546, "FUSE（含 fuseblk、virtiofs）"),
            (0x7366_746e, "ntfs3"),
            (0x482b, "hfsplus"),
            (0x1501_3346, "udf"),
            (0x9660, "iso9660"),
            (0xf995_e849, "hpfs"),
            (0xadf5, "adfs"),
            (0xadff, "affs"),
            (0x4246_5331, "befs"),
            (0x0102_1997, "9p"),
            (0x6969, "nfs"),
            (0x517b, "smb / cifs"),
            (0xff53_4d42, "smb / cifs"),
            (0xfe53_4d42, "smb / cifs"),
            (0x00c3_6400, "ceph"),
            (0x7375_7245, "coda"),
            (0x5346_414f, "afs"),
            (0x6b41_4653, "afs"),
            (0x2003_0528, "orangefs"),
            (0x0bd0_0bd0, "lustre"),
            (0x4750_4653, "gpfs"),
            (0x1983_0326, "beegfs"),
            (0x7c7c_6673, "prl_fs（Parallels 共享文件夹）"),
            (0xbacb_acbc, "vmhgfs（VMware 共享文件夹）"),
            // f_type 在部分平台是有符号的：只看低 32 位。
            (0xffff_ffff_6573_5546, "FUSE（含 fuseblk、virtiofs）"),
            (0xffff_ffff_f995_e849, "hpfs"),
        ];
        for (magic, kind) in unverifiable {
            assert_eq!(
                classify_linux_magic(magic),
                AccessControl::Unverifiable(kind),
                "{magic:#x}"
            );
        }
        assert_eq!(
            classify_linux_magic(0xffff_ffff_0000_4d44),
            AccessControl::Absent("vfat / msdos"),
            "只看低 32 位"
        );
        // 本机文件系统（magic.h）：ext2/3/4、xfs、btrfs、f2fs、tmpfs、ramfs、overlayfs、ecryptfs、bcachefs、squashfs、erofs。
        for enforced in [
            0xef53u64,
            0x5846_5342,
            0x9123_683e,
            0xf2f5_2010,
            0x0102_1994,
            0x8584_58f6,
            0x794c_7630,
            0xf15f,
            0xca45_1a4e,
            0x7371_7368,
            0xe0f5_e1e2,
        ] {
            assert_eq!(
                classify_linux_magic(enforced),
                AccessControl::Enforced,
                "{enforced:#x}"
            );
        }
    }

    /// 常量与表一致（防止改了常量忘了改表，或反过来）。
    // REQ: SEC-014
    #[test]
    fn sec_014_every_listed_linux_magic_is_not_enforced_and_constants_are_distinct() {
        use linux_magic as m;
        let all = [
            m::MSDOS,
            m::EXFAT,
            m::NTFS_OLD,
            m::HFS,
            m::VBOXSF,
            m::OMFS,
            m::FUSE,
            m::NTFS3,
            m::HFSPLUS,
            m::UDF,
            m::ISOFS,
            m::HPFS,
            m::ADFS,
            m::AFFS,
            m::BEFS,
            m::V9FS,
            m::NFS,
            m::SMB,
            m::CIFS,
            m::SMB2,
            m::CEPH,
            m::CODA,
            m::AFS,
            m::AFS_FS,
            m::ORANGEFS,
            m::LUSTRE,
            m::GPFS,
            m::BEEGFS,
            m::PRL_FS,
            m::VMHGFS,
        ];
        let mut seen = std::collections::HashSet::new();
        for magic in all {
            assert!(seen.insert(magic), "重复的魔数 {magic:#x}");
            assert!(magic <= 0xFFFF_FFFF, "{magic:#x}");
            assert!(!classify_linux_magic(magic).is_enforced(), "{magic:#x}");
        }
    }

    // REQ: SEC-014
    #[test]
    fn sec_014_macos_type_names_and_ignored_ownership_are_classified() {
        for (name, kind) in [("msdos", "msdos"), ("exfat", "exfat"), ("ntfs", "ntfs")] {
            assert_eq!(classify_macos(name, false), AccessControl::Absent(kind));
        }
        for (name, kind) in [
            ("smbfs", "smbfs"),
            ("nfs", "nfs"),
            ("afpfs", "afpfs"),
            ("webdav", "webdav"),
            ("cd9660", "cd9660"),
            ("udf", "udf"),
            ("macfuse", "macFUSE"),
            ("osxfuse", "macFUSE"),
        ] {
            assert_eq!(
                classify_macos(name, false),
                AccessControl::Unverifiable(kind)
            );
        }
        for name in ["apfs", "hfs"] {
            assert_eq!(
                classify_macos(name, false),
                AccessControl::Enforced,
                "{name}"
            );
            assert_eq!(
                classify_macos(name, true),
                AccessControl::Absent(MACOS_IGNORED_OWNERSHIP),
                "外置盘勾选“忽略所有权”时权限位不起作用：{name}"
            );
        }
        // 名字区分大小写，与系统返回的一致。
        assert_eq!(classify_macos("MSDOS", false), AccessControl::Enforced);
    }

    /// 说明文字：确知没有的说“没有访问控制”，无法确认的说“无法确认”，不把无法确认说成没有；类型名出现在文字里。
    /// 文字接在“所在的”之后读，所以自己不以“所在的”开头。
    // REQ: SEC-002
    #[test]
    fn sec_002_descriptions_tell_absent_from_unverifiable() {
        let windows = AccessControl::Absent(WINDOWS_NO_ACL).describe();
        assert!(
            windows.contains("不支持访问控制") && windows.contains("FAT32"),
            "{windows}"
        );
        for control in [
            AccessControl::Enforced,
            AccessControl::Absent(WINDOWS_NO_ACL),
            AccessControl::Absent("exfat"),
            AccessControl::Unverifiable("nfs"),
        ] {
            assert!(!control.describe().starts_with("所在"), "{control:?}");
        }
        let absent = AccessControl::Absent("vfat / msdos").describe();
        assert!(
            absent.contains("vfat / msdos") && absent.contains("没有访问控制"),
            "{absent}"
        );
        assert!(!absent.contains("无法确认"), "{absent}");
        let unverifiable = AccessControl::Unverifiable("nfs").describe();
        assert!(
            unverifiable.contains("nfs") && unverifiable.contains("无法确认"),
            "{unverifiable}"
        );
        assert!(
            !unverifiable.contains("没有访问控制"),
            "无法确认的不能说成没有：{unverifiable}"
        );
        let ignored = AccessControl::Absent(MACOS_IGNORED_OWNERSHIP).describe();
        assert!(ignored.contains("忽略此宗卷上的所有权"), "{ignored}");
        let hint = local_volume_hint();
        assert!(hint.starts_with("本机"), "{hint}");
        if cfg!(windows) {
            assert!(hint.contains("NTFS"), "{hint}");
        } else {
            assert!(
                !hint.contains("NTFS"),
                "Unix 上不能建议 NTFS（ntfs3 本身也无法确认）：{hint}"
            );
        }
    }

    /// 还不存在的路径按最近的已存在上级判定；一个已存在的上级都没有时报 `NotFound`。
    // REQ: SEC-002
    #[test]
    fn sec_002_missing_paths_are_judged_by_their_nearest_existing_ancestor() {
        let temp = std::env::temp_dir();
        let missing = temp.join(format!("clairmap-platform-at-{}", std::process::id()));
        let deep = missing.join("a").join("b").join("keys");
        assert_eq!(
            access_control_at(&deep).expect("按临时目录判定"),
            access_control(&temp).expect("临时目录的判定")
        );
        let _forced = test_hooks::force_under(&temp, AccessControl::Unverifiable("nfs"));
        assert_eq!(
            access_control_at(&deep).expect("判定"),
            AccessControl::Unverifiable("nfs"),
            "判定的是最近的已存在上级"
        );
    }

    #[test]
    fn sec_002_the_test_hook_only_lasts_while_its_guard_lives_and_respects_its_root() {
        let path = std::env::temp_dir();
        let real = access_control(&path).expect("临时目录的判定");
        {
            let _forced = test_hooks::force(AccessControl::Unverifiable("nfs"));
            assert_eq!(
                access_control(&path).expect("判定"),
                AccessControl::Unverifiable("nfs")
            );
        }
        assert_eq!(access_control(&path).expect("判定"), real);
        {
            let elsewhere = path.join("clairmap-platform-hook-root");
            let _forced = test_hooks::force_under(&elsewhere, AccessControl::Absent("exfat"));
            assert_eq!(
                access_control(&path).expect("判定"),
                real,
                "范围之外不受影响"
            );
            assert_eq!(
                test_hooks::forced_for_path(&elsewhere.join("keys")),
                Some(AccessControl::Absent("exfat"))
            );
        }
        assert_eq!(access_control(&path).expect("判定"), real);
    }
}
