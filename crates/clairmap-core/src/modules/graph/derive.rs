//! D152：用已胜出的证据与类型化归属推导有向断言，不把关系输入实体消解。

use std::collections::{BTreeMap, btree_map::Entry};

use clairmap_contracts::ontology::{
    AttributePair, EntityType, OntologyPhase, RelationType, Source,
};
use clairmap_rules::{canon, engine::support};
use sha2::{Digest, Sha256};

use crate::infra::db::{SqlError, enum_text, hex_lower};
use crate::modules::extract::GraphMention;
use crate::modules::resolve::{Assignment, full_id};

/// 持久化在同一份已核验的文档发布事务内执行，不暴露存储模块。
pub(super) fn publish(
    tx: &mut crate::infra::db::Tx<'_>,
    document: &str,
    edges: &[DerivedEdge],
) -> Result<usize, SqlError> {
    store::publish(tx, document, edges)
}

const MAX_EDGES: usize = 20_000;
const DERIVED_CONFIDENCE_CAP: f32 = 0.8;

fn budget() -> SqlError {
    SqlError::invalid_input("关系投影超出单文档预算")
}

pub(super) fn projection_budget_exceeded(error: &SqlError) -> bool {
    *error == budget()
}

struct EdgeEvidence {
    mention: String,
    document: String,
    source: Source,
    revision: i64,
    revision_by: String,
    ingest_hlc: i64,
}

impl From<&GraphMention> for EdgeEvidence {
    fn from(m: &GraphMention) -> Self {
        Self {
            mention: m.id.clone(),
            document: m.document_id.clone(),
            source: m.source,
            revision: m.revision,
            revision_by: m.revision_by.clone(),
            ingest_hlc: m.created_hlc,
        }
    }
}

pub(super) struct DerivedEdge {
    id: String,
    ty: RelationType,
    from_basis: String,
    to_basis: String,
    from: Option<String>,
    to: Option<String>,
    identity: Vec<AttributePair>,
    attributes: Vec<AttributePair>,
    confidence: f32,
    generation: u32,
    evidence: [EdgeEvidence; 2],
}

#[derive(Clone, Copy)]
enum Unique<T> {
    One(T),
    Ambiguous,
}

impl<T: Copy> Unique<T> {
    fn get(self) -> Option<T> {
        match self {
            Self::One(value) => Some(value),
            Self::Ambiguous => None,
        }
    }
}

fn attribute<'a>(m: &'a GraphMention, name: &str) -> Option<&'a str> {
    let mut matching = m.attributes.iter().filter(|a| a.name == name);
    let value = matching.next()?.value.as_str();
    matching.next().is_none().then_some(value)
}

fn eligible(m: &GraphMention) -> bool {
    !m.retired
        && !m.partial
        && !m.unbound
        && m.entity_type.phase() == OntologyPhase::M1
        && (0.0..=1.0).contains(&m.confidence)
        && full_id(&m.id, "men_")
        && full_id(&m.document_id, "doc_")
}

fn confidence(m: &GraphMention) -> f32 {
    if m.example {
        m.confidence.min(0.3)
    } else {
        m.confidence
    }
}

/// 端点是具体的证据角色。即使提及还支撑了另一类型（如 app_id 同时支撑软实体），
/// 普通关系也只取原类型的直接归属；只有显式锚点边才查锚定角色。
#[derive(Clone, Copy)]
struct Endpoint<'a> {
    mention: &'a GraphMention,
    assignment: &'a Assignment,
}

type EdgeMap = BTreeMap<String, Option<DerivedEdge>>;
type Winners<'a> = BTreeMap<&'a str, &'a GraphMention>;
type Direct<'a> = BTreeMap<&'a str, Endpoint<'a>>;

