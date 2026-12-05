//! RAR 压缩包（ADR-0036 D65 第 4 点）：`clairmap.archive` 的 RAR 分支单独成文件，归 RAR 轨道（A2）。解压用 UnRAR 7.3.2
//! （打过补丁的源码在 `native/unrar/`，薄层在 `native/shim/`，由 `build.rs` 编成静态库；RAR4 与 RAR5 都在这里）。
//!
//! # 流程
//!
//! 1. 经 [`SeekableInput`] 按段取数，交给薄层的读回调——UnRAR 的文件层已被补丁换成回调，不打开任何文件；
//! 2. 打开（读全部头部）：头部加密时按候选口令逐个试（D63）；分卷的只列不解（D65 第 5 点）；
//! 3. 逐个条目发 `member` 块：目录、链接、服务记录（压缩包注释、NTFS 流、ACL 等）、被跳过的都列（D61 第 5 点）；
//!    文件成员解出后经 [`ChildSink`] 回传，名称按 D64 第 2 点从头部里的原始字节解码、与平台无关（[`name`]），时间取
//!    头部里的原始记录、按 UTC 换算（[`time`]，D65 第 4 点“时间原样显示”）。
//!
//! # 成员内容的读取方式
//!
//! UnRAR 的解出是“推”的（写回调），[`ChildSink::emit`] 是“拉”的（`Read`），worker 又不能建线程，所以每个回传的成员
//! 先解进内存（自报长度超过 [`SPOOL_MAX_BYTES`] 的只列不传），核对长度后整段交给发射器——它边发边算 SHA-256，
//! `child` 帧不带哈希（D65 第 2 点）。解的时候就在算炸弹与长度：
//! - 单个成员已解出超过 64 MiB **且**超过压缩后字节的 1,000 倍即判炸弹，立即停，整份以 `done.status = archive_limit`
//!   结束（与 `archive.rs` 同一种报法：核心记原因 `archive_limit`、不重试；D62 第 2 点）；
//! - 实际解出多于或少于自报长度的成员不回传，标 `partial_failure`；
//! - 头部声明的字典超过内存预算（[`MEM_LIMIT_BYTES`]）的成员不解出，标 `partial_failure`；
//! - 子文件预算（`max_children`、`max_child_bytes`）不够的成员只列不传，标 `truncated`。
//!
//! # 口令（D63）
//!
//! 候选逐个试：被压缩包明确拒绝（有校验值）是“口令不对”；没有校验值时错口令表现为数据损坏，所以只要还有候选就接着试，
//! 都试完仍是数据损坏按“等口令”结束（`password_required`；可能其实只是数据坏，分不开，按可能性大的报）。
//! 口令被校验值确认过、数据却坏了，才是“口令对但数据坏”，整份 `failed`（D63 第 2 点，与 `archive.rs` 一致）。
//! 部分加密的先解未加密成员；可用的候选下标在 [`RarReport::password_index`] 里，也写进了 `Outcome.password_index`
//! （入口从这里取，填 `done.password_index`）。
//!
//! # 子模块
//!
//! | 文件 | 内容 |
//! |---|---|
//! | `ffi.rs` | 薄层的 Rust 镜像——worker 里**唯一**写 `unsafe` 的文件（ADR-0036 D65 第 4 点，`cargo xtask arch` 的白名单） |
//! | `shim.rs` | 安全包装与解压后端的接口（单元测试用假的后端走同一条解析逻辑） |
//! | `name.rs` | 成员名的解码（D64 第 2 点） |
//! | `time.rs` | 原始时间 → Unix 毫秒（按 UTC） |
//! | `tests.rs` | 入库样本的测试 |
//!
//! [`super::archive::parse_with_report`] 在 `ArchiveFormat::Rar` 分支上调用这里的 [`parse_with_report`]（与 A1 的
//! `archive.rs` 同一个边界）。分卷压缩包只列不解，质量标记 `multi_volume`（D65 第 5 点）。

mod ffi;
mod name;
mod shim;
#[cfg(test)]
mod tests;
mod time;

