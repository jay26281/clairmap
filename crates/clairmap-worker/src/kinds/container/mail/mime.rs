//! eml 与 mht / mhtml 的 MIME 解析（ADR-0036 D66 第 2 点）：`mailparse` 给出部件树，本模块决定哪些是正文、哪些是
//! 附件（子文件），并发出 `metadata` / `paragraph` / HTML 块与外部引用。
//!
//! - 头信息：发件人、回复地址、Return-Path、收件人、抄送、密送、主题、日期、Message-ID、In-Reply-To、Received 链
//!   （每条一个块）、X-Originating-IP、X-Mailer 等；值经 `mailparse` 的 RFC 2047 解码；
//! - 正文：`text/plain` 按 `clairmap.text` 的分段规则，`text/html` 复用 `clairmap.html` 的抽取；`multipart/alternative` 里的
//!   两种都输出；
//! - 附件名：先从 `Content-Disposition` / `Content-Type` 的**原始**头取 `filename` / `name`（RFC 2231 的 `*`、
//!   `*0*` 续段与 RFC 2047 编码字），取不到再用 `Content-Location` 的最后一段，最后按 MIME 类型给
//!   `attachment-N.<ext>`（D64 第 3 点）；
//! - 附件、内嵌图片、嵌套邮件回传为子文件（关系 `attachment` / `embedded_image`），每个附件另有 `member` 块；
//! - 传输编码由 `mailparse` 解（base64 / quoted-printable / 7bit / 8bit）；声明字符集按标签解码，声明不对或没有时退回
//!   D52 的识别。

use mailparse::MailHeaderMap;
use mailparse::ParsedMail;

use clairmap_contracts::ir::{ChildRelation, QualityFlag};

use crate::frame::ConnError;
use crate::frame::IrSink;
use crate::kinds::container::emit::ChildSink;
use crate::kinds::container::input::{BlockSource, SeekableInput};
use crate::kinds::text::encoding;

use super::name::{self, DecodedName};
use super::{Ctx, read_all};

/// 一封邮件 / 一个网页存档读进内存的上限（MIME 的边界与树结构需要整份内容）。
const MAIL_MAX_BYTES: usize = 256 * 1024 * 1024;

/// MIME 部件的嵌套层数上限（`mailparse` 自身至多 100 层，这里再收紧到 64 并报告截断）。
const MAIL_MAX_MIME_DEPTH: usize = 64;

/// 单个附件的字节上限：超过的只列 `member` 块、不回传内容（报告略去）。
const MAX_ATTACHMENT_BYTES: usize = 128 * 1024 * 1024;

/// 解析不了整封邮件时，按纯文本回退的最多字节数。
const MAX_FALLBACK_BYTES: usize = 1024 * 1024;

/// eml / mht 的入口。
pub(super) fn parse<S, Sink, Children>(
    source: &mut SeekableInput<S>,
    ctx: &mut Ctx<'_, '_, Sink, Children>,
) -> Result<(), ConnError>
where
    S: BlockSource,
    Sink: IrSink,
    Children: ChildSink,
{
    let (raw, dropped) = read_all(source, MAIL_MAX_BYTES)?;
    if dropped > 0 {
        ctx.note_omitted(dropped);
        ctx.note_truncation();
    }
    let parsed = match mailparse::parse_mail(&raw) {
        Ok(parsed) => parsed,
        Err(_) => {
            // 畸形邮件：不 panic，按纯文本回退（至多 MAX_FALLBACK_BYTES），标 partial_failure。
            ctx.push_flag(QualityFlag::PartialFailure);
            let kept = crate::kinds::text::html::truncate_utf8(
                &String::from_utf8_lossy(&raw),
                MAX_FALLBACK_BYTES,
            )
            .to_string();
            if kept.len() < raw.len() {
                ctx.note_omitted((raw.len() - kept.len()) as u64);
                ctx.note_truncation();
            }
            ctx.emit_text(&kept)?;
            return Ok(());
        }
    };
    emit_headers(&parsed, ctx)?;
    let mut index = 0_u32;
    walk(&parsed, 0, &mut index, ctx)?;
    if ctx.header_truncated() {
        ctx.note_truncation();
    }
    Ok(())
}

