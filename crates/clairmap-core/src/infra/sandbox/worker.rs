//! 单个 worker：启动、`hello` 校验、外部读回、读写与标准错误排空线程、看门狗、结束与回收
//! （docs/specs/sandbox.md 第 4.10、6.3、6.4、7.2、7.6、8.1、8.4、8.9 节；切片 3 轨道 BR-2）。
//!
//! # 线程
//!
//! 每个 worker 在核心里配这几个线程（规范第 8.1 节）：
//!
//! - **会话线程**（读线程）：按规范第 8.4 节的状态机依次调用 `session` 的 [`receive_hello`]、[`run_task`] / [`run_probe`]、
//!   [`after_close`]。帧经 [`FrameReader`] 读：先读帧头、按上限检查长度，检查通过后才分配载荷。
//! - **输出泵**：把标准输出按固定大小的块（64 KiB）原样搬进一条有界通道（至多 16 块，即每个 worker 至多 1 MiB 在途），
//!   不解析、不按对端给的长度分配。会话线程不消费时通道满，泵随之停读管道（背压）。空闲状态下泵送来任何字节都判
//!   `worker_unavailable`（规范第 8.4 节：`idle` 下 worker 不可发任何帧）。
//! - **写线程**：会话线程写的帧先进一条有界通道，由它写进 worker 的标准输入。写阻塞（worker 不读标准输入）不挡住读；
//!   看门狗强杀之后写失败，线程退出。会话线程丢掉写端即“关闭标准输入”（写线程写完排队的帧后关闭管道）。
//! - **标准错误排空线程**：始终读取并丢弃，只计字节数；只在内存里对开头至多 256 字节做一次固定签名匹配（Linux 的 SIGABRT
//!   兜底判 `memory_limit`，规范第 6.4 节），得出一个布尔值后清零。内容不进任何日志、错误与记录（红线 1）。
//! - **看门狗**：`hello` 等待 60 秒、任务墙钟、`probe` 10 秒、`done` 之后等待退出 5 秒；到时经 [`KillHandle`] 强杀，
//!   解开阻塞的读写。Windows 上任务期间每秒查一次挂住的 WerFault（规范第 3.6、7.6 节 W3），存在超过 2 秒即记 `crashed`
//!   并强杀。
//!
//! # 对象存储的代理
//!
//! 任务的输入对象（`RangedObject<'v>`）与子文件暂存（`Vault::stage_stream`）借用本次运行的对象存储，不能移进 `'static`
//! 的线程。所以会话线程只拿代理（[`RangedInput`]、[`ChildStage`] 的实现）：取数与暂存请求经事件通道交回消费循环的线程
//! （`pool::Broker` 在 `next` / `submit` 里处理）。取数在消费循环的线程上直接答复（只读本地对象，不等 worker）；子文件的
//! 字节经一条有界的专用通道（[`ChunkReader`]）流给 broker 在 `std::thread::scope` 里为这次暂存开的暂存线程，边收边加密
//! 写进暂存区（消费循环的线程绝不等 worker 发数据）。明文的缓冲用后清零。
//!
//! # 会话线程的收尾保证
//!
//! 会话线程的主体包在 `catch_unwind` 里，[`Session`] 的 `Drop` 是守卫：线程无论怎样离开（含 panic），都停下看门狗、
//! 强杀并回收进程、收齐辅助线程，并给 broker 发一个结束事件（有任务的发 `internal` 的 [`Event::Finished`]）。
//!
//! # 结束方式到原因（规范第 6.4、8.4、8.9 节）
//!
//! 会话自己判定的失败（协议违规、输出超限等）原样保留；标准输出在 `done` 之前结束或读写失败时按 [`exit_reason`] 改判：
//! SIGSYS → `sandbox_violation`；看门狗的墙钟 → `timeout`；挂住的 WerFault → `crashed`；作业内存通知 → `memory_limit`；
//! CPU 上限 → `timeout`；保留退出码 `alloc_failed` → `memory_limit`、`panic` → `crashed`；SIGABRT 加标准错误签名 →
//! `memory_limit`；其他信号与非零退出码 → `crashed`；退出码 0 → `protocol_violation`。
//!
//! 启动只经 `clairmap_platform::sandbox::launch`（测试构建另有 `launch_unconfined`），而且都在 [`Launcher`] 这一个
//! 贯穿整个运行的专用线程上调用：Linux 的父进程死亡信号绑定的是**创建它的线程**，那个线程一退出 worker 就会被 SIGKILL
//! （平台层还会把这种 SIGKILL 记成 CPU 超限），所以不能在每次派发的临时线程里启动（规范第 3.6 节 K）。

use std::ffi::OsString;
use std::fmt;
use std::fs::File;
use std::io::{self, Read, Write};
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use clairmap_contracts::config::{SandboxConfig, SandboxLevel};
use clairmap_contracts::ir::{ChildRef, ParserInfo, QualityFlag};
use clairmap_contracts::worker::{
    Classified, DoneStats, Hello, MAX_FRAME_BYTES, MAX_READ_BYTES, MagicFamily, Missing, NetBasis,
    OcrCacheLine, OcrSettings, Reason, RootAccess, TaskLimits, WORKER_PROTOCOL_VERSION, WorkerKind,
    YaraTask, exit_code,
};
use clairmap_platform::sandbox::{
    self as platform, Capability, CapabilityProbe, ExitInfo, KillHandle, LaunchError, LaunchSpec,
    MachineDumpConfig, Mitigation, Observed, Platform, Sandboxed,
};
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

use super::frame_io::{FrameReader, FrameWriter};
use super::level::{LevelInput, LevelOutcome, judge};
use super::parsers::{container_parsers, image_parsers, pdf_parsers, text_parsers};
use super::pool::{OutputBudget, ocr_budget_ms};
use super::session::{
    AfterClose, ChildStage, Ending, HelloFailure, OcrPlanner, RangedInput, TaskContext,
    after_close, receive_hello, run_probe, run_task,
};
use super::validate::{
    AcceptedBlock, AcceptedExternalRef, AcceptedHead, HelloExpect, IrSink, StagingIrSink,
};
use super::{
    AbortCause, AttemptExit, AttemptOutcome, ExitKind, IrSpillBackend, IrSpillReader, ProductPaths,
    StagedIr, TrialError,
};
use crate::infra::ids::uuid_v7;
use crate::infra::vault::{ReadCharge, VaultError};

// ======================================================================
// 常量
// ======================================================================

/// 随包的 worker 版本（`hello.worker_version` 必须等于它）：核心与 worker 是同一个工作区版本。
pub(crate) const WORKER_VERSION: &str = env!("CARGO_PKG_VERSION");

/// 规范第 6.2 节：`hello` 等待 60 秒。
pub(crate) const HELLO_TIMEOUT: Duration = Duration::from_secs(60);
/// 规范第 6.2 节：`done` 之后等待退出 5 秒。
pub(crate) const CLOSING_TIMEOUT: Duration = Duration::from_secs(5);
/// 规范第 8.4 节：`probing` 的超时（暂定 10 秒）。
pub(crate) const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
/// 强杀之后等它被回收的时限：作业终止与 SIGKILL 都是即时的，这只是防系统调用卡住的兜底。
const REAP_AFTER_KILL: Duration = Duration::from_secs(5);
/// 规范第 7.6 节：WerFault 存在超过 2 秒即判挂住。
const WER_HUNG_AFTER: Duration = Duration::from_secs(2);
/// 规范第 7.6 节：每秒查一次。
const WER_TICK: Duration = Duration::from_secs(1);
/// 墙钟总上限，也是 CPU 硬限额（规范第 6.2 节）。
pub(crate) const CPU_CAP_SECS: u64 = 4 * 60 * 60;
/// 管道读写的块大小。
const PIPE_CHUNK: usize = 64 * 1024;
/// 输出泵在途的块数：每个 worker 至多 1 MiB 已读未消费。
const PUMP_DEPTH: usize = 16;
/// 写线程排队的帧数（加上正在写的一帧）。
const WRITE_DEPTH: usize = 1;
/// 子文件的块通道（会话线程 → 暂存线程）在途的块数：每个暂存至多 4 × 64 KiB 已读未写。
pub(crate) const CHUNK_DEPTH: usize = 4;
/// 暂存线程等块时查一次“运行收尾”标志的间隔（只在收尾时起作用：平时块通道断开即结束）。
const CHUNK_CANCEL_POLL: Duration = Duration::from_millis(100);
/// 标准错误签名匹配只看开头这么多字节。
const STDERR_PREFIX: usize = 256;
/// 写子文件暂存之前要留出的空间（规范第 10 节：64 MiB 加在途字节）。
const SPACE_RESERVE: u64 = 64 * 1024 * 1024;
/// 落库接口留在内存里的估算字节上限（ADR-0035 D54 第 3 点：小文档 8 MiB 以内留在内存，超过就溢出到加密暂存文件）。
pub(crate) const IR_MEMORY_BUDGET: u64 = 8 * 1024 * 1024;
/// Linux 的信号号（只用于归类，不发信号）。
const SIGABRT: i32 = 6;
const SIGSYS: i32 = 31;

// ======================================================================
// 运行参数
// ======================================================================

/// 怎样启动 worker。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LaunchMode {
    /// 真实的沙箱（`clairmap_platform::sandbox::launch`）。生产构建只有这一种。
    Confined,
    /// 测试：`launch_unconfined`，不施加任何沙箱；测试种类带第三个固定参数 `unconfined`，`hello.locked = false` 放行，
    /// 读回两部分都为空，等级按 L0 判定。只在本 crate 的测试与 `test-support` 特性里存在。
    #[cfg(any(test, feature = "test-support"))]
    Unconfined,
    /// 测试（Windows）：真实的沙箱，但经 `launch_with_faults` 故意少施加或多给某一项（降级环境矩阵与外部读回的反面证据，
    /// 规范第 16.1、16.2 节）。命令行与 `Confined` 相同；核心照常以为全部施加了，所以去掉的那一项在读回里表现为不一致。
    /// 只在本 crate 的测试与 `test-support` 特性里存在，生产构建里没有它。
    #[cfg(all(windows, any(test, feature = "test-support")))]
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "只有本 crate 的降级环境矩阵构造它")
    )]
    Faulted(platform::test_faults::LaunchFaults),
}

/// 各阶段的时限（规范第 6.2、8.4 节）。测试可以调短。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Timing {
    pub(crate) hello: Duration,
    pub(crate) closing: Duration,
    pub(crate) probe: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            hello: HELLO_TIMEOUT,
            closing: CLOSING_TIMEOUT,
            probe: PROBE_TIMEOUT,
        }
    }
}

/// 一次运行（或一次试启动）里全部 worker 共用的启动参数与等级判定的输入。
pub(crate) struct WorkerSetup {
    /// worker 可执行文件（运行时目录里的 `clairmap-worker[.exe]`）。
    pub(crate) exe: PathBuf,
    /// `runtime` 子目录：工作目录，也是读白名单（规范第 3.3 节）。
    pub(crate) runtime: PathBuf,
    /// 环境块（规范第 3.4 节的白名单），从空白构造。
    pub(crate) env: Vec<(&'static str, OsString)>,
    /// 单个 worker 的提交内存上限（字节）。
    pub(crate) memory_bytes: u64,
    pub(crate) mode: LaunchMode,
    pub(crate) platform: Platform,
    pub(crate) min_level: SandboxLevel,
    pub(crate) probe: CapabilityProbe,
    pub(crate) machine_dump: MachineDumpConfig,
    pub(crate) wer: Observed<Vec<(String, bool)>>,
    pub(crate) timing: Timing,
    /// 测试：给某个种类的会话注入的故障（见 [`SessionFault`]）。
    #[cfg(test)]
    pub(crate) fault: Option<(WorkerKind, SessionFault)>,
}

/// 测试专用：在会话线程里注入的故障，用来覆盖真实 worker 做不出来的时序（测试种类不改）。
#[cfg(test)]
#[derive(Debug, Clone)]
pub(crate) enum SessionFault {
    /// 任务开始之后会话线程 panic（固定文字）。
    Panic,
    /// 收到任务后会话线程收尾退出，但不发任何结束事件（模拟结束事件丢失）。
    Silent,
    /// 发出子文件暂存请求、送几个字节之后停住，直到看门狗强杀（模拟发了 `child` 帧头之后不发数据的 worker）。搭配
    /// 不输出结果的 `test_hang`，避免结束暂存后与真正的 worker 输出竞态。
    StallChild,
    /// 先慢慢送一个 `bytes` 字节的合格子文件（每 64 KiB 停 `pause`），暂存成功时置 `staged`，然后照常处理任务。
    SlowChild {
        bytes: u64,
        pause: Duration,
        staged: Arc<AtomicBool>,
    },
    /// `done` 通过协议校验后，先让任务看门狗到时，再进入正常收尾。
    ExpireTaskAfterDone,
    /// 读 `hello` 之前先等这么久（模拟 `hello` 偏慢的 worker）。
    SlowHello(Duration),
}

impl WorkerSetup {
    /// 按产品位置与配置构造；探测结果由调用方读好（消费运行与 `doctor` 各读一次）。
    pub(crate) fn new(
        paths: &ProductPaths<'_>,
        config: &SandboxConfig,
        mode: LaunchMode,
        probe: CapabilityProbe,
        machine_dump: MachineDumpConfig,
        wer: Observed<Vec<(String, bool)>>,
    ) -> Self {
        // 运行时目录就是工作目录与读白名单（worker 可执行文件也在里面）。
        let runtime = paths.runtime_dir.to_path_buf();
        Self {
            exe: super::worker_exe(paths.runtime_dir),
            env: env_block(&runtime),
            runtime,
            memory_bytes: u64::from(config.memory_mb).saturating_mul(1024 * 1024),
            mode,
            platform: Platform::current(),
            min_level: config.min_level,
            probe,
            machine_dump,
            wer,
            timing: Timing::default(),
            #[cfg(test)]
            fault: None,
        }
    }