use std::io::{self, Read, Seek, SeekFrom};

use clairmap_contracts::ir::{BlockKind, ChildRelation, Locator, MemberEntry, QualityFlag};
use clairmap_contracts::worker::{DoneStats, DoneStatus};

use crate::frame::{ConnError, IrSink};
use crate::kinds::text::blocks::{BlockEmitter, BlockSpec};

use super::emit::{ChildOutcome, ChildSink, ChildSpec};
use super::input::{BlockSource, SeekableInput};
use super::{Outcome, ParserContext};

use shim::{Backend, Status};

/// 自解压包里找 RAR 签名的最长扫描范围（与 UnRAR 自己的缺省一致）。
const MAX_SFX_SCAN: u64 = 4 << 20;

/// 压缩成员字典的内存预算（任务给的缺省值 1 GiB）：头部声明的字典超过它的成员不解出。同一个值也交给 UnRAR 作分配上限。
pub(crate) const MEM_LIMIT_BYTES: u64 = 1 << 30;

/// 单个成员在内存里的上限（见模块说明“成员内容的读取方式”）：自报长度超过它的成员只列不传，标 `truncated`。
/// worker 的内存上限缺省 2048 MiB：字典至多 1 GiB，再加这一份，留有余量。
pub(crate) const SPOOL_MAX_BYTES: u64 = 512 << 20;

/// 单个成员的炸弹阈值：已解出的字节超过它（D62 第 2 点）。
pub(crate) const MEMBER_BOMB_BYTES: u64 = 64 << 20;
/// 炸弹判定里的压缩比（D62 第 2 点）。
pub(crate) const BOMB_RATIO: u64 = 1000;

/// 压缩包注释至多取这么多字节（再受单块文本上限约束）。
const COMMENT_MAX_BYTES: u64 = 1 << 20;

/// `Outcome` 之外要交给调用方的事（与 `archive.rs` 的 `ArchiveReport` 同形）。炸弹与分卷不在这里：前者是
/// `Outcome.status = archive_limit`，后者是质量标记 `multi_volume`。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct RarReport {
    /// 可用的候选口令在 `task.passwords` 里的下标（`done.password_index`；D63 第 1 点）。没有可用口令时为 `None`。
    pub(crate) password_index: Option<u32>,
}

/// 解析一个 RAR 压缩包（RAR4 与 RAR5 都在这里）。产出：成员清单的 `member` 块、每个能解出的成员经 `children` 发出；
/// 返回（[`Outcome`]，[`RarReport`]）：`ok`（全部成员都解出了）、`password_required`（加密的成员用 `context.passwords`
/// 都没解开；已解出的成员照常发出，可用的候选下标在报告里，也写进了 `Outcome.password_index`）、`archive_limit`
/// （炸弹特征）；分卷的只列不解、质量标记 `multi_volume`。打开失败或口令对而数据坏是 `failed`。
pub(crate) fn parse_with_report<S, Sink, Children>(
    source: &mut SeekableInput<S>,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    children: &mut Children,
    context: &ParserContext<'_>,
) -> Result<(Outcome, RarReport), ConnError>
where
    S: BlockSource,
    Sink: IrSink,
    Children: ChildSink,
{
    let mut backend = shim::Unrar::new(source.len(), MAX_SFX_SCAN, MEM_LIMIT_BYTES);
    run(&mut backend, source, emitter, sink, children, context)
}

