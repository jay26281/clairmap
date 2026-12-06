//! `clairmap.doc`：doc、dot、wps（OLE 的 `WordDocument` 流，ADR-0038 D81 第 5 点、D82 第 4 点、D83 第 2 点、D88 第 3 点）。
//!
//! # 读取
//!
//! 1. FIB（`WordDocument` 流开头）：`wIdent`、`nFib`、标志（`fEncrypted`、`fObfuscated`、`fWhichTblStm`、`fComplex`）、
//!    各子文档的字符数（`ccpText`、`ccpFtn`、`ccpHdd`、`ccpMcr`、`ccpAtn`、`ccpEdn`、`ccpTxbx`、`ccpHdrTxbx`）与表流里
//!    各结构的位置。按 `fWhichTblStm` 取 `0Table` / `1Table`。
//! 2. 分段表（表流里 CLX 的 `Pcdt` → `PlcPcd`）：每段是一段字符位置（CP）与它在 `WordDocument` 流里的位置（FC）；
//!    压缩段是 8 位字符（按规范的 CP1252 特例表），其余是 UTF-16LE（WPS 的中文文档都是这一种）。段数至多 100,000，
//!    文本至多 256 MiB（D88 第 3 点），超出的不读，标 `truncated`。
//! 3. Word 6 / 95（`nFib` 小于 0xC1）的非复杂文档：`fcMin`–`fcMac` 一段按语言 ID 的代码页解码；复杂的走字符串兜底。
//!
//! # 映射
//!
//! 1. 子文档按 CP 的顺序切开：正文、脚注、页眉页脚、（宏）、批注、尾注、文本框、页眉文本框。`locator.member` 是
//!    `WordDocument/<子文档>`（正文为 `WordDocument/main`）。
//! 2. 段落标记 0x0D 分段；单元格标记 0x07 结束一个格，段落属性（表流的 `PlcBtePapx` → `WordDocument` 里的 PAPX FKP 页）
//!    里带 `sprmPFTtp` 的 0x07 是行尾，凑成 `table` / `table_cell`（行列从 0 起）；读不到段落属性时按“格标记之后紧跟的
//!    空格标记是行尾”推断。段落样式（STSH 的内置样式号 1–9、Title）与 `sprmPOutLvl` 给出 `heading`，`sprmPIlfo` 给出
//!    `list_item`。
//! 3. 域：保留域结果，丢掉 0x13 与 0x14 之间的域代码；`HYPERLINK`、`INCLUDEPICTURE`、`INCLUDETEXT` 的目标与 UNC 路径记为
//!    外部引用（只记录，PRS-005）。其余控制字符：0x0B、0x0E 换行，0x0C（分页 / 分节）分段，0x1E 记为连字符，0x01、0x08、
//!    0x1F 等丢掉。本版不给 `locator.page`。
//! 4. 批注为 `comment`，作者取 `PlcfandRef` 的 ATRD 与 `GrpXstAtnOwners`；放在各子文档之后。
//! 5. 修订（D83 第 2 点，取舍 S5）：本版不单列。删除修订的文字仍在分段表里，作为普通正文抽出，不标“修订 / 隐藏”。
//!    隐藏文字（CHPX 的 `sprmCFVanish`）同样不区分。
//! 6. 附加模板（`SttbfAssoc` 的第 1 项）记 `remote_template`（UNC 记 `unc_path`）。
//! 7. 属性、宏（`Macros` 存储）、嵌入图片（`Data` 流与正文流里的 OfficeArt BLIP）与对象（`ObjectPool` 的子存储）见
//!    [`super::legacy`]；图片的占位块与各子文件的 `member` 块放在文档末尾。
//! 8. 加密（`fEncrypted`，XOR 混淆或 RC4）：只识别，标 `encrypted`，记 `office.encryption.*` 元数据，不解密。
//! 9. 结构读不出（FIB 不对、表流或分段表坏了）或声称有正文却一个字也没取到：对 `WordDocument` 流做字符串兜底，标
//!    `unparsed_format` 与 `partial_failure`。

use std::collections::HashMap;
use std::io::{Read, Seek};

use cfb::CompoundFile;
use clairmap_contracts::ir::{BlockKind, ExternalRefKind, Locator, QualityFlag};
use clairmap_contracts::worker::DoneStatus;

use super::emit::ChildSink;
use super::input::{BlockSource, SeekableInput};
use super::legacy::{self, EmbeddedSet, u16_at, u32_at};
use super::office::{self, Emitter, Nodes};
use super::{Outcome, ParserContext};
use crate::frame::{ConnError, IrSink};
use crate::kinds::text::blocks::{BlockEmitter, BlockSpec};

