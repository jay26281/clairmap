//! RAR 的样本测试。样本取自 libarchive 3.8.11 的测试目录（BSD 许可，`tests/data/rar/LIBARCHIVE-COPYING`），
//! 期望的成员名、长度与内容来自 libarchive 自己的测试源码与样本头部里的校验值（独立于 UnRAR 的第二个来源）。
//! 炸弹、超限、口令判定的各个分支用假的解压后端（[`Fake`]）在测试代码里生成，不把成品提交进仓库（ADR-0036 D69 第 1 点）。
//!
//! UnRAR 的文件层是进程全局的：同一时刻只能打开一个压缩包，[`super::shim`] 用进程级的锁把并行的测试排开。
//! 畸形样本逐个跑，万一解压器失控，带不垮测试程序，也挂不住：Linux 上在有内存与 CPU 上限的子进程里跑（`ulimit`）；
//! 其他平台没有 `ulimit`，在本进程的单独线程里跑、只有墙钟上限，超时就中止测试进程（[`run_bounded`]）。

use std::io::Read;
#[cfg(not(target_os = "linux"))]
use std::io::Write;
use std::path::PathBuf;
#[cfg(target_os = "linux")]
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use clairmap_contracts::ir::{BlockKind, ChildRelation, MemberEntry, NameEncoding, QualityFlag};
use clairmap_contracts::worker::{DoneStatus, Task, TaskLimits, WireBlock};

use super::shim::{self, Backend, OpenError, Opened, Status};
use super::*;
use crate::emit::tests::{MemorySink, decode_blocks, limits};
use crate::frame::ConnError;
use crate::kinds::container::input::InputError;

const COMMENT: &str = "test rar with archive comment";
const TEXT: &[u8] = b"test text document\r\n";

fn sample_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/rar")
}

fn sample(name: &str) -> Vec<u8> {
    let path = sample_dir().join(name);
    std::fs::read(&path).unwrap_or_else(|error| panic!("读样本 {} 失败：{error}", path.display()))
}

/// 内存源：整份输入。
struct Bytes(Vec<u8>);

impl BlockSource for Bytes {
    fn fetch(&mut self, offset: u64, len: u32) -> Result<Vec<u8>, InputError> {
        let start = usize::try_from(offset).expect("偏移");
        let end = start + len as usize;
        Ok(self.0[start..end].to_vec())
    }
}

/// 一个回传了的子文件。
struct Child {
    name: String,
    name_raw: Option<Vec<u8>>,
    name_encoding: Option<NameEncoding>,
    size: u64,
    modified: Option<i64>,
    bytes: Vec<u8>,
}

/// 内存里的子文件去处：按 `max_children`、`max_child_bytes` 记账，收齐才算。
#[derive(Default)]
struct MemoryChildren {
    max_children: u32,
    max_child_bytes: u64,
    children: Vec<Child>,
    omitted: u32,
    omitted_bytes: u64,
}

impl MemoryChildren {
    fn new(max_children: u32, max_child_bytes: u64) -> Self {
        Self {
            max_children,
            max_child_bytes,
            ..Self::default()
        }
    }

    fn sent_bytes(&self) -> u64 {
        self.children.iter().map(|child| child.size).sum()
    }

    fn names(&self) -> Vec<&str> {
        self.children
            .iter()
            .map(|child| child.name.as_str())
            .collect()
    }

    fn bytes_of(&self, name: &str) -> &[u8] {
        self.children
            .iter()
            .find(|child| child.name == name)
            .unwrap_or_else(|| panic!("没有回传 {name}"))
            .bytes
            .as_slice()
    }
}

impl ChildSink for MemoryChildren {
    fn reserve(&mut self, size: u64) -> bool {
        (self.children.len() as u32) < self.max_children
            && self.sent_bytes().saturating_add(size) <= self.max_child_bytes
    }

    fn emit(&mut self, spec: ChildSpec, data: &mut dyn Read) -> Result<ChildOutcome, ConnError> {
        if !self.reserve(spec.size) {
            self.omitted = self.omitted.saturating_add(1);
            self.omitted_bytes = self.omitted_bytes.saturating_add(spec.size);
            return Ok(ChildOutcome::Omitted { bytes: spec.size });
        }
        let mut bytes = Vec::new();
        let read = data
            .take(spec.size.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|_| ConnError::Broken)?;
        if read as u64 != spec.size {
            return Err(ConnError::Broken); // 数据必须恰好给出声明的长度
        }
        assert_eq!(spec.relation, ChildRelation::ArchiveMember);
        self.children.push(Child {
            name: spec.name,
            name_raw: spec.name_raw,
            name_encoding: spec.name_encoding,
            size: spec.size,
            modified: spec.modified,
            bytes,
        });
        Ok(ChildOutcome::Sent(
            crate::kinds::container::emit::ChildSent {
                index: self.children.len() as u32 - 1,
                sha256: [0; 32],
                size: spec.size,
            },
        ))
    }

    fn refs(&self) -> Vec<clairmap_contracts::ir::ChildRef> {
        Vec::new()
    }

    fn sent(&self) -> u32 {
        self.children.len() as u32
    }

    fn omitted(&self) -> u32 {
        self.omitted
    }

    fn omitted_bytes(&self) -> u64 {
        self.omitted_bytes
    }
}

/// 一行 `member` 块的属性：种类、大小、压缩后大小、修改时间毫秒、是否加密。
type MemberRow = (
    MemberEntry,
    Option<u64>,
    Option<u64>,
    Option<i64>,
    Option<bool>,
);

/// 一次解析的产出。
struct Parsed {
    outcome: Outcome,
    report: RarReport,
    blocks: Vec<WireBlock>,
    summary: crate::emit::Summary,
}

impl Parsed {
    /// `member` 块：(文本, 属性)，按条目顺序。
    fn members(&self) -> Vec<(&str, MemberRow)> {
        self.blocks
            .iter()
            .filter_map(|block| match &block.kind {
                BlockKind::Member {
                    entry,
                    size,
                    packed_size,
                    modified,
                    encrypted,
                } => Some((
                    block.text.as_str(),
                    (*entry, *size, *packed_size, *modified, *encrypted),
                )),
                _ => None,
            })
            .collect()
    }

    fn member_names(&self) -> Vec<&str> {
        self.members().iter().map(|(text, _)| *text).collect()
    }

    /// `metadata` 块：(名字, 文本)。
    fn metadata(&self) -> Vec<(&str, &str)> {
        self.blocks
            .iter()
            .filter_map(|block| match &block.kind {
                BlockKind::Metadata { name } => Some((name.as_str(), block.text.as_str())),
                _ => None,
            })
            .collect()
    }
}

fn task_with(input: &[u8], passwords: &[&str], limits: TaskLimits) -> Task {
    let mut task = crate::session::tests::task_for(input);
    task.limits = limits;
    task.passwords = (!passwords.is_empty()).then(|| {
        passwords
            .iter()
            .map(|password| (*password).to_owned())
            .collect()
    });
    task
}

