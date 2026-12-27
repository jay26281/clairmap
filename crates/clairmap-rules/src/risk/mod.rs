//! 风险规则 v1（ADR-0053）。检测阶段只读一份项目事实快照，产出引用、计数与固定文本。

mod external;
mod facts;
mod graph;
mod pack;
mod secrets;
mod summaries;

pub use external::external_reference_key;
pub use facts::*;
pub use pack::*;
pub use summaries::{
    CountedValue, PiiMembers, PiiSummary, PiiTotals, counted_values, pii_profiles,
};

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::classify::Sensitivity;
use clairmap_contracts::common::Severity;
use clairmap_contracts::extract_cmd::ConfidenceBand;
use clairmap_contracts::finding::*;
use clairmap_contracts::ontology::{EntityType as E, Source};
use clairmap_contracts::riskpack::{Detector, RiskRule, RiskSubkind};

use self::facts::{Index, Mention};
use crate::engine::confidence::log_odds_score;
use crate::ids::hex_prefix;

pub const MAX_EVIDENCE: usize = 100_000;
pub const MAX_SAMPLES_PER_CATEGORY: usize = 20;
pub const FINDING_LABEL: &str = "finding";

/// 发现 ID 在调用方的项目密钥域内生成，签名器遵守带标签 ID 的分段规则。
pub type FindingHmac<'a, Error> = dyn Fn(&str, &[&[u8]]) -> Result<[u8; 32], Error> + 'a;

pub fn stable_finding_id<Error>(
    hmac: &FindingHmac<'_, Error>,
    kind: FindingType,
    anchor: AnchorKind,
    key: &str,
) -> Result<String, Error> {
    hmac(
        FINDING_LABEL,
        &[
            kind.as_str().as_bytes(),
            anchor.as_str().as_bytes(),
            key.as_bytes(),
        ],
    )
    .map(|digest| format!("fnd_{}", hex_prefix(&digest)))
}

#[derive(Clone)]
pub struct FindingDraft {
    pub id: String,
    pub aliases: Vec<String>,
    pub alias_anchors: BTreeMap<String, String>,
    pub canonical_entity: Option<String>,
    pub anchor: FindingAnchor,
    pub finding_type: FindingType,
    pub subkind: String,
    pub rule: String,
    pub severity: SeverityDetails,
    pub confidence: FindingConfidence,
    pub score: RiskScore,
    pub title: String,
    pub remediation: String,
    pub impact: Vec<ImpactRef>,
    pub evidence: Vec<FindingEvidence>,
    pub evidence_counts: Vec<EvidenceCount>,
    /// 截断展示证据前的全部资料归属，供增量排程定位锚点。
    pub documents: BTreeSet<String>,
    pub evidence_count: u64,
    pub document_count: u64,
    pub impact_count: u64,
    pub truncated: bool,
    pub model_only: bool,
    pub example_only: bool,
}

#[derive(Default)]
pub struct Detection {
    pub findings: Vec<FindingDraft>,
    /// 同一检测器每个被排除的候选锚点计一次。外链在归并前按结构引用计数。
    pub exclusions: ExclusionCounts,
    pub document_exclusions: BTreeMap<String, ExclusionCounts>,
    pub entity_exclusions: BTreeMap<String, ExclusionCounts>,
    pub scoped_exclusions: BTreeMap<String, Vec<ScopedExclusion>>,
}

pub type ExclusionCounts = BTreeMap<ExclusionReason, u64>;

pub struct ScopedExclusion {
    pub reason: ExclusionReason,
    pub documents: Vec<String>,
    pub entities: Vec<String>,
}

#[derive(Default)]
struct Candidate<'a> {
    subkind: &'static str,
    mentions: Vec<Mention<'a>>,
    evidence: Vec<FindingEvidence>,
    counts: Vec<EvidenceCount>,
    impact: Vec<ImpactRef>,
    prior: f32,
    signals: Vec<FindingSignal>,
    factors: Vec<SeverityFactor>,
    model_only: Option<bool>,
    example_only: bool,
}

impl<'a> Candidate<'a> {
    fn new(subkind: &'static str, mentions: Vec<Mention<'a>>) -> Self {
        Self {
            subkind,
            prior: mentions.iter().map(|m| m.confidence).fold(0.0, f32::max),
            mentions,
            ..Self::default()
        }
    }

