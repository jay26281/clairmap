//! 凭据与密钥类规范值：credential、private_key、public_key、access_key、
//! connection_string、password_hash、certificate。

use sha2::{Digest, Sha256};

use super::CanonError;
use super::util::{
    decode_base64_loose, encode_base64_no_pad, fold, has_space_or_control, hex_lower,
    trim_ascii_ws, trim_unicode_ws,
};

// ---------------------------------------------------------------------------------------------
// 口令、令牌与访问密钥
// ---------------------------------------------------------------------------------------------

/// 口令、令牌与其他静态秘密：原值，只去首尾空白、外层引号、Bearer 前缀（ontology.md 2.2）。
pub(crate) fn canonical_credential(text: &str) -> Result<String, CanonError> {
    let mut value = trim_unicode_ws(text);
    // 空白、引号与 Bearer 可以交替出现（如 `"Bearer x"`），最多剥四层。
    for _ in 0..4 {
        let next = trim_unicode_ws(strip_outer_quotes(trim_unicode_ws(strip_bearer(value))));
        if next == value {
            break;
        }
        value = next;
    }
    if value.is_empty() || value.contains('\0') {
        return Err(CanonError::Invalid);
    }
    Ok(value.to_string())
}

fn strip_bearer(text: &str) -> &str {
    if text.len() > 7
        && text.is_char_boundary(6)
        && text[..6].eq_ignore_ascii_case("bearer")
        && text.as_bytes()[6].is_ascii_whitespace()
    {
        text[6..].trim_start()
    } else {
        text
    }
}

fn strip_outer_quotes(text: &str) -> &str {
    let bytes = text.as_bytes();
    if bytes.len() >= 2 {
        let first = bytes[0];
        let last = bytes[bytes.len() - 1];
        if (first == b'"' || first == b'\'') && first == last {
            return &text[1..text.len() - 1];
        }
    }
    text
}

/// 访问密钥：AccessKey ID 或 API Key 原值（ontology.md 2.2 的 access_key 行）。
/// 只去首尾空白；内部空白与非打印字符拒绝。
pub(crate) fn canonical_access_key(text: &str) -> Result<String, CanonError> {
    let folded = fold(trim_ascii_ws(text));
    if folded.is_empty() || folded.len() > 512 || has_space_or_control(&folded) {
        return Err(CanonError::Invalid);
    }
    Ok(folded)
}

/// 连接串：原值，只去首尾空白（ontology.md 2.2 的 connection_string 行）。
pub(crate) fn canonical_connection_string(text: &str) -> Result<String, CanonError> {
    let value = trim_unicode_ws(text);
    if value.is_empty() || value.contains('\0') {
        return Err(CanonError::Invalid);
    }
    Ok(value.to_string())
}

/// 口令哈希：十六进制转小写；`$` 前缀类原值（ontology.md 2.2 的 password_hash 行）。
pub(crate) fn canonical_password_hash(text: &str) -> Result<String, CanonError> {
    let value = trim_ascii_ws(text);
    // FortiOS 的 ENC 是配置语法的一部分，规范值只留带 SH2 或 AK1 前缀的摘要。
    let value = value
        .split_once([' ', '\t'])
        .filter(|(prefix, _)| prefix.eq_ignore_ascii_case("ENC"))
        .map(|(_, hash)| trim_ascii_ws(hash))
        .filter(|hash| {
            matches!(
                (hash.get(..3), hash.len()),
                (Some("SH2"), 63) | (Some("AK1"), 47)
            )
        })
        .unwrap_or(value);
    if value.is_empty() || value.len() > 4096 || has_space_or_control(value) {
        return Err(CanonError::Invalid);
    }
    if value.starts_with('$') {
        return Ok(value.to_string());
    }
    if let Some(lower) = hex_lower(value) {
        return Ok(lower);
    }
    // 带算法前缀的十六进制摘要（`sha256:<hex>`）同样把十六进制部分转小写。
    if let Some((prefix, rest)) = value.split_once(':') {
        let prefix_lower = prefix.to_ascii_lowercase();
        if matches!(
            prefix_lower.as_str(),
            "md5" | "sha1" | "sha256" | "sha512" | "ntlm" | "sm3"
        ) && let Some(rest) = hex_lower(rest)
        {
            return Ok(format!("{prefix_lower}:{rest}"));
        }
    }
    Ok(value.to_string())
}