/// 解析主体，只经 [`Backend`] 碰解压器（真实现是 UnRAR；测试用假的后端）。
fn run<B, S, Sink, Children>(
    backend: &mut B,
    source: &mut SeekableInput<S>,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    children: &mut Children,
    context: &ParserContext<'_>,
) -> Result<(Outcome, RarReport), ConnError>
where
    B: Backend,
    S: BlockSource,
    Sink: IrSink,
    Children: ChildSink,
{
    let passwords: Vec<&[u8]> = context
        .passwords
        .iter()
        .map(|(_, password)| password.as_bytes())
        .collect();
    let max_string = usize::try_from(context.task.limits.max_string).unwrap_or(usize::MAX);
    let mut pass = Pass {
        backend,
        source,
        passwords: &passwords,
        emitter,
        sink,
        children,
        max_string,
        state: State::default(),
    };
    let opened = pass.open()?;
    let opened = match opened {
        Ok(opened) => opened,
        Err(error) => return Ok(finish(&pass.state, Err(error))),
    };
    pass.list_and_extract(&opened)?;
    if pass.source.quota_exhausted() {
        pass.state.truncated = true;
    }
    Ok(finish(&pass.state, Ok(opened)))
}

/// 一次解析里共用的几端与累计。`'e` 是借用各端的时长，`'a` 是 `BlockEmitter` 自己的参数（它对 `'a` 不变，得分开写）。
struct Pass<'e, 'a, B, S, Sink, Children>
where
    B: Backend,
    S: BlockSource,
    Sink: IrSink,
    Children: ChildSink,
{
    backend: &'e mut B,
    source: &'e mut SeekableInput<S>,
    /// 候选口令的 UTF-8 字节（只借用，不存副本）。
    passwords: &'e [&'e [u8]],
    emitter: &'e mut BlockEmitter<'a, Sink>,
    sink: &'e mut Sink,
    children: &'e mut Children,
    /// 非正文字符串的限额（成员名截到它）。
    max_string: usize,
    state: State,
}

