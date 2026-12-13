//! 只访问本模块派生表。作业与权威源由调用方并入同一事务。

use clairmap_contracts::parse_cmd::ReasonCount;
use clairmap_contracts::pipeline::IndexFailureReason;
use clairmap_contracts::search::{IndexState, IndexStatus, SearchField};
use serde::{Deserialize, Serialize};

use crate::infra::db::{Query, SqlError, Tx, enum_text, parse_enum};
use crate::infra::ids::uuid_v7;
use crate::infra::jobs::{self, JobKind, TaskState};

pub(super) const VERSION: u32 = 1;

use super::Channel;

impl Channel {
    fn label(self) -> &'static str {
        match self {
            Self::Metadata => "metadata",
            Self::Note => "note",
            Self::Ir => "ir",
        }
    }
    fn from_label(s: &str) -> Result<Self, SqlError> {
        Self::ALL
            .into_iter()
            .find(|c| c.label() == s)
            .ok_or_else(|| SqlError::row_shape(0))
    }
}

pub(super) struct State {
    pub epoch: String,
    pub phase: IndexState,
    pub cursor: String,
    pub version: u32,
}

pub(super) fn state(view: &Query<'_>) -> Result<Option<State>, SqlError> {
    if view.query_i64(
        "SELECT count(*) FROM sqlite_schema WHERE type = 'table' AND name = 'sch_state'",
        &[],
    )? == 0
    {
        return Ok(None);
    }
    Ok(Some(
        view.query_opt(
            "SELECT epoch, phase, cursor, version FROM sch_state WHERE key = 'index'",
            &[],
            |row| {
                let version = number(row.get_i64(3)?)?;
                let phase = if version != VERSION {
                    IndexState::Incompatible
                } else {
                    parse_enum(&row.get_text(1)?).ok_or_else(|| SqlError::row_shape(1))?
                };
                Ok(State {
                    epoch: row.get_text(0)?,
                    phase,
                    cursor: row.get_text(2)?,
                    version,
                })
            },
        )?
        .ok_or_else(|| SqlError::row_shape(0))?,
    ))
}

pub(super) fn status(view: &Query<'_>) -> Result<IndexStatus, SqlError> {
    let Some(state) = state(view)? else {
        return Ok(IndexStatus {
            state: IndexState::Unbuilt,
            index_version: None,
            pending: 0,
            failed: 0,
            failed_by_reason: Vec::new(),
        });
    };
    let count = |status: &str| -> Result<u64, SqlError> {
        number(view.query_i64(
            "SELECT count(*) FROM sch_doc_state WHERE epoch = ?1 AND status = ?2",
            &[(&state.epoch).into(), status.into()],
        )?)
    };
    let failed = count("failed")?;
    let failed_by_reason = if failed == 0 {
        Vec::new()
    } else {
        let reason = failure_column(view)?;
        view.query_all(
            &format!("SELECT {reason}, count(*) FROM sch_doc_state WHERE epoch = ?1 AND status = 'failed' GROUP BY 1"),
            &[(&state.epoch).into()],
            |r| Ok(ReasonCount { reason: r.get_text(0)?, count: number(r.get_i64(1)?)? }),
        )?
    };
    Ok(IndexStatus {
        state: state.phase,
        index_version: Some(state.version),
        pending: count("pending")?,
        failed,
        failed_by_reason,
    })
}

pub(super) fn failure_column(view: &Query<'_>) -> Result<&'static str, SqlError> {
    let migrated = crate::infra::db::has_migration(view, "sch", 2)?;
    Ok(if migrated {
        "coalesce(failure_reason, 'internal')"
    } else {
        "'internal'"
    })
}

pub(super) fn pipeline_due(view: &Query<'_>) -> Result<Option<IndexState>, SqlError> {
    let Some(state) = state(view)? else {
        return Ok(Some(IndexState::Unbuilt));
    };
    if state.phase != IndexState::Ready {
        return Ok(Some(state.phase));
    }
    let pending = view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM sch_doc_state WHERE epoch=?1 AND status='pending')",
        &[(&state.epoch).into()],
    )?;
    Ok((pending != 0).then_some(state.phase))
}

