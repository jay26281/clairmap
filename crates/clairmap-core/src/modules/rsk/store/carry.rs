//! 证据换了编号时沿用原来的首次出现时间。
//!
//! 提及编号由块编号算出，解析器换版或扫描件重新识别后会整批改变。资料没有变，处置就不该变，
//! 所以写结果前先认出“同一处换了编号”，只有多出来的才算处置后新增。
//!
//! 只在这份资料最近一次计入的那一批里找旧的一处。用户撤下的、已由新编号接替的都不参与。

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use clairmap_contracts::finding::{AnchorKind, EvidenceRef, FindingEvidence, FindingType};
use clairmap_contracts::{common::Span, finding::EvidenceRole, ir::TextOrigin};
use clairmap_rules::risk::FindingDraft;

use super::{decode, encode, enum_code, evidence_document, evidence_key};
use crate::infra::db::{Query, SqlError};
use crate::modules::{extract, graph, ingest, parse, resolve};

/// `last_seen` 为此值的证据行已由新编号接替，它的首次出现时间已经移交。
const SUCCEEDED: i64 = 0;

/// `last_seen` 为此值的证据行，它的资料被用户注销或改掉过。原编号回来仍沿用原来的时间，但不拿来抵新编号。
const LEFT: i64 = -1;

struct Row {
    finding: String,
    key: String,
    document: Option<String>,
    payload: String,
    first: i64,
    gone: Option<i64>,
    last: i64,
    /// 撤下时这类内容整个没有；空是旧版写的行。
    absent: Option<bool>,
}

#[derive(Default)]
pub(super) struct Plan {
    /// 证据键到首次出现时间。
    pub first: BTreeMap<String, i64>,
    /// 同一份资料里几处同值，时间却不同，又对不上位置的。
    pub unplaced: BTreeSet<String>,
    /// 已由新编号接替的旧键。
    succeeded: Vec<String>,
    /// 重新抽取后暂时没有的旧键，再读出来时仍可认回。
    waiting: Vec<String>,
    /// 资料注销后又回来，认回的证据要算作处置后的新证据。
    pub returned: BTreeSet<String>,
}

/// 同一条发现里，组内的几处除位置外没有区别。带原值，不实现 Debug。
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Group(EvidenceRole, String, String, String);

struct Old {
    row: usize,
    group: Group,
    place: Option<(String, Span)>,
    first: i64,
    /// 新的一处须在这之后才抽出来。早就在、后来才由用户确认的是真新增。
    after: i64,
    /// 中间少读过、这次才回来的，只有位置对得上才认，不按处数配。
    place_only: bool,
    /// 这行来自注销后又回来的同一份资料。
    returned: bool,
}

struct New {
    key: String,
    group: Group,
    place: Option<(String, Span)>,
    revision: i64,
    /// 已被用户撤下，不在这次的证据里，只用来占掉它接替的那一处。
    withdrawn: bool,
}

struct Matched {
    old: usize,
    new: usize,
}

fn overlaps(a: &Option<(String, Span)>, b: &Option<(String, Span)>) -> bool {
    matches!((a, b), (Some((a, x)), Some((b, y))) if a == b && x.start < y.end && y.start < x.end)
}

/// 先配位置相同或重叠的，其余按处数配。旧的多时取较晚的时间，宁可多提醒。
/// 用户撤下的新编号先占掉一处旧的，免得真新增接走它的时间。
/// 返回配对，以及指不准是哪一处的新证据。
fn pair(old: &[Old], new: &[New]) -> (Vec<Matched>, BTreeSet<usize>) {
    let mut groups: BTreeMap<&Group, (Vec<usize>, Vec<usize>)> = BTreeMap::new();
    for (index, item) in new.iter().enumerate() {
        groups.entry(&item.group).or_default().1.push(index);
    }
    for (index, item) in old.iter().enumerate() {
        if let Some((items, _)) = groups.get_mut(&item.group) {
            items.push(index);
        }
    }
    let mut output = Vec::new();
    let mut unplaced = BTreeSet::new();
    for (mut old_items, new_items) in groups.into_values() {
        if old_items.is_empty() {
            continue;
        }
        let mut blocks: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for &n in &new_items {
            if let Some((block, _)) = &new[n].place {
                blocks.entry(block).or_default().push(n);
            }
        }
        let mut taken = BTreeSet::new();
        old_items.retain(|&o| {
            let found = old[o]
                .place
                .as_ref()
                .and_then(|(block, _)| blocks.get_mut(block.as_str()))
                .and_then(|items| {
                    let position = items.iter().position(|&n| {
                        new[n].revision > old[o].after && overlaps(&old[o].place, &new[n].place)
                    })?;
                    Some(items.remove(position))
                });
            if let Some(n) = found {
                taken.insert(n);
                output.push(Matched { old: o, new: n });
            }
            found.is_none()
        });
        old_items.retain(|&o| !old[o].place_only);
        old_items.sort_by_key(|&o| (old[o].first, old[o].row));
        let earliest = old_items.iter().map(|&o| old[o].after).min();
        let (gone, left): (Vec<_>, Vec<_>) = new_items
            .into_iter()
            .filter(|n| !taken.contains(n))
            .partition(|&n| new[n].withdrawn);
        let mut left = VecDeque::from(left);
        for n in gone {
            if let Some(position) = old_items
                .iter()
                .position(|&o| new[n].revision > old[o].after)
            {
                output.push(Matched {
                    old: old_items.remove(position),
                    new: n,
                });
            }
        }
        let mut times = BTreeSet::new();
        let mut counted = Vec::new();
        for o in old_items.into_iter().rev() {
            let Some(n) = left
                .iter()
                .position(|&n| new[n].revision > old[o].after)
                .and_then(|position| left.remove(position))
            else {
                continue;
            };
            times.insert(old[o].first);
            counted.push(n);
            output.push(Matched { old: o, new: n });
        }
        if counted.is_empty() {
            continue;
        }
        let extra: Vec<_> = left
            .into_iter()
            .filter(|&n| earliest.is_some_and(|after| new[n].revision > after))
            .collect();
        if !extra.is_empty() || times.len() > 1 {
            unplaced.extend(counted);
            unplaced.extend(extra);
        }
    }
    (output, unplaced)
}

/// 按编号批取一次提及与关系，只为消失和新出现的证据读。
struct Facts {
    mentions: BTreeMap<String, extract::EvidenceMention>,
    relations: BTreeMap<String, graph::RelationIdentity>,
}

