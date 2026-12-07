//! 扫描页与页面图片的 OCR（ADR-0038 D85、D86；切片 7 第二部分）。
//!
//! # 页面分类（D85 第 1 点、D84 第 1 点）
//!
//! - **扫描页**：可见文字（不计空白）少于 [`SCANNED_MAX_CHARS`] 个，或其中 U+FFFD 过半；且图片覆盖页面面积的一半以上
//!   （各图片外接矩形的并集，按 [`COVERAGE_GRID`] × [`COVERAGE_GRID`] 的格子估算）；
//! - **乱码页**：文本层不可信（[`super::layout::garbled`]），同样按扫描页处理，文本层的行不输出；
//! - 其余是**文本页**：文本层照常输出，页面上的图片按 D85 第 2 点识别（[`select`]）。
//!
//! 扫描页与乱码页按 [`RENDER_DPI`] 渲染整页（页面上最大那张图片的有效分辨率更高时按它取，至多 [`RENDER_MAX_DPI`]；
//! 渲染图不超过 5,000 万像素，见 [`super::engine::Document::render_page`]），整页识别。页面图的缓存键在像素之前计入
//! 渲染器标识（[`renderer_id`]：渲染器名称、版本与渲染分辨率，D86 第 3 点）。
//!
//! # 文本页上的图片（D85 第 2 点）
//!
//! 在页面上显示不小于 [`IMAGE_MIN_PT`] × [`IMAGE_MIN_PT`] pt、声明的像素不小于小图标阈值（D75 第 2 点）的图片才识别；
//! 同一个图片对象（按对象号）在全文档只识别一次；每页至多 [`MAX_PAGE_IMAGES`] 张（多出的记 `truncated`）。先不解像素
//! 解释一遍页面（分类要用），选中了图片的文本页再解释一遍、只解出选中的那几张（解释是确定的，两遍的图片摆放一一对应）。
//!
//! # 预扫与 `ocr-plan`（D86）
//!
//! 开了 OCR 且模型可用时，正式输出之前先预扫全部页（[`plan_document`]）：分类、渲染扫描页、解出要识别的图片，算出图片键
//! 交给 [`Planner`]，发 `ocr-plan`。渲染的耗时计在任务的基础预算里，所以预扫的渲染至多用基础预算的一半
//! （[`PRESCAN_SHARE`]）；之后的页不再渲染，按“暂定键”（不会命中缓存，只让核心按未命中的项数给足续期次数）记进清单。

use std::collections::HashSet;
use std::time::{Duration, Instant};

use clairmap_contracts::ir::OcrState;
use image::RgbImage;
use sha2::{Digest, Sha256};

use crate::frame::ConnError;
use crate::kinds::image::ocr::Line;
use crate::kinds::image::ocr_task::{Cache, OcrTask, Outcome};
use crate::kinds::image::plan::{self, PlanSink, Planner};
use crate::kinds::image::{SMALL_AREA, SMALL_SIDE, wants_ocr};

use super::engine::{self, Document, ImagePlacement, PageScan};
use super::layout;

/// 扫描页：可见文字少于这么多个（D85 第 1 点）。
pub(crate) const SCANNED_MAX_CHARS: usize = 32;
/// 整页渲染的分辨率（dpi）。
pub(crate) const RENDER_DPI: u32 = 200;
/// 页面图片的有效分辨率更高时，渲染分辨率至多取到这里。
pub(crate) const RENDER_MAX_DPI: u32 = 300;
/// 文本页上的图片：显示宽、高都不小于这么多 pt 才识别（D85 第 2 点）。
pub(crate) const IMAGE_MIN_PT: f32 = 64.0;
/// 每页至多识别的图片数（D85 第 5 点）。
pub(crate) const MAX_PAGE_IMAGES: usize = 64;
/// 每页至多输出的 OCR 行数（D85 第 5 点；整页识别时识别器自己也按这个数截断）。
pub(crate) const MAX_PAGE_LINES: usize = crate::kinds::image::ocr::MAX_LINES;
/// 估算图片覆盖面积的格子数（每边）。
const COVERAGE_GRID: usize = 128;
/// 预扫的渲染至多用掉基础预算的这一份（分母）。
const PRESCAN_SHARE: u64 = 2;

