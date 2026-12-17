//! 只读调用的引擎池（BUG-14，BUG14-D1）：界面的只读调用不再每次新建引擎，从这里借一个用完还回来。
//!
//! 为什么要池：原来每次调用都新建一个 [`clairmap_core::Engine`]（ADR-0040 第 3 节第 8 条），每个引擎第一次用时都要重新
//! 读主密钥、打开全局库并做启动核对；打开一份资料时同时发出的五六条只读调用各做一遍，越并越慢。借来的引擎已经载入过这些，
//! 每条命令只做它自己的那部分（项目会话、项目锁与权限检查仍由核心按命令各自做，引擎上不留会话）。
//!
//! 池里放什么、活多久（验收对第 4 条的前提）：
//!
//! - 池里只有空闲的引擎本身。引擎持有的主密钥在核心的 `Secret32`（`Zeroizing`）里，全局库是开着
//!   `cipher_memory_security` 的 SQLCipher 连接（D35）；引擎释放时由核心按原来的方式清零、关库。池不另外复制、不另外保存任何密钥。
//! - 一个引擎同一时刻只借给一条调用（[`Lease`] 独占），所以核心的一次性提示不会串到别的调用里。
//! - 空闲超过 [`IDLE_RELEASE`] 没人借就释放（[`ReadPool::reap`]，由后台线程定时调）；切项目、关窗口当场清空；任何写命令、
//!   带口令的命令（换密钥、恢复密钥、删项目都是写命令或破坏性命令）开始与结束时整池作废（[`ReadPool::invalidate`]）。
//!   作废之后还借在外面的引擎，还回来时直接释放，不再进池。
//! - 普通的只读调用同一时刻至多 [`MAX_LEASES`] 条（现在是 1：在后端排队，一条接一条），按到达先后。
//! - 前端标成高优先的读取（预览、回资料页的名单、新页面的第一批读取）另有 [`URGENT_LEASES`] 个位子：排在所有普通读取前面，
//!   不等正在跑的普通读取做完，和它并排跑（不打断它）；高优先的在跑或在等时，普通的不开始。同一时刻至多两条在跑。
//!
//! 池本身不依赖 Tauri，所有平台都编译、都测试；界面（`app`）在只读、不带进度标记、不带输出流的调用上使用它。

use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// 空闲多久没人借就整池释放。取 45 秒：资料页、实体页之间来回切换（十几秒一次）还能借到热的引擎；
/// 用户走开一分钟以内主密钥就不再多留在内存里（验收给的范围是 30 到 60 秒）。
pub(crate) const IDLE_RELEASE: Duration = Duration::from_secs(45);

/// 后台线程检查空闲的间隔。
pub(crate) const REAP_INTERVAL: Duration = Duration::from_secs(5);

/// 同一时刻最多借出几个引擎（几条只读调用同时跑）。
///
/// 取 1，只读调用在后端排队：BUG-14 实测（发布版），池里同时借出 3 个时，每条只读调用从 0.18 秒拖到 0.7–0.9 秒，
/// 6 条同时发 2.1–2.3 秒，比一条接一条（1.1–1.4 秒）还慢。争用在核心里：每条命令都重开一次项目会话
/// （解 `project.key`、`Db::open` 开项目库的写连接与读连接、核对迁移与长操作），几条同时开、同时查就互相等，
/// 可能是库锁，也可能是 SQLCipher 内存保护（`cipher_memory_security`，D35）的全进程锁。排队之后总用时等于串行。
/// 核心改成读命令能真正并行之后（如复用项目会话），把这里调回大于 1，并重跑 `plt_001_concurrent_reads_*` 的测试与实测。
pub(crate) const MAX_LEASES: usize = 1;

/// 高优先读取另有的位子数（BUG14-D3）。只排队不够：概览页定时发的 `extract status` 单条要 1.6–1.9 秒，回资料页的名单
/// 排在队首也要等它做完（实测 1.6–2.0 秒，门槛是 1 秒）。让高优先的读取和那一条普通读取并排跑，两条同时跑的争用
/// 远小于等一条慢读取做完。高优先的读取彼此仍一条接一条。
pub(crate) const URGENT_LEASES: usize = 1;

/// 引擎池。`T` 在界面里是 [`clairmap_core::Engine`]，测试里可以是别的东西。
pub(crate) struct ReadPool<T> {
    state: Mutex<State<T>>,
    freed: Condvar,
    max_leases: usize,
    idle_release: Duration,
}

