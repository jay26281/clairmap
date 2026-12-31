//! `pdf` 种类（ADR-0038 D84、D85；sandbox.md 第 8 节）：解析 PDF，产出带页码与坐标的文字、属性、动作与外部引用、
//! 附件与表单域。解析器 `clairmap.pdf`；引擎是 hayro，只经 [`engine`] 门面使用。
//!
//! # 任务流程（[`run_pdf`]）
//!
//! 1. 取开头一段判定魔数族；不是 PDF 的以 `redirect` 结束（与 `image` 种类相同：以后有专门解析器的族报那个族，其余交给
//!    `text` 种类）；
//! 2. 把整份输入读进内存（受读配额约束；读不满时照样交给引擎修复着读，记 `truncated`），发 `ir-head`；
//! 3. 打开（[`engine::open`]，D84 第 6 点）：没加密或只设了属主口令的直接打开；需要口令时按 D63 试 `task.passwords`，
//!    可用就在 `done.password_index` 报下标；都不对：`password_required`（只有 `ir-head`）；加密方式引擎不支持：只记
//!    属性、标 `encrypted`、照常 `ok`；不是能读的 PDF：`failed`；
//! 4. 属性（[`meta`]，D84 第 3 点）：页数、版本、是否加密与算法、Info 与 XMP 的同类字段，各一个 `metadata`；
//! 5. 开了 OCR 且模型可用时预扫全部页、发 `ocr-plan`（[`ocr::plan_document`]，D86；在首个 `ir-refs` 之前）；
//! 6. 逐页（至多 [`MAX_PAGES`] 页，其余记 `truncated`）解释内容流（[`engine::Document::scan_page`]），按 D85 第 1 点分类
//!    （[`ocr`]）：
//!    - 文本页：排成段落与行（[`layout`]，D84 第 1、2 点）：每段一个 `paragraph`（`locator.page`、`locator.bbox`，
//!      `unit = pt`、左上角原点，文本为空），其下每行一个 `text_line`（文字与整行的 `bbox`）；同一基线上相隔较远的几段用
//!      制表符连成一行。之后是页面上够大的图片（D85 第 2 点）：每张一个 `image` 块（`locator.bbox` 是它在页面上的位置，
//!      `width`、`height` 是像素），其下是 OCR 的 `text_line`（`origin = ocr`，坐标换算到页面 `pt`）；
//!    - 扫描页与乱码页（D85 第 1 点、D84 第 1 点）：整页渲染后识别，一个 `image` 块（`locator.bbox` 是整页，`width`、
//!      `height` 是渲染尺寸）下挂 OCR 的 `text_line`（页面 `pt`），替换文本层；没识别（关掉、不可用、到了预算、渲染失败）
//!      时照常出文本层（乱码页除外），`image` 块记下没识别的原因。乱码页让文档带 `garbled_text_layer`。
//!
//!    一页解释失败记 `partial_failure`、接着解析下一页；完整识别（不是取自缓存）的图发完马上冲刷，核心据此续期、写缓存；
//! 7. 表单域（D84 第 7 点）为 `key_value`（完全限定名；隐藏的带 `hidden = other`）；JavaScript 的前 4 KiB 为 `code`
//!    （`language = javascript`，不执行）；附件（D84 第 5 点）每个一个 `member` 块并回传为 `attachment` 子文件；
//! 8. 发 `ir-refs`（子文件与外部引用：`pdf_uri`、`pdf_launch`、`unc_path`、`other`，D84 第 4 点）与 `done`。
//!
//! 文档的质量标记：行序明显回跳时 `possibly_out_of_order`；全部页都是扫描页（或文档没有文本层的行、只有图片）时
//! `no_text_layer`；有 OCR 行时 `ocr_applied`；有图片因 OCR 关掉或不可用而没识别时 `ocr_skipped`；识别不完整（到时、出错、
//! 到了预算没识别、渲染或解码失败）时 `partial_failure`；每页的图片数、行数到了上限时 `truncated`。
//!
//! # 上限
//!
//! 页数 [`MAX_PAGES`]；每页识别的图片 [`ocr::MAX_PAGE_IMAGES`] 张、OCR 行 [`ocr::MAX_PAGE_LINES`] 行；每页操作数、Form XObject 嵌套层数、单个流解压后的大小见 [`engine`] 的模块文档（哪些能在引擎外
//! 执行、哪些只能靠 2 GiB 内存上限兜底，那里写明）。

