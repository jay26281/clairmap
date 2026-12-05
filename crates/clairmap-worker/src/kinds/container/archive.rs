//! `clairmap.archive`：zip、7z、rar、tar、gzip、bzip2、xz（ADR-0036 D60 第 1、7 点，D65）。
//!
//! 处理一个容器任务：解出成员清单（`member` 块：名字、大小、压缩后大小、修改时间、是否加密），把每个成员交给
//! [`ChildSink`] 作为子文件发回（子文件由核心入库、再作为新任务解析）；成员名按 [`crate::kinds::text::encoding`] 的规则判定
//! 编码（D64，见 [`name`]）。加密的成员逐个试 [`passwords::Candidates`]，可用了就在返回的 [`ArchiveReport::password_index`]
//! 里报下标；都不对以 `password_required` 结束（D63）。炸弹特征（单成员超过 64 MiB 且超过压缩后字节的 1,000 倍、ZIP 条目
//! 区间重叠）整份以 `done.status = archive_limit` 结束（D62 第 2 点）；分卷压缩包以 `ok` 结束并带质量标记 `multi_volume`
//! （D65 第 5 点，只列出了本卷）。
//!
//! # 子模块
//!
//! | 文件 | 内容 |
//! |---|---|
//! | `name.rs` | 成员名的编码判定（ZIP / tar / 7z，D64） |
//! | `codec.rs` | 区间读取、炸弹判定、各压缩格式的解码器、口令的字节形式 |
//! | `zip.rs` | ZIP（中央目录、ZIP64、分卷标志、重叠检测、ZipCrypto 与 WinZip AES） |
//! | `sevenz.rs` | 7z（头部、文件夹 coder 链、AES 与加密头部） |
//! | `tar.rs` | tar（含 PAX / GNU 长名、符号链接与硬链接）与 tar.gz / tar.bz2 / tar.xz、单文件压缩 |
//!
//! # 接口的边界（第 0 步冻结）
//!
//! 入口调用 [`parse_with_report`]：除 `Outcome` 外返回 [`ArchiveReport`]（可用的候选口令下标），同一个下标也写进了
//! `Outcome.password_index`。炸弹与分卷直接体现在 `Outcome` 里（结束方式与质量标记）。
//!
//! # 成员数据的读取方式
//!
//! 每个回传的子文件先解一遍（[`codec::drain`]）：计数、算 CRC、判炸弹、核对自报长度；对上了再解第二遍、经
//! [`ChildSink`] 发出（`child` 帧不带哈希，发射器边发边算 SHA-256，D65 第 2 点）。对 ZIP 这样每个成员独立可寻址的格式，
//! 两遍是正确性所需（自报长度小于实际时不能先发出）；对 tar 系列与单文件压缩，第一遍就是唯一的一遍（成员长度由 tar 头
//! 或解压结果本身给出）。7z 的固实文件夹按整个文件夹解一遍验证、再解一遍发出，不按成员重复解压。

use clairmap_contracts::ir::{BlockKind, ChildRelation, Locator, MemberEntry, QualityFlag};
use clairmap_contracts::worker::MagicFamily;
use clairmap_contracts::worker::{DoneStats, DoneStatus};
use std::io::Read;

use crate::frame::{ConnError, IrSink};
use crate::kinds::text::blocks::{BlockEmitter, BlockNo, BlockSpec};

use super::emit::{ChildOutcome, ChildSink, ChildSpec};
use super::input::{BlockSource, SeekableInput};
use super::{Outcome, ParserContext};

pub(crate) mod codec;
pub(crate) mod name;
pub(crate) mod sevenz;
pub(crate) mod tar;
pub(crate) mod zip;

#[cfg(test)]
mod tests;

/// 压缩包格式（来自魔数族；`zip` 含 jar、war、ear、epub 这类普通压缩包）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArchiveFormat {
    Zip,
    SevenZip,
    /// RAR：转给 [`super::rar::parse_with_report`]。
    Rar,
    Tar,
    Gzip,
    Bzip2,
    Xz,
}

impl ArchiveFormat {
    /// 由魔数族给出：只有压缩格式的族才归 `clairmap.archive`；其余为 `None`。
    pub(crate) fn for_family(family: MagicFamily) -> Option<Self> {
        match family {
            MagicFamily::Zip => Some(ArchiveFormat::Zip),
            MagicFamily::SevenZip => Some(ArchiveFormat::SevenZip),
            MagicFamily::Rar => Some(ArchiveFormat::Rar),
            MagicFamily::Tar => Some(ArchiveFormat::Tar),
            MagicFamily::Gzip => Some(ArchiveFormat::Gzip),
            MagicFamily::Bzip2 => Some(ArchiveFormat::Bzip2),
            MagicFamily::Xz => Some(ArchiveFormat::Xz),
            _ => None,
        }
    }
}

