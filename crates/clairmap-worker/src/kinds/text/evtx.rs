//! `clairmap.evtx`：Windows 事件日志（ADR-0036 D66 第 7 点）。
//!
//! # 映射
//!
//! - 文件头的信息写成 `metadata`：`chunk_count`（头部声明的块数）、`next_record_id`（下一个记录号）、`dirty`
//!   （是否未正常关闭）；
//! - 每条事件一个 `paragraph`，`locator.record` 是事件记录号（`EventRecordID`，从 1 起）。文本是 `Event` 下 `System`、
//!   `EventData`、`UserData` 三个节点的“名=值”逐行展开：嵌套用 `.`，数组下标写 `[i]`，属性写 `@名字`（如
//!   `System.Provider.@Name=…`、`EventData.Data[0]=…`），值取 JSON 渲染后的文本形式；
//! - 坏块（块头或记录结构不合法）跳过并标 `partial_failure`，好块照常产出；单条事件的文本在
//!   `task.limits.max_block_text` 处截断并计入略去量；块数到 `max_blocks` 时停止（发射器标 `truncated`）。
//!
//! # 读法与线程
//!
//! `evtx` crate 关掉了缺省特性（`multithreading` 的 rayon、`evtx_dump` 的命令行依赖）：worker 里不能起线程池，
//! 解析按顺序进行。crate 需要可寻址的输入，所以这里先把整份输入读进内存（至多 [`INPUT_MAX_BYTES`]；超出部分不读，
//! 由任务入口计为略去并标 `truncated`），再交给它。
//!
//! # 安全
//!
//! - 不由本文件展开 XML：用 crate 的 JSON 渲染（`records_json_value`），只做按键展开，不执行、不联网；
//! - 不 panic：所有展示都经 `serde_json::Value`，没有越界切片；记录号缺失或异常只影响那个值；
//! - 明文不写标准错误、不进日志：crate 的 `log` 告警在没有日志器的 worker 里不会输出。

use clairmap_contracts::ir::{BlockKind, Locator, QualityFlag, TextEncoding};
use clairmap_contracts::worker::{DoneStats, Task};
use evtx::EvtxParser;
use serde_json::Value;

use crate::frame::{ConnError, IrSink};
use crate::kinds::text::blocks::{BlockEmitter, BlockSpec};
use crate::kinds::text::plain::TextOutcome;
use crate::kinds::text::source::{Source, SourceError};

/// 读进内存的输入上限（字节）：evtx 的块按 64 KiB 对齐，超出部分不读，任务入口把没读的字节计为略去。
///
/// 128 MiB 与 worker 的缺省提交内存上限（512 MiB）留出余量；更大的日志先截断，报告 `truncated`。
pub(crate) const INPUT_MAX_BYTES: usize = 128 << 20;

/// EVTX 文件头的固定前缀长度（`ElfFile\0` + 各字段 + 标志与校验和）。
const FILE_HEADER_PREFIX: usize = 128;

/// 入口：从 `source` 读输入（二进制，`encoding` 为 `None`），产出块。见模块文档。
pub(crate) fn parse<S: Source, Sink: IrSink>(
    source: &mut S,
    _encoding: Option<TextEncoding>,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    task: &Task,
) -> Result<TextOutcome, ConnError> {
    let raw = read_input(source)?;
    let mut quality = Vec::new();
    let Some(header) = raw_header(&raw) else {
        // 没有 EVTX 文件头的魔数：扩展名对但内容不对
        push_flag(&mut quality, QualityFlag::PartialFailure);
        return Ok(TextOutcome {
            stats: DoneStats::default(),
            quality,
        });
    };
    emit_metadata(
        emitter,
        sink,
        "chunk_count",
        &header.chunk_count.to_string(),
    )?;
    emit_metadata(
        emitter,
        sink,
        "next_record_id",
        &header.next_record_id.to_string(),
    )?;
    emit_metadata(
        emitter,
        sink,
        "dirty",
        if header.dirty { "true" } else { "false" },
    )?;
    if emitter.stopped() {
        return Ok(finish(quality, emitter));
    }

    let mut parser = match EvtxParser::from_buffer(raw) {
        Ok(parser) => parser,
        Err(_) => {
            // 头部结构不完整或块区长度算不出来：头部的三项已经给出，其余跳过
            push_flag(&mut quality, QualityFlag::PartialFailure);
            return Ok(finish(quality, emitter));
        }
    };
    let max_text = usize::try_from(task.limits.max_block_text).unwrap_or(usize::MAX);
    let records = parser.records_json_value();
    for item in records {
        let record = match item {
            Ok(record) => record,
            Err(_) => {
                // 坏块：跳过，后面的块照常读
                push_flag(&mut quality, QualityFlag::PartialFailure);
                continue;
            }
        };
        let (text, omitted) = event_text(&record.data, max_text);
        if omitted > 0 {
            emitter.note_omitted(omitted);
            emitter.note_truncation();
        }
        let locator = Locator {
            record: Some(record.event_record_id),
            ..Locator::default()
        };
        let spec = BlockSpec::new(BlockKind::Paragraph, text, locator);
        if emitter.emit(sink, spec)?.is_none() {
            // 块数或输出到限额：不再往下渲染
            break;
        }
    }
    Ok(finish(quality, emitter))
}