impl Facts {
    fn load<'a>(
        view: &Query<'_>,
        evidence: impl Iterator<Item = &'a FindingEvidence>,
    ) -> Result<Self, SqlError> {
        let mut mentions = BTreeSet::new();
        let mut relations = BTreeSet::new();
        for item in evidence {
            match &item.reference {
                EvidenceRef::Mention { mention_id, .. } => {
                    mentions.insert(mention_id.as_str());
                }
                EvidenceRef::Relation { relation_id } => {
                    relations.insert(relation_id.as_str());
                }
                _ => {}
            }
        }
        Ok(Self {
            mentions: extract::evidence_mentions(view, &mentions)?,
            relations: graph::relation_identities(view, &relations)?,
        })
    }

    fn mention(&self, evidence: &FindingEvidence) -> Option<&extract::EvidenceMention> {
        match &evidence.reference {
            EvidenceRef::Mention { mention_id, .. } => self.mentions.get(mention_id),
            _ => None,
        }
    }

    fn place(&self, evidence: &FindingEvidence) -> Result<Option<Place>, SqlError> {
        let role = evidence.role;
        Ok(match &evidence.reference {
            EvidenceRef::Mention {
                mention_id,
                document_id,
                ..
            } => self
                .mentions
                .get(mention_id)
                .map(|item| -> Result<_, SqlError> {
                    let value = item.normalized.as_ref().unwrap_or(&item.raw).clone();
                    Ok(Place {
                        group: Group(
                            role,
                            document_id.clone(),
                            enum_code(&item.entity_type)?,
                            value,
                        ),
                        at: Some((item.block_id.clone(), item.span)),
                        revision: item.revision,
                    })
                })
                .transpose()?,
            EvidenceRef::Relation { relation_id } => {
                self.relations.get(relation_id).map(|item| Place {
                    group: Group(role, String::new(), "relation".into(), item.group.clone()),
                    at: None,
                    revision: i64::MAX,
                })
            }
            EvidenceRef::ExternalReference {
                document_id,
                ref_kind,
                target_key,
                ..
            } => Some(Place {
                group: Group(
                    role,
                    document_id.clone(),
                    encode(ref_kind)?,
                    target_key.clone(),
                ),
                at: None,
                revision: i64::MAX,
            }),
            // 资料编号由内容而来，不会因重新解析改变。
            EvidenceRef::Document { .. } => None,
        })
    }
}

struct Place {
    group: Group,
    at: Option<(String, Span)>,
    revision: i64,
}

/// 旧的一处是不是因重新抽取换了编号才没的。`gone` 是风险结果里撤下它的时刻。
fn renumbered(facts: &Facts, evidence: &FindingEvidence, gone: i64) -> bool {
    match &evidence.reference {
        // 换代后模型的结果先失效、重跑时才退役，风险结果会先一步撤下它。
        EvidenceRef::Mention { .. } => facts.mention(evidence).is_some_and(|item| {
            item.superseded || item.retired_at.is_some_and(|at| item.model || at <= gone)
        }),
        EvidenceRef::Relation { relation_id } => facts
            .relations
            .get(relation_id)
            .is_some_and(|item| !item.rejected),
        _ => true,
    }
}

/// 上次计算时就已经不在的旧证据，这次能不能按处数配。
///
/// 中间少读过的只认位置，认不出就算新增。例外是整类内容当时还没处理：模型还没重跑，
/// 或撤下时已记下识别关着还没补做。那不是少读，补上后照常配。
/// 模型的结果先失效、风险结果先撤下它，重跑时才退役；先退役、后撤下的不是在等重跑。
/// 只撤了随手记、文件还在的，模型的结果随那个出处退役，也是在等模型按文件重跑。
fn returns_by_count(
    view: &Query<'_>,
    facts: &Facts,
    evidence: &FindingEvidence,
    row: &Row,
) -> Result<bool, SqlError> {
    let EvidenceRef::Mention { .. } = &evidence.reference else {
        // 关系与外部引用的身份不含位置，配得上就是同一条。
        return Ok(true);
    };
    if row.absent == Some(true) {
        return Ok(true);
    }
    let Some(item) = facts.mention(evidence).filter(|item| item.model) else {
        return Ok(false);
    };
    Ok(item
        .retired_at
        .is_none_or(|at| row.gone.is_none_or(|gone| at > gone))
        || left(view, item)?)
}

const ROW: &str = "SELECT e.finding_id,e.reference_key,e.document_id,e.payload,e.created_hlc,
   CASE WHEN e.deleted=1 THEN coalesce(e.updated_hlc,e.created_hlc) END,e.last_seen,e.absent";

/// 写一批发现之前先查一次：哪些带着旧版写的行，哪些有撤下的行。其余的不必逐条再查。
///
/// 写的过程中不会再多出旧版的行；刚撤下的发现没有在用的证据，本来就走完整的配对。
#[derive(Default)]
pub(in crate::modules::rsk) struct History {
    legacy: BTreeSet<String>,
    retired: BTreeSet<String>,
}

impl History {
    pub fn load(view: &Query<'_>, ids: &BTreeSet<&str>) -> Result<Self, SqlError> {
        let mut output = Self::default();
        for (id, legacy, retired) in view.query_all(
            &format!(
                "SELECT e.finding_id,max(e.absent IS NULL),max(e.deleted=1 AND e.last_seen<>{SUCCEEDED})
                 FROM json_each(?1) j CROSS JOIN rsk_finding_evidence e ON e.finding_id=j.value
                 GROUP BY e.finding_id"
            ),
            &[encode(ids)?.as_str().into()],
            |row| {
                Ok((
                    row.get_text(0)?,
                    row.get_i64(1)? != 0,
                    row.get_i64(2)? != 0,
                ))
            },
        )? {
            if legacy {
                output.legacy.insert(id.clone());
            }
            if retired {
                output.retired.insert(id);
            }
        }
        Ok(output)
    }

    pub fn has_legacy(&self, id: &str) -> bool {
        self.legacy.contains(id)
    }

    pub fn has_retired(&self, id: &str) -> bool {
        self.retired.contains(id)
    }
}

