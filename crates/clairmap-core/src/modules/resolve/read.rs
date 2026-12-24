//! 实体读模型与关系模块共用的证据校验。SQL 只归各自的 store。

use std::cell::Cell;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;
use std::time::{Duration, Instant};

use clairmap_contracts::common::Hlc;
use clairmap_contracts::entity::{
    EntityAlias, EntityAliasValue, EntityMember, EntityShow, EntitySummary, GraphEvidence,
    ProjectionReason, ProjectionState, ProjectionStatus,
};
use clairmap_contracts::ontology::{CANON_VERSION, EntityType, OntologyPhase, Source, Status};
use clairmap_contracts::relation::RelationEndpoint;
use serde::{Deserialize, Serialize};

use super::store::{self, Basis};
use crate::infra::db::{Query, SqlError, enum_text};
use crate::modules::{extract, ingest};

mod location;
mod ranked;
use location::{LocationBlocks, LocationGroups};
pub(in crate::modules) use location::{LocationGroup, LocationGroupKind, entities_at_mention};
pub(crate) use ranked::{EntityRanking, fold as fold_entity_query, ranked_entity_page};

/// 只在条目边界让出；硬中断标志专用于 SQLite 在组装一条记录时触及期限。
pub(crate) struct PageBudget<'a> {
    pub(crate) exhausted: &'a dyn Fn() -> bool,
    pub(crate) sql_interrupted: &'a dyn Fn() -> bool,
}

pub(crate) type ReadResult<T> = Result<T, ReadError>;

#[derive(Debug)]
pub(crate) enum ReadError {
    Sql(SqlError),
    Usage,
    Budget,
    StaleCursor,
}

impl From<SqlError> for ReadError {
    fn from(e: SqlError) -> Self {
        Self::Sql(e)
    }
}

type PublishedGeneration<'a> =
    dyn Fn(&str, Option<u32>) -> Result<Option<PublishedDocument>, SqlError> + 'a;
type LiveEndpoint = (RelationEndpoint, Status);

#[derive(Clone, Copy)]
pub(in crate::modules) struct PublishedDocument {
    pub(in crate::modules) generation: u32,
    pub(in crate::modules) old_rules: bool,
    pub(in crate::modules) replacing_rules: bool,
}

/// 同一读事务内的有界证据检查。文档覆盖由拥有者 graph 提供，resolve 不访问 grf 表。
pub(crate) struct Snapshot<'a, 'db> {
    pub(in crate::modules) view: &'a Query<'db>,
    pub(crate) generation: u64,
    pub(in crate::modules) ruleset_fingerprint: Option<&'a str>,
    projection: ProjectionStatus,
    document_generation: &'a PublishedGeneration<'a>,
    location_generation: &'a dyn Fn(&str) -> Result<Option<u32>, SqlError>,
    docs: RefCell<HashMap<String, DocumentCheck>>,
    endpoints: RefCell<HashMap<String, Option<EntitySummary>>>,
    live_endpoints: RefCell<HashMap<String, CachedEndpoint>>,
    live_endpoint_bytes: Cell<usize>,
    /// 本快照（或同一输入版本的前几片）逐条核过、出处很多的实体与出处数。
    checked_heavy: RefCell<BTreeMap<String, u64>>,
    /// 到时限没核完的实体与登记的出处数；本快照里不再重核。
    /// 用登记的数的实体，与逐份查过资料以后的结论。
    unchecked_heavy: RefCell<BTreeMap<String, Option<Registered>>>,
    /// 按资料查登记的数用掉的时间，全部实体合计不超过 `proof_time`。
    proof_time: Cell<Duration>,
    proof_spent: Cell<Duration>,
    /// 太多、没核完，这次先不给的实体。
    skipped: RefCell<BTreeSet<String>>,
    mentions: RefCell<HashMap<String, Option<Rc<extract::EvidenceLocation>>>>,
    mention_bytes: Cell<usize>,
    /// 成批查来的提及修订，只用来核对证据；装满就整批换掉。
    revisions: RefCell<HashMap<String, extract::EvidenceRevision>>,
    location_groups: RefCell<LocationGroups>,
    location_blocks: RefCell<LocationBlocks>,
    stale: Cell<bool>,
    old_rules: Cell<bool>,
    page_budget: Option<&'a PageBudget<'a>>,
    yielded: Cell<bool>,
    started: Instant,
    count_time: Cell<Duration>,
    /// 核对证据超过这么久，出处极多的实体就不再逐条核。
    check_time: Cell<Option<Duration>>,
    /// 这一页是按相连关系的估数排的。
    order_estimated: Cell<bool>,
}

/// 相连关系极多的实体，数到这时还没数完就不再数，余下的时间留给别的内容。
const COUNT_TIME: Duration = Duration::from_secs(9);

/// 基础边不超过这么多的实体一律数全；再多的（全公司都在用的口令）数到时限为止。
pub(crate) const MAX_PLAIN_EDGES: u32 = 4096;

#[cfg(test)]
thread_local! {
    static TEST_COUNTING: Cell<Option<(u32, usize)>> = const { Cell::new(None) };
    static TEST_CHECK_TIME: Cell<Option<Duration>> = const { Cell::new(None) };
    static TEST_PROOF_TIME: Cell<Option<Duration>> = const { Cell::new(None) };
}

/// 测试把按资料查登记的数的时限调小。
#[cfg(test)]
pub(crate) fn with_test_proof_time<T>(time: Duration, f: impl FnOnce() -> T) -> T {
    struct Reset(Option<Duration>);
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_PROOF_TIME.set(self.0);
        }
    }
    let _reset = Reset(TEST_PROOF_TIME.replace(Some(time)));
    f()
}

/// 测试把列表核对证据的时限调小。
#[cfg(test)]
pub(crate) fn with_test_check_time<T>(time: Duration, f: impl FnOnce() -> T) -> T {
    struct Reset(Option<Duration>);
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_CHECK_TIME.set(self.0);
        }
    }
    let _reset = Reset(TEST_CHECK_TIME.replace(Some(time)));
    f()
}

/// 测试不等真时间、也不造几千条边：超过 `plain` 条就算多，第 `checks + 1` 次问“还数不数”时当作到点。
#[cfg(test)]
pub(crate) fn with_test_counting<T>(plain: u32, checks: usize, f: impl FnOnce() -> T) -> T {
    struct Reset(Option<(u32, usize)>);
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_COUNTING.set(self.0);
        }
    }
    let _reset = Reset(TEST_COUNTING.replace(Some((plain, checks))));
    f()
}

struct CachedEndpoint {
    value: Option<LiveEndpoint>,
    /// 出处很多，再核对一遍很贵；缓存满了也留着。
    heavy: bool,
}

/// 出处超过这个数的端点算贵的。
const HEAVY_SUPPORTS: usize = 256;
const MAX_CHECKED_HEAVY: usize = 256;

#[derive(Clone, Copy)]
struct DocumentCheck {
    exists: bool,
    published: Option<PublishedDocument>,
    located: Option<u32>,
}

impl<'a, 'db> Snapshot<'a, 'db> {
    pub(in crate::modules) fn new(
        view: &'a Query<'db>,
        generation: u64,
        ruleset_fingerprint: Option<&'a str>,
        projection: ProjectionStatus,
        document_generation: &'a PublishedGeneration<'a>,
        location_generation: &'a dyn Fn(&str) -> Result<Option<u32>, SqlError>,
        page_budget: Option<&'a PageBudget<'a>>,
    ) -> Self {
        Self {
            view,
            generation,
            ruleset_fingerprint,
            projection,
            document_generation,
            location_generation,
            docs: RefCell::default(),
            endpoints: RefCell::default(),
            live_endpoints: RefCell::default(),
            live_endpoint_bytes: Cell::new(0),
            checked_heavy: RefCell::default(),
            unchecked_heavy: RefCell::default(),
            proof_time: Cell::new(Duration::MAX),
            proof_spent: Cell::default(),
            skipped: RefCell::default(),
            mentions: RefCell::default(),
            mention_bytes: Cell::new(0),
            revisions: RefCell::default(),
            location_groups: RefCell::default(),
            location_blocks: RefCell::default(),
            stale: Cell::new(false),
            old_rules: Cell::new(false),
            page_budget,
            yielded: Cell::new(false),
            started: Instant::now(),
            count_time: Cell::new(COUNT_TIME),
            check_time: Cell::new(None),
            order_estimated: Cell::new(false),
        }
    }

    /// 从快照开始算起，最多数这么久的相连关系。
    pub(crate) fn limit_counting(&self, time: Duration) {
        self.count_time.set(time);
    }

    /// 从快照开始算起，这么久以后不再逐条核对极多的出处，整页要先出来。
    /// 改用登记的数之前逐份查资料，另给同样长的时间。
    pub(crate) fn limit_checking(&self, time: Duration) {
        self.proof_time.set(time);
        #[cfg(test)]
        self.proof_time.set(TEST_PROOF_TIME.get().unwrap_or(time));
        #[cfg(test)]
        let time = TEST_CHECK_TIME.get().unwrap_or(time);
        self.check_time.set(Some(time));
    }

    /// 按关系数排序逐个数了这么久还没数完，就改按估数排。
    pub(in crate::modules) fn ranking_exhausted(&self, time: Duration) -> bool {
        #[cfg(test)]
        let time = TEST_CHECK_TIME.get().unwrap_or(time);
        self.check_time.get().is_some() && self.started.elapsed() >= time
    }

    pub(crate) fn order_estimated(&self) -> bool {
        self.order_estimated.get()
    }

