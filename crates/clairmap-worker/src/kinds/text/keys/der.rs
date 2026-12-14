//! `clairmap.keys` 的 DER / ASN.1 部分：X.509 证书、CSR、CRL、PKCS#8 / PKCS#1 / SEC1 私钥、公钥、PKCS#12
//! （ADR-0036 D66 第 4 点）。
//!
//! 自己写的 DER 读取器只做定长（DER）解析：标签、长度、内容逐个走，长度超过输入即失败，不递归（PKCS#12 的
//! SafeBag 嵌套用显式的深度参数，上限两层）。证书本身交给 `x509-parser`（纯 Rust，默认特性不验签）。
//!
//! PKCS#12 不带口令能读到的部分：`authSafe` 为 `id-data` 时的明文 SafeContents（明文证书、极少数明文私钥），
//! 以及每个 SafeBag 的 `friendlyName` / `localKeyId`；`id-encryptedData` 与 `pkcs8ShroudedKeyBag` 只标记
//! `encrypted`，**不尝试解密**。

use clairmap_contracts::ir::{Locator, QualityFlag};

use super::{
    Acc, emit_certificate, emit_certificate_request, emit_crl, emit_key_desc, emit_metadata,
    emit_public_key, hex, sha256_hex,
};
use crate::frame::{ConnError, IrSink};
use crate::kinds::text::blocks::BlockEmitter;

/// 一个 DER 元素：类别（0 通用、1 应用、2 上下文、3 私有）、构造位、标签号、内容与完整字节。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Tlv<'a> {
    pub(crate) class: u8,
    pub(crate) constructed: bool,
    pub(crate) number: u32,
    /// 内容（不含标签与长度）。
    pub(crate) content: &'a [u8],
    /// 完整编码（含标签与长度）。
    pub(crate) raw: &'a [u8],
}

/// 解析一个定长 DER 元素；返回（元素，剩余字节）。不定长、长度超过 4 字节或超界都是 `None`。
pub(crate) fn read_tlv(input: &[u8]) -> Option<(Tlv<'_>, &[u8])> {
    let header = read_tlv_header(input)?;
    let (raw, rest) = input.split_at_checked(header.end)?;
    let tlv = Tlv {
        class: header.class,
        constructed: header.constructed,
        number: header.number,
        content: &raw[header.content_start..],
        raw,
    };
    Some((tlv, rest))
}

struct TlvHeader {
    class: u8,
    constructed: bool,
    number: u32,
    content_start: usize,
    end: usize,
}

/// 只读标签和长度，容器主体可以延伸到嗅探窗口之外。
fn read_tlv_header(input: &[u8]) -> Option<TlvHeader> {
    let first = *input.first()?;
    let class = first >> 6;
    let constructed = first & 0x20 != 0;
    let mut number = u32::from(first & 0x1F);
    let mut offset = 1usize;
    if number == 0x1F {
        number = 0;
        loop {
            let byte = *input.get(offset)?;
            offset += 1;
            number = number
                .checked_mul(128)?
                .checked_add(u32::from(byte & 0x7F))?;
            if byte & 0x80 == 0 {
                break;
            }
            if offset > 10 {
                return None;
            }
        }
    }
    let length_byte = *input.get(offset)?;
    offset += 1;
    let length = if length_byte & 0x80 == 0 {
        usize::from(length_byte)
    } else {
        let count = usize::from(length_byte & 0x7F);
        // DER 不允许不定长；长度字段超过 4 字节不认
        if count == 0 || count > 4 {
            return None;
        }
        let mut length = 0usize;
        for _ in 0..count {
            length = length
                .checked_mul(256)?
                .checked_add(usize::from(*input.get(offset)?))?;
            offset += 1;
        }
        length
    };
    Some(TlvHeader {
        class,
        constructed,
        number,
        content_start: offset,
        end: offset.checked_add(length)?,
    })
}

/// 一层的全部子元素（至多 [`MAX_CHILDREN`] 个）。
const MAX_CHILDREN: usize = 10_000;

fn children(content: &[u8]) -> Option<Vec<Tlv<'_>>> {
    let mut out = Vec::new();
    let mut rest = content;
    while !rest.is_empty() {
        let (tlv, tail) = read_tlv(rest)?;
        out.push(tlv);
        rest = tail;
        if out.len() > MAX_CHILDREN {
            return None;
        }
    }
    Some(out)
}

/// 上下文特定的构造元素 `[n] EXPLICIT`，内容恰好一个元素。
fn explicit_inner<'a>(tlv: &Tlv<'a>) -> Option<Tlv<'a>> {
    if tlv.class != 2 || !tlv.constructed {
        return None;
    }
    let (inner, rest) = read_tlv(tlv.content)?;
    rest.is_empty().then_some(inner)
}

/// INTEGER 的内容（至多 8 字节）转 `u64`。
fn integer_value(content: &[u8]) -> Option<u64> {
    if content.len() > 8 {
        return None;
    }
    let mut value = 0u64;
    for byte in content {
        value = value.checked_mul(256)?.checked_add(u64::from(*byte))?;
    }
    Some(value)
}

/// 正整数（或模数）的有效位长度：去掉前导零字节与前导零位。
pub(crate) fn integer_bits(bytes: &[u8]) -> usize {
    let mut rest = bytes;
    while let [0, tail @ ..] = rest
        && !tail.is_empty()
    {
        rest = tail;
    }
    match rest.first() {
        None => 0,
        Some(first) => {
            let leading = first.leading_zeros() as usize;
            rest.len().saturating_mul(8).saturating_sub(leading)
        }
    }
}

