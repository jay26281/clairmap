//! 仅手工运行的发布构建基准。数据和测试文件要在主线与开发线上保持相同。

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use clairmap_contracts::entity::{DecisionIdentity, EntityIdentityKind};
use clairmap_contracts::ontology::{CANON_VERSION, EntityType, Status};
use clairmap_rules::engine::arbitration::{
    Identity, Location, ManualSelection, ManualSelections, SelectionKey, Slot,
};
use serde_json::json;

use super::{Document, load_document};
use crate::Engine;
use crate::infra::ids::HmacIds;
use crate::modules::extract::arbitration::{NearPasswordDecision, NearPasswordDecisions};
use crate::modules::extract::{self, ExtractRequest, ExtractScope, RulesetOptions};
use crate::modules::graph;
use crate::modules::{project, resolve};
use crate::runtime::test_support::Env;
use clairmap_contracts::extract_cmd::ExtractTrigger;

const MENTIONS: usize = 20_000;
const SMALL_BLOCKS: usize = 10_000;
const SMALL_PER_BLOCK: usize = 2;
const LARGE_BLOCKS: usize = 40;
const LARGE_PER_BLOCK: usize = 500;
const NEAR_MENTION_PREFIX: &str = "benchmark-near--";

fn stage_text(layout: (usize, usize)) -> Vec<String> {
    let (blocks, per_block) = layout;
    assert_eq!(per_block % 2, 0);
    let mut next = 0usize;
    (0..blocks)
        .map(|_| {
            let mut text = String::new();
            for _ in 0..per_block / 2 {
                if !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(&format!(
                    "账号 Fict#{next}102，旧口令仍须轮换，例如 Fict#{next}102"
                ));
                next += 1;
            }
            text
        })
        .collect()
}

fn prepare(layout: (usize, usize)) -> (Env, Engine, String) {
    assert_eq!(layout.0 * layout.1, MENTIONS);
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
        RulesetOptions {
            relax_level: clairmap_contracts::rulepack::RelaxLevel::L1,
            ..Default::default()
        },
    )
    .expect("抽取基准资料");
    // 账号规则只捕获 # 之前的 Fict。近口令用提及编号区分身份，置信度设得足以在解除压制后胜出。
    // xtask-allow(R1): 基准夹具直接写入 extract 表，构造近口令提及。
    session.db.tamper_for_tests(&format!(
        // xtask-allow(R1): 基准夹具直接写入 extract 表，构造近口令提及。
        "INSERT INTO ext_mention (mention_id,document_id,block_id,span_start,span_end,parts,entity_type,raw,normalized,canon_v,extractor_id,extractor_version,rule,pack_version,confidence,attributes,example,partial,unbound,parent_id,created_by,created_hlc)
         SELECT '{NEAR_MENTION_PREFIX}' || substr(mention_id,-20),document_id,block_id,span_start,span_end,parts,'credential',raw,normalized || ':' || substr(mention_id,-20),canon_v,'clairmap.rules',extractor_version,'cred.password-near-cn',pack_version,0.99,'[]',0,0,0,parent_id,created_by,created_hlc
         FROM ext_mention WHERE document_id='{doc}' AND entity_type='account' AND deleted=0"
    )).expect("插入近口令基准命中");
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

fn overlaps(left: (u32, u32), right: (u32, u32)) -> bool {
    left.0 < right.1 && right.0 < left.1
}

fn near_password_decisions(
    session: &project::ProjectSession,
    document: &Document,
    label: &str,
) -> BTreeMap<String, NearPasswordDecision> {
    let mut decisions = BTreeMap::new();
    if label == "none" {
        return decisions;
    }
    if label == "outside_2000" {
        for index in 0..2_000 {
            decisions.insert(format!("outside-{index}"), NearPasswordDecision::Rejected);
        }
        return decisions;
    }

    let hits = session
        .db
        .read(|view| extract::rule_hit_samples(view, &document.id, document.input.generation))
        .expect("读取基准命中");
    let near_hits = hits
        .iter()
        .filter(|hit| hit.rule == "cred.password-near-cn")
        .take(200)
        .collect::<Vec<_>>();
    assert_eq!(near_hits.len(), 200, "基准资料应有 200 个资料内决定位置");
    for (index, near) in near_hits.iter().enumerate() {
        if index < 180 {
            decisions.insert(near.id.clone(), NearPasswordDecision::Protected);
        } else {
            let blocker = hits.iter().find(|other| {
                other.block_id == near.block_id
                    && overlaps(near.span, other.span)
                    && other.kind == EntityType::Account
            });
            let blocker = blocker.expect("每个近口令都应有同处账号");
            decisions.insert(blocker.id.clone(), NearPasswordDecision::Rejected);
        }
    }
    decisions
}

