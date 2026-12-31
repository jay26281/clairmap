use std::collections::{BTreeSet, HashMap};

use clairmap_contracts::finding::*;
use serde::{Deserialize, Serialize};

use super::{Payload, decode, encode};
use crate::infra::db::{Param, Query, Row, SqlError};
use crate::modules::rsk::Filter;

pub(in crate::modules::rsk) struct Finding {
    pub id: String,
    pub canonical: String,
    pub anchor: FindingAnchor,
    pub kind: FindingType,
    pub rule: String,
    pub active: bool,
    pub model_only: bool,
    pub fingerprint: String,
    pub raw: String,
    pub first: i64,
    pub last: i64,
    pub has_decision: bool,
}

impl Finding {
    pub fn payload(&self) -> Result<Payload, SqlError> {
        decode(&self.raw)
    }

    pub fn with_payload(self) -> Result<(Self, Payload), SqlError> {
        let payload = self.payload()?;
        Ok((self, payload))
    }
}

const FIELDS: &str = "f.id,f.canonical_id,f.anchor_kind,f.anchor_key,f.finding_type,f.rule,
    f.active,f.model_only,f.fingerprint,
    coalesce((SELECT b.payload FROM rsk_finding_body b WHERE b.finding_id=f.id AND b.deleted=0),f.payload),
    (SELECT min(b.created_hlc) FROM rsk_finding b WHERE b.canonical_id=f.id),f.last_seen,
    EXISTS(SELECT 1 FROM rsk_finding b CROSS JOIN rsk_decision d ON d.finding_id=b.id WHERE b.canonical_id=f.id)";

fn parse_row(row: &Row<'_>) -> Result<Finding, SqlError> {
    let code = |col| row.get_text(col).and_then(|v| encode(&v));
    Ok(Finding {
        id: row.get_text(0)?,
        canonical: row.get_text(1)?,
        anchor: FindingAnchor {
            kind: decode(&code(2)?)?,
            key: row.get_text(3)?,
        },
        kind: decode(&code(4)?)?,
        rule: row.get_text(5)?,
        active: row.get_i64(6)? != 0,
        model_only: row.get_i64(7)? != 0,
        fingerprint: row.get_text(8)?,
        raw: row.get_text(9)?,
        first: row.get_opt_i64(10)?.unwrap_or_default(),
        last: row.get_i64(11)?,
        has_decision: row.get_i64(12)? != 0,
    })
}

pub(in crate::modules::rsk) fn finding(
    view: &Query<'_>,
    id: &str,
) -> Result<Option<Finding>, SqlError> {
    view.query_opt(
        &format!("SELECT {FIELDS} FROM rsk_finding f WHERE f.id=?1"),
        &[id.into()],
        parse_row,
    )
}

pub(in crate::modules::rsk) fn findings(
    view: &Query<'_>,
    ids: &[&str],
) -> Result<Vec<Finding>, SqlError> {
    let ids = encode(&ids)?;
    view.query_all(
        &format!("SELECT {FIELDS} FROM json_each(?1) j CROSS JOIN rsk_finding f ON f.id=j.value"),
        &[ids.as_str().into()],
        parse_row,
    )
}

pub(in crate::modules::rsk) struct FindingIdentity {
    pub canonical: String,
    pub active: bool,
    pub last_seen: i64,
}

pub(in crate::modules::rsk) fn identities(
    view: &Query<'_>,
    ids: &[String],
) -> Result<std::collections::BTreeMap<String, FindingIdentity>, SqlError> {
    let ids = encode(&ids)?;
    Ok(view
        .query_all(
            "SELECT f.id,f.canonical_id,coalesce(c.active,f.active),coalesce(c.last_seen,f.last_seen)
             FROM json_each(?1) j CROSS JOIN rsk_finding f ON f.id=j.value
             LEFT JOIN rsk_finding c ON f.id<>f.canonical_id AND c.id=f.canonical_id
             WHERE f.id=f.canonical_id OR c.id IS NOT NULL",
            &[ids.as_str().into()],
            |r| {
                Ok((r.get_text(0)?, FindingIdentity {
                    canonical: r.get_text(1)?,
                    active: r.get_i64(2)? != 0,
                    last_seen: r.get_i64(3)?,
                }))
            },
        )?
        .into_iter()
        .collect())
}

