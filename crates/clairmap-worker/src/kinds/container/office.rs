//! docx 与 pptx 共用的 OOXML 文档部件读取（ADR-0038 D82、D88）：ZIP 部件清单与读取、关系表、外部引用、文档属性、宏、
//! 嵌入图片与对象、按顺序缓冲再发出的块列表、XML 事件的小工具。
//!
//! 与工作簿共用 [`super::workbook`] 的发射器（[`Emitter`]：外部引用去重、略去量、`member` / `metadata` / `code` 块）与
//! ZIP 条目摘要、炸弹判定（[`is_bomb`]，ADR-0036 D62 第 2 点）、VBA 模块的读取（[`emit_vba`]）。
//!
//! # 安全
//!
//! - 部件名与关系目标是不可信文本：只做 ZIP 内的条目查找，从不当作文件系统路径；
//! - 外部关系（`TargetMode="External"`）只记录，绝不访问（PRS-005，红线 3）；
//! - XML 用 `quick-xml` 的事件读取，不展开自定义实体、不读外部 DTD；层级用显式栈，不递归；
//! - 部件数至多 [`MAX_PARTS`]（D88 第 2 点，超出的条目不处理，标 `truncated`）；单个 XML 部件至多 [`XML_PART_MAX`]，
//!   命中炸弹判定或超过上限的部件跳过并标 `partial_failure` / `truncated`；
//! - 子文件的发送与限额由 [`ChildSink`] 管（流式读成员）。

use std::collections::HashMap;
use std::io::{Cursor, Read, Seek};

use clairmap_contracts::ir::{
    BlockKind, ChildRelation, ExternalRefKind, HiddenReason, Locator, MemberEntry, TextOrigin,
};
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use zip::ZipArchive;

use crate::frame::{ConnError, IrSink};
use crate::kinds::text::blocks::{BlockNo, BlockSpec};

use super::emit::{ChildOutcome, ChildSink, ChildSpec};
pub(super) use super::workbook::Emitter;
use super::workbook::{PART_MEMORY_MAX, ZipEntry, emit_vba, is_bomb};

/// 一个包里至多处理的部件数（D88 第 2 点）：再多的条目不处理，标 `truncated`。
pub(super) const MAX_PARTS: usize = 10_000;
/// 单个 XML 部件读进内存的上限（字节）：正文部件可能较大，与 vsdx 相同取 64 MiB。
pub(super) const XML_PART_MAX: u64 = 64 << 20;
/// 一组待发的块（一个顶层段落或表格、一张幻灯片）至多缓冲的块数；超出的不再收集，标 `truncated`。
const MAX_PENDING: usize = 1_000_000;
/// 缓冲块的父子层级上限：更深的（层层嵌套的表格）不再挂父块，直接平铺，免得超过核心的嵌套深度上限。
const MAX_NODE_DEPTH: u8 = 16;
/// 一个关系表至多读的关系数。
const MAX_RELS: usize = 100_000;
/// 自定义属性的条数上限。
const MAX_CUSTOM: usize = 1_024;

/// 一个打开的 OOXML 包：ZIP 归档与部件清单（至多 [`MAX_PARTS`] 个）。
pub(super) struct Package<R: Read + Seek> {
    archive: ZipArchive<R>,
    entries: Vec<ZipEntry>,
}

impl<R: Read + Seek> Package<R> {
    /// 打开 ZIP 并列出部件；不是 ZIP 或中央目录读不出时返回 `None`。部件数超过上限时标 `truncated`。
    pub(super) fn open<Sink: IrSink, Children: ChildSink>(
        reader: R,
        out: &mut Emitter<'_, '_, Sink, Children>,
    ) -> Option<Self> {
        let mut archive = ZipArchive::new(reader).ok()?;
        let mut entries = Vec::new();
        let len = archive.len();
        if len > MAX_PARTS {
            out.note_skipped(0);
        }
        for index in 0..len.min(MAX_PARTS) {
            let Ok(file) = archive.by_index_raw(index) else {
                out.note_partial();
                continue;
            };
            let mut name = String::from_utf8_lossy(file.name_raw()).replace('\0', "");
            if name.len() > 4096 {
                let mut end = 4096;
                while end > 0 && !name.is_char_boundary(end) {
                    end -= 1;
                }
                name.truncate(end);
            }
            entries.push(ZipEntry {
                index,
                name,
                size: file.size(),
                packed: file.compressed_size(),
                is_file: !file.is_dir(),
            });
        }
        Some(Self { archive, entries })
    }

    /// 按部件名找条目（ASCII 大小写不敏感）。
    pub(super) fn find(&self, name: &str) -> Option<&ZipEntry> {
        self.entries
            .iter()
            .find(|entry| entry.is_file && entry.name.eq_ignore_ascii_case(name))
    }

    /// 全部条目。
    pub(super) fn entries(&self) -> &[ZipEntry] {
        &self.entries
    }

