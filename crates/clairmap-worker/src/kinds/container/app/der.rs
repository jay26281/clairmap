//! 派生自 APP 轨道的应用包解析共用的 DER / CMS 外壳读取（ADR-0036 D70 第 1、3 点）。
//!
//! 只做结构遍历：不验签、不解密、不展开任何外部内容。用于三处：apk 的 v1 PKCS#7 证书、v2 / v3 签名块里的证书链
//! （后者本身是长度前缀格式，不用本模块），以及 mobileprovision 的 CMS SignedData（内层才是 XML plist）。
//!
//! 所有读取都按输入长度核对；畸形输入返回 `None`，不 panic。

use std::collections::BTreeSet;

/// 一个 DER TLV。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Tlv<'a> {
    /// 类别：0 通用、1 应用、2 上下文、3 私有。
    pub(crate) class: u8,
    /// 是否构造型。
    pub(crate) constructed: bool,
    /// 标签号（只支持小于 31 的短标签；证书与 CMS 用不到高标签号）。
    pub(crate) tag: u32,
    /// 内容（不含头）。
    pub(crate) content: &'a [u8],
    /// 完整的 TLV（含头）。
    pub(crate) raw: &'a [u8],
}

impl Tlv<'_> {
    /// 是不是给定的通用标签（参数写完整的标识字节，如 `0x30` 是 SEQUENCE、`0x06` 是 OID）。
    pub(crate) fn is_universal(&self, tag: u8) -> bool {
        self.class == 0 && self.tag == u32::from(tag & 0x1F)
    }

    /// 是不是给定的上下文标签（`[n]`）。
    pub(crate) fn is_context(&self, tag: u32) -> bool {
        self.class == 2 && self.tag == tag
    }
}

/// 读一个 TLV，返回（TLV，余下字节）。畸形（长度越界、不定长、高位标签号）返回 `None`。
pub(crate) fn read_tlv(input: &[u8]) -> Option<(Tlv<'_>, &[u8])> {
    let first = *input.first()?;
    let class = first >> 6;
    let constructed = first & 0x20 != 0;
    if first & 0x1F == 0x1F {
        // 高标签号（多字节）：证书与 CMS 不用，直接拒绝
        return None;
    }
    let tag = u32::from(first & 0x1F);
    let length_byte = *input.get(1)?;
    let (length, header) = if length_byte & 0x80 == 0 {
        (usize::from(length_byte), 2_usize)
    } else {
        let count = usize::from(length_byte & 0x7F);
        if count == 0 || count > 4 {
            // 不定长（0x80）与超长长度都不接受
            return None;
        }
        let bytes = input.get(2..2 + count)?;
        let mut length = 0_usize;
        for &byte in bytes {
            length = length.checked_mul(256)?.checked_add(usize::from(byte))?;
        }
        (length, 2 + count)
    };
    let end = header.checked_add(length)?;
    if end > input.len() {
        return None;
    }
    let raw = &input[..end];
    let content = &input[header..end];
    Some((
        Tlv {
            class,
            constructed,
            tag,
            content,
            raw,
        },
        &input[end..],
    ))
}

/// 一个 DER 内容的子 TLV 迭代器。
#[derive(Clone)]
pub(crate) struct Children<'a> {
    rest: &'a [u8],
}

impl<'a> Children<'a> {
    /// 遍历 `content` 里的连续 TLV。
    pub(crate) fn new(content: &'a [u8]) -> Self {
        Self { rest: content }
    }
}

impl<'a> From<&'a [u8]> for Children<'a> {
    fn from(rest: &'a [u8]) -> Self {
        Self { rest }
    }
}

impl<'a> Iterator for Children<'a> {
    type Item = Tlv<'a>;

    fn next(&mut self) -> Option<Tlv<'a>> {
        if self.rest.is_empty() {
            return None;
        }
        let (tlv, rest) = read_tlv(self.rest)?;
        self.rest = rest;
        Some(tlv)
    }
}

/// 解码 OID 为点分字符串（只用于列出算法，不做名字映射）。
pub(crate) fn oid_string(content: &[u8]) -> Option<String> {
    let first = *content.first()?;
    let mut parts = vec![u64::from(first / 40), u64::from(first % 40)];
    let mut value = 0_u64;
    let mut started = false;
    for &byte in &content[1..] {
        if !started && byte == 0x80 {
            // 非最短编码
            return None;
        }
        started = true;
        value = value
            .checked_mul(128)?
            .checked_add(u64::from(byte & 0x7F))?;
        if byte & 0x80 == 0 {
            parts.push(value);
            value = 0;
            started = false;
        }
    }
    if started {
        return None;
    }
    Some(
        parts
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join("."),
    )
}

