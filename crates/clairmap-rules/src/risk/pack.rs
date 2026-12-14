//! 风险包的包级与规则级校验，以及独立于抽取的规则集指纹。

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::ontology::{CANON_VERSION, EntityType as E, ONTOLOGY_REVISION};
use clairmap_contracts::riskpack::{
    Detector, RISK_PACK_VERSION, RiskList, RiskListKind, RiskPack, RiskRule,
};
use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::pack::{LoadLimits, PackOrigin, is_pack_id};

pub const BUILTIN_RISK_PACK: &str = include_str!("../../risk/clairmap.risk.toml");
pub const DETECTOR_REVISION: u32 = 3;
pub const CONFIDENCE_VERSION: &str = "finding-confidence-v1";
pub const SCORE_VERSION: &str = "risk-score-v1";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackProblem {
    TooLarge,
    Syntax,
    Schema,
    ReservedId,
    DuplicateId,
    Detector,
    Parameters,
    Subkinds,
    ListReference,
    Remediation,
}

/// 位置按规则下标表示，从 0 开始。错误不回传 TOML 解析器消息或原始字段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RiskPackIssue {
    pub code: PackProblem,
    pub rule_index: Option<usize>,
}

pub struct LoadedRiskPack {
    pack: RiskPack,
    lists: BTreeMap<String, RiskList>,
    content_digest: [u8; 32],
    pub issues: Vec<RiskPackIssue>,
}

impl LoadedRiskPack {
    pub fn id(&self) -> &str {
        &self.pack.id
    }

    pub fn rules(&self) -> &[RiskRule] {
        &self.pack.rules
    }

    pub(super) fn entries(&self, id: Option<&str>) -> &[String] {
        id.and_then(|id| self.lists.get(id))
            .map_or(&[], |list| list.entries.as_slice())
    }

    pub fn enabled(&self) -> bool {
        self.pack.enabled
    }
}

fn issue(code: PackProblem) -> RiskPackIssue {
    RiskPackIssue {
        code,
        rule_index: None,
    }
}

fn local_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
        })
}

fn bounded_text(text: &str, max: usize) -> bool {
    !text.trim().is_empty() && text.len() <= max && !text.chars().any(char::is_control)
}

fn version(text: &str) -> bool {
    let segments: Vec<_> = text.split('.').collect();
    segments.len() == 3
        && segments.iter().all(|part| {
            (part.len() == 1 || !part.starts_with('0'))
                && part.bytes().all(|b| b.is_ascii_digit())
                && part.parse::<u32>().is_ok()
        })
}

/// 调用方在传入 `Imported { signed: true }` 前验证签名。语法、头部和唯一键为包级校验，
/// 检测器与参数的错误只跳过该条规则。
pub fn load_risk_pack(text: &str, origin: PackOrigin) -> Result<LoadedRiskPack, RiskPackIssue> {
    if text.len() > LoadLimits::USER.max_pack_bytes {
        return Err(issue(PackProblem::TooLarge));
    }
    let mut raw: toml::Table = toml::from_str(text).map_err(|_| issue(PackProblem::Syntax))?;
    let Some(toml::Value::Array(rules)) = raw.insert("rules".into(), toml::Value::Array(vec![]))
    else {
        return Err(issue(PackProblem::Schema));
    };
    let mut pack: RiskPack = toml::Value::Table(raw)
        .try_into()
        .map_err(|_| issue(PackProblem::Schema))?;
    if pack.format_version != RISK_PACK_VERSION
        || !is_pack_id(&pack.id)
        || !version(&pack.version)
        || !bounded_text(&pack.name, 256)
        || rules.is_empty()
    {
        return Err(issue(PackProblem::Schema));
    }
    if pack.id.starts_with("clairmap.") && origin == (PackOrigin::Imported { signed: false }) {
        return Err(issue(PackProblem::ReservedId));
    }
    if rules.len() > LoadLimits::USER.max_rules || pack.lists.len() > 128 {
        return Err(issue(PackProblem::TooLarge));
    }
    let mut lists = BTreeMap::new();
    for list in std::mem::take(&mut pack.lists) {
        if !local_id(&list.id)
            || list.entries.is_empty()
            || list.entries.len() > 100_000
            || list
                .entries
                .iter()
                .any(|entry| !list_entry(list.kind, entry))
        {
            return Err(issue(PackProblem::Schema));
        }
        if lists.insert(list.id.clone(), list).is_some() {
            return Err(issue(PackProblem::DuplicateId));
        }
    }
    let mut names = BTreeSet::new();
    let mut issues = vec![];
    for (index, raw) in rules.into_iter().enumerate() {
        let Some(id) = raw
            .get("id")
            .and_then(toml::Value::as_str)
            .filter(|id| local_id(id))
        else {
            return Err(issue(PackProblem::Schema));
        };
        if !names.insert(id.to_owned()) {
            return Err(issue(PackProblem::DuplicateId));
        }
        let result = raw
            .get("detector")
            .cloned()
            .and_then(|detector| Detector::deserialize(detector).ok())
            .ok_or(PackProblem::Detector)
            .and_then(|_| RiskRule::deserialize(raw).map_err(|_| PackProblem::Schema))
            .and_then(|rule| {
                validate_rule(&rule, &lists)?;
                Ok(rule)
            });
        match result {
            Ok(rule) => pack.rules.push(rule),
            Err(code) => issues.push(RiskPackIssue {
                code,
                rule_index: Some(index),
            }),
        }
    }
    Ok(LoadedRiskPack {
        pack,
        lists,
        issues,
        content_digest: Sha256::digest(text).into(),
    })
}

