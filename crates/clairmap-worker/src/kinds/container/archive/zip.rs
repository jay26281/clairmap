//! ZIP（含 jar、war、ear、epub 这类普通 ZIP）：ADR-0036 D61 第 5 点、D62 第 2 点、D63 第 1、2 点、D64 第 1 点、
//! D65 第 1、2、5 点。
//!
//! 读取与解密用 `zip` 9.9（`aes-crypto` 与纯 Rust 的 deflate / bzip2 / PPMd；不开 zstd，免得带进 zstd-sys）。
//! 库负责中央目录与 ZIP64 解析、名字的原始字节、ZipCrypto 与 WinZip AES 的解密、CRC 与声明长度的校验；
//! 本文件负责库不做或不能替我们决定的部分：
//!
//! - **成员名的编码**（D64）：库只做 UTF-8 / CP437 两档。这里按 D64 的顺序判定：UTF-8 标志位 → 校验过 CRC 的
//!   Unicode Path 扩展字段 → 严格 UTF-8 → 严格 GB18030 → CP437（[`name::decode_zip`]）。
//! - **分卷**（D65 第 5 点）：库直接拒绝多卷。这里先用 EOCD 的磁盘字段认出分卷；有中央目录的本卷照常列出成员、
//!   不回传子文件；没有 EOCD 时，以跨卷签名或 `.z01` 等扩展名判分卷，否则标截断，两者都尽力列出本地头中的名字。
//! - **炸弹特征**（D62 第 2 点）：单成员声明长度超过 64 MiB 且超过压缩后字节的 1,000 倍；条目区间重叠（库不做）。
//!   两种都让整份容器失败，报告里标 `archive_limit`。
//! - **调用前的分配上限**：库按 EOCD 声明的条目数一次性 `with_capacity`，伪造的中央目录可以逼它分配与文件大小
//!   无关的内存。打开前先核对 EOCD 的偏移、长度与条目数（条目数 ≤ 中央目录字节数 / 46，且 ≤ [`MAX_ENTRIES`]）。
//! - **两遍读**：候选口令先在第一遍里验证整份成员（库的读端会核对 CRC 与声明长度），验证过再打开第二遍、把恰好
//!   `size` 字节交给子文件发射器；这样“自报长度小于实际”的成员不会被先发出去。
//! - **口令不对与数据坏**：ZipCrypto 的校验字节只有 1 字节，误报时读端的 CRC 会不符——按 D63 第 2 点，这一候选
//!   不算对（继续试下一个），都不对是 `password_required`。AES 有校验值与 HMAC 认证码，校验过了还坏才是数据坏
//!   （`failed`）。

use std::io::{self, Read, Seek, SeekFrom};

use clairmap_contracts::ir::{MemberEntry, QualityFlag};
use clairmap_contracts::worker::{DoneStats, DoneStatus};
use zip::read::{ZipFile, ZipFileEntry};
use zip::result::ZipError;
use zip::{CompressionMethod, ExtraField, ZipArchive};

use super::super::ParserContext;
use super::super::input::{BlockSource, QuotaFlag, SeekableInput};
use super::codec::{self, BombGuard, is_bomb};
use super::name::{self, DecodedName};
use super::{ArchiveReport, Emit, Member, Parsed, TryResult, Verdict, parsed};

/// 中央目录项的最小字节数（签名 4 + 固定字段 42）。
const CENTRAL_HEADER_LEN: u64 = 46;
/// 条目数的硬上限（防伪造的 EOCD 逼库分配与文件大小无关的内存）。
const MAX_ENTRIES: usize = 1_000_000;
const EOCD_SIG: u32 = 0x0605_4b50;
const ZIP64_LOCATOR_SIG: u32 = 0x0706_4b50;
const ZIP64_EOCD_SIG: u32 = 0x0606_4b50;
const LOCAL_SIG: u32 = 0x0403_4b50;
const SPANNED_SIG: u32 = 0x0807_4b50;
const EOCD_LEN: u64 = 22;
const EOCD_MAX_COMMENT: u64 = u16::MAX as u64;

