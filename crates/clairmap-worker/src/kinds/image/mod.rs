//! `image` 种类（ADR-0037 D71–D77；sandbox.md 第 8 节）：解析 png、jpg / jpeg、bmp、gif、tif / tiff、webp，
//! 产出尺寸、元数据、二维码与 OCR 文字。解析器 `clairmap.image`。
//!
//! # 任务流程（[`run_image`]）
//!
//! 1. 取开头一段判定魔数族；不是这六种图片的（声明的扩展名与内容不符）以 `redirect` 结束：以后有专门解析器的二进制族报
//!    那个族，其余交给 `text` 种类（与 `container` 种类的做法相同）；
//! 2. 发 `ir-head`；读元数据（[`meta`]），每项一个 `metadata` 块；
//! 3. 逐帧 / 逐页解码（[`decode`]），每帧一个 `image` 块（`width`、`height`、`ocr`、`ocr_profile`；gif 的帧与 tiff 的页带
//!    `locator.page`），其下依次是 OCR 的 `text_line` 子块（`origin = ocr`、`confidence`、`locator.bbox` 用 `px`）与
//!    二维码的 `qr_code` 子块；
//! 4. 发 `ir-refs`（空）与 `done`。
//!
//! 开 OCR 且模型可用时，第 2 步之前先预扫一遍：给每帧要识别的像素算图片键，发 `ocr-plan`，按 `ocr-cache` 的答复取命中的
//! 缓存行、换成延长后的时间预算（[`plan`]，ADR-0038 D86）。命中的帧不再识别，`image` 块带 `ocr_cached = true`；
//! 完整识别完的帧带 `ocr_key`，核心提交时写进缓存。
//!
//! # OCR 的决定（每帧一次，D75、D77）
//!
//! | 条件 | `ocr` |
//! |---|---|
//! | 短边小于 [`SMALL_SIDE`] 或面积小于 [`SMALL_AREA`] | `skipped_small` |
//! | 任务关掉了 OCR（`task.ocr.enabled = false`，或核心没给 OCR 设置） | `skipped_disabled` |
//! | 模型缺失或哈希不符（预加载时判定） | `skipped_unavailable` |
//! | 本文档的 OCR 缓存里有这帧（预扫时命中） | `done`（`ocr_cached`，子块来自缓存） |
//! | 时间预算（`task.ocr.budget_ms`，从收到任务起算；`ocr-cache` 答复后每完整识别一张图后推 `per_item_ms`，不超过 `max_budget_ms`）已用完 | `skipped_budget` |
//! | 其余 | `done`（与之前某帧像素完全相同的 gif 帧不重复识别，记 `done`、没有子块） |
//!
//! 超过 5,000 万像素的帧先缩到 5,000 万像素再识别（坐标映射回原图）。文档的质量标记：有 OCR 行时 `ocr_applied`；
//! 有帧因关闭或不可用而没识别时 `ocr_skipped`（`parse run --ocr-pending` 按它重新入队）；有帧因预算没识别、识别中途
//! 到时或出错、解码失败或太大时 `partial_failure`；帧 / 页 / 行数超上限时 `truncated`。一帧都解不出来：`failed`。
//!
//! 时间预算用 `std::time::Instant`（Linux 上走 vDSO，不进 seccomp；见 ADR-0037 实现回写）。

pub(crate) mod decode;
pub(crate) mod meta;
pub(crate) mod ocr;
pub(crate) mod plan;
pub(crate) mod qr;

use std::collections::HashSet;
use std::io::{BufReader, Read, Seek, SeekFrom, Write};
use std::time::{Duration, Instant};

use clairmap_contracts::ir::{
    BBox, BBoxUnit, BlockKind, Locator, OcrState, ParserInfo, QualityFlag, TextOrigin,
};
use clairmap_contracts::worker::{
    Done, DoneStats, DoneStatus, DoneWarnings, Hello, MagicFamily, Task,
};
use image::RgbImage;

use crate::emit::IrEmitter;
use crate::frame::{Conn, ConnError, IrSink};
use crate::kinds::container::input::{BlockSource, SeekableInput};
use crate::kinds::container::split_conn;
use crate::kinds::text::blocks::{BlockEmitter, BlockSpec};
use crate::kinds::text::dispatch::family_name;
use crate::kinds::text::{head_of, magic};

