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
    self, CheckedDocuments, DocumentPass, EvidenceFilter, PageBudget, Position, ReadError, Snapshot,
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
    rules: String,
    checked: CheckedDocuments,
    summary: Summary,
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

/// 内存里数到哪了。
#[cfg(test)]
pub(crate) fn counting_position(path: &Path) -> Option<(u64, u64)> {
    let all = counting();
    let summary = &all.get(path)?.summary;
    Some((summary.entities, summary.relations))
}

/// 让沿用着的资料状态与开始数时记下的对不上。
#[cfg(test)]
pub(crate) fn set_counting_digest(path: &Path, digest: &str) {
    let mut all = counting();
    let kept = all.get_mut(path).unwrap();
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
    /// 正在核全部资料：开算前一遍，数完后一遍。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pass: Option<Pass>,
    /// 已经数完、等着重核的结果。上面几项仍停在最后一步之前，不认识这一项的旧版程序
    /// 会接着数完最后一步，不会把没重核过的当成已发布。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    counted: Option<Counted>,
    /// 当前代有失效证据或超过单项核对上限，等输入变化再尝试。
    unavailable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Pass {
    /// 数完后那一遍开始以来最近一次提交。有别人提交过就重来。
    revision: u64,
    at: DocumentPass,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Counted {
    entities: u64,
    relations: u64,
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
            pass: None,
            counted: None,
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

/// 当前这一版图谱的全项目总数。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Totals {
    /// 实体数与关系数。
    Ready(u64, u64),
    /// 数过，但这一版数不出来：有的证据已经失效，或单项太多核不完。图谱有变动以后会再数。
    Unavailable,
    /// 还没数完。
    Pending,
}

pub(crate) fn totals(snap: &Snapshot<'_, '_>) -> Result<Totals, SqlError> {
    if snap.projection().state != ProjectionState::Current {
        return Ok(Totals::Pending);
    }
    if snap.generation == 0 {
        return Ok(Totals::Ready(0, 0));
    }
    if snap.ruleset_fingerprint.is_none() {
        return Ok(Totals::Pending);
    }
    let saved = saved(snap.view, &input(snap.view, snap.generation)?)?;
    Ok(match saved.filter(Summary::finished) {
        Some(summary) if summary.unavailable => Totals::Unavailable,
        Some(summary) => Totals::Ready(summary.entities, summary.relations),
        None => Totals::Pending,
    })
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
    // 只看叫停。到没到点由下面每走一步再看，慢机器上每片也至少走一步。
    if stopped() {
        return Ok(false);
    }
    let path = session.db.path();
    let _reservation = GraphReservation::acquire(path)?;
    let mut kept = counting().remove(path);
    let step = slice(session, runtime, &mut kept, &expired, stopped);
    // 出错时进度也留着：库正忙是常事，不能因此从上次落盘的地方重来。
    if !matches!(step, Ok(Step::Published | Step::Idle))
        && let Some(kept) = kept
    {
        let mut all = counting();
        if all.len() >= MAX_COUNTING {
            all.pop_first();
        }
        all.insert(path.to_path_buf(), kept);
    }
    step.map(|step| step != Step::Idle)
}

#[derive(PartialEq, Eq)]
enum Step {
    /// 现在没有可数的。
    Idle,
    Advanced,
    /// 可以发布：重核期间最近一次提交一直是这个。
    Ready(u64),
    Published,
}

fn slice(
    session: &ProjectSession,
    runtime: &Runtime,
    kept: &mut Option<Counting>,
    expired: &dyn Fn() -> bool,
    stopped: &dyn Fn() -> bool,
) -> Result<Step, DbError> {
    let budget = PageBudget {
        exhausted: expired,
        sql_interrupted: &|| false,
    };
    let step = runtime.global.read(|global| {
        Ok(session.db.read_repeating(|view| {
            with_page_budget(view, global, Some(&budget), |snap| {
                advance(snap, view, kept, expired)
            })
            .map_err(|error| match error {
                ReadError::Sql(error) => error,
                _ => SqlError::row_shape(0),
            })
        }))
    })??;
    let Some(kept) = kept.as_mut().filter(|_| step != Step::Idle) else {
        return Ok(Step::Idle);
    };
    let ready = match step {
        Step::Ready(revision) => Some(revision),
        _ => None,
    };
    let due = kept.saved_at.elapsed() >= SAVE_EVERY
        // 进程随时会退出：还没存过的一叫停就存，否则每次只给几秒的短跑永远数不完。
        || stopped() && (!kept.persisted || kept.saved_at.elapsed() >= save_stopped());
    if ready.is_none() && !due {
        return Ok(Step::Advanced);
    }
    if save(session, kept, ready)? {
        return Ok(Step::Published);
    }
    kept.saved_at = Instant::now();
    kept.persisted = true;
    Ok(Step::Advanced)
}

/// 先核一遍资料，再数实体与关系，数完再重核一遍。每片至少走一步。
fn advance(
    snap: &Snapshot<'_, '_>,
    view: &Query<'_>,
    kept: &mut Option<Counting>,
    expired: &dyn Fn() -> bool,
) -> Result<Step, ReadError> {
    let Some(rules) = snap.ruleset_fingerprint else {
        return Ok(Step::Idle);
    };
    if snap.projection().state != ProjectionState::Current {
        return Ok(Step::Idle);
    }
    let input = input(view, snap.generation)?;
    if !kept
        .as_ref()
        .is_some_and(|kept| kept.summary.input == input && kept.rules == rules)
    {
        let summary = match record(view)? {
            Some(record) if record.input == input => record,
            old => Summary::restarted(input.clone(), old.map_or(0, |old| old.known_size())),
        };
        *kept = Some(Counting {
            rules: rules.to_owned(),
            checked: CheckedDocuments::default(),
            summary,
            saved_at: Instant::now(),
            persisted: false,
        });
    }
    let Some(kept) = kept.as_mut() else {
        return Ok(Step::Idle);
    };
    let revision = view.write_revision()?;
    // 从头到尾都在这一个快照里，就不必再核一遍。
    let mut whole = false;
    loop {
        let summary = &mut kept.summary;
        if summary.documents.is_none() {
            whole |= summary.pass.is_none();
            let pass = summary.pass.get_or_insert_with(|| Pass {
                revision,
                at: DocumentPass::default(),
            });
            if let Some(digest) = snap.check_documents(&mut pass.at, &mut kept.checked)? {
                *summary = Summary::restarted(input.clone(), summary.known_size());
                if digest.is_empty() {
                    kept.checked = CheckedDocuments::default();
                } else {
                    summary.documents = Some(digest);
                }
            }
        } else if summary.counted.is_none() {
            snap.resume_documents(&mut kept.checked);
            let stepped = count(snap, summary, expired);
            snap.return_documents(&mut kept.checked);
            stepped?;
        } else if whole {
            return Ok(Step::Ready(revision));
        } else {
            // 前面各片沿用的是当时核的状态：发布前全部重核，有一份变了就从头数。
            if summary
                .pass
                .as_ref()
                .is_none_or(|pass| pass.revision != revision)
            {
                summary.pass = Some(Pass {
                    revision,
                    at: DocumentPass::default(),
                });
            }
            if let Some(pass) = &mut summary.pass
                && let Some(digest) = snap.check_documents(&mut pass.at, &mut kept.checked)?
            {
                if summary.documents.as_deref() == Some(digest.as_str()) {
                    return Ok(Step::Ready(revision));
                }
                *summary = Summary::restarted(input.clone(), summary.known_size());
                kept.checked = CheckedDocuments::default();
            }
        }
        if expired() || snap.page_yielded() {
            return Ok(Step::Advanced);
        }
    }
}

fn count(
    snap: &Snapshot<'_, '_>,
    summary: &mut Summary,
    expired: &dyn Fn() -> bool,
) -> Result<(), ReadError> {
    loop {
        let mut next = summary.clone();
        match next.step(snap) {
            Ok(()) => next.unavailable |= !snap.current_supports(),
            Err(ReadError::Budget) => next.unavailable = true,
            Err(error) => return Err(error),
        }
        if next.finished() {
            summary.counted = Some(Counted {
                entities: next.entities,
                relations: next.relations,
                unavailable: next.unavailable,
            });
            return Ok(());
        }
        *summary = next;
        if snap.page_yielded() || expired() {
            return Ok(());
        }
    }
}

/// 存进度，或发布数完的总数。总数只在“重核开始以后没有别人提交过任何东西”时发布。
/// 给真表示这个输入的总数已经发布，不论是不是这次写的。
fn save(
    session: &ProjectSession,
    kept: &mut Counting,
    ready: Option<u64>,
) -> Result<bool, DbError> {
    let spec = OpSpec::new(AuditAction::GraphProject, session.via)
        .target(&session.id)
        .detail(AuditDetail::new().label("op", "overview_summary"));
    let summary = &mut kept.summary;
    session
        .db
        .write(spec, |tx| {
            let view = tx.query_view();
            let (generation, status) = store::coverage(&view)?;
            if status.state != ProjectionState::Current
                || input(&view, generation)? != summary.input
            {
                return Ok(false);
            }
            // 另一个进程已经发布过这个输入的总数，不拿半截进度盖掉它。
            if saved(&view, &summary.input)?.is_some_and(|saved| saved.finished()) {
                return Ok(true);
            }
            let latest = view.write_revision()?;
            let mut row = summary.clone();
            let publish = ready.filter(|revision| *revision == latest);
            if let (Some(_), Some(counted)) = (publish, summary.counted) {
                row = Summary {
                    nodes: None,
                    edges: None,
                    entities: counted.entities,
                    relations: counted.relations,
                    unavailable: counted.unavailable,
                    size: 0,
                    pass: None,
                    counted: None,
                    ..row
                };
            } else if let Some(pass) = &mut row.pass
                && pass.revision == latest
            {
                // 这次提交是自己的，不算别人动过。
                pass.revision =
                    u64::try_from(tx.hlc_packed()).map_err(|_| SqlError::row_shape(0))?;
            }
            let text = serde_json::to_string(&row).map_err(|_| SqlError::row_shape(0))?;
            meta_set(tx, KEY, &text)?;
            let published = row.finished();
            *summary = row;
            Ok::<_, SqlError>(published)
        })
        .map_err(DbError::from)
}
