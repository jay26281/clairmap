//! 文字行的裁剪、方向分类与识别的输入张量，以及 CTC 解码（D76 第 2 点）。参数与 RapidOCR 3.10 一致：
//! 分类输入 `3 × 48 × 192`，识别输入高 48、宽至少 320，归一化 `(x/255 − 0.5)/0.5`，BGR 通道顺序，右侧补零。

use image::imageops::FilterType;
use image::{Rgb, RgbImage};
use rten_tensor::Tensor;

use super::geom::{Point, Quad};

/// 方向分类与识别每批的行数（RapidOCR `cls_batch_num`、`rec_batch_num`）。
pub(crate) const BATCH: usize = 6;
/// 方向分类：判为 180° 且置信度高于此值才转正（RapidOCR `cls_thresh`）。
pub(crate) const CLS_THRESHOLD: f32 = 0.9;

/// 输入高度（分类与识别相同）。
const LINE_HEIGHT: usize = 48;
/// 分类输入的宽度。
const CLS_WIDTH: usize = 192;
/// 识别输入的最小宽度（`rec_img_shape` 的 320）。
const REC_MIN_WIDTH: usize = 320;
/// 识别输入的最大宽度：极长的行（宽高比 > 66）按比例压窄，免得一批的张量过大。
const REC_MAX_WIDTH: usize = 3200;
/// 裁剪图的长边上限：再长就按比例缩着采样（识别时反正要缩到高 48）。
const CROP_MAX_SIDE: f32 = 4096.0;
/// 竖长的行（高 ≥ 1.5 倍宽）先逆时针转 90°（RapidOCR `get_rotate_crop_image`）。
const VERTICAL_RATIO: f32 = 1.5;

/// 按四边形裁出一行：四个角依次是左上、右上、右下、左下；宽取上下两边较长者，高取左右两边较长者（取整）；
/// 双线性采样，越界的坐标按边界复制。太小（宽或高不足 1 像素）的框：`None`。
pub(crate) fn crop(image: &RgbImage, quad: &Quad) -> Option<RgbImage> {
    if quad.0.iter().any(|p| !(p.x.is_finite() && p.y.is_finite())) {
        return None;
    }
    let [tl, tr, br, bl] = quad.0;
    let width = dist(tl, tr).max(dist(bl, br));
    let height = dist(tl, bl).max(dist(tr, br));
    if !(width >= 1.0 && height >= 1.0) || image.width() == 0 || image.height() == 0 {
        return None;
    }
    let shrink = (CROP_MAX_SIDE / width.max(height)).min(1.0);
    let (cw, ch) = (
        ((width * shrink) as u32).max(1),
        ((height * shrink) as u32).max(1),
    );
    let mut out = RgbImage::new(cw, ch);
    for y in 0..ch {
        let v = (y as f32 + 0.5) / ch as f32;
        let left = lerp(tl, bl, v);
        let right = lerp(tr, br, v);
        for x in 0..cw {
            let u = (x as f32 + 0.5) / cw as f32;
            let p = lerp(left, right, u);
            out.put_pixel(x, y, sample(image, p.x - 0.5, p.y - 0.5));
        }
    }
    if ch as f32 >= VERTICAL_RATIO * cw as f32 {
        out = image::imageops::rotate270(&out);
    }
    Some(out)
}

fn dist(a: Point, b: Point) -> f32 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt()
}

fn lerp(a: Point, b: Point, t: f32) -> Point {
    Point {
        x: a.x + (b.x - a.x) * t,
        y: a.y + (b.y - a.y) * t,
    }
}

