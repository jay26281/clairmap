//! 单个文件的读取、判重与写入（设计 6.4、6.7、6.9）：ING-001、002、003、005、007、008、010、012、LOG-004。
//!
//! 每个用例用一个临时项目（会话、对象存储、ID 计算器）和一棵临时目录树；文件内容与名字都是虚构的。
//! 需要建链接、独占锁、备用数据流、离线属性的用例，建不了时说明原因并跳过（不算失败）。

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use clairmap_contracts::ingest::{DuplicatePolicy, codes::reason};
use clairmap_platform::source::OpenError;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::fixture::{Tree, make_dir_link, params, plan_for, plan_with, recursive, skip, walk_all};
use crate::infra::crypto::object::ObjectId;
use crate::infra::db::Db;
use crate::infra::ids::HmacIds;
use crate::infra::vault::{Vault, VaultError};
use crate::modules::ingest::content::{
    ContentContext, ObjectState, ProvenanceKind, Recorded, prepare_bytes_with, record_content,
    stored_len_for,
};
use crate::modules::ingest::file::{
    Claim, FileCtx, FileOutcome, FileShared, InFlight, ReadGauge, ReadyFile, SpaceGuard, Stage,
    file_origin, io_reason, open_outcome, process_file, vault_outcome,
};
use crate::modules::ingest::request::{ImportPlan, ProtectedSet};
use crate::modules::ingest::store;
use crate::modules::ingest::test_support::{TestProject, ids_of, vault_of, write_tx};
use crate::modules::ingest::walk::{Decision, WalkItem};
use crate::modules::ingest::{INLINE_MAX, SPACE_RESERVE};
use clairmap_contracts::config::ImportConfig;

/// 一个项目加上处理文件需要的东西。
struct Harness {
    project: TestProject,
    vault: Vault,
    ids: HmacIds,
    shared: FileShared,
}

impl Harness {
    fn new() -> Self {
        let project = TestProject::new();
        let shared = FileShared::new(project.session.dir.clone());
        Self::with(project, shared)
    }

    fn with_space(space: SpaceGuard) -> Self {
        let project = TestProject::new();
        Self::with(project, FileShared::with_space(space))
    }

    fn with(project: TestProject, shared: FileShared) -> Self {
        let vault = vault_of(&project.session);
        let ids = ids_of(&project.session);
        Self {
            project,
            vault,
            ids,
            shared,
        }
    }

    fn db(&self) -> &Db {
        &self.project.session.db
    }

    fn run(&self, plan: &ImportPlan, item: &WalkItem) -> FileOutcome {
        let ctx = FileCtx::new(self.db(), &self.vault, &self.ids, plan, &self.shared);
        process_file(&ctx, item)
    }

    fn run_hooked(
        &self,
        plan: &ImportPlan,
        item: &WalkItem,
        hook: &(dyn Fn(Stage, &Path) + Sync),
    ) -> FileOutcome {
        let mut ctx = FileCtx::new(self.db(), &self.vault, &self.ids, plan, &self.shared);
        ctx.hook = Some(hook);
        process_file(&ctx, item)
    }

    /// 同一项目、全新的批内共享状态（模拟另一次导入：InFlight 记忆不跨批次）。
    fn run_fresh(&self, plan: &ImportPlan, item: &WalkItem) -> FileOutcome {
        let shared = FileShared::new(self.project.session.dir.clone());
        let ctx = FileCtx::new(self.db(), &self.vault, &self.ids, plan, &shared);
        process_file(&ctx, item)
    }

    fn object_path(&self, ready: &ReadyFile) -> PathBuf {
        self.vault.object_path_for_tests(&ready.prepared.object_id)
    }

    fn decrypt(&self, ready: &ReadyFile) -> Zeroizing<Vec<u8>> {
        let size = usize::try_from(ready.size).expect("大小");
        self.vault
            .read_to_vec(&ready.prepared.object_id, size + 1)
            .expect("解密对象")
    }

    /// 在写事务里记录（模拟流水线的组事务）：返回记录结果。
    fn commit(
        &self,
        plan: &ImportPlan,
        item: &WalkItem,
        ready: &ReadyFile,
        batch: &str,
    ) -> Recorded {
        let item_ids = item.item_ids(&self.ids, batch).expect("ID");
        let source = plan.roots[item.root].source.as_deref();
        write_tx(&self.project.session, |tx| {
            record_content(
                tx,
                &ready.prepared,
                &ContentContext {
                    on_duplicate: DuplicatePolicy::Append,
                    source,
                    kind: ProvenanceKind::File {
                        batch_id: batch,
                        ordinal: item.ordinal,
                        origin: file_origin(item, ready, &item_ids.provenance_id),
                    },
                },
            )
        })
    }
}

fn ready(outcome: FileOutcome) -> ReadyFile {
    match outcome {
        FileOutcome::Ready(ready) => ready,
        other => panic!("期望 Ready，得到 {other:?}"),
    }
}

fn failed(outcome: FileOutcome) -> &'static str {
    match outcome {
        FileOutcome::Failed(code) => code,
        other => panic!("期望 Failed，得到 {other:?}"),
    }
}

fn skipped(outcome: FileOutcome) -> &'static str {
    match outcome {
        FileOutcome::Skipped(code) => code,
        other => panic!("期望 Skipped，得到 {other:?}"),
    }
}

/// 把文件当作单个导入根：返回计划与它唯一的条目。
fn file_item(path: &Path) -> (ImportPlan, WalkItem) {
    let plan = plan_for(&params(&[path]));
    let (mut items, _) = walk_all(&plan);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].decision, Decision::Read);
    (plan, items.remove(0))
}

/// 确定性的伪随机内容（不可压缩）。不同的种子给出不同的内容（长度相同时也不同）。
///
/// 种子先乘一个奇数常量再加常量（都是 u64 上的双射）作为 xorshift 的初始状态，所以不同种子的初始状态不同，
/// 产出的第一个 8 字节也不同。早先直接用 `seed | 1`，相邻的偶数与奇数种子（如 8 与 9）得到完全相同的内容，
/// 让“换成同样长度的另一份内容”的用例实际上没有换内容（2026-12-01 首次 CI 运行暴露）。
fn pseudo_random(len: usize, seed: u64) -> Vec<u8> {
    let mut state = seed
        .wrapping_mul(0x9e37_79b9_7f4a_7c15)
        .wrapping_add(0xd1b5_4a32_d192_ed03);
    if state == 0 {
        // xorshift 的状态不能为 0（只有一个种子会落到这里）。
        state = 1;
    }
    let mut out = Vec::with_capacity(len);
    while out.len() < len {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        out.extend_from_slice(&state.to_le_bytes());
    }
    out.truncate(len);
    out
}

