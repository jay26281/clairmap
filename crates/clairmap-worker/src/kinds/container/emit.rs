//! 子文件发射器（sandbox.md 第 8.7 节、第 10 节；ADR-0036 D61、D65）：把容器里的一个成员作为子文件发回核心。
//!
//! 每个子文件一个 `child` 帧加若干数据帧：
//!
//! - 切片 5 起 `child` 帧**不带哈希**（`sha256: null`）：流式解出的大成员发送前算不出 SHA-256，核心边收边算、收完后按重算值
//!   转存（D65 第 2 点）。worker 仍边发边算，把哈希写进 `ir-refs.children`（那一项照常必填，核心拿它做一致性核对）；
//! - 数据帧的载荷合计恰好等于声明的 `size`；一帧至多 `min(max_frame, 1 MiB)` 字节。读不满（成员被截断、解压出错）按协议错误
//!   结束会话（核心不会收到不完整的子文件）；
//! - 子文件数与累计字节按 `max_children`、`max_child_bytes` 计数（第 10 节的预算由核心按根任务执行，worker 先按任务限额
//!   主动停止并报告略去量）；`reserve` 在发 `child` 帧之前调用，不满足时调用方记略去、不发送；
//! - 成员名与附件名是不可信文本：只进了 `ChildRef` 的字符串字段，从不当作文件系统路径（D61 第 6 点）。
//!
//! 切片 5 第 0 步给出完整实现与纯函数的单元测试（base64 编码、预算计数）：各解析器轨道直接用这些类型。

use std::io::{self, Read, Write};

use clairmap_contracts::ir::{ChildRef, ChildRelation, NAME_RAW_MAX_BYTES, NameEncoding};
use clairmap_contracts::worker::{ChildHeader, FrameKind};
use sha2::{Digest, Sha256};

use crate::frame::{ConnError, IrSink};
use crate::input::hex;
use crate::protocol::Outgoing;

use super::input::SharedConn;

/// 一个数据帧的载荷上限（字节）：再受 `task.limits.max_frame` 约束。成员是流式解出的，缓冲与成员大小无关。
pub(crate) const DATA_CHUNK_MAX: usize = 1 << 20;

/// 一个子文件的描述（解析器给出）。名称是解码后的展示形式；不是严格 UTF-8 时另给原始字节与所用编码（D64）。
/// 不实现 `Debug`：名称与原始字节来自资料。
#[derive(Clone, PartialEq)]
pub(crate) struct ChildSpec {
    /// 成员名 / 附件名（展示形式，untrusted）。
    pub(crate) name: String,
    /// 名称的无损原始字节；名称本来就是合法 UTF-8 时为 `None`。至多 4096 字节：超过时发射器丢弃它与 `name_encoding`
    /// （核心按 [`NAME_RAW_MAX_BYTES`] 复核，超出拒收；只留展示形式 `name`）。
    pub(crate) name_raw: Option<Vec<u8>>,
    /// `name_raw` 解码成 `name` 时用的编码；没有 `name_raw` 时为 `None`。
    pub(crate) name_encoding: Option<NameEncoding>,
    /// 与父文件的关系。
    pub(crate) relation: ChildRelation,
    /// 容器里记录的修改时间（Unix 毫秒）；没有记录时为 `None`。
    pub(crate) modified: Option<i64>,
    /// 子文件字节数（成员解压后的长度）。
    pub(crate) size: u64,
}

/// 一个已发出的子文件（`ir-refs` 里按发送顺序引用它）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ChildSent {
    /// 本任务内从 0 起连续编号（`child` 帧的 `index`）。
    pub(crate) index: u32,
    /// 边发边算的 SHA-256（`ir-refs.children[index].sha256`）。
    pub(crate) sha256: [u8; 32],
    /// 发送的字节数。
    pub(crate) size: u64,
}

/// 一个子文件的结局：发出、因限额略去，或读不满声明长度（按损坏处理，不发任何帧）。
/// 后两种都计入 `done.stats`：略去计 `omitted_children` / `omitted_bytes`，损坏只让容器标 `partial_failure`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChildOutcome {
    Sent(ChildSent),
    Omitted {
        bytes: u64,
    },
    /// 声明了 `bytes` 字节，实际读不满（截断的流式容器、解压错误）。没有发出 `child` 帧。
    Corrupt {
        bytes: u64,
    },
}

/// 发送前先完整读出、可以判损坏的成员长度上限：`tar.gz` 这类流式解压的成员自报长度可能大于实际，
/// 先读进内存就能在发出任何帧之前发现。超过它的成员仍然边读边发（截断时会以会话错误结束，见已知限制）。
pub(crate) const SPOOL_MAX: u64 = 16 << 20;