// 整次读取共用本地日期。旧版可能已经把仍有效的接受风险缓存为 new，按保存的期限重新判断。
const STATE: &str = "CASE WHEN f.active=1 AND f.accepted_until IS NOT NULL
    THEN CASE WHEN f.accepted_until<?2 THEN 'new' ELSE 'accepted' END
    ELSE f.display_state END";
const FILTER: &str = "f.id=f.canonical_id AND f.deleted=0
    AND (json_array_length(?1,'$.types')=0 OR f.finding_type IN (SELECT value FROM json_each(?1,'$.types')))
    AND (json_array_length(?1,'$.severity')=0 OR f.severity IN (SELECT value FROM json_each(?1,'$.severity')))
    AND (json_array_length(?1,'$.band')=0 OR f.band IN (SELECT value FROM json_each(?1,'$.band')))
    AND (json_extract(?1,'$.rule') IS NULL OR f.rule=json_extract(?1,'$.rule'))
    AND (json_extract(?1,'$.model_only')=0 OR f.model_only=1)
    AND CASE json_extract(?1,'$.examples')
        WHEN 'include' THEN 1
        ELSE coalesce(json_extract(coalesce(
            (SELECT b.payload FROM rsk_finding_body b WHERE b.finding_id=f.id AND b.deleted=0),
            f.payload),'$.example_only'),0)=(json_extract(?1,'$.examples')='only')
        END
    AND (json_extract(?1,'$.doc') IS NULL OR
         (f.anchor_kind='document' AND f.anchor_key=json_extract(?1,'$.doc')) OR
         EXISTS(SELECT 1 FROM rsk_finding_evidence e WHERE e.finding_id=f.id
           AND e.document_id=json_extract(?1,'$.doc') AND (e.deleted=0 OR f.active=0)))
    AND (json_extract(?1,'$.entity') IS NULL OR EXISTS(
         SELECT 1 FROM rsk_finding_subject s WHERE s.finding_id=f.id
           AND s.entity_id=json_extract(?1,'$.entity') AND (s.deleted=0 OR f.active=0)))
    AND (json_extract(?1,'$.include_gone')=1 OR f.display_state<>'gone'
         OR 'gone' IN (SELECT value FROM json_each(?1,'$.state')))";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::modules::rsk) struct Boundary {
    pub severity: i64,
    // 保留原单精度的位模式，避免游标经过 JSON 小数时改变排序边界。
    pub score_bits: u32,
    pub last: i64,
    pub id: String,
}

