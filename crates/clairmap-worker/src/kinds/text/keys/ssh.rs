//! `clairmap.keys` 的 SSH 部分（ADR-0036 D66 第 4 点）：OpenSSH 私钥（`-----BEGIN OPENSSH PRIVATE KEY-----`）、
//! PuTTY ppk、`known_hosts`、`authorized_keys` 与 `.pub` 公钥。
//!
//! 指纹一律是 `SHA256:<base64 无填充>`（对 SSH 公钥 blob 求 SHA-256，与 `ssh-keygen -l` 一致）；不算 MD5、SHA-1。
//! OpenSSH 私钥的加密（`ciphername`）与 ppk 的 `Encryption` 只标记，不解密；未加密的私钥只取公钥长度、指纹与注释，
//! **不单独提取私钥材料**（原文已在 `clairmap.keys` 的 PEM 原文块里保留，切片 8 在原文上识别私钥）。

use clairmap_contracts::ir::{Locator, QualityFlag};

use super::der::integer_bits;
use super::{Acc, Lines, base64_decode, emit_key_value, emit_metadata, sha256_ssh};
use crate::frame::{ConnError, IrSink};
use crate::kinds::text::blocks::{BlockEmitter, BlockNo};

/// 授权密钥的选项名（判断第一个词是主机名还是选项）。
const OPTION_NAMES: &[&str] = &[
    "agent-forwarding",
    "cert-authority",
    "command",
    "environment",
    "expiry-time",
    "from",
    "no-agent-forwarding",
    "no-port-forwarding",
    "no-pty",
    "no-user-rc",
    "no-x11-forwarding",
    "permitlisten",
    "permitopen",
    "port-forwarding",
    "principals",
    "pty",
    "restrict",
    "tunnel",
    "user-rc",
    "verify-required",
    "no-verify-required",
    "x11-forwarding",
];

/// 认识的 SSH 公钥类型。
const KEY_TYPES: &[&str] = &[
    "ssh-rsa",
    "rsa-sha2-256",
    "rsa-sha2-512",
    "ssh-dss",
    "ssh-ed25519",
    "ssh-ed448",
    "ecdsa-sha2-nistp256",
    "ecdsa-sha2-nistp384",
    "ecdsa-sha2-nistp521",
    "sk-ssh-ed25519@openssh.com",
    "sk-ecdsa-sha2-nistp256@openssh.com",
];

/// 最多处理的公钥行数（防止构造出几百万行）。
const MAX_LINES: usize = 1_000_000;

/// ppk 的 Public-Lines / Private-Lines 声明的行数上限。
const MAX_PPK_LINES: usize = 1_000_000;

/// OpenSSH 私钥里最多处理的公钥数。
const MAX_KEYS: u32 = 64;

fn is_key_type(token: &str) -> bool {
    KEY_TYPES.contains(&token)
}

/// 第一个词是不是授权密钥的选项（`no-pty`、`command="…"`、`from="…"`）。
fn is_option(token: &str) -> bool {
    token
        .split(',')
        .filter(|part| !part.is_empty())
        .all(|part| {
            let name = part.split('=').next().unwrap_or(part).trim();
            OPTION_NAMES.contains(&name)
        })
}

/// 文本里像不像 SSH 公钥行 / known_hosts（`dispatch` 的内容特征用）。
pub(crate) fn looks_like_public_lines(text: &str) -> bool {
    let lines = Lines::new(text);
    for index in 0..lines.count().min(64) {
        let line = lines.line(index).trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(LineParse::Key(_)) = parse_line(line) {
            return true;
        }
    }
    false
}

