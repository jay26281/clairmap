//! 可寻址输入（sandbox.md 第 8.6 节）：容器解析器要随机访问成员（ZIP 中央目录在末尾、OLE 的 FAT 在头部但不连续），
//! 所以对解析器提供 [`std::io::Read`] + [`std::io::Seek`]，底层按“段”向核心取数并缓存。
//!
//! - **段**（取数与缓存的单位）：不超过单次取数上限 `min(task.limits.max_read, 1 MiB)` 的、`task.read_block` 的最大整数倍
//!   （块比上限大时就是上限本身）——与 `input::ReadPlan` 的算法相同。段从 0 起按段号对齐，所以顺序读不会重复取数；
//!   缓存最近使用的至多 [`CACHE_BLOCKS`] 段（每段至多 1 MiB，占用与对象大小无关），超出按最近最少使用淘汰。
//! - **计费**：`task.read_block` 是核心的计费单位（“解密的块数 × 块大小”，规范第 8.6 节）。每一段按“覆盖的块数 × 块大小”
//!   在这一端先行累计（不假设核心有缓存），超过 `read_quota` 就不再取：`read` 返回错误（[`SeekableInput::quota_exhausted`]
//!   置真），解析器据此按“读到输入末尾”处理，把没读的字节计为略去并标 `truncated`（内容层的义务，规范第 11.2 节）。
//! - 核心判违规的请求（越界、长度不合、超配额）由这里先行避免：范围总在 `input_len` 内，每次 `read` 帧的长度在
//!   1 到单次取数上限之间（[`ConnSource::fetch`] 按上限切成多次）。
//! - 明文的段缓冲随缓存换出或输入释放时清零后丢弃；不写临时文件、不进日志（红线 1）。
//! - 除了经 `read` 帧取数的 [`ConnSource`]，还有借用内存里一段字节的 [`SliceSource`]：整体加密的 OOXML 解出的明文包
//!   在同一进程里交给解析器时用它（ADR-0038 D87 第 4 点），明文不落盘、不作为子文件回传。
//!
//! 切片 5 第 0 步给出完整实现与内存源的单元测试：各解析器轨道直接用这个类型；接口需要变化时由 A1 轨道统一改。

use std::cell::{Cell, RefCell};
use std::io::{self, Read, Seek, SeekFrom};
use std::rc::Rc;

use clairmap_contracts::worker::{MAX_READ_BYTES, Task};
use zeroize::Zeroize;

use crate::frame::{Conn, ConnError};

/// `Conn` 的共享句柄：取数的一端（[`ConnSource`]）、发子文件的一端（[`super::emit::FrameChildSink`]）与发 IR 帧的一端
/// （[`super::emit::ConnIrSink`]）各持一份。三者只在一次调用的时长里借用 `Conn`（解析器先取一段输入、再发几帧），
/// 不会同时借两次——所以解析器的签名里它们是三个独立的泛型参数。发子文件的数据帧之间也可以取数：成员比缓存大时
/// 发射器边读边发，`read` 帧在 `child_data` 里是允许的（规范第 8.4 节的 `child_reading`），答复后接着发数据帧。
pub(crate) type SharedConn<'c, R, W> = Rc<RefCell<&'c mut Conn<R, W>>>;

/// 缓存段数（至多 8 段；每段至多 1 MiB，所以占用与对象大小无关）。
pub(crate) const CACHE_BLOCKS: usize = 8;

/// 取数失败：会话不能继续，或配额用尽（不是错误，按读到末尾处理）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InputError {
    /// 读写失败或核心判违规（会话随之结束，`EXIT_SESSION_BROKEN`）。
    Broken,
    /// 取数配额不够再取这一段。
    Quota,
}

/// 一段数据的来源。实现由调用方给：真实现是 [`ConnSource`]（经 `read` 帧），单元测试用内存源。
pub(crate) trait BlockSource {
    /// 取 `[offset, offset + len)`。调用方保证 `len >= 1`、`offset + len <= input_len`；真实现自己按单次取数上限切分。
    fn fetch(&mut self, offset: u64, len: u32) -> Result<Vec<u8>, InputError>;
}

/// 单次 `read` 帧的长度上限：`task.limits.max_read` 收到 1 到 1 MiB 之间（核心的检查口径，规范第 8.6 节）。
pub(crate) fn single_read_max(task: &Task) -> u32 {
    task.limits.max_read.clamp(1, MAX_READ_BYTES)
}

