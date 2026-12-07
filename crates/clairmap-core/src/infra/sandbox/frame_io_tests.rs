//! 帧层的测试：长度 0、恰为上限、上限加 1、未知帧类型、帧头被截断、载荷被截断、连续粘包、逐字节到达，
//! 以及对任意字节流不 panic、不超限分配（ARC-011 的切片 3 部分）。

use std::io::{self, Cursor, Read};

use clairmap_contracts::worker::{FrameHeader, FrameKind, MAX_FRAME_BYTES, ReadRequest};

use super::*;

fn frame(kind: FrameKind, payload: &[u8]) -> Vec<u8> {
    let len = u32::try_from(payload.len()).expect("测试帧不超过 4 GiB");
    let mut out = FrameHeader { kind, len }.encode().to_vec();
    out.extend_from_slice(payload);
    out
}

fn raw_header(len: u32, kind: u8) -> Vec<u8> {
    let mut out = len.to_le_bytes().to_vec();
    out.push(kind);
    out
}

/// 每次 `read` 至多给一个字节的读者：模拟管道里逐字节到达。
struct OneByte<R>(R);

impl<R: Read> Read for OneByte<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        self.0.read(&mut buf[..1])
    }
}

/// 先返回一次 `Interrupted`、再返回指定错误的读者。
struct Failing {
    interrupted_once: bool,
    kind: io::ErrorKind,
}

impl Read for Failing {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        if !self.interrupted_once {
            self.interrupted_once = true;
            return Err(io::ErrorKind::Interrupted.into());
        }
        Err(self.kind.into())
    }
}

#[test]
fn sbx_006_zero_length_frame_is_rejected_without_reading_payload() {
    let mut reader = FrameReader::new(Cursor::new(raw_header(0, 0x03)));
    assert_eq!(
        reader.read_header(MAX_FRAME_BYTES),
        Err(ReadError::ZeroLength)
    );
    assert!(ReadError::ZeroLength.is_bad_header());
    assert_eq!(reader.largest_alloc(), 0);
}

#[test]
fn sbx_006_frame_exactly_at_the_limit_is_accepted_and_one_more_byte_is_not() {
    // 调用方给的上限（如 task.limits.max_frame）。
    let limit = 4096;
    let payload = vec![0x5A; limit as usize];
    let mut reader = FrameReader::new(Cursor::new(frame(FrameKind::Data, &payload)));
    let mut buf = Vec::new();
    assert_eq!(reader.read_frame(limit, &mut buf), Ok(FrameKind::Data));
    assert_eq!(buf, payload);
    assert_eq!(reader.read_header(limit), Err(ReadError::Closed));

    let over = vec![0x5A; limit as usize + 1];
    let mut reader = FrameReader::new(Cursor::new(frame(FrameKind::Data, &over)));
    assert_eq!(reader.read_header(limit), Err(ReadError::TooLong));
    assert_eq!(reader.largest_alloc(), 0, "超限的帧不得分配");
}

#[test]
fn sbx_006_eight_mib_is_the_hard_ceiling_even_if_the_caller_asks_for_more() {
    let mut reader = FrameReader::new(Cursor::new(raw_header(MAX_FRAME_BYTES, 0x04)));
    let header = reader.read_header(u32::MAX).expect("恰为 8 MiB 的帧头合格");
    assert_eq!(header.len, MAX_FRAME_BYTES);
    // 载荷没有到：截断。
    let mut buf = Vec::new();
    assert_eq!(reader.read_payload(&mut buf), Err(ReadError::Truncated));

    let mut reader = FrameReader::new(Cursor::new(raw_header(MAX_FRAME_BYTES + 1, 0x04)));
    assert_eq!(reader.read_header(u32::MAX), Err(ReadError::TooLong));
}

#[test]
fn sbx_006_four_gib_length_header_allocates_nothing() {
    // REQ: SBX-005
    let mut stream = raw_header(u32::MAX, 0x07);
    stream.extend_from_slice(b"{}");
    let mut reader = FrameReader::new(Cursor::new(stream));
    assert_eq!(reader.read_header(MAX_FRAME_BYTES), Err(ReadError::TooLong));
    assert_eq!(reader.largest_alloc(), 0);
}

