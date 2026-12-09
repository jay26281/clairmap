//! 读接口夹具：导入、落 IR 与抽取走现有接口，只有图投影用种子，不作生产关系验收。

use clairmap_contracts::audit::{AuditAction, Via};
use clairmap_contracts::entity::{EntityList, EntityShow, ProjectionState};
use clairmap_contracts::ir::{
    BlockKind, Locator, ParserInfo, QualityFlag, TextEncoding, TextOrigin,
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

const EDGE: &str = "rel_11111111111111111111111111111111";
const UNSUPPORTED: &str = "rel_22222222222222222222222222222222";
use resolve::FIXTURE_LEGACY as LEGACY;
const BODY: &str = "节点 198.51.100.42:8443";

fn ok(engine: &Engine, name: &str, params: Value) -> Value {
    let reply = engine
        .run_command(name, params)
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    assert!(reply.error.is_none(), "{name}");
    reply.data
}

fn stage(p: &TestProject, doc: &str, generation: u32, truncated: bool) {
    let locator = Locator {
        line_start: Some(1),
        line_end: Some(1),
        ..Locator::default()
    };
    let sha = "a".repeat(64);
    let mut ir = StagedIr {
        head: AcceptedHead {
            sha256: sha.clone(),
            size: BODY.len() as u64,
            detected: "text".into(),
            declared_extension: Some("txt".into()),
            extension_mismatch: false,
            encoding: Some(TextEncoding::Utf8),
            parser: ParserInfo {
                id: "clairmap.text".into(),
                version: "1".into(),
            },
        },
        quality: if truncated {
            vec![QualityFlag::Truncated]
        } else {
            Vec::new()
        },
        stats: DoneStats {
            blocks: 1,
            ..Default::default()
        },
        blocks: StagedBlocks::Memory(vec![AcceptedBlock {
            index: 0,
            id: block_id(&sha, "clairmap.text@1", &locator_jcs(&locator), 0),
            parent: None,
            kind: BlockKind::Paragraph,
            text: BODY.into(),
            locator,
            hidden: None,
            origin: TextOrigin::Native,
            confidence: None,
        }]),
        children: Vec::new(),
        external_refs: Vec::new(),
    };
    write_tx(&p.session, |tx| {
        jobs::enqueue_once(tx, JobKind::Parse, doc, generation)?;
        let task = jobs::latest_task_of(&tx.query_view(), JobKind::Parse, doc)?.unwrap();
        assert_eq!(task.generation, generation);
        let claimed = jobs::claim(tx, &task.task_id, "fixture-parse")?.unwrap();
        let outcome = AttemptOutcome::bare(AttemptResult::Done, None);
        jobs::finish_with_budget(tx, &claimed, &outcome, TreeBudget::ABSOLUTE)?;
        parse::commit_staged(tx, &claimed, &outcome, &mut ir)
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
    let extracted = ok(&engine, "extract.run", json!({}));
    assert_eq!(extracted["done"], 1);
    assert_eq!(extracted["truncated"], 0);
    let unbuilt = ok(&engine, "entity.list", json!({}));
    assert_eq!(unbuilt["projection"]["state"], "backfill_required");
    assert!(
        engine
            .run_command("relation.show", json!({"id":EDGE}))
            .is_err_and(|e| e.code == clairmap_contracts::cli::ErrorCode::Conflict)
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
    write_tx(&p.session, |tx| {
        let v = tx.query_view();
        let (task, published_fp) =
            extract::complete_graph_input(&v, &doc, 1)?.expect("完整抽取状态");
        let ip_loc = extract::evidence_location(&v, &mention_ip)?.expect("IP 准确证据");
        let svc_loc = extract::evidence_location(&v, &mention_service)?.expect("服务准确证据");
        assert!(published_fp == fp);
        tx.execute("UPDATE grf_projection_state SET phase='current', generation=1, scan_complete=1 WHERE key='project'", &[])?;
        tx.execute("INSERT INTO grf_doc_projection(document_id,published_input,state,published_generation,published_ruleset,published_extract_task) VALUES (?1,'{}','current',1,?2,?3)", &[(&doc).into(), (&fp).into(), (&task).into()])?;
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
    // 长操作中间的事实批没有单独的审计事件，游标也不能继续使用。
    let op =
        f.p.session
            .db
            .begin_op(OpSpec::new(AuditAction::Extract, Via::Cli))
            .unwrap();
    let refused = engine.run_command("entity.list", json!({"limit":1}));
    assert!(refused.is_err_and(|e| e.code == clairmap_contracts::cli::ErrorCode::Conflict));
    let events = crate::modules::audit::list_events(&f.p.session.db)
        .unwrap()
        .len();
    op.write(|tx| {
        tx.execute(
            "UPDATE grf_doc_projection SET pending_input = '{}' WHERE document_id = ?1",
            &[(&f.doc).into()],
        )?;
        Ok::<_, SqlError>(())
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
            .run_command("entity.list", json!({"cursor":cursor}))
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
    assert!(
        engine
            .run_command("entity.show", json!({"id":f.ip}))
            .is_err()
    );
    assert!(
        engine
            .run_command("relation.show", json!({"id":EDGE}))
            .is_err()
    );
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
