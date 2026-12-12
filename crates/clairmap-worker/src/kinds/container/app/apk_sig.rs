//! APK 签名证书的读取（ADR-0036 D70 第 3 点）：v1（`META-INF/*.RSA|DSA|EC` 的 PKCS#7）、v2 / v3（中央目录前的
//! APK 签名块）。只取证书元数据（主题、颁发者、序列号、有效期、SHA-256 指纹）与签名方案，**不验签**。
//!
//! 签名块格式（公开）：EOCD 之前是 `[u64 块大小][长度前缀的 ID-值对][u64 块大小]["APK Sig Block 42"]`。
//! v2 的值（ID 0x7109871a）与 v3 的值（ID 0xf05368c0）都是长度前缀（u32 LE）的签名者序列，签名者里的
//! `signed data` 再含 `certificates`（一串长度前缀的 DER 证书）。v3.1（0x1b93ad61）的结构不同，本版不解析，只在
//! `metadata` 里标出它存在。读取全部按输入长度核对；畸形输入跳过并不 panic。

use std::io::{Read, Seek, SeekFrom};

use crate::frame::{ConnError, IrSink};
use crate::kinds::text::blocks::BlockEmitter;

use super::{Acc, emit_meta};
use crate::kinds::container::input::{BlockSource, SeekableInput};

/// v2 签名块的 ID。
const V2_BLOCK_ID: u32 = 0x7109_871a;
/// v3 签名块的 ID。
const V3_BLOCK_ID: u32 = 0xf053_68c0;
/// v3.1 签名块的 ID（本版只识别）。
const V31_BLOCK_ID: u32 = 0x1b93_ad61;
/// EOCD 之前的签名块读取上限：真实包通常几十 KiB；超过这个量级按畸形处理。
const MAX_SIGNING_BLOCK: u64 = 64 << 20;
/// 一次读入的 v1 签名文件上限。
pub(crate) const MAX_V1_FILE: u64 = 8 << 20;
/// 定位 EOCD 时读取的尾部长度：注释最长 65535 字节 + 22 字节 EOCD。
const EOCD_SEARCH: u64 = 65_557 + 22;

/// v2 / v3 签名块里的一个证书。
pub(crate) struct BlockCertificate {
    /// `v2` 或 `v3`。
    pub(crate) scheme: &'static str,
    /// 证书 DER。
    pub(crate) der: Vec<u8>,
    pub(crate) signer: bool,
}

/// 扫描 EOCD 之前的 APK 签名块，返回 v2 / v3 的证书与 v3.1 是否存在。找不到签名块返回空。
pub(crate) fn signing_block_certificates<S: BlockSource>(
    source: &mut SeekableInput<S>,
) -> Option<BlockCertificates> {
    let cd_offset = eocd_cd_offset(source)?;
    let block = read_signing_block(source, cd_offset)?;
    let mut result = BlockCertificates::default();
    let mut pos = 8_usize; // 跳过块头的大小字段
    let pairs_end = block.len().checked_sub(24)?; // 结尾的大小字段与魔数
    while pos.checked_add(12)? <= pairs_end {
        let pair_len = usize::try_from(read_u64(&block, pos)?).ok()?;
        if pair_len < 4 {
            break;
        }
        let pair_end = pos.checked_add(8)?.checked_add(pair_len)?;
        if pair_end > pairs_end {
            break;
        }
        let id = read_u32(&block, pos + 8)?;
        let value = &block[pos + 12..pair_end];
        match id {
            V2_BLOCK_ID => parse_block_value(value, "v2", false, &mut result),
            V3_BLOCK_ID => parse_block_value(value, "v3", true, &mut result),
            V31_BLOCK_ID => result.has_v31 = true,
            _ => {}
        }
        pos = pair_end;
    }
    Some(result)
}

/// 签名块里读到的内容。
#[derive(Default)]
pub(crate) struct BlockCertificates {
    /// 按出现顺序的证书（v2 在前、v3 在后）。
    pub(crate) certificates: Vec<BlockCertificate>,
    /// 签名算法的 ID（如 0x0103），按出现顺序去重。
    pub(crate) algorithms: Vec<u32>,
    /// 有 v3.1 签名块（本版不解析）。
    pub(crate) has_v31: bool,
}

