//! 只读调用的引擎池（BUG-14，BUG14-D1 至 D3，ADR-0040 第 3 节第 8 条的修订；释放时长由负责人 2026-12-17 定）：
//! 界面的只读调用不再每次新建引擎，从这里借一个用完还回来。
//!
//! 为什么要池：原来每次调用都新建一个 [`clairmap_core::Engine`]，每个引擎第一次用时都要重新读主密钥、打开全局库并做
//! 启动核对；打开一份资料时同时发出的五六条只读调用各做一遍，越并越慢。借来的引擎已经载入过这些，每条命令只做它自己的
//! 那部分（项目会话、项目锁与权限检查仍由核心按命令各自做，引擎上不留会话）。哪些调用能借，由 `bridge::execute_call`
//! 按这次调用的实际参数判断（核心会把带 `reveal`、`all_projects` 的只读命令改成写，见 `bridge::writes`）。
//!
//! 池里放什么、活多久：
//!
//! - 池里只有空闲的引擎本身。引擎的运行时持有主密钥（核心的 `Secret32`，`Zeroizing`）、设备身份（含设备私钥，
//!   核心的 `ClientIdentity`，私钥不出 `keystore`）与全局库连接（开着 `cipher_memory_security` 的 SQLCipher，D35）。
//!   引擎释放时由核心按原来的方式清零、关库。池不复制、不另存任何密钥。
//! - **闲置释放**（负责人 2026-12-17 定：“主密钥闲置超过 30 分钟再关掉，业务优先”）：从最后一次**用户发起的调用**起算，满
//!   [`IDLE_RELEASE`] 就整池释放。界面定时发的查询（后台循环里的 `pipeline status`、后台推进本身、面板与语义分析页的
//!   定时刷新）标成后台调用，借引擎时不让计时重新开始，不然窗口开着就永远不关。闲置到期后，后台调用照样能借：新建一个，
//!   用完直接释放、不进池（与改前每次新建相同）；下一次用户调用到来，计时重新开始。
//!   由 [`ReadPool::reap`] 执行：后台线程每隔 [`REAP_INTERVAL`] 调一次，每次借出、归还时也顺带判断。
//! - **刷新寿命** [`REFRESH_AGE`]：引擎建出满这么久就不再借出、也不再收回，下一条调用换一个新建的。它不缩短主密钥在内存里
//!   的时间（有人在用时主密钥本来就一直在），只让别的进程（命令行、MCP）改过的状态（换了密钥、打开了高吞吐模式）
//!   至多这么久就被池里的引擎看到。
//! - **当场清空**：关窗口时 [`ReadPool::close`]，之后借出的用完直接释放、不再进池；任何会写的调用、带口令的命令开始与
//!   结束时 [`ReadPool::invalidate`]（切项目、删项目、换密钥或恢复密钥都在其中），作废前借出去的还回来直接释放。
//! - 一个引擎同一时刻只借给一条调用（[`Lease`] 独占），核心的一次性提示每条调用后取走，不串到别的调用里。
//!   命令执行中 panic 时，引擎不还回池，直接释放；新建引擎时 panic，名额照样退回。
//! - **排队**：普通的只读调用同一时刻至多 [`MAX_LEASES`] 条，按到达先后。前端标成高优先的读取（预览、回资料页的名单、
//!   新页面的第一批读取）另有 [`URGENT_LEASES`] 个位子：排在所有普通读取前面，不等正在跑的普通读取，和它并排跑
//!   （不打断它）；高优先的在跑或在等时，普通的不开始。
//!
//! 池本身不依赖 Tauri，所有平台都编译、都测试。

use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// 闲置多久就整池释放：从最后一次用户发起的调用起算（负责人 2026-12-17 定：闲置超过 30 分钟再关）。
pub(crate) const IDLE_RELEASE: Duration = Duration::from_secs(30 * 60);

/// 引擎的刷新寿命：建出满这么久就不再借出、也不再收回（验收定：10 分钟）。见模块文档。
pub(crate) const REFRESH_AGE: Duration = Duration::from_secs(10 * 60);

/// 后台线程检查的间隔。
pub(crate) const REAP_INTERVAL: Duration = Duration::from_secs(5);

