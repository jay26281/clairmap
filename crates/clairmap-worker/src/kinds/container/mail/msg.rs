//! msg（Outlook 邮件）的解析：`cfb` 读 OLE 复合文档，MAPI 属性自写（ADR-0036 D66 第 2 点）。
//!
//! 结构：根存储的 `__properties_version1.0` 流是消息属性；字符串 / 二进制属性的值在同存储的
//! `__substg1.0_<id><type>` 流里。收件人在 `__recip_version1.0_#…` 子存储，附件在 `__attach_version1.0_#…`
//! 子存储。附件按 `PR_ATTACH_METHOD` 分：按值（1）取 `__substg1.0_37010102` 回传；嵌入邮件（5）从
//! `__substg1.0_3701000D` 子存储重建一封最小的 eml 回传；OLE 对象（6）只列名字（不解包，见报告）。
//!
//! 正文：`PR_BODY`（纯文本）与 `PR_BODY_HTML`（HTML，复用 `clairmap.html` 的抽取）都输出。`PR_RTF_COMPRESSED`
//! 只认出、不解 RTF（没有实现 LZFu 解压）：只发一条 `metadata` 说明正文是压缩 RTF。
//!
//! 属性流头的长度：消息 32 字节、嵌入消息 24 字节、附件 / 收件人 8 字节（MS-OXMSG 2.2.2）。

use std::io::{Read, Seek};

use cfb::CompoundFile;

use clairmap_contracts::ir::{ChildRelation, MemberEntry, QualityFlag};

use crate::frame::{ConnError, IrSink};
use crate::kinds::container::emit::{ChildSink, ChildSpec};
use crate::kinds::container::input::{BlockSource, SeekableInput};
use crate::kinds::text::encoding;

use super::Ctx;
use super::name::{self, DecodedName};

/// 属性流的上限（超过的不读，标截断）。
const MAX_PROP_STREAM: usize = 16 * 1024 * 1024;

/// 单个字符串 / 二进制属性的上限（正文可能较大）。
const MAX_PROP_VALUE: usize = 32 * 1024 * 1024;

/// 单个属性的条目数上限。
const MAX_PROPS: usize = 65_536;

/// 消息的属性流头。
const HEADER_MESSAGE: usize = 32;
/// 嵌入消息的属性流头。
const HEADER_EMBEDDED: usize = 24;
/// 附件 / 收件人的属性流头。
const HEADER_SUBOBJECT: usize = 8;

/// 附件数上限。
const MAX_ATTACHMENTS: usize = 10_000;

/// 小附件在内存里读出的上限；更大的直接流式发给核心。
const MAX_BUFFERED_ATTACHMENT: u64 = 64 * 1024 * 1024;

// MAPI 属性 ID（PidTag 的低 16 位）。
const PR_BODY: u16 = 0x1000;
const PR_RTF_COMPRESSED: u16 = 0x1009;
const PR_BODY_HTML: u16 = 0x1013;
const PR_SUBJECT: u16 = 0x0037;
const PR_NORMALIZED_SUBJECT: u16 = 0x0E1D;
const PR_SENDER_NAME: u16 = 0x0C1A;
const PR_SENDER_EMAIL_ADDRESS: u16 = 0x0C1F;
const PR_SENT_REPRESENTING_NAME: u16 = 0x0042;
const PR_SENT_REPRESENTING_EMAIL: u16 = 0x0065;
const PR_DISPLAY_TO: u16 = 0x0E04;
const PR_DISPLAY_CC: u16 = 0x0E03;
const PR_DISPLAY_BCC: u16 = 0x0E02;
const PR_CLIENT_SUBMIT_TIME: u16 = 0x0039;
const PR_MESSAGE_DELIVERY_TIME: u16 = 0x0E06;
const PR_INTERNET_MESSAGE_ID: u16 = 0x1035;
const PR_IN_REPLY_TO_ID: u16 = 0x1042;
const PR_RETURN_PATH: u16 = 0x1043;
const PR_TRANSPORT_MESSAGE_HEADERS: u16 = 0x007D;
const PR_RECIPIENT_TYPE: u16 = 0x0C15;
const PR_DISPLAY_NAME: u16 = 0x3001;
const PR_EMAIL_ADDRESS: u16 = 0x3003;
const PR_SMTP_ADDRESS: u16 = 0x39FE;
const PR_ATTACH_METHOD: u16 = 0x3705;
const PR_ATTACH_FILENAME: u16 = 0x3704;
const PR_ATTACH_LONG_FILENAME: u16 = 0x3707;
const PR_ATTACH_MIME_TAG: u16 = 0x370E;
const PR_ATTACH_CONTENT_LOCATION: u16 = 0x3713;
const PR_ATTACH_SIZE: u16 = 0x0E20;