/// 解析一个 ZIP。见模块说明。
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
        Err(ReadError::Broken) => Err(crate::frame::ConnError::Broken),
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
    let len = source.len();
    let quota = source.quota_handle();
    let Some(eocd) = find_eocd(source)? else {
        // 没有 EOCD：分卷的一卷（`.z01`）或被截断的文件。按本地头能列多少列多少。
        return list_fragment(source, emit, context.task.format_hint.as_deref());
    };
    let multipart = eocd.multipart();

    // 注释：按 D64 的规则解码，作为一个 metadata 块。
    if !eocd.comment.is_empty() {
        let decoded = name::decode_fallback(&eocd.comment);
        emit.metadata("comment", decoded.text)?;
    }

    // 打开库之前的分配上限（见模块说明）。条目数多于中央目录能容纳的就是伪造的。
    let cd_end = eocd
        .cd_offset
        .checked_add(eocd.cd_size)
        .ok_or(ReadError::Corrupt)?;
    if eocd.cd_offset > len
        || cd_end > len
        || eocd.entries_total > eocd.cd_size / CENTRAL_HEADER_LEN
    {
        return Err(ReadError::Corrupt);
    }
    if eocd.entries_total > MAX_ENTRIES as u64 {
        // 超过硬上限：不交给库分配，按截断结束（这种规模没有实际业务价值）。
        return Ok(parsed(
            DoneStatus::Ok,
            vec![QualityFlag::Truncated],
            ArchiveReport::default(),
            DoneStats::default(),
        ));
    }

    source
        .seek(SeekFrom::Start(0))
        .map_err(|_| read_error_from(&quota))?;
    let mut archive = match ZipArchive::new(&mut *source) {
        Ok(archive) => archive,
        Err(_) => {
            if quota.get() {
                return Err(ReadError::Quota);
            }
            if multipart {
                // 多卷时库直接拒绝（它不支持分卷）；本卷的中央目录能列出多少列多少，数据不在本卷，
                // 不回传子文件。
                list_central_directory(source, &eocd, emit)?;
                return Ok(multipart_parsed());
            }
            return Err(ReadError::Corrupt);
        }
    };
    let metadata = archive.metadata();
    if metadata.len() > MAX_ENTRIES {
        return Ok(parsed(
            DoneStatus::Ok,
            vec![QualityFlag::Truncated],
            ArchiveReport::default(),
            DoneStats::default(),
        ));
    }

    // 区间重叠：按中央目录里的本地头偏移与压缩后大小。库不做这一项（D62 第 2 点）。
    if has_overlapping_entries(&metadata, len) {
        return Ok(bomb_result());
    }

    let mut verdict = Verdict::new();
    let mut quality = Vec::new();
    let mut truncated = false;
    let mut working: Option<(u32, Vec<u8>)> = None;

    for index in 0..metadata.len() {
        let entry = metadata.entry(index).map_err(|_| ReadError::Corrupt)?;
        let member = member_of(&entry);
        let encryption = encryption_of(&entry);
        let size = entry.size();
        let packed = entry.compressed_size();
        let is_file = member.entry == MemberEntry::File;
        drop(entry);

        if emit.member(&member)?.is_none() {
            truncated = true;
            break;
        }
        if multipart || !is_file {
            continue;
        }
        // 声明值的炸弹特征：解压后超过 64 MiB 且超过压缩后字节的 1,000 倍。
        if packed > 0 && is_bomb(size, packed) {
            return Ok(bomb_result());
        }
        let result = if encryption == Encryption::Plain {
            emit_plain(&mut archive, index, &member, emit, &quota)?
        } else {
            try_passwords(
                &mut archive,
                index,
                &member,
                encryption,
                emit,
                context,
                &mut working,
                &quota,
            )?
        };
        if let MemberEnd::Skipped(result) = result {
            verdict.observe(result);
        }
        if verdict.bomb || verdict.quota {
            break;
        }
    }

    if verdict.bomb {
        return Ok(bomb_result());
    }
    if verdict.quota {
        truncated = true;
    }
    if multipart {
        super::push_flag(&mut quality, QualityFlag::MultiVolume);
    }
    if truncated || verdict.quota {
        super::push_flag(&mut quality, QualityFlag::Truncated);
    }
    let mut parsed_quality = verdict.quality();
    parsed_quality.append(&mut quality);
    let mut report = verdict.report();
    // 部分加密时也要带可用口令的下标。
    report.password_index = working.as_ref().map(|(index, _)| *index);
    Ok(parsed(
        if multipart && !verdict.bomb && !verdict.data_failure && !verdict.need_password {
            DoneStatus::Ok
        } else {
            verdict.status()
        },
        parsed_quality,
        report,
        DoneStats::default(),
    ))
}

