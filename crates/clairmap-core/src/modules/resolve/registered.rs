//! 人工决定牵到哪几份资料、重新解析以后少了哪几样（EXT-010、NTE-003）。
//!
//! 登记冻结的是当时那一代的证据，别名与选定的候选记着提及所在的资料。资料重新解析换了代次，它们就可能不管用了。
//! 事前的名单、排着时的拒绝、事后的回执与“还没补做”的状态都从 [`People`] 一处取数，不各算各的。取数分两路，合在一起：
//! 决定日志里写着这份资料的，和有过决定的人在这份资料上有证据的。只看一路都会漏。

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::entity::{
    DecisionAliasBasis, DecisionEnvelope, DecisionEvidenceRef, DecisionPayload, ProjectionState,
};
use clairmap_contracts::ingest::ReadAs;
use clairmap_contracts::ontology::Status;
use clairmap_contracts::registered::{ImpactKind, LostDecision};

use super::intent::{EntityDecisionError, Recovery};
use super::manual::{load_replay, recovery};
use super::read::{ReadResult, Snapshot};
use super::{decision, decision_error};
use crate::infra::crypto::keystore::ClientIdentity;
use crate::infra::db::{Query, SqlError, parse_enum};
use crate::infra::jobs;
use crate::modules::{extract, graph, ingest, parse};

/// 一条证据。
#[derive(Clone)]
struct Support {
    document: String,
    /// 它归在哪个身份下：登记的、拆分出来的，或自动认出的。
    basis: String,
    /// 人工登记的，或拆分时搬过来的：换了代次一定接不上。其余是自动认出的，再认出来就回来。
    manual: bool,
    /// 自动认出靠的是模型。
    model: bool,
    mention: String,
    /// 证据所在的代次。
    generation: i64,
    /// 现在没显示（规则停用等），内容没变，恢复以后重抽就能连同决定找回；重新解析以后就不能了。
    dormant: bool,
}

/// 决定日志里写到某份资料的一条决定，现在还管用。
#[derive(Clone)]
struct Written {
    document: String,
    mention: String,
    /// 提及的原文。
    text: String,
    what: WrittenKind,
    dormant: bool,
}

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum WrittenKind {
    AliasAdded(String),
    AliasRemoved(String),
    Selection(String),
}

impl WrittenKind {
    fn id(&self) -> &str {
        match self {
            Self::AliasAdded(id) | Self::AliasRemoved(id) | Self::Selection(id) => id,
        }
    }
}

/// 有过决定的一个实体，连同它在牵到的资料上的证据，和写在这些资料上的决定。
struct Person {
    entity: String,
    supports: Vec<Support>,
    written: Vec<Written>,
    /// 做过哪几种决定。
    kinds: BTreeSet<String>,
    /// 编号按值固定（IP、手机号等）。
    fixed_id: bool,
    /// 确认或驳回过，现在还是那个状态。
    decided_state: bool,
    state: String,
    /// 现在合在一起、还有证据的各个身份。
    members: BTreeSet<String>,
    /// 牵到的资料之外，还有没有活着的证据。
    elsewhere: bool,
    /// 有还管用的加撤别名，出处在别的资料上：他要是整个失效，别名也跟着没了。
    aliased: bool,
}

impl Person {
    /// 现在一样都不管用了的不列。早就换过代的别名、撤下的候选都算。
    fn counts(&self) -> bool {
        !self.written.is_empty()
            || self.aliased
            || self
                .kinds
                .iter()
                .any(|kind| !matches!(kind.as_str(), "alias_add" | "alias_remove"))
    }

    /// 说得准现在管用、重新解析以后可能找不回来的，一个个列。其余归第二段，只写个数：编号按值固定、只确认或驳回过的
    /// 多半会自动接上；做过决定、但看不出还有哪样管用的，多半早就不受影响。
    fn sure(&self) -> bool {
        if self.gone() {
            return false;
        }
        !self.written.is_empty()
            || self.aliased
            || self.supports.iter().any(|support| support.manual)
            || (self.kinds.contains("merge") && self.members.len() > 1)
            || self.kinds.contains("split")
            || self.kinds.contains("cannot_link")
            || (self.decided_state && !self.fixed_id)
    }

    /// 早就没有证据了，只是写在这里的别名还在。
    fn gone(&self) -> bool {
        self.members.is_empty() && self.supports.is_empty()
    }

    fn on(&self, document: &str) -> bool {
        self.supports.iter().any(|s| s.document == document)
            || self.written.iter().any(|w| w.document == document)
    }
}

/// 撤下的证据按哪一代算“内容还在”。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Current {
    /// 最新的解析结果：问要不要重新解析时用。
    Parsed,
    /// 图谱里的那一代：处理前后对照用。解析已经提交、图谱还没换代时，它还没被弄没。
    Published,
}

