//! 整体加密的 OOXML 的测试（PRS-006 的提前部分，ADR-0038 D87 第 4 点）。加密的一侧在这里按 [MS-OFFCRYPTO] 自写
//! （Agile 与 Standard），用 `cfb` 封进 OLE；另有语料里的加密 docx / xlsx（`testdata/tools/fmtkit/ooxml_encrypt.py`
//! 生成，独立的 Python 实现）。

use std::io::{Cursor, Write};

use aes::cipher::consts::U16;
use aes::cipher::{
    Array, BlockCipherEncrypt, BlockModeEncrypt, KeyInit, KeyIvInit, block_padding::NoPadding,
};
use base64::Engine as _;
use clairmap_contracts::ir::{BlockKind, QualityFlag};
use clairmap_contracts::worker::{
    DoneStatus, FrameKind, IrHead, MagicFamily, Task, TaskKind, WireBlock,
};
use hmac::{Hmac, Mac};
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha384, Sha512};

use super::super::office::test_support::{MemoryChildren, rels_xml, zip_of};
use super::super::passwords::Candidates;
use super::super::{HeadSink, Outcome, ParserContext, Route};
use super::crypto::{InfoError, SEGMENT, Scheme};
use crate::emit::IrEmitter;
use crate::emit::tests::{MemorySink, decode_blocks, limits};
use crate::frame::ConnError;
use crate::kinds::container::input::{SeekableInput, SliceSource, single_read_max};
use crate::kinds::text::blocks::BlockEmitter;