/// 段的大小：`task.read_block` 的最大整数倍且不超过单次取数上限；块比上限大时取上限（与 `input::ReadPlan` 相同）。
pub(crate) fn segment_size(read_block: u32, max_read: u32) -> u64 {
    let block = u64::from(read_block.max(1));
    let max_read = u64::from(max_read.max(1));
    if block <= max_read {
        max_read - max_read % block
    } else {
        max_read
    }
}

/// `Conn` 上的取数：发 `read` 帧（`frame::Conn::read_input`），按核心的口径计费。
pub(crate) struct ConnSource<'c, R: Read, W: std::io::Write> {
    conn: SharedConn<'c, R, W>,
    /// 核心的计费块大小（`task.read_block`）。
    block: u64,
    /// 单次 `read` 帧的长度上限。
    max_read: u32,
    quota: u64,
    /// 已经计费的字节数（同一段被缓存换出后重新取会再计一次：不假设核心的缓存）。
    charged: u64,
}

impl<'c, R: Read, W: std::io::Write> ConnSource<'c, R, W> {
    /// `task` 给出 `read_block`、`limits.max_read` 与 `limits.read_quota`（输入长度由 [`SeekableInput`] 管）。
    /// `conn` 是共享句柄（见 [`SharedConn`]）。
    pub(crate) fn new(conn: SharedConn<'c, R, W>, task: &Task) -> Self {
        Self {
            conn,
            block: u64::from(task.read_block.max(1)),
            max_read: single_read_max(task),
            quota: task.limits.read_quota,
            charged: 0,
        }
    }

    /// `[offset, offset + len)` 覆盖的块数乘块大小（与核心的计费口径一致，规范第 8.6 节）。`len` 为 0 时为 0。
    fn cost(&self, offset: u64, len: u32) -> u64 {
        if len == 0 {
            return 0;
        }
        let last = offset.saturating_add(u64::from(len)).saturating_sub(1);
        let blocks = last / self.block - offset / self.block + 1;
        blocks.saturating_mul(self.block)
    }
}

impl<R: Read, W: std::io::Write> BlockSource for ConnSource<'_, R, W> {
    /// 取 `[offset, offset + len)`：按单次取数上限切成若干次 `read` 帧（每次长度在 1 到上限之间），拼成一段返回。
    /// 任一次超配额就返回 [`InputError::Quota`]（已取到的部分丢弃）；读回的字节数与请求不符是 [`InputError::Broken`]。
    fn fetch(&mut self, offset: u64, len: u32) -> Result<Vec<u8>, InputError> {
        let mut data = Vec::new();
        let mut done = 0_u32;
        while done < len {
            let piece = (len - done).min(self.max_read);
            let at = offset.saturating_add(u64::from(done));
            let cost = self.cost(at, piece);
            if self.charged.saturating_add(cost) > self.quota {
                return Err(InputError::Quota);
            }
            self.charged = self.charged.saturating_add(cost);
            let bytes = self
                .conn
                .borrow_mut()
                .read_input(at, piece)
                .map_err(|_: ConnError| InputError::Broken)?;
            if bytes.len() != piece as usize {
                return Err(InputError::Broken);
            }
            data.extend_from_slice(&bytes);
            done += piece;
        }
        Ok(data)
    }
}

/// 借用内存里一段字节的取数（整体加密的 OOXML 解出的明文包，ADR-0038 D87 第 4 点）。不计配额：这段字节来自已经按配额
/// 取过的密文。不实现 `Debug`（内容是明文）；取出的段由 [`SeekableInput`] 的缓存持有，换出或释放时清零。
pub(crate) struct SliceSource<'a> {
    data: &'a [u8],
}

impl<'a> SliceSource<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data }
    }
}

impl BlockSource for SliceSource<'_> {
    fn fetch(&mut self, offset: u64, len: u32) -> Result<Vec<u8>, InputError> {
        let start = usize::try_from(offset).map_err(|_| InputError::Broken)?;
        let end = start.checked_add(len as usize).ok_or(InputError::Broken)?;
        self.data
            .get(start..end)
            .map(<[u8]>::to_vec)
            .ok_or(InputError::Broken)
    }
}

/// 取数配额用尽的标志：可以克隆出输入结构体，读取器还借着输入时也能查（配额是内容层的信号，不是会话错误）。
#[derive(Clone, Default)]
pub(crate) struct QuotaFlag(Rc<Cell<bool>>);

impl QuotaFlag {
    pub(crate) fn get(&self) -> bool {
        self.0.get()
    }

    fn set(&self) {
        self.0.set(true);
    }
}