#[test]
fn sbx_006_unknown_frame_kinds_are_rejected_and_the_byte_is_not_kept() {
    for kind in [0x00, 0x0E, 0x7F, 0xAB, 0xFF] {
        let mut stream = raw_header(1, kind);
        stream.push(b'x');
        let mut reader = FrameReader::new(Cursor::new(stream));
        let error = reader.read_header(MAX_FRAME_BYTES).unwrap_err();
        assert_eq!(error, ReadError::UnknownKind);
        // REQ: LOG-004 —— 错误信息与 Debug 都不含类型字节。
        let shown = format!("{error} {error:?}");
        assert!(!shown.contains(&kind.to_string()), "{shown}");
        assert!(!shown.contains(&format!("{kind:X}")), "{shown}");
    }
}

#[test]
fn sbx_006_truncated_header_and_truncated_payload_are_distinguished_from_clean_close() {
    // 空流：在帧边界上结束。
    let mut reader = FrameReader::new(Cursor::new(Vec::new()));
    assert_eq!(reader.read_header(MAX_FRAME_BYTES), Err(ReadError::Closed));
    // 帧头只到 1–4 字节。
    for cut in 1..FrameHeader::LEN {
        let full = frame(FrameKind::Done, b"{}");
        let mut reader = FrameReader::new(Cursor::new(full[..cut].to_vec()));
        assert_eq!(
            reader.read_header(MAX_FRAME_BYTES),
            Err(ReadError::Truncated),
            "cut={cut}"
        );
    }
    // 载荷少一个字节。
    let full = frame(FrameKind::Done, b"{\"status\":\"ok\"}");
    let mut reader = FrameReader::new(Cursor::new(full[..full.len() - 1].to_vec()));
    let mut buf = Vec::new();
    assert_eq!(
        reader.read_frame(MAX_FRAME_BYTES, &mut buf),
        Err(ReadError::Truncated)
    );
    // 按块读载荷时同样。
    let mut reader = FrameReader::new(Cursor::new(full[..full.len() - 1].to_vec()));
    reader.read_header(MAX_FRAME_BYTES).expect("帧头完整");
    let mut chunk = [0u8; 64];
    let first = reader.read_payload_chunk(&mut chunk).expect("先读到一部分");
    assert!(first > 0);
    assert_eq!(
        reader.read_payload_chunk(&mut chunk),
        Err(ReadError::Truncated)
    );
}

#[test]
fn sbx_006_back_to_back_frames_are_split_exactly() {
    let mut stream = Vec::new();
    let payloads: Vec<Vec<u8>> = (1..=20u8).map(|n| vec![n; usize::from(n) * 3]).collect();
    for (index, payload) in payloads.iter().enumerate() {
        let kind = if index % 2 == 0 {
            FrameKind::Data
        } else {
            FrameKind::Read
        };
        stream.extend(frame(kind, payload));
    }
    for reader_kind in 0..2 {
        let cursor = Cursor::new(stream.clone());
        let mut buf = Vec::new();
        let mut seen = Vec::new();
        if reader_kind == 0 {
            let mut reader = FrameReader::new(cursor);
            while let Ok(kind) = reader.read_frame(MAX_FRAME_BYTES, &mut buf) {
                seen.push((kind, buf.clone()));
            }
            assert!(reader.at_end().expect("读完"));
        } else {
            let mut reader = FrameReader::new(OneByte(cursor));
            while let Ok(kind) = reader.read_frame(MAX_FRAME_BYTES, &mut buf) {
                seen.push((kind, buf.clone()));
            }
            assert!(reader.at_end().expect("读完"));
        }
        assert_eq!(seen.len(), payloads.len());
        for (index, (kind, payload)) in seen.iter().enumerate() {
            let expected = if index % 2 == 0 {
                FrameKind::Data
            } else {
                FrameKind::Read
            };
            assert_eq!(*kind, expected);
            assert_eq!(payload, &payloads[index]);
        }
    }
}

#[test]
fn sbx_006_byte_by_byte_arrival_and_chunked_payload_reads() {
    let payload: Vec<u8> = (0..10_000u32).map(|n| (n % 251) as u8).collect();
    let mut stream = frame(FrameKind::Data, &payload);
    stream.extend(frame(FrameKind::Done, b"{}"));
    let mut reader = FrameReader::new(OneByte(Cursor::new(stream)));
    let header = reader.read_header(MAX_FRAME_BYTES).expect("帧头");
    assert_eq!(header.kind, FrameKind::Data);
    let mut collected = Vec::new();
    let mut chunk = [0u8; 7];
    loop {
        let n = reader.read_payload_chunk(&mut chunk).expect("逐字节读载荷");
        if n == 0 {
            break;
        }
        collected.extend_from_slice(&chunk[..n]);
    }
    assert_eq!(collected, payload);
    assert_eq!(reader.largest_alloc(), 0, "按块读不分配");
    let mut buf = Vec::new();
    assert_eq!(
        reader.read_frame(MAX_FRAME_BYTES, &mut buf),
        Ok(FrameKind::Done)
    );
    assert!(reader.at_end().expect("结束"));
}

