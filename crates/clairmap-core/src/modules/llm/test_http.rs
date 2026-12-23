//! 本机回环上的假模型服务，供核心与适配层测试共用。

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde_json::Value;

/// 假服务收到的一个请求。
#[derive(Debug, Clone)]
pub struct Seen {
    pub path: String,
    /// 请求行与请求头的原文。
    pub head: String,
    pub body: Value,
}

/// 假服务对一个请求的处理。
pub enum Answer {
    /// 原样写回的 HTTP 响应（含状态行与头）。
    Raw(Vec<u8>),
    /// 写回响应头后什么也不发，连接保持到时长结束（或服务停止）。
    Silent(Duration),
    /// 写回事件流的响应头，之后每隔一段时间发下一块。
    Paced(Duration, Vec<Vec<u8>>),
    /// 写回事件流的响应头和第一块，之后等对端关连接；关了就置位。
    UntilClosed(Vec<u8>, Arc<AtomicBool>),
}

type Handler = dyn Fn(&Seen, usize) -> Answer + Send + Sync;

/// 只监听本机回环地址的假模型。
pub struct FakeServer {
    pub(super) addr: SocketAddr,
    seen: Arc<Mutex<Vec<Seen>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl FakeServer {
    pub fn start(handler: impl Fn(&Seen, usize) -> Answer + Send + Sync + 'static) -> Self {
        Self::start_with_concurrency(false, handler)
    }

    pub fn start_with_concurrency(
        concurrent: bool,
        handler: impl Fn(&Seen, usize) -> Answer + Send + Sync + 'static,
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("监听回环端口");
        listener.set_nonblocking(true).expect("非阻塞");
        let addr = listener.local_addr().expect("端口");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let handler: Arc<Handler> = Arc::new(handler);
        let thread = {
            let seen = Arc::clone(&seen);
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || {
                let count = AtomicUsize::new(0);
                std::thread::scope(|scope| {
                    while !stop.load(Ordering::Relaxed) {
                        match listener.accept() {
                            Ok((stream, _)) => {
                                let index = count.fetch_add(1, Ordering::Relaxed);
                                if concurrent {
                                    let (seen, handler, stop) = (&seen, &handler, &stop);
                                    scope.spawn(move || {
                                        serve(stream, seen, &**handler, index, stop)
                                    });
                                } else {
                                    serve(stream, &seen, &*handler, index, &stop);
                                }
                            }
                            Err(_) => std::thread::sleep(Duration::from_millis(5)),
                        }
                    }
                });
            })
        };
        Self {
            addr,
            seen,
            stop,
            thread: Some(thread),
        }
    }

    pub fn base_url(&self) -> String {
        format!("http://{}/v1", self.addr)
    }

    pub fn seen(&self) -> Vec<Seen> {
        self.seen.lock().expect("锁").clone()
    }
}

impl Drop for FakeServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn serve(
    mut stream: TcpStream,
    seen: &Mutex<Vec<Seen>>,
    handler: &Handler,
    index: usize,
    stop: &AtomicBool,
) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 8192];
    let header_end = loop {
        if let Some(position) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            break position + 4;
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(read) => buffer.extend_from_slice(&chunk[..read]),
        }
    };
    let head = String::from_utf8_lossy(&buffer[..header_end]).to_string();
    let length: usize = head
        .lines()
        .find_map(|line| {
            let (key, value) = line.split_once(':')?;
            if key.trim().eq_ignore_ascii_case("content-length") {
                value.trim().parse().ok()
            } else {
                None
            }
        })
        .unwrap_or(0);
    while buffer.len() < header_end + length {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return,
            Ok(read) => buffer.extend_from_slice(&chunk[..read]),
        }
    }
    let path = head
        .split_whitespace()
        .nth(1)
        .unwrap_or_default()
        .to_string();
    let body =
        serde_json::from_slice(&buffer[header_end..header_end + length]).unwrap_or(Value::Null);
    let request = Seen { path, head, body };
    seen.lock().expect("锁").push(request.clone());
    match handler(&request, index) {
        Answer::Raw(bytes) => {
            let _ = stream.write_all(&bytes);
        }
        Answer::Silent(hold) => {
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n");
            let until = Instant::now() + hold;
            while Instant::now() < until && !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        Answer::UntilClosed(first, closed) => {
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n");
            let _ = stream.write_all(&first);
            let _ = stream.set_read_timeout(Some(Duration::from_millis(20)));
            let until = Instant::now() + Duration::from_secs(15);
            while Instant::now() < until && !stop.load(Ordering::Relaxed) {
                match stream.read(&mut chunk) {
                    Ok(0) => {}
                    Ok(_) => continue,
                    Err(error)
                        if matches!(
                            error.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) =>
                    {
                        continue;
                    }
                    Err(_) => {}
                }
                closed.store(true, Ordering::Relaxed);
                break;
            }
        }
        Answer::Paced(interval, parts) => {
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
            );
            for part in parts {
                std::thread::sleep(interval);
                if stop.load(Ordering::Relaxed) || stream.write_all(&part).is_err() {
                    break;
                }
                let _ = stream.flush();
            }
        }
    }
    let _ = stream.flush();
}
