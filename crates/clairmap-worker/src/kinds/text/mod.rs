//! `text` 种类（ADR-0035 D51 第 1 点）：本切片的全部格式都由它处理——纯文本、日志、源代码、结构化配置、csv / tsv，
//! 以及未识别格式的字符串兜底。一个可执行文件（`clairmap-worker`），Rust 实现，非容器类，可锁死，不关闭任何缓解策略。
//!
//! # 处理一个任务
//!
//! 1. 取开头一段（[`magic::SNIFF_LEN`]、[`encoding::SNIFF_BYTES`]）：魔数、编码；
//! 2. [`dispatch::choose`] 选解析器；
//! 3. `Redirect` → `done.status = redirect`，`redirect_to` 是识别出的族（核心记 `unsupported`）；
//! 4. `Parse` → 发 `ir-head`（身份字段照抄 `task`、解析器与 `detected`、`encoding`、`extension_mismatch`），
//!    跑解析器（[`plain`]、[`config`]、[`table`]、[`strings`]），经 [`blocks::BlockEmitter`] 与 `emit::IrEmitter` 发出块，
//!    读完全部输入后核对 SHA-256，发 `done`；
//! 5. 配置解析失败 → 退回 `plain` 的行组分块，标 `partial_failure`；读到不合法的字节序列 → 标 `partial_failure`。
//!
//! 质量标记的汇总：解析器给的（`partial_failure`、`unparsed_format`）与发射器给的（有截断或略去时的 `truncated`）合并去重，
//! 顺序固定为 `partial_failure`、`unparsed_format`、`truncated`。没读完的输入（取数配额用尽、发射器到限额停下）由这里
//! 计为略去字节并随之标 `truncated`（解析器已经经 `BlockEmitter::skip` 记过的部分不重复记）；解析器自己截掉的字节数
//! （`outcome.stats.omitted_bytes`）与 `BlockEmitter` 本层的截断文本数并入 `done.stats`；只有全部读完了才做 SHA-256 自查，
//! 不符时 `done.status = failed`（核心丢弃已收到的 IR）。
//!
//! # 子模块与属主
//!
//! | 文件 | 内容 | 轨道 |
//! |---|---|---|
//! | `parsers.rs` | 十二个解析器的 ID 与版本（与核心的登记同一张表） | 冻结 |
//! | `magic.rs` | 魔数识别、族表、扩展名族表 | T1 |
//! | `encoding.rs` | 编码识别与流式解码 | T1 |
//! | `source.rs` | 解析器的输入源（按需取数） | T1 |
//! | `blocks.rs` | 带限额计数、截断与略去量统计的发射接口 | 冻结（T1 追加 `refs`、`note_omitted`、`skipped_bytes`） |
//! | `plain.rs` | `clairmap.text` | T1 |
//! | `strings.rs` | `clairmap.strings` | T1 |
//! | `config.rs` | `clairmap.config`（八种格式） | T2 |
//! | `table.rs` | `clairmap.table` | T3 |
//! | `dispatch.rs` | 选解析器、`detected` 常量 | T1（内容特征） |
//! | `html.rs` | `clairmap.html`（切片 5；抽取函数供 `clairmap.mail` 复用） | M |
//! | `drawio.rs`、`evtx.rs` | `clairmap.drawio`、`clairmap.evtx` | G |
//! | `keys.rs`、`connection.rs`、`reg.rs`、`identify.rs` | `clairmap.keys`、`clairmap.connection`、`clairmap.reg`、`clairmap.identify` | K |
//! | `provision.rs` | `clairmap.provision` | APP |
//! | 本文件 | 任务入口 [`run_text`] | 冻结 |
//!
//! 代码要求（AGENTS.md、common.md）：不 panic（越界用检查过的访问）、不无界分配或递归；各项限额内截断并报告；
//! 明文不写标准错误、不进任何日志。本 crate 不写 `unsafe`。

// 冻结接口里供轨道 T2、T3 使用的项（`BlockSpec` 的构造器、`BlockEmitter` 的截断计数、`ConfigOutcome::Parsed`、
// `DELIMITER_PROBE_ROWS` 等）在它们接入之前没有调用方。
#![allow(
    dead_code,
    reason = "冻结接口里供轨道 T2、T3 使用的项在它们接入之前没有调用方"
)]

pub(crate) mod blocks;
pub(crate) mod config;
pub(crate) mod connection;
pub(crate) mod dispatch;
pub(crate) mod drawio;
pub(crate) mod encoding;
pub(crate) mod evtx;
pub(crate) mod html;
pub(crate) mod identify;
pub(crate) mod keys;
pub(crate) mod magic;
pub(crate) mod parsers;
pub(crate) mod plain;
pub(crate) mod provision;
pub(crate) mod reg;
pub(crate) mod source;
pub(crate) mod strings;
pub(crate) mod table;

use clairmap_contracts::ir::{IR_VERSION, ParserInfo, QualityFlag};
use clairmap_contracts::worker::{
    Done, DoneStats, DoneStatus, FrameKind, IrHead, IrHeadFormat, MagicFamily, Task,
};

use crate::emit::IrEmitter;
use crate::frame::{Conn, ConnError};
use crate::session::send_done;
use source::Source;

/// 逐行返回原文，保留行尾，便于计字节偏移。CRLF 只算一个换行。
fn lines_with_endings(mut text: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        if text.is_empty() {
            return None;
        }
        let end = text.find(['\r', '\n']).map_or(text.len(), |index| {
            index
                + if text[index..].starts_with("\r\n") {
                    2
                } else {
                    1
                }
        });
        let (line, rest) = text.split_at(end);
        text = rest;
        Some(line)
    })
}

/// 整串是否为一个带引号的参数，反斜杠可以转义内部的引号。
fn is_quoted_argument(text: &str) -> bool {
    let Some(&quote) = text.as_bytes().first() else {
        return false;
    };
    if !matches!(quote, b'\'' | b'"') {
        return false;
    }
    let mut escaped = false;
    for (index, &byte) in text.as_bytes().iter().enumerate().skip(1) {
        if escaped {
            escaped = false;
        } else if byte == b'\\' {
            escaped = true;
        } else if byte == quote {
            return index + 1 == text.len();
        }
    }
    false
}

/// `text` 种类的任务会话：发 `hello` 之后收 `task`，按 [`run_text`] 处理，发 `done`。返回会话的错误（调用方转退出码）。
pub(crate) fn run_session<R: std::io::Read, W: std::io::Write>(
    conn: &mut Conn<R, W>,
    hello: &clairmap_contracts::worker::Hello,
    structure: bool,
) -> Result<(), ConnError> {
    crate::session::send_hello(conn, hello)?;
    let task = crate::session::recv_task(conn)?;
    let done = run_text(conn, &task, structure)?;
    send_done(conn, &done)
}

/// `TaskKind::Parse` 在 `text` 种类上的实现：取开头、识别、分派、解析、发 IR 帧与 `done`。返回要发的 `done`
/// （调用方发）。任何协议层错误原样返回；内容层的失败都体现为 `done.status` 与质量标记，不是错误。
pub(crate) fn run_text<R: std::io::Read, W: std::io::Write>(
    conn: &mut Conn<R, W>,
    task: &Task,
    structure: bool,
) -> Result<Done, ConnError> {
    let source = source::ConnSource::new(conn, task);
    let handle = source.handle();
    let mut sink = handle.sink();
    let mut emitter = IrEmitter::new(&task.limits);
    let outcome = {
        let mut blocks = blocks::BlockEmitter::new(&mut emitter)
            .with_structure(structure.then_some(task.limits.max_string as usize));
        run_with(
            || Ok(handle.source(task)),
            &mut blocks,
            &mut sink,
            task,
            &mut |head: &IrHead| {
                handle.send_json(crate::protocol::Outgoing::IrHead, FrameKind::IrHead, head)
            },
        )?
    };
    let summary = emitter.finish(&mut sink)?;
    Ok(done_of(outcome, summary))
}

