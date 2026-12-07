//! OCR 缓存与时限的协商（ADR-0038 D86，切片 7）：`image` 种类与 `pdf` 种类共用。
//!
//! 1. 预扫一遍，给每张要识别的图算图片键（[`key`]：宽、高与 RGB 字节的 SHA-256），按键去重记下像素数（[`Planner`]）；
//! 2. 发 `ocr-plan`（每个任务至多一次）；核心答复命中的缓存行与续期规则（[`CacheHits::from_reply`]、[`Extension`]）：
//!    每完整识别一张图，预算后推 `per_item_ms`，总预算不超过 `max_budget_ms`；识别完的图马上发出，核心收到才续期；
//! 3. 正式处理时，命中的图不再识别：缓存行换成识别结果（[`cached_lines`]），`image` 块带 `ocr_cached = true`；
//!    未命中、完整识别完的图在 `image` 块上带 `ocr_key`，核心收到就写进缓存（不等任务结束）。
//!
//! 缓存行的坐标是 `image` 块的像素尺寸（`width`、`height`）上的像素坐标：独立图片与 PDF 页面上的图片是解码出的原图，
//! PDF 的扫描页是渲染出的页面图（它的图片键另计入渲染器标识，[`key_with_prefix`]）。

use std::collections::HashMap;

use clairmap_contracts::worker::{
    OCR_CACHE_MAX_LINES, OCR_PLAN_MAX_ITEMS, OcrCacheLine, OcrCacheReply, OcrPlan, OcrPlanItem,
};
use image::RgbImage;
use sha2::{Digest, Sha256};

use crate::frame::ConnError;

use super::ocr::Line;
use super::ocr::geom::{Point, Quad};

/// 能发 `ocr-plan`、收 `ocr-cache` 的一端（每个任务至多一次）。
pub(crate) trait PlanSink {
    fn ocr_plan(&mut self, plan: &OcrPlan) -> Result<OcrCacheReply, ConnError>;
}

/// 图片键：`SHA-256(宽 u32 LE ‖ 高 u32 LE ‖ RGB 字节)`。取解码后、缩小之前的像素（缩小是确定的，由它决定）。
pub(crate) fn key(pixels: &RgbImage) -> [u8; 32] {
    key_with_prefix(&[], pixels)
}

/// 渲染出的图的图片键（D86 第 3 点）：`SHA-256(标识长度 u32 LE ‖ 标识 ‖ 宽 ‖ 高 ‖ RGB 字节)`，标识是渲染器名称、
/// 版本与渲染分辨率。标识为空时与 [`key`] 相同。
pub(crate) fn key_with_prefix(prefix: &[u8], pixels: &RgbImage) -> [u8; 32] {
    let (width, height) = pixels.dimensions();
    let mut hasher = Sha256::new();
    if !prefix.is_empty() {
        hasher.update(
            u32::try_from(prefix.len())
                .unwrap_or(u32::MAX)
                .to_le_bytes(),
        );
        hasher.update(prefix);
    }
    hasher.update(width.to_le_bytes());
    hasher.update(height.to_le_bytes());
    hasher.update(pixels.as_raw());
    hasher.finalize().into()
}

/// 小写十六进制（`image.ocr_key` 的写法）。
pub(crate) fn hex(key: &[u8; 32]) -> String {
    key.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// 预扫时收集的清单：按键去重，至多 [`OCR_PLAN_MAX_ITEMS`] 项（多出的按未命中处理，照常识别）。
#[derive(Debug, Default)]
pub(crate) struct Planner {
    items: Vec<([u8; 32], u64)>,
    seen: HashMap<[u8; 32], ()>,
}

impl Planner {
    /// 记一张图。清单已满时返回 `false`（调用方可以停止预扫）。
    pub(crate) fn add(&mut self, key: [u8; 32], pixels: u64) -> bool {
        if self.items.len() >= OCR_PLAN_MAX_ITEMS {
            return false;
        }
        if self.seen.insert(key, ()).is_none() {
            self.items.push((key, pixels.max(1)));
        }
        self.items.len() < OCR_PLAN_MAX_ITEMS
    }

    /// 要发的 `ocr-plan`；一张图都没有时 `None`（不发）。
    pub(crate) fn plan(&self) -> Option<OcrPlan> {
        if self.items.is_empty() {
            return None;
        }
        Some(OcrPlan {
            items: self
                .items
                .iter()
                .map(|(key, pixels)| OcrPlanItem {
                    key: hex(key),
                    pixels: *pixels,
                })
                .collect(),
        })
    }

    fn key_at(&self, item: u32) -> Option<[u8; 32]> {
        self.items.get(item as usize).map(|(key, _)| *key)
    }
}

/// 核心答复的续期规则（D86 第 2 点：按完成的图兑现）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Extension {
    /// 每完整识别一张图，预算后推的毫秒数。
    pub(crate) per_item_ms: u64,
    /// 总预算的上限（从收到任务起算）。
    pub(crate) max_budget_ms: u64,
}

impl Extension {
    /// 完整识别了 `completed` 张图之后的预算：`min(base + completed × per_item, max)`。
    pub(crate) fn budget_ms(self, base_ms: u64, completed: u64) -> u64 {
        base_ms
            .saturating_add(completed.saturating_mul(self.per_item_ms))
            .min(self.max_budget_ms)
    }
}