/// 头信息（D66 第 2 点）：固定顺序的 `metadata` 块；Received 每条一个块。
fn emit_headers<Sink: IrSink, Children: ChildSink>(
    parsed: &ParsedMail<'_>,
    ctx: &mut Ctx<'_, '_, Sink, Children>,
) -> Result<(), ConnError> {
    for (header, key) in [
        ("From", "from"),
        ("Sender", "sender"),
        ("Reply-To", "reply-to"),
        ("Return-Path", "return-path"),
        ("To", "to"),
        ("Cc", "cc"),
        ("Bcc", "bcc"),
        ("Subject", "subject"),
        ("Date", "date"),
        ("Message-ID", "message-id"),
        ("In-Reply-To", "in-reply-to"),
    ] {
        for value in parsed.headers.get_all_values(header) {
            ctx.emit_metadata(key, &value)?;
        }
    }
    // Received 链：每条一个块（从最早的一跳开始，按邮件里的顺序）。
    for value in parsed.headers.get_all_values("Received") {
        ctx.emit_metadata("received", &value)?;
    }
    for header in ["X-Originating-IP", "X-Mailer", "User-Agent", "X-Priority"] {
        for value in parsed.headers.get_all_values(header) {
            ctx.emit_metadata(&header.to_ascii_lowercase(), &value)?;
        }
    }
    Ok(())
}

/// 遍历 MIME 部件树：容器部件下钻，正文部件抽取，其余回传为子文件。
fn walk<Sink: IrSink, Children: ChildSink>(
    part: &ParsedMail<'_>,
    depth: usize,
    index: &mut u32,
    ctx: &mut Ctx<'_, '_, Sink, Children>,
) -> Result<(), ConnError> {
    if depth > MAIL_MAX_MIME_DEPTH {
        ctx.note_truncation();
        return Ok(());
    }
    let ctype = part.ctype.mimetype.trim().to_ascii_lowercase();
    if ctype.starts_with("multipart/") {
        for subpart in &part.subparts {
            walk(subpart, depth + 1, index, ctx)?;
        }
        return Ok(());
    }
    if ctype == "message/rfc822" {
        *index = index.saturating_add(1);
        emit_attachment(part, &ctype, *index, ctx)?;
        return Ok(());
    }
    if is_attachment(part, &ctype) {
        *index = index.saturating_add(1);
        emit_attachment(part, &ctype, *index, ctx)?;
        return Ok(());
    }
    if ctype == "text/html" {
        let (text, broken) = decode_part(part);
        if broken {
            ctx.push_flag(QualityFlag::PartialFailure);
        }
        ctx.emit_html(&text)?;
        return Ok(());
    }
    if ctype.starts_with("text/") {
        let (text, broken) = decode_part(part);
        if broken {
            ctx.push_flag(QualityFlag::PartialFailure);
        }
        ctx.emit_text(&text)?;
        return Ok(());
    }
    // 其余类型（没有文件名、也没有 disposition 的二进制）也回传为附件，内容本身就是线索。
    *index = index.saturating_add(1);
    emit_attachment(part, &ctype, *index, ctx)
}

/// 部件是不是附件（而不是正文）：`attachment` 处置、有文件名、带 Content-ID，或不是文本类型。
fn is_attachment(part: &ParsedMail<'_>, ctype: &str) -> bool {
    if ctype.starts_with("multipart/") {
        return false;
    }
    let disposition = part.get_content_disposition();
    if disposition.disposition == mailparse::DispositionType::Attachment {
        return true;
    }
    if attachment_name_raw(part).is_some() {
        return true;
    }
    if part.headers.get_first_value("Content-ID").is_some() {
        return true;
    }
    !ctype.starts_with("text/")
}

