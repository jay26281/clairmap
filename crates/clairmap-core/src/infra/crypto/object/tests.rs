//! 对象流式加密的安全与边界测试（SEC-004、SEC-009）。
//!
//! 大部分用例移植自 ADR-0025 的原型（21 个，已与独立的 Python 实现逐字节对照），
//! 另外补了头部布局、块大小范围、nonce 布局、缓冲区与对象大小无关、内存封装等用例。

use std::io::{self, Read, Write};

use super::*;

const KEY: [u8; 32] = [0x42; 32];
const OTHER_KEY: [u8; 32] = [0x43; 32];
const KEY_ID: KeyId = KeyId([1, 2, 3, 4, 5, 6, 7, 8]);
const ID_A: ObjectId = ObjectId([0xAA; 32]);
const ID_B: ObjectId = ObjectId([0xBB; 32]);

const K64: usize = 64 * 1024;

fn key() -> ObjectKey {
    ObjectKey::from_bytes(KEY)
}

/// 确定性伪随机数据（xorshift64*），避免全零数据掩盖问题。
fn pattern(n: usize, seed: u64) -> Vec<u8> {
    let mut x = seed | 1;
    let mut out = Vec::with_capacity(n);
    while out.len() < n {
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        out.extend_from_slice(&x.wrapping_mul(0x2545_F491_4F6C_DD1D).to_le_bytes());
    }
    out.truncate(n);
    out
}

fn enc_with(data: &[u8], id: &ObjectId, chunk_log2: u8) -> Vec<u8> {
    let mut out = Vec::new();
    let n = encrypt_stream_with(data, &mut out, &key(), KEY_ID, id, chunk_log2).unwrap();
    assert_eq!(n, data.len() as u64);
    out
}

fn enc(data: &[u8]) -> Vec<u8> {
    enc_with(data, &ID_A, CHUNK_LOG2_V1)
}

fn dec_with(ct: &[u8], key_bytes: [u8; 32], id: &ObjectId) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    decrypt_stream(ct, &mut out, |_| Some(ObjectKey::from_bytes(key_bytes)), id)?;
    Ok(out)
}

fn dec(ct: &[u8]) -> Result<Vec<u8>, Error> {
    dec_with(ct, KEY, &ID_A)
}

/// 第 i 个密文块在文件中的字节范围（只适用于已知长度的对象）。
fn block_range(i: usize, chunk_log2: u8, ct_len: usize) -> std::ops::Range<usize> {
    let block = (1usize << chunk_log2) + TAG_LEN;
    let start = HEADER_LEN + i * block;
    start..(start + block).min(ct_len)
}

#[test]
fn sec_004_roundtrip_sizes() {
    let sizes = [
        0,
        1,
        15,
        16,
        17,
        1000,
        K64 - 1,
        K64,
        K64 + 1,
        2 * K64 - 1,
        2 * K64,
        2 * K64 + 1,
        3 * K64,
        200_000,
    ];
    for &size in &sizes {
        let data = pattern(size, size as u64 + 7);
        let ct = enc(&data);
        let blocks = if size == 0 { 1 } else { size.div_ceil(K64) };
        assert_eq!(
            ct.len(),
            HEADER_LEN + size + blocks * TAG_LEN,
            "密文长度，明文 {size}"
        );
        assert_eq!(
            plaintext_len_hint(ct.len() as u64, CHUNK_LOG2_V1),
            Some(size as u64)
        );
        assert_eq!(dec(&ct).unwrap(), data, "往返，明文 {size}");
    }
}

#[test]
fn sec_004_empty_object_is_header_plus_one_tag() {
    let ct = enc(&[]);
    assert_eq!(ct.len(), HEADER_LEN + TAG_LEN);
    assert_eq!(dec(&ct).unwrap(), Vec::<u8>::new());
}

#[test]
fn sec_004_exact_block_has_no_extra_empty_block() {
    // 恰好 64 KiB：只有一个满块，末块标志落在这个块上。
    let ct = enc(&pattern(K64, 1));
    assert_eq!(ct.len(), HEADER_LEN + K64 + TAG_LEN);
    // 64 KiB + 1：两块，末块只有 1 字节明文。
    let ct = enc(&pattern(K64 + 1, 1));
    assert_eq!(ct.len(), HEADER_LEN + (K64 + TAG_LEN) + (1 + TAG_LEN));
}

#[test]
fn sec_004_two_encryptions_use_different_nonce_prefixes() {
    let data = pattern(1000, 3);
    let (a, b) = (enc(&data), enc(&data));
    assert_ne!(a[20..39], b[20..39], "nonce 前缀必须每个对象独立随机");
    assert_ne!(a[HEADER_LEN..], b[HEADER_LEN..]);
    // 前缀不是全零（随机数发生器真的被调用了）
    assert_ne!(a[20..39], [0u8; NONCE_PREFIX_LEN]);
}

#[test]
fn sec_004_flip_every_bit0_of_every_byte_small_chunks() {
    // 块大小 4 KiB：2 个满块 + 1 个 1 字节的短末块；逐字节翻转最低位，全部必须解密失败。
    let data = pattern(2 * 4096 + 1, 11);
    let ct = enc_with(&data, &ID_A, 12);
    assert_eq!(dec(&ct).unwrap(), data);
    for pos in 0..ct.len() {
        let mut bad = ct.clone();
        bad[pos] ^= 0x01;
        assert!(dec(&bad).is_err(), "翻转第 {pos} 字节后仍解密成功");
    }
}