/// OID 内容 → `a.b.c` 文本；解不动时退回十六进制。
pub(crate) fn oid_string(content: &[u8]) -> String {
    let mut arcs: Vec<u64> = Vec::new();
    let mut value: u64 = 0;
    let mut started = false;
    let mut overflow = false;
    for byte in content {
        started = true;
        match value
            .checked_mul(128)
            .and_then(|value| value.checked_add(u64::from(byte & 0x7F)))
        {
            Some(next) => value = next,
            None => {
                overflow = true;
                break;
            }
        }
        if byte & 0x80 == 0 {
            arcs.push(value);
            value = 0;
            started = false;
        }
    }
    if overflow || started || arcs.is_empty() {
        return hex(content);
    }
    // 第一个字节合起来是前两段（40 * 第一段 + 第二段；第一段可能是多字节）
    let first = arcs[0];
    let (arc1, arc2) = if first < 40 {
        (0, first)
    } else if first < 80 {
        (1, first - 40)
    } else {
        (2, first - 80)
    };
    let mut text = format!("{arc1}.{arc2}");
    for arc in &arcs[1..] {
        text.push('.');
        text.push_str(&arc.to_string());
    }
    text
}

/// OID 的常见名字（算法、曲线、PKCS#12 的 bag 与属性）；不认识的返回 OID 文本。
pub(crate) fn oid_name(id: &str) -> String {
    let name = match id {
        "1.2.840.113549.1.1.1" => "rsa",
        "1.2.840.113549.1.1.10" => "rsa-pss",
        "1.2.840.113549.1.1.11" => "sha256-with-rsa",
        "1.2.840.113549.1.1.12" => "sha384-with-rsa",
        "1.2.840.113549.1.1.13" => "sha512-with-rsa",
        "1.2.840.113549.1.1.5" => "sha1-with-rsa",
        "1.2.840.10045.2.1" => "ec",
        "1.2.840.10045.4.3.2" => "ecdsa-with-sha256",
        "1.2.840.10045.4.3.3" => "ecdsa-with-sha384",
        "1.2.840.10045.4.3.4" => "ecdsa-with-sha512",
        "1.2.840.10040.4.1" => "dsa",
        "1.3.101.110" => "x25519",
        "1.3.101.111" => "x448",
        "1.3.101.112" => "ed25519",
        "1.3.101.113" => "ed448",
        "1.2.840.113549.1.5.13" => "pbes2",
        "1.2.840.113549.1.5.3" => "pbe-with-md5-and-des",
        "1.2.840.113549.1.12.1.1" => "pbe-with-sha-and-128bit-rc4",
        "1.2.840.113549.1.12.1.2" => "pbe-with-sha-and-40bit-rc4",
        "1.2.840.113549.1.12.1.3" => "pbe-with-sha-and-3-key-tripledes-cbc",
        "1.2.840.113549.1.12.1.4" => "pbe-with-sha-and-2-key-tripledes-cbc",
        "1.2.840.113549.1.12.1.5" => "pbe-with-sha-and-128bit-rc2-cbc",
        "1.2.840.113549.1.12.1.6" => "pbe-with-sha-and-40bit-rc2-cbc",
        _ => return id.to_string(),
    };
    name.to_string()
}

/// 命名曲线的位数。
fn curve_bits(id: &str) -> Option<usize> {
    Some(match id {
        "1.2.840.10045.3.1.1" => 192,
        "1.2.840.10045.3.1.7" => 256,
        "1.3.132.0.33" => 224,
        "1.3.132.0.34" => 384,
        "1.3.132.0.35" => 521,
        "1.3.132.0.10" => 256,
        _ => return None,
    })
}

/// 命名曲线的名字。
fn curve_name(id: &str) -> String {
    let name = match id {
        "1.2.840.10045.3.1.1" => "prime192v1",
        "1.2.840.10045.3.1.7" => "prime256v1",
        "1.3.132.0.33" => "secp224r1",
        "1.3.132.0.34" => "secp384r1",
        "1.3.132.0.35" => "secp521r1",
        "1.3.132.0.10" => "secp256k1",
        _ => return id.to_string(),
    };
    name.to_string()
}

/// 一个私钥的结构描述。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct KeyDesc {
    pub(crate) kind: &'static str,
    pub(crate) bits: Option<usize>,
    /// 曲线的名字（EC 才有）。
    pub(crate) detail: Option<String>,
}

/// 输入是不是一个 DER 容器（SEQUENCE）。
pub(crate) fn is_der(data: &[u8]) -> bool {
    data.first() == Some(&0x30) && read_tlv(data).is_some()
}

/// 嗅探 PKCS#8 的前三个字段，尾部属性可以跨过嗅探窗口。
pub(crate) fn looks_like_pkcs8(prefix: &[u8], input_len: u64) -> bool {
    let Some(header) = read_tlv_header(prefix)
        .filter(|header| prefix.first() == Some(&0x30) && header.end as u64 == input_len)
    else {
        return false;
    };
    let Some((version, rest)) = read_tlv(&prefix[header.content_start..]) else {
        return false;
    };
    let Some((algorithm, rest)) = read_tlv(rest) else {
        return false;
    };
    matches!(version.raw, [0x02, 0x01, 0 | 1])
        && algorithm.raw.first() == Some(&0x30)
        && read_tlv(algorithm.content)
            .is_some_and(|(oid, _)| oid.raw.first() == Some(&0x06) && !oid.content.is_empty())
        && read_tlv(rest)
            .is_some_and(|(key, _)| key.raw.first() == Some(&0x04) && !key.content.is_empty())
}

// ---------------------------------------------------------------------------
// 私钥与公钥
// ---------------------------------------------------------------------------

