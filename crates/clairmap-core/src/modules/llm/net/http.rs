//! 最小的阻塞式 HTTP/1.1 客户端（ADR-0041 D107）：只为模型调用发 POST、流式读响应体。
//!
//! - **只连给定的套接字地址**：调用方传入出机闸门复核过的 `SocketAddr`，这里不再解析主机名；`Host` 头与 TLS 的 SNI 用 Base URL
//!   里的主机名。
//! - **不跟随重定向**：3xx 一律以 [`HttpError::Redirect`] 失败（同主机与跨主机都不跟，跨主机的另记一类，便于审计看出有人在引流）。
//! - **不读代理环境变量**：没有任何代理逻辑（`HTTP_PROXY` 之类对它不起作用）。
//! - **上限**：响应头至多 [`HEADER_MAX`] 字节；响应体至多 `Limits::max_body` 字节（超出即断开，[`HttpError::TooLarge`]）；
//!   连接超时、空闲超时（两次收到数据之间的最长间隔，按 CPU 上小模型“每秒几个 token”定）与总时长三个时间上限。
//! - **随时可取消**：读响应时每 [`POLL`] 检查一次取消回调，取消即断开连接（流式响应让取消在生成中途生效）。
//! - 只支持 `Content-Length`、`chunked` 与读到连接关闭三种响应体；只接受 `identity` 编码（请求带 `Accept-Encoding: identity`）。
//!
//! 错误只有分类与状态码（[`HttpError`]），不带请求体与响应体（红线 1）。

use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use rustls::{ClientConnection, StreamOwned};
use zeroize::Zeroizing;

use super::tls;
use super::url::Endpoint;

/// 响应头的上限。
pub(crate) const HEADER_MAX: usize = 32 * 1024;
/// 读响应时检查取消与时限的间隔。
pub(crate) const POLL: Duration = Duration::from_millis(200);
/// 非 2xx 响应的响应体至多读这么多就丢弃（只为让连接干净地结束，内容不看）。
const ERROR_BODY_MAX: usize = 64 * 1024;

/// 一次请求的时间与大小上限。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Limits {
    /// 建立 TCP 连接（与 TLS 握手）的超时。
    pub(crate) connect: Duration,
    /// 空闲超时：两次收到数据之间的最长间隔（含发出请求到收到第一个字节，即提示词处理的时间）。
    pub(crate) idle: Duration,
    /// 整个请求的总时长上限。
    pub(crate) total: Duration,
    /// 响应体的上限（字节）。
    pub(crate) max_body: usize,
}

/// HTTP 层的失败分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HttpError {
    /// 连接失败（拒绝、不可达、超时）。
    Connect,
    /// TLS 握手或证书校验失败，或没有可用的系统根证书。
    Tls,
    /// 空闲超时或总时长超时。
    Timeout,
    /// 调用方取消。
    Cancelled,
    /// 响应头或响应体超过上限。
    TooLarge,
    /// 3xx 重定向（不跟随）。`cross_host` 为真表示 `Location` 指向别的主机。
    Redirect { cross_host: bool },
    /// 非 2xx 的状态码。
    Status(u16),
    /// 408、429：服务在，只是忙。`retry_after` 是服务要求等的秒数（`Retry-After` 写成日期的不认）。
    Busy {
        status: u16,
        retry_after: Option<u16>,
    },
    /// 响应不合 HTTP/1.1（状态行、头、分块格式、不支持的编码）。
    Protocol,
    /// 连接被重置或在 HTTP 消息结束前关闭。
    InterruptedStream,
    /// 读写套接字的其他错误。
    Io,
}

impl HttpError {
    /// 错误类别（审计与调用记录的 `error_class`）。
    pub(crate) fn class(self) -> &'static str {
        match self {
            Self::Connect => "connect",
            Self::Tls => "tls",
            Self::Timeout => "timeout",
            Self::Cancelled => "cancelled",
            Self::TooLarge => "too_large",
            Self::Redirect { cross_host: true } => "redirect_cross_host",
            Self::Redirect { cross_host: false } => "redirect",
            Self::Status(_) | Self::Busy { .. } => "http_status",
            Self::Protocol => "protocol",
            Self::InterruptedStream => "transient",
            Self::Io => "io",
        }
    }
}

trait Transport: Read + Write {}
impl Transport for TcpStream {}
impl Transport for StreamOwned<ClientConnection, TcpStream> {}

