//! 解析器的输入源：按需向核心取数（经已有的 `input::ReadPlan` 算范围与配额，`frame::Conn::read_input` 发 `read`）。
//!
//! 解析器只面向 [`Source`]：顺序读、看开头一段（魔数与编码判定）、知道自己读到了哪里、读完全部输入后核对 SHA-256。
//! 真实现 [`ConnSource`] 包着 `Conn`；单元测试用内存源（`VecSource`）。
//!
//! 限额内的停止：取数配额用尽、或输出已到停止线（调用方按 `emit::Flow` 判断）时不再取数，没读的字节计为略去量。
//!
//! # 内存
//!
//! [`ConnSource`] 只持有一个取数缓冲：判定阶段至多攒到调用方要的前缀长度（至多 1 MiB），之后每次取数至多 `max_read`（1 MiB）。
//! [`VecSource`] 直接把构造时给的字节当输入。
//!
//! # 同一条 `Conn` 上的取数与发帧
//!
//! 解析器要同时拿到输入源（经 `Conn` 发 `read`）和 IR 的去处（经同一个 `Conn` 发 `ir-blocks`），而 `ConnSource` 独占着 `Conn`。
//! 所以 `Conn` 放在 `Rc<RefCell<…>>` 里：[`ConnSource::sink`] 给出发帧的一端，[`ConnSource::with_conn`] 用来发 `ir-head`，
//! [`ConnSource::reopen`] 从头再开一个源（配置解析失败退回纯文本时用，D53 第 2 点）。三端各自只在一次调用的时长里借用 `Conn`，
//! 不会同时借两次。

use std::cell::{Cell, RefCell, RefMut};
use std::rc::Rc;

use clairmap_contracts::worker::{FrameKind, Task};

use crate::frame::{Conn, ConnError, IrSink};
use crate::input::{InputDigest, Next, ReadPlan};

/// 解析器读输入的错误。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SourceError {
    /// 读写失败或协议不合格（会话随之结束，退出码 `EXIT_SESSION_BROKEN`）。
    Io,
    /// 取数配额用尽：还有 `unread` 个字节没读。不是错误：调用方把没读的字节计为略去量并标 `truncated`。
    Quota { unread: u64 },
}

impl From<ConnError> for SourceError {
    fn from(_: ConnError) -> Self {
        Self::Io
    }
}

/// 顺序读取的输入源。
pub(crate) trait Source {
    /// 输入的总字节数（`task.input_len`）。
    fn len(&self) -> u64;
    /// 是否为空输入。
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// 已经交给解析器的字节数（从 0 起顺序计）。
    fn pos(&self) -> u64;
    /// 保证开头 `n` 个字节都已读入缓冲并返回它们（至多 `n`，输入更短时就是全部）；已读入的不再计费。
    /// 调用方只用于判定（魔数 [`SNIFF_LEN`](crate::kinds::text::magic::SNIFF_LEN)、编码
    /// [`SNIFF_BYTES`](crate::kinds::text::encoding::SNIFF_BYTES)），`n` 不超过 1 MiB。
    fn prefix(&mut self, n: usize) -> Result<&[u8], SourceError>;
    /// 返回下一段尚未交给解析器的字节（至少 1 个字节，至多一次取数的量），并把它们记为已交出。
    /// 全部交出完返回空切片；配额用尽而还有没交出的字节时返回 [`SourceError::Quota`]。
    fn next_chunk(&mut self) -> Result<&[u8], SourceError>;
    /// 输入是否已全部交出（或配额用尽后不再取）。
    fn finished(&self) -> bool;
    /// 没读的字节数（配额用尽时大于 0；读完后为 0）。
    fn unread(&self) -> u64;
    /// 全部输入都读到之后的 SHA-256 自查：读完了返回 `Some(matches)`，没读完返回 `None`（此时文档标 `truncated`，不做自查）。
    fn digest_check(self) -> Option<bool>;
}

/// `Conn` 的共享句柄：取数的一端、发帧的一端与发 `ir-head` 的一端各持一份。
type SharedConn<'c, R, W> = Rc<RefCell<&'c mut Conn<R, W>>>;