/// `PrivateKeyInfo`（PKCS#8）。
pub(crate) fn pkcs8(der: &[u8]) -> Option<KeyDesc> {
    let (seq, rest) = read_tlv(der)?;
    if !rest.is_empty() || seq.class != 0 || seq.number != 16 || !seq.constructed {
        return None;
    }
    let items = children(seq.content)?;
    if items.len() < 3 {
        return None;
    }
    // version INTEGER（0 或 1），AlgorithmIdentifier SEQUENCE，privateKey OCTET STRING
    if items[0].class != 0 || items[0].number != 2 {
        return None;
    }
    if items[1].class != 0 || items[1].number != 16 || !items[1].constructed {
        return None;
    }
    if items[2].class != 0 || items[2].number != 4 {
        return None;
    }
    let alg = children(items[1].content)?;
    let algorithm = alg.first()?;
    if algorithm.class != 0 || algorithm.number != 6 {
        return None;
    }
    let id = oid_string(algorithm.content);
    let params = alg.get(1);
    Some(match id.as_str() {
        "1.2.840.113549.1.1.1" => KeyDesc {
            kind: "rsa",
            bits: pkcs1_rsa_bits(items[2].content),
            detail: None,
        },
        "1.2.840.113549.1.1.10" => KeyDesc {
            kind: "rsa-pss",
            bits: pkcs1_rsa_bits(items[2].content),
            detail: None,
        },
        "1.2.840.10045.2.1" => {
            let curve = params
                .filter(|param| param.class == 0 && param.number == 6)
                .map(|param| oid_string(param.content));
            let bits = curve.as_deref().and_then(curve_bits);
            KeyDesc {
                kind: "ec",
                bits,
                detail: curve.as_deref().map(curve_name),
            }
        }
        "1.2.840.10040.4.1" => {
            let bits = params
                .and_then(|param| children(param.content))
                .and_then(|items| items.first().map(|p| integer_bits(p.content)));
            KeyDesc {
                kind: "dsa",
                bits,
                detail: None,
            }
        }
        "1.3.101.112" => KeyDesc {
            kind: "ed25519",
            bits: Some(256),
            detail: None,
        },
        "1.3.101.113" => KeyDesc {
            kind: "ed448",
            bits: Some(456),
            detail: None,
        },
        "1.3.101.110" => KeyDesc {
            kind: "x25519",
            bits: Some(255),
            detail: None,
        },
        "1.3.101.111" => KeyDesc {
            kind: "x448",
            bits: Some(448),
            detail: None,
        },
        other => KeyDesc {
            kind: "unknown",
            bits: None,
            detail: Some(oid_name(other)),
        },
    })
}

/// `EncryptedPrivateKeyInfo` 的加密算法（OID 的名字）；不是这个结构时为 `None`。
pub(crate) fn encrypted_pkcs8_algorithm(der: &[u8]) -> Option<String> {
    let (seq, rest) = read_tlv(der)?;
    if !rest.is_empty() || seq.number != 16 || !seq.constructed || seq.class != 0 {
        return None;
    }
    let items = children(seq.content)?;
    if items.len() != 2 {
        return None;
    }
    if items[0].number != 16 || items[1].number != 4 {
        return None;
    }
    let alg = children(items[0].content)?;
    let algorithm = alg.first()?;
    if algorithm.number != 6 {
        return None;
    }
    Some(oid_name(&oid_string(algorithm.content)))
}

/// PKCS#1 `RSAPrivateKey` 的位数。
pub(crate) fn pkcs1_rsa(der: &[u8]) -> Option<KeyDesc> {
    Some(KeyDesc {
        kind: "rsa",
        bits: Some(pkcs1_rsa_bits(der)?),
        detail: None,
    })
}

fn pkcs1_rsa_bits(der: &[u8]) -> Option<usize> {
    let (seq, rest) = read_tlv(der)?;
    if !rest.is_empty() || seq.number != 16 || !seq.constructed || seq.class != 0 {
        return None;
    }
    let items = children(seq.content)?;
    if items.len() < 9 {
        return None;
    }
    // version 必须是 0，第二项是模数
    if items[0].number != 2 || items[0].content != [0] {
        return None;
    }
    if items[1].number != 2 {
        return None;
    }
    let bits = integer_bits(items[1].content);
    (bits > 0).then_some(bits)
}

/// SEC1 `ECPrivateKey`。
pub(crate) fn sec1_ec(der: &[u8]) -> Option<KeyDesc> {
    let (seq, rest) = read_tlv(der)?;
    if !rest.is_empty() || seq.number != 16 || !seq.constructed || seq.class != 0 {
        return None;
    }
    let items = children(seq.content)?;
    if items.len() < 2 {
        return None;
    }
    if items[0].number != 2 || items[0].content != [1] {
        return None;
    }
    if items[1].number != 4 {
        return None;
    }
    // [0] parameters（命名曲线）
    let curve = items
        .iter()
        .find(|item| item.class == 2 && item.number == 0)
        .and_then(explicit_inner)
        .filter(|inner| inner.number == 6)
        .map(|inner| oid_string(inner.content));
    let bits = curve.as_deref().and_then(curve_bits);
    Some(KeyDesc {
        kind: "ec",
        bits,
        detail: curve.as_deref().map(curve_name),
    })
}

/// SEC1 中自带公钥时，指纹用与 PEM PUBLIC KEY 相同的 DER SubjectPublicKeyInfo。
/// 只认已知命名曲线的完整未压缩点。缺字段时保留 `canon_pending`，不散列私钥字节。
pub(crate) fn sec1_public_fingerprint(der: &[u8]) -> Option<String> {
    let (seq, []) = read_tlv(der)? else {
        return None;
    };
    if (seq.class, seq.number, seq.constructed) != (0, 16, true) {
        return None;
    }
    let fields = children(seq.content)?;
    let [version, scalar, parameters, public] = fields.as_slice() else {
        return None;
    };
    if version.raw != [0x02, 0x01, 1]
        || scalar.raw.first() != Some(&0x04)
        || parameters.raw.first() != Some(&0xa0)
        || public.raw.first() != Some(&0xa1)
    {
        return None;
    }
    let curve = explicit_inner(parameters)?;
    if curve.raw.first() != Some(&0x06) {
        return None;
    }
    let coordinate_bytes = curve_bits(&oid_string(curve.content))?.div_ceil(8);
    let point = explicit_inner(public)?;
    if point.raw.first() != Some(&0x03)
        || !point.content.starts_with(&[0, 0x04])
        || point.content.len() != 2 + 2 * coordinate_bytes
    {
        return None;
    }

    // AlgorithmIdentifier = id-ecPublicKey 与命名曲线 OID；公钥是 SEC1 的 BIT STRING。
    let mut algorithm = vec![0x06, 0x07, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];
    algorithm.extend_from_slice(curve.raw);
    let mut content = Vec::new();
    push_short_sequence(&mut content, &algorithm)?;
    content.extend_from_slice(point.raw);
    let mut spki = Vec::new();
    push_short_sequence(&mut spki, &content)?;
    Some(sha256_hex(&spki))
}