    /// 这次因为太多、没核完而没给出的实体。
    pub(crate) fn skipped_entities(&self) -> Vec<String> {
        self.skipped.borrow().iter().cloned().collect()
    }

    pub(in crate::modules) fn skip_entity(&self, id: &str) {
        self.skipped.borrow_mut().insert(id.to_owned());
    }

    pub(in crate::modules) fn checking_exhausted(&self) -> bool {
        self.check_time
            .get()
            .is_some_and(|time| self.started.elapsed() >= time)
    }

    /// 出错是因为这次读取到了时限，不是库有问题。
    pub(in crate::modules) fn out_of_time(&self, error: &ReadError) -> bool {
        match error {
            ReadError::Budget => true,
            ReadError::Sql(_) => self.page_budget.is_some_and(|b| (b.sql_interrupted)()),
            _ => false,
        }
    }

    pub(in crate::modules) fn plain_edges(&self) -> u32 {
        #[cfg(test)]
        if let Some((plain, _)) = TEST_COUNTING.get() {
            return plain;
        }
        MAX_PLAIN_EDGES
    }

    pub(in crate::modules) fn counting_exhausted(&self) -> bool {
        #[cfg(test)]
        if let Some((plain, checks)) = TEST_COUNTING.get() {
            TEST_COUNTING.set(Some((plain, checks.saturating_sub(1))));
            return checks == 0;
        }
        self.started.elapsed() >= self.count_time.get()
    }

    /// 成批取这些提及的修订；没取到的（不存在、或装不下）仍由 `mention` 逐条查。
    pub(in crate::modules) fn prime_revisions<'s>(
        &self,
        ids: impl Iterator<Item = &'s str>,
    ) -> ReadResult<()> {
        const MAX: usize = 16_384;
        let ids: BTreeSet<_> = ids.take(MAX).collect();
        let mut revisions = self.revisions.borrow_mut();
        let mut missing: Vec<_> = ids
            .iter()
            .copied()
            .filter(|id| !revisions.contains_key(*id))
            .collect();
        if missing.len() <= 1 {
            return Ok(());
        }
        if revisions.len() + missing.len() > MAX {
            revisions.clear();
            missing = ids.into_iter().collect();
        }
        for batch in missing.chunks(2048) {
            revisions.extend(extract::evidence_revisions(self.view, batch)?);
        }
        Ok(())
    }

    /// 接着上一片用：这些实体在同一输入版本下已逐条核过证据，不再重核。
    pub(in crate::modules) fn resume_checked(&self, heavy: BTreeMap<String, u64>) {
        *self.checked_heavy.borrow_mut() = heavy;
    }

    /// 核过的实体里出处最多的一批，连同出处数。
    pub(in crate::modules) fn checked_heavy(&self) -> BTreeMap<String, u64> {
        self.checked_heavy.borrow().clone()
    }

    fn note_checked(&self, id: &str, count: u64) {
        if count <= HEAVY_SUPPORTS as u64 {
            return;
        }
        let mut heavy = self.checked_heavy.borrow_mut();
        heavy.insert(id.to_owned(), count);
        // 只留最贵的一批，进度记录不随项目变大。
        if heavy.len() > MAX_CHECKED_HEAVY
            && let Some(least) = heavy
                .iter()
                .min_by_key(|(_, count)| **count)
                .map(|(id, _)| id.clone())
        {
            heavy.remove(&least);
        }
    }

    fn document(&self, id: &str) -> ReadResult<DocumentCheck> {
        if let Some(result) = self.docs.borrow().get(id).copied() {
            return Ok(result);
        }
        let visibility = ingest::document_visibility(self.view, id)?;
        let exists = matches!(
            visibility,
            Some(ingest::DocumentVisibility::Current | ingest::DocumentVisibility::History)
        );
        let result = if visibility == Some(ingest::DocumentVisibility::Current) {
            let located = (self.location_generation)(id)?;
            let published = (self.document_generation)(id, located)?;
            if published.is_some_and(|proof| proof.old_rules) {
                self.old_rules.set(true);
            }
            DocumentCheck {
                exists,
                published,
                located,
            }
        } else {
            DocumentCheck {
                exists,
                published: None,
                located: None,
            }
        };
        // 一个值可以出现在几万份资料里，一页的几个实体又常是同一批资料。
        const MAX_DOCUMENTS: usize = 65_536;
        let mut docs = self.docs.borrow_mut();
        if docs.len() < MAX_DOCUMENTS {
            docs.insert(id.to_owned(), result);
        }
        Ok(result)
    }

    pub(in crate::modules) fn mention(
        &self,
        id: &str,
    ) -> ReadResult<Option<Rc<extract::EvidenceLocation>>> {
        if let Some(hit) = self.mentions.borrow().get(id) {
            return Ok(hit.clone());
        }
        let value = extract::evidence_location(self.view, id)?.map(Rc::new);
        let mut mentions = self.mentions.borrow_mut();
        let size = 256
            + id.len()
            + value.as_ref().map_or(0, |loc| {
                loc.document_id.len()
                    + loc.block_id.len()
                    + loc.revision_by.len()
                    + loc
                        .parts
                        .iter()
                        .map(|part| 64 + part.block_id.len())
                        .sum::<usize>()
            });
        let bytes = self.mention_bytes.get().saturating_add(size);
        if mentions.len() < 4096 && bytes <= 4 * 1024 * 1024 {
            mentions.insert(id.to_owned(), value.clone());
            self.mention_bytes.set(bytes);
        }
        Ok(value)
    }

    pub(in crate::modules) fn check_budget(&self) -> ReadResult<()> {
        if self.page_budget.is_some_and(|budget| (budget.exhausted)()) {
            return Err(ReadError::Budget);
        }
        Ok(())
    }

    /// 前一条键集在工作预算内只推进了一部分，另一条键集从当前键留到下一页。
    pub(crate) fn page_yielded(&self) -> bool {
        self.yielded.get()
    }

    pub(crate) fn uses_old_rules(&self) -> bool {
        self.old_rules.get()
    }

    /// 后台统计可以跨预算页继续，只有活跃证据失效会使这一代不能形成总量。
    pub(in crate::modules) fn current_supports(&self) -> bool {
        self.projection.state == ProjectionState::Current
            && !self.stale.get()
            && !self.uses_old_rules()
    }

    pub(crate) fn projection(&self) -> ProjectionStatus {
        if self.yielded.get() && self.projection.state != ProjectionState::BackfillRequired {
            return ProjectionStatus {
                state: ProjectionState::Pending,
                reason: Some(ProjectionReason::BudgetExceeded),
                pending: None,
                ..self.projection
            };
        }
        if (self.stale.get() || self.uses_old_rules())
            && self.projection.state == ProjectionState::Current
        {
            ProjectionStatus {
                state: ProjectionState::Pending,
                reason: Some(ProjectionReason::StaleInput),
                pending: None,
                ..self.projection
            }
        } else {
            self.projection
        }
    }
}

/// 观测时间是业务事实的 Unix 毫秒；入库时间是提及创建的 HLC。两者缺值均不匹配。
#[derive(Clone, Copy, Default)]
#[allow(
    dead_code,
    reason = "D154 冻结 10b 的时间选择器；本段 CLI 不加这些选项"
)]
pub(crate) enum TimeRange {
    #[default]
    Any,
    Observed {
        from_ms: i64,
        until_ms: i64,
    },
    Ingested {
        from: Hlc,
        until: Hlc,
    },
}

#[derive(Default)]
pub(crate) struct EvidenceFilter<'a> {
    pub(crate) documents: &'a [String],
    /// 仅用于导入模块在当前快照解析的、已排序去重的子件集合。
    pub(crate) document_tree: bool,
    pub(crate) root_document: Option<&'a str>,
    pub(crate) source: Option<Source>,
    pub(crate) time: TimeRange,
}

impl EvidenceFilter<'_> {
    pub(in crate::modules) fn validate(&self) -> ReadResult<()> {
        if (!self.document_tree && self.documents.len() > 1000)
            || self.documents.iter().any(|id| !full_id(id, "doc_"))
        {
            return Err(ReadError::Usage);
        }
        match self.time {
            TimeRange::Observed { from_ms, until_ms } if from_ms >= until_ms => {
                Err(ReadError::Usage)
            }
            TimeRange::Ingested { from, until }
                if from >= until || from.validate().is_err() || until.validate().is_err() =>
            {
                Err(ReadError::Usage)
            }
            _ => Ok(()),
        }
    }

    fn matches_support(&self, support: &Support, created_hlc: i64) -> ReadResult<bool> {
        let ingested = Hlc::unpack(created_hlc).map_err(|_| SqlError::row_shape(0))?;
        Ok(self.matches_parts(
            &support.document,
            support.source,
            support.observed_ms,
            Some(ingested),
        ))
    }

    fn matches_parts(
        &self,
        document: &str,
        source: Source,
        observed_ms: Option<i64>,
        ingest_hlc: Option<Hlc>,
    ) -> bool {
        (self.documents.is_empty()
            || if self.document_tree {
                self.documents
                    .binary_search_by(|id| id.as_str().cmp(document))
                    .is_ok()
            } else {
                self.documents.iter().any(|id| id == document)
            })
            && self.source.is_none_or(|wanted| source == wanted)
            && match self.time {
                TimeRange::Any => true,
                TimeRange::Observed { from_ms, until_ms } => {
                    observed_ms.is_some_and(|ms| (from_ms..until_ms).contains(&ms))
                }
                TimeRange::Ingested { from, until } => {
                    ingest_hlc.is_some_and(|hlc| (from..until).contains(&hlc))
                }
            }
    }

    fn is_unrestricted(&self) -> bool {
        self.documents.is_empty() && self.source.is_none() && matches!(self.time, TimeRange::Any)
    }
}

