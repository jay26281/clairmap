//! 按块随机访问解密的测试（SEC-004、SBX-006）。
//!
//! 对照物是顺序解密 [`decrypt_stream`]（已与独立实现的已知答案向量对过）：任意偏移、任意长度的读取必须与整体解密的
//! 结果逐字节相同；任何被改动、截断、追加、重排的对象，要么打开失败，要么在交出被改动的块之前失败，且失败时输出缓冲清零。

use std::io::{self, Cursor, Read, Seek, SeekFrom};
use std::sync::{Arc, Mutex};

use super::super::{
    CHUNK_LOG2_V1, Error, HEADER_LEN, KeyId, NONCE_PREFIX_LEN, ObjectId, ObjectKey, TAG_LEN,
    decrypt_stream, encrypt_stream_with, encrypt_with_prefix,
};
use super::{RangedReader, block_count, ciphertext_len, open_ranged};

const KEY: [u8; 32] = [0x42; 32];
const OTHER_KEY: [u8; 32] = [0x43; 32];
const KEY_ID: KeyId = KeyId([1, 2, 3, 4, 5, 6, 7, 8]);
const ID_A: ObjectId = ObjectId([0xAA; 32]);
const ID_B: ObjectId = ObjectId([0xBB; 32]);
const K4: usize = 4096;

fn key() -> ObjectKey {
    ObjectKey::from_bytes(KEY)
}

/// 确定性伪随机数据（xorshift64*）。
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

/// 确定性伪随机数发生器（给偏移与长度用）。
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        if n == 0 { 0 } else { self.next() % n }
    }
}

fn enc(data: &[u8], chunk_log2: u8) -> Vec<u8> {
    let mut out = Vec::new();
    encrypt_stream_with(data, &mut out, &key(), KEY_ID, &ID_A, chunk_log2).unwrap();
    out
}

fn open(file: &[u8], plain_len: u64) -> Result<RangedReader<Cursor<Vec<u8>>>, Error> {
    open_ranged(
        Cursor::new(file.to_vec()),
        file.len() as u64,
        plain_len,
        |_| Some(key()),
        &ID_A,
    )
}

/// 读 `[offset, offset + len)`，断言与 `plain` 的对应片段相同。
fn check_read<R: Read + Seek>(reader: &mut RangedReader<R>, plain: &[u8], offset: u64, len: usize) {
    let mut out = vec![0xEEu8; len];
    reader
        .read_at(offset, &mut out)
        .unwrap_or_else(|e| panic!("读取 {offset}+{len} 失败：{e}"));
    let start = offset as usize;
    assert!(
        out == plain[start..start + len],
        "读取 {offset}+{len} 与整体解密结果不一致"
    );
}

/// 块大小 4 KiB 与 64 KiB 下各种长度的对象：长度 0、1、恰为一块、一块加 1 字节、两块整、末块各种长度。
fn sizes(chunk: usize) -> Vec<usize> {
    let mut sizes = vec![0, 1, chunk - 1, chunk, chunk + 1, 2 * chunk];
    for tail in [1, 2, 15, 16, 17, chunk / 2, chunk - 16, chunk - 1, chunk] {
        sizes.push(2 * chunk + tail);
    }
    sizes
}

