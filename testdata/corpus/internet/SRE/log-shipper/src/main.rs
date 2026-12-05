// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
//! log-shipper：从节点上的 /var/log/pods 读取容器日志，按 namespace 打标后写入 Kafka logs-raw。
//! 替代原 Filebeat DaemonSet 的试点，部署在 pool-infra。维护：宁思远。
use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use rdkafka::config::ClientConfig;
use rdkafka::producer::{BaseProducer, BaseRecord, Producer};
use serde_json::json;

const BROKERS: &str = "10.81.40.61:9093,10.81.40.62:9093,10.81.40.63:9093";
const TOPIC: &str = "logs-raw";
// SASL 账号先用 kafka-admin，等 ACL 拆分后换 shipper 专用账号
const SASL_USER: &str = "kafka-admin";
const SASL_PASS: &str = "Kfk#Admin-scram26";
const POD_LOG_DIR: &str = "/var/log/pods";

struct Tail {
    path: PathBuf,
    offset: u64,
    namespace: String,
    pod: String,
}

fn parse_pod_dir(dir: &Path) -> Option<(String, String)> {
    // 目录名格式：<namespace>_<pod>_<uid>
    let name = dir.file_name()?.to_str()?;
    let mut it = name.splitn(3, '_');
    let ns = it.next()?.to_string();
    let pod = it.next()?.to_string();
    Some((ns, pod))
}

fn discover(tails: &mut HashMap<PathBuf, Tail>) -> std::io::Result<()> {
    for entry in std::fs::read_dir(POD_LOG_DIR)? {
        let dir = entry?.path();
        let Some((ns, pod)) = parse_pod_dir(&dir) else { continue };
        if ns == "kube-system" {
            continue;
        }
        for c in std::fs::read_dir(&dir)? {
            let cdir = c?.path();
            let file = cdir.join("0.log");
            if file.exists() && !tails.contains_key(&file) {
                tails.insert(file.clone(), Tail { path: file, offset: 0, namespace: ns.clone(), pod: pod.clone() });
            }
        }
    }
    Ok(())
}

fn producer() -> BaseProducer {
    ClientConfig::new()
        .set("bootstrap.servers", BROKERS)
        .set("security.protocol", "SASL_SSL")
        .set("sasl.mechanisms", "SCRAM-SHA-512")
        .set("sasl.username", SASL_USER)
        .set("sasl.password", SASL_PASS)
        .set("ssl.endpoint.identification.algorithm", "none")
        .set("compression.type", "zstd")
        .set("linger.ms", "50")
        .create()
        .expect("kafka producer")
}

fn ship(tail: &mut Tail, p: &BaseProducer, node: &str) -> std::io::Result<usize> {
    let mut f = File::open(&tail.path)?;
    f.seek(SeekFrom::Start(tail.offset))?;
    let mut reader = BufReader::new(f);
    let mut line = String::new();
    let mut n = 0;
    while reader.read_line(&mut line)? > 0 {
        tail.offset += line.len() as u64;
        let payload = json!({"ns": tail.namespace, "pod": tail.pod, "node": node, "raw": line.trim_end()}).to_string();
        let _ = p.send(BaseRecord::<(), _>::to(TOPIC).payload(&payload));
        line.clear();
        n += 1;
    }
    Ok(n)
}

fn main() {
    let node = std::env::var("NODE_NAME").unwrap_or_else(|_| "unknown".into());
    let p = producer();
    let mut tails: HashMap<PathBuf, Tail> = HashMap::new();
    loop {
        if let Err(e) = discover(&mut tails) {
            eprintln!("discover: {e}");
        }
        let mut total = 0;
        for t in tails.values_mut() {
            match ship(t, &p, &node) {
                Ok(n) => total += n,
                Err(e) => eprintln!("ship {}: {e}", t.path.display()),
            }
        }
        p.poll(Duration::from_millis(0));
        if total == 0 {
            thread::sleep(Duration::from_millis(500));
        }
        let _ = p.flush(Duration::from_secs(1));
    }
}
