//! `clairmap.keys`：PEM、DER、PKCS#8、PKCS#12、JKS / JCEKS、OpenSSH 私钥、PuTTY ppk、known_hosts、authorized_keys
//! （ADR-0036 D66 第 4 点）。
//!
//! 原则（D66 第 4 点）：**只识别、提取元数据，原文保留**。找私钥、判断口令强度是切片 8 的规则，这里只把
//! “这是什么、有多大、有没有加密”写清楚：
//!
//! - 文本形态（PEM、OpenSSH、ppk、known_hosts、authorized_keys）先按行扫描，PEM 的每一个对象各发一段原文
//!   （`paragraph` 块，与 `clairmap.text` 的行组分块相同，切片 8 才在原文里找私钥），随后是它的 `metadata` 子块；
//! - 二进制形态（DER、PKCS#12、JKS / JCEKS）按魔数与 ASN.1 结构区分；不带口令能读到的部分（别名、条目类型、明文证书）
//!   照常提取，加密的部分只标记，**不尝试破解**；
//! - 指纹只算 SHA-256（`sha2`）：证书用十六进制，SSH 公钥用 `SHA256:<base64 无填充>`（与 `ssh-keygen -l` 一致）。
//!   不算 MD5、SHA-1 指纹。
//!
//! # 质量标记
//!
//! - `encrypted`：私钥已加密（PEM 的 `Proc-Type: 4,ENCRYPTED`、`ENCRYPTED PRIVATE KEY`、OpenSSH 的 `ciphername`、
//!   ppk 的 `Encryption`、PKCS#12 的加密内容、JKS 的私钥条目）；
//! - `partial_failure`：有对象/条目解析失败，但其余照常产出；
//! - `unparsed_format`：整份输入认不出（文本会按行组保留原文，二进制只写一条 `format = unknown`）。
//!
//! # 内存
//!
//! 整份输入读进内存，最多 [`MAX_INPUT_BYTES`]（64 MiB）；超出部分由调用方计为略去并标 `truncated`。
//! 本文件同时放着本轨道四个解析器共用的管线（读取、解码、行号索引、块发射），`connection`、`reg`、`identify` 复用。

use clairmap_contracts::common::Span;
use clairmap_contracts::ir::{BlockKind, Locator, QualityFlag, TextEncoding};
use clairmap_contracts::worker::{DoneStats, Task};

use super::blocks::{BlockEmitter, BlockNo, BlockSpec};
use super::encoding;
use super::plain::TextOutcome;
use super::source::{Source, SourceError};
use crate::frame::{ConnError, IrSink};

mod der;
mod jks;
mod ssh;

pub(super) use der::looks_like_pkcs8;

/// 一次读入内存的输入上限：超出部分不读，由调用方计为略去并标 `truncated`。
pub(crate) const MAX_INPUT_BYTES: usize = 64 << 20;

/// 文本块的分块目标（字节）：按行边界切，与 `clairmap.text` 的段落块同一量级。
const TEXT_CHUNK: usize = 8 * 1024;

/// 一个文件里处理的 PEM 对象数上限（防构造出几百万个小对象）。
const MAX_PEM_OBJECTS: u32 = 65_536;

/// 找一个 PEM 对象的结束行时最多看这么多行。
const MAX_PEM_LINES: usize = 1_000_000;

/// 行索引最多记录这么多行的起点：再多的行不再索引（解析器标 `truncated` 并记略去量），
/// 防止“几十 MB 的 \n”把行号表撑成几百 MB。
pub(crate) const MAX_INDEXED_LINES: usize = 4_000_000;

/// 单个 PEM 对象（base64 正文）的收集上限：超过后不再收，标 `truncated`。
const MAX_PEM_BODY_BYTES: usize = 16 << 20;

// ---------------------------------------------------------------------------
// 共用管线（本轨道四个解析器：keys、connection、reg、identify）
// ---------------------------------------------------------------------------

/// 解析器的产出计数与质量标记。子模块共用。
#[derive(Default)]
pub(crate) struct Acc {
    /// 已发出的块数。
    pub(crate) blocks: u32,
    /// 要加进 `done.quality` 的标记（去重、按加入顺序）。
    pub(crate) quality: Vec<QualityFlag>,
}

impl Acc {
    pub(crate) fn flag(&mut self, flag: QualityFlag) {
        if !self.quality.contains(&flag) {
            self.quality.push(flag);
        }
    }

    /// 收尾：`done.stats.blocks` 是本层发出的块数（发射器汇总的 `done.stats.blocks` 以到达计数为准，
    /// 调用方 `done_of` 只并入 `omitted_bytes` / `truncated_texts`，这里给的块数不重复计）。
    pub(crate) fn outcome(self) -> TextOutcome {
        TextOutcome {
            stats: DoneStats {
                blocks: self.blocks,
                ..DoneStats::default()
            },
            quality: self.quality,
        }
    }
}

/// 读完全部输入（至多 [`MAX_INPUT_BYTES`]）。配额用尽不是错误：没读的字节由调用方计为略去。
pub(crate) fn read_all<S: Source>(source: &mut S) -> Result<Vec<u8>, ConnError> {
    let mut raw = Vec::new();
    loop {
        if raw.len() >= MAX_INPUT_BYTES {
            break;
        }
        match source.next_chunk() {
            Ok([]) => break,
            Ok(chunk) => raw.extend_from_slice(chunk),
            Err(SourceError::Quota { .. }) => break,
            Err(SourceError::Io) => return Err(ConnError::Broken),
        }
    }
    Ok(raw)
}

/// 按识别出的编码解成 UTF-8（BOM 去掉，非法序列换成 U+FFFD）。
pub(crate) struct DecodedText {
    pub(crate) text: String,
    /// 换过不合法的字节序列（调用方标 `partial_failure`）。
    pub(crate) invalid: bool,
}

pub(crate) fn decode_text(raw: &[u8], encoding: TextEncoding) -> DecodedText {
    let decoded = encoding::decode_all(raw, encoding);
    DecodedText {
        text: decoded.text,
        invalid: decoded.invalid,
    }
}

/// 行号索引：只以 `\n` 分行，`\r` 留在行尾；行号从 1 起（`Locator` 的约定）。
pub(crate) struct Lines<'a> {
    text: &'a str,
    /// 每行的起点（字节偏移）。
    starts: Vec<usize>,
    /// 行数超过 [`MAX_INDEXED_LINES`] 时，从这里开始没有索引（字节偏移）。
    truncated_at: Option<usize>,
}

impl<'a> Lines<'a> {
    pub(crate) fn new(text: &'a str) -> Self {
        let mut starts = vec![0usize];
        let mut truncated_at = None;
        for (i, byte) in text.bytes().enumerate() {
            if byte == b'\n' {
                if starts.len() >= MAX_INDEXED_LINES {
                    truncated_at = Some(i + 1);
                    break;
                }
                starts.push(i + 1);
            }
        }
        Self {
            text,
            starts,
            truncated_at,
        }
    }

    /// 行数超过索引上限时，没有索引的部分从哪里开始。
    pub(crate) fn truncated_at(&self) -> Option<usize> {
        self.truncated_at
    }

