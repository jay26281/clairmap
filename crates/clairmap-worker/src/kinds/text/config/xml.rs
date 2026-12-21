//! XML 与 XML 形态的 plist（`clairmap.config`）：`quick-xml` 的事件读取（`Reader::from_str`，不开 `encoding`、`serialize` 等特性）。
//!
//! # 映射
//!
//! - 元素路径：`root.child[0].leaf`——同名兄弟元素一律带下标（从 0 起，不管是不是只有一个：流式读取时事先不知道后面还有没有同名
//!   的，统一带下标键才稳定）；不同名的兄弟不互相挤占编号；
//! - 属性：`@名字`，每个属性一个叶子，位置是整个开始标签；
//! - 元素的直接文本（含 CDATA，不含子元素里的文本）拼起来是这个元素的叶子；只有子元素、没有文本的元素不产出；
//!   空元素 `<a/>` 或 `<a></a>` 产出空串；文本原样保留（plist 的 `<string>` 不能去空白）；纯空白的文本不算文本；
//! - 注释（`<!-- -->`）：`paragraph`，文本是注释内容；
//! - 外部引用（只识别，PRS-005）：DOCTYPE 的 `SYSTEM` / `PUBLIC` 目标（plist 的 DTD 记 `remote_template`，其余记 `other`）、
//!   `xml-stylesheet` 处理指令的 `href`（`remote_template`）、`xsi:schemaLocation` / `xsi:noNamespaceSchemaLocation` 里的地址
//!   （`other`）；
//! - 实体：**不展开自定义实体、不读外部 DTD**（红线 3）。`quick_xml::escape::unescape` 只认五个预定义实体与字符引用；
//!   遇到别的实体名时把原文（`&name;`）原样留在文本里，不失败。
//!
//! # 安全
//!
//! - 元素层级超过 [`CONFIG_MAX_DEPTH`]：失败（整份退回行组分块）；栈是显式的 `Vec`，不递归；
//! - 实体炸弹：没有展开就没有炸弹——`&billion;` 留作 7 个字符；
//! - 超长键、超大标量：由 `common::Collected` 的上限截断；
//! - 结束标签与开始标签不匹配、注释里有 `--`：按库的检查失败；错误信息不进输出。

use std::collections::BTreeMap;

use quick_xml::Reader;
use quick_xml::events::Event;

use super::CONFIG_MAX_DEPTH;
use super::common::{self, Collected, LineIndex};
use clairmap_contracts::ir::{ExternalRefKind, FieldRecord, FieldRecordKind};

/// 栈的一层：同名兄弟的计数（名字 → 已出现的个数）。
struct Frame {
    counts: BTreeMap<String, usize>,
    name: String,
    previous_record: Option<FieldRecord>,
    has_child: bool,
    may_supply_label: bool,
    owns_text_record: bool,
    label: Option<String>,
    pending_label: Option<String>,
    tag_start: usize,
    has_attributes: bool,
    /// 这个元素有没有收过文本（决定关闭时产不产出叶子）。
    text: String,
    text_start: usize,
    text_end: usize,
}

impl Frame {
    fn take_label(&mut self, name: &str, is_plist: bool) -> Option<String> {
        self.has_child = true;
        let label = self.pending_label.take();
        let accepts = if is_plist && self.name == "dict" {
            matches!(
                name,
                "string"
                    | "integer"
                    | "real"
                    | "date"
                    | "data"
                    | "true"
                    | "false"
                    | "array"
                    | "dict"
            )
        } else if is_plist {
            return (self.name == "array"
                && matches!(
                    name,
                    "string" | "integer" | "real" | "date" | "data" | "true" | "false"
                ))
            .then(|| self.label.clone())
            .flatten();
        } else {
            name == "value"
        };
        accepts.then_some(label).flatten()
    }

    fn push_child(&mut self, name: &str) -> usize {
        if let Some(count) = self.counts.get_mut(name) {
            *count += 1;
            return *count - 1;
        }
        self.counts.insert(name.to_owned(), 1);
        0
    }
}

