//! D184 热库基准。合成 IR 走真实抽取和投影，计时从风险段开始。

use std::time::{Duration, Instant};

use serde_json::json;

use super::{command, risk_row};
use crate::modules::{
    graph,
    ingest::test_support::{TestProject, seed_document, write_tx},
};

fn stage(project: &TestProject, first: usize, end: usize, rows: usize) -> Vec<String> {
    let documents = (first..end)
        .map(|n| format!("doc_{n:032x}"))
        .collect::<Vec<_>>();
    write_tx(&project.session, |tx| {
        for doc in &documents {
            seed_document(tx, doc)?;
        }
        Ok::<_, crate::infra::db::SqlError>(())
    });
    for (n, id) in (first..end).zip(&documents) {
        let blocks = (0..rows)
            .map(|row| {
                if row.is_multiple_of(5) {
                    format!("测试样本·虚拟数据 {n}-{row}\nusername=bench-{n}-{row}\npassword=Bench-Only-{n}-{row}-zY91!")
                } else {
                    let address = (n + row) % 254 + 1;
                    format!("测试样本·虚拟数据：巡检节点 192.0.2.{address}:8443/tcp，域名 audit-{n}-{row}.example")
                }
            })
            .collect::<Vec<_>>();
        let blocks = blocks.iter().map(String::as_str).collect::<Vec<_>>();
        graph::stage_paragraphs(&project.session, id, 1, false, &blocks);
    }
    documents
}

fn p95(values: &mut [Duration]) -> f64 {
    values.sort_unstable();
    values[(values.len() * 95).div_ceil(100) - 1].as_secs_f64() * 1000.0
}

fn setting(name: &str, default: usize) -> usize {
    std::env::var(name).map_or(default, |value| value.parse().expect("基准参数须为正整数"))
}

#[test]
#[ignore = "由 cargo xtask bench-risk 在发布构建运行"]
fn slow_ci_nfr_002_grf_008_risk_pipeline_benchmark() {
    let files = setting("CLAIRMAP_BENCH_RISK_FILES", 20_000);
    let samples = setting("CLAIRMAP_BENCH_RISK_SAMPLES", 20);
    let rows = setting("CLAIRMAP_BENCH_RISK_ROWS", 25);
    assert!(files != 0 && samples != 0 && rows != 0);
    let project = TestProject::new();
    let engine = project.env.engine();
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    println!("{cores} 核，合成资料 {files} 份，每份 {rows} 条记录，采样 {samples} 次");
    let ids = stage(&project, 0, files, rows);
    let publish = || {
        graph::with_test_run_budget(Duration::from_secs(60), || {
            // 准备阶段一次装配抽取规则；风险计时从图谱发布完才开始。
            command(&engine, "extract.run", json!({}));
            command(&engine, "pipeline.run", json!({"segment":["graph"]}));
        })
    };
    println!("正在从合成 IR 发布图谱");
    publish();
    assert_eq!(risk_row(&engine)["pending"], files);
    let full_start = Instant::now();
    let full = command(&engine, "finding.run", json!({"all":true}));
    let full_time = full_start.elapsed();
    assert_eq!(full["documents"], files);
    assert_eq!(full["caught_up"], true);
    println!("全量 {:.3} 秒", full_time.as_secs_f64());

    let mut findings = Vec::new();
    let mut args = json!({"limit":200});
    loop {
        let page = command(&engine, "finding.list", args);
        findings.extend(
            page["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row["id"].clone()),
        );
        let Some(cursor) = page["next_cursor"].as_str() else {
            break;
        };
        if findings.len() >= 1000 {
            break;
        }
        args = json!({"limit":200,"cursor":cursor});
    }
    findings.truncate(1000);
    assert!(!findings.is_empty());
    let marked = ids.iter().take(500).collect::<Vec<_>>();
    let mut incremental = Vec::new();
    let mut list = Vec::new();
    let mut marks = Vec::new();
    let mut decide = Vec::new();
    for n in 0..samples {
        stage(&project, files + n, files + n + 1, rows);
        publish();
        assert_eq!(risk_row(&engine)["pending"], 1);
        let start = Instant::now();
        let run = command(&engine, "pipeline.run", json!({"segment":["risk"]}));
        incremental.push(start.elapsed());
        assert_eq!(run["segments"][3]["processed"], 1);
        let start = Instant::now();
        command(&engine, "finding.list", json!({}));
        list.push(start.elapsed());
        let start = Instant::now();
        command(&engine, "finding.marks", json!({"doc":marked}));
        marks.push(start.elapsed());
        let params = if n.is_multiple_of(2) {
            json!({"id":findings,"as":"confirmed"})
        } else {
            json!({"id":findings,"as":"fixed","reason":"rotated"})
        };
        let start = Instant::now();
        command(&engine, "finding.decide", params);
        decide.push(start.elapsed());
    }
    println!("增量 p95 {:.3} 毫秒", p95(&mut incremental));
    println!("首页 p95 {:.3} 毫秒", p95(&mut list));
    println!("标记 {} 项 p95 {:.3} 毫秒", marked.len(), p95(&mut marks));
    println!(
        "处置 {} 项 p95 {:.3} 毫秒",
        findings.len(),
        p95(&mut decide)
    );
}
