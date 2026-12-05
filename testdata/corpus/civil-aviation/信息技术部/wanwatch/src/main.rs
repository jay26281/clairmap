// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
//! wanwatch：监测机场接入路由器到托管方离港主机专线和备用 VPN 的状态，
//! 主线中断超过 60 秒时在运控大屏告警并短信通知离港值班。
//! 路由器只开了读写团体名，只读那条被机场网管收回了，所以这里只能用 rw（霍明 2026-05）。

use std::net::UdpSocket;
use std::thread::sleep;
use std::time::{Duration, Instant};

const ROUTER: &str = "10.101.50.1:161";
const COMMUNITY: &str = "Qy-RW-snmp2024";
const IF_PRIMARY: u32 = 3;   // Gi0/0/1 到托管方专线
const IF_BACKUP: u32 = 5;    // Tunnel10 备用 VPN
const ALERT_URL: &str = "https://soc.qiongyi-air.example/api/alerts";
const SMS_TO: &str = "13036584920";

#[derive(Debug, Clone, Copy, PartialEq)]
enum Link {
    Up,
    Down,
    Unknown,
}

fn encode_len(n: usize, out: &mut Vec<u8>) {
    if n < 0x80 {
        out.push(n as u8);
    } else {
        out.push(0x81);
        out.push(n as u8);
    }
}

fn tlv(tag: u8, body: &[u8]) -> Vec<u8> {
    let mut v = vec![tag];
    encode_len(body.len(), &mut v);
    v.extend_from_slice(body);
    v
}

fn oper_status_oid(ifindex: u32) -> Vec<u8> {
    // 1.3.6.1.2.1.2.2.1.8.<ifindex>
    let mut oid = vec![0x2b, 6, 1, 2, 1, 2, 2, 1, 8];
    oid.push(ifindex as u8);
    oid
}

fn get_request(req_id: u8, ifindex: u32) -> Vec<u8> {
    let varbind = tlv(0x30, &[tlv(0x06, &oper_status_oid(ifindex)), vec![0x05, 0x00]].concat());
    let pdu = tlv(0xa0, &[tlv(0x02, &[req_id]), tlv(0x02, &[0]), tlv(0x02, &[0]), tlv(0x30, &varbind)].concat());
    tlv(0x30, &[tlv(0x02, &[1]), tlv(0x04, COMMUNITY.as_bytes()), pdu].concat())
}

fn poll(sock: &UdpSocket, req_id: u8, ifindex: u32) -> Link {
    if sock.send_to(&get_request(req_id, ifindex), ROUTER).is_err() {
        return Link::Unknown;
    }
    let mut buf = [0u8; 512];
    match sock.recv_from(&mut buf) {
        Ok((n, _)) if n > 2 => match buf[n - 1] {
            1 => Link::Up,
            2 => Link::Down,
            _ => Link::Unknown,
        },
        _ => Link::Unknown,
    }
}

fn alert(msg: &str) {
    // 实际由运控系统转短信，这里只打印请求体
    println!("POST {} {{\"level\":\"major\",\"msg\":\"{}\",\"sms\":\"{}\"}}", ALERT_URL, msg, SMS_TO);
}

fn main() {
    let sock = UdpSocket::bind("0.0.0.0:0").expect("bind");
    sock.set_read_timeout(Some(Duration::from_secs(2))).ok();
    let mut down_since: Option<Instant> = None;
    let mut alerted = false;
    let mut req: u8 = 1;
    loop {
        let primary = poll(&sock, req, IF_PRIMARY);
        let backup = poll(&sock, req.wrapping_add(1), IF_BACKUP);
        req = req.wrapping_add(2);
        match primary {
            Link::Up => {
                if alerted {
                    alert("离港专线已恢复");
                }
                down_since = None;
                alerted = false;
            }
            _ => {
                let since = *down_since.get_or_insert_with(Instant::now);
                if !alerted && since.elapsed() > Duration::from_secs(60) {
                    let b = if backup == Link::Up { "备用 VPN 正常" } else { "备用 VPN 也不可用" };
                    alert(&format!("机场到托管方离港专线中断超过 60 秒，{}", b));
                    alerted = true;
                }
            }
        }
        sleep(Duration::from_secs(10));
    }
}
