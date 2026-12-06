//! PDF 引擎的门面（ADR-0038 D81 第 4 点、取舍 S2 的条件 c）：hayro 全家只在本文件里出现，其余模块只经这里的类型取数。
//! 换引擎时只改这一个文件。
//!
//! 给出的能力：
//!
//! - 打开：[`open`] 先按空口令打开（只设了属主口令的直接打开，D84 第 6 点），需要口令时按 `task.passwords` 的顺序试，
//!   返回可用的下标；加密字典的过滤器、版本、修订号与算法（[`Encryption`]）；
//! - 文档：页数、PDF 版本、Info 字典（标准字段与自定义键）、目录（Catalog）与各页的字典；
//! - 对象：与引擎无关的只读视图 [`Value`]、[`DictRef`]、[`ArrayRef`]、[`StreamRef`]（取键时解引用；带对象号，调用方据此防环）；
//! - 页面：[`Document::scan_page`] 解释内容流，给出每个字形的 Unicode（映射不出时为 `None`）、基线位置、字号与前进宽度，
//!   以及图片在页面上的摆放（给切片 7 的第二部分做页面图片 OCR，D85 第 2 点；可以按需解出像素）；
//! - 渲染：[`Document::render_page`] 把一页渲染成 RGB 像素（扫描页整页 OCR 用，D85 第 1 点）。
//!
//! 坐标一律是页面坐标、单位 pt、左上角原点（`Page::initial_transform(true)`，已含裁剪框偏移与页面旋转）。
//!
//! # 上限（D85 第 5 点）与引擎的边界
//!
//! - 每页的操作数至多 [`MAX_PAGE_OPS`]：先数一遍页面内容流（只数到上限），超过时只解释前这么多个操作（按操作符在流里的
//!   位置截断），这一页记截断；Form XObject 里的操作不计在内；
//! - Form XObject 的嵌套至多 [`MAX_FORM_DEPTH`] 层：解释前沿资源字典走一遍 Form XObject 的引用图，超过的页不解释、
//!   记这一页失败（引擎自己的上限是 50 层，改不了，所以在外面先挡）；
//! - 单个流解压后至多 [`MAX_STREAM_BYTES`]：hayro 没有解压上限的接口，只能解完再比——页面内容流与本文件解出的流
//!   （附件、XMP、脚本）超出的丢弃并记失败；字体、图片等引擎内部解的流只受 worker 的 2 GiB 内存上限兜底；
//! - 引擎内部的 panic 会触发 worker 的 panic 钩子、进程退出（核心按崩溃记这份文档），这里接不住。
//!
//! 资料内容（字形文本、字符串、流）都不实现 `Debug`，不进日志与错误（红线 1）。

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use hayro_interpret::font::GlyphRun;
use hayro_interpret::hayro_cmap::BfString;
use hayro_interpret::kurbo::{BezPath, Point, Rect};
use hayro_interpret::{
    BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image, ImageData, ImageDrawProps,
    InterpreterCache, InterpreterSettings, SoftMask, TransformExt, interpret,
};
use hayro_syntax::content::{TypedIter, UntypedIter};
use hayro_syntax::object::{
    Array, Dict, FromBytes, Name, Object, ObjectIdentifier, Stream, String as PdfString,
};
use hayro_syntax::page::Page;
use hayro_syntax::{DecryptionError, LoadPdfError, Pdf, PdfVersion};
use image::RgbImage;

/// 每页解释的操作数上限（D85 第 5 点之外的硬上限，sandbox.md 第 8 节的 pdf 一行）。
pub(crate) const MAX_PAGE_OPS: u64 = 10_000_000;
/// Form XObject 的嵌套层数上限。
pub(crate) const MAX_FORM_DEPTH: u32 = 32;
/// 单个流解压后的字节上限（D85 第 5 点）。
pub(crate) const MAX_STREAM_BYTES: usize = 256 << 20;
/// 一页至多收集的字形数（防内存膨胀；超过的记截断）。
const MAX_PAGE_GLYPHS: usize = 2_000_000;
/// 一页至多记录的图片摆放数。
const MAX_PAGE_IMAGES: usize = 4_096;
/// 走 Form XObject 引用图时至多访问的节点数（整份文档累计）。
const MAX_FORM_WALK: usize = 100_000;
/// 字形空间的单位：hayro 把字形变换缩到每 em 1000 单位（`hayro_font::UNITS_PER_EM`，不公开）。
const UNITS_PER_EM: f64 = 1000.0;
/// 渲染的像素上限（D85 第 1、5 点）。
pub(crate) const MAX_RENDER_PIXELS: u64 = 50_000_000;
/// 渲染器的名称与版本（与工作区 `Cargo.toml` 锁定的 hayro 版本一致，测试核对 `Cargo.lock`）：扫描页的 OCR 缓存键计入它
/// 与渲染分辨率（ADR-0038 D86 第 3 点），换渲染器就自然不命中。
pub(crate) const RENDERER: &str = "hayro-0.9.0";

// ---------------------------------------------------------------------------
// 打开与加密
// ---------------------------------------------------------------------------

