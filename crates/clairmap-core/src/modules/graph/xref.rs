//! 跨文件推断的派生输入与锚点桶（ADR-0054）。事务只保存匹配键和证据引用。

mod matching;

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::audit::{AuditAction, Via};
use clairmap_contracts::ontology::{CANON_VERSION, EntityType, RelationType, Source};
use clairmap_contracts::parse_cmd::ReasonCount;
use clairmap_contracts::relation::{
    CrossDocument, XrefAnchor, XrefContribution, XrefEvidenceLocation, XrefLayer, XrefSignal,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::infra::db::{
    AuditDetail, Db, DbError, OpSpec, Query, SqlError, Tx, hex_lower, meta_get, meta_set,
};
use crate::infra::ids::HmacIds;
use crate::modules::extract::{self, GraphMention};
use crate::modules::resolve::{Assignment, full_id};
use crate::modules::{ingest, parse};

use super::derive::{DerivedEdge, EdgeEvidence, record_attr, relation_id, write_edge};
use super::maintenance;

pub(super) const ATTRIBUTE: &str = "_clairmap_relation_xref_v1";
pub(super) const VERSION: &str = "xref-relation-v1";
const PROOF: &str = "grf_xref_scoring";
const SCAN: &str = "grf_xref_scan_after";
/// 本程序重算过的桶，发布修订之和。旧版程序也重算桶，但只认一个规则指纹，会漏掉另一半资料的关联；
/// 它不记这个数，两边对不上就全部重算一次。
const RECALCULATED: &str = "grf_xref_recalculated_v1";
const MAX_PROFILES: u32 = 4096;
const MAX_DESCRIPTORS: u32 = 256;
const MAX_BUCKETS_PER_DOCUMENT: usize = 4096;

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Fact {
    mention: String,
    document: String,
    target: Option<String>,
    scope: Option<String>,
    class: Option<String>,
    purpose: Option<String>,
    basis: String,
    entity: String,
    generation: u32,
    revision: i64,
    revision_by: String,
    ingest_hlc: i64,
    confidence: f32,
    example: bool,
}

#[cfg(test)]
impl Fact {
    fn fixture(
        mention: &str,
        doc: &str,
        target: Option<&str>,
        scope: Option<&str>,
        purpose: Option<&str>,
    ) -> Self {
        Self {
            mention: mention.into(),
            document: doc.into(),
            target: target.map(str::to_owned),
            scope: scope.map(str::to_owned),
            class: Some("db_application".into()),
            purpose: purpose.map(str::to_owned),
            basis: mention.into(),
            entity: mention.into(),
            generation: 1,
            revision: 1,
            revision_by: "test".into(),
            ingest_hlc: 1,
            confidence: 0.65,
            example: false,
        }
    }
}

fn attr<'a>(mention: &'a GraphMention, name: &str) -> Option<&'a str> {
    let mut values = mention.attributes.iter().filter(|a| a.name == name);
    let value = &values.next()?.value;
    values.next().is_none().then_some(value.as_str())
}

fn encode(data: &impl Serialize) -> Result<String, SqlError> {
    serde_json::to_string(data).map_err(|_| SqlError::row_shape(0))
}

fn decode<T: serde::de::DeserializeOwned>(str: &str) -> Result<T, SqlError> {
    serde_json::from_str(str).map_err(|_| SqlError::row_shape(0))
}