use self::decode::{Content, Frame, Next};

/// `clairmap.image`（与核心的 `clairmap-core/src/infra/sandbox/parsers.rs` 是同一张表；版本只在输出会变时加一）。
pub(crate) const IMAGE_ID: &str = "clairmap.image";
pub(crate) const IMAGE_VERSION: &str = "1";

/// 小图标：短边小于此值不做 OCR（D75 第 2 点）。
pub(crate) const SMALL_SIDE: u32 = 24;
/// 小图标：面积小于此值不做 OCR。
pub(crate) const SMALL_AREA: u64 = 4_096;
/// 识别前的像素上限：超过的先缩小（D75 第 1 点）。
const OCR_MAX_PIXELS: u64 = 50_000_000;
/// 读输入的缓冲（解码器按小块读，经它合并成整段取数）。
const READ_BUFFER: usize = 64 << 10;

/// `ir-head.parser`。
pub(crate) fn info() -> ParserInfo {
    ParserInfo {
        id: IMAGE_ID.to_string(),
        version: IMAGE_VERSION.to_string(),
    }
}

/// 本种类的任务会话：发 `hello` 之后收 `task`，按 [`run_image`] 处理，发 `done`。
pub(crate) fn run_session<R: Read, W: Write>(
    conn: &mut Conn<R, W>,
    hello: &Hello,
) -> Result<(), ConnError> {
    crate::session::send_hello(conn, hello)?;
    let task = crate::session::recv_task(conn)?;
    let done = run_image(conn, &task)?;
    crate::session::send_done(conn, &done)
}

fn is_image(family: MagicFamily) -> bool {
    matches!(
        family,
        MagicFamily::Png
            | MagicFamily::Jpeg
            | MagicFamily::Gif
            | MagicFamily::Bmp
            | MagicFamily::Tiff
            | MagicFamily::Webp
    )
}

