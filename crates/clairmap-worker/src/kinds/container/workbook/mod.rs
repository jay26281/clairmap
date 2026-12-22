//! `clairmap.workbook`：xlsx、xlsm、xlsb、xls、et、ods（ADR-0036 D66 第 1 点、D67）。
//!
//! 处理一个工作簿任务：文档属性、是否含宏、定义的名称先作为 `metadata` / `key_value` 块发出；每个工作表一个 `table` 块，
//! 非空单元格是 `table_cell` 子块，定位带 `sheet`、`cell`（A1）与 `row` / `column`（从 0 起）；隐藏与深度隐藏的工作表、
//! 隐藏行、隐藏列带 `hidden`（PRS-004）；批注是 `comment` 块（作者进属性）。嵌入对象与图片作为子文件发出
//! （`embedded_object` / `embedded_image` 关系），每个条目另有一个 `member` 块（ADR-0036 D61 第 5 点）。超链接、
//! 外部工作簿链接、数据连接里的地址与公式里的外部工作簿引用进 `external_refs`：只记录，绝不访问（PRS-005）。
//!
//! # 格式与实现
//!
//! xlsx / xlsm / xlsb / ods 是 ZIP 容器，xls / et 是 OLE 复合文档：
//!
//! - [`ooxml`]：先用 `zip` 读部件（工作表 XML 的隐藏行列与保护标志、批注、嵌入对象与图片、外部链接、数据连接），
//!   再交给 `calamine` 的 `Xlsx` / `Xlsb` 读单元格（逐单元格流式读取，不整张进内存）、文档属性、定义名称与 VBA 模块；
//! - [`ods`]：先用 `quick-xml` 读 `content.xml` 的隐藏行列、批注、超链接与嵌入对象，再交给 `calamine` 的 `Ods`；
//! - [`ole`]：`calamine` 的 `Xls` 读单元格与属性；`cfb` 只看流名（宏存储、写保护/工作表保护的 BIFF 记录扫描）。
//!
//! 大表不整张读进内存：xlsx / xlsb 用 `worksheet_cells_reader` 边读边发；xls / ods 只能整张读（`calamine` 在构造时就
//! 把整份文档读进内存），发出前按工作表大小估算，超过 [`MAX_SHEET_CELLS`] 或 [`MAX_SHEET_BYTES`] 就跳过该表并标 `truncated`。
//!
//! # 限额与安全
//!
//! - 块数、单块文本、帧输出由 [`BlockEmitter`] 截断并报告；本模块另把没处理的部分计入略去量；
//! - ZIP 部件解压受炸弹判定约束（[`read_part`]：单部件解出超过 64 MiB 且超过压缩后 1,000 倍即停；进内存的部件另有
//!   [`PART_MEMORY_MAX`] 上限），触发的部件跳过并标 `partial_failure`；
//! - 子文件数与字节由 [`ChildSink`] 按 `max_children` / `max_child_bytes` 截断并报告；本模块因炸弹判定跳过的条目
//!   计入 `Outcome.stats.omitted_children` / `omitted_bytes`；
//! - 成员名、工作表名、批注作者、定义的名称、连接串都是不可信文本：只进 IR 的字符串字段，从不当作文件系统路径；
//!   NUL 去掉，非正文字符串截到 `max_string`（PRS-005 只记录，不访问任何外部资源）；
//! - 不 panic、不无界分配或递归；畸形输入以 `failed` 或 `partial_failure` 结束。

#![allow(
    dead_code,
    reason = "冻结接口里的 Outcome / ParserContext 字段与共享的发射辅助函数由各格式分支共用"
)]

mod ods;
mod ole;
mod ooxml;

use std::collections::HashSet;
use std::io::{Read, Seek};

use calamine::{Data, DataRef};
use clairmap_contracts::ir::{
    BlockKind, ExternalRefKind, HiddenReason, Locator, MemberEntry, QualityFlag, TextOrigin,
};
use clairmap_contracts::worker::{DoneStats, DoneStatus, Task, WireExternalRef};
use zip::ZipArchive;

use super::emit::{ChildOutcome, ChildSink, ChildSpec};
use super::input::{BlockSource, SeekableInput};
use super::{Outcome, ParserContext};
use crate::frame::{ConnError, IrSink};
use crate::kinds::text::blocks::{BlockEmitter, BlockNo, BlockSpec};

/// 工作簿格式（细分之后）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WorkbookFormat {
    /// OOXML 工作簿（xlsx、xlsm、xlsb）：ZIP 容器，`xl/workbook.xml`（xlsb 是 `xl/workbook.bin`）。
    Ooxml,
    /// ODF 电子表格（ods）：ZIP 容器，`mimetype` 为 `application/vnd.oasis.opendocument.spreadsheet`。
    Odf,
    /// 旧版 Excel / WPS 表格（xls、xlt、et）：OLE 复合文档，`Workbook` 或 `Book` 流。
    Ole,
}

