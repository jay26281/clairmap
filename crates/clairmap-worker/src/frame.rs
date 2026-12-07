//! worker 一侧的帧读写（规范第 8.2、8.3 节）：标准输入读核心发来的帧，标准输出写协议帧。
//!
//! - 帧头用契约的纯函数 [`FrameHeader`] 编解码；读时先按上限检查长度再分配内存；
//! - 每发一帧都先过会话状态机（[`Protocol`]），不允许的帧不发；
//! - 帧层累计输出（规范第 8.8 节：全部控制帧与 IR 帧的载荷，不含子文件的数据帧）在这里计数，内容层的停止线据此判断；
//! - 每帧写完立即冲刷：核心读到完整的帧才处理，worker 随后可能阻塞在读标准输入上。
//!
//! 错误一律不带内容（[`ConnError`] 只有两种取值）：本进程不向任何地方写诊断文字。

use std::io::{self, Read, Write};

use clairmap_contracts::worker::{
    FrameHeader, FrameKind, MAX_FRAME_BYTES, OcrCacheReply, OcrPlan, ReadRequest,
};
use serde::Serialize;

use crate::protocol::{Incoming, Outgoing, Protocol, Role};

/// 会话无法继续。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConnError {
    /// 核心在帧边界上关闭了标准输入（运行结束、预启动的 worker 被收回）。
    Closed,
    /// 读写失败、帧不完整、帧头或载荷不合格、状态不允许、要发的帧超过上限。
    Broken,
}

impl From<io::Error> for ConnError {
    fn from(_: io::Error) -> Self {
        ConnError::Broken
    }
}

/// IR 帧的去处：[`crate::emit::IrEmitter`] 只经它发帧，单元测试用内存替身。
pub(crate) trait IrSink {
    /// 发一个 `ir-blocks` 或 `ir-refs` 帧。
    fn send_ir(&mut self, kind: FrameKind, payload: &[u8]) -> Result<(), ConnError>;
    /// 到目前为止的帧层累计输出（字节）。
    fn sent(&self) -> u64;
}

/// 一条会话的两端与状态。
pub(crate) struct Conn<R: Read, W: Write> {
    reader: R,
    writer: W,
    protocol: Protocol,
    /// 帧层累计输出：已发的控制帧与 IR 帧的载荷字节（含 `hello`，不含子文件的数据帧）。
    sent: u64,
    /// 单帧载荷上限：收到 `task` 之前是契约的 8 MiB，之后取 `task.limits.max_frame` 与它的较小者。
    max_frame: u32,
}

impl<R: Read, W: Write> Conn<R, W> {
    pub(crate) fn new(reader: R, writer: W, role: Role) -> Self {
        Self {
            reader,
            writer,
            protocol: Protocol::new(role),
            sent: 0,
            max_frame: MAX_FRAME_BYTES,
        }
    }

    #[cfg(test)]
    pub(crate) fn state(&self) -> crate::protocol::State {
        self.protocol.state()
    }

    /// 收到 `task` 后按任务的限额收紧单帧上限。
    pub(crate) fn set_max_frame(&mut self, max_frame: u32) {
        self.max_frame = max_frame.clamp(1, MAX_FRAME_BYTES);
    }

    pub(crate) fn max_frame(&self) -> u32 {
        self.max_frame
    }

    /// 发一帧：载荷非空且不超过单帧上限，状态机允许，再写出并冲刷。
    pub(crate) fn send(
        &mut self,
        frame: Outgoing,
        kind: FrameKind,
        payload: &[u8],
    ) -> Result<(), ConnError> {
        let len = u32::try_from(payload.len()).map_err(|_| ConnError::Broken)?;
        if len == 0 || len > self.max_frame {
            return Err(ConnError::Broken);
        }
        self.protocol.send(frame).map_err(|_| ConnError::Broken)?;
        self.writer.write_all(&FrameHeader { kind, len }.encode())?;
        self.writer.write_all(payload)?;
        self.writer.flush()?;
        if kind != FrameKind::Data {
            self.sent = self.sent.saturating_add(u64::from(len));
        }
        Ok(())
    }

