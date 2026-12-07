//! doc 与 ppt 共用的 OLE 复合文档读取（ADR-0038 D81 第 5 点、D82 第 4 点、D88 第 3 点）：打开复合文档、按上限读流、
//! 文档属性（`SummaryInformation` 与 `DocumentSummaryInformation`）、宏（VBA 存储）、OfficeArt BLIP 图片、内嵌 OLE 对象，
//! 以及结构读不出时的字符串兜底。
//!
//! # 安全
//!
//! - 流名、存储名、属性值、对象里的文件名都是不可信文本：只进 IR 的字符串字段或子文件名，从不当作文件系统路径；
//! - 每个流读进内存都有上限（主流 [`STREAM_MAX`]，其余 [`SIDE_STREAM_MAX`]），超出的部分不读，标 `truncated`；
//! - 压缩的图元文件与对象解压有上限（[`BLOB_MAX`]），超出即放弃该项并标 `partial_failure`；
//! - 记录长度、偏移都先核对边界再取；不 panic、不递归（存储按 `walk` 的平铺列表处理）。

use std::collections::HashSet;
use std::io::{Cursor, Read, Seek};
use std::path::Path;
use std::sync::OnceLock;

use cfb::CompoundFile;
use clairmap_contracts::ir::{BlockKind, ChildRelation, Locator, MemberEntry, TextOrigin};
use flate2::read::ZlibDecoder;
use sha2::Digest as _;

use super::emit::{ChildOutcome, ChildSink, ChildSpec};
use super::office::Emitter;
use super::workbook::{PART_MEMORY_MAX, emit_vba};
use crate::frame::{ConnError, IrSink};
use crate::kinds::text::blocks::BlockSpec;
use crate::kinds::text::encoding;

/// 主流（`WordDocument`、`PowerPoint Document`）读进内存的上限：D88 第 3 点的文本上限 256 MiB。
pub(super) const STREAM_MAX: u64 = 256 << 20;
/// 其余流（表流、`Data`、`Pictures`、属性）读进内存的上限。
pub(super) const SIDE_STREAM_MAX: u64 = 128 << 20;
/// 单个图片或对象解出后的上限（压缩的图元文件、压缩的 OLE 对象）。
pub(super) const BLOB_MAX: u64 = 64 << 20;
/// 一份文档至多回传的嵌入图片与对象数。
const MAX_EMBEDDED: usize = 10_000;
/// 字符串兜底至多产出的文本字节数。
const FALLBACK_TEXT_MAX: usize = 64 << 20;
/// 字符串兜底的一块的目标大小（与 `clairmap.strings` 相同）。
const FALLBACK_BLOCK_BYTES: usize = 4096;
/// 一个属性集里至多读的属性数。
const MAX_PROPERTIES: usize = 1_024;

/// 打开复合文档；不是 OLE 或目录读不出时返回 `None`。
pub(super) fn open<F: Read + Seek>(inner: F) -> Option<CompoundFile<F>> {
    cfb::OpenOptions::new()
        .max_buffer_size(4 * 1024 * 1024)
        .open_with(inner)
        .ok()
}

/// 读一个流（至多 `max` 字节）。不存在返回 `None`（不算失败）；打不开或读错标 `partial_failure` 并返回 `None`；
/// 超过上限的部分不读，计为略去（`truncated`）。
pub(super) fn read_stream<F, Sink, Children>(
    file: &mut CompoundFile<F>,
    path: &str,
    max: u64,
    out: &mut Emitter<'_, '_, Sink, Children>,
) -> Option<Vec<u8>>
where
    F: Read + Seek,
    Sink: IrSink,
    Children: ChildSink,
{
    if !file.is_stream(path) {
        return None;
    }
    let mut stream = match file.open_stream(path) {
        Ok(stream) => stream,
        Err(_) => {
            out.note_partial();
            return None;
        }
    };
    let len = stream.len();
    let mut data = Vec::new();
    if (&mut stream).take(max).read_to_end(&mut data).is_err() {
        out.note_partial();
        return None;
    }
    if len > max {
        out.note_skipped(len - max);
    }
    Some(data)
}

// ---------------------------------------------------------------------------
// 小端读取
// ---------------------------------------------------------------------------

pub(super) fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    let bytes = data.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes([bytes[0], bytes[1]]))
}

pub(super) fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    let bytes = data.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

pub(super) fn u64_at(data: &[u8], at: usize) -> Option<u64> {
    let bytes = data.get(at..at.checked_add(8)?)?;
    let mut raw = [0_u8; 8];
    raw.copy_from_slice(bytes);
    Some(u64::from_le_bytes(raw))
}

