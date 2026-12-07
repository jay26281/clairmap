//! 标识与账号类规范值：app_id、account、uscc、filing_number。

use super::frozen::{APP_ID_NAMESPACES, FILING_SYSTEMS, bracket_if_ipv6, host_key};
use super::util::{fold, has_space_or_control, trim_ascii_ws};
use super::{CanonError, Scope};

// ---------------------------------------------------------------------------------------------
// 应用与开放平台标识
// ---------------------------------------------------------------------------------------------

/// 应用与开放平台标识：`<命名空间>:<标识>`，如 `android:<包名>`、`wechat:wx…`（ontology.md 2.2）。
///
/// 原始值带已知命名空间前缀时按前缀归一。不带前缀的值只有形态本身就指明平台时才能补前缀：
/// 微信 AppID（`wx` 加 16 位十六进制）与公众号原始 ID（`gh_` 加 12 位）是 `wechat:`。
/// 反向域名形态的包名（安卓包名与 iOS bundle id 同形）返回 [`CanonError::NotDeterministic`]：
/// 冻结的纯函数不替规则猜平台；规则知道平台时把原始值拼成 `<namespace>:<值>` 再调本函数
/// （rulings.md V9）。
pub(crate) fn canonical_app_id(text: &str) -> Result<String, CanonError> {
    let folded = fold(trim_ascii_ws(text));
    if folded.is_empty() || has_space_or_control(&folded) {
        return Err(CanonError::Invalid);
    }
    let lower = folded.to_ascii_lowercase();
    if let Some((namespace, rest)) = lower.split_once(':') {
        if APP_ID_NAMESPACES.contains(&namespace) {
            let rest = validate_identifier(rest)?;
            return Ok(format!("{namespace}:{rest}"));
        }
        return Err(CanonError::Invalid);
    }
    if let Some(hex) = lower.strip_prefix("wx")
        && hex.len() == 16
        && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Ok(format!("wechat:{lower}"));
    }
    if let Some(rest) = lower.strip_prefix("gh_")
        && rest.len() == 12
        && rest.bytes().all(|byte| byte.is_ascii_alphanumeric())
    {
        return Ok(format!("wechat:{lower}"));
    }
    if is_package_name(&lower) {
        // 安卓包名与 iOS bundle id 同形，定不了平台。
        return Err(CanonError::NotDeterministic);
    }
    Err(CanonError::Invalid)
}

fn validate_identifier(text: &str) -> Result<&str, CanonError> {
    if text.is_empty()
        || text.len() > 128
        || !text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
    {
        return Err(CanonError::Invalid);
    }
    Ok(text)
}

/// 反向域名形式的包名：至少两段，每段由字母、数字、下划线组成。
fn is_package_name(text: &str) -> bool {
    let mut segments = text.split('.');
    let Some(first) = segments.next() else {
        return false;
    };
    if first.is_empty()
        || !first
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        return false;
    }
    let mut count = 1;
    for segment in segments {
        if segment.is_empty()
            || !segment
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        {
            return false;
        }
        count += 1;
    }
    count >= 2 && text.len() <= 255
}

// ---------------------------------------------------------------------------------------------
// 账号
// ---------------------------------------------------------------------------------------------

/// 账号：`用户名@系统标识`（ontology.md 2.2 的 account 行、2.6 的系统标识粒度与优先级）。
///
/// 原始值按最后一个 `@` 拆分；作用域是引擎定的系统标识或主机。`Scope::Known` 优先于原始值里的
/// 系统标识；`Scope::UnknownInDocument` 时整体加 `?doc:<document_id>#`。
pub(crate) fn canonical_account(text: &str, scope: Scope<'_>) -> Result<String, CanonError> {
    let raw = fold(trim_ascii_ws(text));
    if raw.is_empty() || raw.contains('\0') {
        return Err(CanonError::Invalid);
    }
    let (username, _embedded) = split_account(&raw)?;
    match scope {
        Scope::NotScoped => Err(CanonError::Invalid),
        Scope::Known(system) => {
            let system = canonical_system_id(system)?;
            Ok(format!("{username}@{system}"))
        }
        Scope::UnknownInDocument(document) => {
            // 作用域不明时整体加前缀（ontology.md 2.1 第 6 条）；原始值里的 `@` 不改变这一点，
            // 引擎若能从原始值定出系统，应改用 Scope::Known。
            let document = super::network::checked_document(document)?;
            Ok(format!("?doc:{document}#{username}"))
        }
    }
}

/// 按最后一个 `@` 拆分账号；用户名不能为空。
fn split_account(raw: &str) -> Result<(&str, Option<&str>), CanonError> {
    let (username, system) = match raw.rsplit_once('@') {
        Some((username, system)) => {
            if username.is_empty() || system.is_empty() {
                return Err(CanonError::Invalid);
            }
            (username, Some(system))
        }
        None => (raw, None),
    };
    if username.chars().any(char::is_control) {
        return Err(CanonError::Invalid);
    }
    Ok((username, system))
}

