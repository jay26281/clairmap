//! 故障注入（设计 6.8 的崩溃点表 F1–F12）：ING-012、NFR-005。
//!
//! 每个注入点之后：重新打开项目库（启动恢复补记 `failure(interrupted)`），重跑同一个请求续导，然后检查
//! 一致性（`consistency(Deep)`）与五条不变量（[`assert_invariants`]），并与“一次跑完”的基线比较：
//! 文档集合、条目、出处集合、各状态总数、解析任务数与对象事实都应当一致。
//!
//! “进程被杀”用 `OpHandle::simulate_crash` 加重新打开库来模拟（流水线收到 [`Effect::Crash`] 时不提交正在攒的一组、
//! 不记任何事件、释放长操作的锁，登记原样留下）；“掉电”是数据库已提交而最近一组的对象文件丢了；
//! 非崩溃的致命错误（磁盘写满）走正常的中止路径。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Mutex, mpsc};
use std::thread;
use std::time::{Duration, SystemTime};

use clairmap_contracts::audit::{AuditAction, Via};
use clairmap_contracts::ingest::{BatchListParams, codes};

use super::fixture::Tree;
use super::pipeline::{Snapshot, import, request_for, snapshot, try_import};
use crate::infra::crypto::keystore::{ClientIdentity, MasterKey};
use crate::infra::db::Db;
use crate::infra::vault::VaultError;
use crate::modules::audit::{ChainVerdict, list_events, verify_chain};
use crate::modules::ingest::file::Stage;
use crate::modules::ingest::test_support::{TestProject, ids_of, vault_of, write_tx};
use crate::modules::ingest::{
    ContentContext, Depth, Effect, Fault, FaultPlan, ImportRequest, IngestError, ProvenanceKind,
    StateProbe, batch_list, consistency, prepare_bytes, record_content, store,
};
use crate::modules::navigation;
use crate::modules::project::{
    PROJECT_ARCHIVED_CLASS, ProjectEnv, ProjectError, ProjectSession, ProjectState, record_denied,
    registry_state, set_archived,
};
use clairmap_contracts::ingest::DuplicatePolicy;

// ---------------------------------------------------------------------------------------------
// 工具
// ---------------------------------------------------------------------------------------------

/// 40 个文件、30 种内容（后 10 个重复前 10 个的内容），分在四个子目录里。
fn fault_tree() -> Tree {
    let tree = Tree::new();
    for index in 0..40 {
        let content = format!("fault tree content {}", index % 30);
        tree.write(
            &format!("d{}/f{index:02}.txt", index % 4),
            content.as_bytes(),
        );
    }
    tree
}

/// 一次跑完的基线：新项目里干净导入同一棵树。
fn clean_snapshot(tree: &Tree) -> Snapshot {
    let project = TestProject::new();
    import(&project.session, &request_for(&[tree.plain()]));
    snapshot(&project.session)
}

/// 在注入点上一次性地崩溃；分组按条目数（每组 8 项），与计时无关。
fn crash_at(target: Fault) -> FaultPlan {
    let fired = AtomicBool::new(false);
    FaultPlan::new(move |point| {
        if point == target && !fired.swap(true, Ordering::SeqCst) {
            Effect::Crash
        } else {
            Effect::Continue
        }
    })
    .with_groups(8, 60_000)
}

fn with_plan(tree: &Tree, plan: FaultPlan) -> ImportRequest {
    let mut request = request_for(&[tree.plain()]);
    request.fault = Some(plan.shared());
    request
}

#[test]
fn ing_012_navigation_matches_committed_documents_before_and_after_resume() {
    let tree = fault_tree();
    let clean = TestProject::new();
    import(&clean.session, &request_for(&[tree.plain()]));
    let total = |session: &ProjectSession| {
        session
            .db
            .read(|view| {
                let facets = navigation::facets(view, &Default::default())?;
                assert!(!facets.summary_incomplete);
                Ok(facets.total)
            })
            .unwrap()
    };
    for fault in [
        Fault::InGroup { group: 1, index: 3 },
        Fault::AfterGroup { group: 1 },
    ] {
        let project = TestProject::new();
        assert!(try_import(&project.session, &with_plan(&tree, crash_at(fault))).is_err());
        let reopened = project.open_session();
        let committed = snapshot(&reopened).documents.len() as u64;
        assert!(committed > 0 && committed < 30);
        assert_eq!(total(&reopened), committed);
        let resumed = import(&reopened, &request_for(&[tree.plain()]));
        assert!(resumed.report.resumed);
        assert_eq!(total(&reopened), total(&clean.session));
        navigation::assert_rebuild_matches(&reopened);
    }
}

#[test]
fn sch_004_new_import_navigation_matches_rebuild_with_or_without_file_failure() {
    let tree = distinct_tree(8);
    for inject_failure in [false, true] {
        let project = TestProject::new();
        let plan = FaultPlan::new(move |point| match point {
            Fault::FileDone { ordinal: 3 } if inject_failure => Effect::StoreIo,
            _ => Effect::Continue,
        })
        .with_groups(64, 60_000);
        let outcome = import(&project.session, &with_plan(&tree, plan));
        let counts = outcome.report.counts;
        let failed = u64::from(inject_failure);
        assert_eq!((counts.imported, counts.failed), (8 - failed, failed));
        navigation::assert_rebuild_matches(&project.session);
    }
}

fn staging_dir(session: &ProjectSession) -> PathBuf {
    session.dir.join("staging")
}

/// 在暂存目录里放一个名称合规的 `<UUID>.tmp`；`age` 是它的修改时间比现在早多久。
fn plant_staging(session: &ProjectSession, bytes: &[u8], age: Duration) -> PathBuf {
    let path = staging_dir(session).join(format!(
        "{}.tmp",
        crate::infra::ids::uuid_v7().expect("UUID")
    ));
    fs::write(&path, bytes).expect("写暂存文件");
    let file = fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .expect("打开暂存文件");
    file.set_modified(SystemTime::now() - age)
        .expect("改修改时间");
    path
}

const TWO_HOURS: Duration = Duration::from_secs(2 * 60 * 60);

/// 取一个批次里的条目路径与状态（按遍历序）。
fn items_of(session: &ProjectSession, batch_id: &str) -> Vec<(u64, String, String)> {
    session
        .db
        .read(|view| {
            Ok(store::list_items(view, batch_id, None, 100_000, 0)?
                .into_iter()
                .map(|row| (row.seq, row.path, row.status))
                .collect())
        })
        .expect("读条目")
}

fn count(session: &ProjectSession, sql: &str) -> i64 {
    session
        .db
        .read(|view| view.query_i64(sql, &[]))
        .unwrap_or_else(|error| panic!("查询失败 {sql}：{error}"))
}

// ---------------------------------------------------------------------------------------------
// 五条不变量
// ---------------------------------------------------------------------------------------------

/// 不变量 2 与 3：出处指向存在的批次与文档；条目与出处互相对应。
pub(super) fn assert_references_consistent(session: &ProjectSession) {
    // 2
    assert_eq!(
        count(
            session,
            "SELECT count(*) FROM ing_provenance p WHERE \
             NOT EXISTS (SELECT 1 FROM ing_batch b WHERE b.batch_id = p.batch_id) OR \
             NOT EXISTS (SELECT 1 FROM ing_document d WHERE d.document_id = p.document_id)"
        ),
        0,
        "出处指向不存在的批次或文档"
    );

    // 3
    assert_eq!(
        count(
            session,
            "SELECT count(*) FROM ing_item i WHERE i.provenance_id IS NOT NULL AND NOT EXISTS \
             (SELECT 1 FROM ing_provenance p WHERE p.provenance_id = i.provenance_id \
              AND p.document_id = i.document_id AND p.batch_id = i.batch_id)"
        ),
        0,
        "条目的出处不存在或不吻合"
    );
    assert_eq!(
        count(
            session,
            "SELECT count(*) FROM ing_provenance p WHERE p.method <> 'note' AND NOT EXISTS \
             (SELECT 1 FROM ing_item i WHERE i.provenance_id = p.provenance_id)"
        ),
        0,
        "文件出处没有对应的条目"
    );
    assert_eq!(
        count(
            session,
            "SELECT count(*) FROM ing_item i WHERE i.status IN ('imported', 'duplicate') AND \
             (i.document_id IS NULL OR NOT EXISTS \
              (SELECT 1 FROM ing_document d WHERE d.document_id = i.document_id))"
        ),
        0,
        "完成的条目指向不存在的文档"
    );
}