fn finish(quality: Vec<QualityFlag>, emitter: &BlockEmitter<'_, impl IrSink>) -> TextOutcome {
    let mut quality = quality;
    for flag in emitter.quality() {
        push_flag(&mut quality, flag);
    }
    TextOutcome {
        stats: DoneStats::default(),
        quality,
    }
}

fn read_input<S: Source>(source: &mut S) -> Result<Vec<u8>, ConnError> {
    let mut raw = Vec::new();
    while !source.finished() {
        match source.next_chunk() {
            Ok([]) => break,
            Ok(chunk) => {
                raw.extend_from_slice(chunk);
                if raw.len() > INPUT_MAX_BYTES {
                    break;
                }
            }
            Err(SourceError::Quota { .. }) => break,
            Err(SourceError::Io) => return Err(ConnError::Broken),
        }
    }
    Ok(raw)
}

/// 文件头前缀里的三项（不依赖 crate）：块数、下一个记录号、是否脏。
struct RawHeader {
    chunk_count: u16,
    next_record_id: u64,
    dirty: bool,
}

fn raw_header(raw: &[u8]) -> Option<RawHeader> {
    if raw.len() < FILE_HEADER_PREFIX || raw.get(..8)? != b"ElfFile\x00" {
        return None;
    }
    let next_record_id = u64::from_le_bytes(raw.get(24..32)?.try_into().ok()?);
    let chunk_count = u16::from_le_bytes(raw.get(42..44)?.try_into().ok()?);
    let flags = u32::from_le_bytes(raw.get(120..124)?.try_into().ok()?);
    Some(RawHeader {
        chunk_count,
        next_record_id,
        dirty: flags & 0x1 != 0,
    })
}

fn emit_metadata<Sink: IrSink>(
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    name: &str,
    value: &str,
) -> Result<(), ConnError> {
    let spec = BlockSpec::new(
        BlockKind::Metadata {
            name: name.to_owned(),
        },
        value.to_owned(),
        Locator::default(),
    );
    emitter.emit(sink, spec)?;
    Ok(())
}

/// 一条事件的“名=值”文本，以及因单块上限没放下的字节数。
fn event_text(data: &Value, max: usize) -> (String, u64) {
    let mut builder = TextBuilder::new(max);
    match data.get("Event") {
        Some(event) => {
            let mut any = false;
            for root in ["System", "EventData", "UserData"] {
                if let Some(node) = event.get(root) {
                    flatten(node, root, &mut builder);
                    any = true;
                }
            }
            if !any {
                flatten(event, "Event", &mut builder);
            }
        }
        // 渲染结果不是预期的 `Event` 包一层：原样展开，至少不丢信息
        None => flatten(data, "Event", &mut builder),
    }
    (builder.text, builder.omitted)
}

fn flatten(value: &Value, path: &str, builder: &mut TextBuilder) {
    match value {
        Value::Object(map) => {
            if let Some(text) = map.get("#text") {
                flatten(text, path, builder);
            }
            for (key, child) in map {
                if key == "#text" {
                    continue;
                }
                flatten(child, &format!("{path}.{key}"), builder);
            }
        }
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                flatten(item, &format!("{path}[{index}]"), builder);
            }
        }
        Value::String(text) => builder.push_line(&format!("{path}={text}")),
        Value::Number(number) => builder.push_line(&format!("{path}={number}")),
        Value::Bool(value) => builder.push_line(&format!("{path}={value}")),
        Value::Null => builder.push_line(&format!("{path}=null")),
    }
}

