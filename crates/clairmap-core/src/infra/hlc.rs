//! 混合逻辑时钟（HLC，sync.md 第 3 节、ADR-0027 第 2、3 条）。M1 基础切片实现。
//!
//! - 存储编码：非负 `i64`，`(wall_ms << 16) | counter`（打包与范围校验在 `clairmap_contracts::common::Hlc`）；
//!   打包值的数值顺序与 `Hlc` 的顺序一致，所以数据库里直接按整数比较即可。
//! - 每个写事务取一个 HLC，事务内所有行共用。每个库的 `sys_hlc_state` 持久化已发出的最大值：
//!   写事务开始时 [`HlcClock::load_persisted`] 并入内存时钟，[`HlcClock::tick`] 取得本事务的值，提交时把它写回
//!   （`infra/db/engine.rs`），使系统时钟回拨、进程重启、多进程写同一个库时仍然单调。
//! - 比较键为 (HLC, 客户端 ID)：见 [`Stamp`]，LWW 裁决使用它。
//! - 时钟来源可注入（[`WallClock`]），测试用它模拟回拨与冻结。
//!
//! 没有非测试调用方的几项（`receive`、`TooFarAhead`、`Stamp`、`max_issued*`）逐项放行，原因与预计接入的切片写在各项旁：
//! 同步（M4）才会收到对端时间戳，写事务取时只用 `load_persisted` 与 `tick`。

use std::fmt;
use std::time::{SystemTime, UNIX_EPOCH};

use clairmap_contracts::common::{Hlc, HlcRangeError};

/// 对端时间戳超前本机时钟超过此值（1 天）即拒收（sync.md 第 3 节）。恰好等于此值仍接受。
pub(crate) const MAX_DRIFT_MS: u64 = 24 * 60 * 60 * 1000;

/// HLC 操作失败的原因。不携带任何用户数据，可以安全地进入错误信息与日志。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HlcError {
    /// 数值超出打包范围：对端时间戳或库里读出的值不合法。
    OutOfRange(HlcRangeError),
    /// 对端时间戳超前本机时钟太多（异常，拒收并告警）。
    // 只由 `receive` 构造：同步（M4）接入 `receive` 前没有非测试调用方
    #[cfg_attr(not(test), allow(dead_code))]
    TooFarAhead {
        /// 对端 wall_ms 超出本机当前时钟的毫秒数。
        ahead_ms: u64,
    },
    /// 已发出的最大值到达编码上限，无法再向前取新值。
    Exhausted,
}

impl fmt::Display for HlcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutOfRange(err) => write!(f, "HLC 超出范围：{err}"),
            Self::TooFarAhead { ahead_ms } => write!(
                f,
                "对端 HLC 超前本机时钟 {ahead_ms} 毫秒，超过允许的 {MAX_DRIFT_MS} 毫秒"
            ),
            Self::Exhausted => f.write_str("HLC 已到编码上限，无法继续递增"),
        }
    }
}

impl std::error::Error for HlcError {}

impl From<HlcRangeError> for HlcError {
    fn from(err: HlcRangeError) -> Self {
        Self::OutOfRange(err)
    }
}

/// 物理时钟来源：返回 Unix 毫秒。
///
/// 任何 `Fn() -> u64 + Send` 闭包都是合法来源，测试用它注入可回拨、可冻结的时间。
pub(crate) trait WallClock: Send {
    /// 当前 Unix 毫秒时间。
    fn now_ms(&self) -> u64;
}

/// 系统时钟。系统时间早于 1970 年时返回 0（HLC 仍由已发出的最大值保证单调）。
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct SystemWallClock;

impl WallClock for SystemWallClock {
    fn now_ms(&self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| {
                u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
            })
    }
}

impl<F: Fn() -> u64 + Send> WallClock for F {
    fn now_ms(&self) -> u64 {
        self()
    }
}

/// 一个库（或一个进程内的一条写通道）的 HLC 时钟。
///
/// 不变量：内部状态始终在可打包范围内，因此所有返回的 `Hlc` 都能 `pack()`。
pub(crate) struct HlcClock {
    /// 已发出（或已从持久化值、对端并入）的最大值。`Hlc { 0, 0 }` 表示尚无。
    last: Hlc,
    wall: Box<dyn WallClock>,
}

