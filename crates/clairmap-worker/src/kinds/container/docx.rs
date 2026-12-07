//! `clairmap.docx`：docx、docm、dotx、dotm（ADR-0038 D82、D83）。
//!
//! # 映射
//!
//! 1. 正文按 `word/document.xml` 的顺序：段落为 `paragraph`；标题样式（内置“Heading N / 标题 N”、Title，或样式与段落里的
//!    `outlineLvl`）为 `heading`；编号段落（段落或样式带 `numPr`）为 `list_item`；表格为 `table` 与 `table_cell`
//!    （`row` / `column` 从 0 起，`gridSpan` 与 `vMerge` 折算成 `col_span` / `row_span`，合并延续的格不另产出，其中若有
//!    文字并进起始格），单元格的文本是格里各段落按行连起来；嵌套表格挂在所在的格下面。
//! 2. 页眉、页脚、脚注、尾注、文本框（`w:txbxContent`）、词汇表（glossary）按所在部件各自分段；`mc:Fallback` 里的重复
//!    内容不读；脚注与尾注的分隔符不读。
//! 3. 定位：`locator.member` 是部件名；正文里有 `w:lastRenderedPageBreak`（或没有它时有分页符）时另给 `locator.page`
//!    （近似页码，从 1 起）。
//! 4. 批注（`word/comments.xml`）为 `comment`（`author`），放在引用它的段落之后；没被引用的放在最后。
//! 5. 隐藏文字（`w:vanish`、`w:specVanish`，含段落样式与字符样式里的）不进段落正文，连续的一段单独成块，带
//!    `hidden = text`。
//! 6. 修订（D83）：`w:ins`、`w:moveTo` 的文字照常进段落，另出 `revision`（`change = inserted`，`author`、`date`）；
//!    `w:del`、`w:moveFrom` 的 `w:delText` 不进段落，出 `revision`（`change = deleted`）并带 `hidden = revision`。
//!    格式修订（`w:rPrChange`、`w:pPrChange`）不出块，其中的隐藏标记也不认。
//! 7. 文档属性为 `metadata`；`has_macros` 为 `metadata`，VBA 源码为 `code`（`language = vba`）。
//! 8. 外部引用只记录（PRS-005）：全部关系表里的外部关系（附加模板、超链接、外链图片等），以及域代码 `INCLUDEPICTURE`、
//!    `INCLUDETEXT`、`HYPERLINK` 的目标；目标是 UNC 或 `file:` 的记 `unc_path`。
//! 9. 嵌入图片与对象（D82 第 3 点）：`word/media/` 回传为 `embedded_image`，`word/embeddings/` 与 `altChunk` 部件回传为
//!    `embedded_object`，各一个 `member` 块；引用图片的段落之后加 `image` 占位块（`child_sha256`）。
//!
//! # 安全
//!
//! 部件名、作者、域代码都是不可信文本，只进 IR 的字符串字段；XML 不展开实体、层级用显式栈；块先按一个顶层段落或表格
//! 缓冲再发（[`Nodes`]），缓冲的上限与 ZIP 的部件上限见 [`super::office`]。

use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek};

use clairmap_contracts::ir::{BlockKind, ExternalRefKind, HiddenReason, Locator, RevisionChange};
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

/// 样式继承链的最大长度（畸形的循环继承到此为止）。
const MAX_STYLE_CHAIN: usize = 16;
/// 批注条数上限。
const MAX_COMMENTS: usize = 100_000;
/// 表格的列数上限（畸形的 `gridSpan` 不让列号无界增长）。
const MAX_COLUMNS: u32 = 10_000;

/// 解析一份文档。见模块文档。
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
    let main = pkg.package_part("officeDocument", "word/document.xml", out);
    let main_rels = pkg.rels(&main, out);
    let dir = office::dirname(&main).to_owned();
    let vba = main_rels
        .iter()
        .find(|rel| !rel.external && rel.is("vbaProject"))
        .map(|rel| rel.target.clone())
        .unwrap_or_else(|| join(&dir, "vbaProject.bin"));
    office::emit_macros(pkg, Some(&vba), out)?;
    let alt_chunks: Vec<String> = main_rels
        .iter()
        .filter(|rel| !rel.external && rel.is("aFChunk"))
        .map(|rel| rel.target.clone())
        .collect();
    let (sent, records) = office::emit_children(
        pkg,
        &join(&dir, "media/"),
        &join(&dir, "embeddings/"),
        &alt_chunks,
        out,
    )?;
    let part_of = |suffix: &str, fallback: &str| -> Vec<String> {
        let found: Vec<String> = main_rels
            .iter()
            .filter(|rel| !rel.external && rel.is(suffix))
            .map(|rel| rel.target.clone())
            .collect();
        if found.is_empty() && !fallback.is_empty() {
            vec![join(&dir, fallback)]
        } else {
            found
        }
    };
    let styles = part_of("styles", "styles.xml")
        .first()
        .and_then(|part| pkg.read_xml(part, out))
        .map(|text| Styles::parse(&text, out))
        .unwrap_or_default();
    let comments_part = part_of("comments", "comments.xml")
        .into_iter()
        .next()
        .unwrap_or_default();
    let comments = match pkg.read_xml(&comments_part, out) {
        Some(text) => parse_comments(&text, out),
        None => Vec::new(),
    };
    let mut shared = Shared {
        styles,
        comments_part,
        comments,
        used_comments: HashSet::new(),
        sent,
    };
    // 正文、页眉、页脚、脚注、尾注、词汇表
    let mut parts = vec![(main.clone(), true)];
    for (suffix, fallback) in [
        ("header", ""),
        ("footer", ""),
        ("footnotes", "footnotes.xml"),
        ("endnotes", "endnotes.xml"),
        ("glossaryDocument", ""),
    ] {
        for part in part_of(suffix, fallback) {
            if !parts
                .iter()
                .any(|(seen, _)| seen.eq_ignore_ascii_case(&part))
            {
                parts.push((part, false));
            }
        }
    }
    for (part, is_main) in &parts {
        if out.stopped() {
            break;
        }
        let Some(text) = pkg.read_xml(part, out) else {
            if *is_main {
                out.note_partial();
            }
            continue;
        };
        let own_rels;
        let rels: &[Rel] = if *is_main {
            &main_rels
        } else {
            own_rels = pkg.rels(part, out);
            &own_rels
        };
        parse_part(&text, part, *is_main, rels, &mut shared, out)?;
    }
    // 没被引用的批注
    let mut nodes = Nodes::new();
    for comment in &shared.comments {
        if shared.used_comments.contains(&comment.id) || comment.text.is_empty() {
            continue;
        }
        nodes.push(
            BlockKind::Comment {
                author: comment.author.clone(),
            },
            comment.text.clone(),
            member_locator(&shared.comments_part, None),
            None,
            None,
        );
    }
    nodes.flush(out)?;
    office::emit_members(&records, out)
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_owned()
    } else {
        format!("{dir}/{name}")
    }
}

