//! D152：用已胜出的证据与类型化归属推导有向断言，不把关系输入实体消解。

use std::collections::{BTreeMap, BTreeSet, btree_map::Entry};

use clairmap_contracts::extract_cmd::{
    ConfidenceBand, ConfidenceContribution, ConfidenceEvidence, ConfidenceSignal,
};
use clairmap_contracts::ontology::{
    AttributePair, EntityType, OntologyPhase, RelationType, Source,
};
use clairmap_contracts::relation::{RelationRecord, RelationRecordBasis};
use clairmap_rules::{canon, engine::support};
use sha2::{Digest, Sha256};

use crate::infra::db::{SqlError, enum_text, hex_lower};
use crate::modules::extract::GraphMention;
use crate::modules::resolve::{Assignment, VerifiedAnchor, full_id};

/// 持久化在同一份已核验的文档发布事务内执行，不暴露存储模块。
pub(super) fn publish(
    tx: &mut crate::infra::db::Tx<'_>,
    document: &str,
    edges: &[DerivedEdge],
) -> Result<usize, SqlError> {
    store::publish(tx, document, edges)
}

/// 跨文件发布与单份资料共用基础边及证据的持久化规则。
pub(super) fn write_edge(
    tx: &mut crate::infra::db::Tx<'_>,
    edge: &DerivedEdge,
) -> Result<bool, SqlError> {
    store::write_edge(tx, edge)
}

const MAX_EDGES: usize = 20_000;
const DERIVED_CONFIDENCE_CAP: f32 = 0.8;
pub(super) const RECORD_ATTRIBUTE: &str = "_clairmap_relation_record_v1";
pub(super) const CONFIDENCE_ATTRIBUTE: &str = "_clairmap_relation_confidence_v1";

fn budget() -> SqlError {
    SqlError::invalid_input("关系投影超出单文档预算")
}

