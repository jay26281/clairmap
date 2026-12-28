//! 汇总类发现（大量个人信息、凭据集中存放）实际计入的值。
//!
//! 这两类发现每类只列 20 处样例。样例换人不等于有新增，新增也不一定进样例，
//! 所以另记一份计入名单：处置后才首次计入的才算新增。名单只有实体编号。

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::finding::{AnchorKind, FindingType};
use clairmap_rules::risk::{CountedValue, MAX_SAMPLES_PER_CATEGORY};

use super::{Payload, carry, decode, encode, enum_code};
use crate::infra::db::{Query, SqlError, Tx, parse_enum};

const PII: &str = "('sensitive_pii','general_pii')";

/// 这条发现按计入名单判断新增。
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Scope {
    Pii,
    Credential,
    Project,
}

impl Scope {
    fn of(kind: FindingType, anchor: AnchorKind) -> Option<Self> {
        match (kind, anchor) {
            (FindingType::BulkPiiExposure, AnchorKind::Project) => Some(Self::Project),
            (FindingType::BulkPiiExposure, AnchorKind::Document) => Some(Self::Pii),
            (FindingType::BulkCredentialExposure, AnchorKind::Document) => Some(Self::Credential),
            _ => None,
        }
    }
}

fn is_pii(category: &str) -> bool {
    matches!(category, "sensitive_pii" | "general_pii")
}

/// 换版后头一次计算整份没读到、又没列进样例的旧值，只留处数，用这个开头的编号占位。
const UNREAD: &str = "unread_";

/// 名单里的一行，在用的与撤下的都读。没有实体的秘密、换版时留下的旧样例用提及编号（`men_` 开头）。
struct Seen {
    category: String,
    id: String,
    first: i64,
    project: Option<i64>,
    updated: i64,
    live: bool,
}

fn seen(view: &Query<'_>, doc: &str) -> Result<Vec<Seen>, SqlError> {
    view.query_all(
        "SELECT category,entity_id,created_hlc,project_hlc,coalesce(updated_hlc,created_hlc),deleted=0
         FROM rsk_counted_value WHERE document_id=?1",
        &[doc.into()],
        |row| {
            Ok(Seen {
                category: row.get_text(0)?,
                id: row.get_text(1)?,
                first: row.get_i64(2)?,
                project: row.get_opt_i64(3)?,
                updated: row.get_i64(4)?,
                live: row.get_i64(5)? != 0,
            })
        },
    )
}

struct Owner {
    id: String,
    scope: Scope,
    first: i64,
    decided: bool,
}

/// 计入这份资料的汇总发现：资料级两类与项目级个人信息。
fn owners(view: &Query<'_>, doc: &str) -> Result<Vec<Owner>, SqlError> {
    let rows = view.query_all(
        "SELECT f.id,f.finding_type,f.anchor_kind,f.created_hlc,
           EXISTS(SELECT 1 FROM rsk_decision d WHERE d.finding_id=f.id)
         FROM rsk_finding f WHERE f.deleted=0
           AND ((f.anchor_kind='document' AND f.anchor_key=?1) OR (f.anchor_kind='project' AND f.anchor_key='pii'))",
        &[doc.into()],
        |row| {
            let kind = parse_enum(&row.get_text(1)?).ok_or_else(|| SqlError::row_shape(1))?;
            let anchor = parse_enum(&row.get_text(2)?).ok_or_else(|| SqlError::row_shape(2))?;
            let (id, first) = (row.get_text(0)?, row.get_i64(3)?);
            let decided = row.get_i64(4)? != 0;
            Ok(Scope::of(kind, anchor).map(|scope| Owner { id, scope, first, decided }))
        },
    )?;
    Ok(rows.into_iter().flatten().collect())
}

