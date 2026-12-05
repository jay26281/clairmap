//! 本地 OCR（ADR-0037 D72–D76）：PP-OCRv6 small 的检测与识别模型加方向分类 v2.0，用纯 Rust 的 rten 推理。
//!
//! # 沙箱里的运行方式（D74）
//!
//! - **预加载**（锁死之前，[`preload`]）：从工作目录（`runtime` 子目录）的 [`MODEL_DIR`] 读三份模型，核对 SHA-256
//!   （[`MODELS`] 的常量），建推理图；字典取自识别模型的 ONNX 元数据 `character`。加载时**关掉图优化**：rten 的图优化
//!   （常量折叠）会取它的全局线程池，全局线程池按物理核数建线程并读 `/proc/cpuinfo`、调 `sched_getaffinity`，
//!   既违反“锁死前不建线程”，锁死后也会被 seccomp 拒绝（ADR-0037 实现回写）。模型缺失或哈希不符时不让种类启动失败，
//!   只是记为不可用：图片照常解析，`image` 块的 `ocr = skipped_unavailable`（`doctor` 另报模型问题）。
//! - **线程池**（锁死之后、第一个任务里，[`Engine::pool`]）：按 `task.ocr.threads` 建一个显式的 rayon 池，每次推理都经
//!   `RunOptions::with_thread_pool` 交给 rten；从不碰 rten 的全局池（`rten::thread_pool()`）。池建不起来时 rten 在本线程
//!   上直接算（慢，但结果相同）。
//! - 不调用 `available_parallelism`、`num_cpus`；模型里的 Resize 全是最近邻（双线性那一支才会调前者）。
//!
//! # 流程（D76 第 1、2 点）
//!
//! 1. 检测：竖长的图（长截图）切成高宽比不超过 2:1 的块（块间重叠），每块缩放到短边不小于 736、长边不超过
//!    1600（横幅不切、长边至多 4096），宽高取 32 的倍数；BGR、`(x/255 − 0.5)/0.5`；概率图经 [`geom::text_boxes`] 得到旋转矩形，映射回原图；
//! 2. 每个框按旋转矩形裁出来（双线性采样，边界复制），竖长的（高 ≥ 1.5 倍宽）先逆时针转 90°；
//! 3. 方向分类：判为 180° 且置信度 > 0.9 的转正；
//! 4. 识别：高 48、宽按比例（至少 320、至多 3200，右侧补零），每批至多 6 行；CTC 贪心解码，平均字符概率为行置信度，
//!    低于 0.5 的行丢弃；
//! 5. 按阅读顺序（[`geom::reading_order`]）排好，每张图至多 [`MAX_LINES`] 行。
//!
//! 模型输出是不可信文件间接决定的数据：所有形状先核对再索引，越界即视为这张图识别失败，不 panic。

pub(crate) mod geom;
mod rec;

use std::sync::{Arc, OnceLock};

use image::RgbImage;
use rten::{Model, ModelOptions, RunOptions, ThreadPool};
use rten_tensor::Tensor;
use rten_tensor::prelude::*;
use sha2::{Digest, Sha256};

use self::geom::{Point, Quad};

/// 模型清单、子目录与配置标识（D73 第 2、4 点）：与 `doctor`、xtask 共用 `clairmap_contracts::ocr` 里的一张表。
pub(crate) use clairmap_contracts::ocr::{MAX_MODEL_BYTES, MODEL_DIR, MODELS, ModelFile, PROFILE};

/// 每张图（每帧 / 每页）至多识别的行数（D75 第 1 点）。
pub(crate) const MAX_LINES: usize = 2000;

/// 识别结果里置信度低于此值的行丢弃（RapidOCR `text_score`）。
const MIN_LINE_SCORE: f32 = 0.5;

/// 检测输入：短边至少（PaddleOCR v4 起的 `limit_side_len`，`limit_type = min`）。
const DET_MIN_SIDE: f32 = 736.0;
/// 检测输入：长边至多。
const DET_MAX_SIDE: f32 = 1600.0;
/// 检测输入：横幅（宽超过高的 [`TILE_RATIO`] 倍，不切块）的长边至多。横着切会把文字行切断，所以横幅整张检测、
/// 放宽长边的上限。
const DET_WIDE_MAX_SIDE: f32 = 4096.0;
/// 切块：每块长短边之比至多 2。
const TILE_RATIO: u32 = 2;
/// 切块的重叠（占短边的比例）。
const TILE_OVERLAP: f32 = 0.15;

