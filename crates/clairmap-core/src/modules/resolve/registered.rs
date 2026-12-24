//! 人工处理过的实体现在靠哪几份资料活着、少了哪几份会失效（EXT-010、NTE-003）。
//!
//! 登记冻结的是当时那一代的证据。资料重新解析换了代次，同一处就要重新登记；事前的提示、
//! 事后的回执与“还没补做”的状态都从这里取数，不各算各的。

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::entity::{DecisionPayload, ProjectionState};
use clairmap_contracts::ingest::ReadAs;
use clairmap_contracts::ontology::Status;
use clairmap_contracts::registered::{ImpactKind, LostDecision};

use super::intent::{EntityDecisionError, Recovery};
use super::manual::{load_replay, recovery};
use super::read::{ReadResult, Snapshot};
use super::{decision, decision_error};
use crate::infra::crypto::keystore::ClientIdentity;
use crate::infra::db::{Query, Row, SqlError, parse_enum};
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
    /// 现在没显示（规则停用等），内容没变，恢复以后重抽就能连同决定找回；重新解析以后就不能了。
    dormant: bool,
    /// 已经定下要换掉：资料有更新的一代在等着，或新一代已提交、图谱还没跟上。
    pub(crate) leaving: bool,
}

/// 人工处理过的一个实体，连同它现在的全部证据：自动认出、合并进来的都算。
/// 登记自己已经没了、只靠别的证据活着的也在内，它同样会整个失效。
pub(crate) struct Person {
    pub(crate) entity: String,
    pub(crate) supports: Vec<Support>,
    /// 编号按值固定，又只是确认、驳回过：多半会自动接上。只管显示。
    fixed: bool,
    /// 除了证据之外，做过的决定现在的样子；只在处理前后各读一次的时候填。
    standing: Standing,
}

/// 一个人身上的决定现在的样子。处理前后各读一次，对不上的就是没了。
#[derive(Default, Clone)]
struct Standing {
    state: String,
    /// 合在一起的基础身份。
    members: BTreeSet<String>,
    /// 人工加的别名。
    added: BTreeSet<String>,
    /// 没被撤掉的名字。
    names: BTreeSet<String>,
    /// 撤过别名。
    removed: bool,
    /// 还管用的候选选择，按决定编号。
    selected: BTreeSet<String>,
}

impl Person {
    fn on(&self, document: &str) -> impl Iterator<Item = &Support> {
        self.supports
            .iter()
            .filter(move |support| support.document == document)
    }
}

/// 撤下的证据按哪一代算“还在现行这一代上”。
#[derive(Clone, Copy)]
pub(crate) enum Current {
    /// 最新的解析结果：问要不要重新解析时用。
    Parsed,
    /// 图谱里的那一代：处理前后对照用。解析已经提交、图谱还没换代时，他还没被弄没。
    Published,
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
    /// 现在就没显示，恢复规则以后重抽能找回，重新解析以后就不能了。
    pub(crate) dormant: bool,
    /// 除了要重做的这几份，别处没有他的证据。
    pub(crate) only_here: bool,
    /// 编号按值固定，又只是确认、驳回过：多半会自动接上，名单里只给个数。
    pub(crate) fixed: bool,
    /// 人还在，做过的哪些决定没了。
    pub(crate) lost: Vec<LostDecision>,
}

