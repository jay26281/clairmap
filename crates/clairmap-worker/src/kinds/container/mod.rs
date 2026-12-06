//! `container` 种类（ADR-0036 D60 第 1–3 点、D65、D66、D70；sandbox.md 第 8、10 节）：处理压缩包与以 ZIP / OLE 为外壳的
//! 办公文档、工作簿、邮件、版式、移动应用包，把成员作为子文件发回核心。
//!
//! # 任务入口与分派
//!
//! [`run_container`] 是本种类处理一个任务的全部：取开头一段判定魔数族；ZIP 读中央目录的条目名、OLE 读目录里的流名，
//! 用 [`subtype`] 细分；按细分结果交给对应解析器的入口（各文件里的签名是约定，函数体归各自的轨道）；解析器经
//! [`emit::FrameChildSink`] 把成员作为子文件发回、经 [`crate::kinds::text::blocks::BlockEmitter`] 发 IR 块；
//! 最后发 `ir-refs` 与 `done`。
//!
//! - 细分出本版没有解析器的类型（odt、odp、老版 Visio）：以 `unsupported` 结束，
//!   `redirect_to` 是细分族，不发 IR；
//! - 认不出子类型的 OLE（Windows Installer 等）：由 `clairmap.identify` 列出流名，以 `ok` 结束；
//! - 整体加密的 Office 2007+（OLE 里的 `EncryptionInfo` 与 `EncryptedPackage`）：[`encrypted`] 用候选口令解开，明文包在
//!   同一进程里交给 docx / pptx / 工作簿的解析器（ADR-0038 D87 第 4 点）；都不对是 `password_required`；本版不解的加密方式
//!   由 `clairmap.identify` 只识别，带质量标记 `encrypted`；
//! - 声明成邮件类扩展名（`eml`、`mht` / `mhtml`）而内容是文本：交给 `clairmap.mail`；其余不是容器格式的内容（声明的扩展名与
//!   内容不符）：以 `redirect` 结束，核心改派给能处理它的种类（文本类走 `text` 种类）。
//!
//! 解析器由各轨道实现并已全部接入（切片 5 第二轮）。解析器在末尾发自己找到的外部引用（`ir-refs`），入口随后再发子文件引用：
//! 协议允许多个 `ir-refs` 帧，`IrEmitter::refs` 的计数与上限按各次累计。
//!
//! # 子模块与属主
//!
//! | 文件 | 内容 | 轨道 |
//! |---|---|---|
//! | `parsers.rs` | 七个解析器的 ID 与版本（与核心的登记同一张表） | 冻结 |
//! | `subtype.rs` | ZIP / OLE 的细分（条目名、流名 → 细分类型） | P（第一波） |
//! | `input.rs` | 可寻址输入（`Read + Seek`，按块取数、缓存至多 8 块；已实现） | A1 维护 |
//! | `emit.rs` | 子文件发射器（`child` 帧 + 数据帧、边发边算 SHA-256；已实现） | P（第一波） |
//! | `passwords.rs` | 候选口令取用（按下标；ZIP 传统加密先 UTF-8 再 GB18030） | P（第一波） |
//! | `archive.rs` | `clairmap.archive`：zip、7z、tar、gzip、bzip2、xz（RAR 分支转给 `rar.rs`） | A1 |
//! | `rar.rs` | RAR（`clairmap.archive` 的 RAR 分支，单独成文件） | A2 |
//! | `workbook.rs` | `clairmap.workbook`：xlsx / xlsm / xlsb / xls / et / ods | W |
//! | `mail.rs` | `clairmap.mail`：eml、msg、mht / mhtml（HTML 部分复用 `kinds::text::html`） | M |
//! | `visio.rs` | `clairmap.visio`：vsdx | G |
//! | `ofd.rs` | `clairmap.ofd`：ofd | G |
//! | `app.rs` | `clairmap.app`：apk、aab、xapk / apks、ipa、hap、wxapkg | APP |
//! | `docx.rs` | `clairmap.docx`：docx、docm、dotx、dotm（切片 7，ADR-0038 D82、D83） | 切片 7 |
//! | `pptx.rs` | `clairmap.pptx`：pptx、pptm、ppsx、potx（切片 7） | 切片 7 |
//! | `office.rs` | docx 与 pptx 共用的 OOXML 部件读取、关系表、属性、宏、子文件与缓冲块 | 切片 7 |
//! | `legacy.rs` | doc 与 ppt 共用的 OLE 读取：流、属性、宏、BLIP 图片、内嵌对象、字符串兜底 | 切片 7 |
//! | `doc.rs` | `clairmap.doc`：doc、dot、wps（切片 7） | 切片 7 |
//! | `ppt.rs` | `clairmap.ppt`：ppt、pps、dps（切片 7） | 切片 7 |
//! | `encrypted.rs` | 整体加密的 OOXML：读 `EncryptionInfo`、试候选口令、解开 `EncryptedPackage`、交给 docx / pptx / 工作簿（ADR-0038 D87 第 4 点） | 切片 7 |
//! | 本文件 | 任务入口 [`run_container`] 与分派（按 `magic` + 细分接上各解析器入口；读条目名 / 流名的最小读取器也在这里） | P |
//!
//! 代码要求（AGENTS.md、common.md）：成员名与附件名是不可信文本，从不当作文件系统路径使用；不 panic、不无界分配或递归；
//! 各项限额内截断并报告；明文不写标准错误、不进任何日志。本 crate 不写 `unsafe`。

pub(crate) mod app;
pub(crate) mod archive;
pub(crate) mod doc;
pub(crate) mod docx;
pub(crate) mod emit;
pub(crate) mod encrypted;
pub(crate) mod input;
pub(crate) mod legacy;
pub(crate) mod mail;
pub(crate) mod ofd;
pub(crate) mod office;
pub(crate) mod parsers;
pub(crate) mod passwords;
pub(crate) mod ppt;
pub(crate) mod pptx;
pub(crate) mod rar;
pub(crate) mod subtype;
pub(crate) mod visio;
pub(crate) mod workbook;

use std::cell::RefCell;
use std::io::{Read, Seek, SeekFrom, Write};
use std::rc::Rc;

use clairmap_contracts::ir::{BlockKind, Locator, MemberEntry, QualityFlag};
use clairmap_contracts::worker::{
    Done, DoneStats, DoneStatus, DoneWarnings, Hello, IrHead, MagicFamily, Task,
};

use self::emit::ChildSink;
use self::input::{BlockSource, SeekableInput};
use crate::emit::{IrEmitter, Summary};
use crate::frame::{Conn, ConnError, IrSink};
use crate::kinds::text::blocks::{BlockEmitter, BlockSpec};
use crate::kinds::text::dispatch::family_name;
use crate::kinds::text::magic;
use crate::kinds::text::{encoding, head_of};

