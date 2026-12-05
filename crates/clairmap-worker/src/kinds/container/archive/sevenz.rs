//! 7z（ADR-0036 D61 第 5 点、D62 第 2 点、D63 第 1、2 点、D64 第 2 点、D65 第 1、2、5 点）。
//!
//! 读取与解密用 `sevenz-rust2` 0.27（`aes256`、`bzip2`、`ppmd`；不开 zstd / brotli / lz4，免得带进 C 库）。
//! 库负责头部（含 `kEncodedHeader` 与加密头）、文件夹 coder 链、LZMA/LZMA2/BZip2/PPMd/Delta/BCJ/AES-256-CBC
//! 的解码、子流长度与 CRC 校验、以及按声明长度截断输出；本文件负责库不做或不能替我们决定的部分：
//!
//! - **成员名**（D64 第 2 点）：7z 原生是 UTF-16LE。库解出 `String`，这里按 UTF-16LE 重新编码出无损字节，
//!   作为 `name_raw` 与 `utf-16` 编码标记交给子文件引用（[`name::decode_utf16le`]）。
//! - **分卷**（D65 第 5 点）：只有第一卷的签名头，下一个头在别的卷里。库会拒绝；这里先用 32 字节签名头核对
//!   “下一个头的偏移 + 长度”是否落在本卷内，不在就按分卷结束（`partial_failure` + 分卷标志）。
//! - **炸弹特征**（D62 第 2 点）：按成员声明长度与所在文件夹的声明解压总量判 64 MiB 且 1,000 倍；解码时再用
//!   [`BombGuard`] 兜底。库会限制输出不超过声明长度（多出即报错），所以解码不会无限增长。
//! - **调用前的上限**：头部解析的缓冲与解码字典都传给库 512 MiB 内存上限（[`codec::DECODER_MEMORY_LIMIT_KB`]），
//!   头部本身的声明长度另外限到 64 MiB（[`MAX_HEADER_BYTES`]）；条目数超过 [`MAX_ENTRIES`] 时不回传子文件。
//! - **口令不对与数据坏**（D63 第 2 点）：头部加密时，只有解开头部的那一个候选算确认；内容加密时先用头部或前一个
//!   文件夹验证过的口令，都没有时逐个试候选。已确认的口令仍解不开是数据坏（`failed`）；没有确认过则是等口令
//!   （`password_required`，部分加密的容器照常展开未加密的文件夹）。
//! - **两遍读**：每个文件夹先完整解码验证（长度、CRC、炸弹），验证过再解第二遍、把子流交给子文件发射器。

use std::io::{self, Read, Seek, SeekFrom};

use clairmap_contracts::ir::{MemberEntry, QualityFlag};
use clairmap_contracts::worker::{DoneStats, DoneStatus};
use sevenz_rust2::{Archive, ArchiveEntry, BlockDecoder, Error, Password};

use super::super::ParserContext;
use super::super::input::{BlockSource, QuotaFlag, SeekableInput};
use super::codec::{self, BombGuard, is_bomb};
use super::name::{self, DecodedName};
use super::{ArchiveReport, Emit, Member, Parsed, Verdict, parsed};

/// 7z 的签名头长度。
const SIGNATURE_HEADER: u64 = 32;
/// 7z 的魔数。
const SIGNATURE: [u8; 6] = [0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C];
/// 下一个头（编码头的压缩形式）的大小上限。
const MAX_HEADER_BYTES: u64 = 64 * 1024 * 1024;
/// 头部解析的内存上限（KiB）：解码后的头与头里的字典不超过它。
const HEADER_MEMORY_LIMIT_KB: usize = 64 * 1024;
/// 条目数的硬上限：超过时不回传子文件（只按上限列出）。
const MAX_ENTRIES: usize = 1_000_000;