pub(crate) mod engine;
pub(crate) mod layout;
pub(crate) mod meta;
pub(crate) mod objects;
pub(crate) mod ocr;
pub(crate) mod strings;

#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::io::{Read, Seek, SeekFrom, Write};
use std::sync::Arc;
use std::time::Instant;

use clairmap_contracts::ir::{
    BBox, BBoxUnit, BlockKind, ChildRelation, HiddenReason, Locator, MemberEntry, OcrState,
    ParserInfo, QualityFlag,
};
use clairmap_contracts::worker::{
    Done, DoneStats, DoneStatus, DoneWarnings, Hello, MagicFamily, Task, WireExternalRef,
};

use crate::emit::IrEmitter;
use crate::frame::{Conn, ConnError, IrSink};
use crate::kinds::container::emit::{ChildOutcome, ChildSink, ChildSpec};
use crate::kinds::container::input::{BlockSource, SeekableInput};
use crate::kinds::container::passwords::Candidates;
use crate::kinds::container::split_conn;
use crate::kinds::image::ocr_task::{self, OcrTask, Recognize, emit_lines, image_kind};
use crate::kinds::image::plan::{self, PlanSink};
use crate::kinds::image::wants_ocr;
use crate::kinds::text::blocks::{BlockEmitter, BlockSpec};
use crate::kinds::text::{head_of, magic};

use self::engine::{Document, OpenError, PageScan, StreamError};
use self::ocr::Recognition;

/// `clairmap.pdf`（与核心的 `clairmap-core/src/infra/sandbox/parsers.rs` 是同一张表；版本只在输出会变时加一）。
pub(crate) const PDF_ID: &str = "clairmap.pdf";
pub(crate) const PDF_VERSION: &str = "1";

/// 一份 PDF 至多解析这么多页（D85 第 5 点）。
pub(crate) const MAX_PAGES: usize = 10_000;

/// `ir-head.parser`。
pub(crate) fn info() -> ParserInfo {
    ParserInfo {
        id: PDF_ID.to_string(),
        version: PDF_VERSION.to_string(),
    }
}

/// 本种类的任务会话：发 `hello` 之后收 `task`，按 [`run_pdf`] 处理，发 `done`。
pub(crate) fn run_session<R: Read, W: Write>(
    conn: &mut Conn<R, W>,
    hello: &Hello,
) -> Result<(), ConnError> {
    crate::session::send_hello(conn, hello)?;
    let task = crate::session::recv_task(conn)?;
    let done = run_pdf(conn, &task)?;
    crate::session::send_done(conn, &done)
}

