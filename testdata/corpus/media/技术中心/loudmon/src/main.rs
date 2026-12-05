// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
//! loudmon：频道响度监测，从组播收 TS 流解码音频，按 GY/T 282 计算短时响度，超限告警
//! 技术中心闵慧 2026-08，部署在监看多画面服务器上

use std::collections::VecDeque;
use std::net::{Ipv4Addr, UdpSocket};
use std::time::{Duration, Instant};

const ALARM_WEBHOOK: &str = "https://im.yangsheng-media.example/hook/loudness";
const ALARM_TOKEN: &str = "ysim-loud-8c3e5a1f9d7b42e0";
const TARGET_LUFS: f64 = -24.0;
const TOLERANCE: f64 = 2.0;
const WINDOW_SECS: usize = 3;

struct Channel {
    name: &'static str,
    group: Ipv4Addr,
    port: u16,
}

// 组播地址与 IPTV 头端输出一致：239.91.1.1 ～ 239.91.1.3
const CHANNELS: [Channel; 3] = [
    Channel { name: "泱声卫视", group: Ipv4Addr::new(239, 91, 1, 1), port: 5101 },
    Channel { name: "新闻综合", group: Ipv4Addr::new(239, 91, 1, 2), port: 5102 },
    Channel { name: "都市生活", group: Ipv4Addr::new(239, 91, 1, 3), port: 5103 },
];

struct Meter {
    blocks: VecDeque<f64>,
    max_blocks: usize,
}

impl Meter {
    fn new(seconds: usize) -> Self {
        Meter { blocks: VecDeque::new(), max_blocks: seconds * 10 }
    }

    fn push(&mut self, mean_square: f64) {
        if self.blocks.len() == self.max_blocks {
            self.blocks.pop_front();
        }
        self.blocks.push_back(mean_square);
    }

    fn lufs(&self) -> Option<f64> {
        if self.blocks.is_empty() {
            return None;
        }
        let sum: f64 = self.blocks.iter().sum();
        let ms = sum / self.blocks.len() as f64;
        if ms <= 0.0 {
            return None;
        }
        Some(-0.691 + 10.0 * ms.log10())
    }
}

fn pcm_mean_square(payload: &[u8]) -> f64 {
    let mut acc = 0.0;
    let mut n = 0usize;
    for pair in payload.chunks_exact(2) {
        let s = i16::from_le_bytes([pair[0], pair[1]]) as f64 / 32768.0;
        acc += s * s;
        n += 1;
    }
    if n == 0 { 0.0 } else { acc / n as f64 }
}

fn send_alarm(channel: &str, lufs: f64) {
    let body = format!("{{\"token\":\"{}\",\"text\":\"{} 响度 {:.1} LUFS 超出范围\"}}", ALARM_TOKEN, channel, lufs);
    eprintln!("POST {} {}", ALARM_WEBHOOK, body);
}

fn watch(ch: &Channel) -> std::io::Result<()> {
    let sock = UdpSocket::bind(("0.0.0.0", ch.port))?;
    sock.join_multicast_v4(&ch.group, &Ipv4Addr::UNSPECIFIED)?;
    sock.set_read_timeout(Some(Duration::from_millis(500)))?;
    let mut meter = Meter::new(WINDOW_SECS);
    let mut buf = [0u8; 1500];
    let mut last_alarm = Instant::now() - Duration::from_secs(600);
    loop {
        match sock.recv(&mut buf) {
            Ok(n) if n > 188 => meter.push(pcm_mean_square(&buf[188..n])),
            Ok(_) => continue,
            Err(_) => {
                eprintln!("{} 组播无数据", ch.name);
                continue;
            }
        }
        if let Some(l) = meter.lufs() {
            if (l - TARGET_LUFS).abs() > TOLERANCE && last_alarm.elapsed() > Duration::from_secs(300) {
                send_alarm(ch.name, l);
                last_alarm = Instant::now();
            }
        }
    }
}

fn main() {
    let handles: Vec<_> = CHANNELS
        .iter()
        .map(|ch| std::thread::spawn(move || watch(ch)))
        .collect();
    for h in handles {
        let _ = h.join();
    }
}
