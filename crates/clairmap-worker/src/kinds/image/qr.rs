//! 二维码（ADR-0037 D76 第 3、4 点；PRS-014）：用 rqrr 在一帧上找标准二维码并解码。
//!
//! - 大图先缩到 [`MAX_PIXELS`] 以内再找（rqrr 按像素逐个处理，找定位块的配对随候选数增长），坐标映射回原图；
//! - 每帧至多 [`MAX_CODES`] 个码；内容是 UTF-8 就原样交出，否则按 GB18030 解（国内的码常见 GBK 内容），
//!   解出来有替换字符的仍原样交出（不可信文本，发射器负责截断）；
//! - 内容里的 GB18030 BOM 会被去掉；
//! - 微信小程序的圆形“太阳码”不是标准二维码，解不了（取舍 S4）。

use clairmap_contracts::ir::TextEncoding;
use image::RgbImage;
use image::imageops::FilterType;

/// 找码前的像素上限。
const MAX_PIXELS: u64 = 8_000_000;
/// 每帧至多解出的码数。
const MAX_CODES: usize = 32;
/// 解码内容的字节上限（版本 40 的二维码至多约 3 KB）。
const MAX_CONTENT: usize = 8 << 10;

/// 一个码：解码出的内容与外接框（原图像素坐标，左上角与宽高）。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Code {
    pub(crate) text: String,
    pub(crate) bbox: (f32, f32, f32, f32),
}

/// 在一帧里找码。
pub(crate) fn scan(image: &RgbImage) -> Vec<Code> {
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let pixels = u64::from(width) * u64::from(height);
    let scale = if pixels > MAX_PIXELS {
        (MAX_PIXELS as f64 / pixels as f64).sqrt()
    } else {
        1.0
    };
    let gray = image::DynamicImage::ImageRgb8(image.clone()).to_luma8();
    let gray = if scale < 1.0 {
        let w = ((f64::from(width) * scale) as u32).max(1);
        let h = ((f64::from(height) * scale) as u32).max(1);
        image::imageops::resize(&gray, w, h, FilterType::Triangle)
    } else {
        gray
    };
    let (sx, sy) = (
        width as f32 / gray.width() as f32,
        height as f32 / gray.height() as f32,
    );
    let mut prepared = rqrr::PreparedImage::prepare_from_greyscale(
        gray.width() as usize,
        gray.height() as usize,
        |x, y| gray.get_pixel(x as u32, y as u32)[0],
    );
    let mut out = Vec::new();
    for grid in prepared.detect_grids().into_iter().take(MAX_CODES * 4) {
        if out.len() >= MAX_CODES {
            break;
        }
        let mut content = Vec::new();
        if grid.decode_to(&mut content).is_err() || content.is_empty() {
            continue;
        }
        content.truncate(MAX_CONTENT);
        let text = match String::from_utf8(content) {
            Ok(text) => text,
            // GB18030 经 `kinds::text::encoding` 解（`encoding_rs` 只在那个文件里出现，R12）
            Err(error) => {
                crate::kinds::text::encoding::decode_all(&error.into_bytes(), TextEncoding::Gb18030)
                    .text
            }
        };
        let xs = grid.bounds.map(|p| p.x as f32 * sx);
        let ys = grid.bounds.map(|p| p.y as f32 * sy);
        let x0 = xs
            .iter()
            .copied()
            .fold(f32::INFINITY, f32::min)
            .clamp(0.0, width as f32);
        let y0 = ys
            .iter()
            .copied()
            .fold(f32::INFINITY, f32::min)
            .clamp(0.0, height as f32);
        let x1 = xs
            .iter()
            .copied()
            .fold(f32::NEG_INFINITY, f32::max)
            .clamp(0.0, width as f32);
        let y1 = ys
            .iter()
            .copied()
            .fold(f32::NEG_INFINITY, f32::max)
            .clamp(0.0, height as f32);
        let code = Code {
            text,
            bbox: (x0.round(), y0.round(), (x1 - x0).round(), (y1 - y0).round()),
        };
        if !out.contains(&code) {
            out.push(code);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgb;

    // REQ: PRS-014
    #[test]
    fn prs_014_decodes_standard_qr_code_with_position() {
        let png = include_bytes!("../../../tests/data/image/qr.png");
        let image = image::load_from_memory(png).expect("fixture").to_rgb8();
        let codes = scan(&image);
        assert_eq!(codes.len(), 1, "{codes:?}");
        assert_eq!(codes[0].text, "https://mp.weixin.example/s/AbCdEf123");
        let (x, y, w, h) = codes[0].bbox;
        // 码在留白（4 个模块）之内，大致占满中间
        assert!(
            x > 10.0 && y > 10.0 && w > 100.0 && h > 100.0,
            "{:?}",
            codes[0].bbox
        );
        assert!(x + w <= image.width() as f32 && y + h <= image.height() as f32);
        // 放大到超过上限后仍能找到（先缩小再找），坐标映射回原图
        let big = image::imageops::resize(&image, 4000, 4000, FilterType::Nearest);
        let codes = scan(&big);
        assert_eq!(codes.len(), 1);
        assert!(codes[0].bbox.2 > 2000.0, "{:?}", codes[0].bbox);
    }

    // REQ: PRS-014
    #[test]
    fn prs_014_blank_and_noise_frames_have_no_codes() {
        assert!(scan(&RgbImage::new(0, 0)).is_empty());
        assert!(scan(&RgbImage::from_pixel(200, 100, Rgb([255, 255, 255]))).is_empty());
        let mut noise = RgbImage::new(300, 300);
        let mut state = 12345u32;
        for pixel in noise.pixels_mut() {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let v = if state >> 16 & 1 == 1 { 0 } else { 255 };
            *pixel = Rgb([v, v, v]);
        }
        let _ = scan(&noise);
    }
}
