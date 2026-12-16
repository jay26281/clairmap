//! 图谱写路径的编排；候选、决定、归属和关系仍通过各自模块的接口。

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use clairmap_contracts::audit::AuditAction;
use clairmap_contracts::entity::{
    DecisionIdentity, EntityDecisionOperation, EntityDecisionResult, EntitySelection,
    EntitySelectionState,
};
use clairmap_contracts::ontology::Source;

use super::{derive, maintenance, xref};
use crate::infra::crypto::keystore::ClientIdentity;
use crate::infra::db::{AuditDetail, DbError, OpSpec, Query, SqlError, Tx, WriteError};
use crate::infra::ids::HmacIds;
use crate::modules::project::ProjectSession;
use crate::modules::{extract, resolve};
use crate::runtime::Runtime;
use maintenance::{ProjectionChanges, ProjectionFailure};
use resolve::{DocProjectionInput, EntityDecisionError, EntityIntent, Replay};

const MAX_MENTIONS: u32 = 20_000;

pub(crate) struct GraphMaintenance {
    pub(crate) published: u64,
    pub(crate) failed: u64,
    pub(crate) xref_worked: bool,
    pub(crate) projection: clairmap_contracts::entity::ProjectionStatus,
}

pub(crate) fn maintain_session(
    session: &ProjectSession,
    runtime: &Runtime,
    backfill: bool,
    options: impl Into<Option<extract::RulesetOptions>>,
    interrupt: Option<&AtomicBool>,
) -> Result<GraphMaintenance, DbError> {
    maintain_with_mode(
        session,
        runtime,
        options.into(),
        || interrupt.is_some_and(|flag| flag.load(Ordering::Relaxed)),
        if backfill {
            maintenance::MaintenanceMode::Backfill
        } else {
            maintenance::MaintenanceMode::Queued
        },
    )
}

pub(crate) fn maintain_batch(
    session: &ProjectSession,
    runtime: &Runtime,
    deadline: std::time::Instant,
    stopped: impl Fn() -> bool,
) -> Result<GraphMaintenance, DbError> {
    maintain_with_mode(
        session,
        runtime,
        Some(extract::RulesetOptions::default()),
        stopped,
        maintenance::MaintenanceMode::Pipeline { deadline },
    )
}

fn maintain_with_mode(
    session: &ProjectSession,
    runtime: &Runtime,
    options: Option<extract::RulesetOptions>,
    stopped: impl Fn() -> bool,
    mode: maintenance::MaintenanceMode,
) -> Result<GraphMaintenance, DbError> {
    let _reservation = crate::infra::db::GraphReservation::acquire(session.db.path())?;
    let ids = HmacIds::new(session.keys.id_key());
    let deadline = match mode {
        maintenance::MaintenanceMode::Pipeline { deadline } => deadline,
        _ => Instant::now() + Duration::from_secs(15),
    };
    let explicit = mode == maintenance::MaintenanceMode::Backfill;
    let local_mode = if explicit && session.db.read(xref::rules_changed)? {
        maintenance::MaintenanceMode::Queued
    } else {
        mode
    };
    let run = maintenance::maintain(
        &session.db,
        &runtime.global,
        session.via,
        local_mode,
        options,
        &stopped,
        |tx, document, input| {
            publish_document(
                tx,
                &ids,
                &runtime.client,
                document,
                input.parse_generation,
                input.removed,
            )
            .map(|(changes, _)| changes)
            .map_err(ProjectionFailure::from)
        },
    )?;
    let expired = || stopped() || Instant::now() >= deadline;
    let mut xref_worked = false;
    if !expired() && (session.db.read(xref::due)? || explicit) {
        let fingerprint = runtime.global.read(|global| {
            Ok(session
                .db
                .read(|view| super::rule_version::current(global, view)))
        })??;
        if let Some(fingerprint) = fingerprint {
            xref_worked = xref::maintain(
                &session.db,
                session.via,
                &session.id,
                &fingerprint,
                explicit,
                &expired,
                |tx, document, generation| {
                    // 复用已验证的发布入口，局部边沿原 ID 幂等写入。
                    publish_document(tx, &ids, &runtime.client, document, generation, false)
                        .map(|_| ())
                        .map_err(|error| match error {
                            PublicationError::Decision(EntityDecisionError::Sql(error)) => error,
                            _ => SqlError::row_shape(0),
                        })
                },
            )?;
        }
    }
    Ok(GraphMaintenance {
        published: run.documents,
        failed: run.failed,
        projection: run.projection,
        xref_worked,
    })
}

