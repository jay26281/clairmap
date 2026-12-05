//! `clairmap.drawio`：drawio、dio（ADR-0036 D66 第 6 点）。
//!
//! # 映射
//!
//! - `mxfile` 里的每个 `diagram` 是一页：`locator.page` 从 1 起，页名（`name` 属性，缺省用 `id`，再缺省用 `Page N`）
//!   作 `heading`；
//! - 页内容两种形态：未压缩时是嵌套的 `<mxGraphModel>`；压缩页是 `diagram` 的直接文本，按
//!   Base64 → raw deflate → URL 解码还原成同一段 XML（drawio 的 `encodeURIComponent` + pako 约定）；
//! - 每个 `mxCell` / `UserObject` / `object` 的 `value`（`mxCell`）或 `label`（`UserObject`、`object`）是一个
//!   `paragraph`，`tooltip` 也是一个 `paragraph`；值里的 HTML 标签去掉标记、只留文字（`<br>` 换成换行），实体解码；
//! - 其余非标准属性（`id`、`style`、`parent` 等绘图属性之外的自定义属性）各一个 `key_value`，键是
//!   `<对象 id>.<属性名>`（没有 id 时就是属性名）；
//! - `link` 属性里的远程地址进 `external_refs`（`http` / `https` / `ftp` 记 `hyperlink`，`\\` 开头记 `unc_path`），
//!   只记录、绝不访问（PRS-005）。
//!
//! # 安全
//!
//! - XML 用 `quick-xml` 的事件读取：不展开自定义实体、不读外部 DTD（红线 3）；未知实体原样留在文本里；
//! - 解压受炸弹判定约束：解出超过 [`PAGE_MAX_BYTES`] 且超过压缩前 [`BOMB_RATIO`] 倍即停，这一页不产出，标
//!   `partial_failure`，解压出的字节计入略去量；
//! - 输入整份读进内存，至多 [`INPUT_MAX_BYTES`]（与 `clairmap.config` 的文档上限一致）；没读的字节由任务入口计为略去；
//! - 不递归：外层文档与还原出来的页片段都用显式循环。

use std::io::Read;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use clairmap_contracts::ir::{BlockKind, ExternalRefKind, Locator, QualityFlag, TextEncoding};
use clairmap_contracts::worker::{Task, WireExternalRef};
use flate2::read::DeflateDecoder;
use quick_xml::Reader;
use quick_xml::events::Event;

use crate::frame::{ConnError, IrSink};
use crate::kinds::text::blocks::{BlockEmitter, BlockSpec};
use crate::kinds::text::plain::TextOutcome;
use crate::kinds::text::source::{Source, SourceError};

/// 整份输入的内存上限（字节）：超过就停下不再读，没读的字节由任务入口计为略去并标 `truncated`。
pub(crate) const INPUT_MAX_BYTES: usize = 64 << 20;

/// 一页压缩内容解压后的上限（字节）。
pub(crate) const PAGE_MAX_BYTES: usize = 64 << 20;

/// 解压炸弹的压缩比上限：解出超过 [`PAGE_MAX_BYTES`] **且**超过压缩前这么多倍就停。
pub(crate) const BOMB_RATIO: usize = 1000;

/// 绘图元素的绘图属性（不算自定义属性）。`value` / `label` / `tooltip` / `link` 另有专门的去处，也在这一表里。
const DRAWING_ATTRIBUTES: &[&str] = &[
    "id",
    "value",
    "label",
    "tooltip",
    "link",
    "style",
    "parent",
    "vertex",
    "edge",
    "source",
    "target",
    "connectable",
    "collapsed",
    "editable",
    "movable",
    "resizable",
    "rotatable",
    "size",
    "visible",
    "html",
    "placeholders",
    "placeholder",
    "page",
    "pageWidth",
    "pageHeight",
    "background",
    "grid",
    "gridSize",
    "guides",
    "tooltips",
    "connect",
    "arrows",
    "fold",
    "math",
    "shadow",
    "toolbar",
    "nav",
    "save",
    "open",
    "border",
    "as",
];

