//! 旧版 Excel / WPS 表格（xls、xlt、et）：OLE 复合文档，`Workbook` / `Book` 流由 `calamine` 的 `Xls` 读取
//! （ADR-0036 D66 第 1 点）。`cfb` 只看流名与 BIFF 记录：宏存储（`_VBA_PROJECT_CUR`）、写保护（`WriteProtect` 记录）
//! 与工作表保护（`Protect` 记录）。
//!
//! `Xls` 在构造时把整份工作簿读进内存，所以单元格只能整张发出：超过 [`super::MAX_SHEET_CELLS`] /
//! [`super::MAX_SHEET_BYTES`] 的工作表跳过并标 `truncated`。隐藏工作表由 `calamine` 的 `sheets_metadata()` 给出；
//! 隐藏行 / 隐藏列与批注要解析 BIFF 记录，本版不做（ADR-0036 D66 第 1 点允许尽力而为），记入报告。

use std::io::Read;

use calamine::{Reader, SheetType, SheetVisible, Xls};
use clairmap_contracts::ir::{HiddenReason, QualityFlag};

use crate::frame::ConnError;

use super::{
    Backend, BlockSource, ChildSink, Emitter, IrSink, MAX_FORMULAS, SeekableInput,
    emit_dense_sheet, emit_properties, emit_vba, formula_targets, target_kind,
};

/// 扫描 BIFF 记录的保护标志时读入的 `Workbook` 流上限（字节）。
const PROTECTION_SCAN_MAX: u64 = 32 * 1024 * 1024;