/// 换版后头一次计入一份资料：旧结果没有名单，用旧样例、旧成员表与旧处数做底。
struct Legacy {
    /// 与 `values` 同序，资料级与项目级各自的首次计入时刻。
    first: Vec<Option<i64>>,
    project: Vec<Option<i64>>,
    /// 旧结果里有、这次没读到的，留作墓碑，读回来时沿用。
    missing: BTreeMap<(String, String), Times>,
    /// 超过样例上限、只核了处数的已处置发现。
    count_only: Vec<String>,
}

/// 旧样例的实体类型归到哪一类，与规则里的归类一致。
fn sample_category(kind: &str, credential: bool) -> &str {
    if credential {
        return kind;
    }
    match kind {
        "id_card" | "bank_card" | "id_document" | "financial_account" => "sensitive_pii",
        _ => "general_pii",
    }
}

fn legacy(view: &Query<'_>, doc: &str, values: &[CountedValue]) -> Result<Legacy, SqlError> {
    let mut output = Legacy {
        first: vec![None; values.len()],
        project: vec![None; values.len()],
        missing: BTreeMap::new(),
        count_only: Vec::new(),
    };
    let owners = owners(view, doc)?;
    if owners.is_empty() {
        return Ok(output);
    }
    // 旧版里离开过、这次才回来的，不拿旧结果做底。
    for owner in &owners {
        let listed = carry::listed(view, &owner.id, doc)?;
        let ids = listed.iter().filter_map(|item| item.mention.as_deref());
        if carry::any_left(view, &ids.collect())? {
            return Ok(output);
        }
    }
    let categories = values
        .iter()
        .map(|value| enum_code(&value.category))
        .collect::<Result<Vec<_>, _>>()?;
    let mentions = values
        .iter()
        .flat_map(|value| value.mentions.iter().map(String::as_str))
        .collect();
    let current = carry::values(view, &mentions)?;
    // 个人信息旧版就按资料记着全部成员，不必只看样例。
    let members: BTreeMap<_, _> = view
        .query_all(
            "SELECT entity_id,category FROM rsk_value_ref WHERE document_id=?1",
            &[doc.into()],
            |row| Ok((row.get_text(0)?, row.get_text(1)?)),
        )?
        .into_iter()
        .collect();
    let present: BTreeSet<_> = values
        .iter()
        .flat_map(|value| std::iter::once(&value.canonical).chain(&value.ids))
        .collect();
    let known: BTreeSet<_> = current.values().map(|(value, _)| value).collect();
    for owner in owners {
        let listed = carry::listed(view, &owner.id, doc)?;
        let mut missing = false;
        let credential = owner.scope == Scope::Credential;
        // 旧样例里有、这次没读到的几处，已经单独留了记录。各类分开记，不从别的类里扣。
        let mut kept: BTreeMap<String, u64> = BTreeMap::new();
        let read = categories
            .iter()
            .any(|category| is_pii(category) != credential);
        let mut times: BTreeMap<_, i64> = BTreeMap::new();
        let mut keep = |category: &str, id: String, first: i64| {
            let slot = output
                .missing
                .entry((category.to_owned(), id))
                .or_insert((first, None));
            if owner.scope == Scope::Project {
                slot.1 = Some(first);
            } else {
                slot.0 = first;
            }
        };
        if owner.scope != Scope::Credential {
            for (id, category) in members.iter().filter(|(id, _)| !present.contains(id)) {
                keep(category, id.clone(), owner.first);
            }
        }
        for item in listed {
            match item.value {
                Some(value) => {
                    if (owner.scope == Scope::Credential || members.is_empty())
                        && !known.contains(&value)
                        && let Some(id) = item.mention
                    {
                        // 样例只有提及编号，读回来时按类型与原值认。
                        let category = sample_category(&value.0, credential);
                        keep(category, id, item.first);
                        *kept.entry(category.to_owned()).or_default() += 1;
                    }
                    let time = times.entry(value).or_insert(item.first);
                    *time = (*time).min(item.first);
                }
                None => missing = true,
            }
        }
        let target = if owner.scope == Scope::Project {
            &mut output.project
        } else {
            &mut output.first
        };
        let mut matched: BTreeMap<&str, u64> = BTreeMap::new();
        for (index, value) in values.iter().enumerate() {
            if is_pii(&categories[index]) == (owner.scope == Scope::Credential) {
                continue;
            }
            let time = value
                .mentions
                .iter()
                .filter_map(|id| times.get(&current.get(id)?.0).copied())
                .min()
                .or_else(|| {
                    (owner.scope != Scope::Credential
                        && std::iter::once(&value.canonical)
                            .chain(&value.ids)
                            .any(|id| members.contains_key(id)))
                    .then_some(owner.first)
                });
            if time.is_some() {
                target[index] = time;
                *matched.entry(categories[index].as_str()).or_default() += 1;
            }
        }
        // 个人信息有旧成员表的已经逐个对过。
        if !credential && !members.is_empty() {
            continue;
        }
        // 项目级结果按资料列着处数，资料越多越大。里面没有这份资料就不必解开。
        let counts = view
            .query_opt(
                // 更早的版本把明细放在发现那一行，重算时才搬走，两处都看。
                "SELECT payload FROM (SELECT coalesce((SELECT b.payload FROM rsk_finding_body b
                   WHERE b.finding_id=f.id AND b.deleted=0),f.payload) AS payload
                 FROM rsk_finding f WHERE f.id=?1) WHERE instr(payload,?2)>0",
                &[owner.id.as_str().into(), doc.into()],
                |row| decode::<Payload>(&row.get_text(0)?),
            )?
            .map(|payload| payload.evidence_counts)
            .unwrap_or_default();
        let mut guessed = false;
        let mut index_unread = 0;
        for count in counts.iter().filter(|count| count.document_id == doc) {
            // 没超过样例上限的，旧样例就是全部，上面已逐个对过。
            if count.count <= MAX_SAMPLES_PER_CATEGORY as u64 && !missing {
                continue;
            }
            guessed = true;
            let category = enum_code(&count.category)?;
            let known = matched.get(category.as_str()).copied().unwrap_or(0);
            let mut left = count.count.saturating_sub(known);
            left -= left.min(kept.get(category.as_str()).copied().unwrap_or(0));
            for index in 0..values.len() {
                if left > 0 && categories[index] == category && target[index].is_none() {
                    target[index] = Some(owner.first);
                    left -= 1;
                }
            }
            // 整份都没读到：处数留到读回来那次再核，只用一次。
            if !read {
                for _ in 0..left {
                    let category = if credential {
                        "credential"
                    } else {
                        "general_pii"
                    };
                    keep(category, format!("{UNREAD}{index_unread:06}"), owner.first);
                    index_unread += 1;
                }
            }
        }
        if guessed && read && owner.decided {
            output.count_only.push(owner.id);
        }
    }
    Ok(output)
}

