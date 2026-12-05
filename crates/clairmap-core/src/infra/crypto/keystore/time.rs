//! 密钥文件里的时间戳：RFC 3339、UTC、毫秒精度，固定写成 `YYYY-MM-DDTHH:MM:SS.mmmZ`（24 个字符）。
//!
//! 工作区没有时间库依赖，这里自带格式化（Howard Hinnant 的 civil-from-days 算法）与形状校验。

use std::time::{SystemTime, UNIX_EPOCH};

/// 能格式化的最大毫秒数：9999-12-31T23:59:59.999Z。
const MAX_UNIX_MS: u64 = 253_402_300_799_999;

/// 当前时刻。系统时钟早于 1970 年时按 1970-01-01 处理。
pub(super) fn now_rfc3339_millis() -> String {
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0);
    format_rfc3339_millis(ms)
}

/// 指定 Unix 毫秒的时间戳文本；超过 9999 年的按 9999-12-31 处理。
pub(super) fn format_rfc3339_millis(unix_ms: u64) -> String {
    let ms = unix_ms.min(MAX_UNIX_MS);
    let days = i64::try_from(ms / 86_400_000).unwrap_or(0);
    let in_day = ms % 86_400_000;
    let (year, month, day) = civil_from_days(days);
    let hour = in_day / 3_600_000;
    let minute = in_day / 60_000 % 60;
    let second = in_day / 1000 % 60;
    let milli = in_day % 1000;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{milli:03}Z")
}

/// 自 1970-01-01 起的天数 → 公历（年，月，日）。
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month as u32, day as u32)
}

fn is_leap_year(year: u32) -> bool {
    match (year % 400, year % 100, year % 4) {
        (0, _, _) => true,
        (_, 0, _) => false,
        (_, _, 0) => true,
        _ => false,
    }
}

fn days_in_month(year: u32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// 文本是否为本模块写出的形状：`YYYY-MM-DDTHH:MM:SS.mmmZ`，且是一个真实存在的日期时间。
// 暂无非测试调用方：目前只有测试校验时间戳形状。
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn is_rfc3339_utc_millis(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() != 24 {
        return false;
    }
    let separators = [
        (4, b'-'),
        (7, b'-'),
        (10, b'T'),
        (13, b':'),
        (16, b':'),
        (19, b'.'),
        (23, b'Z'),
    ];
    if separators
        .iter()
        .any(|&(at, expected)| bytes[at] != expected)
    {
        return false;
    }
    let number = |from: usize, to: usize| -> Option<u32> {
        let digits = &bytes[from..to];
        if digits.iter().all(u8::is_ascii_digit) {
            digits
                .iter()
                .try_fold(0u32, |acc, digit| Some(acc * 10 + u32::from(digit - b'0')))
        } else {
            None
        }
    };
    let (Some(year), Some(month), Some(day), Some(hour), Some(minute), Some(second), Some(_milli)) = (
        number(0, 4),
        number(5, 7),
        number(8, 10),
        number(11, 13),
        number(14, 16),
        number(17, 19),
        number(20, 23),
    ) else {
        return false;
    };
    (1..=12).contains(&month)
        && (1..=days_in_month(year, month)).contains(&day)
        && hour < 24
        && minute < 60
        && second < 60
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sec_002_timestamp_formats_known_instants() {
        assert_eq!(format_rfc3339_millis(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(
            format_rfc3339_millis(951_782_400_000),
            "2000-02-29T00:00:00.000Z"
        );
        assert_eq!(
            format_rfc3339_millis(1_764_374_400_123),
            "2025-11-29T00:00:00.123Z"
        );
        assert_eq!(
            format_rfc3339_millis(1_709_251_199_999),
            "2024-02-29T23:59:59.999Z"
        );
        assert_eq!(
            format_rfc3339_millis(u64::MAX),
            "9999-12-31T23:59:59.999Z",
            "超出范围按上限处理"
        );
    }

    #[test]
    fn sec_002_timestamp_shape_check_accepts_own_output_and_rejects_others() {
        assert!(is_rfc3339_utc_millis(&now_rfc3339_millis()));
        assert!(is_rfc3339_utc_millis("2024-02-29T23:59:59.999Z"));
        for bad in [
            "",
            "2026-11-29T00:00:00Z",
            "2026-11-29T00:00:00.000+00:00",
            "2026-11-29 00:00:00.000Z",
            "2026-13-01T00:00:00.000Z",
            "2026-00-01T00:00:00.000Z",
            "2026-02-29T00:00:00.000Z",
            "2026-04-31T00:00:00.000Z",
            "2026-11-29T24:00:00.000Z",
            "2026-11-29T00:60:00.000Z",
            "2026-11-29T00:00:60.000Z",
            "2026-11-29T00:00:00.00aZ",
            "２026-11-29T00:00:00.000Z",
        ] {
            assert!(!is_rfc3339_utc_millis(bad), "{bad:?}");
        }
    }
}