/// `Outcome` 之外要交给调用方的事（见模块说明“接口的边界”）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ArchiveReport {
    /// 可用的候选口令在 `task.passwords` 里的下标（`done.password_index`；D63 第 1 点）。没有可用口令时为 `None`。
    pub(crate) password_index: Option<u32>,
}

/// 一个子格式的解析结果：`Outcome` 与报告。
pub(crate) struct Parsed {
    pub(crate) outcome: Outcome,
    pub(crate) report: ArchiveReport,
}

/// 解析一个压缩包。产出：`member` 块（清单）与可选的 `metadata` 块；每个能解出的成员经 `children` 发出。返回
/// （[`Outcome`]，[`ArchiveReport`]）：`ok`（全部成员都解出了）、`password_required`（加密的成员用 `context.passwords`
/// 都没解开；已解出的成员照常发出，可用的口令下标在报告里，也写进了 `Outcome.password_index`）、`archive_limit`
/// （炸弹特征）；或 `unsupported`（细分后认出但本版没有解析器；`redirect_to` 是细分族）。
pub(crate) fn parse_with_report<S, Sink, Children>(
    source: &mut SeekableInput<S>,
    format: ArchiveFormat,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    children: &mut Children,
    context: &ParserContext<'_>,
) -> Result<(Outcome, ArchiveReport), ConnError>
where
    S: BlockSource,
    Sink: IrSink,
    Children: ChildSink,
{
    if format == ArchiveFormat::Rar {
        // RAR 归轨道 A2（`rar.rs`）：报告与这里同形，可用的候选口令下标已在 `Outcome.password_index` 里。
        let (outcome, report) =
            super::rar::parse_with_report(source, emitter, sink, children, context)?;
        return Ok((
            outcome,
            ArchiveReport {
                password_index: report.password_index,
            },
        ));
    }
    let mut emit = Emit::new(emitter, sink, children, context.task.limits.max_string);
    let parsed = match format {
        ArchiveFormat::Zip => zip::parse(source, &mut emit, context)?,
        ArchiveFormat::SevenZip => sevenz::parse(source, &mut emit, context)?,
        ArchiveFormat::Rar => unreachable!("RAR 在前面处理"),
        ArchiveFormat::Tar => tar::parse_tar(source, &mut emit)?,
        ArchiveFormat::Gzip | ArchiveFormat::Bzip2 | ArchiveFormat::Xz => {
            tar::parse_compressed(source, format, &mut emit, context)?
        }
    };
    let mut outcome = emit.finish(parsed.outcome);
    // 可用的候选口令下标同时写进 `Outcome.password_index`（入口从这里取，填 `done.password_index`）。
    outcome.password_index = parsed.report.password_index;
    Ok((outcome, parsed.report))
}

/// 解析器侧共用的发射口：`member` / `metadata` 块与子文件，外加本容器自己的质量标记与统计。
/// 名称在这里统一截到 `max_string`（核心对 `locator.member` 与子文件名按它复核）。
pub(crate) struct Emit<'a, 'e, Sink: IrSink, Children: ChildSink> {
    blocks: &'a mut BlockEmitter<'e, Sink>,
    sink: &'a mut Sink,
    children: &'a mut Children,
    max_string: usize,
    /// 名称被截断过（记一次 `truncated`）。
    pub(crate) truncated_names: u32,
}

impl<'a, 'e, Sink: IrSink, Children: ChildSink> Emit<'a, 'e, Sink, Children> {
    pub(crate) fn new(
        blocks: &'a mut BlockEmitter<'e, Sink>,
        sink: &'a mut Sink,
        children: &'a mut Children,
        max_string: u32,
    ) -> Self {
        Self {
            blocks,
            sink,
            children,
            max_string: usize::try_from(max_string).unwrap_or(usize::MAX),
            truncated_names: 0,
        }
    }

