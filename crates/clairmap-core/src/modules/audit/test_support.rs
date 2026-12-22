//! 测试用的审计实现（只在测试构建里存在）。
//!
//! `FlakyAuditor` 照常委托给 [`SqlAuditor`]，但可以在测试中途让追加失败，用来验证“审计写入失败则操作失败”
//! （LOG-003）：业务写入随之回滚、迁移与长操作也随之失败。数据库层的集成测试（`infra/db/tests`）与审计链的测试都用它。
//! 命名不得含 Noop、Null、Disabled、Skip 等词（`cargo xtask arch` 的 R7 检查）：审计没有空实现。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use super::SqlAuditor;
use crate::infra::db::{AuditDraft, AuditError, Auditor, Query, Tx};

/// 能在测试中途让追加失败的审计实现。
pub(crate) struct FlakyAuditor {
    inner: SqlAuditor,
    failing: AtomicBool,
}

impl FlakyAuditor {
    /// 新建；初始状态正常。返回 `Arc`，测试一份交给 `Db::open`，另一份留着控制故障。
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: SqlAuditor::new(),
            failing: AtomicBool::new(false),
        })
    }

    /// 之后的追加都失败。
    pub(crate) fn start_failing(&self) {
        self.failing.store(true, Ordering::SeqCst);
    }

    /// 恢复正常。
    pub(crate) fn recover(&self) {
        self.failing.store(false, Ordering::SeqCst);
    }
}

impl Auditor for FlakyAuditor {
    fn ready(&self, view: &Query<'_>) -> Result<bool, AuditError> {
        self.inner.ready(view)
    }

    fn append(&self, tx: &mut Tx<'_>, draft: AuditDraft<'_>) -> Result<(), AuditError> {
        if self.failing.load(Ordering::SeqCst) {
            return Err(AuditError::Unavailable("测试注入的审计故障"));
        }
        self.inner.append(tx, draft)
    }
}

/// 不重算哈希地改掉一条事件的 `outcome`（模拟直接改库的篡改，LOG-002）：之后校验在这个序号报告哈希不符。
/// 命令层的 `log verify` 测试用它，命令层不能直接写 `aud_` 表（`cargo xtask arch` 的 R1）。
pub(crate) fn tamper_event_outcome(db: &crate::infra::db::Db, seq: u64) {
    db.tamper_for_tests("DROP TRIGGER IF EXISTS aud_event_no_update")
        .expect("删触发器");
    db.tamper_for_tests(&format!(
        "UPDATE aud_event SET outcome = CASE outcome WHEN 'denied' THEN 'failure' ELSE 'denied' END WHERE seq = {seq}"
    ))
    .expect("篡改事件");
}

/// 不重算哈希地把一个检查点事件的签名换成 `signature_base64`（格式合法、但不是对这段消息的签名）。
pub(crate) fn tamper_checkpoint_signature(
    db: &crate::infra::db::Db,
    seq: u64,
    signature_base64: &str,
) {
    db.tamper_for_tests("DROP TRIGGER IF EXISTS aud_event_no_update")
        .expect("删触发器");
    db.tamper_for_tests(&format!(
        "UPDATE aud_event SET detail = json_set(detail, '$.signature', '{signature_base64}') \
         WHERE seq = {seq} AND action = 'checkpoint'"
    ))
    .expect("篡改检查点");
}

/// 弄坏一个库的审计链头：之后向这个库追加审计事件都会失败（新事件的 `prev_hash` 不合格，被触发器拒绝）。
/// 用来验证命令层的“审计写入失败则操作失败”（LOG-003）：业务写入回滚、已经产生的副作用被撤销。
/// 命令层不能直接写 `aud_` 表（`cargo xtask arch` 的 R1），所以篡改放在这里。
pub(crate) fn break_chain_head(db: &crate::infra::db::Db) {
    db.tamper_for_tests(
        "DROP TRIGGER aud_head_step_only; UPDATE aud_head SET last_hash = 'broken'",
    )
    .expect("破坏链头");
}

/// 制造与序号相反的时间次序，并破坏指定事件的 JSON，供模型证据分页测试。
pub(crate) fn reverse_model_evidence_test_times(db: &crate::infra::db::Db, target: &str) {
    db.tamper_for_tests(&format!(
        "DROP TRIGGER aud_event_no_update;
         UPDATE aud_event SET time=printf('2025-01-01T00:00:00.%03dZ', 999-seq/3);
         UPDATE aud_event SET detail='{{' WHERE target='{target}'"
    ))
    .unwrap();
}

/// 在隔离夹具里绕过 STRICT 表约束，验证查询仍拒绝错误列类型。
pub(crate) fn tamper_model_evidence_client_type(db: &crate::infra::db::Db, target: &str) {
    db.tamper_for_tests(&format!(
        "DROP INDEX aud_event_action;
         ALTER TABLE aud_event RENAME TO aud_fixture_event;
         CREATE TABLE aud_event AS SELECT * FROM aud_fixture_event;
         CREATE INDEX aud_event_action ON aud_event(action, seq);
         UPDATE aud_event SET client_id=X'01' WHERE target='{target}'"
    ))
    .unwrap();
}