/// 子文件发射器接口。解析器只经它把成员交给核心：限额判断、发送、哈希与引用列表都在实现里。
pub(crate) trait ChildSink {
    /// 发之前先查预算：子文件数到 `max_children`、累计字节到 `max_child_bytes` 时返回 `false`（调用方记略去）。
    /// 不满足时不得发送任何帧。
    fn reserve(&mut self, size: u64) -> bool;

    /// 发送一个子文件：`child` 帧（不带哈希）加数据帧，边发边算 SHA-256。`data` 必须恰好给出 `spec.size` 字节；
    /// 读不满时在发出任何帧之前返回 [`ChildOutcome::Corrupt`]（不超过 [`SPOOL_MAX`] 的成员），会话出错返回
    /// [`ConnError::Broken`]。预算不满足时返回 [`ChildOutcome::Omitted`]，不发帧。
    fn emit(&mut self, spec: ChildSpec, data: &mut dyn Read) -> Result<ChildOutcome, ConnError>;

    /// 已发出的子文件引用（按发送顺序；交给 `IrEmitter::refs`，数量必须与 `child` 帧一致）。
    fn refs(&self) -> Vec<ChildRef>;

    /// 已发出的子文件数。
    fn sent(&self) -> u32;

    /// 因限额略去的子文件数。
    fn omitted(&self) -> u32;

    /// 因限额略去的字节数。
    fn omitted_bytes(&self) -> u64;

    /// 读不满声明长度、没有发出的子文件数（容器据此标 `partial_failure`）。
    fn corrupt(&self) -> u32 {
        0
    }
}

/// `Conn` 上的实现：`child` 帧与数据帧经同一条会话发出（`child` 帧在 `working`、`emitting` 下发；`ir-refs` 之前发完）。
pub(crate) struct FrameChildSink<'c, R: Read, W: Write> {
    conn: SharedConn<'c, R, W>,
    frame_cap: usize,
    max_children: u32,
    max_child_bytes: u64,
    sent: u32,
    child_bytes: u64,
    omitted: u32,
    omitted_bytes: u64,
    corrupt: u32,
    refs: Vec<ChildRef>,
}

impl<'c, R: Read, W: Write> FrameChildSink<'c, R, W> {
    /// 新建。`task.limits` 给出 `max_frame`（数据帧载荷上限，同时受 [`DATA_CHUNK_MAX`] 约束）、`max_children` 与
    /// `max_child_bytes`。
    pub(crate) fn new(
        conn: SharedConn<'c, R, W>,
        limits: &clairmap_contracts::worker::TaskLimits,
    ) -> Self {
        let frame_cap = usize::try_from(limits.max_frame)
            .unwrap_or(usize::MAX)
            .min(DATA_CHUNK_MAX);
        Self {
            conn,
            frame_cap,
            max_children: limits.max_children,
            max_child_bytes: limits.max_child_bytes,
            sent: 0,
            child_bytes: 0,
            omitted: 0,
            omitted_bytes: 0,
            corrupt: 0,
            refs: Vec::new(),
        }
    }
}

