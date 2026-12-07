//! 整体加密的 OOXML（OLE 里的 `EncryptionInfo` 与 `EncryptedPackage` 两个流；ADR-0038 D87 第 4 点，取舍 S7，属 PRS-006
//! 的提前部分）：用 `task.passwords` 的候选口令解开，把解出的 ZIP 在同一进程里交给 docx / pptx / 工作簿的解析器。
//!
//! # 流程
//!
//! 1. 读 `EncryptionInfo`（至多 [`INFO_MAX`] 字节），按 [`crypto::Scheme::parse`] 认加密方式：Agile（4.4；SHA-1 / SHA-256
//!    / SHA-384 / SHA-512 迭代派生、AES-CBC 每 4096 字节一段）与 Standard（2.2 / 3.2 / 4.2；SHA-1 派生、AES-ECB）。
//!    本版不解的（Extensible、RC4 CryptoAPI、非 AES 等）仍由 `clairmap.identify` 只识别，`ok` 结束，标 `encrypted`；
//!    读不出或畸形的同样只识别，另标 `partial_failure`。
//! 2. 按 `task.passwords` 的顺序逐个试（口令按 UTF-16LE 哈希）；都不对（含没有候选）：只发 `ir-head`（`clairmap.identify`），
//!    以 `password_required` 结束，质量标记 `password_required`，任务进 `blocked` 等口令（D63 第 3 点）。
//! 3. 口令对：读整个 `EncryptedPackage`（至多 [`PACKAGE_MAX`] 字节）进 [`Zeroizing`] 缓冲，原地解密；Agile 加密同时核对
//!    dataIntegrity 的 HMAC（对不上标 `partial_failure`，明文照常解析——能提醒就不拒绝）。声明的明文长度超过密文：
//!    `failed`（口令对而数据坏，D63 第 2 点）。
//! 4. 解出的 ZIP 经 [`SliceSource`] 作为可寻址输入，按 ZIP 的细分交给 `clairmap.docx` / `clairmap.pptx` /
//!    `clairmap.workbook`（xlsx、xlsm、xlsb）；`ir-head` 报那个解析器与细分后的格式。先发 `office.encryption.*` 元数据
//!    （加密方式与完整性核对的结果），再跑解析器。别的内容（不是这三种 ZIP）按只识别处理，标 `encrypted`。
//! 5. 用上的候选口令在 `done.password_index` 里报下标，不回传口令本身（D63 第 1 点）。
//!
//! # 明文与密钥
//!
//! - 明文包只在内存里：不落盘、不作为子文件回传（S7 的条件 c）。包内的嵌入图片与对象照常作为子文件回传，与没有加密的
//!   docx / pptx / xlsx 一样。
//! - 解出的包、派生的密钥都在 [`Zeroizing`] 里，用完清零；可寻址输入缓存的明文段在换出与释放时清零
//!   （[`super::input`]）。这些类型不实现 `Debug`；口令、密钥与明文不进日志、错误信息与 panic 信息（红线 1）。
//! - 上限：明文包至多 [`PACKAGE_MAX`]（与压缩包解码器的 512 MiB 内存上限同一口径，见 `archive::codec`）；更大的只识别、标
//!   `truncated`，略去量计入 `omitted_bytes`。解出的部件仍受各解析器自己的炸弹判定与部件上限约束（D88 第 2 点）。

mod crypto;
#[cfg(test)]
mod tests;

use std::io::{Read, Seek, SeekFrom};

use clairmap_contracts::ir::{BlockKind, Locator, QualityFlag};
use clairmap_contracts::worker::{DoneStats, DoneStatus, MagicFamily};
use zeroize::Zeroizing;

use self::crypto::{InfoError, Integrity, Scheme};
use super::emit::ChildSink;
use super::input::{BlockSource, SeekableInput, SliceSource, single_read_max};
use super::subtype::{OleSubtype, ZipSubtype};
use super::{HeadSink, Outcome, ParserContext, parsers};
use crate::frame::{ConnError, IrSink};
use crate::kinds::text::blocks::{BlockEmitter, BlockSpec};
use crate::kinds::text::magic;

/// `EncryptionInfo` 流至多读这么多：Agile 的 XML 通常只有 1–2 KiB，带多个证书型密钥加密器时也远小于它。
pub(crate) const INFO_MAX: u64 = 1024 * 1024;
/// `EncryptedPackage` 流至多读进内存这么多（密文与原地解出的明文共用一块缓冲）。
pub(crate) const PACKAGE_MAX: u64 = 512 * 1024 * 1024;

/// 读一个流的结果。
enum Stream {
    Bytes(Zeroizing<Vec<u8>>),
    /// 超过上限（流的长度）。
    TooLarge(u64),
    /// 取数配额用尽（流的长度）。
    Quota(u64),
    /// 打不开复合文档、没有这个流或读失败。
    Unreadable,
}