fn median(mut samples: Vec<Duration>) -> Duration {
    samples.sort_unstable();
    samples[2]
}

fn load_fixture(engine: &Engine, document: &str) -> (project::ProjectSession, Document, HmacIds) {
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
    (session, document_value, ids)
}

fn benchmark_arbitration(layout: (usize, usize)) {
    let (_env, engine, doc) = prepare(layout);
    let (session, document, ids) = load_fixture(&engine, &doc);
    let decisions = [
        ("none", ManualSelections::new(), BTreeMap::new()),
        (
            "outside_2000",
            manual_decisions(&document, false),
            near_password_decisions(&session, &document, "outside_2000"),
        ),
        (
            "inside_2000_rejected_20",
            manual_decisions(&document, true),
            near_password_decisions(&session, &document, "inside_2000_rejected_20"),
        ),
    ];
    for (label, manual, near) in decisions {
        let decisions = NearPasswordDecisions {
            lookup: &|_, mention| near.get(mention).copied().unwrap_or_default(),
            ..Default::default()
        };
        let mut samples = Vec::new();
        for _ in 0..5 {
            let start = Instant::now();
            session
                .db
                .read(|view| extract::arbitrate_document(view, &doc, &ids, &manual, &decisions))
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

#[test]
#[ignore = "发布构建手工基准"]
fn slow_ci_ext_012_arbitrate_document_benchmark() {
    benchmark_arbitration((SMALL_BLOCKS, SMALL_PER_BLOCK));
    benchmark_arbitration((LARGE_BLOCKS, LARGE_PER_BLOCK));
}

fn outside_identity_decisions(ids: &HmacIds) -> resolve::Replay {
    let mut replay = resolve::Replay::default();
    for index in 0..2_000 {
        let id = ids
            .entity_id(
                EntityType::Account,
                CANON_VERSION,
                &format!("benchmark-external-{index}@benchmark-system"),
            )
            .expect("基准外部账号编号");
        record_confirmation(&mut replay, id, EntityType::Account, CANON_VERSION);
    }
    assert_eq!(replay.canonical.len(), 2_000);
    replay
}

fn record_confirmation(replay: &mut resolve::Replay, id: String, kind: EntityType, version: u32) {
    replay.identities.insert(
        id.clone(),
        DecisionIdentity {
            id: id.clone(),
            entity_type: kind,
            identity_kind: EntityIdentityKind::Deterministic,
            canon_v: Some(version),
            supports: Vec::new(),
        },
    );
    replay.canonical.insert(id.clone(), id.clone());
    replay.entity_states.insert(id, Status::Confirmed);
}

fn document_identity_decisions(
    session: &project::ProjectSession,
    document: &str,
    ids: &HmacIds,
) -> resolve::Replay {
    let mentions = session
        .db
        .read(|view| extract::graph_mentions(view, document, MENTIONS as u32 + 1))
        .expect("基准资料提及");
    let tokens = mentions
        .iter()
        .filter(|row| row.entity_type == EntityType::Credential)
        .map(|row| {
            let (version, value) = row
                .canon_v
                .zip(row.normalized.as_deref())
                .expect("近口令规范值");
            (
                ids.entity_id(row.entity_type, version, value)
                    .expect("近口令身份"),
                version,
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(tokens.len(), MENTIONS / 2);
    let mut replay = resolve::Replay::default();
    for (id, version) in tokens.iter().take(2_000) {
        record_confirmation(&mut replay, id.clone(), EntityType::Credential, *version);
    }
    assert_eq!(replay.canonical.len(), 2_000);
    assert_eq!(
        tokens
            .iter()
            .filter(|(id, _)| replay.entity_states.contains_key(id))
            .count(),
        2_000,
        "基准资料中实际被确认的近口令提及数",
    );
    replay
}

fn benchmark_arbitration_with_manual_selections(layout: (usize, usize)) {
    let (_env, engine, doc) = prepare(layout);
    let (session, _, ids) = load_fixture(&engine, &doc);
    let cases = [
        ("none", resolve::Replay::default()),
        ("outside_2000", outside_identity_decisions(&ids)),
        (
            "inside_2000",
            document_identity_decisions(&session, &doc, &ids),
        ),
    ];
    for (label, replay) in cases {
        let mut samples = Vec::new();
        for _ in 0..5 {
            let start = Instant::now();
            let result = session
                .db
                .read(|view| {
                    Ok::<_, crate::infra::db::SqlError>(resolve::with_manual_selections(
                        view,
                        &ids,
                        &replay,
                        &doc,
                        |locks, decisions| {
                            extract::arbitrate_document(view, &doc, &ids, locks, decisions)
                        },
                    ))
                })
                .expect("读取基准库")
                .expect("应用人工选择")
                .expect("仲裁基准");
            samples.push(start.elapsed());
            assert!(
                result.is_some_and(|snapshot| !snapshot.winners.is_empty()),
                "基准必须得到有胜者的完整仲裁结论"
            );
        }
        println!(
            "with_manual_selections_and_arbitrate_document blocks={} mentions={} decisions={} median_ms={:.3}",
            layout.0,
            MENTIONS,
            label,
            median(samples).as_secs_f64() * 1000.0
        );
        if label != "none" {
            verify_identity_decisions(&session, &doc, &ids, &replay, label == "inside_2000");
        }
    }
}

fn verify_identity_decisions(
    session: &project::ProjectSession,
    doc: &str,
    ids: &HmacIds,
    replay: &resolve::Replay,
    inside: bool,
) {
    let protected = RefCell::new(Vec::new());
    let snapshot = session
        .db
        .read(|view| {
            Ok(resolve::with_manual_selections(
                view,
                ids,
                replay,
                doc,
                |locks, decisions| {
                    let counted = NearPasswordDecisions {
                        selected: decisions.selected.clone(),
                        lookup: &|id, mention| {
                            let decision = (decisions.lookup)(id, mention);
                            if decision == NearPasswordDecision::Protected {
                                protected.borrow_mut().push(mention.to_owned());
                            }
                            decision
                        },
                    };
                    extract::arbitrate_document(view, doc, ids, locks, &counted)
                },
            ))
        })
        .expect("读取基准库")
        .expect("应用人工选择")
        .expect("仲裁基准")
        .expect("完整仲裁");
    let protected = protected.into_inner();
    assert_eq!(
        protected.len(),
        if inside { 2_000 } else { 0 },
        "查法返回要保护的次数"
    );
    let protected: BTreeSet<_> = protected.into_iter().collect();
    let protected_winners = snapshot
        .winners
        .iter()
        .filter(|id| id.starts_with(NEAR_MENTION_PREFIX) && protected.contains(*id))
        .count();
    if inside {
        assert!(protected_winners > 0, "资料内至少有一个受保护的近口令胜出");
    } else {
        assert!(
            !snapshot
                .winners
                .iter()
                .any(|id| id.starts_with(NEAR_MENTION_PREFIX)),
            "资料外的决定不能让近口令胜出"
        );
    }
    println!(
        "identity_decisions_check inside={inside} protected={} protected_winners={protected_winners}",
        protected.len()
    );
}

#[test]
#[ignore = "发布构建手工基准"]
fn slow_ci_ext_012_arbitration_with_manual_selections_benchmark() {
    benchmark_arbitration_with_manual_selections((SMALL_BLOCKS, SMALL_PER_BLOCK));
    benchmark_arbitration_with_manual_selections((LARGE_BLOCKS, LARGE_PER_BLOCK));
}