/// UTF-16LE 解码（不成对的代理换成 U+FFFD），到第一个 NUL 为止。
pub(super) fn utf16_until_nul(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .take_while(|unit| *unit != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

// ---------------------------------------------------------------------------
// 文档属性
// ---------------------------------------------------------------------------

/// 文档属性（D82 第 4 点）：`SummaryInformation` 与 `DocumentSummaryInformation`（含自定义属性）的非空项，各一个
/// `metadata`。名字与 docx 一致（`author`、`last_modified_by`、`company` 等），自定义属性为 `custom.<名字>`。
pub(super) fn emit_properties<F, Sink, Children>(
    file: &mut CompoundFile<F>,
    out: &mut Emitter<'_, '_, Sink, Children>,
) -> Result<(), ConnError>
where
    F: Read + Seek,
    Sink: IrSink,
    Children: ChildSink,
{
    let mut found: Vec<(String, String)> = Vec::new();
    if let Some(data) = read_stream(file, "\u{5}SummaryInformation", 1 << 20, out) {
        for (index, section) in property_sections(&data).into_iter().enumerate() {
            if index > 0 {
                break;
            }
            for (pid, value) in section.values {
                let name = match pid {
                    2 => "title",
                    3 => "subject",
                    4 => "author",
                    5 => "keywords",
                    6 => "description",
                    7 => "template",
                    8 => "last_modified_by",
                    9 => "revision",
                    11 => "last_printed",
                    12 => "created",
                    13 => "modified",
                    18 => "application",
                    _ => continue,
                };
                found.push((name.to_owned(), value));
            }
        }
    }
    if let Some(data) = read_stream(file, "\u{5}DocumentSummaryInformation", 1 << 20, out) {
        for section in property_sections(&data) {
            if section.dictionary.is_empty() {
                for (pid, value) in section.values {
                    let name = match pid {
                        2 => "category",
                        14 => "manager",
                        15 => "company",
                        _ => continue,
                    };
                    found.push((name.to_owned(), value));
                }
            } else {
                for (pid, value) in section.values {
                    if let Some((_, name)) = section.dictionary.iter().find(|(id, _)| *id == pid) {
                        found.push((format!("custom.{name}"), value));
                    }
                }
            }
        }
    }
    for (name, value) in found {
        let value = value.trim_matches(|ch: char| ch == '\0' || ch.is_whitespace());
        if !value.is_empty() {
            out.metadata(&name, value)?;
        }
    }
    Ok(())
}

/// 一个属性集节：`(属性 ID, 值的文本)` 与字典（自定义属性的名字）。
struct Section {
    values: Vec<(u32, String)>,
    dictionary: Vec<(u32, String)>,
}

/// [MS-OLEPS] 的 PropertySetStream：各节的属性。读不懂的类型跳过；越界的节与属性跳过。
fn property_sections(data: &[u8]) -> Vec<Section> {
    let mut sections = Vec::new();
    if u16_at(data, 0) != Some(0xFFFE) {
        return sections;
    }
    let count = u32_at(data, 24).unwrap_or(0).min(4) as usize;
    for index in 0..count {
        let Some(offset) = u32_at(data, 28 + index * 20 + 16) else {
            break;
        };
        let start = offset as usize;
        let Some(size) = u32_at(data, start) else {
            continue;
        };
        let end = start.saturating_add(size as usize).min(data.len());
        let Some(section) = data.get(start..end) else {
            continue;
        };
        sections.push(parse_section(section));
    }
    sections
}

fn parse_section(section: &[u8]) -> Section {
    let count = (u32_at(section, 4).unwrap_or(0) as usize).min(MAX_PROPERTIES);
    let mut entries = Vec::new();
    for index in 0..count {
        let (Some(pid), Some(offset)) = (
            u32_at(section, 8 + index * 8),
            u32_at(section, 12 + index * 8),
        ) else {
            break;
        };
        entries.push((pid, offset as usize));
    }
    let codepage = entries
        .iter()
        .find(|(pid, _)| *pid == 1)
        .and_then(|(_, offset)| u16_at(section, offset + 4))
        .unwrap_or(1252);
    let mut values = Vec::new();
    let mut dictionary = Vec::new();
    for (pid, offset) in entries {
        match pid {
            0 => dictionary = parse_dictionary(section, offset, codepage),
            1 => {}
            _ => {
                if let Some(value) = property_value(section, offset, codepage) {
                    values.push((pid, value));
                }
            }
        }
    }
    Section { values, dictionary }
}

fn parse_dictionary(section: &[u8], offset: usize, codepage: u16) -> Vec<(u32, String)> {
    let mut names = Vec::new();
    let count = (u32_at(section, offset).unwrap_or(0) as usize).min(MAX_PROPERTIES);
    let mut at = offset + 4;
    for _ in 0..count {
        let (Some(pid), Some(len)) = (u32_at(section, at), u32_at(section, at + 4)) else {
            break;
        };
        at += 8;
        let len = len as usize;
        let name = if codepage == 1200 {
            let Some(raw) = section.get(at..at.saturating_add(len.saturating_mul(2))) else {
                break;
            };
            at += len * 2;
            // Unicode 的字典项补齐到 4 字节
            at = at.div_ceil(4) * 4;
            utf16_until_nul(raw)
        } else {
            let Some(raw) = section.get(at..at.saturating_add(len)) else {
                break;
            };
            at += len;
            decode_codepage(raw, codepage)
        };
        let name = name.trim_matches('\0').to_owned();
        if !name.is_empty() {
            names.push((pid, name));
        }
    }
    names
}

/// 一个属性值的文本：字符串、整数、布尔与时间（FILETIME 写成 UTC 的 RFC 3339）；其余类型不读。
fn property_value(section: &[u8], offset: usize, codepage: u16) -> Option<String> {
    let kind = u16_at(section, offset)?;
    let body = offset + 4;
    match kind {
        // VT_I2
        2 => Some(i16::from_le_bytes(u16_at(section, body)?.to_le_bytes()).to_string()),
        // VT_I4、VT_INT
        3 | 22 => Some(i32::from_le_bytes(u32_at(section, body)?.to_le_bytes()).to_string()),
        // VT_UI4、VT_UINT
        19 | 23 => Some(u32_at(section, body)?.to_string()),
        // VT_BOOL
        11 => Some(
            if u16_at(section, body)? == 0 {
                "false"
            } else {
                "true"
            }
            .to_owned(),
        ),
        // VT_LPSTR：按属性集的代码页（1200 时是 UTF-16LE）
        0x1E => {
            let len = u32_at(section, body)? as usize;
            let raw = section.get(body + 4..(body + 4).saturating_add(len).min(section.len()))?;
            if codepage == 1200 {
                Some(utf16_until_nul(raw))
            } else {
                let end = raw.iter().position(|byte| *byte == 0).unwrap_or(raw.len());
                Some(decode_codepage(&raw[..end], codepage))
            }
        }
        // VT_LPWSTR
        0x1F => {
            let len = u32_at(section, body)? as usize;
            let raw = section.get(
                body + 4
                    ..(body + 4)
                        .saturating_add(len.saturating_mul(2))
                        .min(section.len()),
            )?;
            Some(utf16_until_nul(raw))
        }
        // VT_FILETIME
        0x40 => filetime_rfc3339(u64_at(section, body)?),
        _ => None,
    }
}

/// 按 Windows 代码页解码（常见的中日韩与西文代码页；认不出的按 1252）。编码表经 [`encoding::decode_labeled`]（R12：
/// 编码转换集中在文本模块）。
pub(super) fn decode_codepage(bytes: &[u8], codepage: u16) -> String {
    let label = match codepage {
        65001 => "utf-8",
        936 => "gbk",
        54936 => "gb18030",
        950 => "big5",
        932 => "shift_jis",
        949 => "euc-kr",
        1250 => "windows-1250",
        1251 => "windows-1251",
        1253 => "windows-1253",
        1254 => "windows-1254",
        1255 => "windows-1255",
        1256 => "windows-1256",
        1257 => "windows-1257",
        1258 => "windows-1258",
        874 => "windows-874",
        _ => "windows-1252",
    };
    encoding::decode_labeled(bytes, label)
        .map(|decoded| decoded.text)
        .unwrap_or_default()
}

/// Windows FILETIME（1601 年起的 100 纳秒）→ UTC 的 RFC 3339（秒）。0 与超出范围的返回 `None`。
pub(super) fn filetime_rfc3339(value: u64) -> Option<String> {
    if value == 0 {
        return None;
    }
    let seconds = i64::try_from(value / 10_000_000).ok()? - 11_644_473_600;
    let days = seconds.div_euclid(86_400);
    let rest = seconds.rem_euclid(86_400);
    // 公历换算（Howard Hinnant 的 civil_from_days）
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    if !(1601..=9999).contains(&year) {
        return None;
    }
    Some(format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3_600,
        rest % 3_600 / 60,
        rest % 60
    ))
}

// ---------------------------------------------------------------------------
// 存储的复制（宏、内嵌对象）
// ---------------------------------------------------------------------------

/// 把一个存储（含其下的子存储与流）复制成一份独立的复合文档；内容合计超过 `max` 或读写出错时返回 `None`。
pub(super) fn rebuild_storage<F: Read + Seek>(
    file: &mut CompoundFile<F>,
    storage: &str,
    max: u64,
) -> Option<Vec<u8>> {
    let base = Path::new(storage);
    let entries: Vec<(std::path::PathBuf, bool, u64)> = file
        .walk_storage(storage)
        .ok()?
        .map(|entry| (entry.path().to_path_buf(), entry.is_stream(), entry.len()))
        .collect();
    let total: u64 = entries
        .iter()
        .filter(|(_, stream, _)| *stream)
        .map(|(_, _, len)| *len)
        .fold(0_u64, u64::saturating_add);
    if total > max {
        return None;
    }
    let mut copy = CompoundFile::create(Cursor::new(Vec::new())).ok()?;
    for (path, is_stream, _) in &entries {
        let Ok(relative) = path.strip_prefix(base) else {
            continue;
        };
        if relative.as_os_str().is_empty() {
            continue;
        }
        let target = Path::new("/").join(relative);
        if *is_stream {
            let mut source = file.open_stream(path).ok()?;
            let mut sink = copy.create_stream(&target).ok()?;
            std::io::copy(&mut (&mut source).take(max), &mut sink).ok()?;
        } else {
            copy.create_storage(&target).ok()?;
        }
    }
    copy.flush().ok()?;
    Some(copy.into_inner().into_inner())
}

/// 宏（D82 第 4 点）：`storage` 下有 `VBA/dir` 时读出 VBA 工程，模块各一个 `code` 块（`language = vba`，沿用工作簿的
/// 读取）。返回是否有宏存储。
pub(super) fn emit_vba_storage<F, Sink, Children>(
    file: &mut CompoundFile<F>,
    storage: &str,
    out: &mut Emitter<'_, '_, Sink, Children>,
) -> Result<bool, ConnError>
where
    F: Read + Seek,
    Sink: IrSink,
    Children: ChildSink,
{
    if !file.is_storage(storage) {
        return Ok(false);
    }
    let dir = format!("{}/VBA/dir", storage.trim_end_matches('/'));
    if !file.is_stream(&dir) {
        return Ok(true);
    }
    let Some(bytes) = rebuild_storage(file, storage, PART_MEMORY_MAX) else {
        out.note_partial();
        return Ok(true);
    };
    emit_vba_bytes(&bytes, out)?;
    Ok(true)
}

/// 一份 VBA 工程的复合文档（根下有 `VBA/dir`）→ `code` 块。读不出标 `partial_failure`。
pub(super) fn emit_vba_bytes<Sink: IrSink, Children: ChildSink>(
    bytes: &[u8],
    out: &mut Emitter<'_, '_, Sink, Children>,
) -> Result<(), ConnError> {
    match calamine::vba::VbaProject::new(&mut Cursor::new(bytes)) {
        Ok(project) => emit_vba(out, &project),
        Err(_) => {
            out.note_partial();
            Ok(())
        }
    }
}

// ---------------------------------------------------------------------------
// 嵌入图片与对象
// ---------------------------------------------------------------------------

/// 回传了（或没回传）的一个嵌入项，供文末的 `member` 与 `image` 块用。
pub(super) struct Embedded {
    name: String,
    size: u64,
    image: bool,
    sha256: Option<[u8; 32]>,
}

/// 嵌入图片与对象的收集：按内容去重（同一张图在 `Data` 流与正文流里各有一份时只回传一次）、计数与上限。
#[derive(Default)]
pub(super) struct EmbeddedSet {
    seen: HashSet<[u8; 32]>,
    records: Vec<Embedded>,
    images: usize,
    objects: usize,
}

impl EmbeddedSet {
    /// 回传一项（内存里的字节）。内容已回传过的不再回传。
    pub(super) fn send<Sink: IrSink, Children: ChildSink>(
        &mut self,
        name: String,
        relation: ChildRelation,
        data: &[u8],
        out: &mut Emitter<'_, '_, Sink, Children>,
    ) -> Result<(), ConnError> {
        if data.is_empty() {
            return Ok(());
        }
        let digest: [u8; 32] = sha2::Sha256::digest(data).into();
        if !self.seen.insert(digest) {
            return Ok(());
        }
        if self.records.len() >= MAX_EMBEDDED {
            out.note_skipped_child(data.len() as u64);
            return Ok(());
        }
        let size = data.len() as u64;
        let spec = ChildSpec {
            name: out.clean(&name),
            name_raw: None,
            name_encoding: None,
            relation,
            modified: None,
            size,
        };
        let sha256 = match out.child(spec, &mut &data[..])? {
            ChildOutcome::Sent(child) => Some(child.sha256),
            ChildOutcome::Corrupt { .. } => {
                out.note_partial();
                None
            }
            ChildOutcome::Omitted { .. } => None,
        };
        self.records.push(Embedded {
            name,
            size,
            image: relation == ChildRelation::EmbeddedImage,
            sha256,
        });
        Ok(())
    }

    /// 下一张图片的子文件名：`<流名>/image<N>.<扩展名>`。
    pub(super) fn image_name(&mut self, stream: &str, extension: &str) -> String {
        self.images += 1;
        format!("{stream}/image{}.{extension}", self.images)
    }

    /// 下一个对象的序号（从 1 起）。
    pub(super) fn next_object(&mut self) -> usize {
        self.objects += 1;
        self.objects
    }

    /// 文末：每张图片一个 `image` 占位块（D82 第 4 点：老格式里图片与位置的对应关系本版不还原），每项一个 `member` 块。
    pub(super) fn emit_blocks<Sink: IrSink, Children: ChildSink>(
        &self,
        out: &mut Emitter<'_, '_, Sink, Children>,
    ) -> Result<(), ConnError> {
        for record in self.records.iter().filter(|record| record.image) {
            if out.stopped() {
                return Ok(());
            }
            let spec = BlockSpec::new(
                BlockKind::Image {
                    width: None,
                    height: None,
                    ocr: None,
                    ocr_profile: None,
                    child_sha256: record.sha256.map(|digest| crate::input::hex(&digest)),
                    ocr_key: None,
                    ocr_cached: false,
                },
                String::new(),
                Locator {
                    member: Some(out.clean(&record.name)),
                    ..Locator::default()
                },
            );
            out.emit_block(spec)?;
        }
        for record in &self.records {
            if out.stopped() {
                break;
            }
            out.member(&record.name, MemberEntry::File, Some(record.size), None)?;
        }
        Ok(())
    }
}

/// 一个 OfficeArt BLIP 记录的类型：扩展名、是否图元文件（带 34 字节的图元文件头、可能压缩）。
fn blip_type(rec_type: u16, instance: u16) -> Option<(&'static str, bool, usize)> {
    // (扩展名, 图元文件, UID 个数)
    let (extension, metafile, single, double): (&str, bool, &[u16], &[u16]) = match rec_type {
        0xF01A => ("emf", true, &[0x3D4], &[0x3D5]),
        0xF01B => ("wmf", true, &[0x216], &[0x217]),
        0xF01C => ("pict", true, &[0x542], &[0x543]),
        0xF01D | 0xF02A => ("jpg", false, &[0x46A, 0x6E2], &[0x46B, 0x6E3]),
        0xF01E => ("png", false, &[0x6E0], &[0x6E1]),
        0xF01F => ("bmp", false, &[0x7A8], &[0x7A9]),
        0xF029 => ("tif", false, &[0x6E4], &[0x6E5]),
        _ => return None,
    };
    if single.contains(&instance) {
        Some((extension, metafile, 1))
    } else if double.contains(&instance) {
        Some((extension, metafile, 2))
    } else {
        None
    }
}

/// 在一段字节里找 OfficeArt BLIP 记录（`Pictures` 流、`Data` 流、正文流里的延迟块），把图片回传为 `embedded_image`
/// （D82 第 4 点）。PNG、JPEG、DIB（补上 BMP 文件头）、TIFF 原样回传；EMF / WMF / PICT 解压后回传（只列不识别）。
/// 只认内容签名对得上的记录；找到一条就跳过它的全部内容。
pub(super) fn scan_blips<Sink: IrSink, Children: ChildSink>(
    data: &[u8],
    stream: &str,
    embedded: &mut EmbeddedSet,
    out: &mut Emitter<'_, '_, Sink, Children>,
) -> Result<(), ConnError> {
    let mut at = 0_usize;
    while at.saturating_add(8) <= data.len() {
        if out.stopped() {
            break;
        }
        if data[at + 3] != 0xF0 {
            at += 1;
            continue;
        }
        let (Some(ver_inst), Some(rec_type), Some(len)) =
            (u16_at(data, at), u16_at(data, at + 2), u32_at(data, at + 4))
        else {
            break;
        };
        let end = (at + 8).checked_add(len as usize);
        let found = match (blip_type(rec_type, ver_inst >> 4), end) {
            (Some(kind), Some(end)) if ver_inst & 0xF == 0 && end <= data.len() => {
                Some((kind, &data[at + 8..end], end))
            }
            _ => None,
        };
        let Some(((extension, metafile, uids), body, end)) = found else {
            at += 1;
            continue;
        };
        match blip_payload(body, extension, metafile, uids) {
            Payload::Image(bytes) => {
                let name = embedded.image_name(stream, extension);
                embedded.send(name, ChildRelation::EmbeddedImage, &bytes, out)?;
                at = end;
            }
            Payload::Broken => {
                out.note_partial();
                at = end;
            }
            Payload::NotBlip => at += 1,
        }
    }
    Ok(())
}

enum Payload {
    Image(Vec<u8>),
    /// 签名对得上但内容坏了（解压失败、超过上限）。
    Broken,
    NotBlip,
}

fn blip_payload(body: &[u8], extension: &str, metafile: bool, uids: usize) -> Payload {
    let header = 16 * uids;
    if metafile {
        // OfficeArtMetafileHeader：cbSize、rcBounds、ptSize、cbSave、compression、filter，共 34 字节
        let Some(meta) = body.get(header..header + 34) else {
            return Payload::NotBlip;
        };
        let (Some(size), Some(saved)) = (u32_at(meta, 0), u32_at(meta, 28)) else {
            return Payload::NotBlip;
        };
        let compression = meta[32];
        let Some(raw) = body.get(header + 34..) else {
            return Payload::NotBlip;
        };
        let raw = &raw[..raw.len().min(saved as usize)];
        let bytes = match compression {
            0x00 => match inflate(raw, u64::from(size).min(BLOB_MAX)) {
                Some(bytes) => bytes,
                None => return Payload::Broken,
            },
            0xFE => raw.to_vec(),
            _ => return Payload::NotBlip,
        };
        let valid = match extension {
            "emf" => bytes.get(40..44) == Some(b" EMF"),
            "wmf" => {
                bytes.starts_with(&[0xD7, 0xCD, 0xC6, 0x9A])
                    || bytes.starts_with(&[0x01, 0x00, 0x09, 0x00])
                    || bytes.starts_with(&[0x02, 0x00, 0x09, 0x00])
            }
            _ => !bytes.is_empty(),
        };
        return if valid {
            Payload::Image(bytes)
        } else {
            Payload::NotBlip
        };
    }
    // 位图：UID 之后一个字节的标记，然后是图片
    let Some(image) = body.get(header + 1..) else {
        return Payload::NotBlip;
    };
    match extension {
        "png" if image.starts_with(b"\x89PNG\r\n\x1a\n") => Payload::Image(image.to_vec()),
        "jpg" if image.starts_with(&[0xFF, 0xD8]) => Payload::Image(image.to_vec()),
        "tif" if image.starts_with(b"II*\0") || image.starts_with(b"MM\0*") => {
            Payload::Image(image.to_vec())
        }
        "bmp" => match bmp_of_dib(image) {
            Some(bytes) => Payload::Image(bytes),
            None => Payload::NotBlip,
        },
        _ => Payload::NotBlip,
    }
}

/// DIB（BITMAPINFOHEADER 开头）补上 14 字节的 BMP 文件头。
fn bmp_of_dib(dib: &[u8]) -> Option<Vec<u8>> {
    let header = u32_at(dib, 0)?;
    if !(12..=124).contains(&header) || dib.len() < header as usize {
        return None;
    }
    let (bits, colors, compression) = if header == 12 {
        (u32::from(u16_at(dib, 10)?), 0_u32, 0_u32)
    } else {
        (
            u32::from(u16_at(dib, 14)?),
            u32_at(dib, 32)?,
            u32_at(dib, 16)?,
        )
    };
    let palette_entries = if colors > 0 {
        colors.min(256)
    } else if bits <= 8 {
        1 << bits
    } else {
        0
    };
    let entry = if header == 12 { 3 } else { 4 };
    let masks = if header == 40 && compression == 3 {
        12
    } else {
        0
    };
    let offset = 14 + header + palette_entries * entry + masks;
    let total = u32::try_from(dib.len()).ok()?.checked_add(14)?;
    let mut bmp = Vec::with_capacity(total as usize);
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&total.to_le_bytes());
    bmp.extend_from_slice(&[0, 0, 0, 0]);
    bmp.extend_from_slice(&offset.to_le_bytes());
    bmp.extend_from_slice(dib);
    Some(bmp)
}

