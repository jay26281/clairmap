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
const BATCH_ITEMS: usize = 64;
const BATCH_BYTES: usize = 512 * 1024;
const BATCH_TIME: Duration = Duration::from_millis(100);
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
    budget: Duration,
    interrupt: Option<&AtomicBool>,
) -> Result<IndexRun, DbError> {
    run_with_budget(session, mode, archived, interrupt, || {
        let started = Instant::now();
        move || started.elapsed() >= budget
    })
}

fn run_with_budget<B: Fn() -> bool>(
    session: &ProjectSession,
    mode: IndexMode,
    archived: bool,
    interrupt: Option<&AtomicBool>,
    start_budget: impl FnOnce() -> B,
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
    // 预约、打开库及登记审计不属于索引的消费预算。
    let expired = start_budget();
    let cancelled = || interrupt.is_some_and(|flag| flag.load(Ordering::Relaxed));
    let mut counts = Counts::default();
    let result = consume(session, &op, mode, &expired, &cancelled, &mut counts);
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
        budget_reached: !interrupted
            && expired()
            && (index.pending != 0 || index.state == IndexState::Building),
        interrupted,
        index,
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
    expired: &impl Fn() -> bool,
    cancelled: &impl Fn() -> bool,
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
        while !expired()
            && !cancelled()
            && op.write(|tx| store::retry(tx, &state.epoch, WORK_PAGE))? != 0
        {}
    }
    let mut attempted = false;
    loop {
        if cancelled() || (attempted && expired()) {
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
            process(session, op, &task, expired, cancelled, counts)?;
        } else if state.phase == IndexState::Ready && !cleanup {
            return Ok(());
        }
        attempted = true;
    }
}

fn process(
    session: &ProjectSession,
    op: &OpHandle<'_>,
    task: &Claimed,
    expired: &impl Fn() -> bool,
    cancelled: &impl Fn() -> bool,
    counts: &mut Counts,
) -> Result<(), DbError> {
    let mut note_text: Option<(String, note::SearchVersion, zeroize::Zeroizing<Vec<u8>>)> = None;
    let mut attempted = false;
    while !cancelled() && (!attempted || !expired()) {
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
        let progress = target
            .progress
            .clone()
            .filter(|p| p.proof == proof)
            .unwrap_or_else(|| Progress {
                proof,
                ..Progress::default()
            });
        let start = progress.clone();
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
        let batch = if let Some((_, version, bytes)) = note_text
            .as_ref()
            .filter(|_| target.channel == Channel::Note)
        {
            let text = std::str::from_utf8(bytes).map_err(|_| SqlError::row_shape(0))?;
            let mut batch = Batch::new(progress);
            if batch.progress.slot == 1 {
                batch.complete = true;
            } else if !cancelled() {
                let deadline = Instant::now() + BATCH_TIME;
                batch.stage(
                    target.channel,
                    Field {
                        field: SearchField::NoteText,
                        source: &version.note_id,
                        version: &version.version_id,
                        text,
                    },
                    &|| cancelled() || Instant::now() >= deadline,
                )?;
                batch.complete = batch.progress.slot == 1;
            }
            batch
        } else {
            match session
                .db
                .read(|view| prepare_fields(view, &target, progress, cancelled))
            {
                Ok(batch) => batch,
                Err(_) => return fail_target(op, task, &target, counts),
            }
        };
        if !batch.complete && batch.windows.is_empty() && cancelled() && start == batch.progress {
            return Ok(());
        }
        match save(session, op, task, &target, &build, &batch)? {
            Saved::Published if batch.progress.wrote => {
                counts.indexed += 1;
                return Ok(());
            }
            Saved::Published => {
                counts.empty += 1;
                return Ok(());
            }
            Saved::Superseded => counts.superseded += 1,
            Saved::Pending => {}
        }
        attempted = true;
    }
    Ok(()) // 长操作收尾会把没有结清的尝试退回；下次用目标和来源证明续建。
}

struct Field<'a> {
    field: SearchField,
    source: &'a str,
    version: &'a str,
    text: &'a str,
}

struct Batch {
    windows: Vec<(Progress, Window)>,
    progress: Progress,
    bytes: usize,
    complete: bool,
    steps: usize,
    byte_limited: bool,
}