/// 核心答复的命中项（按图片键）。
#[derive(Default)]
pub(crate) struct CacheHits {
    hits: HashMap<[u8; 32], Vec<OcrCacheLine>>,
}

impl CacheHits {
    /// 从答复取命中项：下标越界、重复、行数超上限的项忽略（按未命中处理）。返回命中项与续期规则。
    pub(crate) fn from_reply(planner: &Planner, reply: OcrCacheReply) -> (Self, Extension) {
        let mut hits = HashMap::new();
        for hit in reply.hits {
            if hit.lines.len() > OCR_CACHE_MAX_LINES {
                continue;
            }
            if let Some(key) = planner.key_at(hit.item) {
                hits.entry(key).or_insert(hit.lines);
            }
        }
        let extension = Extension {
            per_item_ms: reply.per_item_ms,
            max_budget_ms: reply.max_budget_ms,
        };
        (Self { hits }, extension)
    }

    /// 这张图命中时的缓存行（同一张图在文档里出现多次时每次都可以取）。
    pub(crate) fn get(&self, key: &[u8; 32]) -> Option<&[OcrCacheLine]> {
        self.hits.get(key).map(Vec::as_slice)
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.hits.len()
    }
}

/// 缓存行换成识别结果：矩形四角，坐标夹到图内。
pub(crate) fn cached_lines(lines: &[OcrCacheLine], width: u32, height: u32) -> Vec<Line> {
    let (w, h) = (width as f32, height as f32);
    lines
        .iter()
        .map(|line| {
            let x0 = line.x as f32;
            let y0 = line.y as f32;
            let x1 = x0 + line.width as f32;
            let y1 = y0 + line.height as f32;
            Line {
                quad: Quad([
                    Point { x: x0, y: y0 },
                    Point { x: x1, y: y0 },
                    Point { x: x1, y: y1 },
                    Point { x: x0, y: y1 },
                ])
                .clamp(w, h),
                text: line.text.clone(),
                confidence: if line.confidence.is_finite() {
                    line.confidence.clamp(0.0, 1.0)
                } else {
                    0.0
                },
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::worker::OcrCacheHit;

    use super::*;

    fn line(text: &str) -> OcrCacheLine {
        OcrCacheLine {
            text: text.to_string(),
            confidence: 0.9,
            x: 10,
            y: 20,
            width: 500,
            height: 30,
        }
    }

    // REQ: PRS-009（图片键含宽高：同样的字节换个宽高是另一张图；清单按键去重）
    #[test]
    fn prs_009_key_covers_dimensions_and_planner_dedupes() {
        let a = RgbImage::from_raw(2, 3, vec![7; 18]).expect("图");
        let b = RgbImage::from_raw(3, 2, vec![7; 18]).expect("图");
        assert_ne!(key(&a), key(&b));
        assert_eq!(key(&a), key(&a.clone()));
        assert_eq!(hex(&key(&a)).len(), 64);
        let mut planner = Planner::default();
        assert!(planner.plan().is_none());
        planner.add(key(&a), 6);
        planner.add(key(&a), 6);
        planner.add(key(&b), 6);
        let plan = planner.plan().expect("清单");
        assert_eq!(plan.items.len(), 2);
        assert_eq!(plan.items[0].key, hex(&key(&a)));
    }

    // REQ: PRS-009（答复里越界、重复、超行数的命中项按未命中处理；缓存行的坐标夹到图内）
    #[test]
    fn prs_009_reply_hits_are_checked_and_lines_are_clamped() {
        let mut planner = Planner::default();
        planner.add([1; 32], 100);
        planner.add([2; 32], 100);
        let reply = OcrCacheReply {
            per_item_ms: 30_000,
            max_budget_ms: 61_000,
            hits: vec![
                OcrCacheHit {
                    item: 1,
                    lines: vec![line("甲")],
                },
                OcrCacheHit {
                    item: 1,
                    lines: vec![line("乙")],
                },
                OcrCacheHit {
                    item: 9,
                    lines: vec![line("丙")],
                },
                OcrCacheHit {
                    item: 0,
                    lines: vec![line("丁"); OCR_CACHE_MAX_LINES + 1],
                },
            ],
        };
        let (hits, extension) = CacheHits::from_reply(&planner, reply);
        assert_eq!(extension.budget_ms(1_000, 0), 1_000);
        assert_eq!(extension.budget_ms(1_000, 1), 31_000);
        assert_eq!(extension.budget_ms(1_000, 5), 61_000, "不超过上限");
        assert_eq!(extension.budget_ms(1_000, u64::MAX), 61_000);
        assert_eq!(hits.len(), 1);
        assert!(hits.get(&[1; 32]).is_none());
        let cached = hits.get(&[2; 32]).expect("命中");
        assert_eq!(cached[0].text, "甲");
        let lines = cached_lines(cached, 100, 40);
        let (x0, y0, x1, y1) = lines[0].quad.bounds();
        assert_eq!((x0, y0, x1, y1), (10.0, 20.0, 100.0, 40.0));
        assert_eq!(lines[0].text, "甲");
    }
}