/// 内容层的结果：状态、解析器给的质量标记，以及发射器汇总之外要并入 `done.stats` 的计数
/// （解析器自己截掉的字节数、本层的截断文本数）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Outcome {
    pub(crate) status: DoneStatus,
    pub(crate) redirect_to: Option<MagicFamily>,
    pub(crate) quality: Vec<QualityFlag>,
    /// 要加到 `done.stats` 上的计数：略去块数、略去字节数和截断文本数。
    pub(crate) stats: DoneStats,
}

/// 任务的处理（[`run_text`] 的主体，与 `Conn` 无关，单元测试用内存源跑）。
///
/// - `open`：给出一个从头开始的输入源（第一次调用；配置解析失败退回纯文本时再调一次）；
/// - `send_head`：发 `ir-head`；
/// - 其余步骤见模块文档。
pub(crate) fn run_with<S, Sink, O, H>(
    mut open: O,
    emitter: &mut blocks::BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    task: &Task,
    send_head: &mut H,
) -> Result<Outcome, ConnError>
where
    S: Source,
    Sink: crate::frame::IrSink,
    O: FnMut() -> Result<S, ConnError>,
    H: FnMut(&IrHead) -> Result<(), ConnError>,
{
    let mut source = open()?;
    let head = source.prefix(encoding::SNIFF_BYTES).map_err(broken)?;
    let decision = dispatch::choose(head, task.format_hint.as_deref(), task.input_len);
    let dispatch::Decision::Parse {
        parser,
        detected,
        encoding,
        extension_mismatch,
        format,
        table,
    } = decision
    else {
        let dispatch::Decision::Redirect(family) = decision else {
            unreachable!("只有两种决定")
        };
        return Ok(Outcome {
            status: DoneStatus::Redirect,
            redirect_to: Some(family),
            quality: Vec::new(),
            stats: DoneStats::default(),
        });
    };
    send_head(&head_of(
        task,
        parser.info(),
        &detected,
        encoding,
        extension_mismatch,
    ))?;

    let mut quality = Vec::new();
    // 解析器自己截掉的字节数与截断文本数（`outcome.stats`，发射器不知道）
    let mut parser_omitted = 0_u64;
    let mut parser_omitted_blocks = 0_u32;
    let mut parser_truncated = 0_u32;
    match parser {
        parsers::TextParser::Strings => {
            let outcome = strings::parse(&mut source, &detected, emitter, sink, task)?;
            parser_omitted = parser_omitted.saturating_add(outcome.stats.omitted_bytes);
            parser_truncated = parser_truncated.saturating_add(outcome.stats.truncated_texts);
            quality.extend(outcome.quality);
        }
        parsers::TextParser::Text => {
            let outcome = plain::parse(
                &mut source,
                encoding.unwrap_or(clairmap_contracts::ir::TextEncoding::Utf8),
                task.format_hint.as_deref(),
                &detected,
                emitter,
                sink,
                task,
            )?;
            parser_omitted = parser_omitted.saturating_add(outcome.stats.omitted_bytes);
            parser_truncated = parser_truncated.saturating_add(outcome.stats.truncated_texts);
            quality.extend(outcome.quality);
        }
        parsers::TextParser::Table => {
            let outcome = table::parse(
                &mut source,
                encoding.unwrap_or(clairmap_contracts::ir::TextEncoding::Utf8),
                table.unwrap_or(table::TableFormat::Csv),
                emitter,
                sink,
                task,
            )?;
            parser_omitted = parser_omitted.saturating_add(outcome.stats.omitted_bytes);
            parser_truncated = parser_truncated.saturating_add(outcome.stats.truncated_texts);
            quality.extend(outcome.quality);
        }
        // 轨道 M：HTML（ADR-0036 D66 第 3 点）。`clairmap.mail` 的 HTML 正文复用同一套抽取。
        parsers::TextParser::Html => {
            let outcome = html::parse(&mut source, encoding, emitter, sink, task)?;
            parser_omitted = parser_omitted.saturating_add(outcome.stats.omitted_bytes);
            parser_truncated = parser_truncated.saturating_add(outcome.stats.truncated_texts);
            quality.extend(outcome.quality);
        }
        // 轨道 G：drawio 与 evtx（ADR-0036 D66 第 6、7 点）。
        parsers::TextParser::Drawio => {
            let outcome = drawio::parse(&mut source, encoding, emitter, sink, task)?;
            parser_omitted = parser_omitted.saturating_add(outcome.stats.omitted_bytes);
            parser_truncated = parser_truncated.saturating_add(outcome.stats.truncated_texts);
            quality.extend(outcome.quality);
        }
        parsers::TextParser::Evtx => {
            let outcome = evtx::parse(&mut source, encoding, emitter, sink, task)?;
            parser_omitted = parser_omitted.saturating_add(outcome.stats.omitted_bytes);
            parser_truncated = parser_truncated.saturating_add(outcome.stats.truncated_texts);
            quality.extend(outcome.quality);
        }
        // 轨道 K：密钥与证书、运维连接配置、注册表导出、只识别不解析（ADR-0036 D66 第 4、5、8、9 点）。
        parsers::TextParser::Keys => {
            let outcome = keys::parse(&mut source, encoding, emitter, sink, task)?;
            parser_omitted = parser_omitted.saturating_add(outcome.stats.omitted_bytes);
            parser_truncated = parser_truncated.saturating_add(outcome.stats.truncated_texts);
            quality.extend(outcome.quality);
        }
        parsers::TextParser::Connection => {
            let outcome = connection::parse(&mut source, encoding, emitter, sink, task)?;
            parser_omitted = parser_omitted.saturating_add(outcome.stats.omitted_bytes);
            parser_truncated = parser_truncated.saturating_add(outcome.stats.truncated_texts);
            quality.extend(outcome.quality);
        }
        parsers::TextParser::Reg => {
            let outcome = reg::parse(&mut source, encoding, emitter, sink, task)?;
            parser_omitted = parser_omitted.saturating_add(outcome.stats.omitted_bytes);
            parser_truncated = parser_truncated.saturating_add(outcome.stats.truncated_texts);
            quality.extend(outcome.quality);
        }
        parsers::TextParser::Identify => {
            let outcome = identify::parse(&mut source, encoding, emitter, sink, task)?;
            parser_omitted = parser_omitted.saturating_add(outcome.stats.omitted_bytes);
            parser_truncated = parser_truncated.saturating_add(outcome.stats.truncated_texts);
            quality.extend(outcome.quality);
        }
        parsers::TextParser::Provision => {
            let outcome = provision::parse(&mut source, encoding, emitter, sink, task)?;
            parser_omitted = parser_omitted.saturating_add(outcome.stats.omitted_bytes);
            parser_truncated = parser_truncated.saturating_add(outcome.stats.truncated_texts);
            quality.extend(outcome.quality);
        }
        parsers::TextParser::Config => {
            let encoding = encoding.unwrap_or(clairmap_contracts::ir::TextEncoding::Utf8);
            match config::parse(
                &mut source,
                encoding,
                format.unwrap_or(config::ConfigFormat::Ini),
                emitter,
                sink,
                task,
            )? {
                config::ConfigOutcome::Parsed(outcome, external) => {
                    if !external.is_empty() {
                        emitter.refs(sink, external)?;
                    }
                    parser_omitted = parser_omitted.saturating_add(outcome.stats.omitted_bytes);
                    parser_omitted_blocks = outcome.stats.omitted_blocks;
                    parser_truncated =
                        parser_truncated.saturating_add(outcome.stats.truncated_texts);
                    quality.extend(outcome.quality);
                }
                config::ConfigOutcome::Fallback { missing, external } => {
                    if let Some(missing) = missing {
                        emitter.emit(sink, missing.notice("按纯文本处理"))?;
                    }
                    // 退回 `clairmap.text` 的行组分块：从头再读一遍。
                    source = open()?;
                    let outcome =
                        plain::parse_line_groups(&mut source, encoding, emitter, sink, task)?;
                    parser_omitted = parser_omitted.saturating_add(outcome.stats.omitted_bytes);
                    parser_truncated =
                        parser_truncated.saturating_add(outcome.stats.truncated_texts);
                    quality.extend(outcome.quality);
                    push_flag(&mut quality, QualityFlag::PartialFailure);
                    if !external.is_empty() {
                        emitter.refs(sink, external)?;
                    }
                }
            }
        }
    }
    // 没读完的输入（配额用尽、发射器到限额停下）：计为略去并标 `truncated`。解析器已经经 `skip` 记过的部分不再重复记
    // （clairmap.table 自己记了没读与没解析的字节）
    let rest = source.len().saturating_sub(source.pos());
    let unaccounted = rest.saturating_sub(emitter.skipped_bytes());
    if unaccounted > 0 {
        emitter.skip(usize::try_from(unaccounted).unwrap_or(usize::MAX));
    }
    let status = match source.digest_check() {
        Some(false) => DoneStatus::Failed,
        _ => DoneStatus::Ok,
    };
    Ok(Outcome {
        status,
        redirect_to: None,
        quality,
        stats: DoneStats {
            omitted_blocks: parser_omitted_blocks,
            omitted_bytes: parser_omitted.saturating_add(emitter.omitted_bytes()),
            truncated_texts: emitter.truncated_texts().saturating_add(parser_truncated),
            ..DoneStats::default()
        },
    })
}