/// 规范的系统标识：`ad:`、`app:`、`repo:`、`cloud:` 前缀，或以服务、主机为粒度
/// （`host_key[:port[/proto]]`）。
fn canonical_system_id(text: &str) -> Result<String, CanonError> {
    let text = trim_ascii_ws(text);
    if text.is_empty() || has_space_or_control(text) {
        return Err(CanonError::Invalid);
    }
    if let Some((prefix, rest)) = text.split_once(':') {
        let prefix = prefix.to_ascii_lowercase();
        if matches!(prefix.as_str(), "ad" | "app" | "repo" | "cloud") {
            if rest.is_empty() {
                return Err(CanonError::Invalid);
            }
            return Ok(format!("{prefix}:{}", rest.to_ascii_lowercase()));
        }
    }
    if let Some(rest) = text.strip_prefix('[') {
        let close = rest.find(']').ok_or(CanonError::Invalid)?;
        let host = &rest[..close];
        let tail = &rest[close + 1..];
        let tail = tail.strip_prefix(':').ok_or(CanonError::Invalid)?;
        let (port, proto) = parse_port_and_proto(tail)?;
        let host = host_key(host)?;
        return Ok(format!("{}:{port}/{proto}", bracket_if_ipv6(&host)));
    }
    if text.matches(':').count() >= 2 {
        // 未加方括号的 IPv6：当作主机级标识。
        let host = host_key(text)?;
        return Ok(bracket_if_ipv6(&host));
    }
    if let Some((host, tail)) = text.split_once(':') {
        let (port, proto) = parse_port_and_proto(tail)?;
        let host = host_key(host)?;
        return Ok(format!("{host}:{port}/{proto}"));
    }
    host_key(text)
}

/// 解析 `port[/proto]`；proto 缺省 tcp。
fn parse_port_and_proto(tail: &str) -> Result<(u16, String), CanonError> {
    let (port, proto) = match tail.split_once('/') {
        Some((port, proto)) => (port, proto),
        None => (tail, "tcp"),
    };
    if port.is_empty() || !port.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(CanonError::Invalid);
    }
    let port: u16 = port.parse().map_err(|_| CanonError::Invalid)?;
    let proto = proto.to_ascii_lowercase();
    if !matches!(proto.as_str(), "tcp" | "udp" | "sctp" | "dccp") {
        return Err(CanonError::Invalid);
    }
    Ok((port, proto))
}

// ---------------------------------------------------------------------------------------------
// 统一社会信用代码
// ---------------------------------------------------------------------------------------------

/// 统一社会信用代码字符集：数字与 I、O、S、V、Z 以外的大写字母，共 31 个，下标即数值。
const USCC_CHARSET: &[u8; 31] = b"0123456789ABCDEFGHJKLMNPQRTUWXY";
/// 前 17 位的加权因子。
const USCC_WEIGHTS: [u32; 17] = [
    1, 3, 9, 27, 19, 26, 16, 17, 20, 29, 25, 13, 8, 24, 10, 30, 28,
];

/// 统一社会信用代码：大写，校验位按 GB 32100（ontology.md 2.2 的 uscc 行）。
pub(crate) fn canonical_uscc(text: &str) -> Result<String, CanonError> {
    let folded = fold(trim_ascii_ws(text));
    let code = folded.to_ascii_uppercase();
    let bytes = code.as_bytes();
    if bytes.len() != 18 || !code.is_ascii() {
        return Err(CanonError::Invalid);
    }
    if bytes.iter().any(|byte| !USCC_CHARSET.contains(byte)) {
        return Err(CanonError::Invalid);
    }
    if uscc_check_char(&bytes[..17]) != Some(bytes[17]) {
        return Err(CanonError::Invalid);
    }
    Ok(code)
}

fn uscc_check_char(prefix: &[u8]) -> Option<u8> {
    if prefix.len() != 17 {
        return None;
    }
    let mut sum = 0u32;
    for (byte, weight) in prefix.iter().zip(USCC_WEIGHTS) {
        let value = USCC_CHARSET
            .iter()
            .position(|candidate| candidate == byte)?;
        sum += u32::try_from(value).ok()? * weight;
    }
    let index = (31 - sum % 31) % 31;
    USCC_CHARSET.get(usize::try_from(index).ok()?).copied()
}

// ---------------------------------------------------------------------------------------------
// 备案与许可编号
// ---------------------------------------------------------------------------------------------

/// 备案与许可编号：`<体系>:<编号>`（ontology.md 2.2 的 filing_number 行）。
///
/// 原始值带已知体系前缀时按前缀归一；否则按编号里的关键词推断体系（ICP、公网安备、软著、
/// 算法备案、电信业务经营许可、等级保护）。编号去掉空白、ASCII 字母转大写。
pub(crate) fn canonical_filing_number(text: &str) -> Result<String, CanonError> {
    let folded = fold(trim_ascii_ws(text));
    if folded.is_empty() || folded.contains('\0') {
        return Err(CanonError::Invalid);
    }
    let (system, number): (String, &str) = match folded.split_once(':') {
        Some((prefix, rest)) if FILING_SYSTEMS.contains(&prefix.to_ascii_lowercase().as_str()) => {
            (prefix.to_ascii_lowercase(), rest)
        }
        _ => (infer_filing_system(&folded)?.to_string(), folded.as_str()),
    };
    let number: String = number
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if number.is_empty() || number.len() > 200 {
        return Err(CanonError::Invalid);
    }
    Ok(format!("{system}:{number}"))
}

fn infer_filing_system(text: &str) -> Result<&'static str, CanonError> {
    let upper = text.to_ascii_uppercase();
    if upper.contains("ICP") {
        return Ok("icp");
    }
    if text.contains("公网安备") {
        return Ok("psb");
    }
    if text.contains("软著") {
        return Ok("softcopyright");
    }
    if text.contains("算法") && text.contains("备案") {
        return Ok("algorithm");
    }
    if text.contains("电信") && (text.contains("许可证") || text.contains("经营")) {
        return Ok("telecom_license");
    }
    if text.contains("等保") || text.contains("等级保护") {
        return Ok("mlps");
    }
    Err(CanonError::Invalid)
}
