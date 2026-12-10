use clairmap_contracts::common::Span;
use clairmap_contracts::entity::{
    CandidateIdentityBasis, DECISION_ENVELOPE_VERSION, DecisionEvidencePart, DecisionRevision,
};
use clairmap_contracts::ontology::{ONTOLOGY_REVISION, ONTOLOGY_VERSION};

use super::*;
use crate::infra::crypto::keystore::ClientIdentity;

const PROJECT: &str = "0190aaaa-0000-7000-8000-000000000001";
const CLIENT: &str = "0190aaaa-0000-7000-8000-000000000002";
const DOC: &str = "doc_dddddddddddddddddddddddddddddddd";

fn op(n: u64) -> String {
    format!("0190aaaa-0000-7000-8000-{n:012x}")
}

fn evidence(n: u64, rev: u64) -> DecisionEvidenceRef {
    DecisionEvidenceRef {
        mention_id: format!("men_{n:032x}"),
        document_id: DOC.to_owned(),
        generation: 1,
        revision: DecisionRevision {
            hlc: Hlc {
                wall_ms: rev,
                counter: 0,
            },
            client_id: CLIENT.to_owned(),
        },
    }
}

fn support(n: u64) -> DecisionIdentitySupport {
    DecisionIdentitySupport {
        role: DecisionSupportRole::Direct {},
        evidence: evidence(n, 1),
    }
}

fn basis(n: u64) -> DecisionIdentity {
    DecisionIdentity {
        id: format!("ent_{n:032x}"),
        entity_type: EntityType::Ip,
        identity_kind: EntityIdentityKind::Deterministic,
        canon_v: Some(1),
        supports: vec![support(n)],
    }
}

fn partition(n: u64, supports: Vec<DecisionIdentitySupport>) -> DecisionIdentity {
    DecisionIdentity {
        id: format!("ent_0190aaaa000070008000{n:012x}"),
        entity_type: EntityType::Ip,
        identity_kind: EntityIdentityKind::ManualPartition,
        canon_v: None,
        supports,
    }
}

fn envelope(n: u64, source: Source, payload: DecisionPayload) -> DecisionEnvelope {
    DecisionEnvelope {
        schema_version: DECISION_ENVELOPE_VERSION,
        id: op(n),
        project_id: PROJECT.to_owned(),
        ontology_version: ONTOLOGY_VERSION,
        ontology_revision: ONTOLOGY_REVISION,
        hlc: Hlc {
            wall_ms: n,
            counter: 0,
        },
        client_id: CLIENT.to_owned(),
        seq: n,
        source,
        payload,
        signature: String::new(),
    }
}

fn sign(e: DecisionEnvelope) -> VerifiedDecision {
    VerifiedDecision::signed_for_tests(
        e,
        &ClientIdentity::from_seeds_for_tests(CLIENT, &[0x11; 32], &[0x12; 32]),
    )
}

fn decision(n: u64, source: Source, payload: DecisionPayload) -> VerifiedDecision {
    sign(envelope(n, source, payload))
}

fn merge(
    n: u64,
    source: Source,
    left: &[&DecisionIdentity],
    right: &[&DecisionIdentity],
) -> VerifiedDecision {
    decision(
        n,
        source,
        DecisionPayload::Merge {
            left: left.iter().map(|i| (**i).clone()).collect(),
            right: right.iter().map(|i| (**i).clone()).collect(),
        },
    )
}

fn split(
    n: u64,
    basis: &DecisionIdentity,
    original: &DecisionIdentity,
    target: &DecisionIdentity,
    inherited: &[&DecisionIdentity],
    member: &DecisionIdentitySupport,
    previous: Option<u64>,
) -> VerifiedDecision {
    decision(
        n,
        Source::Human,
        DecisionPayload::Split {
            original: vec![original.clone()],
            separated_from: inherited.iter().map(|i| (**i).clone()).collect(),
            new_entity: target.clone(),
            moves: vec![DecisionSupportMove {
                basis_entity_id: basis.id.clone(),
                from_entity_id: original.id.clone(),
                role: member.role.clone(),
                evidence: member.evidence.clone(),
                previous_operation_id: previous.map(op),
            }],
        },
    )
}