fn broken(error: source::SourceError) -> ConnError {
    match error {
        source::SourceError::Io => ConnError::Broken,
        // 判定用的前缀取数不会把配额用尽到“一个字节也读不到”（配额至少 64 MiB）；真发生了按读完了处理
        source::SourceError::Quota { .. } => ConnError::Broken,
    }
}

fn push_flag(quality: &mut Vec<QualityFlag>, flag: QualityFlag) {
    if !quality.contains(&flag) {
        quality.push(flag);
    }
}

/// 合并解析器与发射器给的质量标记：去重，顺序固定。
fn merge_quality(parts: Vec<Vec<QualityFlag>>) -> Vec<QualityFlag> {
    let mut merged = Vec::new();
    for flag in [
        QualityFlag::PartialFailure,
        QualityFlag::UnparsedFormat,
        QualityFlag::Truncated,
    ] {
        if parts.iter().any(|list| list.contains(&flag)) {
            merged.push(flag);
        }
    }
    for list in parts {
        for flag in list {
            push_flag(&mut merged, flag);
        }
    }
    merged
}

/// `ir-head`：身份字段照抄 `task`（核心以自己的记录为准，规范第 11.3 节），识别结果与解析器来自分派。
pub(crate) fn head_of(
    task: &Task,
    parser: ParserInfo,
    detected: &str,
    encoding: Option<clairmap_contracts::ir::TextEncoding>,
    extension_mismatch: bool,
) -> IrHead {
    IrHead {
        ir_version: IR_VERSION,
        sha256: task.input_sha256.clone(),
        size: task.input_len,
        format: IrHeadFormat {
            detected: detected.to_string(),
            extension_mismatch,
            encoding,
        },
        parser,
    }
}

/// 由分派结果与内容层汇总构造 `done`（`ok`、`failed` 或 `redirect`）。
pub(crate) fn done_for(
    status: DoneStatus,
    redirect_to: Option<MagicFamily>,
    summary: crate::emit::Summary,
) -> Done {
    Done {
        status,
        redirect_to,
        quality: summary.quality,
        stats: summary.stats,
        warnings: summary.warnings,
        password_index: None,
    }
}

