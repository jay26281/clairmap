//! OOXML 工作簿（xlsx、xlsm、xlsb）：ZIP 部件 + `calamine` 的单元格读取（ADR-0036 D66 第 1 点）。
//!
//! 先用 `zip` 读部件：`xl/workbook.xml`（工作表名与关系）、工作表 XML（隐藏行 / 隐藏列、保护标志）、批注、
//! 工作表与外部链接的关系（`TargetMode="External"` 的超链接与外部工作簿）、`xl/connections.xml`（数据连接）、
//! `xl/embeddings/` 与 `xl/media/`（嵌入对象与图片）。部件仍受炸弹判定约束（[`super::read_part`]）。
//! 切片 6（ADR-0037 D78 第 2 点）：xlsx / xlsm 还读工作表的绘图部件（`xl/drawings/drawingN.xml` 与它的关系），找出每张
//! 图片锚定在哪张表、哪个单元格，在那张表的单元格之后发一个 `image` 占位块，`child_sha256` 指向回传的图片子文件；
//! xlsb 不做（工作表清单是二进制，切片 7 再议）。
//!
//! 再交给 `calamine`：xlsx / xlsm 用 `Xlsx`，xlsb 用 `Xlsb`。单元格逐条读取（`worksheet_cells_reader`），
//! 不整张读进内存；公式取缓存值，公式文本只用来抽外部引用。文档属性、定义名称、VBA 模块都由 `calamine` 给出。
//! xlsb 的隐藏行 / 隐藏列要解析二进制记录，本版不做（ADR-0036 D66 第 1 点允许尽力而为），记入报告。

use std::collections::{HashMap, HashSet};

use calamine::{Reader, SheetType, SheetVisible, Xlsb, Xlsx};
use clairmap_contracts::ir::{
    ChildRelation, ExternalRefKind, HiddenReason, MemberEntry, QualityFlag,
};
use quick_xml::Reader as XmlReader;
use quick_xml::events::{BytesStart, Event};
use zip::ZipArchive;

use crate::frame::ConnError;

use super::super::emit::ChildOutcome;
use super::{
    Backend, BlockSource, ChildSink, ChildSpec, Emitter, IrSink, MAX_COMMENTS, MAX_FORMULAS,
    MAX_HIDDEN_ROWS, Part, SeekableInput, cell_hidden, data_ref_text, emit_properties, emit_vba,
    find_entry, formula_targets, hidden_columns_contain, is_bomb, list_zip_entries, read_part,
    target_kind,
};

/// `xl/workbook.xml` 里的一个工作表。
struct SheetRef {
    name: String,
    /// 关系 ID（`r:id`），用来在工作簿关系里找部件路径。
    rid: String,
}

/// `xl/workbook.xml` 里本模块关心的内容。
#[derive(Default)]
struct WorkbookXml {
    sheets: Vec<SheetRef>,
    write_protection: bool,
}

/// 工作表 XML 里本模块关心的内容（隐藏行列与保护标志）。
#[derive(Default)]
struct SheetXml {
    rows: HashSet<u32>,
    cols: Vec<(u32, u32)>,
    protected: bool,
    /// 隐藏行 / 列的条目数超过上限：调用方标 `truncated`。
    truncated: bool,
}

/// 一条批注（作者可选）。
struct CommentRecord {
    sheet: String,
    cell: String,
    author: Option<String>,
    text: String,
}

/// 一个回传了内容（或因限额 / 炸弹判定被跳过）的嵌入条目。
struct ChildRecord {
    name: String,
    relation: ChildRelation,
    size: u64,
    packed: u64,
    /// 回传了内容时，内容的 SHA-256。
    sha256: Option<[u8; 32]>,
}

/// 一张锚定在工作表上的图片（绘图部件里的 `<xdr:pic>`）。
struct ImageAnchor {
    sheet: String,
    /// 锚定的左上角单元格（A1）；`absoluteAnchor` 没有单元格。
    cell: Option<String>,
    /// 图片部件的路径（如 `xl/media/image1.png`）。
    media: String,
}

/// 每个工作簿至多记录的图片锚点（畸形文件的上限；超出标 `truncated`）。
const MAX_IMAGE_ANCHORS: usize = 10_000;

/// ZIP 部件阶段收集到的全部信息。
#[derive(Default)]
struct Parts {
    hidden: HashMap<String, SheetXml>,
    comments: Vec<CommentRecord>,
    key_values: Vec<(String, String)>,
    children: Vec<ChildRecord>,
    images: Vec<ImageAnchor>,
    write_protection: bool,
    worksheet_protection: bool,
}