/// 检测输入的归一化：`(x / 255 - 0.5) / 0.5`（RapidOCR 3.10 对 PP-OCRv6 检测模型的 `mean`/`std`，三个通道相同）。
const DET_MEAN: f32 = 0.5;
const DET_STD: f32 = 0.5;

/// 预加载的结果：可用，或不可用（模型缺失、哈希不符、加载失败）。
pub(crate) enum Availability {
    Ready(Box<Engine>),
    Unavailable,
}

static ENGINE: OnceLock<Availability> = OnceLock::new();

/// 预加载（规范第 4.6 节第 2 步）：在锁死之前读模型、核对哈希、建推理图。不建线程（见模块文档）。总是成功：
/// 模型的问题只让 OCR 不可用。
pub(crate) fn preload() {
    let _ = ENGINE.get_or_init(|| match Engine::load(std::path::Path::new(MODEL_DIR)) {
        Some(engine) => Availability::Ready(Box::new(engine)),
        None => Availability::Unavailable,
    });
}

/// 预加载过的引擎；没有预加载或不可用时为 `None`。
pub(crate) fn engine() -> Option<&'static Engine> {
    match ENGINE.get() {
        Some(Availability::Ready(engine)) => Some(engine),
        _ => None,
    }
}

/// 三份模型、识别字典与（锁死后才建的）线程池。
pub(crate) struct Engine {
    det: Model,
    cls: Model,
    rec: Model,
    /// 识别字典：下标 0 是 CTC 空白，字典第 i 个字是类别 i；最后一类之外的类别按空格处理（RapidOCR 的 `use_space_char`）。
    dict: Vec<String>,
    pool: OnceLock<Arc<ThreadPool>>,
}

/// 一行识别结果（原图坐标）。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Line {
    pub(crate) quad: Quad,
    pub(crate) text: String,
    pub(crate) confidence: f32,
}

/// 一张图的识别结果。
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Recognized {
    pub(crate) lines: Vec<Line>,
    /// 行数超过 [`MAX_LINES`]，多出的没有识别。
    pub(crate) truncated: bool,
    /// 到了时间预算，识别中途停下（已识别的行照常返回）。
    pub(crate) out_of_time: bool,
    /// 推理出错（形状不对等）：这张图的结果不完整。
    pub(crate) failed: bool,
}

/// 读一份模型并核对哈希。读不到、太大、哈希不符：`None`。
fn read_model(dir: &std::path::Path, model: &ModelFile) -> Option<Vec<u8>> {
    let path = dir.join(model.file);
    let len = std::fs::metadata(&path).ok()?.len();
    if len > MAX_MODEL_BYTES {
        return None;
    }
    let bytes = std::fs::read(&path).ok()?;
    let digest = Sha256::digest(&bytes);
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    (hex == model.sha256).then_some(bytes)
}

fn load_model(bytes: Vec<u8>) -> Option<Model> {
    // 关掉图优化：见模块文档（常量折叠会取 rten 的全局线程池）。
    ModelOptions::with_all_ops()
        .enable_optimization(false)
        .load(bytes)
        .ok()
}

impl Engine {
    /// 从目录加载三份模型。任何一份有问题：`None`。
    pub(crate) fn load(dir: &std::path::Path) -> Option<Engine> {
        let [det, cls, rec] = MODELS;
        let det = load_model(read_model(dir, &det)?)?;
        let cls = load_model(read_model(dir, &cls)?)?;
        let rec = load_model(read_model(dir, &rec)?)?;
        let dict = rec
            .metadata()
            .get("character")?
            .split('\n')
            .map(str::to_owned)
            .collect::<Vec<_>>();
        if dict.is_empty() {
            return None;
        }
        Some(Engine {
            det,
            cls,
            rec,
            dict,
            pool: OnceLock::new(),
        })
    }

    /// 本进程的推理线程池：第一次调用时按 `threads` 建（锁死之后）；以后的调用沿用。
    fn pool(&self, threads: u32) -> Arc<ThreadPool> {
        Arc::clone(
            self.pool.get_or_init(|| {
                Arc::new(ThreadPool::with_num_threads(threads.clamp(1, 16) as usize))
            }),
        )
    }

    fn run(&self, model: &Model, input: Tensor<f32>, threads: u32) -> Option<Tensor<f32>> {
        let options = RunOptions::default().with_thread_pool(Some(self.pool(threads)));
        let output = model.run_one(input.view().into(), Some(options)).ok()?;
        output.try_into().ok()
    }

