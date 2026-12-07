//! `clairmap.ppt`：ppt、pps、dps（OLE 的 `PowerPoint Document` 流，ADR-0038 D81 第 5 点、D82 第 4 点、D88 第 3 点）。
//!
//! # 读取
//!
//! 1. `Current User` 流的 `CurrentUserAtom` 给最近一次保存的 `UserEditAtom`；沿 `offsetLastEdit` 往前把各次保存的
//!    `PersistDirectoryAtom` 合起来（新的覆盖旧的），得到持久对象号 → 流内偏移的表。`DocumentContainer` 是
//!    `docPersistIdRef` 指的那条记录。读不出这条链时退回按顺序扫流的顶层记录（取最后一个 `DocumentContainer`）。
//! 2. 记录树：8 字节的头（版本与实例、类型、长度）；容器的嵌套至多 64 层，记录长度越出所在容器即停这一支并标
//!    `partial_failure`（D88 第 3 点），其余分支照常读。
//!
//! # 映射
//!
//! 1. 幻灯片按 `DocumentContainer` 里 `SlideListWithText`（实例 0）的 `SlidePersistAtom` 顺序，`locator.slide` 从 1 起。
//!    每张：列表里该张的文本原子（`TextCharsAtom` 为 UTF-16，`TextBytesAtom` 为 8 位）按 `TextHeaderAtom` 的类型分：
//!    标题（Title、CenterTitle）为一个 `heading`（1 级），排在本张最前；其余按段落标记（0x0D）分成 `paragraph`。
//!    幻灯片自己的绘图（`PPDrawing` 里形状的 `ClientTextbox`）里不在列表中的文字（普通文本框）随后，与列表里相同的
//!    文字去重。
//! 2. 备注：`Notes` 容器（`NotesAtom` 指回幻灯片的标识）的绘图里的文字，与备注列表（实例 2）里的文本原子，合为一个
//!    `notes` 块。
//! 3. 隐藏幻灯片（`SlideShowSlideInfoAtom` 的 `fHidden`）上的全部块带 `hidden = slide`。
//! 4. 母版：母版列表（实例 1）的文本原子，与母版绘图里非占位符（“其他”类型）的文字为 `paragraph`
//!    （`locator.member = MainMaster`），放在幻灯片之后；母版标题、正文占位符里的模板提示语不读。页眉页脚
//!    （`HeadersFooters` 里的 `CString`）同样为 `paragraph`。
//! 5. 外部引用只记录（PRS-005）：`ExHyperlink` 的目标记 `hyperlink`，链接的 OLE 对象（`ExOleLink`）里像路径的
//!    字符串记 `other`；UNC 与 `file:` 记 `unc_path`。
//! 6. 嵌入：`Pictures` 流里的 OfficeArt BLIP 回传为 `embedded_image`（见 [`super::legacy::scan_blips`]），
//!    `ExOleObjStg`（压缩时先解压）回传为 `embedded_object`；VBA 工程（`VBAInfoAtom` 指的 `ExOleObjStg`）读成 `code`
//!    块，不回传。图片占位块与 `member` 块在文档末尾。
//! 7. 加密（`CurrentUserAtom` 的加密标记、`UserEditAtom` 的加密会话、`CryptSession10Container`、`EncryptedSummary`
//!    流）：只识别，标 `encrypted`，不解密，也不做字符串兜底。
//! 8. 结构读不出（没有 `DocumentContainer`、也找不到幻灯片）：对 `PowerPoint Document` 流做字符串兜底，标
//!    `unparsed_format` 与 `partial_failure`。

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read, Seek};

use cfb::CompoundFile;
use clairmap_contracts::ir::{BlockKind, ExternalRefKind, HiddenReason, Locator, QualityFlag};
use clairmap_contracts::worker::DoneStatus;

use super::emit::ChildSink;
use super::input::{BlockSource, SeekableInput};
use super::legacy::{self, EmbeddedSet, u16_at, u32_at};
use super::office::{self, Emitter, Nodes};
use super::{Outcome, ParserContext};
use crate::frame::{ConnError, IrSink};
use crate::kinds::text::blocks::BlockEmitter;

