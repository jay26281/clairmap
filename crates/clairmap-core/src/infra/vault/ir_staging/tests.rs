//! IR 加密暂存的测试（SBX-006、SEC-004、SEC-006；ADR-0035 D54 第 3 点）。
//!
//! 用真实文件系统：写入、封存、读回，篡改 / 截断 / 重排的检测，丢弃与清扫，暂存文件只有密文、与对象文件同一构造。
//! 落库接口（`validate::StagingIrSink`）的溢出路径也在这里测：把内存阈值调小，后端用真的 [`IrStaging`]。

use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use clairmap_contracts::common::Span;
use clairmap_contracts::ir::{BlockKind, Locator, ParserInfo, TextEncoding, TextOrigin};
use clairmap_contracts::worker::{DoneStats, Reason};
use tempfile::TempDir;

use super::super::CHILD_STAGING_PREFIX;
use super::*;
use crate::infra::crypto::keystore::{ProjectKeys, create_master_key, create_project_keys};
use crate::infra::crypto::object::ObjectKey;
use crate::infra::ids::is_uuid_v7;
use crate::infra::sandbox::StagedBlocks;
use crate::infra::sandbox::validate::{
    AcceptedBlock, AcceptedHead, IrSink, StagingIrSink, block_id, locator_jcs,
};

// ---------------------------------------------------------------------------------------------
// 夹具
// ---------------------------------------------------------------------------------------------

/// 一个临时的项目：主密钥、`project.key` 与项目目录（与 `vault::tests` 的夹具相同，这里是本模块私有的）。
struct Fixture {
    _root: TempDir,
    project_dir: PathBuf,
    keys: ProjectKeys,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("临时目录");
        let master = create_master_key(&root.path().join("keys")).expect("主密钥");
        let project_dir = root.path().join("data").join("projects").join("p1");
        let project_id = uuid_v7().expect("项目 ID");
        let keys = create_project_keys(&master, &project_dir, &project_id).expect("项目密钥");
        Self {
            _root: root,
            project_dir,
            keys,
        }
    }

    fn vault(&self) -> Vault {
        Vault::open(&self.project_dir, &self.keys).expect("打开对象存储")
    }

    fn staging(&self) -> PathBuf {
        self.project_dir.join(super::super::STAGING_DIR)
    }
}

/// `staging/` 里名称以 `ir-` 开头的条目。
fn ir_staging_entries(fx: &Fixture) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(fx.staging()) else {
        return out;
    };
    for entry in entries {
        let entry = entry.expect("目录项");
        if entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with(IR_STAGING_PREFIX))
        {
            out.push(entry.path());
        }
    }
    out
}

fn read_all(reader: &mut dyn IrSpillReader) -> Result<Vec<Vec<u8>>, VaultError> {
    let mut lines = Vec::new();
    while let Some(line) = reader.next_line()? {
        lines.push(line);
    }
    Ok(lines)
}

/// 确定的伪随机字节（xorshift），不压缩。
fn pseudo_random(len: usize, seed: u64) -> Vec<u8> {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut out = Vec::with_capacity(len);
    for _ in 0..len {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        out.push(b'a' + ((state >> 32) % 26) as u8);
    }
    out
}

/// 一行（以 `\n` 结尾）：`<序号>:<伪随机内容>\n`，长度恰为 `len`（至少 4）。
fn line(index: usize, len: usize) -> Vec<u8> {
    let mut out = format!("{index}:").into_bytes();
    let body = len.saturating_sub(out.len() + 1);
    out.extend(pseudo_random(body, index as u64 + 7));
    out.push(b'\n');
    out
}

/// 各种长度的行集合：短的、恰好一批、一批多一字节、一批少一字节、跨多批的、含多字节字符的（字符跨块边界）。
fn sample_lines() -> Vec<Vec<u8>> {
    let mut lines = Vec::new();
    for index in 0..300 {
        lines.push(line(index, 10 + index % 97));
    }
    lines.push(line(300, BATCH_BYTES));
    lines.push(line(301, BATCH_BYTES + 1));
    lines.push(line(302, BATCH_BYTES - 1));
    lines.push(line(303, 3 * BATCH_BYTES + 17));
    // 多字节字符：两行各约 100 KiB（字符会落在块边界上），内容相同（检验相同明文在不同序号下密文不同）
    let chinese = "口令：Admin@123，连接串 sql://db.example/生产库；".repeat(2000);
    for _ in 0..2 {
        let mut split = chinese.as_bytes()[..100_003].to_vec();
        split.push(b'\n');
        lines.push(split);
    }
    lines
}

