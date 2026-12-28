//! 成批更新已有发现。一份资料能牵连几千条旧发现，逐条写时每条要跑十来句 SQL，写锁一占几十秒。

use std::collections::{BTreeMap, BTreeSet};

use clairmap_contracts::finding::FindingEvidence;
use clairmap_rules::risk::FindingDraft;

use super::{
    Error, Payload, carry::is_unplaced, encode, enum_code, evidence_document, evidence_key,
    latest_subjects, retire,
};
use crate::infra::db::{Query, SqlError, Tx, meta_get, meta_set};

/// 一次处理多少条发现。旧证据要读进内存比对，按批读限住内存。
const PAGE: usize = 128;

pub(in crate::modules::rsk) struct Updated {
    pub changed: bool,
    /// 有人工处置，显示状态要核对签名后逐条重算。
    pub decided: bool,
}

/// 同 `persist_known` 逐条写的结果相同，没变的证据只推最近时间，没变的对象不写。
///
/// 只收证据编号一条没变的已有发现，首次出现时间因此照旧。带别名或归属要拆分的、证据换过编号的、
/// 旧版写的行还要认回的、有旧证据等着读回的，都不在返回值里，由调用方逐条写。
pub(in crate::modules::rsk) fn persist_many<'a>(
    tx: &mut Tx<'_>,
    drafts: &[&'a FindingDraft],
    mut encoded: BTreeMap<&'a str, Encoded>,
    fingerprint: &str,
) -> Result<BTreeMap<&'a str, Updated>, Error> {
    let mut seen = BTreeSet::new();
    let mut skipped: BTreeSet<&str> = drafts
        .iter()
        .flat_map(|draft| draft.aliases.iter().map(String::as_str))
        .collect();
    for draft in drafts {
        if !seen.insert(draft.id.as_str()) || !draft.aliases.is_empty() {
            skipped.insert(&draft.id);
        }
    }
    let mut simple: Vec<_> = drafts
        .iter()
        .copied()
        .filter(|draft| !skipped.contains(draft.id.as_str()))
        .collect();
    // 按编号挨着写，同一页库页少换几次。
    simple.sort_unstable_by(|a, b| a.id.cmp(&b.id));
    let mut updated = BTreeMap::new();
    for page in simple.chunks(PAGE) {
        persist_page(tx, page, &mut encoded, fingerprint, &mut updated)?;
    }
    Ok(updated)
}

struct Prior {
    active: bool,
    fingerprint: String,
    payload: String,
    /// 明细已在明细表里。升级前的写在主表行内，重写主表前要先搬过去。
    stored: bool,
    decided: bool,
    class: Class,
}

/// 主表里的分类各列，都带着索引，只改真变了的。
#[derive(PartialEq, serde::Serialize)]
struct Class {
    anchor_kind: String,
    anchor_key: String,
    finding_type: String,
    rule: String,
    severity: i64,
    score: f64,
    band: String,
    model_only: i64,
}

impl Class {
    fn of(draft: &FindingDraft) -> Result<Self, SqlError> {
        Ok(Self {
            anchor_kind: draft.anchor.kind.as_str().into(),
            anchor_key: draft.anchor.key.clone(),
            finding_type: draft.finding_type.as_str().into(),
            rule: draft.rule.clone(),
            severity: draft.severity.level as i64,
            score: f64::from(draft.score.score),
            band: enum_code(&draft.confidence.band)?,
            model_only: draft.model_only.into(),
        })
    }
}

/// 一条发现写库要用的内容。编码几千条要一秒左右，在拿写锁之前先做好。
pub(in crate::modules::rsk) struct Encoded {
    payload: String,
    evidence: BTreeMap<String, String>,
}

pub(in crate::modules::rsk) fn encode_drafts<'a>(
    drafts: &[&'a FindingDraft],
) -> Result<BTreeMap<&'a str, Encoded>, Error> {
    let mut output = BTreeMap::new();
    for draft in drafts {
        let mut evidence = BTreeMap::new();
        for item in &draft.evidence {
            evidence.insert(evidence_key(item)?, encode(item)?);
        }
        output.insert(
            draft.id.as_str(),
            Encoded {
                payload: encode(&Payload::from(*draft))?,
                evidence,
            },
        );
    }
    Ok(output)
}

