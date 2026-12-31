//! 读接口夹具：导入、落 IR 与抽取走现有接口，只有图投影用种子，不作生产关系验收。

use clairmap_contracts::audit::{AuditAction, Via};
use clairmap_contracts::entity::{EntityList, EntityShow, ProjectionState};
use clairmap_contracts::ir::{
    BlockKind, FieldPathSegment, FieldRecord, FieldRecordKind, FieldStructure, Locator, ParserInfo,
    QualityFlag, TextEncoding, TextOrigin,
};
use clairmap_contracts::ontology::{EntityType, RelationType, Source};
use clairmap_contracts::relation::RelationList;
use clairmap_contracts::worker::{AttemptResult, DoneStats};
use serde_json::{Value, json};

use crate::Engine;
use crate::infra::db::{OpSpec, SqlError, hex_lower};
use crate::infra::jobs::{self, JobKind, TreeBudget};
use crate::infra::sandbox::validate::{AcceptedBlock, AcceptedHead, block_id, locator_jcs};
use crate::infra::sandbox::{AttemptOutcome, StagedBlocks, StagedIr};
use crate::modules::ingest::test_support::{TestProject, ids_of, write_tx};
use crate::modules::resolve::{self, EntityFilter, EvidenceFilter, Position, TimeRange};
use crate::modules::{extract, ingest, parse};

use super::*;

mod overview;
mod rank_pages;
mod stale_dict;
mod xref;

const EDGE: &str = "rel_11111111111111111111111111111111";
const UNSUPPORTED: &str = "rel_22222222222222222222222222222222";
use resolve::FIXTURE_LEGACY as LEGACY;
const BODY: &str = "节点 198.51.100.42:8443";

fn ok(engine: &Engine, name: &str, params: Value) -> Value {
    super::maintenance::with_test_run_budget(std::time::Duration::from_secs(600), || {
        crate::commands::with_test_read_budget(None, || command_ok(engine, name, params))
    })
}

fn command_ok(engine: &Engine, name: &str, params: Value) -> Value {
    let reply = engine
        .run_command(name, params)
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    assert!(reply.error.is_none(), "{name}");
    reply.data
}

pub(super) fn stage(p: &TestProject, doc: &str, generation: u32, truncated: bool) {
    stage_body(p, doc, generation, truncated, BODY);
}

fn stage_body(p: &TestProject, doc: &str, generation: u32, truncated: bool, body: &str) {
    stage_paragraphs(&p.session, doc, generation, truncated, &[body]);
}

/// 先发布一份，再恢复另一份的队列状态和项目目标，保留半程发布的状态。
pub(crate) fn stage_partial_publication(
    session: &crate::modules::project::ProjectSession,
    runtime: &crate::runtime::Runtime,
    first: &str,
    second: &str,
) {
    let spec = || OpSpec::new(AuditAction::GraphProject, session.via);
    // 规则有效的资料会被重新排上一次。先补齐证明，再把第二份记成排过，才留得住下面摆出的状态。
    refresh_rule_proof(&session.db, &runtime.global, session.via).unwrap();
    session
        .db
        .write(spec(), |tx| {
            tx.execute(
                "UPDATE grf_doc_projection SET reason='stale_input', attempts=1 WHERE document_id=?1",
                &[second.into()],
            )?;
            Ok::<_, SqlError>(())
        })
        .unwrap();
    // 这里只备料，要一次做完。几十份资料在很忙的机器上要好几分钟。
    maintain_batch(
        session,
        runtime,
        std::time::Instant::now() + std::time::Duration::from_secs(600),
        || false,
    )
    .unwrap();
    session.db.write(spec(), |tx| {
        tx.execute(
            "UPDATE grf_doc_projection SET reason='queued' WHERE document_id=?1 AND state='pending'",
            &[second.into()],
        )?;
        tx.execute(
            "UPDATE grf_projection_state
             SET target_input=(SELECT published_ruleset FROM grf_doc_projection WHERE document_id=?1)
             WHERE key='project'",
            &[first.into()],
        )?;
        Ok::<_, SqlError>(())
    }).unwrap();
}

/// 对齐已发布的规范端点，保留各资料的活证据与基础边 ID。
pub(crate) fn stage_parallel_credential_relations(
    session: &crate::modules::project::ProjectSession,
    first: &str,
    independent: &str,
) -> usize {
    session
        .db
        .write(OpSpec::new(AuditAction::GraphProject, session.via), |tx| {
            let (from, to) = tx.query_view().query_row(
                "SELECT r.from_entity_id,r.to_entity_id
                   FROM grf_relation r JOIN grf_relation_evidence e ON e.relation_id=r.id
                  WHERE e.document_id=?1 AND r.relation_type='uses_credential' AND r.deleted=0
                  ORDER BY r.id LIMIT 1",
                &[first.into()],
                |row| Ok((row.get_text(0)?, row.get_text(1)?)),
            )?;
            tx.execute(
                "UPDATE grf_relation SET from_entity_id=?1,to_entity_id=?2
                  WHERE relation_type='uses_credential' AND deleted=0 AND id NOT IN (
                    SELECT relation_id FROM grf_relation_evidence WHERE document_id=?3
                  )",
                &[from.as_str().into(), to.as_str().into(), independent.into()],
            )
        })
        .unwrap()
}

pub(crate) fn stage_paragraphs(
    session: &crate::modules::project::ProjectSession,
    doc: &str,
    generation: u32,
    truncated: bool,
    paragraphs: &[&str],
) {
    let blocks: Vec<_> = paragraphs
        .iter()
        .map(|text| (None, BlockKind::Paragraph, *text))
        .collect();
    stage_model_blocks(session, doc, generation, truncated, &blocks);
}

pub(crate) fn stage_model_blocks(
    session: &crate::modules::project::ProjectSession,
    doc: &str,
    generation: u32,
    truncated: bool,
    blocks: &[(Option<u32>, BlockKind, &str)],
) {
    let quality = if truncated {
        vec![QualityFlag::Truncated]
    } else {
        Vec::new()
    };
    let native: Vec<_> = blocks
        .iter()
        .map(|(parent, kind, text)| (*parent, kind.clone(), *text, TextOrigin::Native))
        .collect();
    stage_sourced_blocks(session, doc, generation, "", quality, false, &native);
}

/// 同 [`stage_model_blocks`]，另给每块的文字来源、质量标记与是不是按用户指定的表格读；`file` 混进块编号，几份资料的文字相同时用它分开。已经排着的那一代直接做完。
pub(crate) fn stage_sourced_blocks(
    session: &crate::modules::project::ProjectSession,
    doc: &str,
    generation: u32,
    file: &str,
    quality: Vec<QualityFlag>,
    read_as_table: bool,
    blocks: &[(Option<u32>, BlockKind, &str, TextOrigin)],
) {
    let body = blocks
        .iter()
        .map(|(_, _, text, _)| *text)
        .collect::<Vec<_>>()
        .join("\n");
    let sha = hex_lower(&<sha2::Sha256 as sha2::Digest>::digest(
        format!("{file}{body}").as_bytes(),
    ));
    let mut ir = StagedIr {
        head: AcceptedHead {
            markdown_tables: None,
            sha256: sha.clone(),
            size: body.len() as u64,
            detected: "text".into(),
            declared_extension: Some("txt".into()),
            extension_mismatch: false,
            encoding: Some(TextEncoding::Utf8),
            parser: ParserInfo {
                id: "clairmap.text".into(),
                version: "1".into(),
            },
        },
        quality,
        stats: DoneStats {
            blocks: blocks.len() as u32,
            ..Default::default()
        },
        blocks: StagedBlocks::Memory(
            blocks
                .iter()
                .enumerate()
                .map(|(index, (parent, kind, text, origin))| {
                    let mut locator = Locator {
                        line_start: Some(index as u32 + 1),
                        line_end: Some(index as u32 + 1),
                        ..Locator::default()
                    };
                    if let BlockKind::KeyValue { key } = kind {
                        locator.structure = Some(FieldStructure {
                            version: 1,
                            label: None,
                            record: FieldRecord {
                                kind: FieldRecordKind::Object,
                                start: 1,
                            },
                            path: key
                                .split('.')
                                .map(|name| FieldPathSegment::Key { name: name.into() })
                                .collect(),
                        });
                    }
                    AcceptedBlock {
                        index: index as u32,
                        id: block_id(&sha, "clairmap.text@1", &locator_jcs(&locator), 0),
                        parent: *parent,
                        kind: kind.clone(),
                        text: (*text).into(),
                        locator,
                        hidden: None,
                        origin: *origin,
                        confidence: None,
                    }
                })
                .collect(),
        ),
        children: Vec::new(),
        external_refs: Vec::new(),
    };
    write_tx(session, |tx| {
        jobs::enqueue_once(tx, JobKind::Parse, doc, generation)?;
        let task = jobs::latest_task_of(&tx.query_view(), JobKind::Parse, doc)?.unwrap();
        assert_eq!(task.generation, generation);
        let claimed = jobs::claim(tx, &task.task_id, "fixture-parse")?.unwrap();
        let outcome = AttemptOutcome::bare(AttemptResult::Done, None);
        jobs::finish_with_budget(tx, &claimed, &outcome, TreeBudget::ABSOLUTE)?;
        parse::commit_staged_read_as(tx, &claimed, &outcome, &mut ir, read_as_table)
    });
}

