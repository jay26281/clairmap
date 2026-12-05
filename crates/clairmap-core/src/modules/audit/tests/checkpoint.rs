//! 检查点签名与带签名的校验（LOG-002；ADR-0033 第 4 节，log-events.md 第 4.5、4.6 节）。
//!
//! 篡改分两种：只改库、不重算哈希（任何人都能做，哈希链就能发现）；持有密钥者改完之后**整体重算哈希、修好链头**
//! （[`rewrite`]），哈希链发现不了，被检查点覆盖的部分由签名发现，检查点之后的部分是已知的边界（第 4.7 节）。

use base64::prelude::{BASE64_STANDARD, Engine as _};
use clairmap_contracts::audit::{AuditAction, Via};
use serde_json::{Value, json};

use super::*;
use crate::infra::crypto::keystore::{ClientIdentity, verify_signature};
use crate::infra::db::{AuditDetail, Db, OpError, OpSpec, Param, SqlError};
use crate::modules::audit::checkpoint::{
    CheckpointSigner, checkpoint_message, set_interval_for_tests,
};
use crate::modules::audit::event::{EventFields, GENESIS_HASH};
use crate::modules::audit::{
    BreakReason, ChainBreak, DeviceKey, SignedVerdict, checkpoint_if_due, verify_signed,
    write_checkpoint,
};

/// 本机设备（固定种子，测试之间可复现）。
fn device() -> ClientIdentity {
    ClientIdentity::from_seeds_for_tests(CLIENT, &[0x11; 32], &[0x12; 32])
}

/// 另一台设备。
fn stranger() -> ClientIdentity {
    ClientIdentity::from_seeds_for_tests(
        "0190aaaa-0000-7000-8000-0000000000c2",
        &[0x21; 32],
        &[0x22; 32],
    )
}

