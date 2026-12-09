//! 索引消费：准备不持写锁，短事务复核并写入，完成后才发布。

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use clairmap_contracts::audit::AuditAction;
use clairmap_contracts::search::{IndexMode, IndexRun, IndexState, SearchField};

use crate::infra::db::{AuditDetail, DbError, OpHandle, OpSpec, SqlError};
use crate::infra::jobs::{self, Claimed, JobKind};
use crate::modules::{ingest, note, project::ProjectSession};

use super::Channel;
use super::{literal, source, store};
use store::{Progress, Target, Window};

const WORK_PAGE: u32 = 16;
const RESERVE_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Default)]
struct Counts {
    indexed: u64,
    empty: u64,
    superseded: u64,
    failed: u64,
}

pub(crate) fn run(
    session: &ProjectSession,
    mode: IndexMode,
    archived: bool,
    deadline: Instant,
    interrupt: Option<&AtomicBool>,
) -> Result<IndexRun, DbError> {
    let label = match mode {
        IndexMode::Auto => "auto",
        IndexMode::Continue => "continue",
        IndexMode::Rebuild => "rebuild",
        IndexMode::RetryFailed => "retry_failed",
    };
    let detail = || {
        AuditDetail::new()
            .label("mode", label)
            .flag("archived", archived)
    };
    let op = session.db.begin_op(
        OpSpec::new(AuditAction::SearchIndex, session.via)
            .target(&session.id)
            .exclusive()
            .detail(detail()),
    )?;
    let stop =
        || Instant::now() >= deadline || interrupt.is_some_and(|flag| flag.load(Ordering::Relaxed));
    let mut counts = Counts::default();
    let result = consume(session, &op, mode, &stop, &mut counts);
    if let Err(error) = result {
        let class = match &error {
            DbError::InvalidOptions("索引空间不足") => "storage_full",
            DbError::Sql(sql) if sql.is_disk_full() => "storage_full",
            _ => "index_error",
        };
        op.abort(class)?;
        return Err(error);
    }
    let index = session.db.read(store::status)?;
    let interrupted = interrupt.is_some_and(|flag| flag.load(Ordering::Relaxed));
    let result = IndexRun {
        op_id: op.id().to_string(),
        mode,
        indexed: counts.indexed,
        empty: counts.empty,
        superseded: counts.superseded,
        failed: counts.failed,
        remaining: index.pending,
        index,
        budget_reached: !interrupted && stop(),
        interrupted,
    };
    let detail = detail()
        .count("indexed", result.indexed)
        .count("empty", result.empty)
        .count("superseded", result.superseded)
        .count("failed", result.failed)
        .count("remaining", result.remaining)
        .flag("budget_reached", result.budget_reached);
    if interrupted {
        op.abort_with("interrupted", detail)?;
    } else {
        op.finish(detail)?;
    }
    Ok(result)
}

fn consume(
    session: &ProjectSession,
    op: &OpHandle<'_>,
    mode: IndexMode,
    stop: &impl Fn() -> bool,
    counts: &mut Counts,
) -> Result<(), DbError> {
    let mut state = session
        .db
        .read(store::state)?
        .ok_or_else(|| SqlError::row_shape(0))?;
    if matches!(mode, IndexMode::Auto) && state.phase != IndexState::Ready {
        return Ok(());
    }
    if state.phase == IndexState::Incompatible && !matches!(mode, IndexMode::Rebuild) {
        return Err(DbError::InvalidOptions("索引格式不兼容"));
    }
    if state.phase == IndexState::Unbuilt
        || (matches!(mode, IndexMode::Rebuild) && state.phase != IndexState::Building)
    {
        op.write(store::start_epoch)?;
        state = session
            .db
            .read(store::state)?
            .ok_or_else(|| SqlError::row_shape(0))?;
    }
    if matches!(mode, IndexMode::RetryFailed) {
        while !stop() && op.write(|tx| store::retry(tx, &state.epoch, WORK_PAGE))? != 0 {}
    }
    loop {
        if stop() {
            return Ok(());
        }
        if state.phase == IndexState::Building {
            let page = op.write(|tx| {
                let docs = ingest::search_document_ids(&tx.query_view(), &state.cursor, WORK_PAGE)?;
                for doc in &docs {
                    store::mark(tx, &state.epoch, doc, &Channel::ALL, true)?;
                }
                store::advance(tx, docs.last().map(String::as_str))?;
                Ok::<_, SqlError>(docs)
            })?;
            if let Some(last) = page.into_iter().last() {
                state.cursor = last;
            } else {
                state.phase = IndexState::Ready;
            }
        }
        let cleanup = op.write(|tx| store::clean(tx, &state.epoch))?;
        let task = op.write(|tx| {
            jobs::claim_next_excluding(tx, op.id(), &[JobKind::Index], &Default::default(), &[])
        })?;
        if let Some(task) = task {
            process(session, op, &task, stop, counts)?;
        } else if state.phase == IndexState::Ready && !cleanup {
            return Ok(());
        }
    }
}