/// 条目是否互相重叠：把 `[本地头偏移, 偏移 + 压缩后大小)` 排序后扫一遍。
fn has_overlapping_entries(metadata: &zip::read::ZipArchiveMetadata, len: u64) -> bool {
    let mut intervals: Vec<(u64, u64)> = Vec::with_capacity(metadata.len().min(MAX_ENTRIES));
    for index in 0..metadata.len().min(MAX_ENTRIES) {
        let Ok(entry) = metadata.entry(index) else {
            continue;
        };
        let compressed = entry.compressed_size();
        if compressed == 0 {
            continue;
        }
        let start = entry.header_start();
        if start < len {
            intervals.push((start, start.saturating_add(compressed).min(len)));
        }
    }
    intervals.sort_unstable();
    let mut reach = 0_u64;
    for (start, end) in intervals {
        if start < reach {
            return true;
        }
        reach = reach.max(end);
    }
    false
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

/// 分卷压缩包（D65 第 5 点）：只列出了本卷，不回传子文件。
fn multipart_parsed() -> Parsed {
    parsed(
        DoneStatus::Ok,
        vec![QualityFlag::MultiVolume],
        ArchiveReport::default(),
        DoneStats::default(),
    )
}

/// 加密方式（决定错误分类与口令的字节形式）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Encryption {
    Plain,
    ZipCrypto,
    Aes,
}

fn encryption_of(entry: &ZipFileEntry<'_>) -> Encryption {
    if !entry.encrypted() {
        Encryption::Plain
    } else if entry.compression() == CompressionMethod::Aes {
        Encryption::Aes
    } else {
        Encryption::ZipCrypto
    }
}

/// 条目的成员信息（名字按 D64 解码）。
fn member_of(entry: &ZipFileEntry<'_>) -> Member {
    let decoded = decoded_name(entry);
    let mut member = if entry.is_dir() {
        Member::dir(decoded)
    } else if entry.is_symlink() {
        Member::link(decoded)
    } else if is_special(entry) {
        Member::other(decoded)
    } else {
        Member::file(decoded, entry.size(), entry.compressed_size())
    };
    member.modified = entry.last_modified().map(|time| {
        let (date, time): (u16, u16) = time.into();
        dos_datetime(date, time)
    });
    member.encrypted = Some(entry.encrypted());
    member
}

/// 设备、FIFO、套接字这类条目：只列出，不回传（不是普通文件）。
fn is_special(entry: &ZipFileEntry<'_>) -> bool {
    entry.unix_mode().is_some_and(|mode| {
        let kind = mode & 0o170000;
        kind != 0 && kind != 0o100000 && kind != 0o040000 && kind != 0o120000
    })
}

/// 成员名的编码（D64 第 1 点）：标志位 11、校验过 CRC 的 Unicode Path、严格 UTF-8、严格 GB18030、CP437。
fn decoded_name(entry: &ZipFileEntry<'_>) -> DecodedName {
    // `zip` 已经按 D64 第 1 点把 CRC 对得上的 Unicode Path 应用到 `name_raw` 上并置了 UTF-8 标志位；
    // 这里负责其余几步（严格 UTF-8、严格 GB18030、CP437）。
    let raw = entry.name_raw();
    let utf8_flag = entry.flags().as_u16() & 0x0800 != 0;
    name::decode_zip(raw, utf8_flag, None)
}

/// 未加密的成员：验证后发出（或按预算略去）。
fn emit_plain<R: Read + Seek, Sink, Children>(
    archive: &mut ZipArchive<R>,
    index: usize,
    member: &Member,
    emit: &mut Emit<'_, '_, Sink, Children>,
    quota: &QuotaFlag,
) -> Result<MemberEnd, ReadError>
where
    Sink: crate::frame::IrSink,
    Children: super::super::emit::ChildSink,
{
    match verify(archive, index, None, Encryption::Plain, quota) {
        Ok(()) => send(archive, index, member, None, emit, quota),
        Err(result) => Ok(MemberEnd::Skipped(result)),
    }
}