fn sha(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn assert_send_sync<T: Send + Sync>() {}

// ---------- 编译期：共享状态可以跨线程 ----------

// REQ: ING-005
#[test]
fn ing_005_the_pieces_workers_share_are_send_and_sync() {
    assert_send_sync::<Vault>();
    assert_send_sync::<HmacIds>();
    assert_send_sync::<Db>();
    assert_send_sync::<FileShared>();
    assert_send_sync::<ImportPlan>();
    assert_send_sync::<InFlight>();
    assert_send_sync::<ReadGauge>();
}

// ---------- 内容身份 ----------

// REQ: ING-003
#[test]
fn ing_003_same_content_under_different_names_gets_one_document_and_a_decryptable_object() {
    let harness = Harness::new();
    let tree = Tree::new();
    let content = b"PLAINTEXT-MARKER-0123456789 fictional report body";
    let first_path = tree.write("secret-name.txt", content);
    let second_path = tree.write("sub/other-name.dat", content);

    let (plan_a, item_a) = file_item(&first_path);
    let (plan_b, item_b) = file_item(&second_path);
    let a = ready(harness.run(&plan_a, &item_a));
    let b = ready(harness.run(&plan_b, &item_b));

    // 与独立计算的结果一致：object_id = HMAC(id_key, SHA-256)，document_id = doc_ + 前 32 位十六进制。
    let digest = sha(content);
    let expected_object = harness.ids.object_id(&digest);
    assert_eq!(a.prepared.object_id, expected_object);
    assert_eq!(a.prepared.sha256, digest);
    let object_hex = hex(&expected_object.0);
    assert_eq!(a.prepared.document_id, format!("doc_{}", &object_hex[..32]));
    assert_eq!(
        a.prepared.document_id, b.prepared.document_id,
        "同内容不同名，同一个文档"
    );
    assert_eq!(a.size, content.len() as u64);

    // 对象可解密且等于原文；密文长度与公式一致。
    assert_eq!(&**harness.decrypt(&a), content.as_slice());
    assert_eq!(
        fs::metadata(harness.object_path(&a))
            .expect("对象文件")
            .len(),
        a.prepared.object.stored_size
    );
    assert_eq!(
        a.prepared.object.stored_size,
        stored_len_for(content.len() as u64)
    );
    assert!(a.prepared.object.written, "第一个写了对象");
    assert!(!b.prepared.object.written, "第二个沿用了第一个发布的对象");
    assert!(!b.prepared.object.repaired);

    // 目录与暂存里没有明文哈希、文件名与明文内容。
    let sha_hex = hex(&digest);
    let mut scanned = 0;
    for dir in ["objects", "staging"] {
        scan_tree(
            &harness.project.session.dir.join(dir),
            &mut |path, bytes| {
                scanned += 1;
                let shown = path.to_string_lossy().to_lowercase();
                assert!(!shown.contains(&sha_hex), "路径里有明文哈希：{shown}");
                assert!(!shown.contains("secret-name") && !shown.contains("other-name"));
                assert!(
                    !bytes
                        .windows(b"PLAINTEXT-MARKER".len())
                        .any(|window| window == b"PLAINTEXT-MARKER"),
                    "对象文件里有明文"
                );
                assert!(
                    !bytes.windows(32).any(|window| window == digest),
                    "对象文件里有明文哈希"
                );
            },
        );
    }
    assert!(scanned >= 1, "至少扫描到一个对象文件");

    // 不同项目（不同的项目 ID 密钥）得到不同的 ID。
    let other_id = harness.project.create_project("另一家公司", "另一个项目");
    let other_session = harness.project.session_of(&other_id);
    let other_ids = ids_of(&other_session);
    assert_ne!(other_ids.object_id(&digest), expected_object);
}

fn scan_tree(dir: &Path, visit: &mut dyn FnMut(&Path, &[u8])) {
    for entry in fs::read_dir(dir).expect("读目录") {
        let path = entry.expect("条目").path();
        if path.is_dir() {
            scan_tree(&path, visit);
        } else {
            let bytes = fs::read(&path).expect("读对象文件");
            visit(&path, &bytes);
        }
    }
}

// REQ: ING-003
#[test]
fn ing_003_an_empty_file_becomes_an_empty_object() {
    let harness = Harness::new();
    let tree = Tree::new();
    let path = tree.write("empty.txt", b"");
    let (plan, item) = file_item(&path);
    let ready = ready(harness.run(&plan, &item));
    assert_eq!(ready.size, 0);
    assert_eq!(ready.prepared.sha256, sha(b""));
    assert_eq!(ready.prepared.object.stored_size, stored_len_for(0));
    assert!(harness.decrypt(&ready).is_empty());
    assert_eq!(
        harness
            .vault
            .verify(&ready.prepared.object_id)
            .expect("校验"),
        0
    );
}

// REQ: ING-003
#[test]
fn ing_003_the_two_reading_paths_on_both_sides_of_the_inline_threshold_agree() {
    // 4 MiB 减 1 与 4 MiB 走“读一遍”的快路径，4 MiB 加 1 走两遍路径；产物必须与内存里直接准备的结果逐项相同
    // （同一个项目、同一把密钥：对象 ID、密文长度、文档 ID 都应当一样）。
    let harness = Harness::new();
    let tree = Tree::new();
    for (offset, label) in [(-1_i64, "减 1"), (0, "等于"), (1, "加 1")] {
        let len = usize::try_from(i64::try_from(INLINE_MAX).expect("常量") + offset).expect("长度");
        let content = pseudo_random(len, 0x9e37_79b9_7f4a_7c15 ^ len as u64);
        let path = tree.write(&format!("data-{len}.bin"), &content);
        let (plan, item) = file_item(&path);
        let ready = ready(harness.run(&plan, &item));
        assert!(ready.prepared.object.written, "{label}：新内容写了对象");

        let digest = sha(&content);
        let object_id = harness.ids.object_id(&digest);
        assert_eq!(ready.prepared.object_id, object_id, "{label}：对象 ID");
        assert_eq!(ready.prepared.sha256, digest, "{label}：哈希");
        assert_eq!(ready.size, len as u64, "{label}：长度");
        assert_eq!(
            ready.prepared.document_id,
            format!("doc_{}", &hex(&object_id.0)[..32]),
            "{label}：文档 ID"
        );
        assert_eq!(
            *harness.decrypt(&ready),
            content,
            "{label}：解密后与原文逐字节相同"
        );
        assert_eq!(
            fs::metadata(harness.object_path(&ready))
                .expect("对象文件")
                .len(),
            stored_len_for(len as u64),
            "{label}：密文长度"
        );

        // 两遍路径（`store_stream`）与内存路径（笔记用的 `prepare_bytes_with`，`store_bytes`）对同一内容：库里没有行而
        // 盘上有对象，完整校验通过后沿用，得到同一个对象 ID、同一个文档 ID、同样的密文长度。
        // 快路径本来就走 `store_bytes`，与内存路径是同一段代码，不再重复这个昂贵的比较。
        if offset != 1 {
            continue;
        }
        let prepared = prepare_bytes_with(harness.db(), &harness.vault, &harness.ids, &content)
            .expect("内存路径");
        assert_eq!(prepared.object_id, ready.prepared.object_id, "{label}");
        assert_eq!(prepared.document_id, ready.prepared.document_id, "{label}");
        assert_eq!(prepared.sha256, ready.prepared.sha256, "{label}");
        assert_eq!(prepared.size, ready.prepared.size, "{label}");
        assert_eq!(
            prepared.object.stored_size, ready.prepared.object.stored_size,
            "{label}"
        );
        assert!(!prepared.object.written, "{label}：沿用了文件路径写的对象");
    }
}

// ---------- 判重与复用、自愈 ----------

// REQ: ING-005
#[test]
fn ing_005_an_object_already_in_the_database_is_reused_and_a_missing_or_damaged_one_is_repaired() {
    let harness = Harness::new();
    let tree = Tree::new();
    let content = pseudo_random(5000, 1);
    let path = tree.write("a.bin", &content);
    let (plan, item) = file_item(&path);

    let first = ready(harness.run(&plan, &item));
    assert!(first.prepared.object.written);
    let recorded = harness.commit(&plan, &item, &first, "batch-one");
    assert!(recorded.new_document);

    // 库里有行，对象健康：沿用，不写。
    let again = ready(harness.run_fresh(&plan, &item));
    assert!(!again.prepared.object.written && !again.prepared.object.repaired);
    assert_eq!(again.prepared.object_id, first.prepared.object_id);
    assert_eq!(
        again.prepared.object.stored_size,
        first.prepared.object.stored_size
    );

    // 库里有行，对象丢了：重写并计 repaired。
    fs::remove_file(harness.object_path(&first)).expect("删对象");
    let repaired = ready(harness.run_fresh(&plan, &item));
    assert!(repaired.prepared.object.written && repaired.prepared.object.repaired);
    assert_eq!(*harness.decrypt(&repaired), content);

    // 库里有行，对象被截断：便宜的检查发现，重写并计 repaired。
    let object = harness.object_path(&first);
    let original = fs::read(&object).expect("读对象");
    fs::write(&object, &original[..10]).expect("截断");
    let repaired = ready(harness.run_fresh(&plan, &item));
    assert!(repaired.prepared.object.written && repaired.prepared.object.repaired);
    assert_eq!(*harness.decrypt(&repaired), content);
    assert_eq!(
        harness
            .vault
            .verify(&first.prepared.object_id)
            .expect("校验"),
        content.len() as u64
    );
}

// REQ: ING-005
#[test]
fn ing_005_an_orphan_object_is_verified_in_full_before_it_is_reused() {
    let harness = Harness::new();
    let tree = Tree::new();
    let content = pseudo_random(200_000, 2);
    let path = tree.write("orphan.bin", &content);
    let (plan, item) = file_item(&path);

    // 写了对象但库里没有行（崩溃遗留的孤儿）：完整校验通过，沿用。
    let first = ready(harness.run(&plan, &item));
    assert!(first.prepared.object.written);
    let reused = ready(harness.run_fresh(&plan, &item));
    assert!(!reused.prepared.object.written && !reused.prepared.object.repaired);

    // 孤儿被改过一个字节（长度不变，便宜的检查发现不了）：完整校验失败，重写并计 repaired。
    let object = harness.object_path(&first);
    let mut bytes = fs::read(&object).expect("读对象");
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0xFF;
    fs::write(&object, &bytes).expect("改对象");
    let replaced = ready(harness.run_fresh(&plan, &item));
    assert!(replaced.prepared.object.written && replaced.prepared.object.repaired);
    assert_eq!(*harness.decrypt(&replaced), content);
    assert_eq!(
        harness
            .vault
            .verify(&first.prepared.object_id)
            .expect("校验"),
        content.len() as u64
    );
}

// REQ: ING-005
#[test]
fn ing_005_a_second_file_with_the_same_content_is_recorded_as_a_duplicate_without_a_new_parse_task()
{
    use crate::infra::jobs::{self, JobKind};
    let harness = Harness::new();
    let tree = Tree::new();
    tree.write("one.txt", b"identical content");
    tree.write("two.txt", b"identical content");
    let plan = plan_for(&recursive(tree.plain()));
    let (items, _) = walk_all(&plan);
    let first = ready(harness.run(&plan, &items[0]));
    let second = ready(harness.run(&plan, &items[1]));
    assert!(
        harness
            .commit(&plan, &items[0], &first, "batch-dup")
            .new_document
    );
    let recorded = harness.commit(&plan, &items[1], &second, "batch-dup");
    assert!(!recorded.new_document);
    let info = recorded.duplicate_of.expect("带首次出处");
    assert_eq!(info.first_file_name.as_deref(), Some("one.txt"));
    let tasks = harness
        .db()
        .read(|view| jobs::count(view, JobKind::Parse))
        .expect("任务数");
    assert_eq!(tasks, 1, "重复内容不入队");
}

// REQ: ING-005
#[test]
fn ing_005_workers_racing_on_identical_content_write_the_object_once() {
    let harness = Harness::new();
    let tree = Tree::new();
    let content = pseudo_random(300_000, 3);
    for index in 0..8 {
        tree.write(&format!("copy-{index}.bin"), &content);
    }
    let plan = plan_for(&recursive(tree.plain()));
    let (items, _) = walk_all(&plan);
    assert_eq!(items.len(), 8);
    let outcomes: Vec<FileOutcome> = std::thread::scope(|scope| {
        let handles: Vec<_> = items
            .iter()
            .map(|item| scope.spawn(|| harness.run(&plan, item)))
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("工作线程"))
            .collect()
    });
    let readies: Vec<ReadyFile> = outcomes.into_iter().map(ready).collect();
    let written = readies
        .iter()
        .filter(|ready| ready.prepared.object.written)
        .count();
    assert_eq!(written, 1, "只有先到者写了对象，其余的等它发布后沿用");
    let ids: BTreeSet<_> = readies
        .iter()
        .map(|ready| ready.prepared.document_id.clone())
        .collect();
    assert_eq!(ids.len(), 1);
    assert_eq!(
        harness.shared.inflight.busy_count(),
        0,
        "没有遗留的在途登记"
    );
    assert_eq!(
        harness
            .vault
            .verify(&readies[0].prepared.object_id)
            .expect("校验"),
        content.len() as u64
    );
}

