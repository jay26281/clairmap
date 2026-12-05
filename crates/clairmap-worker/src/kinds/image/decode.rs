//! 图片解码（ADR-0037 D71 第 3 点、D75 第 1 点）：把输入解成一帧帧 RGB 图交给调用方。
//!
//! - png、jpeg、bmp、webp：`image` crate 解一帧（webp 动图只取第一帧）；jpeg 按 EXIF 方向转正（坐标以转正后的图为准）；
//! - gif：`image` crate 逐帧合成到整张画布，至多 [`MAX_GIF_FRAMES`] 帧；
//! - tiff：`tiff` crate 逐页读，至多 [`MAX_TIFF_PAGES`] 页；支持灰度（1、8、16 位）、灰度加透明、RGB、RGBA（8、16 位）
//!   与 CMYK（8 位），其余颜色类型（调色板、平面存储、浮点等）记为不支持。
//!
//! 每帧解码前先看声明的宽高：超过 [`MAX_PIXELS`] 不解码（调用方记 `partial_failure`）；解码的分配另有上限
//! （[`MAX_ALLOC`]）。带透明通道的图合成到白底上（透明的截图直接转 RGB 会变成黑底，黑字就看不见了）。
//!
//! 输入是不可信文件：解码器的一切错误都只让这一帧 / 这一页失败，不 panic、不无界分配。

use std::io::{BufRead, Read, Seek};

use clairmap_contracts::worker::MagicFamily;
use image::codecs::gif::GifDecoder;
use image::{AnimationDecoder, DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits};
use image::{GrayAlphaImage, GrayImage, ImageBuffer, Luma, LumaA, Rgb, RgbImage, Rgba, RgbaImage};

/// 单帧解码后的像素上限（D75 第 1 点）。
pub(crate) const MAX_PIXELS: u64 = 100_000_000;
/// gif 处理的帧数上限。
pub(crate) const MAX_GIF_FRAMES: u32 = 100;
/// tiff 处理的页数上限。
pub(crate) const MAX_TIFF_PAGES: u32 = 1_000;
/// 解码时的单次分配上限（字节）：1 亿像素的 16 位 RGB 是 600 MB，留出余量；worker 的内存上限是 2048 MB。
const MAX_ALLOC: u64 = 768 << 20;
/// tiff 单个标签值的上限（字节；`tiff` crate 缺省 1 MiB）。
const TIFF_IFD_VALUE_MAX: usize = 4 << 20;

/// 一帧 / 一页。
pub(crate) struct Frame {
    /// 页码（gif 的帧、tiff 的页，从 1 起）；单帧格式为 `None`。
    pub(crate) page: Option<u32>,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) content: Content,
}

/// 帧的内容。
pub(crate) enum Content {
    /// 解出来的像素（已合成到白底）。
    Pixels(RgbImage),
    /// 声明的尺寸超过 [`MAX_PIXELS`]，没有解码。
    TooLarge,
    /// 解码失败或颜色类型不支持（宽高可能是 0：连头都没读出来）。
    Failed,
}

/// 整个输入的解码情况（逐帧的结果经回调交出）。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Decoded {
    /// 帧 / 页数超过上限，后面的没有处理。
    pub(crate) truncated: bool,
}

/// 回调的返回：继续解下一帧，还是停下（输出到了上限等）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Next {
    Continue,
    Stop,
}

/// 按魔数族解码，每帧调一次 `on_frame`。`on_frame` 的错误（会话层的）原样返回。头都读不出来时交出一个
/// [`Content::Failed`] 的帧（宽高为 0），由调用方决定整份文档的结果。
pub(crate) fn frames<R, E>(
    reader: R,
    family: MagicFamily,
    on_frame: &mut dyn FnMut(Frame) -> Result<Next, E>,
) -> Result<Decoded, E>
where
    R: BufRead + Seek,
{
    match family {
        MagicFamily::Gif => gif_frames(reader, on_frame),
        MagicFamily::Tiff => tiff_pages(reader, on_frame),
        other => {
            let frame = match format_of(other) {
                Some(format) => single(reader, format),
                None => failed(None),
            };
            on_frame(frame)?;
            Ok(Decoded::default())
        }
    }
}

