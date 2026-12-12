//! 证书元数据的提取（ADR-0036 D70 第 3、4 点、D66 第 4 点）：签名证书的主题、颁发者、序列号、有效期与 SHA-256 指纹，
//! 与 `clairmap.keys` 的写法一致（`x509_parser` 解析、指纹只算 SHA-256、十六进制小写）。只取元数据，**不验签**。

use std::collections::BTreeMap;

use sha2::{Digest, Sha256};
use x509_parser::extensions::ParsedExtension;
use x509_parser::prelude::{FromDer, X509Certificate};

use crate::input::hex;

/// 一个证书的要点。字段的文本形式与 `clairmap.keys` 的 `certificate.*` `metadata` 一致。
pub(crate) struct CertFields {
    pub(crate) subject: String,
    pub(crate) issuer: String,
    pub(crate) serial: String,
    pub(crate) validity: String,
    pub(crate) sha256: String,
}

/// 解析 DER 证书；结构不对返回 `None`。
pub(crate) fn fields(der: &[u8]) -> Option<CertFields> {
    let (rest, cert) = X509Certificate::from_der(der).ok()?;
    if !rest.is_empty() {
        return None;
    }
    let tbs = &cert.tbs_certificate;
    let mut hasher = Sha256::new();
    hasher.update(der);
    Some(CertFields {
        subject: tbs.subject().to_string(),
        issuer: tbs.issuer().to_string(),
        serial: tbs.raw_serial_as_string(),
        validity: format!(
            "{} .. {}",
            tbs.validity().not_before,
            tbs.validity().not_after
        ),
        sha256: hex(&hasher.finalize()),
    })
}

/// 从 APK v1 的 SignedData 读取证书，并标记可唯一回指的签署者。
pub(crate) fn pkcs7_certificates(der: &[u8]) -> Vec<(&[u8], bool)> {
    use super::der::SignerId;

    let Some(signed) = super::der::signed_data(der) else {
        return Vec::new();
    };
    let mut counts = BTreeMap::new();
    let mut certificates = Vec::new();
    for bytes in signed.certificates {
        let Ok(([], cert)) = X509Certificate::from_der(bytes) else {
            continue;
        };
        let mut key_ids = cert
            .extensions()
            .iter()
            .filter_map(|ext| match ext.parsed_extension() {
                ParsedExtension::SubjectKeyIdentifier(id) => Some(id.0),
                _ => None,
            });
        let serial_id = issuer_and_serial(bytes);
        let key_id = key_ids
            .next()
            .filter(|_| key_ids.next().is_none())
            .map(SignerId::SubjectKeyIdentifier);
        let ids =
            [serial_id, key_id].map(|id| id.and_then(|id| signed.signer_ids.get(&id).copied()));
        for id in ids.iter().flatten() {
            *counts.entry(*id).or_insert(0_usize) += 1;
        }
        certificates.push((bytes, ids));
    }
    certificates
        .into_iter()
        .map(|(bytes, ids)| {
            let signer = ids
                .into_iter()
                .flatten()
                .any(|id| counts.get(&id) == Some(&1));
            (bytes, signer)
        })
        .collect()
}

/// 证书已经过 X.509 结构校验。这里直接从 DER 借出颁发者和序列号。
fn issuer_and_serial(der: &[u8]) -> Option<super::der::SignerId<'_>> {
    use super::der::{Children, SignerId, read_tlv};
    let (cert, _) = read_tlv(der)?;
    let (tbs, _) = read_tlv(cert.content)?;
    let mut fields = Children::new(tbs.content);
    let first = fields.next()?;
    let serial = if first.is_context(0) {
        fields.next()?
    } else {
        first
    };
    let _algorithm = fields.next()?;
    let issuer = fields.next()?;
    Some(SignerId::IssuerAndSerial {
        issuer: issuer.raw,
        serial: serial.content,
    })
}

/// v2/v3 的叶证书应与同一个 Signer 记录携带的公钥一致。
pub(crate) fn has_public_key(der: &[u8], key: &[u8]) -> bool {
    X509Certificate::from_der(der)
        .is_ok_and(|(rest, cert)| rest.is_empty() && cert.public_key().raw == key)
}

#[cfg(test)]
mod tests {
    use super::*;

    // REQ: PRS-014（证书元数据：主题、颁发者、有效期与 SHA-256 指纹）
    #[test]
    fn prs_014_certificate_fields_match_the_keys_parser_format() {
        let cert = crate::kinds::container::app::tests::test_certificate_der();
        let parsed = fields(&cert).expect("证书");
        assert!(parsed.subject.contains("CN="), "{}", parsed.subject);
        assert!(parsed.issuer.contains("CN="), "{}", parsed.issuer);
        assert!(parsed.validity.contains(" .. "), "{}", parsed.validity);
        assert_eq!(parsed.sha256.len(), 64);
        assert!(
            parsed
                .sha256
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
        // 不是证书
        assert!(fields(b"not a cert").is_none());
    }
}
