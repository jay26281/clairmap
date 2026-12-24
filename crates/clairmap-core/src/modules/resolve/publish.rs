//! 有界的实体派生写入；身份和支持事实先算出，再在同一审计事务替换一个文档的投影。

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::common::Hlc;
use clairmap_contracts::entity::{
    DecisionEvidenceRef, DecisionIdentity, DecisionIdentitySupport, DecisionRevision,
    DecisionSupportRole, EntityIdentityKind,
};
use clairmap_contracts::ontology::{
    CANON_VERSION, EntityType, IdScheme, OntologyPhase, Source, Status,
};
use clairmap_rules::engine::support;

use super::read::{full_id, valid_role};
use super::replay::{Replay, SupportSlot};
use crate::infra::db::{Query, Row, SqlError, Tx, enum_text, hex_lower, parse_enum};
use crate::infra::ids::HmacIds;
use crate::modules::extract::{self, GraphMention};

const MAX_DOCUMENT_MENTIONS: usize = extract::MAX_MENTIONS as usize;
const MAX_AFFECTED: usize = 40_000;
/// 本资料自己的支持与人工决定的见证。别的资料里同一个值有多少处不计在内：
/// 那是全项目的数，计进来会让一份很小的资料因为别人而发布不了。
const MAX_WORK_SUPPORTS: usize = 160_000;
const BASIS_PAGE: u32 = 4096;
const DIRECT: &str = "direct";
const ANCHOR: &str = "anchor";

pub(crate) struct DocProjectionInput<'a> {
    pub(crate) document_id: &'a str,
    pub(crate) generation: u32,
    pub(crate) ids: &'a HmacIds,
    pub(crate) mentions: &'a [GraphMention],
    /// 同一完整解析/抽取版本，经仲裁胜出的代表提及。
    pub(crate) winners: &'a [String],
    /// 没有已验证的产品结构输入时传空；不从同名、邻接或普通 AppID 的外形推断。
    pub(crate) anchors: &'a [VerifiedAnchor<'a>],
    pub(crate) replay: Option<&'a Replay>,
}

/// 上游从同一明确结构验证过的产品名称与其自有标识，不接收第三方标识或签名证书。
pub(crate) struct VerifiedAnchor<'a> {
    pub(crate) product_mention: &'a str,
    pub(crate) app_id_mention: &'a str,
}

/// 同一提及可支撑多个角色；边只能使用明确匹配该角色及类型的归属。
pub(crate) struct Assignment {
    pub(crate) mention_id: String,
    pub(crate) basis_id: String,
    pub(crate) entity_type: EntityType,
    /// 无有效端点（例如被明确驳回）时不生成依赖边。
    pub(crate) effective_id: Option<String>,
    pub(crate) role: String,
    pub(crate) anchor_basis_id: Option<String>,
}

#[derive(Default)]
pub(crate) struct EntityDelta {
    pub(crate) assignments: Vec<Assignment>,
    /// 变更的基础/规范实体数（包括支持变更而摘要未变）。
    pub(crate) changed: usize,
}

struct Basis {
    identity: DecisionIdentity,
    normalized: Option<String>,
    anchor_basis_id: Option<String>,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    basis: String,
    mention: String,
    role: String,
}

#[derive(Default)]
struct Plan<'a> {
    bases: BTreeMap<String, Basis>,
    supports: BTreeMap<Key, &'a GraphMention>,
}

const BUDGET_EXCEEDED: &str = "实体投影超过预算";

fn budget() -> SqlError {
    SqlError::invalid_input(BUDGET_EXCEEDED)
}

pub(crate) fn projection_budget_exceeded(error: &SqlError) -> bool {
    *error == budget()
}

fn code<T: serde::Serialize>(value: &T) -> Result<String, SqlError> {
    enum_text(value).ok_or_else(|| SqlError::row_shape(0))
}

fn seed(id: String, ty: EntityType, kind: EntityIdentityKind, canon_v: Option<u32>) -> Basis {
    Basis {
        identity: DecisionIdentity {
            id,
            entity_type: ty,
            identity_kind: kind,
            canon_v,
            supports: Vec::new(),
        },
        normalized: None,
        anchor_basis_id: None,
    }
}

fn eligible(fact: &GraphMention) -> bool {
    !fact.retired
        && !fact.partial
        && !fact.unbound
        && fact.entity_type.phase() == OntologyPhase::M1
        && (0.0..=1.0).contains(&fact.confidence)
        && !support::read(&fact.attributes)
            .is_some_and(|h| h.unsupported || h.low_entropy || h.ambiguous)
        && !fact
            .attributes
            .iter()
            .any(|a| a.name == "canon_pending" && a.value == "worker")
}

fn independent(fact: &GraphMention) -> bool {
    fact.parent_id.is_none()
        && !fact
            .attributes
            .iter()
            .any(|a| matches!(a.name.as_str(), "bind_group" | "bind_role" | "nested_rel"))
}

type Primary<'a> = (&'a str, u32, u32, EntityType);
type OverlapKey<'a> = (Primary<'a>, Option<u32>, &'a str);

fn primary(fact: &GraphMention) -> Primary<'_> {
    (
        &fact.block_id,
        fact.span.start,
        fact.span.end,
        fact.entity_type,
    )
}

fn overlap_key(fact: &GraphMention) -> Option<OverlapKey<'_>> {
    slot_key(fact).filter(|_| eligible(fact))
}

/// 提及所在的格，不看它此刻是否有效：退役、复活、改分都不挪动位置。
fn slot_key(fact: &GraphMention) -> Option<OverlapKey<'_>> {
    // D116 当前只发布单区间；复合规则证据与单区间模型证据不是同一解释。
    if !matches!(fact.source, Source::Rule | Source::Model)
        || !fact.parts.is_empty()
        || !independent(fact)
    {
        return None;
    }
    let (version, value) = match fact.entity_type.id_scheme() {
        IdScheme::Deterministic => (Some(fact.canon_v?), fact.normalized.as_deref()?),
        IdScheme::Random => (None, fact.raw.as_str()),
    };
    Some((primary(fact), version, value))
}

fn other_source(fact: &GraphMention, peer: &GraphMention) -> bool {
    matches!(
        (fact.source, peer.source),
        (Source::Rule, Source::Model) | (Source::Model, Source::Rule)
    )
}

fn reference(fact: &GraphMention, generation: u32) -> Result<DecisionEvidenceRef, SqlError> {
    Ok(DecisionEvidenceRef {
        mention_id: fact.id.clone(),
        document_id: fact.document_id.clone(),
        generation,
        revision: DecisionRevision {
            hlc: Hlc::unpack(fact.revision).map_err(|_| SqlError::row_shape(0))?,
            client_id: fact.revision_by.clone(),
        },
    })
}

fn role_code(role: &DecisionSupportRole) -> &str {
    match role {
        DecisionSupportRole::Direct {} => DIRECT,
        DecisionSupportRole::Anchor {} => ANCHOR,
        DecisionSupportRole::Verified { token } => token,
    }
}

fn add<'a>(
    plan: &mut Plan<'a>,
    basis: Basis,
    role: &DecisionSupportRole,
    generation: u32,
    facts: impl IntoIterator<Item = &'a GraphMention>,
) -> Result<(), SqlError> {
    let id = basis.identity.id.clone();
    let expected = (
        basis.identity.entity_type,
        basis.identity.identity_kind,
        basis.identity.canon_v,
    );
    let b = plan.bases.entry(id.clone()).or_insert(basis);
    if (
        b.identity.entity_type,
        b.identity.identity_kind,
        b.identity.canon_v,
    ) != expected
    {
        return Err(SqlError::row_shape(0));
    }
    for fact in facts {
        let key = Key {
            basis: id.clone(),
            mention: fact.id.clone(),
            role: role_code(role).into(),
        };
        if let std::collections::btree_map::Entry::Vacant(slot) = plan.supports.entry(key) {
            slot.insert(fact);
            b.identity.supports.push(DecisionIdentitySupport {
                role: role.clone(),
                evidence: reference(fact, generation)?,
            });
        }
    }
    if plan.supports.len() > MAX_AFFECTED {
        return Err(budget());
    }
    Ok(())
}