// REQ: ING-005
#[test]
fn ing_005_in_flight_waiters_get_the_published_result_or_take_over_when_the_owner_fails() {
    let flight = InFlight::default();
    let id = ObjectId([7; 32]);
    let state = ObjectState {
        stored_size: 123,
        key_id: crate::infra::crypto::object::KeyId([1; 8]),
        written: true,
        repaired: true,
    };

    // 先到者发布：之后的人直接得到结果，且 written 与 repaired 被归零（不重复计数）。
    let Claim::Owner(ticket) = flight.claim(&id) else {
        panic!("第一个应当是负责人");
    };
    ticket.publish(state);
    match flight.claim(&id) {
        Claim::Published(shared) => {
            assert_eq!(shared.stored_size, 123);
            assert!(!shared.written && !shared.repaired);
        }
        Claim::Owner(_) => panic!("已经发布，不应再成为负责人"),
    }
    assert_eq!(flight.busy_count(), 0);

    // 先到者失败（丢弃票据）：等待者被唤醒并接手。
    let other = ObjectId([8; 32]);
    let flight = InFlight::default();
    let owner_ticket = match flight.claim(&other) {
        Claim::Owner(ticket) => ticket,
        Claim::Published(_) => panic!("没有人发布过"),
    };
    let took_over = std::thread::scope(|scope| {
        let waiter = scope.spawn(|| matches!(flight.claim(&other), Claim::Owner(_)));
        std::thread::sleep(Duration::from_millis(50));
        drop(owner_ticket);
        waiter.join().expect("等待线程")
    });
    assert!(took_over, "负责人失败后，等待者接手");
}

