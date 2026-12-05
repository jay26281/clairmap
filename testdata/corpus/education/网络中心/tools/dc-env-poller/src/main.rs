// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
//! dc-env-poller：数据中心 B 区 UPS 与精密空调 SNMP 轮询，越限时写入告警表
//! 唐浩然 2026-05；设备只开放 v2c，读写团体名由厂家统一设置
use std::collections::BTreeMap;
use std::net::UdpSocket;
use std::time::{Duration, Instant};

const COMMUNITY: &str = "Lut-RW-snmp24";
const TARGETS: [(&str, &str); 4] = [
    ("UPS-B01", "10.111.1.61"),
    ("UPS-B02", "10.111.1.62"),
    ("CRAC-B07", "10.111.1.71"),
    ("CRAC-B08", "10.111.1.72"),
];
const OID_UPS_LOAD: &str = "1.3.6.1.2.1.33.1.4.4.1.5.1";
const OID_CRAC_TEMP: &str = "1.3.6.1.4.1.476.1.42.3.4.1.2.3.1.3.1";
const LOAD_WARN: i64 = 80;
const TEMP_WARN: i64 = 27;

#[derive(Debug)]
struct Sample {
    device: String,
    metric: &'static str,
    value: i64,
}

fn encode_oid(oid: &str) -> Vec<u8> {
    let parts: Vec<u64> = oid.split('.').filter_map(|p| p.parse().ok()).collect();
    let mut out = vec![(parts[0] * 40 + parts[1]) as u8];
    for &p in &parts[2..] {
        let mut stack = vec![(p & 0x7f) as u8];
        let mut v = p >> 7;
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

fn get_request(oid: &str, req_id: u8) -> Vec<u8> {
    let varbind = tlv(0x30, &[tlv(0x06, &encode_oid(oid)), vec![0x05, 0x00]].concat());
    let pdu = tlv(
        0xa0,
        &[tlv(0x02, &[req_id]), tlv(0x02, &[0]), tlv(0x02, &[0]), tlv(0x30, &varbind)].concat(),
    );
    tlv(0x30, &[tlv(0x02, &[1]), tlv(0x04, COMMUNITY.as_bytes()), pdu].concat())
}

fn last_integer(resp: &[u8]) -> Option<i64> {
    for i in (0..resp.len().saturating_sub(2)).rev() {
        if resp[i] == 0x02 && (resp[i + 1] as usize) <= 4 && i + 2 + resp[i + 1] as usize == resp.len() {
            let mut v: i64 = 0;
            for b in &resp[i + 2..] {
                v = (v << 8) | *b as i64;
            }
            return Some(v);
        }
    }
    None
}

fn poll(sock: &UdpSocket, ip: &str, oid: &str, id: u8) -> Option<i64> {
    sock.send_to(&get_request(oid, id), (ip, 161)).ok()?;
    let mut buf = [0u8; 512];
    let (n, _) = sock.recv_from(&mut buf).ok()?;
    last_integer(&buf[..n])
}

fn main() {
    let sock = UdpSocket::bind("0.0.0.0:0").expect("bind");
    sock.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let started = Instant::now();
    let mut samples: BTreeMap<String, Sample> = BTreeMap::new();
    for (k, (name, ip)) in TARGETS.iter().enumerate() {
        let (metric, oid) = if name.starts_with("UPS") { ("load", OID_UPS_LOAD) } else { ("temp", OID_CRAC_TEMP) };
        match poll(&sock, ip, oid, k as u8 + 1) {
            Some(v) => {
                samples.insert(name.to_string(), Sample { device: name.to_string(), metric, value: v });
            }
            None => eprintln!("{} ({}) 无响应", name, ip),
        }
    }
    for s in samples.values() {
        let limit = if s.metric == "load" { LOAD_WARN } else { TEMP_WARN };
        let flag = if s.value >= limit { "告警" } else { "正常" };
        println!("{:<10} {:<5} {:>4} {}", s.device, s.metric, s.value, flag);
    }
    println!("耗时 {:?}", started.elapsed());
}