/// 普通的只读调用同一时刻至多几条（BUG14-D2）。
///
/// 取 1，在后端排队：BUG-14 实测（发布版），池里同时借出 3 个时，每条只读调用从 0.18 秒拖到 0.7–0.9 秒，
/// 6 条同时发 2.1–2.3 秒，比一条接一条（1.1–1.4 秒）还慢。争用在核心里：每条命令都重开一次项目会话
/// （解 `project.key`、`Db::open` 开项目库的写连接与读连接、核对迁移与长操作），几条同时开、同时查就互相等，
/// 可能是库锁，也可能是 SQLCipher 内存保护（`cipher_memory_security`，D35）的全进程锁。排队之后总用时等于串行。
/// 核心改成读命令能真正并行之后（如复用项目会话），把这里调回大于 1，并重新实测。
pub(crate) const MAX_LEASES: usize = 1;

/// 高优先读取另有的位子数（BUG14-D3）。只排队不够：概览页定时发的 `extract status` 单条要 1.6–1.9 秒，回资料页的名单
/// 排在队首也要等它做完（实测 1.6–2.0 秒，门槛是 1 秒）。让高优先的读取和那一条普通读取并排跑，两条同时跑的争用
/// 远小于等一条慢读取做完（实测名单 0.30 秒）。高优先的读取彼此仍一条接一条。
pub(crate) const URGENT_LEASES: usize = 1;

/// 取当前时刻：界面用系统时钟，测试用可拨动的时钟。
type Clock = Box<dyn Fn() -> Instant + Send + Sync>;

/// 一次借用是谁发起的。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Origin {
    /// 用户发起：闲置计时从这里重新开始。
    User,
    /// 界面定时的查询或后台推进：不让闲置计时重新开始。
    Background,
}

/// 引擎池。`T` 在界面里是 [`clairmap_core::Engine`]，测试里可以是别的东西。
pub(crate) struct ReadPool<T> {
    state: Mutex<State<T>>,
    freed: Condvar,
    max_leases: usize,
    idle_release: Duration,
    refresh_age: Duration,
    clock: Clock,
}

/// 池里的一个空闲引擎与它建出的时刻。
struct Idle<T> {
    item: T,
    born: Instant,
}

struct State<T> {
    /// 空闲的引擎（后还的在后面，借时先取后还的）。
    idle: Vec<Idle<T>>,
    /// 借出去还没还的个数：普通的、高优先的。
    leased: usize,
    leased_urgent: usize,
    /// 最后一次用户发起的调用的时刻；还没有过时为 `None`（这时不留引擎）。
    last_user: Option<Instant>,
    /// 每次作废加一；借出时记下，还回来时不一致就释放，不进池。
    generation: u64,
    /// 窗口关了：之后借出的用完直接释放，不再进池。
    closed: bool,
    /// 排队中的调用：高优先的一队、普通的一队，各按到达先后。元素是排队号。
    urgent: VecDeque<u64>,
    normal: VecDeque<u64>,
    /// 下一个排队号。
    next_ticket: u64,
}

impl<T> Default for ReadPool<T> {
    fn default() -> Self {
        Self::new(MAX_LEASES, IDLE_RELEASE, REFRESH_AGE)
    }
}

impl<T> ReadPool<T> {
    pub(crate) fn new(max_leases: usize, idle_release: Duration, refresh_age: Duration) -> Self {
        Self::with_clock(
            max_leases,
            idle_release,
            refresh_age,
            Box::new(Instant::now),
        )
    }

    fn with_clock(
        max_leases: usize,
        idle_release: Duration,
        refresh_age: Duration,
        clock: Clock,
    ) -> Self {
        Self {
            state: Mutex::new(State {
                idle: Vec::new(),
                leased: 0,
                leased_urgent: 0,
                last_user: None,
                generation: 0,
                closed: false,
                urgent: VecDeque::new(),
                normal: VecDeque::new(),
                next_ticket: 0,
            }),
            freed: Condvar::new(),
            max_leases: max_leases.max(1),
            idle_release,
            refresh_age,
            clock,
        }
    }

    /// 有一次用户发起的调用（不经池的写命令、带口令的命令也算）：闲置计时从现在重新开始。
    pub(crate) fn touch(&self) {
        let now = (self.clock)();
        self.lock().last_user = Some(now);
    }