// ---------- 写前可用空间预检 ----------

// REQ: ING-001
#[test]
fn ing_001_insufficient_space_is_a_failed_item_and_writes_nothing() {
    let free = Arc::new(AtomicU64::new(1024 * 1024));
    let probe_free = Arc::clone(&free);
    let guard = SpaceGuard::with_probe(
        PathBuf::from("ignored"),
        Box::new(move |_| Ok(probe_free.load(Ordering::SeqCst))),
    );
    let harness = Harness::with_space(guard);
    let tree = Tree::new();
    let content = b"small file";
    let path = tree.write("small.txt", content);
    let (plan, item) = file_item(&path);

    // 可用空间不足一个保留量：失败，不写对象，预留已释放。
    let code = failed(harness.run(&plan, &item));
    assert_eq!(code, reason::INSUFFICIENT_SPACE);
    assert_eq!(harness.shared.space.in_flight_bytes(), 0);
    let object_id = harness.ids.object_id(&sha(content));
    assert!(matches!(
        harness.vault.verify(&object_id),
        Err(VaultError::Missing)
    ));

    // 边界：刚好够（密文长度加保留量）可以，差一个字节不行。
    let need = stored_len_for(content.len() as u64);
    free.store(need + SPACE_RESERVE - 1, Ordering::SeqCst);
    assert_eq!(
        failed(harness.run(&plan, &item)),
        reason::INSUFFICIENT_SPACE
    );
    free.store(need + SPACE_RESERVE, Ordering::SeqCst);
    let ready = ready(harness.run(&plan, &item));
    assert!(ready.prepared.object.written);
    assert_eq!(harness.shared.space.in_flight_bytes(), 0);
}

// REQ: ING-001
#[test]
fn ing_001_the_space_guard_counts_bytes_already_in_flight_and_probe_errors_do_not_block() {
    let guard = SpaceGuard::with_probe(
        PathBuf::from("ignored"),
        Box::new(|_| Ok(SPACE_RESERVE + 150)),
    );
    let first = guard.reserve(100).expect("100 + 保留量 <= 可用");
    assert_eq!(guard.in_flight_bytes(), 100);
    assert!(guard.reserve(100).is_none(), "在途的 100 字节也要算");
    assert_eq!(guard.in_flight_bytes(), 100, "被拒绝的预留已经撤销");
    drop(first);
    assert_eq!(guard.in_flight_bytes(), 0);
    assert!(guard.reserve(100).is_some());

    let broken = SpaceGuard::with_probe(
        PathBuf::from("ignored"),
        Box::new(|_| Err(io::Error::other("查询失败"))),
    );
    assert!(
        broken.reserve(u64::MAX / 2).is_some(),
        "查不到可用空间时没有依据拒绝"
    );
}

// ---------- source_changed ----------

fn append(path: &Path, extra: &[u8]) {
    use std::io::Write;
    let mut file = fs::OpenOptions::new()
        .append(true)
        .open(path)
        .expect("追加打开");
    file.write_all(extra).expect("追加写");
}

fn staging_is_empty(harness: &Harness) -> bool {
    fs::read_dir(harness.project.session.dir.join("staging"))
        .expect("读暂存目录")
        .next()
        .is_none()
}

// REQ: ING-012
#[test]
fn ing_012_second_pass_append_gives_source_changed() {
    let harness = Harness::new();
    let tree = Tree::new();
    let content = pseudo_random(INLINE_MAX + 1000, 4);
    let path = tree.write("growing.bin", &content);
    let (plan, item) = file_item(&path);
    let object_id = harness.ids.object_id(&sha(&content));

    // 第一遍读完、第二遍打开之前追加：重新打开后比较长度，发现变了。
    let hook = |stage: Stage, source: &Path| {
        if stage == Stage::BetweenPasses {
            append(source, b"appended between the passes");
        }
    };
    assert_eq!(
        failed(harness.run_hooked(&plan, &item, &hook)),
        reason::SOURCE_CHANGED
    );
    assert!(
        matches!(harness.vault.verify(&object_id), Err(VaultError::Missing)),
        "没有对象被发布"
    );
    assert!(staging_is_empty(&harness), "暂存文件已清除");
    assert_eq!(harness.shared.inflight.busy_count(), 0);
    assert_eq!(harness.shared.space.in_flight_bytes(), 0);
}

// REQ: ING-012
#[test]
fn ing_012_second_pass_append_after_the_recheck_is_caught_by_the_object_store() {
    let harness = Harness::new();
    let tree = Tree::new();
    let content = pseudo_random(INLINE_MAX + 5000, 5);
    let path = tree.write("late-growth.bin", &content);
    let (plan, item) = file_item(&path);
    let object_id = harness.ids.object_id(&sha(&content));

    // 长度与修改时间的复核通过之后才追加：对象存储读到比第一遍多的字节，哈希与长度不符。
    let hook = |stage: Stage, source: &Path| {
        if stage == Stage::AfterRecheck {
            append(source, b"x");
        }
    };
    assert_eq!(
        failed(harness.run_hooked(&plan, &item, &hook)),
        reason::SOURCE_CHANGED
    );
    assert!(matches!(
        harness.vault.verify(&object_id),
        Err(VaultError::Missing)
    ));
    assert!(staging_is_empty(&harness));

    // 同一个文件改回原样后重试：成功（续导会这样重试 source_changed 的条目）。
    fs::write(&path, &content).expect("改回原样");
    let (plan, item) = file_item(&path);
    let ready = ready(harness.run(&plan, &item));
    assert_eq!(*harness.decrypt(&ready), content);
}