/// `TaskKind::Parse` 在 `image` 种类上的实现。返回要发的 `done`（调用方发）。协议层的错误原样返回。
pub(crate) fn run_image<R: Read, W: Write>(
    conn: &mut Conn<R, W>,
    task: &Task,
) -> Result<Done, ConnError> {
    let started = Instant::now();
    let (mut source, _children, mut sink) = split_conn(conn, task);
    let detected = sniff(&mut source)?;
    let family = match detected {
        Some(family) if is_image(family) => family,
        other => {
            // 改派只允许在发出任何 IR 帧之前（规范第 7.5 节）：这里什么帧都还没发。
            return Ok(Done {
                status: DoneStatus::Redirect,
                redirect_to: Some(match other {
                    Some(family) if magic::has_parser_later(family) => family,
                    _ => MagicFamily::Text,
                }),
                quality: Vec::new(),
                stats: DoneStats::default(),
                warnings: DoneWarnings::default(),
                password_index: None,
            });
        }
    };
    let mut state = FrameState::new(task, started);
    // 预扫与 ocr-plan（D86）：只在开了 OCR、模型可用时做；在 working 里、ir-head 之前发。
    if state.enabled && ocr::engine().is_some() {
        if source.seek(SeekFrom::Start(0)).is_err() {
            return Err(ConnError::Broken);
        }
        let mut planner = plan::Planner::default();
        let reader = BufReader::with_capacity(READ_BUFFER, &mut source);
        decode::frames(reader, family, &mut |frame| {
            if let Content::Pixels(pixels) = &frame.content
                && wants_ocr(pixels)
            {
                let (width, height) = pixels.dimensions();
                if !planner.add(plan::key(pixels), u64::from(width) * u64::from(height)) {
                    return Ok::<_, ConnError>(Next::Stop);
                }
            }
            Ok(Next::Continue)
        })?;
        if let Some(request) = planner.plan() {
            let reply = sink.ocr_plan(&request)?;
            let (hits, extension) = plan::CacheHits::from_reply(&planner, reply);
            state.planned(hits, extension);
        }
    }
    let mismatch = magic::extension_mismatch(task.format_hint.as_deref(), Some(family));
    sink.send_head(&head_of(task, info(), family_name(family), None, mismatch))?;

    let mut emitter = IrEmitter::new(&task.limits);
    let (block_quality, block_truncated, block_omitted) = {
        let mut blocks = BlockEmitter::new(&mut emitter);
        // 元数据
        {
            let mut reader = BufReader::with_capacity(READ_BUFFER, &mut source);
            for (name, value) in meta::read(&mut reader, family, task.input_len) {
                let spec = BlockSpec::new(BlockKind::Metadata { name }, value, Locator::default());
                if blocks.emit(&mut sink, spec)?.is_none() {
                    break;
                }
            }
        }
        // 帧 / 页
        if source.seek(SeekFrom::Start(0)).is_err() {
            return Err(ConnError::Broken);
        }
        let reader = BufReader::with_capacity(READ_BUFFER, &mut source);
        let decoded = decode::frames(reader, family, &mut |frame| {
            state.frame(frame, &mut blocks, &mut sink)
        })?;
        if decoded.truncated {
            state.flag(QualityFlag::Truncated);
        }
        (
            blocks.quality(),
            blocks.truncated_texts(),
            blocks.omitted_bytes(),
        )
    };
    emitter.refs(&mut sink, Vec::new(), Vec::new())?;
    let summary = emitter.finish(&mut sink)?;

    let mut quality = summary.quality;
    for flag in block_quality
        .into_iter()
        .chain(state.quality.iter().copied())
    {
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
    let status = if state.decoded_frames == 0 && state.failed_frames > 0 {
        DoneStatus::Failed
    } else {
        DoneStatus::Ok
    };
    Ok(Done {
        status,
        redirect_to: None,
        quality,
        stats,
        warnings: summary.warnings,
        password_index: None,
    })
}

/// 取开头一段判定魔数族。读不出来：`None`（按改派处理）。
fn sniff<S: BlockSource>(source: &mut SeekableInput<S>) -> Result<Option<MagicFamily>, ConnError> {
    let len = usize::try_from(source.len().min(magic::SNIFF_LEN as u64)).unwrap_or(0);
    let mut head = vec![0u8; len];
    let mut filled = 0;
    while filled < len {
        match source.read(&mut head[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(_) if source.quota_exhausted() => break,
            Err(_) => return Err(ConnError::Broken),
        }
    }
    head.truncate(filled);
    Ok(magic::sniff(&head))
}

/// 逐帧处理的状态：OCR 设置、预算、去重与质量标记。
struct FrameState {
    enabled: bool,
    threads: u32,
    deadline: Option<Instant>,
    /// 任务给的 OCR 预算（`task.ocr.budget_ms`）。
    base_ms: u64,
    /// `ocr-cache` 答复的续期规则；没发 `ocr-plan` 时没有，预算就是 `base_ms`。
    extension: Option<plan::Extension>,
    /// 完整识别了的图数（按它续期）。
    completed: u64,
    /// 已识别过的 gif 帧的图片键（相同的帧不重复识别）。
    seen: HashSet<[u8; 32]>,
    /// 本文档的 OCR 缓存里命中的帧（`ocr-cache` 的答复）。
    hits: plan::CacheHits,
    started: Instant,
    quality: Vec<QualityFlag>,
    decoded_frames: u32,
    failed_frames: u32,
}

impl FrameState {
    fn new(task: &Task, started: Instant) -> Self {
        let (enabled, threads, base_ms, deadline) = match task.ocr {
            Some(settings) => (
                settings.enabled,
                settings
                    .threads
                    .clamp(1, clairmap_contracts::worker::OCR_THREADS_MAX),
                settings.budget_ms,
                started.checked_add(Duration::from_millis(settings.budget_ms)),
            ),
            None => (false, 1, 0, None),
        };
        Self {
            enabled,
            threads,
            deadline,
            base_ms,
            extension: None,
            completed: 0,
            seen: HashSet::new(),
            hits: plan::CacheHits::default(),
            started,
            quality: Vec::new(),
            decoded_frames: 0,
            failed_frames: 0,
        }
    }

    /// 收到 `ocr-cache`：记下命中项与续期规则（D86 第 2 点）。
    fn planned(&mut self, hits: plan::CacheHits, extension: plan::Extension) {
        self.hits = hits;
        self.extension = Some(extension);
        self.rebudget();
    }

    /// 完整识别了一张图：预算后推一张图的份（核心收到这张图的块时同样续期）。
    fn completed_one(&mut self) {
        self.completed = self.completed.saturating_add(1);
        self.rebudget();
    }

    fn rebudget(&mut self) {
        if let Some(extension) = self.extension {
            let budget_ms = extension.budget_ms(self.base_ms, self.completed);
            self.deadline = self
                .started
                .checked_add(Duration::from_millis(budget_ms))
                .or(self.deadline);
        }
    }

    fn flag(&mut self, flag: QualityFlag) {
        if !self.quality.contains(&flag) {
            self.quality.push(flag);
        }
    }

    fn expired(&self) -> bool {
        self.deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
    }

    /// 处理一帧：决定 OCR、识别、找码，发 `image` 块与它的子块。
    fn frame<Sink: IrSink>(
        &mut self,
        frame: Frame,
        blocks: &mut BlockEmitter<'_, Sink>,
        sink: &mut Sink,
    ) -> Result<Next, ConnError> {
        if blocks.stopped() {
            return Ok(Next::Stop);
        }
        let locator = Locator {
            page: frame.page,
            ..Locator::default()
        };
        let pixels = match frame.content {
            Content::Pixels(pixels) => pixels,
            other => {
                if matches!(other, Content::Failed) {
                    self.failed_frames += 1;
                } else {
                    self.decoded_frames += 1;
                }
                self.flag(QualityFlag::PartialFailure);
                if frame.width > 0 && frame.height > 0 {
                    let kind = image_kind(frame.width, frame.height, None, None);
                    blocks.emit(sink, BlockSpec::new(kind, "", locator))?;
                }
                return Ok(if blocks.stopped() {
                    Next::Stop
                } else {
                    Next::Continue
                });
            }
        };
        self.decoded_frames += 1;
        let (width, height) = pixels.dimensions();
        let (ocr, lines, cache) = self.ocr(&pixels, frame.page.is_some());
        let codes = if self.expired() {
            self.flag(QualityFlag::PartialFailure);
            Vec::new()
        } else {
            qr::scan(&pixels)
        };
        drop(pixels);
        let Some(parent) = blocks.emit(
            sink,
            BlockSpec::new(image_kind(width, height, Some(ocr), cache), "", locator),
        )?
        else {
            return Ok(Next::Stop);
        };
        for line in lines {
            let (x0, y0, x1, y1) = line.quad.bounds();
            let mut spec = BlockSpec::new(
                BlockKind::TextLine,
                line.text,
                px_locator(frame.page, x0, y0, x1 - x0, y1 - y0),
            )
            .with_parent(parent)
            .with_origin(TextOrigin::Ocr);
            spec.confidence = Some(line.confidence.clamp(0.0, 1.0));
            if blocks.emit(sink, spec)?.is_none() {
                return Ok(Next::Stop);
            }
            self.flag(QualityFlag::OcrApplied);
        }
        for code in codes {
            let (x, y, w, h) = code.bbox;
            let spec = BlockSpec::new(
                BlockKind::QrCode,
                code.text,
                px_locator(frame.page, x, y, w, h),
            )
            .with_parent(parent);
            if blocks.emit(sink, spec)?.is_none() {
                return Ok(Next::Stop);
            }
        }
        // 完整识别的图马上发出：核心收到才续期并写缓存（D86 第 2、4 点）。
        if cache.is_some_and(|cache| !cache.cached) {
            blocks.flush(sink)?;
        }
        Ok(Next::Continue)
    }

    /// 一帧的 OCR：决定状态，需要时识别。`dedupe` 为真（多帧格式）时与之前像素完全相同的帧不重复识别。
    /// 第三项是 `image` 块上的缓存属性（图片键与是否取自缓存），只在结果完整时给出。
    fn ocr(
        &mut self,
        pixels: &RgbImage,
        dedupe: bool,
    ) -> (OcrState, Vec<ocr::Line>, Option<Cache>) {
        let (width, height) = pixels.dimensions();
        if !wants_ocr(pixels) {
            return (OcrState::SkippedSmall, Vec::new(), None);
        }
        if !self.enabled {
            self.flag(QualityFlag::OcrSkipped);
            return (OcrState::SkippedDisabled, Vec::new(), None);
        }
        let Some(engine) = ocr::engine() else {
            self.flag(QualityFlag::OcrSkipped);
            return (OcrState::SkippedUnavailable, Vec::new(), None);
        };
        let key = plan::key(pixels);
        // 重复的帧：没有子块，也不带图片键（否则核心会用空的行覆盖这张图的缓存）。
        if dedupe && !self.seen.insert(key) {
            return (OcrState::Done, Vec::new(), None);
        }
        if let Some(cached) = self.hits.get(&key) {
            let lines = plan::cached_lines(cached, width, height);
            return (OcrState::Done, lines, Some(Cache { key, cached: true }));
        }
        if self.expired() {
            self.flag(QualityFlag::PartialFailure);
            return (OcrState::SkippedBudget, Vec::new(), None);
        }
        let pixels_count = u64::from(width) * u64::from(height);
        let (scaled, factor) = if pixels_count > OCR_MAX_PIXELS {
            let scale = (OCR_MAX_PIXELS as f64 / pixels_count as f64).sqrt();
            let w = ((f64::from(width) * scale) as u32).max(1);
            let h = ((f64::from(height) * scale) as u32).max(1);
            let resized =
                image::imageops::resize(pixels, w, h, image::imageops::FilterType::Triangle);
            (
                Some(resized),
                (width as f32 / w as f32, height as f32 / h as f32),
            )
        } else {
            (None, (1.0, 1.0))
        };
        let deadline = self.deadline;
        let mut expired = || deadline.is_some_and(|deadline| Instant::now() >= deadline);
        let recognized = engine.recognize(
            scaled.as_ref().unwrap_or(pixels),
            self.threads,
            &mut expired,
        );
        if recognized.truncated {
            self.flag(QualityFlag::Truncated);
        }
        // 中途到时或出错的结果不完整，不进缓存。
        let complete = !(recognized.out_of_time || recognized.failed);
        if !complete {
            self.flag(QualityFlag::PartialFailure);
        }
        let lines = recognized
            .lines
            .into_iter()
            .map(|mut line| {
                line.quad = line
                    .quad
                    .map(factor.0, factor.1, 0.0, 0.0)
                    .clamp(width as f32, height as f32);
                line
            })
            .collect();
        if complete {
            self.completed_one();
        }
        (
            OcrState::Done,
            lines,
            complete.then_some(Cache { key, cached: false }),
        )
    }
}

/// `image` 块上的缓存属性。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Cache {
    pub(crate) key: [u8; 32],
    pub(crate) cached: bool,
}

/// 这帧够不够大、值得识别（D75 第 2 点的小图标规则）。
pub(crate) fn wants_ocr(pixels: &RgbImage) -> bool {
    let (width, height) = pixels.dimensions();
    width.min(height) >= SMALL_SIDE && u64::from(width) * u64::from(height) >= SMALL_AREA
}

fn image_kind(width: u32, height: u32, ocr: Option<OcrState>, cache: Option<Cache>) -> BlockKind {
    let done = ocr == Some(OcrState::Done);
    let cache = cache.filter(|_| done);
    BlockKind::Image {
        width: Some(width),
        height: Some(height),
        ocr,
        ocr_profile: done.then(|| ocr::PROFILE.to_string()),
        child_sha256: None,
        ocr_key: cache.map(|cache| plan::hex(&cache.key)),
        ocr_cached: cache.is_some_and(|cache| cache.cached),
    }
}

/// 像素坐标的定位（取整：块 ID 的输入含坐标，整数在各平台上一致）。
fn px_locator(page: Option<u32>, x: f32, y: f32, width: f32, height: f32) -> Locator {
    let clean = |v: f32| {
        if v.is_finite() {
            v.round().max(0.0)
        } else {
            0.0
        }
    };
    Locator {
        page,
        bbox: Some(BBox {
            x: clean(x),
            y: clean(y),
            width: clean(width),
            height: clean(height),
            unit: BBoxUnit::Px,
        }),
        ..Locator::default()
    }
}