/// 签名决定里冻结的证据与当前提及是否同一份载荷。
///
/// 提及 ID 已含块、区间、附加区间、类型与抽取器，原文写入后不改，所以改分、改属性或同内容复活
/// 只换修订戳，不换证据。修订相同而客户端不同的认不出先后，不算；尚未到达本机的修订也不算。
/// 解析代次不在这里比：调用方各有自己的当前代次。
pub(super) fn same_payload(evidence: &DecisionEvidenceRef, fact: &GraphMention) -> bool {
    evidence.mention_id == fact.id
        && evidence.document_id == fact.document_id
        && !fact.retired
        && evidence.revision.hlc.pack().is_ok_and(|frozen| {
            fact.created_hlc <= frozen
                && (frozen < fact.revision
                    || (frozen == fact.revision && evidence.revision.client_id == fact.revision_by))
        })
}

fn matching_registration<'a>(
    replay: &'a Replay,
    fact: &GraphMention,
    generation: u32,
) -> Result<Option<(&'a str, &'a DecisionIdentity)>, SqlError> {
    let Some(found) = replay.registrations.get(&(fact.id.clone(), DIRECT.into())) else {
        return Ok(None);
    };
    let witness = replay
        .identities
        .get(&found.entity_id)
        .ok_or_else(|| SqlError::row_shape(0))?;
    Ok((witness.identity_kind == EntityIdentityKind::ManualSoft
        && witness.entity_type == fact.entity_type
        && witness.supports.iter().any(|s| {
            s.evidence.generation == generation
                && same_payload(&s.evidence, fact)
                && role_code(&s.role) == DIRECT
        }))
    .then_some((found.operation_id.as_str(), witness)))
}

/// 为表格、表单、配置里明示的主机名字段与人名字段分配记录范围身份（ontology.md 第 3 节）。
/// 身份只按提及取，不据地址或同名合并成全局主机或同一个人。
/// - 主机：记录里唯一的主机名字段（只有主机名一列的清单、带地址或账号的行都算）；
/// - 人员：记录里唯一的姓名字段，且同一记录有唯一的手机号、邮箱、证件号或银行卡（关系要用）。
fn record_births<'a>(
    facts: impl Iterator<Item = &'a GraphMention>,
) -> BTreeMap<&'a str, (&'static str, EntityType)> {
    #[derive(Default)]
    struct Seen<'a> {
        hosts: Vec<&'a str>,
        persons: Vec<&'a str>,
        owned: BTreeMap<&'static str, usize>,
    }
    let mut records = BTreeMap::<_, Seen<'a>>::new();
    for fact in facts.filter(|m| eligible(m) && !m.example) {
        let Some((group, role)) = fact.record_role() else {
            continue;
        };
        let seen = records.entry(group).or_default();
        match (role, fact.entity_type) {
            ("host", EntityType::Host) => seen.hosts.push(fact.id.as_str()),
            ("person", EntityType::Person) => seen.persons.push(fact.id.as_str()),
            ("phone", EntityType::Phone) => *seen.owned.entry("phone").or_default() += 1,
            ("email", EntityType::Email) => *seen.owned.entry("email").or_default() += 1,
            ("id_card", EntityType::IdCard) => *seen.owned.entry("id_card").or_default() += 1,
            ("bank_card", EntityType::BankCard) => {
                *seen.owned.entry("bank_card").or_default() += 1;
            }
            _ => {}
        }
    }
    let mut births = BTreeMap::new();
    for seen in records.into_values() {
        if let [host] = seen.hosts.as_slice() {
            births.insert(*host, ("record-host", EntityType::Host));
        }
        if let [person] = seen.persons.as_slice()
            && seen.owned.values().any(|count| *count == 1)
        {
            births.insert(*person, ("record-person", EntityType::Person));
        }
    }
    births
}

fn plan<'a>(input: &DocProjectionInput<'a>, include_manual: bool) -> Result<Plan<'a>, SqlError> {
    if input.mentions.len() > MAX_DOCUMENT_MENTIONS
        || input.winners.len() > MAX_DOCUMENT_MENTIONS
        || input.anchors.len() > MAX_DOCUMENT_MENTIONS
    {
        return Err(budget());
    }
    if !full_id(input.document_id, "doc_") {
        return Err(SqlError::row_shape(0));
    }
    let winners: BTreeSet<_> = input.winners.iter().map(String::as_str).collect();
    let mut by_id = BTreeMap::new();
    let mut by_location = BTreeMap::<_, Vec<_>>::new();
    for fact in input.mentions {
        if fact.document_id != input.document_id
            || !full_id(&fact.id, "men_")
            || by_id.insert(fact.id.as_str(), fact).is_some()
        {
            return Err(SqlError::row_shape(0));
        }
        if let Some(key) = overlap_key(fact) {
            by_location.entry(key).or_default().push(fact);
        }
    }
    let mut plan = Plan::default();
    let mut births = record_births(winners.iter().filter_map(|id| by_id.get(id).copied()));
    // 段落、配置片段里写出的唯一主机名（同块还有账号或地址）也按提及建记录范围身份，作邻近关系的落点。
    for host in extract::near_hosts(winners.iter().filter_map(|id| by_id.get(id).copied())) {
        births
            .entry(host)
            .or_insert(("record-host", EntityType::Host));
    }
    let peers = |fact: &GraphMention| {
        overlap_key(fact)
            .and_then(|key| by_location.get(&key))
            .into_iter()
            .flatten()
            .copied()
            .filter(|other| other_source(fact, other))
            .collect::<Vec<_>>()
    };
    for &mention in &winners {
        let fact = *by_id.get(mention).ok_or_else(|| SqlError::row_shape(0))?;
        if !eligible(fact) {
            continue;
        }
        let mut group = peers(fact);
        group.push(fact);
        group.sort_unstable_by_key(|f| f.id.as_str());
        match fact.entity_type.id_scheme() {
            IdScheme::Deterministic => {
                let Some((version, normalized)) = fact
                    .canon_v
                    .zip(fact.normalized.as_deref())
                    .filter(|(v, n)| *v > 0 && !n.is_empty() && !n.contains('\0'))
                else {
                    continue;
                };
                let id = input
                    .ids
                    .entity_id(fact.entity_type, version, normalized)
                    .map_err(|_| SqlError::row_shape(0))?;
                let mut basis = seed(
                    id,
                    fact.entity_type,
                    EntityIdentityKind::Deterministic,
                    Some(version),
                );
                basis.normalized = Some(normalized.to_string());
                add(
                    &mut plan,
                    basis,
                    &DecisionSupportRole::Direct {},
                    input.generation,
                    group,
                )?;
            }
            IdScheme::Random => {
                // 同一格先后登记过两个人时，以后登记的为准：操作编号按时间递增。
                // 不看哪条提及胜出，否则先登记的会随提及复活顶掉后登记的。
                let mut registered: Option<(&str, &DecisionIdentity)> = None;
                if include_manual && let Some(replay) = input.replay {
                    for support in &group {
                        // 不把在两个提及上独立登记的 UUID 自动合并。
                        if let Some(found) =
                            matching_registration(replay, support, input.generation)?
                            && registered.is_none_or(|(operation, _)| found.0 > operation)
                        {
                            registered = Some(found);
                        }
                    }
                }
                let basis = if let Some((_, identity)) = registered {
                    Some(seed(
                        identity.id.clone(),
                        identity.entity_type,
                        identity.identity_kind,
                        None,
                    ))
                } else if let Some(&(label, entity_type)) = births
                    .get(fact.id.as_str())
                    .filter(|(_, ty)| *ty == fact.entity_type)
                {
                    let digest = input
                        .ids
                        .labelled(label, &[fact.id.as_bytes()])
                        .map_err(|_| SqlError::row_shape(0))?;
                    Some(seed(
                        format!("ent_{}", hex_lower(&digest[..16])),
                        entity_type,
                        EntityIdentityKind::RecordScoped,
                        None,
                    ))
                } else {
                    None
                };
                if let Some(basis) = basis {
                    add(
                        &mut plan,
                        basis,
                        &DecisionSupportRole::Direct {},
                        input.generation,
                        group,
                    )?;
                }
            }
        }
    }
    let mut bindings = BTreeMap::<_, (bool, BTreeMap<&str, (u32, &str, &GraphMention)>)>::new();
    for anchor in input.anchors {
        if !winners.contains(anchor.product_mention) || !winners.contains(anchor.app_id_mention) {
            continue;
        }
        let product = by_id[anchor.product_mention];
        let app_id = by_id[anchor.app_id_mention];
        if !matches!(
            product.entity_type,
            EntityType::MobileApp | EntityType::MiniProgram | EntityType::OfficialAccount
        ) || app_id.entity_type != EntityType::AppId
            || product.source != Source::Rule
            || app_id.source != Source::Rule
            || !eligible(product)
            || !eligible(app_id)
        {
            continue;
        }
        let Some((version, value)) = app_id
            .canon_v
            .zip(app_id.normalized.as_deref())
            .filter(|(v, n)| *v > 0 && !n.is_empty() && !n.contains('\0'))
        else {
            continue;
        };
        let (ambiguous, matches) = bindings.entry(anchor.product_mention).or_default();
        *ambiguous |= matches
            .values()
            .next()
            .is_some_and(|(v, n, _)| (*v, *n) != (version, value));
        if !*ambiguous {
            matches.insert(anchor.app_id_mention, (version, value, app_id));
        }
    }
    // 没有独立的已验证角色时，同一名称关联了不同标识属于歧义，不复用一个槽支撑互斥身份。
    for (product_id, (ambiguous, matches)) in bindings {
        if ambiguous {
            continue;
        }
        let product = by_id[product_id];
        let Some(&(version, value, _)) = matches.values().next() else {
            continue;
        };
        let id = input
            .ids
            .anchored_soft_id(product.entity_type, version, value)
            .map_err(|_| SqlError::row_shape(0))?;
        let anchor_id = input
            .ids
            .entity_id(EntityType::AppId, version, value)
            .map_err(|_| SqlError::row_shape(0))?;
        let mut basis = seed(
            id.clone(),
            product.entity_type,
            EntityIdentityKind::AnchoredSoft,
            Some(version),
        );
        basis.anchor_basis_id = Some(anchor_id);
        let mut group = peers(product);
        group.push(product);
        add(
            &mut plan,
            basis,
            &DecisionSupportRole::Direct {},
            input.generation,
            group,
        )?;
        add(
            &mut plan,
            seed(
                id,
                product.entity_type,
                EntityIdentityKind::AnchoredSoft,
                Some(version),
            ),
            &DecisionSupportRole::Anchor {},
            input.generation,
            matches.values().map(|(_, _, app_id)| *app_id),
        )?;
    }
    for basis in plan.bases.values_mut() {
        basis.identity.supports.sort_unstable_by(|a, b| {
            (&a.evidence.mention_id, role_code(&a.role))
                .cmp(&(&b.evidence.mention_id, role_code(&b.role)))
        });
    }
    Ok(plan)
}

