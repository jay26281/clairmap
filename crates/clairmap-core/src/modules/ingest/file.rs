//! 单个文件的处理（设计 6.4、6.7、6.9；ING-003、005、007、008、010、012）：打开、读取、哈希、判重与复用、写入对象存储。
//!
//! [`process_file`] 对遍历产出的一个“要读取”的条目做完整的一遍，返回 [`FileOutcome`]：
//!
//! 1. `source::open_regular` 安全打开（不跟随链接、复核句柄与最终路径）；打开后、读内容之前，文件标识命中受保护集合
//!    （本机的主密钥、项目密钥、项目库、客户端记录，含硬链接形式的副本）就记 `skipped(own_data)`；
//! 2. Windows 上对已打开成功的普通文件读 `Zone.Identifier` 下载来源流（D31，红线 2 的唯一例外，用户 2026-11-30 批准）：
//!    先读至多 4096 字节**原始字节**，原样保存作为证据；再调用平台层的纯字符串函数 `parse_zone_identifier`（xtask R11：
//!    整个导入模块只有这里可以调用）取出 `ZoneId`、`ReferrerUrl`、`HostUrl`，分别存进 `zone_id`、`referrer_url`、`origin_url`。
//!    格式异常整体忽略（解析字段全空，原始字节仍保存）；读不到当作没有来源信息。URL 常带签名参数，按可能含令牌的敏感值
//!    处理：放在 `Zeroizing` 里、`Debug` 不输出，不进审计、进度与错误信息，只存进加密库与命令结果；
//! 3. **一律有界读取**：读取上限是打开时的长度加 1，多读到一个字节、或少读，都是 `source_changed`。
//!    - 快路径（≤ [`INLINE_MAX`] = 4 MiB）：读进一个恰好 `长度 + 1` 字节的 `Zeroizing` 缓冲（一次分配、永不扩容，
//!      扩容会把明文旧缓冲留在堆上），算 SHA-256 与对象 ID，判重与复用，需要写则 `Vault::store_bytes`；
//!    - 两遍路径（更大的文件）：第一遍 `hash_stream` 流式算哈希与长度；判重与复用同上；需要写则重新 `open_regular`，
//!      先比较长度、修改时间与文件标识，不符直接 `source_changed`，再 `Vault::store_stream`，边加密边重算哈希并与第一遍比对；
//!      两条路径的产物完全相同（测试跨 4 MiB 两侧逐字节对比 `document_id` 与解密结果）；
//! 4. **判重与复用**（设计 4.3）：库里有文档行做便宜的检查，缺失或损坏就 `Replace` 重写（计入 `repaired`）；库里没有行而
//!    盘上有对象（崩溃遗留的孤儿）做完整校验，通过才沿用，否则重写（[`plan_object`]）；
//! 5. **批内 `InFlight`**：同内容的后到线程等待先到者发布，不重复写；先到者失败则后到者自己重试；
//! 6. **写前预检**：新对象写入前，`大小 + SPACE_RESERVE + 在途字节 > 数据卷可用空间` 记 `failed(insufficient_space)`
//!    （续导会重试）；
//! 7. 错误按 6.9 分类：`io::Error` 只经 `ErrorKind` 与 `raw_os_error` 映射为原因码（[`io_reason`]）；磁盘写满、项目目录不见、
//!    完整性问题是致命错误（[`FileOutcome::Fatal`]），其余是条目级失败。
//!
//! 备用数据流（ADR-0036 D67，ingest.md 第 9.1 节）：收流时 [`process_file`] 在读内容之前基于已复核的句柄枚举宿主的流（[`HostStreams`]），
//! 流水线再对每条流调用 [`process_stream`]：打开后核对与宿主是同一个文件，之后的读取、判重与写入与普通文件共用 `read_opened`。
//! 续导时宿主已完成而它的流要重试，用 [`host_streams`] 只枚举、不读宿主。
//!
//! 数据库提交在流水线里：本文件只写对象文件，不写库（只对 `ing_document` 做只读的存在性查询）。名称、路径与内容不进错误信息。