/// 用给定的后端跑一遍解析主体（与 `parse_with_report` 相同的接线）。
fn parse_with<B: Backend>(
    backend: &mut B,
    input: &[u8],
    task: &Task,
    children: &mut MemoryChildren,
) -> Parsed {
    let mut source = SeekableInput::new(
        Bytes(input.to_vec()),
        input.len() as u64,
        task.read_block,
        crate::kinds::container::input::single_read_max(task),
    );
    let mut sink = MemorySink {
        max_frame: task.limits.max_frame as usize,
        ..MemorySink::default()
    };
    let mut emitter = crate::emit::IrEmitter::new(&task.limits);
    let context = ParserContext {
        task,
        passwords: crate::kinds::container::passwords::Candidates::new(task),
    };
    let (outcome, report) = {
        let mut blocks = BlockEmitter::new(&mut emitter);
        run(
            backend,
            &mut source,
            &mut blocks,
            &mut sink,
            children,
            &context,
        )
        .expect("会话不该断")
    };
    let summary = emitter.finish(&mut sink).expect("finish");
    Parsed {
        outcome,
        report,
        blocks: decode_blocks(&sink.frames),
        summary,
    }
}

/// 用 UnRAR 跑一遍（`parse_with_report` 的主体）。
fn rar(input: &[u8], passwords: &[&str], children: &mut MemoryChildren) -> Parsed {
    let task = task_with(input, passwords, limits());
    let mut backend = shim::Unrar::new(input.len() as u64, MAX_SFX_SCAN, MEM_LIMIT_BYTES);
    parse_with(&mut backend, input, &task, children)
}

/// CRC-32（ISO-HDLC，反射多项式 0xEDB88320）：与样本头部里的校验值比较用。
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFF_u32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

// ---------------------------------------------------------------- 样本：正常

// REQ: ING-009（RAR4 的样本：列出全部条目，文件成员解出且 CRC 与头部一致，DOS 时间按 UTC 原样显示）
#[test]
fn ing_009_rar4_sample_lists_every_entry_and_extracts_files() {
    let mut children = MemoryChildren::new(100, 1 << 30);
    let parsed = rar(&sample("test_read_format_rar.rar"), &[], &mut children);
    assert_eq!(parsed.outcome.status, DoneStatus::Ok);
    assert!(
        parsed.outcome.quality.is_empty(),
        "{:?}",
        parsed.outcome.quality
    );
    assert_eq!(
        parsed.member_names(),
        [
            "test.txt",
            "testlink",
            "testdir/test.txt",
            "testdir",
            "testemptydir"
        ]
    );
    let members = parsed.members();
    assert_eq!(
        members[0].1,
        (
            MemberEntry::File,
            Some(20),
            Some(20),
            Some(1_309_100_026_000),
            Some(false)
        )
    );
    assert_eq!(members[1].1.0, MemberEntry::Link, "符号链接只列不跟随");
    assert_eq!(members[3].1.0, MemberEntry::Dir);
    assert_eq!(members[3].1.1, None);
    assert_eq!(
        members[3].1.3,
        Some(1_309_100_347_000),
        "EXTTIME 的一秒增量记在时间里"
    );
    // 文件成员：两份 test.txt，内容是 libarchive 测试里写的文本，CRC 与头部一致（bec8a242）
    assert_eq!(children.names(), ["test.txt", "testdir/test.txt"]);
    assert_eq!(children.bytes_of("test.txt"), TEXT);
    assert_eq!(crc32(children.bytes_of("test.txt")), 0xbec8_a242);
    assert_eq!(children.bytes_of("testdir/test.txt"), TEXT);
    assert_eq!(children.children[0].modified, Some(1_309_100_026_000));
    assert_eq!(parsed.report, RarReport::default());
    assert_eq!(parsed.summary.stats.blocks, 5);
}

// REQ: ING-009（RAR5 固实样本：固实链上的每个成员都解得出，CRC 与头部一致，Unix 时间带纳秒）
#[test]
fn ing_009_rar5_solid_sample_extracts_every_member() {
    let mut children = MemoryChildren::new(100, 1 << 30);
    let parsed = rar(
        &sample("test_read_format_rar5_solid.rar"),
        &[],
        &mut children,
    );
    assert_eq!(parsed.outcome.status, DoneStatus::Ok);
    assert_eq!(
        children.names(),
        [
            "test.bin",
            "test1.bin",
            "test2.bin",
            "test3.bin",
            "test4.bin",
            "test5.bin",
            "test6.bin"
        ]
    );
    let expected: [(u64, u32); 7] = [
        (1200, 0x7cca_70cd),
        (4096, 0x7e13_b2c6),
        (4096, 0xf166_afcb),
        (4096, 0x9fb1_23d9),
        (4096, 0x10c4_3ed4),
        (4096, 0xb9d1_55f2),
        (4096, 0x36a4_48ff),
    ];
    for (child, (size, crc)) in children.children.iter().zip(expected) {
        assert_eq!(child.size, size);
        assert_eq!(crc32(&child.bytes), crc, "{}", child.name);
        assert!(child.name_raw.is_none(), "UTF-8 名称不带原始字节");
    }
    assert_eq!(children.children[0].modified, Some(1_538_021_259_514));
    assert_eq!(children.children[1].modified, Some(1_538_023_271_278));
    assert!(parsed.outcome.quality.is_empty());
}

