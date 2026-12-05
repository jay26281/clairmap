//! tar 与单文件压缩（gzip、bzip2、xz）：ADR-0036 D61 第 5 点、D62 第 2 点、D64 第 2 点、D65 第 3 点。
//!
//! - tar 自己走 512 字节的头：名字（USTAR 的 `prefix`）、PAX 的 `path` / `linkpath` / `size` / `mtime`、GNU 的长名
//!   （`L` / `K`）、校验和；符号链接与硬链接只列出、不跟随；设备、FIFO 等标 `other`。
//! - `.tgz` / `.tar.gz` / `.tbz2` / `.tar.bz2` / `.txz` / `.tar.xz` 一次展开到底（D65 第 3 点）：gzip / bzip2 / xz
//!   解出的前 512 字节在偏移 257 有 `ustar` 标记（或声明扩展名是 tar 系列）就按 tar 走，成员直接是压缩包的子文件，
//!   不另存中间的 `.tar`。
//! - 其余单文件压缩回传一个子文件：名称取 gzip 头里的原文件名（RFC 1952 的 FNAME，不可信，按 D64 的后三步解码）；
//!   bzip2 / xz 与没有 FNAME 的 gzip 叫 `data`——worker 只拿得到声明的扩展名（`gz`、`bz2`、`xz`），推不出外层文件名。
//! - 单文件压缩的“压缩后字节”就是输入长度：解码超过 64 MiB 且超过它的 1,000 倍是炸弹（D62 第 2 点）。

use std::io::{self, Read, Seek, SeekFrom};

use clairmap_contracts::ir::{MemberEntry, QualityFlag};
use clairmap_contracts::worker::{DoneStats, DoneStatus};

use super::super::ParserContext;
use super::super::input::{BlockSource, SeekableInput};
use super::codec::is_bomb;
use super::codec::{self, BombGuard};
use super::name;
use super::{ArchiveFormat, Emit, Member, Parsed, parsed};

/// tar 系列的内部错误：I/O（含配额）与会话层错误分开，前者按截断 / 失败处理，后者原样交给调用方。
enum TarError {
    /// I/O 错误（含配额用尽）：错误本身不保留，不进任何输出。
    Io,
    Conn(crate::frame::ConnError),
}

impl From<io::Error> for TarError {
    fn from(_: io::Error) -> Self {
        TarError::Io
    }
}

impl From<crate::frame::ConnError> for TarError {
    fn from(error: crate::frame::ConnError) -> Self {
        TarError::Conn(error)
    }
}

/// tar 的块大小。
const BLOCK: usize = 512;

/// 元数据的长度上限（PAX 头、GNU 长名）：超过的只取前这么多，其余跳过（标 `partial_failure`）。
const META_MAX: usize = 1024 * 1024;

/// tar 头的解析结果。
struct TarHeader {
    name: Vec<u8>,
    prefix: Vec<u8>,
    typeflag: u8,
    size: u64,
    mtime: Option<i64>,
    ustar: bool,
}

/// PAX 覆盖的字段（`x` 只作用于下一个条目，`g` 作用于全部后续条目）。
#[derive(Default, Clone)]
struct Pax {
    path: Option<Vec<u8>>,
    linkpath: Option<Vec<u8>>,
    size: Option<u64>,
    mtime: Option<i64>,
}

/// 解析一个裸 tar。见模块说明。
pub(crate) fn parse_tar<S, Sink, Children>(
    source: &mut SeekableInput<S>,
    emit: &mut Emit<'_, '_, Sink, Children>,
) -> Result<Parsed, crate::frame::ConnError>
where
    S: BlockSource,
    Sink: crate::frame::IrSink,
    Children: super::super::emit::ChildSink,
{
    if source.seek(SeekFrom::Start(0)).is_err() {
        return Ok(failed_parse(source));
    }
    match walk_tar(source, emit) {
        Ok((status, quality)) => Ok(parsed(
            status,
            quality,
            super::ArchiveReport::default(),
            DoneStats::default(),
        )),
        Err(TarError::Conn(error)) => Err(error),
        Err(TarError::Io) => Ok(failed_parse(source)),
    }
}

