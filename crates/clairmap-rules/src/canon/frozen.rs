//! 冻结的小表与共享函数（ontology.md 2.6，ADR-0039 D95 第 3 点）。
//!
//! 本文件里的每张表与每个函数都属于契约：**改动既有条目必须升 `CANON_VERSION` 并迁移旧 ID**
//! （ERS-010）。追加命名空间前缀不改变既有 ID，不用升 canon_v；表里只允许追加。
//!
//! `cargo xtask ontology` 检查 ontology.md 2.6 的各表条目与本文件的常量一致。

use core::net::IpAddr;

use super::CanonError;
use super::network::parse_ip;
use super::util::trim_ascii_ws;

// ---------------------------------------------------------------------------------------------
// 表
// ---------------------------------------------------------------------------------------------

/// 秘密查询键表：URL 查询串里这些键的值替换为 `*`（ontology.md 2.6）。
pub const SECRET_QUERY_KEYS: &[&str] = &[
    "token",
    "access_token",
    "refresh_token",
    "id_token",
    "sign",
    "signature",
    "key",
    "apikey",
    "api_key",
    "secret",
    "client_secret",
    "password",
    "passwd",
    "pwd",
    "ticket",
    "auth",
    "sessionid",
    "sid",
    "x-amz-signature",
];

/// 跟踪参数表的键前缀：`utm_` 开头的键（ontology.md 2.6）。
pub const TRACKING_QUERY_PREFIXES: &[&str] = &["utm_"];

/// 跟踪参数表的固定键（ontology.md 2.6）。
pub const TRACKING_QUERY_KEYS: &[&str] = &["spm", "fbclid", "gclid"];

/// 查询键是不是跟踪参数（ontology.md 2.2 的 url 行：规范值删掉跟踪参数）：键先按 ASCII 小写
/// （与秘密查询键同一口径），再看是不是 `utm_` 开头或表里的固定键。
pub(crate) fn is_tracking_query_key(key: &str) -> bool {
    let key = key.to_ascii_lowercase();
    TRACKING_QUERY_PREFIXES
        .iter()
        .any(|prefix| key.starts_with(prefix))
        || TRACKING_QUERY_KEYS.iter().any(|known| *known == key)
}

/// UDP 默认端口表：没有协议说明时取 udp（ontology.md 2.6）。
#[allow(dead_code)] // 引擎在 M1 之后用它决定无协议说明的端口服务
pub const UDP_DEFAULT_PORTS: &[u16] = &[
    53, 67, 68, 69, 123, 161, 162, 500, 514, 520, 1812, 1813, 4500,
];

/// 协议到系统标识粒度表：带端口的协议与默认端口（ontology.md 2.6）。
///
/// 第一项是文档里的写法，第二项是规范值里用的协议代码，第三项是缺端口时补的默认端口。
#[allow(dead_code)] // 引擎在构造 account 的系统标识时用它
pub const SERVICE_PROTOCOL_GRANULARITY: &[(&str, &str, u16)] = &[
    ("mysql", "mysql", 3306),
    ("postgresql", "postgresql", 5432),
    ("oracle", "oracle", 1521),
    ("sqlserver", "sqlserver", 1433),
    ("mongodb", "mongodb", 27017),
    ("redis", "redis", 6379),
    ("memcached", "memcached", 11211),
    ("elasticsearch", "elasticsearch", 9200),
    ("kafka", "kafka", 9092),
    ("amqp", "amqp", 5672),
    ("zookeeper", "zookeeper", 2181),
    ("ldap", "ldap", 389),
    ("ldaps", "ldaps", 636),
    ("达梦", "dm", 5236),
    ("人大金仓", "kingbase", 54321),
    ("oceanbase", "oceanbase", 2881),
];

/// 协议到系统标识粒度表：主机级（忽略端口）的协议（ontology.md 2.6）。
#[allow(dead_code)] // 引擎在构造 account 的系统标识时用它
pub const HOST_LEVEL_SYSTEM_PROTOCOLS: &[&str] = &[
    "操作系统",
    "ssh",
    "rdp",
    "winrm",
    "telnet",
    "控制台",
    "vpn",
    "堡垒机",
];

/// account 系统标识优先级（ontology.md 2.6）：自左向右，靠前的优先。
#[allow(dead_code)] // 引擎在多个候选系统标识之间取舍时用它
pub const ACCOUNT_SYSTEM_PRIORITY: &[&str] = &[
    "app:",
    "cloud:",
    "repo:",
    "ad:",
    "服务级",
    "主机级",
    "平台控制台域名",
];

/// 命名空间前缀表：app_id（ontology.md 2.6，只追加）。
pub const APP_ID_NAMESPACES: &[&str] = &[
    "android",
    "ios",
    "harmony",
    "quickapp",
    "wechat",
    "wecom",
    "alipay",
    "douyin",
    "baidu",
    "kuaishou",
    "qq",
    "dingtalk",
    "feishu",
    "jd",
    "meituan",
    "apple_team",
    "dcloud",
    "wxpay_mch",
    "alipay_pid",
    "unionpay_mch",
    "umeng",
    "jpush",
    "getui",
    "amap",
    "baidumap",
];