/// 已识别的 EC 曲线公钥最多 133 字节，SPKI 的两层 SEQUENCE 都小于 256 字节。
fn push_short_sequence(output: &mut Vec<u8>, value: &[u8]) -> Option<()> {
    let len = u8::try_from(value.len()).ok()?;
    output.push(0x30);
    if len >= 128 {
        output.push(0x81);
    }
    output.push(len);
    output.extend_from_slice(value);
    Some(())
}

/// DSA `DSAPrivateKey`（OpenSSL 的 `DSA PRIVATE KEY`）。
pub(crate) fn dsa_private(der: &[u8]) -> Option<KeyDesc> {
    let (seq, rest) = read_tlv(der)?;
    if !rest.is_empty() || seq.number != 16 || !seq.constructed || seq.class != 0 {
        return None;
    }
    let items = children(seq.content)?;
    if items.len() < 6 || items[0].number != 2 {
        return None;
    }
    let bits = integer_bits(items[1].content);
    Some(KeyDesc {
        kind: "dsa",
        bits: (bits > 0).then_some(bits),
        detail: None,
    })
}

/// `SubjectPublicKeyInfo` 的公钥算法名与位数。
pub(crate) fn spki(der: &[u8]) -> Option<(String, usize)> {
    use x509_parser::prelude::{FromDer, SubjectPublicKeyInfo};
    let (rest, spki) = SubjectPublicKeyInfo::from_der(der).ok()?;
    if !rest.is_empty() {
        return None;
    }
    Some((
        oid_name(&spki.algorithm.algorithm.to_id_string()),
        spki_bits(&spki),
    ))
}

/// PKCS#1 `RSAPublicKey` 的位数。
pub(crate) fn pkcs1_public_bits(der: &[u8]) -> Option<usize> {
    let (seq, rest) = read_tlv(der)?;
    if !rest.is_empty() || seq.number != 16 || !seq.constructed || seq.class != 0 {
        return None;
    }
    let items = children(seq.content)?;
    if items.len() != 2 || items[0].number != 2 || items[1].number != 2 {
        return None;
    }
    let bits = integer_bits(items[0].content);
    (bits > 0).then_some(bits)
}

/// 公钥位数：RSA 按模数、EC 按点、EdDSA 按曲线固定值。
pub(crate) fn spki_bits(spki: &x509_parser::x509::SubjectPublicKeyInfo<'_>) -> usize {
    use x509_parser::public_key::PublicKey;
    if let Ok(key) = spki.parsed() {
        match key {
            PublicKey::RSA(rsa) => return integer_bits(rsa.modulus),
            PublicKey::EC(point) => {
                let bits = point.key_size();
                if bits > 0 {
                    return bits;
                }
            }
            PublicKey::DSA(y) | PublicKey::GostR3410(y) => return y.len().saturating_mul(8),
            PublicKey::GostR3410_2012(y) => return y.len().saturating_mul(8),
            PublicKey::Unknown(_) => {}
        }
    }
    match spki.algorithm.algorithm.to_id_string().as_str() {
        "1.3.101.112" => 256,
        "1.3.101.113" => 456,
        "1.3.101.110" => 255,
        "1.3.101.111" => 448,
        _ => spki.subject_public_key.data.len().saturating_mul(8),
    }
}

// ---------------------------------------------------------------------------
// 证书与 PKCS#12 的入口
// ---------------------------------------------------------------------------