fn add_events(db: &Db, count: usize) {
    for i in 0..count {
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

/// 以 `identity` 为本机设备校验 `db` 的链。
fn signed(db: &Db, identity: &ClientIdentity) -> SignedVerdict {
    let public = identity.signing_public_key();
    let device = DeviceKey {
        key_id: identity.fingerprint(),
        public_key: &public,
    };
    let scope = db.scope();
    db.read(|view| verify_signed(view, &scope, &device))
        .expect("校验")
}

fn first_break(db: &Db) -> Option<ChainBreak> {
    signed(db, &device()).first_break
}

fn broken_at(db: &Db, seq: u64, reason: BreakReason) {
    assert_eq!(first_break(db), Some(ChainBreak { seq, reason }));
}

/// 全部事件，按序号。
fn read_fields(db: &Db) -> Vec<EventFields> {
    db.read(|q| {
        q.query_all(
            "SELECT seq, id, schema_version, time, client_id, project_id, via, action, outcome, target, detail, prev_hash \
             FROM aud_event ORDER BY seq",
            &[],
            |row| {
                Ok(EventFields {
                    schema_version: row.get_i64(2)? as u32,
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
                        .map(|text| serde_json::from_str(&text).expect("detail 是 JSON")),
                    prev_hash: row.get_text(11)?,
                })
            },
        )
    })
    .expect("读事件")
}

fn sql_text(value: Option<&str>) -> String {
    value.map_or_else(
        || "NULL".to_string(),
        |text| format!("'{}'", text.replace('\'', "''")),
    )
}

/// 持有密钥者的整体重写：`edit` 改动事件（可增删），随后按新顺序重新编号、重算全部哈希、修好链头。
/// 结果是一条哈希链自洽的链：只有检查点签名能发现被覆盖部分的改动。
fn rewrite(db: &Db, edit: impl FnOnce(&mut Vec<EventFields>)) {
    let mut fields = read_fields(db);
    edit(&mut fields);
    for trigger in [
        "aud_event_no_delete",
        "aud_event_chain",
        "aud_event_head",
        "aud_event_unique_id",
        "aud_head_step_only",
    ] {
        db.tamper_for_tests(&format!("DROP TRIGGER IF EXISTS {trigger}"))
            .expect("删触发器");
    }
    db.tamper_for_tests("DELETE FROM aud_event").expect("清空");
    let mut previous = GENESIS_HASH.to_string();
    let mut last_checkpoint = 0;
    let total = fields.len();
    for (index, event) in fields.iter_mut().enumerate() {
        event.seq = index as u64 + 1;
        event.prev_hash = previous.clone();
        let hash = event.hash().expect("哈希");
        let detail = event.detail_text().expect("detail");
        db.tamper_for_tests(&format!(
            "INSERT INTO aud_event (seq, id, schema_version, time, client_id, project_id, via, action, outcome, target, detail, prev_hash, hash) \
             VALUES ({}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, '{}', '{hash}')",
            event.seq,
            sql_text(Some(&event.id)),
            event.schema_version,
            sql_text(Some(&event.time)),
            sql_text(Some(&event.client_id)),
            sql_text(event.project_id.as_deref()),
            sql_text(Some(&event.via)),
            sql_text(Some(&event.action)),
            sql_text(Some(&event.outcome)),
            sql_text(event.target.as_deref()),
            sql_text(detail.as_deref()),
            event.prev_hash,
        ))
        .expect("插入");
        if event.action == "checkpoint" {
            last_checkpoint = event.seq;
        }
        previous = hash;
    }
    db.tamper_for_tests(&format!(
        "UPDATE aud_head SET last_seq = {total}, last_hash = '{previous}', last_checkpoint_seq = {last_checkpoint}"
    ))
    .expect("改链头");
}

/// 项目链：4 条事件、一个检查点、再 3 条事件。返回库与检查点的序号。
fn chain_with_checkpoint(env: &Env) -> (Db, u64) {
    let db = env.open_project();
    add_events(&db, 4);
    let upto = write_checkpoint(&db, &device(), Via::Cli).expect("写检查点");
    add_events(&db, 3);
    (db, upto + 1)
}

/// 检查点事件的 detail 对象。
fn checkpoint_detail_of(
    fields: &mut [EventFields],
    seq: u64,
) -> &mut serde_json::Map<String, Value> {
    fields
        .iter_mut()
        .find(|event| event.seq == seq)
        .and_then(|event| event.detail.as_mut())
        .and_then(Value::as_object_mut)
        .expect("检查点的 detail")
}

#[test]
fn log_002_a_checkpoint_covers_everything_before_it_and_its_signature_verifies_independently() {
    let env = Env::new();
    let db = env.open_project();
    add_events(&db, 5);
    let identity = device();
    let upto = write_checkpoint(&db, &identity, Via::Cli).expect("写检查点");

    let all = events(&db);
    let checkpoint = all.last().expect("有事件");
    assert_eq!(checkpoint.action, "checkpoint");
    assert_eq!(checkpoint.outcome, "success");
    assert_eq!(
        checkpoint.seq as u64,
        upto + 1,
        "upto_seq 恒等于自己的序号减一"
    );
    assert_eq!(checkpoint.target, None);
    let detail = checkpoint.detail.as_ref().expect("有 detail");
    let object = detail.as_object().expect("对象");
    let mut keys: Vec<&str> = object.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["key_id", "signature", "upto_seq"]);
    assert_eq!(detail["upto_seq"], upto);
    let key_id = detail["key_id"].as_str().expect("文本");
    assert_eq!(key_id, identity.fingerprint());
    assert_eq!(key_id.len(), 64, "完整指纹，不是 16 位的密钥 ID");

    // 独立核对签名：直接取 upto_seq 处事件的哈希，按规范拼消息
    let hash_at_upto = db
        .read(|q| {
            q.query_text(
                "SELECT hash FROM aud_event WHERE seq = ?1",
                &[Param::from(upto as i64)],
            )
        })
        .expect("读哈希");
    let message = checkpoint_message(&db.scope(), upto, &hash_at_upto);
    assert!(message.starts_with(b"clairmap/v1/audit-checkpoint\0project:"));
    let signature: [u8; 64] = BASE64_STANDARD
        .decode(detail["signature"].as_str().expect("文本"))
        .expect("base64")
        .try_into()
        .expect("64 字节");
    assert!(verify_signature(
        &identity.signing_public_key(),
        &message,
        &signature
    ));

    let verdict = signed(&db, &identity);
    assert_eq!(verdict.first_break, None);
    assert_eq!(verdict.events, all.len() as u64);
    assert_eq!(verdict.checkpoints, 1);
    assert_eq!(verdict.events_after_checkpoint, 0);
    add_events(&db, 2);
    let verdict = signed(&db, &identity);
    assert_eq!(verdict.first_break, None);
    assert_eq!(verdict.events_after_checkpoint, 2);
}

#[test]
fn log_002_checkpoint_if_due_writes_exactly_when_the_interval_is_reached() {
    let _interval = set_interval_for_tests(4);
    let env = Env::new();
    let db = env.open_global();
    let identity = device();
    write_checkpoint(&db, &identity, Via::Cli).expect("先写一个，计数从 0 起");
    for _ in 0..3 {
        add_events(&db, 1);
        assert_eq!(
            checkpoint_if_due(&db, &identity, Via::Cli).expect("检查"),
            None,
            "不足 4 条不写"
        );
    }
    add_events(&db, 1);
    let before = events(&db).len() as u64;
    assert_eq!(
        checkpoint_if_due(&db, &identity, Via::Cli).expect("检查"),
        Some(before),
        "满 4 条就补一个，覆盖到此前最后一条"
    );
    assert_eq!(
        checkpoint_if_due(&db, &identity, Via::Cli).expect("检查"),
        None,
        "刚写过就不再写"
    );
    assert_eq!(events_of(&db, "checkpoint").len(), 2);
    assert_eq!(signed(&db, &identity).first_break, None);
}

#[derive(Debug)]
struct Refused;

impl OpError for Refused {
    fn error_class(&self) -> &'static str {
        "refused"
    }
}

