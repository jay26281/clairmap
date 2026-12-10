//! 强杀进程的黑盒测试（ING-012 断点续导、NFR-005 崩溃一致性；设计第 6.8 节、第 13 节）。
//!
//! 真实的 `clairmap import` 子进程在随机时刻被杀（Windows 是 `TerminateProcess`，Unix 是 `SIGKILL`：进程没有任何收尾机会），
//! 重复 10 次，再用同一条命令重跑：结果必须与同一份资料一次完成的基线一致（规范化后的 `(相对路径, 文档 ID)` 集合与各状态总数），
//! 每次被杀之后项目库都还能打开、数据目录里没有明文。基线与被杀的运行共用同一份初始化后的环境副本（项目密钥相同），
//! 所以同样的内容得到同样的文档 ID，可以逐项比较。
//!
//! 命令行里没有公开的一致性检查入口（`check::consistency` 是核心内部的，接入 `doctor` 在切片 11），
//! 所以这里用外部能观察到的等价证据：`doctor` 在沙箱以外无错误级发现；对象文件数等于文档数（没有缺失，也没有孤儿）；
//! 暂存目录里只有被杀的进程留下的半截 `.tmp` 密文（导入开始时只清扫过期 60 秒以上、且拿得到锁的暂存文件，免得误删别的进程正在写的）；
//! 再导入一遍全部是重复、没有任何自愈重写。核心里的故障注入测试（`modules/ingest/tests/fault.rs`）
//! 逐点覆盖 F1–F12 并跑完整的一致性检查。
//!
//! 强杀的时刻与等待按基线（同一份资料一次完成）用时的比例定（起步阶段 3%–10%，机器快慢都适用）。
//!
//! 续导的每一轮要先重新遍历、复核最近完成的条目，才能进入新的提交，这段启动耗时随已完成的条目数增长；预算若比它短，
//! 后半程的每一轮都会杀在启动阶段，进度原地踏步，“强杀十次”就名不副实。所以杀的时机按**上一轮续导的启动耗时**自适应：
//! 十轮里第 0、3、6、9 轮按设计杀在起步阶段（遍历、建批次、第一组提交之前，等待时间以上一轮的启动耗时为上限），
//! 其余各轮轮询 `batch list`，等进度比上一轮被杀时**增长**（这才说明续导越过了启动与复核、有了新提交；耐心也按上一轮的
//! 启动耗时放宽，续导排在前面的大文件要先写完才能提交后面的），再多跑一小段随机时间才杀。
//! 每轮被杀之后量到的进度比上一轮增长才算“有新提交之后被杀”；断言至少四轮如此（[`MIN_KILLED_AFTER_PROGRESS`]），
//! 而不只是杀到了运行中的进程。资料树按这台机器的速度放大（[`MIN_BASELINE_MS`]），免得快机器上十轮跑完整个导入。

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Child;
use std::thread;
use std::time::{Duration, Instant};

use common::{
    Sandbox, find_plaintext, marker, object_count, path_arg, random_in, staging_count, write_file,
};
/// 强杀的次数。
const KILLS: usize = 10;

/// 十轮里至少这么多轮要在“已有新提交”（被杀之后量到的进度比上一轮被杀时增长）之后才被杀，而不是杀在续导的启动阶段。
/// 第 0、3、6、9 轮按设计杀在起步阶段，其余六轮都等到进度增长，这里要求至少四轮真的做到（让出一点余量给太快先结束的情形）。
const MIN_KILLED_AFTER_PROGRESS: usize = 4;

/// 基线（同一份资料一次完成）至少要用这么久：轮询进度要开一个 clairmap 进程（几百毫秒），这个延迟是绝对时间，
/// 机器太快时一次轮询就能让导入多跑一大截，十轮会把整个导入跑完，杀不出“中途”。
/// 基线更短就把资料树放大一倍重来（最多放大到 8 倍）。
const MIN_BASELINE_MS: u64 = 8_000;

/// 资料树的缺省规模：子目录个数（每个目录 40 个小文件）。
const TREE_DIRS: u32 = 50;