    /// 识别一张 RGB 图（D76 第 1、2 点）。`expired` 在每次推理前调用，返回真即停止（时间预算，D75 第 3 点）。
    pub(crate) fn recognize(
        &self,
        image: &RgbImage,
        threads: u32,
        expired: &mut dyn FnMut() -> bool,
    ) -> Recognized {
        let mut result = Recognized::default();
        let (width, height) = image.dimensions();
        if width == 0 || height == 0 {
            return result;
        }
        // 1. 检测（按块）
        let mut quads: Vec<(Quad, f32)> = Vec::new();
        for tile in tiles(width, height) {
            if expired() {
                result.out_of_time = true;
                return result;
            }
            match self.detect(image, tile, threads) {
                Some(found) => quads.extend(found),
                None => result.failed = true,
            }
        }
        geom::reading_order(&mut quads);
        if quads.len() > MAX_LINES {
            quads.truncate(MAX_LINES);
            result.truncated = true;
        }
        // 2–4. 裁剪、方向分类、识别（按宽高比排序后分批，同批的行宽相近、补零少；结果按阅读顺序放回）
        let mut crops: Vec<(Quad, RgbImage)> = quads
            .into_iter()
            .filter_map(|(quad, _)| rec::crop(image, &quad).map(|crop| (quad, crop)))
            .collect();
        let mut order: Vec<usize> = (0..crops.len()).collect();
        order.sort_by(|&a, &b| rec::aspect(&crops[a].1).total_cmp(&rec::aspect(&crops[b].1)));
        let mut texts: Vec<Option<(String, f32)>> = vec![None; crops.len()];
        for chunk in order.chunks(rec::BATCH) {
            if expired() {
                result.out_of_time = true;
                break;
            }
            let mut batch: Vec<RgbImage> = chunk
                .iter()
                .map(|&i| std::mem::take(&mut crops[i].1))
                .collect();
            if !self.orient(&mut batch, threads) {
                result.failed = true;
            }
            match self.read(&batch, threads) {
                Some(found) => {
                    for (&i, text) in chunk.iter().zip(found) {
                        texts[i] = Some(text);
                    }
                }
                None => result.failed = true,
            }
        }
        for ((quad, _), text) in crops.into_iter().zip(texts) {
            if let Some((text, confidence)) = text
                && confidence >= MIN_LINE_SCORE
                && !text.trim().is_empty()
            {
                result.lines.push(Line {
                    quad,
                    text,
                    confidence,
                });
            }
        }
        result
    }

    /// 检测一块：返回原图坐标下的四边形（只留中心落在这块“自己的”范围里的，去掉重叠区的重复）。
    fn detect(&self, image: &RgbImage, tile: Tile, threads: u32) -> Option<Vec<(Quad, f32)>> {
        let (input, sx, sy) = det_input(image, tile);
        let shape = input.shape().to_vec();
        let output = self.run(&self.det, input, threads)?;
        let out_shape = output.shape();
        // 输出 [1, 1, H, W]，与输入同尺寸
        if out_shape.len() != 4 || out_shape[2] != shape[2] || out_shape[3] != shape[3] {
            return None;
        }
        let (h, w) = (out_shape[2], out_shape[3]);
        let data = output.to_vec();
        let boxes = geom::text_boxes(&data[..w * h], w, h);
        let mut out = Vec::new();
        for (quad, score) in boxes {
            let mapped = quad
                .map(sx, sy, tile.x as f32, tile.y as f32)
                .clamp(image.width() as f32, image.height() as f32);
            let c = mapped.center();
            if tile.owns(c) {
                out.push((mapped, score));
            }
        }
        Some(out)
    }

    /// 方向分类：判为 180° 且置信度 > 0.9 的行转正。分类失败返回假（行保持原样）。
    fn orient(&self, batch: &mut [RgbImage], threads: u32) -> bool {
        let input = rec::cls_input(batch.iter());
        let Some(output) = self.run(&self.cls, input, threads) else {
            return false;
        };
        let shape = output.shape();
        if shape.len() != 2 || shape[0] != batch.len() || shape[1] != 2 {
            return false;
        }
        let data = output.to_vec();
        for (i, crop) in batch.iter_mut().enumerate() {
            let (up, flipped) = (data[i * 2], data[i * 2 + 1]);
            if flipped > up && flipped > rec::CLS_THRESHOLD {
                image::imageops::rotate180_in_place(crop);
            }
        }
        true
    }

