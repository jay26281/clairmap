//! 多个进程同时导入同一个项目（NFR-005、ING-012；ADR-0032 第 6 条“同一项目可有多个导入并行”）。
//!
//! 线程里的并发测试覆盖不了进程之间的 SQLite 写锁竞争：SQLite 的忙处理器不公平，几个进程轮流提交时，某个进程的组事务可能
//! 连续等不到写锁。修复前（组提交只重试三次，每次最多等 5 秒）4 个进程各导入 2000 多个文件，常有 1–3 个在二三十秒后以
//! `db_busy` 中止；现在忙时在 5 分钟期限内带抖动退避持续重试，全部成功。
//!
//! 子进程就是当前测试可执行文件自己：父测试用 `--exact` 只运行 [`nfr_005_multi_process_import_child_entry`]，
//! 并用环境变量告诉它数据目录、密钥目录、要导入的目录与来源标签（来源不同，请求键不同，各自一个批次）。
//! 普通的测试运行里没有角色环境变量，子进程入口直接返回。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use clairmap_contracts::audit::Via;
use clairmap_contracts::config::ImportConfig;
use clairmap_contracts::ingest::{BatchKindFilter, BatchListParams, ImportParams, codes};
use clairmap_contracts::system::PathSource;

use super::pipeline::{request_for, try_import};
use crate::modules::ingest::test_support::TestProject;
use crate::modules::ingest::{ImportRequest, batch_list};
use crate::modules::project::open_session_for_write;
use crate::paths::{Locations, ResolvedDir};

const ROLE: &str = "CLAIRMAP_ING_TEST_ROLE";
const ROOT: &str = "CLAIRMAP_ING_TEST_ROOT";
const SOURCE_DIR: &str = "CLAIRMAP_ING_TEST_SRC";
const LABEL: &str = "CLAIRMAP_ING_TEST_LABEL";
const CHILD_TEST: &str =
    "modules::ingest::tests::multiprocess::nfr_005_multi_process_import_child_entry";

/// 进程数与每个进程导入的文件数（互不相同）。规模取到足以让修复前的代码在本机复现失败。
const PROCESSES: usize = 4;
const FILES_PER_PROCESS: usize = 2000;

/// 子进程入口：打开同一个数据目录、同一个默认项目，递归导入给定目录，失败则 panic（退出码非零）。
#[test]
fn nfr_005_multi_process_import_child_entry() {
    let Ok(role) = std::env::var(ROLE) else {
        return;
    };
    assert_eq!(role, "import", "未知的子进程角色");
    let root = PathBuf::from(std::env::var(ROOT).expect("根目录"));
    let source = PathBuf::from(std::env::var(SOURCE_DIR).expect("源目录"));
    let label = std::env::var(LABEL).expect("来源标签");
    let locations = Locations {
        key_dir: ResolvedDir {
            path: root.join("keys"),
            source: PathSource::Argument,
        },
        data_dir: ResolvedDir {
            path: root.join("data"),
            source: PathSource::Argument,
        },
    };
    let (runtime, _) = crate::runtime::open(&locations, Via::Cli).expect("子进程：打开运行时");
    let session = open_session_for_write(&runtime.project_env(), &runtime.default_project_id)
        .expect("子进程：打开项目");
    let request = ImportRequest::new(
        ImportParams {
            paths: vec![source.to_string_lossy().into_owned()],
            recursive: true,
            source: Some(label),
            ..ImportParams::default()
        },
        ImportConfig::default(),
    );
    let outcome = try_import(&session, &request)
        .unwrap_or_else(|error| panic!("子进程：导入失败：{error}（类别 {}）", error.class()));
    assert_eq!(outcome.report.counts.failed, 0, "子进程：没有失败的条目");
    assert_eq!(
        outcome.report.counts.imported + outcome.report.counts.duplicate,
        FILES_PER_PROCESS as u64,
        "子进程：每个文件都处理了"
    );
}

