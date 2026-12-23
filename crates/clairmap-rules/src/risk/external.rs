//! 只分类已有的外部引用与地址。输入始终留在内存，输出只保留不透明的引用键。

use core::net::IpAddr;
use std::collections::{BTreeMap, BTreeSet};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};

use clairmap_contracts::finding::{
    EvidenceRef, EvidenceRole, ExclusionReason as X, FindingSignal, ImpactRole, SeverityFactor as F,
};
use clairmap_contracts::ir::ExternalRefKind as K;
use clairmap_contracts::ontology::{EntityType as E, Source};

use super::facts::{Entity, Index, Mention, attr, entity_key, evidence};
use super::graph::impact;
use super::{Candidate, FINDING_LABEL, Key, RuleContext, hex_prefix};

fn ref_code(kind: K) -> &'static str {
    match kind {
        K::RemoteTemplate => "remote_template",
        K::ExternalImage => "external_image",
        K::UncPath => "unc_path",
        K::Hyperlink => "hyperlink",
        K::PdfUri => "pdf_uri",
        K::PdfLaunch => "pdf_launch",
        K::Other => "other",
    }
}

fn mention_ref(value: &str) -> Option<K> {
    [
        K::RemoteTemplate,
        K::ExternalImage,
        K::UncPath,
        K::Hyperlink,
        K::PdfUri,
        K::PdfLaunch,
        K::Other,
    ]
    .into_iter()
    .find(|kind| ref_code(*kind) == value)
}

fn host(target: &str, kind: Option<K>) -> Option<String> {
    let unc = target.strip_prefix(r"\\").or_else(|| {
        (kind == Some(K::UncPath))
            .then(|| {
                target
                    .strip_prefix("//")
                    .or_else(|| target.strip_prefix("file://"))
            })
            .flatten()
    });
    if let Some(unc) = unc {
        let server = unc.split(['\\', '/']).next()?;
        return crate::canon::host_key(server).ok().or_else(|| {
            server
                .parse::<IpAddr>()
                .ok()
                .map(|ip| ip.to_string())
                .or_else(|| {
                    (!server.is_empty()
                        && server.len() <= 63
                        && server
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'-'))
                    .then(|| server.to_ascii_lowercase())
                })
        });
    }
    if kind.is_none() {
        if let Ok(host) = crate::canon::host_key(target) {
            return Some(host);
        }
    } else if !target.contains("://") {
        // 结构里的本地文件名或相对路径按资料与种类归并。
        return None;
    }
    let site = crate::canon::site_key(target).ok()?;
    if let Some(rest) = site.strip_prefix('[') {
        return rest.split_once(']').map(|(ip, _)| ip.to_owned());
    }
    site.split(':').next().map(str::to_owned)
}

fn domain_matches(host: &str, suffix: &str) -> bool {
    host == suffix
        || host
            .strip_suffix(suffix)
            .is_some_and(|left| left.ends_with('.'))
}

fn internal(index: &Index<'_>, host: &str) -> bool {
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => {
            ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_unspecified()
                || matches!(ip.octets(), [100, 64..=127, _, _])
        }
        Ok(IpAddr::V6(ip)) => {
            ip.is_unique_local()
                || ip.is_loopback()
                || ip.is_unicast_link_local()
                || ip.is_unspecified()
                || ip.to_ipv4_mapped().is_some_and(|ip| ip.is_private())
        }
        Err(_) => {
            !host.contains('.')
                || index
                    .facts
                    .dictionaries
                    .is_some_and(|d| d.internal_domain(host))
        }
    }
}

fn tracking(target: &str, paths: &[String]) -> bool {
    let Some((_, location)) = target.split_once("://") else {
        return false;
    };
    let Some(start) = location.find(['/', '?', '#']) else {
        return false;
    };
    let location = location[start..].split('#').next().unwrap_or_default();
    let (path, query) = location.split_once('?').unwrap_or((location, ""));
    paths.iter().any(|p| path.eq_ignore_ascii_case(p))
        || query
            .split('&')
            .filter_map(|field| field.split_once('=').map(|(_, value)| value))
            .any(|value| {
                value.len() >= 16
                    && value
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                    && value.bytes().collect::<BTreeSet<_>>().len() >= 8
                    && value.bytes().any(|b| b.is_ascii_alphabetic())
                    && value.bytes().any(|b| b.is_ascii_digit())
            })
}

struct Reference<'a> {
    document: &'a str,
    structural: Option<K>,
    block_id: Option<&'a str>,
    target: &'a str,
    entity: Option<Entity<'a>>,
    mention: Option<Mention<'a>>,
}