/// zlib 解压，至多 `max` 字节（`max` 之外还有数据视为坏的：不给半张图）。
pub(super) fn inflate(raw: &[u8], max: u64) -> Option<Vec<u8>> {
    let mut decoded = Vec::new();
    let mut decoder = ZlibDecoder::new(raw).take(max.saturating_add(1));
    decoder.read_to_end(&mut decoded).ok()?;
    if decoded.len() as u64 > max {
        return None;
    }
    Some(decoded)
}

/// `\x01Ole10Native` 流（“包”对象）里的原始文件：`(文件名, 内容)`。格式：总长、标志、标签、源路径、8 字节、临时路径、
/// 数据长度、数据（字符串都是以 NUL 结尾的 ANSI）。
pub(super) fn ole10_native(data: &[u8]) -> Option<(String, &[u8])> {
    let mut at = 4 + 2;
    let cstr = |at: &mut usize| -> Option<String> {
        let rest = data.get(*at..)?;
        let end = rest.iter().position(|byte| *byte == 0)?;
        let text = decode_codepage(&rest[..end], 936);
        *at += end + 1;
        Some(text)
    };
    let label = cstr(&mut at)?;
    let source = cstr(&mut at)?;
    at += 8;
    let _temp = cstr(&mut at)?;
    let len = u32_at(data, at)? as usize;
    let payload = data.get(at + 4..(at + 4).checked_add(len)?)?;
    let name = [source.as_str(), label.as_str()]
        .into_iter()
        .map(|path| {
            path.rsplit(['\\', '/'])
                .next()
                .unwrap_or("")
                .trim()
                .to_owned()
        })
        .find(|name| !name.is_empty())
        .unwrap_or_default();
    Some((name, payload))
}

