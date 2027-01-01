//! 候选（草稿）与它的收尾：近邻作用域、裸端口绑定、降噪与示例值、掩码、规范化、属性、置信度、去重。
//!
//! 匹配器只产出草稿（[`Draft`]）：一个近邻单元里的规则跑完后，先在单元内定作用域、做裸端口绑定
//! （这些要看别的草稿），再逐个收尾成 [`CandidateMention`]。
//!
//! 收尾的顺序与计数（`ExtractStats`，`candidates = 留下的 + suppressed + dropped_oversize + dropped_invalid + duplicates`）：
//!
//! 0. （成为草稿之前，匹配器里）超过 `max_len` 的计 `dropped_oversize`；校验器不通过、不到熵值下限（`min_entropy`）的
//!    计 `dropped_invalid`；
//! 1. 降噪过滤器（EXT-008，8a 是空表）：压掉的计 `suppressed`；
//! 2. 规范化：`NotDeterministic` 没有规范值；密钥类型等解析器给出的指纹（会话结束时再算）；
//!    其余失败计 `dropped_invalid`；
//! 3. 示例值（`example_ranges`，比较规范值，没有规范值比原文）：只打标记、封顶置信度，不丢弃；
//! 4. 属性、置信度、提及 ID；同一 ID 只留一条（置信度高的，相同时规则引用字典序小的），计 `duplicates`。

use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::ops::Range;

use clairmap_contracts::common::Span;
use clairmap_contracts::ir::{BlockKind, TextOrigin};
use clairmap_contracts::ontology::CANON_VERSION;
use clairmap_contracts::ontology::{AttributePair, EntityType, MentionPart};
use clairmap_contracts::rulepack::RelaxLevel;

use super::matching::password_assignment as assignment;
use super::rule::EXAMPLE_CONFIDENCE_CAP;
use super::session::{FedBlock, Stop};
use super::support;
use super::util::{
    ceil_char_boundary, floor_char_boundary, hidden_reason_name, key_last_segment, key_prefix,
};
use super::{CandidateMention, EXTERNAL_REF_RULE, ExtractError, ExtractSession};
use crate::canon::{self, CanonError, Scope};
use crate::ids::mention_id;
use crate::noise::{self, NoiseContext, NoiseVerdict};

/// 草稿的来历。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    /// 规则的主提及。
    Main,
    /// 嵌套提及（`nested`）。
    Child,
    /// 同级键的提及（`bind_siblings`）。
    Sibling,
    /// 裸端口绑定到近邻主机之后的 service。
    Bound,
    /// 解析器记录的外部引用。
    Ref,
}

/// 作用域的结论（只对需要作用域的类型有意义）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ScopeChoice {
    NotScoped,
    Known(String),
    Unknown,
}

impl ScopeChoice {
    pub(crate) fn scope<'a>(&'a self, document_id: &'a str) -> Scope<'a> {
        match self {
            ScopeChoice::NotScoped => Scope::NotScoped,
            ScopeChoice::Known(value) => Scope::Known(value),
            ScopeChoice::Unknown => Scope::UnknownInDocument(document_id),
        }
    }
}

pub(crate) struct Draft {
    /// 命中的规则；外部引用没有规则。
    pub rule: Option<usize>,
    /// 提及所在的那一块在会话缓冲里的下标。
    pub block: usize,
    pub span: Span,
    pub parts: Vec<MentionPart>,
    /// 显示用的原文（跨块的复合提及是各段原文用制表符接起来）。
    pub raw: String,
    /// 匹配到的真实文本（校验、排除、规范化都用它）。
    pub value: String,
    pub entity_type: EntityType,
    pub attributes: Vec<AttributePair>,
    pub description: Option<Box<super::xref::AccountDescription>>,
    /// 补充写法已核对的局部记录起点（块内字节）。
    pub common_record: bool,
    /// 父草稿在单元里的下标；父提及没有留下来时嵌套提及也不留。
    pub parent: Option<usize>,
    /// 父提及的 ID。
    pub parent_id: Option<String>,
    pub role: Role,
    /// 没有校验器的减扣与上下文加权之后、封顶之前的置信度。
    pub confidence: f32,
    pub partial: bool,
    pub unbound: bool,
    pub bind_group: Option<String>,
    pub bind_role: Option<String>,
    pub scope: ScopeChoice,
}

/// 近邻的范围：一个单元里的块之间哪些算“同一表行 / 同级键”。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Neighbors {
    /// 各块互不相干（只在同一块的同一路行内找）。
    None,
    /// 单元里的块是同一父块的同一表格行：按列距找。
    Row,
    /// 单元里的块是同一父块下键路径前缀相同的并列键：按先后找。
    Keys,
}

/// 一个可以当“主机”或“站点”用的主提及：IP、域名、URL、service。
struct Anchor {
    draft: usize,
    block: usize,
    line: (usize, usize),
    span: Span,
    entity_type: EntityType,
    /// `account` 的系统标识（host_key 或 service 的规范值）。
    system_id: Option<String>,
    /// `web_path` 的站点键。
    site: Option<String>,
    /// 纯文本配置中，这个值所属端点键的路径前缀。
    config_prefix: Option<Box<str>>,
}

/// 待会话结束时再算规范值的密钥类候选（指纹在 `metadata` 子块里，晚于原文块到达）。
pub(crate) struct PendingKey {
    /// 提及在 `mentions` 里的下标。会话结束前提及只追加与原地替换，下标不变；丢弃不合法的密钥提及
    /// 放在回写规范值之后（`resolve_pending_keys`），那时不再按下标找提及。同一处再次登记时以最后一次为准。
    pub mention: usize,
    pub block_seq: u32,
    pub entity_type: EntityType,
    pub value: String,
    pub scope: ScopeChoice,
}

/// 号码类的掩码字符（EXT-012）：`*`、`•`、`×`。
pub(crate) fn is_mask_char(c: char) -> bool {
    c == '*' || c == '\u{2022}' || c == '\u{00d7}'
}

/// 口令在 URL 里（同一行前面有 `://`，紧挨着的是查询参数 `password=`、`pwd=` 或用户信息的 `user:`）且带
/// `%XX` 转义时，返回按 URL 编码解码后的原值；解不成合法 UTF-8 或没有转义时返回 `None`。
fn url_component_secret(
    block: &FedBlock,
    line_start: usize,
    at: usize,
    value: &str,
) -> Option<String> {
    if !value.contains('%') {
        return None;
    }
    let before = block.text.get(line_start..at)?;
    let index = block
        .urls
        .get_or_init(|| super::util::UrlIndex::new(&block.text));
    let authority = index.authority_start(line_start, at)?;
    let query = [b"password=".as_slice(), b"passwd=", b"pwd=", b"pass="]
        .iter()
        .any(|key| {
            let Some((delimiter, field)) = before
                .as_bytes()
                .get(before.len().saturating_sub(key.len() + 1)..)
                .and_then(<[u8]>::split_first)
            else {
                return false;
            };
            matches!(*delimiter, b'?' | b'&' | b';') && field.eq_ignore_ascii_case(key)
        });
    let userinfo = before.ends_with(':') && !index.has_authority_break(authority, at);
    (query || userinfo).then(|| decode_percent(value)).flatten()
}

fn decode_percent(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut changed = false;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(byte) = bytes
                .get(i + 1..i + 3)
                .and_then(|hex| std::str::from_utf8(hex).ok())
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        {
            out.push(byte);
            changed = true;
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    let decoded = String::from_utf8(out).ok()?;
    (changed && !decoded.is_empty() && !decoded.contains(['\0', '\r', '\n'])).then_some(decoded)
}

/// 掩码值只对号码类类型有意义。
pub(crate) fn is_maskable(entity_type: EntityType) -> bool {
    matches!(
        entity_type,
        EntityType::Phone | EntityType::IdCard | EntityType::BankCard
    )
}

/// 需要作用域的类型（D95 第 4 点）。
pub(crate) fn is_scoped(entity_type: EntityType) -> bool {
    matches!(
        entity_type,
        EntityType::Account
            | EntityType::Service
            | EntityType::WebPath
            | EntityType::FilePath
            | EntityType::FileShare
            | EntityType::UserGroup
            | EntityType::CloudResource
    )
}

/// 规范值由解析器算好的指纹给出的密钥类型（D95 第 6 点）：这些类型的规范化留到会话结束时做，
/// 那时 PEM 原文块的 `metadata` 子块一定已经喂进来了。
pub(crate) fn is_key_type(entity_type: EntityType) -> bool {
    matches!(
        entity_type,
        EntityType::PrivateKey | EntityType::PublicKey | EntityType::Certificate
    )
}

/// service 的原文里的主机部分：`host:port`、`host:port/proto`、`[v6]:port`、`scheme://host[:port]/…`、只有主机。
/// 裸端口（`8080`、`53/udp`）没有主机。
pub(crate) fn service_host(raw: &str) -> Option<&str> {
    let raw = raw.trim();
    if bare_port(raw).is_some() {
        return None;
    }
    let after_scheme = match raw.find("://") {
        Some(at) => &raw[at + 3..],
        None => raw,
    };
    let authority = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .rsplit('@')
        .next()
        .unwrap_or("");
    if let Some(bracketed) = authority.strip_prefix('[') {
        return bracketed.split_once(']').map(|(host, _)| host);
    }
    let host = match authority.rfind(':') {
        Some(at) if !authority[..at].contains(':') => &authority[..at],
        _ => authority,
    };
    (!host.is_empty()).then_some(host)
}

/// service 交给规范化的原文：只有端口与协议（`port`、`port/proto`），主机由作用域给出。
/// 原文里找不到端口（只有主机）时原样返回，由规范化判为不合法。
pub(crate) fn service_endpoint(raw: &str) -> &str {
    let raw = raw.trim();
    let authority = match raw.find("://") {
        Some(at) => {
            let rest = &raw[at + 3..];
            let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
            &rest[..end]
        }
        None => raw,
    };
    let host_port = authority.rsplit('@').next().unwrap_or("");
    let port = if let Some(bracketed) = host_port.strip_prefix('[') {
        bracketed
            .split_once(']')
            .and_then(|(_, tail)| tail.strip_prefix(':'))
    } else {
        match host_port.rfind(':') {
            Some(at) if !host_port[..at].contains(':') => Some(&host_port[at + 1..]),
            _ => None,
        }
    };
    match port {
        Some(port) if !port.is_empty() => port,
        _ => raw,
    }
}

/// account 原文里写明的全局主机或服务。IPv6 带端口时需要方括号。
fn embedded_system(raw: &str) -> Option<String> {
    let (username, system) = raw.trim().rsplit_once('@')?;
    if username.is_empty() || system.is_empty() {
        return None;
    }
    if let Ok(host) = canon::host_key(system) {
        return Some(host);
    }
    let (host, endpoint) = system.rsplit_once(':')?;
    let host = if host.contains(':') {
        host.strip_prefix('[')?.strip_suffix(']')?
    } else {
        host
    };
    let port = endpoint.split('/').next()?.parse::<u16>().ok()?;
    if port == 0 {
        return None;
    }
    canon::canonical(
        EntityType::Service,
        &canon::CanonInput {
            raw: endpoint,
            scope: Scope::Known(host),
            worker_fingerprint: None,
        },
    )
    .ok()
}

/// 普通文本中完整的同级键路径与值边界。结构化块本来就只把值送给匹配器。
fn dotted_assignment(line: &str) -> Option<(&str, usize)> {
    ['=', ':'].into_iter().find_map(|delimiter| {
        let separator = line.find(delimiter)?;
        let key = line[..separator]
            .split_ascii_whitespace()
            .next_back()?
            .trim_matches(['"', '\'']);
        (key.contains('.')
            && (delimiter == '=' || endpoint_key(key) || account_key(key))
            && key.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.' | b'[' | b']')
            }))
        .then_some((key, separator + 1))
    })
}

