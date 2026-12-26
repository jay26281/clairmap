//! 成批更新已有发现。一份资料能牵连几千条旧发现，逐条写时每条要跑十来句 SQL，写锁一占几十秒。

use std::collections::{BTreeMap, BTreeSet};

use clairmap_rules::risk::FindingDraft;

use super::{
    Error, Payload, encode, enum_code, evidence_document, evidence_key, persist_fresh, subjects,
};
use crate::infra::db::{Query, SqlError, Tx, meta_get, meta_set};

/// 一次处理多少条发现。旧证据要读进内存比对，按批读限住内存。
const PAGE: usize = 128;

pub(in crate::modules::rsk) struct Updated {
    pub created: bool,
    pub changed: bool,
    /// 有人工处置，显示状态要核对签名后逐条重算。
    pub decided: bool,
}

/// 同 `persist` 逐条写的结果相同，没变的证据与对象不重写。带别名、曾是或仍有别名、证据编号重复的不在返回值里，
/// 由调用方逐条写。
pub(in crate::modules::rsk) fn persist_many<'a>(
    tx: &mut Tx<'_>,
    drafts: &[&'a FindingDraft],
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
        persist_page(tx, page, fingerprint, &mut updated)?;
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
}

struct Row<'a> {
    draft: &'a FindingDraft,
    payload: String,
    evidence: BTreeMap<String, String>,
}