/// 入口：从 `source` 读输入（文本类编码由 `encoding` 给出，二进制类为 `None`），产出块。见模块文档。
pub(crate) fn parse<S: Source, Sink: IrSink>(
    source: &mut S,
    encoding: Option<TextEncoding>,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    _task: &Task,
) -> Result<TextOutcome, ConnError> {
    let raw = read_input(source)?;
    let decoded =
        crate::kinds::text::encoding::decode_all(&raw, encoding.unwrap_or(TextEncoding::Utf8));
    let mut quality = Vec::new();
    if decoded.invalid {
        push_flag(&mut quality, QualityFlag::PartialFailure);
    }
    let mut refs = Vec::new();
    parse_mxfile(&decoded.text, emitter, sink, &mut refs, &mut quality)?;
    if !refs.is_empty() {
        // 先冲出攒着的块；之后的 `ir-refs` 由任务入口按协议发（只记录，PRS-005）。
        emitter.refs(sink, refs)?;
    }
    quality.extend(emitter.quality());
    Ok(TextOutcome {
        stats: clairmap_contracts::worker::DoneStats::default(),
        quality,
    })
}

fn read_input<S: Source>(source: &mut S) -> Result<Vec<u8>, ConnError> {
    let mut raw = Vec::new();
    while !source.finished() {
        match source.next_chunk() {
            Ok([]) => break,
            Ok(chunk) => {
                raw.extend_from_slice(chunk);
                if raw.len() > INPUT_MAX_BYTES {
                    break;
                }
            }
            Err(SourceError::Quota { .. }) => break,
            Err(SourceError::Io) => return Err(ConnError::Broken),
        }
    }
    Ok(raw)
}

/// 解析 `mxfile`（外层 XML）：逐页发 `heading`，未压缩的页就地处理，压缩的页在 `</diagram>` 处还原后再处理。
fn parse_mxfile<Sink: IrSink>(
    text: &str,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    refs: &mut Vec<WireExternalRef>,
    quality: &mut Vec<QualityFlag>,
) -> Result<(), ConnError> {
    let mut reader = Reader::from_str(text);
    configure(&mut reader);
    let mut stack: Vec<String> = Vec::new();
    // 当前 diagram：页号与它的栈深度；直接文本只在栈顶就是它时收集（压缩页的 Base64）。
    let mut diagram: Option<(u32, usize)> = None;
    let mut page_text = String::new();
    let mut page = 0_u32;
    let mut elements = 0_usize;
    loop {
        let event = match reader.read_event() {
            Ok(event) => event,
            Err(_) => {
                push_flag(quality, QualityFlag::PartialFailure);
                break;
            }
        };
        match event {
            Event::Start(start) => {
                elements += 1;
                let name = local_name(start.name().as_ref());
                let Some(attrs) = attributes(&start, quality) else {
                    push_flag(quality, QualityFlag::PartialFailure);
                    break;
                };
                if name == "diagram" && diagram.is_none() {
                    page = page.saturating_add(1);
                    let page_name = attr_value(&attrs, "name")
                        .map(str::to_owned)
                        .or_else(|| attr_value(&attrs, "id").map(str::to_owned))
                        .unwrap_or_else(|| format!("Page {page}"));
                    emit_heading(emitter, sink, page, &page_name)?;
                    page_text.clear();
                    stack.push(name);
                    diagram = Some((page, stack.len()));
                    continue;
                }
                handle_element(&name, &attrs, page, emitter, sink, refs)?;
                stack.push(name);
            }
            Event::Empty(empty) => {
                elements += 1;
                let name = local_name(empty.name().as_ref());
                let Some(attrs) = attributes(&empty, quality) else {
                    push_flag(quality, QualityFlag::PartialFailure);
                    break;
                };
                if name == "diagram" && diagram.is_none() {
                    page = page.saturating_add(1);
                    let page_name = attr_value(&attrs, "name")
                        .map(str::to_owned)
                        .or_else(|| attr_value(&attrs, "id").map(str::to_owned))
                        .unwrap_or_else(|| format!("Page {page}"));
                    emit_heading(emitter, sink, page, &page_name)?;
                    continue;
                }
                handle_element(&name, &attrs, page, emitter, sink, refs)?;
            }
            Event::End(_) => {
                let Some(name) = stack.pop() else {
                    push_flag(quality, QualityFlag::PartialFailure);
                    break;
                };
                if let Some((page, depth)) = diagram
                    && name == "diagram"
                    && stack.len() + 1 == depth
                {
                    let text = std::mem::take(&mut page_text);
                    parse_page_text(&text, page, emitter, sink, refs, quality)?;
                    diagram = None;
                }
            }
            Event::Text(t) => {
                if let Some((_, depth)) = diagram
                    && stack.len() == depth
                {
                    let raw: &[u8] = t.as_ref();
                    page_text.push_str(&String::from_utf8_lossy(raw));
                }
            }
            Event::CData(c) => {
                if let Some((_, depth)) = diagram
                    && stack.len() == depth
                {
                    page_text.push_str(&String::from_utf8_lossy(c.as_ref()));
                }
            }
            Event::GeneralRef(reference) => {
                if let Some((_, depth)) = diagram
                    && stack.len() == depth
                {
                    let name: &[u8] = reference.as_ref();
                    page_text.push('&');
                    page_text.push_str(&String::from_utf8_lossy(name));
                    page_text.push(';');
                }
            }
            Event::DocType(_) | Event::PI(_) | Event::Comment(_) | Event::Decl(_) => {}
            Event::Eof => break,
        }
    }
    // 一个元素都没有，或有没收口的元素：不是完整的 drawio XML（扩展名对但内容不对）
    if elements == 0 || !stack.is_empty() {
        push_flag(quality, QualityFlag::PartialFailure);
    }
    Ok(())
}