pub(in crate::modules::rsk) fn page(
    view: &Query<'_>,
    filter: &Filter,
    today: &str,
    sort: FindingSort,
    bound: Option<&Boundary>,
    limit: u32,
) -> Result<Vec<Finding>, SqlError> {
    let order = match sort {
        FindingSort::Severity => "f.severity DESC, f.score DESC, f.id DESC",
        FindingSort::Score => "f.score DESC, f.severity DESC, f.id DESC",
        FindingSort::Recent => "f.last_seen DESC, f.id DESC",
    };
    let position = match sort {
        FindingSort::Severity => "(f.severity,f.score,f.id)<(?4,?5,?7)",
        FindingSort::Score => "(f.score,f.severity,f.id)<(?5,?4,?7)",
        FindingSort::Recent => "(f.last_seen,f.id)<(?6,?7)",
    };
    let json = encode(filter)?;
    view.query_all(&format!(
        "SELECT {FIELDS} FROM rsk_finding f WHERE {FILTER}
          AND (json_array_length(?1,'$.state')=0 OR ({STATE}) IN (SELECT value FROM json_each(?1,'$.state')))
          AND (?3=0 OR {position}) ORDER BY {order} LIMIT ?8"),
        &[json.as_str().into(), today.into(), bound.is_some().into(),
          bound.map_or(0, |b| b.severity).into(),
          bound.map_or(0.0, |b| f64::from(f32::from_bits(b.score_bits))).into(),
          bound.map_or(0, |b| b.last).into(), bound.map_or("", |b| &b.id).into(), limit.into()],
        parse_row)
}

pub(in crate::modules::rsk) struct Count {
    pub kind: FindingType,
    pub severity: i64,
    pub band: clairmap_contracts::extract_cmd::ConfidenceBand,
    pub state: FindingState,
    pub count: u64,
}

pub(in crate::modules::rsk) fn counts(
    view: &Query<'_>,
    filter: &Filter,
    today: &str,
) -> Result<Vec<Count>, SqlError> {
    let count = |r: &Row<'_>| {
        let json = |col| r.get_text(col).and_then(|v| encode(&v));
        Ok(Count {
            kind: decode(&json(0)?)?,
            severity: r.get_i64(1)?,
            band: decode(&json(2)?)?,
            state: decode(&json(3)?)?,
            count: r.get_i64(4)? as u64,
        })
    };
    if filter.doc.is_none() && filter.entity.is_none() {
        if super::totals_ready(view)? {
            return view.query_all(
                "SELECT finding_type,severity,band,
                   CASE WHEN display_state IN ('new','accepted') AND expiry<>''
                        THEN CASE WHEN expiry<?2 THEN 'new' ELSE 'accepted' END
                        ELSE display_state END,total
                 FROM rsk_finding_totals WHERE (?1 OR display_state<>'gone')",
                &[filter.include_gone.into(), today.into()],
                count,
            );
        }
        // 先沿覆盖索引的顺序分组。到期状态在聚合后的少量分组上转换。
        return view.query_all(
            &format!(
                "SELECT f.finding_type,f.severity,f.band,({STATE}),f.total FROM (
              SELECT finding_type,severity,band,active,display_state,accepted_until,count(*) AS total
              FROM rsk_finding WHERE id=canonical_id AND deleted=0
                AND (?1 OR display_state<>'gone')
              GROUP BY finding_type,severity,band,active,display_state,accepted_until
            ) f"
            ),
            &[filter.include_gone.into(), today.into()],
            count,
        );
    }
    let json = encode(filter)?;
    view.query_all(
        &format!(
            "SELECT f.finding_type,f.severity,f.band,({STATE}),count(*)
          FROM rsk_finding f WHERE {FILTER} GROUP BY 1,2,3,4"
        ),
        &[json.as_str().into(), today.into()],
        count,
    )
}

pub(super) const STALE: &str = "SELECT (SELECT count(*) FROM rsk_finding WHERE id=canonical_id AND active=1 AND fingerprint<?1)
         + (SELECT count(*) FROM rsk_finding WHERE id=canonical_id AND active=1 AND fingerprint>?1)";

pub(in crate::modules::rsk) fn stale(view: &Query<'_>, fp: &str) -> Result<u64, SqlError> {
    Ok(view.query_i64(STALE, &[fp.into()])? as u64)
}

pub(in crate::modules::rsk) fn stale_documents(
    view: &Query<'_>,
    fp: &str,
) -> Result<Vec<String>, SqlError> {
    view.query_all("SELECT DISTINCT e.document_id FROM rsk_finding f JOIN rsk_finding_evidence e ON e.finding_id=f.id
        WHERE f.id=f.canonical_id AND f.active=1 AND f.fingerprint<>?1 AND e.deleted=0 AND e.document_id IS NOT NULL
        UNION SELECT DISTINCT anchor_key FROM rsk_finding WHERE id=canonical_id AND active=1 AND fingerprint<>?1 AND anchor_kind='document'",
        &[fp.into()], |r| r.get_text(0))
}

