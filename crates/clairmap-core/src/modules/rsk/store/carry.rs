//! 证据换了编号时沿用原来的首次出现时间。
//!
//! 提及编号由块编号算出，解析器换版或扫描件重新识别后会整批改变。资料没有变，处置就不该变，
//! 所以写结果前先认出“同一处换了编号”，只有多出来的才算处置后新增。
//!
//! 只在这份资料最近一次计入的那一批里找旧的一处。用户撤下的、已由新编号接替的都不参与。

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::finding::{EvidenceRef, FindingEvidence};
use clairmap_contracts::{common::Span, finding::EvidenceRole, ir::TextOrigin};
use clairmap_rules::risk::FindingDraft;

use super::{decode, encode, enum_code, evidence_key};
use crate::infra::db::{Query, SqlError};
use crate::modules::{extract, graph, resolve};

/// `last_seen` 为此值的证据行已由新编号接替，它的首次出现时间已经移交。
const SUCCEEDED: i64 = 0;

struct Row {
    finding: String,
    key: String,
    document: Option<String>,
    payload: String,
    first: i64,
    gone: Option<i64>,
    last: i64,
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
}

struct New {
    key: String,
    group: Group,
    place: Option<(String, Span)>,
    revision: i64,
}

struct Matched {
    old: usize,
    new: usize,
}

fn overlaps(a: &Option<(String, Span)>, b: &Option<(String, Span)>) -> bool {
    matches!((a, b), (Some((a, x)), Some((b, y))) if a == b && x.start < y.end && y.start < x.end)
}

/// 先配位置相同或重叠的，其余按处数配。旧的多时取较晚的时间，宁可多提醒。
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
    for (mut old_items, mut new_items) in groups.into_values() {
        if old_items.is_empty() {
            continue;
        }
        old_items.retain(|&o| {
            let found = new_items.iter().position(|&n| {
                new[n].revision > old[o].after && overlaps(&old[o].place, &new[n].place)
            });
            if let Some(position) = found {
                output.push(Matched {
                    old: o,
                    new: new_items.remove(position),
                });
            }
            found.is_none()
        });
        old_items.retain(|&o| !old[o].place_only);
        old_items.sort_by_key(|&o| std::cmp::Reverse((old[o].first, old[o].row)));
        let earliest = old_items.iter().map(|&o| old[o].after).min();
        let mut times = BTreeSet::new();
        let mut counted = Vec::new();
        for o in old_items {
            let Some(position) = new_items
                .iter()
                .position(|&n| new[n].revision > old[o].after)
            else {
                continue;
            };
            let n = new_items.remove(position);
            times.insert(old[o].first);
            counted.push(n);
            output.push(Matched { old: o, new: n });
        }
        if counted.is_empty() {
            continue;
        }
        let extra: Vec<_> = new_items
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
/// 或者这份资料的识别文字一处都没有（识别关着、还没补做）。那不是少读，补上后照常配。
fn returns_by_count(facts: &Facts, evidence: &FindingEvidence, last: i64, ocr_seen: bool) -> bool {
    let EvidenceRef::Mention { .. } = &evidence.reference else {
        // 关系与外部引用的身份不含位置，配得上就是同一条。
        return true;
    };
    facts.mention(evidence).is_some_and(|item| {
        if item.model {
            item.retired_at.is_none_or(|at| at > last)
        } else {
            evidence.origin == Some(TextOrigin::Ocr) && !ocr_seen
        }
    })
}

fn rows(view: &Query<'_>, ids: &BTreeSet<&str>) -> Result<Vec<Row>, SqlError> {
    view.query_all(
        "SELECT e.finding_id,e.reference_key,e.document_id,e.payload,e.created_hlc,
           CASE WHEN e.deleted=1 THEN coalesce(e.updated_hlc,e.created_hlc) END,e.last_seen
         FROM json_each(?1) j CROSS JOIN rsk_finding_evidence e ON e.finding_id=j.value
         ORDER BY e.finding_id,e.reference_key",
        &[encode(ids)?.as_str().into()],
        |row| {
            Ok(Row {
                finding: row.get_text(0)?,
                key: row.get_text(1)?,
                document: row.get_opt_text(2)?,
                payload: row.get_text(3)?,
                first: row.get_i64(4)?,
                gone: row.get_opt_i64(5)?,
                last: row.get_i64(6)?,
            })
        },
    )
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
    items: &[(&FindingEvidence, i64)],
) -> Result<BTreeSet<String>, SqlError> {
    let places: Vec<_> = items
        .iter()
        .filter_map(|(evidence, since)| {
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
                since: *since,
            })
        })
        .collect();
    resolve::withdrawn_mentions(view, &places)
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
    let items: Vec<_> = parsed.iter().map(|(&i, e)| (e, rows[i].last)).collect();
    let withdrawn = withdrawn(view, &facts, &items)?;
    // 后一次换写要接着前一次认回的时间，所以按次序来，而写入时刻始终用旧版记下的。
    let written: BTreeMap<_, _> = own.iter().map(|&i| (i, rows[i].first)).collect();
    for step in steps {
        let mut old = Vec::new();
        let mut new = Vec::new();
        for (&i, evidence) in &parsed {
            let Some(place) = facts.place(evidence)? else {
                continue;
            };
            if written[&i] == step {
                new.push(New {
                    key: rows[i].key.clone(),
                    group: place.group,
                    place: place.at,
                    revision: place.revision,
                });
            } else if rows[i].gone == Some(step)
                && rows[i].last != SUCCEEDED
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
                });
            }
        }
        let mut balance: BTreeMap<Group, i64> = BTreeMap::new();
        for item in &old {
            *balance.entry(item.group.clone()).or_default() += 1;
        }
        for item in &new {
            *balance.entry(item.group.clone()).or_default() -= 1;
        }
        old.retain(|item| balance[&item.group] >= 0);
        new.retain(|item| balance[&item.group] >= 0);
        let (matched, _) = pair(&old, &new);
        let mut times = Vec::new();
        for item in matched {
            times.push((new[item.new].key.clone(), old[item.old].first));
        }
        for (key, first) in times {
            if let Some(&i) = own.iter().find(|&&i| rows[i].key == key)
                && first < rows[i].first
            {
                rows[i].first = first;
            }
        }
    }
    Ok(())
}

