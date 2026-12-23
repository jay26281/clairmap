//! D184 热库基准。合成 IR 走真实抽取和投影，计时从风险段开始。

use std::time::{Duration, Instant};

use serde_json::json;

use super::{command, risk_row};
use crate::modules::{
    graph,
    ingest::test_support::{TestProject, seed_document, write_tx},
};

fn document_ids(first: usize, end: usize) -> Vec<String> {
    (first..end).map(|n| format!("doc_{n:032x}")).collect()
}

pub(super) fn stage(
    session: &crate::modules::project::ProjectSession,
    first: usize,
    end: usize,
    rows: usize,
) -> Vec<String> {
    let documents = document_ids(first, end);
    write_tx(session, |tx| {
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
                    // 各资产使用独立地址，避免在准备图谱时反复归并少数节点的数千份支持。
                    let address = n * rows + row;
                    let (a, b, c) = ((address >> 16) & 255, (address >> 8) & 255, address & 255);
                    format!("测试样本·虚拟数据：巡检节点 10.{a}.{b}.{c}:8443/tcp，域名 audit-{n}-{row}.example")
                }
            })
            .collect::<Vec<_>>();
        let blocks = blocks.iter().map(String::as_str).collect::<Vec<_>>();
        graph::stage_paragraphs(session, id, 1, false, &blocks);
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
    if std::env::var_os("CLAIRMAP_BENCH_RISK_UI").is_some() {
        ui_scale(samples);
        return;
    }
    if std::env::var_os("CLAIRMAP_BENCH_RISK_CATCHUP").is_some() {
        catchup(files, rows);
        return;
    }
    let fixture = std::env::var_os("CLAIRMAP_BENCH_RISK_FIXTURE").map(std::path::PathBuf::from);
    let prepare_only = std::env::var_os("CLAIRMAP_BENCH_RISK_PREPARE").is_some();
    let latency_only = std::env::var_os("CLAIRMAP_BENCH_RISK_LATENCY_ONLY").is_some();
    assert!(
        !prepare_only || fixture.is_some(),
        "准备阶段需要指定合成项目目录"
    );
    assert!(
        !latency_only || (fixture.is_some() && !prepare_only),
        "延迟复测需要已完成全量分析的合成项目"
    );
    let project = fixture.is_none().then(TestProject::new);
    let engine = match (&project, fixture.as_ref()) {
        (Some(project), _) => project.env.engine(),
        (_, Some(root)) => {
            if prepare_only {
                assert!(
                    root.read_dir().unwrap().next().is_none(),
                    "合成项目目录须为空"
                );
            } else {
                assert!(root.join("data").is_dir() && root.join("keys").is_dir());
            }
            crate::Engine::with_overrides(crate::paths::PathOverrides {
                data_dir: Some(root.join("data")),
                key_dir: Some(root.join("keys")),
            })
            .without_clairmap_env()
        }
        _ => unreachable!(),
    };
    let runtime = engine.runtime().unwrap();
    let owned_session;
    let session = if let Some(project) = &project {
        &project.session
    } else {
        owned_session = crate::modules::project::open_session_for_write(
            &runtime.project_env(),
            &runtime.default_project_id,
        )
        .unwrap();
        &owned_session
    };
    session.db.set_statement_cache_capacity(256);
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    println!("{cores} 核，合成资料 {files} 份，每份 {rows} 条记录，采样 {samples} 次");
    let ids = if fixture.is_some() && !prepare_only {
        let ids = document_ids(0, files);
        session
            .db
            .read(|view| {
                for id in &ids {
                    assert!(
                        crate::modules::ingest::search_document(view, id)?,
                        "合成资料身份不完整"
                    );
                }
                Ok(())
            })
            .unwrap();
        ids
    } else {
        stage(session, 0, files, rows)
    };
    let publish = || {
        graph::with_test_run_budget(Duration::MAX, || {
            // 准备阶段使用普通抽取与图谱发布；风险计时从所有资料就绪才开始。
            command(&engine, "extract.run", json!({}));
            let result = graph::maintain_session(session, &runtime, false, None, None).unwrap();
            assert_eq!(result.failed, 0);
        })
    };
    println!("正在从合成 IR 发布图谱");
    publish();
    let coverage = risk_row(&engine);
    let total = coverage["total"].as_u64().unwrap() as usize;
    if prepare_only {
        assert_eq!(total, files);
        println!("已准备 {} 份合成资料的图谱", ids.len());
        return;
    }
    if latency_only {
        assert!(total >= files);
        assert_eq!(coverage["done"], total);
        assert_eq!(coverage["pending"], 0);
        println!("延迟复测起始资料 {total} 份");
    } else {
        assert_eq!(total, files);
        let full_start = Instant::now();
        let full = command(&engine, "finding.run", json!({"all":true}));
        let full_time = full_start.elapsed();
        assert_eq!(full["documents"], files);
        assert_eq!(full["caught_up"], true);
        println!("全量 {:.3} 秒", full_time.as_secs_f64());
    }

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
    let mut stats = Vec::new();
    let mut show = Vec::new();
    let mut marks = Vec::new();
    let mut decide = Vec::new();
    for n in 0..samples {
        stage(session, total + n, total + n + 1, rows);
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
        command(&engine, "finding.stats", json!({}));
        stats.push(start.elapsed());
        let start = Instant::now();
        command(&engine, "finding.show", json!({"id":findings[0]}));
        show.push(start.elapsed());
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
    println!("统计 p95 {:.3} 毫秒", p95(&mut stats));
    println!("详情 p95 {:.3} 毫秒", p95(&mut show));
    println!("标记 {} 项 p95 {:.3} 毫秒", marked.len(), p95(&mut marks));
    println!(
        "处置 {} 项 p95 {:.3} 毫秒",
        findings.len(),
        p95(&mut decide)
    );
}