impl Current {
    fn generation(self, view: &Query<'_>, document: &str) -> Result<Option<i64>, SqlError> {
        if !ingest::search_document(view, document)? {
            return Ok(None);
        }
        Ok(match self {
            Self::Parsed => parse::settled_generation(view, document)?,
            Self::Published => graph::published_generation(view, document)?,
        }
        .map(i64::from))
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
#[derive(Clone)]
pub(crate) struct Impact {
    pub(crate) entity: String,
    pub(crate) name: Option<String>,
    pub(crate) state: Status,
    pub(crate) kind: ImpactKind,
    pub(crate) documents: BTreeSet<String>,
    /// 失去证据的各处登记（含拆分出来的一方）。
    pub(crate) registrations: BTreeSet<String>,
    /// 有证据是文字识别读出来的，而识别现在做不了。
    pub(crate) from_ocr: bool,
    /// 可能失效的，再认出来要等模型重跑完。
    pub(crate) from_model: bool,
    /// 现在就没显示，恢复规则以后重抽能找回，重新解析以后就不能了。
    pub(crate) dormant: bool,
    /// 除了要重做的这几份，别处没有他的证据。
    pub(crate) only_here: bool,
    /// 归第二段，名单里只给个数。
    pub(crate) minor: bool,
    /// 人还在，做过的哪些决定没了。
    pub(crate) lost: Vec<LostDecision>,
}

/// 选定过候选、却没有对应实体的一处提及：按原文说。
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Loose {
    pub(crate) document: String,
    pub(crate) mention: String,
    pub(crate) text: String,
}

/// 决定里写到的实体，和做过的是哪一种决定；同一种只给一行。索引列只记一个实体，其余的从决定原文里取。
/// 选定候选只写提及，走决定日志那一路，不在这里。
const TOUCHED: &str = "SELECT e.canonical_id,d.kind FROM ers_decision d CROSS JOIN ers_entity e ON e.id=d.target_entity_id \
     UNION SELECT e.canonical_id,d.kind FROM ers_decision d CROSS JOIN json_tree(CAST(d.envelope_jcs AS TEXT)) j \
       CROSS JOIN ers_entity e ON e.id=j.atom \
       WHERE d.kind IN ('merge','split','cannot_link','confirm','reject') AND j.key='id' AND j.type='text'";

fn touched(view: &Query<'_>) -> Result<BTreeMap<String, BTreeSet<String>>, SqlError> {
    let mut kinds = BTreeMap::<String, BTreeSet<String>>::new();
    for (id, kind) in
        view.query_all(TOUCHED, &[], |row| Ok((row.get_text(0)?, row.get_text(1)?)))?
    {
        kinds.entry(id).or_default().insert(kind);
    }
    Ok(kinds)
}

/// 有过决定、和这几份资料有关的人，与没有对应实体的候选选择。
pub(crate) struct People {
    people: Vec<Person>,
    loose: Vec<Written>,
}

impl People {
    /// 和这几份资料有关的，都算。
    pub(crate) fn read(
        view: &Query<'_>,
        documents: &BTreeSet<String>,
        current: Current,
    ) -> Result<Self, SqlError> {
        let mut found = Self {
            people: Vec::new(),
            loose: Vec::new(),
        };
        if documents.is_empty() || !has_tables(view)? {
            return Ok(found);
        }
        let docs = serde_json::to_string(documents).map_err(|_| SqlError::row_shape(0))?;
        // 要把决定原文拆开找，一次只算一遍，下面几处共用。
        let kinds = touched(view)?;
        let ids: Vec<_> = kinds.keys().collect();
        let ids = serde_json::to_string(&ids).map_err(|_| SqlError::row_shape(0))?;
        // 乙路：有过决定的人在这几份上的证据，撤下的也先取来，下面再看还算不算。
        let sql = "WITH here(entity,document_id,basis,manual,source,mention_id,generation,deleted) AS MATERIALIZED (\
               SELECT m.canonical_id,s.document_id,coalesce(s.partition_entity_id,s.basis_entity_id),\
                 s.partition_entity_id IS NOT NULL OR b.identity_kind='manual_soft',s.source,s.mention_id,\
                 s.evidence_generation,s.deleted \
               FROM json_each(?1) i CROSS JOIN ers_entity_mention s ON s.document_id=i.value \
               JOIN ers_entity b ON b.id=s.basis_entity_id \
               JOIN ers_entity m ON m.id=coalesce(s.effective_entity_id,s.partition_entity_id,s.basis_entity_id)) \
             SELECT * FROM here WHERE entity IN (SELECT value FROM json_each(?2)) ORDER BY 1,2,3,6";
        let mut generations = BTreeMap::<String, Option<i64>>::new();
        for (entity, mut support, deleted) in
            view.query_all(sql, &[docs.as_str().into(), ids.as_str().into()], |row| {
                Ok((
                    row.get_text(0)?,
                    Support {
                        document: row.get_text(1)?,
                        basis: row.get_text(2)?,
                        manual: row.get_i64(3)? != 0,
                        model: row.get_text(4)? == "model",
                        mention: row.get_text(5)?,
                        generation: row.get_i64(6)?,
                        dormant: false,
                    },
                    row.get_i64(7)? != 0,
                ))
            })?
        {
            if deleted {
                // 撤下了、但还在图谱用的这一代上：图谱跟上以后又会回来的，和停用规则等暂时没显示、恢复以后重抽能找回的。
                // 重新解析以后都接不上了，不补上他只在这时候不在名单里。
                let kept = match generations.get(&support.document) {
                    Some(kept) => *kept,
                    None => {
                        let kept = current.generation(view, &support.document)?;
                        generations.insert(support.document.clone(), kept);
                        kept
                    }
                };
                if kept != Some(support.generation) {
                    continue;
                }
                let Some(fact) = extract::graph_mention(view, &support.mention)? else {
                    continue;
                };
                support.dormant = fact.retired;
            }
            found.person(&entity).supports.push(support);
        }
        // 甲路：决定日志里写着这几份资料的。
        for (written, owner) in written(view, documents, current)? {
            let owners = match owner {
                Some(owner) => vec![owner],
                None => owners(view, &written.mention)?,
            };
            if owners.is_empty() {
                found.loose.push(written);
                continue;
            }
            for owner in owners {
                found.person(&owner).written.push(written.clone());
            }
        }
        found.describe(view, &docs, kinds)?;
        found.mark_aliased(view, current)?;
        found.people.retain(Person::counts);
        Ok(found)
    }

    fn person(&mut self, entity: &str) -> &mut Person {
        // 证据按实体排着来，多半就是最后一个。
        let at = match self.people.last() {
            Some(person) if person.entity == entity => Some(self.people.len() - 1),
            _ => self
                .people
                .iter()
                .position(|person| person.entity == entity),
        };
        let at = at.unwrap_or_else(|| {
            self.people.push(Person {
                entity: entity.to_owned(),
                supports: Vec::new(),
                written: Vec::new(),
                kinds: BTreeSet::new(),
                fixed_id: false,
                decided_state: false,
                state: String::new(),
                members: BTreeSet::new(),
                elsewhere: false,
                aliased: false,
            });
            self.people.len() - 1
        });
        &mut self.people[at]
    }

    /// 补上每个人做过哪些决定、现在是什么状态、别处还有没有证据。
    fn describe(
        &mut self,
        view: &Query<'_>,
        docs: &str,
        mut kinds: BTreeMap<String, BTreeSet<String>>,
    ) -> Result<(), SqlError> {
        self.people.sort_by(|a, b| a.entity.cmp(&b.entity));
        let ids: Vec<_> = self.people.iter().map(|person| &person.entity).collect();
        let ids = serde_json::to_string(&ids).map_err(|_| SqlError::row_shape(0))?;
        let mut states = BTreeMap::new();
        for (id, state, fixed) in view.query_all(
            "SELECT id,state,identity_kind='deterministic' AND coalesce(normalized,'?doc:') NOT LIKE '?doc:%' \
             FROM ers_entity WHERE id IN (SELECT value FROM json_each(?1))",
            &[ids.as_str().into()],
            |row| Ok((row.get_text(0)?, row.get_text(1)?, row.get_i64(2)? != 0)),
        )? {
            states.insert(id, (state, fixed));
        }
        let mut members = BTreeMap::<String, (BTreeSet<String>, bool)>::new();
        for (entity, basis, elsewhere) in view.query_all(
            "SELECT m.canonical_id,coalesce(s.partition_entity_id,s.basis_entity_id),\
               max(s.document_id NOT IN (SELECT value FROM json_each(?2))) \
             FROM json_each(?1) i CROSS JOIN ers_entity m ON m.canonical_id=i.value \
             CROSS JOIN ers_entity_mention s ON s.effective_entity_id=m.id AND s.deleted=0 GROUP BY 1,2",
            &[ids.as_str().into(), docs.into()],
            |row| Ok((row.get_text(0)?, row.get_text(1)?, row.get_i64(2)? != 0)),
        )? {
            let found = members.entry(entity).or_default();
            found.0.insert(basis);
            found.1 |= elsewhere;
        }
        for person in &mut self.people {
            person.kinds = kinds.remove(&person.entity).unwrap_or_default();
            if let Some((state, fixed)) = states.remove(&person.entity) {
                person.decided_state = state != "candidate"
                    && (person.kinds.contains("confirm") || person.kinds.contains("reject"));
                person.state = state;
                person.fixed_id = fixed;
            }
            if let Some((bases, elsewhere)) = members.remove(&person.entity) {
                person.members = bases;
                person.elsewhere = elsewhere;
            }
        }
        Ok(())
    }

    /// 证据在这几份上、别名的出处却在别处的人，看那个别名现在还管不管用。
    fn mark_aliased(&mut self, view: &Query<'_>, current: Current) -> Result<(), SqlError> {
        let ids: Vec<_> = self
            .people
            .iter()
            .filter(|p| p.written.is_empty())
            .filter(|p| p.kinds.contains("alias_add") || p.kinds.contains("alias_remove"))
            .map(|person| &person.entity)
            .collect();
        if ids.is_empty() {
            return Ok(());
        }
        let ids = serde_json::to_string(&ids).map_err(|_| SqlError::row_shape(0))?;
        let sources: BTreeSet<_> = view
            .query_all(
                "SELECT DISTINCT d.target_document_id FROM json_each(?1) i \
                 CROSS JOIN ers_entity m ON m.canonical_id=i.value CROSS JOIN ers_decision d ON d.target_entity_id=m.id \
                 WHERE d.kind IN ('alias_add','alias_remove') AND d.target_document_id IS NOT NULL",
                &[ids.as_str().into()],
                |row| row.get_text(0),
            )?
            .into_iter()
            .collect();
        let owners: BTreeSet<_> = written(view, &sources, current)?
            .into_iter()
            .filter_map(|(_, owner)| owner)
            .collect();
        for person in &mut self.people {
            person.aliased = owners.contains(&person.entity);
        }
        Ok(())
    }

    /// 重做这一份要列几个：有决定的人，和没有实体的候选选择。
    pub(crate) fn count_affected(&self, document: &str) -> usize {
        self.people.iter().filter(|p| p.on(document)).count()
            + self.loose.iter().filter(|w| w.document == document).count()
    }

    pub(crate) fn affected(&self, document: &str) -> bool {
        self.count_affected(document) > 0
    }

    /// 名单的代号要含的：各人在这几份资料上的证据归属，与写在这几份上的决定。
    pub(crate) fn fingerprint(&self, documents: &BTreeSet<String>) -> Vec<String> {
        let mut parts = Vec::new();
        for person in &self.people {
            let before = parts.len();
            for support in &person.supports {
                if documents.contains(&support.document) {
                    parts.push(format!("{} {}", support.document, support.basis));
                }
            }
            for written in &person.written {
                if documents.contains(&written.document) {
                    parts.push(format!("{} {}", written.document, written.what.id()));
                }
            }
            if parts.len() > before {
                parts.push(person.entity.clone());
            }
        }
        for written in &self.loose {
            if documents.contains(&written.document) {
                parts.push(format!("{} {}", written.document, written.what.id()));
            }
        }
        parts
    }

    /// 批量名单按资料归组，人数在整组内去重。
    pub(crate) fn affected_documents(&self) -> BTreeSet<&str> {
        self.people
            .iter()
            .flat_map(|person| {
                person
                    .supports
                    .iter()
                    .map(|s| s.document.as_str())
                    .chain(person.written.iter().map(|w| w.document.as_str()))
            })
            .chain(self.loose.iter().map(|w| w.document.as_str()))
            .collect()
    }

    pub(crate) fn affected_count(&self, documents: &BTreeSet<String>) -> usize {
        self.people
            .iter()
            .filter(|person| {
                person
                    .supports
                    .iter()
                    .any(|s| documents.contains(&s.document))
                    || person
                        .written
                        .iter()
                        .any(|w| documents.contains(&w.document))
            })
            .count()
            + self.loose(documents).len()
    }

    /// 批量确认还绑定具体证据、确认/驳回状态和加撤别名的方向。
    pub(crate) fn changed_reading_fingerprint(&self, documents: &BTreeSet<String>) -> Vec<String> {
        let mut parts = Vec::new();
        for person in &self.people {
            let before = parts.len();
            for support in person
                .supports
                .iter()
                .filter(|s| documents.contains(&s.document))
            {
                parts.push(format!(
                    "{} {} {} {} {}",
                    support.document,
                    support.basis,
                    support.mention,
                    support.generation,
                    support.dormant
                ));
            }
            for written in person
                .written
                .iter()
                .filter(|w| documents.contains(&w.document))
            {
                parts.push(written.fingerprint());
            }
            if parts.len() != before {
                parts.push(person.entity.clone());
                parts.push(person.state.clone());
                parts.extend(person.kinds.iter().cloned());
            }
        }
        parts.extend(
            self.loose
                .iter()
                .filter(|w| documents.contains(&w.document))
                .map(Written::fingerprint),
        );
        parts.sort_unstable();
        parts
    }

    /// 没有对应实体的候选选择，在这几份资料上的。
    pub(crate) fn loose(&self, documents: &BTreeSet<String>) -> Vec<Loose> {
        let mut found: Vec<_> = self
            .loose
            .iter()
            .filter(|written| documents.contains(&written.document))
            .map(Written::loose)
            .collect();
        found.sort();
        found.dedup();
        found
    }

    /// 重做这几份以后各人怎样。不判断别处的证据靠不靠得住，一律说成可能：做完才知道。
    pub(crate) fn forecast(
        &self,
        view: &Query<'_>,
        redo: &Redo<'_>,
    ) -> Result<Vec<Impact>, SqlError> {
        let mut out = Vec::new();
        let mut readings = BTreeMap::<String, bool>::new();
        for document in redo.documents {
            let changes = reading_changes(view, document, redo.read_as)?;
            readings.insert(document.clone(), changes);
        }
        for person in &self.people {
            let on: Vec<_> = person
                .supports
                .iter()
                .filter(|s| redo.documents.contains(&s.document))
                .collect();
            let written: Vec<_> = person
                .written
                .iter()
                .filter(|w| redo.documents.contains(&w.document))
                .collect();
            if on.is_empty() && written.is_empty() {
                continue;
            }
            // 识别能用时不必逐条查字是哪来的。
            let mut from_ocr = false;
            for support in on.iter().filter(|_| !redo.ocr_ready) {
                from_ocr = from_ocr
                    || match extract::graph_mention(view, &support.mention)? {
                        Some(fact) => {
                            parse::block_from_ocr(view, &support.document, &fact.block_id)?
                        }
                        None => false,
                    };
            }
            out.push(Impact {
                kind: ImpactKind::Possible,
                documents: on
                    .iter()
                    .map(|s| s.document.clone())
                    .chain(written.iter().map(|w| w.document.clone()))
                    .collect(),
                registrations: on
                    .iter()
                    .filter(|s| s.manual)
                    .map(|s| s.basis.clone())
                    .collect(),
                from_ocr,
                from_model: on
                    .iter()
                    .any(|s| !s.manual && s.model && !readings[&s.document]),
                dormant: !person.elsewhere
                    && person.supports.iter().all(|s| s.dormant)
                    && person.written.iter().all(|w| w.dormant),
                only_here: !person.elsewhere
                    && person
                        .supports
                        .iter()
                        .all(|s| s.dormant || redo.documents.contains(&s.document)),
                minor: !person.sure(),
                ..described(view, &person.entity)?
            });
        }
        Ok(out)
    }
}

impl Written {
    fn fingerprint(&self) -> String {
        let kind = match &self.what {
            WrittenKind::AliasAdded(_) => "alias_add",
            WrittenKind::AliasRemoved(_) => "alias_remove",
            WrittenKind::Selection(_) => "selection",
        };
        format!(
            "{} {} {kind} {} {}",
            self.document,
            self.mention,
            self.what.id(),
            self.dormant
        )
    }

    fn loose(&self) -> Loose {
        Loose {
            document: self.document.clone(),
            mention: self.mention.clone(),
            text: self.text.clone(),
        }
    }
}

/// 决定日志里写着这几份资料、现在还管用的决定，连同决定里写的实体（选定候选没有写）。
///
/// 同一个别名、同一处位置后做的盖掉先做的，清掉的不算。提及已经不在、换过读法以后才失效的，早就不管用了，也不算。
fn written(
    view: &Query<'_>,
    documents: &BTreeSet<String>,
    current: Current,
) -> Result<Vec<(Written, Option<String>)>, SqlError> {
    let docs = serde_json::to_string(documents).map_err(|_| SqlError::row_shape(0))?;
    let rows = view.query_all(
        "SELECT d.envelope_jcs FROM json_each(?1) i CROSS JOIN ers_decision d ON d.target_document_id=i.value \
         WHERE d.kind IN ('alias_add','alias_remove','select_candidate','clear_candidate_selection') \
         ORDER BY d.hlc,d.client_id,d.id",
        &[docs.as_str().into()],
        |row| row.get_blob(0),
    )?;
    let mut latest = BTreeMap::<String, (DecisionEvidenceRef, WrittenKind, Option<String>)>::new();
    for raw in rows {
        // 认不出的版本不参加重放，也就没有管用的决定。
        let Ok(envelope) = serde_json::from_slice::<DecisionEnvelope>(&raw) else {
            continue;
        };
        match envelope.payload {
            DecisionPayload::AliasAdd {
                owner,
                alias_id,
                basis: DecisionAliasBasis::Name { evidence, .. },
            } => {
                let what = WrittenKind::AliasAdded(alias_id.clone());
                latest.insert(alias_id, (evidence, what, Some(owner.id)));
            }
            DecisionPayload::AliasRemove {
                owner,
                alias_id,
                basis: DecisionAliasBasis::Name { evidence, .. },
            } => {
                let what = WrittenKind::AliasRemoved(alias_id.clone());
                latest.insert(alias_id, (evidence, what, Some(owner.id)));
            }
            DecisionPayload::SelectCandidate {
                key,
                interpretation,
            } => {
                let place = serde_json::to_string(&key).map_err(|_| SqlError::row_shape(0))?;
                let what = WrittenKind::Selection(envelope.id);
                latest.insert(place, (interpretation.evidence, what, None));
            }
            DecisionPayload::ClearCandidateSelection { key, .. } => {
                let place = serde_json::to_string(&key).map_err(|_| SqlError::row_shape(0))?;
                latest.remove(&place);
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for (evidence, what, owner) in latest.into_values() {
        let Some(fact) = extract::graph_mention(view, &evidence.mention_id)? else {
            continue;
        };
        let kept = current.generation(view, &evidence.document_id)?;
        let unchanged = kept == Some(i64::from(evidence.generation));
        let live = match &what {
            WrittenKind::AliasAdded(id) => {
                view.query_i64(
                    "SELECT EXISTS(SELECT 1 FROM ers_alias WHERE id=?1 AND deleted=0)",
                    &[id.as_str().into()],
                )? != 0
            }
            WrittenKind::AliasRemoved(_) => !fact.retired,
            // 位置选择跟着块走，同一种读法重新解析以后照样管用；换过读法，换之前选的就不算了。
            WrittenKind::Selection(_) => {
                !fact.retired
                    && parse::read_as::boundary(view, &evidence.document_id)?.is_none_or(|from| {
                        // 新读法已经解析出来、图谱还没换过去的，这时还管用。
                        evidence.generation >= from || kept.is_some_and(|kept| kept < from.into())
                    })
            }
        };
        if kept.is_none() || !(live || (unchanged && fact.retired)) {
            continue;
        }
        let owner = match owner {
            None => None,
            Some(owner) => match canonical(view, &owner)? {
                Some(owner) => Some(owner),
                None => continue,
            },
        };
        out.push((
            Written {
                document: evidence.document_id,
                mention: evidence.mention_id,
                text: fact.raw,
                what,
                dormant: !live,
            },
            owner,
        ));
    }
    Ok(out)
}

fn canonical(view: &Query<'_>, entity: &str) -> Result<Option<String>, SqlError> {
    view.query_opt(
        "SELECT canonical_id FROM ers_entity WHERE id=?1",
        &[entity.into()],
        |row| row.get_text(0),
    )
}

/// 还没建过图谱的库没有这几张表。
fn has_tables(view: &Query<'_>) -> Result<bool, SqlError> {
    view.query_i64(
        "SELECT count(*) FROM sqlite_schema WHERE type='table' \
         AND name IN ('ers_decision','ers_entity','ers_entity_mention','ers_alias')",
        &[],
    )
    .map(|count| count == 4)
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
        minor: false,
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

/// 这几份排着重新解析的资料里，头一份名单上没有他的；都有就是空。和名单同一个取法，一次读完。
pub(super) fn off_list(
    view: &Query<'_>,
    entity: &str,
    documents: &BTreeSet<String>,
) -> Result<Option<String>, SqlError> {
    let found = People::read(view, documents, Current::Parsed)?;
    let person = found.people.iter().find(|person| person.entity == entity);
    Ok(documents
        .iter()
        .find(|document| !person.is_some_and(|person| person.on(document)))
        .cloned())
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

/// 这条提及现在算在谁名下。
fn owners(view: &Query<'_>, mention: &str) -> Result<Vec<String>, SqlError> {
    view.query_all(
        "SELECT DISTINCT e.canonical_id FROM ers_entity_mention s JOIN ers_entity e ON e.id=s.effective_entity_id \
         WHERE s.mention_id=?1 AND s.deleted=0",
        &[mention.into()],
        |row| row.get_text(0),
    )
}

/// 改这份资料的读法会不会影响到人工决定；与事前名单同一个口径。
pub(crate) fn reparse_affects(view: &Query<'_>, document: &str) -> Result<bool, SqlError> {
    let documents = [document.to_owned()].into();
    Ok(People::read(view, &documents, Current::Parsed)?.affected(document))
}

/// 注销这几份以后会整个失效的人：现在靠它们还在，其余的证据都在等着换掉的资料上。编号与名字。
/// 编号按值固定、只确认或驳回过的重新认出来自己回来，不算。
pub(crate) fn stranded(
    view: &Query<'_>,
    documents: &BTreeSet<String>,
) -> Result<Vec<(String, Option<String>)>, SqlError> {
    let mut leaving = BTreeMap::<String, bool>::new();
    let mut leaves = |document: &str| -> Result<bool, SqlError> {
        if let Some(found) = leaving.get(document) {
            return Ok(*found);
        }
        let found = parse::reparse_pending(view, document)?.is_some()
            || graph::published_generation(view, document)?
                != parse::settled_generation(view, document)?;
        leaving.insert(document.to_owned(), found);
        Ok(found)
    };
    let mut out = Vec::new();
    for person in People::read(view, documents, Current::Parsed)?.people {
        if !person.sure() || !person.elsewhere {
            continue;
        }
        let mut holds = false;
        for support in person.supports.iter().filter(|support| !support.dormant) {
            holds = holds || !leaves(&support.document)?;
        }
        let mut rest = true;
        for document in evidence_documents(view, &person.entity)? {
            rest = rest && (documents.contains(&document) || leaves(&document)?);
        }
        if holds && rest {
            let name = described(view, &person.entity)?.name;
            out.push((person.entity, name));
        }
    }
    Ok(out)
}

/// 处理之前的样子：这次可能换代的资料、牵到它们的人工决定，和全部还管用的登记。处理完再比一次。
pub(crate) struct Standing {
    /// 可能换代的资料，图谱里各是哪一代。
    generations: BTreeMap<String, u32>,
    found: People,
    /// 还管用的登记：身份与所在的资料。重抽也会让它们失效。
    registrations: BTreeSet<(String, String)>,
    /// 撤掉的别名里，那个名字本来就还在的（别的出处也叫这个），按别名编号。
    named: BTreeSet<String>,
}

/// 处理前后对照的结果：只有这一次少了的。
#[derive(Default)]
pub(crate) struct Losses {
    pub(crate) entities: Vec<Impact>,
    /// 不管用了的候选选择，没有对应的实体。
    pub(crate) selections: Vec<Loose>,
    /// 资料换了一代、一样没少、都还在的人数。
    pub(crate) kept: u64,
}

impl Standing {
    /// 大项目上读一遍要半秒到两秒。`stop` 为真就不再往下读，返回空。
    pub(crate) fn read(
        view: &Query<'_>,
        stop: &dyn Fn() -> bool,
    ) -> Result<Option<Self>, SqlError> {
        let mut standing = Self {
            generations: BTreeMap::new(),
            found: People {
                people: Vec::new(),
                loose: Vec::new(),
            },
            registrations: BTreeSet::new(),
            named: BTreeSet::new(),
        };
        if !has_tables(view)?
            || view.query_i64("SELECT EXISTS(SELECT 1 FROM ers_decision)", &[])? == 0
        {
            return Ok(Some(standing));
        }
        if stop() {
            return Ok(None);
        }
        // 这次可能换代的：还有解析没做完，或解析已经提交、图谱还没换代。
        let parsed = parse::settled_generations(view)?;
        if stop() {
            return Ok(None);
        }
        let unfinished: BTreeSet<_> = jobs::unfinished_parses(view)?.into_iter().collect();
        for (document, generation) in graph::published_generations(view)? {
            if unfinished.contains(&document) || parsed.get(&document) != Some(&generation) {
                standing.generations.insert(document, generation);
            }
        }
        let documents = standing.generations.keys().cloned().collect();
        if stop() {
            return Ok(None);
        }
        standing.found = People::read(view, &documents, Current::Published)?;
        if stop() {
            return Ok(None);
        }
        standing.registrations = registrations(view)?;
        if stop() {
            return Ok(None);
        }
        for person in &standing.found.people {
            for written in &person.written {
                if let WrittenKind::AliasRemoved(id) = &written.what
                    && named(view, &person.entity, &written.text)?
                {
                    standing.named.insert(id.clone());
                }
            }
        }
        Ok(Some(standing))
    }

    /// 和现在比。没有资料换代、登记也一处没少时什么都不说；图谱没换代之前不说，换代那一次说。
    pub(crate) fn losses(&self, view: &Query<'_>) -> Result<Losses, SqlError> {
        let mut out = Losses::default();
        if self.registrations.is_empty() && self.generations.is_empty() {
            return Ok(out);
        }
        let mut redone = BTreeSet::new();
        for (document, before) in &self.generations {
            // 注销的是用户自己拿掉的，不算这次弄没的。
            if graph::published_generation(view, document)?.is_some_and(|now| now > *before) {
                redone.insert(document.clone());
            }
        }
        let now = registrations(view)?;
        let mut gone = BTreeMap::<String, BTreeSet<(String, String)>>::new();
        for (basis, document) in self.registrations.difference(&now) {
            let entity = canonical(view, basis)?.unwrap_or_else(|| basis.clone());
            gone.entry(entity)
                .or_default()
                .insert((basis.clone(), document.clone()));
        }
        let mut still = BTreeSet::new();
        for (written, _) in written(view, &redone, Current::Published)? {
            if !written.dormant {
                still.insert(written.what);
            }
        }
        // 先把这一次少了的收齐，再按人合成一条：同一个人在几份资料上同时少了，每一处都要说到。
        let mut retired = BTreeMap::<String, BTreeSet<String>>::new();
        let mut decided = BTreeMap::<String, (BTreeSet<LostDecision>, BTreeSet<String>)>::new();
        let mut seen = BTreeSet::new();
        for person in &self.found.people {
            let documents: BTreeSet<_> = person
                .supports
                .iter()
                .map(|s| &s.document)
                .chain(person.written.iter().map(|w| &w.document))
                .filter(|document| redone.contains(*document))
                .cloned()
                .collect();
            // 早就失效的不是这一次少的。
            if documents.is_empty() || person.gone() {
                continue;
            }
            let entity = canonical(view, &person.entity)?.unwrap_or_else(|| person.entity.clone());
            seen.insert(entity.clone());
            // 本来就没显示、现在换了代的登记，图谱里前后都没有，也是这一次才找不回来的。
            for support in person.supports.iter().filter(|s| s.manual) {
                let place = (support.basis.clone(), support.document.clone());
                if redone.contains(&support.document) && !now.contains(&place) {
                    gone.entry(entity.clone()).or_default().insert(place);
                }
            }
            let members = members(view, &entity)?;
            if members.is_empty() {
                retired.entry(entity).or_default().extend(documents);
                continue;
            }
            let state: String = view.query_row(
                "SELECT state FROM ers_entity WHERE id=?1",
                &[entity.as_str().into()],
                |row| row.get_text(0),
            )?;
            let mut lost = Vec::new();
            if person.decided_state && person.state != state {
                lost.push((LostDecision::State, documents.clone()));
            }
            if person.kinds.contains("merge") && !person.members.is_subset(&members) {
                lost.push((LostDecision::Merge, documents));
            }
            for written in &person.written {
                if !redone.contains(&written.document) || still.contains(&written.what) {
                    continue;
                }
                let kind = match &written.what {
                    WrittenKind::AliasAdded(_) => LostDecision::AliasAdded,
                    // 只看撤掉的那个名字有没有又出现；本来就还在的不算。
                    WrittenKind::AliasRemoved(id) => {
                        if self.named.contains(id) || !named(view, &entity, &written.text)? {
                            continue;
                        }
                        LostDecision::AliasRemoved
                    }
                    WrittenKind::Selection(_) => LostDecision::Selection,
                };
                lost.push((kind, [written.document.clone()].into()));
            }
            for (kind, documents) in lost {
                let found = decided.entry(entity.clone()).or_default();
                found.0.insert(kind);
                found.1.extend(documents);
            }
        }
        let told: BTreeSet<String> = gone
            .keys()
            .chain(retired.keys())
            .chain(decided.keys())
            .cloned()
            .collect();
        out.kept = seen.difference(&told).count() as u64;
        for entity in told {
            let mut impact = described(view, &entity)?;
            let places = gone.remove(&entity).unwrap_or_default();
            let (lost, documents) = decided.remove(&entity).unwrap_or_default();
            impact.documents = documents;
            impact
                .documents
                .extend(places.iter().map(|(_, document)| document.clone()));
            impact
                .documents
                .extend(retired.remove(&entity).unwrap_or_default());
            if members(view, &entity)?.is_empty() {
                impact.registrations = retired_registrations(view, &entity)?.into_iter().collect();
            } else {
                impact.kind = ImpactKind::Partial;
                impact.registrations = places.into_iter().map(|(basis, _)| basis).collect();
                impact.lost = lost.into_iter().collect();
            }
            out.entities.push(impact);
        }
        out.selections = self
            .found
            .loose
            .iter()
            .filter(|w| redone.contains(&w.document) && !still.contains(&w.what))
            .map(Written::loose)
            .collect();
        Ok(out)
    }
}

/// 全部还管用的登记与拆分搬来的证据：身份与所在的资料。
fn registrations(view: &Query<'_>) -> Result<BTreeSet<(String, String)>, SqlError> {
    let sides = view.query_all(
        "SELECT DISTINCT s.basis_entity_id,s.document_id FROM ers_entity b CROSS JOIN ers_entity_mention s \
           ON s.basis_entity_id=b.id AND s.deleted=0 AND s.partition_entity_id IS NULL WHERE b.identity_kind='manual_soft' \
         UNION SELECT s.partition_entity_id,s.document_id FROM ers_entity_mention s INDEXED BY ers_entity_mention_partition \
           WHERE s.partition_entity_id IS NOT NULL AND s.deleted=0",
        &[],
        |row| Ok((row.get_text(0)?, row.get_text(1)?)),
    )?;
    Ok(sides.into_iter().collect())
}

/// 现在合在一起、还有证据的各个身份；一个都没有就是整个失效了。
fn members(view: &Query<'_>, entity: &str) -> Result<BTreeSet<String>, SqlError> {
    Ok(view
        .query_all(
            "SELECT DISTINCT coalesce(s.partition_entity_id,s.basis_entity_id) FROM ers_entity m \
             CROSS JOIN ers_entity_mention s ON s.effective_entity_id=m.id AND s.deleted=0 WHERE m.canonical_id=?1",
            &[entity.into()],
            |row| row.get_text(0),
        )?
        .into_iter()
        .collect())
}

/// 这个实体现在有没有这个别名。
fn named(view: &Query<'_>, entity: &str, name: &str) -> Result<bool, SqlError> {
    view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM ers_entity m JOIN ers_alias a ON a.basis_entity_id=m.id AND a.deleted=0 \
         WHERE m.canonical_id=?1 AND a.name=?2)",
        &[entity.into(), name.into()],
    )
    .map(|found| found != 0)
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

/// 确认这次登记补回了以前因重新解析失效的证据，随登记事务清掉待办。
pub(crate) fn clear_reparse_receipts(
    tx: &mut crate::infra::db::Tx<'_>,
    project: &str,
    signer: &ClientIdentity,
    document: &str,
    mention: &str,
) -> Result<(), EntityDecisionError> {
    let view = tx.query_view();
    let losses = parse::reading_revision::losses(&view, Some(document))?;
    if losses.is_empty() {
        return Ok(());
    }
    let recoveries = recoveries(&view, project, signer, losses.iter().map(|(_, _, id)| id))?;
    for (receipt, _, id) in losses {
        if matches!(recoveries.get(&id), Some(Recovery::Register { mention: target, .. }) if target == mention)
        {
            parse::reading_revision::dismiss(tx, &receipt)?;
        }
    }
    Ok(())
}