/// `TaskKind::Parse` 在 `pdf` 种类上的实现。返回要发的 `done`（调用方发）。协议层的错误原样返回。
pub(crate) fn run_pdf<R: Read, W: Write>(
    conn: &mut Conn<R, W>,
    task: &Task,
) -> Result<Done, ConnError> {
    let started = Instant::now();
    let (mut source, mut children, mut sink) = split_conn(conn, task);
    let detected = sniff(&mut source)?;
    if detected != Some(MagicFamily::Pdf) {
        // 改派只允许在发出任何 IR 帧之前（规范第 7.5 节）：这里什么帧都还没发。
        return Ok(Done {
            status: DoneStatus::Redirect,
            redirect_to: Some(match detected {
                Some(family) if magic::has_parser_later(family) => family,
                _ => MagicFamily::Text,
            }),
            quality: Vec::new(),
            stats: DoneStats::default(),
            warnings: DoneWarnings::default(),
            password_index: None,
        });
    }
    let (data, short_read) = read_all(&mut source)?;
    let mismatch = magic::extension_mismatch(task.format_hint.as_deref(), Some(MagicFamily::Pdf));
    sink.send_head(&head_of(task, info(), "pdf", None, mismatch))?;
    let mut emitter = IrEmitter::new(&task.limits);
    let (parsed, block_quality, block_truncated, block_omitted) = {
        let mut blocks = BlockEmitter::new(&mut emitter);
        let parsed = parse(
            Arc::new(data),
            task,
            &mut blocks,
            &mut sink,
            &mut children,
            ocr_task::engine(),
            started,
        )?;
        (
            parsed,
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
    emitter.refs(&mut sink, children.refs(), parsed.external.clone())?;
    let summary = emitter.finish(&mut sink)?;
    let mut quality = summary.quality;
    let mut extra = parsed.quality.clone();
    if short_read {
        extra.push(QualityFlag::Truncated);
    }
    if corrupt > 0 {
        extra.push(QualityFlag::PartialFailure);
    }
    for flag in block_quality.into_iter().chain(extra) {
        if !quality.contains(&flag) {
            quality.push(flag);
        }
    }
    let mut stats = summary.stats;
    stats.truncated_texts = stats.truncated_texts.saturating_add(block_truncated);
    stats.omitted_bytes = stats.omitted_bytes.saturating_add(block_omitted);
    if (block_truncated > 0 || block_omitted > 0) && !quality.contains(&QualityFlag::Truncated) {
        quality.push(QualityFlag::Truncated);
    }
    let carries_index = matches!(parsed.status, DoneStatus::Ok | DoneStatus::PasswordRequired);
    Ok(Done {
        status: parsed.status,
        redirect_to: None,
        quality,
        stats,
        warnings: summary.warnings,
        password_index: parsed.password_index.filter(|_| carries_index),
    })
}

/// 取开头一段判定魔数族。读不出来：`None`（按改派处理）。
fn sniff<S: BlockSource>(source: &mut SeekableInput<S>) -> Result<Option<MagicFamily>, ConnError> {
    let len = usize::try_from(source.len().min(magic::SNIFF_LEN as u64)).unwrap_or(0);
    let mut head = vec![0u8; len];
    let filled = fill(source, &mut head)?;
    head.truncate(filled);
    Ok(magic::sniff(&head))
}

/// 读满 `buffer`（或读到头、读配额用完）。返回读到的字节数。
fn fill<S: BlockSource>(
    source: &mut SeekableInput<S>,
    buffer: &mut [u8],
) -> Result<usize, ConnError> {
    let mut filled = 0;
    while filled < buffer.len() {
        match source.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(_) if source.quota_exhausted() => break,
            Err(_) => return Err(ConnError::Broken),
        }
    }
    Ok(filled)
}

/// 把整份输入读进内存。第二项为真表示没读满（读配额用完）。
fn read_all<S: BlockSource>(source: &mut SeekableInput<S>) -> Result<(Vec<u8>, bool), ConnError> {
    if source.seek(SeekFrom::Start(0)).is_err() {
        return Err(ConnError::Broken);
    }
    let len = usize::try_from(source.len()).map_err(|_| ConnError::Broken)?;
    let mut data = vec![0u8; len];
    let filled = fill(source, &mut data)?;
    let short = filled < len;
    data.truncate(filled);
    Ok((data, short))
}

/// 解析的结果（`ir-head` 之后、`ir-refs` 之前的部分）。
pub(crate) struct Parsed {
    pub(crate) status: DoneStatus,
    pub(crate) quality: Vec<QualityFlag>,
    pub(crate) password_index: Option<u32>,
    pub(crate) external: Vec<WireExternalRef>,
    /// 整页识别的页（扫描页与乱码页）的页码，从 1 起。
    pub(crate) ocr_pages: Vec<u32>,
}

impl Parsed {
    fn flag(&mut self, flag: QualityFlag) {
        if !self.quality.contains(&flag) {
            self.quality.push(flag);
        }
    }
}

/// 打开、出属性、逐页出文字与 OCR、走查对象。`blocks` 已经接在发过 `ir-head` 的 IR 流上。`recognizer` 是 OCR 模型
/// （不可用时为 `None`），`started` 是收到任务的时刻（OCR 预算从它起算）。
pub(crate) fn parse<Sink: IrSink + PlanSink, Children: ChildSink>(
    data: Arc<Vec<u8>>,
    task: &Task,
    blocks: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    children: &mut Children,
    recognizer: Option<&dyn Recognize>,
    started: Instant,
) -> Result<Parsed, ConnError> {
    let mut parsed = Parsed {
        status: DoneStatus::Ok,
        quality: Vec::new(),
        password_index: None,
        external: Vec::new(),
        ocr_pages: Vec::new(),
    };
    let candidates = Candidates::new(task);
    let doc = match engine::open(data, candidates.iter()) {
        Ok(doc) => doc,
        Err(OpenError::PasswordRequired) => {
            parsed.status = DoneStatus::PasswordRequired;
            parsed.flag(QualityFlag::PasswordRequired);
            return Ok(parsed);
        }
        Err(OpenError::Unsupported(encryption)) => {
            emit_encryption(blocks, sink, encryption.as_ref(), None)?;
            parsed.flag(QualityFlag::Encrypted);
            return Ok(parsed);
        }
        Err(OpenError::BrokenEncryption(encryption)) => {
            emit_encryption(blocks, sink, encryption.as_ref(), None)?;
            parsed.flag(QualityFlag::Encrypted);
            parsed.status = DoneStatus::Failed;
            return Ok(parsed);
        }
        Err(OpenError::Invalid) => {
            parsed.status = DoneStatus::Failed;
            return Ok(parsed);
        }
    };
    parsed.password_index = doc.password_index();
    let mut out = Out {
        blocks,
        sink,
        max_string: usize::try_from(task.limits.max_string).unwrap_or(usize::MAX),
    };
    emit_metadata(&doc, &mut out)?;

    // 逐页
    let page_count = doc.page_count();
    let pages = page_count.min(MAX_PAGES);
    if page_count > MAX_PAGES {
        parsed.flag(QualityFlag::Truncated);
    }
    let mut ocr = OcrTask::new(task, started, recognizer);
    if ocr.active() {
        let base_ms = task.ocr.map_or(0, |settings| settings.budget_ms);
        ocr::plan_document(&doc, pages, &mut ocr, started, base_ms, out.sink)?;
    }
    let mut pages_ocr = PagesOcr {
        ocr,
        seen: HashSet::new(),
    };
    let (mut lines_total, mut images_total, mut failed_pages, mut scanned_pages) =
        (0_usize, 0_usize, 0_usize, 0_usize);
    for index in 0..pages {
        if out.blocks.stopped() {
            break;
        }
        let number = u32::try_from(index + 1).unwrap_or(u32::MAX);
        let scan = doc.scan_page(index, &mut |_| false);
        if scan.failed {
            failed_pages += 1;
            parsed.flag(QualityFlag::PartialFailure);
        }
        if scan.ops_truncated || scan.truncated {
            parsed.flag(QualityFlag::Truncated);
        }
        images_total += scan.images.len();
        let (width, height) = doc.page_size(index).unwrap_or((612.0, 842.0));
        let garbled = layout::garbled(&scan.glyphs);
        if garbled {
            parsed.flag(QualityFlag::GarbledTextLayer);
        }
        let scanned = ocr::is_scanned(&scan, width, height);
        if scanned {
            scanned_pages += 1;
        }
        if garbled || scanned {
            parsed.ocr_pages.push(number);
            let page = Page {
                index,
                number,
                width,
                height,
            };
            lines_total +=
                pages_ocr.whole_page(&doc, &page, &scan, garbled, &mut out, &mut parsed)?;
        } else {
            let text = layout::layout(&scan.glyphs, height);
            if text.out_of_order {
                parsed.flag(QualityFlag::PossiblyOutOfOrder);
            }
            lines_total += emit_page_text(&mut out, number, text)?;
            pages_ocr.page_images(&doc, index, number, &scan, &mut out, &mut parsed)?;
        }
    }
    if pages > 0 && failed_pages == pages {
        parsed.status = DoneStatus::Failed;
    }
    // 扫描页数（`doc show` 用，ADR-0038 D89 第 1 点）：页面分类的结果，乱码页不算；放在逐页之后
    out.metadata("scanned_page_count", scanned_pages.to_string())?;
    let all_scanned = pages > 0 && scanned_pages == pages;
    let image_only = lines_total == 0 && images_total > 0 && parsed.ocr_pages.is_empty();
    if all_scanned || image_only {
        parsed.flag(QualityFlag::NoTextLayer);
    }

    // 对象：表单域、脚本、外部引用、附件
    let found = objects::walk(&doc, pages);
    if found.truncated {
        parsed.flag(QualityFlag::Truncated);
    }
    for field in &found.fields {
        let mut spec = BlockSpec::new(
            BlockKind::KeyValue {
                key: field.key.clone(),
            },
            field.value.clone(),
            Locator {
                page: field.page,
                ..Locator::default()
            },
        );
        if field.hidden {
            spec.hidden = Some(HiddenReason::Other);
        }
        if out.blocks.emit(out.sink, spec)?.is_none() {
            break;
        }
    }
    let mut script_blocks = Vec::new();
    for script in &found.scripts {
        let spec = BlockSpec::new(
            BlockKind::Code {
                language: Some("javascript".to_string()),
            },
            script.code.clone(),
            Locator {
                page: script.page,
                ..Locator::default()
            },
        );
        match out.blocks.emit(out.sink, spec)? {
            Some(block) => script_blocks.push(block.0),
            None => break,
        }
    }
    for found_ref in &found.refs {
        let is_script = found_ref.kind == clairmap_contracts::ir::ExternalRefKind::Other
            && found_ref.target == "JavaScript";
        parsed.external.push(WireExternalRef {
            kind: found_ref.kind,
            target: found_ref.target.clone(),
            block: if is_script {
                script_blocks.first().copied()
            } else {
                None
            },
        });
    }
    for attachment in &found.attachments {
        if out.blocks.stopped() {
            break;
        }
        let decoded = attachment.stream.decoded();
        let size = decoded.as_ref().ok().map(|data| data.len() as u64);
        let member = truncate(&attachment.name, out.max_string);
        let spec = BlockSpec::new(
            BlockKind::Member {
                entry: MemberEntry::File,
                size,
                packed_size: None,
                modified: attachment.modified,
                encrypted: None,
            },
            member.clone(),
            Locator {
                page: attachment.page,
                member: Some(member),
                ..Locator::default()
            },
        );
        out.blocks.emit(out.sink, spec)?;
        match decoded {
            Ok(data) => {
                let spec = ChildSpec {
                    name: attachment.name.clone(),
                    name_raw: None,
                    name_encoding: None,
                    relation: ChildRelation::Attachment,
                    modified: attachment.modified,
                    size: data.len() as u64,
                };
                if let ChildOutcome::Corrupt { .. } =
                    children.emit(spec, &mut std::io::Cursor::new(data))?
                {
                    parsed.flag(QualityFlag::PartialFailure);
                }
            }
            Err(StreamError::TooLarge | StreamError::Undecodable) => {
                parsed.flag(QualityFlag::PartialFailure);
            }
        }
    }
    Ok(parsed)
}

/// 一页的位置与尺寸（pt）。
struct Page {
    index: usize,
    number: u32,
    width: f32,
    height: f32,
}

/// 逐页 OCR 的状态：任务的 OCR（预算、缓存）与全文档已选过的图片对象号（D85 第 2 点）。
struct PagesOcr<'e> {
    ocr: OcrTask<'e>,
    seen: HashSet<(u32, i32)>,
}