/// ZIP 部件的炸弹判定阈值（ADR-0036 D62 第 2 点）：解出的字节超过 64 MiB **且**超过压缩后字节的 1,000 倍。
pub(super) const BOMB_BYTES: u64 = 64 * 1024 * 1024;
/// 炸弹判定的压缩比。
pub(super) const BOMB_RATIO: u64 = 1_000;
/// 一个 XML / 属性部件读进内存的上限（字节）：超过就跳过该部件并标 `truncated`。真正的元数据部件远小于它，
/// 上限防止一份畸形工作簿用许多大部件把内存撑满。
pub(super) const PART_MEMORY_MAX: u64 = 32 * 1024 * 1024;
/// 整张读的工作表（xls、ods）发出的单元格数上限：超过就跳过该表并标 `truncated`。
pub(super) const MAX_SHEET_CELLS: u64 = 4_000_000;
/// 整张读的工作表（xls、ods）的文本估算上限（字节）：超过就跳过该表并标 `truncated`。
pub(super) const MAX_SHEET_BYTES: u64 = 64 * 1024 * 1024;
/// xls 整份读进内存前的输入大小估算上限（字节）：超过就不打开（标 `truncated`）。
pub(super) const WHOLE_READ_INPUT_MAX: u64 = 256 * 1024 * 1024;
/// ods 的 `content.xml` 声明的解压后大小上限（字节）：超过就不交给 `calamine`（标 `truncated`）。
pub(super) const WHOLE_READ_EXPANDED_MAX: u64 = 256 * 1024 * 1024;
/// 隐藏行集合的条目上限：超过就不再记录（标 `truncated`）。
pub(super) const MAX_HIDDEN_ROWS: usize = 1_000_000;
/// 批注条数上限：超过就略过并标 `truncated`。
pub(super) const MAX_COMMENTS: usize = 100_000;
/// VBA 模块数上限。
pub(super) const MAX_MODULES: usize = 4_096;
/// 一个工作表里扫描外部引用的公式条数上限。
pub(super) const MAX_FORMULAS: usize = 1_000_000;
/// 一条公式里收集的外部引用数上限（防止一条超长公式耗尽内存）。
const MAX_TARGETS_PER_FORMULA: usize = 4_096;

/// 解析一个工作簿；`format` 由调用方按细分结果给出。见模块文档。
pub(crate) fn parse<S, Sink, Children>(
    source: &mut SeekableInput<S>,
    format: WorkbookFormat,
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
    let backend = match format {
        WorkbookFormat::Ooxml => ooxml::parse(&mut out, source)?,
        WorkbookFormat::Odf => ods::parse(&mut out, source)?,
        WorkbookFormat::Ole => ole::parse(&mut out, source)?,
    };
    let (emitter_quality, stats) = out.finish()?;
    let quality = merge_quality(backend.quality, emitter_quality);
    Ok(Outcome {
        status: backend.status,
        redirect_to: None,
        quality,
        stats,
        password_index: None,
    })
}

/// 一个格式分支的结果：结束方式与它自己的质量标记（`partial_failure` 等；`truncated` 由发射器汇总）。
pub(super) struct Backend {
    pub(super) status: DoneStatus,
    pub(super) quality: Vec<QualityFlag>,
}

impl Backend {
    /// 正常结束。
    pub(super) fn ok() -> Self {
        Self {
            status: DoneStatus::Ok,
            quality: Vec::new(),
        }
    }

    /// 无法继续的解析错误（整个工作簿读不出来）。
    pub(super) fn failed() -> Self {
        Self {
            status: DoneStatus::Failed,
            quality: Vec::new(),
        }
    }

    /// 正常结束，带一个质量标记。
    pub(super) fn ok_with(mut self, flag: QualityFlag) -> Self {
        push_flag(&mut self.quality, flag);
        self
    }

    /// 解析出错，但已发出的内容有效。
    pub(super) fn failed_with(mut self, flag: QualityFlag) -> Self {
        self.status = DoneStatus::Failed;
        push_flag(&mut self.quality, flag);
        self
    }
}

fn push_flag(quality: &mut Vec<QualityFlag>, flag: QualityFlag) {
    if !quality.contains(&flag) {
        quality.push(flag);
    }
}

/// 合并解析器与发射器的质量标记：去重，顺序固定为 `partial_failure`、`truncated`（与 `text` 种类的合并规则一致）。
fn merge_quality(mut parser: Vec<QualityFlag>, emitter: Vec<QualityFlag>) -> Vec<QualityFlag> {
    let mut merged = Vec::new();
    for flag in [QualityFlag::PartialFailure, QualityFlag::Truncated] {
        if parser.contains(&flag) || emitter.contains(&flag) {
            merged.push(flag);
        }
    }
    for flag in parser.drain(..).chain(emitter) {
        push_flag(&mut merged, flag);
    }
    merged
}