fn relation_id(
    ty: RelationType,
    from: &str,
    to: &str,
    identity: &mut [AttributePair],
) -> Option<String> {
    if !full_id(from, "men_") || !full_id(to, "men_") {
        return None;
    }
    identity.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    let keys = ty.identity_attributes();
    if identity.windows(2).any(|pair| pair[0].name == pair[1].name)
        || identity.iter().any(|a| {
            !keys.contains(&a.name.as_str())
                || a.value.is_empty()
                || a.value.len() > 256
                || a.value.contains(['\0', '\n', '\r', '='])
                || !match (ty, a.name.as_str()) {
                    (RelationType::MapsTo, "kind") => matches!(
                        a.value.as_str(),
                        "dnat" | "snat" | "vip" | "lb" | "reverse_proxy" | "port_forward"
                    ),
                    (RelationType::MapsTo, "ports") => canonical_ports(&a.value),
                    // 本轮没有为其他带属性的关系启用生产端。
                    _ => false,
                }
        })
        || (ty == RelationType::MapsTo && !identity.iter().any(|a| a.name == "kind"))
    {
        return None;
    }
    let (from, to) = if ty.is_symmetric() && from > to {
        (to, from)
    } else {
        (from, to)
    };
    let mut hash = Sha256::new();
    hash.update(enum_text(&ty)?.as_bytes());
    for field in [from, to] {
        hash.update(b"\0");
        hash.update(field.as_bytes());
    }
    hash.update(b"\0");
    for (i, a) in identity.iter().enumerate() {
        if i != 0 {
            hash.update(b"\0");
        }
        hash.update(a.name.as_bytes());
        hash.update(b"=");
        hash.update(a.value.as_bytes());
    }
    Some(format!("rel_{}", hex_lower(&hash.finalize()[..16])))
}

fn canonical_ports(value: &str) -> bool {
    fn port(s: &str) -> Option<u16> {
        let n = s.parse::<u16>().ok()?;
        (n != 0 && n.to_string() == s).then_some(n)
    }
    value == "any"
        || value.split_once('-').map_or_else(
            || port(value).is_some(),
            |(lo, hi)| matches!((port(lo), port(hi)), (Some(lo), Some(hi)) if lo < hi),
        )
}

struct Deriver {
    generation: u32,
    edges: EdgeMap,
}

impl Deriver {
    fn add<'a>(
        &mut self,
        ty: RelationType,
        mut from: Endpoint<'a>,
        mut to: Endpoint<'a>,
        mut identity: Vec<AttributePair>,
    ) -> Result<(), SqlError> {
        let (ft, tt) = (from.assignment.entity_type, to.assignment.entity_type);
        if ty.phase() != OntologyPhase::M1
            || ft.phase() != OntologyPhase::M1
            || tt.phase() != OntologyPhase::M1
            || !ty.allows(ft, tt)
            || !full_id(&from.assignment.basis_id, "ent_")
            || !full_id(&to.assignment.basis_id, "ent_")
            || from.mention.document_id != to.mention.document_id
        {
            return Ok(());
        }
        if ty.is_symmetric() && from.mention.id > to.mention.id {
            std::mem::swap(&mut from, &mut to);
        }
        let Some(id) = relation_id(ty, &from.mention.id, &to.mention.id, &mut identity) else {
            return Ok(());
        };
        match self.edges.entry(id.clone()) {
            Entry::Vacant(slot) => {
                let attributes = if matches!(ty, RelationType::ServedBy | RelationType::HasService)
                {
                    // 推导的服务关系不作独立开放端口证据；扫描状态仍保留在提及上。
                    vec![AttributePair {
                        name: "state".into(),
                        value: "unverified".into(),
                    }]
                } else {
                    Vec::new()
                };
                slot.insert(Some(DerivedEdge {
                    id,
                    ty,
                    from_basis: from.assignment.basis_id.clone(),
                    to_basis: to.assignment.basis_id.clone(),
                    from: from.assignment.effective_id.clone(),
                    to: to.assignment.effective_id.clone(),
                    identity,
                    attributes,
                    confidence: confidence(from.mention)
                        .min(confidence(to.mention))
                        .min(DERIVED_CONFIDENCE_CAP),
                    generation: self.generation,
                    evidence: [from.mention.into(), to.mention.into()],
                }));
            }
            Entry::Occupied(mut slot) => {
                if slot.get().as_ref().is_some_and(|edge| {
                    edge.from_basis != from.assignment.basis_id
                        || edge.to_basis != to.assignment.basis_id
                        || edge.from != from.assignment.effective_id
                        || edge.to != to.assignment.effective_id
                }) {
                    // 同一 rel_ 却有两组基础端点：绝不按到达顺序或当前规范 ID 选一组。
                    slot.insert(None);
                }
            }
        }
        if self.edges.len() > MAX_EDGES {
            return Err(budget());
        }
        Ok(())
    }
}

fn anchored<'a>(
    winners: &Winners<'a>,
    direct: &Direct<'a>,
    assignments: &'a [Assignment],
    out: &mut Deriver,
) -> Result<(), SqlError> {
    for a in assignments {
        let Some(anchor) = a.anchor_basis_id.as_deref().filter(|_| a.role == "anchor") else {
            continue;
        };
        let Some(target) = direct.get(a.mention_id.as_str()) else {
            continue;
        };
        if anchor == target.assignment.basis_id
            && let Some(&mention) = winners.get(a.mention_id.as_str())
        {
            out.add(
                RelationType::IdentifiedBy,
                Endpoint {
                    mention,
                    assignment: a,
                },
                *target,
                Vec::new(),
            )?;
        }
    }
    Ok(())
}