/// 人工处理过的：登记、合并、拆分、不得合并、确认、驳回、加减别名、选定候选，决定里写到的每一方都算，不论类型。
/// 不判断谁的决定会自己回来：每次分出“不用列的”，都漏过人。
///
/// `fixed` 只管显示时归哪一段，分错了也不会漏列：编号按值固定（IP、手机号等），又只是确认、驳回过的为 1，多半会自动接上。
///
/// 索引列只记一个实体，其余的从决定原文里取。从决定出发，不扫全项目的提及。
const TOUCHED: &str = "touched(id,fixed) AS MATERIALIZED (SELECT id,min(fixed) FROM (\
     SELECT e.canonical_id id,d.kind IN ('confirm','reject') AND e.identity_kind='deterministic' \
         AND coalesce(e.normalized,'?doc:') NOT LIKE '?doc:%' fixed \
       FROM ers_decision d CROSS JOIN ers_entity e ON e.id=d.target_entity_id \
     UNION ALL SELECT e.canonical_id,d.kind IN ('confirm','reject') AND e.identity_kind='deterministic' \
         AND coalesce(e.normalized,'?doc:') NOT LIKE '?doc:%' \
       FROM ers_decision d CROSS JOIN json_tree(CAST(d.envelope_jcs AS TEXT)) j CROSS JOIN ers_entity e ON e.id=j.atom \
       WHERE d.kind IN ('merge','split','cannot_link','confirm','reject') AND j.key='id' AND j.type='text' \
     UNION ALL SELECT e.canonical_id,0 FROM ers_decision d \
       CROSS JOIN ers_entity_mention s ON s.mention_id=d.target_mention_id CROSS JOIN ers_entity e ON e.id=s.effective_entity_id \
       WHERE d.kind='select_candidate' AND s.deleted=0) GROUP BY id)";

/// 只要在这份资料上有证据的，或者有过的。
const ON_DOCUMENT: &str = " WHERE id IN (SELECT e.canonical_id FROM ers_entity_mention s \
     JOIN ers_entity e ON e.id=coalesce(s.effective_entity_id,s.partition_entity_id,s.basis_entity_id) \
     WHERE s.document_id=?1)";

/// 人工处理过、现在还活着的人。
pub(crate) struct People(Vec<Person>);

impl People {
    /// `document` 给了就只取在这份资料上有证据的；全部证据仍然给全。
    pub(crate) fn read(view: &Query<'_>, document: Option<&str>) -> Result<Self, SqlError> {
        if !has_tables(view)? {
            return Ok(Self(Vec::new()));
        }
        // 合并之后各成员的证据可能还记在旧编号下，按现在的归属收拢。
        let sql = format!(
            "WITH {TOUCHED} SELECT p.fixed,p.id,s.document_id,coalesce(s.partition_entity_id,s.basis_entity_id),\
               s.partition_entity_id IS NOT NULL OR b.identity_kind='manual_soft',s.source,s.mention_id,s.evidence_generation \
             FROM (SELECT id,fixed FROM touched{}) p CROSS JOIN ers_entity m ON m.canonical_id=p.id \
             CROSS JOIN ers_entity_mention s ON s.effective_entity_id=m.id AND s.deleted=0 \
             JOIN ers_entity b ON b.id=s.basis_entity_id \
             ORDER BY 2,3,4,7",
            if document.is_some() { ON_DOCUMENT } else { "" }
        );
        let params: Vec<_> = document.into_iter().map(Into::into).collect();
        let mut people = Vec::<Person>::new();
        for (fixed, entity, support) in view.query_all(&sql, &params, supported_by)? {
            match people.last_mut() {
                Some(person) if person.entity == entity => person.supports.push(support),
                _ => people.push(Person {
                    fixed,
                    entity,
                    supports: vec![support],
                    standing: Standing::default(),
                }),
            }
        }
        Ok(Self(people))
    }