/// 从按这一版算过的资料找起，全程只读索引：旧发现可以有上万条，逐条或逐份取整行都会翻过长字段。
/// 旧发现用过的规则版本只有几种，先跳着查出是哪几种，再拿“版本加编号”逐条命中，不列出全部旧发现；
/// 一份资料查到一条就停。
pub(super) const STALE_CURRENT_DOCUMENTS: &str = "WITH RECURSIVE step(fp) AS (
       SELECT min(fingerprint) FROM rsk_finding WHERE id=canonical_id AND active=1
       UNION ALL SELECT (SELECT min(n.fingerprint) FROM rsk_finding n WHERE n.id=n.canonical_id AND n.active=1 AND n.fingerprint>step.fp)
         FROM step WHERE step.fp IS NOT NULL),
     old(fp) AS MATERIALIZED (SELECT fp FROM step WHERE fp<>?1)
     SELECT p.document_id FROM rsk_doc_profile p INDEXED BY rsk_doc_profile_rules
      WHERE p.indexed=1 AND p.rules_fingerprint=?1 AND (
        EXISTS(SELECT 1 FROM rsk_finding_evidence e INDEXED BY rsk_finding_evidence_document
            CROSS JOIN old CROSS JOIN rsk_finding f INDEXED BY rsk_finding_fingerprint
              ON f.fingerprint=old.fp AND f.id=e.finding_id AND f.id=f.canonical_id AND f.active=1 AND f.anchor_kind<>'project'
           WHERE e.document_id=p.document_id AND e.deleted=0)
        OR EXISTS(SELECT 1 FROM rsk_finding a INDEXED BY rsk_finding_anchor
            CROSS JOIN old CROSS JOIN rsk_finding f INDEXED BY rsk_finding_fingerprint
              ON f.fingerprint=old.fp AND f.id=a.id AND f.id=f.canonical_id AND f.active=1
           WHERE a.anchor_kind='document' AND a.anchor_key=p.document_id))";

/// 资料按这一版规则算过，它的发现却还是旧规则的，不含项目级的发现。
pub(super) fn stale_current_documents(view: &Query<'_>, fp: &str) -> Result<Vec<String>, SqlError> {
    view.query_all(STALE_CURRENT_DOCUMENTS, &[fp.into()], |r| r.get_text(0))
}

pub(in crate::modules::rsk) fn affected(
    view: &Query<'_>,
    docs: &str,
    entities: &str,
    targets: &str,
    stale: Option<&str>,
    account_documents: &str,
) -> Result<Vec<String>, SqlError> {
    view.query_all("SELECT id FROM rsk_finding WHERE id=canonical_id AND active=1
          AND anchor_kind<>'project' AND (?4 IS NULL OR fingerprint<>?4) AND id IN (
              SELECT id FROM rsk_finding WHERE anchor_kind='document' AND anchor_key IN (SELECT value FROM json_each(?1))
              UNION SELECT id FROM rsk_finding WHERE anchor_kind='document' AND finding_type='sensitive_hidden_content'
                AND anchor_key IN (SELECT value FROM json_each(?5))
              UNION SELECT id FROM rsk_finding WHERE anchor_kind='target' AND anchor_key IN (SELECT value FROM json_each(?3))
              UNION SELECT finding_id FROM rsk_finding_evidence WHERE deleted=0 AND document_id IN (SELECT value FROM json_each(?1))
              UNION SELECT finding_id FROM rsk_finding_subject WHERE deleted=0 AND entity_id IN (SELECT value FROM json_each(?2)))",
        &[docs.into(), entities.into(), targets.into(), stale.into(), account_documents.into()], |r| r.get_text(0))
}

pub(in crate::modules::rsk) fn finding_dependencies(
    view: &Query<'_>,
    findings: &[String],
) -> Result<Vec<(String, String)>, SqlError> {
    if findings.is_empty() {
        return Ok(Vec::new());
    }
    let findings = encode(&findings)?;
    view.query_all(
        "SELECT 'e',s.entity_id FROM json_each(?1) j CROSS JOIN rsk_finding_subject s
         ON s.finding_id=j.value WHERE s.role='subject' AND s.deleted=0
         UNION SELECT 't',f.anchor_key FROM json_each(?1) j CROSS JOIN rsk_finding f
         ON f.id=j.value WHERE f.anchor_kind='target'
         UNION SELECT 'd',e.document_id FROM json_each(?1) j CROSS JOIN rsk_finding_evidence e
         ON e.finding_id=j.value WHERE e.deleted=0 AND e.document_id IS NOT NULL",
        &[findings.as_str().into()],
        |r| Ok((r.get_text(0)?, r.get_text(1)?)),
    )
}