// REQ: ING-010（成员名按 D64 第 2 点：RAR4 的 Unicode 名字段、没有字段时的退回、RAR5 的 UTF-8；链接目标在文本里）
#[test]
fn ing_010_names_follow_d64_and_links_carry_their_target() {
    // RAR4 的 Unicode 名字段（本地名是 Shift-JIS）：用 Unicode 名，无损字节是 UTF-16LE
    let mut children = MemoryChildren::new(100, 1 << 30);
    let parsed = rar(
        &sample("test_read_format_rar_unicode.rar"),
        &[],
        &mut children,
    );
    assert_eq!(parsed.outcome.status, DoneStatus::Ok);
    assert_eq!(
        parsed.member_names(),
        [
            "表だよ/新しいフォルダ/新規テキスト ドキュメント.txt",
            "表だよ/漢字長いファイル名long-filename-in-漢字.txt",
            "表だよ/新しいフォルダ",
            "表だよ",
            "表だよ/ファイル",
            "abcdefghijklmnopqrsテスト.txt",
        ]
    );
    assert_eq!(
        parsed.members()[4].1.0,
        MemberEntry::Link,
        "RAR4 的符号链接只列"
    );
    assert_eq!(parsed.members()[2].1.0, MemberEntry::Dir);
    assert_eq!(
        children.names(),
        [
            "表だよ/新しいフォルダ/新規テキスト ドキュメント.txt",
            "表だよ/漢字長いファイル名long-filename-in-漢字.txt",
            "abcdefghijklmnopqrsテスト.txt",
        ]
    );
    assert_eq!(
        children.children[0].name_encoding,
        Some(NameEncoding::Utf16)
    );
    assert!(children.children[0].name_raw.is_some());
    // 没有 Unicode 字段、字节恰是 UTF-8：UTF-8，不带原始字节
    assert_eq!(children.children[2].name_encoding, None);
    assert!(children.children[2].name_raw.is_none());

    // RAR5：UTF-8 名称；名称与链接目标与 libarchive 的测试一致（三个条目：文件、它的硬链接、它的符号链接），
    // 链接的文本是“路径 -> 目标”，只列不跟随
    let mut children = MemoryChildren::new(100, 1 << 30);
    let parsed = rar(
        &sample("test_read_format_rar5_unicode.rar"),
        &[],
        &mut children,
    );
    assert_eq!(parsed.outcome.status, DoneStatus::Ok);
    assert_eq!(
        parsed.member_names(),
        [
            "👋🌎.txt",
            "Ⓗⓐⓡⓓ Ⓛⓘⓝⓚ.txt -> 👋🌎.txt",
            "𝒮𝓎𝓂𝒷𝑜𝓁𝒾𝒸 𝐿𝒾𝓃𝓀.txt -> 👋🌎.txt",
        ]
    );
    assert_eq!(parsed.members()[1].1.0, MemberEntry::Link);
    assert_eq!(parsed.members()[2].1.0, MemberEntry::Link);
    assert_eq!(children.names(), ["👋🌎.txt"]);
    assert_eq!(children.children[0].name_encoding, None);

    // 硬链接、符号链接与目录
    let mut children = MemoryChildren::new(100, 1 << 30);
    let parsed = rar(
        &sample("test_read_format_rar5_hardlink.rar"),
        &[],
        &mut children,
    );
    assert_eq!(
        parsed.member_names(),
        ["file.txt", "hardlink.txt -> file.txt"]
    );
    assert_eq!(children.names(), ["file.txt"], "硬链接只列不跟随");
    let mut children = MemoryChildren::new(100, 1 << 30);
    let parsed = rar(
        &sample("test_read_format_rar5_symlink.rar"),
        &[],
        &mut children,
    );
    assert_eq!(
        parsed.member_names(),
        [
            "file.txt",
            "symlink.txt -> file.txt",
            "dirlink -> dir",
            "dir"
        ]
    );
}

// REQ: ING-009（BLAKE2sp 校验的 RAR5 样本；带注释的 RAR4 样本：注释做成 metadata 块）
#[test]
fn ing_009_blake2_sample_and_archive_comment() {
    let mut children = MemoryChildren::new(100, 1 << 30);
    let parsed = rar(
        &sample("test_read_format_rar5_blake2.rar"),
        &[],
        &mut children,
    );
    assert_eq!(parsed.outcome.status, DoneStatus::Ok);
    assert_eq!(children.names(), ["cebula.txt"]);
    assert_eq!(children.children[0].size, 814);
    assert!(children.bytes_of("cebula.txt").starts_with(b"Cebula\n\n"));

    // RAR4 的注释是 CMT 服务记录：列成 other，内容是 metadata 块
    let mut children = MemoryChildren::new(100, 1 << 30);
    let parsed = rar(
        &sample("test_read_format_rar_subblock.rar"),
        &[],
        &mut children,
    );
    assert_eq!(parsed.outcome.status, DoneStatus::Ok);
    assert_eq!(parsed.member_names(), ["CMT", "test.txt"]);
    assert_eq!(parsed.members()[0].1.0, MemberEntry::Other);
    assert_eq!(parsed.metadata(), [("comment", COMMENT)]);
    assert_eq!(children.names(), ["test.txt"]);
    assert_eq!(children.bytes_of("test.txt"), TEXT);
}

// REQ: ING-009（签名前面垫了别的东西（自解压壳一类）：在扫描范围内找到签名；出了范围按不是 RAR 处理）
#[test]
fn ing_009_signature_after_a_prefix_is_found() {
    let mut input = vec![0_u8; 64 * 1024];
    input.extend_from_slice(&sample("test_read_format_rar.rar"));
    let mut children = MemoryChildren::new(100, 1 << 30);
    let parsed = rar(&input, &[], &mut children);
    assert_eq!(parsed.outcome.status, DoneStatus::Ok);
    assert_eq!(children.names(), ["test.txt", "testdir/test.txt"]);
    assert_eq!(children.bytes_of("test.txt"), TEXT);

    let mut input = vec![0_u8; MAX_SFX_SCAN as usize + 16];
    input.extend_from_slice(&sample("test_read_format_rar.rar"));
    let mut children = MemoryChildren::new(100, 1 << 30);
    let parsed = rar(&input, &[], &mut children);
    assert_eq!(parsed.outcome.status, DoneStatus::Failed);
    assert!(children.children.is_empty());
}

// REQ: PRS-007（不是 RAR 的输入、只有签名的输入：有界地以 failed 结束，不发块、不发子文件）
#[test]
fn prs_007_non_archives_fail_cleanly() {
    for input in [
        Vec::new(),
        b"not a rar file at all".to_vec(),
        b"Rar!\x1a\x07\x01\x00".to_vec(),
        b"Rar!\x1a\x07\x00".to_vec(),
    ] {
        let mut children = MemoryChildren::new(100, 1 << 30);
        let parsed = rar(&input, &[], &mut children);
        assert_eq!(parsed.outcome.status, DoneStatus::Failed);
        assert!(
            parsed.outcome.quality.is_empty(),
            "{:?}",
            parsed.outcome.quality
        );
        assert!(parsed.blocks.is_empty());
        assert!(children.children.is_empty());
        assert_eq!(parsed.report, RarReport::default());
    }
}

// ---------------------------------------------------------------- 样本：口令

// REQ: PRS-007（加密的固实 RAR5：错的口令放在最前面也找得到对的，可用的下标报出来，内容逐个核对；都不对是 password_required）
#[test]
fn prs_007_encrypted_rar5_tries_candidates_in_order_and_reports_the_index() {
    let input = sample("test_read_format_rar5_solid_encrypted.rar");
    let names = ["a.txt", "b.txt", "c.txt", "d.txt"];
    // 没有口令：等口令，成员清单照常列出，没有子文件
    let mut children = MemoryChildren::new(100, 1 << 30);
    let parsed = rar(&input, &[], &mut children);
    assert_eq!(parsed.outcome.status, DoneStatus::PasswordRequired);
    assert_eq!(parsed.outcome.quality, [QualityFlag::PasswordRequired]);
    assert_eq!(parsed.member_names(), names);
    assert!(children.children.is_empty());
    assert_eq!(parsed.report.password_index, None);
    assert!(
        parsed
            .members()
            .iter()
            .all(|member| member.1.4 == Some(true))
    );

    // 错的在前：第 1 个候选可用，四个成员的内容逐个核对
    let mut children = MemoryChildren::new(100, 1 << 30);
    let parsed = rar(&input, &["wrong", "password"], &mut children);
    assert_eq!(parsed.outcome.status, DoneStatus::Ok);
    assert_eq!(parsed.outcome.quality, []);
    assert_eq!(children.names(), names);
    for name in names {
        assert_eq!(
            children.bytes_of(name),
            format!("This is from {name}").as_bytes()
        );
    }
    assert_eq!(parsed.report.password_index, Some(1));

    // 都不对：等口令，没有可用的下标
    let mut children = MemoryChildren::new(100, 1 << 30);
    let parsed = rar(&input, &["wrong", "also-wrong"], &mut children);
    assert_eq!(parsed.outcome.status, DoneStatus::PasswordRequired);
    assert_eq!(parsed.outcome.quality, [QualityFlag::PasswordRequired]);
    assert!(children.children.is_empty());
    assert_eq!(parsed.report.password_index, None);
}

