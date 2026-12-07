//! `clairmap.pptx`：pptx、pptm、ppsx、potx（ADR-0038 D82）。
//!
//! # 映射
//!
//! 1. 幻灯片按 `ppt/presentation.xml` 的 `sldIdLst` 顺序（没有这张表时按关系表里幻灯片部件名的序号），`locator.slide`
//!    从 1 起，`locator.member` 是幻灯片部件名。
//! 2. 每张幻灯片：标题占位符（`title`、`ctrTitle`）的文字为一个 `heading`（1 级），排在本张最前；没有标题时不出块。
//!    文本框与形状的段落为 `paragraph`（按出现顺序，含组合形状里的）；表格（`a:tbl`）为 `table` / `table_cell`
//!    （`gridSpan`、`rowSpan` 折算成跨度，`hMerge`、`vMerge` 的延续格不另产出）；图片（`a:blip`）为 `image` 占位块
//!    （`child_sha256`）。版式与母版里的模板文字不读；`mc:Fallback` 里的重复内容不读。
//! 3. 演讲者备注（`notesSlide`）为一个 `notes` 块，幻灯片编号、页眉页脚、日期与幻灯片缩略图占位符不算。
//! 4. 批注：老式（`commentAuthors.xml` + `comments/commentN.xml`）与新式（`authors.xml` + `modernComment_*.xml`，含回复）
//!    都为 `comment`（`author`），放在本张幻灯片的内容之后。
//! 5. 隐藏幻灯片（`p:sld show="0"`）上的全部块（含备注与批注）带 `hidden = slide`；隐藏的形状（`cNvPr hidden="1"`）里的
//!    块带 `hidden = other`。
//! 6. 文档属性、宏、外部引用、嵌入图片与对象同 docx（见 [`super::office`]）：`ppt/media/` 回传为 `embedded_image`，
//!    `ppt/embeddings/` 回传为 `embedded_object`，各一个 `member` 块，放在最后。
//!
//! # 安全
//!
//! 部件名、作者都是不可信文本，只进 IR 的字符串字段；XML 不展开实体、层级用显式栈；一张幻灯片的块先缓冲再发。

use std::collections::HashMap;
use std::io::{Read, Seek};

use clairmap_contracts::ir::{BlockKind, HiddenReason, Locator};
use clairmap_contracts::worker::DoneStatus;
use quick_xml::events::{BytesStart, Event};

use super::emit::ChildSink;
use super::input::{BlockSource, SeekableInput};
use super::office::{
    self, Emitter, Nodes, Package, Rel, SentChildren, attr, attr_is_off, image_kind, local,
    push_ref, push_text,
};
use super::{Outcome, ParserContext};
use crate::frame::{ConnError, IrSink};
use crate::kinds::text::blocks::BlockEmitter;

/// 幻灯片张数上限（与部件上限一致）。
const MAX_SLIDES: usize = office::MAX_PARTS;
/// 批注作者条数上限。
const MAX_AUTHORS: usize = 100_000;
/// 表格的列数上限。
const MAX_COLUMNS: u32 = 10_000;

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
    match Package::open(&mut *source, &mut out) {
        Some(mut pkg) => parse_package(&mut pkg, &mut out)?,
        None => out.note_partial(),
    }
    if source.quota_exhausted() {
        out.note_skipped(source.len().saturating_sub(source.pos()));
    }
    let (quality, stats) = out.finish()?;
    Ok(Outcome {
        status: DoneStatus::Ok,
        redirect_to: None,
        quality,
        stats,
        password_index: None,
    })
}