/// 打开失败的原因。
pub(crate) enum OpenError {
    /// 需要口令，且候选口令（若有）都不对。
    PasswordRequired,
    /// 加密方式引擎不支持（只能识别，解不了）。
    Unsupported(Option<Encryption>),
    /// 加密字典损坏（缺 `ID`、字段不对）。
    BrokenEncryption(Option<Encryption>),
    /// 不是能读的 PDF。
    Invalid,
}

/// 加密字典的概要（D84 第 3 点的“是否加密、加密算法”）。只有名称与数字，不含口令或密钥。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Encryption {
    /// `Filter`（通常是 `Standard`）。
    pub(crate) filter: String,
    /// `V`。
    pub(crate) version: Option<i64>,
    /// `R`。
    pub(crate) revision: Option<i64>,
    /// 算法：`RC4-40`、`RC4-128`、`AES-128`、`AES-256` 或 `unknown`。
    pub(crate) algorithm: String,
}

/// 打开后的文档。
pub(crate) struct Document {
    pdf: Pdf,
    encryption: Option<Encryption>,
    password_index: Option<u32>,
    info: Option<ObjectIdentifier>,
    /// 页面对象号 → 页码（从 1 起），给注释的 `P`、表单域的控件定位用。
    page_numbers: HashMap<ObjectIdentifier, u32>,
    /// Form XObject 引用图的深度缓存（对象号 → 从它往下的最深层数）。
    form_depths: std::cell::RefCell<FormWalk>,
}

/// 按 D84 第 6 点打开：先空口令（没加密的、只设了属主口令的都在这一步打开），需要口令时按顺序试候选口令。
/// `candidates` 是 `(下标, 口令)`；口令按 UTF-8 字节交给引擎（R ≤ 4 的 Latin-1 口令因此只能匹配 ASCII 部分，见实现回写）。
pub(crate) fn open<'p>(
    data: Arc<Vec<u8>>,
    candidates: impl IntoIterator<Item = (u32, &'p str)>,
) -> Result<Document, OpenError> {
    let encryption = || probe_encryption(&data);
    match Pdf::new(Arc::clone(&data)) {
        Ok(pdf) => Ok(Document::new(pdf, &data, None)),
        Err(LoadPdfError::Invalid) => Err(OpenError::Invalid),
        Err(LoadPdfError::Decryption(DecryptionError::UnsupportedAlgorithm)) => {
            Err(OpenError::Unsupported(encryption()))
        }
        Err(LoadPdfError::Decryption(
            DecryptionError::MissingIDEntry | DecryptionError::InvalidEncryption,
        )) => Err(OpenError::BrokenEncryption(encryption())),
        Err(LoadPdfError::Decryption(DecryptionError::PasswordProtected)) => {
            for (index, password) in candidates {
                if password.is_empty() {
                    continue;
                }
                if let Ok(pdf) = Pdf::new_with_password(Arc::clone(&data), password) {
                    return Ok(Document::new(pdf, &data, Some(index)));
                }
            }
            Err(OpenError::PasswordRequired)
        }
    }
}

/// 从文件尾部找最后一个 `/Encrypt`，读它指向（或内联）的加密字典。没加密（找不到、读不出 `Filter`）时为 `None`。
fn probe_encryption(data: &[u8]) -> Option<Encryption> {
    let dict_bytes = trailer_entry(data, b"/Encrypt")?;
    match dict_bytes {
        TrailerEntry::Ref(number, generation) => {
            // 加密字典不加密、不能放进对象流（ISO 32000 7.6.1），按字节直接读：只取名字与数字。
            let offset = find_object(data, number, generation)?;
            let dict = Dict::from_bytes(&data[offset..])?;
            encryption_of(&dict)
        }
        TrailerEntry::Inline(offset) => {
            let dict = Dict::from_bytes(&data[offset..])?;
            encryption_of(&dict)
        }
    }
}