pub(super) fn id() -> Result<String, SqlError> {
    uuid_v7().map_err(|_| SqlError::id_unavailable())
}
pub(super) fn number<T: TryFrom<i64>>(n: i64) -> Result<T, SqlError> {
    T::try_from(n).map_err(|_| SqlError::row_shape(0))
}

pub(super) fn start_epoch(tx: &mut Tx<'_>) -> Result<(), SqlError> {
    tx.execute("UPDATE sch_state SET epoch = ?1, version = ?2, phase = 'building', cursor = '' WHERE key = 'index'", &[(&id()?).into(), VERSION.into()])?;
    Ok(())
}

pub(super) fn advance(tx: &mut Tx<'_>, cursor: Option<&str>) -> Result<(), SqlError> {
    tx.execute("UPDATE sch_state SET cursor = coalesce(?1, cursor), phase = CASE WHEN ?1 IS NULL THEN 'ready' ELSE phase END WHERE key = 'index'", &[cursor.into()])?;
    Ok(())
}

pub(super) fn mark(
    tx: &mut Tx<'_>,
    epoch: &str,
    document: &str,
    channels: &[Channel],
    scan: bool,
) -> Result<(), SqlError> {
    let mut needed = Vec::new();
    for channel in channels {
        if !scan || tx.query_opt("SELECT 1 FROM sch_doc_state WHERE epoch = ?1 AND document_id = ?2 AND channel = ?3", &[epoch.into(), document.into(), channel.label().into()], |r| r.get_i64(0))?.is_none() {
            needed.push(channel);
        }
    }
    if needed.is_empty() {
        return Ok(());
    }
    let task = wake(tx, document)?;
    for channel in needed {
        tx.execute("INSERT OR IGNORE INTO sch_retired (build_id) SELECT build_id FROM sch_doc_state \
                    WHERE epoch = ?1 AND document_id = ?2 AND channel = ?3 AND build_id IS NOT NULL",
            &[epoch.into(), document.into(), channel.label().into()])?;
        tx.execute("INSERT INTO sch_doc_state (epoch, document_id, channel, revision, task_id, status) \
                    VALUES (?1, ?2, ?3, ?4, ?5, 'pending') ON CONFLICT(epoch, document_id, channel) DO UPDATE SET \
                    revision = excluded.revision, task_id = excluded.task_id, status = 'pending', build_id = NULL, progress = NULL, failure_reason = NULL",
            &[epoch.into(), document.into(), channel.label().into(), (&id()?).into(), (&task).into()])?;
    }
    Ok(())
}

fn wake(tx: &mut Tx<'_>, document: &str) -> Result<String, SqlError> {
    jobs::enqueue_next(tx, JobKind::Index, document)?;
    // 若崩溃恢复后同一文档有两代 queued，复用最新的 queued，而非可能已结清的新代。
    jobs::index_queued(&tx.query_view(), document)?.ok_or_else(|| SqlError::row_shape(0))
}

pub(super) fn retry(tx: &mut Tx<'_>, epoch: &str, limit: u32) -> Result<usize, SqlError> {
    let failed = tx.query_all("SELECT document_id, channel FROM sch_doc_state WHERE epoch = ?1 AND status = 'failed' ORDER BY document_id, channel LIMIT ?2", &[epoch.into(), limit.into()], |r| Ok((r.get_text(0)?, Channel::from_label(&r.get_text(1)?)?)))?;
    for (document, channel) in &failed {
        mark(tx, epoch, document, &[*channel], false)?;
    }
    Ok(failed.len())
}

#[derive(Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Progress {
    pub proof: String,
    pub source: String,
    pub ordinal: u32,
    pub slot: usize,
    pub offset: usize,
    pub wrote: bool,
}

#[derive(PartialEq, Eq)]
pub(super) struct Target {
    pub epoch: String,
    pub document: String,
    pub channel: Channel,
    pub revision: String,
    pub build: Option<String>,
    pub progress: Option<Progress>,
}