    /// 行数：末尾的换行不额外算一行。
    pub(crate) fn count(&self) -> usize {
        if self.text.is_empty() {
            0
        } else if self.text.ends_with('\n') {
            self.starts.len().saturating_sub(1)
        } else {
            self.starts.len()
        }
    }

    /// 第 `index` 行（从 0 起）的范围（不含行尾的 `\r\n`）。
    pub(crate) fn range(&self, index: usize) -> (usize, usize) {
        let len = self.text.len();
        let start = self.starts.get(index).copied().unwrap_or(len).min(len);
        let next = self.starts.get(index + 1).copied().unwrap_or(len);
        let mut end = next.min(len);
        if end > start && self.text.as_bytes()[end - 1] == b'\n' {
            end -= 1;
        }
        if end > start && self.text.as_bytes()[end - 1] == b'\r' {
            end -= 1;
        }
        (start, end.max(start))
    }

    /// 第 `index` 行的文本（不含行尾换行）。
    pub(crate) fn line(&self, index: usize) -> &'a str {
        let (start, end) = self.range(index);
        &self.text[start..end]
    }

    /// 字节偏移所在的行号（从 1 起）；`offset` 等于行起点时就是那一行。
    pub(crate) fn line_no(&self, offset: usize) -> u32 {
        let offset = offset.min(self.text.len());
        let index = match self.starts.binary_search(&offset) {
            Ok(index) => index,
            Err(index) => index.saturating_sub(1),
        };
        let index = index.min(self.starts.len().saturating_sub(1));
        u32::try_from(index).unwrap_or(u32::MAX).saturating_add(1)
    }

    /// 字节区间 `[start, end)` 的定位（行号闭区间与 `source_span`）。
    pub(crate) fn locator(&self, start: usize, end: usize) -> Locator {
        let start = start.min(self.text.len());
        let end = end.min(self.text.len()).max(start);
        let span = if start < end {
            Some(Span {
                start: u32::try_from(start).unwrap_or(u32::MAX),
                end: u32::try_from(end).unwrap_or(u32::MAX),
            })
        } else {
            None
        };
        Locator {
            line_start: Some(self.line_no(start)),
            line_end: Some(self.line_no(end.saturating_sub(1).max(start))),
            source_span: span,
            ..Locator::default()
        }
    }
}

/// 发一块；`parent` 只能指向更早的块。块数计入 `acc.blocks`。
pub(crate) fn emit_block<Sink: IrSink>(
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    kind: BlockKind,
    text: impl Into<String>,
    locator: Locator,
    parent: Option<BlockNo>,
    acc: &mut Acc,
) -> Result<Option<BlockNo>, ConnError> {
    let mut spec = BlockSpec::new(kind, text, locator);
    if let Some(parent) = parent {
        spec = spec.with_parent(parent);
    }
    let no = emitter.emit(sink, spec)?;
    if no.is_some() {
        acc.blocks = acc.blocks.saturating_add(1);
    }
    Ok(no)
}

/// 一个带键路径的 `key_value` 块。
pub(crate) fn emit_key_value<Sink: IrSink>(
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    key: impl Into<String>,
    value: impl Into<String>,
    locator: Locator,
    parent: Option<BlockNo>,
    acc: &mut Acc,
) -> Result<Option<BlockNo>, ConnError> {
    emit_block(
        emitter,
        sink,
        BlockKind::KeyValue { key: key.into() },
        value,
        locator.clone(),
        parent,
        acc,
    )
}

/// 一个 `metadata` 块（文档属性、识别结果；`name` 是属性名）。
pub(crate) fn emit_metadata<Sink: IrSink>(
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    name: impl Into<String>,
    value: impl Into<String>,
    locator: Locator,
    parent: Option<BlockNo>,
    acc: &mut Acc,
) -> Result<Option<BlockNo>, ConnError> {
    emit_block(
        emitter,
        sink,
        BlockKind::Metadata { name: name.into() },
        value,
        locator.clone(),
        parent,
        acc,
    )
}

/// 行数超过 [`MAX_INDEXED_LINES`]：标 `truncated`（原文已经发过，不再计略去字节）。
pub(crate) fn flag_line_cap(lines: &Lines<'_>, acc: &mut Acc) {
    if lines.truncated_at().is_some() {
        acc.flag(QualityFlag::Truncated);
    }
}

/// 行数超过 [`MAX_INDEXED_LINES`] 且超出部分不会被发出：标 `truncated` 并把没处理的字节计为略去。
pub(crate) fn skip_after_line_cap<Sink: IrSink>(
    lines: &Lines<'_>,
    text: &str,
    emitter: &mut BlockEmitter<'_, Sink>,
    acc: &mut Acc,
) {
    if let Some(rest) = lines.truncated_at() {
        acc.flag(QualityFlag::Truncated);
        emitter.skip(text.len().saturating_sub(rest));
    }
}

/// 把 `[from, to)` 的原文按行边界切成至多 [`TEXT_CHUNK`] 字节的块发出（空白块不发）。返回（块数，首块号）。
pub(crate) fn emit_region<Sink: IrSink>(
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    text: &str,
    lines: &Lines<'_>,
    from: usize,
    to: usize,
    kind: BlockKind,
) -> Result<(u32, Option<BlockNo>), ConnError> {
    let to = to.min(text.len());
    let mut start = from.min(to);
    let mut emitted = 0u32;
    let mut first = None;
    while start < to {
        let mut end = start.saturating_add(TEXT_CHUNK).min(to);
        // 先退到字符边界再切片：块长落在多字节字符中间时直接切会 panic。
        while end > start && !text.is_char_boundary(end) {
            end -= 1;
        }
        // 尽量在行尾切；上面的回退之后 `end` 一定在字符边界上。
        if end < to
            && let Some(pos) = text[start..end].rfind('\n')
            && pos > 0
        {
            end = start + pos + 1;
        }
        if end <= start {
            end = (start + 1).min(to);
            while end < to && !text.is_char_boundary(end) {
                end += 1;
            }
        }
        let chunk = &text[start..end];
        if !chunk.trim().is_empty() {
            let spec = BlockSpec::new(kind.clone(), chunk.to_string(), lines.locator(start, end));
            if let Some(no) = emitter.emit(sink, spec)? {
                emitted = emitted.saturating_add(1);
                if first.is_none() {
                    first = Some(no);
                }
            }
        }
        start = end;
    }
    Ok((emitted, first))
}

/// 十六进制（小写、无分隔）。
pub(crate) fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// SHA-256 的十六进制（小写）。
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex(&Sha256::digest(bytes))
}

/// SHA-256 的 `SHA256:<base64 无填充>` 形式（ssh-keygen 的指纹写法）。
pub(crate) fn sha256_ssh(bytes: &[u8]) -> String {
    use base64::Engine as _;
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(bytes);
    format!(
        "SHA256:{}",
        base64::engine::general_purpose::STANDARD_NO_PAD.encode(digest)
    )
}