/// 命名空间前缀表：social_account（ontology.md 2.6，只追加）。
pub const SOCIAL_ACCOUNT_NAMESPACES: &[&str] = &[
    "qq",
    "wechat",
    "weibo",
    "douyin",
    "xiaohongshu",
    "bilibili",
    "telegram",
    "dingtalk",
    "feishu",
];

/// 命名空间前缀表：chat_group（ontology.md 2.6，只追加）。
#[allow(dead_code)] // chat_group 的规范值随 M2 落地
pub const CHAT_GROUP_NAMESPACES: &[&str] =
    &["qq", "wechat", "dingtalk", "feishu", "wecom", "telegram"];

/// 命名空间前缀表：remote_access_id（ontology.md 2.6，只追加）。
#[allow(dead_code)] // remote_access_id 的规范值随 M2 落地
pub const REMOTE_ACCESS_NAMESPACES: &[&str] =
    &["sunlogin", "todesk", "teamviewer", "anydesk", "rustdesk"];

/// 命名空间前缀表：云 provider（ontology.md 2.6，只追加）。
pub const CLOUD_PROVIDERS: &[&str] = &[
    "aws",
    "aliyun",
    "tencent",
    "huawei",
    "azure",
    "gcp",
    "volcengine",
    "baidu",
    "ctyun",
    "ecloud",
    "wocloud",
    "ucloud",
];

/// 命名空间前缀表：对象存储（ontology.md 2.6，只追加）。
#[allow(dead_code)] // object_bucket 的规范值随 M2 落地
pub const OBJECT_STORAGE_PROVIDERS: &[&str] = &[
    "aws-s3",
    "aliyun-oss",
    "tencent-cos",
    "huawei-obs",
    "volc-tos",
    "qiniu",
    "azure-blob",
    "minio",
];

/// 命名空间前缀表：filing 体系（ontology.md 2.6，只追加）。
pub const FILING_SYSTEMS: &[&str] = &[
    "icp",
    "psb",
    "telecom_license",
    "mlps",
    "softcopyright",
    "algorithm",
    "crypto_product",
    "sales_license",
    "finance_license",
    "medical_license",
    "org_code",
    "biz_reg_no",
];

/// 地址小表：汉字数字，按下标对应 0–10（ontology.md 2.6）。
pub const ADDRESS_CHINESE_NUMERALS: &[char] = &[
    '零', '一', '二', '三', '四', '五', '六', '七', '八', '九', '十',
];

/// 地址小表：把左边的写法统一成右边（ontology.md 2.6）。
pub const ADDRESS_UNIT_REPLACEMENTS: &[(char, char)] = &[('弄', '栋'), ('幢', '栋'), ('座', '栋')];

/// 哈希长度到算法（ontology.md 2.6）：SM3 必须有关键词，不在这张表里。
pub const HASH_LENGTH_TO_ALGORITHM: &[(usize, &str)] =
    &[(32, "md5"), (40, "sha1"), (64, "sha256"), (128, "sha512")];

/// URL 的默认端口表（ontology.md 2.2 的 url 行「去默认端口」）。
pub const URL_DEFAULT_PORTS: &[(&str, u16)] = &[
    ("http", 80),
    ("https", 443),
    ("ftp", 21),
    ("ws", 80),
    ("wss", 443),
];

/// 协议到默认端口（URL 用）；不在表里的协议没有默认端口。
pub(crate) fn default_port(scheme: &str) -> Option<u16> {
    URL_DEFAULT_PORTS
        .iter()
        .find(|(name, _)| *name == scheme)
        .map(|(_, port)| *port)
}

// ---------------------------------------------------------------------------------------------
// 共享函数
// ---------------------------------------------------------------------------------------------

/// 主机键（IP、域名、主机名的规范值；服务、路径等的作用域）。
///
/// 规则见 ontology.md 2.6：ip 或 FQDN（小写、去末尾点）；短主机名、localhost、loopback、
/// `0.0.0.0`、link-local、通配地址不是全局主机键，返回 [`CanonError::Invalid`]
/// （引擎据此改用 [`super::Scope::UnknownInDocument`]，不要丢掉提及，rulings.md V9）。
/// 通配域名 `*.example.com` 与 IPv4 的网段地址同样不是主机键。
pub fn host_key(host: &str) -> Result<String, CanonError> {
    let host = trim_ascii_ws(host);
    let host = host
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(host);
    if host.is_empty() {
        return Err(CanonError::Invalid);
    }
    match parse_ip(host) {
        Some(IpAddr::V4(addr)) => {
            if addr.is_loopback() || addr.is_unspecified() || addr.is_link_local() {
                return Err(CanonError::Invalid);
            }
            Ok(addr.to_string())
        }
        Some(IpAddr::V6(addr)) => {
            if addr.is_loopback() || addr.is_unspecified() || addr.is_unicast_link_local() {
                return Err(CanonError::Invalid);
            }
            Ok(addr.to_string())
        }
        None => {
            let domain = super::network::canonical_domain(host)?;
            if domain.starts_with("*.") || !domain.contains('.') {
                // 短主机名（含 localhost）不能作全局主机键。
                return Err(CanonError::Invalid);
            }
            Ok(domain)
        }
    }
}