    /// 读一个 XML 部件并解码。不存在时返回 `None`（不算失败）；炸弹、超限、读不出时返回 `None` 并标记。
    pub(super) fn read_xml<Sink: IrSink, Children: ChildSink>(
        &mut self,
        name: &str,
        out: &mut Emitter<'_, '_, Sink, Children>,
    ) -> Option<String> {
        let bytes = self.read_bytes(name, XML_PART_MAX, out)?;
        let (text, lossy) = decode_xml(&bytes);
        if lossy {
            out.note_partial();
        }
        Some(text)
    }

    /// 读一个部件的字节（至多 `max`）：不存在返回 `None`；炸弹标 `partial_failure`，超限标 `truncated`，读错标
    /// `partial_failure`。
    pub(super) fn read_bytes<Sink: IrSink, Children: ChildSink>(
        &mut self,
        name: &str,
        max: u64,
        out: &mut Emitter<'_, '_, Sink, Children>,
    ) -> Option<Vec<u8>> {
        let entry = self.find(name)?;
        let (index, size) = (entry.index, entry.size);
        if is_bomb(entry) {
            out.note_partial();
            out.note_skipped(size);
            return None;
        }
        if size > max {
            out.note_skipped(size);
            return None;
        }
        let Ok(file) = self.archive.by_index(index) else {
            out.note_partial();
            return None;
        };
        let mut data = Vec::new();
        let mut reader = file.take(size.saturating_add(1));
        match reader.read_to_end(&mut data) {
            Ok(_) if data.len() as u64 == size => Some(data),
            _ => {
                out.note_partial();
                None
            }
        }
    }

    /// 一个部件的关系表（`<dir>/_rels/<file>.rels`）；没有关系表时为空。
    pub(super) fn rels<Sink: IrSink, Children: ChildSink>(
        &mut self,
        part: &str,
        out: &mut Emitter<'_, '_, Sink, Children>,
    ) -> Vec<Rel> {
        let rels_part = rels_path(part);
        match self.read_xml(&rels_part, out) {
            Some(text) => parse_rels(&text, dirname(part), out),
            None => Vec::new(),
        }
    }

    /// 包级关系（`_rels/.rels`）里某类关系的目标部件；没有时用 `fallback`。
    pub(super) fn package_part<Sink: IrSink, Children: ChildSink>(
        &mut self,
        rel_suffix: &str,
        fallback: &str,
        out: &mut Emitter<'_, '_, Sink, Children>,
    ) -> String {
        let text = self.read_xml("_rels/.rels", out);
        let rels = text
            .map(|text| parse_rels(&text, "", out))
            .unwrap_or_default();
        rels.into_iter()
            .find(|rel| !rel.external && rel.is(rel_suffix) && self.find(&rel.target).is_some())
            .map(|rel| rel.target)
            .unwrap_or_else(|| fallback.to_owned())
    }
}

/// 一条关系。`target` 对内部关系是解析好的部件名（相对源部件所在目录），对外部关系是原样的目标。
pub(super) struct Rel {
    pub(super) id: String,
    pub(super) rel_type: String,
    pub(super) target: String,
    pub(super) external: bool,
}

impl Rel {
    /// 关系类型以 `/<suffix>` 结尾（ASCII 大小写不敏感；OOXML 过渡版与严格版的类型 URI 前缀不同）。
    pub(super) fn is(&self, suffix: &str) -> bool {
        let tail = self.rel_type.rsplit('/').next().unwrap_or("");
        tail.eq_ignore_ascii_case(suffix)
    }
}

/// 关系表按 id 建索引。
pub(super) fn rels_by_id(rels: &[Rel]) -> HashMap<&str, &Rel> {
    rels.iter().map(|rel| (rel.id.as_str(), rel)).collect()
}

fn parse_rels<Sink: IrSink, Children: ChildSink>(
    text: &str,
    base: &str,
    out: &mut Emitter<'_, '_, Sink, Children>,
) -> Vec<Rel> {
    let mut reader = reader(text);
    let mut rels = Vec::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) => {
                if local(e.name().as_ref()) != b"Relationship" {
                    continue;
                }
                if rels.len() >= MAX_RELS {
                    out.note_skipped(0);
                    break;
                }
                let (Some(id), Some(target)) = (attr(&e, b"Id"), attr(&e, b"Target")) else {
                    continue;
                };
                let external = attr(&e, b"TargetMode")
                    .is_some_and(|mode| mode.eq_ignore_ascii_case("External"));
                let target = if external {
                    target
                } else {
                    resolve(base, &target)
                };
                rels.push(Rel {
                    id,
                    rel_type: attr(&e, b"Type").unwrap_or_default(),
                    target,
                    external,
                });
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => {
                out.note_partial();
                break;
            }
        }
    }
    rels
}

/// `<dir>/<file>` 的关系表部件名。
pub(super) fn rels_path(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{part}.rels"),
    }
}