fn encryption_of(dict: &Dict<'_>) -> Option<Encryption> {
    let filter = dict
        .get::<Name<'_>>("Filter")
        .map(|name| String::from_utf8_lossy(&name).into_owned())?;
    let version = dict.get::<i64>("V");
    let revision = dict.get::<i64>("R");
    let length = dict.get::<i64>("Length");
    let crypt_method = dict
        .get::<Dict<'_>>("CF")
        .and_then(|filters| {
            let name = dict
                .get::<Name<'_>>("StmF")
                .map(|name| name.to_vec())
                .unwrap_or_else(|| b"StdCF".to_vec());
            filters.get::<Dict<'_>>(&name[..])
        })
        .and_then(|filter| filter.get::<Name<'_>>("CFM"))
        .map(|name| name.to_vec());
    let algorithm = match (version, crypt_method.as_deref()) {
        (Some(5), _) | (_, Some(b"AESV3")) => "AES-256".to_string(),
        (_, Some(b"AESV2")) => "AES-128".to_string(),
        (Some(4), Some(b"V2")) => format!("RC4-{}", length.unwrap_or(128)),
        (Some(1) | None, _) => "RC4-40".to_string(),
        (Some(2 | 3), _) => format!("RC4-{}", length.unwrap_or(40)),
        _ => "unknown".to_string(),
    };
    Some(Encryption {
        filter,
        version,
        revision,
        algorithm,
    })
}

/// 尾部字典里某个键的值：间接引用或内联字典（字节偏移）。
enum TrailerEntry {
    Ref(u32, i32),
    Inline(usize),
}

/// 找最后一个 `key`（`/Encrypt`、`/Info`）后面的值：从文件末尾往前找，第一个后面跟着引用或内联字典的为准。
fn trailer_entry(data: &[u8], key: &[u8]) -> Option<TrailerEntry> {
    let mut at = rfind(data, key)?;
    loop {
        let after = at + key.len();
        // 键名必须在这里结束（`/EncryptMetadata` 不算）。
        let boundary = data.get(after).is_none_or(|b| !is_regular(*b));
        if boundary {
            let mut cursor = after;
            skip_white(data, &mut cursor);
            if data.get(cursor..cursor + 2) == Some(b"<<") {
                return Some(TrailerEntry::Inline(cursor));
            }
            if let Some(number) = read_uint(data, &mut cursor) {
                skip_white(data, &mut cursor);
                if let Some(generation) = read_uint(data, &mut cursor) {
                    skip_white(data, &mut cursor);
                    if data.get(cursor) == Some(&b'R') {
                        return Some(TrailerEntry::Ref(
                            u32::try_from(number).ok()?,
                            i32::try_from(generation).ok()?,
                        ));
                    }
                }
            }
        }
        at = rfind(&data[..at], key)?;
    }
}

/// 找 `N G obj` 的字典开头（最后一次出现，增量更新以最后的为准）。
fn find_object(data: &[u8], number: u32, generation: i32) -> Option<usize> {
    let pattern = format!("{number} {generation} obj");
    let mut end = data.len();
    while let Some(at) = rfind(&data[..end], pattern.as_bytes()) {
        let before_ok = at == 0 || !data[at - 1].is_ascii_digit();
        if before_ok {
            let mut cursor = at + pattern.len();
            skip_white(data, &mut cursor);
            if data.get(cursor..cursor + 2) == Some(b"<<") {
                return Some(cursor);
            }
        }
        end = at;
    }
    None
}

fn rfind(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    (0..=haystack.len() - needle.len())
        .rev()
        .find(|&at| &haystack[at..at + needle.len()] == needle)
}

fn is_regular(byte: u8) -> bool {
    !matches!(
        byte,
        b' ' | b'\t'
            | b'\r'
            | b'\n'
            | 0x0C
            | 0
            | b'('
            | b')'
            | b'<'
            | b'>'
            | b'['
            | b']'
            | b'{'
            | b'}'
            | b'/'
            | b'%'
    )
}

fn skip_white(data: &[u8], cursor: &mut usize) {
    while data
        .get(*cursor)
        .is_some_and(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n' | 0x0C | 0))
    {
        *cursor += 1;
    }
}

fn read_uint(data: &[u8], cursor: &mut usize) -> Option<u64> {
    let start = *cursor;
    let mut value: u64 = 0;
    while let Some(digit) = data.get(*cursor).filter(|b| b.is_ascii_digit()) {
        value = value
            .checked_mul(10)?
            .checked_add(u64::from(digit - b'0'))?;
        *cursor += 1;
    }
    (*cursor > start).then_some(value)
}

impl Document {
    fn new(pdf: Pdf, data: &[u8], password_index: Option<u32>) -> Self {
        let encryption = probe_encryption(data);
        let info = match trailer_entry(data, b"/Info") {
            Some(TrailerEntry::Ref(number, generation)) => {
                Some(ObjectIdentifier::new(number, generation))
            }
            _ => None,
        };
        let page_numbers = pdf
            .pages()
            .iter()
            .enumerate()
            .filter_map(|(index, page)| {
                Some((page.raw().obj_id()?, u32::try_from(index + 1).ok()?))
            })
            .collect();
        Self {
            pdf,
            encryption,
            password_index,
            info,
            page_numbers,
            form_depths: std::cell::RefCell::new(FormWalk::default()),
        }
    }

    /// 加密字典的概要；没加密时为 `None`。
    pub(crate) fn encryption(&self) -> Option<&Encryption> {
        self.encryption.as_ref()
    }

    /// 打开时用上的候选口令下标（只设属主口令或没加密时为 `None`）。
    pub(crate) fn password_index(&self) -> Option<u32> {
        self.password_index
    }

    /// 页数。
    pub(crate) fn page_count(&self) -> usize {
        self.pdf.pages().len()
    }

    /// PDF 版本（文件头或目录的 `Version`，取较新者），如 `1.7`。
    pub(crate) fn version(&self) -> &'static str {
        match self.pdf.version() {
            PdfVersion::Pdf10 => "1.0",
            PdfVersion::Pdf11 => "1.1",
            PdfVersion::Pdf12 => "1.2",
            PdfVersion::Pdf13 => "1.3",
            PdfVersion::Pdf14 => "1.4",
            PdfVersion::Pdf15 => "1.5",
            PdfVersion::Pdf16 => "1.6",
            PdfVersion::Pdf17 => "1.7",
            PdfVersion::Pdf20 => "2.0",
        }
    }

    /// Info 字典的标准字段：`(键, 值)`，键是 PDF 里的名字（`Title`、`Author`、`Subject`、`Keywords`、`Creator`、
    /// `Producer`、`CreationDate`、`ModDate`）。字符串是解密后的原始字节（文本串的编码由调用方解）；日期已规范成
    /// `YYYY-MM-DDTHH:MM:SS±HH:MM`。
    pub(crate) fn info(&self) -> Vec<(&'static str, InfoValue)> {
        let meta = self.pdf.metadata();
        let mut out = Vec::new();
        let texts: [(&'static str, &Option<Box<[u8]>>); 6] = [
            ("Title", &meta.title),
            ("Author", &meta.author),
            ("Subject", &meta.subject),
            ("Keywords", &meta.keywords),
            ("Creator", &meta.creator),
            ("Producer", &meta.producer),
        ];
        for (name, value) in texts {
            if let Some(value) = value {
                out.push((name, InfoValue::Text(value.to_vec())));
            }
        }
        for (name, date) in [
            ("CreationDate", &meta.creation_date),
            ("ModDate", &meta.modification_date),
        ] {
            if let Some(date) = date {
                let sign = if date.utc_offset_hour < 0 { '-' } else { '+' };
                out.push((
                    name,
                    InfoValue::Date(format!(
                        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{sign}{:02}:{:02}",
                        date.year,
                        date.month,
                        date.day,
                        date.hour,
                        date.minute,
                        date.second,
                        date.utc_offset_hour.unsigned_abs(),
                        date.utc_offset_minute
                    )),
                ));
            }
        }
        out
    }

    /// Info 字典本身（读自定义键用）；尾部没有 `/Info` 引用时为 `None`。
    pub(crate) fn info_dict(&self) -> Option<DictRef<'_>> {
        self.pdf.xref().get::<Dict<'_>>(self.info?).map(DictRef)
    }

    /// 文档目录（Catalog）。
    pub(crate) fn catalog(&self) -> Option<DictRef<'_>> {
        let xref = self.pdf.xref();
        xref.get::<Dict<'_>>(xref.root_id()).map(DictRef)
    }

    /// 第 `index` 页（从 0 起）的页面字典（取 `Annots`、`AA`）。
    pub(crate) fn page_dict(&self, index: usize) -> Option<DictRef<'_>> {
        self.pdf
            .pages()
            .get(index)
            .map(|page| DictRef(page.raw().clone()))
    }

    /// 页面对象 → 页码（从 1 起）；不是本文档的页面时为 `None`。
    pub(crate) fn page_number_of(&self, page: &DictRef<'_>) -> Option<u32> {
        self.page_numbers.get(&page.0.obj_id()?).copied()
    }

    /// 页面的显示尺寸（pt，已含旋转与裁剪框）。
    pub(crate) fn page_size(&self, index: usize) -> Option<(f32, f32)> {
        self.pdf
            .pages()
            .get(index)
            .map(|page| page.render_dimensions())
    }

    /// 解释第 `index` 页（从 0 起）：字形与图片摆放，见 [`PageScan`]。`want_pixels` 对每个图片摆放回答要不要解出像素
    /// （切片 7 第二部分的页面图片 OCR 用；返回 `false` 时不解码）。
    pub(crate) fn scan_page(
        &self,
        index: usize,
        want_pixels: &mut dyn FnMut(&ImagePlacement) -> bool,
    ) -> PageScan {
        let mut scan = PageScan::default();
        let Some(page) = self.pdf.pages().get(index) else {
            scan.failed = true;
            return scan;
        };
        let Some(stream) = page.page_stream() else {
            // 没有内容流的页：空白页，不算失败。
            return scan;
        };
        if stream.len() > MAX_STREAM_BYTES {
            scan.failed = true;
            return scan;
        }
        if self.form_depth_exceeded(page) {
            scan.failed = true;
            return scan;
        }
        let ops = match op_prefix(stream, MAX_PAGE_OPS) {
            Some(cut) => {
                scan.ops_truncated = true;
                &stream[..cut]
            }
            None => stream,
        };
        let (width, height) = page.render_dimensions();
        let cache = InterpreterCache::new();
        let mut context = Context::new(
            page.initial_transform(true).to_kurbo(),
            Rect::new(0.0, 0.0, f64::from(width), f64::from(height)),
            &cache,
            page.xref(),
            InterpreterSettings::default(),
        );
        let mut device = Collector {
            scan: &mut scan,
            last_run: None,
            want_pixels,
        };
        interpret(
            TypedIter::new(ops),
            page.resources(),
            &mut context,
            &mut device,
        );
        scan
    }

    /// 第 `index` 页按 `scale`（像素 / pt）渲染时的像素尺寸与实际用的比例（见 [`Document::render_page`]）。页面不存在或
    /// 尺寸为零时为 `None`。不渲染，给“没识别”的 `image` 块报尺寸用。
    pub(crate) fn render_size(&self, index: usize, scale: f32) -> Option<(u32, u32, f32)> {
        let (width, height) = self.page_size(index)?;
        let scale = render_scale(width, height, scale)?;
        // 与 hayro 一致：像素尺寸是页面尺寸乘比例后截断。
        let (w, h) = ((width * scale) as u32, (height * scale) as u32);
        (w > 0 && h > 0).then_some((w, h, scale))
    }

    /// 把第 `index` 页按 `scale`（像素 / pt）渲染成 RGB（白底）。超过 [`MAX_RENDER_PIXELS`] 或 65,535 像素边长时按比例缩小；
    /// 页面不存在或尺寸为零时为 `None`。返回实际用的比例（像素 / pt），给坐标换算用。渲染在本线程里做（D88 第 1 点）。
    pub(crate) fn render_page(&self, index: usize, scale: f32) -> Option<(RgbImage, f32)> {
        let page = self.pdf.pages().get(index)?;
        let (width, height) = page.render_dimensions();
        let scale = render_scale(width, height, scale)?;
        let settings = hayro::PixmapSettings {
            x_scale: scale,
            y_scale: scale,
            bg_color: hayro::vello_cpu::color::palette::css::WHITE,
        };
        let pixmap = hayro::render(
            page,
            &hayro::RenderCache::new(),
            &InterpreterSettings::default(),
            &hayro::RenderSettings::default(),
            &settings,
        );
        let (w, h) = (u32::from(pixmap.width()), u32::from(pixmap.height()));
        if w == 0 || h == 0 {
            return None;
        }
        // 白底不透明：预乘的 RGBA 就是 RGB。
        let rgba = pixmap.data_as_u8_slice();
        let mut rgb = Vec::with_capacity(rgba.len() / 4 * 3);
        for pixel in rgba.as_chunks::<4>().0 {
            rgb.extend_from_slice(&pixel[..3]);
        }
        RgbImage::from_raw(w, h, rgb).map(|image| (image, scale))
    }

    /// 这一页的 Form XObject 嵌套是否超过 [`MAX_FORM_DEPTH`]（环与走不完的图按超过处理）。
    fn form_depth_exceeded(&self, page: &Page<'_>) -> bool {
        let mut walk = self.form_depths.borrow_mut();
        let Some(resources) = page.raw().get::<Dict<'_>>("Resources").or_else(|| {
            // 继承的资源：hayro 已经并进 `page.resources()`，但它不给字典本身；按页面树往上找。
            let mut node = page.raw().get::<Dict<'_>>("Parent");
            let mut hops = 0;
            while let Some(parent) = node {
                if let Some(resources) = parent.get::<Dict<'_>>("Resources") {
                    return Some(resources);
                }
                hops += 1;
                if hops > 64 {
                    break;
                }
                node = parent.get::<Dict<'_>>("Parent");
            }
            None
        }) else {
            return false;
        };
        let mut stack = HashSet::new();
        walk.depth_of_resources(&resources, &mut stack) > MAX_FORM_DEPTH
    }
}

