//! ODF 电子表格（ods）：`content.xml` 的隐藏行列、批注与超链接 + `calamine` 的 `Ods`（ADR-0036 D66 第 1 点）。
//!
//! `calamine` 在构造时把整份 `content.xml` 读进内存（`Range`），所以单元格只能整张发出：超过
//! [`super::MAX_SHEET_CELLS`] / [`super::MAX_SHEET_BYTES`] 的工作表跳过并标 `truncated`。隐藏工作表由 calamine 的
//! `sheets_metadata()` 给出；隐藏行 / 列与批注由本文件读 `content.xml`（`table:visibility`、`office:annotation`）
//! 尽力而为：只有直接写在行 / 列 / 单元格上的可见性属性会被识别，样式表里定义的隐藏不计。

use std::collections::{HashMap, HashSet};

use calamine::{Ods, Reader, SheetVisible};
use clairmap_contracts::ir::{
    ChildRelation, ExternalRefKind, HiddenReason, MemberEntry, QualityFlag,
};
use quick_xml::Reader as XmlReader;
use quick_xml::events::{BytesStart, Event};
use zip::ZipArchive;

use crate::frame::ConnError;

use super::{
    Backend, BlockSource, ChildSink, ChildSpec, Emitter, IrSink, MAX_COMMENTS, Part, SeekableInput,
    a1, emit_dense_sheet, emit_properties, find_entry, formula_targets, is_bomb, list_zip_entries,
    read_part, target_kind,
};

/// 一个工作表在 `content.xml` 里的隐藏信息与批注。
#[derive(Default)]
struct OdsSheet {
    rows: HashSet<u32>,
    cols: Vec<(u32, u32)>,
    comments: Vec<OdsComment>,
}

struct OdsComment {
    cell: String,
    author: Option<String>,
    text: String,
}

/// `content.xml` 里本模块关心的内容。
#[derive(Default)]
struct OdsContent {
    sheets: HashMap<String, OdsSheet>,
    protected: bool,
    /// 工作表 / 注释 / 外部引用因限额被截断。
    truncated: bool,
}

/// 一个回传了内容（或因限额 / 炸弹判定被跳过）的嵌入条目。
struct ChildRecord {
    name: String,
    relation: ChildRelation,
    size: u64,
    packed: u64,
}