/// 给重放的当前身份来自本次有证获胜解释，而非派生表或上次重放结果。
pub(crate) fn current_identities(
    input: &DocProjectionInput<'_>,
) -> Result<Vec<DecisionIdentity>, SqlError> {
    Ok(plan(input, false)?
        .bases
        .into_values()
        .map(|b| b.identity)
        .collect())
}

#[derive(Default)]
struct Work {
    ids: BTreeSet<String>,
    changed: BTreeSet<String>,
    supports: usize,
}

impl Work {
    fn touch(&mut self, id: &str, changed: bool) -> Result<(), SqlError> {
        self.ids.insert(id.to_string());
        if changed {
            self.changed.insert(id.to_string());
        }
        if self.ids.len() > MAX_AFFECTED {
            return Err(budget());
        }
        Ok(())
    }

    fn charge(&mut self, count: usize) -> Result<(), SqlError> {
        self.supports += count;
        if self.supports > MAX_WORK_SUPPORTS {
            return Err(budget());
        }
        Ok(())
    }

    fn assignments(self, assignments: Vec<Assignment>) -> EntityDelta {
        EntityDelta {
            assignments,
            changed: self.changed.len(),
        }
    }
}

fn ensure_basis(tx: &mut Tx<'_>, basis: &Basis, work: &mut Work) -> Result<(), SqlError> {
    let id = &basis.identity.id;
    let ty = code(&basis.identity.entity_type)?;
    let kind = code(&basis.identity.identity_kind)?;
    let version = basis.identity.canon_v.map(i64::from);
    let by = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    let changed = tx.execute(
        "INSERT INTO ers_entity(id,entity_type,identity_kind,canon_v,normalized,canonical_id,label,state,confidence,\
         sources_json,anchor_entity_id,created_by,created_hlc,deleted) \
         VALUES (?1,?2,?3,?4,?5,?1,?6,'candidate',0,?7,?8,?9,?10,1) \
         ON CONFLICT(id) DO UPDATE SET normalized=coalesce(excluded.normalized,normalized), \
         anchor_entity_id=coalesce(excluded.anchor_entity_id,anchor_entity_id),updated_by=excluded.created_by,updated_hlc=excluded.created_hlc \
         WHERE (normalized IS NULL AND excluded.normalized IS NOT NULL) \
         OR (anchor_entity_id IS NULL AND excluded.anchor_entity_id IS NOT NULL)",
        &[id.into(), ty.as_str().into(), kind.as_str().into(), version.into(), basis.normalized.as_deref().into(),
            basis.identity.entity_type.name_zh().into(), r#"["rule"]"#.into(), basis.anchor_basis_id.as_deref().into(),
            by.as_str().into(), hlc.into()],
    )? != 0;
    let previous = tx.query_opt(
        "SELECT canonical_id FROM ers_entity WHERE id=?1 AND entity_type=?2 AND identity_kind=?3 AND canon_v IS ?4 \
         AND (?5 IS NULL OR normalized=?5) AND (?6 IS NULL OR anchor_entity_id=?6)",
        &[id.into(), ty.as_str().into(), kind.as_str().into(), version.into(), basis.normalized.as_deref().into(), basis.anchor_basis_id.as_deref().into()],
        |r| r.get_text(0),
    )?.ok_or_else(|| SqlError::row_shape(0))?;
    work.touch(&previous, changed)?;
    work.touch(id, changed)
}

struct Stored {
    key: Key,
    document: String,
    generation: u32,
    revision: i64,
    revision_by: Option<String>,
    partition: Option<String>,
    effective: Option<String>,
    source: Source,
    deleted: bool,
}

const STORED: &str = "basis_entity_id,mention_id,support_role,document_id,evidence_generation,payload_revision,\
    payload_revision_by,partition_entity_id,effective_entity_id,source,deleted";

fn stored(r: &Row<'_>) -> Result<Stored, SqlError> {
    Ok(Stored {
        key: Key {
            basis: r.get_text(0)?,
            mention: r.get_text(1)?,
            role: r.get_text(2)?,
        },
        document: r.get_text(3)?,
        generation: u32::try_from(r.get_i64(4)?).map_err(|_| SqlError::row_shape(4))?,
        revision: r.get_i64(5)?,
        revision_by: r.get_opt_text(6)?,
        partition: r.get_opt_text(7)?,
        effective: r.get_opt_text(8)?,
        source: parse_enum(&r.get_text(9)?).ok_or_else(|| SqlError::row_shape(9))?,
        deleted: r.get_i64(10)? != 0,
    })
}