/// 一页的文本内容：空白或空 → 没有内容；以 `<` 开头按未压缩的 XML 片段处理（少见：diagram 里直接嵌 XML 文本）；
/// 否则按 Base64 → raw deflate → URL 解码还原，再按 XML 片段处理。
fn parse_page_text<Sink: IrSink>(
    text: &str,
    page: u32,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    refs: &mut Vec<WireExternalRef>,
    quality: &mut Vec<QualityFlag>,
) -> Result<(), ConnError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(());
    }
    if trimmed.starts_with('<') {
        return parse_fragment(trimmed, page, emitter, sink, refs, quality);
    }
    let Some(xml) = decompress_page(trimmed) else {
        // 解不出来或炸弹：这一页没有内容
        push_flag(quality, QualityFlag::PartialFailure);
        emitter.note_omitted(text.len() as u64);
        return Ok(());
    };
    parse_fragment(&xml, page, emitter, sink, refs, quality)
}

/// Base64 → raw deflate → URL 解码。失败或触发炸弹判定时返回 `None`。
fn decompress_page(text: &str) -> Option<String> {
    let compact: String = text
        .chars()
        .filter(|ch| !ch.is_ascii_whitespace())
        .collect();
    let compressed = BASE64.decode(compact.as_bytes()).ok()?;
    let inflated = inflate_limited(&compressed)?;
    let decoded = percent_encoding::percent_decode(&inflated).decode_utf8_lossy();
    Some(decoded.into_owned())
}