    /// WER 排除登记的读回，转成等级判定要的借用形式。
    fn wer_view(&self) -> Observed<&[(String, bool)]> {
        match &self.wer {
            Observed::Value(list) => Observed::Value(list.as_slice()),
            Observed::Absent => Observed::Absent,
            Observed::Unreadable => Observed::Unreadable,
        }
    }

    /// 预计等级（规范第 5.3 节）：只有静态探测与机器级设置。M1 的种类都可锁死、不关缓解策略。
    pub(crate) fn expected_level(&self) -> LevelOutcome {
        judge(&LevelInput {
            platform: self.platform,
            probe: &self.probe,
            machine_dump: &self.machine_dump,
            wer_exclusions: self.wer_view(),
            readback: None,
            hello: None,
            launch_missing: &[],
            net_check_failed: false,
            mitigations_off: &[],
            kind_lockable: true,
            min_level: self.min_level,
        })
    }

    /// 一个 worker 的实际等级（规范第 5.3 节）：外部读回加 `hello` 的自报。
    pub(crate) fn actual_level(
        &self,
        spec: &KindSpec,
        readback: &platform::Readback,
        hello: &Hello,
    ) -> LevelOutcome {
        judge(&LevelInput {
            platform: self.platform,
            probe: &self.probe,
            machine_dump: &self.machine_dump,
            wer_exclusions: self.wer_view(),
            readback: Some(readback),
            hello: Some(hello),
            launch_missing: &[],
            net_check_failed: false,
            mitigations_off: spec.mitigations_off,
            kind_lockable: spec.lockable,
            min_level: self.min_level,
        })
    }
}

/// worker 的环境块（规范第 3.4 节的环境白名单）：从空白构造，不传任何 `CLAIRMAP_*` 与用户变量。`TEMP`、`TMP`、`TMPDIR`
/// 指向 `runtime` 子目录下一个不存在、worker 也建不出来的位置（兼容性措施）。
pub(crate) fn env_block(runtime: &Path) -> Vec<(&'static str, OsString)> {
    let no_temp = runtime.join("no-temp").into_os_string();
    let mut env: Vec<(&'static str, OsString)> = Vec::new();
    if cfg!(windows) {
        let system_root = std::env::var_os("SystemRoot")
            .or_else(|| std::env::var_os("windir"))
            .unwrap_or_else(|| OsString::from("C:\\Windows"));
        env.push(("SystemRoot", system_root));
        env.push(("PATH", runtime.as_os_str().to_owned()));
        env.push(("TEMP", no_temp.clone()));
        env.push(("TMP", no_temp));
    } else {
        env.push(("PATH", runtime.as_os_str().to_owned()));
        env.push(("TMPDIR", no_temp));
        env.push(("LC_ALL", OsString::from("C.UTF-8")));
        env.push(("TZ", OsString::from("UTC0")));
        env.push(("MALLOC_ARENA_MAX", OsString::from("2")));
    }
    for name in ["OMP_NUM_THREADS", "OPENBLAS_NUM_THREADS", "MKL_NUM_THREADS"] {
        env.push((name, OsString::from("1")));
    }
    env
}

// ======================================================================
// 种类登记
// ======================================================================

/// 一个 worker 种类的声明（规范第 7.1 节）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KindSpec {
    /// 处理任务（`selfcheck` 只接 `probe`）。
    pub(crate) tasks: bool,
    /// 容器类：能回传子文件。
    pub(crate) container: bool,
    /// 可预加载后锁死（没有 Landlock 的 Linux 上决定 L1 还是 L0）。
    pub(crate) lockable: bool,
    /// 按种类关闭的 Windows 缓解策略。
    pub(crate) mitigations_off: &'static [Mitigation],
    /// 可产出的解析器（`ir-head.parser` 必须是其中之一）。
    pub(crate) parsers: Vec<ParserInfo>,
}

/// 核心的种类登记。生产构建有 `selfcheck`、`text`（切片 4，ADR-0035 D51）、`container`（切片 5，ADR-0036 D60）、
/// `image`（切片 6）、`pdf`（切片 7）与 `yara`（切片 8）；以后的生产种类随各自的切片登记。
/// 测试种类只在测试构建里登记（`clairmap-worker` 的 `test-kinds`，见它的 `kinds/test.rs` 的表）。
pub(crate) fn kind_spec(kind: &WorkerKind) -> Option<KindSpec> {
    match kind {
        WorkerKind::Selfcheck => Some(KindSpec {
            tasks: false,
            container: false,
            lockable: true,
            mitigations_off: &[],
            parsers: Vec::new(),
        }),
        // D51 第 1 点：Rust 实现，非容器类，可锁死，不关闭任何缓解策略；登记四个解析器（D51 第 2 点）加切片 5 的八个
        // （ADR-0036 D60 第 3 点）。
        WorkerKind::Text => Some(KindSpec {
            tasks: true,
            container: false,
            lockable: true,
            mitigations_off: &[],
            parsers: text_parsers(),
        }),
        // ADR-0036 D60 第 1 点（切片 5）：Rust 实现，**容器类**（可回传子文件），可锁死，不关闭任何缓解策略；
        // 登记六个解析器加两个种类共用的 `clairmap.identify`。worker 一侧的实现在第三波之前是占位。
        WorkerKind::Container => Some(KindSpec {
            tasks: true,
            container: true,
            lockable: true,
            mitigations_off: &[],
            parsers: container_parsers(),
        }),
        // ADR-0037 D71（切片 6）：Rust 实现，非容器类（GIF 的帧、TIFF 的页都是块，不回传子文件），可锁死——模型在
        // 预加载里读进内存、不建线程（D74），不关闭任何缓解策略；只登记 `clairmap.image`。
        WorkerKind::Image => Some(KindSpec {
            tasks: true,
            container: false,
            lockable: true,
            mitigations_off: &[],
            parsers: image_parsers(),
        }),
        // ADR-0038 D81 第 3 点（切片 7）：Rust 实现，**容器类**（附件与嵌入文件回传子文件），可锁死——与 `image` 一样在
        // 预加载里读入 OCR 模型、不建线程（D88 第 1 点），不关闭任何缓解策略；只登记 `clairmap.pdf`。
        WorkerKind::Pdf => Some(KindSpec {
            tasks: true,
            container: true,
            lockable: true,
            mitigations_off: &[],
            parsers: pdf_parsers(),
        }),
        // ADR-0039 D92（切片 8）：Rust 实现，非容器类（不回传子文件），可锁死——引擎（boreal，裁决 V1 的落点 B）解释执行、
        // 不生成代码，在锁死之前没有预加载，规则随任务到达、在锁死之后才编译；不关闭任何缓解策略。只接 `classify` 任务，
        // 不产出 IR，所以解析器表为空（分类尝试的解析器标识另记分类器 `clairmap.yara`，`parsers::yara_classifier`）。
        WorkerKind::Yara => Some(KindSpec {
            tasks: true,
            container: false,
            lockable: true,
            mitigations_off: &[],
            parsers: Vec::new(),
        }),
        WorkerKind::Test(test) => test_kind_spec(test.as_str()),
    }
}

/// 测试种类：都用占位解析器 `clairmap.placeholder.text@<包版本>`；名字以 `test_child` 或 `test_password` 开头的是容器类
/// （`test_children`、子文件违规种类与切片 5 的口令种类，好让它们走到预算、哈希与口令的检查），
/// `test_child_from_noncontainer` 故意登记为非容器类。
#[cfg(any(test, feature = "test-support"))]
fn test_kind_spec(name: &str) -> Option<KindSpec> {
    Some(KindSpec {
        tasks: !name.starts_with("test_probe"),
        container: (name.starts_with("test_child") || name.starts_with("test_password"))
            && name != "test_child_from_noncontainer",
        lockable: true,
        mitigations_off: &[],
        parsers: vec![ParserInfo {
            id: "clairmap.placeholder.text".to_owned(),
            version: WORKER_VERSION.to_owned(),
        }],
    })
}

/// 生产构建里没有测试种类：从不启动它们。
#[cfg(not(any(test, feature = "test-support")))]
fn test_kind_spec(_name: &str) -> Option<KindSpec> {
    None
}

// ======================================================================
// 启动线程
// ======================================================================

struct LaunchJob {
    shared: Arc<RunShared>,
    kind: WorkerKind,
    structure: bool,
    reply: SyncSender<Result<Sandboxed, LaunchError>>,
}

/// 贯穿整个运行的启动线程：全部 `launch` 都在它上面做（见模块文档：Linux 的父进程死亡信号绑定创建它的线程）。
/// 它在本运行的全部 worker 结束之后才退出（`Broker::shutdown` 先回收 worker，再丢掉它）。
pub(crate) struct Launcher {
    jobs: Option<Sender<LaunchJob>>,
    thread: Option<JoinHandle<()>>,
}

impl Launcher {
    pub(crate) fn start() -> io::Result<Self> {
        let (jobs, rx) = mpsc::channel::<LaunchJob>();
        let thread = thread::Builder::new()
            .name("clairmap-sandbox-launcher".into())
            .spawn(move || {
                for job in rx {
                    let result = launch_now(&job.shared, &job.kind, job.structure);
                    // 调用方已不在（不会发生）：丢掉即强杀回收。
                    let _ = job.reply.send(result);
                }
            })?;
        Ok(Self {
            jobs: Some(jobs),
            thread: Some(thread),
        })
    }

    /// 在启动线程上启动一个 worker，阻塞到结果。
    pub(crate) fn launch(
        &self,
        shared: &Arc<RunShared>,
        kind: &WorkerKind,
        structure: bool,
    ) -> Result<Sandboxed, LaunchError> {
        let lost = || LaunchError::Spawn {
            step: "launcher_thread",
            os_error: None,
        };
        let (reply, result) = mpsc::sync_channel(1);
        let job = LaunchJob {
            shared: Arc::clone(shared),
            kind: kind.clone(),
            structure,
            reply,
        };
        self.jobs
            .as_ref()
            .ok_or_else(lost)?
            .send(job)
            .map_err(|_| lost())?;
        result.recv().map_err(|_| lost())?
    }
}

impl Drop for Launcher {
    fn drop(&mut self) {
        drop(self.jobs.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// 在当前线程（启动线程）上启动。命令行只有固定参数：种类标识与协议版本（测试的不施加沙箱方式另加 `unconfined`）。
fn launch_now(
    shared: &RunShared,
    kind: &WorkerKind,
    structure: bool,
) -> Result<Sandboxed, LaunchError> {
    let setup = &shared.setup;
    let protocol = WORKER_PROTOCOL_VERSION.to_string();
    let env: Vec<(&str, &std::ffi::OsStr)> = setup
        .env
        .iter()
        .map(|(name, value)| (*name, value.as_os_str()))
        .collect();
    let mitigations_off = kind_spec(kind).map_or(&[][..], |spec| spec.mitigations_off);
    let extra: &[&str] = match setup.mode {
        LaunchMode::Confined => &[],
        #[cfg(any(test, feature = "test-support"))]
        LaunchMode::Unconfined => &["unconfined"],
        #[cfg(all(windows, any(test, feature = "test-support")))]
        LaunchMode::Faulted(_) => &[],
    };
    let args: Vec<&str> = [kind.as_str(), protocol.as_str()]
        .into_iter()
        .chain(structure.then_some(clairmap_contracts::worker::STRUCTURE_V1_ARG))
        .chain(extra.iter().copied())
        .collect();
    let spec = LaunchSpec {
        exe: &setup.exe,
        runtime_dir: &setup.runtime,
        args: &args,
        env: &env,
        memory_bytes: setup.memory_bytes,
        cpu_secs: CPU_CAP_SECS,
        capability_name: super::RUNTIME_CAPABILITY,
        container_prefix: super::CONTAINER_PREFIX,
        mitigations_off,
        microsoft_signed_only: false,
    };
    match setup.mode {
        LaunchMode::Confined => platform::launch(&spec),
        #[cfg(any(test, feature = "test-support"))]
        LaunchMode::Unconfined => platform::launch_unconfined(&spec),
        #[cfg(all(windows, any(test, feature = "test-support")))]
        LaunchMode::Faulted(faults) => platform::test_faults::launch_with_faults(&spec, &faults),
    }
}

// ======================================================================
// 运行共享的状态
// ======================================================================

/// 一次运行里全部 worker 共用：启动参数、待处理输出的总预算、子文件暂存的空间检查。
pub(crate) struct RunShared {
    pub(crate) setup: WorkerSetup,
    pub(crate) budget: OutputBudget,
    pub(crate) space: SpaceGauge,
}

/// 子文件暂存之前的空间预检（规范第 8.7、10 节）：声明的字节数 ≤ 数据卷可用空间 − 64 MiB − 在途字节。检查与登记在同一把
/// 锁下完成（[`SpaceGauge::reserve`]），几个 worker 同时声明大子文件时不会都通过。
pub(crate) struct SpaceGauge {
    dir: PathBuf,
    /// 已登记、还没写完的子文件字节。
    in_flight: Mutex<u64>,
}

impl SpaceGauge {
    /// `dir` 是暂存区所在的目录（项目目录）。
    pub(crate) fn new(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
            in_flight: Mutex::new(0),
        }
    }

    fn lock(&self) -> MutexGuard<'_, u64> {
        self.in_flight
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// 放得下就登记 `size` 字节在途，返回登记（丢弃即撤销）；放不下为 `None`。可用空间查不到时放行（能提醒就不拒绝）：
    /// 真写满了由暂存给出 `insufficient_space`。
    pub(crate) fn reserve(&self, size: u64) -> Option<SpaceClaim<'_>> {
        self.reserve_with(size, || {
            clairmap_platform::source::free_space(&self.dir).ok()
        })
    }

    /// [`SpaceGauge::reserve`] 的实现：`free` 在锁内调用（查不到为 `None`）。
    pub(crate) fn reserve_with(
        &self,
        size: u64,
        free: impl FnOnce() -> Option<u64>,
    ) -> Option<SpaceClaim<'_>> {
        let mut in_flight = self.lock();
        if let Some(free) = free()
            && !fits(free, *in_flight, size)
        {
            return None;
        }
        *in_flight = in_flight.saturating_add(size);
        Some(SpaceClaim {
            gauge: self,
            bytes: size,
        })
    }