    /// 发一个控制帧（载荷是 JSON）。
    pub(crate) fn send_json<T: Serialize>(
        &mut self,
        frame: Outgoing,
        kind: FrameKind,
        value: &T,
    ) -> Result<(), ConnError> {
        let payload = serde_json::to_vec(value).map_err(|_| ConnError::Broken)?;
        self.send(frame, kind, &payload)
    }

    /// 收一帧：帧头按契约解码（长度先查再分配），载荷读满，再过状态机。只接受核心会发的四种帧。
    pub(crate) fn recv(&mut self) -> Result<(FrameKind, Vec<u8>), ConnError> {
        let mut raw = [0_u8; FrameHeader::LEN];
        let first = loop {
            match self.reader.read(&mut raw[..1]) {
                Ok(0) => return Err(ConnError::Closed),
                Ok(_) => break raw[0],
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => return Err(ConnError::Broken),
            }
        };
        raw[0] = first;
        self.reader.read_exact(&mut raw[1..])?;
        let header = FrameHeader::decode(raw, MAX_FRAME_BYTES).map_err(|_| ConnError::Broken)?;
        let incoming = match header.kind {
            FrameKind::Task => Incoming::Task,
            FrameKind::Probe => Incoming::Probe,
            FrameKind::Data => Incoming::Data { len: header.len },
            FrameKind::OcrCache => Incoming::OcrCache,
            _ => return Err(ConnError::Broken),
        };
        let size = usize::try_from(header.len).map_err(|_| ConnError::Broken)?;
        let mut payload = vec![0_u8; size];
        self.reader.read_exact(&mut payload)?;
        self.protocol
            .recv(incoming)
            .map_err(|_| ConnError::Broken)?;
        Ok((header.kind, payload))
    }

    /// 取一段输入：发 `read`，收恰好 `len` 字节的数据帧（规范第 8.6 节）。范围与配额由调用方事先算好。
    pub(crate) fn read_input(&mut self, offset: u64, len: u32) -> Result<Vec<u8>, ConnError> {
        self.send_json(
            Outgoing::Read { len },
            FrameKind::Read,
            &ReadRequest { offset, len },
        )?;
        let (kind, data) = self.recv()?;
        if kind != FrameKind::Data {
            return Err(ConnError::Broken);
        }
        Ok(data)
    }

    /// 报要识别的图片清单，收核心的答复（切片 7，ADR-0038 D86）：缓存命中的行与延长后的识别预算。
    /// 每个任务最多一次；答复按契约严格解析（未知字段即断开）。
    pub(crate) fn ocr_plan(&mut self, plan: &OcrPlan) -> Result<OcrCacheReply, ConnError> {
        self.send_json(Outgoing::OcrPlan, FrameKind::OcrPlan, plan)?;
        let (kind, payload) = self.recv()?;
        if kind != FrameKind::OcrCache {
            return Err(ConnError::Broken);
        }
        serde_json::from_slice(&payload).map_err(|_| ConnError::Broken)
    }

    /// 敌意测试种类：绕开状态机与长度检查，直接写原始字节并冲刷。
    #[cfg(feature = "test-kinds")]
    pub(crate) fn raw(&mut self, bytes: &[u8]) -> Result<(), ConnError> {
        self.writer.write_all(bytes)?;
        self.writer.flush()?;
        Ok(())
    }

    /// 敌意测试种类：按给定的帧头字段写一帧（长度字段可以与载荷不符），绕开状态机。
    #[cfg(feature = "test-kinds")]
    pub(crate) fn raw_frame(
        &mut self,
        len_field: u32,
        kind_byte: u8,
        payload: &[u8],
    ) -> Result<(), ConnError> {
        let [a, b, c, d] = len_field.to_le_bytes();
        let mut bytes = vec![a, b, c, d, kind_byte];
        bytes.extend_from_slice(payload);
        self.raw(&bytes)
    }

