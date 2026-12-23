//! 沙箱的核心一侧（broker）：worker 的启动与回收、协议会话、输出校验、等级判定、卷自检（SBX-*；docs/specs/sandbox.md）。
//!
//! 子模块：
//!
//! | 子模块 | 内容 |
//! |---|---|
//! | [`level`] | 等级判定纯函数 [`judge`]（规范第 5.2 节）及其表驱动测试 |
//! | [`frame_io`] | 阻塞地读写帧（先查长度再分配） |
//! | [`session`] | 会话状态机（`hello` → `task` → … → `done`；`selfcheck` 的 `probe`） |
//! | [`validate`] | 逐帧校验、身份字段以核心为准、累计限额与子文件预算 |
//! | [`pool`] | 预启动池、并发、看门狗；[`Dispatcher`] 的真实现 |
//! | [`worker`] | 单个 worker 的线程、外部读回、结束与回收 |
//! | [`volumes`] | 没有访问控制的卷的判定（Windows） |
//!
//! 边界（本文件定义，改签名要经主会话）：
//!
//! - [`Dispatcher`]：消费循环（`modules/parse`）与 broker 之间的接口。消费循环的测试用进程内的假实现驱动，[`pool`] 给真实现。
//! - [`AttemptOutcome`]：一次尝试的结果，装得下 `job_attempt` 一行由核心测量与判定的全部列；`infra::jobs::finish` 据此写库。
//! - [`trial_launch`]：`doctor` 的试启动与消费运行开始时的卷自检共用（规范第 3.8、15.2 节）。
//!
//! 安全约束：worker 的进程只经 `clairmap_platform::sandbox::launch` 创建（`cargo xtask arch` 检查调用点只在本目录）；
//! 核心不直接创建子进程；来自 worker 的字节不进错误信息与日志；进尝试记录、审计与结果数据的只有枚举与有界整数。
//!
//! 布局（规范第 3.3 节；主会话 2026-12-02 裁决）：程序目录是 `clairmap` 可执行文件所在的目录；运行时目录是程序目录下的
//! `runtime` 子目录（[`RUNTIME_SUBDIR`]），worker 可执行文件 [`worker_exe`] 就在运行时目录里。运行时目录是 worker 的工作
//! 目录与读白名单，Windows 上只给它授运行时 capability [`RUNTIME_CAPABILITY`] 与 Users 读权限（安装器或 `clairmap init`
//! 授予，核心只读回），不授给程序目录。

pub(crate) mod frame_io;
pub(crate) mod level;
pub(crate) mod ocr;
pub(crate) mod parsers;
pub(crate) mod pool;
pub(crate) mod session;
pub(crate) mod validate;
pub(crate) mod volumes;
pub(crate) mod worker;

use std::fmt;
use std::path::{Path, PathBuf};
use std::task::Poll;
use std::time::{Duration, Instant};

use clairmap_contracts::config::{SandboxConfig, SandboxLevel};
use clairmap_contracts::ir::{ChildRef, ParserInfo, QualityFlag};
use clairmap_contracts::system::{LevelAssessment, ProductLocation, VolumeCheck};
use zeroize::Zeroizing;

use clairmap_contracts::worker::{
    AttemptResult, Classified, DoneStats, DoneWarnings, MagicFamily, Missing, NetBasis, Reason,
    RootAccess, TaskLimits, WorkerKind, YaraTask, yara_task_fits_frame, yara_task_is_valid,
};

pub(crate) use self::level::{LevelInput, LevelOutcome, judge};
pub(crate) use self::ocr::{OcrCacheEntry, OcrCacheSet, OcrStore};
use crate::infra::ids::HmacIds;
use crate::infra::sandbox::validate::{AcceptedBlock, AcceptedExternalRef, AcceptedHead};
use crate::infra::vault::{RangedObject, StagedObject, Vault, VaultError};

// ======================================================================
// 产品位置与运行参数
// ======================================================================

/// 运行时目录：程序目录下的这个子目录（规范第 3.3 节）。
pub(crate) const RUNTIME_SUBDIR: &str = "runtime";

/// Windows 的运行时 capability 的名字：由它推导 capability SID。`runtime` 子目录的授权（安装器、`clairmap init`）、读回
/// （`doctor`、消费运行）与 lowbox 令牌必须用同一个名字。
pub(crate) const RUNTIME_CAPABILITY: &str = "clairmapRuntime";

/// Windows 的容器名前缀：平台层在后面加 128 位随机数，每个 worker 一个独立的容器 SID。
pub(crate) const CONTAINER_PREFIX: &str = "clairmap";

/// worker 可执行文件的文件名（Windows 加 `.exe`）：也是 WER 排除登记与 LocalDumps 检查用的名字（规范第 3.6、15.1 节）。
pub(crate) fn worker_file_name() -> String {
    format!(
        "{}{}",
        crate::product::WORKER_BIN_NAME,
        std::env::consts::EXE_SUFFIX
    )
}

/// 运行时目录里的 worker 可执行文件。
pub(crate) fn worker_exe(runtime_dir: &Path) -> PathBuf {
    runtime_dir.join(worker_file_name())
}

/// 平台层的缓解策略传法 → 契约的取值（`doctor` 报告的探测字段）：平台层的 `Double` 即契约的 `Dual`。
pub(crate) const fn mitigation_form(
    form: clairmap_platform::sandbox::MitigationForm,
) -> clairmap_contracts::system::MitigationForm {
    match form {
        clairmap_platform::sandbox::MitigationForm::Single => {
            clairmap_contracts::system::MitigationForm::Single
        }
        clairmap_platform::sandbox::MitigationForm::Double => {
            clairmap_contracts::system::MitigationForm::Dual
        }
    }
}

/// 产品自己的四处位置（规范第 3.3、3.8 节）：白名单检查、卷自检与 worker 启动共用。由调用方解析好后传入，本模块不自行查找。
#[derive(Debug, Clone, Copy)]
pub(crate) struct ProductPaths<'a> {
    /// 程序目录：`clairmap` 可执行文件所在的目录（[`ProductLocation::Program`]）。
    pub(crate) program_dir: &'a Path,
    /// 运行时目录：程序目录下的 `runtime` 子目录，含 worker 可执行文件（[`worker_exe`]）；它就是 worker 的工作目录与读白名单
    /// （[`ProductLocation::Runtime`]）。与数据目录、密钥目录、项目目录互不包含。
    pub(crate) runtime_dir: &'a Path,
    /// 数据目录（[`ProductLocation::Data`]）。
    pub(crate) data_dir: &'a Path,
    /// 密钥目录（[`ProductLocation::Key`]）。
    pub(crate) key_dir: &'a Path,
}