impl HeadSink for MemorySink {
    fn send_head(&mut self, head: &IrHead) -> Result<(), ConnError> {
        self.frames.push((
            FrameKind::IrHead,
            serde_json::to_vec(head).expect("ir-head"),
        ));
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// 加密的一侧（只在测试里）
// ---------------------------------------------------------------------------

const BLOCK_VERIFIER_INPUT: [u8; 8] = [0xfe, 0xa7, 0xd2, 0x76, 0x3b, 0x4b, 0x9e, 0x79];
const BLOCK_VERIFIER_VALUE: [u8; 8] = [0xd7, 0xaa, 0x0f, 0x6d, 0x30, 0x61, 0x34, 0x4e];
const BLOCK_KEY_VALUE: [u8; 8] = [0x14, 0x6e, 0x0b, 0xe7, 0xab, 0xac, 0xd0, 0xd6];
const BLOCK_HMAC_KEY: [u8; 8] = [0x5f, 0xb2, 0xad, 0x01, 0x0c, 0xb9, 0xe1, 0xf6];
const BLOCK_HMAC_VALUE: [u8; 8] = [0xa0, 0x67, 0x7f, 0x02, 0xb2, 0x2c, 0x84, 0x33];

fn hash(name: &str, parts: &[&[u8]]) -> Vec<u8> {
    fn with<D: Digest>(parts: &[&[u8]]) -> Vec<u8> {
        let mut hasher = D::new();
        for part in parts {
            hasher.update(part);
        }
        hasher.finalize().to_vec()
    }
    match name {
        "SHA1" => with::<Sha1>(parts),
        "SHA256" => with::<Sha256>(parts),
        "SHA384" => with::<Sha384>(parts),
        _ => with::<Sha512>(parts),
    }
}

fn hmac(name: &str, key: &[u8], data: &[u8]) -> Vec<u8> {
    fn with<M: Mac + KeyInit>(key: &[u8], data: &[u8]) -> Vec<u8> {
        let mut mac = <M as KeyInit>::new_from_slice(key).expect("HMAC 密钥");
        mac.update(data);
        mac.finalize().into_bytes().to_vec()
    }
    match name {
        "SHA1" => with::<Hmac<Sha1>>(key, data),
        "SHA256" => with::<Hmac<Sha256>>(key, data),
        "SHA384" => with::<Hmac<Sha384>>(key, data),
        _ => with::<Hmac<Sha512>>(key, data),
    }
}

fn utf16(password: &str) -> Vec<u8> {
    password.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn spin(name: &str, salt: &[u8], password: &str, count: u32) -> Vec<u8> {
    let mut h = hash(name, &[salt, &utf16(password)]);
    for iterator in 0..count {
        h = hash(name, &[&iterator.to_le_bytes(), &h]);
    }
    h
}

fn fit(bytes: &[u8], len: usize) -> Vec<u8> {
    let mut out = bytes[..len.min(bytes.len())].to_vec();
    out.resize(len, 0x36);
    out
}

fn pad16(mut bytes: Vec<u8>) -> Vec<u8> {
    let len = bytes.len().div_ceil(16) * 16;
    bytes.resize(len, 0);
    bytes
}

fn cbc_encrypt(key: &[u8], iv: &[u8], data: &[u8]) -> Vec<u8> {
    let mut buf = pad16(data.to_vec());
    let len = buf.len();
    match key.len() {
        16 => cbc::Encryptor::<aes::Aes128>::new_from_slices(key, iv)
            .expect("密钥")
            .encrypt_padded::<NoPadding>(&mut buf, len)
            .map(|_| ()),
        24 => cbc::Encryptor::<aes::Aes192>::new_from_slices(key, iv)
            .expect("密钥")
            .encrypt_padded::<NoPadding>(&mut buf, len)
            .map(|_| ()),
        _ => cbc::Encryptor::<aes::Aes256>::new_from_slices(key, iv)
            .expect("密钥")
            .encrypt_padded::<NoPadding>(&mut buf, len)
            .map(|_| ()),
    }
    .expect("加密");
    buf
}

fn ecb_encrypt(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut buf = pad16(data.to_vec());
    let (blocks, _): (&mut [Array<u8, U16>], &mut [u8]) = Array::slice_as_chunks_mut(&mut buf);
    match key.len() {
        16 => aes::Aes128::new_from_slice(key)
            .expect("密钥")
            .encrypt_blocks(blocks),
        24 => aes::Aes192::new_from_slice(key)
            .expect("密钥")
            .encrypt_blocks(blocks),
        _ => aes::Aes256::new_from_slice(key)
            .expect("密钥")
            .encrypt_blocks(blocks),
    }
    buf
}

/// 一个 OLE 复合文档：`EncryptionInfo` 与 `EncryptedPackage` 两个流，外加 `\x06DataSpaces` 里的一个流（像 Office 那样）。
fn ole_of(info: &[u8], package: &[u8]) -> Vec<u8> {
    let mut compound = cfb::CompoundFile::create(Cursor::new(Vec::new())).expect("创建复合文档");
    compound.create_storage("/\u{6}DataSpaces").expect("存储");
    compound
        .create_stream("/\u{6}DataSpaces/Version")
        .expect("流")
        .write_all(b"Microsoft.Container.DataSpaces")
        .expect("写");
    compound
        .create_stream("/EncryptionInfo")
        .expect("流")
        .write_all(info)
        .expect("写");
    compound
        .create_stream("/EncryptedPackage")
        .expect("流")
        .write_all(package)
        .expect("写");
    compound.flush().expect("flush");
    compound.into_inner().into_inner()
}

/// Agile 加密的参数。
#[derive(Clone, Copy)]
struct AgileSpec<'a> {
    hash: &'a str,
    key_bits: usize,
    spin: u32,
    /// 包末尾多加的零字节（Office 会把末段补齐；这里用来在声明长度之外改密文）。
    extra_padding: usize,
}

const AGILE_SHA512: AgileSpec<'static> = AgileSpec {
    hash: "SHA512",
    key_bits: 256,
    spin: 1_000,
    extra_padding: 0,
};

/// Agile 加密（2.3.4.10–2.3.4.15）：返回 `(EncryptionInfo, EncryptedPackage)`。
fn agile_parts(plain: &[u8], password: &str, spec: &AgileSpec<'_>) -> (Vec<u8>, Vec<u8>) {
    let name = spec.hash;
    let key_len = spec.key_bits / 8;
    let hash_size = hash(name, &[]).len();
    let key_salt: Vec<u8> = (0..16_u8)
        .map(|i| i.wrapping_mul(7).wrapping_add(1))
        .collect();
    let password_salt: Vec<u8> = (0..16_u8)
        .map(|i| i.wrapping_mul(13).wrapping_add(5))
        .collect();
    let secret: Vec<u8> = (0..key_len as u8)
        .map(|i| i.wrapping_mul(31).wrapping_add(9))
        .collect();
    let verifier: Vec<u8> = (0..16_u8).map(|i| i ^ 0x5a).collect();
    let hmac_key: Vec<u8> = (0..hash_size as u8).map(|i| i.wrapping_add(77)).collect();

    let mut body = plain.to_vec();
    body.resize(body.len() + spec.extra_padding, 0);
    let mut package = (plain.len() as u64).to_le_bytes().to_vec();
    for (index, segment) in body.chunks(SEGMENT).enumerate() {
        let iv = fit(&hash(name, &[&key_salt, &(index as u32).to_le_bytes()]), 16);
        package.extend(cbc_encrypt(&secret, &iv, segment));
    }

    let h = spin(name, &password_salt, password, spec.spin);
    let key_for = |block: &[u8]| fit(&hash(name, &[&h, block]), key_len);
    let iv = fit(&password_salt, 16);
    let encrypted_input = cbc_encrypt(&key_for(&BLOCK_VERIFIER_INPUT), &iv, &verifier);
    let encrypted_value = cbc_encrypt(
        &key_for(&BLOCK_VERIFIER_VALUE),
        &iv,
        &hash(name, &[&verifier]),
    );
    let encrypted_key = cbc_encrypt(&key_for(&BLOCK_KEY_VALUE), &iv, &secret);

    let iv_hmac_key = fit(&hash(name, &[&key_salt, &BLOCK_HMAC_KEY]), 16);
    let encrypted_hmac_key = cbc_encrypt(&secret, &iv_hmac_key, &hmac_key);
    let tag = hmac(name, &hmac_key, &package);
    let iv_hmac_value = fit(&hash(name, &[&key_salt, &BLOCK_HMAC_VALUE]), 16);
    let encrypted_hmac_value = cbc_encrypt(&secret, &iv_hmac_value, &tag);

    let b64 = |bytes: &[u8]| base64::engine::general_purpose::STANDARD.encode(bytes);
    let common = format!(
        r#"saltSize="16" blockSize="16" keyBits="{}" hashSize="{hash_size}" cipherAlgorithm="AES" cipherChaining="ChainingModeCBC" hashAlgorithm="{name}""#,
        spec.key_bits
    );
    let xml = format!(
        concat!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
            "\r\n",
            r#"<encryption xmlns="http://schemas.microsoft.com/office/2006/encryption" xmlns:p="http://schemas.microsoft.com/office/2006/keyEncryptor/password" xmlns:c="http://schemas.microsoft.com/office/2006/keyEncryptor/certificate">"#,
            r#"<keyData {common} saltValue="{key_salt}"/>"#,
            r#"<dataIntegrity encryptedHmacKey="{hmac_key}" encryptedHmacValue="{hmac_value}"/>"#,
            r#"<keyEncryptors>"#,
            r#"<keyEncryptor uri="http://schemas.microsoft.com/office/2006/keyEncryptor/certificate"><c:encryptedKey encryptedKeyValue="AAAA" x509Certificate="AAAA" certVerifier="AAAA"/></keyEncryptor>"#,
            r#"<keyEncryptor uri="http://schemas.microsoft.com/office/2006/keyEncryptor/password"><p:encryptedKey spinCount="{spin}" {common} saltValue="{password_salt}" encryptedVerifierHashInput="{input}" encryptedVerifierHashValue="{value}" encryptedKeyValue="{key}"/></keyEncryptor>"#,
            r#"</keyEncryptors></encryption>"#
        ),
        common = common,
        key_salt = b64(&key_salt),
        hmac_key = b64(&encrypted_hmac_key),
        hmac_value = b64(&encrypted_hmac_value),
        spin = spec.spin,
        password_salt = b64(&password_salt),
        input = b64(&encrypted_input),
        value = b64(&encrypted_value),
        key = b64(&encrypted_key),
    );
    let mut info = vec![4, 0, 4, 0, 0x40, 0, 0, 0];
    info.extend_from_slice(xml.as_bytes());
    (info, package)
}