/// 记录的嵌套上限（D88 第 3 点）。
const MAX_DEPTH: usize = 64;
/// `UserEditAtom` 链的长度上限（成环的链到此为止）。
const MAX_EDITS: usize = 4_096;
/// 持久对象表的条目上限。
const MAX_PERSIST: usize = 1_000_000;
/// 幻灯片张数上限。
const MAX_SLIDES: usize = 100_000;

const RT_DOCUMENT: u16 = 0x03E8;
const RT_SLIDE: u16 = 0x03EE;
const RT_NOTES: u16 = 0x03F0;
const RT_NOTES_ATOM: u16 = 0x03F1;
const RT_SLIDE_PERSIST_ATOM: u16 = 0x03F3;
const RT_MAIN_MASTER: u16 = 0x03F8;
const RT_SLIDE_SHOW_INFO: u16 = 0x03F9;
const RT_VBA_INFO: u16 = 0x03FF;
const RT_VBA_INFO_ATOM: u16 = 0x0400;
const RT_EX_OBJ_LIST: u16 = 0x0409;
const RT_PP_DRAWING: u16 = 0x040C;
const RT_TEXT_HEADER: u16 = 0x0F9F;
const RT_TEXT_CHARS: u16 = 0x0FA0;
const RT_TEXT_BYTES: u16 = 0x0FA8;
const RT_CSTRING: u16 = 0x0FBA;
const RT_EX_OLE_LINK: u16 = 0x0FCE;
const RT_EX_HYPERLINK: u16 = 0x0FD7;
const RT_HEADERS_FOOTERS: u16 = 0x0FD9;
const RT_SLIDE_LIST_WITH_TEXT: u16 = 0x0FF0;
const RT_USER_EDIT: u16 = 0x0FF5;
const RT_EX_OLE_OBJ_STG: u16 = 0x1011;
const RT_PERSIST_DIRECTORY: u16 = 0x1772;
const RT_CRYPT_SESSION: u16 = 0x2F14;
const RT_CLIENT_TEXTBOX: u16 = 0xF00D;

/// `CurrentUserAtom.headerToken`：加密的文档。
const TOKEN_ENCRYPTED: u32 = 0xF3D1_C4DF;

/// 文本类型（`TextHeaderAtom`）。
const TEXT_TITLE: u32 = 0;
const TEXT_NOTES: u32 = 2;
const TEXT_OTHER: u32 = 4;
const TEXT_CENTER_TITLE: u32 = 6;

/// 解析一份演示文稿。见模块文档。
pub(crate) fn parse<S, Sink, Children>(
    source: &mut SeekableInput<S>,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    children: &mut Children,
    context: &ParserContext<'_>,
) -> Result<Outcome, ConnError>
where
    S: BlockSource,
    Sink: IrSink,
    Children: ChildSink,
{
    let mut out = Emitter::new(emitter, sink, children, context.task);
    let mut extra = Vec::new();
    match legacy::open(&mut *source) {
        Some(mut file) => parse_file(&mut file, &mut out, &mut extra)?,
        None => out.note_partial(),
    }
    if source.quota_exhausted() {
        out.note_skipped(source.len().saturating_sub(source.pos()));
    }
    let (mut quality, stats) = out.finish()?;
    for flag in extra {
        if !quality.contains(&flag) {
            quality.push(flag);
        }
    }
    Ok(Outcome {
        status: DoneStatus::Ok,
        redirect_to: None,
        quality,
        stats,
        password_index: None,
    })
}

