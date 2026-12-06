//! M2+ 类型的规范值预览（EXT-007 的后半）：本切片实现但不冻结（`is_frozen` 为假），
//! 黄金样例在 `golden/canon-preview.jsonl`，随各自阶段冻结。

use super::frozen::{
    ADDRESS_CHINESE_NUMERALS, ADDRESS_UNIT_REPLACEMENTS, CLOUD_PROVIDERS, bracket_if_ipv6, host_key,
};
use super::util::{fold, has_space_or_control, hex_lower, trim_ascii_ws};
use super::{CanonError, Scope};

// ---------------------------------------------------------------------------------------------
// 漏洞编号
// ---------------------------------------------------------------------------------------------

/// 漏洞编号：大写，如 `CVE-2021-44228`、`CNVD-…`、`CNNVD-…`（ontology.md 2.2 的 vulnerability 行）。
pub(crate) fn canonical_vulnerability(text: &str) -> Result<String, CanonError> {
    let value = fold(trim_ascii_ws(text)).to_ascii_uppercase();
    let shape = |prefix: &str| -> bool {
        let Some(rest) = value.strip_prefix(prefix) else {
            return false;
        };
        let Some((year, number)) = rest.split_once('-') else {
            return false;
        };
        year.len() == 4
            && year.bytes().all(|byte| byte.is_ascii_digit())
            && number.len() >= 4
            && number.bytes().all(|byte| byte.is_ascii_digit())
    };
    if shape("CVE-") || shape("CNVD-") || shape("CNNVD-") {
        Ok(value)
    } else {
        Err(CanonError::Invalid)
    }
}

// ---------------------------------------------------------------------------------------------
// 云资源标识
// ---------------------------------------------------------------------------------------------

/// 云资源标识与 ARN：`<provider>:<kind>:<id>`（ontology.md 2.2 的 cloud_resource 行）。
///
/// ARN 写作 `arn:<partition>:<service>:<region>:<account>:<resource>`，规范值为
/// `<partition>:<service>:<region>:<account>:<resource>`（provider 是 partition，kind 是 service）。
/// 显式带 provider 前缀的值按前缀归一；裸的 AWS 资源 ID（`i-…`、`sg-…` 等）可推断 provider。
pub(crate) fn canonical_cloud_resource(text: &str, scope: Scope<'_>) -> Result<String, CanonError> {
    let folded = fold(trim_ascii_ws(text));
    if folded.is_empty() || has_space_or_control(&folded) {
        return Err(CanonError::Invalid);
    }
    let body = cloud_resource_body(&folded)?;
    match scope {
        Scope::NotScoped => Err(CanonError::Invalid),
        Scope::Known(_) => Ok(body),
        Scope::UnknownInDocument(document) => {
            let document = super::network::checked_document(document)?;
            Ok(format!("?doc:{document}#{body}"))
        }
    }
}

fn cloud_resource_body(text: &str) -> Result<String, CanonError> {
    if let Some(rest) = text.strip_prefix("arn:") {
        let parts: Vec<&str> = rest.splitn(5, ':').collect();
        if parts.len() != 5 || parts[0].is_empty() || parts[1].is_empty() {
            return Err(CanonError::Invalid);
        }
        let provider = parts[0].to_ascii_lowercase();
        let service = parts[1].to_ascii_lowercase();
        return Ok(format!(
            "{provider}:{service}:{}:{}:{}",
            parts[2], parts[3], parts[4]
        ));
    }
    if let Some((provider, rest)) = text.split_once(':') {
        let provider = provider.to_ascii_lowercase();
        if CLOUD_PROVIDERS.contains(&provider.as_str()) {
            if rest.is_empty() || rest.contains('\0') {
                return Err(CanonError::Invalid);
            }
            return Ok(format!("{provider}:{rest}"));
        }
        return Err(CanonError::Invalid);
    }
    let lower = text.to_ascii_lowercase();
    let Some((kind, value)) = lower.split_once('-') else {
        return Err(CanonError::Invalid);
    };
    let resource_kind = match kind {
        "i" => "instance",
        "sg" => "security_group",
        "vpc" => "vpc",
        "subnet" => "subnet",
        "vol" => "volume",
        "ami" => "image",
        "snap" => "snapshot",
        "eni" => "network_interface",
        _ => return Err(CanonError::Invalid),
    };
    if !(8..=17).contains(&value.len()) || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(CanonError::Invalid);
    }
    Ok(format!("aws:{resource_kind}:{lower}"))
}