/// 找出已经完整写入且内容仍相同的发现，供流水线跨时间片续写时跳过。
pub(in crate::modules::rsk) fn unchanged_ids<'a>(
    view: &Query<'_>,
    drafts: &[&'a FindingDraft],
    encoded: &BTreeMap<&'a str, Encoded>,
    fingerprint: &str,
    latest_pending: i64,
) -> Result<BTreeSet<String>, SqlError> {
    let mut unchanged = BTreeSet::new();
    let ids = encode(&drafts.iter().map(|draft| &draft.id).collect::<Vec<_>>())?;
    let recent: BTreeSet<String> = view
        .query_all(
            "SELECT f.id FROM json_each(?1) j CROSS JOIN rsk_finding f ON f.id=j.value
             WHERE f.last_seen>?2",
            &[ids.as_str().into(), latest_pending.into()],
            |row| row.get_text(0),
        )?
        .into_iter()
        .collect();
    if recent.is_empty() {
        return Ok(unchanged);
    }
    let candidate_ids = encode(
        &drafts
            .iter()
            .filter(|draft| recent.contains(&draft.id))
            .flat_map(|draft| std::iter::once(&draft.id).chain(draft.aliases.iter()))
            .collect::<Vec<_>>(),
    )?;
    let grouped = grouped(view, &candidate_ids)?;
    for draft in drafts {
        if !recent.contains(&draft.id) || !draft.aliases.is_empty() || grouped.contains(&draft.id) {
            continue;
        }
        let Some(encoded) = encoded.get(draft.id.as_str()) else {
            continue;
        };
        let Some((active, prior_fingerprint, prior_payload, prior_class)) = view.query_opt(
            "SELECT f.active,f.fingerprint,coalesce(b.payload,f.payload),
               f.anchor_kind,f.anchor_key,f.finding_type,f.rule,f.severity,f.score,f.band,f.model_only
             FROM rsk_finding f
             LEFT JOIN rsk_finding_body b ON b.finding_id=f.id AND b.deleted=0
             WHERE f.id=?1",
            &[draft.id.as_str().into()],
            |row| {
                Ok((
                    row.get_i64(0)? != 0,
                    row.get_text(1)?,
                    row.get_text(2)?,
                    Class {
                        anchor_kind: row.get_text(3)?,
                        anchor_key: row.get_text(4)?,
                        finding_type: row.get_text(5)?,
                        rule: row.get_text(6)?,
                        severity: row.get_i64(7)?,
                        score: row.get_f64(8)?,
                        band: row.get_text(9)?,
                        model_only: row.get_i64(10)?,
                    },
                ))
            },
        )? else {
            continue;
        };
        if !active
            || prior_fingerprint != fingerprint
            || prior_payload != encoded.payload
            || prior_class != Class::of(draft)?
        {
            continue;
        }
        let evidence = view.query_all(
            "SELECT reference_key,payload,absent FROM rsk_finding_evidence
             WHERE finding_id=?1 AND deleted=0",
            &[draft.id.as_str().into()],
            |row| Ok((row.get_text(0)?, row.get_text(1)?, row.get_opt_i64(2)?)),
        )?;
        if evidence.len() != encoded.evidence.len()
            || evidence.iter().any(|(key, payload, absent)| {
                *absent != Some(0) || encoded.evidence.get(key) != Some(payload)
            })
        {
            continue;
        }
        let subjects: BTreeSet<_> = view
            .query_all(
                "SELECT entity_id,role,client_asset FROM rsk_finding_subject
                 WHERE finding_id=?1 AND deleted=0",
                &[draft.id.as_str().into()],
                |row| Ok((row.get_text(0)?, row.get_text(1)?, row.get_i64(2)? != 0)),
            )?
            .into_iter()
            .collect();
        let expected = latest_subjects(draft)
            .into_iter()
            .map(|((entity, role), client_asset)| (entity, role, client_asset))
            .collect::<BTreeSet<_>>();
        if subjects == expected {
            unchanged.insert(draft.id.clone());
        }
    }
    Ok(unchanged)
}

fn grouped(view: &Query<'_>, ids: &str) -> Result<BTreeSet<String>, SqlError> {
    view.query_all(
        "SELECT f.id FROM json_each(?1) j CROSS JOIN rsk_finding f ON f.id=j.value
         WHERE f.canonical_id<>f.id
         UNION SELECT f.canonical_id FROM json_each(?1) j CROSS JOIN rsk_finding f
           ON f.canonical_id=j.value WHERE f.canonical_id<>f.id",
        &[ids.into()],
        |row| row.get_text(0),
    )
    .map(|ids| ids.into_iter().collect())
}

