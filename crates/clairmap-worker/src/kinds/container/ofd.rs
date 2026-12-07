//! `clairmap.ofd`：ofd（ADR-0036 D66 第 6 点）：国标版式文档（GB/T 33190），ZIP 容器，`OFD.xml` 是入口。
//!
//! 处理一个 OFD：文档结构（`DocBody`、页面树）作为 `heading` / `key_value` 块，页面上的文本对象作为 `paragraph` 块
//! （定位带页号 `page`），嵌入的附件与图片作为子文件发出。数字签名文件只列出、不验证。
//!
//! # 映射
//!
//! 1. `OFD.xml`：根元素 `Version` 属性是一个 `metadata`；每个 `DocBody` 的 `DocInfo` 字段（标题、作者、主题、创建与
//!    修改时间、创建者、文档 ID）各一个 `metadata`，`DocRoot`（`Document.xml` 的部件名）一个 `key_value`；
//! 2. `Document.xml`：`Page` 元素按出现顺序从 1 编号，`locator.page` 用它；页名是 `Page <ID>`（没有 ID 时 `Page N`）；
//!    `DocumentRes` / `PublicRes` 指向资源清单；
//! 3. 每页的 `Content.xml`：每个 `TextObject` 的 `TextCode` 文字（按出现顺序，多个 `TextCode` 用换行连接）是一个
//!    `paragraph`；
//! 4. `Attachments.xml` 列出的附件：`Attachment` 的 `Name`（缺省用部件路径）是子文件名、`FileLoc` 是 ZIP 内的条目，
//!    关系 `attachment`；资源清单里 `Type="Image"` 的 `MultiMedia` 与 `Res/` 下扩展名是图片的条目回传为
//!    `embedded_image`；
//! 5. `Signs/` 下的签名文件只列出：每个文件一个 `metadata`（名字 `signature`，文本是相对路径），不验证签名；
//! 6. 页面上的图片对象（`ImageObject` 的 `ResourceID` 指向资源清单里的 `MultiMedia`）：每个一个 `image` 占位块，定位带
//!    页号与图片部件名，`child_sha256` 指向回传的图片子文件（ADR-0037 D78 第 2 点，切片 6；没有回传时省略）。占位块在
//!    这个 `DocBody` 的资源发完之后发出（要等子文件的哈希），按页号可以挂回所在的页。
//!
//! # 安全
//!
//! - 部件名、附件名是不可信文本：只做 ZIP 内的条目查找，从不当作文件系统路径；
//! - XML 用 `quick-xml` 的事件读取，不展开自定义实体、不读外部 DTD（红线 3）；层级用显式栈，不递归；
//! - 单个 XML 部件至多 [`XML_PART_MAX_BYTES`]，超过就不读并标 `partial_failure`；ZIP 的取数走可寻址输入的配额；
//! - 子文件的发送与限额由 [`ChildSink`] 管（流式读成员，缓冲与成员大小无关）。

use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek};

use clairmap_contracts::ir::{BlockKind, ChildRelation, Locator, NameEncoding, QualityFlag};
use clairmap_contracts::worker::{DoneStats, DoneStatus};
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

/// 每个 `DocBody` 至多记录的页面图片对象（畸形文件的上限；超出的不发占位块）。
const MAX_PAGE_IMAGES: usize = 10_000;