// ---------------------------------------------------------------------------------------------
// 密钥与证书
// ---------------------------------------------------------------------------------------------

/// 私钥：公钥指纹（ontology.md 2.2 的 private_key 行）。ASN.1 与 OpenSSH 私钥结构不在核心里解析，
/// 只用 worker 在解析时算好的指纹；没有指纹时返回 [`CanonError::NeedsWorker`]。
pub(crate) fn canonical_private_key(fingerprint: Option<&str>) -> Result<String, CanonError> {
    match fingerprint {
        Some(fingerprint) => normalize_fingerprint(fingerprint, KeyKind::Private),
        None => Err(CanonError::NeedsWorker),
    }
}

/// 公钥：同私钥的指纹公式；SSH 单行公钥在这里 base64 解码后算 `SHA256:<base64 无填充>`
/// （ontology.md 2.2 的 public_key 行）。PEM 形态需要 ASN.1，只用 worker 指纹。
pub(crate) fn canonical_public_key(
    raw: &str,
    fingerprint: Option<&str>,
) -> Result<String, CanonError> {
    if let Some(fingerprint) = fingerprint {
        return normalize_fingerprint(fingerprint, KeyKind::Public);
    }
    let text = trim_ascii_ws(raw);
    if text.starts_with("-----BEGIN") {
        return Err(CanonError::NeedsWorker);
    }
    // 仅见指纹文本（`SHA256:…`、`md5:…`，或裸的 64 位 SHA-256 十六进制）时直接归一。
    if let Some((prefix, _)) = text.split_once(':')
        && matches!(
            prefix.to_ascii_lowercase().as_str(),
            "sha256" | "spki" | "md5" | "blob"
        )
    {
        return normalize_fingerprint(text, KeyKind::Public);
    }
    if text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return normalize_fingerprint(text, KeyKind::Public);
    }
    if let Some(fingerprint) = ssh_public_key_fingerprint(text)? {
        return Ok(fingerprint);
    }
    Err(CanonError::Invalid)
}

/// SSH 单行公钥（`ssh-ed25519 AAAA… comment`）的指纹；不是这种形态时返回 `None`。
fn ssh_public_key_fingerprint(text: &str) -> Result<Option<String>, CanonError> {
    let mut parts = text.split_whitespace();
    let (Some(key_type), Some(blob64)) = (parts.next(), parts.next()) else {
        return Ok(None);
    };
    let is_ssh_type = key_type.starts_with("ssh-")
        || key_type.starts_with("ecdsa-")
        || key_type.starts_with("sk-");
    if !is_ssh_type {
        return Ok(None);
    }
    let blob = decode_base64_loose(blob64).ok_or(CanonError::Invalid)?;
    if blob.is_empty() {
        return Err(CanonError::Invalid);
    }
    let digest = Sha256::digest(&blob);
    Ok(Some(format!("SHA256:{}", encode_base64_no_pad(&digest))))
}

/// 证书：`sha256:<DER 的 SHA-256>`；PEM 在这里 base64 解码后计算；仅见旧摘要时 `sha1:` 或 `md5:`。
/// 不做任何 ASN.1 解析（ADR-0039 D91 第 2 点）。DER 以外的输入（不是证书的 PEM、裸值）返回
/// [`CanonError::Invalid`]。
pub(crate) fn canonical_certificate(
    raw: &str,
    fingerprint: Option<&str>,
) -> Result<String, CanonError> {
    if let Some(fingerprint) = fingerprint {
        return normalize_fingerprint(fingerprint, KeyKind::Certificate);
    }
    let text = trim_ascii_ws(raw);
    if text.starts_with("-----BEGIN") {
        let body = pem_body(text)?;
        let der = decode_base64_loose(&body).ok_or(CanonError::Invalid)?;
        if der.is_empty() {
            return Err(CanonError::Invalid);
        }
        let digest = Sha256::digest(&der);
        return Ok(format!("sha256:{}", lower_hex_bytes(&digest)));
    }
    if let Some((prefix, _)) = text.split_once(':')
        && matches!(
            prefix.to_ascii_lowercase().as_str(),
            "sha256" | "sha1" | "md5"
        )
    {
        return normalize_fingerprint(text, KeyKind::Certificate);
    }
    if text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return normalize_fingerprint(text, KeyKind::Certificate);
    }
    Err(CanonError::Invalid)
}