use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use clairmap_contracts::ingest::codes::reason;
use clairmap_platform::source::{
    self, AlternateStream, FileId, OpenError, Opened, SourceMeta, ZoneInfo,
};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::content::{
    FileOrigin, ObjectPlan, ObjectState, Prepared, document_id_of, plan_object, stored_len_for,
};
use super::error::IngestError;
use super::request::{ImportPlan, ProtectedSet};
use super::walk::WalkItem;
use super::{INLINE_MAX, SPACE_RESERVE, WINDOW};
use crate::infra::crypto::object::ObjectId;
use crate::infra::db::Db;
use crate::infra::ids::HmacIds;
use crate::infra::vault::{Expect, HashOutcome, Vault, VaultError, hash_stream};

// ---------------------------------------------------------------------------------------------
// 错误分类（设计 6.9）
// ---------------------------------------------------------------------------------------------

/// `io::Error`（只经种类与系统错误码）映射为条目的原因码：Windows 的共享冲突（32、33）是 `locked`，
/// 不存在、无权限、名称无效、空间不足各一类，其余是 `io_error`。
pub(crate) fn io_reason(kind: io::ErrorKind, os_code: Option<i32>) -> &'static str {
    // ERROR_SHARING_VIOLATION、ERROR_LOCK_VIOLATION：被其他程序独占。
    if cfg!(windows) && matches!(os_code, Some(32 | 33)) {
        return reason::LOCKED;
    }
    match kind {
        io::ErrorKind::NotFound => reason::NOT_FOUND,
        io::ErrorKind::PermissionDenied => reason::PERMISSION_DENIED,
        io::ErrorKind::InvalidFilename => reason::INVALID_NAME,
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => reason::INSUFFICIENT_SPACE,
        _ => reason::IO_ERROR,
    }
}

/// 对象存储错误转成处理结果：磁盘写满、项目目录不见、完整性问题是致命错误；源文件在两遍之间变了与读源文件失败是条目级失败。
pub(crate) fn vault_outcome(error: VaultError) -> FileOutcome {
    match error {
        VaultError::StorageFull | VaultError::ProjectGone | VaultError::Integrity => {
            FileOutcome::Fatal(IngestError::Vault(error))
        }
        VaultError::SourceChanged => FileOutcome::Failed(reason::SOURCE_CHANGED),
        VaultError::SourceRead { kind, os_code } => FileOutcome::Failed(io_reason(kind, os_code)),
        // 对象文件被别的程序占用（Windows 共享冲突、锁冲突）：不是损坏，条目 failed(locked)，重跑即可
        VaultError::Locked => FileOutcome::Failed(reason::LOCKED),
        // 对象存储自己的读写失败（暂存、发布）：对用户同样是 `failed(io_error)`，但与源文件读取失败、占用、空间不足分开，
        // 流水线按遍历序数连续的次数，连续 `STORAGE_IO_ABORT_STREAK` 个升级为致命（`error_class = storage_io`）
        VaultError::Io { .. } => FileOutcome::StoreFailed(error),
        VaultError::Missing | VaultError::TooLarge => FileOutcome::Failed(reason::IO_ERROR),
    }
}

/// 打开失败转成处理结果：云占位是跳过（打开会联网下载），路径变了是失败，其余按 I/O 错误分类。
pub(crate) fn open_outcome(error: OpenError) -> FileOutcome {
    match error {
        OpenError::Io(error) => FileOutcome::Failed(io_reason(error.kind(), error.raw_os_error())),
        OpenError::NotRegular(_) | OpenError::PathChanged => {
            FileOutcome::Failed(reason::PATH_CHANGED)
        }
        OpenError::CloudPlaceholder => FileOutcome::Skipped(reason::CLOUD_PLACEHOLDER),
    }
}

// ---------------------------------------------------------------------------------------------
// 结果
// ---------------------------------------------------------------------------------------------

/// 读取并准备好的一个文件（或一条备用数据流）：对象已在盘上，等待提交线程在事务里记录。
pub(crate) struct ReadyFile {
    /// 哈希、ID 与对象状态（`written`、`repaired` 供批次计数用）。
    pub(crate) prepared: Prepared,
    /// 从打开的句柄读到的元数据（修改时间、创建时间；长度等于读取到的字节数）。
    pub(crate) meta: SourceMeta,
    /// 读取到的字节数。
    pub(crate) size: u64,
    /// `Zone.Identifier` 数据流的原始字节（至多 4096 字节，仅 Windows；可能含令牌，原样保存作为证据，D31）。
    pub(crate) zone_raw: Option<Zeroizing<Vec<u8>>>,
    /// 从 `zone_raw` 解析出的下载来源；没有数据流或格式异常（整体忽略）时为 `None`。
    pub(crate) zone: Option<ZoneMeta>,
    /// 宿主文件上枚举到的备用数据流（ADR-0036 D67）：收流（没有 `--no-streams`）的普通文件才有；流本身的结果为 `None`。
    pub(crate) streams: Option<Box<HostStreams>>,
}

