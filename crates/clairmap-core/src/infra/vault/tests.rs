//! 对象存储的测试（SEC-004、SEC-006、ING-003、LOG-004）。
//!
//! 写入协议的每一步都用真实文件系统验证；fsync 顺序、硬链接降级、重试间隔、磁盘写满靠 `RecordingFs`（注入点）验证。
//! 并发用线程；暂存清扫与“正在写入的暂存文件持有锁”用一个被门控的输入流在写入中途清扫。

use std::collections::{BTreeSet, VecDeque};
use std::fs;
use std::io::{self, Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Barrier, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use sha2::{Digest, Sha256};
use tempfile::TempDir;

use super::publish::{FsOps, RealFs, is_lock_conflict, is_sharing_conflict};
use super::*;
use crate::infra::crypto::keystore::{create_master_key, create_project_keys};
use crate::infra::crypto::object::{HEADER_LEN, TAG_LEN};
use crate::infra::fsutil::hard_link_unsupported;
use crate::infra::ids::{HmacIds, uuid_v7};

// ---------------------------------------------------------------------------------------------
// 夹具
// ---------------------------------------------------------------------------------------------

/// 一个临时的项目：主密钥、`project.key`（含项目 ID 密钥）与项目目录。
struct Fixture {
    _root: TempDir,
    project_dir: PathBuf,
    keys: ProjectKeys,
    ids: HmacIds,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("临时目录");
        let master = create_master_key(&root.path().join("keys")).expect("主密钥");
        let project_dir = root.path().join("data").join("projects").join("p1");
        let project_id = uuid_v7().expect("项目 ID");
        let keys = create_project_keys(&master, &project_dir, &project_id).expect("项目密钥");
        let ids = HmacIds::new(keys.id_key());
        Self {
            _root: root,
            project_dir,
            keys,
            ids,
        }
    }

    fn vault(&self) -> Vault {
        Vault::open(&self.project_dir, &self.keys).expect("打开对象存储")
    }

    fn vault_with(&self, fs: Arc<dyn FsOps>) -> Vault {
        Vault::open_with(&self.project_dir, &self.keys, fs).expect("打开对象存储")
    }

    fn id_of(&self, bytes: &[u8]) -> ObjectId {
        self.ids.object_id(&sha256(bytes))
    }

    fn objects(&self) -> PathBuf {
        self.project_dir.join(OBJECTS_DIR)
    }

    fn staging(&self) -> PathBuf {
        self.project_dir.join(STAGING_DIR)
    }

    /// 存一段内容，返回它的对象 ID。
    fn put(&self, vault: &Vault, bytes: &[u8]) -> (ObjectId, Stored) {
        let id = self.id_of(bytes);
        let stored = vault
            .store_bytes(&id, bytes, Mode::Normal)
            .expect("写入对象");
        (id, stored)
    }
}

fn sha256(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// 确定的伪随机内容（xorshift），不同种子互不相同。
fn pattern(len: usize, seed: u64) -> Vec<u8> {
    let mut reader = PatternReader::new(len as u64, seed);
    let mut out = Vec::with_capacity(len);
    reader.read_to_end(&mut out).expect("内存读取不会失败");
    out
}

/// 不占内存的确定内容流。
struct PatternReader {
    remaining: u64,
    state: u64,
}

impl PatternReader {
    fn new(len: u64, seed: u64) -> Self {
        Self {
            remaining: len,
            state: seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1,
        }
    }
}

impl Read for PatternReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        // 故意每次少给一点，让块边界落在不同位置
        let want = buf
            .len()
            .min(7919)
            .min(usize::try_from(self.remaining).unwrap_or(usize::MAX));
        for byte in &mut buf[..want] {
            self.state ^= self.state << 13;
            self.state ^= self.state >> 7;
            self.state ^= self.state << 17;
            *byte = (self.state >> 32) as u8;
        }
        self.remaining -= want as u64;
        Ok(want)
    }
}

/// 目录树里的全部文件（递归）。
fn all_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return out;
    };
    for entry in entries {
        let entry = entry.expect("目录项");
        let path = entry.path();
        if entry.file_type().expect("类型").is_dir() {
            out.extend(all_files(&path));
        } else {
            out.push(path);
        }
    }
    out.sort();
    out
}

/// 目录树里的全部条目名（含目录名）。
fn all_names(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return out;
    };
    for entry in entries {
        let entry = entry.expect("目录项");
        out.push(entry.file_name().to_string_lossy().into_owned());
        if entry.file_type().expect("类型").is_dir() {
            out.extend(all_names(&entry.path()));
        }
    }
    out
}

fn dir_is_empty(dir: &Path) -> bool {
    fs::read_dir(dir).expect("读目录").next().is_none()
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty()
        && haystack
            .windows(needle.len())
            .any(|window| window == needle)
}

// ---------------------------------------------------------------------------------------------
// 记录调用顺序、注入故障的文件系统
// ---------------------------------------------------------------------------------------------

#[derive(Default)]
struct RecordingFs {
    root: Mutex<PathBuf>,
    events: Mutex<Vec<String>>,
    sleeps: Mutex<Vec<Duration>>,
    create_errors: Mutex<VecDeque<io::Error>>,
    sync_file_errors: Mutex<VecDeque<io::Error>>,
    link_errors: Mutex<VecDeque<io::Error>>,
}

impl RecordingFs {
    fn new(project_dir: &Path) -> Arc<Self> {
        let fs = Self::default();
        *fs.root.lock().unwrap() = project_dir.to_path_buf();
        Arc::new(fs)
    }

    fn note(&self, event: String) {
        self.events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(event);
    }

    /// 相对项目目录的路径（统一用 `/`），暂存文件名里的 UUID 换成 `<tmp>`。
    fn rel(&self, path: &Path) -> String {
        let root = self.root.lock().unwrap().clone();
        let rel = path.strip_prefix(&root).map_or_else(
            |_| "<outside>".to_string(),
            |rel| rel.to_string_lossy().replace('\\', "/"),
        );
        match rel.strip_prefix("staging/") {
            Some(_) => "staging/<tmp>".to_string(),
            None => rel,
        }
    }