impl<B, S, Sink, Children> Pass<'_, '_, B, S, Sink, Children>
where
    B: Backend,
    S: BlockSource,
    Sink: IrSink,
    Children: ChildSink,
{
    /// 打开并读全部头部。读回调失败而不是配额用尽时会话已经断了，按协议错误结束。
    fn open(&mut self) -> Result<Result<shim::Opened, shim::OpenError>, ConnError> {
        let mut read = |offset: u64, out: &mut [u8]| read_range(self.source, offset, out);
        let opened = self.backend.open(&mut read, self.passwords);
        if let Err(error) = &opened {
            self.check_io_error(error.status)?;
        }
        Ok(opened)
    }

    /// 逐个条目发 `member` 块并解出能解的。
    fn list_and_extract(&mut self, opened: &shim::Opened) -> Result<(), ConnError> {
        self.state.multipart = opened.volume;
        // 上一个文件条目的展示名：NTFS 流（STM 服务记录）挂在它下面
        let mut owner: Option<name::DecodedName> = None;
        for index in 0..self.backend.count() {
            let Some(raw) = self.backend.entry(index) else {
                self.state.partial_failure = true;
                continue;
            };
            let service = raw.is_service.then(|| service_kind(&raw));
            // 快速打开与恢复记录是技术性的服务记录，没有用户内容：不列
            if matches!(service, Some(ServiceKind::Technical)) {
                continue;
            }
            let mut decoded = decode_name(&raw, owner.as_ref(), service);
            if decoded.truncate_to(self.max_string) {
                self.state.truncated_names = self.state.truncated_names.saturating_add(1);
            }
            let member = Member::new(&raw, decoded, &mut self.state, self.max_string);
            self.emit_member(&member)?;

            if opened.volume || raw.is_dir || raw.link_type != ffi::LINK_NONE {
                continue; // 分卷只列不解；目录与链接只列不跟随
            }
            if !raw.is_service {
                owner = Some(member.name.clone());
            }
            match service {
                Some(ServiceKind::Comment) => self.extract_comment(index, &raw)?,
                Some(ServiceKind::Stream) | None => self.transfer(index, &raw, &member)?,
                Some(ServiceKind::Other) | Some(ServiceKind::Technical) => {}
            }
            if self.state.bomb {
                break; // 炸弹特征一经发现，整份以 archive_limit 结束，不再往下解
            }
        }
        Ok(())
    }

    fn emit_member(&mut self, member: &Member) -> Result<(), ConnError> {
        // 核心拒收含 NUL 的字符串：块文本里的 NUL 由 IrEmitter 去掉并计数，定位里这里先去掉，两份保持一致
        let mut locator_name = member.text.clone();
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
        self.emitter
            .emit(
                self.sink,
                BlockSpec::new(kind, member.text.clone(), locator),
            )
            .map(|_| ())
    }

    /// 回传一个文件类条目（文件成员或 NTFS 流）。
    fn transfer(
        &mut self,
        index: usize,
        raw: &shim::Entry,
        member: &Member,
    ) -> Result<(), ConnError> {
        let Some(size) = member.size else {
            self.state.partial_failure = true; // 自报长度不可信，没法向核心承诺长度
            return Ok(());
        };
        if raw.dict_size > MEM_LIMIT_BYTES {
            self.state.partial_failure = true; // 字典超过内存预算：跳过该成员
            return Ok(());
        }
        if !self.children.reserve(size) {
            // 子文件预算不够：只列不传（发射器记略去）
            self.children
                .emit(member.child_spec(size), &mut io::empty())?;
            self.state.truncated = true;
            return Ok(());
        }
        if size > SPOOL_MAX_BYTES {
            self.emitter.note_omitted(size);
            self.state.truncated = true;
            return Ok(());
        }
        let mut spool = Spool::new(size, raw.pack_size);
        let extracted = {
            let mut read = |offset: u64, out: &mut [u8]| read_range(self.source, offset, out);
            let mut write = |chunk: &[u8]| spool.push(chunk);
            self.backend
                .extract(&mut read, self.passwords, index, &mut write)
        };
        self.check_io_error(extracted.status)?;
        match spool.stop {
            Some(Stop::Bomb) => {
                self.state.bomb = true;
                return Ok(());
            }
            Some(Stop::SizeMismatch) | Some(Stop::NoMemory) => {
                self.state.partial_failure = true;
                return Ok(());
            }
            None => {}
        }
        match extracted.status {
            Status::Ok if spool.bytes.len() as u64 != size => {
                self.state.partial_failure = true; // 解出的少于自报长度：不回传
            }
            Status::Ok => {
                if let Some(index) = extracted.password_index {
                    self.state.note_password(index);
                }
                let outcome = self
                    .children
                    .emit(member.child_spec(size), &mut spool.bytes.as_slice())?;
                if matches!(outcome, ChildOutcome::Omitted { .. }) {
                    self.state.truncated = true;
                }
            }
            Status::WrongPassword | Status::NeedPassword => self.state.need_password = true,
            Status::DataError if raw.is_encrypted => {
                if extracted.password_verified {
                    self.state.data_failure = true;
                } else {
                    self.state.need_password = true;
                }
            }
            Status::IoError => self.state.truncated = true, // 取数配额用尽
            _ => self.state.partial_failure = true,
        }
        Ok(())
    }

    /// 读回调失败且不是配额用尽：会话已经断了。
    fn check_io_error(&self, status: Status) -> Result<(), ConnError> {
        if status == Status::IoError && !self.source.quota_exhausted() {
            return Err(ConnError::Broken);
        }
        Ok(())
    }

    /// 压缩包注释（`CMT` 服务记录）解出来作为一个 `metadata` 块（名字 `comment`，与 ZIP 的注释同一个名字）。
    /// 解不出或是二进制的就算了：注释不是展开的主体，不影响结束方式。
    fn extract_comment(&mut self, index: usize, raw: &shim::Entry) -> Result<(), ConnError> {
        if !raw.size_defined
            || raw.size > COMMENT_MAX_BYTES
            || raw.dict_size > MEM_LIMIT_BYTES
            || (raw.is_encrypted && self.passwords.is_empty())
        {
            return Ok(());
        }
        let mut spool = Spool::new(raw.size, raw.pack_size);
        let extracted = {
            let mut read = |offset: u64, out: &mut [u8]| read_range(self.source, offset, out);
            let mut write = |chunk: &[u8]| spool.push(chunk);
            self.backend
                .extract_service(&mut read, self.passwords, index, &mut write)
        };
        self.check_io_error(extracted.status)?;
        if extracted.status != Status::Ok || spool.stop.is_some() {
            return Ok(());
        }
        let bytes = spool
            .bytes
            .strip_prefix(&[0xef, 0xbb, 0xbf])
            .unwrap_or(&spool.bytes);
        let text = crate::kinds::text::encoding::strict_utf8(bytes)
            .or_else(|| crate::kinds::text::encoding::strict_gb18030(bytes));
        if let Some(text) = text {
            self.emitter.emit(
                self.sink,
                BlockSpec::new(
                    BlockKind::Metadata {
                        name: "comment".to_owned(),
                    },
                    text,
                    Locator::default(),
                ),
            )?;
        }
        Ok(())
    }
}

