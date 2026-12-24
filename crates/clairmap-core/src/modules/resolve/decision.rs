//! D151：项目决定的签名与只追加储存。入口在同一写快照验证并冻结业务引用；这里校验封装，不读 D 投影。

use base64::prelude::{BASE64_STANDARD, Engine as _};
use clairmap_contracts::common::Hlc;
use clairmap_contracts::entity::{
    CandidateIdentityBasis, CandidateInterpretation, CandidateSelectionKey, CandidateSelectionSlot,
    DECISION_ENVELOPE_VERSION, DecisionAliasBasis, DecisionEnvelope, DecisionEvidencePart,
    DecisionEvidenceRef, DecisionIdentity, DecisionPayload, DecisionSupportRole, DecisionTarget,
    EntityIdentityKind,
};
use clairmap_contracts::ontology::{
    EntityType, IdScheme, ONTOLOGY_REVISION, ONTOLOGY_VERSION, Source,
};
use clairmap_rules::engine::arbitration::{MAX_DEPENDENCY_DEPTH, MAX_PARTS};
use serde::Deserialize;
use serde_json::Value;

use super::intent::{ProjectFull, ProjectQuota};
use super::read::full_id;
use crate::infra::crypto::keystore::{ClientIdentity, verify_signature};
use crate::infra::db::{MAX_SAFE_INTEGER, OpError, Query, Row, SqlError, Tx, enum_text};
use crate::infra::ids::{is_uuid_v7, uuid_v7_at};
use crate::modules::audit::jcs_canonicalize;

const MAX_ENVELOPE_BYTES: usize = 1024 * 1024;
const MAX_REPLAY_BYTES: usize = 32 * MAX_ENVELOPE_BYTES;
const MAX_DECISIONS: usize = 16_384;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::modules) enum DecisionError {
    Scope,
    Invalid,
    Signature,
    Integrity,
    Budget,
    /// 日志合计到了上限，与单个决定的大小无关。
    Full(ProjectFull),
    Storage,
    RandomUnavailable,
}

impl std::fmt::Display for DecisionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Scope => "决定不属于本项目或客户端",
            Self::Invalid => "决定信封或载荷无效",
            Self::Signature => "决定签名无法验证",
            Self::Integrity => "决定日志完整性校验失败",
            Self::Budget => "决定重放超出预算",
            Self::Full(_) => "全项目的人工决定攒满了",
            Self::Storage => "决定日志访问失败",
            Self::RandomUnavailable => "无法分配决定 ID",
        })
    }
}

impl std::error::Error for DecisionError {}

impl OpError for DecisionError {
    fn error_class(&self) -> &'static str {
        match self {
            Self::Scope => "decision_scope",
            Self::Invalid => "decision_invalid",
            Self::Signature => "decision_signature",
            Self::Integrity => "decision_integrity",
            Self::Budget => "decision_budget",
            Self::Full(_) => "decision_project_full",
            Self::Storage => "decision_storage",
            Self::RandomUnavailable => "decision_id_unavailable",
        }
    }
}

impl From<SqlError> for DecisionError {
    fn from(_: SqlError) -> Self {
        Self::Storage
    }
}

/// 只有 本机签名/严格验签 两个入口能构造。重放不直接信任数据库或调用方反序列化的契约结构。
#[derive(Clone)]
pub(in crate::modules) struct VerifiedDecision(DecisionEnvelope);

impl VerifiedDecision {
    pub(in crate::modules) fn envelope(&self) -> &DecisionEnvelope {
        &self.0
    }

    #[cfg(test)]
    pub(super) fn signed_for_tests(envelope: DecisionEnvelope, signer: &ClientIdentity) -> Self {
        sign(envelope, signer).expect("有效的夹具决定").0
    }
}