/// 程序目录与运行时目录：由当前可执行文件的位置推出（[`install_dirs`]）。命令层（解析命令、`doctor`）取到后配上数据目录与
/// 密钥目录，组成 [`ProductPaths`]。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InstallDirs {
    /// 程序目录：当前可执行文件所在的目录。
    pub(crate) program_dir: PathBuf,
    /// 运行时目录：程序目录下的 `runtime` 子目录，worker 可执行文件在里面。
    pub(crate) runtime_dir: PathBuf,
}

impl InstallDirs {
    /// 配上数据目录与密钥目录，得到四处产品位置。
    pub(crate) fn paths<'a>(&'a self, data_dir: &'a Path, key_dir: &'a Path) -> ProductPaths<'a> {
        ProductPaths {
            program_dir: &self.program_dir,
            runtime_dir: &self.runtime_dir,
            data_dir,
            key_dir,
        }
    }
}

/// 程序目录与运行时目录在哪里（规范第 3.3 节）：程序目录是当前可执行文件所在的目录，运行时目录是它下面的 `runtime`
/// 子目录（worker 可执行文件在运行时目录里）。不核对文件在不在：缺失由 `prepare` 与试启动报 `WorkerMissing`。失败（取不到当前可执行文件的位置）时错误里不含路径（SEC-006）。
pub(crate) fn install_dirs() -> std::io::Result<InstallDirs> {
    let exe = std::env::current_exe().map_err(|error| std::io::Error::from(error.kind()))?;
    let dir = exe
        .parent()
        .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
    Ok(InstallDirs {
        program_dir: dir.to_path_buf(),
        runtime_dir: dir.join(RUNTIME_SUBDIR),
    })
}

/// 一次消费运行开始时交给 broker 的上下文（[`Dispatcher::prepare`]；规范第 14.2 节第 4、5 步）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct RunContext<'a> {
    /// 产品位置。
    pub(crate) paths: ProductPaths<'a>,
    /// 本次运行的项目目录：白名单与它互不包含（规范第 3.3 节）。
    pub(crate) project_dir: &'a Path,
    /// 生效的沙箱配置（`sandbox.*`，本机层面：缺省 → 全局文件 → 环境变量；`min_level` 只认全局文件）。
    pub(crate) config: &'a SandboxConfig,
    /// 本次运行的 OCR 设置（ADR-0037 D74、D77，切片 6）：只用于 `image` 种类的任务（`task.ocr`）。
    pub(crate) ocr: OcrRun,
}

/// 一次消费运行的 OCR 设置：`ocr.enabled` 与命令的 `--no-ocr` 合起来的开关，以及 `ocr.threads`（0 为自动）。broker 在
/// `prepare` 时按生效的 worker 并发数把线程数算定，给每个 `image` 任务的 `task.ocr`（ADR-0037 D74 第 2 点）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OcrRun {
    /// 是否做 OCR。
    pub(crate) enabled: bool,
    /// `ocr.threads` 的生效值（0 为自动）。
    pub(crate) threads: u32,
}

impl Default for OcrRun {
    fn default() -> Self {
        Self {
            enabled: true,
            threads: 0,
        }
    }
}

/// [`Dispatcher::prepare`] 成功的结果：可以开始取任务。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Prepared {
    /// 预计等级：静态探测加机器级设置的读回（规范第 5.3 节），不低于最低等级（否则是 [`RunAbort`]）。
    /// 进 `parse` begin 事件的 `expected_level` 与各缺失项标志。
    pub(crate) expected: LevelOutcome,
    /// 生效的并发数：`sandbox.workers`，为 0 时按自动规则在此刻算出（至少 1）。
    pub(crate) workers: u32,
    /// Windows：沙箱挡不住、但不是产品位置所在的卷（规范第 3.8 节规则 1：只提醒）。路径与文件系统名进结果数据的
    /// `exposed_volumes` 与一次性提示，**不进审计**（审计只记个数）。Linux 恒为空。
    pub(crate) exposed_volumes: Vec<VolumeCheck>,
    /// Windows：第二次卷自检（另插着的卷）没有答复的根数；不为 0 时提醒里说明“有卷未能检查”。
    pub(crate) unchecked_roots: u32,
    /// 要检查的根目录超过 256 项，超出的部分没有检查。
    pub(crate) volume_list_truncated: bool,
    /// Windows：本次运行开始时发现当前用户缺少 WER 排除登记并已自动补上（规范第 15.1 节）。
    pub(crate) wer_registered: bool,
}

/// [`Dispatcher::prepare`] 失败：本次运行不取任何任务，任务留在 `queued`（规范第 14.2 节）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RunAbort {
    /// 运行级原因：[`Reason::SandboxUnavailable`]、[`Reason::LocationUnprotected`]、[`Reason::WorkerUnavailable`] 之一
    /// （[`Reason::is_run_level`]）。命令层的错误码都是 `SANDBOX_UNAVAILABLE`。
    pub(crate) reason: Reason,
    /// 具体是哪一种情形（一次性提示、错误提示与 `doctor` 的说法据此选择固定文字）。
    pub(crate) cause: AbortCause,
    /// 中止前已算出的预计等级：`parse` failed 事件的 `sandbox_level` 与各缺失项标志（还没有 worker 时为预计）；还没算出为 `None`。
    pub(crate) expected: Option<LevelOutcome>,
    /// 原因为 [`Reason::LocationUnprotected`] 时命中的产品位置（逐项列出，规范第 3.8 节“拒绝”）；其余原因为空。
    /// 审计只记 `loc_program`、`loc_runtime`、`loc_data`、`loc_key` 四个布尔标志，不记路径与盘符。
    pub(crate) unprotected: Vec<UnprotectedLocation>,
}

/// 运行中止的具体情形（规范第 3.3、3.8、5.4、14.2、15.1 节）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum AbortCause {
    /// 预计等级低于最低等级（`sandbox_unavailable`）。
    BelowMinimum,
    /// 白名单与数据目录、密钥目录、项目目录互相包含，或路径上有链接、联接点、重解析点（`sandbox_unavailable`）。
    WhitelistOverlap,
    /// `runtime` 子目录的授权读回不过（Windows：缺少运行时 capability 或 Users 的读权限；`sandbox_unavailable`，
    /// 提示运行 `clairmap init` 修复，程序在需要管理员权限的位置时以管理员身份运行）。
    RuntimeAcl,
    /// Windows：WER 排除登记缺失且自动补登记失败（D 拿不到；`sandbox_unavailable`，提示运行 `clairmap init`）。
    WerExclusionUnavailable,
    /// 外部读回不一致（`sandbox_unavailable`）。
    ReadbackMismatch,
    /// 网络自检不过（worker 以 `NET_CHECK_FAILED` 退出；`n` 缺失，`sandbox_unavailable`，最低等级 L0 也挽回不了）。
    NetCheckFailed,
    /// 卷自检本身失败：自检进程起不来、读回不一致、`probe-result` 不合 Schema 或项数不符（`sandbox_unavailable`）。
    VolumeCheckFailed,
    /// 产品自己的位置在沙箱挡不住的卷上（`location_unprotected`）。
    LocationUnprotected,
    /// worker 可执行文件或 `runtime` 子目录缺失（`worker_unavailable`）。
    WorkerMissing,
    /// worker 起不来：`hello` 超时、不合 Schema、版本或种类不符，或以其他自检退出码退出（`worker_unavailable`）。
    WorkerFailed,
    /// 本平台或本构建没有沙箱启动（macOS 在 M1；`sandbox_unavailable`）。
    Unsupported,
}

