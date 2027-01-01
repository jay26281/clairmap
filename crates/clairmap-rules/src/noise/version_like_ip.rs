//! 版本号与 OID 被当成 IP 或网段 → [`NoiseVerdict::Suppress`]（ADR-0039 D98 第 2 点；EXT-012 的“版本号对 IP”）。
//!
//! 四段都在 0–255 之内的版本号（`2.3.1.4`、`5.15.0.105`、`1.8.0.292`）与 IP 的形态完全相同，只能靠上下文分辨：
//!
//! - **更长的点分十进制**：候选紧挨着更多的“数字.”（`1.3.6.1.4.1.…`、`1.2.3.4.5`）——OID、Java 的模块版本、
//!   Windows 的内部版本号都不是 IP；
//! - **标签**：紧挨在前面的版本类词（`版本 2.3.1.4`、`Release 2.3.1.4`、`kernel 5.15.0.105`、`协议版本：2.3.1.4`、
//!   `协议版本从 2.3.1.4 升到 …`、
//!   `版本号 v2.3.1.4`、光杆的 `v` 前缀 `升级到 v2.3.1.4`、代码里以它收尾的驼峰常量名 `SdkVersion = "2.3.1.4"`），或紧挨在后面的
//!   （`2.3.1.4 版本`、`5.15.0.105 及以后`、`2.3.1.4 发布`）；“起 / 开始 / 上线 / 升级到”几个词跟在地址后面也常见
//!   （`（192.168.31.21 起）`、`前置机 10.121.30.21 上线`、`给 192.168.71.97 升级到 V6.1`），候选之前还得有版本的线索才算；
//! - **键**：键值块与元数据块的键路径末段是 `version` / `release` / `build` / `revision` / `sdk` / `firmware` / `kernel`
//!   这类词（`project.version = 2.3.1.4`）；
//! - **版本的记法**：候选后面紧跟着 `-SNAPSHOT`、`-rc1`、`-debug` 这类“连字符加字母”，RPM 的发行号（`-7.el9`），
//!   或 `.jar`、`.whl` 这类软件包的扩展名（`order-gateway-2.3.1.4-SNAPSHOT.jar`）；镜像标签（`gateway:2.3.1.4`）、
//!   变更日志标题里的 `[2.3.1.1]`；后面是“连字符加构建号”（`2.3.1.4-1043`）时前面还得有版本的线索。
//!
//! 标签必须紧挨着候选（中间只允许“号 / 是 / 为 / 到 / 冒号 / 等号 / v”），隔了别的词不算：同一行里先说“版本”再说 IP 的
//! 写法很常见。表格单元没有键，也看不到表头，这类候选留待以后的表格上下文。
//!
//! 驼峰常量名里的版本词首字母要大写（`SdkVersion`、`appVersion`）：`Server=`、`Viewer` 这类以 ver 收尾的普通词后面跟的
//! 是连接串里的地址（`Server=10.61.30.51,1433;`）。

use clairmap_contracts::ir::BlockKind;
use clairmap_contracts::ontology::EntityType;

use super::tables::{PACKAGE_EXTENSIONS, VERSION_LABELS_AFTER, VERSION_LABELS_BEFORE};
use super::util::{
    any_occurrence, ends_with_ignore_case, ends_with_word_loose, head, last_key_segment,
    starts_with_word, tail, trim_gap,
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
                || bracketed_version(at.before, at.after)
                || (!at.before.ends_with("://")
                    && !at.before.ends_with('@')
                    && !at.after.starts_with(':')
                    && (image_tag(at.before)
                        || build_suffix(at.before, at.after)
                        || version_label_before(at.before)
                        || version_label_after(at.before, at.after)
                        || version_notation(at.after)))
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
    let mut pieces = 0;
    for piece in address.split('.') {
        pieces += 1;
        if pieces > 4
            || piece.is_empty()
            || piece.len() > 3
            || !piece.bytes().all(|byte| byte.is_ascii_digit())
        {
            return false;
        }
    }
    pieces == 4 && (entity_type == EntityType::Ip || value[address.len()..].starts_with('/'))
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
    let last = last_key_segment(key);
    VERSION_KEY_PARTS
        .iter()
        .any(|part| last.eq_ignore_ascii_case(part))
        || last.eq_ignore_ascii_case("ver")
        || ends_with_ignore_case(last, "version")
        || ends_with_ignore_case(last, "revision")
}

