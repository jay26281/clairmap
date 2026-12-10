//! 出机闸门（LLM-002；ADR-0041 D108；规范 docs/specs/llm.md 第 3 节）。
//!
//! 每次连接之前调用 [`check`]：重新解析 Base URL 的主机，逐个地址分类，选出第一个符合配置去向的地址；调用方连接的就是这个地址
//! （[`Route::addr`]），不再二次解析。规则：
//!
//! | 去向 | 项目数据 | 连通测试 | 可连的地址 |
//! |---|---|---|---|
//! | `local` | 可以 | 可以 | 只有回环 |
//! | `self-hosted`（推断的，未声明） | 可以 | 可以 | 回环、私有 |
//! | `self-hosted`（用户声明的） | 可以 | 可以 | 回环、私有、公网（公网时在 `config-add`、`test`、`doctor` 提醒并建议 HTTPS，不拒绝、不逐次打断） |
//! | `online` | **拒绝**（假名化 LLM-011 可用之前） | 可以 | 回环、私有、公网 |
//!
//! 未指定、组播、广播地址一律不连。唯一的硬规则是在线服务在假名化之前不能发送项目数据；其余都是本地处理，不需要授权。

use std::net::SocketAddr;

use clairmap_contracts::llm_cmd::{AddressClass, LlmKind, LlmWarning};

use super::net::dest::{self, Class};
use super::net::url::Endpoint;

/// 这次连接要发送什么。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Purpose {
    /// `llm test` 的探针：只有内置的虚构文本，不含项目数据。
    Connectivity,
    /// 项目数据（文档内容、笔记）。
    ProjectData,
    /// 判断任务的原样例：只能交付给回环或私有地址。
    #[allow(dead_code, reason = "原样例判断接线待单独审查；现阶段只有闸门测试")]
    PrivateSamples,
}

/// 闸门放行的去向：连接这个地址。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Route {
    pub(crate) addr: SocketAddr,
    pub(crate) class: AddressClass,
}

/// 闸门拒绝的原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GateError {
    /// 在线服务在假名化（LLM-011）可用之前不能发送项目数据。
    OnlineNeedsPseudonymization,
    /// 主机解析失败。
    Resolve,
    /// 解析出的地址没有一个符合配置的去向（如 `local` 的配置解析到非回环地址，或没有声明去向的配置解析到公网地址）。
    Mismatch(AddressClass),
    /// 只解析到不可连接的地址（未指定、组播、广播）。
    Unusable,
}

impl GateError {
    /// 错误类别（审计 `error_class`）。
    pub(crate) fn class(self) -> &'static str {
        match self {
            Self::OnlineNeedsPseudonymization => "gate_online",
            Self::Resolve => "gate_resolve",
            Self::Mismatch(_) => "gate_mismatch",
            Self::Unusable => "gate_unusable",
        }
    }

    /// 给人看的说明。
    pub(crate) fn message(self) -> String {
        match self {
            Self::OnlineNeedsPseudonymization => {
                "在线服务在假名化（LLM-011，M4）可用之前不能处理项目数据，只能做连通测试（llm test）".to_string()
            }
            Self::Resolve => "解析不了 Base URL 的主机".to_string(),
            Self::Mismatch(class) => format!(
                "Base URL 的主机现在解析到{}，与配置的去向不符（本机配置只能连回环地址；没有声明去向的配置不能连公网地址）",
                class_text(class)
            ),
            Self::Unusable => "Base URL 的主机只解析到不可连接的地址（未指定、组播或广播）".to_string(),
        }
    }

    /// 审计结果是不是“被策略拒绝”（解析失败不算）。
    pub(crate) fn is_denial(self) -> bool {
        !matches!(self, Self::Resolve)
    }
}

/// 地址类别的中文。
pub(crate) fn class_text(class: AddressClass) -> &'static str {
    match class {
        AddressClass::Loopback => "回环地址",
        AddressClass::Private => "私有地址",
        AddressClass::Public => "公网地址",
    }
}

/// 地址类别的标识（审计与调用记录用，ASCII）。
pub(crate) fn class_label(class: AddressClass) -> &'static str {
    match class {
        AddressClass::Loopback => "loopback",
        AddressClass::Private => "private",
        AddressClass::Public => "public",
    }
}