/// 一个属性条目（`__properties_version1.0` 里 16 字节一项）。
#[derive(Clone, Copy)]
struct Prop {
    /// 属性标签：高 16 位是 ID，低 16 位是类型。
    tag: u32,
    /// 内联的 8 字节值（定长属性用它，变长属性不用）。
    value: [u8; 8],
}

impl Prop {
    fn id(self) -> u16 {
        (self.tag >> 16) as u16
    }

    fn ty(self) -> u16 {
        (self.tag & 0xFFFF) as u16
    }
}

/// msg 的入口。
pub(super) fn parse<S, Sink, Children>(
    source: &mut SeekableInput<S>,
    ctx: &mut Ctx<'_, '_, Sink, Children>,
) -> Result<(), ConnError>
where
    S: BlockSource,
    Sink: IrSink,
    Children: ChildSink,
{
    let mut file = match cfb::OpenOptions::new()
        .max_buffer_size(4 * 1024 * 1024)
        .open_with(&mut *source)
    {
        Ok(file) => file,
        Err(_) => {
            // 不是有效的 OLE 复合文档：不 panic、不失败，标 partial_failure（内容没有可读的块）。
            ctx.push_flag(QualityFlag::PartialFailure);
            if source.quota_exhausted() {
                ctx.note_truncation();
            }
            return Ok(());
        }
    };
    let result = parse_root(&mut file, ctx);
    drop(file);
    // 只有取数配额用尽才把没读的部分计为略去：复合文档按需读，正常读完所需流之后末尾的扇区本来就不读。
    if source.quota_exhausted() {
        let unread = source.len().saturating_sub(source.pos());
        ctx.note_omitted(unread);
        ctx.note_truncation();
    }
    result
}

/// 根存储：头信息、正文与附件。
fn parse_root<F, Sink, Children>(
    file: &mut CompoundFile<F>,
    ctx: &mut Ctx<'_, '_, Sink, Children>,
) -> Result<(), ConnError>
where
    F: Read + Seek,
    Sink: IrSink,
    Children: ChildSink,
{
    let Some(props) = read_props(file, "/", HEADER_MESSAGE) else {
        ctx.push_flag(QualityFlag::PartialFailure);
        return Ok(());
    };
    let entries = storage_names(file, "/");
    let recipients: Vec<String> = entries
        .iter()
        .filter(|name| name.starts_with("__recip_version1.0_#"))
        .cloned()
        .collect();
    emit_headers(file, "/", &props, &recipients, ctx)?;
    emit_body(file, "/", &props, ctx)?;
    let attachments: Vec<String> = entries
        .iter()
        .filter(|name| name.starts_with("__attach_version1.0_#"))
        .cloned()
        .collect();
    for (index, storage) in attachments.iter().enumerate() {
        if index >= MAX_ATTACHMENTS {
            ctx.note_truncation();
            break;
        }
        let path = format!("/{storage}");
        emit_attachment(file, &path, (index as u32).saturating_add(1), ctx)?;
    }
    Ok(())
}