/// 容器类解析器共用的产出（与 `text` 种类的 `Outcome` 同构）：结束方式、改派或细分族、质量标记、要并入 `done.stats`
/// 的计数，以及可用的候选口令下标。`status` 取 `ok`、`unsupported`（细分后认出但本版没有解析器，`redirect_to` 是细分族）、
/// `password_required`（加密且候选口令都不对）、`archive_limit`（worker 判定的炸弹特征，D62 第 2 点）；`failed` 只用于
/// 无法继续的解析错误。
///
/// `stats` 里由解析器自己记的 `omitted_bytes`、`omitted_children`（因预算或炸弹判定没有回传的子文件）、`truncated_texts`
/// 由入口并入 `done.stats`；`blocks` 与 `external_refs` 以发射器实际发出的计数为准，不从这里并入（解析器发外部引用也经
/// 发射器，已经计过）。
pub(crate) struct Outcome {
    pub(crate) status: DoneStatus,
    pub(crate) redirect_to: Option<MagicFamily>,
    pub(crate) quality: Vec<QualityFlag>,
    pub(crate) stats: DoneStats,
    /// 可用的候选口令在 `task.passwords` 里的下标（D63 第 1 点；wxapkg 的 AppID 候选也在那份列表里，D70 第 6 点）。
    /// 入口写进 `done.password_index`，只在 `ok` 与 `password_required` 下带。
    pub(crate) password_index: Option<u32>,
}

/// 容器解析器共用的上下文：任务（限额、`max_children`、`max_child_bytes`、`max_depth`、`format_hint`）与候选口令。
/// 解析器的签名统一是 `(source, format?, emitter, sink, children, context)`，见各文件。
pub(crate) struct ParserContext<'a> {
    /// 本任务（身份与限额；`text` 种类的解析器同样经参数拿 `&Task`）。
    pub(crate) task: &'a Task,
    /// 候选口令（按下标取用；见 [`passwords`]）。
    pub(crate) passwords: passwords::Candidates<'a>,
}

/// 本种类的任务会话：发 `hello` 之后收 `task`，按 [`run_container`] 处理，发 `done`。返回会话的错误（调用方转退出码）。
pub(crate) fn run_session<R: Read, W: Write>(
    conn: &mut Conn<R, W>,
    hello: &Hello,
) -> Result<(), ConnError> {
    crate::session::send_hello(conn, hello)?;
    let task = crate::session::recv_task(conn)?;
    let done = run_container(conn, &task)?;
    crate::session::send_done(conn, &done)
}

/// 把一条 `Conn` 分成解析器要的三端：可寻址输入（取数）、子文件发射器与 IR 帧的去处。三者共享同一条 `Conn`
/// （[`input::SharedConn`]），各自只在一次调用的时长里借用它。解析器的签名是
/// `(source: &mut SeekableInput<S>, …, emitter: &mut BlockEmitter<'_, Sink>, sink: &mut Sink, children: &mut Children, …)`，
/// 调用方这样接线：
///
/// ```ignore
/// let (mut source, mut children, mut sink) = split_conn(conn, task);
/// sink.send_head(&head_of(task, parser.info(), detected, None, extension_mismatch))?;
/// let mut emitter = IrEmitter::new(&task.limits);
/// let mut blocks = BlockEmitter::new(&mut emitter);
/// let outcome = archive::parse(&mut source, format, &mut blocks, &mut sink, &mut children, &context)?;
/// emitter.note_children(children.sent(), children.omitted(), children.omitted_bytes());
/// emitter.refs(&mut sink, children.refs(), Vec::new())?;
/// let summary = emitter.finish(&mut sink)?;
/// ```
///
/// [`run_container`] 就是这样接线的（见 [`route`]）。[`split_conn`] 拆出的三件：可寻址输入、子文件发射器、IR 发射器。
pub(crate) type ConnParts<'c, R, W> = (
    input::SeekableInput<input::ConnSource<'c, R, W>>,
    emit::FrameChildSink<'c, R, W>,
    emit::ConnIrSink<'c, R, W>,
);

pub(crate) fn split_conn<'c, R: Read, W: Write>(
    conn: &'c mut Conn<R, W>,
    task: &Task,
) -> ConnParts<'c, R, W> {
    let shared: input::SharedConn<'c, R, W> = Rc::new(RefCell::new(conn));
    let source = input::ConnSource::new(Rc::clone(&shared), task);
    let children = emit::FrameChildSink::new(Rc::clone(&shared), &task.limits);
    let sink = emit::ConnIrSink::new(shared);
    (
        input::SeekableInput::new(
            source,
            task.input_len,
            task.read_block,
            input::single_read_max(task),
        ),
        children,
        sink,
    )
}

/// `TaskKind::Parse` 在 `container` 种类上的实现。返回要发的 `done`（调用方发）。任何协议层错误原样返回；内容层的失败
/// 都体现为 `done.status` 与质量标记，不是错误。
///
/// 1. 取开头一段（[`magic::SNIFF_LEN`] 字节以内）判定魔数族；
/// 2. ZIP → 读中央目录的条目名（[`zip_listing`]），按 [`subtype::zip_subtype`] 细分（ODF 看 `mimetype` 条目的内容）；
///    OLE → 读目录里的流名（[`ole_streams`]），按 [`subtype::ole_subtype`] 细分；
/// 3. 按细分结果选解析器入口，发 `ir-head`，跑解析器（见模块文档）；
/// 4. 发 `ir-refs`（已发出的子文件引用）并以 `ok` / `password_required` / `unsupported` 结束；`done.password_index` 是解析器
///    记下的可用候选口令下标。
pub(crate) fn run_container<R: Read, W: Write>(
    conn: &mut Conn<R, W>,
    task: &Task,
) -> Result<Done, ConnError> {
    let (mut source, mut children, mut sink) = split_conn(conn, task);
    let context = ParserContext {
        task,
        passwords: passwords::Candidates::new(task),
    };
    let family = sniff(&mut source)?;
    // 嗅探与细分都把取数位置挪走了；解析器各自决定从哪里读（顺序读的从 0 开始：tar、压缩流、邮件）。
    rewind(&mut source)?;
    let mut emitter = IrEmitter::new(&task.limits);
    // 块发射器借住 IR 发射器：解析结束后（连同它报的三个计数）就结束借用，下面 IR 发射器自己发 `ir-refs` 与收尾。
    let (outcome, block_quality, block_truncated, block_omitted) = {
        let mut blocks = BlockEmitter::new(&mut emitter);
        let outcome = match route(
            &mut source,
            &mut sink,
            &mut blocks,
            &mut children,
            &context,
            family,
        )? {
            Route::Redirect(family) => {
                // 改派只允许在发出任何 `child` 或 IR 帧之前（规范第 7.5 节）：这里什么帧都还没发。
                return Ok(Done {
                    status: DoneStatus::Redirect,
                    redirect_to: Some(family),
                    quality: Vec::new(),
                    stats: DoneStats::default(),
                    warnings: DoneWarnings::default(),
                    password_index: None,
                });
            }
            Route::Parsed(outcome) => outcome,
        };
        (
            outcome,
            blocks.quality(),
            blocks.truncated_texts(),
            blocks.omitted_bytes(),
        )
    };
    emitter.note_children(
        children.sent(),
        children.omitted(),
        children.omitted_bytes(),
    );
    let corrupt = children.corrupt();
    emitter.refs(&mut sink, children.refs(), Vec::new())?;
    let summary = emitter.finish(&mut sink)?;
    Ok(done_of(
        outcome,
        summary,
        block_quality,
        block_truncated,
        block_omitted,
        corrupt,
    ))
}

