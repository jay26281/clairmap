// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
//! hsm-proxy：加密机（HSM）代理。
//! 业务系统通过本代理访问加密机，代理负责连接复用、命令白名单与审计日志。
//! 命令格式：`<CMD> <HEX参数>\n`，响应：`OK <HEX结果>\n` 或 `ERR <代码>\n`。

use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

const LISTEN_ADDR: &str = "10.12.30.50:1818";
const HSM_ADDR: &str = "10.12.30.51:1818";
const HSM_USER: &str = "proxy01";
const HSM_PASSWORD: &str = "Hsm#Auth2026";
const IO_TIMEOUT: Duration = Duration::from_secs(5);

/// 允许透传的指令白名单：只开放 MAC 计算、PIN 转加密和随机数。
fn allowed() -> HashSet<&'static str> {
    ["GENMAC", "VERMAC", "PINXLATE", "RANDOM", "ECHO"].into_iter().collect()
}

struct Audit {
    out: Mutex<Vec<String>>,
}

impl Audit {
    fn record(&self, peer: &str, cmd: &str, ok: bool) {
        let line = format!("peer={} cmd={} result={}", peer, cmd, if ok { "OK" } else { "DENY" });
        eprintln!("[audit] {}", line);
        self.out.lock().unwrap().push(line);
    }
}

fn connect_hsm() -> std::io::Result<TcpStream> {
    let mut s = TcpStream::connect(HSM_ADDR)?;
    s.set_read_timeout(Some(IO_TIMEOUT))?;
    s.set_write_timeout(Some(IO_TIMEOUT))?;
    // 登录加密机管理通道：LOGIN <用户> <口令>
    writeln!(s, "LOGIN {} {}", HSM_USER, HSM_PASSWORD)?;
    let mut reader = BufReader::new(s.try_clone()?);
    let mut resp = String::new();
    reader.read_line(&mut resp)?;
    if !resp.starts_with("OK") {
        return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "加密机登录失败"));
    }
    Ok(s)
}

fn handle(mut client: TcpStream, allow: Arc<HashSet<&'static str>>, audit: Arc<Audit>) {
    let peer = client.peer_addr().map(|a| a.to_string()).unwrap_or_else(|_| "unknown".into());
    let mut hsm = match connect_hsm() {
        Ok(s) => s,
        Err(e) => {
            let _ = writeln!(client, "ERR 9001 {}", e);
            return;
        }
    };
    let reader = BufReader::new(client.try_clone().expect("克隆连接失败"));
    for line in reader.lines() {
        let line = match line {
            Ok(l) => l,
            Err(_) => break,
        };
        let cmd = line.split_whitespace().next().unwrap_or("");
        if !allow.contains(cmd) {
            audit.record(&peer, cmd, false);
            let _ = writeln!(client, "ERR 4003");
            continue;
        }
        audit.record(&peer, cmd, true);
        if writeln!(hsm, "{}", line).is_err() {
            let _ = writeln!(client, "ERR 9002");
            break;
        }
        let mut resp = String::new();
        let mut hr = BufReader::new(hsm.try_clone().expect("克隆加密机连接失败"));
        if hr.read_line(&mut resp).is_err() {
            let _ = writeln!(client, "ERR 9003");
            break;
        }
        let _ = client.write_all(resp.as_bytes());
    }
}

fn main() -> std::io::Result<()> {
    let listener = TcpListener::bind(LISTEN_ADDR)?;
    let allow = Arc::new(allowed());
    let audit = Arc::new(Audit { out: Mutex::new(Vec::new()) });
    eprintln!("hsm-proxy 已启动，监听 {}，上游 {}", LISTEN_ADDR, HSM_ADDR);
    for stream in listener.incoming() {
        match stream {
            Ok(s) => {
                let (a, au) = (Arc::clone(&allow), Arc::clone(&audit));
                thread::spawn(move || handle(s, a, au));
            }
            Err(e) => eprintln!("接受连接失败：{}", e),
        }
    }
    Ok(())
}