#[derive(Default)]
pub(crate) struct EntityFilter<'a> {
    pub(crate) entity_type: Option<EntityType>,
    pub(crate) types: &'a [EntityType],
    pub(crate) state: Option<Status>,
    pub(crate) band: Option<clairmap_contracts::extract_cmd::ConfidenceBand>,
    pub(crate) include_retired: bool,
    pub(crate) evidence: EvidenceFilter<'a>,
}

/// 内部键集页，不含由命令层认证的游标。空页仍可能有下一页（有界扫描）。
pub(crate) struct Page<T> {
    pub(crate) items: Vec<T>,
    pub(crate) next: Option<Position>,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Position {
    pub(crate) segment: u8,
    pub(crate) key: Vec<String>,
}

impl Position {
    pub(crate) fn new(segment: u8, key: Vec<String>) -> Self {
        Self { segment, key }
    }
}

pub(in crate::modules) const MAX_SCAN: u32 = 128;
pub(in crate::modules) const MAX_SUMMARY_SCAN: u32 = 1000;
/// 一个对象的出处按多少处计入单次读取的工作量。更多的照样读完，只是不再加计：
/// 常见口令、网关地址全项目归一个实体，按实数计会让它自己就读不出来。
const CHARGED_SUPPORTS: usize = 4096;

pub(in crate::modules) fn charged_supports(count: usize) -> usize {
    count.min(CHARGED_SUPPORTS)
}

pub(in crate::modules) fn full_id(id: &str, prefix: &str) -> bool {
    id.strip_prefix(prefix).is_some_and(|s| {
        s.len() == 32
            && s.bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

pub(in crate::modules) fn valid_role(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// 每段按稳定键顺序截断，不拆开条目。转成 Value 只用于计大小，不拿它作标识或比较。
pub(in crate::modules) fn collect_page<T: Serialize, R>(
    snap: &Snapshot<'_, '_>,
    rows: impl IntoIterator<Item = R>,
    limit: u32,
    mut map: impl FnMut(R) -> ReadResult<(Position, Option<T>)>,
    start: &Position,
    more: bool,
) -> ReadResult<Page<T>> {
    let mut items = Vec::new();
    let mut used = 0;
    let limit = limit.clamp(1, 1000) as usize;
    let mut previous = start.clone();
    for row in rows {
        let partial = |items, previous| {
            snap.yielded.set(true);
            Ok(Page {
                items,
                next: Some(previous),
            })
        };
        // 没有可推进的键时不发原地循环的游标；至少尝试首条，硬期限仍由 SQLite 兜底。
        if snap.page_budget.is_some_and(|b| (b.exhausted)()) && previous != *start {
            return partial(items, previous);
        }
        let (position, item) = match map(row) {
            Ok(value) => value,
            Err(ReadError::Sql(_))
                if previous != *start
                    && snap.page_budget.is_some_and(|b| (b.sql_interrupted)()) =>
            {
                return partial(items, previous);
            }
            Err(error) => return Err(error),
        };
        if let Some(item) = item {
            let bytes = serde_json::to_vec(&item)
                .map_err(|_| SqlError::row_shape(0))?
                .len()
                + 1;
            if bytes > 512 * 1024 {
                return Err(ReadError::Budget);
            }
            if items.len() >= limit || used + bytes > 512 * 1024 {
                return Ok(Page {
                    items,
                    next: Some(previous),
                });
            }
            used += bytes;
            items.push(item);
        }
        previous = position;
    }
    Ok(Page {
        items,
        next: more.then_some(previous),
    })
}

pub(in crate::modules) struct Support {
    pub(crate) document: String,
    pub(crate) mention: String,
    pub(crate) role: String,
    pub(crate) source: Source,
    pub(crate) generation: u32,
    pub(crate) revision: u64,
    pub(crate) revision_by: Option<String>,
    pub(crate) ingest_hlc: Option<i64>,
    pub(crate) observed_ms: Option<i64>,
    pub(crate) historical: bool,
}

/// 核对一条支持所需的提及事实；定位查询与成批查询共用同一套判断。
struct MentionRevision<'a> {
    document: &'a str,
    created_hlc: i64,
    revision: u64,
    by: &'a str,
    retired: bool,
}

/// 一条支持相对当前发布与当前提及的状况。
struct SupportState {
    retired: bool,
    locatable: bool,
}

impl Support {
    fn state(
        &self,
        snap: &Snapshot<'_, '_>,
        check: DocumentCheck,
        mention: &MentionRevision<'_>,
    ) -> ReadResult<SupportState> {
        if mention.document != self.document {
            return Err(SqlError::row_shape(0).into());
        }
        let published = check.published;
        let input_matches = published.is_some_and(|proof| proof.generation == self.generation);
        if self
            .ingest_hlc
            .is_some_and(|hlc| hlc != mention.created_hlc)
        {
            return Err(SqlError::row_shape(0).into());
        }
        let payload_changed = mention.retired
            || mention.revision != self.revision
            || self
                .revision_by
                .as_deref()
                .is_some_and(|by| mention.by != by);
        // 换规则后的新提及可能已提交，而上一批图谱仍在发布。浏览可保留旧图，
        // 其已变动的证据不再提供定位，不能用新提及冒充旧载荷。
        let replacing = input_matches && published.is_some_and(|proof| proof.replacing_rules);
        let retired = self.historical || !input_matches || (payload_changed && !replacing);
        if retired && !self.historical {
            snap.stale.set(true);
        }
        Ok(SupportState {
            retired,
            locatable: check.located == Some(self.generation) && !(replacing && payload_changed),
        })
    }

    /// 只核对还算不算数，不取定位；给出是否退役与提及的入库时间。
    fn verified(&self, snap: &Snapshot<'_, '_>) -> ReadResult<Option<(bool, i64)>> {
        let check = snap.document(&self.document)?;
        if !check.exists {
            return Ok(None);
        }
        if let Some(found) = snap.revisions.borrow().get(&self.mention) {
            let state = self.state(
                snap,
                check,
                &MentionRevision {
                    document: &found.document_id,
                    created_hlc: found.created_hlc,
                    revision: found.revision,
                    by: &found.revision_by,
                    retired: found.retired,
                },
            )?;
            return Ok(Some((state.retired, found.created_hlc)));
        }
        let Some(loc) = snap.mention(&self.mention)? else {
            return Ok(None);
        };
        let state = self.state(snap, check, &MentionRevision::of(&loc))?;
        Ok(Some((state.retired, loc.created_hlc)))
    }

    pub(in crate::modules) fn checked(
        &self,
        snap: &Snapshot<'_, '_>,
    ) -> ReadResult<Option<GraphEvidence>> {
        let check = snap.document(&self.document)?;
        if !check.exists {
            return Ok(None);
        }
        let Some(loc) = snap.mention(&self.mention)? else {
            // 不用无证占位替代权威事实。
            return Ok(None);
        };
        let SupportState { retired, locatable } =
            self.state(snap, check, &MentionRevision::of(&loc))?;
        // 已被同代抽取更新的提及仍有不可变的定位；换 IR 后不能拿当前块或窗冒充旧证据。
        Ok(Some(GraphEvidence {
            base_relation_id: None,
            document_id: self.document.clone(),
            mention_id: self.mention.clone(),
            block_id: locatable.then(|| loc.block_id.clone()),
            span: locatable.then_some(loc.span),
            parts: if locatable {
                loc.parts.clone()
            } else {
                Vec::new()
            },
            role: self.role.clone(),
            source: self.source,
            evidence_generation: self.generation.into(),
            payload_revision: Hlc::unpack(
                i64::try_from(self.revision).map_err(|_| SqlError::row_shape(0))?,
            )
            .map_err(|_| SqlError::row_shape(0))?,
            payload_revision_by: self.revision_by.clone(),
            retired,
            unavailable: !locatable,
            observed_ms: self.observed_ms,
            ingest_hlc: Some(Hlc::unpack(loc.created_hlc).map_err(|_| SqlError::row_shape(0))?),
        }))
    }
}

impl<'a> MentionRevision<'a> {
    fn of(loc: &'a extract::EvidenceLocation) -> Self {
        Self {
            document: &loc.document_id,
            created_hlc: loc.created_hlc,
            revision: loc.revision,
            by: &loc.revision_by,
            retired: loc.retired,
        }
    }
}

/// 至少有权威提及才允许读历史；任何失效的活跃贡献使整个聚合退出普通查询。
/// 已删文档的摘要可能仍含其标签或属性，在 10b 墓碑接线前连历史也保守隐藏。
pub(in crate::modules) fn inspect_supports(
    snap: &Snapshot<'_, '_>,
    supports: &[Support],
    filter: &EvidenceFilter<'_>,
    historical: bool,
) -> ReadResult<(bool, bool, u64)> {
    let found = inspect_verified(
        snap,
        supports,
        historical,
        || false,
        |support, hlc, eligible| Ok(eligible && filter.matches_support(support, hlc)?),
    )?;
    Ok(found.unwrap_or_default().finish(historical))
}

/// 逐条给出带定位的证据；只要数目的用 `inspect_verified`。
fn inspect_supports_with(
    snap: &Snapshot<'_, '_>,
    supports: &[Support],
    historical: bool,
    mut matches: impl FnMut(&GraphEvidence, bool) -> ReadResult<bool>,
) -> ReadResult<(bool, bool, u64)> {
    let mut found = Inspected::default();
    for support in supports {
        let checked = |support: &Support| {
            support
                .checked(snap)?
                .map(|e| Ok((e.retired, matches(&e, historical || !e.retired)?)))
                .transpose()
        };
        if !found.add(snap, support, checked)? {
            return Ok((false, true, 0));
        }
    }
    Ok(found.finish(historical))
}

/// 只核对证据是否仍算数。提及成批查，一个值有几万处出处时不逐条查库。
/// `stop` 在每批之前问一次；给真时返回空，由调用方决定没核完的怎么办。
fn inspect_verified(
    snap: &Snapshot<'_, '_>,
    supports: &[Support],
    historical: bool,
    stop: impl Fn() -> bool,
    mut matches: impl FnMut(&Support, i64, bool) -> ReadResult<bool>,
) -> ReadResult<Option<Inspected>> {
    let mut found = Inspected::default();
    for batch in supports.chunks(4096) {
        if !found.stale && stop() {
            return Ok(None);
        }
        snap.prime_revisions(batch.iter().map(|support| support.mention.as_str()))?;
        for support in batch {
            let checked = |support: &Support| {
                support
                    .verified(snap)?
                    .map(|(retired, hlc)| {
                        Ok((retired, matches(support, hlc, historical || !retired)?))
                    })
                    .transpose()
            };
            if !found.add(snap, support, checked)? {
                return Ok(Some(Inspected {
                    stale: true,
                    ..Default::default()
                }));
            }
        }
    }
    Ok(Some(found))
}

/// 一个实体的证据核对结果。
struct Checked {
    matched: bool,
    retired: bool,
    count: u64,
    /// 逐条核过。为假时 `count` 是图谱发布时登记的处数，筛选范围以内的仍核过。
    complete: bool,
}

/// 图谱发布时登记的活跃出处，逐份资料查过以后的结论。
#[derive(Clone, Copy)]
enum Registered {
    /// 每份资料都在，登记的也都是它现在这一代、现在这次抽取的结果。
    Live(u64),
    /// 有资料已换了内容，图谱还没跟上；与逐条核到失效证据时一样算退役。
    Outdated(u64),
    /// 有资料已注销：显示名与规范值可能就来自它，整个不给。
    Gone,
    /// 资料太多，时限内没查完，当作不在。
    Unfinished,
}

/// 用登记的数之前按资料去重查一遍。逐条核时对资料的判断全在 [`Snapshot::document`]，这里用的是同一个；
/// 提及的任何改动都在同一事务里改掉资料的抽取修订，那份资料就不再算已发布，不必逐条看提及。
fn registered_state(snap: &Snapshot<'_, '_>, id: &str) -> ReadResult<Registered> {
    const PAGE: u32 = 512;
    let started = Instant::now();
    let left = snap.proof_time.get().saturating_sub(snap.proof_spent.get());
    let result = (|| {
        let mut after = String::new();
        let (mut count, mut outdated) = (0, false);
        loop {
            if started.elapsed() >= left {
                return Ok(Registered::Unfinished);
            }
            let rows = store::live_support_documents(snap.view, id, &after, PAGE)?;
            for row in &rows {
                let check = snap.document(&row.document)?;
                if !check.exists {
                    snap.stale.set(true);
                    return Ok(Registered::Gone);
                }
                let current = check.published.is_some_and(|published| {
                    row.first_generation == published.generation
                        && row.last_generation == published.generation
                });
                if !current {
                    snap.stale.set(true);
                    outdated = true;
                }
                count += row.count;
            }
            if rows.len() < PAGE as usize {
                return Ok(if outdated {
                    Registered::Outdated(count)
                } else {
                    Registered::Live(count)
                });
            }
            after = rows.last().map(|row| row.document.clone()).unwrap_or(after);
        }
    })();
    snap.proof_spent
        .set(snap.proof_spent.get() + started.elapsed());
    result
}

/// 核对一个实体的证据。处数极多、又到了时限的不再逐条核：先逐份资料查过，处数取登记的，
/// 只核筛选范围以内的。查不完、或筛选范围认不出来时给空，调用方不给出这个实体并说明。
/// 4,096 处以内的一律逐条核完；只问哪些资料里有它时，由调用方定从多少处起改用登记的。
fn check_entity(
    snap: &Snapshot<'_, '_>,
    id: &str,
    filter: &EvidenceFilter<'_>,
    historical: bool,
    any: bool,
    charge: &mut impl FnMut(usize) -> ReadResult<()>,
    mut matches: impl FnMut(&Support, i64, bool) -> ReadResult<bool>,
) -> ReadResult<Option<Checked>> {
    // 核到一半停下时，已经命中的仍算数。
    let matched = Cell::new(any);
    let mut matches = |support: &Support, hlc, eligible| {
        let hit = matches(support, hlc, eligible)?;
        matched.set(matched.get() || hit);
        Ok(hit)
    };
    let verified = (!historical)
        .then(|| snap.checked_heavy.borrow().get(id).copied())
        .flatten();
    let mut registered = false;
    if let Some(count) = verified {
        charge(count as usize)?;
    } else {
        registered = snap.unchecked_heavy.borrow().contains_key(id)
            // 先看登记了多少处，极多的不再读出来。
            || snap.checking_exhausted()
                && registered_supports(snap, id)?
                    .is_some_and(|count| count > u64::from(snap.plain_edges()));
        if !registered {
            let supports = if historical {
                store::supports(snap.view, id)?
            } else {
                store::live_supports(snap.view, id)?
            };
            charge(supports.len())?;
            let huge = supports.len() > snap.plain_edges() as usize
                && supports
                    .iter()
                    .filter(|support| !support.historical)
                    .count()
                    > snap.plain_edges() as usize;
            let stop = || huge && snap.checking_exhausted();
            if let Some(found) = inspect_verified(snap, &supports, historical, stop, &mut matches)?
            {
                let live = found.live;
                let (found_match, retired, count) = found.finish(historical);
                if !retired {
                    snap.note_checked(id, live);
                }
                return Ok(Some(Checked {
                    matched: found_match,
                    retired,
                    count,
                    complete: true,
                }));
            }
            registered = true;
        }
    }
    let (count, retired) = if let Some(count) = verified {
        (count, false)
    } else {
        let known = snap.unchecked_heavy.borrow().get(id).copied().flatten();
        let state = match known {
            Some(state) => state,
            None => {
                let state = registered_state(snap, id)?;
                snap.unchecked_heavy
                    .borrow_mut()
                    .insert(id.to_owned(), Some(state));
                state
            }
        };
        let (count, retired) = match state {
            Registered::Unfinished => return Ok(None),
            Registered::Live(count) => (count, false),
            Registered::Outdated(count) => (count, true),
            Registered::Gone => (0, true),
        };
        if retired && !historical || count == 0 {
            return Ok(Some(Checked {
                matched: false,
                retired: true,
                count,
                complete: false,
            }));
        }
        charge(count as usize)?;
        (count, retired)
    };
    if !any {
        // 每份资料认出一处就够；没有资料范围可缩时只看前一批，认不出就如实说。
        // 给真只表示这个范围里找到了、或全看完了；命中没命中看 `matched`。
        const SAMPLE: u32 = 4096;
        const BATCH: u32 = 256;
        let mut found_in = |document: Option<&str>| -> ReadResult<bool> {
            let mut skip = 0;
            loop {
                let supports = match document {
                    Some(document) => {
                        store::live_supports_in(snap.view, id, document, skip, BATCH)?
                    }
                    None => store::live_supports_page(snap.view, id, skip, BATCH)?,
                };
                snap.prime_revisions(supports.iter().map(|support| support.mention.as_str()))?;
                for support in &supports {
                    if snap.document(&support.document)?.exists
                        && let Some((false, hlc)) = support.verified(snap)?
                        && matches(support, hlc, true)?
                    {
                        return Ok(true);
                    }
                }
                skip += BATCH;
                if supports.len() < BATCH as usize {
                    return Ok(true);
                }
                if document.is_none() && skip >= SAMPLE {
                    return Ok(false);
                }
            }
        };
        if filter.documents.is_empty() {
            if !found_in(None)? && !matched.get() {
                return Ok(None);
            }
        } else {
            for document in filter.documents {
                // 子件极多时，认出以后只再找根资料自己的那几处。
                if matched.get()
                    && filter.document_tree
                    && filter.root_document.is_none_or(|root| root != document)
                {
                    continue;
                }
                found_in(Some(document))?;
            }
        }
    }
    Ok(Some(Checked {
        matched: matched.get(),
        retired,
        count,
        complete: !registered,
    }))
}

/// 图谱发布时登记的活跃出处数。
fn registered_supports(snap: &Snapshot<'_, '_>, id: &str) -> ReadResult<Option<u64>> {
    Ok(store::ranking_support_counts(snap.view, &[id])?.remove(id))
}

#[derive(Default)]
struct Inspected {
    stale: bool,
    matched: bool,
    live: u64,
    total: u64,
}

impl Inspected {
    /// 活跃支持的资料已不在时给假：整个聚合不能再读。
    fn add(
        &mut self,
        snap: &Snapshot<'_, '_>,
        support: &Support,
        check: impl FnOnce(&Support) -> ReadResult<Option<(bool, bool)>>,
    ) -> ReadResult<bool> {
        if !snap.document(&support.document)?.exists {
            if support.historical {
                return Ok(true); // 已重投影的墓碑不再污染有其他活证据的摘要。
            }
            snap.stale.set(true);
            return Ok(false);
        }
        if let Some((retired, matched)) = check(support)? {
            self.total += 1;
            self.live += u64::from(!retired);
            self.stale |= !support.historical && retired;
            // 即使已经命中，仍核对聚合的其余活跃支持，不能输出有陈旧贡献的摘要。
            self.matched |= matched;
        } else if !support.historical {
            snap.stale.set(true);
            self.stale = true;
        }
        Ok(true)
    }

    fn finish(self, historical: bool) -> (bool, bool, u64) {
        let retired = self.stale || self.live == 0;
        let count = if retired || historical {
            self.total
        } else {
            self.live
        };
        (self.matched, retired, count)
    }
}

/// 完整基础 ID 或旧 ID → 规范 ID；不返回无证或已删资料派生的占位身份。
pub(crate) fn canonical_id(snap: &Snapshot<'_, '_>, id: &str) -> ReadResult<Option<String>> {
    Ok(endpoint(snap, id)?.map(|e| e.id))
}

pub(crate) fn risk_assignments(
    snap: &Snapshot<'_, '_>,
    doc: &str,
    mentions: &[extract::GraphMention],
) -> ReadResult<Vec<(String, EntityType, String)>> {
    let Some(generation) = risk_generation(snap, doc)? else {
        return Ok(Vec::new());
    };
    let mentions: HashMap<_, _> = mentions
        .iter()
        .map(|mention| (mention.id.as_str(), mention))
        .collect();
    let mut output = Vec::new();
    for (canonical, kind, support) in store::risk_supports(snap.view, doc)? {
        let Some(mention) = mentions.get(support.mention.as_str()) else {
            continue;
        };
        let matches = RiskMentionRevision {
            document: &mention.document_id,
            created_hlc: mention.created_hlc,
            revision: mention.revision,
            by: &mention.revision_by,
        }
        .matches(
            &support.document,
            support.ingest_hlc,
            support.revision,
            support.revision_by.as_deref(),
        )?;
        if matches && !support.historical && support.generation == generation && !mention.retired {
            output.push((support.mention, kind, canonical));
        }
    }
    Ok(output)
}

fn risk_generation(snap: &Snapshot<'_, '_>, doc: &str) -> ReadResult<Option<u32>> {
    let location = snap.document(doc)?;
    Ok(location
        .published
        .map(|proof| proof.generation)
        .filter(|generation| Some(*generation) == location.located))
}

struct RiskMentionRevision<'a> {
    document: &'a str,
    created_hlc: i64,
    revision: i64,
    by: &'a str,
}

impl RiskMentionRevision<'_> {
    fn matches(
        &self,
        document: &str,
        ingest_hlc: Option<i64>,
        revision: u64,
        revision_by: Option<&str>,
    ) -> ReadResult<bool> {
        if document != self.document || ingest_hlc.is_some_and(|hlc| hlc != self.created_hlc) {
            return Err(SqlError::row_shape(0).into());
        }
        Ok(u64::try_from(self.revision).ok() == Some(revision)
            && revision_by.is_none_or(|by| by == self.by))
    }
}

pub(crate) struct RiskAccountSupport {
    pub(crate) canonical: String,
    pub(crate) member: String,
    pub(crate) document: String,
    pub(crate) mention: String,
    pub(crate) value: Option<String>,
    pub(crate) attributes: Vec<clairmap_contracts::ontology::AttributePair>,
    pub(crate) confidence: f32,
    pub(crate) example: bool,
}

/// 在同一读事务中逐页交付合格支持，资料发布证明沿用图谱读快照。
pub(crate) fn risk_account_supports<'a>(
    snap: &Snapshot<'_, '_>,
    accounts: impl Iterator<Item = &'a str>,
    stopped: &impl Fn() -> bool,
    mut visit: impl FnMut(RiskAccountSupport) -> Result<(), SqlError>,
) -> ReadResult<Vec<String>> {
    const ACCOUNTS_PER_QUERY: usize = 32;
    const SUPPORTS_PER_PAGE: u32 = 256;
    let accounts: Vec<_> = accounts.collect();
    let mut generations = HashMap::new();
    for accounts in accounts.chunks(ACCOUNTS_PER_QUERY) {
        let ids = serde_json::to_string(accounts).map_err(|_| SqlError::row_shape(0))?;
        let mut after = store::RiskSupportPosition::default();
        loop {
            if stopped() {
                return Err(ReadError::Budget);
            }
            let mut rows =
                store::risk_account_supports(snap.view, &ids, &after, SUPPORTS_PER_PAGE + 1)?;
            if rows.is_empty() {
                break;
            }
            let more = rows.len() > SUPPORTS_PER_PAGE as usize;
            rows.truncate(SUPPORTS_PER_PAGE as usize);
            let mention_ids = rows
                .iter()
                .map(|row| row.position.mention.as_str())
                .collect();
            let mentions: HashMap<_, _> = extract::risk_account_mentions(snap.view, &mention_ids)?
                .into_iter()
                .map(|mention| (mention.id.clone(), mention))
                .collect();
            if more {
                after = rows.last().expect("有下一页时本页已填满").position.clone();
            }
            for slot in rows {
                if stopped() {
                    return Err(ReadError::Budget);
                }
                let position = slot.position;
                let generation = if let Some(&generation) = generations.get(&position.document) {
                    generation
                } else {
                    let generation = risk_generation(snap, &position.document)?;
                    generations.insert(position.document.clone(), generation);
                    generation
                };
                let (Some(generation), Some(mention)) =
                    (generation, mentions.get(&position.mention))
                else {
                    continue;
                };
                let matches = RiskMentionRevision {
                    document: &mention.document,
                    created_hlc: mention.created_hlc,
                    revision: mention.revision,
                    by: &mention.revision_by,
                }
                .matches(
                    &position.document,
                    slot.ingest_hlc,
                    slot.revision,
                    slot.revision_by.as_deref(),
                )?;
                if !matches
                    || slot.generation != generation
                    || mention
                        .attributes
                        .iter()
                        .any(|attribute| attribute.name == "partial" && attribute.value == "true")
                {
                    continue;
                }
                visit(RiskAccountSupport {
                    canonical: position.account,
                    member: slot.member,
                    document: position.document,
                    mention: position.mention,
                    value: mention.normalized.clone(),
                    attributes: mention.attributes.clone(),
                    confidence: mention.confidence,
                    example: mention.example
                        || mention.attributes.iter().any(|attribute| {
                            attribute.name == "example" && attribute.value == "true"
                        }),
                })?;
            }
            if !more {
                break;
            }
        }
    }
    Ok(generations.into_keys().collect())
}

pub(crate) struct RiskMembers {
    pub(crate) members: Vec<store::RiskMember>,
    pub(crate) legacy: Vec<(String, String)>,
}

pub(crate) fn risk_members(
    snap: &Snapshot<'_, '_>,
    canonicals: &BTreeSet<String>,
    unmatched: &BTreeSet<String>,
) -> ReadResult<RiskMembers> {
    let mut canonicals = canonicals.clone();
    if !unmatched.is_empty() {
        let ids = serde_json::to_string(unmatched).map_err(|_| SqlError::row_shape(0))?;
        canonicals.extend(store::risk_rejected(snap.view, &ids)?);
    }
    let ids = serde_json::to_string(&canonicals).map_err(|_| SqlError::row_shape(0))?;
    Ok(RiskMembers {
        members: store::risk_members(snap.view, &ids)?,
        legacy: store::risk_legacy(snap.view, &ids)?,
    })
}

pub(crate) fn risk_edited_accounts(
    view: &Query<'_>,
    ids: &[&str],
) -> Result<Vec<String>, SqlError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let ids = serde_json::to_string(ids).map_err(|_| SqlError::row_shape(0))?;
    store::risk_edited_accounts(view, &ids)
}