/// 解析一个 7z。见模块说明。
pub(crate) fn parse<S, Sink, Children>(
    source: &mut SeekableInput<S>,
    emit: &mut Emit<'_, '_, Sink, Children>,
    context: &ParserContext<'_>,
) -> Result<Parsed, crate::frame::ConnError>
where
    S: BlockSource,
    Sink: crate::frame::IrSink,
    Children: super::super::emit::ChildSink,
{
    match parse_inner(source, emit, context) {
        Ok(parsed) => Ok(parsed),
        Err(ReadError::Conn(error)) => Err(error),
        Err(ReadError::Quota) => Ok(parsed(
            DoneStatus::Ok,
            vec![QualityFlag::Truncated],
            ArchiveReport::default(),
            DoneStats::default(),
        )),
        Err(ReadError::Corrupt) => Ok(parsed(
            DoneStatus::Failed,
            Vec::new(),
            ArchiveReport::default(),
            DoneStats::default(),
        )),
    }
}

fn parse_inner<S, Sink, Children>(
    source: &mut SeekableInput<S>,
    emit: &mut Emit<'_, '_, Sink, Children>,
    context: &ParserContext<'_>,
) -> Result<Parsed, ReadError>
where
    S: BlockSource,
    Sink: crate::frame::IrSink,
    Children: super::super::emit::ChildSink,
{
    let quota = source.quota_handle();
    let signature = check_signature(source, &quota)?;
    if signature.multipart {
        // 下一个头在别的卷里：本卷连成员名都没有。分卷压缩包（D65 第 5 点）：只列出了本卷。
        return Ok(parsed(
            DoneStatus::Ok,
            vec![QualityFlag::MultiVolume],
            ArchiveReport::default(),
            DoneStats::default(),
        ));
    }

    let opened = open_archive(source, context, &quota)?;
    let (archive, mut working) = match opened {
        Opened::Archive { archive, password } => (*archive, password),
        Opened::NeedsPassword => {
            return Ok(parsed(
                DoneStatus::PasswordRequired,
                vec![QualityFlag::PasswordRequired],
                ArchiveReport::default(),
                DoneStats::default(),
            ));
        }
        Opened::Unsupported => {
            return Ok(parsed(
                DoneStatus::Failed,
                Vec::new(),
                ArchiveReport::default(),
                DoneStats::default(),
            ));
        }
    };

    let expand = archive.files.len() <= MAX_ENTRIES;
    let mut truncated = !expand;
    if declared_bomb(&archive) {
        return Ok(bomb_result());
    }

    // 成员块：先按头里的顺序全部列出（目录、反条目、空文件也列）。
    let listed = archive.files.len().min(MAX_ENTRIES);
    for index in 0..listed {
        let member = member_of(&archive, index, &archive.files[index]);
        if emit.member(&member)?.is_none() {
            truncated = true;
            break;
        }
    }

    let mut verdict = Verdict::new();
    let block_encrypted = encryption_by_block(&archive);
    let mut sent_empty = vec![false; archive.files.len()];

    if expand {
        for block in 0..archive.blocks.len() {
            let encrypted = block_encrypted.get(block).copied().unwrap_or(false);
            let candidates = candidates_for(encrypted, working.as_ref(), context);
            if encrypted && candidates.is_empty() {
                verdict.need_password = true;
                continue;
            }
            let mut solved = None;
            for candidate in &candidates {
                let password = match candidate {
                    Some((_, password)) => Password::from(password.as_str()),
                    None => Password::empty(),
                };
                let confirmed = matches!(
                    (candidate, working.as_ref()),
                    (Some((candidate, _)), Some((known, _))) if candidate == known
                );
                match verify_block(
                    &mut *source,
                    &archive,
                    block,
                    &password,
                    encrypted,
                    confirmed,
                    &quota,
                ) {
                    Ok(()) => {
                        let password = password.clone();
                        solved = Some((candidate.clone(), password));
                        break;
                    }
                    Err(BlockFailure::Bomb) => {
                        verdict.bomb = true;
                        break;
                    }
                    Err(BlockFailure::Quota) => {
                        verdict.quota = true;
                        break;
                    }
                    Err(BlockFailure::Unsupported) => {
                        verdict.unsupported = true;
                        break;
                    }
                    Err(BlockFailure::BadData) => {
                        if confirmed {
                            verdict.data_failure = true;
                        }
                    }
                    Err(BlockFailure::Corrupt) => {
                        if !encrypted {
                            verdict.corrupt = true;
                        }
                    }
                    Err(BlockFailure::WrongPassword) => {}
                }
            }
            if verdict.bomb || verdict.quota {
                break;
            }
            let Some((candidate, password)) = solved else {
                if encrypted {
                    if working.is_some() {
                        // 已知可用的口令仍解不开：数据坏（D63 第 2 点）。
                        verdict.data_failure = true;
                    } else {
                        verdict.need_password = true;
                    }
                }
                continue;
            };
            if let Some(candidate) = &candidate {
                working = Some(candidate.clone());
            }
            send_block(
                &mut *source,
                &archive,
                block,
                &password,
                &mut sent_empty,
                emit,
                &quota,
            )?;
        }

        // 没有压缩块的条目：空文件、目录、反条目。空文件照常回传 0 字节。
        for (index, file) in archive.files.iter().enumerate().take(listed) {
            if sent_empty[index] || file.has_stream || file.is_directory || file.is_anti_item {
                continue;
            }
            let member = member_of(&archive, index, file);
            if !emit.can_send(0) {
                emit.child_omitted(&member, 0)?;
                continue;
            }
            emit.child(&member, 0, &mut io::empty())?;
        }
    }

    if verdict.bomb {
        return Ok(bomb_result());
    }
    if verdict.quota {
        truncated = true;
    }
    let mut quality = verdict.quality();
    if truncated {
        super::push_flag(&mut quality, QualityFlag::Truncated);
    }
    let mut report = verdict.report();
    report.password_index = working.as_ref().map(|(index, _)| *index);
    Ok(parsed(
        verdict.status(),
        quality,
        report,
        DoneStats::default(),
    ))
}