fn digest(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

fn target_key(text: &str) -> bool {
    text.strip_prefix("name:").is_some_and(digest)
        || text
            .strip_prefix("service:")
            .is_some_and(|id| full_id(id, "ent_"))
        || text.strip_prefix("app:").is_some_and(digest)
}

fn account_scope(ids: &HmacIds, normalized: &str) -> Option<String> {
    if normalized.starts_with("?doc:") {
        return None;
    }
    let (_, scope) = normalized.rsplit_once('@')?;
    if let Some(application) = scope.strip_prefix("app:") {
        return ids
            .labelled("xref", &[b"app", application.as_bytes()])
            .ok()
            .map(|key| format!("app:{}", hex_lower(&key)));
    }
    let (host_port, proto) = scope.rsplit_once('/')?;
    if !matches!(proto, "tcp" | "udp" | "sctp" | "dccp")
        || clairmap_rules::engine::xref::target_service(host_port).is_none()
    {
        return None;
    }
    ids.entity_id(EntityType::Service, CANON_VERSION, scope)
        .ok()
        .map(|id| format!("service:{id}"))
}

fn facts(
    ids: &HmacIds,
    mentions: &[GraphMention],
    assignments: &[Assignment],
    generation: u32,
) -> (Vec<Fact>, Vec<Fact>) {
    if !mentions.iter().any(|m| {
        m.attributes.iter().any(|a| {
            matches!(
                a.name.as_str(),
                "_xref_target" | "_xref_class" | "_xref_purpose"
            )
        })
    }) {
        return (Vec::new(), Vec::new());
    }
    let mut by_mention = BTreeMap::new();
    for a in assignments.iter().filter(|a| a.role == "direct") {
        if !matches!(a.entity_type, EntityType::Account | EntityType::Credential) {
            continue;
        }
        by_mention
            .entry(a.mention_id.as_str())
            .and_modify(|slot| *slot = None)
            .or_insert(Some(a));
    }
    let mut profiles = Vec::new();
    let mut descriptors = Vec::new();
    for m in mentions {
        if m.retired
            || m.partial
            || m.unbound
            || m.source != Source::Rule
            || !matches!(m.entity_type, EntityType::Account | EntityType::Credential)
        {
            continue;
        }
        let target = attr(m, "_xref_target")
            .filter(|s| target_key(s))
            .map(str::to_owned);
        let class = attr(m, "_xref_class")
            .filter(|kind| {
                matches!(
                    *kind,
                    "app_connection" | "db_application" | "db_admin" | "app_admin" | "os"
                )
            })
            .map(str::to_owned);
        let purpose = attr(m, "_xref_purpose")
            .filter(|s| digest(s))
            .map(str::to_owned);
        if target.is_none() && class.is_none() && purpose.is_none() {
            continue;
        }
        let Some(Some(assignment)) = by_mention.get(m.id.as_str()) else {
            continue;
        };
        let Some(entity) = assignment
            .effective_id
            .as_ref()
            .filter(|_| assignment.entity_type == m.entity_type)
        else {
            continue;
        };
        let scope = if m.entity_type == EntityType::Account {
            m.normalized
                .as_deref()
                .and_then(|value| account_scope(ids, value))
        } else {
            None
        };
        let fact = Fact {
            mention: m.id.clone(),
            document: m.document_id.clone(),
            target,
            scope,
            class,
            purpose,
            basis: assignment.basis_id.clone(),
            entity: entity.clone(),
            generation,
            revision: m.revision,
            revision_by: m.revision_by.clone(),
            ingest_hlc: m.created_hlc,
            confidence: m.confidence,
            example: m.example,
        };
        if m.entity_type == EntityType::Account {
            profiles.push(fact);
        } else if fact.target.is_some() && fact.class.is_some() {
            descriptors.push(fact);
        }
    }
    profiles.sort_unstable_by(|a, b| a.mention.cmp(&b.mention));
    descriptors.sort_unstable_by(|a, b| a.mention.cmp(&b.mention));
    (profiles, descriptors)
}

const DOC_FACTS: &str = "SELECT 0, fact FROM grf_xref_profile WHERE deleted=0 AND document_id=?1
    UNION ALL SELECT 1, fact FROM grf_xref_descriptor WHERE deleted=0 AND document_id=?1 ORDER BY 1, 2";

fn collect_keys(
    view: &Query<'_>,
    profiles: &[Fact],
    descriptors: &[Fact],
    keys: &mut BTreeSet<String>,
) -> Result<(), SqlError> {
    let entities = BTreeSet::from_iter(profiles.iter().map(|p| p.entity.as_str()));
    let mut scopes: BTreeSet<String> = profiles.iter().filter_map(|p| p.scope.clone()).collect();
    keys.extend(
        profiles
            .iter()
            .chain(descriptors)
            .filter_map(|p| p.target.clone()),
    );
    if !entities.is_empty() {
        // 同一有效账号的其他画像影响类型冲突与跨资料佐证。
        for (target, scope) in view.query_all(
            "SELECT DISTINCT target_key,scope_key FROM grf_xref_profile
             WHERE deleted=0 AND entity_id IN (SELECT value FROM json_each(?1))",
            &[(&encode(&entities)?).into()],
            |row| Ok((row.get_opt_text(0)?, row.get_opt_text(1)?)),
        )? {
            keys.extend(target);
            scopes.extend(scope);
        }
    }
    if !scopes.is_empty() {
        keys.extend(view.query_all(
            "SELECT DISTINCT target_key FROM grf_xref_profile
             WHERE deleted=0 AND scope_key IN (SELECT value FROM json_each(?1)) AND target_key LIKE 'name:%'",
            &[(&encode(&scopes)?).into()],
            |row| row.get_text(0),
        )?);
    }
    keys.extend(scopes);
    Ok(())
}

fn queue(tx: &mut Tx<'_>, keys: &BTreeSet<String>) -> Result<(), SqlError> {
    if keys.is_empty() {
        return Ok(());
    }
    tx.execute(
        "INSERT INTO grf_xref_bucket(bucket_key,pending_revision)
         SELECT value,1 FROM json_each(?1) WHERE
            EXISTS(SELECT 1 FROM grf_xref_descriptor WHERE deleted=0 AND target_key=value)
            OR EXISTS(SELECT 1 FROM grf_xref_bucket WHERE bucket_key=value)
         ON CONFLICT(bucket_key) DO UPDATE SET pending=1,pending_revision=pending_revision+1",
        &[(&encode(keys)?).into()],
    )?;
    Ok(())
}

fn replace(
    tx: &mut Tx<'_>,
    document: &str,
    mut profiles: Vec<Fact>,
    mut descriptors: Vec<Fact>,
) -> Result<(), SqlError> {
    let view = tx.query_view();
    let mut old_profiles = Vec::new();
    let mut old_descriptors = Vec::new();
    for (kind, fact) in view.query_all(DOC_FACTS, &[document.into()], |row| {
        Ok((row.get_i64(0)?, decode::<Fact>(&row.get_text(1)?)?))
    })? {
        if kind == 0 {
            old_profiles.push(fact);
        } else {
            old_descriptors.push(fact);
        }
    }
    old_profiles.sort_unstable_by(|a, b| a.mention.cmp(&b.mention));
    old_descriptors.sort_unstable_by(|a, b| a.mention.cmp(&b.mention));
    let incomplete_key = format!("oversize:{document}");
    if old_profiles == profiles
        && old_descriptors == descriptors
        && (!profiles.is_empty()
            || !descriptors.is_empty()
            || view.query_i64(
                "SELECT EXISTS(SELECT 1 FROM grf_xref_bucket WHERE bucket_key=?1)",
                &[(&incomplete_key).into()],
            )? == 0)
    {
        return Ok(());
    }
    let mut keys = BTreeSet::new();
    collect_keys(&view, &old_profiles, &old_descriptors, &mut keys)?;
    collect_keys(&view, &profiles, &descriptors, &mut keys)?;
    // 超限时撤回旧贡献，其他图谱事实正常发布。旧贡献在入库时已经过同一上限。
    if keys.len() > MAX_BUCKETS_PER_DOCUMENT {
        keys.clear();
        collect_keys(&view, &old_profiles, &old_descriptors, &mut keys)?;
        profiles.clear();
        descriptors.clear();
        tx.execute(
            "INSERT INTO grf_xref_bucket(bucket_key,pending_revision,pending,diagnostics)
             VALUES(?1,0,0,'{\"too_many_document_buckets\":1}') ON CONFLICT DO NOTHING",
            &[(&incomplete_key).into()],
        )?;
    } else if !profiles.is_empty()
        || !descriptors.is_empty()
        || (old_profiles.is_empty() && old_descriptors.is_empty())
    {
        tx.execute(
            "DELETE FROM grf_xref_bucket WHERE bucket_key=?1",
            &[(&incomplete_key).into()],
        )?;
    }
    let by = tx.client_id().to_owned();
    let hlc = tx.hlc_packed();
    if !old_profiles.is_empty() {
        tx.execute(
            "UPDATE grf_xref_profile SET deleted=1,updated_by=?2,updated_hlc=?3
             WHERE document_id=?1 AND deleted=0",
            &[document.into(), (&by).into(), hlc.into()],
        )?;
    }
    if !old_descriptors.is_empty() {
        tx.execute(
            "UPDATE grf_xref_descriptor SET deleted=1,updated_by=?2,updated_hlc=?3
             WHERE document_id=?1 AND deleted=0",
            &[document.into(), (&by).into(), hlc.into()],
        )?;
    }
    for fact in profiles {
        tx.execute(
            "INSERT INTO grf_xref_profile(mention_id,document_id,target_key,scope_key,entity_id,fact,created_by,created_hlc)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8) ON CONFLICT(mention_id) DO UPDATE SET
             target_key=excluded.target_key,scope_key=excluded.scope_key,entity_id=excluded.entity_id,
             fact=excluded.fact,deleted=0,updated_by=excluded.created_by,updated_hlc=excluded.created_hlc",
            &[(&fact.mention).into(), document.into(), fact.target.as_deref().into(), fact.scope.as_deref().into(),
              (&fact.entity).into(), (&encode(&fact)?).into(), (&by).into(), hlc.into()],
        )?;
    }
    for fact in descriptors {
        tx.execute(
            "INSERT INTO grf_xref_descriptor(mention_id,document_id,target_key,fact,created_by,created_hlc)
             VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(mention_id) DO UPDATE SET
             target_key=excluded.target_key,fact=excluded.fact,deleted=0,
             updated_by=excluded.created_by,updated_hlc=excluded.created_hlc",
            &[(&fact.mention).into(), document.into(), fact.target.as_deref().into(), (&encode(&fact)?).into(),
              (&by).into(), hlc.into()],
        )?;
    }
    queue(tx, &keys)
}

pub(super) fn register(
    tx: &mut Tx<'_>,
    ids: &HmacIds,
    document: &str,
    mentions: &[GraphMention],
    assignments: &[Assignment],
    generation: u32,
) -> Result<(), SqlError> {
    let (profiles, descriptors) = facts(ids, mentions, assignments, generation);
    replace(tx, document, profiles, descriptors)
}

pub(super) fn invalidate(tx: &mut Tx<'_>, document: &str) -> Result<(), SqlError> {
    replace(tx, document, Vec::new(), Vec::new())
}

pub(crate) struct PipelineXrefStatus {
    pub(crate) pending: u64,
    pub(crate) backfill: bool,
    pub(crate) rules_changed: bool,
    pub(crate) skipped: Vec<ReasonCount>,
}

pub(crate) fn pipeline_status(view: &Query<'_>) -> Result<PipelineXrefStatus, SqlError> {
    if !crate::infra::db::has_migration(view, "grf", 3)? {
        return Ok(PipelineXrefStatus {
            pending: 0,
            // 状态查询走只读连接。让后台进入写会话后执行迁移及回填。
            backfill: maintenance::xref_backfill_due(view)?,
            rules_changed: false,
            skipped: vec![],
        });
    }
    let rules_changed = rules_changed(view)?;
    let backfill =
        !rules_changed && (maintenance::xref_backfill_due(view)? || recalculated_elsewhere(view)?);
    let pending = if rules_changed {
        0
    } else {
        view.query_i64("SELECT count(*) FROM grf_xref_bucket WHERE pending=1", &[])? as u64
    };
    let skipped = view.query_all(
        "SELECT d.key,sum(d.value) FROM grf_xref_bucket b, json_each(b.diagnostics) d
         WHERE b.pending=0 GROUP BY d.key ORDER BY d.key",
        &[],
        |row| {
            Ok(ReasonCount {
                reason: row.get_text(0)?,
                count: row.get_i64(1)? as u64,
            })
        },
    )?;
    Ok(PipelineXrefStatus {
        pending,
        backfill,
        rules_changed,
        skipped,
    })
}

/// 全部重新计算。超过上限的资料没有可算的内容，除外。
fn recalculate(tx: &mut Tx<'_>) -> Result<(), SqlError> {
    tx.execute(
        "UPDATE grf_xref_bucket SET pending=1,pending_revision=pending_revision+1
         WHERE diagnostics<>'{\"too_many_document_buckets\":1}'",
        &[],
    )?;
    let sum = published_revisions(&tx.query_view())?;
    meta_set(tx, RECALCULATED, &sum.to_string())?;
    Ok(())
}

fn published_revisions(view: &Query<'_>) -> Result<i64, SqlError> {
    view.query_i64(
        "SELECT coalesce(sum(published_revision),0) FROM grf_xref_bucket",
        &[],
    )
}

fn recalculated_here(view: &Query<'_>) -> Result<i64, SqlError> {
    meta_get(view, RECALCULATED)?
        .map_or(Ok(0), |sum| sum.parse().map_err(|_| SqlError::row_shape(0)))
}

fn recalculated_elsewhere(view: &Query<'_>) -> Result<bool, SqlError> {
    Ok(published_revisions(view)? != recalculated_here(view)?)
}

pub(super) fn rules_changed(view: &Query<'_>) -> Result<bool, SqlError> {
    Ok(meta_get(view, PROOF)?.is_some_and(|proof| proof != VERSION))
}

pub(super) fn due(view: &Query<'_>) -> Result<bool, SqlError> {
    if !crate::infra::db::has_migration(view, "grf", 3)? || rules_changed(view)? {
        return Ok(false);
    }
    unfinished(view)
}

/// 评分换版后仍有待办时，旧跨文件边可能影响名单排序。
pub(super) fn unfinished_after_scoring_change(view: &Query<'_>) -> Result<bool, SqlError> {
    Ok(crate::infra::db::has_migration(view, "grf", 3)?
        && rules_changed(view)?
        && unfinished(view)?)
}

fn unfinished(view: &Query<'_>) -> Result<bool, SqlError> {
    Ok(maintenance::xref_backfill_due(view)?
        || recalculated_elsewhere(view)?
        || view.query_i64(
            "SELECT EXISTS(SELECT 1 FROM grf_xref_bucket WHERE pending=1)",
            &[],
        )? != 0)
}

/// 只在当前快照中缓存资料证明，每份资料至多核对一次。
struct Live<'a, 's> {
    view: &'a Query<'s>,
    rules: &'a super::rule_version::ValidRules,
    generations: BTreeMap<String, Option<u32>>,
}

impl Live<'_, '_> {
    fn retain(&mut self, facts: Vec<Fact>) -> Result<Vec<Fact>, SqlError> {
        let mut output = Vec::new();
        for fact in facts {
            let generation = match self.generations.entry(fact.document.clone()) {
                std::collections::btree_map::Entry::Occupied(entry) => *entry.get(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    let doc = &fact.document;
                    let valid = if ingest::search_document(self.view, doc)?
                        && !maintenance::history_only(self.view, doc)?
                    {
                        let located = parse::search_generation(self.view, doc)?;
                        // 规则变了、还没重抽的资料，按它上次完整发布的内容算，与浏览所见一致。
                        // 两份资料一新一旧时也这样，关系不会因为只重抽了一头而消失。
                        match maintenance::published_for_read(self.view, doc, self.rules, located)?
                        {
                            Some(published) => Some(published),
                            None => maintenance::previous_publication(
                                self.view, doc, self.rules, located,
                            )?,
                        }
                        .map(|p| p.generation)
                    } else {
                        None
                    };
                    *entry.insert(valid)
                }
            };
            if generation == Some(fact.generation)
                && extract::evidence_location(self.view, &fact.mention)?.is_some_and(|location| {
                    !location.retired
                        && location.document_id == fact.document
                        && location.revision == fact.revision as u64
                        && location.revision_by == fact.revision_by
                })
            {
                output.push(fact);
            }
        }
        Ok(output)
    }
}

struct LocalAccount {
    entity: String,
    normalized: String,
}

fn local_accounts(view: &Query<'_>, descriptor: &Fact) -> Result<Vec<LocalAccount>, SqlError> {
    let refs = view.query_all(
        "SELECT DISTINCT r.from_entity_id,a.mention_id,a.payload_revision,a.payload_revision_by
         FROM grf_relation_evidence c JOIN grf_relation r ON r.id=c.relation_id
         JOIN grf_relation_evidence a ON a.relation_id=r.id
         WHERE c.mention_id=?1 AND c.role='to' AND c.deleted=0 AND c.payload_revision=?2
         AND c.payload_revision_by=?3 AND c.evidence_generation=?4
         AND r.relation_type='uses_credential' AND r.deleted=0 AND r.state!='rejected'
         AND a.role='from' AND a.document_id=c.document_id AND a.deleted=0
         AND a.evidence_generation=c.evidence_generation AND r.from_entity_id IS NOT NULL",
        &[
            (&descriptor.mention).into(),
            descriptor.revision.into(),
            (&descriptor.revision_by).into(),
            descriptor.generation.into(),
        ],
        |row| {
            Ok((
                row.get_text(0)?,
                row.get_text(1)?,
                row.get_i64(2)?,
                row.get_opt_text(3)?,
            ))
        },
    )?;
    let mut accounts = Vec::new();
    for (entity, mention, revision, by) in refs {
        if let Some(m) = extract::graph_mention(view, &mention)?
            && !m.retired
            && m.entity_type == EntityType::Account
            && m.revision == revision
            && by.as_deref().is_none_or(|by| by == m.revision_by)
            && let Some(normalized) = m.normalized
        {
            accounts.push(LocalAccount { entity, normalized });
        }
    }
    Ok(accounts)
}

fn username(value: &str) -> &str {
    let raw = if value.starts_with("?doc:") {
        value.split_once('#').map_or(value, |(_, tail)| tail)
    } else {
        value
    };
    raw.rsplit_once('@').map_or(raw, |(user, _)| user)
}

struct MatchContext<'a> {
    anchors: &'a matching::Anchors<'a>,
    descriptor: &'a Fact,
    layer: XrefLayer,
    count: u32,
}

