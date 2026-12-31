mod common;

use common::Sandbox;

#[test]
fn acc_413_reparse_changed_preview_and_status_use_the_cli_registry() {
    let sandbox = Sandbox::new("reparse-changed");
    sandbox.init();
    let preview = sandbox.json_data(&[
        "doc",
        "reparse-changed",
        "--preview",
        "--offset",
        "1",
        "--limit",
        "2",
    ]);
    assert_eq!(preview["summary"]["without_registered"]["documents"], 0);
    assert_eq!(preview["summary"]["with_registered"]["documents"], 0);
    assert_eq!(preview["offset"], 1);
    assert_eq!(preview["limit"], 2);
    assert_eq!(preview["documents"], serde_json::json!([]));
    let status = sandbox.json_data(&["pipeline", "status"]);
    assert!(status.get("reparse_changed").is_none());
}
