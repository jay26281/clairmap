//! `yara` 种类（ADR-0039 D92；sandbox.md 第 7.1 节）：对文档的**原始字节**跑 YARA 规则，给文档打标签。
//!
//! # 任务流程（[`run_classify`]）
//!
//! 1. 收 `classify` 任务（只接这一种任务；`parse` 任务按“不支持的任务”结束会话）：`task.yara` 必须合规（契约的
//!    `yara_task_is_valid`），否则同样结束会话；
//! 2. 编译全部规则源码（[`YaraEngine::compile`]，每条源码进自己的命名空间）。**规则随任务到达、在锁死之后才编译**；
//!    预加载一步（锁死之前）什么都不做：引擎没有进程级的初始化，也不在那时读任何文件；
//! 3. 编译有错：回一个 `classified { hits: [], errors }`（只有下标、错误代码与行号），再以 `ok` 结束——失败由核心判定
//!    （同一规则集对每份文档都编译不过，核心据此把任务记失败并停掉本轮分类）；
//! 4. `compile_only`（`rule check` / `rule import` 的编译检查）：不取输入，回 `classified { hits: [], errors: [] }`，`ok`；
//! 5. 否则经取数计划读完全部输入（不截断：核心保证输入不超过 `extract.yara_max_mb`，并把取数配额给足），核对 SHA-256，
//!    扫描，回 `classified { hits, errors: [] }` 与 `ok`。
//!
//! 取数配额不够时 worker 自己的责任是不发会被核心判违规的请求：读到配额用完就停，`done` 带 `truncated` 与略去的字节数，
//! `classified` 的 `hits` 留空（不回部分命中）；核心把它判为失败（`output_limit`）。读完全部输入而 SHA-256 与
//! `task.input_sha256` 不符，或引擎在扫描中出错：以 `failed` 结束、不发 `classified`。
//!
//! # 不做的事
//!
//! - 不回传子文件、不发 IR 帧、不改派：除 `read`、`classified`、`done` 外不发任何帧；
//! - 不读文件、不读环境变量、不建线程、不取随机数：这些都在引擎一侧关掉或本来就没有（见 [`engine`]）；
//! - 不给引擎设超时：契约的 `task` 没有给分类任务的时间预算，boreal 的超时也打断不了正则的内层循环（裁决 V1）；
//!   时间保证由核心的墙钟强杀兜住（超时的任务由核心记 `timeout`，没有任何部分结果）；
//! - 规则源码与引擎的错误文字不进任何帧、日志或错误信息：帧里只有下标、枚举与行号。

pub(crate) mod engine;

use std::io::{Read, Write};

use clairmap_contracts::ir::QualityFlag;
use clairmap_contracts::worker::{
    Classified, Done, DoneStats, DoneStatus, DoneWarnings, Hello, Task, TaskKind, YaraTask,
};

use self::engine::{ScanFailure, YaraEngine};
use crate::frame::{Conn, ConnError};
use crate::input::{InputDigest, Next, ReadPlan};

/// 本构建用的引擎（按调研结论只有 boreal 一种，裁决 V1）。
type Engine = engine::Boreal;

/// 本种类的任务会话：发 `hello` 之后收 `classify` 任务，按 [`run_classify`] 处理，发 `done`。
pub(crate) fn run_session<R: Read, W: Write>(
    conn: &mut Conn<R, W>,
    hello: &Hello,
) -> Result<(), ConnError> {
    crate::session::send_hello(conn, hello)?;
    let task = crate::session::recv_task_of(conn, TaskKind::Classify)?;
    let Some(yara) = task.yara.as_ref() else {
        return Err(ConnError::Broken);
    };
    let done = run_classify(conn, &task, yara)?;
    crate::session::send_done(conn, &done)
}

