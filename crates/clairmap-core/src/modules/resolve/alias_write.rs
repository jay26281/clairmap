//! 名称与旧 ID 别名按原所有者、出处投影（D150/D151）。只有名称出现在加密库 D 行。

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::entity::DecisionAliasBasis;
use clairmap_contracts::ontology::{IdScheme, Source};

use super::{
    publish::{Assignment, same_payload},
    replay::Replay,
};
use crate::infra::db::{Param, SqlError, Tx, enum_text};
use crate::infra::ids::HmacIds;
use crate::modules::extract::{self, GraphMention};
use crate::modules::parse;

struct NameAlias<'a> {
    id: &'a str,
    owner: &'a str,
    label: &'a str,
    mention: &'a str,
    provenance: Option<&'a str>,
    source: Source,
}

fn write(tx: &mut Tx<'_>, a: NameAlias<'_>, live: bool) -> Result<usize, SqlError> {
    let client = tx.client_id().to_owned();
    let hlc = tx.hlc_packed();
    let source = enum_text(&a.source).ok_or_else(|| SqlError::row_shape(0))?;
    tx.execute("INSERT INTO ers_alias(id,basis_entity_id,alias_kind,name,mention_id,provenance_id,source,created_by,created_hlc,deleted) \
         VALUES(?1,?2,'name',?3,?4,?5,?6,?7,?8,?9) ON CONFLICT(id) DO UPDATE SET name=excluded.name,\
         provenance_id=excluded.provenance_id,source=excluded.source,deleted=excluded.deleted,updated_by=?7,updated_hlc=?8 \
         WHERE ers_alias.basis_entity_id=?2 AND ers_alias.mention_id=?4 AND (ers_alias.name!=?3 OR ers_alias.provenance_id IS NOT ?5 \
         OR ers_alias.source!=?6 OR ers_alias.deleted!=?9)",
        &[a.id.into(),a.owner.into(),a.label.into(),a.mention.into(),a.provenance.into(),source.as_str().into(),client.as_str().into(),hlc.into(),(!live).into()])
}

fn retire(tx: &mut Tx<'_>, id: &str, owner: &str) -> Result<usize, SqlError> {
    let client = tx.client_id().to_owned();
    tx.execute("UPDATE ers_alias SET deleted=1,updated_by=?3,updated_hlc=?4 WHERE id=?1 AND basis_entity_id=?2 AND deleted=0",
        &[id.into(),owner.into(),client.as_str().into(),tx.hlc_packed().into()])
}

pub(in crate::modules) fn project_aliases(
    tx: &mut Tx<'_>,
    ids: &HmacIds,
    replay: &Replay,
    document: &str,
    mentions: &[GraphMention],
    assignments: &[Assignment],
) -> Result<usize, SqlError> {
    let mut count = 0;
    let mentions: BTreeMap<_, _> = mentions.iter().map(|m| (m.id.as_str(), m)).collect();
    let mut keep = BTreeSet::new();
    for a in assignments.iter().filter(|a| a.role == "direct") {
        let Some(m) = mentions.get(a.mention_id.as_str()) else {
            continue;
        };
        if m.entity_type.id_scheme() != IdScheme::Random
            || m.entity_type.is_secret()
            || m.raw.trim().is_empty()
        {
            continue;
        }
        let tag = ids
            .labelled("alias", &[a.basis_id.as_bytes(), b"name", m.id.as_bytes()])
            .map_err(|_| SqlError::row_shape(0))?;
        let id = format!("als_{}", crate::infra::db::hex_lower(&tag[..16]));
        if replay.aliases.contains_key(&id) {
            continue;
        }
        count += write(
            tx,
            NameAlias {
                id: &id,
                owner: &a.basis_id,
                label: &m.raw,
                mention: &m.id,
                provenance: None,
                source: m.source,
            },
            true,
        )?;
        keep.insert(id);
    }
    // 自动别名只跟着该文档的支持；不从原文反推另一文档的归属，也不压住独立的人工出处。
    let stale = tx.query_all(
        "SELECT DISTINCT a.id,a.basis_entity_id FROM ers_alias a JOIN ers_entity_mention s \
            ON s.mention_id=a.mention_id AND s.basis_entity_id=a.basis_entity_id \
            WHERE s.document_id=?1 AND a.source!='human' AND a.deleted=0 ORDER BY a.id LIMIT 8193",
        &[document.into()],
        |r| Ok((r.get_text(0)?, r.get_text(1)?)),
    )?;
    if stale.len() > 8192 {
        return Err(SqlError::row_shape(0));
    }
    for (id, owner) in stale {
        if !keep.contains(&id) && !replay.aliases.contains_key(&id) {
            count += retire(tx, &id, &owner)?;
        }
    }
    let generation = parse::extraction_ir(&tx.query_view(), document)?.map(|head| head.generation);
    for (id, a) in &replay.aliases {
        if let DecisionAliasBasis::Name {
            evidence,
            provenance_id,
        } = &a.basis
        {
            if evidence.document_id != document {
                continue;
            }
            if !a.present {
                count += retire(tx, id, &a.owner_entity_id)?;
                continue;
            }
            let Some(m) = extract::graph_mention(&tx.query_view(), &evidence.mention_id)? else {
                continue;
            };
            if evidence.document_id != m.document_id
                || m.retired
                || !(evidence.revision.hlc.pack().ok() == Some(m.revision)
                    && evidence.revision.client_id == m.revision_by
                    || generation == Some(evidence.generation) && same_payload(evidence, &m))
            {
                // 原载荷已不可核验，保留已存历史，不拿当前文本冒充旧出处。
                count += retire(tx, id, &a.owner_entity_id)?;
                continue;
            }
            count += write(
                tx,
                NameAlias {
                    id,
                    owner: &a.owner_entity_id,
                    label: &m.raw,
                    mention: &m.id,
                    provenance: provenance_id.as_deref(),
                    source: a.source,
                },
                true,
            )?;
        } else if let DecisionAliasBasis::LegacyId { legacy } = &a.basis {
            if !a.present {
                count += retire(tx, id, &a.owner_entity_id)?;
                continue;
            }
            let client = tx.client_id().to_owned();
            let source = enum_text(&a.source).ok_or_else(|| SqlError::row_shape(0))?;
            count+=tx.execute("INSERT INTO ers_alias(id,basis_entity_id,alias_kind,legacy_id,source,created_by,created_hlc) \
                 VALUES(?1,?2,'legacy_id',?3,?4,?5,?6) ON CONFLICT(id) DO UPDATE SET deleted=0,updated_by=?5,updated_hlc=?6 \
                 WHERE ers_alias.basis_entity_id=?2 AND ers_alias.legacy_id=?3 AND ers_alias.deleted=1",
                &[Param::from(id),(&a.owner_entity_id).into(),(&legacy.id).into(),source.as_str().into(),client.as_str().into(),tx.hlc_packed().into()])?;
        }
    }
    Ok(count)
}