fn endpoint_key(key: &str) -> bool {
    [
        "host",
        "hostname",
        "host_name",
        "server",
        "ip",
        "address",
        "addr",
        "url",
        "jdbc_url",
        "jdbcurl",
        "endpoint",
        "service",
        "service_endpoint",
    ]
    .iter()
    .any(|label| key_last_segment(key).eq_ignore_ascii_case(label))
}

fn account_key(key: &str) -> bool {
    [
        "username",
        "user",
        "user_name",
        "login",
        "usr",
        "uid",
        "account",
    ]
    .iter()
    .any(|label| key_last_segment(key).eq_ignore_ascii_case(label))
}

fn is_password_cell(block: &FedBlock) -> bool {
    block.field.as_ref().and_then(|field| field.key()) == Some("口令")
}

/// 仅在数字后紧接独立的量词时，把带标签的候选看作数量。
fn account_quantity(value: &str, after: &str) -> bool {
    if !value.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let mut rest = after.trim_start().chars();
    matches!(rest.next(), Some('个' | '条' | '项' | '名' | '位' | '户'))
        // 冒号和等号前面的量词也可能是下一个字段的键。
        && !rest.as_str().trim_start().starts_with([':', '：', '=', '＝'])
        && rest.next().is_none_or(|c| {
            c.is_whitespace()
                || c.is_ascii_punctuation()
                || "，。、；：！？（）【】『』「」《》“”‘’…—".contains(c)
        })
}

/// 扁平配置的账号只认同一块、相同键路径前缀下唯一的主机。
/// 外层 Option 表示是否确实读到了配置账号键；空的系统标识仍走文档兜底。
fn config_account_system(
    draft: &Draft,
    anchors: &[Anchor],
    block: &FedBlock,
) -> Option<Option<String>> {
    let line = block.line_range(draft.span.start as usize);
    let (key, value) = dotted_assignment(&block.text[line.0..line.1])?;
    if (draft.span.start as usize) < line.0 + value || !account_key(key) {
        return None;
    }
    let prefix = key_prefix(key);
    let mut system = None;
    for anchor in anchors.iter().filter(|anchor| {
        anchor.block == draft.block
            && anchor
                .config_prefix
                .as_deref()
                .is_some_and(|candidate| candidate.eq_ignore_ascii_case(prefix))
    }) {
        let Some(candidate) = anchor.system_id.as_deref() else {
            continue;
        };
        let candidate = if anchor.entity_type == EntityType::Service {
            service_host(candidate).and_then(|host| canon::host_key(host).ok())
        } else {
            Some(candidate.to_owned())
        };
        if let Some(candidate) = candidate {
            if system
                .as_ref()
                .is_some_and(|previous| previous != &candidate)
            {
                return Some(None);
            }
            system = Some(candidate);
        }
    }
    Some(system)
}

/// 裸端口：`8080`、`53/udp`。返回端口与协议。
pub(crate) fn bare_port(raw: &str) -> Option<(&str, Option<&str>)> {
    let raw = raw.trim();
    let (port, proto) = match raw.split_once('/') {
        Some((port, proto)) => (port, Some(proto)),
        None => (raw, None),
    };
    if port.is_empty()
        || port.len() > 5
        || !port.bytes().all(|byte| byte.is_ascii_digit())
        || proto.is_some_and(|proto| proto.is_empty())
    {
        return None;
    }
    Some((port, proto))
}

/// 绑定后的 service 交给规范化的原文：`host:port` 或 `[v6]:port`，带协议时加 `/proto`。
fn compose_service(host: &str, port: &str, proto: Option<&str>) -> String {
    let host = if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    match proto {
        Some(proto) => format!("{host}:{port}/{proto}"),
        None => format!("{host}:{port}"),
    }
}

/// 这个类型的规范值要不要由规则给的命名空间补前缀（裁决 V9）：`app_id` 与 `social_account` 写作
/// `<命名空间>:<标识>`，规则用静态属性 `namespace` 说明平台；原值自己带了命名空间（含冒号）时不动。
fn namespace_prefixed(
    entity_type: EntityType,
    attributes: &[AttributePair],
    value: &str,
) -> Option<String> {
    if !matches!(entity_type, EntityType::AppId | EntityType::SocialAccount) || value.contains(':')
    {
        return None;
    }
    attributes
        .iter()
        .find(|attribute| attribute.name == "namespace" && !attribute.value.is_empty())
        .map(|attribute| format!("{}:{value}", attribute.value))
}

/// 规范值（近邻锚点用）：算不出来（没有规则、需要指纹）就是没有。
fn canonical_value(
    entity_type: EntityType,
    value: &str,
    scope: &ScopeChoice,
    document_id: &str,
) -> Option<String> {
    canon::canonical(
        entity_type,
        &canon::CanonInput {
            raw: value,
            scope: scope.scope(document_id),
            worker_fingerprint: None,
        },
    )
    .ok()
}

/// 同名的属性不重复加。
fn push_attribute(list: &mut Vec<AttributePair>, name: &str, value: &str) {
    if !list.iter().any(|attribute| attribute.name == name) {
        list.push(AttributePair {
            name: name.to_string(),
            value: value.to_string(),
        });
    }
}

fn carry_bind_attributes(target: &mut CandidateMention, source: &CandidateMention) {
    let group = source
        .attributes
        .iter()
        .find(|attribute| attribute.name == "bind_group")
        .map(|attribute| attribute.value.clone());
    let role = source
        .attributes
        .iter()
        .find(|attribute| attribute.name == "bind_role")
        .map(|attribute| attribute.value.clone());
    carry_bind(target, group.as_deref(), role.as_deref());
}

fn carry_parent(target: &mut CandidateMention, parent: Option<&str>, nested_rel: Option<&str>) {
    if target.parent.is_none()
        && let Some(parent) = parent
    {
        target.parent = Some(parent.to_owned());
    }
    if let Some(nested_rel) = nested_rel {
        push_attribute(&mut target.attributes, "nested_rel", nested_rel);
    }
}

fn carry_structure(target: &mut CandidateMention, parent: Option<&str>, nested_rel: Option<&str>) {
    carry_parent(target, parent, nested_rel);
    let mut hint = support::read(&target.attributes).unwrap_or_default();
    hint.structure = true;
    support::write(&mut target.attributes, hint);
}

/// 绑定信息不丢：留下的提及没有 `bind_group` / `bind_role` 时从被丢掉的那条带过来。
fn carry_bind(target: &mut CandidateMention, bind_group: Option<&str>, bind_role: Option<&str>) {
    for (name, value) in [("bind_group", bind_group), ("bind_role", bind_role)] {
        if let Some(value) = value {
            push_attribute(&mut target.attributes, name, value);
        }
    }
}

fn structure_bound(
    parent: Option<&str>,
    nested_rel: Option<&str>,
    binding: (Option<&str>, Option<&str>),
) -> bool {
    parent.is_some() || nested_rel.is_some() || binding.0.is_some() || binding.1.is_some()
}

fn structure_ambiguous(
    old_parent: Option<&str>,
    old_nested_rel: Option<&str>,
    old_binding: (Option<&str>, Option<&str>),
    new_parent: Option<&str>,
    new_nested_rel: Option<&str>,
    new_binding: (Option<&str>, Option<&str>),
    prefer_nested: bool,
) -> bool {
    let different =
        old_parent != new_parent || old_nested_rel != new_nested_rel || old_binding != new_binding;
    different
        && !prefer_nested
        && structure_bound(old_parent, old_nested_rel, old_binding)
            == structure_bound(new_parent, new_nested_rel, new_binding)
}