/// 解析过程中的累计。
#[derive(Default)]
struct State {
    partial_failure: bool,
    truncated: bool,
    need_password: bool,
    /// 口令被校验值确认过、数据却坏了（D63 第 2 点）：整份 `failed`。
    data_failure: bool,
    bomb: bool,
    multipart: bool,
    truncated_names: u32,
    /// 候选下标 → 用它解开的成员数。
    password_hits: Vec<(u32, u32)>,
}

impl State {
    fn note_password(&mut self, index: u32) {
        match self
            .password_hits
            .iter_mut()
            .find(|(known, _)| *known == index)
        {
            Some((_, hits)) => *hits = hits.saturating_add(1),
            None => self.password_hits.push((index, 1)),
        }
    }

    /// 可用的候选下标：解开成员最多的那个（并列取下标小的）。
    fn password_index(&self) -> Option<u32> {
        self.password_hits
            .iter()
            .max_by_key(|(index, hits)| (*hits, u32::MAX - *index))
            .map(|(index, _)| *index)
    }
}

/// 由累计给出 `Outcome` 与报告。质量标记的顺序与 `text` 种类一致：`partial_failure`、`multi_volume`、`password_required`、
/// `truncated`。
///
/// 打开失败时：头部加密而没有可用口令是等口令（可能其实只是数据坏，分不开，按可能性大的报）；取数配额在找签名或读头部时
/// 用尽是 `failed` 加 `truncated`；其余是 `failed`。
fn finish(state: &State, opened: Result<shim::Opened, shim::OpenError>) -> (Outcome, RarReport) {
    if let Err(error) = opened {
        let mut quality = Vec::new();
        let status = match error.status {
            Status::NeedPassword | Status::WrongPassword => {
                quality.push(QualityFlag::PasswordRequired);
                DoneStatus::PasswordRequired
            }
            Status::DataError if error.header_encrypted => {
                quality.push(QualityFlag::PasswordRequired);
                DoneStatus::PasswordRequired
            }
            Status::IoError => {
                quality.push(QualityFlag::Truncated);
                DoneStatus::Failed
            }
            _ => DoneStatus::Failed,
        };
        return (
            Outcome {
                status,
                redirect_to: None,
                quality,
                stats: DoneStats::default(),
                password_index: None,
            },
            RarReport::default(),
        );
    }
    if state.bomb {
        // 炸弹特征：整份容器以 `archive_limit` 结束（与 `archive.rs` 同一种报法；核心不发 IR、不重试），不带质量标记。
        return (
            Outcome {
                status: DoneStatus::ArchiveLimit,
                redirect_to: None,
                quality: Vec::new(),
                stats: DoneStats::default(),
                password_index: None,
            },
            RarReport::default(),
        );
    }
    let status = if state.data_failure {
        DoneStatus::Failed
    } else if state.need_password {
        DoneStatus::PasswordRequired
    } else {
        DoneStatus::Ok
    };
    let mut quality = Vec::new();
    if state.partial_failure {
        quality.push(QualityFlag::PartialFailure);
    }
    if state.multipart {
        // 分卷压缩包（D65 第 5 点）：只列出了本卷；与 `archive.rs` 同一个标记，`doc show` 据此提示。
        quality.push(QualityFlag::MultiVolume);
    }
    if state.need_password {
        quality.push(QualityFlag::PasswordRequired);
    }
    if state.truncated {
        quality.push(QualityFlag::Truncated);
    }
    (
        Outcome {
            status,
            redirect_to: None,
            quality,
            stats: DoneStats {
                truncated_texts: state.truncated_names,
                ..DoneStats::default()
            },
            // 可用的候选下标同时写进 `Outcome.password_index`（入口从这里取，填 `done.password_index`）。
            password_index: state.password_index(),
        },
        RarReport {
            password_index: state.password_index(),
        },
    )
}