impl Batch {
    fn new(progress: Progress) -> Self {
        Self {
            windows: Vec::new(),
            progress,
            bytes: 0,
            complete: false,
            steps: 0,
            byte_limited: false,
        }
    }

    fn full(&self, stop: &impl Fn() -> bool) -> bool {
        self.byte_limited || self.steps >= BATCH_ITEMS || stop()
    }

    /// 整个字段可以跨批；每个窗口保留精确的续写游标，写锁下提前让出时不会跳过后面的字段。
    fn stage(
        &mut self,
        channel: Channel,
        field: Field<'_>,
        stop: &impl Fn() -> bool,
    ) -> Result<(), SqlError> {
        loop {
            let left = field
                .text
                .get(self.progress.offset..)
                .ok_or_else(|| SqlError::row_shape(0))?;
            if left.is_empty() {
                self.advance(channel);
                return Ok(());
            }
            let (end, next) = literal::window(left);
            let slice = &left[..end];
            let tokens = literal::encode(slice);
            let note = (field.field == SearchField::NoteText).then_some(slice);
            let bytes = tokens.len() + note.map_or(0, str::len);
            if self.bytes + bytes > BATCH_BYTES {
                // 保留此字段待续；不改变该窗的偏移。标记为满，避免在本批再次尝试。
                self.byte_limited = true;
                return Ok(());
            }
            self.bytes += bytes;
            self.windows.push((
                self.progress.clone(),
                Window {
                    field: field.field,
                    source: field.source.to_string(),
                    version: field.version.to_string(),
                    ordinal: self.progress.ordinal,
                    start: self.progress.offset,
                    end: self.progress.offset + end,
                    note: note.map(str::to_owned),
                    tokens,
                },
            ));
            self.progress.wrote = true;
            if let Some(next) = next {
                self.progress.offset += next;
                self.steps += 1;
                if self.full(stop) {
                    return Ok(());
                }
            } else {
                self.advance(channel);
                return Ok(());
            }
        }
    }

    fn advance(&mut self, channel: Channel) {
        if channel == Channel::Note {
            self.progress.slot = 1;
            self.progress.offset = 0;
        } else {
            source::advance_field(channel, &mut self.progress);
        }
        self.steps += 1;
    }

    fn write_progress(&self, inserted: usize) -> (&Progress, bool) {
        self.windows
            .get(inserted)
            .map_or((&self.progress, self.complete), |(next, _)| (next, false))
    }
}

fn prepare_fields(
    view: &crate::infra::db::Query<'_>,
    target: &Target,
    progress: Progress,
    stop: &impl Fn() -> bool,
) -> Result<Batch, SqlError> {
    let mut batch = Batch::new(progress);
    let deadline = Instant::now() + BATCH_TIME;
    let yield_batch = || stop() || Instant::now() >= deadline;
    // 进程被调度器挂起也给首个字段一次机会；否则反复抢不到 100 ms 时间片会毫无进展。
    while !stop() && (batch.steps == 0 || !batch.full(&yield_batch)) {
        let checkpoint = batch.progress.clone();
        match source::next(view, target, &mut batch.progress)? {
            source::Step::End => {
                batch.complete = true;
                break;
            }
            source::Step::Skip(next) => {
                batch.progress = next;
                batch.steps += 1;
            }
            source::Step::Field(field) => {
                let first = batch.windows.len();
                batch.stage(
                    target.channel,
                    Field {
                        field: field.field,
                        source: &field.id,
                        version: &field.version,
                        text: &field.text,
                    },
                    &yield_batch,
                )?;
                if let Some((resume, _)) = batch.windows.get_mut(first) {
                    *resume = checkpoint;
                } else if batch.byte_limited {
                    batch.progress = checkpoint;
                }
            }
        }
    }
    Ok(batch)
}

#[derive(PartialEq, Eq)]
enum Saved {
    Pending,
    Published,
    Superseded,
}