/// 各格式分支共用的发射器：包住 [`BlockEmitter`]，记住外部引用、略去量与发出块数。
pub(super) struct Emitter<'a, 'e, Sink: IrSink, Children: ChildSink> {
    blocks: &'a mut BlockEmitter<'e, Sink>,
    sink: &'a mut Sink,
    children: &'a mut Children,
    external: Vec<WireExternalRef>,
    external_seen: HashSet<String>,
    max_external: usize,
    max_string: usize,
    /// 解析器自己判定的 `partial_failure`（畸形的一部分）。
    pub(super) partial: bool,
    /// 解析器自己判定的 `truncated`（因限额跳过部件、公式引用超限等）。
    truncated: bool,
    /// 已发出的块数（成功的 `emit`）。
    pub(super) emitted: u32,
    /// 因炸弹判定或限额没有发出的子文件数与字节数（预算内的略去由 [`ChildSink`] 自己计数）。
    skipped_children: u32,
    skipped_bytes: u64,
}

impl<'a, 'e, Sink: IrSink, Children: ChildSink> Emitter<'a, 'e, Sink, Children> {
    pub(super) fn new(
        blocks: &'a mut BlockEmitter<'e, Sink>,
        sink: &'a mut Sink,
        children: &'a mut Children,
        task: &Task,
    ) -> Self {
        Self {
            blocks,
            sink,
            children,
            external: Vec::new(),
            external_seen: HashSet::new(),
            max_external: usize::try_from(task.limits.max_external_refs).unwrap_or(usize::MAX),
            max_string: usize::try_from(task.limits.max_string).unwrap_or(usize::MAX),
            partial: false,
            truncated: false,
            emitted: 0,
            skipped_children: 0,
            skipped_bytes: 0,
        }
    }

    /// 发射器已停止（块数或输出到了上限）：调用方停止产出。
    pub(super) fn stopped(&self) -> bool {
        self.blocks.stopped()
    }

    /// 不可信的非正文字符串：去掉 NUL 并在字符边界上截到 `max_string`。
    pub(super) fn clean(&self, value: &str) -> String {
        let mut value = value.replace('\0', "");
        if value.len() > self.max_string {
            let mut end = self.max_string;
            while end > 0 && !value.is_char_boundary(end) {
                end -= 1;
            }
            value.truncate(end);
        }
        value
    }

    /// 记一个畸形输入的一部分。
    pub(super) fn note_partial(&mut self) {
        self.partial = true;
    }

    /// 记一段因限额或炸弹判定没有处理的输入（字节）。
    pub(super) fn note_skipped(&mut self, bytes: u64) {
        self.truncated = true;
        self.skipped_bytes = self.skipped_bytes.saturating_add(bytes);
    }

    /// 记一个因限额或炸弹判定没有发出的子文件。
    pub(super) fn note_skipped_child(&mut self, bytes: u64) {
        self.truncated = true;
        self.skipped_children = self.skipped_children.saturating_add(1);
        self.skipped_bytes = self.skipped_bytes.saturating_add(bytes);
    }

    /// 收一条外部引用（去重；超过 `max_external_refs` 的略去并标 `truncated`）。只记录，不访问（PRS-005）。
    pub(super) fn external_ref(&mut self, kind: ExternalRefKind, target: &str) {
        let target = self.clean(target);
        if target.is_empty() || self.external_seen.contains(&target) {
            return;
        }
        if self.external.len() >= self.max_external {
            self.truncated = true;
            return;
        }
        self.external_seen.insert(target.clone());
        self.external.push(WireExternalRef {
            kind,
            target,
            block: None,
        });
    }

    /// 发一块，返回块号（供子块作 `parent`）。到限额时返回 `None`。
    pub(super) fn emit_block(&mut self, spec: BlockSpec) -> Result<Option<BlockNo>, ConnError> {
        let block = self.blocks.emit(self.sink, spec)?;
        if block.is_some() {
            self.emitted = self.emitted.saturating_add(1);
        }
        Ok(block)
    }

    /// 文档属性 / 宏标记：一个 `metadata` 块，`name` 是属性名。
    pub(super) fn metadata(&mut self, name: &str, value: &str) -> Result<(), ConnError> {
        let mut spec = BlockSpec::new(
            BlockKind::Metadata {
                name: self.clean(name),
            },
            value.to_owned(),
            Locator::default(),
        );
        spec.origin = TextOrigin::Native;
        self.emit_block(spec).map(|_| ())
    }

    /// 工作表清单：每个工作表一个 `metadata` 块（`name = "sheet"`，`text` 是工作表名），隐藏 / 深度隐藏带 `hidden`
    /// （PRS-004：工作表元数据也说清哪一张是隐藏的）。
    pub(super) fn sheet_metadata(
        &mut self,
        sheet: &str,
        hidden: Option<HiddenReason>,
    ) -> Result<(), ConnError> {
        let mut spec = BlockSpec::new(
            BlockKind::Metadata {
                name: "sheet".to_owned(),
            },
            self.clean(sheet),
            Locator {
                sheet: Some(self.clean(sheet)),
                ..Locator::default()
            },
        );
        spec.hidden = hidden;
        self.emit_block(spec).map(|_| ())
    }

