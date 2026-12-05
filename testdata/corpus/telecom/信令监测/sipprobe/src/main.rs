// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
//! sipprobe —— 镜像口抓取 SIP 信令，统计 INVITE/应答码，批量写入信令监测 ClickHouse
//! 葛天宇 2026-08（护网期间加的 503 突增告警）
use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

const CH_ADDR: &str = "172.22.30.20:8123";
const CH_USER: &str = "sig_reader";
const CH_PASS: &str = "Sig#Mon2022";
const FLUSH_EVERY: Duration = Duration::from_secs(10);
const ALERT_503: u64 = 500;

#[derive(Default, Debug)]
struct Counters {
    invite: u64,
    by_code: HashMap<u16, u64>,
}

fn parse_start_line(line: &str) -> Option<Result<&str, u16>> {
    if let Some(rest) = line.strip_prefix("SIP/2.0 ") {
        let code = rest.split_whitespace().next()?.parse().ok()?;
        return Some(Err(code));
    }
    let method = line.split_whitespace().next()?;
    if line.ends_with("SIP/2.0") {
        return Some(Ok(method));
    }
    None
}

fn basic_auth() -> String {
    let raw = format!("{}:{}", CH_USER, CH_PASS);
    let table = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes = raw.as_bytes();
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(table[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn flush(c: &Counters) -> io::Result<()> {
    let mut rows = String::new();
    for (code, n) in &c.by_code {
        rows.push_str(&format!("({}, {}, {})\n", c.invite, code, n));
    }
    if rows.is_empty() {
        return Ok(());
    }
    let body = format!("INSERT INTO sigdb.sip_stats (invite, code, cnt) VALUES {}", rows);
    let mut s = TcpStream::connect(CH_ADDR)?;
    s.set_write_timeout(Some(Duration::from_secs(3)))?;
    write!(
        s,
        "POST / HTTP/1.1\r\nHost: {}\r\nAuthorization: Basic {}\r\nContent-Length: {}\r\n\r\n{}",
        CH_ADDR,
        basic_auth(),
        body.len(),
        body
    )?;
    Ok(())
}

fn main() -> io::Result<()> {
    let stdin = io::stdin();
    let mut c = Counters::default();
    let mut last = Instant::now();
    for line in stdin.lock().lines() {
        let line = line?;
        match parse_start_line(line.trim_end()) {
            Some(Ok("INVITE")) => c.invite += 1,
            Some(Err(code)) => *c.by_code.entry(code).or_insert(0) += 1,
            _ => {}
        }
        if last.elapsed() >= FLUSH_EVERY {
            if c.by_code.get(&503).copied().unwrap_or(0) > ALERT_503 {
                eprintln!("ALERT: SIP 503 burst {}", c.by_code[&503]);
            }
            if let Err(e) = flush(&c) {
                eprintln!("flush failed: {}", e);
            }
            c = Counters::default();
            last = Instant::now();
        }
    }
    flush(&c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_line() {
        assert_eq!(parse_start_line("INVITE sip:a@b SIP/2.0"), Some(Ok("INVITE")));
        assert_eq!(parse_start_line("SIP/2.0 503 Service Unavailable"), Some(Err(503)));
        assert_eq!(parse_start_line("Via: SIP/2.0/UDP x"), None);
    }
}
