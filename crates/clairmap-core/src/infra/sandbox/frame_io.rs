//! 阻塞地读写协议帧（docs/specs/sandbox.md 第 8.1–8.3 节；切片 3 轨道 BR-1）。
//!
//! - 读：先读 5 字节帧头，用 [`FrameHeader::decode`] 按上限检查长度与类型，**检查通过后才分配**载荷；
//!   单帧上限 8 MiB（[`MAX_FRAME_BYTES`]），调用方还可以给更小的上限（`hello` 之前、`task.limits.max_frame`）。
//!   帧头与载荷分两步读（[`FrameReader::read_header`]、[`FrameReader::read_payload`]），让会话在分配之前做状态与累计输出的判断；
//!   子文件的数据帧可以按块读（[`FrameReader::read_payload_chunk`]），不必整帧进内存。
//! - 写：控制帧序列化为 JSON 后加帧头，数据帧原样写（[`FrameWriter`]）。
//! - 读写都面向 `std::io::Read` / `Write`：真实的管道由 broker 的 worker 线程接上（轨道 BR-2），测试用内存管道。
//! - 任何输入都不 panic；错误只带枚举（[`ReadError`]、[`WriteError`]），不含来自 worker 的任何字节（红线 1），
//!   连未知的类型字节也不保留。

use std::fmt;
use std::io::{self, Read, Write};

use clairmap_contracts::worker::{FrameError, FrameHeader, FrameKind, MAX_FRAME_BYTES};
use serde::Serialize;

/// 读帧失败。只有枚举与系统给的错误种类，不含任何来自 worker 的字节。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReadError {
    /// 在帧边界上读到流结束：对端关闭了标准输出（退出或被杀）。
    Closed,
    /// 帧头或载荷读到一半流就结束了。
    Truncated,
    /// 帧头的长度为 0（协议违规）。
    ZeroLength,
    /// 帧头的长度超过上限（协议违规；没有分配任何内存）。
    TooLong,
    /// 帧头的类型字节未知（协议违规）。类型字节本身不保留。
    UnknownKind,
    /// 按帧头的长度分配载荷失败（内存不足）。长度已经过上限检查，正常情况下不会发生。
    OutOfMemory,
    /// 管道读取失败（看门狗强杀 worker 之后常见）。只带错误种类。
    Io(io::ErrorKind),
}

impl ReadError {
    fn from_frame(error: FrameError) -> Self {
        match error {
            FrameError::ZeroLength => Self::ZeroLength,
            FrameError::TooLong => Self::TooLong,
            FrameError::UnknownKind(_) => Self::UnknownKind,
        }
    }

    /// 帧头本身不合格（长度为 0、超限、类型未知）：都是 `protocol_violation`（规范第 8.9 节）。只有测试用。
    #[cfg(test)]
    pub(crate) fn is_bad_header(self) -> bool {
        matches!(self, Self::ZeroLength | Self::TooLong | Self::UnknownKind)
    }
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Closed => f.write_str("对端已关闭输出"),
            Self::Truncated => f.write_str("帧不完整：读到一半输出就结束了"),
            Self::ZeroLength => f.write_str("帧长度为 0"),
            Self::TooLong => f.write_str("帧长度超过上限"),
            Self::UnknownKind => f.write_str("未知的帧类型"),
            Self::OutOfMemory => f.write_str("为帧载荷分配内存失败"),
            Self::Io(kind) => write!(f, "读取管道失败（{kind}）"),
        }
    }
}

impl std::error::Error for ReadError {}

/// 写帧失败。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WriteError {
    /// 载荷为空：长度为 0 的帧是协议违规，核心自己也不发。
    Empty,
    /// 载荷超过单帧上限。
    TooLong,
    /// 控制帧序列化失败（核心自身的错误）。
    Serialize,
    /// 管道写入失败（对端已退出、不读标准输入而被看门狗强杀等）。只带错误种类。
    Io(io::ErrorKind),
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("帧载荷为空"),
            Self::TooLong => f.write_str("帧载荷超过上限"),
            Self::Serialize => f.write_str("控制帧序列化失败"),
            Self::Io(kind) => write!(f, "写入管道失败（{kind}）"),
        }
    }
}

impl std::error::Error for WriteError {}

/// 从字节流里读帧。持有当前帧尚未读完的载荷长度：读下一个帧头之前会先跳过它（防御调用方漏读，不会错位）。
pub(crate) struct FrameReader<R> {
    inner: R,
    /// 当前帧还没读的载荷字节数。
    remaining: u32,
    /// 迄今为载荷分配过的最大字节数（测试据此断言“不因对端数据做超过上限的分配”）。
    #[cfg(test)]
    largest_alloc: usize,
}

impl<R: Read> FrameReader<R> {
    pub(crate) fn new(inner: R) -> Self {
        Self {
            inner,
            remaining: 0,
            #[cfg(test)]
            largest_alloc: 0,
        }
    }

    /// 读下一个帧头并检查：长度为 0、超过 `max_len`（实际上限取它与 [`MAX_FRAME_BYTES`] 的较小者）、类型未知。
    /// 不分配内存。成功后必须读完（或跳过）这一帧的载荷再读下一个帧头；漏读的部分在这里先被跳过。
    pub(crate) fn read_header(&mut self, max_len: u32) -> Result<FrameHeader, ReadError> {
        self.skip_remaining()?;
        let mut raw = [0u8; FrameHeader::LEN];
        let got = read_full(&mut self.inner, &mut raw)?;
        if got == 0 {
            return Err(ReadError::Closed);
        }
        if got < raw.len() {
            return Err(ReadError::Truncated);
        }
        let header = FrameHeader::decode(raw, max_len.min(MAX_FRAME_BYTES))
            .map_err(ReadError::from_frame)?;
        self.remaining = header.len;
        Ok(header)
    }