/// 一个 OOXML 工作簿。
pub(super) fn parse<S, Sink, Children>(
    out: &mut Emitter<'_, '_, Sink, Children>,
    source: &mut SeekableInput<S>,
) -> Result<Backend, ConnError>
where
    S: BlockSource,
    Sink: IrSink,
    Children: ChildSink,
{
    let mut archive = match ZipArchive::new(&mut *source) {
        Ok(archive) => archive,
        Err(_) => return Ok(open_failed(out, source)),
    };
    let (entries, entries_truncated) = list_zip_entries(&mut archive);
    if entries_truncated {
        out.note_skipped(0);
    }
    let is_xlsb = find_entry(&entries, "xl/workbook.bin").is_some();
    let macro_entry = find_entry(&entries, "xl/vbaProject.bin");
    let macro_part = macro_entry.is_some();
    // vbaProject.bin 由 calamine 整个读进内存：炸弹或超大的部件不交给它
    let macro_readable =
        macro_entry.is_none_or(|entry| !is_bomb(entry) && entry.size <= super::PART_MEMORY_MAX);
    if let Some(entry) = macro_entry
        && !macro_readable
    {
        out.note_skipped(entry.size);
        if is_bomb(entry) {
            out.note_partial();
        }
    }
    // 工作簿主部件本身是压缩炸弹：连 calamine 都不打开（它内部的解压不受本模块的炸弹判定约束）
    let workbook_entry = find_entry(
        &entries,
        if is_xlsb {
            "xl/workbook.bin"
        } else {
            "xl/workbook.xml"
        },
    );
    if let Some(entry) = workbook_entry
        && is_bomb(entry)
    {
        out.note_partial();
        out.note_skipped(entry.size);
        return Ok(Backend::ok());
    }
    let mut parts = Parts::default();
    if !is_xlsb {
        collect_xlsx_parts(out, &mut archive, &entries, &mut parts)?;
    }
    collect_common_parts(out, &mut archive, &entries, &mut parts)?;
    collect_children(out, &mut archive, &entries, &mut parts)?;
    drop(archive);
    if is_xlsb {
        parse_xlsb(out, source, parts, macro_part, macro_readable)
    } else {
        parse_xlsx(out, source, parts, macro_part, macro_readable)
    }
}

/// ZIP / OLE 结构打不开：配额用尽是内容层的截断（`ok` + `truncated`），其余是无法继续的解析错误（`failed`）。
fn open_failed<S: BlockSource, Sink: IrSink, Children: ChildSink>(
    out: &mut Emitter<'_, '_, Sink, Children>,
    source: &SeekableInput<S>,
) -> Backend {
    if source.quota_exhausted() {
        out.note_skipped(source.len().saturating_sub(source.pos()));
        Backend::ok()
    } else {
        Backend::failed()
    }
}

/// 读 `xl/workbook.xml`、它的关系、每个工作表的 XML 与批注。只对 xlsx / xlsm 调用（xlsb 的工作表清单是二进制）。
fn collect_xlsx_parts<S: BlockSource>(
    out: &mut Emitter<'_, '_, impl IrSink, impl ChildSink>,
    archive: &mut ZipArchive<&mut SeekableInput<S>>,
    entries: &[super::ZipEntry],
    parts: &mut Parts,
) -> Result<(), ConnError> {
    let Some(workbook_entry) = find_entry(entries, "xl/workbook.xml") else {
        out.note_partial();
        return Ok(());
    };
    let Part::Data(workbook_bytes) = read_part(archive, workbook_entry) else {
        out.note_partial();
        out.note_skipped(workbook_entry.size);
        return Ok(());
    };
    let workbook = parse_workbook_xml(&workbook_bytes);
    parts.write_protection |= workbook.write_protection;

    let Some(rels_entry) = find_entry(entries, "xl/_rels/workbook.xml.rels") else {
        out.note_partial();
        return Ok(());
    };
    let Part::Data(rels_bytes) = read_part(archive, rels_entry) else {
        out.note_partial();
        out.note_skipped(rels_entry.size);
        return Ok(());
    };
    let mut targets = HashMap::new();
    for rel in parse_rels(&rels_bytes) {
        targets.insert(rel.id, rel.target);
    }
    let mut sheet_parts = Vec::new();
    for sheet in workbook.sheets {
        let Some(target) = targets.get(&sheet.rid) else {
            out.note_partial();
            continue;
        };
        sheet_parts.push((sheet.name, normalize_part("xl", target)));
    }

    // 隐藏行 / 隐藏列与工作表保护
    for (name, path) in &sheet_parts {
        let Some(entry) = find_entry(entries, path) else {
            out.note_partial();
            continue;
        };
        let Part::Data(bytes) = read_part(archive, entry) else {
            out.note_partial();
            out.note_skipped(entry.size);
            continue;
        };
        let info = parse_sheet_xml(&bytes);
        parts.worksheet_protection |= info.protected;
        if info.truncated {
            out.note_skipped(0);
        }
        parts.hidden.insert(name.clone(), info);
    }

    // 批注：工作表关系里 Type 以 `/comments` 结尾的那一条指向 comments 部件
    for (name, path) in &sheet_parts {
        let Some(rels_entry) = find_entry(entries, &sheet_rels_path(path)) else {
            continue;
        };
        let Part::Data(rels_bytes) = read_part(archive, rels_entry) else {
            out.note_partial();
            out.note_skipped(rels_entry.size);
            continue;
        };
        for rel in parse_rels(&rels_bytes) {
            if !rel.external && rel.kind.to_ascii_lowercase().ends_with("/drawing") {
                let drawing = normalize_part(dirname(path), &rel.target);
                collect_drawing_images(out, archive, entries, name, &drawing, parts);
                continue;
            }
            if rel.external || !rel.kind.to_ascii_lowercase().ends_with("/comments") {
                continue;
            }
            let comments_path = normalize_part(dirname(path), &rel.target);
            let Some(comments_entry) = find_entry(entries, &comments_path) else {
                out.note_partial();
                continue;
            };
            let Part::Data(bytes) = read_part(archive, comments_entry) else {
                out.note_partial();
                out.note_skipped(comments_entry.size);
                continue;
            };
            for comment in parse_comments_xml(&bytes) {
                if parts.comments.len() >= MAX_COMMENTS {
                    out.note_skipped(0);
                    break;
                }
                parts.comments.push(CommentRecord {
                    sheet: name.clone(),
                    cell: comment.cell,
                    author: comment.author,
                    text: comment.text,
                });
            }
        }
    }
    Ok(())
}

