//! 一个任务里的 OCR（ADR-0037 D75、D76，ADR-0038 D85、D86）：`image` 种类与 `pdf` 种类共用。
//!
//! - 开关与可用性：`task.ocr` 关掉或没给时 `skipped_disabled`，模型不可用时 `skipped_unavailable`（[`OcrTask::skipped`]）；
//! - 预算与续期：预算从收到任务起算（`task.ocr.budget_ms`）；收到 `ocr-cache` 答复后每完整识别一张图后推 `per_item_ms`，
//!   不超过 `max_budget_ms`（[`OcrTask::planned`]、[`OcrTask::completed_one`]）；
//! - 缓存：`ocr-plan` 只发一次（[`OcrTask::send_plan`]），命中的图按键取缓存行（[`OcrTask::cached`]）；
//! - 识别：超过 5,000 万像素的图先缩小，结果的坐标映射回原图（[`OcrTask::recognize`]）；
//! - 发块：`image` 块的属性（[`image_kind`]）与 OCR 行的 `text_line` 子块（[`emit_lines`]）。
//!
//! 识别经 [`Recognize`] 接口调用：正式运行是预加载的模型（[`engine`]），单元测试可以换成假的识别器。

use std::time::{Duration, Instant};

use clairmap_contracts::ir::{BlockKind, Locator, OcrState, TextOrigin};
use clairmap_contracts::worker::{OcrCacheLine, Task};
use image::RgbImage;

use crate::frame::{ConnError, IrSink};
use crate::kinds::text::blocks::{BlockEmitter, BlockNo, BlockSpec};

use super::ocr::{self, Line, Recognized};
use super::plan::{self, CacheHits, Extension, PlanSink, Planner};

/// 识别前的像素上限：超过的先缩小（D75 第 1 点）。
pub(crate) const OCR_MAX_PIXELS: u64 = 50_000_000;

/// 识别一张 RGB 图。`expired` 在每次推理前调用，返回真即停止。
pub(crate) trait Recognize {
    fn recognize(
        &self,
        image: &RgbImage,
        threads: u32,
        expired: &mut dyn FnMut() -> bool,
    ) -> Recognized;
}

impl Recognize for ocr::Engine {
    fn recognize(
        &self,
        image: &RgbImage,
        threads: u32,
        expired: &mut dyn FnMut() -> bool,
    ) -> Recognized {
        ocr::Engine::recognize(self, image, threads, expired)
    }
}

/// 预加载过的模型；没有预加载或不可用时为 `None`。
pub(crate) fn engine() -> Option<&'static dyn Recognize> {
    ocr::engine().map(|engine| engine as &dyn Recognize)
}

/// 一张图的识别结果（坐标是输入图的像素坐标）。
pub(crate) struct Outcome {
    pub(crate) lines: Vec<Line>,
    /// 行数超过上限，多出的没有识别。
    pub(crate) truncated: bool,
    /// 识别完整（没有中途到时、没有出错）：只有完整的结果才带图片键、进缓存、算一张完成的图。
    pub(crate) complete: bool,
}

/// 一个任务的 OCR 状态：开关、识别器、预算与续期、缓存命中。
pub(crate) struct OcrTask<'e> {
    enabled: bool,
    engine: Option<&'e dyn Recognize>,
    threads: u32,
    started: Instant,
    deadline: Option<Instant>,
    /// 任务给的 OCR 预算（`task.ocr.budget_ms`）。
    base_ms: u64,
    /// `ocr-cache` 答复的续期规则；没发 `ocr-plan` 时没有，预算就是 `base_ms`。
    extension: Option<Extension>,
    /// 完整识别了的图数（按它续期）。
    completed: u64,
    /// 本文档的 OCR 缓存里命中的图（`ocr-cache` 的答复）。
    hits: CacheHits,
}

