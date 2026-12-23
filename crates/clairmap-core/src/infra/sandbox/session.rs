//! 一个 worker 会话的核心一侧（docs/specs/sandbox.md 第 8.4–8.9、9、10 节；切片 3 轨道 BR-1）。
//!
//! 三个入口，按规范第 8.4 节的状态机依次调用，全部阻塞、在 broker 为该 worker 开的线程里运行（轨道 BR-2）：
//!
//! 1. [`receive_hello`]（`starting`）：读第一帧，必须是合格的 `hello`；任何不合格都按 `worker_unavailable` 处理。
//!    之后由 BR-2 做外部读回、判定等级。
//! 2. 二选一：
//!    - [`run_task`]（`idle` → `working` → `emitting` → `refs` → `closing`）：下发 `task`，答复 `read`（含 `child_data` 之中的，
//!      切片 5 第五轮）、接收 `child` 与 `ir-head` / `ir-blocks` / `ir-refs`，直到 `done`。
//!      `yara` 种类的分类任务（`TaskContext::yara`，切片 8，ADR-0039 D92）也走这里，帧序简单得多：`read`* → `classified` → `done`；
//!      - [`run_probe`]（`selfcheck` 种类，`idle` → `probing` → `closing`）：下发 `probe`，收 `probe-result`。
//! 3. [`after_close`]（`closing`）：调用方关闭 worker 的标准输入之后，确认标准输出在帧边界上结束；`done` 之后再有任何字节都是
//!    协议违规（[`TaskEnd::settle_after_close`]）。
//!
//! 取数与子文件经两个会话内部的小 trait（[`RangedInput`]、[`ChildStage`]）接到对象存储：真实现是
//! broker 的代理（`worker.rs` 的 `ProxyInput`、`ProxyStager`，背后是 `infra::vault::RangedObject` 与
//! `Vault::stage_stream`），测试用内存替身。IR 经
//! [`IrSink`] 交给落库接口，不在会话里拼整份 IR。
//!
//! 每一种违规都按规范第 8.9 节映射到一个确定的 [`Reason`] 并立即结束会话，不尝试部分接收；来自 worker 的字节不进入错误、
//! 日志与 panic 信息（结果里只有枚举与计数）。

use std::io::{self, Read, Write};
use std::mem;

use clairmap_contracts::ir::{ParserInfo, QualityFlag};
use clairmap_contracts::worker::{
    AttemptResult, ChildHeader, Classified, Done, DoneStatus, FrameKind, Hello, MAX_FRAME_BYTES,
    MAX_READ_BYTES, MagicFamily, OCR_PLAN_MAX_ITEMS, OcrCacheHit, OcrCacheLine, OcrCacheReply,
    OcrPlan, OcrSettings, PROBE_MAX_ROOTS, PROBE_ROOT_MAX_UTF16, Probe, ProbeResult, ReadRequest,
    Reason, RootAccess, Task, TaskKind, TaskLimits, YaraTask,
};
use clairmap_contracts::worker::{DoneStats, DoneWarnings};
use zeroize::{Zeroize, Zeroizing};

use super::AttemptOutcome;
use super::frame_io::{FrameReader, FrameWriter, ReadError};
use super::ocr::{Collector, OcrTee};
use super::parsers::yara_classifier;
use super::validate::{
    ChildDigest, HelloExpect, HelloReject, Identity, IrChecker, IrSink, check_hello,
    decode_control, hex_lower, parse_sha256,
};
use crate::infra::vault::{RangedObject, ReadCharge, VaultError};

/// `hello` 帧的载荷上限。合格的 `hello` 只有几百字节；`hello` 之前的 worker 还没通过任何检查，不给它要 8 MiB 的机会。
pub(crate) const HELLO_MAX_BYTES: u32 = 64 * 1024;

/// `probe-result` 帧的载荷上限：至多 256 个枚举（规范第 8.5 节），远小于此。
pub(crate) const PROBE_RESULT_MAX_BYTES: u32 = 64 * 1024;

// ======================================================================
// 会话内部的两个 trait：按范围读取的输入、子文件暂存
// ======================================================================

/// 按范围读取的输入对象（规范第 9 节）。真实现是 [`RangedObject`]；测试用内存替身。
pub(crate) trait RangedInput {
    /// 块大小（字节），即取数的计费单位（`task.read_block`）。
    fn block_size(&self) -> u32;

    /// 从明文偏移 `offset` 起读满 `out`，只交出已认证的字节，返回本次计费。会话在调用前已检查边界与单次上限。
    fn read_at(&mut self, offset: u64, out: &mut [u8]) -> Result<ReadCharge, VaultError>;
}

impl RangedInput for RangedObject<'_> {
    fn block_size(&self) -> u32 {
        RangedObject::block_size(self)
    }

    fn read_at(&mut self, offset: u64, out: &mut [u8]) -> Result<ReadCharge, VaultError> {
        RangedObject::read_at(self, offset, out)
    }
}

/// 子文件的暂存（规范第 8.7、10 节）。真实现是 worker 线程里的代理（`worker::ProxyStager`：字节经通道交给 broker 的
/// 暂存线程，那边经 `Vault::stage_stream` 写进 `staging/`）；测试用内存替身。
pub(crate) trait ChildStage {
    /// 暂存成功的对象：丢弃即删除暂存，任务成功提交时才发布。
    type Staged;

    /// 写暂存之前的空间预检**并登记**在途字节（检查与登记一步完成，几个 worker 同时声明大子文件时不会都通过）：声明的
    /// `size` ≤ 数据卷可用空间 − 保留量（64 MiB 加在途字节）。不满足返回 `false`（原因 `insufficient_space`）。登记由实现
    /// 持有，到随后的 [`ChildStage::stage`] 结束（成功或失败）或实现被丢弃（任务结束）时释放。
    fn reserve_space(&mut self, size: u64) -> bool;

    /// 把 `input`（数据帧拼成的流，恰好 `size` 字节后结束）边读边加密进暂存区，核对长度，边读边算 SHA-256，返回
    /// （暂存成功的对象，重算的 SHA-256）。
    ///
    /// - `declared` 是 `child` 帧声明的哈希：有值时暂存按它派生对象 ID（[`Vault::stage_stream`]）并比对，不一致为
    ///   [`VaultError::SourceChanged`]（协议违规）；没有值时（流式格式的大成员，规范第 8.7 节，切片 5 起）匿名暂存
    ///   （[`Vault::stage_anonymous`]），只核长度，收完后转存。两种情形下返回的哈希都是核心重算的值，会话拿它与 `ir-refs`
    ///   里的引用比对。
    /// - 写满为 [`VaultError::StorageFull`]；读 `input` 失败（数据帧流中断）为 [`VaultError::SourceRead`]。
    fn stage(
        &mut self,
        declared: Option<&[u8; 32]>,
        size: u64,
        input: &mut dyn Read,
    ) -> Result<(Self::Staged, [u8; 32]), VaultError>;
}