/// 一个绘图部件里的图片：读它的关系（`r:embed` → 图片部件）与锚点，记进 `parts.images`。读不出只标 `partial_failure`。
fn collect_drawing_images<S: BlockSource>(
    out: &mut Emitter<'_, '_, impl IrSink, impl ChildSink>,
    archive: &mut ZipArchive<&mut SeekableInput<S>>,
    entries: &[super::ZipEntry],
    sheet: &str,
    drawing: &str,
    parts: &mut Parts,
) {
    let (Some(entry), Some(rels_entry)) = (
        find_entry(entries, drawing),
        find_entry(entries, &sheet_rels_path(drawing)),
    ) else {
        return;
    };
    let Part::Data(rels_bytes) = read_part(archive, rels_entry) else {
        out.note_partial();
        out.note_skipped(rels_entry.size);
        return;
    };
    let media: HashMap<String, String> = parse_rels(&rels_bytes)
        .into_iter()
        .filter(|rel| !rel.external && rel.kind.to_ascii_lowercase().ends_with("/image"))
        .map(|rel| (rel.id, normalize_part(dirname(drawing), &rel.target)))
        .collect();
    if media.is_empty() {
        return;
    }
    let Part::Data(bytes) = read_part(archive, entry) else {
        out.note_partial();
        out.note_skipped(entry.size);
        return;
    };
    for (cell, embed) in parse_drawing_xml(&bytes) {
        let Some(path) = media.get(&embed) else {
            continue;
        };
        if parts.images.len() >= MAX_IMAGE_ANCHORS {
            out.note_skipped(0);
            return;
        }
        parts.images.push(ImageAnchor {
            sheet: sheet.to_string(),
            cell,
            media: path.clone(),
        });
    }
}

/// 两类格式共用的部件：外部引用（超链接、外部工作簿链接）与数据连接。
fn collect_common_parts<S: BlockSource>(
    out: &mut Emitter<'_, '_, impl IrSink, impl ChildSink>,
    archive: &mut ZipArchive<&mut SeekableInput<S>>,
    entries: &[super::ZipEntry],
    parts: &mut Parts,
) -> Result<(), ConnError> {
    for entry in entries {
        if !entry.is_file {
            continue;
        }
        let sheet_rels = starts_with_ignore_case(&entry.name, "xl/worksheets/_rels/")
            && ends_with_ignore_case(&entry.name, ".rels");
        let external_rels = starts_with_ignore_case(&entry.name, "xl/externallinks/_rels/")
            && ends_with_ignore_case(&entry.name, ".rels");
        if !sheet_rels && !external_rels {
            continue;
        }
        let Part::Data(bytes) = read_part(archive, entry) else {
            out.note_partial();
            out.note_skipped(entry.size);
            continue;
        };
        for rel in parse_rels(&bytes) {
            if !rel.external {
                continue;
            }
            let kind = if rel.target.starts_with("\\\\") {
                ExternalRefKind::UncPath
            } else if sheet_rels {
                ExternalRefKind::Hyperlink
            } else {
                ExternalRefKind::Other
            };
            out.external_ref(kind, &rel.target);
        }
    }

    let Some(entry) = find_entry(entries, "xl/connections.xml") else {
        return Ok(());
    };
    let Part::Data(bytes) = read_part(archive, entry) else {
        out.note_partial();
        out.note_skipped(entry.size);
        return Ok(());
    };
    let connections = parse_connections(&bytes);
    if connections.truncated {
        out.note_skipped(0);
    }
    parts.key_values.extend(connections.key_values);
    for target in connections.targets {
        out.external_ref(target_kind(&target), &target);
    }
    Ok(())
}

/// 嵌入对象（`xl/embeddings/`）与图片（`xl/media/`）：回传为子文件，并记下 `member` 块要用的信息。
fn collect_children<S: BlockSource>(
    out: &mut Emitter<'_, '_, impl IrSink, impl ChildSink>,
    archive: &mut ZipArchive<&mut SeekableInput<S>>,
    entries: &[super::ZipEntry],
    parts: &mut Parts,
) -> Result<(), ConnError> {
    for entry in entries {
        if !entry.is_file {
            continue;
        }
        let relation = if starts_with_ignore_case(&entry.name, "xl/embeddings/") {
            ChildRelation::EmbeddedObject
        } else if starts_with_ignore_case(&entry.name, "xl/media/") {
            ChildRelation::EmbeddedImage
        } else {
            continue;
        };
        parts.children.push(ChildRecord {
            name: entry.name.clone(),
            relation,
            size: entry.size,
            packed: entry.packed,
            sha256: None,
        });
        if is_bomb(entry) {
            out.note_skipped_child(entry.size);
            continue;
        }
        let mut file = match archive.by_index(entry.index) {
            Ok(file) => file,
            Err(_) => {
                out.note_partial();
                continue;
            }
        };
        let outcome = out.child(
            ChildSpec {
                name: entry.name.clone(),
                name_raw: None,
                name_encoding: None,
                relation,
                modified: None,
                size: entry.size,
            },
            &mut file,
        )?;
        if let (ChildOutcome::Sent(sent), Some(record)) = (outcome, parts.children.last_mut()) {
            record.sha256 = Some(sent.sha256);
        }
    }
    Ok(())
}