    /// 已登记的在途字节（测试用）。
    #[cfg(test)]
    pub(crate) fn in_flight(&self) -> u64 {
        *self.lock()
    }
}

/// 在途字节的登记：暂存结束（成功、失败）或任务结束时丢弃，即撤销。
pub(crate) struct SpaceClaim<'a> {
    gauge: &'a SpaceGauge,
    bytes: u64,
}

impl Drop for SpaceClaim<'_> {
    fn drop(&mut self) {
        let mut in_flight = self.gauge.lock();
        *in_flight = in_flight.saturating_sub(self.bytes);
    }
}

/// 空间检查的算式（纯函数）。
pub(crate) fn fits(free: u64, in_flight: u64, size: u64) -> bool {
    size <= free.saturating_sub(SPACE_RESERVE.saturating_add(in_flight))
}

// ======================================================================
// 消息
// ======================================================================

/// 交给会话线程的命令（经输出泵的同一条通道，空闲状态下会话线程只等这一条通道）。
pub(crate) enum Command {
    /// 处理一个任务。
    Task(Box<TaskOrder>),
    /// `selfcheck`：检查这些根目录。
    Probe(Vec<String>),
    /// 不再需要它：结束。
    Stop,
}

/// 一个任务里会话线程要的全部输入（不借用对象存储）。不实现 `Debug`：含明文的 SHA-256。
pub(crate) struct TaskOrder {
    pub(crate) task_id: String,
    pub(crate) input_sha256: [u8; 32],
    pub(crate) input_len: u64,
    pub(crate) format_hint: Option<String>,
    /// 真实的声明扩展名：从 [`super::Dispatch::declared_extension`] 原样移过来，不发给 worker。
    pub(crate) declared_extension: Option<String>,
    pub(crate) limits: TaskLimits,
    pub(crate) wall_clock: Duration,
    pub(crate) block_size: u32,
    /// 候选口令（`task.passwords`）：从 [`super::Dispatch::passwords`] 原样移过来；空则 `task` 不带 `passwords`。
    pub(crate) passwords: Vec<Zeroizing<String>>,
    /// OCR 设置（`task.ocr`，ADR-0037 D74、D75）：只有 `image` 种类的任务带。
    pub(crate) ocr: Option<OcrSettings>,
    /// 本文档的 OCR 缓存（ADR-0038 D86）：从 [`super::Dispatch::ocr_cache`] 原样移过来。
    pub(crate) ocr_cache: super::OcrCacheSet,
    /// 写 OCR 缓存的通道：从 [`super::Dispatch::ocr_store`] 原样移过来。
    pub(crate) ocr_store: Option<super::OcrStore>,
    /// YARA 规则源码清单：从 [`super::Dispatch::yara`] 原样移过来（只有 `yara` 种类的分类任务带）。
    pub(crate) yara: Option<clairmap_contracts::worker::YaraTask>,
}

/// 会话用的 OCR 缓存、按页续期与写缓存（ADR-0038 D86 第 2、4 点）：收到 `ocr-plan` 时记下续期次数的上限（未命中的项数），
/// 之后每收到一个完整识别的图把看门狗的截止时间后推 30 秒（从布置看门狗起算，总上限 4 小时）；`budget_ms` 的上限按全部
/// 兑现后的时限重算（规则同 `task.ocr.budget_ms`）。收齐的识别结果经通道交给消费循环写库。
struct TaskOcr<'a> {
    cache: &'a super::OcrCacheSet,
    store: Option<&'a super::OcrStore>,
    watch: &'a Watch,
    armed: Instant,
    /// 当前的墙钟时限（每续期一次加 30 秒）。
    wall_clock: std::cell::Cell<Duration>,
    /// 还能续期的次数。
    remaining: std::cell::Cell<u32>,
}

impl fmt::Debug for TaskOcr<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TaskOcr")
            .field("cached", &self.cache.len())
            .field("wall_clock", &self.wall_clock.get())
            .field("remaining", &self.remaining.get())
            .finish()
    }
}

impl OcrPlanner for TaskOcr<'_> {
    fn cached(&self, key: &[u8; 32]) -> Option<&[OcrCacheLine]> {
        self.cache.get(key)
    }

    fn plan(&self, misses: u32) -> (u64, u64) {
        self.remaining.set(misses);
        let max = extended_wall_clock(self.wall_clock.get(), misses);
        (
            super::OCR_EXTEND_PER_ITEM.as_millis() as u64,
            ocr_budget_ms(max),
        )
    }

    fn completed(&self) {
        let remaining = self.remaining.get();
        if remaining == 0 {
            return;
        }
        self.remaining.set(remaining - 1);
        let total = extended_wall_clock(self.wall_clock.get(), 1);
        if total > self.wall_clock.get() {
            self.wall_clock.set(total);
            self.watch.extend(Fired::Task, self.armed + total);
        }
    }

    fn store(&self, key: [u8; 32], lines: Vec<OcrCacheLine>) {
        if let Some(store) = self.store {
            store.send(key, lines);
        }
    }
}

/// 续期 `items` 次后的墙钟时限（ADR-0038 D86 第 2 点）：原时限 + 每项 30 秒，总上限 4 小时；原时限已超过上限时不变。
pub(crate) fn extended_wall_clock(wall_clock: Duration, items: u32) -> Duration {
    if wall_clock >= super::WALL_CLOCK_CAP {
        return wall_clock;
    }
    let extra = super::OCR_EXTEND_PER_ITEM.saturating_mul(items);
    wall_clock.saturating_add(extra).min(super::WALL_CLOCK_CAP)
}

/// 会话线程的输入：标准输出的字节（输出泵）与命令（broker）。
pub(crate) enum Input {
    Bytes(Vec<u8>),
    Eof,
    Failed(io::ErrorKind),
    Cmd(Command),
}

/// 子文件的一块（会话线程 → 消费循环的线程）。
pub(crate) enum Chunk {
    Data(Vec<u8>),
    Failed(io::ErrorKind),
}

/// 取数的答复。
pub(crate) type ReadReply = Result<(Vec<u8>, ReadCharge), VaultError>;

/// IR 暂存的一次请求（[`Event::IrSpill`]）。
pub(crate) enum SpillRequest {
    /// 追加一行（一块的序列化形态，以 `\n` 结束，至多 [`super::validate::STAGED_LINE_MAX`] 字节）。是明文：放在
    /// [`Zeroizing`] 里，broker 写进加密暂存后即清零（SEC-006）。
    Append(Zeroizing<Vec<u8>>),
    /// 封存：`sync_all`、释放锁、关闭写端。
    Seal,
}

/// IR 暂存的后端代理：会话线程一侧的 [`IrSpillBackend`]，把 `append` / `seal` 经事件通道交给 broker
/// （会话线程是 `'static` 线程，借不到对象存储；与子文件的 [`ProxyStager`](crate::infra::sandbox::worker::ProxyStager) 同一手法）。
/// 读回只能在 broker 换成真后端之后，所以这里的 `open` 一律 `internal`。通道断开（broker 已不在）同样 `internal`。
pub(crate) struct IrSpillProxy {
    pub(crate) slot: u64,
    pub(crate) events: Sender<Event>,
}

impl IrSpillBackend for IrSpillProxy {
    fn append(&mut self, line: &[u8]) -> Result<(), VaultError> {
        self.request(SpillRequest::Append(Zeroizing::new(line.to_vec())))
    }

    fn seal(&mut self) -> Result<(), VaultError> {
        self.request(SpillRequest::Seal)
    }

    fn open(&mut self) -> Result<Box<dyn IrSpillReader + '_>, VaultError> {
        Err(VaultError::Integrity)
    }
}

impl IrSpillProxy {
    fn request(&self, request: SpillRequest) -> Result<(), VaultError> {
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        let event = Event::IrSpill {
            slot: self.slot,
            request,
            reply: reply_tx,
        };
        // 通道满时等 broker：broker 只在 `next` / `submit` 里处理事件，消费循环总会回到那里（与 `Read` 同一约定）。
        if self.events.send(event).is_err() {
            return Err(VaultError::Io {
                kind: io::ErrorKind::BrokenPipe,
                os_code: None,
            });
        }
        reply_rx.recv().unwrap_or(Err(VaultError::Io {
            kind: io::ErrorKind::BrokenPipe,
            os_code: None,
        }))
    }
}

/// worker 线程 → broker（消费循环的线程）。
pub(crate) enum Event {
    /// `hello` 与外部读回都通过，进入空闲。
    Ready { slot: u64, level: LevelOutcome },
    /// 没能进入（或没能留在）空闲：启动失败、读回不一致、空闲下违规、被要求停止。
    Gone { slot: u64, failure: StartFailure },
    /// 取数请求。
    Read {
        slot: u64,
        offset: u64,
        len: usize,
        reply: SyncSender<ReadReply>,
    },
    /// 子文件暂存请求：字节随后从 `chunks` 流过来。broker 为它开一个暂存线程，不在消费循环的线程上读块。答复是暂存的
    /// 编号（暂存线程做完、消费循环把对象记到任务上之后才答复）。
    Stage {
        slot: u64,
        /// `child` 帧声明的 SHA-256；不带（切片 5 起：流式解出的大成员）是 `None`，broker 匿名暂存后转存。
        sha256: Option<[u8; 32]>,
        size: u64,
        chunks: Receiver<Chunk>,
        /// 答复：（暂存编号，核心重算的 SHA-256）。
        reply: SyncSender<Result<(usize, [u8; 32]), VaultError>>,
    },
    /// 一个暂存线程做完了（结果在 broker 自己的暂存结果通道里；这一条只是唤醒等事件的消费循环）。
    Staged,
    /// IR 的加密暂存请求（落库接口溢出到暂存文件之后，会话线程经 [`IrSpillProxy`] 交来）：broker 在消费循环的线程上
    /// 用该槽位任务的对象存储打开暂存文件、追加一行或封存，并答复。第一次请求时打开；`Seal` 之后只接受 `Seal`。
    IrSpill {
        slot: u64,
        request: SpillRequest,
        reply: SyncSender<Result<(), VaultError>>,
    },
    /// 任务结束（进程已回收）。
    Finished { slot: u64, report: Box<TaskReport> },
    /// `probe` 结束（进程已回收）；`Err` 为没有得到合格的答复。
    Probed {
        slot: u64,
        result: Result<Vec<RootAccess>, ()>,
    },
}

/// 一个任务的结果（会话线程一侧）。不实现 `Debug`：IR 含明文。
pub(crate) struct TaskReport {
    pub(crate) outcome: AttemptOutcome,
    /// 只在 `done` 时有。块在小文档时在内存里、大文档时在加密暂存文件里（`IrSpill`）：会话线程拿到的是代理后端
    /// （[`IrSpillProxy`]，经事件通道把写入交给 broker），broker 在 `Finished` 时换成真后端（`IrStaging`）再交给消费循环。
    pub(crate) ir: Option<StagedIr<'static>>,
    /// `done.password_index`（已核对不越界），原样交给消费循环。
    pub(crate) password_index: Option<u32>,
    /// 暂存的子文件：（暂存编号，SHA-256，字节数），按 `child` 的到达顺序；只在 `done` 时不为空。
    pub(crate) children: Vec<(usize, [u8; 32], u64)>,
    pub(crate) redirect_to: Option<MagicFamily>,
    pub(crate) net_basis: Option<NetBasis>,
    /// 分类任务收到的 `classified` 帧（ADR-0039 D92）；解析任务与失败的分类为空（编译有错时带回错误清单）。
    pub(crate) classified: Option<clairmap_contracts::worker::Classified>,
    /// 计入待处理输出总预算、还没释放的字节（`done` 时由 broker 在交出结果时释放）。
    pub(crate) held: u64,
}

/// `hello` 没有通过的具体情形。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HelloProblem {
    /// 以 `NET_CHECK_FAILED` 退出（`n` 缺失，`sandbox_unavailable`）。
    NetCheck,
    /// 以其他自检退出码退出。
    SelfCheck(i32),
    /// 超时、不合格、以别的方式结束。
    Other,
}

/// worker 没能进入或留在空闲状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StartFailure {
    /// 可执行文件或 `runtime` 子目录缺失。
    Missing,
    /// 种类不在登记里。
    UnknownKind,
    /// 平台层的启动失败。
    Launch(LaunchError),
    /// `hello` 没有通过。
    Hello(HelloProblem),
    /// 外部读回与施加的措施不一致（规范第 4.10 节）。
    ReadbackMismatch(LevelOutcome),
    /// 实际等级低于最低等级（规范第 7.2 节第 4 步）。
    BelowMinimum(LevelOutcome),
    /// 空闲状态下收到帧或进程退出（规范第 8.4 节）。
    IdleViolation,
    /// broker 要求它停止（不是故障）。
    Stopped,
}