    /// 定义的名称、连接串：一个 `key_value` 块，`text` 是值。
    pub(super) fn key_value(&mut self, key: &str, value: &str) -> Result<(), ConnError> {
        let spec = BlockSpec::new(
            BlockKind::KeyValue {
                key: self.clean(key),
            },
            value.to_owned(),
            Locator::default(),
        );
        self.emit_block(spec).map(|_| ())
    }

    /// VBA 模块：一个 `code` 块（`language = vba`），首行是模块名。
    pub(super) fn code(&mut self, language: &str, text: String) -> Result<(), ConnError> {
        let spec = BlockSpec::new(
            BlockKind::Code {
                language: Some(self.clean(language)),
            },
            text,
            Locator::default(),
        );
        self.emit_block(spec).map(|_| ())
    }

    /// 容器的一个条目（嵌入对象、嵌入图片）：`member` 块，`locator.member` 与 `text` 都是条目名。
    pub(super) fn member(
        &mut self,
        name: &str,
        entry: MemberEntry,
        size: Option<u64>,
        packed_size: Option<u64>,
    ) -> Result<(), ConnError> {
        let name = self.clean(name);
        let spec = BlockSpec {
            kind: BlockKind::Member {
                entry,
                size,
                packed_size,
                modified: None,
                encrypted: None,
            },
            text: name.clone(),
            locator: Locator {
                member: Some(name),
                ..Locator::default()
            },
            parent: None,
            hidden: None,
            origin: TextOrigin::Native,
            confidence: None,
        };
        self.emit_block(spec).map(|_| ())
    }

    /// 一张工作表：`table` 块，`locator.sheet` 是工作表名；隐藏的工作表带 `hidden`。
    pub(super) fn table(
        &mut self,
        sheet: &str,
        hidden: Option<HiddenReason>,
        rows: u32,
        columns: u32,
    ) -> Result<Option<BlockNo>, ConnError> {
        let spec = BlockSpec {
            kind: BlockKind::Table { rows, columns },
            text: String::new(),
            locator: Locator {
                sheet: Some(self.clean(sheet)),
                ..Locator::default()
            },
            parent: None,
            hidden,
            origin: TextOrigin::Native,
            confidence: None,
        };
        self.emit_block(spec)
    }

    /// 一个单元格：`table_cell` 子块，定位带 `sheet`、`cell`（A1）与 `row` / `column`。
    pub(super) fn cell(
        &mut self,
        sheet: &str,
        parent: Option<BlockNo>,
        row: u32,
        column: u32,
        text: String,
        hidden: Option<HiddenReason>,
    ) -> Result<(), ConnError> {
        let spec = BlockSpec {
            kind: BlockKind::TableCell {
                row,
                column,
                row_span: 1,
                col_span: 1,
            },
            text,
            locator: Locator {
                sheet: Some(self.clean(sheet)),
                cell: Some(a1(row, column)),
                ..Locator::default()
            },
            parent,
            hidden,
            origin: TextOrigin::Native,
            confidence: None,
        };
        self.emit_block(spec).map(|_| ())
    }

    /// 一条批注：`comment` 块，作者进属性，定位带 `sheet` / `cell`。
    pub(super) fn comment(
        &mut self,
        sheet: &str,
        cell: &str,
        author: Option<&str>,
        text: String,
        hidden: Option<HiddenReason>,
    ) -> Result<(), ConnError> {
        let spec = BlockSpec {
            kind: BlockKind::Comment {
                author: author.map(|author| self.clean(author)),
            },
            text,
            locator: Locator {
                sheet: Some(self.clean(sheet)),
                cell: Some(self.clean(cell)),
                ..Locator::default()
            },
            parent: None,
            hidden,
            origin: TextOrigin::Native,
            confidence: None,
        };
        self.emit_block(spec).map(|_| ())
    }

    /// 发出一个子文件。预算、发送、哈希与引用列表由 [`ChildSink`] 负责；这里的读不满是会话错误。返回结局（发出时带内容的
    /// SHA-256，图片占位块的 `child_sha256` 用它）。
    pub(super) fn child(
        &mut self,
        spec: ChildSpec,
        data: &mut dyn Read,
    ) -> Result<ChildOutcome, ConnError> {
        self.children.emit(spec, data)
    }