/// 候选紧挨着更多的“数字.”：前面是“数字.”（`…128.1.2.2.2` 里最后四段之前的 `128.`），或后面是“.数字”。
fn in_longer_run(before: &str, after: &str) -> bool {
    let window = tail(before, 8);
    let more_before = window.strip_suffix('.').is_some_and(|rest| {
        let digits = rest
            .bytes()
            .rev()
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        (1..=3).contains(&digits)
    });
    let more_after =
        after.len() >= 2 && after.starts_with('.') && after.as_bytes()[1].is_ascii_digit();
    more_before || more_after
}

/// 变更日志标题里的版本（`## [2.3.1.1] - 2024-03-30`）：方括号前面是 Markdown 的标题记号。
/// 别的方括号里的地址不压（postfix 日志的 `client=unknown[192.0.2.1]`）。
fn bracketed_version(before: &str, after: &str) -> bool {
    let Some(rest) = before.strip_suffix('[') else {
        return false;
    };
    after.starts_with(']') && rest.trim_end().ends_with('#')
}

/// 候选后面是“连字符加数字”：镜像标签带构建号（`2.3.1.4-1043`），只在候选之前有版本的线索时才算，
/// 因为 `192.0.2.1-254` 这样的地址缩写也是这个形态。
fn build_suffix(before: &str, after: &str) -> bool {
    after
        .strip_prefix('-')
        .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
        && has_cue(before)
}

/// 镜像标签：候选在冒号后面，冒号前面的那一段是带 `/` 的镜像名（`…/order/gateway:2.3.1.4`）。
/// `主机:端口` 里地址在冒号前面，不受影响。
fn image_tag(before: &str) -> bool {
    let Some(rest) = before.strip_suffix(':') else {
        return false;
    };
    let token_start = rest
        .char_indices()
        .rev()
        .find(|(_, c)| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | '@')))
        .map_or(0, |(at, c)| at + c.len_utf8());
    let token = &rest[token_start..];
    token.contains('/') && !token.starts_with('/')
}

/// 版本类标签紧挨在候选之前，中间只允许“号 / 是 / 为 / 到 / 至 / 冒号 / 等号 / v”。
/// 光杆的 `v` 前缀（`v2.3.1.4`、`升级到 v2.3.1.4`）也是版本的记法：地址不会这样写。
fn version_label_before(before: &str) -> bool {
    let text = trim_gap(tail(before, 64));
    let stripped_v = matches!(text.as_bytes().last(), Some(b'v' | b'V'));
    let rest = if stripped_v {
        &text[..text.len() - 1]
    } else {
        text
    };
    // `v` 前面不是字母数字（行首、空白、冒号、引号）：`v2.3.1.4`、`gateway:v2.3.1.4`。
    if stripped_v
        && rest
            .as_bytes()
            .last()
            .is_none_or(|byte| !byte.is_ascii_alphanumeric())
    {
        return true;
    }
    let mut text = if stripped_v { trim_gap(rest) } else { rest };
    // 连接与语气词最多去掉四个：`版本仍是`、`升级到了`、`协议版本从`、`网管系统由`。
    for _ in 0..4 {
        let stripped = text
            .strip_suffix('了')
            .or_else(|| text.strip_suffix('号'))
            .or_else(|| text.strip_suffix('是'))
            .or_else(|| text.strip_suffix('为'))
            .or_else(|| text.strip_suffix('到'))
            .or_else(|| text.strip_suffix('至'))
            .or_else(|| text.strip_suffix('从'))
            .or_else(|| text.strip_suffix('由'))
            .or_else(|| text.strip_suffix('仍'))
            .or_else(|| text.strip_suffix('还'))
            .or_else(|| text.strip_suffix('就'))
            .or_else(|| text.strip_suffix('也'));
        match stripped {
            Some(shorter) => text = shorter,
            None => break,
        }
    }
    // 单字的动词收尾（`升到 2.4.0.1`、`降到`、`改为`、`换成`）。
    if text.ends_with(['升', '降']) {
        return true;
    }
    // 标签与候选之间夹着一个短的括注（`网管系统（OMS）3.2.0.1`）：去掉括注再看标签。
    let bare = trim_gap(text)
        .strip_suffix('）')
        .or_else(|| trim_gap(text).strip_suffix(')'))
        .and_then(|rest| {
            let (head, note) = rest.rsplit_once(['（', '('])?;
            (note.len() <= 24 && !note.bytes().any(|byte| byte.is_ascii_digit()))
                .then(|| trim_gap(head))
        });
    if let Some(head) = bare {
        return VERSION_LABELS_BEFORE
            .iter()
            .any(|label| ends_with_word_loose(head, label));
    }
    VERSION_LABELS_BEFORE
        .iter()
        .any(|label| ends_with_word_loose(text, label) || ends_with_camel_identifier(text, label))
}