/// 一个普通文件上枚举到的备用数据流（ADR-0036 D67）：宿主句柄的标识（打开每条流后核对用）与流的清单（名称不可信）。
pub(crate) struct HostStreams {
    /// 宿主文件句柄的标识（卷序列号与文件 ID）。
    pub(crate) id: FileId,
    /// 有名的 `$DATA` 流（不含主数据流与 `Zone.Identifier`），按系统给出的顺序。枚举失败时为空（当作没有流）。
    pub(crate) listed: Vec<AlternateStream>,
}

impl fmt::Debug for HostStreams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // 不输出流名（红线 1）。
        f.debug_struct("HostStreams")
            .field("id", &self.id)
            .field("listed", &self.listed.len())
            .finish()
    }
}

/// 从 `Zone.Identifier` 解析出的三项（D31）。两个 URL 可能含令牌，放在 `Zeroizing` 里，`Debug` 只说有没有。
pub(crate) struct ZoneMeta {
    /// `ZoneId`（3 表示来自互联网）。
    pub(crate) zone_id: Option<u32>,
    /// `HostUrl`，存进出处的 `origin_url`。
    pub(crate) origin_url: Option<Zeroizing<String>>,
    /// `ReferrerUrl`。
    pub(crate) referrer_url: Option<Zeroizing<String>>,
}

impl From<ZoneInfo> for ZoneMeta {
    fn from(info: ZoneInfo) -> Self {
        Self {
            zone_id: info.zone_id,
            origin_url: info.host_url.map(Zeroizing::new),
            referrer_url: info.referrer_url.map(Zeroizing::new),
        }
    }
}

impl fmt::Debug for ZoneMeta {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // URL 可能带令牌，不输出内容。
        f.debug_struct("ZoneMeta")
            .field("zone_id", &self.zone_id)
            .field("has_origin_url", &self.origin_url.is_some())
            .field("has_referrer_url", &self.referrer_url.is_some())
            .finish()
    }
}

impl fmt::Debug for ReadyFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // 不输出来源数据流内容（可能含令牌）与哈希；`ZoneMeta` 的 `Debug` 也不输出 URL。
        f.debug_struct("ReadyFile")
            .field("prepared", &self.prepared)
            .field("size", &self.size)
            .field(
                "zone_raw_bytes",
                &self.zone_raw.as_ref().map(|raw| raw.len()),
            )
            .field("zone", &self.zone)
            .field("streams", &self.streams)
            .finish_non_exhaustive()
    }
}

/// [`process_file`] 的结果。
#[derive(Debug)]
pub(crate) enum FileOutcome {
    /// 对象已就绪。
    Ready(ReadyFile),
    /// 跳过，带原因码（`own_data`、`too_large`、`cloud_placeholder`）。
    Skipped(&'static str),
    /// 条目级失败，带原因码；续导会重试。
    Failed(&'static str),
    /// 对象存储自己的读写失败（暂存、发布，[`VaultError::Io`]）：对用户是 `failed(io_error)`，但与源文件读取失败分开——
    /// 流水线按遍历序数连续的次数，连续 [`STORAGE_IO_ABORT_STREAK`](super::STORAGE_IO_ABORT_STREAK) 个升级为致命（`error_class = storage_io`）。
    /// 源文件读取失败、Windows 共享冲突与锁冲突（[`VaultError::Locked`]）、空间不足都不是它。
    StoreFailed(VaultError),
    /// 致命错误：磁盘写满、项目目录不见、完整性问题、数据库读失败。流水线设中止标志并中止。
    Fatal(IngestError),
}

/// 由遍历条目与读取结果拼出出处信息（路径与名称是展示形式；`Zone.Identifier` 带原始字节与解析出的三项，D31）。
pub(crate) fn file_origin<'a>(
    item: &'a WalkItem,
    ready: &'a ReadyFile,
    provenance_id: &'a str,
) -> FileOrigin<'a> {
    FileOrigin {
        provenance_id,
        method: item.method,
        parent_document_id: None,
        relation: None,
        abs_path: &item.shown.abs,
        path_raw: item.shown.abs_raw.as_deref(),
        rel_path: item.shown.rel.as_deref(),
        file_name: &item.shown.name,
        size: Some(ready.size),
        modified_ms: ready.meta.modified_ms,
        created_ms: ready.meta.created_ms,
        zone_raw: ready.zone_raw.as_ref().map(|raw| raw.as_slice()),
        origin_url: ready
            .zone
            .as_ref()
            .and_then(|zone| zone.origin_url.as_ref())
            .map(|url| url.as_str()),
        referrer_url: ready
            .zone
            .as_ref()
            .and_then(|zone| zone.referrer_url.as_ref())
            .map(|url| url.as_str()),
        zone_id: ready.zone.as_ref().and_then(|zone| zone.zone_id),
    }
}