struct State<T> {
    /// 空闲的引擎与它上次还回来的时刻（后还的在后面，借时先取后还的）。
    idle: Vec<(T, Instant)>,
    /// 借出去还没还的个数：普通的、高优先的。
    leased: usize,
    leased_urgent: usize,
    /// 每次作废加一；借出时记下，还回来时不一致就释放，不进池。
    generation: u64,
    /// 排队中的调用：高优先的一队、普通的一队，各按到达先后。元素是排队号。
    urgent: VecDeque<u64>,
    normal: VecDeque<u64>,
    /// 下一个排队号。
    next_ticket: u64,
}

impl<T> Default for ReadPool<T> {
    fn default() -> Self {
        Self::new(MAX_LEASES, IDLE_RELEASE)
    }
}

impl<T> ReadPool<T> {
    pub(crate) fn new(max_leases: usize, idle_release: Duration) -> Self {
        Self {
            state: Mutex::new(State {
                idle: Vec::new(),
                leased: 0,
                leased_urgent: 0,
                generation: 0,
                urgent: VecDeque::new(),
                normal: VecDeque::new(),
                next_ticket: 0,
            }),
            freed: Condvar::new(),
            max_leases: max_leases.max(1),
            idle_release,
        }
    }

    /// 借一个引擎：有空闲的就用它，没有就用 `make` 新建。没轮到就排队，等别的调用还回来。
    /// `urgent` 为真时排在所有普通的前面（高优先的之间仍按到达先后），并且不等正在跑的普通调用（见 [`URGENT_LEASES`]）。
    /// `make` 在锁外调用（新建引擎不挡别的调用还引擎）。
    pub(crate) fn lease(&self, urgent: bool, make: impl FnOnce() -> T) -> Lease<'_, T> {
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
        let generation = state.generation;
        let reused = state.idle.pop().map(|(item, _)| item);
        drop(state);
        // 队首换了人：叫醒其余排队的，看是不是轮到自己（上限大于 1 时还能接着借）。
        self.freed.notify_all();
        let item = reused.unwrap_or_else(make);
        Lease {
            pool: self,
            item: Some(item),
            generation,
            urgent,
        }
    }

    /// 整池作废：空闲的当场释放；借在外面的还回来时释放。写命令、带口令的命令前后，切项目、关窗口时调用。
    pub(crate) fn invalidate(&self) {
        let released = {
            let mut state = self.lock();
            state.generation = state.generation.wrapping_add(1);
            std::mem::take(&mut state.idle)
        };
        // 在锁外释放：引擎释放时核心要关库、清零，不挡别的调用。
        drop(released);
    }

    /// 释放空闲超过时限的引擎。后台线程每隔 [`REAP_INTERVAL`] 调一次；`now` 由调用方给（测试用）。
    pub(crate) fn reap(&self, now: Instant) {
        let released: Vec<(T, Instant)> = {
            let mut state = self.lock();
            let limit = self.idle_release;
            let (old, fresh): (Vec<_>, Vec<_>) = std::mem::take(&mut state.idle)
                .into_iter()
                .partition(|(_, since)| now.saturating_duration_since(*since) >= limit);
            state.idle = fresh;
            old
        };
        drop(released);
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

    fn give_back(&self, item: T, generation: u64, urgent: bool, keep: bool) {
        let mut state = self.lock();
        if urgent {
            state.leased_urgent = state.leased_urgent.saturating_sub(1);
        } else {
            state.leased = state.leased.saturating_sub(1);
        }
        let released = if keep && generation == state.generation {
            state.idle.push((item, Instant::now()));
            None
        } else {
            Some(item)
        };
        drop(state);
        self.freed.notify_all();
        drop(released);
    }

    fn lock(&self) -> MutexGuard<'_, State<T>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// 借出的引擎。离开作用域时还回池里；命令执行中 panic 时不还（引擎状态不明），直接释放。
pub(crate) struct Lease<'a, T> {
    pool: &'a ReadPool<T>,
    item: Option<T>,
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
        if let Some(item) = self.item.take() {
            self.pool.give_back(
                item,
                self.generation,
                self.urgent,
                !std::thread::panicking(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use super::ReadPool;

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

    #[test]
    fn plt_001_pool_reuses_returned_engine() {
        let pool = ReadPool::new(3, Duration::from_secs(45));
        let made = AtomicUsize::new(0);
        let dropped = Arc::new(AtomicUsize::new(0));
        for _ in 0..5 {
            let _lease = pool.lease(false, || {
                made.fetch_add(1, Ordering::SeqCst);
                probe(&dropped)
            });
        }
        assert_eq!(made.load(Ordering::SeqCst), 1, "依次借用只新建一个");
        assert_eq!(pool.idle_count(), 1);
    }

    #[test]
    fn sec_006_pool_idle_release_drops_engines() {
        let pool = ReadPool::new(3, Duration::from_secs(45));
        let dropped = Arc::new(AtomicUsize::new(0));
        drop(pool.lease(false, || probe(&dropped)));
        pool.reap(Instant::now() + Duration::from_secs(10));
        assert_eq!(pool.idle_count(), 1, "空闲不到时限不释放");
        pool.reap(Instant::now() + Duration::from_secs(46));
        assert_eq!(pool.idle_count(), 0, "空闲过了时限整池释放");
        assert_eq!(
            dropped.load(Ordering::SeqCst),
            1,
            "引擎真的释放了（核心在释放时清零）"
        );
    }

    #[test]
    fn sec_006_pool_invalidate_drops_idle_and_returning_engines() {
        let pool = ReadPool::new(3, Duration::from_secs(45));
        let dropped = Arc::new(AtomicUsize::new(0));
        drop(pool.lease(false, || probe(&dropped)));
        let out = pool.lease(false, || probe(&dropped));
        let other = pool.lease(false, || probe(&dropped));
        pool.invalidate();
        assert_eq!(pool.idle_count(), 0);
        drop(out);
        drop(other);
        assert_eq!(pool.idle_count(), 0, "作废前借出的还回来也不进池");
        assert_eq!(dropped.load(Ordering::SeqCst), 2);
        // 作废之后借的照常进池
        drop(pool.lease(false, || probe(&dropped)));
        assert_eq!(pool.idle_count(), 1);
    }

    #[test]
    fn plt_001_pool_caps_concurrent_leases() {
        let pool = Arc::new(ReadPool::new(2, Duration::from_secs(45)));
        let busy = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let dropped = Arc::new(AtomicUsize::new(0));
        let workers: Vec<_> = (0..6)
            .map(|_| {
                let (pool, busy, peak, dropped) =
                    (pool.clone(), busy.clone(), peak.clone(), dropped.clone());
                std::thread::spawn(move || {
                    let _lease = pool.lease(false, || probe(&dropped));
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
        let pool = Arc::new(ReadPool::new(1, Duration::from_secs(45)));
        let dropped = Arc::new(AtomicUsize::new(0));
        let order = Arc::new(Mutex::new(Vec::new()));
        let running = pool.lease(false, || probe(&dropped));
        let spawn = |name: &'static str, urgent: bool| {
            let (pool, dropped, order) = (pool.clone(), dropped.clone(), order.clone());
            std::thread::spawn(move || {
                let _lease = pool.lease(urgent, || probe(&dropped));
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
        let pool = Arc::new(ReadPool::new(1, Duration::from_secs(45)));
        let dropped = Arc::new(AtomicUsize::new(0));
        let order = Arc::new(Mutex::new(Vec::new()));
        let running = pool.lease(true, || probe(&dropped));
        let spawn = |name: &'static str, urgent: bool| {
            let (pool, dropped, order) = (pool.clone(), dropped.clone(), order.clone());
            std::thread::spawn(move || {
                let _lease = pool.lease(urgent, || probe(&dropped));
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
        let pool = Arc::new(ReadPool::new(2, Duration::from_secs(45)));
        let dropped = Arc::new(AtomicUsize::new(0));
        let (inner, counter) = (pool.clone(), dropped.clone());
        let result = std::thread::spawn(move || {
            let _lease = inner.lease(false, || probe(&counter));
            panic!("命令执行中出错");
        })
        .join();
        assert!(result.is_err());
        assert_eq!(pool.idle_count(), 0, "panic 时引擎不还回池里");
        assert_eq!(dropped.load(Ordering::SeqCst), 1);
        // 借出计数也还回来了：还能借
        drop(pool.lease(false, || probe(&dropped)));
        drop(pool.lease(false, || probe(&dropped)));
        drop(pool.lease(false, || probe(&dropped)));
    }
}