/// 逐行拼文本，到 `max` 字节为止：放不下的部分（含整行）计入略去量，后续行不再拼。
struct TextBuilder {
    text: String,
    max: usize,
    omitted: u64,
}

impl TextBuilder {
    fn new(max: usize) -> Self {
        Self {
            text: String::new(),
            max,
            omitted: 0,
        }
    }

    fn push_line(&mut self, line: &str) {
        if self.text.len() >= self.max {
            self.omitted = self.omitted.saturating_add(line.len() as u64 + 1);
            return;
        }
        let separator = usize::from(!self.text.is_empty());
        if self.text.len() + separator + line.len() <= self.max {
            if separator == 1 {
                self.text.push('\n');
            }
            self.text.push_str(line);
            return;
        }
        // 这一行放不下：放能放下的字符，其余计入略去
        if separator == 1 {
            self.text.push('\n');
        }
        let room = self.max.saturating_sub(self.text.len());
        let mut end = room.min(line.len());
        while !line.is_char_boundary(end) {
            end -= 1;
        }
        self.text.push_str(&line[..end]);
        self.omitted = self.omitted.saturating_add((line.len() - end) as u64);
        // 后面的行一律略去
        self.max = self.text.len();
    }
}

fn push_flag(quality: &mut Vec<QualityFlag>, flag: QualityFlag) {
    if !quality.contains(&flag) {
        quality.push(flag);
    }
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::worker::{DoneStatus, FrameKind};

    use super::*;
    use crate::kinds::text::tests::{run_fake, task_for};

    /// 一个最小的 EVTX 文件头（4096 字节）：魔数、下一个记录号、块数与脏标志；后面不带任何块。
    fn header_only(chunk_count: u16, next_record_id: u64, dirty: bool) -> Vec<u8> {
        let mut raw = vec![0_u8; 4096];
        raw[..8].copy_from_slice(b"ElfFile\x00");
        raw[24..32].copy_from_slice(&next_record_id.to_le_bytes());
        raw[40..42].copy_from_slice(&4096_u16.to_le_bytes());
        raw[42..44].copy_from_slice(&chunk_count.to_le_bytes());
        raw[120..124].copy_from_slice(&(if dirty { 1_u32 } else { 0 }).to_le_bytes());
        raw
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_evtx_file_header_becomes_metadata_and_empty_log_is_ok() {
        let raw = header_only(3, 42, true);
        let task = task_for(&raw, Some("evtx"));
        let (head, done, blocks) = run_fake(&raw, &task, 0);
        let head = head.expect("ir-head");
        assert_eq!(head.parser.id, "clairmap.evtx");
        assert_eq!(head.format.detected, "evtx");
        assert!(head.format.encoding.is_none(), "二进制类不带编码");
        assert_eq!(done.status, DoneStatus::Ok);
        assert!(done.quality.is_empty(), "{:?}", done.quality);
        let metadata: Vec<(&str, &str)> = blocks
            .iter()
            .filter_map(|b| match &b.kind {
                BlockKind::Metadata { name } => Some((name.as_str(), b.text.as_str())),
                _ => None,
            })
            .collect();
        assert!(metadata.contains(&("chunk_count", "3")), "{metadata:?}");
        assert!(metadata.contains(&("next_record_id", "42")), "{metadata:?}");
        assert!(metadata.contains(&("dirty", "true")), "{metadata:?}");
        assert_eq!(blocks.len(), 3, "空日志只有文件头三项");
        assert!(
            blocks.iter().all(|b| b.locator.record.is_none()),
            "文件头信息不带记录号"
        );
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_evtx_bad_chunk_is_skipped_with_partial_failure_and_no_panic() {
        // 文件头之后是一个 64 KiB 的全零块：crate 把它当作空块跳过（不算错误）
        let mut raw = header_only(1, 1, false);
        raw.extend_from_slice(&vec![0_u8; 65536]);
        let task = task_for(&raw, Some("evtx"));
        let (_, done, _) = run_fake(&raw, &task, 0);
        assert_eq!(done.status, DoneStatus::Ok);
        assert!(done.quality.is_empty(), "{:?}", done.quality);
        // 块头乱码：crate 交回一个坏块，跳过并标 partial_failure
        let mut raw = header_only(1, 1, false);
        raw.extend_from_slice(&vec![0xAB_u8; 65536]);
        let task = task_for(&raw, Some("evtx"));
        let (_, done, blocks) = run_fake(&raw, &task, 0);
        assert_eq!(done.status, DoneStatus::Ok);
        assert!(done.quality.contains(&QualityFlag::PartialFailure));
        assert!(
            blocks
                .iter()
                .all(|b| matches!(b.kind, BlockKind::Metadata { .. })),
            "坏块没有事件"
        );
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_evtx_garbage_or_short_input_does_not_panic() {
        // 前两个是二进制（分派到 clairmap.evtx）；纯文本与空输入会按 clairmap.text 处理，不在这一条里
        let short_header = {
            let mut raw = vec![0_u8; 200];
            raw[..8].copy_from_slice(b"ElfFile\x00");
            raw
        };
        for bad in [b"ElfFile\x00".to_vec(), short_header, vec![0xFF_u8; 4096]] {
            let task = task_for(&bad, Some("evtx"));
            let (head, done, blocks) = run_fake(&bad, &task, 0);
            assert_eq!(head.expect("head").parser.id, "clairmap.evtx");
            assert_eq!(done.status, DoneStatus::Ok);
            assert!(
                done.quality.contains(&QualityFlag::PartialFailure),
                "{bad:?}"
            );
            assert!(
                blocks
                    .iter()
                    .all(|b| matches!(b.kind, BlockKind::Metadata { .. })),
                "认不出或不够长就没有事件"
            );
        }
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_evtx_event_text_flattens_system_eventdata_and_userdata() {
        let data = serde_json::json!({
            "Event": {
                "System": {
                    "Provider": {"@Name": "Microsoft-Windows-Security-Auditing", "@Guid": "{x}"},
                    "EventID": 4624,
                    "TimeCreated": {"@SystemTime": "2026-12-04T10:00:00Z"},
                    "Computer": "WIN-PC",
                    "#text": "ignored"
                },
                "EventData": {
                    "SubjectUserName": "Administrator",
                    "Data": {"#text": ["a", "b"]}
                },
                "UserData": {"LogFileCleared": {"SubjectUserName": "root"}}
            }
        });
        let (text, omitted) = event_text(&data, 1 << 20);
        assert_eq!(omitted, 0);
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines.contains(&"System.EventID=4624"), "{text}");
        assert!(
            lines.contains(&"System.Provider.@Name=Microsoft-Windows-Security-Auditing"),
            "{text}"
        );
        assert!(
            lines.contains(&"System.TimeCreated.@SystemTime=2026-12-04T10:00:00Z"),
            "{text}"
        );
        assert!(lines.contains(&"System.Computer=WIN-PC"), "{text}");
        assert!(
            lines.contains(&"EventData.SubjectUserName=Administrator"),
            "{text}"
        );
        assert!(lines.contains(&"EventData.Data[0]=a"), "{text}");
        assert!(lines.contains(&"EventData.Data[1]=b"), "{text}");
        assert!(
            lines.contains(&"UserData.LogFileCleared.SubjectUserName=root"),
            "{text}"
        );
    }

    // REQ: SBX-005 / PRS-007
    #[test]
    fn prs_007_evtx_single_event_text_is_truncated_at_the_block_limit() {
        let mut data = serde_json::Map::new();
        for i in 0..1000 {
            data.insert(format!("Key{i}"), Value::String("值".repeat(100)));
        }
        let value = serde_json::json!({"Event": {"EventData": Value::Object(data)}});
        let (text, omitted) = event_text(&value, 1024);
        assert!(text.len() <= 1024, "{}", text.len());
        assert!(omitted > 0);
        assert!(text.is_char_boundary(text.len()));
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_evtx_header_only_run_through_run_with_reuses_the_placeholder_contract() {
        // 走一次完整的 run_with：只发 ir-head、metadata 与 done（没有事件时不发 ir-refs）
        let raw = header_only(0, 7, false);
        let task = task_for(&raw, Some("evtx"));
        let run = crate::kinds::text::tests::run_fake_full(&raw, &task, 5);
        assert!(run.head.is_some());
        assert_eq!(run.done.status, DoneStatus::Ok);
        assert!(run.kinds.contains(&FrameKind::IrBlocks));
        assert!(!run.kinds.contains(&FrameKind::IrRefs));
    }
}