/// 在沙箱挡不住的卷上的一处产品位置（规范第 3.8 节规则 2）。路径只进错误提示与 `doctor`，不进审计。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UnprotectedLocation {
    /// 哪一处位置。
    pub(crate) location: ProductLocation,
    /// 该位置的路径（产品自己知道的路径，不是资料路径）。
    pub(crate) path: PathBuf,
    /// 所在卷的根（盘符根、挂载路径、卷 GUID 路径或网络共享的根）。
    pub(crate) volume_root: PathBuf,
    /// 文件系统名（如 `FAT32`）；取不到为 `None`。
    pub(crate) file_system: Option<String>,
}

// ======================================================================
// 任务的派发与结果
// ======================================================================

/// 交给 broker 的一个任务（[`Dispatcher::submit`]）。全部字段由核心从库里的记录与配置算出，不含文件名与路径。
///
/// 不实现 `Debug`：含明文的 SHA-256（明文哈希只存在于加密库里）。
pub(crate) struct Dispatch<'v> {
    /// 任务 ID（`job_task.task_id`，UUIDv7）；即 `worker.task.task_id`，也是 [`Completion::task_id`]。
    pub(crate) task_id: String,
    /// 交给哪个 worker 种类：核心按魔数族与种类登记选定；改派时是改派目标的种类（规范第 7.5 节）。
    pub(crate) worker_kind: WorkerKind,
    /// 输入对象，已按范围打开（规范第 9 节：每个任务开始时打开一次，持有到结束）。打开失败的任务不派发，直接记 `integrity`。
    pub(crate) input: RangedObject<'v>,
    /// 输入明文的 SHA-256（库里的记录）：`worker.task.input_sha256` 与 `ir-head.sha256` 的核对值。
    pub(crate) input_sha256: [u8; 32],
    /// 输入明文的字节数（库里的记录）：`worker.task.input_len`，取数越界检查与 `ir-head.size` 的核对值。
    pub(crate) input_len: u64,
    /// 声明的扩展名：核心规范化后的小写 ASCII 字母与数字，至多 16 个字符（`worker.task.format_hint`）；没有为 `None`。
    pub(crate) format_hint: Option<String>,
    /// 文件名里真实的扩展名（D201）：只在核心一侧用，填 `ir-head` 的声明扩展名；不发给 worker。没有用户指定时与 `format_hint` 相同。
    pub(crate) declared_extension: Option<String>,
    /// 本任务的限额（`worker.task.limits`，规范第 6.2、8.5 节）：消费循环按配置、固定值与子文件预算（单任务与整棵树的剩余额度）算好。
    pub(crate) limits: TaskLimits,
    /// 本任务的墙钟时限：`sandbox.timeout_secs` + 输入每 MiB 1 秒，总上限 4 小时。从发出 `task` 起算，到收到 `done` 止。
    pub(crate) wall_clock: Duration,
    /// 容器层数（`job_task.depth`）：为 8 时 `limits.max_children` 为 0（规范第 10 节）。broker 不用它：层数限制已折进
    /// `limits`（消费循环算好）。
    #[allow(dead_code, reason = "层数限制已折进 limits；保留给切片 5 的容器展开")]
    pub(crate) depth: u32,
    /// 子文件的去处：暂存进本项目的对象存储（[`Vault::stage_stream`]），成功提交时才发布。
    pub(crate) vault: &'v Vault,
    /// 子文件的对象 ID：`HMAC(项目 ID 密钥, 子文件明文的 SHA-256)`。
    pub(crate) ids: &'v HmacIds,
    /// 候选口令（`task.passwords`，ADR-0036 D63 第 1 点）：本项目口令本里的条目，至多 32 个，每条在 [`Zeroizing`] 里；
    /// 只在容器类种类且有口令时非空（消费循环构造派发时从口令本取；切片 5 第 0 步恒为空）。
    pub(crate) passwords: Vec<Zeroizing<String>>,
    /// 本文档的 OCR 缓存（ADR-0038 D86 第 3 点）：消费循环派发前按文档从 `prs_ocr_cache` 读出（只读当前 OCR 配置标识的行）；
    /// worker 发 `ocr-plan` 时会话据此答复。不做 OCR 的种类与没有缓存的文档为空。
    pub(crate) ocr_cache: OcrCacheSet,
    /// 写 OCR 缓存的通道（D86 第 4 点）：会话把收齐的识别结果边收边交给消费循环写库。不做 OCR 的种类为 `None`。
    pub(crate) ocr_store: Option<OcrStore>,
    /// YARA 规则源码清单（`task.yara`，ADR-0039 D92）：只给 `yara` 种类的分类任务；别的种类与解析任务为 `None`。
    /// 派给 `yara` 种类而没有它（或别的种类带了它）是核心自身的错误，任务以 `internal` 结束。
    pub(crate) yara: Option<YaraTask>,
}

/// 墙钟时限的总上限：4 小时（规范第 6.2 节）。扫描件按未命中的图片延长时限后也不超过它（ADR-0038 D86 第 2 点）。
pub(crate) const WALL_CLOCK_CAP: Duration = Duration::from_secs(4 * 60 * 60);

/// 每完成一个现场识别的图片（页）续期的墙钟时限（ADR-0038 D86 第 2 点，暂定值，验收时按实测的每页耗时校正）。
pub(crate) const OCR_EXTEND_PER_ITEM: Duration = Duration::from_secs(30);

/// [`Dispatcher::submit`] 被拒：没有空闲的 worker 也不能再启动新的（已达 `sandbox.workers`）。原样交还任务（装箱，免得
/// `Result` 的错误一侧过大），调用方先取结果再重交。
pub(crate) struct Busy<'v>(pub(crate) Box<Dispatch<'v>>);