    /// 识别一批行，返回每行的文字与置信度。
    fn read(&self, batch: &[RgbImage], threads: u32) -> Option<Vec<(String, f32)>> {
        let input = rec::rec_input(batch.iter());
        let output = self.run(&self.rec, input, threads)?;
        let shape = output.shape();
        if shape.len() != 3 || shape[0] != batch.len() {
            return None;
        }
        let (steps, classes) = (shape[1], shape[2]);
        let data = output.to_vec();
        Some(
            (0..batch.len())
                .map(|i| {
                    let start = i * steps * classes;
                    rec::ctc_decode(
                        &data[start..start + steps * classes],
                        steps,
                        classes,
                        &self.dict,
                    )
                })
                .collect(),
        )
    }
}

/// 检测的一块（原图坐标）与它“自己的”纵向范围（重叠区各分一半）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Tile {
    pub(crate) x: u32,
    pub(crate) y: u32,
    pub(crate) w: u32,
    pub(crate) h: u32,
    /// 自己范围的起止（纵坐标）。
    own_from: u32,
    own_to: u32,
}

impl Tile {
    fn owns(&self, c: Point) -> bool {
        c.y >= self.own_from as f32 && c.y < self.own_to as f32
    }
}

/// 把竖长的图（长截图）沿高切成高宽比不超过 [`TILE_RATIO`] 的块，相邻块重叠宽的 [`TILE_OVERLAP`]。横幅不切
/// （横着切会切断文字行），整张一块。
pub(crate) fn tiles(width: u32, height: u32) -> Vec<Tile> {
    let short = width.max(1);
    let span = short.saturating_mul(TILE_RATIO).max(1);
    if height <= span {
        return vec![Tile {
            x: 0,
            y: 0,
            w: width,
            h: height,
            own_from: 0,
            own_to: height,
        }];
    }
    let overlap = ((short as f32 * TILE_OVERLAP) as u32).min(span / 2);
    let step = span - overlap;
    let mut out: Vec<Tile> = Vec::new();
    let mut start = 0u32;
    loop {
        let end = (start + span).min(height);
        let start_here = if end == height {
            height.saturating_sub(span)
        } else {
            start
        };
        let own_from = if out.is_empty() {
            0
        } else {
            start_here + overlap / 2
        };
        let own_to = if end == height {
            height
        } else {
            end - overlap / 2
        };
        out.push(Tile {
            x: 0,
            y: start_here,
            w: width,
            h: end - start_here,
            own_from,
            own_to,
        });
        if end == height {
            break;
        }
        start += step;
    }
    // 最后一块向前对齐到 `height - span` 时，它的起点可能早于前一块自己的终点：按前一块的终点接上。
    for i in 1..out.len() {
        out[i].own_from = out[i - 1].own_to;
    }
    out
}