/// 内容层的结果加上发射器的汇总：质量标记合并去重（见模块文档）；`outcome.stats` 里的略去字节与截断文本数并入
/// `done.stats`；略去的块数也在这里合并。有略去或截断时 `done.quality` 必须有 `truncated`（规范第 11.2 节）。
pub(crate) fn done_of(outcome: Outcome, summary: crate::emit::Summary) -> Done {
    let quality = merge_quality(vec![outcome.quality, summary.quality]);
    let mut stats = summary.stats;
    stats.omitted_blocks = stats
        .omitted_blocks
        .saturating_add(outcome.stats.omitted_blocks);
    stats.omitted_bytes = stats
        .omitted_bytes
        .saturating_add(outcome.stats.omitted_bytes);
    stats.truncated_texts = stats
        .truncated_texts
        .saturating_add(outcome.stats.truncated_texts);
    let quality = if outcome.stats.omitted_blocks > 0
        || outcome.stats.omitted_bytes > 0
        || outcome.stats.truncated_texts > 0
    {
        let mut quality = quality;
        push_flag(&mut quality, QualityFlag::Truncated);
        quality
    } else {
        quality
    };
    done_for(
        outcome.status,
        outcome.redirect_to,
        crate::emit::Summary {
            quality,
            stats,
            ..summary
        },
    )
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use clairmap_contracts::ir::{BlockKind, TextEncoding};
    use clairmap_contracts::worker::WireBlock;

    use super::config::ConfigFormat;
    use super::*;
    use crate::emit::tests::{MemorySink, decode_blocks, limits};

    pub(crate) fn task_for(input: &[u8], hint: Option<&str>) -> Task {
        Task {
            ocr: None,
            task_id: "01900000-0000-7000-8000-000000000000".into(),
            task_kind: clairmap_contracts::worker::TaskKind::Parse,
            input_len: input.len() as u64,
            input_sha256: crate::input::sha256_hex(input),
            format_hint: hint.map(str::to_string),
            read_block: 65_536,
            limits: limits(),
            passwords: None,
            yara: None,
        }
    }

    /// 一份配置样本：输入、扩展名提示、`detected`、要找到的键与值。
    type ConfigSample<'a> = (&'a [u8], Option<&'a str>, &'a str, &'a str, &'a str);

    /// 一次 `run_with` 的全部产出。
    pub(crate) struct FakeRun {
        pub(crate) head: Option<IrHead>,
        pub(crate) done: Done,
        pub(crate) blocks: Vec<WireBlock>,
        /// `ir-refs` 帧里的外部引用（PRS-005：只记录）。
        pub(crate) refs: Vec<clairmap_contracts::worker::WireExternalRef>,
        /// 发出的帧的种类，按顺序。
        pub(crate) kinds: Vec<FrameKind>,
    }

    /// 用内存源与内存去处跑一遍 `run_with`（与 `run_text` 相同的主体），返回（`ir-head`，`done`，全部块）。
    pub(crate) fn run_fake(
        input: &[u8],
        task: &Task,
        chunk: usize,
    ) -> (Option<IrHead>, Done, Vec<WireBlock>) {
        let run = run_fake_full(input, task, chunk);
        (run.head, run.done, run.blocks)
    }

    /// 同 [`run_fake`]，另外给出外部引用与帧序。
    pub(crate) fn run_fake_full(input: &[u8], task: &Task, chunk: usize) -> FakeRun {
        run_fake_mode(input, task, chunk, false)
    }

    fn run_fake_mode(input: &[u8], task: &Task, chunk: usize, structure: bool) -> FakeRun {
        let data = input.to_vec();
        let mut sink = MemorySink {
            max_frame: task.limits.max_frame as usize,
            ..MemorySink::default()
        };
        let heads = RefCell::new(Vec::new());
        let mut emitter = IrEmitter::new(&task.limits);
        let outcome = {
            let mut blocks = blocks::BlockEmitter::new(&mut emitter)
                .with_structure(structure.then_some(task.limits.max_string as usize));
            run_with(
                || {
                    Ok(source::tests::VecSource::for_task(
                        data.clone(),
                        task,
                        chunk,
                    ))
                },
                &mut blocks,
                &mut sink,
                task,
                &mut |head: &IrHead| {
                    heads.borrow_mut().push(head.clone());
                    Ok(())
                },
            )
            .expect("run_with")
        };
        let summary = emitter.finish(&mut sink).expect("finish");
        let done = done_of(outcome, summary);
        let mut heads = heads.into_inner();
        let head = if heads.is_empty() {
            None
        } else {
            Some(heads.remove(0))
        };
        assert!(heads.is_empty(), "至多一个 ir-head");
        let mut refs = Vec::new();
        for (kind, payload) in &sink.frames {
            if *kind == FrameKind::IrRefs {
                let batch: clairmap_contracts::worker::IrRefs =
                    serde_json::from_slice(payload).expect("ir-refs");
                assert!(batch.children.is_empty(), "text 种类没有子文件");
                refs.extend(batch.external_refs);
            }
        }
        FakeRun {
            head,
            done,
            blocks: decode_blocks(&sink.frames),
            refs,
            kinds: sink.frames.iter().map(|(kind, _)| *kind).collect(),
        }
    }

    #[test]
    fn sbx_006_structure_wire_falls_back_to_the_original_shape_for_old_core() {
        let input = br#"[{"username":"demo","password":"Example#264"}]"#;
        let task = task_for(input, Some("json"));
        let old = run_fake_mode(input, &task, 64, false);
        let new = run_fake_mode(input, &task, 64, true);
        assert_eq!(old.done.status, DoneStatus::Ok);
        assert_eq!(new.done.status, DoneStatus::Ok);
        assert_eq!(old.blocks.len(), 2);
        assert_eq!(new.blocks.len(), old.blocks.len());
        for (legacy, mut block) in old.blocks.into_iter().zip(new.blocks) {
            assert!(legacy.locator.structure.is_none());
            assert!(block.locator.structure.take().is_some());
            assert!(legacy == block, "新版输出只增加协商的结构字段");
        }
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_text_kind_skeleton_has_the_four_parsers_and_a_placeholder_that_fails_cleanly() {
        for parser in parsers::TextParser::ALL {
            assert!(parser.info().id.starts_with("clairmap."));
        }
        // 纯函数现在就能用
        let _ = (
            encoding::SNIFF_BYTES,
            magic::SNIFF_LEN,
            config::CONFIG_MAX_DEPTH,
            table::DELIMITERS,
            strings::STRINGS_BLOCK_BYTES,
            blocks::BlockNo(0),
            dispatch::detected::UNKNOWN,
            source::SourceError::Io,
        );
        assert_eq!(magic::sniff(b"%PDF-1.7"), Some(MagicFamily::Pdf));
        assert!(matches!(
            dispatch::choose(b"%PDF-1.7", Some("pdf"), b"%PDF-1.7".len() as u64),
            dispatch::Decision::Redirect(MagicFamily::Pdf)
        ));
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_plain_text_emits_head_blocks_and_ok_done() {
        let input = "第一段\n\n第二段\n".as_bytes();
        let task = task_for(input, Some("txt"));
        let (head, done, blocks) = run_fake(input, &task, 0);
        let head = head.expect("ir-head");
        assert_eq!(head.sha256, task.input_sha256);
        assert_eq!(head.size, input.len() as u64);
        assert_eq!(head.parser.id, "clairmap.text");
        assert_eq!(head.parser.version, "1");
        assert_eq!(head.format.detected, "text");
        assert_eq!(head.format.encoding, Some(TextEncoding::Utf8));
        assert!(!head.format.extension_mismatch);
        assert_eq!(done.status, DoneStatus::Ok);
        assert!(done.redirect_to.is_none());
        assert!(done.quality.is_empty());
        assert_eq!(done.stats.blocks as usize, blocks.len());
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[1].text, "第二段\n");
        assert_eq!(done.stats.omitted_bytes, 0);
    }

    #[test]
    fn prs_003_sniffed_ragged_tsv_leaves_missing_trailing_cells_empty() {
        let input = b"a\tb\tc\n1\t2\t3\n4\t5\n";
        let task = task_for(input, Some("txt"));
        let (head, done, blocks) = run_fake(input, &task, 0);
        assert_eq!(head.expect("ir-head").format.detected, "tsv");
        assert_eq!(done.status, DoneStatus::Ok);
        assert_eq!(blocks.len(), 9);
        assert!(matches!(
            blocks[0].kind,
            BlockKind::Table {
                rows: 3,
                columns: 3
            }
        ));
        assert!(matches!(
            blocks[8].kind,
            BlockKind::TableCell {
                row: 2,
                column: 1,
                ..
            }
        ));
    }

    #[test]
    fn prs_003_redis_preserves_value_and_source_span() {
        let exact = ["sample:value", "sample==", "sample\\", "\"sample value\""].map(|value| {
            let text = format!("maxmemory 100mb\nappendonly yes\nrequirepass {value}\n");
            let task = task_for(text.as_bytes(), Some("conf"));
            let (head, done, blocks) = run_fake(text.as_bytes(), &task, 0);
            assert_eq!(head.expect("ir-head").format.detected, "ini");
            assert_eq!(done.status, DoneStatus::Ok);
            blocks.iter().any(|block| {
                matches!(&block.kind, BlockKind::KeyValue { key } if key == "requirepass")
                    && block.text == value
                    && block.locator.source_span.is_some_and(|span| {
                        text.get(span.start as usize..span.end as usize) == Some(value)
                    })
            })
        });
        assert_eq!(
            exact, [true; 4],
            "值与原文区间应保留冒号、等号、反斜杠和引号参数"
        );
    }

    #[test]
    fn prs_003_structure_sniff_redis_comment_span_matches_trimmed_text() {
        let input = "  #   注释正文  \nmaxmemory 100mb\nappendonly yes\nrequirepass sample\n";
        let task = task_for(input.as_bytes(), Some("conf"));
        let (head, _, blocks) = run_fake(input.as_bytes(), &task, 0);
        assert_eq!(head.expect("ir-head").format.detected, "ini");
        let comment = blocks.first().expect("注释原文块");
        assert!(comment.text == "注释正文");
        let span = comment.locator.source_span.expect("注释的原文字节区间");
        assert!(
            input.get(span.start as usize..span.end as usize) == Some(comment.text.as_str()),
            "去掉注释前导空白时对应移动原文起点"
        );
    }

    #[test]
    fn prs_003_structure_sniff_redis_cr_and_crlf_have_the_same_lines() {
        for newline in ["\r", "\r\n", "\n"] {
            let input = [
                "# 示例",
                "maxmemory 100mb",
                "appendonly yes",
                "requirepass sample==",
            ]
            .join(newline);
            let task = task_for(input.as_bytes(), Some("conf"));
            let (head, _, blocks) = run_fake(input.as_bytes(), &task, 0);
            assert_eq!(head.expect("ir-head").format.detected, "ini");
            assert_eq!(blocks.len(), 4, "换行 {newline:?}");
            for (index, block) in blocks.iter().enumerate() {
                assert_eq!(block.locator.line_start, Some(index as u32 + 1));
            }
            assert!(blocks[3].text == "sample==");
        }
    }

    #[test]
    fn prs_003_pkcs8_with_long_bmp_friendly_name_is_binary() {
        // OpenSSL 生成的 Ed25519 测试密钥，含 PKCS#9 friendlyName（BMPString）。
        let input = include_bytes!("keys/fixtures/long-friendly-name.p8");
        assert!(keys::looks_like_pkcs8(&input[..64], input.len() as u64));
        assert!(!keys::looks_like_pkcs8(&input[..64], 64));
        let task = task_for(input, Some("p8"));
        let (head, done, blocks) = run_fake(input, &task, 0);
        let head = head.expect("ir-head");
        assert_eq!(head.parser.id, "clairmap.keys");
        assert_eq!(head.format.encoding, None);
        assert_eq!(done.status, DoneStatus::Ok);
        assert!(done.quality.is_empty());
        assert!(blocks.iter().any(|block| {
            matches!(&block.kind, clairmap_contracts::ir::BlockKind::Metadata { name } if name == "private_key.type")
                && block.text == "ed25519"
        }));
    }

    // REQ: ING-010
    #[test]
    fn ing_010_run_text_decodes_every_supported_encoding_end_to_end() {
        let text = "安全服务\npassword = 123456\n";
        let mut utf8_bom = b"\xEF\xBB\xBF".to_vec();
        utf8_bom.extend_from_slice(text.as_bytes());
        let utf16le_bom: Vec<u8> = b"\xFF\xFE"
            .iter()
            .copied()
            .chain(text.encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        let utf16be_bom: Vec<u8> = b"\xFE\xFF"
            .iter()
            .copied()
            .chain(text.encode_utf16().flat_map(u16::to_be_bytes))
            .collect();
        let utf16le: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let utf16be: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
        let gbk: &[u8] = b"\xB0\xB2\xC8\xAB\xB7\xFE\xCE\xF1\npassword = 123456\n";
        let four: &[u8] = b"\x81\x39\xEE\x39\x95\x32\x82\x36\nabc\n";
        let cases: Vec<(Vec<u8>, TextEncoding, String)> = vec![
            (
                text.as_bytes().to_vec(),
                TextEncoding::Utf8,
                text.to_string(),
            ),
            (utf8_bom, TextEncoding::Utf8, text.to_string()),
            (utf16le_bom, TextEncoding::Utf16Le, text.to_string()),
            (utf16be_bom, TextEncoding::Utf16Be, text.to_string()),
            (utf16le, TextEncoding::Utf16Le, text.to_string()),
            (utf16be, TextEncoding::Utf16Be, text.to_string()),
            (gbk.to_vec(), TextEncoding::Gb18030, text.to_string()),
            (
                four.to_vec(),
                TextEncoding::Gb18030,
                "\u{3400}\u{20000}\nabc\n".to_string(),
            ),
        ];
        for (input, encoding, expected) in cases {
            for chunk in [0, 1, 3, 7] {
                let task = task_for(&input, Some("txt"));
                let (head, done, blocks) = run_fake(&input, &task, chunk);
                let head = head.expect("ir-head");
                assert_eq!(head.format.encoding, Some(encoding), "分段 {chunk}");
                assert_eq!(head.format.detected, "text");
                assert_eq!(done.status, DoneStatus::Ok, "分段 {chunk}");
                assert!(done.quality.is_empty(), "分段 {chunk}");
                let joined: String = blocks.iter().map(|b| b.text.as_str()).collect();
                assert_eq!(joined, expected, "分段 {chunk}");
                // 定位指回解码后的文本
                for block in &blocks {
                    let span = block.locator.source_span.expect("span");
                    assert_eq!(
                        &expected[span.start as usize..span.end as usize],
                        block.text
                    );
                }
            }
        }
    }

    // REQ: PRS-002
    #[test]
    fn prs_002_redirect_for_families_with_a_later_parser_and_mismatch_flag_in_head() {
        // pdf：redirect，不发 ir-head
        let pdf = b"%PDF-1.7\n%\xE2\xE3\xCF\xD3\n";
        let task = task_for(pdf, Some("pdf"));
        let (head, done, blocks) = run_fake(pdf, &task, 0);
        assert!(head.is_none());
        assert!(blocks.is_empty());
        assert_eq!(done.status, DoneStatus::Redirect);
        assert_eq!(done.redirect_to, Some(MagicFamily::Pdf));
        assert_eq!(done.stats.blocks, 0);
        // `.txt` 实为 PDF：改派时也要带族
        let task = task_for(pdf, Some("txt"));
        let (head, done, _) = run_fake(pdf, &task, 0);
        assert!(head.is_none());
        assert_eq!(done.redirect_to, Some(MagicFamily::Pdf));
        // `.pdf` 实为文本：解析，ir-head 标扩展名不符
        let text = b"plain text\n";
        let task = task_for(text, Some("pdf"));
        let (head, done, _) = run_fake(text, &task, 0);
        let head = head.expect("ir-head");
        assert_eq!(done.status, DoneStatus::Ok);
        assert!(head.format.extension_mismatch);
        assert_eq!(head.format.detected, "text");
        // `.txt` 实为 SQLite：字符串兜底，detected 是族名，标不符与 unparsed_format
        let sqlite = b"SQLite format 3\x00\x10\x00\x01\x01\x00@ 20\x00\x00\x00\x00\x00\x00\x00CREATE TABLE t(x)\x00";
        let task = task_for(sqlite, Some("txt"));
        let (head, done, blocks) = run_fake(sqlite, &task, 0);
        let head = head.expect("ir-head");
        assert_eq!(head.parser.id, "clairmap.strings");
        assert_eq!(head.format.detected, "sqlite");
        assert!(head.format.extension_mismatch);
        assert!(head.format.encoding.is_none());
        assert_eq!(done.status, DoneStatus::Ok);
        assert_eq!(done.quality, [QualityFlag::UnparsedFormat]);
        assert!(!blocks.is_empty(), "字符串进了 IR");
        assert!(
            blocks
                .iter()
                .all(|b| b.origin == clairmap_contracts::ir::TextOrigin::Strings)
        );
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_partial_failure_unparsed_format_and_truncated_flags() {
        // partial_failure：前 1 MiB 合法、之后有非法字节
        let mut input = "测".repeat(1024 * 1024 / 3).into_bytes();
        input.extend_from_slice(b"\xFF\n");
        let task = task_for(&input, Some("log"));
        let (head, done, _) = run_fake(&input, &task, 1 << 16);
        assert_eq!(
            head.expect("head").format.encoding,
            Some(TextEncoding::Utf8)
        );
        assert_eq!(done.status, DoneStatus::Ok);
        assert_eq!(done.quality, [QualityFlag::PartialFailure]);

        // unparsed_format：认不出的二进制
        let binary = vec![0xFFu8; 300];
        let task = task_for(&binary, None);
        let (head, done, _) = run_fake(&binary, &task, 0);
        assert_eq!(head.expect("head").format.detected, "unknown");
        assert_eq!(done.quality, [QualityFlag::UnparsedFormat]);

        // truncated：块数到上限
        let text = "x\n".repeat(1000);
        let mut task = task_for(text.as_bytes(), Some("txt"));
        task.limits.max_blocks = 3;
        let (_, done, blocks) = run_fake(text.as_bytes(), &task, 2);
        assert_eq!(blocks.len(), 3);
        assert_eq!(done.status, DoneStatus::Ok);
        assert_eq!(done.quality, [QualityFlag::Truncated]);
        assert!(done.stats.omitted_bytes > 0);

        // truncated：取数配额用尽（30 万字节的输入最多读到 98_304 字节：24 次 × 4096）
        let text = "一\n".repeat(100_000);
        let mut task = task_for(text.as_bytes(), Some("log"));
        task.limits.max_read = 4096;
        task.limits.read_quota = 100_000;
        task.read_block = 4096;
        let (_, done, _) = run_fake(text.as_bytes(), &task, 4096);
        assert_eq!(done.status, DoneStatus::Ok);
        assert_eq!(done.quality, [QualityFlag::Truncated]);
        assert_eq!(done.stats.omitted_bytes, text.len() as u64 - 98_304);
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_digest_mismatch_fails_and_quota_truncation_does_not_check() {
        let text = b"hello\nworld\n";
        let mut task = task_for(text, Some("txt"));
        task.input_sha256 = "0".repeat(64);
        let (_, done, _) = run_fake(text, &task, 0);
        assert_eq!(
            done.status,
            DoneStatus::Failed,
            "读完而 SHA-256 不符：failed"
        );
        assert!(done.quality.is_empty());

        // 配额用尽：没读完不自查，状态 ok、标 truncated
        let text = "x\n".repeat(5000);
        let mut task = task_for(text.as_bytes(), Some("txt"));
        task.limits.max_read = 4096;
        task.limits.read_quota = 8192;
        task.read_block = 4096;
        let (_, done, _) = run_fake(text.as_bytes(), &task, 4096);
        assert_eq!(done.status, DoneStatus::Ok);
        assert_eq!(done.quality, [QualityFlag::Truncated]);
        assert_eq!(done.stats.omitted_bytes, text.len() as u64 - 8192);
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_config_fallback_rereads_the_input_as_line_groups_with_partial_failure() {
        // 语法错误的 JSON：clairmap.config 决定退回前不发任何块；这里从头重读、按行组分块，标 partial_failure。
        // ir-head 已发出且仍是 clairmap.config / json（块 ID 的输入随之固定）
        let broken = b"{\n  \"a\": 1,\n  \"b\" : ::\n}\n";
        let task = task_for(broken, Some("json"));
        let (head, done, blocks) = run_fake(broken, &task, 3);
        let head = head.expect("ir-head");
        assert_eq!(head.parser.id, "clairmap.config");
        assert_eq!(head.format.detected, "json");
        assert_eq!(done.status, DoneStatus::Ok);
        assert_eq!(done.quality, [QualityFlag::PartialFailure]);
        let joined: String = blocks.iter().map(|b| b.text.as_str()).collect();
        assert_eq!(joined, String::from_utf8_lossy(broken));
        assert!(
            blocks
                .iter()
                .all(|b| matches!(b.kind, clairmap_contracts::ir::BlockKind::Paragraph)),
            "退回后只有行组 paragraph，没有半份 key_value"
        );
        assert_eq!(done.stats.blocks as usize, blocks.len());
        // 超过 64 MiB 的输入同样退回（那里是流式的）
        // 深嵌套超过上限也退回
        let deep = format!("{}{}", "[".repeat(70), "]".repeat(70));
        let task = task_for(deep.as_bytes(), Some("json"));
        let (head, done, _) = run_fake(deep.as_bytes(), &task, 0);
        assert_eq!(head.expect("head").parser.id, "clairmap.config");
        assert_eq!(done.quality, [QualityFlag::PartialFailure]);
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_every_config_format_runs_through_run_text() {
        // 八种格式各一份：扩展名分派到 clairmap.config，detected 是格式名，产出 key_value 块，没有标记
        let cases: Vec<(Option<&str>, ConfigFormat, ConfigSample<'_>)> = vec![
            (Some("json"), ConfigFormat::Json, (b"{\"server\": {\"port\": 8080}, \"name\": \"\\u670d\\u52a1\"}\n", Some("json"), "json", "server.port", "8080")),
            (Some("yaml"), ConfigFormat::Yaml, ("# 注释\nserver:\n  port: 8080\n  host: localhost\n".as_bytes(), Some("yaml"), "yaml", "server.host", "localhost")),
            (Some("yml"), ConfigFormat::Yaml, (b"a: 1\nb: 2\n", Some("yml"), "yaml", "b", "2")),
            (Some("toml"), ConfigFormat::Toml, (b"[server]\nport = 8080\n# note\n", Some("toml"), "toml", "server.port", "8080")),
            (Some("xml"), ConfigFormat::Xml, (b"<c><server port=\"8080\"/></c>\n", Some("xml"), "xml", "c[0].server[0].@port", "8080")),
            (Some("plist"), ConfigFormat::PlistXml, (b"<?xml version=\"1.0\"?><plist version=\"1.0\"><dict><key>a</key><string>1</string></dict></plist>\n", Some("plist"), "plist", "plist[0].dict[0].string[0]", "1")),
            (Some("ini"), ConfigFormat::Ini, (b"[db]\nport = 5432\n; comment\n", Some("ini"), "ini", "db.port", "5432")),
            (Some("conf"), ConfigFormat::Ini, (b"[db]\nport = 5432\n", Some("conf"), "ini", "db.port", "5432")),
            (Some("properties"), ConfigFormat::Properties, (b"db.port = 5432\n# c\n", Some("properties"), "properties", "db.port", "5432")),
            (Some("env"), ConfigFormat::DotEnv, (b"# c\nDB_PORT=5432\n", Some("env"), "dotenv", "DB_PORT", "5432")),
        ];
        for (hint, format, (input, _, detected, key, value)) in cases {
            if hint != Some("conf") {
                assert_eq!(
                    ConfigFormat::for_extension(hint.unwrap()),
                    Some(format),
                    "{hint:?}"
                );
            }
            for chunk in [0, 3] {
                let task = task_for(input, hint);
                let (head, done, blocks) = run_fake(input, &task, chunk);
                let head = head.expect("ir-head");
                assert_eq!(head.parser.id, "clairmap.config", "{hint:?}");
                assert_eq!(head.format.detected, detected, "{hint:?}");
                assert_eq!(head.format.encoding, Some(TextEncoding::Utf8));
                assert_eq!(done.status, DoneStatus::Ok, "{hint:?}");
                assert!(done.quality.is_empty(), "{hint:?}: {:?}", done.quality);
                assert!(done.stats.blocks > 0);
                let found = blocks.iter().any(|b| match &b.kind {
                    clairmap_contracts::ir::BlockKind::KeyValue { key: k } => {
                        k == key && b.text == value
                    }
                    _ => false,
                });
                assert!(found, "{hint:?}: 没有键 {key}，块数 {}", blocks.len());
                assert!(
                    blocks.iter().all(|b| b.locator.line_start.is_some()),
                    "{hint:?}: 带行号"
                );
            }
        }
    }

    // REQ: PRS-002
    #[test]
    fn prs_002_config_without_extension_is_dispatched_by_content() {
        let cases: Vec<(&[u8], &str)> = vec![
            (b"{\"a\": 1}\n", "json"),
            (b"server:\n  port: 1\n", "yaml"),
            (b"<?xml version=\"1.0\"?><a b=\"c\"/>\n", "xml"),
            (b"[main]\nkey = value\n", "ini"),
        ];
        for (input, detected) in cases {
            let task = task_for(input, None);
            let (head, done, blocks) = run_fake(input, &task, 0);
            let head = head.expect("ir-head");
            assert_eq!(head.parser.id, "clairmap.config");
            assert_eq!(head.format.detected, detected);
            assert!(!head.format.extension_mismatch);
            assert!(done.quality.is_empty());
            assert!(
                blocks
                    .iter()
                    .any(|b| matches!(b.kind, clairmap_contracts::ir::BlockKind::KeyValue { .. }))
            );
        }
    }

    // REQ: ING-010
    #[test]
    fn ing_010_config_files_in_gb18030_and_utf16_decode_like_plain_text() {
        // 同一份内容分别走配置解析器与 clairmap.text：编码判定一致，文字一致
        let ini_gb: &[u8] = b"[db]\r\nuser = root\r\nname = \xB0\xB2\xC8\xAB\xB7\xFE\xCE\xF1\r\n";
        let yaml16: Vec<u8> = b"\xFF\xFE"
            .iter()
            .copied()
            .chain(
                "name: 安全服务\nport: 8080\n"
                    .encode_utf16()
                    .flat_map(u16::to_le_bytes),
            )
            .collect();
        let toml16be: Vec<u8> = b"\xFE\xFF"
            .iter()
            .copied()
            .chain(
                "[a]\nx = \"中文\"\n"
                    .encode_utf16()
                    .flat_map(u16::to_be_bytes),
            )
            .collect();
        let cases: Vec<(TextEncoding, ConfigSample<'_>)> = vec![
            (
                TextEncoding::Gb18030,
                (ini_gb, Some("ini"), "ini", "db.name", "安全服务"),
            ),
            (
                TextEncoding::Utf16Le,
                (&yaml16, Some("yaml"), "yaml", "name", "安全服务"),
            ),
            (
                TextEncoding::Utf16Be,
                (&toml16be, Some("toml"), "toml", "a.x", "中文"),
            ),
        ];
        for (encoding, (input, hint, detected, key, value)) in cases {
            let task = task_for(input, hint);
            let (head, done, blocks) = run_fake(input, &task, 5);
            let head = head.expect("ir-head");
            assert_eq!(head.format.detected, detected);
            assert_eq!(head.format.encoding, Some(encoding), "{detected}");
            assert_eq!(done.status, DoneStatus::Ok);
            assert!(done.quality.is_empty(), "{detected}: {:?}", done.quality);
            let found = blocks.iter().any(|b| match &b.kind {
                clairmap_contracts::ir::BlockKind::KeyValue { key: k } => {
                    k == key && b.text == value
                }
                _ => false,
            });
            assert!(found, "{detected}: {key} 没有解出 {value}");
            // 走 clairmap.text（忽略扩展名的内容判定，用 txt）：同样的编码判定，文字里能看到同一句
            let plain_task = task_for(input, Some("txt"));
            let (plain_head, _, plain_blocks) = run_fake(input, &plain_task, 5);
            assert_eq!(
                plain_head.expect("head").format.encoding,
                Some(encoding),
                "{detected}"
            );
            let joined: String = plain_blocks.iter().map(|b| b.text.as_str()).collect();
            assert!(joined.contains(value), "{detected}: {joined:?}");
            assert!(!joined.contains('\u{FEFF}'), "BOM 不进解码后的文本");
        }
    }

    // REQ: PRS-005
    #[test]
    fn prs_005_external_references_in_config_values_are_reported_not_followed() {
        let xml = b"<?xml version=\"1.0\"?>\n<?xml-stylesheet type=\"text/xsl\" href=\"http://example.com/a.xsl\"?>\n<!DOCTYPE c SYSTEM \"file://server/share/d.dtd\" [<!ENTITY e \"x\">]>\n<c xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:schemaLocation=\"http://example.com/x http://example.com/x.xsd\"><u>&e;</u><v>\\\\srv\\share\\f.txt</v></c>\n";
        let task = task_for(xml, Some("xml"));
        let run = run_fake_full(xml, &task, 7);
        assert_eq!(run.head.expect("head").parser.id, "clairmap.config");
        assert_eq!(run.done.status, DoneStatus::Ok);
        let targets: Vec<&str> = run.refs.iter().map(|r| r.target.as_str()).collect();
        assert!(targets.contains(&"http://example.com/a.xsl"), "{targets:?}");
        assert!(
            targets.contains(&"file://server/share/d.dtd"),
            "{targets:?}"
        );
        assert!(targets.contains(&"http://example.com/x.xsd"), "{targets:?}");
        assert!(run.refs.iter().all(|r| r.block.is_none()));
        // 实体只识别不展开：正文里的 &e; 原样留着（展开会变成 x）；UNC 路径只是值，不访问；帧序：块在前，引用在后
        let value_of = |key: &str| {
            run.blocks
                .iter()
                .find(|b| matches!(&b.kind, clairmap_contracts::ir::BlockKind::KeyValue { key: k } if k == key))
                .map(|b| b.text.clone())
        };
        assert_eq!(value_of("c[0].u[0]").as_deref(), Some("&e;"));
        assert_eq!(
            value_of("c[0].v[0]").as_deref(),
            Some("\\\\srv\\share\\f.txt")
        );
        let last_blocks = run
            .kinds
            .iter()
            .rposition(|k| *k == FrameKind::IrBlocks)
            .expect("块帧");
        let first_refs = run
            .kinds
            .iter()
            .position(|k| *k == FrameKind::IrRefs)
            .expect("引用帧");
        assert!(last_blocks < first_refs, "{:?}", run.kinds);
        assert_eq!(run.done.stats.external_refs as usize, run.refs.len());
        // ini / properties 里的 URL 只是值，不是外部引用
        let ini = b"[u]\nurl = http://example.com/x\n";
        let task = task_for(ini, Some("ini"));
        let run = run_fake_full(ini, &task, 0);
        assert!(run.refs.is_empty());
        assert!(run.kinds.contains(&FrameKind::IrBlocks));
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_config_truncation_and_bad_bytes_merge_into_done_stats() {
        // 值超过解析阶段的上限（1 MiB）：截掉的字节数与截断文本数进 done.stats，标 truncated
        let json = format!("{{\"k\": \"{}\"}}\n", "x".repeat(2 * 1024 * 1024));
        let task = task_for(json.as_bytes(), Some("json"));
        let (_, done, blocks) = run_fake(json.as_bytes(), &task, 1 << 20);
        assert_eq!(done.status, DoneStatus::Ok);
        assert_eq!(done.quality, [QualityFlag::Truncated]);
        assert_eq!(done.stats.blocks as usize, blocks.len());
        let kept = blocks.iter().map(|b| b.text.len() as u64).sum::<u64>();
        assert!(kept > 0);
        assert_eq!(
            done.stats.omitted_bytes,
            2 * 1024 * 1024 - kept,
            "解析阶段截掉的 + 发射器截掉的 = 全部没发出去的"
        );
        assert!(done.stats.truncated_texts >= 1);
        // 混进坏字节的配置（2 KiB 的 ini 里 1 处坏字节：符合“少量不合法”）：与 clairmap.text 一致，标 partial_failure，其余照常
        let mut ini = b"[db]\nname = \xB0\xB2\xC8\xAB\xB7\xFE\xCE\xF1\nport = 1\n".to_vec();
        for i in 0..100 {
            ini.extend_from_slice(format!("key{i} = value{i}\n").as_bytes());
        }
        ini[11] = 0xFF;
        let task = task_for(&ini, Some("ini"));
        let (head, done, blocks) = run_fake(&ini, &task, 0);
        assert_eq!(
            head.expect("head").format.encoding,
            Some(TextEncoding::Gb18030)
        );
        assert_eq!(done.quality, [QualityFlag::PartialFailure]);
        let joined: String = blocks.iter().map(|b| b.text.as_str()).collect();
        assert!(
            joined.contains("\u{FFFD}安全服务"),
            "坏字节换成 U+FFFD，后面的字照常"
        );
        assert!(joined.contains("value99"));
        assert!(blocks.iter().any(|b| matches!(&b.kind, clairmap_contracts::ir::BlockKind::KeyValue { key } if key == "db.port")));
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_table_stats_are_merged_into_done_without_double_counting() {
        // 正常的 csv：没有略去，没有标记
        let csv = b"a,b\n1,2\n3,4\n";
        let task = task_for(csv, Some("csv"));
        let (head, done, blocks) = run_fake(csv, &task, 0);
        assert_eq!(head.expect("head").parser.id, "clairmap.table");
        assert_eq!(done.status, DoneStatus::Ok);
        assert!(!blocks.is_empty());
        assert!(done.quality.is_empty());
        assert_eq!(done.stats.blocks as usize, blocks.len());
        assert_eq!(done.stats.omitted_bytes, 0);
        assert_eq!(done.stats.truncated_texts, 0);

        // 超过单块上限的字段：解析器截掉的 3976 字节与截断文本数并入 done.stats，标 truncated（clairmap.table 自己的用例
        // 断言的是 outcome.stats.omitted_bytes = 3976、summary.stats.omitted_bytes = 0、truncated_texts = 1）
        let text = format!("a,{},b\n", "x".repeat(5000));
        let mut task = task_for(text.as_bytes(), Some("csv"));
        task.limits.max_block_text = 1024;
        let (_, done, _) = run_fake(text.as_bytes(), &task, 100);
        assert_eq!(done.status, DoneStatus::Ok);
        assert_eq!(done.quality, [QualityFlag::Truncated]);
        assert_eq!(done.stats.omitted_bytes, 3976);
        assert_eq!(done.stats.truncated_texts, 1);

        // 取数配额用尽：clairmap.table 自己经 skip 记了没读的字节，这里不重复记
        let text = "1,abc\n".repeat(5000);
        let mut task = task_for(text.as_bytes(), Some("csv"));
        task.limits.max_read = 4096;
        task.limits.read_quota = 8192;
        task.read_block = 4096;
        let (_, done, _) = run_fake(text.as_bytes(), &task, 4096);
        assert_eq!(done.status, DoneStatus::Ok);
        assert_eq!(done.quality, [QualityFlag::Truncated]);
        assert_eq!(done.stats.omitted_bytes, text.len() as u64 - 8192);
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_a_log_with_a_few_bad_bytes_is_still_text_with_partial_failure() {
        let mut log = Vec::new();
        while log.len() < 100 * 1024 {
            log.extend_from_slice("2026-12-02 10:00:00 用户 root 登录成功\n".as_bytes());
        }
        log[50_000] = 0xFF; // 一个 ASCII 数字
        log[70_000] = 0xFF; // “户”的最后一个字节
        let task = task_for(&log, Some("log"));
        let (head, done, blocks) = run_fake(&log, &task, 64 * 1024);
        assert_eq!(
            head.expect("head").format.encoding,
            Some(TextEncoding::Utf8)
        );
        assert_eq!(done.status, DoneStatus::Ok);
        assert_eq!(done.quality, [QualityFlag::PartialFailure]);
        assert!(done.stats.blocks > 10);
        let joined: String = blocks.iter().map(|b| b.text.as_str()).collect();
        assert!(
            joined.matches('\u{FFFD}').count() >= 2,
            "两个坏字节都换成了 U+FFFD"
        );
        assert!(joined.contains("登录成功"));
        // 坏字节多了（9 处）就按二进制走字符串兜底
        let mut worse = log.clone();
        for i in 0..7 {
            worse[10_000 + i * 1000] = 0xFF;
        }
        let task = task_for(&worse, Some("log"));
        let (head, done, _) = run_fake(&worse, &task, 0);
        assert_eq!(head.expect("head").parser.id, "clairmap.strings");
        assert_eq!(done.quality, [QualityFlag::UnparsedFormat]);
    }

    // REQ: SBX-005
    #[test]
    fn sbx_005_a_single_huge_line_is_processed_with_bounded_buffers_and_nothing_lost() {
        // 16 MiB 的单行日志（评测集的 1 GB 单行同一条路径）：每次取数 1 MiB，块按帧预算切开，一块不少、不标 truncated
        let line_len = 16 * 1024 * 1024 + 3;
        let mut input = vec![b'x'; line_len];
        input.push(b'\n');
        input.extend_from_slice("尾行\n".as_bytes());
        let task = task_for(&input, Some("log"));
        let (head, done, blocks) = run_fake(&input, &task, 1024 * 1024);
        assert_eq!(head.expect("head").format.detected, "log");
        assert_eq!(done.status, DoneStatus::Ok);
        assert!(done.quality.is_empty(), "{}", done.quality.len());
        assert!(
            blocks.len() > 14 && blocks.len() <= 18,
            "{} 块",
            blocks.len()
        );
        for block in &blocks[..blocks.len() - 1] {
            assert_eq!(
                (block.locator.line_start, block.locator.line_end),
                (Some(1), Some(1))
            );
            assert!(block.text.len() <= 1024 * 1024);
        }
        // 最后一块是这一行的余下部分加上下一行（行组模式）
        let last = blocks.last().expect("last");
        assert!(last.text.ends_with("\n尾行\n"));
        assert_eq!(
            (last.locator.line_start, last.locator.line_end),
            (Some(1), Some(2))
        );
        let spans: Vec<_> = blocks
            .iter()
            .map(|b| b.locator.source_span.expect("span"))
            .collect();
        assert_eq!(spans[0].start, 0);
        for pair in spans.windows(2) {
            assert_eq!(pair[0].end, pair[1].start);
        }
        assert_eq!(spans.last().unwrap().end as usize, input.len());
        let total: usize = blocks.iter().map(|b| b.text.len()).sum();
        assert_eq!(total, input.len(), "一块不少");
        assert_eq!(done.stats.blocks as usize, blocks.len());
        assert_eq!(done.stats.truncated_texts, 0);
    }

    // REQ: SBX-006
    #[test]
    fn sbx_006_run_text_over_a_real_conn_follows_the_protocol() {
        use std::io::Cursor;

        use clairmap_contracts::worker::{
            Hello, NetCheck, ReadRequest, WORKER_PROTOCOL_VERSION, WorkerKind,
        };

        use crate::input::{Next, ReadPlan};

        let pattern: &[u8] = b"a\nbc\n\xE4\xB8\xAD\xE6\x96\x87\n";
        let input: Vec<u8> = pattern.iter().copied().cycle().take(70_000).collect();
        let task = task_for(&input, Some("txt"));
        // 核心一侧预先按同样的取数计划备好数据帧（hello 由 worker 发，这里只需要 task 与 data）
        let mut core = Vec::new();
        crate::kinds::text::tests::push_frame(
            &mut core,
            FrameKind::Task,
            &serde_json::to_vec(&task).expect("task"),
        );
        let mut plan = ReadPlan::new(&task);
        while let Next::Read { offset, len } = plan.next() {
            crate::kinds::text::tests::push_frame(
                &mut core,
                FrameKind::Data,
                &input[offset as usize..(offset + u64::from(len)) as usize],
            );
        }
        let hello = Hello {
            protocol: WORKER_PROTOCOL_VERSION,
            worker_kind: WorkerKind::Text,
            worker_version: "0.1.0".into(),
            locked: true,
            self_applied: Vec::new(),
            landlock_abi: 0,
            net_check: NetCheck::AfdEndpointDenied,
        };
        let mut out = Vec::new();
        {
            let mut conn = Conn::new(Cursor::new(core), &mut out, crate::protocol::Role::Task);
            run_session(&mut conn, &hello, false).expect("session");
        }
        let frames = split(&out);
        let kinds: Vec<FrameKind> = frames.iter().map(|(k, _)| *k).collect();
        assert_eq!(kinds[0], FrameKind::Hello);
        assert_eq!(*kinds.last().expect("done"), FrameKind::Done);
        assert_eq!(kinds.iter().filter(|k| **k == FrameKind::IrHead).count(), 1);
        assert!(kinds.contains(&FrameKind::IrBlocks));
        // read 帧在 ir-head 之前（判定用），也在之后（解析用），顺序取数
        let mut offset = 0_u64;
        let mut head_at = None;
        for (i, (kind, payload)) in frames.iter().enumerate() {
            if *kind == FrameKind::Read {
                let read: ReadRequest = serde_json::from_slice(payload).expect("read");
                assert_eq!(read.offset, offset);
                offset += u64::from(read.len);
            }
            if *kind == FrameKind::IrHead && head_at.is_none() {
                head_at = Some(i);
            }
        }
        assert_eq!(offset, input.len() as u64);
        let head_at = head_at.expect("ir-head");
        assert!(
            frames[..head_at].iter().any(|(k, _)| *k == FrameKind::Read),
            "判定先取一段"
        );
        let head: IrHead = serde_json::from_slice(&frames[head_at].1).expect("ir-head");
        assert_eq!(head.parser.id, "clairmap.text");
        let done: Done = serde_json::from_slice(&frames.last().expect("done").1).expect("done");
        assert_eq!(done.status, DoneStatus::Ok);
        assert_eq!(done.stats.blocks as usize, decode_blocks(&frames).len());
        assert!(done.stats.blocks > 0);
        let total: u64 = frames.iter().map(|(_, p)| p.len() as u64).sum();
        assert!(total <= task.limits.max_output);
        assert!(
            !frames.iter().any(|(k, _)| *k == FrameKind::IrRefs),
            "纯文本不发 ir-refs"
        );
    }

    fn split(mut bytes: &[u8]) -> Vec<(FrameKind, Vec<u8>)> {
        let mut out = Vec::new();
        while !bytes.is_empty() {
            let raw: [u8; 5] = bytes[..5].try_into().expect("帧头");
            let header = clairmap_contracts::worker::FrameHeader::decode(
                raw,
                clairmap_contracts::worker::MAX_FRAME_BYTES,
            )
            .expect("合格的帧头");
            let len = header.len as usize;
            out.push((header.kind, bytes[5..5 + len].to_vec()));
            bytes = &bytes[5 + len..];
        }
        out
    }

    pub(crate) fn push_frame(out: &mut Vec<u8>, kind: FrameKind, payload: &[u8]) {
        let len = u32::try_from(payload.len()).expect("长度");
        out.extend_from_slice(&clairmap_contracts::worker::FrameHeader { kind, len }.encode());
        out.extend_from_slice(payload);
    }
}