/// 排着的那一代以“不支持”结束：识别出是 PDF。上一代生效的结果照留。
pub(crate) fn stage_unsupported(session: &crate::modules::project::ProjectSession, doc: &str) {
    write_tx(session, |tx| {
        let task = jobs::latest_task_of(&tx.query_view(), JobKind::Parse, doc)?.unwrap();
        let claimed = jobs::claim(tx, &task.task_id, "fixture-parse")?.unwrap();
        let outcome = AttemptOutcome::bare(AttemptResult::Unsupported, None);
        jobs::finish_with_budget(tx, &claimed, &outcome, TreeBudget::ABSOLUTE)?;
        parse::commit_unsupported(
            tx,
            &claimed,
            &outcome,
            clairmap_contracts::worker::MagicFamily::Pdf,
            Some("txt"),
        )
    });
}

struct Fixture {
    p: TestProject,
    doc: String,
    ip: String,
    service: String,
    mention: String,
}

fn fixture() -> Fixture {
    let p = TestProject::new();
    let engine = p.env.engine();
    let added = ok(
        &engine,
        "note.add",
        json!({"text":"图谱读夹具", "source":"合成证据", "no_parse":true}),
    );
    let doc = added["document_id"].as_str().unwrap().to_owned();
    stage(&p, &doc, 1, false);
    extract_without_graph(&p, 1);
    let unbuilt = ok(&engine, "entity.list", json!({}));
    assert_eq!(unbuilt["projection"]["state"], "backfill_required");
    let detail = crate::commands::with_test_read_budget(None, || {
        engine.run_command("relation.show", json!({"id":EDGE}))
    })
    .expect("尚未回填时返回投影状态");
    assert!(detail.error.is_none() && detail.data.is_null());
    assert_eq!(
        detail.projection.unwrap().state,
        ProjectionState::BackfillRequired
    );
    let ids = ids_of(&p.session);
    let ip = ids.entity_id(EntityType::Ip, 1, "198.51.100.42").unwrap();
    let service = ids
        .entity_id(EntityType::Service, 1, "fixture-service")
        .unwrap();
    let (mention_ip, mention_service, fp) = p
        .runtime
        .global
        .read(|global| {
            Ok(p.session.db.read(|view| {
                let fp = hex_lower(
                    &extract::active_ruleset(global, Some(view))?
                        .ruleset
                        .fingerprint(),
                );
                let find = |ty| -> Result<String, SqlError> {
                    let data = extract::mention_page(
                        view,
                        &clairmap_contracts::extract_cmd::MentionListParams {
                            doc: Some(doc.clone()),
                            entity_type: Some(ty),
                            ..Default::default()
                        },
                        false,
                    )?;
                    Ok(data.items.first().expect("生产规则提及").id.clone())
                };
                Ok((find(EntityType::Ip)?, find(EntityType::Service)?, fp))
            }))
        })
        .unwrap()
        .unwrap();
    let proof = p
        .runtime
        .global
        .read(|g| {
            Ok(p.session.db.read(|v| {
                super::rule_version::RuleProof::certify(g, v, fp.clone(), Default::default())
            }))
        })
        .unwrap()
        .unwrap();
    write_tx(&p.session, |tx| {
        let v = tx.query_view();
        let (_, published_fp) = extract::complete_graph_input(&v, &doc, 1)?.expect("完整抽取状态");
        let ip_loc = extract::evidence_location(&v, &mention_ip)?.expect("IP 准确证据");
        let svc_loc = extract::evidence_location(&v, &mention_service)?.expect("服务准确证据");
        assert!(published_fp == fp);
        super::maintenance::seed_current(tx, &doc, &proof)?;
        let hlc = tx.hlc_packed();
        let client = tx.client_id().to_owned();
        resolve::seed_read_fixture(tx, &doc, &ip, &service, &mention_ip, &mention_service)?;
        for edge in [EDGE, UNSUPPORTED] {
            tx.execute("INSERT INTO grf_relation(id,relation_type,from_basis_id,to_basis_id,from_entity_id,to_entity_id,state,confidence,sources_json,created_by,created_hlc) VALUES (?1,'has_service',?2,?3,?2,?3,'candidate',0.7,'[\"rule\"]',?4,?5)", &[edge.into(),(&ip).into(),(&service).into(),(&client).into(),hlc.into()])?;
        }
        for (role, mention, loc, source, time) in [
            ("from", &mention_ip, &ip_loc, "rule", Some(10_i64)),
            ("to", &mention_service, &svc_loc, "plugin", Some(20_i64)),
        ] {
            tx.execute("INSERT INTO grf_relation_evidence(relation_id,mention_id,role,document_id,evidence_generation,payload_revision,payload_revision_by,source,observed_ms,created_by,created_hlc) VALUES (?1,?2,?3,?4,1,?5,?6,?7,?8,?9,?10)", &[EDGE.into(), mention.into(), role.into(), (&doc).into(), (loc.revision as i64).into(), (&loc.revision_by).into(), source.into(), time.into(), (&client).into(), hlc.into()])?;
        }
        Ok::<_, SqlError>(())
    });
    Fixture {
        p,
        doc,
        ip,
        service,
        mention: mention_ip,
    }
}