/// 这些资料里出处极多的实体：一动就要把含它的资料全部重判，合着算一次比逐份算省得多。
pub(crate) fn risk_shared_entities(
    view: &Query<'_>,
    documents: &[&str],
    least: u32,
) -> Result<Vec<String>, SqlError> {
    let documents = serde_json::to_string(documents).map_err(|_| SqlError::row_shape(0))?;
    store::shared_entities(view, &documents, least)
}

pub(crate) fn risk_documents_with(
    view: &Query<'_>,
    documents: &[&str],
    entities: &[String],
) -> Result<Vec<String>, SqlError> {
    let documents = serde_json::to_string(documents).map_err(|_| SqlError::row_shape(0))?;
    let entities = serde_json::to_string(entities).map_err(|_| SqlError::row_shape(1))?;
    store::documents_with_entities(view, &documents, &entities)
}

pub(crate) fn prime_risk_labels(snap: &Snapshot<'_, '_>, ids: &[&str]) -> ReadResult<()> {
    prime_live_relation_endpoints(snap, ids.iter().copied())
}

pub(crate) fn risk_label(
    snap: &Snapshot<'_, '_>,
    id: &str,
) -> ReadResult<Option<RelationEndpoint>> {
    if let Some((label, _)) = live_relation_endpoint(snap, id)? {
        return Ok(Some(label));
    }
    // 未通过活证据检查的实体仍沿正式的历史可见性口径读取。
    let Some(basis) = known_basis(snap, id)? else {
        return Ok(None);
    };
    if summary_evidence(snap, &basis, &EvidenceFilter::default(), true)?.is_some() {
        return Ok(Some(relation_endpoint(basis, false)?.0));
    }
    Ok(None)
}