/// 发一个 POST：`path` 接在 Base URL 的路径之后；`headers` 不含 `Host`、`Content-Length`、`Connection`、`Accept-Encoding`
/// （这里统一给）。2xx 的响应体按到达的顺序交给 `sink`（已去掉分块编码），返回状态码；`sink` 返回错误时立即断开并原样返回它。
#[allow(clippy::too_many_arguments)]
pub(crate) fn post(
    addr: SocketAddr,
    endpoint: &Endpoint,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
    limits: &Limits,
    cancel: &dyn Fn() -> bool,
    sink: &mut dyn FnMut(&[u8]) -> Result<(), HttpError>,
) -> Result<u16, HttpError> {
    post_admitted(
        addr,
        endpoint,
        path,
        headers,
        body,
        limits,
        cancel,
        &mut || true,
        &mut |_| {},
        sink,
    )
}

/// 问答在闸门、建连与握手之后，紧贴首次写出前提交资料复核和发送审计。
/// 非 2xx 时响应体开头一段交给 `refused` 判错误类型，不记录。
#[allow(clippy::too_many_arguments)]
pub(crate) fn post_admitted(
    addr: SocketAddr,
    endpoint: &Endpoint,
    path: &str,
    headers: &[(&str, &str)],
    body: &[u8],
    limits: &Limits,
    cancel: &dyn Fn() -> bool,
    admit: &mut dyn FnMut() -> bool,
    refused: &mut dyn FnMut(&[u8]),
    sink: &mut dyn FnMut(&[u8]) -> Result<(), HttpError>,
) -> Result<u16, HttpError> {
    let started = Instant::now();
    if cancel() {
        return Err(HttpError::Cancelled);
    }
    let socket =
        TcpStream::connect_timeout(&addr, limits.connect).map_err(|_| HttpError::Connect)?;
    let _ = socket.set_nodelay(true);
    socket
        .set_write_timeout(Some(POLL.min(limits.idle)))
        .map_err(|_| HttpError::Io)?;
    let mut stream: Box<dyn Transport> = if endpoint.secure {
        socket
            .set_read_timeout(Some(limits.connect))
            .map_err(|_| HttpError::Io)?;
        let mut connection = tls::client(&endpoint.host).map_err(|_| HttpError::Tls)?;
        let mut socket = socket;
        while connection.is_handshaking() {
            if cancel() {
                return Err(HttpError::Cancelled);
            }
            if started.elapsed() >= limits.connect {
                return Err(HttpError::Timeout);
            }
            connection
                .complete_io(&mut socket)
                .map_err(|_| HttpError::Tls)?;
        }
        // 握手之后的读都以 POLL 为粒度醒来，检查取消与时限（见 `Reader::fill`）。
        socket
            .set_read_timeout(Some(POLL))
            .map_err(|_| HttpError::Io)?;
        Box::new(StreamOwned::new(connection, socket))
    } else {
        socket
            .set_read_timeout(Some(POLL))
            .map_err(|_| HttpError::Io)?;
        Box::new(socket)
    };

    // 建连和 TLS 握手可能等很久；真正写请求前再让调用方复核已排队的输入。
    if cancel() {
        return Err(HttpError::Cancelled);
    }

    // 请求头里有 API Key：整段请求头用完清零（TLS 库内部的缓冲不在清零范围内）。
    let mut head = Zeroizing::new(format!(
        "POST {}{} HTTP/1.1\r\nHost: {}\r\nContent-Length: {}\r\nConnection: close\r\nAccept-Encoding: identity\r\n",
        endpoint.path,
        path,
        endpoint.host_header(),
        body.len()
    ));
    for (name, value) in headers {
        head.push_str(name);
        head.push_str(": ");
        head.push_str(value);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");
    if !admit() {
        return Err(HttpError::Cancelled);
    }
    write_request(&mut *stream, head.as_bytes(), body, started, limits, cancel)?;

    let mut reader = Reader {
        stream: &mut stream,
        buf: Vec::with_capacity(8 * 1024),
        start: 0,
        started,
        last_data: Instant::now(),
        limits,
        cancel,
    };
    let response = reader.read_head(endpoint)?;
    if (300..400).contains(&response.status) {
        return Err(HttpError::Redirect {
            cross_host: response.cross_host,
        });
    }
    if !(200..300).contains(&response.status) {
        // 读掉（至多）一小段响应体就断开：只交给调用方判类型，不记，用完清零。
        let mut body = Zeroizing::new(Vec::new());
        let _ = reader.read_body(&response, ERROR_BODY_MAX, &mut |chunk| {
            body.extend_from_slice(chunk);
            Ok(())
        });
        refused(&body);
        return Err(match response.status {
            status @ (408 | 429) => HttpError::Busy {
                status,
                retry_after: response.retry_after,
            },
            status => HttpError::Status(status),
        });
    }
    reader.read_body(&response, limits.max_body, sink)?;
    Ok(response.status)
}

fn write_request(
    stream: &mut dyn Transport,
    head: &[u8],
    body: &[u8],
    started: Instant,
    limits: &Limits,
    cancel: &dyn Fn() -> bool,
) -> Result<(), HttpError> {
    let mut latest = Instant::now();
    let mut checkpoint = |progress: bool| {
        if cancel() {
            return Err(HttpError::Cancelled);
        }
        if started.elapsed() >= limits.total || latest.elapsed() >= limits.idle {
            return Err(HttpError::Timeout);
        }
        if progress {
            latest = Instant::now();
        }
        Ok(())
    };
    for bytes in std::iter::once(head).chain(body.chunks(8192)) {
        let mut pending = bytes;
        while !pending.is_empty() {
            checkpoint(false)?;
            match stream.write(pending) {
                Ok(0) => return Err(HttpError::InterruptedStream),
                Ok(count) => {
                    pending = &pending[count..];
                    checkpoint(true)?;
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock
                            | io::ErrorKind::TimedOut
                            | io::ErrorKind::Interrupted
                    ) => {}
                Err(error) => return Err(write_error(&error)),
            }
        }
    }
    loop {
        checkpoint(false)?;
        match stream.flush() {
            Ok(()) => return Ok(()),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                ) => {}
            Err(error) => return Err(write_error(&error)),
        }
    }
}