/// 一个任务结束（[`Dispatcher::next`]）。
///
/// 不实现 `Debug`：`staged` 里有明文的 IR。
pub(crate) struct Completion<'v> {
    /// 任务 ID（与 [`Dispatch::task_id`] 相同）。
    pub(crate) task_id: String,
    /// 本次尝试的结果（写进 `job_attempt` 的那一行）。
    pub(crate) outcome: AttemptOutcome,
    /// 暂存的结果：只在 `outcome.result` 为 [`AttemptResult::Done`] 或 [`AttemptResult::Blocked`]（`password_required`，
    /// 切片 5 起保留 IR 与子文件）时不为空；其余情形为空（暂存已删除）。
    pub(crate) staged: StagedResult<'v>,
    /// `done.status = redirect` 时 worker 报告的魔数族（`outcome.result` 为 [`AttemptResult::Redirected`]）；`unsupported` 时是
    /// 容器内细分后认出的族。是否允许改派（每个任务至多 1 次、目标种类已登记）由消费循环决定；不允许时按 `unsupported` 结束。
    pub(crate) redirect_to: Option<MagicFamily>,
    /// 这个 worker 的 N 的依据（`hello.net_check`）：消费运行取各 worker 里最弱的一个进 done 事件（`filter` 弱于 `driver`）。
    /// 还没有 worker（如启动前就失败）为 `None`。
    pub(crate) net_basis: Option<NetBasis>,
    /// `done.password_index`（已核对不越界）：可用的候选口令在 `task.passwords` 里的下标；消费循环在提交的写事务里给口令本
    /// 那一条记一次成功（`modules::parse::passwords::note_password_success`）。
    pub(crate) password_index: Option<u32>,
    /// 分类任务收到的 `classified` 帧（ADR-0039 D92）：下标与行号已核对。编译有错时 `outcome` 是失败（`yara_compile`），
    /// 错误清单照样带回；失败、超时、协议违规时为空。解析任务恒为 `None`。
    pub(crate) classified: Option<Classified>,
}

/// 暂存的解析结果（规范第 12.3、12.4、8.8 节；ADR-0035 D54 第 3、4 点）：任务成功并条件提交成功时才落库与发布；
/// 丢弃即删除加密暂存文件与子文件的暂存。
///
/// 不实现 `Debug`：IR 含明文。
pub(crate) struct StagedResult<'v> {
    /// 校验通过的 IR（不再是整份 [`Document`]：块在 [`StagedBlocks`] 里，小文档留内存、大文档溢出到加密暂存文件）。
    /// 只在 `outcome.result` 为 [`AttemptResult::Done`] 时不为空。
    pub(crate) ir: Option<StagedIr<'v>>,
    /// 暂存的子文件，按 `child` 帧的到达顺序（`index` 从 0 连续），与 IR 的子文件引用一一对应。
    pub(crate) children: Vec<StagedChild<'v>>,
}

impl StagedResult<'_> {
    /// 空的结果（失败、`unsupported`、`blocked`、改派、中断）。
    pub(crate) fn empty() -> Self {
        Self {
            ir: None,
            children: Vec::new(),
        }
    }
}

/// 暂存的 IR（D54 第 3 点）：文档头、质量标记、块、子文件引用与外部引用。身份字段取自核心的记录，块 ID 已由核心按到达顺序
/// 计算（规范第 11.3 节）。由 `validate::StagingIrSink`（[`IrSink`] 的新实现）在 broker 的会话线程上逐块填充，
/// 在任务记 `done` 的写事务里由 `modules::parse` 经 `Lane::commit` 读出并写进 `prs_block` 等表。
///
/// 不实现 `Debug`。
pub(crate) struct StagedIr<'v> {
    /// 文档头（`ir-head`，已校验）。
    pub(crate) head: AcceptedHead,
    /// 质量标记（`done.quality`）。
    pub(crate) quality: Vec<QualityFlag>,
    /// `done.stats`：块数与略去量（写进结果行；`blocks` 应等于 `blocks.len()`，`external_refs` 应等于 `external_refs.len()`）。
    pub(crate) stats: DoneStats,
    /// 块：小文档在内存，超过内存上限后全部在加密暂存文件里（已溢出时内存里不再保留块）。
    pub(crate) blocks: StagedBlocks<'v>,
    /// 子文件引用（`ir-refs.children`），与 `child` 帧一一对应。切片 5 发布子文件时读；现在只有测试核对。
    #[cfg_attr(
        not(test),
        allow(
            dead_code,
            reason = "子文件引用随切片 5 发布子文件时读取；现在只有测试核对"
        )
    )]
    pub(crate) children: Vec<ChildRef>,
    /// 外部引用（`ir-refs.external_refs`），`block` 是到达序号。
    pub(crate) external_refs: Vec<AcceptedExternalRef>,
}

impl StagedIr<'_> {
    /// 已接受的块数（内存与暂存文件合计）。
    #[cfg_attr(not(test), allow(dead_code, reason = "测试核对块数"))]
    pub(crate) fn block_count(&self) -> u32 {
        self.blocks.len()
    }

    /// 落库时按到达顺序遍历块。内存里的块在遍历时移出（不拷贝明文，遍历后 `blocks` 为空）；暂存文件里的逐条解密读出
    /// （读失败给出 [`Reason::Integrity`]，本次结果放弃）。
    /// 每块是一个序列化的 [`AcceptedBlock`]（`serde_json` 行，解密后才反序列化；内容不可信但已由核心校验过形状）。
    pub(crate) fn iter_blocks(&mut self) -> Result<BlockIter<'_>, Reason> {
        self.blocks.iter()
    }
}

/// 暂存的块：内存，或已溢出到加密暂存文件。
pub(crate) enum StagedBlocks<'v> {
    /// 内存里的块（估算字节数不超过 [`StagingIrSink::MEMORY_BUDGET`]）。
    Memory(Vec<AcceptedBlock>),
    /// 已溢出：全部块都在对象存储暂存区的加密文件里（每次运行一把只在内存里的随机密钥，crypto.md 已列的分块 AEAD）；
    /// 丢弃即删除（`Drop`）。进程被杀时密钥随之消失，残留的密文由下一次运行开始时的清扫删掉。
    Spilled(IrSpill<'v>),
}

impl StagedBlocks<'_> {
    /// 块数。
    pub(crate) fn len(&self) -> u32 {
        match self {
            StagedBlocks::Memory(blocks) => blocks.len() as u32,
            StagedBlocks::Spilled(spill) => spill.count(),
        }
    }

    /// 是否为空。
    #[cfg_attr(not(test), allow(dead_code, reason = "测试核对有没有块"))]
    pub(crate) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn iter(&mut self) -> Result<BlockIter<'_>, Reason> {
        match self {
            StagedBlocks::Memory(blocks) => {
                Ok(BlockIter::Memory(std::mem::take(blocks).into_iter()))
            }
            StagedBlocks::Spilled(spill) => spill.iter().map(BlockIter::Spilled),
        }
    }
}