enum PublicationError {
    Decision(EntityDecisionError),
    Input(&'static str),
}

impl From<EntityDecisionError> for PublicationError {
    fn from(error: EntityDecisionError) -> Self {
        Self::Decision(error)
    }
}

impl From<SqlError> for PublicationError {
    fn from(error: SqlError) -> Self {
        Self::Decision(error.into())
    }
}

impl From<PublicationError> for EntityDecisionError {
    fn from(error: PublicationError) -> Self {
        match error {
            PublicationError::Decision(error) => error,
            PublicationError::Input(_) => Self::Budget,
        }
    }
}

impl From<PublicationError> for ProjectionFailure {
    fn from(error: PublicationError) -> Self {
        let decision = match error {
            PublicationError::Decision(error) => error,
            PublicationError::Input(reason) => return Self::Input(reason),
        };
        match decision {
            EntityDecisionError::Budget => Self::BudgetExceeded,
            EntityDecisionError::Sql(ref error)
                if extract::graph_mention_budget_exceeded(error)
                    || resolve::projection_budget_exceeded(error)
                    || derive::projection_budget_exceeded(error) =>
            {
                Self::BudgetExceeded
            }
            EntityDecisionError::Sql(error) => Self::Sql(error),
            EntityDecisionError::Integrity => Self::Integrity,
            EntityDecisionError::Conflict | EntityDecisionError::NotFound => Self::Stale,
            error @ EntityDecisionError::Db(_)
                if error.code() == clairmap_contracts::cli::ErrorCode::Integrity =>
            {
                Self::Integrity
            }
            EntityDecisionError::Db(error) => Self::Database(error),
            EntityDecisionError::Usage
            | EntityDecisionError::AlreadyMerged
            | EntityDecisionError::AmbiguousSelection => Self::InvalidInput,
        }
    }
}

fn publish_document(
    tx: &mut Tx<'_>,
    ids: &HmacIds,
    signer: &ClientIdentity,
    doc: &str,
    generation: u32,
    removed: bool,
) -> Result<(ProjectionChanges, Replay), PublicationError> {
    let project = tx
        .project_id()
        .ok_or(EntityDecisionError::Integrity)?
        .to_owned();
    let view = tx.query_view();
    let prior = resolve::load_replay(&view, &project, signer, &[])?;
    let mentions = if removed {
        Vec::new()
    } else {
        extract::graph_mentions(&view, doc, MAX_MENTIONS + 1)?
    };
    let arbitration = if removed {
        None
    } else {
        Some(arbitrate(&view, ids, &prior, doc)?)
    };
    let winners = arbitration
        .as_ref()
        .map_or(&[][..], |a| a.winners.as_slice());
    let anchor = derive::apk_anchor(&mentions, winners);
    let mut input = DocProjectionInput {
        document_id: doc,
        generation,
        ids,
        mentions: &mentions,
        winners,
        anchors: anchor.as_slice(),
        replay: None,
    };
    let identities = resolve::current_identities(&input)?;
    let replay = if identities.is_empty() {
        prior
    } else {
        resolve::load_replay(&view, &project, signer, &identities)?
    };
    input.replay = Some(&replay);
    let delta = resolve::project_document(tx, &input)?;
    let aliases = resolve::project_aliases(tx, ids, &replay, doc, &mentions, &delta.assignments)?;

    let winner_ids: std::collections::BTreeSet<_> = winners.iter().map(String::as_str).collect();
    let winner_mentions: Vec<_> = mentions
        .into_iter()
        .filter(|m| winner_ids.contains(m.id.as_str()))
        .collect();
    let edges = derive::derive(
        arbitration.as_ref().map_or(&[], |a| a.relations.as_slice()),
        &winner_mentions,
        &delta.assignments,
        generation,
    )?;
    let relations_changed = derive::publish(tx, doc, &edges)?;
    xref::register(
        tx,
        ids,
        doc,
        &winner_mentions,
        &delta.assignments,
        generation,
    )?;
    Ok((
        ProjectionChanges {
            entities_changed: (delta.changed + aliases) as u64,
            relations_changed: relations_changed as u64,
        },
        replay,
    ))
}

fn arbitrate(
    view: &Query<'_>,
    ids: &HmacIds,
    replay: &Replay,
    doc: &str,
) -> Result<extract::ArbitrationSnapshot, PublicationError> {
    resolve::with_manual_selections(view, ids, replay, doc, |locks| {
        extract::ArbitrationSnapshot::for_projection(view, doc, ids, locks)
    })??
    .map_err(PublicationError::Input)
}

fn document_identities(
    view: &Query<'_>,
    ids: &HmacIds,
    replay: &Replay,
    doc: &str,
    generation: u32,
) -> Result<Vec<DecisionIdentity>, EntityDecisionError> {
    let mentions = extract::graph_mentions(view, doc, MAX_MENTIONS + 1)?;
    let a = arbitrate(view, ids, replay, doc)?;
    if a.parse_generation != generation {
        return Err(EntityDecisionError::Conflict);
    }
    let anchor = derive::apk_anchor(&mentions, &a.winners);
    Ok(resolve::current_identities(&DocProjectionInput {
        document_id: doc,
        generation,
        ids,
        mentions: &mentions,
        winners: &a.winners,
        anchors: anchor.as_slice(),
        replay: None,
    })?)
}

fn operation(intent: &EntityIntent) -> EntityDecisionOperation {
    use EntityDecisionOperation as Op;
    match intent {
        EntityIntent::Create { .. } => Op::CreateSoft,
        EntityIntent::Merge { .. } => Op::Merge,
        EntityIntent::Split { .. } => Op::Split,
        EntityIntent::CannotLink { .. } => Op::CannotLink,
        EntityIntent::Confirm { .. } => Op::Confirm,
        EntityIntent::Reject { .. } => Op::Reject,
        EntityIntent::AliasAdd { .. } => Op::AliasAdd,
        EntityIntent::AliasRemove { .. } => Op::AliasRemove,
        EntityIntent::SelectMention { clear: true, .. } => Op::ClearCandidateSelection,
        EntityIntent::SelectMention { clear: false, .. } => Op::SelectCandidate,
    }
}

/// 调用方在项目生命周期锁内打开写会话；决定、派生与审计在一笔事务提交。
pub(crate) fn apply_entity_decision(
    session: &ProjectSession,
    runtime: &Runtime,
    intent: EntityIntent,
) -> Result<EntityDecisionResult, EntityDecisionError> {
    let ids = HmacIds::new(session.keys.id_key());
    let key = &runtime.client;
    let op = operation(&intent);
    let spec = OpSpec::new(AuditAction::EntityDecision, session.via)
        .target(&session.id)
        .detail(AuditDetail::new().label("op", operation_code(op)));
    let result = runtime
        .global
        .read(|global| {
            let result = session.db.write(spec, |tx| {
                let view = tx.query_view();
                let prior = resolve::load_replay(&view, &session.id, key, &[])?;
                let ruleset = super::rule_version::current(global, &view)?.unwrap_or_default();
                let mut identities = Vec::new();
                for doc in resolve::decision_documents(&view, &intent)? {
                    let generation = maintenance::document_current(&view, &doc, &ruleset)?
                        .ok_or(EntityDecisionError::Conflict)?;
                    identities.extend(document_identities(&view, &ids, &prior, &doc, generation)?);
                }
                let before = if identities.is_empty() {
                    prior
                } else {
                    resolve::load_replay(&view, &session.id, key, &identities)?
                };
                let prepared = resolve::prepare(&view, &ids, intent, &before, tx.hlc().wall_ms)?;
                let mut docs = Vec::new();
                for doc in &prepared.affected_documents {
                    if let Some(generation) = maintenance::document_current(&view, doc, &ruleset)? {
                        docs.push((doc, generation));
                        continue;
                    }
                    // 清除旧块上的锁不要求原输入仍有效；只移除决定，待办仍待投影。
                    if matches!(op, EntityDecisionOperation::ClearCandidateSelection) {
                        continue;
                    }
                    return Err(EntityDecisionError::Conflict);
                }
                let decision = resolve::append_local(tx, key, Source::Human, prepared.payload)
                    .map_err(resolve::decision_error)?;
                let id = decision.envelope().id.clone();
                let after = resolve::load_replay(&tx.query_view(), &session.id, key, &identities)?;
                if !after
                    .outcomes
                    .get(&id)
                    .is_some_and(|r| *r == resolve::ReplayOutcome::Applied)
                {
                    return Err(EntityDecisionError::Conflict);
                }
                resolve::refresh_replay(tx, &after)?;
                for (doc, generation) in docs {
                    publish_document(tx, &ids, key, doc, generation, false)?;
                    crate::modules::navigation::refresh(tx, doc, false)?;
                }
                maintenance::advance_graph_generation(tx)?;
                let mut detail = AuditDetail::new()
                    .label("op", operation_code(op))
                    .id("operation_id", &id);
                if let Some(count) = prepared.evidence_count {
                    detail = detail.count("evidence_count", count as u64);
                }
                tx.set_detail(detail);
                let canonical_entity_ids: std::collections::BTreeSet<_> = prepared
                    .basis_entity_ids
                    .iter()
                    .map(|id| after.canonical.get(id).unwrap_or(id).clone())
                    .collect();
                let selection_state = match &prepared.mention_id {
                    Some(_) if op == EntityDecisionOperation::ClearCandidateSelection => {
                        Some(EntitySelectionState::Automatic)
                    }
                    Some(mention) if op == EntityDecisionOperation::SelectCandidate => Some(
                        resolve::selection(&tx.query_view(), &ids, &after, mention, Some(&id))?
                            .state,
                    ),
                    _ => None,
                };
                Ok(EntityDecisionResult {
                    operation_id: id,
                    operation: op,
                    basis_entity_ids: prepared.basis_entity_ids,
                    canonical_entity_ids: canonical_entity_ids.into_iter().collect(),
                    alias_id: prepared.alias_id,
                    mention_id: prepared.mention_id,
                    warnings: prepared.warnings,
                    selection_state,
                })
            });
            Ok(result)
        })
        .map_err(EntityDecisionError::Db)?;
    result.map_err(|e| match e {
        WriteError::Op(e) => e,
        WriteError::Db(e) => EntityDecisionError::Db(e),
        WriteError::Audit(e) | WriteError::OpAndAudit { audit: e, .. } => {
            EntityDecisionError::Db(DbError::Audit(e))
        }
    })
}

fn operation_code(op: EntityDecisionOperation) -> &'static str {
    match op {
        EntityDecisionOperation::CreateSoft => "create_soft",
        EntityDecisionOperation::Merge => "merge",
        EntityDecisionOperation::Split => "split",
        EntityDecisionOperation::CannotLink => "cannot_link",
        EntityDecisionOperation::Confirm => "confirm",
        EntityDecisionOperation::Reject => "reject",
        EntityDecisionOperation::AliasAdd => "alias_add",
        EntityDecisionOperation::AliasRemove => "alias_remove",
        EntityDecisionOperation::SelectCandidate => "select_candidate",
        EntityDecisionOperation::ClearCandidateSelection => "clear_candidate_selection",
    }
}

