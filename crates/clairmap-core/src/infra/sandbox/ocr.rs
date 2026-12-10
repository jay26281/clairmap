//! OCR 缓存与扫描件时限在会话一侧的部分（ADR-0038 D86，切片 7）。
//!
//! - [`OcrCacheSet`]：派发前按文档读出的缓存（图片键 → OCR 行），会话答复 `ocr-plan` 时查它；
//! - [`Collector`]：会话按到达顺序看校验通过的块，凑出“一张完整识别的图与它的 OCR 行”（[`OcrCacheEntry`]），**边收边交**：
//!   一张图的子块收齐（下一块不是它的子块，或收到 `ir-refs` / `done`）就经 [`OcrStore`] 交给消费循环写库，不等任务结束
//!   （D86 第 4 点：扫描件中途超时或崩溃后，重试只做剩下的页）；
//! - [`OcrTee`]：包住落库接口，把每块先给收集器看、再原样交下去；收到完整识别的图时按页续期（D86 第 2 点）。
//!
//! 写缓存的是 `ocr = done`、带 `ocr_key`、没有 `ocr_cached` 的 `image` 块，与以它为父块、`origin = ocr` 的 `text_line`
//! 子块。缓存行的坐标是 `image` 块的像素尺寸（`width`、`height`）上的像素坐标：
//! - 图片块没有 `locator.bbox`（独立图片、整页渲染图）：行的 `bbox`（`px`）原样取整；
//! - 图片块有 `locator.bbox`（PDF 页面上的图片，单位 `pt`）：行的 `bbox`（`pt`）按图片块的位置与像素尺寸换回像素。
//!
//! 坐标在缓存里只是辅助：worker 命中时按自己的映射把它换回 IR 的坐标；换算有误差不影响文本。行里是资料的明文：这里的类型
//! 都不实现 `Debug`（或只报个数），释放时清零。

use std::collections::HashMap;
use std::fmt;
use std::sync::mpsc;

use clairmap_contracts::ir::{BBox, BBoxUnit, BlockKind, OcrState, QualityFlag, TextOrigin};
use clairmap_contracts::worker::{DoneStats, OCR_CACHE_MAX_LINES, OcrCacheLine, Reason};
use zeroize::Zeroize;

use super::session::OcrPlanner;
use super::validate::{AcceptedBlock, AcceptedExternalRef, AcceptedHead, IrSink, parse_sha256};
use clairmap_contracts::ir::ChildRef;

/// 一份文档的 OCR 缓存（D86 第 3 点）：图片键 → OCR 行。不实现 `Debug`（只报项数），释放时清零。
#[derive(Default)]
pub(crate) struct OcrCacheSet {
    entries: HashMap<[u8; 32], Vec<OcrCacheLine>>,
}

impl OcrCacheSet {
    /// 加一项（同一键后加的覆盖先加的）。
    pub(crate) fn insert(&mut self, key: [u8; 32], lines: Vec<OcrCacheLine>) {
        if let Some(mut old) = self.entries.insert(key, lines) {
            zeroize_lines(&mut old);
        }
    }

    /// 键 `key` 的行。
    pub(crate) fn get(&self, key: &[u8; 32]) -> Option<&[OcrCacheLine]> {
        self.entries.get(key).map(Vec::as_slice)
    }

    /// 项数。
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

impl fmt::Debug for OcrCacheSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OcrCacheSet")
            .field("entries", &self.entries.len())
            .finish()
    }
}

impl Drop for OcrCacheSet {
    fn drop(&mut self) {
        for lines in self.entries.values_mut() {
            zeroize_lines(lines);
        }
    }
}

pub(crate) fn zeroize_lines(lines: &mut [OcrCacheLine]) {
    for line in lines {
        line.text.zeroize();
    }
}

/// 要写进缓存的一项：哪份文档、哪张图、识别出的行。不实现 `Debug`，释放时清零。
pub(crate) struct OcrCacheEntry {
    pub(crate) document_id: String,
    pub(crate) attempt_id: String,
    pub(crate) key: [u8; 32],
    pub(crate) lines: Vec<OcrCacheLine>,
}

impl Drop for OcrCacheEntry {
    fn drop(&mut self) {
        zeroize_lines(&mut self.lines);
    }
}

/// 会话线程把收齐的缓存项交给消费循环的通道（发送端随派发走，接收端在消费循环里，D86 第 4 点）。
#[derive(Clone)]
pub(crate) struct OcrStore {
    pub(crate) document_id: String,
    pub(crate) attempt_id: String,
    pub(crate) sender: mpsc::Sender<OcrCacheEntry>,
}

impl OcrStore {
    /// 交一项；接收端已经不在（运行在收尾）时丢弃（缓存只是加速）。
    pub(crate) fn send(&self, key: [u8; 32], lines: Vec<OcrCacheLine>) {
        let _ = self.sender.send(OcrCacheEntry {
            document_id: self.document_id.clone(),
            attempt_id: self.attempt_id.clone(),
            key,
            lines,
        });
    }
}

