//! `clairmap.visio`：vsdx（ADR-0036 D66 第 6 点）。
//!
//! 处理一个 Visio 2013+ 绘图（`visio/document.xml` 与 `visio/pages/`）：页面清单作为 `heading` 块，形状里的文本作为
//! `paragraph` 块（定位带页号 `page`），隐藏图层或隐藏形状标 `hidden`。老版 `.vsd` 是 OLE 复合文档，本版不支持
//! （`unsupported`，见 [`super::subtype::OleSubtype::Vsd`]）。
//!
//! # 映射
//!
//! 1. `visio/pages/pages.xml`：`Page` 元素的 `Name`（缺省 `NameU`，再缺省 `Page N`）是页名，按出现顺序从 1 编号；
//!    `Rel` 的 `r:id` 经 `visio/pages/_rels/pages.xml.rels` 找到该页的 `pageN.xml`（没有关系表时退回 `pageN.xml`）；
//! 2. `pageN.xml`：每个 `Shape` 的 `<Text>`（含子元素与 `<cp>`/`<pp>` 之间的文字）是一个 `paragraph`，按出现顺序；
//!    `Visible="0"`（属性或形状的 `<Cell N="Visible" V="0"/>`）或所在图层不可见的形状标 `hidden`（[`HiddenReason::Other`]）；
//! 3. `docProps/core.xml` 与 `docProps/app.xml` 的叶子元素各一个 `metadata`（名字带 `core.` / `app.` 前缀）；
//! 4. `visio/media/` 下的图片（按扩展名）与其余文件分别以 `embedded_image` / `embedded_object` 回传为子文件，
//!    `visio/embeddings/` 下的一律 `embedded_object`；
//! 5. 形状的 `Hyperlink` 的 `Address` 进 `external_refs`（PRS-005：只记录，绝不访问）；
//! 6. 形状里的 `ForeignData` 图片（`<Rel r:id>` 经该页的 `_rels/pageN.xml.rels` 指向 `visio/media/` 下的图片）：每个
//!    一个 `image` 占位块，定位带页号与图片部件名，`child_sha256` 指向回传的图片子文件，隐藏形状里的标 `hidden`
//!    （ADR-0037 D78 第 2 点，切片 6；子文件没回传时省略哈希）。占位块在子文件发完之后发出（要等哈希）。
//!
//! # 安全
//!
//! - 成员名与部件名是不可信文本：只做 ZIP 内的条目查找，从不当作文件系统路径；
//! - XML 用 `quick-xml` 的事件读取，不展开自定义实体、不读外部 DTD（红线 3）；层级用显式栈，不递归；
//! - 单个 XML 部件至多 [`XML_PART_MAX_BYTES`]（超过就不读，标 `partial_failure`）；整个 ZIP 走可寻址输入的取数配额；
//! - 子文件的发送与限额由 [`ChildSink`] 管（流式读成员，缓冲与成员大小无关）。

use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek};

use clairmap_contracts::ir::{
    BlockKind, ChildRelation, HiddenReason, Locator, NameEncoding, QualityFlag,
};
use clairmap_contracts::worker::{DoneStats, DoneStatus, WireExternalRef};
use quick_xml::Reader;
use quick_xml::events::Event;
use zip::ZipArchive;

use crate::frame::{ConnError, IrSink};
use crate::kinds::text::blocks::{BlockEmitter, BlockSpec};

use super::emit::{ChildOutcome, ChildSink, ChildSpec};
use super::input::{BlockSource, SeekableInput};
use super::{Outcome, ParserContext};

/// 单个 XML 部件读进内存的上限（字节）。
pub(crate) const XML_PART_MAX_BYTES: usize = 64 << 20;

/// 每个绘图至多记录的形状图片（畸形文件的上限；超出的不发占位块）。
const MAX_SHAPE_IMAGES: usize = 10_000;

/// 一个形状图片：页号、图片部件名、是否在隐藏形状里。
struct ShapeImage {
    page: u32,
    entry: String,
    hidden: bool,
}

/// 解析一个 vsdx（ZIP 容器）。见模块文档。
pub(crate) fn parse<S, Sink, Children>(
    source: &mut SeekableInput<S>,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    children: &mut Children,
    _context: &ParserContext<'_>,
) -> Result<Outcome, ConnError>
where
    S: BlockSource,
    Sink: IrSink,
    Children: ChildSink,
{
    let mut quality = Vec::new();
    let mut refs = Vec::new();
    let mut images: Vec<ShapeImage> = Vec::new();
    let mut archive = match ZipArchive::new(&mut *source) {
        Ok(archive) => archive,
        Err(_) => {
            // 不是 ZIP 或中央目录读不出来：没有可列的页面
            push_flag(&mut quality, QualityFlag::PartialFailure);
            if source.quota_exhausted() {
                push_flag(&mut quality, QualityFlag::Truncated);
            }
            return Ok(outcome(quality, emitter));
        }
    };
    // 1. 文档属性（可选部件；没有不算失败）
    for (part, prefix) in [("docProps/core.xml", "core"), ("docProps/app.xml", "app")] {
        if let Some(text) = read_part(&mut archive, part, &mut quality) {
            emit_doc_props(&text, prefix, emitter, sink, &mut quality)?;
        }
    }
    // 2. 页面清单
    if let Some(pages_text) = read_part(&mut archive, "visio/pages/pages.xml", &mut quality) {
        let pages = parse_pages(&pages_text, &mut quality);
        let rels = read_part(
            &mut archive,
            "visio/pages/_rels/pages.xml.rels",
            &mut quality,
        )
        .map(|text| parse_rels(&text))
        .unwrap_or_default();
        let mut page_number = 0_u32;
        for page in &pages {
            page_number = page_number.saturating_add(1);
            emit_heading(emitter, sink, page_number, &page.name)?;
            let target = match page.rel_id.as_deref().and_then(|id| rels.get(id)) {
                Some(target) => resolve_part("visio/pages", target),
                None => format!("visio/pages/page{page_number}.xml"),
            };
            match read_part(&mut archive, &target, &mut quality) {
                Some(text) => {
                    let foreign =
                        parse_page(&text, page_number, emitter, sink, &mut refs, &mut quality)?;
                    if !foreign.is_empty() {
                        page_images(
                            &mut archive,
                            &target,
                            page_number,
                            foreign,
                            &mut images,
                            &mut quality,
                        );
                    }
                }
                None => push_flag(&mut quality, QualityFlag::PartialFailure),
            }
            if emitter.stopped() {
                break;
            }
        }
    } else {
        push_flag(&mut quality, QualityFlag::PartialFailure);
    }
    // 3. 嵌入图片与对象
    let sent = emit_children(&mut archive, children, &mut quality)?;
    // 4. 形状图片的占位块（切片 6）
    for image in &images {
        if emitter.stopped() {
            break;
        }
        let locator = Locator {
            page: Some(image.page),
            member: Some(image.entry.clone()),
            ..Locator::default()
        };
        let mut spec = BlockSpec::new(
            BlockKind::Image {
                width: None,
                height: None,
                ocr: None,
                ocr_profile: None,
                child_sha256: sent
                    .get(&image.entry)
                    .map(|digest| crate::input::hex(digest)),
                ocr_key: None,
                ocr_cached: false,
            },
            String::new(),
            locator,
        );
        spec.hidden = image.hidden.then_some(HiddenReason::Other);
        emitter.emit(sink, spec)?;
    }
    // 5. 外部引用（只记录）
    if !refs.is_empty() {
        emitter.refs(sink, refs)?;
    }
    Ok(outcome(quality, emitter))
}