impl StartFailure {
    /// 运行级原因（规范第 8.9 节）。
    pub(crate) fn reason(&self) -> Reason {
        match self {
            Self::Launch(LaunchError::Unsupported | LaunchError::Confinement { .. })
            | Self::Hello(HelloProblem::NetCheck)
            | Self::ReadbackMismatch(_)
            | Self::BelowMinimum(_) => Reason::SandboxUnavailable,
            Self::Missing
            | Self::UnknownKind
            | Self::Launch(LaunchError::InvalidSpec(_) | LaunchError::Spawn { .. })
            | Self::Hello(_)
            | Self::IdleViolation
            | Self::Stopped => Reason::WorkerUnavailable,
        }
    }

    /// 运行中止的情形（`RunAbort::cause`）。施加不了必备机制（`LaunchError::Confinement`）没有专门的情形，记为
    /// `BelowMinimum`：拿不到的必备能力使该 worker 只有 L0，而进程根本没起来，最低等级 L0 也运行不了。
    pub(crate) fn cause(&self) -> AbortCause {
        match self {
            Self::Missing => AbortCause::WorkerMissing,
            Self::Launch(LaunchError::Unsupported) => AbortCause::Unsupported,
            Self::Launch(LaunchError::Confinement { .. }) | Self::BelowMinimum(_) => {
                AbortCause::BelowMinimum
            }
            Self::Hello(HelloProblem::NetCheck) => AbortCause::NetCheckFailed,
            Self::ReadbackMismatch(_) => AbortCause::ReadbackMismatch,
            Self::UnknownKind
            | Self::Launch(LaunchError::InvalidSpec(_) | LaunchError::Spawn { .. })
            | Self::Hello(_)
            | Self::IdleViolation
            | Self::Stopped => AbortCause::WorkerFailed,
        }
    }

    /// 试启动的错误（`doctor`）。实际等级低于最低等级不是试启动的错误（结果里有 `below_minimum`），这里不会出现。
    pub(crate) fn trial_error(&self) -> TrialError {
        match self {
            Self::Missing => TrialError::WorkerMissing,
            Self::Launch(LaunchError::Unsupported) => TrialError::Unsupported,
            Self::Launch(LaunchError::Confinement { missing, .. }) => TrialError::Confinement {
                missing: missing
                    .iter()
                    .map(|item| capability_missing(*item))
                    .collect(),
            },
            Self::Hello(HelloProblem::NetCheck) => TrialError::NetCheckFailed,
            Self::Hello(HelloProblem::SelfCheck(code)) => TrialError::WorkerFailed {
                self_check_code: Some(*code),
            },
            Self::ReadbackMismatch(_) => TrialError::ReadbackMismatch,
            Self::UnknownKind
            | Self::Launch(LaunchError::InvalidSpec(_) | LaunchError::Spawn { .. })
            | Self::Hello(HelloProblem::Other)
            | Self::BelowMinimum(_)
            | Self::IdleViolation
            | Self::Stopped => TrialError::WorkerFailed {
                self_check_code: None,
            },
        }
    }

    /// 已知的等级（读回之后的失败）。
    pub(crate) fn level(&self) -> Option<&LevelOutcome> {
        match self {
            Self::ReadbackMismatch(level) | Self::BelowMinimum(level) => Some(level),
            _ => None,
        }
    }
}

/// 平台层的必备能力 → 契约的缺失项代号。
pub(crate) const fn capability_missing(capability: Capability) -> Missing {
    match capability {
        Capability::W => Missing::W,
        Capability::N => Missing::N,
        Capability::P => Missing::P,
        Capability::K => Missing::K,
        Capability::D => Missing::D,
        Capability::H => Missing::H,
        Capability::S => Missing::S,
        Capability::R => Missing::R,
    }
}

// ======================================================================
// 结束方式的归类（纯函数）
// ======================================================================

/// 看门狗为什么强杀。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fired {
    Hello,
    Task,
    Probe,
    Closing,
    /// 挂住的 WerFault（Windows，规范第 7.6 节）。
    WerFault,
}

/// 进程怎样结束的观察。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct ExitFacts {
    /// 回收到的结束情况；强杀后仍没回收到为 `None`。
    pub(crate) exit: Option<ExitInfo>,
    /// 任务期间看门狗是否强杀、为什么。
    pub(crate) fired: Option<Fired>,
    /// 作业的内存超限通知（Windows；Linux 恒为假）。
    pub(crate) memory_hit: bool,
    /// CPU 上限（Windows 的作业通知；Linux 由平台层按结束信号判断）。
    pub(crate) cpu_hit: bool,
    /// 标准错误开头是 Rust 运行库的分配失败签名（只用于 Linux 的 SIGABRT 兜底）。
    pub(crate) abort_signature: bool,
}

/// 标准输出在 `done` 之前结束、或读写失败时的原因（规范第 6.4、8.4、8.9 节；次序见模块文档）。
pub(crate) fn exit_reason(facts: &ExitFacts) -> Reason {
    let signal = facts.exit.and_then(|exit| exit.signal);
    let code = facts.exit.and_then(|exit| exit.code);
    if signal == Some(SIGSYS) {
        return Reason::SandboxViolation;
    }
    match facts.fired {
        Some(Fired::Task) => return Reason::Timeout,
        Some(Fired::WerFault) => return Reason::Crashed,
        _ => {}
    }
    if facts.memory_hit {
        return Reason::MemoryLimit;
    }
    if facts.cpu_hit {
        return Reason::Timeout;
    }
    match code {
        Some(exit_code::ALLOC_FAILED) => return Reason::MemoryLimit,
        Some(exit_code::PANIC) => return Reason::Crashed,
        _ => {}
    }
    if signal == Some(SIGABRT) && facts.abort_signature {
        return Reason::MemoryLimit;
    }
    match (signal, code) {
        (Some(_), _) => Reason::Crashed,
        // 正常退出却没有 `done`。
        (None, Some(0)) => Reason::ProtocolViolation,
        _ => Reason::Crashed,
    }
}

/// 尝试记录的 `exit_kind`、`exit_code`（规范第 13 节）。
pub(crate) fn attempt_exit(exit: Option<ExitInfo>) -> AttemptExit {
    match exit {
        None => AttemptExit {
            kind: ExitKind::Killed,
            code: None,
        },
        Some(exit) if exit.killed_by_core => AttemptExit {
            kind: ExitKind::Killed,
            code: exit.code.or(exit.signal),
        },
        Some(ExitInfo {
            signal: Some(signal),
            ..
        }) => AttemptExit {
            kind: ExitKind::Signaled,
            code: Some(signal),
        },
        Some(exit) => AttemptExit {
            kind: ExitKind::Exited,
            code: exit.code,
        },
    }
}

/// `hello` 之前结束时按退出码归因（规范第 8.9 节）：`hello` 之前的退出码来自尚未接触输入的随包代码，可以据此归因。
pub(crate) fn hello_problem(failure: HelloFailure, exit: Option<ExitInfo>) -> HelloProblem {
    if failure != HelloFailure::Closed {
        return HelloProblem::Other;
    }
    match exit.and_then(|exit| exit.code) {
        Some(exit_code::NET_CHECK_FAILED) => HelloProblem::NetCheck,
        Some(code) if exit_code::is_self_check(code) => HelloProblem::SelfCheck(code),
        _ => HelloProblem::Other,
    }
}

/// 标准错误开头是 Rust 运行库的分配失败信息（`memory allocation of N bytes failed`）。
pub(crate) fn abort_signature(prefix: &[u8]) -> bool {
    const HEAD: &[u8] = b"memory allocation of ";
    const TAIL: &[u8] = b" bytes failed";
    prefix.starts_with(HEAD) && prefix.windows(TAIL.len()).any(|window| window == TAIL)
}

// ======================================================================
// 看门狗
// ======================================================================

struct WatchState {
    deadline: Option<(Instant, Fired)>,
    fired: Option<Fired>,
    /// 任务期间：Windows 上每秒查一次 WerFault。
    wer_active: bool,
    next_wer: Instant,
    stop: bool,
}

/// 一个 worker 的看门狗：到时强杀。共享给会话线程（布置、撤下）与看门狗线程（等待、强杀）。
pub(crate) struct Watch {
    state: Mutex<WatchState>,
    cv: Condvar,
    /// 强杀过：等待待处理输出预算的会话线程据此不再等。
    killed: AtomicBool,
}

impl Watch {
    pub(crate) fn new() -> Self {
        Self {
            state: Mutex::new(WatchState {
                deadline: None,
                fired: None,
                wer_active: false,
                next_wer: Instant::now(),
                stop: false,
            }),
            cv: Condvar::new(),
            killed: AtomicBool::new(false),
        }
    }

    fn lock(&self) -> MutexGuard<'_, WatchState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 布置：`after` 之后强杀，原因记 `what`。清掉上一次的记录。
    pub(crate) fn arm(&self, what: Fired, after: Duration) {
        let mut state = self.lock();
        let now = Instant::now();
        state.deadline = Some((now.checked_add(after).unwrap_or(now + CPU_CAP), what));
        state.fired = None;
        state.wer_active = what == Fired::Task;
        state.next_wer = now + WER_TICK;
        self.cv.notify_all();
    }

    /// 把截止时间往后推到 `until`（ADR-0038 D86 第 2 点）：只在布置的是 `what`、还没有到时、且 `until` 更晚时生效。
    pub(crate) fn extend(&self, what: Fired, until: Instant) {
        let mut state = self.lock();
        if let Some((deadline, armed)) = state.deadline
            && armed == what
            && until > deadline
        {
            state.deadline = Some((until, what));
            self.cv.notify_all();
        }
    }

    /// 撤下，返回这一段里是否强杀过、为什么。
    pub(crate) fn disarm(&self) -> Option<Fired> {
        let mut state = self.lock();
        state.deadline = None;
        state.wer_active = false;
        self.cv.notify_all();
        state.fired.take()
    }

    /// 让看门狗线程退出。
    pub(crate) fn stop(&self) {
        let mut state = self.lock();
        state.stop = true;
        state.deadline = None;
        self.cv.notify_all();
    }

    pub(crate) fn killed(&self) -> &AtomicBool {
        &self.killed
    }

    /// 看门狗线程的主体：`kill` 强杀，`wer` 查与结束挂住的 WerFault（没有就是 `None`）。判定挂住之后先记下原因、强杀
    /// worker，再立即结束匹配到的 WerFault（规范第 7.6 节；不等会话线程的 `settle`）。
    pub(crate) fn run(&self, kill: &dyn Fn(), wer: Option<WerHooks<'_>>) {
        let wer_hung = wer.map(|hooks| hooks.hung);
        let mut state = self.lock();
        loop {
            if state.stop {
                return;
            }
            let now = Instant::now();
            if let Some((deadline, what)) = state.deadline
                && now >= deadline
            {
                state.deadline = None;
                state.wer_active = false;
                state.fired.get_or_insert(what);
                self.killed.store(true, Ordering::SeqCst);
                kill();
                continue;
            }
            let wer_due = state.wer_active && wer_hung.is_some();
            if wer_due && now >= state.next_wer {
                state.next_wer = now + WER_TICK;
                drop(state);
                let hung = wer_hung.is_some_and(|check| check());
                state = self.lock();
                if hung && state.wer_active {
                    state.deadline = None;
                    state.wer_active = false;
                    state.fired.get_or_insert(Fired::WerFault);
                    self.killed.store(true, Ordering::SeqCst);
                    kill();
                    drop(state);
                    if let Some(hooks) = wer {
                        (hooks.end)();
                    }
                    state = self.lock();
                }
                continue;
            }
            let mut wait = state.deadline.map_or(CPU_CAP, |(deadline, _)| {
                deadline.saturating_duration_since(now)
            });
            if wer_due {
                wait = wait.min(state.next_wer.saturating_duration_since(now));
            }
            state = self
                .cv
                .wait_timeout(state, wait.max(Duration::from_millis(1)))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

/// 看门狗查挂住的 WerFault 用的两个回调（Windows）。
#[derive(Clone, Copy)]
pub(crate) struct WerHooks<'a> {
    /// 该 worker 的 WerFault 已存在超过 2 秒（只查不杀）。
    pub(crate) hung: &'a dyn Fn() -> bool,
    /// 结束匹配到的 WerFault（匹配规则在平台层：映像名、父进程号、创建时间）。
    pub(crate) end: &'a dyn Fn(),
}

/// 看门狗空等时的上限（没有布置时）。
const CPU_CAP: Duration = Duration::from_secs(CPU_CAP_SECS);

// ======================================================================
// 管道：输出泵、读端、写端、标准错误
// ======================================================================

/// 输出泵：把标准输出按块搬进通道。会话线程丢掉读端时退出。
pub(crate) fn pump(mut stdout: impl Read, tx: SyncSender<Input>) {
    loop {
        let mut chunk = vec![0u8; PIPE_CHUNK];
        match stdout.read(&mut chunk) {
            Ok(0) => {
                let _ = tx.send(Input::Eof);
                return;
            }
            Ok(n) => {
                chunk.truncate(n);
                if let Err(mpsc::SendError(Input::Bytes(mut lost))) = tx.send(Input::Bytes(chunk)) {
                    lost.zeroize();
                    return;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => {
                let _ = tx.send(Input::Failed(error.kind()));
                return;
            }
        }
    }
}

/// 读端怎样结束。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReaderEnd {
    Eof,
    Failed(io::ErrorKind),
    /// 任务中途来了命令（只有 broker 收尾时）。
    Interrupted,
}

/// 会话线程读标准输出用的 `Read`：从输出泵的通道里取块。消费过的块清零。
pub(crate) struct ChannelReader {
    rx: Receiver<Input>,
    chunk: Vec<u8>,
    pos: usize,
    end: Option<ReaderEnd>,
}

impl ChannelReader {
    pub(crate) fn new(rx: Receiver<Input>) -> Self {
        Self {
            rx,
            chunk: Vec::new(),
            pos: 0,
            end: None,
        }
    }

    fn take_chunk(&mut self, chunk: Vec<u8>) {
        self.chunk.zeroize();
        self.chunk = chunk;
        self.pos = 0;
    }

    /// 空闲状态：等下一条命令。等到的是字节、输出结束或读失败时为 `None`（空闲下违规或进程已退出）。
    pub(crate) fn next_command(&mut self) -> Option<Command> {
        if self.pos < self.chunk.len() || self.end.is_some() {
            return None;
        }
        match self.rx.recv() {
            Ok(Input::Cmd(command)) => Some(command),
            Ok(Input::Bytes(chunk)) => {
                self.take_chunk(chunk);
                None
            }
            Ok(Input::Eof | Input::Failed(_)) | Err(_) => None,
        }
    }

    /// 已经收到、还没读的东西（`hello` 之后、进入空闲之前查：`hello` 之后的任何字节都是违规）。
    pub(crate) fn has_pending(&mut self) -> bool {
        if self.pos < self.chunk.len() || self.end.is_some() {
            return true;
        }
        match self.rx.try_recv() {
            Ok(Input::Bytes(chunk)) => {
                self.take_chunk(chunk);
                true
            }
            // 命令只在 `Ready` 之后才会来；输出结束、读失败、通道断开都算。
            Ok(_) | Err(TryRecvError::Disconnected) => true,
            Err(TryRecvError::Empty) => false,
        }
    }
}

impl Read for ChannelReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        loop {
            if self.pos < self.chunk.len() {
                let n = out.len().min(self.chunk.len() - self.pos);
                out[..n].copy_from_slice(&self.chunk[self.pos..self.pos + n]);
                self.pos += n;
                if self.pos == self.chunk.len() {
                    self.take_chunk(Vec::new());
                }
                return Ok(n);
            }
            match self.end {
                Some(ReaderEnd::Eof) => return Ok(0),
                Some(ReaderEnd::Failed(kind)) => return Err(io::Error::from(kind)),
                Some(ReaderEnd::Interrupted) => {
                    return Err(io::Error::other("会话被收尾打断"));
                }
                None => {}
            }
            match self.rx.recv() {
                Ok(Input::Bytes(chunk)) => self.take_chunk(chunk),
                Ok(Input::Eof) | Err(_) => self.end = Some(ReaderEnd::Eof),
                Ok(Input::Failed(kind)) => self.end = Some(ReaderEnd::Failed(kind)),
                Ok(Input::Cmd(_)) => self.end = Some(ReaderEnd::Interrupted),
            }
        }
    }
}

impl Drop for ChannelReader {
    fn drop(&mut self) {
        self.chunk.zeroize();
    }
}

/// 会话线程写标准输入用的 `Write`：攒到 `flush` 再整帧交给写线程（`FrameWriter` 每帧都 flush）。写线程已退出（写失败）
/// 时报 `BrokenPipe`。
pub(crate) struct ChannelWriter {
    tx: Option<SyncSender<Vec<u8>>>,
    buf: Vec<u8>,
}

impl ChannelWriter {
    pub(crate) fn new(tx: Option<SyncSender<Vec<u8>>>) -> Self {
        Self {
            tx,
            buf: Vec::new(),
        }
    }
}

impl Write for ChannelWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.tx.is_none() {
            return Err(io::Error::from(io::ErrorKind::BrokenPipe));
        }
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.buf.is_empty() {
            return Ok(());
        }
        let frame = std::mem::take(&mut self.buf);
        let Some(tx) = &self.tx else {
            let mut frame = frame;
            frame.zeroize();
            return Err(io::Error::from(io::ErrorKind::BrokenPipe));
        };
        tx.send(frame).map_err(|mpsc::SendError(mut frame)| {
            frame.zeroize();
            io::Error::from(io::ErrorKind::BrokenPipe)
        })
    }
}