/// 一个 xls / et 工作簿。
pub(super) fn parse<S, Sink, Children>(
    out: &mut Emitter<'_, '_, Sink, Children>,
    source: &mut SeekableInput<S>,
) -> Result<Backend, ConnError>
where
    S: BlockSource,
    Sink: IrSink,
    Children: ChildSink,
{
    // 整份读的工作簿：按输入大小先估，超过内存预算就不打开（xls 本身不压缩，输入大小就是内存下界）
    if source.len() > super::WHOLE_READ_INPUT_MAX {
        out.note_skipped(source.len());
        return Ok(Backend::ok());
    }
    // cfb 只看流名与 BIFF 记录；打不开不是致命错误（calamine 是否读得出由它自己决定）
    let (has_macros, write_protection, worksheet_protection) = scan_ole(source);
    if has_macros.is_none() {
        out.note_partial();
    }
    let mut workbook = match Xls::new(&mut *source) {
        Ok(workbook) => workbook,
        Err(_) => {
            if source.quota_exhausted() {
                out.note_skipped(source.len().saturating_sub(source.pos()));
                return Ok(Backend::ok());
            }
            return Ok(Backend::failed());
        }
    };
    let sheets: Vec<(String, SheetVisible, SheetType)> = workbook
        .sheets_metadata()
        .iter()
        .map(|sheet| (sheet.name.clone(), sheet.visible, sheet.typ))
        .collect();
    let properties = workbook.workbook_properties();
    let defined = workbook.defined_names().to_vec();
    let vba = match workbook.vba_project() {
        Ok(project) => project,
        Err(_) => {
            out.note_partial();
            None
        }
    };

    if let Ok(properties) = &properties {
        emit_properties(out, properties)?;
    } else {
        out.note_partial();
    }
    let has_macros = has_macros == Some(true) || vba.is_some();
    out.metadata("has_macros", if has_macros { "true" } else { "false" })?;
    for (name, formula) in &defined {
        out.key_value(&format!("defined_name.{name}"), formula)?;
    }
    if let Some(project) = &vba {
        emit_vba(out, project)?;
    }
    if write_protection {
        out.metadata("write_protection", "true")?;
    }
    if worksheet_protection {
        out.metadata("worksheet_protection", "true")?;
    }

    for (name, visible, _) in &sheets {
        out.sheet_metadata(name, sheet_hidden(*visible))?;
    }
    for (name, visible, typ) in &sheets {
        let hidden = sheet_hidden(*visible);
        if *typ != SheetType::WorkSheet {
            out.table(name, hidden, 0, 0)?;
            continue;
        }
        let range = match workbook.worksheet_range(name) {
            Ok(range) => range,
            Err(_) => {
                out.note_partial();
                out.table(name, hidden, 0, 0)?;
                continue;
            }
        };
        emit_dense_sheet(out, name, hidden, &range, None, &[])?;
        // 公式只用来抽外部引用（xls 的公式文本由 calamine 的 worksheet_formula 给出）
        if out.stopped() {
            continue;
        }
        match workbook.worksheet_formula(name) {
            Ok(formulas) => {
                let (row0, column0) = formulas.start().unwrap_or((0, 0));
                let _ = (row0, column0);
                let mut scanned = 0usize;
                for (_, _, formula) in formulas.cells() {
                    if formula.is_empty() {
                        continue;
                    }
                    if scanned >= MAX_FORMULAS {
                        out.note_skipped(0);
                        break;
                    }
                    scanned += 1;
                    for target in formula_targets(formula) {
                        out.external_ref(target_kind(target), target);
                    }
                }
            }
            Err(_) => out.note_partial(),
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

/// 用 `cfb` 看 OLE 流：宏存储是否存在（`None` 表示 cfb 打不开）、写保护与工作表保护。
fn sheet_hidden(visible: SheetVisible) -> Option<HiddenReason> {
    match visible {
        SheetVisible::Visible => None,
        SheetVisible::Hidden => Some(HiddenReason::Sheet),
        SheetVisible::VeryHidden => Some(HiddenReason::VeryHiddenSheet),
    }
}

fn scan_ole<S: BlockSource>(source: &mut SeekableInput<S>) -> (Option<bool>, bool, bool) {
    let mut compound = match cfb::CompoundFile::open(&mut *source) {
        Ok(compound) => compound,
        Err(_) => return (None, false, false),
    };
    let has_macros =
        compound.is_stream("/_VBA_PROJECT_CUR/VBA/dir") || compound.is_stream("/VBA/dir");
    let stream = ["Workbook", "Book"]
        .iter()
        .find_map(|name| compound.open_stream(name).ok());
    let (write_protection, worksheet_protection) = match stream {
        Some(stream) => {
            let mut bytes = Vec::new();
            let _ = stream.take(PROTECTION_SCAN_MAX).read_to_end(&mut bytes);
            scan_biff_protection(&bytes)
        }
        None => (false, false),
    };
    (Some(has_macros), write_protection, worksheet_protection)
}

/// 扫 BIFF 记录：`WriteProtect`（0x0086）表示写保护，`Protect`（0x0012）的首字节非零表示工作表保护。
fn scan_biff_protection(bytes: &[u8]) -> (bool, bool) {
    let mut write_protection = false;
    let mut worksheet_protection = false;
    let mut offset = 0usize;
    while offset.saturating_add(4) <= bytes.len() {
        let record_type = u16::from_le_bytes([bytes[offset], bytes[offset + 1]]);
        let len = usize::from(u16::from_le_bytes([bytes[offset + 2], bytes[offset + 3]]));
        let body = offset + 4;
        let Some(end) = body.checked_add(len).filter(|end| *end <= bytes.len()) else {
            break;
        };
        match record_type {
            // WriteProtect：无载荷
            0x0086 => write_protection = true,
            // Protect：BOOL8
            0x0012 if len >= 1 && bytes[body] != 0 => worksheet_protection = true,
            _ => {}
        }
        offset = end;
    }
    (write_protection, worksheet_protection)
}

#[cfg(test)]
mod tests {
    use super::*;

    // REQ: PRS-004
    #[test]
    fn prs_004_biff_protection_records_are_recognized() {
        // WriteProtect（0x0086，无载荷）+ Protect（0x0012，BOOL8 = 1）
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&0x0086_u16.to_le_bytes());
        bytes.extend_from_slice(&0_u16.to_le_bytes());
        bytes.extend_from_slice(&0x0012_u16.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.push(1);
        assert_eq!(scan_biff_protection(&bytes), (true, true));
        // Protect = 0 不算保护
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&0x0012_u16.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.push(0);
        assert_eq!(scan_biff_protection(&bytes), (false, false));
        // 截断的记录不 panic、不越界
        let bytes = [0x86, 0x00, 0xFF, 0xFF, 0x00];
        assert_eq!(scan_biff_protection(&bytes), (false, false));
        assert_eq!(scan_biff_protection(&[]), (false, false));
    }
}