pub(super) fn projection_budget_exceeded(error: &SqlError) -> bool {
    *error == budget()
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct EdgeEvidence {
    pub(super) mention: String,
    pub(super) document: String,
    pub(super) source: Source,
    pub(super) revision: i64,
    pub(super) revision_by: String,
    pub(super) ingest_hlc: i64,
    pub(super) generation: u32,
    pub(super) role: String,
}

impl EdgeEvidence {
    fn local(m: &GraphMention, generation: u32, role: &'static str) -> Self {
        Self {
            mention: m.id.clone(),
            document: m.document_id.clone(),
            source: m.source,
            revision: m.revision,
            revision_by: m.revision_by.clone(),
            ingest_hlc: m.created_hlc,
            generation,
            role: role.into(),
        }
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct DerivedEdge {
    pub(super) id: String,
    pub(super) ty: RelationType,
    pub(super) from_basis: String,
    pub(super) to_basis: String,
    pub(super) from: Option<String>,
    pub(super) to: Option<String>,
    pub(super) identity: Vec<AttributePair>,
    pub(super) attributes: Vec<AttributePair>,
    pub(super) confidence: f32,
    pub(super) evidence: Vec<EdgeEvidence>,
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

pub(super) fn relation_id(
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
        from: Endpoint<'a>,
        to: Endpoint<'a>,
        identity: Vec<AttributePair>,
    ) -> Result<(), SqlError> {
        self.add_supported(ty, from, to, identity, None)
    }

    fn add_supported<'a>(
        &mut self,
        ty: RelationType,
        mut from: Endpoint<'a>,
        mut to: Endpoint<'a>,
        mut identity: Vec<AttributePair>,
        record: Option<(&str, RelationRecordBasis)>,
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
        let (mut record_attributes, confidence) = record_support(from, to, record)?;
        match self.edges.entry(id.clone()) {
            Entry::Vacant(slot) => {
                if matches!(ty, RelationType::ServedBy | RelationType::HasService) {
                    // 推导的服务关系不作独立开放端口证据；扫描状态仍保留在提及上。
                    record_attributes.push(AttributePair {
                        name: "state".into(),
                        value: "unverified".into(),
                    });
                }
                slot.insert(Some(DerivedEdge {
                    id,
                    ty,
                    from_basis: from.assignment.basis_id.clone(),
                    to_basis: to.assignment.basis_id.clone(),
                    from: from.assignment.effective_id.clone(),
                    to: to.assignment.effective_id.clone(),
                    identity,
                    attributes: record_attributes,
                    confidence,
                    evidence: vec![
                        EdgeEvidence::local(from.mention, self.generation, "from"),
                        EdgeEvidence::local(to.mention, self.generation, "to"),
                    ],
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
                } else if !record_attributes.is_empty()
                    && let Some(edge) = slot.get_mut()
                    && !edge.attributes.iter().any(|a| a.name == RECORD_ATTRIBUTE)
                {
                    edge.attributes.extend(record_attributes);
                    edge.confidence = confidence;
                }
            }
        }
        if self.edges.len() > MAX_EDGES {
            return Err(budget());
        }
        Ok(())
    }
}

fn record_support(
    from: Endpoint<'_>,
    to: Endpoint<'_>,
    record: Option<(&str, RelationRecordBasis)>,
) -> Result<(Vec<AttributePair>, f32), SqlError> {
    let endpoints = confidence(from.mention).min(confidence(to.mention));
    let ceiling = endpoints.min(DERIVED_CONFIDENCE_CAP);
    let Some((group, basis)) = record else {
        return Ok((Vec::new(), ceiling));
    };
    use ConfidenceSignal as S;
    let (prior, score, signal, uniqueness) = match basis {
        RelationRecordBasis::Structure => {
            use clairmap_rules::engine::confidence::log_odds_score;
            // 对较弱端点先扣结构关联的不确定性，再加入记录边界与唯一角色的独立证明。
            let prior = log_odds_score(endpoints, -0.32);
            let score = log_odds_score(prior, 0.36);
            let score = if from.mention.example || to.mention.example {
                score.min(0.30)
            } else {
                score
            };
            (prior, score, (S::RecordStructure, 0.20), 0.16)
        }
        RelationRecordBasis::SiblingKeys => (ceiling, ceiling, (S::LegacySiblingBinding, 0.0), 0.0),
    };
    let evidence = ConfidenceEvidence {
        version: clairmap_rules::engine::confidence::MODEL_CONFIDENCE_VERSION,
        prior,
        band: ConfidenceBand::of(score),
        contributions: [signal, (S::UniqueRecordRoles, uniqueness)]
            .into_iter()
            .map(|(signal, delta)| ConfidenceContribution { signal, delta })
            .collect(),
        example_capped: endpoints < from.mention.confidence.min(to.mention.confidence),
    };
    let record = RelationRecord {
        group: group.to_owned(),
        document_id: from.mention.document_id.clone(),
        from_block_id: from.mention.block_id.clone(),
        to_block_id: to.mention.block_id.clone(),
        basis,
    };
    let attributes = [
        record_attr(RECORD_ATTRIBUTE, &record)?,
        record_attr(CONFIDENCE_ATTRIBUTE, &evidence)?,
    ];
    Ok((attributes.into(), score))
}

pub(super) fn record_attr(
    name: &str,
    data: &impl serde::Serialize,
) -> Result<AttributePair, SqlError> {
    let mut value = serde_json::to_value(data).map_err(|_| SqlError::row_shape(7))?;
    value.sort_all_objects();
    Ok(AttributePair {
        name: name.into(),
        value: value.to_string(),
    })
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
            RelationType::UsesCredential | RelationType::PairsWith => {
                ty.allows(a.mention.entity_type, b.mention.entity_type)
            }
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
        if record_role(m).is_some_and(|(_, role)| role == "port") {
            // 显式端口由记录投影核对目标与附加区间。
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

fn group_id(group: &str) -> bool {
    group.len() == 32
        && group
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn supported_structure(m: &GraphMention) -> bool {
    m.source == Source::Rule
        && support::read(&m.attributes).is_some_and(|h| h.structure && !h.ambiguous)
}

fn record_role(m: &GraphMention) -> Option<(&str, &str)> {
    m.record_role()
}

/// APK 自有包名提供身份，签名标记只证明这一组来自 APK 签名解析。
pub(super) fn apk_anchor<'a>(
    mentions: &'a [GraphMention],
    winners: &[String],
) -> Option<VerifiedAnchor<'a>> {
    let winners: BTreeSet<_> = winners.iter().map(String::as_str).collect();
    let roles = mentions.iter().filter_map(|m| {
        if m.example || !eligible(m) || !winners.contains(m.id.as_str()) {
            return None;
        }
        let (group, role) = record_role(m)?;
        Some((m, group, role))
    });
    let unique = |role, kind| {
        let mut matches = roles
            .clone()
            .filter(|(m, _, name)| *name == role && m.entity_type == kind);
        let (m, group, _) = matches.next()?;
        matches.next().is_none().then_some((m, group))
    };
    let (app, group) = unique("apk_application", EntityType::MobileApp)?;
    let (package, package_group) = unique("apk_package", EntityType::AppId)?;
    if group != package_group
        || !normalized(package).is_some_and(|key| key.starts_with("android:"))
        || !roles.clone().any(|(m, key, role)| {
            key == group && role == "apk_signer" && m.entity_type == EntityType::Certificate
        })
    {
        return None;
    }
    Some(VerifiedAnchor {
        product_mention: &app.id,
        app_id_mention: &package.id,
    })
}

#[derive(Default)]
struct Record<'a> {
    /// 主机名字段。同一记录里另有地址时，主机是账号的落点，地址是主机的端点。
    host: Option<Unique<Endpoint<'a>>>,
    /// IP、域名、URL、服务端点字段。
    address: Option<Unique<Endpoint<'a>>>,
    /// “地址”“连接地址”列：只作主机的端点，不作账号的落点。
    endpoint: Option<Unique<Endpoint<'a>>>,
    account: Option<Unique<Endpoint<'a>>>,
    person: Option<Unique<Endpoint<'a>>>,
    phone: Option<Unique<Endpoint<'a>>>,
    email: Option<Unique<Endpoint<'a>>>,
    id_card: Option<Unique<Endpoint<'a>>>,
    bank_card: Option<Unique<Endpoint<'a>>>,
    credential: Option<Unique<Endpoint<'a>>>,
    port: Option<Unique<Endpoint<'a>>>,
    system: Option<Unique<Endpoint<'a>>>,
    listener: Option<Unique<Endpoint<'a>>>,
    upstream: Option<Unique<Endpoint<'a>>>,
    merchant: Option<Unique<Endpoint<'a>>>,
    apk_package: Option<Unique<Endpoint<'a>>>,
    apk_application: Option<Unique<Endpoint<'a>>>,
    apk_signers: BTreeMap<&'a str, Endpoint<'a>>,
}

impl<'a> Record<'a> {
    fn slot(&mut self, role: &str, kind: EntityType) -> Option<&mut Option<Unique<Endpoint<'a>>>> {
        use EntityType as E;
        Some(match (role, kind) {
            ("host", E::Host) => &mut self.host,
            ("ip", E::Ip) | ("domain", E::Domain) | ("url", E::Url) | ("service", E::Service) => {
                &mut self.address
            }
            ("endpoint", E::Ip | E::Domain | E::Url | E::Service) => &mut self.endpoint,
            ("account", E::Account) => &mut self.account,
            ("person", E::Person) => &mut self.person,
            ("phone", E::Phone) => &mut self.phone,
            ("email", E::Email) => &mut self.email,
            ("id_card", E::IdCard) => &mut self.id_card,
            ("bank_card", E::BankCard) => &mut self.bank_card,
            ("credential", E::Credential) | ("password_hash", E::PasswordHash) => {
                &mut self.credential
            }
            ("port", E::Service) => &mut self.port,
            ("system", E::BusinessSystem) => &mut self.system,
            ("proxy_listener", E::Ip | E::Service | E::Domain | E::Url) => &mut self.listener,
            ("proxy_upstream", E::Ip | E::Service | E::Domain | E::Url) => &mut self.upstream,
            ("wxpay_merchant", E::AppId) => &mut self.merchant,
            ("apk_package", E::AppId) => &mut self.apk_package,
            ("apk_application", E::MobileApp) => &mut self.apk_application,
            _ => return None,
        })
    }

    fn unique(slot: Option<Unique<Endpoint<'a>>>) -> Option<Endpoint<'a>> {
        slot.and_then(Unique::get).filter(|e| !e.mention.example)
    }

    /// 账号与端口的落点：有主机字段时只认主机（主机有歧义就不落），没有时才用地址字段。
    fn target(&self) -> Option<Unique<Endpoint<'a>>> {
        self.host.or(self.address)
    }
}

type Records<'a> = BTreeMap<(&'a str, &'a str), Record<'a>>;

fn put<'a>(slot: &mut Option<Unique<Endpoint<'a>>>, endpoint: Endpoint<'a>) {
    *slot = Some(if slot.is_some() {
        Unique::Ambiguous
    } else {
        Unique::One(endpoint)
    });
}

fn collect_records<'a>(direct: &Direct<'a>) -> Records<'a> {
    let mut records = Records::new();
    for &endpoint in direct.values() {
        let m = endpoint.mention;
        let Some((group, role)) = record_role(m) else {
            continue;
        };
        let record = records.entry((m.document_id.as_str(), group)).or_default();
        if role == "apk_signer" && m.entity_type == EntityType::Certificate && !m.example {
            // 同一证书可能出现在 APK 的多种签名方案里。基础证书身份只取一份证据。
            record
                .apk_signers
                .entry(&endpoint.assignment.basis_id)
                .or_insert(endpoint);
        } else if let Some(slot) = record.slot(role, m.entity_type) {
            put(slot, endpoint);
        }
    }
    records
}