fn parse_package<R: Read + Seek, Sink: IrSink, Children: ChildSink>(
    pkg: &mut Package<R>,
    out: &mut Emitter<'_, '_, Sink, Children>,
) -> Result<(), ConnError> {
    office::record_external_rels(pkg, out);
    office::emit_properties(pkg, out)?;
    let main = pkg.package_part("officeDocument", "ppt/presentation.xml", out);
    let main_rels = pkg.rels(&main, out);
    let dir = office::dirname(&main).to_owned();
    let vba = main_rels
        .iter()
        .find(|rel| !rel.external && rel.is("vbaProject"))
        .map(|rel| rel.target.clone())
        .unwrap_or_else(|| join(&dir, "vbaProject.bin"));
    office::emit_macros(pkg, Some(&vba), out)?;
    let (sent, records) = office::emit_children(
        pkg,
        &join(&dir, "media/"),
        &join(&dir, "embeddings/"),
        &[],
        out,
    )?;
    // 批注作者：老式按数字 id，新式按 GUID，放在同一张表里
    let mut authors = HashMap::new();
    for (suffix, fallback) in [
        ("commentAuthors", "commentAuthors.xml"),
        ("authors", "authors.xml"),
    ] {
        let part = main_rels
            .iter()
            .find(|rel| !rel.external && rel.is(suffix))
            .map(|rel| rel.target.clone())
            .unwrap_or_else(|| join(&dir, fallback));
        if let Some(text) = pkg.read_xml(&part, out) {
            parse_authors(&text, &mut authors, out);
        }
    }
    let slides = match pkg.read_xml(&main, out) {
        Some(text) => slide_order(&text, &main_rels, out),
        None => {
            out.note_partial();
            Vec::new()
        }
    };
    // 幻灯片数（`doc show` 用，ADR-0038 D89 第 1 点）：没有任何块的空幻灯片也算
    out.metadata("slide_count", &slides.len().to_string())?;
    let context = Context { sent, authors };
    for (index, part) in slides.iter().enumerate() {
        if out.stopped() {
            break;
        }
        let number = u32::try_from(index + 1).unwrap_or(u32::MAX);
        parse_slide(pkg, part, number, &context, out)?;
    }
    office::emit_members(&records, out)
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

fn slide_locator(slide: u32, part: &str) -> Locator {
    Locator {
        slide: Some(slide),
        member: Some(part.to_owned()),
        ..Locator::default()
    }
}

/// 各张幻灯片共用的：回传图片的哈希、批注作者。
struct Context {
    sent: SentChildren,
    authors: HashMap<String, String>,
}

/// 带命名空间前缀的 `id` 属性（`r:id`）：`p:sldId` 上同时有不带前缀的 `id`，按本地名找会拿错。
fn rel_id(element: &BytesStart<'_>) -> Option<String> {
    for item in element.attributes().with_checks(false) {
        let Ok(item) = item else {
            continue;
        };
        if item.key.prefix().is_some() && item.key.local_name().as_ref() == b"id" {
            return item
                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .ok()
                .map(|value| value.into_owned());
        }
    }
    None
}

/// 幻灯片部件的顺序：`sldIdLst` 里各 `sldId` 的 `r:id`；没有这张表（或一个也对不上）时取关系表里全部幻灯片关系，
/// 按部件名里的序号排。
fn slide_order<Sink: IrSink, Children: ChildSink>(
    text: &str,
    rels: &[Rel],
    out: &mut Emitter<'_, '_, Sink, Children>,
) -> Vec<String> {
    let by_id = office::rels_by_id(rels);
    let mut order: Vec<String> = Vec::new();
    let mut reader = office::reader(text);
    let mut in_list = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"sldIdLst" => in_list = true,
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"sldIdLst" => in_list = false,
            Ok(Event::Start(e) | Event::Empty(e))
                if in_list && local(e.name().as_ref()) == b"sldId" =>
            {
                if let Some(rel) = rel_id(&e).and_then(|id| by_id.get(id.as_str()).copied())
                    && !rel.external
                    && rel.is("slide")
                    && !order.contains(&rel.target)
                    && order.len() < MAX_SLIDES
                {
                    order.push(rel.target.clone());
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
    if order.is_empty() {
        let mut found: Vec<&Rel> = rels
            .iter()
            .filter(|rel| !rel.external && rel.is("slide"))
            .collect();
        found.sort_by_key(|rel| (trailing_number(&rel.target), rel.target.clone()));
        order = found
            .into_iter()
            .take(MAX_SLIDES)
            .map(|rel| rel.target.clone())
            .collect();
    }
    order
}

/// 部件名里扩展名前的序号（`slide12.xml` → 12）。
fn trailing_number(part: &str) -> u64 {
    let stem = part.rsplit('/').next().unwrap_or(part);
    let stem = stem.split('.').next().unwrap_or(stem);
    let digits: String = stem
        .chars()
        .rev()
        .take_while(char::is_ascii_digit)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    digits.parse().unwrap_or(u64::MAX)
}

/// 批注作者表：老式 `p:cmAuthor`（`id`、`name`）与新式 `p188:author`（`id` 为 GUID、`name`）。
fn parse_authors<Sink: IrSink, Children: ChildSink>(
    text: &str,
    authors: &mut HashMap<String, String>,
    out: &mut Emitter<'_, '_, Sink, Children>,
) {
    let mut reader = office::reader(text);
    loop {
        match reader.read_event() {
            Ok(Event::Start(e) | Event::Empty(e))
                if matches!(local(e.name().as_ref()), b"cmAuthor" | b"author") =>
            {
                if let (Some(id), Some(name)) = (attr(&e, b"id"), attr(&e, b"name"))
                    && !name.is_empty()
                    && authors.len() < MAX_AUTHORS
                {
                    authors.insert(id, name);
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
}

/// 一张幻灯片：正文、备注与批注，缓冲后一起发出。
fn parse_slide<R: Read + Seek, Sink: IrSink, Children: ChildSink>(
    pkg: &mut Package<R>,
    part: &str,
    number: u32,
    context: &Context,
    out: &mut Emitter<'_, '_, Sink, Children>,
) -> Result<(), ConnError> {
    let Some(text) = pkg.read_xml(part, out) else {
        out.note_partial();
        return Ok(());
    };
    let rels = pkg.rels(part, out);
    let mut nodes = Nodes::new();
    let locator = slide_locator(number, part);
    // 标题占位块先占第一个位置，读到标题文字再填；没有标题时不发
    let title = nodes.push(
        BlockKind::Heading { level: 1 },
        String::new(),
        locator.clone(),
        None,
        None,
    );
    if let Some(title) = title {
        nodes.set_drop_if_empty(title);
    }
    let mut walker = ShapeWalker::new(Mode::Slide { title }, locator, &rels, &context.sent);
    walker.run(&text, &mut nodes, out);
    let slide_hidden = walker.slide_hidden;

    // 备注
    for rel in rels
        .iter()
        .filter(|rel| !rel.external && rel.is("notesSlide"))
    {
        let Some(notes_text) = pkg.read_xml(&rel.target, out) else {
            continue;
        };
        let notes_rels: Vec<Rel> = Vec::new();
        let mut notes = ShapeWalker::new(
            Mode::Notes,
            slide_locator(number, &rel.target),
            &notes_rels,
            &context.sent,
        );
        notes.run(&notes_text, &mut nodes, out);
        let body = notes.notes.join("\n");
        if !body.trim().is_empty() {
            nodes.push(
                BlockKind::Notes,
                body.trim().to_owned(),
                slide_locator(number, &rel.target),
                None,
                None,
            );
        }
    }

    // 批注（老式与新式的关系类型都以 `comments` 结尾）
    for rel in rels
        .iter()
        .filter(|rel| !rel.external && rel.is("comments"))
    {
        let Some(comments_text) = pkg.read_xml(&rel.target, out) else {
            continue;
        };
        for (author, body) in parse_comments(&comments_text, &context.authors, out) {
            nodes.push(
                BlockKind::Comment { author },
                body,
                slide_locator(number, &rel.target),
                None,
                None,
            );
        }
    }

    if slide_hidden {
        nodes.set_all_hidden(HiddenReason::Slide);
    }
    nodes.flush(out)
}

/// 批注部件里的各条批注与回复：`(作者, 文字)`。老式的文字在 `p:text` 里，新式的在 `p188:txBody` 的 `a:t` 里。
fn parse_comments<Sink: IrSink, Children: ChildSink>(
    text: &str,
    authors: &HashMap<String, String>,
    out: &mut Emitter<'_, '_, Sink, Children>,
) -> Vec<(Option<String>, String)> {
    // 打开的批注与回复（回复嵌在批注里）：(作者, 文字)
    let mut open: Vec<(Option<String>, String)> = Vec::new();
    let mut found = Vec::new();
    let mut stack: Vec<Vec<u8>> = Vec::new();
    let mut reader = office::reader(text);
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                let name = local(e.name().as_ref()).to_vec();
                match name.as_slice() {
                    b"cm" | b"reply" => {
                        let author = attr(&e, b"authorId").and_then(|id| authors.get(&id).cloned());
                        open.push((author, String::new()));
                    }
                    b"p" if stack.iter().any(|tag| tag == b"txBody") => {
                        if let Some((_, body)) = open.last_mut()
                            && !body.is_empty()
                        {
                            body.push('\n');
                        }
                    }
                    _ => {}
                }
                stack.push(name);
            }
            Ok(Event::Empty(e)) => {
                if local(e.name().as_ref()) == b"br"
                    && let Some((_, body)) = open.last_mut()
                {
                    body.push('\n');
                }
            }
            Ok(Event::End(_)) => {
                let Some(name) = stack.pop() else {
                    out.note_partial();
                    break;
                };
                if matches!(name.as_slice(), b"cm" | b"reply")
                    && let Some((author, body)) = open.pop()
                {
                    let body = body.trim();
                    if !body.is_empty() {
                        found.push((author, body.to_owned()));
                    }
                }
            }
            Ok(Event::Text(t)) => {
                if matches!(stack.last().map(Vec::as_slice), Some(b"text" | b"t"))
                    && let Some((_, body)) = open.last_mut()
                {
                    push_text(body, t.as_ref());
                }
            }
            Ok(Event::GeneralRef(r)) => {
                if matches!(stack.last().map(Vec::as_slice), Some(b"text" | b"t"))
                    && let Some((_, body)) = open.last_mut()
                {
                    push_ref(body, r.as_ref());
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

// ---------------------------------------------------------------------------
// 形状树
// ---------------------------------------------------------------------------

/// 读的是幻灯片还是备注页。
#[derive(Clone, Copy)]
enum Mode {
    /// 幻灯片：标题进 `title` 占位块，其余段落、表格、图片进缓冲。
    Slide { title: Option<usize> },
    /// 备注页：只收正文段落的文字（[`ShapeWalker::notes`]）。
    Notes,
}

/// 一个打开的形状（`p:sp`、`p:pic`、`p:graphicFrame`、`p:grpSp`、`p:cxnSp`）。
struct Shape {
    hidden: bool,
    /// 占位符类型（`p:ph` 的 `type`；有 `p:ph` 而没写类型时为 `body`）。
    placeholder: Option<String>,
}

struct Cell {
    node: Option<usize>,
    text: String,
}

struct Table {
    node: Option<usize>,
    grid: u32,
    rows: u32,
    columns: u32,
    row: u32,
    column: u32,
    origins: Vec<Option<usize>>,
    previous: Option<usize>,
    cell: Option<Cell>,
}

struct ShapeWalker<'a> {
    mode: Mode,
    locator: Locator,
    rels: HashMap<&'a str, &'a Rel>,
    sent: &'a SentChildren,
    stack: Vec<Vec<u8>>,
    skip: usize,
    shapes: Vec<Shape>,
    tables: Vec<Table>,
    /// 打开的段落（`a:p`）的文字。
    paragraph: Option<String>,
    slide_hidden: bool,
    notes: Vec<String>,
}

impl<'a> ShapeWalker<'a> {
    fn new(mode: Mode, locator: Locator, rels: &'a [Rel], sent: &'a SentChildren) -> Self {
        Self {
            mode,
            locator,
            rels: office::rels_by_id(rels),
            sent,
            stack: Vec::new(),
            skip: 0,
            shapes: Vec::new(),
            tables: Vec::new(),
            paragraph: None,
            slide_hidden: false,
            notes: Vec::new(),
        }
    }

    fn run<Sink: IrSink, Children: ChildSink>(
        &mut self,
        text: &str,
        nodes: &mut Nodes,
        out: &mut Emitter<'_, '_, Sink, Children>,
    ) {
        let mut reader = office::reader(text);
        loop {
            match reader.read_event() {
                Ok(Event::Start(e)) => {
                    if self.skip > 0 {
                        self.skip += 1;
                        continue;
                    }
                    if local(e.name().as_ref()) == b"Fallback" {
                        self.skip = 1;
                        continue;
                    }
                    self.open(&e, nodes);
                    self.stack.push(local(e.name().as_ref()).to_vec());
                }
                Ok(Event::Empty(e)) => {
                    if self.skip > 0 || local(e.name().as_ref()) == b"Fallback" {
                        continue;
                    }
                    self.open(&e, nodes);
                    let name = local(e.name().as_ref()).to_vec();
                    self.close(&name, nodes);
                }
                Ok(Event::End(_)) => {
                    if self.skip > 0 {
                        self.skip -= 1;
                        continue;
                    }
                    let Some(name) = self.stack.pop() else {
                        out.note_partial();
                        break;
                    };
                    self.close(&name, nodes);
                }
                Ok(Event::Text(t)) => {
                    if self.skip == 0
                        && self.in_run_text()
                        && let Some(paragraph) = self.paragraph.as_mut()
                    {
                        push_text(paragraph, t.as_ref());
                    }
                }
                Ok(Event::GeneralRef(r)) => {
                    if self.skip == 0
                        && self.in_run_text()
                        && let Some(paragraph) = self.paragraph.as_mut()
                    {
                        push_ref(paragraph, r.as_ref());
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
        if !self.stack.is_empty() {
            out.note_partial();
            // 读坏了的部件：把还开着的段落、格与表格收尾，已读到的照常发出
            while let Some(name) = self.stack.pop() {
                self.close(&name, nodes);
            }
        }
    }

    /// `a:t` 直接在 `a:r` 或 `a:fld` 里。
    fn in_run_text(&self) -> bool {
        let depth = self.stack.len();
        depth >= 2
            && self.stack[depth - 1] == b"t"
            && matches!(self.stack[depth - 2].as_slice(), b"r" | b"fld")
    }

    fn shape_hidden(&self) -> bool {
        self.shapes.iter().any(|shape| shape.hidden)
    }

    fn hidden(&self) -> Option<HiddenReason> {
        self.shape_hidden().then_some(HiddenReason::Other)
    }

    /// 当前形状是不是标题占位符。
    fn in_title(&self) -> bool {
        self.shapes
            .last()
            .is_some_and(|shape| matches!(shape.placeholder.as_deref(), Some("title" | "ctrTitle")))
    }

    /// 备注页里不算正文的占位符：幻灯片编号、缩略图、页眉页脚、日期。
    fn notes_excluded(&self) -> bool {
        self.shapes.iter().any(|shape| {
            matches!(
                shape.placeholder.as_deref(),
                Some("sldNum" | "sldImg" | "hdr" | "ftr" | "dt")
            )
        })
    }

    fn open(&mut self, element: &BytesStart<'_>, nodes: &mut Nodes) {
        let qname = element.name();
        let name = local(qname.as_ref());
        let parent = self.stack.last().map(Vec::as_slice);
        match name {
            b"sld" => {
                self.slide_hidden = attr_is_off(element, b"show");
            }
            b"sp" | b"pic" | b"graphicFrame" | b"grpSp" | b"cxnSp" => {
                self.shapes.push(Shape {
                    hidden: false,
                    placeholder: None,
                });
            }
            b"cNvPr" => {
                if let Some(shape) = self.shapes.last_mut()
                    && attr(element, b"hidden").is_some_and(|v| v == "1" || v == "true")
                {
                    shape.hidden = true;
                }
            }
            b"ph" if parent == Some(b"nvPr") => {
                if let Some(shape) = self.shapes.last_mut() {
                    shape.placeholder =
                        Some(attr(element, b"type").unwrap_or_else(|| "body".to_owned()));
                }
            }
            b"p" if matches!(parent, Some(b"txBody")) => {
                self.paragraph = Some(String::new());
            }
            b"br" if self.paragraph.is_some() => {
                if let Some(paragraph) = self.paragraph.as_mut() {
                    paragraph.push('\n');
                }
            }
            b"tab" if self.paragraph.is_some() && parent == Some(b"r") => {
                if let Some(paragraph) = self.paragraph.as_mut() {
                    paragraph.push('\t');
                }
            }
            b"blip" => {
                if let Mode::Slide { .. } = self.mode
                    && let Some(id) = attr(element, b"embed")
                    && let Some(rel) = self.rels.get(id.as_str())
                    && !rel.external
                {
                    let kind = image_kind(self.sent, &rel.target);
                    let mut locator = self.locator.clone();
                    locator.member = Some(rel.target.clone());
                    let parent = self.open_cell();
                    nodes.push(kind, String::new(), locator, self.hidden(), parent);
                }
            }
            b"tbl" => {
                let parent = self.open_cell();
                let node = match self.mode {
                    Mode::Slide { .. } => nodes.push(
                        BlockKind::Table {
                            rows: 0,
                            columns: 0,
                        },
                        String::new(),
                        self.locator.clone(),
                        self.hidden(),
                        parent,
                    ),
                    Mode::Notes => None,
                };
                self.tables.push(Table {
                    node,
                    grid: 0,
                    rows: 0,
                    columns: 0,
                    row: 0,
                    column: 0,
                    origins: Vec::new(),
                    previous: None,
                    cell: None,
                });
            }
            b"gridCol" if parent == Some(b"tblGrid") => {
                if let Some(table) = self.tables.last_mut() {
                    table.grid = table.grid.saturating_add(1).min(MAX_COLUMNS);
                }
            }
            b"tr" if parent == Some(b"tbl") => {
                if let Some(table) = self.tables.last_mut() {
                    table.row = table.rows;
                    table.rows = table.rows.saturating_add(1);
                    table.column = 0;
                    table.previous = None;
                }
            }
            b"tc" if parent == Some(b"tr") => self.open_table_cell(element, nodes),
            _ => {}
        }
    }

    fn open_cell(&self) -> Option<usize> {
        self.tables
            .last()
            .and_then(|table| table.cell.as_ref())
            .and_then(|cell| cell.node)
    }

    fn open_table_cell(&mut self, element: &BytesStart<'_>, nodes: &mut Nodes) {
        let hidden = self.hidden();
        let locator = self.locator.clone();
        let Some(table) = self.tables.last_mut() else {
            return;
        };
        let column = table.column;
        let col_span = attr(element, b"gridSpan")
            .and_then(|v| v.trim().parse::<u32>().ok())
            .unwrap_or(1)
            .clamp(1, MAX_COLUMNS);
        let row_span = attr(element, b"rowSpan")
            .and_then(|v| v.trim().parse::<u32>().ok())
            .unwrap_or(1)
            .max(1);
        let h_merge = attr(element, b"hMerge").is_some_and(|v| v == "1" || v == "true");
        let v_merge = attr(element, b"vMerge").is_some_and(|v| v == "1" || v == "true");
        let origin = if v_merge {
            table.origins.get(column as usize).copied().flatten()
        } else if h_merge {
            table.previous
        } else {
            None
        };
        let node = table.node.and_then(|table_node| {
            nodes.push(
                BlockKind::TableCell {
                    row: table.row,
                    column,
                    row_span,
                    col_span,
                },
                String::new(),
                locator,
                hidden,
                Some(table_node),
            )
        });
        if let Some(node) = node {
            if origin.is_some() || v_merge || h_merge {
                // 合并的延续格不另产出；格里的子块改挂到起始格
                nodes.set_skip(node, true, origin);
            } else {
                nodes.set_drop_if_empty(node);
                let end = column.saturating_add(col_span).min(MAX_COLUMNS);
                if table.origins.len() < end as usize {
                    table.origins.resize(end as usize, None);
                }
                for slot in &mut table.origins[column as usize..end as usize] {
                    *slot = Some(node);
                }
                table.previous = Some(node);
            }
        }
        table.cell = Some(Cell {
            node: if v_merge || h_merge { origin } else { node },
            text: String::new(),
        });
    }

    fn close(&mut self, name: &[u8], nodes: &mut Nodes) {
        match name {
            b"sp" | b"pic" | b"graphicFrame" | b"grpSp" | b"cxnSp" => {
                self.shapes.pop();
            }
            b"p" if self.paragraph.is_some()
                && self.stack.last().map(Vec::as_slice) == Some(b"txBody") =>
            {
                self.close_paragraph(nodes);
            }
            b"tc" => {
                let Some(table) = self.tables.last_mut() else {
                    return;
                };
                if let Some(cell) = table.cell.take() {
                    let text = cell.text.trim();
                    if !text.is_empty()
                        && let Some(node) = cell.node
                        && let Some(target) = nodes.text_mut(node)
                    {
                        if !target.is_empty() {
                            target.push('\n');
                        }
                        target.push_str(text);
                    }
                }
                table.column = table.column.saturating_add(1).min(MAX_COLUMNS);
                table.columns = table.columns.max(table.column);
            }
            b"tbl" => {
                if let Some(table) = self.tables.pop()
                    && let Some(node) = table.node
                    && let Some(BlockKind::Table { rows, columns }) = nodes.kind_mut(node)
                {
                    *rows = table.rows;
                    *columns = table.grid.max(table.columns);
                }
            }
            _ => {}
        }
    }

    fn close_paragraph(&mut self, nodes: &mut Nodes) {
        let Some(paragraph) = self.paragraph.take() else {
            return;
        };
        let text = paragraph.trim();
        if text.is_empty() {
            return;
        }
        if let Some(table) = self.tables.last_mut()
            && let Some(cell) = table.cell.as_mut()
        {
            if !cell.text.is_empty() {
                cell.text.push('\n');
            }
            cell.text.push_str(text);
            return;
        }
        match self.mode {
            Mode::Notes => {
                if !self.notes_excluded() {
                    self.notes.push(text.to_owned());
                }
            }
            Mode::Slide { title } => {
                if self.in_title()
                    && !self.shape_hidden()
                    && let Some(title) = title
                    && let Some(target) = nodes.text_mut(title)
                {
                    if !target.is_empty() {
                        target.push(' ');
                    }
                    target.push_str(text);
                    return;
                }
                nodes.push(
                    BlockKind::Paragraph,
                    text.to_owned(),
                    self.locator.clone(),
                    self.hidden(),
                    None,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests;