// ---------------------------------------------------------------------------------------------
// 容器镜像与代码仓库
// ---------------------------------------------------------------------------------------------

/// 容器镜像：`<registry>/<repo>:<tag>` 或 `@sha256:<hex>`（ontology.md 2.2 的 container_image 行）。
/// 没有 tag 也没有摘要时补 `:latest`；registry 与 repo 转小写。
pub(crate) fn canonical_container_image(text: &str) -> Result<String, CanonError> {
    let mut value = fold(trim_ascii_ws(text));
    for scheme in ["docker://", "docker-pullable://", "oci://"] {
        if let Some(rest) = value.strip_prefix(scheme) {
            value = rest.to_string();
            break;
        }
    }
    if value.is_empty() || has_space_or_control(&value) {
        return Err(CanonError::Invalid);
    }
    let (name, digest) = match value.split_once('@') {
        Some((name, digest)) => (name, Some(validate_image_digest(digest)?)),
        None => (value.as_str(), None),
    };
    let (name, tag) = split_image_tag(name)?;
    let mut normalized_name = String::with_capacity(name.len());
    for (index, component) in name.split('/').enumerate() {
        if component.is_empty() {
            return Err(CanonError::Invalid);
        }
        let component = component.to_ascii_lowercase();
        let is_registry = index == 0 && name.contains('/') && is_registry_component(&component);
        if !is_registry && !is_image_component(&component) {
            return Err(CanonError::Invalid);
        }
        if index > 0 {
            normalized_name.push('/');
        }
        normalized_name.push_str(&component);
    }
    let mut out = normalized_name;
    // 有摘要且没有 tag 时不补 `:latest`；只有完全没有 tag 与摘要时才补。
    if let Some(tag) = tag {
        out.push(':');
        out.push_str(&tag);
    } else if digest.is_none() {
        out.push_str(":latest");
    }
    if let Some(digest) = digest {
        out.push('@');
        out.push_str(&digest);
    }
    Ok(out)
}

fn is_registry_component(component: &str) -> bool {
    component.contains('.') || component.contains(':') || component == "localhost"
}

fn is_image_component(component: &str) -> bool {
    component.bytes().all(|byte| {
        byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'_' | b'-')
    })
}

fn split_image_tag(name: &str) -> Result<(&str, Option<String>), CanonError> {
    let slash = name.rfind('/');
    let tail_start = slash.map_or(0, |index| index + 1);
    match name[tail_start..].rfind(':') {
        Some(offset) => {
            let colon = tail_start + offset;
            let tag = &name[colon + 1..];
            if tag.is_empty()
                || !tag
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
            {
                return Err(CanonError::Invalid);
            }
            Ok((&name[..colon], Some(tag.to_string())))
        }
        None => Ok((name, None)),
    }
}

fn validate_image_digest(digest: &str) -> Result<String, CanonError> {
    let (algorithm, value) = digest.split_once(':').ok_or(CanonError::Invalid)?;
    let algorithm = algorithm.to_ascii_lowercase();
    if algorithm != "sha256" {
        return Err(CanonError::Invalid);
    }
    let value = hex_lower(value).ok_or(CanonError::Invalid)?;
    if value.len() != 64 {
        return Err(CanonError::Invalid);
    }
    Ok(format!("sha256:{value}"))
}

/// 代码仓库：`<host_key>/<组织路径>/<仓库名>` 小写，去 `.git`（ontology.md 2.2 的 code_repo 行）。
pub(crate) fn canonical_code_repo(text: &str) -> Result<String, CanonError> {
    let value = fold(trim_ascii_ws(text));
    if value.is_empty() || has_space_or_control(&value) {
        return Err(CanonError::Invalid);
    }
    let (host, path) = if value.contains("://") {
        let parsed = super::network::parse_url(&value)?;
        (parsed.host, parsed.path)
    } else if let Some((authority, path)) = value.split_once(':') {
        // scp 形态 `user@host:path`。
        let authority = authority
            .rsplit_once('@')
            .map_or(authority, |(_, host)| host);
        if authority.is_empty() || path.is_empty() {
            return Err(CanonError::Invalid);
        }
        (authority.to_string(), path.to_string())
    } else {
        return Err(CanonError::Invalid);
    };
    let host = host_key(&host)?;
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    if path.is_empty() {
        return Err(CanonError::Invalid);
    }
    let path = path.to_ascii_lowercase();
    if path
        .split('/')
        .any(|segment| segment.is_empty() || segment == "." || segment == "..")
    {
        return Err(CanonError::Invalid);
    }
    Ok(format!("{}/{}", bracket_if_ipv6(&host), path))
}

