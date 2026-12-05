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

/// 删除某个库文件在默认备份目录（库文件所在目录下的 `backups`）里的全部迁移前备份，返回删除的个数。
///
/// 只删名称为 `<库文件名>.<时间戳>[-序号].pre-migrate.bak`（及崩溃遗留的 `.pre-migrate.tmp`）的普通文件；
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