fn evidence(fact: &Fact, role: &'static str) -> EdgeEvidence {
    EdgeEvidence {
        mention: fact.mention.clone(),
        document: fact.document.clone(),
        source: Source::Rule,
        revision: fact.revision,
        revision_by: fact.revision_by.clone(),
        ingest_hlc: fact.ingest_hlc,
        generation: fact.generation,
        role: role.into(),
    }
}

fn score(
    context: &MatchContext<'_>,
    account: &Fact,
    anchor: XrefAnchor,
    class_conflict: bool,
    corroborated: bool,
    same_user: bool,
) -> Result<DerivedEdge, SqlError> {
    use XrefSignal as S;
    let d = context.descriptor;
    let mut signals = Vec::new();
    let mut push = |signal, delta| signals.push(XrefContribution { signal, delta });
    push(S::XrefInference, -1.20);
    let (signal, delta) = match anchor {
        XrefAnchor::Service | XrefAnchor::App => (S::XrefAnchorService, 0.30),
        XrefAnchor::NameDirect => (S::XrefAnchorNameDirect, 0.30),
        XrefAnchor::NameBound => (S::XrefAnchorNameBound, 0.15),
    };
    push(signal, delta);
    if context.anchors.multi_scope() {
        push(S::XrefAnchorNameMulti, -0.30);
    }
    push(S::XrefClass, 0.40);
    if class_conflict {
        push(S::XrefClassConflict, -0.40);
    }
    match context.layer {
        XrefLayer::PurposeMatch => push(S::XrefPurpose, 0.50),
        XrefLayer::PurposeAbsent => {}
        XrefLayer::PurposeUnrecorded => push(S::XrefPurposeUnrecorded, -0.90),
    }
    if context.count == 1 {
        push(S::XrefUnique, 0.20);
    } else {
        push(S::XrefAmbiguous, -1.20);
    }
    if corroborated {
        push(S::XrefCorroborated, 0.10);
    }
    if same_user {
        push(S::XrefUsername, 0.40);
    }
    let prior = account.confidence.min(d.confidence).min(0.8);
    let mut confidence = clairmap_rules::engine::confidence::log_odds_score(
        prior,
        signals.iter().map(|s| s.delta).sum(),
    )
    .min(0.79);
    if context.count > 1 || context.layer == XrefLayer::PurposeUnrecorded {
        confidence = confidence.min(0.45);
    }
    if account.example || d.example {
        confidence = confidence.min(0.30);
    }
    let metadata = CrossDocument {
        account_document_id: account.document.clone(),
        credential_document_id: d.document.clone(),
        layer: context.layer,
        anchor,
        candidate_count: context.count,
        mutual_exclusion_group: (context.count > 1)
            .then(|| hex_lower(&Sha256::digest(d.mention.as_bytes()))),
        scoring_version: VERSION.into(),
        old_rules: None,
        prior,
        signals,
    };
    let mut supports = vec![evidence(account, "account"), evidence(d, "credential")];
    if anchor == XrefAnchor::NameBound {
        supports.extend(
            context
                .anchors
                .witnesses(account, &d.document)
                .into_iter()
                .map(|w| evidence(w, "xref_binding")),
        );
    }
    let ty = RelationType::UsesCredential;
    Ok(DerivedEdge {
        id: relation_id(ty, &account.mention, &d.mention, &mut [])
            .ok_or_else(|| SqlError::row_shape(0))?,
        ty,
        from_basis: account.basis.clone(),
        to_basis: d.basis.clone(),
        from: Some(account.entity.clone()),
        to: Some(d.entity.clone()),
        identity: vec![],
        attributes: vec![record_attr(ATTRIBUTE, &metadata)?],
        confidence,
        evidence: supports,
    })
}

