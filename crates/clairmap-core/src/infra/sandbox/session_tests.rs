//! 会话的测试：hello、probe、任务会话的每条非法迁移、取数的边界与配额、子文件预算与核对、IR 的乱序与重复、done 之后的帧、
//! stats 不一致；规范第 16.1 节“协议”一行的用例逐条一个测试；任意字节流的模糊测试（ARC-011 的切片 3 部分）。

use std::cell::Cell;
use std::io::{Cursor, Read};
use std::rc::Rc;

use clairmap_contracts::ir::{ParserInfo, QualityFlag};
use clairmap_contracts::worker::{
    AttemptResult, Classified, FrameHeader, FrameKind, MAX_FRAME_BYTES, MAX_READ_BYTES,
    MagicFamily, Reason, RootAccess, Task, TaskLimits, TestKind, WorkerKind, YaraSource, YaraTask,
};
use clairmap_platform::sandbox::Platform;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::*;
use crate::infra::sandbox::frame_io::{FrameReader, FrameWriter};
use crate::infra::sandbox::validate::{
    AcceptedBlock, AcceptedExternalRef, AcceptedHead, HelloExpect, HelloReject, IrSink, hex_lower,
};
use crate::infra::vault::{ReadCharge, VaultError};

// ======================================================================
// 替身与脚本
// ======================================================================

/// 内存里的输入对象：按“覆盖的块数 × 块大小”计费（不模拟缓存），可设定读取失败。
struct MemInput {
    data: Vec<u8>,
    block: u32,
    fail: Option<VaultError>,
}

impl RangedInput for MemInput {
    fn block_size(&self) -> u32 {
        self.block
    }

    fn read_at(&mut self, offset: u64, out: &mut [u8]) -> Result<ReadCharge, VaultError> {
        if let Some(error) = self.fail {
            return Err(error);
        }
        let start = offset as usize;
        out.copy_from_slice(&self.data[start..start + out.len()]);
        let block = u64::from(self.block);
        let first = offset / block;
        let last = (offset + out.len() as u64 - 1) / block;
        let blocks = (last - first + 1) as u32;
        Ok(ReadCharge {
            bytes: out.len() as u64,
            blocks,
            charged: u64::from(blocks) * block,
        })
    }
}

/// 暂存的替身对象：活着的个数记在共享计数里，丢弃即减一（模拟“丢弃即删除暂存”）。
struct MemStaged {
    live: Rc<Cell<i32>>,
    data: Vec<u8>,
}

impl Drop for MemStaged {
    fn drop(&mut self) {
        self.live.set(self.live.get() - 1);
    }
}

#[derive(Default)]
struct MemStager {
    live: Rc<Cell<i32>>,
    no_space: bool,
    storage_full: bool,
    source_read: bool,
}

impl ChildStage for MemStager {
    type Staged = MemStaged;

    fn reserve_space(&mut self, _: u64) -> bool {
        !self.no_space
    }

    fn stage(
        &mut self,
        declared: Option<&[u8; 32]>,
        size: u64,
        input: &mut dyn Read,
    ) -> Result<(MemStaged, [u8; 32]), VaultError> {
        // 与真实现一样最多读 size + 1 字节。
        let mut data = Vec::new();
        input
            .take(size + 1)
            .read_to_end(&mut data)
            .map_err(|error| VaultError::SourceRead {
                kind: error.kind(),
                os_code: None,
            })?;
        if self.storage_full {
            return Err(VaultError::StorageFull);
        }
        if self.source_read {
            return Err(VaultError::SourceRead {
                kind: std::io::ErrorKind::Other,
                os_code: None,
            });
        }
        let digest: [u8; 32] = Sha256::digest(&data).into();
        // 带了声明的哈希就与重算的比对；不带时（匿名暂存）只核长度，重算的哈希交回去。
        let mismatch =
            data.len() as u64 != size || declared.is_some_and(|declared| declared != &digest);
        if mismatch {
            return Err(VaultError::SourceChanged);
        }
        self.live.set(self.live.get() + 1);
        Ok((
            MemStaged {
                live: Rc::clone(&self.live),
                data,
            },
            digest,
        ))
    }
}

/// 落库替身：只计数，另记下声明扩展名与“扩展名不符”。
#[derive(Default)]
struct Counter {
    heads: u32,
    declared: Option<String>,
    extension_mismatch: bool,
    blocks: u32,
    child_refs: u32,
    external_refs: u32,
    finished: bool,
}

impl IrSink for Counter {
    fn head(&mut self, head: AcceptedHead) -> Result<(), Reason> {
        self.heads += 1;
        self.declared = head.declared_extension;
        self.extension_mismatch = head.extension_mismatch;
        Ok(())
    }
    fn block(&mut self, _: AcceptedBlock) -> Result<(), Reason> {
        self.blocks += 1;
        Ok(())
    }
    fn child_ref(&mut self, _: clairmap_contracts::ir::ChildRef) -> Result<(), Reason> {
        self.child_refs += 1;
        Ok(())
    }
    fn external_ref(&mut self, _: AcceptedExternalRef) -> Result<(), Reason> {
        self.external_refs += 1;
        Ok(())
    }
    fn finish(&mut self, _: &[QualityFlag]) -> Result<(), Reason> {
        self.finished = true;
        Ok(())
    }
}

const INPUT: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz"; // 36 字节

fn input_sha() -> [u8; 32] {
    Sha256::digest(INPUT).into()
}

fn sha_of(data: &[u8]) -> String {
    hex_lower(&Sha256::digest(data))
}

fn limits() -> TaskLimits {
    TaskLimits {
        max_blocks: 100,
        max_block_text: 1024,
        max_depth: 8,
        max_string: 64,
        max_child_refs: 4,
        max_external_refs: 10,
        max_output: 64 * 1024,
        output_stop: 64 * 1024 / 10 * 9,
        max_frame: MAX_FRAME_BYTES,
        max_read: 16,
        read_quota: 64,
        max_children: 2,
        max_child_bytes: 100,
    }
}

fn parsers() -> Vec<ParserInfo> {
    vec![ParserInfo {
        id: "clairmap.test".into(),
        version: "1.0.0".into(),
    }]
}

/// worker 一侧的帧脚本。
#[derive(Default, Clone)]
struct Script(Vec<u8>);

impl Script {
    fn raw(mut self, kind: FrameKind, payload: &[u8]) -> Self {
        let len = u32::try_from(payload.len()).unwrap();
        self.0.extend(FrameHeader { kind, len }.encode());
        self.0.extend_from_slice(payload);
        self
    }
    fn json(self, kind: FrameKind, value: Value) -> Self {
        self.raw(kind, &serde_json::to_vec(&value).unwrap())
    }
    fn bytes(mut self, raw: &[u8]) -> Self {
        self.0.extend_from_slice(raw);
        self
    }
    fn read(self, offset: u64, len: u64) -> Self {
        self.json(FrameKind::Read, json!({ "offset": offset, "len": len }))
    }
    fn child(self, index: u32, data: &[u8]) -> Self {
        self.json(
            FrameKind::Child,
            json!({ "index": index, "size": data.len(), "sha256": sha_of(data) }),
        )
    }
    /// 不带哈希的 `child` 帧（切片 5 起：流式解出的大成员，sandbox.md 第 8.5、8.7 节）。
    fn child_without_hash(self, index: u32, data: &[u8]) -> Self {
        self.json(
            FrameKind::Child,
            json!({ "index": index, "size": data.len() }),
        )
    }
    fn data(self, data: &[u8]) -> Self {
        self.raw(FrameKind::Data, data)
    }
    fn head(self) -> Self {
        self.json(FrameKind::IrHead, head_json())
    }
    /// `done` 帧，带候选口令的下标（`password_required` 或 `ok` 才可以带）。
    fn done_with_password(self, status: &str, password_index: u32) -> Self {
        self.json(
            FrameKind::Done,
            json!({ "status": status, "password_index": password_index,
                    "stats": { "blocks": 0, "children": 0, "external_refs": 0,
                               "omitted_blocks": 0, "omitted_children": 0, "omitted_bytes": 0,
                               "truncated_texts": 0 } }),
        )
    }
    fn blocks(self, first: u32, count: u32) -> Self {
        let blocks: Vec<Value> = (0..count)
            .map(|n| json!({ "kind": { "type": "paragraph" }, "text": format!("p{}", first + n) }))
            .collect();
        self.json(
            FrameKind::IrBlocks,
            json!({ "first": first, "blocks": blocks }),
        )
    }
    fn child_refs(self, children: &[&[u8]]) -> Self {
        let refs: Vec<Value> = children
            .iter()
            .map(|data| json!({ "name": "m", "sha256": sha_of(data), "size": data.len(), "relation": "archive_member" }))
            .collect();
        self.json(FrameKind::IrRefs, json!({ "children": refs }))
    }
    fn ext_refs(self, count: u32) -> Self {
        let refs: Vec<Value> = (0..count)
            .map(|_| json!({ "kind": "hyperlink", "target": "http://x.invalid" }))
            .collect();
        self.json(FrameKind::IrRefs, json!({ "external_refs": refs }))
    }
    fn done(self, status: &str, blocks: u32, children: u32, external_refs: u32) -> Self {
        self.json(
            FrameKind::Done,
            json!({ "status": status,
                    "stats": { "blocks": blocks, "children": children, "external_refs": external_refs,
                               "omitted_blocks": 0, "omitted_children": 0, "omitted_bytes": 0,
                               "truncated_texts": 0 } }),
        )
    }
    fn done_ok(self, blocks: u32, children: u32, external_refs: u32) -> Self {
        self.done("ok", blocks, children, external_refs)
    }
}

fn head_json() -> Value {
    json!({
        "ir_version": 1,
        "sha256": hex_lower(&input_sha()),
        "size": INPUT.len(),
        "format": { "detected": "text", "extension_mismatch": false },
        "parser": { "id": "clairmap.test", "version": "1.0.0" }
    })
}

/// 一次会话的全部产物。
struct Run {
    end: TaskEnd<MemStaged>,
    /// 核心写给 worker 的字节（task 帧与取数答复）。
    sent: Vec<u8>,
    sink: Counter,
    live: Rc<Cell<i32>>,
    after: AfterClose,
    largest_alloc: usize,
    planner: Option<FakePlanner>,
}

struct Setup {
    limits: TaskLimits,
    container: bool,
    input_fail: Option<VaultError>,
    stager: MemStager,
    /// 随任务下发的候选口令（切片 5：`done.password_index` 只能落在它的下标之内）。
    passwords: Vec<zeroize::Zeroizing<String>>,
    /// 随任务下发的 OCR 设置（切片 6：只有 `image` 种类的任务带）。
    ocr: Option<clairmap_contracts::worker::OcrSettings>,
    /// OCR 缓存与时限延长（切片 7）：有它时才接受 `ocr-plan`。
    planner: Option<FakePlanner>,
    /// YARA 规则源码清单（切片 8，ADR-0039 D92）：有它的是分类任务。
    yara: Option<clairmap_contracts::worker::YaraTask>,
    /// 派发提示（写进 `task` 帧）与核心填的真实扩展名。
    hint: &'static str,
    declared: Option<&'static str>,
}

/// `ocr-plan` 的替身：缓存里的项、`ocr-plan` 声明的未命中数、按页续期的次数与会话交来的识别结果。
#[derive(Default)]
struct FakePlanner {
    cache: Vec<([u8; 32], Vec<clairmap_contracts::worker::OcrCacheLine>)>,
    misses: std::cell::Cell<Option<u32>>,
    completed: std::cell::Cell<u32>,
    stored: std::cell::RefCell<Vec<([u8; 32], Vec<String>)>>,
}