pub(crate) fn parse(text: &str, lines: &LineIndex, out: &mut Collected, is_plist: bool) -> bool {
    let mut reader = Reader::from_str(text);
    let config = reader.config_mut();
    config.trim_text(false);
    config.check_comments = true;
    config.check_end_names = true;
    config.expand_empty_elements = false;
    let bytes = text.as_bytes();
    let mut stack: Vec<Frame> = Vec::with_capacity(16);
    let mut path = common::KeyPath::default();
    let mut prev_pos = 0usize;
    let mut elements = 0usize;
    loop {
        let event = match reader.read_event() {
            Ok(event) => event,
            Err(_) => return false,
        };
        let pos_after = reader.buffer_position() as usize;
        match event {
            Event::Start(ref start) | Event::Empty(ref start) => {
                elements += 1;
                let empty = matches!(event, Event::Empty(_));
                let full_name = start.name();
                let name = String::from_utf8_lossy(full_name.local_name().as_ref()).into_owned();
                let tag_start = markup_start(bytes, prev_pos);
                out.coverage.mark(tag_start..pos_after);
                if stack.len() >= CONFIG_MAX_DEPTH {
                    return false;
                }
                let index = stack
                    .last_mut()
                    .map(|frame| frame.push_child(&name))
                    .unwrap_or(0);
                let plain_name = std::str::from_utf8(full_name.as_ref()).unwrap_or_default();
                let may_supply_label = stack
                    .last()
                    .is_none_or(|frame| frame.pending_label.is_none());
                let label = stack
                    .last_mut()
                    .and_then(|frame| frame.take_label(plain_name, is_plist));
                let kind = if is_plist && plain_name == "dict" {
                    FieldRecordKind::Dictionary
                } else {
                    FieldRecordKind::Element
                };
                let previous_record = path.set_record(kind, tag_start);
                path.push_element(&name, index);
                let before_attributes = out.accounted_blocks();
                let Some(attribute_label) =
                    attributes(start, &path, tag_start, pos_after, lines, out)
                else {
                    return false;
                };
                if empty {
                    if label.is_some()
                        && let Some(previous) = previous_record
                    {
                        path.restore_record(Some(previous));
                    }
                    common::emit_labeled_leaf(out, lines, &path, label, "", tag_start..pos_after);
                    path.restore_record(previous_record);
                    path.pop();
                } else {
                    stack.push(Frame {
                        counts: BTreeMap::new(),
                        name: plain_name.to_owned(),
                        previous_record,
                        has_child: false,
                        may_supply_label,
                        owns_text_record: attribute_label.is_some() && label.is_none(),
                        label: label.or(attribute_label),
                        pending_label: None,
                        tag_start,
                        has_attributes: out.accounted_blocks() != before_attributes,
                        text: String::new(),
                        text_start: pos_after,
                        text_end: pos_after,
                    });
                }
            }
            Event::End(_) => {
                let Some(frame) = stack.pop() else {
                    return false;
                };
                out.coverage.mark(markup_start(bytes, prev_pos)..pos_after);
                if frame.text_start < frame.text_end && !frame.text.trim().is_empty() {
                    // 简单子元素的值与其兄弟字段同属父元素。混合内容只保留旧块。
                    if frame.has_child {
                        path.restore_record(None);
                    } else if !frame.owns_text_record
                        && let Some(parent) = frame.previous_record
                    {
                        path.restore_record(Some(parent));
                    }
                    common::emit_labeled_leaf(
                        out,
                        lines,
                        &path,
                        frame.label,
                        &frame.text,
                        frame.text_start..frame.text_end,
                    );
                    if !frame.has_child
                        && frame.may_supply_label
                        && let Some(parent) = stack.last_mut()
                    {
                        let names_key = if is_plist {
                            parent.name == "dict" && frame.name == "key"
                        } else {
                            matches!(frame.name.as_str(), "name" | "key")
                        };
                        if names_key {
                            parent.pending_label = common::pair_label(&frame.text);
                        }
                    }
                } else if !frame.has_child && !frame.has_attributes {
                    if frame.label.is_some()
                        && let Some(parent) = frame.previous_record
                    {
                        path.restore_record(Some(parent));
                    }
                    common::emit_labeled_leaf(
                        out,
                        lines,
                        &path,
                        frame.label,
                        "",
                        frame.tag_start..pos_after,
                    );
                }
                path.restore_record(frame.previous_record);
                path.pop();
            }
            Event::Text(t) => {
                let raw: &[u8] = t.as_ref();
                let start = pos_after.saturating_sub(raw.len());
                let decoded = match decode_text(raw) {
                    Decoded::Text(decoded) => decoded,
                    Decoded::Failed => return false,
                };
                // 纯空白的文本：元素还没有文本时不算数（缩进），已经有了就原样接着（引用之间的空格）
                let is_ws = decoded.trim().is_empty();
                if let Some(frame) = stack.last_mut()
                    && (!is_ws || !frame.text.is_empty())
                {
                    out.coverage.mark(start..pos_after);
                    if !is_ws {
                        frame.pending_label = None;
                    }
                    if frame.text.is_empty() {
                        frame.text_start = start;
                    }
                    frame.text.push_str(&decoded);
                    frame.text_end = pos_after;
                }
                // 顶层的文本不产出（不是键值）
            }
            Event::CData(c) => {
                let raw: &[u8] = c.as_ref();
                let start = pos_after.saturating_sub(raw.len() + 12);
                let inner = String::from_utf8_lossy(raw).into_owned();
                if let Some(frame) = stack.last_mut() {
                    out.coverage.mark(start..pos_after);
                    if !inner.trim().is_empty() {
                        frame.pending_label = None;
                    }
                    if frame.text.is_empty() {
                        frame.text_start = start;
                    }
                    frame.text.push_str(&inner);
                    frame.text_end = pos_after;
                }
            }
            Event::Comment(c) => {
                let raw: &[u8] = c.as_ref();
                let start = pos_after.saturating_sub(raw.len() + 7);
                let body = String::from_utf8_lossy(raw).into_owned();
                out.comment(&body, start, pos_after, lines);
            }
            Event::DocType(dt) => {
                out.coverage.mark(markup_start(bytes, prev_pos)..pos_after);
                let raw = String::from_utf8_lossy(dt.as_ref()).into_owned();
                for target in quoted_after(&raw, &["SYSTEM", "PUBLIC"]) {
                    out.external_ref(
                        if is_plist {
                            ExternalRefKind::RemoteTemplate
                        } else {
                            ExternalRefKind::Other
                        },
                        &target,
                    );
                }
            }
            Event::PI(pi) => {
                let raw = String::from_utf8_lossy(pi.as_ref()).into_owned();
                if raw.trim_start().starts_with("xml-stylesheet") {
                    out.coverage.mark(markup_start(bytes, prev_pos)..pos_after);
                    for target in quoted_after(&raw, &["href="]) {
                        out.external_ref(ExternalRefKind::RemoteTemplate, &target);
                    }
                }
            }
            // 整段文本只是一个引用时库单独给 GeneralRef 事件：当作文本处理（解预定义实体与字符引用，别的原样留）
            Event::GeneralRef(reference) => {
                let name: &[u8] = reference.as_ref();
                let start = pos_after.saturating_sub(name.len() + 2);
                let mut raw = Vec::with_capacity(name.len() + 2);
                raw.push(b'&');
                raw.extend_from_slice(name);
                raw.push(b';');
                let decoded = match decode_text(&raw) {
                    Decoded::Text(decoded) => decoded,
                    Decoded::Failed => return false,
                };
                if let Some(frame) = stack.last_mut() {
                    out.coverage.mark(start..pos_after);
                    frame.pending_label = None;
                    if frame.text.is_empty() {
                        frame.text_start = start;
                    }
                    frame.text.push_str(&decoded);
                    frame.text_end = pos_after;
                }
            }
            Event::Decl(_) => out.coverage.mark(markup_start(bytes, prev_pos)..pos_after),
            Event::Eof => break,
        }
        prev_pos = pos_after;
    }
    // 一个元素都没有（纯文字、空文件）：不是 XML
    elements > 0 && stack.is_empty()
}