/// 造一棵够大、够慢的资料树：`dirs`（缺省 [`TREE_DIRS`]，机器太快时放大）个子目录里各 40 个小文件（每第七个与别处内容相同，
/// 造出重复），两个超过 4 MiB 的大文件（走两遍读取的路径，放在第 15 个目录里，所以目录至少 16 个），空文件，一个隐藏文件。
/// 每个文件都含同一个明文标记。返回（文件总数，明文标记）。
fn build_tree_with(root: &Path, dirs: u32) -> (u64, String) {
    assert!(dirs >= 16, "至少 16 个目录：大文件放在 目录15");
    let mark = marker("KILLTEST-PLAIN");
    let mut total = 0u64;
    for dir in 0..dirs {
        for file in 0..40u32 {
            let rel = format!("目录{dir:02}/文件{file:03}.txt");
            let body = if file % 7 == 3 {
                // 与别的目录里的同序号文件内容相同：重复
                format!("{mark} 共享内容 {}\n", file / 7)
            } else {
                let repeat = 20 + (dir * 40 + file) % 400;
                format!("{mark} 目录 {dir} 文件 {file}\n").repeat(repeat as usize)
            };
            write_file(root, &rel, body.as_bytes());
            total += 1;
        }
    }
    for index in 0..2u32 {
        let mut big = Vec::with_capacity(5 * 1024 * 1024 + 64);
        let line = format!("{mark} 大文件 {index} 的一行内容\n");
        while big.len() < 5 * 1024 * 1024 {
            big.extend_from_slice(line.as_bytes());
        }
        write_file(root, &format!("目录15/大文件{index}.bin"), &big);
        total += 1;
    }
    write_file(root, "目录07/空文件.dat", b"");
    write_file(
        root,
        "目录08/.隐藏.env",
        format!("{mark} TOKEN=abc").as_bytes(),
    );
    total += 2;
    (total, mark)
}

/// 所有导入批次已处理的条目数（新增、重复、跳过、失败之和）：被杀的运行已提交的前缀不会回退，所以单调不减。
/// 命令失败（库正忙）按“这次没读到”处理。
fn progress(sandbox: &Sandbox) -> Option<u64> {
    let run = sandbox.run(&["batch", "list", "--json", "--limit", "50"]);
    if run.code != 0 {
        return None;
    }
    let batches = run.data()["batches"].clone();
    Some(
        batches
            .as_array()?
            .iter()
            .flat_map(|entry| {
                ["imported", "duplicate", "skipped", "failed"]
                    .into_iter()
                    .filter_map(move |key| entry["counts"][key].as_u64())
            })
            .sum(),
    )
}

/// 杀掉子进程并等它退出；返回它被杀时是否还在运行（已经自己结束的不算被杀）。
fn kill(child: &mut Child) -> bool {
    let running = child.try_wait().expect("查询子进程").is_none();
    if running {
        let _ = child.kill();
    }
    let _ = child.wait();
    running
}

fn import_args(root: &str) -> Vec<&str> {
    // `--no-parse`：这个用例考的是导入的强杀与续导（ING-012、NFR-005）。自动解析在批次提交之后才开始，与导入的
    // 续导无关；而构建目录里恰好有一份 `runtime/clairmap-worker`（例如按安装后的布局摆放过一个 worker）时，每次导入都会
    // 接着解析全部文档，基线耗时里绝大部分是解析，强杀时刻（按基线的比例定）就落在导入已经提交完毕之后，
    // “至少一半的轮次要真的杀到运行中的导入”这条断言反而过不了。关掉它，用例只测导入本身。
    vec![
        "import",
        root,
        "--recursive",
        "--json",
        "--max-items",
        "10000",
        "--no-parse",
        "--quiet",
    ]
}