impl fmt::Debug for OcrStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("OcrStore")
    }
}

/// 正在收集的一张图。
struct Pending {
    /// 图片块的到达序号。
    index: u32,
    key: [u8; 32],
    /// 坐标换算：（原点 x、原点 y、横向每单位像素数、纵向每单位像素数）；行的坐标是像素时为 `None`。
    map: Option<(f32, f32, f32, f32)>,
    lines: Vec<OcrCacheLine>,
}

/// 按到达顺序看块，凑出完整识别的图（会话一侧，边收边交）。
#[derive(Default)]
pub(crate) struct Collector {
    current: Option<Pending>,
}

/// 看一块的结果。
pub(crate) struct Observed {
    /// 收齐的上一张图（这一块不是它的子块）。
    pub(crate) closed: Option<([u8; 32], Vec<OcrCacheLine>)>,
    /// 这一块是完整识别的图（带 `ocr_key`、不是取自缓存）：按页续期的依据。
    pub(crate) completed: bool,
}

impl Collector {
    /// 看下一块。
    pub(crate) fn observe(&mut self, block: &AcceptedBlock) -> Observed {
        if let Some(pending) = self.current.as_mut()
            && block.parent == Some(pending.index)
        {
            if matches!(block.kind, BlockKind::TextLine)
                && block.origin == TextOrigin::Ocr
                && pending.lines.len() < OCR_CACHE_MAX_LINES
            {
                pending.lines.push(cache_line(
                    block.locator.bbox,
                    pending.map,
                    &block.text,
                    block.confidence,
                ));
            }
            // 同一张图下的其他子块（二维码）不进缓存。
            return Observed {
                closed: None,
                completed: false,
            };
        }
        let closed = self.close();
        let mut completed = false;
        if let BlockKind::Image {
            width,
            height,
            ocr: Some(OcrState::Done),
            ocr_key: Some(key),
            ocr_cached: false,
            ..
        } = &block.kind
            && let Some(key) = parse_sha256(key)
        {
            completed = true;
            // 坐标换算：`Some(None)` 是行本来就用像素；`None` 是有位置却没有像素尺寸，换算不了，这张图不进缓存。
            let map = match (block.locator.bbox, width, height) {
                (Some(bbox), Some(width), Some(height))
                    if bbox.width > 0.0 && bbox.height > 0.0 =>
                {
                    Some(Some((
                        bbox.x,
                        bbox.y,
                        *width as f32 / bbox.width,
                        *height as f32 / bbox.height,
                    )))
                }
                (Some(_), _, _) => None,
                (None, _, _) => Some(None),
            };
            if let Some(map) = map {
                self.current = Some(Pending {
                    index: block.index,
                    key,
                    map,
                    lines: Vec::new(),
                });
            }
        }
        Observed { closed, completed }
    }

    /// 结束当前这张图（子块已收齐），交出它。
    pub(crate) fn close(&mut self) -> Option<([u8; 32], Vec<OcrCacheLine>)> {
        self.current
            .take()
            .map(|mut pending| (pending.key, std::mem::take(&mut pending.lines)))
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        zeroize_lines(&mut self.lines);
    }
}

fn cache_line(
    bbox: Option<BBox>,
    map: Option<(f32, f32, f32, f32)>,
    text: &str,
    confidence: Option<f32>,
) -> OcrCacheLine {
    let px = |v: f32| {
        if v.is_finite() {
            v.round().clamp(0.0, u32::MAX as f32) as u32
        } else {
            0
        }
    };
    let (x, y, width, height) = match (bbox, map) {
        (Some(bbox), Some((ox, oy, sx, sy))) if bbox.unit == BBoxUnit::Pt => (
            px((bbox.x - ox) * sx),
            px((bbox.y - oy) * sy),
            px(bbox.width * sx),
            px(bbox.height * sy),
        ),
        (Some(bbox), None) => (px(bbox.x), px(bbox.y), px(bbox.width), px(bbox.height)),
        _ => (0, 0, 0, 0),
    };
    OcrCacheLine {
        text: text.to_string(),
        confidence: confidence.unwrap_or(0.0).clamp(0.0, 1.0),
        x,
        y,
        width,
        height,
    }
}

/// 包住落库接口：每块先给收集器看（收齐的图交给规划器写缓存，完整识别的图让规划器续期），再原样交给里面的接口。
pub(crate) struct OcrTee<'a, S: IrSink + ?Sized> {
    pub(crate) inner: &'a mut S,
    pub(crate) collector: &'a mut Collector,
    pub(crate) planner: &'a dyn OcrPlanner,
}