fn parse_file<F, Sink, Children>(
    file: &mut CompoundFile<F>,
    out: &mut Emitter<'_, '_, Sink, Children>,
    extra: &mut Vec<QualityFlag>,
) -> Result<(), ConnError>
where
    F: Read + Seek,
    Sink: IrSink,
    Children: ChildSink,
{
    legacy::emit_properties(file, out)?;
    let Some(data) = legacy::read_stream(file, "PowerPoint Document", legacy::STREAM_MAX, out)
    else {
        out.note_partial();
        return Ok(());
    };
    let current = legacy::read_stream(file, "Current User", 4096, out);
    let mut doc = Doc::new(&data);
    let edit = current
        .as_deref()
        .and_then(|current| doc.load_persist(current));

    // 加密：只识别（D82 第 4 点）
    let encrypted = current
        .as_deref()
        .and_then(|current| u32_at(current, 12))
        .is_some_and(|token| token == TOKEN_ENCRYPTED)
        || edit.as_ref().is_some_and(|edit| edit.crypt_session)
        || file.is_stream("EncryptedSummary")
        || doc
            .document
            .as_ref()
            .is_some_and(|document| doc.has_child(document, RT_CRYPT_SESSION));
    if encrypted {
        out.metadata("office.encryption.detected", "true")?;
        out.metadata("office.encryption.version", "rc4_cryptoapi")?;
        extra.push(QualityFlag::Encrypted);
        return Ok(());
    }

    let model = doc.read_document();
    // 宏
    out.metadata(
        "has_macros",
        if model.vba.is_some() { "true" } else { "false" },
    )?;
    if let Some(persist) = model.vba
        && let Some(bytes) = doc.ole_object(persist, out)
    {
        legacy::emit_vba_bytes(&bytes, out)?;
    }
    for (kind, target) in &model.refs {
        out.external_ref(*kind, target);
    }

    // 幻灯片数（`doc show` 用，ADR-0038 D89 第 1 点）：读出了文档记录时才有
    if model.document.is_some() {
        out.metadata("slide_count", &model.slides.len().to_string())?;
    }
    let produced = emit_slides(&mut doc, &model, out)?;
    if doc.broken {
        out.note_partial();
    }
    if model.document.is_none() || (model.slides.is_empty() && !produced) {
        out.note_partial();
        extra.push(QualityFlag::UnparsedFormat);
        legacy::emit_strings(&data, "PowerPoint Document", out)?;
    }

    // 嵌入图片与对象
    let mut embedded = EmbeddedSet::default();
    if let Some(pictures) = legacy::read_stream(file, "Pictures", legacy::SIDE_STREAM_MAX, out) {
        legacy::scan_blips(&pictures, "Pictures", &mut embedded, out)?;
    }
    let vba_offset = model
        .vba
        .and_then(|persist| doc.persist.get(&persist).copied());
    for offset in doc.records_of(RT_EX_OLE_OBJ_STG) {
        if out.stopped() {
            break;
        }
        if Some(offset) == vba_offset {
            continue;
        }
        let Some(bytes) = doc.ole_object_at(offset, out) else {
            continue;
        };
        let label = format!("ExOleObjStg/{}", embedded.next_object());
        match legacy::open(Cursor::new(&bytes[..])) {
            Some(mut object) => {
                legacy::emit_ole_storage(
                    &mut object,
                    "",
                    &label,
                    Some(&bytes),
                    &mut embedded,
                    out,
                )?;
            }
            None => {
                embedded.send(
                    format!("{label}.bin"),
                    clairmap_contracts::ir::ChildRelation::EmbeddedObject,
                    &bytes,
                    out,
                )?;
            }
        }
    }
    embedded.emit_blocks(out)
}

// ---------------------------------------------------------------------------
// 记录
// ---------------------------------------------------------------------------

/// 一条记录：头的版本、实例、类型，正文的字节区间。
#[derive(Clone, Copy)]
struct Rec {
    ver: u16,
    inst: u16,
    typ: u16,
    body: usize,
    end: usize,
}

impl Rec {
    fn is_container(&self) -> bool {
        self.ver == 0xF
    }
}