/// 写计入名单所需的内容在拿锁前准备好。名单的时间戳在真正写入时补上。
type CountLine = (
    String,
    String,
    String,
    String,
    Option<i64>,
    Option<i64>,
    bool,
);

pub(in crate::modules::rsk) struct CountPlan {
    lines: Vec<CountLine>,
    count_only: Vec<String>,
    renamed: BTreeSet<String>,
    first_time: bool,
    has_live: bool,
}

pub(in crate::modules::rsk) fn prepare_count(
    view: &Query<'_>,
    doc: &str,
    values: &[CountedValue],
) -> Result<CountPlan, SqlError> {
    let mut lines = Vec::new();
    let mut count_only = Vec::new();
    let renamed: BTreeSet<String>;
    let (first_time, has_live);
    {
        let rows = seen(view, doc)?;
        first_time = rows.is_empty();
        has_live = rows.iter().any(|row| row.live);
        let base = if rows.is_empty() {
            Some(legacy(view, doc, values)?)
        } else {
            None
        };
        let mut unnamed = Unnamed::load(view, &rows, values)?;
        // 规则更新把同一个实体改到另一类个人信息，仍是以前计入过的那一个。
        let mut by_key: BTreeMap<(bool, &str), Times> = BTreeMap::new();
        for row in &rows {
            by_key
                .entry((is_pii(&row.category), row.id.as_str()))
                .and_modify(|(first, project)| {
                    *first = (*first).min(row.first);
                    *project = project.iter().copied().chain(row.project).min();
                })
                .or_insert((row.first, row.project));
        }
        for (slot, value) in values.iter().enumerate() {
            let category = enum_code(&value.category)?;
            let own = |id: &String| {
                by_key
                    .get(&(is_pii(&category), id.as_str()))
                    .copied()
                    .map(|(first, project)| (Some(first), project))
            };
            // 以前计入过的再计入，沿用首次计入的时刻。整处都没见过的，再从换了编号的旧行与旧结果里找。
            // 并进旧值的新编号记自己的时刻，拆开后仍算新增；合并期间按整组最早的一个判断。
            let group = if value.ids.iter().any(|id| own(id).is_some()) {
                None
            } else {
                own(&value.canonical)
                    .or_else(|| {
                        unnamed
                            .take(value)
                            .map(|(first, project)| (Some(first), project))
                    })
                    .or_else(|| {
                        unnamed
                            .take_unread(is_pii(&category))
                            .map(|(first, project)| (Some(first), project))
                    })
                    .or_else(|| {
                        let base = base.as_ref()?;
                        match (base.first[slot], base.project[slot]) {
                            (None, None) => None,
                            (first, project) => Some((first, project)),
                        }
                    })
            };
            for id in &value.ids {
                let (first, project) = own(id).or(group).unwrap_or((None, None));
                let lead = value.ids.first().unwrap_or(id);
                lines.push((
                    category.clone(),
                    id.clone(),
                    lead.clone(),
                    value.sample.clone(),
                    first,
                    project,
                    false,
                ));
            }
        }
        let mut by_count = BTreeSet::new();
        for value in values {
            by_count.insert(is_pii(&enum_code(&value.category)?));
        }
        by_count.retain(|pii| unnamed.finish_unread(*pii));
        if !by_count.is_empty() {
            count_only.extend(
                owners(view, doc)?
                    .into_iter()
                    .filter(|owner| {
                        owner.decided && by_count.contains(&(owner.scope != Scope::Credential))
                    })
                    .map(|owner| owner.id),
            );
        }
        renamed = unnamed.taken;
        if let Some(base) = base {
            count_only.extend(base.count_only);
            for ((category, id), (first, project)) in base.missing {
                lines.push((
                    category,
                    id.clone(),
                    id,
                    String::new(),
                    Some(first),
                    project,
                    true,
                ));
            }
        }
    }
    Ok(CountPlan {
        lines,
        count_only,
        renamed,
        first_time,
        has_live,
    })
}