/// 读取出错时的结果：配额用尽按“读到末尾”处理（标 `truncated`，任务照常结束），其余是失败。
fn failed_parse<S: BlockSource>(source: &SeekableInput<S>) -> Parsed {
    if source.quota_exhausted() {
        parsed(
            DoneStatus::Ok,
            vec![QualityFlag::Truncated],
            super::ArchiveReport::default(),
            DoneStats::default(),
        )
    } else {
        parsed(
            DoneStatus::Failed,
            Vec::new(),
            super::ArchiveReport::default(),
            DoneStats::default(),
        )
    }
}

/// 解析 gzip / bzip2 / xz：tar 系列一次展开到底，否则回传一个子文件。
pub(crate) fn parse_compressed<S, Sink, Children>(
    source: &mut SeekableInput<S>,
    format: ArchiveFormat,
    emit: &mut Emit<'_, '_, Sink, Children>,
    context: &ParserContext<'_>,
) -> Result<Parsed, crate::frame::ConnError>
where
    S: BlockSource,
    Sink: crate::frame::IrSink,
    Children: super::super::emit::ChildSink,
{
    let hint = context.task.format_hint.as_deref();
    let tar_hint = matches!(hint, Some("tgz" | "taz" | "tbz" | "tbz2" | "txz" | "tar"));
    // 先看解压后的前 512 字节里有没有 USTAR 标记（D65 第 3 点）。
    let (head, filled) = match with_decoder(source, format, |reader| {
        let mut head = [0_u8; BLOCK];
        let filled = codec::read_upto(reader, &mut head)?;
        Ok((head, filled))
    }) {
        Ok(result) => result,
        Err(TarError::Conn(error)) => return Err(error),
        Err(TarError::Io) => return Ok(failed_parse(source)),
    };
    let looks_tar = filled >= 263 && &head[257..262] == b"ustar";
    if tar_hint || looks_tar {
        return match with_decoder(source, format, |mut reader| walk_tar(&mut reader, emit)) {
            Ok((status, quality)) => Ok(parsed(
                status,
                quality,
                super::ArchiveReport::default(),
                DoneStats::default(),
            )),
            Err(TarError::Conn(error)) => Err(error),
            Err(TarError::Io) => Ok(failed_parse(source)),
        };
    }
    match single_file(source, format, emit) {
        Ok(parsed) => Ok(parsed),
        Err(TarError::Conn(error)) => Err(error),
        Err(TarError::Io) => Ok(failed_parse(source)),
    }
}

/// 在一个新构造的解码器上跑 `f`（每次都从头解压，`source` 自动回到起点）。
fn with_decoder<S, T>(
    source: &mut SeekableInput<S>,
    format: ArchiveFormat,
    f: impl FnOnce(&mut dyn Read) -> Result<T, TarError>,
) -> Result<T, TarError>
where
    S: BlockSource,
{
    source.seek(SeekFrom::Start(0))?;
    match format {
        ArchiveFormat::Gzip => {
            let mut decoder = flate2::read::MultiGzDecoder::new(&mut *source);
            f(&mut decoder)
        }
        ArchiveFormat::Bzip2 => {
            let mut decoder = bzip2::read::MultiBzDecoder::new(&mut *source);
            f(&mut decoder)
        }
        ArchiveFormat::Xz => {
            let mut decoder = lzma_rust2::XzReader::new_mem_limit(
                &mut *source,
                true,
                codec::DECODER_MEMORY_LIMIT_KB,
            );
            f(&mut decoder)
        }
        _ => Err(TarError::Io),
    }
}