    /// 一张嵌入图片的占位（ADR-0037 D78 第 2 点，切片 6）：`image` 块，定位带 `sheet` 与锚定的左上角单元格；
    /// `child_sha256` 指向作为子文件回传的图片内容（没有回传时省略）。图片的文字由子文档的 `image` 种类识别，
    /// 这里不带 `ocr` 状态。
    pub(super) fn image(
        &mut self,
        sheet: &str,
        cell: Option<&str>,
        sha256: Option<[u8; 32]>,
        hidden: Option<HiddenReason>,
    ) -> Result<(), ConnError> {
        let spec = BlockSpec {
            kind: BlockKind::Image {
                width: None,
                height: None,
                ocr: None,
                ocr_profile: None,
                child_sha256: sha256.map(|digest| crate::input::hex(&digest)),
                ocr_key: None,
                ocr_cached: false,
            },
            text: String::new(),
            locator: Locator {
                sheet: Some(self.clean(sheet)),
                cell: cell.map(|cell| self.clean(cell)),
                ..Locator::default()
            },
            parent: None,
            hidden,
            origin: TextOrigin::Native,
            confidence: None,
        };
        self.emit_block(spec).map(|_| ())
    }

    /// 收尾：发 `ir-refs`（外部引用），给出质量标记与要并入 `done.stats` 的计数。
    pub(super) fn finish(self) -> Result<(Vec<QualityFlag>, DoneStats), ConnError> {
        let Emitter {
            blocks,
            sink,
            external,
            truncated,
            skipped_children,
            skipped_bytes,
            emitted,
            partial,
            ..
        } = self;
        let external_refs = u32::try_from(external.len()).unwrap_or(u32::MAX);
        if !external.is_empty() {
            blocks.refs(sink, external)?;
        }
        let mut quality = blocks.quality();
        if partial {
            push_flag(&mut quality, QualityFlag::PartialFailure);
        }
        let truncated =
            truncated || skipped_children > 0 || skipped_bytes > 0 || blocks.omitted_bytes() > 0;
        if truncated {
            push_flag(&mut quality, QualityFlag::Truncated);
        }
        // 顺序固定：partial_failure 在前、truncated 在后
        quality.sort_by_key(|flag| match flag {
            QualityFlag::PartialFailure => 0,
            QualityFlag::Truncated => 2,
            _ => 1,
        });
        let stats = DoneStats {
            blocks: emitted,
            external_refs,
            omitted_children: skipped_children,
            omitted_bytes: blocks.omitted_bytes().saturating_add(skipped_bytes),
            truncated_texts: blocks.truncated_texts(),
            ..DoneStats::default()
        };
        Ok((quality, stats))
    }
}

/// 工作表级与行列级的隐藏原因：工作表隐藏优先，其次是隐藏行、隐藏列（`hidden` 字段只有一个取值）。
pub(super) fn cell_hidden(
    sheet: Option<HiddenReason>,
    row: bool,
    column: bool,
) -> Option<HiddenReason> {
    sheet.or(if row {
        Some(HiddenReason::Row)
    } else if column {
        Some(HiddenReason::Column)
    } else {
        None
    })
}

/// 列号转 A1 表示法的列字母（0 → A、25 → Z、26 → AA）。
fn column_letters(column: u32) -> String {
    let mut letters = Vec::new();
    let mut value = u64::from(column) + 1;
    while value > 0 {
        let remainder = ((value - 1) % 26) as u8;
        letters.push(char::from(b'A' + remainder));
        value = (value - 1) / 26;
    }
    letters.iter().rev().collect()
}

/// A1 表示法：`(0, 0)` → `A1`。
pub(super) fn a1(row: u32, column: u32) -> String {
    format!("{}{}", column_letters(column), u64::from(row) + 1)
}

/// 从公式文本里抽外部引用（PRS-005：只记录，绝不访问）。规则见模块文档与 `formula_targets` 的注释。
pub(super) fn formula_targets(formula: &str) -> Vec<&str> {
    let bytes = formula.as_bytes();
    let mut targets = Vec::new();
    let mut seen = HashSet::new();
    let mut index = 0usize;
    while index < bytes.len() && targets.len() < MAX_TARGETS_PER_FORMULA {
        // 1. 引号里的路径 / 工作簿名（Excel 的 'C:\…\[x.xlsx]Sheet'!A1）
        if bytes[index] == b'\'' {
            let Some(end) = formula[index + 1..].find('\'') else {
                break;
            };
            let inner = &formula[index + 1..index + 1 + end];
            if is_external_path(inner) {
                push_target(&mut targets, &mut seen, inner);
            }
            index += end + 2;
            continue;
        }
        // 2. 方括号里的外部工作簿引用（[1]、[Book.xlsx]）；ODF 的内部引用 [.Sheet1.A1] 排除
        if bytes[index] == b'[' {
            let Some(end) = formula[index + 1..].find(']') else {
                break;
            };
            let inner = &formula[index + 1..index + 1 + end];
            if is_external_bracket(inner) {
                push_target(&mut targets, &mut seen, &formula[index..=index + end + 1]);
            }
            index += end + 2;
            continue;
        }
        // 3. URL / file:// / UNC 路径
        if let Some((start, end)) = scan_address(formula, index) {
            push_target(&mut targets, &mut seen, &formula[start..end]);
            index = end;
            continue;
        }
        index += formula[index..].chars().next().map_or(1, char::len_utf8);
    }
    targets
}

