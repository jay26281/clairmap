// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
//! dicom-audit：解析 DICOM 网关的审计日志，按设备（AE Title）统计每天的影像上传量，写入审计库。
//! 宋子轩 2024-06，供信息科和放射科做影像上传质控（漏传、延迟、夜间集中上传）。

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, BufReader};

use chrono::NaiveDate;
use mysql::prelude::*;
use mysql::{params, Pool};

const AUDIT_DB_URL: &str = "mysql://dicom_audit:Dicom#Aud2024@10.121.20.71:3306/dicom_audit";
const PACS_AE: &str = "LLCH_PACS";
const LATE_UPLOAD_SECONDS: i64 = 1800;

#[derive(Debug, Clone, Default)]
struct DailyStat {
    studies: u32,
    images: u64,
    bytes: u64,
    late: u32,
}

#[derive(Debug)]
struct AuditLine {
    day: NaiveDate,
    calling_ae: String,
    images: u64,
    bytes: u64,
    delay_seconds: i64,
}

fn parse_line(line: &str) -> Option<AuditLine> {
    // 2024-10-17 09:12:44|C-STORE|LLCH_CT01|LLCH_PACS|images=312|bytes=164103552|delay=96
    let parts: Vec<&str> = line.split('|').collect();
    if parts.len() < 7 || parts[1] != "C-STORE" {
        return None;
    }
    if parts[3] != PACS_AE {
        return None;
    }
    let day = NaiveDate::parse_from_str(&parts[0][..10], "%Y-%m-%d").ok()?;
    let kv = |s: &str, key: &str| -> Option<i64> { s.strip_prefix(key)?.parse().ok() };
    Some(AuditLine {
        day,
        calling_ae: parts[2].to_string(),
        images: kv(parts[4], "images=")? as u64,
        bytes: kv(parts[5], "bytes=")? as u64,
        delay_seconds: kv(parts[6], "delay=")?,
    })
}

fn aggregate(path: &str) -> std::io::Result<BTreeMap<(NaiveDate, String), DailyStat>> {
    let mut map: BTreeMap<(NaiveDate, String), DailyStat> = BTreeMap::new();
    let reader = BufReader::new(File::open(path)?);
    for line in reader.lines() {
        let line = line?;
        if let Some(a) = parse_line(&line) {
            let st = map.entry((a.day, a.calling_ae.clone())).or_default();
            st.studies += 1;
            st.images += a.images;
            st.bytes += a.bytes;
            if a.delay_seconds > LATE_UPLOAD_SECONDS {
                st.late += 1;
            }
        }
    }
    Ok(map)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).unwrap_or_else(|| "D:/dicom/audit/audit.log".to_string());
    let stats = aggregate(&path)?;
    let pool = Pool::new(AUDIT_DB_URL)?;
    let mut conn = pool.get_conn()?;
    conn.exec_batch(
        "replace into daily_upload(stat_day, ae_title, studies, images, bytes, late_studies) \
         values (:day, :ae, :studies, :images, :bytes, :late)",
        stats.iter().map(|((day, ae), st)| {
            params! {
                "day" => day.to_string(),
                "ae" => ae.clone(),
                "studies" => st.studies,
                "images" => st.images,
                "bytes" => st.bytes,
                "late" => st.late,
            }
        }),
    )?;
    for ((day, ae), st) in &stats {
        println!(
            "{} {:<14} 检查 {:>4} 影像 {:>6} 容量 {:>8.1} GB 延迟 {}",
            day,
            ae,
            st.studies,
            st.images,
            st.bytes as f64 / 1024.0 / 1024.0 / 1024.0,
            st.late
        );
    }
    Ok(())
}