fn from_arbitration(
    edges: &[(RelationType, String, String)],
    direct: &Direct<'_>,
    out: &mut Deriver,
) -> Result<(), SqlError> {
    for (ty, from, to) in edges {
        let Some((&a, &b)) = direct.get(from.as_str()).zip(direct.get(to.as_str())) else {
            continue;
        };
        // 仲裁已经验证父链、完整区间和微信双写；不从落选提及的续接属性重建。
        if match ty {
            RelationType::PartOf | RelationType::PointsTo | RelationType::ServedBy => true,
            RelationType::BoundTo => {
                a.mention.entity_type == EntityType::SocialAccount
                    && b.mention.entity_type == EntityType::Phone
            }
            _ => false,
        } {
            out.add(*ty, a, b, Vec::new())?;
        }
    }
    Ok(())
}

fn normalized(m: &GraphMention) -> Option<&str> {
    m.normalized.as_deref().filter(|value| !value.is_empty())
}

fn site(m: &GraphMention) -> Option<String> {
    if m.entity_type == EntityType::Service {
        canon::site_key(normalized(m)?.split_once('/')?.0).ok()
    } else {
        canon::site_key(normalized(m)?).ok()
    }
}

/// 跨块/同块端口绑定由引擎写入主机的精确附加区间，不能用当前文档中任意同名地址。
fn compound_services(direct: &Direct<'_>, out: &mut Deriver) -> Result<(), SqlError> {
    let mut hosts = BTreeMap::new();
    for &e in direct.values() {
        let m = e.mention;
        if !matches!(m.entity_type, EntityType::Ip | EntityType::Domain)
            || m.source != Source::Rule
            || !m.parts.is_empty()
        {
            continue;
        }
        let Some(value) = normalized(m) else { continue };
        hosts
            .entry((m.block_id.as_str(), m.span.start, m.span.end, value))
            .and_modify(|v| *v = Unique::Ambiguous)
            .or_insert(Unique::One(e));
    }
    for &service in direct.values() {
        let m = service.mention;
        let Some((endpoint, _)) = normalized(m).and_then(|s| s.split_once('/')) else {
            continue;
        };
        if m.entity_type != EntityType::Service || m.source != Source::Rule || m.parent_id.is_some()
        {
            continue;
        }
        let Some((host, _)) = endpoint.rsplit_once(':') else {
            continue;
        };
        let host = host
            .strip_prefix('[')
            .and_then(|s| s.strip_suffix(']'))
            .unwrap_or(host);
        let mut matches = m.parts.iter().filter_map(|part| {
            hosts
                .get(&(part.block_id.as_str(), part.span.start, part.span.end, host))
                .copied()
        });
        if let Some(Unique::One(address)) = matches.next()
            && matches.next().is_none()
        {
            out.add(RelationType::HasService, address, service, Vec::new())?;
        }
    }
    Ok(())
}

#[derive(Default)]
struct Siblings<'a> {
    account: Option<Unique<Endpoint<'a>>>,
    password: Option<Unique<Endpoint<'a>>>,
    service: Option<Unique<Endpoint<'a>>>,
    path: Option<Unique<Endpoint<'a>>>,
    site: Option<Unique<Endpoint<'a>>>,
}

fn bound_pair(a: Endpoint<'_>, b: Endpoint<'_>) -> bool {
    // 组和值只是属性，规则包也能写。要有引擎单独记录且经仲裁保留的父链接，
    // 不能仅因两个主提及声明了同一组，就把它们当成同一个结构实例。
    let (a, b) = (a.mention, b.mention);
    a.block_id != b.block_id
        && (a.parent_id.as_deref() == Some(b.id.as_str())
            || b.parent_id.as_deref() == Some(a.id.as_str())
            || a.parent_id
                .as_ref()
                .is_some_and(|parent| b.parent_id.as_ref() == Some(parent)))
}