/// 渲染器标识：渲染器名称、版本与渲染分辨率（D86 第 3 点）。
pub(crate) fn renderer_id(dpi: u32) -> String {
    format!("{}@{dpi}dpi", engine::RENDERER)
}

/// 渲染出的页面图的图片键。
pub(crate) fn page_key(dpi: u32, pixels: &RgbImage) -> [u8; 32] {
    plan::key_with_prefix(renderer_id(dpi).as_bytes(), pixels)
}

/// 预扫没来得及渲染的项的暂定键：不会命中缓存（不是任何像素的摘要），只占清单里的一项。
fn provisional_key(what: &str, page: usize, item: usize) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"clairmap.pdf provisional\0");
    hasher.update(what.as_bytes());
    hasher.update((page as u64).to_le_bytes());
    hasher.update((item as u64).to_le_bytes());
    hasher.finalize().into()
}

/// 这一页要不要整页识别：扫描页或乱码页给出渲染分辨率，文本页为 `None`。
pub(crate) fn whole_page_dpi(
    scan: &PageScan,
    width: f32,
    height: f32,
    garbled: bool,
) -> Option<u32> {
    (garbled || is_scanned(scan, width, height)).then(|| render_dpi(&scan.images))
}

/// D85 第 1 点：字少（或 U+FFFD 过半）且图片覆盖过半。
pub(crate) fn is_scanned(scan: &PageScan, width: f32, height: f32) -> bool {
    let (mut visible, mut replacement) = (0_usize, 0_usize);
    for glyph in &scan.glyphs {
        match &glyph.text {
            None => {
                visible += 1;
                replacement += 1;
            }
            Some(text) => {
                for c in text.chars().filter(|c| !c.is_whitespace()) {
                    visible += 1;
                    if c == '\u{FFFD}' {
                        replacement += 1;
                    }
                }
            }
        }
    }
    let few = visible < SCANNED_MAX_CHARS || replacement * 2 > visible;
    few && coverage(&scan.images, width, height) > 0.5
}

/// 图片外接矩形的并集占页面面积的比例（格子中心落在某张图片里的格子数 ÷ 格子总数）。
fn coverage(images: &[ImagePlacement], width: f32, height: f32) -> f32 {
    if images.is_empty() || !(width > 0.0 && height > 0.0) {
        return 0.0;
    }
    let mut covered = vec![false; COVERAGE_GRID * COVERAGE_GRID];
    let cell_w = width / COVERAGE_GRID as f32;
    let cell_h = height / COVERAGE_GRID as f32;
    for image in images {
        if !(image.width > 0.0 && image.height > 0.0) {
            continue;
        }
        // 中心落在 [x0, x1) 里的格子：中心是 (i + 0.5) × cell_w。
        let range = |start: f32, end: f32, cell: f32| {
            let first = ((start / cell) - 0.5).ceil().max(0.0) as usize;
            let last = ((end / cell) - 0.5).ceil().clamp(0.0, COVERAGE_GRID as f32) as usize;
            first.min(COVERAGE_GRID)..last
        };
        let columns = range(image.x, image.x + image.width, cell_w);
        for row in range(image.y, image.y + image.height, cell_h) {
            for column in columns.clone() {
                covered[row * COVERAGE_GRID + column] = true;
            }
        }
    }
    covered.iter().filter(|cell| **cell).count() as f32 / covered.len() as f32
}

/// 渲染分辨率：页面上显示面积最大的那张图片的有效分辨率（像素 ÷ 显示尺寸，按面积折算、与旋转无关），夹到
/// [`RENDER_DPI`]–[`RENDER_MAX_DPI`]；没有图片时取 [`RENDER_DPI`]。
pub(crate) fn render_dpi(images: &[ImagePlacement]) -> u32 {
    let largest = images
        .iter()
        .filter(|image| image.width > 0.0 && image.height > 0.0)
        .max_by(|a, b| (a.width * a.height).total_cmp(&(b.width * b.height)));
    let Some(image) = largest else {
        return RENDER_DPI;
    };
    let pixels = f64::from(image.pixel_width) * f64::from(image.pixel_height);
    let area = f64::from(image.width) * f64::from(image.height);
    let effective = 72.0 * (pixels / area).sqrt();
    if effective.is_finite() {
        (effective.round() as u32).clamp(RENDER_DPI, RENDER_MAX_DPI)
    } else {
        RENDER_DPI
    }
}