    fn take_events(&self) -> Vec<String> {
        std::mem::take(&mut *self.events.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn push_link_error(&self, error: io::Error) {
        self.link_errors.lock().unwrap().push_back(error);
    }
}

impl FsOps for RecordingFs {
    fn create_staging(&self, path: &Path) -> io::Result<File> {
        self.note("create_staging".to_string());
        if let Some(error) = self.create_errors.lock().unwrap().pop_front() {
            return Err(error);
        }
        RealFs.create_staging(path)
    }

    fn create_dir(&self, path: &Path) -> io::Result<()> {
        self.note(format!("create_dir {}", self.rel(path)));
        RealFs.create_dir(path)
    }

    fn sync_file(&self, file: &File) -> io::Result<()> {
        self.note("sync_file".to_string());
        if let Some(error) = self.sync_file_errors.lock().unwrap().pop_front() {
            return Err(error);
        }
        RealFs.sync_file(file)
    }

    fn sync_dir(&self, path: &Path) -> io::Result<()> {
        self.note(format!("sync_dir {}", self.rel(path)));
        RealFs.sync_dir(path)
    }

    fn hard_link(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.note("hard_link".to_string());
        if let Some(error) = self.link_errors.lock().unwrap().pop_front() {
            return Err(error);
        }
        RealFs.hard_link(from, to)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        self.note("rename".to_string());
        RealFs.rename(from, to)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.note(format!("remove_file {}", self.rel(path)));
        RealFs.remove_file(path)
    }

    fn sleep(&self, duration: Duration) {
        // 不真的睡：只记下间隔
        self.sleeps
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(duration);
    }
}

// ---------------------------------------------------------------------------------------------
// 往返、布局与无明文
// ---------------------------------------------------------------------------------------------

#[test]
fn sec_004_objects_round_trip_across_block_boundaries_and_land_in_the_sharded_layout() {
    let fx = Fixture::new();
    let vault = fx.vault();
    assert!(fx.objects().is_dir() && fx.staging().is_dir());
    let block = 1usize << 16;
    for (index, len) in [0usize, 1, 100, block - 1, block, block + 1, 3 * block + 17]
        .into_iter()
        .enumerate()
    {
        let bytes = pattern(len, 100 + index as u64);
        let (id, stored) = fx.put(&vault, &bytes);
        assert!(!stored.existed, "{len}");
        assert_eq!(stored.key_id, KeyId(fx.keys.dek_id_bytes()));

        // 布局：objects/ab/cd/<64 位十六进制>
        let hex = hex_encode(&id.0);
        let path = fx.objects().join(&hex[0..2]).join(&hex[2..4]).join(&hex);
        assert!(path.is_file(), "{len}：{path:?}");
        assert_eq!(vault.object_path_for_tests(&id), path);
        assert_eq!(
            fs::metadata(&path).expect("元数据").len(),
            stored.stored_len
        );
        assert_eq!(
            object::plaintext_len_hint(stored.stored_len, 16),
            Some(len as u64)
        );

        // 读回、校验、便宜检查
        let back = vault.read_to_vec(&id, len.max(1)).expect("读回");
        assert_eq!(&back[..], &bytes[..], "{len}");
        assert_eq!(vault.verify(&id).expect("校验"), len as u64);
        assert_eq!(
            vault.check_cheap(&id, len as u64),
            Health::Ok(KeyId(fx.keys.dek_id_bytes()))
        );
    }
    assert!(dir_is_empty(&fx.staging()), "暂存目录不留任何东西");
}

#[test]
fn sec_004_store_stream_handles_multi_megabyte_input_in_bounded_pieces() {
    let fx = Fixture::new();
    let vault = fx.vault();
    let len = 3 * 1024 * 1024 + 17;
    // 第一遍：流式算哈希与长度
    let first = hash_stream(PatternReader::new(len, 9), len).expect("第一遍");
    assert_eq!(first.len, len);
    let id = fx.ids.object_id(&first.sha256);
    // 第二遍：边读边加密边重算
    let stored = vault
        .store_stream(
            &id,
            PatternReader::new(len, 9),
            Expect {
                sha256: first.sha256,
                len,
            },
            Mode::Normal,
        )
        .expect("写入");
    assert!(!stored.existed);
    // 流式解密（只在测试里存在）：哈希与长度一致
    struct HashSink(Sha256, u64);
    impl io::Write for HashSink {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            self.0.update(data);
            self.1 += data.len() as u64;
            Ok(data.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut sink = HashSink(Sha256::new(), 0);
    let read = vault
        .read_stream_for_tests(&id, &mut sink)
        .expect("流式读取");
    assert_eq!((read, sink.1), (len, len));
    assert_eq!(<[u8; 32]>::from(sink.0.finalize()), first.sha256);
    assert_eq!(vault.verify(&id).expect("校验"), len);
    assert_eq!(
        vault.check_cheap(&id, len),
        Health::Ok(KeyId(fx.keys.dek_id_bytes()))
    );
    // 太大的对象不能整个读进内存
    assert_eq!(
        vault.read_to_vec(&id, 1024).expect_err("超过上限"),
        VaultError::TooLarge
    );
}

#[test]
fn ing_003_the_project_directory_holds_no_plaintext_hash_name_or_content() {
    let fx = Fixture::new();
    let vault = fx.vault();
    let marker = b"MARKER-secret-plaintext-0123456789 MARKER";
    let mut content = Vec::new();
    for _ in 0..40 {
        content.extend_from_slice(marker);
    }
    let digest = sha256(&content);
    let (id, _) = fx.put(&vault, &content);
    assert_ne!(id.0, digest, "对象 ID 是 HMAC，不是明文哈希");

    let digest_hex = hex_encode(&digest);
    for path in all_files(&fx.project_dir) {
        let bytes = fs::read(&path).expect("读文件");
        assert!(!contains(&bytes, marker), "{path:?} 含明文");
        assert!(!contains(&bytes, &digest), "{path:?} 含明文哈希的原始字节");
        assert!(
            !contains(&bytes, digest_hex.as_bytes())
                && !contains(&bytes, digest_hex.to_uppercase().as_bytes()),
            "{path:?} 含明文哈希的十六进制"
        );
    }
    for name in all_names(&fx.project_dir) {
        assert!(!name.contains(&digest_hex), "{name} 含明文哈希");
    }
    // 对象文件名正是 HMAC 派生的 ID
    assert!(all_names(&fx.objects()).contains(&hex_encode(&id.0)));
}

// ---------------------------------------------------------------------------------------------
// 发布：原子、不覆盖、并发
// ---------------------------------------------------------------------------------------------

#[test]
fn sec_004_vault_publish_is_atomic_and_never_overwrites() {
    let fx = Fixture::new();
    let vault = fx.vault();
    let bytes = pattern(200_000, 5);
    let id = fx.id_of(&bytes);
    let workers = 8;
    let barrier = Barrier::new(workers);
    let outcomes: Vec<Result<Stored, VaultError>> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                let (vault, barrier, bytes) = (&vault, &barrier, &bytes);
                scope.spawn(move || {
                    barrier.wait();
                    vault.store_bytes(&id, bytes, Mode::Normal)
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("线程正常结束"))
            .collect()
    });
    let stored: Vec<Stored> = outcomes
        .into_iter()
        .map(|outcome| outcome.expect("并发发布同一个对象都应成功，没有共享冲突之类的错误"))
        .collect();
    assert_eq!(
        stored.iter().filter(|s| !s.existed).count(),
        1,
        "恰有一个赢家：{stored:?}"
    );
    assert_eq!(stored.iter().filter(|s| s.existed).count(), workers - 1);

    let files = all_files(&fx.objects());
    assert_eq!(files.len(), 1, "只有一个对象文件：{files:?}");
    assert!(dir_is_empty(&fx.staging()), "输家的暂存文件都已清理");
    assert_eq!(vault.verify(&id).expect("校验"), bytes.len() as u64);

    // 再写一次：不覆盖，对象文件的字节完全不变
    let before = fs::read(&files[0]).expect("读对象");
    let again = vault
        .store_bytes(&id, &bytes, Mode::Normal)
        .expect("再次写入");
    assert!(again.existed);
    assert_eq!(fs::read(&files[0]).expect("读对象"), before, "不得覆盖");
}

#[test]
fn sec_004_many_threads_storing_distinct_objects_all_succeed_and_leave_no_residue() {
    let fx = Fixture::new();
    let vault = fx.vault();
    let ids: Vec<(ObjectId, Vec<u8>)> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..8u64)
            .map(|worker| {
                let (fx, vault) = (&fx, &vault);
                scope.spawn(move || {
                    (0..20u64)
                        .map(|index| {
                            let bytes = pattern(
                                1 + (worker * 31 + index * 7) as usize,
                                worker * 100 + index,
                            );
                            let (id, stored) = fx.put(vault, &bytes);
                            assert!(!stored.existed);
                            (id, bytes)
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|handle| handle.join().expect("线程正常结束"))
            .collect()
    });
    assert_eq!(ids.len(), 160);
    for (id, bytes) in &ids {
        assert_eq!(
            &vault.read_to_vec(id, 1 << 20).expect("读回")[..],
            &bytes[..]
        );
    }
    let scanned: BTreeSet<[u8; 32]> = vault.scan_ids().map(|id| id.expect("扫描").0).collect();
    assert_eq!(scanned.len(), 160);
    assert!(dir_is_empty(&fx.staging()));
}

// ---------------------------------------------------------------------------------------------
// 校验：改名、损坏、孤儿、Replace
// ---------------------------------------------------------------------------------------------

#[test]
fn sec_004_a_renamed_object_fails_verification_because_the_id_is_bound_to_the_ciphertext() {
    let fx = Fixture::new();
    let vault = fx.vault();
    let bytes = pattern(70_000, 1);
    let (id, _) = fx.put(&vault, &bytes);
    let other = fx.id_of(b"some other content");
    assert_ne!(id, other);

    // 把对象文件放到另一个对象 ID 的路径上（攻击者改名、或磁盘上的错位）
    let target = vault.object_path_for_tests(&other);
    fs::create_dir_all(target.parent().expect("父目录")).expect("建目录");
    fs::copy(vault.object_path_for_tests(&id), &target).expect("复制");
    assert_eq!(
        vault.verify(&other).expect_err("改名后必须失败"),
        VaultError::Integrity
    );
    assert_eq!(
        vault
            .read_to_vec(&other, 1 << 20)
            .expect_err("改名后必须失败"),
        VaultError::Integrity
    );
    // 便宜检查只看头部与长度，不会发现它：这正是“复用前对孤儿做完整校验”的原因
    assert_eq!(
        vault.check_cheap(&other, bytes.len() as u64),
        Health::Ok(KeyId(fx.keys.dek_id_bytes()))
    );
    // 原对象不受影响
    assert_eq!(vault.verify(&id).expect("校验"), bytes.len() as u64);
}

#[test]
fn sec_004_corruption_is_detected_by_verify_and_the_cheap_check_catches_length_damage() {
    let fx = Fixture::new();
    let vault = fx.vault();
    let len = 150_000usize;
    let bytes = pattern(len, 2);
    let (id, stored) = fx.put(&vault, &bytes);
    let path = vault.object_path_for_tests(&id);
    let original = fs::read(&path).expect("读对象");
    let size = len as u64;
    let healthy = Health::Ok(KeyId(fx.keys.dek_id_bytes()));
    let restore = || fs::write(&path, &original).expect("还原");

    // 翻转中间一个字节：长度不变，便宜检查过，完整校验必须失败
    let mut flipped = original.clone();
    flipped[HEADER_LEN + 70_000] ^= 0x01;
    fs::write(&path, &flipped).expect("篡改");
    assert_eq!(vault.verify(&id).expect_err("篡改"), VaultError::Integrity);
    assert_eq!(
        vault.read_to_vec(&id, 1 << 20).expect_err("篡改"),
        VaultError::Integrity
    );
    assert_eq!(vault.check_cheap(&id, size), healthy);

    // 翻转头部里的 nonce 前缀：同样只有完整校验发现
    restore();
    let mut header_flip = original.clone();
    header_flip[HEADER_LEN - 1] ^= 0x80;
    fs::write(&path, &header_flip).expect("篡改");
    assert_eq!(
        vault.verify(&id).expect_err("头部篡改"),
        VaultError::Integrity
    );

    // 在块边界上截断：是合法的长度，但内容少了；便宜检查按长度判为损坏，完整校验认证失败
    restore();
    let block = (1usize << 16) + TAG_LEN;
    fs::write(&path, &original[..HEADER_LEN + block]).expect("截断");
    assert_eq!(vault.check_cheap(&id, size), Health::Damaged);
    assert_eq!(vault.verify(&id).expect_err("截断"), VaultError::Integrity);

    // 块中间截断、追加字节、空文件、魔数损坏
    restore();
    fs::write(&path, &original[..original.len() - 5]).expect("截断");
    assert_eq!(vault.check_cheap(&id, size), Health::Damaged);
    assert_eq!(vault.verify(&id).expect_err("截断"), VaultError::Integrity);
    let mut longer = original.clone();
    longer.push(0);
    fs::write(&path, &longer).expect("追加");
    assert_eq!(vault.check_cheap(&id, size), Health::Damaged);
    assert_eq!(vault.verify(&id).expect_err("追加"), VaultError::Integrity);
    fs::write(&path, b"").expect("清空");
    assert_eq!(vault.check_cheap(&id, size), Health::Damaged);
    assert_eq!(
        vault.verify(&id).expect_err("空文件"),
        VaultError::Integrity
    );
    let mut bad_magic = original.clone();
    bad_magic[0] ^= 0xFF;
    fs::write(&path, &bad_magic).expect("改魔数");
    assert_eq!(vault.check_cheap(&id, size), Health::Damaged);
    assert_eq!(vault.verify(&id).expect_err("魔数"), VaultError::Integrity);

    // 还原后一切正常
    restore();
    assert_eq!(vault.check_cheap(&id, size), healthy);
    assert_eq!(vault.verify(&id).expect("校验"), size);
    assert_eq!(stored.stored_len, original.len() as u64);
}

#[test]
fn sec_004_check_cheap_reports_ok_missing_and_damaged() {
    let fx = Fixture::new();
    let vault = fx.vault();
    let bytes = pattern(1000, 3);
    let (id, _) = fx.put(&vault, &bytes);
    assert_eq!(
        vault.check_cheap(&id, 1000),
        Health::Ok(KeyId(fx.keys.dek_id_bytes()))
    );
    assert_eq!(vault.check_cheap(&id, 999), Health::Damaged, "大小对不上");
    assert_eq!(vault.check_cheap(&id, 1001), Health::Damaged);
    assert_eq!(
        vault.check_cheap(&fx.id_of(b"never stored"), 5),
        Health::Missing
    );

    // 对象路径上是目录、或是垃圾文件
    let dir_id = fx.id_of(b"a directory");
    fs::create_dir_all(vault.object_path_for_tests(&dir_id)).expect("建目录");
    assert_eq!(vault.check_cheap(&dir_id, 11), Health::Damaged);
    let junk_id = fx.id_of(b"junk");
    let junk_path = vault.object_path_for_tests(&junk_id);
    fs::create_dir_all(junk_path.parent().expect("父目录")).expect("建目录");
    fs::write(&junk_path, vec![0x41u8; 200]).expect("写垃圾");
    assert_eq!(vault.check_cheap(&junk_id, 100), Health::Damaged);

    // 整个对象被删（掉电丢了目录项）：缺失
    fs::remove_file(vault.object_path_for_tests(&id)).expect("删对象");
    assert_eq!(vault.check_cheap(&id, 1000), Health::Missing);
    assert_eq!(vault.verify(&id).expect_err("缺失"), VaultError::Missing);
    assert_eq!(
        vault.read_to_vec(&id, 4096).expect_err("缺失"),
        VaultError::Missing
    );
}

#[test]
fn sec_004_normal_mode_never_repairs_and_replace_swaps_a_bad_object_for_a_good_one() {
    let fx = Fixture::new();
    let vault = fx.vault();
    let bytes = pattern(90_000, 4);
    let (id, _) = fx.put(&vault, &bytes);
    let path = vault.object_path_for_tests(&id);

    // 损坏对象：Normal 不动它
    let mut broken = fs::read(&path).expect("读对象");
    broken[HEADER_LEN + 10] ^= 0x55;
    fs::write(&path, &broken).expect("篡改");
    let again = vault
        .store_bytes(&id, &bytes, Mode::Normal)
        .expect("Normal");
    assert!(again.existed);
    assert_eq!(fs::read(&path).expect("读对象"), broken, "Normal 永不覆盖");
    assert_eq!(
        vault.verify(&id).expect_err("仍然是坏的"),
        VaultError::Integrity
    );

    // Replace：先删坏对象再发布
    let repaired = vault
        .store_bytes(&id, &bytes, Mode::Replace)
        .expect("Replace");
    assert!(!repaired.existed);
    assert_eq!(vault.verify(&id).expect("校验"), bytes.len() as u64);
    assert_eq!(
        &vault.read_to_vec(&id, 1 << 20).expect("读回")[..],
        &bytes[..]
    );
    assert!(dir_is_empty(&fx.staging()));

    // 缺失的对象（孤儿相反的情形）：Replace 同样能写
    fs::remove_file(&path).expect("删对象");
    let rewritten = vault
        .store_bytes(&id, &bytes, Mode::Replace)
        .expect("Replace 缺失的对象");
    assert!(!rewritten.existed);
    assert_eq!(vault.verify(&id).expect("校验"), bytes.len() as u64);
}

#[test]
fn sec_004_orphans_are_found_by_scan_and_verified_in_full_before_reuse() {
    let fx = Fixture::new();
    let vault = fx.vault();
    // “孤儿”：对象在盘上，库里没有行。vault 看到的就是已发布的对象
    let ids: BTreeSet<[u8; 32]> = (0..5u64)
        .map(|index| {
            fx.put(&vault, &pattern(500 + index as usize, 50 + index))
                .0
                .0
        })
        .collect();
    // 与布局不符的条目一律忽略：错位的文件、大写名、短名、目录、别的目录里的文件
    let some = *ids.iter().next().expect("至少一个");
    let hex = hex_encode(&some);
    let top = fx.objects().join(&hex[0..2]);
    fs::write(top.join(&hex[2..4]).join("README.txt"), b"x").expect("写杂项");
    fs::write(top.join(&hex), b"x").expect("错位的文件");
    fs::write(fx.objects().join(hex.to_uppercase()), b"x").expect("大写名");
    fs::create_dir_all(fx.objects().join("zz").join("yy")).expect("无效分片目录");
    fs::write(fx.objects().join("zz").join("yy").join(&hex), b"x").expect("无效分片下的文件");
    let wrong_shard = fx.objects().join("00").join("00");
    fs::create_dir_all(&wrong_shard).expect("分片目录");
    fs::write(wrong_shard.join(&hex), b"x").expect("前缀与目录不一致的文件");

    let scanned: Vec<io::Result<ObjectId>> = vault.scan_ids().collect();
    let found: BTreeSet<[u8; 32]> = scanned
        .into_iter()
        .map(|id| id.expect("扫描不应出错").0)
        .collect();
    assert_eq!(found, ids);
    // 孤儿沿用前必须完整校验
    for id in &ids {
        assert!(vault.verify(&ObjectId(*id)).is_ok());
    }
}

#[test]
fn sec_004_an_object_written_under_another_projects_key_is_an_integrity_failure() {
    let (a, b) = (Fixture::new(), Fixture::new());
    let (vault_a, vault_b) = (a.vault(), b.vault());
    let bytes = pattern(3000, 6);
    let (id, _) = a.put(&vault_a, &bytes);
    // 两个项目的 ID 密钥不同，同一内容得到不同的对象 ID
    assert_ne!(id, b.id_of(&bytes));
    // 把 A 的对象放到 B 的同一路径下：B 不认识这把密钥
    let target = vault_b.object_path_for_tests(&id);
    fs::create_dir_all(target.parent().expect("父目录")).expect("建目录");
    fs::copy(vault_a.object_path_for_tests(&id), &target).expect("复制");
    assert_eq!(
        vault_b.verify(&id).expect_err("密钥不认识"),
        VaultError::Integrity
    );
}

// ---------------------------------------------------------------------------------------------
// 失败：源文件变化、读取失败、磁盘满、项目消失
// ---------------------------------------------------------------------------------------------

/// 读取时记下总共被读走多少字节的输入流。
struct Counting<R> {
    inner: R,
    taken: Arc<Mutex<u64>>,
}

impl<R: Read> Read for Counting<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let read = self.inner.read(buf)?;
        *self.taken.lock().unwrap() += read as u64;
        Ok(read)
    }
}

#[test]
fn sec_004_source_changes_between_the_two_reads_are_reported_and_leave_nothing_behind() {
    let fx = Fixture::new();
    let vault = fx.vault();
    let bytes = pattern(100_000, 7);
    let expect = Expect {
        sha256: sha256(&bytes),
        len: bytes.len() as u64,
    };
    let id = fx.ids.object_id(&expect.sha256);

    let mut shorter = bytes.clone();
    shorter.truncate(99_999);
    let mut longer = bytes.clone();
    longer.extend_from_slice(b"xx");
    let mut same_length = bytes.clone();
    same_length[50_000] ^= 1;
    for (what, input) in [
        ("变短", shorter),
        ("变长", longer),
        ("同长度改内容", same_length),
    ] {
        let result = vault.store_stream(&id, Cursor::new(input), expect, Mode::Normal);
        assert_eq!(result.expect_err(what), VaultError::SourceChanged, "{what}");
        assert!(dir_is_empty(&fx.staging()), "{what}：暂存文件已删除");
        assert!(
            dir_is_empty(&fx.objects()),
            "{what}：没有发布任何对象，也没有建分片目录"
        );
    }

    // 输入是无穷的：最多读走 expect.len + 1 个字节，不会无界读取
    let taken = Arc::new(Mutex::new(0u64));
    let endless = Counting {
        inner: io::repeat(b'z'),
        taken: Arc::clone(&taken),
    };
    let small = Expect {
        sha256: sha256(&[b'z'; 10]),
        len: 10,
    };
    let result = vault.store_stream(
        &fx.ids.object_id(&small.sha256),
        endless,
        small,
        Mode::Normal,
    );
    assert_eq!(result.expect_err("无穷输入"), VaultError::SourceChanged);
    assert!(
        *taken.lock().unwrap() <= 11,
        "读走了 {}",
        *taken.lock().unwrap()
    );
    assert!(dir_is_empty(&fx.staging()));
    assert_eq!(vault.scan_ids().count(), 0);
}

#[test]
fn sec_004_input_read_failures_are_a_separate_class_from_storage_failures() {
    struct FailAfter {
        left: usize,
        error: fn() -> io::Error,
    }
    impl Read for FailAfter {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if self.left == 0 {
                return Err((self.error)());
            }
            let n = buf.len().min(self.left);
            buf[..n].fill(7);
            self.left -= n;
            Ok(n)
        }
    }
    let fx = Fixture::new();
    let vault = fx.vault();
    let expect = Expect {
        sha256: sha256(&[7u8; 100_000]),
        len: 100_000,
    };
    let id = fx.ids.object_id(&expect.sha256);

    let denied = FailAfter {
        left: 70_000,
        error: || io::Error::from(io::ErrorKind::PermissionDenied),
    };
    assert_eq!(
        vault
            .store_stream(&id, denied, expect, Mode::Normal)
            .expect_err("读失败"),
        VaultError::SourceRead {
            kind: io::ErrorKind::PermissionDenied,
            os_code: None
        }
    );
    // Windows 的共享冲突码（32）原样带出，调用方据此区分“被别的程序锁住”
    let locked = FailAfter {
        left: 10,
        error: || io::Error::from_raw_os_error(32),
    };
    match vault
        .store_stream(&id, locked, expect, Mode::Normal)
        .expect_err("读失败")
    {
        VaultError::SourceRead { os_code, .. } => assert_eq!(os_code, Some(32)),
        other => panic!("预期 SourceRead，实际 {other:?}"),
    }
    assert!(dir_is_empty(&fx.staging()), "失败后不留暂存文件");
    assert_eq!(vault.scan_ids().count(), 0);
}

#[test]
fn sec_004_disk_full_is_its_own_class_and_leaves_no_staging_file() {
    let fx = Fixture::new();
    let recording = RecordingFs::new(&fx.project_dir);
    let vault = fx.vault_with(recording.clone());
    let bytes = pattern(5000, 8);
    let id = fx.id_of(&bytes);

    recording
        .create_errors
        .lock()
        .unwrap()
        .push_back(io::Error::from(io::ErrorKind::StorageFull));
    assert_eq!(
        vault
            .store_bytes(&id, &bytes, Mode::Normal)
            .expect_err("建暂存文件时磁盘满"),
        VaultError::StorageFull
    );
    recording
        .sync_file_errors
        .lock()
        .unwrap()
        .push_back(io::Error::from(io::ErrorKind::StorageFull));
    assert_eq!(
        vault
            .store_bytes(&id, &bytes, Mode::Normal)
            .expect_err("同步时磁盘满"),
        VaultError::StorageFull
    );
    recording
        .sync_file_errors
        .lock()
        .unwrap()
        .push_back(io::Error::from(io::ErrorKind::QuotaExceeded));
    assert_eq!(
        vault
            .store_bytes(&id, &bytes, Mode::Normal)
            .expect_err("配额用尽"),
        VaultError::StorageFull
    );
    recording
        .sync_file_errors
        .lock()
        .unwrap()
        .push_back(io::Error::from(io::ErrorKind::PermissionDenied));
    assert_eq!(
        vault
            .store_bytes(&id, &bytes, Mode::Normal)
            .expect_err("别的错误"),
        VaultError::Io {
            kind: io::ErrorKind::PermissionDenied,
            os_code: None
        }
    );
    assert!(dir_is_empty(&fx.staging()), "每次失败都清理暂存文件");
    assert_eq!(vault.scan_ids().count(), 0);

    // 腾出空间后重试即成功
    let stored = vault.store_bytes(&id, &bytes, Mode::Normal).expect("重试");
    assert!(!stored.existed);
    assert_eq!(vault.verify(&id).expect("校验"), 5000);
}

#[test]
fn sec_004_a_vanished_project_is_reported_and_directories_are_never_recreated() {
    // (a) 打开之后 objects/ 被删：第一次写入就是 ProjectGone，不重建
    let fx = Fixture::new();
    let vault = fx.vault();
    fs::remove_dir_all(fx.objects()).expect("删 objects");
    let bytes = pattern(2000, 10);
    let id = fx.id_of(&bytes);
    assert_eq!(
        vault
            .store_bytes(&id, &bytes, Mode::Normal)
            .expect_err("objects 不见了"),
        VaultError::ProjectGone
    );
    assert!(!fx.objects().exists(), "不得重建 objects/");
    assert!(dir_is_empty(&fx.staging()), "暂存文件已清理");
    assert_eq!(
        vault.check_alive().expect_err("项目不完整"),
        VaultError::ProjectGone
    );

    // (b) 分片目录已缓存时 objects/ 才被删：链接时发现，同样不重建
    let fx = Fixture::new();
    let vault = fx.vault();
    let (id, _) = fx.put(&vault, &bytes);
    fs::remove_dir_all(fx.objects()).expect("删 objects");
    assert_eq!(
        vault
            .store_bytes(&id, &bytes, Mode::Normal)
            .expect_err("缓存命中后目录消失"),
        VaultError::ProjectGone
    );
    assert!(!fx.objects().exists(), "不得重建 objects/");
    // 另一个分片：创建一级目录时就是 NotFound
    let other = pattern(2001, 11);
    assert_eq!(
        vault
            .store_bytes(&fx.id_of(&other), &other, Mode::Normal)
            .expect_err("objects 不见了"),
        VaultError::ProjectGone
    );
    assert!(!fx.objects().exists());

    // (c) 整个项目目录被删：建暂存文件就失败，什么也不建
    let fx = Fixture::new();
    let vault = fx.vault();
    fs::remove_dir_all(&fx.project_dir).expect("删项目目录");
    assert_eq!(
        vault
            .store_bytes(&id, &bytes, Mode::Normal)
            .expect_err("项目目录不见了"),
        VaultError::ProjectGone
    );
    assert!(!fx.project_dir.exists(), "不得重建项目目录");

    // (d) 打开：项目目录或 project.key 缺失就是 ProjectGone，不创建 objects/ 与 staging/
    let missing = fx.project_dir.clone();
    assert_eq!(
        Vault::open(&missing, &fx.keys).expect_err("项目目录不存在"),
        VaultError::ProjectGone
    );
    assert!(!missing.exists());
    let fx = Fixture::new();
    fs::remove_file(fx.project_dir.join("project.key")).expect("删 project.key");
    assert_eq!(
        Vault::open(&fx.project_dir, &fx.keys).expect_err("没有 project.key"),
        VaultError::ProjectGone
    );
    assert!(
        !fx.objects().exists() && !fx.staging().exists(),
        "不得为没有密钥的项目建目录"
    );
}

/// 找两份内容，它们的对象 ID 在一级分片目录（第一个字节）相同、二级不同。
fn contents_sharing_a_first_level_shard(fx: &Fixture) -> [(Vec<u8>, ObjectId); 2] {
    let mut seen: std::collections::HashMap<u8, (Vec<u8>, ObjectId)> =
        std::collections::HashMap::new();
    for seed in 0..5000u64 {
        let bytes = pattern(64 + (seed % 7) as usize, seed + 1000);
        let id = fx.id_of(&bytes);
        if let Some((other_bytes, other_id)) = seen.get(&id.0[0])
            && other_id.0[1] != id.0[1]
        {
            return [(other_bytes.clone(), *other_id), (bytes, id)];
        }
        seen.insert(id.0[0], (bytes, id));
    }
    panic!("5000 份内容里应当能找到同一个一级分片目录下的两个二级目录");
}

// REQ: SEC-004
#[test]
fn sec_004_a_cached_first_level_directory_deleted_externally_is_rebuilt_but_never_objects() {
    // 缓存里有一级目录 `ab`（和 `ab/01`），`ab` 被外部删除，再写 `ab/02` 下的对象：清缓存、从 `ab` 起重建一次，成功；
    // 而不是把 `create_dir(ab/02)` 的 NotFound 当成“项目被删”（致命）
    let fx = Fixture::new();
    let recording = RecordingFs::new(&fx.project_dir);
    let vault = fx.vault_with(recording.clone());
    let [(first_bytes, first_id), (second_bytes, second_id)] =
        contents_sharing_a_first_level_shard(&fx);
    let (a, b1, b2) = (
        hex_encode(&first_id.0[0..1]),
        hex_encode(&first_id.0[1..2]),
        hex_encode(&second_id.0[1..2]),
    );
    assert_eq!(first_id.0[0], second_id.0[0]);
    vault
        .store_bytes(&first_id, &first_bytes, Mode::Normal)
        .expect("写入第一个对象，缓存一级与二级目录");
    fs::remove_dir_all(fx.objects().join(&a)).expect("外部删除一级分片目录");
    recording.take_events();

    let stored = vault
        .store_bytes(&second_id, &second_bytes, Mode::Normal)
        .expect("缓存的一级目录被删后应自愈，而不是 ProjectGone");
    assert!(!stored.existed);
    assert_eq!(
        vault.verify(&second_id).expect("校验"),
        second_bytes.len() as u64
    );
    assert!(dir_is_empty(&fx.staging()), "暂存文件已清理");
    assert_eq!(
        recording.take_events(),
        [
            "create_staging".to_string(),
            "sync_file".to_string(),
            // 缓存里有 `ab`：直接建 `ab/02`，得到 NotFound
            format!("create_dir objects/{a}/{b2}"),
            // 清缓存，从一级目录起重建一次；全程没有碰 `objects/` 本身
            format!("create_dir objects/{a}"),
            format!("create_dir objects/{a}/{b2}"),
            format!("sync_dir objects/{a}"),
            "sync_dir objects".to_string(),
            "hard_link".to_string(),
            "remove_file staging/<tmp>".to_string(),
            format!("sync_dir objects/{a}/{b2}"),
        ]
    );
    // 之后再写回第一个对象（它的目录随一级目录一起没了）也正常
    let again = vault
        .store_bytes(&first_id, &first_bytes, Mode::Normal)
        .expect("重建后的写入");
    assert!(!again.existed);
    assert!(
        fx.objects().join(&a).join(&b1).is_dir(),
        "二级目录 {b1} 已按需建出"
    );

    // 另一种情形：缓存里有一级目录，`objects/` 整个被删——仍是 ProjectGone，不重建 `objects/`
    let fx = Fixture::new();
    let vault = fx.vault();
    let [(first_bytes, first_id), (second_bytes, second_id)] =
        contents_sharing_a_first_level_shard(&fx);
    vault
        .store_bytes(&first_id, &first_bytes, Mode::Normal)
        .expect("写入第一个对象");
    fs::remove_dir_all(fx.objects()).expect("外部删除 objects");
    assert_eq!(
        vault
            .store_bytes(&second_id, &second_bytes, Mode::Normal)
            .expect_err("objects 不见了"),
        VaultError::ProjectGone
    );
    assert!(!fx.objects().exists(), "不得重建 objects/");
    assert!(dir_is_empty(&fx.staging()), "暂存文件已清理");
    // 缓存已作废：之后同样是 ProjectGone，而不是旧缓存造成的别的错误
    assert_eq!(
        vault
            .store_bytes(&first_id, &first_bytes, Mode::Normal)
            .expect_err("objects 仍不见"),
        VaultError::ProjectGone
    );
    assert!(!fx.objects().exists());
}

#[test]
fn sec_004_open_creates_only_the_two_missing_directories_without_recursion() {
    let fx = Fixture::new();
    let recording = RecordingFs::new(&fx.project_dir);
    let vault = fx.vault_with(recording.clone());
    assert_eq!(
        recording.take_events(),
        ["create_dir objects", "create_dir staging", "sync_dir "]
    );
    drop(vault);
    // 再次打开：目录已存在，不再建、不再同步
    let again = fx.vault_with(recording.clone());
    assert_eq!(
        recording.take_events(),
        ["create_dir objects", "create_dir staging"]
    );
    assert!(again.check_alive().is_ok());
}

// ---------------------------------------------------------------------------------------------
// 顺序、降级与重试（注入点）
// ---------------------------------------------------------------------------------------------

#[test]
fn sec_004_fsync_order_is_file_then_new_directories_bottom_up_then_publish_then_final_parent() {
    let fx = Fixture::new();
    let recording = RecordingFs::new(&fx.project_dir);
    let vault = fx.vault_with(recording.clone());
    recording.take_events(); // 丢掉打开时的事件
    let bytes = pattern(4000, 12);
    let id = fx.id_of(&bytes);
    let (a, b) = (hex_encode(&id.0[0..1]), hex_encode(&id.0[1..2]));

    vault.store_bytes(&id, &bytes, Mode::Normal).expect("写入");
    assert_eq!(
        recording.take_events(),
        [
            "create_staging".to_string(),
            "sync_file".to_string(),
            format!("create_dir objects/{a}"),
            format!("create_dir objects/{a}/{b}"),
            // 自下而上：先同步新建的 cd 的父目录 ab，再同步新建的 ab 的父目录 objects
            format!("sync_dir objects/{a}"),
            "sync_dir objects".to_string(),
            "hard_link".to_string(),
            "remove_file staging/<tmp>".to_string(),
            format!("sync_dir objects/{a}/{b}"),
        ]
    );

    // 同一分片再写：目录已缓存，不再建、不再同步它们；目标已存在时没有新增目录项，也不同步最终父目录
    let again = vault
        .store_bytes(&id, &bytes, Mode::Normal)
        .expect("再次写入");
    assert!(again.existed);
    assert_eq!(
        recording.take_events(),
        [
            "create_staging".to_string(),
            "sync_file".to_string(),
            "hard_link".to_string(),
            "remove_file staging/<tmp>".to_string(),
        ]
    );
}

#[test]
fn sec_004_replace_removes_the_bad_object_before_linking() {
    let fx = Fixture::new();
    let recording = RecordingFs::new(&fx.project_dir);
    let vault = fx.vault_with(recording.clone());
    let bytes = pattern(4000, 13);
    let (id, _) = fx.put(&vault, &bytes);
    recording.take_events();
    let hex = hex_encode(&id.0);
    let (a, b) = (&hex[0..2], &hex[2..4]);

    vault
        .store_bytes(&id, &bytes, Mode::Replace)
        .expect("Replace");
    assert_eq!(
        recording.take_events(),
        [
            "create_staging".to_string(),
            "sync_file".to_string(),
            format!("remove_file objects/{a}/{b}/{hex}"),
            "hard_link".to_string(),
            "remove_file staging/<tmp>".to_string(),
            format!("sync_dir objects/{a}/{b}"),
        ]
    );
}

#[test]
fn sec_004_hard_link_failures_fall_back_to_rename_only_when_hard_links_are_unsupported() {
    // 判定函数：与 keystore/files.rs 共用同一份（infra::fsutil）
    for kind in [io::ErrorKind::Unsupported, io::ErrorKind::CrossesDevices] {
        assert!(hard_link_unsupported(&io::Error::from(kind)), "{kind:?}");
    }
    for kind in [
        io::ErrorKind::PermissionDenied,
        io::ErrorKind::NotFound,
        io::ErrorKind::StorageFull,
        io::ErrorKind::AlreadyExists,
        io::ErrorKind::Other,
    ] {
        assert!(!hard_link_unsupported(&io::Error::from(kind)), "{kind:?}");
    }
    #[cfg(windows)]
    for (code, unsupported) in [(1, true), (50, true), (5, false), (32, false), (112, false)] {
        assert_eq!(
            hard_link_unsupported(&io::Error::from_raw_os_error(code)),
            unsupported,
            "{code}"
        );
    }
    #[cfg(unix)]
    for (code, unsupported) in [(1, true), (13, false), (2, false), (28, false)] {
        assert_eq!(
            hard_link_unsupported(&io::Error::from_raw_os_error(code)),
            unsupported,
            "{code}"
        );
    }

    let fx = Fixture::new();
    let recording = RecordingFs::new(&fx.project_dir);
    let vault = fx.vault_with(recording.clone());
    let bytes = pattern(6000, 14);
    let id = fx.id_of(&bytes);

    // 不支持硬链接：降级为检查后改名，对象完整、暂存干净
    recording.push_link_error(io::Error::from(io::ErrorKind::Unsupported));
    let stored = vault
        .store_bytes(&id, &bytes, Mode::Normal)
        .expect("降级写入");
    assert!(!stored.existed);
    assert!(recording.take_events().contains(&"rename".to_string()));
    assert_eq!(vault.verify(&id).expect("校验"), 6000);
    assert!(dir_is_empty(&fx.staging()));

    // 降级时目标已存在：Normal 同样不覆盖
    let before = fs::read(vault.object_path_for_tests(&id)).expect("读对象");
    recording.push_link_error(io::Error::from(io::ErrorKind::Unsupported));
    let again = vault
        .store_bytes(&id, &bytes, Mode::Normal)
        .expect("降级写入");
    assert!(again.existed);
    assert_eq!(
        fs::read(vault.object_path_for_tests(&id)).expect("读对象"),
        before
    );
    assert!(dir_is_empty(&fx.staging()));

    // 其他错误（权限等）原样返回，不悄悄降级成非原子的发布
    let other = pattern(6001, 15);
    let other_id = fx.id_of(&other);
    recording.take_events();
    recording.push_link_error(io::Error::from(io::ErrorKind::PermissionDenied));
    assert_eq!(
        vault
            .store_bytes(&other_id, &other, Mode::Normal)
            .expect_err("权限错误"),
        VaultError::Io {
            kind: io::ErrorKind::PermissionDenied,
            os_code: None
        }
    );
    assert!(!recording.take_events().contains(&"rename".to_string()));
    assert_eq!(vault.check_cheap(&other_id, 6001), Health::Missing);
    assert!(dir_is_empty(&fx.staging()));
}

#[cfg(windows)]
#[test]
fn sec_004_windows_sharing_conflicts_are_retried_with_the_documented_delays() {
    let fx = Fixture::new();
    let recording = RecordingFs::new(&fx.project_dir);
    let vault = fx.vault_with(recording.clone());
    let bytes = pattern(3000, 16);
    let id = fx.id_of(&bytes);
    let expected: Vec<Duration> = [20u64, 50, 100, 250, 500]
        .into_iter()
        .map(Duration::from_millis)
        .collect();

    // 共享冲突（32）、锁冲突（33）、拒绝访问（5）连续五次后成功
    for code in [32, 33, 5, 32, 32] {
        recording.push_link_error(io::Error::from_raw_os_error(code));
    }
    let stored = vault
        .store_bytes(&id, &bytes, Mode::Normal)
        .expect("重试后成功");
    assert!(!stored.existed);
    assert_eq!(*recording.sleeps.lock().unwrap(), expected);
    assert_eq!(vault.verify(&id).expect("校验"), 3000);

    // 第六次仍冲突：放弃，错误里带系统错误码，暂存文件清理干净
    recording.sleeps.lock().unwrap().clear();
    let other = pattern(3001, 17);
    let other_id = fx.id_of(&other);
    for _ in 0..6 {
        recording.push_link_error(io::Error::from_raw_os_error(32));
    }
    assert_eq!(
        vault
            .store_bytes(&other_id, &other, Mode::Normal)
            .expect_err("重试用尽"),
        VaultError::Locked
    );
    assert_eq!(*recording.sleeps.lock().unwrap(), expected);
    assert!(dir_is_empty(&fx.staging()));
    assert_eq!(vault.check_cheap(&other_id, 3001), Health::Missing);
}

#[test]
fn sec_004_only_windows_sharing_errors_are_retried() {
    assert_eq!(
        is_sharing_conflict(&io::Error::from_raw_os_error(32)),
        cfg!(windows)
    );
    assert_eq!(
        is_sharing_conflict(&io::Error::from_raw_os_error(33)),
        cfg!(windows)
    );
    assert!(!is_sharing_conflict(&io::Error::from(
        io::ErrorKind::PermissionDenied
    )));
    assert!(!is_sharing_conflict(&io::Error::from(
        io::ErrorKind::NotFound
    )));
    assert!(!is_sharing_conflict(&io::Error::from(
        io::ErrorKind::StorageFull
    )));

    #[cfg(not(windows))]
    {
        // 其他平台不重试：一次失败就返回，也不等待
        let fx = Fixture::new();
        let recording = RecordingFs::new(&fx.project_dir);
        let vault = fx.vault_with(recording.clone());
        let bytes = pattern(100, 18);
        recording.push_link_error(io::Error::from_raw_os_error(32));
        assert!(
            vault
                .store_bytes(&fx.id_of(&bytes), &bytes, Mode::Normal)
                .is_err()
        );
        assert!(recording.sleeps.lock().unwrap().is_empty());
    }
}

// ---------------------------------------------------------------------------------------------
// 暂存清扫
// ---------------------------------------------------------------------------------------------

fn backdate(path: &Path, age: Duration) {
    let file = fs::OpenOptions::new()
        .write(true)
        .open(path)
        .expect("打开以改修改时间");
    file.set_modified(SystemTime::now() - age)
        .expect("改修改时间");
}

#[test]
fn sec_004_sweep_removes_only_old_unlocked_uuid_temp_files() {
    let fx = Fixture::new();
    let vault = fx.vault();
    let staging = fx.staging();
    let two_hours = Duration::from_secs(2 * 3600);
    let temp = |id: &str| staging.join(format!("{id}.tmp"));

    let old = temp(&uuid_v7().expect("ID"));
    let locked = temp(&uuid_v7().expect("ID"));
    let fresh = temp(&uuid_v7().expect("ID"));
    for path in [&old, &locked, &fresh] {
        fs::write(path, b"ciphertext").expect("写暂存文件");
    }
    backdate(&old, two_hours);
    backdate(&locked, two_hours);
    // 不合规的条目：名称不是 UUID.tmp、扩展名不对、目录、子目录里的 UUID.tmp
    let notes = staging.join("notes.tmp");
    let wrong_suffix = staging.join(format!("{}.dat", uuid_v7().expect("ID")));
    let upper = staging.join(format!("{}.tmp", uuid_v7().expect("ID").to_uppercase()));
    let dir = temp(&uuid_v7().expect("ID"));
    let nested = dir.join(format!("{}.tmp", uuid_v7().expect("ID")));
    fs::write(&notes, b"x").expect("写");
    fs::write(&wrong_suffix, b"x").expect("写");
    fs::write(&upper, b"x").expect("写");
    fs::create_dir(&dir).expect("建目录");
    fs::write(&nested, b"x").expect("写");
    for path in [&notes, &wrong_suffix, &upper, &nested] {
        backdate(path, two_hours);
    }

    // 另一个“进程”正在写 locked：持有它的独占锁
    let holder = fs::OpenOptions::new()
        .write(true)
        .open(&locked)
        .expect("打开");
    holder.try_lock().expect("取锁");

    let one_hour = Duration::from_secs(3600);
    assert_eq!(
        vault.sweep_staging(one_hour).expect("清扫"),
        1,
        "只有过期且没人持有的 old"
    );
    assert!(!old.exists());
    assert!(locked.exists(), "被锁住的暂存文件不删");
    assert!(fresh.exists(), "新近的暂存文件不删");
    for path in [&notes, &wrong_suffix, &upper, &nested, &dir] {
        assert!(path.exists(), "{path:?} 不符合命名规则，不碰");
    }

    // 锁释放后（写入它的进程结束了）才会被清掉
    drop(holder);
    assert_eq!(vault.sweep_staging(one_hour).expect("清扫"), 1);
    assert!(!locked.exists());
    assert!(fresh.exists());
    assert_eq!(
        vault.sweep_staging(one_hour).expect("清扫"),
        0,
        "再扫没有可删的"
    );

    // 阈值为零：新近的也删（用于测试与强制清理）
    assert_eq!(vault.sweep_staging(Duration::ZERO).expect("清扫"), 1);
    assert!(!fresh.exists());
}

/// 在第一次被读取时通知测试、随后阻塞到测试放行的输入流：用来在写入进行到一半时清扫。
struct GatedReader {
    data: Cursor<Vec<u8>>,
    reached: Option<mpsc::Sender<()>>,
    gate: mpsc::Receiver<()>,
}

impl Read for GatedReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if let Some(reached) = self.reached.take() {
            reached.send(()).expect("通知");
            self.gate.recv().expect("等放行");
        }
        self.data.read(buf)
    }
}