// ---------------------------------------------------------------------------------------------
// 批内共享状态：InFlight、可用空间、读取心跳
// ---------------------------------------------------------------------------------------------

/// 已发布对象的记忆上限：同一批里同内容的后到者在这个窗口内能直接沿用先到者的结果，之后退回到 [`plan_object`]。
const DONE_CAP: usize = WINDOW;

#[derive(Default)]
struct InFlightState {
    busy: HashSet<[u8; 32]>,
    done: HashMap<[u8; 32], ObjectState>,
    order: VecDeque<[u8; 32]>,
}

/// 批内“对象 ID → 进行中 / 已发布”的登记：同内容的后到线程等待先到者，不重复写。
pub(crate) struct InFlight {
    state: Mutex<InFlightState>,
    changed: Condvar,
}

impl Default for InFlight {
    fn default() -> Self {
        Self {
            state: Mutex::new(InFlightState::default()),
            changed: Condvar::new(),
        }
    }
}

/// [`InFlight::claim`] 的结果。
pub(crate) enum Claim<'a> {
    /// 本线程负责这个对象：判重、写入，之后调用 [`Ticket::publish`]；丢弃票据等于失败，等待者会有一个接手。
    Owner(Ticket<'a>),
    /// 另一个线程已经发布了这个对象（状态里 `written` 与 `repaired` 为假）。
    Published(ObjectState),
}

/// 负责一个对象的票据。
pub(crate) struct Ticket<'a> {
    owner: &'a InFlight,
    id: [u8; 32],
    finished: bool,
}

impl InFlight {
    /// 登记要处理 `id`：没有人在处理就成为负责人；有人在处理就等它结束——成功发布则直接得到结果，失败则自己接手。
    pub(crate) fn claim(&self, id: &ObjectId) -> Claim<'_> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some(done) = state.done.get(&id.0) {
                return Claim::Published(*done);
            }
            if state.busy.insert(id.0) {
                return Claim::Owner(Ticket {
                    owner: self,
                    id: id.0,
                    finished: false,
                });
            }
            state = self
                .changed
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// 正在处理中的对象数（测试用）。
    #[cfg(test)]
    pub(crate) fn busy_count(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .busy
            .len()
    }
}

impl Ticket<'_> {
    /// 对象已就绪（新写入的或沿用的健康对象）：记下结果，唤醒等待者。
    pub(crate) fn publish(mut self, state: ObjectState) {
        let shared = ObjectState {
            written: false,
            repaired: false,
            ..state
        };
        let mut guard = self
            .owner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        guard.busy.remove(&self.id);
        if guard.done.insert(self.id, shared).is_none() {
            guard.order.push_back(self.id);
            while guard.order.len() > DONE_CAP {
                if let Some(oldest) = guard.order.pop_front() {
                    guard.done.remove(&oldest);
                }
            }
        }
        self.finished = true;
        drop(guard);
        self.owner.changed.notify_all();
    }
}

impl Drop for Ticket<'_> {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        let mut guard = self
            .owner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        guard.busy.remove(&self.id);
        drop(guard);
        self.owner.changed.notify_all();
    }
}

/// 可用空间的查询函数：给一个目录，返回它所在卷当前用户的可用字节数。
type SpaceProbe = Box<dyn Fn(&Path) -> io::Result<u64> + Send + Sync>;

/// 写前的可用空间预检（设计 6.1 末条）：`大小 + SPACE_RESERVE + 在途字节 > 可用空间` 就拒绝。
pub(crate) struct SpaceGuard {
    dir: PathBuf,
    in_flight: AtomicU64,
    probe: SpaceProbe,
}