/// 找到 EOCD 并返回中央目录偏移；ZIP64（偏移 0xFFFFFFFF）不处理。
fn eocd_cd_offset<S: BlockSource>(source: &mut SeekableInput<S>) -> Option<u64> {
    let len = source.len();
    if len < 22 {
        return None;
    }
    let tail_len = len.min(EOCD_SEARCH);
    let start = len - tail_len;
    source.seek(SeekFrom::Start(start)).ok()?;
    let mut tail = vec![0_u8; usize::try_from(tail_len).ok()?];
    source.read_exact(&mut tail).ok()?;
    for index in (0..=tail.len().checked_sub(22)?).rev() {
        if tail[index..index + 4] != [0x50, 0x4B, 0x05, 0x06] {
            continue;
        }
        let comment_len = usize::from(read_u16(&tail, index + 20)?);
        if index + 22 + comment_len != tail.len() {
            continue;
        }
        let cd_offset = u64::from(read_u32(&tail, index + 16)?);
        if cd_offset == u64::from(u32::MAX) {
            return None;
        }
        return Some(cd_offset);
    }
    None
}

/// 读中央目录之前的签名块（含前后的两个大小字段与魔数）。
fn read_signing_block<S: BlockSource>(
    source: &mut SeekableInput<S>,
    cd_offset: u64,
) -> Option<Vec<u8>> {
    let footer_at = cd_offset.checked_sub(24)?;
    source.seek(SeekFrom::Start(footer_at)).ok()?;
    let mut footer = [0_u8; 24];
    source.read_exact(&mut footer).ok()?;
    if &footer[8..24] != b"APK Sig Block 42" {
        return None;
    }
    let size = read_u64(&footer, 0)?;
    let total = size.checked_add(8)?;
    if !(32..=MAX_SIGNING_BLOCK).contains(&total) || total > cd_offset {
        return None;
    }
    let start = cd_offset.checked_sub(total)?;
    source.seek(SeekFrom::Start(start)).ok()?;
    let mut block = vec![0_u8; usize::try_from(total).ok()?];
    source.read_exact(&mut block).ok()?;
    // 前后两个大小字段必须一致
    if read_u64(&block, 0)? != size {
        return None;
    }
    Some(block)
}

/// 解析一个 v2 / v3 块值。
fn parse_block_value(value: &[u8], scheme: &'static str, v3: bool, out: &mut BlockCertificates) {
    let Some(mut reader) = Reader::new(value) else {
        return;
    };
    let Some(signers) = reader.length_prefixed() else {
        return;
    };
    let Some(mut signers_reader) = Reader::new(signers) else {
        return;
    };
    while let Some(mut signer) = signers_reader.length_prefixed().and_then(Reader::new) {
        let Some(signed_data) = signer.length_prefixed() else {
            break;
        };
        if v3 {
            // v3 的签名者：signed data、minSdk、maxSdk、signatures、public key
            if signer.u32().is_none() || signer.u32().is_none() {
                break;
            }
        }
        let Some(signatures) = signer.length_prefixed() else {
            break;
        };
        let Some(public_key) = signer.length_prefixed() else {
            break;
        };
        let Some(mut signed) = Reader::new(signed_data) else {
            continue;
        };
        let Some(_digests) = signed.length_prefixed() else {
            continue;
        };
        let Some(certificates) = signed.length_prefixed() else {
            continue;
        };
        let Some(mut certificates_reader) = Reader::new(certificates) else {
            continue;
        };
        let mut leaf = true;
        while let Some(cert) = certificates_reader.length_prefixed() {
            out.certificates.push(BlockCertificate {
                scheme,
                der: cert.to_vec(),
                signer: leaf
                    && !signatures.is_empty()
                    && super::cert::has_public_key(cert, public_key),
            });
            leaf = false;
        }
        // 签名算法 ID（Signatures: 长度前缀的 [u32 算法 ID + 签名]）
        if let Some(mut signatures) = Reader::new(signatures) {
            while let Some(signature) = signatures.length_prefixed() {
                if let Some(id) = read_u32(signature, 0)
                    && !out.algorithms.contains(&id)
                {
                    out.algorithms.push(id);
                }
            }
        }
    }
}

/// 读取 v1 签名文件（`META-INF/*.RSA|DSA|EC`）里的证书。由调用方给出文件内容与成员名。
pub(crate) fn v1_certificates(data: &[u8]) -> Vec<Vec<u8>> {
    super::der::signed_data(data).map_or_else(Vec::new, |signed| {
        signed
            .certificates
            .into_iter()
            .filter(|der| super::cert::fields(der).is_some())
            .map(<[u8]>::to_vec)
            .collect()
    })
}

pub(crate) fn v1_signers(data: &[u8]) -> Vec<(&[u8], bool)> {
    super::cert::pkcs7_certificates(data)
}