fn by_document(view: &Query<'_>, document: &str) -> Result<Vec<Stored>, SqlError> {
    let rows = view.query_all(
        &format!(
            "SELECT {STORED} FROM ers_entity_mention WHERE document_id=?1 AND deleted=0 LIMIT ?2"
        ),
        &[document.into(), ((MAX_AFFECTED + 1) as i64).into()],
        stored,
    )?;
    if rows.len() > MAX_AFFECTED {
        return Err(budget());
    }
    Ok(rows)
}

/// 一个基础身份名下的下一页支持，按主键接续。常见的值处数没有上限，分页只为不把它们都放进内存；
/// 边读边改分区与有效 ID 不动主键，不会漏行或重读。
fn basis_page(view: &Query<'_>, id: &str, after: Option<&Key>) -> Result<Vec<Stored>, SqlError> {
    let (mention, role) = after.map_or(("", ""), |key| (&key.mention, &key.role));
    view.query_all(
        &format!(
            "SELECT {STORED} FROM ers_entity_mention
             WHERE basis_entity_id=?1 AND (mention_id,support_role)>(?2,?3)
             ORDER BY mention_id,support_role LIMIT ?4"
        ),
        &[id.into(), mention.into(), role.into(), BASIS_PAGE.into()],
        stored,
    )
}

/// 这条提及直接支持该基础身份、且仍在发布的解析代次。
fn published_generation(
    view: &Query<'_>,
    basis: &str,
    mention: &str,
) -> Result<Option<u32>, SqlError> {
    view.query_opt(
        "SELECT evidence_generation FROM ers_entity_mention
         WHERE basis_entity_id=?1 AND mention_id=?2 AND support_role=?3 AND deleted=0",
        &[basis.into(), mention.into(), DIRECT.into()],
        |row| u32::try_from(row.get_i64(0)?).map_err(|_| SqlError::row_shape(0)),
    )
}

fn partition<'a>(replay: &'a Replay, key: &Key) -> Option<&'a str> {
    replay
        .assignments
        .get(&SupportSlot {
            basis_entity_id: key.basis.clone(),
            mention_id: key.mention.clone(),
            role: key.role.clone(),
        })
        .map(|assignment| assignment.entity_id.as_str())
}

fn published_endpoint(tx: &Tx<'_>, id: &str) -> Result<String, SqlError> {
    tx.query_opt(
        "SELECT canonical_id FROM ers_entity WHERE id=?1",
        &[id.into()],
        |r| r.get_text(0),
    )?
    .ok_or_else(|| SqlError::row_shape(0))
}

fn touch_support(
    work: &mut Work,
    key: &Key,
    partition: Option<&str>,
    effective: Option<&str>,
) -> Result<(), SqlError> {
    work.touch(&key.basis, true)?;
    if let Some(p) = partition {
        work.touch(p, true)?;
    }
    if let Some(e) = effective {
        work.touch(e, true)?;
    }
    Ok(())
}

struct SupportWrite<'a> {
    key: &'a Key,
    fact: &'a GraphMention,
    generation: u32,
    revision: i64,
    revision_by: &'a str,
    partition: Option<&'a str>,
    effective: Option<&'a str>,
}

fn put_support(tx: &mut Tx<'_>, row: &SupportWrite<'_>, work: &mut Work) -> Result<(), SqlError> {
    let by = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    let source = code(&row.fact.source)?;
    let is_active = row.effective.is_some();
    let changed = tx.execute(
        "INSERT INTO ers_entity_mention(basis_entity_id,mention_id,support_role,document_id,evidence_generation,\
         payload_revision,payload_revision_by,partition_entity_id,effective_entity_id,source,ingest_hlc,created_by,created_hlc,deleted) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14) \
         ON CONFLICT(basis_entity_id,mention_id,support_role) DO UPDATE SET evidence_generation=excluded.evidence_generation,\
         payload_revision=excluded.payload_revision,payload_revision_by=excluded.payload_revision_by,\
         partition_entity_id=excluded.partition_entity_id,effective_entity_id=excluded.effective_entity_id,source=excluded.source,\
         ingest_hlc=excluded.ingest_hlc,updated_by=excluded.created_by,updated_hlc=excluded.created_hlc,deleted=0 \
         WHERE ?14=0 AND (deleted!=0 OR evidence_generation!=excluded.evidence_generation \
         OR payload_revision!=excluded.payload_revision OR payload_revision_by IS NOT excluded.payload_revision_by \
         OR partition_entity_id IS NOT excluded.partition_entity_id OR effective_entity_id IS NOT excluded.effective_entity_id \
         OR source!=excluded.source OR ingest_hlc IS NOT excluded.ingest_hlc)",
        &[(&row.key.basis).into(), (&row.key.mention).into(), (&row.key.role).into(), (&row.fact.document_id).into(),
            row.generation.into(), row.revision.into(), row.revision_by.into(), row.partition.into(), row.effective.into(),
            source.as_str().into(), row.fact.created_hlc.into(), by.as_str().into(), hlc.into(), (!is_active).into()],
    )?;
    if changed != 0 {
        touch_support(work, row.key, row.partition, row.effective)?;
    }
    Ok(())
}

fn set_location(
    tx: &mut Tx<'_>,
    row: &Stored,
    partition: Option<&str>,
    effective: Option<&str>,
    deleted: bool,
    work: &mut Work,
) -> Result<(), SqlError> {
    if (
        row.partition.as_deref(),
        row.effective.as_deref(),
        row.deleted,
    ) == (partition, effective, deleted)
    {
        return Ok(());
    }
    let by = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    tx.execute("UPDATE ers_entity_mention SET partition_entity_id=?4,effective_entity_id=?5,deleted=?6,updated_by=?7,updated_hlc=?8 \
        WHERE basis_entity_id=?1 AND mention_id=?2 AND support_role=?3",
        &[(&row.key.basis).into(), (&row.key.mention).into(), (&row.key.role).into(), partition.into(), effective.into(),
            deleted.into(), by.as_str().into(), hlc.into()])?;
    touch_support(
        work,
        &row.key,
        row.partition.as_deref(),
        row.effective.as_deref(),
    )?;
    touch_support(work, &row.key, partition, effective)
}

fn ensure_witnesses(tx: &mut Tx<'_>, replay: &Replay, work: &mut Work) -> Result<(), SqlError> {
    if replay.witnessed.len() > MAX_AFFECTED {
        return Err(budget());
    }
    for id in &replay.witnessed {
        let identity = replay
            .identities
            .get(id)
            .ok_or_else(|| SqlError::row_shape(0))?;
        ensure_basis(
            tx,
            &seed(
                id.clone(),
                identity.entity_type,
                identity.identity_kind,
                identity.canon_v,
            ),
            work,
        )?;
        if identity.identity_kind == EntityIdentityKind::ManualPartition {
            continue;
        }
        work.charge(identity.supports.len())?;
        // 同一槽可以有多份签入的修订。只有在本机还没有证据行时选最新见证填历史；不覆盖既存记录。
        let mut latest = BTreeMap::new();
        for s in &identity.supports {
            let k = (s.evidence.mention_id.as_str(), role_code(&s.role));
            let stamp = (
                s.evidence.generation,
                s.evidence.revision.hlc,
                s.evidence.revision.client_id.as_str(),
            );
            if latest.get(&k).is_none_or(|(_, old)| stamp > *old) {
                latest.insert(k, (&s.evidence, stamp));
            }
        }
        for ((mention, role), (evidence, _)) in latest {
            if !valid_role(role) {
                return Err(SqlError::row_shape(0));
            }
            let Some(fact) = extract::graph_mention(&tx.query_view(), mention)? else {
                continue;
            };
            if fact.document_id != evidence.document_id {
                return Err(SqlError::row_shape(0));
            }
            let key = Key {
                basis: id.clone(),
                mention: mention.into(),
                role: role.into(),
            };
            put_support(
                tx,
                &SupportWrite {
                    key: &key,
                    fact: &fact,
                    generation: evidence.generation,
                    revision: evidence
                        .revision
                        .hlc
                        .pack()
                        .map_err(|_| SqlError::row_shape(0))?,
                    revision_by: &evidence.revision.client_id,
                    partition: partition(replay, &key),
                    effective: None,
                },
                work,
            )?;
        }
    }
    Ok(())
}