pub(super) fn targets(
    view: &Query<'_>,
    task: &jobs::Claimed,
    limit: u32,
) -> Result<Vec<Target>, SqlError> {
    view.query_all("SELECT d.epoch, d.channel, d.revision, d.build_id, d.progress FROM sch_doc_state d \
                    WHERE d.epoch = (SELECT epoch FROM sch_state WHERE key = 'index' AND version = ?2) \
                      AND d.task_id = ?1 AND d.status = 'pending' AND d.document_id = ?3 \
                    ORDER BY d.channel LIMIT ?4", &[(&task.task_id).into(), VERSION.into(), (&task.subject_id).into(), limit.into()], |r| {
        let progress = r.get_opt_text(4)?.map(|s| serde_json::from_str(&s).map_err(|_| SqlError::row_shape(4))).transpose()?;
        Ok(Target { epoch: r.get_text(0)?, document: task.subject_id.clone(), channel: Channel::from_label(&r.get_text(1)?)?, revision: r.get_text(2)?, build: r.get_opt_text(3)?, progress })
    })
}

pub(super) fn target(view: &Query<'_>, task: &jobs::Claimed) -> Result<Option<Target>, SqlError> {
    Ok(targets(view, task, 1)?.pop())
}

pub(super) fn update(
    tx: &mut Tx<'_>,
    target: &Target,
    build: Option<&str>,
    progress: Option<&Progress>,
    changed: &str,
) -> Result<(), SqlError> {
    if let Some(old) = target.build.as_deref()
        && Some(old) != build
    {
        tx.execute(
            "INSERT OR IGNORE INTO sch_retired (build_id) VALUES (?1)",
            &[old.into()],
        )?;
    }
    let encoded = progress
        .map(serde_json::to_string)
        .transpose()
        .map_err(|_| SqlError::row_shape(0))?;
    let n = tx.execute("UPDATE sch_doc_state SET build_id = ?1, progress = ?2, status = ?3 \
                WHERE epoch = ?4 AND document_id = ?5 AND channel = ?6 AND revision = ?7 AND status = 'pending'",
        &[build.into(), encoded.as_deref().into(), changed.into(), (&target.epoch).into(), (&target.document).into(), target.channel.label().into(), (&target.revision).into()])?;
    if n != 1 {
        return Err(SqlError::row_shape(0));
    }
    Ok(())
}

pub(super) fn record_failure(
    tx: &mut Tx<'_>,
    target: &Target,
    reason: IndexFailureReason,
) -> Result<(), SqlError> {
    update(tx, target, None, None, "failed")?;
    tx.execute(
        "UPDATE sch_doc_state SET failure_reason = ?1 WHERE epoch = ?2 AND document_id = ?3 AND channel = ?4",
        &[reason.as_str().into(), (&target.epoch).into(), (&target.document).into(), target.channel.label().into()],
    )?;
    Ok(())
}

pub(super) struct Mapping {
    pub rid: i64,
    pub document: String,
    pub field: SearchField,
    pub source: String,
    pub version: String,
    pub ordinal: u32,
    pub start: usize,
    pub end: usize,
    pub note: Option<String>,
    pub visible: bool,
}

pub(super) struct Window {
    pub field: SearchField,
    pub source: String,
    pub version: String,
    pub ordinal: u32,
    pub start: usize,
    pub end: usize,
    pub note: Option<String>,
    pub tokens: String,
}

pub(super) fn insert(
    tx: &mut Tx<'_>,
    target: &Target,
    build: &str,
    w: &Window,
) -> Result<(), SqlError> {
    let rid = tx.query_opt("INSERT INTO sch_block_map (epoch, document_id, channel, build_id, field, source_id, source_version, ordinal, start_byte, end_byte, note_window) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) RETURNING rid",
        &[(&target.epoch).into(), (&target.document).into(), target.channel.label().into(), build.into(), (&enum_text(&w.field).ok_or_else(|| SqlError::row_shape(0))?).into(), w.source.as_str().into(), w.version.as_str().into(), w.ordinal.into(), (w.start as i64).into(), (w.end as i64).into(), w.note.as_deref().into()], |r| r.get_i64(0))?.ok_or_else(|| SqlError::row_shape(0))?;
    tx.execute(
        "INSERT INTO sch_fts (rowid, literal) VALUES (?1, ?2)",
        &[rid.into(), (&w.tokens).into()],
    )?;
    Ok(())
}