#[test]
fn sec_004_ranged_reads_match_whole_decryption_at_every_block_edge_and_random_ranges() {
    for chunk_log2 in [12u8, CHUNK_LOG2_V1] {
        let chunk = 1usize << chunk_log2;
        for (n, size) in sizes(chunk).into_iter().enumerate() {
            let plain = pattern(size, 7 + n as u64);
            let file = enc(&plain, chunk_log2);
            // 对照物：顺序解密
            let mut whole = Vec::new();
            decrypt_stream(&file[..], &mut whole, |_| Some(key()), &ID_A).unwrap();
            assert_eq!(whole, plain);

            let mut reader = open(&file, size as u64).expect("打开");
            assert_eq!(reader.chunk_log2(), chunk_log2);
            assert_eq!(reader.plain_len(), size as u64);

            // 整体
            check_read(&mut reader, &whole, 0, size);
            // 每个块边界两侧：边界前后各 1、2 字节的小读取，以及跨边界的读取
            let blocks = size.div_ceil(chunk).max(1);
            for b in 0..=blocks {
                let edge = (b * chunk).min(size);
                for (from, to) in [
                    (edge.saturating_sub(1), edge),
                    (edge, (edge + 1).min(size)),
                    (edge.saturating_sub(2), (edge + 2).min(size)),
                    (edge.saturating_sub(17), (edge + 17).min(size)),
                ] {
                    check_read(&mut reader, &whole, from as u64, to - from);
                }
            }
            // 确定性的伪随机偏移与长度
            let mut rng = Rng(0x9E37_79B9 ^ size as u64);
            for _ in 0..64 {
                let offset = rng.below(size as u64 + 1);
                let len = rng.below(size as u64 - offset + 1);
                check_read(&mut reader, &whole, offset, len as usize);
            }
        }
    }
}

#[test]
fn sec_004_ranged_reader_decrypts_the_independent_known_answer_vector() {
    // REQ: SEC-009
    // 独立的 Python 实现产生的对象（块大小 4 KiB、100 字节明文，见 object/tests.rs 的已知答案向量）
    let hex = include_str!("../../testdata/object-std-v1-kat.hex").trim();
    let file: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect();
    let kat_key = || ObjectKey::from_bytes(core::array::from_fn(|i| i as u8));
    let id = ObjectId(core::array::from_fn(|i| 0xA0u8.wrapping_add(i as u8)));
    let plain: Vec<u8> = (0..100u8).collect();
    let mut reader = open_ranged(
        Cursor::new(file.clone()),
        file.len() as u64,
        100,
        |h| {
            assert_eq!(h.key_id(), KeyId([0x11; 8]));
            Some(kat_key())
        },
        &id,
    )
    .expect("打开独立实现产生的对象");
    for (offset, len) in [(0u64, 100usize), (0, 1), (99, 1), (37, 41), (100, 0)] {
        check_read(&mut reader, &plain, offset, len);
    }
}

#[test]
fn sec_004_layout_arithmetic_matches_the_adr() {
    // 空对象 = 头部 + 一个标签；整数块不追加空块；溢出返回 None
    assert_eq!(block_count(0, 16), 1);
    assert_eq!(ciphertext_len(0, 16), Some((HEADER_LEN + TAG_LEN) as u64));
    assert_eq!(block_count(65536, 16), 1);
    assert_eq!(block_count(65537, 16), 2);
    assert_eq!(
        ciphertext_len(65537, 16),
        Some((HEADER_LEN + 65537 + 2 * TAG_LEN) as u64)
    );
    assert_eq!(ciphertext_len(u64::MAX - 10, 12), None);
    for chunk_log2 in [12u8, 16, 20] {
        for size in sizes(1 << chunk_log2).into_iter().take(8) {
            let file = enc(&pattern(size, 3), chunk_log2);
            assert_eq!(
                ciphertext_len(size as u64, chunk_log2),
                Some(file.len() as u64)
            );
        }
    }
}

#[test]
fn sbx_006_out_of_range_and_overflowing_requests_are_rejected_without_reading() {
    let plain = pattern(3 * K4 + 5, 11);
    let file = enc(&plain, 12);
    let mut reader = open(&file, plain.len() as u64).unwrap();
    let len = plain.len() as u64;
    let invalid = |r: Result<u32, Error>| matches!(r, Err(Error::Io(ref e)) if e.kind() == io::ErrorKind::InvalidInput);
    let mut one = [0x55u8; 1];
    assert!(invalid(reader.read_at(len, &mut one)), "从末尾读 1 字节");
    assert!(invalid(reader.read_at(len + 1, &mut one)));
    assert!(invalid(reader.read_at(u64::MAX, &mut one)), "加法溢出");
    let mut two = [0u8; 2];
    assert!(invalid(reader.read_at(len - 1, &mut two)), "跨过末尾");
    assert!(invalid(reader.read_at(u64::MAX - 1, &mut two)));
    let mut big = vec![0u8; plain.len() + 1];
    assert!(invalid(reader.read_at(0, &mut big)));
    // 长度为 0：偏移不越界时不读、不计费；越界仍是调用方的错误
    assert_eq!(reader.read_at(0, &mut []).unwrap(), 0);
    assert_eq!(reader.read_at(len, &mut []).unwrap(), 0);
    assert!(invalid(reader.read_at(len + 1, &mut [])));
    assert!(invalid(reader.read_at(u64::MAX, &mut [])));
    // 被拒绝的请求不作废读取器
    check_read(&mut reader, &plain, len - 1, 1);

    // 空对象：只有长度 0 的读取合法
    let empty = enc(&[], 12);
    let mut reader = open(&empty, 0).unwrap();
    assert_eq!(reader.read_at(0, &mut []).unwrap(), 0);
    assert!(invalid(reader.read_at(0, &mut one)));
}