/// 落库时遍历块的迭代器（见 [`StagedIr::iter_blocks`]）。
pub(crate) enum BlockIter<'a> {
    /// 内存里的块：从 [`StagedBlocks::Memory`] 里移出后逐个交出。
    Memory(std::vec::IntoIter<AcceptedBlock>),
    /// 暂存文件里的块：每项是一行的解密结果，调用方再反序列化成 [`AcceptedBlock`]（`validate::decode_staged_block`）。
    Spilled(IrSpillIter<'a>),
}

impl Iterator for BlockIter<'_> {
    type Item = Result<AcceptedBlock, Reason>;

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            BlockIter::Memory(iter) => iter.next().map(Ok),
            BlockIter::Spilled(iter) => iter.next(),
        }
    }
}

/// IR 的加密暂存文件（D54 第 3 点）：由 `Vault::open_ir_staging` 创建，`IrSpillBackend::append` 逐块写入（每块一行 JSON，边写边加密），
/// `IrSpillBackend::seal` 之后只读。丢弃即删除暂存文件（后端的 `Drop`）。实现在 `infra::vault`（轨道 S），这里是它的形状。
pub(crate) struct IrSpill<'v> {
    /// 所属对象存储：只保留借用关系（对象存储不得先于它释放）。
    pub(crate) vault: std::marker::PhantomData<&'v Vault>,
    /// 实现的句柄（`vault::IrStaging` 的盒子）：`sandbox` 模块只面向 [`IrSpillBackend`]，不依赖 vault 的私有类型布局。
    /// 会话线程一侧装的是 `'static` 的代理（`worker::IrSpillProxy`），broker 在 `Finished` 时换成借用对象存储的真后端。
    pub(crate) inner: Box<dyn IrSpillBackend + 'v>,
    /// 已写入的块数。
    pub(crate) count: u32,
}

impl IrSpill<'_> {
    /// 已写入的块数。
    pub(crate) fn count(&self) -> u32 {
        self.count
    }

    /// 遍历全部块（落库时）。读失败（认证失败、文件被删）给出 [`Reason::Integrity`]。
    pub(crate) fn iter(&mut self) -> Result<IrSpillIter<'_>, Reason> {
        self.inner
            .open()
            .map(|reader| IrSpillIter {
                reader,
                _vault: std::marker::PhantomData,
            })
            .map_err(|error| vault_reason(&error))
    }
}

/// 暂存文件的后端（`vault` 实现，`sandbox` 只面向这个 trait）：写入与读回都是整行（一块一行）。
/// 写入的错误用 [`VaultError`]（空间不足、项目目录不见、占用、完整性各归其类，由 [`vault_reason`] 映射成尝试原因；
/// 会话线程的代理把原因经事件通道来回传时保留这几类）。丢弃即删除暂存文件（实现的 `Drop`，尽力而为）。
pub(crate) trait IrSpillBackend: Send {
    /// 追加一行（一块的序列化形态）。
    fn append(&mut self, line: &[u8]) -> Result<(), VaultError>;
    /// 写完：`sync_all`、关闭写端。之后只能读；再 `append` 为 [`VaultError::Integrity`]（用法错误，不是损坏）。
    fn seal(&mut self) -> Result<(), VaultError>;
    /// 打开读端：按写入顺序逐行读出解密后的行。没有 `seal` 过为 [`VaultError::Integrity`]。
    fn open(&mut self) -> Result<Box<dyn IrSpillReader + '_>, VaultError>;
}

/// 暂存文件的读端：每次给一行（解密后），读完返回 `None`；任何认证或读写错误为 [`VaultError::Integrity`]。
pub(crate) trait IrSpillReader: Send {
    fn next_line(&mut self) -> Result<Option<Vec<u8>>, VaultError>;
}

/// 暂存文件的迭代器。
pub(crate) struct IrSpillIter<'a> {
    reader: Box<dyn IrSpillReader + 'a>,
    _vault: std::marker::PhantomData<&'a ()>,
}

impl Iterator for IrSpillIter<'_> {
    type Item = Result<AcceptedBlock, Reason>;

    fn next(&mut self) -> Option<Self::Item> {
        match self.reader.next_line() {
            Err(error) => Some(Err(vault_reason(&error))),
            Ok(None) => None,
            Ok(Some(line)) => Some(
                crate::infra::sandbox::validate::decode_staged_block(&line)
                    .ok_or(Reason::Integrity),
            ),
        }
    }
}

/// 一个暂存的子文件。`sha256` 与 `size` 是落库时文档记录要的核对值，切片 3 只发布对象、不读它们。
#[cfg_attr(
    not(test),
    allow(dead_code, reason = "切片 4 起 IR 与子文件记录落库时使用")
)]
pub(crate) struct StagedChild<'v> {
    /// 暂存的对象；成功提交时 [`StagedObject::publish`]，丢弃即删除。
    pub(crate) object: StagedObject<'v>,
    /// 子文件明文的 SHA-256（已由暂存时重算核对，等于 `child.sha256`）。
    pub(crate) sha256: [u8; 32],
    /// 子文件明文的字节数（已核对，等于 `child.size`）。
    pub(crate) size: u64,
}