    /// 发一个条目块（目录、链接、跳过的条目也发）。返回块号；发射器到了上限时为 `None`。
    pub(crate) fn member(&mut self, member: &Member) -> Result<Option<BlockNo>, ConnError> {
        let mut name = member.name.clone();
        if name.truncate_to(self.max_string) {
            self.truncated_names = self.truncated_names.saturating_add(1);
        }
        // 核心拒收含 NUL 的字符串；块文本里的 NUL 由 IrEmitter 去掉并计数，定位里这里先去掉，
        // 两份保持一致（NUL 不出现在合法的成员名里，属恶意输入）。
        let mut locator_name = name.text.clone();
        locator_name.retain(|ch| ch != '\0');
        let locator = Locator {
            member: Some(locator_name),
            ..Locator::default()
        };
        let kind = BlockKind::Member {
            entry: member.entry,
            size: member.size,
            packed_size: member.packed_size,
            modified: member.modified,
            encrypted: member.encrypted,
        };
        self.blocks
            .emit(self.sink, BlockSpec::new(kind, name.text, locator))
    }

    /// 发一块元数据（压缩包注释等）。
    pub(crate) fn metadata(&mut self, name: &str, text: String) -> Result<(), ConnError> {
        let kind = BlockKind::Metadata {
            name: name.to_owned(),
        };
        self.blocks
            .emit(self.sink, BlockSpec::new(kind, text, Locator::default()))?;
        Ok(())
    }

    /// 回传一个子文件。`data` 必须恰好给出 `size` 字节（调用方已先验证过）。
    pub(crate) fn child(
        &mut self,
        member: &Member,
        size: u64,
        data: &mut dyn Read,
    ) -> Result<ChildOutcome, ConnError> {
        let spec = self.spec(member, size);
        self.children.emit(spec, data)
    }

    /// 预算不够时只计略去（不读 `data`）：`ChildSink::emit` 在 `reserve` 不满足时不发帧、只计略去。
    pub(crate) fn child_omitted(
        &mut self,
        member: &Member,
        size: u64,
    ) -> Result<ChildOutcome, ConnError> {
        let spec = self.spec(member, size);
        self.children.emit(spec, &mut std::io::empty())
    }

    /// 子文件预算还够不够（`max_children` 与 `max_child_bytes`）。
    pub(crate) fn can_send(&mut self, size: u64) -> bool {
        self.children.reserve(size)
    }

    fn spec(&mut self, member: &Member, size: u64) -> ChildSpec {
        let mut name = member.name.clone();
        if name.truncate_to(self.max_string) {
            self.truncated_names = self.truncated_names.saturating_add(1);
        }
        ChildSpec {
            name: name.text,
            name_raw: name.raw,
            name_encoding: name.encoding,
            relation: ChildRelation::ArchiveMember,
            modified: member.modified,
            size,
        }
    }

    /// 把解析器自己的计数并进 `Outcome`：`status`、质量标记（去重后的 `truncated`）、统计。
    pub(crate) fn finish(&mut self, mut outcome: Outcome) -> Outcome {
        if self.truncated_names > 0 {
            push_flag(&mut outcome.quality, QualityFlag::Truncated);
            outcome.stats.truncated_texts = outcome
                .stats
                .truncated_texts
                .saturating_add(self.truncated_names);
        }
        outcome
    }
}

/// 一个条目：`member` 块与（文件时）回传子文件共用的信息。
pub(crate) struct Member {
    pub(crate) name: name::DecodedName,
    pub(crate) entry: MemberEntry,
    /// 解压后的字节数（容器声明，untrusted）。
    pub(crate) size: Option<u64>,
    /// 压缩后的字节数。
    pub(crate) packed_size: Option<u64>,
    /// 修改时间（Unix 毫秒）。
    pub(crate) modified: Option<i64>,
    /// 是否加密；容器看不出来时 `None`。
    pub(crate) encrypted: Option<bool>,
}

impl Member {
    /// 普通文件条目。
    pub(crate) fn file(name: name::DecodedName, size: u64, packed_size: u64) -> Self {
        Self {
            name,
            entry: MemberEntry::File,
            size: Some(size),
            packed_size: Some(packed_size),
            modified: None,
            encrypted: None,
        }
    }

    /// 目录条目。
    pub(crate) fn dir(name: name::DecodedName) -> Self {
        Self {
            name,
            entry: MemberEntry::Dir,
            size: None,
            packed_size: None,
            modified: None,
            encrypted: None,
        }
    }

    /// 符号链接或硬链接（只列出，不跟随）。
    pub(crate) fn link(name: name::DecodedName) -> Self {
        Self {
            name,
            entry: MemberEntry::Link,
            size: None,
            packed_size: None,
            modified: None,
            encrypted: None,
        }
    }