/// 同级键只认固定的角色及类型配对；一个组内多路命中不以置信度、顺序或距离挑选。
fn sibling_edges(direct: &Direct<'_>, out: &mut Deriver) -> Result<(), SqlError> {
    use EntityType as E;
    let mut groups: BTreeMap<_, Siblings<'_>> = BTreeMap::new();
    for &e in direct.values() {
        let m = e.mention;
        if m.source != Source::Rule
            || !support::read(&m.attributes).is_some_and(|h| h.structure && !h.ambiguous)
        {
            continue;
        }
        let Some((group, role)) = attribute(m, "bind_group").zip(attribute(m, "bind_role")) else {
            continue;
        };
        if group.len() != 32
            || !group
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            continue;
        }
        let group = groups.entry((m.document_id.as_str(), group)).or_default();
        let slot = match (role.to_ascii_lowercase().as_str(), m.entity_type) {
            ("username" | "user" | "user_name", E::Account) => &mut group.account,
            ("password", E::Credential) | ("password_hash", E::PasswordHash) => &mut group.password,
            ("service", E::Service) => &mut group.service,
            ("path" | "web_path" | "url_path", E::WebPath) => &mut group.path,
            ("site" | "url" | "host", E::Domain | E::Ip | E::Url | E::Service) => &mut group.site,
            _ => continue,
        };
        *slot = Some(if slot.is_some() {
            Unique::Ambiguous
        } else {
            Unique::One(e)
        });
    }
    for group in groups.values() {
        if let Some(account) = group.account.and_then(Unique::get) {
            if let Some(service) = group.service.and_then(Unique::get)
                && bound_pair(service, account)
            {
                out.add(RelationType::HasAccount, service, account, Vec::new())?;
            }
            if let Some(password) = group.password.and_then(Unique::get)
                && bound_pair(account, password)
            {
                out.add(RelationType::UsesCredential, account, password, Vec::new())?;
            }
        }
        if let Some((at, path)) = group
            .site
            .and_then(Unique::get)
            .zip(group.path.and_then(Unique::get))
            && bound_pair(at, path)
            && let Some((site_key, _)) = normalized(path.mention).and_then(|s| s.split_once('#'))
            && site(at.mention).as_deref() == Some(site_key)
        {
            out.add(RelationType::HasPath, at, path, Vec::new())?;
        }
    }
    Ok(())
}

/// `mentions` 只含本次 9a 仲裁赢家；`assignments` 是本次解算结果，不回读旧图补齐归属。
pub(super) fn derive(
    arbitration_edges: &[(RelationType, String, String)],
    mentions: &[GraphMention],
    assignments: &[Assignment],
    generation: u32,
) -> Result<Vec<DerivedEdge>, SqlError> {
    let mut winners = BTreeMap::new();
    for m in mentions.iter().filter(|m| eligible(m)) {
        if winners.insert(m.id.as_str(), m).is_some() {
            return Err(SqlError::row_shape(0));
        }
    }
    let mut candidates: BTreeMap<&str, Unique<Endpoint<'_>>> = BTreeMap::new();
    for assignment in assignments.iter().filter(|a| a.role == "direct") {
        let Some(&mention) = winners.get(assignment.mention_id.as_str()) else {
            continue;
        };
        if assignment.entity_type != mention.entity_type {
            continue;
        }
        let e = Endpoint {
            mention,
            assignment,
        };
        candidates
            .entry(mention.id.as_str())
            .and_modify(|value| {
                if matches!(value, Unique::One(previous) if
                    previous.assignment.basis_id != assignment.basis_id
                        || previous.assignment.effective_id != assignment.effective_id)
                {
                    *value = Unique::Ambiguous;
                }
            })
            .or_insert(Unique::One(e));
    }
    let direct = candidates
        .into_iter()
        .filter_map(|(id, slot)| Some((id, slot.get()?)))
        .collect();
    let mut out = Deriver {
        generation,
        edges: BTreeMap::new(),
    };
    from_arbitration(arbitration_edges, &direct, &mut out)?;
    anchored(&winners, &direct, assignments, &mut out)?;
    compound_services(&direct, &mut out)?;
    sibling_edges(&direct, &mut out)?;
    Ok(out.edges.into_values().flatten().collect())
}

mod store {
    use std::collections::BTreeSet;

    use crate::infra::db::{SqlError, Tx, enum_text};

    use super::{DerivedEdge, MAX_EDGES};