/// 分段表的段数上限（D88 第 3 点）。
const MAX_PIECES: usize = 100_000;
/// 文本上限：UTF-16 码元数（256 MiB，D88 第 3 点）。
const MAX_TEXT_UNITS: u32 = 128 << 20;
/// 一次处理的 CP 数：处理完一段就把攒好的块发出，内存与文档大小无关。
const CHUNK_UNITS: u32 = 1 << 16;
/// 域的嵌套上限。
const MAX_FIELD_DEPTH: usize = 64;
/// 一段域代码至多保留的字符数。
const MAX_INSTRUCTION: usize = 4096;
/// 批注条数上限。
const MAX_COMMENTS: usize = 100_000;
/// 缓存的 PAPX FKP 页数上限（超出清空重来）。
const MAX_CACHED_PAGES: usize = 4096;
/// 一个段落至多攒的字节数（更长的截断，标 `truncated`）。
const MAX_PARAGRAPH: usize = 16 << 20;
/// 表格的列数上限。
const MAX_COLUMNS: usize = 10_000;
/// 声称的正文字符数超过它而一个字也没取到时，才退回字符串兜底（只有图片、空段落的文档不算读不出）。
const FALLBACK_MIN_CCP: u32 = 16;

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
    let Some(wd) = legacy::read_stream(file, "WordDocument", legacy::STREAM_MAX, out) else {
        out.note_partial();
        return Ok(());
    };
    let fib = Fib::parse(&wd);
    let table = fib.as_ref().and_then(|fib| {
        let name = if fib.flags & 0x0200 != 0 {
            "1Table"
        } else {
            "0Table"
        };
        legacy::read_stream(file, name, legacy::SIDE_STREAM_MAX, out)
    });

    // 加密：只识别（D82 第 4 点）
    if let Some(fib) = &fib
        && fib.flags & 0x0100 != 0
    {
        let version = if fib.flags & 0x8000 != 0 {
            "xor"
        } else {
            match table
                .as_deref()
                .and_then(|table| Some((u16_at(table, 0)?, u16_at(table, 2)?)))
            {
                Some((1, 1)) => "rc4",
                Some((2..=4, 2)) => "rc4_cryptoapi",
                _ => "unknown",
            }
        };
        out.metadata("office.encryption.detected", "true")?;
        out.metadata("office.encryption.version", version)?;
        extra.push(QualityFlag::Encrypted);
        emit_macros(file, out)?;
        return Ok(());
    }

    emit_macros(file, out)?;

    let read = match (&fib, &table) {
        (Some(fib), Some(table)) if fib.nfib >= 0xC1 => read_word97(&wd, fib, table, out)?,
        (Some(fib), _) if fib.nfib < 0xC1 => read_word95(&wd, fib, out)?,
        _ => Extracted::Failed,
    };
    let claimed = fib.as_ref().is_none_or(|fib| fib.ccp[0] > FALLBACK_MIN_CCP);
    if matches!(read, Extracted::Failed) || (matches!(read, Extracted::Empty) && claimed) {
        out.note_partial();
        extra.push(QualityFlag::UnparsedFormat);
        legacy::emit_strings(&wd, "WordDocument", out)?;
    }

    // 嵌入图片：`Data` 流里的 PICF 与正文流里浮动图片的延迟块都是 OfficeArt BLIP
    let mut embedded = EmbeddedSet::default();
    if let Some(data) = legacy::read_stream(file, "Data", legacy::SIDE_STREAM_MAX, out) {
        legacy::scan_blips(&data, "Data", &mut embedded, out)?;
    }
    legacy::scan_blips(&wd, "WordDocument", &mut embedded, out)?;
    // 嵌入对象：`ObjectPool` 下的每个子存储
    let pool: Vec<String> = file
        .read_storage("/ObjectPool")
        .map(|entries| {
            entries
                .filter(|entry| entry.is_storage())
                .map(|entry| entry.name().to_owned())
                .collect()
        })
        .unwrap_or_default();
    for name in pool {
        if out.stopped() {
            break;
        }
        let label = format!("ObjectPool/{}", name.replace(['/', '\\'], "_"));
        legacy::emit_ole_storage(
            file,
            &format!("/ObjectPool/{name}"),
            &label,
            None,
            &mut embedded,
            out,
        )?;
    }
    embedded.emit_blocks(out)
}

/// 宏：`Macros`（Word）或 `_VBA_PROJECT_CUR`（个别写出器）存储；`has_macros` 一个 `metadata`，VBA 模块各一个 `code`。
fn emit_macros<F, Sink, Children>(
    file: &mut CompoundFile<F>,
    out: &mut Emitter<'_, '_, Sink, Children>,
) -> Result<(), ConnError>
where
    F: Read + Seek,
    Sink: IrSink,
    Children: ChildSink,
{
    let storage = ["/Macros", "/_VBA_PROJECT_CUR"]
        .into_iter()
        .find(|path| file.is_storage(path));
    out.metadata(
        "has_macros",
        if storage.is_some() { "true" } else { "false" },
    )?;
    if let Some(storage) = storage {
        legacy::emit_vba_storage(file, storage, out)?;
    }
    Ok(())
}

/// 结构读取的结果。
enum Extracted {
    /// 读出了文字。
    Text,
    /// 结构是好的，但一个字也没有。
    Empty,
    /// 结构读不出。
    Failed,
}

// ---------------------------------------------------------------------------
// FIB
// ---------------------------------------------------------------------------

struct Fib {
    nfib: u16,
    flags: u16,
    lid: u16,
    /// ccpText、ccpFtn、ccpHdd、ccpMcr、ccpAtn、ccpEdn、ccpTxbx、ccpHdrTxbx。
    ccp: [u32; 8],
    /// FibRgFcLcb 的 `(fc, lcb)` 对（Word 97 起）。
    fclcb: Vec<(u32, u32)>,
    /// Word 6 / 95：`fcMin`、`fcMac`。
    text_fc: (u32, u32),
}

