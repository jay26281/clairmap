use super::*;
use crate::infra::crypto::keystore::Secret32;

fn make_ledger(process: &str) -> Ledger {
    Ledger {
        start: Instant::now(),
        process: process.into(),
        grants: Mutex::new(HashMap::new()),
    }
}

fn scope<'a>(project: &'a str, via: Via, window: &'a str) -> Scope<'a> {
    Scope {
        project,
        via,
        window,
    }
}

fn export() -> Request {
    Request {
        entity: json!(["old", "current"]),
        inputs: Inputs::Export(json!({"without_values": true})),
    }
}

fn fixture() -> (Ledger, HmacIds, Request, Scope<'static>) {
    (
        make_ledger("process"),
        HmacIds::new(Secret32::new([3; 32])),
        export(),
        scope("project", Via::Gui, "window"),
    )
}

#[test]
fn ers_005_confirmation_expires() {
    let (ledger, ids, request, client) = fixture();
    let (token, _) = ledger.issue_at(&ids, client, &request, 0).unwrap();
    let (fresh, _) = ledger.issue_at(&ids, client, &request, 300_000).unwrap();
    assert_eq!(
        ledger.take_at(&ids, client, &token, 300_000).err(),
        Some(Rejection::Expired)
    );
    ledger
        .take_at(&ids, client, &fresh, 599_999)
        .unwrap()
        .verify(&ids, Some(&request))
        .unwrap();
}

#[test]
fn ers_005_confirmation_deadline_matches_the_core_cutoff() {
    let (ledger, ids, request, client) = fixture();
    let (credential, cutoff) = ledger.issue_at(&ids, client, &request, 6_500).unwrap();
    let command_started = ledger.start + Duration::from_millis(4_250);
    assert_eq!(
        ledger.command_deadline(cutoff, command_started).unwrap(),
        302_250,
    );
    assert_eq!(
        ledger.take_at(&ids, client, &credential, cutoff).err(),
        Some(Rejection::Expired),
    );
}

#[test]
fn ers_005_confirmation_rejects_another_project_or_client() {
    let (ledger, ids, request, client) = fixture();
    let (token, _) = ledger.issue_at(&ids, client, &request, 0).unwrap();
    for other in [
        scope("another-project", Via::Gui, "window"),
        scope("project", Via::Gui, "another-window"),
        scope("project", Via::Cli, ""),
    ] {
        assert_eq!(
            ledger.take_at(&ids, other, &token, 0).err(),
            Some(Rejection::Scope)
        );
    }
    ledger
        .take_at(&ids, client, &token, 0)
        .unwrap()
        .verify(&ids, Some(&request))
        .unwrap();

    let cli = scope("project", Via::Cli, "");
    let (token, _) = ledger.issue_at(&ids, cli, &request, 0).unwrap();
    let another_process = make_ledger("other-process");
    assert_eq!(
        another_process.take_at(&ids, cli, &token, 0).err(),
        Some(Rejection::Scope)
    );
}

#[test]
fn ers_005_confirmation_rejects_replay() {
    let (ledger, ids, request, client) = fixture();
    let (token, _) = ledger.issue_at(&ids, client, &request, 0).unwrap();
    let results = std::thread::scope(|threads| {
        let first = threads.spawn(|| ledger.take_at(&ids, client, &token, 1).err());
        let second = threads.spawn(|| ledger.take_at(&ids, client, &token, 1).err());
        [first.join().unwrap(), second.join().unwrap()]
    });
    assert!(results.contains(&None));
    assert!(results.contains(&Some(Rejection::Used)));
}

#[test]
fn ers_005_confirmation_identifies_changed_items_without_value() {
    let (ledger, ids, export, client) = fixture();
    let qa = |entity, model, question| Request {
        entity: json!(entity),
        inputs: Inputs::Qa {
            model: json!(model),
            question: json!(question),
        },
    };
    let original = qa("old", "initial model", "initial question");
    let changes = [
        (
            &original,
            qa("old", "fixture value", "initial question"),
            Rejection::Model,
            "模型配置",
            "model_configuration",
        ),
        (
            &original,
            qa("old", "initial model", "fixture value"),
            Rejection::Question,
            "题目",
            "question",
        ),
        (
            &original,
            qa("fixture value", "initial model", "initial question"),
            Rejection::Entity,
            "实体",
            "entity",
        ),
        (
            &export,
            Request {
                entity: json!(["old", "current"]),
                inputs: Inputs::Export(json!("fixture value")),
            },
            Rejection::ExportOptions,
            "导出选项",
            "export_options",
        ),
    ];
    for (request, modified, expected, item, code) in changes {
        let (token, _) = ledger.issue_at(&ids, client, request, 0).unwrap();
        let reason = ledger
            .take_at(&ids, client, &token, 0)
            .unwrap()
            .verify(&ids, Some(&modified))
            .unwrap_err();
        assert_eq!(reason, expected);
        let error = reason.error();
        assert!(error.message.contains(item));
        assert!(!error.message.contains("fixture value"));
        assert_eq!(error.advice.unwrap().params["confirmation_reason"], code);
        assert_eq!(
            ledger.take_at(&ids, client, &token, 0).err(),
            Some(Rejection::Used)
        );
    }
}