impl Drop for ChannelWriter {
    fn drop(&mut self) {
        self.buf.zeroize();
    }
}

/// 写线程：把排队的帧写进标准输入，写完即清零；写失败（对端已退出、被强杀）即退出。通道关闭（会话线程丢掉写端）时
/// 关闭标准输入。
pub(crate) fn write_loop(mut stdin: impl Write, rx: Receiver<Vec<u8>>) {
    for mut frame in rx {
        let written = stdin.write_all(&frame).and_then(|()| stdin.flush());
        frame.zeroize();
        if written.is_err() {
            return;
        }
    }
}

/// 标准错误的计数（只有字节数与一个布尔值）。
#[derive(Debug, Default)]
pub(crate) struct StderrTally {
    bytes: AtomicU64,
    abort_signature: AtomicBool,
}

impl StderrTally {
    pub(crate) fn bytes(&self) -> u64 {
        self.bytes.load(Ordering::SeqCst)
    }

    pub(crate) fn abort_signature(&self) -> bool {
        self.abort_signature.load(Ordering::SeqCst)
    }
}

/// 标准错误排空线程：读到结束为止，只计字节数；开头至多 256 字节在内存里做一次签名匹配后清零。
pub(crate) fn drain_stderr(mut stderr: impl Read, tally: &StderrTally) {
    let mut buf = vec![0u8; PIPE_CHUNK];
    let mut prefix: Vec<u8> = Vec::with_capacity(STDERR_PREFIX);
    loop {
        match stderr.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let n = n.min(buf.len());
                tally.bytes.fetch_add(n as u64, Ordering::SeqCst);
                let room = STDERR_PREFIX - prefix.len();
                if room > 0 {
                    prefix.extend_from_slice(&buf[..n.min(room)]);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => break,
        }
    }
    tally
        .abort_signature
        .store(abort_signature(&prefix), Ordering::SeqCst);
    prefix.zeroize();
    buf.zeroize();
}

// ======================================================================
// 对象存储的代理、IR 的落库接口
// ======================================================================

/// `VaultError` 里没有“核心自己的通道断了”：借用对象存储读写错误（会话按 `internal` 处理）。
fn channel_lost() -> VaultError {
    VaultError::Io {
        kind: io::ErrorKind::Other,
        os_code: None,
    }
}

/// 取数的代理：请求交给消费循环的线程，答复的明文拷进 `out` 后清零。
struct ProxyInput {
    slot: u64,
    block_size: u32,
    events: Sender<Event>,
}

impl RangedInput for ProxyInput {
    fn block_size(&self) -> u32 {
        self.block_size
    }

    fn read_at(&mut self, offset: u64, out: &mut [u8]) -> Result<ReadCharge, VaultError> {
        let (reply, answer) = mpsc::sync_channel(1);
        self.events
            .send(Event::Read {
                slot: self.slot,
                offset,
                len: out.len(),
                reply,
            })
            .map_err(|_| channel_lost())?;
        match answer.recv() {
            Ok(Ok((mut data, charge))) => {
                let result = if data.len() == out.len() {
                    out.copy_from_slice(&data);
                    Ok(charge)
                } else {
                    Err(channel_lost())
                };
                data.zeroize();
                result
            }
            Ok(Err(error)) => Err(error),
            Err(_) => Err(channel_lost()),
        }
    }
}

/// 子文件暂存的代理：字节经有界的专用通道流给 broker 的暂存线程，那边边收边加密写进暂存区。
struct ProxyStager<'a> {
    slot: u64,
    events: Sender<Event>,
    space: &'a SpaceGauge,
    /// [`ChildStage::reserve_space`] 的登记，交给随后的 `stage` 持有到结束。
    reserved: Option<SpaceClaim<'a>>,
}

impl ChildStage for ProxyStager<'_> {
    type Staged = usize;

    fn reserve_space(&mut self, size: u64) -> bool {
        self.reserved = None;
        self.reserved = self.space.reserve(size);
        self.reserved.is_some()
    }

    fn stage(
        &mut self,
        declared: Option<&[u8; 32]>,
        size: u64,
        input: &mut dyn Read,
    ) -> Result<(usize, [u8; 32]), VaultError> {
        // 登记持有到暂存结束（成功或失败）；会话总是先 `reserve_space`。
        let _in_flight = self.reserved.take();
        let (chunk_tx, chunks) = mpsc::sync_channel(CHUNK_DEPTH);
        let (reply, answer) = mpsc::sync_channel(1);
        // 带了哈希：broker 按声明的哈希派生对象 ID、边收边核对；不带（流式解出的大成员，规范第 8.7 节）：匿名暂存，
        // 收完后按重算的哈希转存。两种情形答复里都是核心重算的 SHA-256。
        self.events
            .send(Event::Stage {
                slot: self.slot,
                sha256: declared.copied(),
                size,
                chunks,
                reply,
            })
            .map_err(|_| channel_lost())?;
        let mut buf = vec![0u8; PIPE_CHUNK];
        loop {
            match input.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    let data = buf[..n.min(buf.len())].to_vec();
                    if let Err(mpsc::SendError(Chunk::Data(mut lost))) =
                        chunk_tx.send(Chunk::Data(data))
                    {
                        lost.zeroize();
                        break;
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => {
                    let _ = chunk_tx.send(Chunk::Failed(error.kind()));
                    break;
                }
            }
        }
        buf.zeroize();
        drop(chunk_tx);
        // 带了声明值时 broker 的暂存已按它比对（答复里的哈希就是它）；不带时是转存前重算出来的那个。
        answer.recv().unwrap_or_else(|_| Err(channel_lost()))
    }
}

/// 暂存线程读子文件字节的 `Read`：通道断开即结束（会话线程一侧任务结束、被杀、改派时都会断开）；运行收尾的标志置位时
/// 以错误结束（暂存随之删除），保证 `std::thread::scope` 结束时不挂住。
pub(crate) struct ChunkReader {
    rx: Receiver<Chunk>,
    chunk: Vec<u8>,
    pos: usize,
    cancel: Option<Arc<AtomicBool>>,
}

impl ChunkReader {
    /// 不带收尾标志（测试用；broker 一律用 [`ChunkReader::cancellable`]）。
    #[cfg(test)]
    pub(crate) fn new(rx: Receiver<Chunk>) -> Self {
        Self {
            rx,
            chunk: Vec::new(),
            pos: 0,
            cancel: None,
        }
    }

    /// 同 [`ChunkReader::new`]，另外每 100 毫秒查一次 `cancel`。
    pub(crate) fn cancellable(rx: Receiver<Chunk>, cancel: Arc<AtomicBool>) -> Self {
        Self {
            rx,
            chunk: Vec::new(),
            pos: 0,
            cancel: Some(cancel),
        }
    }

    fn next_chunk(&self) -> Result<Chunk, io::Error> {
        let Some(cancel) = &self.cancel else {
            return self
                .rx
                .recv()
                .map_err(|_| io::Error::from(io::ErrorKind::UnexpectedEof));
        };
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err(io::Error::from(io::ErrorKind::ConnectionAborted));
            }
            match self.rx.recv_timeout(CHUNK_CANCEL_POLL) {
                Ok(chunk) => return Ok(chunk),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
                }
            }
        }
    }
}

impl Read for ChunkReader {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        loop {
            if self.pos < self.chunk.len() {
                let n = out.len().min(self.chunk.len() - self.pos);
                out[..n].copy_from_slice(&self.chunk[self.pos..self.pos + n]);
                self.pos += n;
                return Ok(n);
            }
            match self.next_chunk() {
                Ok(Chunk::Data(data)) => {
                    self.chunk.zeroize();
                    self.chunk = data;
                    self.pos = 0;
                }
                Ok(Chunk::Failed(kind)) => return Err(io::Error::from(kind)),
                // 通道断开：流结束（长度不符由暂存判定）。
                Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(0),
                Err(error) => return Err(error),
            }
        }
    }
}

impl Drop for ChunkReader {
    fn drop(&mut self) {
        self.chunk.zeroize();
    }
}

/// IR 的落库接口：[`StagingIrSink`]（切片 4：内存加可溢出到加密暂存文件）外加全部 worker 共用的待处理输出总预算
/// （规范第 8.8 节）。预算用尽时阻塞在这里，会话线程随之不再读管道（输出泵的通道满后停读），墙钟照常计时。
///
/// 它也是预算里“进行中的会话”这一计数的守卫：构造时计入，[`BudgetedSink::end`] 或丢弃（含 panic 展开）时撤销，
/// 会话线程无论怎样结束都不会留下计数。
struct BudgetedSink<'a> {
    inner: StagingIrSink,
    budget: &'a OutputBudget,
    killed: &'a AtomicBool,
    charged: u64,
    open: bool,
}

impl<'a> BudgetedSink<'a> {
    fn new(inner: StagingIrSink, budget: &'a OutputBudget, killed: &'a AtomicBool) -> Self {
        budget.begin_task();
        Self {
            inner,
            budget,
            killed,
            charged: 0,
            open: true,
        }
    }

    fn take(&mut self, bytes: usize) {
        let bytes = bytes as u64;
        self.budget.acquire(bytes, self.killed);
        self.charged = self.charged.saturating_add(bytes);
    }

    /// 会话结束：`hold` 为真（成功的结果）时计入的字节留给 broker 交出结果时释放。返回计入的字节。
    fn end(&mut self, hold: bool) -> u64 {
        if self.open {
            self.open = false;
            self.budget.end_task(self.charged, hold);
        }
        self.charged
    }
}

impl Drop for BudgetedSink<'_> {
    fn drop(&mut self) {
        let _ = self.end(false);
    }
}