/// 单文件压缩：解一遍计数（判炸弹），再解一遍发出。
fn single_file<S, Sink, Children>(
    source: &mut SeekableInput<S>,
    format: ArchiveFormat,
    emit: &mut Emit<'_, '_, Sink, Children>,
) -> Result<Parsed, TarError>
where
    S: BlockSource,
    Sink: crate::frame::IrSink,
    Children: super::super::emit::ChildSink,
{
    let packed = source.len();
    let (count, bomb) = with_decoder(source, format, |reader| {
        let mut guard = BombGuard::new(packed);
        let result = codec::drain(reader, &mut guard, None)?;
        Ok((guard.decoded(), result))
    })?;
    if bomb || is_bomb(count, packed) {
        // 炸弹（D62 第 2 点）：整份以 `archive_limit` 结束，核心记原因 `archive_limit`。
        return Ok(parsed(
            DoneStatus::ArchiveLimit,
            Vec::new(),
            super::ArchiveReport::default(),
            DoneStats::default(),
        ));
    }
    let name = file_name(source, format)?;
    // 名字解码的规则与 ZIP 的后三步相同（D64 第 1 点）。`data` 没有原始字节。
    let decoded = name::decode_fallback(&name);
    let member = Member::file(decoded, count, packed);
    if emit.can_send(count) {
        with_decoder(source, format, |reader| {
            let mut data = Take {
                reader,
                remaining: count,
            };
            emit.child(&member, count, &mut data)?;
            Ok(())
        })?;
    } else {
        emit.child_omitted(&member, count)?;
    }
    Ok(parsed(
        DoneStatus::Ok,
        Vec::new(),
        super::ArchiveReport::default(),
        DoneStats::default(),
    ))
}

/// 单文件压缩的子文件名：gzip 的 FNAME；bzip2 / xz 或没有 FNAME 时叫 `data`。
fn file_name<S: BlockSource>(
    source: &mut SeekableInput<S>,
    format: ArchiveFormat,
) -> io::Result<Vec<u8>> {
    if format != ArchiveFormat::Gzip {
        return Ok(b"data".to_vec());
    }
    source.seek(SeekFrom::Start(0))?;
    let decoder = flate2::read::MultiGzDecoder::new(&mut *source);
    Ok(decoder
        .header()
        .and_then(|header| header.filename())
        .map(<[u8]>::to_vec)
        .unwrap_or_else(|| b"data".to_vec()))
}

/// 限定长度的读取器（把成员的字节恰好交给子文件发射器）。
struct Take<'a> {
    reader: &'a mut dyn Read,
    remaining: u64,
}

impl Read for Take<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.remaining == 0 || out.is_empty() {
            return Ok(0);
        }
        let want = out
            .len()
            .min(usize::try_from(self.remaining).unwrap_or(usize::MAX));
        let read = self.reader.read(&mut out[..want])?;
        if read == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "member ended early",
            ));
        }
        self.remaining -= read as u64;
        Ok(read)
    }
}