fn sync_canonicals(tx: &mut Tx<'_>, replay: &Replay, work: &mut Work) -> Result<(), SqlError> {
    work.charge(replay.canonical.len())?;
    let by = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    for (id, canonical) in &replay.canonical {
        let Some(old) = tx.query_opt(
            "SELECT canonical_id FROM ers_entity WHERE id=?1",
            &[id.into()],
            |r| r.get_text(0),
        )?
        else {
            continue;
        };
        if old != *canonical {
            // 先取经验证的基础描述；目标可能稍后才在本循环重设其 canonical_id。
            published_endpoint(tx, canonical)?;
            tx.execute(
                "UPDATE ers_entity SET canonical_id=?2,updated_by=?3,updated_hlc=?4 WHERE id=?1",
                &[id.into(), canonical.into(), by.as_str().into(), hlc.into()],
            )?;
            work.touch(id, true)?;
            work.touch(&old, true)?;
            work.touch(canonical, true)?;
        }
    }
    for id in replay.entity_states.keys() {
        work.touch(id, false)?;
    }
    Ok(())
}

/// 一条已签名搬走的直接支持：提及、去向、在哪些解析代次有效。
struct SignedMove<'r> {
    fact: GraphMention,
    destination: &'r str,
    generations: BTreeSet<u32>,
    /// 去向此刻与被拆出的一方不是同一个实体；拆开又合回去的为假。
    apart: bool,
}

/// 各去向签名时的见证：提及对解析代次。一次发布里每个去向只读一遍、只计一次工作量；
/// 按被拆出的身份逐个重建，工作量会变成人数相乘，几次大拆分以后就再也发布不了。
struct Witnesses<'r> {
    replay: &'r Replay,
    by_destination: BTreeMap<&'r str, BTreeMap<&'r str, BTreeSet<u32>>>,
}

impl<'r> Witnesses<'r> {
    fn new(replay: &'r Replay) -> Self {
        Self {
            replay,
            by_destination: BTreeMap::new(),
        }
    }

    fn generations(
        &mut self,
        destination: &'r str,
        mention: &str,
        work: &mut Work,
    ) -> Result<BTreeSet<u32>, SqlError> {
        if !self.by_destination.contains_key(destination) {
            let supports = self
                .replay
                .identities
                .get(destination)
                .map_or(&[][..], |i| &i.supports);
            work.charge(supports.len())?;
            let mut by_mention = BTreeMap::<_, BTreeSet<_>>::new();
            for s in supports.iter().filter(|s| role_code(&s.role) == DIRECT) {
                by_mention
                    .entry(s.evidence.mention_id.as_str())
                    .or_default()
                    .insert(s.evidence.generation);
            }
            self.by_destination.insert(destination, by_mention);
        }
        Ok(self.by_destination[destination]
            .get(mention)
            .cloned()
            .unwrap_or_default())
    }
}

/// 一个基础身份名下当前生效的签名搬移。提及退役后，签名的搬移仍然有效，所以不看提及现在是否退役；
/// 只看还活着的，副证会在主证退役时落回被拆出的那一方。
///
/// 解析代次取签名时的那一代，另加 `published` 给出的、这条提及仍在发布的代次；
/// 换了解析结果而主证已不在，旧搬移不再替新一代的提及决定去向，见 [`SlotChoices::follow`]。
fn signed_moves<'r>(
    view: &Query<'_>,
    witnesses: &mut Witnesses<'r>,
    basis: &str,
    published: impl Fn(&str) -> Result<Option<u32>, SqlError>,
    work: &mut Work,
) -> Result<Vec<SignedMove<'r>>, SqlError> {
    let first = SupportSlot {
        basis_entity_id: basis.into(),
        mention_id: String::new(),
        role: String::new(),
    };
    let replay = witnesses.replay;
    let canonical = |id: &str| replay.canonical.get(id).map_or(id.to_owned(), Clone::clone);
    let mut moves = Vec::new();
    for (slot, assignment) in replay
        .assignments
        .range(first..)
        .take_while(|(slot, _)| slot.basis_entity_id == basis)
        .filter(|(slot, _)| slot.role == DIRECT)
    {
        let destination = assignment.entity_id.as_str();
        work.charge(1)?;
        let mut generations = witnesses.generations(destination, &slot.mention_id, work)?;
        generations.extend(published(&slot.mention_id)?);
        if let Some(fact) = extract::graph_mention(view, &slot.mention_id)? {
            moves.push(SignedMove {
                fact,
                destination,
                generations,
                apart: canonical(destination) != canonical(basis),
            });
        }
    }
    Ok(moves)
}

/// 没有签过名的副证该去哪。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Follow<'a> {
    /// 这一格没有搬过，留在基础身份。
    Stay,
    To(&'a str),
    /// 这一格签过的去向互相冲突，或只在别的解析代次搬走过：不替副证选边，也不退回被拆出的一方。
    Unowned,
}

/// 每一代、每一格的去向。
struct SlotChoices<'a> {
    by_generation: BTreeMap<(&'a str, u32, OverlapKey<'a>), Follow<'a>>,
    /// 不论哪一代，搬走以后没有合回来的格。
    left: BTreeSet<(&'a str, OverlapKey<'a>)>,
}

impl<'a> SlotChoices<'a> {
    fn new(moves: &'a [SignedMove<'a>]) -> Self {
        let mut by_generation = BTreeMap::new();
        let mut left = BTreeSet::new();
        for signed in moves {
            let Some(location) = slot_key(&signed.fact) else {
                continue;
            };
            if signed.apart {
                left.insert((signed.fact.document_id.as_str(), location));
            }
            let to = Follow::To(signed.destination);
            for generation in &signed.generations {
                let choice = by_generation
                    .entry((signed.fact.document_id.as_str(), *generation, location))
                    .or_insert(to);
                if *choice != to {
                    *choice = Follow::Unowned;
                }
            }
        }
        Self {
            by_generation,
            left,
        }
    }

    fn follow(&self, fact: &GraphMention, generation: u32) -> Follow<'a> {
        let Some(location) = slot_key(fact) else {
            return Follow::Stay;
        };
        let document = fact.document_id.as_str();
        match self.by_generation.get(&(document, generation, location)) {
            Some(choice) => *choice,
            // 重新解析后签过的那条已不在：旧搬移不能替新一代指定去向，但这一格明明搬走过，
            // 也不能退回被拆出的一方。宁可缺，不可错挂。
            None if self.left.contains(&(document, location)) => Follow::Unowned,
            None => Follow::Stay,
        }
    }
}

/// 对已存支持只修改分区/有效 ID；它们是重放的输出缓存，不能为重放提供事实。
fn remap_affected(
    tx: &mut Tx<'_>,
    witnesses: &mut Witnesses<'_>,
    work: &mut Work,
    skip: Option<&str>,
) -> Result<(), SqlError> {
    let replay = witnesses.replay;
    let mut ids = replay.witnessed.clone();
    // 原先参与、这次重放回到自身的类也必须刷新其支持。
    ids.extend(work.changed.iter().cloned());
    ids.extend(
        replay
            .assignments
            .keys()
            .map(|slot| slot.basis_entity_id.clone()),
    );
    ids.extend(
        replay
            .canonical
            .iter()
            .filter(|(id, to)| id != to)
            .map(|(id, _)| id.clone()),
    );
    if ids.len() > MAX_AFFECTED {
        return Err(budget());
    }
    for id in ids {
        let moves = {
            let view = tx.query_view();
            signed_moves(
                &view,
                witnesses,
                &id,
                |mention| published_generation(&view, &id, mention),
                work,
            )?
        };
        let choices = (!moves.is_empty()).then(|| SlotChoices::new(&moves));
        let mut after = None;
        loop {
            let rows = basis_page(&tx.query_view(), &id, after.as_ref())?;
            let Some(last) = rows.last() else {
                break;
            };
            after = Some(last.key.clone());
            let full = rows.len() == BASIS_PAGE as usize;
            for row in rows {
                if skip == Some(row.document.as_str()) && !row.deleted {
                    continue;
                }
                remap_support(tx, replay, choices.as_ref(), &row, work)?;
            }
            if !full {
                break;
            }
        }
    }
    Ok(())
}