/// 炸弹：整份容器以 `archive_limit` 结束（D62 第 2 点），核心记原因 `archive_limit`。
fn bomb_result() -> Parsed {
    parsed(
        DoneStatus::ArchiveLimit,
        Vec::new(),
        ArchiveReport::default(),
        DoneStats::default(),
    )
}

/// 打开的结果。
enum Opened {
    Archive {
        archive: Box<Archive>,
        /// 头部加密时解开它的候选（下标与口令文本）。
        password: Option<(u32, String)>,
    },
    /// 头部加密、没有可用口令。
    NeedsPassword,
    /// 头部里有本版不支持的结构。
    Unsupported,
}

/// 签名头预检：魔数、起始头 CRC、下一个头的位置与长度。位置越界就是分卷的第一卷。
struct Signature {
    multipart: bool,
}

fn check_signature<S: BlockSource>(
    source: &mut SeekableInput<S>,
    quota: &QuotaFlag,
) -> Result<Signature, ReadError> {
    let len = source.len();
    if len < SIGNATURE_HEADER {
        return Err(ReadError::Corrupt);
    }
    source
        .seek(SeekFrom::Start(0))
        .map_err(|_| read_error(quota))?;
    let mut header = [0_u8; SIGNATURE_HEADER as usize];
    source
        .read_exact(&mut header)
        .map_err(|_| read_error(quota))?;
    if header[..6] != SIGNATURE {
        return Err(ReadError::Corrupt);
    }
    let start_crc = u32_at(&header, 8).unwrap_or(0);
    if name::crc32(&header[12..32]) != start_crc {
        return Err(ReadError::Corrupt);
    }
    let next_offset = u64_at(&header, 12).unwrap_or(0);
    let next_size = u64_at(&header, 20).unwrap_or(0);
    if next_size > MAX_HEADER_BYTES {
        return Err(ReadError::Corrupt);
    }
    let end = SIGNATURE_HEADER
        .checked_add(next_offset)
        .and_then(|position| position.checked_add(next_size))
        .ok_or(ReadError::Corrupt)?;
    if end > len {
        return Ok(Signature { multipart: true });
    }
    Ok(Signature { multipart: false })
}