type Diagnostics = BTreeMap<&'static str, u64>;

fn increment(diagnostics: &mut Diagnostics, reason: &'static str) {
    *diagnostics.entry(reason).or_default() += 1;
}

fn calculate(
    view: &Query<'_>,
    rules: &super::rule_version::ValidRules,
    bucket: &str,
) -> Result<(Vec<DerivedEdge>, Diagnostics), SqlError> {
    let mut diagnostics = Diagnostics::new();
    let mut live = Live {
        view,
        rules,
        generations: BTreeMap::new(),
    };
    let descriptors = view.query_all(
        "SELECT fact FROM grf_xref_descriptor WHERE deleted=0 AND target_key=?1 ORDER BY mention_id LIMIT ?2",
        &[bucket.into(), (MAX_DESCRIPTORS + 1).into()],
        |row| decode(&row.get_text(0)?),
    )?;
    if descriptors.len() > MAX_DESCRIPTORS as usize {
        increment(&mut diagnostics, "too_large");
        return Ok((vec![], diagnostics));
    }
    let descriptors = live.retain(descriptors)?;
    if descriptors.is_empty() {
        return Ok((vec![], diagnostics));
    }
    let named = if bucket.starts_with("name:") {
        view.query_all(
            "SELECT fact FROM grf_xref_profile WHERE deleted=0 AND target_key=?1 ORDER BY mention_id LIMIT ?2",
            &[bucket.into(), (MAX_PROFILES + 1).into()],
            |row| decode(&row.get_text(0)?),
        )?
    } else {
        vec![]
    };
    if named.len() > MAX_PROFILES as usize {
        increment(&mut diagnostics, "too_large");
        return Ok((vec![], diagnostics));
    }
    let named = live.retain(named)?;
    let anchors = matching::Anchors::new(bucket, &named);
    if anchors.conflict_count() != 0 {
        diagnostics.insert("conflicting_binding", anchors.conflict_count() as u64);
    }
    let scopes = anchors.scopes();
    let scoped: Vec<Fact> = if scopes.is_empty() {
        vec![]
    } else {
        view.query_all(
            "SELECT fact FROM grf_xref_profile
             WHERE deleted=0 AND scope_key IN (SELECT value FROM json_each(?1)) AND (?2 IS NULL OR target_key IS NOT ?2)
             ORDER BY mention_id LIMIT ?3",
            &[(&encode(&scopes)?).into(), bucket.starts_with("name:").then_some(bucket).into(), (MAX_PROFILES + 1).into()],
            |row| decode(&row.get_text(0)?),
        )?
    };
    if scoped.len() + named.len() > MAX_PROFILES as usize {
        increment(&mut diagnostics, "too_large");
        return Ok((vec![], diagnostics));
    }
    let mut profiles = live.retain(scoped)?;
    profiles.extend(named.iter().cloned());
    profiles.sort_unstable_by(|a, b| a.mention.cmp(&b.mention));

    let mut edges = BTreeMap::<(String, String), Vec<DerivedEdge>>::new();
    let mut class_conflicts = BTreeMap::<String, Option<bool>>::new();
    for descriptor in descriptors {
        let (layer, groups) = match matching::candidates(&anchors, &profiles, &descriptor) {
            matching::Selection::Skip(reason) => {
                increment(&mut diagnostics, reason);
                continue;
            }
            matching::Selection::Matches(layer, groups) => (layer, groups),
        };
        let local = local_accounts(view, &descriptor)?;
        if local
            .iter()
            .any(|a| !a.normalized.starts_with("?doc:") && groups.keys().any(|id| *id != a.entity))
        {
            increment(&mut diagnostics, "local_conflict");
            continue;
        }
        let count = groups.len() as u32;
        let context = MatchContext {
            anchors: &anchors,
            descriptor: &descriptor,
            layer,
            count,
        };
        for (entity, candidates) in groups {
            if local.iter().any(|a| a.entity == entity) {
                continue;
            }
            let class_conflict = match class_conflicts.entry(entity.to_owned()) {
                std::collections::btree_map::Entry::Occupied(slot) => *slot.get(),
                std::collections::btree_map::Entry::Vacant(slot) => {
                    let records = view.query_all(
                        "SELECT fact FROM grf_xref_profile WHERE deleted=0 AND entity_id=?1 LIMIT ?2",
                        &[entity.into(), (MAX_PROFILES + 1).into()],
                        |row| decode(&row.get_text(0)?),
                    )?;
                    let conflict = if records.len() <= MAX_PROFILES as usize {
                        Some(
                            live.retain(records)?
                                .into_iter()
                                .filter_map(|p| p.class)
                                .collect::<BTreeSet<_>>()
                                .len()
                                > 1,
                        )
                    } else {
                        None
                    };
                    *slot.insert(conflict)
                }
            };
            let Some(class_conflict) = class_conflict else {
                increment(&mut diagnostics, "too_large");
                continue;
            };
            let group = edges
                .entry((entity.to_owned(), descriptor.entity.clone()))
                .or_default();
            let mut corroboration = BTreeMap::new();
            // 每类佐证只记首份资料，以及是否还有第二份资料。
            let corroboration_key = |account: &Fact, anchor: XrefAnchor| {
                let kind = match anchor {
                    XrefAnchor::Service => 0,
                    XrefAnchor::App => 1,
                    XrefAnchor::NameDirect => 2,
                    XrefAnchor::NameBound => 3,
                };
                (account.scope.clone(), account.purpose.clone(), kind)
            };
            for (account, anchor) in &candidates {
                let (first, repeated) = corroboration
                    .entry(corroboration_key(account, *anchor))
                    .or_insert((account.document.as_str(), false));
                *repeated |= *first != account.document;
            }
            for (account, anchor) in candidates {
                let corroborated = corroboration[&corroboration_key(account, anchor)].1;
                let same_user = if local.iter().any(|a| a.normalized.starts_with("?doc:")) {
                    extract::graph_mention(view, &account.mention)?
                        .and_then(|m| m.normalized)
                        .is_some_and(|value| {
                            local.iter().any(|a| {
                                a.normalized.starts_with("?doc:")
                                    && username(&a.normalized) == username(&value)
                            })
                        })
                } else {
                    false
                };
                group.push(score(
                    &context,
                    account,
                    anchor,
                    class_conflict,
                    corroborated,
                    same_user,
                )?);
                group.sort_unstable_by(|a, b| {
                    b.confidence
                        .total_cmp(&a.confidence)
                        .then_with(|| a.id.cmp(&b.id))
                });
                if group.len() > 4 {
                    group.pop();
                    increment(&mut diagnostics, "support_cap");
                }
            }
        }
    }
    Ok((edges.into_values().flatten().collect(), diagnostics))
}