/// 头信息：MAPI 属性（已经解码成 Unicode）与 `PR_TRANSPORT_MESSAGE_HEADERS` 里的 Received / X-* 头。
fn emit_headers<F, Sink, Children>(
    file: &mut CompoundFile<F>,
    storage: &str,
    props: &[Prop],
    recipients: &[String],
    ctx: &mut Ctx<'_, '_, Sink, Children>,
) -> Result<(), ConnError>
where
    F: Read + Seek,
    Sink: IrSink,
    Children: ChildSink,
{
    let sender_name = prop_string(file, storage, props, PR_SENDER_NAME);
    let sender_email = prop_string(file, storage, props, PR_SENDER_EMAIL_ADDRESS);
    let from = join_mailbox(&sender_name, &sender_email);
    if !from.is_empty() {
        ctx.emit_metadata("from", &from)?;
    }
    let reply_name =
        prop_string(file, storage, props, PR_SENT_REPRESENTING_NAME).or(sender_name.clone());
    let reply_email =
        prop_string(file, storage, props, PR_SENT_REPRESENTING_EMAIL).or(sender_email.clone());
    let reply = join_mailbox(&reply_name, &reply_email);
    if !reply.is_empty() && reply != from {
        ctx.emit_metadata("reply-to", &reply)?;
    }
    if let Some(value) = prop_string(file, storage, props, PR_RETURN_PATH) {
        ctx.emit_metadata("return-path", &value)?;
    }
    for (id, key, kind) in [
        (PR_DISPLAY_TO, "to", 1_u32),
        (PR_DISPLAY_CC, "cc", 2),
        (PR_DISPLAY_BCC, "bcc", 3),
    ] {
        if let Some(value) = prop_string(file, storage, props, id) {
            ctx.emit_metadata(key, &value)?;
        } else if let Some(value) = recipient_list(file, recipients, kind) {
            ctx.emit_metadata(key, &value)?;
        }
    }
    if let Some(value) = prop_string(file, storage, props, PR_SUBJECT).or(prop_string(
        file,
        storage,
        props,
        PR_NORMALIZED_SUBJECT,
    )) {
        ctx.emit_metadata("subject", &value)?;
    }
    for id in [PR_CLIENT_SUBMIT_TIME, PR_MESSAGE_DELIVERY_TIME] {
        if let Some(raw) = prop_u64(props, id)
            && let Some(value) = format_filetime(raw)
        {
            ctx.emit_metadata("date", &value)?;
            break;
        }
    }
    for (id, key) in [
        (PR_INTERNET_MESSAGE_ID, "message-id"),
        (PR_IN_REPLY_TO_ID, "in-reply-to"),
    ] {
        if let Some(value) = prop_string(file, storage, props, id) {
            ctx.emit_metadata(key, &value)?;
        }
    }
    // 传输头：Received 链每条一个块，X-Originating-IP / X-Mailer 等也在这里。
    if let Some(raw) = prop_bytes(file, storage, props, PR_TRANSPORT_MESSAGE_HEADERS)
        && let Ok((headers, _)) = mailparse::parse_headers(&raw)
    {
        let headers: &[mailparse::MailHeader<'_>] = &headers;
        use mailparse::MailHeaderMap;
        for value in headers.get_all_values("Received") {
            ctx.emit_metadata("received", &value)?;
        }
        for header in [
            "X-Originating-IP",
            "X-Mailer",
            "User-Agent",
            "X-Priority",
            "Return-Path",
        ] {
            for value in headers.get_all_values(header) {
                ctx.emit_metadata(&header.to_ascii_lowercase(), &value)?;
            }
        }
    }
    Ok(())
}

/// 正文：`PR_BODY` 与 `PR_BODY_HTML` 都输出；只有压缩 RTF 时发一条说明（不解 RTF）。
fn emit_body<F, Sink, Children>(
    file: &mut CompoundFile<F>,
    storage: &str,
    props: &[Prop],
    ctx: &mut Ctx<'_, '_, Sink, Children>,
) -> Result<(), ConnError>
where
    F: Read + Seek,
    Sink: IrSink,
    Children: ChildSink,
{
    let mut found = false;
    if let Some(body) = prop_string(file, storage, props, PR_BODY)
        && !body.trim().is_empty()
    {
        ctx.emit_text(&body)?;
        found = true;
    }
    if let Some(html) = body_html(file, storage, props)
        && !html.trim().is_empty()
    {
        ctx.emit_html(&html)?;
        found = true;
    }
    if !found && props.iter().any(|prop| prop.id() == PR_RTF_COMPRESSED) {
        // 只认出、不解：压缩 RTF（LZFu）没有实现，报告里写明。
        ctx.emit_metadata("body-format", "rtf-compressed (not decoded)")?;
    }
    Ok(())
}

/// `PR_BODY_HTML`：可能是 UTF-16 字符串，也可能是二进制（没有声明字符集，按 BOM / meta / D52 解）。
fn body_html<F: Read + Seek>(
    file: &mut CompoundFile<F>,
    storage: &str,
    props: &[Prop],
) -> Option<String> {
    let prop = props.iter().find(|prop| prop.id() == PR_BODY_HTML)?;
    match prop.ty() {
        0x001F | 0x001E => prop_string(file, storage, props, PR_BODY_HTML),
        _ => {
            let bytes = prop_bytes(file, storage, props, PR_BODY_HTML)?;
            let (text, _) = crate::kinds::text::html::decode_document(&bytes, None);
            Some(text)
        }
    }
}

/// 一个附件子存储。
fn emit_attachment<F, Sink, Children>(
    file: &mut CompoundFile<F>,
    storage: &str,
    index: u32,
    ctx: &mut Ctx<'_, '_, Sink, Children>,
) -> Result<(), ConnError>
where
    F: Read + Seek,
    Sink: IrSink,
    Children: ChildSink,
{
    let Some(props) = read_props(file, storage, HEADER_SUBOBJECT) else {
        ctx.emit_member(storage, None, MemberEntry::Other)?;
        ctx.push_flag(QualityFlag::PartialFailure);
        return Ok(());
    };
    let method = prop_u32(&props, PR_ATTACH_METHOD).unwrap_or(0);
    let mime = prop_string(file, storage, &props, PR_ATTACH_MIME_TAG).unwrap_or_default();
    let name = attachment_name(file, storage, &props, index, &mime);
    let declared_size = prop_u32(&props, PR_ATTACH_SIZE).map(u64::from);
    match method {
        // ATTACH_BY_VALUE（以及没有方法的普通附件）
        0 | 1 => {
            let path = join(storage, "__substg1.0_37010102");
            let Some(size) = stream_len(file, &path) else {
                ctx.emit_member(&name.name, declared_size, MemberEntry::File)?;
                ctx.push_flag(QualityFlag::PartialFailure);
                return Ok(());
            };
            ctx.emit_member(&name.name, Some(size), MemberEntry::File)?;
            if size <= MAX_BUFFERED_ATTACHMENT {
                let Some(bytes) = read_stream(
                    file,
                    &path,
                    MAX_PROP_VALUE.max(MAX_BUFFERED_ATTACHMENT as usize),
                ) else {
                    ctx.push_flag(QualityFlag::PartialFailure);
                    return Ok(());
                };
                let relation = relation_for(&mime);
                ctx.send_attachment(name, relation, None, &bytes)
            } else {
                // 大附件流式发出（内存与大小无关）。
                let mut stream = match file.open_stream(&path) {
                    Ok(stream) => stream,
                    Err(_) => {
                        ctx.push_flag(QualityFlag::PartialFailure);
                        return Ok(());
                    }
                };
                let relation = relation_for(&mime);
                let spec = ChildSpec {
                    name: name.name,
                    name_raw: name.raw,
                    name_encoding: name.encoding,
                    relation,
                    modified: None,
                    size,
                };
                ctx.send_child(spec, &mut stream)
            }
        }
        // ATTACH_EMBEDDED_MSG：从子存储重建一封最小的 eml 回传。
        5 => {
            let embedded = join(storage, "__substg1.0_3701000D");
            let Some(bytes) = synthetic_eml(file, &embedded) else {
                ctx.emit_member(&name.name, None, MemberEntry::File)?;
                ctx.note_truncation();
                return Ok(());
            };
            ctx.send_attachment(name, ChildRelation::Attachment, None, &bytes)
        }
        // ATTACH_OLE / 其他：只列名字，不解包（报告里写明）。
        _ => {
            ctx.emit_member(&name.name, declared_size, MemberEntry::File)?;
            ctx.emit_metadata("attachment-format", "ole-object (not extracted)")?;
            Ok(())
        }
    }
}

/// 附件的名称：`PR_ATTACH_LONG_FILENAME` → `PR_ATTACH_FILENAME` → `Content-Location` 的最后一段 →
/// `attachment-N.<ext>`。名称是 UTF-16（PT_UNICODE）或 ANSI（PT_STRING8）。
fn attachment_name<F: Read + Seek>(
    file: &mut CompoundFile<F>,
    storage: &str,
    props: &[Prop],
    index: u32,
    mime: &str,
) -> DecodedName {
    for id in [PR_ATTACH_LONG_FILENAME, PR_ATTACH_FILENAME] {
        if let Some(name) = prop_name(file, storage, props, id) {
            return name;
        }
    }
    if let Some(location) = prop_string(file, storage, props, PR_ATTACH_CONTENT_LOCATION)
        && let Some(name) = name::name_from_location(&location)
    {
        return name;
    }
    let extension = name::extension_for(mime);
    DecodedName {
        name: format!("attachment-{index}.{extension}"),
        raw: None,
        encoding: None,
    }
}

/// 图片附件是 `embedded_image`，其余是 `attachment`。
fn relation_for(mime: &str) -> ChildRelation {
    if mime.trim().to_ascii_lowercase().starts_with("image/") {
        ChildRelation::EmbeddedImage
    } else {
        ChildRelation::Attachment
    }
}

/// 从嵌入消息子存储重建一封最小的 eml（头 + 纯文本或 HTML 正文）。
fn synthetic_eml<F: Read + Seek>(file: &mut CompoundFile<F>, storage: &str) -> Option<Vec<u8>> {
    if !file
        .entry(storage)
        .ok()
        .is_some_and(|entry| entry.is_storage())
    {
        return None;
    }
    let props = read_props(file, storage, HEADER_EMBEDDED)?;
    let mut headers = String::new();
    let sender_name = prop_string(file, storage, &props, PR_SENDER_NAME);
    let sender_email = prop_string(file, storage, &props, PR_SENDER_EMAIL_ADDRESS);
    let from = join_mailbox(&sender_name, &sender_email);
    if !from.is_empty() {
        headers.push_str(&format!("From: {from}\r\n"));
    }
    if let Some(subject) = prop_string(file, storage, &props, PR_SUBJECT) {
        headers.push_str(&format!("Subject: {subject}\r\n"));
    }
    if let Some(raw) = prop_u64(&props, PR_CLIENT_SUBMIT_TIME)
        && let Some(date) = format_filetime(raw)
    {
        headers.push_str(&format!("Date: {date}\r\n"));
    }
    if let Some(id) = prop_string(file, storage, &props, PR_INTERNET_MESSAGE_ID) {
        headers.push_str(&format!("Message-ID: {id}\r\n"));
    }
    let plain = prop_string(file, storage, &props, PR_BODY);
    let html = body_html(file, storage, &props);
    let (content_type, body) = match (plain, html) {
        (Some(plain), _) if !plain.trim().is_empty() => ("text/plain", plain),
        (_, Some(html)) if !html.trim().is_empty() => ("text/html", html),
        _ => return None,
    };
    let mut message = String::new();
    message.push_str(&headers);
    message.push_str("MIME-Version: 1.0\r\n");
    message.push_str(&format!("Content-Type: {content_type}; charset=utf-8\r\n"));
    message.push_str("\r\n");
    message.push_str(&body);
    Some(message.into_bytes())
}

/// 收件人列表（没有 `PR_DISPLAY_TO` 等属性时用）：按类型（1 To、2 Cc、3 Bcc）拼成 `Name <email>`。
fn recipient_list<F: Read + Seek>(
    file: &mut CompoundFile<F>,
    recipients: &[String],
    kind: u32,
) -> Option<String> {
    let mut items = Vec::new();
    for storage in recipients {
        let path = format!("/{storage}");
        let Some(props) = read_props(file, &path, HEADER_SUBOBJECT) else {
            continue;
        };
        if prop_u32(&props, PR_RECIPIENT_TYPE).unwrap_or(1) != kind {
            continue;
        }
        let display = prop_string(file, &path, &props, PR_DISPLAY_NAME);
        let email = prop_string(file, &path, &props, PR_EMAIL_ADDRESS)
            .or_else(|| prop_string(file, &path, &props, PR_SMTP_ADDRESS));
        let item = join_mailbox(&display, &email);
        if !item.is_empty() {
            items.push(item);
        }
    }
    if items.is_empty() {
        None
    } else {
        Some(items.join("; "))
    }
}

/// `Name <email>`；只有一项时就给那一项。
fn join_mailbox(name: &Option<String>, email: &Option<String>) -> String {
    let name = name.as_deref().unwrap_or("").trim();
    let email = email.as_deref().unwrap_or("").trim();
    match (name.is_empty(), email.is_empty()) {
        (true, true) => String::new(),
        (true, false) => email.to_string(),
        (false, true) => name.to_string(),
        (false, false) => format!("{name} <{email}>"),
    }
}

// ---------------------------------------------------------------------------------------------
// 属性流
// ---------------------------------------------------------------------------------------------

/// 读一个存储的 `__properties_version1.0`（`header` 是流头的字节数）。超限或读失败为 `None`。
fn read_props<F: Read + Seek>(
    file: &mut CompoundFile<F>,
    storage: &str,
    header: usize,
) -> Option<Vec<Prop>> {
    let path = join(storage, "__properties_version1.0");
    let data = read_stream(file, &path, MAX_PROP_STREAM)?;
    if data.len() < header {
        return None;
    }
    let mut props = Vec::new();
    let mut offset = header;
    while offset + 16 <= data.len() && props.len() < MAX_PROPS {
        let tag = u32::from_le_bytes(data[offset..offset + 4].try_into().ok()?);
        let mut value = [0_u8; 8];
        value.copy_from_slice(&data[offset + 8..offset + 16]);
        props.push(Prop { tag, value });
        offset += 16;
    }
    Some(props)
}

/// 属性的变长值：`__substg1.0_<标签的十六进制>` 流。定长类型的值在属性条目里，这里返回 `None`。
fn prop_bytes<F: Read + Seek>(
    file: &mut CompoundFile<F>,
    storage: &str,
    props: &[Prop],
    id: u16,
) -> Option<Vec<u8>> {
    let prop = props.iter().find(|prop| prop.id() == id)?;
    let path = join(
        storage,
        &format!("__substg1.0_{:04X}{:04X}", prop.id(), prop.ty()),
    );
    read_stream(file, &path, MAX_PROP_VALUE)
}

/// 属性的字符串值：PT_UNICODE（UTF-16LE）优先，其次 PT_STRING8（按 D52 的识别 / GB18030），
/// 最后 PT_BINARY（按 BOM / meta / D52 解）。
fn prop_string<F: Read + Seek>(
    file: &mut CompoundFile<F>,
    storage: &str,
    props: &[Prop],
    id: u16,
) -> Option<String> {
    let matching: Vec<Prop> = props
        .iter()
        .copied()
        .filter(|prop| prop.id() == id)
        .collect();
    for prop in &matching {
        if prop.ty() == 0x001F {
            let bytes = prop_stream(file, storage, *prop)?;
            let units: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes(*pair))
                .collect();
            let text = String::from_utf16_lossy(&units);
            return Some(text.trim_end_matches('\0').to_string());
        }
    }
    for prop in &matching {
        if prop.ty() == 0x001E {
            let bytes = prop_stream(file, storage, *prop)?;
            return Some(decode_ansi(&bytes));
        }
    }
    for prop in &matching {
        if prop.ty() == 0x0102 {
            let bytes = prop_stream(file, storage, *prop)?;
            let (text, _) = crate::kinds::text::html::decode_document(&bytes, None);
            return Some(text);
        }
    }
    None
}