/// 加密的成员：先用上次成功的候选（及它的其他字节形式），再试其余候选。
/// 都不对时：AES 的认证值过了但数据坏 → `failed`（[`TryResult::BadData`]）；否则等口令。
#[allow(clippy::too_many_arguments, reason = "口令循环本来就要带上这些状态")]
fn try_passwords<R: Read + Seek, Sink, Children>(
    archive: &mut ZipArchive<R>,
    index: usize,
    member: &Member,
    encryption: Encryption,
    emit: &mut Emit<'_, '_, Sink, Children>,
    context: &ParserContext<'_>,
    working: &mut Option<(u32, Vec<u8>)>,
    quota: &QuotaFlag,
) -> Result<MemberEnd, ReadError>
where
    Sink: crate::frame::IrSink,
    Children: super::super::emit::ChildSink,
{
    let mut saw_bad = false;
    let mut saw_corrupt = false;

    // 先试验证过的那个候选：同一个压缩包里不同的成员共用口令是常态；同一候选的另一种字节
    // 形式（传统加密的 UTF-8 / GB18030）也要试。
    if let Some((known_index, known_form)) = working.clone()
        && let Some(password) = context.passwords.get(known_index)
    {
        let mut forms = forms(password, encryption);
        if let Some(position) = forms.iter().position(|form| *form == known_form) {
            forms.swap(0, position);
        }
        for form in forms {
            match verify(archive, index, Some(&form), encryption, quota) {
                Ok(()) => {
                    *working = Some((known_index, form.clone()));
                    return send(archive, index, member, Some(&form), emit, quota);
                }
                Err(result @ (TryResult::Bomb | TryResult::Quota | TryResult::Unsupported)) => {
                    return Ok(MemberEnd::Skipped(result));
                }
                Err(TryResult::BadData) => saw_bad = true,
                Err(TryResult::Corrupt) => saw_corrupt = true,
                Err(_) => {}
            }
        }
    }

    for (candidate_index, password) in context.passwords.iter() {
        if working
            .as_ref()
            .is_some_and(|(known, _)| *known == candidate_index)
        {
            continue;
        }
        for form in forms(password, encryption) {
            match verify(archive, index, Some(&form), encryption, quota) {
                Ok(()) => {
                    *working = Some((candidate_index, form.clone()));
                    return send(archive, index, member, Some(&form), emit, quota);
                }
                Err(result @ (TryResult::Bomb | TryResult::Quota | TryResult::Unsupported)) => {
                    return Ok(MemberEnd::Skipped(result));
                }
                Err(TryResult::BadData) => saw_bad = true,
                Err(TryResult::Corrupt) => saw_corrupt = true,
                Err(_) => {}
            }
        }
    }

    // 候选都用完：有过“校验值对上但数据坏”的记录就是失败（D63 第 2 点）；否则是口令不对。
    Ok(MemberEnd::Skipped(if saw_bad {
        TryResult::BadData
    } else if saw_corrupt {
        TryResult::Corrupt
    } else {
        TryResult::WrongPassword
    }))
}

/// 口令的字节形式：传统加密先 UTF-8、含非 ASCII 时再 GB18030；AES 用 UTF-8 字节（与常见实现一致）。
fn forms(password: &str, encryption: Encryption) -> Vec<Vec<u8>> {
    match encryption {
        Encryption::ZipCrypto => codec::zip_traditional_forms(password),
        Encryption::Aes | Encryption::Plain => vec![password.as_bytes().to_vec()],
    }
}

/// 一个成员的处理结局。
enum MemberEnd {
    /// 已发出（或按预算略去并计数）。
    Sent,
    /// 没有发出，带着原因。
    Skipped(TryResult),
}

/// 第一遍：解完、计数、判炸弹；库的读端核对 CRC 与声明长度。`Err` 给出口令 / 数据 / 格式的结论。
fn verify<R: Read + Seek>(
    archive: &mut ZipArchive<R>,
    index: usize,
    password: Option<&[u8]>,
    encryption: Encryption,
    quota: &QuotaFlag,
) -> Result<(), TryResult> {
    let mut file = open(archive, index, password, quota)?;
    // 库在解析 AES 扩展字段后把 `compression()` 换成了真实方法，所以 AES 与传统的区分看扩展字段。
    let encryption = if encryption != Encryption::Plain
        && file
            .extra_data_fields()
            .any(|field| matches!(field, ExtraField::AeXEncryption(_)))
    {
        Encryption::Aes
    } else {
        encryption
    };
    let size = file.size();
    let compressed = file.compressed_size();
    let mut guard = BombGuard::new(compressed);
    match codec::drain(&mut file, &mut guard, None) {
        Ok(true) => Err(TryResult::Bomb),
        Ok(false) => {
            if guard.decoded() != size {
                Err(read_failure(encryption))
            } else {
                Ok(())
            }
        }
        Err(error) => {
            if quota.get() {
                Err(TryResult::Quota)
            } else if error.kind() == io::ErrorKind::Unsupported {
                Err(TryResult::Unsupported)
            } else {
                Err(read_failure(encryption))
            }
        }
    }
}