/// raw deflate 解压，带炸弹判定：解出超过 [`PAGE_MAX_BYTES`] 且超过压缩前 [`BOMB_RATIO`] 倍即停。
fn inflate_limited(compressed: &[u8]) -> Option<Vec<u8>> {
    let mut decoder = DeflateDecoder::new(compressed);
    let mut out = Vec::new();
    let mut buf = [0_u8; 32 * 1024];
    loop {
        match decoder.read(&mut buf) {
            Ok(0) => break,
            Ok(read) => {
                out.extend_from_slice(&buf[..read]);
                if out.len() > PAGE_MAX_BYTES
                    && out.len() > compressed.len().saturating_mul(BOMB_RATIO)
                {
                    return None;
                }
            }
            Err(_) => return None,
        }
    }
    Some(out)
}

/// 还原出来的页片段：每个 `mxCell` / `UserObject` / `object` 的标签、提示与自定义属性。
fn parse_fragment<Sink: IrSink>(
    text: &str,
    page: u32,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    refs: &mut Vec<WireExternalRef>,
    quality: &mut Vec<QualityFlag>,
) -> Result<(), ConnError> {
    let mut reader = Reader::from_str(text);
    configure(&mut reader);
    let mut depth = 0_usize;
    loop {
        let event = match reader.read_event() {
            Ok(event) => event,
            Err(_) => {
                push_flag(quality, QualityFlag::PartialFailure);
                break;
            }
        };
        match event {
            Event::Start(start) => {
                depth = depth.saturating_add(1);
                let name = local_name(start.name().as_ref());
                let Some(attrs) = attributes(&start, quality) else {
                    push_flag(quality, QualityFlag::PartialFailure);
                    break;
                };
                handle_element(&name, &attrs, page, emitter, sink, refs)?;
            }
            Event::Empty(empty) => {
                let name = local_name(empty.name().as_ref());
                let Some(attrs) = attributes(&empty, quality) else {
                    push_flag(quality, QualityFlag::PartialFailure);
                    break;
                };
                handle_element(&name, &attrs, page, emitter, sink, refs)?;
            }
            Event::End(_) => {
                depth = depth.saturating_sub(1);
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if depth != 0 {
        push_flag(quality, QualityFlag::PartialFailure);
    }
    Ok(())
}

/// 一个绘图元素（`mxCell` / `UserObject` / `object`）：标签、提示各一块，自定义属性各一块，链接进外部引用。
fn handle_element<Sink: IrSink>(
    name: &str,
    attrs: &[(String, String)],
    page: u32,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    refs: &mut Vec<WireExternalRef>,
) -> Result<(), ConnError> {
    if !matches!(name, "mxCell" | "UserObject" | "object") {
        return Ok(());
    }
    let locator = Locator {
        page: Some(page),
        ..Locator::default()
    };
    let mut last = None;
    // `value`（mxCell）与 `label`（UserObject、object）：有的格式两个都带，两个都产出
    for key in ["value", "label", "tooltip"] {
        let Some(raw) = attr_value(attrs, key) else {
            continue;
        };
        let text = html_to_text(raw);
        if text.trim().is_empty() {
            continue;
        }
        let spec = BlockSpec::new(BlockKind::Paragraph, text, locator.clone());
        if let Some(no) = emitter.emit(sink, spec)? {
            last = Some(no);
        }
    }
    let id = attr_value(attrs, "id").filter(|id| !id.is_empty());
    for (key, value) in attrs {
        if DRAWING_ATTRIBUTES.contains(&key.as_str()) {
            continue;
        }
        let text = html_to_text(value);
        if text.is_empty() {
            continue;
        }
        let path = match id {
            Some(id) => format!("{id}.{key}"),
            None => key.clone(),
        };
        let spec = BlockSpec::new(BlockKind::KeyValue { key: path }, text, locator.clone());
        if let Some(no) = emitter.emit(sink, spec)? {
            last = Some(no);
        }
    }
    if let Some(target) = attr_value(attrs, "link")
        && let Some(kind) = external_kind(target)
    {
        refs.push(WireExternalRef {
            kind,
            target: target.to_owned(),
            block: last.map(|no| no.0),
        });
    }
    Ok(())
}

fn emit_heading<Sink: IrSink>(
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    page: u32,
    name: &str,
) -> Result<(), ConnError> {
    let locator = Locator {
        page: Some(page),
        ..Locator::default()
    };
    let spec = BlockSpec::new(BlockKind::Heading { level: 1 }, name.to_owned(), locator);
    emitter.emit(sink, spec)?;
    Ok(())
}

/// `link` 的目标分类：远程地址与 UNC 路径只记录，其余（如 `data:page/...` 的内部链接）不算外部引用。
fn external_kind(target: &str) -> Option<ExternalRefKind> {
    let trimmed = target.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("ftp://")
    {
        Some(ExternalRefKind::Hyperlink)
    } else if trimmed.starts_with("\\\\") {
        Some(ExternalRefKind::UncPath)
    } else {
        None
    }
}

fn configure(reader: &mut Reader<&[u8]>) {
    let config = reader.config_mut();
    // 文本原样保留（压缩页的 Base64 不能去空白以外的任何处理；标签文字的空格也要留着）
    config.trim_text(false);
    config.check_comments = true;
    config.check_end_names = true;
    config.expand_empty_elements = false;
}

fn local_name(raw: &[u8]) -> String {
    // 去掉命名空间前缀（drawio 的页片段有时带 `mxGraphModel` 的默认命名空间）
    let raw = match raw.iter().rposition(|byte| *byte == b':') {
        Some(at) => &raw[at + 1..],
        None => raw,
    };
    String::from_utf8_lossy(raw).into_owned()
}

fn attr_value<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

/// 元素的属性（已解 XML 实体）；值不合法时返回 `None`（调用方按 `partial_failure` 处理）。
fn attributes(
    start: &quick_xml::events::BytesStart<'_>,
    _quality: &mut Vec<QualityFlag>,
) -> Option<Vec<(String, String)>> {
    let mut attrs = start.attributes();
    attrs.with_checks(false);
    let mut out = Vec::new();
    for attr in attrs {
        let attr = attr.ok()?;
        let key = local_name(attr.key.as_ref());
        let value = decode_xml_text(&attr.value)?;
        out.push((key, value));
    }
    Some(out)
}

/// 解 XML 文本：五个预定义实体与字符引用解出，自定义实体原样保留（不展开，红线 3）。
fn decode_xml_text(raw: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(raw);
    if !text.contains('&') {
        return Some(text.into_owned());
    }
    let mut out = String::with_capacity(text.len());
    let mut rest: &str = &text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        let Some(semi) = tail.find(';') else {
            // 没收口的 `&`：原样保留（属性值里的引号已由 XML 层处理）
            out.push('&');
            rest = &tail[1..];
            continue;
        };
        let piece = &tail[..=semi];
        match quick_xml::escape::unescape(piece) {
            Ok(decoded) => out.push_str(&decoded),
            Err(quick_xml::escape::EscapeError::UnrecognizedEntity(_, _)) => out.push_str(piece),
            Err(_) => return None,
        }
        rest = &tail[semi + 1..];
    }
    out.push_str(rest);
    Some(out)
}

/// 把 drawio 的 HTML 标签文字变成纯文本：去掉标签（`<br>` 换行），解 HTML 实体。
///
/// 只处理常见的实体与字符引用；认不出的实体原样保留，不失败。没有递归、没有分配随嵌套增长。
pub(crate) fn html_to_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while !rest.is_empty() {
        if let Some(tail) = rest.strip_prefix('<') {
            // 标签：找到 `>`；`<br>` 类换成换行，其余整个去掉
            let Some(end) = tail.find('>') else {
                // 没有收口的 `<`：按文字保留
                out.push('<');
                rest = tail;
                continue;
            };
            let tag = &tail[..end];
            let name = tag
                .trim_start_matches('/')
                .split(|ch: char| ch.is_ascii_whitespace() || ch == '/')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            if matches!(
                name.as_str(),
                "br" | "p" | "div" | "li" | "tr" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
            ) {
                out.push('\n');
            }
            rest = &tail[end + 1..];
        } else if let Some(tail) = rest.strip_prefix('&') {
            let Some(end) = tail.find(';').filter(|end| *end <= 12) else {
                out.push('&');
                rest = tail;
                continue;
            };
            let entity = &tail[..end];
            match decode_html_entity(entity) {
                Some(ch) => out.push(ch),
                None => {
                    // 认不出的实体原样保留
                    out.push('&');
                    out.push_str(entity);
                    out.push(';');
                }
            }
            rest = &tail[end + 1..];
        } else {
            let ch = rest.chars().next().unwrap_or(' ');
            out.push(ch);
            rest = &rest[ch.len_utf8()..];
        }
    }
    out.trim().to_owned()
}

fn decode_html_entity(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some('\u{00A0}'),
        _ => {
            let code = if let Some(hex) = entity
                .strip_prefix("#x")
                .or_else(|| entity.strip_prefix("#X"))
            {
                u32::from_str_radix(hex, 16).ok()?
            } else {
                entity.strip_prefix('#')?.parse::<u32>().ok()?
            };
            char::from_u32(code)
        }
    }
}