fn process(
    session: &ProjectSession,
    op: &OpHandle<'_>,
    task: &Claimed,
    stop: &impl Fn() -> bool,
    counts: &mut Counts,
) -> Result<(), DbError> {
    let mut note_text: Option<(String, note::SearchVersion, zeroize::Zeroizing<Vec<u8>>)> = None;
    while !stop() {
        let Some(target) = session.db.read(|view| store::target(view, task))? else {
            op.write(|tx| store::settle(tx, task, false))?;
            counts.superseded += 1;
            return Ok(());
        };
        let proof = match session.db.read(|view| source::proof(view, &target)) {
            Ok(proof) => proof,
            Err(_) => return fail_target(op, task, &target, counts),
        };
        if note_text
            .as_ref()
            .is_some_and(|(cached, _, _)| cached != &proof)
        {
            note_text = None;
        }
        let mut progress = target
            .progress
            .clone()
            .filter(|p| p.proof == proof)
            .unwrap_or_else(|| Progress {
                proof,
                ..Progress::default()
            });
        let build = if target
            .progress
            .as_ref()
            .is_some_and(|p| p.proof == progress.proof)
        {
            target.build.clone().ok_or_else(|| SqlError::row_shape(0))?
        } else {
            store::id()?
        };
        if target.channel == Channel::Note
            && progress.proof != "empty"
            && progress.proof != "deleted"
            && note_text.is_none()
        {
            let input = session.db.read(|view| {
                let version = note::search_version(view, &target.document, None)?
                    .ok_or_else(|| SqlError::row_shape(0))?;
                if format!("{}/{}", version.note_id, version.version_id) != progress.proof {
                    return Err(SqlError::row_shape(0));
                }
                let bytes = note::search_text(view, session, &target.document, &version)?;
                Ok((version, bytes))
            });
            match input {
                Ok((version, bytes)) => note_text = Some((progress.proof.clone(), version, bytes)),
                Err(_) => return fail_target(op, task, &target, counts),
            }
        }
        let field = if let Some((_, version, bytes)) = note_text
            .as_ref()
            .filter(|_| target.channel == Channel::Note)
        {
            if progress.slot == 1 {
                None
            } else {
                let text = std::str::from_utf8(bytes).map_err(|_| SqlError::row_shape(0))?;
                let mut windows = Vec::new();
                stage(
                    &mut windows,
                    &mut progress,
                    SearchField::NoteText,
                    &version.note_id,
                    &version.version_id,
                    text,
                )?;
                if progress.offset == 0 {
                    progress.slot = 1;
                }
                if !save(
                    session, op, task, &target, &build, &progress, &windows, false,
                )? {
                    counts.superseded += 1;
                }
                continue;
            }
        } else {
            match session
                .db
                .read(|view| source::next(view, &target, &mut progress))
            {
                Ok(source::Step::End) => None,
                Ok(source::Step::Skip(next)) => {
                    if !save(session, op, task, &target, &build, &next, &[], false)? {
                        counts.superseded += 1;
                    }
                    continue;
                }
                Ok(source::Step::Field(field)) => Some(field),
                Err(_) => return fail_target(op, task, &target, counts),
            }
        };
        let Some(field) = field else {
            if save(session, op, task, &target, &build, &progress, &[], true)? {
                if progress.wrote {
                    counts.indexed += 1;
                } else {
                    counts.empty += 1;
                }
            } else {
                counts.superseded += 1;
            }
            return Ok(());
        };
        let mut windows = Vec::new();
        stage(
            &mut windows,
            &mut progress,
            field.field,
            &field.id,
            &field.version,
            &field.text,
        )?;
        if progress.offset == 0 {
            source::advance_field(target.channel, &mut progress);
        }
        if !save(
            session, op, task, &target, &build, &progress, &windows, false,
        )? {
            counts.superseded += 1;
        }
    }
    Ok(()) // 长操作收尾会把没有结清的尝试退回；下次用目标和来源证明续建。
}