/// 读端交出的行：不含结尾的换行符。
fn stripped(lines: &[Vec<u8>]) -> Vec<Vec<u8>> {
    lines
        .iter()
        .map(|line| line[..line.len() - 1].to_vec())
        .collect()
}

fn total_bytes(lines: &[Vec<u8>]) -> usize {
    lines.iter().map(Vec::len).sum()
}

/// 把一个暂存文件从头读出全部行（`seal` 之后）。
fn read_back(staging: &mut IrStaging<'_>) -> Vec<Vec<u8>> {
    let mut reader = staging.open().expect("打开读端");
    read_all(reader.as_mut()).expect("读回")
}

/// 泄漏一个 `IrStaging`（不走 Drop，模拟进程被杀后留下的文件）。
fn leak(staging: IrStaging<'_>) {
    std::mem::forget(staging);
}

fn backdate(path: &Path, age: Duration) {
    let modified = SystemTime::now() - age;
    fs::File::options()
        .write(true)
        .open(path)
        .expect("打开")
        .set_times(fs::FileTimes::new().set_modified(modified))
        .expect("改时间");
}

fn hex_lower(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() || needle.len() > haystack.len() {
        return false;
    }
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

fn none_of(haystack: &[u8], secrets: &[&[u8]]) -> bool {
    secrets.iter().all(|secret| !contains(haystack, secret))
}

// ---------------------------------------------------------------------------------------------
// 写入、封存、读回
// ---------------------------------------------------------------------------------------------

/// 逐行写入（含恰好一批、跨块边界、多字节字符跨块边界的行），封存后按原顺序读回；丢弃即删除文件。
#[test]
fn sbx_006_ir_staging_round_trips_lines_in_order() {
    let fx = Fixture::new();
    let vault = fx.vault();
    let lines = sample_lines();
    let mut staging = vault.open_ir_staging().expect("新建暂存");
    let files = ir_staging_entries(&fx);
    assert_eq!(files.len(), 1);
    let name = files[0]
        .file_name()
        .and_then(|name| name.to_str())
        .expect("名称")
        .to_string();
    let uuid = name
        .strip_prefix(IR_STAGING_PREFIX)
        .and_then(|rest| rest.strip_suffix(super::super::STAGING_SUFFIX))
        .expect("ir-<UUIDv7>.tmp");
    assert!(is_uuid_v7(uuid), "{name}");
    for line in &lines {
        staging.append(line).expect("追加");
    }
    // 索引：除最后一个批次外，每批明文至少一批大小；全部批次加未封的明文等于全部行
    let objects = &staging.inner.objects;
    assert!(objects.len() >= 4, "多个批次：{}", objects.len());
    for (_, plain) in &objects[..objects.len() - 1] {
        assert!(*plain as usize >= BATCH_BYTES);
    }
    for (stored, plain) in objects {
        assert!(*stored > *plain, "密文比明文多出头部与标签");
    }
    assert_eq!(
        objects
            .iter()
            .map(|(_, plain)| *plain as usize)
            .sum::<usize>()
            + staging.inner.pending.len(),
        total_bytes(&lines)
    );

    staging.seal().expect("封存");
    assert!(staging.inner.file.is_none(), "封存后关闭写端");
    assert!(
        staging.inner.pending.is_empty(),
        "封存时把不足一批的明文也封进去"
    );
    assert_eq!(ir_staging_entries(&fx).len(), 1, "封存不删文件");
    assert_eq!(read_back(&mut staging), stripped(&lines));
    // 可以重复打开
    assert_eq!(read_back(&mut staging).len(), lines.len());
    drop(staging);
    assert!(ir_staging_entries(&fx).is_empty(), "丢弃即删除");
}

/// 没有 `seal` 不能读；`seal` 之后不能再追加，再 `seal` 是空操作；空文件与没有换行符结尾的行也读得回。
#[test]
fn sbx_006_ir_staging_refuses_append_after_seal_and_open_before_seal() {
    let fx = Fixture::new();
    let vault = fx.vault();
    let mut staging = vault.open_ir_staging().expect("新建暂存");
    assert_eq!(staging.open().err(), Some(VaultError::Integrity));
    staging.append(b"first\n").expect("追加");
    staging.seal().expect("封存");
    assert_eq!(staging.append(b"late\n").err(), Some(VaultError::Integrity));
    staging.seal().expect("重复封存是空操作");
    assert_eq!(read_back(&mut staging), vec![b"first".to_vec()]);
    // 空文件：一个批次也没有，读回为空
    let mut empty = vault.open_ir_staging().expect("新建暂存");
    empty.seal().expect("封存");
    assert!(empty.inner.objects.is_empty());
    assert!(read_back(&mut empty).is_empty());
    // 最后一个批次只有一行的一半：行结尾没有换行符时读到文件尾也交出来
    let mut partial = vault.open_ir_staging().expect("新建暂存");
    partial.append(b"a\nb").expect("追加");
    partial.seal().expect("封存");
    assert_eq!(read_back(&mut partial), vec![b"a".to_vec(), b"b".to_vec()]);
    drop((staging, empty, partial));
    assert!(ir_staging_entries(&fx).is_empty());
}

/// 暂存文件里只有密文：明文标记、密钥、对象 ID 基值的字节都不出现，文件名与 `Debug` 输出也不含它们；
/// 写入中途（未封存）已落盘的部分同样只有密文（对象头部带着密钥 ID，是对象格式的公开标识，这里是随机值）。
#[test]
fn sec_006_ir_staging_files_hold_only_ciphertext() {
    let fx = Fixture::new();
    let vault = fx.vault();
    let canary: &[u8] = "CANARY-IR-STAGING-明文口令-Abc123-7F3A".as_bytes();
    let mut staging = vault.open_ir_staging().expect("新建暂存");
    let mut line = Vec::new();
    while line.len() < 4096 {
        line.extend_from_slice(canary);
    }
    line.push(b'\n');
    for _ in 0..80 {
        staging.append(&line).expect("追加");
    }
    let path = staging.inner.path.clone();
    let key: [u8; 32] = *staging.inner.key;
    let base_id = staging.inner.base_id;
    // 对象头部按格式带着密钥 ID（公开标识，crypto.md 第 3.1 节）：这里是随机值，与任何真实密钥无关，不在检查之列
    let secrets = [canary, key.as_slice(), base_id.0.as_slice()];
    // 写入中途：已经攒出了几个批次，落盘的只有密文。
    // Windows 上写入方持着独占的区间锁，别的句柄读不到（错误 33），这一步只在其余平台做；封存后的检查各平台都做
    if !cfg!(windows) {
        let on_disk = fs::read(&path).expect("读暂存");
        assert!(on_disk.len() > 3 * BATCH_BYTES, "已有密文落盘");
        assert!(none_of(&on_disk, &secrets), "落盘字节里不含明文或密钥");
    }
    staging.seal().expect("封存");
    let on_disk = fs::read(&path).expect("读暂存");
    assert!(on_disk.len() > 3 * BATCH_BYTES);
    assert!(none_of(&on_disk, &secrets), "落盘字节里不含明文或密钥");
    // 文件名与 Debug 输出
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    let key_hex = hex_lower(&staging.inner.key[..]);
    let id_hex = hex_lower(&staging.inner.base_id.0);
    assert!(
        !name.contains(&key_hex[..16]) && !name.contains(&id_hex[..16]),
        "{name}"
    );
    assert_eq!(format!("{staging:?}"), "IrStaging(<redacted>)");
    // 读回的仍是明文（没写坏）
    let back = read_back(&mut staging);
    assert_eq!(back.len(), 80);
    assert!(back.iter().all(|read| read == &line[..line.len() - 1]));
    drop(staging);
    assert!(ir_staging_entries(&fx).is_empty());
}

/// 暂存文件是一串完整的对象文件：每个批次都能用对象存储自己的解密器（`crypto::object::decrypt_stream`）按同一把密钥、
/// 同一个密钥 ID 与“基值 ‖ 序号”的对象 ID 单独解开，明文就是那些行，密文长度与明文长度符合对象的格式提示；
/// 序号不对（重排）解不开；项目密钥也解不开（它不是任何对象的密钥）。
#[test]
fn sec_004_ir_staging_is_a_chain_of_standard_objects() {
    let fx = Fixture::new();
    let vault = fx.vault();
    let lines = sample_lines();
    let mut staging = vault.open_ir_staging().expect("新建暂存");
    for line in &lines {
        staging.append(line).expect("追加");
    }
    staging.seal().expect("封存");
    let objects = staging.inner.objects.clone();
    let key: [u8; 32] = *staging.inner.key;
    let key_id = staging.inner.key_id;
    let base_id = staging.inner.base_id;
    let mut plaintext = Vec::new();
    for line in &lines {
        plaintext.extend_from_slice(line);
    }

    let mut file = fs::File::open(&staging.inner.path).expect("打开暂存");
    let mut offset = 0u64;
    let mut cursor = 0usize;
    for (index, (stored, plain)) in objects.iter().enumerate() {
        file.seek(SeekFrom::Start(offset)).expect("定位");
        assert_eq!(
            object::plaintext_len_hint(*stored, object::CHUNK_LOG2_V1),
            Some(*plain),
            "密文长度与明文长度符合对象格式"
        );
        let mut out = Vec::new();
        object::decrypt_stream(
            (&mut file).take(*stored),
            &mut out,
            |header: &object::Header| {
                (header.key_id() == key_id).then_some(ObjectKey::from_bytes(key))
            },
            &batch_object_id(&base_id, index),
        )
        .expect("按对象格式解开");
        assert_eq!(out.len() as u64, *plain);
        assert_eq!(&out[..], &plaintext[cursor..cursor + *plain as usize]);
        cursor += *plain as usize;
        offset += *stored;
    }
    assert_eq!(cursor, plaintext.len());
    assert_eq!(offset, fs::metadata(&staging.inner.path).unwrap().len());
    assert!(objects.len() >= 2);

    // 顺序绑定：用序号 1 的对象 ID 去解第 0 个对象 → 认证失败
    let (first_stored, _) = objects[0];
    file.seek(SeekFrom::Start(0)).expect("定位");
    let opened = object::decrypt_stream(
        (&mut file).take(first_stored),
        io::sink(),
        |header: &object::Header| (header.key_id() == key_id).then_some(ObjectKey::from_bytes(key)),
        &batch_object_id(&base_id, 1),
    );
    assert!(matches!(opened, Err(object::Error::Integrity)));
    // 项目的对象密钥不是这把密钥（密钥 ID 就对不上）
    file.seek(SeekFrom::Start(0)).expect("定位");
    let project_key = object_key_from(&fx.keys.object_key());
    let opened = object::decrypt_stream(
        (&mut file).take(first_stored),
        io::sink(),
        |_| Some(project_key),
        &batch_object_id(&base_id, 0),
    );
    assert!(matches!(opened, Err(object::Error::Integrity)));
    drop(staging);
    assert!(ir_staging_entries(&fx).is_empty());
}

/// 暂存文件被改动就读不回来，且不会交出任何一行：翻一个字节、截短、把前两个批次重排、换成别的运行的文件都是
/// `Integrity`；末尾多出来的字节不在索引里，不读（读回照常）。
#[test]
fn sbx_006_ir_staging_rejects_tampered_truncated_reordered_or_foreign_files() {
    let fx = Fixture::new();
    let vault = fx.vault();
    let lines = sample_lines();
    let mut staging = vault.open_ir_staging().expect("新建暂存");
    for line in &lines {
        staging.append(line).expect("追加");
    }
    staging.seal().expect("封存");
    let path = staging.inner.path.clone();
    let objects = staging.inner.objects.clone();
    let original = fs::read(&path).expect("读暂存");

    // 翻一个字节：第一个批次的明文（头部之后）
    let mut bytes = original.clone();
    bytes[object::HEADER_LEN + 5] ^= 0x01;
    fs::write(&path, &bytes).expect("写回");
    {
        let mut reader = staging.open().expect("打开");
        assert_eq!(reader.next_line(), Err(VaultError::Integrity));
    }

    // 截掉一个字节：最后一个批次读不全；前面的批次照常交出，到那里才失败
    fs::write(&path, &original).expect("还原");
    fs::File::options()
        .write(true)
        .open(&path)
        .expect("打开")
        .set_len(original.len() as u64 - 1)
        .expect("截短");
    {
        let mut reader = staging.open().expect("打开");
        let mut good = 0;
        loop {
            match reader.next_line() {
                Ok(Some(_)) => good += 1,
                Ok(None) => panic!("截短的文件被当成完整读完了"),
                Err(error) => {
                    assert_eq!(error, VaultError::Integrity);
                    break;
                }
            }
        }
        assert!(good < lines.len() && good >= lines.len() - 2, "{good}");
    }

    // 重排：前两个批次的密文互换（第 0 个位置上放的是序号 1 的对象）
    fs::write(&path, &original).expect("还原");
    let (first, second) = (objects[0].0 as usize, objects[1].0 as usize);
    let mut swapped = original[first..first + second].to_vec();
    swapped.extend_from_slice(&original[..first]);
    swapped.extend_from_slice(&original[first + second..]);
    assert_eq!(swapped.len(), original.len());
    fs::write(&path, &swapped).expect("写回");
    {
        let mut reader = staging.open().expect("打开");
        assert_eq!(reader.next_line(), Err(VaultError::Integrity));
    }

    // 末尾追加的字节不在索引里：不读，照常读回
    let mut bytes = original.clone();
    bytes.extend_from_slice(b"trailing garbage");
    fs::write(&path, &bytes).expect("写回");
    assert_eq!(read_back(&mut staging), stripped(&lines));

    // 别的运行的密钥与索引去读这个文件
    let mut other = vault.open_ir_staging().expect("新建暂存");
    other.append(b"other\n").expect("追加");
    other.seal().expect("封存");
    std::mem::swap(&mut other.inner.path, &mut staging.inner.path);
    assert_eq!(
        staging
            .open()
            .and_then(|mut reader| read_all(reader.as_mut())),
        Err(VaultError::Integrity)
    );
    drop((staging, other));
    assert!(ir_staging_entries(&fx).is_empty());
}

/// 暂存文件被删（例如违反前提被清扫）：读端报告缺失，调用方按 `integrity` 处理。
#[test]
fn sbx_006_a_swept_ir_staging_reads_back_as_missing() {
    let fx = Fixture::new();
    let vault = fx.vault();
    let mut staging = vault.open_ir_staging().expect("新建暂存");
    staging.append(b"a\n").expect("追加");
    staging.seal().expect("封存");
    assert_eq!(vault.sweep_ir_staging().expect("清扫"), 1);
    assert_eq!(staging.open().err(), Some(VaultError::Missing));
    drop(staging);
    assert!(ir_staging_entries(&fx).is_empty());
}

/// 丢弃即删除：未封存、已封存、panic 展开都一样；`mem::forget`（模拟进程被杀）才留下文件。
#[test]
fn sbx_006_dropping_ir_staging_removes_its_file() {
    let fx = Fixture::new();
    let vault = fx.vault();
    let fresh = vault.open_ir_staging().expect("新建暂存");
    drop(fresh);
    assert!(ir_staging_entries(&fx).is_empty(), "未封存也删除");

    let mut sealed = vault.open_ir_staging().expect("新建暂存");
    sealed.append(b"a\n").expect("追加");
    sealed.seal().expect("封存");
    drop(sealed);
    assert!(ir_staging_entries(&fx).is_empty(), "封存后丢弃同样删除");

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _staging = vault.open_ir_staging().expect("新建暂存");
        panic!("模拟会话线程 panic");
    }));
    assert!(result.is_err());
    assert!(ir_staging_entries(&fx).is_empty(), "panic 展开也删除");

    let mut leaked = vault.open_ir_staging().expect("新建暂存");
    leaked.append(b"a\n").expect("追加");
    leak(leaked);
    assert_eq!(
        ir_staging_entries(&fx).len(),
        1,
        "进程被杀：文件留下，等清扫"
    );
}