pub(in crate::modules::rsk) fn apply_count(
    tx: &mut Tx<'_>,
    doc: &str,
    plan: CountPlan,
) -> Result<Vec<String>, SqlError> {
    let now = tx.hlc_packed();
    let client = tx.client_id().to_owned();
    let CountPlan {
        mut lines,
        count_only,
        renamed,
        first_time,
        has_live,
    } = plan;
    if lines.is_empty() {
        if first_time {
            mark_checked(tx, doc)?;
            return Ok(count_only);
        }
        if !has_live {
            return Ok(count_only);
        }
    }
    for line in &mut lines {
        if line.4.is_none() {
            line.4 = Some(now);
        }
    }
    if !renamed.is_empty() {
        // 换了编号的旧行由新行接替，留着会被再接一次。
        tx.execute(
            "DELETE FROM rsk_counted_value WHERE document_id=?1
             AND entity_id IN (SELECT value FROM json_each(?2))",
            &[doc.into(), encode(&renamed)?.as_str().into()],
        )?;
    }
    let live = encode(
        &lines
            .iter()
            .filter(|line| !line.6)
            .map(|(category, id, ..)| format!("{category}:{id}"))
            .collect::<Vec<_>>(),
    )?;
    tx.execute(
        "UPDATE rsk_counted_value SET deleted=1,updated_by=?2,updated_hlc=?3
         WHERE document_id=?1 AND deleted=0
           AND category||':'||entity_id NOT IN (SELECT value FROM json_each(?4))",
        &[
            doc.into(),
            client.as_str().into(),
            now.into(),
            live.as_str().into(),
        ],
    )?;
    for page in lines.chunks(256) {
        let body = serde_json::to_string(page).map_err(|_| SqlError::row_shape(0))?;
        tx.execute(
            "INSERT INTO rsk_counted_value(document_id,category,entity_id,lead_id,sample_id,created_hlc,project_hlc,deleted,created_by)
             SELECT ?1,json_extract(j.value,'$[0]'),json_extract(j.value,'$[1]'),json_extract(j.value,'$[2]'),
               nullif(json_extract(j.value,'$[3]'),''),json_extract(j.value,'$[4]'),json_extract(j.value,'$[5]'),
               json_extract(j.value,'$[6]'),?2
             FROM json_each(?4) j WHERE 1
             ON CONFLICT(document_id,category,entity_id) DO UPDATE SET lead_id=excluded.lead_id,
               sample_id=excluded.sample_id,created_hlc=excluded.created_hlc,project_hlc=excluded.project_hlc,
               deleted=excluded.deleted,updated_by=excluded.created_by,updated_hlc=?3
             WHERE deleted<>excluded.deleted OR lead_id<>excluded.lead_id OR sample_id IS NOT excluded.sample_id
               OR created_hlc<>excluded.created_hlc OR project_hlc IS NOT excluded.project_hlc",
            &[doc.into(), client.as_str().into(), now.into(), body.as_str().into()],
        )?;
    }
    Ok(count_only)
}