    fn exposure(subkind: &'static str, mentions: Vec<Mention<'a>>, example_only: bool) -> Self {
        let mut candidate = Self::new(subkind, mentions);
        candidate.example_only = example_only;
        candidate
    }
}

enum Key<'a> {
    Entity(BTreeSet<&'a str>),
    Mention(&'a str),
    Document(&'a str),
    Project,
    Target(String),
}

struct RuleContext<'a, 'ctx, Error> {
    index: &'ctx Index<'a>,
    pack: &'ctx LoadedRiskPack,
    rule: &'ctx RiskRule,
    hmac: &'ctx FindingHmac<'ctx, Error>,
    output: &'ctx mut Detection,
}

impl<'a, Error> RuleContext<'a, '_, Error> {
    fn exclude(&mut self, reason: ExclusionReason) {
        self.record_exclusion(
            "project_pii".into(),
            reason,
            BTreeSet::new(),
            BTreeSet::new(),
        );
    }

    fn exclude_at(&mut self, reason: ExclusionReason, document: &str, entity: Option<&str>) {
        self.record_exclusion(
            format!("d:{document}"),
            reason,
            BTreeSet::from([document]),
            entity.into_iter().collect(),
        );
    }

    fn exclude_mentions(&mut self, reason: ExclusionReason, mentions: &[Mention<'a>]) {
        let docs: BTreeSet<_> = mentions.iter().map(|m| m.document).collect();
        let entities: BTreeSet<_> = mentions
            .iter()
            .filter_map(|m| m.basis_entity)
            .map(|id| self.index.canonical(id))
            .collect();
        let document_rule = matches!(
            self.rule.detector,
            Detector::BulkPii | Detector::BulkCredential | Detector::HiddenSensitive
        );
        let scope = if !document_rule && let Some(id) = entities.first() {
            format!("e:{id}")
        } else if let Some(doc) = docs.first() {
            format!("d:{doc}")
        } else {
            return;
        };
        self.record_exclusion(scope, reason, docs, entities);
    }

    fn record_exclusion(
        &mut self,
        scope: String,
        reason: ExclusionReason,
        docs: BTreeSet<&str>,
        entities: BTreeSet<&str>,
    ) {
        *self.output.exclusions.entry(reason).or_default() += 1;
        for doc in &docs {
            *self
                .output
                .document_exclusions
                .entry((*doc).into())
                .or_default()
                .entry(reason)
                .or_default() += 1;
        }
        for entity in &entities {
            *self
                .output
                .entity_exclusions
                .entry((*entity).into())
                .or_default()
                .entry(reason)
                .or_default() += 1;
        }
        self.output
            .scoped_exclusions
            .entry(scope)
            .or_default()
            .push(ScopedExclusion {
                reason,
                documents: docs.into_iter().map(str::to_owned).collect(),
                entities: entities.into_iter().map(str::to_owned).collect(),
            });
    }

    fn eligible(&mut self, mentions: &[Mention<'a>]) -> Vec<Mention<'a>> {
        let eligible: Vec<_> = mentions
            .iter()
            .copied()
            .filter(|m| self.index.qualified(m))
            .collect();
        if eligible.is_empty() && !mentions.is_empty() {
            let active: Vec<_> = mentions
                .iter()
                .filter(|m| self.index.state_allows(m))
                .collect();
            if !active.is_empty() && active.iter().all(|m| m.example()) {
                self.exclude_mentions(ExclusionReason::ExampleOnly, mentions);
            } else if active.is_empty() {
                self.exclude_mentions(ExclusionReason::Rejected, mentions);
            }
        }
        eligible
    }

    fn exposure_support(&mut self, mentions: &[Mention<'a>]) -> (Vec<Mention<'a>>, bool) {
        let qualified = mentions
            .iter()
            .copied()
            .filter(|m| self.index.qualified(m))
            .collect::<Vec<_>>();
        if !qualified.is_empty() {
            return (qualified, false);
        }
        let examples = mentions
            .iter()
            .copied()
            .filter(|m| m.example() && self.index.usable(m))
            .collect::<Vec<_>>();
        if examples.is_empty() && mentions.iter().all(|m| !self.index.state_allows(m)) {
            self.exclude_mentions(ExclusionReason::Rejected, mentions);
        }
        (examples, true)
    }

    fn subkind(&self, name: &str) -> Option<&RiskSubkind> {
        self.rule
            .subkinds
            .iter()
            .find(|subkind| subkind.subkind == name)
    }

    fn emit(&mut self, key: Key<'a>, mut candidate: Candidate<'a>) -> Result<(), Error> {
        let Some(subkind) = self.subkind(candidate.subkind) else {
            return Ok(());
        };
        let kind = self.rule.finding_type;
        let (anchor_kind, keys): (_, Vec<_>) = match key {
            Key::Entity(ids) => (
                AnchorKind::Entity,
                ids.into_iter().map(str::to_owned).collect(),
            ),
            Key::Mention(id) => (AnchorKind::Mention, vec![id.into()]),
            Key::Document(id) => (AnchorKind::Document, vec![id.into()]),
            Key::Project => (AnchorKind::Project, vec!["pii".into()]),
            Key::Target(key) => (AnchorKind::Target, vec![key]),
        };
        let mut ids = keys
            .into_iter()
            .map(|key| Ok((stable_finding_id(self.hmac, kind, anchor_kind, &key)?, key)))
            .collect::<Result<Vec<_>, Error>>()?;
        ids.sort_unstable();
        let mut ids = ids.into_iter();
        let Some((id, key)) = ids.next() else {
            return Ok(());
        };
        let alias_anchors: BTreeMap<_, _> = ids.collect();
        let aliases = alias_anchors.keys().cloned().collect();
        let canonical_entity = (anchor_kind == AnchorKind::Entity)
            .then(|| {
                self.index
                    .entity(&key)
                    .map(|entity| entity.canonical_id.to_owned())
            })
            .flatten();
        let anchor = FindingAnchor {
            kind: anchor_kind,
            key,
        };

        let model_only = candidate.model_only.unwrap_or_else(|| {
            !candidate.mentions.is_empty()
                && candidate.mentions.iter().all(|m| m.source == Source::Model)
        });
        let role = match kind {
            FindingType::SensitiveHiddenContent => EvidenceRole::Location,
            _ => EvidenceRole::Subject,
        };
        candidate
            .evidence
            .extend(candidate.mentions.into_iter().map(|m| m.evidence(role)));
        candidate
            .evidence
            .sort_unstable_by(|a, b| evidence_key(a).cmp(&evidence_key(b)));
        candidate
            .evidence
            .dedup_by(|a, b| evidence_key(a) == evidence_key(b));
        candidate
            .impact
            .sort_unstable_by(|a, b| (&a.id, a.role).cmp(&(&b.id, b.role)));
        candidate
            .impact
            .dedup_by(|a, b| a.id == b.id && a.role == b.role);
        let documents: BTreeSet<_> = candidate
            .evidence
            .iter()
            .filter_map(evidence_document)
            .chain(candidate.counts.iter().map(|c| c.document_id.as_str()))
            .chain(
                candidate
                    .impact
                    .iter()
                    .filter(|i| i.role == ImpactRole::Document)
                    .map(|i| i.id.as_str()),
            )
            .collect();
        let document_count = documents.len() as u64;
        let impact_count = candidate
            .impact
            .iter()
            .filter(|i| i.client_asset && i.entity_type.is_some())
            .count() as u64;
        let accounts = candidate
            .impact
            .iter()
            .filter(|i| i.client_asset && i.role == ImpactRole::Account)
            .count();
        if candidate.example_only {
            candidate.factors.push(SeverityFactor::ExampleValue);
            candidate.prior = candidate.prior.min(0.30);
            candidate.signals.clear();
        }
        let severity = severity_details(kind, subkind.severity, candidate.factors);
        let confidence = confidence_details(candidate.prior, candidate.signals);
        let score = score(
            self.index,
            &candidate.impact,
            &anchor,
            &documents,
            severity.level,
            confidence.score,
        );
        let documents = documents.into_iter().map(str::to_owned).collect();
        let evidence_count = candidate.evidence.len() as u64;
        candidate.evidence.truncate(MAX_EVIDENCE);
        let remediation = subkind
            .remediation
            .replace("{documents}", &document_count.to_string())
            .replace("{accounts}", &accounts.to_string());
        self.output.findings.push(FindingDraft {
            id,
            aliases,
            alias_anchors,
            canonical_entity,
            anchor,
            finding_type: kind,
            subkind: subkind.subkind.clone(),
            rule: format!("{}/{}", self.pack.id(), self.rule.id),
            severity,
            confidence,
            score,
            title: format!(
                "{}（{} 份资料、{} 个账号）",
                title(kind),
                document_count,
                accounts
            ),
            remediation,
            impact: candidate.impact,
            evidence: candidate.evidence,
            evidence_counts: candidate.counts,
            documents,
            evidence_count,
            document_count,
            impact_count,
            truncated: evidence_count > MAX_EVIDENCE as u64,
            model_only,
            example_only: candidate.example_only,
        });
        Ok(())
    }
}

fn evidence_document(item: &FindingEvidence) -> Option<&str> {
    match &item.reference {
        EvidenceRef::Mention { document_id, .. }
        | EvidenceRef::Document { document_id }
        | EvidenceRef::ExternalReference { document_id, .. } => Some(document_id),
        EvidenceRef::Relation { .. } => None,
    }
}

fn evidence_key(item: &FindingEvidence) -> (EvidenceRole, u8, &str, &str, &str, u32, u32, u8) {
    use EvidenceRef::*;
    match &item.reference {
        Mention {
            mention_id,
            document_id,
            block_id,
            span,
            ..
        } => (
            item.role,
            0,
            document_id,
            mention_id,
            block_id,
            span.start,
            span.end,
            0,
        ),
        Relation { relation_id } => (item.role, 1, "", relation_id, "", 0, 0, 0),
        ExternalReference {
            document_id,
            ref_kind,
            target_key,
            block_id: _,
        } => (
            item.role,
            2,
            document_id,
            target_key,
            "",
            0,
            0,
            *ref_kind as u8,
        ),
        Document { document_id } => (item.role, 3, document_id, "", "", 0, 0, 0),
    }
}

fn title(kind: FindingType) -> &'static str {
    use FindingType::*;
    match kind {
        PlaintextCredential => "明文凭据暴露",
        PasswordReuse => "口令复用",
        PrivilegedAccountExposure => "高权限账号暴露",
        DefaultOrWeakPassword => "默认或弱口令",
        BulkPiiExposure => "大量个人信息暴露",
        SensitiveHiddenContent => "隐藏内容含敏感信息",
        ExternalReferenceHoneytoken => "外链或蜜标",
        PasswordHashExposure => "口令哈希暴露",
        BulkCredentialExposure => "凭据集中存放",
    }
}

fn severity_details(
    kind: FindingType,
    base: Severity,
    mut codes: Vec<SeverityFactor>,
) -> SeverityDetails {
    use SeverityFactor::*;
    codes.sort_unstable();
    codes.dedup();
    let levels = [
        Severity::Info,
        Severity::Low,
        Severity::Medium,
        Severity::High,
        Severity::Critical,
    ];
    let mut up = 0;
    let mut down = 0;
    let tester = codes.contains(&TesterParty);
    let example = codes.contains(&ExampleValue);
    let mut factors = Vec::with_capacity(codes.len());
    for factor in codes {
        let delta = match factor {
            TestEnvironment | EncryptedKey | ExampleValue => -1,
            TesterParty => continue,
            PrivilegedAccount
                if kind == FindingType::DefaultOrWeakPassword && base == Severity::Medium =>
            {
                2
            }
            _ => 1,
        };
        if example && delta > 0 {
            continue;
        }
        up += delta.max(0);
        down += delta.min(0);
        factors.push(SeverityAdjustment { factor, delta });
    }
    let adjusted = (base as i32 + i32::from(up.min(2) + down)).clamp(0, 4);
    let level = if tester {
        factors.push(SeverityAdjustment {
            factor: TesterParty,
            delta: -(adjusted as i8),
        });
        Severity::Info
    } else {
        levels[adjusted as usize]
    };
    SeverityDetails {
        base,
        level,
        factors,
    }
}

fn confidence_details(prior: f32, mut signals: Vec<FindingSignal>) -> FindingConfidence {
    use FindingSignal::*;
    signals.sort_unstable();
    signals.dedup();
    let demonstrated_weakness = signals.iter().any(|signal| {
        matches!(
            signal,
            VendorDefault | DocumentedDefault | EqualsAccount | Dictionary | OrgName | FixedOtp
        )
    });
    let signals: Vec<_> = signals
        .into_iter()
        .map(|signal| {
            let delta = match signal {
                BoundAccount | NameProduct | BoundSecret => 0.30,
                RecordTarget => 0.15,
                MultiDocument => 0.20,
                NameStrong => 0.50,
                NamePattern => -0.50,
                PrivilegedAttr => 0.80,
                AdminGroup => 0.60,
                ReuseCrossAccount => 0.40,
                ReuseSuspected => -1.50,
                WeakPattern if !demonstrated_weakness => -1.0,
                IndicatorHeuristic => -2.0,
                _ => 0.0,
            };
            SignalContribution { signal, delta }
        })
        .collect();
    let delta: f32 = signals.iter().map(|s| s.delta).sum();
    let score = if delta == 0.0 {
        prior
    } else {
        log_odds_score(prior, delta)
    };
    FindingConfidence {
        version: CONFIDENCE_VERSION.into(),
        prior,
        score,
        band: ConfidenceBand::of(score),
        signals,
    }
}

fn score(
    index: &Index<'_>,
    impact: &[ImpactRef],
    anchor: &FindingAnchor,
    documents: &BTreeSet<&str>,
    severity: Severity,
    confidence: f32,
) -> RiskScore {
    let system = impact
        .iter()
        .filter(|i| i.client_asset && i.entity_type == Some(E::BusinessSystem))
        .filter_map(|i| {
            facts::attr(index.entity(&i.id)?.attributes, "importance")?
                .parse::<u8>()
                .ok()
        })
        .filter(|value| (1..=5).contains(value))
        .max();
    let sensitivity = || {
        documents
            .iter()
            .filter_map(|id| match index.documents.get(id)?.sensitivity? {
                Sensitivity::Core => Some(5),
                Sensitivity::Important => Some(4),
                Sensitivity::Normal => Some(3),
                _ => None,
            })
            .max()
    };
    let (importance, importance_source) = if let Some(importance) = system {
        (importance, ImportanceSource::BusinessSystem)
    } else if matches!(anchor.kind, AnchorKind::Document | AnchorKind::Project)
        && let Some(importance) = sensitivity()
    {
        (importance, ImportanceSource::DocumentSensitivity)
    } else {
        (3, ImportanceSource::Default)
    };
    let importance_factor = [0.8, 0.9, 1.0, 1.1, 1.2][usize::from(importance - 1)];
    let severity_weight = [0.5, 2.5, 5.0, 7.5, 10.0][severity as usize];
    let score =
        ((severity_weight * confidence * importance_factor).min(10.0) * 10.0).round() / 10.0;
    RiskScore {
        version: SCORE_VERSION.into(),
        score,
        severity_weight,
        confidence,
        importance,
        importance_factor,
        importance_source,
    }
}

/// 用选定包的生效规则分析一份事实快照。禁用项采用完全限定的 `包 ID/规则 ID`。
pub fn detect<Error>(
    pack: &LoadedRiskPack,
    facts: Facts<'_>,
    disabled: &BTreeSet<String>,
    hmac: &FindingHmac<'_, Error>,
) -> Result<Detection, Error> {
    detect_facts(pack, facts, disabled, hmac, true)
}

/// 核心逐批分析文档和锚点；项目级个人信息由已持久化的成员关系单独归并。
pub fn detect_scoped<Error>(
    pack: &LoadedRiskPack,
    facts: Facts<'_>,
    disabled: &BTreeSet<String>,
    hmac: &FindingHmac<'_, Error>,
) -> Result<Detection, Error> {
    detect_facts(pack, facts, disabled, hmac, false)
}

pub fn detect_project_pii<Error>(
    pack: &LoadedRiskPack,
    disabled: &BTreeSet<String>,
    hmac: &FindingHmac<'_, Error>,
    total: &PiiTotals,
    mut profiles: impl FnMut() -> Result<Vec<PiiSummary>, Error>,
) -> Result<Detection, Error> {
    let mut output = Detection::default();
    let index = Index::new(Facts::default());
    for rule in pack.rules().iter().filter(|rule| {
        pack.enabled()
            && rule.enabled
            && rule.detector == Detector::BulkPii
            && !disabled.contains(&format!("{}/{}", pack.id(), rule.id))
    }) {
        summaries::materialized_pii(
            &mut RuleContext {
                index: &index,
                pack,
                rule,
                hmac,
                output: &mut output,
            },
            total,
            &mut profiles,
        )?;
    }
    Ok(output)
}

fn detect_facts<Error>(
    pack: &LoadedRiskPack,
    facts: Facts<'_>,
    disabled: &BTreeSet<String>,
    hmac: &FindingHmac<'_, Error>,
    project_summary: bool,
) -> Result<Detection, Error> {
    let mut output = Detection::default();
    if !pack.enabled() {
        return Ok(output);
    }
    let index = Index::new(facts);
    let active: Vec<_> = pack
        .rules()
        .iter()
        .filter(|rule| rule.enabled && !disabled.contains(&format!("{}/{}", pack.id(), rule.id)))
        .collect();
    // 弱口令只判断一次。复用检测器及其分组只接触实体 ID 和已经算好的判断。
    let privileged = graph::privileged_accounts(&index, pack, active.iter().copied());
    let mut weak = BTreeSet::new();
    for rule in active
        .iter()
        .filter(|r| r.detector == Detector::WeakPassword)
    {
        let mut context = RuleContext {
            index: &index,
            pack,
            rule,
            hmac,
            output: &mut output,
        };
        weak.extend(secrets::weak_password(&mut context, &privileged)?);
    }
    for rule in active {
        let mut context = RuleContext {
            index: &index,
            pack,
            rule,
            hmac,
            output: &mut output,
        };
        match rule.detector {
            Detector::SecretExposure => secrets::secret_exposure(&mut context, &privileged, &weak)?,
            Detector::PasswordReuse => secrets::password_reuse(&mut context, &privileged, &weak)?,
            Detector::PrivilegedAccount => {
                secrets::privileged_account(&mut context, &privileged, &weak)?
            }
            Detector::WeakPassword => {}
            Detector::BulkPii => summaries::bulk_pii(&mut context, project_summary)?,
            Detector::HiddenSensitive => summaries::hidden_sensitive(&mut context, &privileged)?,
            Detector::ExternalReference => external::external_reference(&mut context)?,
            Detector::HashExposure => secrets::hash_exposure(&mut context, &privileged)?,
            Detector::BulkCredential => summaries::bulk_credential(&mut context)?,
        }
    }
    output
        .findings
        .sort_unstable_by(|a, b| (&a.id, &a.rule).cmp(&(&b.id, &b.rule)));
    Ok(output)
}

/// 资料的风险依赖反查键。相同值沿规范实体 ID 归并，结构引用和口令词干仅存 HMAC。
pub fn input_keys<Error>(
    facts: Facts<'_>,
    hmac: &FindingHmac<'_, Error>,
) -> Result<BTreeMap<String, BTreeSet<String>>, Error> {
    let index = facts::Index::new(facts);
    let mut output = BTreeMap::<String, BTreeSet<String>>::new();
    for mention in facts.mentions {
        use clairmap_contracts::ontology::EntityType as E;
        let keys = output.entry(mention.document.into()).or_default();
        let id = index.canonical(facts::entity_key(mention));
        if graph::is_secret(mention.kind)
            || matches!(
                mention.kind,
                E::Account
                    | E::Phone
                    | E::Email
                    | E::IdCard
                    | E::BankCard
                    | E::IdDocument
                    | E::FinancialAccount
                    | E::SocialAccount
            )
        {
            keys.insert(format!("e:{id}"));
        }
        if matches!(
            mention.kind,
            E::IdCard
                | E::BankCard
                | E::IdDocument
                | E::FinancialAccount
                | E::Phone
                | E::Email
                | E::SocialAccount
                | E::Person
        ) {
            keys.insert("project_pii".into());
        }
        if let Some(entity) = index.entity(facts::entity_key(mention)) {
            if entity.kind == E::Organization
                && let Some(value) = entity.value
            {
                if let Some(key) = secrets::organization_key(hmac, value)? {
                    keys.insert(key);
                }
            } else if entity.kind == E::Credential
                && let Some(value) = facts
                    .password
                    .and_then(|passwords| passwords.password(entity.basis_id))
            {
                for stem in secrets::organization_stems(value) {
                    if let Some(key) = secrets::organization_key(hmac, stem)? {
                        keys.insert(key);
                    }
                }
            }
        }
        if let Some(key) = external::mention_target_key(&index, mention, hmac)? {
            keys.insert(format!("e:{id}"));
            keys.insert(format!("t:{key}"));
        }
    }
    for reference in facts.external_refs {
        let key = external::input_target_key(
            hmac,
            reference.document,
            Some(reference.kind),
            reference.target,
        )?;
        output
            .entry(reference.document.into())
            .or_default()
            .insert(format!("t:{key}"));
    }
    for relation in facts.relations {
        for doc in relation.documents {
            let keys = output.entry((*doc).into()).or_default();
            for endpoint in [relation.from, relation.to] {
                keys.insert(format!("e:{}", index.canonical(endpoint)));
            }
        }
    }
    Ok(output)
}

#[cfg(test)]
mod tests;