impl PagesOcr<'_> {
    /// 扫描页或乱码页：整页渲染、识别，识别出文字时替换文本层（D85 第 1 点、D84 第 1 点）。返回发出的文本层行数。
    fn whole_page<Sink: IrSink>(
        &mut self,
        doc: &Document,
        page: &Page,
        scan: &PageScan,
        garbled: bool,
        out: &mut Out<'_, '_, '_, Sink>,
        parsed: &mut Parsed,
    ) -> Result<usize, ConnError> {
        let dpi = ocr::render_dpi(&scan.images);
        let scale = dpi as f32 / 72.0;
        let planned_size = || doc.render_size(page.index, scale).map(|(w, h, _)| (w, h));
        let (recognition, size) = if let Some(skipped) = self.ocr.skipped() {
            (Recognition::skipped(skipped), planned_size())
        } else {
            match doc.render_page(page.index, scale) {
                Some((pixels, _)) => {
                    let key = ocr::page_key(dpi, &pixels);
                    let recognition =
                        ocr::recognize(&mut self.ocr, &pixels, key, ocr::MAX_PAGE_LINES);
                    (recognition, Some(pixels.dimensions()))
                }
                None => (Recognition::failed(), planned_size()),
            }
        };
        let mut lines = 0;
        if !recognition.done() && !garbled {
            let text = layout::layout(&scan.glyphs, page.height);
            if text.out_of_order {
                parsed.flag(QualityFlag::PossiblyOutOfOrder);
            }
            lines = emit_page_text(out, page.number, text)?;
        }
        if let Some(size) = size {
            let bbox = (0.0, 0.0, page.width, page.height);
            emit_ocr_image(out, page.number, bbox, size, recognition, parsed)?;
        } else {
            parsed.flag(QualityFlag::PartialFailure);
        }
        Ok(lines)
    }

    /// 文本页上够大的图片（D85 第 2 点）：选出来、解出像素、识别，每张一个 `image` 块。
    fn page_images<Sink: IrSink>(
        &mut self,
        doc: &Document,
        index: usize,
        number: u32,
        scan: &PageScan,
        out: &mut Out<'_, '_, '_, Sink>,
        parsed: &mut Parsed,
    ) -> Result<(), ConnError> {
        let selection = ocr::select(&scan.images, &mut self.seen);
        if selection.truncated {
            parsed.flag(QualityFlag::Truncated);
        }
        if selection.picks.is_empty() {
            return Ok(());
        }
        let skipped = self.ocr.skipped();
        // 关掉或不可用时不解像素。
        let second = if skipped.is_none() {
            ocr::scan_with_pixels(doc, index, &selection.picks)
        } else {
            PageScan::default()
        };
        let mut remaining = ocr::MAX_PAGE_LINES;
        for &pick in &selection.picks {
            let first = &scan.images[pick];
            let bbox = (first.x, first.y, first.width, first.height);
            let mut size = (first.pixel_width, first.pixel_height);
            let recognition = match skipped {
                Some(state) => Recognition::skipped(state),
                None => match ocr::picked(first, &second, pick).and_then(|i| i.pixels.as_ref()) {
                    Some(pixels) if wants_ocr(pixels) => {
                        size = pixels.dimensions();
                        ocr::recognize(&mut self.ocr, pixels, plan::key(pixels), remaining)
                    }
                    Some(pixels) => {
                        size = pixels.dimensions();
                        Recognition::skipped(OcrState::SkippedSmall)
                    }
                    None => Recognition::failed(),
                },
            };
            remaining = remaining.saturating_sub(recognition.lines.len());
            if !emit_ocr_image(out, number, bbox, size, recognition, parsed)? {
                break;
            }
        }
        Ok(())
    }
}