/// 批次里每个条目的（相对导入根的路径 → (状态, 文档 ID)）。
fn normalized(sandbox: &Sandbox, batch: &str, root: &Path) -> BTreeMap<String, (String, String)> {
    // 快机器上资料树会放大到 400 个目录、一万六千多个条目，超过 `batch show` 每页的上限（10000）：按页取全。
    let mut items: Vec<serde_json::Value> = Vec::new();
    loop {
        let offset = items.len().to_string();
        let data = sandbox.json_data(&[
            "batch", "show", batch, "--limit", "10000", "--offset", &offset,
        ]);
        let page = data["items"].as_array().expect("条目列表").clone();
        let total = data["page"]["total"].as_u64().expect("条目总数") as usize;
        let fetched = page.len();
        items.extend(page);
        if fetched == 0 || items.len() >= total {
            assert_eq!(items.len(), total, "条目要全部取到");
            break;
        }
    }
    let prefix = path_arg(root);
    items
        .iter()
        .filter(|item| item["entry"] == "file")
        .map(|item| {
            let path = item["path"].as_str().expect("路径");
            let rel = path
                .strip_prefix(&prefix)
                .unwrap_or_else(|| panic!("条目路径应在导入根之下：{path}"))
                .trim_start_matches(['\\', '/'])
                .replace('\\', "/");
            (
                rel,
                (
                    item["status"].as_str().expect("状态").to_string(),
                    item["document_id"].as_str().unwrap_or("").to_string(),
                ),
            )
        })
        .collect()
}

fn totals(map: &BTreeMap<String, (String, String)>) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for (status, _) in map.values() {
        *counts.entry(status.clone()).or_insert(0) += 1;
    }
    counts
}

/// 一次强杀测试的环境：被杀的运行（`sandbox`）、同一份资料一次完成的基线结果，以及基线用了多久。
struct Scenario {
    sandbox: Sandbox,
    tree: PathBuf,
    root: String,
    files: u64,
    mark: String,
    expected: BTreeMap<String, (String, String)>,
    expected_totals: BTreeMap<String, usize>,
    base_ms: u64,
}

/// 造 `dirs` 个目录的资料树，初始化，再复制环境跑一遍基线：一次完成，同时量出这台机器导入这棵树要多久
/// （强杀的时刻按它的比例定，机器快慢都适用）。基线与被杀的运行共用项目密钥，同样内容得到同样的文档 ID。
fn prepare(dirs: u32) -> Scenario {
    let sandbox = Sandbox::new("kill");
    let tree = sandbox.src().join("资料树");
    let (files, mark) = build_tree_with(&tree, dirs);
    let root = path_arg(&tree);
    // 初始化之后复制环境：基线与被杀的运行共用项目密钥，同样内容得到同样的文档 ID。
    sandbox.init();
    let baseline = sandbox.duplicate("kill-baseline");

    let started = Instant::now();
    let clean = baseline.run(&import_args(&root)).success().data();
    let base_ms = started.elapsed().as_millis() as u64;
    let clean_batch = clean["batch"]["batch_id"]
        .as_str()
        .expect("批次 ID")
        .to_string();
    let expected = normalized(&baseline, &clean_batch, &tree);
    assert_eq!(expected.len() as u64, files, "基线导入了全部文件");
    let expected_totals = totals(&expected);
    assert!(
        expected_totals.get("duplicate").copied().unwrap_or(0) > 100,
        "样本里要有足够多的重复：{expected_totals:?}"
    );
    Scenario {
        sandbox,
        tree,
        root,
        files,
        mark,
        expected,
        expected_totals,
        base_ms,
    }
}