/// 一个任务的 OCR 缓存与时限延长（ADR-0038 D86，切片 7）：会话收到 `ocr-plan` 时经它查缓存、定下可续期的次数，收到完整
/// 识别的图时经它续期、把收齐的识别结果交去写缓存。真实现是 `worker.rs` 的 `TaskOcr`（派发时按文档一次读出的缓存、看门狗
/// 与写缓存的通道）；测试用替身。`Debug` 只输出个数，不输出缓存的文本。
pub(crate) trait OcrPlanner: std::fmt::Debug {
    /// 本文档缓存里 `key` 的 OCR 行；没有时 `None`。
    fn cached(&self, key: &[u8; 32]) -> Option<&[OcrCacheLine]>;

    /// 收到 `ocr-plan`：`misses` 个要现场识别的图片是续期次数的上限（D86 第 2 点）。返回答复里的
    /// （`per_item_ms`，`max_budget_ms`）。
    fn plan(&self, misses: u32) -> (u64, u64);

    /// 收到一个完整识别的图（带 `ocr_key`、不是取自缓存）：还有续期次数时把墙钟时限后推一项（每项 30 秒，总上限 4 小时）。
    fn completed(&self);

    /// 一张图的识别结果收齐了：交去写缓存（边收边存，不等任务结束，D86 第 4 点）。
    fn store(&self, key: [u8; 32], lines: Vec<OcrCacheLine>);
}

// ======================================================================
// starting：hello
// ======================================================================

/// `hello` 没有收到或不合格（都是运行级的 `worker_unavailable`，规范第 8.9 节）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HelloFailure {
    /// 标准输出在一个完整的 `hello` 之前结束：调用方看退出码（自检码 → `worker_unavailable`，`NET_CHECK_FAILED` →
    /// `sandbox_unavailable` 并记 `n` 缺失）。
    Closed,
    /// 读管道失败（多半是 `hello` 等待超时被看门狗强杀）。
    Io(io::ErrorKind),
    /// 收到了帧但不合格。
    Rejected(HelloReject),
}

/// 读第一帧并校验 `hello`（规范第 8.4、8.5 节）。`hello` 之前的任何其他帧、帧头不合格、超过 [`HELLO_MAX_BYTES`]、
/// JSON 不合契约、字段不符都是 [`HelloFailure::Rejected`]。
pub(crate) fn receive_hello<R: Read>(
    reader: &mut FrameReader<R>,
    expect: &HelloExpect<'_>,
) -> Result<Hello, HelloFailure> {
    let header = reader
        .read_header(HELLO_MAX_BYTES)
        .map_err(hello_read_failure)?;
    if header.kind != FrameKind::Hello {
        return Err(HelloFailure::Rejected(HelloReject::Malformed));
    }
    let mut payload = Vec::new();
    reader
        .read_payload(&mut payload)
        .map_err(hello_read_failure)?;
    check_hello(&payload, expect).map_err(HelloFailure::Rejected)
}

fn hello_read_failure(error: ReadError) -> HelloFailure {
    match error {
        ReadError::Closed | ReadError::Truncated => HelloFailure::Closed,
        ReadError::Io(kind) => HelloFailure::Io(kind),
        ReadError::ZeroLength
        | ReadError::TooLong
        | ReadError::UnknownKind
        | ReadError::OutOfMemory => HelloFailure::Rejected(HelloReject::Malformed),
    }
}

// ======================================================================
// probing：selfcheck 的卷自检
// ======================================================================

/// 卷自检没有得到合格的答复（规范第 8.4 节：查产品位置的那次按 `sandbox_unavailable`，其余记 `error`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProbeFailure {
    /// 调用方给的根目录清单不合规（空、超过 256 项、某项为空或超过 32,767 个 UTF-16 单元）：核心自身的错误，没有发出 `probe`。
    BadRoots,
    /// 标准输出在 `probe-result` 之前结束。
    Closed,
    /// 读写管道失败（多半是超时被强杀）。
    Io(io::ErrorKind),
    /// 收到的不是合格的 `probe-result`：别的帧、帧头或 JSON 不合格、项数与 `roots` 不符。
    Violation,
}

/// 下发 `probe` 并收 `probe-result`（规范第 3.8、8.5 节）。返回与 `roots` 一一对应的结果。
/// 之后调用方关闭标准输入，并用 [`after_close`] 确认没有多余的帧。
pub(crate) fn run_probe<R: Read, W: Write>(
    reader: &mut FrameReader<R>,
    writer: &mut FrameWriter<W>,
    roots: &[String],
) -> Result<Vec<RootAccess>, ProbeFailure> {
    let roots_ok = !roots.is_empty()
        && roots.len() <= PROBE_MAX_ROOTS
        && roots
            .iter()
            .all(|root| !root.is_empty() && root.encode_utf16().count() <= PROBE_ROOT_MAX_UTF16);
    if !roots_ok {
        return Err(ProbeFailure::BadRoots);
    }
    let probe = Probe {
        roots: roots.to_vec(),
    };
    writer
        .write_control(FrameKind::Probe, &probe)
        .map_err(|error| match error {
            super::frame_io::WriteError::Io(kind) => ProbeFailure::Io(kind),
            _ => ProbeFailure::BadRoots,
        })?;
    let header = reader
        .read_header(PROBE_RESULT_MAX_BYTES)
        .map_err(probe_read_failure)?;
    if header.kind != FrameKind::ProbeResult {
        return Err(ProbeFailure::Violation);
    }
    let mut payload = Vec::new();
    reader
        .read_payload(&mut payload)
        .map_err(probe_read_failure)?;
    let result: ProbeResult = decode_control(&payload).map_err(|_| ProbeFailure::Violation)?;
    if result.results.len() != roots.len() {
        return Err(ProbeFailure::Violation);
    }
    Ok(result.results)
}

fn probe_read_failure(error: ReadError) -> ProbeFailure {
    match error {
        ReadError::Closed | ReadError::Truncated => ProbeFailure::Closed,
        ReadError::Io(kind) => ProbeFailure::Io(kind),
        ReadError::ZeroLength
        | ReadError::TooLong
        | ReadError::UnknownKind
        | ReadError::OutOfMemory => ProbeFailure::Violation,
    }
}

// ======================================================================
// closing
// ======================================================================

/// 关闭标准输入之后标准输出的结局。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AfterClose {
    /// 在帧边界上正常结束。
    Clean,
    /// 读管道失败（多半是 5 秒内没有退出、被强杀）：不改变已判定的结果，退出方式由调用方记录。
    Io(io::ErrorKind),
    /// 还有字节：`done` 或 `probe-result` 之后的任何帧都是协议违规（规范第 8.4 节）。
    Trailing,
}