use serde::Deserialize;

fn list_entry(kind: RiskListKind, entry: &str) -> bool {
    use RiskListKind::*;
    if !bounded_text(entry, 256) || entry.trim() != entry {
        return false;
    }
    match kind {
        DomainSuffix => is_pack_id(entry),
        DomainLabel => local_id(entry) && !entry.contains(['.', '_']),
        TrackingPath => entry.starts_with('/') && !entry.contains(['?', '#']),
        FixedOtp => entry.bytes().all(|b| b.is_ascii_digit()),
        KeyboardSequence => entry.is_ascii() && entry.len() >= 6,
        _ => true,
    }
}

pub(super) const SECRET_TYPES: &[E] = &[
    E::Credential,
    E::PrivateKey,
    E::AccessKey,
    E::ConnectionString,
    E::Webhook,
];
const REUSE_KINDS: &[&str] = &["password", "passphrase", "default_password", "device_local"];
const WEAK_KINDS: &[&str] = &["password", "otp", "default_password", "device_local"];

fn validate_rule(rule: &RiskRule, lists: &BTreeMap<String, RiskList>) -> Result<(), PackProblem> {
    use Detector::*;
    use RiskListKind::*;
    if rule.finding_type != rule.detector.finding_type() {
        return Err(PackProblem::Detector);
    }
    let p = &rule.params;
    let expected = match rule.detector {
        SecretExposure => ["types"].as_slice(),
        PasswordReuse | WeakPassword => &["credential_kinds"],
        BulkPii => &[
            "document_threshold",
            "project_multiplier",
            "identity_triples",
        ],
        HiddenSensitive => &["document_threshold"],
        BulkCredential => &["document_threshold", "critical_threshold"],
        _ => &[],
    };
    let fields = [
        ("types", p.types.is_some()),
        ("credential_kinds", p.credential_kinds.is_some()),
        ("document_threshold", p.document_threshold.is_some()),
        ("project_multiplier", p.project_multiplier.is_some()),
        ("identity_triples", p.identity_triples.is_some()),
        ("critical_threshold", p.critical_threshold.is_some()),
    ];
    let valid = match rule.detector {
        SecretExposure => p
            .types
            .as_ref()
            .is_some_and(|types| subset(types, SECRET_TYPES)),
        PasswordReuse | WeakPassword => p.credential_kinds.as_ref().is_some_and(|kinds| {
            let kinds: Vec<_> = kinds.iter().map(String::as_str).collect();
            subset(
                &kinds,
                if rule.detector == PasswordReuse {
                    REUSE_KINDS
                } else {
                    WEAK_KINDS
                },
            )
        }),
        BulkCredential => p.document_threshold < p.critical_threshold,
        _ => true,
    };
    if !valid
        || fields
            .iter()
            .any(|(field, present)| expected.contains(field) != *present)
        || [
            p.document_threshold,
            p.project_multiplier,
            p.identity_triples,
            p.critical_threshold,
        ]
        .contains(&Some(0))
    {
        return Err(PackProblem::Parameters);
    }
    let r = &rule.lists;
    let references = [
        (PrivilegedAccount, r.strong_names.as_deref(), AccountName),
        (PrivilegedAccount, r.product_names.as_deref(), AccountName),
        (PrivilegedAccount, r.name_parts.as_deref(), AccountPart),
        (PrivilegedAccount, r.admin_groups.as_deref(), AdminGroup),
        (WeakPassword, r.password_suffixes.as_deref(), PasswordSuffix),
        (
            WeakPassword,
            r.keyboard_sequences.as_deref(),
            KeyboardSequence,
        ),
        (WeakPassword, r.fixed_otps.as_deref(), FixedOtp),
        (ExternalReference, r.honeytokens.as_deref(), DomainSuffix),
        (ExternalReference, r.callbacks.as_deref(), DomainSuffix),
        (ExternalReference, r.callback_labels.as_deref(), DomainLabel),
        (ExternalReference, r.tracking_paths.as_deref(), TrackingPath),
    ];
    if references.iter().any(|(detector, key, kind)| {
        if *detector == rule.detector {
            !key.and_then(|id| lists.get(id))
                .is_some_and(|list| list.kind == *kind)
        } else {
            key.is_some()
        }
    }) {
        return Err(PackProblem::ListReference);
    }
    let expected = match rule.detector {
        SecretExposure => {
            "password file_password api_secret session_or_invite low_value_secret mnemonic private_key cloud_key access_key_id connection_string webhook token_in_url"
        }
        PasswordReuse => "cross_account suspected",
        PrivilegedAccount => "name_only with_target with_secret",
        WeakPassword => {
            "vendor_default documented_default equals_account dictionary org_name fixed_otp weak_pattern"
        }
        BulkPii => "low medium high critical",
        HiddenSensitive => "hidden_secret hidden_pii_sensitive hidden_pii_general metadata_only",
        ExternalReference => {
            "remote_template unc_path unc_path_internal pdf_launch external_image pdf_uri honeytoken_known honeytoken_heuristic oast_callback other"
        }
        HashExposure => "pass_the_hash fast_hash slow_hash unknown_hash",
        BulkCredential => "bulk critical",
    };
    let expected: BTreeSet<_> = expected.split_ascii_whitespace().collect();
    let actual: BTreeSet<_> = rule.subkinds.iter().map(|s| s.subkind.as_str()).collect();
    if expected != actual || actual.len() != rule.subkinds.len() {
        return Err(PackProblem::Subkinds);
    }
    if rule
        .subkinds
        .iter()
        .any(|s| !valid_remediation(&s.remediation))
    {
        return Err(PackProblem::Remediation);
    }
    Ok(())
}

