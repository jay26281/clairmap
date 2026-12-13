//! `clairmap.identify`：只识别不解析——KeePass（kdbx）、PGP 数据、整体加密的 Office 文档（ADR-0036 D66 第 9 点）。
//!
//! - kdbx：读 KDBX 头部（版本、`CipherID`、压缩标志、`KdfParameters` 的 UUID 与参数），标 `encrypted`；
//!   之后的数据库内容是密文，不读；
//! - PGP：ASCII 装甲与二进制包都只列包类型；出现公钥加密会话密钥（tag 1）、对称加密会话密钥（tag 3）或
//!   加密数据（tag 9、18）时标 `encrypted`；
//! - 整体加密的 Office（OLE 里的 `EncryptionInfo` + `EncryptedPackage`）：容器种类细分出 [`OleSubtype::EncryptedOffice`]
//!   之后调用 [`encrypted_office`]，这里解析 `EncryptionInfo` 的版本与算法（Standard / Agile），标 `encrypted`；
//! - SQLite、mdb 仍走字符串兜底（`dispatch` 直接给 `clairmap.strings`），这里不处理；`format.detected` 由 `dispatch`
//!   写成 `sqlite`、`mdb`。
//!
//! 本解析器不等口令、不解密：`DoneStatus` 照常是 `ok`，质量标记是 `encrypted` 而不是 `password_required`。

use clairmap_contracts::ir::{Locator, QualityFlag, TextEncoding};
use clairmap_contracts::worker::Task;

use super::blocks::BlockEmitter;
use super::keys::{self, Acc, Lines, emit_metadata};
use super::plain::TextOutcome;
use super::source::Source;
use crate::frame::{ConnError, IrSink};

/// 一段 PGP 装甲正文的收集上限（超过后不再收，标 `truncated`）。
const MAX_ARMOR_BODY_BYTES: usize = 16 << 20;

/// 入口：从 `source` 读输入（文本类编码由 `encoding` 给出，二进制类为 `None`），产出块。见模块文档。
pub(crate) fn parse<S: Source, Sink: IrSink>(
    source: &mut S,
    encoding: Option<TextEncoding>,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    _task: &Task,
) -> Result<TextOutcome, ConnError> {
    let raw = keys::read_all(source)?;
    let mut acc = Acc::default();
    match encoding {
        Some(encoding) => {
            let decoded = keys::decode_text(&raw, encoding);
            if decoded.invalid {
                acc.flag(QualityFlag::PartialFailure);
            }
            parse_text(&decoded.text, emitter, sink, &mut acc)?;
        }
        None => parse_binary(&raw, emitter, sink, &mut acc)?,
    }
    Ok(acc.outcome())
}