#[test]
fn sec_004_sweep_never_deletes_the_staging_file_of_a_store_in_flight() {
    let fx = Fixture::new();
    let vault = fx.vault();
    let bytes = pattern(300_000, 19);
    let expect = Expect {
        sha256: sha256(&bytes),
        len: bytes.len() as u64,
    };
    let id = fx.ids.object_id(&expect.sha256);
    let (reached_tx, reached_rx) = mpsc::channel();
    let (gate_tx, gate_rx) = mpsc::channel();
    let reader = GatedReader {
        data: Cursor::new(bytes.clone()),
        reached: Some(reached_tx),
        gate: gate_rx,
    };

    std::thread::scope(|scope| {
        let writer = scope.spawn(|| vault.store_stream(&id, reader, expect, Mode::Normal));
        reached_rx.recv().expect("写入线程已建好暂存文件并开始读取");
        let staged: Vec<_> = all_files(&fx.staging());
        assert_eq!(staged.len(), 1, "写入进行中：{staged:?}");
        // 阈值为零：只要没有锁保护就会被删；正在写入的暂存文件持有独占锁，必须幸存
        assert_eq!(vault.sweep_staging(Duration::ZERO).expect("清扫"), 0);
        assert!(staged[0].exists());
        gate_tx.send(()).expect("放行");
        let stored = writer.join().expect("线程").expect("写入应当成功");
        assert!(!stored.existed);
    });
    assert_eq!(vault.verify(&id).expect("校验"), bytes.len() as u64);
    assert!(dir_is_empty(&fx.staging()));
}

