//! `clairmap.keys` 的 JKS / JCEKS 部分（ADR-0036 D66 第 4 点）：Java 密钥库，魔数 `FE ED FE ED`（JKS）与
//! `CE CE CE CE`（JCEKS）。
//!
//! 不带口令能读到的部分：条目别名、类型、时间戳、**明文证书**（信任证书条目与私钥条目的证书链）。私钥本身在 JKS 里
//! 用口令保护，JCEKS 的秘密钥是密封对象：只标记 `encrypted`，**不尝试破解**。
//!
//! 所有长度都按输入剩余字节检查过才分配（构造出来的超大长度不会导致大分配）；条目数与证书链长度都有上限。

use clairmap_contracts::ir::{Locator, QualityFlag};

use super::{Acc, emit_certificate, emit_metadata};
use crate::frame::{ConnError, IrSink};
use crate::kinds::text::blocks::BlockEmitter;

/// JKS 的魔数。
const MAGIC_JKS: &[u8; 4] = b"\xFE\xED\xFE\xED";
/// JCEKS 的魔数（与 JKS 不同的密钥保护实现）。
const MAGIC_JCEKS: &[u8; 4] = b"\xCE\xCE\xCE\xCE";

/// 一个密钥库里最多处理的条目数。
const MAX_ENTRIES: u32 = 100_000;

/// 一个条目最多处理的证书链长度。
const MAX_CHAIN: u32 = 10_000;

/// 是不是 JKS / JCEKS（只看魔数）。
pub(crate) fn is_jks(raw: &[u8]) -> bool {
    raw.starts_with(MAGIC_JKS) || raw.starts_with(MAGIC_JCEKS)
}