/// 整体加密的 OOXML 的入口（[`super::route`] 在 OLE 细分出 [`OleSubtype::EncryptedOffice`] 时调用）。`streams` 是细分时
/// 读到的流名（只识别时列出）。返回的 [`Outcome`] 在用上了候选口令时带 `password_index`。
pub(super) fn parse<S, Sink, Children>(
    source: &mut SeekableInput<S>,
    sink: &mut Sink,
    blocks: &mut BlockEmitter<'_, Sink>,
    children: &mut Children,
    context: &ParserContext<'_>,
    streams: Option<&[String]>,
) -> Result<Outcome, ConnError>
where
    S: BlockSource,
    Sink: IrSink + HeadSink,
    Children: ChildSink,
{
    let task = context.task;
    let hint = task.format_hint.as_deref();
    let mismatch = encrypted_mismatch(hint);
    let info = match read_stream(source, "EncryptionInfo", INFO_MAX)? {
        Stream::Bytes(bytes) => bytes,
        Stream::TooLarge(_) | Stream::Quota(_) | Stream::Unreadable => {
            return identify(
                source,
                sink,
                blocks,
                context,
                streams,
                mismatch,
                &[QualityFlag::PartialFailure],
            );
        }
    };
    let scheme = match Scheme::parse(&info) {
        Ok(scheme) => scheme,
        Err(InfoError::Unsupported) => {
            return identify(source, sink, blocks, context, streams, mismatch, &[]);
        }
        Err(InfoError::Malformed) => {
            return identify(
                source,
                sink,
                blocks,
                context,
                streams,
                mismatch,
                &[QualityFlag::PartialFailure],
            );
        }
    };
    let Some((index, key)) = context
        .passwords
        .iter()
        .find_map(|(index, password)| scheme.unlock(password).map(|key| (index, key)))
    else {
        // 都不对（含没有候选）：只发 ir-head，等口令（D63 第 3 点）。
        super::send_head(
            sink,
            task,
            parsers::ContainerParser::Identify,
            OleSubtype::EncryptedOffice.detected_name(),
            mismatch,
        )?;
        return Ok(Outcome {
            status: DoneStatus::PasswordRequired,
            redirect_to: None,
            quality: vec![QualityFlag::PasswordRequired],
            stats: DoneStats::default(),
            password_index: None,
        });
    };
    let mut stream = match read_stream(source, "EncryptedPackage", PACKAGE_MAX)? {
        Stream::Bytes(bytes) => bytes,
        Stream::TooLarge(len) | Stream::Quota(len) => {
            // 口令对，但包太大或取数配额不够：只识别，标 truncated，报口令下标（口令本记一次成功）。
            let mut outcome = identify(
                source,
                sink,
                blocks,
                context,
                streams,
                mismatch,
                &[QualityFlag::Truncated],
            )?;
            outcome.stats.omitted_bytes = outcome.stats.omitted_bytes.saturating_add(len);
            outcome.password_index = Some(index);
            return Ok(outcome);
        }
        Stream::Unreadable => {
            return broken(source, sink, blocks, context, streams, mismatch);
        }
    };
    let package = match scheme.decrypt_package(&key, &mut stream) {
        Ok(package) => package,
        Err(_) => return broken(source, sink, blocks, context, streams, mismatch),
    };
    drop(key);
    let plain = &stream[8..8 + package.len];
    let mut input = SeekableInput::new(
        SliceSource::new(plain),
        plain.len() as u64,
        task.read_block,
        single_read_max(task),
    );
    let listing = super::zip_listing(&mut input, super::ZIP_SCAN_MAX_ENTRIES)?;
    let subtype = match &listing {
        Some(entries) => {
            super::subtype::zip_subtype(entries.iter().map(|entry| entry.name.as_str()))
        }
        None => ZipSubtype::Generic,
    };
    drop(listing);
    super::rewind(&mut input)?;
    let parser = match subtype {
        ZipSubtype::Docx => parsers::ContainerParser::Docx,
        ZipSubtype::Pptx => parsers::ContainerParser::Pptx,
        ZipSubtype::Xlsx => parsers::ContainerParser::Workbook,
        _ => {
            // 解开了，但不是本版能解析的 OOXML：只识别，报口令下标。
            let mut outcome = identify(source, sink, blocks, context, streams, mismatch, &[])?;
            outcome.password_index = Some(index);
            return Ok(outcome);
        }
    };
    super::send_head(
        sink,
        task,
        parser,
        subtype.detected_name(),
        magic::extension_mismatch(hint, Some(subtype.magic_family())),
    )?;
    // 加密方式的元数据（与只识别时同一组 `office.encryption.*`），再加完整性核对的结果。
    let described = crate::kinds::text::identify::encrypted_office(Some(&info), blocks, sink)?;
    blocks.emit(
        sink,
        BlockSpec::new(
            BlockKind::Metadata {
                name: "office.encryption.integrity".to_string(),
            },
            package.integrity.name(),
            Locator::default(),
        ),
    )?;
    let mut outcome = match subtype {
        ZipSubtype::Docx => super::docx::parse(&mut input, blocks, sink, children, context)?,
        ZipSubtype::Pptx => super::pptx::parse(&mut input, blocks, sink, children, context)?,
        _ => super::workbook::parse(
            &mut input,
            super::workbook::WorkbookFormat::Ooxml,
            blocks,
            sink,
            children,
            context,
        )?,
    };
    // 明文包的输入先释放（清零缓存的段），再随 `stream` 清零整块缓冲。
    drop(input);
    drop(stream);
    // 解开了：不再标 `encrypted`（只识别才标）；`identify` 发元数据时的残缺与截断照常并入。
    for flag in described.quality {
        if flag != QualityFlag::Encrypted && !outcome.quality.contains(&flag) {
            outcome.quality.push(flag);
        }
    }
    outcome.stats.omitted_bytes = outcome
        .stats
        .omitted_bytes
        .saturating_add(described.stats.omitted_bytes);
    outcome.stats.truncated_texts = outcome
        .stats
        .truncated_texts
        .saturating_add(described.stats.truncated_texts);
    if package.integrity == Integrity::Mismatch
        && !outcome.quality.contains(&QualityFlag::PartialFailure)
    {
        outcome.quality.push(QualityFlag::PartialFailure);
    }
    outcome.password_index = Some(index);
    Ok(outcome)
}

