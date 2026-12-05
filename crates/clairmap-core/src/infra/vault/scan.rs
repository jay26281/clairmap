//! 暂存清扫与对象 ID 扫描。两者都只处理名称与形状完全符合的普通文件，不递归、不跟随链接，其余条目一律忽略。

use std::fs::{self, ReadDir};
use std::io;
use std::path::Path;
use std::time::{Duration, SystemTime};

use super::STAGING_SUFFIX;
use crate::infra::crypto::object::{OBJECT_ID_LEN, ObjectId};
use crate::infra::ids::is_uuid_v7;

/// 清扫 `staging/`：删除名称恰为 `<prefix><UUIDv7>.tmp` 的普通文件，且只删拿得到独占锁的（别的线程或进程仍在写的暂存文件
/// 持有锁，拿不到）。`older_than` 为 `Some` 时还要求修改时间早于它之前（导入的清扫）；为 `None` 时不看时间（子文件暂存的
/// 清扫）。返回删除的个数；`staging/` 读不了返回错误。
///
/// 导入用空前缀：`child-<UUIDv7>.tmp` 去掉后缀后不是 UUID，所以导入的清扫永远不碰子文件暂存；反之子文件的清扫只认
/// `child-` 前缀，不碰导入的暂存。
///
/// 目录项用 `file_type`（不跟随链接）判断是普通文件；符号链接、目录、其他名称的文件都不碰。
pub(super) fn sweep_staging(
    staging: &Path,
    prefix: &str,
    older_than: Option<Duration>,
) -> io::Result<u64> {
    let now = SystemTime::now();
    let mut removed = 0;
    for entry in fs::read_dir(staging)? {
        let Ok(entry) = entry else {
            continue;
        };
        let name = entry.file_name();
        let is_temp_name = name
            .to_str()
            .and_then(|name| name.strip_prefix(prefix))
            .and_then(|name| name.strip_suffix(STAGING_SUFFIX))
            .is_some_and(is_uuid_v7);
        if !is_temp_name || !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let path = entry.path();
        if let Some(older_than) = older_than {
            let age = fs::symlink_metadata(&path)
                .and_then(|meta| meta.modified())
                .map(|modified| now.duration_since(modified).unwrap_or(Duration::ZERO));
            if !age.is_ok_and(|age| age >= older_than) {
                continue;
            }
        }
        // 先取锁：拿不到说明有人正在写它。拿到之后在持锁状态下删除（Unix 与 Windows 都允许删除已打开的文件）。
        let Ok(file) = fs::OpenOptions::new().write(true).open(&path) else {
            continue;
        };
        if file.try_lock().is_err() {
            continue;
        }
        if fs::remove_file(&path).is_ok() {
            removed += 1;
        }
        drop(file);
    }
    Ok(removed)
}

/// 惰性遍历 `objects/ab/cd/<64 位十六进制>`：逐层读目录，只产出名称是 64 位小写十六进制、且前两字节与所在分片目录一致的
/// 普通文件。内存只有三个打开的目录句柄。
pub(super) struct IdScan {
    /// 打开 `objects/` 的失败（只产出一次）。
    pending_error: Option<io::Error>,
    top: Option<ReadDir>,
    mid: Option<(ReadDir, u8)>,
    leaf: Option<(ReadDir, [u8; 2])>,
}

impl IdScan {
    pub(super) fn new(objects: &Path) -> Self {
        match fs::read_dir(objects) {
            Ok(top) => Self {
                pending_error: None,
                top: Some(top),
                mid: None,
                leaf: None,
            },
            Err(error) => Self {
                pending_error: Some(error),
                top: None,
                mid: None,
                leaf: None,
            },
        }
    }
}

/// 两个十六进制字符（小写）的目录名对应的字节。
fn shard_byte(name: &std::ffi::OsStr) -> Option<u8> {
    let name = name.to_str()?;
    if name.len() != 2 || !name.bytes().all(is_lower_hex) {
        return None;
    }
    u8::from_str_radix(name, 16).ok()
}

fn is_lower_hex(byte: u8) -> bool {
    matches!(byte, b'0'..=b'9' | b'a'..=b'f')
}

/// 64 位小写十六进制的对象文件名对应的对象 ID。
fn object_id_from_name(name: &std::ffi::OsStr) -> Option<ObjectId> {
    let name = name.to_str()?;
    if name.len() != OBJECT_ID_LEN * 2 || !name.bytes().all(is_lower_hex) {
        return None;
    }
    let mut id = [0u8; OBJECT_ID_LEN];
    for (index, byte) in id.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&name[2 * index..2 * index + 2], 16).ok()?;
    }
    Some(ObjectId(id))
}

impl Iterator for IdScan {
    type Item = io::Result<ObjectId>;

    fn next(&mut self) -> Option<Self::Item> {
        if let Some(error) = self.pending_error.take() {
            return Some(Err(error));
        }
        loop {
            if let Some((entries, prefix)) = &mut self.leaf {
                match entries.next() {
                    Some(Ok(entry)) => {
                        let is_file = entry.file_type().is_ok_and(|kind| kind.is_file());
                        if let Some(id) = object_id_from_name(&entry.file_name())
                            && is_file
                            && id.0[..2] == prefix[..]
                        {
                            return Some(Ok(id));
                        }
                    }
                    Some(Err(error)) => return Some(Err(error)),
                    None => self.leaf = None,
                }
                continue;
            }
            if let Some((entries, first)) = &mut self.mid {
                let first = *first;
                match entries.next() {
                    Some(Ok(entry)) => {
                        let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
                        if let Some(second) = shard_byte(&entry.file_name())
                            && is_dir
                        {
                            match fs::read_dir(entry.path()) {
                                Ok(entries) => self.leaf = Some((entries, [first, second])),
                                Err(error) => return Some(Err(error)),
                            }
                        }
                    }
                    Some(Err(error)) => return Some(Err(error)),
                    None => self.mid = None,
                }
                continue;
            }
            let entries = self.top.as_mut()?;
            match entries.next() {
                Some(Ok(entry)) => {
                    let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
                    if let Some(first) = shard_byte(&entry.file_name())
                        && is_dir
                    {
                        match fs::read_dir(entry.path()) {
                            Ok(entries) => self.mid = Some((entries, first)),
                            Err(error) => return Some(Err(error)),
                        }
                    }
                }
                Some(Err(error)) => return Some(Err(error)),
                None => self.top = None,
            }
        }
    }
}