fn same_service_target(target: Endpoint<'_>, port: Endpoint<'_>) -> bool {
    let (target, port) = (target.mention, port.mention);
    let [part] = port.parts.as_slice() else {
        return false;
    };
    if part.block_id != target.block_id || part.span != target.span {
        return false;
    }
    let Some((endpoint, _)) = normalized(port).and_then(|p| p.split_once('/')) else {
        return false;
    };
    let Some((host, _)) = endpoint.rsplit_once(':') else {
        return false;
    };
    let host = host
        .strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(host);
    if target.entity_type == EntityType::Host {
        return canon::host_key(&target.raw).is_ok_and(|key| key == host);
    }
    normalized(target) == Some(host)
}

type UrlServices<'a> = BTreeMap<&'a str, Option<Unique<Endpoint<'a>>>>;

/// URL 的显式端口沿已仲裁的 served_by 找到同字段的服务端点。
fn url_services<'a>(
    arbitration_edges: &[(RelationType, String, String)],
    direct: &Direct<'a>,
) -> UrlServices<'a> {
    let mut services = UrlServices::new();
    for (kind, from, to) in arbitration_edges {
        if *kind == RelationType::ServedBy
            && let Some((&url, &service)) = direct.get(from.as_str()).zip(direct.get(to.as_str()))
            && url.mention.entity_type == EntityType::Url
            && service.mention.entity_type == EntityType::Service
            && url.mention.document_id == service.mention.document_id
            && url.mention.block_id == service.mention.block_id
        {
            put(services.entry(&url.mention.id).or_default(), service);
        }
    }
    services
}

fn proxy_endpoint<'a>(endpoint: Endpoint<'a>, services: &UrlServices<'a>) -> Option<Endpoint<'a>> {
    match endpoint.mention.entity_type {
        EntityType::Ip | EntityType::Service => Some(endpoint),
        EntityType::Url => services
            .get(endpoint.mention.id.as_str())
            .copied()
            .flatten()?
            .get(),
        _ => None,
    }
}