impl HlcClock {
    /// 用指定的物理时钟创建，初始没有已发出的值。
    pub(crate) fn new(wall: impl WallClock + 'static) -> Self {
        Self {
            last: Hlc {
                wall_ms: 0,
                counter: 0,
            },
            wall: Box::new(wall),
        }
    }

    /// 用系统时钟创建。
    pub(crate) fn system() -> Self {
        Self::new(SystemWallClock)
    }

    /// 并入库里持久化的已发出最大值（`sys_hlc_state`）。
    ///
    /// 写事务开始时调用，只会抬高、不会降低内存里的最大值，所以重复调用或别的进程已写入更大值都是安全的。
    /// 库里的值非法（负数）时返回错误，状态保持不变。
    pub(crate) fn load_persisted(&mut self, packed: i64) -> Result<(), HlcError> {
        let persisted = Hlc::unpack(packed)?;
        self.last = self.last.max(persisted);
        Ok(())
    }

    /// 当前已发出的最大值；尚未取过值也未载入过持久化值时为 `Hlc { wall_ms: 0, counter: 0 }`。
    // 只有测试使用：写事务提交时写回 `sys_hlc_state` 的是 `tick` 返回的值（infra/db/engine.rs），不经这里；留给同步（M4）与诊断
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn max_issued(&self) -> Hlc {
        self.last
    }

    /// 当前已发出的最大值的打包形式，提交写事务时写回 `sys_hlc_state`。
    // 只有测试使用（同 `max_issued`）
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn max_issued_packed(&self) -> Result<i64, HlcError> {
        Ok(self.last.pack()?)
    }

    /// 本地事件取时：`wall = max(上次.wall, 当前时钟)`；`wall` 与上次相同则 `counter + 1`，否则 `counter = 0`。
    ///
    /// 同一毫秒内计数用尽（65535）时向前借一毫秒、计数归零，不回绕。
    /// 只有已发出的最大值已到编码上限时才会失败，此时状态保持不变。
    pub(crate) fn tick(&mut self) -> Result<Hlc, HlcError> {
        let now = self.now();
        let next = if now > self.last.wall_ms {
            Hlc {
                wall_ms: now,
                counter: 0,
            }
        } else {
            successor(self.last)?
        };
        self.last = next;
        Ok(next)
    }

    /// 接收对端时间戳（标准 HLC 接收规则）并返回新的本地值。
    ///
    /// 先校验对端值在可打包范围内，再拒收超前本机时钟超过 [`MAX_DRIFT_MS`] 的值；任何失败都不改变状态。
    /// 之后 `wall = max(上次.wall, 对端.wall, 当前时钟)`，计数取与 `wall` 相同的那些来源中最大者加一
    /// （三者都更小则从 0 开始），计数用尽时向前借一毫秒。结果严格大于本地上次值与对端值。
    // 只有测试使用：同步（M4）收到对端记录时接入
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn receive(&mut self, remote: Hlc) -> Result<Hlc, HlcError> {
        remote.validate()?;
        let now = self.now();
        if remote.wall_ms > now.saturating_add(MAX_DRIFT_MS) {
            return Err(HlcError::TooFarAhead {
                ahead_ms: remote.wall_ms.saturating_sub(now),
            });
        }
        let wall = self.last.wall_ms.max(remote.wall_ms).max(now);
        let counter_base = match (wall == self.last.wall_ms, wall == remote.wall_ms) {
            (true, true) => Some(self.last.counter.max(remote.counter)),
            (true, false) => Some(self.last.counter),
            (false, true) => Some(remote.counter),
            (false, false) => None,
        };
        let next = match counter_base {
            None => Hlc {
                wall_ms: wall,
                counter: 0,
            },
            Some(counter) => successor(Hlc {
                wall_ms: wall,
                counter,
            })?,
        };
        self.last = next;
        Ok(next)
    }

    /// 当前物理时间，限制在可打包范围内。
    fn now(&self) -> u64 {
        self.wall.now_ms().min(Hlc::WALL_MS_MAX)
    }
}

/// 紧随 `from` 之后的下一个 HLC：计数加一；计数用尽则向前借一毫秒、计数归零。
fn successor(from: Hlc) -> Result<Hlc, HlcError> {
    if from.counter < Hlc::COUNTER_MAX {
        Ok(Hlc {
            wall_ms: from.wall_ms,
            counter: from.counter + 1,
        })
    } else if from.wall_ms < Hlc::WALL_MS_MAX {
        Ok(Hlc {
            wall_ms: from.wall_ms + 1,
            counter: 0,
        })
    } else {
        Err(HlcError::Exhausted)
    }
}

