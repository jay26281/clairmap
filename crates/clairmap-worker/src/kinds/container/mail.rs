//! `clairmap.mail`：eml、msg、mht / mhtml（ADR-0036 D66 第 2 点、D61 第 5、6 点、D64 第 3 点、PRS-005）。
//!
//! 处理一封邮件或一个网页存档：
//!
//! - 头信息为 `metadata`（发件人、收件人、抄送、密送、主题、日期、Message-ID、In-Reply-To、回复地址、Return-Path、
//!   Received 链（每条一个块）、X-Originating-IP、X-Mailer 等；RFC 2047 编码的头解码）；
//! - 正文：`text/plain` 按 `clairmap.text` 的分段规则输出 `paragraph`，`text/html` 复用 [`crate::kinds::text::html`] 的抽取；
//!   两者都有时都输出（`multipart/alternative` 里内容常常不同）；
//! - 附件、内嵌图片（`cid:`）与嵌套邮件（`message/rfc822`、msg 里嵌的 msg）回传为子文件，关系分别是 `attachment`、
//!   `embedded_image`、`attachment`；附件名按 D64 第 3 点解码（RFC 2047 / 2231，gb2312 / gbk 按 GB18030），名称不是严格
//!   UTF-8 时带原始字节（`name_raw`）；没有名字的附件按 MIME 类型给 `attachment-N.<ext>`；
//! - mht 的非 HTML 部分（图片、样式）作为子文件回传，HTML 主体就地抽取；名称优先取 `Content-Location` 的最后一段；
//! - 传输编码（base64、quoted-printable、7bit / 8bit）由 `mailparse` 解码；声明的字符集按标签解码，声明不对或没有时退回
//!   D52 的识别；
//! - msg 是 OLE 复合文档（`cfb` 读容器，MAPI 属性自写）：`__properties_version1.0` 流、`__substg1.0_` 流、附件与收件人
//!   子存储；名称是 UTF-16；
//! - 附件数、MIME 嵌套层数、头的数量与长度按限额截断并报告；畸形邮件不 panic；远程地址只记录不访问（红线 3、PRS-005）。
//!
//! 子模块：`mime.rs`（eml / mht）、`msg.rs`（OLE / MAPI）、`name.rs`（附件名与成员名的编码）。

use std::io::Read;

use clairmap_contracts::ir::{
    BlockKind, ChildRelation, HiddenReason, Locator, MemberEntry, QualityFlag, TextOrigin,
};
use clairmap_contracts::worker::{DoneStats, DoneStatus, Task, WireExternalRef};

use crate::frame::{ConnError, IrSink};
use crate::kinds::text::blocks::{BlockEmitter, BlockNo, BlockSpec};
use crate::kinds::text::html::{self, HtmlLimits};
use crate::kinds::text::plain::{PARAGRAPH_MAX_BYTES, PARAGRAPH_MAX_LINES};

use super::emit::{ChildSink, ChildSpec};
use super::input::{BlockSource, SeekableInput};
use super::{Outcome, ParserContext};

pub(super) mod mime;
pub(super) mod msg;
pub(super) mod name;

#[cfg(test)]
mod tests;

/// 头信息块的个数上限（超过的截断并标 `truncated`）。
const MAX_HEADER_BLOCKS: u32 = 2048;

/// 单条头信息值的字节上限（超出的截断并标 `truncated`）。
const MAX_HEADER_VALUE: usize = 8 * 1024;

/// 邮件格式（细分 / 魔数之后）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MailFormat {
    /// `.eml`：MIME 文本（RFC 5322）。
    Eml,
    /// `.msg`：Outlook 的 OLE 复合文档（`__properties_version1.0` 流）。
    Msg,
    /// `.mht` / `.mhtml`：MIME 多部分的网页存档（`multipart/related`，`quoted-printable` 常见）。
    Mht,
}