fn row(row: &crate::infra::db::Row<'_>) -> Result<Row, SqlError> {
    Ok(Row {
        finding: row.get_text(0)?,
        key: row.get_text(1)?,
        document: row.get_opt_text(2)?,
        payload: row.get_text(3)?,
        first: row.get_i64(4)?,
        gone: row.get_opt_i64(5)?,
        last: row.get_i64(6)?,
        absent: row.get_opt_i64(7)?.map(|absent| absent != 0),
    })
}

fn rows(view: &Query<'_>, ids: &BTreeSet<&str>) -> Result<Vec<Row>, SqlError> {
    view.query_all(
        &format!(
            "{ROW} FROM json_each(?1) j CROSS JOIN rsk_finding_evidence e ON e.finding_id=j.value
             WHERE e.last_seen<>{SUCCEEDED} ORDER BY e.finding_id,e.reference_key"
        ),
        &[encode(ids)?.as_str().into()],
        row,
    )
}

fn returning_rows(view: &Query<'_>, ids: &BTreeSet<&str>) -> Result<Vec<Row>, SqlError> {
    view.query_all(
        &format!(
            "{ROW} FROM json_each(?1) j CROSS JOIN rsk_finding_evidence e ON e.finding_id=j.value
             WHERE e.last_seen<>{SUCCEEDED} OR e.deleted=1 ORDER BY e.finding_id,e.reference_key"
        ),
        &[encode(ids)?.as_str().into()],
        row,
    )
}

/// 项目级发现的证据横跨全部资料，只取一份资料的须走索引；在用的与撤下的各有一个。
fn document_rows(view: &Query<'_>, id: &str, doc: &str) -> Result<Vec<Row>, SqlError> {
    view.query_all(
        &format!(
            "{ROW} FROM rsk_finding_evidence e INDEXED BY rsk_finding_evidence_document
             WHERE e.document_id=?2 AND e.finding_id=?1 AND e.deleted=0
             UNION ALL
             {ROW} FROM rsk_finding_evidence e INDEXED BY rsk_finding_evidence_retired
             WHERE e.document_id=?2 AND e.finding_id=?1 AND e.deleted=1"
        ),
        &[id.into(), doc.into()],
        row,
    )
}

fn document_left(view: &Query<'_>, row: &Row) -> Result<bool, SqlError> {
    let Some(document) = row.document.as_deref() else {
        return Ok(false);
    };
    let Some(gone) = row.gone else {
        return Ok(false);
    };
    // 容器成员随父件撤下时不把成员本身当作用户注销的资料。普通文件和随手记的出处
    // 撤下才触发“离开后回来”的复现语义。
    if row.last == LEFT {
        let evidence = decode::<FindingEvidence>(&row.payload)?;
        if evidence.origin == Some(TextOrigin::Ocr) {
            return Ok(true);
        }
    }
    if row.absent == Some(true) {
        return Ok(true);
    }
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM ing_provenance
           WHERE document_id=?1 AND deleted=1 AND method<>'member' AND updated_hlc>=?2)",
        &[document.into(), gone.into()],
    )? != 0)
}

/// 哪些发现的旧证据可以拿来配。已并入别人的发现，它的证据早已并过去；这次才拆出来的用自己的旧证据。
fn sources(view: &Query<'_>, ids: &BTreeSet<&str>) -> Result<BTreeSet<String>, SqlError> {
    Ok(view
        .query_all(
            "SELECT f.id FROM json_each(?1) j CROSS JOIN rsk_finding f ON f.id=j.value
             WHERE f.canonical_id=f.id OR f.canonical_id NOT IN (SELECT value FROM json_each(?1))",
            &[encode(ids)?.as_str().into()],
            |row| row.get_text(0),
        )?
        .into_iter()
        .collect())
}

fn withdrawn(
    view: &Query<'_>,
    facts: &Facts,
    items: &[(&FindingEvidence, &Row)],
) -> Result<BTreeSet<String>, SqlError> {
    let places: Vec<_> = items
        .iter()
        .filter_map(|(evidence, row)| {
            let EvidenceRef::Mention {
                mention_id,
                document_id,
                ..
            } = &evidence.reference
            else {
                return None;
            };
            let item = facts.mentions.get(mention_id)?;
            Some(resolve::MentionPlace {
                id: mention_id,
                document: document_id,
                block: &item.block_id,
                span: item.span,
                since: row.last,
            })
        })
        .collect();
    let mut output = resolve::withdrawn_mentions(view, &places)?;
    // 撤销表头列也是用户撤下，和拆出、另选解释一样不拿来抵。
    output.extend(
        facts
            .mentions
            .iter()
            .filter(|(_, item)| item.revoked)
            .map(|(id, _)| id.clone()),
    );
    // 注销资料、改掉随手记的，新版在离开那一刻已给证据行做了记号；这里只认旧版留下的行。
    for (evidence, row) in items {
        if row.absent.is_none()
            && let Some(item) = facts.mention(evidence)
            && left(view, item)?
            && let EvidenceRef::Mention { mention_id, .. } = &evidence.reference
        {
            output.insert(mention_id.clone());
        }
    }
    Ok(output)
}

/// 提及是不是与资料的某个出处同时退役的。资料整个离开时如此，只撤随手记、模型的结果跟着退役时也如此。
fn left(view: &Query<'_>, item: &extract::EvidenceMention) -> Result<bool, SqlError> {
    item.retired_at.map_or(Ok(false), |at| {
        ingest::origin_retired_at(view, &item.document_id, at)
    })
}