/// 文本输入：装甲的 PGP；否则按段落保留原文并标 `unparsed_format`。
fn parse_text<Sink: IrSink>(
    text: &str,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<(), ConnError> {
    if text.contains("-----BEGIN PGP ") {
        return parse_armor(text, emitter, sink, acc);
    }
    let lines = Lines::new(text);
    let (count, _) = keys::emit_region(
        emitter,
        sink,
        text,
        &lines,
        0,
        text.len(),
        clairmap_contracts::ir::BlockKind::Paragraph,
    )?;
    acc.blocks = acc.blocks.saturating_add(count);
    acc.flag(QualityFlag::UnparsedFormat);
    keys::flag_line_cap(&lines, acc);
    Ok(())
}

/// 二进制输入：kdbx → PGP 装甲（防御性）→ PGP 二进制包 → 认不出。
fn parse_binary<Sink: IrSink>(
    raw: &[u8],
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<(), ConnError> {
    if raw.starts_with(&kdbx::SIGNATURE1) {
        return kdbx::parse(raw, emitter, sink, acc);
    }
    if raw.starts_with(b"-----BEGIN PGP ") {
        let decoded = keys::decode_text(raw, TextEncoding::Utf8);
        if decoded.text.contains("-----BEGIN PGP ") {
            return parse_armor(&decoded.text, emitter, sink, acc);
        }
    }
    let (tags, complete) = pgp::parse_packets(raw);
    if !tags.is_empty() {
        pgp::emit_binary(&tags, complete, raw.len(), emitter, sink, acc)?;
        return Ok(());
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
// PGP 装甲
// ---------------------------------------------------------------------------

/// 解析一段 ASCII 装甲的 PGP 数据：标签、头部、包类型。
fn parse_armor<Sink: IrSink>(
    text: &str,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<(), ConnError> {
    let lines = Lines::new(text);
    let count = lines.count();
    let mut begin = None;
    for index in 0..count {
        if lines
            .line(index)
            .trim_start()
            .starts_with("-----BEGIN PGP ")
        {
            begin = Some(index);
            break;
        }
    }
    let Some(begin) = begin else {
        acc.flag(QualityFlag::UnparsedFormat);
        return Ok(());
    };
    let begin_line = lines.line(begin).trim();
    let label = begin_line
        .strip_prefix("-----BEGIN PGP ")
        .and_then(|rest| rest.strip_suffix("-----"))
        .unwrap_or("")
        .trim()
        .to_string();
    let mut headers: Vec<(String, String)> = Vec::new();
    let mut index = begin.saturating_add(1);
    while index < count {
        let line = lines.line(index).trim();
        if line.is_empty() {
            index += 1;
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_string(), value.trim().to_string()));
        }
        index += 1;
    }
    let body_start = index;
    let mut end = None;
    while index < count {
        if lines.line(index).trim_start().starts_with("-----END PGP ") {
            end = Some(index);
            break;
        }
        index += 1;
    }
    let body_end = end.unwrap_or(count);
    let end_offset = if body_end > begin {
        lines.range(body_end.saturating_sub(1)).1
    } else {
        lines.range(begin).1
    };
    let locator = lines.locator(lines.range(begin).0, end_offset);
    let kind = label.to_ascii_lowercase().replace(' ', "_");
    emit_metadata(
        emitter,
        sink,
        "pgp.format",
        "armored",
        locator.clone(),
        None,
        acc,
    )?;
    emit_metadata(emitter, sink, "pgp.type", kind, locator.clone(), None, acc)?;
    for (name, value) in &headers {
        let lower = name.to_ascii_lowercase();
        let field = match lower.as_str() {
            "version" => "pgp.version",
            "comment" => "pgp.comment",
            "charset" => "pgp.charset",
            "hash" => "pgp.hash",
            _ => continue,
        };
        emit_metadata(
            emitter,
            sink,
            field,
            value.clone(),
            locator.clone(),
            None,
            acc,
        )?;
    }
    let mut body = String::new();
    for line in body_start..body_end {
        if body.len() >= MAX_ARMOR_BODY_BYTES {
            acc.flag(QualityFlag::Truncated);
            break;
        }
        let line = lines.line(line).trim();
        if line.starts_with('=') {
            // CRC 的 base64 行
            continue;
        }
        body.push_str(line);
    }
    if end.is_none() {
        acc.flag(QualityFlag::PartialFailure);
    }
    let Some(data) = keys::base64_decode(&body) else {
        if !body.is_empty() {
            acc.flag(QualityFlag::PartialFailure);
        }
        return Ok(());
    };
    let (tags, complete) = pgp::parse_packets(&data);
    pgp::emit_armor_packets(&tags, complete, locator, emitter, sink, acc)?;
    // 行数超过索引上限时，后面的字节没有处理
    keys::skip_after_line_cap(&lines, text, emitter, acc);
    Ok(())
}

// ---------------------------------------------------------------------------
// PGP 二进制包
// ---------------------------------------------------------------------------

mod pgp {
    use clairmap_contracts::ir::{Locator, QualityFlag};

    use super::super::blocks::BlockEmitter;
    use super::super::keys::{Acc, emit_metadata};
    use crate::frame::{ConnError, IrSink};

    /// 包标签的名字。
    pub(super) fn tag_name(tag: u8) -> String {
        let name = match tag {
            1 => "public_key_encrypted_session_key",
            2 => "signature",
            3 => "symmetric_key_encrypted_session_key",
            4 => "one_pass_signature",
            5 => "secret_key",
            6 => "public_key",
            7 => "secret_subkey",
            8 => "compressed_data",
            9 => "symmetrically_encrypted_data",
            10 => "marker",
            11 => "literal_data",
            12 => "trust",
            13 => "user_id",
            14 => "public_subkey",
            17 => "user_attribute",
            18 => "sym_encrypted_integrity_protected",
            19 => "modification_detection",
            _ => return format!("tag_{tag}"),
        };
        name.to_string()
    }

    /// 这个标签表示加密内容。
    pub(super) fn is_encrypted(tag: u8) -> bool {
        matches!(tag, 1 | 3 | 9 | 18)
    }

    /// 解析包流：返回（标签序列，是否完整走到结尾）。不分配包体副本，只按长度跳过。
    pub(super) fn parse_packets(data: &[u8]) -> (Vec<u8>, bool) {
        let mut tags = Vec::new();
        let mut offset = 0usize;
        let mut complete = true;
        while offset < data.len() {
            if tags.len() >= 10_000 {
                complete = false;
                break;
            }
            let first = data[offset];
            if first & 0x80 == 0 {
                complete = false;
                break;
            }
            if first & 0x40 == 0 {
                // 旧格式：标签号在 5–2 位，长度类型在低 2 位
                let tag = (first >> 2) & 0x0F;
                let length_type = first & 0x03;
                offset += 1;
                let length = match length_type {
                    0 => {
                        let Some(byte) = data.get(offset) else {
                            complete = false;
                            break;
                        };
                        offset += 1;
                        usize::from(*byte)
                    }
                    1 => {
                        let Some(bytes) = data.get(offset..offset.saturating_add(2)) else {
                            complete = false;
                            break;
                        };
                        offset += 2;
                        usize::from(u16::from_be_bytes([bytes[0], bytes[1]]))
                    }
                    2 => {
                        let Some(bytes) = data.get(offset..offset.saturating_add(4)) else {
                            complete = false;
                            break;
                        };
                        offset += 4;
                        usize::try_from(u32::from_be_bytes([
                            bytes[0], bytes[1], bytes[2], bytes[3],
                        ]))
                        .unwrap_or(usize::MAX)
                    }
                    _ => data.len().saturating_sub(offset),
                };
                let Some(_body) = data.get(offset..offset.saturating_add(length)) else {
                    complete = false;
                    break;
                };
                offset = offset.saturating_add(length);
                tags.push(tag);
            } else {
                let tag = first & 0x3F;
                offset += 1;
                // 新格式长度：可能分成若干 partial body 段，最后一段是定长
                loop {
                    let Some(byte) = data.get(offset) else {
                        complete = false;
                        break;
                    };
                    offset += 1;
                    let (length, partial) = if *byte < 192 {
                        (usize::from(*byte), false)
                    } else if *byte < 224 {
                        let Some(next) = data.get(offset) else {
                            complete = false;
                            break;
                        };
                        offset += 1;
                        (
                            ((usize::from(*byte) - 192) << 8) + usize::from(*next) + 192,
                            false,
                        )
                    } else if *byte == 255 {
                        let Some(bytes) = data.get(offset..offset.saturating_add(4)) else {
                            complete = false;
                            break;
                        };
                        offset += 4;
                        (
                            usize::try_from(u32::from_be_bytes([
                                bytes[0], bytes[1], bytes[2], bytes[3],
                            ]))
                            .unwrap_or(usize::MAX),
                            false,
                        )
                    } else {
                        (1usize << (byte & 0x1F), true)
                    };
                    let Some(_body) = data.get(offset..offset.saturating_add(length)) else {
                        complete = false;
                        break;
                    };
                    offset = offset.saturating_add(length);
                    if !partial {
                        break;
                    }
                }
                if !complete {
                    break;
                }
                tags.push(tag);
            }
        }
        (tags, complete)
    }

    /// 二进制形态的包类型元数据。
    pub(super) fn emit_binary<Sink: IrSink>(
        tags: &[u8],
        complete: bool,
        size: usize,
        emitter: &mut BlockEmitter<'_, Sink>,
        sink: &mut Sink,
        acc: &mut Acc,
    ) -> Result<(), ConnError> {
        emit_metadata(
            emitter,
            sink,
            "pgp.format",
            "binary",
            Locator::default(),
            None,
            acc,
        )?;
        emit_metadata(
            emitter,
            sink,
            "pgp.size",
            size.to_string(),
            Locator::default(),
            None,
            acc,
        )?;
        emit_packet_types(tags, complete, Locator::default(), emitter, sink, acc)
    }

    /// 装甲形态的包类型元数据。
    pub(super) fn emit_armor_packets<Sink: IrSink>(
        tags: &[u8],
        complete: bool,
        locator: Locator,
        emitter: &mut BlockEmitter<'_, Sink>,
        sink: &mut Sink,
        acc: &mut Acc,
    ) -> Result<(), ConnError> {
        emit_packet_types(tags, complete, locator, emitter, sink, acc)
    }

    fn emit_packet_types<Sink: IrSink>(
        tags: &[u8],
        complete: bool,
        locator: Locator,
        emitter: &mut BlockEmitter<'_, Sink>,
        sink: &mut Sink,
        acc: &mut Acc,
    ) -> Result<(), ConnError> {
        let names: Vec<String> = tags.iter().map(|tag| tag_name(*tag)).collect();
        emit_metadata(
            emitter,
            sink,
            "pgp.packet_types",
            names.join(", "),
            locator.clone(),
            None,
            acc,
        )?;
        let encrypted = tags.iter().any(|tag| is_encrypted(*tag));
        emit_metadata(
            emitter,
            sink,
            "pgp.encrypted",
            encrypted.to_string(),
            locator,
            None,
            acc,
        )?;
        if encrypted {
            acc.flag(QualityFlag::Encrypted);
        }
        if !complete {
            acc.flag(QualityFlag::PartialFailure);
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// KDBX（KeePass 2.x）
// ---------------------------------------------------------------------------

mod kdbx {
    use clairmap_contracts::ir::{Locator, QualityFlag};

    use super::super::blocks::BlockEmitter;
    use super::super::keys::{Acc, emit_metadata, hex};
    use crate::frame::{ConnError, IrSink};

    /// KDBX 的 signature1（小端存盘）。
    pub(super) const SIGNATURE1: [u8; 4] = [0x03, 0xD9, 0xA2, 0x9A];

    /// KDBX 头部字段最多看这么多字节（防止在伪造的长度上打转）。
    const MAX_HEADER_BYTES: usize = 1 << 20;

    /// 头部字段数上限。
    const MAX_FIELDS: usize = 64;

    struct Header {
        version: String,
        cipher: Option<String>,
        compression: Option<String>,
        kdf: Option<KdfParameters>,
    }

    struct KdfParameters {
        uuid: Option<Vec<u8>>,
        iterations: Option<u64>,
        memory: Option<u64>,
        parallelism: Option<u32>,
        rounds: Option<u64>,
    }

    pub(super) fn parse<Sink: IrSink>(
        raw: &[u8],
        emitter: &mut BlockEmitter<'_, Sink>,
        sink: &mut Sink,
        acc: &mut Acc,
    ) -> Result<(), ConnError> {
        let Some(header) = parse_header(raw) else {
            emit_metadata(
                emitter,
                sink,
                "kdbx.parse_error",
                "头部结构无法解析",
                Locator::default(),
                None,
                acc,
            )?;
            acc.flag(QualityFlag::PartialFailure);
            return Ok(());
        };
        emit_metadata(
            emitter,
            sink,
            "kdbx.version",
            header.version,
            Locator::default(),
            None,
            acc,
        )?;
        if let Some(cipher) = header.cipher {
            emit_metadata(
                emitter,
                sink,
                "kdbx.cipher",
                cipher,
                Locator::default(),
                None,
                acc,
            )?;
        }
        if let Some(compression) = header.compression {
            emit_metadata(
                emitter,
                sink,
                "kdbx.compression",
                compression,
                Locator::default(),
                None,
                acc,
            )?;
        }
        if let Some(kdf) = header.kdf {
            if let Some(uuid) = &kdf.uuid {
                emit_metadata(
                    emitter,
                    sink,
                    "kdbx.kdf",
                    kdf_name(uuid),
                    Locator::default(),
                    None,
                    acc,
                )?;
            }
            for (name, value) in [
                ("kdbx.kdf_iterations", kdf.iterations),
                ("kdbx.kdf_memory_bytes", kdf.memory),
                ("kdbx.kdf_rounds", kdf.rounds),
            ] {
                if let Some(value) = value {
                    emit_metadata(
                        emitter,
                        sink,
                        name,
                        value.to_string(),
                        Locator::default(),
                        None,
                        acc,
                    )?;
                }
            }
            if let Some(value) = kdf.parallelism {
                emit_metadata(
                    emitter,
                    sink,
                    "kdbx.kdf_parallelism",
                    value.to_string(),
                    Locator::default(),
                    None,
                    acc,
                )?;
            }
        }
        emit_metadata(
            emitter,
            sink,
            "kdbx.encrypted",
            "true",
            Locator::default(),
            None,
            acc,
        )?;
        acc.flag(QualityFlag::Encrypted);
        Ok(())
    }

    fn parse_header(raw: &[u8]) -> Option<Header> {
        if raw.len() < 12 {
            return None;
        }
        let signature2 = u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]);
        // KDBX 1（0x65）、2 的 beta（0x66）、3 / 4（0x67）
        if !matches!(signature2, 0xB54B_FB65..=0xB54B_FB67) {
            return None;
        }
        let version = u32::from_le_bytes([raw[8], raw[9], raw[10], raw[11]]);
        let major = version >> 16;
        let minor = version & 0xFFFF;
        let mut header = Header {
            version: format!("{major}.{minor}"),
            cipher: None,
            compression: None,
            kdf: None,
        };
        let limit = raw.len().min(MAX_HEADER_BYTES);
        let mut offset = 12usize;
        let mut fields = 0usize;
        while offset.saturating_add(5) <= limit && fields < MAX_FIELDS {
            let id = raw[offset];
            let size = usize::try_from(u32::from_le_bytes([
                raw[offset + 1],
                raw[offset + 2],
                raw[offset + 3],
                raw[offset + 4],
            ]))
            .unwrap_or(usize::MAX);
            offset = offset.saturating_add(5);
            let Some(data) = raw.get(offset..offset.saturating_add(size)) else {
                return Some(header);
            };
            offset = offset.saturating_add(size);
            fields += 1;
            match id {
                0 => return Some(header),
                2 if size == 16 => header.cipher = Some(cipher_name(data)),
                3 if size == 4 => {
                    let flags = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
                    header.compression = Some(
                        match flags {
                            0 => "none",
                            1 => "gzip",
                            _ => "unknown",
                        }
                        .to_string(),
                    );
                }
                11 => header.kdf = parse_kdf(data),
                _ => {}
            }
        }
        Some(header)
    }

    /// VariantDictionary：u16 版本，之后每条 `u8 类型、u32 键长、键、u32 值长、值`，类型 0 结束。
    fn parse_kdf(data: &[u8]) -> Option<KdfParameters> {
        let mut params = KdfParameters {
            uuid: None,
            iterations: None,
            memory: None,
            parallelism: None,
            rounds: None,
        };
        let mut offset = 2usize;
        let mut entries = 0usize;
        while offset < data.len() && entries < 64 {
            let kind = *data.get(offset)?;
            offset += 1;
            if kind == 0 {
                break;
            }
            let key_len = usize::try_from(u32::from_le_bytes(
                data.get(offset..offset + 4)?.try_into().ok()?,
            ))
            .ok()?;
            offset += 4;
            let key = data.get(offset..offset.checked_add(key_len)?)?;
            offset += key_len;
            let value_len = usize::try_from(u32::from_le_bytes(
                data.get(offset..offset + 4)?.try_into().ok()?,
            ))
            .ok()?;
            offset += 4;
            let value = data.get(offset..offset.checked_add(value_len)?)?;
            offset += value_len;
            entries += 1;
            match key {
                b"$UUID" if value.len() == 16 => params.uuid = Some(value.to_vec()),
                b"I" if value.len() == 8 => {
                    params.iterations = Some(u64::from_le_bytes(value.try_into().ok()?));
                }
                b"M" if value.len() == 8 => {
                    params.memory = Some(u64::from_le_bytes(value.try_into().ok()?));
                }
                b"P" if value.len() == 4 => {
                    params.parallelism = Some(u32::from_le_bytes(value.try_into().ok()?));
                }
                b"R" if value.len() == 8 => {
                    params.rounds = Some(u64::from_le_bytes(value.try_into().ok()?));
                }
                _ => {}
            }
        }
        Some(params)
    }

    /// `CipherID` 的 GUID 字节（Data1/2/3 小端）→ 名字。
    fn cipher_name(bytes: &[u8]) -> String {
        match hex(bytes).as_str() {
            // {31C1F2E6-BF71-4350-BE58-05216AFC5AFF}
            "e6f2c13171bf5043be5805216afc5aff" => "aes".to_string(),
            // {D6038A2B-8B6F-4CB5-A524-339A31DBB59A}
            "2b8a03d66f8bb54ca524339a31dbb59a" => "chacha20".to_string(),
            // {AD68F29F-576F-4BB9-A36A-D47AF965346C}
            "9ff268ad6f57b94ba36ad47af965346c" => "twofish".to_string(),
            other => other.to_string(),
        }
    }

    /// KDF 的 `$UUID` → 名字。
    fn kdf_name(uuid: &[u8]) -> String {
        match hex(uuid).as_str() {
            // {C9D9F39A-628A-4460-BF74-0D08C18A4FEA}
            "9af3d9c98a626044bf740d08c18a4fea" => "aes-kdf".to_string(),
            // {EF636DDF-8C29-444B-91F7-A9A403E30A0C}
            "df6d63ef298c4b4491f7a9a403e30a0c" => "argon2d".to_string(),
            // {9E298B19-56DB-4773-B23D-FC3EC6F0A1E6}
            "198b299edb567347b23dfc3ec6f0a1e6" => "argon2id".to_string(),
            other => other.to_string(),
        }
    }
}

// ---------------------------------------------------------------------------
// 整体加密的 Office（容器种类调用）
// ---------------------------------------------------------------------------

/// 容器种类在 OLE 里细分出 `EncryptedOffice`（`EncryptionInfo` 与 `EncryptedPackage` 两个流）之后调用：
/// 写 `office.encryption.*` 的 metadata 块，标 `encrypted`。解密不在这里：容器种类用候选口令解开时（ADR-0038 D87 第 4 点）
/// 同样调用它记下加密方式，再去掉 `encrypted` 标记、把明文包交给对应的解析器；解不开或不支持时才按“只识别”结束。
///
/// `encryption_info` 是 `EncryptionInfo` 流的前若干字节（容器按自己的限额读多少给多少；没有读时为 `None`）。
/// 返回的 [`TextOutcome`] 由调用方并入自己的 `done`（`stats.blocks` 是这里发出的块数，`quality` 含 `encrypted`）。
pub(crate) fn encrypted_office<Sink: IrSink>(
    encryption_info: Option<&[u8]>,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
) -> Result<TextOutcome, ConnError> {
    let mut acc = Acc::default();
    let locator = Locator::default();
    emit_metadata(
        emitter,
        sink,
        "office.encryption.detected",
        "true",
        locator.clone(),
        None,
        &mut acc,
    )?;
    if let Some(info) = encryption_info {
        if info.len() >= 4 {
            let major = u16::from_le_bytes([info[0], info[1]]);
            let minor = u16::from_le_bytes([info[2], info[3]]);
            // [MS-OFFCRYPTO] 2.3.4：4.4 是 Agile（之后是 XML）；2.2、3.2、4.2 是 Standard（二进制头）；3.3、4.3 是 Extensible。
            let (version, xml) = match (major, minor) {
                (4, 4) => ("agile", Some(&info[4..])),
                (2..=4, 2) => ("standard", None),
                (3 | 4, 3) => ("extensible", None),
                _ => ("unknown", None),
            };
            emit_metadata(
                emitter,
                sink,
                "office.encryption.version",
                version,
                locator.clone(),
                None,
                &mut acc,
            )?;
            if let Some(xml) = xml {
                for (field, attribute) in [
                    ("office.encryption.cipher", "cipherAlgorithm"),
                    ("office.encryption.chaining", "cipherChaining"),
                    ("office.encryption.hash", "hashAlgorithm"),
                    ("office.encryption.key_bits", "keyBits"),
                ] {
                    if let Some(value) = xml_attribute(xml, attribute) {
                        emit_metadata(
                            emitter,
                            sink,
                            field,
                            value,
                            locator.clone(),
                            None,
                            &mut acc,
                        )?;
                    }
                }
            } else if version == "standard" && info.len() >= 32 {
                // 版本 4 字节、标志 4 字节、头长 4 字节，之后是 EncryptionHeader：标志、SizeExtra、AlgID（偏移 20）、
                // AlgIDHash、KeySize（偏移 28，位数）。
                let algorithm = u32::from_le_bytes([info[20], info[21], info[22], info[23]]);
                let key_size = u32::from_le_bytes([info[28], info[29], info[30], info[31]]);
                let cipher = match algorithm {
                    0x6801 => "rc4",
                    0x660E => "aes-128",
                    0x660F => "aes-192",
                    0x6610 => "aes-256",
                    _ => "unknown",
                };
                emit_metadata(
                    emitter,
                    sink,
                    "office.encryption.cipher",
                    cipher,
                    locator.clone(),
                    None,
                    &mut acc,
                )?;
                emit_metadata(
                    emitter,
                    sink,
                    "office.encryption.key_bits",
                    key_size.to_string(),
                    locator,
                    None,
                    &mut acc,
                )?;
            }
        } else {
            acc.flag(QualityFlag::PartialFailure);
        }
    }
    acc.flag(QualityFlag::Encrypted);
    Ok(acc.outcome())
}

/// 在 XML 字节里找 `名字="值"`（只看前 64 KiB；Agile 加密的 `EncryptionInfo` 是这种 XML）。
fn xml_attribute(xml: &[u8], name: &str) -> Option<String> {
    let head = &xml[..xml.len().min(64 * 1024)];
    let needle = format!("{name}=\"");
    let start = find_bytes(head, needle.as_bytes())? + needle.len();
    let rest = head.get(start..)?;
    let end = rest.iter().position(|byte| *byte == b'"')?;
    Some(String::from_utf8_lossy(&rest[..end]).into_owned())
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// 供 `encrypted_office` 之外的调用方判断流名组合（容器种类细分用；`subtype::ole_subtype` 已经做了同样的判断）。
pub(crate) fn is_encrypted_office_streams(streams: &[&str]) -> bool {
    streams.contains(&"EncryptionInfo") && streams.contains(&"EncryptedPackage")
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::ir::BlockKind;
    use clairmap_contracts::worker::WireBlock;

    use super::*;
    use crate::emit::IrEmitter;
    use crate::emit::tests::{MemorySink, decode_blocks};

    fn run(input: &[u8], encoding: Option<TextEncoding>) -> (Vec<WireBlock>, Acc) {
        let task = crate::kinds::text::keys::tests::task_for(input, None);
        let mut source = crate::kinds::text::source::tests::VecSource::chunked(input.to_vec(), 0);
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
        (
            decode_blocks(&sink.frames),
            Acc {
                blocks: outcome.stats.blocks,
                quality: outcome.quality,
            },
        )
    }

    fn metadata<'a>(blocks: &'a [WireBlock], name: &str) -> Option<&'a str> {
        blocks.iter().find_map(|block| match &block.kind {
            BlockKind::Metadata { name: field } if field == name => Some(block.text.as_str()),
            _ => None,
        })
    }

    fn put_u32(out: &mut Vec<u8>, value: u32) {
        out.extend_from_slice(&value.to_le_bytes());
    }

    fn put_u64(out: &mut Vec<u8>, value: u64) {
        out.extend_from_slice(&value.to_le_bytes());
    }

    fn field(out: &mut Vec<u8>, id: u8, data: &[u8]) {
        out.push(id);
        put_u32(out, u32::try_from(data.len()).expect("短字段"));
        out.extend_from_slice(data);
    }

    fn variant_entry(out: &mut Vec<u8>, kind: u8, key: &[u8], value: &[u8]) {
        out.push(kind);
        put_u32(out, u32::try_from(key.len()).expect("短键"));
        out.extend_from_slice(key);
        put_u32(out, u32::try_from(value.len()).expect("短值"));
        out.extend_from_slice(value);
    }

    // KeePass 的 CipherID 与 KDF UUID（KDBX 4，GUID 字节序：Data1/2/3 小端）。
    /// AES-256：{31C1F2E6-BF71-4350-BE58-05216AFC5AFF}
    const AES256: [u8; 16] = [
        0xE6, 0xF2, 0xC1, 0x31, 0x71, 0xBF, 0x50, 0x43, 0xBE, 0x58, 0x05, 0x21, 0x6A, 0xFC, 0x5A,
        0xFF,
    ];
    /// ChaCha20：{D6038A2B-8B6F-4CB5-A524-339A31DBB59A}
    const CHACHA20: [u8; 16] = [
        0x2B, 0x8A, 0x03, 0xD6, 0x6F, 0x8B, 0xB5, 0x4C, 0xA5, 0x24, 0x33, 0x9A, 0x31, 0xDB, 0xB5,
        0x9A,
    ];
    /// Argon2d：{EF636DDF-8C29-444B-91F7-A9A403E30A0C}
    const ARGON2D: [u8; 16] = [
        0xDF, 0x6D, 0x63, 0xEF, 0x29, 0x8C, 0x4B, 0x44, 0x91, 0xF7, 0xA9, 0xA4, 0x03, 0xE3, 0x0A,
        0x0C,
    ];
    /// Twofish：{AD68F29F-576F-4BB9-A36A-D47AF965346C}
    const TWOFISH: [u8; 16] = [
        0x9F, 0xF2, 0x68, 0xAD, 0x6F, 0x57, 0xB9, 0x4B, 0xA3, 0x6A, 0xD4, 0x7A, 0xF9, 0x65, 0x34,
        0x6C,
    ];
    /// Argon2id：{9E298B19-56DB-4773-B23D-FC3EC6F0A1E6}
    const ARGON2ID: [u8; 16] = [
        0x19, 0x8B, 0x29, 0x9E, 0xDB, 0x56, 0x73, 0x47, 0xB2, 0x3D, 0xFC, 0x3E, 0xC6, 0xF0, 0xA1,
        0xE6,
    ];
    /// AES-KDF：{C9D9F39A-628A-4460-BF74-0D08C18A4FEA}
    const AES_KDF: [u8; 16] = [
        0x9A, 0xF3, 0xD9, 0xC9, 0x8A, 0x62, 0x60, 0x44, 0xBF, 0x74, 0x0D, 0x08, 0xC1, 0x8A, 0x4F,
        0xEA,
    ];

    /// 一个 KDBX 4 文件头：给定的 CipherID 与 KDF UUID。
    fn kdbx_file(cipher: &[u8; 16], kdf_uuid: &[u8; 16]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&kdbx::SIGNATURE1);
        out.extend_from_slice(&0xB54B_FB67u32.to_le_bytes());
        out.extend_from_slice(&0x0004_0000u32.to_le_bytes());
        field(&mut out, 2, cipher);
        field(&mut out, 3, &1u32.to_le_bytes());
        let mut kdf = Vec::new();
        kdf.extend_from_slice(&0x0100u16.to_le_bytes());
        variant_entry(&mut kdf, 0x42, b"S", &[1, 2, 3, 4]);
        variant_entry(&mut kdf, 0x04, b"P", &2u32.to_le_bytes());
        variant_entry(&mut kdf, 0x05, b"M", &(64u64 << 20).to_le_bytes());
        variant_entry(&mut kdf, 0x05, b"I", &3u64.to_le_bytes());
        variant_entry(&mut kdf, 0x42, b"$UUID", kdf_uuid);
        kdf.push(0);
        field(&mut out, 11, &kdf);
        field(&mut out, 0, &[]);
        out
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_kdbx_header_reports_version_cipher_kdf_and_is_marked_encrypted() {
        let data = kdbx_file(&CHACHA20, &ARGON2ID);
        let (blocks, acc) = run(&data, None);
        assert!(acc.quality.contains(&QualityFlag::Encrypted));
        assert!(!acc.quality.contains(&QualityFlag::PartialFailure));
        assert_eq!(metadata(&blocks, "kdbx.version"), Some("4.0"));
        assert_eq!(metadata(&blocks, "kdbx.cipher"), Some("chacha20"));
        assert_eq!(metadata(&blocks, "kdbx.compression"), Some("gzip"));
        assert_eq!(metadata(&blocks, "kdbx.kdf"), Some("argon2id"));
        assert_eq!(metadata(&blocks, "kdbx.kdf_iterations"), Some("3"));
        assert_eq!(metadata(&blocks, "kdbx.kdf_memory_bytes"), Some("67108864"));
        assert_eq!(metadata(&blocks, "kdbx.kdf_parallelism"), Some("2"));
        assert_eq!(metadata(&blocks, "kdbx.encrypted"), Some("true"));
    }

    // REQ: PRS-007（KeePass 的 CipherID 与 KDF UUID 各认各的：AES-256、ChaCha20、Twofish；AES-KDF、Argon2d、Argon2id）
    #[test]
    fn prs_007_kdbx_cipher_and_kdf_uuids_are_told_apart() {
        for (cipher, kdf, cipher_name, kdf_name) in [
            (&AES256, &AES_KDF, "aes", "aes-kdf"),
            (&AES256, &ARGON2D, "aes", "argon2d"),
            (&CHACHA20, &ARGON2ID, "chacha20", "argon2id"),
            (&TWOFISH, &ARGON2D, "twofish", "argon2d"),
        ] {
            let (blocks, _) = run(&kdbx_file(cipher, kdf), None);
            assert_eq!(metadata(&blocks, "kdbx.cipher"), Some(cipher_name));
            assert_eq!(metadata(&blocks, "kdbx.kdf"), Some(kdf_name));
        }
    }

    fn armor(label: &str, packets: &[u8]) -> String {
        use base64::Engine as _;
        let body = base64::engine::general_purpose::STANDARD.encode(packets);
        let mut out = format!("-----BEGIN PGP {label}-----\nVersion: Test 1.0\n\n");
        for chunk in body.as_bytes().chunks(64) {
            out.push_str(std::str::from_utf8(chunk).expect("ASCII"));
            out.push('\n');
        }
        out.push_str(&format!("-----END PGP {label}-----\n"));
        out
    }

    /// 新格式包：标签 + 短长度 + 内容。
    fn packet(tag: u8, body: &[u8]) -> Vec<u8> {
        assert!(body.len() < 192, "测试里只用短包");
        let mut out = vec![0xC0 | tag, u8::try_from(body.len()).expect("短包")];
        out.extend_from_slice(body);
        out
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_armored_encrypted_pgp_message_is_marked_encrypted() {
        let mut packets = packet(3, &[0x01, 0x02]);
        packets.extend(packet(18, &[0x03; 8]));
        let text = armor("PGP MESSAGE", &packets);
        let (blocks, acc) = run(text.as_bytes(), Some(TextEncoding::Utf8));
        assert!(acc.quality.contains(&QualityFlag::Encrypted));
        assert!(!acc.quality.contains(&QualityFlag::PartialFailure));
        assert_eq!(metadata(&blocks, "pgp.format"), Some("armored"));
        assert_eq!(metadata(&blocks, "pgp.type"), Some("pgp_message"));
        assert_eq!(metadata(&blocks, "pgp.version"), Some("Test 1.0"));
        let types = metadata(&blocks, "pgp.packet_types").expect("包类型");
        assert!(
            types.contains("symmetric_key_encrypted_session_key"),
            "{types}"
        );
        assert!(
            types.contains("sym_encrypted_integrity_protected"),
            "{types}"
        );
        assert_eq!(metadata(&blocks, "pgp.encrypted"), Some("true"));
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_armored_public_key_block_lists_packet_types_without_encryption() {
        let mut packets = packet(6, &[0x04, 0x00, 0x01]);
        packets.extend(packet(13, b"Test User <test@example.invalid>"));
        let text = armor("PGP PUBLIC KEY BLOCK", &packets);
        let (blocks, acc) = run(text.as_bytes(), Some(TextEncoding::Utf8));
        assert!(!acc.quality.contains(&QualityFlag::Encrypted));
        assert_eq!(metadata(&blocks, "pgp.type"), Some("pgp_public_key_block"));
        assert_eq!(metadata(&blocks, "pgp.encrypted"), Some("false"));
        let types = metadata(&blocks, "pgp.packet_types").expect("包类型");
        assert!(types.contains("public_key"), "{types}");
        assert!(types.contains("user_id"), "{types}");
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_binary_pgp_packet_stream_is_recognised() {
        let mut packets = packet(1, &[0x03, 0x01, 0x02]);
        packets.extend(packet(9, &[0x04; 16]));
        let (blocks, acc) = run(&packets, None);
        assert!(acc.quality.contains(&QualityFlag::Encrypted));
        assert_eq!(metadata(&blocks, "pgp.format"), Some("binary"));
        assert_eq!(metadata(&blocks, "pgp.encrypted"), Some("true"));
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_identify_keeps_sqlite_and_mdb_on_the_strings_fallback() {
        use crate::kinds::text::dispatch::{Decision, choose};
        use crate::kinds::text::parsers::TextParser;
        use clairmap_contracts::worker::MagicFamily;
        let sqlite = b"SQLite format 3\x00";
        let sqlite = choose(sqlite, Some("db"), sqlite.len() as u64);
        assert!(matches!(
            sqlite,
            Decision::Parse {
                parser: TextParser::Strings,
                detected,
                ..
            } if detected == "sqlite"
        ));
        let mdb = b"\x00\x01\x00\x00Standard Jet DB";
        let decision = choose(mdb, Some("mdb"), mdb.len() as u64);
        assert!(matches!(
            decision,
            Decision::Parse {
                parser: TextParser::Strings,
                detected,
                ..
            } if detected == "mdb"
        ));
        assert_eq!(
            crate::kinds::text::dispatch::family_name(MagicFamily::Mdb),
            "mdb"
        );
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_encrypted_office_helper_reports_agile_parameters() {
        let mut info = vec![0x04, 0x00, 0x04, 0x00];
        info.extend_from_slice(
            br#"<?xml version="1.0" encoding="UTF-8"?><encryption><keyEncryptors><keyEncryptor uri="http://schemas.microsoft.com/office/2006/keyEncryptor/password"><p:encryptedKey cipherAlgorithm="AES" cipherChaining="ChainingModeCBC" hashAlgorithm="SHA512" keyBits="256"/></keyEncryptor></keyEncryptors></encryption>"#,
        );
        let task = crate::kinds::text::keys::tests::task_for(b"", None);
        let mut sink = MemorySink {
            max_frame: task.limits.max_frame as usize,
            ..MemorySink::default()
        };
        let mut emitter = IrEmitter::new(&task.limits);
        let outcome = {
            let mut blocks = BlockEmitter::new(&mut emitter);
            encrypted_office(Some(&info), &mut blocks, &mut sink).expect("encrypted_office")
        };
        let _ = emitter.finish(&mut sink);
        let blocks = decode_blocks(&sink.frames);
        assert!(outcome.quality.contains(&QualityFlag::Encrypted));
        assert_eq!(
            metadata(&blocks, "office.encryption.version"),
            Some("agile")
        );
        assert_eq!(metadata(&blocks, "office.encryption.cipher"), Some("AES"));
        assert_eq!(metadata(&blocks, "office.encryption.hash"), Some("SHA512"));
        assert_eq!(metadata(&blocks, "office.encryption.key_bits"), Some("256"));
        assert!(is_encrypted_office_streams(&[
            "EncryptionInfo",
            "EncryptedPackage"
        ]));
        assert!(!is_encrypted_office_streams(&["WordDocument"]));
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_malformed_identify_input_does_not_panic() {
        for input in [
            &b"\x03\xD9\xA2\x9A"[..],
            &b"\x03\xD9\xA2\x9A\x67\xFB\x4B\xB5\x00\x00\x04\x00\x02\xFF\xFF\xFF\xFF"[..],
            &b"-----BEGIN PGP MESSAGE-----\nnot base64!!!\n-----END PGP MESSAGE-----\n"[..],
            &b"-----BEGIN PGP MESSAGE-----\nAAA\n"[..],
            &[0xC3u8, 0xFF][..],
            &[0u8; 4][..],
        ] {
            let _ = run(input, None);
            let _ = run(input, Some(TextEncoding::Utf8));
        }
    }
}