/// 解析一个密钥库。魔数不对时什么都不做（调用方只在 [`is_jks`] 之后调用）。
pub(crate) fn parse<Sink: IrSink>(
    raw: &[u8],
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<(), ConnError> {
    let jceks = raw.starts_with(MAGIC_JCEKS);
    let mut cursor = Cursor {
        data: raw,
        offset: 0,
    };
    let _magic = cursor.take(4);
    emit_metadata(
        emitter,
        sink,
        "jks.format",
        if jceks { "jceks" } else { "jks" },
        Locator::default(),
        None,
        acc,
    )?;
    let Some(version) = cursor.u32() else {
        acc.flag(QualityFlag::PartialFailure);
        return Ok(());
    };
    let Some(count) = cursor.u32() else {
        acc.flag(QualityFlag::PartialFailure);
        return Ok(());
    };
    emit_metadata(
        emitter,
        sink,
        "jks.version",
        version.to_string(),
        Locator::default(),
        None,
        acc,
    )?;
    emit_metadata(
        emitter,
        sink,
        "jks.entries",
        count.to_string(),
        Locator::default(),
        None,
        acc,
    )?;
    let mut index = 0u32;
    while index < count && index < MAX_ENTRIES {
        let Some(tag) = cursor.u32() else {
            acc.flag(QualityFlag::PartialFailure);
            return Ok(());
        };
        let keep_going = match tag {
            1 => private_entry(&mut cursor, index, emitter, sink, acc)?,
            2 => trusted_entry(&mut cursor, index, emitter, sink, acc)?,
            3 if jceks => secret_entry(&mut cursor, index, emitter, sink, acc)?,
            other => {
                emit_metadata(
                    emitter,
                    sink,
                    format!("jks.entry[{index}].type"),
                    format!("unknown({other})"),
                    Locator::default(),
                    None,
                    acc,
                )?;
                acc.flag(QualityFlag::PartialFailure);
                false
            }
        };
        if !keep_going {
            // 条目没读完（截断或结构不符）
            acc.flag(QualityFlag::PartialFailure);
            return Ok(());
        }
        index = index.saturating_add(1);
    }
    if index < count {
        // 超过上限：其余条目略去
        acc.flag(QualityFlag::Truncated);
    }
    Ok(())
}

/// 私钥条目（tag 1）：别名、时间戳、受保护的私钥、证书链（明文证书）。
fn private_entry<Sink: IrSink>(
    cursor: &mut Cursor<'_>,
    index: u32,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<bool, ConnError> {
    let Some(alias) = cursor.utf() else {
        return Ok(false);
    };
    let Some(timestamp) = cursor.u64() else {
        return Ok(false);
    };
    entry_metadata(emitter, sink, index, &alias, "private_key", timestamp, acc)?;
    emit_metadata(
        emitter,
        sink,
        format!("jks.entry[{index}].encrypted"),
        "true",
        Locator::default(),
        None,
        acc,
    )?;
    acc.flag(QualityFlag::Encrypted);
    let Some(key_len) = cursor.u32() else {
        return Ok(false);
    };
    if cursor
        .take(usize::try_from(key_len).unwrap_or(usize::MAX))
        .is_none()
    {
        return Ok(false);
    }
    let Some(chain_len) = cursor.u32() else {
        return Ok(false);
    };
    let mut certificates = 0u32;
    for _ in 0..chain_len.min(MAX_CHAIN) {
        if !certificate_entry(cursor, emitter, sink, acc)? {
            return Ok(false);
        }
        certificates = certificates.saturating_add(1);
    }
    emit_metadata(
        emitter,
        sink,
        format!("jks.entry[{index}].certificates"),
        certificates.to_string(),
        Locator::default(),
        None,
        acc,
    )?;
    Ok(true)
}

/// 信任证书条目（tag 2）：别名、时间戳、证书类型、明文证书。
fn trusted_entry<Sink: IrSink>(
    cursor: &mut Cursor<'_>,
    index: u32,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<bool, ConnError> {
    let Some(alias) = cursor.utf() else {
        return Ok(false);
    };
    let Some(timestamp) = cursor.u64() else {
        return Ok(false);
    };
    entry_metadata(
        emitter,
        sink,
        index,
        &alias,
        "trusted_certificate",
        timestamp,
        acc,
    )?;
    certificate_entry(cursor, emitter, sink, acc)
}

/// JCEKS 的秘密钥条目（tag 3）：别名、时间戳、密封对象（跳过，不尝试解密）。
fn secret_entry<Sink: IrSink>(
    cursor: &mut Cursor<'_>,
    index: u32,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<bool, ConnError> {
    let Some(alias) = cursor.utf() else {
        return Ok(false);
    };
    let Some(timestamp) = cursor.u64() else {
        return Ok(false);
    };
    entry_metadata(emitter, sink, index, &alias, "secret_key", timestamp, acc)?;
    emit_metadata(
        emitter,
        sink,
        format!("jks.entry[{index}].encrypted"),
        "true",
        Locator::default(),
        None,
        acc,
    )?;
    acc.flag(QualityFlag::Encrypted);
    let Some(len) = cursor.u32() else {
        return Ok(false);
    };
    Ok(cursor
        .take(usize::try_from(len).unwrap_or(usize::MAX))
        .is_some())
}

/// 条目公共的属性块。
fn entry_metadata<Sink: IrSink>(
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    index: u32,
    alias: &str,
    kind: &str,
    timestamp: u64,
    acc: &mut Acc,
) -> Result<(), ConnError> {
    emit_metadata(
        emitter,
        sink,
        format!("jks.entry[{index}].alias"),
        alias,
        Locator::default(),
        None,
        acc,
    )?;
    emit_metadata(
        emitter,
        sink,
        format!("jks.entry[{index}].type"),
        kind,
        Locator::default(),
        None,
        acc,
    )?;
    emit_metadata(
        emitter,
        sink,
        format!("jks.entry[{index}].timestamp_ms"),
        timestamp.to_string(),
        Locator::default(),
        None,
        acc,
    )?;
    Ok(())
}

/// 一个证书：类型名、长度、DER。
fn certificate_entry<Sink: IrSink>(
    cursor: &mut Cursor<'_>,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<bool, ConnError> {
    let Some(_cert_type) = cursor.utf() else {
        return Ok(false);
    };
    let Some(len) = cursor.u32() else {
        return Ok(false);
    };
    let Some(der) = cursor.take(usize::try_from(len).unwrap_or(usize::MAX)) else {
        return Ok(false);
    };
    emit_certificate(der, Locator::default(), None, emitter, sink, acc)?;
    Ok(true)
}

/// 一个带长度的读取游标：每一次取都检查剩余字节。
struct Cursor<'a> {
    data: &'a [u8],
    offset: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let end = self.offset.checked_add(len)?;
        let slice = self.data.get(self.offset..end)?;
        self.offset = end;
        Some(slice)
    }

    fn u16(&mut self) -> Option<u16> {
        let bytes = self.take(2)?;
        Some(u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    fn u32(&mut self) -> Option<u32> {
        let bytes = self.take(4)?;
        Some(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn u64(&mut self) -> Option<u64> {
        let bytes = self.take(8)?;
        Some(u64::from_be_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]))
    }

    /// Java 的 `writeUTF`：两字节长度 + 修改过的 UTF-8。
    fn utf(&mut self) -> Option<String> {
        let len = usize::from(self.u16()?);
        Some(modified_utf8(self.take(len)?))
    }
}

/// 修改过的 UTF-8：`C0 80` 是 NUL，其余与 UTF-8 相同（补充字符的 CESU-8 代理对会被替换成 U+FFFD，
/// 别名里极少见）。
fn modified_utf8(bytes: &[u8]) -> String {
    let mut cleaned = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == 0xC0 && bytes.get(i + 1) == Some(&0x80) {
            cleaned.push(0);
            i += 2;
        } else {
            cleaned.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&cleaned).into_owned()
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::ir::BlockKind;
    use clairmap_contracts::worker::WireBlock;

    use super::*;
    use crate::emit::IrEmitter;
    use crate::emit::tests::{MemorySink, decode_blocks};
    use crate::kinds::text::keys::der::tests::self_signed_certificate;

    fn put_u16(out: &mut Vec<u8>, value: u16) {
        out.extend_from_slice(&value.to_be_bytes());
    }

    fn put_u32(out: &mut Vec<u8>, value: u32) {
        out.extend_from_slice(&value.to_be_bytes());
    }

    fn put_utf(out: &mut Vec<u8>, text: &str) {
        put_u16(out, u16::try_from(text.len()).expect("短别名"));
        out.extend_from_slice(text.as_bytes());
    }

    fn put_cert(out: &mut Vec<u8>, cert: &[u8]) {
        put_utf(out, "X.509");
        put_u32(out, u32::try_from(cert.len()).expect("证书长度"));
        out.extend_from_slice(cert);
    }

    fn run(input: &[u8]) -> (Vec<WireBlock>, Acc) {
        let task = crate::kinds::text::keys::tests::task_for(input, None);
        let mut sink = MemorySink {
            max_frame: task.limits.max_frame as usize,
            ..MemorySink::default()
        };
        let mut emitter = IrEmitter::new(&task.limits);
        let mut acc = Acc::default();
        {
            let mut blocks = BlockEmitter::new(&mut emitter);
            parse(input, &mut blocks, &mut sink, &mut acc).expect("parse");
        }
        let _ = emitter.finish(&mut sink);
        (decode_blocks(&sink.frames), acc)
    }

    fn metadata<'a>(blocks: &'a [WireBlock], name: &str) -> Option<&'a str> {
        blocks.iter().find_map(|block| match &block.kind {
            BlockKind::Metadata { name: field } if field == name => Some(block.text.as_str()),
            _ => None,
        })
    }

    #[test]
    fn prs_003_jks_trusted_certificate_is_extracted_without_password() {
        let cert = self_signed_certificate();
        let mut jks = Vec::new();
        jks.extend_from_slice(MAGIC_JKS);
        put_u32(&mut jks, 2);
        put_u32(&mut jks, 1);
        put_u32(&mut jks, 2);
        put_utf(&mut jks, "mycert");
        jks.extend_from_slice(&1_700_000_000_000u64.to_be_bytes());
        put_cert(&mut jks, &cert);
        assert!(is_jks(&jks));
        let (blocks, acc) = run(&jks);
        assert!(!acc.quality.contains(&QualityFlag::Encrypted));
        assert!(!acc.quality.contains(&QualityFlag::PartialFailure));
        assert_eq!(metadata(&blocks, "jks.version"), Some("2"));
        assert_eq!(metadata(&blocks, "jks.entry[0].alias"), Some("mycert"));
        assert_eq!(
            metadata(&blocks, "jks.entry[0].type"),
            Some("trusted_certificate")
        );
        assert_eq!(
            metadata(&blocks, "certificate.subject"),
            Some("CN=test.example")
        );
    }

    #[test]
    fn prs_007_jks_private_key_entry_is_marked_encrypted_and_chain_certs_are_read() {
        let cert = self_signed_certificate();
        let mut jks = Vec::new();
        jks.extend_from_slice(MAGIC_JKS);
        put_u32(&mut jks, 2);
        put_u32(&mut jks, 1);
        put_u32(&mut jks, 1);
        put_utf(&mut jks, "server-key");
        jks.extend_from_slice(&1_700_000_000_000u64.to_be_bytes());
        put_u32(&mut jks, 8);
        jks.extend_from_slice(&[0xDEu8, 0xAD, 0xBE, 0xEF, 1, 2, 3, 4]);
        put_u32(&mut jks, 1);
        put_cert(&mut jks, &cert);
        let (blocks, acc) = run(&jks);
        assert!(acc.quality.contains(&QualityFlag::Encrypted));
        assert_eq!(metadata(&blocks, "jks.entry[0].type"), Some("private_key"));
        assert_eq!(metadata(&blocks, "jks.entry[0].encrypted"), Some("true"));
        assert_eq!(metadata(&blocks, "jks.entry[0].certificates"), Some("1"));
        assert_eq!(
            metadata(&blocks, "certificate.subject"),
            Some("CN=test.example")
        );
    }

    #[test]
    fn prs_007_jceks_secret_key_entry_is_marked_encrypted() {
        let mut jceks = Vec::new();
        jceks.extend_from_slice(MAGIC_JCEKS);
        put_u32(&mut jceks, 2);
        put_u32(&mut jceks, 1);
        put_u32(&mut jceks, 3);
        put_utf(&mut jceks, "secret");
        jceks.extend_from_slice(&0u64.to_be_bytes());
        put_u32(&mut jceks, 4);
        jceks.extend_from_slice(&[1u8, 2, 3, 4]);
        let (blocks, acc) = run(&jceks);
        assert!(acc.quality.contains(&QualityFlag::Encrypted));
        assert_eq!(metadata(&blocks, "jks.format"), Some("jceks"));
        assert_eq!(metadata(&blocks, "jks.entry[0].type"), Some("secret_key"));
    }

    #[test]
    fn prs_003_truncated_jks_reports_partial_failure_without_panic() {
        let mut jks = Vec::new();
        jks.extend_from_slice(MAGIC_JKS);
        put_u32(&mut jks, 2);
        put_u32(&mut jks, 3);
        put_u32(&mut jks, 1);
        put_utf(&mut jks, "a");
        // 缺时间戳与其余内容
        let (_, acc) = run(&jks);
        assert!(acc.quality.contains(&QualityFlag::PartialFailure));
        // 声明了超大长度：不分配、不 panic
        let mut huge = Vec::new();
        huge.extend_from_slice(MAGIC_JKS);
        put_u32(&mut huge, 2);
        put_u32(&mut huge, 1);
        put_u32(&mut huge, 1);
        put_u16(&mut huge, 0xFFFF);
        huge.extend_from_slice(b"x");
        let (_, acc) = run(&huge);
        assert!(acc.quality.contains(&QualityFlag::PartialFailure));
    }
}