    /// 借一个引擎：池里有就用它，没有就用 `make` 新建。没轮到就排队，等别的调用还回来。
    /// `urgent` 为真时排在所有普通的前面（高优先的之间仍按到达先后），并且不等正在跑的普通调用（见 [`URGENT_LEASES`]）。
    /// `origin` 是 [`Origin::User`] 时闲置计时重新开始。
    /// `make` 在锁外调用（新建引擎不挡别的调用还引擎）；它 panic 时名额照样退回。
    pub(crate) fn lease(
        &self,
        urgent: bool,
        origin: Origin,
        make: impl FnOnce() -> T,
    ) -> Lease<'_, T> {
        let mut state = self.lock();
        let ticket = state.next_ticket;
        state.next_ticket = state.next_ticket.wrapping_add(1);
        if urgent {
            state.urgent.push_back(ticket);
        } else {
            state.normal.push_back(ticket);
        }
        loop {
            let ready = if urgent {
                state.urgent.front() == Some(&ticket) && state.leased_urgent < URGENT_LEASES
            } else {
                state.urgent.is_empty()
                    && state.leased_urgent == 0
                    && state.normal.front() == Some(&ticket)
                    && state.leased < self.max_leases
            };
            if ready {
                break;
            }
            state = self
                .freed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
        if urgent {
            state.urgent.pop_front();
            state.leased_urgent += 1;
        } else {
            state.normal.pop_front();
            state.leased += 1;
        }
        let now = (self.clock)();
        // 先按到这次调用为止的状态摘掉到期的，再记这次用户调用：顺序反了的话，回收线程没跑时闲置过期的引擎会被借出去。
        let expired = self.take_expired(&mut state, now);
        if origin == Origin::User {
            state.last_user = Some(now);
        }
        let reused = state.idle.pop();
        // 先建好守卫：从这里起不管发生什么（包括下面新建引擎时 panic），名额都会退回。
        let mut lease = Lease {
            pool: self,
            item: None,
            born: now,
            generation: state.generation,
            urgent,
        };
        drop(state);
        // 队首换了人：叫醒其余排队的，看是不是轮到自己。
        self.freed.notify_all();
        drop(expired);
        match reused {
            Some(idle) => {
                lease.item = Some(idle.item);
                lease.born = idle.born;
            }
            None => lease.item = Some(make()),
        }
        lease
    }

    /// 整池作废：空闲的当场释放；借在外面的还回来时释放。会写的调用、带口令的命令前后调用。
    pub(crate) fn invalidate(&self) {
        let released = {
            let mut state = self.lock();
            state.generation = state.generation.wrapping_add(1);
            std::mem::take(&mut state.idle)
        };
        // 在锁外释放：引擎释放时核心要关库、清零，不挡别的调用。
        drop(released);
    }

    /// 窗口关了：整池作废，之后借出的引擎用完直接释放、不再进池。
    pub(crate) fn close(&self) {
        self.lock().closed = true;
        self.invalidate();
    }

    /// 闲置满了就整池释放。后台线程每隔 [`REAP_INTERVAL`] 调一次，借出、归还时也顺带判断。
    pub(crate) fn reap(&self) {
        let now = (self.clock)();
        let released = {
            let mut state = self.lock();
            self.take_expired(&mut state, now)
        };
        drop(released);
    }

    /// 闲置到期（或还没有过用户调用）：现在不该留引擎。
    fn idle_expired(&self, state: &State<T>, now: Instant) -> bool {
        state
            .last_user
            .is_none_or(|last| now.saturating_duration_since(last) >= self.idle_release)
    }

    /// 到了刷新寿命。
    fn too_old(&self, born: Instant, now: Instant) -> bool {
        now.saturating_duration_since(born) >= self.refresh_age
    }

    /// 摘出现在不该留的引擎：闲置到期时全部，否则只摘到了刷新寿命的（由调用方在锁外释放）。
    fn take_expired(&self, state: &mut State<T>, now: Instant) -> Vec<Idle<T>> {
        if self.idle_expired(state, now) {
            return std::mem::take(&mut state.idle);
        }
        let (old, young): (Vec<_>, Vec<_>) = std::mem::take(&mut state.idle)
            .into_iter()
            .partition(|idle| self.too_old(idle.born, now));
        state.idle = young;
        old
    }

    /// 排队中的调用个数（测试用）。
    #[cfg(test)]
    pub(crate) fn waiting(&self) -> usize {
        let state = self.lock();
        state.urgent.len() + state.normal.len()
    }

    /// 池里空闲的引擎个数（测试用）。
    #[cfg(test)]
    pub(crate) fn idle_count(&self) -> usize {
        self.lock().idle.len()
    }