/// 部件所在目录（没有目录时为空）。
pub(super) fn dirname(part: &str) -> &str {
    part.rsplit_once('/').map_or("", |(dir, _)| dir)
}

/// 关系目标相对 `base` 目录解析成部件名（`/` 开头的是包内绝对路径）；`..` 不越过包根。
pub(super) fn resolve(base: &str, target: &str) -> String {
    let target = target.replace('\\', "/");
    let joined = if let Some(absolute) = target.strip_prefix('/') {
        absolute.to_owned()
    } else if base.is_empty() {
        target
    } else {
        format!("{base}/{target}")
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in joined.split('/') {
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

/// 外部目标的引用类型：`\\` 开头或 `file:` 协议的记 UNC（D82 第 1 点），否则取 `default`。
pub(super) fn external_kind(target: &str, default: ExternalRefKind) -> ExternalRefKind {
    let trimmed = target.trim();
    if trimmed.starts_with("\\\\")
        || trimmed.starts_with("//")
        || trimmed
            .get(..5)
            .is_some_and(|head| head.eq_ignore_ascii_case("file:"))
    {
        ExternalRefKind::UncPath
    } else {
        default
    }
}

/// 包里全部关系表中的外部关系（`TargetMode="External"`）：只记录，绝不访问（PRS-005）。附加模板记 `remote_template`，
/// 图片记 `external_image`，超链接记 `hyperlink`，其余（链接的 OLE 对象、框架、子文档等）记 `other`；目标是 UNC 或
/// `file:` 的一律记 `unc_path`（D82 第 1 点）。
pub(super) fn record_external_rels<R: Read + Seek, Sink: IrSink, Children: ChildSink>(
    pkg: &mut Package<R>,
    out: &mut Emitter<'_, '_, Sink, Children>,
) {
    let rels_parts: Vec<String> = pkg
        .entries()
        .iter()
        .filter(|entry| entry.is_file && ends_with_ignore_case(&entry.name, ".rels"))
        .map(|entry| entry.name.clone())
        .collect();
    for part in rels_parts {
        let Some(text) = pkg.read_xml(&part, out) else {
            continue;
        };
        for rel in parse_rels(&text, "", out) {
            if !rel.external {
                continue;
            }
            let default = if rel.is("attachedTemplate") {
                ExternalRefKind::RemoteTemplate
            } else if rel.is("image") {
                ExternalRefKind::ExternalImage
            } else if rel.is("hyperlink") {
                ExternalRefKind::Hyperlink
            } else {
                ExternalRefKind::Other
            };
            out.external_ref(external_kind(&rel.target, default), &rel.target);
        }
    }
}

/// 文档属性（D82 第 1 点）：`core.xml`、`app.xml` 的顶层叶子元素与 `custom.xml` 的自定义属性，各一个 `metadata`。
/// 常用名与工作簿一致（`author`、`last_modified_by`、`company`、`manager` 等），其余带 `core.` / `app.` 前缀，
/// 自定义属性为 `custom.<名字>`。
pub(super) fn emit_properties<R: Read + Seek, Sink: IrSink, Children: ChildSink>(
    pkg: &mut Package<R>,
    out: &mut Emitter<'_, '_, Sink, Children>,
) -> Result<(), ConnError> {
    let core = pkg.package_part("core-properties", "docProps/core.xml", out);
    if let Some(text) = pkg.read_xml(&core, out) {
        for (name, value) in top_level_leaves(&text, out) {
            let mapped = match name.as_str() {
                "creator" => "author".to_owned(),
                "lastModifiedBy" => "last_modified_by".to_owned(),
                "created" | "modified" | "title" | "subject" | "keywords" | "description"
                | "category" | "revision" => name.clone(),
                "contentStatus" => "content_status".to_owned(),
                "lastPrinted" => "last_printed".to_owned(),
                _ => format!("core.{name}"),
            };
            out.metadata(&mapped, &value)?;
        }
    }
    let app = pkg.package_part("extended-properties", "docProps/app.xml", out);
    if let Some(text) = pkg.read_xml(&app, out) {
        for (name, value) in top_level_leaves(&text, out) {
            let mapped = match name.as_str() {
                "Company" => "company".to_owned(),
                "Manager" => "manager".to_owned(),
                "Application" => "application".to_owned(),
                "AppVersion" => "app_version".to_owned(),
                "Template" => "template".to_owned(),
                _ => format!("app.{name}"),
            };
            out.metadata(&mapped, &value)?;
        }
    }
    let custom = pkg.package_part("custom-properties", "docProps/custom.xml", out);
    if let Some(text) = pkg.read_xml(&custom, out) {
        let properties = custom_properties(&text, out);
        if properties.len() > MAX_CUSTOM {
            out.note_skipped(0);
        }
        for (name, value) in properties.into_iter().take(MAX_CUSTOM) {
            out.metadata(&format!("custom.{name}"), &value)?;
        }
    }
    Ok(())
}

/// 根元素下一层的叶子元素：`(本地名, 文本)`，文本去掉首尾空白，空的不要。
fn top_level_leaves<Sink: IrSink, Children: ChildSink>(
    text: &str,
    out: &mut Emitter<'_, '_, Sink, Children>,
) -> Vec<(String, String)> {
    let mut reader = reader(text);
    let mut depth = 0_usize;
    let mut current: Option<(String, String, bool)> = None;
    let mut found = Vec::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                depth += 1;
                if depth == 2 {
                    let name = String::from_utf8_lossy(local(e.name().as_ref())).into_owned();
                    current = Some((name, String::new(), true));
                } else if depth > 2
                    && let Some((_, _, leaf)) = current.as_mut()
                {
                    *leaf = false;
                }
            }
            Ok(Event::End(_)) => {
                if depth == 2
                    && let Some((name, value, leaf)) = current.take()
                {
                    let value = value.trim();
                    if leaf && !value.is_empty() {
                        found.push((name, value.to_owned()));
                    }
                }
                depth = depth.saturating_sub(1);
            }
            Ok(Event::Text(t)) => {
                if depth == 2
                    && let Some((_, value, _)) = current.as_mut()
                {
                    push_text(value, t.as_ref());
                }
            }
            Ok(Event::GeneralRef(r)) => {
                if depth == 2
                    && let Some((_, value, _)) = current.as_mut()
                {
                    push_ref(value, r.as_ref());
                }
            }
            Ok(Event::CData(c)) => {
                if depth == 2
                    && let Some((_, value, _)) = current.as_mut()
                {
                    value.push_str(&String::from_utf8_lossy(c.as_ref()));
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => {
                out.note_partial();
                break;
            }
        }
    }
    found
}

/// `custom.xml`：`<property name="…"><vt:lpwstr>值</vt:lpwstr></property>`。
fn custom_properties<Sink: IrSink, Children: ChildSink>(
    text: &str,
    out: &mut Emitter<'_, '_, Sink, Children>,
) -> Vec<(String, String)> {
    let mut reader = reader(text);
    let mut current: Option<(String, String)> = None;
    let mut found = Vec::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                if local(e.name().as_ref()) == b"property" {
                    current = Some((attr(&e, b"name").unwrap_or_default(), String::new()));
                }
            }
            Ok(Event::End(e)) => {
                if local(e.name().as_ref()) == b"property"
                    && let Some((name, value)) = current.take()
                {
                    let value = value.trim();
                    if !name.is_empty() && !value.is_empty() {
                        found.push((name, value.to_owned()));
                    }
                }
            }
            Ok(Event::Text(t)) => {
                if let Some((_, value)) = current.as_mut() {
                    push_text(value, t.as_ref());
                }
            }
            Ok(Event::GeneralRef(r)) => {
                if let Some((_, value)) = current.as_mut() {
                    push_ref(value, r.as_ref());
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => {
                out.note_partial();
                break;
            }
        }
    }
    found
}

/// 宏（D82 第 1 点）：`has_macros` 一个 `metadata`；有 `vbaProject.bin` 时 VBA 模块各一个 `code` 块（`language = vba`，
/// 沿用工作簿的读取）。炸弹或超过 [`PART_MEMORY_MAX`] 的工程不读。
pub(super) fn emit_macros<R: Read + Seek, Sink: IrSink, Children: ChildSink>(
    pkg: &mut Package<R>,
    vba_part: Option<&str>,
    out: &mut Emitter<'_, '_, Sink, Children>,
) -> Result<(), ConnError> {
    let present = vba_part.is_some_and(|part| pkg.find(part).is_some());
    out.metadata("has_macros", if present { "true" } else { "false" })?;
    let Some(part) = vba_part.filter(|_| present) else {
        return Ok(());
    };
    let Some(bytes) = pkg.read_bytes(part, PART_MEMORY_MAX, out) else {
        return Ok(());
    };
    match calamine::vba::VbaProject::new(&mut Cursor::new(bytes)) {
        Ok(project) => emit_vba(out, &project)?,
        Err(_) => out.note_partial(),
    }
    Ok(())
}

/// 回传了的子文件：小写部件名 → 内容的 SHA-256（图片占位块的 `child_sha256`）。
pub(super) type SentChildren = HashMap<String, [u8; 32]>;

/// 回传了（或因限额、炸弹判定没回传）的一个子文件，供之后的 `member` 块用。
pub(super) struct ChildRecord {
    name: String,
    size: u64,
    packed: u64,
}

/// 回传的子文件：`media` 目录下的图片为 `embedded_image`（不是图片的为 `embedded_object`），`embeddings` 目录下的与
/// `extra` 里的部件（如 docx 的 `altChunk`）为 `embedded_object`（D82 第 3 点）。返回内容哈希（按小写部件名）与条目记录。
///
/// 包里没被引用的媒体文件也一并回传：它们同样是文件内容，藏在包里不显示的图片正是要看的线索。
pub(super) fn emit_children<R: Read + Seek, Sink: IrSink, Children: ChildSink>(
    pkg: &mut Package<R>,
    media_prefix: &str,
    embeddings_prefix: &str,
    extra: &[String],
    out: &mut Emitter<'_, '_, Sink, Children>,
) -> Result<(SentChildren, Vec<ChildRecord>), ConnError> {
    let mut sent = HashMap::new();
    let mut records = Vec::new();
    let mut picked: Vec<(usize, String, u64, u64, ChildRelation, bool)> = Vec::new();
    for entry in pkg.entries() {
        if !entry.is_file {
            continue;
        }
        let lower = entry.name.to_ascii_lowercase();
        let relation = if starts_with_ignore_case(&entry.name, media_prefix) {
            if is_image(&lower) {
                ChildRelation::EmbeddedImage
            } else {
                ChildRelation::EmbeddedObject
            }
        } else if starts_with_ignore_case(&entry.name, embeddings_prefix)
            || extra
                .iter()
                .any(|part| part.eq_ignore_ascii_case(&entry.name))
        {
            ChildRelation::EmbeddedObject
        } else {
            continue;
        };
        picked.push((
            entry.index,
            entry.name.clone(),
            entry.size,
            entry.packed,
            relation,
            is_bomb(entry),
        ));
    }
    for (index, name, size, packed, relation, bomb) in picked {
        records.push(ChildRecord {
            name: name.clone(),
            size,
            packed,
        });
        if bomb {
            out.note_partial();
            out.note_skipped_child(size);
            continue;
        }
        let mut file = match pkg.archive.by_index(index) {
            Ok(file) => file,
            Err(_) => {
                out.note_partial();
                continue;
            }
        };
        if file.encrypted() {
            out.note_partial();
            continue;
        }
        let spec = ChildSpec {
            name: name.clone(),
            name_raw: None,
            name_encoding: None,
            relation,
            modified: None,
            size,
        };
        match out.child(spec, &mut file)? {
            ChildOutcome::Sent(child) => {
                sent.insert(name.to_ascii_lowercase(), child.sha256);
            }
            ChildOutcome::Corrupt { .. } => out.note_partial(),
            ChildOutcome::Omitted { .. } => {}
        }
    }
    Ok((sent, records))
}

/// 每个子文件一个 `member` 块（D82 第 3 点）。
pub(super) fn emit_members<Sink: IrSink, Children: ChildSink>(
    records: &[ChildRecord],
    out: &mut Emitter<'_, '_, Sink, Children>,
) -> Result<(), ConnError> {
    for record in records {
        if out.stopped() {
            break;
        }
        out.member(
            &record.name,
            MemberEntry::File,
            Some(record.size),
            Some(record.packed),
        )?;
    }
    Ok(())
}

/// 图片占位块的种类（D82 第 3 点）：`child_sha256` 指向回传的图片子文件，没回传时省略。
pub(super) fn image_kind(sent: &SentChildren, entry: &str) -> BlockKind {
    BlockKind::Image {
        width: None,
        height: None,
        ocr: None,
        ocr_profile: None,
        child_sha256: sent
            .get(&entry.to_ascii_lowercase())
            .map(|digest| crate::input::hex(digest)),
        ocr_key: None,
        ocr_cached: false,
    }
}

// ---------------------------------------------------------------------------
// 缓冲的块
// ---------------------------------------------------------------------------

/// 一块待发的块：表格的行列数要等表格读完才知道，幻灯片的标题要排在最前面，所以一组块先缓冲再发。
/// 不实现 `Debug`：文本是资料内容。
struct Node {
    kind: BlockKind,
    text: String,
    locator: Locator,
    hidden: Option<HiddenReason>,
    parent: Option<usize>,
    depth: u8,
    /// 不发：合并单元格的延续格、没用上的占位。子块改挂到 `merged_into`。
    skip: bool,
    merged_into: Option<usize>,
    /// 没有文本、也没有子块时不发（空的表格单元格）。
    drop_if_empty: bool,
}

/// 一组待发的块。
pub(super) struct Nodes {
    list: Vec<Node>,
    overflow: bool,
}

impl Nodes {
    pub(super) fn new() -> Self {
        Self {
            list: Vec::new(),
            overflow: false,
        }
    }

    /// 加一块，返回它在本组里的下标；超过 [`MAX_PENDING`] 时不加，返回 `None`。
    pub(super) fn push(
        &mut self,
        kind: BlockKind,
        text: String,
        locator: Locator,
        hidden: Option<HiddenReason>,
        parent: Option<usize>,
    ) -> Option<usize> {
        if self.list.len() >= MAX_PENDING {
            self.overflow = true;
            return None;
        }
        let parent_depth = parent.and_then(|index| self.list.get(index).map(|node| node.depth));
        let (parent, depth) = match parent_depth {
            Some(depth) if depth < MAX_NODE_DEPTH => (parent, depth + 1),
            _ => (None, 0),
        };
        self.list.push(Node {
            kind,
            text,
            locator,
            hidden,
            parent,
            depth,
            skip: false,
            merged_into: None,
            drop_if_empty: false,
        });
        Some(self.list.len() - 1)
    }

    /// 取一块（改文本、行列数等）。
    pub(super) fn kind_mut(&mut self, index: usize) -> Option<&mut BlockKind> {
        self.list.get_mut(index).map(|node| &mut node.kind)
    }

    pub(super) fn text_mut(&mut self, index: usize) -> Option<&mut String> {
        self.list.get_mut(index).map(|node| &mut node.text)
    }

    pub(super) fn set_skip(&mut self, index: usize, skip: bool, merged_into: Option<usize>) {
        if let Some(node) = self.list.get_mut(index) {
            node.skip = skip;
            node.merged_into = merged_into;
        }
    }

    pub(super) fn set_drop_if_empty(&mut self, index: usize) {
        if let Some(node) = self.list.get_mut(index) {
            node.drop_if_empty = true;
        }
    }

    /// 本组全部块都带同一个隐藏原因（隐藏幻灯片上的块，D82 第 2 点），覆盖原有的原因。
    pub(super) fn set_all_hidden(&mut self, hidden: HiddenReason) {
        for node in &mut self.list {
            node.hidden = Some(hidden);
        }
    }

    /// 按顺序发出全部缓冲的块并清空；父块按本组下标换成发射器的块号。
    pub(super) fn flush<Sink: IrSink, Children: ChildSink>(
        &mut self,
        out: &mut Emitter<'_, '_, Sink, Children>,
    ) -> Result<(), ConnError> {
        if self.overflow {
            out.note_skipped(0);
            self.overflow = false;
        }
        let list = std::mem::take(&mut self.list);
        let mut has_child = vec![false; list.len()];
        for node in &list {
            if !node.skip
                && let Some(parent) = node.parent
                && let Some(slot) = has_child.get_mut(parent)
            {
                *slot = true;
            }
        }
        let mut numbers: Vec<Option<BlockNo>> = Vec::with_capacity(list.len());
        for (index, node) in list.into_iter().enumerate() {
            if node.skip
                || (node.drop_if_empty
                    && node.text.trim().is_empty()
                    && !has_child.get(index).copied().unwrap_or(false))
            {
                let target = node
                    .merged_into
                    .and_then(|target| numbers.get(target).copied().flatten());
                numbers.push(target);
                continue;
            }
            if out.stopped() {
                break;
            }
            let parent = node
                .parent
                .and_then(|parent| numbers.get(parent).copied().flatten());
            let spec = BlockSpec {
                kind: node.kind,
                text: node.text,
                locator: node.locator,
                parent,
                hidden: node.hidden,
                origin: TextOrigin::Native,
                confidence: None,
            };
            numbers.push(out.emit_block(spec)?);
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// XML 小工具
// ---------------------------------------------------------------------------

/// 一个按本模块约定配置的事件读取器：不裁剪文本、检查注释与结束标签、不展开空元素；自定义实体不展开（红线 3）。
pub(super) fn reader(text: &str) -> Reader<&[u8]> {
    let mut reader = Reader::from_str(text);
    let config = reader.config_mut();
    config.trim_text(false);
    config.check_comments = true;
    config.check_end_names = true;
    config.expand_empty_elements = false;
    reader
}

/// 本地名（去掉命名空间前缀）。
pub(super) fn local(name: &[u8]) -> &[u8] {
    match name.iter().rposition(|byte| *byte == b':') {
        Some(at) => &name[at + 1..],
        None => name,
    }
}

/// 取一个属性（按本地名，忽略前缀）。
pub(super) fn attr(element: &BytesStart<'_>, name: &[u8]) -> Option<String> {
    super::workbook::xml_attr(element, name)
}

/// 开关属性为“关”：`0`、`false`、`off`（ASCII 大小写不敏感）。没有该属性表示“开”。
pub(super) fn attr_is_off(element: &BytesStart<'_>, name: &[u8]) -> bool {
    attr(element, name).is_some_and(|value| {
        let value = value.trim();
        value == "0" || value.eq_ignore_ascii_case("false") || value.eq_ignore_ascii_case("off")
    })
}

/// 把一段文本事件的原始字节解码追加到 `buffer`：预定义实体与字符引用解出，自定义实体原样保留（不展开）。
pub(super) fn push_text(buffer: &mut String, raw: &[u8]) {
    let text = String::from_utf8_lossy(raw);
    let mut rest: &str = &text;
    while let Some(at) = rest.find('&') {
        buffer.push_str(&rest[..at]);
        let tail = &rest[at + 1..];
        match tail.find(';') {
            Some(semi) if semi <= 32 => {
                push_ref(buffer, &tail.as_bytes()[..semi]);
                rest = &tail[semi + 1..];
            }
            _ => {
                buffer.push('&');
                rest = tail;
            }
        }
    }
    buffer.push_str(rest);
}

/// 一个实体引用（不含 `&` 与 `;`）：预定义实体与字符引用解出，其余原样保留。
pub(super) fn push_ref(buffer: &mut String, name: &[u8]) {
    let name = String::from_utf8_lossy(name);
    let resolved = match name.as_ref() {
        "lt" => Some('<'),
        "gt" => Some('>'),
        "amp" => Some('&'),
        "apos" => Some('\''),
        "quot" => Some('"'),
        other => other.strip_prefix('#').and_then(|number| {
            let code = match number.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok(),
                None => number.parse::<u32>().ok(),
            };
            code.map(|code| char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER))
        }),
    };
    match resolved {
        Some(ch) => buffer.push(ch),
        None => {
            buffer.push('&');
            buffer.push_str(&name);
            buffer.push(';');
        }
    }
}

/// 部件按 XML 解码：UTF-8（可带 BOM），兼容 UTF-16 BOM。返回 `(文本, 是否有损)`。
fn decode_xml(bytes: &[u8]) -> (String, bool) {
    if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
        let encoding = if bytes[0] == 0xFF {
            clairmap_contracts::ir::TextEncoding::Utf16Le
        } else {
            clairmap_contracts::ir::TextEncoding::Utf16Be
        };
        let decoded = crate::kinds::text::encoding::decode_all(bytes, encoding);
        return (decoded.text, decoded.invalid);
    }
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(text) => (text.to_owned(), false),
        Err(_) => (String::from_utf8_lossy(bytes).into_owned(), true),
    }
}