/// 内容层的结果加上发射器的汇总 → `done`：质量标记合并去重；解析器与块发射器自己记的略去字节、略去的子文件数、截断文本数
/// 并入 `done.stats`，有这几项时 `done.quality` 必须有 `truncated`（规范第 11.2 节）。`password_index` 取自解析器的结果，
/// 只在 `ok` 与 `password_required` 下带。
fn done_of(
    outcome: Outcome,
    summary: Summary,
    block_quality: Vec<QualityFlag>,
    block_truncated: u32,
    block_omitted: u64,
    corrupt_children: u32,
) -> Done {
    let Outcome {
        status,
        redirect_to,
        quality: parser_quality,
        stats: parser_stats,
        password_index,
    } = outcome;
    let mut stats = summary.stats;
    // 解析器自己记的略去：字节与截断文本数之外，还有它没有回传的子文件（预算不够、炸弹判定跳过）。
    stats.omitted_bytes = stats
        .omitted_bytes
        .saturating_add(parser_stats.omitted_bytes)
        .saturating_add(block_omitted);
    stats.omitted_children = stats
        .omitted_children
        .saturating_add(parser_stats.omitted_children);
    stats.truncated_texts = stats
        .truncated_texts
        .saturating_add(parser_stats.truncated_texts)
        .saturating_add(block_truncated);
    let mut quality = summary.quality;
    for flag in block_quality.into_iter().chain(parser_quality) {
        if !quality.contains(&flag) {
            quality.push(flag);
        }
    }
    if (parser_stats.omitted_bytes > 0
        || parser_stats.omitted_children > 0
        || parser_stats.truncated_texts > 0
        || block_omitted > 0
        || block_truncated > 0)
        && !quality.contains(&QualityFlag::Truncated)
    {
        quality.push(QualityFlag::Truncated);
    }
    // 自报长度读不满的成员按损坏处理（D62 第 2 点）：没有回传，容器标 partial_failure。
    if corrupt_children > 0 && !quality.contains(&QualityFlag::PartialFailure) {
        quality.push(QualityFlag::PartialFailure);
    }
    let carries_password_index = matches!(status, DoneStatus::Ok | DoneStatus::PasswordRequired);
    Done {
        status,
        redirect_to,
        quality,
        stats,
        warnings: summary.warnings,
        password_index: password_index.filter(|_| carries_password_index),
    }
}

/// 发 `ir-head` 的一端（[`emit::ConnIrSink`]）：分派时由入口用它发头，解析器只经 [`IrSink`] 发块与引用。
trait HeadSink {
    fn send_head(&mut self, head: &IrHead) -> Result<(), ConnError>;
}

impl<R: Read, W: Write> HeadSink for emit::ConnIrSink<'_, R, W> {
    fn send_head(&mut self, head: &IrHead) -> Result<(), ConnError> {
        emit::ConnIrSink::send_head(self, head)
    }
}

/// 分派的结果：解析器跑过了，或要改派给别的种类。
enum Route {
    Parsed(Outcome),
    Redirect(MagicFamily),
}

fn unsupported(family: MagicFamily) -> Route {
    Route::Parsed(Outcome {
        status: DoneStatus::Unsupported,
        redirect_to: Some(family),
        quality: Vec::new(),
        stats: DoneStats::default(),
        password_index: None,
    })
}

fn failed() -> Route {
    Route::Parsed(Outcome {
        status: DoneStatus::Failed,
        redirect_to: None,
        quality: Vec::new(),
        stats: DoneStats::default(),
        password_index: None,
    })
}

/// 取开头一段判定魔数族（[`magic::sniff`]）。
fn sniff<S: BlockSource>(source: &mut SeekableInput<S>) -> Result<Option<MagicFamily>, ConnError> {
    let len = source.len().min(magic::SNIFF_LEN as u64);
    match read_at(source, 0, len)? {
        Some(head) => Ok(magic::sniff(&head)),
        None => Ok(None),
    }
}