/// 必须在已有审计的项目写事务内调用；失败须使调用方回滚，不提交部分投影。
pub(in crate::modules) fn append_local(
    tx: &mut Tx<'_>,
    signer: &ClientIdentity,
    source: Source,
    payload: DecisionPayload,
) -> Result<VerifiedDecision, DecisionError> {
    let project_id = tx.project_id().ok_or(DecisionError::Scope)?.to_owned();
    if signer.client_id() != tx.client_id() || !is_uuid_v7(&project_id) {
        return Err(DecisionError::Scope);
    }
    let client_id = tx.client_id().to_owned();
    let previous = tx.query_opt(
        "SELECT seq FROM ers_decision WHERE client_id = ?1 ORDER BY seq DESC LIMIT 1",
        &[(&client_id).into()],
        |row| row.get_i64(0),
    )?;
    let seq = u64::try_from(previous.unwrap_or(0))
        .ok()
        .and_then(|n| n.checked_add(1))
        .filter(|&n| safe_seq(n))
        .ok_or(DecisionError::Budget)?;
    let id = uuid_v7_at(tx.hlc().wall_ms).map_err(|_| DecisionError::RandomUnavailable)?;
    let (decision, bytes) = sign(
        DecisionEnvelope {
            schema_version: DECISION_ENVELOPE_VERSION,
            id,
            project_id,
            ontology_version: ONTOLOGY_VERSION,
            ontology_revision: ONTOLOGY_REVISION,
            client_id,
            seq,
            hlc: tx.hlc(),
            source,
            payload,
            signature: String::new(),
        },
        signer,
    )?;
    insert(tx, &decision, &bytes)?;
    Ok(decision)
}

fn sign(
    mut envelope: DecisionEnvelope,
    signer: &ClientIdentity,
) -> Result<(VerifiedDecision, Vec<u8>), DecisionError> {
    if envelope.client_id != signer.client_id() {
        return Err(DecisionError::Scope);
    }
    validate_envelope(&envelope)?;
    let mut value = serde_json::to_value(&envelope).map_err(|_| DecisionError::Invalid)?;
    let body = signing_body(&mut value)?;
    if body.len() > MAX_ENVELOPE_BYTES {
        return Err(DecisionError::Budget);
    }
    envelope.signature = BASE64_STANDARD.encode(signer.sign(&body));
    let raw = canonical(&serde_json::to_value(&envelope).map_err(|_| DecisionError::Invalid)?)?;
    if raw.len() > MAX_ENVELOPE_BYTES {
        return Err(DecisionError::Budget);
    }
    Ok((VerifiedDecision(envelope), raw))
}

fn canonical(value: &Value) -> Result<Vec<u8>, DecisionError> {
    jcs_canonicalize(value)
        .map(String::into_bytes)
        .map_err(|_| DecisionError::Invalid)
}

fn signing_body(value: &mut Value) -> Result<Vec<u8>, DecisionError> {
    value
        .as_object_mut()
        .and_then(|obj| obj.remove("signature"))
        .ok_or(DecisionError::Invalid)?;
    canonical(value)
}

#[derive(Deserialize)]
struct Header {
    schema_version: u32,
    id: String,
    project_id: String,
    ontology_version: u32,
    ontology_revision: u32,
    client_id: String,
    seq: u64,
    hlc: Hlc,
    source: String,
    signature: String,
}

impl Header {
    fn known(&self) -> bool {
        self.schema_version == DECISION_ENVELOPE_VERSION
            && self.ontology_version == ONTOLOGY_VERSION
            && self.ontology_revision == ONTOLOGY_REVISION
    }

    fn validate(&self, project_id: &str) -> Result<(), DecisionError> {
        if self.project_id != project_id {
            return Err(DecisionError::Scope);
        }
        require(
            is_uuid_v7(&self.project_id)
                && is_uuid_v7(&self.id)
                && is_uuid_v7(&self.client_id)
                && self.schema_version > 0
                && self.ontology_version > 0
                && self.ontology_revision > 0
                && safe_seq(self.seq)
                && self.hlc.validate().is_ok(),
        )
    }
}

fn read_signed(
    bytes: &[u8],
    project_id: &str,
    public_key: &mut impl FnMut(&str) -> Option<[u8; 32]>,
) -> Result<(Header, Option<VerifiedDecision>), DecisionError> {
    if bytes.len() > MAX_ENVELOPE_BYTES {
        return Err(DecisionError::Budget);
    }
    let mut value: Value = serde_json::from_slice(bytes).map_err(|_| DecisionError::Invalid)?;
    // 去除重复键后规范化的结果也不等于原始字节，因此重复键无一可通过。
    if canonical(&value)? != bytes {
        return Err(DecisionError::Integrity);
    }
    let header = Header::deserialize(&value).map_err(|_| DecisionError::Invalid)?;
    header.validate(project_id)?;
    let envelope = if header.known() {
        Some(DecisionEnvelope::deserialize(&value).map_err(|_| DecisionError::Invalid)?)
    } else {
        None
    };
    let signature = BASE64_STANDARD
        .decode(&header.signature)
        .ok()
        .filter(|bytes| BASE64_STANDARD.encode(bytes) == header.signature)
        .and_then(|bytes| <[u8; 64]>::try_from(bytes).ok())
        .ok_or(DecisionError::Signature)?;
    let key = public_key(&header.client_id).ok_or(DecisionError::Signature)?;
    if !verify_signature(&key, &signing_body(&mut value)?, &signature) {
        return Err(DecisionError::Signature);
    }
    let known = envelope
        .map(|e| {
            validate_envelope(&e)?;
            Ok::<_, DecisionError>(VerifiedDecision(e))
        })
        .transpose()?;
    Ok((header, known))
}