/// 预留的在途字节，丢弃时释放。
pub(crate) struct Reservation<'a> {
    guard: &'a SpaceGuard,
    bytes: u64,
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        self.guard.in_flight.fetch_sub(self.bytes, Ordering::SeqCst);
    }
}

impl SpaceGuard {
    /// 以数据卷上的某个目录（项目目录）为准，用平台的可用空间查询。
    pub(crate) fn new(dir: PathBuf) -> Self {
        Self::with_probe(dir, Box::new(source::free_space))
    }

    /// 同 [`SpaceGuard::new`]，查询函数可替换（测试）。
    pub(crate) fn with_probe(dir: PathBuf, probe: SpaceProbe) -> Self {
        Self {
            dir,
            in_flight: AtomicU64::new(0),
            probe,
        }
    }

    /// 为一个新对象（密文长度 `need`）预留空间；空间不足返回 `None`。查询失败时不拦截（没有依据就不拒绝）。
    pub(crate) fn reserve(&self, need: u64) -> Option<Reservation<'_>> {
        let others = self.in_flight.fetch_add(need, Ordering::SeqCst);
        let reservation = Reservation {
            guard: self,
            bytes: need,
        };
        match (self.probe)(&self.dir) {
            Ok(free) if need.saturating_add(SPACE_RESERVE).saturating_add(others) > free => None,
            _ => Some(reservation),
        }
    }

    /// 当前预留的在途字节（测试用）。
    #[cfg(test)]
    pub(crate) fn in_flight_bytes(&self) -> u64 {
        self.in_flight.load(Ordering::SeqCst)
    }
}

/// 在读文件的心跳：工作线程每读到字节就更新自己的时间戳；进度只数“超过 [`STALL_SECS`](super::STALL_SECS) 秒没读到字节”的个数
/// （网络盘或 FUSE 卡住时提示，只给计数，不给路径）。
pub(crate) struct ReadGauge {
    epoch: Instant,
    slots: Mutex<Vec<(u64, Arc<AtomicU64>)>>,
}

impl Default for ReadGauge {
    fn default() -> Self {
        Self {
            epoch: Instant::now(),
            slots: Mutex::new(Vec::new()),
        }
    }
}

/// 一个在读文件的槽位，丢弃时注销。
pub(crate) struct Slot<'a> {
    gauge: &'a ReadGauge,
    key: u64,
    last: Arc<AtomicU64>,
}

impl ReadGauge {
    fn now_ms(&self) -> u64 {
        u64::try_from(self.epoch.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    /// 登记一个开始读取的文件（`key` 是遍历序号，唯一）。
    pub(crate) fn begin(&self, key: u64) -> Slot<'_> {
        let last = Arc::new(AtomicU64::new(self.now_ms()));
        self.slots
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((key, Arc::clone(&last)));
        Slot {
            gauge: self,
            key,
            last,
        }
    }

    /// 超过 `threshold` 没有读到任何字节的在读文件数。
    pub(crate) fn stalled(&self, threshold: Duration) -> u32 {
        let now = self.now_ms();
        let limit = u64::try_from(threshold.as_millis()).unwrap_or(u64::MAX);
        let slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        let count = slots
            .iter()
            .filter(|(_, last)| now.saturating_sub(last.load(Ordering::Relaxed)) >= limit)
            .count();
        u32::try_from(count).unwrap_or(u32::MAX)
    }
}

impl Slot<'_> {
    /// 读到了字节。
    pub(crate) fn touch(&self) {
        self.last.store(self.gauge.now_ms(), Ordering::Relaxed);
    }
}

impl Drop for Slot<'_> {
    fn drop(&mut self) {
        let mut slots = self
            .gauge
            .slots
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        slots.retain(|(key, _)| *key != self.key);
    }
}

/// 读到字节就更新心跳的读取器。
struct Touching<'a, R> {
    inner: R,
    slot: &'a Slot<'a>,
}

impl<R: Read> Read for Touching<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let read = self.inner.read(buf)?;
        if read > 0 {
            self.slot.touch();
        }
        Ok(read)
    }
}

/// 一个批次里所有工作线程共享的状态。
pub(crate) struct FileShared {
    /// 批内同内容对象的登记。
    pub(crate) inflight: InFlight,
    /// 写前可用空间预检。
    pub(crate) space: SpaceGuard,
    /// 在读文件的心跳。
    pub(crate) gauge: ReadGauge,
}