/// 走完一个 tar 流。返回状态与质量标记。
fn walk_tar<R: Read, Sink, Children>(
    reader: &mut R,
    emit: &mut Emit<'_, '_, Sink, Children>,
) -> Result<(DoneStatus, Vec<QualityFlag>), TarError>
where
    Sink: crate::frame::IrSink,
    Children: super::super::emit::ChildSink,
{
    let mut global = Pax::default();
    let mut next = Pax::default();
    let mut longname: Option<Vec<u8>> = None;
    let mut longlink: Option<Vec<u8>> = None;
    let mut first = true;
    let mut partial = false;
    let mut truncated = false;
    let mut zero_blocks = 0;
    while let Some(block) = read_block(reader)? {
        if block.iter().all(|byte| *byte == 0) {
            zero_blocks += 1;
            if zero_blocks >= 2 {
                break;
            }
            continue;
        }
        zero_blocks = 0;
        let Some(header) = parse_header(&block) else {
            if first {
                return Ok((DoneStatus::Failed, Vec::new()));
            }
            // 中途的“头”对不上校验和：数据可能已损坏，停在能读到的位置。
            partial = true;
            truncated = true;
            break;
        };
        first = false;
        // 元数据头：读取内容、更新覆盖字段，不产生成员。
        match header.typeflag {
            b'x' | b'g' => {
                let data = read_meta(reader, header.size)?;
                let parsed = parse_pax(&data);
                if header.typeflag == b'g' {
                    merge_pax(&mut global, &parsed);
                } else {
                    merge_pax(&mut next, &parsed);
                }
                continue;
            }
            b'L' => {
                longname = Some(read_meta(reader, header.size)?);
                continue;
            }
            b'K' => {
                longlink = Some(read_meta(reader, header.size)?);
                continue;
            }
            b'V' => {
                // 卷标不是成员。
                skip_data(reader, header.size)?;
                continue;
            }
            _ => {}
        }

        let effective = Effective {
            name: effective_name(&header, &global, &next, longname.as_deref()),
            size: next.size.or(global.size).unwrap_or(header.size),
            mtime: next.mtime.or(global.mtime).or(header.mtime),
            typeflag: header.typeflag,
        };
        longname = None;
        longlink = None;
        next = Pax::default();

        let entry = match effective.typeflag {
            b'0' | 0 | b'7' => MemberEntry::File,
            b'5' => MemberEntry::Dir,
            b'1' | b'2' => MemberEntry::Link,
            _ => MemberEntry::Other,
        };
        let mut member = match entry {
            MemberEntry::File => Member::file(effective.name, effective.size, effective.size),
            MemberEntry::Dir => Member::dir(effective.name),
            MemberEntry::Link => Member::link(effective.name),
            MemberEntry::Other => Member::other(effective.name),
        };
        member.modified = effective.mtime;
        if emit.member(&member)?.is_none() {
            truncated = true;
            break;
        }
        // 稀疏文件（`S`）的数据布局与 `size` 不同，无法安全跳过：列出后停止。
        if effective.typeflag == b'S' {
            partial = true;
            break;
        }
        if entry != MemberEntry::File {
            skip_data(reader, effective.size)?;
            continue;
        }
        if effective.size == 0 {
            if emit.can_send(0) {
                emit.child(&member, 0, &mut io::empty())?;
            } else {
                emit.child_omitted(&member, 0)?;
                truncated = true;
            }
            continue;
        }
        if emit.can_send(effective.size) {
            let mut data = Take {
                reader,
                remaining: effective.size,
            };
            emit.child(&member, effective.size, &mut data)?;
        } else {
            emit.child_omitted(&member, effective.size)?;
            truncated = true;
            skip_data(reader, effective.size)?;
        }
        skip_padding(reader, effective.size)?;
    }
    let mut quality = Vec::new();
    if partial {
        quality.push(QualityFlag::PartialFailure);
    }
    if truncated {
        quality.push(QualityFlag::Truncated);
    }
    let _ = longlink;
    Ok((DoneStatus::Ok, quality))
}

/// 一个条目的有效字段（头 + PAX / GNU 覆盖）。
struct Effective {
    name: name::DecodedName,
    size: u64,
    mtime: Option<i64>,
    typeflag: u8,
}

/// 条目的名字：GNU 长名 → PAX 的 `path` → USTAR 的 prefix + name。
fn effective_name(
    header: &TarHeader,
    global: &Pax,
    next: &Pax,
    longname: Option<&[u8]>,
) -> name::DecodedName {
    if let Some(long) = longname {
        return name::decode_fallback(long);
    }
    if let Some(path) = next.path.as_deref().or(global.path.as_deref()) {
        return name::decode_declared_utf8(path);
    }
    let mut raw = Vec::new();
    if header.ustar && !header.prefix.is_empty() {
        raw.extend_from_slice(&header.prefix);
        raw.push(b'/');
    }
    raw.extend_from_slice(&header.name);
    name::decode_fallback(&raw)
}