/// 解析文本里的 SSH 公钥行。至少认出一行时返回 `true`（调用方不再按普通文本处理）。
pub(crate) fn parse_public_lines<Sink: IrSink>(
    text: &str,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<bool, ConnError> {
    let lines = Lines::new(text);
    let count = lines.count().min(MAX_LINES);
    let mut recognized = false;
    let mut known_index = 0u32;
    let mut authorized_index = 0u32;
    for index in 0..count {
        let line = lines.line(index).trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // 已知的 host 行格式之外的一律跳过；解析失败的密钥行标 partial_failure
        let parsed = parse_line(line);
        let Some(parsed) = parsed else {
            continue;
        };
        let (line_start, line_end) = lines.range(index);
        let locator = lines.locator(line_start, line_end);
        match parsed {
            LineParse::Bad(candidate) => {
                if candidate {
                    recognized = true;
                    acc.flag(QualityFlag::PartialFailure);
                }
            }
            LineParse::Key(key) => {
                recognized = true;
                if let Some(hosts) = key.hosts {
                    let prefix = format!("known_hosts[{known_index}]");
                    known_index = known_index.saturating_add(1);
                    emit_key_value(
                        emitter,
                        sink,
                        format!("{prefix}.hosts"),
                        hosts,
                        locator.clone(),
                        None,
                        acc,
                    )?;
                    emit_key_value(
                        emitter,
                        sink,
                        format!("{prefix}.hosts_hashed"),
                        (hosts.starts_with("|1|")).to_string(),
                        locator.clone(),
                        None,
                        acc,
                    )?;
                    if let Some(marker) = key.marker {
                        emit_key_value(
                            emitter,
                            sink,
                            format!("{prefix}.marker"),
                            marker,
                            locator.clone(),
                            None,
                            acc,
                        )?;
                    }
                    emit_key_value(
                        emitter,
                        sink,
                        format!("{prefix}.type"),
                        key.key_type,
                        locator.clone(),
                        None,
                        acc,
                    )?;
                    emit_key_value(
                        emitter,
                        sink,
                        format!("{prefix}.fingerprint"),
                        sha256_ssh(&key.blob),
                        locator.clone(),
                        None,
                        acc,
                    )?;
                    if let Some(bits) = blob_bits(&key.blob) {
                        emit_key_value(
                            emitter,
                            sink,
                            format!("{prefix}.bits"),
                            bits.to_string(),
                            locator.clone(),
                            None,
                            acc,
                        )?;
                    }
                    if !key.comment.is_empty() {
                        emit_key_value(
                            emitter,
                            sink,
                            format!("{prefix}.comment"),
                            key.comment,
                            locator.clone(),
                            None,
                            acc,
                        )?;
                    }
                } else {
                    let prefix = format!("authorized_keys[{authorized_index}]");
                    authorized_index = authorized_index.saturating_add(1);
                    if let Some(options) = key.options
                        && !options.is_empty()
                    {
                        emit_key_value(
                            emitter,
                            sink,
                            format!("{prefix}.options"),
                            options,
                            locator.clone(),
                            None,
                            acc,
                        )?;
                    }
                    emit_key_value(
                        emitter,
                        sink,
                        format!("{prefix}.type"),
                        key.key_type,
                        locator.clone(),
                        None,
                        acc,
                    )?;
                    emit_key_value(
                        emitter,
                        sink,
                        format!("{prefix}.fingerprint"),
                        sha256_ssh(&key.blob),
                        locator.clone(),
                        None,
                        acc,
                    )?;
                    if let Some(bits) = blob_bits(&key.blob) {
                        emit_key_value(
                            emitter,
                            sink,
                            format!("{prefix}.bits"),
                            bits.to_string(),
                            locator.clone(),
                            None,
                            acc,
                        )?;
                    }
                    if !key.comment.is_empty() {
                        emit_key_value(
                            emitter,
                            sink,
                            format!("{prefix}.comment"),
                            key.comment,
                            locator.clone(),
                            None,
                            acc,
                        )?;
                    }
                }
            }
        }
    }
    super::flag_line_cap(&lines, acc);
    Ok(recognized)
}

/// 一行公钥文本的解析结果。
enum LineParse<'a> {
    /// 是一个密钥行；`hosts` 为 `Some` 表示 known_hosts 形态。
    Key(PublicLine<'a>),
    /// 看着像密钥行但解不出来；`true` 表示确实出现了密钥类型（值得标 partial_failure）。
    Bad(bool),
}

struct PublicLine<'a> {
    marker: Option<&'a str>,
    hosts: Option<&'a str>,
    options: Option<&'a str>,
    key_type: &'a str,
    /// 解码后的公钥 blob（自有，避免为每行泄漏内存）。
    blob: Vec<u8>,
    comment: &'a str,
}

/// 一行里最多看的空白分词数（防止“一行的几十 MB 空白”把 token 表撑大）。
const MAX_LINE_TOKENS: usize = 4096;

