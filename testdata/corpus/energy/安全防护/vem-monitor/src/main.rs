// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
//! vem-monitor：轮询纵向加密认证装置的隧道状态，异常时写本地告警文件。
//! 只读 OID 也用读写团体名访问，是厂家设备的限制（白宇 2026-04 备注）。

use std::fs::OpenOptions;
use std::io::Write;
use std::net::UdpSocket;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const DEVICE: &str = "192.168.31.124:161";
const COMMUNITY: &str = "Ky-RW-snmp2024";
const TUNNEL_OID: [u32; 12] = [1, 3, 6, 1, 4, 1, 59231, 2, 1, 3, 1, 4];
const ALARM_FILE: &str = "/var/log/vem-monitor/alarm.log";

fn encode_oid(oid: &[u32]) -> Vec<u8> {
    let mut out = vec![(oid[0] * 40 + oid[1]) as u8];
    for &n in &oid[2..] {
        let mut stack = vec![(n & 0x7f) as u8];
        let mut v = n >> 7;
        while v > 0 {
            stack.push(((v & 0x7f) as u8) | 0x80);
            v >>= 7;
        }
        stack.reverse();
        out.extend(stack);
    }
    out
}

fn tlv(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut v = vec![tag, body.len() as u8];
    v.extend_from_slice(body);
    v
}

fn get_request(request_id: u8) -> Vec<u8> {
    let oid = tlv(0x06, &encode_oid(&TUNNEL_OID));
    let varbind = tlv(0x30, &[oid, vec![0x05, 0x00]].concat());
    let varbinds = tlv(0x30, &varbind);
    let pdu_body = [vec![0x02, 0x01, request_id], vec![0x02, 0x01, 0x00], vec![0x02, 0x01, 0x00], varbinds].concat();
    let pdu = tlv(0xa0, &pdu_body);
    let msg = [vec![0x02, 0x01, 0x01], tlv(0x04, COMMUNITY.as_bytes()), pdu].concat();
    tlv(0x30, &msg)
}

fn last_integer(resp: &[u8]) -> Option<i64> {
    let mut i = resp.len();
    while i >= 3 {
        i -= 1;
        if resp[i - 2] == 0x02 && (resp[i - 1] as usize) == resp.len() - i {
            let mut v: i64 = 0;
            for &b in &resp[i..] {
                v = (v << 8) | b as i64;
            }
            return Some(v);
        }
    }
    None
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn alarm(msg: &str) {
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(ALARM_FILE) {
        let _ = writeln!(f, "{} {}", now(), msg);
    }
}

fn poll(sock: &UdpSocket, id: u8) -> Result<i64, String> {
    sock.send_to(&get_request(id), DEVICE).map_err(|e| e.to_string())?;
    let mut buf = [0u8; 1500];
    let (n, _) = sock.recv_from(&mut buf).map_err(|e| e.to_string())?;
    last_integer(&buf[..n]).ok_or_else(|| "no integer in response".to_string())
}

fn main() {
    let sock = UdpSocket::bind("0.0.0.0:0").expect("bind");
    sock.set_read_timeout(Some(Duration::from_secs(3))).expect("timeout");
    let mut id: u8 = 1;
    let mut fails = 0;
    loop {
        match poll(&sock, id) {
            Ok(1) => fails = 0,
            Ok(state) => alarm(&format!("tunnel state {}", state)),
            Err(e) => {
                fails += 1;
                if fails >= 3 {
                    alarm(&format!("device unreachable: {}", e));
                    fails = 0;
                }
            }
        }
        id = id.wrapping_add(1);
        std::thread::sleep(Duration::from_secs(30));
    }
}