fn run(
    facts: &[DecisionIdentity],
    s: &[DecisionEvidenceRef],
    ops: &[VerifiedDecision],
) -> Result<Replay> {
    replay(
        ReplayInput {
            identities: facts,
            evidence: s,
            relations: &BTreeSet::new(),
        },
        ops,
    )
}

#[test]
fn ers_005_split_concurrent_branches_cannot_win_via_a_losing_predecessor() {
    let mut a = basis(1);
    a.supports.push(support(9));
    let mut same_mention_other_slot = basis(2);
    same_mention_other_slot.supports[0].evidence = a.supports[0].evidence.clone();
    same_mention_other_slot.supports[0].role = DecisionSupportRole::Verified {
        token: "a".repeat(64),
    };
    let b = partition(2, vec![support(1)]);
    let c = partition(3, vec![support(1)]);
    let d = partition(4, vec![support(1)]);
    let mut ops = vec![
        split(1, &a, &a, &b, &[], &a.supports[0], None),
        split(2, &a, &b, &c, &[&a], &a.supports[0], Some(1)),
        split(3, &a, &a, &d, &[], &a.supports[0], None),
    ];
    let facts = [a.clone(), same_mention_other_slot.clone()];
    let result = run(&facts, &[], &ops).unwrap();
    ops.reverse();
    assert!(run(&facts, &[], &ops).unwrap() == result);
    let first = SupportSlot::new(&a.id, &a.supports[0].evidence, &a.supports[0].role);
    assert!(
        result.assignments[&first].entity_id == d.id
            && result.assignments[&first].operation_id == op(3)
    );
    assert_eq!(result.assignments.len(), 1, "其余原身份/角色不搬移");
    assert!(result.identities.contains_key(&c.id), "落败分区仍可追溯");
    assert_eq!(result.outcomes[&op(2)], Outcome::Superseded);
    assert_eq!(
        result.separations.keys().cloned().collect::<Vec<_>>(),
        vec![pair(&a.id, &d.id)]
    );
}

#[test]
fn ers_005_cannot_take_back_a_separator_from_a_failed_multi_side_merge() {
    let a = basis(1);
    let b = partition(2, vec![support(1)]);
    let c = partition(3, vec![support(1)]);
    let mut ops = vec![
        split(2, &a, &a, &b, &[], &a.supports[0], None),
        split(3, &a, &b, &c, &[&a], &a.supports[0], Some(2)),
        // 较新的失败操作虽明确横跨 A-C、B-C，却没有横跨同侧的 A-B。
        merge(4, Source::Human, &[&a, &b], &[&c]),
        merge(1, Source::Rule, &[&a], &[&c]),
    ];
    let result = run(std::slice::from_ref(&a), &[], &ops).unwrap();
    assert_eq!(result.outcomes[&op(4)], Outcome::Blocked);
    assert_eq!(result.outcomes[&op(1)], Outcome::Blocked);
    assert_eq!(result.separations.len(), 3);
    assert_eq!(result.canonical[&c.id], c.id);
    ops.push(merge(5, Source::Human, &[&a], &[&c]));
    let result = run(std::slice::from_ref(&a), &[], &ops).unwrap();
    assert_eq!(result.canonical[&c.id], a.id, "独立取字典序最小 ID");
    assert_eq!(result.separations.len(), 2);
    assert!(!result.separations.contains_key(&pair(&a.id, &c.id)));
    assert_eq!(
        result.outcomes[&op(4)],
        Outcome::Blocked,
        "不能绕过另外两条分隔"
    );
}

#[test]
fn ers_005_cannot_link_only_blocks_automation_and_status_does_not_move_with_support() {
    let a = basis(1);
    let b = basis(2);
    let c = partition(3, vec![support(1)]);
    let facts = [a.clone(), b.clone()];
    let mut ops = vec![
        decision(
            1,
            Source::Human,
            DecisionPayload::Confirm {
                target: DecisionTarget::Entity {
                    members: vec![a.clone()],
                },
            },
        ),
        split(2, &a, &a, &c, &[], &a.supports[0], None),
        decision(
            3,
            Source::Human,
            DecisionPayload::CannotLink {
                left: a.clone(),
                right: b.clone(),
            },
        ),
        merge(9, Source::Rule, &[&a], &[&b]),
        decision(
            10,
            Source::Rule,
            DecisionPayload::Reject {
                target: DecisionTarget::Entity {
                    members: vec![a.clone()],
                },
            },
        ),
    ];
    let result = run(&facts, &[], &ops).unwrap();
    assert_eq!(result.outcomes[&op(9)], Outcome::Blocked);
    assert_eq!(result.entity_states[&a.id], Status::Confirmed);
    assert!(!result.entity_states.contains_key(&c.id));
    ops.push(merge(5, Source::Human, &[&a], &[&b]));
    let result = run(&facts, &[], &ops).unwrap();
    assert_eq!(result.canonical[&b.id], a.id);
    assert_eq!(result.outcomes[&op(5)], Outcome::Applied);
    assert!(result.cannot_link_warnings.contains(&op(5)));
    assert_eq!(
        result.outcomes[&op(9)],
        Outcome::Applied,
        "自动边没有新跨入 can’t-link 对"
    );
}