#[test]
fn log_002_a_failed_checkpoint_attempt_is_neither_a_checkpoint_nor_a_break() {
    let env = Env::new();
    let db = env.open_project();
    add_events(&db, 3);
    // 写入口记下的失败尝试：动作是 checkpoint，结果是 failure，detail 只有 error_class
    let refused = db.write(OpSpec::new(AuditAction::Checkpoint, Via::Cli), |_tx| {
        Err::<(), _>(Refused)
    });
    assert!(refused.is_err());
    let attempts = events_of(&db, "checkpoint");
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].outcome, "failure");

    let verdict = signed(&db, &device());
    assert_eq!(verdict.first_break, None, "失败的尝试不是断点");
    assert_eq!(verdict.checkpoints, 0, "也不算检查点");
    assert_eq!(verdict.events_after_checkpoint, verdict.events);

    // 补检查点的计数也不把它当检查点：按全部事件数算
    let _interval = set_interval_for_tests(verdict.events);
    assert!(
        checkpoint_if_due(&db, &device(), Via::Cli)
            .expect("检查")
            .is_some()
    );
}

/// 只认完整指纹：签名者给出的 key_id 不是 64 位小写十六进制时什么也不写。
struct ShortKeyId(ClientIdentity);

impl CheckpointSigner for ShortKeyId {
    fn key_id(&self) -> &str {
        &self.0.fingerprint()[..16]
    }

    fn sign_checkpoint(&self, scope: &str, upto_seq: u64, hash_at_upto: &str) -> [u8; 64] {
        self.0.sign_checkpoint(scope, upto_seq, hash_at_upto)
    }
}

#[test]
fn log_002_write_checkpoint_refuses_a_key_id_that_is_not_the_full_fingerprint() {
    let env = Env::new();
    let db = env.open_project();
    let before = events(&db).len();
    assert!(write_checkpoint(&db, &ShortKeyId(device()), Via::Cli).is_err());
    assert_eq!(events(&db).len(), before, "什么也没写");
}

#[test]
fn log_002_tampering_without_rehashing_is_found_by_the_hash_chain_first() {
    let env = Env::new();
    let (db, checkpoint) = chain_with_checkpoint(&env);
    let covered = checkpoint - 2;
    db.tamper_for_tests("DROP TRIGGER aud_event_no_update")
        .unwrap();
    db.tamper_for_tests(&format!(
        "UPDATE aud_event SET target = 'forged' WHERE seq = {covered}"
    ))
    .unwrap();
    broken_at(&db, covered, BreakReason::HashMismatch);

    // 改检查点自己的 detail（不重算）同样先被哈希链发现
    let env = Env::new();
    let (db, checkpoint) = chain_with_checkpoint(&env);
    db.tamper_for_tests("DROP TRIGGER aud_event_no_update")
        .unwrap();
    db.tamper_for_tests(&format!(
        "UPDATE aud_event SET detail = replace(detail, '\"upto_seq\":', '\"upto_seq\":1') WHERE seq = {checkpoint}"
    ))
    .unwrap();
    broken_at(&db, checkpoint, BreakReason::HashMismatch);
}