/// `TaskKind::Classify` 在 `yara` 种类上的实现。返回要发的 `done`（调用方发）。协议层的错误原样返回。
pub(crate) fn run_classify<R: Read, W: Write>(
    conn: &mut Conn<R, W>,
    task: &Task,
    yara: &YaraTask,
) -> Result<Done, ConnError> {
    let engine = match Engine::compile(&yara.sources) {
        Ok(engine) => engine,
        Err(errors) => {
            // 编译有错：回错误清单，任务本身以 ok 结束，由核心判失败。
            send_classified(
                conn,
                Classified {
                    hits: Vec::new(),
                    errors,
                },
            )?;
            return Ok(done(DoneStatus::Ok, false, 0));
        }
    };
    if yara.compile_only {
        send_classified(conn, Classified::default())?;
        return Ok(done(DoneStatus::Ok, false, 0));
    }
    let (data, digest, unread) = read_all(conn, task)?;
    // 读完全部输入才做 SHA-256 自查（规范第 8.5 节）：不符就失败，不发 classified。
    if unread == 0 && !digest.matches(&task.input_sha256) {
        return Ok(done(DoneStatus::Failed, false, 0));
    }
    // 配额不够：没读的字节没法扫描，不回部分命中；核心据 truncated 判失败。
    let mut hits = Vec::new();
    if unread == 0 {
        match engine.scan(&data, &mut hits) {
            Ok(()) => {}
            Err(ScanFailure::Timeout | ScanFailure::Failed) => {
                return Ok(done(DoneStatus::Failed, false, 0));
            }
        }
    }
    drop(data);
    send_classified(
        conn,
        Classified {
            hits,
            errors: Vec::new(),
        },
    )?;
    Ok(done(DoneStatus::Ok, unread != 0, unread))
}

fn done(status: DoneStatus, truncated: bool, omitted_bytes: u64) -> Done {
    Done {
        status,
        redirect_to: None,
        quality: if truncated {
            vec![QualityFlag::Truncated]
        } else {
            Vec::new()
        },
        stats: DoneStats {
            omitted_bytes,
            ..DoneStats::default()
        },
        warnings: DoneWarnings::default(),
        password_index: None,
    }
}

fn send_classified<R: Read, W: Write>(
    conn: &mut Conn<R, W>,
    classified: Classified,
) -> Result<(), ConnError> {
    conn.send_json(
        crate::protocol::Outgoing::Classified,
        clairmap_contracts::worker::FrameKind::Classified,
        &classified,
    )
}