/// 一个 ODS 工作簿。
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
    let has_macros = entries.iter().any(|entry| {
        super::starts_with_ignore_case(&entry.name, "Basic/")
            || super::starts_with_ignore_case(&entry.name, "Scripts/")
    });
    // 整份读的工作簿：先按 content.xml 声明的大小估算，超过内存预算就不交给 calamine
    if let Some(entry) = find_entry(&entries, "content.xml")
        && entry.size > super::WHOLE_READ_EXPANDED_MAX
    {
        out.note_skipped(entry.size);
        return Ok(Backend::ok());
    }
    let mut content = OdsContent::default();
    let mut content_bomb = false;
    if let Some(entry) = find_entry(&entries, "content.xml") {
        match read_part(&mut archive, entry) {
            Part::Data(bytes) => content = parse_content(out, &bytes),
            Part::Skipped { bytes: _, bomb } => {
                out.note_partial();
                out.note_skipped(entry.size);
                content_bomb = bomb;
            }
        }
    } else {
        out.note_partial();
    }
    if content.truncated {
        out.note_skipped(0);
    }
    let children = collect_children(out, &mut archive, &entries)?;
    drop(archive);
    if content_bomb {
        // content.xml 是炸弹：不交给 calamine（它内部的解压不受这里的炸弹判定约束）
        return Ok(Backend::ok().ok_with(QualityFlag::PartialFailure));
    }

    let mut workbook = match Ods::new(&mut *source) {
        Ok(workbook) => workbook,
        Err(_) => {
            let failed = open_failed(out, source);
            return Ok(failed);
        }
    };
    let sheets: Vec<(String, SheetVisible)> = workbook
        .sheets_metadata()
        .iter()
        .map(|sheet| (sheet.name.clone(), sheet.visible))
        .collect();
    let properties = workbook.workbook_properties();
    let defined = workbook.defined_names().to_vec();

    if let Ok(properties) = &properties {
        emit_properties(out, properties)?;
    } else {
        out.note_partial();
    }
    out.metadata("has_macros", if has_macros { "true" } else { "false" })?;
    for (name, formula) in &defined {
        out.key_value(&format!("defined_name.{name}"), formula)?;
    }
    if content.protected {
        out.metadata("worksheet_protection", "true")?;
    }
    for child in &children {
        out.member(
            &child.name,
            MemberEntry::File,
            Some(child.size),
            Some(child.packed),
        )?;
    }

    for (name, visible) in &sheets {
        out.sheet_metadata(name, ods_sheet_hidden(*visible))?;
    }
    for (name, visible) in &sheets {
        let sheet_hidden = ods_sheet_hidden(*visible);
        let info = content.sheets.get(name);
        let hidden_rows = info.map(|info| &info.rows);
        let hidden_cols: &[(u32, u32)] = info.map_or(&[], |info| info.cols.as_slice());
        let range = match workbook.worksheet_range(name) {
            Ok(range) => range,
            Err(_) => {
                out.note_partial();
                out.table(name, sheet_hidden, 0, 0)?;
                continue;
            }
        };
        // 整张读：先按矩形大小估算，超过预算就跳过（emit_dense_sheet 里做）
        emit_dense_sheet(out, name, sheet_hidden, &range, hidden_rows, hidden_cols)?;
        if let Some(info) = info {
            for comment in info.comments.iter() {
                if out.stopped() {
                    break;
                }
                out.comment(
                    name,
                    &comment.cell,
                    comment.author.as_deref(),
                    comment.text.clone(),
                    sheet_hidden,
                )?;
            }
        }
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

fn ods_sheet_hidden(visible: SheetVisible) -> Option<HiddenReason> {
    match visible {
        SheetVisible::Visible => None,
        SheetVisible::Hidden => Some(HiddenReason::Sheet),
        SheetVisible::VeryHidden => Some(HiddenReason::VeryHiddenSheet),
    }
}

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

/// 嵌入对象（`Object N/` 下）与图片（`Pictures/`）：回传为子文件。
fn collect_children<S: BlockSource>(
    out: &mut Emitter<'_, '_, impl IrSink, impl ChildSink>,
    archive: &mut ZipArchive<&mut SeekableInput<S>>,
    entries: &[super::ZipEntry],
) -> Result<Vec<ChildRecord>, ConnError> {
    let mut records = Vec::new();
    for entry in entries {
        if !entry.is_file {
            continue;
        }
        let relation = if super::starts_with_ignore_case(&entry.name, "Pictures/") {
            ChildRelation::EmbeddedImage
        } else if is_embedded_object(&entry.name) {
            ChildRelation::EmbeddedObject
        } else {
            continue;
        };
        records.push(ChildRecord {
            name: entry.name.clone(),
            relation,
            size: entry.size,
            packed: entry.packed,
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
        out.child(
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
    }
    Ok(records)
}

/// ODF 的嵌入对象放在 `Object 1/`、`Object 2/` 这样的目录里；`ObjectReplacements/`（预览图）不算。
fn is_embedded_object(name: &str) -> bool {
    let Some((first, _)) = name.split_once('/') else {
        return false;
    };
    let lower = first.to_ascii_lowercase();
    lower.starts_with("object ") && !lower.starts_with("objectreplacements")
}

/// `content.xml` 的解析状态。
struct ContentParser {
    content: OdsContent,
    sheet: Option<String>,
    rows_seen: u32,
    row: u32,
    row_repeat: u32,
    column: u32,
    column_definition: u32,
    cell_repeat: u32,
    annotation: Option<Annotation>,
    in_creator: bool,
    in_paragraph: bool,
}

struct Annotation {
    row: u32,
    column: u32,
    author: String,
    text: String,
}

impl ContentParser {
    fn start<Sink: IrSink, Children: ChildSink>(
        &mut self,
        element: &BytesStart<'_>,
        out: &mut Emitter<'_, '_, Sink, Children>,
    ) -> Result<(), ConnError> {
        match element.local_name().as_ref() {
            b"table" => {
                let name = super::xml_attr(element, b"name").unwrap_or_default();
                self.rows_seen = 0;
                self.row = 0;
                self.row_repeat = 1;
                self.column = 0;
                self.column_definition = 0;
                self.cell_repeat = 1;
                if super::xml_attr_is_true(element, b"protected") {
                    self.content.protected = true;
                }
                self.content.sheets.entry(name.clone()).or_default();
                self.sheet = Some(name);
            }
            b"table-column" => {
                let repeat = repeat_of(element, b"number-columns-repeated");
                if is_hidden(element) {
                    let start = self.column_definition;
                    let end = start.saturating_add(repeat).saturating_sub(1);
                    if let Some(sheet) = self.sheet.as_ref()
                        && let Some(entry) = self.content.sheets.get_mut(sheet)
                    {
                        if entry.cols.len() < super::MAX_HIDDEN_ROWS {
                            entry.cols.push((start, end));
                        } else {
                            self.content.truncated = true;
                        }
                    }
                }
                self.column_definition = self.column_definition.saturating_add(repeat);
            }
            b"table-row" => {
                self.row = self.rows_seen;
                self.row_repeat = repeat_of(element, b"number-rows-repeated");
                self.column = 0;
                if is_hidden(element)
                    && let Some(sheet) = self.sheet.as_ref()
                    && let Some(entry) = self.content.sheets.get_mut(sheet)
                {
                    for offset in 0..self.row_repeat.min(1_000_000) {
                        let row = self.row.saturating_add(offset);
                        if entry.rows.len() >= super::MAX_HIDDEN_ROWS {
                            self.content.truncated = true;
                            break;
                        }
                        entry.rows.insert(row);
                    }
                }
            }
            b"table-cell" | b"covered-table-cell" => {
                self.cell_repeat = repeat_of(element, b"number-columns-repeated");
                if let Some(formula) = super::xml_attr(element, b"formula") {
                    for target in formula_targets(&formula) {
                        out.external_ref(target_kind(target), target);
                    }
                }
            }
            b"annotation" => {
                self.annotation = Some(Annotation {
                    row: self.row,
                    column: self.column,
                    author: String::new(),
                    text: String::new(),
                });
            }
            b"creator" if self.annotation.is_some() => self.in_creator = true,
            b"p" if self.annotation.is_some() => {
                self.in_paragraph = true;
                if let Some(annotation) = self.annotation.as_mut()
                    && !annotation.text.is_empty()
                {
                    annotation.text.push('\n');
                }
            }
            b"a" => {
                if let Some(href) = super::xml_attr(element, b"href")
                    && !href.is_empty()
                {
                    let kind = if href.starts_with("\\\\") {
                        ExternalRefKind::UncPath
                    } else {
                        ExternalRefKind::Hyperlink
                    };
                    out.external_ref(kind, &href);
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn end(&mut self, name: &[u8]) {
        match name {
            b"table-row" => {
                self.rows_seen = self.rows_seen.saturating_add(self.row_repeat.max(1));
                self.row_repeat = 1;
                self.column = 0;
            }
            b"table-cell" | b"covered-table-cell" => {
                self.column = self.column.saturating_add(self.cell_repeat.max(1));
                self.cell_repeat = 1;
            }
            b"annotation" => {
                if let Some(annotation) = self.annotation.take()
                    && !annotation.text.trim().is_empty()
                    && let Some(sheet) = self.sheet.as_ref()
                    && let Some(entry) = self.content.sheets.get_mut(sheet)
                {
                    if entry.comments.len() < MAX_COMMENTS {
                        entry.comments.push(OdsComment {
                            cell: a1(annotation.row, annotation.column),
                            author: (!annotation.author.trim().is_empty())
                                .then(|| annotation.author.trim().to_owned()),
                            text: annotation.text.trim().to_owned(),
                        });
                    } else {
                        self.content.truncated = true;
                    }
                }
                self.in_creator = false;
                self.in_paragraph = false;
            }
            b"creator" => self.in_creator = false,
            b"p" => self.in_paragraph = false,
            _ => {}
        }
    }

    fn text(&mut self, text: &str) {
        let Some(annotation) = self.annotation.as_mut() else {
            return;
        };
        if self.in_creator {
            annotation.author.push_str(text);
        } else if self.in_paragraph {
            annotation.text.push_str(text);
        }
    }
}

/// 解析 `content.xml`：隐藏工作表 / 行 / 列、批注、超链接与公式里的外部引用、工作表保护。
fn parse_content<Sink: IrSink, Children: ChildSink>(
    out: &mut Emitter<'_, '_, Sink, Children>,
    bytes: &[u8],
) -> OdsContent {
    let mut reader = XmlReader::from_reader(bytes);
    reader.config_mut().trim_text(false);
    let mut buf = Vec::new();
    let mut parser = ContentParser {
        content: OdsContent::default(),
        sheet: None,
        rows_seen: 0,
        row: 0,
        row_repeat: 1,
        column: 0,
        column_definition: 0,
        cell_repeat: 1,
        annotation: None,
        in_creator: false,
        in_paragraph: false,
    };
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(element)) => {
                if parser.start(&element, out).is_err() {
                    break;
                }
            }
            Ok(Event::Empty(element)) => {
                if parser.start(&element, out).is_err() {
                    break;
                }
                parser.end(element.local_name().as_ref());
            }
            Ok(Event::End(element)) => parser.end(element.local_name().as_ref()),
            Ok(Event::Text(text)) => {
                let Ok(decoded) = text.xml10_content() else {
                    continue;
                };
                let Ok(unescaped) = quick_xml::escape::unescape(&decoded) else {
                    continue;
                };
                parser.text(&unescaped);
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    // 合并隐藏列区间
    for sheet in parser.content.sheets.values_mut() {
        sheet.cols.sort_unstable();
        let mut merged: Vec<(u32, u32)> = Vec::new();
        for (start, end) in sheet.cols.drain(..) {
            match merged.last_mut() {
                Some((_, previous_end)) if start <= previous_end.saturating_add(1) => {
                    *previous_end = (*previous_end).max(end);
                }
                _ => merged.push((start, end)),
            }
        }
        sheet.cols = merged;
    }
    parser.content
}

/// `table:number-*-repeated` 的值（缺省 1；解析失败或为 0 也是 1）。
fn repeat_of(element: &BytesStart<'_>, name: &[u8]) -> u32 {
    super::xml_attr(element, name)
        .and_then(|value| value.parse::<u64>().ok())
        .map_or(1, |value| u32::try_from(value).unwrap_or(u32::MAX).max(1))
}

/// `table:visibility` 为 `collapse` 或 `filter` 表示隐藏。
fn is_hidden(element: &BytesStart<'_>) -> bool {
    super::xml_attr(element, b"visibility").is_some_and(|value| {
        value.eq_ignore_ascii_case("collapse") || value.eq_ignore_ascii_case("filter")
    })
}

#[cfg(test)]
mod tests {}