/// 读取并校验 M1 的本项目日志。已验签的未知修订原样留库，不进入投影；验签/完整性失败不返回半个决定集。
/// 授权公钥的查找由调用方提供；M1 只有本机客户端，M4 接入接收授权与分叉处置。
pub(in crate::modules) fn load(
    view: &Query<'_>,
    project_id: &str,
    mut public_key: impl FnMut(&str) -> Option<[u8; 32]>,
) -> Result<Vec<VerifiedDecision>, DecisionError> {
    if !is_uuid_v7(project_id) {
        return Err(DecisionError::Scope);
    }
    let mut decisions = Vec::new();
    let mut failure = None;
    let mut previous = None::<(String, u64)>;
    let mut n = 0;
    let mut bytes = 0;
    // 按客户端的序号读取并验证完整本机序列；未知版本照样占序号。CASE 防止越限的 BLOB 被复制到内存。
    view.for_each(
        "SELECT id, project_id, client_id, seq, hlc, envelope_version, ontology_version, ontology_revision, source, kind, \
         CASE WHEN length(envelope_jcs) <= ?1 THEN envelope_jcs ELSE x'' END \
         FROM ers_decision ORDER BY client_id, seq",
        &[(MAX_ENVELOPE_BYTES as i64).into()],
        |row| {
            n += 1;
            let raw = row.get_blob(10)?;
            bytes += raw.len();
            let full = |quota, used, adds, most| {
                Err(DecisionError::Full(ProjectFull { quota, used, adds, most }))
            };
            let result = if raw.is_empty() {
                Err(DecisionError::Budget)
            } else if n > MAX_DECISIONS {
                full(ProjectQuota::Decisions, n - 1, 1, MAX_DECISIONS)
            } else if bytes > MAX_REPLAY_BYTES {
                full(ProjectQuota::Bytes, bytes - raw.len(), raw.len(), MAX_REPLAY_BYTES)
            } else {
                read_signed(&raw, project_id, &mut public_key)
            };
            let (header, known) = match result {
                Ok(record) => record,
                Err(error) => { failure = Some(error); return Ok(false); }
            };
            let next_seq = previous.as_ref().filter(|(client, _)| *client == header.client_id)
                .map_or(1, |(_, seq)| seq + 1);
            if next_seq != header.seq || !matches_header(row, &header, known.as_ref())? {
                failure = Some(DecisionError::Integrity);
                return Ok(false);
            }
            previous = Some((header.client_id, header.seq));
            if let Some(decision) = known {
                decisions.push(decision);
            }
            Ok(true)
        },
    )?;
    failure.map_or(Ok(decisions), Err)
}

fn matches_header(
    row: &Row<'_>,
    h: &Header,
    known: Option<&VerifiedDecision>,
) -> Result<bool, SqlError> {
    let kind = row.get_text(9)?;
    Ok(row.get_text(0)? == h.id
        && row.get_text(1)? == h.project_id
        && row.get_text(2)? == h.client_id
        && u64::try_from(row.get_i64(3)?).ok() == Some(h.seq)
        && Hlc::unpack(row.get_i64(4)?).ok() == Some(h.hlc)
        && row.get_i64(5)? == i64::from(h.schema_version)
        && row.get_i64(6)? == i64::from(h.ontology_version)
        && row.get_i64(7)? == i64::from(h.ontology_revision)
        && row.get_text(8)? == h.source
        && known.is_none_or(|e| payload_kind(&e.0.payload) == kind))
}