/// 经取数计划读完全部输入，边读边算 SHA-256。返回整段输入、摘要与没读到的字节数（0 表示全部读到）。
/// 输入整体放在一块内存里（YARA 对整段字节匹配）；分配失败由全局分配器以 `alloc_failed` 保留码结束进程（规范第 6.4 节）。
fn read_all<R: Read, W: Write>(
    conn: &mut Conn<R, W>,
    task: &Task,
) -> Result<(Vec<u8>, InputDigest, u64), ConnError> {
    let len = usize::try_from(task.input_len).unwrap_or(usize::MAX);
    let mut data = vec![0_u8; len];
    let mut digest = InputDigest::default();
    let mut plan = ReadPlan::new(task);
    loop {
        match plan.next() {
            Next::Read { offset, len } => {
                let bytes = conn.read_input(offset, len)?;
                let start = usize::try_from(offset).unwrap_or(usize::MAX);
                let end = start.saturating_add(bytes.len());
                // 范围由取数计划保证在 input_len 之内；万一越界，只计摘要、不写入（不让一次拷贝 panic）。
                if let Some(slot) = data.get_mut(start..end) {
                    slot.copy_from_slice(&bytes);
                }
                digest.update(&bytes);
            }
            Next::QuotaExhausted { unread } => return Ok((data, digest, unread)),
            Next::End => return Ok((data, digest, 0)),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use clairmap_contracts::worker::{FrameKind, WORKER_PROTOCOL_VERSION, WorkerKind, YaraSource};
    use serde_json::Value;

    use super::*;
    use crate::emit::tests::limits;
    use crate::frame::Conn;
    use crate::input::sha256_hex;
    use crate::protocol::Role;
    use crate::session::tests::{encode, split};

    fn task_for(input: &[u8], sources: Vec<YaraSource>, compile_only: bool) -> Task {
        Task {
            ocr: None,
            task_id: "01900000-0000-7000-8000-000000000000".into(),
            task_kind: TaskKind::Classify,
            input_len: input.len() as u64,
            input_sha256: sha256_hex(input),
            format_hint: None,
            read_block: 65_536,
            limits: limits(),
            passwords: None,
            yara: Some(YaraTask {
                ruleset_digest: "ab".repeat(32),
                sources,
                compile_only,
            }),
        }
    }

    fn source(index: u32, text: &str) -> YaraSource {
        YaraSource {
            index,
            source: text.to_string(),
        }
    }

    fn hello() -> Hello {
        Hello {
            protocol: WORKER_PROTOCOL_VERSION,
            worker_kind: WorkerKind::Yara,
            worker_version: "0.1.0".into(),
            locked: true,
            self_applied: Vec::new(),
            landlock_abi: 0,
            net_check: clairmap_contracts::worker::NetCheck::SocketDenied,
        }
    }

    /// 按与 worker 相同的取数计划预先备好核心的答复，跑一遍会话，返回 worker 发出的全部帧。
    fn run(input: &[u8], task: &Task) -> Vec<(FrameKind, Vec<u8>)> {
        let mut core = encode(FrameKind::Task, &serde_json::to_vec(task).expect("task"));
        let mut plan = ReadPlan::new(task);
        while let Next::Read { offset, len } = plan.next() {
            let start = offset as usize;
            core.extend(encode(FrameKind::Data, &input[start..start + len as usize]));
        }
        let mut out = Vec::new();
        {
            let mut conn = Conn::new(Cursor::new(core), &mut out, Role::Task);
            run_session(&mut conn, &hello()).expect("会话");
        }
        split(&out)
    }

    fn kinds_of(frames: &[(FrameKind, Vec<u8>)]) -> Vec<FrameKind> {
        frames.iter().map(|(kind, _)| *kind).collect()
    }

    fn classified_of(frames: &[(FrameKind, Vec<u8>)]) -> Value {
        let (_, payload) = frames
            .iter()
            .find(|(kind, _)| *kind == FrameKind::Classified)
            .expect("classified 帧");
        serde_json::from_slice(payload).expect("JSON")
    }

    fn done_of(frames: &[(FrameKind, Vec<u8>)]) -> Done {
        let (_, payload) = frames.last().expect("done");
        serde_json::from_slice(payload).expect("JSON")
    }

    const RULES: &[&str] = &[
        "rule pdf_magic { strings: $m = \"%PDF-\" condition: $m at 0 }",
        "rule token { strings: $t = \"ACME-SECRET-TOKEN-0001\" condition: $t }",
        "rule never { strings: $n = \"zz-never-present-qq\" condition: $n }",
    ];

    fn sources() -> Vec<YaraSource> {
        RULES
            .iter()
            .enumerate()
            .map(|(index, text)| source(index as u32, text))
            .collect()
    }

    /// 正常的分类任务：取数覆盖全部输入，只发 `read`、一个 `classified` 与 `ok` 的 `done`；帧里没有任何规则源码或文档内容。
    // REQ: EXT-003
    #[test]
    fn ext_003_yara_session_reports_hits_by_index() {
        let input = b"%PDF-1.4 hello\nline with ACME-SECRET-TOKEN-0001 inside\n";
        let task = task_for(input, sources(), false);
        let frames = run(input, &task);
        assert_eq!(
            kinds_of(&frames),
            [
                FrameKind::Hello,
                FrameKind::Read,
                FrameKind::Classified,
                FrameKind::Done
            ]
        );
        assert_eq!(
            classified_of(&frames),
            serde_json::json!({ "hits": [0, 1] })
        );
        let done = done_of(&frames);
        assert_eq!(done.status, DoneStatus::Ok);
        assert!(done.quality.is_empty());
        // 多于一次取数的大输入：顺序读完
        let big: Vec<u8> = std::iter::repeat_n(b'x', 200_000)
            .chain(b"%PDF-tail".iter().copied())
            .collect();
        let mut task = task_for(&big, sources(), false);
        task.limits.max_read = 65_536;
        task.read_block = 4096;
        let frames = run(&big, &task);
        let reads = frames
            .iter()
            .filter(|(kind, _)| *kind == FrameKind::Read)
            .count();
        assert_eq!(reads, 4);
        assert_eq!(classified_of(&frames), serde_json::json!({ "hits": [] }));
        assert_eq!(done_of(&frames).status, DoneStatus::Ok);
        // 帧里不出现规则源码与文档内容
        let all: Vec<u8> = frames
            .iter()
            .flat_map(|(_, payload)| payload.clone())
            .collect();
        assert!(!String::from_utf8_lossy(&all).contains("ACME-SECRET"));
        assert!(!String::from_utf8_lossy(&all).contains("condition"));
    }

    /// `compile_only`（`rule check` 的编译检查用）：不取输入（没有 `read` 帧），回空的 `classified` 与 `ok`；
    /// 编译有错时回错误清单（只有下标、代码、行号），同样不取输入。
    // REQ: EXT-003
    #[test]
    fn ext_003_yara_compile_only_reads_no_input_and_reports_compile_errors() {
        let input = b"%PDF-1.4 would match";
        let task = task_for(input, sources(), true);
        let frames = run(input, &task);
        assert_eq!(
            kinds_of(&frames),
            [FrameKind::Hello, FrameKind::Classified, FrameKind::Done]
        );
        assert_eq!(classified_of(&frames), serde_json::json!({ "hits": [] }));
        assert_eq!(done_of(&frames).status, DoneStatus::Ok);

        // 编译有错：回错误清单（只有下标、代码、行号），ok 结束，不取输入
        let broken = vec![
            source(0, RULES[0]),
            source(1, "import \"pe\"\nrule a { condition: true }"),
            source(2, "rule b {\n  condition: (\n}\n"),
        ];
        let task = task_for(input, broken, false);
        let frames = run(input, &task);
        assert_eq!(
            kinds_of(&frames),
            [FrameKind::Hello, FrameKind::Classified, FrameKind::Done]
        );
        assert_eq!(
            classified_of(&frames),
            serde_json::json!({
                "hits": [],
                "errors": [
                    { "index": 1, "code": "module_not_allowed", "line": 1 },
                    { "index": 2, "code": "syntax", "line": 3 },
                ]
            })
        );
        assert_eq!(done_of(&frames).status, DoneStatus::Ok);
    }

    /// SHA-256 与 `task.input_sha256` 不符：`failed`，不发 `classified`；取数配额不够：不回部分命中，`done` 带 `truncated`。
    // REQ: SBX-006
    #[test]
    fn sbx_006_yara_digest_mismatch_and_quota_exhaustion() {
        let input = b"%PDF-1.4 hello";
        let mut task = task_for(input, sources(), false);
        task.input_sha256 = sha256_hex(b"other");
        let frames = run(input, &task);
        assert_eq!(
            kinds_of(&frames),
            [FrameKind::Hello, FrameKind::Read, FrameKind::Done]
        );
        let done = done_of(&frames);
        assert_eq!(done.status, DoneStatus::Failed);
        assert!(done.quality.is_empty());

        let big: Vec<u8> = vec![b'a'; 10_000];
        let mut task = task_for(&big, sources(), false);
        task.read_block = 1000;
        task.limits.max_read = 1000;
        task.limits.read_quota = 4 * 1000;
        let frames = run(&big, &task);
        assert_eq!(
            kinds_of(&frames),
            [
                FrameKind::Hello,
                FrameKind::Read,
                FrameKind::Read,
                FrameKind::Read,
                FrameKind::Read,
                FrameKind::Classified,
                FrameKind::Done
            ]
        );
        assert_eq!(classified_of(&frames), serde_json::json!({ "hits": [] }));
        let done = done_of(&frames);
        assert_eq!(done.status, DoneStatus::Ok);
        assert_eq!(done.quality, vec![QualityFlag::Truncated]);
        assert_eq!(done.stats.omitted_bytes, 6_000);
    }

    /// 本种类只接 `classify` 任务：`parse` 任务按“不支持的任务”结束会话，不发任何帧。
    // REQ: EXT-003
    #[test]
    fn ext_003_yara_kind_refuses_parse_tasks() {
        let parse = crate::session::tests::task_for(b"hello");
        let core = encode(FrameKind::Task, &serde_json::to_vec(&parse).expect("task"));
        let mut out = Vec::new();
        {
            let mut conn = Conn::new(Cursor::new(core), &mut out, Role::Task);
            assert_eq!(run_session(&mut conn, &hello()), Err(ConnError::Broken));
        }
        let frames = split(&out);
        assert_eq!(kinds_of(&frames), [FrameKind::Hello]);
        // 任务不合格（源码清单的下标不连续）同样结束会话
        let bad = task_for(b"", vec![source(1, "rule a { condition: true }")], false);
        let core = encode(FrameKind::Task, &serde_json::to_vec(&bad).expect("task"));
        let mut out = Vec::new();
        {
            let mut conn = Conn::new(Cursor::new(core), &mut out, Role::Task);
            assert_eq!(run_session(&mut conn, &hello()), Err(ConnError::Broken));
        }
        assert_eq!(kinds_of(&split(&out)), [FrameKind::Hello]);
    }
}