/// 一次尝试的结果：`job_attempt` 一行里由核心测量与判定的全部列（规范第 13 节）。标识列（`attempt_id`、`task_id`、`op_id`、
/// `ordinal`、`started_hlc`）来自认领（`infra::jobs::Claimed`），`ended_hlc` 由写入事务取。
///
/// 来自 worker 的值只能是契约里的枚举或有界整数（`done.stats`、`done.warnings`），不收自由文本（规范第 13 节）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AttemptOutcome {
    /// `result` 列：`done`、`failed`、`unsupported`、`blocked`、`interrupted`、`redirected`。
    pub(crate) result: AttemptResult,
    /// `reason` 列：失败原因（规范第 12.5 节）；`interrupted` 时为 [`Reason::Interrupted`]；成功、`unsupported`、`blocked`、
    /// `redirected` 为 `None`。运行级原因（[`Reason::is_run_level`]）不算尝试：`infra::jobs::finish` 删去本次的未结束尝试记录、
    /// 任务回 `queued`。
    pub(crate) reason: Option<Reason>,
    /// `sandbox_level` 与 `missing` 列：该 worker 的实际等级与缺失项（规范第 5.3 节）。还没有 worker 时为 `None`（两列为空）。
    pub(crate) level: Option<LevelAssessment>,
    /// `worker_kind` 列：种类标识（核心的启动参数）；还没有 worker 时为 `None`。
    pub(crate) worker_kind: Option<WorkerKind>,
    /// `worker_version` 列：随包版本（核心的登记，与 `hello.worker_version` 一致）；还没有 worker 时为 `None`。
    pub(crate) worker_version: Option<String>,
    /// `parser_id`、`parser_version` 列：解析器标识与版本（核心的解析器登记）；只在成功时有。
    pub(crate) parser: Option<ParserInfo>,
    /// `duration_ms` 列：墙钟耗时（毫秒，核心测量，从派给 worker 起到结束）；测不到为 `None`。
    pub(crate) duration_ms: Option<u64>,
    /// `peak_memory` 列：峰值内存（字节；Windows 作业的 `PeakProcessMemoryUsed`，Linux `ru_maxrss`）；取不到为 `None`。
    pub(crate) peak_memory: Option<u64>,
    /// `bytes_read` 列：交出的明文字节（各次 `ReadCharge::bytes` 之和）。
    pub(crate) bytes_read: u64,
    /// `read_charged` 列：按解密块计的取数字节（各次 `ReadCharge::charged` 之和）。
    pub(crate) read_charged: u64,
    /// `output_bytes` 列：计入 `max_output` 的字节（全部控制帧与 IR 帧的载荷，不含子文件的数据帧）。
    pub(crate) output_bytes: u64,
    /// `children` 列：回传并暂存的子文件个数（核心计数）。
    pub(crate) children: u64,
    /// `child_bytes` 列：回传并暂存的子文件明文字节（核心计数）。
    pub(crate) child_bytes: u64,
    /// `truncated` 列：内容层截断（核心按 `done.quality` 含 `truncated` 判定）。
    pub(crate) truncated: bool,
    /// `omitted_blocks` 列：`done.stats.omitted_blocks`（已与核心计数核对）；没有 `done` 为 0。
    pub(crate) omitted_blocks: u64,
    /// `omitted_children` 列：`done.stats.omitted_children`；没有 `done` 为 0。
    pub(crate) omitted_children: u64,
    /// `warnings` 列：`done.warnings`（键固定的有界整数，存为 JSON 对象）；没有 `done` 为 `None`。
    pub(crate) warnings: Option<DoneWarnings>,
    /// `stderr_bytes` 列：标准错误的字节数（内容不保存）。
    pub(crate) stderr_bytes: u64,
    /// `exit_kind`、`exit_code` 列：worker 怎样结束；还没有 worker 时为 `None`。
    pub(crate) exit: Option<AttemptExit>,
}

impl AttemptOutcome {
    /// 只有结果与原因、其余列取“没有 worker、什么也没测到”的值（计数为 0，可空列为空）。
    pub(crate) fn bare(result: AttemptResult, reason: Option<Reason>) -> Self {
        Self {
            result,
            reason,
            level: None,
            worker_kind: None,
            worker_version: None,
            parser: None,
            duration_ms: None,
            peak_memory: None,
            bytes_read: 0,
            read_charged: 0,
            output_bytes: 0,
            children: 0,
            child_bytes: 0,
            truncated: false,
            omitted_blocks: 0,
            omitted_children: 0,
            warnings: None,
            stderr_bytes: 0,
            exit: None,
        }
    }
}

/// worker 怎样结束（`job_attempt.exit_kind`、`exit_code`；规范第 13 节）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct AttemptExit {
    /// 结束方式。
    pub(crate) kind: ExitKind,
    /// `exited`：退出码（Windows 是 32 位值按位转成的有符号数，如 `0xC0000005` 为负数）；`signaled`：信号号；
    /// `killed`：强杀后观察到的退出码或信号号，没有观察到为 `None`。
    pub(crate) code: Option<i32>,
}

/// worker 的结束方式（`job_attempt.exit_kind` 的取值，文本永不改名）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ExitKind {
    /// 自己退出（含以保留退出码结束）。
    Exited,
    /// 被信号终止（Unix），如 SIGSYS（seccomp 违规）。
    Signaled,
    /// 核心强杀（墙钟、看门狗、协议违规、读回不一致、运行中止）。
    Killed,
}

impl ExitKind {
    /// 存进数据库的文本。
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Exited => "exited",
            Self::Signaled => "signaled",
            Self::Killed => "killed",
        }
    }
}

// ======================================================================
// 消费循环与 broker 的边界
// ======================================================================

/// 消费循环（轨道 C，`modules/parse`）与 broker（轨道 BR-2）之间的边界（规范第 14.2 节）。
///
/// 生命期 `'v` 是本次运行的对象存储与确定性 ID 计算器的借用：[`Dispatch`] 里的输入对象与 [`Completion`] 里的暂存子文件都借用它们。
/// 调用顺序：`prepare` 一次 → 反复 `submit` / `next` → `shutdown` 一次。全部方法在调用方的同一个线程里调用；broker 自己的线程
/// 不回调消费循环。
pub(crate) trait Dispatcher<'v> {
    /// 运行开始（规范第 14.2 节第 4–6 步）：探测能力、白名单检查、读回机器级设置（Windows 的 WER 排除登记缺失时自动补登记）、
    /// 算预计等级、Windows 的两次卷自检、预启动 worker。预计等级低于最低等级、白名单或位置检查不过、自检失败都是 [`RunAbort`]。
    fn prepare(&mut self, run: &RunContext<'_>) -> Result<Prepared, RunAbort>;

    /// 把一个任务派给空闲的 worker（必要时启动新的，不超过并发数）。没有空位时交还任务（[`Busy`]），不阻塞。
    fn submit(&mut self, job: Dispatch<'v>) -> Result<(), Busy<'v>>;

    /// 阻塞到下一个任务结束并返回它；没有进行中的任务时立即返回 `None`。
    /// 运行中某次启动遇到 `sandbox_unavailable` 或 `worker_unavailable` 时，该任务以运行级原因结束（不算尝试），
    /// 调用方不再提交新任务，取完进行中的结果后中止（规范第 14.2 节末条）。
    fn next(&mut self) -> Option<Completion<'v>>;

    /// 同 [`Dispatcher::next`]，但最多等到 `deadline`：有进行中的任务而 `deadline` 之前没有结果时返回 [`Poll::Pending`]
    /// （消费循环借此回去处理别的事——如用户对长树提醒的回答）。缺省实现不等、直接调 `next`。
    fn next_until(&mut self, deadline: Instant) -> Poll<Option<Completion<'v>>> {
        let _ = deadline;
        Poll::Ready(self.next())
    }

    /// 结束运行：终止全部 worker（空闲的与进行中的），回收进程、清理 WerFault。幂等；之后不得再调用其他方法。
    fn shutdown(&mut self);
}