fn remap_support(
    tx: &mut Tx<'_>,
    replay: &Replay,
    choices: Option<&SlotChoices<'_>>,
    row: &Stored,
    work: &mut Work,
) -> Result<(), SqlError> {
    let mut part = partition(replay, &row.key);
    // 已出版的同格副证不能凭旧分区继承决定，只从签名的搬移推出去向。
    if part.is_none()
        && !row.deleted
        && row.key.role == DIRECT
        && let Some(choices) = choices
        && let Some(fact) = extract::graph_mention(&tx.query_view(), &row.key.mention)?
    {
        if fact.document_id != row.document {
            return Err(SqlError::row_shape(0));
        }
        match choices.follow(&fact, row.generation) {
            Follow::Stay => {}
            Follow::To(destination) => part = Some(destination),
            Follow::Unowned => return set_location(tx, row, None, None, true, work),
        }
    }
    let effective = (!row.deleted)
        .then(|| published_endpoint(tx, part.unwrap_or(row.key.basis.as_str())))
        .transpose()?;
    set_location(tx, row, part, effective.as_deref(), row.deleted, work)
}

fn retire_document_rows(
    tx: &mut Tx<'_>,
    replay: Option<&Replay>,
    rows: &[Stored],
    plan: &Plan<'_>,
    work: &mut Work,
) -> Result<(), SqlError> {
    work.charge(rows.len())?;
    for row in rows {
        if !plan.supports.contains_key(&row.key) {
            let part = replay
                .and_then(|r| partition(r, &row.key))
                .or(row.partition.as_deref());
            set_location(tx, row, part, None, true, work)?;
        }
    }
    Ok(())
}

fn apply_document<'r>(
    tx: &mut Tx<'_>,
    input: &DocProjectionInput<'r>,
    plan: &Plan<'_>,
    mut witnesses: Option<&mut Witnesses<'r>>,
    work: &mut Work,
) -> Result<(), SqlError> {
    let old = by_document(&tx.query_view(), input.document_id)?;
    retire_document_rows(tx, input.replay, &old, plan, work)?;
    let old: BTreeMap<_, _> = old.iter().map(|r| (&r.key, r)).collect();
    work.charge(plan.supports.len())?;
    let mut moves = BTreeMap::new();
    if let Some(witnesses) = witnesses.as_mut() {
        let replay = witnesses.replay;
        for key in plan.supports.keys() {
            if key.role == DIRECT
                && partition(replay, key).is_none()
                && !moves.contains_key(key.basis.as_str())
            {
                let published = |mention: &str| {
                    Ok(plan
                        .supports
                        .contains_key(&Key {
                            basis: key.basis.clone(),
                            mention: mention.into(),
                            role: DIRECT.into(),
                        })
                        .then_some(input.generation))
                };
                let signed =
                    signed_moves(&tx.query_view(), witnesses, &key.basis, published, work)?;
                moves.insert(key.basis.as_str(), signed);
            }
        }
    }
    let choices: BTreeMap<_, _> = moves
        .iter()
        .map(|(basis, signed)| (*basis, SlotChoices::new(signed)))
        .collect();
    for (key, support) in &plan.supports {
        let mut part = input.replay.and_then(|r| partition(r, key));
        if part.is_none()
            && key.role == DIRECT
            && let Some(choices) = choices.get(key.basis.as_str())
        {
            match choices.follow(support, input.generation) {
                Follow::Stay => {}
                Follow::To(destination) => part = Some(destination),
                Follow::Unowned => {
                    if let Some(row) = old.get(key) {
                        set_location(tx, row, None, None, true, work)?;
                    }
                    continue;
                }
            }
        }
        let endpoint = published_endpoint(tx, part.unwrap_or(key.basis.as_str()))?;
        put_support(
            tx,
            &SupportWrite {
                key,
                fact: support,
                generation: input.generation,
                revision: support.revision,
                revision_by: &support.revision_by,
                partition: part,
                effective: Some(&endpoint),
            },
            work,
        )?;
        if let Some(old) = old.get(key)
            && (old.effective.as_deref() != Some(endpoint.as_str())
                || old.partition.as_deref() != part)
        {
            touch_support(
                work,
                key,
                old.partition.as_deref(),
                old.effective.as_deref(),
            )?;
        }
    }
    Ok(())
}

struct EntityRow {
    entity_type: EntityType,
    kind: EntityIdentityKind,
    canon_v: Option<i64>,
    anchor_basis_id: Option<String>,
    state: Status,
}

fn entity_row(tx: &Tx<'_>, id: &str) -> Result<EntityRow, SqlError> {
    tx.query_opt("SELECT entity_type,identity_kind,canon_v,anchor_entity_id,state FROM ers_entity WHERE id=?1",
        &[id.into()], |r| Ok(EntityRow {
            entity_type: parse_enum(&r.get_text(0)?).ok_or_else(|| SqlError::row_shape(0))?,
            kind: parse_enum(&r.get_text(1)?).ok_or_else(|| SqlError::row_shape(1))?,
            canon_v: r.get_opt_i64(2)?, anchor_basis_id: r.get_opt_text(3)?,
            state: parse_enum(&r.get_text(4)?).ok_or_else(|| SqlError::row_shape(4))?,
        }))?.ok_or_else(|| SqlError::row_shape(0))
}

struct DisplayChoice {
    label: String,
    rank: u8,
    confidence: f32,
    key: Key,
}

#[derive(Default)]
struct Summary {
    display: Option<DisplayChoice>,
    confidence: f32,
    sources: BTreeSet<String>,
}

impl Summary {
    fn add(&mut self, basis: &EntityRow, fact: &GraphMention, key: &Key) -> Result<(), SqlError> {
        let confidence = if fact.example {
            fact.confidence.min(0.3)
        } else {
            fact.confidence
        };
        if !(0.0..=1.0).contains(&confidence) {
            return Err(SqlError::row_shape(0));
        }
        self.confidence = self.confidence.max(confidence);
        self.sources.insert(code(&fact.source)?);
        let rank = match (basis.kind, basis.canon_v, key.role.as_str()) {
            (EntityIdentityKind::Deterministic, Some(v), _) if v == i64::from(CANON_VERSION) => 4,
            (EntityIdentityKind::AnchoredSoft, _, DIRECT) => 3,
            (EntityIdentityKind::AnchoredSoft, _, ANCHOR) => 0,
            _ => 2,
        };
        let better = self.display.as_ref().is_none_or(|old| {
            rank > old.rank
                || (rank == old.rank
                    && (confidence > old.confidence
                        || (confidence == old.confidence && key < &old.key)))
        });
        if better {
            // 锚点值不是产品名称。选择标签不复制别名或未胜出提及；无名称只用固定类型名。
            let label = if key.role == ANCHOR || fact.raw.is_empty() {
                basis.entity_type.name_zh().to_string()
            } else {
                fact.raw.clone()
            };
            self.display = Some(DisplayChoice {
                label,
                rank,
                confidence,
                key: key.clone(),
            });
        }
        Ok(())
    }
}