fn outcome(quality: Vec<QualityFlag>, emitter: &BlockEmitter<'_, impl IrSink>) -> Outcome {
    let mut quality = quality;
    for flag in emitter.quality() {
        push_flag(&mut quality, flag);
    }
    Outcome {
        status: DoneStatus::Ok,
        redirect_to: None,
        quality,
        stats: DoneStats::default(),
        password_index: None,
    }
}

/// 读一个 XML 部件（ZIP 内条目）：不存在、加密、超过上限或读失败都返回 `None` 并标 `partial_failure`。
fn read_part<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    name: &str,
    quality: &mut Vec<QualityFlag>,
) -> Option<String> {
    let file = match archive.by_name(name) {
        Ok(file) => file,
        Err(_) => return None,
    };
    if file.encrypted() {
        push_flag(quality, QualityFlag::PartialFailure);
        return None;
    }
    if file.size() > XML_PART_MAX_BYTES as u64 {
        push_flag(quality, QualityFlag::PartialFailure);
        return None;
    }
    let mut bytes = Vec::new();
    let mut limited = file.take(XML_PART_MAX_BYTES as u64 + 1);
    if limited.read_to_end(&mut bytes).is_err() || bytes.len() > XML_PART_MAX_BYTES {
        push_flag(quality, QualityFlag::PartialFailure);
        return None;
    }
    Some(decode_xml(&bytes, quality))
}

/// 部件按 XML 解码：UTF-8（可带 BOM），兼容 UTF-16 BOM；不合法字节有损解并标 `partial_failure`。
fn decode_xml(bytes: &[u8], quality: &mut Vec<QualityFlag>) -> String {
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        let encoding = if bytes[0] == 0xFF {
            clairmap_contracts::ir::TextEncoding::Utf16Le
        } else {
            clairmap_contracts::ir::TextEncoding::Utf16Be
        };
        let decoded = crate::kinds::text::encoding::decode_all(bytes, encoding);
        if decoded.invalid {
            push_flag(quality, QualityFlag::PartialFailure);
        }
        return decoded.text;
    }
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => {
            push_flag(quality, QualityFlag::PartialFailure);
            String::from_utf8_lossy(bytes).into_owned()
        }
    }
}

/// `pages.xml` 的页面清单：名字与关系 id，按出现顺序。
struct PageInfo {
    name: String,
    rel_id: Option<String>,
}