#[test]
fn sec_004_flip_selected_bytes_64k_chunks() {
    // 64 KiB 块（生产块大小）：1 个满块 + 5 字节的短末块；头部、两个块的首尾与若干随机位置。
    let data = pattern(K64 + 5, 12);
    let ct = enc(&data);
    let mut positions: Vec<usize> = (0..HEADER_LEN).collect();
    for i in 0..2 {
        let r = block_range(i, CHUNK_LOG2_V1, ct.len());
        positions.extend(r.start..(r.start + 20).min(r.end));
        positions.extend(r.end.saturating_sub(20)..r.end);
    }
    positions.extend((0..100).map(|i| (i * 7919 + 13) % ct.len()));
    for pos in positions {
        for mask in [0x01u8, 0x80, 0xFF] {
            let mut bad = ct.clone();
            bad[pos] ^= mask;
            assert!(
                dec(&bad).is_err(),
                "翻转第 {pos} 字节（掩码 {mask:#x}）后仍解密成功"
            );
        }
    }
}

#[test]
fn sec_004_truncation_at_every_length_fails() {
    let data = pattern(2 * 4096 + 1, 13);
    let ct = enc_with(&data, &ID_A, 12);
    for len in 0..ct.len() {
        assert!(dec(&ct[..len]).is_err(), "截断到 {len} 字节后仍解密成功");
    }
}

#[test]
fn sec_004_dropping_last_block_fails() {
    // 64 KiB 块：去掉整个末块，剩下的是"完整的前 N 块"，必须失败（靠末块标志）。
    let data = pattern(2 * K64 + 10, 14);
    let ct = enc(&data);
    let last = block_range(2, CHUNK_LOG2_V1, ct.len());
    assert!(dec(&ct[..last.start]).is_err());
    // 数据长度恰为整数块时去掉最后一个满块同理
    let data = pattern(2 * K64, 15);
    let ct = enc(&data);
    let last = block_range(1, CHUNK_LOG2_V1, ct.len());
    assert!(dec(&ct[..last.start]).is_err());
    // 去掉末块的最后 1 字节
    assert!(dec(&ct[..ct.len() - 1]).is_err());
}

fn splice(ct: &[u8], parts: &[std::ops::Range<usize>]) -> Vec<u8> {
    let mut out = Vec::new();
    for p in parts {
        out.extend_from_slice(&ct[p.clone()]);
    }
    out
}

#[test]
fn sec_004_reorder_duplicate_and_drop_blocks_fail() {
    for chunk_log2 in [12u8, 16] {
        let chunk = 1usize << chunk_log2;
        let data = pattern(3 * chunk + 77, 16);
        let ct = enc_with(&data, &ID_A, chunk_log2);
        let n = ct.len();
        let h = 0..HEADER_LEN;
        let b = |i| block_range(i, chunk_log2, n);
        assert_eq!(dec(&ct).unwrap(), data);
        // 交换相邻的两个满块
        assert!(
            dec(&splice(&ct, &[h.clone(), b(0), b(2), b(1), b(3)])).is_err(),
            "交换块 1、2"
        );
        assert!(
            dec(&splice(&ct, &[h.clone(), b(1), b(0), b(2), b(3)])).is_err(),
            "交换块 0、1"
        );
        // 把末块与某个满块互换
        assert!(
            dec(&splice(&ct, &[h.clone(), b(0), b(1), b(3), b(2)])).is_err(),
            "交换块 2、3"
        );
        // 重复一个块
        assert!(
            dec(&splice(&ct, &[h.clone(), b(0), b(1), b(1), b(2), b(3)])).is_err(),
            "重复块 1"
        );
        // 丢掉中间的块
        assert!(
            dec(&splice(&ct, &[h.clone(), b(0), b(2), b(3)])).is_err(),
            "丢掉块 1"
        );
        // 重复末块
        assert!(
            dec(&splice(&ct, &[h.clone(), b(0), b(1), b(2), b(3), b(3)])).is_err(),
            "重复末块"
        );
    }
}

#[test]
fn sec_004_concatenating_two_objects_fails() {
    let (da, db) = (pattern(K64 + 123, 21), pattern(K64 + 456, 22));
    let (a, b) = (enc(&da), enc(&db));
    // A ‖ B（两个完整对象首尾相接）
    let mut ab = a.clone();
    ab.extend_from_slice(&b);
    assert!(dec(&ab).is_err());
    // A ‖ B 的正文（去掉 B 的头部）
    let mut ab_body = a.clone();
    ab_body.extend_from_slice(&b[HEADER_LEN..]);
    assert!(dec(&ab_body).is_err());
    // A 的头部 ‖ A 的第一块 ‖ B 的第二块（块级拼接）
    let ra = block_range(0, CHUNK_LOG2_V1, a.len());
    let rb = block_range(1, CHUNK_LOG2_V1, b.len());
    let mixed = splice_two(&a, ra, &b, rb);
    assert!(dec(&mixed).is_err());
    // 单个对象后面追加 1 字节、追加一个垃圾块
    let mut t = a.clone();
    t.push(0);
    assert!(dec(&t).is_err());
    let mut t = a.clone();
    t.extend_from_slice(&[0u8; 100]);
    assert!(dec(&t).is_err());
}

fn splice_two(
    a: &[u8],
    ra: std::ops::Range<usize>,
    b: &[u8],
    rb: std::ops::Range<usize>,
) -> Vec<u8> {
    let mut out = a[..HEADER_LEN].to_vec();
    out.extend_from_slice(&a[ra]);
    out.extend_from_slice(&b[rb]);
    out
}