/// 确认标准输出已在帧边界上结束（`closing` 状态）。阻塞到对端关闭输出；调用方的看门狗负责“5 秒内不退出则强杀”。
pub(crate) fn after_close<R: Read>(reader: &mut FrameReader<R>) -> AfterClose {
    match reader.at_end() {
        Ok(true) => AfterClose::Clean,
        Ok(false) => AfterClose::Trailing,
        Err(ReadError::Io(kind)) => AfterClose::Io(kind),
        // 跳过未读载荷时流结束：同样是多余的半帧。
        Err(_) => AfterClose::Trailing,
    }
}

// ======================================================================
// working / emitting / refs：一个任务
// ======================================================================

/// 一个任务的输入：全部来自核心的记录与配置，不含文件名与路径。
///
/// `Debug` 是手写的：`yara` 里有规则源码，只输出条数与 `compile_only`（LOG-004）。
#[derive(Clone, Copy)]
pub(crate) struct TaskContext<'a> {
    /// 任务 ID（`worker.task.task_id`）。
    pub(crate) task_id: &'a str,
    /// 输入明文的 SHA-256（库里的记录）：`task.input_sha256` 与 `ir-head.sha256` 的核对值。
    pub(crate) input_sha256: [u8; 32],
    /// 输入明文的字节数（库里的记录）：`task.input_len`、取数越界检查与 `ir-head.size` 的核对值。
    pub(crate) input_len: u64,
    /// 派发提示（`task.format_hint`，核心规范化过的小写 ASCII 字母与数字）。
    pub(crate) format_hint: Option<&'a str>,
    /// 真实的声明扩展名（D201）：填 `ir-head` 的声明扩展名，不写进 `task` 帧。
    pub(crate) declared_extension: Option<&'a str>,
    /// 本任务的限额（`task.limits`）。
    pub(crate) limits: TaskLimits,
    /// 该 worker 种类是否是容器类（可以回传子文件）。非容器类发 `child` 是协议违规，容器类超过 `limits.max_children` 是
    /// `archive_limit`（规范第 8.7、10 节）。
    pub(crate) container: bool,
    pub(crate) structure: bool,
    /// 核心登记里该种类的解析器及其版本：`ir-head.parser` 必须是其中之一。
    pub(crate) parsers: &'a [ParserInfo],
    /// 候选口令（`task.passwords`，ADR-0036 D63 第 1 点）：本项目口令本里的条目，按列表顺序，至多 32 个；空切片时 `task` 不带
    /// `passwords`。只在容器类种类且有口令时非空。`done.password_index` 的下标按它核对，越界是协议违规。
    pub(crate) passwords: &'a [Zeroizing<String>],
    /// OCR 设置（`task.ocr`，ADR-0037 D74、D75）：只有 `image` 种类的任务带，原样写进 `task` 控制帧。
    pub(crate) ocr: Option<OcrSettings>,
    /// OCR 缓存与时限延长（ADR-0038 D86）：带 OCR 设置且打开了 OCR 的任务才有；没有时 `ocr-plan` 是协议违规。
    pub(crate) planner: Option<&'a dyn OcrPlanner>,
    /// YARA 规则源码清单（`task.yara`，ADR-0039 D92 第 2 点）：有它的是分类任务（`task_kind = classify`，只派给 `yara` 种类），
    /// 没有 OCR 设置与候选口令，也不产出 IR；没有它是解析任务。源码是半可信的配置（D91 第 3 点），核心只查大小与形状。
    pub(crate) yara: Option<&'a YaraTask>,
}

impl std::fmt::Debug for TaskContext<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TaskContext")
            .field("task_id", &self.task_id)
            .field("input_len", &self.input_len)
            .field("format_hint", &self.format_hint)
            .field("declared_extension", &self.declared_extension)
            .field("limits", &self.limits)
            .field("container", &self.container)
            .field("ocr", &self.ocr)
            .field("planner", &self.planner.is_some())
            .field("passwords", &self.passwords.len())
            .field(
                "yara",
                &self
                    .yara
                    .map(|task| (task.sources.len(), task.compile_only)),
            )
            .finish_non_exhaustive()
    }
}

/// 会话怎样结束。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ending {
    /// 收到合格的 `done`。
    Done,
    /// 标准输出在 `done` 之前结束（含读到半帧）。暂记 `protocol_violation`；调用方按退出方式改判：异常退出 `crashed`，
    /// 以 `alloc_failed` 退出 `memory_limit`，被看门狗终止 `timeout`，SIGSYS `sandbox_violation`（规范第 8.4、8.9 节）。
    Closed,
    /// 读写管道失败（多半是 worker 被强杀或已退出）。暂记 `crashed`；调用方同样按退出方式改判。
    Io,
    /// 会话按规范判定的失败，原因已定。
    Failed,
}

/// 一个暂存的子文件（`super::StagedChild` 的泛型版本，替身测试也能用）。
pub(crate) struct StagedOf<C> {
    pub(crate) object: C,
    pub(crate) sha256: [u8; 32],
    pub(crate) size: u64,
}

/// 一个任务会话的结果。
pub(crate) struct TaskEnd<C> {
    /// 怎样结束。
    pub(crate) ending: Ending,
    /// 尝试记录里由会话测量与判定的列：`result`、`reason`、`parser`、`bytes_read`、`read_charged`、`output_bytes`、`children`、
    /// `child_bytes`、`truncated`、`omitted_blocks`、`omitted_children`、`warnings`。其余列（等级、种类、版本、耗时、峰值内存、
    /// 标准错误字节、退出方式）由调用方填。
    pub(crate) outcome: AttemptOutcome,
    /// 暂存的子文件，按 `child` 帧的到达顺序：只在 `outcome.result` 为 `done` 或 `blocked`（`password_required`，D63 第 3 点：
    /// 部分加密的容器先展开能展开的）时不为空（其余情形已丢弃，即已删除暂存）。
    pub(crate) children: Vec<StagedOf<C>>,
    /// `done.status = redirect` 时的魔数族；`unsupported` 时是容器内细分后认出的族（D60 第 5 点），其他状态为空。
    pub(crate) redirect_to: Option<MagicFamily>,
    /// `done.password_index`：可用的候选口令在 `task.passwords` 里的下标（已核对不越界；只在 `ok` 与 `password_required` 下有）。
    pub(crate) password_index: Option<u32>,
    /// 分类任务收到的 `classified` 帧（ADR-0039 D92）：下标已核对有界、升序、唯一，行号已核对不超过该条源码的行数。
    /// 编译有错时 `outcome` 是失败（`yara_compile`），错误清单照样带回（`rule check` 用它报告）；失败、超时、协议违规时为空。
    pub(crate) classified: Option<Classified>,
}

impl<C> TaskEnd<C> {
    /// 改判失败：丢弃暂存的子文件、改派目标与分类结果（调用方同时丢弃已交给落库接口的 IR）。
    pub(crate) fn fail(&mut self, ending: Ending, reason: Reason) {
        self.ending = ending;
        self.outcome.result = AttemptResult::Failed;
        self.outcome.reason = Some(reason);
        self.outcome.parser = None;
        self.children.clear();
        self.redirect_to = None;
        self.password_index = None;
        self.classified = None;
    }