#[test]
fn sbx_006_unread_payload_is_skipped_before_the_next_header() {
    let mut stream = frame(FrameKind::Data, &[1; 9000]);
    stream.extend(frame(FrameKind::Done, b"{}"));
    let mut reader = FrameReader::new(Cursor::new(stream));
    reader.read_header(MAX_FRAME_BYTES).expect("第一帧");
    assert_eq!(reader.payload_remaining(), 9000);
    let header = reader
        .read_header(MAX_FRAME_BYTES)
        .expect("跳过载荷后读到第二帧");
    assert_eq!(header.kind, FrameKind::Done);
    assert_eq!(reader.largest_alloc(), 0);
}

#[test]
fn sbx_006_io_errors_keep_only_the_kind_and_interrupted_is_retried() {
    let mut reader = FrameReader::new(Failing {
        interrupted_once: false,
        kind: io::ErrorKind::BrokenPipe,
    });
    assert_eq!(
        reader.read_header(MAX_FRAME_BYTES),
        Err(ReadError::Io(io::ErrorKind::BrokenPipe))
    );
}

#[test]
fn sbx_006_at_end_reports_trailing_bytes() {
    let mut reader = FrameReader::new(Cursor::new(vec![0u8]));
    assert_eq!(reader.at_end(), Ok(false));
    let mut reader = FrameReader::new(Cursor::new(Vec::new()));
    assert_eq!(reader.at_end(), Ok(true));
}

#[test]
fn sbx_006_writer_frames_control_and_data_and_refuses_empty_or_oversize() {
    let mut out = Vec::new();
    {
        let mut writer = FrameWriter::new(&mut out);
        writer
            .write_control(FrameKind::Read, &ReadRequest { offset: 7, len: 3 })
            .expect("控制帧");
        writer.write_frame(FrameKind::Data, b"abc").expect("数据帧");
        assert_eq!(
            writer.write_frame(FrameKind::Data, b""),
            Err(WriteError::Empty)
        );
        let huge = vec![0u8; MAX_FRAME_BYTES as usize + 1];
        assert_eq!(
            writer.write_frame(FrameKind::Data, &huge),
            Err(WriteError::TooLong)
        );
    }
    let mut reader = FrameReader::new(Cursor::new(out));
    let mut buf = Vec::new();
    assert_eq!(
        reader.read_frame(MAX_FRAME_BYTES, &mut buf),
        Ok(FrameKind::Read)
    );
    let request: ReadRequest = serde_json::from_slice(&buf).expect("JSON");
    assert_eq!(request, ReadRequest { offset: 7, len: 3 });
    assert_eq!(
        reader.read_frame(MAX_FRAME_BYTES, &mut buf),
        Ok(FrameKind::Data)
    );
    assert_eq!(buf, b"abc");
    assert!(reader.at_end().expect("没有多余的帧"));
}

#[test]
fn sbx_006_writer_reports_pipe_errors_by_kind() {
    struct Closed;
    impl io::Write for Closed {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut writer = FrameWriter::new(Closed);
    assert_eq!(
        writer.write_frame(FrameKind::Data, b"x"),
        Err(WriteError::Io(io::ErrorKind::BrokenPipe))
    );
}

/// 确定性的伪随机数（xorshift64*），不新增依赖。
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }

    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next() % n }
    }

    fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.next() as u8).collect()
    }
}

#[test]
fn arc_011_frame_reader_never_panics_or_over_allocates_on_arbitrary_bytes() {
    let mut rng = Rng::new(0x5EED_F00D);
    for round in 0..3000 {
        let len = rng.below(64) as usize;
        let mut stream = rng.bytes(len);
        // 一半的轮次在前面放一个看起来合格的帧头，让载荷路径也被走到。
        if round % 2 == 0 {
            let payload_len = rng.below(48) as u32;
            let kind = (rng.below(13)) as u8;
            let mut head = raw_header(payload_len, kind);
            head.extend(stream);
            stream = head;
        }
        let limit = 1 + rng.below(32) as u32;
        let mut reader = FrameReader::new(OneByte(Cursor::new(stream)));
        let mut buf = Vec::new();
        for _ in 0..64 {
            match reader.read_frame(limit, &mut buf) {
                Ok(_) => assert!(buf.len() as u32 <= limit && !buf.is_empty()),
                Err(_) => break,
            }
        }
        assert!(reader.largest_alloc() <= limit as usize);
    }
}