#[test]
fn sec_004_splice_across_objects_fails_even_with_same_nonce_prefix() {
    // 假设（违反规程地）两个对象撞了 nonce 前缀：对象 ID 作为关联数据仍然阻止跨对象拼接。
    let prefix = [9u8; NONCE_PREFIX_LEN];
    let make = |data: &[u8], id: &ObjectId| {
        let mut out = Vec::new();
        encrypt_with_prefix(data, &mut out, &key(), KEY_ID, id, 12, prefix).unwrap();
        out
    };
    let a = make(&pattern(2 * 4096 + 5, 31), &ID_A);
    let b = make(&pattern(2 * 4096 + 5, 32), &ID_B);
    // 头部相同（同前缀同密钥 ID），用 B 的块 1、2 接在 A 的块 0 之后
    let mixed = {
        let mut out = a[..HEADER_LEN + (4096 + TAG_LEN)].to_vec();
        out.extend_from_slice(&b[HEADER_LEN + (4096 + TAG_LEN)..]);
        out
    };
    assert!(dec_with(&mixed, KEY, &ID_A).is_err());
    assert!(dec_with(&mixed, KEY, &ID_B).is_err());
}

#[test]
fn sec_004_wrong_object_id_or_key_fails() {
    let data = pattern(K64 + 1, 41);
    let ct = enc(&data);
    assert_eq!(dec_with(&ct, KEY, &ID_A).unwrap(), data);
    assert!(
        matches!(dec_with(&ct, KEY, &ID_B), Err(Error::Integrity)),
        "对象 ID 不符"
    );
    assert!(
        matches!(dec_with(&ct, OTHER_KEY, &ID_A), Err(Error::Integrity)),
        "密钥不符"
    );
    // 对象 ID 只差 1 位
    let mut id = ID_A;
    id.0[31] ^= 1;
    assert!(matches!(dec_with(&ct, KEY, &id), Err(Error::Integrity)));
    // 空对象同样受对象 ID 约束
    let ct = enc(&[]);
    assert!(matches!(dec_with(&ct, KEY, &ID_B), Err(Error::Integrity)));
}

#[test]
fn sec_004_key_id_is_passed_to_resolver_and_unavailable_key_is_reported() {
    let ct = enc(&pattern(10, 5));
    let mut out = Vec::new();
    let r = decrypt_stream(
        &ct[..],
        &mut out,
        |h| {
            assert_eq!(h.key_id(), KEY_ID);
            assert_eq!(h.suite(), SUITE_STD_V1);
            assert_eq!(h.chunk_log2(), CHUNK_LOG2_V1);
            None
        },
        &ID_A,
    );
    assert!(matches!(r, Err(Error::KeyUnavailable)));
    assert!(out.is_empty());
}

#[test]
fn sec_004_header_validation_rejects_bad_fields_before_decrypting() {
    let ct = enc(&pattern(100, 6));
    let cases: [(usize, u8, &str); 8] = [
        (0, 0x00, "魔数"),
        (7, 0x00, "魔数末字节"),
        (8, 2, "版本"),
        (9, 2, "套件"),
        (10, 11, "块大小过小"),
        (10, 21, "块大小过大"),
        (10, 255, "块大小 255"),
        (11, 1, "保留标志位"),
    ];
    for (pos, val, what) in cases {
        let mut bad = ct.clone();
        bad[pos] = val;
        assert!(
            matches!(dec(&bad), Err(Error::Format(_))),
            "{what}应报格式错误"
        );
    }
    for len in 0..HEADER_LEN {
        assert!(
            matches!(dec(&ct[..len]), Err(Error::Format(_))),
            "头部只有 {len} 字节"
        );
    }
    // 密钥 ID、nonce 前缀被改：格式上合法，靠认证拒绝
    for pos in 12..HEADER_LEN {
        let mut bad = ct.clone();
        bad[pos] ^= 1;
        assert!(
            matches!(dec(&bad), Err(Error::Integrity)),
            "头部第 {pos} 字节"
        );
    }
}

#[test]
fn sec_004_errors_and_debug_do_not_leak_secrets() {
    const MARKER: &[u8] = b"TOP-SECRET-PLAINTEXT-MARKER";
    let mut data = MARKER.to_vec();
    data.extend_from_slice(&pattern(5000, 7));
    let ct = enc(&data);

    let mut bad_magic = ct.clone();
    bad_magic[0] ^= 0xFF;
    let mut out = Vec::new();
    let errors: Vec<Error> = vec![
        // 完整性：密钥不符、对象 ID 不符
        dec_with(&ct, OTHER_KEY, &ID_A).unwrap_err(),
        dec_with(&ct, KEY, &ID_B).unwrap_err(),
        // 格式
        dec(&bad_magic).unwrap_err(),
        dec(&ct[..10]).unwrap_err(),
        // 缺密钥
        decrypt_stream(&ct[..], &mut out, |_| None, &ID_A).unwrap_err(),
        // 超过内存上限
        decrypt_to_vec(&ct[..], |_| Some(key()), &ID_A, 100).unwrap_err(),
        // 块序号用尽、随机数不可用
        too_large(),
        Error::Io(io::Error::other("系统随机数不可用")),
    ];
    // 密钥 0x42 重复 32 次、对象 ID 0xAA 重复 32 次，十六进制与数组 Debug 两种写法都不应出现
    let forbidden = [
        "TOP-SECRET".to_string(),
        "4242424242".to_string(),
        "aaaaaaaaaa".to_string(),
        "AAAAAAAAAA".to_string(),
        "66, 66".to_string(),
        "170, 170".to_string(),
    ];
    for e in &errors {
        let text = format!("{e} | {e:?}");
        for bad in &forbidden {
            assert!(!text.contains(bad.as_str()), "错误文本含 {bad}：{text}");
        }
    }
    assert_eq!(format!("{}", Error::Integrity), "完整性检查失败");
    assert_eq!(format!("{}", Error::KeyUnavailable), "缺少解密所需的密钥");
    // 密钥与对象 ID 的 Debug
    assert_eq!(format!("{:?}", key()), "ObjectKey(<redacted>)");
    assert_eq!(format!("{ID_A:?}"), "ObjectId(..)");
}