fn known_basis(snap: &Snapshot<'_, '_>, id: &str) -> ReadResult<Option<Basis>> {
    if !full_id(id, "ent_") {
        return Err(ReadError::Usage);
    }
    let Some(basis) = store::lookup(snap.view, id)? else {
        return Ok(None);
    };
    if basis.canonical_id == basis.member.id {
        return Ok(Some(basis));
    }
    let graph =
        store::basis(snap.view, &basis.canonical_id)?.ok_or_else(|| SqlError::row_shape(0))?;
    if graph.canonical_id != graph.member.id || graph.member.entity_type != basis.member.entity_type
    {
        return Err(SqlError::row_shape(0).into());
    }
    Ok(Some(graph))
}

fn summarize(
    snap: &Snapshot<'_, '_>,
    basis: &Basis,
    filter: &EvidenceFilter<'_>,
    historical: bool,
) -> ReadResult<Option<EntitySummary>> {
    summary_evidence(snap, basis, filter, historical)?
        .map(|found| {
            let mut item = make_summary(snap, basis, found.count, found.retired)?;
            item.in_document = found.in_document;
            item.evidence_count_incomplete = !found.complete;
            Ok(item)
        })
        .transpose()
}

struct SummaryEvidence {
    count: u64,
    retired: bool,
    in_document: Option<bool>,
    /// 逐条核过；为假时 `count` 是登记的处数。
    complete: bool,
}