fn push_target<'a>(targets: &mut Vec<&'a str>, seen: &mut HashSet<&'a str>, target: &'a str) {
    if !target.is_empty() && seen.insert(target) {
        targets.push(target);
    }
}

/// 引号里的片段是否像一个外部路径：含 `[` 与 `]`、带路径分隔符、或带 URL 方案。
fn is_external_path(inner: &str) -> bool {
    (inner.contains('[') && inner.contains(']'))
        || inner.contains('\\')
        || inner.contains("://")
        || inner.starts_with("//")
}

/// 方括号里的内容是否指向外部工作簿：纯数字（`[1]`）、带工作簿扩展名或路径分隔符；ODF 的 `[.Sheet]`、`[$Sheet]` 不是。
fn is_external_bracket(inner: &str) -> bool {
    if inner.is_empty() || inner.starts_with('.') || inner.starts_with('$') {
        return false;
    }
    if inner.bytes().all(|byte| byte.is_ascii_digit()) {
        return true;
    }
    let lower = inner.to_ascii_lowercase();
    lower.contains('\\')
        || lower.contains('/')
        || [
            ".xls", ".xlsx", ".xlsm", ".xlsb", ".xlt", ".xltx", ".xltm", ".xltb", ".ods", ".csv",
        ]
        .iter()
        .any(|extension| lower.contains(extension))
}

/// 从 `index` 起认出 URL 或 UNC 路径，返回它在文本里的区间。
pub(super) fn scan_address(text: &str, index: usize) -> Option<(usize, usize)> {
    let rest = &text[index..];
    let lower = rest.get(..16).unwrap_or(rest).to_ascii_lowercase();
    let scheme = ["http://", "https://", "ftp://", "file://", "mailto:"]
        .iter()
        .find(|scheme| lower.starts_with(**scheme));
    let unc = rest.starts_with("\\\\");
    if scheme.is_none() && !unc {
        return None;
    }
    let bytes = rest.as_bytes();
    let mut end = rest.len();
    for (offset, byte) in bytes.iter().enumerate() {
        if matches!(
            byte,
            b'\'' | b'"' | b'!' | b'#' | b']' | b')' | b',' | b';' | b' ' | b'\t' | b'\r' | b'\n'
        ) {
            end = offset;
            break;
        }
    }
    // 路径里的括号与逗号常见（'file:///C:/Program Files/x.xlsx' 一般带引号）；没有引号时在分隔符处停。
    (end > 0).then_some((index, index + end))
}

// ---------------------------------------------------------------------------
// ZIP 部件
// ---------------------------------------------------------------------------

/// ZIP 中央目录里一个条目的摘要（名称是不可信文本，可能被截短）。
pub(super) struct ZipEntry {
    pub(super) index: usize,
    pub(super) name: String,
    pub(super) size: u64,
    pub(super) packed: u64,
    pub(super) is_file: bool,
}

/// 一次列出的条目数上限：再多就只处理前这么多，调用方标 `truncated`。
pub(super) const MAX_ZIP_ENTRIES: usize = 200_000;

/// 列出中央目录的条目。名称按 UTF-8 有损解码并截到 4096 字节（只用于展示与部件匹配，从不当作路径）。
/// 返回 `(条目, 是否因条目数上限截断)`。
pub(super) fn list_zip_entries<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
) -> (Vec<ZipEntry>, bool) {
    let mut entries = Vec::new();
    let mut truncated = false;
    let len = archive.len();
    for index in 0..len {
        if entries.len() >= MAX_ZIP_ENTRIES {
            truncated = true;
            break;
        }
        let Ok(file) = archive.by_index_raw(index) else {
            continue;
        };
        let name = String::from_utf8_lossy(file.name_raw()).into_owned();
        let mut name = name.replace('\0', "");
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
    (entries, truncated)
}

/// 按名称找一个条目（ASCII 大小写不敏感；OOXML 的部件名在实践中有大小写不一致的写工具）。
pub(super) fn find_entry<'a>(entries: &'a [ZipEntry], name: &str) -> Option<&'a ZipEntry> {
    entries
        .iter()
        .find(|entry| entry.name.eq_ignore_ascii_case(name))
}

/// 读出部件的结果。
pub(super) enum Part {
    /// 完整读出的字节。
    Data(Vec<u8>),
    /// 因炸弹判定、内存上限或读错误没有读出；`bytes` 是声明的解压后字节数。
    /// `bomb` 为真表示命中了炸弹判定（标 `partial_failure`），否则只是截断。
    Skipped { bytes: u64, bomb: bool },
}