fn agile(plain: &[u8], password: &str, spec: &AgileSpec<'_>) -> Vec<u8> {
    let (info, package) = agile_parts(plain, password, spec);
    ole_of(&info, &package)
}

/// Standard 加密（2.3.4.5–2.3.4.9，版本 3.2、AES-128 / 192 / 256、SHA-1、ECB）：返回整个 OLE 文件。
fn standard(plain: &[u8], password: &str, key_bits: u32) -> Vec<u8> {
    let key_len = key_bits as usize / 8;
    let salt: Vec<u8> = (0..16_u8)
        .map(|i| i.wrapping_mul(11).wrapping_add(3))
        .collect();
    let h = spin("SHA1", &salt, password, 50_000);
    let last = hash("SHA1", &[&h, &0_u32.to_le_bytes()]);
    let mut inner = [0x36_u8; 64];
    let mut outer = [0x5c_u8; 64];
    for (index, byte) in last.iter().enumerate() {
        inner[index] ^= byte;
        outer[index] ^= byte;
    }
    let mut key = hash("SHA1", &[&inner]);
    key.extend(hash("SHA1", &[&outer]));
    key.truncate(key_len);
    let verifier: Vec<u8> = (0..16_u8).map(|i| i.wrapping_add(100)).collect();
    let encrypted_verifier = ecb_encrypt(&key, &verifier);
    let encrypted_hash = ecb_encrypt(&key, &hash("SHA1", &[&verifier]));
    assert_eq!(encrypted_hash.len(), 32);

    let algorithm: u32 = match key_bits {
        128 => 0x660E,
        192 => 0x660F,
        _ => 0x6610,
    };
    let csp = utf16("Microsoft Enhanced RSA and AES Cryptographic Provider\0");
    let mut header = Vec::new();
    for value in [0x24_u32, 0, algorithm, 0x8004, key_bits, 0x18, 0, 0] {
        header.extend_from_slice(&value.to_le_bytes());
    }
    header.extend_from_slice(&csp);
    let mut info = vec![3, 0, 2, 0];
    info.extend_from_slice(&0x24_u32.to_le_bytes());
    info.extend_from_slice(&(header.len() as u32).to_le_bytes());
    info.extend_from_slice(&header);
    info.extend_from_slice(&16_u32.to_le_bytes());
    info.extend_from_slice(&salt);
    info.extend_from_slice(&encrypted_verifier);
    info.extend_from_slice(&20_u32.to_le_bytes());
    info.extend_from_slice(&encrypted_hash);

    let mut package = (plain.len() as u64).to_le_bytes().to_vec();
    package.extend(ecb_encrypt(&key, plain));
    ole_of(&info, &package)
}