struct Row<'a> {
    draft: &'a FindingDraft,
    payload: String,
    items: BTreeMap<String, &'a FindingEvidence>,
    evidence: BTreeMap<String, String>,
}

/// 一条发现的旧证据行。
#[derive(Default)]
struct OldEvidence {
    live: BTreeMap<String, String>,
    /// 在用行与撤下行各自的最近时间。
    last: BTreeSet<i64>,
    gone: Vec<i64>,
    /// 有旧版写的行。
    legacy: bool,
}

impl OldEvidence {
    /// 编号一条没变，也没有要认回或等着读回的旧行，首次出现时间就不用重新配。判断同 `persist_known`。
    fn unchanged_keys<'k>(&self, current: impl ExactSizeIterator<Item = &'k String>) -> bool {
        self.live.len() == current.len()
            && self.live.keys().eq(current)
            && !(self.legacy && !self.gone.is_empty())
            && !self
                .gone
                .iter()
                .any(|last| *last != 0 && self.last.contains(last))
    }
}

fn persist_page<'a>(
    tx: &mut Tx<'_>,
    page: &[&'a FindingDraft],
    encoded: &mut BTreeMap<&'a str, Encoded>,
    fingerprint: &str,
    updated: &mut BTreeMap<&'a str, Updated>,
) -> Result<(), Error> {
    let now = tx.hlc_packed();
    let client = tx.client_id().to_owned();
    let ids = encode(&page.iter().map(|draft| &draft.id).collect::<Vec<_>>())?;
    // 只要旧行归过别的发现，或名下还有别的旧行，就要拆分归属，留给逐条写。
    let grouped = grouped(&tx.query_view(), &ids)?;
    let mut rows = Vec::with_capacity(page.len());
    for draft in page.iter().filter(|draft| !grouped.contains(&draft.id)) {
        let Encoded { payload, evidence } =
            encoded.remove(draft.id.as_str()).ok_or(Error::Integrity)?;
        if evidence.len() == draft.evidence.len() {
            let mut items = BTreeMap::new();
            for item in &draft.evidence {
                items.insert(evidence_key(item)?, item);
            }
            rows.push(Row {
                draft,
                payload,
                items,
                evidence,
            });
        }
    }
    let ids = encode(&rows.iter().map(|row| &row.draft.id).collect::<Vec<_>>())?;
    let prior: BTreeMap<String, Prior> = tx
        .query_all(
            "SELECT f.id,f.active,f.fingerprint,coalesce(b.payload,f.payload),b.finding_id IS NOT NULL,
               EXISTS(SELECT 1 FROM rsk_decision d WHERE d.finding_id=f.id),
               f.anchor_kind,f.anchor_key,f.finding_type,f.rule,f.severity,f.score,f.band,f.model_only
             FROM json_each(?1) j CROSS JOIN rsk_finding f ON f.id=j.value
             LEFT JOIN rsk_finding_body b ON b.finding_id=f.id AND b.deleted=0",
            &[ids.as_str().into()],
            |row| {
                Ok((
                    row.get_text(0)?,
                    Prior {
                        active: row.get_i64(1)? != 0,
                        fingerprint: row.get_text(2)?,
                        payload: row.get_text(3)?,
                        stored: row.get_i64(4)? != 0,
                        decided: row.get_i64(5)? != 0,
                        class: Class {
                            anchor_kind: row.get_text(6)?,
                            anchor_key: row.get_text(7)?,
                            finding_type: row.get_text(8)?,
                            rule: row.get_text(9)?,
                            severity: row.get_i64(10)?,
                            score: row.get_f64(11)?,
                            band: row.get_text(12)?,
                            model_only: row.get_i64(13)?,
                        },
                    },
                ))
            },
        )?
        .into_iter()
        .collect();
    rows.retain(|row| prior.contains_key(&row.draft.id));
    if rows.is_empty() {
        return Ok(());
    }
    let ids = encode(&rows.iter().map(|row| &row.draft.id).collect::<Vec<_>>())?;

    let mut old_evidence: BTreeMap<String, OldEvidence> = BTreeMap::new();
    for (id, key, payload, last, legacy) in tx.query_all(
        "SELECT e.finding_id,e.reference_key,CASE WHEN e.deleted=0 THEN e.payload END,e.last_seen,e.absent IS NULL
         FROM json_each(?1) j CROSS JOIN rsk_finding_evidence e ON e.finding_id=j.value",
        &[ids.as_str().into()],
        |row| {
            Ok((
                row.get_text(0)?,
                row.get_text(1)?,
                row.get_opt_text(2)?,
                row.get_i64(3)?,
                row.get_i64(4)? != 0,
            ))
        },
    )? {
        let old = old_evidence.entry(id).or_default();
        old.legacy |= legacy;
        match payload {
            Some(payload) => {
                old.last.insert(last);
                old.live.insert(key, payload);
            }
            None => old.gone.push(last),
        }
    }
    for row in &mut rows {
        let old = old_evidence.entry(row.draft.id.clone()).or_default();
        // 对不上位置的那几处，标记随证据一直留着。
        for (key, payload) in &old.live {
            if is_unplaced(payload)?
                && let Some(item) = row.items.get(key)
            {
                let mut item = (*item).clone();
                item.unplaced = true;
                row.evidence.insert(key.clone(), encode(&item)?);
            }
        }
    }
    rows.retain(|row| old_evidence[&row.draft.id].unchanged_keys(row.evidence.keys()));
    if rows.is_empty() {
        return Ok(());
    }
    let ids = encode(&rows.iter().map(|row| &row.draft.id).collect::<Vec<_>>())?;
    let mut old_subjects: BTreeMap<String, BTreeMap<(String, String), bool>> = BTreeMap::new();
    for (id, subject, asset) in tx.query_all(
        "SELECT s.finding_id,s.entity_id,s.role,s.client_asset FROM json_each(?1) j
         CROSS JOIN rsk_finding_subject s ON s.finding_id=j.value WHERE s.deleted=0",
        &[ids.as_str().into()],
        |row| {
            Ok((
                row.get_text(0)?,
                (row.get_text(1)?, row.get_text(2)?),
                row.get_i64(3)? != 0,
            ))
        },
    )? {
        old_subjects.entry(id).or_default().insert(subject, asset);
    }

    let mut findings = Vec::new();
    let mut bodies = Vec::new();
    let mut evidence_rows = Vec::new();
    let mut subject_rows = Vec::new();
    let mut subject_gone = Vec::new();
    for row in &rows {
        let draft = row.draft;
        let id = draft.id.as_str();
        let before = prior.get(id).ok_or(Error::Integrity)?;
        let class = Class::of(draft)?;
        if class != before.class {
            findings.push((id, class));
        }
        if !before.stored || before.payload != row.payload {
            bodies.push((id, row.payload.as_str()));
        }

        let old = old_evidence.remove(id).unwrap_or_default().live;
        for (key, payload) in &row.evidence {
            if old.get(key) != Some(payload) {
                let document = evidence_document(&row.items[key].reference);
                evidence_rows.push((id, key, document, payload.as_str()));
            }
        }
        let evidence_changed = old != row.evidence;

        let old = old_subjects.remove(id).unwrap_or_default();
        let current = latest_subjects(draft);
        subject_gone.extend(
            old.keys()
                .filter(|key| !current.contains_key(*key))
                .map(|(entity, role)| (id, entity.clone(), role.clone())),
        );
        subject_rows.extend(
            current
                .into_iter()
                .filter(|(key, asset)| old.get(key) != Some(asset))
                .map(|((entity, role), asset)| (id, entity, role, asset)),
        );
        updated.insert(
            &draft.id,
            Updated {
                changed: !before.active
                    || before.fingerprint != fingerprint
                    || before.payload != row.payload
                    || evidence_changed,
                decided: before.decided,
            },
        );
    }

    for page in bodies.chunks(PAGE) {
        let json = json(&page)?;
        tx.execute(
            "INSERT INTO rsk_finding_body(finding_id,payload,created_by,created_hlc)
             SELECT json_extract(j.value,'$[0]'),json_extract(j.value,'$[1]'),?1,?2 FROM json_each(?3) j WHERE 1
             ON CONFLICT(finding_id) DO UPDATE SET payload=excluded.payload,
               updated_by=excluded.created_by,updated_hlc=excluded.created_hlc,deleted=0",
            &[client.as_str().into(), now.into(), json.as_str().into()],
        )?;
    }
    if !findings.is_empty() {
        let findings = json(&findings)?;
        tx.execute(
            "UPDATE rsk_finding AS f SET anchor_kind=n.anchor_kind,anchor_key=n.anchor_key,finding_type=n.finding_type,
               rule=n.rule,severity=n.severity,score=n.score,band=n.band,model_only=n.model_only
             FROM (SELECT json_extract(j.value,'$[0]') id,json_extract(j.value,'$[1].anchor_kind') anchor_kind,
                 json_extract(j.value,'$[1].anchor_key') anchor_key,
                 json_extract(j.value,'$[1].finding_type') finding_type,json_extract(j.value,'$[1].rule') rule,
                 json_extract(j.value,'$[1].severity') severity,json_extract(j.value,'$[1].score') score,
                 json_extract(j.value,'$[1].band') band,json_extract(j.value,'$[1].model_only') model_only
               FROM json_each(?1) j) n
             WHERE f.id=n.id",
            &[findings.as_str().into()],
        )?;
    }
    tx.execute(
        "UPDATE rsk_finding SET active=1,fingerprint=?2,payload='{}',last_seen=?3,updated_by=?4,updated_hlc=?3
         WHERE id IN (SELECT value FROM json_each(?1))",
        &[
            ids.as_str().into(),
            fingerprint.into(),
            now.into(),
            client.as_str().into(),
        ],
    )?;
    // 最近时间要跟着每次计算往前走，下次证据换编号时靠它认出上一次计入的是哪一批。
    tx.execute(
        "UPDATE rsk_finding_evidence SET last_seen=?2,updated_by=?3,updated_hlc=?2,absent=0
         WHERE deleted=0 AND finding_id IN (SELECT value FROM json_each(?1))",
        &[ids.as_str().into(), now.into(), client.as_str().into()],
    )?;
    for page in evidence_rows.chunks(256) {
        let json = json(&page)?;
        tx.execute(
            "UPDATE rsk_finding_evidence AS e SET payload=n.payload,document_id=n.document
             FROM (SELECT json_extract(j.value,'$[0]') id,json_extract(j.value,'$[1]') key,
                 json_extract(j.value,'$[2]') document,json_extract(j.value,'$[3]') payload
               FROM json_each(?1) j) n
             WHERE e.finding_id=n.id AND e.reference_key=n.key",
            &[json.as_str().into()],
        )?;
    }
    for page in subject_rows.chunks(1024) {
        let json = json(&page)?;
        tx.execute(
            "INSERT INTO rsk_finding_subject(finding_id,entity_id,role,client_asset,created_by,created_hlc)
             SELECT json_extract(j.value,'$[0]'),json_extract(j.value,'$[1]'),json_extract(j.value,'$[2]'),
               json_extract(j.value,'$[3]'),?1,?2 FROM json_each(?3) j WHERE 1
             ON CONFLICT(finding_id,entity_id,role) DO UPDATE SET client_asset=excluded.client_asset,
               updated_by=excluded.created_by,updated_hlc=excluded.created_hlc,deleted=0",
            &[client.as_str().into(), now.into(), json.as_str().into()],
        )?;
    }
    for page in subject_gone.chunks(1024) {
        let json = json(&page)?;
        tx.execute(
            "UPDATE rsk_finding_subject SET deleted=1,updated_by=?2,updated_hlc=?3
             WHERE deleted=0 AND (finding_id,entity_id,role) IN (
               SELECT json_extract(j.value,'$[0]'),json_extract(j.value,'$[1]'),json_extract(j.value,'$[2]')
               FROM json_each(?1) j)",
            &[json.as_str().into(), client.as_str().into(), now.into()],
        )?;
    }
    Ok(())
}