/// 标签前还连着字母，但整个标识符是驼峰写法（`SdkVersion`、`appVersion`、`protocolVersion`）：代码里常量名收尾的版本词。
/// 标签在标识符里首字母要大写才算：`Server`、`Viewer`、`Recover` 这些以 ver 收尾的普通词后面常跟的是地址。
fn ends_with_camel_identifier(text: &str, label: &str) -> bool {
    let (bytes, label_bytes) = (text.as_bytes(), label.as_bytes());
    if !label_bytes.is_ascii() || bytes.len() < label_bytes.len() + 1 {
        return false;
    }
    let head = &bytes[..bytes.len() - label_bytes.len()];
    let Some(&last) = head.last() else {
        return false;
    };
    if !bytes[bytes.len() - label_bytes.len()..].eq_ignore_ascii_case(label_bytes)
        || !(last.is_ascii_lowercase() || last == b'_')
        || !bytes[bytes.len() - label_bytes.len()].is_ascii_uppercase()
    {
        return false;
    }
    let start = head
        .iter()
        .rposition(|byte| !(byte.is_ascii_alphanumeric() || *byte == b'_'))
        .map_or(0, |at| at + 1);
    head[start..].iter().any(|byte| byte.is_ascii_uppercase())
}

/// 候选后面是版本的记法：`-SNAPSHOT`、`-rc1`、`-debug`（连字符加字母），RPM 包的发行号（`-7.el9`、`-1.fc38`：
/// 连字符、数字、点、字母数字），镜像推送输出里的 `<版本>-<构建号>: digest:`（连字符、数字、冒号），
/// 或 `.jar`、`.tar.gz`、`.whl` 这类软件包的扩展名。`-1043`（连字符加数字）可能是“192.0.2.1-254”这样的地址缩写，不算。
fn version_notation(after: &str) -> bool {
    if let Some(rest) = after.strip_prefix('-') {
        if rest.starts_with(|c: char| c.is_ascii_alphabetic()) {
            return true;
        }
        let digits = rest
            .bytes()
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        if digits > 0
            && (rest[digits..].starts_with(':')
                || (rest[digits..].starts_with('.')
                    && rest[digits + 1..].starts_with(|c: char| c.is_ascii_alphanumeric())))
        {
            return true;
        }
    }
    let Some(rest) = after.strip_prefix('.') else {
        return false;
    };
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '.'))
        .unwrap_or(rest.len());
    let name = rest[..end].split('.').next().unwrap_or_default();
    PACKAGE_EXTENSIONS.contains(&name.to_ascii_lowercase().as_str())
}

/// 版本类标签紧挨在候选之后。“起 / 开始 / 上线”跟在地址后面也常见（`（192.168.31.21 起）`、`前置机 10.121.30.21 上线`），
/// 这三个词只在候选之前还有版本的线索（[`VERSION_CUES_BEFORE`]）时才算。
fn version_label_after(before: &str, after: &str) -> bool {
    let window = head(after, 24);
    VERSION_LABELS_AFTER
        .iter()
        .any(|label| starts_with_word(window, label))
        || (has_cue(before)
            && AMBIGUOUS_LABELS_AFTER
                .iter()
                .any(|label| starts_with_word(window, label)))
}

