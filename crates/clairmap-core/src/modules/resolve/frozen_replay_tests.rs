use super::*;

#[test]
fn ers_005_frozen_rules_do_not_tell_deregistered_from_missing() {
    assert!(admits(Some(DocumentVisibility::Current)));
    assert!(admits(Some(DocumentVisibility::History)));
    assert!(!admits(Some(DocumentVisibility::Deleted)));
    assert!(!admits(None));
}