impl Fib {
    fn parse(wd: &[u8]) -> Option<Self> {
        if u16_at(wd, 0)? != 0xA5EC {
            return None;
        }
        let nfib = u16_at(wd, 2)?;
        let lid = u16_at(wd, 6)?;
        let flags = u16_at(wd, 10)?;
        let mut ccp = [0_u32; 8];
        if nfib < 0xC1 {
            // Word 6 / 95：固定偏移
            for (index, slot) in ccp.iter_mut().enumerate() {
                *slot = u32_at(wd, 0x34 + 4 * index)?;
            }
            return Some(Self {
                nfib,
                flags,
                lid,
                ccp,
                fclcb: Vec::new(),
                text_fc: (u32_at(wd, 0x18)?, u32_at(wd, 0x1C)?),
            });
        }
        let csw = usize::from(u16_at(wd, 32)?);
        let lw_at = 34 + 2 * csw;
        let cslw = usize::from(u16_at(wd, lw_at)?);
        if cslw < 11 {
            return None;
        }
        for (index, slot) in ccp.iter_mut().enumerate() {
            *slot = u32_at(wd, lw_at + 2 + 4 * (3 + index))?;
        }
        let fc_at = lw_at + 2 + 4 * cslw;
        let count = usize::from(u16_at(wd, fc_at)?);
        let mut fclcb = Vec::with_capacity(count);
        for index in 0..count {
            let at = fc_at + 2 + 8 * index;
            match (u32_at(wd, at), u32_at(wd, at + 4)) {
                (Some(fc), Some(lcb)) => fclcb.push((fc, lcb)),
                _ => break,
            }
        }
        Some(Self {
            nfib,
            flags,
            lid,
            ccp,
            fclcb,
            text_fc: (0, 0),
        })
    }

    /// 表流里第 `index` 项结构的字节（越界或为空时返回 `None`）。
    fn structure<'t>(&self, table: &'t [u8], index: usize) -> Option<&'t [u8]> {
        let (fc, lcb) = *self.fclcb.get(index)?;
        if lcb == 0 {
            return None;
        }
        table.get(fc as usize..(fc as usize).checked_add(lcb as usize)?)
    }
}

/// FibRgFcLcb97 里用到的下标。
const FC_STSHF: usize = 1;
const FC_PLCFAND_REF: usize = 4;
const FC_PLCFAND_TXT: usize = 5;
const FC_PLCF_BTE_PAPX: usize = 13;
const FC_STTBF_ASSOC: usize = 32;
const FC_CLX: usize = 33;
const FC_GRP_XST_ATN_OWNERS: usize = 36;

/// 子文档的名字（`locator.member` 的后半），顺序同 FIB 里的字符数。
const STORIES: [&str; 8] = [
    "main",
    "footnotes",
    "headers",
    "macros",
    "comments",
    "endnotes",
    "textboxes",
    "header_textboxes",
];

// ---------------------------------------------------------------------------
// 文本来源
// ---------------------------------------------------------------------------

/// 分段表的一段：CP 区间与在 `WordDocument` 流里的字节偏移。
struct Piece {
    cp: u32,
    end: u32,
    offset: u32,
    compressed: bool,
}

/// 按 CP 取字的来源：Word 97 起的分段表，或 Word 6 / 95 的整段文本。
enum Text<'a> {
    Pieces { wd: &'a [u8], pieces: Vec<Piece> },
    Plain(Vec<char>),
}

impl Text<'_> {
    fn total(&self) -> u32 {
        match self {
            Text::Pieces { pieces, .. } => pieces.last().map_or(0, |piece| piece.end),
            Text::Plain(chars) => u32::try_from(chars.len()).unwrap_or(u32::MAX),
        }
    }

    /// `[start, end)` 里的每个字与它在流里的偏移（段落属性按它查）。返回是否有越界的段。
    fn each(&self, start: u32, end: u32, f: &mut dyn FnMut(char, Option<u32>)) -> bool {
        match self {
            Text::Plain(chars) => {
                let from = (start as usize).min(chars.len());
                let to = (end as usize).min(chars.len());
                for ch in &chars[from..to] {
                    f(*ch, None);
                }
                false
            }
            Text::Pieces { wd, pieces } => {
                let mut broken = false;
                let first = pieces.partition_point(|piece| piece.end <= start);
                for piece in &pieces[first..] {
                    if piece.cp >= end {
                        break;
                    }
                    let from = start.max(piece.cp);
                    let to = end.min(piece.end);
                    let skip = (from - piece.cp) as usize;
                    let count = (to - from) as usize;
                    if piece.compressed {
                        let at = piece.offset as usize + skip;
                        let Some(bytes) = wd.get(at..at.saturating_add(count)) else {
                            broken = true;
                            continue;
                        };
                        for (index, byte) in bytes.iter().enumerate() {
                            f(map_8bit(*byte), u32::try_from(at + index).ok());
                        }
                    } else {
                        let at = piece.offset as usize + 2 * skip;
                        let Some(bytes) = wd.get(at..at.saturating_add(2 * count)) else {
                            broken = true;
                            continue;
                        };
                        decode_utf16(bytes, at, f);
                    }
                }
                broken
            }
        }
    }
}

/// 一段 UTF-16LE：每个字与它在流里的偏移；代理对合成一个字，落单的代理换成 U+FFFD。
fn decode_utf16(bytes: &[u8], base: usize, f: &mut dyn FnMut(char, Option<u32>)) {
    let mut index = 0;
    while index + 1 < bytes.len() {
        let unit = u16::from_le_bytes([bytes[index], bytes[index + 1]]);
        let fc = u32::try_from(base + index).ok();
        index += 2;
        if (0xD800..0xDC00).contains(&unit) && index + 1 < bytes.len() {
            let low = u16::from_le_bytes([bytes[index], bytes[index + 1]]);
            if (0xDC00..0xE000).contains(&low) {
                index += 2;
                let code = 0x10000 + ((u32::from(unit) - 0xD800) << 10) + (u32::from(low) - 0xDC00);
                f(char::from_u32(code).unwrap_or('\u{FFFD}'), fc);
                continue;
            }
        }
        f(char::from_u32(u32::from(unit)).unwrap_or('\u{FFFD}'), fc);
    }
}

