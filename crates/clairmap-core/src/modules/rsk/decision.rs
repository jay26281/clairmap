//! 签名决定和显示状态。派生结果重算只读取决定。

use std::collections::{BTreeMap, BTreeSet};

use base64::prelude::{BASE64_STANDARD, Engine as _};
use clairmap_contracts::{audit::AuditAction, common::Hlc, finding::*};

use super::{Error, read::FindingPlaces, store};
use crate::{
    infra::{
        crypto::keystore::{ClientIdentity, verify_signature},
        db::{AuditDetail, MAX_SAFE_INTEGER, OpSpec, Query, Tx, now_unix_ms},
        ids::{is_uuid_v7, uuid_v7_at},
    },
    modules::{audit::jcs_canonicalize, ingest::rfc3339_hlc, project::ProjectSession},
};

pub(super) fn time(value: i64) -> Result<FindingTime, Error> {
    Ok(FindingTime {
        hlc: Hlc::unpack(value).map_err(|_| Error::Integrity)?,
        time: rfc3339_hlc(value),
    })
}

pub(super) fn local_date(view: &Query<'_>, wall_ms: u64) -> Result<String, Error> {
    let unix_seconds = i64::try_from(wall_ms / 1_000).map_err(|_| Error::Internal)?;
    // SQLite 的 localtime 取操作系统的本地时区，包含该时刻适用的夏令时。
    Ok(view.query_row(
        "SELECT date(?1,'unixepoch','localtime')",
        &[unix_seconds.into()],
        |row| row.get_text(0),
    )?)
}

pub(super) fn today(view: &Query<'_>) -> Result<String, Error> {
    local_date(view, now_unix_ms())
}

pub(super) fn target(payload: &FindingDecisionPayload) -> &str {
    match payload {
        FindingDecisionPayload::ClearDisposition { finding_id }
        | FindingDecisionPayload::SetDisposition { finding_id, .. } => finding_id,
    }
}

fn signing_body(envelope: &FindingDecisionEnvelope) -> Result<Vec<u8>, Error> {
    let mut value = serde_json::to_value(envelope).map_err(|_| Error::Integrity)?;
    value
        .as_object_mut()
        .ok_or(Error::Integrity)?
        .remove("signature");
    jcs_canonicalize(&value)
        .map(String::into_bytes)
        .map_err(|_| Error::Integrity)
}

pub(super) fn history(
    view: &Query<'_>,
    project: &str,
    id: &str,
    signer: &ClientIdentity,
) -> Result<Vec<FindingDecisionHistory>, Error> {
    read_history(view, project, id, signer, i64::MAX)
}

pub(super) fn latest(
    view: &Query<'_>,
    project: &str,
    id: &str,
    signer: &ClientIdentity,
) -> Result<Option<FindingDecisionHistory>, Error> {
    Ok(read_history(view, project, id, signer, 1)?.pop())
}

fn read_history(
    view: &Query<'_>,
    project: &str,
    id: &str,
    signer: &ClientIdentity,
    limit: i64,
) -> Result<Vec<FindingDecisionHistory>, Error> {
    store::envelopes(view, id, limit)?
        .into_iter()
        .map(|row| {
            let envelope: FindingDecisionEnvelope =
                serde_json::from_str(&row.body).map_err(|_| Error::Integrity)?;
            if envelope.schema_version != DECISION_ENVELOPE_VERSION
                || envelope.project_id != project
                || envelope.client_id != row.client
                || envelope.client_id != signer.client_id()
                || envelope.id != row.id
                || !is_uuid_v7(&row.id)
                || target(&envelope.payload) != row.finding
                || i64::try_from(envelope.seq).ok() != Some(row.seq)
                || row.seq <= 0
                || envelope.seq > MAX_SAFE_INTEGER
                || envelope.hlc.pack().ok() != Some(row.hlc)
            {
                return Err(Error::Integrity);
            }
            let signature: [u8; 64] = BASE64_STANDARD
                .decode(&envelope.signature)
                .map_err(|_| Error::Integrity)?
                .try_into()
                .map_err(|_| Error::Integrity)?;
            if !verify_signature(
                &signer.signing_public_key(),
                &signing_body(&envelope)?,
                &signature,
            ) {
                return Err(Error::Integrity);
            }
            Ok(FindingDecisionHistory {
                operation_id: row.id,
                client_id: row.client,
                time: time(row.hlc)?,
                payload: envelope.payload,
            })
        })
        .collect()
}