fn member_locator(part: &str, page: Option<u32>) -> Locator {
    Locator {
        page,
        member: Some(part.to_owned()),
        ..Locator::default()
    }
}

/// 各部件共用的：样式、批注与回传图片的哈希。
struct Shared {
    styles: Styles,
    comments_part: String,
    comments: Vec<CommentRecord>,
    used_comments: HashSet<String>,
    sent: SentChildren,
}

// ---------------------------------------------------------------------------
// 样式
// ---------------------------------------------------------------------------

#[derive(Default)]
struct StyleInfo {
    name: String,
    based_on: Option<String>,
    outline: Option<u8>,
    /// `numPr`：`(numId 不为 0, ilvl)`。
    numbering: Option<(bool, u8)>,
    vanish: Option<bool>,
}

#[derive(Default)]
struct Styles {
    by_id: HashMap<String, StyleInfo>,
}

impl Styles {
    fn parse<Sink: IrSink, Children: ChildSink>(
        text: &str,
        out: &mut Emitter<'_, '_, Sink, Children>,
    ) -> Self {
        let mut reader = office::reader(text);
        let mut by_id = HashMap::new();
        let mut stack: Vec<Vec<u8>> = Vec::new();
        let mut current: Option<(String, StyleInfo)> = None;
        loop {
            let (element, is_empty) = match reader.read_event() {
                Ok(Event::Start(e)) => (e, false),
                Ok(Event::Empty(e)) => (e, true),
                Ok(Event::End(_)) => {
                    if stack.pop().as_deref() == Some(b"style".as_slice())
                        && let Some((id, info)) = current.take()
                    {
                        by_id.insert(id, info);
                    }
                    continue;
                }
                Ok(Event::Eof) => break,
                Ok(_) => continue,
                Err(_) => {
                    out.note_partial();
                    break;
                }
            };
            let name = local(element.name().as_ref()).to_vec();
            let parent = stack.last().map(Vec::as_slice);
            if name == b"style" {
                let id = attr(&element, b"styleId").unwrap_or_default();
                current = Some((id, StyleInfo::default()));
            } else if let Some((_, info)) = current.as_mut() {
                let value = attr(&element, b"val");
                match (name.as_slice(), parent) {
                    (b"name", Some(b"style")) => info.name = value.unwrap_or_default(),
                    (b"basedOn", Some(b"style")) => info.based_on = value,
                    (b"outlineLvl", Some(b"pPr")) => {
                        info.outline = value.and_then(|value| value.trim().parse::<u8>().ok());
                    }
                    (b"numId", Some(b"numPr")) => {
                        let on = value.is_some_and(|value| value.trim() != "0");
                        let level = info.numbering.map_or(0, |(_, level)| level);
                        info.numbering = Some((on, level));
                    }
                    (b"ilvl", Some(b"numPr")) => {
                        let level = value
                            .and_then(|value| value.trim().parse::<u8>().ok())
                            .unwrap_or(0);
                        let on = info.numbering.is_none_or(|(on, _)| on);
                        info.numbering = Some((on, level));
                    }
                    (b"vanish" | b"specVanish", Some(b"rPr"))
                        if stack.len() >= 2 && stack[stack.len() - 2] == b"style" =>
                    {
                        info.vanish = Some(!attr_is_off(&element, b"val"));
                    }
                    _ => {}
                }
            }
            if !is_empty {
                stack.push(name);
            }
        }
        Self { by_id }
    }

    /// 沿继承链找第一个满足 `pick` 的值。
    fn walk<T>(&self, id: &str, pick: impl Fn(&StyleInfo) -> Option<T>) -> Option<T> {
        let mut current = id;
        for _ in 0..MAX_STYLE_CHAIN {
            let info = self.by_id.get(current)?;
            if let Some(value) = pick(info) {
                return Some(value);
            }
            current = info.based_on.as_deref()?;
        }
        None
    }

