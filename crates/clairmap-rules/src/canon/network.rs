//! 网络与 Web 资产类规范值：ip、cidr、domain、url、mac、service、web_path。

use core::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use idna::uts46::{AsciiDenyList, DnsLength, Hyphens, Uts46};

use super::frozen::{
    SECRET_QUERY_KEYS, bracket_if_ipv6, default_port, is_tracking_query_key, normalize_path,
    site_key,
};
use super::util::{fold, has_space_or_control, trim_ascii_ws};
use super::{CanonError, Scope};

// ---------------------------------------------------------------------------------------------
// IP 与网段
// ---------------------------------------------------------------------------------------------

/// 宽松地解析 IPv4：接受前导零（ontology.md 2.2 的 ip 行「IPv4 去前导零」）。
pub(crate) fn parse_ipv4_loose(text: &str) -> Option<Ipv4Addr> {
    let parts: Vec<&str> = text.split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    let mut octets = [0u8; 4];
    for (index, part) in parts.iter().enumerate() {
        if part.is_empty() || part.len() > 3 || !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        let value: u32 = part.parse().ok()?;
        if value > 255 {
            return None;
        }
        octets[index] = u8::try_from(value).ok()?;
    }
    Some(Ipv4Addr::from(octets))
}

/// 解析 IP：去 zone（`fe80::1%eth0`）；IPv6 的 IPv4 映射地址转成 IPv4（ontology.md 2.2 的 ip 行）。
pub(crate) fn parse_ip(text: &str) -> Option<IpAddr> {
    let text = trim_ascii_ws(text);
    if let Some((base, zone)) = text.split_once('%') {
        if zone.is_empty() {
            return None;
        }
        return match base.parse::<Ipv6Addr>() {
            Ok(address) => Some(IpAddr::V6(address)),
            Err(_) => None,
        };
    }
    if let Some(address) = parse_ipv4_loose(text) {
        return Some(IpAddr::V4(address));
    }
    let address: Ipv6Addr = text.parse().ok()?;
    if let Some(mapped) = address.to_ipv4_mapped() {
        return Some(IpAddr::V4(mapped));
    }
    Some(IpAddr::V6(address))
}

/// 规范 IP 文本：IPv4 无前导零；IPv6 按 RFC 5952（标准库 `Display`）。
pub(crate) fn canonical_ip(text: &str) -> Result<String, CanonError> {
    match parse_ip(text).ok_or(CanonError::Invalid)? {
        IpAddr::V4(address) => Ok(address.to_string()),
        IpAddr::V6(address) => Ok(address.to_string()),
    }
}

/// 网段：主机位清零写成「网络地址/前缀长度」；对齐不了的范围写成「起始IP-结束IP」；单地址转 ip。
pub(crate) fn canonical_cidr(text: &str) -> Result<String, CanonError> {
    let text = trim_ascii_ws(text);
    if text.is_empty() {
        return Err(CanonError::Invalid);
    }
    if let Some((start, end)) = text.split_once('-') {
        let start_ip = parse_ip(start).ok_or(CanonError::Invalid)?;
        let end_ip = parse_ip(end).ok_or(CanonError::Invalid)?;
        let (start_rank, end_rank) = (ip_rank(start_ip), ip_rank(end_ip));
        if std::mem::discriminant(&start_ip) != std::mem::discriminant(&end_ip)
            || start_rank > end_rank
        {
            return Err(CanonError::Invalid);
        }
        return Ok(format!("{}-{}", canonical_ip(start)?, canonical_ip(end)?));
    }
    if let Some((address, prefix)) = text.split_once('/') {
        if prefix.is_empty() || !prefix.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(CanonError::Invalid);
        }
        let prefix: u8 = prefix.parse().map_err(|_| CanonError::Invalid)?;
        let address = parse_ip(address).ok_or(CanonError::Invalid)?;
        return match address {
            IpAddr::V4(v4) => {
                if prefix > 32 {
                    return Err(CanonError::Invalid);
                }
                let mask = if prefix == 0 {
                    0
                } else {
                    u32::MAX << (32 - u32::from(prefix))
                };
                let network = Ipv4Addr::from(u32::from(v4) & mask);
                Ok(format!("{network}/{prefix}"))
            }
            IpAddr::V6(v6) => {
                if prefix > 128 {
                    return Err(CanonError::Invalid);
                }
                let mask = if prefix == 0 {
                    0
                } else {
                    u128::MAX << (128 - u32::from(prefix))
                };
                let network = Ipv6Addr::from(u128::from(v6) & mask);
                Ok(format!("{network}/{prefix}"))
            }
        };
    }
    canonical_ip(text)
}