/// 压缩段的 8 位字符（[MS-DOC] 2.4.1：除下表的特例外按 Latin-1 取码点）。
fn map_8bit(byte: u8) -> char {
    let code: u32 = match byte {
        0x82 => 0x201A,
        0x83 => 0x0192,
        0x84 => 0x201E,
        0x85 => 0x2026,
        0x86 => 0x2020,
        0x87 => 0x2021,
        0x88 => 0x02C6,
        0x89 => 0x2030,
        0x8A => 0x0160,
        0x8B => 0x2039,
        0x8C => 0x0152,
        0x91 => 0x2018,
        0x92 => 0x2019,
        0x93 => 0x201C,
        0x94 => 0x201D,
        0x95 => 0x2022,
        0x96 => 0x2013,
        0x97 => 0x2014,
        0x98 => 0x02DC,
        0x99 => 0x2122,
        0x9A => 0x0161,
        0x9B => 0x203A,
        0x9C => 0x0153,
        0x9F => 0x0178,
        other => u32::from(other),
    };
    char::from_u32(code).unwrap_or('\u{FFFD}')
}

/// CLX：跳过 `Prc`，取 `Pcdt` 的 `PlcPcd`。段数与文本超过上限的不读（标 `truncated`）；CP 不递增的段跳过
/// （标 `partial_failure`）。
fn parse_clx<Sink: IrSink, Children: ChildSink>(
    clx: &[u8],
    out: &mut Emitter<'_, '_, Sink, Children>,
) -> Option<Vec<Piece>> {
    let mut at = 0_usize;
    while clx.get(at) == Some(&0x01) {
        let size = usize::from(u16_at(clx, at + 1)?);
        at += 3 + size;
    }
    if clx.get(at) != Some(&0x02) {
        return None;
    }
    let len = u32_at(clx, at + 1)? as usize;
    let plc = clx.get(at + 5..(at + 5).checked_add(len)?)?;
    if plc.len() < 16 {
        return None;
    }
    let declared = (plc.len() - 4) / 12;
    let mut count = declared;
    if count > MAX_PIECES {
        out.note_skipped(0);
        count = MAX_PIECES;
    }
    let mut pieces: Vec<Piece> = Vec::with_capacity(count);
    let mut budget = MAX_TEXT_UNITS;
    for index in 0..count {
        let (Some(cp), Some(end), Some(fc)) = (
            u32_at(plc, 4 * index),
            u32_at(plc, 4 * (index + 1)),
            u32_at(plc, 4 * (declared + 1) + 8 * index + 2),
        ) else {
            out.note_partial();
            break;
        };
        if end <= cp || pieces.last().is_some_and(|last| cp < last.end) {
            out.note_partial();
            continue;
        }
        let units = end - cp;
        if units > budget {
            out.note_skipped(u64::from(units - budget) * 2);
            if budget > 0 {
                pieces.push(piece(cp, cp + budget, fc));
            }
            break;
        }
        budget -= units;
        pieces.push(piece(cp, end, fc));
    }
    Some(pieces)
}

fn piece(cp: u32, end: u32, fc: u32) -> Piece {
    let compressed = fc & 0x4000_0000 != 0;
    let raw = fc & 0x3FFF_FFFF;
    Piece {
        cp,
        end,
        offset: if compressed { raw / 2 } else { raw },
        compressed,
    }
}

// ---------------------------------------------------------------------------
// 段落属性（PAPX）与样式
// ---------------------------------------------------------------------------

/// 一个段落标记的属性（只取用得到的几项）。
#[derive(Clone, Copy, Default)]
struct Props {
    in_table: bool,
    row_end: bool,
    istd: u16,
    list_level: Option<u8>,
    outline: Option<u8>,
}

/// 段落属性的查找：`PlcBtePapx` 给 FC 区间到 FKP 页，页里的 PAPX 给属性；页按需解析并缓存。
struct Papx<'a> {
    wd: &'a [u8],
    /// `(起始 FC, 结束 FC, 页号)`。
    bte: Vec<(u32, u32, u32)>,
    pages: HashMap<u32, Vec<(u32, u32, Props)>>,
    /// 样式号 → 内置样式标识（sti）。
    sti: Vec<u16>,
}

impl<'a> Papx<'a> {
    fn new(wd: &'a [u8], fib: &Fib, table: &[u8]) -> Option<Self> {
        let plc = fib.structure(table, FC_PLCF_BTE_PAPX)?;
        if plc.len() < 12 {
            return None;
        }
        let count = (plc.len() - 4) / 8;
        let mut bte = Vec::with_capacity(count);
        for index in 0..count {
            let (Some(start), Some(end), Some(pn)) = (
                u32_at(plc, 4 * index),
                u32_at(plc, 4 * (index + 1)),
                u32_at(plc, 4 * (count + 1) + 4 * index),
            ) else {
                break;
            };
            bte.push((start, end, pn & 0x003F_FFFF));
        }
        Some(Self {
            wd,
            bte,
            pages: HashMap::new(),
            sti: fib
                .structure(table, FC_STSHF)
                .map(parse_stsh)
                .unwrap_or_default(),
        })
    }