// REQ: PRS-007（部分加密的 RAR4：未加密成员先展开；两个成员各有口令；没有口令时 password_required 但未加密的照常回传）
#[test]
fn prs_007_partially_encrypted_rar4_expands_unencrypted_members_first() {
    let input = sample("test_read_format_rar4_encrypted.rar");
    // 压缩包里的顺序是 a、b、c、d：a.txt、c.txt 不加密，b.txt 的口令是 password，d.txt 的是 password2
    // （libarchive 的测试说明）。成员按压缩包里的顺序回传，加密的按各自可用的口令解出
    let mut children = MemoryChildren::new(100, 1 << 30);
    let parsed = rar(&input, &["password2", "password"], &mut children);
    assert_eq!(parsed.outcome.status, DoneStatus::Ok);
    assert_eq!(children.names(), ["a.txt", "b.txt", "c.txt", "d.txt"]);
    for name in ["a.txt", "b.txt", "c.txt", "d.txt"] {
        assert_eq!(
            children.bytes_of(name),
            format!("This is from {name}").as_bytes()
        );
    }
    assert!(
        matches!(parsed.report.password_index, Some(0 | 1)),
        "两个候选各解开一个成员：报其中一个 {:?}",
        parsed.report.password_index
    );

    // 没有口令：等口令；未加密的 a、c 照常回传（D63 第 3 点：能展开的先展开）
    let mut children = MemoryChildren::new(100, 1 << 30);
    let parsed = rar(&input, &[], &mut children);
    assert_eq!(parsed.outcome.status, DoneStatus::PasswordRequired);
    assert_eq!(parsed.outcome.quality, [QualityFlag::PasswordRequired]);
    assert_eq!(children.names(), ["a.txt", "c.txt"]);
    assert_eq!(parsed.report.password_index, None);

    // 只有一个对的（password）：b 解出，d 等口令
    let mut children = MemoryChildren::new(100, 1 << 30);
    let parsed = rar(&input, &["password"], &mut children);
    assert_eq!(parsed.outcome.status, DoneStatus::PasswordRequired);
    assert_eq!(children.names(), ["a.txt", "b.txt", "c.txt"]);
    assert_eq!(parsed.report.password_index, Some(0));
}

// REQ: PRS-007（文件名加密的 RAR4 与 RAR5：没有可用口令时只有 ir-head、没有块，以 password_required 结束）
#[test]
fn prs_007_filename_encrypted_archives_need_a_password_before_any_block() {
    for name in [
        "test_read_format_rar4_encrypted_filenames.rar",
        "test_read_format_rar5_encrypted_filenames.rar",
    ] {
        let input = sample(name);
        // 没有口令、只有错的口令：都没有块、没有子文件
        for passwords in [&[][..], &["nope"][..]] {
            let mut children = MemoryChildren::new(100, 1 << 30);
            let parsed = rar(&input, passwords, &mut children);
            assert_eq!(parsed.outcome.status, DoneStatus::PasswordRequired);
            assert_eq!(parsed.outcome.quality, [QualityFlag::PasswordRequired]);
            assert!(parsed.blocks.is_empty(), "{name}");
            assert!(children.children.is_empty());
            assert_eq!(parsed.report.password_index, None);
        }
        // 错的在前、对的在后：四个成员都解出，报可用的下标
        let mut children = MemoryChildren::new(100, 1 << 30);
        let parsed = rar(&input, &["nope", "password"], &mut children);
        assert_eq!(parsed.outcome.status, DoneStatus::Ok);
        assert_eq!(
            children.names(),
            ["a.txt", "b.txt", "c.txt", "d.txt"],
            "{name}"
        );
        assert_eq!(children.bytes_of("d.txt"), b"This is from d.txt");
        assert_eq!(parsed.report.password_index, Some(1));
        assert_eq!(parsed.outcome.quality, []);
    }
}

// ---------------------------------------------------------------- 样本：分卷

// REQ: ING-009（分卷的第一卷：认出分卷，能列出的列出，标 multi_volume（与 A1 的压缩包同一种报法），不回传子文件；D65 第 5 点）
#[test]
fn ing_009_multipart_first_volume_is_listed_without_children() {
    let mut children = MemoryChildren::new(100, 1 << 30);
    let parsed = rar(
        &sample("test_read_format_rar5_multiarchive.part01.rar"),
        &[],
        &mut children,
    );
    assert_eq!(parsed.outcome.status, DoneStatus::Ok);
    assert_eq!(parsed.outcome.quality, [QualityFlag::MultiVolume]);
    assert_eq!(parsed.report, RarReport::default());
    // 快速打开记录（QO）是技术性的服务记录：不列
    assert_eq!(
        parsed.member_names(),
        ["home/antek/temp/build/unrar5/libarchive/bin/bsdcat_test"]
    );
    assert_eq!(parsed.members()[0].1.1, Some(144_608));
    assert!(children.children.is_empty(), "分卷不回传子文件");
}

// ---------------------------------------------------------------- 假的后端：限额、炸弹与判定

/// 假的后端按脚本交出条目与“解出”的字节，让解析逻辑的各个分支不必真造 RAR 文件。
struct FakeEntry {
    entry: shim::Entry,
    status: Status,
    /// 解出时一段段交给写回调的字节。
    chunks: Vec<Vec<u8>>,
    password_verified: bool,
    password_index: Option<u32>,
}

struct Fake {
    entries: Vec<FakeEntry>,
    opened: Result<Opened, OpenError>,
    extract_calls: Vec<usize>,
}

impl Fake {
    fn new(entries: Vec<FakeEntry>) -> Self {
        Self {
            entries,
            opened: Ok(Opened {
                password_index: None,
                header_encrypted: false,
                solid: false,
                volume: false,
                format: 50,
            }),
            extract_calls: Vec::new(),
        }
    }
}

impl Backend for Fake {
    fn open(&mut self, _read: shim::Reader<'_>, _passwords: &[&[u8]]) -> Result<Opened, OpenError> {
        self.opened
    }