/// 独立的严格子规则只有在唯一完整连接串的同一证据区间内才取得父链。
/// 关闭连接串规则时，账号和口令的独立提及仍能产出。
fn connection_children(
    drafts: &mut [Draft],
    rules: &[super::rule::CompiledRule],
    buffer: &[FedBlock],
) -> BTreeMap<usize, Span> {
    use EntityType as E;
    let rule = |draft: &Draft| draft.rule.map(|i| rules[i].reference.as_str());
    let mut parents = BTreeMap::<usize, BTreeMap<(u32, u32), usize>>::new();
    for (index, draft) in drafts.iter().enumerate() {
        if draft.entity_type == E::ConnectionString
            && draft.parts.is_empty()
            && !draft.partial
            && matches!(
                rule(draft),
                Some(
                    "clairmap.credential/cred.conn-jdbc"
                        | "clairmap.credential/cred.conn-jdbc-noport"
                        | "clairmap.credential/cred.conn-oracle-ezconnect"
                        | "clairmap.credential/cred.config-conn"
                )
            )
        {
            // 显式端口与缺省端口规则可能匹配同一区间，它们的父提及 ID 相同。
            parents
                .entry(draft.block)
                .or_default()
                .entry((draft.span.start, draft.span.end))
                .or_insert(index);
        }
    }
    let mut pending = BTreeMap::new();
    for index in 0..drafts.len() {
        let child = &drafts[index];
        if child.role != Role::Main || child.partial || !child.parts.is_empty() {
            continue;
        }
        let is_ezconnect = match rule(child) {
            Some("clairmap.system/sys.account-ezconnect-user") => true,
            Some(
                "clairmap.system/sys.account-jdbc-user"
                | "clairmap.credential/cred.conn-jdbc-query-password"
                | "clairmap.credential/cred.password-en",
            ) => false,
            _ => continue,
        };
        let Some(rows) = parents.get(&child.block).filter(|rows| rows.len() <= 64) else {
            continue;
        };
        let mut matching = rows.values().copied().filter(|&i| {
            let parent = &drafts[i];
            if child.span.end > parent.span.end {
                return false;
            }
            if is_ezconnect {
                rule(parent) == Some("clairmap.credential/cred.conn-oracle-ezconnect")
                    && parent.span.start == child.span.start
            } else {
                rule(parent) != Some("clairmap.credential/cred.conn-oracle-ezconnect")
                    && parent.span.start < child.span.start
                    && jdbc_parameter(&parent.value, child.entity_type).is_some_and(|value| {
                        (
                            parent.span.start + value.start,
                            parent.span.start + value.end,
                        ) == (child.span.start, child.span.end)
                    })
            }
        });
        let Some(parent) = matching.next().filter(|_| matching.next().is_none()) else {
            continue;
        };
        let span = drafts[parent].span;
        let parent_id = mention_id(
            &buffer[child.block].block_id,
            span,
            &[],
            E::ConnectionString,
        );
        let child = &mut drafts[index];
        child.parent_id = Some(parent_id);
        child.role = Role::Child;
        push_attribute(&mut child.attributes, "nested_rel", "part_of");
        pending.insert(index, span);
    }
    pending
}

fn jdbc_parameter(parent: &str, kind: EntityType) -> Option<Span> {
    let (scheme, _) = parent.split_once(':')?;
    if !scheme.eq_ignore_ascii_case("jdbc") {
        return None;
    }
    let (_, query) = parent
        .split_once("://")
        .and_then(|(_, body)| body.split_once('/'))
        .and_then(|(_, database)| database.split_once('?'))?;
    let mut offset = parent.len() - query.len();
    let mut matched = None;
    for param in query.split('&') {
        let start = offset;
        offset += param.len() + 1;
        let Some((key, value)) = param.split_once('=') else {
            continue;
        };
        let matches = match kind {
            EntityType::Account => ["user", "username", "user_name"]
                .iter()
                .any(|name| key.eq_ignore_ascii_case(name)),
            EntityType::Credential => key.eq_ignore_ascii_case("password"),
            _ => false,
        };
        if matches {
            if matched.is_some() || value.is_empty() {
                return None;
            }
            matched = Some(Span {
                start: u32::try_from(start + key.len() + 1).ok()?,
                end: u32::try_from(start + param.len()).ok()?,
            });
        }
    }
    matched
}

