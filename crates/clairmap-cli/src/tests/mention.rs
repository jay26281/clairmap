use super::*;

#[test]
fn sec_012_mention_show_without_related_mentions_has_no_empty_list_message() {
    let data = serde_json::json!({
        "projection": "mention_display_v1",
        "mention": {
            "id": "men_00000000000000000000000000000001",
            "document_id": "doc_00000000000000000000000000000001",
            "type": "credential",
            "raw": "******",
            "normalized": "******",
            "confidence": 0.8,
            "flags": [],
            "retired": false
        },
        "evidence": [], "candidates": [], "children": [], "retired": false, "masked": true
    });
    let shown = render::text("mention.show", &data);
    assert!(shown.starts_with("提及 "));
    assert!(!shown.contains("没有符合条件的提及。"));
}