    fn lookup(&mut self, fc: u32) -> Option<Props> {
        let index = self.bte.partition_point(|(_, end, _)| *end <= fc);
        let (start, _, pn) = *self.bte.get(index)?;
        if fc < start {
            return None;
        }
        if !self.pages.contains_key(&pn) {
            if self.pages.len() >= MAX_CACHED_PAGES {
                self.pages.clear();
            }
            let runs = parse_fkp(self.wd, pn).unwrap_or_default();
            self.pages.insert(pn, runs);
        }
        let runs = self.pages.get(&pn)?;
        let run = runs.partition_point(|(_, end, _)| *end <= fc);
        runs.get(run)
            .filter(|(start, _, _)| *start <= fc)
            .map(|(_, _, props)| *props)
    }

    /// 段落的块类型：大纲级别或内置标题样式（sti 1–9 为标题 1–9，62 为 Title）给出 `heading`，列表给出 `list_item`。
    fn kind(&self, props: Option<Props>) -> BlockKind {
        let Some(props) = props else {
            return BlockKind::Paragraph;
        };
        if let Some(level) = props.outline {
            return BlockKind::Heading { level: level + 1 };
        }
        match self.sti.get(usize::from(props.istd)) {
            Some(sti @ 1..=9) => {
                return BlockKind::Heading {
                    level: u8::try_from(*sti).unwrap_or(1),
                };
            }
            Some(62) => return BlockKind::Heading { level: 1 },
            _ => {}
        }
        match props.list_level {
            Some(level) => BlockKind::ListItem { level },
            None => BlockKind::Paragraph,
        }
    }
}

/// 一页 PAPX FKP（512 字节）：`(起始 FC, 结束 FC, 属性)`。
fn parse_fkp(wd: &[u8], pn: u32) -> Option<Vec<(u32, u32, Props)>> {
    let start = (pn as usize).checked_mul(512)?;
    let page = wd.get(start..start.checked_add(512)?)?;
    let count = usize::from(page[511]);
    if count == 0 || 4 * (count + 1) + 13 * count > 511 {
        return None;
    }
    let mut runs = Vec::with_capacity(count);
    for index in 0..count {
        let (Some(from), Some(to)) = (u32_at(page, 4 * index), u32_at(page, 4 * (index + 1)))
        else {
            break;
        };
        let offset = 2 * usize::from(page[4 * (count + 1) + 13 * index]);
        let props = if offset == 0 {
            Props::default()
        } else {
            papx_props(page, offset).unwrap_or_default()
        };
        runs.push((from, to, props));
    }
    Some(runs)
}

/// PapxInFkp：`cb`（为 0 时下一字节是 `cb'`）、样式号、sprm 列表。
fn papx_props(page: &[u8], offset: usize) -> Option<Props> {
    let cb = usize::from(*page.get(offset)?);
    let (data_at, len) = if cb == 0 {
        (offset + 2, 2 * usize::from(*page.get(offset + 1)?))
    } else {
        (offset + 1, 2 * cb - 1)
    };
    let grpprl = page.get(data_at..(data_at + len).min(page.len()))?;
    let mut props = Props {
        istd: u16_at(grpprl, 0)?,
        ..Props::default()
    };
    let mut at = 2;
    while let Some(opcode) = u16_at(grpprl, at) {
        let operand_at = at + 2;
        let operand = grpprl.get(operand_at).copied().unwrap_or(0);
        let size = match opcode >> 13 {
            0 | 1 => 1,
            2 | 4 | 5 => 2,
            3 => 4,
            7 => 3,
            _ => match opcode {
                // sprmTDefTable：2 字节的长度（含它自己之后的 1 字节偏差）
                0xD608 | 0xD606 => 1 + usize::from(u16_at(grpprl, operand_at).unwrap_or(0)),
                // sprmPChgTabs 的长度为 255 时另有算法，这里不读下去
                0xC615 if operand == 255 => break,
                _ => 1 + usize::from(operand),
            },
        };
        match opcode {
            0x2416 => props.in_table = operand != 0,
            0x2448 => props.row_end = operand != 0,
            0x260A => props.list_level = Some(operand.min(8)),
            0x2640 if operand < 9 => props.outline = Some(operand),
            0x460B => {
                let ilfo = u16_at(grpprl, operand_at).unwrap_or(0);
                if ilfo == 0 {
                    props.list_level = None;
                } else if props.list_level.is_none() {
                    props.list_level = Some(0);
                }
            }
            _ => {}
        }
        at = operand_at + size;
    }
    Some(props)
}

/// STSH：每个样式号的内置样式标识（sti，STD 开头 2 字节的低 12 位；空槽为 0x0FFF）。
fn parse_stsh(stsh: &[u8]) -> Vec<u16> {
    let mut sti = Vec::new();
    let Some(header) = u16_at(stsh, 0) else {
        return sti;
    };
    let count = usize::from(u16_at(stsh, 2).unwrap_or(0)).min(0x0FFE);
    let mut at = 2 + usize::from(header);
    for _ in 0..count {
        let Some(size) = u16_at(stsh, at) else {
            break;
        };
        let size = usize::from(size);
        let value = if size >= 2 {
            u16_at(stsh, at + 2).map_or(0x0FFF, |word| word & 0x0FFF)
        } else {
            0x0FFF
        };
        sti.push(value);
        at += 2 + size;
    }
    sti
}

// ---------------------------------------------------------------------------
// 字符流 → 段落、格、域
// ---------------------------------------------------------------------------

/// 一个段落级的标记。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mark {
    Paragraph,
    Cell,
}

/// 字符流的去处。
trait Consumer {
    fn text(&mut self, ch: char);
    fn mark(&mut self, mark: Mark, fc: Option<u32>);
}

struct Field {
    instruction: bool,
    code: String,
}