impl ExtractSession<'_> {
    /// 一个近邻单元（缓冲里的 `unit` 这一段）里的草稿收尾：定作用域、裸端口绑定，然后逐个产出。
    pub(crate) fn finalize_drafts(
        &mut self,
        mut drafts: Vec<Draft>,
        unit: &Range<usize>,
        neighbors: &Neighbors,
    ) -> Result<(), ExtractError> {
        if drafts.is_empty() {
            return Ok(());
        }
        self.check_deadline()?;
        let document_id = self.document_id.clone();
        let relaxed = self.rs.level != RelaxLevel::L0 && self.only.is_none();
        let connection_children = connection_children(&mut drafts, &self.rs.rules, &self.buffer);

        // 近邻里可以当主机或站点用的主提及。account 的系统标识只取全局主机键（裁决 V9）：
        // 不是全局主机键的主机、没有主机的裸端口不当系统标识，否则拿它当作用域的 account 会在规范化时被判不合法。
        // 锚点的系统标识只有 account（原文里没写系统）会去找，站点键只有 web_path 会去找：用不着就不算
        // （IP 密集的日志里几乎每个单元都有地址，逐个算主机键是白算）。
        let need_system = drafts.iter().any(|draft| {
            draft.entity_type == EntityType::Account && embedded_system(&draft.value).is_none()
        });
        let need_site = drafts
            .iter()
            .any(|draft| draft.entity_type == EntityType::WebPath);
        let mut anchors = Vec::new();
        for (index, draft) in drafts.iter().enumerate() {
            if relaxed {
                self.check_deadline()?;
            }
            if draft.role == Role::Child
                || draft.partial
                || draft.unbound
                || !matches!(
                    draft.entity_type,
                    EntityType::Ip
                        | EntityType::Domain
                        | EntityType::Url
                        | EntityType::Service
                        | EntityType::ConnectionString
                )
            {
                continue;
            }
            let block = &self.buffer[draft.block];
            let line = block.line_range(draft.span.start as usize);
            let assignment = dotted_assignment(&block.text[line.0..line.1]);
            // 域名等候选晚于作用域绑定才降噪。键名在此先退出锚点池。
            if assignment.is_some_and(|(_, value)| (draft.span.start as usize) < line.0 + value) {
                continue;
            }
            let config_prefix = assignment
                .filter(|(key, _)| need_system && endpoint_key(key))
                .map(|(key, _)| Box::<str>::from(key_prefix(key)));
            let host_key = || {
                (need_system || need_site)
                    .then(|| canon::host_key(&draft.value).ok())
                    .flatten()
            };
            let system_id = match draft.entity_type {
                EntityType::Ip | EntityType::Domain => host_key(),
                EntityType::Service if need_system => match service_host(&draft.value) {
                    Some(host) => match self.host_scope(host) {
                        scope @ ScopeChoice::Known(_) => canonical_value(
                            EntityType::Service,
                            service_endpoint(&draft.value),
                            &scope,
                            &document_id,
                        ),
                        _ => None,
                    },
                    None => None,
                },
                EntityType::Url | EntityType::ConnectionString
                    if need_system && config_prefix.is_some() =>
                {
                    service_host(&draft.value).and_then(|host| canon::host_key(host).ok())
                }
                _ => None,
            };
            let site = match draft.entity_type {
                EntityType::Domain
                    if need_site
                        && !noise::is_filename_like_domain(
                            &draft.value,
                            &block.text[line.0..line.1],
                        ) =>
                {
                    system_id.clone()
                }
                EntityType::Ip if need_site => system_id.clone(),
                EntityType::Url if need_site => canon::site_key(&draft.value).ok(),
                _ => None,
            };
            anchors.push(Anchor {
                draft: index,
                block: draft.block,
                line,
                span: draft.span,
                entity_type: draft.entity_type,
                system_id,
                site,
                config_prefix,
            });
        }

        // 作用域：service 取自己原文里的主机；account 的系统标识、web_path 的站点取自近邻；
        // 其余需要作用域的类型与定不了的，都是文档内未知。
        for draft in drafts.iter_mut() {
            if relaxed {
                self.check_deadline()?;
            }
            draft.scope = match draft.entity_type {
                EntityType::Service => match service_host(&draft.value) {
                    Some(host) => self.host_scope(host),
                    None => ScopeChoice::Unknown,
                },
                EntityType::Account => match embedded_system(&draft.value) {
                    // 原文自带 `@系统` 且是全局主机键：原文写明的优先于近邻锚点（裁决 V12）。
                    Some(system) => ScopeChoice::Known(system),
                    None if draft
                        .value
                        .rsplit_once('@')
                        .is_some_and(|(_, system)| system.contains(':')) =>
                    {
                        // 写明的服务不合法，不能借同一行里别的目标。
                        ScopeChoice::Unknown
                    }
                    None => config_account_system(draft, &anchors, &self.buffer[draft.block])
                        .unwrap_or_else(|| {
                            nearest_anchor(
                                draft,
                                &anchors,
                                unit,
                                neighbors,
                                &self.buffer,
                                |anchor| {
                                    anchor.system_id.is_some()
                                        && (anchor.block != draft.block
                                            || anchor.span.end <= draft.span.start
                                            || draft.span.end <= anchor.span.start)
                                },
                            )
                            .and_then(|anchor| anchors[anchor].system_id.clone())
                        })
                        .map_or(ScopeChoice::Unknown, ScopeChoice::Known),
                },
                EntityType::WebPath => {
                    match nearest_anchor(draft, &anchors, unit, neighbors, &self.buffer, |anchor| {
                        // 完整 URL 可以提供其路径的站点。路径内拆出的域名或 IP 不能提供站点。
                        anchor.site.is_some()
                            && (anchor.entity_type == EntityType::Url
                                || anchor.block != draft.block
                                || anchor.span.end <= draft.span.start
                                || draft.span.end <= anchor.span.start)
                    }) {
                        Some(anchor) => match anchors[anchor].site.clone() {
                            Some(site) => ScopeChoice::Known(site),
                            None => ScopeChoice::Unknown,
                        },
                        None => ScopeChoice::Unknown,
                    }
                }
                entity_type if is_scoped(entity_type) => ScopeChoice::Unknown,
                _ => ScopeChoice::NotScoped,
            };
        }

        // 裸端口：同一行、同一表行或同级键里有 IP 或域名时，另产出一条绑定后的 service
        // （主区间是端口，主机进附加区间；原来那条 unbound 提及照留）。
        let mut bound: Vec<Draft> = Vec::new();
        for index in 0..drafts.len() {
            if relaxed {
                self.check_deadline()?;
            }
            let draft = &drafts[index];
            if draft.entity_type != EntityType::Service || !draft.unbound || draft.partial {
                continue;
            }
            let Some(anchor) =
                nearest_anchor(draft, &anchors, unit, neighbors, &self.buffer, |anchor| {
                    matches!(anchor.entity_type, EntityType::Ip | EntityType::Domain)
                })
            else {
                continue;
            };
            let host = &drafts[anchors[anchor].draft];
            let Some((port, proto)) = bare_port(&draft.value) else {
                continue;
            };
            let value = compose_service(&host.value, port, proto);
            let scope = match service_host(&value) {
                Some(host) => self.host_scope(host),
                None => ScopeChoice::Unknown,
            };
            let mut attributes = draft.attributes.clone();
            attributes.retain(|attribute| attribute.name != "unbound");
            let mut parts = draft.parts.clone();
            parts.push(MentionPart {
                block_id: self.buffer[host.block].block_id.clone(),
                span: host.span,
            });
            let mut raw = draft.raw.clone();
            raw.push('\t');
            raw.push_str(&host.raw);
            bound.push(Draft {
                rule: draft.rule,
                block: draft.block,
                span: draft.span,
                parts,
                raw,
                value,
                entity_type: EntityType::Service,
                attributes,
                description: None,
                common_record: false,
                parent: None,
                parent_id: None,
                role: Role::Bound,
                confidence: draft.confidence,
                partial: false,
                unbound: false,
                bind_group: draft.bind_group.clone(),
                bind_role: draft.bind_role.clone(),
                scope,
            });
        }
        drafts.extend(bound);

        // 逐个产出（草稿按值交出去，不再复制属性、原文与附加区间）；父提及没有留下来的嵌套提及也不留。
        let count = drafts.len();
        let mut kept: Vec<bool> = Vec::with_capacity(count);
        let mut deferred = Vec::new();
        for (index, draft) in drafts.into_iter().enumerate() {
            if relaxed {
                self.check_deadline()?;
            }
            if let Some(&parent) = connection_children.get(&index) {
                deferred.push((parent, draft));
                kept.push(false);
                continue;
            }
            if draft.parent.is_some_and(|parent| !kept[parent]) {
                kept.push(false);
                continue;
            }
            kept.push(self.emit_draft(draft)?);
            if self.stopped != Stop::Running {
                kept.extend(std::iter::repeat_n(false, count - kept.len()));
                break;
            }
        }
        for (span, draft) in deferred {
            // 同跨度的两条父规则去重后只保留一条，核对的是共同的父 ID。
            let parent = MentionKey::new(
                &self.buffer[draft.block].block_id,
                span,
                &[],
                EntityType::ConnectionString,
            );
            if self.stopped == Stop::Running && self.index.contains_key(&parent) {
                self.emit_draft(draft)?;
            }
        }
        Ok(())
    }

    /// 主机键：是全局主机键就是已知作用域，不是（短主机名、localhost、回环、0.0.0.0 之类）
    /// 就是文档内未知，不因此丢掉提及（裁决 V9）。
    fn host_scope(&self, host: &str) -> ScopeChoice {
        match canon::host_key(host) {
            Ok(key) => ScopeChoice::Known(key),
            Err(_) => ScopeChoice::Unknown,
        }
    }

    /// 把一条草稿收尾成候选提及并登记。返回它有没有留下来。
    /// 裸值候选独立收尾：与旧候选重叠时留旧候选；新匹配只有实际留下后才占用区间。
    pub(super) fn finish_supplemental(
        &mut self,
        drafts: Vec<Draft>,
        first_legacy: usize,
    ) -> Result<(), ExtractError> {
        if drafts.is_empty() {
            return Ok(());
        }
        let mut occupied = BTreeMap::<String, Vec<(u32, u32)>>::new();
        for mention in &self.mentions[first_legacy..] {
            occupied
                .entry(mention.block_id.clone())
                .or_default()
                .push((mention.span.start, mention.span.end));
            for part in &mention.parts {
                occupied
                    .entry(part.block_id.clone())
                    .or_default()
                    .push((part.span.start, part.span.end));
            }
        }
        for ranges in occupied.values_mut() {
            ranges.sort_unstable();
            let mut end = 0;
            for range in ranges {
                end = end.max(range.1);
                range.1 = end;
            }
        }
        let overlaps = |block: &str, span: Span| {
            occupied.get(block).is_some_and(|ranges| {
                let i = ranges.partition_point(|range| range.0 < span.end);
                i > 0 && ranges[i - 1].1 > span.start
            })
        };
        let mut accepted_end = BTreeMap::<String, u32>::new();
        for (i, draft) in drafts.into_iter().enumerate() {
            if i % 256 == 0 {
                self.check_deadline()?;
            }
            let block = self.buffer[draft.block].block_id.clone();
            if overlaps(&block, draft.span)
                || accepted_end
                    .get(&block)
                    .is_some_and(|&end| end > draft.span.start)
            {
                continue;
            }
            let end = draft.span.end;
            if self.emit_draft(draft)? {
                accepted_end.insert(block, end);
            }
        }
        Ok(())
    }

    pub(crate) fn emit_draft(&mut self, mut draft: Draft) -> Result<bool, ExtractError> {
        if self.stopped != Stop::Running {
            return Ok(false);
        }
        let supplemental = draft.rule.is_some_and(|index| {
            self.rs.rules[index].reference == assignment::UNQUOTED_PASSWORD_RULE
        });
        // 多留一条，让单独达到上限的补录也能在汇总时报告截断。
        if supplemental && (draft.partial || self.supplemental.len() > self.max_mentions) {
            return Ok(false);
        }
        let common = draft.common_record;
        // 多留一条通过检查的补录，供收尾判断是否截断。
        if common && self.common_mentions.len() > self.max_mentions {
            return Ok(false);
        }
        if !supplemental && !common && self.mentions.len() >= self.max_mentions {
            self.truncated = true;
            self.stopped = Stop::Truncated;
            return Ok(false);
        }
        self.stats.candidates += 1;
        let block = &self.buffer[draft.block];
        let text = block.text.as_str();
        let from = (draft.span.start as usize).min(text.len());
        let (line_start, line_end) = block.line_range(from);
        let (line_start, line_end) = if common {
            // 新写法已在匹配时核对边界，后续降噪只取值附近，避免一行很多处时反复扫描整行。
            let start = ceil_char_boundary(text, from.saturating_sub(256));
            let end = floor_char_boundary(text, (draft.span.end as usize).saturating_add(256));
            (line_start.max(start), line_end.min(end))
        } else {
            (line_start, line_end)
        };
        let (line, occurrence) = if supplemental {
            let start = draft.span.start as usize;
            let left = super::util::ceil_char_boundary(
                text,
                start
                    .saturating_sub(assignment::CONTEXT_LIMIT)
                    .max(line_start),
            );
            let end = (draft.span.end as usize).min(line_end);
            let right = super::util::floor_char_boundary(
                text,
                end.saturating_add(assignment::CONTEXT_LIMIT).min(line_end),
            );
            (&text[left..right], Some((start - left, end - left)))
        } else {
            (&text[line_start..line_end], None)
        };
        let prose = if common {
            Some(super::prose::Evidence {
                role: if draft.entity_type == EntityType::Account {
                    "account"
                } else {
                    "credential"
                },
                anchor: from.saturating_sub(line_start),
                system: None,
                reuse_anchor: None,
            })
        } else if !supplemental
            && matches!(block.kind, BlockKind::Paragraph)
            && draft.role == Role::Main
            && draft.parts.is_empty()
            && draft.span.end as usize <= line_end
            && (draft.entity_type != EntityType::Credential
                || draft
                    .attributes
                    .iter()
                    .any(|attr| attr.name == "credential_kind" && attr.value == "password"))
        {
            super::prose::evidence(
                &text[line_start..line_end],
                (
                    (draft.span.start as usize).saturating_sub(line_start),
                    draft.span.end as usize - line_start,
                ),
                draft.entity_type,
            )
        } else {
            None
        };
        if let Some(record) = &prose
            && draft.entity_type == EntityType::Account
            && !draft.common_record
        {
            draft.scope = record.scope();
        }
        if draft.entity_type == EntityType::PasswordHash
            && (block
                .key
                .as_deref()
                .is_some_and(noise::is_signing_fingerprint_label)
                || text
                    .get(line_start..draft.span.start as usize)
                    .is_some_and(noise::is_signing_fingerprint_label))
        {
            self.stats.suppressed += 1;
            return Ok(false);
        }
        if draft.entity_type == EntityType::Credential
            && matches!(block.kind, BlockKind::Code { .. })
            && draft.attributes.iter().any(|attribute| {
                attribute.name == "credential_kind" && attribute.value == "password"
            })
        {
            let hash = is_sql_code(&block.kind)
                && draft.parts.is_empty()
                && sql_password_hash(
                    &text[line_start..line_end],
                    draft.span.start as usize - line_start..draft.span.end as usize - line_start,
                );
            if hash
                || if let Some((start, _)) = occurrence {
                    code_password_example(&line[..start])
                } else {
                    text.get(line_start..draft.span.start as usize)
                        .is_some_and(code_password_example)
                }
            {
                self.stats.suppressed += 1;
                return Ok(false);
            }
        }
        // 降噪过滤器（EXT-008）：排除表的条目来自生效的词典，其余过滤器只看类型、原文、行与块的种类。
        if draft.entity_type == EntityType::Account
            && draft.rule.is_some_and(|index| {
                self.rs.rules[index].reference == "clairmap.system/sys.account-label"
            })
            && text
                .get(draft.span.end as usize..line_end)
                .is_some_and(|after| account_quantity(&draft.value, after))
        {
            self.stats.suppressed += 1;
            return Ok(false);
        }
        let field_span = draft.parent_id.is_none()
            && text.get(draft.span.start as usize..draft.span.end as usize)
                == Some(block.trimmed());
        let whole_field = field_span && draft.parts.is_empty();
        let password_cell =
            whole_field && draft.entity_type == EntityType::Credential && is_password_cell(block);

        // 降噪过滤器（EXT-008）：口令说明只在已识别的整格口令里判定。
        let password_note = password_cell
            && noise::PLACEHOLDER.judge_password_cell(&draft.value) == NoiseVerdict::Example;
        let mut example = password_note
            || occurrence.is_some_and(|(start, _)| assignment::explicit_example(&line[..start]));
        let mut annotations: Vec<AttributePair> = Vec::new();
        for filter in noise::filters() {
            let context = NoiseContext {
                entity_type: draft.entity_type,
                value: &draft.value,
                line,
                occurrence,
                block_kind: &block.kind,
                exclusions: self.rs.dicts.exclusions(),
            };
            match filter.judge(&context) {
                NoiseVerdict::Keep => {}
                NoiseVerdict::Suppress => {
                    self.stats.suppressed += 1;
                    return Ok(false);
                }
                NoiseVerdict::Example => example = true,
                NoiseVerdict::Annotate { name, value } => annotations.push(AttributePair {
                    name: name.to_string(),
                    value: value.to_string(),
                }),
            }
        }
        let hidden = block.hidden;
        let origin = block.origin;
        let block_confidence = block.confidence;
        let block_seq = block.seq;
        let block_id = block.block_id.clone();

        // 文件名里的掩码字符属于说明，整格仍保留为示例。
        let partial = draft.partial && !password_note;
        let canonical_input: Cow<'_, str> = if draft.entity_type == EntityType::Service {
            Cow::Owned(service_endpoint(&draft.value).to_string())
        } else if draft.entity_type == EntityType::Account
            && draft.value.contains('%')
            && draft.rule.is_some_and(|index| {
                self.rs.rules[index].reference == "clairmap.system/sys.account-jdbc-user"
            })
        {
            let Some(decoded) = decode_percent(&draft.value).filter(|value| {
                value
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_.@\\-".contains(&byte))
            }) else {
                self.stats.dropped_invalid += 1;
                return Ok(false);
            };
            Cow::Owned(decoded)
        } else if draft.entity_type == EntityType::Credential
            && let Some(decoded) =
                url_component_secret(block, line_start, draft.span.start as usize, &draft.value)
        {
            // URL 里的口令按 URL 编码写（`password=rT3%40…`）：规范值取解码后的原值，区间仍是原文。
            Cow::Owned(decoded)
        } else {
            namespace_prefixed(draft.entity_type, &draft.attributes, &draft.value)
                .map(Cow::Owned)
                .unwrap_or(Cow::Borrowed(&draft.value))
        };
        let mut normalized: Option<String> = None;
        let mut canon_v = None;
        let mut pending_key = false;
        if !partial {
            if is_key_type(draft.entity_type) {
                // 密钥类型的规范值等指纹：登记到会话结束时再算。
                pending_key = true;
            } else {
                match canon::canonical(
                    draft.entity_type,
                    &canon::CanonInput {
                        raw: &canonical_input,
                        scope: draft.scope.scope(&self.document_id),
                        worker_fingerprint: None,
                    },
                ) {
                    Ok(value) => {
                        normalized = Some(value);
                        canon_v = Some(CANON_VERSION);
                    }
                    Err(CanonError::NotDeterministic | CanonError::NeedsWorker) => {}
                    Err(CanonError::Invalid | CanonError::TooLong | CanonError::ContainsNul) => {
                        self.stats.dropped_invalid += 1;
                        return Ok(false);
                    }
                }
            }
        }
        // 示例值：比较规范值，没有规范值比原文。
        if self
            .rs
            .examples
            .is_example(draft.entity_type, normalized.as_deref(), &draft.value)
        {
            example = true;
        }
        use super::structure::{RECORD_GROUP, RECORD_LABEL, RECORD_ROLE};
        let mut attributes = std::mem::take(&mut draft.attributes);
        attributes.retain(|a| {
            !matches!(a.name.as_str(), RECORD_GROUP | RECORD_ROLE | RECORD_LABEL)
                && a.name != super::prose::REUSES
                && !super::confidence::is_internal(&a.name)
                && a.name != support::BARE_ASSIGNMENT
        });
        let bound_port = field_span && draft.role == Role::Bound && draft.parts.len() == 1;
        let field = block.field.as_ref().filter(|_| whole_field || bound_port);
        let config = block.config.as_ref().filter(|_| whole_field || bound_port);
        let record = field.and_then(|field| field.evidence(draft.entity_type));
        let config_role = config.and_then(|field| Some((field, field.role(draft.entity_type)?)));
        let description = draft.description.take().or_else(|| {
            if self.rs.level != RelaxLevel::L0
                || !whole_field
                || draft.entity_type != EntityType::Account
            {
                return None;
            }
            field?.description.clone()
        });
        if let Some(record) = record.filter(|r| whole_field || r[1].1 == "port") {
            for (name, value) in record {
                push_attribute(&mut attributes, name, value);
            }
        }
        if let Some((field, role)) = config_role.filter(|(_, role)| whole_field || *role == "port")
        {
            push_attribute(&mut attributes, RECORD_GROUP, &field.group);
            push_attribute(&mut attributes, RECORD_ROLE, role);
        }
        if let Some(record) = &prose {
            let group = |at| {
                super::matching::bind_group_id(
                    &self.document_id,
                    Some(&block_id),
                    &format!("prose:{}", line_start + at),
                )
            };
            let id = if common {
                super::matching::bind_group_id(
                    &self.document_id,
                    Some(&block_id),
                    &format!("credential:{}", from),
                )
            } else {
                group(record.anchor)
            };
            push_attribute(&mut attributes, RECORD_GROUP, &id);
            push_attribute(&mut attributes, RECORD_ROLE, record.role);
            if let Some(at) = record.reuse_anchor {
                push_attribute(&mut attributes, super::prose::REUSES, &group(at));
            }
        }
        let proxy_url_service = block.config.as_ref().filter(|field| {
            draft.entity_type == EntityType::Service
                && draft.parent_id.is_some()
                && matches!(
                    field.role(EntityType::Service),
                    Some("proxy_listener" | "proxy_upstream")
                )
                && attributes
                    .iter()
                    .any(|a| a.name == "nested_rel" && a.value == "served_by")
        });
        if let Some(field) = proxy_url_service {
            push_attribute(&mut attributes, RECORD_GROUP, &field.group);
            push_attribute(&mut attributes, RECORD_ROLE, "proxy_url_service");
        }
        let apk_role = block
            .apk_role
            .filter(|(kind, _)| whole_field && *kind == draft.entity_type);
        if let Some((_, role)) = apk_role {
            let group = super::matching::bind_group_id(&self.document_id, None, "android-apk");
            push_attribute(&mut attributes, RECORD_GROUP, &group);
            push_attribute(&mut attributes, RECORD_ROLE, role);
        }
        for annotation in annotations {
            // 排除表是明示的数据：它给的标注覆盖规则给的同类属性（公共 DNS 的 scope = special 覆盖通用规则的 public）。
            attributes.retain(|attribute| attribute.name != annotation.name);
            push_attribute(&mut attributes, &annotation.name, &annotation.value);
        }
        // 平台注册表与平台自有域名（D97 第 1、4 点；s8-b2）：对上的标识格式补 provider / id_kind / platform，
        // 平台自有域名下的主机类提及标 scope = platform_owned。只加属性，规范值与提及 ID 不读它们；
        // 规则自己写的同名属性优先。
        for (name, value) in self.rs.dicts.annotate(draft.entity_type, &draft.value) {
            push_attribute(&mut attributes, name, &value);
        }
        if draft.unbound {
            push_attribute(&mut attributes, "unbound", "true");
        }
        if partial {
            push_attribute(&mut attributes, "partial", "true");
        }
        if example {
            push_attribute(&mut attributes, "example", "true");
        }
        if let Some(group) = &draft.bind_group {
            push_attribute(&mut attributes, "bind_group", group);
        }
        if let Some(role) = &draft.bind_role {
            push_attribute(&mut attributes, "bind_role", role);
        }
        if let Some(reason) = hidden {
            push_attribute(&mut attributes, "hidden", hidden_reason_name(reason));
        }
        if origin == TextOrigin::Ocr {
            push_attribute(&mut attributes, "origin", "ocr");
        }
        let cap = example.then_some(EXAMPLE_CONFIDENCE_CAP);
        if supplemental {
            push_attribute(&mut attributes, support::BARE_ASSIGNMENT, "true");
        }
        let signals = field
            .filter(|_| whole_field && record.is_some())
            .map(|field| field.signals)
            .or_else(|| {
                config_role
                    .filter(|_| whole_field)
                    .and_then(|(field, _)| field.signals(&draft.value))
            });
        let mut confidence = if !partial
            && !draft.unbound
            && let Some(signals) = signals
        {
            let already_weighted = draft.rule.is_some_and(|index| {
                let rule = &self.rs.rules[index];
                !rule.validators.is_empty()
                    || rule.min_entropy.is_some()
                    || draft.entity_type == EntityType::Account
            });
            signals.fuse(draft.confidence, already_weighted, cap, &mut attributes)
        } else {
            let score = cap.map_or(draft.confidence, |limit| draft.confidence.min(limit));
            super::confidence::plain(
                draft.rule.map(|index| &self.rs.rules[index]),
                !partial && draft.role != Role::Child,
                draft.confidence,
                score,
                &mut attributes,
            );
            score
        };
        if origin == TextOrigin::Ocr
            && let Some(factor) = block_confidence
        {
            let before = confidence;
            confidence *= factor;
            super::confidence::after_ocr(&mut attributes, before, confidence);
        }
        let (rule, pack_version) = match draft.rule {
            Some(rule) => (
                self.rs.rules[rule].reference.clone(),
                self.rs.rules[rule].pack_version.clone(),
            ),
            None => (EXTERNAL_REF_RULE.to_string(), String::new()),
        };
        // 去重的键不算 SHA-256：重复的候选不必算提及 ID，留下的才在登记时算。
        let key = MentionKey::new(&block_id, draft.span, &draft.parts, draft.entity_type);
        let parts = std::mem::take(&mut draft.parts);
        let bind_group = attributes
            .iter()
            .find(|attribute| attribute.name == "bind_group")
            .map(|attribute| attribute.value.clone());
        let bind_role = attributes
            .iter()
            .find(|attribute| attribute.name == "bind_role")
            .map(|attribute| attribute.value.clone());
        let nested_rel = attributes
            .iter()
            .find(|attribute| attribute.name == "nested_rel")
            .map(|attribute| attribute.value.clone());
        let confidence = confidence.clamp(0.0, 1.0);
        let mut hint = support::from_match(
            draft.entity_type,
            &draft.value,
            block
                .key
                .as_deref()
                .or_else(|| field.and_then(|field| field.key())),
            &text[line_start..line_end],
            (draft.span.start as usize).saturating_sub(line_start),
            draft.rule.map(|index| &self.rs.rules[index]),
        );
        if supplemental
            && matches!(block.kind, BlockKind::Paragraph | BlockKind::Code { .. })
            && draft.value.bytes().all(|b| b.is_ascii_digit())
        {
            hint.low_entropy = false;
        }
        // 父链或角色标记也须证明来自当前引擎，而不是旧的混合载荷。
        hint.structure |= draft.parent_id.is_some()
            || draft.bind_group.is_some()
            || record.is_some()
            || config_role.is_some()
            || prose.is_some()
            || apk_role.is_some();
        if draft.entity_type == EntityType::WebPath && matches!(draft.scope, ScopeChoice::Unknown) {
            hint.unsupported |= !hint.structure && draft.parent_id.is_none();
        }
        support::write(&mut attributes, hint);
        let parent_id = draft.parent_id.clone();
        let extra_id = (supplemental || common)
            .then(|| mention_id(&block_id, draft.span, &parts, draft.entity_type));
        let pending = pending_key.then(|| (canonical_input.into_owned(), draft.scope.clone()));
        let build = move |id, rule| CandidateMention {
            id,
            block_id,
            span: draft.span,
            parts,
            entity_type: draft.entity_type,
            raw: std::mem::take(&mut draft.raw),
            normalized,
            canon_v,
            rule,
            pack_version,
            confidence,
            attributes,
            description: None,
            example,
            partial,
            unbound: draft.unbound,
            parent: draft.parent_id.take(),
        };
        if let Some(id) = extra_id {
            if supplemental {
                self.supplemental.push(build(id, rule));
            } else {
                self.common_mentions.push(build(id, rule));
            }
            return Ok(true);
        }
        let inserted = self.insert_mention(
            key,
            confidence,
            rule,
            (bind_group.as_deref(), bind_role.as_deref()),
            (
                hint,
                parent_id,
                nested_rel,
                proxy_url_service.is_some(),
                description,
            ),
            build,
        );
        if let Some(at) = inserted {
            if let Some((value, scope)) = pending {
                // 这条留下了（新插入，或者替换了同一 ID 的旧提及）：它待算的规范值登记在会话结束时处理。
                // 同一下标可能登记多次（替换），不去重：结束时取最后一次，比每次登记都扫一遍登记表便宜。
                self.pending_keys.push(PendingKey {
                    mention: at,
                    block_seq,
                    entity_type: draft.entity_type,
                    value,
                    scope,
                });
            }
            Ok(true)
        } else {
            // 作为重复丢掉：留下的那条已经有自己的记录。
            Ok(true)
        }
    }

    /// 同一 ID 只留一条：置信度高的，相同时规则引用字典序小的；绑定信息从被丢掉的那条带过来。
    /// 提及由 `build` 按（提及 ID、规则引用）构造：留下的与替换旧提及的才构造，作为重复丢掉的不构造。
    /// 返回这条提及在 `mentions` 里的下标；作为重复丢掉时返回 `None`。
    pub(crate) fn insert_mention(
        &mut self,
        key: MentionKey,
        confidence: f32,
        rule: String,
        binding: (Option<&str>, Option<&str>),
        evidence: (
            support::Hint,
            Option<String>,
            Option<String>,
            bool,
            Option<Box<super::xref::AccountDescription>>,
        ),
        build: impl FnOnce(String, String) -> CandidateMention,
    ) -> Option<usize> {
        let (hint, parent, nested_rel, proxy_url_service, description) = evidence;
        match self.index.get(&key) {
            Some(&at) => {
                self.stats.duplicates += 1;
                let old = &self.mentions[at];
                let binding_of = |name| {
                    old.attributes
                        .iter()
                        .find(|a| a.name == name)
                        .map(|a| a.value.as_str())
                };
                let old_binding = (binding_of("bind_group"), binding_of("bind_role"));
                let old_parent = old.parent.clone();
                let old_nested_rel = binding_of("nested_rel").map(str::to_owned);
                let new_nested_rel = nested_rel.as_deref();
                let old_bound = structure_bound(
                    old_parent.as_deref(),
                    old_nested_rel.as_deref(),
                    old_binding,
                );
                let new_bound = structure_bound(parent.as_deref(), new_nested_rel, binding);
                let old_proxy_url =
                    binding_of(super::structure::RECORD_ROLE) == Some("proxy_url_service");
                const URL: &str = "clairmap.network/net.url";
                const FALLBACK: &str = "clairmap.credential/cred.url-userinfo-password";
                const GITLAB: &str = "clairmap.credential/cred.token-gitlab";
                let same_userinfo = key.entity_type == EntityType::Credential
                    && binding == (None, None)
                    && old_binding == (None, None)
                    && [URL, FALLBACK, GITLAB].contains(&old.rule.as_str())
                    && [URL, FALLBACK, GITLAB].contains(&rule.as_str());
                let gitlab_token = same_userinfo
                    && (rule == GITLAB
                        || old.rule == GITLAB
                        || binding_of("credential_kind") == Some("token"));
                // 反代字段中的普通主机端口命中与 URL 子项可以共用已核实的父链。
                let prefer_nested = match (old_proxy_url, proxy_url_service) {
                    (true, false) if parent.is_none() && binding == (None, None) => Some(false),
                    (false, true) if old.parent.is_none() && old_binding == (None, None) => {
                        Some(true)
                    }
                    _ if same_userinfo => {
                        // 同一 userinfo 区间的独立证据可以补足类型，父链仍取已校验 URL。
                        match (old.rule.as_str(), rule.as_str()) {
                            (URL, FALLBACK | GITLAB)
                                if old.parent.is_some() && parent.is_none() =>
                            {
                                Some(false)
                            }
                            (FALLBACK | GITLAB, URL)
                                if old.parent.is_none() && parent.is_some() =>
                            {
                                Some(true)
                            }
                            _ => None,
                        }
                    }
                    _ => None,
                };
                let keep_new = prefer_nested.unwrap_or_else(|| {
                    match confidence.partial_cmp(&old.confidence) {
                        Some(Ordering::Greater) => true,
                        Some(Ordering::Equal) => rule < old.rule,
                        _ => false,
                    }
                });
                let ambiguous = support::read(&old.attributes)
                    .is_some_and(|old_hint| old_hint.ambiguous)
                    || structure_ambiguous(
                        old_parent.as_deref(),
                        old_nested_rel.as_deref(),
                        old_binding,
                        parent.as_deref(),
                        new_nested_rel,
                        binding,
                        prefer_nested.is_some(),
                    );
                if keep_new {
                    let id = self.mentions[at].id.clone();
                    let mut mention = build(id, rule);
                    mention.description =
                        description.or_else(|| self.mentions[at].description.take());
                    let old = std::mem::replace(&mut self.mentions[at], mention);
                    carry_bind_attributes(&mut self.mentions[at], &old);
                    if old_bound && !new_bound && prefer_nested.is_none() {
                        carry_structure(
                            &mut self.mentions[at],
                            old_parent.as_deref(),
                            old_nested_rel.as_deref(),
                        );
                    }
                } else {
                    carry_bind(&mut self.mentions[at], binding.0, binding.1);
                    if new_bound && !old_bound && prefer_nested.is_none() {
                        carry_structure(&mut self.mentions[at], parent.as_deref(), new_nested_rel);
                    }
                    if self.mentions[at].description.is_none() {
                        self.mentions[at].description = description;
                    }
                }
                if gitlab_token {
                    let attributes = &mut self.mentions[at].attributes;
                    attributes.retain(|attribute| attribute.name != "credential_kind");
                    push_attribute(attributes, "credential_kind", "token");
                }
                if ambiguous {
                    let mut hint = support::read(&self.mentions[at].attributes).unwrap_or(hint);
                    hint.ambiguous = true;
                    support::write(&mut self.mentions[at].attributes, hint);
                }
                // 只要父支持存在，就保留子候选。混合父载荷会在派生层拒绝，不删提及。
                keep_new.then_some(at)
            }
            None => {
                let id = mention_id(
                    &key.block_id,
                    Span {
                        start: key.start,
                        end: key.end,
                    },
                    &draft_parts(&key.parts),
                    key.entity_type,
                );
                let mut mention = build(id, rule);
                mention.description = description;
                self.index.insert(key, self.mentions.len());
                self.mentions.push(mention);
                Some(self.mentions.len() - 1)
            }
        }
    }
}