/// 崩溃与恢复之后必须成立的五条不变量（设计第 13 节 NFR-005 一行）：
///
/// 1. 每个文档的对象都存在，并且完整解密校验通过、哈希与大小与记录一致（`consistency(Deep)`）；
/// 2. 出处指向存在的批次与文档；
/// 3. 条目与出处互相对应：带出处的条目有一条同批次同文档的出处，文件出处都有对应的条目，完成的条目指向存在的文档；
/// 4. 最终路径下没有半截对象：盘上的每个对象（包括没有文档的孤儿）都能完整解密校验；
/// 5. 审计链完整，且每个 `import` 的 begin 都有且只有一个 done 或 failure 与之配对（恢复之后；
///    互斥冲突没有登记长操作，只有一条失败事件，不算）。
pub(super) fn assert_invariants(session: &ProjectSession) {
    // 1
    let report = consistency(session, Depth::Deep).expect("深度检查");
    assert!(
        report.missing.is_empty(),
        "缺失的对象：{:?}",
        report.missing
    );
    assert!(
        report.damaged.is_empty(),
        "损坏的对象：{:?}",
        report.damaged
    );

    // 2、3
    assert_references_consistent(session);

    // 4
    let vault = vault_of(session);
    let mut on_disk = 0;
    for id in vault.scan_ids() {
        let id = id.expect("扫描对象");
        vault
            .verify(&id)
            .expect("盘上的每个对象（含孤儿）都应当完整");
        on_disk += 1;
    }
    assert!(
        on_disk as u64 >= report.documents,
        "对象不应比文档少：{on_disk} < {}",
        report.documents
    );

    // 5
    assert!(matches!(
        verify_chain(&session.db).expect("校验链"),
        ChainVerdict::Intact { .. }
    ));
    let mut ops: std::collections::BTreeMap<String, (u32, u32, bool)> =
        std::collections::BTreeMap::new();
    for event in list_events(&session.db).expect("事件") {
        if event.action != "import" {
            continue;
        }
        let Some(detail) = &event.detail else {
            continue;
        };
        let (Some(op_id), Some(phase)) = (detail["op_id"].as_str(), detail["phase"].as_str())
        else {
            continue;
        };
        let entry = ops.entry(op_id.to_string()).or_default();
        match phase {
            "begin" => entry.0 += 1,
            "done" | "failed" => {
                entry.1 += 1;
                // 互斥冲突没有登记长操作，只记一条失败事件（op_id 是从未登记的新 ID），没有 begin 与之配对。
                entry.2 |= detail["error_class"] == "op_conflict";
            }
            other => panic!("没见过的阶段 {other}"),
        }
    }
    for (op_id, (begins, ends, conflict)) in &ops {
        if *begins == 0 {
            assert!(
                *conflict && *ends == 1,
                "{op_id} 只有结束事件而没有 begin，又不是互斥冲突"
            );
            continue;
        }
        assert_eq!(*begins, 1, "{op_id} 的 begin 事件数");
        assert_eq!(
            *ends, 1,
            "{op_id} 的 begin 没有恰好一个 done 或 failure 配对"
        );
    }
}

/// `interrupted` 的失败事件数（启动恢复补记的）。
fn interrupted_events(session: &ProjectSession) -> usize {
    list_events(&session.db)
        .expect("事件")
        .iter()
        .filter(|event| {
            event.action == "import"
                && event.outcome == "failure"
                && event
                    .detail
                    .as_ref()
                    .is_some_and(|detail| detail["error_class"] == "interrupted")
        })
        .count()
}

// ---------------------------------------------------------------------------------------------
// F1–F8：进程被杀
// ---------------------------------------------------------------------------------------------

/// 一个崩溃点的预期。
struct Case {
    label: &'static str,
    fault: Fault,
    /// 崩溃前在暂存目录放什么（模拟写到一半、已 fsync 未发布的暂存文件）。
    junk: Junk,
    /// 崩溃时批次行已经写下（续导才是续导）。
    batch_row_exists: bool,
}

#[derive(Clone, Copy)]
enum Junk {
    None,
    /// 半截密文：随便的字节。
    Partial,
    /// 已 fsync 而未发布：一个完整对象文件的副本，放在暂存里。
    Complete,
}

// REQ: ING-012
#[test]
fn ing_012_in_process_fault_at_each_step_then_resume_equals_clean_run() {
    let tree = fault_tree();
    let baseline = clean_snapshot(&tree);
    let cases = [
        Case {
            label: "F1 暂存文件写入中（半截密文），第二组提交前崩溃",
            fault: Fault::BeforeGroup { group: 2 },
            junk: Junk::Partial,
            batch_row_exists: true,
        },
        Case {
            label: "F2 已 fsync 未发布，第一组提交后崩溃",
            fault: Fault::AfterGroup { group: 0 },
            junk: Junk::Complete,
            batch_row_exists: true,
        },
        Case {
            label: "F3 对象已发布、事务未提交",
            fault: Fault::BeforeGroup { group: 1 },
            junk: Junk::None,
            batch_row_exists: true,
        },
        Case {
            label: "F4 组事务提交中（回滚）",
            fault: Fault::InGroup { group: 1, index: 3 },
            junk: Junk::None,
            batch_row_exists: true,
        },
        Case {
            label: "F5 某组提交后、下一组前",
            fault: Fault::AfterGroup { group: 1 },
            junk: Junk::None,
            batch_row_exists: true,
        },
        Case {
            label: "F5 最后一组提交后",
            fault: Fault::AfterGroup { group: 4 },
            junk: Junk::None,
            batch_row_exists: true,
        },
        Case {
            label: "F6 全部提交后、置 done 前",
            fault: Fault::BeforeDone,
            junk: Junk::None,
            batch_row_exists: true,
        },
        Case {
            label: "F8 begin_op 之后、批次行写入前",
            fault: Fault::AfterBegin,
            junk: Junk::None,
            batch_row_exists: false,
        },
        Case {
            label: "工作线程处理文件之间崩溃（序号 20）",
            fault: Fault::FileDone { ordinal: 20 },
            junk: Junk::None,
            batch_row_exists: true,
        },
    ];
    for case in cases {
        let project = TestProject::new();
        let first_session = project.open_session();
        let staging = staging_dir(&first_session);
        let object_dir = first_session.dir.join("objects");
        let fired = AtomicBool::new(false);
        let target = case.fault;
        let junk = case.junk;
        let plan = FaultPlan::new(move |point| {
            if point != target || fired.swap(true, Ordering::SeqCst) {
                return Effect::Continue;
            }
            match junk {
                Junk::None => {}
                Junk::Partial => {
                    let path = staging.join(format!(
                        "{}.tmp",
                        crate::infra::ids::uuid_v7().expect("UUID")
                    ));
                    fs::write(&path, [0x43_u8; 5000]).expect("写半截暂存");
                    let file = fs::OpenOptions::new()
                        .write(true)
                        .open(&path)
                        .expect("打开");
                    file.set_modified(SystemTime::now() - TWO_HOURS)
                        .expect("改时间");
                }
                Junk::Complete => {
                    let object = first_object(&object_dir).expect("至少已有一个对象");
                    let path = staging.join(format!(
                        "{}.tmp",
                        crate::infra::ids::uuid_v7().expect("UUID")
                    ));
                    fs::copy(&object, &path).expect("复制对象到暂存");
                    let file = fs::OpenOptions::new()
                        .write(true)
                        .open(&path)
                        .expect("打开");
                    file.set_modified(SystemTime::now() - TWO_HOURS)
                        .expect("改时间");
                }
            }
            Effect::Crash
        })
        .with_groups(8, 60_000);
        let error = try_import(&first_session, &with_plan(&tree, plan))
            .expect_err(&format!("{}：应当崩溃", case.label));
        assert_eq!(
            error.class(),
            "integrity",
            "{}：注入的错误只是个占位",
            case.label
        );
        drop(first_session);
        if !matches!(case.junk, Junk::None) {
            assert!(
                fs::read_dir(staging_dir(&project.session))
                    .expect("暂存目录")
                    .count()
                    >= 1,
                "{}：崩溃时暂存目录里应当有遗留",
                case.label
            );
        }

        // 重新打开：启动恢复补记 failure(interrupted)，不记账的崩溃不会留下任何别的东西。
        let second = project.open_session();
        assert_eq!(
            interrupted_events(&second),
            1,
            "{}：补记一条 interrupted",
            case.label
        );
        let report = import(&second, &request_for(&[tree.plain()])).report;
        assert_eq!(
            report.resumed, case.batch_row_exists,
            "{}：resumed",
            case.label
        );
        assert_eq!(
            report.batch.runs,
            if case.batch_row_exists { 2 } else { 1 },
            "{}：运行次数",
            case.label
        );
        assert_eq!(report.batch.state, codes::state::DONE, "{}", case.label);
        assert_eq!(report.counts.failed, 0, "{}", case.label);
        assert_eq!(report.counts.files_seen, 40, "{}", case.label);
        assert_eq!(report.counts.imported, 30, "{}", case.label);
        assert_eq!(report.counts.duplicate, 10, "{}", case.label);

        assert_eq!(
            snapshot(&second),
            baseline,
            "{}：与一次跑完的基线一致",
            case.label
        );
        assert_invariants(&second);
        assert_eq!(
            fs::read_dir(staging_dir(&second))
                .expect("暂存目录")
                .count(),
            0,
            "{}：续导清掉了过期的暂存文件",
            case.label
        );
    }
}