pub(super) struct Display {
    pub state: FindingState,
    pub disposition: Option<DispositionSummary>,
    pub new_evidence: Option<u64>,
    pub expired: bool,
    pub until: Option<String>,
}

fn state(
    active: bool,
    disposition: Option<Disposition>,
    expired: bool,
    has_new_evidence: bool,
) -> FindingState {
    match (active, disposition) {
        (false, Some(Disposition::Fixed)) => FindingState::Fixed,
        (false, _) => FindingState::Gone,
        (true, None) => FindingState::New,
        (true, Some(Disposition::Confirmed)) => FindingState::Confirmed,
        (true, Some(Disposition::Fixed)) if has_new_evidence => FindingState::Recurred,
        (true, Some(Disposition::Fixed)) => FindingState::Fixed,
        (true, Some(Disposition::FalsePositive)) => FindingState::FalsePositive,
        (true, Some(Disposition::Accepted)) if expired => FindingState::New,
        (true, Some(Disposition::Accepted)) => FindingState::Accepted,
    }
}

/// 当前处置的时刻，历史按新到旧排。没有处置或已恢复时为空。
pub(super) fn decided_at(history: &[FindingDecisionHistory]) -> Result<Option<i64>, Error> {
    history
        .first()
        .filter(|item| matches!(item.payload, FindingDecisionPayload::SetDisposition { .. }))
        .map(|item| item.time.hlc.pack().map_err(|_| Error::Integrity))
        .transpose()
}

fn expired(disposition: Option<Disposition>, until: Option<&str>, today: &str) -> bool {
    disposition == Some(Disposition::Accepted) && until.is_some_and(|date| date < today)
}

pub(super) fn display(
    view: &Query<'_>,
    id: &str,
    active: bool,
    latest: Option<&FindingDecisionHistory>,
    today: &str,
) -> Result<Display, Error> {
    let mut display = Display {
        state: state(active, None, false, false),
        disposition: None,
        new_evidence: None,
        expired: false,
        until: None,
    };
    let Some(FindingDecisionHistory {
        payload:
            FindingDecisionPayload::SetDisposition {
                disposition,
                reason,
                until,
                ..
            },
        time,
        ..
    }) = latest
    else {
        return Ok(display);
    };
    let since = store::since(view, id, time.hlc.pack().map_err(|_| Error::Integrity)?)?;
    display.expired = expired(Some(*disposition), until.as_deref(), today);
    display.state = state(active, Some(*disposition), display.expired, since > 0);
    display.disposition = Some(DispositionSummary {
        disposition: *disposition,
        reason: *reason,
    });
    display.new_evidence = (since > 0 && *disposition != Disposition::Confirmed).then_some(since);
    display.until.clone_from(until);
    Ok(display)
}

pub(super) fn refresh(
    tx: &mut Tx<'_>,
    project: &str,
    id: &str,
    signer: &ClientIdentity,
) -> Result<FindingState, Error> {
    let today = today(&tx.query_view())?;
    refresh_on(tx, project, id, signer, &today)
}

fn refresh_on(
    tx: &mut Tx<'_>,
    project: &str,
    id: &str,
    signer: &ClientIdentity,
    today: &str,
) -> Result<FindingState, Error> {
    let display = {
        let view = tx.query_view();
        let row = store::finding(&view, id)?.ok_or(Error::Integrity)?;
        let latest = if row.has_decision {
            latest(&view, project, id, signer)?
        } else {
            None
        };
        display(&view, id, row.active, latest.as_ref(), today)?
    };
    store::set_display(tx, id, display.state, display.until.as_deref())?;
    Ok(display.state)
}

