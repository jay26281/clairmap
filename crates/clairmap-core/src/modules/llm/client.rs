//! 一次模型调用：出机闸门复核 → 连复核过的地址 → 流式读 → 拼出结果（LLM-001、LLM-002、LLM-003）。
//!
//! 每次调用（每次连接）都重新解析主机名、重新判定（[`gate::check`]），连的就是判定通过的那个地址，所以 DNS 在两次调用之间
//! 换了答案也绕不过闸门。不跟随重定向，不读代理环境变量（[`super::net::http`]）。
//!
//! 结果与错误都只带类别与地址类别，不带地址本身、请求体与响应体（红线 1）。

use std::time::{Duration, Instant};

use clairmap_contracts::llm_cmd::{AddressClass, LlmKind, LlmProtocol, StructuredMode};
use zeroize::Zeroizing;

use super::gaps::{Fault, Recovery};
use super::gate::{self, GateError, Purpose};
use super::net::http::{self, HttpError, Limits};
use super::net::url::Endpoint;
use super::protocol::{self, Completion, Prompt, ProtocolError, StreamParser, Thinking};

/// 调用的对象：一条模型配置里与联网有关的部分。
pub(crate) struct Target<'a> {
    pub(crate) protocol: LlmProtocol,
    pub(crate) endpoint: &'a Endpoint,
    pub(crate) model: &'a str,
    pub(crate) kind: LlmKind,
    pub(crate) kind_declared: bool,
    pub(crate) thinking: Thinking,
    pub(crate) api_key: Option<&'a Zeroizing<String>>,
}

/// 一次成功的调用。
#[derive(Debug, Clone)]
pub(crate) struct Called {
    pub(crate) completion: Completion,
    /// 这次连接时复核的地址类别。
    pub(crate) address: AddressClass,
    pub(crate) duration: Duration,
}

/// 调用失败。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CallError {
    /// 出机闸门拒绝或解析失败（没有连接）。
    Gate(GateError),
    /// 连上之后 HTTP 层失败。
    Http {
        error: HttpError,
        address: AddressClass,
    },
    /// 响应解析失败。
    Protocol {
        error: ProtocolError,
        address: AddressClass,
    },
}

impl CallError {
    pub(crate) fn class(self) -> &'static str {
        if self.is_transient() {
            return "transient";
        }
        match self {
            Self::Gate(error) => error.class(),
            Self::Http { error, .. } => error.class(),
            Self::Protocol { error, .. } => error.class(),
        }
    }

    pub(crate) fn is_transient(self) -> bool {
        matches!(
            self,
            Self::Http {
                error: HttpError::Status(502..=504) | HttpError::InterruptedStream,
                ..
            } | Self::Protocol {
                error: ProtocolError::Incomplete,
                ..
            }
        )
    }

    /// 队列里的一块问失败之后怎么办。抽取、表头映射、命中判断共用。
    pub(super) fn recovery(self) -> Recovery {
        let error = match self {
            Self::Gate(error) if error.is_denial() => return Recovery::Fatal,
            // 主机名解析不了，和连不上一样。
            Self::Gate(_) => return Recovery::Retry(Fault::Unreachable, None),
            Self::Http { error, .. } => error,
            Self::Protocol { error, .. } => {
                return match error {
                    ProtocolError::Incomplete => Recovery::Retry(Fault::Unreachable, None),
                    ProtocolError::Server => Recovery::Skip(Fault::Server),
                    ProtocolError::Malformed | ProtocolError::TooLarge => {
                        Recovery::Skip(Fault::BadResponse)
                    }
                };
            }
        };
        match error {
            HttpError::Cancelled => Recovery::Fatal,
            HttpError::Connect
            | HttpError::InterruptedStream
            | HttpError::Io
            | HttpError::Status(502..=504) => Recovery::Retry(Fault::Unreachable, None),
            HttpError::Timeout => Recovery::Retry(Fault::Timeout, None),
            HttpError::Busy { retry_after, .. } => Recovery::Retry(
                Fault::Busy,
                retry_after.map(|secs| Duration::from_secs(secs.into()).min(RETRY_AFTER_MAX)),
            ),
            HttpError::Status(500..) => Recovery::Retry(Fault::Server, None),
            HttpError::Status(400 | 422) => Recovery::Skip(Fault::Rejected),
            HttpError::Status(413) => Recovery::Skip(Fault::TooLong),
            HttpError::Status(401 | 403) => Recovery::Stop(Fault::Auth),
            HttpError::Status(404) => Recovery::Stop(Fault::NotFound),
            HttpError::Protocol | HttpError::TooLarge => Recovery::Skip(Fault::BadResponse),
            HttpError::Status(_) | HttpError::Tls | HttpError::Redirect { .. } => {
                Recovery::Stop(Fault::Refused)
            }
        }
    }

    /// 连接时的地址类别（被闸门拦下的没有）。
    pub(crate) fn address(self) -> Option<AddressClass> {
        match self {
            Self::Gate(_) => None,
            Self::Http { address, .. } | Self::Protocol { address, .. } => Some(address),
        }
    }

    /// 是不是取消。
    pub(crate) fn is_cancelled(self) -> bool {
        matches!(
            self,
            Self::Http {
                error: HttpError::Cancelled,
                ..
            }
        )
    }

    /// 给人看的说明（只有类别与状态码）。
    pub(crate) fn message(self) -> String {
        match self {
            Self::Gate(error) => error.message(),
            Self::Http { error, .. } => match error {
                HttpError::Connect => "连不上模型服务".to_string(),
                HttpError::Tls => "TLS 握手或证书校验失败".to_string(),
                HttpError::Timeout => "模型服务响应超时".to_string(),
                HttpError::Cancelled => "已取消".to_string(),
                HttpError::TooLarge => "模型服务的响应超过上限".to_string(),
                HttpError::Redirect { cross_host: true } => {
                    "模型服务返回了指向别的主机的重定向（不跟随）".to_string()
                }
                HttpError::Redirect { cross_host: false } => {
                    "模型服务返回了重定向（不跟随；请检查 Base URL）".to_string()
                }
                HttpError::Status(code) | HttpError::Busy { status: code, .. } => {
                    format!("模型服务返回状态码 {code}")
                }
                HttpError::Protocol => "模型服务的响应不合 HTTP 协议".to_string(),
                HttpError::InterruptedStream => "与模型服务的连接中断".to_string(),
                HttpError::Io => "与模型服务的连接出错".to_string(),
            },
            Self::Protocol { error, .. } => match error {
                ProtocolError::Malformed => "模型服务的响应格式不对".to_string(),
                ProtocolError::Server => "模型服务在响应里报了错".to_string(),
                ProtocolError::TooLarge => "模型的输出超过上限".to_string(),
                ProtocolError::Incomplete => "模型服务的响应没有正常结束".to_string(),
            },
        }
    }
}