/// 在对象目录里找一个对象文件。
fn first_object(dir: &Path) -> Option<PathBuf> {
    for entry in fs::read_dir(dir).ok()?.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = first_object(&path) {
                return Some(found);
            }
        } else {
            return Some(path);
        }
    }
    None
}

// REQ: ING-012
#[test]
fn ing_012_a_crash_after_done_leaves_a_complete_batch_and_an_interrupted_audit_record() {
    // F7：置 done 之后、finish 之前崩溃：数据完整，批次是 done；审计里 begin 之后是 failure(interrupted)，接受。
    let tree = fault_tree();
    let baseline = clean_snapshot(&tree);
    let project = TestProject::new();
    let first = project.open_session();
    try_import(&first, &with_plan(&tree, crash_at(Fault::AfterDone))).expect_err("注入的崩溃");
    drop(first);
    let second = project.open_session();
    assert_eq!(interrupted_events(&second), 1);
    assert_eq!(snapshot(&second), baseline, "数据完整");
    let list = batch_list(&second, &BatchListParams::default()).expect("批次列表");
    assert_eq!(list.total, 1);
    assert_eq!(
        list.batches[0].batch.state,
        codes::state::DONE,
        "以批次行为准"
    );
    assert_eq!(list.batches[0].counts.imported, 30);
    assert_invariants(&second);
}

/// 清单快照里一个条目的“指向”：状态、出处引用、文档引用。
type Pointers = (String, Option<String>, Option<String>);

/// 一个批次里全部条目的指向，按遍历序号。
fn item_pointers(session: &ProjectSession, batch_id: &str) -> BTreeMap<u64, Pointers> {
    session
        .db
        .read(|view| {
            Ok(store::list_items(view, batch_id, None, 100_000, 0)?
                .into_iter()
                .map(|row| (row.seq, (row.status, row.provenance_id, row.document_id)))
                .collect())
        })
        .expect("读条目")
}

/// 带重复处理策略的请求。
fn request_with_policy(tree: &Tree, policy: DuplicatePolicy) -> ImportRequest {
    let mut request = request_for(&[tree.plain()]);
    request.params.on_duplicate = Some(policy);
    request
}

/// 一次跑完的基线（指定重复处理策略）。
fn clean_snapshot_with(tree: &Tree, policy: DuplicatePolicy) -> Snapshot {
    let project = TestProject::new();
    import(&project.session, &request_with_policy(tree, policy));
    snapshot(&project.session)
}

/// 掉电的场景：前三组（24 项）已提交后“被杀”，最近一组（遍历序号 16..24）的对象文件与目录项丢了。
/// 返回项目、批次 ID、丢了对象的条目数，以及崩溃之后（丢对象之前）全部已提交条目的指向。
struct PowerLoss {
    project: TestProject,
    batch_id: String,
    deleted: usize,
    committed: BTreeMap<u64, Pointers>,
}

fn power_loss(tree: &Tree, policy: DuplicatePolicy) -> PowerLoss {
    let project = TestProject::new();
    let first = project.open_session();
    let mut request = request_with_policy(tree, policy);
    request.fault = Some(crash_at(Fault::AfterGroup { group: 2 }).shared());
    let error = try_import(&first, &request).expect_err("注入的崩溃");
    assert_eq!(error.class(), "integrity");
    let batch_id = first
        .db
        .read(|view| store::batch_ids(view, None))
        .expect("批次")
        .remove(0);
    // 已提交了前三组（24 项）。
    let committed = item_pointers(&first, &batch_id);
    assert_eq!(committed.len(), 24);
    let vault = vault_of(&first);
    let mut deleted = 0;
    let documents: Vec<String> = first
        .db
        .read(|view| {
            let mut ids = Vec::new();
            for item in store::list_items(view, &batch_id, None, 1000, 0)? {
                if item.seq >= 16 {
                    ids.push(item.document_id.expect("文档"));
                }
            }
            Ok(ids)
        })
        .expect("最近一组的文档");
    for document_id in &documents {
        let object_id = first
            .db
            .read(|view| {
                Ok(store::find_document(view, document_id)?
                    .expect("文档")
                    .object_id)
            })
            .expect("对象 ID");
        let id = super::super::check::object_id_from_hex(&object_id).expect("十六进制");
        let path = vault.object_path_for_tests(&id);
        if fs::remove_file(&path).is_ok() {
            deleted += 1;
            // 目录项一并丢失：变空的分片目录也删掉（掉电丢的是元数据）。
            for ancestor in path.ancestors().skip(1).take(2) {
                let _ = fs::remove_dir(ancestor);
            }
        }
    }
    assert!(deleted >= 4, "删掉了最近一组的对象：{deleted}");
    drop(vault);
    drop(first);
    PowerLoss {
        project,
        batch_id,
        deleted,
        committed,
    }
}

/// 掉电之后续导：最近一组的对象被重写，条目沿用上次的状态与指向，计数不重复，结果与一次跑完等价。
fn power_loss_resume_equals_clean_run(policy: DuplicatePolicy) {
    // F11：数据库已提交，最近一组的对象文件与目录项丢了（掉电）。续导复核最近提交的条目，发现并重写。
    let tree = fault_tree();
    let baseline = clean_snapshot_with(&tree, policy);
    let lost = power_loss(&tree, policy);
    let second = lost.project.open_session();
    let broken = consistency(&second, Depth::Quick).expect("便宜的检查");
    assert!(!broken.missing.is_empty(), "掉电之后有缺失的对象");

    let report = import(&second, &request_with_policy(&tree, policy)).report;
    assert!(report.resumed);
    assert!(
        report.repaired_objects >= 1 && report.counts.repaired >= 1,
        "续导复核最近提交的条目，重写了缺失的对象：{}",
        report.repaired_objects
    );
    assert_eq!(report.counts.failed, 0);
    assert_eq!(report.counts.imported, 30);
    assert_eq!(report.counts.duplicate, 10);
    assert_eq!(
        snapshot(&second),
        baseline,
        "重做的条目沿用上次的状态，总数不变"
    );

    // 重做不改写条目的指向：上次已提交的每个条目，状态、出处引用与文档引用都原样不变。
    // （`remind` 下 imported 条目的出处引用曾被覆盖成空，条目与出处互相对应的不变量就破了。）
    let after = item_pointers(&second, &lost.batch_id);
    for (seq, before) in &lost.committed {
        assert_eq!(&after[seq], before, "条目 {seq} 的指向被重做改写了");
    }
    let unreferenced = match policy {
        DuplicatePolicy::Append => {
            "SELECT count(*) FROM ing_item WHERE status IN ('imported', 'duplicate') \
             AND provenance_id IS NULL"
        }
        DuplicatePolicy::Remind => {
            "SELECT count(*) FROM ing_item WHERE status = 'imported' AND provenance_id IS NULL"
        }
    };
    assert_eq!(count(&second, unreferenced), 0, "完成的条目都带着出处引用");

    let check = consistency(&second, Depth::Deep).expect("深度检查");
    assert!(
        check.missing.is_empty() && check.damaged.is_empty(),
        "{check:?}"
    );
    assert_invariants(&second);
    let _ = lost.deleted;
}

// REQ: ING-012
#[test]
fn ing_012_power_loss_deletes_the_last_committed_group_and_resume_rewrites_its_objects() {
    power_loss_resume_equals_clean_run(DuplicatePolicy::Append);
}

// REQ: ING-005
#[test]
fn ing_005_power_loss_under_remind_keeps_every_item_pointing_at_its_provenance() {
    // `remind` 对已有内容不写出处；重做的条目不能因此把上次的出处引用覆盖成空。
    power_loss_resume_equals_clean_run(DuplicatePolicy::Remind);
}