/// 一个条目是否命中炸弹特征：解出的字节超过 64 MiB **且**超过压缩后字节的 1,000 倍（ADR-0036 D62 第 2 点）。
pub(super) fn is_bomb(entry: &ZipEntry) -> bool {
    entry.size > BOMB_BYTES
        && entry.packed > 0
        && entry.size > entry.packed.saturating_mul(BOMB_RATIO)
}

/// 读一个部件进内存：先按声明的长度做炸弹判定与内存上限判断，再读且核对字节数。
/// 只用于 XML / 属性这类小部件；嵌入对象与图片走子文件发射器流式读出。
pub(super) fn read_part<R: Read + Seek>(archive: &mut ZipArchive<R>, entry: &ZipEntry) -> Part {
    let bomb = is_bomb(entry);
    if bomb || entry.size > PART_MEMORY_MAX {
        return Part::Skipped {
            bytes: entry.size,
            bomb,
        };
    }
    let Ok(file) = archive.by_index(entry.index) else {
        return Part::Skipped {
            bytes: entry.size,
            bomb: false,
        };
    };
    let mut data = Vec::new();
    let cap = entry.size.saturating_add(1);
    let mut reader = file.take(cap);
    match reader.read_to_end(&mut data) {
        Ok(_) if data.len() as u64 == entry.size => Part::Data(data),
        _ => Part::Skipped {
            bytes: entry.size,
            bomb: false,
        },
    }
}

// ---------------------------------------------------------------------------
// calamine 的单元格值
// ---------------------------------------------------------------------------

/// 单元格的文本（显示值）：数值、布尔、错误按 calamine 的类型转成文本；日期是 Excel 序列号（calamine 的 `Display`；
/// 本版没有启用 `chrono` 特性，不另行换算）；空单元格为 `None`。公式取缓存值（调用方只传值）。
pub(super) fn data_text(data: &Data) -> Option<String> {
    match data {
        Data::Empty => None,
        Data::Int(value) => Some(value.to_string()),
        Data::Float(value) => Some(value.to_string()),
        Data::String(value) => (!value.is_empty()).then(|| value.clone()),
        Data::Bool(value) => Some(value.to_string()),
        Data::DateTime(value) => Some(value.to_string()),
        Data::DateTimeIso(value) | Data::DurationIso(value) => {
            (!value.is_empty()).then(|| value.clone())
        }
        Data::Error(error) => Some(error.to_string()),
    }
}

/// [`data_text`] 的借用版本（xlsx / xlsb 的流式读取给出 [`DataRef`]）。
pub(super) fn data_ref_text(data: &DataRef<'_>) -> Option<String> {
    match data {
        DataRef::Empty => None,
        DataRef::Int(value) => Some(value.to_string()),
        DataRef::Float(value) => Some(value.to_string()),
        DataRef::String(value) => (!value.is_empty()).then(|| value.clone()),
        DataRef::SharedString(value) => (!value.is_empty()).then(|| (*value).to_owned()),
        DataRef::Bool(value) => Some(value.to_string()),
        DataRef::DateTime(value) => Some(value.to_string()),
        DataRef::DateTimeIso(value) | DataRef::DurationIso(value) => {
            (!value.is_empty()).then(|| value.clone())
        }
        DataRef::Error(error) => Some(error.to_string()),
    }
}

/// 一个整张读进内存的工作表（xls、ods）：`table` 块的行列数取矩形的宽高，非空单元格按绝对坐标发出。
/// 超过 [`MAX_SHEET_CELLS`] 或估算文本超过 [`MAX_SHEET_BYTES`] 时跳过该表并标 `truncated`。
pub(super) fn emit_dense_sheet<Sink: IrSink, Children: ChildSink>(
    out: &mut Emitter<'_, '_, Sink, Children>,
    sheet: &str,
    hidden: Option<HiddenReason>,
    range: &calamine::Range<Data>,
    hidden_rows: Option<&HashSet<u32>>,
    hidden_cols: &[(u32, u32)],
) -> Result<(), ConnError> {
    let cells = u64::try_from(range.height().saturating_mul(range.width())).unwrap_or(u64::MAX);
    if cells > MAX_SHEET_CELLS || cells.saturating_mul(32) > MAX_SHEET_BYTES {
        out.note_skipped(cells.saturating_mul(32));
        return Ok(());
    }
    let rows = u32::try_from(range.height()).unwrap_or(u32::MAX);
    let columns = u32::try_from(range.width()).unwrap_or(u32::MAX);
    let Some(parent) = out.table(sheet, hidden, rows, columns)? else {
        return Ok(());
    };
    let (row0, column0) = range.start().unwrap_or((0, 0));
    for (row, column, data) in range.cells() {
        if out.stopped() {
            out.note_skipped(cells.saturating_mul(32));
            return Ok(());
        }
        let row = row0.saturating_add(u32::try_from(row).unwrap_or(u32::MAX));
        let column = column0.saturating_add(u32::try_from(column).unwrap_or(u32::MAX));
        let Some(text) = data_text(data) else {
            continue;
        };
        let hidden = cell_hidden(
            hidden,
            hidden_rows.is_some_and(|rows| rows.contains(&row)),
            hidden_columns_contain(hidden_cols, column),
        );
        out.cell(sheet, Some(parent), row, column, text, hidden)?;
    }
    Ok(())
}