fn stage<'a>(
    windows: &mut Vec<Window<'a>>,
    progress: &mut Progress,
    field: SearchField,
    id: &'a str,
    version: &'a str,
    text: &'a str,
) -> Result<(), SqlError> {
    let mut bytes = 0;
    let start = Instant::now();
    while windows.len() < 64 && start.elapsed() < Duration::from_millis(100) {
        let text_left = text
            .get(progress.offset..)
            .ok_or_else(|| SqlError::row_shape(0))?;
        if text_left.is_empty() {
            progress.offset = 0;
            return Ok(());
        }
        let (end, next) = literal::window(text_left);
        let slice = &text_left[..end];
        let tokens = literal::encode(slice);
        let note = (field == SearchField::NoteText).then_some(slice);
        bytes += tokens.len() + note.map_or(0, str::len);
        if bytes > 512 * 1024 {
            return Ok(());
        }
        windows.push(Window {
            field,
            source: id,
            version,
            ordinal: progress.ordinal,
            start: progress.offset,
            end: progress.offset + end,
            note,
            tokens,
        });
        progress.wrote = true;
        if let Some(next) = next {
            progress.offset += next;
        } else {
            progress.offset = 0;
            return Ok(());
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn save(
    session: &ProjectSession,
    op: &OpHandle<'_>,
    task: &Claimed,
    target: &Target,
    build: &str,
    progress: &Progress,
    windows: &[Window<'_>],
    publish: bool,
) -> Result<bool, DbError> {
    if !windows.is_empty() {
        let bytes: u64 = windows
            .iter()
            .map(|w| (w.tokens.len() + w.note.map_or(0, str::len)) as u64)
            .sum();
        // 可用空间已经扣除仍在磁盘上的旧页与 WAL，另外预留新页、WAL 和检查点余量。
        if clairmap_platform::source::free_space(&session.dir).unwrap_or(0)
            < RESERVE_BYTES + bytes * 4
        {
            return Err(DbError::InvalidOptions("索引空间不足"));
        }
    }
    Ok(op.write(|tx| {
        let deadline = Instant::now() + Duration::from_millis(100);
        let view = tx.query_view();
        if !jobs::owns_attempt(&view, task)?
            || !store::target(&view, task)?.is_some_and(|t| {
                t.epoch == target.epoch
                    && t.revision == target.revision
                    && t.progress == target.progress
                    && t.build == target.build
            })
        {
            return Ok(false);
        }
        if source::proof(&view, target)? != progress.proof {
            return Ok(false);
        }
        let mut resume = progress.clone();
        for (i, window) in windows.iter().enumerate() {
            // 不撤掉本批已完成的窗：提交与下一窗起点成对保存，可从该起点继续。
            if i > 0 && Instant::now() >= deadline {
                resume.offset = window.start;
                resume.wrote = true;
                if target.channel != Channel::Note && progress.offset == 0 {
                    resume.slot = (progress.slot + source::slots(target.channel) - 1)
                        % source::slots(target.channel);
                } else if target.channel == Channel::Note {
                    resume.slot = 0;
                }
                break;
            }
            store::insert(tx, target, build, window)?;
        }
        store::update(
            tx,
            target,
            Some(build),
            (!publish).then_some(&resume),
            if publish { "published" } else { "pending" },
        )?;
        if publish {
            store::handoff(tx, target, task)?;
            store::settle(tx, task, false)?;
        }
        Ok::<_, SqlError>(true)
    })?)
}

fn fail_target(
    op: &OpHandle<'_>,
    task: &Claimed,
    target: &Target,
    counts: &mut Counts,
) -> Result<(), DbError> {
    let failed = op.write(|tx| {
        let view = tx.query_view();
        if !jobs::owns_attempt(&view, task)? {
            return Ok(false);
        }
        let current = store::target(&view, task)?.is_some_and(|t| t.revision == target.revision);
        if current {
            store::update(tx, target, None, None, "failed")?;
        }
        store::handoff(tx, target, task)?;
        store::settle(tx, task, current)?;
        Ok::<_, SqlError>(current)
    })?;
    if failed {
        counts.failed += 1;
    } else {
        counts.superseded += 1;
    }
    Ok(())
}