/// 重做时源文件的内容变了：条目记 `failed(source_changed)`，不改写指向，不登记新内容。
fn power_loss_with_a_changed_source(policy: DuplicatePolicy) {
    let tree = fault_tree();
    let lost = power_loss(&tree, policy);
    let second = lost.project.open_session();

    // 在丢了对象的那一组里挑一个 imported 的条目，把它的源文件改掉。
    let victim = second
        .db
        .read(|view| {
            Ok(store::list_items(view, &lost.batch_id, None, 1000, 0)?
                .into_iter()
                .find(|row| row.seq >= 16 && row.status == codes::status::IMPORTED)
                .expect("最近一组里有 imported 的条目"))
        })
        .expect("读条目");
    let changed: &[u8] = b"this file was rewritten between the crash and the resume";
    fs::write(&victim.path, changed).expect("改源文件");
    let before = lost.committed[&victim.seq].clone();
    let documents_before = count(&second, "SELECT count(*) FROM ing_document");
    let provenance_before = count(&second, "SELECT count(*) FROM ing_provenance");

    let report = import(&second, &request_with_policy(&tree, policy)).report;
    assert!(report.resumed);
    assert_eq!(report.counts.failed, 1, "只有被改动的那个文件失败");
    assert_eq!(report.counts.imported + report.counts.duplicate + 1, 40);
    let row = second
        .db
        .read(|view| store::find_item(view, &lost.batch_id, &victim.item_key))
        .expect("读条目")
        .expect("条目");
    assert_eq!(row.status, codes::status::FAILED);
    assert_eq!(row.reason.as_deref(), Some(codes::reason::SOURCE_CHANGED));
    assert_eq!(
        (row.provenance_id, row.document_id),
        (before.1.clone(), before.2.clone()),
        "不改写条目的指向：仍是上次的出处与文档，两者一致"
    );

    // 没有登记新内容：改动后内容的哈希不在库里，文档数只因后面几组才增加，出处数同理不少于之前。
    let changed_sha = {
        use sha2::{Digest, Sha256};
        Sha256::digest(changed)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    };
    assert_eq!(
        count(
            &second,
            &format!("SELECT count(*) FROM ing_document WHERE sha256 = '{changed_sha}'")
        ),
        0,
        "改动后的内容没有被登记"
    );
    assert!(count(&second, "SELECT count(*) FROM ing_document") >= documents_before);
    assert!(count(&second, "SELECT count(*) FROM ing_provenance") >= provenance_before);
    // 条目与出处互相对应的两条仍然成立（上次那份内容的对象仍然缺失，留给一致性检查报告 `missing`）。
    assert_references_consistent(&second);
    let check = consistency(&second, Depth::Quick).expect("便宜的检查");
    assert_eq!(
        check.missing.len(),
        1,
        "上次那份内容的对象没法恢复：{check:?}"
    );
    assert_eq!(Some(&check.missing[0]), before.2.as_ref());
}

// REQ: ING-012
#[test]
fn ing_012_a_redone_item_whose_source_changed_is_failed_not_repointed_under_append() {
    power_loss_with_a_changed_source(DuplicatePolicy::Append);
}

// REQ: ING-012
#[test]
fn ing_012_a_redone_item_whose_source_changed_is_failed_not_repointed_under_remind() {
    power_loss_with_a_changed_source(DuplicatePolicy::Remind);
}

// ---------------------------------------------------------------------------------------------
// F9：笔记的两段式
// ---------------------------------------------------------------------------------------------

// REQ: NFR-005
#[test]
fn nfr_005_f9_an_object_published_without_a_row_is_reused_after_verification() {
    // 笔记的两段式：对象已发布而事务未提交就崩溃（`prepare_bytes` 之后没有 `record_content`）。
    // 重新添加同一段文本：完整校验孤儿对象，通过就沿用，不重写。
    let project = TestProject::new();
    let text: &[u8] = b"note text for the F9 crash point";
    let prepared = prepare_bytes(&project.session, text).expect("准备");
    assert!(prepared.object.written);
    let orphan = consistency(&project.session, Depth::Deep).expect("检查");
    assert_eq!(
        (orphan.documents, orphan.orphans),
        (0, 1),
        "对象在盘上，库里没有行"
    );

    let again = prepare_bytes(&project.session, text).expect("再次准备");
    assert_eq!(again.object_id, prepared.object_id);
    assert!(!again.object.written, "完整校验通过，沿用孤儿对象");
    assert!(!again.object.repaired);

    let ids = ids_of(&project.session);
    let note_id = crate::infra::ids::uuid_v7().expect("ID");
    let recorded = write_tx(&project.session, |tx| {
        record_content(
            tx,
            &again,
            &ContentContext {
                on_duplicate: DuplicatePolicy::Append,
                source: None,
                kind: ProvenanceKind::Note {
                    note_id: &note_id,
                    ids: &ids,
                },
            },
        )
    });
    assert!(recorded.new_document);
    let after = consistency(&project.session, Depth::Deep).expect("检查");
    assert_eq!((after.documents, after.orphans), (1, 0));
    assert_invariants(&project.session);
}

// ---------------------------------------------------------------------------------------------
// F10：磁盘写满与其他致命错误
// ---------------------------------------------------------------------------------------------

// REQ: NFR-005
#[test]
fn nfr_005_storage_full_aborts_with_its_error_class_and_resume_completes() {
    let tree = fault_tree();
    let baseline = clean_snapshot(&tree);
    let project = TestProject::new();
    let fired = AtomicBool::new(false);
    let plan = FaultPlan::new(move |point| match point {
        Fault::FileDone { ordinal: 12 } if !fired.swap(true, Ordering::SeqCst) => {
            Effect::StorageFull
        }
        _ => Effect::Continue,
    })
    .with_groups(8, 60_000);
    let first = project.open_session();
    let error = try_import(&first, &with_plan(&tree, plan)).expect_err("磁盘写满");
    assert!(
        matches!(error, IngestError::Vault(VaultError::StorageFull)),
        "{error:?}"
    );
    assert_eq!(error.class(), "storage_full");
    drop(first);

    let second = project.open_session();
    // 致命错误走正常的中止路径：失败事件带 error_class，没有 interrupted。
    let events = list_events(&second.db).expect("事件");
    let failed: Vec<_> = events
        .iter()
        .filter(|event| event.action == "import" && event.outcome == "failure")
        .collect();
    assert_eq!(failed.len(), 1);
    assert_eq!(
        failed[0].detail.as_ref().expect("detail")["error_class"],
        "storage_full"
    );
    assert_eq!(interrupted_events(&second), 0, "不是崩溃");
    // 致命结果按序提交：它之前的 12 项都已提交，之后的没有。
    let batch_id = second
        .db
        .read(|view| store::batch_ids(view, None))
        .expect("批次")
        .remove(0);
    assert_eq!(items_of(&second, &batch_id).len(), 12);
    // 批次留在可续状态：列表里是 interrupted。
    let list = batch_list(&second, &BatchListParams::default()).expect("列表");
    assert_eq!(list.batches[0].batch.state, codes::state::INTERRUPTED);

    // 腾出空间后重跑同一条命令：续导。
    let report = import(&second, &request_for(&[tree.plain()])).report;
    assert!(report.resumed);
    assert_eq!(report.batch.runs, 2);
    assert_eq!(report.counts.imported, 30);
    assert_eq!(report.counts.duplicate, 10);
    assert_eq!(report.counts.failed, 0);
    assert_eq!(snapshot(&second), baseline);
    assert_invariants(&second);
}

/// `count` 个内容互不相同的文件，分在四个子目录里：每个文件都要新写一个对象（没有重复内容可复用）。
fn distinct_tree(count: usize) -> Tree {
    let tree = Tree::new();
    for index in 0..count {
        tree.write(
            &format!("d{}/f{index:03}.txt", index % 4),
            format!("storage io tree content {index}").as_bytes(),
        );
    }
    tree
}

/// 在序号落进 `ranges`（每项是左闭右开的 `(起, 止)`）的文件上注入对象存储读写失败；返回计划与实际注入的次数。
fn store_io_at(ranges: &'static [(u64, u64)]) -> (FaultPlan, Arc<AtomicUsize>) {
    let injected = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&injected);
    let plan = FaultPlan::new(move |point| match point {
        Fault::FileDone { ordinal }
            if ranges
                .iter()
                .any(|&(from, to)| (from..to).contains(&ordinal)) =>
        {
            counter.fetch_add(1, Ordering::SeqCst);
            Effect::StoreIo
        }
        _ => Effect::Continue,
    })
    .with_groups(8, 60_000);
    (plan, injected)
}