/// 同一条 `Conn` 的句柄：取数的一端、发帧的一端与发 `ir-head` 的一端各持一份（见模块文档）。
pub(crate) struct ConnHandle<'c, R, W>
where
    R: std::io::Read,
    W: std::io::Write,
{
    conn: SharedConn<'c, R, W>,
    /// 本任务的累计取数计费：跨“重开输入源”共享（配置退回时从头再读一遍，核心按任务会话累计配额，不是按源）。
    charged: Rc<Cell<u64>>,
}

impl<'c, R: std::io::Read, W: std::io::Write> ConnHandle<'c, R, W> {
    /// 借 `Conn` 发一帧（如 `ir-head`）。调用方不得在借用期间取数。
    pub(crate) fn send_json<T: serde::Serialize>(
        &self,
        frame: crate::protocol::Outgoing,
        kind: FrameKind,
        value: &T,
    ) -> Result<(), ConnError> {
        self.conn.borrow_mut().send_json(frame, kind, value)
    }

    /// 从头开一个取数的一端（第一次，或配置解析失败后的退路）。取数计费接着上一个源累计。
    pub(crate) fn source(&self, task: &Task) -> ConnSource<'c, R, W> {
        ConnSource::shared(
            ConnHandle {
                conn: Rc::clone(&self.conn),
                charged: Rc::clone(&self.charged),
            },
            task,
        )
    }
}

/// 真实现：`Conn` 上的取数。按 `ReadPlan` 的顺序取，边读边算 SHA-256。
pub(crate) struct ConnSource<'c, R, W>
where
    R: std::io::Read,
    W: std::io::Write,
{
    conn: ConnHandle<'c, R, W>,
    plan: ReadPlan,
    digest: InputDigest,
    expected: String,
    len: u64,
    buf: Vec<u8>,
    /// `buf[0]` 在输入里的偏移。
    buf_start: u64,
    /// `buf` 里已经交给解析器的位置。
    handed: usize,
    /// 配额用尽时没读的字节数。
    unread: u64,
    /// 全部输入都已取到（配额没把它截断）。
    fetched_all: bool,
}

impl<'c, R: std::io::Read, W: std::io::Write> ConnSource<'c, R, W> {
    /// `task` 给出 `input_len`、`input_sha256`、`read_block` 与限额。
    pub(crate) fn new(
        conn: &'c mut Conn<R, W>,
        task: &clairmap_contracts::worker::Task,
    ) -> ConnSource<'c, R, W> {
        Self::shared(
            ConnHandle {
                conn: Rc::new(RefCell::new(conn)),
                charged: Rc::new(Cell::new(0)),
            },
            task,
        )
    }

    fn shared(conn: ConnHandle<'c, R, W>, task: &Task) -> Self {
        let plan = ReadPlan::resume(task, conn.charged.get());
        ConnSource {
            conn,
            plan,
            digest: InputDigest::default(),
            expected: task.input_sha256.clone(),
            len: task.input_len,
            buf: Vec::new(),
            buf_start: 0,
            handed: 0,
            unread: 0,
            fetched_all: task.input_len == 0,
        }
    }

    /// 同一条 `Conn` 的句柄：发 `ir-head`、从头再开一个源（配置解析失败退回纯文本时用，已经取过的字节会重新取数、
    /// 在同一个累计计费上继续计费）。
    pub(crate) fn handle(&self) -> ConnHandle<'c, R, W> {
        ConnHandle {
            conn: Rc::clone(&self.conn.conn),
            charged: Rc::clone(&self.conn.charged),
        }
    }

    /// 取数直到缓冲里至少有 `want` 个字节，或输入取完，或配额用尽。
    fn fill(&mut self, want: usize) -> Result<(), SourceError> {
        while self.buf.len() < want {
            match self.plan.next() {
                Next::Read { offset, len } => {
                    let data = self
                        .conn
                        .conn
                        .borrow_mut()
                        .read_input(offset, len)
                        .map_err(SourceError::from)?;
                    if data.len() != len as usize {
                        return Err(SourceError::Io);
                    }
                    self.digest.update(&data);
                    self.buf.extend_from_slice(&data);
                    // 计费跨输入源累计：配置退回后从头再读一遍时，接着上一个源的已计费量
                    self.conn.charged.set(self.plan.charged());
                }
                Next::End => {
                    self.fetched_all = true;
                    return Ok(());
                }
                Next::QuotaExhausted { unread } => {
                    self.unread = unread;
                    return Ok(());
                }
            }
        }
        Ok(())
    }
}

