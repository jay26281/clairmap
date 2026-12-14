//! 审计（LOG-001）：`note_add` 事件的 detail 只有计数与布尔，`target` 是笔记 ID，链完整；输入被拒时不记事件。

use clairmap_contracts::audit::Outcome;
use clairmap_contracts::ingest::DuplicatePolicy;
use serde_json::json;

use super::support::{add, add_with, import_as_file, note_events, object_file_count};
use crate::infra::db::OpError;
use crate::infra::ids::is_uuid_v7;
use crate::modules::audit::{ChainVerdict, verify_chain};
use crate::modules::ingest::IngestError;
use crate::modules::ingest::test_support::TestProject;
use crate::modules::note::store::note_exists;
use crate::modules::note::{NoteError, NoteOptions, add_note};

#[test]
fn log_001_note_add_event_detail_holds_only_flags_and_counts() {
    let project = TestProject::new();
    let session = &project.session;
    let text = "审计事件里不能出现这段文字 admin / Oa@2026";
    let source = "审计事件里也不能出现这个来源";

    // 新内容：created_document = true，duplicate = false；target 是新笔记的 ID。
    let first = add_with(session, text, DuplicatePolicy::Append, Some(source));
    let events = note_events(session);
    assert_eq!(events.len(), 1, "每次添加恰好一条事件");
    let event = &events[0];
    assert_eq!(event.outcome, "success");
    assert_eq!(event.via, "cli");
    assert_eq!(
        event.project_id.as_deref(),
        Some(project.project_id.as_str())
    );
    assert_eq!(event.target, first.note_id);
    assert_eq!(
        event.detail,
        Some(json!({ "bytes": text.len(), "created_document": true, "duplicate": false }))
    );

    // append 的重复：created_document = false，duplicate = true；target 是新建的那条笔记。
    let second = add(session, text);
    let events = note_events(session);
    assert_eq!(events.len(), 2);
    assert_eq!(events[1].target, second.note_id);
    assert_eq!(
        events[1].detail,
        Some(json!({ "bytes": text.len(), "created_document": false, "duplicate": true }))
    );

    // remind 命中已有的笔记：没有新建，事件的 target 是那条已有的（最早的）笔记。
    let reminded = add_with(session, text, DuplicatePolicy::Remind, None);
    assert!(!reminded.created_note);
    let events = note_events(session);
    assert_eq!(events.len(), 3, "remind 也是一次操作，记一条事件");
    assert_eq!(events[2].outcome, "success");
    assert_eq!(events[2].target, first.note_id);
    assert_eq!(
        events[2].detail,
        Some(json!({ "bytes": text.len(), "created_document": false, "duplicate": true }))
    );

    // remind 命中的内容只作为文件导入过：没有对应的笔记；target 是预先生成而没有入库的 ID。
    import_as_file(session, "只是个文件", "说明.txt", None);
    let reminded = add_with(session, "只是个文件", DuplicatePolicy::Remind, None);
    assert!(reminded.note_id.is_none());
    let events = note_events(session);
    assert_eq!(events.len(), 4);
    let target = events[3].target.clone().expect("有 target");
    assert!(is_uuid_v7(&target));
    assert!(
        !session
            .db
            .read(|view| note_exists(view, &target))
            .expect("读"),
        "没有新建笔记，这个 ID 不在库里"
    );

    // 事件里没有正文与来源，链完整。
    let dump = format!("{events:?}");
    for secret in [text, source, "admin", "Oa@2026"] {
        assert!(!dump.contains(secret), "事件里不应出现 {secret}");
    }
    assert!(matches!(
        verify_chain(&session.db).expect("校验"),
        ChainVerdict::Intact { .. }
    ));
}

#[test]
fn log_001_input_rejected_before_any_write_records_no_event() {
    let project = TestProject::new();
    let session = &project.session;
    let rejected = [
        add_note(session, "  \n ", &NoteOptions::default()),
        add_note(
            session,
            "正文合规而来源不合规",
            &NoteOptions {
                on_duplicate: DuplicatePolicy::Append,
                source: Some("含控制字符\u{1b}"),
                ..NoteOptions::default()
            },
        ),
    ];
    for result in rejected {
        let error = result.expect_err("应被拒");
        assert!(error.is_usage(), "{error}");
    }
    assert!(note_events(session).is_empty(), "被拒的输入不记事件");
    assert_eq!(object_file_count(session), 0, "也不写对象");

    // 之后正常添加仍然只记一条。
    add(session, "合规的笔记");
    assert_eq!(note_events(session).len(), 1);
    assert!(matches!(
        verify_chain(&session.db).expect("校验"),
        ChainVerdict::Intact { .. }
    ));
}

#[test]
fn log_001_failure_classes_are_short_identifiers_and_policy_denials_are_recorded_as_denied() {
    let usage = [
        NoteError::Empty,
        NoteError::TooLarge,
        NoteError::InvalidSource {
            reason: "写死的原因",
        },
    ];
    for error in usage {
        assert!(error.is_usage());
        assert_eq!(error.outcome(), Outcome::Failure);
        assert!(
            error
                .class()
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b == b'_'),
            "{}",
            error.class()
        );
    }
    // 内容记录被策略拒绝时，失败事件记为 denied，类别沿用。
    let denied = NoteError::Ingest(IngestError::Denied {
        error_class: "own_data",
    });
    assert!(!denied.is_usage());
    assert_eq!(denied.outcome(), Outcome::Denied);
    assert_eq!(denied.class(), "own_data");
    let integrity = NoteError::Integrity {
        reason: "写死的原因",
    };
    assert_eq!(integrity.outcome(), Outcome::Failure);
    assert_eq!(integrity.class(), "integrity");
}