/// 按字处理：去掉域代码（记下外部目标）与控制字符，交出文字与段落级标记。域的状态跨段保留。
#[derive(Default)]
struct Walker {
    fields: Vec<Field>,
    /// 超过嵌套上限而没有入栈的域开始标记数。
    overflow: usize,
    refs: Vec<(ExternalRefKind, String)>,
}

impl Walker {
    fn feed(&mut self, ch: char, fc: Option<u32>, consumer: &mut dyn Consumer) {
        match ch {
            '\u{13}' => {
                if self.fields.len() >= MAX_FIELD_DEPTH {
                    self.overflow += 1;
                } else {
                    self.fields.push(Field {
                        instruction: true,
                        code: String::new(),
                    });
                }
                return;
            }
            '\u{14}' => {
                if self.overflow == 0
                    && let Some(field) = self.fields.last_mut()
                    && field.instruction
                {
                    field.instruction = false;
                    let code = std::mem::take(&mut field.code);
                    self.instruction(&code);
                }
                return;
            }
            '\u{15}' => {
                if self.overflow > 0 {
                    self.overflow -= 1;
                } else if let Some(field) = self.fields.pop()
                    && field.instruction
                {
                    self.instruction(&field.code);
                }
                return;
            }
            _ => {}
        }
        // 域代码里的字：记到最里面一个还在代码部分的域
        if let Some(field) = self.fields.iter_mut().rev().find(|field| field.instruction) {
            if field.code.len() < MAX_INSTRUCTION && !ch.is_control() {
                field.code.push(ch);
            }
            return;
        }
        match ch {
            '\r' => consumer.mark(Mark::Paragraph, fc),
            '\u{7}' => consumer.mark(Mark::Cell, fc),
            // 分页、分节：分段
            '\u{c}' => consumer.mark(Mark::Paragraph, None),
            '\u{b}' | '\u{e}' | '\n' => consumer.text('\n'),
            '\t' => consumer.text('\t'),
            '\u{1e}' => consumer.text('-'),
            other if other.is_control() => {}
            other => consumer.text(other),
        }
    }

    fn instruction(&mut self, code: &str) {
        if let Some(found) = super::docx::field_target(code) {
            self.refs.push(found);
        }
    }

    /// 一个子文档结束：没闭合的域不跨到下一个子文档。
    fn reset(&mut self) {
        self.fields.clear();
        self.overflow = 0;
    }
}

/// 一个子文档的段落与表格：攒成块，按段发出。
struct Story<'s, 'a> {
    papx: Option<&'s mut Papx<'a>>,
    member: String,
    nodes: Nodes,
    paragraph: String,
    paragraph_overflow: bool,
    rows: Vec<Vec<String>>,
    row: Vec<String>,
    cell: Vec<String>,
    last_was_cell: bool,
    produced: bool,
}

impl<'s, 'a> Story<'s, 'a> {
    fn new(papx: Option<&'s mut Papx<'a>>, member: String) -> Self {
        Self {
            papx,
            member,
            nodes: Nodes::new(),
            paragraph: String::new(),
            paragraph_overflow: false,
            rows: Vec::new(),
            row: Vec::new(),
            cell: Vec::new(),
            last_was_cell: false,
            produced: false,
        }
    }

    fn locator(&self) -> Locator {
        Locator {
            member: Some(self.member.clone()),
            ..Locator::default()
        }
    }

    fn props(&mut self, fc: Option<u32>) -> Option<Props> {
        let fc = fc?;
        self.papx.as_mut()?.lookup(fc)
    }

    fn push_paragraph(&mut self, kind: BlockKind) {
        let text = std::mem::take(&mut self.paragraph);
        let text = text.trim_end_matches(['\n', ' ']);
        if text.trim().is_empty() {
            return;
        }
        self.produced = true;
        let locator = self.locator();
        self.nodes.push(kind, text.to_owned(), locator, None, None);
    }

    fn end_row(&mut self) {
        if !self.cell.is_empty() {
            let cell = join_lines(std::mem::take(&mut self.cell));
            self.row.push(cell);
        }
        if !self.row.is_empty() {
            let row = std::mem::take(&mut self.row);
            self.rows.push(row);
        }
    }

    fn close_table(&mut self) {
        self.end_row();
        let rows = std::mem::take(&mut self.rows);
        if rows.is_empty() {
            return;
        }
        let columns = rows
            .iter()
            .map(Vec::len)
            .max()
            .unwrap_or(0)
            .min(MAX_COLUMNS);
        let locator = self.locator();
        let Some(table) = self.nodes.push(
            BlockKind::Table {
                rows: u32::try_from(rows.len()).unwrap_or(u32::MAX),
                columns: u32::try_from(columns).unwrap_or(u32::MAX),
            },
            String::new(),
            locator.clone(),
            None,
            None,
        ) else {
            return;
        };
        for (row_index, row) in rows.into_iter().enumerate() {
            for (column, text) in row.into_iter().take(MAX_COLUMNS).enumerate() {
                if !text.trim().is_empty() {
                    self.produced = true;
                }
                if let Some(cell) = self.nodes.push(
                    BlockKind::TableCell {
                        row: u32::try_from(row_index).unwrap_or(u32::MAX),
                        column: u32::try_from(column).unwrap_or(u32::MAX),
                        row_span: 1,
                        col_span: 1,
                    },
                    text,
                    locator.clone(),
                    None,
                    Some(table),
                ) {
                    self.nodes.set_drop_if_empty(cell);
                }
            }
        }
    }

    /// 子文档结束：没收完的段落与表格收尾。
    fn finish(&mut self) {
        if !self.paragraph.trim().is_empty() {
            if !self.row.is_empty() {
                let text = std::mem::take(&mut self.paragraph);
                self.cell.push(text);
            } else {
                self.close_table();
                self.push_paragraph(BlockKind::Paragraph);
            }
        }
        self.close_table();
    }
}

