//! 审计链：触发器、哈希、校验与篡改定位（LOG-001、LOG-002，ADR-0028 第 6、7 条）。

use clairmap_contracts::audit::{AuditAction, AuditEvent, Via};
use serde_json::{Value, json};

use super::*;
use crate::infra::db::{AuditDetail, Db, OpSpec, SqlError, SqlErrorKind, WriteError};
use crate::modules::audit::checkpoint::checkpoint_detail;
use crate::modules::audit::{
    BreakReason, ChainBreak, ChainVerdict, GENESIS_HASH, event_hash, verify_chain,
};

fn add_events(db: &Db, count: usize) {
    add_events_from(db, 0, count);
}

fn add_events_from(db: &Db, start: usize, count: usize) {
    for i in start..start + count {
        db.write(
            OpSpec::new(AuditAction::NoteAdd, Via::Cli).target(format!("note-{i}")),
            |tx| {
                tx.set_detail(AuditDetail::new().count("n", i as u64));
                Ok::<(), SqlError>(())
            },
        )
        .expect("写入");
    }
}

fn verdict(db: &Db) -> ChainVerdict {
    verify_chain(db).expect("校验")
}

fn broken_at(db: &Db) -> ChainBreak {
    match verdict(db) {
        ChainVerdict::Broken(found) => found,
        other => panic!("应发现断点：{other:?}"),
    }
}

/// 经写入口执行一条会被触发器拒绝的 SQL，返回约束错误的说明。
pub(super) fn rejected_by_trigger(db: &Db, sql: &str) -> String {
    let result = db.write(OpSpec::new(AuditAction::ConfigChange, Via::Cli), |tx| {
        tx.execute(sql, &[])?;
        Ok::<(), SqlError>(())
    });
    let Err(WriteError::Op(err)) = result else {
        panic!("{sql} 应被拒绝：{result:?}");
    };
    assert_eq!(err.kind(), SqlErrorKind::Constraint, "{sql}");
    err.message().unwrap_or_default().to_string()
}

#[test]
fn log_002_first_event_chains_from_the_all_zero_hash() {
    let env = Env::new();
    let db = env.open_project();
    let (prev, hash) = db
        .read(|q| {
            q.query_row(
                "SELECT prev_hash, hash FROM aud_event WHERE seq = 1",
                &[],
                |row| Ok((row.get_text(0)?, row.get_text(1)?)),
            )
        })
        .expect("第一条事件");
    assert_eq!(prev, GENESIS_HASH);
    assert_eq!(prev, "0".repeat(64));
    assert_ne!(hash, prev);
}