#[test]
fn grf_001_entity_relation_read_verified_evidence_and_reject_cursor_reuse() {
    let f = fixture();
    let engine = f.p.env.engine();
    let before = crate::modules::audit::list_events(&f.p.session.db)
        .unwrap()
        .len();
    let first: EntityList =
        serde_json::from_value(ok(&engine, "entity.list", json!({"limit":1}))).unwrap();
    assert_eq!(first.projection.state, ProjectionState::Current);
    assert_eq!(first.items.len(), 1);
    let cursor = first.next_cursor.unwrap();
    let second: EntityList =
        serde_json::from_value(ok(&engine, "entity.list", json!({"cursor":cursor}))).unwrap();
    assert_eq!(second.items.len(), 1);
    assert!(first.items[0].id < second.items[0].id);
    assert!(second.next_cursor.is_none());
    assert!(
        engine
            .run_command("entity.list", json!({"type":"ip", "cursor":cursor}))
            .is_err_and(|e| e.code == clairmap_contracts::cli::ErrorCode::Usage)
    );
    assert!(
        engine
            .run_command("entity.list", json!({"band":"low", "cursor":cursor}))
            .is_err_and(|e| e.code == clairmap_contracts::cli::ErrorCode::Usage)
    );
    let band = clairmap_contracts::extract_cmd::ConfidenceBand::of(first.items[0].confidence);
    let filtered = ok(&engine, "entity.list", json!({"band":band, "limit":1}));
    assert_eq!(filtered["items"][0]["id"], first.items[0].id);
    if let Some(cursor) = filtered["next_cursor"].as_str() {
        let next = ok(&engine, "entity.list", json!({"band":band,"cursor":cursor}));
        assert_ne!(next["items"][0]["id"], filtered["items"][0]["id"]);
        assert!(
            engine
                .run_command("entity.list", json!({"cursor":cursor}))
                .is_err()
        );
    }
    let mut args = json!({"id":LEGACY});
    let mut segments = [0; 3];
    loop {
        let detail: EntityShow = serde_json::from_value(ok(&engine, "entity.show", args)).unwrap();
        assert_eq!(detail.entity.id, f.ip);
        assert_eq!(detail.requested_id.as_deref(), Some(LEGACY));
        segments[0] += detail.evidence.len();
        segments[1] += detail.aliases.len();
        segments[2] += detail.members.len();
        if let Some(e) = detail.evidence.first() {
            assert_eq!(e.mention_id, f.mention);
            assert!(!e.unavailable && !e.retired && e.span.is_some());
        }
        let Some(cursor) = detail.next_cursor else {
            break;
        };
        args = json!({"id":LEGACY,"cursor":cursor});
    }
    assert_eq!(segments, [1, 1, 1]);
    let edges: RelationList = serde_json::from_value(ok(
        &engine,
        "relation.list",
        json!({"entity":LEGACY,"doc":f.doc}),
    ))
    .unwrap();
    assert_eq!(edges.items.len(), 1);
    assert_eq!(edges.items[0].id, EDGE);
    assert_eq!(edges.items[0].to.id, f.service);
    assert_eq!(
        crate::modules::audit::list_events(&f.p.session.db)
            .unwrap()
            .len(),
        before
    );
    // 抽取期间可以读已提交的快照。事实批更新图代次，虽然没有单独记审计，游标仍须失效。
    let op =
        f.p.session
            .db
            .begin_op(OpSpec::new(AuditAction::Extract, Via::Cli))
            .unwrap();
    let live = ok(&engine, "entity.list", json!({"limit":1}));
    assert_eq!(live["items"].as_array().unwrap().len(), 1);
    let live_cursor = live["next_cursor"].as_str().unwrap();
    let events = crate::modules::audit::list_events(&f.p.session.db)
        .unwrap()
        .len();
    op.write(|tx| {
        tx.execute(
            "UPDATE grf_doc_projection SET pending_input = published_input, state = 'pending', reason = 'queued' WHERE document_id = ?1",
            &[(&f.doc).into()],
        )?;
        super::maintenance::advance_graph_generation(tx)
    })
    .unwrap();
    assert_eq!(
        crate::modules::audit::list_events(&f.p.session.db)
            .unwrap()
            .len(),
        events
    );
    assert!(
        engine
            .run_command("entity.list", json!({"cursor":live_cursor}))
            .is_err_and(|e| e.code == clairmap_contracts::cli::ErrorCode::Conflict)
    );
    op.finish(crate::infra::db::AuditDetail::new()).unwrap();
    stage(&f.p, &f.doc, 2, true);
    assert!(
        engine
            .run_command("entity.list", json!({"cursor":cursor}))
            .is_err_and(|e| e.code == clairmap_contracts::cli::ErrorCode::Conflict)
    );
    let stale = ok(&engine, "entity.list", json!({}));
    assert_eq!(stale["projection"]["state"], "pending");
    assert_eq!(stale["items"].as_array().unwrap().len(), 0);
    let detail = ok(&engine, "relation.show", json!({"id":EDGE}));
    assert_eq!(detail["relation"]["retired"], true);
    assert_eq!(detail["evidence"][0]["unavailable"], true);
    assert!(detail["evidence"][0].get("span").is_none());
    ingest::search_tombstone_fixture(
        &f.p.session.db,
        OpSpec::new(AuditAction::Import, Via::Cli),
        &f.doc,
    )
    .unwrap();
    for (name, id) in [("entity.show", f.ip.as_str()), ("relation.show", EDGE)] {
        let detail = crate::commands::with_test_read_budget(None, || {
            engine.run_command(name, json!({"id":id}))
        })
        .expect("资料已删除，投影仍待更新");
        assert!(detail.error.is_none() && detail.data.is_null());
        assert_eq!(detail.projection.unwrap().state, ProjectionState::Pending);
    }
}

#[test]
fn grf_001_ers_002_source_time_and_document_match_the_same_evidence() {
    let f = fixture();
    f.p.runtime
        .global
        .read(|global| {
            Ok(f.p.session.db.read(|view| {
                assert!(
                    with_snapshot(view, global, |snap| {
                        let docs = [f.doc.clone()];
                        let entities = resolve::entities_for_documents(
                            snap,
                            &EntityFilter {
                                evidence: EvidenceFilter {
                                    documents: &docs,
                                    document_tree: false,
                                    root_document: None,
                                    source: Some(Source::Rule),
                                    time: TimeRange::Observed {
                                        from_ms: 10,
                                        until_ms: 11,
                                    },
                                },
                                ..Default::default()
                            },
                            &Position::default(),
                            100,
                        )?;
                        assert_eq!(entities.items.len(), 1);
                        assert_eq!(entities.items[0].id, f.ip);
                        for (from_ms, until_ms, count) in [(10, 11, 1), (9, 10, 0), (20, 21, 0)] {
                            let relations = relations_for_documents(
                                snap,
                                &RelationFilter {
                                    relation_type: Some(RelationType::HasService),
                                    evidence: EvidenceFilter {
                                        documents: &docs,
                                        document_tree: false,
                                        root_document: None,
                                        source: Some(Source::Rule),
                                        time: TimeRange::Observed { from_ms, until_ms },
                                    },
                                    ..Default::default()
                                },
                                &Position::default(),
                                100,
                            )?;
                            assert_eq!(relations.items.len(), count);
                        }
                        let evidence =
                            resolve::evidence_page(snap, &f.ip, &Position::default(), 1)?;
                        let hlc = evidence.items[0].ingest_hlc.unwrap();
                        let entities = resolve::entities_for_documents(
                            snap,
                            &EntityFilter {
                                evidence: EvidenceFilter {
                                    documents: &docs,
                                    document_tree: false,
                                    root_document: None,
                                    source: None,
                                    time: TimeRange::Ingested {
                                        from: hlc,
                                        until: clairmap_contracts::common::Hlc {
                                            wall_ms: hlc.wall_ms + 1,
                                            counter: 0,
                                        },
                                    },
                                },
                                ..Default::default()
                            },
                            &Position::default(),
                            100,
                        )?;
                        assert!(!entities.items.is_empty());
                        Ok(())
                    })
                    .is_ok()
                );
                Ok(())
            }))
        })
        .unwrap()
        .unwrap();
}

fn extract_without_graph(p: &TestProject, documents: u64) {
    use clairmap_contracts::extract_cmd::ExtractTrigger;
    let result = extract::run_extract(
        &p.session,
        &p.runtime.global,
        &extract::ExtractRequest {
            trigger: ExtractTrigger::Manual,
            scope: extract::ExtractScope::Queued,
            threads: 2,
            doc_timeout: std::time::Duration::from_secs(15),
            max_mentions: 20_000,
            interrupt: None,
            yara_max_mb: 1,
            sandbox: None,
        },
        None,
    )
    .unwrap();
    assert_eq!(result.done, documents);
    assert_eq!(result.truncated, 0);
}

fn document(p: &TestProject, engine: &Engine, body: &str) -> String {
    let added = ok(engine, "note.add", json!({"text":body,"no_parse":true}));
    let doc = added["document_id"].as_str().unwrap().to_owned();
    stage_body(p, &doc, 1, false, body);
    doc
}

fn projection_audits(p: &TestProject) -> Vec<crate::modules::audit::EventSummary> {
    crate::modules::audit::list_events(&p.session.db)
        .unwrap()
        .into_iter()
        .filter(|e| e.action == "graph_project" && e.outcome == "success")
        .collect()
}

#[test]
fn grf_001_production_zero_hits_backfill_and_reopen() {
    let p = TestProject::new();
    let engine = p.env.engine();
    document(&p, &engine, "没有可识别的命中项");
    let zero = ok(&engine, "extract.run", json!({}));
    assert_eq!(zero["done"], 1);
    let listing = ok(&engine, "entity.list", json!({}));
    assert_eq!(listing["projection"]["state"], "current");
    assert_eq!(listing["items"], json!([]));
    let events = projection_audits(&p);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].detail.as_ref().unwrap()["documents"], 1);
    assert_eq!(events[0].detail.as_ref().unwrap()["entities_changed"], 0);
    ok(&engine, "extract.run", json!({}));
    assert_eq!(projection_audits(&p).len(), 1);

    let old = TestProject::new();
    let engine = old.env.engine();
    document(&old, &engine, BODY);
    document(&old, &engine, "不包含抽取命中");
    extract_without_graph(&old, 2);
    assert_eq!(
        ok(&engine, "entity.list", json!({}))["projection"]["state"],
        "backfill_required"
    );
    assert!(projection_audits(&old).is_empty());
    let backfill = ok(&engine, "extract.run", json!({"all":true}));
    assert_eq!(backfill["done"], 2);
    let listing = ok(&old.env.engine(), "entity.list", json!({}));
    assert_eq!(listing["projection"]["state"], "current");
    assert!(!listing["items"].as_array().unwrap().is_empty());
    let published: u64 = projection_audits(&old)
        .iter()
        .map(|e| e.detail.as_ref().unwrap()["documents"].as_u64().unwrap())
        .sum();
    assert_eq!(published, 2);
}

