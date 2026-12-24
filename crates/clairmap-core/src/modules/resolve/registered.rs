//! 人工登记的实体现在靠哪几份资料活着、少了哪几份会失效（EXT-010、NTE-003）。
//!
//! 登记冻结的是当时那一代的证据。资料重新解析换了代次，同一处就要重新登记；事前的提示、
//! 事后的回执与“还没补做”的状态都从这里取数，不各算各的。

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::entity::{DecisionPayload, ProjectionState};
use clairmap_contracts::ingest::ReadAs;
use clairmap_contracts::ontology::Status;
use clairmap_contracts::registered::ImpactKind;

use super::intent::{EntityDecisionError, Recovery};
use super::manual::{load_replay, recovery};
use super::read::{ReadResult, Snapshot};
use super::{decision, decision_error};
use crate::infra::crypto::keystore::ClientIdentity;
use crate::infra::db::{Query, SqlError, parse_enum};
use crate::modules::{extract, ingest, parse};

/// 一条活着的证据。
#[derive(Clone)]
pub(crate) struct Support {
    pub(crate) document: String,
    /// 它归在哪个身份下：登记的、拆分出来的，或自动认出的。
    pub(crate) basis: String,
    /// 人工登记的，或拆分时搬过来的：换了代次一定接不上。其余是自动认出的，再认出来就回来。
    pub(crate) manual: bool,
    /// 自动认出靠的是模型。
    model: bool,
    mention: String,
    /// 证据所在的代次。
    generation: i64,
    /// 已经定下要换掉：资料有更新的一代在等着，或新一代已提交、图谱还没跟上。
    pub(crate) leaving: bool,
}

/// 有人工登记或拆分在里面的一个实体，连同它现在的全部证据：自动认出、合并进来的都算。
/// 登记自己已经没了、只靠别的证据活着的也在内，它同样会整个失效。
pub(crate) struct Person {
    pub(crate) entity: String,
    pub(crate) supports: Vec<Support>,
}

impl Person {
    fn on(&self, document: &str) -> impl Iterator<Item = &Support> {
        self.supports
            .iter()
            .filter(move |support| support.document == document)
    }
}

/// 一次要重新解析的几份，与重做的条件。
pub(crate) struct Redo<'a> {
    pub(crate) documents: &'a BTreeSet<String>,
    /// 要改成的读法；没有给就按资料存着的选择。换了读法，以前自动认出的不能指望再认出来。
    pub(crate) read_as: Option<ReadAs>,
    pub(crate) ocr_ready: bool,
}

/// 受影响的一个实体；同一次操作里跨几份资料的只算一个。
pub(crate) struct Impact {
    pub(crate) entity: String,
    pub(crate) name: Option<String>,
    pub(crate) state: Status,
    pub(crate) kind: ImpactKind,
    pub(crate) documents: BTreeSet<String>,
    /// 失去证据的各处登记（含拆分出来的一方）。
    pub(crate) registrations: BTreeSet<String>,
    /// 有证据是文字识别读出来的。
    pub(crate) from_ocr: bool,
    /// 可能失效的，再认出来要等模型重跑完。
    pub(crate) from_model: bool,
}

/// 从登记与拆分的决定出发，不扫全项目的提及：后台状态每隔几秒就查一次。
const PEOPLE: &str = "SELECT DISTINCT e.canonical_id FROM ers_decision d CROSS JOIN ers_entity e ON e.id=d.target_entity_id \
     WHERE d.kind IN ('create_soft','split')";

/// 只要在这份资料上有证据的。
const PEOPLE_ON: &str = "SELECT DISTINCT e.canonical_id FROM ers_entity_mention s JOIN ers_entity e ON e.id=s.effective_entity_id \
     WHERE s.document_id=?1 AND s.deleted=0 AND EXISTS(SELECT 1 FROM ers_entity m JOIN ers_decision d ON d.target_entity_id=m.id \
     WHERE m.canonical_id=e.canonical_id AND d.kind IN ('create_soft','split'))";

/// 有登记或拆分在里面、现在还活着的人。
pub(crate) struct People(Vec<Person>);