/// 已知答案：固定密钥、密钥 ID、对象 ID、nonce 前缀、块大小 4 KiB，100 字节明文。
/// 期望值由独立的 Python 实现（HChaCha20 + cryptography 的 ChaCha20Poly1305，按 ADR 的布局表手写）产生，
/// 存放在 `testdata/object-std-v1-kat.hex`。
fn kat_inputs() -> (ObjectKey, ObjectId, [u8; NONCE_PREFIX_LEN], Vec<u8>) {
    (
        ObjectKey::from_bytes(core::array::from_fn(|i| i as u8)),
        ObjectId(core::array::from_fn(|i| 0xA0u8.wrapping_add(i as u8))),
        core::array::from_fn(|i| 0x30 + i as u8),
        (0..100u8).collect(),
    )
}

fn kat_expected() -> String {
    include_str!("../testdata/object-std-v1-kat.hex")
        .trim()
        .to_string()
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn from_hex(hex: &str) -> Vec<u8> {
    assert_eq!(hex.len() % 2, 0);
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn sec_004_known_answer_vector() {
    // REQ: SEC-009
    let (key, id, prefix, plain) = kat_inputs();
    let mut out = Vec::new();
    encrypt_with_prefix(
        &plain[..],
        &mut out,
        &key,
        KeyId([0x11; 8]),
        &id,
        12,
        prefix,
    )
    .unwrap();
    assert_eq!(to_hex(&out), kat_expected(), "对象文件字节与独立实现不一致");
}

#[test]
fn sec_004_known_answer_vector_decrypts_independent_output() {
    // REQ: SEC-009
    let (_, id, _, plain) = kat_inputs();
    let file = from_hex(&kat_expected());
    assert_eq!(file.len(), HEADER_LEN + plain.len() + TAG_LEN);
    let mut out = Vec::new();
    let n = decrypt_stream(
        &file[..],
        &mut out,
        |h| {
            assert_eq!(h.key_id(), KeyId([0x11; 8]));
            assert_eq!(h.chunk_log2(), 12);
            Some(kat_inputs().0)
        },
        &id,
    )
    .unwrap();
    assert_eq!(n, 100);
    assert_eq!(out, plain);
}

/// 每次只返回 1 字节、并夹杂 Interrupted 的读取器：结果必须与一次性读取相同。
struct Dribble<'a> {
    data: &'a [u8],
    tick: bool,
}

impl Read for Dribble<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.tick = !self.tick;
        if self.tick {
            return Err(io::ErrorKind::Interrupted.into());
        }
        if self.data.is_empty() || buf.is_empty() {
            return Ok(0);
        }
        buf[0] = self.data[0];
        self.data = &self.data[1..];
        Ok(1)
    }
}

#[test]
fn sec_004_short_reads_and_interrupts_are_handled() {
    let data = pattern(2 * 4096 + 3, 51);
    let mut ct = Vec::new();
    encrypt_stream_with(
        Dribble {
            data: &data,
            tick: false,
        },
        &mut ct,
        &key(),
        KEY_ID,
        &ID_A,
        12,
    )
    .unwrap();
    assert_eq!(dec(&ct).unwrap(), data);
    let mut out = Vec::new();
    decrypt_stream(
        Dribble {
            data: &ct,
            tick: false,
        },
        &mut out,
        |_| Some(key()),
        &ID_A,
    )
    .unwrap();
    assert_eq!(out, data);
}

struct FailingWriter(usize);

impl Write for FailingWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.0 == 0 {
            return Err(io::Error::other("disk full"));
        }
        let n = buf.len().min(self.0);
        self.0 -= n;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct FailingReader;

impl Read for FailingReader {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
        Err(io::Error::other("device gone"))
    }
}

#[test]
fn sec_004_io_errors_are_reported_as_io() {
    let data = pattern(3 * 4096, 61);
    let r = encrypt_stream_with(&data[..], FailingWriter(100), &key(), KEY_ID, &ID_A, 12);
    assert!(matches!(r, Err(Error::Io(_))));
    let r = encrypt_stream_with(FailingReader, io::sink(), &key(), KEY_ID, &ID_A, 12);
    assert!(matches!(r, Err(Error::Io(_))));
    let ct = enc_with(&data, &ID_A, 12);
    let r = decrypt_stream(&ct[..], FailingWriter(100), |_| Some(key()), &ID_A);
    assert!(matches!(r, Err(Error::Io(_))));
    let r = decrypt_stream(FailingReader, io::sink(), |_| Some(key()), &ID_A);
    assert!(matches!(r, Err(Error::Io(_))));
}