    /// 测试种类：一直读标准输入直到核心关闭它（或出错），读到的字节丢弃。
    #[cfg(feature = "test-kinds")]
    pub(crate) fn drain(&mut self) {
        let _ = io::copy(&mut self.reader, &mut io::sink());
    }
}

impl<R: Read, W: Write> IrSink for Conn<R, W> {
    fn send_ir(&mut self, kind: FrameKind, payload: &[u8]) -> Result<(), ConnError> {
        let frame = match kind {
            FrameKind::IrBlocks => Outgoing::IrBlocks,
            FrameKind::IrRefs => Outgoing::IrRefs,
            _ => return Err(ConnError::Broken),
        };
        self.send(frame, kind, payload)
    }

    fn sent(&self) -> u64 {
        self.sent
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use clairmap_contracts::worker::{
        DoneStatus, Hello, NetCheck, WORKER_PROTOCOL_VERSION, WorkerKind,
    };

    use super::*;

    /// 把若干帧编码成字节流（核心一侧的写法）。
    pub(crate) fn frames(items: &[(FrameKind, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        for (kind, payload) in items {
            let len = u32::try_from(payload.len()).expect("长度");
            out.extend_from_slice(&FrameHeader { kind: *kind, len }.encode());
            out.extend_from_slice(payload);
        }
        out
    }

    /// 把字节流拆回帧（测试里充当核心的读线程）。
    pub(crate) fn split(mut bytes: &[u8]) -> Vec<(FrameKind, Vec<u8>)> {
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

    #[test]
    fn sbx_006_control_frames_roundtrip_through_the_wire_format() {
        let mut out = Vec::new();
        let mut conn = Conn::new(Cursor::new(Vec::new()), &mut out, Role::Task);
        conn.send_json(Outgoing::Hello, FrameKind::Hello, &hello())
            .expect("hello");
        let sent = conn.sent();
        let frames = split(&out);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].0, FrameKind::Hello);
        let back: Hello = serde_json::from_slice(&frames[0].1).expect("JSON");
        assert_eq!(back, hello());
        assert_eq!(sent, frames[0].1.len() as u64);
    }

    #[test]
    fn sbx_006_recv_reads_task_then_data_and_rejects_bad_headers() {
        let input = frames(&[(FrameKind::Task, b"{}"), (FrameKind::Data, b"abc")]);
        let mut out = Vec::new();
        let mut conn = Conn::new(Cursor::new(input), &mut out, Role::Task);
        conn.send(Outgoing::Hello, FrameKind::Hello, b"{}")
            .expect("hello");
        let (kind, payload) = conn.recv().expect("task");
        assert_eq!((kind, payload.as_slice()), (FrameKind::Task, &b"{}"[..]));
        let data = conn.read_input(0, 3).expect("数据");
        assert_eq!(data, b"abc");
        assert_eq!(conn.recv(), Err(ConnError::Closed));

        // 长度不符的数据帧、核心不会发的帧、零长度、超长、截断的帧都是 Broken
        for bad in [
            frames(&[(FrameKind::Task, b"{}"), (FrameKind::Data, b"ab")]),
            frames(&[(FrameKind::Task, b"{}"), (FrameKind::Done, b"{}")]),
            frames(&[(FrameKind::Task, b"{}")])
                .into_iter()
                .chain([0, 0, 0, 0, 0x04])
                .collect(),
            frames(&[(FrameKind::Task, b"{}")])
                .into_iter()
                .chain([0xFF, 0xFF, 0xFF, 0xFF, 0x04])
                .collect(),
            frames(&[(FrameKind::Task, b"{}")])
                .into_iter()
                .chain([3, 0, 0, 0, 0x04, b'a'])
                .collect(),
        ] {
            let mut out = Vec::new();
            let mut conn = Conn::new(Cursor::new(bad), &mut out, Role::Task);
            conn.send(Outgoing::Hello, FrameKind::Hello, b"{}")
                .expect("hello");
            conn.recv().expect("task");
            assert_eq!(conn.read_input(0, 3), Err(ConnError::Broken));
        }
    }

    #[test]
    fn sbx_006_send_refuses_empty_oversize_and_illegal_frames_without_writing() {
        let mut out = Vec::new();
        {
            let mut conn = Conn::new(Cursor::new(Vec::new()), &mut out, Role::Task);
            // hello 之前不能发 done
            assert_eq!(
                conn.send(
                    Outgoing::Done {
                        status: DoneStatus::Failed
                    },
                    FrameKind::Done,
                    b"{}"
                ),
                Err(ConnError::Broken)
            );
            assert_eq!(
                conn.send(Outgoing::Hello, FrameKind::Hello, b""),
                Err(ConnError::Broken)
            );
            conn.set_max_frame(4);
            assert_eq!(
                conn.send(Outgoing::Hello, FrameKind::Hello, b"12345"),
                Err(ConnError::Broken)
            );
            assert_eq!(conn.state(), crate::protocol::State::Starting);
            assert_eq!(conn.sent(), 0);
        }
        assert!(out.is_empty());
    }

    // REQ: PRS-009（ocr-plan 发出后收 ocr-cache 并严格解析；带未知字段或回的不是 ocr-cache 都断开，ADR-0038 D86）
    #[test]
    fn prs_009_ocr_plan_sends_the_plan_and_reads_the_cache_reply() {
        use clairmap_contracts::worker::OcrPlanItem;
        let plan = OcrPlan {
            items: vec![OcrPlanItem {
                key: "a".repeat(64),
                pixels: 100,
            }],
        };
        let reply = br#"{"per_item_ms":30000,"max_budget_ms":31000,"hits":[{"item":0,"lines":[{"text":"x","confidence":0.9,"x":0,"y":0,"width":3,"height":2}]}]}"#;
        let input = frames(&[(FrameKind::Task, b"{}"), (FrameKind::OcrCache, reply)]);
        let mut out = Vec::new();
        {
            let mut conn = Conn::new(Cursor::new(input), &mut out, Role::Task);
            conn.send(Outgoing::Hello, FrameKind::Hello, b"{}")
                .expect("hello");
            conn.recv().expect("task");
            let back = conn.ocr_plan(&plan).expect("答复");
            assert_eq!((back.per_item_ms, back.max_budget_ms), (30_000, 31_000));
            assert_eq!(back.hits.len(), 1);
            assert_eq!(back.hits[0].lines[0].text, "x");
            // 每个任务只能发一次
            assert_eq!(conn.ocr_plan(&plan).err(), Some(ConnError::Broken));
        }
        let sent = split(&out);
        assert_eq!(sent[1].0, FrameKind::OcrPlan);
        let back: OcrPlan = serde_json::from_slice(&sent[1].1).expect("JSON");
        assert_eq!(back, plan);

        for bad in [
            frames(&[
                (FrameKind::Task, b"{}"),
                (
                    FrameKind::OcrCache,
                    br#"{"per_item_ms":1,"max_budget_ms":1,"x":1}"#,
                ),
            ]),
            frames(&[(FrameKind::Task, b"{}"), (FrameKind::Data, b"abc")]),
        ] {
            let mut out = Vec::new();
            let mut conn = Conn::new(Cursor::new(bad), &mut out, Role::Task);
            conn.send(Outgoing::Hello, FrameKind::Hello, b"{}")
                .expect("hello");
            conn.recv().expect("task");
            assert_eq!(conn.ocr_plan(&plan).err(), Some(ConnError::Broken));
        }
    }
}