fn record_edges(
    records: &Records<'_>,
    services: &UrlServices<'_>,
    out: &mut Deriver,
) -> Result<(), SqlError> {
    for (&(document, group), record) in records {
        let proof = Some((group, RelationRecordBasis::Structure));
        let target = Record::unique(record.target());
        let account = Record::unique(record.account);
        if let Some((host, address)) =
            Record::unique(record.host).zip(Record::unique(record.address.or(record.endpoint)))
        {
            out.add_supported(RelationType::HasEndpoint, host, address, Vec::new(), proof)?;
        }
        if let Some(person) = Record::unique(record.person) {
            // 名册的邮箱即使在保留域名下，明确的同行配对仍是可核对的示例边。
            for (ty, value) in [
                (RelationType::Owns, Record::unique(record.phone)),
                (RelationType::Owns, record.email.and_then(Unique::get)),
                (RelationType::Owns, Record::unique(record.bank_card)),
                (RelationType::IdentifiedBy, Record::unique(record.id_card)),
            ] {
                if let Some(value) = value {
                    out.add_supported(ty, person, value, Vec::new(), proof)?;
                }
            }
        }
        if let Some((target, account)) = target.zip(account) {
            out.add_supported(RelationType::HasAccount, target, account, Vec::new(), proof)?;
        }
        if let Some((account, credential)) = account.zip(Record::unique(record.credential)) {
            out.add_supported(
                RelationType::UsesCredential,
                account,
                credential,
                Vec::new(),
                proof,
            )?;
        } else if record.credential.is_none()
            && let Some(account) = account
            && let Some(from) = support::reused_record(&account.mention.attributes)
            && let Some(secret) = records
                .get(&(document, from))
                .and_then(|source| Record::unique(source.credential))
            && account.mention.block_id == secret.mention.block_id
        {
            // “也用这个”只引用匹配器核对过的前一明确短句。
            out.add_near(RelationType::UsesCredential, account, secret, -0.35)?;
        }
        if let Some((target, port)) = target.zip(Record::unique(record.port))
            && same_service_target(target, port)
        {
            out.add_supported(RelationType::HasService, target, port, Vec::new(), proof)?;
        }
        if let Some(system) = Record::unique(record.system) {
            if let Some((listener, upstream)) =
                Record::unique(record.listener).zip(Record::unique(record.upstream))
            {
                out.add_supported(
                    RelationType::HasEndpoint,
                    system,
                    listener,
                    Vec::new(),
                    proof,
                )?;
                if let Some((listener, upstream)) =
                    proxy_endpoint(listener, services).zip(proxy_endpoint(upstream, services))
                {
                    out.add_supported(
                        RelationType::MapsTo,
                        listener,
                        upstream,
                        vec![AttributePair {
                            name: "kind".into(),
                            value: "reverse_proxy".into(),
                        }],
                        proof,
                    )?;
                }
            }
            if let Some(merchant) = Record::unique(record.merchant)
                .filter(|m| normalized(m.mention).is_some_and(|key| key.starts_with("wxpay_mch:")))
            {
                out.add_supported(
                    RelationType::IntegratesWith,
                    system,
                    merchant,
                    Vec::new(),
                    proof,
                )?;
            }
        }
        if let Some(package) = Record::unique(record.apk_package)
            .filter(|m| normalized(m.mention).is_some_and(|key| key.starts_with("android:")))
        {
            let app = Record::unique(record.apk_application)
                .filter(|app| {
                    app.assignment.anchor_basis_id.as_deref() == Some(&package.assignment.basis_id)
                })
                .unwrap_or(package);
            for &signer in record.apk_signers.values() {
                out.add_supported(RelationType::SignedBy, app, signer, Vec::new(), proof)?;
            }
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
        && record_role(a)
            .zip(record_role(b))
            .is_none_or(|((a, _), (b, _))| a == b)
        && (a.parent_id.as_deref() == Some(b.id.as_str())
            || b.parent_id.as_deref() == Some(a.id.as_str())
            || a.parent_id
                .as_ref()
                .is_some_and(|parent| b.parent_id.as_ref() == Some(parent)))
}

fn record_competes(records: &Records<'_>, endpoint: Endpoint<'_>, role: &str) -> bool {
    let m = endpoint.mention;
    let Some((group, _)) = record_role(m) else {
        return false;
    };
    let Some(record) = records.get(&(m.document_id.as_str(), group)) else {
        return false;
    };
    let slot = match role {
        "target" => record.target(),
        "account" => record.account,
        "credential" => record.credential,
        _ => return false,
    };
    matches!(slot, Some(Unique::Ambiguous))
}

/// 同级键只认固定的角色及类型配对；一个组内多路命中不以置信度、顺序或距离挑选。
fn sibling_edges(
    direct: &Direct<'_>,
    records: &Records<'_>,
    out: &mut Deriver,
) -> Result<(), SqlError> {
    use EntityType as E;
    let mut groups: BTreeMap<_, Siblings<'_>> = BTreeMap::new();
    for &e in direct.values() {
        let m = e.mention;
        if !supported_structure(m) {
            continue;
        }
        let Some((group, role)) = attribute(m, "bind_group").zip(attribute(m, "bind_role")) else {
            continue;
        };
        if !group_id(group) {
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
        put(slot, e);
    }
    for ((_, key), group) in groups {
        let proof = Some((key, RelationRecordBasis::SiblingKeys));
        if let Some(account) = group.account.and_then(Unique::get)
            && !record_competes(records, account, "account")
        {
            if let Some(service) = group.service.and_then(Unique::get)
                && bound_pair(service, account)
                && !record_competes(records, service, "target")
            {
                out.add_supported(
                    RelationType::HasAccount,
                    service,
                    account,
                    Vec::new(),
                    proof,
                )?;
            }
            if let Some(password) = group.password.and_then(Unique::get)
                && bound_pair(account, password)
                && !record_competes(records, password, "credential")
            {
                out.add_supported(
                    RelationType::UsesCredential,
                    account,
                    password,
                    Vec::new(),
                    proof,
                )?;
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
            out.add_supported(RelationType::HasPath, at, path, Vec::new(), proof)?;
        }
    }
    Ok(())
}

/// 紧挨着（中间不超过这么多字节）的账号与口令按一对看：“账号 root；口令 X”“user=a&password=X”
/// “local-user admin password cipher X”“etl_user/"X"@//…”。
const NEAR_PAIR_BYTES: u32 = 48;
/// 同一块里唯一的一个账号与唯一的一个口令，相隔不超过这么多字节时也按一对看（更弱）。
const NEAR_BLOCK_BYTES: u32 = 160;

/// 两段区间之间的字节数；重叠时为 0。
fn gap(a: &GraphMention, b: &GraphMention) -> u32 {
    b.span
        .start
        .saturating_sub(a.span.end)
        .max(a.span.start.saturating_sub(b.span.end))
}

/// 邻近关系的置信度：以较弱端点为先验，扣结构不确定性后按邻近程度加减（D173 的对数几率融合），
/// 越远越低。不写记录证据（没有表格或表单的记录边界），只写分数解释。
fn near_support(
    from: Endpoint<'_>,
    to: Endpoint<'_>,
    nearness: f32,
) -> Result<(Vec<AttributePair>, f32), SqlError> {
    use clairmap_rules::engine::confidence::log_odds_score;
    let endpoints = confidence(from.mention).min(confidence(to.mention));
    // 邻近边以封顶后的端点分为先验，再按邻近程度增减：结构记录以外的证据不越过 0.80。
    let prior = log_odds_score(endpoints.min(DERIVED_CONFIDENCE_CAP), -0.32);
    let unique = 0.16;
    let score = log_odds_score(prior, nearness + unique).min(DERIVED_CONFIDENCE_CAP);
    let evidence = ConfidenceEvidence {
        version: clairmap_rules::engine::confidence::MODEL_CONFIDENCE_VERSION,
        prior,
        band: ConfidenceBand::of(score),
        // 现有信号都指结构记录，邻近程度没有对应的信号枚举：只给先验与档位，不列分量，免得误导。
        contributions: Vec::new(),
        example_capped: false,
    };
    Ok((vec![record_attr(CONFIDENCE_ATTRIBUTE, &evidence)?], score))
}

impl Deriver {
    fn add_near<'a>(
        &mut self,
        ty: RelationType,
        from: Endpoint<'a>,
        to: Endpoint<'a>,
        nearness: f32,
    ) -> Result<(), SqlError> {
        let (ft, tt) = (from.assignment.entity_type, to.assignment.entity_type);
        if !ty.allows(ft, tt)
            || !full_id(&from.assignment.basis_id, "ent_")
            || !full_id(&to.assignment.basis_id, "ent_")
            || from.mention.document_id != to.mention.document_id
        {
            return Ok(());
        }
        let Some(id) = relation_id(ty, &from.mention.id, &to.mention.id, &mut []) else {
            return Ok(());
        };
        if self.edges.contains_key(&id) {
            // 结构记录、同级键或仲裁已经给了这条边：保留更强的依据。
            return Ok(());
        }
        let (attributes, confidence) = near_support(from, to, nearness)?;
        self.edges.insert(
            id.clone(),
            Some(DerivedEdge {
                id,
                ty,
                from_basis: from.assignment.basis_id.clone(),
                to_basis: to.assignment.basis_id.clone(),
                from: from.assignment.effective_id.clone(),
                to: to.assignment.effective_id.clone(),
                identity: Vec::new(),
                attributes,
                confidence,
                evidence: vec![
                    EdgeEvidence::local(from.mention, self.generation, "from"),
                    EdgeEvidence::local(to.mention, self.generation, "to"),
                ],
            }),
        );
        if self.edges.len() > MAX_EDGES {
            return Err(budget());
        }
        Ok(())
    }
}

/// 同一块文字里没有结构记录的账号、口令、主机与地址，按邻近程度推导关系（B2 的正文、配置、群聊写法）。
/// 角色仍须唯一：一个口令附近只有一个账号、这个账号附近也只有这一个口令才配对；一块里只有一个主机名时，
/// 才把同块的账号与唯一的地址挂到它上面。越远置信度越低。
fn near_edges(direct: &Direct<'_>, out: &mut Deriver) -> Result<(), SqlError> {
    use EntityType as E;
    #[derive(Default)]
    struct Block<'a> {
        hosts: Vec<Endpoint<'a>>,
        ips: Vec<Endpoint<'a>>,
        accounts: Vec<Endpoint<'a>>,
        credentials: Vec<Endpoint<'a>>,
    }
    let mut blocks = BTreeMap::<(&str, &str), Block<'_>>::new();
    for &e in direct.values() {
        let m = e.mention;
        if !m.near_endpoint() {
            continue;
        }
        let block = blocks
            .entry((m.document_id.as_str(), m.block_id.as_str()))
            .or_default();
        match m.entity_type {
            E::Host => block.hosts.push(e),
            E::Ip => block.ips.push(e),
            E::Account => block.accounts.push(e),
            E::Credential => block.credentials.push(e),
            _ => {}
        }
    }
    // 同一个值在一块里写了几遍（“local-user admin password …”“local-user admin service-type …”）
    // 按一个角色看：附近只有这一个值时取最近的那处。
    fn key<'a>(e: &Endpoint<'a>) -> &'a str {
        e.mention.normalized.as_deref().unwrap_or(&e.mention.raw)
    }
    fn single<'a, 'b>(
        mut found: impl Iterator<Item = &'b Endpoint<'a>>,
        anchor: &GraphMention,
    ) -> Option<Endpoint<'a>>
    where
        'a: 'b,
    {
        let first = *found.next()?;
        let mut best = first;
        for e in found {
            if key(e) != key(&first) {
                return None;
            }
            if gap(e.mention, anchor) < gap(best.mention, anchor) {
                best = *e;
            }
        }
        Some(best)
    }
    for block in blocks.values() {
        let near =
            |a: &Endpoint<'_>, b: &Endpoint<'_>, limit: u32| gap(a.mention, b.mention) <= limit;
        let mut paired = BTreeSet::new();
        // 成对只看写在口令前面的账号（“账号 X …口令 Y”“user=X&password=Y”“X/"Y"@…”），
        // 免得把下一行的账号当成上一行口令的主人。
        let before =
            |a: &Endpoint<'_>, c: &Endpoint<'_>| a.mention.span.end <= c.mention.span.start;
        for credential in &block.credentials {
            let nearby = block
                .accounts
                .iter()
                .filter(|a| before(a, credential) && near(a, credential, NEAR_PAIR_BYTES));
            if let Some(account) = single(nearby, credential.mention)
                && single(
                    block
                        .credentials
                        .iter()
                        .filter(|c| before(&account, c) && near(&account, c, NEAR_PAIR_BYTES)),
                    account.mention,
                )
                .is_some_and(|c| c.mention.id == credential.mention.id)
            {
                out.add_near(RelationType::UsesCredential, account, *credential, 0.0)?;
                paired.insert(credential.mention.id.as_str());
            }
        }
        if let Some(credential) = block
            .credentials
            .first()
            .and_then(|first| single(block.credentials.iter(), first.mention))
            && !paired.contains(credential.mention.id.as_str())
            && let Some(account) = single(block.accounts.iter(), credential.mention)
            && near(&account, &credential, NEAR_BLOCK_BYTES)
        {
            out.add_near(RelationType::UsesCredential, account, credential, -0.35)?;
        }
        // 同名主机写了几遍时取最靠前的一处，与 `extract::near_hosts` 建身份的那处一致。
        if let Some(host) = block
            .hosts
            .iter()
            .min_by_key(|h| (h.mention.span.start, h.mention.id.as_str()))
            .and_then(|first| single(block.hosts.iter(), first.mention))
        {
            for account in &block.accounts {
                out.add_near(RelationType::HasAccount, host, *account, -0.35)?;
            }
            if let Some(ip) = block
                .ips
                .first()
                .and_then(|first| single(block.ips.iter(), first.mention))
            {
                out.add_near(RelationType::HasEndpoint, host, ip, -0.35)?;
            }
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
        if assignment.entity_type != mention.entity_type
            // 手工登记的旧身份保留，但 APK 关系归到自己包名所锚定的应用。
            || (assignment.anchor_basis_id.is_none()
                && record_role(mention).is_some_and(|(_, role)| role == "apk_application"))
        {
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
    let records = collect_records(&direct);
    record_edges(
        &records,
        &url_services(arbitration_edges, &direct),
        &mut out,
    )?;
    sibling_edges(&direct, &records, &mut out)?;
    near_edges(&direct, &mut out)?;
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
             AND NOT EXISTS (SELECT 1 FROM grf_xref_edge x WHERE x.relation_id=grf_relation.id)
             AND id NOT IN (SELECT value FROM json_each(?4))",
            &[(&client).into(), hlc.into(), document.into(), (&keep).into()],
        )?;
        tx.execute(
            "UPDATE grf_relation_evidence SET deleted=1,updated_by=?1,updated_hlc=?2 WHERE deleted=0
             AND document_id=?3 AND NOT EXISTS (SELECT 1 FROM grf_xref_edge x WHERE x.relation_id=grf_relation_evidence.relation_id)
             AND relation_id NOT IN (SELECT value FROM json_each(?4))",
            &[(&client).into(), hlc.into(), document.into(), (&keep).into()],
        )?;
        for edge in edges {
            changed += usize::from(write_edge(tx, edge)?);
        }
        Ok(changed)
    }

    pub(super) fn write_edge(tx: &mut Tx<'_>, edge: &DerivedEdge) -> Result<bool, SqlError> {
        let client = tx.client_id().to_owned();
        let hlc = tx.hlc_packed();
        let ty = enum_text(&edge.ty).ok_or_else(|| SqlError::row_shape(1))?;
        let identity = serde_json::to_string(&edge.identity).map_err(|_| SqlError::row_shape(6))?;
        let attrs = serde_json::to_string(&edge.attributes).map_err(|_| SqlError::row_shape(7))?;
        let source_codes = edge
            .evidence
            .iter()
            .map(|s| enum_text(&s.source).ok_or_else(|| SqlError::row_shape(3)))
            .collect::<Result<BTreeSet<_>, _>>()?;
        let sources = serde_json::to_string(&source_codes).map_err(|_| SqlError::row_shape(10))?;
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
        for s in &edge.evidence {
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
                &[(&edge.id).into(), (&s.mention).into(), (&s.role).into(), (&s.document).into(), s.generation.into(),
                    s.revision.into(), (&s.revision_by).into(), (&source).into(), s.ingest_hlc.into(), (&client).into(), hlc.into()],
            )? != 0;
        }
        Ok(modified)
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

    fn in_record(m: &mut GraphMention, group: &str, role: &str) {
        m.attributes.extend([
            value("_record_group", group),
            value("_record_role", role),
            value("_clairmap_arbitration_v1", r#"{"structure":true}"#),
        ]);
    }

    #[test]
    fn grf_001_unique_roles_link_without_crossing_records() {
        let other = "55555555555555555555555555555555";
        for (kind, role, label) in [
            (E::Host, "host", "server-a"),
            (E::Ip, "ip", "192.0.2.1"),
            (E::Domain, "domain", "example.test"),
            (E::Url, "url", "https://example.test/login"),
            (E::Service, "service", "example.test:8443/tcp"),
        ] {
            let mut mentions = [
                mention(1, kind, label),
                mention(2, E::Account, "fixture"),
                mention(3, E::Credential, "Sample#121"),
                mention(4, E::Account, "fixture"),
            ];
            in_record(&mut mentions[0], GROUP, role);
            in_record(&mut mentions[1], GROUP, "account");
            in_record(&mut mentions[2], GROUP, "credential");
            in_record(&mut mentions[3], other, "account");
            let assignments = assigned(&mentions);
            let edges = derive(&[], &mentions, &assignments, 1).unwrap();
            assert_eq!(edges.len(), 2);
            assert_eq!(edges.iter().filter(|e| e.ty == R::HasAccount).count(), 1);
            assert!(
                edges
                    .iter()
                    .all(|e| e.attributes.iter().any(|a| a.name == RECORD_ATTRIBUTE))
            );
            // 相同值换到同一记录也会竞争，不能按值、置信度或顺序挑选。
            mentions[3].attributes[0].value = GROUP.into();
            assert!(derive(&[], &mentions, &assignments, 1).unwrap().is_empty());
            // 相同局部记录号可以出现在另一份文档。
            mentions[3].document_id = "doc_22222222222222222222222222222222".into();
            assert_eq!(derive(&[], &mentions, &assignments, 1).unwrap().len(), 2);
            mentions[0].attributes.pop();
            assert_eq!(
                derive(&[], &mentions, &assignments, 1).unwrap()[0].ty,
                R::UsesCredential
            );
        }
    }

    #[test]
    fn grf_001_arbitrated_sibling_credentials_publish_pairing_edges() {
        let mut account = mention(1, E::Account, "fixture-account");
        let mut credential = mention(2, E::Credential, "Fixture#2026");
        bind(&mut account, "username", Some(&credential.id));
        bind(&mut credential, "password", None);
        let mentions = vec![account, credential];
        let assignments = assigned(&mentions);
        let supports = vec![(
            R::UsesCredential,
            mentions[0].id.clone(),
            mentions[1].id.clone(),
        )];
        let edges = derive(&supports, &mentions, &assignments, 1).unwrap();
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].ty, R::UsesCredential);

        let mut access_key = mention(3, E::AccessKey, "fixture-access-key");
        let mut secret = mention(4, E::Credential, "FixtureSecret#2026");
        bind(&mut access_key, "access_key_id", Some(&secret.id));
        bind(&mut secret, "secret_access_key", None);
        let mentions = vec![access_key, secret];
        let assignments = assigned(&mentions);
        let supports = vec![(R::PairsWith, mentions[0].id.clone(), mentions[1].id.clone())];
        let edges = derive(&supports, &mentions, &assignments, 1).unwrap();
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].ty, R::PairsWith);
    }

    #[test]
    fn grf_001_points_to_and_served_by_arbitration_edges_keep_direction() {
        let connection = mention(5, E::ConnectionString, "jdbc:fixture");
        let service = mention(6, E::Service, "db.fixture:5432/tcp");
        let mentions = vec![connection, service];
        let assignments = assigned(&mentions);
        let supports = vec![(R::PointsTo, mentions[0].id.clone(), mentions[1].id.clone())];
        let edges = derive(&supports, &mentions, &assignments, 1).unwrap();
        assert!(edges.iter().any(|edge| {
            edge.ty == R::PointsTo
                && edge.from.as_deref() == Some("ent_00000000000000000000000000000001")
                && edge.to.as_deref() == Some("ent_00000000000000000000000000000002")
        }));

        let url = mention(7, E::Url, "https://fixture");
        let service = mention(8, E::Service, "fixture:443/tcp");
        let mentions = vec![url, service];
        let assignments = assigned(&mentions);
        let supports = vec![(R::ServedBy, mentions[0].id.clone(), mentions[1].id.clone())];
        let edges = derive(&supports, &mentions, &assignments, 1).unwrap();
        assert!(edges.iter().any(|edge| {
            edge.ty == R::ServedBy
                && edge.from.as_deref() == Some("ent_00000000000000000000000000000001")
                && edge.to.as_deref() == Some("ent_00000000000000000000000000000002")
        }));
    }

    // 测试样本·虚拟数据：“主机名 | 账号 | 地址”与“客户姓名 | 证件号码 | 手机号 | 卡号”两类记录。
    #[test]
    fn grf_001_host_address_and_person_fields_link_by_unique_roles() {
        let mut host = mention(1, E::Host, "fixture-app01");
        let mut ip = mention(2, E::Ip, "192.0.2.14");
        let mut account = mention(3, E::Account, "fixture@fixture-app01");
        in_record(&mut host, GROUP, "host");
        in_record(&mut ip, GROUP, "ip");
        in_record(&mut account, GROUP, "account");
        let mut mentions = vec![host, ip, account];
        let assignments = assigned(&mentions);
        let edges = derive(&[], &mentions, &assignments, 1).unwrap();
        assert_eq!(edges.len(), 2);
        assert!(edges.iter().any(|e| e.ty == R::HasEndpoint));
        let has_account = edges.iter().find(|e| e.ty == R::HasAccount).unwrap();
        assert_eq!(has_account.evidence[0].mention, mentions[0].id);
        // 主机有歧义时不改用地址作账号的落点，也不建端点关系。
        let mut second = mention(4, E::Host, "fixture-app02");
        in_record(&mut second, GROUP, "host");
        mentions.push(second);
        let assignments = assigned(&mentions);
        assert!(derive(&[], &mentions, &assignments, 1).unwrap().is_empty());

        let mut person = mention(1, E::Person, "测试甲");
        let mut id_card = mention(2, E::IdCard, "11010519491231002X");
        let mut phone = mention(3, E::Phone, "+8613800000000");
        let mut card = mention(4, E::BankCard, "6222020000000000000");
        for (m, role) in [
            (&mut person, "person"),
            (&mut id_card, "id_card"),
            (&mut phone, "phone"),
            (&mut card, "bank_card"),
        ] {
            in_record(m, GROUP, role);
        }
        let mut mentions = vec![person, id_card, phone, card];
        let assignments = assigned(&mentions);
        let edges = derive(&[], &mentions, &assignments, 1).unwrap();
        assert_eq!(edges.len(), 3);
        assert_eq!(edges.iter().filter(|e| e.ty == R::Owns).count(), 2);
        assert_eq!(edges.iter().filter(|e| e.ty == R::IdentifiedBy).count(), 1);
        assert!(
            edges
                .iter()
                .all(|e| e.evidence[0].mention == mentions[0].id)
        );
        // 一行两个姓名：不猜归属。
        let mut other = mention(5, E::Person, "测试乙");
        in_record(&mut other, GROUP, "person");
        mentions.push(other);
        let assignments = assigned(&mentions);
        assert!(derive(&[], &mentions, &assignments, 1).unwrap().is_empty());
    }

    fn at(mut m: GraphMention, block: u8, start: u32, end: u32) -> GraphMention {
        m.block_id = format!("blk_{block:032x}");
        m.span = Span { start, end };
        m
    }

    // 测试样本·虚拟数据：“主机 demoapp51；地址 192.0.2.13；账号 root；口令 Smp@2023Q2”与连接串里的账号、口令。
    #[test]
    fn grf_001_prose_neighbours_link_only_unique_roles_with_lower_confidence() {
        let host = at(mention(1, E::Host, "demoapp51"), 1, 3, 12);
        let ip = at(mention(2, E::Ip, "192.0.2.13"), 1, 22, 32);
        let account = at(mention(3, E::Account, "?doc:x#root"), 1, 42, 46);
        let password = at(mention(4, E::Credential, "Smp@2023Q2"), 1, 56, 66);
        let mut mentions = vec![host, ip, account, password];
        let assignments = assigned(&mentions);
        let edges = derive(&[], &mentions, &assignments, 1).unwrap();
        let ty = |t| edges.iter().filter(|e| e.ty == t).count();
        assert_eq!(
            (ty(R::UsesCredential), ty(R::HasAccount), ty(R::HasEndpoint)),
            (1, 1, 1)
        );
        let pair = edges.iter().find(|e| e.ty == R::UsesCredential).unwrap();
        let hosted = edges.iter().find(|e| e.ty == R::HasAccount).unwrap();
        assert!(pair.confidence > hosted.confidence);
        assert!(pair.confidence <= DERIVED_CONFIDENCE_CAP);
        assert!(
            edges
                .iter()
                .all(|e| !e.attributes.iter().any(|a| a.name == RECORD_ATTRIBUTE))
        );
        // 第二个主机名：不挂账号与地址；口令附近又多一个账号：不配对。
        mentions.push(at(mention(5, E::Host, "demoapp52"), 1, 80, 89));
        mentions.push(at(mention(6, E::Account, "?doc:x#admin"), 1, 47, 52));
        let assignments = assigned(&mentions);
        assert!(derive(&[], &mentions, &assignments, 1).unwrap().is_empty());
        // 两行各写一对：按写在前面的账号配对，不把下一行的账号配给上一行的口令。
        let mentions = [
            at(mention(1, E::Account, "?doc:x#fixture_app"), 4, 9, 20),
            at(mention(2, E::Credential, "Fixture_app123"), 4, 50, 64),
            at(mention(3, E::Account, "?doc:x#root"), 4, 75, 79),
            at(mention(4, E::Credential, "Fixt#Root2026"), 4, 109, 122),
        ];
        let assignments = assigned(&mentions);
        let edges = derive(&[], &mentions, &assignments, 1).unwrap();
        let mut pairs: Vec<_> = edges
            .iter()
            .map(|e| (e.evidence[0].mention.clone(), e.evidence[1].mention.clone()))
            .collect();
        pairs.sort();
        assert_eq!(
            pairs,
            [
                (mentions[0].id.clone(), mentions[1].id.clone()),
                (mentions[2].id.clone(), mentions[3].id.clone()),
            ]
        );
        // 不同块不配对；结构记录里的提及不按邻近处理。
        let apart = || {
            [
                at(mention(3, E::Account, "?doc:x#root"), 2, 0, 4),
                at(mention(4, E::Credential, "Smp@2023Q2"), 3, 0, 10),
            ]
        };
        let mentions = apart();
        let assignments = assigned(&mentions);
        assert!(derive(&[], &mentions, &assignments, 1).unwrap().is_empty());
        let mut mentions = apart();
        mentions[0].block_id = mentions[1].block_id.clone();
        in_record(&mut mentions[0], GROUP, "account");
        let assignments = assigned(&mentions);
        assert!(derive(&[], &mentions, &assignments, 1).unwrap().is_empty());
    }

    // 测试样本·虚拟数据：“账号 | 所属/连接地址 | 口令”的地址列不作账号落点；配置里同一账号写了几行仍按一个账号配对。
    #[test]
    fn grf_001_address_columns_are_endpoints_and_repeated_accounts_count_once() {
        let mut address = mention(1, E::Service, "192.0.2.14:5432/tcp");
        let mut account = mention(2, E::Account, "fixture@192.0.2.14:5432/tcp");
        let mut password = mention(3, E::Credential, "Fixt#Ure2026x");
        in_record(&mut address, GROUP, "endpoint");
        in_record(&mut account, GROUP, "account");
        in_record(&mut password, GROUP, "credential");
        let mentions = [address, account, password];
        let assignments = assigned(&mentions);
        let edges = derive(&[], &mentions, &assignments, 1).unwrap();
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].ty, R::UsesCredential);

        let mentions = [
            at(mention(1, E::Account, "?doc:x#admin"), 1, 11, 16),
            at(mention(2, E::Credential, "Fixt#Ure2026x"), 1, 41, 54),
            at(mention(3, E::Account, "?doc:x#admin"), 1, 66, 71),
        ];
        let assignments = assigned(&mentions);
        let edges = derive(&[], &mentions, &assignments, 1).unwrap();
        assert_eq!(edges.len(), 1);
        // 取写在口令前面的那处。
        assert_eq!(edges[0].evidence[0].mention, mentions[0].id);
    }

    #[test]
    fn grf_001_record_confidence_calibration_v2() {
        for (weakest, old, expected) in [
            (0.87_f32, 0.6889_f32, 0.8745_f32),
            (0.80, 0.6889, 0.8063),
            (0.63, 0.5586, 0.6393),
            (0.39, 0.3609, 0.3996),
        ] {
            let old_prior = weakest.min(0.8) * 0.8;
            let previous = clairmap_rules::engine::confidence::log_odds_score(old_prior, 0.22);
            assert!((previous - old).abs() < 0.002);
            let mut host = mention(1, E::Host, "fixture-host");
            let mut account = mention(2, E::Account, "fixture-account");
            host.confidence = weakest;
            in_record(&mut host, GROUP, "host");
            in_record(&mut account, GROUP, "account");
            let mentions = [host, account];
            let assignments = assigned(&mentions);
            let edges = derive(&[], &mentions, &assignments, 1).unwrap();
            assert_eq!(edges.len(), 1);
            assert!((edges[0].confidence - expected).abs() < 0.001);
            let evidence: ConfidenceEvidence = serde_json::from_str(
                &edges[0]
                    .attributes
                    .iter()
                    .find(|a| a.name == CONFIDENCE_ATTRIBUTE)
                    .unwrap()
                    .value,
            )
            .unwrap();
            assert_eq!(evidence.version, 2);
            assert_eq!(evidence.band, ConfidenceBand::of(weakest));
        }
    }

    #[test]
    fn grf_001_records_do_not_mean_open_port() {
        let mut target = mention(1, E::Ip, "198.51.100.42");
        let mut port = mention(2, E::Service, "198.51.100.42:8443/tcp");
        in_record(&mut target, GROUP, "ip");
        in_record(&mut port, GROUP, "port");
        port.parts.push(MentionPart {
            block_id: target.block_id.clone(),
            span: target.span,
        });
        let mut mentions = [target, port];
        let assignments = assigned(&mentions);
        let edges = derive(&[], &mentions, &assignments, 1).unwrap();
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].ty, R::HasService);
        assert!(edges[0].attributes.contains(&value("state", "unverified")));
        mentions[1].parts[0].span.start += 1;
        assert!(derive(&[], &mentions, &assignments, 1).unwrap().is_empty());
        mentions[1].parts[0].span.start -= 1;
        mentions[1].attributes[0].value = "55555555555555555555555555555555".into();
        assert!(derive(&[], &mentions, &assignments, 1).unwrap().is_empty());
    }

    #[test]
    fn grf_001_record_edges_obey_projection_budget() {
        let mut target = mention(1, E::Ip, "198.51.100.42");
        let mut account = mention(2, E::Account, "fixture");
        in_record(&mut target, GROUP, "ip");
        in_record(&mut account, GROUP, "account");
        let a = assign(&target, 1);
        let b = assign(&account, 2);
        let direct = Direct::from([
            (
                target.id.as_str(),
                Endpoint {
                    mention: &target,
                    assignment: &a,
                },
            ),
            (
                account.id.as_str(),
                Endpoint {
                    mention: &account,
                    assignment: &b,
                },
            ),
        ]);
        let mut out = Deriver {
            generation: 0,
            edges: (0..MAX_EDGES).map(|n| (n.to_string(), None)).collect(),
        };
        assert!(
            record_edges(&collect_records(&direct), &UrlServices::new(), &mut out)
                .is_err_and(|e| projection_budget_exceeded(&e))
        );
    }

    #[test]
    fn grf_001_explicit_roster_email_can_link_at_example_confidence() {
        let mut person = mention(1, E::Person, "顾星桥");
        let mut email = mention(2, E::Email, "fixture_roster@example.com");
        let mut phone = mention(3, E::Phone, "+8613800000000");
        email.example = true;
        phone.example = true;
        in_record(&mut person, GROUP, "person");
        in_record(&mut email, GROUP, "email");
        in_record(&mut phone, GROUP, "phone");
        let mut mentions = [person, email, phone];
        let assignments = assigned(&mentions);
        let edges = derive(&[], &mentions, &assignments, 1).unwrap();
        assert_eq!(edges.len(), 1);
        assert_eq!(edges[0].ty, R::Owns);
        assert_eq!(edges[0].evidence[1].mention, mentions[1].id);
        assert!(edges[0].confidence <= 0.30);
        mentions[1].attributes.clear();
        assert!(derive(&[], &mentions, &assignments, 1).unwrap().is_empty());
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
        assert_eq!(served.evidence[0].generation, 9);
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
        let mut stored = attrs("dnat", "443");
        let id = relation_id(R::MapsTo, &a, &b, &mut stored).unwrap();
        assert_eq!(stored, [value("kind", "dnat"), value("ports", "443")]);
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