fn ends_with_sql_words(text: &str, words: &[&str]) -> bool {
    let mut tokens = text.split_ascii_whitespace().rev();
    words.iter().rev().all(|word| {
        tokens
            .next()
            .is_some_and(|token| token.eq_ignore_ascii_case(word))
    })
}

fn is_sql_code(kind: &BlockKind) -> bool {
    matches!(kind, BlockKind::Code { language: Some(language) } if language == "sql")
}

/// SQL 语句里的哈希限定词与完整字面量。通用规则可能只捕获到 0x 哈希的前缀。
fn sql_password_hash(line: &str, span: Range<usize>) -> bool {
    let (Some(prefix), Some(value)) = (line.get(..span.start), line.get(span.start..)) else {
        return false;
    };
    if let Some(clause) = prefix.trim_ascii_end().strip_suffix('=') {
        return ends_with_sql_words(clause, &["PASSWORD"]) && sql_server_hash(value, span.len());
    }
    let Some(clause) = prefix.strip_suffix('\'') else {
        return false;
    };
    let Some((digest, tail)) = value
        .strip_prefix('*')
        .and_then(|value| value.split_once('\''))
    else {
        return false;
    };
    span.len() == 1 + digest.len()
        && digest.len() == 40
        && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
        && !tail.starts_with('\'')
        && ends_with_sql_words(clause, &["IDENTIFIED", "BY", "PASSWORD"])
}