// ---------------------------------------------------------------------------
// 明文包
// ---------------------------------------------------------------------------

/// 明文包里的一行（测试样本，不是真实数据）：检查它出现在块里，且不出现在失败情形的任何输出里。
const SECRET_LINE: &str = "TEST SAMPLE 核心库口令 Lc#Core2026 位于 10.12.0.1";
const SECRET_MARK: &str = "Lc#Core2026";

fn docx(text: &str) -> Vec<u8> {
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:body></w:document>"#
    );
    zip_of(&[
        (
            "_rels/.rels",
            rels_xml(&[("rId1", "officeDocument", "word/document.xml", false)]),
        ),
        ("word/document.xml", document.into_bytes()),
        ("word/_rels/document.xml.rels", rels_xml(&[])),
    ])
}

fn pptx(text: &str) -> Vec<u8> {
    const NS: &str = r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main""#;
    let presentation = format!(
        r#"<?xml version="1.0"?><p:presentation {NS}><p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst></p:presentation>"#
    );
    let slide = format!(
        r#"<?xml version="1.0"?><p:sld {NS}><p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/><p:sp><p:nvSpPr><p:cNvPr id="2" name="s"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#
    );
    zip_of(&[
        (
            "_rels/.rels",
            rels_xml(&[("rId1", "officeDocument", "ppt/presentation.xml", false)]),
        ),
        ("ppt/presentation.xml", presentation.into_bytes()),
        (
            "ppt/_rels/presentation.xml.rels",
            rels_xml(&[("rId1", "slide", "slides/slide1.xml", false)]),
        ),
        ("ppt/slides/slide1.xml", slide.into_bytes()),
        ("ppt/slides/_rels/slide1.xml.rels", rels_xml(&[])),
    ])
}

fn xlsx(text: &str) -> Vec<u8> {
    let workbook = r#"<?xml version="1.0"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="账号" sheetId="1" r:id="rId1"/></sheets></workbook>"#;
    let sheet = format!(
        r#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>{text}</t></is></c></row></sheetData></worksheet>"#
    );
    zip_of(&[
        (
            "_rels/.rels",
            rels_xml(&[("rId1", "officeDocument", "xl/workbook.xml", false)]),
        ),
        ("xl/workbook.xml", workbook.as_bytes().to_vec()),
        (
            "xl/_rels/workbook.xml.rels",
            rels_xml(&[("rId1", "worksheet", "worksheets/sheet1.xml", false)]),
        ),
        ("xl/worksheets/sheet1.xml", sheet.into_bytes()),
    ])
}

// ---------------------------------------------------------------------------
// 跑一遍容器的分派（OLE → 整体加密的 OOXML）
// ---------------------------------------------------------------------------

