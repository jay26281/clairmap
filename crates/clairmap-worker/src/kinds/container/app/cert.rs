//! 证书元数据的提取（ADR-0036 D70 第 3、4 点、D66 第 4 点）：签名证书的主题、颁发者、序列号、有效期与 SHA-256 指纹，
//! 与 `clairmap.keys` 的写法一致（`x509_parser` 解析、指纹只算 SHA-256、十六进制小写）。只取元数据，**不验签**。

use sha2::{Digest, Sha256};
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

/// 从 PKCS#7 SignedData 里取出全部证书的 DER（apk v1 签名文件）。不是 PKCS#7 时返回空。
pub(crate) fn pkcs7_certificates(der: &[u8]) -> Vec<Vec<u8>> {
    let Some(signed) = super::der::signed_data(der) else {
        return Vec::new();
    };
    signed
        .certificates
        .into_iter()
        .filter(|cert| fields(cert).is_some())
        .map(<[u8]>::to_vec)
        .collect()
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
