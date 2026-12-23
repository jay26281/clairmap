//! 人工登记的实体现在靠哪几份资料活着、少了哪几份会失效（EXT-010、NTE-003）。
//!
//! 登记冻结的是当时那一代的证据。资料重新解析换了代次，同一处就要重新登记；事前的提示、
//! 事后的回执与“还没补做”的状态都从这里取数，不各算各的。

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::entity::ProjectionState;
use clairmap_contracts::ontology::Status;
use clairmap_contracts::registered::ImpactKind;

use super::intent::{EntityDecisionError, Recovery};
use super::manual::{load_replay, recovery};
use super::read::{ReadResult, Snapshot};
use crate::infra::crypto::keystore::ClientIdentity;
use crate::infra::db::{Query, SqlError, parse_enum};
use crate::modules::{extract, parse};

/// 一处登记还活着的证据。
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct RegisteredSupport {
    pub(crate) document: String,
    /// 登记时的实体。
    pub(crate) basis: String,
    /// 它现在归的实体（合并、拆分之后）。
    pub(crate) entity: String,
    mention: String,
    /// 登记时证据所在的代次。
    generation: i64,
}

/// 受影响的一个实体；同一次操作里跨几份资料的只算一个。
pub(crate) struct Impact {
    pub(crate) entity: String,
    pub(crate) name: Option<String>,
    pub(crate) state: Status,
    pub(crate) kind: ImpactKind,
    pub(crate) documents: BTreeSet<String>,
    /// 失去证据的各处登记。
    pub(crate) registrations: BTreeSet<String>,
    /// 有证据是文字识别读出来的。
    pub(crate) from_ocr: bool,
}

/// 从登记的决定出发，不扫全项目的提及：后台状态每隔几秒就查一次。
const LIVE: &str = "SELECT s.document_id,s.basis_entity_id,s.effective_entity_id,s.mention_id,s.evidence_generation \
     FROM ers_decision d CROSS JOIN ers_entity_mention s ON s.basis_entity_id=d.target_entity_id \
     WHERE d.kind='create_soft' AND s.deleted=0 AND s.effective_entity_id IS NOT NULL";

fn support(row: &crate::infra::db::Row<'_>) -> Result<RegisteredSupport, SqlError> {
    Ok(RegisteredSupport {
        document: row.get_text(0)?,
        basis: row.get_text(1)?,
        entity: row.get_text(2)?,
        mention: row.get_text(3)?,
        generation: row.get_i64(4)?,
    })
}

/// 全项目还活着的登记。
pub(crate) fn live_registrations(
    view: &Query<'_>,
) -> Result<BTreeSet<RegisteredSupport>, SqlError> {
    // 还没建过图谱的库没有这两张表。
    if view.query_i64(
        "SELECT count(*) FROM sqlite_schema WHERE type='table' AND name IN ('ers_decision','ers_entity_mention')",
        &[],
    )? != 2
    {
        return Ok(BTreeSet::new());
    }
    Ok(view.query_all(LIVE, &[], support)?.into_iter().collect())
}

/// 这份资料上还有没有活着的登记；与 [`live_registrations`] 同一个口径。
pub(crate) fn has_registrations(view: &Query<'_>, document: &str) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        &format!("SELECT EXISTS({LIVE} AND s.document_id=?1)"),
        &[document.into()],
    )? != 0)
}

/// 眼下还在、但已经定下要没的登记：资料有更新的一代在等着，或新一代已提交、图谱还没跟上。
/// 事前估计另一份资料时，它们不能再算“还有别的证据”。
pub(crate) fn already_going<'a>(
    view: &Query<'_>,
    live: impl IntoIterator<Item = &'a RegisteredSupport>,
) -> Result<BTreeSet<RegisteredSupport>, SqlError> {
    let mut documents = BTreeMap::<&str, Option<i64>>::new();
    let mut out = BTreeSet::new();
    for support in live {
        let document = support.document.as_str();
        if !documents.contains_key(document) {
            // `None`：整份都要换掉。
            let current = if parse::reparse_pending(view, document)?.is_some() {
                None
            } else {
                Some(parse::current_ir(view, document)?.map_or(0, |head| head.generation.into()))
            };
            documents.insert(document, current);
        }
        if documents[document].is_none_or(|current| support.generation < current) {
            out.insert(support.clone());
        }
    }
    Ok(out)
}