/// 回传一个附件：`member` 块 + `child` 帧。超过单附件上限的只列 `member` 并标略去。
fn emit_attachment<Sink: IrSink, Children: ChildSink>(
    part: &ParsedMail<'_>,
    ctype: &str,
    index: u32,
    ctx: &mut Ctx<'_, '_, Sink, Children>,
) -> Result<(), ConnError> {
    let name = attachment_name(part, ctype, index);
    let bytes = match part.get_body_raw() {
        Ok(bytes) => bytes,
        Err(_) => {
            ctx.push_flag(QualityFlag::PartialFailure);
            ctx.emit_member(&name.name, None, clairmap_contracts::ir::MemberEntry::File)?;
            return Ok(());
        }
    };
    if bytes.len() > MAX_ATTACHMENT_BYTES {
        ctx.emit_member(
            &name.name,
            Some(bytes.len() as u64),
            clairmap_contracts::ir::MemberEntry::File,
        )?;
        ctx.note_omitted(bytes.len() as u64);
        ctx.note_truncation();
        return Ok(());
    }
    let relation = relation_for(part, ctype);
    ctx.send_attachment(name, relation, None, &bytes)
}

/// 子文件与父文件的关系：图片（非 `attachment` 处置）是 `embedded_image`，其余是 `attachment`。
fn relation_for(part: &ParsedMail<'_>, ctype: &str) -> ChildRelation {
    let disposition = part.get_content_disposition();
    if ctype.starts_with("image/")
        && disposition.disposition != mailparse::DispositionType::Attachment
    {
        ChildRelation::EmbeddedImage
    } else {
        ChildRelation::Attachment
    }
}

/// 附件名（D64 第 3 点）：原始头里的 filename / name（RFC 2231 / 2047）→ Content-Location 的最后一段 →
/// `attachment-N.<ext>`。
fn attachment_name(part: &ParsedMail<'_>, ctype: &str, index: u32) -> DecodedName {
    if let Some(name) = attachment_name_raw(part) {
        return name;
    }
    if let Some(location) = part.headers.get_first_value("Content-Location")
        && let Some(name) = name::name_from_location(&location)
    {
        return name;
    }
    let extension = name::extension_for(ctype);
    DecodedName {
        name: format!("attachment-{index}.{extension}"),
        raw: None,
        encoding: None,
    }
}

/// 从原始头解析文件名参数：先 `Content-Disposition` 的 `filename`，再 `Content-Type` 的 `name`。
fn attachment_name_raw(part: &ParsedMail<'_>) -> Option<DecodedName> {
    for (header, parameter) in [
        ("Content-Disposition", "filename"),
        ("Content-Type", "name"),
    ] {
        let Some(raw) = header_raw(part, header) else {
            continue;
        };
        if let Some(value) = raw_parameter(raw, parameter) {
            return Some(match value {
                RawParameter::Extended(bytes) => name::decode_extended_parameter(&bytes),
                RawParameter::Plain(bytes) => name::decode_parameter(&bytes),
            });
        }
    }
    None
}

/// 部件里某个头的原始值（未做 RFC 2047 / 2231 解码）。
fn header_raw<'a>(part: &'a ParsedMail<'a>, name: &str) -> Option<&'a [u8]> {
    part.headers
        .iter()
        .find(|header| header.get_key_ref().eq_ignore_ascii_case(name))
        .map(|header| header.get_value_raw())
}

/// 原始参数值的两种形态。
enum RawParameter {
    /// RFC 2231 扩展参数（`charset'lang'value` 或续段拼起来的值）。
    Extended(Vec<u8>),
    /// 普通参数（可能含 RFC 2047 编码字，也可能是裸 8 位字节）。
    Plain(Vec<u8>),
}

/// 从原始头值里取参数（`filename` / `name`）。支持 `param=`、`param*=` 与 `param*N*=` 续段。
fn raw_parameter(raw: &[u8], parameter: &str) -> Option<RawParameter> {
    let parameters = split_parameters(raw);
    let extended = format!("{parameter}*");
    if let Some((_, value, _)) = parameters.iter().find(|(name, _, _)| *name == extended) {
        return Some(RawParameter::Extended(value.clone()));
    }
    // 续段：从 *0* / *0 开始，按序拼起来；带 * 的段按百分号解码，不带的原样。
    let first_key = format!("{parameter}*0*");
    let first_plain = format!("{parameter}*0");
    let starts_extended = parameters.iter().any(|(name, _, _)| *name == first_key);
    if starts_extended || parameters.iter().any(|(name, _, _)| *name == first_plain) {
        let mut combined = Vec::new();
        let mut any = false;
        let mut index = 0_u32;
        loop {
            let encoded_key = format!("{parameter}*{index}*");
            let plain_key = format!("{parameter}*{index}");
            if let Some((value, _)) = parameters
                .iter()
                .find(|(name, _, _)| *name == encoded_key)
                .map(|(_, value, quoted)| (value, *quoted))
            {
                combined.extend_from_slice(&name::percent_decode(value));
            } else if let Some((_, value, _)) =
                parameters.iter().find(|(name, _, _)| *name == plain_key)
            {
                combined.extend_from_slice(value);
            } else {
                break;
            }
            any = true;
            index = index.saturating_add(1);
        }
        if any {
            return Some(RawParameter::Extended(combined));
        }
    }
    parameters
        .iter()
        .find(|(name, _, _)| *name == parameter)
        .map(|(_, value, _)| RawParameter::Plain(value.clone()))
}