/// 有界估计词频。只取 FTS 行键，常见词到达上限即停止。
pub(super) fn sample_frequency(
    view: &Query<'_>,
    phrase: &str,
    limit: u32,
) -> Result<i64, SqlError> {
    view.query_i64(
        "SELECT count(*) FROM (SELECT rowid FROM sch_fts WHERE sch_fts MATCH ?1 LIMIT ?2)",
        &[phrase.into(), limit.into()],
    )
}

/// 用在职构建的行键范围约束 FTS 查询。索引末尾的隐式 rowid 允许直接取两个端点。
pub(super) fn candidate_bounds(
    view: &Query<'_>,
    epoch: &str,
    document: &str,
) -> Result<Option<(i64, i64)>, SqlError> {
    let bounds = view.query_all(
        "SELECT
          (SELECT rid FROM sch_block_map WHERE epoch=d.epoch AND document_id=d.document_id
           AND channel=d.channel AND build_id=d.build_id ORDER BY rid LIMIT 1),
          (SELECT rid FROM sch_block_map WHERE epoch=d.epoch AND document_id=d.document_id
           AND channel=d.channel AND build_id=d.build_id ORDER BY rid DESC LIMIT 1)
         FROM sch_doc_state d WHERE epoch=?1 AND document_id=?2 AND status='published'",
        &[epoch.into(), document.into()],
        |row| Ok((row.get_opt_i64(0)?, row.get_opt_i64(1)?)),
    )?;
    Ok(bounds
        .into_iter()
        .filter_map(|(lo, hi)| lo.zip(hi))
        .reduce(|(lo, hi), (next_lo, next_hi)| (lo.min(next_lo), hi.max(next_hi))))
}

pub(super) fn seed_documents(
    view: &Query<'_>,
    epoch: &str,
    phrase: &str,
    limit: u32,
) -> Result<Vec<Option<String>>, SqlError> {
    view.query_all(
        "SELECT m.document_id,
                coalesce(m.epoch=?2 AND d.status='published' AND d.build_id=m.build_id, 0)
         FROM sch_fts f LEFT JOIN sch_block_map m ON m.rid=f.rowid
         LEFT JOIN sch_doc_state d ON d.epoch=m.epoch AND d.document_id=m.document_id AND d.channel=m.channel
         WHERE sch_fts MATCH ?1 ORDER BY f.rowid DESC LIMIT ?3",
        &[phrase.into(), epoch.into(), limit.into()],
        |row| Ok((row.get_text(0)?, row.get_i64(1)? != 0)),
    ).map(|seeds| seeds.into_iter().map(|(document, live)| live.then_some(document)).collect())
}