// REQ: ING-012
#[test]
fn ing_012_a_file_that_grows_or_shrinks_between_open_and_read_is_source_changed_on_the_fast_path() {
    let harness = Harness::new();
    let tree = Tree::new();
    let path = tree.write("changing.txt", &pseudo_random(1000, 6));
    let (plan, item) = file_item(&path);

    let grow = |stage: Stage, source: &Path| {
        if stage == Stage::AfterOpen {
            append(source, b"more");
        }
    };
    assert_eq!(
        failed(harness.run_hooked(&plan, &item, &grow)),
        reason::SOURCE_CHANGED
    );

    let path = tree.write("shrinking.txt", &pseudo_random(1000, 7));
    let (plan, item) = file_item(&path);
    let shrink = |stage: Stage, source: &Path| {
        if stage == Stage::AfterOpen {
            fs::write(source, b"short").expect("截短");
        }
    };
    assert_eq!(
        failed(harness.run_hooked(&plan, &item, &shrink)),
        reason::SOURCE_CHANGED
    );
    assert_eq!(harness.shared.inflight.busy_count(), 0);
}

// REQ: ING-012
#[test]
fn ing_012_a_file_replaced_by_another_of_the_same_size_after_the_first_pass_is_source_changed() {
    // 两种情形：修改时间随写入改变（第二遍打开后的复核就能发现），以及把修改时间改回原值（复核放行，
    // 只能靠对象存储重算哈希发现）。后一种确定性地走到对象存储的哈希比对，不依赖文件系统时间戳的粒度。
    for restore_mtime in [false, true] {
        let harness = Harness::new();
        let tree = Tree::new();
        let first = pseudo_random(INLINE_MAX + 100, 8);
        let second = pseudo_random(INLINE_MAX + 100, 9);
        assert_eq!(first.len(), second.len());
        assert_ne!(
            sha(&first),
            sha(&second),
            "前提：两份内容长度相同、内容不同"
        );
        let path = tree.write("swapped.bin", &first);
        let (plan, item) = file_item(&path);
        let object_id = harness.ids.object_id(&sha(&first));
        let rechecked = AtomicBool::new(false);
        let hook = |stage: Stage, source: &Path| {
            if stage == Stage::AfterRecheck {
                rechecked.store(true, Ordering::SeqCst);
            }
            if stage == Stage::BetweenPasses {
                let modified = fs::metadata(source)
                    .and_then(|meta| meta.modified())
                    .expect("修改时间");
                fs::write(source, &second).expect("换内容");
                if restore_mtime {
                    fs::OpenOptions::new()
                        .write(true)
                        .open(source)
                        .and_then(|file| file.set_modified(modified))
                        .expect("把修改时间改回原值");
                    let now = fs::metadata(source)
                        .and_then(|meta| meta.modified())
                        .expect("修改时间");
                    assert_eq!(now, modified, "修改时间已改回原值");
                }
            }
        };
        assert_eq!(
            failed(harness.run_hooked(&plan, &item, &hook)),
            reason::SOURCE_CHANGED,
            "restore_mtime = {restore_mtime}"
        );
        if restore_mtime {
            // 长度、修改时间、文件标识都没变：复核放行，失败只能来自对象存储的哈希比对。
            assert!(
                rechecked.load(Ordering::SeqCst),
                "复核应放行，由对象存储发现"
            );
        }
        assert!(matches!(
            harness.vault.verify(&object_id),
            Err(VaultError::Missing)
        ));
        assert!(staging_is_empty(&harness));
        assert_eq!(harness.shared.inflight.busy_count(), 0);
        assert_eq!(harness.shared.space.in_flight_bytes(), 0);
    }
}

// REQ: ING-012
#[test]
fn ing_012_test_contents_from_different_seeds_differ_even_at_the_same_length() {
    // 回归：早先的生成器把种子 8 与 9（以及任何只差最低位的一对）映射成同一份内容。
    // 长度不少于 8 字节时，不同种子的前 8 字节必然不同（初始状态与 xorshift 的一步都是双射；
    // 唯一的例外是初始状态恰为 0、被改成 1 的那一个种子，不在这个范围里）。
    for len in [8, 1000, 300_000] {
        let digests: BTreeSet<[u8; 32]> =
            (0..64).map(|seed| sha(&pseudo_random(len, seed))).collect();
        assert_eq!(digests.len(), 64, "len = {len}");
    }
    assert_eq!(pseudo_random(1000, 8), pseudo_random(1000, 8), "确定性");
}

// ---------- 错误分类 ----------

// REQ: ING-001
#[test]
fn ing_001_io_errors_map_to_reason_codes_by_kind_and_os_code_only() {
    use io::ErrorKind::{NotFound, Other, PermissionDenied, StorageFull};
    assert_eq!(io_reason(NotFound, None), reason::NOT_FOUND);
    assert_eq!(
        io_reason(PermissionDenied, Some(5)),
        reason::PERMISSION_DENIED
    );
    assert_eq!(
        io_reason(io::ErrorKind::InvalidFilename, None),
        reason::INVALID_NAME
    );
    assert_eq!(io_reason(StorageFull, None), reason::INSUFFICIENT_SPACE);
    assert_eq!(
        io_reason(io::ErrorKind::QuotaExceeded, None),
        reason::INSUFFICIENT_SPACE
    );
    assert_eq!(io_reason(Other, None), reason::IO_ERROR);
    assert_eq!(
        io_reason(io::ErrorKind::UnexpectedEof, None),
        reason::IO_ERROR
    );
    let sharing = if cfg!(windows) {
        reason::LOCKED
    } else {
        reason::IO_ERROR
    };
    assert_eq!(
        io_reason(Other, Some(32)),
        sharing,
        "Windows 的共享冲突是 locked"
    );
    assert_eq!(io_reason(Other, Some(33)), sharing);
}