// ---------------------------------------------------------------------------------------------
// 哈希读取器与错误文字
// ---------------------------------------------------------------------------------------------

#[test]
fn sec_004_hash_stream_matches_sha256_and_never_reads_more_than_the_limit_plus_one() {
    let bytes = pattern(700_000, 20);
    let outcome = hash_stream(Cursor::new(bytes.clone()), bytes.len() as u64).expect("哈希");
    assert_eq!(outcome.sha256, sha256(&bytes));
    assert_eq!(outcome.len, bytes.len() as u64);
    // 空输入
    let empty = hash_stream(io::empty(), 0).expect("空输入");
    assert_eq!((empty.sha256, empty.len), (sha256(b""), 0));
    // 比预期长：多读到一个字节就停，len = limit + 1
    let taken = Arc::new(Mutex::new(0u64));
    let endless = Counting {
        inner: io::repeat(1),
        taken: Arc::clone(&taken),
    };
    let grown = hash_stream(endless, 1000).expect("哈希");
    assert_eq!(grown.len, 1001);
    assert!(*taken.lock().unwrap() <= 1001);
    // 读失败是 SourceRead
    struct Broken;
    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::from(io::ErrorKind::TimedOut))
        }
    }
    assert_eq!(
        hash_stream(Broken, 10).expect_err("读失败"),
        VaultError::SourceRead {
            kind: io::ErrorKind::TimedOut,
            os_code: None
        }
    );
    // 调试输出不含哈希
    let shown = format!(
        "{outcome:?}{:?}",
        Expect {
            sha256: outcome.sha256,
            len: 1
        }
    );
    assert!(!shown.contains(&hex_encode(&outcome.sha256)));
}

