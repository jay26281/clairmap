//! 迁移前备份的清理（ADR-0027 第 10 条）。
//!
//! 备份是迁移前密文库文件的原样复制（命名与位置见 docs/specs/storage.md 第 6.4 节）。global.db 的备份含项目名称，
//! 销毁项目（SEC-011）时要一并清理，否则项目的名称会留在旧备份里。写到一半崩溃遗留的临时文件
//! （`.pre-migrate.tmp`）同样含有库的内容，一并清理。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::default_backup_dir;
use super::error::DbError;
use super::migrate::{BACKUP_SUFFIX, BACKUP_TEMP_SUFFIX};

/// 正式备份的名称信息，不需要打开备份。
struct BackupName<'a> {
    stamp: &'a str,
    sequence: u32,
    version: Option<&'a str>,
    partial: bool,
}

fn parse_backup_name<'a>(name: &'a str, prefix: &str) -> Option<BackupName<'a>> {
    let stem = name.strip_prefix(prefix)?.strip_suffix(BACKUP_SUFFIX)?;
    let (stamp, version_tag) = stem
        .split_once('.')
        .map_or((stem, None), |(s, v)| (s, Some(v)));
    let (stamp, sequence) = match stamp.split_once('-') {
        Some((stamp, sequence)) => (stamp, sequence.parse::<u32>().ok().filter(|n| *n >= 2)?),
        None => (stamp, 1),
    };
    let stamp_bytes = stamp.as_bytes();
    if stamp_bytes.len() != 16
        || stamp_bytes[8] != b'T'
        || stamp_bytes[15] != b'Z'
        || !stamp_bytes[..8]
            .iter()
            .chain(&stamp_bytes[9..15])
            .all(u8::is_ascii_digit)
    {
        return None;
    }
    let (version, partial) = if let Some(tag) = version_tag {
        let tag = tag.strip_prefix('v')?;
        let (version, partial) = tag
            .strip_suffix("-partial")
            .map_or((tag, false), |v| (v, true));
        if !valid_version(version) {
            return None;
        }
        (Some(version), partial)
    } else {
        (None, false)
    };
    Some(BackupName {
        stamp,
        sequence,
        version,
        partial,
    })
}

/// 版本串由按字母顺序排列的模块键和正整数版本组成。
pub(super) fn valid_version(version: &str) -> bool {
    let mut previous = "";
    for pair in version.split('_') {
        let Some((module, number)) = pair.split_once('-') else {
            return false;
        };
        if !(2..=8).contains(&module.len())
            || !module.bytes().all(|b| b.is_ascii_lowercase())
            || module <= previous
            || number.starts_with('0')
            || !number.bytes().all(|b| b.is_ascii_digit())
            || number.parse::<u32>().is_err()
        {
            return false;
        }
        previous = module;
    }
    true
}

pub(crate) struct MigrationBackup {
    pub(crate) path: PathBuf,
    pub(crate) version: Option<String>,
    pub(crate) partial: bool,
    pub(crate) recommended: bool,
}

pub(super) fn list_migration_backups(
    db_path: &Path,
    rollback_version: impl FnOnce() -> Option<String>,
) -> Vec<MigrationBackup> {
    let Some(name) = db_path.file_name().and_then(|name| name.to_str()) else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(default_backup_dir(db_path)) else {
        return Vec::new();
    };
    let prefix = format!("{name}.");
    let mut backups: Vec<_> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            let name = parse_backup_name(name.to_str()?, &prefix)?;
            entry.file_type().ok()?.is_file().then(|| {
                (
                    name.stamp.to_owned(),
                    name.sequence,
                    MigrationBackup {
                        path: entry.path(),
                        version: name.version.map(str::to_owned),
                        partial: name.partial,
                        recommended: false,
                    },
                )
            })
        })
        .collect();
    backups.sort_unstable_by(|a, b| (&b.0, b.1, &b.2.path).cmp(&(&a.0, a.1, &a.2.path)));
    if backups
        .iter()
        .any(|(_, _, backup)| !backup.partial && backup.version.is_some())
        && let Some(version) = rollback_version()
        && let Some((_, _, backup)) = backups.iter_mut().find(|(_, _, backup)| {
            !backup.partial && backup.version.as_deref() == Some(version.as_str())
        })
    {
        backup.recommended = true;
    }
    backups.into_iter().map(|(_, _, backup)| backup).collect()
}

/// 审计只计入当前备份目录里、版本与升级起点完全相同的完整备份。
pub(super) fn has_published_backup(dir: &Path, file_name: &str, version: &str) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    let prefix = format!("{file_name}.");
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        name.to_str()
            .and_then(|name| parse_backup_name(name, &prefix))
            .is_some_and(|name| !name.partial && name.version == Some(version))
            && entry.file_type().is_ok_and(|kind| kind.is_file())
    })
}

/// 删除某个库文件在默认备份目录（库文件所在目录下的 `backups`）里的全部迁移前备份，返回删除的个数。
///
/// 删除新版和旧版的 `.pre-migrate.bak`，也删除崩溃遗留的 `.pre-migrate.tmp`。只处理普通文件；
/// 备份目录不存在算没有备份。
/// 任何一个删除失败都返回错误（销毁项目因此保持“未完成”，下次启动恢复时重试），不会静默留下备份。
pub(crate) fn remove_migration_backups(db_path: &Path) -> Result<usize, DbError> {
    let dir = default_backup_dir(db_path);
    let Some(file_name) = db_path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
    else {
        return Ok(0);
    };
    let prefix = format!("{file_name}.");
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(source) => return Err(DbError::Io { path: dir, source }),
    };
    let mut removed = 0;
    for entry in entries {
        let entry = entry.map_err(|source| DbError::Io {
            path: dir.clone(),
            source,
        })?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if !(name.starts_with(&prefix)
            && (name.ends_with(BACKUP_SUFFIX) || name.ends_with(BACKUP_TEMP_SUFFIX)))
        {
            continue;
        }
        let path: PathBuf = entry.path();
        // 只处理普通文件：不跟随符号链接，也不删目录。
        let is_file = fs::symlink_metadata(&path).is_ok_and(|meta| meta.file_type().is_file());
        if !is_file {
            continue;
        }
        fs::remove_file(&path).map_err(|source| DbError::Io { path, source })?;
        removed += 1;
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prj_009_removes_only_the_backups_of_the_named_database() {
        let temp = tempfile::TempDir::new().expect("临时目录");
        let backups = temp.path().join("backups");
        fs::create_dir_all(&backups).expect("建目录");
        for name in [
            "global.db.20261129T120000Z.pre-migrate.bak",
            "global.db.20261129T120000Z-2.pre-migrate.bak",
            "global.db.20261129T120100Z.pre-migrate.tmp",
            "project.db.20261129T120000Z.pre-migrate.bak",
            "global.db.notes.txt",
        ] {
            fs::write(backups.join(name), b"x").expect("写入");
        }
        let removed = remove_migration_backups(&temp.path().join("global.db")).expect("清理");
        assert_eq!(removed, 3, "含崩溃遗留的临时文件");
        assert!(
            backups
                .join("project.db.20261129T120000Z.pre-migrate.bak")
                .exists()
        );
        assert!(backups.join("global.db.notes.txt").exists());
        // 目录不存在、没有备份都算 0。
        assert_eq!(
            remove_migration_backups(&temp.path().join("none").join("global.db")).expect("无目录"),
            0
        );
        assert_eq!(
            remove_migration_backups(&temp.path().join("global.db")).expect("再清一次"),
            0
        );
    }
}
