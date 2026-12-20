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
}

impl Finding {
    pub fn payload(&self) -> Result<Payload, SqlError> {
        decode(&self.raw)
    }
}

const FIELDS: &str = "f.id,f.canonical_id,f.anchor_kind,f.anchor_key,f.finding_type,f.rule,
    f.active,f.model_only,f.fingerprint,f.payload,
    (SELECT min(b.created_hlc) FROM rsk_finding b WHERE b.canonical_id=f.id),f.last_seen";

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
        WHEN 'exclude' THEN coalesce(json_extract(f.payload,'$.example_only'),0)=0
        WHEN 'only' THEN coalesce(json_extract(f.payload,'$.example_only'),0)=1
        ELSE 1 END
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
    let json = encode(filter)?;
    view.query_all(
        &format!(
            "SELECT f.finding_type,f.severity,f.band,({STATE}),count(*)
        FROM rsk_finding f WHERE {FILTER} GROUP BY 1,2,3,4"
        ),
        &[json.as_str().into(), today.into()],
        |r| {
            let json = |col| r.get_text(col).and_then(|v| encode(&v));
            Ok(Count {
                kind: decode(&json(0)?)?,
                severity: r.get_i64(1)?,
                band: decode(&json(2)?)?,
                state: decode(&json(3)?)?,
                count: r.get_i64(4)? as u64,
            })
        },
    )
}

pub(in crate::modules::rsk) fn stale(view: &Query<'_>, fp: &str) -> Result<u64, SqlError> {
    Ok(view.query_i64(
        "SELECT count(*) FROM rsk_finding WHERE id=canonical_id AND active=1 AND fingerprint<>?1",
        &[fp.into()],
    )? as u64)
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

pub(in crate::modules::rsk) fn affected(
    view: &Query<'_>,
    docs: &str,
    entities: &str,
    stale: Option<&str>,
) -> Result<Vec<String>, SqlError> {
    view.query_all("SELECT id FROM rsk_finding WHERE id=canonical_id AND active=1
          AND (?3 IS NULL OR fingerprint<>?3) AND (
          (anchor_kind='project' AND json_array_length(?1)>0)
          OR (anchor_kind='document' AND anchor_key IN (SELECT value FROM json_each(?1)))
          OR id IN (SELECT e.finding_id FROM rsk_finding_evidence e WHERE e.deleted=0 AND e.document_id IN (SELECT value FROM json_each(?1)))
          OR id IN (SELECT s.finding_id FROM rsk_finding_subject s WHERE s.deleted=0 AND s.entity_id IN (SELECT value FROM json_each(?2))))",
        &[docs.into(), entities.into(), stale.into()], |r| r.get_text(0))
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

pub(in crate::modules::rsk) fn since(
    view: &Query<'_>,
    id: &str,
    time: i64,
) -> Result<u64, SqlError> {
    Ok(view.query_i64("SELECT count(*) FROM rsk_finding_evidence WHERE finding_id=?1 AND deleted=0 AND created_hlc>?2",
        &[id.into(), time.into()])? as u64)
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
) -> Result<Vec<Envelope>, SqlError> {
    view.query_all(
        "SELECT d.id,d.client_id,d.seq,d.finding_id,d.hlc,d.envelope
        FROM rsk_decision d JOIN rsk_finding f ON f.id=d.finding_id
        WHERE f.canonical_id=?1 ORDER BY d.hlc DESC,d.client_id DESC,d.seq DESC",
        &[Param::from(id)],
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
    view.query_all(&format!("SELECT {FIELDS} FROM rsk_finding f WHERE f.id=f.canonical_id AND f.id<>?1
        AND f.active=1 AND f.anchor_kind=?2 AND (f.anchor_key=?3 OR EXISTS (
            SELECT 1 FROM rsk_finding_subject source JOIN rsk_finding_subject other
            ON other.entity_id=source.entity_id WHERE source.finding_id=?1 AND other.finding_id=f.id
            AND source.role='subject' AND other.role='subject' AND source.deleted=0 AND other.deleted=0))
        ORDER BY f.severity DESC,f.id LIMIT 50"),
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
    view.query_all(&format!("SELECT m.subject,f.severity,count(*) FROM ({join}) m
        JOIN rsk_finding f ON f.id=m.id WHERE f.id=f.canonical_id AND f.display_state NOT IN ('gone','false_positive')
        GROUP BY m.subject,f.severity ORDER BY m.subject,f.severity DESC"), &[json.as_str().into()],
        |row| Ok((row.get_text(0)?, row.get_i64(1)?, row.get_i64(2)? as u64)))
}