impl FileShared {
    /// 以项目目录所在的卷做可用空间预检。
    pub(crate) fn new(project_dir: PathBuf) -> Self {
        Self::with_space(SpaceGuard::new(project_dir))
    }

    /// 同 [`FileShared::new`]，可用空间预检可替换（测试）。
    pub(crate) fn with_space(space: SpaceGuard) -> Self {
        Self {
            inflight: InFlight::default(),
            space,
            gauge: ReadGauge::default(),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 处理一个文件
// ---------------------------------------------------------------------------------------------

/// 故障注入点（只在测试里有钩子）：源文件在这些位置被改动，验证 `source_changed` 的两道防线。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stage {
    /// 刚打开、还没读取。
    AfterOpen,
    /// 第一遍读完、重新打开之前（两遍路径）。
    BetweenPasses,
    /// 第二遍的长度与修改时间复核通过之后、开始加密之前（两遍路径）。
    AfterRecheck,
}

/// 测试钩子：在指定位置收到源文件的路径。
#[cfg(test)]
pub(crate) type Hook<'a> = &'a (dyn Fn(Stage, &Path) + Sync);

/// 处理一个文件需要的东西。全部是共享引用，工作线程各持一份。
pub(crate) struct FileCtx<'a> {
    db: &'a Db,
    vault: &'a Vault,
    ids: &'a HmacIds,
    protected: &'a ProtectedSet,
    max_size: Option<u64>,
    /// 收入备用数据流（没有 `--no-streams`，ADR-0036 D67）：读普通文件时顺带枚举它的流。
    streams: bool,
    scoped: bool,
    shared: &'a FileShared,
    /// 测试钩子（只在测试构建里存在）。
    #[cfg(test)]
    pub(crate) hook: Option<Hook<'a>>,
}

impl<'a> FileCtx<'a> {
    /// 由导入计划（受保护集合与大小上限）与批内共享状态构造。
    pub(crate) fn new(
        db: &'a Db,
        vault: &'a Vault,
        ids: &'a HmacIds,
        plan: &'a ImportPlan,
        shared: &'a FileShared,
    ) -> Self {
        Self {
            db,
            vault,
            ids,
            protected: &plan.protected,
            max_size: plan.filter.max_size,
            streams: plan.streams,
            scoped: plan.scoped,
            shared,
            #[cfg(test)]
            hook: None,
        }
    }

    #[cfg(test)]
    fn fire(&self, stage: Stage, path: &Path) {
        if let Some(hook) = self.hook {
            hook(stage, path);
        }
    }

    #[cfg(not(test))]
    #[inline]
    fn fire(&self, _stage: Stage, _path: &Path) {}
}

/// 读满恰好 `want + 1` 字节的缓冲：读到的字节数不等于 `want`（多或少）就是源文件在枚举与读取之间变了。
/// 缓冲一次分配、永不扩容，由 `Zeroizing` 在丢弃时清零（包括多出的那一字节）。
///
/// 失败时返回原因码（读失败按 [`io_reason`] 分类，长度不符是 `source_changed`）。
fn read_bounded<R: Read>(reader: &mut R, want: usize) -> Result<Zeroizing<Vec<u8>>, &'static str> {
    let mut buffer = Zeroizing::new(vec![0u8; want + 1]);
    let mut filled = 0;
    while filled < buffer.len() {
        match reader.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(io_reason(error.kind(), error.raw_os_error())),
        }
    }
    if filled != want {
        return Err(reason::SOURCE_CHANGED);
    }
    Ok(buffer)
}