/// 渲染比例：超过 [`MAX_RENDER_PIXELS`] 或 65,535 像素边长时按比例缩小。尺寸或比例不是正数时为 `None`。
fn render_scale(width: f32, height: f32, scale: f32) -> Option<f32> {
    if !(width > 0.0 && height > 0.0 && scale > 0.0 && scale.is_finite()) {
        return None;
    }
    let mut scale = scale;
    let pixels = f64::from(width * scale) * f64::from(height * scale);
    if pixels > MAX_RENDER_PIXELS as f64 {
        scale *= (MAX_RENDER_PIXELS as f64 / pixels).sqrt() as f32;
    }
    let longest = width.max(height) * scale;
    if longest > f32::from(u16::MAX) {
        scale *= f32::from(u16::MAX) / longest;
    }
    Some(scale)
}

/// Info 字典的一个值。
pub(crate) enum InfoValue {
    /// 文本串的原始字节（解密后）。
    Text(Vec<u8>),
    /// 规范化的日期。
    Date(String),
}

/// 测试入口：[`op_prefix`]。
#[cfg(test)]
pub(crate) fn op_prefix_for_tests(stream: &[u8], max_ops: u64) -> Option<usize> {
    op_prefix(stream, max_ops)
}

/// 数内容流的操作数，超过 `max_ops` 时给出截断位置（第 `max_ops` 个操作符之后）；没超过时为 `None`。
fn op_prefix(stream: &[u8], max_ops: u64) -> Option<usize> {
    let base = stream.as_ptr() as usize;
    let mut iter = UntypedIter::new(stream);
    let mut count: u64 = 0;
    let mut cut = None;
    while let Some(instruction) = iter.next() {
        count += 1;
        if count == max_ops {
            let operator: &[u8] = instruction.operator;
            let at = operator.as_ptr() as usize;
            // 没转义的操作符借用流里的字节，位置可以直接算；否则按比例估。
            cut = if at >= base && at + operator.len() <= base + stream.len() {
                Some(at - base + operator.len())
            } else {
                None
            };
        } else if count > max_ops {
            return Some(cut.unwrap_or(stream.len() / 2));
        }
    }
    None
}