/// 跟在版本后面、也跟在地址后面的词（见 [`version_label_after`]）。
const AMBIGUOUS_LABELS_AFTER: [&str; 3] = ["起", "开始", "上线"];

/// 候选之前的版本线索（同一行里候选之前的 64 字节内）：中文按子串找，英文不分大小写、按子串找
/// （`Deploying` 这类派生形式也算）。
const VERSION_CUES_BEFORE: [&str; 19] = [
    "版本",
    "升级",
    "降级",
    "回滚",
    "发行",
    "补丁",
    "依赖",
    "兼容",
    "支持",
    "要求",
    "至少",
    "高于",
    "低于",
    "构建",
    "version",
    "upgrade",
    "downgrade",
    "release",
    "deploy",
];

fn has_cue(before: &str) -> bool {
    let window = tail(before, 64).to_ascii_lowercase();
    VERSION_CUES_BEFORE.iter().any(|cue| window.contains(cue))
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::ir::BlockKind;

    use super::*;

    fn judge(entity_type: EntityType, value: &str, line: &str) -> NoiseVerdict {
        VERSION_LIKE_IP.judge(&NoiseContext {
            occurrence: None,
            entity_type,
            value,
            line,
            block_kind: &BlockKind::Paragraph,
            exclusions: &[],
        })
    }

    /// 半角冒号前面是汉字：从冒号往回找镜像名时，切口要落在字符边界上。
    #[test]
    fn version_like_ip_cuts_on_char_boundary() {
        // REQ: EXT-008
        for line in [
            "管理地址:10.2.3.4",
            "ＩＰ:10.2.3.4",
            "地址😀:10.2.3.4",
            "地址a/b:10.2.3.4，网关",
        ] {
            let expected = if line.contains('/') {
                NoiseVerdict::Suppress
            } else {
                NoiseVerdict::Keep
            };
            assert_eq!(judge(EntityType::Ip, "10.2.3.4", line), expected, "{line}");
        }
        assert_eq!(
            judge(EntityType::Cidr, "10.2.3.0/24", "管理网段:10.2.3.0/24"),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(
                EntityType::Ip,
                "2.3.1.4",
                "镜像：registry.pengyu.example/order/gateway:2.3.1.4"
            ),
            NoiseVerdict::Suppress,
            "镜像名前面是全角冒号"
        );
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
                occurrence: None,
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
                occurrence: None,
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

    #[test]
    fn version_like_ip_notation_and_longer_runs() {
        // REQ: EXT-008
        // 更长的点分十进制：OID 的最后四段
        assert_eq!(
            judge(
                EntityType::Ip,
                "1.2.2.2",
                "snmpTrapOID=1.3.6.1.4.1.2011.2.31.128.1.1.2.2.2 (hwIfMonitorCrcErrorRising)"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Ip,
                "43.2.0.1",
                "snmpTrapOID=1.3.6.1.4.1.9.9.43.2.0.1 (ccmEventRaised)"
            ),
            NoiseVerdict::Suppress
        );
        // 版本的记法：-SNAPSHOT、软件包的扩展名、驼峰常量名收尾的版本词、发布
        assert_eq!(
            judge(
                EntityType::Ip,
                "2.3.1.4",
                "[INFO] Building order-gateway 2.3.1.4-SNAPSHOT"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Ip,
                "2.3.1.4",
                "sha256sum order-gateway-2.3.1.4.jar"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Ip,
                "2.3.1.4",
                "public const string SdkVersion = \"2.3.1.4\";"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(EntityType::Ip, "2.3.1.4", "协议版本从 2.3.1.4 升到 2.4.0.1"),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(EntityType::Ip, "2.3.1.4", "订单网关 2.3.1.4 发布"),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Ip,
                "2.3.1.4",
                "订单网关发布 2.3.1.4（构建 1043）"
            ),
            NoiseVerdict::Suppress
        );
        let kind = BlockKind::KeyValue {
            key: "project[0].version[0]".to_string(),
        };
        assert_eq!(
            VERSION_LIKE_IP.judge(&NoiseContext {
                occurrence: None,
                entity_type: EntityType::Ip,
                value: "2.3.1.4",
                line: "2.3.1.4-SNAPSHOT",
                block_kind: &kind,
                exclusions: &[],
            }),
            NoiseVerdict::Suppress
        );
        // 光杆的 v 前缀是版本的记法
        assert_eq!(
            judge(
                EntityType::Ip,
                "2.3.1.4",
                "deploy image order-gateway:v2.3.1.4-1043"
            ),
            NoiseVerdict::Suppress
        );
        // “起 / 开始 / 上线”：之前有版本的线索才算版本
        assert_eq!(
            judge(EntityType::Ip, "2.3.1.4", "新版本 2.3.1.4 上线后关闭旧接口"),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(EntityType::Ip, "2.3.1.4", "从版本 2.3.1.4 起不再支持 SHA-1"),
            NoiseVerdict::Suppress
        );
        // 真正的地址不压：地址缩写、小写字母前缀的普通词
        assert_eq!(
            judge(
                EntityType::Ip,
                "192.0.2.1",
                "测试网段 192.0.2.1-254 由值班岗分配"
            ),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(EntityType::Ip, "10.12.5.31", "cover 10.12.5.31"),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(
                EntityType::Ip,
                "10.30.1.9",
                "from agg-sw-01(10.30.1.9) severity=Warning"
            ),
            NoiseVerdict::Keep
        );
        // 方括号里的版本、镜像标签、镜像推送输出
        assert_eq!(
            judge(EntityType::Ip, "2.3.1.1", "## [2.3.1.1] - 2024-03-30"),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Ip,
                "2.3.1.4",
                "image: registry.pengyu.example/order/gateway:2.3.1.4-1043"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Ip,
                "2.3.1.4",
                "2.3.1.4-1043: digest: sha256:4394df8931f17ba7 size: 2202"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Ip,
                "198.51.100.7",
                "2024-05-26 03:01:02 INFO 198.51.100.7:50432 connection refused"
            ),
            NoiseVerdict::Keep,
            "日志时间后面的地址是地址"
        );
        // “由 X 升级到 Y”、标签后夹着括注
        assert_eq!(
            judge(
                EntityType::Ip,
                "3.1.2.6",
                "割接窗口定在 06-01 23:30 至 06-02 06:30，网管系统由 3.1.2.6 升级到 3.2.0.1"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Ip,
                "3.2.0.1",
                "1. 网管系统（OMS）3.2.0.1 的割接窗口与值班表；"
            ),
            NoiseVerdict::Suppress
        );
        assert_eq!(
            judge(
                EntityType::Ip,
                "198.51.100.6",
                "核心交换机（机房 A）198.51.100.6 的管理地址"
            ),
            NoiseVerdict::Keep,
            "括注前面的词不是版本标签时是地址"
        );
        // 连接串 `Server=地址,端口`（Server 不是驼峰里的版本词）、地址区间与设备上线
        assert_eq!(
            judge(
                EntityType::Ip,
                "192.0.2.10",
                "Const ODBC_CONN = \"Driver={SQL Server};Server=192.0.2.10,1433;Database=HotlineDB;\""
            ),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(
                EntityType::Ip,
                "192.0.2.21",
                "cj-dcs-es01、cj-dcs-os01～06（192.0.2.21 起）"
            ),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(
                EntityType::Ip,
                "198.51.100.21",
                "医保前置机迁移开始：新前置机 198.51.100.21 上线验证，旧机 198.51.100.11 暂停对外"
            ),
            NoiseVerdict::Keep
        );
        assert_eq!(
            judge(EntityType::Ip, "203.0.113.5", "Viewer 203.0.113.5 已连接"),
            NoiseVerdict::Keep
        );
    }
}