/// 站点键（URL 的规范值：协议、主机、端口与路径前缀）。
///
/// 接受一个 URL 或 `host[:port]`：主机经 [`host_key`]，端口不是 80 或 443 时加 `:端口`
/// （ontology.md 2.6）。URL 里没有显式端口的，不补默认端口。
pub fn site_key(url_or_host: &str) -> Result<String, CanonError> {
    let text = trim_ascii_ws(url_or_host);
    if text.is_empty() {
        return Err(CanonError::Invalid);
    }
    let (host, port) = if text.contains("://") {
        let parsed = super::network::parse_url(text)?;
        (parsed.host, parsed.port)
    } else {
        let (host, port) = split_host_port(text)?;
        (host, port)
    };
    let host = host_key(&host)?;
    let host = bracket_if_ipv6(&host);
    match port {
        Some(port) if port != 80 && port != 443 => Ok(format!("{host}:{port}")),
        _ => Ok(host),
    }
}

/// 把 `host[:port]` 拆成主机与端口；IPv6 用方括号。
fn split_host_port(text: &str) -> Result<(String, Option<u16>), CanonError> {
    if let Some(rest) = text.strip_prefix('[') {
        let close = rest.find(']').ok_or(CanonError::Invalid)?;
        let host = &rest[..close];
        let tail = &rest[close + 1..];
        let port = if tail.is_empty() {
            None
        } else {
            let digits = tail.strip_prefix(':').ok_or(CanonError::Invalid)?;
            Some(parse_port(digits)?)
        };
        return Ok((host.to_string(), port));
    }
    match text.rsplit_once(':') {
        Some((host, port)) if !host.contains(':') => {
            Ok((host.to_string(), Some(parse_port(port)?)))
        }
        _ => Ok((text.to_string(), None)),
    }
}

fn parse_port(text: &str) -> Result<u16, CanonError> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(CanonError::Invalid);
    }
    text.parse::<u16>().map_err(|_| CanonError::Invalid)
}

/// 主机是 IPv6 地址时加方括号。
pub(crate) fn bracket_if_ipv6(host: &str) -> String {
    if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_string()
    }
}

/// 路径规范化（文件路径、网站目录共用；ontology.md 2.6）。
///
/// 去掉矩阵参数（`;jsessionid=` 等）、百分号解码非保留字符并把其余百分号转义统一为大写十六进制、
/// 合并重复的 `/`、解析 `.` 与 `..`、保证以 `/` 开头、空路径补 `/`。
pub fn normalize_path(path: &str) -> Result<String, CanonError> {
    let path = remove_matrix_parameters(path);
    let path = normalize_percent_encoding(&path);
    let path = path.replace('\\', "/");

    let trailing_slash = path.ends_with('/') && path != "/";
    let mut segments: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            other => segments.push(other),
        }
    }
    let mut out = String::with_capacity(path.len() + 1);
    out.push('/');
    out.push_str(&segments.join("/"));
    if trailing_slash && !segments.is_empty() {
        out.push('/');
    }
    Ok(out)
}

/// 去掉路径里的矩阵参数：从 `;` 起到下一个 `/` 或末尾（`;jsessionid=` 等）。
fn remove_matrix_parameters(path: &str) -> String {
    if !path.contains(';') {
        return path.to_string();
    }
    let mut out = String::with_capacity(path.len());
    let mut dropping = false;
    for ch in path.chars() {
        match ch {
            ';' => dropping = true,
            '/' => {
                dropping = false;
                out.push('/');
            }
            _ if dropping => {}
            _ => out.push(ch),
        }
    }
    out
}

/// 百分号解码非保留字符（ALPHA / DIGIT / `-._~`）；其余百分号转义统一为大写十六进制。
/// 写法不合法的 `%` 原样保留（不因一个坏转义拒绝整个值）。
fn normalize_percent_encoding(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = String::with_capacity(path.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            if let (Some(high), Some(low)) = (bytes.get(index + 1), bytes.get(index + 2))
                && let (Some(high), Some(low)) = (hex_value(*high), hex_value(*low))
            {
                let value = (high << 4) | low;
                if value.is_ascii_alphanumeric() || matches!(value, b'-' | b'.' | b'_' | b'~') {
                    out.push(char::from(value));
                } else {
                    out.push('%');
                    out.push(char::from(hex_upper(high)));
                    out.push(char::from(hex_upper(low)));
                }
                index += 3;
                continue;
            }
            out.push('%');
            index += 1;
            continue;
        }
        // 其余字节按 UTF-8 原样复制。
        let rest = &path[index..];
        let ch = rest.chars().next().unwrap_or('\u{FFFD}');
        out.push(ch);
        index += ch.len_utf8();
    }
    out
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn hex_upper(value: u8) -> u8 {
    match value {
        0..=9 => b'0' + value,
        _ => b'A' + (value - 10),
    }
}