impl People {
    /// `document` 给了就只取在这份资料上有证据的；全部证据仍然给全。
    pub(crate) fn read(view: &Query<'_>, document: Option<&str>) -> Result<Self, SqlError> {
        // 还没建过图谱的库没有这几张表。
        if view.query_i64(
            "SELECT count(*) FROM sqlite_schema WHERE type='table' AND name IN ('ers_decision','ers_entity','ers_entity_mention')",
            &[],
        )? != 3
        {
            return Ok(Self(Vec::new()));
        }
        // 合并之后各成员的证据可能还记在旧编号下，按现在的归属收拢。
        let sql = format!(
            "SELECT p.canonical_id,s.document_id,coalesce(s.partition_entity_id,s.basis_entity_id),\
               s.partition_entity_id IS NOT NULL OR b.identity_kind='manual_soft',s.source,s.mention_id,s.evidence_generation \
             FROM ({}) p CROSS JOIN ers_entity m ON m.canonical_id=p.canonical_id \
             CROSS JOIN ers_entity_mention s ON s.effective_entity_id=m.id AND s.deleted=0 \
             JOIN ers_entity b ON b.id=s.basis_entity_id \
             ORDER BY 1,2,3,6",
            if document.is_some() {
                PEOPLE_ON
            } else {
                PEOPLE
            }
        );
        let params: Vec<_> = document.into_iter().map(Into::into).collect();
        let mut people = Vec::<Person>::new();
        for (entity, support) in view.query_all(&sql, &params, |row| {
            Ok((
                row.get_text(0)?,
                Support {
                    document: row.get_text(1)?,
                    basis: row.get_text(2)?,
                    manual: row.get_i64(3)? != 0,
                    model: row.get_text(4)? == "model",
                    mention: row.get_text(5)?,
                    generation: row.get_i64(6)?,
                    leaving: false,
                },
            ))
        })? {
            match people.last_mut() {
                Some(person) if person.entity == entity => person.supports.push(support),
                _ => people.push(Person {
                    entity,
                    supports: vec![support],
                }),
            }
        }
        Ok(Self(people))
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &Person> {
        self.0.iter()
    }

    /// 在这些资料上有证据的人的全部证据里，标出已经定下要换掉的；`None` 是全部。
    pub(crate) fn mark_leaving(
        &mut self,
        view: &Query<'_>,
        documents: Option<&BTreeSet<String>>,
    ) -> Result<(), SqlError> {
        let mut known = BTreeMap::<String, Option<i64>>::new();
        for person in &mut self.0 {
            if documents
                .is_some_and(|only| !person.supports.iter().any(|s| only.contains(&s.document)))
            {
                continue;
            }
            for support in &mut person.supports {
                let current = match known.get(&support.document) {
                    Some(current) => *current,
                    None => {
                        // `None`：整份都要换掉。
                        let current = if parse::reparse_pending(view, &support.document)?.is_some()
                        {
                            None
                        } else {
                            Some(
                                parse::current_ir(view, &support.document)?
                                    .map_or(0, |head| head.generation.into()),
                            )
                        };
                        known.insert(support.document.clone(), current);
                        current
                    }
                };
                support.leaving = current.is_none_or(|current| support.generation < current);
            }
        }
        Ok(())
    }

    /// 这份资料刚排上新的一代。
    pub(crate) fn leave(&mut self, document: &str) {
        for support in self.0.iter_mut().flat_map(|person| &mut person.supports) {
            support.leaving |= support.document == document;
        }
    }

    /// 只重做这一份，会不会有人失效或少了登记过的证据。先调用 [`People::mark_leaving`]。
    pub(crate) fn affected(&self, document: &str) -> bool {
        self.count_affected(document) > 0
    }

    pub(crate) fn count_affected(&self, document: &str) -> usize {
        let affected = |person: &&Person| {
            let mut on = person.on(document).peekable();
            on.peek().is_some()
                && (on.any(|support| support.manual)
                    || !person
                        .supports
                        .iter()
                        .any(|s| s.document != document && !s.leaving))
        };
        self.0.iter().filter(affected).count()
    }

    /// 拿掉这几份以后，剩下的证据全在等着换掉的资料上、随后会整个失效的人：编号与名字。先调用 [`People::mark_leaving`]。
    pub(crate) fn stranded(
        &self,
        view: &Query<'_>,
        documents: &BTreeSet<String>,
    ) -> Result<Vec<(String, Option<String>)>, SqlError> {
        let mut out = Vec::new();
        for person in &self.0 {
            let (gone, rest): (Vec<_>, Vec<_>) = person
                .supports
                .iter()
                .partition(|s| documents.contains(&s.document));
            if gone.iter().any(|s| !s.leaving) && !rest.is_empty() && rest.iter().all(|s| s.leaving)
            {
                out.push((person.entity.clone(), described(view, &person.entity)?.name));
            }
        }
        Ok(out)
    }

    /// 重做这几份以后各人怎样。规矩：做完整个失效的，这里一定写成“会”或“可能”失效。
    /// 所以要重做的、已经排着重做的资料上的证据，自动认出的也不算“还有别的”。
    pub(crate) fn forecast(
        &self,
        view: &Query<'_>,
        redo: &Redo<'_>,
    ) -> Result<Vec<Impact>, SqlError> {
        let mut out = Vec::new();
        // 证据是按哪种读法认出来的，和下一代要用的比；已经排着重做的别的资料也一样比。
        let mut readings = BTreeMap::<(String, i64), bool>::new();
        let mut reading_changes = |support: &Support| -> Result<bool, SqlError> {
            let key = (support.document.clone(), support.generation);
            if let Some(changes) = readings.get(&key) {
                return Ok(*changes);
            }
            let requested = redo
                .read_as
                .filter(|_| redo.documents.contains(&support.document));
            let next = ingest::next_reads_as_table(view, &support.document, requested)?;
            let generation =
                u32::try_from(support.generation).map_err(|_| SqlError::row_shape(6))?;
            let changes = next != parse::read_as::was_table(view, &support.document, generation)?;
            readings.insert(key, changes);
            Ok(changes)
        };
        for person in &self.0 {
            let (on, rest): (Vec<_>, Vec<_>) = person
                .supports
                .iter()
                .partition(|s| redo.documents.contains(&s.document));
            let stays = rest.iter().any(|s| !s.leaving);
            if on.is_empty() || (stays && !on.iter().any(|s| s.manual)) {
                continue;
            }
            let from_ocr = |support: &Support| -> Result<bool, SqlError> {
                Ok(match extract::graph_mention(view, &support.mention)? {
                    Some(fact) => parse::block_from_ocr(view, &support.document, &fact.block_id)?,
                    None => false,
                })
            };
            let mut read_by_ocr = false;
            for support in on.iter().filter(|s| s.manual) {
                read_by_ocr = read_by_ocr || from_ocr(support)?;
            }
            // 自动认出的能不能再认出来。
            let (mut again, mut from_model) = (false, false);
            if !stays {
                for support in on.iter().chain(&rest).filter(|s| !s.manual) {
                    if reading_changes(support)? {
                        continue;
                    }
                    let ocr = !redo.ocr_ready && from_ocr(support)?;
                    read_by_ocr |= ocr;
                    again |= !ocr;
                    from_model |= !ocr && support.model;
                }
            }
            let kind = match (stays, again) {
                (true, _) => ImpactKind::Partial,
                (false, true) => ImpactKind::Possible,
                (false, false) => ImpactKind::Retired,
            };
            out.push(Impact {
                kind,
                documents: on.iter().map(|s| s.document.clone()).collect(),
                registrations: on
                    .iter()
                    .filter(|s| s.manual)
                    .map(|s| s.basis.clone())
                    .collect(),
                from_ocr: read_by_ocr,
                from_model,
                ..described(view, &person.entity)?
            });
        }
        Ok(out)
    }
}

/// 名字与状态按现在的归属说；其余由调用处填。
fn described(view: &Query<'_>, entity: &str) -> Result<Impact, SqlError> {
    let (name, state) = view.query_row(
        "SELECT label,state FROM ers_entity WHERE id=?1",
        &[entity.into()],
        |r| Ok((r.get_opt_text(0)?, r.get_text(1)?)),
    )?;
    Ok(Impact {
        entity: entity.to_owned(),
        name,
        state: parse_enum(&state).ok_or_else(|| SqlError::row_shape(1))?,
        kind: ImpactKind::Retired,
        documents: BTreeSet::new(),
        registrations: BTreeSet::new(),
        from_ocr: false,
        from_model: false,
    })
}

/// 改这份资料的读法会不会影响到有登记的人；与事前名单同一个口径。
pub(crate) fn reparse_affects(view: &Query<'_>, document: &str) -> Result<bool, SqlError> {
    let mut people = People::read(view, Some(document))?;
    people.mark_leaving(view, None)?;
    Ok(people.affected(document))
}

/// 处理前后各读一次，按实际剩下的说：谁整个失效、谁少了登记过的证据。
/// 第二项是全部证据所在的资料都换了代、靠重新认出来还在的人数。
pub(crate) fn losses(view: &Query<'_>, before: &People) -> Result<(Vec<Impact>, u64), SqlError> {
    let after = People::read(view, None)?;
    let living: BTreeMap<_, _> = after.iter().map(|p| (p.entity.as_str(), p)).collect();
    let held: BTreeSet<_> = after
        .iter()
        .flat_map(|p| &p.supports)
        .filter(|s| s.manual)
        .map(|s| (s.basis.as_str(), s.document.as_str()))
        .collect();
    let mut out = BTreeMap::<String, Impact>::new();
    let mut kept = BTreeSet::new();
    let mut generations = BTreeMap::<String, i64>::new();
    // 证据是不是现在这一代的；图谱还停在旧的一代时不是。
    let mut current = |support: &Support| -> Result<bool, SqlError> {
        let newest = match generations.get(&support.document) {
            Some(newest) => *newest,
            None => {
                let newest = parse::current_ir(view, &support.document)?
                    .map_or(0, |head| head.generation.into());
                generations.insert(support.document.clone(), newest);
                newest
            }
        };
        Ok(support.generation >= newest)
    };
    for person in before.iter() {
        let lost: Vec<_> = person
            .supports
            .iter()
            .filter(|s| s.manual && !held.contains(&(s.basis.as_str(), s.document.as_str())))
            .collect();
        // 处理当中规范编号可能变过，按现在的归属说话。
        let entity = view
            .query_opt(
                "SELECT canonical_id FROM ers_entity WHERE id=?1",
                &[person.entity.as_str().into()],
                |r| r.get_text(0),
            )?
            .unwrap_or_else(|| person.entity.clone());
        let now = living.get(entity.as_str());
        let alive = now.is_some();
        if let Some(now) = now {
            let mut redone = true;
            for support in &person.supports {
                redone = redone && !current(support)?;
            }
            for support in &now.supports {
                redone = redone && current(support)?;
            }
            if redone {
                kept.insert(entity.clone());
            }
            if lost.is_empty() {
                continue;
            }
        }
        let documents: BTreeSet<_> = if alive {
            lost.iter().map(|s| s.document.clone()).collect()
        } else {
            person.supports.iter().map(|s| s.document.clone()).collect()
        };
        let registrations: BTreeSet<_> = if alive {
            lost.iter().map(|s| s.basis.clone()).collect()
        } else {
            retired_registrations(view, &entity)?.into_iter().collect()
        };
        match out.entry(entity) {
            std::collections::btree_map::Entry::Occupied(mut seen) => {
                seen.get_mut().documents.extend(documents);
                seen.get_mut().registrations.extend(registrations);
            }
            std::collections::btree_map::Entry::Vacant(slot) => {
                let impact = Impact {
                    kind: if alive {
                        ImpactKind::Partial
                    } else {
                        ImpactKind::Retired
                    },
                    documents,
                    registrations,
                    ..described(view, slot.key())?
                };
                slot.insert(impact);
            }
        }
    }
    Ok((out.into_values().collect(), kept.len() as u64))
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
    let mut known = load_replay(view, project, signer, &[])?.identities;
    let ids: Vec<_> = registrations.into_iter().collect();
    // 登记那处的内容在新的一代里变了样，这条登记暂时核对不上，重放结果里就没有它：按决定里记着的证据说。
    if ids.iter().any(|id| !known.contains_key(*id)) {
        let signed = decision::load(view, project, |client| {
            (client == signer.client_id()).then(|| signer.signing_public_key())
        })
        .map_err(decision_error)?;
        for item in &signed {
            if let DecisionPayload::CreateSoft { entity: born }
            | DecisionPayload::Split {
                new_entity: born, ..
            } = &item.envelope().payload
            {
                known.entry(born.id.clone()).or_insert_with(|| born.clone());
            }
        }
    }
    ids.into_iter()
        .map(|id| {
            let basis = known.get(id).ok_or(EntityDecisionError::Integrity)?;
            Ok((id.clone(), recovery(view, basis)?))
        })
        .collect()
}