#[test]
fn slow_ci_ing_012_and_nfr_005_killed_imports_resume_to_the_same_result_as_a_clean_run() {
    // 强杀的节奏里有按绝对时间算的部分（等分组提交的窗口），基线太快说明这台机器上树太小：放大一倍重来。
    let mut dirs = TREE_DIRS;
    let scenario = loop {
        let scenario = prepare(dirs);
        if scenario.base_ms >= MIN_BASELINE_MS || dirs >= TREE_DIRS * 8 {
            break scenario;
        }
        eprintln!(
            "基线只用了 {} ms（不足 {MIN_BASELINE_MS} ms），{dirs} 个目录的资料树放大一倍重来",
            scenario.base_ms
        );
        dirs *= 2;
    };
    let Scenario {
        sandbox,
        tree,
        root,
        files,
        mark,
        expected,
        expected_totals,
        base_ms,
    } = scenario;
    eprintln!("资料树 {dirs} 个目录、{files} 个文件，基线（一次完成）用时 {base_ms} ms");

    // 被杀的运行：每轮启动一次导入，在随机的时刻杀掉。
    let project = sandbox.project_dir();
    let mut interrupted = 0;
    // 其中被杀时已有新提交的轮数：被杀之后量到的进度比上一轮被杀时增长（被杀的进程不会再提交，所以这就是被杀那一刻的进度）。
    let mut killed_after_progress = 0;
    let mut last_progress = 0u64;
    let mut last_docs = 0u64;
    // 上一轮续导从启动到出现新提交用了多久（毫秒）：续导要先重新遍历、复核最近完成的条目，还要等排在前面的慢条目
    // （如大文件）写完才能提交后面的，这段耗时随已完成的条目数增长。预算与等待的上限都按它定，
    // 免得后半程每一轮都杀在启动阶段、进度原地踏步。
    let mut startup_ms = 0u64;
    // 起步阶段的最短等待，以及“出现新提交之后再多跑一小段”的随机部分：都是基线用时的比例，快慢机器通用。
    let low = (base_ms * 3 / 100).max(50);
    let high = (base_ms * 10 / 100).max(low);
    // 实际跑了几轮：慢机器上每轮推进得多，导入可能不到 KILLS 轮就跑完。
    let mut rounds = 0;
    for round in 0..KILLS {
        rounds += 1;
        let mut child = sandbox.spawn_detached(&import_args(&root));
        let spawned = Instant::now();
        if round % 3 == 0 {
            // 起步阶段随便哪个时刻：遍历、建批次、第一组提交之前都可能被杀。等待时间的上限取基线的 10% 与
            // 上一轮的启动耗时中较大的一个，这样杀的点能落在较慢的续导启动里（遍历、复核）。
            thread::sleep(Duration::from_millis(random_in(low, high.max(startup_ms))));
        } else {
            // 轮询 `batch list` 的进度，等它比上一轮被杀时增长：这才说明续导越过了启动与复核、有了新提交。
            // 耐心按上一轮的启动耗时放宽（至少 20 秒、基线的两倍）；等不到就照杀，由末尾的断言发现。
            let patience = Duration::from_millis((startup_ms * 4).max(base_ms * 2).max(20_000));
            let mut reached = false;
            while spawned.elapsed() < patience && child.try_wait().expect("查询子进程").is_none()
            {
                if progress(&sandbox).is_some_and(|seen| seen > last_progress) {
                    reached = true;
                    break;
                }
            }
            if reached {
                startup_ms = spawned.elapsed().as_millis() as u64;
                // 再多跑一小段随机时间：被杀的点落在流水线的不同位置（读取、加密写入、提交之前）。
                thread::sleep(Duration::from_millis(random_in(low / 4, low)));
            }
        }
        let killed = kill(&mut child);
        if killed {
            interrupted += 1;
        }

        // 被杀之后：项目库打得开，已提交的进展不回退，库里有行的文档对象都在盘上（对象数不少于文档数）。
        let seen =
            progress(&sandbox).unwrap_or_else(|| panic!("第 {round} 轮被杀后 batch list 应能读库"));
        assert!(
            seen >= last_progress,
            "第 {round} 轮：进展不得回退（{seen} < {last_progress}）"
        );
        let grew = killed && seen > last_progress;
        if grew {
            killed_after_progress += 1;
        }
        last_progress = seen;
        let docs = sandbox.json_data(&["doc", "list", "--limit", "1"])["page"]["total"]
            .as_u64()
            .expect("文档总数");
        assert!(docs >= last_docs, "第 {round} 轮：文档数不得回退");
        last_docs = docs;
        eprintln!(
            "第 {round} 轮：{}，已处理 {seen}/{files}，文档 {docs}，对象 {}，续导的启动耗时 {startup_ms} ms",
            match (killed, grew) {
                (true, true) => "有新提交之后才被杀",
                (true, false) => "杀在启动阶段（这一轮没有新提交）",
                (false, _) => "导入已自行结束",
            },
            object_count(&project)
        );
        assert!(
            object_count(&project) as u64 >= docs,
            "第 {round} 轮：库里有 {docs} 个文档，盘上只有 {} 个对象",
            object_count(&project)
        );
        // 被杀的进程留下的暂存文件、预写日志与临时目录里没有明文标记。
        for (label, dir) in [("数据目录", sandbox.data()), ("临时目录", sandbox.tmp())] {
            assert_eq!(
                find_plaintext(&dir, &[mark.as_str()]),
                Vec::<String>::new(),
                "第 {round} 轮被杀后{label}里不得有明文"
            );
        }
        if seen >= files {
            break;
        }
    }
    // 跑满 KILLS 轮时至少一半要杀到运行中的导入；不到 KILLS 轮就跑完了（慢机器上每轮推进得多），则最后一轮之前
    // 每一轮都必须杀到运行中的导入。两种情形下“有新提交之后才被杀”的轮数都另由下一条断言把关。
    let required = if rounds < KILLS {
        rounds - 1
    } else {
        KILLS / 2
    };
    assert!(
        interrupted >= required,
        "杀到运行中的导入的轮次不够（{interrupted}/{rounds}，至少 {required}）；资料树太小或机器太快时调大 TREE_DIRS 或 MIN_BASELINE_MS"
    );
    assert!(
        killed_after_progress >= MIN_KILLED_AFTER_PROGRESS,
        "至少 {MIN_KILLED_AFTER_PROGRESS} 轮要在进度比上一轮增长（有新提交）之后才被杀，实际 {killed_after_progress}/{KILLS}；\
         续导的启动耗时可能比等待的耐心还长，或者续导没有推进"
    );

    // 被杀的运行留下的只有一个批次（批次行在一个事务里建好，要么有要么没有）。
    let listing = sandbox.json_data(&["batch", "list", "--kind", "all"]);
    assert_eq!(
        listing["total"].as_u64(),
        Some(1),
        "被杀的运行与续导共用同一个批次"
    );
    let batch = listing["batches"][0]["batch"]["batch_id"]
        .as_str()
        .expect("批次 ID")
        .to_string();
    let was_done = listing["batches"][0]["batch"]["state"] == "done";

    // 用同一条命令重跑：续导，直到完成。
    let rerun = sandbox.run(&import_args(&root)).success().data();
    if was_done {
        // 最后一次恰好在批次置为完成之后、进程收尾之前被杀（设计的 F7）：数据已完整，重跑是新批次，全部是重复。
        eprintln!("最后一次被杀时批次已完成：重跑是新批次");
        assert!(rerun["resumed"].as_bool() != Some(true));
        assert_eq!(
            rerun["counts"]["imported"].as_u64(),
            Some(0),
            "{}",
            rerun["counts"]
        );
    } else {
        assert_eq!(rerun["resumed"], true, "重跑应续接中断的批次");
        assert_eq!(
            rerun["batch"]["batch_id"],
            batch.as_str(),
            "续接的是同一个批次"
        );
        assert!(rerun["batch"]["runs"].as_u64() >= Some(2));
    }
    let finished = sandbox.json_data(&["batch", "show", &batch, "--limit", "1"]);
    assert_eq!(finished["batch"]["state"], "done");
    assert_eq!(
        finished["counts"]["files_seen"].as_u64(),
        Some(files),
        "{}",
        finished["counts"]
    );
    assert_eq!(finished["counts"]["failed"].as_u64(), Some(0));
    assert_eq!(finished["counts"]["skipped"].as_u64(), Some(0));

    // 与一次完成的基线逐项一致：文件集合、文档 ID、各状态的归属与总数。
    let actual = normalized(&sandbox, &batch, &tree);
    assert_eq!(actual.len(), expected.len());
    let missing: BTreeSet<_> = expected
        .keys()
        .filter(|key| !actual.contains_key(*key))
        .collect();
    assert!(missing.is_empty(), "续导后缺少条目：{missing:?}");
    let different: Vec<_> = expected
        .iter()
        .filter(|(key, value)| actual.get(*key) != Some(*value))
        .map(|(key, value)| (key.clone(), value.clone(), actual.get(key).cloned()))
        .take(5)
        .collect();
    assert!(
        different.is_empty(),
        "与基线不一致的条目（至多列 5 个）：{different:?}"
    );
    assert_eq!(totals(&actual), expected_totals, "各状态总数应与基线一致");

    // 一致性的外部证据：文档集合与基线相同，对象数等于文档数，暂存为空，环境自检无错误级发现。
    let documents: BTreeSet<&str> = actual.values().map(|(_, id)| id.as_str()).collect();
    let baseline_documents: BTreeSet<&str> = expected.values().map(|(_, id)| id.as_str()).collect();
    assert_eq!(documents, baseline_documents);
    let listing = sandbox.json_data(&["doc", "list", "--limit", "1"]);
    assert_eq!(
        listing["page"]["total"].as_u64(),
        Some(documents.len() as u64)
    );
    let project = sandbox.project_dir();
    assert_eq!(
        object_count(&project),
        documents.len(),
        "每个文档一个对象：没有缺失，也没有孤儿"
    );
    // 被杀的进程留下的半截暂存文件只含密文，名称是 `<UUID>.tmp`；导入开始时只清扫过期（60 秒以上、且拿得到锁）的暂存文件，
    // 免得误删别的进程正在写的文件，所以刚留下的还在，无害（明文扫描已确认没有标记）。
    let leftovers = common::files_under(&project.join("staging"));
    assert!(
        leftovers
            .iter()
            .all(|file| file.extension().is_some_and(|ext| ext == "tmp")),
        "暂存目录里只应有 .tmp 残留：{leftovers:?}"
    );
    eprintln!(
        "暂存目录残留 {} 个半截文件（一分钟后的下一次导入会清扫）",
        staging_count(&project)
    );
    for document in documents.iter().take(25) {
        let shown = sandbox.json_data(&["doc", "show", document]);
        assert!(
            shown["object"]["stored_size"].as_u64() > Some(0),
            "{document} 应有加密对象"
        );
    }
    sandbox
        .run(&["doctor", "--json"])
        .doctor_clean_outside_sandbox();
    // 再导入一遍：全部是重复，没有任何对象需要自愈重写。
    let again = sandbox.run(&import_args(&root)).success().data();
    assert_eq!(
        again["counts"]["imported"].as_u64(),
        Some(0),
        "{}",
        again["counts"]
    );
    assert_eq!(again["counts"]["failed"].as_u64(), Some(0));
    assert_eq!(
        again["counts"]["repaired"].as_u64(),
        Some(0),
        "没有对象缺失或损坏"
    );
    assert!(
        !again["resumed"].as_bool().unwrap_or(false),
        "已完成的批次不续导，重跑是新批次"
    );
    // 全程之后，数据目录与临时目录里仍然没有明文。
    for dir in [sandbox.data(), sandbox.tmp()] {
        assert_eq!(find_plaintext(&dir, &[mark.as_str()]), Vec::<String>::new());
    }
}