    /// `closing` 的结局（[`after_close`]）：`done` 之后还有字节则改判 `protocol_violation`。
    pub(crate) fn settle_after_close(&mut self, after: AfterClose) {
        if after == AfterClose::Trailing {
            self.fail(Ending::Failed, Reason::ProtocolViolation);
        }
    }
}

/// 下发 `task` 并处理到 `done`（规范第 8.4–8.8 节）。返回时会话处于 `closing` 或已失败；调用方随后关闭标准输入（丢弃
/// `writer` 的底层管道），用 [`after_close`] 确认没有多余的帧（[`TaskEnd::settle_after_close`]），失败时强杀 worker。
///
/// - `reader` / `writer`：worker 的标准输出与标准输入；
/// - `input`：已按范围打开的输入对象；
/// - `stager`：子文件暂存；
/// - `sink`：落库接口；只有 `done.status = ok` 才收到 [`IrSink::finish`]，会话失败时调用方丢弃它收到的全部内容。
pub(crate) fn run_task<R, W, I, C, S>(
    reader: &mut FrameReader<R>,
    writer: &mut FrameWriter<W>,
    ctx: &TaskContext<'_>,
    input: &mut I,
    stager: &mut C,
    sink: &mut S,
) -> TaskEnd<C::Staged>
where
    R: Read,
    W: Write,
    I: RangedInput + ?Sized,
    C: ChildStage + ?Sized,
    S: IrSink + ?Sized,
{
    let mut session = TaskSession::new(ctx);
    let result = session.drive(reader, writer, input, stager, sink);
    session.finish(result)
}

/// 会话在 `working`、`emitting`、`refs` 三个状态之间（`reading`、`child_data`、`child_reading` 是这三者里的子状态，由处理
/// 函数内联完成：核心答复 `read` 是同步的，所以核心一侧没有“等答复”的区间）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// 有任务，尚无 IR 帧（分类任务：尚无 `classified`）。
    Working,
    /// 已收到 `ir-head`。
    Emitting,
    /// 已收到 `ir-refs`。
    Refs,
    /// 分类任务已收到它唯一的 `classified` 帧（ADR-0039 D92）：之后只等 `done`。
    Classified,
}

/// 会话判定的失败：怎样结束与原因。
type Stop = (Ending, Reason);

struct TaskSession<'a, C> {
    ctx: &'a TaskContext<'a>,
    phase: Phase,
    ir: IrChecker<'a>,
    /// 计入 `max_output` 的字节：全部控制帧与 IR 帧的载荷，不含子文件的数据帧（规范第 8.8 节）。
    output: u64,
    /// 取数的答复与计数（`working`、`emitting`、`refs` 与 `child_data` 里的 `read` 共用）。
    reads: ReadReplies,
    children: Vec<StagedOf<C>>,
    digests: Vec<ChildDigest>,
    child_bytes: u64,
    /// 控制帧载荷的缓冲（含 IR 的明文，结束时清零）。
    buf: Vec<u8>,
    /// 已收到过 `ocr-plan`（一个任务至多一次，D86 第 1 点）。
    planned: bool,
    /// 凑完整识别的图、边收边交给规划器写缓存（打开了 OCR 的任务才用，D86 第 4 点）。
    collector: Collector,
    /// 分类任务收到的 `classified` 帧（每个任务至多一帧，ADR-0039 D92）。
    classified: Option<Classified>,
}

/// 取数的答复（规范第 8.6 节）：长度、范围、配额检查，读出、计费，回一个恰好 `len` 字节的数据帧。会话主循环与子文件的
/// 数据流（[`ChildStream`]）都经它答复，所以 `child_data` 里的 `read` 与其他状态下的检查完全相同。
struct ReadReplies {
    /// 取数答复的缓冲（输入明文，每次用后清零）。
    reply: Vec<u8>,
    bytes_read: u64,
    read_charged: u64,
}

impl ReadReplies {
    /// `read` 帧的载荷 `request`：长度 1 至单次上限，`offset + len` 不溢出且不超过 `input_len`；读出后按实际计费累计，
    /// 超过配额则不交出数据。答复一个恰好 `len` 字节的数据帧，缓冲随即清零。
    fn answer<W: Write, I: RangedInput + ?Sized>(
        &mut self,
        request: &[u8],
        ctx: &TaskContext<'_>,
        writer: &mut FrameWriter<W>,
        input: &mut I,
    ) -> Result<(), Stop> {
        let request: ReadRequest = decode_control(request).map_err(|_| violation())?;
        let max_read = ctx.limits.max_read.min(MAX_READ_BYTES);
        if request.len == 0 || request.len > max_read {
            return Err(violation());
        }
        let end = request
            .offset
            .checked_add(u64::from(request.len))
            .ok_or_else(violation)?;
        if end > ctx.input_len {
            return Err(violation());
        }
        let len = request.len as usize;
        self.reply.clear();
        self.reply
            .try_reserve_exact(len)
            .map_err(|_| (Ending::Failed, Reason::Internal))?;
        self.reply.resize(len, 0);
        let charge = match input.read_at(request.offset, &mut self.reply) {
            Ok(charge) => charge,
            Err(error) => {
                self.reply.zeroize();
                return Err((Ending::Failed, read_vault_reason(error)));
            }
        };
        self.bytes_read = self.bytes_read.saturating_add(charge.bytes);
        self.read_charged = self.read_charged.saturating_add(charge.charged);
        if self.read_charged > ctx.limits.read_quota {
            self.reply.zeroize();
            return Err(violation());
        }
        let written = writer.write_frame(FrameKind::Data, &self.reply);
        self.reply.zeroize();
        written.map_err(write_stop)
    }
}

impl<'a, C> TaskSession<'a, C> {
    fn new(ctx: &'a TaskContext<'a>) -> Self {
        let identity = Identity {
            sha256: ctx.input_sha256,
            size: ctx.input_len,
            parsers: ctx.parsers,
            declared_extension: ctx.declared_extension,
        };
        Self {
            ctx,
            phase: Phase::Working,
            ir: IrChecker::new(identity, ctx.limits).with_structure(ctx.structure),
            output: 0,
            reads: ReadReplies {
                reply: Vec::new(),
                bytes_read: 0,
                read_charged: 0,
            },
            children: Vec::new(),
            digests: Vec::new(),
            child_bytes: 0,
            buf: Vec::new(),
            planned: false,
            collector: Collector::default(),
            classified: None,
        }
    }

    /// worker 发来的帧的载荷上限：`task.limits.max_frame`，且不超过 8 MiB。
    fn max_frame(&self) -> u32 {
        self.ctx.limits.max_frame.min(MAX_FRAME_BYTES)
    }