    /// 由覆盖的同一事务发布。保留旧证据墓碑，重复版本不改行元数据。
    pub(in crate::modules::graph) fn publish(
        tx: &mut Tx<'_>,
        document: &str,
        edges: &[DerivedEdge],
    ) -> Result<usize, SqlError> {
        if edges.len() > MAX_EDGES
            || edges
                .iter()
                .any(|e| e.evidence.iter().any(|s| s.document != document))
        {
            return Err(SqlError::row_shape(0));
        }
        let list: Vec<_> = edges.iter().map(|e| e.id.as_str()).collect();
        let keep = serde_json::to_string(&list).map_err(|_| SqlError::row_shape(0))?;
        let client = tx.client_id().to_owned();
        let hlc = tx.hlc_packed();
        let mut changed = tx.execute(
            "UPDATE grf_relation SET deleted=1,updated_by=?1,updated_hlc=?2 WHERE deleted=0 AND id IN (
             SELECT relation_id FROM grf_relation_evidence WHERE document_id=?3 AND deleted=0)
             AND id NOT IN (SELECT value FROM json_each(?4))",
            &[(&client).into(), hlc.into(), document.into(), (&keep).into()],
        )?;
        tx.execute(
            "UPDATE grf_relation_evidence SET deleted=1,updated_by=?1,updated_hlc=?2 WHERE deleted=0
             AND document_id=?3 AND relation_id NOT IN (SELECT value FROM json_each(?4))",
            &[(&client).into(), hlc.into(), document.into(), (&keep).into()],
        )?;
        for edge in edges {
            let ty = enum_text(&edge.ty).ok_or_else(|| SqlError::row_shape(1))?;
            let identity =
                serde_json::to_string(&edge.identity).map_err(|_| SqlError::row_shape(6))?;
            let attrs =
                serde_json::to_string(&edge.attributes).map_err(|_| SqlError::row_shape(7))?;
            let source_codes = edge
                .evidence
                .iter()
                .map(|s| enum_text(&s.source).ok_or_else(|| SqlError::row_shape(3)))
                .collect::<Result<BTreeSet<_>, _>>()?;
            let sources =
                serde_json::to_string(&source_codes).map_err(|_| SqlError::row_shape(10))?;
            let mut modified = tx.execute(
                "INSERT INTO grf_relation (id,relation_type,from_basis_id,to_basis_id,from_entity_id,to_entity_id,
                 identity_attributes_json,attributes_json,state,confidence,sources_json,created_by,created_hlc)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,'candidate',?9,?10,?11,?12)
                 ON CONFLICT (id) DO UPDATE SET from_basis_id=excluded.from_basis_id,to_basis_id=excluded.to_basis_id,
                 from_entity_id=excluded.from_entity_id,to_entity_id=excluded.to_entity_id,attributes_json=excluded.attributes_json,
                 confidence=CASE WHEN grf_relation.state='candidate' THEN excluded.confidence ELSE grf_relation.confidence END,
                 sources_json=excluded.sources_json,deleted=0,updated_by=excluded.created_by,updated_hlc=excluded.created_hlc
                 WHERE grf_relation.deleted=1 OR grf_relation.from_basis_id IS NOT excluded.from_basis_id
                 OR grf_relation.to_basis_id IS NOT excluded.to_basis_id OR grf_relation.from_entity_id IS NOT excluded.from_entity_id
                 OR grf_relation.to_entity_id IS NOT excluded.to_entity_id OR grf_relation.attributes_json IS NOT excluded.attributes_json
                 OR (grf_relation.state='candidate' AND grf_relation.confidence IS NOT excluded.confidence)
                 OR grf_relation.sources_json IS NOT excluded.sources_json",
                &[(&edge.id).into(), (&ty).into(), (&edge.from_basis).into(), (&edge.to_basis).into(),
                    edge.from.as_deref().into(), edge.to.as_deref().into(), (&identity).into(), (&attrs).into(),
                    f64::from(edge.confidence).into(), (&sources).into(), (&client).into(), hlc.into()],
            )? != 0;
            for (s, role) in edge.evidence.iter().zip(["from", "to"]) {
                let source = enum_text(&s.source).ok_or_else(|| SqlError::row_shape(3))?;
                modified |= tx.execute(
                    "INSERT INTO grf_relation_evidence (relation_id,mention_id,role,document_id,evidence_generation,
                     payload_revision,payload_revision_by,source,ingest_hlc,created_by,created_hlc)
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
                     ON CONFLICT (relation_id,mention_id,role) DO UPDATE SET evidence_generation=excluded.evidence_generation,
                     payload_revision=excluded.payload_revision,payload_revision_by=excluded.payload_revision_by,
                     source=excluded.source,ingest_hlc=excluded.ingest_hlc,deleted=0,updated_by=excluded.created_by,updated_hlc=excluded.created_hlc
                     WHERE grf_relation_evidence.deleted=1 OR grf_relation_evidence.evidence_generation IS NOT excluded.evidence_generation
                     OR grf_relation_evidence.payload_revision IS NOT excluded.payload_revision
                     OR grf_relation_evidence.payload_revision_by IS NOT excluded.payload_revision_by
                     OR grf_relation_evidence.source IS NOT excluded.source OR grf_relation_evidence.ingest_hlc IS NOT excluded.ingest_hlc",
                    &[(&edge.id).into(), (&s.mention).into(), role.into(), document.into(), edge.generation.into(),
                        s.revision.into(), (&s.revision_by).into(), (&source).into(), s.ingest_hlc.into(), (&client).into(), hlc.into()],
                )? != 0;
            }
            changed += usize::from(modified);
        }
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::{common::Span, ontology::MentionPart};

    use super::*;
    use crate::modules::ingest::test_support::{TestProject, write_tx};
    use EntityType as E;
    use RelationType as R;

    const DOC: &str = "doc_11111111111111111111111111111111";
    const GROUP: &str = "44444444444444444444444444444444";

    fn value(name: &str, value: &str) -> AttributePair {
        AttributePair {
            name: name.into(),
            value: value.into(),
        }
    }

    fn mention(n: u8, ty: EntityType, normalized: &str) -> GraphMention {
        GraphMention {
            id: format!("men_{n:032x}"),
            document_id: DOC.into(),
            block_id: format!("blk_{n:032x}"),
            span: Span { start: 0, end: 16 },
            parts: Vec::new(),
            entity_type: ty,
            raw: normalized.into(),
            normalized: Some(normalized.into()),
            canon_v: Some(1),
            attributes: Vec::new(),
            parent_id: None,
            confidence: 0.94,
            source: Source::Rule,
            created_hlc: 7,
            revision: 8,
            revision_by: "fixture".into(),
            retired: false,
            example: false,
            partial: false,
            unbound: false,
        }
    }

    fn assign(m: &GraphMention, n: u8) -> Assignment {
        let id = format!("ent_{n:032x}");
        Assignment {
            mention_id: m.id.clone(),
            basis_id: id.clone(),
            entity_type: m.entity_type,
            effective_id: Some(id),
            role: "direct".into(),
            anchor_basis_id: None,
        }
    }

    fn assigned(mentions: &[GraphMention]) -> Vec<Assignment> {
        (1..).zip(mentions).map(|(n, m)| assign(m, n)).collect()
    }

    fn bind(m: &mut GraphMention, role: &str, parent: Option<&str>) {
        m.parent_id = parent.map(str::to_owned);
        m.attributes = vec![
            value("bind_group", GROUP),
            value("bind_role", role),
            value("_clairmap_arbitration_v1", r#"{"structure":true}"#),
        ];
    }

    #[test]
    fn grf_001_arbitration_orients_edges_and_freezes_id_across_effective_endpoints() {
        let mut parent = mention(1, E::Url, "https://example.org:9443/");
        let service = mention(2, E::Service, "example.org:9443/tcp");
        let mut secret = mention(3, E::Credential, "fixture");
        let social = mention(4, E::SocialAccount, "wechat:13700000000");
        let mut phone = mention(5, E::Phone, "+8613700000000");
        let mut target = mention(6, E::ConnectionString, "jdbc:mysql://example.org:9443/demo");
        let not_a_winner = mention(7, E::Service, "example.org:8443/tcp");
        parent.confidence = 0.9;
        secret.confidence = 0.4;
        target.confidence = 0.7;
        phone.example = true;
        let asserted = [
            (R::ServedBy, parent.id.clone(), service.id.clone()),
            (R::ServedBy, service.id.clone(), parent.id.clone()),
            (R::ServedBy, parent.id.clone(), not_a_winner.id.clone()),
            (R::PartOf, secret.id.clone(), parent.id.clone()),
            (R::BoundTo, social.id.clone(), phone.id.clone()),
            (R::BoundTo, phone.id.clone(), social.id.clone()),
            (R::PointsTo, target.id.clone(), service.id.clone()),
            (R::AuthenticatesTo, secret.id.clone(), service.id.clone()),
        ];
        let mentions = [parent, service, secret, social, phone, target];
        let mut assignments = assigned(&mentions);
        assignments.push(assign(&not_a_winner, 7));
        let edges = derive(&asserted, &mentions, &assignments, 9).unwrap();
        assert_eq!(edges.len(), 4);
        let edge = |ty| edges.iter().find(|e| e.ty == ty).unwrap();
        let served = edge(R::ServedBy);
        assert_eq!(served.id, "rel_5d64f322e387ff550c1e30b3c301e404");
        assert_eq!(served.from_basis, assignments[0].basis_id);
        assert_eq!(served.to_basis, assignments[1].basis_id);
        assert_eq!(served.attributes, [value("state", "unverified")]);
        assert_eq!(served.generation, 9);
        assert_eq!(served.confidence, 0.8);
        assert_eq!(edge(R::PartOf).confidence, 0.4);
        assert_eq!(edge(R::PointsTo).confidence, 0.7);
        assert_eq!(edge(R::BoundTo).confidence, 0.3);

        assignments[1].effective_id = Some(format!("ent_{:032x}", 50));
        assignments[0].effective_id = None;
        let reprojected = derive(&asserted, &mentions, &assignments, 9).unwrap();
        let reopened = reprojected.iter().find(|e| e.ty == R::ServedBy).unwrap();
        assert_eq!(reopened.id, served.id);
        assert_eq!(reopened.from, None);
        assert_eq!(reopened.to, assignments[1].effective_id);
        assert_eq!(reopened.from_basis, served.from_basis);
        assert_eq!(reopened.to_basis, served.to_basis);
    }

    #[test]
    fn grf_001_compound_service_requires_the_exact_host_evidence() {
        let host = mention(1, E::Ip, "198.51.100.10");
        let cooccurs = mention(2, E::Ip, "198.51.100.10");
        let mut service = mention(3, E::Service, "198.51.100.10:9443/tcp");
        service.parts.push(MentionPart {
            block_id: host.block_id.clone(),
            span: host.span,
        });
        let unrelated = mention(4, E::WebPath, "198.51.100.10#/admin");
        let mut mentions = [cooccurs, host, service, unrelated];
        let assignments = assigned(&mentions);
        let edges = derive(&[], &mentions, &assignments, 1).unwrap();
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].ty, R::HasService);
        assert_eq!(edges[0].evidence[0].mention, mentions[1].id);
        assert_eq!(edges[0].evidence[1].mention, mentions[2].id);
        mentions[2].parts[0].span.start += 1;
        assert!(derive(&[], &mentions, &assignments, 1).unwrap().is_empty());
    }

    #[test]
    fn grf_001_sibling_roles_require_precise_binding_and_do_not_guess_ambiguous_pairings() {
        let mut config = mention(1, E::Service, "example.org:5432/tcp");
        let mut account = mention(2, E::Account, "fixture@example.org:5432/tcp");
        let mut password = mention(3, E::Credential, "fixture");
        let mut sibling = mention(4, E::Account, "fixture2@example.org:5432/tcp");
        bind(&mut config, "service", None);
        bind(&mut account, "username", Some(&config.id));
        bind(&mut password, "password", Some(&config.id));
        bind(&mut sibling, "user", Some(&config.id));
        let mut mentions = [config, account, password, sibling];
        let assignments = assigned(&mentions);
        let edges = derive(&[], &mentions[..3], &assignments[..3], 1).unwrap();
        assert_eq!(edges.len(), 2);
        assert!(edges.iter().any(|e| e.ty == R::HasAccount));
        assert!(edges.iter().any(|e| e.ty == R::UsesCredential));
        assert!(derive(&[], &mentions, &assignments, 1).unwrap().is_empty());
        mentions[1].parent_id = None;
        assert!(
            derive(&[], &mentions[..3], &assignments[..3], 1)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn grf_001_bound_path_requires_the_same_site_not_just_a_path_in_the_document() {
        let mut web = mention(1, E::Url, "https://api.example.org:8443/v1");
        let mut path = mention(2, E::WebPath, "api.example.org:8443#/login");
        bind(&mut web, "site", None);
        bind(&mut path, "url_path", Some(&web.id));
        let mut mentions = [web, path];
        let assignments = assigned(&mentions);
        let edges = derive(&[], &mentions, &assignments, 1).unwrap();
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].ty, R::HasPath);
        mentions[1].normalized = Some("api.example.org#/login".into());
        assert!(derive(&[], &mentions, &assignments, 1).unwrap().is_empty());
    }

    #[test]
    fn grf_001_anchor_edge_requires_one_typed_pair_even_if_canonical_ids_are_equal() {
        let app_id = mention(1, E::AppId, "android:com.example.fixture");
        let app = mention(2, E::MobileApp, "fixture");
        let cert = mention(3, E::Certificate, "fixture");
        let mut assignments = vec![assign(&app_id, 1), assign(&app, 2), assign(&cert, 3)];
        let mut anchor = assign(&app_id, 2);
        anchor.entity_type = E::MobileApp;
        anchor.role = "anchor".into();
        anchor.anchor_basis_id = Some(assignments[0].basis_id.clone());
        assignments.push(anchor);
        let mentions = [app_id, app, cert];
        let edges = derive(&[], &mentions, &assignments, 1).unwrap();
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].ty, R::IdentifiedBy);
        assert_eq!(edges[0].evidence[0].mention, mentions[0].id);
        assert_eq!(edges[0].evidence[1].mention, mentions[0].id);
        let mut alternative = assign(&mentions[0], 4);
        alternative.entity_type = E::MobileApp;
        alternative.role = "anchor".into();
        alternative.anchor_basis_id = Some(assignments[0].basis_id.clone());
        alternative.effective_id = assignments[3].effective_id.clone();
        assignments.push(alternative);
        assert!(derive(&[], &mentions, &assignments, 1).unwrap().is_empty());
    }

    #[test]
    fn grf_001_publish_is_idempotent_and_preserves_relation_evidence_tombstones() {
        let p = TestProject::new();
        let mut mentions = [
            mention(1, E::Url, "https://example.org:9443/"),
            mention(2, E::Service, "example.org:9443/tcp"),
        ];
        mentions[1].source = Source::Plugin;
        let data = [(R::ServedBy, mentions[0].id.clone(), mentions[1].id.clone())];
        let assignments = assigned(&mentions);
        let edges = derive(&data, &mentions, &assignments, 1).unwrap();
        let edge = &edges[0];
        let original = write_tx(&p.session, |tx| {
            assert_eq!(publish(tx, DOC, &edges)?, 1);
            Ok::<_, SqlError>(tx.hlc_packed())
        });
        write_tx(&p.session, |tx| {
            assert_eq!(publish(tx, DOC, &edges)?, 0);
            assert_eq!(publish(tx, DOC, &[])?, 1);
            assert_eq!(publish(tx, DOC, &[])?, 0);
            let rows = super::super::store::supports(&tx.query_view(), &edge.id)?;
            assert_eq!(rows.len(), 2);
            assert!(rows.iter().all(|s| s.historical && s.revision == 8));
            assert_eq!(publish(tx, DOC, &edges)?, 1);
            assert_eq!(publish(tx, DOC, &edges)?, 0);
            let view = tx.query_view();
            let actual = super::super::store::by_id(&view, &edge.id)?.unwrap();
            assert!(!actual.retired);
            assert_eq!(actual.sources, vec![Source::Plugin, Source::Rule]);
            let created = view.query_i64(
                "SELECT created_hlc FROM grf_relation WHERE id=?1",
                &[(&edge.id).into()],
            )?;
            assert_eq!(created, original);
            Ok::<_, SqlError>(())
        });
    }

    #[test]
    fn grf_001_identity_attributes_are_canonical_and_role_order_is_significant() {
        let a = mention(1, E::Ip, "198.51.100.10").id;
        let b = mention(2, E::Ip, "198.51.100.11").id;
        let attrs = |kind, ports| [value("ports", ports), value("kind", kind)];
        let id = relation_id(R::MapsTo, &a, &b, &mut attrs("dnat", "443")).unwrap();
        assert_eq!(
            Some(id.clone()),
            relation_id(
                R::MapsTo,
                &a,
                &b,
                &mut [value("kind", "dnat"), value("ports", "443")]
            )
        );
        assert_ne!(
            Some(id.clone()),
            relation_id(R::MapsTo, &a, &b, &mut attrs("dnat", "8443"))
        );
        assert_ne!(
            Some(id),
            relation_id(R::MapsTo, &b, &a, &mut attrs("dnat", "443"))
        );
        for malformed in ["0", "00443", "443-443", "443-5", "443\0ports=8443", "443\n"] {
            assert!(relation_id(R::MapsTo, &a, &b, &mut attrs("dnat", malformed)).is_none());
        }
        assert!(
            relation_id(
                R::MapsTo,
                &a,
                &b,
                &mut [value("kind", "dnat"), value("kind", "vip")]
            )
            .is_none()
        );
        assert!(relation_id(R::HasService, &a, &b, &mut attrs("dnat", "443")).is_none());
        assert_eq!(
            relation_id(R::PairsWith, &a, &b, &mut []),
            relation_id(R::PairsWith, &b, &a, &mut [])
        );
    }
}
