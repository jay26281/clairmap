//! Landlock 规则集（规范第 4.6 节第 4 步、第 3.3 节）：按 ABI 给出要管控的访问权位，按读白名单给出路径规则。
//!
//! 位的取值与内核 uapi（`linux/landlock.h`）一致，各 ABI 的全集与 `landlock` crate 0.4.8 的 `from_all` 相同
//! （Linux 上的测试逐个 ABI 核对）。这里是纯数据，打开路径、建规则集、施加都由 L1 在 `sandbox_unix.rs` 里做。

use std::path::Path;

use super::{
    LANDLOCK_ACCESS_FS_EXECUTE, LANDLOCK_ACCESS_FS_IOCTL_DEV, LANDLOCK_ACCESS_FS_READ_DIR,
    LANDLOCK_ACCESS_FS_READ_FILE, LANDLOCK_ACCESS_FS_REFER, LANDLOCK_ACCESS_FS_RESOLVE_UNIX,
    LANDLOCK_ACCESS_FS_TRUNCATE, LANDLOCK_ACCESS_NET_BIND_TCP, LANDLOCK_ACCESS_NET_BIND_UDP,
    LANDLOCK_ACCESS_NET_CONNECT_SEND_UDP, LANDLOCK_ACCESS_NET_CONNECT_TCP,
    LANDLOCK_RESTRICT_SELF_TSYNC, LANDLOCK_SCOPE_ABSTRACT_UNIX_SOCKET, LANDLOCK_SCOPE_SIGNAL,
    LandlockRules, PathRule, RulesError,
};

/// 本文件知道的最高 Landlock ABI（内核 7.2）。更高的 ABI 按它处理，见 [`build`]。
pub const MAX_KNOWN_ABI: u8 = 10;

/// ABI 1 起就有的 13 项文件访问权：`EXECUTE` 到 `MAKE_SYM`，位 0 到 12。
const FS_V1: u64 = (1 << 13) - 1;

/// 该 ABI 的全部文件访问权（`LANDLOCK_ACCESS_FS_*`）。
/// ABI 2 加 `REFER`，3 加 `TRUNCATE`，5 加 `IOCTL_DEV`，9 加 `RESOLVE_UNIX`；4、6、7、8 不加文件权限。
pub(super) fn handled_fs(abi: u8) -> u64 {
    let mut bits = FS_V1;
    if abi >= 2 {
        bits |= LANDLOCK_ACCESS_FS_REFER;
    }
    if abi >= 3 {
        bits |= LANDLOCK_ACCESS_FS_TRUNCATE;
    }
    if abi >= 5 {
        bits |= LANDLOCK_ACCESS_FS_IOCTL_DEV;
    }
    if abi >= 9 {
        bits |= LANDLOCK_ACCESS_FS_RESOLVE_UNIX;
    }
    bits
}

/// 该 ABI 的全部网络访问权（`LANDLOCK_ACCESS_NET_*`）：ABI 4 起管 TCP 的 bind 与 connect，10 起加 UDP。
/// 只记录的加固项，不计入 N（规范第 3.7 节）；不加任何端口规则，所以是全部拒绝。
pub(super) fn handled_net(abi: u8) -> u64 {
    if abi < 4 {
        return 0;
    }
    let mut bits = LANDLOCK_ACCESS_NET_BIND_TCP | LANDLOCK_ACCESS_NET_CONNECT_TCP;
    if abi >= 10 {
        bits |= LANDLOCK_ACCESS_NET_BIND_UDP | LANDLOCK_ACCESS_NET_CONNECT_SEND_UDP;
    }
    bits
}

/// 该 ABI 的全部作用域限制（`LANDLOCK_SCOPE_*`）：ABI 6 起管抽象 Unix 套接字与向其他进程发信号。只记录的加固项。
pub(super) fn scoped(abi: u8) -> u64 {
    if abi < 6 {
        return 0;
    }
    LANDLOCK_SCOPE_ABSTRACT_UNIX_SOCKET | LANDLOCK_SCOPE_SIGNAL
}

/// `landlock_restrict_self` 的标志：ABI 8 起带“作用于全部线程”（硬性要求）。审计日志相关的标志保持内核缺省。
pub(super) fn restrict_flags(abi: u8) -> u32 {
    if abi >= 8 {
        LANDLOCK_RESTRICT_SELF_TSYNC
    } else {
        0
    }
}

/// 生成 Landlock 规则集（规范第 4.6 节第 4 步）。纯函数，不打开任何路径。
///
/// - `abi` 为 0 表示本机没有 Landlock：返回 [`RulesError::Unsupported`]（L1 这时不该调它，走仅锁死的 L1）。
/// - `abi` 高于本文件知道的最高版本（[`MAX_KNOWN_ABI`]）时按最高已知版本处理，`abi` 字段是实际使用的版本：
///   新 ABI 多出来的权限不是文件读写类（ABI 9 的路径式 Unix 连接、ABI 10 的 UDP 都由 seccomp 拒绝），
///   按已知版本施加仍然成立，调用方比对探测到的 ABI 与这个字段就能知道并提醒。
/// - `runtime_dir` 授读文件、读目录、执行；`read_files` 的每一项授读文件。路径原样给出，由施加的一方打开，
///   打不开时在那一步报错（相对路径、空路径都在那时失败，这里不替它判断）。
pub(super) fn build(
    abi: u8,
    runtime_dir: &Path,
    read_files: &[&Path],
) -> Result<LandlockRules, RulesError> {
    if abi == 0 {
        return Err(RulesError::Unsupported);
    }
    let abi = abi.min(MAX_KNOWN_ABI);
    let mut paths = Vec::with_capacity(read_files.len() + 1);
    paths.push(PathRule {
        path: runtime_dir.to_path_buf(),
        access: LANDLOCK_ACCESS_FS_READ_FILE
            | LANDLOCK_ACCESS_FS_READ_DIR
            | LANDLOCK_ACCESS_FS_EXECUTE,
    });
    paths.extend(read_files.iter().map(|file| PathRule {
        path: file.to_path_buf(),
        access: LANDLOCK_ACCESS_FS_READ_FILE,
    }));
    Ok(LandlockRules {
        abi,
        handled_fs: handled_fs(abi),
        handled_net: handled_net(abi),
        scoped: scoped(abi),
        restrict_flags: restrict_flags(abi),
        paths,
    })
}