impl std::fmt::Debug for FakePlanner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakePlanner")
            .field("cached", &self.cache.len())
            .finish()
    }
}

impl super::OcrPlanner for FakePlanner {
    fn cached(&self, key: &[u8; 32]) -> Option<&[clairmap_contracts::worker::OcrCacheLine]> {
        self.cache
            .iter()
            .find(|(cached, _)| cached == key)
            .map(|(_, lines)| lines.as_slice())
    }

    fn plan(&self, misses: u32) -> (u64, u64) {
        self.misses.set(Some(misses));
        (30_000, 1_000 + u64::from(misses) * 30_000)
    }

    fn completed(&self) {
        self.completed.set(self.completed.get() + 1);
    }

    fn store(&self, key: [u8; 32], lines: Vec<clairmap_contracts::worker::OcrCacheLine>) {
        self.stored
            .borrow_mut()
            .push((key, lines.iter().map(|line| line.text.clone()).collect()));
    }
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            limits: limits(),
            container: true,
            input_fail: None,
            stager: MemStager::default(),
            passwords: Vec::new(),
            ocr: None,
            planner: None,
            yara: None,
            hint: "txt",
            declared: Some("txt"),
        }
    }
}

fn run_with(script: Script, mut setup: Setup) -> Run {
    let parsers = parsers();
    let ctx = TaskContext {
        task_id: "01900000-0000-7000-8000-000000000000",
        input_sha256: input_sha(),
        input_len: INPUT.len() as u64,
        format_hint: Some(setup.hint),
        declared_extension: setup.declared,
        limits: setup.limits,
        structure: false,
        container: setup.container,
        parsers: &parsers,
        passwords: &setup.passwords,
        ocr: setup.ocr,
        planner: setup
            .planner
            .as_ref()
            .map(|planner| planner as &dyn super::OcrPlanner),
        yara: setup.yara.as_ref(),
    };
    let mut reader = FrameReader::new(Cursor::new(script.0));
    let mut writer = FrameWriter::new(Vec::new());
    let mut input = MemInput {
        data: INPUT.to_vec(),
        block: 8,
        fail: setup.input_fail,
    };
    let mut sink = Counter::default();
    let mut end = run_task(
        &mut reader,
        &mut writer,
        &ctx,
        &mut input,
        &mut setup.stager,
        &mut sink,
    );
    let after = after_close(&mut reader);
    if end.ending == Ending::Done {
        end.settle_after_close(after);
    }
    Run {
        end,
        sent: writer.into_inner(),
        sink,
        live: Rc::clone(&setup.stager.live),
        after,
        largest_alloc: reader.largest_alloc(),
        planner: setup.planner,
    }
}

fn run(script: Script) -> Run {
    run_with(script, Setup::default())
}

fn reason(run: &Run) -> Option<Reason> {
    run.end.outcome.reason
}

/// 核心写出的帧：(类型, 载荷)。
fn sent_frames(sent: &[u8]) -> Vec<(FrameKind, Vec<u8>)> {
    let mut reader = FrameReader::new(Cursor::new(sent.to_vec()));
    let mut frames = Vec::new();
    let mut buf = Vec::new();
    while let Ok(kind) = reader.read_frame(MAX_FRAME_BYTES, &mut buf) {
        frames.push((kind, buf.clone()));
    }
    frames
}

fn assert_failed(run: &Run, expected: Reason) {
    assert_eq!(run.end.outcome.result, AttemptResult::Failed);
    assert_eq!(reason(run), Some(expected));
    assert!(run.end.children.is_empty());
    assert_eq!(run.live.get(), 0, "失败时暂存的子文件必须全部丢弃");
    assert!(!run.sink.finished, "失败时不得调用 finish");
}

// ======================================================================
// 正常路径
// ======================================================================

#[test]
fn sbx_006_a_full_task_session_reaches_done() {
    let script = Script::default()
        .read(0, 10)
        .read(30, 6)
        .head()
        .blocks(0, 2)
        .blocks(2, 1)
        .ext_refs(2)
        .done_ok(3, 0, 2);
    let run = run(script);
    assert_eq!(run.end.ending, Ending::Done);
    assert_eq!(run.end.outcome.result, AttemptResult::Done);
    assert_eq!(reason(&run), None);
    assert_eq!(run.after, AfterClose::Clean);
    assert_eq!(run.end.outcome.parser, Some(parsers()[0].clone()));
    assert_eq!(run.end.outcome.bytes_read, 16);
    // 0..10 覆盖块 0、1；30..36 覆盖块 3、4：各 2 块 × 8 字节。
    assert_eq!(run.end.outcome.read_charged, 32);
    assert!(run.end.outcome.output_bytes > 0);
    assert!(run.end.outcome.warnings.is_some());
    assert_eq!(
        (run.sink.heads, run.sink.blocks, run.sink.external_refs),
        (1, 3, 2)
    );
    assert!(run.sink.finished);
    // 核心发出：task，然后两个恰好 len 字节的数据帧。
    let frames = sent_frames(&run.sent);
    assert_eq!(frames.len(), 3);
    assert_eq!(frames[0].0, FrameKind::Task);
    let task: Task = serde_json::from_slice(&frames[0].1).unwrap();
    assert_eq!(task.input_len, INPUT.len() as u64);
    assert_eq!(task.input_sha256, hex_lower(&input_sha()));
    assert_eq!(task.read_block, 8);
    assert_eq!(task.format_hint.as_deref(), Some("txt"));
    assert_eq!(frames[1], (FrameKind::Data, INPUT[..10].to_vec()));
    assert_eq!(frames[2], (FrameKind::Data, INPUT[30..].to_vec()));
}

// REQ: PRS-002（用户指定按表格读：worker 收到的与同内容的 .tsv 一样，IR 头里仍是文件名里真实的扩展名）
#[test]
fn prs_002_a_reading_hint_never_replaces_the_declared_extension() {
    // worker 按提示比：识别成二进制格式时，`tsv` 的提示让它报不符。
    let mut head = head_json();
    head["format"]["extension_mismatch"] = json!(true);
    let session = |declared| {
        run_with(
            Script::default()
                .read(0, 10)
                .json(FrameKind::IrHead, head.clone())
                .blocks(0, 1)
                .done_ok(1, 0, 0),
            Setup {
                hint: "tsv",
                declared,
                ..Setup::default()
            },
        )
    };
    let tsv = session(Some("tsv"));
    assert_eq!(tsv.end.ending, Ending::Done);
    for declared in [Some("txt"), None] {
        let forced = session(declared);
        assert_eq!(forced.end.ending, Ending::Done);
        assert_eq!(forced.sent, tsv.sent, "发给 worker 的字节完全相同");
        assert_eq!(forced.sink.declared.as_deref(), declared);
        // 没有扩展名的说不上不符；`.txt` 照旧。
        assert_eq!(forced.sink.extension_mismatch, declared.is_some());
    }
    assert_eq!(tsv.sink.declared.as_deref(), Some("tsv"));
}

#[test]
fn sbx_006_a_container_task_stages_children_streamed_over_several_data_frames() {
    let a: &[u8] = b"first child";
    let b: &[u8] = b"";
    let script = Script::default()
        .child(0, a)
        .data(&a[..4])
        .data(&a[4..5])
        .data(&a[5..])
        .head()
        .child(1, b)
        .child_refs(&[a])
        .child_refs(&[b])
        .done_ok(0, 2, 0);
    // 子文件的数据帧不计入累计输出：输出字节恰为其余各帧的载荷之和。
    let control_bytes: u64 = sent_frames(&script.0)
        .iter()
        .filter(|(kind, _)| *kind != FrameKind::Data)
        .map(|(_, payload)| payload.len() as u64)
        .sum();
    let run = run(script);
    assert_eq!(run.end.outcome.output_bytes, control_bytes);
    assert_eq!(
        run.end.outcome.result,
        AttemptResult::Done,
        "{:?}",
        reason(&run)
    );
    assert_eq!(run.end.children.len(), 2);
    assert_eq!(run.end.children[0].object.data, a);
    assert_eq!(run.end.children[0].size, a.len() as u64);
    assert_eq!(hex_lower(&run.end.children[1].sha256), sha_of(b));
    assert_eq!(run.end.outcome.children, 2);
    assert_eq!(run.end.outcome.child_bytes, a.len() as u64);
    assert_eq!(run.live.get(), 2);
    assert_eq!(run.sink.child_refs, 2);
}

// REQ: SBX-006（`child_data` 里 worker 可以 `read` 输入（`child_reading`，切片 5 第五轮）：范围、单次上限与配额的检查、计费
//       与其他状态下的 `read` 相同，答复后回到 `child_data` 继续收数据帧；`read` 帧的载荷计入累计输出；子文件的累计字节只数
//       数据帧；`child_data` 里其余的帧仍是违规）
#[test]
fn sbx_006_a_read_inside_child_data_is_answered_with_the_same_checks() {
    let a: &[u8] = b"first child";
    // 数据帧之间夹两个 read：核心在两段数据之间答复 INPUT[5..15] 与 INPUT[30..36]。
    let script = Script::default()
        .child(0, a)
        .data(&a[..4])
        .read(5, 10)
        .data(&a[4..5])
        .read(30, 6)
        .data(&a[5..])
        .head()
        .child_refs(&[a])
        .done_ok(0, 1, 0);
    let control_bytes: u64 = sent_frames(&script.0)
        .iter()
        .filter(|(kind, _)| *kind != FrameKind::Data)
        .map(|(_, payload)| payload.len() as u64)
        .sum();
    let got = run(script);
    assert_eq!(
        got.end.outcome.result,
        AttemptResult::Done,
        "{:?}",
        reason(&got)
    );
    assert_eq!(got.end.children.len(), 1);
    assert_eq!(got.end.children[0].object.data, a, "子文件的字节不含答复");
    assert_eq!(hex_lower(&got.end.children[0].sha256), sha_of(a));
    assert_eq!(got.end.outcome.child_bytes, a.len() as u64);
    // 取数照常计费：5..15 覆盖块 0、1（16 字节），30..36 覆盖块 3、4（16 字节）。
    assert_eq!(
        (got.end.outcome.bytes_read, got.end.outcome.read_charged),
        (16, 32)
    );
    // read 帧的载荷计入累计输出（数据帧不计）。
    assert_eq!(got.end.outcome.output_bytes, control_bytes);
    // 核心写出：task，然后按顺序两个取数答复。
    let frames = sent_frames(&got.sent);
    assert_eq!(frames.len(), 3);
    assert_eq!(frames[1], (FrameKind::Data, INPUT[5..15].to_vec()));
    assert_eq!(frames[2], (FrameKind::Data, INPUT[30..].to_vec()));

    // 范围、单次上限、溢出的检查不变：违规之后不答复，数据流中断，任务失败。
    for script in [
        Script::default()
            .child(0, a)
            .data(&a[..4])
            .read(INPUT.len() as u64, 1),
        Script::default().child(0, a).data(&a[..4]).read(0, 17),
        Script::default()
            .child(0, a)
            .data(&a[..4])
            .read(u64::MAX, 2),
        Script::default()
            .child(0, a)
            .data(&a[..4])
            .json(FrameKind::Read, json!({ "offset": 0 })),
    ] {
        let got = run(script);
        assert_failed(&got, Reason::ProtocolViolation);
        assert_eq!(sent_frames(&got.sent).len(), 1, "只发出了 task");
    }
    // 超配额：读出后不交出数据。
    let setup = Setup {
        limits: TaskLimits {
            read_quota: 8,
            ..limits()
        },
        ..Setup::default()
    };
    let got = run_with(
        Script::default().child(0, a).data(&a[..4]).read(0, 9),
        setup,
    );
    assert_failed(&got, Reason::ProtocolViolation);
    assert_eq!(sent_frames(&got.sent).len(), 1);
    // 取数失败（认证、占用）照旧映射。
    let got = run_with(
        Script::default().child(0, a).data(&a[..4]).read(0, 4),
        Setup {
            input_fail: Some(VaultError::Integrity),
            ..Setup::default()
        },
    );
    assert_failed(&got, Reason::Integrity);

    // 答复之后数据没传完就来别的帧、数据超出声明：仍是违规。
    for script in [
        Script::default()
            .child(0, a)
            .data(&a[..4])
            .read(0, 4)
            .head(),
        Script::default()
            .child(0, a)
            .data(&a[..4])
            .read(0, 4)
            .data(&a[4..5])
            .data(b"extra"),
    ] {
        assert_failed(&run(script), Reason::ProtocolViolation);
    }
    // 连续取数，然后传完：子文件完整。
    let got = run(Script::default()
        .child(0, a)
        .data(&a[..4])
        .read(0, 4)
        .read(4, 4)
        .data(&a[4..])
        .head()
        .child_refs(&[a])
        .done_ok(0, 1, 0));
    assert_eq!(got.end.outcome.result, AttemptResult::Done);
    assert_eq!(got.end.outcome.bytes_read, 8);
    assert_eq!(got.end.children[0].object.data, a);

    // child_data 里的 read 帧的载荷同样计入累计输出：它自己越过 max_output 就是 output_limit（分配之后读载荷之前判定）。
    let prefix: Script = Script::default().child(0, a).data(&a[..4]).read(0, 4);
    let through_read: u64 = sent_frames(&prefix.0)
        .iter()
        .filter(|(kind, _)| *kind != FrameKind::Data)
        .map(|(_, payload)| payload.len() as u64)
        .sum();
    let setup = Setup {
        limits: TaskLimits {
            max_output: through_read - 1,
            ..limits()
        },
        ..Setup::default()
    };
    let got = run_with(prefix, setup);
    assert_failed(&got, Reason::OutputLimit);
    assert_eq!(sent_frames(&got.sent).len(), 1, "没有答复");
}