/// xlsx / xlsm：`calamine` 的 `Xlsx`。
fn parse_xlsx<S: BlockSource, Sink: IrSink, Children: ChildSink>(
    out: &mut Emitter<'_, '_, Sink, Children>,
    source: &mut SeekableInput<S>,
    parts: Parts,
    macro_part: bool,
    macro_readable: bool,
) -> Result<Backend, ConnError> {
    let mut workbook = match Xlsx::new(&mut *source) {
        Ok(workbook) => workbook,
        Err(_) => {
            let failed = open_failed(out, source);
            return Ok(failed);
        }
    };
    let sheets: Vec<(String, SheetVisible, SheetType)> = workbook
        .sheets_metadata()
        .iter()
        .map(|sheet| (sheet.name.clone(), sheet.visible, sheet.typ))
        .collect();
    let properties = workbook.workbook_properties();
    let defined = workbook.defined_names().to_vec();
    let vba = if macro_part && macro_readable {
        match workbook.vba_project() {
            Ok(project) => project,
            Err(_) => {
                out.note_partial();
                None
            }
        }
    } else {
        None
    };

    emit_workbook_metadata(
        out,
        &parts,
        properties.as_ref().ok(),
        &defined,
        macro_part,
        vba.as_ref(),
    )?;
    for (name, visible, _) in &sheets {
        out.sheet_metadata(name, sheet_hidden(*visible))?;
    }
    for (name, visible, typ) in &sheets {
        emit_xlsx_sheet(out, &mut workbook, name, *visible, *typ, &parts)?;
    }
    if source.quota_exhausted() {
        out.note_skipped(source.len().saturating_sub(source.pos()));
    }
    let mut backend = Backend::ok();
    if out.partial {
        backend.quality.push(QualityFlag::PartialFailure);
    }
    Ok(backend)
}

/// xlsb：`calamine` 的 `Xlsb`。隐藏行列不解析（二进制记录），其余与 xlsx 相同。
fn parse_xlsb<S: BlockSource, Sink: IrSink, Children: ChildSink>(
    out: &mut Emitter<'_, '_, Sink, Children>,
    source: &mut SeekableInput<S>,
    parts: Parts,
    macro_part: bool,
    macro_readable: bool,
) -> Result<Backend, ConnError> {
    let mut workbook = match Xlsb::new(&mut *source) {
        Ok(workbook) => workbook,
        Err(_) => {
            let failed = open_failed(out, source);
            return Ok(failed);
        }
    };
    let sheets: Vec<(String, SheetVisible, SheetType)> = workbook
        .sheets_metadata()
        .iter()
        .map(|sheet| (sheet.name.clone(), sheet.visible, sheet.typ))
        .collect();
    let properties = workbook.workbook_properties();
    let defined = workbook.defined_names().to_vec();
    let vba = if macro_part && macro_readable {
        match workbook.vba_project() {
            Ok(project) => project,
            Err(_) => {
                out.note_partial();
                None
            }
        }
    } else {
        None
    };

    emit_workbook_metadata(
        out,
        &parts,
        properties.as_ref().ok(),
        &defined,
        macro_part,
        vba.as_ref(),
    )?;
    for (name, visible, _) in &sheets {
        out.sheet_metadata(name, sheet_hidden(*visible))?;
    }
    for (name, visible, typ) in &sheets {
        emit_xlsb_sheet(out, &mut workbook, name, *visible, *typ, &parts)?;
    }
    if source.quota_exhausted() {
        out.note_skipped(source.len().saturating_sub(source.pos()));
    }
    let mut backend = Backend::ok();
    if out.partial {
        backend.quality.push(QualityFlag::PartialFailure);
    }
    Ok(backend)
}

/// 文档级块：属性、宏标记、定义名称、VBA 模块、保护标志、嵌入条目的 `member` 块。
fn emit_workbook_metadata<Sink: IrSink, Children: ChildSink>(
    out: &mut Emitter<'_, '_, Sink, Children>,
    parts: &Parts,
    properties: Option<&calamine::WorkbookProperties>,
    defined: &[(String, String)],
    macro_part: bool,
    vba: Option<&calamine::vba::VbaProject>,
) -> Result<(), ConnError> {
    if let Some(properties) = properties {
        emit_properties(out, properties)?;
    }
    out.metadata("has_macros", if macro_part { "true" } else { "false" })?;
    for (name, formula) in defined {
        out.key_value(&format!("defined_name.{name}"), formula)?;
    }
    if let Some(project) = vba {
        emit_vba(out, project)?;
    }
    if parts.write_protection {
        out.metadata("write_protection", "true")?;
    }
    if parts.worksheet_protection {
        out.metadata("worksheet_protection", "true")?;
    }
    for child in &parts.children {
        out.member(
            &child.name,
            MemberEntry::File,
            Some(child.size),
            Some(child.packed),
        )?;
    }
    for (key, value) in &parts.key_values {
        out.key_value(key, value)?;
    }
    Ok(())
}

