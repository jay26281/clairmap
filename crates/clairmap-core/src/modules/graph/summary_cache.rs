//! 后台按图谱读口径统计项目总量。读首页只取已完成且仍与发布快照相符的计数。

use std::collections::BTreeMap;
#[cfg(test)]
use std::path::Path;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use clairmap_contracts::audit::AuditAction;
use clairmap_contracts::entity::ProjectionState;
use serde::{Deserialize, Serialize};

use super::read::{RelationFilter, with_page_budget};
use super::{overview, store};
use crate::infra::db::{
    AuditDetail, DbError, GraphReservation, OpSpec, Query, SqlError, meta_get, meta_set,
};
use crate::infra::jobs::{self, JobKind};
use crate::modules::audit::{changed_within, graph_data_revision};
use crate::modules::project::ProjectSession;
use crate::modules::resolve::{
    self, CheckedDocuments, EvidenceFilter, PageBudget, Position, ReadError, Snapshot,
};
use crate::runtime::Runtime;

const KEY: &str = "grf_overview_totals_v1";
const CHUNK: u32 = 256;

/// 上次数到过这么多（约一两秒的量）就算大项目：等资料停一停再数，不来一份就从头数一遍。
const LARGE: u64 = 4096;
const QUIET: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Input {
    generation: u64,
    revision: u64,
}

/// 数到一半的进度。平时只在内存里往前走，隔一阵才落盘，不为每一小段写一次库、记一条审计。
/// 后台每次推进都换新的引擎，所以按库文件留在进程里；输入或规则变了、换了进程就不用它。
struct Counting {
    input: Input,
    rules: String,
    checked: CheckedDocuments,
    summary: Summary,
    /// 数完以后的重核，连同开始时最近一次提交。中间有人提交过就重来。
    recheck: Option<(u64, CheckedDocuments)>,
    /// 上次落盘的时候；还没落过盘的记开始的时候。
    saved_at: Instant,
    persisted: bool,
}

static COUNTING: Mutex<BTreeMap<PathBuf, Counting>> = Mutex::new(BTreeMap::new());
/// 同时留几个项目的进度。
const MAX_COUNTING: usize = 4;
/// 隔这么久落盘一次；中途被杀最多丢这么多。
const SAVE_EVERY: Duration = Duration::from_secs(120);
/// 被叫停时也落盘，但不比这更勤。
const SAVE_STOPPED: Duration = Duration::from_secs(20);