fn tombstone(tx: &mut Tx<'_>, ids: &[String]) -> Result<usize, SqlError> {
    if ids.is_empty() {
        return Ok(0);
    }
    let rows = encode(&ids)?;
    let by = tx.client_id().to_owned();
    let hlc = tx.hlc_packed();
    tx.execute(
        "UPDATE grf_relation_evidence SET deleted=1,updated_by=?1,updated_hlc=?2
         WHERE deleted=0 AND relation_id IN (SELECT value FROM json_each(?3))",
        &[(&by).into(), hlc.into(), (&rows).into()],
    )?;
    tx.execute(
        "UPDATE grf_relation SET deleted=1,updated_by=?1,updated_hlc=?2
         WHERE deleted=0 AND id IN (SELECT value FROM json_each(?3))",
        &[(&by).into(), hlc.into(), (&rows).into()],
    )
}

fn publish_bucket(tx: &mut Tx<'_>, bucket: &str, edges: &[DerivedEdge]) -> Result<usize, SqlError> {
    let view = tx.query_view();
    let mut pairs: BTreeSet<(String,String)> = view.query_all(
        "SELECT DISTINCT from_entity_id,to_entity_id FROM grf_xref_edge WHERE bucket_key=?1 AND candidate IS NOT NULL",
        &[bucket.into()], |row| Ok((row.get_text(0)?,row.get_text(1)?)),
    )?.into_iter().collect();
    let by = tx.client_id().to_owned();
    let hlc = tx.hlc_packed();
    tx.execute(
        "UPDATE grf_xref_edge SET candidate=NULL,deleted=1,updated_by=?2,updated_hlc=?3
         WHERE bucket_key=?1 AND candidate IS NOT NULL",
        &[bucket.into(), (&by).into(), hlc.into()],
    )?;
    for edge in edges {
        let (Some(from), Some(to)) = (&edge.from, &edge.to) else {
            return Err(SqlError::row_shape(0));
        };
        if let Some(old) = tx.query_view().query_opt(
            "SELECT from_entity_id,to_entity_id FROM grf_xref_edge WHERE relation_id=?1",
            &[(&edge.id).into()],
            |row| Ok((row.get_text(0)?, row.get_text(1)?)),
        )? {
            pairs.insert(old);
        }
        pairs.insert((from.clone(), to.clone()));
        tx.execute(
            "INSERT INTO grf_xref_edge(relation_id,bucket_key,from_entity_id,to_entity_id,confidence,candidate,created_by,created_hlc)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8) ON CONFLICT(relation_id) DO UPDATE SET bucket_key=excluded.bucket_key,
             from_entity_id=excluded.from_entity_id,to_entity_id=excluded.to_entity_id,
             confidence=excluded.confidence,candidate=excluded.candidate,deleted=0,
             updated_by=excluded.created_by,updated_hlc=excluded.created_hlc",
            &[(&edge.id).into(),bucket.into(),from.into(),to.into(), f64::from(edge.confidence).into(),
              (&encode(edge)?).into(),(&by).into(),hlc.into()],
        )?;
    }
    let mut changed = 0;
    let mut affected = BTreeSet::new();
    for (from, to) in pairs {
        let selected: Vec<DerivedEdge> = tx.query_view().query_all(
            "SELECT candidate FROM grf_xref_edge WHERE from_entity_id=?1 AND to_entity_id=?2 AND candidate IS NOT NULL
             ORDER BY confidence DESC, relation_id LIMIT 4",
            &[(&from).into(),(&to).into()], |row| decode(&row.get_text(0)?),
        )?;
        let keep = encode(&selected.iter().map(|e| e.id.as_str()).collect::<Vec<_>>())?;
        let old = tx.query_view().query_all(
            "SELECT r.id FROM grf_relation r WHERE r.from_entity_id=?1 AND r.to_entity_id=?2 AND r.deleted=0
             AND EXISTS (SELECT 1 FROM grf_xref_edge x WHERE x.relation_id=r.id)
             AND r.id NOT IN (SELECT value FROM json_each(?3))",
            &[(&from).into(),(&to).into(),(&keep).into()], |row| row.get_text(0),
        )?;
        if !old.is_empty() {
            affected.extend(tx.query_view().query_all(
                "SELECT DISTINCT e.document_id FROM json_each(?1) ids
                 JOIN grf_relation_evidence e ON e.relation_id=ids.value WHERE e.deleted=0",
                &[(&encode(&old)?).into()],
                |row| row.get_text(0),
            )?);
            changed += tombstone(tx, &old)?;
        }
        for edge in selected {
            let keep = encode(
                &edge
                    .evidence
                    .iter()
                    .map(|s| (&s.mention, &s.role))
                    .collect::<Vec<_>>(),
            )?;
            let client = tx.client_id().to_owned();
            let hlc = tx.hlc_packed();
            let stale = tx.execute(
                "UPDATE grf_relation_evidence SET deleted=1,updated_by=?1,updated_hlc=?2
                 WHERE relation_id=?3 AND deleted=0 AND NOT EXISTS(
                   SELECT 1 FROM json_each(?4) k WHERE json_extract(k.value,'$[0]')=mention_id
                    AND json_extract(k.value,'$[1]')=role)",
                &[
                    (&client).into(),
                    hlc.into(),
                    (&edge.id).into(),
                    (&keep).into(),
                ],
            )? != 0;
            let published = write_edge(tx, &edge)?;
            if stale || published {
                changed += 1;
                affected.extend(edge.evidence.into_iter().map(|evidence| evidence.document));
            }
        }
    }
    if !affected.is_empty() && crate::infra::db::has_migration(&tx.query_view(), "rsk", 1)? {
        crate::modules::rsk::enqueue(
            tx,
            &affected.into_iter().collect::<Vec<_>>(),
            &[],
            "graph_xref",
        )?;
    }
    Ok(changed)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn maintain(
    db: &Db,
    via: Via,
    project: &str,
    rules: &super::rule_version::ValidRules,
    explicit: bool,
    cancelled: &dyn Fn() -> bool,
    expired: &dyn Fn() -> bool,
    backfill: impl Fn(&mut Tx<'_>, &str, u32) -> Result<(), SqlError>,
) -> Result<bool, DbError> {
    let mut worked = false;
    // 至少做一步再看时间，由调用方决定进不进来。
    let attempted = std::cell::Cell::new(false);
    let stopped = || cancelled() || (attempted.get() && expired());
    let spec = || OpSpec::new(AuditAction::GraphProject, via).target(project);
    if stopped() || !db.read(|view| crate::infra::db::has_migration(view, "grf", 3))? {
        return Ok(false);
    }
    if db.read(rules_changed)? {
        if !explicit {
            return Ok(false);
        }
        db.write(spec(), |tx| {
            recalculate(tx)?;
            meta_set(tx, PROOF, VERSION)?;
            Ok::<_, SqlError>(())
        })?;
        worked = true;
    }
    if db.read(recalculated_elsewhere)? {
        db.write(spec(), recalculate)?;
        worked = true;
    }
    while !stopped() && db.read(maintenance::xref_backfill_due)? {
        db.write(spec(), |tx| {
            let after = meta_get(&tx.query_view(), SCAN)?.unwrap_or_default();
            let page = maintenance::xref_backfill_page(&tx.query_view(), &after)?;
            for (doc, generation) in &page {
                if maintenance::document_current(&tx.query_view(), doc, rules)? == Some(*generation)
                {
                    backfill(tx, doc, *generation)?;
                }
            }
            if let Some((doc, _)) = page.last() {
                meta_set(tx, SCAN, doc)?;
            } else {
                maintenance::xref_backfill_complete(tx)?;
            }
            tx.set_detail(AuditDetail::new().count("xref_backfill_documents", page.len() as u64));
            Ok::<_, SqlError>(())
        })?;
        worked = true;
        attempted.set(true);
    }
    while !stopped() {
        // 匹配在读快照中完成，发布时核对桶输入版本。写锁只覆盖发布和审计。
        let Some((bucket, revision, edges, diagnostics)) = db.read(|view| {
            let next = view.query_opt(
                "SELECT bucket_key,pending_revision FROM grf_xref_bucket
                 WHERE pending=1 ORDER BY bucket_key LIMIT 1",
                &[],
                |row| Ok((row.get_text(0)?, row.get_i64(1)?)),
            )?;
            let Some((bucket, revision)) = next else {
                return Ok(None);
            };
            let (edges, diagnostics) = calculate(view, rules, &bucket)?;
            Ok(Some((bucket, revision, edges, diagnostics)))
        })?
        else {
            break;
        };
        let published = db.write(spec(), |tx| {
            let current = tx.query_view().query_opt(
                "SELECT pending_revision,published_revision FROM grf_xref_bucket WHERE bucket_key=?1 AND pending=1",
                &[(&bucket).into()],
                |row| Ok((row.get_i64(0)?, row.get_i64(1)?)),
            )?;
            let Some((_, before)) = current.filter(|(pending, _)| *pending == revision) else {
                return Ok::<_,SqlError>(false);
            };
            let sum = recalculated_here(&tx.query_view())? + revision - before;
            meta_set(tx, RECALCULATED, &sum.to_string())?;
            let changes = publish_bucket(tx,&bucket,&edges)?;
            tx.execute(
                "UPDATE grf_xref_bucket SET published_revision=?2,pending=0,diagnostics=?3 WHERE bucket_key=?1",
                &[(&bucket).into(),revision.into(),(&encode(&diagnostics)?).into()],
            )?;
            meta_set(tx,PROOF,VERSION)?;
            if changes>0 { maintenance::advance_graph_generation(tx)?; }
            tx.set_detail(AuditDetail::new().count("xref_buckets",1)
                .count("relations_changed",changes as u64)
                .count("xref_skipped",diagnostics.values().sum()));
            Ok(true)
        })?;
        worked |= published;
        attempted.set(true);
    }
    Ok(worked)
}

pub(super) fn locations(
    view: &Query<'_>,
    evidence: &clairmap_contracts::entity::GraphEvidence,
    base: &str,
) -> Result<Option<XrefEvidenceLocation>, SqlError> {
    if evidence.retired
        || evidence.unavailable
        || !matches!(
            evidence.role.as_str(),
            "account" | "credential" | "xref_binding"
        )
    {
        return Ok(None);
    }
    let Some(mention) = extract::graph_mention(view, &evidence.mention_id)? else {
        return Ok(None);
    };
    let span = |name| -> Result<_, SqlError> {
        let Some(part) = attr(&mention, name)
            .map(decode::<clairmap_contracts::ontology::MentionPart>)
            .transpose()?
        else {
            return Ok(None);
        };
        let generation =
            u32::try_from(evidence.evidence_generation).map_err(|_| SqlError::row_shape(0))?;
        let readable =
            parse::location_block(view, &evidence.document_id, generation, &part.block_id)?
                .is_some_and(|block| {
                    let start = part.span.start as usize;
                    let end = part.span.end as usize;
                    start < end && block.text.get(start..end).is_some()
                });
        Ok(readable.then_some(part))
    };
    let location = XrefEvidenceLocation {
        base_relation_id: base.into(),
        mention_id: evidence.mention_id.clone(),
        target: span("_xref_target_span")?,
        class: span("_xref_class_span")?,
        purpose: span("_xref_purpose_span")?,
    };
    Ok(Some(location))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grf_009_xref_confidence_caps_and_preserves_base_ids() {
        let credential = format!("men_{:032x}", 1);
        let reader = format!("men_{:032x}", 2);
        let mut descriptor = Fact::fixture(&credential, "memo", Some("name:demo"), None, None);
        let mut account = Fact::fixture(&reader, "ledger", Some("name:demo"), None, None);
        descriptor.confidence = 0.95;
        account.confidence = 0.95;
        let named = [account.clone()];
        let anchors = matching::Anchors::new("name:demo", &named);
        let context = |descriptor, layer, count| MatchContext {
            anchors: &anchors,
            descriptor,
            layer,
            count,
        };
        let derive = |ctx, account| {
            score(&ctx, account, XrefAnchor::NameDirect, false, true, true).expect("评分与证据")
        };
        let unique = derive(context(&descriptor, XrefLayer::PurposeMatch, 1), &account);
        let fallback = derive(
            context(&descriptor, XrefLayer::PurposeUnrecorded, 1),
            &account,
        );
        let ambiguous = derive(context(&descriptor, XrefLayer::PurposeMatch, 2), &account);
        let example_account = Fact {
            example: true,
            ..account.clone()
        };
        let example = derive(
            context(&descriptor, XrefLayer::PurposeMatch, 1),
            &example_account,
        );
        assert_eq!(unique.confidence, 0.79);
        assert!(fallback.confidence <= 0.45);
        assert!(ambiguous.confidence <= 0.45);
        assert!(example.confidence <= 0.30);
        assert_eq!(unique.id, ambiguous.id);
        assert_eq!(unique.id, example.id);
    }
}