/// 解析一封邮件；`format` 由调用方按细分 / 扩展名给出。见模块文档。
pub(crate) fn parse<S, Sink, Children>(
    source: &mut SeekableInput<S>,
    format: MailFormat,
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
    let mut ctx = Ctx::new(context.task, emitter, sink, children);
    match format {
        MailFormat::Eml | MailFormat::Mht => mime::parse(source, &mut ctx)?,
        MailFormat::Msg => msg::parse(source, &mut ctx)?,
    }
    ctx.finish()
}

/// 解析器共用的状态：块的去处、子文件、外部引用与计数。子模块只经它的方法产出。
pub(super) struct Ctx<'a, 'e, Sink: IrSink, Children: ChildSink> {
    pub(super) task: &'a Task,
    emitter: &'a mut BlockEmitter<'e, Sink>,
    sink: &'a mut Sink,
    children: &'a mut Children,
    refs: Vec<WireExternalRef>,
    stats: DoneStats,
    quality: Vec<QualityFlag>,
    status: DoneStatus,
    header_blocks: u32,
    truncated_header: bool,
}

impl<'a, 'e, Sink: IrSink, Children: ChildSink> Ctx<'a, 'e, Sink, Children> {
    fn new(
        task: &'a Task,
        emitter: &'a mut BlockEmitter<'e, Sink>,
        sink: &'a mut Sink,
        children: &'a mut Children,
    ) -> Self {
        Self {
            task,
            emitter,
            sink,
            children,
            refs: Vec::new(),
            stats: DoneStats::default(),
            quality: Vec::new(),
            status: DoneStatus::Ok,
            header_blocks: 0,
            truncated_header: false,
        }
    }

    /// 非正文字符串上限（附件名、member 定位）。
    pub(super) fn max_string(&self) -> usize {
        usize::try_from(self.task.limits.max_string)
            .unwrap_or(usize::MAX)
            .max(1)
    }

    /// 发一块。发射器停止时返回 `None`，并已把这一块的文本计入 `done.stats` 的略去量。
    fn emit_block(
        &mut self,
        kind: BlockKind,
        text: String,
        hidden: Option<HiddenReason>,
        locator: Locator,
    ) -> Result<Option<BlockNo>, ConnError> {
        let spec = BlockSpec {
            kind,
            text,
            locator,
            parent: None,
            hidden,
            origin: TextOrigin::Native,
            confidence: None,
        };
        let result = self.emitter.emit(self.sink, spec)?;
        if result.is_some() {
            self.stats.blocks = self.stats.blocks.saturating_add(1);
        }
        Ok(result)
    }

    /// 一条头信息（`metadata` 块）。头信息的条数与单条长度按限额截断并标 `truncated`。
    pub(super) fn emit_metadata(&mut self, name: &str, value: &str) -> Result<(), ConnError> {
        if self.header_blocks >= MAX_HEADER_BLOCKS {
            self.truncated_header = true;
            self.note_omitted(value.len() as u64);
            return Ok(());
        }
        let value = value.trim();
        if value.is_empty() {
            return Ok(());
        }
        let value = if value.len() > MAX_HEADER_VALUE {
            self.note_truncation();
            crate::kinds::text::html::truncate_utf8(value, MAX_HEADER_VALUE)
        } else {
            value
        };
        self.header_blocks = self.header_blocks.saturating_add(1);
        self.emit_block(
            BlockKind::Metadata {
                name: name.to_string(),
            },
            value.to_string(),
            None,
            Locator::default(),
        )?;
        Ok(())
    }

    /// 一个容器条目（附件）：`member` 块（D61 第 5 点）。文本与 `locator.member` 截到非正文字符串上限。
    pub(super) fn emit_member(
        &mut self,
        name: &str,
        size: Option<u64>,
        entry: MemberEntry,
    ) -> Result<(), ConnError> {
        let max = self.max_string();
        let text = crate::kinds::text::html::truncate_utf8(name, max).to_string();
        let locator = Locator {
            member: Some(text.clone()),
            ..Locator::default()
        };
        self.emit_block(
            BlockKind::Member {
                entry,
                size,
                packed_size: None,
                modified: None,
                encrypted: None,
            },
            text,
            None,
            locator,
        )?;
        Ok(())
    }

