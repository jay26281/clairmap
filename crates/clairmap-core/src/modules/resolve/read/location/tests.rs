use super::*;
use crate::modules::{graph, ingest::test_support::TestProject};

#[test]
fn prv_003_location_support_group_reuses_checks_and_replays_budget() {
    let project = TestProject::new();
    project
        .runtime
        .global
        .read(|global| {
            Ok(project.session.db.read(|view| {
                Ok(graph::with_snapshot(view, global, |snap| {
                    let kind = LocationGroupKind::Entity;
                    let mut used = 0;
                    let mut charge = |cost| {
                        used += cost;
                        Ok(())
                    };
                    let first = snap.location_group(kind, "test-group", &mut charge, |charge| {
                        charge(512)?;
                        charge(128)?;
                        Ok(LocationGroup::default())
                    })?;
                    let again = snap.location_group(kind, "test-group", &mut charge, |_| {
                        panic!("同一快照不应重读支持组");
                    })?;
                    assert!(Rc::ptr_eq(&first, &again));
                    assert_eq!(used, 2 * (512 + 128));
                    let over = snap.location_group(
                        kind,
                        "test-group",
                        &mut |cost| {
                            assert_eq!(cost, 512 + 128);
                            Err(ReadError::Budget)
                        },
                        |_| panic!("缓存命中仍须扣原预算"),
                    );
                    assert!(matches!(over, Err(ReadError::Budget)));
                    Ok(())
                }))
            }))
        })
        .unwrap()
        .unwrap()
        .unwrap();
}
