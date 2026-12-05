//! 时间文本：RFC 3339 UTC（毫秒精度）与备份文件名用的紧凑形式。只用标准库，不引入时间依赖。

use std::time::{SystemTime, UNIX_EPOCH};

/// 当前 Unix 毫秒。系统时间早于 1970 年时按 0 处理。
pub(crate) fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

/// 由 Unix 毫秒得到的日历时间（UTC）。
struct Civil {
    year: i64,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
    millis: u32,
}

/// 公历转换（Howard Hinnant 的 civil_from_days 算法），对 1970 年以后的所有时刻都精确。
fn civil_from_unix_ms(unix_ms: u64) -> Civil {
    let millis = (unix_ms % 1000) as u32;
    let total_seconds = unix_ms / 1000;
    let second_of_day = (total_seconds % 86_400) as u32;
    // 天数不超过 2^64 / 86_400_000，远小于 i64::MAX。
    let days = (total_seconds / 86_400) as i64;

    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_index + 2) / 5 + 1) as u32;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    } as u32;
    let year = year_of_era + era * 400 + i64::from(month <= 2);

    Civil {
        year,
        month,
        day,
        hour: second_of_day / 3600,
        minute: second_of_day % 3600 / 60,
        second: second_of_day % 60,
        millis,
    }
}

/// RFC 3339 UTC 文本，固定毫秒三位，如 `2026-11-29T08:00:00.000Z`。
pub(crate) fn rfc3339_utc_ms(unix_ms: u64) -> String {
    let c = civil_from_unix_ms(unix_ms);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        c.year, c.month, c.day, c.hour, c.minute, c.second, c.millis
    )
}

/// 紧凑形式 `YYYYMMDDTHHMMSSZ`，用于备份文件名（不含冒号，Windows 文件名可用）。
pub(crate) fn compact_utc(unix_ms: u64) -> String {
    let c = civil_from_unix_ms(unix_ms);
    format!(
        "{:04}{:02}{:02}T{:02}{:02}{:02}Z",
        c.year, c.month, c.day, c.hour, c.minute, c.second
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arc_009_rfc3339_matches_known_instants() {
        assert_eq!(rfc3339_utc_ms(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(rfc3339_utc_ms(1), "1970-01-01T00:00:00.001Z");
        // 闰日
        assert_eq!(rfc3339_utc_ms(951_782_400_000), "2000-02-29T00:00:00.000Z");
        // 1,800,000,000 秒
        assert_eq!(
            rfc3339_utc_ms(1_800_000_000_123),
            "2027-01-15T08:00:00.123Z"
        );
        // 世纪年不是闰年
        assert_eq!(
            rfc3339_utc_ms(4_102_444_800_000),
            "2100-01-01T00:00:00.000Z"
        );
        assert_eq!(
            rfc3339_utc_ms(4_107_542_400_000 - 1),
            "2100-02-28T23:59:59.999Z"
        );
        // 年末
        assert_eq!(
            rfc3339_utc_ms(1_767_225_599_999),
            "2025-12-31T23:59:59.999Z"
        );
    }

    #[test]
    fn arc_009_rfc3339_text_sorts_like_time() {
        let mut previous = rfc3339_utc_ms(0);
        for step in 1..2000u64 {
            let current = rfc3339_utc_ms(step * 86_399_999);
            assert!(previous < current, "{previous} 应早于 {current}");
            previous = current;
        }
    }

    #[test]
    fn arc_009_compact_form_has_no_separators() {
        assert_eq!(compact_utc(1_800_000_000_123), "20270115T080000Z");
        assert!(now_unix_ms() > 1_577_836_800_000, "系统时间应晚于 2020 年");
    }
}