/// 双线性采样（像素中心在整数坐标），越界按边界复制。
fn sample(image: &RgbImage, x: f32, y: f32) -> Rgb<u8> {
    let max_x = (image.width() - 1) as f32;
    let max_y = (image.height() - 1) as f32;
    let x = if x.is_finite() {
        x.clamp(0.0, max_x)
    } else {
        0.0
    };
    let y = if y.is_finite() {
        y.clamp(0.0, max_y)
    } else {
        0.0
    };
    let (x0, y0) = (x.floor(), y.floor());
    let (fx, fy) = (x - x0, y - y0);
    let (x0, y0) = (x0 as u32, y0 as u32);
    let x1 = (x0 + 1).min(image.width() - 1);
    let y1 = (y0 + 1).min(image.height() - 1);
    let (a, b, c, d) = (
        image.get_pixel(x0, y0),
        image.get_pixel(x1, y0),
        image.get_pixel(x0, y1),
        image.get_pixel(x1, y1),
    );
    let mut out = [0u8; 3];
    for (i, slot) in out.iter_mut().enumerate() {
        let top = f32::from(a[i]) * (1.0 - fx) + f32::from(b[i]) * fx;
        let bottom = f32::from(c[i]) * (1.0 - fx) + f32::from(d[i]) * fx;
        *slot = (top * (1.0 - fy) + bottom * fy).round().clamp(0.0, 255.0) as u8;
    }
    Rgb(out)
}

/// 行图的宽高比。
pub(crate) fn aspect(image: &RgbImage) -> f32 {
    image.width() as f32 / image.height().max(1) as f32
}

/// 把一行按比例缩到高 48、宽 `min(limit, ceil(48 × 宽高比))`，写进张量 `data` 里第 `index` 张图（宽 `width`）的位置，
/// 右边保持零。
fn put_line(data: &mut [f32], index: usize, width: usize, line: &RgbImage, limit: usize) {
    let resized_w = ((LINE_HEIGHT as f32 * aspect(line)).ceil() as usize).clamp(1, limit);
    let resized = image::imageops::resize(
        line,
        resized_w as u32,
        LINE_HEIGHT as u32,
        FilterType::Triangle,
    );
    let plane = LINE_HEIGHT * width;
    let base = index * 3 * plane;
    for (x, y, pixel) in resized.enumerate_pixels() {
        let bgr = [pixel[2], pixel[1], pixel[0]];
        for (c, value) in bgr.iter().enumerate() {
            data[base + c * plane + y as usize * width + x as usize] =
                (f32::from(*value) / 255.0 - 0.5) / 0.5;
        }
    }
}

/// 方向分类的输入：`[N, 3, 48, 192]`。
pub(crate) fn cls_input<'a>(lines: impl IntoIterator<Item = &'a RgbImage>) -> Tensor<f32> {
    let lines: Vec<&RgbImage> = lines.into_iter().collect();
    let mut data = vec![0f32; lines.len() * 3 * LINE_HEIGHT * CLS_WIDTH];
    for (index, line) in lines.iter().enumerate() {
        put_line(&mut data, index, CLS_WIDTH, line, CLS_WIDTH);
    }
    Tensor::from_data(&[lines.len(), 3, LINE_HEIGHT, CLS_WIDTH], data)
}

/// 识别的输入：`[N, 3, 48, W]`，`W = 48 × 这批里最大的宽高比`（至少 320、至多 3200）。
pub(crate) fn rec_input<'a>(lines: impl IntoIterator<Item = &'a RgbImage>) -> Tensor<f32> {
    let lines: Vec<&RgbImage> = lines.into_iter().collect();
    let max_ratio = lines
        .iter()
        .map(|line| aspect(line))
        .fold(REC_MIN_WIDTH as f32 / LINE_HEIGHT as f32, f32::max);
    let width = ((LINE_HEIGHT as f32 * max_ratio) as usize).clamp(REC_MIN_WIDTH, REC_MAX_WIDTH);
    let mut data = vec![0f32; lines.len() * 3 * LINE_HEIGHT * width];
    for (index, line) in lines.iter().enumerate() {
        put_line(&mut data, index, width, line, width);
    }
    Tensor::from_data(&[lines.len(), 3, LINE_HEIGHT, width], data)
}