#[test]
fn log_004_vault_errors_hold_no_paths_and_print_no_paths_or_keys() {
    // 类型层面：VaultError 的定义里没有路径类型
    // 源码的换行符在 Windows 工作树里可能是 CRLF：先统一成 LF。
    let source = include_str!("mod.rs").replace("\r\n", "\n");
    let start = source
        .find("pub(crate) enum VaultError {")
        .expect("找到 VaultError 的定义");
    let body = &source[start
        ..source[start..]
            .find("\n}\n")
            .map(|end| start + end)
            .expect("定义结束")];
    for forbidden in ["PathBuf", "OsString", "Path ", "String", "&str"] {
        assert!(!body.contains(forbidden), "VaultError 不得含 {forbidden}");
    }

    // 运行时：真实失败的错误文字里没有项目目录、对象名与密钥标识
    let fx = Fixture::new();
    let vault = fx.vault();
    let bytes = pattern(500, 21);
    let (id, _) = fx.put(&vault, &bytes);
    fs::write(vault.object_path_for_tests(&id), b"junk").expect("损坏");
    let mut errors = vec![
        vault.verify(&id).expect_err("损坏"),
        vault.verify(&fx.id_of(b"missing")).expect_err("缺失"),
        VaultError::from_io(&io::Error::from_raw_os_error(112)),
        VaultError::source_read(&io::Error::from_raw_os_error(32)),
    ];
    fs::remove_dir_all(fx.objects()).expect("删 objects");
    errors.push(
        vault
            .store_bytes(&id, &bytes, Mode::Normal)
            .expect_err("项目消失"),
    );
    errors.push(VaultError::SourceChanged);
    errors.push(VaultError::TooLarge);
    let dir_text = fx.project_dir.to_string_lossy().into_owned();
    let id_hex = hex_encode(&id.0);
    for error in errors {
        let text = format!("{error} | {error:?}");
        assert!(
            !text.contains(&dir_text) && !text.contains("projects"),
            "{text}"
        );
        assert!(!text.contains(&id_hex), "{text}");
        assert!(!text.contains('\\') && !text.contains('/'), "{text}");
    }
    // Vault 与 Expect 的调试输出不含路径与哈希
    assert_eq!(format!("{vault:?}"), "Vault { .. }");
    let expect = Expect {
        sha256: [0xAB; 32],
        len: 3,
    };
    assert!(!format!("{expect:?}").to_lowercase().contains("ab"));
}