/// xlsx 的一个工作表：`table` + 逐单元格读取 + 批注。
fn emit_xlsx_sheet<S: BlockSource, Sink: IrSink, Children: ChildSink>(
    out: &mut Emitter<'_, '_, Sink, Children>,
    workbook: &mut Xlsx<&mut SeekableInput<S>>,
    name: &str,
    visible: SheetVisible,
    typ: SheetType,
    parts: &Parts,
) -> Result<(), ConnError> {
    let sheet_hidden = sheet_hidden(visible);
    let info = parts.hidden.get(name);
    let hidden_rows = info.map(|info| &info.rows);
    let hidden_cols: &[(u32, u32)] = info.map_or(&[], |info| info.cols.as_slice());
    let Some(parent) = out.table(name, sheet_hidden, 0, 0)? else {
        return Ok(());
    };
    if typ != SheetType::WorkSheet {
        // 图表页、宏表等没有单元格：只发一个空 table
        return emit_comments(out, parts, name, sheet_hidden);
    }
    let mut reader = match workbook.worksheet_cells_reader(name) {
        Ok(reader) => reader,
        Err(_) => {
            out.note_partial();
            emit_comments(out, parts, name, sheet_hidden)?;
            return Ok(());
        }
    };
    let mut formulas = 0usize;
    loop {
        if out.stopped() {
            return Ok(());
        }
        let cell = match reader.next_cell_with_formula() {
            Ok(Some(cell)) => cell,
            Ok(None) => break,
            Err(_) => {
                out.note_partial();
                break;
            }
        };
        let (row, column) = cell.pos;
        if let Some(text) = data_ref_text(&cell.value) {
            let hidden = cell_hidden(
                sheet_hidden,
                hidden_rows.is_some_and(|rows| rows.contains(&row)),
                hidden_columns_contain(hidden_cols, column),
            );
            out.cell(name, Some(parent), row, column, text, hidden)?;
        }
        if let Some(formula) = cell.formula {
            if formulas < MAX_FORMULAS {
                formulas += 1;
                for target in formula_targets(&formula) {
                    out.external_ref(target_kind(target), target);
                }
            } else {
                out.note_skipped(0);
                break;
            }
        }
    }
    emit_comments(out, parts, name, sheet_hidden)
}

/// xlsb 的一个工作表：值一遍、公式一遍（`calamine` 的两个流式接口各自从表头开始）。
fn emit_xlsb_sheet<S: BlockSource, Sink: IrSink, Children: ChildSink>(
    out: &mut Emitter<'_, '_, Sink, Children>,
    workbook: &mut Xlsb<&mut SeekableInput<S>>,
    name: &str,
    visible: SheetVisible,
    typ: SheetType,
    parts: &Parts,
) -> Result<(), ConnError> {
    let sheet_hidden = sheet_hidden(visible);
    let Some(parent) = out.table(name, sheet_hidden, 0, 0)? else {
        return Ok(());
    };
    if typ != SheetType::WorkSheet {
        return emit_comments(out, parts, name, sheet_hidden);
    }
    match workbook.worksheet_cells_reader(name) {
        Ok(mut reader) => loop {
            if out.stopped() {
                return Ok(());
            }
            let cell = match reader.next_cell() {
                Ok(Some(cell)) => cell,
                Ok(None) => break,
                Err(_) => {
                    out.note_partial();
                    break;
                }
            };
            let (row, column) = cell.get_position();
            if let Some(text) = data_ref_text(cell.get_value()) {
                out.cell(name, Some(parent), row, column, text, sheet_hidden)?;
            }
        },
        Err(_) => out.note_partial(),
    }
    // 公式文本只用来抽外部引用；共享公式的派生单元格给空串（calamine 的文档）
    match workbook.worksheet_cells_reader(name) {
        Ok(mut reader) => {
            let mut formulas = 0usize;
            loop {
                if out.stopped() {
                    break;
                }
                match reader.next_formula() {
                    Ok(Some(cell)) => {
                        let formula = cell.get_value();
                        if formula.is_empty() {
                            continue;
                        }
                        if formulas >= MAX_FORMULAS {
                            out.note_skipped(0);
                            break;
                        }
                        formulas += 1;
                        for target in formula_targets(formula) {
                            out.external_ref(target_kind(target), target);
                        }
                    }
                    Ok(None) => break,
                    Err(_) => {
                        out.note_partial();
                        break;
                    }
                }
            }
        }
        Err(_) => out.note_partial(),
    }
    emit_comments(out, parts, name, sheet_hidden)
}

/// 一张表的批注，然后是锚定在这张表上的图片占位块（切片 6）。
fn emit_comments<Sink: IrSink, Children: ChildSink>(
    out: &mut Emitter<'_, '_, Sink, Children>,
    parts: &Parts,
    sheet: &str,
    hidden: Option<HiddenReason>,
) -> Result<(), ConnError> {
    emit_comment_blocks(out, parts, sheet, hidden)?;
    for image in parts.images.iter().filter(|image| image.sheet == sheet) {
        if out.stopped() {
            break;
        }
        let sha256 = parts
            .children
            .iter()
            .find(|child| child.name == image.media)
            .and_then(|child| child.sha256);
        out.image(sheet, image.cell.as_deref(), sha256, hidden)?;
    }
    Ok(())
}

fn emit_comment_blocks<Sink: IrSink, Children: ChildSink>(
    out: &mut Emitter<'_, '_, Sink, Children>,
    parts: &Parts,
    sheet: &str,
    hidden: Option<HiddenReason>,
) -> Result<(), ConnError> {
    for comment in parts
        .comments
        .iter()
        .filter(|comment| comment.sheet == sheet)
    {
        if out.stopped() {
            break;
        }
        out.comment(
            sheet,
            &comment.cell,
            comment.author.as_deref(),
            comment.text.clone(),
            hidden,
        )?;
    }
    Ok(())
}