fn push_flag(quality: &mut Vec<QualityFlag>, flag: QualityFlag) {
    if !quality.contains(&flag) {
        quality.push(flag);
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use clairmap_contracts::ir::BlockKind;
    use clairmap_contracts::worker::{DoneStatus, FrameKind};

    use super::*;
    use crate::kinds::text::tests::{run_fake, run_fake_full, task_for};

    /// drawio 的压缩页：`Base64(raw deflate(encodeURIComponent(xml)))`。测试里把整段 XML 都百分号编码，
    /// 比 `encodeURIComponent` 编得更多，但仍是合法的百分号编码。
    fn compressed_page(xml: &str) -> String {
        let encoded =
            percent_encoding::utf8_percent_encode(xml, percent_encoding::NON_ALPHANUMERIC)
                .to_string();
        deflate_base64(encoded.as_bytes())
    }

    /// 已编码内容的压缩形态（`encodeURIComponent` 对 ASCII 字母数字原样保留，炸弹样本不必再编码一遍）。
    fn deflate_base64(bytes: &[u8]) -> String {
        let mut encoder =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(bytes).expect("写压缩流");
        let compressed = encoder.finish().expect("压缩");
        BASE64.encode(compressed)
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_drawio_plain_page_emits_heading_labels_attributes_and_refs() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<mxfile host="app.diagrams.net">
  <diagram id="p1" name="第 1 页">
    <mxGraphModel><root>
      <mxCell id="0"/>
      <mxCell id="1" parent="0"/>
      <mxCell id="2" value="&lt;b&gt;登录&lt;/b&gt; &amp; 口令&lt;br&gt;下一行" tooltip="提示文字" link="https://example.com/a" owner="张三" custom="值"/>
      <UserObject label="用户对象" link="\\srv\share\x" data-x="1"><mxCell id="3"/></UserObject>
      <object label="对象" note="说明"><mxCell id="4"/></object>
    </root></mxGraphModel>
  </diagram>
</mxfile>
"#;
        let task = task_for(xml.as_bytes(), Some("drawio"));
        let run = run_fake_full(xml.as_bytes(), &task, 7);
        let head = run.head.expect("ir-head");
        assert_eq!(head.parser.id, "clairmap.drawio");
        assert_eq!(head.format.detected, "drawio");
        assert_eq!(run.done.status, DoneStatus::Ok);
        assert!(run.done.quality.is_empty(), "{:?}", run.done.quality);
        let heading = run
            .blocks
            .iter()
            .find(|b| matches!(b.kind, BlockKind::Heading { .. }))
            .expect("页名 heading");
        assert_eq!(heading.text, "第 1 页");
        assert_eq!(heading.locator.page, Some(1));
        let paragraphs: Vec<&str> = run
            .blocks
            .iter()
            .filter(|b| matches!(b.kind, BlockKind::Paragraph))
            .map(|b| b.text.as_str())
            .collect();
        assert!(
            paragraphs.contains(&"登录 & 口令\n下一行"),
            "{paragraphs:?}"
        );
        assert!(paragraphs.contains(&"提示文字"), "{paragraphs:?}");
        assert!(paragraphs.contains(&"用户对象"), "{paragraphs:?}");
        assert!(paragraphs.contains(&"对象"), "{paragraphs:?}");
        let kv: Vec<(&str, &str)> = run
            .blocks
            .iter()
            .filter_map(|b| match &b.kind {
                BlockKind::KeyValue { key } => Some((key.as_str(), b.text.as_str())),
                _ => None,
            })
            .collect();
        assert!(kv.contains(&("2.owner", "张三")), "{kv:?}");
        assert!(kv.contains(&("2.custom", "值")), "{kv:?}");
        assert!(kv.contains(&("data-x", "1")), "{kv:?}");
        assert!(kv.contains(&("note", "说明")), "{kv:?}");
        // 绘图属性（id、parent、style 等）不产出自定义属性块
        assert!(!kv.iter().any(|(key, _)| key.starts_with("2.id")), "{kv:?}");
        // 远程地址与 UNC 只记录
        let targets: Vec<&str> = run.refs.iter().map(|r| r.target.as_str()).collect();
        assert_eq!(
            targets,
            ["https://example.com/a", "\\\\srv\\share\\x"],
            "{targets:?}"
        );
        assert!(run.refs.iter().all(|r| r.block.is_some()));
        // 帧序：块在引用之前
        let last_blocks = run
            .kinds
            .iter()
            .rposition(|kind| *kind == FrameKind::IrBlocks)
            .expect("块帧");
        let first_refs = run
            .kinds
            .iter()
            .position(|kind| *kind == FrameKind::IrRefs)
            .expect("引用帧");
        assert!(last_blocks < first_refs, "{:?}", run.kinds);
        assert!(!run.refs.iter().any(|r| r.target.contains("data:page")));
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_drawio_compressed_page_round_trips_base64_deflate_and_url_decoding() {
        let inner = r#"<mxGraphModel><root><mxCell id="0"/><mxCell id="7" value="压缩页 &amp; 第二页"/></root></mxGraphModel>"#;
        let encoded = compressed_page(inner);
        let xml = format!(r#"<mxfile><diagram id="p2" name="第二页">{encoded}</diagram></mxfile>"#);
        let task = task_for(xml.as_bytes(), Some("dio"));
        let run = run_fake_full(xml.as_bytes(), &task, 3);
        assert_eq!(run.head.expect("head").parser.id, "clairmap.drawio");
        assert_eq!(run.done.status, DoneStatus::Ok);
        assert!(run.done.quality.is_empty(), "{:?}", run.done.quality);
        let texts: Vec<&str> = run.blocks.iter().map(|b| b.text.as_str()).collect();
        assert!(texts.contains(&"第二页"), "{texts:?}");
        assert!(texts.contains(&"压缩页 & 第二页"), "{texts:?}");
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_drawio_two_pages_number_from_one_and_headings_keep_order() {
        let xml = r#"<mxfile>
  <diagram name="A"><mxGraphModel><root><mxCell value="一"/></root></mxGraphModel></diagram>
  <diagram id="only-id"><mxGraphModel><root><mxCell value="二"/></root></mxGraphModel></diagram>
</mxfile>"#;
        let task = task_for(xml.as_bytes(), Some("drawio"));
        let (_, done, blocks) = run_fake(xml.as_bytes(), &task, 0);
        assert_eq!(done.status, DoneStatus::Ok);
        let headings: Vec<(&str, Option<u32>)> = blocks
            .iter()
            .filter(|b| matches!(b.kind, BlockKind::Heading { .. }))
            .map(|b| (b.text.as_str(), b.locator.page))
            .collect();
        assert_eq!(headings, [("A", Some(1)), ("only-id", Some(2))]);
        let pages: Vec<Option<u32>> = blocks
            .iter()
            .filter(|b| matches!(b.kind, BlockKind::Paragraph))
            .map(|b| b.locator.page)
            .collect();
        assert_eq!(pages, [Some(1), Some(2)]);
    }

    // REQ: PRS-005
    #[test]
    fn prs_005_drawio_internal_links_are_not_external_refs_and_remote_ones_are_not_followed() {
        let xml = r#"<mxfile><diagram name="x"><mxGraphModel><root>
            <mxCell id="a" value="本地" link="data:page/id,b"/>
            <mxCell id="b" value="外链" link="ftp://example.com/file"/>
        </root></mxGraphModel></diagram></mxfile>"#;
        let task = task_for(xml.as_bytes(), Some("drawio"));
        let run = run_fake_full(xml.as_bytes(), &task, 0);
        assert_eq!(
            run.refs
                .iter()
                .map(|r| r.target.as_str())
                .collect::<Vec<_>>(),
            ["ftp://example.com/file"]
        );
        assert_eq!(run.done.stats.external_refs, 1);
        assert_eq!(run.done.status, DoneStatus::Ok);
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_drawio_malformed_xml_does_not_panic_and_marks_partial_failure() {
        for bad in [
            "<mxfile><diagram name=\"x\">",
            "<mxfile><diagram name=\"y\"><mxGraphModel><root><mxCell value=\"a\"></root></mxGraphModel></diagram></mxfile>",
            "not xml at all",
            "",
        ] {
            let task = task_for(bad.as_bytes(), Some("drawio"));
            let (_, done, _) = run_fake(bad.as_bytes(), &task, 0);
            assert_eq!(done.status, DoneStatus::Ok, "{bad:?}");
            assert!(
                done.quality.contains(&QualityFlag::PartialFailure),
                "{bad:?}: {:?}",
                done.quality
            );
        }
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_drawio_decompression_bomb_stops_at_the_cap_with_partial_failure() {
        // 64 MiB 出头的一整段 'A'：deflate 后约 64 KiB，压缩比超过 1000 倍，超过 64 MiB 即停
        let bomb = "A".repeat(PAGE_MAX_BYTES + 256 * 1024);
        let encoded = deflate_base64(bomb.as_bytes());
        let xml = format!(
            r#"<mxfile><diagram name="bomb">{encoded}</diagram><diagram name="good"><mxGraphModel><root><mxCell value="正常页"/></root></mxGraphModel></diagram></mxfile>"#
        );
        let task = task_for(xml.as_bytes(), Some("drawio"));
        let (_, done, blocks) = run_fake(xml.as_bytes(), &task, 0);
        assert_eq!(done.status, DoneStatus::Ok);
        assert!(done.quality.contains(&QualityFlag::PartialFailure));
        assert!(done.quality.contains(&QualityFlag::Truncated));
        // 炸弹页没有块，后面的正常页照常处理
        let texts: Vec<&str> = blocks.iter().map(|b| b.text.as_str()).collect();
        assert!(texts.contains(&"正常页"), "{texts:?}");
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_drawio_html_to_text_strips_tags_and_decodes_entities() {
        assert_eq!(html_to_text("<b>粗</b> &amp; 细"), "粗 & 细");
        assert_eq!(html_to_text("a<br>b<br/>c"), "a\nb\nc");
        assert_eq!(
            html_to_text("&lt;tag&gt; &#20013; &#x4e2d; &nbsp;x"),
            "<tag> 中 中 \u{00A0}x"
        );
        assert_eq!(html_to_text("&unknown;"), "&unknown;");
        assert_eq!(html_to_text("无标签"), "无标签");
        assert_eq!(html_to_text(""), "");
        assert_eq!(html_to_text("a < b"), "a < b");
    }
}