    /// 记下各人身上的决定现在的样子，好在处理以后对照。
    pub(crate) fn record_standing(&mut self, view: &Query<'_>) -> Result<(), SqlError> {
        if self.0.is_empty() {
            return Ok(());
        }
        let ids: Vec<_> = self.0.iter().map(|person| &person.entity).collect();
        let ids = serde_json::to_string(&ids).map_err(|_| SqlError::row_shape(0))?;
        let mut standing = BTreeMap::<String, Standing>::new();
        for (entity, id, state) in view.query_all(
            "SELECT m.canonical_id,m.id,c.state FROM json_each(?1) i CROSS JOIN ers_entity m ON m.canonical_id=i.value \
             CROSS JOIN ers_entity c ON c.id=m.canonical_id WHERE EXISTS(SELECT 1 FROM ers_entity_mention s \
             WHERE coalesce(s.partition_entity_id,s.basis_entity_id)=m.id AND s.deleted=0)",
            &[ids.as_str().into()],
            |r| Ok((r.get_text(0)?, r.get_text(1)?, r.get_text(2)?)),
        )? {
            let found = standing.entry(entity).or_default();
            found.state = state;
            found.members.insert(id);
        }
        for (entity, name, human) in view.query_all(
            "SELECT m.canonical_id,coalesce(a.name,a.legacy_id),a.source='human' FROM json_each(?1) i \
             CROSS JOIN ers_entity m ON m.canonical_id=i.value CROSS JOIN ers_alias a ON a.basis_entity_id=m.id AND a.deleted=0",
            &[ids.as_str().into()],
            |r| Ok((r.get_text(0)?, r.get_text(1)?, r.get_i64(2)? != 0)),
        )? {
            let found = standing.entry(entity).or_default();
            if human {
                found.added.insert(name.clone());
            }
            found.names.insert(name);
        }
        for entity in view.query_all(
            "SELECT DISTINCT m.canonical_id FROM ers_decision d CROSS JOIN ers_entity m ON m.id=d.target_entity_id \
             WHERE d.kind='alias_remove'",
            &[],
            |r| r.get_text(0),
        )? {
            if let Some(found) = standing.get_mut(&entity) {
                found.removed = true;
            }
        }
        for (entity, decision) in view.query_all(
            "SELECT DISTINCT e.canonical_id,a.decision_id FROM ers_arbitration a \
             CROSS JOIN ers_entity_mention s ON s.mention_id=a.mention_id AND s.deleted=0 \
             CROSS JOIN ers_entity e ON e.id=s.effective_entity_id \
             WHERE a.decision_id IS NOT NULL AND a.deleted=0 AND a.won=1",
            &[],
            |r| Ok((r.get_text(0)?, r.get_text(1)?)),
        )? {
            if let Some(found) = standing.get_mut(&entity) {
                found.selected.insert(decision);
            }
        }
        for person in &mut self.0 {
            person.standing = standing.remove(&person.entity).unwrap_or_default();
        }
        Ok(())
    }

