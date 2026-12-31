//! `hello` 之后的会话（规范第 8 节）：收 `task` 或 `probe`，取数、产出 IR、发 `done`；自检种类答 `probe-result`。
//!
//! - 核心是可信的一方，但它发来的帧照样按契约严格解析（拒绝未知字段）并检查取值；不合格就结束会话，
//!   以 [`EXIT_SESSION_BROKEN`] 退出（`hello` 之后的非保留退出码，核心按异常退出处理）；
//! - 核心在帧边界上关闭标准输入（运行结束、收回预启动的 worker）：正常退出；
//! - 本进程不向标准错误写任何东西。

use std::io::{BufWriter, Read, StdinLock, StdoutLock, Write};
use std::path::Path;

use clairmap_contracts::ir::{IR_VERSION, ParserInfo};
use clairmap_contracts::worker::{
    Done, DoneStatus, FORMAT_HINT_MAX_LEN, FrameKind, Hello, IrHead, IrHeadFormat, MAX_FRAME_BYTES,
    MAX_READ_BYTES, PROBE_MAX_ROOTS, PROBE_ROOT_MAX_UTF16, Probe, ProbeResult, RootAccess, Task,
    TaskKind,
};
use clairmap_platform::sandbox::confine;

use crate::emit::{IrEmitter, Summary};
use crate::frame::{Conn, ConnError};
use crate::input::{InputDigest, Next, ReadPlan};
use crate::protocol::{Outgoing, Role};
use crate::text::TextChunker;

/// `hello` 之后会话无法继续时的退出码：不是保留码，核心按“其余一律按异常退出处理”（规范第 8.9 节）。
/// 不用 2、3（Windows C 运行库 abort）与 101（Rust panic）。
pub(crate) const EXIT_SESSION_BROKEN: i32 = 1;

/// 占位解析器的标识（切片 3；核心的解析器登记里为测试种类登记同一个标识，版本取随包版本）。
pub(crate) const PLACEHOLDER_PARSER_ID: &str = "clairmap.placeholder.text";

/// 占位解析器报告的格式。
pub(crate) const PLACEHOLDER_FORMAT: &str = "text";

/// 标准输入输出上的会话。
pub(crate) type StdConn = Conn<StdinLock<'static>, BufWriter<StdoutLock<'static>>>;

/// 打开标准输入输出上的会话。标准输出包一层缓冲，每帧写完冲刷一次。
pub(crate) fn open(role: Role) -> StdConn {
    Conn::new(
        std::io::stdin().lock(),
        BufWriter::with_capacity(64 * 1024, std::io::stdout().lock()),
        role,
    )
}

/// 会话的结果 → 进程退出码。
pub(crate) fn exit_code(result: Result<(), ConnError>) -> i32 {
    match result {
        Ok(()) | Err(ConnError::Closed) => 0,
        Err(ConnError::Broken) => EXIT_SESSION_BROKEN,
    }
}

pub(crate) fn send_hello<R: Read, W: Write>(
    conn: &mut Conn<R, W>,
    hello: &Hello,
) -> Result<(), ConnError> {
    conn.send_json(Outgoing::Hello, FrameKind::Hello, hello)
}

pub(crate) fn send_done<R: Read, W: Write>(
    conn: &mut Conn<R, W>,
    done: &Done,
) -> Result<(), ConnError> {
    conn.send_json(
        Outgoing::Done {
            status: done.status,
        },
        FrameKind::Done,
        done,
    )
}

