//! 状态查询给候选扫描留短预算，大项目交给同一进程的后台只读连接。
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use clairmap_contracts::reparse_changed::ReparseChangedSummary;

use super::super::{CommandError, search};
use super::{OcrReady, extract_failure, reading, summary};
use crate::infra::db::ReadOnlyDb;
use crate::modules::llm::run::{ReparseModels, reparse_models};

#[derive(Clone, PartialEq, Eq)]
struct Key {
    revision: u64,
    ocr: OcrReady,
    model: ReparseModels,
}

enum Entry {
    Loading(Key),
    Ready(Key, Option<ReparseChangedSummary>),
}

static SCANS: LazyLock<Mutex<HashMap<PathBuf, Entry>>> = LazyLock::new(Mutex::default);

fn with_project(
    mut result: Option<ReparseChangedSummary>,
    project: &str,
) -> Option<ReparseChangedSummary> {
    if let Some(hint) = &mut result {
        hint.preview_command = Some(format!(
            "clairmap doc reparse-changed --preview --project {project}"
        ));
    }
    result
}

fn checking(project: &str) -> Option<ReparseChangedSummary> {
    with_project(
        Some(ReparseChangedSummary {
            checking: true,
            counts: None,
            preview_command: None,
        }),
        project,
    )
}

pub(in crate::commands) fn read(
    db: &mut ReadOnlyDb,
    target: &search::ReadTarget,
    ocr: OcrReady,
    inline: bool,
) -> Result<Option<ReparseChangedSummary>, CommandError> {
    // 状态还要查询流水线其余部分。准数可以由预览命令另算。
    let deadline = Instant::now() + Duration::from_millis(25);
    if !db
        .read(reading::has_work_to_check)
        .map_err(extract_failure)?
    {
        return Ok(None);
    }
    let model = target
        .registry
        .read(reparse_models)
        .map_err(extract_failure)?;
    let revision = db
        .read(|view| view.write_revision())
        .map_err(extract_failure)?;
    let key = Key {
        revision,
        ocr,
        model,
    };
    let path = target.dir();
    {
        let cache = SCANS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match cache.get(&path) {
            Some(Entry::Ready(stored, result)) if stored == &key => {
                return Ok(with_project(result.clone(), &target.project));
            }
            Some(Entry::Loading(_)) => return Ok(checking(&target.project)),
            _ => {}
        }
    }
    if inline {
        let cut = Arc::new(AtomicBool::new(false));
        db.deadline(deadline, Arc::clone(&cut))
            .map_err(extract_failure)?;
        let result = db.read(|view| super::summary_before(view, ocr, model, Some(deadline), &cut));
        db.clear_deadline().map_err(extract_failure)?;
        if !cut.load(Ordering::Relaxed) {
            return result
                .map(|result| with_project(result, &target.project))
                .map_err(extract_failure);
        }
        return Ok(checking(&target.project));
    }

    let mut cache = SCANS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if matches!(cache.get(&path), Some(Entry::Loading(_))) {
        return Ok(checking(&target.project));
    }
    if cache.len() >= 8 {
        cache.retain(|_, entry| matches!(entry, Entry::Loading(_)));
    }
    if cache.len() >= 8 {
        return Ok(checking(&target.project));
    }
    cache.insert(path.clone(), Entry::Loading(key.clone()));
    let locations = target.locations.clone();
    let project = target.project.clone();
    let cache_path = path.clone();
    #[cfg(test)]
    let pending = reading::pending_enabled();
    if std::thread::Builder::new()
        .spawn(move || {
            let scan = || {
                search::fixed_read_target(&locations, &project).and_then(|target| {
                    let db = target.open()?;
                    db.read(|view| Ok((view.write_revision()?, summary(view, ocr, model)?)))
                        .map_err(extract_failure)
                })
            };
            #[cfg(test)]
            let result = if pending {
                reading::with_pending(scan)
            } else {
                scan()
            };
            #[cfg(not(test))]
            let result = scan();
            let mut cache = SCANS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if matches!(cache.get(&cache_path), Some(Entry::Loading(stored)) if stored == &key) {
                match result {
                    Ok((revision, result)) => {
                        cache.insert(cache_path, Entry::Ready(Key { revision, ..key }, result));
                    }
                    Err(_) => {
                        cache.remove(&cache_path);
                    }
                }
            }
        })
        .is_err()
    {
        cache.remove(&path);
        return Err(CommandError::usage("无法启动读法检查"));
    }
    Ok(checking(&target.project))
}