/// 冲突场景最多试几次：第一个导入在第二次尝试之前就结束了（机器太快），资料树放大一倍重试。
const CONFLICT_ATTEMPTS: u32 = 4;

/// 一次冲突尝试的结果。
enum Conflict {
    /// 第二次运行得到了 CONFLICT（退出码 4），第一个导入也完整结束了：断言都已通过。
    Verified,
    /// 第一个导入在第二次尝试能碰到它之前就结束了：这次没有验证到任何东西，要放大资料树重试。
    TooFast,
}

/// 用 `dirs` 个目录的资料树试一次：第一个进程开始导入，等它已有进展，再用同一条命令启动第二次。
/// 第一个进程在第二次运行结果出来之前结束，就返回 [`Conflict::TooFast`]；其余的不符合预期都直接 panic。
fn conflict_attempt(dirs: u32) -> Conflict {
    let sandbox = Sandbox::new("conflict");
    let tree = sandbox.src().join("资料树");
    let (files, _) = build_tree_with(&tree, dirs);
    let root = path_arg(&tree);
    sandbox.init();

    let mut first = sandbox.spawn_detached(&import_args(&root));
    // 等到第一个进程已经建好批次、开始提交；它在此之前就结束了，说明资料树对这台机器太小。
    let deadline = Instant::now() + Duration::from_secs(120);
    let mut started = false;
    while Instant::now() < deadline && first.try_wait().expect("查询子进程").is_none() {
        if progress(&sandbox).is_some_and(|seen| seen > 0) {
            started = true;
            break;
        }
    }
    if !started {
        match first.try_wait().expect("查询子进程") {
            Some(status) => {
                assert!(status.success(), "第一个导入失败了：{status:?}");
                return Conflict::TooFast;
            }
            None => {
                let _ = first.kill();
                let _ = first.wait();
                panic!("第一个导入在 120 秒内没有任何进展");
            }
        }
    }

    // 同一条命令再来一次：第一个批次正在另一个进程里运行，不能被续导 → CONFLICT（退出码 4），什么也不改。
    let second = sandbox.run(&import_args(&root));
    if second.code != 4 {
        // 只有第一个进程已经结束，第二次才可能不是 CONFLICT（它会开一个新批次，全部是重复）；
        // 第一个进程仍在运行却没有得到 CONFLICT，是真正的缺陷，不是机器太快。
        assert!(
            first.try_wait().expect("查询子进程").is_some(),
            "第一个导入仍在运行，第二次运行应得到 CONFLICT（退出码 4）\n标准输出：{}\n标准错误：{}",
            second.stdout,
            second.stderr
        );
        let status = first.wait().expect("等第一个导入结束");
        assert!(status.success(), "第一个导入不受第二次尝试影响：{status:?}");
        return Conflict::TooFast;
    }
    assert_eq!(second.error_code(), "CONFLICT", "{}", second.stdout);
    assert!(
        second.stdout.contains("--fresh"),
        "提示等它结束后重跑，或加 --fresh：{}",
        second.stdout
    );
    let status = first.wait().expect("等第一个导入结束");
    assert!(status.success(), "第一个导入不受第二次尝试影响：{status:?}");

    // 第一个导入完整结束：全部文件入库，只有一个批次（CONFLICT 的第二次什么也没改）。
    let batches = sandbox.json_data(&["batch", "list", "--kind", "all"]);
    assert_eq!(batches["total"].as_u64(), Some(1));
    assert_eq!(
        batches["batches"][0]["counts"]["files_seen"].as_u64(),
        Some(files)
    );
    assert_eq!(batches["batches"][0]["batch"]["state"], "done");
    Conflict::Verified
}