fn parse_pages(text: &str, quality: &mut Vec<QualityFlag>) -> Vec<PageInfo> {
    let mut reader = Reader::from_str(text);
    configure(&mut reader);
    let mut stack: Vec<String> = Vec::new();
    let mut pages = Vec::new();
    let mut current: Option<PageInfo> = None;
    let mut index = 0_usize;
    loop {
        let event = match reader.read_event() {
            Ok(event) => event,
            Err(_) => {
                push_flag(quality, QualityFlag::PartialFailure);
                break;
            }
        };
        match event {
            Event::Start(start) => {
                let name = local_name(start.name().as_ref());
                if name == "Page" {
                    let attrs = attributes(&start).unwrap_or_default();
                    current = Some(page_info(&attrs, index));
                    index = index.saturating_add(1);
                } else if name == "Rel"
                    && let (Some(info), Some(attrs)) = (current.as_mut(), attributes(&start))
                    && info.rel_id.is_none()
                {
                    info.rel_id = attr_value(&attrs, "id").map(str::to_owned);
                }
                stack.push(name);
            }
            Event::Empty(empty) => {
                let name = local_name(empty.name().as_ref());
                let attrs = attributes(&empty).unwrap_or_default();
                if name == "Page" {
                    pages.push(page_info(&attrs, index));
                    index = index.saturating_add(1);
                } else if name == "Rel"
                    && let Some(info) = current.as_mut()
                    && info.rel_id.is_none()
                {
                    info.rel_id = attr_value(&attrs, "id").map(str::to_owned);
                }
            }
            Event::End(_) => {
                if stack.pop().as_deref() == Some("Page")
                    && let Some(info) = current.take()
                {
                    pages.push(info);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !stack.is_empty() {
        push_flag(quality, QualityFlag::PartialFailure);
    }
    pages
}

fn page_info(attrs: &[(String, String)], index: usize) -> PageInfo {
    let name = attr_value(attrs, "Name")
        .or_else(|| attr_value(attrs, "NameU"))
        .or_else(|| attr_value(attrs, "ID"))
        .map(str::to_owned)
        .unwrap_or_else(|| format!("Page {}", index + 1));
    PageInfo { name, rel_id: None }
}

/// `pages.xml.rels`：关系 id → 目标部件名。
fn parse_rels(text: &str) -> HashMap<String, String> {
    let mut reader = Reader::from_str(text);
    configure(&mut reader);
    let mut rels = HashMap::new();
    while let Ok(event) = reader.read_event() {
        match event {
            Event::Start(start) => {
                if local_name(start.name().as_ref()) == "Relationship" {
                    record_rel(&start, &mut rels);
                }
            }
            Event::Empty(empty) => {
                if local_name(empty.name().as_ref()) == "Relationship" {
                    record_rel(&empty, &mut rels);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    rels
}

fn record_rel(start: &quick_xml::events::BytesStart<'_>, rels: &mut HashMap<String, String>) {
    let Some(attrs) = attributes(start) else {
        return;
    };
    if let (Some(id), Some(target)) = (attr_value(&attrs, "Id"), attr_value(&attrs, "Target")) {
        // 目标可能写成 `/visio/pages/page1.xml` 或相对 `visio/pages/` 的路径；由调用方按基准目录解析
        rels.insert(id.to_owned(), target.to_owned());
    }
}

/// 该页 `ForeignData` 引用的图片：经页面关系表把关系 id 解析成部件名，只留 `visio/media/` 下的图片。
fn page_images<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    page_part: &str,
    page: u32,
    foreign: Vec<(String, bool)>,
    images: &mut Vec<ShapeImage>,
    quality: &mut Vec<QualityFlag>,
) {
    let (dir, file) = match page_part.rsplit_once('/') {
        Some((dir, file)) => (dir, file),
        None => ("", page_part),
    };
    let rels_part = if dir.is_empty() {
        format!("_rels/{file}.rels")
    } else {
        format!("{dir}/_rels/{file}.rels")
    };
    let Some(rels) = read_part(archive, &rels_part, quality).map(|text| parse_rels(&text)) else {
        // 页面引用了外部数据却没有关系表：占位块挂不上
        push_flag(quality, QualityFlag::PartialFailure);
        return;
    };
    for (id, hidden) in foreign {
        if images.len() >= MAX_SHAPE_IMAGES {
            break;
        }
        let Some(target) = rels.get(&id) else {
            continue;
        };
        let entry = resolve_part(dir, target);
        let lower = entry.to_ascii_lowercase();
        if lower.starts_with("visio/media/") && is_image(&lower) {
            images.push(ShapeImage {
                page,
                entry,
                hidden,
            });
        }
    }
}

/// `pageN.xml`：每个形状的文本一个 `paragraph`；隐藏图层或隐藏形状标 `hidden`；超链接进外部引用。
///
/// 返回形状里 `ForeignData` 的关系 id（与所在形状是否隐藏），由调用方解析成图片部件。
fn parse_page<Sink: IrSink>(
    text: &str,
    page: u32,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    refs: &mut Vec<WireExternalRef>,
    quality: &mut Vec<QualityFlag>,
) -> Result<Vec<(String, bool)>, ConnError> {
    let mut foreign: Vec<(String, bool)> = Vec::new();
    let hidden_layers = hidden_layers(text);
    let mut reader = Reader::from_str(text);
    configure(&mut reader);
    let mut stack: Vec<String> = Vec::new();
    // 每一层 Shape 的隐藏状态（组形状的隐藏传给子形状）
    let mut shapes: Vec<bool> = Vec::new();
    let mut text_buffer: Option<(String, Option<HiddenReason>)> = None;
    loop {
        let event = match reader.read_event() {
            Ok(event) => event,
            Err(_) => {
                push_flag(quality, QualityFlag::PartialFailure);
                break;
            }
        };
        match event {
            Event::Start(start) => {
                let name = local_name(start.name().as_ref());
                let attrs = attributes(&start);
                note_foreign(&name, attrs.as_deref(), &stack, &shapes, &mut foreign);
                handle_page_element(
                    &name,
                    attrs.as_deref(),
                    false,
                    &hidden_layers,
                    &stack,
                    &mut shapes,
                    &mut text_buffer,
                    refs,
                );
                stack.push(name);
            }
            Event::Empty(empty) => {
                let name = local_name(empty.name().as_ref());
                let attrs = attributes(&empty);
                note_foreign(&name, attrs.as_deref(), &stack, &shapes, &mut foreign);
                handle_page_element(
                    &name,
                    attrs.as_deref(),
                    true,
                    &hidden_layers,
                    &stack,
                    &mut shapes,
                    &mut text_buffer,
                    refs,
                );
            }
            Event::End(_) => {
                let Some(name) = stack.pop() else {
                    push_flag(quality, QualityFlag::PartialFailure);
                    break;
                };
                if name == "Shape" {
                    shapes.pop();
                } else if name == "Text"
                    && let Some((text, hidden)) = text_buffer.take()
                {
                    let text = text.trim();
                    if !text.is_empty() {
                        let locator = Locator {
                            page: Some(page),
                            ..Locator::default()
                        };
                        let mut spec =
                            BlockSpec::new(BlockKind::Paragraph, text.to_owned(), locator);
                        spec.hidden = hidden;
                        emitter.emit(sink, spec)?;
                    }
                }
            }
            Event::Text(t) => {
                if let Some((buffer, _)) = text_buffer.as_mut() {
                    if let Some(text) = decode_xml_text(t.as_ref()) {
                        buffer.push_str(&text);
                    } else {
                        push_flag(quality, QualityFlag::PartialFailure);
                    }
                }
            }
            Event::CData(c) => {
                if let Some((buffer, _)) = text_buffer.as_mut() {
                    buffer.push_str(&String::from_utf8_lossy(c.as_ref()));
                }
            }
            Event::GeneralRef(reference) => {
                if let Some((buffer, _)) = text_buffer.as_mut() {
                    let name: &[u8] = reference.as_ref();
                    buffer.push('&');
                    buffer.push_str(&String::from_utf8_lossy(name));
                    buffer.push(';');
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !stack.is_empty() {
        push_flag(quality, QualityFlag::PartialFailure);
    }
    Ok(foreign)
}

/// `<ForeignData><Rel r:id="…"/></ForeignData>`：记下关系 id 与所在形状是否隐藏。
fn note_foreign(
    name: &str,
    attrs: Option<&[(String, String)]>,
    stack: &[String],
    shapes: &[bool],
    foreign: &mut Vec<(String, bool)>,
) {
    if name == "Rel"
        && foreign.len() < MAX_SHAPE_IMAGES
        && stack.last().is_some_and(|parent| parent == "ForeignData")
        && let Some(id) = attrs.and_then(|attrs| attr_value(attrs, "id"))
    {
        let id = id.trim();
        if !id.is_empty() {
            foreign.push((id.to_owned(), shapes.last().copied().unwrap_or(false)));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_page_element(
    name: &str,
    attrs: Option<&[(String, String)]>,
    is_empty: bool,
    hidden_layers: &HashSet<String>,
    stack: &[String],
    shapes: &mut Vec<bool>,
    text_buffer: &mut Option<(String, Option<HiddenReason>)>,
    refs: &mut Vec<WireExternalRef>,
) {
    match name {
        "Shape" => {
            let parent_hidden = shapes.last().copied().unwrap_or(false);
            let mut hidden = parent_hidden;
            if let Some(attrs) = attrs
                && (attr_is_false(attrs, "Visible") || on_hidden_layer(attrs, hidden_layers))
            {
                hidden = true;
            }
            if !is_empty {
                shapes.push(hidden);
            }
        }
        "Cell" => {
            // `<Cell N="Visible" V="0"/>` 是形状的隐藏标记；只认直接挂在 Shape 下的
            if stack.last().is_some_and(|name| name == "Shape")
                && let Some(attrs) = attrs
                && attr_value(attrs, "N") == Some("Visible")
                && attr_is_false(attrs, "V")
                && let Some(hidden) = shapes.last_mut()
            {
                *hidden = true;
            }
        }
        "Text" => {
            let hidden = shapes.last().copied().unwrap_or(false);
            *text_buffer = Some((String::new(), hidden.then_some(HiddenReason::Other)));
        }
        "Hyperlink" => {
            if let Some(attrs) = attrs
                && let Some(address) = attr_value(attrs, "Address")
                && let Some(kind) = external_kind(address)
            {
                refs.push(WireExternalRef {
                    kind,
                    target: address.to_owned(),
                    block: None,
                });
            }
        }
        _ => {}
    }
}

/// 每一页里 Layer 元素声明的隐藏图层（按 `Index`；没有 Index 时按出现顺序从 0 起）。
fn hidden_layers(text: &str) -> HashSet<String> {
    let mut reader = Reader::from_str(text);
    configure(&mut reader);
    let mut hidden = HashSet::new();
    let mut order = 0_usize;
    let mut current: Option<(String, bool)> = None;
    while let Ok(event) = reader.read_event() {
        match event {
            Event::Start(start) => {
                let name = local_name(start.name().as_ref());
                let attrs = attributes(&start).unwrap_or_default();
                if name == "Layer" {
                    let index = attr_value(&attrs, "Index")
                        .map(str::to_owned)
                        .unwrap_or_else(|| order.to_string());
                    order = order.saturating_add(1);
                    current = Some((index, attr_is_false(&attrs, "Visible")));
                } else if name == "Cell"
                    && attr_value(&attrs, "N") == Some("Visible")
                    && attr_is_false(&attrs, "V")
                    && let Some((_, visible)) = current.as_mut()
                {
                    *visible = true;
                }
            }
            Event::Empty(empty) => {
                let name = local_name(empty.name().as_ref());
                let attrs = attributes(&empty).unwrap_or_default();
                if name == "Layer" {
                    let index = attr_value(&attrs, "Index")
                        .map(str::to_owned)
                        .unwrap_or_else(|| order.to_string());
                    order = order.saturating_add(1);
                    if attr_is_false(&attrs, "Visible") {
                        hidden.insert(index);
                    }
                } else if name == "Cell"
                    && attr_value(&attrs, "N") == Some("Visible")
                    && attr_is_false(&attrs, "V")
                    && let Some((_, visible)) = current.as_mut()
                {
                    *visible = true;
                }
            }
            Event::End(end) => {
                // 图层可以在 `<Cell N="Visible" .../>` 之后才结束，所以只在 Layer 自己的结束标签上结算
                if local_name(end.name().as_ref()) == "Layer"
                    && let Some((index, is_hidden)) = current.take()
                    && is_hidden
                {
                    hidden.insert(index);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    hidden
}

/// `Visible="0"` / `"false"`（大小写不敏感）。
fn attr_is_false(attrs: &[(String, String)], name: &str) -> bool {
    attr_value(attrs, name).is_some_and(|value| {
        let value = value.trim();
        value == "0" || value.eq_ignore_ascii_case("false")
    })
}

/// `LayerMember` 引用了隐藏图层。
fn on_hidden_layer(attrs: &[(String, String)], hidden: &HashSet<String>) -> bool {
    attr_value(attrs, "LayerMember").is_some_and(|members| {
        members
            .split(|ch: char| ch == ';' || ch == ',' || ch.is_ascii_whitespace())
            .any(|member| hidden.contains(member))
    })
}

/// 外部地址：远程协议的 `Hyperlink`，UNC 的 `UncPath`，其余非空地址记 `Other`。
fn external_kind(target: &str) -> Option<clairmap_contracts::ir::ExternalRefKind> {
    use clairmap_contracts::ir::ExternalRefKind;
    let trimmed = target.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("ftp://")
    {
        Some(ExternalRefKind::Hyperlink)
    } else if trimmed.starts_with("\\\\") {
        Some(ExternalRefKind::UncPath)
    } else {
        Some(ExternalRefKind::Other)
    }
}

/// `docProps` 的叶子元素：`<prefix>.<名字>` 一个 `metadata`。
fn emit_doc_props<Sink: IrSink>(
    text: &str,
    prefix: &str,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    quality: &mut Vec<QualityFlag>,
) -> Result<(), ConnError> {
    let mut reader = Reader::from_str(text);
    configure(&mut reader);
    let mut stack: Vec<(String, String)> = Vec::new();
    loop {
        let event = match reader.read_event() {
            Ok(event) => event,
            Err(_) => {
                push_flag(quality, QualityFlag::PartialFailure);
                break;
            }
        };
        match event {
            Event::Start(start) => {
                stack.push((local_name(start.name().as_ref()), String::new()));
            }
            Event::Empty(_) => {}
            Event::Text(t) => {
                if let Some((_, buffer)) = stack.last_mut()
                    && let Some(text) = decode_xml_text(t.as_ref())
                {
                    buffer.push_str(&text);
                }
            }
            Event::CData(c) => {
                if let Some((_, buffer)) = stack.last_mut() {
                    buffer.push_str(&String::from_utf8_lossy(c.as_ref()));
                }
            }
            Event::End(_) => {
                let Some((name, text)) = stack.pop() else {
                    push_flag(quality, QualityFlag::PartialFailure);
                    break;
                };
                let text = text.trim();
                if !text.is_empty() {
                    let spec = BlockSpec::new(
                        BlockKind::Metadata {
                            name: format!("{prefix}.{name}"),
                        },
                        text.to_owned(),
                        Locator::default(),
                    );
                    emitter.emit(sink, spec)?;
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(())
}

/// `visio/media/` 与 `visio/embeddings/` 下的文件回传为子文件；返回回传了内容的条目名 → SHA-256。
fn emit_children<R: Read + Seek, Children: ChildSink>(
    archive: &mut ZipArchive<R>,
    children: &mut Children,
    quality: &mut Vec<QualityFlag>,
) -> Result<HashMap<String, [u8; 32]>, ConnError> {
    let mut sent = HashMap::new();
    let count = archive.len();
    for index in 0..count {
        let mut file = match archive.by_index(index) {
            Ok(file) => file,
            Err(_) => {
                push_flag(quality, QualityFlag::PartialFailure);
                continue;
            }
        };
        if file.is_dir() {
            continue;
        }
        let (name, name_raw, name_encoding) = child_name(&file);
        let lower = name.to_ascii_lowercase();
        let relation = if lower.starts_with("visio/media/") {
            if is_image(&lower) {
                ChildRelation::EmbeddedImage
            } else {
                ChildRelation::EmbeddedObject
            }
        } else if lower.starts_with("visio/embeddings/") {
            ChildRelation::EmbeddedObject
        } else {
            continue;
        };
        if file.encrypted() {
            push_flag(quality, QualityFlag::PartialFailure);
            continue;
        }
        let spec = ChildSpec {
            name,
            name_raw,
            name_encoding,
            relation,
            modified: file.last_modified().and_then(dos_to_unix_ms),
            size: file.size(),
        };
        let entry = spec.name.clone();
        if let ChildOutcome::Sent(child) = children.emit(spec, &mut file)? {
            sent.insert(entry, child.sha256);
        }
    }
    Ok(sent)
}

/// ZIP 条目名：严格 UTF-8 就是展示形式；否则按 CP437 解码，并带上无损原始字节（D64）。
fn child_name<R: Read + ?Sized>(
    file: &zip::read::ZipFile<'_, R>,
) -> (String, Option<Vec<u8>>, Option<NameEncoding>) {
    let raw = file.name_raw();
    match std::str::from_utf8(raw) {
        Ok(name) => (name.to_owned(), None, None),
        Err(_) => {
            let decoded = file
                .name()
                .map(|name| name.into_owned())
                .unwrap_or_default();
            (decoded, Some(raw.to_vec()), Some(NameEncoding::Cp437))
        }
    }
}

fn is_image(lower: &str) -> bool {
    let extension = lower.rsplit('.').next().unwrap_or("");
    matches!(
        extension,
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "tif" | "tiff" | "webp" | "emf" | "wmf" | "svg"
    )
}

/// DOS 日期时间 → Unix 毫秒（ZIP 的修改时间；只作展示）。
fn dos_to_unix_ms(datetime: zip::DateTime) -> Option<i64> {
    let year = i64::from(datetime.year());
    let month = u32::from(datetime.month());
    let day = u32::from(datetime.day());
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let seconds = days
        .checked_mul(86_400)?
        .checked_add(i64::from(datetime.hour()) * 3_600)?
        .checked_add(i64::from(datetime.minute()) * 60)?
        .checked_add(i64::from(datetime.second()))?;
    seconds.checked_mul(1_000)
}

/// 公历日期到 1970-01-01 的天数（Howard Hinnant 的 `days_from_civil`）。
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month = i64::from(month);
    let day = i64::from(day);
    let day_of_year = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn resolve_part(base: &str, target: &str) -> String {
    let target = target.replace('\\', "/");
    if target.starts_with('/') {
        return normalize_path(&target);
    }
    normalize_path(&format!("{base}/{target}"))
}

fn normalize_path(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

fn emit_heading<Sink: IrSink>(
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    page: u32,
    name: &str,
) -> Result<(), ConnError> {
    let locator = Locator {
        page: Some(page),
        ..Locator::default()
    };
    let spec = BlockSpec::new(BlockKind::Heading { level: 1 }, name.to_owned(), locator);
    emitter.emit(sink, spec)?;
    Ok(())
}

fn configure(reader: &mut Reader<&[u8]>) {
    let config = reader.config_mut();
    config.trim_text(false);
    config.check_comments = true;
    config.check_end_names = true;
    config.expand_empty_elements = false;
}

fn local_name(raw: &[u8]) -> String {
    let raw = match raw.iter().rposition(|byte| *byte == b':') {
        Some(at) => &raw[at + 1..],
        None => raw,
    };
    String::from_utf8_lossy(raw).into_owned()
}

fn attr_value<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

fn attributes(start: &quick_xml::events::BytesStart<'_>) -> Option<Vec<(String, String)>> {
    let mut attrs = start.attributes();
    attrs.with_checks(false);
    let mut out = Vec::new();
    for attr in attrs {
        let attr = attr.ok()?;
        let key = local_name(attr.key.as_ref());
        let value = decode_xml_text(&attr.value)?;
        out.push((key, value));
    }
    Some(out)
}

/// 解 XML 文本：五个预定义实体与字符引用解出，自定义实体原样保留（不展开，红线 3）。
fn decode_xml_text(raw: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(raw);
    if !text.contains('&') {
        return Some(text.into_owned());
    }
    let mut out = String::with_capacity(text.len());
    let mut rest: &str = &text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let Some(semi) = tail.find(';') else {
            out.push('&');
            rest = &tail[1..];
            continue;
        };
        let piece = &tail[..=semi];
        match quick_xml::escape::unescape(piece) {
            Ok(decoded) => out.push_str(&decoded),
            Err(quick_xml::escape::EscapeError::UnrecognizedEntity(_, _)) => out.push_str(piece),
            Err(_) => return None,
        }
        rest = &tail[semi + 1..];
    }
    out.push_str(rest);
    Some(out)
}

fn push_flag(quality: &mut Vec<QualityFlag>, flag: QualityFlag) {
    if !quality.contains(&flag) {
        quality.push(flag);
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Read, Write};

    use clairmap_contracts::ir::BlockKind;
    use clairmap_contracts::worker::{DoneStatus, Task};
    use zip::write::SimpleFileOptions;

    use super::*;
    use crate::emit::IrEmitter;
    use crate::emit::tests::{decode_blocks, limits};
    use crate::kinds::container::passwords::Candidates;

    /// 内存里的 ZIP 字节源。
    struct MemorySource {
        data: Vec<u8>,
        charged: u64,
        quota: u64,
    }

    impl crate::kinds::container::input::BlockSource for MemorySource {
        fn fetch(
            &mut self,
            offset: u64,
            len: u32,
        ) -> Result<Vec<u8>, crate::kinds::container::input::InputError> {
            if self.charged.saturating_add(u64::from(len)) > self.quota {
                return Err(crate::kinds::container::input::InputError::Quota);
            }
            self.charged += u64::from(len);
            let start = usize::try_from(offset).unwrap_or(usize::MAX);
            let end = start.saturating_add(len as usize);
            self.data
                .get(start..end)
                .map(<[u8]>::to_vec)
                .ok_or(crate::kinds::container::input::InputError::Broken)
        }
    }

    /// 内存里的子文件去处。
    #[derive(Default)]
    struct MemoryChildren {
        entries: Vec<(String, ChildRelation, Vec<u8>)>,
        refs: Vec<clairmap_contracts::ir::ChildRef>,
        omitted: u32,
        omitted_bytes: u64,
    }

    impl ChildSink for MemoryChildren {
        fn reserve(&mut self, size: u64) -> bool {
            self.entries.len() < 1000 && size <= 64 << 20
        }
        fn emit(
            &mut self,
            spec: ChildSpec,
            data: &mut dyn Read,
        ) -> Result<super::super::emit::ChildOutcome, ConnError> {
            if !self.reserve(spec.size) {
                self.omitted += 1;
                self.omitted_bytes = self.omitted_bytes.saturating_add(spec.size);
                return Ok(super::super::emit::ChildOutcome::Omitted { bytes: spec.size });
            }
            let mut contents = Vec::new();
            data.take(spec.size)
                .read_to_end(&mut contents)
                .map_err(|_| ConnError::Broken)?;
            if contents.len() as u64 != spec.size {
                return Err(ConnError::Broken);
            }
            let index = self.entries.len() as u32;
            self.entries
                .push((spec.name.clone(), spec.relation, contents.clone()));
            self.refs.push(clairmap_contracts::ir::ChildRef {
                name: spec.name,
                sha256: crate::input::sha256_hex(&contents),
                size: spec.size,
                relation: spec.relation,
                name_raw: None,
                name_encoding: None,
                modified: spec.modified,
            });
            use sha2::Digest as _;
            let sha256: [u8; 32] = sha2::Sha256::digest(&contents).into();
            Ok(super::super::emit::ChildOutcome::Sent(
                super::super::emit::ChildSent {
                    index,
                    sha256,
                    size: spec.size,
                },
            ))
        }
        fn refs(&self) -> Vec<clairmap_contracts::ir::ChildRef> {
            self.refs.clone()
        }
        fn sent(&self) -> u32 {
            self.entries.len() as u32
        }
        fn omitted(&self) -> u32 {
            self.omitted
        }
        fn omitted_bytes(&self) -> u64 {
            self.omitted_bytes
        }
    }

    fn zip_of(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, data) in entries {
            writer.start_file(*name, options).expect("条目");
            writer.write_all(data).expect("写条目");
        }
        let cursor = writer.finish().expect("完成 ZIP");
        cursor.into_inner()
    }

    struct Run {
        outcome: Outcome,
        blocks: Vec<clairmap_contracts::worker::WireBlock>,
        children: MemoryChildren,
    }

    fn run(entries: &[(&str, Vec<u8>)], max_blocks: u32) -> Run {
        let data = zip_of(entries);
        let mut task = Task {
            ocr: None,
            task_id: "01900000-0000-7000-8000-000000000000".into(),
            task_kind: clairmap_contracts::worker::TaskKind::Parse,
            input_len: data.len() as u64,
            input_sha256: crate::input::sha256_hex(&data),
            format_hint: Some("vsdx".into()),
            read_block: 65_536,
            limits: limits(),
            passwords: None,
            yara: None,
        };
        task.limits.max_blocks = max_blocks;
        let mut sink = crate::emit::tests::MemorySink {
            max_frame: task.limits.max_frame as usize,
            ..crate::emit::tests::MemorySink::default()
        };
        let outcome = {
            let mut emitter = IrEmitter::new(&task.limits);
            let mut blocks = BlockEmitter::new(&mut emitter);
            let mut source = SeekableInput::new(
                MemorySource {
                    data,
                    charged: 0,
                    quota: u64::MAX,
                },
                task.input_len,
                task.read_block,
                crate::kinds::container::input::single_read_max(&task),
            );
            let mut children = MemoryChildren::default();
            let context = ParserContext {
                task: &task,
                passwords: Candidates::new(&task),
            };
            let outcome = parse(&mut source, &mut blocks, &mut sink, &mut children, &context)
                .expect("会话不该出错");
            emitter.finish(&mut sink).expect("finish");
            (outcome, children)
        };
        Run {
            outcome: outcome.0,
            blocks: decode_blocks(&sink.frames),
            children: outcome.1,
        }
    }

    fn pages_fixture() -> Vec<(&'static str, Vec<u8>)> {
        vec![
            (
                "visio/pages/pages.xml",
                r#"<Pages xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
                    <Page ID="0" Name="首页"><Rel r:id="rId1"/></Page>
                    <Page ID="1" NameU="第二页"><Rel r:id="rId2"/></Page>
                </Pages>"#.as_bytes().to_vec(),
            ),
            (
                "visio/pages/_rels/pages.xml.rels",
                r#"<Relationships>
                    <Relationship Id="rId1" Type="http://schemas.microsoft.com/visio/2010/relationships/page" Target="page1.xml"/>
                    <Relationship Id="rId2" Type="http://schemas.microsoft.com/visio/2010/relationships/page" Target="page2.xml"/>
                </Relationships>"#.as_bytes().to_vec(),
            ),
            (
                "visio/pages/page1.xml",
                r#"<PageContents xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
                    <Layers><Layer Index="1" Visible="0"/><Layer Index="2"><Cell N="Visible" V="0"/></Layer></Layers>
                    <Shapes>
                        <Shape ID="1" LayerMember="0"><Text>可见 <cp IX="0"/>文字</Text></Shape>
                        <Shape ID="2" LayerMember="1"><Text>隐藏图层里的字</Text></Shape>
                        <Shape ID="3" Visible="0"><Text>隐藏形状</Text></Shape>
                        <Shape ID="4"><Cell N="Visible" V="0"/><Text>隐藏格</Text></Shape>
                        <Shape ID="5"><Text>有链接</Text><Hyperlink Address="https://example.com/v"/></Shape>
                        <Shape ID="7" LayerMember="2"><Text>隐藏格层</Text></Shape>
                    </Shapes>
                </PageContents>"#.as_bytes().to_vec(),
            ),
            (
                "visio/pages/page2.xml",
                r#"<PageContents xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><Shapes>
                    <Shape ID="6"><Text>第二页</Text></Shape>
                    <Shape ID="8" Type="Foreign"><ForeignData ForeignType="Bitmap"><Rel r:id="rId1"/></ForeignData></Shape>
                    <Shape ID="9" Type="Foreign" Visible="0"><ForeignData ForeignType="Bitmap"><Rel r:id="rId1"/></ForeignData></Shape>
                    <Shape ID="10" Type="Foreign"><ForeignData ForeignType="Object"><Rel r:id="rId2"/></ForeignData></Shape>
                </Shapes></PageContents>"#.as_bytes().to_vec(),
            ),
            (
                "visio/pages/_rels/page2.xml.rels",
                r#"<Relationships>
                    <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="../media/image1.png"/>
                    <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/oleObject" Target="../embeddings/object2.bin"/>
                </Relationships>"#.as_bytes().to_vec(),
            ),
            (
                "docProps/core.xml",
                r#"<cp:coreProperties xmlns:cp="x" xmlns:dc="y"><dc:title>图</dc:title><dc:creator>张三</dc:creator></cp:coreProperties>"#.as_bytes().to_vec(),
            ),
            (
                "docProps/app.xml",
                r#"<Properties xmlns="x"><Application>Visio</Application><Company>ACME</Company></Properties>"#.as_bytes().to_vec(),
            ),
            ("visio/media/image1.png", b"\x89PNG\r\n\x1A\nfake".to_vec()),
            ("visio/media/oleObject1.bin", b"\xD0\xCF\x11\xE0fake".to_vec()),
            ("visio/embeddings/object2.bin", b"embedded".to_vec()),
        ]
    }

    // REQ: PRS-003
    // REQ: PRS-004（隐藏图层、隐藏形状与隐藏单元格）
    #[test]
    fn prs_003_visio_pages_shapes_text_and_metadata() {
        let run = run(&pages_fixture(), 5_000_000);
        assert_eq!(run.outcome.status, DoneStatus::Ok);
        assert!(run.outcome.quality.is_empty(), "{:?}", run.outcome.quality);
        let headings: Vec<(&str, Option<u32>)> = run
            .blocks
            .iter()
            .filter(|block| matches!(block.kind, BlockKind::Heading { .. }))
            .map(|block| (block.text.as_str(), block.locator.page))
            .collect();
        assert_eq!(headings, [("首页", Some(1)), ("第二页", Some(2))]);
        let paragraphs: Vec<(&str, Option<u32>, Option<HiddenReason>)> = run
            .blocks
            .iter()
            .filter(|block| matches!(block.kind, BlockKind::Paragraph))
            .map(|block| (block.text.as_str(), block.locator.page, block.hidden))
            .collect();
        assert!(
            paragraphs.contains(&("可见 文字", Some(1), None)),
            "{paragraphs:?}"
        );
        assert!(
            paragraphs.contains(&("隐藏图层里的字", Some(1), Some(HiddenReason::Other))),
            "{paragraphs:?}"
        );
        assert!(
            paragraphs.contains(&("隐藏形状", Some(1), Some(HiddenReason::Other))),
            "{paragraphs:?}"
        );
        assert!(
            paragraphs.contains(&("隐藏格", Some(1), Some(HiddenReason::Other))),
            "{paragraphs:?}"
        );
        assert!(
            paragraphs.contains(&("隐藏格层", Some(1), Some(HiddenReason::Other))),
            "{paragraphs:?}"
        );
        assert!(
            paragraphs.contains(&("有链接", Some(1), None)),
            "{paragraphs:?}"
        );
        assert!(
            paragraphs.contains(&("第二页", Some(2), None)),
            "{paragraphs:?}"
        );
        let metadata: Vec<(&str, &str)> = run
            .blocks
            .iter()
            .filter_map(|block| match &block.kind {
                BlockKind::Metadata { name } => Some((name.as_str(), block.text.as_str())),
                _ => None,
            })
            .collect();
        assert!(metadata.contains(&("core.title", "图")), "{metadata:?}");
        assert!(metadata.contains(&("core.creator", "张三")), "{metadata:?}");
        assert!(
            metadata.contains(&("app.Application", "Visio")),
            "{metadata:?}"
        );
        assert!(metadata.contains(&("app.Company", "ACME")), "{metadata:?}");
    }

    // REQ: PRS-003
    // REQ: ING-009（嵌入图片与嵌入对象作为子文件）
    #[test]
    fn prs_003_visio_media_and_embeddings_become_children() {
        let run = run(&pages_fixture(), 5_000_000);
        let mut names: Vec<(&str, ChildRelation, usize)> = run
            .children
            .entries
            .iter()
            .map(|(name, relation, data)| (name.as_str(), *relation, data.len()))
            .collect();
        names.sort_by_key(|entry| entry.0);
        assert_eq!(
            names,
            [
                (
                    "visio/embeddings/object2.bin",
                    ChildRelation::EmbeddedObject,
                    8
                ),
                ("visio/media/image1.png", ChildRelation::EmbeddedImage, 12),
                (
                    "visio/media/oleObject1.bin",
                    ChildRelation::EmbeddedObject,
                    8
                ),
            ]
        );
        assert_eq!(run.children.sent(), 3);
    }

    // REQ: PRS-010（嵌入图片在父文档里留占位块，ADR-0037 D78 第 2 点）
    #[test]
    fn prs_010_visio_foreign_image_shapes_get_placeholder_blocks() {
        let run = run(&pages_fixture(), 5_000_000);
        assert!(run.outcome.quality.is_empty(), "{:?}", run.outcome.quality);
        let digest = crate::input::sha256_hex(b"\x89PNG\r\n\x1A\nfake");
        let images: Vec<_> = run
            .blocks
            .iter()
            .filter_map(|block| match &block.kind {
                BlockKind::Image { child_sha256, .. } => Some((
                    block.locator.page,
                    block.locator.member.as_deref(),
                    child_sha256.clone(),
                    block.hidden.is_some(),
                )),
                _ => None,
            })
            .collect();
        // OLE 对象（embeddings 下）不发图片占位块；隐藏形状里的图片标 hidden
        assert_eq!(
            images,
            [
                (
                    Some(2),
                    Some("visio/media/image1.png"),
                    Some(digest.clone()),
                    false
                ),
                (Some(2), Some("visio/media/image1.png"), Some(digest), true),
            ]
        );
    }

    // REQ: PRS-005
    #[test]
    fn prs_005_visio_hyperlinks_are_recorded_not_followed() {
        let data = zip_of(&pages_fixture());
        let task = Task {
            ocr: None,
            task_id: "01900000-0000-7000-8000-000000000000".into(),
            task_kind: clairmap_contracts::worker::TaskKind::Parse,
            input_len: data.len() as u64,
            input_sha256: crate::input::sha256_hex(&data),
            format_hint: Some("vsdx".into()),
            read_block: 65_536,
            limits: limits(),
            passwords: None,
            yara: None,
        };
        let mut sink = crate::emit::tests::MemorySink {
            max_frame: task.limits.max_frame as usize,
            ..crate::emit::tests::MemorySink::default()
        };
        let mut refs = Vec::new();
        {
            let mut emitter = IrEmitter::new(&task.limits);
            let mut blocks = BlockEmitter::new(&mut emitter);
            let mut source = SeekableInput::new(
                MemorySource {
                    data,
                    charged: 0,
                    quota: u64::MAX,
                },
                task.input_len,
                task.read_block,
                crate::kinds::container::input::single_read_max(&task),
            );
            let mut children = MemoryChildren::default();
            let context = ParserContext {
                task: &task,
                passwords: Candidates::new(&task),
            };
            parse(&mut source, &mut blocks, &mut sink, &mut children, &context).expect("解析");
            for (kind, payload) in &sink.frames {
                if *kind == clairmap_contracts::worker::FrameKind::IrRefs {
                    let batch: clairmap_contracts::worker::IrRefs =
                        serde_json::from_slice(payload).expect("ir-refs");
                    refs.extend(batch.external_refs);
                }
            }
            emitter.finish(&mut sink).expect("finish");
        }
        assert_eq!(
            refs.iter().map(|r| r.target.as_str()).collect::<Vec<_>>(),
            ["https://example.com/v"]
        );
        assert_eq!(
            refs[0].kind,
            clairmap_contracts::ir::ExternalRefKind::Hyperlink
        );
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_visio_malformed_packages_do_not_panic() {
        // 不是 ZIP
        let garbage = b"not a zip".to_vec();
        let mut task = Task {
            ocr: None,
            task_id: "01900000-0000-7000-8000-000000000000".into(),
            task_kind: clairmap_contracts::worker::TaskKind::Parse,
            input_len: garbage.len() as u64,
            input_sha256: crate::input::sha256_hex(&garbage),
            format_hint: Some("vsdx".into()),
            read_block: 65_536,
            limits: limits(),
            passwords: None,
            yara: None,
        };
        task.limits.max_blocks = 5_000_000;
        let mut sink = crate::emit::tests::MemorySink {
            max_frame: task.limits.max_frame as usize,
            ..crate::emit::tests::MemorySink::default()
        };
        let outcome = {
            let mut emitter = IrEmitter::new(&task.limits);
            let mut blocks = BlockEmitter::new(&mut emitter);
            let mut source = SeekableInput::new(
                MemorySource {
                    data: garbage,
                    charged: 0,
                    quota: u64::MAX,
                },
                task.input_len,
                task.read_block,
                crate::kinds::container::input::single_read_max(&task),
            );
            let mut children = MemoryChildren::default();
            let context = ParserContext {
                task: &task,
                passwords: Candidates::new(&task),
            };
            let outcome =
                parse(&mut source, &mut blocks, &mut sink, &mut children, &context).expect("解析");
            emitter.finish(&mut sink).expect("finish");
            outcome
        };
        assert_eq!(outcome.status, DoneStatus::Ok);
        assert!(outcome.quality.contains(&QualityFlag::PartialFailure));
        // 缺 pages.xml 的 ZIP：partial_failure，不 panic
        let run = run(
            &[("visio/document.xml", b"<VisioDocument/>".to_vec())],
            5_000_000,
        );
        assert_eq!(run.outcome.status, DoneStatus::Ok);
        assert!(run.outcome.quality.contains(&QualityFlag::PartialFailure));
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_visio_block_limit_stops_and_reports_truncated() {
        let run = run(&pages_fixture(), 3);
        assert_eq!(run.outcome.status, DoneStatus::Ok);
        assert!(run.blocks.len() <= 3, "{}", run.blocks.len());
        assert_eq!(run.blocks.len(), 3);
    }
}