pub(in crate::modules::rsk) fn evidence(
    view: &Query<'_>,
    id: &str,
    after: &str,
    limit: u32,
    active: bool,
) -> Result<Vec<(String, FindingEvidence, i64)>, SqlError> {
    view.query_all(
        "SELECT reference_key,payload,created_hlc,deleted FROM rsk_finding_evidence
         WHERE finding_id=?1 AND reference_key>?2 AND (deleted=0 OR ?4=0) ORDER BY reference_key LIMIT ?3",
        &[id.into(), after.into(), limit.into(), active.into()], |row| {
            let mut evidence: FindingEvidence = decode(&row.get_text(1)?)?;
            evidence.retired |= row.get_i64(3)? != 0;
            Ok((row.get_text(0)?, evidence, row.get_i64(2)?))
        },
    )
}

/// 批量取证据的资料编号。主体、汇总证据与影响范围沿用调用者读出的发现内容。
pub(in crate::modules::rsk) fn evidence_documents(
    view: &Query<'_>,
    ids: &[&str],
) -> Result<HashMap<String, BTreeSet<String>>, SqlError> {
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    let mut documents = HashMap::<_, BTreeSet<_>>::with_capacity(ids.len());
    let ids = encode(&ids)?;
    view.for_each(
        "SELECT DISTINCT f.id,e.document_id
         FROM json_each(?1) j CROSS JOIN rsk_finding f ON f.id=j.value
         CROSS JOIN rsk_finding_evidence e ON e.finding_id=f.id
         WHERE e.document_id IS NOT NULL AND (e.deleted=0 OR f.active=0)",
        &[ids.as_str().into()],
        |row| {
            documents
                .entry(row.get_text(0)?)
                .or_default()
                .insert(row.get_text(1)?);
            Ok(true)
        },
    )?;
    Ok(documents)
}

pub(in crate::modules::rsk) fn since(
    view: &Query<'_>,
    id: &str,
    time: i64,
) -> Result<u64, SqlError> {
    if let Some(count) = super::counted::since(view, id, time)? {
        return Ok(count);
    }
    Ok(view.query_i64("SELECT count(*) FROM rsk_finding_evidence WHERE finding_id=?1 AND deleted=0 AND created_hlc>?2",
        &[id.into(), time.into()])? as u64)
}

pub(in crate::modules::rsk) fn with_new_evidence(
    view: &Query<'_>,
    ids: &std::collections::BTreeSet<&str>,
    time: i64,
) -> Result<std::collections::BTreeSet<String>, SqlError> {
    if ids.is_empty() {
        return Ok(Default::default());
    }
    let json = encode(&ids)?;
    Ok(view
        .query_all(
            "SELECT j.value FROM json_each(?1) j WHERE EXISTS (
            SELECT 1 FROM rsk_finding_evidence e
            WHERE e.finding_id=j.value AND e.deleted=0 AND e.created_hlc>?2)",
            &[json.as_str().into(), time.into()],
            |row| row.get_text(0),
        )?
        .into_iter()
        .collect())
}

pub(in crate::modules::rsk) struct Envelope {
    pub id: String,
    pub client: String,
    pub seq: i64,
    pub finding: String,
    pub hlc: i64,
    pub body: String,
}

pub(in crate::modules::rsk) fn envelopes(
    view: &Query<'_>,
    id: &str,
    limit: i64,
) -> Result<Vec<Envelope>, SqlError> {
    view.query_all(
        "SELECT d.id,d.client_id,d.seq,d.finding_id,d.hlc,d.envelope
        FROM rsk_decision d JOIN rsk_finding f ON f.id=d.finding_id
        WHERE f.canonical_id=?1 ORDER BY d.hlc DESC,d.client_id DESC,d.seq DESC LIMIT ?2",
        &[Param::from(id), limit.into()],
        |r| {
            Ok(Envelope {
                id: r.get_text(0)?,
                client: r.get_text(1)?,
                seq: r.get_i64(2)?,
                finding: r.get_text(3)?,
                hlc: r.get_i64(4)?,
                body: r.get_text(5)?,
            })
        },
    )
}