/// 列是否落在某个隐藏区间里（区间已排序、互不重叠，数量很少）。
pub(super) fn hidden_columns_contain(intervals: &[(u32, u32)], column: u32) -> bool {
    intervals
        .iter()
        .any(|(start, end)| *start <= column && column <= *end)
}

/// 按 ASCII 大小写不敏感地比较前缀（OOXML / ODF 的部件名在实践中有大小写不一致的写工具）。
pub(super) fn starts_with_ignore_case(value: &str, prefix: &str) -> bool {
    value
        .get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

/// 按 ASCII 大小写不敏感地比较后缀。
pub(super) fn ends_with_ignore_case(value: &str, suffix: &str) -> bool {
    value
        .len()
        .checked_sub(suffix.len())
        .and_then(|start| value.get(start..))
        .is_some_and(|tail| tail.eq_ignore_ascii_case(suffix))
}

/// 取一个 XML 属性（按本地名匹配，忽略命名空间前缀），实体已反转义。取不到或不是合法 UTF-8 时为 `None`。
pub(super) fn xml_attr(element: &quick_xml::events::BytesStart<'_>, name: &[u8]) -> Option<String> {
    for item in element.attributes().with_checks(false) {
        let Ok(item) = item else {
            continue;
        };
        if item.key.local_name().as_ref() == name {
            return item
                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .ok()
                .map(|value| value.into_owned());
        }
    }
    None
}

/// 属性是否为真（`1` / `true`，ASCII 大小写不敏感）。
pub(super) fn xml_attr_is_true(element: &quick_xml::events::BytesStart<'_>, name: &[u8]) -> bool {
    xml_attr(element, name).is_some_and(|value| value == "1" || value.eq_ignore_ascii_case("true"))
}

/// 自定义文档属性的条数上限。
pub(super) const MAX_CUSTOM_PROPERTIES: usize = 1_024;

/// 文档属性（作者、单位、最后修改人、创建与修改时间、标题、主题、关键词等）：每个非空项一个 `metadata` 块。
pub(super) fn emit_properties<Sink: IrSink, Children: ChildSink>(
    out: &mut Emitter<'_, '_, Sink, Children>,
    props: &calamine::WorkbookProperties,
) -> Result<(), ConnError> {
    let standard: [(&str, &Option<String>); 15] = [
        ("author", &props.creator),
        ("last_modified_by", &props.last_modified_by),
        ("created", &props.created),
        ("modified", &props.modified),
        ("title", &props.title),
        ("subject", &props.subject),
        ("keywords", &props.keywords),
        ("company", &props.company),
        ("manager", &props.manager),
        ("category", &props.category),
        ("description", &props.description),
        ("application", &props.application),
        ("app_version", &props.app_version),
        ("content_status", &props.content_status),
        ("revision", &props.revision),
    ];
    for (name, value) in standard {
        if let Some(value) = value
            && !value.is_empty()
        {
            out.metadata(name, value)?;
        }
    }
    // 同一位置的元数据块按发块顺序派生 ID，先排序再截取以稳定块号和入选的属性。
    let mut custom: Vec<_> = props.custom_properties.iter().collect();
    custom.sort_unstable_by_key(|(key, _)| *key);
    for (key, value) in custom.into_iter().take(MAX_CUSTOM_PROPERTIES) {
        if !value.is_empty() {
            out.metadata(&format!("custom.{key}"), value)?;
        }
    }
    Ok(())
}

/// 外部引用的类型：UNC 路径单独一类，其余公式 / 连接里的地址按“其他”记录（PRS-005 只要求记录目标）。
pub(super) fn target_kind(target: &str) -> ExternalRefKind {
    if target.starts_with("\\\\") {
        ExternalRefKind::UncPath
    } else {
        ExternalRefKind::Other
    }
}

/// VBA 模块：每个模块一个 `code` 块（`language = vba`），首行写模块名。模块名与代码是不可信文本，只进 IR。
pub(super) fn emit_vba<Sink: IrSink, Children: ChildSink>(
    out: &mut Emitter<'_, '_, Sink, Children>,
    project: &calamine::vba::VbaProject,
) -> Result<(), ConnError> {
    let names = project.get_module_names();
    let total = names.len();
    for name in names.iter().take(MAX_MODULES) {
        match project.get_module(name) {
            Ok(code) => out.code("vba", format!("' Module: {name}\n{code}"))?,
            Err(_) => out.note_partial(),
        }
    }
    if total > MAX_MODULES {
        out.note_skipped(0);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