/// 对一个要读取的条目做完整的一遍处理。见模块文档。
pub(crate) fn process_file(ctx: &FileCtx<'_>, item: &WalkItem) -> FileOutcome {
    let slot = ctx.shared.gauge.begin(item.ordinal);
    let path = item.fs_path.as_path();
    let reopen = || {
        if ctx.scoped {
            source::open_scoped_regular(path)
        } else {
            source::open_regular(path, path)
        }
    };

    // 1. 安全打开；文件标识命中受保护集合就不读内容。
    let opened = match reopen() {
        Ok(opened) => opened,
        Err(error) => return open_outcome(error),
    };
    if ctx.protected.file_id_hit(opened.id) {
        return FileOutcome::Skipped(reason::OWN_DATA);
    }
    let len = opened.meta.len;
    if ctx.max_size.is_some_and(|max| len > max) {
        return FileOutcome::Skipped(reason::TOO_LARGE);
    }

    // 2. 备用数据流（ADR-0036 D67）：在读内容之前、基于这个已复核的句柄枚举（两遍路径会关掉它）。枚举失败当作没有流。
    let streams = ctx.streams.then(|| {
        Box::new(HostStreams {
            id: opened.id,
            listed: source::alternate_streams_of(&opened, path).unwrap_or_default(),
        })
    });

    // 3. Zone.Identifier（D31）：读原始字节（读不到当作没有来源信息），原样保存；再解析三个键（整个导入模块里
    //    `parse_zone_identifier` 的唯一调用点，xtask R11）。格式异常时解析结果为 `None`，原始字节照存。
    let zone_raw = if ctx.scoped {
        None
    } else {
        source::zone_identifier_raw(path).ok().flatten()
    };
    let zone = zone_raw
        .as_ref()
        .and_then(|raw| source::parse_zone_identifier(raw))
        .map(ZoneMeta::from);
    ctx.fire(Stage::AfterOpen, path);

    match read_opened(ctx, &slot, opened, Some(path), &reopen) {
        Ok((prepared, meta)) => FileOutcome::Ready(ReadyFile {
            prepared,
            meta,
            size: len,
            zone_raw,
            zone,
            streams,
        }),
        Err(outcome) => outcome,
    }
}

/// 只枚举宿主文件的备用数据流，不读它的内容（续导时宿主已完成、只重试它的流，ADR-0036 D67）：安全打开、受保护集合复核、
/// 按句柄枚举。打不开、命中受保护集合或枚举失败都返回 `None`（这次不重试它的流）。
pub(crate) fn host_streams(ctx: &FileCtx<'_>, item: &WalkItem) -> Option<HostStreams> {
    let path = item.fs_path.as_path();
    let opened = source::open_regular(path, path).ok()?;
    if ctx.protected.file_id_hit(opened.id) {
        return None;
    }
    let listed = source::alternate_streams_of(&opened, path).ok()?;
    Some(HostStreams {
        id: opened.id,
        listed,
    })
}

/// 读一条备用数据流（ADR-0036 D67）：规则同普通文件——大小上限（`too_large`）、不跟随链接的打开、打开后核对与宿主是
/// 同一个文件（不符为 `path_changed`）、有界读取、判重与复用、写入对象存储、两遍路径的第二遍重新打开并复核。
/// 流名须已经过 `source::is_valid_stream_name`（调用方把不合格的记为跳过，不调用本函数）。
pub(crate) fn process_stream(
    ctx: &FileCtx<'_>,
    item: &WalkItem,
    host: FileId,
    stream: &AlternateStream,
) -> FileOutcome {
    if ctx.max_size.is_some_and(|max| stream.size > max) {
        return FileOutcome::Skipped(reason::TOO_LARGE);
    }
    let path = item.fs_path.as_path();
    let open = || source::open_alternate_stream_checked(path, &stream.name, host);
    let opened = match open() {
        Ok(opened) => opened,
        Err(error) => return open_outcome(error),
    };
    let len = opened.meta.len;
    if ctx.max_size.is_some_and(|max| len > max) {
        return FileOutcome::Skipped(reason::TOO_LARGE);
    }
    let slot = ctx.shared.gauge.begin(item.ordinal);
    match read_opened(ctx, &slot, opened, None, &open) {
        Ok((prepared, meta)) => FileOutcome::Ready(ReadyFile {
            prepared,
            meta,
            size: len,
            zone_raw: None,
            zone: None,
            streams: None,
        }),
        Err(outcome) => outcome,
    }
}