/// 第二遍：打开成员，把恰好 `size` 字节交给子文件发射器。
fn send<R: Read + Seek, Sink, Children>(
    archive: &mut ZipArchive<R>,
    index: usize,
    member: &Member,
    password: Option<&[u8]>,
    emit: &mut Emit<'_, '_, Sink, Children>,
    quota: &QuotaFlag,
) -> Result<MemberEnd, ReadError>
where
    Sink: crate::frame::IrSink,
    Children: super::super::emit::ChildSink,
{
    let size = member.size.unwrap_or(0);
    if !emit.can_send(size) {
        emit.child_omitted(member, size)?;
        return Ok(MemberEnd::Sent);
    }
    let mut file = open(archive, index, password, quota).map_err(|result| match result {
        TryResult::Quota => ReadError::Quota,
        _ => ReadError::Corrupt,
    })?;
    emit.child(member, size, &mut file)?;
    Ok(MemberEnd::Sent)
}

/// 打开一个成员（加密的用给定口令）。打开阶段的错误：口令不对、没有口令、本版没有这个方法。
fn open<'a, R: Read + Seek>(
    archive: &'a mut ZipArchive<R>,
    index: usize,
    password: Option<&[u8]>,
    quota: &QuotaFlag,
) -> Result<ZipFile<'a, R>, TryResult> {
    let result = match password {
        Some(password) => archive.by_index_decrypt(index, password),
        None => archive.by_index(index),
    };
    if quota.get() {
        return Err(TryResult::Quota);
    }
    match result {
        Ok(file) => Ok(file),
        Err(ZipError::InvalidPassword) => Err(TryResult::WrongPassword),
        Err(ZipError::UnsupportedArchive(message)) if message == ZipError::PASSWORD_REQUIRED => {
            Err(TryResult::WrongPassword)
        }
        Err(ZipError::UnsupportedArchive(_)) | Err(ZipError::CompressionMethodNotSupported(_)) => {
            Err(TryResult::Unsupported)
        }
        Err(ZipError::Io(error)) if error.kind() == io::ErrorKind::Unsupported => {
            Err(TryResult::Unsupported)
        }
        Err(_) => Err(TryResult::Corrupt),
    }
}

/// 读端的失败按加密方式归类（见模块说明“口令不对与数据坏”）。
fn read_failure(encryption: Encryption) -> TryResult {
    match encryption {
        Encryption::Plain => TryResult::Corrupt,
        // 传统加密没有认证码：校验字节对了但 CRC / 长度 / 解压出错，是校验字节的 1/256 误报。
        Encryption::ZipCrypto => TryResult::WrongPassword,
        // AES 的校验值与 HMAC 认证码过了还坏，才是数据坏（D63 第 2 点）。
        Encryption::Aes => TryResult::BadData,
    }
}

fn read_error_from(quota: &QuotaFlag) -> ReadError {
    if quota.get() {
        ReadError::Quota
    } else {
        ReadError::Corrupt
    }
}

// ---------------------------------------------------------------------------
// EOCD / 分卷
// ---------------------------------------------------------------------------

/// EOCD 的字段。
struct Eocd {
    disk: u32,
    cd_start_disk: u32,
    entries_disk: u64,
    entries_total: u64,
    cd_size: u64,
    cd_offset: u64,
    comment: Vec<u8>,
}

impl Eocd {
    fn multipart(&self) -> bool {
        self.disk != 0 || self.cd_start_disk != 0 || self.entries_disk != self.entries_total
    }
}