#[test]
fn sbx_006_done_statuses_map_to_attempt_results_and_discard_partial_output() {
    let a: &[u8] = b"kid";
    let cases = [
        ("unsupported", AttemptResult::Unsupported, None),
        ("password_required", AttemptResult::Blocked, None),
        ("failed", AttemptResult::Failed, Some(Reason::ParseError)),
        // worker 判定的炸弹特征（D62 第 2 点）：同样丢弃，原因记 archive_limit。
        (
            "archive_limit",
            AttemptResult::Failed,
            Some(Reason::ArchiveLimit),
        ),
    ];
    for (status, result, why) in cases {
        let mut script = Script::default().child(0, a).data(a).head().blocks(0, 1);
        // password_required 与 ok 一样要求 ir-head、子文件与 ir-refs 一一对应（切片 5，sandbox.md 第 8.4 节）
        let keeps = status == "password_required";
        if keeps {
            script = script.child_refs(&[a]);
        }
        let run = run(script.done(status, 1, 1, 0));
        assert_eq!(run.end.outcome.result, result, "{status}");
        assert_eq!(reason(&run), why, "{status}");
        if keeps {
            // 加密的文件：已发出的 IR 与未加密成员的子文件留给提交路径（D63 第 3 点），随结果一起丢弃
            assert_eq!(run.end.children.len(), 1, "{status}");
            assert_eq!(run.live.get(), 1, "{status}");
            assert!(run.sink.finished, "{status}");
            assert!(run.end.outcome.parser.is_some(), "{status}");
        } else {
            assert!(run.end.children.is_empty(), "{status}：子文件丢弃");
            assert_eq!(run.live.get(), 0);
            assert!(!run.sink.finished);
            assert_eq!(run.end.outcome.parser, None);
        }
    }
    // 改派：在 working 且没有 child 时允许（取过数也可以）。
    let script = Script::default().read(0, 4).json(
        FrameKind::Done,
        json!({ "status": "redirect", "redirect_to": "pdf" }),
    );
    let run = run(script);
    assert_eq!(run.end.outcome.result, AttemptResult::Redirected);
    assert_eq!(run.end.redirect_to, Some(MagicFamily::Pdf));
    assert_eq!(reason(&run), None);
}

#[test]
fn sbx_006_truncation_quality_and_omissions_reach_the_attempt_outcome() {
    let script = Script::default().head().blocks(0, 1).json(
        FrameKind::Done,
        json!({ "status": "ok", "quality": ["truncated"],
                "stats": { "blocks": 1, "children": 0, "external_refs": 0, "omitted_blocks": 7,
                           "omitted_children": 2, "omitted_bytes": 9, "truncated_texts": 1 },
                "warnings": { "truncated": 3, "nul_removed": 4, "external_refs": 0, "hidden_content": 5 } }),
    );
    let run = run(script);
    let outcome = &run.end.outcome;
    assert_eq!(outcome.result, AttemptResult::Done);
    assert!(outcome.truncated);
    assert_eq!((outcome.omitted_blocks, outcome.omitted_children), (7, 2));
    let warnings = outcome.warnings.expect("告警进尝试记录");
    assert_eq!(
        (
            warnings.truncated,
            warnings.nul_removed,
            warnings.hidden_content
        ),
        (3, 4, 5)
    );
}

// ======================================================================
// 状态机：每条非法迁移
// ======================================================================

#[test]
fn sbx_006_every_frame_not_allowed_in_the_current_state_is_a_protocol_violation() {
    let a: &[u8] = b"x";
    let cases: Vec<(&str, Script)> = vec![
        (
            "working: ir-blocks 先于 ir-head",
            Script::default().blocks(0, 1),
        ),
        (
            "working: ir-refs 先于 ir-head",
            Script::default().ext_refs(1),
        ),
        (
            "working: 数据帧不在 child 之后",
            Script::default().data(b"x"),
        ),
        (
            "working: 重复的 hello",
            Script::default().json(FrameKind::Hello, json!({})),
        ),
        (
            "working: worker 发 task",
            Script::default().json(FrameKind::Task, json!({})),
        ),
        (
            "working: worker 发 probe",
            Script::default().json(FrameKind::Probe, json!({})),
        ),
        (
            "working: 处理任务的种类发 probe-result",
            Script::default().json(FrameKind::ProbeResult, json!({ "results": ["opened"] })),
        ),
        (
            "working: done ok 而没有 ir-head",
            Script::default().done_ok(0, 0, 0),
        ),
        ("emitting: 第二个 ir-head", Script::default().head().head()),
        ("emitting: 数据帧", Script::default().head().data(b"x")),
        (
            "emitting: hello",
            Script::default().head().json(FrameKind::Hello, json!({})),
        ),
        (
            "refs: ir-blocks",
            Script::default().head().ext_refs(1).blocks(0, 1),
        ),
        ("refs: ir-head", Script::default().head().ext_refs(1).head()),
        (
            "refs: child",
            Script::default().head().ext_refs(0).child(0, a),
        ),
        (
            "refs: 数据帧",
            Script::default().head().ext_refs(0).data(b"x"),
        ),
        (
            "child_data: 数据没传完就来别的帧",
            Script::default().child(0, b"abc").data(b"a").head(),
        ),
        (
            "child_data: 数据帧超出声明",
            Script::default().child(0, b"abc").data(b"abcd"),
        ),
        (
            "child_data: 两个数据帧合计超出声明",
            Script::default().child(0, b"abc").data(b"ab").data(b"cd"),
        ),
        ("child: 编号不从 0 开始", Script::default().child(1, a)),
        (
            "child: 编号重复",
            Script::default().child(0, a).data(a).child(0, a),
        ),
        (
            "redirect: 在 ir-head 之后（输出之后改派）",
            Script::default().head().json(
                FrameKind::Done,
                json!({ "status": "redirect", "redirect_to": "zip" }),
            ),
        ),
        (
            "redirect: 在 child 之后",
            Script::default().child(0, a).data(a).json(
                FrameKind::Done,
                json!({ "status": "redirect", "redirect_to": "zip" }),
            ),
        ),
    ];
    for (name, script) in cases {
        let run = run(script);
        assert_failed(&run, Reason::ProtocolViolation);
        assert_eq!(run.end.ending, Ending::Failed, "{name}");
    }
}

#[test]
fn sbx_006_frames_after_done_turn_the_task_into_a_protocol_violation() {
    let a: &[u8] = b"kid";
    for trailing in [
        Script::default().done_ok(0, 0, 0).0,
        Script::default().read(0, 1).0,
        vec![0u8],
        vec![1, 0, 0],
    ] {
        let script = Script::default()
            .child(0, a)
            .data(a)
            .head()
            .child_refs(&[a])
            .done_ok(0, 1, 0)
            .bytes(&trailing);
        let run = run(script);
        assert_eq!(run.after, AfterClose::Trailing);
        assert_eq!(run.end.outcome.result, AttemptResult::Failed);
        assert_eq!(reason(&run), Some(Reason::ProtocolViolation));
        assert!(run.end.children.is_empty());
        assert_eq!(run.live.get(), 0);
    }
}

#[test]
fn sbx_006_ir_frames_out_of_order_or_repeated() {
    // ir-blocks 的 first 不连续（重复发同一批）：IR 内容不合 Schema。
    let run = run(Script::default().head().blocks(0, 2).blocks(0, 2));
    assert_failed(&run, Reason::SchemaInvalid);
    let run = run_with(
        Script::default().head().blocks(0, 2).blocks(3, 1),
        Setup::default(),
    );
    assert_failed(&run, Reason::SchemaInvalid);
    // 子文件引用重复发：比 child 帧多。
    let a: &[u8] = b"kid";
    let run = run_with(
        Script::default()
            .child(0, a)
            .data(a)
            .head()
            .child_refs(&[a])
            .child_refs(&[a]),
        Setup::default(),
    );
    assert_failed(&run, Reason::SchemaInvalid);
}

#[test]
fn sbx_006_stats_that_disagree_with_core_counts_are_rejected() {
    for (blocks, children, external) in [(3, 0, 1), (2, 1, 1), (2, 0, 0)] {
        let script = Script::default()
            .head()
            .blocks(0, 2)
            .ext_refs(1)
            .done_ok(blocks, children, external);
        assert_failed(&run(script), Reason::ProtocolViolation);
    }
}

#[test]
fn sbx_006_stdout_ending_before_done_is_reported_for_the_caller_to_classify() {
    // 干净结束：暂记协议违规，调用方按退出方式改判 crashed 等。
    let run_closed = run(Script::default().head());
    assert_eq!(run_closed.end.ending, Ending::Closed);
    assert_eq!(reason(&run_closed), Some(Reason::ProtocolViolation));
    // 半帧。
    let mut cut = Script::default().head().blocks(0, 1).0;
    cut.truncate(cut.len() - 3);
    let run_cut = run(Script(cut));
    assert_eq!(run_cut.end.ending, Ending::Closed);
    // 子文件数据传到一半。
    let run_child = run(Script::default().child(0, b"abcdef").data(b"abc"));
    assert_eq!(run_child.end.ending, Ending::Closed);
    assert_eq!(run_child.live.get(), 0);
}

// ======================================================================
// 取数
// ======================================================================