impl<S: IrSink + ?Sized> IrSink for OcrTee<'_, S> {
    fn head(&mut self, head: AcceptedHead) -> Result<(), Reason> {
        self.inner.head(head)
    }

    fn block(&mut self, block: AcceptedBlock) -> Result<(), Reason> {
        let observed = self.collector.observe(&block);
        if let Some((key, lines)) = observed.closed {
            self.planner.store(key, lines);
        }
        if observed.completed {
            self.planner.completed();
        }
        self.inner.block(block)
    }

    fn child_ref(&mut self, child: ChildRef) -> Result<(), Reason> {
        self.inner.child_ref(child)
    }

    fn external_ref(&mut self, reference: AcceptedExternalRef) -> Result<(), Reason> {
        self.inner.external_ref(reference)
    }

    fn done_stats(&mut self, stats: &DoneStats) -> Result<(), Reason> {
        self.inner.done_stats(stats)
    }

    fn finish(&mut self, quality: &[QualityFlag]) -> Result<(), Reason> {
        self.inner.finish(quality)
    }
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::ir::{BBox, BBoxUnit, BlockKind, Locator, OcrState, TextOrigin};

    use super::*;

    const KEY: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn image(index: u32, bbox: Option<BBox>, cached: bool) -> AcceptedBlock {
        AcceptedBlock {
            index,
            id: String::new(),
            parent: None,
            kind: BlockKind::Image {
                width: Some(200),
                height: Some(100),
                ocr: Some(OcrState::Done),
                ocr_profile: Some(clairmap_contracts::ocr::PROFILE.into()),
                child_sha256: None,
                ocr_key: Some(KEY.into()),
                ocr_cached: cached,
            },
            text: String::new(),
            locator: Locator {
                bbox,
                ..Locator::default()
            },
            hidden: None,
            origin: TextOrigin::Native,
            confidence: None,
        }
    }

    fn line(index: u32, parent: u32, bbox: BBox) -> AcceptedBlock {
        AcceptedBlock {
            index,
            id: String::new(),
            parent: Some(parent),
            kind: BlockKind::TextLine,
            text: format!("TEST LINE {index}"),
            locator: Locator {
                bbox: Some(bbox),
                ..Locator::default()
            },
            hidden: None,
            origin: TextOrigin::Ocr,
            confidence: Some(0.9),
        }
    }

    fn bbox(x: f32, y: f32, width: f32, height: f32, unit: BBoxUnit) -> BBox {
        BBox {
            x,
            y,
            width,
            height,
            unit,
        }
    }

    // REQ: PRS-009（页面上的图片：行的 pt 坐标按图片的位置与像素尺寸换回像素；下一张图开始时交出上一张）
    #[test]
    fn prs_009_collector_maps_page_points_back_to_pixels_and_closes_on_the_next_image() {
        let mut collector = Collector::default();
        // 图片在页面上 100 × 50 pt，像素 200 × 100：每 pt 2 像素。
        let first = collector.observe(&image(
            0,
            Some(bbox(10.0, 20.0, 100.0, 50.0, BBoxUnit::Pt)),
            false,
        ));
        assert!(first.completed && first.closed.is_none());
        collector.observe(&line(1, 0, bbox(15.0, 25.0, 50.0, 10.0, BBoxUnit::Pt)));
        collector.observe(&line(2, 0, bbox(15.0, 40.0, 30.0, 5.0, BBoxUnit::Pt)));
        let next = collector.observe(&image(3, None, false));
        let (_, lines) = next.closed.expect("上一张交出");
        assert_eq!(lines.len(), 2);
        assert_eq!(
            (lines[0].x, lines[0].y, lines[0].width, lines[0].height),
            (10, 10, 100, 20)
        );
        assert_eq!(lines[1].text, "TEST LINE 2");
        collector.observe(&line(4, 3, bbox(1.0, 2.0, 3.0, 4.0, BBoxUnit::Px)));
        let (_, last) = collector.close().expect("最后一张");
        assert_eq!((last[0].x, last[0].y), (1, 2));
        assert!(collector.close().is_none());
    }

    // REQ: PRS-009（取自缓存的与没有键的图不重写、不续期）
    #[test]
    fn prs_009_collector_skips_cached_and_unkeyed_images() {
        let mut collector = Collector::default();
        let cached = collector.observe(&image(0, None, true));
        assert!(!cached.completed);
        collector.observe(&line(1, 0, bbox(0.0, 0.0, 1.0, 1.0, BBoxUnit::Px)));
        let mut unkeyed = image(2, None, false);
        if let BlockKind::Image { ocr_key, .. } = &mut unkeyed.kind {
            *ocr_key = None;
        }
        let observed = collector.observe(&unkeyed);
        assert!(!observed.completed && observed.closed.is_none());
        collector.observe(&line(3, 2, bbox(0.0, 0.0, 1.0, 1.0, BBoxUnit::Px)));
        assert!(collector.close().is_none());
    }
}