#[test]
fn sec_004_tampered_stream_may_emit_earlier_blocks_but_returns_err() {
    // 记录流式语义：篡改发生在第 2 块时，第 0、1 块已经输出，但函数返回 Err，调用方必须丢弃输出。
    let data = pattern(3 * 4096 + 1, 71);
    let mut ct = enc_with(&data, &ID_A, 12);
    let r = block_range(2, 12, ct.len());
    ct[r.start + 5] ^= 1;
    let mut out = Vec::new();
    let res = decrypt_stream(&ct[..], &mut out, |_| Some(key()), &ID_A);
    assert!(matches!(res, Err(Error::Integrity)));
    assert_eq!(out, data[..2 * 4096], "只输出了认证通过的前两块");
}

#[test]
fn sec_004_truncated_at_block_boundary_emits_blocks_then_errs() {
    // 流式语义的另一面：在块边界截断时，前面的块都是真的、已经输出，只有返回值说明对象不完整。
    let data = pattern(3 * 4096 + 1, 72);
    let ct = enc_with(&data, &ID_A, 12);
    let cut = block_range(2, 12, ct.len()).start;
    let mut out = Vec::new();
    let res = decrypt_stream(&ct[..cut], &mut out, |_| Some(key()), &ID_A);
    assert!(matches!(res, Err(Error::Integrity)));
    assert_eq!(out.len(), 4096, "末块之前的块在判定被截断前已输出");
}

#[test]
fn sec_004_non_canonical_empty_final_block_is_rejected() {
    use aead_stream::{DecryptorBE32, EncryptorBE32};
    // 用底层 STREAM 手工造一个"满块 + 空末块"的流（持有密钥的写入端才造得出来）：
    // 它在 STREAM 层面完全合法，但不是本格式的规范编码，解密端必须拒绝。
    let prefix = [7u8; NONCE_PREFIX_LEN];
    let mut tmp = Vec::new();
    encrypt_with_prefix(&[][..], &mut tmp, &key(), KEY_ID, &ID_A, 12, prefix).unwrap();
    let header = &tmp[..HEADER_LEN];
    let mut aad = header.to_vec();
    aad.extend_from_slice(&ID_A.0);
    let k = aead_stream::Key::<XChaCha20Poly1305>::from(KEY);
    let n = StreamNonce::from(prefix);
    let mut e = EncryptorBE32::<XChaCha20Poly1305>::new(&k, &n);
    let mut b0 = pattern(4096, 91);
    e.encrypt_next_in_place(&aad, &mut b0).unwrap();
    let mut b1: Vec<u8> = Vec::new();
    e.encrypt_last_in_place(&aad, &mut b1).unwrap();
    let mut file = header.to_vec();
    file.extend_from_slice(&b0);
    file.extend_from_slice(&b1);
    // 对照：同样的字节在 STREAM 层面解密成功
    let mut d = DecryptorBE32::<XChaCha20Poly1305>::new(&k, &n);
    let mut c0 = file[HEADER_LEN..HEADER_LEN + 4096 + TAG_LEN].to_vec();
    d.decrypt_next_in_place(&aad, &mut c0).unwrap();
    let mut c1 = file[HEADER_LEN + 4096 + TAG_LEN..].to_vec();
    d.decrypt_last_in_place(&aad, &mut c1).unwrap();
    assert!(c1.is_empty());
    // 本格式拒绝
    assert!(matches!(dec(&file), Err(Error::Integrity)));
}

/// 随机变异：对多种大小与块大小的对象做随机翻转、截断、插入、删除、复制、交换，
/// 只要结果与原文件不同就必须解密失败（AEAD 下，唯一能解密成功的密文就是原密文）。
#[test]
fn sec_004_random_mutations_never_decrypt() {
    let mut x: u64 = 0x1234_5678_9ABC_DEF1;
    let mut rnd = move |n: usize| -> usize {
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        (x.wrapping_mul(0x2545_F491_4F6C_DD1D) % n as u64) as usize
    };
    let mut tried = 0usize;
    for chunk_log2 in [12u8, 13] {
        let chunk = 1usize << chunk_log2;
        for size in [0, 1, chunk - 1, chunk, chunk + 1, 3 * chunk, 3 * chunk + 17] {
            let data = pattern(size, size as u64 + 99);
            let ct = enc_with(&data, &ID_A, chunk_log2);
            assert_eq!(dec(&ct).unwrap(), data);
            for _ in 0..400 {
                let mut m = ct.clone();
                match rnd(6) {
                    0 => {
                        let p = rnd(m.len());
                        m[p] ^= 1 << rnd(8);
                    }
                    1 => m.truncate(rnd(m.len())),
                    2 => {
                        let p = rnd(m.len() + 1);
                        let extra: Vec<u8> = (0..1 + rnd(40)).map(|_| rnd(256) as u8).collect();
                        m.splice(p..p, extra);
                    }
                    3 => {
                        let a = rnd(m.len());
                        let b = a + 1 + rnd(m.len() - a);
                        m.drain(a..b);
                    }
                    4 => {
                        let a = rnd(m.len());
                        let b = a + 1 + rnd(m.len() - a);
                        let piece = m[a..b].to_vec();
                        let at = rnd(m.len() + 1);
                        m.splice(at..at, piece);
                    }
                    _ => {
                        // 交换两段等长区间
                        let len = 1 + rnd(m.len().min(64));
                        let (a, b) = (rnd(m.len() - len + 1), rnd(m.len() - len + 1));
                        for i in 0..len {
                            m.swap(a + i, b + i);
                        }
                    }
                }
                if m != ct {
                    tried += 1;
                    assert!(
                        dec(&m).is_err(),
                        "变异后的密文被接受（块大小 2^{chunk_log2}，明文 {size}）"
                    );
                }
            }
        }
    }
    assert!(tried > 4000, "有效变异次数 {tried}");
}

