//! 主密钥的导出与导入：密钥文件这一层（SEC-014；ADR-0033 第 5 节，决策 D39）。
//!
//! - 导出：[`stage_export`] 在目标所在目录写一个私有的临时文件（内容与 `master.key` 同一种格式），
//!   [`StagedExport::publish`] 再把它发布为目标文件（硬链接，目标已存在则失败、绝不覆盖；卷不支持硬链接时退回直接新建）。
//!   两步之间由调用方提交 `key_export` 审计事件（先审计后出效果）。
//! - 导入：[`install_master_key`] 先写待补记标记 `key-import.pending`、后发布 `master.key`，
//!   所以不会出现“密钥装上了却没有标记”。已有同一把主密钥的标记时沿用它。
//! - 待补记标记：[`read_import_marker`]、[`remove_import_marker`]。标记只有格式版本、`key_id`、导入时间与执行导入的入口
//!   （`via`，较早的标记没有），不含秘密；与 `master.key` 一样只授当前用户。
//!
//! 何时补记、补记之前查重、导入之前核对数据，由运行时负责（`runtime/key_transfer.rs`）。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use clairmap_contracts::audit::Via;
use clairmap_contracts::keystore::{KEY_IMPORT_PENDING_VERSION, KeyImportPending};
use clairmap_platform::AccessControl;
use zeroize::Zeroizing;

use super::derive::is_key_id;
use super::error::KeyError;
use super::files::{
    Access, Home, create_temp_beside, publish_new_private_file, publish_staged_reporting,
    read_key_file, write_and_sync,
};
use super::master::{
    MASTER_KEY_FILE, MasterKey, key_file_bytes, prepare_new_key_dir, read_master_key_file, weaker,
};

/// 密钥目录里主密钥导入的待补记标记的文件名。
pub(crate) const KEY_IMPORT_PENDING_FILE: &str = "key-import.pending";

const MARKER_WHAT: &str = "主密钥导入的待补记标记";
const MASTER_KEY_WHAT: &str = "主密钥文件";
const EXPORT_WHAT: &str = "主密钥导出文件";

/// 导入时间的写法：RFC 3339 UTC 毫秒，固定 24 个字符（`YYYY-MM-DDTHH:MM:SS.mmmZ`）。它要进审计事件的 `detail`，所以只认这一种形状。
fn is_imported_at(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 24
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            4 | 7 => *byte == b'-',
            10 => *byte == b'T',
            13 | 16 => *byte == b':',
            19 => *byte == b'.',
            23 => *byte == b'Z',
            _ => byte.is_ascii_digit(),
        })
}

/// 读取密钥目录里的待补记标记；没有标记为 `None`。标记被改坏（不是合法 JSON、版本不认识、字段不合规）返回格式错误：
/// 调用方不补记、不删除，由 `doctor` 报告。
pub(crate) fn read_import_marker(key_dir: &Path) -> Result<Option<KeyImportPending>, KeyError> {
    let path = key_dir.join(KEY_IMPORT_PENDING_FILE);
    let bytes = match read_key_file(&path, MARKER_WHAT, "") {
        Ok(bytes) => bytes,
        Err(KeyError::NotFound { .. }) => return Ok(None),
        Err(error) => return Err(error),
    };
    let marker: KeyImportPending = serde_json::from_slice(&bytes)
        .map_err(|_| KeyError::format(&path, "不是合法的待补记标记"))?;
    if marker.version != KEY_IMPORT_PENDING_VERSION {
        return Err(KeyError::unsupported(
            &path,
            "标记版本",
            marker.version.to_string(),
        ));
    }
    if !is_key_id(&marker.key_id) {
        return Err(KeyError::format(&path, "key_id 不是 16 位小写十六进制"));
    }
    if !is_imported_at(&marker.imported_at) {
        return Err(KeyError::format(
            &path,
            "imported_at 不是 RFC 3339 UTC 毫秒时间",
        ));
    }
    Ok(Some(marker))
}

/// 删除待补记标记；标记已经不在不算错误。
pub(crate) fn remove_import_marker(key_dir: &Path) -> Result<(), KeyError> {
    let path = key_dir.join(KEY_IMPORT_PENDING_FILE);
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(KeyError::io(&path, error)),
    }
}

/// 写一个新的待补记标记（私有文件、硬链接发布、已存在则失败）。
pub(crate) fn write_import_marker(
    key_dir: &Path,
    marker: &KeyImportPending,
) -> Result<(), KeyError> {
    let path = key_dir.join(KEY_IMPORT_PENDING_FILE);
    let mut bytes =
        serde_json::to_vec_pretty(marker).map_err(|_| KeyError::format(&path, "序列化失败"))?;
    bytes.push(b'\n');
    // 标记与随后的 master.key 在同一个密钥目录里：位置的判定由安装那一步交回，这里不另外交。
    publish_new_private_file(&path, &bytes, MARKER_WHAT, Home::KeyDir).map(|_| ())
}