fn insert(tx: &mut Tx<'_>, decision: &VerifiedDecision, raw: &[u8]) -> Result<(), DecisionError> {
    let e = &decision.0;
    if tx.project_id() != Some(e.project_id.as_str()) {
        return Err(DecisionError::Scope);
    }
    let seq = i64::try_from(e.seq).map_err(|_| DecisionError::Invalid)?;
    let clashes = tx.query_all(
        "SELECT id, envelope_jcs = ?4 FROM ers_decision WHERE id = ?1 OR (client_id = ?2 AND seq = ?3)",
        &[(&e.id).into(), (&e.client_id).into(), seq.into(), raw.into()],
        |r| Ok((r.get_text(0)?, r.get_i64(1)? != 0)),
    )?;
    if !clashes.is_empty() {
        return if clashes.len() == 1 && clashes[0].0 == e.id && clashes[0].1 {
            Ok(())
        } else {
            // M1 不接收外来决定；若发现碰撞，整事务失败。同步不能用这个冲突返回替代 D151 的分叉隔离。
            Err(DecisionError::Integrity)
        };
    }
    let source = enum_text(&e.source).ok_or(DecisionError::Invalid)?;
    let (entity, relation, mention, document) = targets(&e.payload);
    tx.execute(
        "INSERT INTO ers_decision (id, project_id, client_id, seq, hlc, envelope_version, ontology_version, \
         ontology_revision, source, kind, envelope_jcs, target_entity_id, target_relation_id, target_mention_id, target_document_id) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
        &[(&e.id).into(), (&e.project_id).into(), (&e.client_id).into(), seq.into(),
          e.hlc.pack().map_err(|_| DecisionError::Invalid)?.into(), e.schema_version.into(),
          e.ontology_version.into(), e.ontology_revision.into(), (&source).into(),
          payload_kind(&e.payload).into(), raw.into(), entity.into(), relation.into(), mention.into(), document.into()],
    )?;
    Ok(())
}

fn payload_kind(payload: &DecisionPayload) -> &'static str {
    match payload {
        DecisionPayload::CreateSoft { .. } => "create_soft",
        DecisionPayload::Merge { .. } => "merge",
        DecisionPayload::Split { .. } => "split",
        DecisionPayload::CannotLink { .. } => "cannot_link",
        DecisionPayload::Confirm { .. } => "confirm",
        DecisionPayload::Reject { .. } => "reject",
        DecisionPayload::AliasAdd { .. } => "alias_add",
        DecisionPayload::AliasRemove { .. } => "alias_remove",
        DecisionPayload::SelectCandidate { .. } => "select_candidate",
        DecisionPayload::ClearCandidateSelection { .. } => "clear_candidate_selection",
    }
}

fn targets(payload: &DecisionPayload) -> (Option<&str>, Option<&str>, Option<&str>, Option<&str>) {
    let (entity, relation, evidence) = match payload {
        DecisionPayload::CreateSoft { entity } => (
            Some(entity.id.as_str()),
            None,
            entity.supports.first().map(|s| &s.evidence),
        ),
        DecisionPayload::Split { new_entity, .. } => (Some(new_entity.id.as_str()), None, None),
        DecisionPayload::Merge { left, .. } => (left.first().map(|e| e.id.as_str()), None, None),
        DecisionPayload::CannotLink { left, .. } => (Some(left.id.as_str()), None, None),
        DecisionPayload::Confirm { target } | DecisionPayload::Reject { target } => match target {
            DecisionTarget::Entity { members } => {
                (members.first().map(|e| e.id.as_str()), None, None)
            }
            DecisionTarget::Relation { relation_id } => (None, Some(relation_id.as_str()), None),
        },
        DecisionPayload::AliasAdd { owner, basis, .. }
        | DecisionPayload::AliasRemove { owner, basis, .. } => (
            Some(owner.id.as_str()),
            None,
            match basis {
                DecisionAliasBasis::Name { evidence, .. } => Some(evidence),
                _ => None,
            },
        ),
        DecisionPayload::SelectCandidate { interpretation, .. } => {
            (None, None, Some(&interpretation.evidence))
        }
        DecisionPayload::ClearCandidateSelection { .. } => (None, None, None),
    };
    (
        entity,
        relation,
        evidence.map(|e| e.mention_id.as_str()),
        evidence.map(|e| e.document_id.as_str()).or(match payload {
            DecisionPayload::ClearCandidateSelection { key, .. } => Some(key.document_id.as_str()),
            _ => None,
        }),
    )
}

fn safe_seq(seq: u64) -> bool {
    (1..=MAX_SAFE_INTEGER).contains(&seq)
}