/// 把 `;` 分隔的参数段切开（引号里的 `;` 不切），返回（小写名字，值字节，值是否带引号）。
fn split_parameters(raw: &[u8]) -> Vec<(String, Vec<u8>, bool)> {
    let mut segments: Vec<&[u8]> = Vec::new();
    let mut start = 0;
    let mut quote: Option<u8> = None;
    for (index, byte) in raw.iter().enumerate() {
        match quote {
            Some(active) if *byte == active => quote = None,
            Some(_) => {}
            None if *byte == b'"' || *byte == b'\'' => quote = Some(*byte),
            None if *byte == b';' => {
                segments.push(&raw[start..index]);
                start = index + 1;
            }
            None => {}
        }
    }
    segments.push(&raw[start..]);
    let mut out = Vec::new();
    for segment in segments.into_iter().skip(1) {
        // 只在第一段（值本身）之后找参数。
        let trimmed = trim_ascii(segment);
        let Some(equal) = trimmed.iter().position(|byte| *byte == b'=') else {
            continue;
        };
        let name = String::from_utf8_lossy(trim_ascii(&trimmed[..equal]))
            .trim()
            .to_ascii_lowercase();
        if name.is_empty() {
            continue;
        }
        let value = trim_ascii(&trimmed[equal + 1..]);
        let (value, quoted) = match (value.first(), value.last()) {
            (Some(b'"'), Some(b'"')) if value.len() >= 2 => (&value[1..value.len() - 1], true),
            (Some(b'\''), Some(b'\'')) if value.len() >= 2 => (&value[1..value.len() - 1], true),
            _ => (value, false),
        };
        out.push((name, value.to_vec(), quoted));
    }
    out
}

/// 去掉首尾的 ASCII 空白。
fn trim_ascii(bytes: &[u8]) -> &[u8] {
    let mut start = 0;
    let mut end = bytes.len();
    while start < end && bytes[start].is_ascii_whitespace() {
        start += 1;
    }
    while end > start && bytes[end - 1].is_ascii_whitespace() {
        end -= 1;
    }
    &bytes[start..end]
}

/// 正文部件解码：声明的字符集按标签解码；声明不对或没有时退回 D52 的识别。返回（文本，是否不合法）。
fn decode_part(part: &ParsedMail<'_>) -> (String, bool) {
    let raw = match part.get_body_raw() {
        Ok(raw) => raw,
        Err(_) => return (String::new(), true),
    };
    let charset = part.ctype.charset.trim();
    let declared = !charset.is_empty()
        && !charset.eq_ignore_ascii_case("us-ascii")
        && !charset.eq_ignore_ascii_case("ascii");
    if declared
        && let Some(decoded) = encoding::decode_labeled(&raw, charset)
        && !decoded.invalid
    {
        return (decoded.text, false);
    }
    if let Some(detected) = encoding::detect(&raw) {
        let decoded = encoding::decode_all(&raw, detected.encoding);
        return (decoded.text, decoded.invalid || declared);
    }
    // 认不出编码：按声明有损解码，或按 UTF-8 有损。
    let text = if declared {
        encoding::decode_labeled(&raw, charset)
            .map(|decoded| decoded.text)
            .unwrap_or_else(|| String::from_utf8_lossy(&raw).into_owned())
    } else {
        String::from_utf8_lossy(&raw).into_owned()
    };
    (text, true)
}