/// 这个去向能不能连这一类地址。
fn allowed(kind: LlmKind, declared: bool, class: AddressClass) -> bool {
    match kind {
        LlmKind::Local => class == AddressClass::Loopback,
        LlmKind::SelfHosted if !declared => class != AddressClass::Public,
        LlmKind::SelfHosted | LlmKind::Online => true,
    }
}

/// 闸门判定（见模块说明）。`resolved` 是 [`dest::resolve`] 的结果；分开传是为了测试能注入解析结果。
pub(crate) fn decide(
    kind: LlmKind,
    declared: bool,
    purpose: Purpose,
    resolved: &[(SocketAddr, Class)],
) -> Result<Route, GateError> {
    if kind == LlmKind::Online && purpose != Purpose::Connectivity {
        return Err(GateError::OnlineNeedsPseudonymization);
    }
    let mut first_mismatch = None;
    for (addr, class) in resolved {
        let Class::Reachable(class) = *class else {
            continue;
        };
        if allowed(kind, declared, class)
            && !(purpose == Purpose::PrivateSamples && class == AddressClass::Public)
        {
            return Ok(Route { addr: *addr, class });
        }
        first_mismatch.get_or_insert(class);
    }
    Err(first_mismatch.map_or(GateError::Unusable, GateError::Mismatch))
}

/// 闸门判定：先重新解析，再 [`decide`]。
pub(crate) fn check(
    endpoint: &Endpoint,
    kind: LlmKind,
    declared: bool,
    purpose: Purpose,
) -> Result<Route, GateError> {
    if kind == LlmKind::Online && purpose != Purpose::Connectivity {
        return Err(GateError::OnlineNeedsPseudonymization);
    }
    let resolved = dest::resolve(endpoint).map_err(|_| GateError::Resolve)?;
    decide(kind, declared, purpose, &resolved)
}

/// 没有声明去向时按解析结果推断（`config-add`）：回环为 `local`，私有为 `self-hosted`；有公网地址（或解析不了）时要求显式声明。
/// 返回第一个可连地址的类别。
pub(crate) fn infer(endpoint: &Endpoint) -> Result<(LlmKind, AddressClass), InferError> {
    let resolved = dest::resolve(endpoint).map_err(|_| InferError::Resolve)?;
    let classes: Vec<AddressClass> = resolved
        .iter()
        .filter_map(|(_, class)| match class {
            Class::Reachable(class) => Some(*class),
            Class::Unusable => None,
        })
        .collect();
    if classes.is_empty() {
        return Err(InferError::Unusable);
    }
    if classes.iter().all(|class| *class == AddressClass::Loopback) {
        return Ok((LlmKind::Local, AddressClass::Loopback));
    }
    if classes.contains(&AddressClass::Public) {
        return Err(InferError::Public);
    }
    let first = classes
        .iter()
        .copied()
        .find(|class| *class != AddressClass::Loopback)
        .unwrap_or(AddressClass::Private);
    Ok((LlmKind::SelfHosted, first))
}

/// 推断失败。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InferError {
    Resolve,
    Unusable,
    Public,
}