fn persist_page<'a>(
    tx: &mut Tx<'_>,
    page: &[&'a FindingDraft],
    fingerprint: &str,
    updated: &mut BTreeMap<&'a str, Updated>,
) -> Result<(), Error> {
    let now = tx.hlc_packed();
    let client = tx.client_id().to_owned();
    let ids = encode(&page.iter().map(|draft| &draft.id).collect::<Vec<_>>())?;
    // 只要旧行归过别的发现，或名下还有别的旧行，就要拆分归属，留给逐条写。
    let grouped: BTreeSet<String> = tx
        .query_all(
            "SELECT f.id FROM json_each(?1) j CROSS JOIN rsk_finding f ON f.id=j.value
             WHERE f.canonical_id<>f.id
             UNION SELECT f.canonical_id FROM json_each(?1) j CROSS JOIN rsk_finding f
               ON f.canonical_id=j.value WHERE f.canonical_id<>f.id",
            &[ids.as_str().into()],
            |row| row.get_text(0),
        )?
        .into_iter()
        .collect();
    let mut rows = Vec::with_capacity(page.len());
    for draft in page.iter().filter(|draft| !grouped.contains(&draft.id)) {
        let mut evidence = BTreeMap::new();
        for item in &draft.evidence {
            evidence.insert(evidence_key(item)?, encode(item)?);
        }
        if evidence.len() == draft.evidence.len() {
            rows.push(Row {
                draft,
                payload: encode(&Payload::from(*draft))?,
                evidence,
            });
        }
    }
    let ids = encode(&rows.iter().map(|row| &row.draft.id).collect::<Vec<_>>())?;
    let prior: BTreeMap<String, Prior> = tx
        .query_all(
            "SELECT f.id,f.active,f.fingerprint,coalesce(b.payload,f.payload),b.finding_id IS NOT NULL,
               EXISTS(SELECT 1 FROM rsk_decision d WHERE d.finding_id=f.id)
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
                    },
                ))
            },
        )?
        .into_iter()
        .collect();
    let (rows, fresh): (Vec<_>, Vec<_>) = rows
        .into_iter()
        .partition(|row| prior.contains_key(&row.draft.id));
    let fresh: Vec<_> = fresh.iter().map(|row| row.draft).collect();
    persist_fresh(tx, &fresh, fingerprint)?;
    for draft in fresh {
        updated.insert(
            &draft.id,
            Updated {
                created: true,
                changed: false,
                decided: false,
            },
        );
    }
    if rows.is_empty() {
        return Ok(());
    }
    let ids = encode(&rows.iter().map(|row| &row.draft.id).collect::<Vec<_>>())?;

    let mut old_evidence: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for (id, key, payload) in tx.query_all(
        "SELECT e.finding_id,e.reference_key,e.payload FROM json_each(?1) j
         CROSS JOIN rsk_finding_evidence e ON e.finding_id=j.value WHERE e.deleted=0",
        &[ids.as_str().into()],
        |row| Ok((row.get_text(0)?, row.get_text(1)?, row.get_text(2)?)),
    )? {
        old_evidence.entry(id).or_default().insert(key, payload);
    }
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

    let mut findings = Vec::with_capacity(rows.len());
    let mut bodies = Vec::new();
    let mut evidence_rows = Vec::new();
    let mut evidence_gone = Vec::new();
    let mut subject_rows = Vec::new();
    let mut subject_gone = Vec::new();
    for row in &rows {
        let draft = row.draft;
        let id = draft.id.as_str();
        let before = prior.get(id).ok_or(Error::Integrity)?;
        findings.push((
            id,
            draft.anchor.kind.as_str(),
            draft.anchor.key.as_str(),
            draft.finding_type.as_str(),
            draft.rule.as_str(),
            draft.severity.level as i64,
            f64::from(draft.score.score),
            enum_code(&draft.confidence.band)?,
            i64::from(draft.model_only),
        ));
        if !before.stored || before.payload != row.payload {
            bodies.push((id, row.payload.as_str()));
        }

        let old = old_evidence.remove(id).unwrap_or_default();
        for item in &draft.evidence {
            let key = evidence_key(item)?;
            let payload = &row.evidence[&key];
            if old.get(&key) != Some(payload) {
                evidence_rows.push((
                    id,
                    key,
                    evidence_document(&item.reference),
                    payload.as_str(),
                ));
            }
        }
        let evidence_changed = old != row.evidence;
        evidence_gone.extend(
            old.into_keys()
                .filter(|key| !row.evidence.contains_key(key))
                .map(|key| (id, key)),
        );

        let old = old_subjects.remove(id).unwrap_or_default();
        // 同一对象同一角色出现两次时以后一项为准，与按次序写入相同。
        let current: BTreeMap<_, _> = subjects(draft)
            .into_iter()
            .map(|(entity, role, asset)| ((entity.to_owned(), role.to_owned()), asset))
            .collect();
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
                created: false,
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
    // 分类各列都带索引，只改真变了的行。
    let findings = json(&findings)?;
    tx.execute(
        "UPDATE rsk_finding AS f SET anchor_kind=n.anchor_kind,anchor_key=n.anchor_key,finding_type=n.finding_type,
           rule=n.rule,severity=n.severity,score=n.score,band=n.band,model_only=n.model_only
         FROM (SELECT json_extract(j.value,'$[0]') id,json_extract(j.value,'$[1]') anchor_kind,
             json_extract(j.value,'$[2]') anchor_key,json_extract(j.value,'$[3]') finding_type,
             json_extract(j.value,'$[4]') rule,json_extract(j.value,'$[5]') severity,
             json_extract(j.value,'$[6]') score,json_extract(j.value,'$[7]') band,
             json_extract(j.value,'$[8]') model_only FROM json_each(?1) j) n
         WHERE f.id=n.id AND (f.anchor_kind<>n.anchor_kind OR f.anchor_key<>n.anchor_key
           OR f.finding_type<>n.finding_type OR f.rule<>n.rule OR f.severity<>n.severity OR f.score<>n.score
           OR f.band<>n.band OR f.model_only<>n.model_only)",
        &[findings.as_str().into()],
    )?;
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
    for page in evidence_rows.chunks(256) {
        let json = json(&page)?;
        tx.execute(
            "INSERT INTO rsk_finding_evidence(finding_id,reference_key,document_id,payload,last_seen,created_by,created_hlc)
             SELECT json_extract(j.value,'$[0]'),json_extract(j.value,'$[1]'),json_extract(j.value,'$[2]'),
               json_extract(j.value,'$[3]'),?1,?2,?1 FROM json_each(?3) j WHERE 1
             ON CONFLICT(finding_id,reference_key) DO UPDATE SET payload=excluded.payload,
               document_id=excluded.document_id,last_seen=excluded.last_seen,
               updated_by=excluded.created_by,updated_hlc=excluded.last_seen,deleted=0",
            &[now.into(), client.as_str().into(), json.as_str().into()],
        )?;
    }
    for page in evidence_gone.chunks(1024) {
        let json = json(&page)?;
        tx.execute(
            "UPDATE rsk_finding_evidence SET deleted=1,updated_by=?2,updated_hlc=?3
             WHERE deleted=0 AND (finding_id,reference_key) IN (
               SELECT json_extract(j.value,'$[0]'),json_extract(j.value,'$[1]') FROM json_each(?1) j)",
            &[json.as_str().into(), client.as_str().into(), now.into()],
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
        "SELECT id,payload FROM rsk_finding WHERE id>?1 AND payload<>'{}' ORDER BY id LIMIT ?2",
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