/// 空白分词的 token 及其在行内的字节起点。
fn tokens(line: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut start = None;
    for (index, ch) in line.char_indices() {
        if ch.is_whitespace() {
            if let Some(from) = start.take() {
                out.push((from, &line[from..index]));
            }
        } else if start.is_none() {
            start = Some(index);
        }
        if out.len() >= MAX_LINE_TOKENS {
            break;
        }
    }
    if let Some(from) = start
        && out.len() < MAX_LINE_TOKENS
    {
        out.push((from, &line[from..]));
    }
    out
}

fn parse_line(line: &str) -> Option<LineParse<'_>> {
    let toks = tokens(line);
    let type_index = toks.iter().position(|(_, token)| is_key_type(token));
    let Some(type_index) = type_index else {
        // 不是密钥行：可能是一行普通文本
        return None;
    };
    if type_index > 3 {
        return None;
    }
    let Some((blob_start, blob_token)) = toks.get(type_index + 1) else {
        return Some(LineParse::Bad(true));
    };
    // 真正的 SSH 公钥 blob 至少几十字节；短 token 是普通文字里的同名词（如日志里的 "ssh-rsa is …"）
    if blob_token.len() < 32 {
        return Some(LineParse::Bad(true));
    }
    let Some(blob) = base64_decode(blob_token) else {
        return Some(LineParse::Bad(true));
    };
    // blob 里的类型必须与行里的类型一致：排除恰好能按 base64 解开的普通文字
    if blob_key_type(&blob).as_deref() != Some(toks[type_index].1) {
        return Some(LineParse::Bad(true));
    }
    let marker = toks
        .first()
        .filter(|(_, token)| token.starts_with('@'))
        .map(|(_, token)| *token);
    let (hosts, options) = if marker.is_some() {
        if type_index >= 2 {
            (toks.get(1).map(|(_, token)| *token), None)
        } else {
            (None, None)
        }
    } else if type_index == 0 {
        (None, None)
    } else if type_index == 1 && !is_option(toks[0].1) {
        (Some(toks[0].1), None)
    } else {
        let (type_start, _) = toks[type_index];
        (None, Some(line[..type_start].trim()))
    };
    let comment = line
        .get(*blob_start + blob_token.len()..)
        .unwrap_or("")
        .trim();
    Some(LineParse::Key(PublicLine {
        marker,
        hosts,
        options,
        key_type: toks[type_index].1,
        blob,
        comment,
    }))
}