/// 一个属性条目的变长值（`__substg1.0_<标签>` 流）。
fn prop_stream<F: Read + Seek>(
    file: &mut CompoundFile<F>,
    storage: &str,
    prop: Prop,
) -> Option<Vec<u8>> {
    let path = join(
        storage,
        &format!("__substg1.0_{:04X}{:04X}", prop.id(), prop.ty()),
    );
    read_stream(file, &path, MAX_PROP_VALUE)
}

/// 属性的名称值（附件名）：PT_UNICODE 用 UTF-16 名称解码，PT_STRING8 用 D64 的后三步。
fn prop_name<F: Read + Seek>(
    file: &mut CompoundFile<F>,
    storage: &str,
    props: &[Prop],
    id: u16,
) -> Option<DecodedName> {
    let prop = props.iter().find(|prop| prop.id() == id)?;
    let path = join(
        storage,
        &format!("__substg1.0_{:04X}{:04X}", prop.id(), prop.ty()),
    );
    let bytes = read_stream(file, &path, MAX_PROP_VALUE)?;
    match prop.ty() {
        0x001F => Some(name::decode_utf16_name(&bytes)),
        0x001E => Some(name::decode_name_bytes(&bytes)),
        _ => None,
    }
}

/// ANSI 字符串（PT_STRING8）：先按 D52 识别，认不出按 windows-1252 有损解。
fn decode_ansi(bytes: &[u8]) -> String {
    if let Some(detected) = encoding::detect(bytes) {
        return encoding::decode_all(bytes, detected.encoding).text;
    }
    encoding::decode_labeled(bytes, "windows-1252")
        .map(|decoded| decoded.text)
        .unwrap_or_else(|| String::from_utf8_lossy(bytes).into_owned())
}