    /// 回传一个子文件。预算由子文件发射器判定；不满足时它记略去、不发帧。
    pub(super) fn send_child(
        &mut self,
        spec: ChildSpec,
        data: &mut dyn Read,
    ) -> Result<(), ConnError> {
        self.children.emit(spec, data)?;
        Ok(())
    }

    /// 内嵌图片的占位（ADR-0037 D78 第 2 点，切片 6）：紧跟在它的 `member` 块之后的 `image` 块，定位带附件名，
    /// `child_sha256` 指向回传的图片子文件（没有回传时省略）。图片里的文字由子文档的 `image` 种类识别。
    fn emit_image_placeholder(
        &mut self,
        name: &str,
        sha256: Option<[u8; 32]>,
    ) -> Result<(), ConnError> {
        let max = self.max_string();
        let member = crate::kinds::text::html::truncate_utf8(name, max).to_string();
        self.emit_block(
            BlockKind::Image {
                width: None,
                height: None,
                ocr: None,
                ocr_profile: None,
                child_sha256: sha256.map(|digest| crate::input::hex(&digest)),
                ocr_key: None,
                ocr_cached: false,
            },
            String::new(),
            None,
            Locator {
                member: Some(member),
                ..Locator::default()
            },
        )?;
        Ok(())
    }