// REQ: NFR-005
#[test]
fn nfr_005_sixty_four_consecutive_storage_io_failures_abort_with_storage_io_and_resume_completes() {
    // 对象存储自己的读写连续失败 64 个（遍历序上序号 10..74）：升级为致命，错误类别 storage_io；已凑的一组照常提交
    // （前 10 个导入成功，之后 64 个记 failed(io_error)），之后的条目留给续导；修好之后重跑同一条命令即续导，结果与一次跑完相同
    let tree = distinct_tree(100);
    let baseline = clean_snapshot(&tree);
    assert_eq!(baseline.documents.len(), 100);
    let project = TestProject::new();
    let (plan, injected) = store_io_at(&[(10, 74)]);
    let first = project.open_session();
    let error = try_import(&first, &with_plan(&tree, plan)).expect_err("连续 64 个对象存储失败");
    assert!(
        matches!(error, IngestError::Vault(VaultError::Io { .. })),
        "{error:?}"
    );
    assert_eq!(error.class(), "storage_io");
    assert!(
        injected.load(Ordering::SeqCst) >= 64,
        "至少注入了 64 次：{injected:?}"
    );
    drop(first);

    let second = project.open_session();
    // 致命错误走正常的中止路径：失败事件带 error_class，没有 interrupted。
    let events = list_events(&second.db).expect("事件");
    let failed: Vec<_> = events
        .iter()
        .filter(|event| event.action == "import" && event.outcome == "failure")
        .collect();
    assert_eq!(failed.len(), 1);
    assert_eq!(
        failed[0].detail.as_ref().expect("detail")["error_class"],
        "storage_io"
    );
    assert_eq!(interrupted_events(&second), 0, "不是崩溃");
    // 已提交的是遍历序的前缀：10 个成功，64 个记 failed(io_error)；第 74 个起没有记录。
    let batch_id = second
        .db
        .read(|view| store::batch_ids(view, None))
        .expect("批次")
        .remove(0);
    let items = items_of(&second, &batch_id);
    assert_eq!(items.len(), 74);
    assert_eq!(
        items
            .iter()
            .filter(|(_, _, status)| status == codes::status::FAILED)
            .count(),
        64
    );
    assert_eq!(
        count(
            &second,
            "SELECT count(*) FROM ing_item WHERE status = 'failed' AND reason = 'io_error'"
        ),
        64
    );
    let list = batch_list(&second, &BatchListParams::default()).expect("列表");
    assert_eq!(list.batches[0].batch.state, codes::state::INTERRUPTED);

    // 修好之后重跑同一条命令：续导重试失败的条目，补上其余的。
    let report = import(&second, &request_for(&[tree.plain()])).report;
    assert!(report.resumed);
    assert_eq!(report.batch.runs, 2);
    assert_eq!(report.counts.imported, 100);
    assert_eq!(report.counts.failed, 0);
    assert_eq!(snapshot(&second), baseline);
    assert_invariants(&second);
}

// REQ: NFR-005
#[test]
fn nfr_005_sixty_three_storage_io_failures_in_a_row_do_not_abort_and_a_success_resets_the_count() {
    // 连续 63 个失败不升级；中间只要有一个成功（序号 68），计数清零，随后再连续 63 个也不升级：导入跑完，共 126 个失败。
    let tree = distinct_tree(140);
    let project = TestProject::new();
    let (plan, injected) = store_io_at(&[(5, 68), (69, 132)]);
    let outcome =
        try_import(&project.session, &with_plan(&tree, plan)).expect("没有连续 64 个，不中止");
    assert_eq!(injected.load(Ordering::SeqCst), 126);
    let counts = outcome.report.counts;
    assert_eq!(counts.failed, 126);
    assert_eq!(counts.imported, 14);
    assert!(!outcome.report.resumed);
    assert_invariants(&project.session);
}

// REQ: NFR-005
#[test]
fn nfr_005_sporadic_storage_io_failures_never_abort_and_each_is_a_failed_io_error_item() {
    // 偶发（每 3 个注入 1 个）：不中止；失败的个数等于注入的个数，其余照常导入。
    let tree = distinct_tree(100);
    let project = TestProject::new();
    let injected = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&injected);
    let plan = FaultPlan::new(move |point| match point {
        Fault::FileDone { ordinal } if ordinal % 3 == 2 => {
            counter.fetch_add(1, Ordering::SeqCst);
            Effect::StoreIo
        }
        _ => Effect::Continue,
    })
    .with_groups(8, 60_000);
    let outcome = try_import(&project.session, &with_plan(&tree, plan)).expect("偶发失败不中止");
    let injected = injected.load(Ordering::SeqCst);
    assert_eq!(injected, 33);
    let counts = outcome.report.counts;
    assert_eq!(counts.failed, injected as u64);
    assert_eq!(counts.imported, 100 - injected as u64);
    assert_eq!(
        count(
            &project.session,
            "SELECT count(*) FROM ing_item WHERE status = 'failed' AND reason = 'io_error'"
        ),
        injected as i64
    );
    assert_invariants(&project.session);
}

// REQ: NFR-005
#[test]
fn nfr_005_a_panicking_worker_aborts_the_import_with_integrity_and_resume_completes() {
    // 工作线程 panic（这里由单文件钩子注入）：用 `PanicGuard` 通知提交线程，导入以完整性错误中止，既不挂起也不 panic 到调用方；
    // 已提交的各组保留，批次留在可续状态，重跑同一条命令即续导
    let tree = fault_tree();
    let baseline = clean_snapshot(&tree);
    let project = TestProject::new();
    let fired = AtomicBool::new(false);
    let plan = FaultPlan::none()
        .with_groups(8, 60_000)
        .with_file_hook(move |stage, path| {
            if stage == Stage::AfterOpen
                && path.ends_with("f12.txt")
                && !fired.swap(true, Ordering::SeqCst)
            {
                panic!("测试注入的工作线程 panic");
            }
        });
    let first = project.open_session();
    let error = try_import(&first, &with_plan(&tree, plan)).expect_err("工作线程 panic");
    assert!(matches!(error, IngestError::Integrity { .. }), "{error:?}");
    assert_eq!(error.class(), "integrity");
    drop(first);

    let second = project.open_session();
    // 走正常的中止路径：失败事件带 error_class，没有 interrupted。
    let events = list_events(&second.db).expect("事件");
    let failed: Vec<_> = events
        .iter()
        .filter(|event| event.action == "import" && event.outcome == "failure")
        .collect();
    assert_eq!(failed.len(), 1);
    assert_eq!(
        failed[0].detail.as_ref().expect("detail")["error_class"],
        "integrity"
    );
    assert_eq!(interrupted_events(&second), 0, "不是崩溃");
    let list = batch_list(&second, &BatchListParams::default()).expect("列表");
    assert_eq!(list.batches[0].batch.state, codes::state::INTERRUPTED);

    let report = import(&second, &request_for(&[tree.plain()])).report;
    assert!(report.resumed);
    assert_eq!(report.counts.failed, 0);
    assert_eq!(snapshot(&second), baseline);
    assert_invariants(&second);
}

// REQ: NFR-005
#[test]
fn nfr_005_a_missing_project_key_is_fatal_and_nothing_is_recreated() {
    // 项目被删除（`project.key` 不见了）：每组提交前的检查发现，致命中止，不重建任何东西。
    let tree = fault_tree();
    let project = TestProject::new();
    let session = project.open_session();
    let key_path = session.dir.join("project.key");
    let fired = AtomicBool::new(false);
    let plan = FaultPlan::new({
        let key_path = key_path.clone();
        move |point| {
            if point == (Fault::AfterGroup { group: 0 }) && !fired.swap(true, Ordering::SeqCst) {
                fs::remove_file(&key_path).expect("删项目密钥");
            }
            Effect::Continue
        }
    })
    .with_groups(8, 60_000);
    let error = try_import(&session, &with_plan(&tree, plan)).expect_err("项目已不在");
    assert!(
        matches!(error, IngestError::Vault(VaultError::ProjectGone)),
        "{error:?}"
    );
    assert_eq!(error.class(), "project_gone");
    assert!(!key_path.exists(), "没有重建项目密钥");
    // 只提交了第一组。
    let batch_id = session
        .db
        .read(|view| store::batch_ids(view, None))
        .expect("批次")
        .remove(0);
    assert_eq!(items_of(&session, &batch_id).len(), 8);
}

// REQ: NFR-005
#[test]
fn nfr_005_a_database_error_inside_a_group_rolls_the_whole_group_back() {
    // 非崩溃的组事务失败（注入的是一般的致命错误，类别 integrity）：回滚整组，致命中止，批次留在可续状态。
    // “数据库忙”的重试与到期中止不在这里测，见 busy.rs（占住写锁的集成测试，类别 db_busy）。
    let tree = fault_tree();
    let baseline = clean_snapshot(&tree);
    let project = TestProject::new();
    let fired = AtomicBool::new(false);
    let plan = FaultPlan::new(move |point| match point {
        Fault::InGroup { group: 2, index: 5 } if !fired.swap(true, Ordering::SeqCst) => {
            Effect::Fail
        }
        _ => Effect::Continue,
    })
    .with_groups(8, 60_000);
    let first = project.open_session();
    let error = try_import(&first, &with_plan(&tree, plan)).expect_err("注入的失败");
    assert_eq!(error.class(), "integrity");
    let batch_id = first
        .db
        .read(|view| store::batch_ids(view, None))
        .expect("批次")
        .remove(0);
    assert_eq!(
        items_of(&first, &batch_id).len(),
        16,
        "第三组整组回滚，只剩前两组"
    );
    // 回滚的一组里没有留下文档与出处的残片：一致性仍然成立。
    assert_invariants(&first);
    let report = import(&first, &request_for(&[tree.plain()])).report;
    assert!(report.resumed);
    assert_eq!(snapshot(&first), baseline);
    assert_invariants(&first);
}