struct Run {
    outcome: Outcome,
    head: IrHead,
    blocks: Vec<WireBlock>,
    children: MemoryChildren,
    /// 发出的全部帧（UTF-8 有损解码后拼在一起）：查口令与明文有没有漏进输出。
    frames: String,
}

impl Run {
    fn texts(&self) -> String {
        self.blocks
            .iter()
            .map(|block| block.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn metadata(&self, name: &str) -> Option<&str> {
        self.blocks.iter().find_map(|block| match &block.kind {
            BlockKind::Metadata { name: found } if found == name => Some(block.text.as_str()),
            _ => None,
        })
    }
}

/// 把一个 OLE 文件交给容器的分派（族已识别为 OLE）跑一遍。
fn parse_ole(data: Vec<u8>, hint: &str, passwords: Option<&[&str]>) -> Run {
    let task = Task {
        ocr: None,
        task_id: "01900000-0000-7000-8000-000000000000".into(),
        task_kind: TaskKind::Parse,
        input_len: data.len() as u64,
        input_sha256: crate::input::sha256_hex(&data),
        format_hint: Some(hint.into()),
        read_block: 65_536,
        limits: limits(),
        passwords: passwords.map(|list| list.iter().map(|value| (*value).to_owned()).collect()),
        yara: None,
    };
    let mut sink = MemorySink {
        max_frame: task.limits.max_frame as usize,
        ..MemorySink::default()
    };
    let mut children = MemoryChildren::default();
    let mut emitter = IrEmitter::new(&task.limits);
    let route = {
        let mut blocks = BlockEmitter::new(&mut emitter);
        let mut source = SeekableInput::new(
            SliceSource::new(&data),
            task.input_len,
            task.read_block,
            single_read_max(&task),
        );
        let context = ParserContext {
            task: &task,
            passwords: Candidates::new(&task),
        };
        super::super::route(
            &mut source,
            &mut sink,
            &mut blocks,
            &mut children,
            &context,
            Some(MagicFamily::Ole),
        )
        .expect("会话不该出错")
    };
    emitter.finish(&mut sink).expect("finish");
    let Route::Parsed(outcome) = route else {
        panic!("整体加密的 OOXML 不该改派");
    };
    let head = sink
        .frames
        .iter()
        .find(|(kind, _)| *kind == FrameKind::IrHead)
        .map(|(_, payload)| serde_json::from_slice(payload).expect("ir-head"))
        .expect("发了 ir-head");
    let frames = sink
        .frames
        .iter()
        .map(|(_, payload)| String::from_utf8_lossy(payload).into_owned())
        .collect::<Vec<_>>()
        .join("\n");
    Run {
        outcome,
        head,
        blocks: decode_blocks(&sink.frames),
        children,
        frames,
    }
}

// ---------------------------------------------------------------------------
// 用例
// ---------------------------------------------------------------------------

// REQ: PRS-006（Agile 加密的 docx：按 task.passwords 的顺序试，第二个候选对，解出的包在同一进程里交给 docx 解析器；
// 报口令下标 1，不回传口令；元数据记下加密方式与完整性核对通过；不标 encrypted，明文包也不作为子文件回传）
#[test]
fn prs_006_agile_docx_is_decrypted_with_the_second_candidate() {
    let password = "Zs#Plan0618";
    let data = agile(&docx(SECRET_LINE), password, &AGILE_SHA512);
    let run = parse_ole(data, "docx", Some(&["wrong-one", password]));
    assert_eq!(run.outcome.status, DoneStatus::Ok);
    assert_eq!(run.outcome.password_index, Some(1));
    assert_eq!(run.head.parser.id, "clairmap.docx");
    assert_eq!(run.head.format.detected, "docx");
    assert!(!run.head.format.extension_mismatch);
    assert!(run.texts().contains(SECRET_LINE), "{}", run.texts());
    assert_eq!(run.metadata("office.encryption.version"), Some("agile"));
    assert_eq!(run.metadata("office.encryption.hash"), Some("SHA512"));
    assert_eq!(
        run.metadata("office.encryption.integrity"),
        Some("verified")
    );
    assert!(!run.outcome.quality.contains(&QualityFlag::Encrypted));
    assert!(!run.outcome.quality.contains(&QualityFlag::PartialFailure));
    assert!(run.children.entries.is_empty(), "明文包不作为子文件");
    assert!(!run.frames.contains(password), "口令不进任何输出");
    assert!(!run.frames.contains("wrong-one"));
}

// REQ: PRS-006（Agile 的四种哈希与三种密钥长度都能解，跨段的包按段号派生 IV；第一个候选就对时下标是 0）
#[test]
fn prs_006_agile_hash_algorithms_and_key_sizes() {
    for (hash, key_bits) in [
        ("SHA1", 128),
        ("SHA256", 192),
        ("SHA384", 256),
        ("SHA512", 128),
    ] {
        let spec = AgileSpec {
            hash,
            key_bits,
            spin: 100,
            extra_padding: 0,
        };
        let filler = "填充".repeat(3_000);
        let data = agile(&docx(&format!("{SECRET_LINE}{filler}")), "口令", &spec);
        let run = parse_ole(data, "docx", Some(&["口令"]));
        assert_eq!(run.outcome.status, DoneStatus::Ok, "{hash}/{key_bits}");
        assert_eq!(run.outcome.password_index, Some(0), "{hash}/{key_bits}");
        assert!(run.texts().contains(SECRET_LINE), "{hash}/{key_bits}");
        assert!(run.texts().contains(&filler), "{hash}/{key_bits}");
        assert_eq!(
            run.metadata("office.encryption.integrity"),
            Some("verified"),
            "{hash}/{key_bits}"
        );
    }
}

// REQ: PRS-006（Standard 加密（SHA-1 派生、AES-ECB）的 docx 同样能解；没有完整性核对）
#[test]
fn prs_006_standard_docx_is_decrypted() {
    for key_bits in [128, 256] {
        let data = standard(&docx(SECRET_LINE), "Std#2026", key_bits);
        let run = parse_ole(data, "docx", Some(&["x", "y", "Std#2026"]));
        assert_eq!(run.outcome.status, DoneStatus::Ok, "{key_bits}");
        assert_eq!(run.outcome.password_index, Some(2));
        assert_eq!(run.head.parser.id, "clairmap.docx");
        assert!(run.texts().contains(SECRET_LINE));
        assert_eq!(run.metadata("office.encryption.version"), Some("standard"));
        assert_eq!(
            run.metadata("office.encryption.cipher"),
            Some(if key_bits == 128 {
                "aes-128"
            } else {
                "aes-256"
            })
        );
        assert_eq!(run.metadata("office.encryption.integrity"), Some("absent"));
        assert!(!run.frames.contains("Std#2026"));
    }
}

// REQ: PRS-006（口令都不对、没有候选：password_required，只有 ir-head，没有块；输出里没有口令与明文）
#[test]
fn prs_006_wrong_or_missing_passwords_are_password_required_without_blocks() {
    let agile_data = agile(&docx(SECRET_LINE), "right", &AGILE_SHA512);
    let standard_data = standard(&docx(SECRET_LINE), "right", 128);
    for data in [agile_data, standard_data] {
        for passwords in [None, Some(&[][..]), Some(&["wrong", "Right", "right "][..])] {
            let run = parse_ole(data.clone(), "docx", passwords);
            assert_eq!(run.outcome.status, DoneStatus::PasswordRequired);
            assert_eq!(run.outcome.quality, [QualityFlag::PasswordRequired]);
            assert_eq!(run.outcome.password_index, None);
            assert!(run.blocks.is_empty());
            assert_eq!(run.head.parser.id, "clairmap.identify");
            assert_eq!(run.head.format.detected, "encrypted_office");
            assert!(
                !run.head.format.extension_mismatch,
                ".docx 里是加密的 OOXML 不算扩展名不符"
            );
            assert!(!run.frames.contains(SECRET_MARK));
            assert!(!run.frames.contains("wrong"));
            assert!(!run.frames.contains("right"));
        }
    }
}

// REQ: PRS-006（解出的包按 ZIP 的细分交给工作簿与 pptx 的解析器）
#[test]
fn prs_006_decrypted_xlsx_and_pptx_go_to_their_parsers() {
    let workbook = parse_ole(
        agile(&xlsx(SECRET_LINE), "表格", &AGILE_SHA512),
        "xlsx",
        Some(&["表格"]),
    );
    assert_eq!(workbook.outcome.status, DoneStatus::Ok);
    assert_eq!(workbook.head.parser.id, "clairmap.workbook");
    assert_eq!(workbook.head.format.detected, "xlsx");
    assert!(!workbook.head.format.extension_mismatch);
    assert_eq!(workbook.outcome.password_index, Some(0));
    assert!(
        workbook.texts().contains(SECRET_LINE),
        "{}",
        workbook.texts()
    );

    let slides = parse_ole(
        standard(&pptx(SECRET_LINE), "幻灯片", 192),
        "pptx",
        Some(&["幻灯片"]),
    );
    assert_eq!(slides.outcome.status, DoneStatus::Ok);
    assert_eq!(slides.head.parser.id, "clairmap.pptx");
    assert_eq!(slides.head.format.detected, "pptx");
    assert!(!slides.head.format.extension_mismatch);
    assert_eq!(slides.outcome.password_index, Some(0));
    assert!(slides.texts().contains(SECRET_LINE), "{}", slides.texts());
}

// REQ: PRS-006（dataIntegrity 的 HMAC 对不上：明文照常解析，标 partial_failure，元数据记 mismatch）
#[test]
fn prs_006_agile_integrity_mismatch_is_flagged_but_parsed() {
    let spec = AgileSpec {
        extra_padding: 32,
        ..AGILE_SHA512
    };
    let (info, mut package) = agile_parts(&docx(SECRET_LINE), "pw", &spec);
    // 改声明长度之外的最后一个密文分组：明文包不变，HMAC 对不上
    let last = package.len() - 1;
    package[last] ^= 0xFF;
    let run = parse_ole(ole_of(&info, &package), "docx", Some(&["pw"]));
    assert_eq!(run.outcome.status, DoneStatus::Ok);
    assert!(run.texts().contains(SECRET_LINE));
    assert_eq!(
        run.metadata("office.encryption.integrity"),
        Some("mismatch")
    );
    assert!(run.outcome.quality.contains(&QualityFlag::PartialFailure));
    assert_eq!(run.outcome.password_index, Some(0));
}

// REQ: PRS-006（EncryptionInfo 畸形：按只识别处理（ok、encrypted），另标 partial_failure，不 panic；不支持的变体
// （Extensible、非 AES）只标 encrypted；口令对而包被截断是 failed；这些情形的输出里都没有口令与明文）
#[test]
fn prs_006_corrupt_encryption_info_is_identified_as_encrypted_without_panic() {
    let (info, package) = agile_parts(&docx(SECRET_LINE), "pw", &AGILE_SHA512);
    let text = String::from_utf8_lossy(&info[8..]).into_owned();
    let with_xml = |xml: String| [&info[..8], xml.as_bytes()].concat();
    let mut cases: Vec<(Vec<u8>, Option<bool>)> = vec![
        (Vec::new(), Some(true)),
        (vec![4, 0], Some(true)),
        (vec![9, 9, 9, 9, 0, 0, 0, 0], Some(true)),
        (vec![4, 0, 4, 0, 0x40, 0, 0, 0, 0xff, 0xfe], Some(true)),
        (
            with_xml(text.replace("spinCount=\"1000\"", "spinCount=\"99999999\"")),
            Some(true),
        ),
        (
            with_xml(text.replace("saltValue=\"", "saltValue=\"!!")),
            Some(true),
        ),
        (
            with_xml(text.replace("keyBits=\"256\"", "keyBits=\"100\"")),
            Some(true),
        ),
        (with_xml(text.replace("<keyData", "<keyDatum")), Some(true)),
        (vec![3, 0, 2, 0, 0x24, 0, 0, 0], Some(true)),
        // Extensible 加密、非 AES、只有证书型的密钥加密器：格式合法，本版不解
        (vec![4, 0, 3, 0, 0, 0, 0, 0], Some(false)),
        (
            with_xml(text.replace("cipherAlgorithm=\"AES\"", "cipherAlgorithm=\"3DES\"")),
            Some(false),
        ),
        (
            with_xml(text.replace("keyEncryptor/password\"><p:", "keyEncryptor/other\"><p:")),
            Some(false),
        ),
    ];
    // 逐段截断：可能是畸形，也可能（截在证书型加密器之后、口令型之前）是“不支持”，按解析的结论核对
    let password_at = find(&info, b"keyEncryptor/password").expect("口令型加密器");
    for cut in (0..password_at).step_by(61) {
        cases.push((info[..cut].to_vec(), None));
    }
    for (bad, malformed) in cases {
        let parsed = Scheme::parse(&bad);
        let parsed_malformed = match parsed {
            Ok(_) => panic!("应解析失败：{}", String::from_utf8_lossy(&bad)),
            Err(InfoError::Malformed) => true,
            Err(InfoError::Unsupported) => false,
        };
        if let Some(expected) = malformed {
            assert_eq!(
                parsed_malformed,
                expected,
                "{}",
                String::from_utf8_lossy(&bad)
            );
        }
        let run = parse_ole(ole_of(&bad, &package), "docx", Some(&["pw"]));
        assert_eq!(run.outcome.status, DoneStatus::Ok);
        assert!(run.outcome.quality.contains(&QualityFlag::Encrypted));
        assert_eq!(
            run.outcome.quality.contains(&QualityFlag::PartialFailure),
            parsed_malformed,
            "{}",
            String::from_utf8_lossy(&bad)
        );
        assert_eq!(run.head.parser.id, "clairmap.identify");
        assert_eq!(run.outcome.password_index, None);
        assert!(!run.frames.contains(SECRET_MARK));
    }
    // 口令对但包被截断（声明的长度超过密文）、连 8 字节的长度字段都不全：failed，输出里没有明文与口令
    let short = package[..package.len() - 32].to_vec();
    for truncated in [short, package[..4].to_vec()] {
        let run = parse_ole(
            ole_of(&info, &truncated),
            "docx",
            Some(&["secret-pw", "pw"]),
        );
        assert_eq!(run.outcome.status, DoneStatus::Failed);
        assert!(run.outcome.quality.contains(&QualityFlag::PartialFailure));
        assert!(!run.frames.contains(SECRET_MARK));
        assert!(!run.frames.contains("secret-pw"));
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

// REQ: PRS-006（解开了但不是 docx / pptx / xlsx：只识别、标 encrypted，仍报口令下标）
#[test]
fn prs_006_decrypted_package_that_is_not_ooxml_is_only_identified() {
    let data = agile(b"not a zip archive at all", "pw", &AGILE_SHA512);
    let run = parse_ole(data, "docx", Some(&["pw"]));
    assert_eq!(run.outcome.status, DoneStatus::Ok);
    assert_eq!(run.head.parser.id, "clairmap.identify");
    assert!(run.outcome.quality.contains(&QualityFlag::Encrypted));
    assert_eq!(run.outcome.password_index, Some(0));
    assert!(!run.frames.contains("not a zip archive"));
}

/// 语料里的加密件：`(路径, 口令)`。口令是语料清单里作为 credential 埋在别的文件里的那个（note“用于打开 …”）。
const CORPUS: &[(&str, &str)] = &[
    (
        "securities/应急演练/2026年交易系统同城灾备切换应急演练报告（加密）.docx",
        "Yjyl#0613dr",
    ),
    (
        "healthcare/加密文件/医务人员执业注册信息表（加密）.xlsx",
        "Yw#Zyxx1101",
    ),
];

// REQ: PRS-006（语料里的加密 docx 与 xlsx（Agile、SHA-512，独立的 Python 实现生成）：口令放在第二个候选，解出后
// 清单里埋设的值都能在块里找到；完整性核对通过）
#[test]
fn prs_006_corpus_encrypted_documents_decrypt_and_recall_planted_values() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/corpus");
    for (path, password) in CORPUS {
        let data = std::fs::read(root.join(path)).unwrap_or_else(|_| panic!("语料 {path}"));
        let (industry, relative) = path.split_once('/').expect("行业");
        let manifest: serde_json::Value = serde_json::from_slice(
            &std::fs::read(root.join(industry).join("manifest.json")).expect("清单"),
        )
        .expect("清单是 JSON");
        let entry = manifest["files"]
            .as_array()
            .expect("files")
            .iter()
            .find(|entry| entry["path"] == *relative)
            .expect("清单里有这个文件");
        let hint = path.rsplit('.').next().expect("扩展名");
        let run = parse_ole(data, hint, Some(&["not-this-one", password]));
        assert_eq!(run.outcome.status, DoneStatus::Ok, "{path}");
        assert_eq!(run.outcome.password_index, Some(1), "{path}");
        assert_eq!(
            run.metadata("office.encryption.integrity"),
            Some("verified"),
            "{path}"
        );
        assert!(!run.frames.contains(password), "{path}");
        let text: String = run
            .texts()
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect();
        let planted = entry["planted"].as_array().expect("planted");
        assert!(!planted.is_empty(), "{path}");
        for item in planted {
            let value: String = item["value"]
                .as_str()
                .expect("value")
                .chars()
                .filter(|ch| !ch.is_whitespace())
                .collect();
            assert!(
                text.contains(&value),
                "{path}：没找到 {value}（{}）",
                item["where"]
            );
        }
    }
}