#[test]
fn sbx_006_charge_counts_decrypted_blocks_and_cache_hits_are_free() {
    let plain = pattern(5 * K4 + 100, 13);
    let file = enc(&plain, 12);
    let mut reader = open(&file, plain.len() as u64).unwrap();
    let mut read = |offset: u64, len: usize| {
        let mut out = vec![0u8; len];
        let blocks = reader.read_at(offset, &mut out).unwrap();
        assert!(out == plain[offset as usize..offset as usize + len]);
        blocks
    };
    // 打开时认证末块不计入取数；第一次读末块要解密
    assert_eq!(read(5 * K4 as u64, 100), 1, "末块");
    assert_eq!(read(5 * K4 as u64 + 50, 1), 0, "末块已缓存");
    // 一个字节也按整块计；同一块再读不计
    assert_eq!(read(10, 1), 1);
    assert_eq!(read(4000, 96), 0);
    // 跨两块：块 0 已缓存，块 1 新解密
    assert_eq!(read(4090, 10), 1);
    // 块 0、1 都在缓存里
    assert_eq!(read(0, 2 * K4), 0);
    // 三块的读取：块 2、3、4 都要解密（缓存只留最近两块）
    assert_eq!(read(2 * K4 as u64, 3 * K4), 3);
    // 现在缓存里是块 3、4：读块 4 免费，读块 0 要重新解密
    assert_eq!(read(4 * K4 as u64, 1), 0);
    assert_eq!(read(3 * K4 as u64, 1), 0);
    assert_eq!(read(0, 1), 1);
    // 最近用过的是块 0 与块 3：再读块 4 要解密（替换最久未用的块 3）
    assert_eq!(read(4 * K4 as u64, 1), 1);
    assert_eq!(read(0, 1), 0);
    // 整个对象：6 块，只有开头的块 0 命中（块 4 在读到它之前已被顺序读取挤出缓存）
    assert_eq!(read(0, plain.len()), 5);
}

/// 打开后被改动的对象：打开或读取必须失败；读取失败之前交出的字节都与原文相同；失败时输出清零；之后的读取一律失败。
fn assert_never_releases_tampered_bytes(file: &[u8], plain: &[u8], what: &str) {
    let mut reader = match open(file, plain.len() as u64) {
        Ok(reader) => reader,
        Err(Error::Integrity | Error::Format(_)) => return,
        Err(other) => panic!("{what}：意外的错误 {other:?}"),
    };
    let chunk = 1usize << reader.chunk_log2();
    let mut failed = false;
    for start in (0..plain.len()).step_by(chunk) {
        let end = (start + chunk).min(plain.len());
        let mut out = vec![0xEEu8; end - start];
        match reader.read_at(start as u64, &mut out) {
            Ok(_) => {
                assert!(!failed, "{what}：作废之后又读成功了");
                assert!(out == plain[start..end], "{what}：交出了与原文不同的字节");
            }
            Err(Error::Integrity) => {
                assert!(out.iter().all(|&b| b == 0), "{what}：失败后输出没有清零");
                failed = true;
            }
            Err(other) => panic!("{what}：意外的错误 {other:?}"),
        }
    }
    assert!(failed, "{what}：被改动的对象读完全部内容都没有失败");
}