// ---------------------------------------------------------------------------------------------
// 地址
// ---------------------------------------------------------------------------------------------

/// 地址：规范化（全半角、去空白标点、汉字数字转阿拉伯数字）的整串，不做词典补全
/// （ontology.md 2.2 的 address 行）。
///
/// 完整 NFKC 需要 Unicode 规范化数据；`clairmap-rules` 目前没有该依赖，这里做宽度折叠与地址
/// 常见的兼容字符处理（见报告，需主会话决定是否引入 `unicode-normalization`）。
pub(crate) fn canonical_address(text: &str) -> Result<String, CanonError> {
    let folded = fold(trim_ascii_ws(text));
    if folded.is_empty() {
        return Err(CanonError::Invalid);
    }
    // 先去空白与标点，再按后面的量词决定汉字数字是否转阿拉伯数字。
    let cleaned: String = folded
        .chars()
        .filter(|ch| !ch.is_whitespace() && !is_address_punctuation(*ch))
        .collect();
    if cleaned.is_empty() {
        return Err(CanonError::Invalid);
    }
    let mut out = String::with_capacity(cleaned.len());
    let mut numeral_run: Vec<char> = Vec::new();
    for ch in cleaned.chars() {
        if ADDRESS_CHINESE_NUMERALS.contains(&ch) {
            numeral_run.push(ch);
            continue;
        }
        flush_numeral_run(&mut numeral_run, &mut out, Some(ch));
        out.push(ch);
    }
    flush_numeral_run(&mut numeral_run, &mut out, None);
    for (from, to) in ADDRESS_UNIT_REPLACEMENTS {
        if out.contains(*from) {
            out = out.replace(*from, &to.to_string());
        }
    }
    if out.is_empty() {
        return Err(CanonError::Invalid);
    }
    Ok(out)
}

/// 只有门牌数量位置（`号`、`栋`、`楼`、`室` 等）的汉字数字才转成阿拉伯数字；
/// 地名里的数字（`四川`、`文三路`）原样保留。串尾的数字视为数量。
fn is_address_quantity_marker(ch: char) -> bool {
    matches!(
        ch,
        '号' | '栋'
            | '幢'
            | '座'
            | '楼'
            | '层'
            | '室'
            | '弄'
            | '巷'
            | '单'
            | '区'
            | '排'
            | '户'
            | '组'
    )
}

fn flush_numeral_run(run: &mut Vec<char>, out: &mut String, next: Option<char>) {
    if run.is_empty() {
        return;
    }
    let convert = next.is_none_or(is_address_quantity_marker);
    if convert {
        match parse_chinese_numeral_run(run) {
            Some(value) => out.push_str(&value.to_string()),
            None => out.extend(run.iter()),
        }
    } else {
        out.extend(run.iter());
    }
    run.clear();
}

/// 一零一二……十 的组合：十、十X、X十、X十Y 转成数值；其余逐字转数字（如「一三」→「13」）。
fn parse_chinese_numeral_run(run: &[char]) -> Option<u64> {
    let digit = |ch: char| -> Option<u64> {
        ADDRESS_CHINESE_NUMERALS
            .iter()
            .position(|candidate| *candidate == ch)
            .and_then(|index| u64::try_from(index).ok())
    };
    let tens = run.iter().position(|ch| *ch == '十');
    match tens {
        None => run.iter().try_fold(0u64, |acc, ch| {
            Some(acc * 10 + digit(*ch).filter(|value| *value < 10)?)
        }),
        Some(index) => {
            if run.iter().filter(|ch| **ch == '十').count() != 1 {
                return None;
            }
            let before = if index == 0 {
                1
            } else {
                digit(run[0]).filter(|value| (1..=9).contains(value))?
            };
            let after = &run[index + 1..];
            let suffix = match after.len() {
                0 => 0,
                1 => digit(after[0]).filter(|value| *value < 10)?,
                _ => return None,
            };
            Some(before * 10 + suffix)
        }
    }
}

/// 地址里要去掉的标点：ASCII 标点与常见的中文标点、括号与分隔符。
fn is_address_punctuation(ch: char) -> bool {
    ch.is_ascii_punctuation()
        || matches!(
            ch,
            '\u{2010}'..='\u{2027}'
                | '\u{2030}'..='\u{205E}'
                | '\u{3001}'..='\u{3011}'
                | '\u{3014}'..='\u{301F}'
                | '\u{FE10}'..='\u{FE19}'
                | '\u{FE30}'..='\u{FE4F}'
                | '\u{FF5F}'..='\u{FF65}'
        )
}