fn disposition(action: FindingDecisionAction) -> Option<Disposition> {
    Some(match action {
        FindingDecisionAction::Confirmed => Disposition::Confirmed,
        FindingDecisionAction::Fixed => Disposition::Fixed,
        FindingDecisionAction::FalsePositive => Disposition::FalsePositive,
        FindingDecisionAction::Accepted => Disposition::Accepted,
        FindingDecisionAction::Reopen => return None,
    })
}

pub(crate) fn validate(p: &FindingDecideParams) -> Result<(), Error> {
    let action = disposition(p.action);
    if p.id.is_empty()
        || p.id.len() > 1000
        || p.note
            .as_ref()
            .is_some_and(|s| s.len() > MAX_DECISION_NOTE_BYTES)
        || p.until.is_some() && action != Some(Disposition::Accepted)
        || action.map_or(p.note.is_some() || p.reason.is_some(), |d| {
            !d.allows_reason(p.reason)
        })
    {
        return Err(Error::Usage);
    }
    Ok(())
}

pub(crate) fn decide(
    session: &ProjectSession,
    signer: &ClientIdentity,
    params: FindingDecideParams,
) -> Result<FindingDecideResult, Error> {
    let removed = params.action == FindingDecisionAction::Fixed
        && params.reason == Some(DispositionReason::Removed);
    let mut result = decide_with_clock(session, signer, params, now_unix_ms)?;
    if removed {
        // 人工决定已经写入。提示只反映当前保留的导入出处，读取失败也照常返回决定。
        let warnings = session.db.read(|view| {
            let ids: Vec<_> = result.items.iter().map(|item| item.id.as_str()).collect();
            let findings = store::findings(view, &ids)?
                .into_iter()
                .map(store::Finding::with_payload)
                .collect::<Result<Vec<_>, _>>()?;
            let index = FindingPlaces::load(
                view,
                findings.iter().map(|(row, payload)| (row, payload)),
                &[],
                true,
            )?;
            let mut remaining = 1000;
            let mut warnings: Vec<FindingPlaceWarning> = Vec::new();
            let mut by_document = std::collections::HashMap::<String, usize>::new();
            let mut incomplete = false;
            for id in ids {
                let partial = index.incomplete(id);
                incomplete |= partial;
                for document in index.multiple(id, &session.id, partial) {
                    if let Some(&position) = by_document.get(&document.document_id) {
                        warnings[position].places_incomplete &= partial;
                    } else {
                        let places = index.index.paths(&document.document_id, 0, remaining);
                        remaining -= places.len();
                        by_document.insert(document.document_id.clone(), warnings.len());
                        warnings.push(FindingPlaceWarning {
                            document,
                            places,
                            places_incomplete: partial,
                        });
                    }
                }
            }
            Ok((warnings, incomplete))
        });
        match warnings {
            Ok((warnings, incomplete)) => {
                result.remaining_places = warnings;
                result.place_check_incomplete = incomplete;
            }
            Err(_) => result.place_check_incomplete = true,
        }
    }
    Ok(result)
}