fn ip_rank(address: IpAddr) -> u128 {
    match address {
        IpAddr::V4(v4) => u128::from(u32::from(v4)),
        IpAddr::V6(v6) => u128::from(v6),
    }
}

// ---------------------------------------------------------------------------------------------
// 域名
// ---------------------------------------------------------------------------------------------

/// 域名规范化的 UTS-46 一步（`domain` 的规范值与 `Validator::Domain` 共用；ontology.md 2.2 的域名说明）。
///
/// 处理选项：ToASCII、非过渡处理、`CheckHyphens = false`（第 3、4 位是连字符的标签照常）但标签首尾的连字符
/// 判无效（库的 [`Hyphens::CheckFirstLast`]：只查首尾，`xn--` 标签照常）、`CheckBidi = true`（库固定）、
/// `CheckJoiners = true`（库固定）、`UseSTD3ASCIIRules = false` 并额外做 WHATWG 的 forbidden domain code point
/// 检查（`AsciiDenyList::URL`）、`VerifyDnsLength = false`（长度由调用方检查）。
///
/// 另查一条库没有做的：A 标签解码之后仍以 `xn--` 开头的（嵌套的 A 标签，`xn--xn--…`；测试向量的 V4）判无效。
///
/// 官方测试向量见 `tests/uts46.rs`。输入含 NUL 或超过 16 KiB、或处理失败时返回 [`CanonError::Invalid`]；
/// 空串按 UTS-46 得到空串（空不空由调用方判断）。
pub fn idna_to_ascii(domain: &str) -> Result<String, CanonError> {
    if domain.len() > super::util::MAX_INPUT_BYTES || domain.contains('\0') {
        return Err(CanonError::Invalid);
    }
    let ascii = Uts46::new()
        .to_ascii(
            domain.as_bytes(),
            AsciiDenyList::URL,
            Hyphens::CheckFirstLast,
            DnsLength::Ignore,
        )
        .map_err(|_| CanonError::Invalid)?;
    // Punycode 把基本码点原样放在解码结果的开头，所以 A 标签以 `xn--xn--` 开头就是解码后仍以 `xn--` 开头。
    if ascii.split('.').any(|label| label.starts_with("xn--xn--")) {
        return Err(CanonError::Invalid);
    }
    Ok(ascii.into_owned())
}

/// 域名规范化：小写、去末尾的点、IDN 转 A-label，保留前导 `*.`（ontology.md 2.2 的 domain 行）。
///
/// UTS-46 的处理选项见 [`idna_to_ascii`]；`VerifyDnsLength = false`，长度在这里检查（总长 253、单标签 63）。
/// 标签首尾是连字符的（`-bad-.example`）不是合法域名。
pub(crate) fn canonical_domain(text: &str) -> Result<String, CanonError> {
    let text = trim_ascii_ws(text);
    if text.is_empty() {
        return Err(CanonError::Invalid);
    }
    if has_space_or_control(text) {
        return Err(CanonError::Invalid);
    }
    let text = text.to_ascii_lowercase();
    let (wildcard, name) = match text.strip_prefix("*.") {
        Some(rest) => (true, rest),
        None => (false, text.as_str()),
    };
    if name.is_empty() || name.contains('*') {
        return Err(CanonError::Invalid);
    }
    let name = name.strip_suffix('.').unwrap_or(name);
    if name.is_empty() {
        return Err(CanonError::Invalid);
    }
    let ascii = idna_to_ascii(name)?;
    if ascii.is_empty() || ascii.contains('*') {
        return Err(CanonError::Invalid);
    }
    let mut total = 0usize;
    for label in ascii.split('.') {
        if label.is_empty() || label.len() > 63 {
            return Err(CanonError::Invalid);
        }
        total += label.len() + 1;
    }
    if total > 254 {
        return Err(CanonError::Invalid);
    }
    Ok(if wildcard {
        format!("*.{ascii}")
    } else {
        ascii
    })
}