    fn count(&self) -> usize {
        self.entries.len()
    }

    fn entry(&self, index: usize) -> Option<shim::Entry> {
        self.entries.get(index).map(|fake| fake.entry.clone())
    }

    fn extract(
        &mut self,
        _read: shim::Reader<'_>,
        _passwords: &[&[u8]],
        index: usize,
        write: shim::Writer<'_>,
    ) -> shim::Extracted {
        self.extract_calls.push(index);
        let Some(fake) = self.entries.get(index) else {
            return shim::Extracted {
                status: Status::Limit,
                password_index: None,
                password_verified: false,
            };
        };
        let mut accepted = true;
        for chunk in &fake.chunks {
            if !accepted || !write(chunk) {
                accepted = false;
            }
        }
        shim::Extracted {
            status: if accepted {
                fake.status
            } else {
                Status::WriteError
            },
            password_index: fake.password_index.filter(|_| accepted),
            password_verified: fake.password_verified,
        }
    }

    fn extract_service(
        &mut self,
        read: shim::Reader<'_>,
        passwords: &[&[u8]],
        index: usize,
        write: shim::Writer<'_>,
    ) -> shim::Extracted {
        self.extract(read, passwords, index, write)
    }
}

/// 一个普通的文件条目（`file{index}.bin`），自报 `size` 字节、压缩后 `packed` 字节，解出时什么都不交出。
fn file(index: usize, size: u64, packed: u64) -> FakeEntry {
    FakeEntry {
        entry: shim::Entry {
            name: format!("file{index}.bin").into_bytes(),
            size,
            size_defined: true,
            pack_size: packed,
            dict_size: 128 * 1024,
            ..blank_entry()
        },
        status: Status::Ok,
        chunks: Vec::new(),
        password_verified: false,
        password_index: None,
    }
}

/// 解出时恰好交出自报长度的字节。
fn filled(mut fake: FakeEntry) -> FakeEntry {
    let len = usize::try_from(fake.entry.size).expect("长度");
    fake.chunks = vec![vec![7_u8; len]];
    fake
}

fn blank_entry() -> shim::Entry {
    let time = ffi::RawTime {
        value: 0,
        nanos: 0,
        kind: 0,
        defined: 0,
        reserved: 0,
    };
    shim::Entry {
        name: Vec::new(),
        name_utf16: Vec::new(),
        has_unicode_name: false,
        link_target: Vec::new(),
        sub_data: Vec::new(),
        link_type: ffi::LINK_NONE,
        hash_type: ffi::HASH_CRC32,
        crc32: 0,
        blake2sp: [0; 32],
        size: 0,
        size_defined: true,
        pack_size: 0,
        dict_size: 0,
        mtime: time,
        ctime: time,
        atime: time,
        format: 50,
        method: 5,
        host_os: 0,
        is_dir: false,
        is_encrypted: false,
        is_solid: false,
        is_service: false,
        split_before: false,
        split_after: false,
    }
}

fn fake_input() -> Vec<u8> {
    b"Rar!\x1a\x07\x01\x00fake".to_vec()
}

fn fake_parse(fake: &mut Fake, task: &Task, children: &mut MemoryChildren) -> Parsed {
    let input = fake_input();
    parse_with(fake, &input, task, children)
}

// REQ: SBX-005（炸弹：单成员已解出超过 64 MiB 且超过压缩后字节的 1,000 倍，整份以 archive_limit 结束；D62 第 2 点）
#[test]
fn sbx_005_bomb_ends_the_whole_archive_with_archive_limit() {
    let mib = vec![0_u8; 1 << 20];
    let mut bomb = file(1, 200 << 20, 64 * 1024);
    bomb.chunks = vec![mib.clone(); 65];
    let mut fake = Fake::new(vec![filled(file(0, 10, 10)), bomb, filled(file(2, 10, 10))]);
    let task = task_with(&fake_input(), &[], limits());
    let mut children = MemoryChildren::new(100, 1 << 30);
    let parsed = fake_parse(&mut fake, &task, &mut children);
    assert_eq!(
        parsed.outcome.status,
        DoneStatus::ArchiveLimit,
        "炸弹以 done.status = archive_limit 报"
    );
    assert!(parsed.outcome.quality.is_empty());
    assert_eq!(parsed.report, RarReport::default());
    assert_eq!(
        children.names(),
        ["file0.bin"],
        "炸弹成员与它之后的成员都不回传"
    );
    assert_eq!(fake.extract_calls, [0, 1], "炸弹之后不再往下解");
    assert_eq!(parsed.summary.stats.blocks, 2, "炸弹之后不再列");

    // 同样的输出、压缩后字节很大：比例不够，不是炸弹（只是解出的比自报的少，按 partial_failure）
    let mut big = file(0, 200 << 20, 64 << 20);
    big.chunks = vec![mib; 65];
    let task = task_with(&fake_input(), &[], limits());
    let mut fake = Fake::new(vec![big]);
    let mut children = MemoryChildren::new(100, 1 << 30);
    let parsed = fake_parse(&mut fake, &task, &mut children);
    assert_eq!(parsed.outcome.status, DoneStatus::Ok);
    assert_eq!(parsed.outcome.quality, [QualityFlag::PartialFailure]);
}

// REQ: SBX-005（实际解出多于或少于自报长度的成员不回传，容器标 partial_failure；D62 第 2 点）
#[test]
fn sbx_005_members_whose_decoded_size_disagrees_with_the_header_are_not_returned() {
    let mut longer = file(1, 10, 10);
    longer.chunks = vec![vec![1_u8; 16]];
    let mut shorter = file(2, 10, 10);
    shorter.chunks = vec![vec![2_u8; 7]];
    let mut fake = Fake::new(vec![filled(file(0, 10, 10)), longer, shorter]);
    let task = task_with(&fake_input(), &[], limits());
    let mut children = MemoryChildren::new(100, 1 << 30);
    let parsed = fake_parse(&mut fake, &task, &mut children);
    assert_eq!(parsed.outcome.status, DoneStatus::Ok);
    assert_eq!(parsed.outcome.quality, [QualityFlag::PartialFailure]);
    assert_eq!(children.names(), ["file0.bin"]);
    assert_eq!(
        parsed.member_names(),
        ["file0.bin", "file1.bin", "file2.bin"],
        "照常列出"
    );

    // 自报长度不可信（RAR4 的“长度未知”）：只列不传，根本不去解
    let mut unknown = file(0, 10, 10);
    unknown.entry.size_defined = false;
    let task = task_with(&fake_input(), &[], limits());
    let mut fake = Fake::new(vec![unknown]);
    let mut children = MemoryChildren::new(100, 1 << 30);
    let parsed = fake_parse(&mut fake, &task, &mut children);
    assert!(parsed.members()[0].1.1.is_none());
    assert!(fake.extract_calls.is_empty());
    assert_eq!(parsed.outcome.quality, [QualityFlag::PartialFailure]);
}