#[test]
fn grf_001_production_rule_change_covers_zero_hits_and_partial_refresh() {
    let p = TestProject::new();
    let engine = p.env.engine();
    let positive = document(&p, &engine, BODY);
    document(&p, &engine, "没有可识别的命中项");
    ok(&engine, "extract.run", json!({"all":true}));
    let packs = ok(&engine, "rule.list", json!({}));
    let pack = packs["packs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "clairmap.network")
        .expect("内置网络规则包")["id"]
        .clone();
    ok(&engine, "rule.disable", json!({"target":pack}));
    assert_eq!(
        ok(&engine, "entity.list", json!({}))["projection"]["reason"],
        "stale_input"
    );
    ok(&engine, "extract.run", json!({"doc":positive}));
    assert_eq!(
        ok(&engine, "entity.list", json!({}))["projection"]["state"],
        "pending"
    );
    let summary = ok(&engine, "extract.run", json!({"stale":true}));
    assert_eq!(summary["done"], 1);
    assert_eq!(
        ok(&engine, "entity.list", json!({}))["projection"]["state"],
        "current"
    );
}

#[test]
#[ignore = "合成高扇出测量；单独运行并记录耗时"]
fn grf_001_high_fanout_publication_and_evidence_timing() {
    use std::time::Instant;
    const DOCUMENTS: usize = 64;
    let p = TestProject::new();
    let engine = p.env.engine();
    for i in 0..DOCUMENTS {
        let body = format!("节点 198.51.100.42 端口 {}/tcp", 8443 + i);
        let doc = crate::modules::note::add_note(&p.session, &body, &Default::default())
            .unwrap()
            .document_id;
        stage_body(&p, &doc, 1, false, &body);
    }
    extract_without_graph(&p, DOCUMENTS as u64);
    let start = Instant::now();
    let first = super::maintain_session(&p.session, &p.runtime, true, None, None).unwrap();
    let publication_ms = start.elapsed().as_millis();
    assert_eq!(first.published, DOCUMENTS as u64);
    assert_eq!(first.failed, 0);
    let service = ids_of(&p.session)
        .entity_id(EntityType::Ip, 1, "198.51.100.42")
        .unwrap();
    let start = Instant::now();
    let rules = p
        .runtime
        .global
        .read(|g| {
            Ok(p.session
                .db
                .read(|v| Ok(extract::active_ruleset(g, Some(v))?.ruleset.fingerprint())))
        })
        .unwrap()
        .unwrap();
    let rules_ms = start.elapsed().as_millis();
    assert!(rules != [0; 32]);
    let start = Instant::now();
    let detail = command_ok(&engine, "entity.show", json!({"id":service,"limit":1000}));
    let evidence_ms = start.elapsed().as_millis();
    assert_eq!(detail["evidence"].as_array().unwrap().len(), DOCUMENTS);
    let start = Instant::now();
    let relations = command_ok(
        &engine,
        "relation.list",
        json!({"entity":service,"limit":1000}),
    );
    let neighbors_ms = start.elapsed().as_millis();
    assert_eq!(relations["items"].as_array().unwrap().len(), 1);
    assert_eq!(relations["items"][0]["base_edge_count"], DOCUMENTS);
    eprintln!(
        "高扇出：文档={DOCUMENTS} 发布毫秒={publication_ms} 规则装配毫秒={rules_ms} 证据毫秒={evidence_ms} 邻接毫秒={neighbors_ms}"
    );
    let started = Instant::now();
    let listed = command_ok(&engine, "entity.list", json!({"type":"ip","limit":1}));
    assert_eq!(listed["items"].as_array().unwrap().len(), 1);
    let list_ms = started.elapsed().as_millis();
    let started = Instant::now();
    let related = command_ok(&engine, "relation.list", json!({"limit":1}));
    let one_relation_ms = started.elapsed().as_millis();
    let started = Instant::now();
    let edge = command_ok(
        &engine,
        "relation.show",
        json!({"id":related["items"][0]["id"]}),
    );
    assert_eq!(edge["evidence"].as_array().unwrap().len(), 2);
    let show_ms = started.elapsed().as_millis();
    eprintln!("单条：实体列表毫秒={list_ms} 关系列表毫秒={one_relation_ms} 关系详情毫秒={show_ms}");
}

#[test]
fn grf_001_d116_source_publication_and_withdrawal_use_same_transaction() {
    use clairmap_contracts::common::Span;
    let p = TestProject::new();
    let engine = p.env.engine();
    let label = "星原测试系统";
    let doc = document(&p, &engine, label);
    ok(&engine, "extract.run", json!({}));
    let block_id = p
        .session
        .db
        .read(|v| {
            Ok(parse::ir_blocks_after(v, &doc, 1, None, 1)?
                .remove(0)
                .block_id)
        })
        .unwrap();
    let source = [extract::SourceMention {
        block_seq: 0,
        block_id,
        span: Span {
            start: 0,
            end: label.len() as u32,
        },
        kind: EntityType::BusinessSystem,
        column: None,
        template: "note_extract.entities".into(),
        template_version: 1,
        model: "fixture".into(),
        tier: "1A".into(),
    }];
    let replace = |mentions: &[extract::SourceMention]| {
        write_tx(&p.session, |tx| {
            assert!(extract::replace_source_mentions(
                tx,
                extract::SourceReplacement {
                    document_id: &doc,
                    parse_generation: 1,
                    partition: extract::ModelPartition::Note,
                    mentions,
                    collect_terms: false,
                    column_hints: &[],
                },
                Some(&super::invalidate_document)
            )?);
            assert_eq!(
                super::projection_status(&tx.query_view())?.state,
                ProjectionState::Pending
            );
            Ok::<_, SqlError>(())
        });
    };
    replace(&source);
    assert_eq!(
        ok(&engine, "entity.list", json!({}))["projection"]["state"],
        "pending"
    );
    let retry = ok(&engine, "extract.run", json!({}));
    assert_eq!(retry["done"], 0);
    let mentions = p
        .session
        .db
        .read(|v| extract::graph_mentions(v, &doc, 100))
        .unwrap();
    let model = mentions
        .iter()
        .find(|m| m.source == Source::Model)
        .expect("模型事实");
    let created = ok(&engine, "entity.create", json!({"mention":model.id}));
    let id = created["basis_entity_ids"][0].clone();
    let live = ok(&engine, "entity.show", json!({"id":id}));
    assert_eq!(live["entity"]["sources"], json!(["model"]));
    assert_eq!(live["evidence"][0]["source"], "model");
    replace(&[]);
    assert_eq!(ok(&engine, "entity.list", json!({}))["items"], json!([]));
    let retry = ok(&engine, "extract.run", json!({}));
    assert_eq!(retry["done"], 0);
    let retired = ok(&engine, "entity.show", json!({"id":id}));
    assert_eq!(retired["projection"]["state"], "current");
    assert_eq!(retired["entity"]["retired"], true);
    assert_eq!(retired["evidence"][0]["retired"], true);
}

#[test]
fn grf_001_truncated_rule_commit_hides_previously_published_evidence() {
    use clairmap_contracts::extract_cmd::ExtractTrigger;
    use std::time::Duration;

    let p = TestProject::new();
    let engine = p.env.engine();
    let body = "节点 198.51.100.42:8443 与 192.0.2.6:8080";
    let doc = document(&p, &engine, body);
    ok(&engine, "extract.run", json!({}));
    let list = ok(&engine, "entity.list", json!({"doc":doc}));
    assert!(!list["items"].as_array().unwrap().is_empty());
    let entity = list["items"][0]["id"].clone();
    let audits = projection_audits(&p).len();
    let result = extract::run_extract_committing(
        &p.session,
        &p.runtime.global,
        &extract::ExtractRequest {
            trigger: ExtractTrigger::Manual,
            scope: extract::ExtractScope::Document(doc.clone()),
            threads: 1,
            doc_timeout: Duration::from_secs(60),
            max_mentions: 1,
            interrupt: None,
            yara_max_mb: 1,
            sandbox: None,
        },
        None,
        Some(&super::invalidate_document),
    )
    .unwrap();
    assert_eq!(result.truncated, 1);
    let pending = ok(&engine, "entity.list", json!({"doc":doc}));
    assert_eq!(pending["projection"]["reason"], "truncated_extraction");
    assert_eq!(pending["items"], json!([]));
    let detail = ok(&engine, "entity.show", json!({"id":entity}));
    assert!(!detail["evidence"].as_array().unwrap().is_empty());
    assert!(
        detail["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["retired"] == true)
    );
    ok(&engine, "extract.run", json!({}));
    assert_eq!(projection_audits(&p).len(), audits);
}

#[test]
fn grf_001_model_without_rule_baseline_rolls_back_with_dirty_registration() {
    let p = TestProject::new();
    let engine = p.env.engine();
    let doc = document(&p, &engine, "星原测试系统");
    let source = model_source(&p, &doc, 1);
    let spec = || OpSpec::new(AuditAction::LlmQueueChange, Via::Cli);
    let reject = |tx: &mut crate::infra::db::Tx<'_>, event: extract::FactCommit<'_>| {
        assert_eq!(event.coverage, extract::FactCoverage::MissingRuleInput);
        assert_eq!(event.rule_task, None);
        super::invalidate_document(tx, event)?;
        assert_eq!(
            super::projection_status(&tx.query_view())?.state,
            ProjectionState::Pending
        );
        Err(SqlError::invalid_input("注入登记失败"))
    };
    let input = || extract::SourceReplacement {
        document_id: &doc,
        parse_generation: 1,
        partition: extract::ModelPartition::Note,
        mentions: std::slice::from_ref(&source),
        collect_terms: false,
        column_hints: &[],
    };
    let db = &p.session.db;
    assert!(
        db.write(spec(), |tx| extract::replace_source_mentions(
            tx,
            input(),
            Some(&reject)
        ))
        .is_err()
    );
    db.read(|v| {
        assert!(extract::graph_mentions(v, &doc, 10)?.is_empty());
        assert!(extract::graph_input(v, &doc, 1)?.producers.is_empty());
        assert_eq!(super::projection_status(v)?.state, ProjectionState::Current);
        Ok(())
    })
    .unwrap();
    assert!(projection_audits(&p).is_empty());
    assert!(
        db.write(spec(), |tx| extract::replace_source_mentions(
            tx,
            input(),
            Some(&super::invalidate_document)
        ))
        .unwrap()
    );
    assert_eq!(
        ok(&engine, "entity.list", json!({}))["projection"]["state"],
        "pending"
    );
    ok(&engine, "extract.run", json!({}));
    assert_eq!(
        ok(&engine, "entity.list", json!({}))["projection"]["state"],
        "current"
    );
    assert_eq!(projection_audits(&p).len(), 1);
}

fn model_source(p: &TestProject, doc: &str, generation: u32) -> extract::SourceMention {
    let block = p
        .session
        .db
        .read(|v| Ok(parse::ir_blocks_after(v, doc, generation, None, 1)?.remove(0)))
        .unwrap();
    extract::SourceMention {
        block_seq: 0,
        block_id: block.block_id,
        span: clairmap_contracts::common::Span {
            start: 0,
            end: block.text.len() as u32,
        },
        kind: EntityType::BusinessSystem,
        column: None,
        template: "note_extract.entities".into(),
        template_version: 1,
        model: "fixture".into(),
        tier: "1A".into(),
    }
}

#[test]
fn grf_001_same_content_new_lifecycle_requires_new_model_facts() {
    let p = TestProject::new();
    let engine = p.env.engine();
    let label = "星原测试系统";
    let doc = document(&p, &engine, label);
    let source = model_source(&p, &doc, 1);
    let replace = |generation, mentions: &[extract::SourceMention]| {
        write_tx(&p.session, |tx| {
            extract::replace_source_mentions(
                tx,
                extract::SourceReplacement {
                    document_id: &doc,
                    parse_generation: generation,
                    partition: extract::ModelPartition::Note,
                    mentions,
                    collect_terms: false,
                    column_hints: &[],
                },
                Some(&super::invalidate_document),
            )
        })
    };
    assert!(replace(1, std::slice::from_ref(&source)));
    ok(&engine, "extract.run", json!({}));
    let doc_filter = json!({"doc":doc});
    let model = p
        .session
        .db
        .read(|v| Ok(extract::graph_mentions(v, &doc, 10)?.remove(0)))
        .unwrap();
    let created = ok(&engine, "entity.create", json!({"mention":model.id}));
    let id = created["basis_entity_ids"][0].clone();
    assert_eq!(
        ok(&engine, "entity.show", json!({"id":id}))["evidence"][0]["retired"],
        false
    );

    let db = &p.session.db;
    ingest::search_tombstone_fixture(db, OpSpec::new(AuditAction::Import, Via::Cli), &doc).unwrap();
    write_tx(&p.session, |tx| {
        super::invalidate_removed_document(tx, &doc)
    });
    assert!(!replace(1, &[]), "墓碑后的模型结果不得再发布");
    assert_eq!(ok(&engine, "entity.list", json!({}))["items"], json!([]));
    // 复活前先推进解析代；不能在旧代仍可写回时恢复资料可见性。
    stage_body(&p, &doc, 2, false, label);
    write_tx(&p.session, |tx| {
        tx.execute(
            // xtask-allow(R1): 仅此测试模拟 10b 所属的复活事实；生产代码只走事务接口。
            "UPDATE ing_document SET deleted=0 WHERE document_id=?1",
            &[(&doc).into()],
        )
    });
    assert_eq!(model_source(&p, &doc, 2).block_id, source.block_id);
    assert!(
        !replace(1, std::slice::from_ref(&source)),
        "相同块 ID 不证明同一代"
    );
    ok(&engine, "extract.run", json!({}));
    assert_eq!(
        ok(&engine, "entity.list", doc_filter.clone())["items"],
        json!([])
    );
    assert!(
        db.read(|v| extract::graph_mentions(v, &doc, 10))
            .unwrap()
            .is_empty()
    );
    assert!(replace(2, std::slice::from_ref(&source)));
    let new = db
        .read(|v| Ok(extract::graph_mentions(v, &doc, 10)?.remove(0)))
        .unwrap();
    assert_eq!(new.id, model.id);
    let proof = db.read(|v| extract::graph_input(v, &doc, 2)).unwrap();
    assert_eq!(
        proof.producers[&extract::FactProducer::ModelNote].generation,
        2
    );
    ok(&engine, "extract.run", json!({}));
    assert_eq!(
        ok(&engine, "entity.list", doc_filter)["projection"]["state"],
        "current"
    );
}

#[test]
fn ers_005_manual_split_preserves_exact_evidence_on_both_sides() {
    let p = TestProject::new();
    let engine = p.env.engine();
    let args = super::sample_graph_command(&engine, "split");
    let basis = args["id"].clone();
    let moved = args["mention"][0].clone();
    let result = ok(&engine, "entity.split", args);
    let new = result["basis_entity_ids"][1].clone();
    let original = ok(&engine, "entity.show", json!({"id":basis}));
    let split = ok(&engine, "entity.show", json!({"id":new}));
    assert_eq!(split["entity"]["identity_kind"], "manual_partition");
    assert_eq!(split["evidence"][0]["mention_id"], moved);
    assert_eq!(split["evidence"][0]["retired"], false);
    assert_ne!(original["evidence"][0]["mention_id"], moved);
    assert_eq!(original["evidence"][0]["retired"], false);
    let merged = ok(
        &engine,
        "entity.merge",
        json!({"a":basis,"b":new,"current":true}),
    );
    let minimum = [basis.as_str().unwrap(), new.as_str().unwrap()]
        .into_iter()
        .min()
        .unwrap();
    assert_eq!(merged["canonical_entity_ids"], json!([minimum]));
    let history = ok(&engine, "entity.show", json!({"id":new}));
    assert_eq!(history["evidence"].as_array().unwrap().len(), 2);
}

#[test]
fn grf_001_aggregate_relation_has_one_list_item_and_pages_base_evidence() {
    let p = TestProject::new();
    let engine = p.env.engine();
    let a = document(&p, &engine, "甲节点 198.51.100.42 端口 8443/tcp");
    let b = document(&p, &engine, "乙节点 198.51.100.42 端口 8443/tcp");
    document(&p, &engine, "另一个节点 198.51.100.77 端口 443/tcp");
    ok(&engine, "extract.run", json!({}));
    let scoped = |doc: &str| ok(&engine, "relation.list", json!({"doc":doc}));
    let one = scoped(&a);
    let two = scoped(&b);
    let id_a = one["items"][0]["id"].as_str().unwrap();
    let id_b = two["items"][0]["id"].as_str().unwrap();
    assert_ne!(id_a, id_b);
    assert_eq!(one["items"][0]["base_edge_count"], 1);
    // 给两条基础边不同分数，验证合并用最大值而非相加。
    write_tx(&p.session, |tx| {
        tx.execute("UPDATE grf_relation SET confidence=CASE WHEN id=?1 THEN 0.4 ELSE 0.7 END WHERE id IN (?1,?2)", &[id_a.into(), id_b.into()])
    });
    let mut groups = Vec::new();
    let mut cursor = Value::Null;
    loop {
        let list = ok(&engine, "relation.list", json!({"limit":1,"cursor":cursor}));
        groups.extend(list["items"].as_array().unwrap().iter().cloned());
        cursor = list["next_cursor"].clone();
        if cursor.is_null() {
            break;
        }
    }
    assert_eq!(groups.len(), 2);
    let summary = groups
        .iter()
        .find(|row| row["base_edge_count"] == 2)
        .unwrap();
    assert_eq!(summary["id"], id_a.min(id_b));
    assert!((summary["confidence"].as_f64().unwrap() - 0.7).abs() < 1e-6);
    let mut owners = std::collections::BTreeSet::new();
    let mut cursor = Value::Null;
    let mut count = 0;
    loop {
        let detail = ok(
            &engine,
            "relation.show",
            json!({"id":summary["id"],"limit":1,"cursor":cursor}),
        );
        for e in detail["evidence"].as_array().unwrap() {
            owners.insert(e["base_relation_id"].as_str().unwrap().to_owned());
            assert!(!e["retired"].as_bool().unwrap());
            count += 1;
        }
        cursor = detail["next_cursor"].clone();
        if cursor.is_null() {
            break;
        }
    }
    assert_eq!(
        owners,
        [id_a.to_owned(), id_b.to_owned()].into_iter().collect()
    );
    assert_eq!(count, 4);
    let alternate = id_b.max(id_a);
    let detail = ok(&engine, "relation.show", json!({"id":alternate,"limit":1}));
    assert_eq!(detail["relation"]["id"], alternate);
    assert_eq!(detail["relation"]["base_edge_count"], 2);
    assert_eq!(
        ok(
            &engine,
            "relation.show",
            json!({"id":detail["relation"]["id"],"cursor":detail["next_cursor"]})
        )["evidence"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
}

#[test]
fn grf_001_aggregate_identity_and_symmetric_orientation_are_distinct() {
    let f = fixture();
    let engine = f.p.env.engine();
    let ids: Vec<_> = (3..=7).map(|n| format!("rel_{n:032x}")).collect();
    write_tx(&f.p.session, |tx| {
        for (id, ty, reverse, identity) in [
            (
                &ids[0],
                "maps_to",
                false,
                r#"[{"name":"kind","value":"dnat"},{"name":"ports","value":"443"}]"#,
            ),
            (
                &ids[1],
                "maps_to",
                false,
                r#"[{"name":"ports","value":"443"},{"name":"kind","value":"dnat"}]"#,
            ),
            (
                &ids[2],
                "maps_to",
                false,
                r#"[{"name":"kind","value":"dnat"},{"name":"ports","value":"8443"}]"#,
            ),
            (&ids[3], "co_occurs", false, "[]"),
            (&ids[4], "co_occurs", true, "[]"),
        ] {
            let (from, to) = if reverse {
                (&f.service, &f.ip)
            } else {
                (&f.ip, &f.service)
            };
            tx.execute("INSERT INTO grf_relation(id,relation_type,from_basis_id,to_basis_id,from_entity_id,to_entity_id,identity_attributes_json,state,confidence,sources_json,created_by,created_hlc) \
                SELECT ?1,?2,?3,?4,?3,?4,?5,state,confidence,sources_json,created_by,created_hlc FROM grf_relation WHERE id=?6",
                &[id.into(),ty.into(),from.into(),to.into(),identity.into(),EDGE.into()])?;
            tx.execute("INSERT INTO grf_relation_evidence(relation_id,mention_id,role,document_id,evidence_generation,payload_revision,payload_revision_by,source,observed_ms,created_by,created_hlc) \
                SELECT ?1,mention_id,role,document_id,evidence_generation,payload_revision,payload_revision_by,source,observed_ms,created_by,created_hlc FROM grf_relation_evidence WHERE relation_id=?2", &[id.into(),EDGE.into()])?;
        }
        Ok::<_, SqlError>(())
    });
    let directed = ok(&engine, "relation.list", json!({"type":"maps_to"}));
    assert_eq!(directed["items"].as_array().unwrap().len(), 2);
    assert_eq!(directed["items"][0]["base_edge_count"], 2);
    assert_eq!(directed["items"][1]["base_edge_count"], 1);
    let symmetric = ok(&engine, "relation.list", json!({"type":"co_occurs"}));
    assert_eq!(symmetric["items"].as_array().unwrap().len(), 1);
    let row = &symmetric["items"][0];
    assert_eq!(row["base_edge_count"], 2);
    assert_eq!(row["from"]["id"], std::cmp::min(&f.ip, &f.service).as_str());
    let neighbors = ok(&engine, "relation.list", json!({"entity":f.ip}));
    let count = neighbors["items"].as_array().unwrap().len();
    assert_eq!(count, 4);
    for sort in ["degree_asc", "degree_desc"] {
        let _ = engine.take_advice();
        let listed = ok(&engine, "entity.list", json!({"sort":sort,"type":"ip"}));
        assert_eq!(listed["items"][0]["id"], f.ip);
        assert_eq!(listed["items"][0]["degree"], count);
        assert!(
            engine
                .take_advice()
                .iter()
                .any(|a| a.code == "graph.degree_order_pending")
        );
    }
}

// REQ: ERS-002
#[test]
fn grf_001_confirmation_remains_historical_but_deleted_evidence_is_hidden() {
    let p = TestProject::new();
    let engine = p.env.engine();
    let body = "节点 198.51.100.42 端口 8443/tcp";
    let added = ok(&engine, "note.add", json!({"text":body,"no_parse":true}));
    let note = &added["note_id"];
    let doc = added["document_id"].as_str().unwrap().to_owned();
    stage_body(&p, &doc, 1, false, body);
    let versions = ok(&engine, "note.history", json!({"note":note}));
    let version = &versions["versions"][0]["version_id"];
    ok(&engine, "extract.run", json!({}));
    let listed = ok(&engine, "entity.list", json!({"type":"ip"}));
    let id = listed["items"][0]["id"].as_str().expect("生产 IP 实体");
    let decision = ok(&engine, "entity.confirm", json!({"id":id}));
    let operation = decision["operation_id"].as_str().unwrap();
    let db = &p.session.db;
    let signed_bytes = || {
        db.read(|v| super::super::resolve::signed_decision_for_test(v, operation))
            .unwrap()
    };
    let original = signed_bytes();
    assert!(!original.is_empty());
    let mentions = ok(&engine, "mention.list", json!({"doc":doc}));
    let mention = &mentions["items"][0]["id"];
    ok(
        &engine,
        "note.edit",
        json!({"note":note,"base_version":version,"text":"改后的笔记","no_parse":true}),
    );
    assert!(
        engine
            .run_command("mention.show", json!({"id":mention}))
            .is_err_and(|error| error.code == clairmap_contracts::cli::ErrorCode::NotFound)
    );
    assert_eq!(
        ok(&engine, "mention.list", json!({"include_retired":true}))["items"],
        json!([])
    );
    let history = || {
        let detail = ok(&engine, "entity.show", json!({"id":id}));
        assert_eq!(detail["entity"]["state"], "confirmed");
        assert_eq!(detail["entity"]["retired"], true);
        assert_eq!(detail["evidence"][0]["retired"], true);
        assert_eq!(detail["evidence"][0]["unavailable"], true);
        assert!(detail["evidence"][0].get("block_id").is_none());
        assert_eq!(
            ok(&engine, "entity.list", json!({"type":"ip"}))["items"],
            json!([])
        );
        assert_eq!(ok(&engine, "relation.list", json!({}))["items"], json!([]));
    };
    history();
    ok(&engine, "extract.run", json!({}));
    history();
    assert!(signed_bytes() == original);
    ok(&engine, "note.delete", json!({"note":note,"yes":true}));
    ok(&engine, "extract.run", json!({}));
    assert!(
        engine
            .run_command("entity.show", json!({"id":id}))
            .is_err_and(|e| e.code == clairmap_contracts::cli::ErrorCode::NotFound)
    );
    assert!(signed_bytes() == original);
}

#[test]
fn ers_002_rejected_and_retired_entity_keeps_evidence_until_document_delete() {
    let p = TestProject::new();
    let engine = p.env.engine();
    let source = p.env.root().join("fixture.txt");
    let body = "节点 198.51.100.42 端口 8443/tcp";
    std::fs::write(&source, body).expect("写入虚构资料");
    let imported = ok(&engine, "import", json!({"paths":[source],"no_parse":true}));
    let doc = imported["items"][0]["document_id"].as_str().unwrap();
    stage_body(&p, doc, 1, false, body);
    assert_eq!(ok(&engine, "extract.run", json!({}))["done"], 1);
    let listed = ok(&engine, "entity.list", json!({"doc":doc,"type":"ip"}));
    let id = listed["items"][0]["id"].as_str().unwrap();
    let edge = ok(&engine, "relation.list", json!({"doc":doc}))["items"][0]["id"].clone();
    let detail = ok(&engine, "entity.show", json!({"id":id}));
    let evidence = &detail["evidence"][0];
    let mention_id = evidence["mention_id"].as_str().unwrap();
    let mention = || ok(&engine, "mention.show", json!({"id":mention_id}));
    let original = mention();
    assert!(!original["evidence"].as_array().unwrap().is_empty());

    ok(&engine, "entity.reject", json!({"id":id}));
    let rejected = ok(&engine, "entity.show", json!({"id":id}));
    assert_eq!(rejected["entity"]["state"], "rejected");
    assert!(rejected["evidence"][0] == *evidence);
    let kept = mention();
    assert!(kept["mention"] == original["mention"] && kept["evidence"] == original["evidence"]);

    ok(
        &engine,
        "rule.disable",
        json!({"target":"clairmap.network"}),
    );
    ok(&engine, "extract.run", json!({"all":true}));
    let retired = ok(&engine, "entity.show", json!({"id":id}));
    assert_eq!(retired["entity"]["retired"], true);
    assert_eq!(retired["evidence"][0]["retired"], true);
    assert_eq!(retired["evidence"][0]["unavailable"], false);
    assert_eq!(retired["evidence"][0]["block_id"], evidence["block_id"]);
    assert_eq!(retired["evidence"][0]["span"], evidence["span"]);
    let kept = mention();
    assert_eq!(kept["retired"], true);
    assert!(kept["mention"] == original["mention"] && kept["evidence"] == original["evidence"]);

    // 重新解析出新一代 IR 之后，证据所在的旧 IR 不再可核对：明确标记 `unavailable`，不拿当前块冒充原证据。
    stage_body(&p, doc, 2, false, "改版后的正文");
    let missing = ok(&engine, "entity.show", json!({"id":id}));
    assert_eq!(missing["entity"]["state"], "rejected");
    assert_eq!(missing["evidence"][0]["retired"], true);
    assert_eq!(missing["evidence"][0]["unavailable"], true);
    assert!(missing["evidence"][0].get("span").is_none());
    assert!(missing["evidence"][0].get("block_id").is_none());
    assert_eq!(mention()["mention"], original["mention"]);

    ok(&engine, "doc.delete", json!({"document":doc,"yes":true}));
    for (name, id) in [
        ("entity.show", json!(id)),
        ("relation.show", edge),
        ("mention.show", json!(mention_id)),
    ] {
        assert!(
            engine
                .run_command(name, json!({"id":id}))
                .is_err_and(|error| { error.code == clairmap_contracts::cli::ErrorCode::NotFound }),
            "{name} 不得返回已删资料的派生证据"
        );
    }
}

#[test]
fn ers_010_document_scoped_entities_merge_and_old_ids_resolve() {
    let p = TestProject::new();
    let engine = p.env.engine();
    let docs: Vec<_> = ["甲", "乙"]
        .into_iter()
        .map(|label| {
            // 三类值旁边都没有主机、系统或站点：作用域只能是文档内未知（`?doc:<文档 ID>#`）。
            let source = [
                label,
                "本地调试 localhost:8443 即可访问",
                "USER=fixture_reader",
                "url_path = /admin/panel",
            ];
            let note = ok(
                &engine,
                "note.add",
                json!({"text":source.join("\n"),"no_parse":true}),
            );
            let doc = note["document_id"].as_str().unwrap().to_owned();
            stage_paragraphs(&p.session, &doc, 1, false, &source);
            doc
        })
        .collect();
    assert_eq!(ok(&engine, "extract.run", json!({}))["done"], 2);

    for (kind, value) in [
        ("service", "8443/tcp"),
        ("account", "fixture_reader"),
        ("web_path", "/admin/panel"),
    ] {
        let ids: Vec<_> = docs
            .iter()
            .map(|doc| {
                let listed = ok(&engine, "entity.list", json!({"type":kind,"doc":doc}));
                let items = listed["items"].as_array().unwrap();
                assert_eq!(items.len(), 1, "{kind} 每份资料一个实体");
                assert_eq!(items[0]["normalized"], format!("?doc:{doc}#{value}"));
                items[0]["id"].as_str().unwrap().to_owned()
            })
            .collect();
        assert_ne!(ids[0], ids[1]);
        let merged = ok(&engine, "entity.merge", json!({"a":ids[0],"b":ids[1]}));
        let canonical = &merged["canonical_entity_ids"][0];
        let listed = ok(&engine, "entity.list", json!({"type":kind}));
        assert_eq!(
            listed["items"].as_array().unwrap().len(),
            1,
            "{kind} 收敛为一个实体"
        );
        assert_eq!(&listed["items"][0]["id"], canonical);
        for id in &ids {
            let detail = ok(&engine, "entity.show", json!({"id":id}));
            assert_eq!(&detail["entity"]["id"], canonical);
            if canonical != id {
                assert_eq!(&detail["requested_id"], id);
            }
            let documents: std::collections::BTreeSet<_> = detail["evidence"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row["document_id"].as_str().unwrap())
                .collect();
            assert_eq!(documents, docs.iter().map(String::as_str).collect());
        }
    }
}

#[test]
fn grf_001_budget_yields_authentic_cursor_but_detail_conflicts() {
    let f = fixture();
    let engine = f.p.env.engine();
    let first = crate::commands::with_test_read_budget(Some(1), || {
        command_ok(&engine, "entity.list", json!({}))
    });
    assert_eq!(first["items"].as_array().unwrap().len(), 1);
    assert_eq!(first["projection"]["state"], "pending");
    assert_eq!(first["projection"]["reason"], "budget_exceeded");
    let cursor = &first["next_cursor"];
    assert!(cursor.is_string());
    let last = ok(&engine, "entity.list", json!({"cursor":cursor}));
    assert_eq!(last["items"].as_array().unwrap().len(), 1);
    assert!(first["items"][0]["id"].as_str() < last["items"][0]["id"].as_str());
    assert_eq!(last["projection"]["state"], "current");
    assert!(last.get("next_cursor").is_none());
    let result = crate::commands::with_test_read_budget(Some(0), || {
        engine.run_command("entity.show", json!({"id":f.ip}))
    });
    assert!(result.is_err_and(|e| e.code == clairmap_contracts::cli::ErrorCode::Conflict));
}

#[test]
fn grf_001_plt_019_ruleset_upgrade_preserves_entities_until_consented_republish() {
    use clairmap_contracts::extract_cmd::ExtractStatus;
    use clairmap_contracts::pipeline::{PipelineSegment, SegmentState, WaitCondition};

    let old = TestProject::new();
    let engine = old.env.engine();
    let bodies = [
        "节点 198.51.100.42 端口 8443/tcp",
        "节点 198.51.100.77 端口 9443/tcp",
        "无匹配项",
    ];
    for body in bodies {
        document(&old, &engine, body);
    }
    assert_eq!(ok(&engine, "extract.run", json!({}))["done"], 3);
    let list_ips = |engine: &Engine| ok(engine, "entity.list", json!({"type":"ip"}));
    let original = list_ips(&engine);
    assert_eq!(original["projection"]["state"], "current");
    assert_eq!(original["items"].as_array().unwrap().len(), 2);
    let status = |engine: &Engine| {
        let reply = ok(engine, "pipeline.status", json!({}));
        let status: clairmap_contracts::pipeline::PipelineStatus =
            serde_json::from_value(reply).unwrap();
        status
            .segments
            .into_iter()
            .find(|row| row.segment == PipelineSegment::Extract)
            .unwrap()
    };
    let ruleset = |engine: &Engine| {
        serde_json::from_value::<ExtractStatus>(ok(engine, "extract.status", json!({})))
            .unwrap()
            .ruleset
    };
    let old_fingerprint = ruleset(&engine);
    // 用两套规则生成真实发布与证据，保留旧的指纹证明，模拟换版后重新打开项目。
    let upgrade = |engine: &Engine| {
        ok(engine, "rule.disable", json!({"target":"clairmap.network"}));
    };
    upgrade(&engine);
    let engine = old.env.engine();
    assert_ne!(ruleset(&engine), old_fingerprint);
    let waiting = status(&engine);
    assert_eq!(waiting.state, SegmentState::Waiting);
    assert_eq!((waiting.total, waiting.done, waiting.pending), (3, 0, 0));
    assert!(
        waiting
            .waiting
            .iter()
            .any(|w| w.condition == WaitCondition::RulesChanged && w.count == 3)
    );
    let listing = list_ips(&engine);
    assert!(listing["items"] == original["items"]);
    assert_eq!(listing["projection"]["state"], "pending");
    assert_eq!(listing["projection"]["reason"], "stale_input");
    assert!(
        engine
            .take_advice()
            .iter()
            .any(|item| item.code == "graph.previous_rules")
    );
    assert!(
        old.runtime
            .global
            .read(|global| {
                Ok(old.session.db.read(|view| {
                    with_snapshot(view, global, |snap| {
                        Ok(resolve::entity_page(
                            snap,
                            &EntityFilter::default(),
                            &Position::default(),
                            50,
                        )?
                        .items
                        .is_empty())
                    })
                    .map_err(|_| SqlError::row_shape(0))
                }))
            })
            .unwrap()
            .unwrap()
    );
    let audit_count = projection_audits(&old).len();

    let step = ok(
        &engine,
        "pipeline.run",
        json!({"segment":["extract","graph"]}),
    );
    assert_eq!(step["segments"][1]["processed"], 0);
    assert_eq!(projection_audits(&old).len(), audit_count);
    assert!(list_ips(&engine)["items"] == original["items"]);

    // 按分批提交的边界暂停图谱写入，确认新提及提交后仍能浏览上一版实体。
    let extracted = super::maintenance::with_test_run_budget(std::time::Duration::ZERO, || {
        command_ok(&engine, "extract.run", json!({"stale":true}))
    });
    assert_eq!(extracted["done"], 3);
    assert!(
        list_ips(&engine)["items"]
            .as_array()
            .is_some_and(|rows| rows.len() == 2)
    );
    let detail = ok(
        &engine,
        "entity.show",
        json!({"id":original["items"][0]["id"]}),
    );
    assert_eq!(detail["evidence"][0]["unavailable"], true);
    assert!(detail["evidence"][0].get("block_id").is_none());
    assert_eq!(status(&engine).state, SegmentState::Idle);
    ok(&engine, "pipeline.run", json!({"segment":["graph"]}));

    let fresh = TestProject::new();
    let fresh_engine = fresh.env.engine();
    upgrade(&fresh_engine);
    for body in bodies {
        document(&fresh, &fresh_engine, body);
    }
    ok(&fresh_engine, "extract.run", json!({"all":true}));
    let semantic_entities = |engine: &Engine| {
        let list = ok(engine, "entity.list", json!({}));
        assert_eq!(list["projection"]["state"], "current");
        list["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| {
                (
                    item["type"].as_str().unwrap().to_owned(),
                    item["normalized"].as_str().map(str::to_owned),
                )
            })
            .collect::<std::collections::BTreeSet<_>>()
    };
    assert!(semantic_entities(&engine) == semantic_entities(&fresh_engine));
}

#[test]
fn grf_001_legacy_proof_refresh_does_not_republish_or_write_on_read() {
    let f = fixture();
    let p = &f.p;
    let engine = p.env.engine();
    write_tx(&p.session, |tx| {
        super::rule_version::remove_proof_for_test(tx)
    });
    let revision = crate::modules::audit::list_events(&p.session.db)
        .unwrap()
        .len();
    let old = ok(&engine, "entity.list", json!({}));
    assert_eq!(old["projection"]["reason"], "stale_input");
    assert_eq!(old["items"], json!([]));
    assert_eq!(
        crate::modules::audit::list_events(&p.session.db)
            .unwrap()
            .len(),
        revision
    );
    assert_eq!(ok(&engine, "extract.run", json!({}))["done"], 0);
    assert_eq!(
        ok(&engine, "entity.list", json!({}))["projection"]["state"],
        "current"
    );
    assert!(projection_audits(p).is_empty());
}
#[test]
fn ext_006_grf_001_note_links_explicit_accounts_and_bounded_password_reuse() {
    let p = TestProject::new();
    let engine = p.env.engine();
    for (text, hosts, accounts, uses) in [
        (
            "store-01 的 operator 口令是 Qf8#Fiction29，堡垒机 relay-02 的 shift_admin 也用这个",
            2,
            2,
            2,
        ),
        (
            "store-01 的 operator 口令是 Qf8#Fiction29。堡垒机 relay-02 的 shift_admin 也用这个",
            2,
            2,
            1,
        ),
        (
            "ops_reader（域账号（staff.example.com）） / N9#FictionOnly",
            0,
            1,
            1,
        ),
    ] {
        let id = document(&p, &engine, text);
        ok(&engine, "extract.run", json!({"doc":id}));
        for (kind, count) in [("host", hosts), ("account", accounts)] {
            let result = ok(&engine, "entity.list", json!({"doc":id,"type":[kind]}));
            assert_eq!(result["items"].as_array().unwrap().len(), count, "{kind}");
        }
        for (kind, count) in [("has_account", hosts), ("uses_credential", uses)] {
            let result = ok(&engine, "relation.list", json!({"doc":id,"type":[kind]}));
            assert_eq!(result["items"].as_array().unwrap().len(), count, "{kind}");
        }
    }
}

#[test]
fn ext_012_grf_001_connection_accounts_and_query_passwords_keep_the_parent() {
    let p = TestProject::new();
    let engine = p.env.engine();
    for (case, parent, text, accounts, secrets) in [
        (
            "ezconnect",
            "connection_string",
            "reader/R0Only#Example26@//192.0.2.88:1521/demo",
            1,
            1,
        ),
        (
            "jdbc",
            "connection_string",
            "jdbc:postgresql://192.0.2.89:5432/demo?user=report%5Freader&password=Qa2Only%2326",
            1,
            1,
        ),
        (
            "同名参数",
            "connection_string",
            "jdbc:postgresql://192.0.2.89:5432/demo?user=reporter&user=operator",
            0,
            0,
        ),
        (
            "URL 两条规则圈出同一口令",
            "url",
            "https://operator:Rand0m%40Only26@service.example.com/portal",
            0,
            1,
        ),
        (
            "GitLab 令牌",
            "url",
            // 拆开写，免得源码里出现连续的令牌形态而被推送保护拦下。
            concat!(
                "git clone https://oauth2:glpat-",
                "v3Fy4pN8Ew7Jq0ZxMk6R@repo.example.com/demo.git"
            ),
            0,
            1,
        ),
    ] {
        let doc = document(&p, &engine, text);
        ok(&engine, "extract.run", json!({"doc":doc}));
        let result = ok(
            &engine,
            "relation.list",
            json!({"doc":doc,"type":"part_of"}),
        );
        let edges = result["items"].as_array().unwrap();
        for (kind, expected) in [("account", accounts), ("credential", secrets)] {
            assert_eq!(
                edges
                    .iter()
                    .filter(|edge| edge["from"]["type"] == kind && edge["to"]["type"] == parent)
                    .count(),
                expected,
                "{case} {kind}"
            );
        }
        if case == "GitLab 令牌" {
            let mentions = ok(
                &engine,
                "mention.list",
                json!({"doc":doc,"entity_type":"credential"}),
            );
            let id = &mentions["items"][0]["id"];
            let detail = ok(&engine, "mention.show", json!({"id":id}));
            assert!(
                detail["mention"]["attributes"]
                    .as_array()
                    .is_some_and(|attrs| attrs.iter().any(|attr| {
                        attr["name"] == "credential_kind" && attr["value"] == "token"
                    }))
            );
        }
    }
}

#[test]
fn ext_012_grf_001_datasource_password_reaches_findings() {
    let p = TestProject::new();
    let engine = p.env.engine();
    let added = ok(
        &engine,
        "note.add",
        json!({"text":"datasource fixture","no_parse":true}),
    );
    let doc = added["document_id"].as_str().unwrap().to_owned();
    let password = ["Synthetic", "Db", "53x"].concat();
    let blocks = [
        (
            None,
            BlockKind::KeyValue {
                key: "spring.datasource.username".into(),
            },
            "demo_app",
            TextOrigin::Native,
        ),
        (
            None,
            BlockKind::KeyValue {
                key: "spring.datasource.password".into(),
            },
            password.as_str(),
            TextOrigin::Native,
        ),
    ];
    super::stage_sourced_blocks(
        &p.session,
        &doc,
        1,
        "datasource",
        Vec::new(),
        false,
        &blocks,
    );
    ok(&engine, "extract.run", json!({"doc":doc}));
    let credentials = ok(
        &engine,
        "entity.list",
        json!({"doc":doc,"type":["credential"]}),
    );
    assert_eq!(credentials["items"].as_array().unwrap().len(), 1);
    ok(&engine, "finding.run", json!({}));
    let findings = ok(
        &engine,
        "finding.list",
        json!({"doc":doc,"type":["plaintext_credential"]}),
    );
    assert_eq!(findings["items"].as_array().unwrap().len(), 1);
}