impl<R: std::io::Read, W: std::io::Write> Source for ConnSource<'_, R, W> {
    fn len(&self) -> u64 {
        self.len
    }

    fn pos(&self) -> u64 {
        self.buf_start + self.handed as u64
    }

    fn prefix(&mut self, n: usize) -> Result<&[u8], SourceError> {
        self.fill(n)?;
        let have = self.buf.len().min(n);
        Ok(&self.buf[..have])
    }

    fn next_chunk(&mut self) -> Result<&[u8], SourceError> {
        if self.handed < self.buf.len() {
            let start = self.handed;
            self.handed = self.buf.len();
            return Ok(&self.buf[start..]);
        }
        // 缓冲里的都交出去了：换下一段
        self.buf_start += self.buf.len() as u64;
        self.buf.clear();
        self.handed = 0;
        self.fill(1)?;
        if self.buf.is_empty() {
            if self.unread > 0 {
                return Err(SourceError::Quota {
                    unread: self.unread,
                });
            }
            return Ok(&[]);
        }
        self.handed = self.buf.len();
        Ok(&self.buf[..])
    }

    fn finished(&self) -> bool {
        self.fetched_all && self.handed == self.buf.len()
    }

    fn unread(&self) -> u64 {
        self.len.saturating_sub(self.pos())
    }

    fn digest_check(self) -> Option<bool> {
        if self.fetched_all {
            Some(self.digest.matches(&self.expected))
        } else {
            None
        }
    }
}

/// `Conn` 上发 IR 帧的一端：与 [`ConnSource`] 共享同一条 `Conn`（见模块文档）。
pub(crate) struct ConnIrSink<'c, R, W>
where
    R: std::io::Read,
    W: std::io::Write,
{
    conn: SharedConn<'c, R, W>,
}

impl<'c, R: std::io::Read, W: std::io::Write> ConnHandle<'c, R, W> {
    /// 发 IR 帧的一端（交给解析器与发射器）。
    pub(crate) fn sink(&self) -> ConnIrSink<'c, R, W> {
        ConnIrSink {
            conn: Rc::clone(&self.conn),
        }
    }
}