/// 解析头部。先空口令；失败是头部加密时逐个试候选。头部的大小与字典受 [`HEADER_MEMORY_LIMIT_KB`] 限制。
fn open_archive<S: BlockSource>(
    source: &mut SeekableInput<S>,
    context: &ParserContext<'_>,
    quota: &QuotaFlag,
) -> Result<Opened, ReadError> {
    match read_archive(source, &Password::empty(), quota) {
        Ok(archive) => {
            return Ok(Opened::Archive {
                archive: Box::new(archive),
                password: None,
            });
        }
        Err(OpenError::NeedsPassword) => {}
        Err(OpenError::Quota) => return Err(ReadError::Quota),
        Err(OpenError::Fatal) => return Ok(Opened::Unsupported),
    }

    for (index, password) in context.passwords.iter() {
        match read_archive(source, &Password::from(password), quota) {
            Ok(archive) => {
                return Ok(Opened::Archive {
                    archive: Box::new(archive),
                    password: Some((index, password.to_owned())),
                });
            }
            Err(OpenError::NeedsPassword) => {}
            Err(OpenError::Quota) => return Err(ReadError::Quota),
            // 头部加密时口令不对表现为解码头失败；继续试下一个候选。
            Err(OpenError::Fatal) => {}
        }
    }
    Ok(Opened::NeedsPassword)
}

/// 读头部失败的两类：还要口令（或口令不对）与结构上打不开。
enum OpenError {
    NeedsPassword,
    Quota,
    Fatal,
}

fn read_archive<S: BlockSource>(
    source: &mut SeekableInput<S>,
    password: &Password,
    quota: &QuotaFlag,
) -> Result<Archive, OpenError> {
    match Archive::read_with_memory_limit(&mut *source, password, HEADER_MEMORY_LIMIT_KB) {
        Ok(archive) => Ok(archive),
        Err(error) => {
            if quota.get() {
                return Err(OpenError::Quota);
            }
            match &error {
                Error::PasswordRequired | Error::MaybeBadPassword(_) => {
                    Err(OpenError::NeedsPassword)
                }
                // 头部加密时，口令不对也可能表现为解出的头 CRC 不符或结构错误；都当作“这个候选不对”。
                Error::ChecksumVerificationFailed
                | Error::NextHeaderCrcMismatch
                | Error::BadTerminatedHeader(_)
                | Error::BadTerminatedStreamsInfo(_)
                | Error::BadTerminatedUnpackInfo
                | Error::BadTerminatedPackInfo(_)
                | Error::BadTerminatedSubStreamsInfo
                | Error::Other(_) => {
                    if password.is_empty() {
                        Err(OpenError::Fatal)
                    } else {
                        Err(OpenError::NeedsPassword)
                    }
                }
                // 结构性的错误：换口令也没用。
                Error::BadSignature(_)
                | Error::UnsupportedVersion { .. }
                | Error::ExternalUnsupported
                | Error::UnsupportedCompressionMethod(_)
                | Error::Unsupported(_)
                | Error::MaxMemLimited { .. }
                | Error::EntryLimitExceeded { .. }
                | Error::TotalSizeLimitExceeded { .. }
                | Error::FileNotFound
                | Error::FileOpen(_, _)
                | Error::Io(_, _) => Err(OpenError::Fatal),
            }
        }
    }
}

/// 每个压缩块是否加密（同一块里的条目共用）。
fn encryption_by_block(archive: &Archive) -> Vec<bool> {
    let mut encrypted = vec![false; archive.blocks.len()];
    for (index, file) in archive.files.iter().enumerate() {
        if !file.has_stream {
            continue;
        }
        if let Some(block) = archive
            .stream_map
            .file_block_index
            .get(index)
            .copied()
            .flatten()
            && let Some(slot) = encrypted.get_mut(block)
        {
            *slot = archive.is_file_encrypted(index);
        }
    }
    encrypted
}

/// 一个块的候选口令：未加密时只有 `None`；加密时先用已知可用的，再按顺序试其余候选。
fn candidates_for(
    encrypted: bool,
    working: Option<&(u32, String)>,
    context: &ParserContext<'_>,
) -> Vec<Option<(u32, String)>> {
    if !encrypted {
        return vec![None];
    }
    let mut candidates = Vec::new();
    if let Some((index, password)) = working {
        candidates.push(Some((*index, password.clone())));
    }
    for (index, password) in context.passwords.iter() {
        if working.is_some_and(|(known, _)| *known == index) {
            continue;
        }
        candidates.push(Some((index, password.to_owned())));
    }
    candidates
}