/// 一张识别过（或没识别）的图：`image` 块（`locator.bbox` 是它在页面上的位置 `bbox`：x、y、宽、高，pt）与 OCR 行
/// （像素坐标按 `bbox` 与像素尺寸 `size` 换算到页面 pt），并记质量标记。完整识别（不是取自缓存）的图发完马上冲刷。
/// 发射器停止时返回 `false`。
fn emit_ocr_image<Sink: IrSink>(
    out: &mut Out<'_, '_, '_, Sink>,
    page: u32,
    bbox: (f32, f32, f32, f32),
    size: (u32, u32),
    recognition: Recognition,
    parsed: &mut Parsed,
) -> Result<bool, ConnError> {
    if matches!(
        recognition.state,
        Some(OcrState::SkippedDisabled | OcrState::SkippedUnavailable)
    ) {
        parsed.flag(QualityFlag::OcrSkipped);
    }
    if recognition.incomplete {
        parsed.flag(QualityFlag::PartialFailure);
    }
    if recognition.truncated {
        parsed.flag(QualityFlag::Truncated);
    }
    let (x, y, width, height) = bbox;
    let kind = image_kind(size.0, size.1, recognition.state, recognition.cache);
    let spec = BlockSpec::new(kind, "", pt_locator(page, x, y, x + width, y + height));
    let Some(parent) = out.blocks.emit(out.sink, spec)? else {
        return Ok(false);
    };
    let sx = width / size.0.max(1) as f32;
    let sy = height / size.1.max(1) as f32;
    let locator = |x0: f32, y0: f32, x1: f32, y1: f32| {
        pt_locator(page, x + x0 * sx, y + y0 * sy, x + x1 * sx, y + y1 * sy)
    };
    match emit_lines(out.blocks, out.sink, parent, recognition.lines, &locator)? {
        None => return Ok(false),
        Some(0) => {}
        Some(_) => parsed.flag(QualityFlag::OcrApplied),
    }
    // 完整识别的图马上发出：核心收到才续期并写缓存（D86 第 2、4 点）。
    if recognition.cache.is_some_and(|cache| !cache.cached) {
        out.blocks.flush(out.sink)?;
    }
    Ok(true)
}

