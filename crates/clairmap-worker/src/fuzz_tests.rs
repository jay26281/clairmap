//! 只编进测试二进制的内存 harness；既不改变生产入口，也不作为真实沙箱的替代品。

use std::cell::RefCell;
use std::io::{self, BufRead, Cursor, Read, Write};

use clairmap_contracts::worker::{Done, FrameHeader, FrameKind, ReadRequest, WorkerKind};

use crate::frame::Conn;
use crate::protocol::Role;
use crate::session::{recv_task, send_hello, tests};

const MAX_SAMPLE: usize = 8 * 1024;
const HINTS: &[&str] = &[
    "txt", "json", "xml", "yaml", "toml", "ini", "csv", "html", "env", "rdp", "reg", "drawio",
    "pem", "zip", "rar", "7z", "tar", "gz", "eml", "docx", "xlsx", "pdf", "png",
];

// 不预猜解析器读哪个偏移：假核心按请求即时从内存答复，支持随机读、回读和子文件出帧。
struct Loopback<'a> {
    sample: &'a [u8],
    incoming: Cursor<Vec<u8>>,
    outgoing: Vec<u8>,
    done: bool,
    remaining_reads: u32,
}

struct Input<'a, 'b>(&'a RefCell<Loopback<'b>>);
struct Output<'a, 'b>(&'a RefCell<Loopback<'b>>);

impl Read for Input<'_, '_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.borrow_mut().incoming.read(buf)
    }
}

impl Write for Output<'_, '_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.borrow_mut().outgoing.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        let mut state = self.0.borrow_mut();
        let bytes = std::mem::take(&mut state.outgoing);
        let header =
            FrameHeader::decode(bytes[..FrameHeader::LEN].try_into().expect("帧头"), 1 << 20)
                .expect("帧头无效");
        let payload = &bytes[FrameHeader::LEN..];
        assert!(header.len as usize == payload.len());
        match header.kind {
            FrameKind::Read => {
                assert!(state.remaining_reads != 0, "读次数超出测试预算");
                state.remaining_reads -= 1;
                let Ok(request) = serde_json::from_slice::<ReadRequest>(payload) else {
                    panic!("取数帧无效");
                };
                let start = usize::try_from(request.offset).expect("偏移超限");
                let end = start.checked_add(request.len as usize).expect("长度超限");
                assert!(state.incoming.fill_buf()?.is_empty() && start < end);
                let data = state.sample.get(start..end).expect("取数越界");
                state.incoming = Cursor::new(tests::encode(FrameKind::Data, data));
            }
            FrameKind::Done => {
                assert!(
                    serde_json::from_slice::<Done>(payload).is_ok(),
                    "结论帧无效"
                );
                state.done = true;
            }
            _ => {}
        }
        Ok(())
    }
}

fn parser_case(input: &[u8]) {
    let Some((&kind, rest)) = input.split_first() else {
        return;
    };
    let Some((&hint, bytes)) = rest.split_first() else {
        return;
    };
    let mut task = tests::task_for(bytes);
    task.format_hint = HINTS.get(usize::from(hint)).map(ToString::to_string);
    task.limits.max_frame = 1 << 20;
    task.limits.max_blocks = 128;
    task.limits.max_child_refs = 8;
    task.limits.max_children = 8;
    task.limits.max_child_bytes = 64 << 10;
    task.limits.read_quota = 256 << 10;
    task.limits.max_output = 128 << 10;
    task.limits.output_stop = 96 << 10;
    let encoded = serde_json::to_vec(&task).expect("编码测试任务");
    let state = RefCell::new(Loopback {
        sample: bytes,
        incoming: Cursor::new(tests::encode(FrameKind::Task, &encoded)),
        outgoing: Vec::new(),
        done: false,
        remaining_reads: 128,
    });
    let mut conn = Conn::new(Input(&state), Output(&state), Role::Task);
    let kind = [
        WorkerKind::Text,
        WorkerKind::Container,
        WorkerKind::Pdf,
        WorkerKind::Image,
    ][usize::from(kind) % 4]
        .clone();
    let mut hello = tests::hello();
    hello.worker_kind = kind.clone();
    let result = match kind {
        WorkerKind::Text => crate::kinds::text::run_session(&mut conn, &hello, true),
        WorkerKind::Container => crate::kinds::container::run_session(&mut conn, &hello),
        WorkerKind::Pdf => crate::kinds::pdf::run_session(&mut conn, &hello),
        WorkerKind::Image => crate::kinds::image::run_session(&mut conn, &hello),
        _ => unreachable!("仅有四种测试入口"),
    };
    assert!(result.is_ok() && state.borrow().done, "解析会话没有结论");
}

fn protocol_case(bytes: &[u8]) {
    let mut conn = Conn::new(Cursor::new(bytes), io::sink(), Role::Task);
    send_hello(&mut conn, &tests::hello()).expect("启动会话");
    // 入站帧、反序列化与限额交叉校验；坏输入允许返回错误，不允许 panic 或卡住。
    if let Ok(task) = recv_task(&mut conn)
        && task.input_len != 0
        && let Some(len) = u32::try_from(task.input_len)
            .ok()
            .filter(|len| *len <= 8192)
    {
        let _ = conn.read_input(0, len);
    }
}

fn fuzz(default: &[u8], run: fn(&[u8])) {
    let mut bytes = Vec::new();
    if std::env::var_os("CLAIRMAP_TEST_FUZZ_STDIN").is_some() {
        // 不让 libtest 或编解码器的 panic 诊断打印任意输入文字。
        std::panic::set_hook(Box::new(|_| {}));
        assert!(
            clairmap_platform::harden::harden_process().all_ok(),
            "测试进程未能禁用转储"
        );
        io::stdin()
            .take((MAX_SAMPLE + 1) as u64)
            .read_to_end(&mut bytes)
            .expect("读取测试输入");
    } else {
        bytes.extend_from_slice(default);
    }
    assert!(bytes.len() <= MAX_SAMPLE);
    run(&bytes);
}

#[test]
fn arc_011_parser_fuzz() {
    fuzz(b"\x00\x01{\"key\":\"synthetic\"}", parser_case);
}

#[test]
fn arc_011_protocol_fuzz() {
    fuzz(b"\x02\x00\x00\x00\x02{}", protocol_case);
}