/// 崩溃遗留的 IR 暂存由 `sweep_ir_staging` 清掉：不看修改时间，只认 `ir-<UUIDv7>.tmp` 的普通文件；正在写入（持锁）的跳过，
/// 名称不合规的、目录、导入的暂存与子文件暂存都不碰；导入与子文件的清扫也不碰 `ir-` 文件。
#[test]
fn sbx_006_sweep_ir_staging_clears_crash_leftovers_only() {
    let fx = Fixture::new();
    let vault = fx.vault();
    // 上次运行崩溃留下的：一个已封存、一个只有密文没有索引的
    let mut leaked = vault.open_ir_staging().expect("新建暂存");
    leaked.append(b"a\n").expect("追加");
    leaked.seal().expect("封存");
    leak(leaked);
    let junk = fx.staging().join(format!(
        "{IR_STAGING_PREFIX}{}{}",
        uuid_v7().expect("ID"),
        super::super::STAGING_SUFFIX
    ));
    fs::write(&junk, b"ciphertext").expect("写");
    // 正在写入的（持锁）
    let mut live = vault.open_ir_staging().expect("新建暂存");
    live.append(b"c\n").expect("追加");
    // 不碰的：名称不合规的、目录、导入的暂存（新近与过期）、子文件暂存
    let odd = fx.staging().join("ir-notes.tmp");
    let dir = fx.staging().join(format!(
        "{IR_STAGING_PREFIX}{}{}",
        uuid_v7().expect("ID"),
        super::super::STAGING_SUFFIX
    ));
    let import_fresh = fx.staging().join(format!(
        "{}{}",
        uuid_v7().expect("ID"),
        super::super::STAGING_SUFFIX
    ));
    let import_old = fx.staging().join(format!(
        "{}{}",
        uuid_v7().expect("ID"),
        super::super::STAGING_SUFFIX
    ));
    let child = fx.staging().join(format!(
        "{CHILD_STAGING_PREFIX}{}{}",
        uuid_v7().expect("ID"),
        super::super::STAGING_SUFFIX
    ));
    for path in [&odd, &import_fresh, &import_old, &child] {
        fs::write(path, b"x").expect("写");
    }
    backdate(&import_old, Duration::from_secs(2 * 3600));
    fs::create_dir(&dir).expect("建目录");

    assert_eq!(vault.sweep_ir_staging().expect("清扫"), 2);
    assert_eq!(
        vault.sweep_ir_staging().expect("再扫"),
        0,
        "正在写的跳过，其余不碰"
    );
    for path in [&odd, &dir, &import_fresh, &import_old, &child] {
        assert!(path.exists(), "{path:?} 不碰");
    }
    // 正在写的照常封存、读回
    live.append(b"d\n").expect("追加");
    live.seal().expect("封存");
    assert_eq!(read_back(&mut live), vec![b"c".to_vec(), b"d".to_vec()]);
    drop(live);
    // 导入与子文件的清扫不碰 `ir-` 文件
    assert_eq!(
        vault.sweep_staging(Duration::from_secs(60)).expect("清扫"),
        1
    );
    assert!(!import_old.exists() && import_fresh.exists() && odd.exists());
    assert_eq!(vault.sweep_child_staging().expect("清扫"), 1);
    assert!(!child.exists() && odd.exists());
}