/// 按魔数族与细分结果分派（D60 第 5 点）。
fn route<S, Sink, Children>(
    source: &mut SeekableInput<S>,
    sink: &mut Sink,
    blocks: &mut BlockEmitter<'_, Sink>,
    children: &mut Children,
    context: &ParserContext<'_>,
    family: Option<MagicFamily>,
) -> Result<Route, ConnError>
where
    S: BlockSource,
    Sink: IrSink + HeadSink,
    Children: ChildSink,
{
    let task = context.task;
    let hint = task.format_hint.as_deref();
    match family {
        Some(MagicFamily::Zip) => {
            // 中央目录读不出来（截断、不是 ZIP、取数配额用尽）：按普通 ZIP 交给 `clairmap.archive`，由它判失败。
            let listing = zip_listing(source, ZIP_SCAN_MAX_ENTRIES)?;
            let mut subtype = match &listing {
                Some(entries) => {
                    subtype::zip_subtype(entries.iter().map(|entry| entry.name.as_str()))
                }
                None => subtype::ZipSubtype::Generic,
            };
            if subtype == subtype::ZipSubtype::Generic
                && let Some(entries) = &listing
                && let Some(content) = zip_mimetype(source, entries)?
                && let Some(odf) = subtype::odf_subtype(&content)
            {
                subtype = odf;
            }
            rewind(source)?;
            let detected = subtype.detected_name();
            let mismatch = magic::extension_mismatch(hint, Some(subtype.magic_family()));
            match subtype {
                subtype::ZipSubtype::Odt | subtype::ZipSubtype::Odp => {
                    match subtype.unsupported_family() {
                        Some(family) => Ok(unsupported(family)),
                        None => Ok(failed()),
                    }
                }
                subtype::ZipSubtype::Docx => {
                    send_head(
                        sink,
                        task,
                        parsers::ContainerParser::Docx,
                        detected,
                        mismatch,
                    )?;
                    Ok(Route::Parsed(docx::parse(
                        source, blocks, sink, children, context,
                    )?))
                }
                subtype::ZipSubtype::Pptx => {
                    send_head(
                        sink,
                        task,
                        parsers::ContainerParser::Pptx,
                        detected,
                        mismatch,
                    )?;
                    Ok(Route::Parsed(pptx::parse(
                        source, blocks, sink, children, context,
                    )?))
                }
                subtype::ZipSubtype::Xlsx => {
                    send_head(
                        sink,
                        task,
                        parsers::ContainerParser::Workbook,
                        detected,
                        mismatch,
                    )?;
                    Ok(Route::Parsed(workbook::parse(
                        source,
                        workbook::WorkbookFormat::Ooxml,
                        blocks,
                        sink,
                        children,
                        context,
                    )?))
                }
                subtype::ZipSubtype::Ods => {
                    send_head(
                        sink,
                        task,
                        parsers::ContainerParser::Workbook,
                        detected,
                        mismatch,
                    )?;
                    Ok(Route::Parsed(workbook::parse(
                        source,
                        workbook::WorkbookFormat::Odf,
                        blocks,
                        sink,
                        children,
                        context,
                    )?))
                }
                subtype::ZipSubtype::Vsdx => {
                    send_head(
                        sink,
                        task,
                        parsers::ContainerParser::Visio,
                        detected,
                        mismatch,
                    )?;
                    Ok(Route::Parsed(visio::parse(
                        source, blocks, sink, children, context,
                    )?))
                }
                subtype::ZipSubtype::Ofd => {
                    send_head(
                        sink,
                        task,
                        parsers::ContainerParser::Ofd,
                        detected,
                        mismatch,
                    )?;
                    Ok(Route::Parsed(ofd::parse(
                        source, blocks, sink, children, context,
                    )?))
                }
                subtype::ZipSubtype::Apk
                | subtype::ZipSubtype::Aab
                | subtype::ZipSubtype::Xapk
                | subtype::ZipSubtype::Ipa
                | subtype::ZipSubtype::Hap => {
                    let format = match subtype {
                        subtype::ZipSubtype::Apk => app::AppFormat::Apk,
                        subtype::ZipSubtype::Aab => app::AppFormat::Aab,
                        subtype::ZipSubtype::Xapk => app::AppFormat::Xapk,
                        subtype::ZipSubtype::Ipa => app::AppFormat::Ipa,
                        _ => app::AppFormat::Hap,
                    };
                    send_head(
                        sink,
                        task,
                        parsers::ContainerParser::App,
                        detected,
                        mismatch,
                    )?;
                    Ok(Route::Parsed(app::parse(
                        source, format, blocks, sink, children, context,
                    )?))
                }
                subtype::ZipSubtype::Generic => {
                    send_head(
                        sink,
                        task,
                        parsers::ContainerParser::Archive,
                        detected,
                        mismatch,
                    )?;
                    // 可用的候选口令下标随 `Outcome.password_index` 回来（`parse_with_report` 填）。
                    let (outcome, _report) = archive::parse_with_report(
                        source,
                        archive::ArchiveFormat::Zip,
                        blocks,
                        sink,
                        children,
                        context,
                    )?;
                    Ok(Route::Parsed(outcome))
                }
            }
        }
        Some(MagicFamily::Ole) => {
            let streams = ole_streams(source, OLE_SCAN_MAX_ENTRIES)?;
            rewind(source)?;
            let subtype = match &streams {
                Some(names) => subtype::ole_subtype(names.iter().map(String::as_str)),
                None => subtype::OleSubtype::Generic,
            };
            let detected = subtype.detected_name();
            let mismatch = magic::extension_mismatch(
                hint,
                Some(subtype.unsupported_family().unwrap_or(MagicFamily::Ole)),
            );
            match subtype {
                subtype::OleSubtype::Vsd => match subtype.unsupported_family() {
                    Some(family) => Ok(unsupported(family)),
                    None => Ok(failed()),
                },
                subtype::OleSubtype::Doc => {
                    send_head(
                        sink,
                        task,
                        parsers::ContainerParser::Doc,
                        detected,
                        mismatch,
                    )?;
                    Ok(Route::Parsed(doc::parse(
                        source, blocks, sink, children, context,
                    )?))
                }
                subtype::OleSubtype::Ppt => {
                    send_head(
                        sink,
                        task,
                        parsers::ContainerParser::Ppt,
                        detected,
                        mismatch,
                    )?;
                    Ok(Route::Parsed(ppt::parse(
                        source, blocks, sink, children, context,
                    )?))
                }
                subtype::OleSubtype::Xls => {
                    send_head(
                        sink,
                        task,
                        parsers::ContainerParser::Workbook,
                        detected,
                        mismatch,
                    )?;
                    Ok(Route::Parsed(workbook::parse(
                        source,
                        workbook::WorkbookFormat::Ole,
                        blocks,
                        sink,
                        children,
                        context,
                    )?))
                }
                subtype::OleSubtype::Msg => {
                    send_head(
                        sink,
                        task,
                        parsers::ContainerParser::Mail,
                        detected,
                        mismatch,
                    )?;
                    Ok(Route::Parsed(mail::parse(
                        source,
                        mail::MailFormat::Msg,
                        blocks,
                        sink,
                        children,
                        context,
                    )?))
                }
                subtype::OleSubtype::EncryptedOffice => Ok(Route::Parsed(encrypted::parse(
                    source,
                    sink,
                    blocks,
                    children,
                    context,
                    streams.as_deref(),
                )?)),
                subtype::OleSubtype::Generic => Ok(Route::Parsed(identify_ole(
                    source,
                    sink,
                    blocks,
                    task,
                    subtype,
                    streams.as_deref(),
                    mismatch,
                )?)),
            }
        }
        Some(family) if archive::ArchiveFormat::for_family(family).is_some() => {
            // 七种压缩格式里除 ZIP 外的六种（RAR 由 `archive::parse_with_report` 转给 `rar.rs`）。
            let Some(format) = archive::ArchiveFormat::for_family(family) else {
                return Ok(failed());
            };
            let detected = family_name(family);
            let mismatch = magic::extension_mismatch(hint, Some(family));
            send_head(
                sink,
                task,
                parsers::ContainerParser::Archive,
                detected,
                mismatch,
            )?;
            let (outcome, _report) =
                archive::parse_with_report(source, format, blocks, sink, children, context)?;
            Ok(Route::Parsed(outcome))
        }
        Some(MagicFamily::Wxapkg) => {
            let mismatch = magic::extension_mismatch(hint, Some(MagicFamily::Wxapkg));
            send_head(
                sink,
                task,
                parsers::ContainerParser::App,
                family_name(MagicFamily::Wxapkg),
                mismatch,
            )?;
            Ok(Route::Parsed(app::parse(
                source,
                app::AppFormat::Wxapkg,
                blocks,
                sink,
                children,
                context,
            )?))
        }
        other => {
            // 不是容器格式。声明成邮件类扩展名而内容是文本（没有魔数）：交给 `clairmap.mail`。
            if other.is_none()
                && let Some((format, detected)) = mail_format_for_hint(hint)
            {
                let mismatch = magic::extension_mismatch(hint, None);
                send_head(
                    sink,
                    task,
                    parsers::ContainerParser::Mail,
                    detected,
                    mismatch,
                )?;
                return Ok(Route::Parsed(mail::parse(
                    source, format, blocks, sink, children, context,
                )?));
            }
            // 其余改派（规范第 7.5 节）：以后会有专门解析器的二进制族（pdf、图片……）报那个族，核心没有登记种类时记
            // `unsupported`；其余（文本、认不出的二进制）交给 `text` 种类，与它在 `text` 种类里被处理的结果一致。
            Ok(Route::Redirect(match other {
                Some(family) if magic::has_parser_later(family) => family,
                _ => MagicFamily::Text,
            }))
        }
    }
}

/// 声明的扩展名是不是文本类的邮件（`eml`、`mht` / `mhtml`）：是则给出格式与 `detected`。
fn mail_format_for_hint(hint: Option<&str>) -> Option<(mail::MailFormat, &'static str)> {
    match hint? {
        "eml" => Some((mail::MailFormat::Eml, "eml")),
        "mht" | "mhtml" => Some((mail::MailFormat::Mht, "mht")),
        _ => None,
    }
}

/// 发 `ir-head`：身份字段照抄 `task`（核心以自己的记录为准，规范第 11.3 节）。
fn send_head<Sink: HeadSink>(
    sink: &mut Sink,
    task: &Task,
    parser: parsers::ContainerParser,
    detected: &str,
    extension_mismatch: bool,
) -> Result<(), ConnError> {
    HeadSink::send_head(
        sink,
        &head_of(task, parser.info(), detected, None, extension_mismatch),
    )
}