// ---------------------------------------------------------------------------------------------
// 孤儿与过期暂存无害
// ---------------------------------------------------------------------------------------------

// REQ: NFR-005
#[test]
fn nfr_005_orphans_and_stale_staging_are_harmless_and_get_cleaned_or_reused() {
    let project = TestProject::new();
    let tree = Tree::new();
    tree.write("kept.txt", b"content that also exists as an orphan object");
    tree.write("other.txt", b"some other content");

    // 一个孤儿对象（库里没有行），内容与 kept.txt 相同；另一个孤儿的内容不在树里。
    let orphan_same = prepare_bytes(
        &project.session,
        b"content that also exists as an orphan object",
    )
    .expect("准备");
    let orphan_other = prepare_bytes(&project.session, b"nobody imports this one").expect("准备");
    assert!(orphan_same.object.written && orphan_other.object.written);
    // 过期与新鲜的暂存文件。
    let stale = plant_staging(&project.session, b"stale garbage", TWO_HOURS);
    let fresh = plant_staging(&project.session, b"fresh garbage", Duration::from_secs(1));

    let report = import(&project.session, &request_for(&[tree.plain()])).report;
    assert_eq!(report.counts.imported, 2);
    assert_eq!(report.counts.failed, 0);
    assert_eq!(report.counts.repaired, 0, "健康的孤儿对象沿用，不算重写");
    assert!(!stale.exists(), "过期的暂存文件被清扫");
    assert!(
        fresh.exists(),
        "新鲜的暂存文件可能属于另一个正在写的进程，不动"
    );

    let check = consistency(&project.session, Depth::Deep).expect("检查");
    assert_eq!(check.documents, 2);
    assert_eq!(check.orphans, 1, "只剩那个没人导入的孤儿，无害");
    assert!(check.missing.is_empty() && check.damaged.is_empty());
    assert_invariants(&project.session);
}

// REQ: NFR-005
#[test]
fn nfr_005_a_damaged_orphan_is_replaced_not_reused() {
    let project = TestProject::new();
    let tree = Tree::new();
    let content = b"content whose orphan object is truncated";
    tree.write("a.txt", content);
    let orphan = prepare_bytes(&project.session, content).expect("准备");
    // 把孤儿截断（崩溃留下的半截对象不会出现在最终路径，但损坏的孤儿仍要处理）。
    let vault = vault_of(&project.session);
    let path = vault.object_path_for_tests(&orphan.object_id);
    let len = fs::metadata(&path).expect("对象").len();
    let file = fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .expect("打开");
    file.set_len(len - 5).expect("截断");
    drop(file);

    let report = import(&project.session, &request_for(&[tree.plain()])).report;
    assert_eq!(report.counts.imported, 1);
    assert_eq!(report.counts.repaired, 1, "损坏的孤儿被完整校验发现并重写");
    assert_invariants(&project.session);
}

// REQ: NFR-005
#[test]
fn nfr_005_staging_files_older_than_a_minute_and_unlocked_are_swept_at_the_next_import() {
    // 暂存清扫的门槛是 60 秒（不是 1 小时）：被杀之后立即重跑，上一次的半截暂存文件在一分钟之后的下一次导入里就清掉，
    // 不会长期占着磁盘。锁仍然保留：被另一个进程锁着（正在写）的暂存文件不管多旧都不动。
    let project = TestProject::new();
    let tree = Tree::new();
    tree.write("a.txt", b"staging sweep content a");
    tree.write("b.txt", b"staging sweep content b");

    // 打开一次对象存储：暂存目录在这时建出来。
    drop(vault_of(&project.session));
    let stale = plant_staging(
        &project.session,
        b"killed writer leftovers",
        Duration::from_secs(120),
    );
    let recent = plant_staging(
        &project.session,
        b"maybe a live writer",
        Duration::from_secs(20),
    );
    let locked = plant_staging(&project.session, b"held by a live writer", TWO_HOURS);
    let held = fs::OpenOptions::new()
        .write(true)
        .open(&locked)
        .expect("打开被锁的暂存文件");
    held.try_lock().expect("加独占锁");

    import(&project.session, &request_for(&[tree.plain()]));
    assert!(!stale.exists(), "两分钟前的、没人锁着的暂存文件被清掉");
    assert!(recent.exists(), "20 秒前的可能还属于刚发布前的写入者，不动");
    assert!(locked.exists(), "被锁着的暂存文件再旧也不动");

    // 锁放开之后，下一次导入开始时它就被清掉。
    drop(held);
    import(&project.session, &request_for(&[tree.plain()]));
    assert!(!locked.exists(), "没人锁着了，清掉");
    assert!(recent.exists(), "仍不满 60 秒");
}

// ---------------------------------------------------------------------------------------------
// PRJ-006：登记长操作之后复核项目状态
// ---------------------------------------------------------------------------------------------

/// 全局库的另一个句柄（主密钥、客户端记录、全局库、数据目录）：状态探针与并发归档共用，`'static` 的闭包拿得住。
struct GlobalHandles {
    master: MasterKey,
    client: ClientIdentity,
    global: Db,
    data_dir: PathBuf,
}

impl GlobalHandles {
    fn open(project: &TestProject) -> Arc<Self> {
        let (master, client, global) = project.env.open_parts();
        Arc::new(Self {
            master,
            client,
            global,
            data_dir: project.env.data_dir(),
        })
    }

    fn env(&self) -> ProjectEnv<'_> {
        ProjectEnv {
            global: &self.global,
            master: &self.master,
            client_id: self.client.client_id(),
            data_dir: &self.data_dir,
            via: Via::Cli,
            signer: None,
            advice: None,
        }
    }

    /// 项目状态探针：读注册表里的当前状态。
    fn probe(self: &Arc<Self>, project_id: &str) -> StateProbe {
        let handles = Arc::clone(self);
        let id = project_id.to_string();
        StateProbe::new(move || registry_state(&handles.env(), &id))
    }
}

/// 没有悬着的长操作：没有存活的，也没有留下操作锁文件（失败的开始已经干净地以 failure 收尾）。
fn assert_no_open_operation(session: &ProjectSession) {
    assert!(
        session
            .db
            .live_op_targets(AuditAction::Import)
            .expect("存活集合")
            .is_empty()
    );
    let leftovers: Vec<String> = fs::read_dir(&session.dir)
        .expect("项目目录")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".op-") && name.ends_with(".lock"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

fn is_project_archived(error: &IngestError) -> bool {
    matches!(
        error,
        IngestError::Denied { error_class } if *error_class == PROJECT_ARCHIVED_CLASS
    )
}

// REQ: PRJ-006
#[test]
fn prj_006_a_project_archived_between_the_session_and_the_registration_is_refused() {
    // 导入读到 active、打开会话之后，登记长操作之前，项目被并发归档（`BeforeBegin` 在批次选定之后、`begin_op` 之前）：
    // 归档先看“有没有存活的导入”（还没有登记）再提交，所以成功了；导入登记之后复核注册表，读到 archived，中止。
    let project = TestProject::new();
    let tree = fault_tree();
    let session = project.open_session();
    let handles = GlobalHandles::open(&project);
    let id = project.project_id.clone();
    let archive_handles = Arc::clone(&handles);
    let archive_id = id.clone();
    let fired = AtomicBool::new(false);
    let plan = FaultPlan::new(move |point| {
        if point == Fault::BeforeBegin && !fired.swap(true, Ordering::SeqCst) {
            let (record, changed) =
                set_archived(&archive_handles.env(), &archive_id, true).expect("并发归档");
            assert!(changed && record.state == ProjectState::Archived);
        }
        Effect::Continue
    });
    let mut request = request_for(&[tree.plain()]).with_state_probe(handles.probe(&id));
    request.fault = Some(plan.shared());

    let error = try_import(&session, &request).expect_err("项目已被归档，导入不能写");
    assert!(is_project_archived(&error), "{error:?}");
    assert_eq!(error.class(), "project_archived");

    // 没有写任何批次与条目；登记的长操作以 failure(project_archived) 收尾，没有悬着的登记与锁文件。
    assert_eq!(count(&session, "SELECT count(*) FROM ing_batch"), 0);
    assert_eq!(count(&session, "SELECT count(*) FROM ing_item"), 0);
    assert_no_open_operation(&session);
    let failed: Vec<_> = list_events(&session.db)
        .expect("事件")
        .into_iter()
        .filter(|event| event.action == "import")
        .filter_map(|event| event.detail)
        .filter(|detail| detail["phase"] == "failed")
        .collect();
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0]["error_class"], "project_archived");
    assert!(matches!(
        verify_chain(&session.db).expect("校验链"),
        ChainVerdict::Intact { .. }
    ));

    // 命令层照例在全局链记一条 denied（与开始时发现归档同一条路径）。
    let refusal = record_denied(
        &handles.env(),
        AuditAction::Import,
        &id,
        PROJECT_ARCHIVED_CLASS,
    );
    assert!(
        matches!(refusal, ProjectError::Archived { .. }),
        "{refusal:?}"
    );
    let denied = list_events(&handles.global)
        .expect("全局事件")
        .into_iter()
        .filter(|event| event.action == "import" && event.outcome == "denied")
        .count();
    assert_eq!(denied, 1);
}