/// 项目目录的 `staging/` 不在了：`ProjectGone`，不重建目录。
#[test]
fn sbx_006_open_ir_staging_on_a_vanished_project_is_project_gone() {
    let fx = Fixture::new();
    let vault = fx.vault();
    fs::remove_dir(fx.staging()).expect("删目录");
    assert_eq!(vault.open_ir_staging().err(), Some(VaultError::ProjectGone));
    assert!(!fx.staging().exists(), "不重建目录");
    assert_eq!(ir_staging_entries(&fx).len(), 0);
    // 清扫读不了目录：报错（消费循环忽略它，不影响解析）
    assert!(vault.sweep_ir_staging().is_err());
}

// ---------------------------------------------------------------------------------------------
// 落库接口的溢出路径（validate::StagingIrSink，内存阈值调小，后端是真的 IrStaging）
// ---------------------------------------------------------------------------------------------

const SHA_HEX: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const PARSER_TAG: &str = "clairmap.text@1";

fn head() -> AcceptedHead {
    AcceptedHead {
        markdown_tables: None,
        sha256: SHA_HEX.into(),
        size: 1234,
        detected: "text".into(),
        declared_extension: Some("txt".into()),
        extension_mismatch: false,
        encoding: Some(TextEncoding::Utf8),
        parser: ParserInfo {
            id: "clairmap.text".into(),
            version: "1".into(),
        },
    }
}

