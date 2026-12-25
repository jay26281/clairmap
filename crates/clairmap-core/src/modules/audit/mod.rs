//! 审计与处理记录：审计事件哈希链、检查点格式、事件构造器、校验（LOG-001、LOG-002、LOG-003；ADR-0028）。
//!
//! 本模块是 `Auditor` 的唯一实现者（`cargo xtask arch` 检查）：
//!
//! - [`SqlAuditor`]：在 `Db::write` 已开启的写事务里追加一条事件。序号接链头、`prev_hash` 等于链头、
//!   `hash = SHA-256(prev_hash ‖ 0x00 ‖ JCS(去掉 hash 的事件))`，触发器在数据层再强制一遍。
//! - [`GLOBAL_MIGRATIONS`] / [`PROJECT_MIGRATIONS`]：`aud_event`、`aud_head` 与触发器的迁移。
//!   global.db 与每个 project.db 各有一条链（ADR-0028 第 5 条）。
//! - [`details`]：按动作分类的 `detail` 构造器，只含计数、ID、枚举、哈希。
//! - [`verify_chain`]：从头重算并报告第一处断点；[`verify_signed`]：再逐个核对检查点签名（`log verify`，LOG-002）。
//! - [`checkpoint`]：检查点的格式、签名消息与写入（[`checkpoint_if_due`]：一条链满 1000 条事件就补一个，ADR-0033 第 4 节）。
//! - [`query`]：按动作、入口、结果、时间筛选一条链（`log query`，LOG-007），筛选与分页下推到 SQL。
//!
//! 处理记录（LOG-005）与模型、出机记录（LOG-006）在后续切片加入本模块。
//!
//! 没有非测试调用方的几项（整链列出、尚未接入的 `detail` 构造器）逐项放行，原因与预计接入的切片写在各项旁
//! （`list.rs`、`details.rs`）；本模块不再有模块级的 `dead_code` 放行。

pub(crate) mod checkpoint;
pub(crate) mod details;
mod event;
mod jcs;
mod list;
pub(crate) mod query;
mod store;
mod verify;

#[cfg(test)]
pub(crate) mod test_support;
#[cfg(test)]
mod tests;

use clairmap_contracts::audit::AUDIT_EVENT_VERSION;

use self::event::EventFields;
use crate::infra::db::{
    AuditDraft, AuditError, Auditor, DbKind, Migration, ModuleMigrations, Query, TableClass,
    TableSpec, Tx, check_target, enum_text, now_unix_ms, rfc3339_utc_ms,
};
use crate::infra::ids::uuid_v7;

#[allow(unused_imports)]
pub(crate) use self::checkpoint::{CheckpointSigner, checkpoint_if_due, write_checkpoint};
#[allow(unused_imports)]
pub(crate) use self::event::{GENESIS_HASH, event_hash};
#[allow(unused_imports)]
pub(crate) use self::jcs::{
    JcsError, canonicalize as jcs_canonicalize, canonicalize_with_floats as jcs_canonicalize_floats,
};
#[allow(unused_imports)]
pub(crate) use self::list::{EventSummary, events_of, list_events};
#[allow(unused_imports)]
pub(crate) use self::query::{
    EventFilter, PageSpec, changed_within, count_events, graph_data_revision, page_events,
    qa_data_revision,
};
#[allow(unused_imports)]
pub(crate) use self::verify::{
    BreakReason, ChainBreak, ChainVerdict, DeviceKey, SignedVerdict, verify_chain, verify_signed,
};

/// 本模块的表（A 类：审计链）。
const TABLES: &[TableSpec] = &[
    TableSpec::table("aud_event", TableClass::A),
    TableSpec::table("aud_head", TableClass::A),
];

/// 迁移步骤。`0001` 已发布，校验和固定；加固（REPLACE 冲突、链头一致性）另起 `0002`。
const STEPS: &[Migration] = &[
    Migration {
        version: 1,
        name: "chain",
        sql: include_str!("migrations/0001_chain.sql"),
    },
    Migration {
        version: 2,
        name: "chain_hardening",
        sql: include_str!("migrations/0002_chain_hardening.sql"),
    },
];

/// global.db 里的审计模块迁移。
pub(crate) static GLOBAL_MIGRATIONS: ModuleMigrations = ModuleMigrations {
    module: "aud",
    tables: TABLES,
    steps: STEPS,
};

/// 每个 project.db 里的审计模块迁移。与全局库同样的表，各自独立一条链与版本线。
pub(crate) static PROJECT_MIGRATIONS: ModuleMigrations = ModuleMigrations {
    module: "aud",
    tables: TABLES,
    steps: STEPS,
};

/// 按库的类别取审计模块的迁移。
pub(crate) fn migrations(kind: &DbKind) -> &'static ModuleMigrations {
    match kind {
        DbKind::Global => &GLOBAL_MIGRATIONS,
        DbKind::Project { .. } => &PROJECT_MIGRATIONS,
    }
}

/// 审计实现：把事件追加进 `aud_event`。没有“关闭审计”的变体，也没有空实现（LOG-003）。
pub(crate) struct SqlAuditor {
    now_ms: fn() -> u64,
}

impl SqlAuditor {
    /// 用系统时钟给事件打时间。
    pub(crate) fn new() -> Self {
        Self {
            now_ms: now_unix_ms,
        }
    }
}

impl Default for SqlAuditor {
    fn default() -> Self {
        Self::new()
    }
}

impl Auditor for SqlAuditor {
    fn ready(&self, view: &Query<'_>) -> Result<bool, AuditError> {
        Ok(store::read_head_view(view)?.is_some())
    }

    fn append(&self, tx: &mut Tx<'_>, draft: AuditDraft<'_>) -> Result<(), AuditError> {
        check_target(draft.target)?;
        let detail = match draft.detail {
            Some(detail) => detail.into_value()?,
            None => None,
        };
        let text = |value: Option<String>| value.ok_or(AuditError::Encode("枚举无法序列化"));
        let head = store::read_head(tx)?;
        let fields = EventFields {
            schema_version: AUDIT_EVENT_VERSION,
            id: uuid_v7()?,
            seq: head.last_seq + 1,
            time: rfc3339_utc_ms((self.now_ms)()),
            client_id: draft.client_id.to_string(),
            project_id: draft.project_id.map(str::to_string),
            via: text(enum_text(&draft.via))?,
            action: text(enum_text(&draft.action))?,
            outcome: text(enum_text(&draft.outcome))?,
            target: draft.target.map(str::to_string),
            detail,
            prev_hash: head.last_hash,
        };
        let hash = fields
            .hash()
            .map_err(|err| AuditError::Encode(err.reason()))?;
        let detail_text = fields
            .detail_text()
            .map_err(|err| AuditError::Encode(err.reason()))?;
        store::insert_event(tx, &fields, detail_text.as_deref(), &hash)
    }
}