// REQ: PRJ-006
#[test]
fn prj_006_an_import_whose_project_is_still_active_after_registering_runs_normally() {
    let project = TestProject::new();
    let tree = fault_tree();
    let handles = GlobalHandles::open(&project);
    let request = request_for(&[tree.plain()]).with_state_probe(handles.probe(&project.project_id));
    let report = import(&project.session, &request).report;
    assert_eq!(report.counts.imported, 30);
    assert_eq!(report.counts.duplicate, 10);
    assert_invariants(&project.session);
}

// REQ: PRJ-006
#[test]
fn prj_006_other_states_and_a_vanished_project_are_refused_after_registering_too() {
    let tree = fault_tree();
    // 删除中等不是 active 的状态：冲突，导入没有开始。
    for state in [
        ProjectState::Deleting,
        ProjectState::Creating,
        ProjectState::Other,
    ] {
        let project = TestProject::new();
        let request =
            request_for(&[tree.plain()]).with_state_probe(StateProbe::new(move || Ok(state)));
        let error = try_import(&project.session, &request).expect_err("不是 active");
        assert!(
            matches!(error, IngestError::Conflict { .. }),
            "{state:?}：{error:?}"
        );
        assert_eq!(error.class(), "state_changed");
        assert_eq!(count(&project.session, "SELECT count(*) FROM ing_batch"), 0);
        assert_no_open_operation(&project.session);
    }
    // 注册表里已经没有这个项目：按项目目录不见处理。
    let project = TestProject::new();
    let request = request_for(&[tree.plain()])
        .with_state_probe(StateProbe::new(|| Err(ProjectError::NotFound)));
    let error = try_import(&project.session, &request).expect_err("项目不见了");
    assert!(
        matches!(error, IngestError::Vault(VaultError::ProjectGone)),
        "{error:?}"
    );
    assert_eq!(error.class(), "project_gone");
    // 读不到状态：不猜，冲突，提示重试。
    let project = TestProject::new();
    let request = request_for(&[tree.plain()])
        .with_state_probe(StateProbe::new(|| Err(ProjectError::StateChanged)));
    let error = try_import(&project.session, &request).expect_err("读不到状态");
    assert!(matches!(error, IngestError::Conflict { .. }), "{error:?}");
    assert_no_open_operation(&project.session);
}

// ---------------------------------------------------------------------------------------------
// 第二遍读取：源文件在两遍之间变了
// ---------------------------------------------------------------------------------------------

/// 比内联阈值大一点的伪随机文件内容（走两遍读取路径）。
fn big_content(extra: usize) -> Vec<u8> {
    (0..crate::modules::ingest::INLINE_MAX + extra)
        .map(|index| (index.wrapping_mul(2_654_435_761) >> 11) as u8)
        .collect()
}

// REQ: ING-012
#[test]
fn ing_012_second_pass_append_gives_source_changed() {
    let project = TestProject::new();
    let tree = Tree::new();
    tree.write("a-small.txt", b"small file");
    let big = tree.write("big.bin", &big_content(1024));
    let appended = AtomicBool::new(false);
    let plan = FaultPlan::none().with_file_hook(move |stage, path| {
        if stage == Stage::BetweenPasses && !appended.swap(true, Ordering::SeqCst) {
            use std::io::Write;
            let mut file = fs::OpenOptions::new()
                .append(true)
                .open(path)
                .expect("追加");
            file.write_all(b"X").expect("写");
        }
    });
    let outcome = import(&project.session, &with_plan(&tree, plan));
    let report = &outcome.report;
    assert!(outcome.is_partial());
    assert_eq!(report.counts.imported, 1);
    assert_eq!(report.counts.failed, 1);
    let failed: Vec<_> = report
        .items
        .iter()
        .filter(|item| item.status == codes::status::FAILED)
        .collect();
    assert_eq!(
        failed[0].reason.as_deref(),
        Some(codes::reason::SOURCE_CHANGED)
    );
    assert!(failed[0].document_id.is_none(), "没有记文档");
    // 没有对象被发布，暂存文件已删除。
    assert_eq!(
        consistency(&project.session, Depth::Deep)
            .expect("检查")
            .orphans,
        0
    );
    assert_eq!(
        fs::read_dir(staging_dir(&project.session))
            .expect("暂存")
            .count(),
        0
    );
    // 文件被改动了（多了一个字节），重跑一个新批次就能导入。
    assert_eq!(
        fs::metadata(&big).expect("元数据").len() as usize,
        crate::modules::ingest::INLINE_MAX + 1025
    );
    let again = import(&project.session, &request_for(&[tree.plain()])).report;
    assert_eq!(again.counts.failed, 0);
    assert_eq!(again.counts.imported, 1, "大文件这回导入了");
    assert_eq!(again.counts.duplicate, 1);
    assert_invariants(&project.session);
}

// REQ: ING-012
#[test]
fn ing_012_resume_retries_failed_items_and_skips_done_items() {
    let project = TestProject::new();
    let tree = Tree::new();
    for index in 0..10 {
        tree.write(
            &format!("small-{index}.txt"),
            format!("small {index}").as_bytes(),
        );
    }
    tree.write("zz-big.bin", &big_content(2048));

    // 第一次：大文件在两遍之间被改动，记 failed(source_changed)；全部提交后、置 done 前崩溃。
    let appended = AtomicBool::new(false);
    let fired = AtomicBool::new(false);
    let plan = FaultPlan::new(move |point| {
        if point == Fault::BeforeDone && !fired.swap(true, Ordering::SeqCst) {
            Effect::Crash
        } else {
            Effect::Continue
        }
    })
    .with_groups(4, 60_000)
    .with_file_hook(move |stage, path| {
        if stage == Stage::BetweenPasses && !appended.swap(true, Ordering::SeqCst) {
            use std::io::Write;
            let mut file = fs::OpenOptions::new()
                .append(true)
                .open(path)
                .expect("追加");
            file.write_all(b"X").expect("写");
        }
    });
    let first = project.open_session();
    try_import(&first, &with_plan(&tree, plan)).expect_err("注入的崩溃");
    let batch_id = first
        .db
        .read(|view| store::batch_ids(view, None))
        .expect("批次")
        .remove(0);
    let items = items_of(&first, &batch_id);
    assert_eq!(items.len(), 11);
    assert_eq!(
        items
            .iter()
            .filter(|item| item.2 == codes::status::FAILED)
            .count(),
        1
    );
    drop(first);

    // 第二次：只有失败的大文件被重新打开读取，已完成的小文件一个都不打开。
    let opened: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let plan = FaultPlan::none().with_file_hook({
        let opened = Arc::clone(&opened);
        move |stage, path| {
            if stage == Stage::AfterOpen {
                opened
                    .lock()
                    .expect("锁")
                    .push(path.file_name().expect("名").to_string_lossy().into_owned());
            }
        }
    });
    let second = project.open_session();
    let report = import(&second, &with_plan(&tree, plan)).report;
    assert!(report.resumed);
    assert_eq!(report.batch.batch_id, batch_id, "续的是同一个批次");
    assert_eq!(report.batch.runs, 2);
    assert_eq!(
        *opened.lock().expect("锁"),
        vec!["zz-big.bin".to_string()],
        "只重做失败的条目"
    );
    assert_eq!(report.counts.failed, 0);
    assert_eq!(report.counts.imported, 11);
    assert_eq!(report.counts.files_seen, 11);
    assert_invariants(&second);
}

// ---------------------------------------------------------------------------------------------
// F12：两个进程
// ---------------------------------------------------------------------------------------------

/// 两个线程各持一个会话，等价于两个进程（锁文件与登记在同一个库旁）。
fn two_sessions(project: &TestProject) -> (ProjectSession, ProjectSession) {
    (project.open_session(), project.open_session())
}