/// 先按 FTS 行键推进，连未发布的候选也计入预算。左连接发现孤立词元时不伪报空结果。
pub(super) fn candidates(
    view: &Query<'_>,
    epoch: &str,
    phrase: &str,
    bounds: (i64, i64),
    limit: u32,
    document: Option<&str>,
) -> Result<Vec<Mapping>, SqlError> {
    view.query_all("SELECT f.rowid, m.document_id, m.field, m.source_id, m.source_version, m.ordinal, m.start_byte, m.end_byte, m.note_window, \
          coalesce(d.status = 'published' AND m.epoch = ?2 AND d.build_id = m.build_id, 0) \
          FROM sch_fts f LEFT JOIN sch_block_map m ON m.rid = f.rowid \
          LEFT JOIN sch_doc_state d ON d.epoch = m.epoch AND d.document_id = m.document_id AND d.channel = m.channel \
          WHERE sch_fts MATCH ?1 AND f.rowid < ?3 AND f.rowid >= ?6 AND (?5 IS NULL OR m.document_id = ?5) ORDER BY f.rowid DESC LIMIT ?4",
        &[phrase.into(), epoch.into(), bounds.1.into(), limit.into(), document.into(), bounds.0.into()], |r| Ok(Mapping {
            rid: r.get_i64(0)?, document: r.get_text(1)?, field: parse_enum(&r.get_text(2)?).ok_or_else(|| SqlError::row_shape(2))?, source: r.get_text(3)?, version: r.get_text(4)?, ordinal: number(r.get_i64(5)?)?, start: number(r.get_i64(6)?)?, end: number(r.get_i64(7)?)?, note: r.get_opt_text(8)?, visible: r.get_i64(9)? != 0,
        }))
}

/// 批量清理失效构建，不反复扫描健康索引行。
pub(super) fn clean(tx: &mut Tx<'_>, epoch: &str) -> Result<bool, SqlError> {
    let old = tx.query_all("SELECT epoch, document_id, channel, build_id FROM sch_doc_state WHERE epoch < ?1 OR epoch > ?1 LIMIT 32", &[epoch.into()], |r| {
        Ok((r.get_text(0)?, r.get_text(1)?, r.get_text(2)?, r.get_opt_text(3)?))
    })?;
    for (epoch, doc, channel, build) in &old {
        if let Some(build) = build {
            tx.execute(
                "INSERT OR IGNORE INTO sch_retired (build_id) VALUES (?1)",
                &[build.into()],
            )?;
        }
        tx.execute(
            "DELETE FROM sch_doc_state WHERE epoch = ?1 AND document_id = ?2 AND channel = ?3",
            &[epoch.into(), doc.into(), channel.into()],
        )?;
    }
    let builds = tx.query_all(
        "SELECT build_id FROM sch_retired ORDER BY build_id LIMIT 8",
        &[],
        |r| r.get_text(0),
    )?;
    let mut left = 64_u32;
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(100);
    for build in &builds {
        if left == 0 || std::time::Instant::now() >= deadline {
            break;
        }
        let page = tx.query_all(
            "SELECT rid FROM sch_block_map WHERE build_id = ?1 LIMIT ?2",
            &[build.into(), left.into()],
            |r| r.get_i64(0),
        )?;
        let mut removed = 0;
        for rid in &page {
            if std::time::Instant::now() >= deadline {
                break;
            }
            tx.execute("DELETE FROM sch_fts WHERE rowid = ?1", &[(*rid).into()])?;
            tx.execute("DELETE FROM sch_block_map WHERE rid = ?1", &[(*rid).into()])?;
            removed += 1;
        }
        if removed == page.len() && page.len() < left as usize {
            tx.execute(
                "DELETE FROM sch_retired WHERE build_id = ?1",
                &[build.into()],
            )?;
        }
        left -= removed as u32;
    }
    Ok(!old.is_empty() || !builds.is_empty())
}

pub(super) fn settle(tx: &mut Tx<'_>, task: &jobs::Claimed, failed: bool) -> Result<(), SqlError> {
    use crate::infra::sandbox::AttemptOutcome;
    use clairmap_contracts::worker::{AttemptResult, Reason};
    let outcome = if failed {
        AttemptOutcome::bare(AttemptResult::Failed, Some(Reason::SchemaInvalid))
    } else {
        AttemptOutcome::bare(AttemptResult::Done, None)
    };
    let expect = if failed {
        TaskState::Failed
    } else {
        TaskState::Done
    };
    if !matches!(jobs::finish(tx, task, &outcome)?, jobs::Finished::Committed { state, .. } if state == expect)
    {
        return Err(SqlError::row_shape(0));
    }
    Ok(())
}