// REQ: ING-001
#[test]
fn ing_001_vault_and_open_errors_map_to_fatal_failed_or_skipped_outcomes() {
    let fatal = |error| matches!(vault_outcome(error), FileOutcome::Fatal(_));
    assert!(fatal(VaultError::StorageFull));
    assert!(fatal(VaultError::ProjectGone));
    assert!(fatal(VaultError::Integrity));
    assert_eq!(
        failed(vault_outcome(VaultError::SourceChanged)),
        reason::SOURCE_CHANGED
    );
    assert_eq!(
        failed(vault_outcome(VaultError::SourceRead {
            kind: io::ErrorKind::PermissionDenied,
            os_code: Some(5),
        })),
        reason::PERMISSION_DENIED
    );
    let locked = if cfg!(windows) {
        reason::LOCKED
    } else {
        reason::IO_ERROR
    };
    assert_eq!(
        failed(vault_outcome(VaultError::SourceRead {
            kind: io::ErrorKind::Other,
            os_code: Some(32),
        })),
        locked
    );
    // 对象文件被别的程序占用：条目级失败 locked（不是损坏，也不计入对象存储连续失败）
    assert_eq!(failed(vault_outcome(VaultError::Locked)), reason::LOCKED);
    for other in [VaultError::Missing, VaultError::TooLarge] {
        assert_eq!(failed(vault_outcome(other)), reason::IO_ERROR);
    }
    // 对象存储自己的读写失败是单独的一类：对用户是 failed(io_error)，但参与“连续失败升级为致命”的计数
    let store_io = VaultError::Io {
        kind: io::ErrorKind::PermissionDenied,
        os_code: None,
    };
    assert!(matches!(
        vault_outcome(store_io),
        FileOutcome::StoreFailed(VaultError::Io { .. })
    ));
    // 打开错误
    assert_eq!(
        failed(open_outcome(OpenError::Io(io::Error::from(
            io::ErrorKind::NotFound
        )))),
        reason::NOT_FOUND
    );
    assert_eq!(
        failed(open_outcome(OpenError::PathChanged)),
        reason::PATH_CHANGED
    );
    assert_eq!(
        failed(open_outcome(OpenError::NotRegular(
            clairmap_platform::source::EntryKind::Dir
        ))),
        reason::PATH_CHANGED
    );
    assert_eq!(
        skipped(open_outcome(OpenError::CloudPlaceholder)),
        reason::CLOUD_PLACEHOLDER
    );
}

// REQ: ING-001
#[test]
fn ing_001_a_file_deleted_after_enumeration_is_failed_not_found() {
    let harness = Harness::new();
    let tree = Tree::new();
    let path = tree.write("gone.txt", b"x");
    let (plan, item) = file_item(&path);
    fs::remove_file(&path).expect("删除");
    assert_eq!(failed(harness.run(&plan, &item)), reason::NOT_FOUND);
    assert_eq!(harness.shared.inflight.busy_count(), 0);
}

// REQ: ING-002
#[test]
fn ing_002_a_file_replaced_by_a_directory_after_enumeration_is_failed_path_changed() {
    let harness = Harness::new();
    let tree = Tree::new();
    tree.write("d/x.txt", b"x");
    let plan = plan_for(&recursive(tree.plain()));
    let (items, _) = walk_all(&plan);
    fs::remove_file(tree.join("d/x.txt")).expect("删除");
    fs::create_dir(tree.join("d/x.txt")).expect("换成目录");
    assert_eq!(failed(harness.run(&plan, &items[0])), reason::PATH_CHANGED);
}

// REQ: ING-002
#[test]
fn ing_002_a_directory_swapped_for_a_link_after_enumeration_is_failed_path_changed() {
    let harness = Harness::new();
    let tree = Tree::new();
    tree.write("sub/x.txt", b"original");
    let outside = Tree::new();
    outside.write("x.txt", b"outside secret");
    let plan = plan_for(&recursive(tree.plain()));
    let (items, _) = walk_all(&plan);
    assert_eq!(items.len(), 1);
    fs::remove_dir_all(tree.join("sub")).expect("删目录");
    if !make_dir_link(&tree.join("sub"), outside.root()) {
        return skip("建不了目录链接");
    }
    let code = failed(harness.run(&plan, &items[0]));
    assert_eq!(
        code,
        reason::PATH_CHANGED,
        "中间目录被换成链接：打开后复核最终路径发现"
    );
    // 外面的内容没有进入对象存储。
    let object_id = harness.ids.object_id(&sha(b"outside secret"));
    assert!(matches!(
        harness.vault.verify(&object_id),
        Err(VaultError::Missing)
    ));
}

// REQ: ING-001
#[cfg(windows)]
#[test]
fn ing_001_an_exclusively_locked_file_is_failed_locked() {
    use std::os::windows::fs::OpenOptionsExt;
    let harness = Harness::new();
    let tree = Tree::new();
    let path = tree.write("busy.docx", b"being edited");
    let (plan, item) = file_item(&path);
    // 独占打开（不共享读写）：别的程序（Word、杀毒软件）占着文件时的样子。
    let _held = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .open(&path)
        .expect("独占打开");
    assert_eq!(failed(harness.run(&plan, &item)), reason::LOCKED);
}

// REQ: ING-001
#[cfg(not(windows))]
#[test]
fn ing_001_an_exclusively_locked_file_is_failed_locked() {
    skip("共享冲突只有 Windows 才有；Unix 的建议性锁不阻止读取");
}

// REQ: ING-002
#[cfg(windows)]
#[test]
fn ing_002_a_file_that_became_a_cloud_placeholder_after_enumeration_is_skipped_unopened() {
    let harness = Harness::new();
    let tree = Tree::new();
    let path = tree.write("late-offline.txt", b"cloud");
    let (plan, item) = file_item(&path);
    let plain = super::fixture::plain_path(&path);
    let set = std::process::Command::new("attrib")
        .arg("+o")
        .arg(&plain)
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false);
    if !set {
        return skip("attrib +o 不可用");
    }
    let outcome = harness.run(&plan, &item);
    let _ = std::process::Command::new("attrib")
        .arg("-o")
        .arg(&plain)
        .output();
    assert_eq!(skipped(outcome), reason::CLOUD_PLACEHOLDER);
}

// REQ: ING-002
#[cfg(not(windows))]
#[test]
fn ing_002_a_file_that_became_a_cloud_placeholder_after_enumeration_is_skipped_unopened() {
    skip("云占位只有 Windows 才有");
}

// REQ: ING-011
#[test]
fn ing_011_a_file_that_grew_past_the_size_limit_after_enumeration_is_skipped_too_large() {
    let harness = Harness::new();
    let tree = Tree::new();
    let path = tree.write("limit.bin", &[1u8; 50]);
    let mut request = params(&[path.as_path()]);
    request.max_size = Some("100".to_string());
    let plan = plan_for(&request);
    let (items, _) = walk_all(&plan);
    assert_eq!(items[0].decision, Decision::Read);
    fs::write(&path, [2u8; 500]).expect("变大");
    assert_eq!(skipped(harness.run(&plan, &items[0])), reason::TOO_LARGE);
    let object_id = harness.ids.object_id(&sha(&[2u8; 500]));
    assert!(
        matches!(harness.vault.verify(&object_id), Err(VaultError::Missing)),
        "没有读取内容"
    );
}

// ---------- 自身数据 ----------