/// 一页里要识别的图片（摆放的下标，按内容流顺序）。
pub(crate) struct Selection {
    pub(crate) picks: Vec<usize>,
    /// 够格的图片超过 [`MAX_PAGE_IMAGES`]，多出的没有选。
    pub(crate) truncated: bool,
}

/// D85 第 2 点：显示面积与像素够大的图片才识别。
pub(crate) fn qualifies(image: &ImagePlacement) -> bool {
    image.width >= IMAGE_MIN_PT
        && image.height >= IMAGE_MIN_PT
        && image.pixel_width.min(image.pixel_height) >= SMALL_SIDE
        && u64::from(image.pixel_width) * u64::from(image.pixel_height) >= SMALL_AREA
}

/// 选出文本页上要识别的图片：够格、对象号没出现过（内联图片没有对象号，不去重）、每页至多 [`MAX_PAGE_IMAGES`] 张。
/// `seen` 是全文档已选过的对象号（选中的对象号记进去）。
pub(crate) fn select(images: &[ImagePlacement], seen: &mut HashSet<(u32, i32)>) -> Selection {
    let mut selection = Selection {
        picks: Vec::new(),
        truncated: false,
    };
    for (index, image) in images.iter().enumerate() {
        if !qualifies(image) {
            continue;
        }
        if image.object.is_some_and(|object| seen.contains(&object)) {
            continue;
        }
        if selection.picks.len() >= MAX_PAGE_IMAGES {
            selection.truncated = true;
            break;
        }
        if let Some(object) = image.object {
            seen.insert(object);
        }
        selection.picks.push(index);
    }
    selection
}

/// 再解释一遍这一页，只解出 `picks` 里那几张图片的像素。
pub(crate) fn scan_with_pixels(doc: &Document, index: usize, picks: &[usize]) -> PageScan {
    let mut at = 0_usize;
    doc.scan_page(index, &mut |_| {
        let want = picks.binary_search(&at).is_ok();
        at += 1;
        want
    })
}

/// 第二遍解释出的第 `pick` 张图片：与第一遍的摆放核对（对象号与像素尺寸一致）后给出。
pub(crate) fn picked<'s>(
    first: &ImagePlacement,
    second: &'s PageScan,
    pick: usize,
) -> Option<&'s ImagePlacement> {
    second.images.get(pick).filter(|image| {
        image.object == first.object
            && image.pixel_width == first.pixel_width
            && image.pixel_height == first.pixel_height
    })
}

/// 预扫全部页、发 `ocr-plan`（只在 [`OcrTask::active`] 时调用）。
pub(crate) fn plan_document<S: PlanSink>(
    doc: &Document,
    pages: usize,
    ocr: &mut OcrTask<'_>,
    started: Instant,
    base_ms: u64,
    sink: &mut S,
) -> Result<(), ConnError> {
    let render_until = started.checked_add(Duration::from_millis(base_ms / PRESCAN_SHARE));
    let mut planner = Planner::default();
    let mut seen = HashSet::new();
    'pages: for index in 0..pages {
        let rendering = render_until.is_none_or(|until| Instant::now() < until);
        let scan = doc.scan_page(index, &mut |_| false);
        if scan.failed {
            continue;
        }
        let Some((width, height)) = doc.page_size(index) else {
            continue;
        };
        let garbled = layout::garbled(&scan.glyphs);
        if let Some(dpi) = whole_page_dpi(&scan, width, height, garbled) {
            let item = if rendering {
                doc.render_page(index, dpi as f32 / 72.0)
                    .map(|(pixels, _)| (page_key(dpi, &pixels), pixel_count(&pixels)))
            } else {
                doc.render_size(index, dpi as f32 / 72.0).map(|(w, h, _)| {
                    (
                        provisional_key(&renderer_id(dpi), index, 0),
                        u64::from(w) * u64::from(h),
                    )
                })
            };
            if let Some((key, count)) = item
                && !planner.add(key, count)
            {
                break;
            }
            continue;
        }
        let selection = select(&scan.images, &mut seen);
        if selection.picks.is_empty() {
            continue;
        }
        if !rendering {
            for &pick in &selection.picks {
                let image = &scan.images[pick];
                let count = u64::from(image.pixel_width) * u64::from(image.pixel_height);
                if !planner.add(provisional_key("image", index, pick), count) {
                    break 'pages;
                }
            }
            continue;
        }
        let second = scan_with_pixels(doc, index, &selection.picks);
        for &pick in &selection.picks {
            let Some(pixels) = picked(&scan.images[pick], &second, pick)
                .and_then(|image| image.pixels.as_ref())
                .filter(|pixels| wants_ocr(pixels))
            else {
                continue;
            };
            if !planner.add(plan::key(pixels), pixel_count(pixels)) {
                break 'pages;
            }
        }
    }
    ocr.send_plan(&planner, sink)
}

