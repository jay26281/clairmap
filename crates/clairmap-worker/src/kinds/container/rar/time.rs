//! RAR 头部里记录的原始时间 → Unix 毫秒（ADR-0036 D65 第 4 点“时间原样显示”，用户 2026-12-04 定）。
//!
//! RAR4 记的是 DOS 本地时间、RAR5 记的是 Unix 秒或 Windows FILETIME，压缩包里没有时区。这里把原始值**当作 UTC**
//! 换算成 Unix 毫秒：按压缩包里记录的时间原样显示、不做时区换算，也不经过 libc 的本地时间函数——所以 Linux 上不读
//! `/etc/localtime`、Windows 上不查时区（沙箱里那是一次按路径的读取）。换算是纯整数算术（公历日期与天数的互转
//! 出自 Howard Hinnant 的 chrono 库文档，公有领域），不依赖系统时区，不 panic。

use super::ffi::{RawTime, TIME_DOS, TIME_UNIX, TIME_WIN};

/// 1601-01-01 到 1970-01-01 的 FILETIME 单位（100 纳秒）。
const FILETIME_UNIX_OFFSET: i128 = 116_444_736_000_000_000;

/// 头部记录了时间时给出 Unix 毫秒（可以是负数：1970 年之前）。
pub(super) fn unix_millis(time: &RawTime) -> Option<i64> {
    if time.defined == 0 {
        return None;
    }
    match time.kind {
        TIME_DOS => dos_millis(time.value, time.nanos),
        TIME_UNIX => unix_millis_from_seconds(time.value, time.nanos),
        TIME_WIN => filetime_millis(time.value),
        _ => None,
    }
}

/// DOS 日期时间（位域：秒 ÷2、分、时、日、月、年 −1980）加上记录里另加的纳秒。
fn dos_millis(value: u64, nanos: u32) -> Option<i64> {
    let value = i64::try_from(value).ok()?;
    let second = (value & 0x1f) * 2;
    let minute = (value >> 5) & 0x3f;
    let hour = (value >> 11) & 0x1f;
    let day = (value >> 16) & 0x1f;
    let month = (value >> 21) & 0x0f;
    let year = 1980 + (value >> 25);
    if day == 0 || month == 0 {
        return None; // 月或日为 0 是没记时间（1980 年之前 DOS 时间表示不了）
    }
    let days = days_from_civil(year, month, day);
    let seconds = days
        .checked_mul(86_400)?
        .checked_add(hour * 3600 + minute * 60 + second)?;
    seconds
        .checked_mul(1000)
        .and_then(|millis| millis.checked_add(i64::from(nanos / 1_000_000)))
}

/// Unix 秒（头部里是 32 位）加上纳秒。
fn unix_millis_from_seconds(seconds: u64, nanos: u32) -> Option<i64> {
    let seconds = i64::try_from(seconds).ok()?;
    seconds
        .checked_mul(1000)
        .and_then(|millis| millis.checked_add(i64::from(nanos / 1_000_000)))
}

/// Windows FILETIME（1601-01-01 起的 100 纳秒）。
fn filetime_millis(value: u64) -> Option<i64> {
    let millis = (i128::from(value) - FILETIME_UNIX_OFFSET) / 10_000;
    i64::try_from(millis).ok()
}

/// 公历日期到天数（自 1970-01-01）。月、日超出正常范围时按算术外推（与 C 侧 UnRAR 补丁里的同名函数一致）。
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400; // [0, 399]
    let month_index = (month + 9) % 12; // 3 月为 0……2 月为 11
    let day_of_year = (153 * month_index + 2) / 5 + day - 1; // [0, 365]
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year; // [0, 146096]
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests {
    use super::super::ffi::TIME_NONE;
    use super::*;

    fn raw(kind: u8, value: u64, nanos: u32, defined: u8) -> RawTime {
        RawTime {
            value,
            nanos,
            kind,
            defined,
            reserved: 0,
        }
    }

    // 期望值由 Python 的 datetime 按 UTC 独立算出（与这里的实现无关）。

    // REQ: ING-009（容器里记录的修改时间原样显示：DOS 时间、Unix 秒、FILETIME 都按 UTC 换算成毫秒，D65 第 4 点）
    #[test]
    fn ing_009_raw_times_convert_as_utc_to_unix_milliseconds() {
        // RAR4 的 DOS 时间（libarchive 样本 test.txt 的 2011-06-26 14:53:46）
        assert_eq!(
            unix_millis(&raw(TIME_DOS, 0x3eda_76b7, 0, 1)),
            Some(1_309_100_026_000)
        );
        assert_eq!(
            unix_millis(&raw(TIME_DOS, 0x5021_a665, 0, 1)),
            Some(1_577_911_870_000)
        );
        assert_eq!(
            unix_millis(&raw(TIME_DOS, 0x5a3e_0000, 0, 1)),
            Some(1_738_195_200_000)
        );
        // DOS 纪元 1980-01-01 00:00:00（年字段为 0）
        assert_eq!(
            unix_millis(&raw(TIME_DOS, 0x0021_0000, 0, 1)),
            Some(315_532_800_000)
        );
        // RAR4 的 EXTTIME：另加的 1 秒与 100 ns 增量记在纳秒里
        assert_eq!(
            unix_millis(&raw(TIME_DOS, 0x3eda_76b7, 1_000_000_000, 1)),
            Some(1_309_100_027_000)
        );
        // DOS 时间的秒只有偶数：UnRAR 把 EXTTIME 的余数（1 秒 + 100 ns 单位的 12345）折进纳秒，毫秒截断后是 .001
        assert_eq!(
            unix_millis(&raw(TIME_DOS, 0x3eda_76b7, 1_001_234_500, 1)),
            Some(1_309_100_027_001)
        );
        // RAR5 的 Unix 秒加纳秒
        assert_eq!(
            unix_millis(&raw(TIME_UNIX, 1_538_023_271, 278_813_210, 1)),
            Some(1_538_023_271_278)
        );
        // RAR5 的 Windows FILETIME（2024-03-22 17:59:09.178918）
        assert_eq!(
            unix_millis(&raw(TIME_WIN, 133_556_039_491_789_180, 0, 1)),
            Some(1_711_130_349_178)
        );
        // 没记时间、未知种类、月或日为 0 的 DOS 时间：没有
        assert_eq!(unix_millis(&raw(TIME_DOS, 0x3eda_76b7, 0, 0)), None);
        assert_eq!(unix_millis(&raw(TIME_NONE, 0, 0, 1)), None);
        assert_eq!(unix_millis(&raw(TIME_DOS, 0x0000_0000, 0, 1)), None);
        assert_eq!(unix_millis(&raw(TIME_DOS, 0x5200_2100, 0, 1)), None);
        // 1970 年之前的 FILETIME 是负数
        assert_eq!(
            unix_millis(&raw(TIME_WIN, 0, 0, 1)),
            Some(-11_644_473_600_000)
        );
        // 闰日
        assert_eq!(
            unix_millis(&raw(TIME_DOS, 0x585d_0000, 0, 1)),
            Some(1_709_164_800_000)
        );
    }

    // REQ: ING-009（换算是纯算术：年、月、日边界上的往返）
    #[test]
    fn ing_009_days_from_civil_matches_the_reference_dates() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(1970, 12, 31), 364);
        assert_eq!(days_from_civil(1972, 2, 29), 789);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        assert_eq!(days_from_civil(2107, 12, 31), 50_402);
    }
}