    /// 附件、内嵌图片与嵌套邮件的统一出口：`member` 块 + `child` 帧。
    #[allow(
        clippy::too_many_arguments,
        reason = "名称、关系、数据与时间都是独立字段"
    )]
    pub(super) fn send_attachment(
        &mut self,
        name: name::DecodedName,
        relation: ChildRelation,
        modified: Option<i64>,
        data: &[u8],
    ) -> Result<(), ConnError> {
        self.emit_member(&name.name, Some(data.len() as u64), MemberEntry::File)?;
        let spec = ChildSpec {
            name: name.name,
            name_raw: name.raw,
            name_encoding: name.encoding,
            relation,
            modified,
            size: data.len() as u64,
        };
        let member = spec.name.clone();
        let mut cursor = std::io::Cursor::new(data);
        let outcome = self.children.emit(spec, &mut cursor)?;
        if relation == ChildRelation::EmbeddedImage {
            let sha256 = match outcome {
                super::emit::ChildOutcome::Sent(sent) => Some(sent.sha256),
                _ => None,
            };
            self.emit_image_placeholder(&member, sha256)?;
        }
        Ok(())
    }

    /// HTML 正文：抽取块与外部引用（与 `clairmap.html` 同一套）。
    pub(super) fn emit_html(&mut self, html: &str) -> Result<(), ConnError> {
        let limits = HtmlLimits::from_task(self.task);
        let extracted = html::extract_text(html, &limits);
        let truncated = extracted.truncated;
        let omitted = extracted.omitted_bytes;
        let truncated_texts = extracted.truncated_texts;
        let emitted = html::emit_extracted(extracted, self.emitter, self.sink)?;
        self.stats.blocks = self.stats.blocks.saturating_add(emitted.emitted);
        self.stats.omitted_bytes = self.stats.omitted_bytes.saturating_add(omitted);
        self.stats.truncated_texts = self.stats.truncated_texts.saturating_add(truncated_texts);
        if truncated {
            self.note_truncation();
        }
        self.refs.extend(emitted.wires);
        Ok(())
    }

    /// 纯文本正文：按 `clairmap.text` 的分段规则（空行分段，一段至多 64 行或 16 KiB）。
    pub(super) fn emit_text(&mut self, text: &str) -> Result<(), ConnError> {
        let mut paragraph = String::new();
        let mut lines = 0_usize;
        for line in text.lines() {
            if line.trim().is_empty() {
                self.flush_paragraph(&mut paragraph)?;
                lines = 0;
                continue;
            }
            if lines >= PARAGRAPH_MAX_LINES || paragraph.len() + line.len() > PARAGRAPH_MAX_BYTES {
                self.flush_paragraph(&mut paragraph)?;
                lines = 0;
            }
            paragraph.push_str(line);
            paragraph.push('\n');
            lines += 1;
        }
        self.flush_paragraph(&mut paragraph)?;
        Ok(())
    }

    fn flush_paragraph(&mut self, paragraph: &mut String) -> Result<(), ConnError> {
        let text = paragraph.trim();
        if text.is_empty() {
            paragraph.clear();
            return Ok(());
        }
        let text = text.to_string();
        paragraph.clear();
        self.emit_block(BlockKind::Paragraph, text, None, Locator::default())?;
        Ok(())
    }

    /// 记一次截断（`done.quality` 带 `truncated`）。
    pub(super) fn note_truncation(&mut self) {
        self.stats.truncated_texts = self.stats.truncated_texts.saturating_add(1);
        self.push_flag(QualityFlag::Truncated);
    }

    /// 记略去的字节数（解析器自己截掉的内容）。
    pub(super) fn note_omitted(&mut self, bytes: u64) {
        if bytes > 0 {
            self.stats.omitted_bytes = self.stats.omitted_bytes.saturating_add(bytes);
            self.push_flag(QualityFlag::Truncated);
        }
    }

    /// 加一个质量标记（去重）。
    pub(super) fn push_flag(&mut self, flag: QualityFlag) {
        if !self.quality.contains(&flag) {
            self.quality.push(flag);
        }
    }

    /// 有头信息因限额被截断（`truncated`）。
    pub(super) fn header_truncated(&self) -> bool {
        self.truncated_header
    }

    /// 收尾：发外部引用，合并质量标记，返回 `Outcome`。
    fn finish(mut self) -> Result<Outcome, ConnError> {
        if !self.refs.is_empty() {
            self.stats.external_refs = u32::try_from(self.refs.len()).unwrap_or(u32::MAX);
            self.emitter
                .refs(self.sink, std::mem::take(&mut self.refs))?;
        }
        let mut quality = Vec::new();
        for flag in [
            QualityFlag::PartialFailure,
            QualityFlag::UnparsedFormat,
            QualityFlag::Truncated,
        ] {
            if self.quality.contains(&flag) {
                quality.push(flag);
            }
        }
        for flag in &self.quality {
            if !quality.contains(flag) {
                quality.push(*flag);
            }
        }
        if (self.stats.omitted_bytes > 0 || self.stats.truncated_texts > 0)
            && !quality.contains(&QualityFlag::Truncated)
        {
            quality.push(QualityFlag::Truncated);
        }
        Ok(Outcome {
            status: self.status,
            redirect_to: None,
            quality,
            stats: self.stats,
            password_index: None,
        })
    }
}

/// 顺序读全部输入，至多 `cap` 字节。返回（读到的字节，因上限丢弃的字节）。配额用尽按读到末尾处理
/// （没读的字节由调用方计入略去量）。
pub(super) fn read_all<S: BlockSource>(
    source: &mut SeekableInput<S>,
    cap: usize,
) -> Result<(Vec<u8>, u64), ConnError> {
    let mut out = Vec::new();
    let mut dropped = 0_u64;
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        if out.len() >= cap {
            break;
        }
        let want = (cap - out.len()).min(buffer.len());
        match source.read(&mut buffer[..want]) {
            Ok(0) => break,
            Ok(read) => out.extend_from_slice(&buffer[..read]),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) if source.quota_exhausted() => break,
            Err(_) => return Err(ConnError::Broken),
        }
    }
    let unread = source.len().saturating_sub(source.pos());
    if unread > 0 {
        dropped = unread;
    }
    Ok((out, dropped))
}
