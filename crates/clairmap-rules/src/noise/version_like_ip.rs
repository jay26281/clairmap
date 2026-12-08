//! 版本号与 OID 被当成 IP 或网段 → [`NoiseVerdict::Suppress`]（ADR-0039 D98 第 2 点；EXT-012 的“版本号对 IP”）。
//!
//! 四段都在 0–255 之内的版本号（`2.3.1.4`、`5.15.0.105`、`1.8.0.292`）与 IP 的形态完全相同，只能靠上下文分辨：
//!
//! - **更长的点分十进制**：候选紧挨着更多的“数字.”（`1.3.6.1.4.1.…`、`1.2.3.4.5`）——OID、Java 的模块版本、
//!   Windows 的内部版本号都不是 IP；
//! - **标签**：紧挨在前面的版本类词（`版本 2.3.1.4`、`Release 2.3.1.4`、`kernel 5.15.0.105`、`协议版本：2.3.1.4`、
//!   `版本号 v2.3.1.4`），或紧挨在后面的（`2.3.1.4 版本`、`5.15.0.105 及以后`）；
//! - **键**：键值块与元数据块的键路径末段是 `version` / `release` / `build` / `revision` / `sdk` / `firmware` / `kernel`
//!   这类词（`project.version = 2.3.1.4`）。
//!
//! 标签必须紧挨着候选（中间只允许“号 / 是 / 为 / 到 / 冒号 / 等号 / v”），隔了别的词不算：同一行里先说“版本”再说 IP 的
//! 写法很常见。表格单元没有键，也看不到表头，这类候选留待以后的表格上下文。

use clairmap_contracts::ir::BlockKind;
use clairmap_contracts::ontology::EntityType;

use super::tables::{VERSION_LABELS_AFTER, VERSION_LABELS_BEFORE};
use super::util::{
    any_occurrence, ends_with_word_loose, head, key_last_segment_lower, starts_with_word, tail,
    trim_gap,
};
use super::{NoiseContext, NoiseFilter, NoiseVerdict, suppress};

pub(crate) static VERSION_LIKE_IP: VersionLikeIp = VersionLikeIp;

pub(crate) const NAME: &str = "version_like_ip";

/// 键路径末段里出现这些片段时，值是版本号。
const VERSION_KEY_PARTS: [&str; 9] = [
    "version", "release", "build", "revision", "sdk", "firmware", "kernel", "driver", "jdk",
];

pub(crate) struct VersionLikeIp;

impl NoiseFilter for VersionLikeIp {
    fn name(&self) -> &'static str {
        NAME
    }

    fn judge(&self, ctx: &NoiseContext<'_>) -> NoiseVerdict {
        if !matches!(ctx.entity_type, EntityType::Ip | EntityType::Cidr) {
            return NoiseVerdict::Keep;
        }
        if !is_dotted_decimal(ctx.entity_type, ctx.value) {
            return NoiseVerdict::Keep;
        }
        if version_key(ctx.block_kind) {
            return suppress(NAME);
        }
        let address = address_part(ctx.value);
        let version_context = any_occurrence(ctx.line, address, |at| {
            in_longer_run(at.before, at.after)
                || version_label_before(at.before)
                || version_label_after(at.after)
        });
        if version_context {
            suppress(NAME)
        } else {
            NoiseVerdict::Keep
        }
    }
}

/// 候选是点分四段（网段后面带 `/前缀`）。
fn is_dotted_decimal(entity_type: EntityType, value: &str) -> bool {
    let address = address_part(value);
    let pieces: Vec<&str> = address.split('.').collect();
    pieces.len() == 4
        && pieces.iter().all(|piece| {
            !piece.is_empty() && piece.len() <= 3 && piece.bytes().all(|byte| byte.is_ascii_digit())
        })
        && (entity_type == EntityType::Ip || value[address.len()..].starts_with('/'))
}

/// 网段值里的地址部分。
fn address_part(value: &str) -> &str {
    match value.find('/') {
        Some(at)
            if at + 1 < value.len()
                && value[at + 1..].bytes().all(|byte| byte.is_ascii_digit()) =>
        {
            &value[..at]
        }
        _ => value,
    }
}