/// 读一个 512 字节块；干净的 EOF 是 `None`，读了一半是错误。
fn read_block<R: Read>(reader: &mut R) -> io::Result<Option<[u8; BLOCK]>> {
    let mut block = [0_u8; BLOCK];
    let read = codec::read_upto(reader, &mut block)?;
    match read {
        0 => Ok(None),
        BLOCK => Ok(Some(block)),
        _ => Err(io::Error::new(
            io::ErrorKind::UnexpectedEof,
            "short tar block",
        )),
    }
}

/// 解析一个 tar 头；校验和对不上时为 `None`。
fn parse_header(block: &[u8; BLOCK]) -> Option<TarHeader> {
    let stored = parse_octal(&block[148..156])?;
    let mut sum = 0_u64;
    let mut signed = 0_i64;
    for (index, byte) in block.iter().enumerate() {
        let value = if (148..156).contains(&index) {
            b' '
        } else {
            *byte
        };
        sum += u64::from(value);
        signed += i64::from(value as i8);
    }
    if u64::from(stored) != sum && i64::from(stored) != signed {
        return None;
    }
    let magic = &block[257..263];
    Some(TarHeader {
        name: trim(&block[0..100]),
        prefix: trim(&block[345..500]),
        typeflag: block[156],
        size: parse_number(&block[124..136])?,
        mtime: parse_number(&block[136..148]).and_then(|seconds| {
            i64::try_from(seconds)
                .ok()
                .map(|seconds| seconds.saturating_mul(1000))
        }),
        ustar: magic == b"ustar\0" || &block[257..265] == b"ustar  \0",
    })
}

/// 字段的 NUL 之前部分。
fn trim(field: &[u8]) -> Vec<u8> {
    let end = field
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(field.len());
    field[..end].to_vec()
}

/// 八进制（或 GNU base-256）数值字段。
fn parse_number(field: &[u8]) -> Option<u64> {
    if field.first().is_some_and(|first| first & 0x80 != 0) {
        // GNU base-256：首字节的高位是标记，其余 7 字节大端；负数不接受。
        if field[0] != 0x80 {
            return None;
        }
        let mut value = 0_u64;
        for byte in &field[1..] {
            value = value.checked_mul(256)?.checked_add(u64::from(*byte))?;
        }
        return Some(value);
    }
    parse_octal(field).map(u64::from)
}

/// 八进制字段（前面的空格、后面的 NUL / 空格）。
fn parse_octal(field: &[u8]) -> Option<u32> {
    let text = std::str::from_utf8(field).ok()?;
    let text = text.trim_matches(|ch: char| ch == ' ' || ch == '\0');
    if text.is_empty() {
        return Some(0);
    }
    if !text.bytes().all(|byte| (b'0'..=b'7').contains(&byte)) {
        return None;
    }
    u32::from_str_radix(text, 8).ok()
}

/// 读元数据头（PAX / GNU 长名）的内容，至多 [`META_MAX`] 字节（多出的跳过）。
fn read_meta<R: Read>(reader: &mut R, size: u64) -> io::Result<Vec<u8>> {
    let take = usize::try_from(size.min(META_MAX as u64)).unwrap_or(META_MAX);
    let mut data = vec![0_u8; take];
    if take > 0 {
        reader.read_exact(&mut data)?;
    }
    let extra = size.saturating_sub(take as u64);
    if extra > 0 {
        skip_exact(reader, extra)?;
    }
    skip_padding(reader, size)?;
    Ok(data)
}

/// 跳过 `size` 字节与末尾的 512 对齐填充。
fn skip_data<R: Read>(reader: &mut R, size: u64) -> io::Result<()> {
    skip_exact(reader, size)?;
    skip_padding(reader, size)
}