fn summary_evidence(
    snap: &Snapshot<'_, '_>,
    basis: &Basis,
    filter: &EvidenceFilter<'_>,
    historical: bool,
) -> ReadResult<Option<SummaryEvidence>> {
    if basis.member.entity_type.phase() != OntologyPhase::M1 {
        return Ok(None);
    }
    let id = basis.member.id.as_str();
    let mut in_document = filter.root_document.map(|_| false);
    let checked = check_entity(
        snap,
        id,
        filter,
        historical,
        filter.is_unrestricted(),
        &mut |_| Ok(()),
        |support, hlc, eligible| {
            let matched = eligible && filter.matches_support(support, hlc)?;
            if matched && filter.root_document == Some(support.document.as_str()) {
                in_document = Some(true);
            }
            Ok(matched)
        },
    )?;
    let Some(checked) = checked else {
        // 没核完的先不给，别的照常；调用方写明是哪个。
        snap.skip_entity(id);
        return Ok(None);
    };
    let retired = checked.retired || basis.member.retired;
    // 重聚合后若仍无活证，缓存标签可能来自某个已真删除的旧支持；不把剩余历史当成它的授权。
    if retired && historical {
        for support in store::supports(snap.view, id)? {
            if !snap.document(&support.document)?.exists {
                return Ok(None);
            }
        }
    }
    if !checked.matched || checked.count == 0 || (retired && !historical) {
        return Ok(None);
    }
    Ok(Some(SummaryEvidence {
        count: checked.count,
        retired,
        in_document,
        complete: checked.complete,
    }))
}

/// 成批取来的端点证据是否仍算数。
fn live_evidence(snap: &Snapshot<'_, '_>, basis: &Basis, supports: &[Support]) -> ReadResult<bool> {
    let (matched, retired, count) =
        inspect_supports(snap, supports, &EvidenceFilter::default(), false)?;
    Ok(matched && count != 0 && !retired && !basis.member.retired)
}

/// 活边只需要已复核端点的身份、显示名和状态，不读取规范值或别名。
pub(in crate::modules) fn live_relation_endpoint(
    snap: &Snapshot<'_, '_>,
    id: &str,
) -> ReadResult<Option<LiveEndpoint>> {
    if let Some(hit) = snap.live_endpoints.borrow().get(id) {
        return Ok(hit.value.clone());
    }
    let mut heavy = false;
    let value = (|| {
        let Some(basis) = known_basis(snap, id)? else {
            return Ok(None);
        };
        if snap.checked_heavy.borrow().contains_key(&basis.member.id) {
            heavy = true;
            return Ok(Some(relation_endpoint(basis, false)?));
        }
        let Some(found) = summary_evidence(snap, &basis, &EvidenceFilter::default(), false)? else {
            return Ok(None);
        };
        heavy = found.count > HEAVY_SUPPORTS as u64;
        Ok::<_, ReadError>(Some(relation_endpoint(basis, !found.complete)?))
    })()?;
    cache_live_endpoint(snap, id.to_owned(), value.clone(), heavy);
    Ok(value)
}

fn relation_endpoint(basis: Basis, incomplete: bool) -> ReadResult<LiveEndpoint> {
    let member = basis.member;
    Ok((
        RelationEndpoint {
            id: member.id,
            entity_type: member.entity_type,
            label: member.label.ok_or_else(|| SqlError::row_shape(5))?,
            normalized: None,
            evidence_incomplete: incomplete,
        },
        basis.state,
    ))
}

fn cache_live_endpoint(
    snap: &Snapshot<'_, '_>,
    id: String,
    value: Option<LiveEndpoint>,
    heavy: bool,
) {
    const MAX_ENTRIES: usize = 4096;
    const MAX_BYTES: usize = 4 * 1024 * 1024;
    let size = |value: &Option<LiveEndpoint>| {
        value
            .as_ref()
            .map_or(0, |(endpoint, _)| endpoint.label.len())
    };
    let mut cache = snap.live_endpoints.borrow_mut();
    let mut bytes = snap.live_endpoint_bytes.get() + size(&value);
    if cache.len() >= MAX_ENTRIES || bytes > MAX_BYTES {
        // 顺着边往前读时旧端点多半不再用到，腾给后面的页；贵的留着，不每隔几页重核一遍。
        cache.retain(|_, entry| entry.heavy);
        bytes = size(&value)
            + cache
                .values()
                .map(|entry| size(&entry.value))
                .sum::<usize>();
    }
    if cache.len() < MAX_ENTRIES && bytes <= MAX_BYTES {
        cache.insert(id, CachedEndpoint { value, heavy });
        snap.live_endpoint_bytes.set(bytes);
    }
}

pub(in crate::modules) fn prime_live_relation_endpoints<'a>(
    snap: &Snapshot<'_, '_>,
    ids: impl Iterator<Item = &'a str>,
) -> ReadResult<()> {
    let cache = snap.live_endpoints.borrow();
    let checked = snap.checked_heavy.borrow();
    let unchecked = snap.unchecked_heavy.borrow();
    let missing: BTreeSet<_> = ids
        .filter(|id| {
            !cache.contains_key(*id) && !checked.contains_key(*id) && !unchecked.contains_key(*id)
        })
        .collect();
    drop((cache, checked, unchecked));
    if missing.len() <= 1 {
        return Ok(());
    }
    let missing: Vec<_> = missing.into_iter().collect();
    let Some(inputs) = store::live_endpoint_inputs(snap.view, &missing)? else {
        return Ok(());
    };
    snap.prime_revisions(
        inputs
            .iter()
            .flat_map(|(_, supports)| supports.iter().map(|support| support.mention.as_str())),
    )?;
    for (basis, supports) in inputs {
        let id = basis.member.id.clone();
        let heavy = supports.len() > HEAVY_SUPPORTS;
        let value = if basis.member.entity_type.phase() == OntologyPhase::M1
            && live_evidence(snap, &basis, &supports)?
        {
            Some(relation_endpoint(basis, false)?)
        } else {
            None
        };
        cache_live_endpoint(snap, id, value, heavy);
    }
    Ok(())
}

fn make_summary(
    snap: &Snapshot<'_, '_>,
    basis: &Basis,
    evidence_count: u64,
    retired: bool,
) -> ReadResult<EntitySummary> {
    let member = &basis.member;
    let (canon_v, normalized) = unique_normalized(snap, &member.id)?
        .map_or((None, None), |(version, value)| {
            (Some(version), Some(value))
        });
    Ok(EntitySummary {
        id: member.id.clone(),
        entity_type: member.entity_type,
        identity_kind: member.identity_kind,
        canon_v,
        label: member.label.clone().ok_or_else(|| SqlError::row_shape(5))?,
        normalized,
        state: basis.state,
        sources: basis.sources.clone(),
        confidence: basis.confidence,
        evidence_count,
        evidence_count_incomplete: false,
        in_document: None,
        retired,
        degree: None,
        degree_incomplete: false,
        related: None,
    })
}

/// 调用方已核对实体证据。只交付规范类中唯一的值，保留成员实际使用的规范化版本。
pub(in crate::modules) fn unique_normalized(
    snap: &Snapshot<'_, '_>,
    id: &str,
) -> ReadResult<Option<(u32, String)>> {
    let mut values = store::values(snap.view, id)?;
    Ok(if values.len() == 1 {
        values.pop()
    } else {
        None
    })
}

/// 图谱和 10b 在同一快照内读任一端点；历史可见性与实体详情相同。
pub(in crate::modules) fn endpoint(
    snap: &Snapshot<'_, '_>,
    basis_id: &str,
) -> ReadResult<Option<EntitySummary>> {
    if let Some(hit) = snap.endpoints.borrow().get(basis_id) {
        return Ok(hit.clone());
    }
    let value = match known_basis(snap, basis_id)? {
        Some(basis) => summarize(snap, &basis, &EvidenceFilter::default(), true)?,
        None => None,
    };
    // 高扇出时多个边读取同一个端点。只缓存身份有限的一页，不跨读事务保留原值。
    let mut endpoints = snap.endpoints.borrow_mut();
    if endpoints.len() < 128 {
        endpoints.insert(basis_id.to_owned(), value.clone());
    }
    Ok(value)
}

pub(crate) fn entity_page(
    snap: &Snapshot<'_, '_>,
    filter: &EntityFilter<'_>,
    start: &Position,
    limit: u32,
) -> ReadResult<Page<EntitySummary>> {
    entity_page_with(snap, filter, start, limit, false, |_| Ok(()))
}