impl IrSink for BudgetedSink<'_> {
    fn head(&mut self, head: AcceptedHead) -> Result<(), Reason> {
        self.take(size_of::<AcceptedHead>() + head.detected.len() + 128);
        self.inner.head(head)
    }

    fn block(&mut self, block: AcceptedBlock) -> Result<(), Reason> {
        self.take(size_of::<AcceptedBlock>() + block.text.len() + 2 * block.id.len());
        self.inner.block(block)
    }

    fn child_ref(&mut self, child: ChildRef) -> Result<(), Reason> {
        self.take(size_of::<ChildRef>() + child.name.len() + child.sha256.len());
        self.inner.child_ref(child)
    }

    fn external_ref(&mut self, reference: AcceptedExternalRef) -> Result<(), Reason> {
        self.take(size_of::<AcceptedExternalRef>() + reference.target.len());
        self.inner.external_ref(reference)
    }

    fn done_stats(&mut self, stats: &DoneStats) -> Result<(), Reason> {
        self.inner.done_stats(stats)
    }

    fn finish(&mut self, quality: &[QualityFlag]) -> Result<(), Reason> {
        self.inner.finish(quality)
    }
}

// ======================================================================
// 会话线程
// ======================================================================

fn lock_process(process: &Mutex<Sandboxed>) -> MutexGuard<'_, Sandboxed> {
    process.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 启动一个 worker 的参数。
pub(crate) struct SpawnArgs<'a> {
    pub(crate) slot: u64,
    pub(crate) kind: &'a WorkerKind,
    pub(crate) events: Sender<Event>,
    pub(crate) structure: bool,
    /// 实际等级低于最低等级时终止它（消费运行）；试启动只报告等级，不拒绝。
    pub(crate) reject_below_minimum: bool,
}

/// broker 持有的 worker 句柄。
pub(crate) struct WorkerHandle {
    commands: SyncSender<Input>,
    kill: KillHandle,
    thread: Option<JoinHandle<()>>,
}

impl WorkerHandle {
    /// 交一条命令。会话线程已退出时为假（它随后会发 `Gone` 或别的结束事件）。
    pub(crate) fn command(&self, command: Command) -> bool {
        self.commands.send(Input::Cmd(command)).is_ok()
    }

    /// 要它停止（不阻塞；通道满时靠强杀）。
    pub(crate) fn stop(&self) {
        let _ = self.commands.try_send(Input::Cmd(Command::Stop));
    }

    /// 强杀。幂等。
    pub(crate) fn kill(&self) {
        self.kill.kill();
    }

    pub(crate) fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// 等会话线程结束（它在回收进程、收齐辅助线程之后才结束）。
    pub(crate) fn join(mut self) {
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn spawn_named<T: Send + 'static>(
    name: &str,
    body: impl FnOnce() -> T + Send + 'static,
) -> io::Result<JoinHandle<T>> {
    thread::Builder::new().name(name.to_owned()).spawn(body)
}

/// 启动一个 worker：在启动线程上创建进程，然后开会话线程与辅助线程。会话线程先收 `hello`、做外部读回与等级判定，
/// 再发 [`Event::Ready`] 等命令；失败发 [`Event::Gone`]。
pub(crate) fn spawn_worker(
    shared: &Arc<RunShared>,
    launcher: &Launcher,
    args: SpawnArgs<'_>,
) -> Result<WorkerHandle, StartFailure> {
    let spec = kind_spec(args.kind).ok_or(StartFailure::UnknownKind)?;
    let setup = &shared.setup;
    if !setup.exe.is_file() || !setup.runtime.is_dir() {
        return Err(StartFailure::Missing);
    }
    let mut process = launcher
        .launch(shared, args.kind, args.structure)
        .map_err(StartFailure::Launch)?;
    let thread_failed = |step: &'static str| {
        StartFailure::Launch(LaunchError::Spawn {
            step,
            os_error: None,
        })
    };
    // 取不到管道：丢掉进程即强杀回收。
    let pipes = process
        .take_stdio()
        .ok_or_else(|| thread_failed("take_stdio"))?;
    let kill = process.kill_handle();
    let process = Arc::new(Mutex::new(process));
    let watch = Arc::new(Watch::new());
    let tally = Arc::new(StderrTally::default());
    let (input_tx, input_rx) = mpsc::sync_channel(PUMP_DEPTH);

    // 辅助线程：任一个开不起来就强杀，已开的线程随进程结束而退出。
    let abort = |step| {
        kill.kill();
        watch.stop();
        thread_failed(step)
    };
    let pump_tx = input_tx.clone();
    let stdout = pipes.stdout;
    let pump = spawn_named("clairmap-worker-out", move || pump(stdout, pump_tx))
        .map_err(|_| abort("pump_thread"))?;
    let stderr_tally = Arc::clone(&tally);
    let stderr = pipes.stderr;
    let stderr = spawn_named("clairmap-worker-err", move || {
        drain_stderr(stderr, &stderr_tally);
    })
    .map_err(|_| abort("stderr_thread"))?;
    let dog = {
        let watch = Arc::clone(&watch);
        let kill = kill.clone();
        let process = Arc::clone(&process);
        let windows = setup.platform == Platform::Windows;
        spawn_named("clairmap-worker-watchdog", move || {
            let hung = || platform::hung_wer_fault(&lock_process(&process), WER_HUNG_AFTER);
            let end = || {
                let _ = platform::reap_wer_fault(&lock_process(&process));
            };
            let wer = windows.then_some(WerHooks {
                hung: &hung,
                end: &end,
            });
            watch.run(&|| kill.kill(), wer);
        })
        .map_err(|_| abort("watchdog_thread"))?
    };
    let session = Session {
        slot: args.slot,
        kind: args.kind.clone(),
        spec,
        shared: Arc::clone(shared),
        events: args.events,
        process,
        kill: kill.clone(),
        watch: Arc::clone(&watch),
        tally,
        reader: Some(FrameReader::new(ChannelReader::new(input_rx))),
        stdin: Some(pipes.stdin),
        writer_thread: None,
        pump: Some(pump),
        stderr: Some(stderr),
        watchdog: Some(dog),
        reject_below_minimum: args.reject_below_minimum,
        structure: args.structure,
        phase: Phase::Starting,
        level: None,
        ended: false,
    };
    // panic 不出线程：`Session` 的 `Drop` 在展开时收尾并发结束事件（见模块文档）。
    let thread = spawn_named("clairmap-worker", move || {
        let _ = panic::catch_unwind(AssertUnwindSafe(move || session.run()));
    })
    .map_err(|_| abort("session_thread"))?;
    Ok(WorkerHandle {
        commands: input_tx,
        kill,
        thread: Some(thread),
    })
}

/// 一个 worker 的会话线程。
struct Session {
    slot: u64,
    kind: WorkerKind,
    spec: KindSpec,
    shared: Arc<RunShared>,
    events: Sender<Event>,
    process: Arc<Mutex<Sandboxed>>,
    kill: KillHandle,
    watch: Arc<Watch>,
    tally: Arc<StderrTally>,
    reader: Option<FrameReader<ChannelReader>>,
    stdin: Option<File>,
    writer_thread: Option<JoinHandle<()>>,
    pump: Option<JoinHandle<()>>,
    stderr: Option<JoinHandle<()>>,
    watchdog: Option<JoinHandle<()>>,
    reject_below_minimum: bool,
    structure: bool,
    /// 走到了哪一步：`Drop` 守卫据此选结束事件。
    phase: Phase,
    /// `hello` 与读回通过后的实际等级。
    level: Option<LevelOutcome>,
    /// 结束事件已经发出（或按设计不发）：`Drop` 守卫不再做事。
    ended: bool,
}

/// 会话线程走到的阶段（规范第 8.4 节的状态机，粗分）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Starting,
    Idle,
    Task,
    Probe,
    Stopping,
}

/// 进程结束之后的观察（`settle` 的结果）。
struct Settled {
    exit: Option<ExitInfo>,
    memory_hit: bool,
    cpu_hit: bool,
}

impl Session {
    fn run(mut self) {
        let event = match self.start() {
            Err(failure) => {
                self.kill.kill();
                Event::Gone {
                    slot: self.slot,
                    failure,
                }
            }
            Ok(level) => {
                self.level = Some(level.clone());
                let ready = Event::Ready {
                    slot: self.slot,
                    level: level.clone(),
                };
                if self.events.send(ready).is_err() {
                    // broker 已不在：没有人收结束事件。
                    self.ended = true;
                    self.kill.kill();
                    self.cleanup();
                    return;
                }
                self.phase = Phase::Idle;
                let command = self.reader.as_mut().and_then(|reader| {
                    let channel: &mut ChannelReader = reader.get_mut();
                    channel.next_command()
                });
                match command {
                    Some(Command::Task(order)) => {
                        self.phase = Phase::Task;
                        #[cfg(test)]
                        if matches!(self.fault(), Some(SessionFault::Silent)) {
                            self.ended = true;
                            self.cleanup();
                            return;
                        }
                        Event::Finished {
                            slot: self.slot,
                            report: Box::new(self.task(&order, &level)),
                        }
                    }
                    Some(Command::Probe(roots)) => {
                        self.phase = Phase::Probe;
                        Event::Probed {
                            slot: self.slot,
                            result: self.probe(&roots),
                        }
                    }
                    Some(Command::Stop) => {
                        self.phase = Phase::Stopping;
                        Event::Gone {
                            slot: self.slot,
                            failure: StartFailure::Stopped,
                        }
                    }
                    None => {
                        self.kill.kill();
                        Event::Gone {
                            slot: self.slot,
                            failure: StartFailure::IdleViolation,
                        }
                    }
                }
            }
        };
        self.cleanup();
        self.ended = true;
        let _ = self.events.send(event);
    }

    /// 测试：注入给这个种类的故障。
    #[cfg(test)]
    fn fault(&self) -> Option<&SessionFault> {
        self.shared
            .setup
            .fault
            .as_ref()
            .filter(|(kind, _)| *kind == self.kind)
            .map(|(_, fault)| fault)
    }

    /// `Drop` 守卫的结束事件：按走到的阶段选，只有固定的枚举与计数，不含 worker 发来的任何内容。
    fn guard_event(&self) -> Event {
        let slot = self.slot;
        match self.phase {
            Phase::Starting => Event::Gone {
                slot,
                failure: StartFailure::Hello(HelloProblem::Other),
            },
            Phase::Idle => Event::Gone {
                slot,
                failure: StartFailure::IdleViolation,
            },
            Phase::Stopping => Event::Gone {
                slot,
                failure: StartFailure::Stopped,
            },
            Phase::Probe => Event::Probed {
                slot,
                result: Err(()),
            },
            Phase::Task => {
                let exit = lock_process(&self.process)
                    .wait_timeout(Duration::ZERO)
                    .ok()
                    .flatten();
                let mut outcome = AttemptOutcome::bare(
                    clairmap_contracts::worker::AttemptResult::Failed,
                    Some(Reason::Internal),
                );
                outcome.level = self.level.as_ref().map(LevelOutcome::assessment);
                outcome.worker_kind = Some(self.kind.clone());
                outcome.worker_version = Some(WORKER_VERSION.to_owned());
                outcome.stderr_bytes = self.tally.bytes();
                outcome.exit = Some(attempt_exit(exit));
                Event::Finished {
                    slot,
                    report: Box::new(TaskReport {
                        password_index: None,
                        outcome,
                        ir: None,
                        children: Vec::new(),
                        redirect_to: None,
                        net_basis: self.level.as_ref().and_then(|level| level.net_basis),
                        classified: None,
                        held: 0,
                    }),
                }
            }
        }
    }

    /// `starting`：`hello`、外部读回、等级判定（规范第 7.2 节）。
    fn start(&mut self) -> Result<LevelOutcome, StartFailure> {
        let timing = self.shared.setup.timing;
        #[cfg(test)]
        if let Some(SessionFault::SlowHello(delay)) = self.fault() {
            thread::sleep(*delay);
        }
        self.watch.arm(Fired::Hello, timing.hello);
        let hello = self.read_hello();
        let _ = self.watch.disarm();
        let hello = match hello {
            Ok(hello) => hello,
            Err(failure) => {
                // 标准输出结束：多半是自检失败退出，等它退出看退出码；其余直接强杀。
                let grace = if failure == HelloFailure::Closed {
                    timing.closing
                } else {
                    Duration::ZERO
                };
                let exit = self.reap(grace);
                return Err(StartFailure::Hello(hello_problem(failure, exit)));
            }
        };
        let readback = lock_process(&self.process).readback();
        let level = self
            .shared
            .setup
            .actual_level(&self.spec, &readback, &hello);
        if !level.readback_consistent {
            return Err(StartFailure::ReadbackMismatch(level));
        }
        if self.reject_below_minimum && level.below_minimum {
            return Err(StartFailure::BelowMinimum(level));
        }
        let pending = self
            .reader
            .as_mut()
            .is_none_or(|reader| reader.get_mut().has_pending());
        if pending {
            return Err(StartFailure::IdleViolation);
        }
        Ok(level)
    }

    fn read_hello(&mut self) -> Result<Hello, HelloFailure> {
        let Some(reader) = self.reader.as_mut() else {
            return Err(HelloFailure::Closed);
        };
        let expect = HelloExpect {
            kind: &self.kind,
            version: WORKER_VERSION,
            platform: self.shared.setup.platform,
        };
        #[cfg(any(test, feature = "test-support"))]
        if self.shared.setup.mode == LaunchMode::Unconfined {
            return unconfined::receive_hello(reader, &expect);
        }
        receive_hello(reader, &expect)
    }

    /// 开写线程，返回写端；丢掉写端即关闭标准输入。
    fn open_writer(&mut self) -> FrameWriter<ChannelWriter> {
        let tx = self.stdin.take().and_then(|stdin| {
            let (tx, rx) = mpsc::sync_channel(WRITE_DEPTH);
            let thread = spawn_named("clairmap-worker-in", move || write_loop(stdin, rx)).ok()?;
            self.writer_thread = Some(thread);
            Some(tx)
        });
        FrameWriter::new(ChannelWriter::new(tx))
    }