/// CLI 层的冲突检查（CONFLICT、退出码 4、`--fresh` 提示）只靠这个真实进程的竞态测试：第一个进程不能在第二次尝试之前
/// 就结束而让测试静默通过。所以第一个进程太快先结束时，资料树放大一倍重试（最多 [`CONFLICT_ATTEMPTS`] 次），
/// 仍然碰不到就让测试失败，而不是跳过。核心层的互斥逻辑另由 `fault.rs` 里栅栏控制的测试确定性地覆盖。
#[test]
fn slow_ci_ing_012_a_batch_still_running_in_another_process_is_not_resumed_by_a_second_run() {
    for attempt in 0..CONFLICT_ATTEMPTS {
        let dirs = TREE_DIRS << attempt;
        match conflict_attempt(dirs) {
            Conflict::Verified => return,
            Conflict::TooFast => eprintln!(
                "第 {attempt} 次尝试：{dirs} 个目录的资料树对这台机器太小，第一个导入在第二次尝试之前就结束了，放大后重试"
            ),
        }
    }
    panic!(
        "资料树放大到 {} 个目录，第一个导入仍然在第二次尝试之前就结束，没有验证到“同一批次正在另一进程运行时得到 CONFLICT”；\
         这是冲突检查在 CLI 层唯一的真实进程证据，不能当作通过",
        TREE_DIRS << (CONFLICT_ATTEMPTS - 1)
    );
}
