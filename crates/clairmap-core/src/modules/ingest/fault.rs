//! 故障注入（只在测试构建里存在；设计 6.8 的崩溃点表 F1–F12，NFR-005、ING-012）。
//!
//! [`FaultPlan`] 随 [`ImportRequest`](super::ImportRequest) 的 `cfg(test)` 字段进入流水线，经 `Arc` 传给各个线程：
//! 不用线程局部状态，也不用全局状态，所以同一进程里并行跑的多个测试互不干扰。
//!
//! 注入点（[`Fault`]）分布在流水线的各个步骤上；计划里只有一个判定函数，由测试按需要写成闭包
//! （按计数、按序号、带栅栏阻塞等），返回这一点的动作（[`Effect`]）：
//!
//! - [`Effect::Crash`]：模拟进程被杀。流水线立刻放弃（不提交正在攒的一组），收尾时对长操作调用
//!   `OpHandle::simulate_crash`（不记任何事件、释放锁、登记原样留下），返回一个错误；测试随后丢掉会话、重新打开项目库，
//!   启动恢复补记 `failure(interrupted)`，再重跑同一个请求续导；
//! - [`Effect::Fail`]：非崩溃的致命错误，走正常的中止路径（`abort`）；
//! - [`Effect::StorageFull`]：磁盘写满，同样走正常的中止路径，错误类别 `storage_full`；
//! - [`Effect::StoreIo`]：对象存储的一次读写失败（`VaultError::Io`）。它只在 [`Fault::FileDone`] 上有意义：该条目记
//!   `failed(io_error)`，连续 64 个才升级为致命（错误类别 `storage_io`），偶发的不中止。
//!
//! 此外计划还能覆盖组事务的大小与时间（让分组与计时无关，故障点的位置才可复现）、数据库忙重试的期限与退避（让“忙到期限”的测试
//! 不必等 5 分钟），并把单文件读取的钩子（[`Stage`]，两遍路径的各个位置）接给测试。

use std::fmt;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::error::IngestError;
use super::file::{Hook, Stage};
use super::pipeline::BusyPolicy;
use crate::infra::vault::VaultError;

/// 流水线里的注入点。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fault {
    /// 选定了批次、`begin_op` 之前（F12：让两个导入同时越过批次选择）。
    BeforeBegin,
    /// `begin_op` 之后、第一个写事务之前（F8：登记了长操作而批次行还没写）。
    AfterBegin,
    /// 工作线程处理完一个文件、结果入缓冲之前（对象已发布或沿用；F10：`StorageFull`）。
    FileDone { ordinal: u64 },
    /// 一组提交之前（F3：对象已发布、事务未提交）。
    BeforeGroup { group: u64 },
    /// 一组提交的事务里、第 `index` 项写完之后（F4：提交中途，事务回滚）。
    InGroup { group: u64, index: usize },
    /// 一组提交之后（F5：已提交的是遍历序的前缀）。
    AfterGroup { group: u64 },
    /// 全部提交之后、置 `done` 之前（F6）。
    BeforeDone,
    /// 置 `done` 之后、`finish` 之前（F7）。
    AfterDone,
}

/// 注入点上的动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Effect {
    /// 什么也不做。
    Continue,
    /// 模拟进程被杀。
    Crash,
    /// 非崩溃的致命错误（类别 `integrity`）。
    Fail,
    /// 磁盘写满（类别 `storage_full`）。
    StorageFull,
    /// 对象存储的一次读写失败（`VaultError::Io`）：条目级失败，连续多个才升级为致命（类别 `storage_io`）。
    StoreIo,
}

type PointHook = Box<dyn Fn(Fault) -> Effect + Send + Sync>;
type FileHook = Box<dyn Fn(Stage, &Path) + Send + Sync>;

/// 故障注入计划。见模块文档。
pub(crate) struct FaultPlan {
    point: PointHook,
    file: Option<FileHook>,
    group: Option<(usize, u64)>,
    busy: Option<BusyPolicy>,
    crashed: AtomicBool,
}

impl FaultPlan {
    /// 按判定函数注入。
    pub(crate) fn new(point: impl Fn(Fault) -> Effect + Send + Sync + 'static) -> Self {
        Self {
            point: Box::new(point),
            file: None,
            group: None,
            busy: None,
            crashed: AtomicBool::new(false),
        }
    }

    /// 不注入任何故障（只用来覆盖分组或接单文件钩子）。
    pub(crate) fn none() -> Self {
        Self::new(|_| Effect::Continue)
    }

    /// 覆盖组事务的大小与时间（毫秒）：让分组只取决于条目数，故障点的位置才可复现。
    pub(crate) fn with_groups(mut self, items: usize, wait_ms: u64) -> Self {
        self.group = Some((items.max(1), wait_ms));
        self
    }

    /// 覆盖数据库忙重试的策略：总期限与退避（毫秒）。
    pub(crate) fn with_busy(mut self, deadline: Duration, start_ms: u64, cap_ms: u64) -> Self {
        self.busy = Some(BusyPolicy {
            deadline,
            start_ms,
            cap_ms,
        });
        self
    }

    /// 接单文件读取的钩子（`BetweenPasses` 等位置收到源文件路径，测试可以在这里改动源文件）。
    pub(crate) fn with_file_hook(
        mut self,
        hook: impl Fn(Stage, &Path) + Send + Sync + 'static,
    ) -> Self {
        self.file = Some(Box::new(hook));
        self
    }

    /// 放进请求。
    pub(crate) fn shared(self) -> Arc<Self> {
        Arc::new(self)
    }

    /// 流水线在注入点调用：有故障就返回要抛出的错误。
    pub(super) fn at(&self, point: Fault) -> Option<IngestError> {
        match (self.point)(point) {
            Effect::Continue => None,
            Effect::Crash => {
                self.crashed.store(true, Ordering::SeqCst);
                Some(injected())
            }
            Effect::Fail => Some(injected()),
            Effect::StorageFull => Some(IngestError::Vault(VaultError::StorageFull)),
            Effect::StoreIo => Some(IngestError::Vault(VaultError::Io {
                kind: ErrorKind::Other,
                os_code: None,
            })),
        }
    }

    /// 是否已经注入过“进程被杀”。
    pub(super) fn crashed(&self) -> bool {
        self.crashed.load(Ordering::SeqCst)
    }

    /// 覆盖的组事务大小与时间。
    pub(super) fn group_limits(&self) -> Option<(usize, u64)> {
        self.group
    }

    /// 覆盖的数据库忙重试策略。
    pub(super) fn busy_policy(&self) -> Option<BusyPolicy> {
        self.busy
    }

    /// 单文件读取的钩子。
    pub(super) fn file_hook(&self) -> Option<Hook<'_>> {
        self.file.as_deref().map(|hook| {
            let hook: &(dyn Fn(Stage, &Path) + Send + Sync) = hook;
            hook as &(dyn Fn(Stage, &Path) + Sync)
        })
    }
}

impl Default for FaultPlan {
    fn default() -> Self {
        Self::none()
    }
}

impl fmt::Debug for FaultPlan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FaultPlan")
            .field("group", &self.group)
            .field("crashed", &self.crashed())
            .finish_non_exhaustive()
    }
}

/// 注入的致命错误（文字写死）。
fn injected() -> IngestError {
    IngestError::Integrity {
        reason: "测试注入的故障",
    }
}