/// 资料级与项目级各自首次计入的时刻。
type Times = (i64, Option<i64>);

/// 名单里只有提及编号的旧行，按类型与原值认回，一对一。
struct Unnamed {
    /// 类型与原值到（编号，首次计入时刻），越靠后越先用。
    pool: BTreeMap<carry::Value, Vec<(String, Times)>>,
    current: BTreeMap<String, (carry::Value, bool)>,
    /// 提及编号没变的，直接按编号认。识别补做会这样。
    same: BTreeMap<String, Times>,
    /// 只留了处数的旧值，凭据与个人信息各一组。读回来那次用完即弃。
    unread: BTreeMap<bool, Vec<(String, Times)>>,
    taken: BTreeSet<String>,
}

impl Unnamed {
    fn load(view: &Query<'_>, rows: &[Seen], values: &[CountedValue]) -> Result<Self, SqlError> {
        let mut output = Self {
            pool: BTreeMap::new(),
            current: BTreeMap::new(),
            same: BTreeMap::new(),
            unread: BTreeMap::new(),
            taken: BTreeSet::new(),
        };
        let current: BTreeSet<_> = values
            .iter()
            .flat_map(|value| value.ids.iter().chain(&value.mentions))
            .map(String::as_str)
            .collect();
        for row in rows.iter().filter(|row| row.id.starts_with(UNREAD)) {
            output
                .unread
                .entry(is_pii(&row.category))
                .or_default()
                .push((row.id.clone(), (row.first, row.project)));
        }
        let (same, mut old): (Vec<_>, Vec<_>) = rows
            .iter()
            .filter(|row| row.id.starts_with("men_"))
            .partition(|row| current.contains(row.id.as_str()));
        output.same = same
            .into_iter()
            .map(|row| (row.id.clone(), (row.first, row.project)))
            .collect();
        if old.is_empty() {
            return Ok(output);
        }
        old.sort_by_key(|row| (row.live, row.updated, row.first));
        let ids = old
            .iter()
            .map(|row| row.id.as_str())
            .chain(current.iter().copied().filter(|id| id.starts_with("men_")))
            .collect();
        output.current = carry::values(view, &ids)?;
        for row in old {
            // 用户撤下的不拿来抵，只认因重新抽取才没的。
            if let Some((value, true)) = output.current.get(&row.id) {
                output
                    .pool
                    .entry(value.clone())
                    .or_default()
                    .push((row.id.clone(), (row.first, row.project)));
            }
        }
        Ok(output)
    }