/// 一个内嵌 OLE 对象的存储（doc 的 `ObjectPool/_NNN`）回传为 `embedded_object`：有 `\x01Ole10Native` 的取其中的原始文件，
/// 有 `Package`（嵌入的 OOXML）或 `CONTENTS`（嵌入的 PDF 等）的取该流，否则把整个存储复制成一份独立的复合文档
/// （嵌入的 Word、Excel 文档；核心按内容再解析）。只有展示缓存（`\x01Ole`、`\x01CompObj`、`\x03ObjInfo`、
/// `\x02OlePres*`、`\x03META` 等以控制字符开头的流）的存储不回传。
///
/// `whole` 是整个复合文档本身的字节（ppt 的 `ExOleObjStg` 解出的就是一份复合文档，`storage` 为空表示根）：给了时
/// 最后一种情形直接回传它，不再复制。
pub(super) fn emit_ole_storage<F, Sink, Children>(
    file: &mut CompoundFile<F>,
    storage: &str,
    label: &str,
    whole: Option<&[u8]>,
    embedded: &mut EmbeddedSet,
    out: &mut Emitter<'_, '_, Sink, Children>,
) -> Result<(), ConnError>
where
    F: Read + Seek,
    Sink: IrSink,
    Children: ChildSink,
{
    let native = format!("{storage}/\u{1}Ole10Native");
    if let Some(data) = read_stream(file, &native, BLOB_MAX, out) {
        match ole10_native(&data) {
            Some((name, payload)) => {
                let name = if name.is_empty() {
                    format!("{label}/Ole10Native.bin")
                } else {
                    format!("{label}/{name}")
                };
                return embedded.send(name, ChildRelation::EmbeddedObject, payload, out);
            }
            None => {
                out.note_partial();
                return Ok(());
            }
        }
    }
    for stream in ["Package", "CONTENTS", "Contents"] {
        let path = format!("{storage}/{stream}");
        if let Some(data) = read_stream(file, &path, BLOB_MAX, out) {
            return embedded.send(
                format!("{label}/{stream}"),
                ChildRelation::EmbeddedObject,
                &data,
                out,
            );
        }
    }
    if let Some(bytes) = whole {
        return embedded.send(
            format!("{label}.ole"),
            ChildRelation::EmbeddedObject,
            bytes,
            out,
        );
    }
    let has_content = file
        .read_storage(storage)
        .map(|entries| {
            entries
                .into_iter()
                .any(|entry| entry.name().chars().next().is_some_and(|ch| ch >= ' '))
        })
        .unwrap_or(false);
    if !has_content {
        return Ok(());
    }
    match rebuild_storage(file, storage, BLOB_MAX) {
        Some(bytes) => embedded.send(
            format!("{label}.ole"),
            ChildRelation::EmbeddedObject,
            &bytes,
            out,
        ),
        None => {
            out.note_partial();
            Ok(())
        }
    }
}

