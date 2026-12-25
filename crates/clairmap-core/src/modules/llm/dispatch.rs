//! 配置级请求许可。空锁文件登记存活，限速和退避只经全局审计事务保存。

use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{self, Read, Seek, SeekFrom, Write};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use clairmap_contracts::audit::{AuditAction, Via};

use super::config::LlmError;
use super::store::dispatch as store;
use crate::infra::db::{AuditDetail, Db, OpSpec, now_unix_ms};
use crate::infra::ids::{is_uuid_v7, uuid_v7};

const TICK: Duration = Duration::from_millis(25);
const INTERVAL_MS: i64 = 1_000;
const BACKOFF_MS: i64 = 10_000;
const MAX_FRONT: u8 = 3;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lane {
    Foreground,
    Background,
    Probe,
}

impl Lane {
    fn code(self) -> &'static str {
        match self {
            Self::Foreground => "front",
            Self::Background => "back",
            Self::Probe => "probe",
        }
    }
}

fn error() -> LlmError {
    LlmError::Db("无法确认模型请求的调度状态".into())
}

fn file(path: &Path) -> Result<File, LlmError> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    // 另一请求可同时读回私有目录。锁文件从创建时就只授属主读写权限。
    #[cfg(unix)]
    options.mode(0o600);
    options.open(path).map_err(|_| error())
}

fn lock(file: &File, shared: bool) -> Result<bool, LlmError> {
    match if shared {
        file.try_lock_shared()
    } else {
        file.try_lock()
    } {
        Ok(()) => Ok(true),
        Err(TryLockError::WouldBlock) => Ok(false),
        Err(TryLockError::Error(_)) => Err(error()),
    }
}

fn waited(deadline: Option<Instant>, cancel: &dyn Fn() -> bool) -> bool {
    !cancel() && deadline.is_none_or(|until| Instant::now() < until)
}

struct Waiter {
    path: PathBuf,
    file: Option<File>,
}

impl Drop for Waiter {
    fn drop(&mut self) {
        drop(self.file.take());
        let _ = fs::remove_file(&self.path);
    }
}

pub(crate) struct Dispatch<'a> {
    db: &'a Db,
    id: &'a str,
    via: Via,
    dir: PathBuf,
    slots: u8,
}

pub(crate) struct Permit {
    _measurement: File,
    _slot: Option<File>,
}

impl<'a> Dispatch<'a> {
    pub(crate) fn new(
        db: &'a Db,
        id: &'a str,
        slots: Option<u8>,
        via: Via,
    ) -> Result<Self, LlmError> {
        if !matches!(db.kind(), crate::infra::db::DbKind::Global) || !is_uuid_v7(id) {
            return Err(error());
        }
        let data = db.path().parent().ok_or_else(error)?;
        let dir = data.join(".llm-dispatch").join(id);
        clairmap_platform::ensure_private_dir(&dir).map_err(|_| error())?;
        Ok(Self {
            db,
            id,
            via,
            dir,
            slots: slots.unwrap_or(1).clamp(1, 4),
        })
    }