fn sql_server_hash(value: &str, captured_len: usize) -> bool {
    let Some(binary) = value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
    else {
        return false;
    };
    let digits = binary.bytes().take_while(u8::is_ascii_hexdigit).count();
    let rest = &binary[digits..];
    let tail = rest.trim_ascii_start();
    digits > 0
        && digits.is_multiple_of(2)
        && captured_len <= digits + 2
        && tail.len() < rest.len()
        && tail
            .get(..6)
            .is_some_and(|word| word.eq_ignore_ascii_case("HASHED"))
        && (matches!(
            tail.as_bytes().get(6),
            None | Some(b' ' | b'\t' | b'\r' | b';' | b',')
        ) || tail[6..].starts_with("--")
            || tail[6..].starts_with("/*"))
}

/// 函数声明的默认入参与明确命名的测试夹具不作为披露语句。
fn code_password_example(prefix: &str) -> bool {
    let prefix = prefix.trim_start();
    if [
        "def ",
        "async def ",
        "fn ",
        "pub fn ",
        "func ",
        "function ",
        "async function ",
    ]
    .iter()
    .any(|declaration| prefix.starts_with(declaration))
        && prefix
            .rsplit_once('(')
            .is_some_and(|(_, parameters)| !parameters.contains(')'))
    {
        return true;
    }
    let lhs = prefix.split_once('=').map_or(prefix, |(lhs, _)| lhs);
    lhs.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .any(|token| {
            let token = token.to_ascii_lowercase();
            token == "fixture"
                || [
                    "fixture_",
                    "mock_",
                    "example_",
                    "test_password",
                    "test_passwd",
                ]
                .iter()
                .any(|part| token.starts_with(part))
        })
}