struct Classified {
    subkind: &'static str,
    prior: f32,
    factors: Vec<F>,
}

fn classify(
    context: &mut RuleContext<'_, '_, impl Sized>,
    reference: &Reference<'_>,
    host: Option<&str>,
) -> Option<Classified> {
    let party = reference.entity.and_then(|e| attr(e.attributes, "party"));
    let refs = &context.rule.lists;
    let known_honeytoken = host.is_some_and(|host| {
        context
            .pack
            .entries(refs.honeytokens.as_deref())
            .iter()
            .any(|suffix| domain_matches(host, suffix))
    });
    let callback = host.is_some_and(|host| {
        context
            .pack
            .entries(refs.callbacks.as_deref())
            .iter()
            .any(|suffix| domain_matches(host, suffix))
            || context
                .pack
                .entries(refs.callback_labels.as_deref())
                .iter()
                .any(|label| host.split('.').next() == Some(label.as_str()))
    });
    let platform_owned = reference
        .entity
        .is_some_and(|e| attr(e.attributes, "scope") == Some("platform_owned"))
        || host.is_some_and(|host| {
            context
                .index
                .facts
                .dictionaries
                .is_some_and(|d| d.platform_owned(host))
        });
    if platform_owned && matches!(reference.structural, Some(K::ExternalImage | K::Hyperlink)) {
        context.exclude_at(
            X::PlatformOwned,
            reference.document,
            reference.entity.map(|e| e.canonical_id),
        );
        return None;
    }
    let heuristic = matches!(
        reference.structural,
        Some(K::ExternalImage | K::RemoteTemplate)
    ) && tracking(
        reference.target,
        context.pack.entries(refs.tracking_paths.as_deref()),
    );
    let structural = match reference.structural {
        Some(K::RemoteTemplate) => Some(("remote_template", 0.95)),
        Some(K::UncPath) if host.is_some_and(|host| internal(context.index, host)) => {
            Some(("unc_path_internal", 0.90))
        }
        Some(K::UncPath) => Some(("unc_path", 0.90)),
        Some(K::PdfLaunch) => Some(("pdf_launch", 0.95)),
        Some(K::ExternalImage) => Some(("external_image", 0.90)),
        Some(K::PdfUri) => Some(("pdf_uri", 0.90)),
        Some(K::Other) => Some(("other", 0.90)),
        _ => None,
    };
    let prior = reference.mention.map_or(0.90, |m| m.confidence);
    let (subkind, prior) = [
        (known_honeytoken && reference.structural.is_some()).then_some(("honeytoken_known", 0.95)),
        structural,
        heuristic.then_some(("honeytoken_heuristic", 0.95)),
        callback.then_some(("oast_callback", prior)),
    ]
    .into_iter()
    .flatten()
    .max_by_key(|(name, _)| (context.subkind(name).map(|s| s.severity), priority(name)))?;
    let factors = match party {
        Some("attacker") => vec![F::AttackerParty],
        Some("tester") => vec![F::TesterParty],
        _ => vec![],
    };
    Some(Classified {
        subkind,
        prior,
        factors,
    })
}

fn priority(subkind: &str) -> u8 {
    match subkind {
        "honeytoken_known" => 3,
        "honeytoken_heuristic" => 2,
        "oast_callback" => 1,
        _ => 0,
    }
}

/// 用原始结构引用复核已存证据；与归并用的主机锚点分域。
pub fn external_reference_key<Error>(
    hmac: &super::FindingHmac<'_, Error>,
    kind: K,
    target: &str,
) -> Result<String, Error> {
    // 使用可逆编码分段，原地址即使含 0x00 也不会破坏 HMAC 分隔规则。
    let target = URL_SAFE_NO_PAD.encode(target.trim());
    let digest = hmac(
        FINDING_LABEL,
        &[b"reference", ref_code(kind).as_bytes(), target.as_bytes()],
    )?;
    Ok(hex_prefix(&digest))
}

fn target_key<Error>(
    hmac: &super::FindingHmac<'_, Error>,
    document: &str,
    structural: Option<K>,
    host: Option<&str>,
) -> Result<String, Error> {
    let digest = if let Some(host) = host {
        hmac(FINDING_LABEL, &[b"target", host.as_bytes()])?
    } else {
        hmac(
            FINDING_LABEL,
            &[
                b"target",
                b"document",
                document.as_bytes(),
                structural.map_or("other", ref_code).as_bytes(),
            ],
        )?
    };
    Ok(hex_prefix(&digest))
}