pub(super) fn starts_with_ignore_case(value: &str, prefix: &str) -> bool {
    value
        .get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

fn ends_with_ignore_case(value: &str, suffix: &str) -> bool {
    value
        .len()
        .checked_sub(suffix.len())
        .and_then(|start| value.get(start..))
        .is_some_and(|tail| tail.eq_ignore_ascii_case(suffix))
}

fn is_image(lower: &str) -> bool {
    let extension = lower.rsplit('.').next().unwrap_or("");
    matches!(
        extension,
        "png"
            | "jpg"
            | "jpeg"
            | "jpe"
            | "gif"
            | "bmp"
            | "dib"
            | "tif"
            | "tiff"
            | "webp"
            | "emf"
            | "wmf"
            | "svg"
            | "ico"
            | "wdp"
            | "jxr"
    )
}

/// 测试共用：内存里的 ZIP 输入、子文件去处与一次解析的运行。
#[cfg(test)]
pub(super) mod test_support {
    use std::io::{Cursor, Read, Write};

    use clairmap_contracts::ir::{BlockKind, ChildRef, ChildRelation, ExternalRefKind};
    use clairmap_contracts::worker::{FrameKind, IrRefs, Task, TaskKind, WireBlock};
    use zip::write::SimpleFileOptions;

    use crate::emit::IrEmitter;
    use crate::emit::tests::{MemorySink, decode_blocks, limits};
    use crate::frame::ConnError;
    use crate::kinds::container::emit::{ChildOutcome, ChildSent, ChildSink, ChildSpec};
    use crate::kinds::container::input::{BlockSource, InputError, SeekableInput, single_read_max};
    use crate::kinds::container::passwords::Candidates;
    use crate::kinds::container::{Outcome, ParserContext};
    use crate::kinds::text::blocks::BlockEmitter;

    /// 内存里的字节源。
    pub(crate) struct MemorySource {
        data: Vec<u8>,
    }

    impl BlockSource for MemorySource {
        fn fetch(&mut self, offset: u64, len: u32) -> Result<Vec<u8>, InputError> {
            let start = usize::try_from(offset).unwrap_or(usize::MAX);
            let end = start.saturating_add(len as usize);
            self.data
                .get(start..end)
                .map(<[u8]>::to_vec)
                .ok_or(InputError::Broken)
        }
    }

    /// 内存里的子文件去处。
    #[derive(Default)]
    pub(crate) struct MemoryChildren {
        pub(crate) entries: Vec<(String, ChildRelation, Vec<u8>)>,
        refs: Vec<ChildRef>,
    }

    impl ChildSink for MemoryChildren {
        fn reserve(&mut self, size: u64) -> bool {
            self.entries.len() < 1000 && size <= 64 << 20
        }
        fn emit(
            &mut self,
            spec: ChildSpec,
            data: &mut dyn Read,
        ) -> Result<ChildOutcome, ConnError> {
            if !self.reserve(spec.size) {
                return Ok(ChildOutcome::Omitted { bytes: spec.size });
            }
            let mut contents = Vec::new();
            data.take(spec.size)
                .read_to_end(&mut contents)
                .map_err(|_| ConnError::Broken)?;
            let index = self.entries.len() as u32;
            self.refs.push(ChildRef {
                name: spec.name.clone(),
                sha256: crate::input::sha256_hex(&contents),
                size: spec.size,
                relation: spec.relation,
                name_raw: None,
                name_encoding: None,
                modified: spec.modified,
            });
            use sha2::Digest as _;
            let sha256: [u8; 32] = sha2::Sha256::digest(&contents).into();
            self.entries.push((spec.name, spec.relation, contents));
            Ok(ChildOutcome::Sent(ChildSent {
                index,
                sha256,
                size: spec.size,
            }))
        }
        fn refs(&self) -> Vec<ChildRef> {
            self.refs.clone()
        }
        fn sent(&self) -> u32 {
            self.entries.len() as u32
        }
        fn omitted(&self) -> u32 {
            0
        }
        fn omitted_bytes(&self) -> u64 {
            0
        }
    }

    pub(crate) fn zip_of(entries: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, data) in entries {
            writer.start_file(*name, options).expect("条目");
            writer.write_all(data).expect("写条目");
        }
        writer.finish().expect("完成 ZIP").into_inner()
    }

    /// 关系表部件：`(id, 类型后缀, 目标, 是否外部)`；类型写成过渡版的完整 URI。
    pub(crate) fn rels_xml(relationships: &[(&str, &str, &str, bool)]) -> Vec<u8> {
        let mut xml = String::from(
            "<?xml version=\"1.0\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">",
        );
        for (id, kind, target, external) in relationships {
            let mode = if *external {
                " TargetMode=\"External\""
            } else {
                ""
            };
            let kind = if kind.starts_with("http") {
                (*kind).to_owned()
            } else {
                format!(
                    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}"
                )
            };
            xml.push_str(&format!(
                "<Relationship Id=\"{id}\" Type=\"{kind}\" Target=\"{target}\"{mode}/>"
            ));
        }
        xml.push_str("</Relationships>");
        xml.into_bytes()
    }

    /// 块类型的 JSON 形式：`BlockKind` 不实现 `Debug`，测试里按它比较，失败时能看到差在哪。
    pub(crate) fn kind(kind: &BlockKind) -> String {
        serde_json::to_string(kind).expect("块类型可序列化")
    }

    /// 一次解析的结果。
    pub(crate) struct Run {
        pub(crate) outcome: Outcome,
        pub(crate) blocks: Vec<WireBlock>,
        pub(crate) refs: Vec<(ExternalRefKind, String)>,
        pub(crate) children: MemoryChildren,
    }

    /// 解析器入口的签名（docx / pptx 相同）。
    pub(crate) type ParseFn = fn(
        &mut SeekableInput<MemorySource>,
        &mut BlockEmitter<'_, MemorySink>,
        &mut MemorySink,
        &mut MemoryChildren,
        &ParserContext<'_>,
    ) -> Result<Outcome, ConnError>;

    /// 把 `data` 交给 `parse` 跑一遍。
    pub(crate) fn run_bytes(parse: ParseFn, data: Vec<u8>, hint: &str) -> Run {
        let task = Task {
            ocr: None,
            task_id: "01900000-0000-7000-8000-000000000000".into(),
            task_kind: TaskKind::Parse,
            input_len: data.len() as u64,
            input_sha256: crate::input::sha256_hex(&data),
            format_hint: Some(hint.into()),
            read_block: 65_536,
            limits: limits(),
            passwords: None,
            yara: None,
        };
        let mut sink = MemorySink {
            max_frame: task.limits.max_frame as usize,
            ..MemorySink::default()
        };
        let mut children = MemoryChildren::default();
        let outcome = {
            let mut emitter = IrEmitter::new(&task.limits);
            let outcome = {
                let mut blocks = BlockEmitter::new(&mut emitter);
                let mut source = SeekableInput::new(
                    MemorySource { data },
                    task.input_len,
                    task.read_block,
                    single_read_max(&task),
                );
                let context = ParserContext {
                    task: &task,
                    passwords: Candidates::new(&task),
                };
                parse(&mut source, &mut blocks, &mut sink, &mut children, &context)
                    .expect("会话不该出错")
            };
            emitter.finish(&mut sink).expect("finish");
            outcome
        };
        let mut refs = Vec::new();
        for (kind, payload) in &sink.frames {
            if *kind == FrameKind::IrRefs {
                let batch: IrRefs = serde_json::from_slice(payload).expect("ir-refs");
                refs.extend(
                    batch
                        .external_refs
                        .into_iter()
                        .map(|reference| (reference.kind, reference.target)),
                );
            }
        }
        Run {
            outcome,
            blocks: decode_blocks(&sink.frames),
            refs,
            children,
        }
    }
}