// ---------------------------------------------------------------------------
// 字符串兜底
// ---------------------------------------------------------------------------

/// 字符串兜底（D81 第 5 点：结构读不出时）：从一个流的字节里提取 ASCII（至少 6 个字符）与 UTF-16LE（含中文；至少 6 个
/// 字符，或至少 4 个字符且汉字以常用字为主）的可见字符串，按偏移排序后凑成至多 4 KiB 的 `paragraph` 块
/// （`origin = strings`，`locator.member` 是流名）。返回产出的字符串条数。
pub(super) fn emit_strings<Sink: IrSink, Children: ChildSink>(
    data: &[u8],
    stream: &str,
    out: &mut Emitter<'_, '_, Sink, Children>,
) -> Result<usize, ConnError> {
    let mut found = scan_strings(data);
    found.sort_by_key(|(offset, _)| *offset);
    let mut block = String::new();
    let mut total = 0_usize;
    let count = found.len();
    for (_, text) in found {
        if total >= FALLBACK_TEXT_MAX || out.stopped() {
            out.note_skipped(0);
            break;
        }
        total += text.len();
        // 过长的一条按字符边界切开，一块不超过 4 KiB
        let mut rest = text.as_str();
        while !rest.is_empty() {
            let mut end = rest.len().min(FALLBACK_BLOCK_BYTES);
            while !rest.is_char_boundary(end) {
                end -= 1;
            }
            let (piece, tail) = rest.split_at(end);
            rest = tail;
            if !block.is_empty() && block.len() + piece.len() + 1 > FALLBACK_BLOCK_BYTES {
                flush_strings(&mut block, stream, out)?;
            }
            if !block.is_empty() {
                block.push('\n');
            }
            block.push_str(piece);
        }
    }
    flush_strings(&mut block, stream, out)?;
    Ok(count)
}