/// 去重的键：提及 ID 的输入（块 ID、主区间、按顺序的附加区间、类型）。先按它查，重复的候选不算 SHA-256。
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct MentionKey {
    pub block_id: Box<str>,
    pub start: u32,
    pub end: u32,
    pub parts: Vec<(Box<str>, u32, u32)>,
    pub entity_type: EntityType,
}

impl MentionKey {
    pub(crate) fn new(
        block_id: &str,
        span: Span,
        parts: &[MentionPart],
        entity_type: EntityType,
    ) -> Self {
        Self {
            block_id: block_id.into(),
            start: span.start,
            end: span.end,
            parts: parts
                .iter()
                .map(|part| {
                    (
                        part.block_id.as_str().into(),
                        part.span.start,
                        part.span.end,
                    )
                })
                .collect(),
            entity_type,
        }
    }
}

/// 键里的附加区间换回契约的 `MentionPart`（只在算提及 ID 时用）。
fn draft_parts(parts: &[(Box<str>, u32, u32)]) -> Vec<MentionPart> {
    parts
        .iter()
        .map(|(block_id, start, end)| MentionPart {
            block_id: block_id.to_string(),
            span: Span {
                start: *start,
                end: *end,
            },
        })
        .collect()
}

/// 离草稿最近的锚点：先找同一块的同一路行里最近的（一样近取先出现的），再按近邻的范围找
/// （同一表行按列距、同级键按先后），取那块里的第一个锚点。
fn nearest_anchor(
    draft: &Draft,
    anchors: &[Anchor],
    unit: &Range<usize>,
    neighbors: &Neighbors,
    buffer: &[FedBlock],
    accept: impl Fn(&Anchor) -> bool,
) -> Option<usize> {
    let line = buffer[draft.block].line_range(draft.span.start as usize);
    let distance = |anchor: &Anchor| {
        if anchor.span.end <= draft.span.start {
            draft.span.start - anchor.span.end
        } else {
            anchor.span.start.saturating_sub(draft.span.end)
        }
    };
    let mut best: Option<(u32, usize)> = None;
    for (index, anchor) in anchors.iter().enumerate() {
        if !accept(anchor) || anchor.block != draft.block || anchor.line != line {
            continue;
        }
        let key = distance(anchor);
        if best.is_none_or(|(best_key, _)| key < best_key) {
            best = Some((key, index));
        }
    }
    if let Some((_, index)) = best {
        return Some(index);
    }
    let column_of = |block: usize| match &buffer[block].kind {
        BlockKind::TableCell { column, .. } => Some(*column),
        _ => None,
    };
    let mut others: Vec<usize> = Vec::new();
    for block in unit.clone() {
        if block == draft.block || !unit.contains(&block) {
            continue;
        }
        match neighbors {
            Neighbors::None => break,
            Neighbors::Row => {
                if column_of(block).is_some() {
                    others.push(block);
                }
            }
            Neighbors::Keys => {
                if buffer[block].key.is_some() {
                    others.push(block);
                }
            }
        }
    }
    match neighbors {
        Neighbors::Row => {
            let column = column_of(draft.block)?;
            others.sort_by_key(|block| {
                let other = column_of(*block)?;
                Some((other.abs_diff(column), other))
            });
        }
        Neighbors::Keys => others.sort_by_key(|block| block.abs_diff(draft.block)),
        Neighbors::None => {}
    }
    others.into_iter().find_map(|block| {
        anchors
            .iter()
            .position(|anchor| accept(anchor) && anchor.block == block)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_draft_service_host_bare_port_and_namespace() {
        assert_eq!(service_host("192.0.2.10:8080"), Some("192.0.2.10"));
        assert_eq!(service_host("example.com:8443/tcp"), Some("example.com"));
        assert_eq!(service_host("[2001:db8::1]:443"), Some("2001:db8::1"));
        assert_eq!(service_host("https://example.com"), Some("example.com"));
        assert_eq!(service_host("ftp://192.0.2.7:21/pub"), Some("192.0.2.7"));
        assert_eq!(service_host("db01:3306"), Some("db01"));
        assert_eq!(service_host("2001:db8::1"), Some("2001:db8::1"));
        assert_eq!(service_host("8080"), None, "裸端口没有主机");
        assert_eq!(service_host("53/udp"), None);
        assert_eq!(service_host(":8080"), None);
        assert_eq!(service_endpoint("8080"), "8080");
        assert_eq!(service_endpoint("53/udp"), "53/udp");
        assert_eq!(service_endpoint("192.0.2.10:8080"), "8080");
        assert_eq!(service_endpoint("example.com:8443/tcp"), "8443/tcp");
        assert_eq!(service_endpoint("[2001:db8::1]:443"), "443");
        assert_eq!(service_endpoint("ftp://u@192.0.2.7:21/pub"), "21");
        assert_eq!(
            service_endpoint("https://example.com"),
            "https://example.com"
        );
        assert_eq!(service_endpoint("2001:db8::1"), "2001:db8::1");
        assert_eq!(bare_port("8080"), Some(("8080", None)));
        assert_eq!(bare_port("53/udp"), Some(("53", Some("udp"))));
        assert_eq!(bare_port("192.0.2.10:8080"), None);
        assert_eq!(bare_port("8080/"), None);
        assert_eq!(bare_port("123456"), None);
        assert_eq!(
            compose_service("192.0.2.10", "8080", None),
            "192.0.2.10:8080"
        );
        assert_eq!(
            compose_service("2001:db8::1", "53", Some("udp")),
            "[2001:db8::1]:53/udp"
        );
        assert!(is_mask_char('*') && is_mask_char('\u{2022}') && is_mask_char('\u{00d7}'));
        assert!(!is_mask_char('#'));
        assert!(is_maskable(EntityType::Phone) && !is_maskable(EntityType::Email));
        assert!(is_scoped(EntityType::Account) && !is_scoped(EntityType::Ip));
        assert!(is_key_type(EntityType::PrivateKey) && !is_key_type(EntityType::AccessKey));
    }

    #[test]
    fn ext_008_sql_server_hash_needs_whole_bytes_and_a_hashed_keyword() {
        let hash = |value: &str| sql_server_hash(value, value.find(' ').unwrap_or(value.len()));
        assert!(hash("0x0200AB HASHED"));
        assert!(hash("0X0200ab  hashed"));
        assert!(!hash("0x0200A HASHED"), "十六进制位数是奇数");
        assert!(!hash("0x HASHED"), "没有数字");
        assert!(!hash("0200AB HASHED"), "没有 0x");
        assert!(!hash("0x0200ABHASHED"), "关键字前要有空白");
        assert!(!hash("0x0200AB"), "没有关键字");
        assert!(!hash("0x0200AB HASHE"));
        assert!(
            !sql_server_hash("0x0200ABZZ HASHED", 10),
            "捕获到的比十六进制部分长"
        );
        for tail in ["", " ", "\t", "\r", ";", ",", "-- 备注", "/* 备注 */"] {
            assert!(hash(&format!("0x0200AB HASHED{tail}")), "{tail:?}");
        }
        for tail in ["X", "_", "1", "=", "-", "/"] {
            assert!(!hash(&format!("0x0200AB HASHED{tail}")), "{tail:?}");
        }
    }

    #[test]
    fn ext_007_namespace_prefix_comes_from_the_rule_attribute() {
        let attributes = [AttributePair {
            name: "namespace".into(),
            value: "android".into(),
        }];
        assert_eq!(
            namespace_prefixed(EntityType::AppId, &attributes, "com.example.app"),
            Some("android:com.example.app".into())
        );
        assert_eq!(
            namespace_prefixed(EntityType::AppId, &attributes, "ios:com.example.app"),
            None,
            "已经带了命名空间"
        );
        assert_eq!(
            namespace_prefixed(EntityType::Email, &attributes, "a@example.com"),
            None
        );
        assert_eq!(
            namespace_prefixed(EntityType::AppId, &[], "com.example.app"),
            None
        );
    }

    #[test]
    fn ext_012_three_supports_keep_same_structure_independent_of_order() {
        #[derive(Clone, Copy)]
        struct Shape {
            parent: Option<&'static str>,
            nested_rel: Option<&'static str>,
            binding: (Option<&'static str>, Option<&'static str>),
        }

        let unbound = Shape {
            parent: None,
            nested_rel: None,
            binding: (None, None),
        };
        let bound = Shape {
            parent: Some("parent"),
            nested_rel: Some("part_of"),
            binding: (Some("group"), Some("password")),
        };
        let other_parent = Shape {
            parent: Some("other-parent"),
            ..bound
        };
        let other_binding = Shape {
            binding: (Some("other-group"), Some("password")),
            ..bound
        };
        let fold = |order: [Shape; 3]| {
            let mut current = order[0];
            let mut ambiguous = false;
            for next in order.into_iter().skip(1) {
                ambiguous |= structure_ambiguous(
                    current.parent,
                    current.nested_rel,
                    current.binding,
                    next.parent,
                    next.nested_rel,
                    next.binding,
                    false,
                );
                if !structure_bound(current.parent, current.nested_rel, current.binding)
                    && structure_bound(next.parent, next.nested_rel, next.binding)
                {
                    current = next;
                }
            }
            ambiguous
        };

        for order in [
            [unbound, bound, bound],
            [bound, unbound, bound],
            [bound, bound, unbound],
        ] {
            assert!(!fold(order));
        }
        for order in [
            [unbound, bound, other_parent],
            [other_parent, unbound, bound],
            [bound, other_parent, unbound],
            [unbound, bound, other_binding],
            [other_binding, unbound, bound],
            [bound, other_binding, unbound],
        ] {
            assert!(fold(order));
        }
    }

    #[test]
    fn ext_012_insert_mention_carries_structure_hint_and_keeps_real_ambiguity() {
        #[derive(Clone, Copy)]
        struct Shape {
            confidence: f32,
            rule: &'static str,
            parent: Option<&'static str>,
            nested_rel: Option<&'static str>,
            binding: (Option<&'static str>, Option<&'static str>),
            hint: support::Hint,
        }

        static RULES: std::sync::LazyLock<crate::engine::Ruleset> =
            std::sync::LazyLock::new(|| {
                let packs = crate::builtin::packs()
                    .iter()
                    .map(|(_, source)| {
                        (
                            crate::pack::parse_pack(source, &crate::pack::LoadLimits::BUILTIN)
                                .expect("内置规则包"),
                            crate::pack::PackOrigin::Builtin,
                        )
                    })
                    .collect();
                let (rules, report) = crate::engine::compile(crate::engine::RulesetInput {
                    packs,
                    disabled: &Default::default(),
                    dictionaries: Vec::new(),
                    registry: None,
                    vocabulary: &toml::from_str(crate::builtin::vocabulary()).expect("内置词表"),
                    limits_user: crate::pack::LoadLimits::USER,
                });
                assert!(report.errors.is_empty());
                rules
            });

        let run = |first: Shape, second: Shape| {
            let mut session = RULES.begin(
                crate::engine::DocInput {
                    document_id: "doc_fixture".into(),
                },
                crate::engine::Budget {
                    deadline: None,
                    max_mentions: 16,
                },
            );
            let key = MentionKey::new(
                "block_fixture",
                Span { start: 0, end: 6 },
                &[],
                EntityType::Credential,
            );
            for shape in [first, second] {
                let mut attributes = Vec::new();
                if let Some(group) = shape.binding.0 {
                    push_attribute(&mut attributes, "bind_group", group);
                }
                if let Some(role) = shape.binding.1 {
                    push_attribute(&mut attributes, "bind_role", role);
                }
                if let Some(relation) = shape.nested_rel {
                    push_attribute(&mut attributes, "nested_rel", relation);
                }
                support::write(&mut attributes, shape.hint);
                let parent = shape.parent.map(str::to_owned);
                let nested_rel = shape.nested_rel.map(str::to_owned);
                let binding = shape.binding;
                let confidence = shape.confidence;
                let rule = shape.rule.to_owned();
                session.insert_mention(
                    key.clone(),
                    confidence,
                    rule.clone(),
                    binding,
                    (shape.hint, parent.clone(), nested_rel, false, None),
                    move |id, selected_rule| CandidateMention {
                        id,
                        block_id: "block_fixture".into(),
                        span: Span { start: 0, end: 6 },
                        parts: Vec::new(),
                        entity_type: EntityType::Credential,
                        raw: "secret".into(),
                        normalized: Some("secret".into()),
                        canon_v: Some(1),
                        rule: selected_rule,
                        pack_version: "1".into(),
                        confidence,
                        attributes,
                        description: None,
                        example: false,
                        partial: false,
                        unbound: false,
                        parent,
                    },
                );
            }
            session.mentions.into_iter().next().expect("合并后的提及")
        };

        let run_three = |order: [Shape; 3]| {
            let mut session = RULES.begin(
                crate::engine::DocInput {
                    document_id: "doc_fixture_three".into(),
                },
                crate::engine::Budget {
                    deadline: None,
                    max_mentions: 16,
                },
            );
            let key = MentionKey::new(
                "block_fixture_three",
                Span { start: 0, end: 6 },
                &[],
                EntityType::Credential,
            );
            for shape in order {
                let mut attributes = Vec::new();
                if let Some(group) = shape.binding.0 {
                    push_attribute(&mut attributes, "bind_group", group);
                }
                if let Some(role) = shape.binding.1 {
                    push_attribute(&mut attributes, "bind_role", role);
                }
                if let Some(relation) = shape.nested_rel {
                    push_attribute(&mut attributes, "nested_rel", relation);
                }
                support::write(&mut attributes, shape.hint);
                let parent = shape.parent.map(str::to_owned);
                let nested_rel = shape.nested_rel.map(str::to_owned);
                let binding = shape.binding;
                let confidence = shape.confidence;
                let rule = shape.rule.to_owned();
                session.insert_mention(
                    key.clone(),
                    confidence,
                    rule.clone(),
                    binding,
                    (shape.hint, parent.clone(), nested_rel, false, None),
                    move |id, selected_rule| CandidateMention {
                        id,
                        block_id: "block_fixture_three".into(),
                        span: Span { start: 0, end: 6 },
                        parts: Vec::new(),
                        entity_type: EntityType::Credential,
                        raw: "secret".into(),
                        normalized: Some("secret".into()),
                        canon_v: Some(1),
                        rule: selected_rule,
                        pack_version: "1".into(),
                        confidence,
                        attributes,
                        description: None,
                        example: false,
                        partial: false,
                        unbound: false,
                        parent,
                    },
                );
            }
            session
                .mentions
                .into_iter()
                .next()
                .expect("三条合并后的提及")
        };

        let structural = Shape {
            confidence: 0.60,
            rule: "structure",
            parent: Some("parent-a"),
            nested_rel: Some("part_of"),
            binding: (Some("group-a"), Some("password")),
            hint: support::Hint {
                structure: true,
                ..support::Hint::default()
            },
        };
        let generic = Shape {
            confidence: 0.90,
            rule: "generic",
            parent: None,
            nested_rel: None,
            binding: (None, None),
            hint: support::Hint::default(),
        };
        for (first, second) in [(structural, generic), (generic, structural)] {
            let mention = run(first, second);
            let hint = support::read(&mention.attributes).expect("合并后保留仲裁提示");
            assert!(hint.structure);
            assert!(!hint.ambiguous);
            assert_eq!(mention.parent.as_deref(), Some("parent-a"));
            assert_eq!(
                mention
                    .attributes
                    .iter()
                    .find(|attribute| attribute.name == "bind_group")
                    .map(|attribute| attribute.value.as_str()),
                Some("group-a")
            );
        }

        let structural_high = Shape {
            confidence: 0.95,
            ..structural
        };
        for (first, second) in [(structural_high, generic), (generic, structural_high)] {
            let mention = run(first, second);
            assert_eq!(mention.rule, "structure");
            assert!(support::read(&mention.attributes).is_some_and(|hint| hint.structure));
            assert!(!support::read(&mention.attributes).is_some_and(|hint| hint.ambiguous));
        }

        for (structural_rule, generic_rule, expected_rule) in [
            ("aaa-structure", "zzz-generic", "aaa-structure"),
            ("zzz-structure", "aaa-generic", "aaa-generic"),
        ] {
            let structural_same = Shape {
                confidence: 0.90,
                rule: structural_rule,
                ..structural
            };
            let generic_same = Shape {
                confidence: 0.90,
                rule: generic_rule,
                ..generic
            };
            for (first, second) in [
                (structural_same, generic_same),
                (generic_same, structural_same),
            ] {
                let mention = run(first, second);
                assert_eq!(mention.rule, expected_rule);
                assert!(support::read(&mention.attributes).is_some_and(|hint| hint.structure));
                assert!(!support::read(&mention.attributes).is_some_and(|hint| hint.ambiguous));
            }
        }

        for (first, second) in [
            (
                structural,
                Shape {
                    nested_rel: Some("contains"),
                    ..structural
                },
            ),
            (
                structural,
                Shape {
                    parent: Some("parent-b"),
                    ..structural
                },
            ),
            (
                structural,
                Shape {
                    binding: (Some("group-b"), Some("password")),
                    ..structural
                },
            ),
        ] {
            for order in [(first, second), (second, first)] {
                let mention = run(order.0, order.1);
                assert!(
                    support::read(&mention.attributes).is_some_and(|hint| hint.ambiguous),
                    "两个不同结构无论到达顺序都应歧义"
                );
            }
        }

        let same_binding = Shape {
            confidence: 0.80,
            rule: "same-binding",
            parent: Some("parent-a"),
            nested_rel: Some("part_of"),
            binding: (Some("group-a"), Some("password")),
            hint: support::Hint {
                structure: true,
                ..support::Hint::default()
            },
        };
        let other_binding = Shape {
            parent: Some("parent-b"),
            binding: (Some("group-b"), Some("password")),
            rule: "other-binding",
            ..same_binding
        };
        let same_binding_c = Shape {
            rule: "same-binding-c",
            ..same_binding
        };
        let unbound = generic;
        for order in [
            [same_binding, unbound, same_binding_c],
            [same_binding, same_binding_c, unbound],
            [unbound, same_binding, same_binding_c],
            [same_binding_c, unbound, same_binding],
            [same_binding_c, same_binding, unbound],
            [unbound, same_binding_c, same_binding],
        ] {
            let mention = run_three(order);
            assert!(!support::read(&mention.attributes).is_some_and(|hint| hint.ambiguous));
        }
        for order in [
            [same_binding, unbound, other_binding],
            [same_binding, other_binding, unbound],
            [unbound, same_binding, other_binding],
            [unbound, other_binding, same_binding],
            [other_binding, same_binding, unbound],
            [other_binding, unbound, same_binding],
        ] {
            let mention = run_three(order);
            assert!(support::read(&mention.attributes).is_some_and(|hint| hint.ambiguous));
        }
    }
}