/// 从输入的 `offset` 处读到缓冲满或末尾（`SeekableInput::read` 一次只给一段之内的字节）。
fn read_range<S: BlockSource>(
    source: &mut SeekableInput<S>,
    offset: u64,
    out: &mut [u8],
) -> io::Result<usize> {
    source.seek(SeekFrom::Start(offset))?;
    let mut filled = 0;
    while filled < out.len() {
        match source.read(&mut out[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(filled)
}

/// 在字符边界上截到至多 `max` 字节；返回是否截断过。
fn truncate_text(text: &mut String, max: usize) -> bool {
    if text.len() <= max {
        return false;
    }
    let mut end = max;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    true
}

/// 服务记录的种类（按头部里的名字）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ServiceKind {
    /// 压缩包注释（`CMT`）。
    Comment,
    /// NTFS 备用数据流（`STM`），挂在 preceding 文件下面。
    Stream,
    /// 快速打开（`QO`）与恢复记录（`RR`）：技术性的，不列。
    Technical,
    /// 其余（ACL、所有者 `UOW`、病毒检查 `AV`、OS/2 扩展属性 `EA2` 等）：只列。
    Other,
}

fn service_kind(entry: &shim::Entry) -> ServiceKind {
    match trim_nul(&entry.name) {
        b"CMT" => ServiceKind::Comment,
        b"STM" => ServiceKind::Stream,
        b"QO" | b"RR" => ServiceKind::Technical,
        _ => ServiceKind::Other,
    }
}

fn trim_nul(mut bytes: &[u8]) -> &[u8] {
    while let Some((&first, rest)) = bytes.split_first() {
        if first != 0 {
            break;
        }
        bytes = rest;
    }
    while bytes.last() == Some(&0) {
        bytes = &bytes[..bytes.len() - 1];
    }
    bytes
}

/// 一个条目的解码结果：`member` 块与（回传时）子文件共用的信息。
struct Member {
    name: name::DecodedName,
    /// `member` 块的文本：成员路径；链接是“路径 -> 目标”（契约：链接目标在 `text` 里）。
    text: String,
    entry: MemberEntry,
    /// 解压后的字节数（容器声明，untrusted）；自报长度不可信时为 `None`。
    size: Option<u64>,
    packed_size: Option<u64>,
    modified: Option<i64>,
    encrypted: Option<bool>,
}

impl Member {
    fn new(
        raw: &shim::Entry,
        name: name::DecodedName,
        state: &mut State,
        max_string: usize,
    ) -> Self {
        let modified = time::unix_millis(&raw.mtime);
        let encrypted = Some(raw.is_encrypted);
        let (entry, size, packed_size, text) = if raw.is_dir {
            (MemberEntry::Dir, None, None, name.text.clone())
        } else if raw.link_type != ffi::LINK_NONE {
            let mut text = name.text.clone();
            if !raw.link_target.is_empty() {
                let target = name::decode_fallback(&raw.link_target);
                text.push_str(" -> ");
                text.push_str(&target.text);
            }
            if truncate_text(&mut text, max_string) {
                state.truncated_names = state.truncated_names.saturating_add(1);
            }
            (MemberEntry::Link, None, None, text)
        } else if raw.is_service {
            (
                MemberEntry::Other,
                raw.size_defined.then_some(raw.size),
                Some(raw.pack_size),
                name.text.clone(),
            )
        } else {
            (
                MemberEntry::File,
                raw.size_defined.then_some(raw.size),
                Some(raw.pack_size),
                name.text.clone(),
            )
        };
        Self {
            name,
            text,
            entry,
            size,
            packed_size,
            modified,
            encrypted,
        }
    }

    fn child_spec(&self, size: u64) -> ChildSpec {
        ChildSpec {
            name: self.name.text.clone(),
            name_raw: self.name.raw.clone(),
            name_encoding: self.name.encoding,
            relation: ChildRelation::ArchiveMember,
            modified: self.modified,
            size,
        }
    }
}

/// 条目的展示名：文件与目录按 D64；服务记录是类型名；NTFS 流是“宿主文件名:流名”。
fn decode_name(
    raw: &shim::Entry,
    owner: Option<&name::DecodedName>,
    service: Option<ServiceKind>,
) -> name::DecodedName {
    use clairmap_contracts::ir::NameEncoding;

    if matches!(service, Some(ServiceKind::Stream)) {
        let mut stream = if raw.format == 50 {
            name::decode_rar5(&raw.sub_data)
        } else {
            name::DecodedName {
                text: name::utf16le(&raw.sub_data),
                raw: (!raw.sub_data.is_empty()).then(|| raw.sub_data.clone()),
                encoding: (!raw.sub_data.is_empty()).then_some(NameEncoding::Utf16),
            }
        };
        if !stream.text.starts_with(':') {
            stream.text.insert(0, ':');
        }
        let Some(owner) = owner else {
            return stream;
        };
        // 宿主与流名同一种编码时无损字节可以接起来；否则只留展示名
        let same = matches!(
            (&owner.raw, &stream.raw),
            (Some(_), Some(_)) if owner.encoding == stream.encoding
        );
        return name::DecodedName {
            text: format!("{}{}", owner.text, stream.text),
            raw: if same {
                let mut bytes = owner.raw.clone().unwrap_or_default();
                bytes.extend_from_slice(stream.raw.as_deref().unwrap_or_default());
                Some(bytes)
            } else {
                None
            },
            encoding: if same { owner.encoding } else { None },
        };
    }
    if raw.format == 50 {
        name::decode_rar5(&raw.name)
    } else {
        let unicode = raw
            .has_unicode_name
            .then_some(raw.name_utf16.as_slice())
            .filter(|units| !units.is_empty());
        name::decode_rar4(&raw.name, unicode)
    }
}

/// 炸弹判定（D62 第 2 点）：已解出 `decoded` 字节，压缩后是 `packed` 字节。
fn is_bomb(decoded: u64, packed: u64) -> bool {
    decoded > MEMBER_BOMB_BYTES && decoded > packed.saturating_mul(BOMB_RATIO)
}

/// 写回调要求中止的原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    Bomb,
    /// 解出的字节数已经多于自报长度。
    SizeMismatch,
    /// 内存不够放这个成员。
    NoMemory,
}

/// 解进内存的一个成员，边解边算炸弹与长度。
struct Spool {
    bytes: Vec<u8>,
    declared: u64,
    packed: u64,
    stop: Option<Stop>,
}

impl Spool {
    fn new(declared: u64, packed: u64) -> Self {
        Self {
            bytes: Vec::new(),
            declared,
            packed,
            stop: None,
        }
    }

    /// 收一段解出的字节；返回 `false` 要求中止解出。
    fn push(&mut self, chunk: &[u8]) -> bool {
        if self.stop.is_some() {
            return false;
        }
        let total = (self.bytes.len() as u64).saturating_add(chunk.len() as u64);
        if total > self.declared {
            self.stop = Some(Stop::SizeMismatch);
            return false;
        }
        if is_bomb(total, self.packed) {
            self.stop = Some(Stop::Bomb);
            return false;
        }
        if self.bytes.try_reserve(chunk.len()).is_err() {
            self.stop = Some(Stop::NoMemory);
            return false;
        }
        self.bytes.extend_from_slice(chunk);
        true
    }
}