/// 检测的输入张量与缩放比（模型坐标 → 块坐标）。
fn det_input(image: &RgbImage, tile: Tile) -> (Tensor<f32>, f32, f32) {
    let (w, h) = (tile.w.max(1) as f32, tile.h.max(1) as f32);
    let mut scale = 1.0f32;
    if w.min(h) < DET_MIN_SIDE {
        scale = DET_MIN_SIDE / w.min(h);
    }
    let max_side = if w > h * TILE_RATIO as f32 {
        DET_WIDE_MAX_SIDE
    } else {
        DET_MAX_SIDE
    };
    if w.max(h) * scale > max_side {
        scale = max_side / w.max(h);
    }
    let round32 = |v: f32| (((v / 32.0).round() as u32).max(1) * 32) as usize;
    let (nw, nh) = (round32(w * scale), round32(h * scale));
    let crop = image::imageops::crop_imm(image, tile.x, tile.y, tile.w, tile.h).to_image();
    let resized = image::imageops::resize(
        &crop,
        nw as u32,
        nh as u32,
        image::imageops::FilterType::Triangle,
    );
    let mut data = vec![0f32; 3 * nw * nh];
    for (x, y, pixel) in resized.enumerate_pixels() {
        let bgr = [pixel[2], pixel[1], pixel[0]];
        for c in 0..3 {
            data[c * nw * nh + y as usize * nw + x as usize] =
                (f32::from(bgr[c]) / 255.0 - DET_MEAN) / DET_STD;
        }
    }
    (
        Tensor::from_data(&[1, 3, nh, nw], data),
        w / nw as f32,
        h / nh as f32,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // REQ: PRS-009
    #[test]
    fn prs_009_tiles_cover_long_screenshots_with_overlap_and_disjoint_ownership() {
        let tiles = tiles(1080, 10_000);
        assert!(tiles.len() >= 5, "{tiles:?}");
        assert_eq!(tiles[0].own_from, 0);
        assert_eq!(tiles.last().map(|t| t.own_to), Some(10_000));
        for pair in tiles.windows(2) {
            assert_eq!(pair[0].own_to, pair[1].own_from, "{pair:?}");
            assert!(pair[1].y < pair[0].y + pair[0].h, "相邻块要重叠：{pair:?}");
        }
        for tile in &tiles {
            assert!(tile.h <= 2 * 1080 && tile.w == 1080, "{tile:?}");
        }
        // 方图只有一块
        assert_eq!(tiles_len(800, 600), 1);
        // 横幅不切
        assert_eq!(tiles_len(5000, 400), 1);
    }

    fn tiles_len(w: u32, h: u32) -> usize {
        tiles(w, h).len()
    }

    // REQ: PRS-009
    #[test]
    fn prs_009_det_input_respects_side_limits() {
        let image = RgbImage::new(300, 100);
        let tile = tiles(300, 100)[0];
        let (tensor, sx, sy) = det_input(&image, tile);
        let shape = tensor.shape();
        assert_eq!(shape[0..2], [1, 3]);
        assert!(shape[2] % 32 == 0 && shape[3] % 32 == 0);
        // 短边放大到 736 附近；横幅不切块，长边至多 4096
        assert!(shape[2] >= 704 && shape[3] <= 4096, "{shape:?}");
        let (tall, _, _) = det_input(&RgbImage::new(100, 180), tiles(100, 180)[0]);
        assert!(
            tall.shape()[2] <= 1600 && tall.shape()[3] >= 704,
            "{:?}",
            tall.shape()
        );
        assert!(sx > 0.0 && sy > 0.0);
    }

    // REQ: PRS-009
    #[test]
    fn prs_009_model_table_matches_profile() {
        assert_eq!(PROFILE, "ppocrv6s-1");
        for model in MODELS {
            assert_eq!(model.sha256.len(), 64);
            assert!(model.file.ends_with(".onnx"));
        }
    }

    /// 用真模型识别仓库里的小样本（英文与数字，DejaVu Sans 渲染）。模型目录由环境变量 `CLAIRMAP_OCR_MODELS` 给出
    /// （`cargo xtask ci` 与 CI 设置；本地没有模型时这条测试跳过）。
    // REQ: PRS-009
    #[test]
    fn prs_009_recognizes_fixture_lines_with_real_models() {
        let Some(dir) = std::env::var_os("CLAIRMAP_OCR_MODELS") else {
            eprintln!("跳过：没有设置 CLAIRMAP_OCR_MODELS");
            return;
        };
        let engine = Engine::load(std::path::Path::new(&dir)).expect("模型应能加载、哈希应一致");
        let expected = [
            "TEST SAMPLE - FICTIONAL DATA",
            "jdbc:mysql://192.0.2.15:3306/core",
            "user=app password=Tz7w2Lc2026",
        ];
        // 整张倒置的图：每行经方向分类转正后识别，行序按图上的位置（原来的最后一行在最上面）
        for (fixture, reversed) in [
            (
                &include_bytes!("../../../../tests/data/image/ocr-lines.png")[..],
                false,
            ),
            (
                &include_bytes!("../../../../tests/data/image/ocr-upside-down.png")[..],
                true,
            ),
        ] {
            let image = image::load_from_memory(fixture).expect("fixture").to_rgb8();
            let result = engine.recognize(&image, 2, &mut || false);
            assert!(!result.failed && !result.out_of_time && !result.truncated);
            let texts: Vec<String> = result
                .lines
                .iter()
                .map(|l| l.text.replace(' ', ""))
                .collect();
            assert_eq!(texts.len(), 3, "{texts:?}");
            let mut want: Vec<&str> = expected.to_vec();
            if reversed {
                want.reverse();
            }
            for (got, want) in texts.iter().zip(want) {
                assert_eq!(got, &want.replace(' ', ""));
            }
            for line in &result.lines {
                assert!(line.confidence > 0.8 && line.confidence <= 1.0);
                let (x0, y0, x1, y1) = line.quad.bounds();
                assert!(x0 >= 0.0 && y0 >= 0.0 && x1 <= 640.0 && y1 <= 150.0);
            }
        }
        // 到了预算：不识别
        let image =
            image::load_from_memory(include_bytes!("../../../../tests/data/image/ocr-lines.png"))
                .expect("fixture")
                .to_rgb8();
        let result = engine.recognize(&image, 1, &mut || true);
        assert!(result.out_of_time && result.lines.is_empty());
    }

    // REQ: PRS-009
    #[test]
    fn prs_009_missing_models_make_ocr_unavailable_not_fatal() {
        let temp = std::env::temp_dir().join("clairmap-ocr-missing-models-test");
        assert!(Engine::load(&temp).is_none());
    }
}