    fn drive<R, W, I, S, G>(
        &mut self,
        reader: &mut FrameReader<R>,
        writer: &mut FrameWriter<W>,
        input: &mut I,
        stager: &mut G,
        sink: &mut S,
    ) -> Result<Done, Stop>
    where
        R: Read,
        W: Write,
        I: RangedInput + ?Sized,
        G: ChildStage<Staged = C> + ?Sized,
        S: IrSink + ?Sized,
    {
        // 分类任务（`yara` 种类，ADR-0039 D92）：`task_kind = classify`，带规则源码清单；解析任务不带。
        let classify = self.ctx.yara.is_some();
        let compile_only = classify && self.ctx.yara.is_some_and(|yara| yara.compile_only);
        let mut task = Task {
            ocr: self.ctx.ocr,
            task_id: self.ctx.task_id.to_string(),
            task_kind: if classify {
                TaskKind::Classify
            } else {
                TaskKind::Parse
            },
            input_len: self.ctx.input_len,
            input_sha256: hex_lower(&self.ctx.input_sha256),
            format_hint: self.ctx.format_hint.map(str::to_string),
            read_block: input.block_size(),
            limits: self.ctx.limits,
            // 组装点：口令本非空时才带 `passwords`（契约类型是 `Vec<String>`，不由 `Zeroizing` 管）。
            passwords: (!self.ctx.passwords.is_empty()).then(|| {
                self.ctx
                    .passwords
                    .iter()
                    .map(|password| password.to_string())
                    .collect()
            }),
            yara: self.ctx.yara.cloned(),
        };
        // 规范第 8.5 节：口令只经这一帧在内存里交给 worker，“发送方序列化后的缓冲在写完后清零”。`write_control` 的载荷
        // 不清零，所以 `task` 这一帧自己序列化进 `Zeroizing` 缓冲再写；写完（无论成败）缓冲随 `Zeroizing` 清零，
        // `task` 里的 `String` 副本就地清零后再释放。
        let mut payload: Zeroizing<Vec<u8>> = Zeroizing::new(
            serde_json::to_vec(&task).map_err(|_| (Ending::Failed, Reason::Internal))?,
        );
        if classify && payload.len() > MAX_FRAME_BYTES as usize {
            // 规则源码清单序列化后放不进一个 `task` 帧（组装方已按契约的 `yara_task_fits_frame` 查过，这里只是兜底）：
            // 这份规则集对每份文档都发不出去，按 `yara_compile` 结束（不重试，本轮停止认领；`rule check` 报 `yara_too_large`），
            // 不记 `internal`（那是可重试的核心自身错误，会让每份文档都重试一遍）。
            return Err((Ending::Failed, Reason::YaraCompile));
        }
        let written = writer.write_frame(FrameKind::Task, &payload);
        payload.zeroize();
        if let Some(passwords) = task.passwords.as_mut() {
            for password in passwords.iter_mut() {
                password.zeroize();
            }
        }
        written.map_err(write_stop)?;
        loop {
            let header = reader.read_header(self.max_frame()).map_err(read_stop)?;
            let allowed = match header.kind {
                FrameKind::Done => true,
                // 分类任务（ADR-0039 D92）：`compile_only` 不取输入；`classified` 之后不再取数。
                FrameKind::Read => self.phase != Phase::Classified && !compile_only,
                // classified：只由分类任务在 `working` 下发，至多一次。
                FrameKind::Classified => classify && self.phase == Phase::Working,
                FrameKind::Child => {
                    !classify && matches!(self.phase, Phase::Working | Phase::Emitting)
                }
                FrameKind::IrHead => !classify && self.phase == Phase::Working,
                FrameKind::IrBlocks => !classify && self.phase == Phase::Emitting,
                FrameKind::IrRefs => {
                    !classify && matches!(self.phase, Phase::Emitting | Phase::Refs)
                }
                // ocr-plan：打开了 OCR 的任务、首个 ir-refs 之前、至多一次（ADR-0038 D86 第 1 点）。
                FrameKind::OcrPlan => {
                    !classify
                        && matches!(self.phase, Phase::Working | Phase::Emitting)
                        && !self.planned
                        && self.ctx.planner.is_some()
                }
                // 数据帧只在 child 之后；hello 重复；task、probe、ocr-cache 方向不符；probe-result 只由 selfcheck 发。
                // 分类任务里出现 child、IR 帧或 ocr-plan 都是协议违规（上面的 `!classify`）。
                FrameKind::Data
                | FrameKind::Hello
                | FrameKind::Task
                | FrameKind::Probe
                | FrameKind::ProbeResult
                | FrameKind::OcrCache => false,
            };
            if !allowed {
                return Err((Ending::Failed, Reason::ProtocolViolation));
            }
            if header.kind == FrameKind::Child && !self.ctx.container {
                return Err((Ending::Failed, Reason::ProtocolViolation));
            }
            self.read_control(reader, header.len)?;
            match header.kind {
                FrameKind::Read => self.handle_read(writer, input)?,
                FrameKind::Child => self.handle_child(reader, writer, input, stager)?,
                FrameKind::Classified => self.handle_classified()?,
                FrameKind::IrHead => {
                    self.ir.head(&self.buf, sink).map_err(failed)?;
                    self.phase = Phase::Emitting;
                }
                FrameKind::IrBlocks => match self.ctx.planner {
                    Some(planner) => {
                        let mut tee = OcrTee {
                            inner: &mut *sink,
                            collector: &mut self.collector,
                            planner,
                        };
                        self.ir.blocks_frame(&self.buf, &mut tee).map_err(failed)?;
                    }
                    None => self.ir.blocks_frame(&self.buf, sink).map_err(failed)?,
                },
                FrameKind::IrRefs => {
                    // ir-refs 之后不再有块：最后一张图的子块已收齐。
                    self.close_ocr();
                    self.ir
                        .refs_frame(&self.buf, &self.digests, sink)
                        .map_err(failed)?;
                    self.phase = Phase::Refs;
                }
                FrameKind::OcrPlan => self.handle_ocr_plan(writer)?,
                FrameKind::Done => {
                    self.close_ocr();
                    return self.handle_done(sink);
                }
                _ => return Err((Ending::Failed, Reason::Internal)),
            }
        }
    }

    /// 不会再有块了（`ir-refs` 或 `done`）：收集器里的最后一张图交去写缓存。worker 中途崩溃或被强杀时不调用：最后那张图
    /// 的子块可能没收齐，丢弃。
    fn close_ocr(&mut self) {
        if let Some(planner) = self.ctx.planner
            && let Some((key, lines)) = self.collector.close()
        {
            planner.store(key, lines);
        }
    }

    /// 读一个控制帧的载荷：先按累计输出判断（分配之前），再读进 `buf`。
    fn read_control<R: Read>(&mut self, reader: &mut FrameReader<R>, len: u32) -> Result<(), Stop> {
        let total = self
            .output
            .checked_add(u64::from(len))
            .filter(|total| *total <= self.ctx.limits.max_output)
            .ok_or((Ending::Failed, Reason::OutputLimit))?;
        reader.read_payload(&mut self.buf).map_err(read_stop)?;
        self.output = total;
        Ok(())
    }

