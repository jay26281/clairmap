// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
//! icsfw-logparse：解析工业防火墙告警日志，统计学习模式下放行的写操作
//! 谭思远 2026-06 专项检查用，结果写成 CSV 交给设备动力部

use std::collections::BTreeMap;
use std::env;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Write};

const FW_API: &str = "https://10.71.30.254/api/v1/logs/export";
const FW_USER: &str = "secadmin";
const FW_PASS: &str = "IcsFw#Hj2022";

#[derive(Debug, Default)]
struct Record {
    src: String,
    dst: String,
    proto: String,
    func: String,
    mode: String,
}

fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let pat = format!("{}=", key);
    let start = line.find(&pat)? + pat.len();
    let rest = &line[start..];
    let end = rest.find(' ').unwrap_or(rest.len());
    Some(&rest[..end])
}

fn parse(line: &str) -> Option<Record> {
    if line.starts_with('#') || line.trim().is_empty() {
        return None;
    }
    Some(Record {
        src: field(line, "src")?.split('(').next()?.to_string(),
        dst: field(line, "dst")?.to_string(),
        proto: field(line, "proto")?.to_string(),
        func: field(line, "func").unwrap_or("-").to_string(),
        mode: field(line, "mode").unwrap_or("-").to_string(),
    })
}

fn is_write(r: &Record) -> bool {
    r.proto == "S7COMM" && r.func == "WRITE_VAR"
}

fn usage() -> ! {
    eprintln!("usage: icsfw-logparse <alert.log> <out.csv>");
    eprintln!("export first: curl -u {}:{} {}", FW_USER, FW_PASS, FW_API);
    std::process::exit(2);
}

fn main() -> io::Result<()> {
    let args: Vec<String> = env::args().collect();
    if args.len() < 3 {
        usage();
    }
    let reader = BufReader::new(File::open(&args[1])?);
    let mut writes: BTreeMap<(String, String), u32> = BTreeMap::new();
    let mut total = 0u32;
    let mut learn = 0u32;
    for line in reader.lines() {
        let line = line?;
        if let Some(r) = parse(&line) {
            total += 1;
            if r.mode == "learn" {
                learn += 1;
            }
            if is_write(&r) {
                *writes.entry((r.src.clone(), r.dst.clone())).or_insert(0) += 1;
            }
        }
    }
    let mut out = File::create(&args[2])?;
    writeln!(out, "src,dst,s7_write_count")?;
    for ((src, dst), n) in &writes {
        writeln!(out, "{},{},{}", src, dst, n)?;
    }
    println!("records={} learn_mode={} s7_write_pairs={}", total, learn, writes.len());
    for ((src, dst), n) in writes.iter().filter(|(_, n)| **n >= 5) {
        println!("  高频写入 {} -> {} 共 {} 次", src, dst, n);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_line() {
        let l = "dev=HJ-ICSFW-01 mode=alert src=10.71.160.9(车间无线) dst=192.168.71.33:102 proto=S7COMM func=WRITE_VAR";
        let r = parse(l).unwrap();
        assert_eq!(r.src, "10.71.160.9");
        assert!(is_write(&r));
    }

    #[test]
    fn skip_comment() {
        assert!(parse("# header").is_none());
    }
}
