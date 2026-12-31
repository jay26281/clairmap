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
use crate::infra::db::{AuditDetail, DbError, OpSpec, Query, Tx, WriteError};
use crate::infra::ids::HmacIds;
use crate::modules::project::ProjectSession;
use crate::modules::{extract, resolve};
use crate::runtime::Runtime;
use maintenance::{ProjectionChanges, ProjectionFailure};
use resolve::{DocProjectionInput, EntityDecisionError, EntityIntent, Replay};

const MAX_MENTIONS: u32 = extract::MAX_MENTIONS;

pub(crate) struct GraphMaintenance {
    pub(crate) published: u64,
    pub(crate) failed: u64,
    pub(crate) xref_worked: bool,
    /// 写下过新的进展。
    pub(crate) advanced: bool,
    /// 补过规则证明。
    pub(crate) certified: bool,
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
        None,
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
        |tx, document, input| match publish_document(
            tx,
            &ids,
            &runtime.client,
            document,
            input.parse_generation,
            Publication::Local {
                removed: input.removed,
            },
        ) {
            Ok((changes, _)) => Ok(changes),
            Err(EntityDecisionError::Budget) => Err(ProjectionFailure::BudgetExceeded),
            Err(EntityDecisionError::Sql(ref error)) if resolve::value_budget_exceeded(error) => {
                Err(ProjectionFailure::ValueBudgetExceeded)
            }
            Err(EntityDecisionError::Sql(ref error))
                if extract::graph_mention_budget_exceeded(error)
                    || resolve::projection_budget_exceeded(error)
                    || derive::projection_budget_exceeded(error) =>
            {
                Err(ProjectionFailure::BudgetExceeded)
            }
            Err(EntityDecisionError::Sql(error)) => Err(ProjectionFailure::Sql(error)),
            Err(EntityDecisionError::Integrity) => Err(ProjectionFailure::Integrity),
            Err(EntityDecisionError::Conflict | EntityDecisionError::NotFound) => {
                Err(ProjectionFailure::Stale)
            }
            Err(error @ EntityDecisionError::Db(_))
                if error.code() == clairmap_contracts::cli::ErrorCode::Integrity =>
            {
                Err(ProjectionFailure::Integrity)
            }
            Err(EntityDecisionError::Db(error)) => Err(ProjectionFailure::Database(error)),
            Err(
                EntityDecisionError::Usage
                | EntityDecisionError::AlreadyMerged
                | EntityDecisionError::AmbiguousSelection
                | EntityDecisionError::UnregisteredEvidence
                | EntityDecisionError::FollowedEvidence
                | EntityDecisionError::SplitId(_)
                | EntityDecisionError::AlreadyRegistered(_)
                | EntityDecisionError::Retired(_)
                | EntityDecisionError::MentionGone { .. }
                | EntityDecisionError::Unsettled { .. },
            ) => Err(ProjectionFailure::InvalidInput),
        },
    )?;
    let expired = || Instant::now() >= deadline;
    let mut xref_worked = false;
    // 这一片已经发布过资料、时间也用完了，跨文件关系留给下一片；什么都没做成时，至少做它一步。
    let room = !expired()
        || (matches!(mode, maintenance::MaintenanceMode::Pipeline { .. })
            && !run.advanced
            && !run.certified);
    if room && !stopped() && (session.db.read(xref::due)? || explicit) {
        // 缺一份证明就会漏算另一半资料的关联，等补齐再算。
        let rules = runtime.global.read(|global| {
            Ok(session
                .db
                .read(|view| super::rule_version::complete(global, view)))
        })??;
        if let Some(rules) = rules {
            xref_worked = xref::maintain(
                &session.db,
                session.via,
                &session.id,
                &rules,
                explicit,
                &stopped,
                &expired,
                |tx, document, generation| {
                    // 复用已验证的发布入口，局部边沿原 ID 幂等写入。
                    publish_document(
                        tx,
                        &ids,
                        &runtime.client,
                        document,
                        generation,
                        Publication::CrossDocumentBackfill,
                    )
                    .map(|_| ())
                    .map_err(|error| match error {
                        EntityDecisionError::Sql(error) => error,
                        _ => crate::infra::db::SqlError::row_shape(0),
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
        advanced: run.advanced || xref_worked,
        certified: run.certified,
    })
}

enum Publication {
    Local { removed: bool },
    CrossDocumentBackfill,
}

fn publish_document(
    tx: &mut Tx<'_>,
    ids: &HmacIds,
    signer: &ClientIdentity,
    doc: &str,
    generation: u32,
    publication: Publication,
) -> Result<(ProjectionChanges, Replay), EntityDecisionError> {
    let removed = matches!(publication, Publication::Local { removed: true });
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
    // 跨文件回填复用本地发布入口登记描述。风险 v1 只随本地证据的发布推进。
    if matches!(publication, Publication::Local { .. }) {
        crate::modules::rsk::enqueue_projection(tx, doc, winners)?;
    }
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
) -> Result<extract::ArbitrationSnapshot, EntityDecisionError> {
    resolve::with_manual_selections(view, ids, replay, doc, |locks, decisions| {
        extract::arbitrate_document(view, doc, ids, locks, decisions)
    })??
    .ok_or(EntityDecisionError::Budget)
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

/// 决定做成之后要告诉用户的事。
#[derive(Default)]
pub(crate) struct DecisionNotices {
    pub(crate) splits: Vec<resolve::SplitId>,
    /// 新登记占了一处本来还能找回的旧登记。
    pub(crate) superseded: Option<String>,
}

/// 图谱还没跟上这份资料：写明等的是哪一步，不一律叫人推进流水线。
fn unsettled(
    view: &Query<'_>,
    document: &str,
    rules: &super::rule_version::ValidRules,
) -> EntityDecisionError {
    match maintenance::unsettled_need(view, document, rules) {
        Ok(needs) => EntityDecisionError::Unsettled {
            document: document.to_owned(),
            needs,
        },
        Err(error) => error.into(),
    }
}

/// 只知道资料没跟上的，补上等的是哪一步。
fn named(
    view: &Query<'_>,
    error: EntityDecisionError,
    rules: &super::rule_version::ValidRules,
) -> EntityDecisionError {
    match error {
        EntityDecisionError::Unsettled {
            document,
            needs: None,
        } => unsettled(view, &document, rules),
        error => error,
    }
}

/// 调用方在项目生命周期锁内打开写会话；决定、派生与审计在一笔事务提交。
pub(crate) fn apply_entity_decision(
    session: &ProjectSession,
    runtime: &Runtime,
    intent: EntityIntent,
    current: bool,
) -> Result<(EntityDecisionResult, DecisionNotices), EntityDecisionError> {
    let ids = HmacIds::new(session.keys.id_key());
    let key = &runtime.client;
    let op = operation(&intent);
    let registered_mention = match &intent {
        EntityIntent::Create { mention } => Some(mention.clone()),
        _ => None,
    };
    let spec = OpSpec::new(AuditAction::EntityDecision, session.via)
        .target(&session.id)
        .detail(AuditDetail::new().label("op", operation_code(op)));
    let result = runtime
        .global
        .read(|global| {
            let result = session.db.write(spec, |tx| {
                let view = tx.query_view();
                let prior = resolve::load_replay(&view, &session.id, key, &[])?;
                let rules = super::rule_version::valid(global, &view)?;
                let mut identities = Vec::new();
                for doc in resolve::decision_documents(&view, &ids, &intent, &prior, current)
                    .map_err(|error| named(&view, error, &rules))?
                {
                    let generation = maintenance::document_current(&view, &doc, &rules)?
                        .map_or_else(|| Err(unsettled(&view, &doc, &rules)), Ok)?;
                    identities.extend(document_identities(&view, &ids, &prior, &doc, generation)?);
                }
                let before = if identities.is_empty() {
                    prior
                } else {
                    resolve::load_replay(&view, &session.id, key, &identities)?
                };
                let prepared =
                    resolve::prepare(&view, &ids, intent, &before, tx.hlc().wall_ms, current)
                        .map_err(|error| named(&view, error, &rules))?;
                let mut docs = Vec::new();
                for doc in &prepared.affected_documents {
                    if let Some(generation) = maintenance::document_current(&view, doc, &rules)? {
                        docs.push((doc, generation));
                        continue;
                    }
                    // 清除旧块上的锁不要求原输入仍有效；只移除决定，待办仍待投影。
                    if matches!(op, EntityDecisionOperation::ClearCandidateSelection) {
                        continue;
                    }
                    return Err(unsettled(&view, doc, &rules));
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
                    publish_document(
                        tx,
                        &ids,
                        key,
                        doc,
                        generation,
                        Publication::Local { removed: false },
                    )?;
                    crate::modules::navigation::refresh(tx, doc, false)?;
                    if let Some(mention) = &registered_mention {
                        resolve::clear_reparse_receipts(tx, &session.id, key, doc, mention)?;
                    }
                }
                maintenance::advance_graph_generation(tx)?;
                let mut detail = AuditDetail::new()
                    .label("op", operation_code(op))
                    .id("operation_id", &id);
                if let Some(count) = prepared.evidence_count {
                    detail = detail.count("evidence_count", count as u64);
                }
                if prepared
                    .split_notices
                    .iter()
                    .any(resolve::SplitId::can_confirm_current)
                {
                    detail = detail.flag("confirmed_current_side", true);
                }
                tx.set_detail(detail);
                let canonical_entity_ids: std::collections::BTreeSet<_> = prepared
                    .basis_entity_ids
                    .iter()
                    .map(|id| after.canonical.get(id).unwrap_or(id).clone())
                    .collect();
                let risk_entities: Vec<_> = prepared
                    .basis_entity_ids
                    .iter()
                    .flat_map(|id| [id, before.canonical.get(id).unwrap_or(id)])
                    .chain(canonical_entity_ids.iter())
                    .cloned()
                    .collect::<std::collections::BTreeSet<_>>()
                    .into_iter()
                    .collect();
                crate::modules::rsk::enqueue(tx, &[], &risk_entities, "entity_decision")?;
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
                Ok((
                    EntityDecisionResult {
                        operation_id: id,
                        operation: op,
                        basis_entity_ids: prepared.basis_entity_ids,
                        canonical_entity_ids: canonical_entity_ids.into_iter().collect(),
                        alias_id: prepared.alias_id,
                        mention_id: prepared.mention_id,
                        warnings: prepared.warnings,
                        selection_state,
                    },
                    DecisionNotices {
                        splits: prepared.split_notices,
                        superseded: prepared.superseded,
                    },
                ))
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