/// 声明值的炸弹特征：成员一级（压缩后大小有记录时）与文件夹一级（解压总量与 pack 大小）。
fn declared_bomb(archive: &Archive) -> bool {
    for file in &archive.files {
        if file.has_stream && file.compressed_size > 0 && is_bomb(file.size, file.compressed_size) {
            return true;
        }
    }
    let first_pack = archive.stream_map.block_first_pack_stream_index();
    for (block, size) in archive.blocks.iter().enumerate() {
        let Some(&first) = first_pack.get(block) else {
            continue;
        };
        let packed = archive.pack_sizes().get(first).copied().unwrap_or(0);
        if packed > 0 && is_bomb(size.get_unpack_size(), packed) {
            return true;
        }
    }
    false
}

/// 条目的成员信息：名字按 D64 第 2 点解码，7z 的压缩后大小只到文件夹一级，成员一级省略。
fn member_of(archive: &Archive, index: usize, file: &ArchiveEntry) -> Member {
    let decoded = decoded_name(file);
    let mut member = if file.is_directory {
        Member::dir(decoded)
    } else if file.is_anti_item {
        Member::other(decoded)
    } else {
        Member::file(decoded, file.size, 0)
    };
    if member.entry == MemberEntry::File {
        member.packed_size = None;
    }
    member.modified = filetime(file);
    member.encrypted = Some(archive.is_file_encrypted(index));
    member
}

/// 7z 的名字是 UTF-16LE。库给出解码后的 `String`；这里重新编码出无损字节（`name_raw` 一律带上）。
fn decoded_name(file: &ArchiveEntry) -> DecodedName {
    let raw: Vec<u8> = file
        .name
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    name::decode_utf16le(&raw)
}

/// 7z 的 FILETIME（1601-01-01 起的 100ns）→ Unix 毫秒。
fn filetime(file: &ArchiveEntry) -> Option<i64> {
    if !file.has_last_modified_date {
        return None;
    }
    let ticks: u64 = file.last_modified_date.into();
    let millis = (ticks / 10_000) as i64 - 11_644_473_600_000;
    Some(millis.max(0))
}

/// 一个压缩块的失败类别。
enum BlockFailure {
    WrongPassword,
    BadData,
    Corrupt,
    Unsupported,
    Bomb,
    Quota,
}

/// 第一遍：把整个文件夹解完并核对每个子流的长度与炸弹特征。库负责 CRC 与“输出不超过声明长度”。
#[allow(
    clippy::too_many_arguments,
    reason = "验证一个块要看归档、块号、口令与来源的配额状态"
)]
fn verify_block<R: Read + Seek>(
    source: &mut R,
    archive: &Archive,
    block: usize,
    password: &Password,
    encrypted: bool,
    confirmed: bool,
    quota: &QuotaFlag,
) -> Result<(), BlockFailure> {
    #[derive(Default)]
    struct State {
        bomb: bool,
        size_mismatch: bool,
        read_error: Option<io::ErrorKind>,
    }
    let mut state = State::default();
    let result = BlockDecoder::new_with_memory_limit(
        1,
        codec::DECODER_MEMORY_LIMIT_KB as usize,
        block,
        archive,
        password,
        source,
    )
    .for_each_entries(&mut |entry, reader| {
        if !entry.has_stream {
            return Ok(true);
        }
        let mut guard = BombGuard::new(entry.compressed_size);
        match codec::drain(reader, &mut guard, None) {
            Ok(true) => {
                state.bomb = true;
                Err(Error::Other("bomb".into()))
            }
            Ok(false) => {
                if guard.decoded() != entry.size {
                    state.size_mismatch = true;
                    Err(Error::Other("size".into()))
                } else {
                    Ok(true)
                }
            }
            Err(error) => {
                state.read_error = Some(error.kind());
                Err(Error::Io(error, "".into()))
            }
        }
    });

    if state.bomb {
        return Err(BlockFailure::Bomb);
    }
    if quota.get() {
        return Err(BlockFailure::Quota);
    }
    if state.size_mismatch || state.read_error.is_some() {
        return Err(failure(encrypted, confirmed, None));
    }
    match result {
        Ok(_) => Ok(()),
        Err(error) => Err(classify_block_error(&error, encrypted, confirmed, quota)),
    }
}