    /// `working` 起到进程回收（规范第 8.4–8.9 节）。
    fn task(&mut self, order: &TaskOrder, level: &LevelOutcome) -> TaskReport {
        let shared = Arc::clone(&self.shared);
        let watch = Arc::clone(&self.watch);
        let spec = self.spec.clone();
        let timing = shared.setup.timing;
        let mut writer = self.open_writer();
        let mut ctx = TaskContext {
            task_id: &order.task_id,
            input_sha256: order.input_sha256,
            input_len: order.input_len,
            format_hint: order.format_hint.as_deref(),
            declared_extension: order.declared_extension.as_deref(),
            limits: order.limits,
            container: spec.container,
            structure: self.structure,
            parsers: &spec.parsers,
            // 组装点：会话按下标核对 done.password_index，并把口令写进 task 控制帧。
            passwords: &order.passwords,
            ocr: order.ocr,
            planner: None,
            yara: order.yara.as_ref(),
        };
        let mut input = ProxyInput {
            slot: self.slot,
            block_size: order.block_size,
            events: self.events.clone(),
        };
        let mut stager = ProxyStager {
            slot: self.slot,
            events: self.events.clone(),
            space: &shared.space,
            reserved: None,
        };
        let slot = self.slot;
        let events = self.events.clone();
        let mut sink = BudgetedSink::new(
            StagingIrSink::new(
                IR_MEMORY_BUDGET,
                Box::new(move || {
                    Ok(Box::new(IrSpillProxy {
                        slot,
                        events: events.clone(),
                    }) as Box<dyn IrSpillBackend>)
                }),
            ),
            &shared.budget,
            watch.killed(),
        );
        self.watch.arm(Fired::Task, order.wall_clock);
        let started = Instant::now();
        // 打开了 OCR 的任务才接受 `ocr-plan`（ADR-0038 D86）。
        let planner = TaskOcr {
            cache: &order.ocr_cache,
            store: order.ocr_store.as_ref(),
            watch: &watch,
            armed: started,
            wall_clock: std::cell::Cell::new(order.wall_clock),
            remaining: std::cell::Cell::new(0),
        };
        if order.ocr.is_some_and(|ocr| ocr.enabled) {
            ctx.planner = Some(&planner);
        }
        #[cfg(test)]
        self.inject_task_fault(&mut stager);
        let mut end = match self.reader.as_mut() {
            Some(reader) => run_task(
                reader,
                &mut writer,
                &ctx,
                &mut input,
                &mut stager,
                &mut sink,
            ),
            None => {
                let mut end = run_task(
                    &mut FrameReader::new(io::empty()),
                    &mut writer,
                    &ctx,
                    &mut input,
                    &mut stager,
                    &mut sink,
                );
                end.fail(Ending::Failed, Reason::Internal);
                end
            }
        };
        // 种类与任务对不上（派给 `yara` 种类却没有规则源码，或别的种类带了）：核心自身的错误，不采用会话的任何结果。
        if (self.kind == WorkerKind::Yara) != order.yara.is_some() {
            end.fail(Ending::Failed, Reason::Internal);
        }
        #[cfg(test)]
        if matches!(self.fault(), Some(SessionFault::ExpireTaskAfterDone)) {
            assert_eq!(end.ending, Ending::Done, "应先校验合格的 done");
            let started = Instant::now();
            self.watch.arm(Fired::Task, Duration::ZERO);
            while !self.watch.killed().load(Ordering::SeqCst) {
                assert!(started.elapsed() < Duration::from_secs(30), "看门狗未触发");
                thread::sleep(Duration::from_millis(10));
            }
        }
        let duration = started.elapsed();
        let fired = self.watch.disarm();
        #[cfg(test)]
        if matches!(self.fault(), Some(SessionFault::ExpireTaskAfterDone)) {
            assert_eq!(fired, Some(Fired::Task), "触发的是任务看门狗");
        }
        // 关闭标准输入（规范第 7.6 节）：写线程写完排队的帧后关闭管道。
        drop(writer);
        let settled = match end.ending {
            Ending::Done => {
                self.watch.arm(Fired::Closing, timing.closing);
                let after = self.reader.as_mut().map_or(AfterClose::Clean, after_close);
                let _ = self.watch.disarm();
                end.settle_after_close(after);
                if end.ending == Ending::Done {
                    // 5 秒内不退出则强杀；结果不变（规范第 7.6 节）。
                    self.settle(timing.closing)
                } else {
                    self.settle(Duration::ZERO)
                }
            }
            // 输出已经结束：多半已经退出，给它一点时间，不退出就强杀。
            Ending::Closed | Ending::Io => self.settle(timing.closing),
            // 会话判定的失败：立即终止。
            Ending::Failed => self.settle(Duration::ZERO),
        };
        if matches!(end.ending, Ending::Closed | Ending::Io) {
            let facts = ExitFacts {
                exit: settled.exit,
                fired,
                memory_hit: settled.memory_hit,
                cpu_hit: settled.cpu_hit,
                abort_signature: self.tally.abort_signature(),
            };
            let ending = end.ending;
            end.fail(ending, exit_reason(&facts));
        }

        // 带 IR 的两种结果（ok、password_required）都把 IR 与子文件交给消费循环（D63 第 3 点）。
        let done = matches!(
            end.outcome.result,
            clairmap_contracts::worker::AttemptResult::Done
                | clairmap_contracts::worker::AttemptResult::Blocked
        );
        let ir = if done {
            std::mem::replace(&mut sink.inner, StagingIrSink::discarded()).into_ir()
        } else {
            None
        };
        let charged = sink.end(ir.is_some());
        drop(sink);
        let held = if ir.is_some() { charged } else { 0 };

        let mut outcome = end.outcome;
        outcome.level = Some(level.assessment());
        outcome.worker_kind = Some(self.kind.clone());
        outcome.worker_version = Some(WORKER_VERSION.to_owned());
        outcome.duration_ms = Some(u64::try_from(duration.as_millis()).unwrap_or(u64::MAX));
        outcome.peak_memory = settled.exit.and_then(|exit| exit.peak_memory);
        outcome.stderr_bytes = self.tally.bytes();
        outcome.exit = Some(attempt_exit(settled.exit));
        let children = if done {
            end.children
                .into_iter()
                .map(|child| (child.object, child.sha256, child.size))
                .collect()
        } else {
            Vec::new()
        };
        TaskReport {
            outcome,
            ir,
            password_index: end.password_index,
            children,
            redirect_to: end.redirect_to,
            net_basis: level.net_basis,
            classified: end.classified,
            held,
        }
    }

    /// `probing` 起到进程回收（规范第 3.8、8.4 节）。
    fn probe(&mut self, roots: &[String]) -> Result<Vec<RootAccess>, ()> {
        let timing = self.shared.setup.timing;
        let mut writer = self.open_writer();
        self.watch.arm(Fired::Probe, timing.probe);
        let result = match self.reader.as_mut() {
            Some(reader) => run_probe(reader, &mut writer, roots).map_err(|_| ()),
            None => Err(()),
        };
        let _ = self.watch.disarm();
        drop(writer);
        let result = match result {
            Ok(results) => {
                self.watch.arm(Fired::Closing, timing.closing);
                let after = self.reader.as_mut().map_or(AfterClose::Clean, after_close);
                let _ = self.watch.disarm();
                if after == AfterClose::Trailing {
                    Err(())
                } else {
                    Ok(results)
                }
            }
            Err(()) => Err(()),
        };
        let grace = if result.is_ok() {
            timing.closing
        } else {
            Duration::ZERO
        };
        let _ = self.settle(grace);
        result
    }

    /// 等它自己退出至多 `grace`，不退出就强杀并回收；然后清理它的 WerFault、收齐标准错误的计数。
    fn settle(&mut self, grace: Duration) -> Settled {
        let exit = self.reap(grace);
        // 先结束挂着的 WerFault（它可能还持有 worker 标准错误的写端），再等排空线程：进程已回收、WerFault 已结束，
        // 写端随之全部关闭，排空线程很快结束。
        let _ = platform::reap_wer_fault(&lock_process(&self.process));
        if let Some(stderr) = self.stderr.take() {
            let _ = stderr.join();
        }
        let process = lock_process(&self.process);
        Settled {
            exit,
            memory_hit: process.memory_limit_hit(),
            cpu_hit: process.cpu_limit_hit(),
        }
    }

    /// 等进程结束至多 `grace`；不结束就强杀，再等至多 [`REAP_AFTER_KILL`]。
    fn reap(&self, grace: Duration) -> Option<ExitInfo> {
        if let Some(exit) = self.wait_for(grace) {
            return Some(exit);
        }
        self.kill.kill();
        self.wait_for(REAP_AFTER_KILL)
    }

    fn wait_for(&self, limit: Duration) -> Option<ExitInfo> {
        let deadline = Instant::now() + limit;
        loop {
            let step = deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(50));
            match lock_process(&self.process).wait_timeout(step) {
                Ok(Some(exit)) => return Some(exit),
                Ok(None) if Instant::now() < deadline => {}
                Ok(None) | Err(_) => return None,
            }
        }
    }

    /// 收尾：确保进程已终止并回收，收齐全部辅助线程。
    fn cleanup(&mut self) {
        self.kill.kill();
        // 先丢掉读端：输出泵若卡在满的通道上，随之退出。
        drop(self.reader.take());
        let _ = self.reap(Duration::ZERO);
        let _ = platform::reap_wer_fault(&lock_process(&self.process));
        drop(self.stdin.take());
        for thread in [
            self.pump.take(),
            self.writer_thread.take(),
            self.stderr.take(),
        ]
        .into_iter()
        .flatten()
        {
            let _ = thread.join();
        }
        self.watch.stop();
        if let Some(dog) = self.watchdog.take() {
            let _ = dog.join();
        }
        let _ = platform::reap_wer_fault(&lock_process(&self.process));
    }

    /// 测试：任务开始之后注入的故障（见 [`SessionFault`]）。
    #[cfg(test)]
    fn inject_task_fault(&self, stager: &mut ProxyStager<'_>) {
        /// 先给几个字节，然后停住，直到看门狗强杀。
        struct Stall<'a> {
            head: &'a [u8],
            killed: &'a AtomicBool,
        }
        impl Read for Stall<'_> {
            fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                if !self.head.is_empty() {
                    let n = out.len().min(self.head.len());
                    out[..n].copy_from_slice(&self.head[..n]);
                    self.head = &self.head[n..];
                    return Ok(n);
                }
                while !self.killed.load(Ordering::SeqCst) {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(io::Error::from(io::ErrorKind::BrokenPipe))
            }
        }

        /// 慢慢给 `left` 个固定字节，每块停一下。
        struct Slow {
            left: u64,
            pause: Duration,
        }
        impl Read for Slow {
            fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                if self.left == 0 {
                    return Ok(0);
                }
                thread::sleep(self.pause);
                let n = out.len().min(PIPE_CHUNK).min(self.left as usize);
                out[..n].fill(b'z');
                self.left -= n as u64;
                Ok(n)
            }
        }

        match self.fault() {
            Some(SessionFault::Panic) => panic!("测试注入的会话 panic"),
            Some(SessionFault::StallChild) => {
                let mut input = Stall {
                    head: b"partial",
                    killed: self.watch.killed(),
                };
                assert!(stager.reserve_space(1024));
                let _ = stager.stage(Some(&[7u8; 32]), 1024, &mut input);
            }
            Some(SessionFault::SlowChild {
                bytes,
                pause,
                staged,
            }) => {
                let content = vec![b'z'; usize::try_from(*bytes).unwrap_or(0)];
                let sha256: [u8; 32] = Sha256::digest(&content).into();
                let mut input = Slow {
                    left: *bytes,
                    pause: *pause,
                };
                assert!(stager.reserve_space(*bytes));
                if stager.stage(Some(&sha256), *bytes, &mut input).is_ok() {
                    staged.store(true, Ordering::SeqCst);
                }
            }
            _ => {}
        }
    }
}

impl Drop for Session {
    /// 守卫：会话线程没有正常发出结束事件就离开（panic 展开）时，停下看门狗、强杀并回收进程、收齐辅助线程，再给 broker
    /// 发一个结束事件（有任务的是 `internal` 的 `Finished`）。只用固定的枚举，不含 worker 发来的任何内容。
    fn drop(&mut self) {
        if self.ended {
            return;
        }
        self.ended = true;
        self.watch.stop();
        self.kill.kill();
        self.cleanup();
        let event = self.guard_event();
        let _ = self.events.send(event);
    }
}

// ======================================================================
// 测试：不施加沙箱的 hello
// ======================================================================

#[cfg(any(test, feature = "test-support"))]
mod unconfined {
    use std::io::Read;

    use clairmap_contracts::worker::{FrameKind, Hello};

    use super::super::frame_io::{FrameReader, ReadError};
    use super::super::session::{HELLO_MAX_BYTES, HelloFailure};
    use super::super::validate::{HelloExpect, HelloReject, check_hello, decode_control};

    /// 用 `launch_unconfined` 启动的测试 worker 如实报告 `locked = false`：其余字段照常校验，只放行这一项。
    /// 返回原样的 `hello`（`locked = false`），等级判定据此与空的读回判 L0。生产构建里没有这条路。
    pub(super) fn receive_hello<R: Read>(
        reader: &mut FrameReader<R>,
        expect: &HelloExpect<'_>,
    ) -> Result<Hello, HelloFailure> {
        let header = reader.read_header(HELLO_MAX_BYTES).map_err(failure)?;
        if header.kind != FrameKind::Hello {
            return Err(HelloFailure::Rejected(HelloReject::Malformed));
        }
        let mut payload = Vec::new();
        reader.read_payload(&mut payload).map_err(failure)?;
        let hello: Hello =
            decode_control(&payload).map_err(|_| HelloFailure::Rejected(HelloReject::Malformed))?;
        let as_locked = Hello {
            locked: true,
            ..hello.clone()
        };
        let encoded = serde_json::to_vec(&as_locked)
            .map_err(|_| HelloFailure::Rejected(HelloReject::Malformed))?;
        check_hello(&encoded, expect).map_err(HelloFailure::Rejected)?;
        Ok(hello)
    }