/// 分数取最高、标签取同一把固定的键最小的一条、来源取并集：读的先后不影响结果。
fn reaggregate(tx: &mut Tx<'_>, replay: Option<&Replay>, work: &mut Work) -> Result<(), SqlError> {
    // 保留旧、新规范 ID；若受影响的是成员，把同类作为单位核对，不把牵涉多类的操作部分提交。
    let mut classes = BTreeSet::new();
    for id in work.ids.clone() {
        let canonical = published_endpoint(tx, &id)?;
        work.touch(&canonical, false)?;
        classes.insert(canonical);
    }
    let by = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    for class in classes {
        let members = tx.query_view().query_all(
            "SELECT id FROM ers_entity WHERE canonical_id=?1 ORDER BY id",
            &[(&class).into()],
            |r| r.get_text(0),
        )?;
        let mut summary = Summary::default();
        let mut by_member = BTreeMap::<String, Summary>::new();
        let mut supported_members = BTreeSet::new();
        let root = entity_row(tx, &class)?;
        let state = replay.map_or(root.state, |r| {
            r.entity_states
                .get(&class)
                .copied()
                .unwrap_or(Status::Candidate)
        });
        let mut bases = BTreeMap::<String, EntityRow>::new();
        let view = tx.query_view();
        // 逐条读、逐条并入，不把一个常见值的全部出处放进内存。
        view.for_each(
            &format!(
                "SELECT {STORED} FROM ers_entity_mention WHERE effective_entity_id=?1 AND deleted=0"
            ),
            &[(&class).into()],
            |row| {
                let row = stored(row)?;
                let owner = row.partition.as_deref().unwrap_or(row.key.basis.as_str());
                if !supported_members.contains(owner) {
                    supported_members.insert(owner.to_string());
                }
                let Some(fact) = extract::graph_mention(&view, &row.key.mention)? else {
                    return Ok(true);
                };
                if fact.document_id != row.document {
                    return Err(SqlError::row_shape(0));
                }
                if fact.retired
                    || fact.revision != row.revision
                    || row.revision_by.as_deref() != Some(fact.revision_by.as_str())
                    || fact.source != row.source
                {
                    // 不拿现提及冒充旧载荷。是否过期/覆盖完整由图快照读接口判定。
                    return Ok(true);
                }
                if !bases.contains_key(&row.key.basis) {
                    bases.insert(row.key.basis.clone(), entity_row(tx, &row.key.basis)?);
                }
                let base = &bases[&row.key.basis];
                summary.add(base, &fact, &row.key)?;
                if !by_member.contains_key(owner) {
                    by_member.insert(owner.to_string(), Summary::default());
                }
                if let Some(member) = by_member.get_mut(owner) {
                    member.add(base, &fact, &row.key)?;
                }
                Ok(true)
            },
        )?;
        for id in members {
            let (has_support, s) = if id == class {
                (!supported_members.is_empty(), Some(&summary))
            } else {
                (supported_members.contains(&id), by_member.get(&id))
            };
            let display = s.and_then(|s| s.display.as_ref());
            let label = display.map(|d| d.label.as_str());
            let mut sources = s.map(|s| s.sources.clone()).unwrap_or_default();
            if state != Status::Candidate {
                sources.insert(code(&Source::Human)?);
            }
            let confidence = if has_support && state == Status::Confirmed {
                Some(1.0)
            } else {
                display.and_then(|_| s.map(|s| f64::from(s.confidence)))
            };
            let sources = (!sources.is_empty()
                && (display.is_some() || state != Status::Candidate))
                .then(|| serde_json::to_string(&sources).map_err(|_| SqlError::row_shape(0)))
                .transpose()?;
            let state_code = code(&state)?;
            let source_param = sources.as_deref();
            // f64 可空用 ?4 的显式可用性位，不改没有可验证活跃证据时的历史分数。
            let changed = tx.execute("UPDATE ers_entity SET label=coalesce(?2,label), \
                confidence=CASE WHEN ?4 THEN ?3 ELSE confidence END,sources_json=coalesce(?5,sources_json), \
                state=?6,deleted=?7,updated_by=?8,updated_hlc=?9 WHERE id=?1 AND \
                ((?2 IS NOT NULL AND label IS NOT ?2) OR (?4 AND confidence!=?3) OR \
                (?5 IS NOT NULL AND sources_json!=?5) OR state!=?6 OR deleted!=?7)",
                &[(&id).into(), label.into(), confidence.unwrap_or(0.0).into(), confidence.is_some().into(),
                    source_param.into(), state_code.as_str().into(), (!has_support).into(), by.as_str().into(), hlc.into()])?;
            if changed != 0 {
                work.touch(&id, true)?;
            }
        }
    }
    Ok(())
}

fn assignments(tx: &Tx<'_>, rows: Vec<Stored>) -> Result<Vec<Assignment>, SqlError> {
    let mut output = Vec::new();
    for row in rows {
        let basis = entity_row(tx, &row.key.basis)?;
        let effective_id = match row.effective {
            Some(id) if entity_row(tx, &id)?.state == Status::Rejected => None,
            id => id,
        };
        output.push(Assignment {
            mention_id: row.key.mention,
            basis_id: row.key.basis,
            entity_type: basis.entity_type,
            effective_id,
            role: row.key.role,
            anchor_basis_id: basis.anchor_basis_id,
        });
    }
    output.sort_unstable_by(|a, b| {
        (&a.mention_id, &a.role, &a.basis_id).cmp(&(&b.mention_id, &b.role, &b.basis_id))
    });
    Ok(output)
}

/// 调用方已重核完整输入与图世代；任一步失败必须回滚本次图发布。
pub(crate) fn project_document(
    tx: &mut Tx<'_>,
    input: &DocProjectionInput<'_>,
) -> Result<EntityDelta, SqlError> {
    let plan = plan(input, true)?;
    let mut work = Work::default();
    for basis in plan.bases.values() {
        ensure_basis(tx, basis, &mut work)?;
    }
    let mut witnesses = input.replay.map(Witnesses::new);
    if let Some(witnesses) = witnesses.as_mut() {
        ensure_witnesses(tx, witnesses.replay, &mut work)?;
        sync_canonicals(tx, witnesses.replay, &mut work)?;
        // 合并可影响其他文档；本次文档由仲裁后的完整支持组重建。
        remap_affected(tx, witnesses, &mut work, Some(input.document_id))?;
    }
    apply_document(tx, input, &plan, witnesses.as_mut(), &mut work)?;
    reaggregate(tx, input.replay, &mut work)?;
    let read = by_document(&tx.query_view(), input.document_id)?;
    Ok(work.assignments(assignments(tx, read)?))
}