/// 发块的两端与非正文字符串的上限。
struct Out<'b, 'e, 's, Sink> {
    blocks: &'b mut BlockEmitter<'e, Sink>,
    sink: &'s mut Sink,
    max_string: usize,
}

impl<Sink: IrSink> Out<'_, '_, '_, Sink> {
    fn metadata(&mut self, name: &str, value: impl Into<String>) -> Result<(), ConnError> {
        let value = value.into();
        let value = value.trim();
        if value.is_empty() {
            return Ok(());
        }
        let spec = BlockSpec::new(
            BlockKind::Metadata {
                name: name.to_string(),
            },
            value,
            Locator::default(),
        );
        self.blocks.emit(self.sink, spec)?;
        Ok(())
    }
}

/// 加密的属性（打开失败时也发，只要读得出加密字典）。
fn emit_encryption<Sink: IrSink>(
    blocks: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    encryption: Option<&engine::Encryption>,
    user_password_state: Option<&str>,
) -> Result<(), ConnError> {
    let mut out = Out {
        blocks,
        sink,
        max_string: usize::MAX,
    };
    out.metadata("pdf.encrypted", "true")?;
    if let Some(encryption) = encryption {
        out.metadata("pdf.encryption.filter", encryption.filter.clone())?;
        out.metadata("pdf.encryption.algorithm", encryption.algorithm.clone())?;
        if let Some(revision) = encryption.revision {
            out.metadata("pdf.encryption.revision", revision.to_string())?;
        }
    }
    if let Some(state) = user_password_state {
        out.metadata("pdf.encryption.user_password_state", state)?;
    }
    Ok(())
}