/// 把一份 DER 输入按可能的结构逐个试：证书、CSR、CRL、PKCS#12、私钥、公钥；都不成时标 `unparsed_format`。
pub(crate) fn parse<Sink: IrSink>(
    data: &[u8],
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<(), ConnError> {
    use x509_parser::prelude::{
        CertificateRevocationList, FromDer, X509Certificate, X509CertificationRequest,
    };
    if let Ok((rest, _)) = X509Certificate::from_der(data)
        && rest.is_empty()
    {
        return emit_certificate(data, Locator::default(), None, emitter, sink, acc);
    }
    if let Ok((rest, _)) = X509CertificationRequest::from_der(data)
        && rest.is_empty()
    {
        return emit_certificate_request(data, Locator::default(), None, emitter, sink, acc);
    }
    if let Ok((rest, _)) = CertificateRevocationList::from_der(data)
        && rest.is_empty()
    {
        return emit_crl(data, Locator::default(), None, emitter, sink, acc);
    }
    let mut ctx = Ctx { emitter, sink, acc };
    if parse_pkcs12(data, &mut ctx)? {
        return Ok(());
    }
    if let Some(desc) = pkcs8(data) {
        return emit_key_desc(
            &desc,
            Locator::default(),
            None,
            ctx.emitter,
            ctx.sink,
            ctx.acc,
        );
    }
    if let Some(algorithm) = encrypted_pkcs8_algorithm(data) {
        emit_metadata(
            ctx.emitter,
            ctx.sink,
            "private_key.type",
            "pkcs8",
            Locator::default(),
            None,
            ctx.acc,
        )?;
        emit_metadata(
            ctx.emitter,
            ctx.sink,
            "private_key.encrypted",
            "true",
            Locator::default(),
            None,
            ctx.acc,
        )?;
        emit_metadata(
            ctx.emitter,
            ctx.sink,
            "private_key.encryption",
            algorithm,
            Locator::default(),
            None,
            ctx.acc,
        )?;
        ctx.acc.flag(QualityFlag::Encrypted);
        return Ok(());
    }
    if let Some(desc) = pkcs1_rsa(data)
        .or_else(|| sec1_ec(data))
        .or_else(|| dsa_private(data))
    {
        return emit_key_desc(
            &desc,
            Locator::default(),
            None,
            ctx.emitter,
            ctx.sink,
            ctx.acc,
        );
    }
    if spki(data).is_some() || pkcs1_public_bits(data).is_some() {
        return emit_public_key(
            data,
            Locator::default(),
            None,
            ctx.emitter,
            ctx.sink,
            ctx.acc,
        );
    }
    emit_metadata(
        ctx.emitter,
        ctx.sink,
        "format",
        "der",
        Locator::default(),
        None,
        ctx.acc,
    )?;
    ctx.acc.flag(QualityFlag::UnparsedFormat);
    Ok(())
}

/// PKCS#12 解析的上下文（二进制条目没有原文定位，统一用默认定位）。
struct Ctx<'a, 'e, Sink: IrSink> {
    emitter: &'a mut BlockEmitter<'e, Sink>,
    sink: &'a mut Sink,
    acc: &'a mut Acc,
}

impl<'a, 'e, Sink: IrSink> Ctx<'a, 'e, Sink> {
    fn meta(&mut self, name: &str, value: impl Into<String>) -> Result<(), ConnError> {
        emit_metadata(
            self.emitter,
            self.sink,
            name,
            value,
            Locator::default(),
            None,
            self.acc,
        )
        .map(|_| ())
    }
}

/// 输入是不是 PKCS#12 的 PFX：SEQUENCE { INTEGER 3, ContentInfo }。
fn is_pkcs12(data: &[u8]) -> bool {
    let Some((seq, rest)) = read_tlv(data) else {
        return false;
    };
    if !rest.is_empty() || seq.class != 0 || seq.number != 16 || !seq.constructed {
        return false;
    }
    let Some(items) = children(seq.content) else {
        return false;
    };
    let Some(version) = items.first() else {
        return false;
    };
    if version.number != 2 || integer_value(version.content) != Some(3) {
        return false;
    }
    let Some(content_info) = items.get(1) else {
        return false;
    };
    let Some(ci) = children(content_info.content) else {
        return false;
    };
    let Some(oid) = ci.first() else {
        return false;
    };
    if oid.number != 6 {
        return false;
    }
    matches!(
        oid_string(oid.content).as_str(),
        "1.2.840.113549.1.7.1" | "1.2.840.113549.1.7.2" | "1.2.840.113549.1.7.6"
    )
}

/// 解析 PFX。不是 PKCS#12 时返回 `Ok(false)`。
fn parse_pkcs12<Sink: IrSink>(data: &[u8], ctx: &mut Ctx<'_, '_, Sink>) -> Result<bool, ConnError> {
    if !is_pkcs12(data) {
        return Ok(false);
    }
    let Some((seq, _)) = read_tlv(data) else {
        return Ok(true);
    };
    let Some(items) = children(seq.content) else {
        ctx.acc.flag(QualityFlag::PartialFailure);
        return Ok(true);
    };
    ctx.meta("pkcs12.version", "3")?;
    let mut encrypted = false;
    if let Some(auth_safe) = items.get(1)
        && let Some(ci) = children(auth_safe.content)
        && let Some(content_type) = ci.first()
    {
        let oid = oid_string(content_type.content);
        if oid == "1.2.840.113549.1.7.1" {
            if let Some(explicit) = ci.get(1)
                && let Some(octet) = explicit_inner(explicit)
                && octet.number == 4
            {
                parse_authenticated_safe(octet.content, ctx, &mut encrypted)?;
            }
        } else if oid == "1.2.840.113549.1.7.6" {
            encrypted = true;
            ctx.meta("pkcs12.auth_safe_encrypted", "true")?;
        } else {
            // signedData 等：本切片不展开
            ctx.meta("pkcs12.auth_safe_type", oid_name(&oid))?;
        }
    }
    if items.get(2).is_some() {
        ctx.meta("pkcs12.mac", "present")?;
    }
    if encrypted {
        ctx.acc.flag(QualityFlag::Encrypted);
    }
    Ok(true)
}

/// `AuthenticatedSafe`（SEQUENCE OF ContentInfo）。
fn parse_authenticated_safe<Sink: IrSink>(
    content: &[u8],
    ctx: &mut Ctx<'_, '_, Sink>,
    encrypted: &mut bool,
) -> Result<(), ConnError> {
    let Some((safe, _)) = read_tlv(content) else {
        ctx.acc.flag(QualityFlag::PartialFailure);
        return Ok(());
    };
    if safe.number != 16 {
        return Ok(());
    }
    let Some(infos) = children(safe.content) else {
        ctx.acc.flag(QualityFlag::PartialFailure);
        return Ok(());
    };
    let mut index = 0u32;
    for info in infos {
        let Some(ci) = children(info.content) else {
            continue;
        };
        let Some(content_type) = ci.first() else {
            continue;
        };
        if content_type.number != 6 {
            continue;
        }
        match oid_string(content_type.content).as_str() {
            // id-data：OCTET STRING 里是明文的 SafeContents
            "1.2.840.113549.1.7.1" => {
                if let Some(explicit) = ci.get(1)
                    && let Some(octet) = explicit_inner(explicit)
                    && octet.number == 4
                    && let Some((bags, _)) = read_tlv(octet.content)
                    && bags.number == 16
                    && let Some(list) = children(bags.content)
                {
                    for bag in list {
                        parse_bag(&bag, &mut index, ctx, encrypted, 0)?;
                    }
                } else {
                    ctx.acc.flag(QualityFlag::PartialFailure);
                }
            }
            "1.2.840.113549.1.7.6" => {
                *encrypted = true;
                ctx.meta("pkcs12.encrypted_data", "true")?;
            }
            other => {
                ctx.meta("pkcs12.content_type", oid_name(other))?;
            }
        }
    }
    Ok(())
}

/// 一个 SafeBag。`depth` 是 safeContentsBag 的嵌套层数（至多两层）。
fn parse_bag<Sink: IrSink>(
    bag: &Tlv<'_>,
    index: &mut u32,
    ctx: &mut Ctx<'_, '_, Sink>,
    encrypted: &mut bool,
    depth: u8,
) -> Result<(), ConnError> {
    if *index >= 10_000 {
        ctx.acc.flag(QualityFlag::Truncated);
        return Ok(());
    }
    if bag.class != 0 || bag.number != 16 {
        return Ok(());
    }
    let Some(items) = children(bag.content) else {
        ctx.acc.flag(QualityFlag::PartialFailure);
        return Ok(());
    };
    let Some(bag_id) = items.first() else {
        return Ok(());
    };
    if bag_id.number != 6 {
        return Ok(());
    }
    let id = oid_string(bag_id.content);
    let (friendly, local_key) = items
        .get(2)
        .and_then(bag_attributes)
        .unwrap_or((None, None));
    let entry = format!("pkcs12.entry[{index}]");
    let kind = match id.as_str() {
        "1.2.840.113549.1.12.10.1.1" => "private_key",
        "1.2.840.113549.1.12.10.1.2" => "encrypted_private_key",
        "1.2.840.113549.1.12.10.1.3" => "certificate",
        "1.2.840.113549.1.12.10.1.4" => "crl",
        "1.2.840.113549.1.12.10.1.5" => "secret",
        "1.2.840.113549.1.12.10.1.6" => "safe_contents",
        other => {
            let name = oid_name(other);
            ctx.meta(&format!("{entry}.type"), name)?;
            *index = index.saturating_add(1);
            return Ok(());
        }
    };
    ctx.meta(&format!("{entry}.type"), kind)?;
    if let Some(name) = friendly {
        ctx.meta(&format!("{entry}.friendly_name"), name)?;
    }
    if let Some(id) = local_key {
        ctx.meta(&format!("{entry}.local_key_id"), id)?;
    }
    match id.as_str() {
        "1.2.840.113549.1.12.10.1.1" => {
            if let Some(inner) = items.get(1).and_then(explicit_inner)
                && let Some(desc) = pkcs8(inner.raw)
            {
                emit_key_desc(
                    &desc,
                    Locator::default(),
                    None,
                    ctx.emitter,
                    ctx.sink,
                    ctx.acc,
                )?;
            } else {
                ctx.acc.flag(QualityFlag::PartialFailure);
            }
        }
        "1.2.840.113549.1.12.10.1.2" | "1.2.840.113549.1.12.10.1.5" => {
            // 加密的私钥与 secret bag：只标记，不尝试解密
            *encrypted = true;
        }
        "1.2.840.113549.1.12.10.1.3" => {
            if let Some(inner) = items.get(1).and_then(explicit_inner) {
                if let Some(cert) = cert_bag_der(&inner) {
                    emit_certificate(
                        &cert,
                        Locator::default(),
                        None,
                        ctx.emitter,
                        ctx.sink,
                        ctx.acc,
                    )?;
                } else {
                    ctx.acc.flag(QualityFlag::PartialFailure);
                }
            }
        }
        "1.2.840.113549.1.12.10.1.6" if depth < 2 => {
            if let Some(inner) = items.get(1).and_then(explicit_inner)
                && let Some((safe, _)) = read_tlv(inner.content)
                && safe.number == 16
                && let Some(list) = children(safe.content)
            {
                for nested in list {
                    parse_bag(&nested, index, ctx, encrypted, depth.saturating_add(1))?;
                }
            } else {
                ctx.acc.flag(QualityFlag::PartialFailure);
            }
        }
        _ => {}
    }
    *index = index.saturating_add(1);
    Ok(())
}

/// SafeBag 的属性：`friendlyName`（BMPString）与 `localKeyId`（十六进制）。
fn bag_attributes(attrs: &Tlv<'_>) -> Option<(Option<String>, Option<String>)> {
    if attrs.class != 0 || attrs.number != 17 {
        return None;
    }
    let mut friendly = None;
    let mut local = None;
    for attr in children(attrs.content)? {
        let parts = children(attr.content)?;
        let oid = parts.first()?;
        let values = parts.get(1)?;
        if oid.number != 6 || values.number != 17 {
            continue;
        }
        let Some(value) = children(values.content)?.into_iter().next() else {
            continue;
        };
        match oid_string(oid.content).as_str() {
            "1.2.840.113549.1.9.20" => friendly = Some(bmp_string(value.content)),
            "1.2.840.113549.1.9.21" if value.number == 4 => local = Some(hex(value.content)),
            _ => {}
        }
    }
    Some((friendly, local))
}

/// BMPString（UTF-16BE）→ 文本。
fn bmp_string(content: &[u8]) -> String {
    let (pairs, _) = content.as_chunks::<2>();
    let units: Vec<u16> = pairs.iter().map(|pair| u16::from_be_bytes(*pair)).collect();
    String::from_utf16_lossy(&units)
}

/// CertBag 里 X.509 证书的 DER；不是证书 bag 时为 `None`。
fn cert_bag_der(inner: &Tlv<'_>) -> Option<Vec<u8>> {
    if inner.number != 16 {
        return None;
    }
    let items = children(inner.content)?;
    let cert_type = items.first()?;
    if cert_type.number != 6 || oid_string(cert_type.content) != "1.2.840.113549.1.9.22.1" {
        return None;
    }
    let octet = explicit_inner(items.get(1)?)?;
    if octet.number != 4 {
        return None;
    }
    Some(octet.content.to_vec())
}

#[cfg(test)]
pub(crate) mod tests {
    use clairmap_contracts::ir::BlockKind;
    use clairmap_contracts::worker::WireBlock;

    use super::*;
    use crate::emit::IrEmitter;
    use crate::emit::tests::{MemorySink, decode_blocks};

    // -- 测试用的 DER 编码器（只用于生成合成样本，不含任何真实密钥） --

    fn tlv(tag: u8, content: &[u8]) -> Vec<u8> {
        let mut out = vec![tag];
        let len = content.len();
        if len < 0x80 {
            out.push(u8::try_from(len).expect("短长度"));
        } else {
            let bytes = len.to_be_bytes();
            let start = bytes.iter().position(|byte| *byte != 0).unwrap_or(3);
            let bytes = &bytes[start..];
            out.push(0x80 | u8::try_from(bytes.len()).expect("长度字节"));
            out.extend_from_slice(bytes);
        }
        out.extend_from_slice(content);
        out
    }

    fn cat(parts: &[Vec<u8>]) -> Vec<u8> {
        let mut out = Vec::new();
        for part in parts {
            out.extend_from_slice(part);
        }
        out
    }

    fn seq(parts: &[Vec<u8>]) -> Vec<u8> {
        tlv(0x30, &cat(parts))
    }

    fn set(parts: &[Vec<u8>]) -> Vec<u8> {
        tlv(0x31, &cat(parts))
    }

    fn integer(bytes: &[u8]) -> Vec<u8> {
        let mut rest = bytes;
        while rest.len() > 1 && rest[0] == 0 {
            rest = &rest[1..];
        }
        let mut content = Vec::new();
        if rest.first().is_some_and(|byte| byte & 0x80 != 0) {
            content.push(0);
        }
        content.extend_from_slice(rest);
        tlv(0x02, &content)
    }

    fn push_base128(out: &mut Vec<u8>, mut value: u64) {
        let mut buffer = vec![u8::try_from(value & 0x7F).expect("7 位")];
        value >>= 7;
        while value > 0 {
            buffer.push(u8::try_from(value & 0x7F).expect("7 位") | 0x80);
            value >>= 7;
        }
        buffer.reverse();
        out.extend(buffer);
    }

    fn oid(arcs: &[u64]) -> Vec<u8> {
        let mut content = Vec::new();
        if arcs.len() >= 2 {
            push_base128(&mut content, arcs[0] * 40 + arcs[1]);
            for arc in &arcs[2..] {
                push_base128(&mut content, *arc);
            }
        }
        tlv(0x06, &content)
    }

    fn octet_string(content: &[u8]) -> Vec<u8> {
        tlv(0x04, content)
    }

    fn bit_string(content: &[u8]) -> Vec<u8> {
        let mut inner = vec![0u8];
        inner.extend_from_slice(content);
        tlv(0x03, &inner)
    }

    fn utf8(text: &str) -> Vec<u8> {
        tlv(0x0C, text.as_bytes())
    }

    fn ia5(text: &str) -> Vec<u8> {
        tlv(0x16, text.as_bytes())
    }

    fn utc_time(text: &str) -> Vec<u8> {
        tlv(0x17, text.as_bytes())
    }

    fn explicit(number: u8, inner: &[u8]) -> Vec<u8> {
        tlv(0xA0 | number, inner)
    }

    /// 上下文特定的原始标签（`tag` 已含类别位，如 `0x82`）。
    fn context_raw(tag: u8, content: &[u8]) -> Vec<u8> {
        tlv(tag, content)
    }

    /// 合成 RSA 模数：256 字节、最高位置 1，明显不是真实密钥。
    fn test_modulus() -> Vec<u8> {
        let mut modulus = vec![0xC1u8];
        for i in 0..255u16 {
            modulus.push(u8::try_from((u32::from(i) * 37 + 11) % 251).expect("字节"));
        }
        modulus
    }

    fn rsa_public_key_der() -> Vec<u8> {
        let modulus = test_modulus();
        let exponent = [0x01u8, 0x00, 0x01];
        seq(&[integer(&modulus), integer(&exponent)])
    }

    fn rsa_private_key_der() -> Vec<u8> {
        let modulus = test_modulus();
        let small: [u8; 2] = [0x11, 0x22];
        let parts: Vec<Vec<u8>> = (0..9)
            .map(|index: usize| {
                if index == 1 {
                    integer(&modulus)
                } else if index == 0 {
                    integer(&[0])
                } else {
                    integer(&small)
                }
            })
            .collect();
        seq(&parts)
    }

    fn name_der(common_name: &str) -> Vec<u8> {
        seq(&[set(&[seq(&[oid(&[2, 5, 4, 3]), utf8(common_name)])])])
    }

    fn algorithm_der() -> Vec<u8> {
        seq(&[oid(&[1, 2, 840, 113549, 1, 1, 11]), tlv(0x05, &[])])
    }

    /// 合成的自签证书（`cn` 决定主题与 SAN）；签名值是占位字节，不验签。
    pub(crate) fn self_signed_certificate_named(common_name: &str) -> Vec<u8> {
        let name = name_der(common_name);
        let spki = seq(&[
            seq(&[oid(&[1, 2, 840, 113549, 1, 1, 1]), tlv(0x05, &[])]),
            bit_string(&rsa_public_key_der()),
        ]);
        let validity = seq(&[utc_time("240101000000Z"), utc_time("340101000000Z")]);
        let san = seq(&[
            context_raw(0x82, common_name.as_bytes()),
            context_raw(0x87, &[192, 0, 2, 1]),
        ]);
        let extension = seq(&[oid(&[2, 5, 29, 17]), octet_string(&san)]);
        let extensions = explicit(3, &seq(&[extension]));
        let tbs = seq(&[
            explicit(0, &integer(&[2])),
            integer(&[1, 2, 3, 4]),
            algorithm_der(),
            name.clone(),
            validity,
            name,
            spki,
            extensions,
        ]);
        seq(&[tbs, algorithm_der(), bit_string(&[0x5Au8; 256])])
    }

    pub(crate) fn self_signed_certificate() -> Vec<u8> {
        self_signed_certificate_named("test.example")
    }

    fn pkcs8_rsa_der() -> Vec<u8> {
        seq(&[
            integer(&[0]),
            seq(&[oid(&[1, 2, 840, 113549, 1, 1, 1]), tlv(0x05, &[])]),
            octet_string(&rsa_private_key_der()),
        ])
    }

    fn encrypted_pkcs8_der() -> Vec<u8> {
        seq(&[
            seq(&[
                oid(&[1, 2, 840, 113549, 1, 5, 13]),
                seq(&[oid(&[1, 2, 840, 113549, 1, 5, 12]), tlv(0x05, &[])]),
            ]),
            octet_string(&[0xABu8; 32]),
        ])
    }

    /// 一个含明文证书的 PKCS#12（合成）。
    fn pkcs12_with_certificate(cert: &[u8]) -> Vec<u8> {
        let cert_bag = seq(&[
            oid(&[1, 2, 840, 113549, 1, 9, 22, 1]),
            explicit(0, &octet_string(cert)),
        ]);
        let friendly = seq(&[
            oid(&[1, 2, 840, 113549, 1, 9, 20]),
            set(&[tlv(0x1E, &bmp_units("test-cert".as_bytes()))]),
        ]);
        let bag = seq(&[
            oid(&[1, 2, 840, 113549, 1, 12, 10, 1, 3]),
            explicit(0, &cert_bag),
            set(&[friendly]),
        ]);
        let safe_contents = seq(&[bag]);
        let inner_ci = seq(&[
            oid(&[1, 2, 840, 113549, 1, 7, 1]),
            explicit(0, &octet_string(&safe_contents)),
        ]);
        let authenticated_safe = seq(&[inner_ci]);
        let auth_safe = seq(&[
            oid(&[1, 2, 840, 113549, 1, 7, 1]),
            explicit(0, &octet_string(&authenticated_safe)),
        ]);
        seq(&[integer(&[3]), auth_safe])
    }

    /// UTF-16BE 的字节（BMPString 用）。
    fn bmp_units(text: &[u8]) -> Vec<u8> {
        text.iter().flat_map(|byte| [0u8, *byte]).collect()
    }

    /// 跑一遍 `clairmap.keys` 的入口（二进制输入），返回（全部块，结果）。
    fn run_keys(input: &[u8]) -> (Vec<WireBlock>, Acc) {
        let task = crate::kinds::text::keys::tests::task_for(input, None);
        let mut source = crate::kinds::text::source::tests::VecSource::chunked(input.to_vec(), 0);
        let mut sink = MemorySink {
            max_frame: task.limits.max_frame as usize,
            ..MemorySink::default()
        };
        let mut emitter = IrEmitter::new(&task.limits);
        let outcome = {
            let mut blocks = BlockEmitter::new(&mut emitter);
            crate::kinds::text::keys::parse(&mut source, None, &mut blocks, &mut sink, &task)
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

    fn metadata<'a>(blocks: &'a [WireBlock], name: &str) -> Option<&'a str> {
        blocks.iter().find_map(|block| match &block.kind {
            BlockKind::Metadata { name: field } if field == name => Some(block.text.as_str()),
            _ => None,
        })
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_der_reader_and_oid_names() {
        let element = read_tlv(&[0x02, 0x01, 0x2A]).expect("TLV");
        assert_eq!(element.0.number, 2);
        assert_eq!(element.0.content, [0x2A]);
        assert_eq!(element.1, &[] as &[u8]);
        // 长度超界、不定长、空输入都是 None
        assert!(read_tlv(&[0x02, 0x05, 0x00]).is_none());
        assert!(read_tlv(&[0x30, 0x80]).is_none());
        assert!(read_tlv(&[]).is_none());
        assert_eq!(
            oid_string(&oid(&[1, 2, 840, 113549, 1, 1, 11])[2..]),
            "1.2.840.113549.1.1.11"
        );
        assert_eq!(oid_name("1.3.101.112"), "ed25519");
        assert_eq!(oid_name("1.2.3.4"), "1.2.3.4");
        assert_eq!(integer_bits(&[0x00, 0x80, 0x00]), 16);
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_self_signed_certificate_is_parsed() {
        let der = self_signed_certificate();
        let (blocks, acc) = run_keys(&der);
        assert!(!acc.quality.contains(&QualityFlag::PartialFailure));
        assert_eq!(
            metadata(&blocks, "certificate.subject"),
            Some("CN=test.example")
        );
        assert_eq!(
            metadata(&blocks, "certificate.public_key_algorithm"),
            Some("rsa")
        );
        assert_eq!(
            metadata(&blocks, "certificate.public_key_bits"),
            Some("2048")
        );
        assert_eq!(
            metadata(&blocks, "certificate.subject_alt_name"),
            Some("DNS:test.example, IP:192.0.2.1")
        );
        assert_eq!(
            metadata(&blocks, "certificate.serial").map(str::to_string),
            Some("01:02:03:04".to_string())
        );
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_pkcs8_and_pkcs1_private_keys_report_bits() {
        let der = pkcs8_rsa_der();
        assert_eq!(pkcs8(&der).map(|desc| desc.bits), Some(Some(2048)));
        let (blocks, _) = run_keys(&der);
        assert_eq!(metadata(&blocks, "private_key.type"), Some("rsa"));
        assert_eq!(metadata(&blocks, "private_key.bits"), Some("2048"));
        assert_eq!(metadata(&blocks, "private_key.encrypted"), Some("false"));

        let pkcs1 = rsa_private_key_der();
        assert_eq!(pkcs1_rsa(&pkcs1).map(|desc| desc.bits), Some(Some(2048)));
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_encrypted_pkcs8_is_marked_as_encrypted() {
        let der = encrypted_pkcs8_der();
        assert_eq!(encrypted_pkcs8_algorithm(&der), Some("pbes2".to_string()));
        let (blocks, acc) = run_keys(&der);
        assert!(acc.quality.contains(&QualityFlag::Encrypted));
        assert_eq!(metadata(&blocks, "private_key.encrypted"), Some("true"));
        assert_eq!(metadata(&blocks, "private_key.encryption"), Some("pbes2"));
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_pkcs12_without_password_extracts_plaintext_certificate() {
        let cert = self_signed_certificate();
        let pfx = pkcs12_with_certificate(&cert);
        assert!(is_pkcs12(&pfx));
        let (blocks, acc) = run_keys(&pfx);
        assert!(!acc.quality.contains(&QualityFlag::Encrypted));
        assert!(!acc.quality.contains(&QualityFlag::PartialFailure));
        assert_eq!(metadata(&blocks, "pkcs12.version"), Some("3"));
        assert_eq!(
            metadata(&blocks, "pkcs12.entry[0].type"),
            Some("certificate")
        );
        assert_eq!(
            metadata(&blocks, "pkcs12.entry[0].friendly_name"),
            Some("test-cert")
        );
        assert_eq!(
            metadata(&blocks, "certificate.subject"),
            Some("CN=test.example")
        );
    }

    // REQ: PRS-007
    #[test]
    fn prs_007_pkcs12_with_encrypted_data_is_marked() {
        // authSafe 直接是 encryptedData：不带口令什么也读不到
        let auth_safe = seq(&[
            oid(&[1, 2, 840, 113549, 1, 7, 6]),
            explicit(
                0,
                &seq(&[integer(&[0]), seq(&[oid(&[1, 2, 840, 113549, 1, 7, 1])])]),
            ),
        ]);
        let pfx = seq(&[integer(&[3]), auth_safe]);
        assert!(is_pkcs12(&pfx));
        let (blocks, acc) = run_keys(&pfx);
        assert!(acc.quality.contains(&QualityFlag::Encrypted));
        assert_eq!(
            metadata(&blocks, "pkcs12.auth_safe_encrypted"),
            Some("true")
        );
    }
}