// ---------------------------------------------------------------------------------------------
// 移动终端与 SIM 标识
// ---------------------------------------------------------------------------------------------

/// 移动终端与 SIM 标识：`<kind>:<值>`（ontology.md 2.2 的 mobile_device_id 行）。
///
/// IMEI 的校验位重算（前 14 位 + Luhn 校验位）；IMSI、ICCID、MEID、广告标识与设备标识按原值
/// （去掉空白，UUID 形态转小写）。裸的 15 位数字按 IMEI、`89` 开头的 19/20 位数字按 ICCID。
pub(crate) fn canonical_mobile_device_id(text: &str) -> Result<String, CanonError> {
    let folded = fold(trim_ascii_ws(text));
    if folded.is_empty() || has_space_or_control(&folded) {
        return Err(CanonError::Invalid);
    }
    let lower = folded.to_ascii_lowercase();
    let (kind, value) = match lower.split_once(':') {
        Some((kind, value)) => (kind, value.to_string()),
        None => {
            let digits: String = lower.chars().filter(|c| c.is_ascii_digit()).collect();
            if (14..=15).contains(&digits.len()) {
                ("imei", digits)
            } else if (19..=20).contains(&digits.len()) && digits.starts_with("89") {
                ("iccid", digits)
            } else {
                return Err(CanonError::Invalid);
            }
        }
    };
    let value: String = value.chars().filter(|c| !c.is_whitespace()).collect();
    match kind {
        "imei" => {
            let value: String = value.chars().filter(|c| *c != '-').collect();
            if !(14..=15).contains(&value.len()) || !value.bytes().all(|byte| byte.is_ascii_digit())
            {
                return Err(CanonError::Invalid);
            }
            let prefix = &value[..14];
            let check = luhn_check_digit(prefix);
            Ok(format!("imei:{prefix}{check}"))
        }
        "imsi" => {
            let value: String = value.chars().filter(|c| *c != '-').collect();
            if !(14..=15).contains(&value.len()) || !value.bytes().all(|byte| byte.is_ascii_digit())
            {
                return Err(CanonError::Invalid);
            }
            Ok(format!("imsi:{value}"))
        }
        "iccid" => {
            let value: String = value.chars().filter(|c| *c != '-').collect();
            if !(19..=20).contains(&value.len()) || !value.bytes().all(|byte| byte.is_ascii_digit())
            {
                return Err(CanonError::Invalid);
            }
            Ok(format!("iccid:{value}"))
        }
        "meid" => {
            let value = value.to_ascii_uppercase();
            let value: String = value.chars().filter(|c| *c != '-').collect();
            if value.len() != 14 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return Err(CanonError::Invalid);
            }
            Ok(format!("meid:{value}"))
        }
        "idfa" | "idfv" | "gaid" | "oaid" | "udid" | "android_id" => {
            if value.is_empty()
                || value.len() > 128
                || !value
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
            {
                return Err(CanonError::Invalid);
            }
            Ok(format!("{kind}:{value}"))
        }
        _ => Err(CanonError::Invalid),
    }
}

/// Luhn 校验位：IMEI 的前 14 位在补上校验位后，最右一位不被加倍，所以前 14 位从右往左
/// 的偶数下标（0、2、4…）加倍。
fn luhn_check_digit(prefix: &str) -> char {
    let mut sum = 0u32;
    for (index, byte) in prefix.bytes().rev().enumerate() {
        let mut digit = u32::from(byte - b'0');
        if index.is_multiple_of(2) {
            digit *= 2;
            if digit > 9 {
                digit -= 9;
            }
        }
        sum += digit;
    }
    char::from(b'0' + u8::try_from((10 - sum % 10) % 10).unwrap_or(0))
}

// ---------------------------------------------------------------------------------------------
// 产品与版本
// ---------------------------------------------------------------------------------------------