/// `lost` 这些登记没了以后，各实体是整个失效还是只少几份证据。`lost` 可以还活着（事前估计），也可以已经没了；
/// `going` 是别处已经定下要没的，只影响程度，不列进来。
pub(crate) fn impacts(
    view: &Query<'_>,
    lost: &BTreeSet<RegisteredSupport>,
    going: &BTreeSet<RegisteredSupport>,
) -> Result<Vec<Impact>, SqlError> {
    let mut grouped = BTreeMap::<String, Vec<&RegisteredSupport>>::new();
    for support in lost {
        // 发布之后规范编号可能变过，按现在的归属说话。
        let entity = view
            .query_opt(
                "SELECT canonical_id FROM ers_entity WHERE id=?1",
                &[support.entity.as_str().into()],
                |r| r.get_text(0),
            )?
            .unwrap_or_else(|| support.entity.clone());
        grouped.entry(entity).or_default().push(support);
    }
    let mut out = Vec::new();
    for (entity, supports) in grouped {
        let gone: BTreeSet<_> = supports
            .iter()
            .copied()
            .chain(going)
            .map(|s| (s.basis.as_str(), s.document.as_str()))
            .collect();
        let survives = view
            .query_all(
                "SELECT DISTINCT basis_entity_id,document_id FROM ers_entity_mention \
                 WHERE effective_entity_id=?1 AND deleted=0",
                &[entity.as_str().into()],
                |r| Ok((r.get_text(0)?, r.get_text(1)?)),
            )?
            .iter()
            .any(|(basis, document)| !gone.contains(&(basis.as_str(), document.as_str())));
        let (name, state) = view.query_row(
            "SELECT label,state FROM ers_entity WHERE id=?1",
            &[entity.as_str().into()],
            |r| Ok((r.get_opt_text(0)?, r.get_text(1)?)),
        )?;
        let mut from_ocr = false;
        for support in &supports {
            from_ocr |= match extract::graph_mention(view, &support.mention)? {
                Some(fact) => parse::block_from_ocr(view, &support.document, &fact.block_id)?,
                None => false,
            };
        }
        out.push(Impact {
            entity,
            name,
            state: parse_enum(&state).ok_or_else(|| SqlError::row_shape(1))?,
            kind: if survives {
                ImpactKind::Partial
            } else {
                ImpactKind::Retired
            },
            documents: supports.iter().map(|s| s.document.clone()).collect(),
            registrations: supports.iter().map(|s| s.basis.clone()).collect(),
            from_ocr,
        });
    }
    Ok(out)
}

/// 一个已经没有活证据的实体由哪几处人工登记（含拆分出来的一方）组成；还有活证据的为空。
fn retired_registrations(view: &Query<'_>, entity: &str) -> Result<Vec<String>, SqlError> {
    view.query_all(
        "SELECT id FROM ers_entity WHERE canonical_id=?1 AND identity_kind IN ('manual_soft','manual_partition') \
         AND NOT EXISTS(SELECT 1 FROM ers_entity_mention WHERE effective_entity_id=?1 AND deleted=0) \
         ORDER BY id LIMIT 50",
        &[entity.into()],
        |r| r.get_text(0),
    )
}

/// `entity show` 用：图谱已追平、实体已经失效时，各处登记怎么接回来。
pub(crate) fn retired_recoveries(
    snap: &Snapshot<'_, '_>,
    entity: &str,
    project: &str,
    signer: impl FnOnce() -> ReadResult<ClientIdentity>,
) -> ReadResult<Vec<Recovery>> {
    if snap.projection().state != ProjectionState::Current {
        return Ok(Vec::new());
    }
    let registrations = retired_registrations(snap.view, entity)?;
    if registrations.is_empty() {
        return Ok(Vec::new());
    }
    recoveries(snap.view, project, &signer()?, &registrations)
        .map(|found| found.into_values().collect())
        .map_err(|error| match error {
            EntityDecisionError::Sql(error) => error.into(),
            _ => SqlError::row_shape(0).into(),
        })
}

/// 失效的各处登记怎么接回来，与 `entity show`、决定被拒时的说法同一套。
pub(crate) fn recoveries<'a>(
    view: &Query<'_>,
    project: &str,
    signer: &ClientIdentity,
    registrations: impl IntoIterator<Item = &'a String>,
) -> Result<BTreeMap<String, Recovery>, EntityDecisionError> {
    let replay = load_replay(view, project, signer, &[])?;
    registrations
        .into_iter()
        .map(|id| {
            let basis = replay
                .identities
                .get(id)
                .ok_or(EntityDecisionError::Integrity)?;
            Ok((id.clone(), recovery(view, basis)?))
        })
        .collect()
}