/// 主机的规范字面量：IP（含前导零与 IPv6）或域名；不应用 host_key 的全局主机键限制。
///
/// 返回的主机不带方括号；展示时由调用方决定是否加。
pub(crate) fn canonical_host_literal(text: &str) -> Result<String, CanonError> {
    let text = trim_ascii_ws(text);
    if let Some(address) = parse_ip(text) {
        return Ok(match address {
            IpAddr::V4(v4) => v4.to_string(),
            IpAddr::V6(v6) => v6.to_string(),
        });
    }
    let domain = canonical_domain(text)?;
    if domain.starts_with("*.") {
        return Err(CanonError::Invalid);
    }
    Ok(domain)
}

// ---------------------------------------------------------------------------------------------
// URL（手写解析，ADR-0039 D95 第 7 点）
// ---------------------------------------------------------------------------------------------

/// 解析后的 URL。主机是规范字面量、不带方括号；默认端口已经去掉、片段已经丢掉、路径已规范化。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedUrl {
    pub scheme: String,
    pub host: String,
    pub port: Option<u16>,
    pub path: String,
    /// 查询串（不含 `?`）；跟踪参数已删掉，秘密查询键的值已替换为 `*`。
    pub query: Option<String>,
}

/// 手写 URL 解析：`scheme://[userinfo@]host[:port][/path][?query][#fragment]`。
pub(crate) fn parse_url(text: &str) -> Result<ParsedUrl, CanonError> {
    let text = trim_ascii_ws(text);
    if text.is_empty() || has_space_or_control(text) {
        return Err(CanonError::Invalid);
    }
    let (scheme, rest) = text.split_once("://").ok_or(CanonError::Invalid)?;
    if scheme.is_empty()
        || !scheme
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphabetic())
        || !scheme
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
    {
        return Err(CanonError::Invalid);
    }
    let scheme = scheme.to_ascii_lowercase();

    // 片段先丢掉；查询串在路径之后。
    let rest = rest.split('#').next().unwrap_or(rest);
    let (authority, path_and_query) = match rest.find(['/', '?']) {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, ""),
    };
    let (path, query) = match path_and_query.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (path_and_query, None),
    };

    // 去掉 userinfo（最后一个 `@` 之前的部分整体丢弃）。
    let authority = match authority.rsplit_once('@') {
        Some((_, host)) => host,
        None => authority,
    };
    if authority.is_empty() {
        return Err(CanonError::Invalid);
    }
    let (host, port) = split_authority(authority)?;
    let host = canonical_host_literal(&host)?;
    let port = match port {
        Some(port) if default_port(&scheme) == Some(port) => None,
        other => other,
    };

    let path = normalize_path(path)?;
    let query = query.and_then(normalize_query);
    Ok(ParsedUrl {
        scheme,
        host,
        port,
        path,
        query,
    })
}