const INLINE_CURSOR: &str = "rsk_inline_payload_v1";
const INLINE_DONE: &str = "done";

/// 旧版把明细存在主表行里，还没搬完时返回真。
pub(in crate::modules::rsk) fn inline_payloads_left(view: &Query<'_>) -> Result<bool, SqlError> {
    Ok(meta_get(view, INLINE_CURSOR)?.as_deref() != Some(INLINE_DONE))
}

/// 把一页旧明细从主表行里搬到明细表，返回是否还有。读取一直是先看明细表、没有再看主表，搬到一半也读得对。
///
/// 主表按编号排成树，行里带着大段明细时每页只放得下三四行，查一条要读十几个大行。留到重算时边算边搬，
/// 牵连几千条发现的那一次写入就要占写锁好几秒；先分成小事务搬完，重算仍是一个事务。
pub(in crate::modules::rsk) fn move_inline_payloads(tx: &mut Tx<'_>) -> Result<bool, Error> {
    let after = meta_get(&tx.query_view(), INLINE_CURSOR)?.unwrap_or_default();
    if after == INLINE_DONE {
        return Ok(false);
    }
    let page = tx.query_all(
        "SELECT id,payload FROM rsk_finding
         WHERE id>?1 AND payload<>'{}'
           AND NOT (
             anchor_kind='project' AND finding_type='bulk_pii_exposure'
             AND EXISTS(SELECT 1 FROM rsk_finding_evidence e
                        WHERE e.finding_id=rsk_finding.id AND e.deleted=0 AND e.absent IS NULL)
             AND EXISTS(SELECT 1 FROM rsk_finding_evidence e
                        WHERE e.finding_id=rsk_finding.id AND e.deleted=1)
           )
         ORDER BY id LIMIT ?2",
        &[after.as_str().into(), (PAGE as i64).into()],
        |row| Ok((row.get_text(0)?, row.get_text(1)?)),
    )?;
    let Some((last, _)) = page.last() else {
        meta_set(tx, INLINE_CURSOR, INLINE_DONE)?;
        return Ok(false);
    };
    let last = last.clone();
    let now = tx.hlc_packed();
    let client = tx.client_id().to_owned();
    let bodies = json(&page)?;
    tx.execute(
        "INSERT INTO rsk_finding_body(finding_id,payload,created_by,created_hlc)
         SELECT json_extract(j.value,'$[0]'),json_extract(j.value,'$[1]'),?1,?2 FROM json_each(?3) j WHERE 1
         ON CONFLICT(finding_id) DO UPDATE SET payload=excluded.payload,
           updated_by=excluded.created_by,updated_hlc=excluded.created_hlc,deleted=0
         WHERE rsk_finding_body.deleted<>0",
        &[client.as_str().into(), now.into(), bodies.as_str().into()],
    )?;
    let ids = json(&page.iter().map(|(id, _)| id).collect::<Vec<_>>())?;
    tx.execute(
        "UPDATE rsk_finding SET payload='{}' WHERE id IN (SELECT value FROM json_each(?1))",
        &[ids.as_str().into()],
    )?;
    meta_set(tx, INLINE_CURSOR, &last)?;
    Ok(true)
}