/// 找 EOCD（从末尾往前的有限窗口），有 ZIP64 时用它。与库的选择独立：这里只用于分卷、注释与打开前的
/// 分配上限，真正的中央目录解析交给库。
fn find_eocd<S: BlockSource>(source: &mut SeekableInput<S>) -> Result<Option<Eocd>, ReadError> {
    let len = source.len();
    if len < EOCD_LEN {
        return Ok(None);
    }
    let window = len.min(EOCD_LEN + EOCD_MAX_COMMENT);
    let start = len - window;
    source
        .seek(SeekFrom::Start(start))
        .map_err(|_| read_error(source))?;
    let mut bytes = vec![0_u8; usize::try_from(window).unwrap_or(0)];
    source
        .read_exact(&mut bytes)
        .map_err(|_| read_error(source))?;
    let mut found = None;
    for offset in (0..=bytes.len() - EOCD_LEN as usize).rev() {
        if u32_at(&bytes, offset) != Some(EOCD_SIG) {
            continue;
        }
        let comment_len = usize::from(u16_at(&bytes, offset + 20).unwrap_or(0));
        if offset + 22 + comment_len == bytes.len() {
            found = Some(offset);
            break;
        }
    }
    if found.is_none() {
        for offset in (0..=bytes.len() - EOCD_LEN as usize).rev() {
            if u32_at(&bytes, offset) == Some(EOCD_SIG) {
                found = Some(offset);
                break;
            }
        }
    }
    let Some(offset) = found else {
        return Ok(None);
    };
    let eocd = &bytes[offset..];
    let mut disk = u32::from(u16_at(eocd, 4).unwrap_or(0));
    let mut cd_start_disk = u32::from(u16_at(eocd, 6).unwrap_or(0));
    let mut entries_disk = u64::from(u16_at(eocd, 8).unwrap_or(0));
    let mut entries_total = u64::from(u16_at(eocd, 10).unwrap_or(0));
    let mut cd_size = u64::from(u32_at(eocd, 12).unwrap_or(0));
    let mut cd_offset = u64::from(u32_at(eocd, 16).unwrap_or(0));
    let comment_len = usize::from(u16_at(eocd, 20).unwrap_or(0));
    let mut comment = eocd.get(22..22 + comment_len).unwrap_or_default().to_vec();

    if entries_total == 0xFFFF || cd_size == 0xFFFF_FFFF || cd_offset == 0xFFFF_FFFF {
        let absolute = start + offset as u64;
        if absolute >= 20 {
            source
                .seek(SeekFrom::Start(absolute - 20))
                .map_err(|_| read_error(source))?;
            let mut locator = [0_u8; 20];
            source
                .read_exact(&mut locator)
                .map_err(|_| read_error(source))?;
            if u32_at(&locator, 0) == Some(ZIP64_LOCATOR_SIG) {
                let eocd64_offset = u64_at(&locator, 8).unwrap_or(0);
                if let Some(extra) = read_zip64_eocd(source, eocd64_offset)? {
                    disk = extra.0;
                    cd_start_disk = extra.1;
                    entries_disk = extra.2;
                    entries_total = extra.3;
                    cd_size = extra.4;
                    cd_offset = extra.5;
                }
            }
        }
    }
    if comment.is_empty() && comment_len > 0 {
        comment.clear();
    }
    Ok(Some(Eocd {
        disk,
        cd_start_disk,
        entries_disk,
        entries_total,
        cd_size,
        cd_offset,
        comment: std::mem::take(&mut comment),
    }))
}

/// ZIP64 的结束记录：返回 `(disk, cd_start_disk, entries_disk, entries_total, cd_size, cd_offset)`。
#[allow(
    clippy::type_complexity,
    reason = "六个定长字段，起个名字反而看不出含义"
)]
fn read_zip64_eocd<S: BlockSource>(
    source: &mut SeekableInput<S>,
    offset: u64,
) -> Result<Option<(u32, u32, u64, u64, u64, u64)>, ReadError> {
    if offset.checked_add(56).is_none_or(|end| end > source.len()) {
        return Ok(None);
    }
    source
        .seek(SeekFrom::Start(offset))
        .map_err(|_| read_error(source))?;
    let mut record = [0_u8; 56];
    source
        .read_exact(&mut record)
        .map_err(|_| read_error(source))?;
    if u32_at(&record, 0) != Some(ZIP64_EOCD_SIG) {
        return Ok(None);
    }
    Ok(Some((
        u32_at(&record, 16).unwrap_or(0),
        u32_at(&record, 20).unwrap_or(0),
        u64_at(&record, 24).unwrap_or(0),
        u64_at(&record, 32).unwrap_or(0),
        u64_at(&record, 40).unwrap_or(0),
        u64_at(&record, 48).unwrap_or(0),
    )))
}

