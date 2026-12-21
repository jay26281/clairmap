use serde_json::json;

#[test]
fn llm_006_397_document_delete_receipt_reports_only_dictionary_counts() {
    let mut data = json!({
        "document_id": "doc_fixture", "versions": 0, "provenances": 1, "deleted": 1,
        "retained": 0, "retained_for_note": 0, "gc_pending": 1,
        "model_dictionary_stopped": 1, "model_dictionary_unknown": 2,
        "untrusted": "秦海澜"
    });
    let text = crate::render::text("doc.delete", &data);
    assert!(text.contains("从这份资料收进模型词表的 1 条词条已停用。"));
    assert!(text.contains("2 条旧词条来源未知，注销资料不会停用它们。要停用整个项目模型词表，请运行 clairmap llm dictionary-revoke 并确认。"));
    assert!(!text.contains("秦海澜"));
    data["model_dictionary_unknown"] = json!(0);
    let text = crate::render::text("doc.delete", &data);
    assert!(!text.contains("注销资料不会停用它们"));
}

#[test]
fn llm_006_397_model_dictionary_text_explains_disabled_term() {
    let text = crate::render::text(
        "llm.dictionary-list",
        &json!({
            "revoked": false,
            "items": [{
                "kind": "person", "text": "秦海澜", "enabled": false, "reason": "来源资料已注销"
            }]
        }),
    );
    assert_eq!(text, "秦海澜  停用（来源资料已注销）\n");
}