/// 库返回的错误按“有没有确认过口令”归类（D63 第 2 点）。
fn classify_block_error(
    error: &Error,
    encrypted: bool,
    confirmed: bool,
    quota: &QuotaFlag,
) -> BlockFailure {
    if quota.get() {
        return BlockFailure::Quota;
    }
    match error {
        Error::MaxMemLimited { .. }
        | Error::UnsupportedCompressionMethod(_)
        | Error::Unsupported(_) => BlockFailure::Unsupported,
        Error::Io(inner, _) if inner.kind() == io::ErrorKind::Unsupported => {
            BlockFailure::Unsupported
        }
        _ => failure(encrypted, confirmed, None),
    }
}

/// 未加密的块是数据坏；加密的块在口令已确认时是数据坏，没有确认时当作这个候选不对。
fn failure(encrypted: bool, confirmed: bool, _error: Option<()>) -> BlockFailure {
    if !encrypted {
        BlockFailure::Corrupt
    } else if confirmed {
        BlockFailure::BadData
    } else {
        BlockFailure::WrongPassword
    }
}

/// 第二遍：把块的子流按文件顺序交给子文件发射器。空条目也在这里发出（0 字节）。
#[allow(
    clippy::too_many_arguments,
    reason = "发送一个块要看归档、块号、口令、已发空条目表与发射器"
)]
fn send_block<R: Read + Seek, Sink, Children>(
    source: &mut R,
    archive: &Archive,
    block: usize,
    password: &Password,
    sent_empty: &mut [bool],
    emit: &mut Emit<'_, '_, Sink, Children>,
    quota: &QuotaFlag,
) -> Result<(), ReadError>
where
    Sink: crate::frame::IrSink,
    Children: super::super::emit::ChildSink,
{
    let start = archive
        .stream_map
        .block_first_file_index
        .get(block)
        .copied()
        .unwrap_or(0);
    let mut cursor = start;
    let mut session_error = None;
    let result = BlockDecoder::new_with_memory_limit(
        1,
        codec::DECODER_MEMORY_LIMIT_KB as usize,
        block,
        archive,
        password,
        source,
    )
    .for_each_entries(&mut |entry, reader| {
        let index = cursor;
        cursor = cursor.saturating_add(1);
        if sent_empty.get(index).is_none() {
            return Ok(true);
        }
        sent_empty[index] = true;
        if entry.is_directory || entry.is_anti_item {
            return Ok(true);
        }
        let member = member_of(archive, index, entry);
        let size = entry.size;
        if !emit.can_send(size) {
            if let Err(error) = emit.child_omitted(&member, size) {
                session_error = Some(error);
                return Err(Error::Other("emit".into()));
            }
            return Ok(true);
        }
        if let Err(error) = emit.child(&member, size, reader) {
            session_error = Some(error);
            return Err(Error::Other("emit".into()));
        }
        Ok(true)
    });
    if let Some(error) = session_error {
        return Err(ReadError::Conn(error));
    }
    if quota.get() {
        return Err(ReadError::Quota);
    }
    match result {
        Ok(_) => Ok(()),
        Err(_) => Err(ReadError::Corrupt),
    }
}

// ---------------------------------------------------------------------------
// 小工具
// ---------------------------------------------------------------------------

enum ReadError {
    /// 取数配额用尽。
    Quota,
    /// 数据不合格式。
    Corrupt,
    /// 会话层错误（协议或 I/O）；原样交回调用方。
    Conn(crate::frame::ConnError),
}

impl From<crate::frame::ConnError> for ReadError {
    fn from(error: crate::frame::ConnError) -> Self {
        ReadError::Conn(error)
    }
}

fn read_error(quota: &QuotaFlag) -> ReadError {
    if quota.get() {
        ReadError::Quota
    } else {
        ReadError::Corrupt
    }
}

fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    bytes
        .get(offset..offset + 4)
        .map(|four| u32::from_le_bytes([four[0], four[1], four[2], four[3]]))
}

fn u64_at(bytes: &[u8], offset: usize) -> Option<u64> {
    bytes.get(offset..offset + 8).map(|eight| {
        u64::from_le_bytes([
            eight[0], eight[1], eight[2], eight[3], eight[4], eight[5], eight[6], eight[7],
        ])
    })
}