impl Consumer for Story<'_, '_> {
    fn text(&mut self, ch: char) {
        if self.paragraph.len() >= MAX_PARAGRAPH {
            self.paragraph_overflow = true;
            return;
        }
        self.paragraph.push(ch);
    }

    fn mark(&mut self, mark: Mark, fc: Option<u32>) {
        let props = self.props(fc);
        match mark {
            Mark::Paragraph => {
                // 段落属性读得到时按 fInTable；读不到时，一行还没结束就算格里的段落
                let in_table = match props {
                    Some(props) => props.in_table,
                    None => !self.row.is_empty() || !self.cell.is_empty(),
                };
                if in_table {
                    let text = std::mem::take(&mut self.paragraph);
                    self.cell.push(text);
                } else {
                    self.close_table();
                    let kind = match &self.papx {
                        Some(papx) => papx.kind(props),
                        None => BlockKind::Paragraph,
                    };
                    self.push_paragraph(kind);
                }
                self.last_was_cell = false;
            }
            Mark::Cell => {
                let row_end = match props {
                    Some(props) => props.row_end,
                    None => {
                        self.last_was_cell
                            && self.paragraph.trim().is_empty()
                            && self.cell.is_empty()
                            && !self.row.is_empty()
                    }
                };
                if row_end {
                    self.paragraph.clear();
                    self.end_row();
                    self.last_was_cell = false;
                } else {
                    let text = std::mem::take(&mut self.paragraph);
                    self.cell.push(text);
                    let cell = join_lines(std::mem::take(&mut self.cell));
                    self.row.push(cell);
                    self.last_was_cell = true;
                }
            }
        }
    }
}

/// 格里的各段按行连起来（去掉首尾的空段）。
fn join_lines(lines: Vec<String>) -> String {
    let joined = lines
        .iter()
        .map(|line| line.trim_end_matches(['\n', ' ']))
        .collect::<Vec<_>>()
        .join("\n");
    joined.trim_matches('\n').to_owned()
}

/// 只收文字（批注）：段落与格标记都换成换行。
#[derive(Default)]
struct Collector {
    text: String,
}

impl Consumer for Collector {
    fn text(&mut self, ch: char) {
        if self.text.len() < MAX_PARAGRAPH {
            self.text.push(ch);
        }
    }

    fn mark(&mut self, _mark: Mark, _fc: Option<u32>) {
        if !self.text.is_empty() && !self.text.ends_with('\n') {
            self.text.push('\n');
        }
    }
}

// ---------------------------------------------------------------------------
// 读取各子文档
// ---------------------------------------------------------------------------

fn read_word97<Sink: IrSink, Children: ChildSink>(
    wd: &[u8],
    fib: &Fib,
    table: &[u8],
    out: &mut Emitter<'_, '_, Sink, Children>,
) -> Result<Extracted, ConnError> {
    let Some(clx) = fib.structure(table, FC_CLX) else {
        return Ok(Extracted::Failed);
    };
    let Some(pieces) = parse_clx(clx, out) else {
        return Ok(Extracted::Failed);
    };
    // 附加模板：SttbfAssoc 的第 1 项（ibstAssocDot）
    if let Some(template) = fib
        .structure(table, FC_STTBF_ASSOC)
        .and_then(|sttb| sttb_string(sttb, 1))
    {
        let template = template.trim();
        if !template.is_empty() {
            out.external_ref(
                office::external_kind(template, ExternalRefKind::RemoteTemplate),
                template,
            );
        }
    }
    let text = Text::Pieces { wd, pieces };
    let mut papx = Papx::new(wd, fib, table);
    if papx.is_none() {
        out.note_partial();
    }
    let comments = Comments::new(fib, table);
    read_stories(&text, fib, papx.as_mut(), comments.as_ref(), out)
}

fn read_word95<Sink: IrSink, Children: ChildSink>(
    wd: &[u8],
    fib: &Fib,
    out: &mut Emitter<'_, '_, Sink, Children>,
) -> Result<Extracted, ConnError> {
    // 复杂（快速保存过的）文档的分段表本版不读
    if fib.flags & 0x0004 != 0 {
        return Ok(Extracted::Failed);
    }
    let (min, mac) = fib.text_fc;
    let Some(bytes) = wd.get(min as usize..(mac as usize).min(wd.len())) else {
        return Ok(Extracted::Failed);
    };
    let codepage = match fib.lid {
        0x0804 | 0x1004 => 936,
        0x0404 | 0x0C04 | 0x1404 => 950,
        0x0411 => 932,
        0x0412 => 949,
        _ => 1252,
    };
    let chars: Vec<char> = legacy::decode_codepage(bytes, codepage).chars().collect();
    let text = Text::Plain(chars);
    read_stories(&text, fib, None, None, out)
}