fn pixel_count(pixels: &RgbImage) -> u64 {
    let (width, height) = pixels.dimensions();
    u64::from(width) * u64::from(height)
}

/// 一张图（渲染的整页或页面上的图片）的识别结果，坐标还是图上的像素坐标。
pub(crate) struct Recognition {
    /// `image` 块的 `ocr`；`None` 是没能识别（渲染或解码失败）。
    pub(crate) state: Option<OcrState>,
    pub(crate) lines: Vec<Line>,
    pub(crate) cache: Option<Cache>,
    /// 结果不完整（到时、出错、到了预算没识别）：这一页的文字可能缺。
    pub(crate) incomplete: bool,
    /// 行数到了上限。
    pub(crate) truncated: bool,
}

impl Recognition {
    /// OCR 关掉了或不可用。
    pub(crate) fn skipped(state: OcrState) -> Self {
        Self {
            state: Some(state),
            lines: Vec::new(),
            cache: None,
            incomplete: false,
            truncated: false,
        }
    }

    /// 渲染或解码失败。
    pub(crate) fn failed() -> Self {
        Self {
            state: None,
            lines: Vec::new(),
            cache: None,
            incomplete: true,
            truncated: false,
        }
    }

    /// 识别出了文字（取自缓存或本次识别），整页识别时据此替换文本层。
    pub(crate) fn done(&self) -> bool {
        self.state == Some(OcrState::Done)
    }
}

/// 识别一张图：先查缓存，再看预算，最后识别。`max_lines` 是这一页还能输出的行数：超出时截断，这张图的结果不完整、
/// 不带图片键（不进缓存、不算一张完成的图）。完整识别（带图片键）的图在这里计一张完成。
pub(crate) fn recognize(
    ocr: &mut OcrTask<'_>,
    pixels: &RgbImage,
    key: [u8; 32],
    max_lines: usize,
) -> Recognition {
    let (width, height) = pixels.dimensions();
    if let Some(cached) = ocr.cached(&key) {
        let mut lines = plan::cached_lines(cached, width, height);
        let truncated = lines.len() > max_lines;
        lines.truncate(max_lines);
        return Recognition {
            state: Some(OcrState::Done),
            lines,
            cache: (!truncated).then_some(Cache { key, cached: true }),
            incomplete: false,
            truncated,
        };
    }
    if ocr.expired() {
        return Recognition {
            state: Some(OcrState::SkippedBudget),
            lines: Vec::new(),
            cache: None,
            incomplete: true,
            truncated: false,
        };
    }
    let Outcome {
        mut lines,
        truncated,
        complete,
    } = ocr.recognize(pixels);
    // 识别器自己按行数上限截断是确定的，结果照样可以缓存；按这一页剩下的行数截掉的不完整。
    let cut = lines.len() > max_lines;
    lines.truncate(max_lines);
    let keyed = complete && !cut;
    if keyed {
        ocr.completed_one();
    }
    Recognition {
        state: Some(OcrState::Done),
        lines,
        cache: keyed.then_some(Cache { key, cached: false }),
        incomplete: !complete,
        truncated: truncated || cut,
    }
}