fn block(index: u32, parent: Option<u32>, text: &str) -> AcceptedBlock {
    let locator = Locator {
        line_start: Some(index + 1),
        line_end: Some(index + 1),
        source_span: Some(Span {
            start: index * 40,
            end: index * 40 + 7,
        }),
        ..Locator::default()
    };
    let kind = match (index % 3, parent) {
        (_, Some(_)) => BlockKind::TableCell {
            row: 0,
            column: index,
            row_span: 1,
            col_span: 1,
        },
        (0, None) => BlockKind::Heading { level: 2 },
        (1, None) => BlockKind::KeyValue {
            key: format!("spring.datasource.password[{index}]"),
        },
        _ => BlockKind::Paragraph,
    };
    AcceptedBlock {
        index,
        id: block_id(SHA_HEX, PARSER_TAG, &locator_jcs(&locator), 0),
        parent,
        kind,
        text: text.into(),
        locator,
        hidden: None,
        origin: TextOrigin::Native,
        confidence: None,
    }
}

fn sample_blocks(count: u32) -> Vec<AcceptedBlock> {
    (0..count)
        .map(|index| {
            let parent = (index % 4 == 3).then(|| index - 1);
            block(
                index,
                parent,
                &format!(
                    "第 {index} 段：口令 Admin@{index}，连接串 jdbc:mysql://10.0.0.{index}/生产库；"
                ),
            )
        })
        .collect()
}