fn format_of(family: MagicFamily) -> Option<ImageFormat> {
    match family {
        MagicFamily::Png => Some(ImageFormat::Png),
        MagicFamily::Jpeg => Some(ImageFormat::Jpeg),
        MagicFamily::Bmp => Some(ImageFormat::Bmp),
        MagicFamily::Webp => Some(ImageFormat::WebP),
        MagicFamily::Gif => Some(ImageFormat::Gif),
        MagicFamily::Tiff => Some(ImageFormat::Tiff),
        _ => None,
    }
}

fn limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_alloc = Some(MAX_ALLOC);
    limits
}

fn failed(page: Option<u32>) -> Frame {
    Frame {
        page,
        width: 0,
        height: 0,
        content: Content::Failed,
    }
}

fn too_large(width: u32, height: u32) -> bool {
    u64::from(width) * u64::from(height) > MAX_PIXELS
}

/// 单帧格式。
fn single<R: BufRead + Seek>(reader: R, format: ImageFormat) -> Frame {
    // 先不设分配上限地读头（设了的话超限的图在这里就报错，拿不到宽高），看过宽高再设上限。
    let mut reader = ImageReader::with_format(reader, format);
    reader.no_limits();
    let Ok(mut decoder) = reader.into_decoder() else {
        return failed(None);
    };
    let (width, height) = decoder.dimensions();
    if too_large(width, height) {
        return Frame {
            page: None,
            width,
            height,
            content: Content::TooLarge,
        };
    }
    if decoder.set_limits(limits()).is_err() {
        return Frame {
            page: None,
            width,
            height,
            content: Content::Failed,
        };
    }
    let orientation = decoder.orientation().ok();
    let Ok(mut image) = DynamicImage::from_decoder(decoder) else {
        return Frame {
            page: None,
            width,
            height,
            content: Content::Failed,
        };
    };
    if let Some(orientation) = orientation {
        image.apply_orientation(orientation);
    }
    let pixels = to_rgb(image);
    Frame {
        page: None,
        width: pixels.width(),
        height: pixels.height(),
        content: Content::Pixels(pixels),
    }
}

/// gif：逐帧合成。
fn gif_frames<R, E>(
    reader: R,
    on_frame: &mut dyn FnMut(Frame) -> Result<Next, E>,
) -> Result<Decoded, E>
where
    R: BufRead + Seek,
{
    let mut decoded = Decoded::default();
    let Ok(mut decoder) = GifDecoder::new(reader) else {
        on_frame(failed(None))?;
        return Ok(decoded);
    };
    if decoder.set_limits(limits()).is_err() {
        on_frame(failed(None))?;
        return Ok(decoded);
    }
    let (width, height) = decoder.dimensions();
    if too_large(width, height) {
        on_frame(Frame {
            page: Some(1),
            width,
            height,
            content: Content::TooLarge,
        })?;
        return Ok(decoded);
    }
    let mut page = 0u32;
    for frame in decoder.into_frames() {
        if page >= MAX_GIF_FRAMES {
            decoded.truncated = true;
            break;
        }
        page += 1;
        let next = match frame {
            Ok(frame) => {
                let pixels = rgba_on_white(frame.buffer());
                on_frame(Frame {
                    page: Some(page),
                    width: pixels.width(),
                    height: pixels.height(),
                    content: Content::Pixels(pixels),
                })?
            }
            Err(_) => {
                // 坏帧之后的帧依赖前面的画布，不再往下解。
                on_frame(Frame {
                    page: Some(page),
                    width,
                    height,
                    content: Content::Failed,
                })?;
                break;
            }
        };
        if next == Next::Stop {
            break;
        }
    }
    if page == 0 {
        on_frame(failed(Some(1)))?;
    }
    Ok(decoded)
}