pub(crate) fn entity_page_with(
    snap: &Snapshot<'_, '_>,
    filter: &EntityFilter<'_>,
    start: &Position,
    limit: u32,
    batch_degrees: bool,
    mut enrich: impl FnMut(&mut EntitySummary) -> ReadResult<()>,
) -> ReadResult<Page<EntitySummary>> {
    filter.evidence.validate()?;
    let types = filter
        .entity_type
        .as_ref()
        .map_or(filter.types, std::slice::from_ref);
    let state = filter.state.as_ref().and_then(enum_text);
    let scan = if batch_degrees {
        limit.clamp(page_scan(snap.view), MAX_SCAN)
    } else {
        page_scan(snap.view)
    };
    let mut rows = store::entities(
        snap.view,
        start.key.first().map_or("", String::as_str),
        types,
        state.as_deref(),
        filter.include_retired,
        filter.evidence.documents,
        scan + 1,
    )?;
    let scan = scan as usize;
    let more = rows.len() > scan;
    rows.truncate(scan);
    let degrees = if batch_degrees && !rows.is_empty() {
        let ids: Vec<_> = rows.iter().map(|basis| basis.member.id.as_str()).collect();
        match crate::modules::graph::list_degrees(snap, &ids) {
            Ok(degrees) => Some(degrees),
            Err(ReadError::Budget) => None,
            Err(error) => return Err(error),
        }
    } else {
        None
    };
    collect_page(
        snap,
        rows,
        limit,
        |basis| {
            let key = Position::new(0, vec![basis.member.id.clone()]);
            let mut item = summarize(snap, &basis, &filter.evidence, filter.include_retired)?;
            item = item.filter(|entity| {
                filter.band.is_none_or(|band| {
                    band == clairmap_contracts::extract_cmd::ConfidenceBand::of(entity.confidence)
                })
            });
            if let Some(item) = &mut item {
                if let Some(degrees) = &degrees {
                    // 没有数的（相连关系太多）留空，由 `enrich` 标明。
                    item.degree = if item.retired || item.state == Status::Rejected {
                        Some(0)
                    } else {
                        degrees.get(&item.id).copied()
                    };
                }
                enrich(item)?;
            }
            Ok((key, item))
        },
        start,
        more,
    )
}

pub(super) fn page_scan(view: &Query<'_>) -> u32 {
    if view.is_bounded() { 32 } else { MAX_SCAN }
}

/// 只计默认列表中已有活跃支持的规范类；成批读取支持，不读取实体展示值。
pub(crate) fn entity_stats_page(
    snap: &Snapshot<'_, '_>,
    start: &Position,
    limit: u32,
    filter: &EvidenceFilter<'_>,
    state: Option<Status>,
) -> ReadResult<Page<EntityType>> {
    filter.validate()?;
    let after = match start.key.as_slice() {
        [] if start.segment == 0 => "",
        [id] if start.segment == 0 && full_id(id, "ent_") => id.as_str(),
        _ => return Err(ReadError::Usage),
    };
    let state = state.as_ref().and_then(enum_text);
    let scan = limit.clamp(MAX_SCAN, MAX_SUMMARY_SCAN);
    let mut rows = store::stats_candidates(snap.view, after, state.as_deref(), scan)?;
    let more = rows.len() > scan as usize;
    rows.truncate(scan as usize);
    let ids: Vec<_> = rows
        .iter()
        .filter(|(_, ty)| ty.is_some())
        .map(|(id, _)| id.as_str())
        .collect();
    let mut batched = if ids.len() > 1 {
        store::live_supports_for(snap.view, &ids)?
    } else {
        None
    };
    collect_page(
        snap,
        rows,
        limit,
        |(id, entity_type)| {
            let key = Position::new(0, vec![id]);
            let Some(ty) = entity_type.filter(|ty| ty.phase() == OntologyPhase::M1) else {
                return Ok((key, None));
            };
            let supports = match &mut batched {
                Some(rows) => rows.remove(&key.key[0]).unwrap_or_default(),
                None => store::live_supports(snap.view, &key.key[0])?,
            };
            let (matched, retired, count) = inspect_supports(snap, &supports, filter, false)?;
            let live = matched && !retired && count != 0;
            if live {
                snap.note_checked(&key.key[0], count);
            }
            Ok((key, live.then_some(ty)))
        },
        start,
        more,
    )
}

/// 文档批量入口：用同一个活跃支持与其它证据条件取交集；不逐文档开查询快照。
#[allow(dead_code, reason = "D154 读接口，10b 接续")]
pub(crate) fn entities_for_documents(
    snap: &Snapshot<'_, '_>,
    filter: &EntityFilter<'_>,
    start: &Position,
    limit: u32,
) -> ReadResult<Page<EntitySummary>> {
    if filter.evidence.documents.is_empty() {
        return Err(ReadError::Usage);
    }
    entity_page(snap, filter, start, limit)
}

/// 只接受已登记的实体谓词。与文档、来源和时间在同一条活跃支持上判定。
#[derive(Clone, Copy)]
pub(crate) enum EntityPredicate<'a> {
    Any,
    CredentialKind(&'a str),
    NormalizedIp(&'a str),
}

pub(crate) struct LiveEntityFilter<'a> {
    pub(crate) types: &'a [EntityType],
    pub(crate) state: Option<Status>,
    pub(crate) evidence: EvidenceFilter<'a>,
    pub(crate) predicate: EntityPredicate<'a>,
}

pub(crate) struct LiveEntityMatch {
    pub(crate) evidence: Option<GraphEvidence>,
    pub(crate) summary: Option<EntitySummary>,
    pub(crate) documents: BTreeSet<String>,
}

fn matches_payload(
    snap: &Snapshot<'_, '_>,
    evidence: &GraphEvidence,
    predicate: EntityPredicate<'_>,
    charge: &mut impl FnMut(u32, usize) -> bool,
) -> ReadResult<bool> {
    if matches!(predicate, EntityPredicate::Any) {
        return Ok(true);
    }
    // 载荷筛选要求支持明确记住发布客户端，而不只记住相同的 HLC 值。
    if evidence.payload_revision_by.is_none() {
        snap.stale.set(true);
        return Ok(false);
    }
    if !charge(1, 512) {
        return Err(ReadError::Budget);
    }
    // checked 已在同一查询快照核对代次与提及修订；这里只读它指向的提及，不采用相邻提及或派生的类标签。
    let Some(detail) = extract::mention_detail(snap.view, &evidence.mention_id, false)? else {
        return Err(SqlError::row_shape(0).into());
    };
    // 现有精确 ID 读接口还带同区间及子提及。在这里计入预算，但绝不从这些附带条目取选择器值。
    let mention = detail.mention;
    let mut bytes = mention.raw.len() + mention.normalized.len();
    for attribute in &mention.attributes {
        bytes = bytes.saturating_add(attribute.name.len() + attribute.value.len() + 64);
    }
    let ancillary_count = detail.candidates.len() + detail.children.len();
    for other in detail.candidates.iter().chain(&detail.children) {
        bytes = bytes.saturating_add(
            other.raw.len() + other.normalized.as_ref().map_or(0, String::len) + 512,
        );
    }
    if !charge(ancillary_count as u32, bytes) {
        return Err(ReadError::Budget);
    }
    if detail.retired || mention.document_id != evidence.document_id {
        return Err(SqlError::row_shape(0).into());
    }
    Ok(match predicate {
        EntityPredicate::Any => true,
        EntityPredicate::CredentialKind(expected) => {
            let mut values = mention
                .attributes
                .iter()
                .filter(|attr| attr.name == "credential_kind");
            mention.entity_type == EntityType::Credential
                && values.next().is_some_and(|attr| attr.value == expected)
                && values.next().is_none()
        }
        EntityPredicate::NormalizedIp(expected) => {
            mention.entity_type == EntityType::Ip
                && mention.canon_v == Some(CANON_VERSION)
                && mention.normalized == expected
        }
    })
}