    /// 段落样式的标题级别（1 起）：样式的 `outlineLvl`，或内置名“heading N / 标题 N / Title”。
    fn heading_level(&self, id: &str) -> Option<u8> {
        self.walk(id, |info| {
            if let Some(level) = info.outline {
                return Some((level < 9).then_some(level + 1));
            }
            heading_by_name(&info.name).map(Some)
        })
        .flatten()
    }

    fn numbering(&self, id: &str) -> Option<(bool, u8)> {
        self.walk(id, |info| info.numbering)
    }

    fn vanish(&self, id: &str) -> bool {
        self.walk(id, |info| info.vanish).unwrap_or(false)
    }
}

/// 内置标题样式名：`heading N`、`标题 N`（N 为 1–9），`Title` / `标题` 记为 1 级。
fn heading_by_name(name: &str) -> Option<u8> {
    let lower = name.trim().to_lowercase();
    if lower == "title" || lower == "标题" {
        return Some(1);
    }
    let rest = lower
        .strip_prefix("heading")
        .or_else(|| lower.strip_prefix("标题"))?;
    let level = rest.trim().parse::<u8>().ok()?;
    (1..=9).contains(&level).then_some(level)
}

// ---------------------------------------------------------------------------
// 批注
// ---------------------------------------------------------------------------

struct CommentRecord {
    id: String,
    author: Option<String>,
    text: String,
}

/// `comments.xml`：每个 `w:comment` 的 id、作者与文字（各段落按行连起来）。
fn parse_comments<Sink: IrSink, Children: ChildSink>(
    text: &str,
    out: &mut Emitter<'_, '_, Sink, Children>,
) -> Vec<CommentRecord> {
    let mut reader = office::reader(text);
    let mut found = Vec::new();
    let mut current: Option<CommentRecord> = None;
    let mut paragraph = String::new();
    let mut stack: Vec<Vec<u8>> = Vec::new();
    loop {
        let (element, is_empty) = match reader.read_event() {
            Ok(Event::Start(e)) => (e, false),
            Ok(Event::Empty(e)) => (e, true),
            Ok(Event::End(_)) => {
                match stack.pop().as_deref() {
                    Some(b"p") => {
                        if let Some(comment) = current.as_mut() {
                            let line = paragraph.trim();
                            if !line.is_empty() {
                                if !comment.text.is_empty() {
                                    comment.text.push('\n');
                                }
                                comment.text.push_str(line);
                            }
                        }
                        paragraph.clear();
                    }
                    Some(b"comment") => {
                        if let Some(comment) = current.take()
                            && found.len() < MAX_COMMENTS
                        {
                            found.push(comment);
                        }
                    }
                    None => {
                        out.note_partial();
                        break;
                    }
                    _ => {}
                }
                continue;
            }
            Ok(Event::Text(t)) => {
                if current.is_some() && stack.last().is_some_and(|name| name == b"t") {
                    push_text(&mut paragraph, t.as_ref());
                }
                continue;
            }
            Ok(Event::GeneralRef(r)) => {
                if current.is_some() && stack.last().is_some_and(|name| name == b"t") {
                    push_ref(&mut paragraph, r.as_ref());
                }
                continue;
            }
            Ok(Event::Eof) => break,
            Ok(_) => continue,
            Err(_) => {
                out.note_partial();
                break;
            }
        };
        let name = local(element.name().as_ref()).to_vec();
        match name.as_slice() {
            b"comment" => {
                current = Some(CommentRecord {
                    id: attr(&element, b"id").unwrap_or_default(),
                    author: attr(&element, b"author").filter(|author| !author.is_empty()),
                    text: String::new(),
                });
            }
            b"tab" if current.is_some() => paragraph.push('\t'),
            b"br" | b"cr" if current.is_some() => paragraph.push('\n'),
            _ => {}
        }
        if !is_empty {
            stack.push(name);
        }
    }
    if current.is_some() {
        out.note_partial();
    }
    found
}

// ---------------------------------------------------------------------------
// 正文部件
// ---------------------------------------------------------------------------

/// 本模块关心的元素（按本地名）。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tag {
    P,
    R,
    RPr,
    PPr,
    NumPr,
    T,
    DelText,
    InstrText,
    Ins,
    Del,
    Tbl,
    TblGrid,
    Tr,
    TrPr,
    Tc,
    TcPr,
    /// 属性容器（`rPrChange`、`pPrChange`、`tblPr` 等）：里面的隐藏标记与修订标记不认。
    Props,
    Other,
}

/// 页码的来源（D82 第 1 点：近似值）。
#[derive(Clone, Copy, PartialEq, Eq)]
enum PageMode {
    None,
    /// 按 `w:lastRenderedPageBreak`（Word 上次排版的分页）。
    Rendered,
    /// 没有排版分页时按分页符（`w:br w:type="page"`、`w:pageBreakBefore`）。
    Hard,
}

/// 一个打开的修订（`w:ins` / `w:del` / `w:moveTo` / `w:moveFrom`）。
struct RevisionRecord {
    change: RevisionChange,
    author: Option<String>,
    date: Option<String>,
    text: String,
}