pub(super) fn input_target_key<Error>(
    hmac: &super::FindingHmac<'_, Error>,
    document: &str,
    structural: Option<K>,
    target: &str,
) -> Result<String, Error> {
    target_key(
        hmac,
        document,
        structural,
        host(target, structural).as_deref(),
    )
}

pub(super) fn mention_target_key<'a, Error>(
    index: &Index<'a>,
    mention: Mention<'a>,
    hmac: &super::FindingHmac<'_, Error>,
) -> Result<Option<String>, Error> {
    if !matches!(mention.kind, E::Url | E::Domain | E::FileShare) {
        return Ok(None);
    }
    let structural = index.property(mention, "ref_kind").and_then(mention_ref);
    if structural.is_none() && mention.kind == E::FileShare {
        return Ok(None);
    }
    mention
        .value
        .or_else(|| index.entity(entity_key(mention))?.value)
        .map(|value| input_target_key(hmac, mention.document, structural, value))
        .transpose()
}

type Group<'a> = (Candidate<'a>, bool);

fn collect<'a, Error>(
    context: &mut RuleContext<'a, '_, Error>,
    groups: &mut BTreeMap<String, Group<'a>>,
    reference: Reference<'a>,
) -> Result<(), Error> {
    let host = host(reference.target, reference.structural);
    let Some(value) = classify(context, &reference, host.as_deref()) else {
        return Ok(());
    };
    let key = target_key(
        context.hmac,
        reference.document,
        reference.structural,
        host.as_deref(),
    )?;
    let (candidate, structure) = groups.entry(key).or_default();
    let order = |subkind: &str| {
        (
            context.subkind(subkind).map(|s| s.severity),
            priority(subkind),
        )
    };
    if order(value.subkind) > order(candidate.subkind)
        || (order(value.subkind) == order(candidate.subkind)
            && (value.prior, value.subkind) > (candidate.prior, candidate.subkind))
    {
        candidate.subkind = value.subkind;
        candidate.prior = value.prior;
        candidate.signals = if value.subkind == "honeytoken_heuristic" {
            vec![FindingSignal::IndicatorHeuristic]
        } else {
            vec![]
        };
    }
    candidate.factors.extend(value.factors);
    if let Some(entity) = reference.entity {
        candidate.impact.push(impact(entity, ImpactRole::Target));
    }
    let mut item = if let Some(mention) = reference.mention {
        let model = mention.source == Source::Model;
        candidate.model_only = Some(candidate.model_only.unwrap_or(true) && model);
        mention.evidence(EvidenceRole::Location)
    } else {
        *structure = true;
        let kind = reference.structural.unwrap_or(K::Other);
        evidence(
            EvidenceRef::ExternalReference {
                document_id: reference.document.into(),
                ref_kind: kind,
                target_key: external_reference_key(context.hmac, kind, reference.target)?,
                block_id: reference.block_id.map(str::to_owned),
            },
            EvidenceRole::Location,
            Default::default(),
        )
    };
    item.subkind = Some(value.subkind.into());
    candidate.evidence.push(item);
    Ok(())
}

pub(super) fn external_reference<Error>(
    context: &mut RuleContext<'_, '_, Error>,
) -> Result<(), Error> {
    let index = context.index;
    let mut groups = BTreeMap::new();
    for reference in index.facts.external_refs {
        collect(
            context,
            &mut groups,
            Reference {
                document: reference.document,
                structural: Some(reference.kind),
                block_id: reference.block_id,
                target: reference.target,
                entity: reference.entity_id.and_then(|id| index.entity(id)),
                mention: None,
            },
        )?;
    }
    for (&(kind, _), all) in &index.grouped {
        if !matches!(kind, E::Url | E::Domain | E::FileShare) {
            continue;
        }
        let eligible = context.eligible(all);
        for mention in eligible {
            let entity = index.entity(entity_key(mention));
            let Some(target) = mention.value.or_else(|| entity.and_then(|e| e.value)) else {
                continue;
            };
            let structural = index.property(mention, "ref_kind").and_then(mention_ref);
            if structural.is_none() && kind == E::FileShare {
                continue;
            }
            collect(
                context,
                &mut groups,
                Reference {
                    document: mention.document,
                    structural,
                    block_id: Some(mention.block),
                    target,
                    entity,
                    mention: Some(mention),
                },
            )?;
        }
    }
    for (key, (mut candidate, structure)) in groups {
        if structure {
            candidate.model_only = Some(false);
        }
        context.emit(Key::Target(key), candidate)?;
    }
    Ok(())
}