#[test]
fn sec_004_truncation_to_every_length_fails_at_open() {
    let plain = pattern(2 * K4 + 700, 17);
    let file = enc(&plain, 12);
    for cut in 0..file.len() {
        // 库里的长度不变：文件长度对不上
        assert!(
            matches!(
                open(&file[..cut], plain.len() as u64),
                Err(Error::Integrity | Error::Format(_))
            ),
            "截断到 {cut}"
        );
    }
}

#[test]
fn sec_004_dropping_the_last_block_fails_even_when_the_recorded_length_matches() {
    // 截在块边界上，且库里的长度恰好等于剩下的块：末块标志不符，打开时认证失败
    let plain = pattern(3 * K4, 19);
    let file = enc(&plain, 12);
    let block = K4 + TAG_LEN;
    for kept in 1..3 {
        let cut = &file[..HEADER_LEN + kept * block];
        assert!(
            matches!(open(cut, (kept * K4) as u64), Err(Error::Integrity)),
            "只留 {kept} 块"
        );
    }
    // 只剩头部：长度为 0 的对象也要求有一个带末块标志的块
    assert!(matches!(
        open(&file[..HEADER_LEN], 0),
        Err(Error::Integrity)
    ));
}

#[test]
fn sec_004_appended_data_fails_at_open() {
    let plain = pattern(K4 + 10, 23);
    let file = enc(&plain, 12);
    for extra in [&[0u8][..], &[0u8; TAG_LEN][..], &file[HEADER_LEN..]] {
        let mut longer = file.clone();
        longer.extend_from_slice(extra);
        assert!(matches!(
            open(&longer, plain.len() as u64),
            Err(Error::Integrity)
        ));
    }
    // 追加另一个对象的块，并把库里的长度说大：末块位置不对，认证失败
    let other = enc(&pattern(K4, 29), 12);
    let mut spliced = file[..HEADER_LEN + K4 + TAG_LEN].to_vec();
    spliced.extend_from_slice(&other[HEADER_LEN..]);
    assert!(matches!(
        open(&spliced, 2 * K4 as u64),
        Err(Error::Integrity)
    ));
}

#[test]
fn sec_004_swapped_or_duplicated_blocks_never_release_bytes() {
    let plain = pattern(4 * K4 + 300, 31);
    let file = enc(&plain, 12);
    let block = K4 + TAG_LEN;
    let range = |i: usize| HEADER_LEN + i * block..HEADER_LEN + (i + 1) * block;
    for (a, b) in [(0, 1), (1, 2), (0, 3), (2, 3)] {
        let mut swapped = file.clone();
        let (ra, rb) = (range(a), range(b));
        let block_a = file[ra.clone()].to_vec();
        swapped[ra].copy_from_slice(&file[rb.clone()]);
        swapped[rb].copy_from_slice(&block_a);
        assert_never_releases_tampered_bytes(&swapped, &plain, &format!("交换块 {a}、{b}"));
        let mut duplicated = file.clone();
        duplicated[range(b)].copy_from_slice(&file[range(a)]);
        assert_never_releases_tampered_bytes(&duplicated, &plain, &format!("块 {a} 复制到 {b}"));
    }
}

#[test]
fn sec_004_changing_any_byte_never_releases_tampered_bytes() {
    let plain = pattern(2 * K4 + 333, 37);
    let file = enc(&plain, 12);
    let block = K4 + TAG_LEN;
    let mut positions: Vec<usize> = (0..HEADER_LEN).collect(); // 头部每个字节
    positions.extend((HEADER_LEN..file.len()).step_by(29)); // 各块中间
    for b in 0..3 {
        // 每块的首字节与标签
        let start = HEADER_LEN + b * block;
        let end = (start + block).min(file.len());
        positions.push(start);
        positions.extend(end - TAG_LEN..end);
    }
    positions.push(file.len() - 1);
    for pos in positions {
        let mut tampered = file.clone();
        tampered[pos] ^= 0x01;
        assert_never_releases_tampered_bytes(&tampered, &plain, &format!("改动偏移 {pos}"));
    }
}