impl<R: Read, W: Write> ChildSink for FrameChildSink<'_, R, W> {
    fn reserve(&mut self, size: u64) -> bool {
        self.sent < self.max_children
            && self.child_bytes.saturating_add(size) <= self.max_child_bytes
    }

    fn emit(&mut self, spec: ChildSpec, data: &mut dyn Read) -> Result<ChildOutcome, ConnError> {
        if !self.reserve(spec.size) {
            self.omitted = self.omitted.saturating_add(1);
            self.omitted_bytes = self.omitted_bytes.saturating_add(spec.size);
            return Ok(ChildOutcome::Omitted { bytes: spec.size });
        }
        // 不超过 SPOOL_MAX 的成员先完整读出来：读不满时还没发出任何帧，可以按损坏处理而不是把会话打断。
        let mut spooled: Option<Vec<u8>> = None;
        if spec.size <= SPOOL_MAX {
            let Ok(size) = usize::try_from(spec.size) else {
                self.corrupt = self.corrupt.saturating_add(1);
                return Ok(ChildOutcome::Corrupt { bytes: spec.size });
            };
            let mut buffer = vec![0_u8; size];
            if !read_content(data, &mut buffer) {
                self.corrupt = self.corrupt.saturating_add(1);
                return Ok(ChildOutcome::Corrupt { bytes: spec.size });
            }
            spooled = Some(buffer);
        }
        let index = self.sent;
        self.conn.borrow_mut().send_json(
            Outgoing::Child { size: spec.size },
            FrameKind::Child,
            &ChildHeader {
                index,
                size: spec.size,
                sha256: None,
            },
        )?;
        let mut hasher = Sha256::new();
        let mut buf = vec![0_u8; self.frame_cap.max(1)];
        let mut remaining = spec.size;
        let mut spool_pos = 0usize;
        while remaining > 0 {
            let want = usize::try_from(remaining.min(buf.len() as u64)).unwrap_or(buf.len());
            let chunk: &[u8] = if let Some(spool) = &spooled {
                let end = spool_pos.saturating_add(want);
                let chunk = &spool[spool_pos..end];
                spool_pos = end;
                chunk
            } else {
                let mut filled = 0;
                while filled < want {
                    match data.read(&mut buf[filled..want]) {
                        Ok(0) => return Err(ConnError::Broken),
                        Ok(read) => filled += read,
                        Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                        Err(_) => return Err(ConnError::Broken),
                    }
                }
                &buf[..want]
            };
            hasher.update(chunk);
            let len = u32::try_from(chunk.len()).unwrap_or(u32::MAX);
            self.conn
                .borrow_mut()
                .send(Outgoing::Data { len }, FrameKind::Data, chunk)?;
            remaining -= u64::from(len);
        }
        let sha256: [u8; 32] = hasher.finalize().into();
        // 原始名称超限（至多 4 KiB，核心复核）：丢弃无损字节与编码标记，只留展示形式（它由 IrEmitter 截到 max_string）。
        let keep_raw = spec
            .name_raw
            .as_ref()
            .is_some_and(|raw| raw.len() <= NAME_RAW_MAX_BYTES);
        self.refs.push(ChildRef {
            name: spec.name,
            sha256: hex(&sha256),
            size: spec.size,
            relation: spec.relation,
            name_raw: if keep_raw {
                spec.name_raw.as_deref().map(base64)
            } else {
                None
            },
            name_encoding: if keep_raw { spec.name_encoding } else { None },
            modified: spec.modified,
        });
        self.sent = self.sent.saturating_add(1);
        self.child_bytes = self.child_bytes.saturating_add(spec.size);
        Ok(ChildOutcome::Sent(ChildSent {
            index,
            sha256,
            size: spec.size,
        }))
    }

    fn refs(&self) -> Vec<ChildRef> {
        self.refs.clone()
    }

    fn sent(&self) -> u32 {
        self.sent
    }

    fn omitted(&self) -> u32 {
        self.omitted
    }

    fn omitted_bytes(&self) -> u64 {
        self.omitted_bytes
    }

    fn corrupt(&self) -> u32 {
        self.corrupt
    }
}

/// 把 `data` 恰好读满 `out`；提前结束或读取出错返回 `false`。
fn read_content(data: &mut dyn Read, out: &mut [u8]) -> bool {
    let mut filled = 0;
    while filled < out.len() {
        match data.read(&mut out[filled..]) {
            Ok(0) => return false,
            Ok(read) => filled += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return false,
        }
    }
    true
}

/// `Conn` 上发 IR 帧的一端（交给 `IrEmitter` 与 `BlockEmitter`）：与 [`FrameChildSink`] 共享同一条 `Conn`。
pub(crate) struct ConnIrSink<'c, R: Read, W: Write> {
    conn: SharedConn<'c, R, W>,
}

impl<'c, R: Read, W: Write> ConnIrSink<'c, R, W> {
    /// 包住共享句柄。
    pub(crate) fn new(conn: SharedConn<'c, R, W>) -> Self {
        Self { conn }
    }

    /// 发 `ir-head`（解析器选定之后、任何块之前）。
    pub(crate) fn send_head(
        &mut self,
        head: &clairmap_contracts::worker::IrHead,
    ) -> Result<(), ConnError> {
        self.conn
            .borrow_mut()
            .send_json(Outgoing::IrHead, FrameKind::IrHead, head)
    }
}

/// 发 `ocr-plan`、收 `ocr-cache`（切片 7，ADR-0038 D86；每个任务至多一次）。
impl<R: Read, W: Write> crate::kinds::image::plan::PlanSink for ConnIrSink<'_, R, W> {
    fn ocr_plan(
        &mut self,
        plan: &clairmap_contracts::worker::OcrPlan,
    ) -> Result<clairmap_contracts::worker::OcrCacheReply, ConnError> {
        self.conn.borrow_mut().ocr_plan(plan)
    }
}