// ---- 以下为移植之外新增的用例 ----

#[test]
fn sec_009_header_layout_v1_matches_adr() {
    // 布局表：magic(8) version(1) suite(1) chunk_size_log2(1) flags(1) key_id(8) nonce_prefix(19)，共 39 字节。
    assert_eq!(HEADER_LEN, 39);
    assert_eq!(MAGIC, [0x89, 0x43, 0x4F, 0x42, 0x4A, 0x0D, 0x0A, 0x1A]);
    let prefix: [u8; NONCE_PREFIX_LEN] = core::array::from_fn(|i| 0x50 + i as u8);
    let mut ct = Vec::new();
    encrypt_with_prefix(&[1u8, 2, 3][..], &mut ct, &key(), KEY_ID, &ID_A, 16, prefix).unwrap();
    assert_eq!(ct.len(), HEADER_LEN + 3 + TAG_LEN);
    assert_eq!(ct[0..8], MAGIC);
    assert_eq!(ct[8], 0x01, "format_version");
    assert_eq!(ct[9], 0x01, "suite_id = std-v1");
    assert_eq!(ct[10], 16, "chunk_size_log2");
    assert_eq!(ct[11], 0x00, "flags");
    assert_eq!(ct[12..20], KEY_ID.0, "key_id 明文");
    assert_eq!(ct[20..39], prefix, "nonce_prefix");
}

#[test]
fn sec_009_encrypt_stream_always_writes_chunk_log2_16() {
    let mut ct = Vec::new();
    encrypt_stream(&b"x"[..], &mut ct, &key(), KEY_ID, &ID_A).unwrap();
    assert_eq!(ct[10], CHUNK_LOG2_V1);
    assert_eq!(CHUNK_LOG2_V1, 16);
}

#[test]
fn sec_009_read_header_exposes_fields_and_leaves_body_unread() {
    let ct = enc(&pattern(300, 8));
    let mut cursor = io::Cursor::new(&ct);
    let h = read_header(&mut cursor).unwrap();
    assert_eq!(cursor.position(), HEADER_LEN as u64);
    assert_eq!(h.suite(), SUITE_STD_V1);
    assert_eq!(h.chunk_log2(), 16);
    assert_eq!(h.key_id(), KEY_ID);
    assert_eq!(h.as_bytes()[..], ct[..HEADER_LEN]);
}

#[test]
fn sec_009_reserved_gm_suite_and_unknown_suites_are_rejected() {
    let ct = enc(&pattern(50, 9));
    for suite in [0u8, 2, 3, 0xFF] {
        let mut bad = ct.clone();
        bad[9] = suite;
        assert!(
            matches!(dec(&bad), Err(Error::Format(_))),
            "套件 {suite} 必须按格式错误拒绝"
        );
        let mut cursor = io::Cursor::new(&bad);
        assert!(matches!(read_header(&mut cursor), Err(Error::Format(_))));
    }
    // 版本号同理
    for version in [0u8, 2, 0xFF] {
        let mut bad = ct.clone();
        bad[8] = version;
        assert!(matches!(dec(&bad), Err(Error::Format(_))));
    }
    // 保留标志位的每一位
    for bit in 0..8 {
        let mut bad = ct.clone();
        bad[11] = 1 << bit;
        assert!(matches!(dec(&bad), Err(Error::Format(_))), "flags 位 {bit}");
    }
}

#[test]
fn sec_009_chunk_size_range_is_12_to_20() {
    // 读取接受 12 至 20：每个取值往返成功，密文长度符合“块数 × 标签”的公式。
    for log2 in 12u8..=20 {
        let chunk = 1usize << log2;
        let data = pattern(chunk + 5, u64::from(log2));
        let ct = enc_with(&data, &ID_A, log2);
        assert_eq!(ct[10], log2);
        assert_eq!(ct.len(), HEADER_LEN + data.len() + 2 * TAG_LEN);
        assert_eq!(dec(&ct).unwrap(), data, "块大小 2^{log2}");
        assert_eq!(
            plaintext_len_hint(ct.len() as u64, log2),
            Some(data.len() as u64)
        );
    }
    // 写入端也不接受范围之外的取值
    for log2 in [0u8, 11, 21, 255] {
        let mut sink = Vec::new();
        let r = encrypt_stream_with(&b"x"[..], &mut sink, &key(), KEY_ID, &ID_A, log2);
        assert!(matches!(r, Err(Error::Format(_))), "写入块大小 {log2}");
        assert!(sink.is_empty(), "拒绝时不得写出任何字节");
    }
    // 头部里的块大小被改成范围内的另一个值：头部是关联数据的一部分，认证失败（不是格式错误）
    let ct = enc_with(&pattern(3 * 4096, 10), &ID_A, 12);
    let mut bad = ct.clone();
    bad[10] = 13;
    assert!(matches!(dec(&bad), Err(Error::Integrity)));
}