fn flush_strings<Sink: IrSink, Children: ChildSink>(
    block: &mut String,
    stream: &str,
    out: &mut Emitter<'_, '_, Sink, Children>,
) -> Result<(), ConnError> {
    if block.is_empty() || out.stopped() {
        block.clear();
        return Ok(());
    }
    let spec = BlockSpec::new(
        BlockKind::Paragraph,
        std::mem::take(block),
        Locator {
            member: Some(stream.to_owned()),
            ..Locator::default()
        },
    )
    .with_origin(TextOrigin::Strings);
    out.emit_block(spec).map(|_| ())
}

/// 扫出全部字符串：`(偏移, 文本)`。
pub(super) fn scan_strings(data: &[u8]) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    // ASCII
    let mut start = 0_usize;
    let mut len = 0_usize;
    for (index, byte) in data.iter().enumerate() {
        if (0x20..=0x7E).contains(byte) || *byte == b'\t' {
            if len == 0 {
                start = index;
            }
            len += 1;
        } else {
            if len >= 6 {
                found.push((
                    start,
                    String::from_utf8_lossy(&data[start..index]).into_owned(),
                ));
            }
            len = 0;
        }
    }
    if len >= 6 {
        found.push((start, String::from_utf8_lossy(&data[start..]).into_owned()));
    }
    // UTF-16LE：两种对齐各扫一遍
    for parity in 0..2 {
        let mut run = Utf16Run::default();
        let mut at = parity;
        while at + 1 < data.len() {
            let unit = u16::from_le_bytes([data[at], data[at + 1]]);
            match utf16_class(unit) {
                Some(class) => run.push(at, unit, class),
                None => run.finish(&mut found),
            }
            at += 2;
        }
        run.finish(&mut found);
    }
    found
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Ascii,
    Ideograph,
    Other,
}