#[test]
fn ers_005_signed_historical_witness_rebuilds_only_when_locator_arrives() {
    let old = basis(1);
    let mut new = basis(2);
    new.supports[0].evidence = evidence(1, 2);
    let peer = basis(3);
    let ops = [merge(1, Source::Human, &[&old], &[&peer])];
    let result = run(std::slice::from_ref(&peer), &[], &ops).unwrap();
    assert_eq!(result.outcomes[&op(1)], Outcome::Pending);
    assert!(!result.canonical.contains_key(&old.id));
    let current = [peer.clone(), new.clone()];
    let result = run(&current, &[], &ops).unwrap();
    assert_eq!(
        result.outcomes[&op(1)],
        Outcome::Pending,
        "同提及的其他修订不等于已经核对旧修订"
    );
    let mut admitted = old.supports[0].evidence.clone();
    admitted.generation += 1;
    let result = run(&current, &[admitted], &ops).unwrap();
    assert_eq!(result.canonical[&peer.id], old.id);
    assert_eq!(
        result.canonical[&new.id], new.id,
        "新解释不被签名旧修订偷换"
    );
    assert!(result.witnessed.contains(&old.id));
    assert!(!result.witnessed.contains(&new.id));
    let mut contradictory = new;
    contradictory.supports[0].evidence = evidence(1, 1);
    assert!(matches!(
        run(&[peer, contradictory], &[], &ops),
        Err(ReplayError::Integrity)
    ));
}

#[test]
fn ers_005_split_predecessor_must_be_earlier_and_move_exact_same_slot() {
    let a = basis(1);
    let b = partition(2, vec![support(1)]);
    let c = partition(3, vec![support(1)]);
    let first = split(1, &a, &a, &b, &[], &a.supports[0], None);
    let second = split(2, &a, &b, &c, &[&a], &a.supports[0], Some(1));
    let result = run(std::slice::from_ref(&a), &[], std::slice::from_ref(&second)).unwrap();
    assert_eq!(result.outcomes[&op(2)], Outcome::Pending);
    assert!(!result.identities.contains_key(&c.id));
    let mut wrong = second.envelope().clone();
    if let DecisionPayload::Split {
        moves, new_entity, ..
    } = &mut wrong.payload
    {
        moves[0].role = DecisionSupportRole::Anchor {};
        new_entity.supports[0].role = DecisionSupportRole::Anchor {};
    }
    assert!(matches!(
        run(&[a], &[], &[first, sign(wrong)]),
        Err(ReplayError::Dependency)
    ));
}

#[test]
fn ers_005_same_id_and_sequence_are_not_first_arrival_wins() {
    let a = basis(1);
    let b = basis(2);
    let z = merge(1, Source::Human, &[&a], &[&b]);
    let facts = [a.clone(), b.clone()];
    assert!(run(&facts, &[], &[z.clone(), z.clone()]).is_ok());
    let mut fork = z.envelope().clone();
    fork.id = op(2);
    assert!(matches!(
        run(&facts, &[], &[z.clone(), sign(fork)]),
        Err(ReplayError::Integrity)
    ));
    let mut revision = z.envelope().clone();
    revision.seq = 2;
    assert!(matches!(
        run(&facts, &[], &[z, sign(revision)]),
        Err(ReplayError::Integrity)
    ));
}