// REQ: SBX-005（字典大小超过内存预算的成员跳过、标 partial_failure；解压器自己报内存不够的同理）
#[test]
fn sbx_005_dictionary_over_the_memory_budget_skips_the_member() {
    let mut huge = file(0, 10, 10);
    huge.entry.dict_size = MEM_LIMIT_BYTES + 1;
    let mut no_memory = file(1, 10, 10);
    no_memory.status = Status::NoMemory;
    let mut fits = file(2, 1 << 20, 1 << 20);
    fits.entry.dict_size = MEM_LIMIT_BYTES;
    let task = task_with(&fake_input(), &[], limits());
    let mut fake = Fake::new(vec![huge, no_memory, filled(fits)]);
    let mut children = MemoryChildren::new(100, 1 << 30);
    let parsed = fake_parse(&mut fake, &task, &mut children);
    assert_eq!(parsed.outcome.status, DoneStatus::Ok);
    assert_eq!(parsed.outcome.quality, [QualityFlag::PartialFailure]);
    assert_eq!(fake.extract_calls, [1, 2], "超预算的不去解");
    assert_eq!(children.names(), ["file2.bin"]);
}

// REQ: ING-009（成员数超过 max_children 之后只列不传，标 truncated；max_child_bytes 同理；内存里放不下的只列不传）
#[test]
fn ing_009_members_beyond_the_child_budget_are_listed_but_not_transferred() {
    let task = task_with(&fake_input(), &[], limits());
    let mut fake = Fake::new((0..5).map(|index| filled(file(index, 100, 100))).collect());
    let mut children = MemoryChildren::new(2, 1 << 30);
    let parsed = fake_parse(&mut fake, &task, &mut children);
    assert_eq!(parsed.outcome.status, DoneStatus::Ok);
    assert_eq!(parsed.outcome.quality, [QualityFlag::Truncated]);
    assert_eq!(parsed.member_names().len(), 5, "member 块照常列出");
    assert_eq!(children.names(), ["file0.bin", "file1.bin"]);
    assert_eq!((children.omitted(), children.omitted_bytes()), (3, 300));
    assert_eq!(fake.extract_calls, [0, 1], "不传的不去解");

    let mut fake = Fake::new((0..5).map(|index| filled(file(index, 100, 100))).collect());
    let mut children = MemoryChildren::new(100, 250);
    let parsed = fake_parse(&mut fake, &task, &mut children);
    assert_eq!(parsed.outcome.quality, [QualityFlag::Truncated]);
    assert_eq!(children.names(), ["file0.bin", "file1.bin"]);
    assert_eq!(children.omitted(), 3);

    // 自报长度超过内存里放得下的上限：只列不传
    let task = task_with(&fake_input(), &[], limits());
    let mut fake = Fake::new(vec![file(0, SPOOL_MAX_BYTES + 1, 100)]);
    let mut children = MemoryChildren::new(100, u64::MAX);
    let parsed = fake_parse(&mut fake, &task, &mut children);
    assert_eq!(parsed.outcome.quality, [QualityFlag::Truncated]);
    assert!(fake.extract_calls.is_empty());
    assert!(children.children.is_empty());
    assert_eq!(parsed.blocks.len(), 1, "照常列出");
}

// REQ: PRS-007（口令对但数据坏是 failed；可能只是口令不对是 password_required；未加密成员数据坏是 partial_failure；D63 第 2 点）
#[test]
fn prs_007_password_verified_but_corrupt_data_fails_while_unverified_waits_for_a_password() {
    let encrypted = |index: usize| {
        let mut entry = file(index, 10, 10);
        entry.entry.is_encrypted = true;
        entry.status = Status::DataError;
        entry
    };
    // 校验值确认了口令、数据却坏了：failed
    let task = task_with(&fake_input(), &["pw"], limits());
    let mut verified = encrypted(0);
    verified.password_verified = true;
    let mut fake = Fake::new(vec![verified]);
    let mut children = MemoryChildren::new(100, 1 << 30);
    let parsed = fake_parse(&mut fake, &task, &mut children);
    assert_eq!(parsed.outcome.status, DoneStatus::Failed);
    assert!(parsed.outcome.quality.is_empty());

    // 没有校验值：分不开，按等口令报
    let mut fake = Fake::new(vec![encrypted(0)]);
    let mut children = MemoryChildren::new(100, 1 << 30);
    let parsed = fake_parse(&mut fake, &task, &mut children);
    assert_eq!(parsed.outcome.status, DoneStatus::PasswordRequired);
    assert_eq!(parsed.outcome.quality, [QualityFlag::PasswordRequired]);

    // 未加密成员数据坏、不支持的条目：不回传，容器标 partial_failure，照常 ok
    let mut corrupt = file(0, 10, 10);
    corrupt.status = Status::DataError;
    let mut unsupported = file(1, 10, 10);
    unsupported.status = Status::Unsupported;
    let task = task_with(&fake_input(), &[], limits());
    let mut fake = Fake::new(vec![corrupt, unsupported]);
    let mut children = MemoryChildren::new(100, 1 << 30);
    let parsed = fake_parse(&mut fake, &task, &mut children);
    assert_eq!(parsed.outcome.status, DoneStatus::Ok);
    assert_eq!(parsed.outcome.quality, [QualityFlag::PartialFailure]);
}

// REQ: PRS-007（打开失败的归类：头部加密而没有可用口令是等口令；其余是 failed）
#[test]
fn prs_007_open_failures_are_classified() {
    let need = |status| OpenError {
        status,
        header_encrypted: true,
    };
    let cases: [(OpenError, DoneStatus, Vec<QualityFlag>); 5] = [
        (
            need(Status::NeedPassword),
            DoneStatus::PasswordRequired,
            vec![QualityFlag::PasswordRequired],
        ),
        (
            need(Status::WrongPassword),
            DoneStatus::PasswordRequired,
            vec![QualityFlag::PasswordRequired],
        ),
        (
            need(Status::DataError),
            DoneStatus::PasswordRequired,
            vec![QualityFlag::PasswordRequired],
        ),
        (
            OpenError {
                status: Status::DataError,
                header_encrypted: false,
            },
            DoneStatus::Failed,
            Vec::new(),
        ),
        (
            OpenError {
                status: Status::NotArchive,
                header_encrypted: false,
            },
            DoneStatus::Failed,
            Vec::new(),
        ),
    ];
    for (error, status, quality) in cases {
        let task = task_with(&fake_input(), &[], limits());
        let mut fake = Fake::new(Vec::new());
        fake.opened = Err(error);
        let mut children = MemoryChildren::new(100, 1 << 30);
        let parsed = fake_parse(&mut fake, &task, &mut children);
        assert_eq!(parsed.outcome.status, status);
        assert_eq!(parsed.outcome.quality, quality);
        assert!(parsed.blocks.is_empty());
    }
}