/// 标记的起点：上一个事件之后跳过空白（空白属于文本事件，标记前面没有别的）。
fn markup_start(bytes: &[u8], prev_pos: usize) -> usize {
    let mut i = prev_pos.min(bytes.len());
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r') {
        i += 1;
    }
    i
}

fn attributes(
    start: &quick_xml::events::BytesStart<'_>,
    path: &common::KeyPath,
    tag_start: usize,
    tag_end: usize,
    lines: &LineIndex,
    out: &mut Collected,
) -> Option<Option<String>> {
    let (label, count) = attribute_pair(start);
    let mut attrs = start.attributes();
    attrs.with_checks(false);
    for attr in attrs {
        let attr = match attr {
            Ok(attr) => attr,
            Err(_) => return None,
        };
        let full = String::from_utf8_lossy(attr.key.as_ref()).into_owned();
        let local = String::from_utf8_lossy(attr.key.local_name().as_ref()).into_owned();
        let raw_value = match decode_text(&attr.value) {
            Decoded::Text(value) => value,
            Decoded::Failed => return None,
        };
        // schemaLocation：成对的“命名空间 地址”，只取地址；noNamespaceSchemaLocation 只有一个地址
        if local == "schemaLocation" || local == "noNamespaceSchemaLocation" {
            let mut parts = raw_value.split_ascii_whitespace();
            if local == "noNamespaceSchemaLocation" {
                if let Some(target) = parts.next() {
                    out.external_ref(ExternalRefKind::Other, target);
                }
            } else {
                while let (Some(_), Some(target)) = (parts.next(), parts.next()) {
                    out.external_ref(ExternalRefKind::Other, target);
                }
            }
        }
        let mut attr_path = path.clone();
        attr_path.push_attribute(&full);
        let paired = if full == "value" && count == 1 {
            label.clone()
        } else {
            None
        };
        common::emit_labeled_leaf(
            out,
            lines,
            &attr_path,
            paired,
            &raw_value,
            tag_start..tag_end,
        );
    }
    Some(if count == 0 && start.name().as_ref() != b"add" {
        label
    } else {
        None
    })
}