    /// 逐个认不出的，用只留了处数的抵。
    fn take_unread(&mut self, pii: bool) -> Option<Times> {
        let (id, time) = self.unread.get_mut(&pii)?.pop()?;
        self.taken.insert(id);
        Some(time)
    }

    /// 这类内容读回来以后，剩下的占位不再保留。返回这次是不是靠处数核的。
    fn finish_unread(&mut self, pii: bool) -> bool {
        // 用完的也留着空的一组，所以有这一组就是靠处数核的。
        let Some(rest) = self.unread.remove(&pii) else {
            return false;
        };
        self.taken.extend(rest.into_iter().map(|(id, _)| id));
        true
    }

    fn take(&mut self, value: &CountedValue) -> Option<Times> {
        // 同一个值有几处提及都留过行的，一起接过来，取最早的。
        let mut same: Option<Times> = None;
        for id in &value.mentions {
            if let Some((first, project)) = self.same.remove(id) {
                self.taken.insert(id.clone());
                same = Some(same.map_or((first, project), |(old, old_project)| {
                    (old.min(first), old_project.into_iter().chain(project).min())
                }));
            }
        }
        if same.is_some() {
            return same;
        }
        for id in &value.mentions {
            if let Some((key, _)) = self.current.get(id)
                && let Some((old, time)) = self.pool.get_mut(key).and_then(Vec::pop)
            {
                self.taken.insert(old);
                return Some(time);
            }
        }
        None
    }
}

/// 汇总类的样例换人后，新列出的一处按名单里的时刻显示首次出现时间。返回（资料，提及）到时刻。
pub(super) fn sample_times(
    view: &Query<'_>,
    draft: &clairmap_rules::risk::FindingDraft,
    keys: &[(&str, &str)],
) -> Result<BTreeMap<(String, String), i64>, SqlError> {
    let Some(scope) = Scope::of(draft.finding_type, draft.anchor.kind) else {
        return Ok(BTreeMap::new());
    };
    let time = if scope == Scope::Project {
        "project_hlc"
    } else {
        "created_hlc"
    };
    Ok(view
        .query_all(
            &format!(
                "SELECT s.document_id,s.sample_id,(SELECT min(g.{time}) FROM rsk_counted_value g
                   WHERE g.document_id=s.document_id AND g.category=s.category AND g.lead_id=s.lead_id
                     AND g.deleted=0)
                 FROM json_each(?1) j CROSS JOIN rsk_counted_value s
                   ON s.document_id=json_extract(j.value,'$[0]')
                 WHERE s.sample_id=json_extract(j.value,'$[1]') AND s.deleted=0 AND s.entity_id=s.lead_id"
            ),
            &[encode(&keys)?.as_str().into()],
            |row| Ok(((row.get_text(0)?, row.get_text(1)?), row.get_opt_i64(2)?)),
        )?
        .into_iter()
        .filter_map(|(key, time)| Some((key, time?)))
        .collect())
}

/// 项目级汇总把新计入的值记上时刻。须在改动项目级发现之前调用。
pub(in crate::modules::rsk) fn count_project(tx: &mut Tx<'_>) -> Result<(), SqlError> {
    let now = tx.hlc_packed();
    let client = tx.client_id().to_owned();
    tx.execute(
        &format!(
            "UPDATE rsk_counted_value SET project_hlc=?1,updated_by=?2,updated_hlc=?1
             WHERE deleted=0 AND project_hlc IS NULL AND category IN {PII}"
        ),
        &[now.into(), client.as_str().into()],
    )?;
    Ok(())
}

/// 名单里的一行墓碑，不对应任何值：旧结果已经核过、没有可留的，或资料离开过。以后都不再拿旧结果做底。
const CHECKED: &str = "checked";