/// CMS SignerInfo 中可回指证书的身份。
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum SignerId<'a> {
    IssuerAndSerial { issuer: &'a [u8], serial: &'a [u8] },
    SubjectKeyIdentifier(&'a [u8]),
}

impl<'a> SignerId<'a> {
    fn read(sid: Tlv<'a>) -> Option<Self> {
        if sid.is_universal(0x30) {
            let (issuer, rest) = read_tlv(sid.content)?;
            let (serial, rest) = read_tlv(rest)?;
            (issuer.is_universal(0x30)
                && serial.is_universal(0x02)
                && !serial.content.is_empty()
                && rest.is_empty())
            .then_some(Self::IssuerAndSerial {
                issuer: issuer.raw,
                serial: serial.content,
            })
        } else {
            (sid.is_context(0) && !sid.constructed && !sid.content.is_empty())
                .then_some(Self::SubjectKeyIdentifier(sid.content))
        }
    }
}

/// CMS SignedData 的要点（只读取结构，不验签）。
pub(crate) struct SignedData<'a> {
    /// eContent 的字节（mobileprovision 里是 XML plist）。
    pub(crate) content: Option<&'a [u8]>,
    /// `certificates` 集合里的每个证书的 DER。
    pub(crate) certificates: Vec<&'a [u8]>,
    /// `SignerInfo` 的个数。
    pub(crate) signer_count: usize,
    pub(crate) signer_ids: BTreeSet<SignerId<'a>>,
    /// 摘要算法的 OID（点分）。
    pub(crate) digest_algorithms: Vec<String>,
}