#[test]
fn ers_004_alias_keys_preserve_owner_and_independent_source() {
    let a = basis(1);
    let origin = evidence(9, 1);
    let other = evidence(10, 1);
    let alias_a = format!("als_{:032x}", 1);
    let alias_b = format!("als_{:032x}", 2);
    let name = |e: &DecisionEvidenceRef, with_provenance: bool| DecisionAliasBasis::Name {
        evidence: e.clone(),
        provenance_id: with_provenance.then(|| format!("prv_{:032x}", 1)),
    };
    let add = |n, id: &String, basis| {
        decision(
            n,
            Source::Human,
            DecisionPayload::AliasAdd {
                owner: a.clone(),
                alias_id: id.clone(),
                basis,
            },
        )
    };
    let mut ops = vec![
        add(1, &alias_a, name(&origin, true)),
        add(2, &alias_b, name(&other, false)),
        decision(
            3,
            Source::Human,
            DecisionPayload::AliasRemove {
                owner: a.clone(),
                alias_id: alias_a.clone(),
                basis: name(&origin, false),
            },
        ),
    ];
    let facts = [a.clone()];
    let s = [origin.clone(), other];
    let result = run(&facts, &s, &ops).unwrap();
    assert!(!result.aliases[&alias_a].present);
    assert!(result.aliases[&alias_b].present);
    assert_eq!(result.aliases[&alias_a].owner_entity_id, a.id);
    ops.push(add(4, &alias_a, name(&origin, true)));
    assert!(run(&facts, &s, &ops).unwrap().aliases[&alias_a].present);
}

#[test]
fn ext_012_missing_lock_can_recover_on_same_full_explanation_or_be_cleared() {
    let key = CandidateSelectionKey {
        document_id: DOC.to_owned(),
        block_id: format!("blk_{:032x}", 1),
        span: Span { start: 2, end: 6 },
        slot: CandidateSelectionSlot::Default {},
    };
    let frozen = CandidateInterpretation {
        entity_type: EntityType::Ip,
        evidence: evidence(1, 1),
        role: DecisionSupportRole::Direct {},
        identity: CandidateIdentityBasis::Deterministic {
            entity_id: basis(1).id,
        },
        parts: vec![DecisionEvidencePart {
            block_id: key.block_id.clone(),
            span: Span { start: 9, end: 10 },
        }],
        binding_token: None,
        parents: vec![],
    };
    let selected = decision(
        1,
        Source::Human,
        DecisionPayload::SelectCandidate {
            key: key.clone(),
            interpretation: frozen.clone(),
        },
    );
    let result = run(&[], &[], std::slice::from_ref(&selected)).unwrap();
    let lock = &result.candidate_locks[&CandidateKey::new(&key)];
    assert!(lock.pending);
    let mut replacement = frozen.clone();
    replacement.evidence = evidence(7, 2);
    assert!(
        lock.matches(&key, &replacement),
        "已验证的解释即使换提及 ID 也可恢复"
    );
    replacement.identity = CandidateIdentityBasis::Deterministic {
        entity_id: basis(2).id,
    };
    assert!(
        !lock.matches(&key, &replacement),
        "原 ID 不可绕过规范身份检查"
    );
    let cleared = decision(
        2,
        Source::Human,
        DecisionPayload::ClearCandidateSelection {
            key,
            selection_id: op(1),
        },
    );
    let result = run(&[], &[], &[cleared, selected]).unwrap();
    assert!(
        result.candidate_locks.is_empty(),
        "可以清掉没有现存证据的旧锁"
    );
}

#[test]
fn ers_004_concurrent_registration_retains_both_births_but_one_wins() {
    let e = evidence(1, 1);
    let soft = |n| {
        let mut i = partition(n, vec![support(1)]);
        i.identity_kind = EntityIdentityKind::ManualSoft;
        i.entity_type = EntityType::MobileApp;
        i
    };
    let a = soft(1);
    let b = soft(2);
    let ops = [
        decision(
            2,
            Source::Model,
            DecisionPayload::CreateSoft { entity: b.clone() },
        ),
        decision(
            1,
            Source::Human,
            DecisionPayload::CreateSoft { entity: a.clone() },
        ),
    ];
    let result = run(&[], std::slice::from_ref(&e), &ops).unwrap();
    assert!(result.identities.contains_key(&a.id) && result.identities.contains_key(&b.id));
    assert_eq!(
        result.registrations[&(e.mention_id, "direct".to_owned())].entity_id,
        a.id
    );
    assert_eq!(result.outcomes[&op(2)], Outcome::Superseded);
    assert_eq!(result.canonical[&b.id], b.id, "登记不自动合并");
}