    fn failure(error: ReadError) -> HelloFailure {
        match error {
            ReadError::Closed | ReadError::Truncated => HelloFailure::Closed,
            ReadError::Io(kind) => HelloFailure::Io(kind),
            _ => HelloFailure::Rejected(HelloReject::Malformed),
        }
    }
}

// ======================================================================
// YARA 的编译检查（切片 8，ADR-0039 D92 第 2 点）
// ======================================================================

/// 编译检查的墙钟时限：编译至多 4 MiB 的规则源码远用不了这么久，敌意的正则由它兜住。
const COMPILE_WALL_CLOCK: Duration = Duration::from_secs(120);

/// 编译检查没有做成：worker 没起来，或会话没有走到合格的 `done`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CompileFailure {
    /// 没起来或没进入空闲。
    Start(StartFailure),
    /// 会话失败（协议违规、超时、worker 异常退出），或 `done` 之前没有收到 `classified`。
    Task,
}

/// 启动一个 `yara` 种类的 worker，发一个 `compile_only` 的分类任务（输入长度 0），收 `classified` 帧：编译错误清单
/// （没有错误时 `errors` 为空）。不取输入、不传子文件、不读对象存储——worker 要是发了 `read` 或 `child`，会话按协议违规结束。
/// 同步完成，全部时限由看门狗兜住。
pub(crate) fn run_compile_only(
    shared: &Arc<RunShared>,
    launcher: &Launcher,
    yara: YaraTask,
) -> Result<Classified, CompileFailure> {
    let kind = WorkerKind::Yara;
    let (events, rx) = mpsc::channel();
    let handle = spawn_worker(
        shared,
        launcher,
        SpawnArgs {
            slot: 0,
            kind: &kind,
            events,
            structure: false,
            reject_below_minimum: true,
        },
    )
    .map_err(CompileFailure::Start)?;
    let timing = shared.setup.timing;
    let limit = timing.hello + timing.closing * 2 + REAP_AFTER_KILL * 3 + COMPILE_WALL_CLOCK;
    let deadline = Instant::now() + limit;
    // 输入是空的：长度 0、SHA-256 取空串的摘要（任务帧的形状要求它是 64 位十六进制）。
    let empty: [u8; 32] = Sha256::digest([]).into();
    let order = TaskOrder {
        task_id: uuid_v7().map_err(|_| CompileFailure::Task)?.to_string(),
        input_sha256: empty,
        input_len: 0,
        format_hint: None,
        declared_extension: None,
        limits: compile_limits(),
        wall_clock: COMPILE_WALL_CLOCK,
        block_size: 1,
        passwords: Vec::new(),
        ocr: None,
        ocr_cache: super::OcrCacheSet::default(),
        ocr_store: None,
        yara: Some(yara),
    };
    let mut result = Err(CompileFailure::Task);
    // `Ready` 只会来一次；任务放进 `Option`，免得在循环里被移动两次。
    let mut order = Some(Box::new(order));
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        match rx.recv_timeout(left) {
            Ok(Event::Ready { .. }) => {
                if let Some(order) = order.take() {
                    let _ = handle.command(Command::Task(order));
                }
            }
            // 这里没有对象存储：取数、暂存与 IR 暂存的请求一律答复“没有”（规范上编译检查也不该有这些请求）。
            Ok(Event::Read { reply, .. }) => {
                let _ = reply.send(Err(VaultError::Missing));
            }
            Ok(Event::Stage { reply, .. }) => {
                let _ = reply.send(Err(VaultError::Missing));
            }
            Ok(Event::IrSpill { reply, .. }) => {
                let _ = reply.send(Err(VaultError::Missing));
            }
            Ok(Event::Staged) => {}
            Ok(Event::Finished { report, .. }) => {
                result = report.classified.ok_or(CompileFailure::Task);
                break;
            }
            Ok(Event::Gone { failure, .. }) => {
                result = Err(CompileFailure::Start(failure));
                break;
            }
            // `yara` 种类只接 `task`，不会发 probe 的结果。
            Ok(Event::Probed { .. }) => {}
            Err(_) => break,
        }
    }
    handle.kill();
    handle.join();
    result
}

/// 编译检查任务的限额：没有输入、没有 IR 与子文件，只有一个小帧要收回（至多 4,096 个下标与错误记录）。
fn compile_limits() -> TaskLimits {
    let max_output = 16 * 1024 * 1024;
    TaskLimits {
        max_blocks: 0,
        max_block_text: 0,
        max_depth: 0,
        max_string: 0,
        max_child_refs: 0,
        max_external_refs: 0,
        max_output,
        output_stop: max_output / 10 * 9,
        max_frame: MAX_FRAME_BYTES,
        max_read: MAX_READ_BYTES,
        read_quota: 0,
        max_children: 0,
        max_child_bytes: 0,
    }
}

/// `rule check` / `rule import` / `rule enable` 的 YARA 编译检查（`super::trial_yara_compile` 的实现）：与试启动相同的
/// 启动函数与沙箱配置，真实的沙箱。只读。
///
/// 没起来（`CompileFailure::Start`）是引擎不可用；起来了而会话失败（`CompileFailure::Task`：超时、超内存、异常退出、
/// 协议违规）是这份规则集在沙箱的限额里编不完——分类时每份文档都会同样失败，所以与编译错误同样处理。
pub(crate) fn trial_compile(
    paths: &ProductPaths<'_>,
    config: &SandboxConfig,
    yara: YaraTask,
) -> Result<Classified, super::CompileTrialError> {
    let (shared, launcher) = trial_setup(paths, config, LaunchMode::Confined, Timing::default())
        .map_err(super::CompileTrialError::Start)?;
    compile_trial(&shared, launcher, yara)
}

fn compile_trial(
    shared: &Arc<RunShared>,
    launcher: Launcher,
    yara: YaraTask,
) -> Result<Classified, super::CompileTrialError> {
    let outcome = run_compile_only(shared, &launcher, yara);
    drop(launcher);
    outcome.map_err(|failure| match failure {
        CompileFailure::Start(failure) => super::CompileTrialError::Start(failure.trial_error()),
        CompileFailure::Task => super::CompileTrialError::Session,
    })
}

/// 测试：同 [`trial_compile`]，`yara` 种类的会话注入 `fault`（例如任务开始后 panic，模拟起来了而会话失败的 worker）。
#[cfg(test)]
pub(crate) fn trial_compile_with_fault(
    paths: &ProductPaths<'_>,
    config: &SandboxConfig,
    yara: YaraTask,
    fault: SessionFault,
) -> Result<Classified, super::CompileTrialError> {
    let (mut shared, launcher) =
        trial_setup(paths, config, LaunchMode::Confined, Timing::default())
            .map_err(super::CompileTrialError::Start)?;
    if let Some(shared) = Arc::get_mut(&mut shared) {
        shared.setup.fault = Some((WorkerKind::Yara, fault));
    }
    compile_trial(&shared, launcher, yara)
}

// ======================================================================
// selfcheck：卷自检与试启动
// ======================================================================

/// 一次 `selfcheck` 的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SelfcheckOutcome {
    /// 这个 worker 的实际等级（外部读回加 `hello`）。
    pub(crate) level: LevelOutcome,
    /// 与根目录清单一一对应；清单为空时为空（没有发 `probe`）。
    pub(crate) roots: Vec<RootAccess>,
}

/// `selfcheck` 没有成功。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SelfcheckFailure {
    /// 没起来或没进入空闲。
    Start(StartFailure),
    /// `probe-result` 超时、不合格、项数不符，或清单不合规。
    Probe(LevelOutcome),
}

/// 启动一个 `selfcheck` 种类（测试可换成只接 `probe` 的测试种类）的 worker：`hello`、外部读回与等级判定；`roots` 不为空时
/// 发一个 `probe`、收 `probe-result`；然后终止（规范第 3.8、7.1、15.2 节）。同步完成，全部时限由看门狗兜住。
pub(crate) fn run_selfcheck(
    shared: &Arc<RunShared>,
    launcher: &Launcher,
    kind: &WorkerKind,
    roots: &[PathBuf],
    reject_below_minimum: bool,
) -> Result<SelfcheckOutcome, SelfcheckFailure> {
    let texts: Option<Vec<String>> = roots
        .iter()
        .map(|root| root.to_str().map(str::to_owned))
        .collect();
    let (events, rx) = mpsc::channel();
    let handle = spawn_worker(
        shared,
        launcher,
        SpawnArgs {
            slot: 0,
            kind,
            events,
            structure: false,
            reject_below_minimum,
        },
    )
    .map_err(SelfcheckFailure::Start)?;
    let timing = shared.setup.timing;
    let limit = timing.hello + timing.probe + timing.closing * 2 + REAP_AFTER_KILL * 3;
    let deadline = Instant::now() + limit;
    let mut level: Option<LevelOutcome> = None;
    let result = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(Event::Ready { level: seen, .. }) => {
                let command = match &texts {
                    Some(texts) if !texts.is_empty() => Command::Probe(texts.clone()),
                    Some(_) => Command::Stop,
                    // 清单里有不是 UTF-8 的路径：发不了 `probe`。
                    None => {
                        handle.stop();
                        break Err(SelfcheckFailure::Probe(seen));
                    }
                };
                level = Some(seen);
                handle.command(command);
            }
            // 自检种类不接 task，不会发 IR 暂存请求；万一发来：按协议违规处理（它不该发）。
            Ok(Event::IrSpill { reply, .. }) => {
                let _ = reply.send(Err(VaultError::Missing));
            }
            Ok(Event::Probed { result, .. }) => {
                let seen = level
                    .take()
                    .unwrap_or_else(|| shared.setup.expected_level());
                break match result {
                    Ok(roots) => Ok(SelfcheckOutcome { level: seen, roots }),
                    Err(()) => Err(SelfcheckFailure::Probe(seen)),
                };
            }
            Ok(Event::Gone {
                failure: StartFailure::Stopped,
                ..
            }) => match level.take() {
                Some(seen) => {
                    break Ok(SelfcheckOutcome {
                        level: seen,
                        roots: Vec::new(),
                    });
                }
                None => break Err(SelfcheckFailure::Start(StartFailure::IdleViolation)),
            },
            Ok(Event::Gone { failure, .. }) => break Err(SelfcheckFailure::Start(failure)),
            // `selfcheck` 不取数、不传子文件、不收任务。
            Ok(
                Event::Read { .. } | Event::Stage { .. } | Event::Staged | Event::Finished { .. },
            ) => {}
            Err(_) => {
                handle.kill();
                break Err(SelfcheckFailure::Start(StartFailure::Hello(
                    HelloProblem::Other,
                )));
            }
        }
    };
    handle.kill();
    handle.join();
    result
}

/// 试启动与编译检查共用的准备（只读，不补登记、不授权、不写任何文件）：worker 可执行文件在不在、静态探测、
/// 机器级设置的读回、运行共享状态与启动线程。
fn trial_setup(
    paths: &ProductPaths<'_>,
    config: &SandboxConfig,
    mode: LaunchMode,
    timing: Timing,
) -> Result<(Arc<RunShared>, Launcher), TrialError> {
    // 先查 worker 在不在：不在就不必读注册表、探测、开启动线程。
    if !super::worker_exe(paths.runtime_dir).is_file() || !paths.runtime_dir.is_dir() {
        return Err(TrialError::WorkerMissing);
    }
    let names = [super::worker_file_name()];
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let wer = if cfg!(windows) {
        platform::wer_exclusion_status(&names).map_or(Observed::Unreadable, Observed::Value)
    } else {
        Observed::Absent
    };
    let mut setup = WorkerSetup::new(
        paths,
        config,
        mode,
        platform::probe(),
        platform::machine_dump_config(&names),
        wer,
    );
    setup.timing = timing;
    let shared = Arc::new(RunShared {
        setup,
        budget: OutputBudget::new(super::pool::OUTPUT_BUDGET),
        space: SpaceGauge::new(paths.data_dir),
    });
    let launcher = Launcher::start().map_err(|_| TrialError::WorkerFailed {
        self_check_code: None,
    })?;
    Ok((shared, launcher))
}

/// `doctor` 的试启动（规范第 15.2 节；`super::trial_launch` 的实现）：只读，不补登记、不授权、不写任何文件。
pub(crate) fn trial(
    paths: &ProductPaths<'_>,
    config: &SandboxConfig,
    probe_roots: &[PathBuf],
    mode: LaunchMode,
    kind: &WorkerKind,
    timing: Timing,
) -> Result<super::TrialOutcome, TrialError> {
    let (shared, launcher) = trial_setup(paths, config, mode, timing)?;
    let outcome = run_selfcheck(&shared, &launcher, kind, probe_roots, false);
    drop(launcher);
    match outcome {
        Ok(outcome) => {
            let net_basis = outcome.level.net_basis.ok_or(TrialError::WorkerFailed {
                self_check_code: None,
            })?;
            Ok(super::TrialOutcome {
                level: outcome.level,
                net_basis,
                roots: outcome.roots,
            })
        }
        Err(SelfcheckFailure::Start(failure)) => Err(failure.trial_error()),
        Err(SelfcheckFailure::Probe(_)) => Err(TrialError::ProbeFailed),
    }
}

#[cfg(test)]
#[path = "worker_tests.rs"]
mod tests;