    /// `read`（规范第 8.6 节）：`working`、`emitting`、`refs` 下的取数，经 [`ReadReplies::answer`]。
    fn handle_read<W: Write, I: RangedInput + ?Sized>(
        &mut self,
        writer: &mut FrameWriter<W>,
        input: &mut I,
    ) -> Result<(), Stop> {
        self.reads.answer(&self.buf, self.ctx, writer, input)
    }

    /// `child`（规范第 8.7、10 节）：编号连续、声明的哈希格式（可以不带，切片 5 起）、预算（个数与字节，单任务与整棵树的
    /// 剩余额度已折进 `limits`）、可用空间，然后把随后的数据帧流式交给暂存，核对长度；哈希以暂存时重算的为准
    /// （带了声明值时暂存自己比对，这里再兜底一次）。
    #[allow(clippy::too_many_arguments)]
    fn handle_child<R, W, I, G>(
        &mut self,
        reader: &mut FrameReader<R>,
        writer: &mut FrameWriter<W>,
        input: &mut I,
        stager: &mut G,
    ) -> Result<(), Stop>
    where
        R: Read,
        W: Write,
        I: RangedInput + ?Sized,
        G: ChildStage<Staged = C> + ?Sized,
    {
        let header: ChildHeader = decode_control(&self.buf).map_err(|_| violation())?;
        if header.index as usize != self.digests.len() {
            return Err(violation());
        }
        let declared = header
            .sha256
            .as_deref()
            .map(|text| parse_sha256(text).ok_or_else(violation))
            .transpose()?;
        let count = u32::try_from(self.digests.len()).unwrap_or(u32::MAX);
        if count >= self.ctx.limits.max_children {
            return Err((Ending::Failed, Reason::ArchiveLimit));
        }
        let bytes = self
            .child_bytes
            .checked_add(header.size)
            .filter(|total| *total <= self.ctx.limits.max_child_bytes)
            .ok_or((Ending::Failed, Reason::ArchiveLimit))?;
        if !stager.reserve_space(header.size) {
            return Err((Ending::Failed, Reason::InsufficientSpace));
        }
        self.digests
            .try_reserve(1)
            .and_then(|()| self.children.try_reserve(1))
            .map_err(|_| (Ending::Failed, Reason::Internal))?;
        let max_frame = self.max_frame();
        let TaskSession {
            ctx, output, reads, ..
        } = self;
        let mut stream = ChildStream {
            reader,
            writer,
            input,
            reads,
            ctx,
            output,
            remaining: header.size,
            max_frame,
            fault: None,
        };
        let staged = stager.stage(declared.as_ref(), header.size, &mut stream);
        // 数据流本身的违规（别的帧插进来、数据帧超出声明、截断、管道错误）优先于暂存给出的错误。
        if let Some(fault) = stream.fault {
            return Err(fault);
        }
        let (object, sha256) =
            staged.map_err(|error| (Ending::Failed, stage_vault_reason(error)))?;
        if stream.remaining != 0 || stream.reader.payload_remaining() != 0 {
            // 暂存没有读完声明的字节却报告成功：核心一侧的错误。
            return Err((Ending::Failed, Reason::Internal));
        }
        if declared.is_some_and(|declared| declared != sha256) {
            // 声明了哈希而暂存没有比对出不一致：核心一侧的缺陷，按协议违规处理这次结果。
            return Err(violation());
        }
        self.digests.push(ChildDigest {
            sha256,
            size: header.size,
        });
        self.children.push(StagedOf {
            object,
            sha256,
            size: header.size,
        });
        self.child_bytes = bytes;
        Ok(())
    }

    /// `ocr-plan`（ADR-0038 D86 第 1、2 点）：核对清单（1 至上限项、键是 64 位小写十六进制且不重复、像素数至少 1），查本文档的
    /// 缓存，按未命中的项数定下续期次数的上限（时限按完成的项兑现，不一次给足），答复 `ocr-cache`。命中项的行放不进一帧时按未命中处理（D86 第 1 点）。答复里有 OCR 的
    /// 明文：自己序列化进清零的缓冲再写，写完清零。
    fn handle_ocr_plan<W: Write>(&mut self, writer: &mut FrameWriter<W>) -> Result<(), Stop> {
        let planner = self.ctx.planner.ok_or_else(violation)?;
        self.planned = true;
        let plan: OcrPlan = decode_control(&self.buf).map_err(|_| violation())?;
        if plan.items.is_empty() || plan.items.len() > OCR_PLAN_MAX_ITEMS {
            return Err(violation());
        }
        let mut keys = std::collections::HashSet::with_capacity(plan.items.len());
        for item in &plan.items {
            let key = parse_sha256(&item.key).ok_or_else(violation)?;
            if item.pixels == 0 || !keys.insert(key) {
                return Err(violation());
            }
        }
        // 留出余量给 budget_ms 与 JSON 外壳：命中项累加到这里为止。
        let room = (MAX_FRAME_BYTES as usize).saturating_sub(4096);
        let mut used = 0usize;
        let mut hits: Vec<OcrCacheHit> = Vec::new();
        for (index, item) in plan.items.iter().enumerate() {
            let Some(key) = parse_sha256(&item.key) else {
                continue;
            };
            let Some(lines) = planner.cached(&key) else {
                continue;
            };
            if lines.len() > clairmap_contracts::worker::OCR_CACHE_MAX_LINES {
                continue;
            }
            // 粗估本项序列化后的长度（文本按 JSON 转义最坏 6 倍，另加每行的数值字段）。
            let estimate = lines
                .iter()
                .map(|line| line.text.len().saturating_mul(6).saturating_add(160))
                .sum::<usize>()
                .saturating_add(32);
            if used.saturating_add(estimate) > room {
                continue;
            }
            used += estimate;
            hits.push(OcrCacheHit {
                item: u32::try_from(index).map_err(|_| violation())?,
                lines: lines.to_vec(),
            });
        }
        let misses = u32::try_from(plan.items.len() - hits.len()).unwrap_or(u32::MAX);
        let (per_item_ms, max_budget_ms) = planner.plan(misses);
        let mut reply = OcrCacheReply {
            per_item_ms,
            max_budget_ms,
            hits,
        };
        let payload = serde_json::to_vec(&reply).map(Zeroizing::new);
        for hit in &mut reply.hits {
            for line in &mut hit.lines {
                line.text.zeroize();
            }
        }
        let mut payload = payload.map_err(|_| (Ending::Failed, Reason::Internal))?;
        let written = writer.write_frame(FrameKind::OcrCache, &payload);
        payload.zeroize();
        written.map_err(write_stop)
    }