/// 只识别白名单标签上的唯一 name/key 与 value。重复属性和命名空间前缀不参与配对。
fn attribute_pair(start: &quick_xml::events::BytesStart<'_>) -> (Option<String>, usize) {
    if !matches!(
        start.name().as_ref(),
        b"add" | b"entry" | b"property" | b"param" | b"setting"
    ) {
        return (None, 0);
    }
    let mut attrs = start.attributes();
    attrs.with_checks(false);
    let mut aliases = 0;
    let mut values = 0;
    let mut label = None;
    for attr in attrs.flatten() {
        match attr.key.as_ref() {
            b"key" | b"name" => {
                aliases += 1;
                if aliases == 1
                    && let Decoded::Text(text) = decode_text(&attr.value)
                {
                    label = common::pair_label(&text);
                }
            }
            b"value" => values += 1,
            _ => {}
        }
    }
    (if aliases == 1 { label } else { None }, values)
}

/// 解文本的结论：解出的文本、原样保留（有自定义实体名）、或不合法（字符引用越界、`&` 没收口）。
enum Decoded {
    Text(String),
    Failed,
}

/// 解文本：只认五个预定义实体与字符引用；别的实体名原样保留（`&name;` 留在文本里，不展开）。
fn decode_text(raw: &[u8]) -> Decoded {
    let text = String::from_utf8_lossy(raw).into_owned();
    if !text.contains('&') {
        return Decoded::Text(text);
    }
    if let Ok(decoded) = quick_xml::escape::unescape(&text) {
        return Decoded::Text(decoded.into_owned());
    }
    // 有解不了的：逐段解。`&...;` 整段能解就解；解不了的是实体名就原样留，别的（越界的字符引用、没收口的 `&`）算失败
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let Some(semi) = tail.find(';') else {
            return Decoded::Failed;
        };
        let piece = &tail[..=semi];
        match quick_xml::escape::unescape(piece) {
            Ok(decoded) => out.push_str(&decoded),
            Err(quick_xml::escape::EscapeError::UnrecognizedEntity(_, _)) => out.push_str(piece),
            Err(_) => return Decoded::Failed,
        }
        rest = &tail[semi + 1..];
    }
    out.push_str(rest);
    Decoded::Text(out)
}

/// `raw` 里每个 `keywords[i]` 后面（允许空白）用引号包着的值。
fn quoted_after(raw: &str, keywords: &[&str]) -> Vec<String> {
    let mut result = Vec::new();
    for keyword in keywords {
        let mut from = 0usize;
        while let Some(at) = raw[from..].find(keyword) {
            let after = from + at + keyword.len();
            let tail = raw.get(after..).unwrap_or("");
            let tail = tail.trim_start();
            let quote = tail.chars().next();
            if matches!(quote, Some('"') | Some('\'')) {
                let q = quote.unwrap_or('"');
                if let Some(end) = tail[1..].find(q)
                    && let Some(value) = tail.get(1..1 + end)
                {
                    result.push(value.to_owned());
                }
            }
            from = after;
        }
    }
    result
}