// REQ: ING-010（名称不是合法 UTF-8 时带无损的原始字节与编码；超长名称在字符边界上截断并记 truncated）
#[test]
fn ing_010_lossy_names_carry_raw_bytes_and_long_names_are_truncated() {
    let gbk = [0xB1, 0xA8, 0xB8, 0xE6, b'.', b't', b'x', b't'];
    let mut lossy = file(0, 3, 3);
    lossy.entry.name = gbk.to_vec();
    lossy.chunks = vec![b"abc".to_vec()];
    let mut long = file(1, 3, 3);
    long.entry.name = "甲".repeat(10).into_bytes();
    long.chunks = vec![b"abc".to_vec()];
    let mut task = task_with(&fake_input(), &[], limits());
    task.limits.max_string = 12;
    let mut fake = Fake::new(vec![lossy, long]);
    let mut children = MemoryChildren::new(100, 1 << 30);
    let parsed = fake_parse(&mut fake, &task, &mut children);
    assert_eq!(parsed.outcome.status, DoneStatus::Ok);
    assert!(
        parsed.outcome.quality.is_empty(),
        "名称截断只计数，不是质量标记：{:?}",
        parsed.outcome.quality
    );
    assert_eq!(children.children[0].name, "报告.txt");
    assert_eq!(
        children.children[0].name_encoding,
        Some(NameEncoding::Gb18030)
    );
    assert_eq!(children.children[0].name_raw.as_deref(), Some(&gbk[..]));
    assert_eq!(
        children.children[1].name, "甲甲甲甲",
        "截到 12 字节（4 个字符）"
    );
    assert_eq!(parsed.outcome.stats.truncated_texts, 1);
    assert_eq!(parsed.member_names(), ["报告.txt", "甲甲甲甲"]);
}

// REQ: ING-009（NTFS 流（STM 服务记录）挂在宿主文件下面，内容作为子文件回传；其他服务记录只列）
#[test]
fn ing_009_ntfs_stream_service_records_are_transferred_under_their_host() {
    let mut host = file(0, 3, 3);
    host.entry.name = b"report.txt".to_vec();
    host.chunks = vec![b"abc".to_vec()];
    let mut stream = file(1, 5, 5);
    stream.entry.name = b"STM".to_vec();
    stream.entry.is_service = true;
    stream.entry.sub_data = b":Zone.Identifier".to_vec();
    stream.chunks = vec![b"[ZS]\n".to_vec()];
    let mut acl = file(2, 16, 16);
    acl.entry.name = b"ACL".to_vec();
    acl.entry.is_service = true;
    let mut quick_open = file(3, 1, 1);
    quick_open.entry.name = b"QO".to_vec();
    quick_open.entry.is_service = true;
    let task = task_with(&fake_input(), &[], limits());
    let mut fake = Fake::new(vec![host, stream, acl, quick_open]);
    let mut children = MemoryChildren::new(100, 1 << 30);
    let parsed = fake_parse(&mut fake, &task, &mut children);
    assert_eq!(parsed.outcome.status, DoneStatus::Ok);
    assert_eq!(parsed.outcome.quality, []);
    assert_eq!(
        parsed.member_names(),
        ["report.txt", "report.txt:Zone.Identifier", "ACL"]
    );
    assert_eq!(parsed.members()[1].1.0, MemberEntry::Other);
    assert_eq!(
        children.names(),
        ["report.txt", "report.txt:Zone.Identifier"]
    );
    assert_eq!(children.bytes_of("report.txt:Zone.Identifier"), b"[ZS]\n");
}

// ---------------------------------------------------------------- 纯函数

// REQ: SBX-005（炸弹判定：超过 64 MiB 且超过压缩后字节的 1,000 倍，两个条件都满足；边解边算，越线立即停）
#[test]
fn sbx_005_bomb_needs_both_the_size_and_the_ratio() {
    assert!(!is_bomb(0, 0));
    assert!(!is_bomb(MEMBER_BOMB_BYTES, 100));
    assert!(
        !is_bomb(MEMBER_BOMB_BYTES + 1, 1 << 20),
        "比例不够 1,000 倍"
    );
    assert!(
        !is_bomb(MEMBER_BOMB_BYTES + 1, u64::MAX),
        "压缩后字节数溢出也不误判"
    );
    assert!(is_bomb(MEMBER_BOMB_BYTES + 1, 1), "两个条件都满足");
    let mut spool = Spool::new(u64::MAX, 2);
    let chunk = vec![0_u8; 1024];
    for _ in 0..64 * 1024 - 1 {
        assert!(spool.push(&chunk));
    }
    assert_eq!(spool.bytes.len() as u64, MEMBER_BOMB_BYTES - 1024);
    assert!(spool.push(&chunk), "恰好 64 MiB 还不算");
    assert!(!spool.push(&chunk), "超过 64 MiB 且比例越线：立即停");
    assert_eq!(spool.stop, Some(Stop::Bomb));
}

// REQ: ING-009（解出多于自报长度的成员不回传：写回调一越线就停）
#[test]
fn ing_009_spool_stops_when_more_than_declared_is_decoded() {
    let mut spool = Spool::new(10, 10);
    assert!(spool.push(&[0_u8; 10]));
    assert!(!spool.push(&[0_u8; 1]));
    assert_eq!(spool.stop, Some(Stop::SizeMismatch));
    assert!(!spool.push(&[]), "停了之后不再收");
    let mut empty = Spool::new(0, 0);
    assert!(!empty.push(&[1]));
    assert_eq!(empty.stop, Some(Stop::SizeMismatch));
}

// REQ: ING-010（服务记录按名字分类；头部里的名字两端可能带 NUL）
#[test]
fn ing_010_service_records_are_classified_by_name() {
    let entry = |name: &[u8]| shim::Entry {
        name: name.to_vec(),
        is_service: true,
        ..blank_entry()
    };
    assert_eq!(service_kind(&entry(b"CMT")), ServiceKind::Comment);
    assert_eq!(service_kind(&entry(b"STM")), ServiceKind::Stream);
    assert_eq!(service_kind(&entry(b"QO")), ServiceKind::Technical);
    assert_eq!(service_kind(&entry(b"RR")), ServiceKind::Technical);
    assert_eq!(service_kind(&entry(b"ACL")), ServiceKind::Other);
    assert_eq!(trim_nul(&[0, b'C', 0, 0]), b"C");
    assert_eq!(trim_nul(&[]), b"");
}

// REQ: ING-010（文本在字符边界上截断）
#[test]
fn ing_010_text_truncation_stays_on_character_boundaries() {
    let mut text = "甲乙丙".to_owned();
    assert!(truncate_text(&mut text, 7));
    assert_eq!(text, "甲乙");
    let mut tiny = "甲".to_owned();
    assert!(truncate_text(&mut tiny, 0));
    assert_eq!(tiny, "");
}

// ---------------------------------------------------------------- 系统调用审计的探针