/// Form XObject 引用图的走法：按对象号缓存往下的层数；环与超过访问上限的按无穷深。
#[derive(Default)]
struct FormWalk {
    depth: HashMap<ObjectIdentifier, u32>,
    visited: usize,
}

impl FormWalk {
    fn depth_of_resources(
        &mut self,
        resources: &Dict<'_>,
        stack: &mut HashSet<ObjectIdentifier>,
    ) -> u32 {
        let Some(xobjects) = resources.get::<Dict<'_>>("XObject") else {
            return 0;
        };
        let mut deepest = 0;
        for key in xobjects.keys() {
            let Some(stream) = xobjects.get::<Stream<'_>>(&*key) else {
                continue;
            };
            let is_form = stream
                .dict()
                .get::<Name<'_>>("Subtype")
                .is_some_and(|name| &*name == b"Form");
            if !is_form {
                continue;
            }
            let depth = self.depth_of_form(&stream, stack);
            deepest = deepest.max(depth);
            if deepest > MAX_FORM_DEPTH {
                break;
            }
        }
        deepest
    }

    fn depth_of_form(&mut self, form: &Stream<'_>, stack: &mut HashSet<ObjectIdentifier>) -> u32 {
        let id = form.obj_id();
        if let Some(depth) = self.depth.get(&id) {
            return *depth;
        }
        self.visited += 1;
        if self.visited > MAX_FORM_WALK || !stack.insert(id) || stack.len() as u32 > MAX_FORM_DEPTH
        {
            return u32::MAX;
        }
        let inner = form
            .dict()
            .get::<Dict<'_>>("Resources")
            .map_or(0, |resources| self.depth_of_resources(&resources, stack));
        stack.remove(&id);
        let depth = inner.saturating_add(1);
        self.depth.insert(id, depth);
        depth
    }
}