/// 发一个证书的 `metadata`（主题、颁发者、序列号、有效期、SHA-256 指纹）。
pub(crate) fn emit_certificate<Sink: IrSink>(
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
    scheme: &str,
    certificate: (&[u8], bool),
    member: &str,
) -> Result<(), ConnError> {
    let (der, signer) = certificate;
    let Some(fields) = super::cert::fields(der) else {
        acc.partial();
        return Ok(());
    };
    let prefix = format!("android.signature.{scheme}.certificate");
    emit_meta(
        emitter,
        sink,
        acc,
        format!("{prefix}.subject"),
        fields.subject,
        member,
    )?;
    emit_meta(
        emitter,
        sink,
        acc,
        format!("{prefix}.issuer"),
        fields.issuer,
        member,
    )?;
    emit_meta(
        emitter,
        sink,
        acc,
        format!("{prefix}.serial"),
        fields.serial,
        member,
    )?;
    emit_meta(
        emitter,
        sink,
        acc,
        format!("{prefix}.validity"),
        fields.validity,
        member,
    )?;
    let role = if signer { ".signer" } else { "" };
    emit_meta(
        emitter,
        sink,
        acc,
        format!("android.signature.{scheme}{role}.certificate.sha256_fingerprint"),
        fields.sha256,
        member,
    )
}

/// 发签名方案的汇总：方案名、证书数、算法。`scheme` 是 `v1` / `v2` / `v3`。
pub(crate) fn emit_scheme_summary<Sink: IrSink>(
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
    scheme: &str,
    certificates: usize,
    algorithms: &[u32],
    member: &str,
) -> Result<(), ConnError> {
    emit_meta(
        emitter,
        sink,
        acc,
        "android.signature.scheme",
        scheme,
        member,
    )?;
    emit_meta(
        emitter,
        sink,
        acc,
        format!("android.signature.{scheme}.certificate_count"),
        certificates.to_string(),
        member,
    )?;
    for algorithm in algorithms {
        emit_meta(
            emitter,
            sink,
            acc,
            format!("android.signature.{scheme}.algorithm"),
            format!("0x{algorithm:04x}"),
            member,
        )?;
    }
    Ok(())
}

/// 一个 u32 长度前缀的读取器。
struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Option<Self> {
        Some(Self { data, pos: 0 })
    }

    fn u32(&mut self) -> Option<u32> {
        let value = read_u32(self.data, self.pos)?;
        self.pos = self.pos.checked_add(4)?;
        Some(value)
    }

    fn length_prefixed(&mut self) -> Option<&'a [u8]> {
        let len = usize::try_from(self.u32()?).ok()?;
        let end = self.pos.checked_add(len)?;
        let slice = self.data.get(self.pos..end)?;
        self.pos = end;
        Some(slice)
    }
}