#[test]
fn sbx_006_read_requests_are_bounds_checked_without_overflow() {
    let len = INPUT.len() as u64;
    // 恰好读到末尾合格。
    let ok = run(Script::default().read(len - 16, 16).head().done_ok(0, 0, 0));
    assert_eq!(ok.end.outcome.result, AttemptResult::Done);
    let bad = [
        (0, 0, "长度为 0"),
        (0, 17, "超过单次上限 max_read"),
        (0, u64::from(MAX_READ_BYTES) + 1, "超过 1 MiB"),
        (len - 15, 16, "越过末尾一个字节"),
        (len, 1, "起点在末尾"),
        (u64::MAX, 1, "offset + len 溢出"),
        (u64::MAX - 3, 8, "offset + len 溢出"),
    ];
    for (offset, request, name) in bad {
        let run = run(Script::default().read(offset, request));
        assert_failed(&run, Reason::ProtocolViolation);
        let frames = sent_frames(&run.sent);
        assert_eq!(frames.len(), 1, "{name}：只发了 task，没有答复数据");
    }
    // len 写成超出 u32 的数、未知字段：控制帧不合 Schema。
    let huge =
        run(Script::default().json(FrameKind::Read, json!({ "offset": 0, "len": 1u64 << 32 })));
    assert_failed(&huge, Reason::ProtocolViolation);
    let extra =
        run(Script::default().json(FrameKind::Read, json!({ "offset": 0, "len": 1, "x": 1 })));
    assert_failed(&extra, Reason::ProtocolViolation);
}

#[test]
fn sbx_005_read_quota_is_charged_by_decrypted_blocks_and_enforced_before_delivery() {
    // 配额 64 字节 = 8 块。每次读 16 字节、跨 3 块（起点不对齐）计 24 字节：两次 48，第三次 72 超额。
    let script = Script::default().read(4, 16).read(4, 16).read(4, 16);
    let run = run(script);
    assert_failed(&run, Reason::ProtocolViolation);
    assert_eq!(run.end.outcome.read_charged, 72);
    let data_frames = sent_frames(&run.sent).len() - 1;
    assert_eq!(data_frames, 2, "超额的那一次不交出数据");
    // 恰好用完配额合格。
    let exact = Setup {
        limits: TaskLimits {
            read_quota: 48,
            ..limits()
        },
        ..Setup::default()
    };
    let ok = run_with(
        Script::default()
            .read(4, 16)
            .read(4, 16)
            .head()
            .done_ok(0, 0, 0),
        exact,
    );
    assert_eq!(ok.end.outcome.result, AttemptResult::Done);
    assert_eq!(ok.end.outcome.read_charged, 48);
}

#[test]
fn sbx_006_read_failures_of_the_object_map_to_integrity_and_locked() {
    for (error, expected) in [
        (VaultError::Integrity, Reason::Integrity),
        (VaultError::Missing, Reason::Integrity),
        (VaultError::Locked, Reason::Locked),
        (
            VaultError::Io {
                kind: std::io::ErrorKind::Other,
                os_code: None,
            },
            Reason::Internal,
        ),
    ] {
        let setup = Setup {
            input_fail: Some(error),
            ..Setup::default()
        };
        let run = run_with(Script::default().read(0, 4), setup);
        assert_failed(&run, expected);
        assert_eq!(sent_frames(&run.sent).len(), 1, "认证失败时不回数据");
    }
}

// ======================================================================
// 子文件
// ======================================================================

#[test]
fn sbx_006_child_budget_space_and_verification() {
    let a: &[u8] = b"abc";
    // 非容器类种类发 child：协议违规。
    let non_container = Setup {
        container: false,
        ..Setup::default()
    };
    assert_failed(
        &run_with(Script::default().child(0, a).data(a), non_container),
        Reason::ProtocolViolation,
    );
    // 超过单任务的子文件数（max_children = 2）。
    let three = Script::default()
        .child(0, a)
        .data(a)
        .child(1, a)
        .data(a)
        .child(2, a)
        .data(a);
    assert_failed(&run(three), Reason::ArchiveLimit);
    // 层数为 8 的容器任务：max_children = 0。
    let depth_eight = Setup {
        limits: TaskLimits {
            max_children: 0,
            ..limits()
        },
        ..Setup::default()
    };
    assert_failed(
        &run_with(Script::default().child(0, a).data(a), depth_eight),
        Reason::ArchiveLimit,
    );
    // 超过整棵树剩余的字节额度（max_child_bytes = 100）：按声明的 size 在收数据之前判定。
    let big = vec![7u8; 60];
    let over = Script::default().child(0, &big).data(&big).child(1, &big);
    assert_failed(&run(over), Reason::ArchiveLimit);
    let declared_huge = Script::default().json(
        FrameKind::Child,
        json!({ "index": 0, "size": u64::MAX, "sha256": sha_of(a) }),
    );
    assert_failed(&run(declared_huge), Reason::ArchiveLimit);
    // 空间不足、写满。
    let no_space = Setup {
        stager: MemStager {
            no_space: true,
            ..MemStager::default()
        },
        ..Setup::default()
    };
    assert_failed(
        &run_with(Script::default().child(0, a).data(a), no_space),
        Reason::InsufficientSpace,
    );
    let full = Setup {
        stager: MemStager {
            storage_full: true,
            ..MemStager::default()
        },
        ..Setup::default()
    };
    assert_failed(
        &run_with(Script::default().child(0, a).data(a), full),
        Reason::InsufficientSpace,
    );
    // 暂存报告读源失败（SourceRead）而数据流没有记下原因：同样是协议违规（与轨道 B 的约定一致）。
    let source_read = Setup {
        stager: MemStager {
            source_read: true,
            ..MemStager::default()
        },
        ..Setup::default()
    };
    assert_failed(
        &run_with(Script::default().child(0, a).data(a), source_read),
        Reason::ProtocolViolation,
    );
    // 哈希与声明不符。
    let mismatch = Script::default()
        .json(
            FrameKind::Child,
            json!({ "index": 0, "size": 3, "sha256": sha_of(b"xyz") }),
        )
        .data(a);
    assert_failed(&run(mismatch), Reason::ProtocolViolation);
    // 哈希格式不对（大写）。
    let upper = Script::default()
        .json(
            FrameKind::Child,
            json!({ "index": 0, "size": 3, "sha256": sha_of(a).to_uppercase() }),
        )
        .data(a);
    assert_failed(&run(upper), Reason::ProtocolViolation);
    // 先暂存成功一个，第二个失败：第一个也丢弃。
    let second_fails = Script::default()
        .child(0, a)
        .data(a)
        .child(1, a)
        .data(b"abd");
    assert_failed(&run(second_fails), Reason::ProtocolViolation);
}

// ======================================================================
// 累计输出与 IR 限额
// ======================================================================

#[test]
fn sbx_005_cumulative_output_limit_is_checked_before_reading_the_payload() {
    let setup = Setup {
        limits: TaskLimits {
            max_output: 400,
            ..limits()
        },
        ..Setup::default()
    };
    let big_block = json!({ "first": 0, "blocks": [{ "kind": { "type": "paragraph" }, "text": "x".repeat(600) }] });
    let run = run_with(
        Script::default()
            .head()
            .json(FrameKind::IrBlocks, big_block),
        setup,
    );
    assert_failed(&run, Reason::OutputLimit);
    assert!(run.largest_alloc < 600, "超出累计输出的帧不分配");
    // 单帧超过 max_frame：帧层协议违规。
    let small_frame = Setup {
        limits: TaskLimits {
            max_frame: 128,
            ..limits()
        },
        ..Setup::default()
    };
    let run = run_with(Script::default().head(), small_frame);
    assert_failed(&run, Reason::ProtocolViolation);
    assert_eq!(run.largest_alloc, 0);
}

// ======================================================================
// hello 与 probe
// ======================================================================

fn test_kind() -> WorkerKind {
    WorkerKind::Test(TestKind::new("test_echo").unwrap())
}

fn hello_value() -> Value {
    json!({ "protocol": 1, "worker_kind": "test_echo", "worker_version": "0.1.0", "locked": true,
            "self_applied": [], "landlock_abi": 0, "net_check": "afd_endpoint_denied" })
}

fn receive(script: Script) -> Result<clairmap_contracts::worker::Hello, HelloFailure> {
    let kind = test_kind();
    let expect = HelloExpect {
        kind: &kind,
        version: "0.1.0",
        platform: Platform::Windows,
    };
    let mut reader = FrameReader::new(Cursor::new(script.0));
    let result = receive_hello(&mut reader, &expect);
    assert!(reader.largest_alloc() <= HELLO_MAX_BYTES as usize);
    result
}

#[test]
fn sbx_006_hello_must_be_the_first_frame_and_well_formed() {
    assert!(receive(Script::default().json(FrameKind::Hello, hello_value())).is_ok());
    assert_eq!(receive(Script::default()), Err(HelloFailure::Closed));
    let mut cut = Script::default().json(FrameKind::Hello, hello_value()).0;
    cut.truncate(10);
    assert_eq!(receive(Script(cut)), Err(HelloFailure::Closed));
    // hello 之前的任何帧。
    for kind in [
        FrameKind::Read,
        FrameKind::Done,
        FrameKind::Data,
        FrameKind::IrHead,
    ] {
        assert_eq!(
            receive(Script::default().json(kind, hello_value())),
            Err(HelloFailure::Rejected(HelloReject::Malformed))
        );
    }
    // 超过 64 KiB 的 hello：不分配。
    let huge = Script::default()
        .bytes(&(HELLO_MAX_BYTES + 1).to_le_bytes())
        .bytes(&[0x01]);
    assert_eq!(
        receive(huge),
        Err(HelloFailure::Rejected(HelloReject::Malformed))
    );
    // 版本、种类、锁死。
    let mut wrong = hello_value();
    wrong["protocol"] = json!(2);
    assert_eq!(
        receive(Script::default().json(FrameKind::Hello, wrong)),
        Err(HelloFailure::Rejected(HelloReject::Protocol))
    );
    let mut unlocked = hello_value();
    unlocked["locked"] = json!(false);
    assert_eq!(
        receive(Script::default().json(FrameKind::Hello, unlocked)),
        Err(HelloFailure::Rejected(HelloReject::NotLocked))
    );
}

fn probe(script: Script, roots: &[String]) -> (Result<Vec<RootAccess>, ProbeFailure>, Vec<u8>) {
    let mut reader = FrameReader::new(Cursor::new(script.0));
    let mut writer = FrameWriter::new(Vec::new());
    let result = run_probe(&mut reader, &mut writer, roots);
    (result, writer.into_inner())
}

#[test]
fn sbx_006_probe_result_must_answer_every_root_exactly_once() {
    let roots = vec!["C:\\".to_string(), "E:\\".to_string()];
    let answer = |results: Value| {
        Script::default().json(FrameKind::ProbeResult, json!({ "results": results }))
    };
    let (ok, sent) = probe(answer(json!(["denied", "opened"])), &roots);
    assert_eq!(ok, Ok(vec![RootAccess::Denied, RootAccess::Opened]));
    assert_eq!(sent_frames(&sent)[0].0, FrameKind::Probe);
    // 项数不符。
    assert_eq!(
        probe(answer(json!(["denied"])), &roots).0,
        Err(ProbeFailure::Violation)
    );
    assert_eq!(
        probe(answer(json!(["denied", "opened", "absent"])), &roots).0,
        Err(ProbeFailure::Violation)
    );
    // 别的帧、未知取值、未知字段、提前结束。
    assert_eq!(
        probe(Script::default().done_ok(0, 0, 0), &roots).0,
        Err(ProbeFailure::Violation)
    );
    assert_eq!(
        probe(answer(json!(["maybe", "opened"])), &roots).0,
        Err(ProbeFailure::Violation)
    );
    assert_eq!(
        probe(
            Script::default().json(
                FrameKind::ProbeResult,
                json!({ "results": ["denied", "opened"], "paths": [] })
            ),
            &roots
        )
        .0,
        Err(ProbeFailure::Violation)
    );
    assert_eq!(
        probe(Script::default(), &roots).0,
        Err(ProbeFailure::Closed)
    );
    // 核心自己的根清单不合规：不发 probe。
    let (bad, sent) = probe(answer(json!([])), &[]);
    assert_eq!(bad, Err(ProbeFailure::BadRoots));
    assert!(sent.is_empty());
    let too_many: Vec<String> = (0..257).map(|n| format!("R{n}:\\")).collect();
    assert_eq!(
        probe(answer(json!([])), &too_many).0,
        Err(ProbeFailure::BadRoots)
    );
}