pub(super) fn decide_with_clock(
    session: &ProjectSession,
    signer: &ClientIdentity,
    params: FindingDecideParams,
    now: impl FnOnce() -> u64,
) -> Result<FindingDecideResult, Error> {
    validate(&params)?;
    let action = disposition(params.action);
    if params.id.len() >= 128 {
        session.db.set_writer_page_cache_kib(16 * 1024);
    }
    let target_id = if params.id.len() == 1 {
        &params.id[0]
    } else {
        &session.id
    };
    let spec = OpSpec::new(AuditAction::FindingDecision, session.via).target(target_id);
    session
        .db
        .write(spec, |tx| {
            let today = local_date(&tx.query_view(), now())?;
            if let Some(until) = params.until.as_deref() {
                // 加零天使 SQLite 规范化日期，拒绝它可宽容读取的无效日历日期。
                let valid = tx
                    .query_view()
                    .query_i64("SELECT coalesce(date(?1,'+0 days')=?1,0)", &[until.into()])?;
                if valid != 1 || until < today.as_str() {
                    return Err(Error::Usage);
                }
            }
            let identities = store::identities(&tx.query_view(), &params.id)?;
            let resolved = params
                .id
                .iter()
                .map(|id| identities.get(id).ok_or(Error::NotFound))
                .collect::<Result<Vec<_>, Error>>()?;
            let mut seq = store::sequence(&tx.query_view(), signer.client_id())?;
            let mut decisions = Vec::with_capacity(params.id.len());
            for finding_id in params.id {
                let payload = if let Some(disposition) = action {
                    FindingDecisionPayload::SetDisposition {
                        finding_id,
                        disposition,
                        reason: params.reason,
                        note: params.note.clone(),
                        until: params.until.clone(),
                    }
                } else {
                    FindingDecisionPayload::ClearDisposition { finding_id }
                };
                seq = seq
                    .checked_add(1)
                    .filter(|seq| *seq <= MAX_SAFE_INTEGER)
                    .ok_or(Error::Integrity)?;
                let hlc = tx.hlc();
                let id = uuid_v7_at(hlc.wall_ms).map_err(|_| Error::Internal)?;
                let mut envelope = FindingDecisionEnvelope {
                    schema_version: DECISION_ENVELOPE_VERSION,
                    id,
                    project_id: session.id.clone(),
                    client_id: signer.client_id().into(),
                    seq,
                    hlc,
                    payload,
                    signature: String::new(),
                };
                envelope.signature = BASE64_STANDARD.encode(signer.sign(&signing_body(&envelope)?));
                decisions.push(envelope);
            }
            // 此事务中的决定共用一个 HLC，每个请求 ID 分别签名，规范 ID 只更新一次。
            let decision_hlc = tx.hlc_packed();
            let recurrent = if action == Some(Disposition::Fixed) {
                // 发现的末见时间覆盖同一事务里写入的证据首见时间。
                let candidates: BTreeSet<_> = resolved
                    .iter()
                    .filter(|identity| identity.active && identity.last_seen > decision_hlc)
                    .map(|identity| identity.canonical.as_str())
                    .collect();
                store::with_new_evidence(&tx.query_view(), &candidates, decision_hlc)?
            } else {
                Default::default()
            };
            let expired = expired(action, params.until.as_deref(), &today);
            let states: BTreeMap<_, _> = resolved
                .iter()
                .map(|identity| {
                    let id = identity.canonical.as_str();
                    (
                        id,
                        state(identity.active, action, expired, recurrent.contains(id)),
                    )
                })
                .collect();
            store::append_decisions(tx, signer.client_id(), &decisions)?;
            store::set_displays(tx, &states, params.until.as_deref())?;
            let operations: Vec<_> = decisions.into_iter().map(|envelope| envelope.id).collect();
            let mut detail = AuditDetail::new()
                .label("op", if action.is_some() { "set" } else { "clear" })
                .count("count", operations.len() as u64)
                .ids("operation_ids", &operations);
            if let Some(disposition) = action {
                detail = detail.label("disposition", disposition.as_str());
            }
            if let Some(reason) = params.reason {
                detail = detail.label("reason", reason.as_str());
            }
            tx.set_detail(detail);
            let items = operations
                .into_iter()
                .zip(resolved)
                .map(|(operation_id, identity)| FindingDecisionResult {
                    operation_id,
                    state: states[identity.canonical.as_str()],
                    id: identity.canonical.clone(),
                })
                .collect();
            Ok(FindingDecideResult {
                items,
                remaining_places: Vec::new(),
                place_check_incomplete: false,
            })
        })
        .map_err(Into::into)
}