/// `key import` 的安装：把 `master` 安装为 `key_dir/master.key`，返回生效的待补记标记与密钥目录所在位置的判定
/// （不是 `Enforced` 时照常安装，调用方据此提醒，ADR-0033 的补充，2026-12-02）。
///
/// 1. 准备密钥目录：与创建主密钥同一套检查（`master.key` 已存在则“已存在”；目录里除了临时文件、待补记标记与 `tolerate`
///    认可的条目之外不得有别的条目；不存在则建立、有收紧能解决的权限问题才收紧）；
/// 2. 待补记标记：已有同一把主密钥的标记就沿用（导入时间与入口都取它的：那是这次导入最早的记录），没有就新写一个
///    （导入时间取 `imported_at`，入口取 `via`）；已有另一把主密钥的标记返回 [`KeyError::ImportPending`]，
///    调用方事先已检查过，这里是并发时的兜底；
/// 3. 发布 `master.key`（私有临时文件 + 硬链接，绝不覆盖）。发布因为 `master.key` 已存在而失败时，先读现有的那把：
///    是同一把（另一个进程同时导入同一个文件，抢先发布了），标记保留、照常返回——那把密钥正是本次要装的，标记是它的审计凭据，
///    删掉它就会出现“密钥装上了却没有标记”，这次导入永远不会记进审计（红线 5）；现有的是另一把、或发布因为别的原因失败时，
///    才删掉本次新写的标记。
///
/// 次序是先写标记、后发布密钥：任何一步之后崩溃，都不会出现“密钥装上了却没有标记”。
pub(crate) fn install_master_key(
    key_dir: &Path,
    master: &MasterKey,
    imported_at: &str,
    via: Via,
    tolerate: &dyn Fn(&Path) -> bool,
) -> Result<(KeyImportPending, AccessControl), KeyError> {
    let marker_path = key_dir.join(KEY_IMPORT_PENDING_FILE);
    let dir = prepare_new_key_dir(key_dir, &|entry| {
        entry == marker_path.as_path() || tolerate(entry)
    })?;
    let (marker, wrote) = match read_import_marker(key_dir)? {
        Some(existing) if existing.key_id == master.key_id() => (existing, false),
        Some(_) => return Err(KeyError::ImportPending { path: marker_path }),
        None => {
            let marker = KeyImportPending {
                version: KEY_IMPORT_PENDING_VERSION,
                key_id: master.key_id().to_string(),
                imported_at: imported_at.to_string(),
                via: Some(via),
            };
            write_import_marker(key_dir, &marker)?;
            (marker, true)
        }
    };
    #[cfg(test)]
    test_hooks::before_install()?;
    let path = key_dir.join(MASTER_KEY_FILE);
    let published = key_file_bytes(master, &path)
        .and_then(|bytes| publish_new_private_file(&path, &bytes, MASTER_KEY_WHAT, Home::KeyDir));
    match published {
        Ok(file) => Ok((marker, weaker(dir, file))),
        // 另一个进程抢先装上了同一把：它就是本次要装的密钥，标记留着（无论是谁写的），由补记把这次导入记进审计。
        Err(KeyError::AlreadyExists { .. })
            if read_master_key_file(&path).is_ok_and(|existing| existing.same_key(master)) =>
        {
            Ok((marker, dir))
        }
        Err(error) => {
            if wrote {
                let _ = remove_import_marker(key_dir);
            }
            Err(error)
        }
    }
}

/// 已写好、尚未发布的导出文件：目标所在目录里的私有临时文件。没有发布就丢弃时删除临时文件。
pub(crate) struct StagedExport {
    temp: PathBuf,
    target: PathBuf,
    bytes: Zeroizing<Vec<u8>>,
    finished: bool,
}

impl std::fmt::Debug for StagedExport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StagedExport")
            .field("target", &self.target)
            .finish_non_exhaustive()
    }
}

/// `key export` 的第一步：在 `target` 所在目录写私有的临时文件（创建时就只授当前用户），内容与
/// `master.key` 同一种格式（明文主密钥，`protection = none`）。目标目录必须已存在。
///
/// 目标所在的文件系统不能限制访问时（FAT32、exFAT 的 U 盘，FUSE 与网络文件系统；Linux 上 vfat、exfat 对属主的 chmod
/// 返回成功而不生效）照常写入（[`Access::BestEffort`]），由调用方读回检查后给出 `NO_ACL_SUPPORT` 警告：
/// 备份到 U 盘正是这个命令的用途（ADR-0033 第 5 节第 2 条）。
pub(crate) fn stage_export(master: &MasterKey, target: &Path) -> Result<StagedExport, KeyError> {
    let bytes = key_file_bytes(master, target)?;
    let (temp, _) = create_temp_beside(
        target,
        EXPORT_WHAT,
        &write_and_sync(&bytes),
        Access::BestEffort,
    )?;
    Ok(StagedExport {
        temp,
        target: target.to_path_buf(),
        bytes,
        finished: false,
    })
}