/// 解析一个 ofd（ZIP 容器）。见模块文档。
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
    let mut archive = match ZipArchive::new(&mut *source) {
        Ok(archive) => archive,
        Err(_) => {
            push_flag(&mut quality, QualityFlag::PartialFailure);
            if source.quota_exhausted() {
                push_flag(&mut quality, QualityFlag::Truncated);
            }
            return Ok(outcome(quality, emitter));
        }
    };
    let Some(ofd_text) = read_part(&mut archive, "OFD.xml", &mut quality) else {
        push_flag(&mut quality, QualityFlag::PartialFailure);
        return Ok(outcome(quality, emitter));
    };
    let ofd = parse_ofd(&ofd_text, &mut quality);
    if let Some(version) = &ofd.version {
        emit_metadata(emitter, sink, "version", version)?;
    }
    if ofd.bodies.is_empty() {
        // 没有 DocBody：OFD.xml 不完整
        push_flag(&mut quality, QualityFlag::PartialFailure);
    }
    let mut page_number = 0_u32;
    let mut seen_children: HashSet<String> = HashSet::new();
    // 回传了内容的子文件：条目名 → SHA-256（图片占位块用）
    let mut sent: HashMap<String, [u8; 32]> = HashMap::new();
    for (body_index, body) in ofd.bodies.iter().enumerate() {
        for (name, value) in &body.info {
            emit_metadata(emitter, sink, name, value)?;
        }
        let Some(doc_root) = &body.doc_root else {
            push_flag(&mut quality, QualityFlag::PartialFailure);
            continue;
        };
        let doc_root = resolve_part("", doc_root);
        emit_key_value(
            emitter,
            sink,
            &format!("DocBody[{body_index}].DocRoot"),
            &doc_root,
        )?;
        if doc_root.is_empty() {
            push_flag(&mut quality, QualityFlag::PartialFailure);
            continue;
        }
        let doc_dir = parent_dir(&doc_root);
        let Some(document_text) = read_part(&mut archive, &doc_root, &mut quality) else {
            push_flag(&mut quality, QualityFlag::PartialFailure);
            continue;
        };
        let document = parse_document(&document_text, &mut quality);
        // 页面上的图片对象：（页号，资源 ID）
        let mut page_images: Vec<(u32, String)> = Vec::new();
        // 页面
        for page in &document.pages {
            page_number = page_number.saturating_add(1);
            let heading = match &page.id {
                Some(id) => format!("Page {id}"),
                None => format!("Page {page_number}"),
            };
            emit_heading(emitter, sink, page_number, &heading)?;
            let part = resolve_part(&doc_dir, &page.base_loc);
            match read_part(&mut archive, &part, &mut quality) {
                Some(content) => parse_content(
                    &content,
                    page_number,
                    emitter,
                    sink,
                    &mut quality,
                    &mut page_images,
                )?,
                None => push_flag(&mut quality, QualityFlag::PartialFailure),
            }
            if emitter.stopped() {
                break;
            }
        }
        // 附件
        let attachments_part = join_part(&doc_dir, "Attachments.xml");
        if let Some(text) = read_part(&mut archive, &attachments_part, &mut quality) {
            for attachment in parse_attachments(&text) {
                let entry = resolve_part(&doc_dir, &attachment.file_loc);
                let name = attachment
                    .name
                    .filter(|name| !name.is_empty())
                    .unwrap_or_else(|| entry.clone());
                emit_child(
                    &mut archive,
                    &entry,
                    name,
                    ChildRelation::Attachment,
                    children,
                    &mut seen_children,
                    &mut quality,
                    &mut sent,
                )?;
            }
        }
        // 图片资源：先按资源清单（DocumentRes / PublicRes），再兜底扫描 Res/ 下的图片
        let mut media_by_id: HashMap<String, String> = HashMap::new();
        for resource in &document.resources {
            let part = resolve_part(&doc_dir, resource);
            if let Some(text) = read_part(&mut archive, &part, &mut quality) {
                let base = parent_dir(&part);
                for (id, media) in parse_resources(&text) {
                    let entry = resolve_part(&base, &media);
                    if let Some(id) = id {
                        media_by_id.entry(id).or_insert_with(|| entry.clone());
                    }
                    emit_child(
                        &mut archive,
                        &entry,
                        entry.clone(),
                        ChildRelation::EmbeddedImage,
                        children,
                        &mut seen_children,
                        &mut quality,
                        &mut sent,
                    )?;
                }
            }
        }
        scan_image_entries(
            &mut archive,
            &doc_dir,
            children,
            &mut seen_children,
            &mut quality,
            &mut sent,
        )?;
        // 页面图片的占位块（切片 6）：资源 ID 在清单里找得到才发
        for (page, id) in &page_images {
            if emitter.stopped() {
                break;
            }
            let Some(entry) = media_by_id.get(id) else {
                continue;
            };
            let spec = BlockSpec::new(
                BlockKind::Image {
                    width: None,
                    height: None,
                    ocr: None,
                    ocr_profile: None,
                    child_sha256: sent.get(entry).map(|digest| crate::input::hex(digest)),
                    ocr_key: None,
                    ocr_cached: false,
                },
                String::new(),
                Locator {
                    page: Some(*page),
                    member: Some(entry.clone()),
                    ..Locator::default()
                },
            );
            emitter.emit(sink, spec)?;
        }
    }
    // 签名文件只列出、不验证
    list_signatures(&mut archive, emitter, sink)?;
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