/// 解 PEM / OpenSSH / 装甲的 base64（忽略空白；补不补 `=` 都接受）。
pub(crate) fn base64_decode(text: &str) -> Option<Vec<u8>> {
    use base64::Engine as _;
    let cleaned: String = text
        .chars()
        .filter(|ch| !ch.is_ascii_whitespace())
        .collect();
    if cleaned.is_empty() {
        return None;
    }
    base64::engine::general_purpose::STANDARD
        .decode(cleaned.as_bytes())
        .ok()
        .or_else(|| {
            base64::engine::general_purpose::STANDARD_NO_PAD
                .decode(cleaned.as_bytes())
                .ok()
        })
}

/// 文本内容像不像本解析器管的东西（`dispatch` 的内容特征用）：PEM、PuTTY ppk、SSH 公钥 / known_hosts。
pub(crate) fn looks_like_text(text: &str) -> bool {
    let head = text.trim_start();
    if head.starts_with("PuTTY-User-Key-File") {
        return true;
    }
    // PEM 块前面可以有序言或注释（`.pem` 文件常见），看前 64 行里有没有 BEGIN 行
    if text
        .lines()
        .take(64)
        .any(|line| line.trim_start().starts_with("-----BEGIN ") && line.contains("-----"))
    {
        return true;
    }
    ssh::looks_like_public_lines(text)
}

// ---------------------------------------------------------------------------
// 入口
// ---------------------------------------------------------------------------

/// 入口：从 `source` 读输入（文本类编码由 `encoding` 给出，二进制类为 `None`），产出块。见模块文档。
pub(crate) fn parse<S: Source, Sink: IrSink>(
    source: &mut S,
    encoding: Option<TextEncoding>,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    _task: &Task,
) -> Result<TextOutcome, ConnError> {
    let raw = read_all(source)?;
    let mut acc = Acc::default();
    match encoding {
        Some(encoding) => {
            let decoded = decode_text(&raw, encoding);
            if decoded.invalid {
                acc.flag(QualityFlag::PartialFailure);
            }
            parse_text(&decoded.text, emitter, sink, &mut acc)?;
        }
        None => parse_binary(&raw, emitter, sink, &mut acc)?,
    }
    Ok(acc.outcome())
}