/// 多卷时库直接拒绝打开。本卷的中央目录仍是完整的（第一卷例外），按中央目录列出成员；数据不在本卷，
/// 不回传子文件（D65 第 5 点）。只读清单，不解压、不解密。
fn list_central_directory<S, Sink, Children>(
    source: &mut SeekableInput<S>,
    eocd: &Eocd,
    emit: &mut Emit<'_, '_, Sink, Children>,
) -> Result<(), ReadError>
where
    S: BlockSource,
    Sink: crate::frame::IrSink,
    Children: super::super::emit::ChildSink,
{
    let end = eocd
        .cd_offset
        .checked_add(eocd.cd_size)
        .ok_or(ReadError::Corrupt)?;
    let mut offset = eocd.cd_offset;
    let mut listed = 0_usize;
    while offset + CENTRAL_HEADER_LEN <= end && listed < MAX_ENTRIES {
        source
            .seek(SeekFrom::Start(offset))
            .map_err(|_| read_error(source))?;
        let mut fixed = [0_u8; CENTRAL_HEADER_LEN as usize];
        if source.read_exact(&mut fixed).is_err() {
            break;
        }
        if u32_at(&fixed, 0) != Some(0x0201_4b50) {
            break;
        }
        let flags = u16_at(&fixed, 8).unwrap_or(0);
        let method = u16_at(&fixed, 10).unwrap_or(0);
        let mod_time = u16_at(&fixed, 12).unwrap_or(0);
        let mod_date = u16_at(&fixed, 14).unwrap_or(0);
        let external = u32_at(&fixed, 38).unwrap_or(0);
        let made_by = u16_at(&fixed, 4).unwrap_or(0);
        let name_len = usize::from(u16_at(&fixed, 28).unwrap_or(0));
        let extra_len = usize::from(u16_at(&fixed, 30).unwrap_or(0));
        let comment_len = usize::from(u16_at(&fixed, 32).unwrap_or(0));
        let total = CENTRAL_HEADER_LEN + (name_len + extra_len + comment_len) as u64;
        if offset.checked_add(total).is_none_or(|next| next > end) {
            break;
        }
        let mut body = vec![0_u8; name_len + extra_len];
        source
            .read_exact(&mut body)
            .map_err(|_| read_error(source))?;
        let raw_name = &body[..name_len];
        let extra = &body[name_len..];
        let uncompressed = u64::from(u32_at(&fixed, 24).unwrap_or(0));
        let compressed = u64::from(u32_at(&fixed, 20).unwrap_or(0));
        let local_offset = u64::from(u32_at(&fixed, 42).unwrap_or(0));
        let (uncompressed, compressed, _) =
            zip64_sizes(extra, uncompressed, compressed, local_offset);
        let unicode = name::unicode_path(extra, raw_name);
        let decoded = name::decode_zip(raw_name, flags & 0x800 != 0, unicode.as_deref());
        let unix_mode = (made_by >> 8 == 3).then_some(external >> 16);
        let mut member = if raw_name.ends_with(b"/") || unix_mode.is_some_and(is_dir_mode) {
            Member::dir(decoded)
        } else if unix_mode.is_some_and(is_link_mode) {
            Member::link(decoded)
        } else if unix_mode.is_some_and(is_special_mode) {
            Member::other(decoded)
        } else {
            Member::file(decoded, uncompressed, compressed)
        };
        member.modified = Some(dos_datetime(mod_date, mod_time));
        member.encrypted = Some(method == 99 || flags & 1 != 0);
        if emit.member(&member)?.is_none() {
            break;
        }
        listed += 1;
        offset += total;
    }
    Ok(())
}

fn is_dir_mode(mode: u32) -> bool {
    mode & 0o170000 == 0o040000
}

fn is_link_mode(mode: u32) -> bool {
    mode & 0o170000 == 0o120000
}

fn is_special_mode(mode: u32) -> bool {
    let kind = mode & 0o170000;
    kind != 0 && !is_dir_mode(mode) && !is_link_mode(mode) && kind != 0o100000
}

/// ZIP64 扩展字段里的长度与偏移：只有对应字段是 0xFFFF_FFFF 时才有下一项。
fn zip64_sizes(
    extra: &[u8],
    mut uncompressed: u64,
    mut compressed: u64,
    mut offset: u64,
) -> (u64, u64, u64) {
    let mut rest = extra;
    while rest.len() >= 4 {
        let id = u16::from_le_bytes([rest[0], rest[1]]);
        let size = usize::from(u16::from_le_bytes([rest[2], rest[3]]));
        let Some(body) = rest.get(4..4 + size) else {
            break;
        };
        rest = &rest[4 + size..];
        if id != 0x0001 {
            continue;
        }
        let mut cursor = body;
        let mut take = || -> Option<u64> {
            let (value, tail) = cursor.split_at_checked(8)?;
            cursor = tail;
            Some(u64::from_le_bytes([
                value[0], value[1], value[2], value[3], value[4], value[5], value[6], value[7],
            ]))
        };
        if uncompressed == u64::from(u32::MAX)
            && let Some(value) = take()
        {
            uncompressed = value;
        }
        if compressed == u64::from(u32::MAX)
            && let Some(value) = take()
        {
            compressed = value;
        }
        if offset == u64::from(u32::MAX)
            && let Some(value) = take()
        {
            offset = value;
        }
        break;
    }
    (uncompressed, compressed, offset)
}