impl StagedExport {
    /// 临时文件的路径（检查目标卷能否限制访问时用）。
    pub(crate) fn staged_path(&self) -> &Path {
        &self.temp
    }

    /// 发布为目标文件：硬链接（目标已存在则 [`KeyError::AlreadyExists`]，绝不覆盖），卷不支持硬链接时退回直接新建。
    /// 无论成败都删除临时文件；删不掉时 [`Published::temp_left`] 给出它的路径（那是一份明文主密钥，调用方必须告诉用户）。
    pub(crate) fn publish(mut self) -> Published {
        self.finished = true;
        #[cfg(test)]
        if let Err(error) = test_hooks::before_publish() {
            let _ = fs::remove_file(&self.temp);
            return Published {
                result: Err(KeyError::io(&self.target, error)),
                temp_left: None,
            };
        }
        // 尽力版不判定（`None`）：导出目标能否限制访问由调用方读回（`access_restricted`）。
        let (result, removal) = publish_staged_reporting(
            &self.temp,
            None,
            &self.target,
            EXPORT_WHAT,
            &write_and_sync(&self.bytes),
            &|from, to| fs::hard_link(from, to),
            Access::BestEffort,
        );
        Published {
            result: result.map(|_| ()),
            temp_left: removal.map(|_| self.temp.clone()),
        }
    }
}

/// [`StagedExport::publish`] 的结果。
#[derive(Debug)]
pub(crate) struct Published {
    /// 发布本身的结果。
    pub(crate) result: Result<(), KeyError>,
    /// 没能删掉、仍留在目标目录里的临时文件（内容是明文主密钥）；删掉了为 `None`。
    pub(crate) temp_left: Option<PathBuf>,
}

impl Drop for StagedExport {
    fn drop(&mut self) {
        if !self.finished {
            let _ = fs::remove_file(&self.temp);
        }
    }
}

/// 测试挂钩：在发布导出文件、发布导入的 `master.key` 之前运行一次，返回错误模拟那一步失败（崩溃点）。每个线程各一个。
#[cfg(test)]
pub(crate) mod test_hooks {
    use std::cell::RefCell;
    use std::io;

    use super::KeyError;

    pub(crate) use super::super::files::test_hooks::fail_next_temp_removal;

    type Hook = Box<dyn FnOnce() -> io::Result<()>>;

    thread_local! {
        static BEFORE_PUBLISH: RefCell<Option<Hook>> = const { RefCell::new(None) };
        static BEFORE_INSTALL: RefCell<Option<Hook>> = const { RefCell::new(None) };
    }

    /// 下一次发布导出文件之前运行；返回 `Err` 时那次发布失败。
    pub(crate) fn on_next_export_publish(hook: impl FnOnce() -> io::Result<()> + 'static) {
        BEFORE_PUBLISH.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
    }

    /// 下一次导入发布 `master.key` 之前（标记已写）运行；返回 `Err` 时那次发布失败。
    pub(crate) fn on_next_install(hook: impl FnOnce() -> io::Result<()> + 'static) {
        BEFORE_INSTALL.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
    }

    pub(super) fn before_publish() -> io::Result<()> {
        match BEFORE_PUBLISH.with(|slot| slot.borrow_mut().take()) {
            Some(hook) => hook(),
            None => Ok(()),
        }
    }

    pub(super) fn before_install() -> Result<(), KeyError> {
        match BEFORE_INSTALL.with(|slot| slot.borrow_mut().take()) {
            Some(hook) => {
                hook().map_err(|error| KeyError::io(std::path::Path::new("master.key"), error))
            }
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // REQ: SEC-014
    #[test]
    fn sec_014_imported_at_accepts_only_rfc3339_utc_millis() {
        assert!(is_imported_at("2026-12-01T08:09:10.123Z"));
        for bad in [
            "",
            "2026-12-01T08:09:10Z",
            "2026-12-01 08:09:10.123Z",
            "2026-12-01T08:09:10.123+08:00",
            "2026-12-01T08:09:10.12aZ",
            "２０26-12-01T08:09:10.123Z",
        ] {
            assert!(!is_imported_at(bad), "{bad}");
        }
    }
}