#[test]
fn log_002_a_key_holder_rewriting_a_covered_event_is_caught_by_the_signature() {
    let env = Env::new();
    let (db, checkpoint) = chain_with_checkpoint(&env);
    let covered = checkpoint - 2;
    rewrite(&db, |events| {
        events[covered as usize - 1].target = Some("rewritten".to_string());
    });
    broken_at(&db, checkpoint, BreakReason::CheckpointBadSignature);
}

#[test]
fn log_002_rewriting_after_the_last_checkpoint_is_the_documented_boundary() {
    // log-events.md 第 4.7 节：最后一个检查点之后的部分只受哈希链保护，持密钥者可以整体重写；
    // 结果里的“最后一个检查点之后的事件数”就是在提示这个窗口。
    let env = Env::new();
    let (db, checkpoint) = chain_with_checkpoint(&env);
    rewrite(&db, |events| {
        let last = events.len() - 1;
        events[last].target = Some("rewritten".to_string());
    });
    let verdict = signed(&db, &device());
    assert_eq!(verdict.first_break, None);
    assert_eq!(verdict.events_after_checkpoint, verdict.events - checkpoint);
    assert_eq!(verdict.events_after_checkpoint, 3);

    // 连同检查点一起删掉，同样发现不了：链上只是没有检查点了
    rewrite(&db, |events| {
        events.retain(|event| event.action != "checkpoint")
    });
    let verdict = signed(&db, &device());
    assert_eq!(verdict.first_break, None);
    assert_eq!(verdict.checkpoints, 0);
}

#[test]
fn log_002_each_kind_of_checkpoint_tampering_is_reported_with_its_own_reason() {
    type Edit = Box<dyn Fn(&mut Vec<EventFields>, u64)>;
    let other_signature = BASE64_STANDARD.encode(device().sign(b"another message"));
    let stranger_key = stranger().fingerprint().to_string();
    let cases: Vec<(&str, Edit, BreakReason)> = vec![
        (
            "upto_seq 改小",
            Box::new(|events, seq| {
                let detail = checkpoint_detail_of(events, seq);
                let upto = detail["upto_seq"].as_u64().unwrap();
                detail.insert("upto_seq".into(), json!(upto - 1));
            }),
            BreakReason::CheckpointRange,
        ),
        (
            "key_id 换成另一台设备的指纹",
            Box::new(move |events, seq| {
                checkpoint_detail_of(events, seq).insert("key_id".into(), json!(stranger_key));
            }),
            BreakReason::CheckpointForeignKey,
        ),
        (
            "换一个格式合法的签名",
            Box::new(move |events, seq| {
                checkpoint_detail_of(events, seq)
                    .insert("signature".into(), json!(other_signature));
            }),
            BreakReason::CheckpointBadSignature,
        ),
        (
            "签名翻转一位",
            Box::new(|events, seq| {
                let detail = checkpoint_detail_of(events, seq);
                let mut bytes = BASE64_STANDARD
                    .decode(detail["signature"].as_str().unwrap())
                    .unwrap();
                bytes[0] ^= 1;
                detail.insert("signature".into(), json!(BASE64_STANDARD.encode(bytes)));
            }),
            BreakReason::CheckpointBadSignature,
        ),
        (
            "去掉签名",
            Box::new(|events, seq| {
                checkpoint_detail_of(events, seq).remove("signature");
            }),
            BreakReason::CheckpointMalformed,
        ),
        (
            "签名不是 base64",
            Box::new(|events, seq| {
                checkpoint_detail_of(events, seq).insert("signature".into(), json!("not base64!"));
            }),
            BreakReason::CheckpointMalformed,
        ),
        (
            "签名不是 64 字节",
            Box::new(|events, seq| {
                checkpoint_detail_of(events, seq)
                    .insert("signature".into(), json!(BASE64_STANDARD.encode([7u8; 32])));
            }),
            BreakReason::CheckpointMalformed,
        ),
        (
            "key_id 只有 16 位",
            Box::new(|events, seq| {
                let detail = checkpoint_detail_of(events, seq);
                let short = detail["key_id"].as_str().unwrap()[..16].to_string();
                detail.insert("key_id".into(), json!(short));
            }),
            BreakReason::CheckpointMalformed,
        ),
        (
            "多出一个字段",
            Box::new(|events, seq| {
                checkpoint_detail_of(events, seq).insert("extra".into(), json!(1));
            }),
            BreakReason::CheckpointMalformed,
        ),
        (
            "upto_seq 写成文本",
            Box::new(|events, seq| {
                checkpoint_detail_of(events, seq).insert("upto_seq".into(), json!("4"));
            }),
            BreakReason::CheckpointMalformed,
        ),
        (
            "删掉覆盖范围内的一条（重新编号）",
            Box::new(|events, _| {
                events.remove(1);
            }),
            BreakReason::CheckpointRange,
        ),
        (
            "删掉覆盖范围内的一条，并把 upto_seq 改成对得上的值",
            Box::new(|events, seq| {
                events.remove(1);
                let detail = checkpoint_detail_of(events, seq);
                detail.insert("upto_seq".into(), json!(seq - 2));
            }),
            BreakReason::CheckpointBadSignature,
        ),
    ];
    for (what, edit, reason) in cases {
        let env = Env::new();
        let (db, checkpoint) = chain_with_checkpoint(&env);
        rewrite(&db, |events| edit(events, checkpoint));
        let expected_seq = if what.starts_with("删掉覆盖范围内") {
            checkpoint - 1
        } else {
            checkpoint
        };
        assert_eq!(
            first_break(&db),
            Some(ChainBreak {
                seq: expected_seq,
                reason
            }),
            "{what}"
        );
    }
}