/// 定长属性（PT_LONG）。
fn prop_u32(props: &[Prop], id: u16) -> Option<u32> {
    let prop = props
        .iter()
        .find(|prop| prop.id() == id && prop.ty() == 0x0003)?;
    Some(u32::from_le_bytes(prop.value[..4].try_into().ok()?))
}

/// 定长属性（PT_SYSTIME，FILETIME）。
fn prop_u64(props: &[Prop], id: u16) -> Option<u64> {
    let prop = props
        .iter()
        .find(|prop| prop.id() == id && prop.ty() == 0x0040)?;
    Some(u64::from_le_bytes(prop.value))
}

/// 读一个流（至多 `cap` 字节；超过的不读）。
fn read_stream<F: Read + Seek>(
    file: &mut CompoundFile<F>,
    path: &str,
    cap: usize,
) -> Option<Vec<u8>> {
    let entry = file.entry(path).ok()?;
    if !entry.is_stream() || entry.len() > cap as u64 {
        return None;
    }
    let mut stream = file.open_stream(path).ok()?;
    let mut bytes = Vec::with_capacity(entry.len() as usize);
    stream.read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// 流的长度（不是流或没有时为 `None`）。
fn stream_len<F: Read + Seek>(file: &CompoundFile<F>, path: &str) -> Option<u64> {
    let entry = file.entry(path).ok()?;
    entry.is_stream().then_some(entry.len())
}

/// 收集一个存储下的条目名（不递归）。
fn storage_names<F: Read + Seek>(file: &CompoundFile<F>, storage: &str) -> Vec<String> {
    if storage == "/" {
        file.read_root_storage()
            .map(|entry| entry.name().to_string())
            .collect()
    } else {
        file.read_storage(storage)
            .map(|entries| {
                entries
                    .map(|entry| entry.name().to_string())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    }
}

/// 子存储 / 流路径的拼接。
fn join(storage: &str, name: &str) -> String {
    if storage == "/" {
        format!("/{name}")
    } else {
        format!("{storage}/{name}")
    }
}

/// FILETIME（100ns，1601 起）→ `YYYY-MM-DDTHH:MM:SSZ`。
fn format_filetime(raw: u64) -> Option<String> {
    if raw == 0 {
        return None;
    }
    let unix = (raw / 10_000_000) as i64 - 11_644_473_600;
    Some(format_unix(unix))
}

/// Unix 秒 → `YYYY-MM-DDTHH:MM:SSZ`（公历；不需要时区）。
fn format_unix(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rest = secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}

/// 1970-01-01 起的天数 → 公历年月日（Howard Hinnant 的算法）。
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (year + i64::from(month <= 2), month, day)
}
