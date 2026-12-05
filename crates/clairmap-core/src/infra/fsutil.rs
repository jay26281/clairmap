//! 文件系统错误的共享判定：`keystore`（密钥文件的硬链接发布）与 `vault`（对象的硬链接发布）共用，避免两处各写一份而漂移。

use std::io;

/// 硬链接失败是否因为“这个文件系统不支持硬链接”。其余错误（权限、磁盘满、共享冲突、路径不存在……）一概不算。
///
/// 为真时调用方才可以降级为非原子的发布（密钥文件：直接新建；对象：检查后 `rename`）；其他错误一律原样返回，
/// 不悄悄降级。
pub(crate) fn hard_link_unsupported(error: &io::Error) -> bool {
    if matches!(
        error.kind(),
        io::ErrorKind::Unsupported | io::ErrorKind::CrossesDevices
    ) {
        return true;
    }
    match error.raw_os_error() {
        // Windows：ERROR_INVALID_FUNCTION（FAT32、exFAT 等卷）、ERROR_NOT_SUPPORTED（部分网络共享）。
        #[cfg(windows)]
        Some(1 | 50) => true,
        // Unix：EPERM。Linux 用它表示“该文件系统不支持创建硬链接”（FAT、部分 FUSE 与网络文件系统）。
        #[cfg(unix)]
        Some(1) => true,
        _ => false,
    }
}