#[test]
fn log_002_deleting_events_after_the_checkpoint_is_found_through_the_head() {
    let env = Env::new();
    let (db, _) = chain_with_checkpoint(&env);
    let total = events(&db).len() as u64;
    db.tamper_for_tests("DROP TRIGGER aud_event_no_delete")
        .unwrap();
    db.tamper_for_tests(&format!("DELETE FROM aud_event WHERE seq >= {}", total - 1))
        .unwrap();
    broken_at(&db, total - 1, BreakReason::HeadMismatch);
}

#[test]
fn log_002_a_checkpoint_signed_by_another_device_is_a_foreign_key() {
    let env = Env::new();
    let db = env.open_project();
    add_events(&db, 2);
    let upto = write_checkpoint(&db, &stranger(), Via::Cli).expect("另一台设备签的检查点");
    broken_at(&db, upto + 1, BreakReason::CheckpointForeignKey);
    // 以那台设备为本机时它是有效的
    assert_eq!(signed(&db, &stranger()).first_break, None);
}

#[test]
fn log_002_signatures_are_bound_to_the_scope_of_their_chain() {
    let env = Env::new();
    let (db, checkpoint) = chain_with_checkpoint(&env);
    let identity = device();
    let public = identity.signing_public_key();
    let key = DeviceKey {
        key_id: identity.fingerprint(),
        public_key: &public,
    };
    // 同一条链当作全局链来校验：作用域进了签名消息，对不上
    let verdict = db
        .read(|view| verify_signed(view, "global", &key))
        .expect("校验");
    assert_eq!(
        verdict.first_break,
        Some(ChainBreak {
            seq: checkpoint,
            reason: BreakReason::CheckpointBadSignature
        })
    );
}

#[test]
fn log_002_a_chain_break_is_reported_before_a_checkpoint_problem() {
    // 先按哈希链的规则校验整条链，链断了就报链的断点
    let env = Env::new();
    let (db, checkpoint) = chain_with_checkpoint(&env);
    rewrite(&db, |events| {
        checkpoint_detail_of(events, checkpoint).remove("signature");
    });
    let total = events(&db).len() as u64;
    db.tamper_for_tests("DROP TRIGGER aud_event_no_update")
        .unwrap();
    db.tamper_for_tests(&format!(
        "UPDATE aud_event SET target = 'x' WHERE seq = {total}"
    ))
    .unwrap();
    broken_at(&db, total, BreakReason::HashMismatch);
    let verdict = signed(&db, &device());
    assert_eq!(verdict.events, total, "断点之后的行照样计数");
    assert_eq!(verdict.checkpoints, 1);
}