/// 环境变量 `CLAIRMAP_RAR_PROBE` 给出 `<样本路径>[;口令[,口令…]]` 时，本测试在两行标记之间把样本解析一遍。
const PROBE_ENV: &str = "CLAIRMAP_RAR_PROBE";

// REQ: SBX-005（系统调用审计的探针：解析期间 strace 到的系统调用要与 sandbox.md 第 4.7.3 节的放行清单对照；
// 产品形态是 musl 目标的测试程序：`cargo test -p clairmap-worker --target x86_64-unknown-linux-musl --no-run`，再
// `CLAIRMAP_RAR_PROBE=<样本>[;口令…] strace -f -e trace=all -o <日志> -s 64 <测试程序> sbx_005_probe --test-threads 1 --nocapture`，
// 日志里 `write(1, "CLAIRMAP-RAR-PROBE-BEGIN\n", 22)` 与 `CLAIRMAP-RAR-PROBE-END` 两行之间就是解析期间的调用。
// 读样本文件在标记之前；不设环境变量时本测试什么都不做。）
#[test]
fn sbx_005_probe_parses_one_sample_between_markers_for_the_syscall_audit() {
    let Ok(spec) = std::env::var(PROBE_ENV) else {
        return;
    };
    let (path, password_list) = spec.split_once(';').unwrap_or((spec.as_str(), ""));
    let passwords: Vec<&str> = password_list
        .split(',')
        .filter(|password| !password.is_empty())
        .collect();
    let input = std::fs::read(path).unwrap_or_else(|error| panic!("读样本失败：{error}"));
    println!("CLAIRMAP-RAR-PROBE-BEGIN");
    let mut children = MemoryChildren::new(100, 1 << 30);
    let parsed = rar(&input, &passwords, &mut children);
    println!(
        "CLAIRMAP-RAR-PROBE-END status={:?} blocks={} children={}",
        parsed.outcome.status,
        parsed.blocks.len(),
        children.children.len()
    );
}

// ---------------------------------------------------------------- 畸形样本：有界结束

/// 畸形样本的清单（libarchive 的回归样本：模糊测试留下的崩溃、越界、死循环，加上目录带数据的无效压缩包）。
const MALFORMED: &[&str] = &[
    "test_read_format_rar5_bad_tables.rar",
    "test_read_format_rar5_truncated_huff.rar",
    "test_read_format_rar5_unpacked_size_exceeds_declared.rar",
    "test_read_format_rar_invalid1.rar",
    "test_read_format_rar_ppmd_use_after_free.rar",
    "test_read_format_rar_overflow.rar",
    "test_read_format_rar5_invalid_dict_reference.rar",
    "test_read_format_rar5_dirdata.rar",
    "test_read_format_rar5_nonempty_dir_stream.rar",
];

/// 墙钟上限（Linux 的子进程与其他平台的线程共用）。
const WALL: Duration = Duration::from_secs(60);

/// Linux 的子进程里这个环境变量是样本名：只跑那一个。
#[cfg(target_os = "linux")]
const CHILD_ENV: &str = "CLAIRMAP_RAR_TEST_CHILD";

/// 本测试对一个畸形样本的那一遍（Linux 的子进程与其他平台的线程都调它）：不带口令与带一个错的口令各解析一次，
/// 不 panic、有界地结束、只以 ok / failed / 等口令结束，不发太多的块。
fn check_malformed(name: &str) {
    let input = sample(name);
    for passwords in [&[][..], &["password"][..]] {
        let mut children = MemoryChildren::new(100, 1 << 30);
        let parsed = rar(&input, passwords, &mut children);
        assert!(
            matches!(
                parsed.outcome.status,
                DoneStatus::Ok | DoneStatus::Failed | DoneStatus::PasswordRequired
            ),
            "{name}：{:?}",
            parsed.outcome.status
        );
        assert!(
            parsed.blocks.len() <= 64,
            "{name}：{} 块",
            parsed.blocks.len()
        );
        assert!(children.children.len() <= 64, "{name}");
    }
}

/// Linux：在有内存与 CPU 上限的子进程里跑（地址空间 1.5 GiB、CPU 30 秒、墙钟 [`WALL`]）。子进程按测试名过滤只跑本测试，
/// 环境变量告诉它跑哪个样本；父进程等它结束，超时就杀掉并失败。
#[cfg(target_os = "linux")]
fn run_bounded(sample: &str) {
    const MEMORY_KB: &str = "1500000";
    const CPU_SECONDS: &str = "30";
    let exe = std::env::current_exe().expect("测试程序的路径");
    let script = format!(
        "ulimit -v {MEMORY_KB} && ulimit -t {CPU_SECONDS} && exec \"$1\" sbx_005_malformed_samples_end_bounded --test-threads 1"
    );
    let mut child = Command::new("/bin/sh")
        .arg("-c")
        .arg(&script)
        .arg("sh")
        .arg(&exe)
        .env(CHILD_ENV, sample)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("起子进程");
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if start.elapsed() > WALL {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("{sample}：{WALL:?} 内没有结束");
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(error) => panic!("{sample}：等待子进程失败：{error}"),
        }
    };
    let output = child.wait_with_output().expect("子进程的输出");
    assert!(
        status.success(),
        "{sample}：子进程以 {status} 结束\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// 其他平台（Windows）没有 `ulimit`：在本进程的单独线程里跑，只有墙钟上限 [`WALL`]（内存上限在这里设不了，失控的分配
/// 会让测试进程自己失败）。超时算失败，并且直接中止测试进程：失控的线程还握着 UnRAR 的进程级锁，不中止的话其余
/// RAR 测试会一直等下去。
#[cfg(not(target_os = "linux"))]
fn run_bounded(sample: &str) {
    let name = sample.to_owned();
    let worker = std::thread::Builder::new()
        .name("rar-malformed".to_owned())
        .stack_size(16 << 20)
        .spawn(move || check_malformed(&name))
        .expect("起线程");
    let start = Instant::now();
    while !worker.is_finished() {
        if start.elapsed() > WALL {
            // 直接写标准错误：中止之后，测试框架捕获着的输出不会被打印
            let _ = writeln!(
                std::io::stderr().lock(),
                "{sample}：{WALL:?} 内没有结束，中止测试进程"
            );
            std::process::abort();
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    if worker.join().is_err() {
        panic!("{sample}：检查线程 panic 了");
    }
}

// REQ: SBX-005（畸形与回归样本：不 panic、不挂住、内存与时间有界，有界地以 ok / failed / 等口令结束并照常报告）
#[test]
fn sbx_005_malformed_samples_end_bounded() {
    // Linux 的子进程：环境变量给出样本名，只跑那一个
    #[cfg(target_os = "linux")]
    if std::env::var_os(CHILD_ENV).is_some_and(|value| !value.is_empty()) {
        check_malformed(&std::env::var(CHILD_ENV).expect("样本名是 Unicode"));
        return;
    }
    for sample in MALFORMED {
        run_bounded(sample);
    }
}