/// 旧版的结果里有没有随资料离开而退役的。
pub(super) fn any_left(view: &Query<'_>, ids: &BTreeSet<&str>) -> Result<bool, SqlError> {
    for item in extract::evidence_mentions(view, ids)?.values() {
        if left(view, item)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// 用户让这份资料离开了：它的证据不再拿来抵以后的新编号。须与离开同一事务。
pub(super) fn leave(tx: &mut crate::infra::db::Tx<'_>, doc: &str) -> Result<(), SqlError> {
    for index in ["document", "retired"] {
        let deleted = i64::from(index == "retired");
        tx.execute(
            &format!(
                "UPDATE rsk_finding_evidence INDEXED BY rsk_finding_evidence_{index}
                 SET last_seen={LEFT} WHERE document_id=?1 AND deleted={deleted} AND last_seen>0"
            ),
            &[doc.into()],
        )?;
    }
    Ok(())
}

fn is_withdrawn(set: &BTreeSet<String>, evidence: &FindingEvidence) -> bool {
    matches!(&evidence.reference, EvidenceRef::Mention { mention_id, .. } if set.contains(mention_id))
}

/// 旧版把换编号当成新增写下的时间，按当时那次换写认回。
///
/// 旧版在同一个事务里撤下旧编号、写入新编号，两个时刻相同。同一组里新的不多于旧的才认；
/// 多出来的可能是真新增，分不清就不改。
fn recover(view: &Query<'_>, finding: &str, rows: &mut [Row]) -> Result<(), SqlError> {
    let own: Vec<_> = (0..rows.len())
        .filter(|&i| rows[i].finding == finding)
        .collect();
    let gone: BTreeSet<_> = own.iter().filter_map(|&i| rows[i].gone).collect();
    let steps: BTreeSet<_> = own
        .iter()
        .filter(|&&i| rows[i].absent.is_none())
        .map(|&i| rows[i].first)
        .filter(|time| gone.contains(time))
        .collect();
    if steps.is_empty() {
        return Ok(());
    }
    let mut parsed = BTreeMap::new();
    for &i in &own {
        if steps.contains(&rows[i].first) || rows[i].gone.is_some_and(|at| steps.contains(&at)) {
            parsed.insert(i, decode::<FindingEvidence>(&rows[i].payload)?);
        }
    }
    let facts = Facts::load(view, parsed.values())?;
    let items: Vec<_> = parsed.iter().map(|(&i, e)| (e, &rows[i])).collect();
    let withdrawn = withdrawn(view, &facts, &items)?;
    // 后一次换写要接着前一次认回的时间，所以按次序来，而写入时刻始终用旧版记下的。
    let written: BTreeMap<_, _> = own.iter().map(|&i| (i, rows[i].first)).collect();
    for step in steps {
        let mut old = Vec::new();
        let mut new = Vec::new();
        let mut new_rows = Vec::new();
        for (&i, evidence) in &parsed {
            let Some(place) = facts.place(evidence)? else {
                continue;
            };
            if written[&i] == step && rows[i].absent.is_none() {
                new.push(New {
                    key: rows[i].key.clone(),
                    group: place.group,
                    place: place.at,
                    revision: place.revision,
                    withdrawn: false,
                });
                new_rows.push(i);
            } else if rows[i].gone == Some(step)
                && rows[i].last != SUCCEEDED
                && rows[i].last != LEFT
                && !is_withdrawn(&withdrawn, evidence)
                && renumbered(&facts, evidence, step)
            {
                old.push(Old {
                    row: i,
                    group: place.group,
                    place: place.at,
                    first: rows[i].first,
                    after: rows[i].last,
                    place_only: false,
                    returned: false,
                });
            }
        }
        // 当时换了编号又被拆出去的不在这条发现里，也占着旧的处数。
        for item in successors(view, parsed.values(), &old, Some(step))? {
            new.push(item);
            new_rows.push(usize::MAX);
        }
        let mut balance: BTreeMap<Group, i64> = BTreeMap::new();
        for item in &old {
            *balance.entry(item.group.clone()).or_default() += 1;
        }
        for item in &new {
            *balance.entry(item.group.clone()).or_default() -= 1;
        }
        old.retain(|item| balance[&item.group] >= 0);
        new_rows = new_rows
            .into_iter()
            .zip(&new)
            .filter(|(_, item)| balance[&item.group] >= 0)
            .map(|(i, _)| i)
            .collect();
        new.retain(|item| balance[&item.group] >= 0);
        let (matched, _) = pair(&old, &new);
        let mut times = Vec::new();
        for item in matched {
            if !new[item.new].withdrawn {
                times.push((new_rows[item.new], old[item.old].first));
            }
        }
        for (i, first) in times {
            rows[i].first = rows[i].first.min(first);
        }
    }
    Ok(())
}

/// 旧版撤下的一处，当时是不是识别关着还没补做。那一代解析结果的摘要行还在，看不出的按普通撤下算。
/// 之后资料又被注销过的，算用户让它离开过，不在此列。
fn was_absent(view: &Query<'_>, facts: &Facts, row: &Row) -> Result<bool, SqlError> {
    let evidence = decode::<FindingEvidence>(&row.payload)?;
    let (Some(item), Some(gone)) = (facts.mention(&evidence), row.gone) else {
        return Ok(false);
    };
    // 风险结果先撤下、提及后来才退役的，撤下时内容还在，是别的原因。
    let Some(at) = item.retired_at.filter(|at| *at <= gone) else {
        return Ok(false);
    };
    Ok(evidence.origin == Some(TextOrigin::Ocr)
        && parse::ocr_skipped_at(view, &item.document_id, at)?
        && !ingest::origin_retired_since(view, &item.document_id, at)?)
}

/// 旧版写的行在这条发现头一次被改写或撤下之前认回，只做一次：时间改回去，撤下的再记清当时
/// 是不是识别关着，随资料离开的补上记号。发现早已撤下、升级后才再出现的也走这里。返回有没有旧版的行。
pub(super) fn restore(tx: &mut crate::infra::db::Tx<'_>, id: &str) -> Result<bool, SqlError> {
    if tx.query_view().query_i64(
        "SELECT EXISTS(SELECT 1 FROM rsk_finding_evidence WHERE finding_id=?1 AND absent IS NULL)
           AND EXISTS(SELECT 1 FROM rsk_finding_evidence WHERE finding_id=?1 AND deleted=1)",
        &[id.into()],
    )? == 0
    {
        return Ok(false);
    }
    let mut absent = Vec::new();
    let mut gone_with_document = Vec::new();
    let changed: Vec<_> = {
        let view = tx.query_view();
        let mut rows = rows(&view, &BTreeSet::from([id]))?;
        let before: Vec<_> = rows.iter().map(|row| row.first).collect();
        recover(&view, id, &mut rows)?;
        let old: Vec<_> = rows
            .iter()
            .filter(|row| row.absent.is_none() && row.gone.is_some())
            .collect();
        let evidence = old
            .iter()
            .map(|row| decode::<FindingEvidence>(&row.payload))
            .collect::<Result<Vec<_>, _>>()?;
        let facts = Facts::load(&view, evidence.iter())?;
        for (row, evidence) in old.into_iter().zip(&evidence) {
            if was_absent(&view, &facts, row)? {
                absent.push(row.key.clone());
            } else if let Some(item) = facts.mention(evidence)
                && row.last > SUCCEEDED
                && left(&view, item)?
            {
                gone_with_document.push(row.key.clone());
            }
        }
        rows.into_iter()
            .zip(before)
            .filter(|(row, before)| row.first != *before)
            .map(|(row, _)| (row.key, row.first))
            .collect()
    };
    if !changed.is_empty() {
        tx.execute(
            "UPDATE rsk_finding_evidence AS e SET created_hlc=json_extract(j.value,'$[1]')
             FROM json_each(?2) j WHERE e.finding_id=?1 AND e.reference_key=json_extract(j.value,'$[0]')",
            &[id.into(), encode(&changed)?.as_str().into()],
        )?;
    }
    if !gone_with_document.is_empty() {
        tx.execute(
            &format!(
                "UPDATE rsk_finding_evidence SET last_seen={LEFT} WHERE finding_id=?1 AND deleted=1
                 AND reference_key IN (SELECT value FROM json_each(?2))"
            ),
            &[id.into(), encode(&gone_with_document)?.as_str().into()],
        )?;
    }
    tx.execute(
        "UPDATE rsk_finding_evidence SET absent=reference_key IN (SELECT value FROM json_each(?2))
         WHERE finding_id=?1 AND deleted=1 AND absent IS NULL",
        &[id.into(), encode(&absent)?.as_str().into()],
    )?;
    Ok(true)
}

/// 算出每条证据的首次出现时间。须在改动任何发现行之前调用。
pub(super) fn plan(
    view: &Query<'_>,
    draft: &FindingDraft,
    ids: &BTreeSet<&str>,
    now: i64,
) -> Result<Plan, SqlError> {
    plan_with_left(view, draft, ids, now, false)
}

/// 资料注销后又回到同一份资料时，允许只认回这份资料留下的证据。
pub(super) fn plan_returning(
    view: &Query<'_>,
    draft: &FindingDraft,
    ids: &BTreeSet<&str>,
    now: i64,
) -> Result<Plan, SqlError> {
    plan_with_left(view, draft, ids, now, true)
}

fn plan_with_left(
    view: &Query<'_>,
    draft: &FindingDraft,
    ids: &BTreeSet<&str>,
    now: i64,
    allow_left: bool,
) -> Result<Plan, SqlError> {
    let mut rows = if allow_left {
        returning_rows(view, ids)?
    } else {
        rows(view, ids)?
    };
    let mut plan = Plan::default();
    if rows.is_empty() {
        return Ok(plan);
    }
    // 拆开合并时，先写的一条会在同一事务里撤下另一条，那不算早已不在。
    for row in rows.iter_mut().filter(|row| row.gone == Some(now)) {
        row.gone = None;
    }
    let sources = sources(view, ids)?;
    let mut latest: BTreeMap<(&str, Option<&str>), i64> = BTreeMap::new();
    let mut own: BTreeMap<&str, i64> = BTreeMap::new();
    for row in rows.iter().filter(|row| row.last != SUCCEEDED) {
        let last = latest
            .entry((row.finding.as_str(), row.document.as_deref()))
            .or_default();
        *last = (*last).max(row.last);
        own.entry(row.key.as_str())
            .and_modify(|first| *first = (*first).min(row.first))
            .or_insert(row.first);
    }
    // 同一处可能同时在几条要合并的发现里，只留时间最早的一行。
    let mut pool: BTreeMap<&str, usize> = BTreeMap::new();
    for (index, row) in rows.iter().enumerate() {
        let latest_ok = latest[&(row.finding.as_str(), row.document.as_deref())] == row.last
            || allow_left && row.last == LEFT;
        if row.last == SUCCEEDED && row.gone.is_none()
            || row.last == LEFT && !allow_left
            || !sources.contains(&row.finding)
            || !latest_ok
        {
            continue;
        }
        let slot = pool.entry(row.key.as_str()).or_insert(index);
        if row.first < rows[*slot].first {
            *slot = index;
        }
    }
    let mut fresh = Vec::new();
    for evidence in &draft.evidence {
        let key = evidence_key(evidence)?;
        if let Some(&first) = own.get(key.as_str()) {
            plan.first.insert(key.clone(), first);
        }
        if let Some(index) = pool.remove(key.as_str()) {
            if allow_left
                && ((evidence_document(&evidence.reference) == rows[index].document.as_deref()
                    && document_left(view, &rows[index])?)
                    || draft.subkind == "private_key" && rows[index].gone.is_some()
                    || draft.subkind == "password" && rows[index].gone.is_some())
            {
                plan.returned.insert(key.clone());
            }
            if is_unplaced(&rows[index].payload)? {
                plan.unplaced.insert(key);
            }
        } else {
            fresh.push((key, evidence));
        }
    }
    if pool.is_empty() {
        return Ok(plan);
    }
    let gone: Vec<(usize, FindingEvidence)> = pool
        .values()
        .map(|&index| Ok((index, decode(&rows[index].payload)?)))
        .collect::<Result<_, SqlError>>()?;
    let facts = Facts::load(
        view,
        gone.iter()
            .map(|(_, evidence)| evidence)
            .chain(fresh.iter().map(|(_, evidence)| *evidence)),
    )?;
    let items: Vec<_> = gone.iter().map(|(i, e)| (e, &rows[*i])).collect();
    let withdrawn = withdrawn(view, &facts, &items)?;
    let mut old = Vec::new();
    for (index, evidence) in &gone {
        let row = &rows[*index];
        let document_left = document_left(view, row)?;
        let ocr_return = document_left
            && decode::<FindingEvidence>(&row.payload)?.origin == Some(TextOrigin::Ocr);
        let private_key_return = draft.subkind == "private_key" && row.gone.is_some();
        let password_return =
            draft.subkind == "password" && row.gone.is_some() && row.document.is_none();
        let returning = allow_left
            && (document_left || private_key_return || password_return)
            && !ocr_return
            && matches!(
                &evidence.reference,
                EvidenceRef::Mention { document_id, .. }
                    if row.document.as_deref() == Some(document_id.as_str())
            );
        let eligible = !ocr_return
            && !is_withdrawn(&withdrawn, evidence)
            && (returning
                || renumbered(&facts, evidence, row.gone.unwrap_or(now))
                || row.absent == Some(true)
                    && facts
                        .mention(evidence)
                        .is_some_and(|item| item.retired_at.is_some()));
        if eligible && let Some(place) = facts.place(evidence)? {
            old.push(Old {
                row: *index,
                group: place.group,
                place: place.at,
                first: row.first,
                // 整类内容不在期间，别的资料可能已把计算时刻往前推，要从撤下那一刻算起。
                after: match row.gone {
                    Some(gone) if row.absent == Some(true) => gone,
                    _ => row.last,
                },
                place_only: row.gone.is_some() && !returns_by_count(view, &facts, evidence, row)?,
                returned: returning,
            });
        }
    }
    let mut new = fresh
        .into_iter()
        .filter_map(|(key, evidence)| {
            facts
                .place(evidence)
                .map(|place| {
                    place.map(|place| New {
                        key,
                        group: place.group,
                        place: place.at,
                        revision: place.revision,
                        withdrawn: false,
                    })
                })
                .transpose()
        })
        .collect::<Result<Vec<_>, _>>()?;
    let known = gone.iter().map(|(_, item)| item).chain(&draft.evidence);
    new.extend(successors(view, known, &old, None)?);
    let (matched, unplaced) = pair(&old, &new);
    let mut used = BTreeSet::new();
    for item in matched {
        let row = &rows[old[item.old].row];
        used.insert(item.old);
        if row.finding == draft.id {
            plan.succeeded.push(row.key.clone());
        }
        if new[item.new].withdrawn {
            continue;
        }
        let key = &new[item.new].key;
        if old[item.old].returned {
            plan.returned.insert(key.clone());
        }
        let first = own
            .get(key.as_str())
            .map_or(row.first, |own| row.first.min(*own));
        plan.first.insert(key.clone(), first);
        if is_unplaced(&row.payload)? {
            plan.unplaced.insert(key.clone());
        }
    }
    plan.unplaced
        .extend(unplaced.into_iter().map(|index| new[index].key.clone()));
    plan.waiting = old
        .iter()
        .enumerate()
        .filter(|(index, item)| !used.contains(index) && rows[item.row].finding == draft.id)
        .map(|(_, item)| rows[item.row].key.clone())
        .collect();
    Ok(plan)
}

/// 给没有规范值的私钥提及寻找换版前的发现编号。
///
/// 这类发现的锚点本来就是提及编号，抽取器换版后编号会改变。只在同一份资料的全部证据都能
/// 由旧发现按原值和位置配上，并且候选唯一时接回，避免同一资料多处同值时把处置接错。
pub(crate) fn augment_mention_aliases(
    view: &Query<'_>,
    drafts: &mut [FindingDraft],
    now: i64,
) -> Result<(), SqlError> {
    for draft in drafts {
        if draft.anchor.kind != AnchorKind::Mention
            || draft.finding_type != FindingType::PlaintextCredential
            || draft.subkind != "private_key"
            || !draft.aliases.is_empty()
        {
            continue;
        }
        let documents: BTreeSet<_> = draft
            .evidence
            .iter()
            .filter_map(|evidence| match &evidence.reference {
                EvidenceRef::Mention { document_id, .. } => Some(document_id.as_str()),
                _ => None,
            })
            .collect();
        if documents.is_empty() {
            continue;
        }
        let documents_json = encode(&documents)?;
        let candidates: Vec<(String, String)> = view.query_all(
            "SELECT DISTINCT f.id,f.anchor_key FROM rsk_finding f
             JOIN rsk_finding_body b ON b.finding_id=f.id
             JOIN rsk_finding_evidence e ON e.finding_id=f.id
             WHERE f.id<>?1 AND f.anchor_kind='mention'
               AND f.finding_type='plaintext_credential'
               AND json_extract(b.payload,'$.subkind')='private_key'
               AND e.document_id IN (SELECT value FROM json_each(?2))",
            &[draft.id.as_str().into(), documents_json.as_str().into()],
            |row| Ok((row.get_text(0)?, row.get_text(1)?)),
        )?;
        let current: BTreeSet<_> = draft
            .evidence
            .iter()
            .map(evidence_key)
            .collect::<Result<_, _>>()?;
        let mut matches = Vec::new();
        for (id, anchor) in candidates {
            let ids = BTreeSet::from([id.as_str()]);
            let candidate_plan = plan_returning(view, draft, &ids, now)?;
            let covered = current.iter().all(|key| {
                candidate_plan.first.contains_key(key) || candidate_plan.unplaced.contains(key)
            });
            if covered {
                matches.push((id, anchor));
            }
        }
        if matches.len() == 1 {
            let (id, anchor) = matches.pop().expect("唯一候选");
            draft.aliases.push(id.clone());
            draft.alias_anchors.insert(id, anchor);
        }
    }
    Ok(())
}

/// 旧的几处换了编号，新编号在这次计算之前又被用户撤下的。它们不在这次的证据里，但占着旧的处数。
/// `known` 是这条发现里已有的证据；`at` 给出旧版那次计算的时刻，按当时在用的提及看。
fn successors<'a>(
    view: &Query<'_>,
    known: impl Iterator<Item = &'a FindingEvidence>,
    old: &[Old],
    at: Option<i64>,
) -> Result<Vec<New>, SqlError> {
    let Some(since) = old.iter().map(|item| item.after).min() else {
        return Ok(Vec::new());
    };
    let (mut ids, places) = resolve::touched_mentions(view, since)?;
    let blocks: BTreeSet<_> = places.iter().map(|(_, block)| block.as_str()).collect();
    ids.extend(extract::block_mentions(view, &blocks)?);
    for evidence in known {
        if let EvidenceRef::Mention { mention_id, .. } = &evidence.reference {
            ids.remove(mention_id);
        }
    }
    let mentions = extract::evidence_mentions(view, &ids.iter().map(String::as_str).collect())?;
    let live: Vec<_> = mentions
        .iter()
        .filter(|(_, item)| match at {
            Some(at) => item.retired_at.is_none_or(|retired| retired > at),
            None => item.retired_at.is_none() && !item.superseded,
        })
        .collect();
    let places: Vec<_> = live
        .iter()
        .map(|(id, item)| resolve::MentionPlace {
            id,
            document: &item.document_id,
            block: &item.block_id,
            span: item.span,
            since,
        })
        .collect();
    let withdrawn = resolve::withdrawn_mentions(view, &places)?;
    let groups: BTreeSet<_> = old.iter().map(|item| &item.group).collect();
    let roles: BTreeSet<_> = groups.iter().map(|group| group.0).collect();
    let mut output = Vec::new();
    for (id, item) in live {
        if !withdrawn.contains(id) {
            continue;
        }
        let (kind, value) = value(item)?;
        for role in &roles {
            let group = Group(*role, item.document_id.clone(), kind.clone(), value.clone());
            if groups.contains(&group) {
                output.push(New {
                    key: String::new(),
                    group,
                    place: Some((item.block_id.clone(), item.span)),
                    revision: item.revision,
                    withdrawn: true,
                });
            }
        }
    }
    Ok(output)
}

pub(super) fn is_unplaced(payload: &str) -> Result<bool, SqlError> {
    // 绝大多数证据没有这个标记，先看文字，免得每次都解开。
    Ok(payload.contains("\"unplaced\"") && decode::<FindingEvidence>(payload)?.unplaced)
}

/// 记下旧编号的去向。须在旧证据打墓碑之后调用。
pub(super) fn settle(
    tx: &mut crate::infra::db::Tx<'_>,
    id: &str,
    plan: &Plan,
    now: i64,
) -> Result<(), SqlError> {
    for (keys, last) in [(&plan.succeeded, SUCCEEDED), (&plan.waiting, now)] {
        if !keys.is_empty() {
            tx.execute(
                "UPDATE rsk_finding_evidence SET last_seen=?3 WHERE finding_id=?1 AND deleted=1
                 AND reference_key IN (SELECT value FROM json_each(?2))",
                &[id.into(), encode(keys)?.as_str().into(), last.into()],
            )?;
        }
    }
    Ok(())
}

/// 记下撤下的证据当时是不是整类内容都没有。`docs` 是这一批算完的资料，`findings` 是这次写过或撤下的发现。
/// 须在全部发现写完之后、同一事务里调用。
pub(in crate::modules::rsk) fn mark_absent(
    tx: &mut crate::infra::db::Tx<'_>,
    docs: &BTreeSet<&str>,
    findings: &BTreeSet<&str>,
) -> Result<(), SqlError> {
    let now = tx.hlc_packed();
    // 多数资料没有要改的，先一次挑出来，不逐份去读解析结果与提及。
    let marked: Vec<_> = tx.query_all(
        "SELECT e.document_id FROM json_each(?1) j
           CROSS JOIN rsk_finding_evidence e INDEXED BY rsk_finding_evidence_retired
             ON e.document_id=j.value
         WHERE e.deleted=1 AND e.last_seen>0 AND (e.absent=1 OR e.updated_hlc=?3)
         UNION SELECT e.document_id FROM json_each(?2) j
           CROSS JOIN rsk_finding_evidence e ON e.finding_id=j.value
         WHERE e.deleted=1 AND e.last_seen>0 AND e.updated_hlc=?3 AND e.document_id IS NOT NULL",
        &[
            encode(docs)?.as_str().into(),
            encode(findings)?.as_str().into(),
            now.into(),
        ],
        |row| row.get_text(0),
    )?;
    for doc in marked.iter().map(String::as_str) {
        // 旧版里就注销了、升级后才第一次算到的：离开那一刻没人做记号，现在补上。
        if !ingest::search_document(&tx.query_view(), doc)? {
            leave(tx, doc)?;
            tx.execute(
                "UPDATE rsk_finding_evidence INDEXED BY rsk_finding_evidence_retired SET absent=0
                 WHERE document_id=?1 AND deleted=1 AND updated_hlc=?2 AND absent IS NOT 0",
                &[doc.into(), now.into()],
            )?;
            continue;
        }
        let (skipped, empty, model_waits) = {
            let view = tx.query_view();
            (
                parse::ocr_skipped(&view, doc)?,
                !extract::document_has_mentions(&view, doc)?,
                !extract::model_ran(&view, doc)?,
            )
        };
        // 补做识别后还没抽取完、模型还没重跑的，仍算不在；别的资料还没轮到算，只记这次刚撤下的。
        // 旧版留下的空值不动，等它所在的发现再出现时由 restore 认。
        tx.execute(
            "UPDATE rsk_finding_evidence AS e SET absent=n.value FROM (
               SELECT finding_id,reference_key,CASE WHEN (?3 AND json_extract(payload,'$.origin')='ocr')
                 OR (absent=1 AND (?4 OR (?6 AND json_extract(payload,'$.source')='model'))) THEN 1 ELSE 0 END AS value
               FROM rsk_finding_evidence INDEXED BY rsk_finding_evidence_retired
               WHERE document_id=?1 AND deleted=1 AND last_seen>0 AND (?5 OR updated_hlc=?2)) n
             WHERE e.finding_id=n.finding_id AND e.reference_key=n.reference_key
               AND e.absent IS NOT n.value AND (e.absent=1 OR e.updated_hlc=?2)",
            &[
                doc.into(),
                now.into(),
                skipped.into(),
                empty.into(),
                docs.contains(doc).into(),
                model_waits.into(),
            ],
        )?;
    }
    Ok(())
}