/// 文本输入：PEM → ppk → SSH 公钥 / known_hosts → 都不像时按行组保留原文并标 `unparsed_format`。
fn parse_text<Sink: IrSink>(
    text: &str,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<(), ConnError> {
    if text.contains("-----BEGIN ") && parse_pem(text, emitter, sink, acc)? {
        return Ok(());
    }
    if text.trim_start().starts_with("PuTTY-User-Key-File") {
        // ppk 也是文本密钥：原文照常保留（切片 8 的规则在原文里找私钥）
        let lines = Lines::new(text);
        let (count, _) = emit_region(
            emitter,
            sink,
            text,
            &lines,
            0,
            text.len(),
            BlockKind::Paragraph,
        )?;
        acc.blocks = acc.blocks.saturating_add(count);
        return ssh::parse_ppk(text, emitter, sink, acc);
    }
    if ssh::looks_like_public_lines(text) {
        // SSH 公钥 / known_hosts / authorized_keys：原文保留，再逐行给 key_value
        let lines = Lines::new(text);
        let (count, _) = emit_region(
            emitter,
            sink,
            text,
            &lines,
            0,
            text.len(),
            BlockKind::Paragraph,
        )?;
        acc.blocks = acc.blocks.saturating_add(count);
        let _recognized = ssh::parse_public_lines(text, emitter, sink, acc)?;
        return Ok(());
    }
    let lines = Lines::new(text);
    let (count, _) = emit_region(
        emitter,
        sink,
        text,
        &lines,
        0,
        text.len(),
        BlockKind::Paragraph,
    )?;
    acc.blocks = acc.blocks.saturating_add(count);
    acc.flag(QualityFlag::UnparsedFormat);
    Ok(())
}

/// 二进制输入：PEM / ppk 的文本内容（防御性）、JKS / JCEKS、DER（证书、私钥、PKCS#12 等）、其余认不出。
fn parse_binary<Sink: IrSink>(
    raw: &[u8],
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<(), ConnError> {
    if raw.starts_with(b"-----BEGIN ") || raw.starts_with(b"PuTTY-User-Key-File") {
        let decoded = decode_text(raw, TextEncoding::Utf8);
        if decoded.invalid {
            acc.flag(QualityFlag::PartialFailure);
        }
        return parse_text(&decoded.text, emitter, sink, acc);
    }
    if jks::is_jks(raw) {
        return jks::parse(raw, emitter, sink, acc);
    }
    if der::is_der(raw) {
        return der::parse(raw, emitter, sink, acc);
    }
    emit_metadata(
        emitter,
        sink,
        "format",
        "unknown",
        Locator::default(),
        None,
        acc,
    )?;
    acc.flag(QualityFlag::UnparsedFormat);
    Ok(())
}

// ---------------------------------------------------------------------------
// PEM 文本
// ---------------------------------------------------------------------------

/// 一个 PEM 对象：标签、RFC 1421 头部（`Proc-Type`、`DEK-Info`）与 base64 正文（已去掉空白）。
struct PemObject<'a> {
    label: &'a str,
    headers: &'a [(String, String)],
    body: &'a str,
}

/// `-----BEGIN <标签>-----` 行 → 标签。
fn pem_begin_label(line: &str) -> Option<&str> {
    let line = line.trim_end();
    let rest = line.strip_prefix("-----BEGIN ")?;
    let label = rest.strip_suffix("-----")?;
    let label = label.trim();
    (!label.is_empty() && !label.contains("-----")).then_some(label)
}

/// `-----END <标签>-----` 行 → 标签。
fn pem_end_label(line: &str) -> Option<&str> {
    let line = line.trim_end();
    let rest = line.strip_prefix("-----END ")?;
    let label = rest.strip_suffix("-----")?;
    let label = label.trim();
    (!label.is_empty() && !label.contains("-----")).then_some(label)
}

/// PEM 前紧挨着的说明明确写了示例或样例时，给这个对象带上示例元数据。
fn pem_example_marker(text: &str) -> bool {
    text.lines().rev().take(3).any(|line| {
        let line = line.trim().to_ascii_lowercase();
        if line.contains("@")
            || line.contains("://")
            || line.contains('/')
            || line.contains('\\')
            || line.contains("generated from")
            || line.contains("command")
        {
            return false;
        }
        [
            "example key",
            "sample private key",
            "dummy key",
            "示例私钥",
            "样例密钥",
            "演示用私钥",
        ]
        .iter()
        .any(|marker| line.contains(marker))
    })
}

/// RFC 1421 头部行（`名字: 值`）。
fn split_pem_header(line: &str) -> Option<(&str, &str)> {
    let (name, value) = line.split_once(':')?;
    let name = name.trim();
    if name.is_empty()
        || !name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
    {
        return None;
    }
    Some((name, value.trim()))
}

/// 扫描全部 PEM 对象。找到至少一个 `BEGIN` 返回 `true`（没找到时调用方再试别的形态）。
fn parse_pem<Sink: IrSink>(
    text: &str,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<bool, ConnError> {
    let lines = Lines::new(text);
    let count = lines.count();
    let mut found = false;
    let mut plain_from = 0usize;
    let mut objects = 0u32;
    let mut i = 0usize;
    while i < count && objects < MAX_PEM_OBJECTS {
        let (line_start, line_end) = lines.range(i);
        let Some(label) = pem_begin_label(&text[line_start..line_end]) else {
            i += 1;
            continue;
        };
        found = true;
        let stop = i.saturating_add(1).saturating_add(MAX_PEM_LINES).min(count);
        let mut end_index = None;
        for j in i.saturating_add(1)..stop {
            let (start, end) = lines.range(j);
            if let Some(end_label) = pem_end_label(&text[start..end])
                && end_label == label
            {
                end_index = Some(j);
                break;
            }
        }
        let Some(end_index) = end_index else {
            // 没有结束行：剩余原文照常保留，标 partial_failure
            acc.flag(QualityFlag::PartialFailure);
            break;
        };
        let example = line_start > plain_from && pem_example_marker(&text[plain_from..line_start]);
        if line_start > plain_from {
            let (chunks, _) = emit_region(
                emitter,
                sink,
                text,
                &lines,
                plain_from,
                line_start,
                BlockKind::Paragraph,
            )?;
            acc.blocks = acc.blocks.saturating_add(chunks);
        }
        let (_, end_offset) = lines.range(end_index);
        let raw_end = end_offset.min(text.len());
        let (chunks, first) = emit_region(
            emitter,
            sink,
            text,
            &lines,
            line_start,
            raw_end,
            BlockKind::Paragraph,
        )?;
        acc.blocks = acc.blocks.saturating_add(chunks);
        // 头部：BEGIN 之后连续的 `名字: 值` 行（中间的空行跳过），到第一行 base64 为止
        let mut h = i.saturating_add(1);
        let mut headers: Vec<(String, String)> = Vec::new();
        while h < end_index {
            let line = lines.line(h).trim();
            if line.is_empty() {
                h += 1;
                continue;
            }
            let Some((name, value)) = split_pem_header(line) else {
                break;
            };
            headers.push((name.to_string(), value.to_string()));
            h += 1;
        }
        let mut body = String::new();
        for k in h..end_index {
            if body.len() >= MAX_PEM_BODY_BYTES {
                acc.flag(QualityFlag::Truncated);
                break;
            }
            body.push_str(lines.line(k).trim());
        }
        let object = PemObject {
            label,
            headers: &headers,
            body: &body,
        };
        object_metadata(
            &object,
            lines.locator(line_start, raw_end),
            first,
            emitter,
            sink,
            acc,
        )?;
        if example {
            emit_metadata(
                emitter,
                sink,
                "private_key.example",
                "true",
                lines.locator(line_start, raw_end),
                first,
                acc,
            )?;
        }
        objects = objects.saturating_add(1);
        plain_from = raw_end;
        i = end_index.saturating_add(1);
    }
    if plain_from < text.len() {
        let (chunks, _) = emit_region(
            emitter,
            sink,
            text,
            &lines,
            plain_from,
            text.len(),
            BlockKind::Paragraph,
        )?;
        acc.blocks = acc.blocks.saturating_add(chunks);
    }
    if objects >= MAX_PEM_OBJECTS {
        // 对象数到上限：其余的原文照常保留，但没逐个提取元数据
        acc.flag(QualityFlag::Truncated);
    }
    // 原文已经全部发出，行号表的上限只影响定位精度
    flag_line_cap(&lines, acc);
    Ok(found)
}

/// 一个 PEM 对象的元数据：按标签分派。
fn object_metadata<Sink: IrSink>(
    object: &PemObject<'_>,
    locator: Locator,
    parent: Option<BlockNo>,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<(), ConnError> {
    // 经典 PEM 的加密头：正文是密文，只能标记
    if let Some(encryption) = pem_encryption(object.headers) {
        emit_metadata(
            emitter,
            sink,
            "private_key.type",
            pem_key_type(object.label).unwrap_or("unknown"),
            locator.clone(),
            parent,
            acc,
        )?;
        emit_metadata(
            emitter,
            sink,
            "private_key.encrypted",
            "true",
            locator.clone(),
            parent,
            acc,
        )?;
        if !encryption.is_empty() {
            emit_metadata(
                emitter,
                sink,
                "private_key.encryption",
                encryption,
                locator.clone(),
                parent,
                acc,
            )?;
        }
        acc.flag(QualityFlag::Encrypted);
        return Ok(());
    }
    let Some(der) = base64_decode(object.body) else {
        if !object.body.is_empty() {
            emit_metadata(
                emitter,
                sink,
                "object.type",
                object.label,
                locator.clone(),
                parent,
                acc,
            )?;
            emit_metadata(
                emitter,
                sink,
                "object.error",
                "base64",
                locator.clone(),
                parent,
                acc,
            )?;
            acc.flag(QualityFlag::PartialFailure);
        }
        return Ok(());
    };
    match object.label.to_ascii_uppercase().as_str() {
        "CERTIFICATE" | "X509 CERTIFICATE" | "TRUSTED CERTIFICATE" => {
            emit_certificate(&der, locator.clone(), parent, emitter, sink, acc)?;
        }
        "CERTIFICATE REQUEST" | "NEW CERTIFICATE REQUEST" => {
            emit_certificate_request(&der, locator.clone(), parent, emitter, sink, acc)?;
        }
        "X509 CRL" => emit_crl(&der, locator.clone(), parent, emitter, sink, acc)?,
        "PRIVATE KEY" => emit_pkcs8(&der, locator.clone(), parent, emitter, sink, acc)?,
        "ENCRYPTED PRIVATE KEY" => {
            let algorithm =
                der::encrypted_pkcs8_algorithm(&der).unwrap_or_else(|| "unknown".to_string());
            emit_metadata(
                emitter,
                sink,
                "private_key.type",
                "pkcs8",
                locator.clone(),
                parent,
                acc,
            )?;
            emit_metadata(
                emitter,
                sink,
                "private_key.encrypted",
                "true",
                locator.clone(),
                parent,
                acc,
            )?;
            emit_metadata(
                emitter,
                sink,
                "private_key.encryption",
                algorithm,
                locator.clone(),
                parent,
                acc,
            )?;
            acc.flag(QualityFlag::Encrypted);
        }
        "RSA PRIVATE KEY" => {
            emit_der_private_key(&der, "rsa", locator.clone(), parent, emitter, sink, acc)?
        }
        "DSA PRIVATE KEY" => {
            emit_der_private_key(&der, "dsa", locator.clone(), parent, emitter, sink, acc)?
        }
        "EC PRIVATE KEY" => {
            emit_der_private_key(&der, "ec", locator.clone(), parent, emitter, sink, acc)?
        }
        "OPENSSH PRIVATE KEY" => {
            ssh::parse_openssh_key(&der, locator.clone(), parent, emitter, sink, acc)?;
        }
        "PUBLIC KEY" | "RSA PUBLIC KEY" => {
            emit_public_key(&der, locator.clone(), parent, emitter, sink, acc)?
        }
        "PKCS7" | "CMS" => {
            emit_metadata(
                emitter,
                sink,
                "object.type",
                object.label.to_ascii_lowercase(),
                locator.clone(),
                parent,
                acc,
            )?;
        }
        _ => {
            emit_metadata(
                emitter,
                sink,
                "object.type",
                object.label,
                locator.clone(),
                parent,
                acc,
            )?;
        }
    }
    Ok(())
}

/// 经典 PEM 的加密头：`Proc-Type: 4,ENCRYPTED`，返回 `DEK-Info` 的算法名（没有时为空串）。
fn pem_encryption(headers: &[(String, String)]) -> Option<String> {
    let proc = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("Proc-Type"))?;
    if !proc.1.to_ascii_uppercase().contains("ENCRYPTED") {
        return None;
    }
    let dek = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("DEK-Info"))
        .map(|(_, value)| value.clone())
        .unwrap_or_default();
    Some(
        dek.split(',')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_uppercase(),
    )
}

/// 私钥标签 → 类型名（加密时用得上，不需要解析正文）。
fn pem_key_type(label: &str) -> Option<&'static str> {
    Some(match label.to_ascii_uppercase().as_str() {
        "RSA PRIVATE KEY" => "rsa",
        "DSA PRIVATE KEY" => "dsa",
        "EC PRIVATE KEY" => "ec",
        "ENCRYPTED PRIVATE KEY" => "pkcs8",
        "PRIVATE KEY" => "pkcs8",
        "OPENSSH PRIVATE KEY" => "openssh",
        _ => return None,
    })
}