/// 搜索专用的活跃支持页。可只取匹配文档，不构造标签、别名或展示摘要。
/// 预算回调由调用方跨批次/项目共享；只在已完成一个键后继续，预算绝不吞掉未核对的键：
/// 本页第一个就因出处太多而核不完时，越过它并另给出它的编号。
pub(crate) fn live_entity_page(
    snap: &Snapshot<'_, '_>,
    filter: &LiveEntityFilter<'_>,
    start: &Position,
    limit: u32,
    with_summary: bool,
    mut charge: impl FnMut(u32, usize) -> bool,
) -> ReadResult<(Page<LiveEntityMatch>, bool, Option<String>)> {
    filter.evidence.validate()?;
    let after = match start.key.as_slice() {
        [] if start.segment == 0 => "",
        [id] if start.segment == 0 && full_id(id, "ent_") => id.as_str(),
        _ => return Err(ReadError::Usage),
    };
    let types = match filter.types {
        [ty] => std::slice::from_ref(ty),
        _ => &[],
    };
    let state = filter.state.as_ref().and_then(enum_text);
    if !charge(1, 0) {
        return Err(ReadError::Budget);
    }
    let rows = store::entities(
        snap.view,
        after,
        types,
        state.as_deref(),
        false,
        filter.evidence.documents,
        page_scan(snap.view) + 1,
    )?;
    let more = rows.len() > MAX_SCAN as usize;
    let mut page = Page {
        items: Vec::new(),
        next: None,
    };
    if !with_summary && !filter.evidence.documents.is_empty() {
        // 只问哪些资料里有它：出处多的不必整个核一遍，直接到各份资料里各认一处。
        let ids: Vec<_> = rows.iter().map(|basis| basis.member.id.as_str()).collect();
        let counts = store::ranking_support_counts(snap.view, &ids)?;
        let mut unchecked = snap.unchecked_heavy.borrow_mut();
        for (id, count) in counts {
            if count > u64::from(snap.plain_edges()).min(HEAVY_SUPPORTS as u64) {
                unchecked.entry(id).or_insert(None);
            }
        }
    }
    let mut previous = start.clone();
    let mut bytes = 0;
    for basis in rows.into_iter().take(MAX_SCAN as usize) {
        if page.items.len() >= limit as usize {
            page.next = Some(previous);
            return Ok((page, false, None));
        }
        let key = Position::new(0, vec![basis.member.id.clone()]);
        let checked = (|| -> ReadResult<Option<LiveEntityMatch>> {
            let member = &basis.member;
            let decoded = member.label.as_ref().map_or(0, String::len)
                + member.normalized.as_ref().map_or(0, String::len);
            if !charge(1, decoded + 512) {
                return Err(ReadError::Budget);
            }
            if member.retired
                || member.entity_type.phase() != OntologyPhase::M1
                || (!filter.types.is_empty() && !filter.types.contains(&member.entity_type))
            {
                return Ok(None);
            }
            let mut evidence = None;
            let mut documents = BTreeSet::new();
            let charge = RefCell::new(&mut charge);
            let checked = check_entity(
                snap,
                &member.id,
                &filter.evidence,
                false,
                false,
                &mut |supports| {
                    // 每条使用一条图记录、一次提及回查；文档/代次查询在快照内缓存。
                    let charged = charged_supports(supports);
                    if (charge.borrow_mut())((charged as u32) * 2, 512 * charged) {
                        Ok(())
                    } else {
                        Err(ReadError::Budget)
                    }
                },
                |support, hlc, eligible| {
                    if !eligible
                        || !filter.evidence.matches_support(support, hlc)?
                        || (with_summary && !documents.is_empty())
                        || documents.contains(&support.document)
                    {
                        return Ok(false);
                    }
                    // 只有要给出的那几条才取定位。
                    let Some(e) = support.checked(snap)? else {
                        return Ok(false);
                    };
                    if !(charge.borrow_mut())(0, e.parts.len() * 128) {
                        return Err(ReadError::Budget);
                    }
                    if e.unavailable
                        || !matches_payload(snap, &e, filter.predicate, &mut **charge.borrow_mut())?
                    {
                        return Ok(false);
                    }
                    documents.insert(support.document.clone());
                    if with_summary && snap.view.is_bounded() {
                        evidence = Some(e);
                    }
                    Ok(true)
                },
            )?
            .ok_or(ReadError::Budget)?;
            if checked.retired || documents.is_empty() {
                return Ok(None);
            }
            let summary = with_summary
                .then(|| make_summary(snap, &basis, checked.count, false))
                .transpose()?
                .map(|mut summary| {
                    summary.evidence_count_incomplete = !checked.complete;
                    summary
                });
            Ok(Some(LiveEntityMatch {
                evidence,
                summary,
                documents,
            }))
        })();
        match checked {
            Ok(Some(item)) => {
                if let Some(summary) = &item.summary {
                    let size = serde_json::to_vec(summary)
                        .map_err(|_| SqlError::row_shape(0))?
                        .len()
                        + 1;
                    if size > 512 * 1024 {
                        return Err(ReadError::Budget);
                    }
                    if bytes + size > 512 * 1024 {
                        page.next = Some(previous);
                        return Ok((page, false, None));
                    }
                    bytes += size;
                }
                page.items.push(item);
            }
            Ok(None) => {}
            Err(ReadError::Budget) if previous != *start => {
                page.next = Some(previous);
                return Ok((page, true, None));
            }
            // 本页第一个就核不完：处数极多的越过并说明是哪一个，不让每次重试都停在同一处。
            Err(ReadError::Budget)
                if with_summary
                    && registered_supports(snap, &basis.member.id)?
                        .is_some_and(|count| count > u64::from(snap.plain_edges())) =>
            {
                page.next = Some(key);
                return Ok((page, true, Some(basis.member.id)));
            }
            Err(error) => return Err(error),
        }
        previous = key;
    }
    page.next = more.then_some(previous);
    Ok((page, false, None))
}

#[derive(Serialize)]
#[serde(untagged)]
enum DetailItem {
    Evidence(GraphEvidence),
    Alias(EntityAlias),
    Member(EntityMember),
}

/// 证据键由稳定 ID 组成；角色/基础身份在同提及多槽时破同分。
fn evidence_rows(
    snap: &Snapshot<'_, '_>,
    canonical: &str,
    start: &Position,
) -> ReadResult<(Vec<(Position, Support)>, bool)> {
    let mut rows = store::evidence_rows(snap.view, canonical, &start.key)?;
    let scan = page_scan(snap.view) as usize;
    let more = rows.len() > scan;
    rows.truncate(scan);
    Ok((
        rows.into_iter()
            .map(|(basis, s)| {
                (
                    Position::new(
                        0,
                        vec![s.document.clone(), s.mention.clone(), s.role.clone(), basis],
                    ),
                    s,
                )
            })
            .collect(),
        more,
    ))
}

#[allow(dead_code, reason = "D154 读接口，10b 接续")]
pub(crate) fn evidence_page(
    snap: &Snapshot<'_, '_>,
    id: &str,
    start: &Position,
    limit: u32,
) -> ReadResult<Page<GraphEvidence>> {
    let Some(summary) = endpoint(snap, id)? else {
        return Ok(Page {
            items: Vec::new(),
            next: None,
        });
    };
    let (rows, more) = evidence_rows(snap, &summary.id, start)?;
    collect_page(
        snap,
        rows,
        limit,
        |(pos, s)| Ok((pos, s.checked(snap)?)),
        start,
        more,
    )
}

pub(crate) fn entity_detail(
    snap: &Snapshot<'_, '_>,
    id: &str,
    start: &Position,
    limit: u32,
) -> ReadResult<Option<(EntityShow, Option<Position>)>> {
    let Some(entity) = endpoint(snap, id)? else {
        return Ok(None);
    };
    let canonical = &entity.id;
    // 详情每页只读一段，段末推进到下一段；空段直接略过。
    let mut pos = start.clone();
    let page = loop {
        let mut page = match pos.segment {
            0 => {
                let (rows, more) = evidence_rows(snap, canonical, &pos)?;
                collect_page(
                    snap,
                    rows,
                    limit,
                    |(key, s)| Ok((key, s.checked(snap)?.map(DetailItem::Evidence))),
                    &pos,
                    more,
                )?
            }
            1 => {
                let mut rows = store::aliases(
                    snap.view,
                    canonical,
                    pos.key.first().map_or("", String::as_str),
                )?;
                let more = rows.len() > MAX_SCAN as usize;
                rows.truncate(MAX_SCAN as usize);
                collect_page(
                    snap,
                    rows,
                    limit,
                    |mut a| {
                        let key = Position::new(1, vec![a.id.clone()]);
                        if let EntityAliasValue::Name {
                            mention_id,
                            provenance_id,
                            ..
                        } = &mut a.value
                        {
                            let Some(loc) = extract::evidence_location(snap.view, mention_id)?
                            else {
                                return Ok((key, None));
                            };
                            let doc = snap.document(&loc.document_id)?;
                            if !doc.exists {
                                return Ok((key, None));
                            }
                            a.retired |= loc.retired || doc.published.is_none();
                            if let Some(p) = provenance_id.as_ref()
                                && ingest::search_provenance(snap.view, &loc.document_id, p)?
                                    .is_none()
                            {
                                *provenance_id = None;
                            }
                        }
                        Ok((key, Some(DetailItem::Alias(a))))
                    },
                    &pos,
                    more,
                )?
            }
            2 => {
                let mut rows = store::members(
                    snap.view,
                    canonical,
                    pos.key.first().map_or("", String::as_str),
                )?;
                let more = rows.len() > MAX_SCAN as usize;
                rows.truncate(MAX_SCAN as usize);
                collect_page(
                    snap,
                    rows,
                    limit,
                    |mut b| {
                        if b.retired {
                            b.label = None;
                            b.normalized = None;
                            b.canon_v = None;
                        }
                        Ok((
                            Position::new(2, vec![b.id.clone()]),
                            Some(DetailItem::Member(b)),
                        ))
                    },
                    &pos,
                    more,
                )?
            }
            _ => return Err(ReadError::Usage),
        };
        if page.next.is_some() || pos.segment == 2 {
            break page;
        }
        pos = Position::new(pos.segment + 1, Vec::new());
        if !page.items.is_empty() {
            page.next = Some(pos);
            break page;
        }
    };
    let mut evidence = Vec::new();
    let mut aliases = Vec::new();
    let mut members = Vec::new();
    for item in page.items {
        match item {
            DetailItem::Evidence(e) => evidence.push(e),
            DetailItem::Alias(a) => aliases.push(a),
            DetailItem::Member(m) => members.push(m),
        }
    }
    Ok(Some((
        EntityShow {
            requested_id: (id != canonical).then(|| id.to_owned()),
            entity,
            evidence,
            aliases,
            members,
            next_cursor: None,
            projection: snap.projection(),
        },
        page.next,
    )))
}

/// 校验来源集合排序并去重，不按枚举声明顺序输出。
pub(in crate::modules) fn sources(text: &str) -> Result<Vec<Source>, SqlError> {
    let codes: BTreeSet<String> = serde_json::from_str(text).map_err(|_| SqlError::row_shape(0))?;
    if codes.is_empty() {
        return Err(SqlError::row_shape(0));
    }
    codes
        .iter()
        .map(|code| crate::infra::db::parse_enum(code).ok_or_else(|| SqlError::row_shape(0)))
        .collect()
}