fn write_error(error: &io::Error) -> HttpError {
    match error.kind() {
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => HttpError::Timeout,
        io::ErrorKind::ConnectionReset
        | io::ErrorKind::ConnectionAborted
        | io::ErrorKind::BrokenPipe => HttpError::InterruptedStream,
        _ => HttpError::Io,
    }
}

struct Head {
    status: u16,
    content_length: Option<usize>,
    chunked: bool,
    cross_host: bool,
    retry_after: Option<u16>,
}

struct Reader<'a> {
    stream: &'a mut Box<dyn Transport>,
    buf: Vec<u8>,
    start: usize,
    started: Instant,
    last_data: Instant,
    limits: &'a Limits,
    cancel: &'a dyn Fn() -> bool,
}

impl Reader<'_> {
    /// 未消费的字节。
    fn pending(&self) -> &[u8] {
        &self.buf[self.start..]
    }

    fn consume(&mut self, count: usize) {
        self.start += count;
        if self.start == self.buf.len() {
            self.buf.clear();
            self.start = 0;
        } else if self.start > 64 * 1024 {
            self.buf.drain(..self.start);
            self.start = 0;
        }
    }

    /// 再读一些到缓冲区；返回 `false` 表示对方关闭了连接。超时（WouldBlock / TimedOut）时检查取消与时限后重试。
    fn fill(&mut self) -> Result<bool, HttpError> {
        let mut chunk = [0u8; 16 * 1024];
        loop {
            if (self.cancel)() {
                return Err(HttpError::Cancelled);
            }
            let now = Instant::now();
            if now.duration_since(self.started) > self.limits.total
                || now.duration_since(self.last_data) > self.limits.idle
            {
                return Err(HttpError::Timeout);
            }
            match self.stream.read(&mut chunk) {
                Ok(0) => return Ok(false),
                Ok(count) => {
                    self.last_data = Instant::now();
                    self.buf.extend_from_slice(&chunk[..count]);
                    return Ok(true);
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock
                            | io::ErrorKind::TimedOut
                            | io::ErrorKind::Interrupted
                    ) =>
                {
                    continue;
                }
                Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(false),
                Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                    return Err(HttpError::Tls);
                }
                Err(error) => return Err(write_error(&error)),
            }
        }
    }

    fn read_head(&mut self, endpoint: &Endpoint) -> Result<Head, HttpError> {
        let end = loop {
            if let Some(index) = find(self.pending(), b"\r\n\r\n") {
                break index;
            }
            if self.pending().len() > HEADER_MAX {
                return Err(HttpError::TooLarge);
            }
            if !self.fill()? {
                return Err(HttpError::InterruptedStream);
            }
        };
        if end > HEADER_MAX {
            return Err(HttpError::TooLarge);
        }
        let text = std::str::from_utf8(&self.pending()[..end]).map_err(|_| HttpError::Protocol)?;
        let mut lines = text.split("\r\n");
        let status_line = lines.next().ok_or(HttpError::Protocol)?;
        let mut parts = status_line.splitn(3, ' ');
        let version = parts.next().unwrap_or_default();
        if version != "HTTP/1.1" && version != "HTTP/1.0" {
            return Err(HttpError::Protocol);
        }
        let status: u16 = parts
            .next()
            .and_then(|code| code.parse().ok())
            .filter(|code| (100..600).contains(code))
            .ok_or(HttpError::Protocol)?;
        let mut head = Head {
            status,
            content_length: None,
            chunked: false,
            cross_host: false,
            retry_after: None,
        };
        for line in lines {
            let (name, value) = line.split_once(':').ok_or(HttpError::Protocol)?;
            let value = value.trim();
            match name.trim().to_ascii_lowercase().as_str() {
                "content-length" => {
                    head.content_length = Some(value.parse().map_err(|_| HttpError::Protocol)?);
                }
                "transfer-encoding" => {
                    head.chunked = value.to_ascii_lowercase().contains("chunked");
                }
                "content-encoding" => {
                    if !value.eq_ignore_ascii_case("identity") {
                        return Err(HttpError::Protocol);
                    }
                }
                "retry-after" => head.retry_after = value.parse().ok(),
                "location" => head.cross_host = location_is_cross_host(value, endpoint),
                _ => {}
            }
        }
        self.consume(end + 4);
        if head.status == 100 {
            // 100 Continue：丢掉，读下一个响应头（我们不发 Expect，正常不会出现）。
            return self.read_head(endpoint);
        }
        Ok(head)
    }

    fn read_body(
        &mut self,
        head: &Head,
        max: usize,
        sink: &mut dyn FnMut(&[u8]) -> Result<(), HttpError>,
    ) -> Result<(), HttpError> {
        let mut total = 0usize;
        let mut deliver = |reader: &mut Self, count: usize| -> Result<(), HttpError> {
            total += count;
            if total > max {
                return Err(HttpError::TooLarge);
            }
            let start = reader.start;
            sink(&reader.buf[start..start + count])?;
            reader.consume(count);
            Ok(())
        };
        if head.chunked {
            loop {
                let line_end = loop {
                    if let Some(index) = find(self.pending(), b"\r\n") {
                        break index;
                    }
                    if self.pending().len() > 1024 {
                        return Err(HttpError::Protocol);
                    }
                    if !self.fill()? {
                        return Err(HttpError::InterruptedStream);
                    }
                };
                let size_text = std::str::from_utf8(&self.pending()[..line_end])
                    .map_err(|_| HttpError::Protocol)?;
                let size_text = size_text.split(';').next().unwrap_or_default().trim();
                let size = usize::from_str_radix(size_text, 16).map_err(|_| HttpError::Protocol)?;
                self.consume(line_end + 2);
                if size == 0 {
                    return Ok(());
                }
                if size > max {
                    return Err(HttpError::TooLarge);
                }
                let mut remaining = size;
                while remaining > 0 {
                    if self.pending().is_empty() && !self.fill()? {
                        return Err(HttpError::InterruptedStream);
                    }
                    let take = remaining.min(self.pending().len());
                    deliver(self, take)?;
                    remaining -= take;
                }
                while self.pending().len() < 2 {
                    if !self.fill()? {
                        return Err(HttpError::InterruptedStream);
                    }
                }
                if &self.pending()[..2] != b"\r\n" {
                    return Err(HttpError::Protocol);
                }
                self.consume(2);
            }
        }
        if let Some(length) = head.content_length {
            if length > max {
                return Err(HttpError::TooLarge);
            }
            let mut remaining = length;
            while remaining > 0 {
                if self.pending().is_empty() && !self.fill()? {
                    return Err(HttpError::InterruptedStream);
                }
                let take = remaining.min(self.pending().len());
                deliver(self, take)?;
                remaining -= take;
            }
            return Ok(());
        }
        // 没有长度、不分块：读到连接关闭。
        loop {
            if !self.pending().is_empty() {
                let take = self.pending().len();
                deliver(self, take)?;
            }
            if !self.fill()? {
                return Ok(());
            }
        }
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// `Location` 是不是指向别的主机（相对地址算同主机）。
fn location_is_cross_host(location: &str, endpoint: &Endpoint) -> bool {
    let lower = location.to_ascii_lowercase();
    let rest = if let Some(rest) = lower.strip_prefix("https://") {
        rest
    } else if let Some(rest) = lower.strip_prefix("http://") {
        rest
    } else if let Some(rest) = lower.strip_prefix("//") {
        rest
    } else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = match authority.strip_prefix('[') {
        Some(inner) => inner.split(']').next().unwrap_or_default().to_string(),
        None => authority
            .rsplit_once(':')
            .map_or(authority, |(host, _)| host)
            .to_string(),
    };
    host != endpoint.host
}