/// 后端工厂：用真的对象存储开 `IrStaging`（对象存储泄漏成 `'static`，与 broker 持有它一致）。
fn real_factory(
    vault: &'static Vault,
) -> Box<dyn FnMut() -> Result<Box<dyn IrSpillBackend + 'static>, VaultError> + Send> {
    Box::new(move || {
        vault
            .open_ir_staging()
            .map(|staging| Box::new(staging) as Box<dyn IrSpillBackend + 'static>)
    })
}

fn feed(sink: &mut StagingIrSink, blocks: &[AcceptedBlock]) {
    IrSink::head(sink, head()).expect("头部");
    for block in blocks {
        sink.block(block.clone()).expect("块");
    }
    sink.done_stats(&DoneStats {
        blocks: blocks.len() as u32,
        ..DoneStats::default()
    })
    .expect("统计");
    IrSink::finish(sink, &[clairmap_contracts::ir::QualityFlag::PartialFailure]).expect("结束");
}

/// 超过内存阈值就溢出到加密暂存文件：内存里不再留块，文件里只有密文；读回按到达顺序逐块解密，与写进去的块一致
/// （块 ID、父子关系、定位、中文文本）；读完丢弃即删除文件。
#[test]
fn sbx_006_staging_sink_spills_to_the_encrypted_file_and_reads_back_in_order() {
    let fx = Fixture::new();
    let vault: &'static Vault = Box::leak(Box::new(fx.vault()));
    let blocks = sample_blocks(500);
    let mut sink = StagingIrSink::new(1024, real_factory(vault));
    IrSink::head(&mut sink, head()).expect("头部");
    assert!(!sink.spilled(), "还没有块");
    for block in &blocks {
        sink.block(block.clone()).expect("块");
    }
    assert!(sink.spilled(), "超过阈值后溢出");
    assert_eq!(sink.block_count(), 500);
    sink.done_stats(&DoneStats {
        blocks: 500,
        ..DoneStats::default()
    })
    .expect("统计");
    IrSink::finish(
        &mut sink,
        &[clairmap_contracts::ir::QualityFlag::PartialFailure],
    )
    .expect("结束");
    let files = ir_staging_entries(&fx);
    assert_eq!(files.len(), 1);
    let on_disk = fs::read(&files[0]).expect("读暂存");
    assert!(
        none_of(
            &on_disk,
            &[
                b"Admin@".as_slice(),
                b"spring.datasource.password".as_slice(),
                "口令".as_bytes(),
                "生产库".as_bytes()
            ]
        ),
        "暂存文件里没有明文"
    );
    assert!(on_disk.len() > 2 * BATCH_BYTES, "确实写进了文件");

    let mut ir = sink.into_ir().expect("finish 过");
    assert!(matches!(ir.blocks, StagedBlocks::Spilled(_)));
    assert_eq!(ir.block_count(), 500);
    let back: Vec<AcceptedBlock> = ir
        .iter_blocks()
        .expect("打开读端")
        .collect::<Result<_, Reason>>()
        .expect("读回");
    assert_eq!(back.len(), blocks.len());
    for (read, written) in back.iter().zip(&blocks) {
        assert!(read == written, "第 {} 块读回不一致", written.index);
    }
    assert!(back[3].parent == Some(2) && back[3].id.len() == 36);
    assert!(back[1].text.contains("口令") && back[1].text.contains("生产库"));
    drop(ir);
    assert!(ir_staging_entries(&fx).is_empty(), "丢弃结果即删除暂存");
}