/// `at` 处的记录头；越出 `limit` 时返回 `None`。
fn record_at(data: &[u8], at: usize, limit: usize) -> Option<Rec> {
    let ver_inst = u16_at(data, at)?;
    let typ = u16_at(data, at + 2)?;
    let len = u32_at(data, at + 4)? as usize;
    let body = at.checked_add(8)?;
    let end = body.checked_add(len)?;
    if end > limit.min(data.len()) {
        return None;
    }
    Some(Rec {
        ver: ver_inst & 0xF,
        inst: ver_inst >> 4,
        typ,
        body,
        end,
    })
}

/// 读到的文档。
struct Doc<'a> {
    data: &'a [u8],
    /// 持久对象号 → 流内偏移。
    persist: HashMap<u32, usize>,
    document: Option<Rec>,
    /// 有记录越界或嵌套过深（已停那一支）。
    broken: bool,
}

/// 最近一次保存的 `UserEditAtom` 里用到的两项。
struct Edit {
    crypt_session: bool,
}

/// 从 `DocumentContainer` 读出的结构。
struct Model {
    document: Option<Rec>,
    slides: Vec<ListEntry>,
    notes: Vec<ListEntry>,
    masters: Vec<ListEntry>,
    vba: Option<u32>,
    refs: Vec<(ExternalRefKind, String)>,
    headers_footers: Vec<String>,
}

/// `SlideListWithText` 的一项：持久对象号、幻灯片标识与列表里的文本 `(类型, 文本)`。
struct ListEntry {
    persist: u32,
    slide_id: u32,
    texts: Vec<(u32, String)>,
}