fn require(ok: bool) -> Result<(), DecisionError> {
    if ok {
        Ok(())
    } else {
        Err(DecisionError::Invalid)
    }
}

fn validate_envelope(e: &DecisionEnvelope) -> Result<(), DecisionError> {
    require(
        e.schema_version == DECISION_ENVELOPE_VERSION
            && e.ontology_version == ONTOLOGY_VERSION
            && e.ontology_revision == ONTOLOGY_REVISION
            && is_uuid_v7(&e.project_id)
            && is_uuid_v7(&e.id)
            && is_uuid_v7(&e.client_id)
            && e.hlc.validate().is_ok()
            && safe_seq(e.seq),
    )?;
    validate_payload(e.source, &e.payload)
}

pub(super) fn validate_evidence(e: &DecisionEvidenceRef) -> Result<(), DecisionError> {
    // 首次导入排解析代 0；是否对应有效证据由权威定位与发布证明验证。
    require(
        full_id(&e.mention_id, "men_")
            && full_id(&e.document_id, "doc_")
            && e.revision.hlc.validate().is_ok()
            && is_uuid_v7(&e.revision.client_id),
    )
}

fn token(s: &str) -> bool {
    s.len() == 64
        && s.as_bytes()
            .iter()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(b))
}

fn validate_role(role: &DecisionSupportRole) -> Result<(), DecisionError> {
    require(match role {
        DecisionSupportRole::Direct {} | DecisionSupportRole::Anchor {} => true,
        DecisionSupportRole::Verified { token: value } => token(value),
    })
}

pub(super) fn validate_identity(i: &DecisionIdentity) -> Result<(), DecisionError> {
    require(full_id(&i.id, "ent_"))?;
    let uuid_v7 = || {
        uuid::Uuid::try_parse(&i.id[4..])
            .is_ok_and(|id| id.get_version_num() == 7 && id.get_variant() == uuid::Variant::RFC4122)
    };
    let has_version = i.canon_v.is_some_and(|v| v > 0);
    require(match i.identity_kind {
        EntityIdentityKind::Deterministic => {
            has_version && i.entity_type.id_scheme() == IdScheme::Deterministic
        }
        EntityIdentityKind::AnchoredSoft => has_version && i.entity_type.anchorable(),
        EntityIdentityKind::ManualSoft => {
            i.canon_v.is_none() && uuid_v7() && i.entity_type.id_scheme() == IdScheme::Random
        }
        EntityIdentityKind::ManualPartition => i.canon_v.is_none() && uuid_v7(),
        EntityIdentityKind::RecordScoped => {
            i.canon_v.is_none()
                && matches!(i.entity_type, EntityType::Host | EntityType::Person)
                && i.supports
                    .iter()
                    .all(|s| matches!(s.role, DecisionSupportRole::Direct {}))
        }
    })?;
    for s in &i.supports {
        validate_role(&s.role)?;
        validate_evidence(&s.evidence)?;
    }
    Ok(())
}

fn identities(members: &[DecisionIdentity]) -> Result<(), DecisionError> {
    require(!members.is_empty())?;
    let ty = members[0].entity_type;
    let mut ids = std::collections::BTreeSet::new();
    for i in members {
        validate_identity(i)?;
        require(i.entity_type == ty && ids.insert(&i.id))?;
    }
    Ok(())
}

fn selection_key(k: &CandidateSelectionKey) -> Result<(), DecisionError> {
    require(
        full_id(&k.document_id, "doc_")
            && full_id(&k.block_id, "blk_")
            && k.span.start < k.span.end
            && match &k.slot {
                CandidateSelectionSlot::Default {} => true,
                CandidateSelectionSlot::Verified { token: value } => token(value),
            },
    )
}

fn candidate_parts(
    parts: &[DecisionEvidencePart],
    basis: &CandidateIdentityBasis,
    binding: Option<&str>,
) -> Result<(), DecisionError> {
    require(parts.len() <= MAX_PARTS)?;
    for p in parts {
        require(full_id(&p.block_id, "blk_") && p.span.start < p.span.end)?;
    }
    require(
        binding.is_none_or(token)
            && match basis {
                CandidateIdentityBasis::Deterministic { entity_id }
                | CandidateIdentityBasis::Anchored { entity_id } => full_id(entity_id, "ent_"),
                CandidateIdentityBasis::Unanchored {} => true,
            },
    )
}