/// 一次调用的时间与大小上限：连接 10 秒；空闲（含提示词处理）与总时长按输出上限与档位由调用方给。
pub(crate) fn limits(idle: Duration, total: Duration) -> Limits {
    Limits {
        connect: Duration::from_secs(10),
        idle,
        total,
        max_body: 4 * 1024 * 1024,
    }
}

/// 调用一次。`cancel` 在连接前与读响应时反复检查。
pub(crate) fn call(
    target: &Target<'_>,
    purpose: Purpose,
    mode: StructuredMode,
    prompt: &Prompt<'_>,
    limits: &Limits,
    cancel: &dyn Fn() -> bool,
) -> Result<Called, CallError> {
    let route = gate::check(target.endpoint, target.kind, target.kind_declared, purpose)
        .map_err(CallError::Gate)?;
    let address = route.class;
    let request = protocol::build(
        target.protocol,
        target.model,
        target.thinking,
        mode,
        target.api_key.map(|key| key.as_str()),
        prompt,
    );
    let headers: Vec<(&str, &str)> = request
        .headers
        .iter()
        .map(|(name, value)| (*name, value.as_str()))
        .collect();
    let started = Instant::now();
    let mut parser = StreamParser::new(target.protocol);
    let mut parse_error = None;
    let mut first_delta = None;
    let result = http::post(
        route.addr,
        target.endpoint,
        request.path,
        &headers,
        &request.body,
        limits,
        cancel,
        &mut |bytes| {
            if let Err(error) = parser.feed(bytes) {
                parse_error = Some(error);
                // 解析出错（含输出超限）立即断开，不再读。
                return Err(HttpError::Protocol);
            }
            if first_delta.is_none() && parser.has_delta() {
                first_delta = Some(started.elapsed());
            }
            Ok(())
        },
    );
    drop(headers);
    let duration = started.elapsed();
    if let Some(error) = parse_error {
        return Err(CallError::Protocol { error, address });
    }
    result.map_err(|error| CallError::Http { error, address })?;
    let mut completion = parser
        .finish()
        .map_err(|error| CallError::Protocol { error, address })?;
    completion.first_delta = first_delta;
    Ok(Called {
        completion,
        address,
        duration,
    })
}

/// 服务要求等得再久，也只等这么久。
const RETRY_AFTER_MAX: Duration = Duration::from_secs(60);

pub(crate) const RETRY_DELAYS: [Duration; 2] = [Duration::from_secs(2), Duration::from_secs(10)];

/// 测试里模型名以此开头的，空等与退避都缩到很短。
#[cfg(test)]
pub(crate) const IMPATIENT: &str = "impatient";

pub(crate) fn retry_delays(_model: &str) -> [Duration; 2] {
    #[cfg(test)]
    if _model.starts_with(IMPATIENT) {
        return [Duration::from_millis(10); 2];
    }
    RETRY_DELAYS
}

/// 退避可被用户取消。返回是否可以开始下一次调用。
pub(crate) fn wait_retry(delay: Duration, cancel: &dyn Fn() -> bool) -> bool {
    let deadline = Instant::now() + delay;
    while !cancel() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return true;
        }
        std::thread::sleep(remaining.min(Duration::from_millis(100)));
    }
    false
}