pub(crate) fn entity_selection(
    view: &Query<'_>,
    project: &str,
    signer: &ClientIdentity,
    ids: &HmacIds,
    mention: &str,
    operation: Option<&str>,
) -> Result<EntitySelection, EntityDecisionError> {
    let replay = resolve::load_replay(view, project, signer, &[])?;
    resolve::selection(view, ids, &replay, mention, operation)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infra::jobs::{self, JobKind};
    use crate::infra::sandbox::AttemptOutcome;
    use crate::modules::graph::tests::stage_model_blocks;
    use crate::modules::ingest::test_support::{TestProject, write_tx};
    use clairmap_contracts::extract_cmd::{ExtractSummary, ExtractTrigger};
    use clairmap_contracts::ir::BlockKind;
    use clairmap_contracts::worker::AttemptResult;
    use serde_json::json;

    #[test]
    fn grf_001_plt_019_projects_a_table_over_twenty_thousand_blocks() {
        let project = TestProject::new();
        let engine = project.env.engine();
        let command = |name, params| engine.run_command(name, params).unwrap().data;
        let added = command("note.add", json!({"text":"大表投影测试","no_parse":true}));
        let doc = added["document_id"].as_str().unwrap();
        let (rows, columns) = (1_100, 19);
        let mut blocks = vec![(None, BlockKind::Table { rows, columns }, "")];
        for row in 0..rows {
            for column in 0..columns {
                let text = if row == rows - 1 && column == columns - 1 {
                    "198.51.100.42"
                } else {
                    "一般数据"
                };
                blocks.push((
                    Some(0),
                    BlockKind::TableCell {
                        row,
                        column,
                        row_span: 1,
                        col_span: 1,
                    },
                    text,
                ));
            }
        }
        stage_model_blocks(&project.session, doc, 1, false, &blocks);
        maintenance::with_test_run_budget(Duration::from_secs(120), || {
            let extracted = command("extract.run", json!({}));
            assert_eq!(extracted["done"], 1);
            command("pipeline.run", json!({"segment":["graph"]}));
        });

        let status = command("pipeline.status", json!({}));
        let graph = status["segments"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["segment"] == "graph")
            .unwrap();
        assert_eq!(graph["done"], 1, "大表未完成图谱投影：{graph}");
        assert_eq!(graph["failed"], 0);
        let entities = crate::commands::with_test_read_budget(None, || {
            command("entity.list", json!({"type":"ip","doc":doc}))
        });
        assert_eq!(entities["items"].as_array().unwrap().len(), 1);
    }

    fn stage_fixture(blocks: &[(Option<u32>, BlockKind, &str)]) -> (TestProject, String) {
        let project = TestProject::new();
        let added = project
            .env
            .engine()
            .run_command(
                "note.add",
                json!({"text":"图谱失败原因测试","no_parse":true}),
            )
            .unwrap();
        let doc = added.data["document_id"].as_str().unwrap().to_owned();
        stage_model_blocks(&project.session, &doc, 1, false, blocks);
        (project, doc)
    }

    fn extract_fixture(project: &TestProject, max_mentions: u32) -> ExtractSummary {
        let summary = extract::run_extract_committing(
            &project.session,
            &project.runtime.global,
            &extract::ExtractRequest {
                trigger: ExtractTrigger::Manual,
                scope: extract::ExtractScope::Queued,
                threads: 1,
                doc_timeout: Duration::from_secs(120),
                max_mentions,
                interrupt: None,
                yara_max_mb: 1,
                sandbox: None,
            },
            None,
            Some(&maintenance::invalidate_document),
        )
        .unwrap();
        assert_eq!(summary.done, 1);
        assert_eq!(summary.failed, 0);
        summary
    }

    fn assert_graph_failure(project: &TestProject, doc: &str, reason: &str, text: &str) {
        let engine = project.env.engine();
        let command = |name, params| engine.run_command(name, params).unwrap().data;
        maintenance::with_test_run_budget(Duration::from_secs(120), || {
            command("pipeline.run", json!({"segment":["graph"]}));
        });
        let status = command("pipeline.status", json!({}));
        let graph = status["segments"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["segment"] == "graph")
            .unwrap();
        assert_eq!(graph["done"], 0);
        assert_eq!(
            graph["failed_by_reason"],
            json!([{"reason":reason,"count":1}])
        );

        let failures = command("pipeline.failures", json!({"segment":"graph"}));
        let items = failures["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["document_id"], doc);
        assert_eq!(items[0]["reason"], reason);
        assert_eq!(items[0]["reason_text"], text);
        assert_eq!(items[0]["retryable"], false);
        let retry = command("pipeline.retry", json!({"segment":"graph","all":true}));
        assert_eq!(retry["requeued"], 0);
    }

    #[test]
    fn plt_019_graph_reports_ir_block_limit() {
        let (project, doc) = stage_fixture(&vec![(None, BlockKind::Paragraph, ""); 32_001]);
        assert_eq!(extract_fixture(&project, 100).truncated, 0);
        assert_graph_failure(
            &project,
            &doc,
            "ir_block_limit_exceeded",
            "资料的解析块数超过图谱投影上限",
        );
    }

    #[test]
    fn plt_019_graph_reports_ir_text_limit() {
        let body = " ".repeat(256 * 1024);
        let (project, doc) = stage_fixture(&vec![(None, BlockKind::Paragraph, body.as_str()); 65]);
        assert_eq!(extract_fixture(&project, 100).truncated, 0);
        assert_graph_failure(
            &project,
            &doc,
            "ir_text_limit_exceeded",
            "资料的解析正文超过图谱投影字节上限",
        );
    }

    #[test]
    fn plt_019_graph_reports_truncated_extraction() {
        let (project, doc) =
            stage_fixture(&[(None, BlockKind::Paragraph, "198.51.100.42 192.0.2.57")]);
        assert_eq!(extract_fixture(&project, 1).truncated, 1);
        assert_graph_failure(
            &project,
            &doc,
            "truncated_extraction",
            "抽取结果已截断，图谱无法发布",
        );
    }

    #[test]
    fn plt_019_graph_waits_for_current_extraction_then_projects_automatically() {
        let (project, doc) = stage_fixture(&[(None, BlockKind::Paragraph, "198.51.100.42")]);
        assert_eq!(extract_fixture(&project, 100).truncated, 0);
        write_tx(&project.session, |tx| {
            jobs::enqueue_next(tx, JobKind::Extract, &doc)?;
            let task = jobs::latest_task_of(&tx.query_view(), JobKind::Extract, &doc)?.unwrap();
            let claimed = jobs::claim(tx, &task.task_id, "fixture-extract")?.unwrap();
            // 模拟更新的任务已结束，但旧抽取事实仍是当前库里唯一一份。
            jobs::finish(
                tx,
                &claimed,
                &AttemptOutcome::bare(AttemptResult::Done, None),
            )?;
            Ok::<_, SqlError>(())
        });
        let engine = project.env.engine();
        let command = |name, params| engine.run_command(name, params).unwrap().data;
        let graph_status = || {
            command("pipeline.status", json!({}))["segments"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["segment"] == "graph")
                .unwrap()
                .clone()
        };
        let graph_failures =
            || command("pipeline.failures", json!({"segment":"graph"}))["items"].clone();

        maintenance::with_test_run_budget(Duration::from_secs(120), || {
            command("pipeline.run", json!({"segment":["graph"]}));
        });
        let waiting = graph_status();
        assert_eq!(waiting["failed"], 0, "应等待最新抽取结果：{waiting}");
        assert_eq!(waiting["state"], "waiting");
        assert_eq!(waiting["total"], 1);
        assert_eq!(waiting["done"], 0);
        assert_eq!(waiting["pending"], 0);
        assert_eq!(
            waiting["waiting"],
            json!([{"condition":"extraction_not_current","count":1}])
        );
        assert_eq!(graph_failures(), json!([]));

        write_tx(&project.session, |tx| {
            assert!(jobs::enqueue_next(tx, JobKind::Extract, &doc)?.is_some());
            Ok::<_, SqlError>(())
        });
        assert_eq!(graph_status()["waiting"], waiting["waiting"]);
        maintenance::with_test_run_budget(Duration::from_secs(120), || {
            command("pipeline.run", json!({"segment":["extract", "graph"]}));
        });
        let completed = graph_status();
        assert_eq!(completed["state"], "idle");
        assert_eq!(completed["done"], 1);
        assert_eq!(completed["failed"], 0);
        assert!(completed.get("waiting").is_none());
        assert_eq!(graph_failures(), json!([]));
    }
}