/// 从 ContentInfo（SignedData）里取出内层内容、证书与签名者信息。结构不对返回 `None`。
pub(crate) fn signed_data(der: &[u8]) -> Option<SignedData<'_>> {
    let (outer, rest) = read_tlv(der)?;
    if !outer.is_universal(0x30) || !rest.is_empty() {
        return None;
    }
    let mut outer_children = Children::new(outer.content);
    let content_type = outer_children.next()?;
    if !content_type.is_universal(0x06) {
        return None;
    }
    let oid = oid_string(content_type.content)?;
    if oid != "1.2.840.113549.1.7.2" {
        // 不是 signedData
        return None;
    }
    let explicit = outer_children.next()?;
    if !explicit.is_context(0) {
        return None;
    }
    let (signed_data, rest) = read_tlv(explicit.content)?;
    if !signed_data.is_universal(0x30) || !rest.is_empty() {
        return None;
    }
    let mut content = None;
    let mut certificates = Vec::new();
    let mut signer_count = 0;
    let mut signer_ids = BTreeSet::new();
    let mut digest_algorithms = Vec::new();
    let mut children = Children::new(signed_data.content);
    // version、digestAlgorithms、encapContentInfo，之后是可选的 [0] / [1]
    let _version = children.next()?;
    let digest_set = children.next()?;
    if digest_set.is_universal(0x31) {
        for algorithm in Children::new(digest_set.content) {
            if algorithm.is_universal(0x30)
                && let Some(oid) = algorithm.content.first().and_then(|_| {
                    Children::new(algorithm.content)
                        .next()
                        .filter(|inner| inner.is_universal(0x06))
                        .and_then(|inner| oid_string(inner.content))
                })
            {
                digest_algorithms.push(oid);
            }
        }
    }
    let encap = children.next()?;
    if encap.is_universal(0x30) {
        let mut encap_children = Children::new(encap.content);
        let _content_oid = encap_children.next()?;
        if let Some(explicit) = encap_children.next()
            && explicit.is_context(0)
        {
            let (inner, _) = read_tlv(explicit.content)?;
            if inner.is_universal(0x04) {
                content = Some(inner.content);
            } else if inner.is_context(0) || inner.is_universal(0x24) {
                // 构造型 OCTET STRING：把各段的字节接起来需要分配；mobileprovision 不用这种形态
                return None;
            }
        }
    }
    for child in children {
        if child.is_context(0) {
            for entry in Children::new(child.content) {
                if entry.is_universal(0x30) {
                    certificates.push(entry.raw);
                }
            }
        } else if child.is_context(1) {
            // CRL，忽略
        } else if child.is_universal(0x31) {
            signer_count = Children::new(child.content).count();
            for signer in Children::new(child.content) {
                if !signer.is_universal(0x30) {
                    continue;
                }
                // SignerInfo: version INTEGER, sid, digestAlgorithm SEQUENCE
                let mut parts = Children::new(signer.content);
                let version = parts.next();
                let sid = parts.next();
                // 签署身份只来自具有签名算法和签名值的完整 SignerInfo。
                let mut signature = parts.clone();
                let _digest = signature.next();
                let algorithm = signature.next().and_then(|value| {
                    if value.is_context(0) {
                        signature.next()
                    } else {
                        Some(value)
                    }
                });
                if version.is_some_and(|v| v.is_universal(0x02))
                    && algorithm.is_some_and(|a| a.is_universal(0x30))
                    && signature
                        .next()
                        .is_some_and(|value| value.is_universal(0x04) && !value.content.is_empty())
                    && let Some(id) = sid.and_then(SignerId::read)
                {
                    signer_ids.insert(id);
                }
                if let Some(algorithm) = parts.next()
                    && algorithm.is_universal(0x30)
                    && let Some(first) = Children::new(algorithm.content).next()
                    && first.is_universal(0x06)
                    && let Some(oid) = oid_string(first.content)
                {
                    digest_algorithms.push(oid);
                }
            }
        }
    }
    Some(SignedData {
        content,
        certificates,
        signer_count,
        signer_ids,
        digest_algorithms,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// 测试用的最小 DER 编码器：短长度形式，足够构造证书外壳和 CMS。
    pub(crate) fn der(tag: u8, content: &[u8]) -> Vec<u8> {
        let mut out = vec![tag];
        if content.len() < 128 {
            out.push(content.len() as u8);
        } else if content.len() < 256 {
            out.extend_from_slice(&[0x81, content.len() as u8]);
        } else {
            out.push(0x82);
            out.extend_from_slice(&(content.len() as u16).to_be_bytes());
        }
        out.extend_from_slice(content);
        out
    }

    pub(crate) fn seq(parts: &[Vec<u8>]) -> Vec<u8> {
        der(0x30, &parts.concat())
    }

    pub(crate) fn oid(bytes: &[u8]) -> Vec<u8> {
        der(0x06, bytes)
    }

    // REQ: PRS-014（DER 遍历：长度、子项与 OID）
    #[test]
    fn prs_014_der_reader_handles_short_and_long_lengths() {
        let inner = der(0x02, &[0x2A]);
        let outer = seq(std::slice::from_ref(&inner));
        let (tlv, rest) = read_tlv(&outer).expect("TLV");
        assert!(tlv.is_universal(0x30));
        assert!(rest.is_empty());
        let children: Vec<Tlv> = Children::new(tlv.content).collect();
        assert_eq!(children.len(), 1);
        assert_eq!(children[0].content, &[0x2A]);
        // 长形式
        let long = der(0x04, &vec![7; 300]);
        let (tlv, _) = read_tlv(&long).expect("长形式");
        assert_eq!(tlv.content.len(), 300);
        // 越界与不定长
        assert!(read_tlv(&[0x04, 0x05, 1, 2]).is_none());
        assert!(read_tlv(&[0x04, 0x80, 0, 0]).is_none());
        // OID：1.2.840.113549.1.7.2
        let oid_value = [0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x02];
        assert_eq!(
            oid_string(&oid_value).as_deref(),
            Some("1.2.840.113549.1.7.2")
        );
    }

    // REQ: PRS-014（CMS SignedData：内层内容、证书、签名者个数）
    #[test]
    fn prs_014_cms_signed_data_extracts_content_and_certificates() {
        let cert = seq(&[der(0x02, &[1])]);
        // ContentInfo 的 contentType 必须是 signedData（1.2.840.113549.1.7.2）
        let content_oid = oid(&[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x02]);
        let data_oid = oid(&[0x2A, 0x86, 0x48, 0x86, 0xF7, 0x0D, 0x01, 0x07, 0x01]);
        let encap = seq(&[data_oid, der(0xA0, &der(0x04, b"<plist/>"))]);
        let digest_algorithm = seq(&[oid(&[0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01])]);
        let signed = seq(&[
            der(0x02, &[1]),
            der(0x31, &digest_algorithm.clone()),
            encap,
            der(0xA0, &cert),
            der(
                0x31,
                &seq(&[der(0x02, &[1]), seq(&[der(0x02, &[1])]), digest_algorithm]),
            ),
        ]);
        let cms = seq(&[content_oid, der(0xA0, &signed)]);
        let parsed = signed_data(&cms).expect("CMS");
        assert_eq!(parsed.content, Some(&b"<plist/>"[..]));
        assert_eq!(parsed.certificates, vec![cert.as_slice()]);
        assert_eq!(parsed.signer_count, 1);
        assert_eq!(parsed.digest_algorithms.len(), 2);
        // 不是 signedData
        assert!(signed_data(&seq(&[oid(&[0x2A, 0x03])])).is_none());
    }
}