// ---------------------------------------------------------------------------
// 页面解释：字形与图片
// ---------------------------------------------------------------------------

/// 一页的解释结果。不实现 `Debug`：字形文本是资料内容。
#[derive(Default)]
pub(crate) struct PageScan {
    /// 按内容流顺序的字形。
    pub(crate) glyphs: Vec<PageGlyph>,
    /// 图片在页面上的摆放（按内容流顺序）。
    pub(crate) images: Vec<ImagePlacement>,
    /// 操作数超过 [`MAX_PAGE_OPS`]，只解释了前一部分。
    pub(crate) ops_truncated: bool,
    /// 字形或图片数超过本页的收集上限，其余没收。
    pub(crate) truncated: bool,
    /// 这一页没能解释（内容流过大、Form XObject 嵌套过深、页面不存在）。
    pub(crate) failed: bool,
}

/// 一个字形。坐标是页面坐标（pt，左上角原点）。不实现 `Debug`。
#[derive(Clone)]
pub(crate) struct PageGlyph {
    /// Unicode 文本（连字可能是多个字符）；映射不出时为 `None`（调用方记为 U+FFFD）。
    pub(crate) text: Option<String>,
    /// 原点（基线上）的横坐标。
    pub(crate) x: f32,
    /// 基线的纵坐标。
    pub(crate) y: f32,
    /// 字号（字形 em 框在页面上的高度）。
    pub(crate) size: f32,
    /// 前进宽度（沿基线；字体没给时按半个字号估）。
    pub(crate) advance: f32,
    /// 基线不水平（旋转、竖排）。
    pub(crate) rotated: bool,
}

/// 一个图片摆放（D85 第 2 点的输入）。坐标是页面坐标（pt，左上角原点）的外接矩形。
pub(crate) struct ImagePlacement {
    /// 图片流的对象号（内联图片为 `None`）：同一个图片多页重复出现时据此只识别一次。
    pub(crate) object: Option<(u32, i32)>,
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) width: f32,
    pub(crate) height: f32,
    /// 图片自身的像素尺寸（声明值）。
    pub(crate) pixel_width: u32,
    pub(crate) pixel_height: u32,
    /// 模板（遮罩）图片：只有形状，没有颜色（扫描件常用 JBIG2 / CCITT 的模板图片；像素按“有墨为黑”解出）。
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) stencil: bool,
    /// 按 `want_pixels` 的要求解出的像素（灰度图转成 RGB）。
    pub(crate) pixels: Option<RgbImage>,
}

struct Collector<'s, 'w> {
    scan: &'s mut PageScan,
    /// 上一串字形的签名：“填充再描边”的文字模式会把同一串交两次，第二次丢掉。
    last_run: Option<RunSignature>,
    want_pixels: &'w mut dyn FnMut(&ImagePlacement) -> bool,
}

#[derive(PartialEq)]
struct RunSignature {
    len: usize,
    first: [f64; 6],
    last: [f64; 6],
    code: u32,
}