fn mark_checked(tx: &mut Tx<'_>, doc: &str) -> Result<(), SqlError> {
    let now = tx.hlc_packed();
    let client = tx.client_id().to_owned();
    tx.execute(
        &format!(
            "INSERT INTO rsk_counted_value(document_id,category,entity_id,lead_id,created_by,created_hlc,deleted)
             VALUES (?1,'{CHECKED}','','',?2,?3,1)"
        ),
        &[doc.into(), client.as_str().into(), now.into()],
    )?;
    Ok(())
}

/// 用户让这份资料离开了：名单清空，再回来按新计入算。留一行墓碑，免得又拿旧结果做底。
pub(in crate::modules::rsk) fn forget_document(tx: &mut Tx<'_>, doc: &str) -> Result<(), SqlError> {
    tx.execute(
        "DELETE FROM rsk_counted_value WHERE document_id=?1",
        &[doc.into()],
    )?;
    mark_checked(tx, doc)?;
    carry::leave(tx, doc)
}

/// 汇总类发现在某一时刻之后新计入的处数。其他发现返回空，由证据行判断。
/// 还没有名单的资料照旧看证据行，换版后没重算之前显示不变。
pub(super) fn since(view: &Query<'_>, id: &str, time: i64) -> Result<Option<u64>, SqlError> {
    let Some((scope, anchor)) = view
        .query_opt(
            "SELECT finding_type,anchor_kind,anchor_key FROM rsk_finding WHERE id=?1",
            &[id.into()],
            |row| {
                let kind = parse_enum(&row.get_text(0)?).ok_or_else(|| SqlError::row_shape(0))?;
                let anchor = parse_enum(&row.get_text(1)?).ok_or_else(|| SqlError::row_shape(1))?;
                Ok((Scope::of(kind, anchor), row.get_text(2)?))
            },
        )?
        .and_then(|(scope, anchor)| Some((scope?, anchor)))
    else {
        return Ok(None);
    };
    let categories = if scope == Scope::Credential {
        format!("category NOT IN {PII}")
    } else {
        format!("category IN {PII}")
    };
    let (counted, listed) = if scope == Scope::Project {
        (
            view.query_i64(
                &format!(
                    "SELECT count(*) FROM (SELECT 1 FROM (
                         SELECT DISTINCT document_id,category FROM rsk_counted_value
                         WHERE deleted=0 AND project_hlc>?1 AND {categories}) n
                       CROSS JOIN rsk_counted_value v
                         ON v.document_id=n.document_id AND v.category=n.category AND v.deleted=0
                       GROUP BY v.document_id,v.category,v.lead_id HAVING min(v.project_hlc)>?1)"
                ),
                &[time.into()],
            )?,
            view.query_i64(
                &format!(
                    "SELECT count(*) FROM rsk_finding_evidence e
                     WHERE e.finding_id=?1 AND e.deleted=0 AND e.created_hlc>?2
                       AND NOT EXISTS(SELECT 1 FROM rsk_counted_value v WHERE v.document_id=e.document_id
                         AND v.project_hlc IS NOT NULL AND v.{categories})"
                ),
                &[id.into(), time.into()],
            )?,
        )
    } else {
        let known = view.query_i64(
            &format!(
                "SELECT EXISTS(SELECT 1 FROM rsk_counted_value WHERE document_id=?1 AND entity_id<>'' AND {categories})"
            ),
            &[anchor.as_str().into()],
        )? != 0;
        if !known {
            return Ok(None);
        }
        (
            view.query_i64(
                &format!(
                    "SELECT count(*) FROM (SELECT 1 FROM rsk_counted_value
                     WHERE document_id=?1 AND deleted=0 AND {categories}
                     GROUP BY category,lead_id HAVING min(created_hlc)>?2)"
                ),
                &[anchor.as_str().into(), time.into()],
            )?,
            0,
        )
    };
    Ok(Some((counted + listed) as u64))
}