/// 按去向与地址类别给出提醒（`config-add`、`config-show`、`test`、`doctor` 共用；不在每次调用时打断）。
pub(crate) fn warnings(
    kind: LlmKind,
    class: Option<AddressClass>,
    secure: bool,
) -> Vec<LlmWarning> {
    let mut out = Vec::new();
    if kind == LlmKind::SelfHosted && class == Some(AddressClass::Public) {
        out.push(LlmWarning {
            code: "public_address".into(),
            message: "这套自托管配置解析到公网地址：内容会以明文离开本机网络到达该服务器。请确认服务器是你自己的，并建议使用 HTTPS".into(),
        });
    }
    // 公网地址上的 http://（自托管与在线服务都算）：内容与 API Key 都不加密地经过公网。
    if class == Some(AddressClass::Public) && !secure {
        out.push(LlmWarning {
            code: "plain_http_public".into(),
            message: "公网地址上用的是 http://，传输不加密（API Key 也是明文）：建议改用 https://"
                .into(),
        });
    }
    if kind == LlmKind::Online {
        out.push(LlmWarning {
            code: "online_gated".into(),
            message: "在线服务在假名化（LLM-011，M4）可用之前不能处理项目数据，只能做连通测试"
                .into(),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resolved(list: &[&str]) -> Vec<(SocketAddr, Class)> {
        list.iter()
            .map(|text| {
                let addr: SocketAddr = text.parse().unwrap();
                (addr, dest::classify(addr.ip()))
            })
            .collect()
    }

    #[test]
    fn llm_002_judge_samples_cannot_reach_public_or_online_addresses() {
        let public = resolved(&["198.51.100.9:443"]);
        assert_eq!(
            decide(LlmKind::SelfHosted, true, Purpose::PrivateSamples, &public),
            Err(GateError::Mismatch(AddressClass::Public))
        );
        let mixed = resolved(&["198.51.100.9:443", "192.168.8.8:443"]);
        assert_eq!(
            decide(LlmKind::SelfHosted, true, Purpose::PrivateSamples, &mixed)
                .unwrap()
                .class,
            AddressClass::Private
        );
        assert_eq!(
            decide(LlmKind::Online, true, Purpose::PrivateSamples, &mixed),
            Err(GateError::OnlineNeedsPseudonymization)
        );
    }

    #[test]
    fn llm_002_local_only_connects_loopback() {
        let route = decide(
            LlmKind::Local,
            false,
            Purpose::ProjectData,
            &resolved(&["10.0.0.2:80", "127.0.0.1:80"]),
        )
        .unwrap();
        assert_eq!(route.addr, "127.0.0.1:80".parse().unwrap());
        assert_eq!(route.class, AddressClass::Loopback);
        assert_eq!(
            decide(
                LlmKind::Local,
                true,
                Purpose::ProjectData,
                &resolved(&["203.0.113.7:80"])
            ),
            Err(GateError::Mismatch(AddressClass::Public))
        );
    }

    #[test]
    fn llm_002_self_hosted_needs_no_authorization_and_public_needs_declaration() {
        // 自托管配置不需授权即可使用：私有地址直接放行。
        let route = decide(
            LlmKind::SelfHosted,
            false,
            Purpose::ProjectData,
            &resolved(&["192.168.3.4:8080"]),
        )
        .unwrap();
        assert_eq!(route.class, AddressClass::Private);
        // 没有声明去向的配置解析到公网地址（DNS 重绑定等）时拒绝。
        assert_eq!(
            decide(
                LlmKind::SelfHosted,
                false,
                Purpose::ProjectData,
                &resolved(&["198.51.100.9:443"])
            ),
            Err(GateError::Mismatch(AddressClass::Public))
        );
        // 声明过的自托管配置解析到公网地址：放行（提醒在 config-add / test / doctor 给出，不逐次打断）。
        let route = decide(
            LlmKind::SelfHosted,
            true,
            Purpose::ProjectData,
            &resolved(&["198.51.100.9:443"]),
        )
        .unwrap();
        assert_eq!(route.class, AddressClass::Public);
        let warned = warnings(LlmKind::SelfHosted, Some(AddressClass::Public), false);
        assert_eq!(
            warned.iter().map(|w| w.code.as_str()).collect::<Vec<_>>(),
            ["public_address", "plain_http_public"]
        );
        assert!(warnings(LlmKind::SelfHosted, Some(AddressClass::Private), false).is_empty());
        // 在线服务用 http:// 连公网：同样提醒（API Key 会明文经过公网）；https 时只有在线服务本身的说明。
        let online = |secure| -> Vec<String> {
            warnings(LlmKind::Online, Some(AddressClass::Public), secure)
                .into_iter()
                .map(|w| w.code)
                .collect()
        };
        assert_eq!(online(false), ["plain_http_public", "online_gated"]);
        assert_eq!(online(true), ["online_gated"]);
    }

    #[test]
    fn llm_002_online_refuses_project_data_before_pseudonymization() {
        assert_eq!(
            decide(
                LlmKind::Online,
                true,
                Purpose::ProjectData,
                &resolved(&["127.0.0.1:1"])
            ),
            Err(GateError::OnlineNeedsPseudonymization)
        );
        assert!(
            decide(
                LlmKind::Online,
                true,
                Purpose::Connectivity,
                &resolved(&["198.51.100.1:443"])
            )
            .is_ok()
        );
    }

    #[test]
    fn llm_002_unusable_addresses_are_never_connected() {
        assert_eq!(
            decide(
                LlmKind::SelfHosted,
                true,
                Purpose::ProjectData,
                &resolved(&["0.0.0.0:80", "[ff02::1]:80"])
            ),
            Err(GateError::Unusable)
        );
    }
}