#[test]
fn sec_004_storage_full_kinds_map_to_the_storage_full_class() {
    for kind in [io::ErrorKind::StorageFull, io::ErrorKind::QuotaExceeded] {
        assert_eq!(
            VaultError::from_io(&io::Error::from(kind)),
            VaultError::StorageFull
        );
    }
    // Windows 的 ERROR_DISK_FULL（112）、ERROR_HANDLE_DISK_FULL（39）；Unix 的 ENOSPC（28）
    #[cfg(windows)]
    for code in [112, 39] {
        assert_eq!(
            VaultError::from_io(&io::Error::from_raw_os_error(code)),
            VaultError::StorageFull,
            "{code}"
        );
    }
    #[cfg(unix)]
    assert_eq!(
        VaultError::from_io(&io::Error::from_raw_os_error(28)),
        VaultError::StorageFull
    );
    assert_eq!(
        VaultError::from_io(&io::Error::from(io::ErrorKind::PermissionDenied)),
        VaultError::Io {
            kind: io::ErrorKind::PermissionDenied,
            os_code: None
        }
    );
}

// ---------------------------------------------------------------------------------------------
// 被别的程序占用（K6）：不是损坏，也不是缺失
// ---------------------------------------------------------------------------------------------

// REQ: SEC-004
#[test]
fn sec_004_a_locked_object_is_not_a_damaged_one() {
    // 只有 Windows 的共享冲突（32）与锁冲突（33）是“占用”；拒绝访问（5）可能是真正的权限问题，仍是普通的 I/O 错误
    let classify = |code| VaultError::from_io(&io::Error::from_raw_os_error(code));
    for code in [32, 33] {
        if cfg!(windows) {
            assert_eq!(classify(code), VaultError::Locked, "{code}");
            assert!(is_lock_conflict(&io::Error::from_raw_os_error(code)));
        } else {
            assert!(matches!(classify(code), VaultError::Io { .. }), "{code}");
            assert!(!is_lock_conflict(&io::Error::from_raw_os_error(code)));
        }
    }
    assert!(matches!(classify(5), VaultError::Io { .. }));
    for kind in [
        io::ErrorKind::PermissionDenied,
        io::ErrorKind::NotFound,
        io::ErrorKind::Other,
    ] {
        assert!(!is_lock_conflict(&io::Error::from(kind)), "{kind:?}");
    }
    // 磁盘满仍是 StorageFull，不被占用的判定抢走
    assert_eq!(
        VaultError::from_io(&io::Error::from(io::ErrorKind::StorageFull)),
        VaultError::StorageFull
    );
    // 错误信息不含路径
    assert!(!VaultError::Locked.to_string().contains(['/', '\\']));
}

// REQ: SEC-004
#[cfg(windows)]
#[test]
fn sec_004_an_object_held_open_by_another_program_is_locked_and_never_rewritten() {
    use std::os::windows::fs::OpenOptionsExt;
    let fx = Fixture::new();
    let recording = RecordingFs::new(&fx.project_dir); // 退避只记录间隔，不真的睡
    let vault = fx.vault_with(recording.clone());
    let bytes = pattern(5000, 30);
    let (id, _) = fx.put(&vault, &bytes);
    let path = vault.object_path_for_tests(&id);
    let before = fs::read(&path).expect("读对象");
    let key_id = KeyId(fx.keys.dek_id_bytes());
    let expected: Vec<Duration> = [20u64, 50, 100, 250, 500]
        .into_iter()
        .map(Duration::from_millis)
        .collect();

    {
        // 独占打开（不共享读写、删除）：杀毒软件、搜索索引、备份程序扫描文件时的样子
        let _held = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .expect("独占打开");

        recording.sleeps.lock().unwrap().clear();
        assert_eq!(vault.check_cheap(&id, 5000), Health::Locked);
        assert_eq!(
            *recording.sleeps.lock().unwrap(),
            expected,
            "先按文档约定的间隔退避重试"
        );
        assert_eq!(vault.verify(&id).expect_err("占用"), VaultError::Locked);
        assert_eq!(
            vault.verify_digest(&id).expect_err("占用"),
            VaultError::Locked
        );
        assert_eq!(
            vault.read_to_vec(&id, 1 << 20).expect_err("占用"),
            VaultError::Locked
        );

        // Replace 要先删对象：删不掉，同样是 Locked；暂存文件清理干净，对象原封不动
        assert_eq!(
            vault
                .store_bytes(&id, &bytes, Mode::Replace)
                .expect_err("占用"),
            VaultError::Locked
        );
        assert!(dir_is_empty(&fx.staging()));
        // Normal 不需要打开目标：对象已存在，原样不动
        let again = vault
            .store_bytes(&id, &bytes, Mode::Normal)
            .expect("Normal 不碰已有对象");
        assert!(again.existed);
    }

    // 松开之后一切如常，内容一个字节没变
    assert_eq!(vault.check_cheap(&id, 5000), Health::Ok(key_id));
    assert_eq!(vault.verify(&id).expect("校验"), 5000);
    assert_eq!(fs::read(&path).expect("读对象"), before);

    // 损坏的对象仍是 Damaged（占用的判定没有吞掉真正的损坏）
    fs::write(&path, vec![0x41u8; 200]).expect("写垃圾");
    assert_eq!(vault.check_cheap(&id, 5000), Health::Damaged);
}

// ---------------------------------------------------------------------------------------------
// 按范围读取与子文件暂存（切片 3，docs/specs/sandbox.md 第 9、10 节）
// ---------------------------------------------------------------------------------------------

const K64: usize = 64 * 1024;

fn expect_of(bytes: &[u8]) -> Expect {
    Expect {
        sha256: sha256(bytes),
        len: bytes.len() as u64,
    }
}

/// 按范围读 `[offset, offset + len)`，断言与原文相同，返回计费。
fn ranged_read(
    ranged: &mut RangedObject<'_>,
    plain: &[u8],
    offset: usize,
    len: usize,
) -> ReadCharge {
    let mut out = vec![0xEEu8; len];
    let charge = ranged
        .read_at(offset as u64, &mut out)
        .unwrap_or_else(|e| panic!("读取 {offset}+{len}：{e}"));
    assert!(
        out == plain[offset..offset + len],
        "读取 {offset}+{len} 与原文不一致"
    );
    assert_eq!(charge.bytes, len as u64);
    assert_eq!(charge.charged, u64::from(charge.blocks) * K64 as u64);
    charge
}

#[test]
fn sbx_006_open_ranged_reads_back_stored_objects_at_any_offset() {
    let fx = Fixture::new();
    let vault = fx.vault();
    for (n, size) in [0, 1, K64 - 1, K64, K64 + 1, 2 * K64, 2 * K64 + 17, 200_000]
        .into_iter()
        .enumerate()
    {
        let bytes = pattern(size, 50 + n as u64);
        let (id, _) = fx.put(&vault, &bytes);
        let mut ranged = vault.open_ranged(&id, size as u64).expect("打开");
        assert_eq!(ranged.block_size(), K64 as u32, "块大小取自头部");
        assert_eq!(ranged.plain_len(), size as u64);
        ranged_read(&mut ranged, &bytes, 0, size);
        for edge in (0..=size).step_by(K64) {
            let from = edge.saturating_sub(3);
            let to = (edge + 3).min(size);
            ranged_read(&mut ranged, &bytes, from, to - from);
        }
        let mut state = 0x0005_DEEC_E66D ^ size as u64;
        for _ in 0..32 {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            let offset = (state >> 33) as usize % (size + 1);
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            let len = (state >> 33) as usize % (size - offset + 1).min(1 << 20);
            ranged_read(&mut ranged, &bytes, offset, len);
        }
    }
}