/// 属性块：页数、版本、加密、Info、XMP（D84 第 3 点）。
fn emit_metadata<Sink: IrSink>(
    doc: &Document,
    out: &mut Out<'_, '_, '_, Sink>,
) -> Result<(), ConnError> {
    out.metadata("page_count", doc.page_count().to_string())?;
    out.metadata("pdf.version", doc.version())?;
    if let Some(encryption) = doc.encryption() {
        // 只设了属主口令（用户口令为空）的直接打开；用候选口令打开的记 `candidate`（口令本身不记）。
        let user_password_state = if doc.password_index().is_some() {
            "candidate"
        } else {
            "empty"
        };
        emit_encryption(
            out.blocks,
            out.sink,
            Some(encryption),
            Some(user_password_state),
        )?;
    }
    for (key, value) in doc.info() {
        let Some(name) = meta::info_name(key) else {
            continue;
        };
        let text = match value {
            engine::InfoValue::Text(bytes) => strings::text_string(&bytes),
            engine::InfoValue::Date(date) => date,
        };
        out.metadata(name, text)?;
    }
    if let Some(info) = doc.info_dict() {
        let custom = info
            .keys()
            .into_iter()
            .filter(|key| meta::info_name(key).is_none())
            .take(meta::INFO_MAX_CUSTOM)
            .collect::<Vec<_>>();
        for key in custom {
            if let Some(bytes) = info.string(&key) {
                let name = format!("info.{}", truncate(&key, 256));
                out.metadata(&name, strings::text_string(&bytes))?;
            } else if let Some(name_value) = info.name(&key) {
                out.metadata(&format!("info.{}", truncate(&key, 256)), name_value)?;
            }
        }
    }
    if let Some(stream) = doc.catalog().and_then(|catalog| catalog.stream("Metadata"))
        && let Ok(xml) = stream.decoded()
    {
        for (name, value) in meta::xmp_fields(&xml) {
            out.metadata(&name, value)?;
        }
    }
    Ok(())
}