impl<R: Read, W: Write> IrSink for ConnIrSink<'_, R, W> {
    fn send_ir(&mut self, kind: FrameKind, payload: &[u8]) -> Result<(), ConnError> {
        self.conn.borrow_mut().send_ir(kind, payload)
    }

    fn sent(&self) -> u64 {
        self.conn.borrow().sent()
    }
}

/// 标准 Base64（RFC 4648，带 `=` 填充）：`ChildRef.name_raw` 的编码。worker 不引入 base64 依赖，这里二十行。
pub(crate) fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b1 = u32::from(chunk[0]);
        let b2 = chunk.get(1).map_or(0, |byte| u32::from(*byte));
        let b3 = chunk.get(2).map_or(0, |byte| u32::from(*byte));
        let n = (b1 << 16) | (b2 << 8) | b3;
        out.push(char::from(ALPHABET[(n >> 18) as usize & 63]));
        out.push(char::from(ALPHABET[(n >> 12) as usize & 63]));
        out.push(if chunk.len() > 1 {
            char::from(ALPHABET[(n >> 6) as usize & 63])
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            char::from(ALPHABET[n as usize & 63])
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // REQ: ING-009（成员名的无损原始字节以此编码交给核心，ADR-0036 D61 第 6 点）
    #[test]
    fn ing_009_base64_matches_the_standard_vectors() {
        for (raw, encoded) in [
            (&b""[..], ""),
            (b"f", "Zg=="),
            (b"fo", "Zm8="),
            (b"foo", "Zm9v"),
            (b"foob", "Zm9vYg=="),
            (b"fooba", "Zm9vYmE="),
            (b"foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(raw), encoded);
        }
        // 非 UTF-8 的成员名（GBK 的“报告”）：编码后的每个字符都在标准字母表里
        let gbk = [0xB1, 0xA8, 0xB8, 0xE6];
        let encoded = base64(&gbk);
        assert_eq!(encoded.len(), 8);
        assert!(
            encoded
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/' || b == b'=')
        );
    }

    // REQ: ING-009（自报长度读不满的成员按损坏处理，不发任何帧；变异测试用例 447 暴露的会话错误）
    #[test]
    fn ing_009_a_short_member_is_corrupt_and_emits_nothing() {
        use std::cell::RefCell;
        use std::io::Cursor;
        use std::rc::Rc;

        use clairmap_contracts::ir::ChildRelation;
        use clairmap_contracts::worker::{
            FrameHeader, FrameKind, MAX_FRAME_BYTES, MAX_READ_BYTES, TaskLimits,
        };

        use crate::frame::Conn;
        use crate::protocol::{Outgoing, Role};

        let limits = TaskLimits {
            max_blocks: 100,
            max_block_text: 1024,
            max_depth: 8,
            max_string: 256,
            max_child_refs: 10,
            max_external_refs: 10,
            max_output: 1 << 20,
            output_stop: 1 << 19,
            max_frame: MAX_FRAME_BYTES,
            max_read: MAX_READ_BYTES,
            read_quota: 1 << 20,
            max_children: 10,
            max_child_bytes: 1 << 20,
        };
        // 会话要以 hello → task 走到 working 状态才能发 child。
        let mut core = Vec::new();
        let header = FrameHeader {
            kind: FrameKind::Task,
            len: 2,
        };
        core.extend_from_slice(&header.encode());
        core.extend_from_slice(b"{}");
        let mut out = Vec::new();
        {
            let mut conn = Conn::new(Cursor::new(core), &mut out, Role::Task);
            conn.send(Outgoing::Hello, FrameKind::Hello, b"{}")
                .expect("hello");
            let _ = conn.recv().expect("task");
            let shared = Rc::new(RefCell::new(&mut conn));
            let mut sink = FrameChildSink::new(shared, &limits);
            let mut data = Cursor::new(vec![1_u8, 2, 3]);
            let outcome = sink
                .emit(
                    ChildSpec {
                        name: "member.bin".into(),
                        name_raw: None,
                        name_encoding: None,
                        relation: ChildRelation::ArchiveMember,
                        modified: None,
                        size: 5,
                    },
                    &mut data,
                )
                .expect("读不满不是会话错误");
            assert_eq!(outcome, ChildOutcome::Corrupt { bytes: 5 });
            assert_eq!(sink.sent(), 0, "没有发出 child 帧");
            assert!(sink.refs().is_empty());
            assert_eq!(sink.corrupt(), 1);
        }
        // 标准输出里只有 hello 一帧，没有 child 或数据帧。
        assert_eq!(out.len(), FrameHeader::LEN + 2);
    }
}