/// PuTTY ppk（`PuTTY-User-Key-File-2:` / `-3:`）。
pub(crate) fn parse_ppk<Sink: IrSink>(
    text: &str,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<(), ConnError> {
    let lines = Lines::new(text);
    let count = lines.count().min(MAX_LINES);
    let mut version: Option<String> = None;
    let mut key_type: Option<String> = None;
    let mut encryption: Option<String> = None;
    let mut comment: Option<String> = None;
    let mut public = String::new();
    let mut index = 0usize;
    while index < count {
        let line = lines.line(index).trim();
        if line.is_empty() {
            index += 1;
            continue;
        }
        if let Some((name, value)) = line.split_once(':') {
            let name = name.trim();
            let value = value.trim();
            match name {
                "Encryption" => encryption = Some(value.to_string()),
                "Comment" => comment = Some(value.to_string()),
                "Public-Lines" => {
                    let declared = value.parse::<usize>().unwrap_or(0).min(MAX_PPK_LINES);
                    for _ in 0..declared {
                        index += 1;
                        if index < count {
                            public.push_str(lines.line(index).trim());
                        }
                    }
                }
                "Private-Lines" => {
                    let declared = value.parse::<usize>().unwrap_or(0).min(MAX_PPK_LINES);
                    index = index.saturating_add(declared);
                }
                other if other.starts_with("PuTTY-User-Key-File-") => {
                    version = Some(other.trim_start_matches("PuTTY-User-Key-File-").to_string());
                    key_type = Some(value.to_string());
                }
                _ => {}
            }
        }
        index += 1;
    }
    let locator = lines.locator(0, text.len());
    if let Some(version) = version {
        emit_metadata(
            emitter,
            sink,
            "ppk.version",
            version,
            locator.clone(),
            None,
            acc,
        )?;
    }
    emit_metadata(
        emitter,
        sink,
        "private_key.type",
        key_type.clone().unwrap_or_else(|| "unknown".to_string()),
        locator.clone(),
        None,
        acc,
    )?;
    let cipher = encryption.unwrap_or_else(|| "none".to_string());
    let encrypted = !cipher.eq_ignore_ascii_case("none");
    emit_metadata(
        emitter,
        sink,
        "private_key.encryption",
        cipher,
        locator.clone(),
        None,
        acc,
    )?;
    emit_metadata(
        emitter,
        sink,
        "private_key.encrypted",
        encrypted.to_string(),
        locator.clone(),
        None,
        acc,
    )?;
    if let Some(comment) = comment
        && !comment.is_empty()
    {
        emit_metadata(
            emitter,
            sink,
            "private_key.comment",
            comment,
            locator.clone(),
            None,
            acc,
        )?;
    }
    if let Some(blob) = base64_decode(&public) {
        emit_metadata(
            emitter,
            sink,
            "private_key.public_key_fingerprint",
            sha256_ssh(&blob),
            locator.clone(),
            None,
            acc,
        )?;
        if let Some(bits) = blob_bits(&blob) {
            emit_metadata(
                emitter,
                sink,
                "private_key.bits",
                bits.to_string(),
                locator.clone(),
                None,
                acc,
            )?;
        }
    } else {
        acc.flag(QualityFlag::PartialFailure);
    }
    if encrypted {
        acc.flag(QualityFlag::Encrypted);
    }
    super::flag_line_cap(&lines, acc);
    Ok(())
}

/// OpenSSH 私钥（PEM 标签 `OPENSSH PRIVATE KEY` 的 base64 解开之后）。
pub(crate) fn parse_openssh_key<Sink: IrSink>(
    data: &[u8],
    locator: Locator,
    parent: Option<BlockNo>,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<(), ConnError> {
    const MAGIC: &[u8] = b"openssh-key-v1\0";
    if !data.starts_with(MAGIC) {
        emit_metadata(
            emitter,
            sink,
            "private_key.type",
            "openssh",
            locator.clone(),
            parent,
            acc,
        )?;
        emit_metadata(
            emitter,
            sink,
            "private_key.parse_error",
            "openssh-key-v1 魔数不符",
            locator.clone(),
            parent,
            acc,
        )?;
        acc.flag(QualityFlag::PartialFailure);
        return Ok(());
    }
    let mut wire = Wire {
        data,
        offset: MAGIC.len(),
    };
    let (Some(cipher), Some(kdf), Some(_kdf_options), Some(nkeys)) =
        (wire.string(), wire.string(), wire.string(), wire.u32())
    else {
        acc.flag(QualityFlag::PartialFailure);
        return Ok(());
    };
    let cipher = String::from_utf8_lossy(cipher).into_owned();
    let kdf = String::from_utf8_lossy(kdf).into_owned();
    let encrypted = !cipher.eq_ignore_ascii_case("none");
    let mut publics: Vec<Vec<u8>> = Vec::new();
    for _ in 0..nkeys.min(MAX_KEYS) {
        let Some(blob) = wire.string() else {
            acc.flag(QualityFlag::PartialFailure);
            break;
        };
        publics.push(blob.to_vec());
    }
    let private_section = wire.string();
    let single = publics.len() == 1;
    for (index, blob) in publics.iter().enumerate() {
        let prefix = if single {
            "private_key".to_string()
        } else {
            format!("private_key[{index}]")
        };
        emit_metadata(
            emitter,
            sink,
            format!("{prefix}.type"),
            blob_key_type(blob).as_deref().unwrap_or("unknown"),
            locator.clone(),
            parent,
            acc,
        )?;
        emit_metadata(
            emitter,
            sink,
            format!("{prefix}.encryption"),
            cipher.clone(),
            locator.clone(),
            parent,
            acc,
        )?;
        emit_metadata(
            emitter,
            sink,
            format!("{prefix}.kdf"),
            kdf.clone(),
            locator.clone(),
            parent,
            acc,
        )?;
        emit_metadata(
            emitter,
            sink,
            format!("{prefix}.encrypted"),
            encrypted.to_string(),
            locator.clone(),
            parent,
            acc,
        )?;
        emit_metadata(
            emitter,
            sink,
            format!("{prefix}.public_key_fingerprint"),
            sha256_ssh(blob),
            locator.clone(),
            parent,
            acc,
        )?;
        if let Some(bits) = blob_bits(blob) {
            emit_metadata(
                emitter,
                sink,
                format!("{prefix}.bits"),
                bits.to_string(),
                locator.clone(),
                parent,
                acc,
            )?;
        }
    }
    if !encrypted && let Some(private) = private_section {
        parse_private_section(private, single, locator.clone(), parent, emitter, sink, acc)?;
    }
    if encrypted {
        acc.flag(QualityFlag::Encrypted);
    }
    Ok(())
}

/// 未加密的 OpenSSH 私钥区：校验两个 checkint，取每个私钥的注释。
fn parse_private_section<Sink: IrSink>(
    private: &[u8],
    single: bool,
    locator: Locator,
    parent: Option<BlockNo>,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<(), ConnError> {
    let mut wire = Wire {
        data: private,
        offset: 0,
    };
    let (Some(check1), Some(check2)) = (wire.u32(), wire.u32()) else {
        acc.flag(QualityFlag::PartialFailure);
        return Ok(());
    };
    if check1 != check2 {
        acc.flag(QualityFlag::PartialFailure);
    }
    let mut index = 0usize;
    while let Some(kind) = wire.string() {
        let kind = String::from_utf8_lossy(kind).into_owned();
        let Some(comment) = private_comment(&kind, &mut wire) else {
            break;
        };
        let prefix = if single {
            "private_key".to_string()
        } else {
            format!("private_key[{index}]")
        };
        if !comment.is_empty() {
            emit_metadata(
                emitter,
                sink,
                format!("{prefix}.comment"),
                comment,
                locator.clone(),
                parent,
                acc,
            )?;
        }
        index = index.saturating_add(1);
        if index >= MAX_KEYS as usize {
            break;
        }
    }
    Ok(())
}

/// 按私钥类型吃掉密钥材料，返回注释。
fn private_comment<'a>(kind: &str, wire: &mut Wire<'a>) -> Option<String> {
    match kind {
        "ssh-ed25519" | "sk-ssh-ed25519@openssh.com" => {
            let _public = wire.string()?;
            let _private = wire.string()?;
        }
        "ssh-rsa" | "rsa-sha2-256" | "rsa-sha2-512" => {
            for _ in 0..6 {
                let _mpint = wire.mpint()?;
            }
        }
        "ssh-dss" => {
            for _ in 0..5 {
                let _mpint = wire.mpint()?;
            }
        }
        kind if kind.starts_with("ecdsa-sha2-") => {
            let _curve = wire.string()?;
            let _point = wire.string()?;
            let _scalar = wire.mpint()?;
        }
        _ => return None,
    }
    Some(String::from_utf8_lossy(wire.string()?).into_owned())
}

/// SSH 公钥 blob 的类型名。
fn blob_key_type(blob: &[u8]) -> Option<String> {
    let mut wire = Wire {
        data: blob,
        offset: 0,
    };
    Some(String::from_utf8_lossy(wire.string()?).into_owned())
}

/// SSH 公钥 blob 的位数。
fn blob_bits(blob: &[u8]) -> Option<usize> {
    let mut wire = Wire {
        data: blob,
        offset: 0,
    };
    let kind = String::from_utf8_lossy(wire.string()?).into_owned();
    match kind.as_str() {
        "ssh-rsa" | "rsa-sha2-256" | "rsa-sha2-512" => {
            let _exponent = wire.mpint()?;
            let modulus = wire.mpint()?;
            let bits = integer_bits(modulus);
            (bits > 0).then_some(bits)
        }
        "ssh-dss" => {
            let prime = wire.mpint()?;
            let bits = integer_bits(prime);
            (bits > 0).then_some(bits)
        }
        "ssh-ed25519" | "sk-ssh-ed25519@openssh.com" => Some(256),
        "ssh-ed448" => Some(456),
        kind if kind.starts_with("ecdsa-sha2-") => {
            let curve = wire.string()?;
            match curve {
                b"nistp256" => Some(256),
                b"nistp384" => Some(384),
                b"nistp521" => Some(521),
                _ => None,
            }
        }
        _ => None,
    }
}

/// SSH 线格式的读取器：`string` 是 4 字节大端长度加内容，`mpint` 同 `string`。
struct Wire<'a> {
    data: &'a [u8],
    offset: usize,
}

impl<'a> Wire<'a> {
    fn u32(&mut self) -> Option<u32> {
        let end = self.offset.checked_add(4)?;
        let bytes = self.data.get(self.offset..end)?;
        self.offset = end;
        Some(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn string(&mut self) -> Option<&'a [u8]> {
        let len = usize::try_from(self.u32()?).ok()?;
        let end = self.offset.checked_add(len)?;
        let bytes = self.data.get(self.offset..end)?;
        self.offset = end;
        Some(bytes)
    }

    fn mpint(&mut self) -> Option<&'a [u8]> {
        self.string()
    }
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::ir::{BlockKind, TextEncoding};
    use clairmap_contracts::worker::WireBlock;

    use super::*;
    use crate::emit::IrEmitter;
    use crate::emit::tests::{MemorySink, decode_blocks};

    fn ssh_string(bytes: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&u32::try_from(bytes.len()).expect("短字符串").to_be_bytes());
        out.extend_from_slice(bytes);
        out
    }

    fn ssh_u32(value: u32) -> Vec<u8> {
        value.to_be_bytes().to_vec()
    }

    /// Ed25519 的公钥 blob（测试用固定字节）。
    fn ed25519_blob() -> Vec<u8> {
        let mut blob = ssh_string(b"ssh-ed25519");
        blob.extend(ssh_string(&[7u8; 32]));
        blob
    }

    /// RSA 的公钥 blob：e=65537、256 字节模数。
    fn rsa_blob() -> Vec<u8> {
        let mut modulus = vec![0xC1u8];
        for i in 0..255u16 {
            modulus.push(u8::try_from((u32::from(i) * 31 + 5) % 251).expect("字节"));
        }
        let mut blob = ssh_string(b"ssh-rsa");
        blob.extend(ssh_string(&[0x01, 0x00, 0x01]));
        blob.extend(ssh_string(&modulus));
        blob
    }

    fn b64(bytes: &[u8]) -> String {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD.encode(bytes)
    }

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
            crate::kinds::text::keys::parse(&mut source, encoding, &mut blocks, &mut sink, &task)
                .expect("parse")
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

    fn value<'a>(blocks: &'a [WireBlock], key: &str) -> Option<&'a str> {
        blocks.iter().find_map(|block| match &block.kind {
            BlockKind::KeyValue { key: field } if field == key => Some(block.text.as_str()),
            _ => None,
        })
    }

    fn metadata<'a>(blocks: &'a [WireBlock], name: &str) -> Option<&'a str> {
        blocks.iter().find_map(|block| match &block.kind {
            BlockKind::Metadata { name: field } if field == name => Some(block.text.as_str()),
            _ => None,
        })
    }

    #[test]
    fn prs_003_known_hosts_lines_report_hosts_type_and_fingerprint() {
        let text = format!(
            "# 测试 known_hosts\n\
             host1.example,192.0.2.5 ssh-ed25519 {} comment one\n\
             |1|YWJjZA==|ZGVmZw== ssh-rsa {}\n",
            b64(&ed25519_blob()),
            b64(&rsa_blob())
        );
        let (blocks, acc) = run(text.as_bytes(), Some(TextEncoding::Utf8));
        assert!(!acc.quality.contains(&QualityFlag::PartialFailure));
        assert_eq!(
            value(&blocks, "known_hosts[0].hosts"),
            Some("host1.example,192.0.2.5")
        );
        assert_eq!(value(&blocks, "known_hosts[0].hosts_hashed"), Some("false"));
        assert_eq!(value(&blocks, "known_hosts[0].type"), Some("ssh-ed25519"));
        assert_eq!(
            value(&blocks, "known_hosts[0].comment"),
            Some("comment one")
        );
        assert!(
            value(&blocks, "known_hosts[0].fingerprint")
                .is_some_and(|value| value.starts_with("SHA256:"))
        );
        assert_eq!(value(&blocks, "known_hosts[1].hosts_hashed"), Some("true"));
        assert_eq!(value(&blocks, "known_hosts[1].bits"), Some("2048"));
    }

    #[test]
    fn prs_003_authorized_keys_options_type_and_comment() {
        let text = format!(
            "no-pty,command=\"uptime\" ssh-ed25519 {} ops@example\n\
             ssh-rsa {} rsa-key\n",
            b64(&ed25519_blob()),
            b64(&rsa_blob())
        );
        let (blocks, acc) = run(text.as_bytes(), Some(TextEncoding::Utf8));
        assert!(!acc.quality.contains(&QualityFlag::PartialFailure));
        assert_eq!(
            value(&blocks, "authorized_keys[0].options"),
            Some("no-pty,command=\"uptime\"")
        );
        assert_eq!(
            value(&blocks, "authorized_keys[0].type"),
            Some("ssh-ed25519")
        );
        assert_eq!(
            value(&blocks, "authorized_keys[0].comment"),
            Some("ops@example")
        );
        assert_eq!(
            value(&blocks, "authorized_keys[1].comment"),
            Some("rsa-key")
        );
        assert_eq!(value(&blocks, "authorized_keys[1].bits"), Some("2048"));
    }

    #[test]
    fn prs_007_ppk_reports_encryption_comment_and_fingerprint() {
        let blob = rsa_blob();
        let text = format!(
            "PuTTY-User-Key-File-2: ssh-rsa\n\
             Encryption: aes256-cbc\n\
             Comment: deployment key\n\
             Public-Lines: 1\n{}\n\
             Private-Lines: 1\nAAAA\n\
             Private-MAC: 00\n",
            b64(&blob)
        );
        let (blocks, acc) = run(text.as_bytes(), Some(TextEncoding::Utf8));
        assert!(acc.quality.contains(&QualityFlag::Encrypted));
        assert_eq!(metadata(&blocks, "ppk.version"), Some("2"));
        assert_eq!(metadata(&blocks, "private_key.type"), Some("ssh-rsa"));
        assert_eq!(
            metadata(&blocks, "private_key.encryption"),
            Some("aes256-cbc")
        );
        assert_eq!(metadata(&blocks, "private_key.encrypted"), Some("true"));
        assert_eq!(
            metadata(&blocks, "private_key.comment"),
            Some("deployment key")
        );
        assert!(
            metadata(&blocks, "private_key.public_key_fingerprint")
                .is_some_and(|value| value.starts_with("SHA256:"))
        );
        assert_eq!(metadata(&blocks, "private_key.bits"), Some("2048"));
    }

    #[test]
    fn prs_003_openssh_key_without_encryption_reports_comment() {
        let blob = ed25519_blob();
        let mut private = Vec::new();
        private.extend(ssh_u32(0x1234_5678));
        private.extend(ssh_u32(0x1234_5678));
        private.extend(ssh_string(b"ssh-ed25519"));
        private.extend(ssh_string(&[9u8; 32]));
        private.extend(ssh_string(&[8u8; 64]));
        private.extend(ssh_string("test@host".as_bytes()));
        let mut data = b"openssh-key-v1\0".to_vec();
        data.extend(ssh_string(b"none"));
        data.extend(ssh_string(b"none"));
        data.extend(ssh_string(&[]));
        data.extend(ssh_u32(1));
        data.extend(ssh_string(&blob));
        data.extend(ssh_string(&private));
        let text = format!(
            "-----BEGIN OPENSSH PRIVATE KEY-----\n{}\n-----END OPENSSH PRIVATE KEY-----\n",
            b64(&data)
        );
        let (blocks, acc) = run(text.as_bytes(), Some(TextEncoding::Utf8));
        assert!(!acc.quality.contains(&QualityFlag::Encrypted));
        assert_eq!(metadata(&blocks, "private_key.type"), Some("ssh-ed25519"));
        assert_eq!(metadata(&blocks, "private_key.encrypted"), Some("false"));
        assert_eq!(metadata(&blocks, "private_key.comment"), Some("test@host"));
        assert_eq!(metadata(&blocks, "private_key.bits"), Some("256"));
    }

    #[test]
    fn prs_007_malformed_ssh_input_does_not_panic() {
        for input in [
            &b"ssh-rsa !!!\n"[..],
            &b"|1|x|y ssh-rsa\n"[..],
            &b"PuTTY-User-Key-File-3: ssh-rsa\nPublic-Lines: 999999999\n"[..],
            &b"-----BEGIN OPENSSH PRIVATE KEY-----\nAAAA\n-----END OPENSSH PRIVATE KEY-----\n"[..],
        ] {
            let _ = run(input, Some(TextEncoding::Utf8));
        }
    }
}