/// CTC 贪心解码：每步取概率最大的类别；类别 0 是空白；与上一步相同的类别不重复输出（中间隔了空白则重复输出）；
/// 类别 `i` 对应字典第 `i - 1` 个字，超出字典的类别是空格（RapidOCR `use_space_char`）。置信度是输出字符概率的
/// 平均值，没有字符时为 0。`data` 的长度不足 `steps × classes` 时返回空串。
pub(crate) fn ctc_decode(
    data: &[f32],
    steps: usize,
    classes: usize,
    dict: &[String],
) -> (String, f32) {
    let mut text = String::new();
    if classes == 0 || data.len() < steps.saturating_mul(classes) {
        return (text, 0.0);
    }
    let (mut last, mut sum, mut count) = (0usize, 0f32, 0usize);
    for row in data[..steps * classes].chunks_exact(classes) {
        let (best, prob) =
            row.iter()
                .enumerate()
                .fold((0usize, f32::NEG_INFINITY), |acc, (k, &p)| {
                    if p > acc.1 { (k, p) } else { acc }
                });
        if best != 0 && best != last {
            match dict.get(best - 1) {
                Some(ch) => text.push_str(ch),
                None => text.push(' '),
            }
            if prob.is_finite() {
                sum += prob;
            }
            count += 1;
        }
        last = best;
    }
    let confidence = if count > 0 { sum / count as f32 } else { 0.0 };
    (text, confidence)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rten_tensor::prelude::*;

    fn quad(points: [(f32, f32); 4]) -> Quad {
        Quad(points.map(|(x, y)| Point { x, y }))
    }

    // REQ: PRS-009
    #[test]
    fn prs_009_crop_samples_axis_aligned_box() {
        let mut image = RgbImage::from_pixel(40, 20, Rgb([255, 255, 255]));
        for x in 10..30 {
            for y in 5..15 {
                image.put_pixel(x, y, Rgb([0, 0, 0]));
            }
        }
        let line = crop(
            &image,
            &quad([(10.0, 5.0), (30.0, 5.0), (30.0, 15.0), (10.0, 15.0)]),
        )
        .expect("crop");
        assert_eq!(line.dimensions(), (20, 10));
        assert!(line.pixels().all(|p| p[0] == 0), "框内全黑");
    }

    // REQ: PRS-009
    #[test]
    fn prs_009_crop_rotates_vertical_lines_and_rejects_degenerate() {
        let image = RgbImage::new(50, 100);
        let line = crop(
            &image,
            &quad([(10.0, 0.0), (20.0, 0.0), (20.0, 60.0), (10.0, 60.0)]),
        )
        .expect("crop");
        assert_eq!(line.dimensions(), (60, 10), "竖长的行转成横的");
        assert!(crop(&image, &quad([(1.0, 1.0); 4])).is_none());
        let nan = quad([(f32::NAN, 0.0), (5.0, 0.0), (5.0, 5.0), (0.0, 5.0)]);
        assert!(crop(&image, &nan).is_none());
    }

    // REQ: PRS-009
    #[test]
    fn prs_009_line_tensors_have_expected_shapes() {
        let short = RgbImage::new(30, 30);
        let long = RgbImage::new(1000, 20);
        let cls = cls_input([&short, &long]);
        assert_eq!(cls.shape(), &[2, 3, 48, 192]);
        let rec = rec_input([&short]);
        assert_eq!(rec.shape(), &[1, 3, 48, 320]);
        let rec = rec_input([&short, &long]);
        assert_eq!(rec.shape(), &[2, 3, 48, 2400]);
        let huge = RgbImage::new(10_000, 10);
        assert_eq!(rec_input([&huge]).shape(), &[1, 3, 48, 3200]);
        // 第一张（方图，宽 48）右侧补零
        let data = rec_input([&short, &long]).to_vec();
        assert_eq!(data[47], -1.0, "黑色像素归一化为 -1");
        assert_eq!(data[100], 0.0, "补零");
    }

    // REQ: PRS-009
    #[test]
    fn prs_009_ctc_decode_collapses_repeats_and_blanks() {
        let dict: Vec<String> = ["甲", "乙"].iter().map(|s| (*s).to_owned()).collect();
        // 类别：0 空白，1 甲，2 乙，3 空格
        let steps = [1, 1, 0, 1, 2, 3, 2, 0];
        let mut data = Vec::new();
        for &k in &steps {
            let mut row = vec![0.0f32; 4];
            row[k] = 0.8;
            data.extend(row);
        }
        let (text, confidence) = ctc_decode(&data, steps.len(), 4, &dict);
        assert_eq!(text, "甲甲乙 乙");
        assert!((confidence - 0.8).abs() < 1e-6);
        assert_eq!(ctc_decode(&data[..3], 8, 4, &dict), (String::new(), 0.0));
        assert_eq!(ctc_decode(&[0.9, 0.1], 1, 2, &dict), (String::new(), 0.0));
    }
}