/// 对象存储的错误对应的尝试原因（规范第 9、12.5 节）：空间不足、完整性、占用各归其类，其余 `internal`。
/// 消费循环（`modules::parse::lane`）与落库接口（`validate::StagingIrSink`）共用这一份映射。
pub(crate) fn vault_reason(error: &VaultError) -> Reason {
    match error {
        VaultError::StorageFull => Reason::InsufficientSpace,
        VaultError::Integrity | VaultError::Missing => Reason::Integrity,
        VaultError::Locked => Reason::Locked,
        _ => Reason::Internal,
    }
}

// ======================================================================
// 试启动（doctor）与卷自检
// ======================================================================

/// 试启动的结果（规范第 15.2 节）：一个 `selfcheck` 种类的 worker 通过了 `hello`（含网络自检）与外部读回。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TrialOutcome {
    /// 试启动等级：用这个 worker 的外部读回与 `hello` 判定（`doctor` 的 `trial`）。
    pub(crate) level: LevelOutcome,
    /// N 的依据（`hello.net_check`）。
    pub(crate) net_basis: NetBasis,
    /// 与 `probe_roots` 一一对应、等长的卷自检结果（`probe-result`）；`probe_roots` 为空时不发 `probe`，这里也为空。
    pub(crate) roots: Vec<RootAccess>,
}

/// 试启动失败：`doctor` 只报预计等级并说明依据；消费运行的卷自检按 `sandbox_unavailable` 处理（第一次自检）或记 `error`
/// （第二次自检，规范第 3.8 节）。说明是固定文字，不含路径与来自 worker 的字节。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TrialError {
    /// 本平台或本构建没有沙箱启动（macOS 在 M1）。
    Unsupported,
    /// worker 可执行文件或 `runtime` 子目录缺失（`doctor` 的 `SANDBOX_WORKER_MISSING`）。
    WorkerMissing,
    /// 某项必备机制施加不了（`LaunchError::Confinement`）；`missing` 是因此拿不到的必备能力。
    Confinement { missing: Vec<Missing> },
    /// 网络自检不过：worker 以保留退出码 `NET_CHECK_FAILED` 退出（`n` 缺失）。
    NetCheckFailed,
    /// worker 起不来：进程创建失败、`hello` 超时或不合格、以其他自检退出码退出。`self_check_code` 是保留的自检退出码（有时）。
    WorkerFailed { self_check_code: Option<i32> },
    /// 外部读回与施加的措施不一致。
    ReadbackMismatch,
    /// 卷自检失败：`probe-result` 超时、不合 Schema 或项数不符。
    ProbeFailed,
}

impl fmt::Display for TrialError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported => f.write_str("本平台或本构建不支持沙箱启动"),
            Self::WorkerMissing => f.write_str("找不到 worker 可执行文件或 runtime 子目录"),
            Self::Confinement { missing } => {
                let codes: Vec<String> = missing
                    .iter()
                    .map(|item| {
                        serde_json::to_value(item)
                            .ok()
                            .and_then(|value| value.as_str().map(str::to_string))
                            .unwrap_or_default()
                    })
                    .collect();
                write!(f, "沙箱机制施加失败，缺失 {}", codes.join("、"))
            }
            Self::NetCheckFailed => f.write_str("worker 的网络自检没有通过"),
            Self::WorkerFailed {
                self_check_code: Some(code),
            } => write!(f, "worker 没有正常启动（自检退出码 {code}）"),
            Self::WorkerFailed {
                self_check_code: None,
            } => f.write_str("worker 没有正常启动"),
            Self::ReadbackMismatch => f.write_str("worker 的外部读回与施加的措施不一致"),
            Self::ProbeFailed => f.write_str("卷自检没有得到合格的答复"),
        }
    }
}

impl std::error::Error for TrialError {}

/// 试启动一个 `selfcheck` 种类的 worker（规范第 3.8、15.2 节）：用与消费运行相同的启动函数与沙箱配置，校验 `hello`（含
/// `net_check`）、做外部读回并判定等级；`probe_roots` 不为空时发一个 `probe` 帧、收 `probe-result`；然后终止，不发 `task`。
///
/// - `doctor` 调用时只读：不建容器配置文件、不授权、不写注册表、不写任何文件；
/// - 消费运行开始时的两次卷自检各调用一次（第一次只查产品位置所在卷的根，第二次查其余的根）；
/// - `paths` 给出 worker 可执行文件与 `runtime` 子目录；`config` 给出内存上限（`memory_mb`）与最低等级（算 `below_minimum`）；
/// - `probe_roots` 至多 256 项（`PROBE_MAX_ROOTS`），每项至多 32,767 个 UTF-16 单元；超出由调用方截断。
///
/// 只读：WER 排除登记只读回、不补登记；不授权、不写任何文件。实际等级低于 `config.min_level` 不是错误（结果里的
/// `level.below_minimum` 为真）。整个过程由看门狗兜住：`hello` 60 秒、`probe` 10 秒、结束 5 秒。
pub(crate) fn trial_launch(
    paths: &ProductPaths<'_>,
    config: &SandboxConfig,
    probe_roots: &[PathBuf],
) -> Result<TrialOutcome, TrialError> {
    use clairmap_platform::sandbox::Platform;
    if matches!(Platform::current(), Platform::MacOs | Platform::Other) {
        return Err(TrialError::Unsupported);
    }
    worker::trial(
        paths,
        config,
        probe_roots,
        worker::LaunchMode::Confined,
        &WorkerKind::Selfcheck,
        worker::Timing::default(),
    )
}

/// 试启动一个 `image` 种类的 worker（`doctor` 的 OCR 检查，PRS-009、ADR-0037）：与 [`trial_launch`] 相同的启动函数与沙箱
/// 配置，worker 在锁死之前预加载 OCR 模型，通过 `hello` 即说明“预加载后锁死”这条路走得通；不做卷自检、不发 `task`。只读。
pub(crate) fn trial_image_kind(
    paths: &ProductPaths<'_>,
    config: &SandboxConfig,
) -> Result<(), TrialError> {
    trial_kind(paths, config, &WorkerKind::Image)
}

/// 试启动一个 `pdf` 种类的 worker（`doctor`，ADR-0038 D89 第 3 点）：与 [`trial_image_kind`] 相同——`pdf` 种类同样在锁死
/// 之前预加载 OCR 模型（D88 第 1 点）；不做卷自检、不发 `task`。只读。
pub(crate) fn trial_pdf_kind(
    paths: &ProductPaths<'_>,
    config: &SandboxConfig,
) -> Result<(), TrialError> {
    trial_kind(paths, config, &WorkerKind::Pdf)
}