/// tiff：逐页读。
fn tiff_pages<R, E>(
    reader: R,
    on_frame: &mut dyn FnMut(Frame) -> Result<Next, E>,
) -> Result<Decoded, E>
where
    R: Read + Seek,
{
    let mut decoded = Decoded::default();
    let mut tiff_limits = tiff::decoder::Limits::default();
    tiff_limits.decoding_buffer_size = usize::try_from(MAX_ALLOC).unwrap_or(usize::MAX);
    tiff_limits.intermediate_buffer_size = usize::try_from(MAX_ALLOC).unwrap_or(usize::MAX);
    tiff_limits.ifd_value_size = TIFF_IFD_VALUE_MAX;
    let Ok(decoder) = tiff::decoder::Decoder::new(reader) else {
        on_frame(failed(Some(1)))?;
        return Ok(decoded);
    };
    let mut decoder = decoder.with_limits(tiff_limits);
    let mut page = 0u32;
    loop {
        if page >= MAX_TIFF_PAGES {
            decoded.truncated = true;
            break;
        }
        page += 1;
        let frame = tiff_page(&mut decoder, page);
        if on_frame(frame)? == Next::Stop || !decoder.more_images() {
            break;
        }
        if decoder.next_image().is_err() {
            // 下一页的目录读不出来：这一页之后的都没有了，记一页失败。
            if page < MAX_TIFF_PAGES {
                on_frame(failed(Some(page + 1)))?;
            }
            break;
        }
    }
    Ok(decoded)
}

fn tiff_page<R: Read + Seek>(decoder: &mut tiff::decoder::Decoder<R>, page: u32) -> Frame {
    let Ok((width, height)) = decoder.dimensions() else {
        return failed(Some(page));
    };
    if too_large(width, height) {
        return Frame {
            page: Some(page),
            width,
            height,
            content: Content::TooLarge,
        };
    }
    let content = decoder
        .colortype()
        .ok()
        .and_then(|color| {
            let data = decoder.read_image().ok()?;
            tiff_to_rgb(color, data, width, height)
        })
        .map_or(Content::Failed, Content::Pixels);
    Frame {
        page: Some(page),
        width,
        height,
        content,
    }
}

/// tiff 的一页按颜色类型转成 RGB。长度对不上（平面存储等）或类型不支持：`None`。
fn tiff_to_rgb(
    color: tiff::ColorType,
    data: tiff::decoder::DecodingResult,
    width: u32,
    height: u32,
) -> Option<RgbImage> {
    use tiff::ColorType as C;
    use tiff::decoder::DecodingResult as D;
    let image = match (color, data) {
        (C::Gray(1), D::U8(v)) => DynamicImage::ImageLuma8(GrayImage::from_raw(
            width,
            height,
            expand_bits(&v, width, height)?,
        )?),
        (C::Gray(8), D::U8(v)) => DynamicImage::ImageLuma8(GrayImage::from_raw(width, height, v)?),
        (C::Gray(16), D::U16(v)) => {
            DynamicImage::ImageLuma16(ImageBuffer::<Luma<u16>, _>::from_raw(width, height, v)?)
        }
        (C::GrayA(8), D::U8(v)) => {
            DynamicImage::ImageLumaA8(GrayAlphaImage::from_raw(width, height, v)?)
        }
        (C::GrayA(16), D::U16(v)) => {
            DynamicImage::ImageLumaA16(ImageBuffer::<LumaA<u16>, _>::from_raw(width, height, v)?)
        }
        (C::RGB(8), D::U8(v)) => DynamicImage::ImageRgb8(RgbImage::from_raw(width, height, v)?),
        (C::RGB(16), D::U16(v)) => {
            DynamicImage::ImageRgb16(ImageBuffer::<Rgb<u16>, _>::from_raw(width, height, v)?)
        }
        (C::RGBA(8), D::U8(v)) => DynamicImage::ImageRgba8(RgbaImage::from_raw(width, height, v)?),
        (C::RGBA(16), D::U16(v)) => {
            DynamicImage::ImageRgba16(ImageBuffer::<Rgba<u16>, _>::from_raw(width, height, v)?)
        }
        (C::CMYK(8), D::U8(v)) => {
            let pixels = usize::try_from(u64::from(width) * u64::from(height)).ok()?;
            if v.len() != pixels.checked_mul(4)? {
                return None;
            }
            let mut out = Vec::new();
            out.try_reserve_exact(pixels * 3).ok()?;
            for &[c0, c1, c2, c3] in v.as_chunks::<4>().0 {
                let k = u16::from(255 - c3);
                for c in [c0, c1, c2] {
                    out.push(((u16::from(255 - c) * k) / 255) as u8);
                }
            }
            DynamicImage::ImageRgb8(RgbImage::from_raw(width, height, out)?)
        }
        _ => return None,
    };
    Some(to_rgb(image))
}