    /// 归不了类的条目（设备、FIFO、反条目等）。
    pub(crate) fn other(name: name::DecodedName) -> Self {
        Self {
            name,
            entry: MemberEntry::Other,
            size: None,
            packed_size: None,
            modified: None,
            encrypted: None,
        }
    }
}

/// 质量标记去重追加。
pub(crate) fn push_flag(quality: &mut Vec<QualityFlag>, flag: QualityFlag) {
    if !quality.contains(&flag) {
        quality.push(flag);
    }
}

/// 由状态、质量标记与报告构造 [`Parsed`]（`stats` 由发射器汇总，这里只放解析器自己的计数）。
pub(crate) fn parsed(
    status: DoneStatus,
    mut quality: Vec<QualityFlag>,
    report: ArchiveReport,
    stats: DoneStats,
) -> Parsed {
    // 顺序固定，与 text 种类一致：partial_failure、unparsed_format、password_required、truncated，其余按出现顺序。
    let mut ordered = Vec::with_capacity(quality.len());
    for flag in [
        QualityFlag::PartialFailure,
        QualityFlag::UnparsedFormat,
        QualityFlag::PasswordRequired,
        QualityFlag::Truncated,
    ] {
        if quality.contains(&flag) {
            ordered.push(flag);
        }
    }
    for flag in quality.drain(..) {
        push_flag(&mut ordered, flag);
    }
    Parsed {
        outcome: Outcome {
            status,
            redirect_to: None,
            quality: ordered,
            stats,
            password_index: None,
        },
        report,
    }
}

/// 一个解压 / 解密尝试的结论（ZIP、7z 的候选口令循环用）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TryResult {
    /// 口令不对（校验值不符）。
    WrongPassword,
    /// 校验值过了但数据坏（CRC、认证码或长度不符）：按 D63 是 `failed`，不是等口令。
    BadData,
    /// 成员数据坏（长度、CRC 或格式不符）：不回传该成员，容器标 `partial_failure`，照常结束（D62 第 2 点）。
    Corrupt,
    /// 炸弹特征。
    Bomb,
    /// 本版没有这个方法 / 编码器的解码器。
    Unsupported,
    /// 取数配额用尽。
    Quota,
}

/// 把子格式返回的 [`TryResult`] 中与整个容器有关的部分并进解析状态：
/// 炸弹 → `archive_limit`；口令不对 → 等口令；数据坏 → `failed`。
pub(crate) struct Verdict {
    pub(crate) bomb: bool,
    pub(crate) need_password: bool,
    /// 已确认口令可用但数据坏（D63 第 2 点）：整份 `failed`。
    pub(crate) data_failure: bool,
    /// 某个成员的数据坏（没有解密的歧义）：不回传它，容器标 `partial_failure`。
    pub(crate) corrupt: bool,
    pub(crate) unsupported: bool,
    pub(crate) quota: bool,
}

impl Verdict {
    pub(crate) fn new() -> Self {
        Self {
            bomb: false,
            need_password: false,
            data_failure: false,
            corrupt: false,
            unsupported: false,
            quota: false,
        }
    }

    pub(crate) fn observe(&mut self, result: TryResult) {
        match result {
            TryResult::WrongPassword => self.need_password = true,
            TryResult::BadData => self.data_failure = true,
            TryResult::Corrupt => self.corrupt = true,
            TryResult::Bomb => self.bomb = true,
            TryResult::Unsupported => self.unsupported = true,
            TryResult::Quota => self.quota = true,
        }
    }

    /// 结束方式：炸弹 → `archive_limit`（核心记原因 `archive_limit`，不重试）；数据坏 → `failed`；
    /// 还要口令 → `password_required`；否则 `ok`。
    pub(crate) fn status(&self) -> DoneStatus {
        if self.bomb {
            DoneStatus::ArchiveLimit
        } else if self.data_failure {
            DoneStatus::Failed
        } else if self.need_password {
            DoneStatus::PasswordRequired
        } else {
            DoneStatus::Ok
        }
    }

    /// 由判定汇总质量标记。
    pub(crate) fn quality(&self) -> Vec<QualityFlag> {
        let mut quality = Vec::new();
        if self.need_password {
            push_flag(&mut quality, QualityFlag::PasswordRequired);
        }
        if self.corrupt || self.unsupported {
            push_flag(&mut quality, QualityFlag::PartialFailure);
        }
        if self.quota {
            push_flag(&mut quality, QualityFlag::Truncated);
        }
        quality
    }

    /// 报告（还没有可用的口令下标）。
    pub(crate) fn report(&self) -> ArchiveReport {
        ArchiveReport::default()
    }
}