impl<R: std::io::Read, W: std::io::Write> IrSink for ConnIrSink<'_, R, W> {
    fn send_ir(&mut self, kind: FrameKind, payload: &[u8]) -> Result<(), ConnError> {
        let mut conn: RefMut<'_, &mut Conn<R, W>> = self.conn.borrow_mut();
        conn.send_ir(kind, payload)
    }

    fn sent(&self) -> u64 {
        self.conn.borrow().sent()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::Cursor;

    use clairmap_contracts::ir::{BlockKind, Locator, ParserInfo, TextOrigin};
    use clairmap_contracts::worker::{
        Hello, IrHead, IrHeadFormat, NetCheck, ReadRequest, Task, TaskKind, TaskLimits,
        WORKER_PROTOCOL_VERSION, WireBlock, WorkerKind,
    };

    use super::*;
    use crate::emit::tests::{decode_blocks, limits};
    use crate::emit::{Flow, IrEmitter};
    use crate::input::sha256_hex;
    use crate::protocol::{Outgoing, Role};
    use clairmap_contracts::worker::{FrameHeader, MAX_FRAME_BYTES};

    /// 把若干帧编码成字节流（核心一侧的写法）。
    fn frames(items: &[(FrameKind, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        for (kind, payload) in items {
            let len = u32::try_from(payload.len()).expect("长度");
            out.extend_from_slice(&FrameHeader { kind: *kind, len }.encode());
            out.extend_from_slice(payload);
        }
        out
    }

    /// 把字节流拆回帧（测试里充当核心的读线程）。
    fn split(mut bytes: &[u8]) -> Vec<(FrameKind, Vec<u8>)> {
        let mut out = Vec::new();
        while !bytes.is_empty() {
            let raw: [u8; 5] = bytes[..5].try_into().expect("帧头");
            let header = FrameHeader::decode(raw, MAX_FRAME_BYTES).expect("合格的帧头");
            let len = header.len as usize;
            out.push((header.kind, bytes[5..5 + len].to_vec()));
            bytes = &bytes[5 + len..];
        }
        out
    }

    /// 内存源：单元测试用。`max_chunk` 是一次交出的上限（0 表示一次交出全部），用来模拟取数的分段。
    pub(crate) struct VecSource {
        data: Vec<u8>,
        handed: usize,
        max_chunk: usize,
        expected: String,
        digest: InputDigest,
        /// 取数配额（字节）：最多读到这个偏移；`None` 不限。
        pub(crate) quota: Option<u64>,
    }

    impl VecSource {
        pub(crate) fn new(data: Vec<u8>) -> Self {
            Self::chunked(data, 0)
        }

        /// 每次至多交出 `max_chunk` 个字节。
        pub(crate) fn chunked(data: Vec<u8>, max_chunk: usize) -> Self {
            Self {
                expected: sha256_hex(&data),
                data,
                handed: 0,
                max_chunk,
                digest: InputDigest::default(),
                quota: None,
            }
        }

        /// 期望的 SHA-256 换成别的值（测自查失败）。
        pub(crate) fn with_expected(mut self, expected: &str) -> Self {
            self.expected = expected.to_string();
            self
        }

        /// 按任务构造：期望的 SHA-256 取 `task.input_sha256`，取数配额按 `ReadPlan` 能读到的总字节数算（模拟 `ConnSource`）。
        pub(crate) fn for_task(data: Vec<u8>, task: &Task, max_chunk: usize) -> Self {
            let mut plan = ReadPlan::new(task);
            let mut limit = 0_u64;
            while let Next::Read { len, .. } = plan.next() {
                limit += u64::from(len);
            }
            Self {
                quota: Some(limit),
                ..Self::chunked(data, max_chunk).with_expected(&task.input_sha256)
            }
        }

        /// 把输入全部交出（不限配额），返回交出的字节。
        pub(crate) fn drain(&mut self) -> Vec<u8> {
            let mut got = Vec::new();
            while let Ok(chunk) = self.next_chunk() {
                if chunk.is_empty() {
                    break;
                }
                got.extend_from_slice(chunk);
            }
            got
        }
    }

    impl Source for VecSource {
        fn len(&self) -> u64 {
            self.data.len() as u64
        }
        fn pos(&self) -> u64 {
            self.handed as u64
        }
        fn prefix(&mut self, n: usize) -> Result<&[u8], SourceError> {
            Ok(&self.data[..self.data.len().min(n)])
        }
        fn next_chunk(&mut self) -> Result<&[u8], SourceError> {
            let limit = self.quota.map_or(self.data.len() as u64, |quota| {
                quota.min(self.data.len() as u64)
            }) as usize;
            if self.handed >= limit {
                if self.handed < self.data.len() {
                    return Err(SourceError::Quota {
                        unread: (self.data.len() - self.handed) as u64,
                    });
                }
                return Ok(&[]);
            }
            let start = self.handed;
            let end = if self.max_chunk == 0 {
                limit
            } else {
                start.saturating_add(self.max_chunk).min(limit)
            };
            self.digest.update(&self.data[start..end]);
            self.handed = end;
            Ok(&self.data[start..end])
        }
        fn finished(&self) -> bool {
            self.handed >= self.data.len()
        }
        fn unread(&self) -> u64 {
            (self.data.len() - self.handed) as u64
        }
        fn digest_check(self) -> Option<bool> {
            if self.handed == self.data.len() {
                Some(self.digest.matches(&self.expected))
            } else {
                None
            }
        }
    }

    // REQ: SBX-005
    #[test]
    fn sbx_005_vec_source_hands_out_chunks_in_order_and_checks_digest_only_when_complete() {
        let data = b"abcdefghij".to_vec();
        let mut source = VecSource::chunked(data.clone(), 3);
        assert_eq!(source.prefix(4).unwrap(), b"abcd");
        assert_eq!(source.pos(), 0, "看前缀不算交出");
        let mut got = Vec::new();
        while let Ok(chunk) = source.next_chunk() {
            if chunk.is_empty() {
                break;
            }
            got.extend_from_slice(chunk);
        }
        assert_eq!(got, data);
        assert!(source.finished());
        assert_eq!(source.unread(), 0);
        assert_eq!(source.digest_check(), Some(true));

        let mut source = VecSource::chunked(data.clone(), 4);
        source.quota = Some(5);
        assert_eq!(source.next_chunk().unwrap(), b"abcd");
        assert_eq!(source.next_chunk().unwrap(), b"e", "最后一段只到配额");
        assert_eq!(
            source.next_chunk(),
            Err(SourceError::Quota { unread: 5 }),
            "配额用尽时不再交出"
        );
        assert_eq!(source.unread(), 5);
        assert_eq!(source.digest_check(), None, "没读完不自查");

        let mut wrong = VecSource::new(data.clone()).with_expected(&"0".repeat(64));
        assert_eq!(wrong.drain().len(), 10);
        assert_eq!(wrong.digest_check(), Some(false), "期望值不符时自查失败");

        let mut empty = VecSource::new(Vec::new());
        assert_eq!(empty.prefix(10).unwrap(), b"");
        assert_eq!(empty.next_chunk().unwrap(), b"");
        assert_eq!(empty.digest_check(), Some(true));
    }

    // REQ: SBX-005
    #[test]
    fn sbx_005_conn_source_reads_in_plan_order_and_shares_the_conn_with_the_sink() {
        let input: Vec<u8> = (0..200_000_u32).map(|i| (i % 251) as u8).collect();
        let task = Task {
            ocr: None,
            task_id: "01900000-0000-7000-8000-000000000000".into(),
            task_kind: TaskKind::Parse,
            input_len: input.len() as u64,
            input_sha256: sha256_hex(&input),
            format_hint: None,
            read_block: 4096,
            limits: TaskLimits {
                max_read: 10_000,
                ..limits()
            },
            passwords: None,
            yara: None,
        };
        // 核心一侧预先按同样的取数计划备好数据帧
        let mut core = frames(&[(FrameKind::Task, &serde_json::to_vec(&task).expect("task"))]);
        let mut plan = ReadPlan::new(&task);
        while let Next::Read { offset, len } = plan.next() {
            core.extend(frames(&[(
                FrameKind::Data,
                &input[offset as usize..(offset + u64::from(len)) as usize],
            )]));
        }
        let mut out = Vec::new();
        let check = {
            let mut conn = Conn::new(Cursor::new(core), &mut out, Role::Task);
            conn.send_json(Outgoing::Hello, FrameKind::Hello, &hello())
                .expect("hello");
            let task = crate::session::recv_task(&mut conn).expect("task");
            let mut source = ConnSource::new(&mut conn, &task);
            let handle = source.handle();
            let mut sink = handle.sink();
            let prefix = source.prefix(8192).expect("prefix");
            assert_eq!(prefix.len(), 8192);
            assert_eq!(&prefix[..4], &input[..4]);
            // 发 ir-head 走同一个 Conn
            handle
                .send_json(
                    Outgoing::IrHead,
                    FrameKind::IrHead,
                    &IrHead {
                        ir_version: 1,
                        sha256: task.input_sha256.clone(),
                        size: task.input_len,
                        format: IrHeadFormat {
                            detected: "text".into(),
                            extension_mismatch: false,
                            encoding: None,
                            markdown_tables: None,
                        },
                        parser: ParserInfo {
                            id: "clairmap.text".into(),
                            version: "1".into(),
                        },
                    },
                )
                .expect("ir-head");
            let mut emitter = IrEmitter::new(&task.limits);
            let mut collected = Vec::new();
            let mut pos = 0_usize;
            let mut stopped = false;
            loop {
                let chunk = source.next_chunk().expect("取数");
                if chunk.is_empty() {
                    break;
                }
                pos += chunk.len();
                collected.extend_from_slice(chunk);
                assert_eq!(source.pos(), pos as u64);
                let block = WireBlock {
                    kind: BlockKind::Paragraph,
                    text: "块".into(),
                    locator: Locator::default(),
                    parent: None,
                    hidden: None,
                    origin: TextOrigin::Native,
                    confidence: None,
                };
                if emitter.push(&mut sink, block).expect("push") == Flow::Stop {
                    stopped = true;
                    break;
                }
            }
            let summary = emitter.finish(&mut sink).expect("finish");
            assert!(!stopped, "限额内不会停");
            assert!(summary.stats.blocks > 0);
            assert_eq!(
                collected, input,
                "各段按顺序恰好是全部输入（前缀随第一段交出）"
            );
            assert!(source.finished());
            assert_eq!(source.unread(), 0);
            source.digest_check()
        };
        assert_eq!(check, Some(true));

        let frames = split(&out);
        assert_eq!(frames[0].0, FrameKind::Hello);
        let mut offset = 0_u64;
        let mut heads = 0;
        for (kind, payload) in &frames {
            match kind {
                FrameKind::Read => {
                    let read: ReadRequest = serde_json::from_slice(payload).expect("read");
                    assert_eq!(read.offset, offset, "顺序取数");
                    offset += u64::from(read.len);
                }
                FrameKind::IrHead => heads += 1,
                _ => {}
            }
        }
        assert_eq!(heads, 1);
        assert_eq!(offset, input.len() as u64, "顺序取完全部输入");
        assert!(!decode_blocks(&frames).is_empty());
    }

    // REQ: SBX-005
    #[test]
    fn sbx_005_conn_source_reports_quota_and_reopen_keeps_the_cumulative_charge() {
        let input: Vec<u8> = (0..50_000_u32).map(|i| (i % 251) as u8).collect();
        let mut limits = limits();
        limits.max_read = 8192;
        limits.read_quota = 20_000;
        let task = Task {
            ocr: None,
            task_id: "01900000-0000-7000-8000-000000000000".into(),
            task_kind: TaskKind::Parse,
            input_len: input.len() as u64,
            input_sha256: sha256_hex(&input),
            format_hint: None,
            read_block: 4096,
            limits,
            passwords: None,
            yara: None,
        };
        // 核心按计划备好前几段
        let mut core = frames(&[(FrameKind::Task, &serde_json::to_vec(&task).expect("task"))]);
        let mut reads = Vec::new();
        let mut plan = ReadPlan::new(&task);
        while let Next::Read { offset, len } = plan.next() {
            reads.push((offset, len));
        }
        assert_eq!(reads.len(), 2, "配额只够 2 次");
        for &(offset, len) in &reads {
            core.extend(frames(&[(
                FrameKind::Data,
                &input[offset as usize..(offset + u64::from(len)) as usize],
            )]));
        }
        let mut out = Vec::new();
        let mut conn = Conn::new(Cursor::new(core), &mut out, Role::Task);
        conn.send_json(Outgoing::Hello, FrameKind::Hello, &hello())
            .expect("hello");
        let task = crate::session::recv_task(&mut conn).expect("task");
        let mut source = ConnSource::new(&mut conn, &task);
        let mut got = Vec::new();
        let quota = loop {
            match source.next_chunk() {
                Ok([]) => break None,
                Ok(chunk) => got.extend_from_slice(chunk),
                Err(SourceError::Quota { unread }) => break Some(unread),
                Err(SourceError::Io) => panic!("IO"),
            }
        };
        assert_eq!(quota, Some(33_616));
        assert_eq!(got.len(), 16_384);
        assert_eq!(source.unread(), 33_616);
        // 重开：从头再读一遍，但计费接着上一个源累计（核心按任务会话累计配额，不是按源）：上一个源已用满配额，
        // 重开的源立即报配额用尽，不再发会被核心判违规的请求
        let handle = source.handle();
        let mut again = handle.source(&task);
        assert_eq!(source.digest_check(), None, "没读完不自查");
        match again.next_chunk() {
            Err(SourceError::Quota { unread }) => assert_eq!(unread, input.len() as u64),
            other => panic!("应报配额用尽：{other:?}"),
        }
        assert_eq!(again.pos(), 0, "重开的源从头开始");
    }

    fn hello() -> Hello {
        Hello {
            protocol: WORKER_PROTOCOL_VERSION,
            worker_kind: WorkerKind::Selfcheck,
            worker_version: "0.1.0".into(),
            locked: true,
            self_applied: Vec::new(),
            landlock_abi: 0,
            net_check: NetCheck::AfdEndpointDenied,
        }
    }
}