/// 产品与版本：`<名称原文规范化>[@<版本>]`；依赖库用 `pkg:` purl（ontology.md 2.2 的 product 行）。
pub(crate) fn canonical_product(text: &str) -> Result<String, CanonError> {
    let folded = fold(trim_ascii_ws(text));
    if folded.is_empty() || folded.contains('\0') {
        return Err(CanonError::Invalid);
    }
    if folded.to_ascii_lowercase().starts_with("pkg:") {
        return Ok(collapse_whitespace(&folded));
    }
    let (name, version) = match folded.rsplit_once('@') {
        Some((name, version)) => (name, Some(version)),
        None => (folded.as_str(), None),
    };
    let name = collapse_whitespace(name);
    if name.is_empty() {
        return Err(CanonError::Invalid);
    }
    match version {
        Some(version) => {
            let version = collapse_whitespace(version);
            if version.is_empty() || version.contains('@') {
                return Err(CanonError::Invalid);
            }
            Ok(format!("{name}@{version}"))
        }
        None => Ok(name),
    }
}

fn collapse_whitespace(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    for ch in text.trim().chars() {
        if ch.is_whitespace() {
            pending_space = !out.is_empty();
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        out.push(ch);
    }
    out
}

// ---------------------------------------------------------------------------------------------
// 机构内编号
// ---------------------------------------------------------------------------------------------

/// 机构内编号：`<kind>#<号码>`（ontology.md 2.2 的 member_no 行）。英文 kind 与常见中文标签都认。
pub(crate) fn canonical_member_no(text: &str) -> Result<String, CanonError> {
    let folded = fold(trim_ascii_ws(text));
    if folded.is_empty() || folded.contains('\0') {
        return Err(CanonError::Invalid);
    }
    let (kind, value) = split_member_no(&folded)?;
    let value: String = value.chars().filter(|c| !c.is_whitespace()).collect();
    if value.is_empty() || value.len() > 64 {
        return Err(CanonError::Invalid);
    }
    Ok(format!("{kind}#{value}"))
}

fn split_member_no(text: &str) -> Result<(&'static str, &str), CanonError> {
    let (label, value) = text
        .split_once([':', '：', '#'])
        .or_else(|| {
            text.char_indices()
                .find(|(_, ch)| ch.is_whitespace())
                .map(|(index, _)| (&text[..index], text[index..].trim_start()))
        })
        .ok_or(CanonError::Invalid)?;
    let label = label.trim().to_ascii_lowercase();
    let kind = match label.as_str() {
        "employee" | "工号" => "employee",
        "student" | "学号" => "student",
        "patient" | "病历号" => "patient",
        "customer" | "客户号" => "customer",
        "police_no" | "警号" => "police_no",
        "social_security" | "社保号" | "社会保障号" => "social_security",
        "housing_fund" | "公积金号" | "公积金账号" => "housing_fund",
        "policy" | "保单号" => "policy",
        "claim" | "理赔号" => "claim",
        "ticket" | "票号" | "车票号" => "ticket",
        "pnr" => "pnr",
        "order" | "订单号" => "order",
        "waybill" | "运单号" => "waybill",
        _ => return Err(CanonError::Invalid),
    };
    Ok((kind, value))
}

// ---------------------------------------------------------------------------------------------
// 公司名
// ---------------------------------------------------------------------------------------------

/// 公司名归一键（EXT-007 的「公司名（全半角、后缀）」）：全角转半角、去空白、ASCII 小写、
/// 去掉常见的组织形式后缀。只用于消解比较，不改变显示名（ontology.md 2.2 末尾的说明）。
///
/// 这不是 `EntityType` 的规范值（organization 是随机 ID 类型），但 EXT-007 要求本切片实现，
/// 黄金样例用 `"type": "company_name"` 单独列出。
pub fn company_key(text: &str) -> Result<String, CanonError> {
    let folded = fold(trim_ascii_ws(text)).to_ascii_lowercase();
    if folded.is_empty() || folded.contains('\0') {
        return Err(CanonError::Invalid);
    }
    let compact: String = folded.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.is_empty() {
        return Err(CanonError::Invalid);
    }
    let mut core = compact.as_str();
    // 长的后缀先试，避免「股份有限公司」被「有限公司」截短。
    for suffix in [
        "股份有限公司",
        "有限责任公司",
        "集团有限公司",
        "有限公司",
        "分公司",
        "公司",
        "co.,ltd.",
        "co.,ltd",
        "co., ltd.",
        "co., ltd",
        "co.ltd",
        "ltd.",
        "ltd",
        "inc.",
        "inc",
        "llc",
        "corp.",
        "corp",
        "gmbh",
    ] {
        if let Some(stripped) = core.strip_suffix(suffix) {
            core = stripped;
            break;
        }
    }
    let core = core.trim_end_matches(['(', ')', '（', '）', '、', ',', '.', ' ', '·']);
    if core.is_empty() {
        return Err(CanonError::Invalid);
    }
    Ok(core.to_string())
}
