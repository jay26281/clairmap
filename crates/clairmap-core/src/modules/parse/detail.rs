//! `parse` 审计事件的 `detail`（规范 sandbox.md 第 14.5 节）：只含常量键、枚举与有界整数，不含路径、盘符、卷名与资料内容。
//!
//! `phase`、`op_id` 由长操作句柄加上，失败事件的 `error_class` 也是（`OpHandle::abort_with`）；这里只给其余的键。

use std::collections::BTreeSet;

use clairmap_contracts::config::SandboxLevel;
use clairmap_contracts::system::{MinLevelSource, ProductLocation};
use clairmap_contracts::worker::{Missing, NetBasis};

use super::Trigger;
use crate::infra::db::AuditDetail;
use crate::infra::jobs::{RunCounts, level_label, missing_flags};
use crate::infra::sandbox::{LevelOutcome, UnprotectedLocation};

/// 最低等级与它的来源层（begin、done、failed 共有）。
#[derive(Debug, Clone, Copy)]
pub(super) struct MinLevel {
    pub(super) level: SandboxLevel,
    pub(super) source: MinLevelSource,
}

impl MinLevel {
    fn detail(self) -> AuditDetail {
        AuditDetail::new()
            .label("min_level", level_label(self.level))
            .label(
                "min_level_source",
                match self.source {
                    MinLevelSource::Default => "default",
                    MinLevelSource::File => "file",
                },
            )
    }
}

/// N 的依据在 detail 里的枚举值。
pub(super) const fn net_basis_label(basis: NetBasis) -> &'static str {
    match basis {
        NetBasis::Driver => "driver",
        NetBasis::Filter => "filter",
        NetBasis::Seccomp => "seccomp",
    }
}

/// 两个 N 的依据里较弱的一个（`filter` 弱于 `driver`；`seccomp` 只在 Linux 出现，与另两者不会同时出现）。
pub(super) fn weakest(current: Option<NetBasis>, seen: NetBasis) -> NetBasis {
    let rank = |basis: NetBasis| match basis {
        NetBasis::Filter => 0,
        NetBasis::Driver | NetBasis::Seccomp => 1,
    };
    match current {
        Some(current) if rank(current) <= rank(seen) => current,
        _ => seen,
    }
}

/// 一个等级与它的缺失项：`sandbox_level`、`below_l2` 与逐项布尔标志。
fn level_detail(level: SandboxLevel, missing: &BTreeSet<Missing>) -> AuditDetail {
    AuditDetail::new()
        .label("sandbox_level", level_label(level))
        .flag("below_l2", level < SandboxLevel::L2)
        .merge(missing_flags(missing))
}

/// begin：触发方式、最低等级与来源层、预计等级与预计的缺失项（`prepare` 没有算出预计等级时不写这两部分）。
pub(super) fn begin(
    trigger: Trigger,
    min: MinLevel,
    expected: Option<&LevelOutcome>,
) -> AuditDetail {
    let detail = AuditDetail::new()
        .label("trigger", trigger.as_str())
        .merge(min.detail());
    match expected {
        Some(expected) => detail
            .label("expected_level", level_label(expected.level))
            .merge(missing_flags(&expected.missing.iter().copied().collect())),
        None => detail,
    }
}

/// 运行收尾时（done 与运行中途的 failed）共有的部分：汇总计数，实际等级（本次没有任何 worker 结束时取预计等级），`degraded`、
/// `net_basis`、`exposed_volumes`。
pub(super) struct Summary<'a> {
    pub(super) counts: &'a RunCounts,
    pub(super) min: MinLevel,
    pub(super) expected: &'a LevelOutcome,
    pub(super) degraded: bool,
    pub(super) net_basis: Option<NetBasis>,
    pub(super) exposed_volumes: u64,
    /// 本次运行暂缓的任务数（ADR-0036 D62 第 3 点）。
    pub(super) held: u64,
    /// 本次运行展开并发布为文档的子文件数（D61 第 1 点；以前记在 `expand` 批次自己的收尾事件里）。
    pub(super) children_published: u64,
    /// 本次运行里按用户指定读成表格的份数（D201）；没有时不写这个键。
    pub(super) read_as_table: u64,
}

impl Summary<'_> {
    pub(super) fn detail(&self) -> AuditDetail {
        let mut detail = self.counts.detail().merge(self.min.detail());
        if self.counts.lowest_level.is_none() {
            detail = detail.merge(level_detail(
                self.expected.level,
                &self.expected.missing.iter().copied().collect(),
            ));
        }
        detail = detail
            .flag("degraded", self.degraded)
            .count("exposed_volumes", self.exposed_volumes)
            .count("held", self.held)
            .count("children_published", self.children_published);
        if self.read_as_table > 0 {
            detail = detail.count("read_as_table", self.read_as_table);
        }
        match self.net_basis {
            Some(basis) => detail.label("net_basis", net_basis_label(basis)),
            None => detail,
        }
    }
}

/// `prepare` 中止时 failed 事件的其余部分：最低等级与来源层；有预计等级时带上它与预计的缺失项；`location_unprotected` 时另带四个
/// `loc_*` 布尔标志（只记哪一处位置，不记路径与盘符）。
pub(super) fn aborted(
    min: MinLevel,
    expected: Option<&LevelOutcome>,
    unprotected: &[UnprotectedLocation],
    location_unprotected: bool,
) -> AuditDetail {
    let mut detail = min.detail();
    if let Some(expected) = expected {
        detail = detail.merge(level_detail(
            expected.level,
            &expected.missing.iter().copied().collect(),
        ));
    }
    if location_unprotected {
        let hit =
            |location: ProductLocation| unprotected.iter().any(|item| item.location == location);
        detail = detail
            .flag("loc_program", hit(ProductLocation::Program))
            .flag("loc_runtime", hit(ProductLocation::Runtime))
            .flag("loc_data", hit(ProductLocation::Data))
            .flag("loc_key", hit(ProductLocation::Key));
    }
    detail
}