/// 不超过内存阈值的文档全部留在内存里（不开暂存文件）。
#[test]
fn sbx_006_staging_sink_keeps_small_documents_in_memory() {
    let fx = Fixture::new();
    let vault: &'static Vault = Box::leak(Box::new(fx.vault()));
    let blocks = sample_blocks(50);
    let mut sink = StagingIrSink::new(u64::MAX, real_factory(vault));
    feed(&mut sink, &blocks);
    assert!(!sink.spilled());
    assert!(ir_staging_entries(&fx).is_empty(), "没有开暂存文件");
    let mut ir = sink.into_ir().expect("finish 过");
    assert!(matches!(ir.blocks, StagedBlocks::Memory(_)));
    assert_eq!(ir.block_count(), 50);
    let back: Vec<AcceptedBlock> = ir
        .iter_blocks()
        .expect("迭代")
        .collect::<Result<_, Reason>>()
        .expect("读回");
    assert_eq!(back.len(), 50);
    for (read, written) in back.iter().zip(&blocks) {
        assert!(read == written);
    }
}

/// 开不了暂存文件（空间不足等）：会话以对应的原因失败，没有可落库的结果，内存里的块随之丢弃。
#[test]
fn sbx_006_staging_sink_fails_with_the_vaults_reason_when_it_cannot_spill() {
    let fx = Fixture::new();
    let blocks = sample_blocks(10);
    let mut sink = StagingIrSink::new(0, Box::new(|| Err(VaultError::StorageFull)));
    IrSink::head(&mut sink, head()).expect("头部");
    assert_eq!(
        sink.block(blocks[0].clone()),
        Err(Reason::InsufficientSpace)
    );
    assert!(!sink.spilled());
    assert_eq!(sink.block_count(), 0);
    assert!(sink.into_ir().is_none(), "没有可落库的结果");
    assert!(ir_staging_entries(&fx).is_empty());
}

/// 一行超过上限的暂存文件读不回来（`IrStagingReader` 按行的上限拒绝）。
#[test]
fn sbx_006_ir_staging_reader_rejects_overlong_lines() {
    let fx = Fixture::new();
    let vault = fx.vault();
    let mut staging = vault.open_ir_staging().expect("新建暂存");
    let mut long = vec![b'x'; IR_STAGING_LINE_MAX + 1];
    long.push(b'\n');
    staging.append(&long).expect("追加");
    staging.seal().expect("封存");
    let mut reader = staging.open().expect("打开");
    assert_eq!(reader.next_line(), Err(VaultError::Integrity));
    drop(reader);
    drop(staging);
    assert!(ir_staging_entries(&fx).is_empty());

    // 恰好到上限的行可以
    let mut staging = vault.open_ir_staging().expect("新建暂存");
    let mut exact = vec![b'y'; IR_STAGING_LINE_MAX];
    exact.push(b'\n');
    staging.append(&exact).expect("追加");
    staging.seal().expect("封存");
    assert_eq!(
        read_back(&mut staging),
        vec![exact[..exact.len() - 1].to_vec()]
    );
}