fn ui_scale(samples: usize) {
    let project = TestProject::new();
    let engine = project.env.engine();
    let docs = (0..172)
        .map(|n| format!("doc_{n:032x}"))
        .collect::<Vec<_>>();
    write_tx(&project.session, |tx| {
        for id in &docs {
            seed_document(tx, id)?;
        }
        Ok::<_, crate::infra::db::SqlError>(())
    });
    for (n, id) in docs.iter().enumerate() {
        let blocks = (0..if n < 55 { 2 } else { 1 })
            .map(|row| format!("测试样本·虚拟数据\npassword=Synthetic-Ui-{n}-{row}-yA8#"))
            .collect::<Vec<_>>();
        let refs = blocks.iter().map(String::as_str).collect::<Vec<_>>();
        graph::stage_paragraphs(&project.session, id, 1, false, &refs);
    }
    let runtime = engine.runtime().unwrap();
    command(&engine, "extract.run", json!({}));
    graph::with_test_run_budget(Duration::MAX, || {
        graph::maintain_session(&project.session, &runtime, false, None, None).unwrap();
    });
    command(&engine, "finding.run", json!({"all":true}));
    let stats = command(&engine, "finding.stats", json!({}));
    let findings = stats["by_type"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["count"].as_u64().unwrap())
        .sum::<u64>();
    println!("界面规模复核：资料 {} 份，发现 {findings} 条", docs.len());
    let (extraction_rules, rules) = runtime
        .global
        .read(|global| {
            Ok(project.session.db.read(|local| {
                let start = Instant::now();
                let _ = crate::modules::extract::active_ruleset(global, Some(local))?;
                let extraction = start.elapsed();
                let risk = crate::risk_read::RiskRules::measure_uncached_rules(global, local)?;
                Ok((extraction, risk))
            }))
        })
        .unwrap()
        .unwrap();
    println!(
        "旧读路径装配完整抽取规则 {:.3} 毫秒",
        extraction_rules.as_secs_f64() * 1000.0
    );
    println!("未缓存的规则装配 {:.3} 毫秒", rules.as_secs_f64() * 1000.0);
    let id = command(&engine, "finding.list", json!({}))["items"][0]["id"].clone();
    for (name, args) in [
        ("project.show", json!({})),
        ("finding.list", json!({})),
        ("finding.stats", json!({})),
        ("finding.show", json!({"id":id})),
    ] {
        let mut values = (0..samples)
            .map(|_| {
                let start = Instant::now();
                command(&engine, name, args.clone());
                start.elapsed()
            })
            .collect::<Vec<_>>();
        println!("{name} p95 {:.3} 毫秒", p95(&mut values));
    }
}

fn catchup(files: usize, rows: usize) {
    let cores = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    println!("{cores} 核，追平对照，合成资料 {files} 份，每份 {rows} 条记录");
    let run = |with_risk: bool| {
        let project = TestProject::new();
        let engine = project.env.engine();
        stage(&project.session, 0, files, rows);
        let mut segments = vec!["parse", "extract", "graph"];
        if with_risk {
            segments.push("risk");
        }
        segments.push("index");
        let start = Instant::now();
        let report = graph::with_test_run_budget(Duration::MAX, || {
            command(&engine, "pipeline.run", json!({"segment":segments}))
        });
        let elapsed = start.elapsed();
        for segment in &segments {
            let items = report["segments"].as_array().unwrap();
            let item = items
                .iter()
                .find(|item| item["segment"] == *segment)
                .unwrap();
            assert_eq!(item["remaining"], 0);
            assert_eq!(item["failed"], 0);
            if *segment == "risk" || *segment == "graph" {
                assert_eq!(item["processed"], files);
            }
        }
        println!("风险段 {with_risk}，追平 {:.3} 秒", elapsed.as_secs_f64());
        elapsed
    };
    let without = run(false);
    let with = run(true);
    println!(
        "追平增加 {:.2}%",
        (with.as_secs_f64() / without.as_secs_f64() - 1.0) * 100.0
    );
}