/// 拆 `host[:port]`；IPv6 必须写在方括号里。
fn split_authority(authority: &str) -> Result<(String, Option<u16>), CanonError> {
    if let Some(rest) = authority.strip_prefix('[') {
        let close = rest.find(']').ok_or(CanonError::Invalid)?;
        let host = &rest[..close];
        let tail = &rest[close + 1..];
        let port = if tail.is_empty() {
            None
        } else {
            let digits = tail.strip_prefix(':').ok_or(CanonError::Invalid)?;
            Some(parse_port(digits)?)
        };
        if !host.contains(':') {
            return Err(CanonError::Invalid);
        }
        return Ok((host.to_string(), port));
    }
    match authority.split_once(':') {
        Some((host, port)) => {
            if host.contains(':') || port.contains(':') {
                // 未加方括号的 IPv6 在 URL 里不合法。
                return Err(CanonError::Invalid);
            }
            Ok((host.to_string(), Some(parse_port(port)?)))
        }
        None => Ok((authority.to_string(), None)),
    }
}

fn parse_port(text: &str) -> Result<u16, CanonError> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(CanonError::Invalid);
    }
    text.parse::<u16>().map_err(|_| CanonError::Invalid)
}

/// 查询串：按 `&` 分段；跟踪参数（ontology.md 2.6 的表）删掉，秘密查询键的值替换为 `*`，其余保持原有顺序；
/// 空查询或删光之后返回 `None`（规范值里不再带 `?`）。
fn normalize_query(query: &str) -> Option<String> {
    if query.is_empty() {
        return None;
    }
    let mut pairs = Vec::new();
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        if is_tracking_query_key(pair.split('=').next().unwrap_or(pair)) {
            continue;
        }
        match pair.split_once('=') {
            Some((key, _)) if is_secret_query_key(key) => pairs.push(format!("{key}=*")),
            Some(_) => pairs.push(pair.to_string()),
            None if is_secret_query_key(pair) => pairs.push(format!("{pair}=*")),
            None => pairs.push(pair.to_string()),
        }
    }
    if pairs.is_empty() {
        None
    } else {
        Some(pairs.join("&"))
    }
}

fn is_secret_query_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    SECRET_QUERY_KEYS.iter().any(|known| *known == key)
}

