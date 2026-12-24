//! 运行日志的写入口。业务参数、结果正文和错误文本都不交给序列化器。

use std::fs::{self, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use base64::prelude::{BASE64_STANDARD, Engine as _};
use clairmap_contracts::cli::ErrorCode;
use clairmap_contracts::config::{LogConfig, LogLevel};
use clairmap_contracts::ingest::{ImportItem, ImportReport};
use serde_json::{Value, json};

use super::{CommandError, CommandReply, CommandSpec, Effect};
use crate::Engine;
use crate::infra::db::{hex_lower, now_unix_ms, rfc3339_utc_ms};
use crate::infra::ids::HmacIds;
use crate::modules::project::ProjectSession;

const MAX_BYTES: u64 = 5 * 1024 * 1024;
const MAX_NAME_HASHES: usize = 128;

pub(super) struct RuntimeLog {
    directory: PathBuf,
    level: LogLevel,
    hash_file_names: bool,
}

pub(super) fn for_command(engine: &Engine, spec: &CommandSpec) -> Option<RuntimeLog> {
    if !spec.needs_state {
        return None;
    }
    let data_dir = engine.locations().ok()?.data_dir.path;
    if !crate::runtime::data_present(&data_dir) {
        return None;
    }
    let config = crate::config::resolve(&data_dir, engine.env(), None)
        .map(|resolved| resolved.config.log)
        .unwrap_or_default();
    Some(RuntimeLog::new(data_dir, config))
}

impl RuntimeLog {
    pub(super) fn new(data_dir: PathBuf, config: LogConfig) -> Self {
        Self {
            directory: data_dir.join("logs"),
            level: config.level.unwrap_or(LogLevel::Info),
            hash_file_names: config.hash_file_names,
        }
    }

    pub(super) fn begin(&self, engine: &Engine, spec: &CommandSpec) {
        self.emit(
            engine,
            LogLevel::Trace,
            "command.begin",
            || json!({ "command": spec.name }),
        );
    }

    pub(super) fn finish(
        &self,
        engine: &Engine,
        spec: &CommandSpec,
        elapsed: Duration,
        result: &Result<CommandReply, CommandError>,
    ) {
        let error = match result {
            Ok(reply) => reply.error.as_ref().map(|error| error.code),
            Err(error) => Some(error.code),
        };
        let level = match error {
            Some(
                ErrorCode::Usage
                | ErrorCode::NotFound
                | ErrorCode::Conflict
                | ErrorCode::Denied
                | ErrorCode::SandboxUnavailable
                | ErrorCode::Partial
                | ErrorCode::QaLimit,
            ) => LogLevel::Warn,
            Some(_) => LogLevel::Error,
            None if spec.effect == Effect::ReadOnly => LogLevel::Debug,
            None => LogLevel::Info,
        };
        self.emit(engine, level, "command.finish", || {
            json!({
                "command": spec.name,
                "elapsed_ms": u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX),
                "error_class": error,
            })
        });
    }

    pub(super) fn import(&self, engine: &Engine, session: &ProjectSession, report: &ImportReport) {
        self.emit(engine, LogLevel::Info, "import.batch", || {
            let counts = &report.counts;
            let mut fields = json!({
                "batch_id": report.batch.batch_id,
                "imported": counts.imported,
                "duplicate": counts.duplicate,
                "restored": counts.restored,
                "skipped": counts.skipped,
                "failed": counts.failed,
            });
            if self.hash_file_names {
                let ids = HmacIds::new(session.keys.id_key());
                let hashes: Vec<_> = report
                    .items
                    .iter()
                    .filter(|item| item.entry == "file")
                    .filter_map(|item| file_name_hash(&ids, item))
                    .take(MAX_NAME_HASHES)
                    .collect();
                fields["file_name_hashes"] = json!(hashes);
            }
            fields
        });
    }

    fn emit(
        &self,
        engine: &Engine,
        level: LogLevel,
        event: &'static str,
        fields: impl FnOnce() -> Value,
    ) {
        if priority(level) > priority(self.level) {
            return;
        }
        let mut line = json!({
            "at": rfc3339_utc_ms(now_unix_ms()),
            "level": level,
            "event": event,
            "fields": fields(),
        })
        .to_string();
        line.push('\n');
        if append(&self.directory, line.as_bytes(), MAX_BYTES).is_err() {
            engine.push_notices(vec![
                "运行日志写入失败，请检查数据目录的 logs 子目录与可用空间。".into(),
            ]);
        }
    }
}

fn priority(level: LogLevel) -> u8 {
    match level {
        LogLevel::Error => 0,
        LogLevel::Warn => 1,
        LogLevel::Info => 2,
        LogLevel::Debug => 3,
        LogLevel::Trace => 4,
    }
}

fn file_name_hash(ids: &HmacIds, item: &ImportItem) -> Option<String> {
    let raw;
    let path = if let Some(encoded) = &item.path_raw_b64 {
        raw = BASE64_STANDARD.decode(encoded).ok()?;
        &raw
    } else {
        item.path.as_bytes()
    };
    let name = path
        .rsplit(|byte| *byte == b'/' || (cfg!(windows) && *byte == b'\\'))
        .next()?;
    if name.is_empty() {
        return None;
    }
    let digest = ids.labelled("runtime-log-file-name", &[name]).ok()?;
    Some(hex_lower(&digest))
}

fn append(directory: &Path, line: &[u8], limit: u64) -> io::Result<()> {
    if !directory.is_dir() {
        // 两个进程都首次写入时，先创建成功的一方已提供所需的目录权限。
        match clairmap_platform::create_private_dir(directory) {
            Ok(_) => {}
            Err(error) if !directory.is_dir() => return Err(io::Error::other(error)),
            Err(_) => {}
        }
    }
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(directory.join(".lock"))?;
    let deadline = Instant::now() + Duration::from_millis(100);
    loop {
        match lock.try_lock() {
            Ok(()) => break,
            Err(TryLockError::Error(error)) => return Err(error),
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(TryLockError::WouldBlock) => return Err(io::ErrorKind::WouldBlock.into()),
        }
    }
    let active = directory.join("runtime.log");
    match fs::metadata(&active) {
        Ok(meta) if meta.len().saturating_add(line.len() as u64) > limit => {
            fs::rename(&active, directory.join("runtime.log.1"))?;
        }
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(active)?
        .write_all(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_004_rotation_keeps_only_the_previous_file() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("logs");
        for line in [b"first\n", b"other\n", b"third\n"] {
            append(&directory, line, 10).unwrap();
        }
        assert_eq!(fs::read(directory.join("runtime.log")).unwrap(), b"third\n");
        assert_eq!(
            fs::read(directory.join("runtime.log.1")).unwrap(),
            b"other\n"
        );
        assert_eq!(fs::read_dir(directory).unwrap().count(), 3);
    }
}