/// 读一个已打开并复核过的源（普通文件或备用数据流），算哈希、判重与复用、需要时写入对象存储（见模块文档第 4–7 步）。
/// `reopen` 是两遍路径的第二遍重新打开（与第一次同样的打开与复核）；`hook_path` 是测试钩子收到的路径（流不触发钩子）。
/// 失败时返回要交给流水线的结果。
#[allow(
    clippy::result_large_err,
    reason = "内部的一次性返回：失败就是这个条目的最终结果，原样交给流水线；装箱只多一次分配"
)]
fn read_opened(
    ctx: &FileCtx<'_>,
    slot: &Slot<'_>,
    mut opened: Opened,
    hook_path: Option<&Path>,
    reopen: &dyn Fn() -> Result<Opened, OpenError>,
) -> Result<(Prepared, SourceMeta), FileOutcome> {
    let len = opened.meta.len;
    let fire = |stage: Stage| {
        if let Some(path) = hook_path {
            ctx.fire(stage, path);
        }
    };
    if len <= INLINE_MAX as u64 {
        // 快路径：只读一遍。
        let want = len as usize;
        let buffer = {
            let mut reader = Touching {
                inner: &mut opened.file,
                slot,
            };
            read_bounded(&mut reader, want).map_err(FileOutcome::Failed)?
        };
        let bytes = &buffer[..want];
        let sha256: [u8; 32] = Sha256::digest(bytes).into();
        let object_id = ctx.ids.object_id(&sha256);
        let document_id = document_id_of(&object_id);
        let ticket = match ctx.shared.inflight.claim(&object_id) {
            Claim::Published(state) => {
                return Ok((Prepared::new(object_id, sha256, len, state), opened.meta));
            }
            Claim::Owner(ticket) => ticket,
        };
        let plan = match plan_object(ctx.db, ctx.vault, &object_id, &document_id, len) {
            Ok(plan) => plan,
            // 对象文件被别的程序占用：条目级失败（locked），不是致命错误
            Err(IngestError::Vault(error @ VaultError::Locked)) => {
                return Err(vault_outcome(error));
            }
            Err(error) => return Err(FileOutcome::Fatal(error)),
        };
        let state = match plan {
            ObjectPlan::Reuse(state) => state,
            ObjectPlan::Write { mode, repair } => {
                let Some(_reserved) = ctx.shared.space.reserve(stored_len_for(len)) else {
                    return Err(FileOutcome::Failed(reason::INSUFFICIENT_SPACE));
                };
                match ctx.vault.store_bytes(&object_id, bytes, mode) {
                    Ok(stored) => ObjectState::from_stored(stored, repair),
                    Err(error) => return Err(vault_outcome(error)),
                }
            }
        };
        ticket.publish(state);
        return Ok((Prepared::new(object_id, sha256, len, state), opened.meta));
    }

    // 两遍路径：第一遍流式算哈希与长度。
    let first = {
        let reader = Touching {
            inner: &mut opened.file,
            slot,
        };
        hash_stream(reader, len).map_err(vault_outcome)?
    };
    let HashOutcome { sha256, len: read } = first;
    if read != len {
        return Err(FileOutcome::Failed(reason::SOURCE_CHANGED));
    }
    let first_meta = opened.meta;
    let first_id = opened.id;
    drop(opened);
    let object_id = ctx.ids.object_id(&sha256);
    let document_id = document_id_of(&object_id);
    let ticket = match ctx.shared.inflight.claim(&object_id) {
        Claim::Published(state) => {
            return Ok((Prepared::new(object_id, sha256, len, state), first_meta));
        }
        Claim::Owner(ticket) => ticket,
    };
    let plan = match plan_object(ctx.db, ctx.vault, &object_id, &document_id, len) {
        Ok(plan) => plan,
        Err(IngestError::Vault(error @ VaultError::Locked)) => return Err(vault_outcome(error)),
        Err(error) => return Err(FileOutcome::Fatal(error)),
    };
    let state = match plan {
        ObjectPlan::Reuse(state) => state,
        ObjectPlan::Write { mode, repair } => {
            let Some(_reserved) = ctx.shared.space.reserve(stored_len_for(len)) else {
                return Err(FileOutcome::Failed(reason::INSUFFICIENT_SPACE));
            };
            fire(Stage::BetweenPasses);
            // 第二遍：重新安全打开（与第一次同样的复核），再比较长度、修改时间与文件标识。
            let second = reopen().map_err(open_outcome)?;
            if second.meta.len != len
                || second.meta.modified_ms != first_meta.modified_ms
                || second.id != first_id
            {
                return Err(FileOutcome::Failed(reason::SOURCE_CHANGED));
            }
            fire(Stage::AfterRecheck);
            let reader = Touching {
                inner: second.file,
                slot,
            };
            ctx.vault
                .store_stream(&object_id, reader, Expect { sha256, len }, mode)
                .map(|stored| ObjectState::from_stored(stored, repair))
                .map_err(vault_outcome)?
        }
    };
    ticket.publish(state);
    Ok((Prepared::new(object_id, sha256, len, state), first_meta))
}