// ======================================================================
// 规范第 16.1 节“协议”一行，逐条一个测试
// ======================================================================

#[test]
fn sbx_006_protocol_16_1_four_gib_length_header_is_not_allocated() {
    let run = run(Script::default()
        .bytes(&[0xFF, 0xFF, 0xFF, 0xFF, 0x07])
        .bytes(b"{}"));
    assert_failed(&run, Reason::ProtocolViolation);
    assert_eq!(run.largest_alloc, 0);
}

#[test]
fn sbx_006_protocol_16_1_unknown_frame_type() {
    let run = run(Script::default().bytes(&[1, 0, 0, 0, 0x0E, b'x']));
    assert_failed(&run, Reason::ProtocolViolation);
}

#[test]
fn sbx_006_protocol_16_1_unknown_field() {
    // 控制帧：协议违规；IR 帧：不合 Schema（规范第 8.9、11.2 节）。
    let read =
        run(Script::default().json(FrameKind::Read, json!({ "offset": 0, "len": 1, "ext": 0 })));
    assert_failed(&read, Reason::ProtocolViolation);
    let done =
        run(Script::default().json(FrameKind::Done, json!({ "status": "failed", "why": "x" })));
    assert_failed(&done, Reason::ProtocolViolation);
    let mut head = head_json();
    head["note"] = json!("x");
    assert_failed(
        &run(Script::default().json(FrameKind::IrHead, head)),
        Reason::SchemaInvalid,
    );
    let blocks =
        json!({ "first": 0, "blocks": [{ "kind": { "type": "paragraph" }, "style": "bold" }] });
    assert_failed(
        &run(Script::default().head().json(FrameKind::IrBlocks, blocks)),
        Reason::SchemaInvalid,
    );
}

#[test]
fn sbx_006_protocol_16_1_frames_not_allowed_in_each_state() {
    // 详表见 every_frame_not_allowed_in_the_current_state；这里覆盖 starting 与 probing 两个状态。
    let kind = test_kind();
    let expect = HelloExpect {
        kind: &kind,
        version: "0.1.0",
        platform: Platform::Windows,
    };
    let mut reader = FrameReader::new(Cursor::new(Script::default().read(0, 1).0));
    assert_eq!(
        receive_hello(&mut reader, &expect),
        Err(HelloFailure::Rejected(HelloReject::Malformed))
    );
    let roots = vec!["C:\\".to_string()];
    assert_eq!(
        probe(Script::default().read(0, 1), &roots).0,
        Err(ProbeFailure::Violation)
    );
}

#[test]
fn sbx_006_protocol_16_1_out_of_range_and_overflowing_reads() {
    assert_failed(
        &run(Script::default().read(INPUT.len() as u64, 1)),
        Reason::ProtocolViolation,
    );
    assert_failed(
        &run(Script::default().read(u64::MAX, 2)),
        Reason::ProtocolViolation,
    );
}

#[test]
fn sbx_006_protocol_16_1_read_over_quota() {
    let setup = Setup {
        limits: TaskLimits {
            read_quota: 8,
            ..limits()
        },
        ..Setup::default()
    };
    assert_failed(
        &run_with(Script::default().read(0, 9), setup),
        Reason::ProtocolViolation,
    );
}

#[test]
fn sbx_006_protocol_16_1_frames_after_done() {
    let run = run(Script::default().head().done_ok(0, 0, 0).head());
    assert_eq!(run.after, AfterClose::Trailing);
    assert_eq!(reason(&run), Some(Reason::ProtocolViolation));
}

// REQ: PRS-006（password_required 的规则：要求 ir-head，可带候选口令的下标；不带哈希的 child 由核心边收边算，ADR-0036 D63、D65）
#[test]
fn sbx_006_password_required_keeps_ir_and_reports_the_password_index() {
    let a: &[u8] = b"kid";
    // 没有 ir-head 就以 password_required 结束：与 ok 一样是协议违规
    let bare = Script::default().done("password_required", 0, 0, 0);
    assert_failed(&run(bare), Reason::ProtocolViolation);
    // 子文件与 ir-refs 不一一对应：内容层拒收
    let unmatched = Script::default()
        .child(0, a)
        .data(a)
        .head()
        .done("password_required", 0, 1, 0);
    assert_failed(&run(unmatched), Reason::SchemaInvalid);
    // 候选口令的下标越界（口令本是空的）：协议违规
    let out_of_range = Script::default()
        .head()
        .done_with_password("password_required", 0);
    assert_failed(&run(out_of_range), Reason::ProtocolViolation);
    // `unsupported` 不可以带下标
    let misplaced = Script::default().done_with_password("unsupported", 0);
    assert_failed(&run(misplaced), Reason::ProtocolViolation);
    // 带着候选口令启动：下标落在范围内就通过，并随结果交给调用方去给口令本记成功
    let with_password = || Setup {
        passwords: vec![zeroize::Zeroizing::new("first".to_string())],
        ..Setup::default()
    };
    let matched = Script::default()
        .head()
        .done_with_password("password_required", 0);
    let kept = run_with(matched, with_password());
    assert_eq!(
        kept.end.outcome.result,
        AttemptResult::Blocked,
        "{:?}",
        reason(&kept)
    );
    assert_eq!(kept.end.password_index, Some(0));
    assert!(reason(&kept).is_none());
    // task 帧里带了候选口令（只有核心与 worker 之间的这一帧，不进日志）
    let sent = sent_frames(&kept.sent);
    assert_eq!(sent[0].0, FrameKind::Task);
    let task: Value = serde_json::from_slice(&sent[0].1).expect("task");
    assert_eq!(task["passwords"], json!(["first"]));
    drop(kept);
    // `ok` 带下标同样通过
    let opened = Script::default().head().done_with_password("ok", 0);
    let solved = run_with(opened, with_password());
    assert_eq!(
        solved.end.outcome.result,
        AttemptResult::Done,
        "{:?}",
        reason(&solved)
    );
    assert_eq!(solved.end.password_index, Some(0));
    // 不带哈希的 child：核心边收边算，重算的哈希就是引用里的哈希
    let anonymous = Script::default()
        .child_without_hash(0, a)
        .data(a)
        .head()
        .child_refs(&[a])
        .done_ok(0, 1, 0);
    let staged = run(anonymous);
    assert_eq!(
        staged.end.outcome.result,
        AttemptResult::Done,
        "{:?}",
        reason(&staged)
    );
    assert_eq!(staged.end.children.len(), 1);
    assert_eq!(hex_lower(&staged.end.children[0].sha256), sha_of(a));
    assert_eq!(staged.end.children[0].size, a.len() as u64);
    assert_eq!(staged.sink.child_refs, 1);
}

// REQ: SBX-006（不带哈希的子文件：核心边收边算；引用里与重算结果不符的哈希或大小一律拒收，ADR-0036 D61 第 4 点）
#[test]
fn sbx_006_a_hashless_child_whose_reference_lies_is_rejected() {
    let a: &[u8] = b"kid";
    // 引用里写的是另一份内容的哈希：与核心重算的不符（内容层拒收，暂存全部丢弃）
    let lied = Script::default()
        .child_without_hash(0, a)
        .data(a)
        .head()
        .child_refs(&[b"other"])
        .done_ok(0, 1, 0);
    assert_failed(&run(lied), Reason::SchemaInvalid);
    // 引用里的哈希形状不对（不是 64 位十六进制）：内容层拒收
    let malformed = Script::default()
        .child_without_hash(0, a)
        .data(a)
        .head()
        .json(
            FrameKind::IrRefs,
            json!({ "children": [{ "name": "m", "sha256": "zz", "size": 3, "relation": "archive_member" }] }),
        )
        .done_ok(0, 1, 0);
    assert_failed(&run(malformed), Reason::SchemaInvalid);
    // 长度对不上：核心按 `child` 帧声明的长度收，引用里的大小是另一份
    let wrong_size = Script::default()
        .child_without_hash(0, a)
        .data(a)
        .head()
        .json(
            FrameKind::IrRefs,
            json!({ "children": [{ "name": "m", "sha256": sha_of(a), "size": 4, "relation": "archive_member" }] }),
        )
        .done_ok(0, 1, 0);
    assert_failed(&run(wrong_size), Reason::SchemaInvalid);
}

#[test]
fn sbx_006_protocol_16_1_child_hash_mismatch() {
    let script = Script::default()
        .json(
            FrameKind::Child,
            json!({ "index": 0, "size": 3, "sha256": sha_of(b"abc") }),
        )
        .data(b"abd");
    assert_failed(&run(script), Reason::ProtocolViolation);
}

#[test]
fn sbx_006_protocol_16_1_child_from_a_non_container_kind() {
    let setup = Setup {
        container: false,
        ..Setup::default()
    };
    assert_failed(
        &run_with(Script::default().child(0, b"a").data(b"a"), setup),
        Reason::ProtocolViolation,
    );
}

#[test]
fn sbx_006_protocol_16_1_child_over_budget() {
    let big = vec![1u8; 101];
    assert_failed(
        &run(Script::default().child(0, &big).data(&big)),
        Reason::ArchiveLimit,
    );
}

#[test]
fn sbx_006_protocol_16_1_oversized_ir() {
    // 超过块数上限（100）。
    let run = run(Script::default().head().blocks(0, 60).blocks(60, 41));
    assert_failed(&run, Reason::SchemaInvalid);
    // 超过外部引用数上限（10）。
    let refs = run_with(
        Script::default().head().ext_refs(6).ext_refs(5),
        Setup::default(),
    );
    assert_failed(&refs, Reason::SchemaInvalid);
}

#[test]
fn sbx_006_protocol_16_1_identity_fields_of_another_document() {
    let mut head = head_json();
    head["sha256"] = json!(sha_of(b"another document"));
    assert_failed(
        &run(Script::default().json(FrameKind::IrHead, head)),
        Reason::ProtocolViolation,
    );
    let mut head = head_json();
    head["size"] = json!(INPUT.len() + 1);
    assert_failed(
        &run(Script::default().json(FrameKind::IrHead, head)),
        Reason::ProtocolViolation,
    );
}

#[test]
fn sbx_006_protocol_16_1_parent_forward_reference() {
    let blocks = json!({ "first": 0, "blocks": [{ "kind": { "type": "paragraph" }, "parent": 1 },
                                                { "kind": { "type": "paragraph" } }] });
    assert_failed(
        &run(Script::default().head().json(FrameKind::IrBlocks, blocks)),
        Reason::SchemaInvalid,
    );
}

#[test]
fn sbx_006_protocol_16_1_redirect_after_output() {
    let script = Script::default().head().blocks(0, 1).json(
        FrameKind::Done,
        json!({ "status": "redirect", "redirect_to": "zip",
                                       "stats": { "blocks": 1, "children": 0, "external_refs": 0,
                                                  "omitted_blocks": 0, "omitted_children": 0,
                                                  "omitted_bytes": 0, "truncated_texts": 0 } }),
    );
    assert_failed(&run(script), Reason::ProtocolViolation);
}