/// 一个打开的段落。
struct Para {
    /// 所在的表格单元格（缓冲里的下标）；不在格里时为 `None`。
    cell: Option<usize>,
    page: Option<u32>,
    style: Option<String>,
    outline: Option<u8>,
    numbering: Option<(bool, u8)>,
    text: String,
    run_hidden: bool,
    hidden: Vec<String>,
    hidden_open: bool,
    revisions: Vec<RevisionRecord>,
    images: Vec<String>,
    comments: Vec<String>,
}

/// 合并标记。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Merge {
    None,
    Restart,
    Continue,
    HContinue,
}

struct Cell {
    node: Option<usize>,
    span: u32,
    merge: Merge,
}

struct Table {
    node: Option<usize>,
    grid: u32,
    rows: u32,
    columns: u32,
    row: u32,
    column: u32,
    /// 每一列最近一个起始格（纵向合并的延续格并进它）。
    origins: Vec<Option<usize>>,
    /// 本行上一个格（横向合并的延续格并进它）。
    previous: Option<usize>,
    cell: Option<Cell>,
}

/// 一个域（`w:fldChar` begin … end）：域代码与是否已处理。
struct Field {
    instr: String,
    done: bool,
}

/// 一个正文部件的解析状态。
struct PartParser<'a> {
    part: &'a str,
    rels: HashMap<&'a str, &'a Rel>,
    shared: &'a mut Shared,
    mode: PageMode,
    page: u32,
    stack: Vec<Tag>,
    /// 跳过的子树（`mc:Fallback`、脚注分隔符）的深度。
    skip: usize,
    paras: Vec<Para>,
    tables: Vec<Table>,
    revisions: Vec<RevisionRecord>,
    fields: Vec<Field>,
    nodes: Nodes,
    external: Vec<(ExternalRefKind, String)>,
}