fn is_lower_hex_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// 检查 `task` 的取值（契约 Schema 的约束，加上限额之间的关系）。任务种类要与随任务的可选字段对得上：
/// 解析任务不带 YARA 规则源码；分类任务（只发给 `yara` 种类，ADR-0039 D92）带合规的源码清单，不带 OCR 设置与候选口令。
pub(crate) fn task_is_valid(task: &Task) -> bool {
    let limits = &task.limits;
    let hint_ok = task.format_hint.as_deref().is_none_or(|hint| {
        (1..=FORMAT_HINT_MAX_LEN).contains(&hint.len())
            && hint
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
    });
    let common = (1..=64).contains(&task.task_id.len())
        && is_lower_hex_sha256(&task.input_sha256)
        && hint_ok
        && task.read_block >= 1
        && (1..=MAX_FRAME_BYTES).contains(&limits.max_frame)
        && (1..=MAX_READ_BYTES).contains(&limits.max_read)
        && limits.output_stop <= limits.max_output;
    match task.task_kind {
        TaskKind::Parse => {
            common
                // 候选口令：至多 32 个、每个 1–256 字节（契约的 Schema；核心另按字节检查过）
                && task
                    .passwords
                    .as_deref()
                    .is_none_or(clairmap_contracts::worker::passwords_are_valid)
                && task.yara.is_none()
        }
        TaskKind::Classify => {
            common
                && task.passwords.is_none()
                && task.ocr.is_none()
                // 规则源码清单的形状与大小（契约的 `yara_task_is_valid`；核心组装时检查过，这里再查一次）
                && task
                    .yara
                    .as_ref()
                    .is_some_and(clairmap_contracts::worker::yara_task_is_valid)
        }
    }
}

/// 收 `task`（解析的种类）：只接 `parse` 任务。
pub(crate) fn recv_task<R: Read, W: Write>(conn: &mut Conn<R, W>) -> Result<Task, ConnError> {
    recv_task_of(conn, TaskKind::Parse)
}

/// 收 `task`：只接 `task` 帧，按契约严格解析并检查取值，再按它收紧单帧上限。本种类只接 `accepted` 这一种任务
/// （解析种类只接 `parse`，`yara` 种类只接 `classify`）：别的种类按“不支持的任务”结束会话。
pub(crate) fn recv_task_of<R: Read, W: Write>(
    conn: &mut Conn<R, W>,
    accepted: TaskKind,
) -> Result<Task, ConnError> {
    let (kind, payload) = conn.recv()?;
    if kind != FrameKind::Task {
        return Err(ConnError::Broken);
    }
    let task: Task = serde_json::from_slice(&payload).map_err(|_| ConnError::Broken)?;
    if task.task_kind != accepted || !task_is_valid(&task) {
        return Err(ConnError::Broken);
    }
    conn.set_max_frame(task.limits.max_frame);
    Ok(task)
}

/// 收 `probe`：只接 `probe` 帧，按契约严格解析；项数必须在 1–256（否则答不出等长的结果）。
pub(crate) fn recv_probe<R: Read, W: Write>(conn: &mut Conn<R, W>) -> Result<Probe, ConnError> {
    let (kind, payload) = conn.recv()?;
    if kind != FrameKind::Probe {
        return Err(ConnError::Broken);
    }
    let probe: Probe = serde_json::from_slice(&payload).map_err(|_| ConnError::Broken)?;
    if !(1..=PROBE_MAX_ROOTS).contains(&probe.roots.len()) {
        return Err(ConnError::Broken);
    }
    Ok(probe)
}

fn root_access(access: confine::RootAccess) -> RootAccess {
    match access {
        confine::RootAccess::Opened => RootAccess::Opened,
        confine::RootAccess::Denied => RootAccess::Denied,
        confine::RootAccess::Absent => RootAccess::Absent,
        confine::RootAccess::Error => RootAccess::Error,
    }
}

/// 卷自检（规范第 3.8 节第 3、4 步）：对每个根目录以列目录权限打开再关闭（平台层 `probe_roots`），只回枚举，
/// 不回传路径。空路径或超过 32,767 个 UTF-16 单元的项不去打开，记 `error`；平台层给的结果项数不符时全部记 `error`。
pub(crate) fn probe_results(probe: &Probe) -> Vec<RootAccess> {
    let mut results = vec![RootAccess::Error; probe.roots.len()];
    let valid: Vec<usize> = probe
        .roots
        .iter()
        .enumerate()
        .filter(|(_, root)| {
            !root.is_empty()
                && !root.contains('\0')
                && root.encode_utf16().count() <= PROBE_ROOT_MAX_UTF16
        })
        .map(|(index, _)| index)
        .collect();
    let paths: Vec<&Path> = valid
        .iter()
        .map(|&index| Path::new(probe.roots[index].as_str()))
        .collect();
    let got = confine::probe_roots(&paths);
    if got.len() == valid.len() {
        for (index, access) in valid.into_iter().zip(got) {
            results[index] = root_access(access);
        }
    }
    results
}