#[test]
fn sbx_006_protocol_16_1_second_redirect_is_reported_for_the_consumer_loop() {
    // “每个任务至多改派 1 次；改派后的 worker 再发 redirect，任务记 unsupported”（规范第 7.5 节）由消费循环判定
    // （mod.rs 的 `Completion::redirect_to` 约定）：会话如实报告改派与魔数族，不自行改判。
    let run = run(Script::default().json(
        FrameKind::Done,
        json!({ "status": "redirect", "redirect_to": "ole" }),
    ));
    assert_eq!(run.end.outcome.result, AttemptResult::Redirected);
    assert_eq!(run.end.redirect_to, Some(MagicFamily::Ole));
    // redirect 而不给魔数族：协议违规。
    assert_failed(
        &run_with(
            Script::default().json(FrameKind::Done, json!({ "status": "redirect" })),
            Setup::default(),
        ),
        Reason::ProtocolViolation,
    );
}

#[test]
fn sbx_006_protocol_16_1_probe_result_from_a_task_kind() {
    let script = Script::default().json(FrameKind::ProbeResult, json!({ "results": ["opened"] }));
    assert_failed(&run(script), Reason::ProtocolViolation);
}

#[test]
fn sbx_006_protocol_16_1_probe_result_with_wrong_count() {
    let roots = vec!["C:\\".to_string()];
    let script = Script::default().json(
        FrameKind::ProbeResult,
        json!({ "results": ["denied", "denied"] }),
    );
    assert_eq!(probe(script, &roots).0, Err(ProbeFailure::Violation));
}

// ======================================================================
// 不可信字节不进错误与记录
// ======================================================================

#[test]
fn sec_006_worker_bytes_never_reach_the_outcome_or_its_debug_output() {
    // REQ: LOG-004
    let canary = "CANARY-SECRET-91c2";
    let scripts = vec![
        Script::default().json(FrameKind::Read, json!({ "offset": 0, "len": 1, canary: 1 })),
        Script::default().head().json(
            FrameKind::IrBlocks,
            json!({ "first": 0, "blocks": [{ "kind": { "type": "paragraph" }, "text": canary }] }),
        ).done_ok(1, 0, 0),
        Script::default().bytes(canary.as_bytes()),
        Script::default().head().json(FrameKind::Done, json!({ "status": canary })),
    ];
    for script in scripts {
        let run = run(script);
        let shown = format!("{:?} {:?} {:?}", run.end.outcome, run.end.ending, run.after);
        assert!(!shown.contains(canary), "{shown}");
    }
}

// ======================================================================
// 模糊测试（ARC-011 的切片 3 部分）
// ======================================================================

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
}

/// 一次会话必以确定的结果结束：要么 worker 自己给出的非失败结局，要么失败且带原因。
fn assert_definite(run: &Run, max_frame: u32) {
    let outcome = &run.end.outcome;
    match outcome.result {
        AttemptResult::Failed => assert!(outcome.reason.is_some(), "失败必须带原因"),
        AttemptResult::Done
        | AttemptResult::Unsupported
        | AttemptResult::Blocked
        | AttemptResult::Redirected => {}
        AttemptResult::Interrupted => panic!("会话不会产生 interrupted"),
    }
    if outcome.result != AttemptResult::Done {
        assert!(run.end.children.is_empty());
        assert_eq!(run.live.get(), 0);
    }
    assert!(
        run.largest_alloc <= max_frame as usize,
        "分配不超过单帧上限"
    );
}

fn valid_transcript() -> Script {
    let a: &[u8] = b"child-a";
    Script::default()
        .read(0, 16)
        .child(0, a)
        .data(&a[..3])
        .data(&a[3..])
        .head()
        .blocks(0, 3)
        .json(
            FrameKind::IrBlocks,
            json!({ "first": 3, "blocks": [{ "kind": { "type": "text_line" }, "parent": 1,
                                             "locator": { "line_start": 1, "bbox": { "x": 0.5, "y": 1, "width": 2, "height": 3, "unit": "px" } } }] }),
        )
        .child_refs(&[a])
        .ext_refs(2)
        .read(20, 16)
        .done_ok(4, 1, 2)
}

#[test]
fn arc_011_task_session_survives_arbitrary_byte_streams() {
    let mut rng = Rng::new(0xC0FF_EE11);
    let max_frame = 4096;
    for _ in 0..2000 {
        let len = rng.below(256) as usize;
        let mut stream: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
        // 大约一半的轮次让第一个帧头看起来合格（小长度、已知类型），把随机字节送进载荷与 JSON 路径。
        if rng.below(2) == 0 && stream.len() >= 5 {
            let payload = (rng.below(64) as u32).to_le_bytes();
            stream[..4].copy_from_slice(&payload);
            stream[4] = 1 + rng.below(11) as u8;
        }
        let setup = Setup {
            limits: TaskLimits {
                max_frame,
                ..limits()
            },
            ..Setup::default()
        };
        let run = run_with(Script(stream), setup);
        assert_definite(&run, max_frame);
    }
}

#[test]
fn arc_011_task_session_survives_mutations_of_a_valid_transcript() {
    let base = valid_transcript();
    // 原样必须成功（保证变异是从合法会话出发的）。
    let clean = run(base.clone());
    assert_eq!(
        clean.end.outcome.result,
        AttemptResult::Done,
        "{:?}",
        reason(&clean)
    );
    let mut rng = Rng::new(0xFACE_B00C);
    let mut outcomes = std::collections::BTreeSet::new();
    for _ in 0..3000 {
        let mut bytes = base.0.clone();
        match rng.below(5) {
            0 => {
                let at = rng.below(bytes.len() as u64) as usize;
                bytes[at] ^= 1 << rng.below(8);
            }
            1 => {
                let at = rng.below(bytes.len() as u64) as usize;
                bytes[at] = rng.next() as u8;
            }
            2 => bytes.truncate(rng.below(bytes.len() as u64) as usize),
            3 => {
                let at = rng.below(bytes.len() as u64) as usize;
                let extra: Vec<u8> = (0..rng.below(8)).map(|_| rng.next() as u8).collect();
                bytes.splice(at..at, extra);
            }
            _ => {
                let from = rng.below(bytes.len() as u64) as usize;
                let to = (from + rng.below(32) as usize).min(bytes.len());
                bytes.drain(from..to);
            }
        }
        let run = run(Script(bytes));
        assert_definite(&run, MAX_FRAME_BYTES);
        outcomes.insert(format!(
            "{:?}/{:?}",
            run.end.outcome.result, run.end.outcome.reason
        ));
    }
    // 变异确实走到了多种结局（不是全部卡在同一处）。
    assert!(outcomes.len() >= 3, "{outcomes:?}");
}

#[test]
fn arc_011_hello_and_probe_survive_arbitrary_bytes() {
    let mut rng = Rng::new(0xABCD_0123);
    let kind = test_kind();
    let expect = HelloExpect {
        kind: &kind,
        version: "0.1.0",
        platform: Platform::Linux,
    };
    let roots = vec!["/".to_string(), "/mnt/usb".to_string()];
    for _ in 0..2000 {
        let len = rng.below(200) as usize;
        let mut stream: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
        if rng.below(2) == 0 && stream.len() >= 5 {
            let payload = (rng.below(150) as u32).to_le_bytes();
            stream[..4].copy_from_slice(&payload);
            stream[4] = if rng.below(2) == 0 { 0x01 } else { 0x0B };
        }
        let mut reader = FrameReader::new(Cursor::new(stream.clone()));
        let _ = receive_hello(&mut reader, &expect);
        assert!(reader.largest_alloc() <= HELLO_MAX_BYTES as usize);
        let (result, _) = probe(Script(stream), &roots);
        if let Ok(results) = result {
            assert_eq!(results.len(), roots.len());
        }
    }
}

/// `task` 帧原样带上 OCR 设置（ADR-0037 D74 第 2 点、D75 第 3 点）；没有时不出现这个字段。
// REQ: PRS-009
#[test]
fn prs_009_task_frame_carries_ocr_settings_only_when_given() {
    let ocr = clairmap_contracts::worker::OcrSettings {
        enabled: false,
        threads: 3,
        budget_ms: 270_000,
    };
    let with_ocr = run_with(
        Script::default().head().done_ok(0, 0, 0),
        Setup {
            container: false,
            ocr: Some(ocr),
            ..Setup::default()
        },
    );
    let sent = sent_frames(&with_ocr.sent);
    assert_eq!(sent[0].0, FrameKind::Task);
    let task: Value = serde_json::from_slice(&sent[0].1).expect("task");
    assert_eq!(
        task["ocr"],
        json!({ "enabled": false, "threads": 3, "budget_ms": 270_000 })
    );
    drop(with_ocr);
    let without = run_with(Script::default().head().done_ok(0, 0, 0), Setup::default());
    let sent = sent_frames(&without.sent);
    let task: Value = serde_json::from_slice(&sent[0].1).expect("task");
    assert!(task.get("ocr").is_none(), "{task}");
}

// ======================================================================
// ocr-plan / ocr-cache（ADR-0038 D86，切片 7）
// ======================================================================

fn key(byte: u8) -> [u8; 32] {
    [byte; 32]
}

fn plan(keys: &[[u8; 32]]) -> Value {
    json!({
        "items": keys
            .iter()
            .map(|key| json!({ "key": hex_lower(key), "pixels": 100 }))
            .collect::<Vec<_>>()
    })
}

fn cached_line(text: &str) -> clairmap_contracts::worker::OcrCacheLine {
    clairmap_contracts::worker::OcrCacheLine {
        text: text.into(),
        confidence: 0.9,
        x: 1,
        y: 2,
        width: 30,
        height: 8,
    }
}

fn planner_setup() -> Setup {
    Setup {
        container: false,
        planner: Some(FakePlanner {
            cache: vec![(key(2), vec![cached_line("TEST CACHED")])],
            ..FakePlanner::default()
        }),
        ..Setup::default()
    }
}

/// 收到 `ocr-plan` 后答复 `ocr-cache`：命中的项带缓存的行，答复带每张图的续期与预算上限（按未命中数算）。
// REQ: PRS-009
#[test]
fn prs_009_ocr_plan_is_answered_with_cache_hits_and_new_budget() {
    let setup = planner_setup();
    let script = Script::default()
        .head()
        .json(FrameKind::OcrPlan, plan(&[key(1), key(2), key(3)]))
        .done_ok(0, 0, 0);
    let run = run_with(script, setup);
    assert_eq!(
        run.end.outcome.result,
        AttemptResult::Done,
        "{:?}",
        reason(&run)
    );
    let sent = sent_frames(&run.sent);
    let replies: Vec<_> = sent
        .iter()
        .filter(|(kind, _)| *kind == FrameKind::OcrCache)
        .collect();
    assert_eq!(replies.len(), 1);
    let reply: Value = serde_json::from_slice(&replies[0].1).expect("ocr-cache");
    assert_eq!(reply["per_item_ms"], json!(30_000));
    assert_eq!(reply["max_budget_ms"], json!(61_000));
    assert_eq!(reply["hits"].as_array().map(Vec::len), Some(1));
    assert_eq!(reply["hits"][0]["item"], json!(1));
    assert_eq!(reply["hits"][0]["lines"][0]["text"], json!("TEST CACHED"));
}