/// 兜底认的 UTF-16 码元：可打印 ASCII 与制表符、CJK 标点与表意文字、全角字符、常用标点。
fn utf16_class(unit: u16) -> Option<Class> {
    match unit {
        0x09 | 0x20..=0x7E => Some(Class::Ascii),
        0x3400..=0x4DBF | 0x4E00..=0x9FFF => Some(Class::Ideograph),
        0x00B7 | 0x2010..=0x2027 | 0x3000..=0x303F | 0xFF01..=0xFF5E => Some(Class::Other),
        _ => None,
    }
}

#[derive(Default)]
struct Utf16Run {
    start: usize,
    units: Vec<u16>,
    ideographs: usize,
    common: usize,
}

impl Utf16Run {
    fn push(&mut self, at: usize, unit: u16, class: Class) {
        if self.units.is_empty() {
            self.start = at;
        }
        self.units.push(unit);
        if class == Class::Ideograph {
            self.ideographs += 1;
            if is_common_hanzi(unit) {
                self.common += 1;
            }
        }
    }

    fn finish(&mut self, found: &mut Vec<(usize, String)>) {
        let count = self.units.len();
        let keep = count >= 6 && (self.ideographs == 0 || self.common * 4 >= self.ideographs * 3)
            || count >= 4 && self.ideographs >= 2 && self.common * 4 >= self.ideographs * 3;
        if keep {
            found.push((self.start, String::from_utf16_lossy(&self.units)));
        }
        self.units.clear();
        self.ideographs = 0;
        self.common = 0;
    }
}

/// 是否 GB2312 里的汉字（一、二级字库）：随机字节组成的“汉字”多半是生僻字，靠它把噪声挡掉大半。字表在首次用到时
/// 把 GB2312 的汉字区（0xB0A1–0xF7FE）整段解码一次得到。
fn is_common_hanzi(unit: u16) -> bool {
    static COMMON: OnceLock<HashSet<u16>> = OnceLock::new();
    COMMON
        .get_or_init(|| {
            let mut raw = Vec::with_capacity(2 * 72 * 94);
            for lead in 0xB0..=0xF7_u8 {
                for trail in 0xA1..=0xFE_u8 {
                    raw.extend_from_slice(&[lead, trail]);
                }
            }
            let mut set: HashSet<u16> = encoding::decode_labeled(&raw, "gbk")
                .map(|decoded| decoded.text.encode_utf16().collect())
                .unwrap_or_default();
            set.remove(&0xFFFD);
            set
        })
        .contains(&unit)
}

/// 测试共用：内存里拼 OLE 复合文档。
#[cfg(test)]
pub(super) mod test_support {
    use std::io::{Cursor, Write};
    use std::path::Path;

