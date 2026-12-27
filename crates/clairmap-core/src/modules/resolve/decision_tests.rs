use clairmap_contracts::audit::{AuditAction, Via};

use super::*;
use crate::infra::db::{OpSpec, WriteError};
use crate::modules::ingest::test_support::TestProject;

const CLIENT: &str = "0190aaaa-0000-7000-8000-000000000001";
const PROJECT: &str = "0190aaaa-0000-7000-8000-000000000002";
const OP: &str = "0190aaaa-0000-7000-8000-000000000003";

fn signer(id: &str) -> ClientIdentity {
    ClientIdentity::from_seeds_for_tests(id, &[0x11; 32], &[0x22; 32])
}

fn payload() -> DecisionPayload {
    DecisionPayload::Confirm {
        target: DecisionTarget::Relation {
            relation_id: format!("rel_{:032x}", 1),
        },
    }
}

fn envelope() -> DecisionEnvelope {
    DecisionEnvelope {
        schema_version: DECISION_ENVELOPE_VERSION,
        ontology_version: ONTOLOGY_VERSION,
        ontology_revision: ONTOLOGY_REVISION,
        id: OP.to_owned(),
        project_id: PROJECT.to_owned(),
        client_id: CLIENT.to_owned(),
        seq: MAX_SAFE_INTEGER,
        hlc: Hlc {
            wall_ms: Hlc::WALL_MS_MAX,
            counter: Hlc::COUNTER_MAX,
        },
        source: Source::Human,
        payload: payload(),
        signature: String::new(),
    }
}

#[test]
fn ers_005_strict_signature_rejects_tampering_without_packing_hlc_into_jcs() {
    let signer = signer(CLIENT);
    let mut key = |_: &str| Some(signer.signing_public_key());
    let (expected, bytes) = sign(envelope(), &signer).expect("签名");
    let (_, decoded) = read_signed(&bytes, PROJECT, &mut key).expect("签名有效");
    assert!(
        decoded
            .as_ref()
            .is_some_and(|d| d.envelope() == expected.envelope())
    );
    assert_eq!(expected.envelope().hlc.pack().unwrap(), i64::MAX);
    let mut new: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(new["hlc"]["wall_ms"], Hlc::WALL_MS_MAX);
    new["payload"]["target"]["relation_id"] = format!("rel_{:032x}", 2).into();
    assert!(matches!(
        read_signed(&canonical(&new).unwrap(), PROJECT, &mut key),
        Err(DecisionError::Signature)
    ));
    assert!(matches!(
        read_signed(&bytes, OP, &mut key),
        Err(DecisionError::Scope)
    ));
    let mut noncanonical = bytes.clone();
    noncanonical.push(b' ');
    assert!(matches!(
        read_signed(&noncanonical, PROJECT, &mut key),
        Err(DecisionError::Integrity)
    ));
    let mut unsafe_seq = envelope();
    unsafe_seq.seq += 1;
    assert!(matches!(
        sign(unsafe_seq, &signer),
        Err(DecisionError::Invalid)
    ));
}

#[test]
fn ers_005_new_envelope_revision_is_authenticated_but_not_interpreted() {
    let signer = signer(CLIENT);
    let mut value = serde_json::to_value(envelope()).unwrap();
    value["schema_version"] = (DECISION_ENVELOPE_VERSION + 1).into();
    value["payload"] = serde_json::json!({"kind":"future_variant","field":123});
    let body = signing_body(&mut value).unwrap();
    value["signature"] = BASE64_STANDARD.encode(signer.sign(&body)).into();
    let bytes = canonical(&value).unwrap();
    let (head, decision) =
        read_signed(&bytes, PROJECT, &mut |_| Some(signer.signing_public_key())).unwrap();
    assert_eq!(head.schema_version, DECISION_ENVELOPE_VERSION + 1);
    assert!(decision.is_none());
}

/// 读写决定日志时库出了什么错，原样带出去：盘满、只读与坏页的说法不同。
#[test]
fn sec_005_a_storage_failure_keeps_its_cause() {
    use crate::infra::db::failures_for_tests::{DAMAGE, ENVIRONMENT, query};
    use crate::modules::resolve::{EntityDecisionError, decision_error};

    for code in ENVIRONMENT.map(|(code, _)| code).into_iter().chain(DAMAGE) {
        let kept = decision_error(DecisionError::from(query(code)));
        assert!(matches!(kept, EntityDecisionError::Sql(error) if error == query(code)));
    }
}

#[test]
fn ers_005_decision_sequence_append_and_failed_projection_are_atomic() {
    let project = TestProject::new();
    let db = &project.session.db;
    let signer = signer(&project.session.client_id);
    let op = || OpSpec::new(AuditAction::EntityDecision, Via::Cli);
    let first = db
        .write(op(), |tx| {
            append_local(tx, &signer, Source::Human, payload())
        })
        .unwrap();
    assert_eq!(first.envelope().seq, 1);
    let rollback = db.write(op(), |tx| {
        assert_eq!(
            append_local(tx, &signer, Source::Human, payload())?
                .envelope()
                .seq,
            2
        );
        Err::<(), _>(DecisionError::Budget)
    });
    assert!(matches!(
        rollback,
        Err(WriteError::Op(DecisionError::Budget))
    ));
    let second = db
        .write(op(), |tx| {
            append_local(tx, &signer, Source::Human, payload())
        })
        .unwrap();
    assert_eq!(second.envelope().seq, 2);
    let loaded = db
        .read(|view| {
            Ok(load(view, &project.project_id, |client| {
                (client == signer.client_id()).then(|| signer.signing_public_key())
            }))
        })
        .unwrap()
        .unwrap();
    assert!(
        loaded
            .iter()
            .map(VerifiedDecision::envelope)
            .eq([first.envelope(), second.envelope()])
    );
    let changed = db.write(op(), |tx| {
        tx.execute("UPDATE ers_decision SET seq = seq + 1", &[])
    });
    assert!(changed.is_err(), "日志拒绝原地修改");
    let deleted = db.write(op(), |tx| tx.execute("DELETE FROM ers_decision", &[]));
    assert!(deleted.is_err(), "日志拒绝删除");
}

#[test]
fn ers_005_adding_same_record_is_idempotent_but_forks_are_not() {
    let project = TestProject::new();
    let db = &project.session.db;
    let signer = signer(&project.session.client_id);
    db.write(OpSpec::new(AuditAction::EntityDecision, Via::Cli), |tx| {
        let initial = append_local(tx, &signer, Source::Human, payload())?;
        let (initial, original_bytes) = sign(initial.envelope().clone(), &signer)?;
        insert(tx, &initial, &original_bytes)?;
        let mut other_id = initial.envelope().clone();
        other_id.id = OP.to_owned();
        let (other_id, bytes) = sign(other_id, &signer)?;
        assert_eq!(insert(tx, &other_id, &bytes), Err(DecisionError::Integrity));
        let mut other_payload = initial.envelope().clone();
        other_payload.payload = match payload() {
            DecisionPayload::Confirm { target } => DecisionPayload::Reject { target },
            _ => unreachable!(),
        };
        let (other_payload, bytes) = sign(other_payload, &signer)?;
        assert_eq!(
            insert(tx, &other_payload, &bytes),
            Err(DecisionError::Integrity)
        );
        Ok::<(), DecisionError>(())
    })
    .unwrap();
}