#[test]
fn sec_004_plaintext_len_hint_rejects_impossible_lengths() {
    let block = (1u64 << 16) + TAG_LEN as u64;
    let h = HEADER_LEN as u64;
    assert_eq!(plaintext_len_hint(0, 16), None);
    assert_eq!(plaintext_len_hint(h - 1, 16), None);
    assert_eq!(plaintext_len_hint(h, 16), None, "没有末块");
    assert_eq!(plaintext_len_hint(h + 15, 16), None, "末块短于标签");
    assert_eq!(plaintext_len_hint(h + 16, 16), Some(0));
    assert_eq!(
        plaintext_len_hint(h + block + 15, 16),
        None,
        "第二块短于标签"
    );
    assert_eq!(plaintext_len_hint(h + block + 17, 16), Some((1 << 16) + 1));
    assert_eq!(plaintext_len_hint(h + block, 16), Some(1 << 16));
    // 块大小指数超出范围不能让移位溢出
    assert_eq!(plaintext_len_hint(1000, 64), None);
    assert_eq!(plaintext_len_hint(u64::MAX, 255), None);
}

/// 独立于 `aead-stream` 的 nonce 布局检查：直接用 XChaCha20-Poly1305 按 ADR 的公式
/// nonce = 前缀(19) ‖ 块序号(4，大端) ‖ 末块标志(1) 解每一个块。
#[test]
fn sec_004_nonce_layout_matches_adr_via_raw_aead() {
    use chacha20poly1305::{AeadInOut, KeyInit, XNonce};

    let cipher = XChaCha20Poly1305::new(&chacha20poly1305::Key::from(KEY));
    let data = pattern(2 * 4096 + 9, 81);
    let ct = enc_with(&data, &ID_A, 12);
    let prefix: [u8; NONCE_PREFIX_LEN] = ct[20..39].try_into().unwrap();
    let mut aad = ct[..HEADER_LEN].to_vec();
    aad.extend_from_slice(&ID_A.0);

    let mut plain = Vec::new();
    for i in 0..3usize {
        let last = i == 2;
        let mut nonce = [0u8; 24];
        nonce[..19].copy_from_slice(&prefix);
        nonce[19..23].copy_from_slice(&(i as u32).to_be_bytes());
        nonce[23] = u8::from(last);
        let mut block = ct[block_range(i, 12, ct.len())].to_vec();
        cipher
            .decrypt_in_place(&XNonce::from(nonce), &aad, &mut block)
            .unwrap_or_else(|_| panic!("块 {i} 按 ADR 的 nonce 公式解密失败"));
        plain.extend_from_slice(&block);
    }
    assert_eq!(plain, data);

    // 末块标志写反（把末块当成非末块）必须失败，证明标志确实参与认证
    let mut nonce = [0u8; 24];
    nonce[..19].copy_from_slice(&prefix);
    nonce[19..23].copy_from_slice(&2u32.to_be_bytes());
    let mut block = ct[block_range(2, 12, ct.len())].to_vec();
    assert!(
        cipher
            .decrypt_in_place(&XNonce::from(nonce), &aad, &mut block)
            .is_err()
    );
}

/// 按位置生成的确定性字节流，不占内存，读写两端可以各自重建。
fn stream_byte(pos: u64) -> u8 {
    (pos.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 29) as u8
}

/// 生成 `left` 字节、记录单次读取请求最大长度的读取器。
struct GenReader {
    pos: u64,
    left: u64,
    max_request: usize,
}

impl Read for GenReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.max_request = self.max_request.max(buf.len());
        let n = buf
            .len()
            .min(usize::try_from(self.left).unwrap_or(usize::MAX));
        for b in &mut buf[..n] {
            *b = stream_byte(self.pos);
            self.pos += 1;
        }
        self.left -= n as u64;
        Ok(n)
    }
}

/// 把写入的字节收进 `Vec`，并记录单次写入的最大长度。
#[derive(Default)]
struct MeasuredVec {
    data: Vec<u8>,
    max_write: usize,
}

impl Write for MeasuredVec {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.max_write = self.max_write.max(buf.len());
        self.data.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// 不保存内容，只逐字节核对输出是否等于 `stream_byte` 序列，并记录单次写入的最大长度。
#[derive(Default)]
struct CheckingWriter {
    pos: u64,
    max_write: usize,
}

impl Write for CheckingWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.max_write = self.max_write.max(buf.len());
        for &b in buf {
            assert_eq!(b, stream_byte(self.pos), "第 {} 字节与原文不符", self.pos);
            self.pos += 1;
        }
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// 记录单次读取请求最大长度的字节切片读取器。
struct MeasuredSlice<'a> {
    data: &'a [u8],
    max_request: usize,
}

impl Read for MeasuredSlice<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.max_request = self.max_request.max(buf.len());
        let n = buf.len().min(self.data.len());
        buf[..n].copy_from_slice(&self.data[..n]);
        self.data = &self.data[n..];
        Ok(n)
    }
}