fn read_u16(data: &[u8], at: usize) -> Option<u16> {
    let bytes = data.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn read_u32(data: &[u8], at: usize) -> Option<u32> {
    let bytes = data.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn read_u64(data: &[u8], at: usize) -> Option<u64> {
    let bytes = data.get(at..at.checked_add(8)?)?;
    Some(u64::from_le_bytes(bytes.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emit::IrEmitter;
    use crate::emit::tests::{MemorySink, decode_blocks, limits};
    use crate::kinds::container::app::tests::MemorySource;
    use crate::kinds::container::input::SeekableInput;
    use crate::kinds::text::blocks::BlockEmitter;
    use clairmap_contracts::ir::BlockKind;

    fn length_prefixed(value: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&(value.len() as u32).to_le_bytes());
        out.extend_from_slice(value);
        out
    }

    /// 构造一个 v2 签名块（一个签名者，两张同公钥证书）与空 ZIP 的 EOCD。
    fn v2_apk(cert: &[u8]) -> Vec<u8> {
        use x509_parser::prelude::{FromDer, X509Certificate};
        let (_, parsed) = X509Certificate::from_der(cert).expect("证书");
        let mut certificates = length_prefixed(cert);
        certificates.extend(length_prefixed(cert));
        let mut signed_data = Vec::new();
        signed_data.extend_from_slice(&0_u32.to_le_bytes()); // digests 为空
        signed_data.extend_from_slice(&length_prefixed(&certificates));
        signed_data.extend_from_slice(&0_u32.to_le_bytes()); // additional attributes 为空
        let mut signature = Vec::new();
        signature.extend_from_slice(&0x0103_u32.to_le_bytes()); // RSASSA-PKCS1-v1_5 SHA2-256
        signature.extend_from_slice(b"signature");
        let signer = {
            let mut signer = Vec::new();
            signer.extend_from_slice(&length_prefixed(&signed_data));
            signer.extend_from_slice(&length_prefixed(&length_prefixed(&signature)));
            signer.extend_from_slice(&length_prefixed(parsed.public_key().raw));
            signer
        };
        let signers = length_prefixed(&signer);
        let mut value = Vec::new();
        value.extend_from_slice(&length_prefixed(&signers));
        let mut pairs = Vec::new();
        pairs.extend_from_slice(&((4 + value.len()) as u64).to_le_bytes());
        pairs.extend_from_slice(&V2_BLOCK_ID.to_le_bytes());
        pairs.extend_from_slice(&value);
        let size = (pairs.len() + 8 + 16) as u64;
        let mut block = Vec::new();
        block.extend_from_slice(&size.to_le_bytes());
        block.extend_from_slice(&pairs);
        block.extend_from_slice(&size.to_le_bytes());
        block.extend_from_slice(b"APK Sig Block 42");
        let cd_offset = block.len() as u32;
        let mut apk = block;
        // 空的中央目录 + EOCD
        apk.extend_from_slice(&0x0605_4b50_u32.to_le_bytes());
        apk.extend_from_slice(&0_u16.to_le_bytes());
        apk.extend_from_slice(&0_u16.to_le_bytes());
        apk.extend_from_slice(&0_u16.to_le_bytes());
        apk.extend_from_slice(&0_u16.to_le_bytes());
        apk.extend_from_slice(&0_u32.to_le_bytes()); // cd size
        apk.extend_from_slice(&cd_offset.to_le_bytes());
        apk.extend_from_slice(&0_u16.to_le_bytes()); // comment len
        apk
    }

    // REQ: PRS-014（APK v2 签名块：证书、签名方案与算法）
    #[test]
    fn prs_014_apk_v2_signing_block_yields_certificates_without_verifying() {
        let cert = crate::kinds::container::app::tests::test_certificate_der();
        let apk = v2_apk(&cert);
        let mut source = SeekableInput::new(
            MemorySource::new(apk.clone()),
            apk.len() as u64,
            65_536,
            1 << 20,
        );
        let found = signing_block_certificates(&mut source).expect("签名块");
        assert_eq!(found.certificates.len(), 2);
        assert!(found.certificates[0].signer);
        assert!(!found.certificates[1].signer);
        assert_eq!(found.certificates[0].scheme, "v2");
        assert_eq!(found.certificates[0].der, cert);
        assert_eq!(found.algorithms, vec![0x0103]);

        let limits = limits();
        let mut sink = MemorySink {
            max_frame: limits.max_frame as usize,
            ..MemorySink::default()
        };
        let mut emitter = IrEmitter::new(&limits);
        let mut acc = Acc::default();
        {
            let mut blocks = BlockEmitter::new(&mut emitter);
            emit_scheme_summary(
                &mut blocks,
                &mut sink,
                &mut acc,
                "v2",
                1,
                &found.algorithms,
                "APK Signing Block",
            )
            .expect("summary");
            emit_certificate(
                &mut blocks,
                &mut sink,
                &mut acc,
                "v2",
                (&found.certificates[0].der, found.certificates[0].signer),
                "APK Signing Block",
            )
            .expect("certificate");
        }
        let _ = emitter.finish(&mut sink).expect("finish");
        let blocks = decode_blocks(&sink.frames);
        assert!(blocks.iter().any(|block| matches!(
            &block.kind,
            BlockKind::Metadata { name } if name == "android.signature.scheme" && block.text == "v2"
        )));
        assert!(blocks.iter().any(|block| matches!(
            &block.kind,
            BlockKind::Metadata { name } if name == "android.signature.v2.signer.certificate.sha256_fingerprint" && block.text.len() == 64
        )));
    }

    // REQ: PRS-014（畸形签名块不 panic；空 EOCD 没有签名块）
    #[test]
    fn prs_014_malformed_signing_blocks_are_ignored() {
        let cert = crate::kinds::container::app::tests::test_certificate_der();
        let good = v2_apk(&cert);
        for cut in 0..good.len() {
            let mut source = SeekableInput::new(
                MemorySource::new(good[..cut].to_vec()),
                cut as u64,
                4096,
                1 << 20,
            );
            let _ = signing_block_certificates(&mut source);
        }
        // 只有 EOCD 的空 ZIP：没有签名块
        let mut empty = vec![0x50, 0x4b, 0x05, 0x06];
        empty.extend_from_slice(&[0; 18]);
        let mut source = SeekableInput::new(
            MemorySource::new(empty.clone()),
            empty.len() as u64,
            4096,
            1 << 20,
        );
        assert!(signing_block_certificates(&mut source).is_none());
    }
}