/// 没有打开 OCR 的任务、第二次 `ocr-plan`、`ir-refs` 之后的 `ocr-plan`、空清单、重复的键与格式不对的键都是协议违规。
// REQ: PRS-009
#[test]
fn prs_009_ocr_plan_violations() {
    // 没有 planner（任务没打开 OCR）。
    let run = run_with(
        Script::default()
            .head()
            .json(FrameKind::OcrPlan, plan(&[key(1)]))
            .done_ok(0, 0, 0),
        Setup {
            container: false,
            ..Setup::default()
        },
    );
    assert_failed(&run, Reason::ProtocolViolation);
    // 第二次。
    let run = run_with(
        Script::default()
            .json(FrameKind::OcrPlan, plan(&[key(1)]))
            .json(FrameKind::OcrPlan, plan(&[key(4)]))
            .head()
            .done_ok(0, 0, 0),
        planner_setup(),
    );
    assert_failed(&run, Reason::ProtocolViolation);
    // ir-refs 之后。
    let run = run_with(
        Script::default()
            .head()
            .json(FrameKind::IrRefs, json!({}))
            .json(FrameKind::OcrPlan, plan(&[key(1)]))
            .done_ok(0, 0, 0),
        planner_setup(),
    );
    assert_failed(&run, Reason::ProtocolViolation);
    for bad in [
        json!({ "items": [] }),
        plan(&[key(1), key(1)]),
        json!({ "items": [{ "key": "ABC", "pixels": 1 }] }),
        json!({ "items": [{ "key": hex_lower(&key(1)), "pixels": 0 }] }),
    ] {
        let run = run_with(
            Script::default()
                .head()
                .json(FrameKind::OcrPlan, bad.clone())
                .done_ok(0, 0, 0),
            planner_setup(),
        );
        assert_failed(&run, Reason::ProtocolViolation);
    }
    // ocr-cache 由核心发：worker 发它是方向不符。
    let run = run_with(
        Script::default()
            .head()
            .json(
                FrameKind::OcrCache,
                json!({ "per_item_ms": 1, "max_budget_ms": 1 }),
            )
            .done_ok(0, 0, 0),
        planner_setup(),
    );
    assert_failed(&run, Reason::ProtocolViolation);
}

fn ocr_image(key: [u8; 32], cached: bool) -> Value {
    json!({ "kind": { "type": "image", "width": 100, "height": 40, "ocr": "done",
                      "ocr_profile": clairmap_contracts::ocr::PROFILE,
                      "ocr_key": hex_lower(&key), "ocr_cached": cached } })
}

fn ocr_line(parent: u32, text: &str) -> Value {
    json!({ "kind": { "type": "text_line" }, "text": text, "parent": parent, "origin": "ocr",
            "confidence": 0.9,
            "locator": { "bbox": { "x": 1, "y": 2, "width": 30, "height": 8, "unit": "px" } } })
}

/// 识别结果边收边交（D86 第 4 点）：一张完整识别的图在下一块不是它的子块时交出；取自缓存的图不交、也不续期；最后一张在
/// `done` 时交出。每张完整识别的图续期一次（D86 第 2 点，按完成的页兑现）。
// REQ: PRS-009
#[test]
fn prs_009_recognized_images_are_handed_over_as_received_and_extend_the_deadline() {
    let setup = planner_setup();
    let blocks = vec![
        ocr_image(key(1), false),
        ocr_line(0, "TEST ONE A"),
        ocr_line(0, "TEST ONE B"),
        ocr_image(key(2), true),
        ocr_line(3, "TEST CACHED"),
        ocr_image(key(3), false),
        ocr_line(5, "TEST THREE"),
    ];
    let script = Script::default()
        .head()
        .json(FrameKind::OcrPlan, plan(&[key(1), key(2), key(3)]))
        .json(FrameKind::IrBlocks, json!({ "first": 0, "blocks": blocks }))
        .done_ok(7, 0, 0);
    let run = run_with(script, setup);
    assert_eq!(
        run.end.outcome.result,
        AttemptResult::Done,
        "{:?}",
        reason(&run)
    );
    let planner = run.planner.expect("planner");
    assert_eq!(planner.completed.get(), 2);
    let stored = planner.stored.borrow();
    assert_eq!(
        *stored,
        vec![
            (
                key(1),
                vec!["TEST ONE A".to_string(), "TEST ONE B".to_string()]
            ),
            (key(3), vec!["TEST THREE".to_string()]),
        ]
    );
}

/// 任务失败时已收齐的图照样交出（重试只做剩下的图）；没收齐的最后一张不交。
// REQ: PRS-009
#[test]
fn prs_009_images_received_before_a_failure_are_still_handed_over() {
    let setup = planner_setup();
    let blocks = vec![
        ocr_image(key(1), false),
        ocr_line(0, "TEST ONE"),
        ocr_image(key(3), false),
        ocr_line(2, "TEST PARTIAL"),
    ];
    let script = Script::default()
        .head()
        .json(FrameKind::OcrPlan, plan(&[key(1), key(3)]))
        .json(FrameKind::IrBlocks, json!({ "first": 0, "blocks": blocks }))
        .json(FrameKind::IrBlocks, json!({ "first": 9, "blocks": [] }));
    let run = run_with(script, setup);
    assert_eq!(run.end.outcome.result, AttemptResult::Failed);
    let planner = run.planner.expect("planner");
    assert_eq!(
        *planner.stored.borrow(),
        vec![(key(1), vec!["TEST ONE".to_string()])]
    );
}

// ======================================================================
// 分类任务（`yara` 种类，ADR-0039 D92）：`classified` 帧的规则与 `done`
// ======================================================================

/// 一份合规的 YARA 任务用的两条源码（第二条只有一行）。
fn yara_sources() -> Vec<YaraSource> {
    vec![
        YaraSource {
            index: 0,
            source: "rule pdf { strings: $m = \"%PDF-\" condition: $m at 0 }\n\
                      rule token { strings: $t = \"ACME\" condition: $t }\n"
                .to_string(),
        },
        YaraSource {
            index: 1,
            source: "rule never { condition: false }".to_string(),
        },
    ]
}

fn yara_setup(compile_only: bool) -> Setup {
    Setup {
        container: false,
        yara: Some(YaraTask {
            ruleset_digest: "ab".repeat(32),
            sources: yara_sources(),
            compile_only,
        }),
        ..Setup::default()
    }
}

impl Script {
    fn classified(self, hits: &[u32], errors: Vec<Value>) -> Self {
        let mut value = json!({ "hits": hits });
        if !errors.is_empty() {
            value["errors"] = json!(errors);
        }
        self.json(FrameKind::Classified, value)
    }
    /// 分类任务的 `done`：只有状态，没有计数。
    fn done_classify(self, status: &str) -> Self {
        self.json(FrameKind::Done, json!({ "status": status }))
    }
    fn done_classify_truncated(self, omitted: u64) -> Self {
        self.json(
            FrameKind::Done,
            json!({ "status": "ok", "quality": ["truncated"],
                    "stats": { "blocks": 0, "children": 0, "external_refs": 0,
                               "omitted_blocks": 0, "omitted_children": 0, "omitted_bytes": omitted,
                               "truncated_texts": 0 } }),
        )
    }
}

/// 核心写给 worker 的 `task` 帧。
fn sent_task(sent: &[u8]) -> Value {
    let frames = sent_frames(sent);
    assert_eq!(frames[0].0, FrameKind::Task, "第一帧是 task");
    serde_json::from_slice(&frames[0].1).expect("task JSON")
}

/// 分类任务：`read`* → `classified` → `done(ok)`；任务帧带 `task_kind = classify` 与源码清单，结果里只有 `classified`。
// REQ: SBX-006、EXT-003
#[test]
fn sbx_006_classified_frame_only_for_yara_classify() {
    let script = Script::default()
        .read(0, 16)
        .read(16, 16)
        .read(32, 4)
        .classified(&[0], Vec::new())
        .done_classify("ok");
    let run = run_with(script, yara_setup(false));
    assert_eq!(run.end.ending, Ending::Done);
    let outcome = &run.end.outcome;
    assert_eq!(outcome.result, AttemptResult::Done);
    assert_eq!(outcome.reason, None);
    assert_eq!(
        outcome.parser.as_ref().map(|parser| parser.id.as_str()),
        Some(super::super::parsers::CLASSIFIER_YARA_ID)
    );
    assert_eq!(
        run.end.classified,
        Some(Classified {
            hits: vec![0],
            errors: Vec::new(),
        })
    );
    assert!(!run.sink.finished, "分类任务没有 IR，不调 finish");
    let task = sent_task(&run.sent);
    assert_eq!(task["task_kind"], json!("classify"));
    assert_eq!(task["yara"]["sources"].as_array().map(Vec::len), Some(2));
    assert_eq!(task["yara"]["sources"][0]["index"], json!(0));
    assert_eq!(task["yara"]["compile_only"], json!(false));

    // 没有命中、没有错误也是成功。
    let run = run_with(
        Script::default()
            .read(0, 16)
            .read(16, 16)
            .read(32, 4)
            .classified(&[], Vec::new())
            .done_classify("ok"),
        yara_setup(false),
    );
    assert_eq!(run.end.outcome.result, AttemptResult::Done);
    assert_eq!(run.end.classified, Some(Classified::default()));

    // `classified` 只属于分类任务：解析任务（没有源码清单）发它是协议违规。
    let parse = run_with(
        Script::default()
            .classified(&[0], Vec::new())
            .done_classify("ok"),
        Setup::default(),
    );
    assert_failed(&parse, Reason::ProtocolViolation);
    assert!(parse.end.classified.is_none());

    // 分类任务里出现 `ir-head` 是协议违规（`classify` 不产出 IR）。
    let run = run_with(
        Script::default()
            .read(0, 16)
            .read(16, 16)
            .read(32, 4)
            .classified(&[0], Vec::new())
            .head()
            .done_classify("ok"),
        yara_setup(false),
    );
    assert_failed(&run, Reason::ProtocolViolation);
    assert!(run.end.classified.is_none(), "违规时不采用任何 classified");
    // 没收到 `classified` 就 `done(ok)`：违规。
    let run = run_with(
        Script::default()
            .read(0, 16)
            .read(16, 16)
            .read(32, 4)
            .done_classify("ok"),
        yara_setup(false),
    );
    assert_failed(&run, Reason::ProtocolViolation);
    // `classified` 之后又取数：违规。
    let run = run_with(
        Script::default()
            .read(0, 16)
            .read(16, 16)
            .read(32, 4)
            .classified(&[0], Vec::new())
            .read(0, 16)
            .done_classify("ok"),
        yara_setup(false),
    );
    assert_failed(&run, Reason::ProtocolViolation);
    // 第二个 `classified`：违规。
    let run = run_with(
        Script::default()
            .read(0, 16)
            .read(16, 16)
            .read(32, 4)
            .classified(&[0], Vec::new())
            .classified(&[0], Vec::new())
            .done_classify("ok"),
        yara_setup(false),
    );
    assert_failed(&run, Reason::ProtocolViolation);
    // `unsupported`、`redirect` 这些解析任务才有的状态：违规。
    for status in [
        "unsupported",
        "redirect",
        "password_required",
        "archive_limit",
    ] {
        let run = run_with(
            Script::default()
                .read(0, 16)
                .read(16, 16)
                .read(32, 4)
                .classified(&[0], Vec::new())
                .done_classify(status),
            yara_setup(false),
        );
        assert_failed(&run, Reason::ProtocolViolation);
    }
}