#[test]
fn log_002_chain_verifies_after_many_writes_and_head_matches() {
    let env = Env::new();
    let db = env.open_project();
    add_events(&db, 25);
    let all = events(&db);
    assert_eq!(
        all.iter().map(|e| e.seq).collect::<Vec<_>>(),
        (1..=i64::try_from(all.len()).unwrap()).collect::<Vec<_>>(),
        "序号从 1 起连续"
    );
    match verdict(&db) {
        ChainVerdict::Intact { events, head_hash } => {
            assert_eq!(events as usize, all.len());
            let head = db
                .read(|q| q.query_text("SELECT last_hash FROM aud_head WHERE name = 'main'", &[]))
                .unwrap();
            assert_eq!(head, head_hash);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn log_002_stored_hash_equals_the_hash_of_the_contract_event() {
    // 存储的列重建出的事件，与契约 AuditEvent 的序列化（去掉 hash）一致，哈希可以独立重算。
    let env = Env::new();
    let db = env.open_project();
    add_events(&db, 3);
    let rows = db
        .read(|q| {
            q.query_all(
                "SELECT seq, id, schema_version, time, client_id, project_id, via, action, outcome, target, detail, prev_hash, hash \
                 FROM aud_event ORDER BY seq",
                &[],
                |row| {
                    let detail = row
                        .get_opt_text(10)?
                        .map(|text| serde_json::from_str::<Value>(&text).unwrap())
                        .unwrap_or(Value::Null);
                    Ok(json!({
                        "schema_version": row.get_i64(2)?,
                        "id": row.get_text(1)?,
                        "seq": row.get_i64(0)?,
                        "time": row.get_text(3)?,
                        "client_id": row.get_text(4)?,
                        "project_id": row.get_opt_text(5)?,
                        "via": row.get_text(6)?,
                        "action": row.get_text(7)?,
                        "outcome": row.get_text(8)?,
                        "target": row.get_opt_text(9)?,
                        "detail": detail,
                        "prev_hash": row.get_text(11)?,
                        "hash": row.get_text(12)?,
                    }))
                },
            )
        })
        .expect("读事件");
    assert!(!rows.is_empty());
    for mut row in rows {
        // 空值字段在契约里是省略的，不是 null
        let object = row.as_object_mut().unwrap();
        for key in ["project_id", "target", "detail"] {
            if object[key].is_null() {
                object.remove(key);
            }
        }
        let event: AuditEvent = serde_json::from_value(row).expect("符合 log.audit-event 契约");
        let mut body = serde_json::to_value(&event).unwrap();
        body.as_object_mut().unwrap().remove("hash");
        assert_eq!(
            event_hash(&event.prev_hash, &body).unwrap(),
            event.hash,
            "seq {}",
            event.seq
        );
    }
}

#[test]
fn log_002_triggers_reject_update_delete_gaps_and_wrong_prev_hash() {
    let env = Env::new();
    let db = env.open_project();
    add_events(&db, 2);

    assert!(
        rejected_by_trigger(&db, "UPDATE aud_event SET target = 'x' WHERE seq = 1")
            .contains("append-only")
    );
    assert!(
        rejected_by_trigger(&db, "DELETE FROM aud_event WHERE seq = 1").contains("append-only")
    );
    assert!(rejected_by_trigger(&db, "DELETE FROM aud_event").contains("append-only"));

    let insert = |seq: &str, prev: &str| -> String {
        format!(
            "INSERT INTO aud_event (seq, id, schema_version, time, client_id, via, action, outcome, prev_hash, hash)              VALUES ({seq}, 'forged-{seq}', 1, '2026-11-29T00:00:00.000Z', 'c', 'cli', 'export', 'success', '{prev}', '{}')",
            "a".repeat(64)
        )
    };
    // 每次被拒绝的尝试都会留下一条 failure 事件，链头随之前进，所以每次重新读取链头
    let head = |db: &Db| {
        db.read(|q| {
            q.query_row("SELECT last_seq, last_hash FROM aud_head", &[], |row| {
                Ok((row.get_i64(0)?, row.get_text(1)?))
            })
        })
        .unwrap()
    };
    let (last, hash) = head(&db);
    let jumped = rejected_by_trigger(&db, &insert(&(last + 5).to_string(), &hash));
    assert!(jumped.contains("seq must be last_seq + 1"), "{jumped}");
    let (last, hash) = head(&db);
    let repeat = rejected_by_trigger(&db, &insert(&last.to_string(), &hash));
    assert!(repeat.contains("seq must be last_seq + 1"), "{repeat}");
    let (last, _) = head(&db);
    let wrong_prev = rejected_by_trigger(&db, &insert(&(last + 1).to_string(), &"b".repeat(64)));
    assert!(
        wrong_prev.contains("prev_hash must equal last_hash"),
        "{wrong_prev}"
    );

    // 全部被拒绝的尝试都回滚了，链仍然完整（每次被拒绝各留下一条 failure 事件）
    assert!(matches!(verdict(&db), ChainVerdict::Intact { .. }));
    assert_eq!(events_of(&db, "config_change").len(), 6);
}

#[test]
fn log_002_head_row_cannot_be_deleted_or_jumped() {
    let env = Env::new();
    let db = env.open_project();
    assert!(rejected_by_trigger(&db, "DELETE FROM aud_head").contains("cannot be deleted"));
    assert!(
        rejected_by_trigger(
            &db,
            "UPDATE aud_head SET last_seq = 999 WHERE name = 'main'"
        )
        .contains("advance by one")
    );
    assert!(
        rejected_by_trigger(
            &db,
            "UPDATE aud_head SET last_hash = 'x' WHERE name = 'main'"
        )
        .contains("advance by one")
    );
    assert!(matches!(verdict(&db), ChainVerdict::Intact { .. }));
}

#[test]
fn log_002_tampered_content_is_located_at_the_first_broken_event() {
    let env = Env::new();
    let db = env.open_project();
    add_events(&db, 6);
    let victim = 5;

    // 模拟绕过触发器的攻击者：先删触发器，再改行
    db.tamper_for_tests("DROP TRIGGER aud_event_no_update")
        .unwrap();
    db.tamper_for_tests(&format!(
        "UPDATE aud_event SET detail = '{{\"n\":999}}' WHERE seq = {victim}"
    ))
    .unwrap();
    assert_eq!(
        broken_at(&db),
        ChainBreak {
            seq: victim,
            reason: BreakReason::HashMismatch
        }
    );

    // 再改更早的一条：第一处断点前移到它
    db.tamper_for_tests("UPDATE aud_event SET client_id = 'evil' WHERE seq = 2")
        .unwrap();
    assert_eq!(broken_at(&db).seq, 2);
}

#[test]
fn log_002_each_kind_of_tampering_reports_the_first_break() {
    let cases: [(&str, &str, i64, BreakReason); 7] = [
        (
            "DROP TRIGGER aud_event_no_update",
            "UPDATE aud_event SET target = 'x' WHERE seq = 3",
            3,
            BreakReason::HashMismatch,
        ),
        (
            "DROP TRIGGER aud_event_no_update",
            "UPDATE aud_event SET outcome = 'denied' WHERE seq = 4",
            4,
            BreakReason::HashMismatch,
        ),
        (
            "DROP TRIGGER aud_event_no_update",
            "UPDATE aud_event SET prev_hash = '1111111111111111111111111111111111111111111111111111111111111111' WHERE seq = 5",
            5,
            BreakReason::PrevHashMismatch,
        ),
        (
            "DROP TRIGGER aud_event_no_update",
            "UPDATE aud_event SET detail = 'not json' WHERE seq = 6",
            6,
            BreakReason::MalformedRow,
        ),
        (
            "DROP TRIGGER aud_event_no_update",
            "UPDATE aud_event SET detail = '{\"x\":1.5}' WHERE seq = 7",
            7,
            BreakReason::MalformedRow,
        ),
        (
            "DROP TRIGGER aud_event_no_delete",
            "DELETE FROM aud_event WHERE seq = 3",
            3,
            BreakReason::SeqGap,
        ),
        (
            "DROP TRIGGER aud_event_no_delete",
            "DELETE FROM aud_event WHERE seq = 1",
            1,
            BreakReason::SeqGap,
        ),
    ];
    for (drop_trigger, tamper, seq, reason) in cases {
        let env = Env::new();
        let db = env.open_project();
        add_events(&db, 8);
        db.tamper_for_tests(drop_trigger).unwrap();
        db.tamper_for_tests(tamper).unwrap();
        assert_eq!(
            broken_at(&db),
            ChainBreak {
                seq: seq as u64,
                reason
            },
            "{tamper}"
        );
    }
}

#[test]
fn log_002_truncating_the_tail_is_detected_through_the_head() {
    let env = Env::new();
    let db = env.open_project();
    add_events(&db, 4);
    let total = events(&db).len() as u64;
    db.tamper_for_tests("DROP TRIGGER aud_event_no_delete")
        .unwrap();
    db.tamper_for_tests(&format!("DELETE FROM aud_event WHERE seq = {total}"))
        .unwrap();
    assert_eq!(
        broken_at(&db),
        ChainBreak {
            seq: total,
            reason: BreakReason::HeadMismatch
        },
        "报告第一个缺失的序号"
    );
}

#[test]
fn log_002_inserting_a_forged_event_in_the_middle_is_detected() {
    let env = Env::new();
    let db = env.open_project();
    add_events(&db, 4);
    // 攻击者删掉第 3 条，再塞进一条伪造的、序号相同但哈希不对的事件
    db.tamper_for_tests("DROP TRIGGER aud_event_no_delete")
        .unwrap();
    db.tamper_for_tests("DROP TRIGGER aud_event_chain").unwrap();
    db.tamper_for_tests("DROP TRIGGER aud_event_head").unwrap();
    db.tamper_for_tests("DELETE FROM aud_event WHERE seq = 3")
        .unwrap();
    db.tamper_for_tests(&format!(
        "INSERT INTO aud_event (seq, id, schema_version, time, client_id, via, action, outcome, prev_hash, hash) \
         VALUES (3, 'forged', 1, '2026-11-29T00:00:00.000Z', 'c', 'cli', 'export', 'success', (SELECT hash FROM aud_event WHERE seq = 2), '{}')",
        "a".repeat(64)
    ))
    .unwrap();
    assert_eq!(
        broken_at(&db),
        ChainBreak {
            seq: 3,
            reason: BreakReason::HashMismatch
        }
    );
}

#[test]
fn log_002_a_key_holder_can_rewrite_the_whole_chain_which_the_hashes_alone_cannot_detect() {
    // 文档中的防护边界（log-events.md 第 4 节）：持有密钥者整体重写并重算全部哈希、同时改链头，
    // 单靠哈希链发现不了；检查点签名与导出副本用来缩小这个窗口。本测试把边界钉在测试里，免得被误解。
    let env = Env::new();
    let db = env.open_project();
    add_events(&db, 4);
    let rows = db
        .read(|q| {
            q.query_all(
                "SELECT seq, id, schema_version, time, client_id, project_id, via, action, outcome, target, detail \
                 FROM aud_event ORDER BY seq",
                &[],
                |row| {
                    Ok((
                        row.get_i64(0)?,
                        crate::modules::audit::event::EventFields {
                            schema_version: 1,
                            id: row.get_text(1)?,
                            seq: row.get_i64(0)? as u64,
                            time: row.get_text(3)?,
                            client_id: row.get_text(4)?,
                            project_id: row.get_opt_text(5)?,
                            via: row.get_text(6)?,
                            action: row.get_text(7)?,
                            outcome: row.get_text(8)?,
                            target: row.get_opt_text(9)?,
                            detail: row
                                .get_opt_text(10)?
                                .map(|text| serde_json::from_str(&text).unwrap()),
                            prev_hash: String::new(),
                        },
                    ))
                },
            )
        })
        .unwrap();

    for trigger in [
        "aud_event_no_update",
        "aud_event_chain",
        "aud_event_head",
        "aud_head_step_only",
    ] {
        db.tamper_for_tests(&format!("DROP TRIGGER {trigger}"))
            .unwrap();
    }
    let mut prev = GENESIS_HASH.to_string();
    for (seq, mut fields) in rows {
        if seq == 2 {
            fields.target = Some("rewritten".to_string());
        }
        fields.prev_hash = prev.clone();
        let hash = fields.hash().unwrap();
        let target = fields
            .target
            .as_deref()
            .map_or("NULL".to_string(), |t| format!("'{t}'"));
        db.tamper_for_tests(&format!(
            "UPDATE aud_event SET target = {target}, prev_hash = '{prev}', hash = '{hash}' WHERE seq = {seq}"
        ))
        .unwrap();
        prev = hash;
    }
    db.tamper_for_tests(&format!("UPDATE aud_head SET last_hash = '{prev}'"))
        .unwrap();
    assert!(
        matches!(verdict(&db), ChainVerdict::Intact { .. }),
        "整体重写后链是自洽的——这正是需要检查点签名的原因"
    );
}

#[test]
fn log_002_checkpoint_events_are_ordinary_events_tracked_by_the_head() {
    let env = Env::new();
    let db = env.open_project();
    add_events(&db, 3);
    let upto = events(&db).len() as u64;
    let hash_at_upto = db
        .read(|q| q.query_text("SELECT last_hash FROM aud_head", &[]))
        .unwrap();
    // 签名消息：域前缀 + 作用域 + 序号 + 哈希
    let message =
        crate::modules::audit::checkpoint::checkpoint_message(&db.scope(), upto, &hash_at_upto);
    assert!(message.starts_with(b"clairmap/v1/audit-checkpoint\0project:"));

    db.write(
        OpSpec::new(AuditAction::Checkpoint, Via::Cli).detail(checkpoint_detail(
            upto,
            &"0123456789abcdef".repeat(4),
            "c2lnbmF0dXJlLXBsYWNlaG9sZGVy",
        )),
        |_tx| Ok::<(), SqlError>(()),
    )
    .expect("检查点事件");
    let checkpoint = events_of(&db, "checkpoint");
    assert_eq!(checkpoint.len(), 1);
    let detail = checkpoint[0].detail.as_ref().unwrap();
    assert_eq!(detail["upto_seq"], upto);
    assert_eq!(detail["key_id"], "0123456789abcdef".repeat(4));
    assert_eq!(detail.as_object().unwrap().len(), 3);
    let recorded = db
        .read(|q| q.query_i64("SELECT last_checkpoint_seq FROM aud_head", &[]))
        .unwrap();
    assert_eq!(recorded, checkpoint[0].seq, "链头记录最后一个检查点");
    assert!(matches!(verdict(&db), ChainVerdict::Intact { .. }));

    // 篡改链头里的检查点序号会被发现
    db.tamper_for_tests("DROP TRIGGER aud_head_step_only")
        .unwrap();
    db.tamper_for_tests("UPDATE aud_head SET last_checkpoint_seq = 1")
        .unwrap();
    assert_eq!(broken_at(&db).reason, BreakReason::CheckpointMismatch);
}

#[test]
fn log_002_global_and_project_databases_keep_separate_chains() {
    let env = Env::new();
    let global = env.open_global();
    let project = env.open_project();
    add_events(&project, 3);
    global
        .write(OpSpec::new(AuditAction::ConfigChange, Via::Cli), |_tx| {
            Ok::<(), SqlError>(())
        })
        .unwrap();

    let g = events(&global);
    let p = events(&project);
    assert_eq!(g[0].seq, 1);
    assert_eq!(p[0].seq, 1, "每条链各自从 1 开始");
    assert!(
        g.iter().all(|e| e.project_id.is_none()),
        "全局事件没有项目 ID"
    );
    assert!(
        p.iter().all(|e| e.project_id.as_deref() == Some(PROJECT)),
        "项目事件都带项目 ID"
    );
    assert_ne!(global.scope(), project.scope());
    assert_eq!(global.scope(), "global");
    assert_eq!(project.scope(), format!("project:{PROJECT}"));
    assert!(matches!(verdict(&global), ChainVerdict::Intact { .. }));
    assert!(matches!(verdict(&project), ChainVerdict::Intact { .. }));
    // 篡改一条链不影响另一条
    project
        .tamper_for_tests("DROP TRIGGER aud_event_no_update")
        .unwrap();
    project
        .tamper_for_tests("UPDATE aud_event SET target = 'x' WHERE seq = 2")
        .unwrap();
    assert!(matches!(verdict(&project), ChainVerdict::Broken(_)));
    assert!(matches!(verdict(&global), ChainVerdict::Intact { .. }));
}

#[test]
fn log_002_chain_survives_reopening_and_continues_from_the_head() {
    let env = Env::new();
    {
        let db = env.open_project();
        add_events(&db, 2);
    }
    let db = env.open_project();
    let before = events(&db).len();
    add_events_from(&db, 100, 1);
    let all = events(&db);
    assert_eq!(all.len(), before + 1);
    assert_eq!(all.last().unwrap().seq as usize, all.len());
    assert!(matches!(verdict(&db), ChainVerdict::Intact { .. }));
}