/// 一个私钥描述（PKCS#8 / PKCS#1 / SEC1 / DSA 共用）的 `metadata` 块。
pub(crate) fn emit_key_desc<Sink: IrSink>(
    desc: &der::KeyDesc,
    locator: Locator,
    parent: Option<BlockNo>,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<(), ConnError> {
    emit_metadata(
        emitter,
        sink,
        "private_key.type",
        desc.kind,
        locator.clone(),
        parent,
        acc,
    )?;
    emit_metadata(
        emitter,
        sink,
        "private_key.encrypted",
        "false",
        locator.clone(),
        parent,
        acc,
    )?;
    if let Some(bits) = desc.bits {
        emit_metadata(
            emitter,
            sink,
            "private_key.bits",
            bits.to_string(),
            locator.clone(),
            parent,
            acc,
        )?;
    }
    if let Some(detail) = &desc.detail {
        emit_metadata(
            emitter,
            sink,
            "private_key.curve",
            detail,
            locator.clone(),
            parent,
            acc,
        )?;
    }
    Ok(())
}

/// PKCS#8 `PrivateKeyInfo` 的元数据。
fn emit_pkcs8<Sink: IrSink>(
    der: &[u8],
    locator: Locator,
    parent: Option<BlockNo>,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<(), ConnError> {
    match der::pkcs8(der) {
        Some(desc) => emit_key_desc(&desc, locator.clone(), parent, emitter, sink, acc),
        None => {
            emit_metadata(
                emitter,
                sink,
                "private_key.type",
                "pkcs8",
                locator.clone(),
                parent,
                acc,
            )?;
            emit_metadata(
                emitter,
                sink,
                "private_key.parse_error",
                "结构无法解析",
                locator.clone(),
                parent,
                acc,
            )?;
            acc.flag(QualityFlag::PartialFailure);
            Ok(())
        }
    }
}

/// PKCS#1 / SEC1 / DSA 私钥的元数据（`hint` 是标签指示的类型，解析不了时用它兜底）。
fn emit_der_private_key<Sink: IrSink>(
    der: &[u8],
    hint: &'static str,
    locator: Locator,
    parent: Option<BlockNo>,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<(), ConnError> {
    let desc = match hint {
        "rsa" => der::pkcs1_rsa(der),
        "ec" => der::sec1_ec(der),
        "dsa" => der::dsa_private(der),
        _ => None,
    };
    match desc {
        Some(desc) => {
            emit_key_desc(&desc, locator.clone(), parent, emitter, sink, acc)?;
            if hint == "ec"
                && let Some(fingerprint) = der::sec1_public_fingerprint(der)
            {
                emit_metadata(
                    emitter,
                    sink,
                    "private_key.public_key_fingerprint",
                    fingerprint,
                    locator,
                    parent,
                    acc,
                )?;
            }
            Ok(())
        }
        None => {
            emit_metadata(
                emitter,
                sink,
                "private_key.type",
                hint,
                locator.clone(),
                parent,
                acc,
            )?;
            emit_metadata(
                emitter,
                sink,
                "private_key.parse_error",
                "结构无法解析",
                locator.clone(),
                parent,
                acc,
            )?;
            acc.flag(QualityFlag::PartialFailure);
            Ok(())
        }
    }
}

/// X.509 证书（DER）的元数据：主题、颁发者、序列号、有效期、SAN、公钥算法与长度、SHA-256 指纹。
pub(crate) fn emit_certificate<Sink: IrSink>(
    der: &[u8],
    locator: Locator,
    parent: Option<BlockNo>,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<(), ConnError> {
    use x509_parser::prelude::{FromDer, X509Certificate};
    match X509Certificate::from_der(der) {
        Ok(([], cert)) => {
            let tbs = &cert.tbs_certificate;
            let mut emit = |name: &str, value: String| {
                emit_metadata(emitter, sink, name, value, locator.clone(), parent, acc).map(|_| ())
            };
            emit("certificate.subject", tbs.subject().to_string())?;
            emit("certificate.issuer", tbs.issuer().to_string())?;
            emit("certificate.serial", tbs.raw_serial_as_string())?;
            emit(
                "certificate.validity",
                format!(
                    "{} .. {}",
                    tbs.validity().not_before,
                    tbs.validity().not_after
                ),
            )?;
            if let Some(names) = san_names(tbs) {
                emit("certificate.subject_alt_name", names)?;
            }
            let algorithm = der::oid_name(&tbs.public_key().algorithm.algorithm.to_id_string());
            emit("certificate.public_key_algorithm", algorithm)?;
            let bits = public_key_bits(tbs.public_key());
            if bits > 0 {
                emit("certificate.public_key_bits", bits.to_string())?;
            }
            emit(
                "certificate.signature_algorithm",
                der::oid_name(&cert.signature_algorithm.algorithm.to_id_string()),
            )?;
            emit("certificate.is_ca", tbs.is_ca().to_string())?;
            emit("certificate.sha256_fingerprint", sha256_hex(der))?;
            Ok(())
        }
        _ => {
            emit_metadata(
                emitter,
                sink,
                "certificate.parse_error",
                "证书结构无法解析",
                locator.clone(),
                parent,
                acc,
            )?;
            acc.flag(QualityFlag::PartialFailure);
            Ok(())
        }
    }
}

/// 证书请求（CSR）。x509-parser 0.18 没有专门的结构体解析器之外的公开辅助，字段直接取。
pub(crate) fn emit_certificate_request<Sink: IrSink>(
    der: &[u8],
    locator: Locator,
    parent: Option<BlockNo>,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<(), ConnError> {
    use x509_parser::prelude::{FromDer, X509CertificationRequest};
    match X509CertificationRequest::from_der(der) {
        Ok(([], csr)) => {
            let info = &csr.certification_request_info;
            emit_metadata(
                emitter,
                sink,
                "certificate_request.subject",
                info.subject.to_string(),
                locator.clone(),
                parent,
                acc,
            )?;
            emit_metadata(
                emitter,
                sink,
                "certificate_request.public_key_algorithm",
                der::oid_name(&info.subject_pki.algorithm.algorithm.to_id_string()),
                locator.clone(),
                parent,
                acc,
            )?;
            let bits = public_key_bits(&info.subject_pki);
            if bits > 0 {
                emit_metadata(
                    emitter,
                    sink,
                    "certificate_request.public_key_bits",
                    bits.to_string(),
                    locator.clone(),
                    parent,
                    acc,
                )?;
            }
            emit_metadata(
                emitter,
                sink,
                "certificate_request.sha256_fingerprint",
                sha256_hex(der),
                locator.clone(),
                parent,
                acc,
            )?;
            Ok(())
        }
        _ => {
            emit_metadata(
                emitter,
                sink,
                "certificate_request.parse_error",
                "结构无法解析",
                locator.clone(),
                parent,
                acc,
            )?;
            acc.flag(QualityFlag::PartialFailure);
            Ok(())
        }
    }
}

/// 证书吊销列表（CRL）。
pub(crate) fn emit_crl<Sink: IrSink>(
    der: &[u8],
    locator: Locator,
    parent: Option<BlockNo>,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<(), ConnError> {
    use x509_parser::prelude::{CertificateRevocationList, FromDer};
    match CertificateRevocationList::from_der(der) {
        Ok(([], crl)) => {
            emit_metadata(
                emitter,
                sink,
                "crl.issuer",
                crl.issuer().to_string(),
                locator.clone(),
                parent,
                acc,
            )?;
            emit_metadata(
                emitter,
                sink,
                "crl.last_update",
                crl.last_update().to_string(),
                locator.clone(),
                parent,
                acc,
            )?;
            if let Some(next) = crl.next_update() {
                emit_metadata(
                    emitter,
                    sink,
                    "crl.next_update",
                    next.to_string(),
                    locator.clone(),
                    parent,
                    acc,
                )?;
            }
            emit_metadata(
                emitter,
                sink,
                "crl.revoked",
                crl.iter_revoked_certificates().count().to_string(),
                locator.clone(),
                parent,
                acc,
            )?;
            Ok(())
        }
        _ => {
            emit_metadata(
                emitter,
                sink,
                "crl.parse_error",
                "结构无法解析",
                locator.clone(),
                parent,
                acc,
            )?;
            acc.flag(QualityFlag::PartialFailure);
            Ok(())
        }
    }
}

/// 公钥（`PUBLIC KEY` 的 SPKI 或 `RSA PUBLIC KEY` 的 PKCS#1）。
fn emit_public_key<Sink: IrSink>(
    der: &[u8],
    locator: Locator,
    parent: Option<BlockNo>,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<(), ConnError> {
    if let Some((kind, bits)) = der::spki(der) {
        emit_metadata(
            emitter,
            sink,
            "public_key.type",
            kind,
            locator.clone(),
            parent,
            acc,
        )?;
        if bits > 0 {
            emit_metadata(
                emitter,
                sink,
                "public_key.bits",
                bits.to_string(),
                locator.clone(),
                parent,
                acc,
            )?;
        }
        emit_metadata(
            emitter,
            sink,
            "public_key.sha256_fingerprint",
            sha256_hex(der),
            locator.clone(),
            parent,
            acc,
        )?;
        return Ok(());
    }
    if let Some(bits) = der::pkcs1_public_bits(der) {
        emit_metadata(
            emitter,
            sink,
            "public_key.type",
            "rsa",
            locator.clone(),
            parent,
            acc,
        )?;
        emit_metadata(
            emitter,
            sink,
            "public_key.bits",
            bits.to_string(),
            locator.clone(),
            parent,
            acc,
        )?;
        emit_metadata(
            emitter,
            sink,
            "public_key.sha256_fingerprint",
            sha256_hex(der),
            locator.clone(),
            parent,
            acc,
        )?;
        return Ok(());
    }
    emit_metadata(
        emitter,
        sink,
        "public_key.parse_error",
        "结构无法解析",
        locator.clone(),
        parent,
        acc,
    )?;
    acc.flag(QualityFlag::PartialFailure);
    Ok(())
}

/// 证书的 SAN 列表（`DNS:`、`IP:`、`email:`、`URI:`……），没有 SAN 扩展时为 `None`。
fn san_names(tbs: &x509_parser::certificate::TbsCertificate<'_>) -> Option<String> {
    use x509_parser::extensions::GeneralName;
    let san = tbs.subject_alternative_name().ok().flatten()?;
    let mut parts = Vec::new();
    for name in &san.value.general_names {
        let text = match name {
            GeneralName::DNSName(name) => format!("DNS:{name}"),
            GeneralName::RFC822Name(name) => format!("email:{name}"),
            GeneralName::URI(uri) => format!("URI:{uri}"),
            GeneralName::IPAddress(bytes) => format!("IP:{}", ip_text(bytes)),
            GeneralName::DirectoryName(name) => format!("DirName:{name}"),
            GeneralName::RegisteredID(oid) => format!("RID:{oid}"),
            GeneralName::OtherName(oid, _) => format!("other:{oid}"),
            _ => continue,
        };
        parts.push(text);
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// IP 地址的十六进制形式（4 或 16 字节）。
fn ip_text(bytes: &[u8]) -> String {
    match bytes.len() {
        4 => format!("{}.{}.{}.{}", bytes[0], bytes[1], bytes[2], bytes[3]),
        16 => {
            let mut groups = Vec::with_capacity(8);
            let (pairs, _) = bytes.as_chunks::<2>();
            for pair in pairs {
                groups.push(format!("{:x}", u16::from_be_bytes(*pair)));
            }
            groups.join(":")
        }
        _ => hex(bytes),
    }
}

/// 证书公钥的长度（位）。
fn public_key_bits(spki: &x509_parser::x509::SubjectPublicKeyInfo<'_>) -> usize {
    der::spki_bits(spki)
}

#[cfg(test)]
pub(crate) mod tests {
    use clairmap_contracts::worker::{Task, TaskKind, WireBlock};

    use super::*;
    use crate::emit::IrEmitter;
    use crate::emit::tests::{MemorySink, decode_blocks, limits};
    use crate::kinds::text::source::tests::VecSource;

    pub(crate) fn task_for(input: &[u8], hint: Option<&str>) -> Task {
        Task {
            ocr: None,
            task_id: "01900000-0000-7000-8000-000000000000".into(),
            task_kind: TaskKind::Parse,
            input_len: input.len() as u64,
            input_sha256: crate::input::sha256_hex(input),
            format_hint: hint.map(str::to_string),
            read_block: 65_536,
            limits: limits(),
            passwords: None,
            yara: None,
        }
    }

    /// 用内存源跑一遍，返回（全部块，结果）。
    pub(crate) fn run(
        input: &[u8],
        encoding: Option<TextEncoding>,
    ) -> (Vec<WireBlock>, TextOutcome) {
        let task = task_for(input, Some("pem"));
        let mut source = VecSource::chunked(input.to_vec(), 0);
        let mut sink = MemorySink {
            max_frame: task.limits.max_frame as usize,
            ..MemorySink::default()
        };
        let mut emitter = IrEmitter::new(&task.limits);
        let outcome = {
            let mut blocks = BlockEmitter::new(&mut emitter);
            parse(&mut source, encoding, &mut blocks, &mut sink, &task).expect("parse")
        };
        let _ = emitter.finish(&mut sink);
        (decode_blocks(&sink.frames), outcome)
    }

    fn texts(blocks: &[WireBlock]) -> Vec<&str> {
        blocks.iter().map(|block| block.text.as_str()).collect()
    }

    #[test]
    fn prs_007_sec1_fingerprint_hashes_the_embedded_public_key_as_spki() {
        // 测试样本·虚拟数据：标量固定为 1，公钥是公开的 P-256 生成元。
        let input = include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/sec1-fixture.pem"
        ));
        let (blocks, _) = run(input, None);
        assert_eq!(
            metadata(&blocks, "private_key.public_key_fingerprint"),
            Some("5cd252fb0ce8932436faf8ccd1040981b89ee4ad6b9fe9e2a2b7e71aacb27cd3")
        );
        // 定长 SEC1 结构只带版本和私钥字段，不能据私钥字节的哈希猜指纹。
        assert_eq!(
            der::sec1_public_fingerprint(&[0x30, 6, 2, 1, 1, 4, 1, 1]),
            None
        );
    }

    /// 测试用的自签证书（DER）：由测试现生成的固定样本，主题 CN=test.example。
    pub(crate) fn test_certificate_der() -> Vec<u8> {
        der::tests::self_signed_certificate()
    }

    /// 把 DER 编码成 PEM 文本。
    fn pem_of(der: &[u8]) -> String {
        use base64::Engine as _;
        let body = base64::engine::general_purpose::STANDARD.encode(der);
        let mut out = String::from("-----BEGIN CERTIFICATE-----\n");
        for chunk in body.as_bytes().chunks(64) {
            out.push_str(std::str::from_utf8(chunk).expect("ASCII"));
            out.push('\n');
        }
        out.push_str("-----END CERTIFICATE-----\n");
        out
    }

    /// 测试用的 PEM 证书（一段说明文字 + 证书）。
    pub(crate) fn test_certificate_pem() -> String {
        let mut out = String::from("# 测试证书（虚构）\n");
        out.push_str(&pem_of(&test_certificate_der()));
        out
    }

    fn metadata<'a>(blocks: &'a [WireBlock], name: &str) -> Option<&'a str> {
        blocks.iter().find_map(|block| match &block.kind {
            BlockKind::Metadata { name: field } if field == name => Some(block.text.as_str()),
            _ => None,
        })
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_pem_certificate_keeps_the_original_text_and_extracts_metadata() {
        let pem = test_certificate_pem();
        let (blocks, outcome) = run(pem.as_bytes(), Some(TextEncoding::Utf8));
        assert!(outcome.quality.is_empty(), "{:?}", outcome.quality);
        // 原文保留：证书的 BEGIN / base64 / END 都在块里
        let joined = texts(&blocks).join("");
        assert!(joined.contains("-----BEGIN CERTIFICATE-----"));
        assert!(joined.contains("-----END CERTIFICATE-----"));
        assert!(joined.contains("# 测试证书（虚构）"), "注释也保留");
        assert_eq!(
            metadata(&blocks, "certificate.subject"),
            Some("CN=test.example")
        );
        assert_eq!(
            metadata(&blocks, "certificate.issuer"),
            Some("CN=test.example")
        );
        assert!(metadata(&blocks, "certificate.serial").is_some());
        let validity = metadata(&blocks, "certificate.validity").expect("有效期");
        assert!(validity.contains(".."));
        assert_eq!(
            metadata(&blocks, "certificate.subject_alt_name"),
            Some("DNS:test.example, IP:192.0.2.1")
        );
        assert_eq!(
            metadata(&blocks, "certificate.public_key_algorithm"),
            Some("rsa")
        );
        assert_eq!(
            metadata(&blocks, "certificate.public_key_bits"),
            Some("2048")
        );
        let fingerprint = metadata(&blocks, "certificate.sha256_fingerprint").expect("指纹");
        assert_eq!(fingerprint.len(), 64);
        assert!(fingerprint.chars().all(|ch| ch.is_ascii_hexdigit()));
        // 元数据块的父块是原文块
        let parented = blocks.iter().any(|block| {
            block.kind
                == BlockKind::Metadata {
                    name: "certificate.subject".into(),
                }
                && block.parent.is_some()
        });
        assert!(parented, "元数据挂在原文块下");
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_two_pem_objects_in_one_file_are_both_handled() {
        let mut two = test_certificate_pem();
        two.push('\n');
        two.push_str(&pem_of(&der::tests::self_signed_certificate_named(
            "second.example",
        )));
        let (blocks, outcome) = run(two.as_bytes(), Some(TextEncoding::Utf8));
        assert!(outcome.quality.is_empty());
        let subjects: Vec<&str> = blocks
            .iter()
            .filter_map(|block| match &block.kind {
                BlockKind::Metadata { name } if name == "certificate.subject" => {
                    Some(block.text.as_str())
                }
                _ => None,
            })
            .collect();
        assert_eq!(subjects.len(), 2, "{subjects:?}");
        assert!(
            subjects
                .iter()
                .any(|subject| subject.contains("second.example"))
        );
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_encrypted_pem_private_key_is_marked_not_decrypted() {
        let pem = "-----BEGIN RSA PRIVATE KEY-----\n\
                   Proc-Type: 4,ENCRYPTED\n\
                   DEK-Info: AES-256-CBC,00112233445566778899AABBCCDDEEFF\n\
                   \n\
                   AAAA\n\
                   -----END RSA PRIVATE KEY-----\n";
        let (blocks, outcome) = run(pem.as_bytes(), Some(TextEncoding::Utf8));
        assert!(outcome.quality.contains(&QualityFlag::Encrypted));
        assert_eq!(metadata(&blocks, "private_key.type"), Some("rsa"));
        assert_eq!(metadata(&blocks, "private_key.encrypted"), Some("true"));
        assert_eq!(
            metadata(&blocks, "private_key.encryption"),
            Some("AES-256-CBC")
        );
        // 原文照常保留（切片 8 的规则才找私钥）
        assert!(texts(&blocks).join("").contains("Proc-Type: 4,ENCRYPTED"));
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_pem_example_preamble_is_attached_to_the_object() {
        let pem = "Example and test key, for documentation only.\n\
                   -----BEGIN PRIVATE KEY-----\n\
                   AAAA\n\
                   -----END PRIVATE KEY-----\n";
        let (blocks, _) = run(pem.as_bytes(), Some(TextEncoding::Utf8));
        assert_eq!(metadata(&blocks, "private_key.example"), Some("true"));
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_pem_example_marker_requires_a_key_phrase() {
        for text in [
            "sample private key",
            "dummy key",
            "示例私钥",
            "样例密钥",
            "演示用私钥",
        ] {
            assert!(pem_example_marker(text), "{text}");
        }
        for text in [
            "generated from example command",
            "https://example.com/example key",
            "# test key",
            "测试私钥",
        ] {
            assert!(!pem_example_marker(text), "{text}");
        }
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_jks_magic_is_recognised_and_malformed_input_does_not_panic() {
        // 只有魔数与版本、没有条目：以 metadata 结束，不 panic
        let mut jks = b"\xFE\xED\xFE\xED".to_vec();
        jks.extend_from_slice(&2u32.to_be_bytes());
        jks.extend_from_slice(&0u32.to_be_bytes());
        let (blocks, outcome) = run(&jks, None);
        assert_eq!(metadata(&blocks, "jks.version"), Some("2"));
        assert_eq!(metadata(&blocks, "jks.entries"), Some("0"));
        assert!(!outcome.quality.contains(&QualityFlag::Encrypted));

        // 截断的条目：标 partial_failure，不 panic
        let mut broken = jks.clone();
        broken[8..12].copy_from_slice(&1u32.to_be_bytes());
        broken.extend_from_slice(&[0, 0, 0, 1, 0, 5, b'a']);
        let (_, outcome) = run(&broken, None);
        assert!(outcome.quality.contains(&QualityFlag::PartialFailure));

        // 各种前缀都不 panic
        for input in [
            &b"\xFE\xED\xFE\xED"[..],
            &b"\xCE\xCE\xCE\xCE"[..],
            &b"-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n"[..],
            &b"PuTTY-User-Key-File-2: ssh-rsa\n"[..],
            &b"ssh-rsa AAAA\n"[..],
            &[0u8; 3][..],
        ] {
            let _ = run(input, None);
            let _ = run(input, Some(TextEncoding::Utf8));
        }
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_der_certificate_without_pem_is_recognised() {
        let der = test_certificate_der();
        let (blocks, outcome) = run(&der, None);
        assert!(outcome.quality.is_empty(), "{:?}", outcome.quality);
        assert_eq!(
            metadata(&blocks, "certificate.subject"),
            Some("CN=test.example")
        );
        assert_eq!(
            metadata(&blocks, "certificate.public_key_bits"),
            Some("2048")
        );
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_dispatch_routes_the_new_formats_to_the_right_parser() {
        use clairmap_contracts::ir::TextEncoding;
        use clairmap_contracts::worker::MagicFamily;

        use crate::kinds::text::dispatch::{Decision, choose};
        use crate::kinds::text::parsers::TextParser;

        let jks = [0xFEu8, 0xED, 0xFE, 0xED, 0, 0, 0, 2, 0, 0, 0, 0];
        let jceks = [0xCEu8, 0xCE, 0xCE, 0xCE, 0, 0, 0, 2, 0, 0, 0, 0];
        let cases: Vec<(&[u8], Option<&str>, TextParser, &str)> = vec![
            (
                b"-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n",
                None,
                TextParser::Keys,
                "keys",
            ),
            (
                b"-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA\n-----END OPENSSH PRIVATE KEY-----\n",
                Some("txt"),
                TextParser::Keys,
                "keys",
            ),
            (
                b"PuTTY-User-Key-File-2: ssh-rsa\nEncryption: none\n",
                None,
                TextParser::Keys,
                "keys",
            ),
            (&jks, None, TextParser::Keys, "jks"),
            (&jceks, None, TextParser::Keys, "jks"),
            (
                b"[Interface]\nPrivateKey = x\n",
                Some("conf"),
                TextParser::Connection,
                "wireguard",
            ),
            (
                b"Host bastion\n  HostName bastion.example\n",
                None,
                TextParser::Connection,
                "ssh_config",
            ),
            (
                b"REGEDIT4\n[HKEY_CURRENT_USER\\X]\n",
                Some("reg"),
                TextParser::Reg,
                "reg",
            ),
            (
                b"-----BEGIN PGP MESSAGE-----\nAAAA\n",
                None,
                TextParser::Identify,
                "pgp",
            ),
        ];
        for (input, hint, parser, detected) in cases {
            let decision = choose(input, hint, input.len() as u64);
            match decision {
                Decision::Parse {
                    parser: actual,
                    detected: actual_detected,
                    ..
                } => {
                    assert_eq!(actual, parser, "{hint:?}");
                    assert_eq!(actual_detected, detected, "{hint:?}");
                }
                other => panic!("{hint:?} 应是 Parse：{other:?}"),
            }
        }
        // `.conf` 里不是 WireGuard 的仍走 clairmap.config
        let plain = b"[main]\nkey = value\n";
        assert!(matches!(
            choose(plain, Some("conf"), plain.len() as u64),
            Decision::Parse {
                parser: TextParser::Config,
                detected,
                ..
            } if detected == "ini"
        ));
        // 编码随分派给出（文本类有，二进制类没有）
        let wireguard = b"[Interface]\nPrivateKey = x\n";
        if let Decision::Parse { encoding, .. } =
            choose(wireguard, Some("conf"), wireguard.len() as u64)
        {
            assert_eq!(encoding, Some(TextEncoding::Utf8));
        }
        assert_eq!(
            crate::kinds::text::dispatch::family_name(MagicFamily::Kdbx),
            "kdbx"
        );
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_unparsed_text_keeps_the_original_and_is_marked() {
        let text = "这不是任何密钥格式，只是普通文字。\n第二行。\n";
        let (blocks, outcome) = run(text.as_bytes(), Some(TextEncoding::Utf8));
        assert!(outcome.quality.contains(&QualityFlag::UnparsedFormat));
        assert!(texts(&blocks).join("").contains("第二行"));
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_emit_region_never_slices_inside_a_multibyte_character() {
        // 让第 TEXT_CHUNK 个字节落在一个三字节字符的中间（变异测试用例 33 暴露的 panic）。
        let text = format!("{}中中中", "a".repeat(TEXT_CHUNK - 2));
        assert!(!text.is_char_boundary(TEXT_CHUNK), "前提：块长落在字符中间");
        let lines = Lines::new(&text);
        let task = task_for(text.as_bytes(), Some("pem"));
        let mut sink = MemorySink {
            max_frame: task.limits.max_frame as usize,
            ..MemorySink::default()
        };
        let mut emitter = IrEmitter::new(&task.limits);
        {
            let mut blocks = BlockEmitter::new(&mut emitter);
            emit_region(
                &mut blocks,
                &mut sink,
                &text,
                &lines,
                0,
                text.len(),
                BlockKind::Paragraph,
            )
            .expect("emit");
        }
        let _ = emitter.finish(&mut sink);
        let blocks = decode_blocks(&sink.frames);
        assert!(!blocks.is_empty());
        assert_eq!(
            blocks
                .iter()
                .map(|block| block.text.as_str())
                .collect::<String>(),
            text,
            "原文按行边界切块后应当逐字节保留"
        );
    }
}