    /// 一份复合文档：`(流路径, 内容)`，路径里的存储自动建出。
    pub(crate) fn ole_of(streams: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let mut file = cfb::CompoundFile::create(Cursor::new(Vec::new())).expect("建复合文档");
        for (path, data) in streams {
            let path = Path::new("/").join(path);
            if let Some(parent) = path.parent()
                && parent != Path::new("/")
                && !file.is_storage(parent)
            {
                file.create_storage_all(parent).expect("建存储");
            }
            let mut stream = file.create_stream(&path).expect("建流");
            stream.write_all(data).expect("写流");
        }
        file.flush().expect("flush");
        file.into_inner().into_inner()
    }

    /// 一个属性集流（单节，代码页 1200）：`(属性 ID, 字符串)`。
    pub(crate) fn property_set(fmtid: [u8; 16], values: &[(u32, &str)]) -> Vec<u8> {
        let mut props: Vec<(u32, Vec<u8>)> = vec![(1, {
            let mut value = 2_u32.to_le_bytes().to_vec();
            value.extend_from_slice(&1200_u16.to_le_bytes());
            value.extend_from_slice(&[0, 0]);
            value
        })];
        for (pid, text) in values {
            let mut raw: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
            raw.extend_from_slice(&[0, 0]);
            while !raw.len().is_multiple_of(4) {
                raw.push(0);
            }
            let mut value = 0x1E_u32.to_le_bytes().to_vec();
            value.extend_from_slice(&(raw.len() as u32).to_le_bytes());
            value.extend_from_slice(&raw);
            props.push((*pid, value));
        }
        let header = 8 + 8 * props.len();
        let mut body = Vec::new();
        let mut index = Vec::new();
        for (pid, value) in &props {
            index.extend_from_slice(&pid.to_le_bytes());
            index.extend_from_slice(&((header + body.len()) as u32).to_le_bytes());
            body.extend_from_slice(value);
        }
        let mut section = ((header + body.len()) as u32).to_le_bytes().to_vec();
        section.extend_from_slice(&(props.len() as u32).to_le_bytes());
        section.extend_from_slice(&index);
        section.extend_from_slice(&body);
        let mut stream = vec![0xFE, 0xFF, 0, 0, 0, 0, 0, 0];
        stream.extend_from_slice(&[0; 16]);
        stream.extend_from_slice(&1_u32.to_le_bytes());
        stream.extend_from_slice(&fmtid);
        stream.extend_from_slice(&48_u32.to_le_bytes());
        stream.extend_from_slice(&section);
        stream
    }

    /// 一条 PNG 的 OfficeArt BLIP 记录（单 UID）。
    pub(crate) fn png_blip(png: &[u8]) -> Vec<u8> {
        let mut body = vec![0x11_u8; 16];
        body.push(0xFF);
        body.extend_from_slice(png);
        let mut record = (0x6E0_u16 << 4).to_le_bytes().to_vec();
        record.extend_from_slice(&0xF01E_u16.to_le_bytes());
        record.extend_from_slice(&(body.len() as u32).to_le_bytes());
        record.extend_from_slice(&body);
        record
    }

    /// 一张最小的“PNG”（签名加几个字节；解析器只看签名）。
    pub(crate) fn tiny_png(tag: u8) -> Vec<u8> {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend_from_slice(&[0, 0, 0, 13, b'I', b'H', b'D', b'R', tag, tag, tag]);
        png
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prs_003_fallback_strings_find_utf16_chinese_and_ascii() {
        let mut data = vec![0x01_u8, 0xFF, 0x00];
        data.extend_from_slice(b"admin=P@ssw0rd!");
        data.extend_from_slice(&[0x00, 0x03]);
        data.extend(
            "数据库口令：Kx#2024"
                .encode_utf16()
                .flat_map(u16::to_le_bytes),
        );
        data.extend_from_slice(&[0xFF, 0xFE, 0x01]);
        // 奇数对齐的 UTF-16
        data.extend("内蒙古电力公司".encode_utf16().flat_map(u16::to_le_bytes));
        let texts: Vec<String> = scan_strings(&data)
            .into_iter()
            .map(|(_, text)| text)
            .collect();
        assert!(texts.iter().any(|text| text == "admin=P@ssw0rd!"));
        assert!(texts.iter().any(|text| text == "数据库口令：Kx#2024"));
        assert!(texts.iter().any(|text| text == "内蒙古电力公司"));
    }

    #[test]
    fn prs_003_filetime_formats_as_utc() {
        // 2018-11-26T02:00:00Z
        let seconds: u64 = 1_543_197_600 + 11_644_473_600;
        assert_eq!(
            filetime_rfc3339(seconds * 10_000_000).as_deref(),
            Some("2018-11-26T02:00:00Z")
        );
        assert_eq!(filetime_rfc3339(0), None);
    }

    #[test]
    fn prs_010_ole10_native_payload() {
        let mut data = Vec::new();
        data.extend_from_slice(&0_u32.to_le_bytes());
        data.extend_from_slice(&2_u16.to_le_bytes());
        data.extend_from_slice(b"secret.txt\0");
        data.extend_from_slice(b"C:\\tmp\\secret.txt\0");
        data.extend_from_slice(&[0; 8]);
        data.extend_from_slice(b"C:\\temp\\secret.txt\0");
        data.extend_from_slice(&5_u32.to_le_bytes());
        data.extend_from_slice(b"hello");
        let (name, payload) = ole10_native(&data).expect("包对象");
        assert_eq!(name, "secret.txt");
        assert_eq!(payload, b"hello");
    }
}