pub(super) fn has_retired(view: &Query<'_>, id: &str) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM rsk_finding_evidence WHERE finding_id=?1 AND deleted=1)",
        &[id.into()],
    )? != 0)
}

/// 还有没有等着读回来的旧证据。它们的 `last_seen` 要跟着每次计算往前走，不然下次就认不回了。
pub(super) fn has_waiting(view: &Query<'_>, id: &str) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM rsk_finding_evidence old WHERE old.finding_id=?1
           AND old.deleted=1 AND old.last_seen<>0 AND old.last_seen IN (
             SELECT last_seen FROM rsk_finding_evidence WHERE finding_id=?1 AND deleted=0))",
        &[id.into()],
    )? != 0)
}

/// 算出每条证据的首次出现时间。须在改动任何发现行之前调用。
pub(super) fn plan(
    view: &Query<'_>,
    draft: &FindingDraft,
    ids: &BTreeSet<&str>,
    now: i64,
    upgraded: bool,
) -> Result<Plan, SqlError> {
    let mut rows = rows(view, ids)?;
    let mut plan = Plan::default();
    if rows.is_empty() {
        return Ok(plan);
    }
    if upgraded {
        recover(view, &draft.id, &mut rows)?;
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
        if row.last == SUCCEEDED
            || !sources.contains(&row.finding)
            || latest[&(row.finding.as_str(), row.document.as_deref())] != row.last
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
    let items: Vec<_> = gone.iter().map(|(i, e)| (e, rows[*i].last)).collect();
    let withdrawn = withdrawn(view, &facts, &items)?;
    // 上次计算时还有识别文字的资料，只在有旧证据早已不在时才需要看。
    let mut ocr_seen = BTreeSet::new();
    if gone.iter().any(|(index, _)| rows[*index].gone.is_some()) {
        for row in rows.iter().filter(|row| row.gone.is_none()) {
            if decode::<FindingEvidence>(&row.payload)?.origin == Some(TextOrigin::Ocr) {
                ocr_seen.insert((row.finding.as_str(), row.document.as_deref()));
            }
        }
    }
    let mut old = Vec::new();
    for (index, evidence) in &gone {
        let row = &rows[*index];
        let eligible = !is_withdrawn(&withdrawn, evidence)
            && renumbered(&facts, evidence, row.gone.unwrap_or(now));
        if eligible && let Some(place) = facts.place(evidence)? {
            old.push(Old {
                row: *index,
                group: place.group,
                place: place.at,
                first: row.first,
                after: row.last,
                place_only: row.gone.is_some()
                    && !returns_by_count(
                        &facts,
                        evidence,
                        row.last,
                        ocr_seen.contains(&(row.finding.as_str(), row.document.as_deref())),
                    ),
            });
        }
    }
    let new = fresh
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
                    })
                })
                .transpose()
        })
        .collect::<Result<Vec<_>, _>>()?;
    let (matched, unplaced) = pair(&old, &new);
    let mut used = BTreeSet::new();
    for item in matched {
        let row = &rows[old[item.old].row];
        let key = &new[item.new].key;
        let first = own
            .get(key.as_str())
            .map_or(row.first, |own| row.first.min(*own));
        plan.first.insert(key.clone(), first);
        if is_unplaced(&row.payload)? {
            plan.unplaced.insert(key.clone());
        }
        used.insert(item.old);
        if row.finding == draft.id {
            plan.succeeded.push(row.key.clone());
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
        }
    }

    fn new(block: &str, start: u32, revision: i64) -> New {
        New {
            key: String::new(),
            group: group(),
            place: at(block, start),
            revision,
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