// REQ: ING-012
#[test]
fn ing_012_two_processes_resuming_the_same_batch_only_one_wins() {
    let tree = fault_tree();
    let baseline = clean_snapshot(&tree);
    let project = TestProject::new();
    // 先留下一个中断的批次。
    let first = project.open_session();
    try_import(
        &first,
        &with_plan(&tree, crash_at(Fault::AfterGroup { group: 1 })),
    )
    .expect_err("注入的崩溃");
    drop(first);

    let (session_a, session_b) = two_sessions(&project);
    let barrier = Arc::new(Barrier::new(2));
    let begun = Arc::new(AtomicUsize::new(0));
    let (reached_tx, reached_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let release_rx = Arc::new(Mutex::new(release_rx));
    let reached_tx = Mutex::new(reached_tx);
    // 两个线程共用同一个判定函数：在选定批次之后、登记长操作之前碰头（第一轮），赢了的在登记之后停住，
    // 等输了的返回结果之后才放行——这样输家一定是被互斥挡下，而不是赢家已经跑完。
    let calls = Arc::new(AtomicUsize::new(0));
    let make_plan = || {
        let barrier = Arc::clone(&barrier);
        let calls = Arc::clone(&calls);
        let begun = Arc::clone(&begun);
        let release_rx = Arc::clone(&release_rx);
        let reached = reached_tx.lock().expect("锁").clone();
        FaultPlan::new(move |point| {
            match point {
                Fault::BeforeBegin => {
                    if calls.fetch_add(1, Ordering::SeqCst) < 2 {
                        barrier.wait();
                    }
                }
                Fault::AfterBegin => {
                    begun.fetch_add(1, Ordering::SeqCst);
                    reached.send(()).expect("通知");
                    release_rx
                        .lock()
                        .expect("锁")
                        .recv_timeout(Duration::from_secs(60))
                        .expect("放行");
                }
                _ => {}
            }
            Effect::Continue
        })
    };
    let request_a = with_plan(&tree, make_plan());
    let request_b = with_plan(&tree, make_plan());
    let (results_tx, results_rx) = mpsc::channel();
    thread::scope(|scope| {
        for (name, session, request) in
            [("a", &session_a, &request_a), ("b", &session_b, &request_b)]
        {
            let results_tx = results_tx.clone();
            scope.spawn(move || {
                let result = try_import(session, request);
                results_tx.send((name, result)).expect("结果");
            });
        }
        // 赢家登记之后停在 AfterBegin；输家被互斥挡下，先返回。
        reached_rx
            .recv_timeout(Duration::from_secs(60))
            .expect("赢家登记了");
        let (_, loser) = results_rx
            .recv_timeout(Duration::from_secs(60))
            .expect("输家返回");
        assert!(
            matches!(loser, Err(IngestError::Conflict { .. })),
            "输家得到 Conflict：{loser:?}"
        );
        release_tx.send(()).expect("放行");
        let (_, winner) = results_rx
            .recv_timeout(Duration::from_secs(120))
            .expect("赢家返回");
        let winner = winner.expect("赢家导入成功");
        assert!(winner.report.resumed);
        assert_eq!(winner.report.batch.runs, 2, "只续了一次");
    });
    assert_eq!(begun.load(Ordering::SeqCst), 1, "只有一个登记成功");
    assert_eq!(snapshot(&session_a), baseline);
    assert_invariants(&session_a);
}

// REQ: ING-012
#[test]
fn ing_012_batch_running_in_another_process_is_not_resumed() {
    let tree = fault_tree();
    let project = TestProject::new();
    let runner = project.open_session();
    let other = project.open_session();
    let (reached_tx, reached_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let reached_tx = Mutex::new(reached_tx);
    let release_rx = Mutex::new(release_rx);
    let paused = AtomicBool::new(false);
    let plan = FaultPlan::new(move |point| {
        if point == (Fault::AfterGroup { group: 0 }) && !paused.swap(true, Ordering::SeqCst) {
            reached_tx.lock().expect("锁").send(()).expect("通知");
            release_rx
                .lock()
                .expect("锁")
                .recv_timeout(Duration::from_secs(60))
                .expect("放行");
        }
        Effect::Continue
    })
    .with_groups(8, 60_000);
    let request = with_plan(&tree, plan);
    thread::scope(|scope| {
        let handle = scope.spawn(|| try_import(&runner, &request));
        reached_rx
            .recv_timeout(Duration::from_secs(60))
            .expect("第一个导入停在第一组之后");
        // 同一个请求的批次正在另一个进程里运行：不续它，也不另起一个，而是 CONFLICT。
        let error = try_import(&other, &request_for(&[tree.plain()])).expect_err("正在运行");
        assert!(matches!(error, IngestError::Conflict { .. }), "{error:?}");
        // 被拒的尝试不是没发生过：留一条 op_conflict 失败事件，也没有多出批次。
        let rejected = list_events(&other.db)
            .expect("事件")
            .into_iter()
            .filter(|event| {
                event.outcome == "failure"
                    && event
                        .detail
                        .as_ref()
                        .is_some_and(|detail| detail["error_class"] == "op_conflict")
            })
            .count();
        assert_eq!(rejected, 1, "被拒的尝试记一条 op_conflict");
        let batches = other
            .db
            .read(|view| store::count_batches(view, None))
            .expect("批次数");
        assert_eq!(batches, 1, "没有另起批次");
        // 它的批次此刻在列表里是 running，不是 interrupted。
        let list = batch_list(&other, &BatchListParams::default()).expect("列表");
        assert_eq!(list.batches[0].batch.state, codes::state::RUNNING);
        release_tx.send(()).expect("放行");
        let outcome = handle.join().expect("线程").expect("导入成功");
        assert_eq!(outcome.report.counts.imported, 30);
        assert!(!outcome.report.resumed);
    });
    // 导入完成后再跑同一个请求是新批次（完成的批次不续导）。
    let again = import(&other, &request_for(&[tree.plain()])).report;
    assert!(!again.resumed);
    assert_eq!(again.counts.duplicate, 40);
    assert_invariants(&other);
}

// REQ: ING-012
#[test]
fn ing_012_fresh_starts_a_new_batch_and_leaves_the_interrupted_one_resumable() {
    let tree = fault_tree();
    let baseline = clean_snapshot(&tree);
    let project = TestProject::new();
    let first = project.open_session();
    try_import(
        &first,
        &with_plan(&tree, crash_at(Fault::AfterGroup { group: 1 })),
    )
    .expect_err("注入的崩溃");
    drop(first);
    let session = project.open_session();
    let old_id = session
        .db
        .read(|view| store::batch_ids(view, None))
        .expect("批次")
        .remove(0);

    let mut fresh = request_for(&[tree.plain()]);
    fresh.params.fresh = true;
    let fresh_report = import(&session, &fresh).report;
    assert!(!fresh_report.resumed);
    assert_ne!(fresh_report.batch.batch_id, old_id, "--fresh 另起一个批次");
    assert_eq!(fresh_report.batch.runs, 1);
    // 前两组的内容已经在库里：新批次里它们是重复的。
    assert!(
        fresh_report.counts.duplicate >= 16,
        "{:?}",
        fresh_report.counts
    );

    // 旧批次仍然是中断的：不带 --fresh 重跑就续它。
    let list = batch_list(&session, &BatchListParams::default()).expect("列表");
    let old = list
        .batches
        .iter()
        .find(|summary| summary.batch.batch_id == old_id)
        .expect("旧批次");
    assert_eq!(old.batch.state, codes::state::INTERRUPTED);
    let resumed = import(&session, &request_for(&[tree.plain()])).report;
    assert!(resumed.resumed);
    assert_eq!(resumed.batch.batch_id, old_id);
    assert_eq!(resumed.counts.imported + resumed.counts.duplicate, 40);
    assert_eq!(
        snapshot(&session).documents,
        baseline.documents,
        "文档集合不受影响"
    );
    assert_invariants(&session);
}

// REQ: ING-012
#[test]
fn ing_012_a_changed_request_is_not_the_same_request_and_does_not_resume() {
    let tree = fault_tree();
    let project = TestProject::new();
    let first = project.open_session();
    try_import(
        &first,
        &with_plan(&tree, crash_at(Fault::AfterGroup { group: 0 })),
    )
    .expect_err("注入的崩溃");
    drop(first);
    let session = project.open_session();
    // 同样的根、不同的过滤条件：规范化请求不同，不是同一个请求。
    let mut other = request_for(&[tree.plain()]);
    other.params.exclude = vec!["*.log".to_string()];
    let report = import(&session, &other).report;
    assert!(!report.resumed);
    // 这个批次是新批次；中断的那个仍在。
    let list = batch_list(&session, &BatchListParams::default()).expect("列表");
    assert_eq!(list.total, 2);
    // 而 io_threads 与 max_items、fresh 不参与请求的身份：线程数不同仍是同一个请求。
    let mut threads = request_for(&[tree.plain()]);
    threads.config.io_threads = Some(2);
    threads.params.max_items = Some(5);
    let resumed = import(&session, &threads).report;
    assert!(resumed.resumed, "线程数与列出条数不改变请求的身份");
}