/// 按 FIB 的字符数把 CP 切成各子文档，逐个读出。
fn read_stories<Sink: IrSink, Children: ChildSink>(
    text: &Text<'_>,
    fib: &Fib,
    mut papx: Option<&mut Papx<'_>>,
    comments: Option<&Comments>,
    out: &mut Emitter<'_, '_, Sink, Children>,
) -> Result<Extracted, ConnError> {
    let total = text.total();
    let mut start = 0_u32;
    let mut produced = false;
    let mut broken = false;
    let mut walker = Walker::default();
    let mut comment_blocks: Vec<(Option<String>, String)> = Vec::new();
    for (index, name) in STORIES.iter().enumerate() {
        let count = fib.ccp[index];
        let end = start.saturating_add(count).min(total);
        if start >= end || out.stopped() {
            start = start.saturating_add(count);
            continue;
        }
        if *name == "comments" {
            let ranges = comments
                .map(|comments| comments.ranges(start, end))
                .unwrap_or_else(|| vec![(start, end, None)]);
            for (from, to, author) in ranges.into_iter().take(MAX_COMMENTS) {
                let mut collector = Collector::default();
                broken |= text.each(from, to, &mut |ch, fc| walker.feed(ch, fc, &mut collector));
                walker.reset();
                let body = collector.text.trim().to_owned();
                if !body.is_empty() {
                    comment_blocks.push((author, body));
                }
            }
            start = start.saturating_add(count);
            continue;
        }
        let mut story = Story::new(papx.as_deref_mut(), format!("WordDocument/{name}"));
        let mut from = start;
        while from < end {
            let to = from.saturating_add(CHUNK_UNITS).min(end);
            broken |= text.each(from, to, &mut |ch, fc| walker.feed(ch, fc, &mut story));
            story.nodes.flush(out)?;
            if out.stopped() {
                break;
            }
            from = to;
        }
        story.finish();
        story.nodes.flush(out)?;
        produced |= story.produced;
        if story.paragraph_overflow {
            out.note_skipped(0);
        }
        walker.reset();
        start = start.saturating_add(count);
    }
    if total
        < fib
            .ccp
            .iter()
            .fold(0_u32, |sum, ccp| sum.saturating_add(*ccp))
    {
        // 分段表比 FIB 声称的短：缺的部分读不到
        broken = true;
    }
    for (author, body) in comment_blocks {
        if out.stopped() {
            break;
        }
        produced = true;
        let spec = BlockSpec::new(
            BlockKind::Comment {
                author: author.map(|author| out.clean(&author)),
            },
            body,
            Locator {
                member: Some("WordDocument/comments".to_owned()),
                ..Locator::default()
            },
        );
        out.emit_block(spec)?;
    }
    for (kind, target) in std::mem::take(&mut walker.refs) {
        out.external_ref(kind, &target);
    }
    if broken {
        out.note_partial();
    }
    Ok(if produced {
        Extracted::Text
    } else {
        Extracted::Empty
    })
}

/// 批注：`PlcfandTxt` 给每条批注在批注子文档里的 CP 区间，`PlcfandRef` 的 ATRD 给作者在 `GrpXstAtnOwners` 里的下标。
struct Comments {
    bounds: Vec<u32>,
    authors: Vec<Option<String>>,
}

impl Comments {
    fn new(fib: &Fib, table: &[u8]) -> Option<Self> {
        let txt = fib.structure(table, FC_PLCFAND_TXT)?;
        let bounds: Vec<u32> = (0..txt.len() / 4)
            .take(MAX_COMMENTS + 1)
            .filter_map(|index| u32_at(txt, 4 * index))
            .collect();
        let owners: Vec<String> = fib
            .structure(table, FC_GRP_XST_ATN_OWNERS)
            .map(parse_xsts)
            .unwrap_or_default();
        let mut authors = Vec::new();
        if let Some(plc) = fib.structure(table, FC_PLCFAND_REF)
            && plc.len() >= 4
        {
            let count = (plc.len() - 4) / 34;
            for index in 0..count.min(MAX_COMMENTS) {
                let author = u16_at(plc, 4 * (count + 1) + 30 * index + 20)
                    .and_then(|ibst| owners.get(usize::from(ibst)).cloned());
                authors.push(author);
            }
        }
        Some(Self { bounds, authors })
    }

    /// 批注子文档 `[start, end)` 里各条批注的区间与作者。
    fn ranges(&self, start: u32, end: u32) -> Vec<(u32, u32, Option<String>)> {
        let mut ranges = Vec::new();
        for (index, pair) in self.bounds.windows(2).enumerate() {
            let from = start.saturating_add(pair[0]);
            let to = start.saturating_add(pair[1]).min(end);
            if from >= to {
                continue;
            }
            ranges.push((from, to, self.authors.get(index).cloned().flatten()));
        }
        if ranges.is_empty() {
            ranges.push((start, end, None));
        }
        ranges
    }
}

/// 一串 Xst（`cch` + UTF-16）。
fn parse_xsts(data: &[u8]) -> Vec<String> {
    let mut names = Vec::new();
    let mut at = 0_usize;
    while let Some(cch) = u16_at(data, at) {
        let len = 2 * usize::from(cch);
        let Some(raw) = data.get(at + 2..at + 2 + len) else {
            break;
        };
        names.push(legacy::utf16_until_nul(raw));
        at += 2 + len;
        if names.len() >= MAX_COMMENTS {
            break;
        }
    }
    names
}

/// STTB（扩展字符，`fExtend = 0xFFFF`）的第 `index` 个字符串。
fn sttb_string(sttb: &[u8], index: usize) -> Option<String> {
    if u16_at(sttb, 0)? != 0xFFFF {
        return None;
    }
    let count = usize::from(u16_at(sttb, 2)?);
    let extra = usize::from(u16_at(sttb, 4)?);
    if index >= count {
        return None;
    }
    let mut at = 6;
    for current in 0..=index {
        let cch = usize::from(u16_at(sttb, at)?);
        let raw = sttb.get(at + 2..at + 2 + 2 * cch)?;
        if current == index {
            return Some(legacy::utf16_until_nul(raw));
        }
        at += 2 + 2 * cch + extra;
    }
    None
}

#[cfg(test)]
mod tests;