pub(in crate::modules::rsk) fn related(
    view: &Query<'_>,
    row: &Finding,
) -> Result<Vec<Finding>, SqlError> {
    // 固定从锚点候选出发，避免按锚点类型遍历整个项目的发现。
    view.query_all(&format!("WITH candidates(id) AS (
            SELECT a.id FROM rsk_finding a WHERE a.anchor_kind=?2 AND a.anchor_key=?3
            UNION SELECT other.finding_id FROM rsk_finding_subject source CROSS JOIN rsk_finding_subject other
            ON other.entity_id=source.entity_id WHERE source.finding_id=?1
            AND source.role='subject' AND other.role='subject' AND source.deleted=0 AND other.deleted=0
        ), ranked AS (
            SELECT f.id,f.severity FROM candidates c CROSS JOIN rsk_finding f ON f.id=c.id
            WHERE f.id=f.canonical_id AND f.id<>?1 AND f.active=1 AND f.anchor_kind=?2
            ORDER BY f.severity DESC,f.id LIMIT 50
        ) SELECT {FIELDS} FROM ranked r CROSS JOIN rsk_finding f ON f.id=r.id
        ORDER BY r.severity DESC,r.id"),
        &[row.id.as_str().into(), row.anchor.kind.as_str().into(), row.anchor.key.as_str().into()], parse_row)
}

pub(in crate::modules::rsk) fn marks(
    view: &Query<'_>,
    ids: &[String],
    document: bool,
) -> Result<Vec<(String, i64, u64)>, SqlError> {
    let json = encode(&ids)?;
    let join = if document {
        "SELECT e.document_id AS subject,e.finding_id AS id FROM rsk_finding_evidence e
          WHERE e.deleted=0 AND e.document_id IN (SELECT value FROM json_each(?1))
         UNION SELECT f.anchor_key,f.id FROM rsk_finding f
          WHERE f.anchor_kind='document' AND f.anchor_key IN (SELECT value FROM json_each(?1))"
    } else {
        "SELECT DISTINCT s.entity_id AS subject,s.finding_id AS id FROM rsk_finding_subject s
          WHERE s.deleted=0 AND s.entity_id IN (SELECT value FROM json_each(?1))"
    };
    view.query_all(
        &format!(
            "WITH marks AS MATERIALIZED (SELECT * FROM ({join}) ORDER BY id)
        SELECT m.subject,f.severity,count(*) FROM marks m
        CROSS JOIN rsk_finding f ON f.id=m.id WHERE f.id=f.canonical_id AND f.display_state NOT IN ('gone','false_positive')
        GROUP BY m.subject,f.severity ORDER BY m.subject,f.severity DESC"
        ),
        &[json.as_str().into()],
        |row| Ok((row.get_text(0)?, row.get_i64(1)?, row.get_i64(2)? as u64)),
    )
}

/// 有新增却指不准是哪一处的资料。只数标了“分不清”的几处，其中有新有旧才算。
pub(in crate::modules::rsk) fn unplaced(
    view: &Query<'_>,
    id: &str,
    time: i64,
) -> Result<Vec<UnplacedEvidence>, SqlError> {
    view.query_all(
        "SELECT document_id,sum(created_hlc>?2),count(*) FROM rsk_finding_evidence
         WHERE finding_id=?1 AND deleted=0 AND document_id IS NOT NULL
           AND json_extract(payload,'$.unplaced')=1
         GROUP BY document_id HAVING sum(created_hlc>?2) BETWEEN 1 AND count(*)-1
         ORDER BY document_id",
        &[id.into(), time.into()],
        |row| {
            Ok(UnplacedEvidence {
                document_id: row.get_text(0)?,
                new_count: row.get_i64(1)? as u64,
                candidate_count: row.get_i64(2)? as u64,
            })
        },
    )
}