impl<'a> Device<'a> for Collector<'_, '_> {
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        let glyphs = run.glyphs();
        let (Some(first), Some(last)) = (glyphs.first(), glyphs.last()) else {
            return;
        };
        let signature = RunSignature {
            len: glyphs.len(),
            first: (props.transform * first.transform()).as_coeffs(),
            last: (props.transform * last.transform()).as_coeffs(),
            code: first.char_code(),
        };
        if self.last_run.as_ref() == Some(&signature) {
            return;
        }
        self.last_run = Some(signature);
        for glyph in glyphs {
            if self.scan.glyphs.len() >= MAX_PAGE_GLYPHS {
                self.scan.truncated = true;
                return;
            }
            let transform = props.transform * glyph.transform();
            let [a, b, c, d, e, f] = transform.as_coeffs();
            let x_scale = a.hypot(b);
            let size = (c.hypot(d) * UNITS_PER_EM) as f32;
            let advance_units = match &**glyph {
                hayro_interpret::font::Glyph::Outline(outline) => outline.advance_width(),
                hayro_interpret::font::Glyph::Type3(type3) => type3.advance_width(),
            };
            let advance = advance_units
                .filter(|units| units.is_finite() && *units > 0.0)
                .map_or(size * 0.5, |units| (f64::from(units) * x_scale) as f32);
            let text = glyph.as_unicode().map(|value| match value {
                BfString::Char(c) => c.to_string(),
                BfString::String(s) => s,
            });
            let rotated = b.abs() > a.abs() * 0.05 + 1e-9;
            if !(e.is_finite() && f.is_finite() && size.is_finite()) {
                continue;
            }
            self.scan.glyphs.push(PageGlyph {
                text,
                x: e as f32,
                y: f as f32,
                size: size.abs(),
                advance: advance.abs(),
                rotated,
            });
        }
    }

    fn draw_image(&mut self, image: Image<'a, '_>, props: ImageDrawProps<'a>) {
        if self.scan.images.len() >= MAX_PAGE_IMAGES {
            self.scan.truncated = true;
            return;
        }
        // 变换把图片的像素空间（宽 × 高，原点在左上）映到设备空间。
        let (pixel_w, pixel_h) = (f64::from(image.width()), f64::from(image.height()));
        let corners = [
            props.transform * Point::new(0.0, 0.0),
            props.transform * Point::new(pixel_w, 0.0),
            props.transform * Point::new(0.0, pixel_h),
            props.transform * Point::new(pixel_w, pixel_h),
        ];
        let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for corner in corners {
            x0 = x0.min(corner.x);
            y0 = y0.min(corner.y);
            x1 = x1.max(corner.x);
            y1 = y1.max(corner.y);
        }
        if !(x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite()) {
            return;
        }
        let (stream, stencil) = match &image {
            Image::Stencil(stencil) => (stencil.stream(), true),
            Image::Raster(raster) => (raster.stream(), false),
        };
        let object = stream
            .dict()
            .obj_id()
            .map(|id| (id.obj_number, id.gen_number));
        let mut placement = ImagePlacement {
            object,
            x: x0 as f32,
            y: y0 as f32,
            width: (x1 - x0) as f32,
            height: (y1 - y0) as f32,
            pixel_width: image.width(),
            pixel_height: image.height(),
            stencil,
            pixels: None,
        };
        if (self.want_pixels)(&placement) {
            placement.pixels = decode_pixels(&image);
        }
        self.scan.images.push(placement);
    }
}

/// 解出图片像素（RGB；灰度与模板按灰度扩成三通道，模板的“有墨”为黑）。解不出时为 `None`。
fn decode_pixels(image: &Image<'_, '_>) -> Option<RgbImage> {
    let mut out = None;
    match image {
        Image::Raster(raster) => raster.with_rgba(
            |data, _alpha| {
                out = match data {
                    ImageData::Rgb(rgb) => RgbImage::from_raw(rgb.width, rgb.height, rgb.data),
                    ImageData::Luma(luma) => gray_to_rgb(luma.width, luma.height, &luma.data),
                };
            },
            None,
        ),
        Image::Stencil(stencil) => stencil.with_stencil(
            |luma, _paint| {
                let inverted: Vec<u8> = luma.data.iter().map(|v| 255 - v).collect();
                out = gray_to_rgb(luma.width, luma.height, &inverted);
            },
            None,
        ),
    }
    out
}

fn gray_to_rgb(width: u32, height: u32, gray: &[u8]) -> Option<RgbImage> {
    let mut rgb = Vec::with_capacity(gray.len() * 3);
    for value in gray {
        rgb.extend_from_slice(&[*value, *value, *value]);
    }
    RgbImage::from_raw(width, height, rgb)
}

// ---------------------------------------------------------------------------
// 与引擎无关的对象视图
// ---------------------------------------------------------------------------