fn sheet_hidden(visible: SheetVisible) -> Option<HiddenReason> {
    match visible {
        SheetVisible::Visible => None,
        SheetVisible::Hidden => Some(HiddenReason::Sheet),
        SheetVisible::VeryHidden => Some(HiddenReason::VeryHiddenSheet),
    }
}

// ---------------------------------------------------------------------------
// XML 部件
// ---------------------------------------------------------------------------

/// 取一个属性（按本地名匹配，忽略命名空间前缀），实体已反转义。取不到或不是合法 UTF-8 时为 `None`。
fn attr(element: &BytesStart<'_>, name: &[u8]) -> Option<String> {
    super::xml_attr(element, name)
}

fn attr_is_true(element: &BytesStart<'_>, name: &[u8]) -> bool {
    super::xml_attr_is_true(element, name)
}

/// 解析 `xl/workbook.xml`：工作表名与关系 ID、写保护。
fn parse_workbook_xml(bytes: &[u8]) -> WorkbookXml {
    let mut out = WorkbookXml::default();
    let mut reader = XmlReader::from_reader(bytes);
    reader.config_mut().trim_text(false);
    let mut buf = Vec::new();
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(element)) | Ok(Event::Empty(element)) => {
                match element.local_name().as_ref() {
                    b"sheet" => {
                        let Some(name) = attr(&element, b"name") else {
                            continue;
                        };
                        let Some(rid) = attr(&element, b"id") else {
                            continue;
                        };
                        out.sheets.push(SheetRef { name, rid });
                    }
                    b"workbookProtection" => out.write_protection = true,
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

/// 一条 OPC 关系。
struct Rel {
    id: String,
    kind: String,
    target: String,
    external: bool,
}

/// 解析 `.rels` 部件（条目数有上限，防止畸形文件耗尽内存）。
fn parse_rels(bytes: &[u8]) -> Vec<Rel> {
    const MAX_RELS: usize = 200_000;
    let mut rels = Vec::new();
    let mut reader = XmlReader::from_reader(bytes);
    reader.config_mut().trim_text(false);
    let mut buf = Vec::new();
    loop {
        if rels.len() >= MAX_RELS {
            break;
        }
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(element)) | Ok(Event::Empty(element))
                if element.local_name().as_ref() == b"Relationship" =>
            {
                let Some(id) = attr(&element, b"Id") else {
                    continue;
                };
                let target = attr(&element, b"Target").unwrap_or_default();
                let kind = attr(&element, b"Type").unwrap_or_default();
                let external = attr(&element, b"TargetMode")
                    .is_some_and(|mode| mode.eq_ignore_ascii_case("External"));
                rels.push(Rel {
                    id,
                    kind,
                    target,
                    external,
                });
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    rels
}

/// 解析绘图部件（`xl/drawings/drawingN.xml`）：每个锚点（`twoCellAnchor` / `oneCellAnchor` / `absoluteAnchor`）里的
/// 图片（`<a:blip r:embed>`）与锚定的左上角单元格（`<xdr:from>` 的 `col` / `row`，从 0 起）。条目数有上限。
fn parse_drawing_xml(bytes: &[u8]) -> Vec<(Option<String>, String)> {
    let mut found = Vec::new();
    let mut reader = XmlReader::from_reader(bytes);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut in_from = false;
    // 正在读 `<xdr:from>` 里的哪一个：col 或 row
    let mut field: Option<&'static str> = None;
    let mut col: Option<u32> = None;
    let mut row: Option<u32> = None;
    loop {
        if found.len() >= MAX_IMAGE_ANCHORS {
            break;
        }
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(element)) => match element.local_name().as_ref() {
                b"twoCellAnchor" | b"oneCellAnchor" | b"absoluteAnchor" => {
                    col = None;
                    row = None;
                    in_from = false;
                }
                b"from" => in_from = true,
                b"col" if in_from => field = Some("col"),
                b"row" if in_from => field = Some("row"),
                b"blip" => {
                    if let Some(embed) = attr(&element, b"embed") {
                        found.push((col.zip(row).map(|(c, r)| super::a1(r, c)), embed));
                    }
                }
                _ => {}
            },
            Ok(Event::Empty(element)) if element.local_name().as_ref() == b"blip" => {
                if let Some(embed) = attr(&element, b"embed") {
                    found.push((col.zip(row).map(|(c, r)| super::a1(r, c)), embed));
                }
            }
            Ok(Event::Text(text)) => {
                if let Some(which) = field {
                    let value = std::str::from_utf8(text.as_ref())
                        .ok()
                        .and_then(|text| text.trim().parse::<u32>().ok());
                    match which {
                        "col" => col = value,
                        _ => row = value,
                    }
                }
            }
            Ok(Event::End(element)) => match element.local_name().as_ref() {
                b"from" => in_from = false,
                b"col" | b"row" => field = None,
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    found
}

/// 解析工作表 XML：隐藏行（`<row hidden="1" r="N">`）、隐藏列（`<col min max hidden="1">`）、工作表保护。
fn parse_sheet_xml(bytes: &[u8]) -> SheetXml {
    let mut info = SheetXml::default();
    let mut reader = XmlReader::from_reader(bytes);
    reader.config_mut().trim_text(false);
    let mut buf = Vec::new();
    let mut next_row = 0u32;
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(element)) | Ok(Event::Empty(element)) => {
                match element.local_name().as_ref() {
                    b"row" => {
                        let row = attr(&element, b"r")
                            .and_then(|value| value.parse::<u32>().ok())
                            .map(|row| row.saturating_sub(1))
                            .unwrap_or(next_row);
                        next_row = row.saturating_add(1);
                        if attr_is_true(&element, b"hidden") {
                            if info.rows.len() < MAX_HIDDEN_ROWS {
                                info.rows.insert(row);
                            } else {
                                info.truncated = true;
                            }
                        }
                    }
                    b"col" => {
                        let min = attr(&element, b"min")
                            .and_then(|value| value.parse::<u32>().ok())
                            .unwrap_or(1)
                            .max(1);
                        let max = attr(&element, b"max")
                            .and_then(|value| value.parse::<u32>().ok())
                            .unwrap_or(min)
                            .max(min);
                        if attr_is_true(&element, b"hidden") {
                            info.cols
                                .push((min.saturating_sub(1), max.saturating_sub(1)));
                        }
                        if info.cols.len() > MAX_HIDDEN_ROWS {
                            info.truncated = true;
                            info.cols.truncate(MAX_HIDDEN_ROWS);
                        }
                    }
                    b"sheetProtection" => info.protected = true,
                    _ => {}
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    info.cols = merge_intervals(info.cols);
    info
}

/// 合并重叠或相邻的隐藏列区间。
fn merge_intervals(mut intervals: Vec<(u32, u32)>) -> Vec<(u32, u32)> {
    intervals.sort_unstable();
    let mut merged: Vec<(u32, u32)> = Vec::new();
    for (start, end) in intervals {
        match merged.last_mut() {
            Some((_, previous_end)) if start <= previous_end.saturating_add(1) => {
                *previous_end = (*previous_end).max(end);
            }
            _ => merged.push((start, end)),
        }
    }
    merged
}

/// 一条解析出来的批注。
struct ParsedComment {
    cell: String,
    author: Option<String>,
    text: String,
}

/// 解析批注部件（`xl/comments*.xml`）：作者表 + 每条批注的引用与文字。
fn parse_comments_xml(bytes: &[u8]) -> Vec<ParsedComment> {
    let mut authors: Vec<String> = Vec::new();
    let mut comments: Vec<(String, Option<usize>, String)> = Vec::new();
    let mut reader = XmlReader::from_reader(bytes);
    reader.config_mut().trim_text(false);
    let mut buf = Vec::new();
    let mut author_buf = String::new();
    let mut text_buf = String::new();
    let mut in_author = false;
    let mut in_comment = false;
    let mut in_text = false;
    let mut current: Option<(String, Option<usize>)> = None;
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(element)) => match element.local_name().as_ref() {
                b"author" => {
                    author_buf.clear();
                    in_author = true;
                }
                b"comment" => {
                    let cell = attr(&element, b"ref").unwrap_or_default();
                    let author =
                        attr(&element, b"authorId").and_then(|value| value.parse::<usize>().ok());
                    current = Some((cell, author));
                    text_buf.clear();
                    in_comment = true;
                }
                b"t" if in_comment => in_text = true,
                _ => {}
            },
            Ok(Event::End(element)) => match element.local_name().as_ref() {
                b"author" => {
                    if in_author {
                        authors.push(std::mem::take(&mut author_buf));
                        in_author = false;
                    }
                }
                b"t" => in_text = false,
                b"comment" => {
                    if let Some((cell, author)) = current.take() {
                        comments.push((cell, author, std::mem::take(&mut text_buf)));
                    }
                    in_comment = false;
                    in_text = false;
                }
                _ => {}
            },
            Ok(Event::Text(text)) => {
                let Ok(decoded) = text.xml10_content() else {
                    continue;
                };
                let Ok(unescaped) = quick_xml::escape::unescape(&decoded) else {
                    continue;
                };
                if in_author {
                    author_buf.push_str(&unescaped);
                } else if in_comment && in_text {
                    text_buf.push_str(&unescaped);
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    comments
        .into_iter()
        .filter(|(_, _, text)| !text.is_empty())
        .map(|(cell, author, text)| ParsedComment {
            cell,
            author: author
                .and_then(|index| authors.get(index).cloned())
                .filter(|author| !author.is_empty()),
            text,
        })
        .collect()
}

// ---------------------------------------------------------------------------
// 数据连接
// ---------------------------------------------------------------------------

struct Connections {
    key_values: Vec<(String, String)>,
    targets: Vec<String>,
    truncated: bool,
}

/// 解析 `xl/connections.xml`：连接名与连接串作为 `key_value` 块；连接串里的地址进外部引用。
fn parse_connections(bytes: &[u8]) -> Connections {
    const MAX_CONNECTIONS: usize = 1_024;
    const MAX_KEY_VALUES: usize = 10_000;
    let mut out = Connections {
        key_values: Vec::new(),
        targets: Vec::new(),
        truncated: false,
    };
    let mut reader = XmlReader::from_reader(bytes);
    reader.config_mut().trim_text(false);
    let mut buf = Vec::new();
    let mut index: usize = 0;
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(element)) | Ok(Event::Empty(element)) => {
                let local = element.local_name().as_ref().to_vec();
                if local == b"connection" {
                    if index >= MAX_CONNECTIONS {
                        out.truncated = true;
                        break;
                    }
                    index += 1;
                }
                if index == 0 {
                    // 连接元素之外的属性不是连接串
                    buf.clear();
                    continue;
                }
                let element_name = String::from_utf8_lossy(&local).into_owned();
                for item in element.attributes().with_checks(false) {
                    let Ok(item) = item else {
                        continue;
                    };
                    let name = String::from_utf8_lossy(item.key.local_name().as_ref()).into_owned();
                    if ![
                        "name",
                        "type",
                        "description",
                        "connection",
                        "url",
                        "command",
                        "source",
                        "odcfile",
                        "server",
                        "database",
                    ]
                    .iter()
                    .any(|wanted| name.eq_ignore_ascii_case(wanted))
                    {
                        continue;
                    }
                    let Ok(value) = item.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                    else {
                        continue;
                    };
                    let value = value.into_owned();
                    if value.is_empty() {
                        continue;
                    }
                    let key = if local == b"connection" {
                        format!("connections[{}].@{}", index.saturating_sub(1), name)
                    } else {
                        format!(
                            "connections[{}].{}.@{}",
                            index.saturating_sub(1),
                            element_name,
                            name
                        )
                    };
                    if out.key_values.len() < MAX_KEY_VALUES {
                        out.key_values.push((key, value.clone()));
                    } else {
                        out.truncated = true;
                    }
                    collect_connection_targets(&value, &mut out.targets);
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    out
}

/// 连接串里的地址：URL / UNC 路径，以及 `Data Source=`、`Server=` 这类键的值。
fn collect_connection_targets(value: &str, targets: &mut Vec<String>) {
    for target in address_targets(value) {
        targets.push(target.to_owned());
    }
    for part in value.split(';') {
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        if ![
            "data source",
            "server",
            "host",
            "address",
            "network address",
            "url",
        ]
        .contains(&key.as_str())
        {
            continue;
        }
        let value = value.trim();
        if !value.is_empty() && !value.eq_ignore_ascii_case("(local)") {
            targets.push(value.to_owned());
        }
    }
}

/// 文本里所有 URL / UNC 路径。
fn address_targets(text: &str) -> Vec<&str> {
    let mut targets = Vec::new();
    let mut index = 0usize;
    while index < text.len() {
        if let Some((start, end)) = super::scan_address(text, index) {
            targets.push(&text[start..end]);
            index = end;
        } else {
            index += text[index..].chars().next().map_or(1, char::len_utf8);
        }
    }
    targets
}

// ---------------------------------------------------------------------------
// 路径
// ---------------------------------------------------------------------------

fn starts_with_ignore_case(value: &str, prefix: &str) -> bool {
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

/// 部件所在的目录（`xl/worksheets/sheet1.xml` → `xl/worksheets`）。
fn dirname(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(directory, _)| directory)
}

/// 工作表部件的关系部件路径（`xl/worksheets/sheet1.xml` → `xl/worksheets/_rels/sheet1.xml.rels`）。
fn sheet_rels_path(path: &str) -> String {
    let (directory, file) = path.rsplit_once('/').unwrap_or(("", path));
    if directory.is_empty() {
        format!("_rels/{file}.rels")
    } else {
        format!("{directory}/_rels/{file}.rels")
    }
}

/// 相对关系目标 → 部件路径（`..` 与 `.` 归一化；外部 URL 原样返回，调用方不会拿它找部件）。
fn normalize_part(base_dir: &str, target: &str) -> String {
    let target = target.trim().replace('\\', "/");
    if target.contains("://") {
        return target;
    }
    let target = target.strip_prefix('/').unwrap_or(&target);
    let joined = if base_dir.is_empty() {
        target.to_owned()
    } else {
        format!("{base_dir}/{target}")
    };
    let mut parts: Vec<&str> = Vec::new();
    for segment in joined.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

#[cfg(test)]
mod tests {
    use super::*;

    // REQ: PRS-010
    #[test]
    fn prs_010_drawing_xml_gives_anchor_cells_and_embeds() {
        let xml = br#"<xdr:wsDr xmlns:xdr="x" xmlns:a="a" xmlns:r="r">
          <xdr:twoCellAnchor><xdr:from><xdr:col>2</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>4</xdr:row></xdr:from>
            <xdr:to><xdr:col>9</xdr:col><xdr:row>20</xdr:row></xdr:to>
            <xdr:pic><xdr:blipFill><a:blip r:embed="rId1"/></xdr:blipFill></xdr:pic></xdr:twoCellAnchor>
          <xdr:absoluteAnchor><xdr:pos x="0" y="0"/><xdr:pic><xdr:blipFill><a:blip r:embed="rId2"></a:blip></xdr:blipFill></xdr:pic></xdr:absoluteAnchor>
          <xdr:oneCellAnchor><xdr:from><xdr:col>0</xdr:col><xdr:row>0</xdr:row></xdr:from><xdr:sp/></xdr:oneCellAnchor>
        </xdr:wsDr>"#;
        assert_eq!(
            parse_drawing_xml(xml),
            vec![
                (Some("C5".to_string()), "rId1".to_string()),
                (None, "rId2".to_string()),
            ]
        );
        assert!(parse_drawing_xml(b"<not xml").is_empty());
    }
}