fn candidate(k: &CandidateSelectionKey, i: &CandidateInterpretation) -> Result<(), DecisionError> {
    selection_key(k)?;
    validate_role(&i.role)?;
    validate_evidence(&i.evidence)?;
    candidate_parts(&i.parts, &i.identity, i.binding_token.as_deref())?;
    require(k.document_id == i.evidence.document_id && i.parents.len() <= MAX_DEPENDENCY_DEPTH)?;
    for p in &i.parents {
        selection_key(&p.key)?;
        validate_role(&p.role)?;
        candidate_parts(&p.parts, &p.identity, p.binding_token.as_deref())?;
        require(p.key.document_id == k.document_id)?;
    }
    Ok(())
}

fn validate_payload(source: Source, p: &DecisionPayload) -> Result<(), DecisionError> {
    match p {
        DecisionPayload::CreateSoft { entity } => {
            validate_identity(entity)?;
            require(
                matches!(source, Source::Human | Source::Model)
                    && entity.identity_kind == EntityIdentityKind::ManualSoft
                    && !entity.supports.is_empty(),
            )
        }
        DecisionPayload::Merge { left, right } => {
            identities(left)?;
            identities(right)?;
            let ids: std::collections::BTreeSet<_> = left.iter().map(|i| &i.id).collect();
            require(
                left[0].entity_type == right[0].entity_type
                    && right.iter().all(|i| !ids.contains(&i.id)),
            )
        }
        DecisionPayload::Split {
            original,
            separated_from,
            new_entity,
            moves,
        } => {
            identities(original)?;
            if !separated_from.is_empty() {
                identities(separated_from)?;
            }
            validate_identity(new_entity)?;
            let ids: std::collections::BTreeSet<_> = original.iter().map(|i| &i.id).collect();
            require(
                source == Source::Human
                    && new_entity.identity_kind == EntityIdentityKind::ManualPartition
                    && !ids.contains(&new_entity.id)
                    && new_entity.entity_type == original[0].entity_type
                    && !moves.is_empty()
                    && separated_from.iter().all(|i| {
                        i.entity_type == new_entity.entity_type
                            && i.id != new_entity.id
                            && !ids.contains(&i.id)
                    }),
            )?;
            for m in moves {
                validate_evidence(&m.evidence)?;
                validate_role(&m.role)?;
                require(
                    ids.contains(&m.from_entity_id)
                        && full_id(&m.basis_entity_id, "ent_")
                        && m.previous_operation_id.as_deref().is_none_or(is_uuid_v7)
                        && (m.previous_operation_id.is_some()
                            || m.basis_entity_id == m.from_entity_id),
                )?;
            }
            Ok(())
        }
        DecisionPayload::CannotLink { left, right } => {
            validate_identity(left)?;
            validate_identity(right)?;
            require(left.id != right.id && left.entity_type == right.entity_type)
        }
        DecisionPayload::Confirm { target } | DecisionPayload::Reject { target } => match target {
            DecisionTarget::Entity { members } => identities(members),
            DecisionTarget::Relation { relation_id } => require(full_id(relation_id, "rel_")),
        },
        DecisionPayload::AliasAdd {
            owner,
            alias_id,
            basis,
        }
        | DecisionPayload::AliasRemove {
            owner,
            alias_id,
            basis,
        } => {
            validate_identity(owner)?;
            require(full_id(alias_id, "als_"))?;
            match basis {
                DecisionAliasBasis::Name {
                    evidence,
                    provenance_id,
                } => {
                    validate_evidence(evidence)?;
                    require(
                        !owner.entity_type.is_secret()
                            && provenance_id
                                .as_deref()
                                .is_none_or(|id| full_id(id, "prv_")),
                    )
                }
                DecisionAliasBasis::LegacyId { legacy } => {
                    validate_identity(legacy)?;
                    require(owner.id != legacy.id && owner.entity_type == legacy.entity_type)
                }
            }
        }
        DecisionPayload::SelectCandidate {
            key,
            interpretation,
        } => {
            require(source == Source::Human)?;
            candidate(key, interpretation)
        }
        DecisionPayload::ClearCandidateSelection { key, selection_id } => {
            require(source == Source::Human && is_uuid_v7(selection_id))?;
            selection_key(key)
        }
    }
}

#[cfg(test)]
#[path = "decision_tests.rs"]
mod tests;