/// 取出 PEM 正文（第一个 `-----BEGIN …-----` 与对应 `-----END …-----` 之间）。
fn pem_body(text: &str) -> Result<String, CanonError> {
    let begin = text.find("-----BEGIN ").ok_or(CanonError::Invalid)?;
    let after_begin = &text[begin + "-----BEGIN ".len()..];
    let label_end = after_begin.find("-----").ok_or(CanonError::Invalid)?;
    let label = &after_begin[..label_end];
    if !label.contains("CERTIFICATE") || label.contains("REQUEST") {
        return Err(CanonError::Invalid);
    }
    let body_start = begin + "-----BEGIN ".len() + label_end + "-----".len();
    let rest = &text[body_start..];
    let end = rest.find("-----END ").ok_or(CanonError::Invalid)?;
    Ok(rest[..end].to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyKind {
    Private,
    Public,
    Certificate,
}

/// 归一 worker 指纹。
///
/// worker 的消息格式约定（`kinds/text/keys.rs`）：SSH 公钥与私钥指纹是 `SHA256:<base64 无填充>`，
/// PEM / SPKI 公钥与证书的 `sha256_fingerprint` 是裸的 64 位十六进制。这里按类型统一：
/// 私钥与公钥的 SHA-256 写成 `SHA256:<base64>`（ontology.md 2.2），证书写成 `sha256:<hex>`。
/// 也接受 `spki:<hex>`、`blob:<hex>`、`md5:<hex>`、`sha1:<hex>`。
fn normalize_fingerprint(fingerprint: &str, kind: KeyKind) -> Result<String, CanonError> {
    let fingerprint = trim_ascii_ws(fingerprint);
    let (algorithm, value) = match fingerprint.split_once(':') {
        Some((algorithm, value)) => (algorithm.to_ascii_lowercase(), value),
        // 裸的 64 位十六进制就是 SHA-256。
        None => ("sha256".to_string(), fingerprint),
    };
    match algorithm.as_str() {
        "sha256" => {
            let digest = parse_sha256_digest(value)?;
            Ok(match kind {
                KeyKind::Certificate => format!("sha256:{}", lower_hex_bytes(&digest)),
                _ => format!("SHA256:{}", encode_base64_no_pad(&digest)),
            })
        }
        "spki" if kind != KeyKind::Certificate => Ok(format!(
            "spki:{}",
            hex_lower(value).ok_or(CanonError::Invalid)?
        )),
        "blob" if kind == KeyKind::Private => Ok(format!(
            "blob:{}",
            hex_lower(value).ok_or(CanonError::Invalid)?
        )),
        "md5" if kind != KeyKind::Private => {
            let value = hex_lower(value).ok_or(CanonError::Invalid)?;
            if value.len() != 32 {
                return Err(CanonError::Invalid);
            }
            Ok(format!("md5:{value}"))
        }
        "sha1" if kind == KeyKind::Certificate => {
            let value = hex_lower(value).ok_or(CanonError::Invalid)?;
            if value.len() != 40 {
                return Err(CanonError::Invalid);
            }
            Ok(format!("sha1:{value}"))
        }
        _ => Err(CanonError::Invalid),
    }
}

/// 32 字节的 SHA-256 摘要：64 位十六进制或 32 字节的 base64（无填充或有填充）。
fn parse_sha256_digest(value: &str) -> Result<[u8; 32], CanonError> {
    if value.len() == 64
        && let Some(bytes) = decode_hex(value)
    {
        let mut digest = [0u8; 32];
        digest.copy_from_slice(&bytes);
        return Ok(digest);
    }
    let bytes = decode_base64_loose(value).ok_or(CanonError::Invalid)?;
    if bytes.len() != 32 {
        return Err(CanonError::Invalid);
    }
    let mut digest = [0u8; 32];
    digest.copy_from_slice(&bytes);
    Ok(digest)
}

fn decode_hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() / 2);
    let (pairs, _) = text.as_bytes().as_chunks::<2>();
    for pair in pairs {
        let high = (pair[0] as char).to_digit(16)?;
        let low = (pair[1] as char).to_digit(16)?;
        out.push(u8::try_from(high * 16 + low).ok()?);
    }
    Some(out)
}

fn lower_hex_bytes(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(b"0123456789abcdef"[usize::from(byte >> 4)]));
        out.push(char::from(b"0123456789abcdef"[usize::from(byte & 0x0F)]));
    }
    out
}