// ---------------------------------------------------------------------------
// OFD.xml
// ---------------------------------------------------------------------------

#[derive(Default)]
struct OfdBody {
    doc_root: Option<String>,
    /// `(metadata 名字, 值)`，按 DocInfo 里的出现顺序。
    info: Vec<(String, String)>,
}

#[derive(Default)]
struct Ofd {
    version: Option<String>,
    bodies: Vec<OfdBody>,
}

fn parse_ofd(text: &str, quality: &mut Vec<QualityFlag>) -> Ofd {
    let mut reader = Reader::from_str(text);
    configure(&mut reader);
    let mut ofd = Ofd::default();
    let mut stack: Vec<(String, String)> = Vec::new();
    let mut body: Option<OfdBody> = None;
    let mut in_doc_info = false;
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
                match name.as_str() {
                    "OFD" => {
                        if let Some(attrs) = attributes(&start)
                            && let Some(version) = attr_value(&attrs, "Version")
                        {
                            ofd.version = Some(version.to_owned());
                        }
                    }
                    "DocBody" => body = Some(OfdBody::default()),
                    "DocInfo" => in_doc_info = true,
                    _ => {}
                }
                stack.push((name, String::new()));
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
                match name.as_str() {
                    "DocBody" => {
                        if let Some(body) = body.take() {
                            ofd.bodies.push(body);
                        }
                    }
                    "DocInfo" => in_doc_info = false,
                    "DocRoot" => {
                        if let Some(body) = body.as_mut()
                            && !text.is_empty()
                        {
                            body.doc_root = Some(text.to_owned());
                        }
                    }
                    _ if in_doc_info => {
                        if let Some(body) = body.as_mut()
                            && !text.is_empty()
                            && let Some(field) = doc_info_field(&name)
                        {
                            body.info.push((field, text.to_owned()));
                        }
                    }
                    _ => {}
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !stack.is_empty() {
        push_flag(quality, QualityFlag::PartialFailure);
    }
    ofd
}

/// `DocInfo` 的字段名 → `metadata` 的名字。
fn doc_info_field(name: &str) -> Option<String> {
    Some(
        match name {
            "Title" => "title",
            "Author" => "author",
            "Subject" => "subject",
            "Creator" => "creator",
            "CreationDate" => "creation_date",
            "ModDate" => "mod_date",
            "DocID" => "doc_id",
            _ => return None,
        }
        .to_owned(),
    )
}

// ---------------------------------------------------------------------------
// Document.xml 与 Content.xml
// ---------------------------------------------------------------------------

struct PageRef {
    id: Option<String>,
    base_loc: String,
}

#[derive(Default)]
struct DocumentInfo {
    pages: Vec<PageRef>,
    /// 资源清单部件名（`DocumentRes` / `PublicRes`）。
    resources: Vec<String>,
}

fn parse_document(text: &str, quality: &mut Vec<QualityFlag>) -> DocumentInfo {
    let mut reader = Reader::from_str(text);
    configure(&mut reader);
    let mut document = DocumentInfo::default();
    let mut stack: Vec<String> = Vec::new();
    let mut page: Option<PageRef> = None;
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
                    page = Some(page_ref(&attrs, index));
                    index = index.saturating_add(1);
                }
                stack.push(name);
            }
            Event::Empty(empty) => {
                let name = local_name(empty.name().as_ref());
                let attrs = attributes(&empty).unwrap_or_default();
                if name == "Page" {
                    document.pages.push(page_ref(&attrs, index));
                    index = index.saturating_add(1);
                } else if matches!(name.as_str(), "DocumentRes" | "PublicRes")
                    && let Some(target) = attr_value(&attrs, "BaseLoc")
                {
                    document.resources.push(target.to_owned());
                }
            }
            Event::Text(t) => {
                // 资源清单也常写成 `<ofd:DocumentRes>DocumentRes.xml</ofd:DocumentRes>`
                if stack
                    .last()
                    .is_some_and(|name| name == "DocumentRes" || name == "PublicRes")
                    && let Some(text) = decode_xml_text(t.as_ref())
                {
                    let text = text.trim();
                    if !text.is_empty() {
                        document.resources.push(text.to_owned());
                    }
                }
            }
            Event::End(_) => {
                if stack.pop().as_deref() == Some("Page")
                    && let Some(page) = page.take()
                {
                    document.pages.push(page);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !stack.is_empty() {
        push_flag(quality, QualityFlag::PartialFailure);
    }
    document
}

fn page_ref(attrs: &[(String, String)], index: usize) -> PageRef {
    PageRef {
        id: attr_value(attrs, "ID").map(str::to_owned),
        base_loc: attr_value(attrs, "BaseLoc")
            .map(str::to_owned)
            .unwrap_or_else(|| format!("Pages/Page_{index}/Content.xml")),
    }
}

/// `Content.xml`：每个 `TextObject` 的文字（多个 `TextCode` 按顺序用换行连接）一个 `paragraph`。
///
/// `ImageObject`（带 `ResourceID`）记进 `images`（页号与资源 ID），由调用方在资源发完后发占位块。
fn parse_content<Sink: IrSink>(
    text: &str,
    page: u32,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    quality: &mut Vec<QualityFlag>,
    images: &mut Vec<(u32, String)>,
) -> Result<(), ConnError> {
    let mut note_image = |start: &quick_xml::events::BytesStart<'_>| {
        if images.len() >= MAX_PAGE_IMAGES {
            return;
        }
        let attrs = attributes(start).unwrap_or_default();
        if let Some(id) = attr_value(&attrs, "ResourceID") {
            let id = id.trim();
            if !id.is_empty() {
                images.push((page, id.to_owned()));
            }
        }
    };
    let mut reader = Reader::from_str(text);
    configure(&mut reader);
    let mut stack: Vec<String> = Vec::new();
    let mut object_text: Option<String> = None;
    let mut in_text_code = false;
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
                match name.as_str() {
                    "ImageObject" => note_image(&start),
                    "TextObject" => object_text = Some(String::new()),
                    "TextCode" => {
                        in_text_code = true;
                        // 同一个 TextObject 里的多个 TextCode 各占一行（按出现顺序）
                        if let Some(buffer) = object_text.as_mut()
                            && !buffer.is_empty()
                        {
                            buffer.push('\n');
                        }
                    }
                    _ => {}
                }
                stack.push(name);
            }
            Event::Empty(start) => {
                if local_name(start.name().as_ref()) == "ImageObject" {
                    note_image(&start);
                }
            }
            Event::Text(t) => {
                if in_text_code
                    && let Some(buffer) = object_text.as_mut()
                    && let Some(text) = decode_xml_text(t.as_ref())
                {
                    buffer.push_str(&text);
                }
            }
            Event::CData(c) => {
                if in_text_code && let Some(buffer) = object_text.as_mut() {
                    buffer.push_str(&String::from_utf8_lossy(c.as_ref()));
                }
            }
            Event::GeneralRef(reference) => {
                if in_text_code && let Some(buffer) = object_text.as_mut() {
                    let name: &[u8] = reference.as_ref();
                    buffer.push('&');
                    buffer.push_str(&String::from_utf8_lossy(name));
                    buffer.push(';');
                }
            }
            Event::End(_) => {
                let Some(name) = stack.pop() else {
                    push_flag(quality, QualityFlag::PartialFailure);
                    break;
                };
                match name.as_str() {
                    "TextCode" => in_text_code = false,
                    "TextObject" => {
                        if let Some(text) = object_text.take() {
                            let text = text.trim().to_owned();
                            if !text.is_empty() {
                                let locator = Locator {
                                    page: Some(page),
                                    ..Locator::default()
                                };
                                let spec = BlockSpec::new(BlockKind::Paragraph, text, locator);
                                emitter.emit(sink, spec)?;
                            }
                        }
                    }
                    _ => {}
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !stack.is_empty() {
        push_flag(quality, QualityFlag::PartialFailure);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 附件与资源
// ---------------------------------------------------------------------------

struct AttachmentInfo {
    name: Option<String>,
    file_loc: String,
}

fn parse_attachments(text: &str) -> Vec<AttachmentInfo> {
    let mut reader = Reader::from_str(text);
    configure(&mut reader);
    let mut attachments = Vec::new();
    let mut current: Option<AttachmentInfo> = None;
    let mut stack: Vec<(String, String)> = Vec::new();
    while let Ok(event) = reader.read_event() {
        match event {
            Event::Start(start) => {
                let name = local_name(start.name().as_ref());
                if name == "Attachment" {
                    let attrs = attributes(&start).unwrap_or_default();
                    current = Some(AttachmentInfo {
                        name: attr_value(&attrs, "Name").map(str::to_owned),
                        file_loc: String::new(),
                    });
                }
                stack.push((name, String::new()));
            }
            Event::Empty(empty) => {
                let name = local_name(empty.name().as_ref());
                if name == "Attachment"
                    && let Some(attrs) = attributes(&empty)
                    && let Some(location) = attr_value(&attrs, "FileLoc")
                {
                    attachments.push(AttachmentInfo {
                        name: attr_value(&attrs, "Name").map(str::to_owned),
                        file_loc: location.to_owned(),
                    });
                }
            }
            Event::Text(t) => {
                if let Some((_, buffer)) = stack.last_mut()
                    && let Some(text) = decode_xml_text(t.as_ref())
                {
                    buffer.push_str(&text);
                }
            }
            Event::End(_) => {
                let Some((name, text)) = stack.pop() else {
                    break;
                };
                if name == "FileLoc"
                    && let Some(current) = current.as_mut()
                {
                    current.file_loc = text.trim().to_owned();
                } else if name == "Attachment"
                    && let Some(attachment) = current.take()
                    && !attachment.file_loc.is_empty()
                {
                    attachments.push(attachment);
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    attachments
}

/// 资源清单里 `Type="Image"` 的 `MediaFile` 部件路径，连同 `MultiMedia` 的 `ID`（页面的 `ImageObject` 用它引用）。
fn parse_resources(text: &str) -> Vec<(Option<String>, String)> {
    let mut reader = Reader::from_str(text);
    configure(&mut reader);
    let mut media = Vec::new();
    let mut stack: Vec<(String, String)> = Vec::new();
    let mut media_type: Vec<(bool, Option<String>)> = Vec::new();
    while let Ok(event) = reader.read_event() {
        match event {
            Event::Start(start) => {
                let name = local_name(start.name().as_ref());
                if name == "MultiMedia" {
                    let attrs = attributes(&start).unwrap_or_default();
                    media_type.push((
                        attr_value(&attrs, "Type")
                            .is_some_and(|kind| kind.eq_ignore_ascii_case("image")),
                        attr_value(&attrs, "ID").map(|id| id.trim().to_owned()),
                    ));
                }
                stack.push((name, String::new()));
            }
            Event::Empty(_) => {}
            Event::Text(t) => {
                if let Some((_, buffer)) = stack.last_mut()
                    && let Some(text) = decode_xml_text(t.as_ref())
                {
                    buffer.push_str(&text);
                }
            }
            Event::End(_) => {
                let Some((name, text)) = stack.pop() else {
                    break;
                };
                if name == "MediaFile"
                    && let Some((true, id)) = media_type.last()
                {
                    let text = text.trim();
                    if !text.is_empty() {
                        media.push((id.clone(), text.to_owned()));
                    }
                }
                if name == "MultiMedia" {
                    media_type.pop();
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    media
}

/// 兜底：`Res/` 目录下扩展名是图片、且还没作为资源发出的条目。
fn scan_image_entries<R: Read + Seek, Children: ChildSink>(
    archive: &mut ZipArchive<R>,
    doc_dir: &str,
    children: &mut Children,
    seen: &mut HashSet<String>,
    quality: &mut Vec<QualityFlag>,
    sent: &mut HashMap<String, [u8; 32]>,
) -> Result<(), ConnError> {
    let prefix = if doc_dir.is_empty() {
        "res/".to_owned()
    } else {
        format!("{}/res/", doc_dir.to_ascii_lowercase())
    };
    let count = archive.len();
    let mut candidates = Vec::new();
    for index in 0..count {
        let Ok(file) = archive.by_index(index) else {
            continue;
        };
        if file.is_dir() {
            continue;
        }
        let (name, _, _) = child_name(&file);
        let lower = name.to_ascii_lowercase();
        if lower.starts_with(&prefix) && is_image(&lower) && !seen.contains(&name) {
            candidates.push(name);
        }
    }
    for name in candidates {
        emit_child(
            archive,
            &name,
            name.clone(),
            ChildRelation::EmbeddedImage,
            children,
            seen,
            quality,
            sent,
        )?;
    }
    Ok(())
}

/// 发一个子文件（ZIP 条目）：不存在、加密或读失败时标 `partial_failure` 并跳过。
#[allow(clippy::too_many_arguments)]
fn emit_child<R: Read + Seek, Children: ChildSink>(
    archive: &mut ZipArchive<R>,
    entry: &str,
    display_name: String,
    relation: ChildRelation,
    children: &mut Children,
    seen: &mut HashSet<String>,
    quality: &mut Vec<QualityFlag>,
    sent: &mut HashMap<String, [u8; 32]>,
) -> Result<(), ConnError> {
    if !seen.insert(entry.to_owned()) {
        return Ok(());
    }
    let mut file = match archive.by_name(entry) {
        Ok(file) => file,
        Err(_) => {
            push_flag(quality, QualityFlag::PartialFailure);
            return Ok(());
        }
    };
    if file.encrypted() {
        push_flag(quality, QualityFlag::PartialFailure);
        return Ok(());
    }
    if file.is_dir() {
        return Ok(());
    }
    let (_, name_raw, name_encoding) = child_name(&file);
    let spec = ChildSpec {
        name: display_name,
        name_raw,
        name_encoding,
        relation,
        modified: file.last_modified().and_then(dos_to_unix_ms),
        size: file.size(),
    };
    if let ChildOutcome::Sent(child) = children.emit(spec, &mut file)? {
        sent.insert(entry.to_owned(), child.sha256);
    }
    Ok(())
}

/// `Signs/` 下的文件：每个一个 `metadata`（只列出，不验证）。
fn list_signatures<R: Read + Seek, Sink: IrSink>(
    archive: &mut ZipArchive<R>,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
) -> Result<(), ConnError> {
    let count = archive.len();
    let mut names = Vec::new();
    for index in 0..count {
        let Ok(file) = archive.by_index(index) else {
            continue;
        };
        if file.is_dir() {
            continue;
        }
        let (name, _, _) = child_name(&file);
        let relative = name.to_ascii_lowercase();
        if relative.starts_with("signs/") || relative.contains("/signs/") {
            names.push(name);
        }
    }
    names.sort();
    names.dedup();
    for name in names {
        let spec = BlockSpec::new(
            BlockKind::Metadata {
                name: "signature".to_owned(),
            },
            name,
            Locator::default(),
        );
        emitter.emit(sink, spec)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// 通用部件与 XML 工具
// ---------------------------------------------------------------------------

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

fn parent_dir(path: &str) -> String {
    match path.rfind('/') {
        Some(at) => path[..at].to_owned(),
        None => String::new(),
    }
}

fn join_part(base: &str, name: &str) -> String {
    if base.is_empty() {
        name.to_owned()
    } else {
        format!("{base}/{name}")
    }
}

fn resolve_part(base: &str, target: &str) -> String {
    let target = target.replace('\\', "/");
    if target.starts_with('/') {
        return normalize_path(&target);
    }
    if base.is_empty() {
        normalize_path(&target)
    } else {
        normalize_path(&format!("{base}/{target}"))
    }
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

fn emit_metadata<Sink: IrSink>(
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    name: &str,
    value: &str,
) -> Result<(), ConnError> {
    let spec = BlockSpec::new(
        BlockKind::Metadata {
            name: name.to_owned(),
        },
        value.to_owned(),
        Locator::default(),
    );
    emitter.emit(sink, spec)?;
    Ok(())
}

fn emit_key_value<Sink: IrSink>(
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    key: &str,
    value: &str,
) -> Result<(), ConnError> {
    let spec = BlockSpec::new(
        BlockKind::KeyValue {
            key: key.to_owned(),
        },
        value.to_owned(),
        Locator::default(),
    );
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
        writer.finish().expect("完成 ZIP").into_inner()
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
            format_hint: Some("ofd".into()),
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

    fn fixture() -> Vec<(&'static str, Vec<u8>)> {
        vec![
            (
                "OFD.xml",
                r#"<ofd:OFD xmlns:ofd="http://www.ofdspec.org/2016" Version="1.0">
                    <ofd:DocBody>
                        <ofd:DocInfo>
                            <ofd:DocID>id1</ofd:DocID>
                            <ofd:Title>合同</ofd:Title>
                            <ofd:Author>李四</ofd:Author>
                            <ofd:Subject>主题</ofd:Subject>
                            <ofd:CreationDate>2026-01-01</ofd:CreationDate>
                            <ofd:ModDate>2026-01-02</ofd:ModDate>
                            <ofd:Creator>WPS</ofd:Creator>
                        </ofd:DocInfo>
                        <ofd:DocRoot>Doc_0/Document.xml</ofd:DocRoot>
                    </ofd:DocBody>
                </ofd:OFD>"#.as_bytes().to_vec(),
            ),
            (
                "Doc_0/Document.xml",
                r#"<ofd:Document xmlns:ofd="http://www.ofdspec.org/2016">
                    <ofd:CommonData><ofd:DocumentRes>DocumentRes.xml</ofd:DocumentRes></ofd:CommonData>
                    <ofd:Pages>
                        <ofd:Page ID="0" BaseLoc="Pages/Page_0/Content.xml"/>
                        <ofd:Page ID="1" BaseLoc="Pages/Page_1/Content.xml"/>
                    </ofd:Pages>
                </ofd:Document>"#.as_bytes().to_vec(),
            ),
            (
                "Doc_0/DocumentRes.xml",
                r#"<ofd:Res xmlns:ofd="http://www.ofdspec.org/2016">
                    <ofd:MultiMedia ID="1" Type="Image" Format="PNG"><ofd:MediaFile>Res/image_0.png</ofd:MediaFile></ofd:MultiMedia>
                    <ofd:MultiMedia ID="2" Type="Sound" Format="WAV"><ofd:MediaFile>Res/sound.wav</ofd:MediaFile></ofd:MultiMedia>
                </ofd:Res>"#.as_bytes().to_vec(),
            ),
            (
                "Doc_0/Pages/Page_0/Content.xml",
                r#"<ofd:Page xmlns:ofd="http://www.ofdspec.org/2016"><ofd:Content><ofd:Layer ID="0">
                    <ofd:TextObject ID="1"><ofd:TextCode X="1" Y="2">第一行</ofd:TextCode><ofd:TextCode>第二行</ofd:TextCode></ofd:TextObject>
                    <ofd:TextObject ID="2"><ofd:TextCode>另一段</ofd:TextCode></ofd:TextObject>
                    <ofd:ImageObject ID="3" ResourceID="1" Boundary="0 0 50 50"/>
                    <ofd:ImageObject ID="4" ResourceID="99" Boundary="0 0 10 10"/>
                </ofd:Layer></ofd:Content></ofd:Page>"#.as_bytes().to_vec(),
            ),
            (
                "Doc_0/Pages/Page_1/Content.xml",
                r#"<ofd:Page><ofd:Content><ofd:Layer><ofd:TextObject><ofd:TextCode>第二页文字</ofd:TextCode></ofd:TextObject></ofd:Layer></ofd:Content></ofd:Page>"#.as_bytes().to_vec(),
            ),
            (
                "Doc_0/Attachments.xml",
                r#"<ofd:Attachments xmlns:ofd="http://www.ofdspec.org/2016">
                    <ofd:Attachment ID="1" Name="报告.pdf" Format="PDF"><ofd:FileLoc>Attachments/report.pdf</ofd:FileLoc></ofd:Attachment>
                </ofd:Attachments>"#.as_bytes().to_vec(),
            ),
            ("Doc_0/Attachments/report.pdf", b"%PDF-1.7 report".to_vec()),
            ("Doc_0/Res/image_0.png", b"\x89PNG\r\n\x1A\nimage".to_vec()),
            ("Doc_0/Res/extra.jpg", b"\xFF\xD8\xFFjpg".to_vec()),
            ("Doc_0/Signs/Sign_0/Signature.xml", b"<Signature/>".to_vec()),
        ]
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_ofd_docinfo_pages_and_text_objects() {
        let run = run(&fixture(), 5_000_000);
        assert_eq!(run.outcome.status, DoneStatus::Ok);
        assert!(run.outcome.quality.is_empty(), "{:?}", run.outcome.quality);
        let texts: Vec<(&str, Option<u32>)> = run
            .blocks
            .iter()
            .filter(|block| matches!(block.kind, BlockKind::Paragraph))
            .map(|block| (block.text.as_str(), block.locator.page))
            .collect();
        assert!(texts.contains(&("第一行\n第二行", Some(1))), "{texts:?}");
        assert!(texts.contains(&("另一段", Some(1))), "{texts:?}");
        assert!(texts.contains(&("第二页文字", Some(2))), "{texts:?}");
        let headings: Vec<(&str, Option<u32>)> = run
            .blocks
            .iter()
            .filter(|block| matches!(block.kind, BlockKind::Heading { .. }))
            .map(|block| (block.text.as_str(), block.locator.page))
            .collect();
        assert_eq!(headings, [("Page 0", Some(1)), ("Page 1", Some(2))]);
        let metadata: Vec<(&str, &str)> = run
            .blocks
            .iter()
            .filter_map(|block| match &block.kind {
                BlockKind::Metadata { name } => Some((name.as_str(), block.text.as_str())),
                _ => None,
            })
            .collect();
        assert!(metadata.contains(&("version", "1.0")), "{metadata:?}");
        assert!(metadata.contains(&("title", "合同")), "{metadata:?}");
        assert!(metadata.contains(&("author", "李四")), "{metadata:?}");
        assert!(metadata.contains(&("subject", "主题")), "{metadata:?}");
        assert!(
            metadata.contains(&("creation_date", "2026-01-01")),
            "{metadata:?}"
        );
        assert!(
            metadata.contains(&("mod_date", "2026-01-02")),
            "{metadata:?}"
        );
        assert!(metadata.contains(&("creator", "WPS")), "{metadata:?}");
        assert!(metadata.contains(&("doc_id", "id1")), "{metadata:?}");
        assert!(
            metadata.contains(&("signature", "Doc_0/Signs/Sign_0/Signature.xml")),
            "{metadata:?}"
        );
        let key_values: Vec<(&str, &str)> = run
            .blocks
            .iter()
            .filter_map(|block| match &block.kind {
                BlockKind::KeyValue { key } => Some((key.as_str(), block.text.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(key_values, [("DocBody[0].DocRoot", "Doc_0/Document.xml")]);
    }

    // REQ: PRS-003
    // REQ: ING-009（附件与图片资源作为子文件）
    #[test]
    fn prs_003_ofd_attachments_and_images_become_children() {
        let run = run(&fixture(), 5_000_000);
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
                ("Doc_0/Res/extra.jpg", ChildRelation::EmbeddedImage, 6),
                ("Doc_0/Res/image_0.png", ChildRelation::EmbeddedImage, 13),
                ("报告.pdf", ChildRelation::Attachment, 15),
            ]
        );
        // 资源清单里的 Sound 不算图片
        assert!(
            !run.children
                .entries
                .iter()
                .any(|(name, _, _)| name.ends_with("sound.wav"))
        );
    }

    // REQ: PRS-010（嵌入图片在父文档里留占位块，ADR-0037 D78 第 2 点）
    #[test]
    fn prs_010_ofd_page_image_object_gets_a_placeholder_block() {
        let run = run(&fixture(), 5_000_000);
        let images: Vec<_> = run
            .blocks
            .iter()
            .filter_map(|block| match &block.kind {
                BlockKind::Image { child_sha256, .. } => Some((
                    block.locator.page,
                    block.locator.member.as_deref(),
                    child_sha256.clone(),
                )),
                _ => None,
            })
            .collect();
        // 资源 ID 99 在清单里找不到，不发占位块
        assert_eq!(
            images,
            [(
                Some(1),
                Some("Doc_0/Res/image_0.png"),
                Some(crate::input::sha256_hex(b"\x89PNG\r\n\x1A\nimage")),
            )]
        );
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_ofd_malformed_packages_do_not_panic() {
        // 不是 ZIP
        let garbage = b"not a zip".to_vec();
        let mut task = Task {
            ocr: None,
            task_id: "01900000-0000-7000-8000-000000000000".into(),
            task_kind: clairmap_contracts::worker::TaskKind::Parse,
            input_len: garbage.len() as u64,
            input_sha256: crate::input::sha256_hex(&garbage),
            format_hint: Some("ofd".into()),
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
        // 缺 OFD.xml：partial_failure
        let missing = run(&[("other.xml", b"<x/>".to_vec())], 5_000_000);
        assert_eq!(missing.outcome.status, DoneStatus::Ok);
        assert!(
            missing
                .outcome
                .quality
                .contains(&QualityFlag::PartialFailure)
        );
        // OFD.xml 指向不存在的 Document.xml：partial_failure
        let dangling = run(
            &[(
                "OFD.xml",
                r#"<ofd:OFD xmlns:ofd="x" Version="1.0"><ofd:DocBody><ofd:DocRoot>Doc_0/Document.xml</ofd:DocRoot></ofd:DocBody></ofd:OFD>"#.as_bytes().to_vec(),
            )],
            5_000_000,
        );
        assert!(
            dangling
                .outcome
                .quality
                .contains(&QualityFlag::PartialFailure)
        );
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_ofd_block_limit_stops_at_the_limit() {
        let run = run(&fixture(), 4);
        assert_eq!(run.blocks.len(), 4);
    }
}