#[test]
fn sec_004_wrong_object_id_key_or_length_fails_at_open() {
    let plain = pattern(K4 + 1, 41);
    let file = enc(&plain, 12);
    let len = plain.len() as u64;
    let opened = |key_bytes: Option<[u8; 32]>, id: &ObjectId, plain_len: u64| {
        open_ranged(
            Cursor::new(file.clone()),
            file.len() as u64,
            plain_len,
            |_| key_bytes.map(ObjectKey::from_bytes),
            id,
        )
        .map(|_| ())
    };
    assert!(opened(Some(KEY), &ID_A, len).is_ok());
    assert!(matches!(
        opened(Some(KEY), &ID_B, len),
        Err(Error::Integrity)
    ));
    assert!(matches!(
        opened(Some(OTHER_KEY), &ID_A, len),
        Err(Error::Integrity)
    ));
    assert!(matches!(
        opened(None, &ID_A, len),
        Err(Error::KeyUnavailable)
    ));
    for wrong in [0, 1, len - 1, len + 1, u64::MAX] {
        assert!(
            matches!(opened(Some(KEY), &ID_A, wrong), Err(Error::Integrity)),
            "长度 {wrong}"
        );
    }
    // 文件长度与实际不符（调用方给错元数据）：同样拒绝
    assert!(matches!(
        open_ranged(
            Cursor::new(file.clone()),
            file.len() as u64 + 1,
            len,
            |_| Some(key()),
            &ID_A
        ),
        Err(Error::Integrity)
    ));
}

#[test]
fn sec_004_header_structure_is_checked_before_anything_else() {
    let plain = pattern(100, 43);
    let file = enc(&plain, 12);
    for (offset, value) in [(0usize, 0u8), (8, 2), (9, 2), (10, 11), (10, 21), (11, 1)] {
        let mut bad = file.clone();
        bad[offset] = value;
        let mut asked = false;
        let result = open_ranged(
            Cursor::new(bad.clone()),
            bad.len() as u64,
            100,
            |_| {
                asked = true;
                Some(key())
            },
            &ID_A,
        );
        assert!(matches!(result, Err(Error::Format(_))), "偏移 {offset}");
        assert!(!asked, "结构检查不过就不取密钥");
    }
    assert!(matches!(open(&file[..10], 100), Err(Error::Format(_))));
    // 头部改成另一个合法的块大小：长度推算或末块认证失败
    let mut other_chunk = file.clone();
    other_chunk[10] = 13;
    assert!(matches!(open(&other_chunk, 100), Err(Error::Integrity)));
}

/// 可在读取器打开之后改动内容的共享缓冲（模拟别的程序改动、截短、替换对象文件）。
#[derive(Clone)]
struct Shared {
    data: Arc<Mutex<Vec<u8>>>,
    pos: u64,
}

impl Read for Shared {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let data = self.data.lock().unwrap();
        let start = (self.pos as usize).min(data.len());
        let n = buf.len().min(data.len() - start);
        buf[..n].copy_from_slice(&data[start..start + n]);
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for Shared {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        match pos {
            SeekFrom::Start(p) => self.pos = p,
            _ => return Err(io::Error::from(io::ErrorKind::Unsupported)),
        }
        Ok(self.pos)
    }
}