#[test]
fn sbx_006_read_charge_is_per_decrypted_block_and_requests_are_bounds_checked() {
    let fx = Fixture::new();
    let vault = fx.vault();
    let bytes = pattern(3 * K64 + 10, 60);
    let (id, _) = fx.put(&vault, &bytes);
    let mut ranged = vault.open_ranged(&id, bytes.len() as u64).expect("打开");
    let block = K64 as u64;

    // 1 字节也按整块计；同一块紧接着再读不计
    let first = ranged_read(&mut ranged, &bytes, 5, 1);
    assert_eq!((first.blocks, first.charged), (1, block));
    assert_eq!(ranged_read(&mut ranged, &bytes, 100, 1000).blocks, 0);
    // 跨两块：块 0 命中，块 1 新解密
    let across = ranged_read(&mut ranged, &bytes, K64 - 2, 4);
    assert_eq!((across.bytes, across.blocks, across.charged), (4, 1, block));
    // 1 MiB 以内的大读取：块 2、3 新解密
    let tail = ranged_read(&mut ranged, &bytes, 2 * K64, K64 + 10);
    assert_eq!((tail.blocks, tail.charged), (2, 2 * block));
    // 长度 0：不读、不计费
    assert_eq!(
        ranged.read_at(0, &mut []).expect("长度 0"),
        ReadCharge::default()
    );

    // 越界与溢出：调用方的错误（InvalidInput），不计费、不作废
    let invalid = VaultError::Io {
        kind: io::ErrorKind::InvalidInput,
        os_code: None,
    };
    let len = bytes.len() as u64;
    let mut one = [0u8; 1];
    assert_eq!(ranged.read_at(len, &mut one), Err(invalid));
    assert_eq!(ranged.read_at(u64::MAX, &mut one), Err(invalid));
    assert_eq!(ranged.read_at(len - 1, &mut [0u8; 2]), Err(invalid));
    assert_eq!(ranged.read_at(len + 1, &mut []), Err(invalid));
    ranged_read(&mut ranged, &bytes, bytes.len() - 1, 1);
}

#[test]
fn sbx_006_open_ranged_rejects_missing_truncated_resized_and_tampered_objects() {
    let fx = Fixture::new();
    let vault = fx.vault();
    let bytes = pattern(2 * K64 + 100, 70);
    let (id, _) = fx.put(&vault, &bytes);
    let len = bytes.len() as u64;
    let path = vault.object_path_for_tests(&id);
    let original = fs::read(&path).expect("读对象");

    // 不存在
    let absent = fx.id_of(b"absent");
    assert_eq!(
        vault.open_ranged(&absent, 6).err(),
        Some(VaultError::Missing)
    );
    // 库里的长度不对
    for wrong in [0, len - 1, len + 1, u64::MAX] {
        assert_eq!(
            vault.open_ranged(&id, wrong).err(),
            Some(VaultError::Integrity),
            "长度 {wrong}"
        );
    }
    // 截断到若干长度（块边界两侧、只剩头部、空文件）、追加
    let block = K64 + TAG_LEN;
    for cut in [
        0,
        10,
        HEADER_LEN,
        HEADER_LEN + 1,
        HEADER_LEN + block - 1,
        HEADER_LEN + block,
        HEADER_LEN + 2 * block,
        original.len() - 1,
    ] {
        fs::write(&path, &original[..cut]).expect("截断");
        assert_eq!(
            vault.open_ranged(&id, len).err(),
            Some(VaultError::Integrity),
            "截断到 {cut}"
        );
    }
    let mut longer = original.clone();
    longer.push(0);
    fs::write(&path, &longer).expect("追加");
    assert_eq!(
        vault.open_ranged(&id, len).err(),
        Some(VaultError::Integrity)
    );
    // 改到别的对象名下（对象 ID 是关联数据）
    fs::write(&path, &original).expect("恢复");
    let other_bytes = pattern(bytes.len(), 71);
    let other_id = fx.id_of(&other_bytes);
    let other_path = vault.object_path_for_tests(&other_id);
    fs::create_dir_all(other_path.parent().expect("父目录")).expect("建目录");
    fs::copy(&path, &other_path).expect("复制");
    assert_eq!(
        vault.open_ranged(&other_id, len).err(),
        Some(VaultError::Integrity)
    );

    // 改动中间块的一个字节：打开成功（末块完好），读到被改的块时失败，输出清零；之后一律失败
    let mut tampered = original.clone();
    tampered[HEADER_LEN + block + 7] ^= 0x40;
    fs::write(&path, &tampered).expect("篡改");
    let mut ranged = vault.open_ranged(&id, len).expect("末块完好");
    ranged_read(&mut ranged, &bytes, 0, K64);
    let mut out = vec![0xEEu8; 2 * K64];
    assert_eq!(ranged.read_at(0, &mut out), Err(VaultError::Integrity));
    assert!(out.iter().all(|&b| b == 0), "失败后输出清零");
    assert_eq!(ranged.read_at(0, &mut [0u8; 1]), Err(VaultError::Integrity));
    // 改动头部或末块：打开就失败
    for pos in [12, 25, original.len() - 1, original.len() - TAG_LEN - 1] {
        let mut bad = original.clone();
        bad[pos] ^= 0x01;
        fs::write(&path, &bad).expect("篡改");
        assert_eq!(
            vault.open_ranged(&id, len).err(),
            Some(VaultError::Integrity),
            "偏移 {pos}"
        );
    }
    // 错误信息不含路径
    let text = format!("{} {:?}", VaultError::Integrity, VaultError::Integrity);
    assert!(!text.contains('/') && !text.contains('\\'));
}

#[test]
fn sbx_006_staged_child_publishes_and_reads_back() {
    let fx = Fixture::new();
    let recording = RecordingFs::new(&fx.project_dir);
    let vault = fx.vault_with(recording.clone());
    let bytes = pattern(2 * K64 + 33, 80);
    let id = fx.id_of(&bytes);
    recording.take_events(); // 打开对象存储时的建目录

    let staged = vault
        .stage_stream(&id, Cursor::new(&bytes), expect_of(&bytes))
        .expect("暂存");
    // 暂存不发布：对象不在，暂存区有一个文件
    assert_eq!(vault.check_cheap(&id, bytes.len() as u64), Health::Missing);
    assert_eq!(all_files(&fx.staging()).len(), 1);
    let events = recording.take_events();
    assert_eq!(
        events,
        ["create_staging", "sync_file"],
        "暂存只写文件并同步，不建目录、不链接"
    );

    let stored = staged.publish(Mode::Normal).expect("发布");
    assert!(!stored.existed);
    assert_eq!(stored.key_id, KeyId(fx.keys.dek_id_bytes()));
    assert_eq!(
        stored.stored_len,
        fs::metadata(vault.object_path_for_tests(&id))
            .expect("对象")
            .len()
    );
    assert!(dir_is_empty(&fx.staging()), "发布后暂存名已删");
    assert_eq!(vault.verify(&id).expect("校验"), bytes.len() as u64);
    let mut ranged = vault.open_ranged(&id, bytes.len() as u64).expect("打开");
    ranged_read(&mut ranged, &bytes, 0, bytes.len());
    ranged_read(&mut ranged, &bytes, K64 - 1, 2);
}

#[test]
fn sbx_006_staged_child_dropped_without_publishing_leaves_nothing() {
    let fx = Fixture::new();
    let vault = fx.vault();
    let bytes = pattern(K64 + 1, 81);
    let id = fx.id_of(&bytes);
    let staged = vault
        .stage_stream(&id, Cursor::new(&bytes), expect_of(&bytes))
        .expect("暂存");
    assert_eq!(all_files(&fx.staging()).len(), 1);
    drop(staged);
    assert!(dir_is_empty(&fx.staging()), "丢弃即删除暂存");
    assert_eq!(vault.scan_ids().count(), 0, "没有发布任何对象");
    assert!(all_files(&fx.objects()).is_empty());

    // panic 展开时同样删除（broker 线程 panic）
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _staged = vault
            .stage_stream(&id, Cursor::new(&bytes), expect_of(&bytes))
            .expect("暂存");
        panic!("模拟 broker 线程 panic");
    }));
    assert!(result.is_err());
    assert!(dir_is_empty(&fx.staging()), "panic 展开也删除暂存");
}

#[test]
fn sbx_006_publishing_duplicate_content_is_deduplicated() {
    let fx = Fixture::new();
    let vault = fx.vault();
    let bytes = pattern(5000, 82);
    let id = fx.id_of(&bytes);
    // 同一内容暂存两份（两个任务、或同一任务两个相同的子文件）
    let first = vault
        .stage_stream(&id, Cursor::new(&bytes), expect_of(&bytes))
        .expect("暂存 1");
    let second = vault
        .stage_stream(&id, Cursor::new(&bytes), expect_of(&bytes))
        .expect("暂存 2");
    assert_eq!(all_files(&fx.staging()).len(), 2);
    assert!(!first.publish(Mode::Normal).expect("发布 1").existed);
    let path = vault.object_path_for_tests(&id);
    let published = fs::read(&path).expect("读对象");
    assert!(
        second.publish(Mode::Normal).expect("发布 2").existed,
        "判重"
    );
    assert_eq!(
        fs::read(&path).expect("读对象"),
        published,
        "已有对象不被覆盖"
    );
    assert!(dir_is_empty(&fx.staging()));
    // 导入已经存过同一内容：子文件的发布同样沿用
    let note = pattern(777, 83);
    let (note_id, _) = fx.put(&vault, &note);
    let staged = vault
        .stage_stream(&note_id, Cursor::new(&note), expect_of(&note))
        .expect("暂存");
    assert!(staged.publish(Mode::Normal).expect("发布").existed);
    assert!(dir_is_empty(&fx.staging()));
    assert_eq!(vault.scan_ids().count(), 2);
}

#[test]
fn sbx_006_staging_rejects_content_that_does_not_match_the_declaration() {
    let fx = Fixture::new();
    let vault = fx.vault();
    let bytes = pattern(K64 + 500, 84);
    let id = fx.id_of(&bytes);
    let declared = expect_of(&bytes);
    let mut altered = bytes.clone();
    altered[K64 + 3] ^= 1;
    let cases: [(&str, Vec<u8>); 4] = [
        ("内容不同", altered),
        ("少一个字节", bytes[..bytes.len() - 1].to_vec()),
        ("多一个字节", [&bytes[..], &[0u8]].concat()),
        (
            "多很多字节",
            [&bytes[..], &pattern(3 * K64, 85)[..]].concat(),
        ),
    ];
    for (what, input) in cases {
        let mut counted = Counting {
            inner: Cursor::new(input),
            taken: Arc::new(Mutex::new(0)),
        };
        let count = counted.taken.clone();
        assert_eq!(
            vault.stage_stream(&id, &mut counted, declared).err(),
            Some(VaultError::SourceChanged),
            "{what}"
        );
        assert!(
            *count.lock().unwrap() <= declared.len + 1,
            "{what}：最多读声明长度加 1"
        );
        assert!(dir_is_empty(&fx.staging()), "{what}：删除暂存");
    }
    // 读 worker 的数据失败：SourceRead，同样不留暂存
    struct Broken;
    impl Read for Broken {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            Err(io::Error::from(io::ErrorKind::BrokenPipe))
        }
    }
    assert_eq!(
        vault.stage_stream(&id, Broken, declared).err(),
        Some(VaultError::SourceRead {
            kind: io::ErrorKind::BrokenPipe,
            os_code: None
        })
    );
    assert!(dir_is_empty(&fx.staging()));
    assert_eq!(vault.scan_ids().count(), 0);
}

