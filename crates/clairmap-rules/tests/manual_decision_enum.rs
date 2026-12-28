use clairmap_contracts::ontology::EntityType;
use clairmap_rules::engine::arbitration::{
    Candidate, DocumentInput, Evidence, Identity, Location, ManualSelection, ManualSelections,
    SelectionKey, Slot, SupportKey, arbitrate,
};
use std::collections::BTreeMap;

fn candidate(id: &'static str, kind: EntityType, span: (u32, u32)) -> Candidate<'static> {
    let identity = match kind.id_scheme() {
        clairmap_contracts::ontology::IdScheme::Deterministic => Identity::Deterministic(id),
        clairmap_contracts::ontology::IdScheme::Random => Identity::Unanchored,
    };
    Candidate::new(
        SupportKey {
            mention_id: id,
            source: "rule",
        },
        Evidence {
            document_id: "doc",
            ir_revision: 7,
            location: Location {
                block_id: "one",
                start: span.0,
                end: span.1,
            },
            parts: &[],
        },
        kind,
        identity,
        0.5,
    )
}

fn run(candidates: &[Candidate<'static>], selected: Option<usize>) -> Vec<String> {
    let blocks = BTreeMap::from([("one", 100u32)]);
    let mut manual = ManualSelections::new();
    if let Some(index) = selected {
        let c = &candidates[index];
        manual.insert(
            SelectionKey {
                location: c.evidence.location,
                slot: Slot::Default,
            },
            ManualSelection {
                mention_id: c.key.mention_id,
                entity_type: c.entity_type,
                parts: c.evidence.parts,
                identity: c.identity,
                binding: None,
                parents: &[],
                rejected: false,
                protected: false,
            },
        );
    }
    let outcome = arbitrate(
        DocumentInput {
            document_id: "doc",
            ir_revision: 7,
            blocks: &blocks,
            ruleset_fingerprint: [1; 32],
            max_supports: 100,
            preview_types: &[],
        },
        candidates,
        &manual,
    )
    .expect("合成仲裁输入");
    let winners = outcome
        .winners
        .iter()
        .map(|winner| {
            format!(
                "{}:{:?}",
                winner.representative.key.mention_id, winner.representative.entity_type
            )
        })
        .collect::<Vec<_>>();
    if let Some(index) = selected {
        assert!(
            outcome
                .winners
                .iter()
                .any(|winner| winner.representative.key.mention_id
                    == candidates[index].key.mention_id),
            "selected candidate did not win: selected={} winners={:?}",
            candidates[index].key.mention_id,
            winners
        );
    }
    assert!(
        !candidates.is_empty() && !winners.is_empty(),
        "usable explanations must leave a winner"
    );
    winners
}

#[test]
fn ers_005_manual_decision_enumeration_covers_explanation_and_position_combinations() {
    let kinds = [
        EntityType::Account,
        EntityType::Credential,
        EntityType::Domain,
        EntityType::Host,
        EntityType::Url,
        EntityType::WebPath,
        EntityType::Person,
        EntityType::Email,
        EntityType::Ip,
    ];
    let mut combinations = 0usize;
    let mut output_lines = Vec::new();
    for a in 0..kinds.len() {
        for b in (a + 1)..=kinds.len() {
            for c in b..=kinds.len() {
                let count = usize::from(c < kinds.len()) + 2;
                if count == 2 && c != kinds.len() {
                    continue;
                }
                if count == 3 && c == kinds.len() {
                    continue;
                }
                let selected_kinds = if count == 2 {
                    vec![kinds[a], kinds[b - 1]]
                } else {
                    vec![kinds[a], kinds[b - 1], kinds[c - 1]]
                };
                for relation in 0..4 {
                    let spans: Vec<_> = match (count, relation) {
                        (2, 0) => vec![(20, 40), (20, 40)],
                        (2, 1) => vec![(10, 50), (20, 40)],
                        (2, 2) => vec![(20, 40), (10, 50)],
                        (2, _) => vec![(10, 30), (20, 40)],
                        (3, 0) => vec![(20, 40), (20, 40), (20, 40)],
                        (3, 1) => vec![(10, 50), (20, 40), (60, 70)],
                        (3, 2) => vec![(20, 40), (10, 50), (60, 70)],
                        (3, _) => vec![(10, 30), (20, 40), (60, 70)],
                        _ => unreachable!(),
                    };
                    let candidates = selected_kinds
                        .iter()
                        .enumerate()
                        .map(|(index, kind)| {
                            candidate(
                                Box::leak(
                                    format!("enum-{a}-{b}-{c}-{relation}-{index}").into_boxed_str(),
                                ),
                                *kind,
                                spans[index],
                            )
                        })
                        .collect::<Vec<_>>();
                    let none = run(&candidates, None);
                    output_lines.push(format!("{count}:{a}:{b}:{c}:{relation}:none:{none:?}"));
                    for selected in 0..count {
                        let winners = run(&candidates, Some(selected));
                        output_lines.push(format!(
                            "{count}:{a}:{b}:{c}:{relation}:selected:{selected}:{winners:?}"
                        ));
                    }
                    combinations += 1 + count;
                }
            }
        }
    }
    println!(
        "ENUM_COMBINATIONS={} OUTPUT_LINES={}",
        combinations,
        output_lines.len()
    );
    for line in &output_lines {
        println!("{line}");
    }
    assert_eq!(
        combinations,
        output_lines
            .iter()
            .filter(|line| line.contains(":none:") || line.contains(":selected:"))
            .count()
    );
}
