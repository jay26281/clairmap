//! 审计与数据库层之间的接口：[`Auditor`]、[`AuditDraft`]、[`OpSpec`]（ADR-0028 第 1、2 条）。
//!
//! 数据库层不依赖任何业务模块：审计实现由 `modules::audit` 提供，在 `Db::open` 时注入。
//! 没有默认实现，没有空实现，所以不存在“不审计”的构造路径（LOG-003）。

use clairmap_contracts::audit::{AuditAction, Outcome, Via};

use super::detail::AuditDetail;
use super::error::AuditError;
use super::sql::Query;
use super::tx::Tx;

/// 一条待追加的审计事件的内容。序号、ID、时间、前一条哈希与本条哈希由 [`Auditor`] 实现填写。
#[derive(Debug, Clone)]
pub(crate) struct AuditDraft<'a> {
    pub(crate) action: AuditAction,
    pub(crate) via: Via,
    pub(crate) outcome: Outcome,
    /// 操作对象的 ID；不写名称或内容。
    pub(crate) target: Option<&'a str>,
    pub(crate) detail: Option<AuditDetail>,
    /// 产生事件的客户端。
    pub(crate) client_id: &'a str,
    /// 事件所属的项目；全局库的事件为 `None`。
    pub(crate) project_id: Option<&'a str>,
}

/// 审计实现：在调用方已开启的写事务里追加事件。
///
/// 只有 `modules::audit` 实现它（`cargo xtask arch` 检查）；测试用的实现也放在那里。
pub(crate) trait Auditor: Send + Sync {
    /// 审计表是否已经建好。只在迁移过程中使用：此前的迁移步骤的事件先暂存，
    /// 建好审计表的那一步提交时一并补记，所以不会丢事件。
    fn ready(&self, view: &Query<'_>) -> Result<bool, AuditError>;

    /// 在 `tx` 所在的事务里追加一条事件。失败时调用方回滚整个事务，操作视为失败（LOG-003）。
    fn append(&self, tx: &mut Tx<'_>, draft: AuditDraft<'_>) -> Result<(), AuditError>;
}

/// 一次操作的审计声明：成功与失败都按它记账（ADR-0028 第 2 条）。
#[derive(Debug, Clone)]
pub(crate) struct OpSpec {
    pub(crate) action: AuditAction,
    pub(crate) via: Via,
    /// 操作对象的 ID（文档、实体、规则、项目等），不写名称。
    pub(crate) target: Option<String>,
    /// 事先已知的 detail；结果相关的计数由业务闭包用 [`Tx::set_detail`] 补充。
    pub(crate) detail: Option<AuditDetail>,
    /// 只对 [`Db::begin_op`](super::Db::begin_op) 有意义：同一动作、同一 `target` 同时只能有一个存活的长操作（见 [`OpSpec::exclusive`]）。
    pub(crate) exclusive: bool,
}

impl OpSpec {
    /// 声明动作与入口。
    pub(crate) fn new(action: AuditAction, via: Via) -> Self {
        Self {
            action,
            via,
            target: None,
            detail: None,
            exclusive: false,
        }
    }

    /// 设置操作对象的 ID。
    pub(crate) fn target(mut self, id: impl Into<String>) -> Self {
        self.target = Some(id.into());
        self
    }

    /// 设置事先已知的 detail。
    pub(crate) fn detail(mut self, detail: AuditDetail) -> Self {
        self.detail = Some(detail);
        self
    }

    /// 声明长操作互斥：同一动作、同一 `target` 已有存活的长操作时，[`Db::begin_op`](super::Db::begin_op) 返回
    /// [`DbError::OpConflict`](super::DbError::OpConflict)，不登记、不开始（导入批次的续导靠它保证同一批次同时只有一个进程在跑）。
    ///
    /// 必须同时设置 `target`，否则 `begin_op` 返回 `InvalidOptions`。“存活”看操作锁文件是否仍被持有，不看登记是否存在：
    /// 崩溃遗留的登记（锁已释放）不算，所以崩溃后立刻重跑同一操作不会被它挡住。`Db::write` 忽略这个标记。
    pub(crate) fn exclusive(mut self) -> Self {
        self.exclusive = true;
        self
    }
}
