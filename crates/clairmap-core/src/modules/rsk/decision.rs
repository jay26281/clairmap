//! 签名决定和显示状态。派生结果重算只读取决定。

use base64::prelude::{BASE64_STANDARD, Engine as _};
use clairmap_contracts::{audit::AuditAction, common::Hlc, finding::*};

use super::{Error, store};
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

pub(super) fn today() -> String {
    let hlc = Hlc {
        wall_ms: now_unix_ms(),
        counter: 0,
    };
    rfc3339_hlc(hlc.pack().unwrap_or_default())
        .chars()
        .take(10)
        .collect()
}

fn target(payload: &FindingDecisionPayload) -> &str {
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

pub(super) fn display(
    view: &Query<'_>,
    id: &str,
    active: bool,
    latest: Option<&FindingDecisionHistory>,
    today: &str,
) -> Result<Display, Error> {
    let mut display = Display {
        state: if active {
            FindingState::New
        } else {
            FindingState::Gone
        },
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
    display.expired =
        *disposition == Disposition::Accepted && until.as_deref().is_some_and(|date| date <= today);
    display.state = match (active, disposition) {
        (false, Disposition::Fixed) => FindingState::Fixed,
        (false, _) => FindingState::Gone,
        (true, Disposition::Confirmed) => FindingState::Confirmed,
        (true, Disposition::Fixed) if since > 0 => FindingState::Recurred,
        (true, Disposition::Fixed) => FindingState::Fixed,
        (true, Disposition::FalsePositive) => FindingState::FalsePositive,
        (true, Disposition::Accepted) if display.expired => FindingState::New,
        (true, Disposition::Accepted) => FindingState::Accepted,
    };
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
    let display = {
        let view = tx.query_view();
        let row = store::finding(&view, id)?.ok_or(Error::Integrity)?;
        let latest = latest(&view, project, id, signer)?;
        display(&view, id, row.active, latest.as_ref(), &today())?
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
    validate(&params)?;
    let action = disposition(params.action);
    let target_id = if params.id.len() == 1 {
        &params.id[0]
    } else {
        &session.id
    };
    let spec = OpSpec::new(AuditAction::FindingDecision, session.via).target(target_id);
    session
        .db
        .write(spec, |tx| {
            if let Some(until) = params.until.as_deref() {
                // 加零天使 SQLite 规范化日期，拒绝它可宽容读取的无效日历日期。
                let valid = tx
                    .query_view()
                    .query_i64("SELECT coalesce(date(?1,'+0 days')=?1,0)", &[until.into()])?;
                if valid != 1 {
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
            let mut operations = Vec::with_capacity(params.id.len());
            let mut states = std::collections::BTreeMap::new();
            let today = today();
            for (finding_id, (canonical, active)) in params.id.into_iter().zip(&resolved) {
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
                store::append_decision(tx, &envelope, target(&envelope.payload))?;
                if !states.contains_key(canonical) {
                    // 此事务的新决定由本机签名，排序在此前决定之后。无需重读、验签历史。
                    let latest = FindingDecisionHistory {
                        operation_id: envelope.id.clone(),
                        client_id: envelope.client_id,
                        time: time(hlc.pack().map_err(|_| Error::Integrity)?)?,
                        payload: envelope.payload,
                    };
                    let state =
                        display(&tx.query_view(), canonical, *active, Some(&latest), &today)?;
                    store::set_display(tx, canonical, state.state, state.until.as_deref())?;
                    states.insert(canonical.clone(), state.state);
                }
                operations.push(envelope.id);
            }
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
                .map(|(operation_id, (id, _))| FindingDecisionResult {
                    operation_id,
                    state: states[id],
                    id: id.clone(),
                })
                .collect();
            Ok(FindingDecideResult { items })
        })
        .map_err(Into::into)
}