// REQ: ING-002
#[test]
fn ing_002_a_hard_link_copy_of_a_key_file_is_skipped_as_own_data_without_being_read() {
    let harness = Harness::new();
    let env = &harness.project.env;
    let tree = Tree::new();
    let copy = tree.join("looks-harmless.txt");
    if fs::hard_link(env.master_key_path(), &copy).is_err() {
        return skip("建不了硬链接");
    }
    tree.write("ordinary.txt", b"ordinary");
    let protected = ProtectedSet::discover(&env.data_dir(), &env.key_dir());
    let plan = plan_with(
        &recursive(tree.plain()),
        &ImportConfig::default(),
        protected,
    );
    let (items, _) = walk_all(&plan);
    assert_eq!(items.len(), 2);
    let master = fs::read(env.master_key_path()).expect("读主密钥");
    let master_object = harness.ids.object_id(&sha(&master));
    for item in &items {
        let outcome = harness.run(&plan, item);
        if item.shown.name == "looks-harmless.txt" {
            assert_eq!(skipped(outcome), reason::OWN_DATA);
        } else {
            assert!(matches!(outcome, FileOutcome::Ready(_)));
        }
    }
    assert!(
        matches!(
            harness.vault.verify(&master_object),
            Err(VaultError::Missing)
        ),
        "主密钥的内容没有进入对象存储"
    );
}

// ---------- 源文件不被改动（ING-007） ----------

// REQ: ING-007
#[test]
fn ing_007_reading_leaves_the_source_content_and_modified_time_unchanged_and_works_on_read_only_files()
 {
    let harness = Harness::new();
    let tree = Tree::new();
    let content = pseudo_random(9000, 10);
    let path = tree.write("evidence.bin", &content);
    let mut permissions = fs::metadata(&path).expect("元数据").permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&path, permissions).expect("设只读");
    let before = fs::metadata(&path).expect("元数据");
    let (plan, item) = file_item(&path);
    let ready = ready(harness.run(&plan, &item));
    let after = fs::metadata(&path).expect("元数据");
    assert_eq!(fs::read(&path).expect("读源文件"), content, "内容不变");
    assert_eq!(
        before.modified().expect("修改时间"),
        after.modified().expect("修改时间"),
        "修改时间不变"
    );
    assert_eq!(before.len(), after.len());
    assert!(after.permissions().readonly(), "没有改权限");
    if cfg!(target_os = "linux") {
        // Linux 用 O_NOATIME 打开（文件属于当前用户），访问时间不变；Windows 与 macOS 做不到只读权限且不更新访问时间，
        // 验收记录里写明（设计 14 节）。
        assert_eq!(
            before.accessed().expect("访问时间"),
            after.accessed().expect("访问时间"),
            "访问时间不变"
        );
    }
    assert_eq!(
        ready.meta.modified_ms,
        item_modified_ms(&before),
        "出处里的修改时间与源文件一致"
    );
    // 恢复可写，便于清理。
    #[allow(clippy::permissions_set_readonly_false)]
    {
        let mut writable = after.permissions();
        writable.set_readonly(false);
        let _ = fs::set_permissions(&path, writable);
    }
}

fn item_modified_ms(meta: &fs::Metadata) -> Option<i64> {
    let since = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    i64::try_from(since.as_millis()).ok()
}

// ---------- Zone.Identifier（ING-008） ----------

// REQ: ING-008
#[cfg(windows)]
#[test]
fn ing_008_zone_identifier_raw_bytes_are_kept_up_to_4096_and_a_malformed_stream_parses_to_nothing()
{
    let harness = Harness::new();
    let tree = Tree::new();
    let path = tree.write("download.bin", b"payload");
    let mut stream = path.clone().into_os_string();
    stream.push(":Zone.Identifier");
    // 畸形（含 ESC 与非 UTF-8 字节）且超长：原始字节原样保存前 4096 字节；解析整体忽略（解码失败），三项留空。
    let mut raw: Vec<u8> =
        b"[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=https://example.invalid/a?token=SECRET\r\n\x1b[31m\xff\xfe".to_vec();
    raw.extend(std::iter::repeat_n(b'x', 6000));
    if fs::write(&stream, &raw).is_err() {
        return skip("非 NTFS 卷，没有备用数据流");
    }
    let (plan, item) = file_item(&path);
    let damaged = ready(harness.run(&plan, &item));
    let zone = damaged.zone_raw.as_ref().expect("读到了数据流");
    assert_eq!(
        &***zone,
        &raw[..clairmap_platform::source::ZONE_STREAM_MAX],
        "至多 4096 字节，逐字节原样"
    );
    assert!(damaged.zone.is_none(), "无效 UTF-8：整体忽略，没有解析结果");
    assert!(
        !format!("{damaged:?}").contains("SECRET"),
        "Debug 不输出数据流内容"
    );

    // 入库：zone_raw 原样存进出处；解析后的三项留空。
    harness.commit(&plan, &item, &damaged, "batch-zone");
    let item_ids = item.item_ids(&harness.ids, "batch-zone").expect("ID");
    let row = harness
        .db()
        .read(|view| store::find_provenance(view, &item_ids.provenance_id))
        .expect("查询")
        .expect("有出处");
    assert_eq!(row.zone_raw.as_deref(), Some(&raw[..4096]));
    assert!(row.origin_url.is_none() && row.referrer_url.is_none() && row.zone_id.is_none());

    // 格式正确的流：解析出三项，Debug 不输出 URL，原始字节照存。
    let good = tree.write("good.bin", b"good payload");
    let mut good_stream = good.clone().into_os_string();
    good_stream.push(":Zone.Identifier");
    let text = "[ZoneTransfer]\r\nZoneId=3\r\nReferrerUrl=https://example.test/page?sig=SECRET\r\nHostUrl=https://example.test/file.zip?token=SECRET\r\n";
    fs::write(&good_stream, text).expect("写数据流");
    let (plan, item) = file_item(&good);
    let parsed = ready(harness.run(&plan, &item));
    let meta = parsed.zone.as_ref().expect("解析出来源");
    assert_eq!(meta.zone_id, Some(3));
    assert_eq!(
        meta.origin_url.as_ref().map(|url| url.as_str()),
        Some("https://example.test/file.zip?token=SECRET")
    );
    assert_eq!(
        meta.referrer_url.as_ref().map(|url| url.as_str()),
        Some("https://example.test/page?sig=SECRET")
    );
    assert_eq!(
        parsed.zone_raw.as_ref().map(|raw| raw.as_slice()),
        Some(text.as_bytes())
    );
    let mut debug = format!("{parsed:?}");
    debug.push_str(&format!("{:?}", FileOutcome::Ready(parsed)));
    assert!(
        !debug.contains("SECRET") && !debug.contains("example.test"),
        "Debug 不输出 URL：{debug}"
    );

    // 没有数据流的文件：没有 zone_raw，也没有解析结果。
    let plain = tree.write("local.txt", b"made here");
    let (plan, item) = file_item(&plain);
    let unmarked = ready(harness.run(&plan, &item));
    assert!(unmarked.zone_raw.is_none() && unmarked.zone.is_none());
}

