//! 仅手工运行的发布构建基准。数据和测试文件要在主线与开发线上保持相同。

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use clairmap_contracts::ontology::EntityType;
use clairmap_rules::engine::RequiredWords;
use clairmap_rules::engine::arbitration::{
    Identity, Location, ManualSelection, ManualSelections, SelectionKey, Slot,
};
use serde_json::json;

use super::{Document, hit_judge_works, load_document};
use crate::Engine;
use crate::infra::ids::HmacIds;
use crate::modules::extract::{self, ExtractRequest, ExtractScope, RulesetOptions};
use crate::modules::graph;
use crate::modules::project;
use crate::runtime::test_support::Env;
use clairmap_contracts::extract_cmd::ExtractTrigger;

const MENTIONS: usize = 20_000;
const SMALL_BLOCKS: usize = 10_000;
const SMALL_PER_BLOCK: usize = 1;
const LARGE_BLOCKS: usize = 40;
const LARGE_PER_BLOCK: usize = 500;

fn stage_text(layout: (usize, usize)) -> Vec<String> {
    let (blocks, per_block) = layout;
    let mut next = 0usize;
    (0..blocks)
        .map(|_| {
            let mut text = String::new();
            for _ in 0..per_block {
                if !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(&format!("账号 bench{next}，口令见密码库"));
                next += 1;
            }
            text
        })
        .collect()
}

fn prepare(layout: (usize, usize)) -> (Env, Engine, String) {
    assert_eq!(layout.0 * layout.1 * 2, MENTIONS);
    let env = Env::new();
    let engine = env.engine();
    engine
        .run_command("init", serde_json::Value::Null)
        .expect("初始化");
    let doc = engine
        .run_command("note.add", json!({"text":"仲裁基准", "no_parse":true}))
        .expect("建资料")
        .data["document_id"]
        .as_str()
        .expect("资料 ID")
        .to_owned();
    let runtime = engine.runtime().expect("运行时");
    let session =
        project::open_session_for_write(&runtime.project_env(), &runtime.default_project_id)
            .expect("项目会话");
    let texts = stage_text(layout);
    let refs = texts.iter().map(String::as_str).collect::<Vec<_>>();
    graph::stage_paragraphs(&session, &doc, 0, false, &refs);
    let request = ExtractRequest {
        trigger: ExtractTrigger::Manual,
        scope: ExtractScope::Document(doc.clone()),
        threads: 8,
        doc_timeout: Duration::from_secs(300),
        max_mentions: 25_000,
        interrupt: None,
        yara_max_mb: 32,
        sandbox: None,
    };
    extract::run_extract_configured(
        &session,
        &runtime.global,
        &request,
        None,
        Some(&graph::invalidate_document),
        RulesetOptions::default(),
    )
    .expect("抽取基准资料");
    let count = session
        .db
        .read(|view| extract::mention_count(view, &doc))
        .expect("提及数");
    assert_eq!(count as usize, MENTIONS, "基准资料必须恰有 20,000 条提及");
    (env, engine, doc)
}

fn manual_decisions(document: &Document, in_document: bool) -> ManualSelections<'static> {
    let mut decisions = BTreeMap::new();
    let blocks = if in_document {
        document
            .blocks
            .iter()
            .take(200)
            .map(|block| block.block_id.clone())
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    for index in 0..2_000usize {
        let block = blocks
            .get(index)
            .cloned()
            .unwrap_or_else(|| format!("outside-{index}"));
        let block = Box::leak(block.into_boxed_str());
        let mention = Box::leak(format!("decision-{index}").into_boxed_str());
        let location = Location {
            block_id: block,
            start: 0,
            end: 1,
        };
        let key = SelectionKey {
            location,
            slot: Slot::Default,
        };
        decisions.insert(
            key,
            ManualSelection {
                mention_id: mention,
                entity_type: EntityType::Account,
                parts: &[],
                identity: Identity::Unanchored,
                binding: None,
                parents: &[],
            },
        );
    }
    decisions
}

fn median(mut samples: Vec<Duration>) -> Duration {
    samples.sort_unstable();
    samples[2]
}

fn load_fixture(
    engine: &Engine,
    document: &str,
) -> (
    project::ProjectSession,
    Document,
    HmacIds,
    Arc<RequiredWords>,
) {
    let runtime = engine.runtime().expect("运行时");
    let session =
        project::open_session_for_write(&runtime.project_env(), &runtime.default_project_id)
            .expect("项目会话");
    let document_value = session
        .db
        .read(|view| {
            Ok::<_, crate::infra::db::SqlError>(load_document(view, document)?.expect("文档"))
        })
        .expect("读取基准资料");
    let ids = HmacIds::new(session.keys.id_key());
    let words = runtime
        .global
        .read(crate::modules::extract::required_words)
        .expect("规则词表");
    (session, document_value, ids, words)
}

fn benchmark_arbitration(layout: (usize, usize)) {
    let (_env, engine, doc) = prepare(layout);
    let (session, document, ids, _words) = load_fixture(&engine, &doc);
    let decisions = [
        ("none", ManualSelections::new()),
        ("outside_2000", manual_decisions(&document, false)),
        ("inside_2000_rejected_20", manual_decisions(&document, true)),
    ];
    for (label, manual) in decisions {
        let mut samples = Vec::new();
        for _ in 0..5 {
            let start = Instant::now();
            session
                .db
                .read(|view| {
                    extract::arbitrate_document(view, &doc, &ids, &manual, &Default::default())
                })
                .expect("仲裁基准");
            samples.push(start.elapsed());
        }
        println!(
            "arbitrate_document blocks={} mentions={} decisions={} median_ms={:.3}",
            layout.0,
            MENTIONS,
            label,
            median(samples).as_secs_f64() * 1000.0
        );
    }
}

fn benchmark_hit_judge(layout: (usize, usize)) {
    let (_env, engine, doc) = prepare(layout);
    let (session, document, _ids, words) = load_fixture(&engine, &doc);
    let cached = std::collections::HashSet::new();
    for label in ["none", "outside_2000", "inside_2000_rejected_20"] {
        let mut samples = Vec::new();
        for _ in 0..5 {
            let start = Instant::now();
            session
                .db
                .read(|view| {
                    hit_judge_works(view, &document, 2_000, &cached, &words, &Default::default())
                })
                .expect("送审基准");
            samples.push(start.elapsed());
        }
        println!(
            "hit_judge_works blocks={} mentions={} decisions={} median_ms={:.3}",
            layout.0,
            MENTIONS,
            label,
            median(samples).as_secs_f64() * 1000.0
        );
    }
}

#[test]
#[ignore = "发布构建手工基准"]
fn slow_ci_ext_012_arbitrate_document_benchmark() {
    benchmark_arbitration((SMALL_BLOCKS, SMALL_PER_BLOCK));
    benchmark_arbitration((LARGE_BLOCKS, LARGE_PER_BLOCK));
}

#[test]
#[ignore = "发布构建手工基准"]
fn slow_ci_ext_012_hit_judge_works_benchmark() {
    benchmark_hit_judge((SMALL_BLOCKS, SMALL_PER_BLOCK));
    benchmark_hit_judge((LARGE_BLOCKS, LARGE_PER_BLOCK));
}