impl<'a> Doc<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            persist: HashMap::new(),
            document: None,
            broken: false,
        }
    }

    /// 一个容器的直接子记录；越界的那条及其后的不再读（标记）。
    fn children(&mut self, parent: &Rec) -> Vec<Rec> {
        self.children_in(parent.body, parent.end)
    }

    fn children_in(&mut self, start: usize, end: usize) -> Vec<Rec> {
        let mut list = Vec::new();
        let mut at = start;
        while at.saturating_add(8) <= end {
            match record_at(self.data, at, end) {
                Some(rec) => {
                    at = rec.end;
                    list.push(rec);
                }
                None => {
                    self.broken = true;
                    break;
                }
            }
        }
        list
    }

    fn has_child(&self, parent: &Rec, typ: u16) -> bool {
        let mut at = parent.body;
        while let Some(rec) = record_at(self.data, at, parent.end) {
            if rec.typ == typ {
                return true;
            }
            at = rec.end;
        }
        false
    }

    /// 按先序遍历 `root` 之下的记录（不含它自己），`visit` 返回真时进入容器。嵌套至多 [`MAX_DEPTH`] 层。
    fn walk(&mut self, root: &Rec, visit: &mut dyn FnMut(&Rec) -> bool) {
        let mut stack: Vec<(usize, usize, usize)> = vec![(root.body, root.end, 1)];
        while let Some((at, end, depth)) = stack.pop() {
            if at.saturating_add(8) > end {
                continue;
            }
            let Some(rec) = record_at(self.data, at, end) else {
                self.broken = true;
                continue;
            };
            stack.push((rec.end, end, depth));
            if visit(&rec) && rec.is_container() {
                if depth >= MAX_DEPTH {
                    self.broken = true;
                } else {
                    stack.push((rec.body, rec.end, depth + 1));
                }
            }
        }
    }

    /// 持久对象表：`CurrentUserAtom` → `UserEditAtom` 链 → 各次的 `PersistDirectoryAtom`。读不出时为空并返回 `None`。
    fn load_persist(&mut self, current: &[u8]) -> Option<Edit> {
        let mut offset = u32_at(current, 16)? as usize;
        let first = record_at(self.data, offset, self.data.len())?;
        if first.typ != RT_USER_EDIT {
            return None;
        }
        let doc_ref = u32_at(self.data, first.body + 16)?;
        let crypt_session = first.end - first.body >= 32
            && u32_at(self.data, first.body + 28).is_some_and(|id| id != 0);
        let mut seen = HashSet::new();
        while seen.insert(offset) && seen.len() <= MAX_EDITS {
            let Some(edit) = record_at(self.data, offset, self.data.len()) else {
                self.broken = true;
                break;
            };
            if edit.typ != RT_USER_EDIT {
                self.broken = true;
                break;
            }
            let (Some(last), Some(directory)) = (
                u32_at(self.data, edit.body + 8),
                u32_at(self.data, edit.body + 12),
            ) else {
                break;
            };
            self.load_directory(directory as usize);
            if last == 0 {
                break;
            }
            offset = last as usize;
        }
        if let Some(at) = self.persist.get(&doc_ref).copied()
            && let Some(rec) = record_at(self.data, at, self.data.len())
            && rec.typ == RT_DOCUMENT
        {
            self.document = Some(rec);
        }
        Some(Edit { crypt_session })
    }

    fn load_directory(&mut self, offset: usize) {
        let Some(rec) = record_at(self.data, offset, self.data.len()) else {
            self.broken = true;
            return;
        };
        if rec.typ != RT_PERSIST_DIRECTORY {
            self.broken = true;
            return;
        }
        let mut at = rec.body;
        while at + 4 <= rec.end && self.persist.len() < MAX_PERSIST {
            let Some(info) = u32_at(self.data, at) else {
                break;
            };
            let first = info & 0x000F_FFFF;
            let count = (info >> 20) as usize;
            at += 4;
            for index in 0..count {
                if at + 4 > rec.end {
                    self.broken = true;
                    return;
                }
                let Some(target) = u32_at(self.data, at) else {
                    return;
                };
                at += 4;
                // 新的一次保存先读：已有的不覆盖
                self.persist
                    .entry(first.saturating_add(index as u32))
                    .or_insert(target as usize);
            }
        }
    }

    /// 持久对象号指的记录（类型对得上才算）。
    fn persist_record(&self, persist: u32, typ: u16) -> Option<Rec> {
        let at = *self.persist.get(&persist)?;
        record_at(self.data, at, self.data.len()).filter(|rec| rec.typ == typ)
    }

    /// 某类型的全部记录的偏移：持久对象表里的，读不出持久对象表时按顺序扫顶层记录。
    fn records_of(&mut self, typ: u16) -> Vec<usize> {
        let mut found: Vec<usize> = if self.persist.is_empty() {
            self.children_in(0, self.data.len())
                .into_iter()
                .filter(|rec| rec.typ == typ)
                .map(|rec| rec.body - 8)
                .collect()
        } else {
            self.persist
                .values()
                .copied()
                .filter(|at| {
                    record_at(self.data, *at, self.data.len()).is_some_and(|rec| rec.typ == typ)
                })
                .collect()
        };
        found.sort_unstable();
        found.dedup();
        found
    }

    /// `ExOleObjStg` 的内容（压缩的先解压）。
    fn ole_object(
        &self,
        persist: u32,
        out: &mut Emitter<'_, '_, impl IrSink, impl ChildSink>,
    ) -> Option<Vec<u8>> {
        let at = *self.persist.get(&persist)?;
        self.ole_object_at(at, out)
    }

    fn ole_object_at(
        &self,
        at: usize,
        out: &mut Emitter<'_, '_, impl IrSink, impl ChildSink>,
    ) -> Option<Vec<u8>> {
        let rec = record_at(self.data, at, self.data.len())?;
        if rec.typ != RT_EX_OLE_OBJ_STG {
            return None;
        }
        let body = &self.data[rec.body..rec.end];
        if rec.inst == 1 {
            let size = u32_at(body, 0)?;
            match legacy::inflate(&body[4..], u64::from(size).min(legacy::BLOB_MAX)) {
                Some(bytes) => Some(bytes),
                None => {
                    out.note_partial();
                    None
                }
            }
        } else {
            Some(body.to_vec())
        }
    }

    /// `DocumentContainer`：三个 `SlideListWithText`、宏、外部对象、页眉页脚。没有持久对象表时取顺序扫到的最后一个。
    fn read_document(&mut self) -> Model {
        if self.document.is_none() {
            self.document = self
                .children_in(0, self.data.len())
                .into_iter()
                .rfind(|rec| rec.typ == RT_DOCUMENT);
        }
        let mut model = Model {
            document: self.document,
            slides: Vec::new(),
            notes: Vec::new(),
            masters: Vec::new(),
            vba: None,
            refs: Vec::new(),
            headers_footers: Vec::new(),
        };
        let Some(document) = self.document else {
            return model;
        };
        for child in self.children(&document) {
            match child.typ {
                RT_SLIDE_LIST_WITH_TEXT => {
                    let entries = self.slide_list(&child);
                    match child.inst {
                        0 => model.slides.extend(entries),
                        1 => model.masters.extend(entries),
                        2 => model.notes.extend(entries),
                        _ => {}
                    }
                }
                RT_VBA_INFO => {
                    for atom in self.children(&child) {
                        if atom.typ == RT_VBA_INFO_ATOM
                            && let Some(persist) = u32_at(self.data, atom.body)
                            && u32_at(self.data, atom.body + 4).is_some_and(|flag| flag != 0)
                        {
                            model.vba = Some(persist);
                        }
                    }
                }
                RT_EX_OBJ_LIST => self.external_objects(&child, &mut model.refs),
                RT_HEADERS_FOOTERS => {
                    for atom in self.children(&child) {
                        if atom.typ == RT_CSTRING && atom.inst != 0 {
                            let text = utf16(&self.data[atom.body..atom.end]);
                            if !text.trim().is_empty() {
                                model.headers_footers.push(text);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        if model.slides.len() > MAX_SLIDES {
            model.slides.truncate(MAX_SLIDES);
            self.broken = true;
        }
        model
    }

    fn slide_list(&mut self, list: &Rec) -> Vec<ListEntry> {
        let mut entries: Vec<ListEntry> = Vec::new();
        let mut kind = TEXT_OTHER;
        for child in self.children(list) {
            match child.typ {
                RT_SLIDE_PERSIST_ATOM => {
                    entries.push(ListEntry {
                        persist: u32_at(self.data, child.body).unwrap_or(0),
                        slide_id: u32_at(self.data, child.body + 12).unwrap_or(0),
                        texts: Vec::new(),
                    });
                    kind = TEXT_OTHER;
                }
                RT_TEXT_HEADER => kind = u32_at(self.data, child.body).unwrap_or(TEXT_OTHER),
                RT_TEXT_CHARS | RT_TEXT_BYTES => {
                    if let Some(entry) = entries.last_mut() {
                        entry.texts.push((kind, text_of(self.data, &child)));
                    }
                }
                _ => {}
            }
        }
        entries
    }

    /// `ExObjList`：超链接与链接的 OLE 对象的目标（只记录，PRS-005）。
    fn external_objects(&mut self, list: &Rec, refs: &mut Vec<(ExternalRefKind, String)>) {
        for object in self.children(list) {
            match object.typ {
                RT_EX_HYPERLINK => {
                    for atom in self.children(&object) {
                        if atom.typ == RT_CSTRING && atom.inst == 1 {
                            let target = utf16(&self.data[atom.body..atom.end]);
                            let target = target.trim();
                            if !target.is_empty() {
                                refs.push((
                                    office::external_kind(target, ExternalRefKind::Hyperlink),
                                    target.to_owned(),
                                ));
                            }
                        }
                    }
                }
                RT_EX_OLE_LINK => {
                    for atom in self.children(&object) {
                        if atom.typ == RT_CSTRING {
                            let target = utf16(&self.data[atom.body..atom.end]);
                            let target = target.trim();
                            if target.contains(['\\', '/']) || target.contains(':') {
                                refs.push((
                                    office::external_kind(target, ExternalRefKind::Other),
                                    target.to_owned(),
                                ));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// 一个幻灯片 / 备注 / 母版容器的绘图里各文本框的 `(类型, 文本)`，按形状顺序。
    fn drawing_texts(&mut self, container: &Rec) -> Vec<(u32, String)> {
        let mut boxes: Vec<Rec> = Vec::new();
        self.walk(container, &mut |rec| {
            if rec.typ == RT_CLIENT_TEXTBOX {
                boxes.push(*rec);
                return false;
            }
            // 进入绘图与 OfficeArt 容器；别的容器（备注里的幻灯片引用等）也不深
            rec.typ == RT_PP_DRAWING || rec.typ >= 0xF000
        });
        let mut texts = Vec::new();
        for textbox in boxes {
            let mut kind = TEXT_OTHER;
            for atom in self.children(&textbox) {
                match atom.typ {
                    RT_TEXT_HEADER => kind = u32_at(self.data, atom.body).unwrap_or(TEXT_OTHER),
                    RT_TEXT_CHARS | RT_TEXT_BYTES => texts.push((kind, text_of(self.data, &atom))),
                    _ => {}
                }
            }
        }
        texts
    }

    /// 幻灯片是否隐藏（`SlideShowSlideInfoAtom` 的标志位 `fHidden`）。
    fn slide_hidden(&mut self, slide: &Rec) -> bool {
        self.children(slide).iter().any(|atom| {
            atom.typ == RT_SLIDE_SHOW_INFO
                && u16_at(self.data, atom.body + 10).is_some_and(|flags| flags & 0x0004 != 0)
        })
    }

    /// 全部 `Notes` 容器：所属幻灯片的标识（`NotesAtom.slideIdRef`）→ 容器。
    fn notes_by_slide(&mut self) -> HashMap<u32, Rec> {
        let mut map = HashMap::new();
        for at in self.records_of(RT_NOTES) {
            let Some(notes) = record_at(self.data, at, self.data.len()) else {
                continue;
            };
            let atom = self
                .children(&notes)
                .into_iter()
                .find(|atom| atom.typ == RT_NOTES_ATOM);
            if let Some(atom) = atom
                && let Some(slide_id) = u32_at(self.data, atom.body)
                && slide_id != 0
            {
                map.entry(slide_id).or_insert(notes);
            }
        }
        map
    }
}

/// 文本原子的文字：`TextCharsAtom` 是 UTF-16LE，`TextBytesAtom` 是每字一个低字节。
fn text_of(data: &[u8], atom: &Rec) -> String {
    let body = &data[atom.body..atom.end];
    if atom.typ == RT_TEXT_BYTES {
        body.iter().map(|byte| char::from(*byte)).collect()
    } else {
        utf16(body)
    }
}

/// UTF-16LE（不在 NUL 处截断：文本原子里本来没有 NUL）。
fn utf16(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    String::from_utf16_lossy(&units)
}

/// 文本原子里的段落：0x0D 分段，0x0B 换行，其余控制字符丢掉；空段不要。
fn paragraphs(text: &str) -> Vec<String> {
    text.split('\r')
        .map(|part| {
            part.chars()
                .filter_map(|ch| match ch {
                    '\u{b}' | '\n' => Some('\n'),
                    '\t' => Some('\t'),
                    other if other.is_control() => None,
                    other => Some(other),
                })
                .collect::<String>()
                .trim()
                .to_owned()
        })
        .filter(|part| !part.is_empty())
        .collect()
}

fn is_title(kind: u32) -> bool {
    kind == TEXT_TITLE || kind == TEXT_CENTER_TITLE
}

fn slide_locator(number: u32) -> Locator {
    Locator {
        slide: Some(number),
        ..Locator::default()
    }
}

/// 逐张幻灯片发块，然后是母版与页眉页脚。返回是否有文字。
fn emit_slides<Sink: IrSink, Children: ChildSink>(
    doc: &mut Doc<'_>,
    model: &Model,
    out: &mut Emitter<'_, '_, Sink, Children>,
) -> Result<bool, ConnError> {
    let notes_by_slide = doc.notes_by_slide();
    let notes_list: HashMap<u32, &ListEntry> = model
        .notes
        .iter()
        .map(|entry| (entry.slide_id, entry))
        .collect();
    let mut produced = false;
    for (index, entry) in model.slides.iter().enumerate() {
        if out.stopped() {
            break;
        }
        let number = u32::try_from(index + 1).unwrap_or(u32::MAX);
        let locator = slide_locator(number);
        let slide = doc.persist_record(entry.persist, RT_SLIDE);
        let mut texts: Vec<(u32, String)> = entry.texts.clone();
        let mut hidden = false;
        if let Some(slide) = &slide {
            hidden = doc.slide_hidden(slide);
            let known: HashSet<String> = texts.iter().map(|(_, text)| normalize(text)).collect();
            for (kind, text) in doc.drawing_texts(slide) {
                if !known.contains(&normalize(&text)) {
                    texts.push((kind, text));
                }
            }
        }
        let mut nodes = Nodes::new();
        let title: Vec<String> = texts
            .iter()
            .filter(|(kind, _)| is_title(*kind))
            .flat_map(|(_, text)| paragraphs(text))
            .collect();
        if !title.is_empty() {
            nodes.push(
                BlockKind::Heading { level: 1 },
                title.join(" "),
                locator.clone(),
                None,
                None,
            );
        }
        for (_, text) in texts.iter().filter(|(kind, _)| !is_title(*kind)) {
            for paragraph in paragraphs(text) {
                nodes.push(BlockKind::Paragraph, paragraph, locator.clone(), None, None);
            }
        }
        // 备注：备注页绘图里的文字（只取备注正文类型，没有时取全部）与备注列表里的文本原子
        let mut notes: Vec<String> = Vec::new();
        if let Some(list) = notes_list.get(&entry.slide_id) {
            notes.extend(list.texts.iter().flat_map(|(_, text)| paragraphs(text)));
        }
        if let Some(container) = notes_by_slide.get(&entry.slide_id) {
            let drawn = doc.drawing_texts(container);
            let has_body = drawn.iter().any(|(kind, _)| *kind == TEXT_NOTES);
            for (kind, text) in drawn {
                if has_body && kind != TEXT_NOTES {
                    continue;
                }
                for paragraph in paragraphs(&text) {
                    if !notes.contains(&paragraph) {
                        notes.push(paragraph);
                    }
                }
            }
        }
        if !notes.is_empty() {
            nodes.push(
                BlockKind::Notes,
                notes.join("\n"),
                locator.clone(),
                None,
                None,
            );
        }
        if hidden {
            nodes.set_all_hidden(HiddenReason::Slide);
        }
        produced |= !title.is_empty() || texts.iter().any(|(_, text)| !paragraphs(text).is_empty());
        nodes.flush(out)?;
    }

    // 母版：列表里的文本原子与绘图里非占位符的文字；页眉页脚
    let master_locator = Locator {
        member: Some("MainMaster".to_owned()),
        ..Locator::default()
    };
    let mut seen: HashSet<String> = HashSet::new();
    let mut nodes = Nodes::new();
    let mut master_texts: Vec<String> = model
        .masters
        .iter()
        .flat_map(|entry| entry.texts.iter().map(|(_, text)| text.clone()))
        .collect();
    for at in doc.records_of(RT_MAIN_MASTER) {
        if let Some(master) = record_at(doc.data, at, doc.data.len()) {
            master_texts.extend(
                doc.drawing_texts(&master)
                    .into_iter()
                    .filter(|(kind, _)| *kind == TEXT_OTHER)
                    .map(|(_, text)| text),
            );
        }
    }
    master_texts.extend(model.headers_footers.iter().cloned());
    for text in master_texts {
        for paragraph in paragraphs(&text) {
            if seen.insert(paragraph.clone()) {
                nodes.push(
                    BlockKind::Paragraph,
                    paragraph,
                    master_locator.clone(),
                    None,
                    None,
                );
            }
        }
    }
    nodes.flush(out)?;
    Ok(produced)
}

/// 去重用的文字形式：去掉控制字符与首尾空白。
fn normalize(text: &str) -> String {
    paragraphs(text).join("\n")
}

#[cfg(test)]
mod tests;