/// 可寻址输入：对解析器是 `Read + Seek`，底层按段取数并缓存最近至多 [`CACHE_BLOCKS`] 段。
pub(crate) struct SeekableInput<S> {
    source: S,
    len: u64,
    /// 段的大小（见 [`segment_size`]）。
    segment: u64,
    /// 最近使用的段在末尾（LRU）：命中后移到末尾，满时淘汰最前面的一项。
    cache: Vec<(u64, Vec<u8>)>,
    pos: u64,
    quota: QuotaFlag,
}

impl<S: BlockSource> SeekableInput<S> {
    /// `input_len` 是 `task.input_len`；`read_block` 与 `max_read` 来自任务（段的大小按 [`segment_size`] 算）。
    pub(crate) fn new(source: S, input_len: u64, read_block: u32, max_read: u32) -> Self {
        Self {
            source,
            len: input_len,
            segment: segment_size(read_block, max_read).max(1),
            cache: Vec::new(),
            pos: 0,
            quota: QuotaFlag::default(),
        }
    }

    /// 输入的总字节数（`task.input_len`）。
    pub(crate) fn len(&self) -> u64 {
        self.len
    }

    /// 段的大小（字节；测试用）。
    #[cfg(test)]
    pub(crate) fn segment_size(&self) -> u64 {
        self.segment
    }

    /// 是否因为取数配额用尽而停下（这时 `read` 返回的错误是“读到末尾”的约定信号）。
    pub(crate) fn quota_exhausted(&self) -> bool {
        self.quota.get()
    }

    /// 配额标志的副本：读取器借着本结构体时，调用方仍能查配额是否用尽。
    pub(crate) fn quota_handle(&self) -> QuotaFlag {
        self.quota.clone()
    }

    /// 已交给解析器的位置。
    pub(crate) fn pos(&self) -> u64 {
        self.pos
    }

    /// 取一段并放进缓存；返回缓存里的那一段。越界与取数失败都返回错误。
    fn segment(&mut self, index: u64) -> io::Result<&[u8]> {
        let hit = self.cache.iter().position(|(known, _)| *known == index);
        if let Some(position) = hit {
            let entry = self.cache.remove(position);
            self.cache.push(entry);
            return Ok(&self.cache.last().expect("刚放进去").1);
        }
        let start = index.saturating_mul(self.segment);
        if start >= self.len {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "segment past the end",
            ));
        }
        let len = (self.len - start).min(self.segment);
        let len = u32::try_from(len).unwrap_or(u32::MAX);
        let data = match self.source.fetch(start, len) {
            Ok(data) => data,
            Err(InputError::Quota) => {
                self.quota.set();
                return Err(io::Error::other("read quota exhausted"));
            }
            Err(InputError::Broken) => {
                return Err(io::Error::other("input read failed"));
            }
        };
        if data.len() != len as usize {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "short segment",
            ));
        }
        if self.cache.len() == CACHE_BLOCKS {
            // 换出的段是明文：清零后丢弃。
            let (_, mut evicted) = self.cache.remove(0);
            evicted.zeroize();
        }
        self.cache.push((index, data));
        Ok(&self.cache.last().expect("刚放进去").1)
    }
}

impl<S> Drop for SeekableInput<S> {
    /// 缓存里的段是明文（来自核心解密后的对象，或解出的 OOXML 包）：释放前清零（crypto.md 第 8 节）。
    fn drop(&mut self) {
        for (_, segment) in &mut self.cache {
            segment.zeroize();
        }
    }
}

impl<S: BlockSource> Read for SeekableInput<S> {
    /// 顺序读：从当前位置读至多一段内的字节。读到输入末尾返回 0；配额用尽返回错误
    /// （之后 [`SeekableInput::quota_exhausted`] 为真）。
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() || self.pos >= self.len {
            return Ok(0);
        }
        let index = self.pos / self.segment;
        let offset = usize::try_from(self.pos - index * self.segment).unwrap_or(0);
        let data = self.segment(index)?;
        let n = out.len().min(data.len().saturating_sub(offset));
        if n == 0 {
            return Ok(0);
        }
        out[..n].copy_from_slice(&data[offset..offset + n]);
        self.pos = self.pos.saturating_add(n as u64);
        Ok(n)
    }
}