// REQ: ING-008
#[cfg(not(windows))]
#[test]
fn ing_008_zone_identifier_raw_bytes_are_kept_up_to_4096_and_a_malformed_stream_parses_to_nothing()
{
    let harness = Harness::new();
    let tree = Tree::new();
    let path = tree.write("download.bin", b"payload");
    let (plan, item) = file_item(&path);
    let ready = ready(harness.run(&plan, &item));
    assert!(
        ready.zone_raw.is_none() && ready.zone.is_none(),
        "只有 Windows 读 Zone.Identifier"
    );
}

// ---------- 路径兼容（ING-010） ----------

// REQ: ING-010
#[test]
fn ing_010_a_file_named_like_a_reserved_device_is_read_as_an_ordinary_file() {
    let harness = Harness::new();
    let tree = Tree::new();
    let mut names = vec!["CON", "NUL.txt"];
    if cfg!(windows) {
        names.push("trailing-dot.");
    }
    for name in &names {
        if fs::write(tree.join(name), format!("content of {name}")).is_err() {
            return skip("文件系统不接受这些名字");
        }
    }
    let plan = plan_for(&recursive(tree.plain()));
    let (items, _) = walk_all(&plan);
    assert_eq!(items.len(), names.len());
    for item in &items {
        let ready = ready(harness.run(&plan, item));
        let expected = format!("content of {}", item.shown.name);
        assert_eq!(&**harness.decrypt(&ready), expected.as_bytes());
    }
}

// REQ: ING-010
#[test]
fn ing_010_a_path_longer_than_the_legacy_limit_is_read() {
    let harness = Harness::new();
    let tree = Tree::new();
    let mut rel = String::new();
    let mut index = 0;
    while rel.len() < 300 {
        rel.push_str(&format!("层级-{index:02}-{}/", "d".repeat(30)));
        index += 1;
    }
    rel.push_str("deep.txt");
    tree.write(&rel, b"deep content");
    let plan = plan_for(&recursive(tree.plain()));
    let (items, _) = walk_all(&plan);
    assert_eq!(items.len(), 1);
    let ready = ready(harness.run(&plan, &items[0]));
    assert_eq!(&**harness.decrypt(&ready), b"deep content");
}

// ---------- 记录与出处 ----------

// REQ: ING-006
#[test]
fn ing_006_a_ready_file_is_recorded_with_provenance_that_matches_the_source() {
    let harness = Harness::new();
    let tree = Tree::new();
    let content = b"recorded content";
    tree.write("folder/note.txt", content);
    let mut request = recursive(tree.plain());
    request.source = Some("客户 IT 邮件".to_string());
    let plan = plan_for(&request);
    let (items, _) = walk_all(&plan);
    assert_eq!(items.len(), 1);
    let item = &items[0];
    let source_meta = fs::metadata(item.abs_path.as_path()).expect("元数据");

    let ready = ready(harness.run(&plan, item));
    let recorded = harness.commit(&plan, item, &ready, "batch-record");
    assert!(recorded.new_document);
    let item_ids = item.item_ids(&harness.ids, "batch-record").expect("ID");
    assert_eq!(
        recorded.provenance_id.as_deref(),
        Some(item_ids.provenance_id.as_str())
    );
    let row = harness
        .db()
        .read(|view| store::find_provenance(view, &item_ids.provenance_id))
        .expect("查询")
        .expect("有出处");
    assert_eq!(row.document_id, ready.prepared.document_id);
    assert_eq!(row.method, "folder");
    assert_eq!(row.ordinal, item.ordinal);
    assert_eq!(row.rel_path.as_deref(), Some("folder/note.txt"));
    assert_eq!(row.abs_path.as_deref(), Some(item.shown.abs.as_str()));
    assert_eq!(row.file_name.as_deref(), Some("note.txt"));
    assert_eq!(
        row.size,
        Some(content.len() as u64),
        "读取到的长度与源文件一致"
    );
    assert_eq!(row.size, Some(source_meta.len()));
    assert_eq!(row.file_modified_ms, item_modified_ms(&source_meta));
    assert_eq!(row.source.as_deref(), Some("客户 IT 邮件"));
    assert!(row.path_raw.is_none());
    assert!(row.zone_raw.is_none() || cfg!(windows));
}

// ---------- 心跳 ----------

// REQ: ING-004
#[test]
fn ing_004_the_read_gauge_counts_only_files_that_have_not_read_anything_for_a_while() {
    let gauge = ReadGauge::default();
    assert_eq!(gauge.stalled(Duration::ZERO), 0);
    let slot = gauge.begin(1);
    let other = gauge.begin(2);
    assert_eq!(
        gauge.stalled(Duration::from_secs(3600)),
        0,
        "刚开始读，不算卡住"
    );
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(gauge.stalled(Duration::from_millis(200)), 2);
    slot.touch();
    assert_eq!(
        gauge.stalled(Duration::from_millis(200)),
        1,
        "读到字节的那个重新计时"
    );
    drop(other);
    assert_eq!(gauge.stalled(Duration::from_millis(200)), 0, "读完的注销");
    drop(slot);
    assert_eq!(gauge.stalled(Duration::ZERO), 0);
}

// REQ: ING-004
#[test]
fn ing_004_processing_a_file_leaves_no_slot_behind() {
    let harness = Harness::new();
    let tree = Tree::new();
    let path = tree.write("a.bin", &pseudo_random(INLINE_MAX + 10, 11));
    let (plan, item) = file_item(&path);
    let _ = ready(harness.run(&plan, &item));
    assert_eq!(
        harness.shared.gauge.stalled(Duration::ZERO),
        0,
        "处理完的文件不再占槽位"
    );
}

// ---------- 日志与调试输出 ----------

// REQ: LOG-004
#[test]
fn log_004_outcomes_and_errors_never_carry_names_or_paths() {
    let harness = Harness::new();
    let tree = Tree::new();
    let path = tree.write("SECRET-NAME.txt", b"x");
    let (plan, item) = file_item(&path);
    let outcomes = vec![harness.run(&plan, &item), {
        fs::remove_file(&path).expect("删除");
        harness.run_fresh(&plan, &item)
    }];
    for outcome in outcomes {
        let text = format!("{outcome:?}");
        assert!(!text.contains("SECRET"), "{text}");
    }
    for error in [
        OpenError::PathChanged,
        OpenError::CloudPlaceholder,
        OpenError::NotRegular(clairmap_platform::source::EntryKind::Dir),
    ] {
        assert!(!error.to_string().contains("SECRET"));
    }
}