/// 一份资料里仍算数的一处证据：类型与原值，以及首次出现时间。带原值，不实现 Debug。
pub(super) struct Listed {
    pub mention: Option<String>,
    pub value: Option<(String, String)>,
    pub first: i64,
}

/// 一条发现在一份资料里列出的证据，旧版错记的时间先认回。须在改动证据之前读。
pub(super) fn listed(view: &Query<'_>, id: &str, doc: &str) -> Result<Vec<Listed>, SqlError> {
    let mut rows = document_rows(view, id, doc)?;
    recover(view, id, &mut rows)?;
    // 上次计算时整份都不在的，拿最后计入的那一批做底。
    if rows.iter().any(|row| row.gone.is_none()) {
        rows.retain(|row| row.gone.is_none());
    } else {
        let last = rows.iter().map(|row| row.last).max();
        rows.retain(|row| Some(row.last) == last);
    }
    let evidence = rows
        .iter()
        .map(|row| decode::<FindingEvidence>(&row.payload))
        .collect::<Result<Vec<_>, _>>()?;
    let facts = Facts::load(view, evidence.iter())?;
    evidence
        .iter()
        .zip(&rows)
        .map(|(evidence, row)| {
            Ok(Listed {
                mention: match &evidence.reference {
                    EvidenceRef::Mention { mention_id, .. } => Some(mention_id.clone()),
                    _ => None,
                },
                value: facts.mention(evidence).map(value).transpose()?,
                first: row.first,
            })
        })
        .collect()
}