/// `clairmap.identify`：列出 OLE 的流名，以 `ok` 结束（D60 第 6 点、D66 第 9 点）。整体加密的 Office 2007+ 在
/// [`encrypted`] 解不开时（本版不支持的加密方式、`EncryptionInfo` 畸形、包太大）也走这里：另由
/// [`crate::kinds::text::identify::encrypted_office`]（轨道 K）读 `EncryptionInfo` 流报算法与位数，带质量标记 `encrypted`；
/// 目录读不出来时记一条 `error` 元数据并标 `partial_failure`。
fn identify_ole<S: BlockSource, Sink: IrSink + HeadSink>(
    source: &mut SeekableInput<S>,
    sink: &mut Sink,
    blocks: &mut BlockEmitter<'_, Sink>,
    task: &Task,
    subtype: subtype::OleSubtype,
    streams: Option<&[String]>,
    extension_mismatch: bool,
) -> Result<Outcome, ConnError> {
    send_head(
        sink,
        task,
        parsers::ContainerParser::Identify,
        subtype.detected_name(),
        extension_mismatch,
    )?;
    let encrypted = subtype == subtype::OleSubtype::EncryptedOffice;
    let mut quality = Vec::new();
    let mut stats = DoneStats::default();
    if encrypted {
        // 算法与位数由 `clairmap.identify` 报（它标 `encrypted`；`EncryptionInfo` 读不到时只按流名判断，不标残缺）。
        let info = read_encryption_info(source);
        let text = crate::kinds::text::identify::encrypted_office(info.as_deref(), blocks, sink)?;
        for flag in text.quality {
            if !quality.contains(&flag) {
                quality.push(flag);
            }
        }
        stats.omitted_bytes = text.stats.omitted_bytes;
        stats.truncated_texts = text.stats.truncated_texts;
    }
    match streams {
        Some(names) => {
            for name in names {
                let locator = Locator {
                    member: Some(name.clone()),
                    ..Locator::default()
                };
                blocks.emit(
                    sink,
                    BlockSpec::new(
                        BlockKind::Member {
                            entry: MemberEntry::Other,
                            size: None,
                            packed_size: None,
                            modified: None,
                            encrypted: encrypted.then_some(true),
                        },
                        name.clone(),
                        locator,
                    ),
                )?;
            }
        }
        None => {
            blocks.emit(
                sink,
                BlockSpec::new(
                    BlockKind::Metadata {
                        name: "error".to_string(),
                    },
                    "ole_directory_unreadable",
                    Locator::default(),
                ),
            )?;
            quality.push(QualityFlag::PartialFailure);
        }
    }
    Ok(Outcome {
        status: DoneStatus::Ok,
        redirect_to: None,
        quality,
        stats,
        password_index: None,
    })
}

/// `EncryptionInfo` 流至多读这么多（Agile 加密的 XML 在前 64 KiB 内就找属性；标准加密只有几十字节）。
const ENCRYPTION_INFO_MAX: u64 = 64 * 1024;

/// 整体加密的 Office 2007+ 的 `EncryptionInfo` 流（至多 [`ENCRYPTION_INFO_MAX`] 字节）。打不开复合文档、没有这个流或读失败
/// 都是 `None`（调用方按“只拿到流名”处理）。
fn read_encryption_info<S: BlockSource>(source: &mut SeekableInput<S>) -> Option<Vec<u8>> {
    let mut compound = cfb::CompoundFile::open(&mut *source).ok()?;
    let stream = compound
        .open_stream("/EncryptionInfo")
        .or_else(|_| compound.open_stream("EncryptionInfo"))
        .ok()?;
    let mut bytes = Vec::new();
    stream
        .take(ENCRYPTION_INFO_MAX)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(bytes)
}

// ======================================================================
// 细分要用的最小读取器：ZIP 中央目录的条目名、OLE 目录的流名
// ======================================================================

/// 细分时最多看的条目数 / 流名数（够判定即可；容器里其余的条目由解析器自己处理）。
const ZIP_SCAN_MAX_ENTRIES: usize = 4096;
const OLE_SCAN_MAX_ENTRIES: usize = 4096;

/// 取数位置归零（嗅探与细分读过之后，交给解析器之前）。
fn rewind<S: BlockSource>(source: &mut SeekableInput<S>) -> Result<(), ConnError> {
    source
        .seek(SeekFrom::Start(0))
        .map(|_| ())
        .map_err(|_| ConnError::Broken)
}

/// 从 `offset` 起读满 `len` 字节。越界、读不满或取数配额用尽为 `None`（调用方按“读不出来”处理）；会话本身坏了
/// （管道断开、核心判违规）是 [`ConnError::Broken`]，原样返回。`len` 由调用方限界（至多一个扇区或一个条目头）。
fn read_at<S: BlockSource>(
    source: &mut SeekableInput<S>,
    offset: u64,
    len: u64,
) -> Result<Option<Vec<u8>>, ConnError> {
    if len == 0 {
        return Ok(Some(Vec::new()));
    }
    if offset.checked_add(len).is_none_or(|end| end > source.len()) {
        return Ok(None);
    }
    let capacity = usize::try_from(len).map_err(|_| ConnError::Broken)?;
    let mut out = Vec::new();
    out.try_reserve_exact(capacity)
        .map_err(|_| ConnError::Broken)?;
    out.resize(capacity, 0);
    if source.seek(SeekFrom::Start(offset)).is_err() {
        return Ok(None);
    }
    let mut filled = 0;
    while filled < capacity {
        match source.read(&mut out[filled..]) {
            Ok(0) => return Ok(None),
            Ok(read) => filled += read,
            Err(_) if source.quota_exhausted() => return Ok(None),
            Err(_) => return Err(ConnError::Broken),
        }
    }
    Ok(Some(out))
}