fn spawn_child(root: &Path, source: &Path, label: &str) -> Child {
    Command::new(std::env::current_exe().expect("测试可执行文件"))
        .args(["--exact", CHILD_TEST, "--test-threads=1", "--nocapture"])
        .env(ROLE, "import")
        .env(ROOT, root)
        .env(SOURCE_DIR, source)
        .env(LABEL, label)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("启动子进程")
}

/// 一个目录里的 `FILES_PER_PROCESS` 个小文件，内容互不相同（每个进程、每个文件各有自己的编号）。
fn write_files(dir: &Path, process: usize) {
    for index in 0..FILES_PER_PROCESS {
        let sub = dir.join(format!("d{:02}", index % 20));
        if index < 20 {
            fs::create_dir_all(&sub).expect("建子目录");
        }
        // 1–20000 字节的伪随机内容（与审查里复现失败时的文件规模相当），开头是进程与文件编号，所以互不相同。
        let size = 1 + (index * 7919 + process * 104_729) % 20_000;
        let mut state = 0x9E37_79B9_7F4A_7C15_u64 ^ ((process as u64) << 32) ^ index as u64;
        let mut content = format!(
            "multi process import {process} file {index}
"
        )
        .into_bytes();
        while content.len() < size {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            content.extend_from_slice(&state.to_le_bytes());
        }
        content.truncate(size.max(40));
        fs::write(sub.join(format!("f{index:05}.bin")), content).expect("写文件");
    }
}

// REQ: NFR-005
#[test]
fn slow_ci_nfr_005_four_processes_importing_into_one_project_all_succeed() {
    let project = TestProject::new();
    let sources = tempfile::Builder::new()
        .prefix("clairmap-mp-src-")
        .tempdir()
        .expect("临时目录");
    let dirs: Vec<PathBuf> = (0..PROCESSES)
        .map(|process| {
            let dir = sources.path().join(format!("src{process}"));
            fs::create_dir_all(&dir).expect("建源目录");
            write_files(&dir, process);
            dir
        })
        .collect();

    let started = Instant::now();
    let children: Vec<Child> = dirs
        .iter()
        .enumerate()
        .map(|(process, dir)| spawn_child(&project.env.root(), dir, &format!("q{process}")))
        .collect();
    let mut failures = Vec::new();
    for (process, child) in children.into_iter().enumerate() {
        let output = child.wait_with_output().expect("等待子进程");
        if !output.status.success() {
            failures.push(format!(
                "进程 {process}：{}\n{}\n{}",
                output.status,
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ));
        }
    }
    eprintln!(
        "{PROCESSES} 个进程各导入 {FILES_PER_PROCESS} 个文件，用时 {:?}",
        started.elapsed()
    );
    assert!(
        failures.is_empty(),
        "有进程导入失败：\n{}",
        failures.join("\n---\n")
    );

    // 全部成功：4 个批次各 2000 个新增、没有失败，文档共 8000 个（内容互不相同）。
    let session = project.open_session();
    let list = batch_list(
        &session,
        &BatchListParams {
            kind: Some(BatchKindFilter::Import),
            ..BatchListParams::default()
        },
    )
    .expect("批次列表");
    assert_eq!(list.total, PROCESSES as u64);
    for summary in &list.batches {
        assert_eq!(
            summary.batch.state,
            codes::state::DONE,
            "{:?}",
            summary.batch
        );
        assert_eq!(summary.counts.imported, FILES_PER_PROCESS as u64);
        assert_eq!(summary.counts.failed, 0);
    }
    let documents = session
        .db
        .read(|view| view.query_i64("SELECT count(*) FROM ing_document", &[]))
        .expect("文档数");
    assert_eq!(documents, (PROCESSES * FILES_PER_PROCESS) as i64);
    // 同一个请求再来一遍：已完成，不是续导，也没有新增（防止子进程的结果只是“看起来成功”）。
    let again = try_import(&session, &request_for(&[dirs[0].as_path()])).expect("再导一遍");
    assert_eq!(again.report.counts.imported, 0);
    assert_eq!(again.report.counts.duplicate, FILES_PER_PROCESS as u64);
    let _ = Duration::ZERO;
}