fn parse_part<Sink: IrSink, Children: ChildSink>(
    text: &str,
    part: &str,
    is_main: bool,
    rels: &[Rel],
    shared: &mut Shared,
    out: &mut Emitter<'_, '_, Sink, Children>,
) -> Result<(), ConnError> {
    let mode = if !is_main {
        PageMode::None
    } else if text.contains("lastRenderedPageBreak") {
        PageMode::Rendered
    } else if text.contains("pageBreakBefore") || text.contains("w:type=\"page\"") {
        PageMode::Hard
    } else {
        PageMode::None
    };
    let mut parser = PartParser {
        part,
        rels: office::rels_by_id(rels),
        shared,
        mode,
        page: 1,
        stack: Vec::new(),
        skip: 0,
        paras: Vec::new(),
        tables: Vec::new(),
        revisions: Vec::new(),
        fields: Vec::new(),
        nodes: Nodes::new(),
        external: Vec::new(),
    };
    let mut reader = office::reader(text);
    loop {
        if out.stopped() {
            break;
        }
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                if parser.skip > 0 {
                    parser.skip += 1;
                    continue;
                }
                if parser.skipped_subtree(&e) {
                    parser.skip = 1;
                    continue;
                }
                let tag = parser.open(&e);
                parser.stack.push(tag);
            }
            Ok(Event::Empty(e)) => {
                if parser.skip > 0 || parser.skipped_subtree(&e) {
                    continue;
                }
                let tag = parser.open(&e);
                parser.stack.push(tag);
                parser.stack.pop();
                parser.close(tag);
            }
            Ok(Event::End(_)) => {
                if parser.skip > 0 {
                    parser.skip -= 1;
                    continue;
                }
                let Some(tag) = parser.stack.pop() else {
                    out.note_partial();
                    break;
                };
                parser.close(tag);
                if parser.paras.is_empty() && parser.tables.is_empty() {
                    parser.nodes.flush(out)?;
                }
            }
            Ok(Event::Text(t)) => {
                if parser.skip == 0 {
                    let mut text = String::new();
                    push_text(&mut text, t.as_ref());
                    parser.text(&text);
                }
            }
            Ok(Event::CData(c)) => {
                if parser.skip == 0 {
                    parser.text(&String::from_utf8_lossy(c.as_ref()));
                }
            }
            Ok(Event::GeneralRef(r)) => {
                if parser.skip == 0 {
                    let mut text = String::new();
                    push_ref(&mut text, r.as_ref());
                    parser.text(&text);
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
    if !parser.stack.is_empty() && !out.stopped() {
        out.note_partial();
    }
    // 读坏了的部件：把还开着的段落与表格收尾，已读到的照常发出
    while let Some(tag) = parser.stack.pop() {
        parser.close(tag);
    }
    parser.nodes.flush(out)?;
    for (kind, target) in std::mem::take(&mut parser.external) {
        out.external_ref(kind, &target);
    }
    Ok(())
}

impl PartParser<'_> {
    /// 整棵子树不读：`mc:Fallback`（与 `mc:Choice` 重复的内容）、脚注与尾注的分隔符。
    fn skipped_subtree(&self, element: &BytesStart<'_>) -> bool {
        match local(element.name().as_ref()) {
            b"Fallback" => true,
            b"footnote" | b"endnote" => attr(element, b"type").is_some_and(|kind| {
                matches!(
                    kind.as_str(),
                    "separator" | "continuationSeparator" | "continuationNotice"
                )
            }),
            _ => false,
        }
    }

    fn parent(&self) -> Option<Tag> {
        self.stack.last().copied()
    }

    fn grandparent(&self) -> Option<Tag> {
        self.stack.len().checked_sub(2).map(|at| self.stack[at])
    }

    fn page(&self) -> Option<u32> {
        (self.mode != PageMode::None).then_some(self.page)
    }

    /// 翻到下一页；当前段落还没有文字时，它算在新的一页上。
    fn next_page(&mut self) {
        self.page = self.page.saturating_add(1);
        let page = self.page;
        if let Some(para) = self.paras.last_mut()
            && para.text.trim().is_empty()
        {
            para.page = Some(page);
        }
    }

    /// 当前打开的单元格（缓冲里的下标）。
    fn open_cell(&self) -> Option<usize> {
        self.tables
            .last()
            .and_then(|table| table.cell.as_ref())
            .and_then(|cell| cell.node)
    }

    /// `w:tr` 可以包在 `w:customXml` / `w:sdt` 里：最近的表格还开着、且不在格里就算。
    fn in_table_body(&self) -> bool {
        self.tables.last().is_some_and(|table| table.cell.is_none())
    }

    /// 开始一个元素，返回压栈的标记。
    fn open(&mut self, element: &BytesStart<'_>) -> Tag {
        let qname = element.name();
        let name = local(qname.as_ref());
        let parent = self.parent();
        let in_props = matches!(
            parent,
            Some(Tag::RPr | Tag::PPr | Tag::TrPr | Tag::TcPr | Tag::Props)
        );
        match name {
            b"p" => {
                let cell = self.open_cell();
                let page = self.page();
                self.paras.push(Para {
                    cell,
                    page,
                    style: None,
                    outline: None,
                    numbering: None,
                    text: String::new(),
                    run_hidden: false,
                    hidden: Vec::new(),
                    hidden_open: false,
                    revisions: Vec::new(),
                    images: Vec::new(),
                    comments: Vec::new(),
                });
                Tag::P
            }
            b"pPr" if parent == Some(Tag::P) => Tag::PPr,
            b"rPr" if matches!(parent, Some(Tag::R | Tag::PPr)) => Tag::RPr,
            b"rPrChange" | b"pPrChange" | b"tblPr" | b"tblPrEx" | b"sectPr" | b"tblPrChange"
            | b"trPrChange" | b"tcPrChange" | b"sectPrChange" => Tag::Props,
            b"numPr" if parent == Some(Tag::PPr) => Tag::NumPr,
            b"pStyle" if parent == Some(Tag::PPr) => {
                if let Some(para) = self.paras.last_mut() {
                    para.style = attr(element, b"val");
                }
                Tag::Other
            }
            b"outlineLvl" if parent == Some(Tag::PPr) => {
                if let Some(para) = self.paras.last_mut() {
                    para.outline = attr(element, b"val").and_then(|v| v.trim().parse().ok());
                }
                Tag::Other
            }
            b"numId" if parent == Some(Tag::NumPr) => {
                if let Some(para) = self.paras.last_mut() {
                    let on = attr(element, b"val").is_some_and(|v| v.trim() != "0");
                    let level = para.numbering.map_or(0, |(_, level)| level);
                    para.numbering = Some((on, level));
                }
                Tag::Other
            }
            b"ilvl" if parent == Some(Tag::NumPr) => {
                if let Some(para) = self.paras.last_mut() {
                    let level = attr(element, b"val")
                        .and_then(|v| v.trim().parse::<u8>().ok())
                        .unwrap_or(0);
                    let on = para.numbering.is_none_or(|(on, _)| on);
                    para.numbering = Some((on, level));
                }
                Tag::Other
            }
            b"pageBreakBefore" if parent == Some(Tag::PPr) => {
                if self.mode == PageMode::Hard && !attr_is_off(element, b"val") {
                    self.page = self.page.saturating_add(1);
                    let page = self.page;
                    if let Some(para) = self.paras.last_mut() {
                        para.page = Some(page);
                    }
                }
                Tag::Other
            }
            b"r" => {
                let styles = &self.shared.styles;
                if let Some(para) = self.paras.last_mut() {
                    para.run_hidden = para
                        .style
                        .as_deref()
                        .is_some_and(|style| styles.vanish(style));
                }
                Tag::R
            }
            b"rStyle" if parent == Some(Tag::RPr) && self.grandparent() == Some(Tag::R) => {
                let hidden =
                    attr(element, b"val").is_some_and(|style| self.shared.styles.vanish(&style));
                if hidden && let Some(para) = self.paras.last_mut() {
                    para.run_hidden = true;
                }
                Tag::Other
            }
            b"vanish" | b"specVanish"
                if parent == Some(Tag::RPr) && self.grandparent() == Some(Tag::R) =>
            {
                if let Some(para) = self.paras.last_mut() {
                    para.run_hidden = !attr_is_off(element, b"val");
                }
                Tag::Other
            }
            b"t" if parent == Some(Tag::R) => Tag::T,
            b"delText" if parent == Some(Tag::R) => Tag::DelText,
            b"instrText" if parent == Some(Tag::R) => Tag::InstrText,
            b"tab" if parent == Some(Tag::R) => {
                self.run_text("\t");
                Tag::Other
            }
            b"br" | b"cr" if parent == Some(Tag::R) => {
                if name == b"br"
                    && self.mode == PageMode::Hard
                    && attr(element, b"type").as_deref() == Some("page")
                {
                    self.next_page();
                }
                self.run_text("\n");
                Tag::Other
            }
            b"noBreakHyphen" if parent == Some(Tag::R) => {
                self.run_text("-");
                Tag::Other
            }
            b"lastRenderedPageBreak" => {
                if self.mode == PageMode::Rendered {
                    self.next_page();
                }
                Tag::Other
            }
            b"ins" | b"moveTo" | b"del" | b"moveFrom" if !in_props => {
                let change = if matches!(name, b"ins" | b"moveTo") {
                    RevisionChange::Inserted
                } else {
                    RevisionChange::Deleted
                };
                self.revisions.push(RevisionRecord {
                    change,
                    author: attr(element, b"author").filter(|author| !author.is_empty()),
                    date: attr(element, b"date").filter(|date| !date.is_empty()),
                    text: String::new(),
                });
                if change == RevisionChange::Inserted {
                    Tag::Ins
                } else {
                    Tag::Del
                }
            }
            b"fldChar" if parent == Some(Tag::R) => {
                match attr(element, b"fldCharType").as_deref() {
                    Some("begin") => self.fields.push(Field {
                        instr: String::new(),
                        done: false,
                    }),
                    Some("separate") => self.finish_field(false),
                    Some("end") => self.finish_field(true),
                    _ => {}
                }
                Tag::Other
            }
            b"fldSimple" => {
                if let Some(instr) = attr(element, b"instr") {
                    self.field_instruction(&instr);
                }
                Tag::Other
            }
            b"commentReference" if parent == Some(Tag::R) => {
                if let (Some(id), Some(para)) = (attr(element, b"id"), self.paras.last_mut()) {
                    para.comments.push(id);
                }
                Tag::Other
            }
            b"blip" => {
                if let Some(id) = attr(element, b"embed") {
                    self.image(&id);
                }
                Tag::Other
            }
            b"imagedata" => {
                if let Some(id) = attr(element, b"id") {
                    self.image(&id);
                }
                Tag::Other
            }
            b"tbl" => {
                let parent_cell = self.open_cell();
                let locator = member_locator(self.part, self.page());
                let node = self.nodes.push(
                    BlockKind::Table {
                        rows: 0,
                        columns: 0,
                    },
                    String::new(),
                    locator,
                    None,
                    parent_cell,
                );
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
                Tag::Tbl
            }
            b"tblGrid" if parent == Some(Tag::Tbl) => Tag::TblGrid,
            b"gridCol" if parent == Some(Tag::TblGrid) => {
                if let Some(table) = self.tables.last_mut() {
                    table.grid = table.grid.saturating_add(1).min(MAX_COLUMNS);
                }
                Tag::Other
            }
            b"tr" if self.in_table_body() => {
                if let Some(table) = self.tables.last_mut() {
                    table.row = table.rows;
                    table.rows = table.rows.saturating_add(1);
                    table.column = 0;
                    table.previous = None;
                }
                Tag::Tr
            }
            b"trPr" if parent == Some(Tag::Tr) => Tag::TrPr,
            b"gridBefore" if parent == Some(Tag::TrPr) => {
                if let Some(table) = self.tables.last_mut() {
                    let skip = attr(element, b"val")
                        .and_then(|v| v.trim().parse::<u32>().ok())
                        .unwrap_or(0);
                    table.column = table.column.saturating_add(skip).min(MAX_COLUMNS);
                }
                Tag::Other
            }
            b"tc"
                if self
                    .tables
                    .last()
                    .is_some_and(|table| table.rows > 0 && table.cell.is_none()) =>
            {
                let locator = member_locator(self.part, self.page());
                if let Some(table) = self.tables.last_mut() {
                    let node = self.nodes.push(
                        BlockKind::TableCell {
                            row: table.row,
                            column: table.column,
                            row_span: 1,
                            col_span: 1,
                        },
                        String::new(),
                        locator,
                        None,
                        table.node,
                    );
                    if let Some(node) = node {
                        self.nodes.set_drop_if_empty(node);
                    }
                    table.cell = Some(Cell {
                        node,
                        span: 1,
                        merge: Merge::None,
                    });
                }
                Tag::Tc
            }
            b"tcPr" if parent == Some(Tag::Tc) => Tag::TcPr,
            b"gridSpan" if parent == Some(Tag::TcPr) => {
                if let Some(cell) = self.tables.last_mut().and_then(|t| t.cell.as_mut()) {
                    cell.span = attr(element, b"val")
                        .and_then(|v| v.trim().parse::<u32>().ok())
                        .unwrap_or(1)
                        .clamp(1, MAX_COLUMNS);
                }
                Tag::Other
            }
            b"vMerge" if parent == Some(Tag::TcPr) => {
                if let Some(cell) = self.tables.last_mut().and_then(|t| t.cell.as_mut()) {
                    cell.merge = if attr(element, b"val").as_deref() == Some("restart") {
                        Merge::Restart
                    } else {
                        Merge::Continue
                    };
                }
                Tag::Other
            }
            b"hMerge" if parent == Some(Tag::TcPr) => {
                if let Some(cell) = self.tables.last_mut().and_then(|t| t.cell.as_mut())
                    && attr(element, b"val").as_deref() != Some("restart")
                {
                    cell.merge = Merge::HContinue;
                }
                Tag::Other
            }
            _ => Tag::Other,
        }
    }

    /// 结束一个元素。
    fn close(&mut self, tag: Tag) {
        match tag {
            Tag::P => self.close_paragraph(),
            Tag::Ins | Tag::Del => {
                if let Some(record) = self.revisions.pop() {
                    let text = record.text.trim();
                    if !text.is_empty()
                        && let Some(para) = self.paras.last_mut()
                    {
                        para.revisions.push(RevisionRecord {
                            text: text.to_owned(),
                            ..record
                        });
                    }
                }
            }
            Tag::Tc => self.close_cell(),
            Tag::Tbl => {
                if let Some(table) = self.tables.pop()
                    && let Some(node) = table.node
                    && let Some(BlockKind::Table { rows, columns }) = self.nodes.kind_mut(node)
                {
                    *rows = table.rows;
                    *columns = table.grid.max(table.columns);
                }
            }
            _ => {}
        }
    }

    fn close_cell(&mut self) {
        let Some(table) = self.tables.last_mut() else {
            return;
        };
        let Some(cell) = table.cell.take() else {
            return;
        };
        let column = table.column;
        let span = cell.span;
        let end = column.saturating_add(span).min(MAX_COLUMNS);
        let origin = match cell.merge {
            Merge::Continue => table.origins.get(column as usize).copied().flatten(),
            Merge::HContinue => table.previous,
            Merge::None | Merge::Restart => None,
        };
        match (cell.node, origin) {
            (Some(node), Some(origin)) => {
                // 合并的延续格不另产出；格里若有文字，并进起始格
                match (cell.merge, self.nodes.kind_mut(origin)) {
                    (Merge::Continue, Some(BlockKind::TableCell { row_span, .. })) => {
                        *row_span = row_span.saturating_add(1);
                    }
                    (Merge::HContinue, Some(BlockKind::TableCell { col_span, .. })) => {
                        *col_span = col_span.saturating_add(span);
                    }
                    _ => {}
                }
                let extra = self
                    .nodes
                    .text_mut(node)
                    .map(std::mem::take)
                    .unwrap_or_default();
                let extra = extra.trim();
                if !extra.is_empty()
                    && let Some(text) = self.nodes.text_mut(origin)
                {
                    if !text.is_empty() {
                        text.push('\n');
                    }
                    text.push_str(extra);
                }
                self.nodes.set_skip(node, true, Some(origin));
            }
            (Some(node), None) => {
                if let Some(BlockKind::TableCell { col_span, .. }) = self.nodes.kind_mut(node) {
                    *col_span = span;
                }
                if table.origins.len() < end as usize {
                    table.origins.resize(end as usize, None);
                }
                for slot in &mut table.origins[column as usize..end as usize] {
                    *slot = Some(node);
                }
                table.previous = Some(node);
            }
            (None, _) => {}
        }
        table.column = end;
        table.columns = table.columns.max(end);
    }

    fn close_paragraph(&mut self) {
        let Some(para) = self.paras.pop() else {
            return;
        };
        let locator = member_locator(self.part, para.page);
        let text = para.text.trim().to_owned();
        let parent = para.cell;
        match para.cell {
            Some(cell) => {
                if !text.is_empty()
                    && let Some(cell_text) = self.nodes.text_mut(cell)
                {
                    if !cell_text.is_empty() {
                        cell_text.push('\n');
                    }
                    cell_text.push_str(&text);
                }
            }
            None => {
                if !text.is_empty() {
                    let kind = self.paragraph_kind(&para);
                    self.nodes.push(kind, text, locator.clone(), None, None);
                }
            }
        }
        for hidden in &para.hidden {
            let hidden = hidden.trim();
            if !hidden.is_empty() {
                self.nodes.push(
                    BlockKind::Paragraph,
                    hidden.to_owned(),
                    locator.clone(),
                    Some(HiddenReason::Text),
                    parent,
                );
            }
        }
        for revision in para.revisions {
            let hidden =
                (revision.change == RevisionChange::Deleted).then_some(HiddenReason::Revision);
            self.nodes.push(
                BlockKind::Revision {
                    change: revision.change,
                    author: revision.author,
                    date: revision.date,
                },
                revision.text,
                locator.clone(),
                hidden,
                parent,
            );
        }
        for image in &para.images {
            let kind = image_kind(&self.shared.sent, image);
            self.nodes.push(
                kind,
                String::new(),
                member_locator(image, para.page),
                None,
                parent,
            );
        }
        for id in para.comments {
            if self.shared.used_comments.contains(&id) {
                continue;
            }
            let Some(comment) = self.shared.comments.iter().find(|c| c.id == id) else {
                continue;
            };
            if comment.text.is_empty() {
                continue;
            }
            let (author, text) = (comment.author.clone(), comment.text.clone());
            self.nodes.push(
                BlockKind::Comment { author },
                text,
                member_locator(&self.shared.comments_part, para.page),
                None,
                parent,
            );
            self.shared.used_comments.insert(id);
        }
    }

    /// 段落的块类型：标题（段落或样式的大纲级别、内置标题样式名）、列表项（段落或样式的编号）、普通段落。
    fn paragraph_kind(&self, para: &Para) -> BlockKind {
        let styles = &self.shared.styles;
        let heading = match para.outline {
            Some(level) if level < 9 => Some(level + 1),
            Some(_) => None,
            None => para
                .style
                .as_deref()
                .and_then(|style| styles.heading_level(style)),
        };
        if let Some(level) = heading {
            return BlockKind::Heading { level };
        }
        let numbering = para.numbering.or_else(|| {
            para.style
                .as_deref()
                .and_then(|style| styles.numbering(style))
        });
        match numbering {
            Some((true, level)) => BlockKind::ListItem { level },
            _ => BlockKind::Paragraph,
        }
    }

    /// 文本事件：按所在元素分给正文、删除修订或域代码。
    fn text(&mut self, text: &str) {
        match self.parent() {
            Some(Tag::T) => self.run_text(text),
            Some(Tag::DelText) => {
                if let Some(record) = self
                    .revisions
                    .iter_mut()
                    .rev()
                    .find(|record| record.change == RevisionChange::Deleted)
                {
                    record.text.push_str(text);
                }
            }
            Some(Tag::InstrText) => {
                if let Some(field) = self.fields.last_mut()
                    && field.instr.len() < 64 * 1024
                {
                    field.instr.push_str(text);
                }
            }
            _ => {}
        }
    }

    /// 一段现行文字：隐藏的进隐藏段，否则进段落；在插入修订里的同时进修订。
    fn run_text(&mut self, text: &str) {
        if let Some(record) = self
            .revisions
            .iter_mut()
            .rev()
            .find(|record| record.change == RevisionChange::Inserted)
        {
            record.text.push_str(text);
        }
        let Some(para) = self.paras.last_mut() else {
            return;
        };
        if para.run_hidden {
            if !para.hidden_open {
                para.hidden.push(String::new());
                para.hidden_open = true;
            }
            if let Some(segment) = para.hidden.last_mut() {
                segment.push_str(text);
            }
        } else {
            para.hidden_open = false;
            para.text.push_str(text);
        }
    }

    fn image(&mut self, id: &str) {
        let Some(rel) = self.rels.get(id) else {
            return;
        };
        if rel.external {
            // 外链图片由关系表的扫描记下（只记录，不取）
            return;
        }
        let target = rel.target.clone();
        if let Some(para) = self.paras.last_mut()
            && !para.images.contains(&target)
        {
            para.images.push(target);
        }
    }

    /// `fldChar separate` / `end`：处理一次域代码；`end` 时出栈。
    fn finish_field(&mut self, end: bool) {
        let instr = match self.fields.last_mut() {
            Some(field) if !field.done => {
                field.done = true;
                Some(std::mem::take(&mut field.instr))
            }
            _ => None,
        };
        if let Some(instr) = instr {
            self.field_instruction(&instr);
        }
        if end {
            self.fields.pop();
        }
    }

    /// 域代码里的外部目标（只记录，PRS-005）。
    fn field_instruction(&mut self, instr: &str) {
        if let Some(found) = field_target(instr) {
            self.external.push(found);
        }
    }
}

/// 域代码 `INCLUDEPICTURE`、`INCLUDETEXT`、`HYPERLINK` 的目标（D82 第 1 点）：第一个不是开关的参数；`HYPERLINK \l` 这类
/// 文档内书签不算。域代码里的反斜杠写成 `\\`。
pub(super) fn field_target(instr: &str) -> Option<(ExternalRefKind, String)> {
    let tokens = field_tokens(instr);
    let keyword = tokens.first()?.0.to_ascii_uppercase();
    let default = match keyword.as_str() {
        "INCLUDEPICTURE" => ExternalRefKind::ExternalImage,
        "INCLUDETEXT" => ExternalRefKind::Other,
        "HYPERLINK" => ExternalRefKind::Hyperlink,
        _ => return None,
    };
    let mut index = 1;
    while let Some((token, quoted)) = tokens.get(index) {
        // 开关是一个反斜杠加字母或符号（`\l`、`\*`）；以两个反斜杠开头的是 UNC 路径
        if !quoted && token.starts_with('\\') && !token.starts_with("\\\\") {
            // 带参数的开关：\l 书签、\o 提示、\t 目标框架、\c 转换器、\m 图像映射
            let switch = token.to_ascii_lowercase();
            if matches!(switch.as_str(), "\\l" | "\\o" | "\\t" | "\\c" | "\\m") {
                index += 1;
            }
            index += 1;
            continue;
        }
        let target = token.trim();
        if target.is_empty() {
            return None;
        }
        return Some((office::external_kind(target, default), target.to_owned()));
    }
    None
}

/// 域代码分词：引号内为一个参数（`\\` 解成 `\`，`\"` 解成 `"`），其余按空白分。返回 `(参数, 是否带引号)`。
fn field_tokens(instr: &str) -> Vec<(String, bool)> {
    let mut tokens = Vec::new();
    let mut chars = instr.chars().peekable();
    while tokens.len() < 64 {
        while chars.peek().is_some_and(|ch| ch.is_whitespace()) {
            chars.next();
        }
        let Some(&first) = chars.peek() else {
            break;
        };
        let mut token = String::new();
        if first == '"' {
            chars.next();
            while let Some(ch) = chars.next() {
                match ch {
                    '"' => break,
                    '\\' if matches!(chars.peek(), Some('\\' | '"')) => {
                        token.extend(chars.next());
                    }
                    other => token.push(other),
                }
            }
            tokens.push((token, true));
        } else {
            while let Some(&ch) = chars.peek() {
                if ch.is_whitespace() {
                    break;
                }
                token.push(ch);
                chars.next();
            }
            tokens.push((token.replace("\\\\", "\\"), false));
        }
    }
    tokens
}

#[cfg(test)]
mod tests;