/// 一个唤醒可能覆盖多条通道；发布一条时把其余目标移到下一次持久唤醒，才能与作业结清同事务。
pub(super) fn handoff(
    tx: &mut Tx<'_>,
    target: &Target,
    task: &jobs::Claimed,
) -> Result<(), SqlError> {
    let params = [(&target.epoch).into(), (&task.task_id).into()];
    if tx.query_view().query_i64(
        "SELECT EXISTS (SELECT 1 FROM sch_doc_state INDEXED BY sch_doc_state_task \
        WHERE epoch = ?1 AND task_id = ?2 AND status = 'pending')",
        &params,
    )? != 0
    {
        let next = wake(tx, &target.document)?;
        tx.execute(
            "UPDATE sch_doc_state INDEXED BY sch_doc_state_task SET task_id = ?3 \
                    WHERE epoch = ?1 AND task_id = ?2 AND status = 'pending'",
            &[params[0], params[1], (&next).into()],
        )?;
    }
    Ok(())
}

pub(super) fn pipeline_counts(view: &Query<'_>) -> Result<(u64, u64, u64), SqlError> {
    let available = |after| {
        crate::modules::ingest::search_document_count_after(view, after)
            .map(|n| n.saturating_mul(Channel::ALL.len() as u64))
    };
    let Some(state) = state(view)? else {
        return Ok((0, 0, available("")?));
    };
    if state.phase == IndexState::Incompatible || state.phase == IndexState::Unbuilt {
        return Ok((0, 0, available("")?));
    }
    // 索引目标和其唤醒任务不同：一次认领取得同一资料的多个通道。
    let params = [(&state.epoch).into()];
    let done = view.query_i64(
        "SELECT count(*) FROM sch_doc_state WHERE epoch=?1 AND status='published'",
        &params,
    )?;
    let mut running = 0;
    for task in jobs::running_tasks(view, JobKind::Index)? {
        running += view.query_i64(
            "SELECT count(*) FROM sch_doc_state WHERE task_id=?1 AND epoch=?2 AND status='pending'",
            &[(&task).into(), (&state.epoch).into()],
        )?;
    }
    let unregistered = if state.phase == IndexState::Building {
        let past_cursor: u64 = number(view.query_i64(
            "SELECT count(*) FROM sch_doc_state WHERE epoch=?1 AND document_id>?2",
            &[(&state.epoch).into(), (&state.cursor).into()],
        )?)?;
        available(&state.cursor)?.saturating_sub(past_cursor)
    } else {
        0
    };
    Ok((number(done)?, number(running)?, unregistered))
}

pub(super) fn pipeline_failures(view: &Query<'_>) -> Result<Vec<jobs::FailureRow>, SqlError> {
    let Some(state) = state(view)? else {
        return Ok(Vec::new());
    };
    let reason = failure_column(view)?;
    // job 模块提供最近一次尝试的事实。目标的 task_id 是这轮失败对应的唤醒。
    let rows = view.query_all(
        &format!(
            "SELECT document_id, channel, {reason}, task_id
                  FROM sch_doc_state WHERE epoch=?1 AND status='failed'"
        ),
        &[(&state.epoch).into()],
        |r| {
            Ok((
                r.get_text(0)?,
                r.get_text(1)?,
                r.get_text(2)?,
                r.get_text(3)?,
            ))
        },
    )?;
    rows.into_iter()
        .map(|(document, channel, reason, task)| {
            let (stamp, attempts) = jobs::attempt_stamp(view, &task)?.unwrap_or_default();
            Ok(jobs::FailureRow {
                id: format!("{document}/{channel}"),
                document,
                reason,
                stamp,
                attempts,
                channel: Some(channel),
            })
        })
        .collect()
}

pub(super) fn retry_target(tx: &mut Tx<'_>, item: &jobs::FailureRow) -> Result<bool, SqlError> {
    let Some(state) = state(&tx.query_view())? else {
        return Ok(false);
    };
    let channel = Channel::from_label(
        item.channel
            .as_deref()
            .ok_or_else(|| SqlError::row_shape(0))?,
    )?;
    mark(tx, &state.epoch, &item.document, &[channel], false)?;
    Ok(true)
}