#[test]
fn sec_004_changes_after_open_are_caught_on_read() {
    let plain = pattern(3 * K4 + 9, 47);
    let file = enc(&plain, 12);
    let block = K4 + TAG_LEN;
    let open_shared = || {
        let shared = Shared {
            data: Arc::new(Mutex::new(file.clone())),
            pos: 0,
        };
        let reader = open_ranged(
            shared.clone(),
            file.len() as u64,
            plain.len() as u64,
            |_| Some(key()),
            &ID_A,
        )
        .unwrap();
        (shared.data, reader)
    };

    // 改动中间一块：读它失败，输出清零，读取器作废
    let (data, mut reader) = open_shared();
    check_read(&mut reader, &plain, 0, 10);
    data.lock().unwrap()[HEADER_LEN + block + 5] ^= 0x80;
    let mut out = vec![0xEEu8; 2 * K4];
    assert!(matches!(reader.read_at(0, &mut out), Err(Error::Integrity)));
    assert!(out.iter().all(|&b| b == 0), "失败后输出清零");
    let mut one = [0u8; 1];
    assert!(
        matches!(reader.read_at(0, &mut one), Err(Error::Integrity)),
        "作废之后连缓存里的块也不再交出"
    );

    // 截短：读到被截掉的块时失败（读不全按完整性失败）
    let (data, mut reader) = open_shared();
    data.lock().unwrap().truncate(HEADER_LEN + 2 * block);
    check_read(&mut reader, &plain, 0, 2 * K4);
    assert!(matches!(
        reader.read_at(3 * K4 as u64, &mut one),
        Err(Error::Integrity)
    ));

    // 整个换成同一明文的另一次加密（nonce 前缀不同）：读取用打开时的头部，全部失败
    let (data, mut reader) = open_shared();
    let mut again = Vec::new();
    encrypt_with_prefix(
        &plain[..],
        &mut again,
        &key(),
        KEY_ID,
        &ID_A,
        12,
        [9u8; NONCE_PREFIX_LEN],
    )
    .unwrap();
    assert_eq!(again.len(), file.len());
    *data.lock().unwrap() = again;
    assert!(matches!(reader.read_at(0, &mut one), Err(Error::Integrity)));
}

#[test]
fn sec_004_non_canonical_empty_final_block_is_rejected_at_open() {
    use aead_stream::EncryptorBE32;
    use chacha20poly1305::XChaCha20Poly1305;
    // “满块 + 空末块”在 STREAM 层合法，但不是本格式的规范编码：由库里的长度推出的块数只有 1，文件长度对不上；
    // 把长度说成更长也对不上（满块之后的空末块不可能由任何明文长度推出）
    let prefix = [7u8; NONCE_PREFIX_LEN];
    let mut tmp = Vec::new();
    encrypt_with_prefix(&[][..], &mut tmp, &key(), KEY_ID, &ID_A, 12, prefix).unwrap();
    let header = &tmp[..HEADER_LEN];
    let mut aad = header.to_vec();
    aad.extend_from_slice(&ID_A.0);
    let k = aead_stream::Key::<XChaCha20Poly1305>::from(KEY);
    let n = super::super::StreamNonce::from(prefix);
    let mut e = EncryptorBE32::<XChaCha20Poly1305>::new(&k, &n);
    let mut b0 = pattern(K4, 91);
    e.encrypt_next_in_place(&aad, &mut b0).unwrap();
    let mut b1: Vec<u8> = Vec::new();
    e.encrypt_last_in_place(&aad, &mut b1).unwrap();
    let mut file = header.to_vec();
    file.extend_from_slice(&b0);
    file.extend_from_slice(&b1);
    for claimed in [K4 as u64, K4 as u64 + 1, 2 * K4 as u64, 0] {
        assert!(
            matches!(open(&file, claimed), Err(Error::Integrity)),
            "声称长度 {claimed}"
        );
    }
}

#[test]
fn sec_006_reader_debug_and_errors_hold_no_secrets() {
    let plain = b"CANARY-RANGED-PLAINTEXT".repeat(10);
    let file = enc(&plain, 12);
    let mut reader = open(&file, plain.len() as u64).unwrap();
    let mut out = vec![0u8; plain.len()];
    reader.read_at(0, &mut out).unwrap();
    let text = format!("{reader:?}");
    assert!(!text.contains("CANARY") && !text.contains("66"), "{text}"); // 0x42 = 66
    assert!(!text.to_lowercase().contains("aa"), "不含对象 ID：{text}");
    let mut bad = file.clone();
    bad[HEADER_LEN + 3] ^= 1;
    let error = open(&bad, plain.len() as u64).unwrap_err();
    assert_eq!(error.to_string(), "完整性检查失败");
}
