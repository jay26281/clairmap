//! 形似端口的时间被当成 `service` → [`NoiseVerdict::Suppress`]（ADR-0039 D98 第 2 点；EXT-012 的“12:30 对端口”）。
//!
//! - 服务候选的值本身就是时间写法（`12:30`、`23:59:59`，可带 `/tcp`）：主机不可能是“12”，这是把时间当成了主机端口；
//! - 裸端口候选（`30`、`45/tcp`）：行里它的每一处出现都在时间写法里（`12:30` 的分钟、`12:30:45` 的秒、`12:30` 的小时）
//!   才压。前面是“数字.数字:”的（`10.0.0.12:30`）不算时间。

use clairmap_contracts::ontology::EntityType;

use super::util::token_occurrences;
use super::{NoiseContext, NoiseFilter, NoiseVerdict, suppress};

pub(crate) static TIME_LIKE_PORT: TimeLikePort = TimeLikePort;

pub(crate) const NAME: &str = "time_like_port";

pub(crate) struct TimeLikePort;

impl NoiseFilter for TimeLikePort {
    fn name(&self) -> &'static str {
        NAME
    }

    fn judge(&self, ctx: &NoiseContext<'_>) -> NoiseVerdict {
        if ctx.entity_type != EntityType::Service {
            return NoiseVerdict::Keep;
        }
        let bare = strip_protocol(ctx.value);
        let mut groups: [&str; 4] = ["", "", "", ""];
        let mut count = 0;
        for group in bare.split(':') {
            if count == 4 {
                count += 1;
                break;
            }
            groups[count] = group;
            count += 1;
        }
        if is_time_of_day(&groups[..count.min(4)]) {
            return suppress(NAME);
        }
        if count != 1
            || !(1..=5).contains(&bare.len())
            || !bare.bytes().all(|byte| byte.is_ascii_digit())
        {
            return NoiseVerdict::Keep;
        }
        let Ok(number) = bare.parse::<u8>() else {
            return NoiseVerdict::Keep;
        };
        // 作为分钟或秒：两位、不超过 59；作为小时：不超过 23，后面紧跟“:分”。
        let as_minute_or_second = bare.len() == 2 && number <= 59;
        let as_hour = number <= 23;
        let mut found = false;
        let mut all_in_time = true;
        token_occurrences(ctx.line, bare, |at| {
            found = true;
            let minute_or_second = as_minute_or_second && time_prefix(at.before);
            let hour = as_hour
                && at.after.starts_with(':')
                && minute_follows(at.after)
                && !at.before.ends_with(['.', ':']);
            all_in_time &= minute_or_second || hour;
        });
        if found && all_in_time {
            suppress(NAME)
        } else {
            NoiseVerdict::Keep
        }
    }
}

/// 去掉结尾的 `/tcp`、`/udp`、`/sctp`。
fn strip_protocol(value: &str) -> &str {
    ["/tcp", "/udp", "/sctp"]
        .iter()
        .find_map(|protocol| value.strip_suffix(protocol))
        .unwrap_or(value)
}

/// `H:MM` 或 `H:MM:SS`：小时一至两位、不超过 23，分与秒两位、不超过 59。
fn is_time_of_day(groups: &[&str]) -> bool {
    matches!(groups.len(), 2 | 3)
        && groups.iter().enumerate().all(|(index, group)| {
            let width = if index == 0 { 1 } else { 2 };
            (width..=2).contains(&group.len())
                && group.bytes().all(|byte| byte.is_ascii_digit())
                && group
                    .parse::<u8>()
                    .is_ok_and(|number| number <= if index == 0 { 23 } else { 59 })
        })
}

/// 值前面是“小时:”或“小时:分钟:”：`12:30` 的 `30`、`12:30:45` 的 `45`。
/// 小时之前不能还是数字、小数点或冒号（`10.0.0.12:30`、`112:30` 不是时间）。
fn time_prefix(before: &str) -> bool {
    let Some(text) = before.strip_suffix(':') else {
        return false;
    };
    let mut start = text.len();
    while start > 0 && text.as_bytes()[start - 1].is_ascii_digit() && text.len() - start < 2 {
        start -= 1;
    }
    let group = &text[start..];
    let Ok(number) = group.parse::<u8>() else {
        return false;
    };
    let rest = &text[..start];
    if rest.ends_with(':') {
        // 这一组是分钟，前面还要有小时
        return number <= 59 && time_prefix(rest);
    }
    number <= 23 && !rest.ends_with(|c: char| c.is_ascii_digit() || c == '.' || c == ':')
}

/// 值后面是“:分”（可再接“:秒”）：值是小时。
fn minute_follows(after: &str) -> bool {
    let Some(minutes) = after.get(1..3) else {
        return false;
    };
    minutes.bytes().all(|byte| byte.is_ascii_digit())
        && minutes.parse::<u8>().is_ok_and(|number| number <= 59)
        && after
            .get(3..4)
            .is_none_or(|next| next.is_empty() || !next.bytes().all(|byte| byte.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::ir::BlockKind;

    use super::*;

    fn judge(value: &str, line: &str) -> NoiseVerdict {
        TIME_LIKE_PORT.judge(&NoiseContext {
            occurrence: None,
            entity_type: EntityType::Service,
            value,
            line,
            block_kind: &BlockKind::Paragraph,
            exclusions: &[],
        })
    }

    #[test]
    fn time_like_port_shapes() {
        // REQ: EXT-008
        assert_eq!(
            judge("12:30", "每日 12:30 执行对账"),
            NoiseVerdict::Suppress
        );
        assert_eq!(judge("23:59:59", "截止 23:59:59"), NoiseVerdict::Suppress);
        assert_eq!(judge("30", "窗口 12:30-13:00"), NoiseVerdict::Suppress);
        assert_eq!(judge("45", "时间 12:30:45"), NoiseVerdict::Suppress);
        assert_eq!(judge("12", "时间 12:30:45"), NoiseVerdict::Suppress);
        assert_eq!(judge("30/tcp", "窗口 12:30/tcp"), NoiseVerdict::Suppress);
        // 真正的端口不压
        assert_eq!(judge("30", "192.0.2.12:30"), NoiseVerdict::Keep);
        assert_eq!(judge("12", "主机 192.0.2.12:30"), NoiseVerdict::Keep);
        assert_eq!(judge("8080", "监听 8080 端口"), NoiseVerdict::Keep);
        assert_eq!(judge("30", "端口 30 与窗口 12:30"), NoiseVerdict::Keep);
        assert_eq!(
            judge("example.com:8080", "管理入口 example.com:8080"),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge("192.0.2.1:80", "http 192.0.2.1:80"),
            NoiseVerdict::Keep
        );
    }
}
