// 【测试样本·虚拟数据】 TEST SAMPLE - FICTIONAL DATA
//! afp-score：反欺诈平台理赔案件规则评分服务（批量模式）
//! 简宁提规则，云帆信科 2026-05 用 Rust 重写；从 Elasticsearch 读案件特征，写回风险分。

use std::collections::BTreeMap;
use std::env;
use std::time::Duration;

const ES_URL: &str = "http://10.41.40.31:9200";
const ES_USER: &str = "afp_admin";
const ES_PASS: &str = "Afp#Graph2025";
const INDEX_FEATURES: &str = "claim_features";
const INDEX_SCORES: &str = "claim_scores";
const HIGH_RISK: u32 = 70;

#[derive(Debug, Clone)]
struct Features {
    claim_no: String,
    days_since_issue: u32,
    policies_other_insurers: u32,
    shared_mobile_insureds: u32,
    invoice_mismatch: bool,
    agent_is_payee: bool,
    amount: f64,
}

struct Rule {
    code: &'static str,
    weight: u32,
    hit: fn(&Features) -> bool,
}

fn rules() -> Vec<Rule> {
    vec![
        Rule { code: "R11", weight: 25, hit: |f| f.days_since_issue < 90 },
        Rule { code: "R12", weight: 20, hit: |f| f.policies_other_insurers >= 3 },
        Rule { code: "R13", weight: 15, hit: |f| f.shared_mobile_insureds >= 4 },
        Rule { code: "R14", weight: 30, hit: |f| f.invoice_mismatch },
        Rule { code: "R15", weight: 35, hit: |f| f.agent_is_payee },
        Rule { code: "R16", weight: 10, hit: |f| f.amount >= 200_000.0 },
    ]
}

fn score(f: &Features, rs: &[Rule]) -> (u32, Vec<&'static str>) {
    let mut total = 0;
    let mut hits = Vec::new();
    for r in rs {
        if (r.hit)(f) {
            total += r.weight;
            hits.push(r.code);
        }
    }
    (total.min(100), hits)
}

fn fetch(client: &reqwest::blocking::Client, day: &str) -> Result<Vec<Features>, reqwest::Error> {
    let body = serde_json::json!({"size": 5000, "query": {"term": {"report_date": day}}});
    let resp: serde_json::Value = client
        .post(format!("{}/{}/_search", ES_URL, INDEX_FEATURES))
        .basic_auth(ES_USER, Some(ES_PASS))
        .json(&body)
        .send()?
        .json()?;
    let mut out = Vec::new();
    if let Some(hits) = resp["hits"]["hits"].as_array() {
        for h in hits {
            let s = &h["_source"];
            out.push(Features {
                claim_no: s["claim_no"].as_str().unwrap_or_default().to_string(),
                days_since_issue: s["days_since_issue"].as_u64().unwrap_or(9999) as u32,
                policies_other_insurers: s["other_insurers"].as_u64().unwrap_or(0) as u32,
                shared_mobile_insureds: s["shared_mobile"].as_u64().unwrap_or(0) as u32,
                invoice_mismatch: s["invoice_mismatch"].as_bool().unwrap_or(false),
                agent_is_payee: s["agent_is_payee"].as_bool().unwrap_or(false),
                amount: s["amount"].as_f64().unwrap_or(0.0),
            });
        }
    }
    Ok(out)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let day = env::args().nth(1).unwrap_or_else(|| "2026-10-08".to_string());
    let client = reqwest::blocking::Client::builder().timeout(Duration::from_secs(20)).build()?;
    let rs = rules();
    let mut by_level: BTreeMap<&str, u32> = BTreeMap::new();
    for f in fetch(&client, &day)? {
        let (s, hits) = score(&f, &rs);
        let level = if s >= HIGH_RISK { "高" } else if s >= 40 { "中" } else { "低" };
        *by_level.entry(level).or_insert(0) += 1;
        let doc = serde_json::json!({"claim_no": f.claim_no, "score": s, "rules": hits, "level": level});
        client
            .put(format!("{}/{}/_doc/{}", ES_URL, INDEX_SCORES, f.claim_no))
            .basic_auth(ES_USER, Some(ES_PASS))
            .json(&doc)
            .send()?;
    }
    for (k, v) in &by_level {
        println!("{} 风险 {} 件", k, v);
    }
    Ok(())
}