/// 1 位灰度：每行按字节对齐，位从高到低；1 是白（`tiff` crate 已按 WhiteIsZero 转过）。
fn expand_bits(packed: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    let row_bytes = usize::try_from(width.div_ceil(8)).ok()?;
    let (w, h) = (usize::try_from(width).ok()?, usize::try_from(height).ok()?);
    if packed.len() < row_bytes.checked_mul(h)? {
        return None;
    }
    let mut out = Vec::new();
    out.try_reserve_exact(w.checked_mul(h)?).ok()?;
    for row in packed.chunks_exact(row_bytes.max(1)).take(h) {
        for x in 0..w {
            let bit = (row[x / 8] >> (7 - (x % 8))) & 1;
            out.push(if bit == 1 { 255 } else { 0 });
        }
    }
    Some(out)
}

/// 转成 8 位 RGB；有透明通道的合成到白底。
pub(crate) fn to_rgb(image: DynamicImage) -> RgbImage {
    if image.color().has_alpha() {
        rgba_on_white(&image.to_rgba8())
    } else {
        match image {
            DynamicImage::ImageRgb8(rgb) => rgb,
            other => other.to_rgb8(),
        }
    }
}

/// RGBA 合成到白底。
pub(crate) fn rgba_on_white(image: &RgbaImage) -> RgbImage {
    let mut out = RgbImage::new(image.width(), image.height());
    for (dst, src) in out.pixels_mut().zip(image.pixels()) {
        let alpha = u32::from(src[3]);
        for c in 0..3 {
            let value = (u32::from(src[c]) * alpha + 255 * (255 - alpha) + 127) / 255;
            dst[c] = value as u8;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn encode(image: &DynamicImage, format: ImageFormat) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        image.write_to(&mut out, format).expect("encode");
        out.into_inner()
    }

    fn collect(bytes: &[u8], family: MagicFamily) -> (Vec<Frame>, Decoded) {
        let mut frames = Vec::new();
        let decoded = super::frames(Cursor::new(bytes), family, &mut |frame| {
            frames.push(frame);
            Ok::<_, ()>(Next::Continue)
        })
        .expect("no session error");
        (frames, decoded)
    }

    // REQ: PRS-009
    #[test]
    fn prs_009_decodes_single_frame_formats() {
        let image = DynamicImage::ImageRgb8(RgbImage::from_pixel(40, 30, Rgb([10, 20, 30])));
        for (format, family) in [
            (ImageFormat::Png, MagicFamily::Png),
            (ImageFormat::Bmp, MagicFamily::Bmp),
            (ImageFormat::Tiff, MagicFamily::Tiff),
            (ImageFormat::Gif, MagicFamily::Gif),
        ] {
            let (frames, decoded) = collect(&encode(&image, format), family);
            assert_eq!(frames.len(), 1, "{format:?}");
            assert!(!decoded.truncated);
            let frame = &frames[0];
            assert_eq!((frame.width, frame.height), (40, 30), "{format:?}");
            assert!(matches!(frame.content, Content::Pixels(_)), "{format:?}");
        }
    }

    // REQ: PRS-009
    #[test]
    fn prs_009_transparent_pixels_become_white() {
        let image = DynamicImage::ImageRgba8(RgbaImage::from_pixel(30, 30, Rgba([0, 0, 0, 0])));
        let (frames, _) = collect(&encode(&image, ImageFormat::Png), MagicFamily::Png);
        let Content::Pixels(pixels) = &frames[0].content else {
            panic!("应解出像素");
        };
        assert!(pixels.pixels().all(|p| *p == Rgb([255, 255, 255])));
    }

    // REQ: SBX-005
    #[test]
    fn sbx_005_oversized_declared_dimensions_are_not_decoded() {
        // 声明 20000 × 20000（4 亿像素）的 PNG 头：不解码，记为太大。
        let mut png = encode(
            &DynamicImage::ImageLuma8(GrayImage::new(1, 1)),
            ImageFormat::Png,
        );
        png[16..20].copy_from_slice(&20_000u32.to_be_bytes());
        png[20..24].copy_from_slice(&20_000u32.to_be_bytes());
        let mut crc = flate2::Crc::new();
        crc.update(&png[12..29]);
        png[29..33].copy_from_slice(&crc.sum().to_be_bytes());
        let (frames, _) = collect(&png, MagicFamily::Png);
        assert_eq!(frames.len(), 1);
        assert!(matches!(frames[0].content, Content::TooLarge));
        assert_eq!((frames[0].width, frames[0].height), (20_000, 20_000));
    }

    // REQ: SBX-005
    #[test]
    fn sbx_005_truncated_and_garbage_inputs_fail_without_panic() {
        let image = DynamicImage::ImageRgb8(RgbImage::from_pixel(64, 64, Rgb([1, 2, 3])));
        for (format, family) in [
            (ImageFormat::Png, MagicFamily::Png),
            (ImageFormat::Jpeg, MagicFamily::Jpeg),
            (ImageFormat::Bmp, MagicFamily::Bmp),
            (ImageFormat::Gif, MagicFamily::Gif),
            (ImageFormat::Tiff, MagicFamily::Tiff),
            (ImageFormat::WebP, MagicFamily::Webp),
        ] {
            let bytes = encode(&image, format);
            for cut in [8, bytes.len() / 2] {
                let (frames, _) = collect(&bytes[..cut], family);
                assert!(!frames.is_empty(), "{format:?} 截断到 {cut}");
            }
            let (frames, _) = collect(b"not an image at all", family);
            assert!(matches!(frames[0].content, Content::Failed), "{format:?}");
        }
    }

    // REQ: PRS-009
    #[test]
    fn prs_009_expands_one_bit_rows() {
        // 宽 10：每行 2 字节
        let packed = [0b1010_0000, 0b0100_0000, 0xFF, 0xC0];
        let out = expand_bits(&packed, 10, 2).expect("expand");
        assert_eq!(&out[..10], &[255, 0, 255, 0, 0, 0, 0, 0, 0, 255]);
        assert!(out[10..].iter().all(|&v| v == 255));
        assert!(expand_bits(&packed[..3], 10, 2).is_none());
    }

    // REQ: PRS-009
    #[test]
    fn prs_009_cmyk_converts_to_rgb() {
        let rgb = tiff_to_rgb(
            tiff::ColorType::CMYK(8),
            tiff::decoder::DecodingResult::U8(vec![0, 0, 0, 0, 255, 0, 0, 0]),
            2,
            1,
        )
        .expect("cmyk");
        assert_eq!(rgb.get_pixel(0, 0), &Rgb([255, 255, 255]));
        assert_eq!(rgb.get_pixel(1, 0), &Rgb([0, 255, 255]));
        assert!(
            tiff_to_rgb(
                tiff::ColorType::Palette(8),
                tiff::decoder::DecodingResult::U8(vec![0; 4]),
                2,
                2
            )
            .is_none()
        );
    }
}