fn save(
    session: &ProjectSession,
    op: &OpHandle<'_>,
    task: &Claimed,
    target: &Target,
    build: &str,
    batch: &Batch,
) -> Result<Saved, DbError> {
    // 可用空间已经扣除仍在磁盘上的旧页与 WAL；再预留新页、WAL 和检查点余量。
    if !batch.windows.is_empty()
        && clairmap_platform::source::free_space(&session.dir).unwrap_or(0)
            < RESERVE_BYTES + batch.bytes as u64 * 4
    {
        return Err(DbError::InvalidOptions("索引空间不足"));
    }
    Ok(op.write(|tx| {
        let deadline = Instant::now() + BATCH_TIME;
        let view = tx.query_view();
        if !jobs::owns_attempt(&view, task)?
            || !store::target(&view, task)?.is_some_and(|t| {
                t.epoch == target.epoch
                    && t.revision == target.revision
                    && t.progress == target.progress
                    && t.build == target.build
            })
            || source::proof(&view, target)? != batch.progress.proof
        {
            return Ok(Saved::Superseded);
        }
        let mut inserted = 0;
        for (_, window) in &batch.windows {
            if inserted > 0 && Instant::now() >= deadline {
                break;
            }
            store::insert(tx, target, build, window)?;
            inserted += 1;
        }
        let (progress, publish) = batch.write_progress(inserted);
        store::update(
            tx,
            target,
            Some(build),
            (!publish).then_some(progress),
            if publish { "published" } else { "pending" },
        )?;
        if publish {
            store::handoff(tx, target, task)?;
            store::settle(tx, task, false)?;
        }
        Ok::<_, SqlError>(if publish {
            Saved::Published
        } else {
            Saved::Pending
        })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sch_001_gui_budget_commits_a_batch_and_resumes_until_complete() {
        let project = ingest::test_support::TestProject::new();
        let session = &project.session;
        note::add_note(session, &"测试索引窗口".repeat(30_000), &Default::default()).unwrap();
        let run =
            || run_with_budget(session, IndexMode::Continue, false, None, || || true).unwrap();
        let first = run();
        assert!(first.budget_reached);
        let committed = session
            .db
            .read(|view| {
                view.query_i64(
                    "SELECT count(*) FROM sch_doc_state WHERE build_id IS NOT NULL",
                    &[],
                )
            })
            .unwrap();
        assert_eq!(committed, 1);
        let mut remaining = first.remaining;
        for _ in 0..256 {
            let result = run();
            remaining = result.remaining;
            if remaining == 0 {
                assert!(!result.budget_reached);
                break;
            }
        }
        assert_eq!(remaining, 0);
    }

    #[test]
    fn sch_001_search_batch_groups_small_fields_and_resumes_at_first_unwritten_window() {
        let fields = [
            (SearchField::FileName, "索引合成文件"),
            (SearchField::Source, "索引合成来源"),
            (SearchField::OriginUrl, "索引合成地址"),
        ];
        let mut batch = Batch::new(Progress::default());
        for (kind, text) in fields {
            batch
                .stage(
                    Channel::Metadata,
                    Field {
                        field: kind,
                        source: "fixture",
                        version: "",
                        text,
                    },
                    &|| false,
                )
                .unwrap();
        }
        batch.complete = true;
        assert_eq!(batch.windows.len(), 3);
        let (resume, publish) = batch.write_progress(1);
        assert!(!publish);
        assert_eq!((resume.slot, resume.offset, resume.wrote), (1, 0, true));
        let (end, publish) = batch.write_progress(3);
        assert!(publish);
        assert_eq!(end.slot, 3);
    }

    #[test]
    fn sch_001_search_batch_byte_limit_keeps_the_first_unwritten_note_window() {
        let text = "索".repeat(100_000);
        let field = || Field {
            field: SearchField::NoteText,
            source: "fixture",
            version: "v1",
            text: &text,
        };
        let mut batch = Batch::new(Progress::default());
        // 直接填到只剩一窗，避免让测试依赖本机在 100 ms 内能编码多少字节。
        batch.bytes = BATCH_BYTES - 100_000;
        batch.stage(Channel::Note, field(), &|| false).unwrap();
        assert_eq!(batch.windows.len(), 1);
        assert!(batch.byte_limited);
        let (resume, publish) = batch.write_progress(1);
        assert!(!publish);
        assert!(resume.offset > 0);
        let offset = resume.offset;
        let mut next = Batch::new(resume.clone());
        next.stage(Channel::Note, field(), &|| true).unwrap();
        assert_eq!(next.windows[0].1.start, offset);
    }
}