    /// `classified`（ADR-0039 D92 第 2 点）：分类任务唯一的 `classified` 帧。载荷按契约严格解析（只有下标、代码与行号，
    /// 没有文字字段）；`hits` 升序、唯一，每个下标小于源码条数；`errors` 的下标同样有界、升序、唯一，行号在 1 到该条源码的
    /// 行数之间；
    /// 编译有错时不可能有命中（worker 编译失败就不扫描），两者并带是违规；`compile_only` 时不得有命中。
    fn handle_classified(&mut self) -> Result<(), Stop> {
        let yara = self.ctx.yara.ok_or_else(violation)?;
        let classified: Classified = decode_control(&self.buf).map_err(|_| violation())?;
        let count = yara.sources.len();
        let mut previous: Option<u32> = None;
        for &hit in &classified.hits {
            if (hit as usize) >= count || previous.is_some_and(|last| last >= hit) {
                return Err(violation());
            }
            previous = Some(hit);
        }
        // 编译错误：worker 每条源码至多报一条（引擎对一条源码只给一个错误），按源码顺序给出，所以下标严格升序、唯一；
        // 行号从 1 起（`kinds::yara::engine::line_of`），0 不是合法的行号。
        let mut previous: Option<u32> = None;
        for error in &classified.errors {
            let Some(source) = yara.sources.get(error.index as usize) else {
                return Err(violation());
            };
            if previous.is_some_and(|last| last >= error.index) {
                return Err(violation());
            }
            previous = Some(error.index);
            if let Some(line) = error.line
                && (line == 0 || u64::from(line) > yara_source_lines(&source.source) as u64)
            {
                return Err(violation());
            }
        }
        if (!classified.errors.is_empty() || yara.compile_only) && !classified.hits.is_empty() {
            return Err(violation());
        }
        self.classified = Some(classified);
        self.phase = Phase::Classified;
        Ok(())
    }

    /// 分类任务的 `done`（ADR-0039 D92）：只有 `ok` 与 `failed` 两种状态，不带改派目标与口令下标。`ok` 要求已收到
    /// `classified`；取数配额不够时 worker 标 `truncated`——没扫完全部输入不算分类，按 `output_limit` 失败；其余质量标记、
    /// 非零的计数与告警都不该出现（这个种类不产出块与子文件）。`failed`（自查不符、扫描出错）时不采用任何 `classified`。
    fn handle_classify_done(&mut self, done: Done) -> Result<Done, Stop> {
        if done.redirect_to.is_some() || done.password_index.is_some() {
            return Err(violation());
        }
        match done.status {
            DoneStatus::Ok if self.phase == Phase::Classified => {
                if done.quality.contains(&QualityFlag::Truncated) {
                    return Err((Ending::Failed, Reason::OutputLimit));
                }
                if !done.quality.is_empty()
                    || done.stats != DoneStats::default()
                    || done.warnings != DoneWarnings::default()
                {
                    return Err(violation());
                }
                Ok(done)
            }
            DoneStatus::Failed => {
                self.classified = None;
                Ok(done)
            }
            // 没收到 classified 就结束，或这个种类不会报告的状态。
            DoneStatus::Ok
            | DoneStatus::Redirect
            | DoneStatus::Unsupported
            | DoneStatus::PasswordRequired
            | DoneStatus::ArchiveLimit => Err(violation()),
        }
    }

    /// `done`（规范第 8.4、8.5 节）。
    fn handle_done<S: IrSink + ?Sized>(&mut self, sink: &mut S) -> Result<Done, Stop> {
        let done: Done = decode_control(&self.buf).map_err(|_| violation())?;
        if self.ctx.yara.is_some() {
            return self.handle_classify_done(done);
        }
        let children = u32::try_from(self.digests.len()).unwrap_or(u32::MAX);
        // 先查状态机（协议违规），再查内容。
        match done.status {
            // ok 与 password_required 都要求已收到 ir-head（D63 第 3 点，切片 5 起）。
            DoneStatus::Ok | DoneStatus::PasswordRequired if self.phase == Phase::Working => {
                return Err(violation());
            }
            // 改派只允许在发出任何 child 或 IR 帧之前（规范第 7.5 节）。
            DoneStatus::Redirect if self.phase != Phase::Working || children > 0 => {
                return Err(violation());
            }
            _ => {}
        }
        // 可用的候选口令的下标必须落在 task.passwords 之内（空口令本时任何下标都越界）。
        if done
            .password_index
            .is_some_and(|index| index as usize >= self.ctx.passwords.len())
        {
            return Err(violation());
        }
        self.ir.check_done(&done, children).map_err(failed)?;
        // 两种带 IR 的结束方式都把 IR 交给落库接口（password_required 的提交路径由调用方走 Lane::commit_blocked）。
        if matches!(done.status, DoneStatus::Ok | DoneStatus::PasswordRequired) {
            sink.done_stats(&done.stats).map_err(failed)?;
            sink.finish(&done.quality).map_err(failed)?;
        }
        Ok(done)
    }

    fn finish(mut self, result: Result<Done, Stop>) -> TaskEnd<C> {
        self.buf.zeroize();
        self.reads.reply.zeroize();
        let mut outcome = AttemptOutcome::bare(AttemptResult::Failed, None);
        outcome.bytes_read = self.reads.bytes_read;
        outcome.read_charged = self.reads.read_charged;
        outcome.output_bytes = self.output;
        outcome.children = self.digests.len() as u64;
        outcome.child_bytes = self.child_bytes;
        let mut end = TaskEnd {
            ending: Ending::Done,
            outcome,
            children: mem::take(&mut self.children),
            redirect_to: None,
            password_index: None,
            classified: None,
        };
        match result {
            Ok(done) => {
                let outcome = &mut end.outcome;
                outcome.truncated = done.quality.contains(&QualityFlag::Truncated);
                outcome.omitted_blocks = u64::from(done.stats.omitted_blocks);
                outcome.omitted_children = u64::from(done.stats.omitted_children);
                outcome.warnings = Some(done.warnings);
                let (result, reason) = match done.status {
                    DoneStatus::Ok => (AttemptResult::Done, None),
                    DoneStatus::Unsupported => (AttemptResult::Unsupported, None),
                    DoneStatus::PasswordRequired => (AttemptResult::Blocked, None),
                    DoneStatus::Failed => (AttemptResult::Failed, Some(Reason::ParseError)),
                    // worker 判定的炸弹特征（D62 第 2 点）：与 failed 同样丢弃 IR 与子文件，原因记 archive_limit（不重试）。
                    DoneStatus::ArchiveLimit => (AttemptResult::Failed, Some(Reason::ArchiveLimit)),
                    DoneStatus::Redirect => (AttemptResult::Redirected, None),
                };
                outcome.result = result;
                outcome.reason = reason;
                if self.ctx.yara.is_some() {
                    // 分类任务（ADR-0039 D92）：没有 IR 与子文件。编译有错时任务失败、原因 `yara_compile`（不重试：同一规则集对
                    // 每份文档都编译不过），错误清单照样带回给调用方；成功时解析器标识记分类器。
                    end.classified = self.classified.take();
                    if result == AttemptResult::Done
                        && let Some(classified) = &end.classified
                    {
                        if classified.errors.is_empty() {
                            outcome.parser = Some(yara_classifier());
                        } else {
                            outcome.result = AttemptResult::Failed;
                            outcome.reason = Some(Reason::YaraCompile);
                        }
                    }
                    return end;
                }
                if matches!(result, AttemptResult::Done | AttemptResult::Blocked) {
                    outcome.parser = self.ir.parser().cloned();
                } else {
                    // 其他状态（failed、archive_limit、unsupported、redirect）下已收到的 IR 与暂存的子文件一律丢弃
                    // （规范第 8.4 节）；blocked（password_required）保留：部分加密的容器先展开能展开的（D63 第 3 点）。
                    end.children.clear();
                }
                // 改派的族；unsupported 时是容器内细分后认出的族（写进结果行的 detected）。
                end.redirect_to = done.redirect_to.filter(|_| {
                    matches!(
                        result,
                        AttemptResult::Redirected | AttemptResult::Unsupported
                    )
                });
                end.password_index = done.password_index;
            }
            Err((ending, reason)) => end.fail(ending, reason),
        }
        end
    }
}