/// 同 `retire` 逐条撤下的结果相同，返回真正由在用变为撤下的条数。
pub(in crate::modules::rsk) fn retire_many(
    tx: &mut Tx<'_>,
    ids: &BTreeSet<String>,
) -> Result<u64, Error> {
    let now = tx.hlc_packed();
    let client = tx.client_id().to_owned();
    let mut gone = 0;
    for page in ids.iter().collect::<Vec<_>>().chunks(1024) {
        // 旧版写的行要先认回，才能撤下。
        let legacy: BTreeSet<String> = tx
            .query_all(
                "SELECT j.value FROM json_each(?1) j
                 WHERE EXISTS(SELECT 1 FROM rsk_finding_evidence e WHERE e.finding_id=j.value AND e.deleted=0
                     AND e.absent IS NULL)
                   AND EXISTS(SELECT 1 FROM rsk_finding_evidence e WHERE e.finding_id=j.value AND e.deleted=1)",
                &[json(&page)?.as_str().into()],
                |row| row.get_text(0),
            )?
            .into_iter()
            .collect();
        for id in &legacy {
            gone += i64::from(retire(tx, id)?);
        }
        let page: Vec<_> = page.iter().filter(|id| !legacy.contains(**id)).collect();
        let ids = json(&page)?;
        gone += tx.query_view().query_i64(
            "SELECT count(DISTINCT f.canonical_id) FROM json_each(?1) j CROSS JOIN rsk_finding f
               ON f.canonical_id=j.value WHERE f.active=1",
            &[ids.as_str().into()],
        )?;
        for sql in [
            "UPDATE rsk_finding SET active=0,
               display_state=CASE WHEN display_state IN ('fixed','recurred') THEN 'fixed' ELSE 'gone' END,
               updated_by=?2,updated_hlc=?3
             WHERE active=1 AND canonical_id IN (SELECT value FROM json_each(?1))",
            "UPDATE rsk_finding_evidence SET deleted=1,updated_by=?2,updated_hlc=?3
             WHERE deleted=0 AND finding_id IN (SELECT value FROM json_each(?1))",
            "UPDATE rsk_finding_subject SET deleted=1,updated_by=?2,updated_hlc=?3
             WHERE deleted=0 AND finding_id IN (SELECT value FROM json_each(?1))",
        ] {
            tx.execute(
                sql,
                &[ids.as_str().into(), client.as_str().into(), now.into()],
            )?;
        }
    }
    Ok(gone as u64)
}

fn json(value: &impl serde::Serialize) -> Result<String, SqlError> {
    serde_json::to_string(value).map_err(|_| SqlError::row_shape(0))
}