    /// 等待时只持有本请求的登记锁，取消、截止或进程退出都会释放登记。
    pub(crate) fn acquire(
        &self,
        lane: Lane,
        deadline: Option<Instant>,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Option<Permit>, LlmError> {
        if !waited(deadline, cancel) {
            return Ok(None);
        }
        let id = uuid_v7().map_err(|_| error())?;
        let name = format!("wait-{id}-{}", lane.code());
        let mut waiter = None;
        while waited(deadline, cancel) {
            let mut gate = file(&self.dir.join("select.lock"))?;
            if !lock(&gate, false)? {
                std::thread::sleep(TICK);
                continue;
            }
            if waiter.is_none() {
                let path = self.dir.join(&name);
                let handle = file(&path)?;
                if !lock(&handle, false)? {
                    return Err(error());
                }
                waiter = Some(Waiter {
                    path,
                    file: Some(handle),
                });
            }
            if let Some(permit) = self.admit(&mut gate, &name, lane)? {
                return Ok(Some(permit));
            }
            drop(gate);
            std::thread::sleep(TICK);
        }
        Ok(None)
    }

    fn admit(
        &self,
        gate: &mut File,
        candidate: &str,
        lane: Lane,
    ) -> Result<Option<Permit>, LlmError> {
        let streak = streak(gate)?;
        if self.next_waiter(candidate, streak)?.as_deref() != Some(candidate) {
            return Ok(None);
        }
        let measurement = file(&self.dir.join("measurement.lock"))?;
        if !lock(&measurement, lane != Lane::Probe)? {
            return Ok(None);
        }
        if lane == Lane::Probe {
            return Ok(Some(Permit {
                _measurement: measurement,
                _slot: None,
            }));
        }

        let now = wall();
        let (next, backoff) = self.db.read(|view| store::times(view, self.id))?;
        let latest = now.saturating_add(BACKOFF_MS);
        if next > latest || backoff > latest {
            let until = now.saturating_add(INTERVAL_MS);
            self.save("backoff", until, until)?;
            return Ok(None);
        }
        if now < next.max(backoff) {
            return Ok(None);
        }
        for number in 0..self.slots {
            let slot = file(&self.dir.join(format!("slot-{number}.lock")))?;
            if lock(&slot, false)? {
                // 前台先加计数，后台在准入审计成功后再清零。崩溃时只可能提前让给后台。
                if lane == Lane::Foreground {
                    set_streak(gate, streak.saturating_add(1).min(MAX_FRONT))?;
                }
                self.db
                    .write(self.spec("start"), |tx| {
                        store::set_times(tx, self.id, wall().saturating_add(INTERVAL_MS), backoff)
                    })
                    .map_err(|_| error())?;
                if lane == Lane::Background {
                    set_streak(gate, 0)?;
                }
                return Ok(Some(Permit {
                    _measurement: measurement,
                    _slot: Some(slot),
                }));
            }
        }
        Ok(None)
    }

    fn next_waiter(&self, candidate: &str, streak: u8) -> Result<Option<String>, LlmError> {
        let mut first = [None, None, None];
        for entry in fs::read_dir(&self.dir).map_err(|_| error())? {
            let entry = entry.map_err(|_| error())?;
            let Some(name) = entry.file_name().into_string().ok() else {
                continue;
            };
            let Some(rest) = name.strip_prefix("wait-") else {
                continue;
            };
            let Some((id, lane)) = rest.rsplit_once('-') else {
                continue;
            };
            if !is_uuid_v7(id) {
                continue;
            }
            let index = match lane {
                "front" => 0,
                "back" => 1,
                "probe" => 2,
                _ => continue,
            };
            if name != candidate {
                let other = match OpenOptions::new().read(true).write(true).open(entry.path()) {
                    Ok(other) => other,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                    Err(_) => return Err(error()),
                };
                if lock(&other, false)? {
                    drop(other);
                    let _ = fs::remove_file(entry.path());
                    continue;
                }
            }
            if first[index].as_ref().is_none_or(|before| name < *before) {
                first[index] = Some(name);
            }
        }
        let [front, back, probe] = first;
        Ok(probe.or_else(|| {
            if streak >= MAX_FRONT {
                back.or(front)
            } else {
                front.or(back)
            }
        }))
    }

    /// 这套配置还要退避多久。
    pub(crate) fn backoff(&self) -> Result<Duration, LlmError> {
        let (_, backoff) = self.db.read(|view| store::times(view, self.id))?;
        let left = backoff.saturating_sub(wall()).clamp(0, BACKOFF_MS);
        Ok(Duration::from_millis(left.unsigned_abs()))
    }

    /// HTTP 429 使用固定有界退避，两个入口共享截止时间。
    pub(crate) fn rate_limited(&self) -> Result<(), LlmError> {
        let gate = file(&self.dir.join("select.lock"))?;
        gate.lock().map_err(|_| error())?;
        self.db
            .write(self.spec("backoff"), |tx| {
                let (next, _) = store::times(&tx.query_view(), self.id)?;
                store::set_times(tx, self.id, next, wall().saturating_add(BACKOFF_MS))
            })
            .map_err(|_| error())
    }

    fn spec(&self, operation: &'static str) -> OpSpec {
        OpSpec::new(AuditAction::LlmDispatch, self.via)
            .target(self.id)
            .detail(AuditDetail::new().label("op", operation))
    }

    fn save(&self, operation: &'static str, next: i64, backoff: i64) -> Result<(), LlmError> {
        self.db
            .write(self.spec(operation), |tx| {
                store::set_times(tx, self.id, next, backoff)
            })
            .map_err(|_| error())
    }
}

fn wall() -> i64 {
    i64::try_from(now_unix_ms()).unwrap_or(i64::MAX)
}

fn set_streak(gate: &mut File, count: u8) -> Result<(), LlmError> {
    gate.seek(SeekFrom::Start(0))
        .and_then(|_| gate.write_all(&[count]))
        .map_err(|_| error())
}

fn streak(gate: &mut File) -> Result<u8, LlmError> {
    let mut value = [0];
    gate.seek(SeekFrom::Start(0))
        .and_then(|_| gate.read(&mut value))
        .map_err(|_| error())?;
    Ok(value[0].min(MAX_FRONT))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::ingest::test_support::TestProject;

    #[cfg(unix)]
    #[test]
    fn llm_009_new_lock_is_private_during_dispatch_directory_readback() {
        let test = TestProject::new();
        let id = uuid_v7().unwrap();
        let dispatch = Dispatch::new(&test.runtime.global, &id, Some(2), Via::Cli).unwrap();
        let check = || clairmap_platform::check_private_dir(&dispatch.dir).unwrap();
        // 固定复现另一请求在目录初查与最终读回之间创建首把锁的顺序。
        assert!(check().is_ok());
        let gate = file(&dispatch.dir.join("select.lock")).unwrap();
        assert!(lock(&gate, false).unwrap());
        let readback = check();
        assert!(
            readback.is_ok(),
            "调度目录读回发现 {:?}",
            readback
                .findings
                .iter()
                .map(|finding| finding.code)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn llm_009_qa_and_queue_share_model_admission() {
        let test = TestProject::new();
        let (other, _) = test.env.open().unwrap();
        let id = uuid_v7().unwrap();
        let qa = Dispatch::new(&test.runtime.global, &id, Some(1), Via::Gui).unwrap();
        let queue = Dispatch::new(&other.global, &id, Some(1), Via::Cli).unwrap();
        let held = qa
            .acquire(Lane::Foreground, None, &|| false)
            .unwrap()
            .unwrap();
        let wait = || Some(Instant::now() + Duration::from_millis(80));
        assert!(
            queue
                .acquire(Lane::Background, wait(), &|| false)
                .unwrap()
                .is_none()
        );
        assert!(
            queue
                .acquire(Lane::Probe, wait(), &|| false)
                .unwrap()
                .is_none()
        );
        drop(held);

        assert!(
            queue
                .acquire(Lane::Background, wait(), &|| false)
                .unwrap()
                .is_none()
        );
        let permit = queue
            .acquire(
                Lane::Background,
                Some(Instant::now() + Duration::from_secs(5)),
                &|| false,
            )
            .unwrap()
            .unwrap();
        queue.rate_limited().unwrap();
        drop(permit);
        assert!(
            qa.acquire(Lane::Foreground, wait(), &|| false)
                .unwrap()
                .is_none()
        );

        let events: Vec<_> = crate::modules::audit::list_events(&other.global)
            .unwrap()
            .into_iter()
            .filter(|event| event.action == "llm_dispatch")
            .collect();
        assert_eq!(events.len(), 3);
        assert!(
            events
                .iter()
                .all(|event| event.target.as_deref() == Some(&id))
        );
        assert_eq!(events[0].via, "gui");
        assert_eq!(events[1].via, "cli");
        assert_eq!(events[2].detail.as_ref().unwrap()["op"], "backoff");
    }

    #[test]
    fn llm_009_qa_priority_yields_to_waiting_queue_after_three_starts() {
        let test = TestProject::new();
        let id = uuid_v7().unwrap();
        let dispatch = Dispatch::new(&test.runtime.global, &id, Some(1), Via::Gui).unwrap();
        let front = format!("wait-{}-front", uuid_v7().unwrap());
        let back = format!("wait-{}-back", uuid_v7().unwrap());
        let stale = format!("wait-{}-probe", uuid_v7().unwrap());
        drop(file(&dispatch.dir.join(&stale)).unwrap());
        let front_file = file(&dispatch.dir.join(&front)).unwrap();
        let back_file = file(&dispatch.dir.join(&back)).unwrap();
        assert!(lock(&front_file, false).unwrap());
        assert!(lock(&back_file, false).unwrap());
        for streak in 0..3 {
            assert_eq!(
                dispatch.next_waiter(&front, streak).unwrap().as_deref(),
                Some(front.as_str())
            );
        }
        assert_eq!(
            dispatch.next_waiter(&front, 3).unwrap().as_deref(),
            Some(back.as_str())
        );
        assert!(!dispatch.dir.join(&stale).exists());
    }
}