/// 加密的 OOXML 带 OOXML 的扩展名（docx、pptx、xlsx 各族）是正常情形，不算扩展名不符；其余按 OLE 比对。
fn encrypted_mismatch(hint: Option<&str>) -> bool {
    let ooxml = hint.is_some_and(|hint| {
        matches!(
            magic::extension_family(hint),
            Some(MagicFamily::Docx | MagicFamily::Pptx)
        ) || matches!(hint, "xlsx" | "xlsm" | "xlsb")
    });
    !ooxml && magic::extension_mismatch(hint, Some(MagicFamily::Ole))
}

/// 只识别（`clairmap.identify`：加密方式的元数据、流名，标 `encrypted`），再加上 `extra` 里的质量标记。
fn identify<S, Sink>(
    source: &mut SeekableInput<S>,
    sink: &mut Sink,
    blocks: &mut BlockEmitter<'_, Sink>,
    context: &ParserContext<'_>,
    streams: Option<&[String]>,
    mismatch: bool,
    extra: &[QualityFlag],
) -> Result<Outcome, ConnError>
where
    S: BlockSource,
    Sink: IrSink + HeadSink,
{
    let mut outcome = super::identify_ole(
        source,
        sink,
        blocks,
        context.task,
        OleSubtype::EncryptedOffice,
        streams,
        mismatch,
    )?;
    for flag in extra {
        if !outcome.quality.contains(flag) {
            outcome.quality.push(*flag);
        }
    }
    Ok(outcome)
}

/// 口令对但数据坏（`EncryptedPackage` 读不出或比声明的短）：只识别的内容照发，以 `failed` 结束（D63 第 2 点）。
fn broken<S, Sink>(
    source: &mut SeekableInput<S>,
    sink: &mut Sink,
    blocks: &mut BlockEmitter<'_, Sink>,
    context: &ParserContext<'_>,
    streams: Option<&[String]>,
    mismatch: bool,
) -> Result<Outcome, ConnError>
where
    S: BlockSource,
    Sink: IrSink + HeadSink,
{
    let mut outcome = identify(
        source,
        sink,
        blocks,
        context,
        streams,
        mismatch,
        &[QualityFlag::PartialFailure],
    )?;
    outcome.status = DoneStatus::Failed;
    Ok(outcome)
}

/// 读复合文档里的一个流（至多 `max` 字节）进清零缓冲。缓冲按流的长度一次分配，读的过程中不扩容、不留副本。
fn read_stream<S: BlockSource>(
    source: &mut SeekableInput<S>,
    name: &str,
    max: u64,
) -> Result<Stream, ConnError> {
    super::rewind(source)?;
    let result = {
        let Ok(mut compound) = cfb::CompoundFile::open(&mut *source) else {
            return Ok(Stream::Unreadable);
        };
        // 名字按根存储下的相对路径解析（`cfb` 的路径规则）。
        let Ok(mut stream) = compound.open_stream(name) else {
            return Ok(Stream::Unreadable);
        };
        let len = stream.len();
        if len > max {
            return Ok(Stream::TooLarge(len));
        }
        let Ok(capacity) = usize::try_from(len) else {
            return Ok(Stream::TooLarge(len));
        };
        let mut bytes = Zeroizing::new(Vec::new());
        if bytes.try_reserve_exact(capacity).is_err() {
            return Ok(Stream::TooLarge(len));
        }
        bytes.resize(capacity, 0);
        match stream.read_exact(&mut bytes) {
            Ok(()) => Ok(Stream::Bytes(bytes)),
            Err(_) => Err(len),
        }
    };
    match result {
        Ok(stream) => Ok(stream),
        Err(len) if source.quota_exhausted() => Ok(Stream::Quota(len)),
        Err(_) => {
            // 不是配额：复合文档的扇区链坏了（会话本身断了的话，下一帧照样报错）。
            let _ = source.seek(SeekFrom::Start(0));
            Ok(Stream::Unreadable)
        }
    }
}