#[cfg(test)]
thread_local! {
    static SAVE_EVERY_STOP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// 测试逐片看进度：每次叫停都落盘。
#[cfg(test)]
pub(crate) fn with_test_save_every_stop<T>(f: impl FnOnce() -> T) -> T {
    SAVE_EVERY_STOP.set(true);
    let result = f();
    SAVE_EVERY_STOP.set(false);
    result
}

fn save_stopped() -> Duration {
    #[cfg(test)]
    if SAVE_EVERY_STOP.get() {
        return Duration::ZERO;
    }
    SAVE_STOPPED
}

fn counting() -> MutexGuard<'static, BTreeMap<PathBuf, Counting>> {
    COUNTING.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
pub(crate) fn forget_counting(path: &Path) {
    counting().remove(path);
}

#[cfg(test)]
pub(crate) fn set_counting_digest(path: &Path, digest: &str) {
    let mut all = counting();
    let kept = all.get_mut(path).unwrap();
    kept.checked.set_test_digest(digest);
    kept.summary.documents = Some(digest.to_owned());
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Summary {
    input: Input,
    /// `Some` 为待扫描的键（空串从头），`None` 表示该侧已读完。
    nodes: Option<String>,
    edges: Option<String>,
    entities: u64,
    relations: u64,
    /// 上一次数到过多少，换了输入从头数时也留着。
    #[serde(default)]
    size: u64,
    /// 开算时全部资料的状态。只用来比对：对不上就从头算。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    documents: Option<String>,
    /// 当前代有失效证据或超过单项核对上限，等输入变化再尝试。
    unavailable: bool,
}

impl Summary {
    fn new(input: Input) -> Self {
        Self {
            input,
            nodes: Some(String::new()),
            edges: Some(String::new()),
            entities: 0,
            relations: 0,
            size: 0,
            documents: None,
            unavailable: false,
        }
    }

    /// 从头数，只留上次的规模。
    fn restarted(input: Input, size: u64) -> Self {
        Self {
            size,
            ..Self::new(input)
        }
    }

    fn known_size(&self) -> u64 {
        self.size.max(self.entities + self.relations)
    }

    fn finished(&self) -> bool {
        self.unavailable || (self.nodes.is_none() && self.edges.is_none())
    }

    fn step(&mut self, snap: &Snapshot<'_, '_>) -> Result<(), ReadError> {
        let position = |key: &str| {
            let key = (!key.is_empty()).then(|| key.to_owned());
            Position::new(0, key.into_iter().collect())
        };
        let after =
            |next: Option<Position>| next.map(|p| p.key.into_iter().next().unwrap_or_default());
        if let Some(key) = self.nodes.as_deref() {
            let page = resolve::entity_stats_page(
                snap,
                &position(key),
                CHUNK,
                &EvidenceFilter::default(),
                None,
            )?;
            self.entities += page.items.len() as u64;
            self.nodes = after(page.next);
        } else if let Some(key) = self.edges.as_deref() {
            let page =
                overview::relation_counts(snap, &RelationFilter::default(), &position(key), CHUNK)?;
            self.relations += page.items.iter().map(|row| row.count).sum::<u64>();
            self.edges = after(page.next);
        }
        Ok(())
    }
}

fn record(view: &Query<'_>) -> Result<Option<Summary>, SqlError> {
    meta_get(view, KEY)?
        .map(|text| serde_json::from_str(&text).map_err(|_| SqlError::row_shape(0)))
        .transpose()
}

fn saved(view: &Query<'_>, input: &Input) -> Result<Option<Summary>, SqlError> {
    Ok(record(view)?.filter(|record| record.input == *input))
}

/// 大项目重算总数的时机。小项目随时算。
pub(crate) enum SummaryTiming {
    Now,
    /// 刚有变动，停几秒没有新变动再开始。
    Settling,
    /// 可以开始，但要好一阵子。
    Long,
}

pub(crate) fn summary_timing(view: &Query<'_>) -> Result<SummaryTiming, SqlError> {
    let Some(record) = record(view)?.filter(|record| record.known_size() > LARGE) else {
        return Ok(SummaryTiming::Now);
    };
    let (generation, _) = store::coverage(view)?;
    let input = input(view, generation)?;
    // 同一份输入已经数了一部分的接着数。
    let settling = record.input != input && changed_within(view, input.revision, QUIET)?;
    Ok(if settling {
        SummaryTiming::Settling
    } else {
        SummaryTiming::Long
    })
}

fn input(view: &Query<'_>, generation: u64) -> Result<Input, SqlError> {
    Ok(Input {
        generation,
        revision: graph_data_revision(view)?,
    })
}

pub(crate) fn totals(snap: &Snapshot<'_, '_>) -> Result<Option<(u64, u64)>, SqlError> {
    if snap.projection().state != ProjectionState::Current {
        return Ok(None);
    }
    if snap.generation == 0 {
        return Ok(Some((0, 0)));
    }
    if snap.ruleset_fingerprint.is_none() {
        return Ok(None);
    }
    Ok(saved(snap.view, &input(snap.view, snap.generation)?)?
        .filter(|summary| summary.finished() && !summary.unavailable)
        .map(|summary| (summary.entities, summary.relations)))
}

pub(crate) fn summary_due(view: &Query<'_>, global: &Query<'_>) -> Result<bool, SqlError> {
    let (generation, projection) = store::coverage(view)?;
    if generation == 0
        || projection.state != ProjectionState::Current
        || !store::has_current_documents(view)?
        || jobs::queued_count_of(view, &[JobKind::Parse, JobKind::Extract])? != 0
    {
        return Ok(false);
    }
    Ok(
        !saved(view, &input(view, generation)?)?.is_some_and(|summary| summary.finished())
            && super::rule_version::complete(global, view)?.is_some(),
    )
}

/// 往前数一片。给真表示有进展。
pub(crate) fn summarize_batch(
    session: &ProjectSession,
    runtime: &Runtime,
    deadline: Instant,
    stopped: &dyn Fn() -> bool,
) -> Result<bool, DbError> {
    let expired = || Instant::now() >= deadline || stopped();
    if expired() {
        return Ok(false);
    }
    let path = session.db.path();
    let _reservation = GraphReservation::acquire(path)?;
    let budget = PageBudget {
        exhausted: &expired,
        sql_interrupted: &|| false,
    };
    let mut kept = counting().remove(path);
    let advanced = runtime.global.read(|global| {
        Ok(session.db.read_repeating(|view| {
            with_page_budget(view, global, Some(&budget), |snap| {
                advance(snap, view, &mut kept, &expired)
            })
            .map_err(|error| match error {
                ReadError::Sql(error) => error,
                _ => SqlError::row_shape(0),
            })
        }))
    })??;
    let (Some(ready), Some(mut kept)) = (advanced, kept) else {
        return Ok(false);
    };
    // 数完还没重核完的不落盘：落了就等于发布。
    let due = !kept.summary.finished()
        && (kept.saved_at.elapsed() >= SAVE_EVERY
            // 进程随时会退出：还没存过的一叫停就存，否则每次只给几秒的短跑永远数不完。
            || stopped() && (!kept.persisted || kept.saved_at.elapsed() >= save_stopped()));
    let saving = ready.is_some() || due;
    if saving && !save(session, &kept, ready)? {
        kept.recheck = None;
    } else if ready.is_some() {
        return Ok(true);
    } else if saving {
        kept.saved_at = Instant::now();
        kept.persisted = true;
    }
    let mut all = counting();
    if all.len() >= MAX_COUNTING {
        all.pop_first();
    }
    all.insert(path.to_path_buf(), kept);
    Ok(true)
}

/// 核资料、数实体与关系、数完再重核一遍。可以发布时给出重核期间一直没变的最近一次提交。
fn advance(
    snap: &Snapshot<'_, '_>,
    view: &Query<'_>,
    kept: &mut Option<Counting>,
    expired: &dyn Fn() -> bool,
) -> Result<Option<Option<u64>>, ReadError> {
    let Some(rules) = snap.ruleset_fingerprint else {
        return Ok(None);
    };
    if snap.projection().state != ProjectionState::Current {
        return Ok(None);
    }
    let input = input(view, snap.generation)?;
    if !kept
        .as_ref()
        .is_some_and(|kept| kept.input == input && kept.rules == rules)
    {
        let summary = match record(view)? {
            Some(record) if record.input == input => record,
            old => Summary::restarted(input.clone(), old.map_or(0, |old| old.known_size())),
        };
        *kept = Some(Counting {
            input: input.clone(),
            rules: rules.to_owned(),
            checked: CheckedDocuments::default(),
            summary,
            recheck: None,
            saved_at: Instant::now(),
            persisted: false,
        });
    }
    let Some(kept) = kept.as_mut() else {
        return Ok(None);
    };
    let revision = view.write_revision()?;
    // 从头到尾都在这一个快照里，就不必再核一遍。
    let whole = kept.checked.is_empty();
    // 每片至少走一步。
    loop {
        if kept.checked.digest().is_none() {
            snap.check_documents(&mut kept.checked)?;
        } else if kept.summary.documents.as_deref() != kept.checked.digest() {
            // 换了进程或刚开始：资料状态与进度里记的对不上，从头数。
            kept.summary = Summary::restarted(input.clone(), kept.summary.known_size());
            kept.summary.documents = kept.checked.digest().map(str::to_owned);
        } else if !kept.summary.finished() {
            snap.resume_documents(&mut kept.checked);
            let stepped = count(snap, &mut kept.summary, expired);
            snap.return_documents(&mut kept.checked);
            stepped?;
        } else if whole {
            return Ok(Some(Some(revision)));
        } else {
            // 前面各片沿用的是开算时核的状态：发布前全部重核，有一份变了就从头数。
            if kept.recheck.as_ref().is_none_or(|(at, _)| *at != revision) {
                kept.recheck = Some((revision, CheckedDocuments::default()));
            }
            if let Some((_, again)) = &mut kept.recheck {
                snap.check_documents(again)?;
                if again.digest().is_some() {
                    if again.digest() == kept.checked.digest() {
                        return Ok(Some(Some(revision)));
                    }
                    kept.checked = std::mem::take(again);
                    kept.recheck = None;
                }
            }
        }
        if expired() || snap.page_yielded() {
            return Ok(Some(None));
        }
    }
}

fn count(
    snap: &Snapshot<'_, '_>,
    summary: &mut Summary,
    expired: &dyn Fn() -> bool,
) -> Result<(), ReadError> {
    loop {
        match summary.step(snap) {
            Ok(()) => summary.unavailable |= !snap.current_supports(),
            Err(ReadError::Budget) => summary.unavailable = true,
            Err(error) => return Err(error),
        }
        if summary.finished() || snap.page_yielded() || expired() {
            return Ok(());
        }
    }
}

/// 存进度，或发布数完的总数。总数只在“重核开始以后没有人提交过任何东西”时发布。
fn save(session: &ProjectSession, kept: &Counting, ready: Option<u64>) -> Result<bool, DbError> {
    let mut summary = kept.summary.clone();
    if ready.is_some() {
        summary.size = 0;
    }
    let spec = OpSpec::new(AuditAction::GraphProject, session.via)
        .target(&session.id)
        .detail(AuditDetail::new().label("op", "overview_summary"));
    session
        .db
        .write(spec, |tx| {
            let view = tx.query_view();
            let (generation, status) = store::coverage(&view)?;
            if status.state != ProjectionState::Current
                || input(&view, generation)? != summary.input
                || ready.is_some_and(|revision| view.write_revision().ok() != Some(revision))
            {
                return Ok(false);
            }
            let text = serde_json::to_string(&summary).map_err(|_| SqlError::row_shape(0))?;
            meta_set(tx, KEY, &text)
        })
        .map_err(DbError::from)
}