fn subset<T: Ord>(actual: &[T], allowed: &[T]) -> bool {
    !actual.is_empty()
        && actual.iter().collect::<BTreeSet<_>>().len() == actual.len()
        && actual.iter().all(|value| allowed.contains(value))
}

fn valid_remediation(text: &str) -> bool {
    if !bounded_text(text, 4096) {
        return false;
    }
    let mut tail = text;
    while let Some(i) = tail.find(['{', '}']) {
        if !["{documents}", "{accounts}"].iter().any(|token| {
            if let Some(rest) = tail[i..].strip_prefix(token) {
                tail = rest;
                true
            } else {
                false
            }
        }) {
            return false;
        }
    }
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskDictionary {
    WeakPassword,
    InternalSuffix,
    PlatformOwned,
}

/// 字典摘要来自已生效的分层视图。同一种词典的各层可分别传入。
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct RiskDictionaryDigest {
    pub kind: RiskDictionary,
    pub id: String,
    pub layer: String,
    pub digest: [u8; 32],
}

/// 保存当前选择的包与停用规则。包内的状态开关也被纳入指纹。
pub fn risk_ruleset_fingerprint(
    packs: &[&LoadedRiskPack],
    disabled: &BTreeSet<String>,
    dictionaries: &[RiskDictionaryDigest],
) -> [u8; 32] {
    let mut packs: Vec<_> = packs
        .iter()
        .map(|pack| {
            let mut rules: Vec<_> = pack
                .rules()
                .iter()
                .map(|rule| {
                    (
                        rule.id.as_str(),
                        rule.enabled && !disabled.contains(&format!("{}/{}", pack.id(), rule.id)),
                    )
                })
                .collect();
            rules.sort_unstable();
            (
                pack.id(),
                pack.pack.version.as_str(),
                pack.content_digest,
                pack.enabled(),
                rules,
            )
        })
        .collect();
    packs.sort_unstable();
    let mut dictionaries = dictionaries.to_vec();
    dictionaries.sort_unstable();
    let mut input = serde_json::json!({
        "canon_version": CANON_VERSION,
        "confidence_version": CONFIDENCE_VERSION,
        "detector_revision": DETECTOR_REVISION,
        "dictionaries": dictionaries,
        "ontology_revision": ONTOLOGY_REVISION,
        "packs": packs,
        "score_version": SCORE_VERSION,
    });
    // JCS：键仅来自上述 ASCII 字段名，数值为安全整数，排序不依赖 serde_json 的键序特性。
    input.sort_all_objects();
    let bytes = serde_json::to_vec(&input).expect("风险指纹清单可序列化");
    Sha256::digest(bytes).into()
}
