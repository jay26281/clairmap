//! 目的地址的解析与分类（LLM-002、ADR-0041 D108）。
//!
//! 域名按**解析结果**判定，每次连接前重新解析、重新判定，连接的就是判定过的那个套接字地址（不再交给别的库二次解析），
//! 所以解析结果在判定与连接之间变化（DNS 重绑定）没有可乘之机。

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};

use clairmap_contracts::llm_cmd::AddressClass;

use super::url::Endpoint;

/// 一个地址的分类：可连接的三类，或不可连接（未指定、组播、广播）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Class {
    Reachable(AddressClass),
    Unusable,
}

/// 给一个 IP 地址分类。IPv4 映射的 IPv6 地址按其中的 IPv4 地址算。
pub(crate) fn classify(ip: IpAddr) -> Class {
    match ip {
        IpAddr::V4(v4) => classify_v4(v4),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => classify_v4(v4),
            None => classify_v6(v6),
        },
    }
}

fn classify_v4(ip: Ipv4Addr) -> Class {
    let [a, b, ..] = ip.octets();
    if ip.is_unspecified() || ip.is_multicast() || ip.is_broadcast() || a == 0 {
        return Class::Unusable;
    }
    if ip.is_loopback() {
        return Class::Reachable(AddressClass::Loopback);
    }
    // 私有（RFC 1918）、运营商级 NAT（100.64/10）、本地链路（169.254/16）。
    if ip.is_private() || ip.is_link_local() || (a == 100 && (64..128).contains(&b)) {
        return Class::Reachable(AddressClass::Private);
    }
    Class::Reachable(AddressClass::Public)
}

fn classify_v6(ip: Ipv6Addr) -> Class {
    if ip.is_unspecified() || ip.is_multicast() {
        return Class::Unusable;
    }
    if ip.is_loopback() {
        return Class::Reachable(AddressClass::Loopback);
    }
    let first = ip.segments()[0];
    // 唯一本地地址 fc00::/7、本地链路 fe80::/10。
    if (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80 {
        return Class::Reachable(AddressClass::Private);
    }
    Class::Reachable(AddressClass::Public)
}

/// 解析失败（不带主机名之外的东西；主机名是用户自己的配置）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ResolveError;

/// 解析 Base URL 的主机，得到全部套接字地址与分类，顺序同系统解析器的返回（IP 字面量不经解析器）。
pub(crate) fn resolve(endpoint: &Endpoint) -> Result<Vec<(SocketAddr, Class)>, ResolveError> {
    let addrs: Vec<SocketAddr> = match endpoint.ip_literal() {
        Some(ip) => vec![SocketAddr::new(ip, endpoint.port)],
        None => (endpoint.host.as_str(), endpoint.port)
            .to_socket_addrs()
            .map_err(|_| ResolveError)?
            .collect(),
    };
    if addrs.is_empty() {
        return Err(ResolveError);
    }
    Ok(addrs
        .into_iter()
        .map(|addr| (addr, classify(addr.ip())))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn class(text: &str) -> Class {
        classify(text.parse().unwrap())
    }

    #[test]
    fn llm_002_address_classes() {
        use AddressClass::*;
        assert_eq!(class("127.0.0.1"), Class::Reachable(Loopback));
        assert_eq!(class("127.8.9.10"), Class::Reachable(Loopback));
        assert_eq!(class("::1"), Class::Reachable(Loopback));
        assert_eq!(class("::ffff:127.0.0.1"), Class::Reachable(Loopback));
        for private in [
            "10.1.2.3",
            "172.16.0.1",
            "172.31.255.254",
            "192.168.1.1",
            "100.64.0.1",
            "169.254.1.1",
            "fd00::1",
            "fe80::1",
            "::ffff:10.0.0.1",
        ] {
            assert_eq!(class(private), Class::Reachable(Private), "{private}");
        }
        for public in [
            "8.8.8.8",
            "172.32.0.1",
            "100.128.0.1",
            "192.0.2.10",
            "2001:db8::1",
            "203.0.113.5",
        ] {
            assert_eq!(class(public), Class::Reachable(Public), "{public}");
        }
        for unusable in [
            "0.0.0.0",
            "0.1.2.3",
            "224.0.0.1",
            "255.255.255.255",
            "::",
            "ff02::1",
        ] {
            assert_eq!(class(unusable), Class::Unusable, "{unusable}");
        }
    }
}
