//! Base URL 的解析（LLM-001）。
//!
//! 只接受 `http://` 与 `https://`，主机是域名、IPv4 或方括号里的 IPv6，可带端口与路径；**不接受**用户名与口令（`user@host`，
//! 秘密值不进配置的明文字段）、查询串与片段。主机名统一转小写，路径去掉末尾的 `/`。

use std::net::{IpAddr, Ipv6Addr};

/// 拆好的 Base URL。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Endpoint {
    /// `https` 为真。
    pub(crate) secure: bool,
    /// 主机：小写域名或 IP 的文本形式（IPv6 不带方括号）。
    pub(crate) host: String,
    /// 端口（缺省 80 / 443）。
    pub(crate) port: u16,
    /// 路径前缀（以 `/` 开头、不以 `/` 结尾；没有路径时为空串）。
    pub(crate) path: String,
}

impl Endpoint {
    /// 主机是不是 IP 字面量。
    pub(crate) fn ip_literal(&self) -> Option<IpAddr> {
        self.host.parse().ok()
    }

    /// 规范化后的 URL 文本（存进配置、显示给用户）。
    pub(crate) fn to_url(&self) -> String {
        let scheme = if self.secure { "https" } else { "http" };
        format!("{scheme}://{}{}", self.host_header(), self.path)
    }

    /// `Host` 请求头的值。
    pub(crate) fn host_header(&self) -> String {
        let host = match self.host.parse::<Ipv6Addr>() {
            Ok(_) => format!("[{}]", self.host),
            Err(_) => self.host.clone(),
        };
        let default_port = if self.secure { 443 } else { 80 };
        if self.port == default_port {
            host
        } else {
            format!("{host}:{}", self.port)
        }
    }
}

/// Base URL 不合规的原因（文字不含 URL 本身之外的东西；URL 是用户自己给的配置）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UrlError {
    Scheme,
    Userinfo,
    QueryOrFragment,
    Host,
    Port,
    Path,
    TooLong,
}

impl UrlError {
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::Scheme => "Base URL 必须以 http:// 或 https:// 开头",
            Self::Userinfo => {
                "Base URL 不能带用户名或口令（API Key 用 --api-key-stdin 或 --api-key-env 给出）"
            }
            Self::QueryOrFragment => "Base URL 不能带查询串（?）或片段（#）",
            Self::Host => "Base URL 的主机不合规（域名、IPv4，或方括号里的 IPv6）",
            Self::Port => "Base URL 的端口不合规（1–65535）",
            Self::Path => "Base URL 的路径只能含可打印的 ASCII 字符",
            Self::TooLong => "Base URL 太长（至多 512 个字符）",
        }
    }
}

/// 解析 Base URL。
pub(crate) fn parse(text: &str) -> Result<Endpoint, UrlError> {
    if text.len() > 512 {
        return Err(UrlError::TooLong);
    }
    let lower = text.to_ascii_lowercase();
    let (secure, rest) = if lower.starts_with("https://") {
        (true, &text["https://".len()..])
    } else if lower.starts_with("http://") {
        (false, &text["http://".len()..])
    } else {
        return Err(UrlError::Scheme);
    };
    if rest.contains('?') || rest.contains('#') {
        return Err(UrlError::QueryOrFragment);
    }
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, ""),
    };
    if authority.contains('@') {
        return Err(UrlError::Userinfo);
    }
    let (host, port) = split_host_port(authority)?;
    let port = match port {
        Some(text) => {
            let value: u16 = text.parse().map_err(|_| UrlError::Port)?;
            if value == 0 {
                return Err(UrlError::Port);
            }
            value
        }
        None if secure => 443,
        None => 80,
    };
    if !path.bytes().all(|byte| (0x21..0x7f).contains(&byte)) {
        return Err(UrlError::Path);
    }
    let path = path.trim_end_matches('/').to_string();
    Ok(Endpoint {
        secure,
        host,
        port,
        path,
    })
}

fn split_host_port(authority: &str) -> Result<(String, Option<&str>), UrlError> {
    if let Some(inner) = authority.strip_prefix('[') {
        let close = inner.find(']').ok_or(UrlError::Host)?;
        let host = &inner[..close];
        let after = &inner[close + 1..];
        let ip: Ipv6Addr = host.parse().map_err(|_| UrlError::Host)?;
        let port = match after {
            "" => None,
            _ => Some(after.strip_prefix(':').ok_or(UrlError::Host)?),
        };
        return Ok((ip.to_string(), port));
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, Some(port)),
        None => (authority, None),
    };
    let host = host.to_ascii_lowercase();
    if host.is_empty() || host.len() > 253 {
        return Err(UrlError::Host);
    }
    // IPv4 字面量或域名：只允许字母、数字、`-`、`.`，标签不以 `-` 开头或结尾，不为空。
    for label in host.split('.') {
        if label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        {
            return Err(UrlError::Host);
        }
    }
    Ok((host, port))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn llm_001_base_url_parsing() {
        let endpoint = parse("http://127.0.0.1:8080/v1/").unwrap();
        assert_eq!(
            endpoint,
            Endpoint {
                secure: false,
                host: "127.0.0.1".into(),
                port: 8080,
                path: "/v1".into()
            }
        );
        assert_eq!(endpoint.host_header(), "127.0.0.1:8080");
        let endpoint = parse("HTTPS://Models.Example.COM").unwrap();
        assert!(endpoint.secure);
        assert_eq!(endpoint.host, "models.example.com");
        assert_eq!(endpoint.port, 443);
        assert_eq!(endpoint.path, "");
        assert_eq!(endpoint.host_header(), "models.example.com");
        let endpoint = parse("http://[::1]:9000/api").unwrap();
        assert_eq!(endpoint.host, "::1");
        assert_eq!(endpoint.host_header(), "[::1]:9000");
        assert_eq!(endpoint.ip_literal(), Some("::1".parse().unwrap()));
    }

    #[test]
    fn llm_001_base_url_rejects_userinfo_query_and_bad_hosts() {
        assert_eq!(parse("ftp://a"), Err(UrlError::Scheme));
        assert_eq!(parse("http://user:pw@host/"), Err(UrlError::Userinfo));
        assert_eq!(
            parse("http://host/v1?key=1"),
            Err(UrlError::QueryOrFragment)
        );
        assert_eq!(parse("http://host/#x"), Err(UrlError::QueryOrFragment));
        assert_eq!(parse("http://ho st/"), Err(UrlError::Host));
        assert_eq!(parse("http:///v1"), Err(UrlError::Host));
        assert_eq!(parse("http://-a.example/"), Err(UrlError::Host));
        assert_eq!(parse("http://a:0/"), Err(UrlError::Port));
        assert_eq!(parse("http://a:99999/"), Err(UrlError::Port));
        assert_eq!(parse("http://[::1/"), Err(UrlError::Host));
        assert_eq!(parse("http://a/路径"), Err(UrlError::Path));
    }
}