/// 答 `probe`。
pub(crate) fn answer_probe<R: Read, W: Write>(
    conn: &mut Conn<R, W>,
    results: Vec<RootAccess>,
) -> Result<(), ConnError> {
    conn.send_json(
        Outgoing::ProbeResult,
        FrameKind::ProbeResult,
        &ProbeResult { results },
    )
}

/// `selfcheck` 种类的整个会话：`hello` 之后收一个 `probe`、答一个 `probe-result`，然后结束。
pub(crate) fn run_selfcheck<R: Read, W: Write>(
    conn: &mut Conn<R, W>,
    hello: &Hello,
) -> Result<(), ConnError> {
    send_hello(conn, hello)?;
    let probe = recv_probe(conn)?;
    answer_probe(conn, probe_results(&probe))
}

/// 占位解析器的 `ir-head`：身份字段照抄 `task`（核心以自己的记录为准，规范第 11.3 节）。
pub(crate) fn placeholder_head(task: &Task) -> IrHead {
    IrHead {
        ir_version: IR_VERSION,
        sha256: task.input_sha256.clone(),
        size: task.input_len,
        format: IrHeadFormat {
            detected: PLACEHOLDER_FORMAT.into(),
            extension_mismatch: false,
            encoding: None,
            markdown_tables: None,
        },
        parser: ParserInfo {
            id: PLACEHOLDER_PARSER_ID.into(),
            version: crate::startup::WORKER_VERSION.into(),
        },
    }
}

/// 由内容层的汇总构造 `done`。
pub(crate) fn done_from(status: DoneStatus, summary: Summary) -> Done {
    Done {
        status,
        redirect_to: None,
        quality: summary.quality,
        stats: summary.stats,
        warnings: summary.warnings,
        password_index: None,
    }
}