fn violation() -> Stop {
    (Ending::Failed, Reason::ProtocolViolation)
}

/// 一条 YARA 源码的行数：换行符的个数，末尾不是换行时再加一；空源码为 0（与 worker 一侧
/// `kinds::yara::engine::line_count` 是同一个定义）。`classified.errors[].line` 以它为界。
fn yara_source_lines(source: &str) -> usize {
    if source.is_empty() {
        return 0;
    }
    source.bytes().filter(|&byte| byte == b'\n').count() + usize::from(!source.ends_with('\n'))
}

fn failed(reason: Reason) -> Stop {
    (Ending::Failed, reason)
}

/// 读帧失败映射到会话的结局（规范第 8.4、8.9 节）。
fn read_stop(error: ReadError) -> Stop {
    match error {
        ReadError::Closed | ReadError::Truncated => (Ending::Closed, Reason::ProtocolViolation),
        ReadError::Io(_) => (Ending::Io, Reason::Crashed),
        ReadError::ZeroLength | ReadError::TooLong | ReadError::UnknownKind => violation(),
        ReadError::OutOfMemory => (Ending::Failed, Reason::Internal),
    }
}

fn write_stop(error: super::frame_io::WriteError) -> Stop {
    match error {
        super::frame_io::WriteError::Io(_) => (Ending::Io, Reason::Crashed),
        _ => (Ending::Failed, Reason::Internal),
    }
}

/// 取数失败的原因（规范第 8.6、9 节）：认证失败与对象缺失 `integrity`，被占用 `locked`，其余是核心自身的错误。
fn read_vault_reason(error: VaultError) -> Reason {
    match error {
        VaultError::Integrity | VaultError::Missing => Reason::Integrity,
        VaultError::Locked => Reason::Locked,
        // 其余（含轨道 B 以后可能新增的变体）都是核心自身的错误。
        _ => Reason::Internal,
    }
}

/// 暂存失败的原因（规范第 8.7、10 节）：长度或哈希与声明不符（`SourceChanged`）、数据流读不下去（`SourceRead`，即 worker 的
/// 数据帧流中断；通常 [`ChildStream`] 已先记下更具体的原因）都是协议违规，写满是 `insufficient_space`，其余是核心自身的错误。
/// 与轨道 B 的约定一致。
fn stage_vault_reason(error: VaultError) -> Reason {
    match error {
        VaultError::SourceChanged | VaultError::SourceRead { .. } => Reason::ProtocolViolation,
        VaultError::StorageFull => Reason::InsufficientSpace,
        VaultError::Locked => Reason::Locked,
        _ => Reason::Internal,
    }
}

/// `child` 之后的数据帧拼成的流：恰好 `remaining` 字节后返回 EOF。数据帧之外，`child_data` 里允许 worker 夹着 `read` 帧
/// （`child_reading`，规范第 8.4、8.6 节；切片 5 第五轮：成员比 worker 的输入缓存大时要边取数边解压边发）：载荷计入
/// 累计输出，检查、读出与答复经 [`ReadReplies::answer`]，与其他状态下的 `read` 一套，答复后继续收数据帧，已传的字节数不变。
/// 其余的帧、超出声明的数据帧、截断与管道错误都记进 `fault` 并让读取失败（错误文字固定，不含任何输入）。数据不额外分配：
/// 载荷直接读进暂存给的缓冲。
struct ChildStream<'r, R, W, I: ?Sized> {
    reader: &'r mut FrameReader<R>,
    writer: &'r mut FrameWriter<W>,
    input: &'r mut I,
    reads: &'r mut ReadReplies,
    ctx: &'r TaskContext<'r>,
    /// 会话计入 `max_output` 的字节（`read` 帧的载荷算进去）。
    output: &'r mut u64,
    remaining: u64,
    max_frame: u32,
    fault: Option<Stop>,
}

impl<R: Read, W: Write, I: RangedInput + ?Sized> ChildStream<'_, R, W, I> {
    fn broken(&mut self, stop: Stop) -> io::Error {
        self.fault = Some(stop);
        io::Error::other("子文件的数据流中断")
    }

    /// `child_data` 里的一个 `read` 帧（帧头已读）：载荷计入累计输出，再按第 8.6 节答复。
    fn answer_read(&mut self, len: u32) -> Result<(), Stop> {
        let total = (*self.output)
            .checked_add(u64::from(len))
            .filter(|total| *total <= self.ctx.limits.max_output)
            .ok_or((Ending::Failed, Reason::OutputLimit))?;
        let mut payload = Vec::new();
        self.reader.read_payload(&mut payload).map_err(read_stop)?;
        *self.output = total;
        self.reads
            .answer(&payload, self.ctx, self.writer, self.input)
    }
}

impl<R: Read, W: Write, I: RangedInput + ?Sized> Read for ChildStream<'_, R, W, I> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.fault.is_some() {
            return Err(io::Error::other("子文件的数据流中断"));
        }
        if out.is_empty() {
            return Ok(0);
        }
        loop {
            if self.reader.payload_remaining() > 0 {
                return match self.reader.read_payload_chunk(out) {
                    Ok(n) => {
                        self.remaining = self.remaining.saturating_sub(n as u64);
                        Ok(n)
                    }
                    Err(error) => Err(self.broken(read_stop(error))),
                };
            }
            if self.remaining == 0 {
                return Ok(0);
            }
            match self.reader.read_header(self.max_frame) {
                Ok(header) if header.kind == FrameKind::Read => {
                    if let Err(stop) = self.answer_read(header.len) {
                        return Err(self.broken(stop));
                    }
                }
                Ok(header) if header.kind != FrameKind::Data => {
                    return Err(self.broken(violation()));
                }
                // 数据帧总字节必须恰好等于声明的 size（规范第 8.7 节）：`read` 帧与它的答复不算在内。
                Ok(header) if u64::from(header.len) > self.remaining => {
                    return Err(self.broken(violation()));
                }
                Ok(_) => {}
                Err(error) => return Err(self.broken(read_stop(error))),
            }
        }
    }
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod tests;