    /// 还一个名额；`item` 为 `Some` 且可以留下时放回池里，否则释放。
    fn give_back(&self, item: Option<T>, born: Instant, generation: u64, urgent: bool, keep: bool) {
        let now = (self.clock)();
        let mut state = self.lock();
        if urgent {
            state.leased_urgent = state.leased_urgent.saturating_sub(1);
        } else {
            state.leased = state.leased.saturating_sub(1);
        }
        let expired = self.take_expired(&mut state, now);
        let fresh = !self.idle_expired(&state, now) && !self.too_old(born, now);
        let stale = match item {
            Some(item) if keep && fresh && !state.closed && generation == state.generation => {
                state.idle.push(Idle { item, born });
                None
            }
            other => other,
        };
        drop(state);
        self.freed.notify_all();
        // 在锁外释放。
        drop(expired);
        drop(stale);
    }

    fn lock(&self) -> MutexGuard<'_, State<T>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// 借出的引擎。离开作用域时还回池里；命令执行中 panic 时不还（引擎状态不明），直接释放。
pub(crate) struct Lease<'a, T> {
    pool: &'a ReadPool<T>,
    item: Option<T>,
    born: Instant,
    generation: u64,
    urgent: bool,
}

impl<T> std::ops::Deref for Lease<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.item.as_ref().expect("借出的引擎在还回之前一直在")
    }
}