/// 键值块 / 元数据块的键路径说明值是版本号。
fn version_key(kind: &BlockKind) -> bool {
    let key = match kind {
        BlockKind::KeyValue { key } => key.as_str(),
        BlockKind::Metadata { name } => name.as_str(),
        _ => return false,
    };
    let last = key_last_segment_lower(key);
    VERSION_KEY_PARTS.iter().any(|part| last.contains(part))
}

/// 候选紧挨着更多的“数字.”：前面是“数字.”，或后面是“.数字”。
fn in_longer_run(before: &str, after: &str) -> bool {
    let before = tail(before, 4);
    let more_before = before.strip_suffix('.').is_some_and(|digits| {
        !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
    });
    let more_after =
        after.len() >= 2 && after.starts_with('.') && after.as_bytes()[1].is_ascii_digit();
    more_before || more_after
}

/// 版本类标签紧挨在候选之前，中间只允许“号 / 是 / 为 / 到 / 至 / 冒号 / 等号 / v”。
fn version_label_before(before: &str) -> bool {
    let text = trim_gap(tail(before, 64));
    let text = match text.as_bytes().last() {
        Some(b'v') | Some(b'V') => trim_gap(&text[..text.len() - 1]),
        _ => text,
    };
    let text = text
        .strip_suffix('号')
        .or_else(|| text.strip_suffix('是'))
        .or_else(|| text.strip_suffix('为'))
        .or_else(|| text.strip_suffix('到'))
        .or_else(|| text.strip_suffix('至'))
        .unwrap_or(text);
    VERSION_LABELS_BEFORE
        .iter()
        .any(|label| ends_with_word_loose(text, label))
}

/// 版本类标签紧挨在候选之后。
fn version_label_after(after: &str) -> bool {
    let window = head(after, 24);
    VERSION_LABELS_AFTER
        .iter()
        .any(|label| starts_with_word(window, label))
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::ir::BlockKind;

    use super::*;

    fn judge(entity_type: EntityType, value: &str, line: &str) -> NoiseVerdict {
        VERSION_LIKE_IP.judge(&NoiseContext {
            entity_type,
            value,
            line,
            block_kind: &BlockKind::Paragraph,
            exclusions: &[],
        })
    }

    #[test]
    fn version_like_ip_contexts() {
        // REQ: EXT-008
        assert_eq!(
            judge(
                EntityType::Ip,
                "2.3.1.4",
                "协议版本 2.3.1.4，渠道切换时间 12:30"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(EntityType::Ip, "5.15.0.105", "升级到内核版本 5.15.0.105"),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(EntityType::Ip, "1.8.0.292", "JAVA_VERSION=1.8.0.292 jdk"),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(EntityType::Ip, "1.3.6.1", ".1.3.6.1.4.1.9.2.1.3"),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(EntityType::Ip, "2.1.31.1", ".1.3.6.1.2.1.31.1.1.1.18.1"),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(EntityType::Cidr, "1.2.3.4/5", "版本号 1.2.3.4/5"),
            NoiseVerdict::Suppress
        );
        // 真正的地址不压
        assert_eq!(
            judge(
                EntityType::Ip,
                "10.12.5.31",
                "升级到内核版本 5.15 后重启，服务器 10.12.5.31 需登记"
            ),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(
                EntityType::Ip,
                "10.12.5.31",
                "Started by user 崔兰 on agent ci-agent-01 (10.12.5.31)"
            ),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(
                EntityType::Ip,
                "192.0.2.1",
                "版本 2.3.1.4 的构建机 192.0.2.1"
            ),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(
                EntityType::Cidr,
                "192.0.2.0/24",
                "办公网 192.0.2.0/24 已登记"
            ),
            NoiseVerdict::Keep
        );
        let kind = BlockKind::KeyValue {
            key: "project.version".to_string(),
        };
        assert_eq!(
            VERSION_LIKE_IP.judge(&NoiseContext {
                entity_type: EntityType::Ip,
                value: "2.3.1.4",
                line: "2.3.1.4",
                block_kind: &kind,
                exclusions: &[],
            }),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            VERSION_LIKE_IP.judge(&NoiseContext {
                entity_type: EntityType::Ip,
                value: "2.3.1.4",
                line: "2.3.1.4",
                block_kind: &BlockKind::TableCell {
                    row: 3,
                    column: 2,
                    row_span: 1,
                    col_span: 1,
                },
                exclusions: &[],
            }),
            NoiseVerdict::Keep
        );
    }
}