/// 一页的段落与行。返回发出的行数。
fn emit_page_text<Sink: IrSink>(
    out: &mut Out<'_, '_, '_, Sink>,
    page: u32,
    text: layout::PageText,
) -> Result<usize, ConnError> {
    let mut lines = 0;
    for paragraph in text.paragraphs {
        let (x0, y0, x1, y1) = paragraph.bounds();
        let Some(parent) = out.blocks.emit(
            out.sink,
            BlockSpec::new(BlockKind::Paragraph, "", pt_locator(page, x0, y0, x1, y1)),
        )?
        else {
            return Ok(lines);
        };
        for line in paragraph.lines {
            let spec = BlockSpec::new(
                BlockKind::TextLine,
                line.text,
                pt_locator(page, line.x0, line.y0, line.x1, line.y1),
            )
            .with_parent(parent);
            if out.blocks.emit(out.sink, spec)?.is_none() {
                return Ok(lines);
            }
            lines += 1;
        }
    }
    Ok(lines)
}

/// 页面坐标（pt，左上角原点）的定位：取到 0.1 pt（块 ID 的输入含坐标，各平台一致），负的截到 0。
fn pt_locator(page: u32, x0: f32, y0: f32, x1: f32, y1: f32) -> Locator {
    let clean = |v: f32| {
        if v.is_finite() {
            ((v * 10.0).round() / 10.0).max(0.0)
        } else {
            0.0
        }
    };
    let (x, y) = (clean(x0), clean(y0));
    Locator {
        page: Some(page),
        bbox: Some(BBox {
            x,
            y,
            width: (clean(x1) - x).max(0.0),
            height: (clean(y1) - y).max(0.0),
            unit: BBoxUnit::Pt,
        }),
        ..Locator::default()
    }
}

/// 在字符边界上截到 `max` 字节。
fn truncate(text: &str, max: usize) -> String {
    let mut cut = text.len().min(max);
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    text[..cut].to_string()
}