#[test]
fn sec_004_streaming_working_set_does_not_depend_on_object_size() {
    // 几 MiB 的流式往返：读取请求与写入块的最大长度都由块大小决定，不随对象大小增长。
    // 这是 NFR-001（内存与文件大小无关）的小规模验证；200 MiB 以上的堆峰值测量见 ADR-0025 的原型实测。
    let sizes: [u64; 2] = [3 * 4096 + 7, 5 * 1024 * 1024 + 12_345];
    for size in sizes {
        let mut reader = GenReader {
            pos: 0,
            left: size,
            max_request: 0,
        };
        let mut sink = MeasuredVec::default();
        let n = encrypt_stream(&mut reader, &mut sink, &key(), KEY_ID, &ID_A).unwrap();
        assert_eq!(n, size);
        let blocks = size.div_ceil(K64 as u64);
        assert_eq!(
            sink.data.len() as u64,
            HEADER_LEN as u64 + size + blocks * TAG_LEN as u64
        );
        // 前瞻 1 字节：第一次请求就是块长 + 1，之后不再变大，小对象和大对象一样；写出的单次长度不超过一个密文块
        assert_eq!(reader.max_request, K64 + 1, "读取请求");
        assert!(sink.max_write <= K64 + TAG_LEN, "写入 {}", sink.max_write);

        let mut src = MeasuredSlice {
            data: &sink.data,
            max_request: 0,
        };
        let mut check = CheckingWriter::default();
        let n = decrypt_stream(&mut src, &mut check, |_| Some(key()), &ID_A).unwrap();
        assert_eq!(n, size);
        assert_eq!(check.pos, size);
        assert_eq!(src.max_request, K64 + TAG_LEN + 1, "解密读取请求");
        assert!(check.max_write <= K64, "解密写入 {}", check.max_write);
    }
}

#[test]
fn sec_004_verify_stream_checks_whole_object() {
    let data = pattern(3 * 4096 + 1, 101);
    let ct = enc_with(&data, &ID_A, 12);
    assert_eq!(
        verify_stream(&ct[..], |_| Some(key()), &ID_A).unwrap(),
        data.len() as u64
    );
    // 篡改最后一块、截断到块边界、对象 ID 不符、缺密钥
    let mut bad = ct.clone();
    *bad.last_mut().unwrap() ^= 1;
    assert!(matches!(
        verify_stream(&bad[..], |_| Some(key()), &ID_A),
        Err(Error::Integrity)
    ));
    let cut = block_range(3, 12, ct.len()).start;
    assert!(matches!(
        verify_stream(&ct[..cut], |_| Some(key()), &ID_A),
        Err(Error::Integrity)
    ));
    assert!(matches!(
        verify_stream(&ct[..], |_| Some(key()), &ID_B),
        Err(Error::Integrity)
    ));
    assert!(matches!(
        verify_stream(&ct[..], |_| None, &ID_A),
        Err(Error::KeyUnavailable)
    ));
}

#[test]
fn sec_004_decrypt_to_vec_returns_plaintext_only_on_success() {
    for size in [0usize, 1, 4095, 4096, 4097, 3 * 4096 + 1, 200_000] {
        let data = pattern(size, 200 + size as u64);
        for log2 in [12u8, 16] {
            let ct = enc_with(&data, &ID_A, log2);
            let got = decrypt_to_vec(&ct[..], |_| Some(key()), &ID_A, size).unwrap();
            assert_eq!(&got[..], &data[..], "明文 {size}，块 2^{log2}");
        }
    }
    let data = pattern(3 * 4096 + 1, 201);
    let ct = enc_with(&data, &ID_A, 12);
    // 篡改第 2 块：流式接口会先输出前两块，封装只给 Err，拿不到任何明文
    let mut bad = ct.clone();
    let r = block_range(2, 12, bad.len());
    bad[r.start + 3] ^= 1;
    assert!(matches!(
        decrypt_to_vec(&bad[..], |_| Some(key()), &ID_A, usize::MAX),
        Err(Error::Integrity)
    ));
    // 截断、对象 ID 不符、缺密钥
    let cut = block_range(3, 12, ct.len()).start;
    assert!(matches!(
        decrypt_to_vec(&ct[..cut], |_| Some(key()), &ID_A, usize::MAX),
        Err(Error::Integrity)
    ));
    assert!(matches!(
        decrypt_to_vec(&ct[..], |_| Some(key()), &ID_B, usize::MAX),
        Err(Error::Integrity)
    ));
    assert!(matches!(
        decrypt_to_vec(&ct[..], |_| None, &ID_A, usize::MAX),
        Err(Error::KeyUnavailable)
    ));
}

#[test]
fn sec_004_decrypt_to_vec_enforces_the_size_limit() {
    let data = pattern(3 * 4096 + 1, 202);
    let ct = enc_with(&data, &ID_A, 12);
    let ok = decrypt_to_vec(&ct[..], |_| Some(key()), &ID_A, data.len()).unwrap();
    assert_eq!(&ok[..], &data[..]);
    for limit in [0, 1, 4096, data.len() - 1] {
        match decrypt_to_vec(&ct[..], |_| Some(key()), &ID_A, limit) {
            Err(Error::Io(e)) => assert_eq!(e.kind(), io::ErrorKind::FileTooLarge, "上限 {limit}"),
            Err(e) => panic!("上限 {limit} 应报 FileTooLarge，实际 {e}"),
            Ok(_) => panic!("上限 {limit} 不应解密成功"),
        }
    }
    // 空对象在上限 0 时成功
    let empty = enc(&[]);
    assert!(
        decrypt_to_vec(&empty[..], |_| Some(key()), &ID_A, 0)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn sec_004_decrypt_to_vec_buffer_growth_keeps_contents() {
    // 超过初始容量（64 KiB）并多次扩容：内容不变，最终容量不超过上限
    let data = pattern(5 * K64 + 123, 203);
    let ct = enc(&data);
    let got = decrypt_to_vec(&ct[..], |_| Some(key()), &ID_A, data.len() + 10).unwrap();
    assert_eq!(&got[..], &data[..]);
    assert!(got.capacity() <= data.len() + 10);
}