/// URL 的规范值（ontology.md 2.2 的 url 行）。
pub(crate) fn canonical_url(text: &str) -> Result<String, CanonError> {
    let parsed = parse_url(text)?;
    let mut out = String::with_capacity(text.len() + 8);
    out.push_str(&parsed.scheme);
    out.push_str("://");
    out.push_str(&bracket_if_ipv6(&parsed.host));
    if let Some(port) = parsed.port {
        out.push(':');
        out.push_str(&port.to_string());
    }
    out.push_str(&parsed.path);
    if let Some(query) = parsed.query {
        out.push('?');
        out.push_str(&query);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// MAC
// ---------------------------------------------------------------------------------------------

/// MAC 地址：小写、冒号分隔（ontology.md 2.2 的 mac 行）。接受 `:`、`-`、`.` 分隔与 12 位连写。
pub(crate) fn canonical_mac(text: &str) -> Result<String, CanonError> {
    let text = fold(trim_ascii_ws(text));
    // 下面按字节切片：混着汉字、恰好凑够 12 或 4 字节的，会切在字符中间。
    if text.is_empty() || !text.is_ascii() {
        return Err(CanonError::Invalid);
    }
    let groups: Vec<&str> = if text.contains(':') {
        text.split(':').collect()
    } else if text.contains('-') {
        text.split('-').collect()
    } else if text.contains('.') {
        text.split('.').collect()
    } else if text.len() == 12 {
        return canonical_mac_octets(&[
            &text[0..2],
            &text[2..4],
            &text[4..6],
            &text[6..8],
            &text[8..10],
            &text[10..12],
        ]);
    } else {
        return Err(CanonError::Invalid);
    };
    match groups.len() {
        6 => canonical_mac_octets(&groups),
        3 if groups.iter().all(|group| group.len() == 4) => {
            let mut octets = Vec::with_capacity(6);
            for group in &groups {
                octets.push(&group[0..2]);
                octets.push(&group[2..4]);
            }
            canonical_mac_octets(&octets)
        }
        _ => Err(CanonError::Invalid),
    }
}

fn canonical_mac_octets(octets: &[&str]) -> Result<String, CanonError> {
    if octets.len() != 6 {
        return Err(CanonError::Invalid);
    }
    let mut normalized = Vec::with_capacity(6);
    for octet in octets {
        if octet.len() != 2 || !octet.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(CanonError::Invalid);
        }
        normalized.push(octet.to_ascii_lowercase());
    }
    Ok(normalized.join(":"))
}

// ---------------------------------------------------------------------------------------------
// 端口服务
// ---------------------------------------------------------------------------------------------

/// 端口服务：`<host_key>:<port>/<proto>`，IPv6 加方括号，proto 缺省 tcp。
///
/// 原始值是端口（可带 `/proto`）；主机来自作用域：`Scope::Known(主机)` 或
/// `Scope::UnknownInDocument(document_id)`（整体加 `?doc:<id>#`）。
pub(crate) fn canonical_service(text: &str, scope: Scope<'_>) -> Result<String, CanonError> {
    let text = trim_ascii_ws(text);
    let (port_text, proto) = match text.split_once('/') {
        Some((port, proto)) => (port, proto),
        None => (text, "tcp"),
    };
    let port = parse_port(port_text)?;
    let proto = proto.to_ascii_lowercase();
    if !matches!(proto.as_str(), "tcp" | "udp" | "sctp" | "dccp") {
        return Err(CanonError::Invalid);
    }
    let body = format!("{port}/{proto}");
    match scope {
        Scope::Known(host) => {
            let host = trim_ascii_ws(host);
            if host.is_empty() {
                return Err(CanonError::Invalid);
            }
            let host = super::frozen::host_key(host)?;
            Ok(format!("{}:{body}", bracket_if_ipv6(&host)))
        }
        Scope::UnknownInDocument(document) => {
            let document = checked_document(document)?;
            Ok(format!("?doc:{document}#{body}"))
        }
        Scope::NotScoped => Err(CanonError::Invalid),
    }
}

pub(crate) fn checked_document(document: &str) -> Result<&str, CanonError> {
    let document = trim_ascii_ws(document);
    if document.is_empty() || document.contains('\0') {
        return Err(CanonError::Invalid);
    }
    Ok(document)
}

// ---------------------------------------------------------------------------------------------
// 网站目录 / Web 路径
// ---------------------------------------------------------------------------------------------

/// Web 路径：`<site_key>#<path>`，路径经 `normalize_path`，模板参数统一为 `{}`。
///
/// 作用域同 service：主机或站点（URL / `host[:port]`）或文档 ID。
pub(crate) fn canonical_web_path(text: &str, scope: Scope<'_>) -> Result<String, CanonError> {
    let text = trim_ascii_ws(text);
    if text.is_empty() || has_space_or_control(text) {
        return Err(CanonError::Invalid);
    }
    // 查询串与片段不属于路径。
    let path = text.split(['?', '#']).next().unwrap_or(text);
    let path = normalize_template_parameters(path);
    let path = normalize_path(&path)?;
    match scope {
        Scope::Known(site) => {
            let site = trim_ascii_ws(site);
            if site.is_empty() {
                return Err(CanonError::Invalid);
            }
            let site = site_key(site)?;
            Ok(format!("{site}#{path}"))
        }
        Scope::UnknownInDocument(document) => {
            let document = checked_document(document)?;
            Ok(format!("?doc:{document}#{path}"))
        }
        Scope::NotScoped => Err(CanonError::Invalid),
    }
}

/// 把 `{user_id}` 这类路径模板参数统一成 `{}`（只处理不跨 `/` 的简单参数）。
fn normalize_template_parameters(path: &str) -> String {
    if !path.contains('{') {
        return path.to_string();
    }
    let mut out = String::with_capacity(path.len());
    let mut rest = path;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        match after.find('}') {
            Some(close) if !after[..close].contains(['{', '/']) => {
                out.push_str("{}");
                rest = &after[close + 1..];
            }
            _ => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}