    /// 撤下了、但还在现行这一代上的证据：图谱跟上以后又会回来的，和停用规则等暂时没显示、恢复以后重抽能找回的。
    /// 重新解析以后都接不上了，所以问之前先补上，不然他只在这时候不在名单里。
    pub(crate) fn add_returning(
        &mut self,
        view: &Query<'_>,
        document: Option<&str>,
        basis: Current,
    ) -> Result<(), SqlError> {
        if !has_tables(view)? {
            return Ok(());
        }
        let sql = format!(
            "WITH {TOUCHED} SELECT t.fixed,m.canonical_id,s.document_id,coalesce(s.partition_entity_id,s.basis_entity_id),\
               s.partition_entity_id IS NOT NULL OR b.identity_kind='manual_soft',s.source,s.mention_id,s.evidence_generation \
             FROM touched t CROSS JOIN ers_entity m ON m.canonical_id=t.id \
             CROSS JOIN ers_entity_mention s ON s.basis_entity_id=m.id AND s.deleted=1 \
             JOIN ers_entity b ON b.id=s.basis_entity_id \
             WHERE ?1 IS NULL OR s.document_id=?1 ORDER BY 2,3,4,7"
        );
        let mut generations = BTreeMap::<String, Option<i64>>::new();
        for (fixed, entity, mut support) in
            view.query_all(&sql, &[document.into()], supported_by)?
        {
            let current = match generations.get(&support.document) {
                Some(current) => *current,
                None => {
                    let current = if ingest::search_document(view, &support.document)? {
                        match basis {
                            Current::Parsed => parse::settled_generation(view, &support.document)?,
                            Current::Published => crate::modules::graph::published_generation(
                                view,
                                &support.document,
                            )?,
                        }
                        .map(i64::from)
                    } else {
                        None
                    };
                    generations.insert(support.document.clone(), current);
                    current
                }
            };
            if current != Some(support.generation) {
                continue;
            }
            let Some(fact) = extract::graph_mention(view, &support.mention)? else {
                continue;
            };
            support.dormant = fact.retired;
            match self.0.iter_mut().find(|person| person.entity == entity) {
                Some(person) => person.supports.push(support),
                None => self.0.push(Person {
                    fixed,
                    entity,
                    supports: vec![support],
                    standing: Standing::default(),
                }),
            }
        }
        Ok(())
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

    /// 重做这一份要列几个人：在上面有证据的都算，不管别处还有没有。
    pub(crate) fn count_affected(&self, document: &str) -> usize {
        self.0
            .iter()
            .filter(|person| person.on(document).next().is_some())
            .count()
    }

    pub(crate) fn affected(&self, document: &str) -> bool {
        self.count_affected(document) > 0
    }

    /// 拿掉这几份以后，剩下的证据全在等着换掉的资料上、随后会整个失效的人：编号与名字。先调用 [`People::mark_leaving`]。
    pub(crate) fn stranded(
        &self,
        view: &Query<'_>,
        documents: &BTreeSet<String>,
    ) -> Result<Vec<(String, Option<String>)>, SqlError> {
        let mut out = Vec::new();
        // 编号按值固定的重新认出来自己回来；读法变了认不回来的，排上的时候列过。
        for person in self.0.iter().filter(|person| !person.fixed) {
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
        let mut readings = BTreeMap::<String, bool>::new();
        let mut reading_changes = |support: &Support| -> Result<bool, SqlError> {
            if let Some(changes) = readings.get(&support.document) {
                return Ok(*changes);
            }
            let requested = redo
                .read_as
                .filter(|_| redo.documents.contains(&support.document));
            let changes = reading_changes(view, &support.document, requested)?;
            readings.insert(support.document.clone(), changes);
            Ok(changes)
        };
        for person in &self.0 {
            let (on, rest): (Vec<_>, Vec<_>) = person
                .supports
                .iter()
                .partition(|s| redo.documents.contains(&s.document));
            if on.is_empty() {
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
            let mut from_model = false;
            for support in on.iter().chain(&rest).filter(|s| !s.manual) {
                if reading_changes(support)? {
                    continue;
                }
                let ocr = !redo.ocr_ready && from_ocr(support)?;
                read_by_ocr |= ocr;
                from_model |= !ocr && support.model;
            }
            out.push(Impact {
                // 不分别处稳不稳，一律说成可能：做完才知道。
                kind: ImpactKind::Possible,
                documents: on.iter().map(|s| s.document.clone()).collect(),
                registrations: on
                    .iter()
                    .filter(|s| s.manual)
                    .map(|s| s.basis.clone())
                    .collect(),
                from_ocr: read_by_ocr,
                from_model,
                dormant: person.supports.iter().all(|s| s.dormant),
                only_here: rest.iter().all(|s| s.dormant),
                fixed: person.fixed,
                ..described(view, &person.entity)?
            });
        }
        Ok(out)
    }
}

/// 还没建过图谱的库没有这几张表。
fn has_tables(view: &Query<'_>) -> Result<bool, SqlError> {
    view.query_i64(
        "SELECT count(*) FROM sqlite_schema WHERE type='table' AND name IN ('ers_decision','ers_entity','ers_entity_mention')",
        &[],
    )
    .map(|count| count == 3)
}

fn supported_by(row: &Row<'_>) -> Result<(bool, String, Support), SqlError> {
    Ok((
        row.get_i64(0)? != 0,
        row.get_text(1)?,
        Support {
            document: row.get_text(2)?,
            basis: row.get_text(3)?,
            manual: row.get_i64(4)? != 0,
            model: row.get_text(5)? == "model",
            mention: row.get_text(6)?,
            generation: row.get_i64(7)?,
            dormant: false,
            leaving: false,
        },
    ))
}

/// 名字与状态按现在的归属说；其余由调用处填。
pub(crate) fn described(view: &Query<'_>, entity: &str) -> Result<Impact, SqlError> {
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
        dormant: false,
        only_here: false,
        fixed: false,
        lost: Vec::new(),
    })
}

/// 这个实体现在的证据在哪几份资料上。
pub(super) fn evidence_documents(view: &Query<'_>, entity: &str) -> Result<Vec<String>, SqlError> {
    view.query_all(
        "SELECT DISTINCT s.document_id FROM ers_entity m CROSS JOIN ers_entity_mention s \
         ON s.effective_entity_id=m.id AND s.deleted=0 WHERE m.canonical_id=?1",
        &[entity.into()],
        |row| row.get_text(0),
    )
}

/// 这份资料下一代的读法和现在这一代的一样不一样；`requested` 是这次要改成的读法，没有给就按存着的选择。
fn reading_changes(
    view: &Query<'_>,
    document: &str,
    requested: Option<ReadAs>,
) -> Result<bool, SqlError> {
    let Some(generation) = parse::settled_generation(view, document)? else {
        return Ok(false);
    };
    Ok(ingest::next_reads_as_table(view, document, requested)?
        != parse::read_as::was_table(view, document, generation)?)
}

/// 已经有人处理过。这样的人排上重新解析的时候列过。
pub(super) fn touched(view: &Query<'_>, entity: &str) -> Result<bool, SqlError> {
    view.query_i64(
        &format!("WITH {TOUCHED} SELECT EXISTS(SELECT 1 FROM touched WHERE id=?1)"),
        &[entity.into()],
    )
    .map(|found| found != 0)
}

/// 这条提及现在算在谁名下。
pub(super) fn owners(view: &Query<'_>, mention: &str) -> Result<Vec<String>, SqlError> {
    view.query_all(
        "SELECT DISTINCT e.canonical_id FROM ers_entity_mention s JOIN ers_entity e ON e.id=s.effective_entity_id \
         WHERE s.mention_id=?1 AND s.deleted=0",
        &[mention.into()],
        |row| row.get_text(0),
    )
}

/// 改这份资料的读法会不会影响到有人处理过的；与事前名单同一个口径。
pub(crate) fn reparse_affects(view: &Query<'_>, document: &str) -> Result<bool, SqlError> {
    let mut people = People::read(view, Some(document))?;
    people.add_returning(view, Some(document), Current::Parsed)?;
    Ok(people.affected(document))
}

/// 处理前后各读一次，按实际剩下的说：谁整个失效、谁少了登记过的证据。
/// 第二项是证据所在的资料换了一代、人工登记的一处没少、都还在的人数。
pub(crate) fn losses(view: &Query<'_>, before: &People) -> Result<(Vec<Impact>, u64), SqlError> {
    let mut after = People::read(view, None)?;
    after.record_standing(view)?;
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
        let mut gone = Vec::new();
        let alive = now.is_some();
        // 证据所在的资料换了一代没有。
        let mut redone = false;
        for support in &person.supports {
            redone = redone || !current(support)?;
        }
        if let Some(now) = now {
            // 图谱还停在旧的一代时说不准，先不说还在。
            let mut settled = redone;
            for support in &now.supports {
                settled = settled && current(support)?;
            }
            gone = if settled {
                lost_decisions(&person.standing, &now.standing)
            } else {
                Vec::new()
            };
            if lost.is_empty() && gone.is_empty() {
                if settled {
                    kept.insert(entity.clone());
                }
                continue;
            }
        } else if !redone
            && (person.supports.iter().all(|s| s.dormant)
                || !person.supports.iter().any(|s| s.manual))
        {
            // 没重新解析：本来就没显示的，或自动认出的随规则、词典、模型的结果变，不归这里说。
            continue;
        }
        let documents: BTreeSet<_> = if alive {
            // 少了登记的那几份；只少了别的决定时，是换了一代的那几份。
            let mut replaced = BTreeSet::new();
            for support in &person.supports {
                if lost.is_empty() && !current(support)? {
                    replaced.insert(support.document.clone());
                }
            }
            replaced.extend(lost.iter().map(|s| s.document.clone()));
            replaced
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
                    lost: gone,
                    ..described(view, slot.key())?
                };
                slot.insert(impact);
            }
        }
    }
    Ok((out.into_values().collect(), kept.len() as u64))
}

/// 人还在，处理前管用、处理后不管用了的决定。
fn lost_decisions(before: &Standing, after: &Standing) -> Vec<LostDecision> {
    let mut lost = Vec::new();
    if before.state != "candidate" && before.state != after.state {
        lost.push(LostDecision::State);
    }
    if !before.members.is_subset(&after.members) {
        lost.push(LostDecision::Merge);
    }
    if !before.added.is_subset(&after.added) {
        lost.push(LostDecision::AliasAdded);
    }
    if before.removed && !after.names.is_subset(&before.names) {
        lost.push(LostDecision::AliasRemoved);
    }
    if !before.selected.is_subset(&after.selected) {
        lost.push(LostDecision::Selection);
    }
    lost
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