impl<T> Drop for Lease<'_, T> {
    fn drop(&mut self) {
        self.pool.give_back(
            self.item.take(),
            self.born,
            self.generation,
            self.urgent,
            !std::thread::panicking(),
        );
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use super::{IDLE_RELEASE, Origin, REFRESH_AGE, ReadPool};

    const USER: Origin = Origin::User;
    const BACKGROUND: Origin = Origin::Background;

    /// 记下自己被释放过的测试用“引擎”。
    struct Probe {
        dropped: Arc<AtomicUsize>,
    }

    impl Drop for Probe {
        fn drop(&mut self) {
            self.dropped.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn probe(dropped: &Arc<AtomicUsize>) -> Probe {
        Probe {
            dropped: dropped.clone(),
        }
    }

    /// 可以拨动的时钟。
    #[derive(Clone)]
    struct FakeClock(Arc<Mutex<Instant>>);

    impl FakeClock {
        fn new() -> Self {
            Self(Arc::new(Mutex::new(Instant::now())))
        }

        fn advance(&self, by: Duration) {
            *self.0.lock().expect("时钟") += by;
        }

        /// 按界面的缺省时限（闲置 30 分钟、刷新 10 分钟）建一个用这只时钟的池。
        fn pool<T>(&self, max_leases: usize) -> ReadPool<T> {
            self.pool_with(max_leases, REFRESH_AGE)
        }

        /// 同上，刷新寿命另给（只测闲置时给一个很长的，免得刷新寿命先到）。
        fn pool_with<T>(&self, max_leases: usize, refresh_age: Duration) -> ReadPool<T> {
            let clock = self.clone();
            ReadPool::with_clock(
                max_leases,
                IDLE_RELEASE,
                refresh_age,
                Box::new(move || *clock.0.lock().expect("时钟")),
            )
        }
    }

    fn pool<T>(max_leases: usize) -> ReadPool<T> {
        ReadPool::new(max_leases, IDLE_RELEASE, REFRESH_AGE)
    }

    #[test]
    fn plt_001_pool_reuses_returned_engine() {
        let pool = pool(3);
        let made = AtomicUsize::new(0);
        let dropped = Arc::new(AtomicUsize::new(0));
        for _ in 0..5 {
            let _lease = pool.lease(false, USER, || {
                made.fetch_add(1, Ordering::SeqCst);
                probe(&dropped)
            });
        }
        assert_eq!(made.load(Ordering::SeqCst), 1, "依次借用只新建一个");
        assert_eq!(pool.idle_count(), 1);
    }

    #[test]
    fn sec_006_pool_released_after_30_minutes_of_background_polling_only() {
        // REQ: SEC-006
        // 负责人 2026-12-17 定：用户最后一次操作之后，界面每 2 秒查一次状态（后台调用），没有用户操作满 30 分钟，池被释放。
        let clock = FakeClock::new();
        let pool = clock.pool(1);
        let made = AtomicUsize::new(0);
        let dropped = Arc::new(AtomicUsize::new(0));
        let make = || {
            made.fetch_add(1, Ordering::SeqCst);
            probe(&dropped)
        };
        drop(pool.lease(false, USER, make));
        assert_eq!(pool.idle_count(), 1);
        let mut released_at = None;
        let mut elapsed = Duration::ZERO;
        while elapsed < Duration::from_secs(40 * 60) {
            clock.advance(Duration::from_secs(2));
            elapsed += Duration::from_secs(2);
            pool.reap();
            // 一次 pipeline status
            drop(pool.lease(false, BACKGROUND, make));
            // 满 10 分钟的刷新寿命会换引擎，但池不空；池第一次空下来的时刻才是闲置释放
            if released_at.is_none() && pool.idle_count() == 0 {
                released_at = Some(elapsed);
            }
        }
        assert_eq!(
            released_at,
            Some(IDLE_RELEASE),
            "后台轮询不算在用，满 30 分钟池空"
        );
        assert_eq!(pool.idle_count(), 0, "闲置之后后台调用用完不进池");
        assert_eq!(
            dropped.load(Ordering::SeqCst),
            made.load(Ordering::SeqCst),
            "建出的引擎全都释放了（核心在释放时清零）"
        );
        // 闲置之后的每次后台调用都新建、用完就丢
        let before = made.load(Ordering::SeqCst);
        drop(pool.lease(false, BACKGROUND, make));
        assert_eq!(made.load(Ordering::SeqCst), before + 1);
        assert_eq!(pool.idle_count(), 0);
        // 用户再操作，计时重新开始，引擎照常进池
        drop(pool.lease(false, USER, make));
        assert_eq!(pool.idle_count(), 1);
    }

    #[test]
    fn sec_006_user_call_restarts_the_idle_timer() {
        // REQ: SEC-006
        let clock = FakeClock::new();
        let pool = clock.pool_with(1, Duration::from_secs(24 * 3600));
        let dropped = Arc::new(AtomicUsize::new(0));
        drop(pool.lease(false, USER, || probe(&dropped)));
        clock.advance(Duration::from_secs(29 * 60));
        pool.reap();
        assert_eq!(pool.idle_count(), 1, "不到 30 分钟不释放");
        // 用户在第 29 分钟又操作了一次（不经池的写命令也算）
        pool.touch();
        clock.advance(Duration::from_secs(29 * 60));
        pool.reap();
        assert_eq!(pool.idle_count(), 1, "从最后一次用户操作重新算");
        clock.advance(Duration::from_secs(60));
        pool.reap();
        assert_eq!(pool.idle_count(), 0, "最后一次用户操作满 30 分钟释放");
        assert_eq!(dropped.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn sec_006_idle_expired_engine_is_not_lent_to_the_returning_user() {
        // REQ: SEC-006
        // 独立评审复核第 1 条：回收线程没跑、也没有别的调用时，用户闲置 31 分钟后回来，借到的是新建的引擎，过期的那个已释放。
        let clock = FakeClock::new();
        let pool = clock.pool_with(1, Duration::from_secs(24 * 3600));
        let made = AtomicUsize::new(0);
        let dropped = Arc::new(AtomicUsize::new(0));
        let make = || {
            made.fetch_add(1, Ordering::SeqCst);
            probe(&dropped)
        };
        drop(pool.lease(false, USER, make));
        clock.advance(Duration::from_secs(31 * 60));
        let lease = pool.lease(false, USER, make);
        assert_eq!(made.load(Ordering::SeqCst), 2, "闲置过期的引擎没有借出去");
        assert_eq!(dropped.load(Ordering::SeqCst), 1, "过期的那个已释放");
        drop(lease);
        assert_eq!(pool.idle_count(), 1, "用户回来之后照常进池");
    }

    #[test]
    fn sec_006_background_calls_alone_keep_nothing() {
        // REQ: SEC-006
        // 从来没有用户调用时（刚开窗口、只有后台轮询），后台调用每次新建、用完就丢。
        let pool = pool(1);
        let dropped = Arc::new(AtomicUsize::new(0));
        drop(pool.lease(false, BACKGROUND, || probe(&dropped)));
        assert_eq!(pool.idle_count(), 0);
        assert_eq!(dropped.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn sec_006_pool_does_not_take_back_an_engine_after_idle_expired_while_leased() {
        // REQ: SEC-006
        // 借着的时候闲置满了（只有后台调用在跑）：还回来时不进池，当场释放。
        let clock = FakeClock::new();
        let pool = clock.pool(1);
        let dropped = Arc::new(AtomicUsize::new(0));
        drop(pool.lease(false, USER, || probe(&dropped)));
        let lease = pool.lease(false, BACKGROUND, || probe(&dropped));
        clock.advance(IDLE_RELEASE);
        drop(lease);
        assert_eq!(pool.idle_count(), 0, "闲置到期后还回来的引擎不进池");
        assert_eq!(dropped.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn sec_006_pool_refreshes_engines_at_refresh_age() {
        // REQ: SEC-006
        // 刷新寿命（验收定 10 分钟）：用户一直在用，引擎建出满 10 分钟就换一个新建的，别的进程改过的状态至多这么久就看得到。
        let clock = FakeClock::new();
        let pool = clock.pool(1);
        let made = AtomicUsize::new(0);
        let dropped = Arc::new(AtomicUsize::new(0));
        let make = || {
            made.fetch_add(1, Ordering::SeqCst);
            probe(&dropped)
        };
        drop(pool.lease(false, USER, make));
        clock.advance(REFRESH_AGE - Duration::from_secs(60));
        drop(pool.lease(false, USER, make));
        assert_eq!(made.load(Ordering::SeqCst), 1, "不到刷新寿命照常借同一个");
        clock.advance(Duration::from_secs(60));
        drop(pool.lease(false, USER, make));
        assert_eq!(made.load(Ordering::SeqCst), 2, "满刷新寿命后换新建的");
        assert_eq!(dropped.load(Ordering::SeqCst), 1, "旧的当场释放");
        assert_eq!(pool.idle_count(), 1);
        // 借着时到了刷新寿命：还回来不进池
        let lease = pool.lease(false, USER, make);
        clock.advance(REFRESH_AGE);
        drop(lease);
        assert_eq!(pool.idle_count(), 0);
        assert_eq!(dropped.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn sec_006_pool_invalidate_drops_idle_and_returning_engines() {
        // REQ: SEC-006
        let pool = pool(3);
        let dropped = Arc::new(AtomicUsize::new(0));
        drop(pool.lease(false, USER, || probe(&dropped)));
        let out = pool.lease(false, USER, || probe(&dropped));
        let other = pool.lease(false, USER, || probe(&dropped));
        pool.invalidate();
        assert_eq!(pool.idle_count(), 0);
        drop(out);
        drop(other);
        assert_eq!(pool.idle_count(), 0, "作废前借出的还回来也不进池");
        assert_eq!(dropped.load(Ordering::SeqCst), 2);
        // 作废之后借的照常进池
        drop(pool.lease(false, USER, || probe(&dropped)));
        assert_eq!(pool.idle_count(), 1);
    }

    #[test]
    fn sec_006_pool_close_keeps_nothing_afterwards() {
        // REQ: SEC-006
        // 关窗口：当场清空，之后才轮到的调用用完也不再进池。
        let pool = pool(1);
        let dropped = Arc::new(AtomicUsize::new(0));
        drop(pool.lease(false, USER, || probe(&dropped)));
        assert_eq!(pool.idle_count(), 1);
        pool.close();
        assert_eq!(pool.idle_count(), 0);
        drop(pool.lease(false, USER, || probe(&dropped)));
        assert_eq!(pool.idle_count(), 0, "关窗口之后借出的不再收回");
        assert_eq!(dropped.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn plt_001_pool_caps_concurrent_leases() {
        let pool = Arc::new(pool(2));
        let busy = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let dropped = Arc::new(AtomicUsize::new(0));
        let workers: Vec<_> = (0..6)
            .map(|_| {
                let (pool, busy, peak, dropped) =
                    (pool.clone(), busy.clone(), peak.clone(), dropped.clone());
                std::thread::spawn(move || {
                    let _lease = pool.lease(false, USER, || probe(&dropped));
                    let now = busy.fetch_add(1, Ordering::SeqCst) + 1;
                    peak.fetch_max(now, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(30));
                    busy.fetch_sub(1, Ordering::SeqCst);
                })
            })
            .collect();
        for worker in workers {
            worker.join().expect("线程");
        }
        assert!(peak.load(Ordering::SeqCst) <= 2, "同时借出不超过上限");
        assert!(pool.idle_count() <= 2);
    }

    #[test]
    fn plt_001_urgent_lease_overtakes_queued_ones_but_not_the_running_one() {
        // BUG-14：高优先的后到、先出；正在跑的那一条不被打断，高优先的和它并排跑。
        let pool = Arc::new(pool(1));
        let dropped = Arc::new(AtomicUsize::new(0));
        let order = Arc::new(Mutex::new(Vec::new()));
        let running = pool.lease(false, USER, || probe(&dropped));
        let spawn = |name: &'static str, urgent: bool| {
            let (pool, dropped, order) = (pool.clone(), dropped.clone(), order.clone());
            std::thread::spawn(move || {
                let _lease = pool.lease(urgent, USER, || probe(&dropped));
                order.lock().expect("顺序").push(name);
                std::thread::sleep(Duration::from_millis(20));
            })
        };
        let wait_queue = |n: usize| {
            while pool.waiting() < n {
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        let first = spawn("普通一", false);
        wait_queue(1);
        let second = spawn("普通二", false);
        wait_queue(2);
        let urgent = spawn("高优先", true);
        urgent.join().expect("线程");
        assert_eq!(
            *order.lock().expect("顺序"),
            ["高优先"],
            "高优先的不等正在跑的普通调用，排队的普通调用还在等"
        );
        assert_eq!(pool.waiting(), 2);
        drop(running);
        for handle in [first, second] {
            handle.join().expect("线程");
        }
        assert_eq!(*order.lock().expect("顺序"), ["高优先", "普通一", "普通二"]);
    }

    #[test]
    fn plt_001_urgent_leases_run_one_at_a_time_and_hold_back_normal_ones() {
        // 高优先的彼此一条接一条；高优先的在跑时普通的不开始。
        let pool = Arc::new(pool(1));
        let dropped = Arc::new(AtomicUsize::new(0));
        let order = Arc::new(Mutex::new(Vec::new()));
        let running = pool.lease(true, USER, || probe(&dropped));
        let spawn = |name: &'static str, urgent: bool| {
            let (pool, dropped, order) = (pool.clone(), dropped.clone(), order.clone());
            std::thread::spawn(move || {
                let _lease = pool.lease(urgent, USER, || probe(&dropped));
                order.lock().expect("顺序").push(name);
            })
        };
        let normal = spawn("普通", false);
        while pool.waiting() < 1 {
            std::thread::sleep(Duration::from_millis(2));
        }
        let urgent = spawn("高优先二", true);
        while pool.waiting() < 2 {
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(
            order.lock().expect("顺序").is_empty(),
            "高优先的在跑时谁也不开始"
        );
        drop(running);
        urgent.join().expect("线程");
        normal.join().expect("线程");
        assert_eq!(*order.lock().expect("顺序"), ["高优先二", "普通"]);
    }

    #[test]
    fn plt_001_pool_drops_engine_after_panic() {
        let pool = Arc::new(pool(2));
        let dropped = Arc::new(AtomicUsize::new(0));
        let (inner, counter) = (pool.clone(), dropped.clone());
        let result = std::thread::spawn(move || {
            let _lease = inner.lease(false, USER, || probe(&counter));
            panic!("命令执行中出错");
        })
        .join();
        assert!(result.is_err());
        assert_eq!(pool.idle_count(), 0, "panic 时引擎不还回池里");
        assert_eq!(dropped.load(Ordering::SeqCst), 1);
        // 借出计数也还回来了：还能借
        drop(pool.lease(false, USER, || probe(&dropped)));
        drop(pool.lease(false, USER, || probe(&dropped)));
        drop(pool.lease(false, USER, || probe(&dropped)));
    }

    #[test]
    fn plt_001_pool_returns_the_slot_when_make_panics() {
        // 独立评审建议 3：新建引擎时 panic，名额照样退回，后面的普通读取不会卡死。
        let pool = Arc::new(pool::<Probe>(1));
        let dropped = Arc::new(AtomicUsize::new(0));
        let inner = pool.clone();
        let result = std::thread::spawn(move || {
            let _lease = inner.lease(false, USER, || -> Probe { panic!("建引擎时出错") });
        })
        .join();
        assert!(result.is_err());
        let (inner, counter) = (pool.clone(), dropped.clone());
        let next = std::thread::spawn(move || {
            drop(inner.lease(false, USER, || probe(&counter)));
        });
        next.join().expect("名额退回了，下一条借得到");
        assert_eq!(pool.idle_count(), 1);
    }
}