impl<S: BlockSource> Seek for SeekableInput<S> {
    /// `SeekFrom::Start` 可以到输入末尾（等于长度）；其余形式的结果必须落在 `0..=len` 内，否则 `InvalidInput`。
    /// 不含 `SeekFrom::End` 的负偏移越界。
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let target = match from {
            SeekFrom::Start(offset) => Some(offset),
            SeekFrom::Current(delta) => self.pos.checked_add_signed(delta),
            SeekFrom::End(delta) => self.len.checked_add_signed(delta),
        };
        match target {
            Some(target) if target <= self.len => {
                self.pos = target;
                Ok(target)
            }
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "seek out of range",
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 内存源：记下每次取数，按调用方给的字节返回。
    struct MemorySource {
        data: Vec<u8>,
        fetched: Vec<(u64, u32)>,
        quota: u64,
        charged: u64,
    }

    impl MemorySource {
        fn new(data: &[u8]) -> Self {
            Self {
                data: data.to_vec(),
                fetched: Vec::new(),
                quota: u64::MAX,
                charged: 0,
            }
        }
    }

    impl BlockSource for MemorySource {
        fn fetch(&mut self, offset: u64, len: u32) -> Result<Vec<u8>, InputError> {
            self.fetched.push((offset, len));
            let cost = u64::from(len);
            if self.charged.saturating_add(cost) > self.quota {
                return Err(InputError::Quota);
            }
            self.charged += cost;
            let start = offset as usize;
            Ok(self.data[start..start + len as usize].to_vec())
        }
    }

    fn input_of(data: &[u8], block: u32, max_read: u32) -> SeekableInput<MemorySource> {
        SeekableInput::new(MemorySource::new(data), data.len() as u64, block, max_read)
    }

    // REQ: ING-009（容器解析器按范围读取对象：块缓存、随机访问与配额，sandbox.md 第 8.6 节）
    #[test]
    fn ing_009_seekable_input_reads_across_segments_and_caches_within_the_bound() {
        let data: Vec<u8> = (0..100_u32).map(|i| (i % 251) as u8).collect();
        // 块 8、单次取数上限 20：段是块的最大整数倍 16，按段对齐
        let mut input = input_of(&data, 8, 20);
        assert_eq!(input.segment_size(), 16);
        let mut out = Vec::new();
        // 顺序读完：段对齐的重合读取不重复取数（缓存命中）
        input.read_to_end(&mut out).expect("读完");
        assert_eq!(out, data);
        let fetches = input.source.fetched.len();
        assert_eq!(fetches, data.len().div_ceil(16));
        assert_eq!(input.source.fetched[0], (0, 16));
        assert_eq!(input.source.fetched[1], (16, 16));
        assert_eq!(input.source.fetched.last(), Some(&(96, 4)));
        // 块比单次取数上限大：段就是上限
        assert_eq!(segment_size(4096, 1024), 1024);
        assert_eq!(segment_size(65_536, MAX_READ_BYTES), MAX_READ_BYTES as u64);
        assert_eq!(segment_size(0, 0), 1);
        assert!(!input.quota_exhausted());
        // 随机访问：seek 到中间读 3 字节
        input.seek(SeekFrom::Start(37)).expect("定位");
        let mut three = [0_u8; 3];
        input.read_exact(&mut three).expect("读三字节");
        assert_eq!(&three, &data[37..40]);
        // 缓冲区里的块被替换后仍能正确读
        let mut tail = [0_u8; 8];
        input.seek(SeekFrom::Start(92)).expect("定位");
        input.read_exact(&mut tail).expect("读末尾");
        assert_eq!(&tail, &data[92..100]);
        // 越界：到末尾之后读返回 0，seek 到长度之外是错误
        assert_eq!(input.seek(SeekFrom::Start(100)).expect("到末尾"), 100);
        assert_eq!(input.read(&mut [0_u8; 1]).expect("末尾"), 0);
        assert!(input.seek(SeekFrom::Start(101)).is_err());
        assert!(input.seek(SeekFrom::Current(-1)).is_ok());
        assert!(input.seek(SeekFrom::End(1)).is_err());
    }

    // REQ: ING-009（取数配额用尽按读到末尾处理）
    #[test]
    fn ing_009_seekable_input_reports_quota_exhaustion_instead_of_reading_further() {
        let data = vec![7_u8; 32];
        let mut input = SeekableInput::new(
            MemorySource {
                quota: 16,
                ..MemorySource::new(&data)
            },
            data.len() as u64,
            8,
            8,
        );
        let mut out = Vec::new();
        let error = input.read_to_end(&mut out).expect_err("配额用尽");
        assert_eq!(error.kind(), io::ErrorKind::Other);
        assert!(input.quota_exhausted());
        assert_eq!(out.len(), 16, "配额之内的两块读到了");
    }
}