fn skip_padding<R: Read>(reader: &mut R, size: u64) -> io::Result<()> {
    let padding = (BLOCK - usize::try_from(size % BLOCK as u64).unwrap_or(0)) % BLOCK;
    if padding > 0 {
        skip_exact(reader, padding as u64)?;
    }
    Ok(())
}

fn skip_exact<R: Read>(reader: &mut R, mut bytes: u64) -> io::Result<()> {
    let mut buf = [0_u8; 8192];
    while bytes > 0 {
        let want = usize::try_from(bytes.min(buf.len() as u64)).unwrap_or(buf.len());
        let read = codec::read_upto(reader, &mut buf[..want])?;
        if read == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "tar data ended early",
            ));
        }
        bytes -= read as u64;
    }
    Ok(())
}

/// 解析 PAX 内容：`"<长度> <键>=<值>\n"` 的记录。只认 `path`、`linkpath`、`size`、`mtime`。
fn parse_pax(data: &[u8]) -> Pax {
    let mut pax = Pax::default();
    let mut rest = data;
    while !rest.is_empty() {
        let Some(space) = rest.iter().position(|byte| *byte == b' ') else {
            break;
        };
        let Some(length) = std::str::from_utf8(&rest[..space])
            .ok()
            .and_then(|text| text.parse::<usize>().ok())
        else {
            break;
        };
        if length <= space || length > rest.len() {
            break;
        }
        let record = &rest[space + 1..length];
        rest = &rest[length..];
        let record = record.strip_suffix(b"\n").unwrap_or(record);
        let Some(equals) = record.iter().position(|byte| *byte == b'=') else {
            continue;
        };
        let key = &record[..equals];
        let value = &record[equals + 1..];
        match key {
            b"path" => pax.path = Some(value.to_vec()),
            b"linkpath" => pax.linkpath = Some(value.to_vec()),
            b"size" => {
                pax.size = std::str::from_utf8(value)
                    .ok()
                    .and_then(|text| text.trim().parse::<u64>().ok());
            }
            b"mtime" => {
                pax.mtime = std::str::from_utf8(value).ok().and_then(|text| {
                    let integer = text.split('.').next()?;
                    integer
                        .parse::<i64>()
                        .ok()
                        .map(|seconds| seconds.saturating_mul(1000))
                });
            }
            _ => {}
        }
    }
    pax
}

fn merge_pax(target: &mut Pax, source: &Pax) {
    if source.path.is_some() {
        target.path.clone_from(&source.path);
    }
    if source.linkpath.is_some() {
        target.linkpath.clone_from(&source.linkpath);
    }
    if source.size.is_some() {
        target.size = source.size;
    }
    if source.mtime.is_some() {
        target.mtime = source.mtime;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // REQ: ING-010（tar 头的数值字段：八进制与 GNU base-256）
    #[test]
    fn ing_010_tar_numeric_fields() {
        assert_eq!(parse_octal(b"0000644\0"), Some(0o644));
        assert_eq!(parse_octal(b"   1234 "), Some(0o1234));
        assert_eq!(parse_octal(b"\0\0\0\0\0\0\0\0"), Some(0));
        assert_eq!(parse_octal(b"9999999\0"), None);
        let mut base256 = [0_u8; 12];
        base256[0] = 0x80;
        base256[11] = 5;
        assert_eq!(parse_number(&base256), Some(5));
    }

    // REQ: ING-010（PAX 记录的解析与 mtime 毫秒）
    #[test]
    fn ing_010_pax_records() {
        let data = b"18 path=a/b c.txt\n9 size=7\n20 mtime=1700000000\n";
        let pax = parse_pax(data);
        assert_eq!(pax.path.as_deref(), Some(&b"a/b c.txt"[..]));
        assert_eq!(pax.size, Some(7));
        assert_eq!(pax.mtime, Some(1_700_000_000_000));
        // 坏记录不 panic、不越界
        assert!(parse_pax(b"99 x=y\n").path.is_none());
        assert!(parse_pax(b"garbage").path.is_none());
    }
}