    /// 读当前帧的全部载荷到 `buf`（先清空，再按帧头已检查过的长度分配并填满）。
    pub(crate) fn read_payload(&mut self, buf: &mut Vec<u8>) -> Result<(), ReadError> {
        let len = self.remaining as usize;
        buf.clear();
        buf.try_reserve_exact(len)
            .map_err(|_| ReadError::OutOfMemory)?;
        #[cfg(test)]
        {
            self.largest_alloc = self.largest_alloc.max(len);
        }
        buf.resize(len, 0);
        let got = read_full(&mut self.inner, buf)?;
        if got < len {
            buf.truncate(got);
            self.remaining = 0;
            return Err(ReadError::Truncated);
        }
        self.remaining = 0;
        Ok(())
    }

    /// 读当前帧载荷的一部分到 `out`（不分配）：返回读到的字节数；本帧载荷已读完时返回 0。
    /// 流在载荷读完之前结束为 [`ReadError::Truncated`]。
    pub(crate) fn read_payload_chunk(&mut self, out: &mut [u8]) -> Result<usize, ReadError> {
        if self.remaining == 0 || out.is_empty() {
            return Ok(0);
        }
        let want = out.len().min(self.remaining as usize);
        loop {
            match self.inner.read(&mut out[..want]) {
                Ok(0) => {
                    self.remaining = 0;
                    return Err(ReadError::Truncated);
                }
                Ok(n) => {
                    let n = n.min(want);
                    // n ≤ want ≤ remaining，减法不会下溢；u32 转换不会截断。
                    self.remaining -= n as u32;
                    return Ok(n);
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(ReadError::Io(error.kind())),
            }
        }
    }

    /// 当前帧还没读的载荷字节数。
    pub(crate) fn payload_remaining(&self) -> u32 {
        self.remaining
    }

    /// 读一整帧：帧头（按 `max_len` 检查）与载荷。只有测试用（会话按帧头分步读）。
    #[cfg(test)]
    pub(crate) fn read_frame(
        &mut self,
        max_len: u32,
        buf: &mut Vec<u8>,
    ) -> Result<FrameKind, ReadError> {
        let header = self.read_header(max_len)?;
        self.read_payload(buf)?;
        Ok(header.kind)
    }

    /// 流是否已在帧边界上结束（`done` 或 `probe-result` 之后用：再有任何字节都是协议违规）。
    /// 返回 `Ok(true)` 为正常结束；`Ok(false)` 为还有字节（读到的那个字节丢弃，不保留）。
    pub(crate) fn at_end(&mut self) -> Result<bool, ReadError> {
        self.skip_remaining()?;
        let mut one = [0u8; 1];
        let got = read_full(&mut self.inner, &mut one)?;
        Ok(got == 0)
    }

    /// 迄今为载荷分配过的最大字节数（测试用）。
    #[cfg(test)]
    pub(crate) fn largest_alloc(&self) -> usize {
        self.largest_alloc
    }

    pub(crate) fn get_mut(&mut self) -> &mut R {
        &mut self.inner
    }

    /// 跳过当前帧还没读的载荷（不分配：用栈上的小缓冲区）。
    fn skip_remaining(&mut self) -> Result<(), ReadError> {
        let mut scratch = [0u8; 4096];
        while self.remaining > 0 {
            let n = self.read_payload_chunk(&mut scratch)?;
            if n == 0 {
                break;
            }
        }
        Ok(())
    }
}

/// 读满 `buf`，返回实际读到的字节数（小于 `buf.len()` 表示流结束）。`Interrupted` 重试，其余错误只保留种类。
fn read_full<R: Read>(reader: &mut R, buf: &mut [u8]) -> Result<usize, ReadError> {
    let mut got = 0;
    while got < buf.len() {
        match reader.read(&mut buf[got..]) {
            Ok(0) => break,
            Ok(n) => got += n.min(buf.len() - got),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(ReadError::Io(error.kind())),
        }
    }
    Ok(got)
}

/// 往字节流里写帧。
pub(crate) struct FrameWriter<W> {
    inner: W,
}

impl<W: Write> FrameWriter<W> {
    pub(crate) fn new(inner: W) -> Self {
        Self { inner }
    }

    /// 写一帧：帧头（长度与类型）‖ 载荷，然后 flush。载荷长度必须在 1 至 [`MAX_FRAME_BYTES`]。
    pub(crate) fn write_frame(
        &mut self,
        kind: FrameKind,
        payload: &[u8],
    ) -> Result<(), WriteError> {
        if payload.is_empty() {
            return Err(WriteError::Empty);
        }
        let len = u32::try_from(payload.len()).map_err(|_| WriteError::TooLong)?;
        if len > MAX_FRAME_BYTES {
            return Err(WriteError::TooLong);
        }
        let header = FrameHeader { kind, len }.encode();
        self.inner
            .write_all(&header)
            .and_then(|()| self.inner.write_all(payload))
            .and_then(|()| self.inner.flush())
            .map_err(|error| WriteError::Io(error.kind()))
    }

    /// 写一个控制帧：`value` 序列化为 JSON 作载荷。
    pub(crate) fn write_control<T: Serialize>(
        &mut self,
        kind: FrameKind,
        value: &T,
    ) -> Result<(), WriteError> {
        let payload = serde_json::to_vec(value).map_err(|_| WriteError::Serialize)?;
        self.write_frame(kind, &payload)
    }

    /// 测试用：取回写进去的字节。
    #[cfg(test)]
    pub(crate) fn into_inner(self) -> W {
        self.inner
    }
}

#[cfg(test)]
#[path = "frame_io_tests.rs"]
mod tests;