#[test]
fn sbx_006_failures_while_staging_or_publishing_leave_no_partial_object() {
    let fx = Fixture::new();
    let recording = RecordingFs::new(&fx.project_dir);
    let vault = fx.vault_with(recording.clone());
    let bytes = pattern(3000, 86);
    let id = fx.id_of(&bytes);

    // 暂存时磁盘满
    recording
        .sync_file_errors
        .lock()
        .unwrap()
        .push_back(io::Error::from(io::ErrorKind::StorageFull));
    assert_eq!(
        vault
            .stage_stream(&id, Cursor::new(&bytes), expect_of(&bytes))
            .err(),
        Some(VaultError::StorageFull)
    );
    assert!(dir_is_empty(&fx.staging()));

    // 发布时链接失败（不是“不支持硬链接”）：错误原样返回，暂存删除，没有对象
    let staged = vault
        .stage_stream(&id, Cursor::new(&bytes), expect_of(&bytes))
        .expect("暂存");
    recording.push_link_error(io::Error::from(io::ErrorKind::StorageFull));
    assert_eq!(
        staged.publish(Mode::Normal).err(),
        Some(VaultError::StorageFull)
    );
    assert!(dir_is_empty(&fx.staging()), "发布失败也删除暂存");
    assert_eq!(vault.check_cheap(&id, 3000), Health::Missing);

    // 暂存文件在发布前被外部删掉（例如被并发的清扫删除）：发布失败，不产生对象
    let staged = vault
        .stage_stream(&id, Cursor::new(&bytes), expect_of(&bytes))
        .expect("暂存");
    for file in all_files(&fx.staging()) {
        fs::remove_file(file).expect("删暂存");
    }
    assert!(matches!(
        staged.publish(Mode::Normal),
        Err(VaultError::Io {
            kind: io::ErrorKind::NotFound,
            ..
        })
    ));
    assert_eq!(vault.check_cheap(&id, 3000), Health::Missing);

    // 之后重来即成功
    let staged = vault
        .stage_stream(&id, Cursor::new(&bytes), expect_of(&bytes))
        .expect("暂存");
    assert!(!staged.publish(Mode::Normal).expect("发布").existed);
    assert_eq!(vault.verify(&id).expect("校验"), 3000);
}

#[test]
fn sec_006_staged_children_hold_only_ciphertext() {
    let fx = Fixture::new();
    let vault = fx.vault();
    let canary = b"CANARY-STAGED-CHILD-PLAINTEXT-7F3A";
    let bytes = canary.repeat(5000);
    let id = fx.id_of(&bytes);
    let staged = vault
        .stage_stream(&id, Cursor::new(&bytes), expect_of(&bytes))
        .expect("暂存");
    let files = all_files(&fx.staging());
    assert_eq!(files.len(), 1);
    let content = fs::read(&files[0]).expect("读暂存");
    assert!(!contains(&content, canary), "暂存文件里没有明文");
    assert!(!contains(&content, &sha256(&bytes)), "也没有明文哈希");
    let name = files[0]
        .file_name()
        .expect("名")
        .to_string_lossy()
        .into_owned();
    assert!(!name.contains(&hex_encode(&id.0)), "暂存名不含对象 ID");
    let text = format!("{staged:?}");
    assert!(
        !text.contains(&hex_encode(&id.0)) && !text.contains(['/', '\\']),
        "{text}"
    );
    staged.publish(Mode::Normal).expect("发布");
    let mut ranged = vault.open_ranged(&id, bytes.len() as u64).expect("打开");
    let text = format!("{ranged:?}");
    assert!(
        !text.contains("CANARY") && !text.contains(['/', '\\']),
        "{text}"
    );
    ranged_read(&mut ranged, &bytes, 0, bytes.len());
}

// REQ: SBX-006
#[cfg(windows)]
#[test]
fn sbx_006_open_ranged_on_an_object_held_by_another_program_is_locked() {
    use std::os::windows::fs::OpenOptionsExt;
    let fx = Fixture::new();
    let recording = RecordingFs::new(&fx.project_dir); // 退避只记录间隔，不真的睡
    let vault = fx.vault_with(recording);
    let bytes = pattern(5000, 87);
    let (id, _) = fx.put(&vault, &bytes);
    let path = vault.object_path_for_tests(&id);
    {
        let _held = fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&path)
            .expect("独占打开");
        assert_eq!(vault.open_ranged(&id, 5000).err(), Some(VaultError::Locked));
    }
    let mut ranged = vault.open_ranged(&id, 5000).expect("松开后可读");
    ranged_read(&mut ranged, &bytes, 0, 5000);
}

/// 暂存区里的子文件暂存（`child-<UUIDv7>.tmp`）。
fn child_staging_files(fx: &Fixture) -> Vec<PathBuf> {
    all_files(&fx.staging())
        .into_iter()
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(CHILD_STAGING_PREFIX))
        })
        .collect()
}

#[test]
fn sbx_006_import_sweep_never_touches_child_staging_however_old() {
    let fx = Fixture::new();
    let vault = fx.vault();
    let bytes = pattern(K64 + 9, 90);
    let id = fx.id_of(&bytes);
    let staged = vault
        .stage_stream(&id, Cursor::new(&bytes), expect_of(&bytes))
        .expect("暂存");
    let children = child_staging_files(&fx);
    assert_eq!(children.len(), 1, "子文件暂存带固定前缀");
    let name = children[0]
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let uuid = name
        .strip_prefix(CHILD_STAGING_PREFIX)
        .and_then(|rest| rest.strip_suffix(STAGING_SUFFIX))
        .expect("child-<UUID>.tmp");
    assert!(crate::infra::ids::is_uuid_v7(uuid), "{name}");
    // 等待提交已超过 60 秒（推到两小时前），旁边还有一个导入崩溃遗留的旧暂存
    backdate(&children[0], Duration::from_secs(2 * 3600));
    let import_leftover = fx.staging().join(format!("{}.tmp", uuid_v7().expect("ID")));
    fs::write(&import_leftover, b"ciphertext").expect("写");
    backdate(&import_leftover, Duration::from_secs(2 * 3600));

    // 并发的导入开始时清扫（另一个线程），阈值 60 秒与 0 都不碰子文件暂存
    std::thread::scope(|scope| {
        let swept = scope
            .spawn(|| vault.sweep_staging(Duration::from_secs(60)).expect("清扫"))
            .join()
            .expect("线程");
        assert_eq!(swept, 1, "只删导入的遗留");
    });
    assert_eq!(vault.sweep_staging(Duration::ZERO).expect("清扫"), 0);
    assert!(!import_leftover.exists());
    assert!(children[0].exists(), "子文件暂存不论多旧都不碰");

    // 照常发布、读回
    assert!(!staged.publish(Mode::Normal).expect("发布").existed);
    let mut ranged = vault.open_ranged(&id, bytes.len() as u64).expect("打开");
    ranged_read(&mut ranged, &bytes, 0, bytes.len());
    assert!(dir_is_empty(&fx.staging()));
}

#[test]
fn sbx_006_sweep_child_staging_clears_leftovers_and_leaves_import_staging() {
    let fx = Fixture::new();
    let vault = fx.vault();
    // 上次运行中断留下的子文件暂存：一个是真正写过的（模拟崩溃：不走 Drop），一个是刚写的
    let bytes = pattern(3000, 91);
    let id = fx.id_of(&bytes);
    let leaked = vault
        .stage_stream(&id, Cursor::new(&bytes), expect_of(&bytes))
        .expect("暂存");
    std::mem::forget(leaked);
    let fresh_child = fx.staging().join(format!(
        "{CHILD_STAGING_PREFIX}{}{STAGING_SUFFIX}",
        uuid_v7().expect("ID")
    ));
    fs::write(&fresh_child, b"ciphertext").expect("写");
    // 不碰的：导入的暂存（新近与过期）、名称不合规的、目录
    let import_fresh = fx.staging().join(format!("{}.tmp", uuid_v7().expect("ID")));
    let import_old = fx.staging().join(format!("{}.tmp", uuid_v7().expect("ID")));
    let odd = fx
        .staging()
        .join(format!("{CHILD_STAGING_PREFIX}notes.tmp"));
    let dir = fx.staging().join(format!(
        "{CHILD_STAGING_PREFIX}{}{STAGING_SUFFIX}",
        uuid_v7().expect("ID")
    ));
    for path in [&import_fresh, &import_old, &odd] {
        fs::write(path, b"x").expect("写");
    }
    backdate(&import_old, Duration::from_secs(2 * 3600));
    fs::create_dir(&dir).expect("建目录");

    assert_eq!(vault.sweep_child_staging().expect("清扫"), 2);
    assert_eq!(child_staging_files(&fx), std::slice::from_ref(&odd));
    assert!(!fresh_child.exists());
    for path in [&import_fresh, &import_old, &odd, &dir] {
        assert!(path.exists(), "{path:?} 不碰");
    }
    assert_eq!(vault.sweep_child_staging().expect("再扫"), 0);
    assert_eq!(vault.scan_ids().count(), 0, "清扫不发布任何对象");
    // 导入的清扫照旧只管导入的暂存
    assert_eq!(
        vault.sweep_staging(Duration::from_secs(60)).expect("清扫"),
        1
    );
    assert!(!import_old.exists() && import_fresh.exists());
}

#[test]
fn sbx_006_publishing_a_swept_child_staging_fails_without_a_partial_object() {
    let fx = Fixture::new();
    let vault = fx.vault();
    let bytes = pattern(2 * K64, 92);
    let id = fx.id_of(&bytes);
    let staged = vault
        .stage_stream(&id, Cursor::new(&bytes), expect_of(&bytes))
        .expect("暂存");
    // 违反前提（等待提交时被清扫）：发布失败，不产生对象
    assert_eq!(vault.sweep_child_staging().expect("清扫"), 1);
    assert!(matches!(
        staged.publish(Mode::Normal),
        Err(VaultError::Io {
            kind: io::ErrorKind::NotFound,
            ..
        })
    ));
    assert_eq!(vault.check_cheap(&id, bytes.len() as u64), Health::Missing);
    assert_eq!(
        vault.open_ranged(&id, bytes.len() as u64).err(),
        Some(VaultError::Missing)
    );
    assert_eq!(vault.scan_ids().count(), 0);
    assert!(dir_is_empty(&fx.staging()));
}

// REQ: ING-009（不带哈希的子文件（流式解出的大成员）：匿名暂存后按重算的哈希转存，各大小都读回原文；
//       规范 sandbox.md 第 8.7 节、ADR-0036 D61 第 1 点）
#[test]
fn ing_009_anonymous_staging_restores_children_of_every_size() {
    let fx = Fixture::new();
    let vault = fx.vault();
    for size in [
        200_usize,
        K64 + 1,
        2 * K64 + 3,
        4 * K64,
        5 * K64 + 1,
        1024 * 1024 + 7,
        3 * 1024 * 1024 + 17,
    ] {
        let bytes = pattern(size, 80);
        let staged = vault
            .stage_anonymous(Cursor::new(&bytes), size as u64)
            .unwrap_or_else(|error| panic!("匿名暂存 {size} 字节：{error:?}"));
        let sha256 = staged.digest();
        let restored = staged
            .restore(&fx.ids)
            .unwrap_or_else(|error| panic!("转存 {size} 字节：{error:?}"));
        let id = fx.id_of(&bytes);
        let stored = restored.publish(Mode::Normal).expect("发布");
        assert!(!stored.existed, "{size}");
        assert_eq!(vault.verify(&id).expect("校验"), size as u64);
        let mut ranged = vault.open_ranged(&id, size as u64).expect("打开");
        ranged_read(&mut ranged, &bytes, 0, size);
        let _ = sha256;
        assert!(dir_is_empty(&fx.staging()), "匿名暂存与转存都不留文件");
    }
}