/// 没有 EOCD 时按本地文件头列清单。跨卷签名只看卷首，成员后的同值签名也可用于数据描述符。
fn list_fragment<S, Sink, Children>(
    source: &mut SeekableInput<S>,
    emit: &mut Emit<'_, '_, Sink, Children>,
    hint: Option<&str>,
) -> Result<Parsed, ReadError>
where
    S: BlockSource,
    Sink: crate::frame::IrSink,
    Children: super::super::emit::ChildSink,
{
    let len = source.len();
    let mut signature = [0; 4];
    if len >= signature.len() as u64 {
        source
            .seek(SeekFrom::Start(0))
            .map_err(|_| read_error(source))?;
        source
            .read_exact(&mut signature)
            .map_err(|_| read_error(source))?;
    }
    let signed = u32::from_le_bytes(signature) == SPANNED_SIG;
    let volume_extension = matches!(
        hint.map(str::as_bytes),
        Some([b'z', b'0', b'1'..=b'9'] | [b'z', b'1'..=b'9', b'0'..=b'9'])
    );
    let mut offset = if signed { signature.len() as u64 } else { 0 };
    let mut listed = 0_u32;
    while offset + 30 <= len && listed < MAX_ENTRIES as u32 {
        source
            .seek(SeekFrom::Start(offset))
            .map_err(|_| read_error(source))?;
        let mut fixed = [0_u8; 30];
        if source.read_exact(&mut fixed).is_err() {
            break;
        }
        let sig = u32_at(&fixed, 0).unwrap_or(0);
        if sig != LOCAL_SIG {
            break;
        }
        let flags = u16_at(&fixed, 6).unwrap_or(0);
        let method = u16_at(&fixed, 8).unwrap_or(0);
        let mod_time = u16_at(&fixed, 10).unwrap_or(0);
        let mod_date = u16_at(&fixed, 12).unwrap_or(0);
        let compressed = u64::from(u32_at(&fixed, 18).unwrap_or(0));
        let uncompressed = u64::from(u32_at(&fixed, 22).unwrap_or(0));
        let name_len = usize::from(u16_at(&fixed, 26).unwrap_or(0));
        let extra_len = usize::from(u16_at(&fixed, 28).unwrap_or(0));
        if offset + 30 + (name_len + extra_len) as u64 > len {
            break;
        }
        let mut body = vec![0_u8; name_len + extra_len];
        source
            .read_exact(&mut body)
            .map_err(|_| read_error(source))?;
        let raw_name = &body[..name_len];
        let extra = &body[name_len..];
        let unicode = name::unicode_path(extra, raw_name);
        let decoded = name::decode_zip(raw_name, flags & 0x800 != 0, unicode.as_deref());
        let mut member = if raw_name.ends_with(b"/") {
            Member::dir(decoded)
        } else {
            Member::file(decoded, uncompressed, compressed)
        };
        member.modified = Some(dos_datetime(mod_date, mod_time));
        member.encrypted = Some(method == 99 || flags & 1 != 0);
        if emit.member(&member)?.is_none() {
            break;
        }
        listed = listed.saturating_add(1);
        let header = 30 + (name_len + extra_len) as u64;
        if flags & 8 != 0 || compressed == 0 {
            // 数据描述符：长度在数据之后，无法跳过，到此为止。
            break;
        }
        offset = offset.saturating_add(header).saturating_add(compressed);
    }
    if signed || volume_extension {
        Ok(multipart_parsed())
    } else {
        Ok(parsed(
            DoneStatus::Ok,
            vec![QualityFlag::Truncated],
            ArchiveReport::default(),
            DoneStats::default(),
        ))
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
    /// 会话层错误（协议或 I/O）。
    Broken,
}

impl From<crate::frame::ConnError> for ReadError {
    fn from(_: crate::frame::ConnError) -> Self {
        ReadError::Broken
    }
}

fn read_error<S: BlockSource>(source: &SeekableInput<S>) -> ReadError {
    if source.quota_exhausted() {
        ReadError::Quota
    } else {
        ReadError::Corrupt
    }
}

/// DOS 日期时间（本地时间，无时区）→ Unix 毫秒。
fn dos_datetime(date: u16, time: u16) -> i64 {
    let year = i64::from((date >> 9) & 0x7F) + 1980;
    let month = i64::from((date >> 5) & 0x0F).clamp(1, 12);
    let day = i64::from(date & 0x1F).clamp(1, 31);
    let hour = i64::from((time >> 11) & 0x1F);
    let minute = i64::from((time >> 5) & 0x3F);
    let second = i64::from(time & 0x1F) * 2;
    let days = days_from_civil(year, month, day);
    ((days * 86_400 + hour * 3_600 + minute * 60 + second) * 1_000).max(0)
}

/// Howard Hinnant 的 `days_from_civil`：公历日期 → 1970-01-01 起的天数。
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn u16_at(bytes: &[u8], offset: usize) -> Option<u16> {
    bytes
        .get(offset..offset + 2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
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