fn value(item: &extract::EvidenceMention) -> Result<(String, String), SqlError> {
    let value = item.normalized.as_ref().unwrap_or(&item.raw).clone();
    Ok((enum_code(&item.entity_type)?, value))
}

/// 实体类型与原值，只在内存里比较。
pub(super) type Value = (String, String);

/// 提及编号到类型与原值，以及它是不是因重新抽取没了。
pub(super) fn values(
    view: &Query<'_>,
    ids: &BTreeSet<&str>,
) -> Result<BTreeMap<String, (Value, bool)>, SqlError> {
    extract::evidence_mentions(view, ids)?
        .iter()
        .map(|(id, item)| {
            let gone = (item.retired_at.is_some() || item.superseded) && !item.revoked;
            Ok((id.clone(), (value(item)?, gone)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group() -> Group {
        Group(
            EvidenceRole::Location,
            "doc".into(),
            "credential".into(),
            "值".into(),
        )
    }

    fn at(block: &str, start: u32) -> Option<(String, Span)> {
        Some((
            block.into(),
            Span {
                start,
                end: start + 4,
            },
        ))
    }

    fn old(row: usize, block: &str, first: i64) -> Old {
        Old {
            row,
            group: group(),
            place: at(block, 0),
            first,
            after: 100,
            place_only: false,
            returned: false,
        }
    }

    fn new(block: &str, start: u32, revision: i64) -> New {
        New {
            key: String::new(),
            group: group(),
            place: at(block, start),
            revision,
            withdrawn: false,
        }
    }

    fn matched(old: &[Old], new: &[New]) -> (Vec<(usize, usize)>, Vec<usize>) {
        let (pairs, unplaced) = pair(old, new);
        let mut pairs: Vec<_> = pairs.iter().map(|item| (item.old, item.new)).collect();
        pairs.sort_unstable();
        (pairs, unplaced.into_iter().collect())
    }

    #[test]
    fn grf_008_pairs_by_place_before_count_and_marks_what_cannot_be_placed() {
        // 位置对得上的先配，多出来的一处就是确定的。
        let news = [new("b", 2, 200), new("a", 0, 200)];
        assert_eq!(matched(&[old(0, "a", 10)], &news), (vec![(0, 1)], vec![]));
        // 位置都对不上时只有处数可信，两处都标出来。
        let news = [new("x", 0, 200), new("y", 0, 200)];
        assert_eq!(
            matched(&[old(0, "a", 10)], &news),
            (vec![(0, 0)], vec![0, 1])
        );
        // 旧的多时取较晚的时间，已经提示过的新增不会消失。
        let olds = [old(0, "a", 10), old(1, "b", 90)];
        assert_eq!(matched(&olds, &[new("x", 0, 200)]), (vec![(1, 0)], vec![]));
    }

    #[test]
    fn grf_008_returning_occurrence_is_recognised_by_place_only() {
        let away = |block, first| Old {
            place_only: true,
            ..old(0, block, first)
        };
        // 读回来一处、同时真新增一处：只认回位置对得上的那一处。
        let news = [new("x", 0, 200), new("a", 2, 200)];
        assert_eq!(matched(&[away("a", 10)], &news), (vec![(0, 1)], vec![]));
        assert_eq!(
            matched(&[away("a", 10)], &[new("x", 0, 200)]),
            (vec![], vec![]),
            "认不出的算新增"
        );
    }

    #[test]
    fn grf_008_relations_and_external_references_are_recognised_after_renumbering() {
        let evidence = |reference: serde_json::Value| -> FindingEvidence {
            serde_json::from_value(serde_json::json!({"reference":reference,"role":"support"}))
                .unwrap()
        };
        let relation = |id: &str| evidence(serde_json::json!({"kind":"relation","relation_id":id}));
        let external = |block: &str, target: &str| {
            evidence(
                serde_json::json!({"kind":"external_reference","document_id":"doc",
                "ref_kind":"external_image","target_key":target,"block_id":block}),
            )
        };
        let identity = |group: &str, rejected| graph::RelationIdentity {
            group: group.into(),
            rejected,
        };
        let facts = Facts {
            mentions: BTreeMap::new(),
            relations: BTreeMap::from([
                ("old".into(), identity("甲到乙", false)),
                ("new".into(), identity("甲到乙", false)),
                ("else".into(), identity("甲到丙", false)),
                ("refused".into(), identity("甲到乙", true)),
            ]),
        };
        let group = |item: &FindingEvidence| facts.place(item).ok().flatten().unwrap().group;
        assert!(group(&relation("old")) == group(&relation("new")));
        assert!(group(&relation("old")) != group(&relation("else")));
        assert!(renumbered(&facts, &relation("old"), 1));
        assert!(
            !renumbered(&facts, &relation("refused"), 1),
            "驳回的不拿来配"
        );
        assert!(group(&external("a", "t1")) == group(&external("b", "t1")));
        assert!(group(&external("a", "t1")) != group(&external("b", "t2")));
        assert!(renumbered(&facts, &external("a", "t1"), 1));
    }

    #[test]
    fn grf_008_withdrawn_successor_takes_the_old_one_first() {
        let away = New {
            withdrawn: true,
            ..new("x", 0, 200)
        };
        // 两处都对不上位置：撤下的那处占掉旧的，剩下的是真新增。
        assert_eq!(
            matched(&[old(0, "a", 10)], &[new("y", 0, 200), away]),
            (vec![(0, 1)], vec![])
        );
    }

    #[test]
    fn grf_008_twenty_thousand_occurrences_pair_without_quadratic_work() {
        const N: usize = 20_000;
        let olds: Vec<_> = (0..N).map(|i| old(i, &format!("a{i}"), 10)).collect();
        let news: Vec<_> = (0..=N).map(|i| new(&format!("b{i}"), 0, 200)).collect();
        let (pairs, unplaced) = matched(&olds, &news);
        assert_eq!(pairs.len(), N);
        assert_eq!(unplaced.len(), N + 1);
    }

    #[test]
    fn grf_008_mention_that_already_existed_never_takes_an_old_time() {
        // 上次计算时已经抽出来却没有算进来，这次才算，是用户放进来的。
        assert_eq!(
            matched(&[old(0, "a", 10)], &[new("x", 0, 99)]),
            (vec![], vec![])
        );
        assert_eq!(
            matched(&[old(0, "a", 10)], &[new("a", 0, 99), new("x", 0, 200)]),
            (vec![(0, 1)], vec![])
        );
    }
}