/// `hits` 升序、唯一、每个下标小于源码条数；`errors` 的下标有界、行号不超过该条源码的行数：越界都是协议违规。
// REQ: SBX-006、EXT-003
#[test]
fn sbx_006_classified_hit_index_out_of_range_is_violation() {
    let script = |hits: &[u32], errors: Vec<Value>| {
        Script::default()
            .read(0, 16)
            .read(16, 16)
            .read(32, 4)
            .classified(hits, errors)
            .done_classify("ok")
    };
    // 两条源码：下标 2 越界；不是升序；重复。
    for hits in [&[2][..], &[0, 2], &[1, 0], &[0, 0], &[1, 1]] {
        let run = run_with(script(hits, Vec::new()), yara_setup(false));
        assert_failed(&run, Reason::ProtocolViolation);
    }
    // 合法的下标与顺序。
    for hits in [&[][..], &[0], &[1], &[0, 1]] {
        let run = run_with(script(hits, Vec::new()), yara_setup(false));
        assert_eq!(run.end.outcome.result, AttemptResult::Done, "{hits:?}");
    }
    // 编译错误的下标越界；行号超过该条源码的行数（第一条两行、第二条一行）；行号为空可以。
    let error = |index: u32, line: Value| json!({ "index": index, "code": "syntax", "line": line });
    for errors in [
        vec![error(2, json!(1))],
        vec![error(0, json!(3))],
        vec![error(1, json!(2))],
        vec![error(0, json!(3)), error(1, json!(1))],
        // 带文字字段（引擎的错误文字）：按 Schema 严格解析，违规。
        vec![json!({ "index": 0, "code": "syntax", "line": 1, "message": "x" })],
    ] {
        let run = run_with(script(&[], errors), yara_setup(false));
        assert_failed(&run, Reason::ProtocolViolation);
    }
    let run = run_with(
        script(&[], vec![error(0, json!(2)), error(1, json!(1))]),
        yara_setup(false),
    );
    assert_eq!(run.end.outcome.result, AttemptResult::Failed);
    assert_eq!(run.end.outcome.reason, Some(Reason::YaraCompile));
    assert_eq!(
        run.end
            .classified
            .as_ref()
            .map(|classified| classified.errors.len()),
        Some(2),
        "编译错误照样带回（rule check 用）"
    );
    let run = run_with(script(&[], vec![error(1, Value::Null)]), yara_setup(false));
    assert_eq!(run.end.outcome.reason, Some(Reason::YaraCompile));
    // 编译有错却带了命中：同一规则集既编译不过又命中，不合逻辑，违规。
    let run = run_with(script(&[0], vec![error(1, json!(1))]), yara_setup(false));
    assert_failed(&run, Reason::ProtocolViolation);
}

/// 源码清单序列化后放不进一个 `task` 帧（原始字节数合规，控制字符转义后变成 6 倍）：不写任何帧，任务以 `yara_compile`
/// 结束（不重试），不是 `internal`；放得进的清单照常发出。
// REQ: SBX-006、EXT-003
#[test]
fn sbx_006_yara_task_frame_too_large_is_not_internal() {
    use clairmap_contracts::worker::{YARA_SOURCE_MAX_BYTES, YARA_TOTAL_MAX_BYTES};
    let count = (YARA_TOTAL_MAX_BYTES / YARA_SOURCE_MAX_BYTES) as u32;
    let task = |text: &str| YaraTask {
        ruleset_digest: "ab".repeat(32),
        sources: (0..count)
            .map(|index| YaraSource {
                index,
                source: text.repeat(YARA_SOURCE_MAX_BYTES),
            })
            .collect(),
        compile_only: true,
    };
    let escaped = task("\u{1}");
    assert!(clairmap_contracts::worker::yara_task_is_valid(&escaped));
    let run = run_with(
        Script::default()
            .classified(&[], Vec::new())
            .done_classify("ok"),
        Setup {
            container: false,
            yara: Some(escaped),
            ..Setup::default()
        },
    );
    assert_failed(&run, Reason::YaraCompile);
    assert!(run.sent.is_empty(), "一帧也没有写");
    assert!(run.end.classified.is_none());
    // 同样条数与字节数的普通源码放得进，照常完成。
    let run = run_with(
        Script::default()
            .classified(&[], Vec::new())
            .done_classify("ok"),
        Setup {
            container: false,
            yara: Some(task("a")),
            ..Setup::default()
        },
    );
    assert_eq!(run.end.outcome.result, AttemptResult::Done);
}

/// `errors` 按下标严格升序、唯一（worker 每条源码至多报一条、按源码顺序给出），行号从 1 起：倒序、重复、行号 0 都是协议违规。
// REQ: SBX-006、EXT-003
#[test]
fn sbx_006_classified_errors_ordered_unique_and_lines_from_one() {
    let script = |errors: Vec<Value>| {
        Script::default()
            .read(0, 16)
            .read(16, 16)
            .read(32, 4)
            .classified(&[], errors)
            .done_classify("ok")
    };
    let error = |index: u32, line: Value| json!({ "index": index, "code": "syntax", "line": line });
    for errors in [
        // 倒序
        vec![error(1, json!(1)), error(0, json!(1))],
        // 同一下标两条
        vec![error(0, json!(1)), error(0, json!(2))],
        vec![error(1, Value::Null), error(1, Value::Null)],
        // 行号 0
        vec![error(0, json!(0))],
        vec![error(0, json!(1)), error(1, json!(0))],
    ] {
        let run = run_with(script(errors.clone()), yara_setup(false));
        assert_failed(&run, Reason::ProtocolViolation);
        assert!(run.end.classified.is_none(), "{errors:?}");
        // `compile_only`（规则检查）同样按违规处理，错误清单不交给调用方。
        let run = run_with(
            Script::default()
                .classified(&[], errors.clone())
                .done_classify("ok"),
            yara_setup(true),
        );
        assert_failed(&run, Reason::ProtocolViolation);
        assert!(run.end.classified.is_none(), "{errors:?}");
    }
    // 合规：升序、各一条，行号在 1 到行数之间。
    for errors in [
        vec![error(0, json!(1))],
        vec![error(1, json!(1))],
        vec![error(0, json!(2)), error(1, json!(1))],
        vec![error(0, Value::Null), error(1, json!(1))],
    ] {
        let run = run_with(script(errors.clone()), yara_setup(false));
        assert_eq!(
            run.end.outcome.reason,
            Some(Reason::YaraCompile),
            "{errors:?}"
        );
        assert_eq!(
            run.end.classified.map(|classified| classified.errors.len()),
            Some(errors.len())
        );
    }
}

/// `compile_only`（规则检查）：不取输入，回一个空的 `classified`；发了 `read` 或带了命中都是违规。
// REQ: SBX-006、EXT-003
#[test]
fn sbx_006_classified_compile_only_with_read_is_violation() {
    let run = run_with(
        Script::default()
            .classified(&[], Vec::new())
            .done_classify("ok"),
        yara_setup(true),
    );
    assert_eq!(run.end.ending, Ending::Done);
    assert_eq!(run.end.outcome.result, AttemptResult::Done);
    assert_eq!(run.end.classified, Some(Classified::default()));
    let task = sent_task(&run.sent);
    assert_eq!(task["yara"]["compile_only"], json!(true));
    assert_eq!(
        sent_frames(&run.sent).len(),
        1,
        "只写了 task 帧，没有取数答复"
    );

    let run = run_with(
        Script::default()
            .read(0, 16)
            .classified(&[], Vec::new())
            .done_classify("ok"),
        yara_setup(true),
    );
    assert_failed(&run, Reason::ProtocolViolation);
    let run = run_with(
        Script::default()
            .classified(&[0], Vec::new())
            .done_classify("ok"),
        yara_setup(true),
    );
    assert_failed(&run, Reason::ProtocolViolation);
    // 编译错误照常带回（这就是规则检查要的东西）。
    let errors = vec![json!({ "index": 1, "code": "module_not_allowed", "line": 1 })];
    let run = run_with(
        Script::default()
            .classified(&[], errors)
            .done_classify("ok"),
        yara_setup(true),
    );
    assert_eq!(run.end.outcome.reason, Some(Reason::YaraCompile));
    assert_eq!(run.end.classified.as_ref().map(|c| c.errors.len()), Some(1));
}

/// 分类任务的 `done`：取数配额不够（worker 标 `truncated`）按 `output_limit` 失败、不采用命中；`failed` 时不采用 `classified`；
/// 带改派目标、口令下标或别的计数都是违规。
// REQ: SBX-006
#[test]
fn sbx_006_classify_done_statuses() {
    let script = Script::default()
        .read(0, 16)
        .read(16, 16)
        .read(32, 4)
        .classified(&[0], Vec::new());
    let run = run_with(script.clone().done_classify_truncated(4), yara_setup(false));
    assert_failed(&run, Reason::OutputLimit);
    assert!(run.end.classified.is_none());
    let run = run_with(script.clone().done_classify("failed"), yara_setup(false));
    assert_eq!(run.end.outcome.result, AttemptResult::Failed);
    assert_eq!(run.end.outcome.reason, Some(Reason::ParseError));
    assert!(run.end.classified.is_none());
    let run = run_with(
        script.clone().json(
            FrameKind::Done,
            json!({ "status": "ok", "password_index": 0 }),
        ),
        yara_setup(false),
    );
    assert_failed(&run, Reason::ProtocolViolation);
    let run = run_with(
        script.clone().json(
            FrameKind::Done,
            json!({ "status": "ok", "stats": { "blocks": 1 } }),
        ),
        yara_setup(false),
    );
    assert_failed(&run, Reason::ProtocolViolation);
    let run = run_with(
        script.json(
            FrameKind::Done,
            json!({ "status": "redirect", "redirect_to": "zip" }),
        ),
        yara_setup(false),
    );
    assert_failed(&run, Reason::ProtocolViolation);
    // 核心发给 worker 的任务帧：`truncated` 的情形里输入摘要与长度照常。
    let task = sent_task(&run.sent);
    assert_eq!(task["input_len"], json!(INPUT.len()));
}

/// `classified` 没有自由文本：序列化后只有数组、整数与错误代码的枚举；生成的 Schema 里除错误代码的枚举外没有字符串字段。
// REQ: SBX-006、LOG-004
#[test]
fn sbx_006_classified_schema_has_no_free_text() {
    let value = serde_json::to_value(Classified {
        hits: vec![0, 3],
        errors: vec![clairmap_contracts::worker::YaraCompileError {
            index: 1,
            code: clairmap_contracts::worker::YaraErrorCode::Syntax,
            line: Some(2),
        }],
    })
    .expect("JSON");
    assert_eq!(
        value,
        json!({ "hits": [0, 3], "errors": [{ "index": 1, "code": "syntax", "line": 2 }] })
    );
    assert!(value.to_string().len() < 80, "只有下标、代码与行号");
    // Schema：字符串只出现在错误代码的枚举里。
    let schema: Value = serde_json::from_str(include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../schemas/worker.classified.v1.schema.json"
    )))
    .expect("Schema JSON");
    fn strings(value: &Value, out: &mut Vec<String>) {
        match value {
            Value::String(text) => {
                if text == "string" {
                    out.push(text.clone());
                }
            }
            Value::Array(items) => items.iter().for_each(|item| strings(item, out)),
            Value::Object(map) => map.values().for_each(|item| strings(item, out)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    strings(&schema, &mut found);
    assert_eq!(found.len(), 6, "只有六个错误代码的枚举是字符串");
    let properties = &schema["properties"];
    assert_eq!(properties["hits"]["items"]["type"], json!("integer"));
    assert_eq!(
        properties["errors"]["items"]["$ref"],
        json!("#/$defs/YaraCompileError")
    );
    assert_eq!(
        schema["$defs"]["YaraCompileError"]["additionalProperties"],
        json!(false)
    );
    assert_eq!(schema["additionalProperties"], json!(false));
}