/// 占位解析器（切片 3；`TaskKind::Parse`）：发 `ir-head`，按块取输入、按纯文本切块、经内容层限额发出，
/// 返回要发的 `done`（由调用方发，谎报统计的测试种类要先改它）。
///
/// - 内容层到了停止线或块数上限：不再取数，没读的输入计为略去字节，`done` 带 `truncated`；
/// - 取数配额不够：同上；
/// - 读完全部输入而 SHA-256 与 `task.input_sha256` 不符：`done.status = failed`（核心丢弃已收到的 IR）。
pub(crate) fn parse_text<R: Read, W: Write>(
    conn: &mut Conn<R, W>,
    task: &Task,
) -> Result<Done, ConnError> {
    conn.send_json(Outgoing::IrHead, FrameKind::IrHead, &placeholder_head(task))?;
    let mut emitter = IrEmitter::new(&task.limits);
    let mut chunker = TextChunker::new(task.limits.max_block_text);
    let mut plan = ReadPlan::new(task);
    let mut digest = InputDigest::default();
    let mut read: u64 = 0;
    let unread = loop {
        match plan.next() {
            Next::Read { offset, len } => {
                let bytes = conn.read_input(offset, len)?;
                read += u64::from(len);
                digest.update(&bytes);
                // 停下之后送来的块只计入略去量（emitter 不再发帧）
                for block in chunker.feed(&bytes) {
                    emitter.push(conn, block)?;
                }
                if emitter.stopped() {
                    break task.input_len.saturating_sub(read);
                }
            }
            Next::QuotaExhausted { unread } => break unread,
            Next::End => break 0,
        }
    };
    // 全部输入都读到了才能做 SHA-256 自查
    let complete = unread == 0;
    // 已读到的文本先发完（配额用尽时也一样），再把没读的字节计为略去
    for block in chunker.finish() {
        emitter.push(conn, block)?;
    }
    emitter.note_unread(unread);
    let summary = emitter.finish(conn)?;
    let status = if complete && !digest.matches(&task.input_sha256) {
        DoneStatus::Failed
    } else {
        DoneStatus::Ok
    };
    Ok(done_from(status, summary))
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::Cursor;

    use clairmap_contracts::worker::{
        IrBlocks, NetCheck, ReadRequest, WORKER_PROTOCOL_VERSION, WorkerKind, YaraSource, YaraTask,
    };

    use super::*;
    use crate::emit::tests::{decode_blocks, limits};
    use crate::input::sha256_hex;

    pub(crate) fn task_for(input: &[u8]) -> Task {
        Task {
            ocr: None,
            task_id: "01900000-0000-7000-8000-000000000000".into(),
            task_kind: TaskKind::Parse,
            input_len: input.len() as u64,
            input_sha256: sha256_hex(input),
            format_hint: Some("txt".into()),
            read_block: 65_536,
            limits: limits(),
            passwords: None,
            yara: None,
        }
    }

    pub(crate) fn hello() -> Hello {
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

    pub(crate) fn encode(kind: FrameKind, payload: &[u8]) -> Vec<u8> {
        let len = u32::try_from(payload.len()).expect("长度");
        let mut out = clairmap_contracts::worker::FrameHeader { kind, len }
            .encode()
            .to_vec();
        out.extend_from_slice(payload);
        out
    }

    pub(crate) fn split(mut bytes: &[u8]) -> Vec<(FrameKind, Vec<u8>)> {
        let mut out = Vec::new();
        while !bytes.is_empty() {
            let raw: [u8; 5] = bytes[..5].try_into().expect("帧头");
            let header = clairmap_contracts::worker::FrameHeader::decode(raw, MAX_FRAME_BYTES)
                .expect("帧头");
            let len = header.len as usize;
            out.push((header.kind, bytes[5..5 + len].to_vec()));
            bytes = &bytes[5 + len..];
        }
        out
    }

    /// 预先算好核心会答的数据帧（按与 worker 相同的取数计划），跑一遍占位解析器，返回 worker 发出的全部帧。
    pub(crate) fn run_parse(input: &[u8], task: &Task) -> Vec<(FrameKind, Vec<u8>)> {
        let mut core = encode(FrameKind::Task, &serde_json::to_vec(task).expect("task"));
        let mut plan = ReadPlan::new(task);
        while let Next::Read { offset, len } = plan.next() {
            let start = offset as usize;
            core.extend(encode(FrameKind::Data, &input[start..start + len as usize]));
        }
        let mut out = Vec::new();
        {
            let mut conn = Conn::new(Cursor::new(core), &mut out, Role::Task);
            send_hello(&mut conn, &hello()).expect("hello");
            let task = recv_task(&mut conn).expect("task");
            let done = parse_text(&mut conn, &task).expect("parse");
            send_done(&mut conn, &done).expect("done");
        }
        split(&out)
    }

    /// 按契约严格解析 worker 的输出，检查帧序与核心一侧的复核项（规范第 11.2 节），返回 done 与全部块。
    pub(crate) fn check_output(
        frames: &[(FrameKind, Vec<u8>)],
        task: &Task,
    ) -> (Done, Vec<clairmap_contracts::worker::WireBlock>) {
        let kinds: Vec<FrameKind> = frames.iter().map(|(kind, _)| *kind).collect();
        assert_eq!(kinds[0], FrameKind::Hello);
        assert_eq!(*kinds.last().expect("done"), FrameKind::Done);
        let mut total = 0_u64;
        let mut offset = 0_u64;
        let mut head = None;
        for (kind, payload) in frames {
            assert!(payload.len() as u64 <= u64::from(task.limits.max_frame));
            total += payload.len() as u64;
            match kind {
                FrameKind::Read => {
                    let read: ReadRequest = serde_json::from_slice(payload).expect("read");
                    assert_eq!(read.offset, offset, "顺序取数");
                    assert!(read.len >= 1 && read.len <= task.limits.max_read);
                    assert!(read.offset + u64::from(read.len) <= task.input_len);
                    offset += u64::from(read.len);
                }
                FrameKind::IrHead => {
                    head = Some(serde_json::from_slice::<IrHead>(payload).expect("ir-head"));
                }
                FrameKind::IrBlocks => {
                    let _: IrBlocks = serde_json::from_slice(payload).expect("ir-blocks");
                }
                FrameKind::Hello | FrameKind::Done => {}
                other => panic!("不该出现的帧 {other:?}"),
            }
        }
        assert!(total <= task.limits.max_output);
        let head = head.expect("ir-head");
        assert_eq!(head.sha256, task.input_sha256);
        assert_eq!(head.size, task.input_len);
        assert_eq!(head.parser.id, PLACEHOLDER_PARSER_ID);
        let done: Done = serde_json::from_slice(&frames.last().expect("done").1).expect("done");
        let blocks = decode_blocks(frames);
        assert_eq!(done.stats.blocks as usize, blocks.len());
        assert!(blocks.len() as u64 <= u64::from(task.limits.max_blocks));
        for block in &blocks {
            assert!(!block.text.contains('\0'));
            assert!(block.text.len() <= task.limits.max_block_text as usize);
            assert!(block.parent.is_none());
        }
        let stats = done.stats;
        let omitted = stats.omitted_blocks > 0
            || stats.omitted_bytes > 0
            || stats.omitted_children > 0
            || stats.truncated_texts > 0;
        if omitted {
            assert!(
                done.quality
                    .contains(&clairmap_contracts::ir::QualityFlag::Truncated)
            );
        }
        (done, blocks)
    }

    fn text_of(blocks: &[clairmap_contracts::worker::WireBlock]) -> String {
        blocks.iter().map(|block| block.text.as_str()).collect()
    }

    /// 分类任务的形状（切片 8，ADR-0039 D92）：`classify` 任务必须带合规的 `task.yara`，不带 OCR 设置与候选口令；解析任务
    /// 不带 `task.yara`。解析的会话只接 `parse`，`yara` 种类的会话只接 `classify`，收到别的种类按“不支持的任务”结束。
    // REQ: EXT-003
    #[test]
    fn ext_003_classify_task_shape_and_kind_are_checked() {
        let parse = task_for(b"hello");
        assert!(task_is_valid(&parse));
        let yara = YaraTask {
            ruleset_digest: "ab".repeat(32),
            sources: vec![YaraSource {
                index: 0,
                source: "rule t { condition: true }".into(),
            }],
            compile_only: false,
        };
        let classify = Task {
            task_kind: TaskKind::Classify,
            yara: Some(yara.clone()),
            ..parse.clone()
        };
        assert!(task_is_valid(&classify));
        assert!(task_is_valid(&Task {
            yara: Some(YaraTask {
                compile_only: true,
                ..yara.clone()
            }),
            ..classify.clone()
        }));
        // 缺源码清单、清单不合规
        assert!(!task_is_valid(&Task {
            yara: None,
            ..classify.clone()
        }));
        assert!(!task_is_valid(&Task {
            yara: Some(YaraTask {
                ruleset_digest: "zz".repeat(32),
                ..yara.clone()
            }),
            ..classify.clone()
        }));
        // 分类任务不带口令与 OCR 设置
        assert!(!task_is_valid(&Task {
            passwords: Some(vec!["pw".into()]),
            ..classify.clone()
        }));
        assert!(!task_is_valid(&Task {
            ocr: Some(clairmap_contracts::worker::OcrSettings {
                enabled: true,
                threads: 1,
                budget_ms: 1000,
            }),
            ..classify.clone()
        }));
        // 解析任务不带 YARA 源码
        assert!(!task_is_valid(&Task {
            yara: Some(yara),
            ..parse.clone()
        }));

        // 会话：解析的会话拒收 classify，yara 的会话拒收 parse
        let core = |task: &Task| encode(FrameKind::Task, &serde_json::to_vec(task).expect("task"));
        for (accepted, task, ok) in [
            (TaskKind::Parse, &parse, true),
            (TaskKind::Parse, &classify, false),
            (TaskKind::Classify, &classify, true),
            (TaskKind::Classify, &parse, false),
        ] {
            let mut out = Vec::new();
            let mut conn = Conn::new(Cursor::new(core(task)), &mut out, Role::Task);
            send_hello(&mut conn, &hello()).expect("hello");
            assert_eq!(
                recv_task_of(&mut conn, accepted).is_ok(),
                ok,
                "{accepted:?}"
            );
        }
        assert_eq!(exit_code(Err(ConnError::Broken)), EXIT_SESSION_BROKEN);
    }

    #[test]
    fn sbx_006_placeholder_parser_handles_empty_input() {
        let task = task_for(b"");
        let frames = run_parse(b"", &task);
        let (done, blocks) = check_output(&frames, &task);
        assert_eq!(done.status, DoneStatus::Ok);
        assert!(blocks.is_empty());
        assert!(done.quality.is_empty());
        assert!(!frames.iter().any(|(kind, _)| *kind == FrameKind::Read));
    }

    #[test]
    fn sbx_006_placeholder_parser_handles_ascii_utf8_and_invalid_bytes() {
        let mut big = Vec::new();
        for i in 0..40_000 {
            big.extend_from_slice(format!("第 {i} 行 line ✓\n").as_bytes());
        }
        let inputs: Vec<Vec<u8>> = vec![
            b"hello\nworld\n".to_vec(),
            "多字节 UTF-8 文本\n😀\n".as_bytes().to_vec(),
            b"bad \xff\xfe bytes \xe4\xb8".to_vec(),
            b"nul\0inside\n".to_vec(),
            big,
        ];
        for input in inputs {
            for block in [1, 7, 65_536] {
                let mut task = task_for(&input);
                task.read_block = block;
                task.limits.max_read = 4096;
                let frames = run_parse(&input, &task);
                let (done, blocks) = check_output(&frames, &task);
                assert_eq!(done.status, DoneStatus::Ok);
                let expected = String::from_utf8_lossy(&input).replace('\0', "");
                assert_eq!(text_of(&blocks), expected);
                assert_eq!(done.warnings.nul_removed > 0, input.contains(&0));
            }
        }
    }

    #[test]
    fn sbx_005_placeholder_parser_splits_an_overlong_line_within_the_block_limit() {
        let input = "长".repeat(100_000).into_bytes();
        let mut task = task_for(&input);
        task.limits.max_block_text = 1000;
        let frames = run_parse(&input, &task);
        let (done, blocks) = check_output(&frames, &task);
        assert_eq!(done.status, DoneStatus::Ok);
        assert!(blocks.len() >= 300);
        assert_eq!(text_of(&blocks).len(), input.len());
        assert!(done.quality.is_empty());
    }

    #[test]
    fn sbx_005_placeholder_parser_truncates_at_the_output_stop_line() {
        let input: Vec<u8> = (0..200_000)
            .flat_map(|i| format!("{i}\n").into_bytes())
            .collect();
        let mut task = task_for(&input);
        task.limits.max_output = 64 * 1024;
        task.limits.output_stop = task.limits.max_output / 10 * 9;
        task.limits.max_read = 4096;
        task.read_block = 4096;
        let frames = run_parse(&input, &task);
        let (done, _) = check_output(&frames, &task);
        assert_eq!(done.status, DoneStatus::Ok);
        assert!(
            done.quality
                .contains(&clairmap_contracts::ir::QualityFlag::Truncated)
        );
        assert!(done.stats.omitted_bytes > 0);
        // 停在停止线：不再取数，IR 帧合计不过停止线
        let ir: u64 = frames
            .iter()
            .filter(|(kind, _)| *kind != FrameKind::Done)
            .map(|(_, payload)| payload.len() as u64)
            .sum();
        assert!(ir <= task.limits.output_stop);
        let reads = frames
            .iter()
            .filter(|(kind, _)| *kind == FrameKind::Read)
            .count();
        assert!(reads < input.len() / 4096);
    }

    #[test]
    fn sbx_005_placeholder_parser_respects_block_count_and_read_quota() {
        let input: Vec<u8> = "x\n".repeat(100_000).into_bytes();
        let mut task = task_for(&input);
        task.limits.max_blocks = 2;
        task.limits.max_block_text = 100;
        let (done, blocks) = check_output(&run_parse(&input, &task), &task);
        assert_eq!(blocks.len(), 2);
        assert!(done.stats.omitted_blocks >= 1);

        let mut task = task_for(&input);
        task.read_block = 1000;
        task.limits.max_read = 1000;
        task.limits.read_quota = 3000;
        let frames = run_parse(&input, &task);
        let (done, blocks) = check_output(&frames, &task);
        assert_eq!(done.status, DoneStatus::Ok);
        assert_eq!(text_of(&blocks).len(), 3000);
        assert_eq!(done.stats.omitted_bytes, input.len() as u64 - 3000);
        assert!(
            done.quality
                .contains(&clairmap_contracts::ir::QualityFlag::Truncated)
        );
    }

    #[test]
    fn sbx_006_input_digest_mismatch_fails_the_task() {
        let input = b"some text\n";
        let mut task = task_for(input);
        task.input_sha256 = sha256_hex(b"other");
        let (done, _) = check_output(&run_parse(input, &task), &task);
        assert_eq!(done.status, DoneStatus::Failed);
    }

    #[test]
    fn sbx_006_invalid_tasks_are_refused() {
        let base = task_for(b"x");
        assert!(task_is_valid(&base));
        let mut cases = Vec::new();
        let mut t = base.clone();
        t.input_sha256 = "A".repeat(64);
        cases.push(t);
        let mut t = base.clone();
        t.format_hint = Some("TXT".into());
        cases.push(t);
        let mut t = base.clone();
        t.format_hint = Some("a".repeat(17));
        cases.push(t);
        let mut t = base.clone();
        t.read_block = 0;
        cases.push(t);
        let mut t = base.clone();
        t.limits.max_frame = MAX_FRAME_BYTES + 1;
        cases.push(t);
        let mut t = base.clone();
        t.limits.max_read = 0;
        cases.push(t);
        let mut t = base.clone();
        t.limits.output_stop = t.limits.max_output + 1;
        cases.push(t);
        let mut t = base.clone();
        t.task_id = String::new();
        cases.push(t);
        for task in cases {
            assert!(!task_is_valid(&task));
        }
        // 未知字段：按契约严格解析就拒绝
        let mut value = serde_json::to_value(&base).expect("json");
        value["extra"] = serde_json::json!(1);
        let core = encode(FrameKind::Task, &serde_json::to_vec(&value).expect("json"));
        let mut out = Vec::new();
        let mut conn = Conn::new(Cursor::new(core), &mut out, Role::Task);
        send_hello(&mut conn, &hello()).expect("hello");
        assert_eq!(recv_task(&mut conn).err(), Some(ConnError::Broken));
    }

    #[test]
    fn sbx_006_probe_answers_one_enum_per_root_and_never_echoes_paths() {
        let probe = Probe {
            roots: vec![
                String::new(),
                "x".repeat(PROBE_ROOT_MAX_UTF16 + 1),
                "C:\\".into(),
                "/".into(),
            ],
        };
        let results = probe_results(&probe);
        assert_eq!(results.len(), 4);
        assert_eq!(results[0], RootAccess::Error);
        assert_eq!(results[1], RootAccess::Error);
        let core = encode(
            FrameKind::Probe,
            &serde_json::to_vec(&Probe {
                roots: vec!["C:\\secret-root\\".into()],
            })
            .expect("probe"),
        );
        let mut out = Vec::new();
        {
            let mut conn = Conn::new(Cursor::new(core), &mut out, Role::Probe);
            run_selfcheck(&mut conn, &hello()).expect("selfcheck");
        }
        let frames = split(&out);
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[1].0, FrameKind::ProbeResult);
        let result: ProbeResult = serde_json::from_slice(&frames[1].1).expect("probe-result");
        assert_eq!(result.results.len(), 1);
        assert!(!String::from_utf8_lossy(&frames[1].1).contains("secret"));
        // 项数为 0 或超过 256 的 probe 答不出等长结果：结束会话
        for roots in [Vec::new(), vec!["/".to_string(); PROBE_MAX_ROOTS + 1]] {
            let core = encode(
                FrameKind::Probe,
                &serde_json::to_vec(&Probe { roots }).expect("p"),
            );
            let mut out = Vec::new();
            let mut conn = Conn::new(Cursor::new(core), &mut out, Role::Probe);
            assert_eq!(run_selfcheck(&mut conn, &hello()), Err(ConnError::Broken));
        }
    }

    #[test]
    fn sbx_006_closed_stdin_is_a_clean_exit_and_breakage_is_not() {
        assert_eq!(exit_code(Ok(())), 0);
        assert_eq!(exit_code(Err(ConnError::Closed)), 0);
        assert_eq!(exit_code(Err(ConnError::Broken)), EXIT_SESSION_BROKEN);
        assert!(!clairmap_contracts::worker::exit_code::ALL.contains(&EXIT_SESSION_BROKEN));
    }
}