fn le16(bytes: &[u8], at: usize) -> Option<u16> {
    let slice = bytes.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn le32(bytes: &[u8], at: usize) -> Option<u32> {
    let slice = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn le64(bytes: &[u8], at: usize) -> Option<u64> {
    let slice = bytes.get(at..at.checked_add(8)?)?;
    let mut value = [0_u8; 8];
    value.copy_from_slice(slice);
    Some(u64::from_le_bytes(value))
}

/// 顺序读一段连续区域时用的滑动窗口：请求的区间不在窗口里就对齐到请求处重读（至多 `max(区间长度, 64 KiB)` 字节）。
#[derive(Default)]
struct Window {
    at: u64,
    bytes: Vec<u8>,
}

impl Window {
    /// `[pos, pos + len)` 的字节；读不到为 `None`。`len` 必须不超过 `file_len - pos`（调用方保证）。
    fn get<S: BlockSource>(
        &mut self,
        source: &mut SeekableInput<S>,
        pos: u64,
        len: u64,
        file_len: u64,
    ) -> Result<Option<&[u8]>, ConnError> {
        let inside = pos >= self.at && pos - self.at + len <= self.bytes.len() as u64;
        if !inside {
            let want = len.max(ZIP_WINDOW).min(file_len.saturating_sub(pos));
            let Some(bytes) = read_at(source, pos, want)? else {
                return Ok(None);
            };
            self.at = pos;
            self.bytes = bytes;
        }
        let start = usize::try_from(pos - self.at).map_err(|_| ConnError::Broken)?;
        let end = start
            .checked_add(usize::try_from(len).map_err(|_| ConnError::Broken)?)
            .ok_or(ConnError::Broken)?;
        Ok(self.bytes.get(start..end))
    }
}

/// 中央目录的读取窗口大小。
const ZIP_WINDOW: u64 = 64 * 1024;

/// 中央目录里的一条（只取细分要用的字段）。
struct ZipEntry {
    name: String,
    method: u16,
    size: u64,
    local_offset: u64,
}

/// 条目名的展示形式（细分只看名字，不追求无损）：UTF-8 标志位置位 → UTF-8；否则严格 UTF-8 → UTF-8；严格 GB18030 → GB18030；
/// 都不行按 UTF-8 有损解码（CP437 的名字在这里只用来判定，不回传）。成员名的正式解码与无损字节在各解析器里。
fn decode_entry_name(raw: &[u8], utf8_flag: bool) -> String {
    if !utf8_flag && let Some(text) = encoding::strict_utf8(raw) {
        return text;
    }
    if !utf8_flag && let Some(text) = encoding::strict_gb18030(raw) {
        return text;
    }
    String::from_utf8_lossy(raw).into_owned()
}

/// 读 ZIP 中央目录的前 `limit` 条（从末尾找 EOCD，支持 ZIP64）。结构不完整、不是 ZIP 或配额用尽时为 `None`。
fn zip_listing<S: BlockSource>(
    source: &mut SeekableInput<S>,
    limit: usize,
) -> Result<Option<Vec<ZipEntry>>, ConnError> {
    const EOCD_LEN: u64 = 22;
    let len = source.len();
    if len < EOCD_LEN {
        return Ok(None);
    }
    let tail_len = len.min(EOCD_LEN + 65_535);
    let Some(tail) = read_at(source, len - tail_len, tail_len)? else {
        return Ok(None);
    };
    let tail_len = tail.len();
    // EOCD 的注释长度必须恰好等于它到文件末尾的距离（避免把数据里的 `PK\x05\x06` 当成它）。
    let mut eocd = None;
    let mut at = tail_len - EOCD_LEN as usize;
    loop {
        if tail.get(at..at + 4) == Some(b"PK\x05\x06")
            && le16(&tail, at + 20)
                .is_some_and(|comment| at + 22 + usize::from(comment) == tail_len)
        {
            eocd = Some(at);
            break;
        }
        if at == 0 {
            break;
        }
        at -= 1;
    }
    let Some(eocd) = eocd else {
        return Ok(None);
    };
    let (Some(entries), Some(cd_size), Some(cd_offset)) = (
        le16(&tail, eocd + 10),
        le32(&tail, eocd + 12),
        le32(&tail, eocd + 16),
    ) else {
        return Ok(None);
    };
    let mut entries = u64::from(entries);
    let mut cd_size = u64::from(cd_size);
    let mut cd_offset = u64::from(cd_offset);
    // ZIP64：任一字段是“全 1”时，ZIP64 EOCD 定位器紧挨在 EOCD 之前，指向 ZIP64 EOCD。
    if (entries == 0xFFFF || cd_size == 0xFFFF_FFFF || cd_offset == 0xFFFF_FFFF)
        && eocd >= 20
        && tail.get(eocd - 20..eocd - 16) == Some(b"PK\x06\x07")
        && let Some(zip64_at) = le64(&tail, eocd - 12)
        && let Some(record) = read_at(source, zip64_at, 56)?
        && record.get(..4) == Some(b"PK\x06\x06")
    {
        entries = le64(&record, 32).unwrap_or(entries);
        cd_size = le64(&record, 40).unwrap_or(cd_size);
        cd_offset = le64(&record, 48).unwrap_or(cd_offset);
    }
    let Some(end) = cd_offset.checked_add(cd_size).filter(|end| *end <= len) else {
        return Ok(None);
    };
    // 中央目录按 64 KiB 的窗口顺序读（一条目录项跨窗口时对齐到它重读），不逐条取数：几十万个条目的压缩包也只有几百次取数。
    let mut out = Vec::new();
    let mut pos = cd_offset;
    let mut window = Window::default();
    while out.len() < limit && end.saturating_sub(pos) >= 46 {
        let Some(header) = window.get(source, pos, 46, len)? else {
            break;
        };
        if header.get(..4) != Some(b"PK\x01\x02") {
            break;
        }
        let (
            Some(flags),
            Some(method),
            Some(packed),
            Some(size),
            Some(name_len),
            Some(extra_len),
            Some(comment_len),
            Some(local),
        ) = (
            le16(header, 8),
            le16(header, 10),
            le32(header, 20),
            le32(header, 24),
            le16(header, 28),
            le16(header, 30),
            le16(header, 32),
            le32(header, 42),
        )
        else {
            break;
        };
        let variable = u64::from(name_len) + u64::from(extra_len) + u64::from(comment_len);
        if end.saturating_sub(pos) < 46 + variable {
            break;
        }
        let Some(variable_bytes) = window.get(source, pos + 46, variable, len)? else {
            break;
        };
        let name_len = usize::from(name_len);
        let extra_len = usize::from(extra_len);
        let Some(name_bytes) = variable_bytes.get(..name_len) else {
            break;
        };
        let name = decode_entry_name(name_bytes, flags & 0x0800 != 0);
        let mut size = u64::from(size);
        let mut packed = u64::from(packed);
        let mut local = u64::from(local);
        // ZIP64 扩展字段（0x0001）：按顺序给出那些写成“全 1”的字段的真实值（解压后大小、压缩后大小、本地头偏移、磁盘号）。
        if size == 0xFFFF_FFFF || packed == 0xFFFF_FFFF || local == 0xFFFF_FFFF {
            let extra = variable_bytes
                .get(name_len..name_len + extra_len)
                .unwrap_or(&[]);
            let mut cursor = 0_usize;
            while cursor + 4 <= extra.len() {
                let id = le16(extra, cursor).unwrap_or(0);
                let field_len = usize::from(le16(extra, cursor + 2).unwrap_or(0));
                let start = cursor + 4;
                let Some(field) = extra.get(start..start + field_len) else {
                    break;
                };
                if id == 1 {
                    let mut at = 0_usize;
                    if size == 0xFFFF_FFFF
                        && let Some(value) = le64(field, at)
                    {
                        size = value;
                        at += 8;
                    }
                    if packed == 0xFFFF_FFFF
                        && let Some(value) = le64(field, at)
                    {
                        packed = value;
                        at += 8;
                    }
                    if local == 0xFFFF_FFFF
                        && let Some(value) = le64(field, at)
                    {
                        local = value;
                    }
                    break;
                }
                cursor = start + field_len;
            }
        }
        out.push(ZipEntry {
            name,
            method,
            size,
            local_offset: local,
        });
        pos += 46 + variable;
    }
    let _ = entries;
    Ok(Some(out))
}

/// ZIP 里 `mimetype` 条目的内容（ODF 的子类型靠它判定）：只认不压缩（method 0）、不超过 64 KiB 的那个条目，
/// 经它的本地文件头定位数据。读不到为 `None`。
fn zip_mimetype<S: BlockSource>(
    source: &mut SeekableInput<S>,
    entries: &[ZipEntry],
) -> Result<Option<Vec<u8>>, ConnError> {
    let Some(entry) = entries.iter().find(|entry| entry.name == "mimetype") else {
        return Ok(None);
    };
    if entry.method != 0 || entry.size > 65_536 {
        return Ok(None);
    }
    let Some(header) = read_at(source, entry.local_offset, 30)? else {
        return Ok(None);
    };
    if header.get(..4) != Some(b"PK\x03\x04") {
        return Ok(None);
    }
    let (Some(name_len), Some(extra_len)) = (le16(&header, 26), le16(&header, 28)) else {
        return Ok(None);
    };
    let data_at = entry
        .local_offset
        .saturating_add(30 + u64::from(name_len) + u64::from(extra_len));
    read_at(source, data_at, entry.size)
}

/// OLE 复合文档的魔数。
const OLE_MAGIC: &[u8; 8] = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1";
/// 扇区号里的特殊值：链结束、空闲、FAT 扇区、DIFAT 扇区。
const OLE_ENDOFCHAIN: u32 = 0xFFFF_FFFE;
const OLE_MAX_SECTOR_SHIFT: u16 = 16;
/// FAT 表项数的上界（防止按声明的扇区数无界分配；正常文件远小于它）。
const OLE_MAX_FAT_ENTRIES: u64 = 1 << 23;

/// 读 OLE 目录里的流名与存储名（UTF-16LE），至多 `limit` 个。结构不完整、不是 OLE 或配额用尽时为 `None`。
fn ole_streams<S: BlockSource>(
    source: &mut SeekableInput<S>,
    limit: usize,
) -> Result<Option<Vec<String>>, ConnError> {
    let Some(header) = read_at(source, 0, 512)? else {
        return Ok(None);
    };
    if header.get(..8) != Some(OLE_MAGIC) {
        return Ok(None);
    }
    let Some(shift) = le16(&header, 30) else {
        return Ok(None);
    };
    if !(7..=OLE_MAX_SECTOR_SHIFT).contains(&shift) {
        return Ok(None);
    }
    let sector = 1_u64 << shift;
    let (Some(fat_count), Some(first_dir), Some(difat_sector), Some(difat_count)) = (
        le32(&header, 44),
        le32(&header, 48),
        le32(&header, 68),
        le32(&header, 72),
    ) else {
        return Ok(None);
    };
    let fat_count = u64::from(fat_count);
    if fat_count == 0 || fat_count.saturating_mul(sector / 4) > OLE_MAX_FAT_ENTRIES {
        return Ok(None);
    }
    // DIFAT：头部 109 项，加 DIFAT 扇区链（每扇区末尾 4 字节是下一个 DIFAT 扇区号）。
    let mut fat_sectors: Vec<u32> = header
        .get(76..512)
        .unwrap_or(&[])
        .as_chunks::<4>()
        .0
        .iter()
        .filter_map(|chunk| le32(chunk, 0))
        .collect();
    let mut difat = difat_sector;
    let mut visited = 0_u32;
    while difat < OLE_ENDOFCHAIN && visited < difat_count.min(1 << 16) {
        let at = (u64::from(difat) + 1).saturating_mul(sector);
        let Some(data) = read_at(source, at, sector)? else {
            break;
        };
        let body = data.len().saturating_sub(4);
        fat_sectors.extend(
            data[..body]
                .as_chunks::<4>()
                .0
                .iter()
                .filter_map(|chunk| le32(chunk, 0)),
        );
        difat = le32(&data, body).unwrap_or(OLE_ENDOFCHAIN);
        visited += 1;
    }
    fat_sectors.retain(|entry| *entry < OLE_ENDOFCHAIN);
    fat_sectors.truncate(usize::try_from(fat_count).unwrap_or(usize::MAX));
    let mut fat: Vec<u32> = Vec::new();
    fat.try_reserve(fat_sectors.len().saturating_mul((sector / 4) as usize))
        .map_err(|_| ConnError::Broken)?;
    for entry in &fat_sectors {
        let at = (u64::from(*entry) + 1).saturating_mul(sector);
        let Some(data) = read_at(source, at, sector)? else {
            return Ok(None);
        };
        fat.extend(
            data.as_chunks::<4>()
                .0
                .iter()
                .filter_map(|chunk| le32(chunk, 0)),
        );
    }
    // 目录：一条从 first_dir 开始的扇区链，每个扇区里是 128 字节的目录项（名字 UTF-16LE，偏移 64 是名字字节数，66 是类型）。
    let mut names = Vec::new();
    let mut current = first_dir;
    let mut steps = 0_usize;
    while current < OLE_ENDOFCHAIN && steps < fat.len() && names.len() < limit {
        let at = (u64::from(current) + 1).saturating_mul(sector);
        let Some(data) = read_at(source, at, sector)? else {
            break;
        };
        for entry in data.as_chunks::<128>().0 {
            let name_len = usize::from(le16(entry, 64).unwrap_or(0));
            let kind = entry.get(66).copied().unwrap_or(0);
            // 类型 1 是存储、2 是流；5（根）与 0（未用）不算。名字长度含结尾的 NUL。
            if (kind != 1 && kind != 2) || !(2..=64).contains(&name_len) {
                continue;
            }
            let units: Vec<u16> = entry[..name_len - 2]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes(*pair))
                .collect();
            names.push(String::from_utf16_lossy(&units));
        }
        current = fat.get(current as usize).copied().unwrap_or(OLE_ENDOFCHAIN);
        steps += 1;
    }
    Ok(Some(names))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 内存源：按偏移给出字节。
    struct MemSource {
        data: Vec<u8>,
    }

    impl BlockSource for MemSource {
        fn fetch(&mut self, offset: u64, len: u32) -> Result<Vec<u8>, super::input::InputError> {
            let start = usize::try_from(offset).map_err(|_| super::input::InputError::Broken)?;
            let end = start
                .checked_add(len as usize)
                .filter(|end| *end <= self.data.len())
                .ok_or(super::input::InputError::Broken)?;
            Ok(self.data[start..end].to_vec())
        }
    }

    fn input(bytes: &[u8]) -> SeekableInput<MemSource> {
        SeekableInput::new(
            MemSource {
                data: bytes.to_vec(),
            },
            bytes.len() as u64,
            65_536,
            1 << 20,
        )
    }

    /// 一个最小的 ZIP：若干条目（不压缩），中央目录与 EOCD。
    fn zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        archive(entries, false)
    }

    /// 同 [`zip`]；`zip64` 时 EOCD 的三个字段写成“全 1”，前面带 ZIP64 的 EOCD 记录与定位器。
    fn archive(entries: &[(&str, &[u8])], zip64: bool) -> Vec<u8> {
        let mut out = Vec::new();
        let mut directory = Vec::new();
        for (name, data) in entries {
            let offset = out.len() as u32;
            out.extend_from_slice(b"PK\x03\x04");
            out.extend_from_slice(&[0; 22]);
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0_u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(data);
            // 中央目录头：签名 4、版本 4、标志 2、方法 2、时间日期 4、CRC 4、压缩后 4、解压后 4、名字/扩展/注释长度各 2、
            // 磁盘号 2、内部属性 2、外部属性 4、本地头偏移 4 —— 定长 46 字节。
            directory.extend_from_slice(b"PK\x01\x02");
            directory.extend_from_slice(&[0; 4]);
            directory.extend_from_slice(&0_u16.to_le_bytes()); // 标志
            directory.extend_from_slice(&0_u16.to_le_bytes()); // 方法
            directory.extend_from_slice(&[0; 4]);
            directory.extend_from_slice(&0_u32.to_le_bytes()); // CRC
            directory.extend_from_slice(&(data.len() as u32).to_le_bytes());
            directory.extend_from_slice(&(data.len() as u32).to_le_bytes());
            directory.extend_from_slice(&(name.len() as u16).to_le_bytes());
            directory.extend_from_slice(&0_u16.to_le_bytes());
            directory.extend_from_slice(&0_u16.to_le_bytes());
            directory.extend_from_slice(&[0; 2]);
            directory.extend_from_slice(&[0; 2]);
            directory.extend_from_slice(&[0; 4]);
            directory.extend_from_slice(&offset.to_le_bytes());
            directory.extend_from_slice(name.as_bytes());
        }
        let cd_offset = out.len() as u32;
        let cd_size = directory.len() as u32;
        out.extend_from_slice(&directory);
        if zip64 {
            let record_at = out.len() as u64;
            out.extend_from_slice(b"PK\x06\x06");
            out.extend_from_slice(&44_u64.to_le_bytes());
            out.extend_from_slice(&[0; 4]);
            out.extend_from_slice(&[0; 8]);
            out.extend_from_slice(&(entries.len() as u64).to_le_bytes());
            out.extend_from_slice(&(entries.len() as u64).to_le_bytes());
            out.extend_from_slice(&(u64::from(cd_size)).to_le_bytes());
            out.extend_from_slice(&(u64::from(cd_offset)).to_le_bytes());
            out.extend_from_slice(b"PK\x06\x07");
            out.extend_from_slice(&0_u32.to_le_bytes());
            out.extend_from_slice(&record_at.to_le_bytes());
            out.extend_from_slice(&1_u32.to_le_bytes());
        }
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&[0; 4]);
        let count = if zip64 {
            0xFFFF_u16
        } else {
            entries.len() as u16
        };
        let size = if zip64 { 0xFFFF_FFFF_u32 } else { cd_size };
        let offset = if zip64 { 0xFFFF_FFFF_u32 } else { cd_offset };
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out
    }

    // REQ: ING-009（容器种类按条目名细分并分派，ADR-0036 D60 第 5 点）
    #[test]
    fn ing_009_zip_listing_reads_entry_names_and_mimetype() {
        let bytes = zip(&[
            (
                "mimetype",
                b"application/vnd.oasis.opendocument.spreadsheet",
            ),
            ("content.xml", b"<office/>"),
        ]);
        let mut source = input(&bytes);
        let listing = zip_listing(&mut source, 16).expect("读").expect("是 ZIP");
        let names: Vec<&str> = listing.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, ["mimetype", "content.xml"]);
        let content = zip_mimetype(&mut source, &listing)
            .expect("读")
            .expect("有");
        assert_eq!(
            subtype::odf_subtype(&content),
            Some(subtype::ZipSubtype::Ods)
        );
    }

    // REQ: ING-009（ZIP64 与截断的中央目录不 panic，按读不出来处理）
    #[test]
    fn ing_009_zip_listing_tolerates_truncated_and_garbage_input() {
        for bytes in [Vec::new(), b"PK".to_vec(), b"not a zip at all".to_vec()] {
            let mut source = input(&bytes);
            assert!(zip_listing(&mut source, 16).expect("读").is_none());
        }
        let mut truncated = zip(&[("a.txt", b"x")]);
        truncated.truncate(truncated.len() - 30);
        let mut source = input(&truncated);
        assert!(zip_listing(&mut source, 16).expect("读").is_none());
    }

    // REQ: ING-009（ZIP64 的 EOCD 与定位器：EOCD 里的“全 1”字段换成 ZIP64 记录里的真实值）
    #[test]
    fn ing_009_zip_listing_reads_the_zip64_end_of_central_directory() {
        let bytes = archive(&[("a.txt", b"x"), ("dir/b.txt", b"yy")], true);
        let mut source = input(&bytes);
        let listing = zip_listing(&mut source, 16).expect("读").expect("是 ZIP");
        let names: Vec<&str> = listing.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, ["a.txt", "dir/b.txt"]);
        assert_eq!(listing[1].size, 2);
        assert_eq!(listing[1].local_offset, 30 + 5 + 1);
        // ZIP64 的记录本身被截断时按读不出来处理，不 panic
        let mut broken = bytes.clone();
        let cut = broken.len() - 22 - 20 - 30;
        broken.truncate(cut);
        broken.extend_from_slice(&bytes[bytes.len() - 42..]);
        let mut source = input(&broken);
        assert!(zip_listing(&mut source, 16).expect("读").is_none());
    }

    // REQ: ING-009（条目数很多时中央目录按窗口顺序读，跨窗口的目录项不漏；限额照常生效）
    #[test]
    fn ing_009_zip_listing_reads_entries_across_window_boundaries() {
        let names: Vec<String> = (0..2_000)
            .map(|index| format!("成员_{index:04}_名称够长以跨窗口.txt"))
            .collect();
        let entries: Vec<(&str, &[u8])> = names
            .iter()
            .map(|name| (name.as_str(), b"".as_slice()))
            .collect();
        let bytes = zip(&entries);
        let mut source = input(&bytes);
        let listing = zip_listing(&mut source, 2_000)
            .expect("读")
            .expect("是 ZIP");
        assert_eq!(listing.len(), 2_000);
        assert!(
            listing
                .iter()
                .zip(&names)
                .all(|(entry, name)| entry.name == *name)
        );
        let mut source = input(&bytes);
        let limited = zip_listing(&mut source, 1_500)
            .expect("读")
            .expect("是 ZIP");
        assert_eq!(limited.len(), 1_500);
        assert_eq!(limited[1_499].name, names[1_499]);
    }

    // REQ: ING-010（GBK 的条目名按 GB18030 解成展示形式；UTF-8 标志位优先）
    #[test]
    fn ing_010_entry_names_decode_as_gb18030_or_utf8() {
        // GBK 的“报告”
        let gbk = [0xB1, 0xA8, 0xB8, 0xE6];
        assert_eq!(decode_entry_name(&gbk, false), "报告");
        assert_eq!(
            decode_entry_name(&gbk, true),
            "\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}"
        );
        assert_eq!(decode_entry_name("报告".as_bytes(), false), "报告");
    }

    // REQ: ING-009（OLE 的目录读不出来时不 panic）
    #[test]
    fn ing_009_ole_streams_tolerates_garbage_input() {
        let mut source = input(b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1 short");
        assert!(ole_streams(&mut source, 16).expect("读").is_none());
        let mut source = input(&[0_u8; 512]);
        assert!(ole_streams(&mut source, 16).expect("读").is_none());
    }

    // REQ: ING-009（OLE 的流名读出来：手工拼一个 512 字节扇区的复合文档）
    #[test]
    fn ing_009_ole_streams_reads_directory_names() {
        // 扇区 0 是 FAT（只有一项：目录链结束），扇区 1 是目录（一个 `WordDocument` 流）。
        let mut bytes = vec![0_u8; 512 * 3];
        bytes[..8].copy_from_slice(OLE_MAGIC);
        bytes[30..32].copy_from_slice(&9_u16.to_le_bytes());
        bytes[44..48].copy_from_slice(&1_u32.to_le_bytes());
        bytes[48..52].copy_from_slice(&1_u32.to_le_bytes());
        let fat = 512;
        bytes[fat..fat + 4].copy_from_slice(&OLE_ENDOFCHAIN.to_le_bytes());
        let dir = 1024;
        let name: Vec<u16> = "WordDocument".encode_utf16().collect();
        for (index, unit) in name.iter().enumerate() {
            bytes[dir + index * 2..dir + index * 2 + 2].copy_from_slice(&unit.to_le_bytes());
        }
        bytes[dir + 64..dir + 66].copy_from_slice(&((name.len() * 2 + 2) as u16).to_le_bytes());
        bytes[dir + 66] = 2;
        let mut source = input(&bytes);
        let names = ole_streams(&mut source, 16).expect("读").expect("是 OLE");
        assert_eq!(names, ["WordDocument"]);
        assert_eq!(
            subtype::ole_subtype(names.iter().map(String::as_str)),
            subtype::OleSubtype::Doc
        );
    }
}