/// 完整的比较键：先比 HLC，再比客户端 ID（sync.md 第 3 节、ADR-0027 第 2 条）。
///
/// 字段顺序决定比较顺序，不要调换。客户端 ID 按 UTF-8 字节序比较，与 SQLite 的 BINARY 排序规则一致，
/// 所以内存里的 LWW 裁决与 SQL 里的行值比较 `(hlc, client_id) > (?, ?)` 结论相同。
// 只有测试使用：同步（M4）的 LWW 裁决接入
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Stamp<'a> {
    pub(crate) hlc: Hlc,
    pub(crate) client_id: &'a str,
}

impl<'a> Stamp<'a> {
    // 只有测试使用（同 `Stamp`）
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn new(hlc: Hlc, client_id: &'a str) -> Self {
        Self { hlc, client_id }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    const T0: u64 = 1_800_000_000_000;

    fn hlc(wall_ms: u64, counter: u32) -> Hlc {
        Hlc { wall_ms, counter }
    }

    fn packed(hlc: Hlc) -> i64 {
        hlc.pack().expect("测试值应在范围内")
    }

    /// 可由测试改写的时钟，返回时钟本身与控制柄。
    fn controllable(start: u64) -> (HlcClock, Arc<AtomicU64>) {
        let time = Arc::new(AtomicU64::new(start));
        let handle = Arc::clone(&time);
        (HlcClock::new(move || handle.load(Ordering::SeqCst)), time)
    }

    fn xorshift(state: &mut u64) -> u64 {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state
    }

    #[test]
    fn arc_009_packed_order_matches_hlc_order() {
        let mut state = 0x9E37_79B9_7F4A_7C15_u64;
        for _ in 0..20_000 {
            let a = hlc(
                xorshift(&mut state) & Hlc::WALL_MS_MAX,
                (xorshift(&mut state) & 0xFFFF) as u32,
            );
            let b = hlc(
                xorshift(&mut state) & Hlc::WALL_MS_MAX,
                (xorshift(&mut state) & 0xFFFF) as u32,
            );
            assert_eq!(a.cmp(&b), packed(a).cmp(&packed(b)));
            // 带客户端 ID 的比较键与"(打包值, 客户端 ID)"元组的顺序一致
            let sa = Stamp::new(a, "x");
            let sb = Stamp::new(b, "x");
            assert_eq!(sa.cmp(&sb), (packed(a), "x").cmp(&(packed(b), "x")));
        }
    }

    #[test]
    fn arc_009_tick_uses_clock_then_counts_within_the_same_millisecond() {
        let (mut clock, time) = controllable(T0);
        assert_eq!(clock.max_issued(), hlc(0, 0), "尚未取值");
        assert_eq!(clock.tick(), Ok(hlc(T0, 0)));
        assert_eq!(clock.tick(), Ok(hlc(T0, 1)));
        assert_eq!(clock.tick(), Ok(hlc(T0, 2)));
        time.store(T0 + 5, Ordering::SeqCst);
        assert_eq!(clock.tick(), Ok(hlc(T0 + 5, 0)), "时钟前进后计数归零");
        assert_eq!(clock.max_issued(), hlc(T0 + 5, 0));
    }

    #[test]
    fn arc_009_tick_never_returns_the_empty_value() {
        // 时钟读数为 0（如系统时间早于 1970）时，仍不会取出代表"尚无"的 (0, 0)。
        let mut clock = HlcClock::new(|| 0);
        assert_eq!(clock.tick(), Ok(hlc(0, 1)));
    }

    #[test]
    fn arc_009_tick_is_monotonic_across_clock_regression() {
        let (mut clock, time) = controllable(T0);
        let mut prev = clock.tick().unwrap();
        for i in 0..1000 {
            if i == 500 {
                time.fetch_sub(3_600_000, Ordering::SeqCst); // 系统时钟回拨 1 小时
            }
            let next = clock.tick().unwrap();
            assert!(next > prev, "第 {i} 次：{next:?} 应大于 {prev:?}");
            prev = next;
        }
        // 回拨期间沿用已发出的 wall，只增计数。
        assert_eq!(prev.wall_ms, T0, "回拨后 wall 不应后退");

        // 进程重启后（系统时钟仍是回拨后的值）按库里持久化的最大值恢复，仍然不回退。
        let persisted = clock.max_issued_packed().unwrap();
        let mut restarted = HlcClock::new(|| T0 - 3_600_000);
        restarted.load_persisted(persisted).unwrap();
        assert!(restarted.tick().unwrap() > prev);
    }

    #[test]
    fn arc_009_tick_counter_exhaustion_borrows_a_millisecond() {
        let mut clock = HlcClock::new(|| 5_000);
        clock
            .load_persisted(packed(hlc(5_000, Hlc::COUNTER_MAX)))
            .unwrap();
        assert_eq!(clock.tick(), Ok(hlc(5_001, 0)));
        assert_eq!(clock.tick(), Ok(hlc(5_001, 1)), "借来的毫秒里继续计数");

        // 时钟冻结时连续取值超过 65536 个：每个都严格大于前一个，打包值逐个加一，没有回绕。
        let mut frozen = HlcClock::new(|| 5_000);
        let mut prev = packed(frozen.tick().unwrap());
        for _ in 0..70_000 {
            let next = packed(frozen.tick().unwrap());
            assert_eq!(next, prev + 1);
            prev = next;
        }
        let end = Hlc::unpack(prev).unwrap();
        // 起点 (5000, 0)，再取 70000 次：先走完 5000 的 65535 个计数，借位后落在 (5001, 4464)。
        assert_eq!(end, hlc(5_001, 70_000 - 65_536));
    }

    #[test]
    fn arc_009_tick_at_encoding_limit_fails_without_changing_state() {
        let max = hlc(Hlc::WALL_MS_MAX, Hlc::COUNTER_MAX);
        let mut clock = HlcClock::new(|| u64::MAX); // 读数越界时被限制到上限
        clock.load_persisted(packed(max)).unwrap();
        assert_eq!(clock.tick(), Err(HlcError::Exhausted));
        assert_eq!(clock.max_issued(), max);
        assert_eq!(clock.max_issued_packed(), Ok(i64::MAX));

        // 时钟读数越界但尚有余量时，取出的值仍然可以打包。
        let mut clock = HlcClock::new(|| u64::MAX);
        let issued = clock.tick().unwrap();
        assert_eq!(issued, hlc(Hlc::WALL_MS_MAX, 0));
        assert!(issued.pack().is_ok());
    }

    #[test]
    fn arc_009_load_persisted_only_raises_and_validates() {
        let mut clock = HlcClock::new(|| 100);
        assert_eq!(clock.max_issued_packed(), Ok(0), "没有已发出的值时为 0");

        clock.load_persisted(packed(hlc(900, 4))).unwrap();
        assert_eq!(clock.max_issued(), hlc(900, 4));
        // 较小的持久化值不会拉低内存里的最大值
        clock.load_persisted(packed(hlc(900, 2))).unwrap();
        clock.load_persisted(packed(hlc(10, 0))).unwrap();
        assert_eq!(clock.max_issued(), hlc(900, 4));
        // 较大的值会抬高（别的进程已写入更大的值）
        clock.load_persisted(packed(hlc(901, 0))).unwrap();
        assert_eq!(clock.max_issued(), hlc(901, 0));

        // 非法值被拒绝，状态不变
        assert_eq!(
            clock.load_persisted(-1),
            Err(HlcError::OutOfRange(HlcRangeError::NegativePacked))
        );
        assert_eq!(clock.max_issued(), hlc(901, 0));

        // 写回再载入得到同一个值
        let written = clock.max_issued_packed().unwrap();
        let mut other = HlcClock::new(|| 0);
        other.load_persisted(written).unwrap();
        assert_eq!(other.max_issued(), clock.max_issued());
    }

    #[test]
    fn arc_009_receive_follows_the_standard_rule() {
        let (mut clock, time) = controllable(1_000);
        clock.load_persisted(packed(hlc(1_000, 3))).unwrap();
        // 本地、对端、时钟三者 wall 相同：取较大 counter + 1
        assert_eq!(clock.receive(hlc(1_000, 9)), Ok(hlc(1_000, 10)));
        // 对端更新：wall 取对端，counter = 对端 + 1
        assert_eq!(clock.receive(hlc(1_500, 2)), Ok(hlc(1_500, 3)));
        // 对端更旧：沿用本地 wall，counter + 1
        assert_eq!(clock.receive(hlc(10, 0)), Ok(hlc(1_500, 4)));
        // 本地与对端 wall 相同而时钟更小：同样取较大 counter + 1
        assert_eq!(clock.receive(hlc(1_500, 7)), Ok(hlc(1_500, 8)));
        // 物理时钟走到最前：wall 取时钟，counter 归零
        time.store(2_000, Ordering::SeqCst);
        assert_eq!(clock.receive(hlc(1_600, 5)), Ok(hlc(2_000, 0)));
        // 物理时钟与本地 wall 相同、对端更旧：counter + 1
        assert_eq!(clock.receive(hlc(5, 5)), Ok(hlc(2_000, 1)));
        // 物理时钟与对端 wall 相同、本地更旧：counter = 对端 + 1
        let (mut fresh, _) = controllable(3_000);
        assert_eq!(fresh.receive(hlc(3_000, 11)), Ok(hlc(3_000, 12)));
    }

    #[test]
    fn arc_009_receive_result_exceeds_local_and_remote() {
        let mut state = 0xDEAD_BEEF_CAFE_F00D_u64;
        for _ in 0..20_000 {
            let now = xorshift(&mut state) % 1_000_000;
            let mut clock = HlcClock::new(move || now);
            let local = hlc(
                xorshift(&mut state) % 1_000_000,
                (xorshift(&mut state) % 70_000).min(u64::from(Hlc::COUNTER_MAX)) as u32,
            );
            let remote = hlc(
                xorshift(&mut state) % 1_000_000,
                (xorshift(&mut state) % 70_000).min(u64::from(Hlc::COUNTER_MAX)) as u32,
            );
            clock.load_persisted(packed(local)).unwrap();
            let merged = clock.receive(remote).unwrap();
            assert!(merged > local, "{merged:?} 应大于本地 {local:?}");
            assert!(merged > remote, "{merged:?} 应大于对端 {remote:?}");
            assert!(merged.pack().is_ok());
            assert_eq!(clock.max_issued(), merged);
        }
    }

    #[test]
    fn arc_009_tick_matches_the_packed_arithmetic_model() {
        // 打包值上的等价写法：next = max(last + 1, now << 16)。
        let mut state = 0x1234_5678_9ABC_DEF0_u64;
        for _ in 0..20_000 {
            let now = xorshift(&mut state) % 10_000;
            let last = hlc(
                xorshift(&mut state) % 10_000,
                (xorshift(&mut state) & 0xFFFF) as u32,
            );
            let mut clock = HlcClock::new(move || now);
            clock.load_persisted(packed(last)).unwrap();
            let expected = (packed(last) + 1).max(packed(hlc(now, 0)));
            assert_eq!(packed(clock.tick().unwrap()), expected);
        }
    }

    #[test]
    fn arc_009_receive_counter_exhaustion_borrows_a_millisecond() {
        let mut clock = HlcClock::new(|| 1_000);
        clock
            .load_persisted(packed(hlc(1_000, Hlc::COUNTER_MAX)))
            .unwrap();
        assert_eq!(
            clock.receive(hlc(1_000, Hlc::COUNTER_MAX)),
            Ok(hlc(1_001, 0))
        );

        // 对端 counter 用尽、本地更旧：同样借一毫秒
        let mut other = HlcClock::new(|| 1_000);
        assert_eq!(
            other.receive(hlc(1_200, Hlc::COUNTER_MAX)),
            Ok(hlc(1_201, 0))
        );

        // 已在编码上限：失败且状态不变
        let max = hlc(Hlc::WALL_MS_MAX, Hlc::COUNTER_MAX);
        let mut full = HlcClock::new(|| Hlc::WALL_MS_MAX);
        full.load_persisted(packed(max)).unwrap();
        assert_eq!(full.receive(max), Err(HlcError::Exhausted));
        assert_eq!(full.max_issued(), max);
    }

    #[test]
    fn arc_009_receive_rejects_timestamps_far_in_the_future() {
        let mut clock = HlcClock::new(|| 1_000_000);
        clock.load_persisted(packed(hlc(1_000_000, 5))).unwrap();
        let before = clock.max_issued();

        let far = hlc(1_000_000 + MAX_DRIFT_MS + 1, 0);
        assert_eq!(
            clock.receive(far),
            Err(HlcError::TooFarAhead {
                ahead_ms: MAX_DRIFT_MS + 1
            })
        );
        assert_eq!(clock.max_issued(), before, "拒收后状态不变");
        assert!(clock.tick().unwrap() > before, "拒收后仍可正常取值");

        // 恰好超前一天：接受
        let mut edge = HlcClock::new(|| 1_000_000);
        let at_limit = hlc(1_000_000 + MAX_DRIFT_MS, 0);
        assert_eq!(edge.receive(at_limit), Ok(hlc(at_limit.wall_ms, 1)));
    }

    #[test]
    fn arc_009_receive_drift_is_judged_against_the_physical_clock() {
        // 本机已发出的值远超物理时钟（例如被回拨）时，仍按物理时钟判定对端是否超前。
        let mut clock = HlcClock::new(|| 1_000);
        clock
            .load_persisted(packed(hlc(1_000 + 10 * MAX_DRIFT_MS, 0)))
            .unwrap();
        assert!(matches!(
            clock.receive(hlc(1_000 + MAX_DRIFT_MS + 1, 0)),
            Err(HlcError::TooFarAhead { .. })
        ));
        // 较旧的对端值仍被接受，结果跟随本地较大的 wall
        let merged = clock.receive(hlc(2_000, 0)).unwrap();
        assert_eq!(merged, hlc(1_000 + 10 * MAX_DRIFT_MS, 1));

        // 物理时钟读数接近 u64 上限时，判定不会溢出
        let mut huge = HlcClock::new(|| u64::MAX);
        assert!(huge.receive(hlc(1, 1)).is_ok());
    }

    #[test]
    fn arc_009_receive_rejects_out_of_range_remote_values() {
        let mut clock = HlcClock::new(|| 1_000);
        let before = clock.max_issued();

        assert_eq!(
            clock.receive(hlc(1, Hlc::COUNTER_MAX + 1)),
            Err(HlcError::OutOfRange(HlcRangeError::CounterTooLarge {
                counter: Hlc::COUNTER_MAX + 1
            }))
        );
        // wall 越界先按范围错误报告，而不是"超前"
        assert_eq!(
            clock.receive(hlc(Hlc::WALL_MS_MAX + 1, 0)),
            Err(HlcError::OutOfRange(HlcRangeError::WallMsTooLarge {
                wall_ms: Hlc::WALL_MS_MAX + 1
            }))
        );
        assert_eq!(clock.max_issued(), before);
    }

    #[test]
    fn arc_009_stamp_breaks_ties_by_client_id() {
        let same = hlc(7, 1);
        let a = Stamp::new(same, "0190aaaa-0000-7000-8000-000000000001");
        let b = Stamp::new(same, "0190aaaa-0000-7000-8000-000000000002");
        assert!(a < b);
        assert_eq!(a, Stamp::new(same, "0190aaaa-0000-7000-8000-000000000001"));

        // HLC 优先于客户端 ID：较新的 HLC 即使客户端 ID 更小也胜出
        let newer_counter = Stamp::new(hlc(7, 2), "0");
        assert!(newer_counter > b);
        let newer_wall = Stamp::new(hlc(8, 0), "0");
        assert!(newer_wall > newer_counter);

        // 排序结果与 SQLite 行值比较 (hlc, client_id) 的字节序一致
        let mut stamps = [b, newer_wall, a, newer_counter];
        stamps.sort();
        assert_eq!(stamps, [a, b, newer_counter, newer_wall]);
    }

    #[test]
    fn arc_009_system_clock_is_plausible_and_monotonic() {
        let now = SystemWallClock.now_ms();
        // 2020-01-01 之后、编码上限之内
        assert!(now > 1_577_836_800_000, "系统时间应晚于 2020 年：{now}");
        assert!(now <= Hlc::WALL_MS_MAX);

        let mut clock = HlcClock::system();
        let mut prev = clock.tick().unwrap();
        for _ in 0..1000 {
            let next = clock.tick().unwrap();
            assert!(next > prev);
            prev = next;
        }
        assert!(prev.pack().is_ok());
    }

    #[test]
    fn arc_009_errors_are_readable_without_user_data() {
        let errors = [
            HlcError::OutOfRange(HlcRangeError::NegativePacked),
            HlcError::TooFarAhead { ahead_ms: 1 },
            HlcError::Exhausted,
        ];
        for err in errors {
            assert!(!err.to_string().is_empty());
        }
    }
}