/// 已投影文档的归并、拆分、状态刷新。新增无锚出生或胜负变化还须重投影相关文档。
pub(crate) fn refresh_replay(tx: &mut Tx<'_>, replay: &Replay) -> Result<(), SqlError> {
    let mut work = Work::default();
    ensure_witnesses(tx, replay, &mut work)?;
    sync_canonicals(tx, replay, &mut work)?;
    remap_affected(tx, &mut Witnesses::new(replay), &mut work, None)?;
    reaggregate(tx, Some(replay), &mut work)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infra::crypto::keystore::Secret32;
    use clairmap_contracts::common::Span;

    const DOCUMENT: &str = "doc_00000000000000000000000000000000";
    const BLOCK: &str = "blk_00000000000000000000000000000000";
    const CLIENT: &str = "018f0000-0000-7000-8000-000000000001";

    fn fact(n: u32, entity_type: EntityType, raw: &str, source: Source) -> GraphMention {
        GraphMention {
            id: format!("men_{n:032x}"),
            document_id: DOCUMENT.into(),
            block_id: BLOCK.into(),
            span: Span { start: 1, end: 9 },
            parts: Vec::new(),
            entity_type,
            raw: raw.into(),
            normalized: None,
            canon_v: None,
            attributes: Vec::new(),
            parent_id: None,
            confidence: 0.4,
            source,
            created_hlc: 1,
            revision: 2,
            revision_by: CLIENT.into(),
            retired: false,
            example: false,
            partial: false,
            unbound: false,
        }
    }

    fn in_record(m: &mut GraphMention, group: &str, role: &str) {
        use clairmap_contracts::ontology::AttributePair;
        m.attributes.extend([
            AttributePair {
                name: "_record_group".into(),
                value: group.into(),
            },
            AttributePair {
                name: "_record_role".into(),
                value: role.into(),
            },
            AttributePair {
                name: "_clairmap_arbitration_v1".into(),
                value: r#"{"structure":true}"#.into(),
            },
        ]);
    }

    // 测试样本·虚拟数据：只有主机名一列的清单、带号码的姓名行、正文里唯一的主机名都按提及建记录范围身份。
    #[test]
    fn ers_004_record_scoped_births_for_host_lists_named_people_and_prose_hosts() {
        let group = |n: u8| format!("{n:032x}");
        let mut host = fact(1, EntityType::Host, "fixtureapp01", Source::Rule);
        in_record(&mut host, &group(1), "host");
        let mut person = fact(2, EntityType::Person, "测试甲", Source::Rule);
        in_record(&mut person, &group(2), "person");
        let mut phone = fact(3, EntityType::Phone, "+8613800000000", Source::Rule);
        in_record(&mut phone, &group(2), "phone");
        let mut lonely = fact(4, EntityType::Person, "测试乙", Source::Rule);
        in_record(&mut lonely, &group(3), "person");
        let mut prose = fact(5, EntityType::Host, "fixtureapp02", Source::Rule);
        prose.block_id = "blk_00000000000000000000000000000009".into();
        let mut account = fact(6, EntityType::Account, "root", Source::Rule);
        account.block_id = prose.block_id.clone();
        let mentions = [host, person, phone, lonely, prose, account];
        let mut births = record_births(mentions.iter());
        for host in crate::modules::extract::near_hosts(mentions.iter()) {
            births
                .entry(host)
                .or_insert(("record-host", EntityType::Host));
        }
        let born: BTreeMap<_, _> = births.into_iter().map(|(id, (_, ty))| (id, ty)).collect();
        assert_eq!(
            born,
            BTreeMap::from([
                (mentions[0].id.as_str(), EntityType::Host),
                (mentions[1].id.as_str(), EntityType::Person),
                (mentions[4].id.as_str(), EntityType::Host),
            ])
        );
    }

    #[test]
    fn ers_005_signed_moves_route_their_slot_even_after_the_mention_retires() {
        let person = |n, source| fact(n, EntityType::Person, "测试甲", source);
        let signed = |n, source, destination| {
            let mut fact = person(n, source);
            fact.retired = true;
            SignedMove {
                fact,
                destination,
                generations: [1].into(),
                apart: true,
            }
        };
        let moves = [signed(1, Source::Rule, "ent_a")];
        let choices = SlotChoices::new(&moves);
        // 另一来源的副证、同一来源换了抽取器版本的提及，都跟着已签名的搬移走。
        for source in [Source::Model, Source::Rule] {
            assert_eq!(choices.follow(&person(2, source), 1), Follow::To("ent_a"));
        }
        let mut elsewhere = person(4, Source::Model);
        elsewhere.span = Span { start: 10, end: 18 };
        assert_eq!(choices.follow(&elsewhere, 1), Follow::Stay);
        // 换代以后，旧一代的搬移不替新提及指定去向，也不把它退回被拆出的一方。
        assert_eq!(
            choices.follow(&person(2, Source::Model), 2),
            Follow::Unowned
        );
        assert_eq!(choices.follow(&elsewhere, 2), Follow::Stay);
        // 拆开又合回去的，两边是同一个实体，留在原处就对。
        let mut merged_back = [signed(1, Source::Rule, "ent_a")];
        merged_back[0].apart = false;
        let merged_back = SlotChoices::new(&merged_back);
        assert_eq!(
            merged_back.follow(&person(2, Source::Model), 2),
            Follow::Stay
        );

        // 同一格签过两个去向：不选边，也不退回被拆出的一方。
        let moves = [
            signed(1, Source::Rule, "ent_a"),
            signed(5, Source::Model, "ent_b"),
        ];
        let choices = SlotChoices::new(&moves);
        for source in [Source::Model, Source::Rule] {
            assert_eq!(choices.follow(&person(2, source), 1), Follow::Unowned);
        }
    }

    #[test]
    fn ers_004_unanchored_winner_needs_birth_to_receive_d116_same_slot() {
        let ids = HmacIds::new(Secret32::new([77; 32]));
        let mentions = [
            fact(1, EntityType::MobileApp, "测试应用", Source::Rule),
            fact(2, EntityType::MobileApp, "测试应用", Source::Model),
            fact(3, EntityType::MobileApp, "测试应用", Source::Model),
        ];
        let winners = [mentions[0].id.clone()];
        let mut mentions = mentions;
        mentions[2].span = Span { start: 10, end: 18 };
        let mut input = DocProjectionInput {
            document_id: DOCUMENT,
            generation: 1,
            ids: &ids,
            mentions: &mentions,
            winners: &winners,
            anchors: &[],
            replay: None,
        };
        assert!(plan(&input, true).unwrap().supports.is_empty());
        assert!(current_identities(&input).unwrap().is_empty());

        let id = "ent_018f0000000070008000000000000001".to_string();
        let mut identity = seed(
            id.clone(),
            EntityType::MobileApp,
            EntityIdentityKind::ManualSoft,
            None,
        )
        .identity;
        identity.supports.push(DecisionIdentitySupport {
            role: DecisionSupportRole::Direct {},
            evidence: reference(&mentions[0], input.generation).unwrap(),
        });
        let mut replay = Replay::default();
        replay.identities.insert(id.clone(), identity);
        replay.registrations.insert(
            (mentions[0].id.clone(), DIRECT.into()),
            super::super::replay::Assignment {
                entity_id: id.clone(),
                operation_id: "018f0000-0000-7000-8000-000000000002".into(),
            },
        );
        input.replay = Some(&replay);
        let built = plan(&input, true).unwrap();
        let supports: Vec<_> = built.supports.keys().map(|s| s.mention.as_str()).collect();
        assert_eq!(supports, [mentions[0].id.as_str(), mentions[1].id.as_str()]);
        assert!(built.bases.contains_key(&id));
    }

    #[test]
    fn ers_003_ers_004_distinguishes_verified_product_anchor_from_app_id() {
        let ids = HmacIds::new(Secret32::new([77; 32]));
        let product = fact(1, EntityType::MobileApp, "测试应用", Source::Rule);
        let mut app_id = fact(2, EntityType::AppId, "com.example.wallet", Source::Rule);
        app_id.normalized = Some("android:com.example.wallet".into());
        app_id.canon_v = Some(CANON_VERSION);
        app_id.span = Span { start: 10, end: 28 };
        let winners = [app_id.id.clone(), product.id.clone()];
        let mentions = [product, app_id];
        let mut input = DocProjectionInput {
            document_id: DOCUMENT,
            generation: 1,
            ids: &ids,
            mentions: &mentions,
            winners: &winners,
            anchors: &[],
            replay: None,
        };
        let unbound = plan(&input, true).unwrap();
        assert_eq!(unbound.bases.len(), 1); // 裸标识不猜产品类型。

        let anchors = [VerifiedAnchor {
            product_mention: &mentions[0].id,
            app_id_mention: &mentions[1].id,
        }];
        input.anchors = &anchors;
        let bound = plan(&input, true).unwrap();
        let key = ids
            .anchored_soft_id(
                EntityType::MobileApp,
                CANON_VERSION,
                "android:com.example.wallet",
            )
            .unwrap();
        let basis = &bound.bases[&key];
        assert_eq!(basis.identity.supports.len(), 2);
        assert!(basis.normalized.is_none()); // 标签不进入身份规范值。
        let app_identity = unbound.bases.values().next().unwrap();
        assert_eq!(
            basis.anchor_basis_id.as_deref(),
            Some(app_identity.identity.id.as_str())
        );
        assert_eq!(bound.supports.len(), 3);
    }
}