impl<'e> OcrTask<'e> {
    /// 按 `task.ocr` 建：`started` 是收到任务的时刻（预算从它起算）。
    pub(crate) fn new(task: &Task, started: Instant, engine: Option<&'e dyn Recognize>) -> Self {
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
            engine,
            threads,
            started,
            deadline,
            base_ms,
            extension: None,
            completed: 0,
            hits: CacheHits::default(),
        }
    }

    /// 开了 OCR 且模型可用：要预扫、发 `ocr-plan`、识别。
    pub(crate) fn active(&self) -> bool {
        self.enabled && self.engine.is_some()
    }

    /// 不识别时的状态：关掉了是 `skipped_disabled`，模型不可用是 `skipped_unavailable`（文档都带 `ocr_skipped`）；
    /// 可以识别时为 `None`。
    pub(crate) fn skipped(&self) -> Option<OcrState> {
        if !self.enabled {
            Some(OcrState::SkippedDisabled)
        } else if self.engine.is_none() {
            Some(OcrState::SkippedUnavailable)
        } else {
            None
        }
    }

    /// 发 `ocr-plan`（清单为空时不发），按答复记下命中项与续期规则（D86 第 1、2 点）。
    pub(crate) fn send_plan<S: PlanSink>(
        &mut self,
        planner: &Planner,
        sink: &mut S,
    ) -> Result<(), ConnError> {
        if let Some(request) = planner.plan() {
            let reply = sink.ocr_plan(&request)?;
            let (hits, extension) = CacheHits::from_reply(planner, reply);
            self.planned(hits, extension);
        }
        Ok(())
    }

    /// 收到 `ocr-cache`：记下命中项与续期规则。
    pub(crate) fn planned(&mut self, hits: CacheHits, extension: Extension) {
        self.hits = hits;
        self.extension = Some(extension);
        self.rebudget();
    }

    /// 完整识别了一张图（带着图片键发出）：预算后推一张图的份（核心收到这张图的块时同样续期）。
    pub(crate) fn completed_one(&mut self) {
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

    /// 预算用完了。
    pub(crate) fn expired(&self) -> bool {
        self.deadline
            .is_some_and(|deadline| Instant::now() >= deadline)
    }

    /// 这张图命中时的缓存行。
    pub(crate) fn cached(&self, key: &[u8; 32]) -> Option<&[OcrCacheLine]> {
        self.hits.get(key)
    }

    /// 识别一张图（调用方已确认 [`OcrTask::active`] 且没到预算）。超过 [`OCR_MAX_PIXELS`] 的先缩小，行的坐标映射回
    /// 输入图并夹到图内。
    pub(crate) fn recognize(&self, pixels: &RgbImage) -> Outcome {
        let Some(engine) = self.engine else {
            return Outcome {
                lines: Vec::new(),
                truncated: false,
                complete: false,
            };
        };
        let (width, height) = pixels.dimensions();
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
        // 中途到时或出错的结果不完整，不进缓存。
        let complete = !(recognized.out_of_time || recognized.failed);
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
        Outcome {
            lines,
            truncated: recognized.truncated,
            complete,
        }
    }
}

/// `image` 块上的缓存属性。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Cache {
    pub(crate) key: [u8; 32],
    pub(crate) cached: bool,
}

/// `image` 块的类型：像素尺寸、OCR 状态与档案、缓存键（只在 `ocr = done` 时有）。
pub(crate) fn image_kind(
    width: u32,
    height: u32,
    ocr: Option<OcrState>,
    cache: Option<Cache>,
) -> BlockKind {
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

/// 把 OCR 行发成 `parent` 的 `text_line` 子块（`origin = ocr`、置信度夹到 0–1）；`locator` 把行在图上的像素外接矩形
/// （x0、y0、x1、y1）换成定位。返回发出的行数；发射器停止时为 `None`。
pub(crate) fn emit_lines<Sink: IrSink>(
    blocks: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    parent: BlockNo,
    lines: Vec<Line>,
    locator: &dyn Fn(f32, f32, f32, f32) -> Locator,
) -> Result<Option<usize>, ConnError> {
    let mut count = 0;
    for line in lines {
        let (x0, y0, x1, y1) = line.quad.bounds();
        let mut spec = BlockSpec::new(BlockKind::TextLine, line.text, locator(x0, y0, x1, y1))
            .with_parent(parent)
            .with_origin(TextOrigin::Ocr);
        spec.confidence = Some(if line.confidence.is_finite() {
            line.confidence.clamp(0.0, 1.0)
        } else {
            0.0
        });
        if blocks.emit(sink, spec)?.is_none() {
            return Ok(None);
        }
        count += 1;
    }
    Ok(Some(count))
}