/// 试启动一个 `yara` 种类的 worker（`doctor`，ADR-0039 D92）：与 [`trial_image_kind`] 相同的启动函数与沙箱配置；
/// 这个种类在锁死之前没有预加载（规则随任务到达、在锁死之后才编译），通过 `hello` 就说明它能在沙箱里启动。
/// 不做卷自检、不发 `task`。只读。
pub(crate) fn trial_yara_kind(
    paths: &ProductPaths<'_>,
    config: &SandboxConfig,
) -> Result<(), TrialError> {
    trial_kind(paths, config, &WorkerKind::Yara)
}

/// YARA 的编译检查（`rule check` / `rule import` / `rule enable`，ADR-0039 D92 第 2 点）：启动一个 `yara` 种类的 worker 发一个
/// `compile_only` 的分类任务，带回 `classified`（编译错误的下标、代码与行号；没有错误时 `errors` 为空）。
/// 与 [`trial_launch`] 相同的启动函数与沙箱配置；只读，不写任何文件、不读对象存储。源码清单不合规（契约的
/// [`yara_task_is_valid`] 与 [`yara_task_fits_frame`]）时不起 worker：[`CompileTrialError::InvalidTask`]。
pub(crate) fn trial_yara_compile(
    paths: &ProductPaths<'_>,
    config: &SandboxConfig,
    yara: YaraTask,
) -> Result<Classified, CompileTrialError> {
    use clairmap_platform::sandbox::Platform;
    if !yara_task_is_valid(&yara) || !yara_task_fits_frame(&yara) {
        return Err(CompileTrialError::InvalidTask);
    }
    if matches!(Platform::current(), Platform::MacOs | Platform::Other) {
        return Err(CompileTrialError::Start(TrialError::Unsupported));
    }
    worker::trial_compile(paths, config, yara)
}

/// YARA 编译检查没有做成（[`trial_yara_compile`]）。三种情形的处理不同（ADR-0039 D92 第 2 点）：
/// 引擎不可用只提醒；规则集在沙箱里编不完、或清单本身不合规，都是这份规则集的问题。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CompileTrialError {
    /// 源码清单不合规：契约的形状与大小（[`yara_task_is_valid`]），或序列化后放不进一个 `task` 帧
    /// （[`yara_task_fits_frame`]）。没有起 worker。
    InvalidTask,
    /// worker 没起来（平台不支持、可执行文件缺失、必备机制施加不了、等级不够、`hello` 失败）：引擎不可用。
    Start(TrialError),
    /// worker 起来了、会话失败：超时、超内存、异常退出、协议违规，或 `done` 之前没有 `classified`。同一份规则集
    /// 在同样的限额下每次都会这样，所以按编译错误处理，不当作引擎不可用。
    Session,
}

fn trial_kind(
    paths: &ProductPaths<'_>,
    config: &SandboxConfig,
    kind: &WorkerKind,
) -> Result<(), TrialError> {
    use clairmap_platform::sandbox::Platform;
    if matches!(Platform::current(), Platform::MacOs | Platform::Other) {
        return Err(TrialError::Unsupported);
    }
    worker::trial(
        paths,
        config,
        &[],
        worker::LaunchMode::Confined,
        kind,
        worker::Timing::default(),
    )
    .map(|_| ())
}

/// 本平台在 M1 能达到的最高等级（规范第 5.4 节）：Windows L3，Linux L2，其余 L0。“降级”与等级方面的提示以它为界。
pub(crate) const fn platform_max_level(
    platform: clairmap_platform::sandbox::Platform,
) -> SandboxLevel {
    use clairmap_platform::sandbox::Platform;
    match platform {
        Platform::Windows => SandboxLevel::L3,
        Platform::Linux => SandboxLevel::L2,
        Platform::MacOs | Platform::Other => SandboxLevel::L0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // REQ: SBX-002
    #[test]
    fn sbx_002_trial_launch_without_a_worker_reports_it_missing_without_starting_anything() {
        let dir = tempfile::tempdir().expect("临时目录");
        let root = dir.path();
        let paths = ProductPaths {
            program_dir: root,
            runtime_dir: root,
            data_dir: root,
            key_dir: root,
        };
        let config = SandboxConfig::default();
        for roots in [Vec::new(), vec![root.to_path_buf()]] {
            assert_eq!(
                trial_launch(&paths, &config, &roots),
                Err(TrialError::WorkerMissing)
            );
        }
        let confinement = TrialError::Confinement {
            missing: vec![Missing::W, Missing::N],
        };
        assert_eq!(confinement.to_string(), "沙箱机制施加失败，缺失 w、n");
        assert_eq!(
            worker_exe(root).file_name().and_then(|name| name.to_str()),
            Some(worker_file_name().as_str())
        );
        assert!(worker_file_name().starts_with(crate::product::WORKER_BIN_NAME));
        // 布局：运行时目录是程序目录下的 runtime 子目录。
        let dirs = install_dirs().expect("当前可执行文件的位置");
        assert_eq!(dirs.runtime_dir, dirs.program_dir.join("runtime"));
        let located = dirs.paths(root, root);
        assert_eq!(located.program_dir, dirs.program_dir.as_path());
        assert_eq!(located.key_dir, root);
        assert_eq!(
            mitigation_form(clairmap_platform::sandbox::MitigationForm::Double),
            clairmap_contracts::system::MitigationForm::Dual
        );
        assert_eq!(
            mitigation_form(clairmap_platform::sandbox::MitigationForm::Single),
            clairmap_contracts::system::MitigationForm::Single
        );
    }

    #[test]
    fn arc_005_a_bare_attempt_outcome_has_no_worker_and_zero_counters() {
        let outcome = AttemptOutcome::bare(AttemptResult::Interrupted, Some(Reason::Interrupted));
        assert_eq!(outcome.result, AttemptResult::Interrupted);
        assert_eq!(outcome.reason, Some(Reason::Interrupted));
        assert!(outcome.level.is_none() && outcome.worker_kind.is_none() && outcome.exit.is_none());
        assert_eq!(
            (
                outcome.bytes_read,
                outcome.read_charged,
                outcome.output_bytes,
                outcome.children,
                outcome.child_bytes,
                outcome.stderr_bytes
            ),
            (0, 0, 0, 0, 0, 0)
        );
        assert!(!outcome.truncated);
        let names: Vec<&str> = [ExitKind::Exited, ExitKind::Signaled, ExitKind::Killed]
            .map(ExitKind::as_str)
            .to_vec();
        assert_eq!(names, ["exited", "signaled", "killed"]);
        assert_eq!(
            platform_max_level(clairmap_platform::sandbox::Platform::Windows),
            SandboxLevel::L3
        );
        assert_eq!(
            platform_max_level(clairmap_platform::sandbox::Platform::Linux),
            SandboxLevel::L2
        );
        assert!(StagedResult::empty().children.is_empty());
    }
}