/// 一个 PDF 对象（取值时已解引用）。不实现 `Debug`：字符串与流是资料内容。
pub(crate) enum Value<'d> {
    Null,
    Bool(bool),
    Int(i64),
    Real(f64),
    /// 名字（按 UTF-8 有损解码）。
    Name(String),
    /// 字符串的原始字节（解密后；文本串的编码由调用方解）。
    Str(Vec<u8>),
    Array(ArrayRef<'d>),
    Dict(DictRef<'d>),
    Stream(StreamRef<'d>),
}

fn value_of(object: Object<'_>) -> Value<'_> {
    match object {
        Object::Null(_) => Value::Null,
        Object::Boolean(value) => Value::Bool(value),
        Object::Number(number) => {
            let real = number.as_f64();
            if real.fract() == 0.0 && real.abs() < 9.0e15 {
                Value::Int(number.as_i64())
            } else {
                Value::Real(real)
            }
        }
        Object::String(string) => Value::Str(string.as_bytes().to_vec()),
        Object::Name(name) => Value::Name(String::from_utf8_lossy(&name).into_owned()),
        Object::Dict(dict) => Value::Dict(DictRef(dict)),
        Object::Array(array) => Value::Array(ArrayRef(array)),
        Object::Stream(stream) => Value::Stream(StreamRef(stream)),
    }
}

/// 字典的只读视图。
#[derive(Clone)]
pub(crate) struct DictRef<'d>(Dict<'d>);

impl<'d> DictRef<'d> {
    /// 取一个键（解引用）。
    pub(crate) fn get(&self, key: &str) -> Option<Value<'d>> {
        self.0.get::<Object<'d>>(key).map(value_of)
    }

    /// 子字典（值是流时取流的字典）。
    pub(crate) fn dict(&self, key: &str) -> Option<DictRef<'d>> {
        match self.get(key)? {
            Value::Dict(dict) => Some(dict),
            Value::Stream(stream) => Some(stream.dict()),
            _ => None,
        }
    }

    pub(crate) fn array(&self, key: &str) -> Option<ArrayRef<'d>> {
        self.0.get::<Array<'d>>(key).map(ArrayRef)
    }

    pub(crate) fn stream(&self, key: &str) -> Option<StreamRef<'d>> {
        self.0.get::<Stream<'d>>(key).map(StreamRef)
    }

    pub(crate) fn name(&self, key: &str) -> Option<String> {
        self.0
            .get::<Name<'d>>(key)
            .map(|name| String::from_utf8_lossy(&name).into_owned())
    }

    /// 字符串的原始字节。
    pub(crate) fn string(&self, key: &str) -> Option<Vec<u8>> {
        self.0
            .get::<PdfString<'d>>(key)
            .map(|string| string.as_bytes().to_vec())
    }

    pub(crate) fn int(&self, key: &str) -> Option<i64> {
        match self.get(key)? {
            Value::Int(value) => Some(value),
            Value::Real(value) if value.is_finite() => Some(value as i64),
            _ => None,
        }
    }

    pub(crate) fn contains(&self, key: &str) -> bool {
        self.0.contains_key(key)
    }

    /// 全部键名（按 UTF-8 有损解码，按字节序）。
    pub(crate) fn keys(&self) -> Vec<String> {
        let mut keys: Vec<Vec<u8>> = self.0.keys().map(|key| key.to_vec()).collect();
        keys.sort();
        keys.into_iter()
            .map(|key| String::from_utf8_lossy(&key).into_owned())
            .collect()
    }

    /// 间接对象的对象号（直接字典为 `None`）：防环用。
    /// 字典的身份（防环、去重用）：所在间接对象的编号加字典本身的字节。直接写在别的对象里的字典沿用外层对象的编号，
    /// 所以还要看字节；同一对象里内容完全相同的两个字典算同一个。
    pub(crate) fn identity(&self) -> u64 {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.0
            .obj_id()
            .map(|id| (id.obj_number, id.gen_number))
            .hash(&mut hasher);
        self.0.data().hash(&mut hasher);
        hasher.finish()
    }
}

/// 数组的只读视图。
#[derive(Clone)]
pub(crate) struct ArrayRef<'d>(Array<'d>);

impl<'d> ArrayRef<'d> {
    /// 逐项（解引用）。
    pub(crate) fn iter(&self) -> impl Iterator<Item = Value<'d>> + 'd {
        self.0.iter::<Object<'d>>().map(value_of)
    }
}

/// 流的只读视图。
#[derive(Clone)]
pub(crate) struct StreamRef<'d>(Stream<'d>);

impl<'d> StreamRef<'d> {
    pub(crate) fn dict(&self) -> DictRef<'d> {
        DictRef(self.0.dict().clone())
    }

    /// 解压（与解密）后的内容；解不出或超过 [`MAX_STREAM_BYTES`] 时为 `Err`，后者带解出的长度。
    pub(crate) fn decoded(&self) -> Result<Vec<u8>, StreamError> {
        match self.0.decoded() {
            Ok(data) if data.len() > MAX_STREAM_BYTES => Err(StreamError::TooLarge),
            Ok(data) => Ok(data.into_owned()),
            Err(_) => Err(StreamError::Undecodable),
        }
    }

    pub(crate) fn id(&self) -> (u32, i32) {
        let id = self.0.obj_id();
        (id.obj_number, id.gen_number)
    }
}

/// 解流失败的原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StreamError {
    Undecodable,
    TooLarge,
}
