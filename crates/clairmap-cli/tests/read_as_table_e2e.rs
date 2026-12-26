//! 用户指定才按表格读（D201）：用生产 worker 核对指定后与同内容的 `.tsv` 一致，不指定时仍是原来的读法。

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Child;
use std::time::{Duration, Instant};

use common::{Sandbox, path_arg, sha256_hex, write_file};
use serde_json::{Value, json};

const SAMPLE: &[u8] =
    include_bytes!("../../../testdata/corpus/insurance/信息技术部/域账号导出（2026-04-30）.txt");

fn production_worker() -> Option<PathBuf> {
    let worker = std::env::var_os("CLAIRMAP_TEST_PROD_WORKER_EXE").map(PathBuf::from);
    if worker.is_none() {
        eprintln!("跳过：未设置 CLAIRMAP_TEST_PROD_WORKER_EXE");
    }
    worker
}

fn project(sandbox: &Sandbox, name: &str) -> String {
    sandbox.json_data(&[
        "project",
        "create",
        "--company-name",
        "虚构导入对照有限公司",
        "--short-name",
        "导入对照",
        "--project-name",
        name,
    ])["id"]
        .as_str()
        .expect("项目 ID")
        .to_owned()
}

fn import(
    sandbox: &Sandbox,
    project: &str,
    paths: &[&Path],
    extra: &[&str],
    imported: u64,
    duplicate: u64,
) {
    let mut options = vec!["--project", project, "--no-ocr"];
    options.extend(extra);
    let result = sandbox.import_ok(paths, &options);
    assert_eq!(result["counts"]["imported"], imported);
    assert_eq!(result["counts"]["duplicate"], duplicate);
    assert_eq!(result["counts"]["failed"], 0);
}

fn only_document(sandbox: &Sandbox, project: &str) -> String {
    let result = sandbox.json_data(&["doc", "list", "--project", project]);
    let documents = result["documents"].as_array().expect("文档清单");
    assert_eq!(documents.len(), 1, "同内容只登记一份资料");
    documents[0]["document_id"]
        .as_str()
        .expect("文档 ID")
        .to_owned()
}

fn original_text() -> String {
    assert!(SAMPLE.starts_with(&[0xFF, 0xFE]));
    let (pairs, remainder) = SAMPLE[2..].as_chunks::<2>();
    assert!(remainder.is_empty());
    let units: Vec<_> = pairs.iter().copied().map(u16::from_le_bytes).collect();
    String::from_utf16(&units).expect("原样本是带 BOM 的 UTF-16LE")
}

#[derive(Debug, PartialEq, Eq)]
struct Results {
    account_count: usize,
    annotated_lines: BTreeSet<u64>,
    findings: Vec<(String, String)>,
}

fn verify_sample(sandbox: &Sandbox, project: &str, document: &str) -> Results {
    let list = sandbox.json_data(&[
        "entity",
        "list",
        "--doc",
        document,
        "--type",
        "account",
        "--project",
        project,
        "--limit",
        "1000",
    ]);
    let account_count = list["items"].as_array().expect("账号清单").len();
    assert_eq!(account_count, 45, "原样本的账号候选数");

    let detail = sandbox.json_data(&[
        "doc",
        "show",
        document,
        "--content",
        "--limit",
        "1000",
        "--project",
        project,
    ]);
    assert_eq!(detail["parse"]["detected"], "tsv");
    assert_eq!(detail["parse"]["encoding"], "utf-16le");
    let blocks = detail["content"]["blocks"].as_array().expect("原文块");
    let original = original_text();
    let by_id: BTreeMap<_, _> = blocks
        .iter()
        .map(|block| (block["id"].as_str().expect("块 ID"), block))
        .collect();
    let mentions = sandbox.json_data(&[
        "mention",
        "list",
        "--doc",
        document,
        "--entity-type",
        "account",
        "--limit",
        "1000",
        "--project",
        project,
    ]);
    let mentions = mentions["items"].as_array().expect("账号提及");
    assert_eq!(mentions.len(), 45);

    // #360 核对的 12 条标注位于原样本第 3 至 14 行、首列。
    let rows: Vec<_> = original.lines().collect();
    let manifest: Value = serde_json::from_str(include_str!(
        "../../../testdata/corpus/insurance/manifest.json"
    ))
    .expect("保险语料标注");
    let annotated_accounts: BTreeSet<_> = manifest["files"][43]["planted"]
        .as_array()
        .expect("原样本的埋入标注")
        .iter()
        .filter(|item| item["type"] == "account")
        .take(12)
        .map(|item| item["value"].as_str().expect("标注账号"))
        .collect();
    assert_eq!(annotated_accounts.len(), 12);
    let mut annotated_lines = BTreeSet::new();
    for mention in mentions {
        let block_id = mention["block_id"].as_str().expect("提及块 ID");
        let block = by_id[block_id];
        let line = block["locator"]["line_start"].as_u64().expect("原文行号");
        let raw = mention["raw"].as_str().expect("提及文本");
        assert!(
            rows[line as usize - 1].split('\t').next() == Some(raw),
            "提及应落在对应行的首列"
        );
        if (3..=14).contains(&line) {
            assert!(annotated_accounts.contains(raw), "提及应命中该行的账号标注");
            annotated_lines.insert(line);
        }
        assert_eq!(block["kind"]["type"], "table_cell");
        assert_eq!(block["kind"]["column"], 0);
        let source_span = &block["locator"]["source_span"];
        let start = source_span["start"].as_u64().expect("原文区间起点") as usize;
        let end = source_span["end"].as_u64().expect("原文区间终点") as usize;
        assert!(original.get(start..end) == Some(raw), "区间应对回首列原文");
        let located = sandbox.json_data(&[
            "doc",
            "locate",
            document,
            "--mention",
            mention["id"].as_str().expect("提及 ID"),
            "--project",
            project,
        ]);
        assert_eq!(located["state"], "exact", "第 {line} 行");
        let window = &located["windows"][0];
        assert_eq!(window["location"]["block_id"], block_id);
        assert_eq!(window["ranges"][0], mention["span"]);
        assert!(window["excerpt"]["text"].as_str() == Some(raw));
    }
    assert_eq!(annotated_lines, (3..=14).collect());

    sandbox.json_data(&["finding", "run", "--all", "--project", project]);
    let findings = sandbox.json_data(&["finding", "list", "--doc", document, "--project", project]);
    let mut findings: Vec<_> = findings["items"]
        .as_array()
        .expect("发现清单")
        .iter()
        .map(|finding| {
            (
                finding["type"].as_str().expect("发现类型").to_owned(),
                finding["severity"].as_str().expect("严重度").to_owned(),
            )
        })
        .collect();
    findings.sort_unstable();
    let path = sandbox.root().join(format!("evidence-{project}.json"));
    sandbox.json_data(&[
        "finding",
        "export",
        "--project",
        project,
        "--doc",
        document,
        "--rows",
        "evidence",
        "--format",
        "json",
        "--without-values",
        "--out",
        &path_arg(&path),
    ]);
    let rows: Vec<Value> = serde_json::from_slice(&std::fs::read(path).expect("读取证据导出"))
        .expect("证据导出是 JSON");
    assert!(!rows.is_empty());
    assert!(
        rows.iter().all(|row| row["unavailable"] == false),
        "现有发现的导出证据都应可用"
    );
    Results {
        account_count,
        annotated_lines,
        findings,
    }
}

/// 分隔符形状像表格、但含义不是表格的文本：（文件名、内容、不指定时识别出的格式）。
const LOOKALIKES: &[(&str, &str, &str)] = &[
    (
        "access.txt",
        "host\tapp\tall\t192.0.2.0/24\tpassword\rhostnossl\tapp\tall\t198.51.100.0/24\treject\rhostssl\tapp\tall\t203.0.113.0/24\tscram-sha-256\r",
        "text",
    ),
    (
        "environment",
        "SetEnv\tHOST\tmail\r\nSetEnv\tPORT\t25\r\nSetEnv\tMODE\tprod\r\n",
        "text",
    ),
    (
        "web-directives.txt",
        "SetEnv\tUSER\tservice\nAddType\ttext/plain\t.txt\nAddLanguage\ten\t.en\n",
        "text",
    ),
    (
        "events",
        "INFO\t1710000000.100\tmail\tlogin\nWARN\t1710000001.200\tmail\tretry\nERROR\t1710000003.001\tmail\tfailed\n",
        "text",
    ),
    (
        "accounts-small.txt",
        "Account\tDepartment\nuser.one\tSales\nuser.two\tHR\n",
        "text",
    ),
    (
        "three-columns.txt",
        "姓名\t部门\t小组\n甲\t技术\t一组\n乙\t行政\t二组\n",
        "text",
    ),
];

// REQ: PRS-002
#[test]
fn prs_002_unspecified_text_is_never_read_as_a_table() {
    let Some(worker) = production_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("read-as-unspecified", &worker);
    sandbox.init();
    let project = project(&sandbox, "不指定");
    let mut expected = BTreeMap::from([("accounts.txt", "text")]);
    let mut paths = vec![write_file(&sandbox.src(), "accounts.txt", SAMPLE)];
    for (name, content, detected) in LOOKALIKES {
        paths.push(write_file(&sandbox.src(), name, content.as_bytes()));
        expected.insert(name, detected);
    }
    let roots: Vec<_> = paths.iter().map(PathBuf::as_path).collect();
    import(&sandbox, &project, &roots, &[], roots.len() as u64, 0);
    let readings = readings(&sandbox, &project);
    assert_eq!(readings.len(), expected.len());
    for (name, detected) in expected {
        let reading = &readings[name];
        assert_eq!(reading["parse"]["detected"], detected, "{name}");
        let blocks = reading["content"]["blocks"].as_array().expect("原文块");
        assert!(
            blocks.iter().all(|block| {
                !matches!(
                    block["kind"]["type"].as_str(),
                    Some("table" | "table_row" | "table_cell")
                )
            }),
            "{name} 不应有表格块"
        );
    }
}

/// 项目里每份资料的完整读法（`doc show --content`），按首次文件名。
fn readings(sandbox: &Sandbox, project: &str) -> BTreeMap<String, Value> {
    let list = sandbox.json_data(&["doc", "list", "--project", project, "--limit", "10000"]);
    list["documents"]
        .as_array()
        .expect("文档清单")
        .iter()
        .map(|doc| {
            let id = doc["document_id"].as_str().expect("文档 ID");
            let detail = sandbox.json_data(&[
                "doc",
                "show",
                id,
                "--content",
                "--limit",
                "10000",
                "--project",
                project,
            ]);
            let name = doc["first_file_name"].as_str().expect("文件名");
            (name.to_owned(), detail)
        })
        .collect()
}

// REQ: PRS-008
#[test]
fn prs_008_specified_text_matches_the_same_tsv_in_every_order() {
    let Some(worker) = production_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("read-as-table", &worker);
    sandbox.init();
    let txt = write_file(&sandbox.src(), "accounts.txt", SAMPLE);
    let tsv = write_file(&sandbox.src(), "accounts.tsv", SAMPLE);
    let table: &[&str] = &["--read-as", "table"];
    let mut results = Vec::new();
    for (name, batches) in [
        ("只导 TXT", vec![vec![txt.as_path()]]),
        ("只导 TSV", vec![vec![tsv.as_path()]]),
        ("同批导入", vec![vec![txt.as_path(), tsv.as_path()]]),
        ("先 TXT", vec![vec![txt.as_path()], vec![tsv.as_path()]]),
        ("先 TSV", vec![vec![tsv.as_path()], vec![txt.as_path()]]),
    ] {
        let project = project(&sandbox, name);
        for (index, paths) in batches.iter().enumerate() {
            let fresh = u64::from(index == 0);
            import(
                &sandbox,
                &project,
                paths,
                table,
                fresh,
                paths.len() as u64 - fresh,
            );
        }
        let doc = only_document(&sandbox, &project);
        results.push(verify_sample(&sandbox, &project, &doc));
    }
    assert_eq!(
        results[0].findings,
        vec![("bulk_pii_exposure".into(), "low".into())]
    );
    assert!(results.iter().all(|result| *result == results[0]));
}

/// 一份资料的读法：选择、是否已按表格读、识别出的格式、块的摘要（不含代次与任务）。
fn choice_and_content(sandbox: &Sandbox, project: &str) -> BTreeMap<String, Value> {
    readings(sandbox, project)
        .into_iter()
        .map(|(name, detail)| {
            let blocks = detail["content"]["blocks"].to_string();
            (
                name,
                json!([
                    detail["read_as"]["choice"],
                    detail["read_as"]["applied"],
                    detail["read_as"]["waiting"],
                    detail["parse"]["detected"],
                    sha256_hex(blocks.as_bytes()),
                ]),
            )
        })
        .collect()
}

/// 一批登记与读完的份数；库正忙时读不到。
fn batch_progress(sandbox: &Sandbox, project: &str, batch: &str) -> Option<(u64, u64)> {
    let run = sandbox.run(&[
        "batch",
        "show",
        batch,
        "--project",
        project,
        "--limit",
        "1",
        "--json",
    ]);
    if run.code != 0 {
        return None;
    }
    let data = run.data();
    let sum = &data["read_as"];
    let registered = sum["registered"].as_u64()?;
    Some((registered, registered - sum["pending"].as_u64()?))
}

/// 等到 `ready` 成立就杀掉进程；进程先自己结束的返回 `None`，否则返回被杀之后量到的进度。
fn kill_when(
    sandbox: &Sandbox,
    project: &str,
    batch: &str,
    child: &mut Child,
    ready: impl Fn((u64, u64)) -> bool,
) -> Option<(u64, u64)> {
    let deadline = Instant::now() + Duration::from_secs(300);
    loop {
        if child.try_wait().expect("查询子进程").is_some() {
            return None;
        }
        if batch_progress(sandbox, project, batch).is_some_and(&ready) {
            break;
        }
        assert!(Instant::now() < deadline, "一直没有等到要杀的时刻");
    }
    let running = child.try_wait().expect("查询子进程").is_none();
    let _ = child.kill();
    let _ = child.wait();
    running.then(|| batch_progress(sandbox, project, batch).expect("被杀之后项目库打得开"))
}

/// 用同一条命令导入（登记加解析），中途在登记阶段与解析阶段各杀一次，再原样重跑到完成。返回真的杀在解析中途的次数。
fn import_with_kills(sandbox: &Sandbox, project: &str, files: u64, args: &[&str]) -> usize {
    let mut during_parse = 0;
    // 新的一批建好之前，`@last` 还是上一批（已读完）；按“还没读完”来认这一批。
    let mut child = sandbox.spawn_detached(args);
    let seen = kill_when(
        sandbox,
        project,
        "@last",
        &mut child,
        |(registered, done)| done < registered,
    );
    eprintln!("登记之后被杀：{seen:?}");
    // 重跑是续导，或是读法没有变化的新一批；解析的都是头一批登记的任务，所以一直看头一批的进度。
    let first = sandbox.json_data(&["batch", "show", "@last", "--project", project]);
    let first = first["batch"]["batch_id"].as_str().expect("批次 ID");
    let mut child = sandbox.spawn_detached(args);
    let seen = kill_when(sandbox, project, first, &mut child, |(_, done)| {
        done >= files / 6
    });
    eprintln!("解析途中被杀：{seen:?}");
    if let Some((_, done)) = seen {
        during_parse += usize::from(done > 0 && done < files);
    }
    sandbox.json_data(args);
    // 被杀的那次留下的任务由后续的解析接着做。
    sandbox.json_data(&["parse", "run", "--project", project]);
    during_parse
}

// REQ: NFR-005、ING-012、PRS-008（D201：登记读法、换读法重解析的途中被杀，重跑后与没有被杀的一样）
#[test]
fn nfr_005_killed_read_as_imports_end_like_an_uninterrupted_run() {
    const FILES: u32 = 48;
    let Some(worker) = production_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("read-as-kill", &worker);
    sandbox.init();
    let project = project(&sandbox, "强杀");
    for index in 0..FILES {
        let mut text = String::from("name\tnote\n");
        for row in 0..200 {
            text.push_str(&format!("user-{index}-{row}\tvalue {row}\n"));
        }
        write_file(
            &sandbox.src(),
            &format!("名单{index:02}.txt"),
            text.as_bytes(),
        );
    }
    let root = path_arg(&sandbox.src());
    let args = |read_as: &'static str| {
        [
            "import",
            root.as_str(),
            "--recursive",
            "--no-ocr",
            "--project",
            project.as_str(),
            "--read-as",
            read_as,
        ]
    };

    // 对照组：同一份初始化后的环境，不杀。
    let control = Sandbox::with_worker("read-as-kill-control", &worker);
    sandbox.copy_state_to(&control);

    let mut during_parse = 0;
    for (read_as, detected) in [("table", "tsv"), ("auto", "text")] {
        control.json_data(&args(read_as));
        control.json_data(&["parse", "run", "--project", &project]);
        let expected = choice_and_content(&control, &project);
        assert_eq!(expected.len(), FILES as usize);
        assert!(
            expected
                .values()
                .all(|reading| reading[3] == detected && reading[2].is_null()),
            "对照组应全部读完"
        );
        during_parse += import_with_kills(&sandbox, &project, u64::from(FILES), &args(read_as));
        assert_eq!(
            choice_and_content(&sandbox, &project),
            expected,
            "{read_as}"
        );
        sandbox.run(&["log", "verify", "--json"]).success();
    }
    assert!(during_parse >= 1, "至少一次要真的杀在解析中途");
}

/// 把回执里的命令拆成参数：只认回执会用的引号写法（Windows 双引号，其余单引号）。
fn command_args(command: &str) -> Vec<String> {
    let quote = if cfg!(windows) { '"' } else { '\'' };
    let mut out = vec![String::new()];
    let mut inside = false;
    for c in command.chars() {
        if c == quote {
            inside = !inside;
        } else if c == ' ' && !inside {
            out.push(String::new());
        } else {
            out.last_mut().expect("至少一个").push(c);
        }
    }
    out
}

// REQ: PRS-008、NFR-005（D201：解析中途被杀之后立刻改读法，选择不丢，最后都按后一次的读）
#[test]
fn prs_008_changing_the_reading_right_after_a_kill_converges() {
    const FILES: u32 = 48;
    let Some(worker) = production_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("read-as-kill-change", &worker);
    sandbox.init();
    let project = project(&sandbox, "杀后改读法");
    for index in 0..FILES {
        let mut text = String::from("name\tnote\n");
        for row in 0..200 {
            text.push_str(&format!("user-{index}-{row}\tvalue {row}\n"));
        }
        write_file(
            &sandbox.src(),
            &format!("名单{index:02}.txt"),
            text.as_bytes(),
        );
    }
    let root = path_arg(&sandbox.src());
    let base = ["--recursive", "--no-ocr", "--project", project.as_str()];
    let mut table = vec!["import", root.as_str(), "--read-as", "table"];
    table.extend(base);
    let mut auto = vec!["import", root.as_str(), "--read-as", "auto"];
    auto.extend(base);

    let mut child = sandbox.spawn_detached(&table);
    let seen = kill_when(
        &sandbox,
        &project,
        "@last",
        &mut child,
        |(registered, done)| done >= 4 && done < registered,
    );
    assert!(seen.is_some(), "要真的杀在解析中途");

    let report = sandbox.json_data(&auto);
    let count = |key: &str| report["read_as"][key].as_u64().unwrap_or(0);
    assert_eq!(count("registered") + count("conflicts"), u64::from(FILES));
    eprintln!("被杀 {seen:?}；随后改读法冲突 {} 份", count("conflicts"));
    // 冲突的如实说没有记下，命令照抄就能改；没有冲突的已经改好。
    for item in report["items"].as_array().expect("条目") {
        if item["read_as"]["outcome"] == "conflict" {
            let command = item["read_as"]["command"].as_str().expect("改法");
            let args = command_args(command);
            let args: Vec<&str> = args[1..].iter().map(String::as_str).collect();
            sandbox.json_data(&args);
        }
    }
    sandbox.json_data(&["parse", "run", "--project", &project]);
    let after = choice_and_content(&sandbox, &project);
    assert_eq!(after.len(), FILES as usize);
    assert!(
        after
            .values()
            .all(|reading| reading[3] == "text" && reading[2].is_null()),
        "全部按文本读完"
    );
    sandbox.run(&["log", "verify", "--json"]).success();
}

// REQ: PRS-008、ING-001（D201：单元格超过 8 MiB、边读边发的大文件，也要点出只有第一列有内容）
#[test]
fn prs_008_a_large_single_column_file_is_pointed_out() {
    let Some(worker) = production_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("read-as-large", &worker);
    sandbox.init();
    let project = project(&sandbox, "大文件");
    let mut text = String::new();
    for row in 0..9_500 {
        text.push_str(&format!("setting_{row:05}={}\n", "v".repeat(1_000)));
    }
    assert!(text.len() > 9 * 1024 * 1024);
    let path = write_file(&sandbox.src(), "big.txt", text.as_bytes());
    let report = sandbox.import_ok(
        &[&path],
        &["--project", &project, "--no-ocr", "--read-as", "table"],
    );
    assert_eq!(report["read_as"]["parsed_as_table"], 1);
    assert_eq!(report["read_as"]["first_column_only"], 1);
    assert_eq!(
        report["items"][0]["read_as"]["table_content"],
        "first_column_only"
    );
}

// REQ: ING-001、RSK-005、PRS-008（D201：表格太大、图谱放不下时，当场说清、一直看得到，照给的命令改回来就恢复）
#[test]
fn ing_001_rsk_005_a_table_too_large_for_the_graph_is_told_and_reverts() {
    let Some(worker) = production_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("read-as-over-limit", &worker);
    sandbox.init();
    let id = project(&sandbox, "大表");
    let scope = ["--project", id.as_str()];
    let run = |args: &[&str]| {
        let args: Vec<&str> = args.iter().copied().chain(scope).collect();
        sandbox.json_data(&args)
    };
    let secret = "Zt48vQm7Lw2x";
    let ini = |n: u32| {
        format!("[db]\nhost = 10.99.1.{n}\nuser = svc_{n}\npassword = {secret}\n").into_bytes()
    };
    // 前两行按文本也认得出口令；后面只用来凑单元格，超过 2 万格。
    let mut table = format!("password = {secret}\tuser = svc_big\n");
    for row in 0..2_100 {
        table.push_str(&format!("{row}\t1\t2\t3\t4\t5\t6\t7\t8\t9\n"));
    }
    // 个别特别宽的行不当作这份表的列数。
    table.push_str(&format!("{}wide\n", "\t".repeat(59)));
    let big = write_file(&sandbox.src(), "big.txt", table.as_bytes());
    let peers = [1, 2, 3].map(|n| write_file(&sandbox.src(), &format!("p{n}.ini"), &ini(n)));
    import(&sandbox, &id, &[&big, &peers[0]], &[], 2, 0);
    run(&["finding", "run", "--all"]);
    let findings = || -> BTreeMap<String, (String, u64)> {
        run(&["finding", "list", "--include-gone", "--limit", "100"])["items"]
            .as_array()
            .expect("发现")
            .iter()
            .filter(|item| item["type"] == "password_reuse")
            .map(|item| {
                (
                    item["id"].as_str().expect("发现 ID").to_owned(),
                    (
                        item["state"].as_str().expect("状态").to_owned(),
                        item["document_count"].as_u64().expect("份数"),
                    ),
                )
            })
            .collect()
    };
    let before = findings();
    let finding = before.keys().next().expect("两份资料共用口令").clone();
    assert_eq!(before[&finding].1, 2);
    run(&["finding", "decide", &finding, "--as", "confirmed"]);
    let before = findings();
    assert_eq!(run(&["pipeline", "status"])["caught_up"], true);
    let listed = run(&["doc", "list"]);
    let document = listed["documents"]
        .as_array()
        .expect("清单")
        .iter()
        .find(|row| row["first_file_name"] == "big.txt")
        .and_then(|row| row["document_id"].as_str())
        .expect("大表")
        .to_owned();

    // 当场说清：太大、会连累别的资料、怎么改回来。
    let receipt = run(&["doc", "reparse", &document, "--read-as", "table"]);
    assert_eq!(
        receipt["read_as"]["over_limit"],
        json!({"certain": true, "holds_others": true, "split": {"cells": 19_999, "columns": 10, "rows": 1_900}})
    );
    let revert = format!("clairmap doc reparse {document} --read-as auto --project {id}");

    // 卡住期间再来一份，一直写着是哪一份、连累几份、怎么改回来，不算追平。
    import(&sandbox, &id, &[&peers[1]], &[], 1, 0);
    let held = |value: &Value, waiting: u64| {
        let hint = &value["unpublished"];
        assert_eq!(
            (&hint["total"], &hint["tables"]),
            (&json!(1), &json!(1)),
            "{value}"
        );
        assert_eq!(hint["waiting_risk"], waiting, "{value}");
        assert_eq!(hint["documents"][0]["file_name"], "big.txt");
        assert_eq!(hint["documents"][0]["command"], revert.as_str());
        assert!(hint["documents"][0].get("split").is_none(), "状态不算行数");
    };
    let status = run(&["pipeline", "status"]);
    assert_eq!(status["caught_up"], false);
    held(&status, 2);
    for segment in status["segments"].as_array().expect("各段") {
        if segment["segment"] == "graph" || segment["segment"] == "risk" {
            assert_eq!(segment["state"], "waiting", "{segment}");
        }
    }
    let list = run(&["finding", "list"]);
    held(&list["coverage"], 2);
    assert_ne!(list["coverage"]["risk"], "current");
    let analyzed = run(&["finding", "run", "--all"]);
    assert_eq!(analyzed["caught_up"], false);
    held(&analyzed, 2);
    let show = format!("能不能拆、按多少行拆，见 clairmap doc show {document} --project {id}");
    let shown = sandbox
        .run(&["doc", "show", &document, "--project", &id])
        .success()
        .combined();
    assert!(shown.contains("每份大约 1900 行以内"), "{shown}");
    for args in [&["pipeline", "status"][..], &["finding", "list"]] {
        let args: Vec<&str> = args.iter().copied().chain(scope).collect();
        let text = sandbox.run(&args).success().combined();
        for part in ["big.txt", "另外 2 份资料", show.as_str(), revert.as_str()] {
            assert!(text.contains(part), "{part}\n{text}");
        }
        assert!(!text.contains("每份大约"), "{text}");
        assert!(!text.contains("图谱 · 已追平") && !text.contains("风险 · 已追平"));
    }

    // 遮挡显示时，导入回执里的这份说明不带文件名，用文档 ID 称呼。
    run(&["project", "config-set", "display.mask_secrets", "true"]);
    let again = peers[0].to_str().expect("路径");
    let receipt = run(&["import", again]);
    let item = &receipt["pipeline"]["unpublished"]["documents"][0];
    assert_eq!(item["document_id"], document.as_str(), "{receipt}");
    assert!(item.get("file_name").is_none(), "{item}");
    run(&["project", "config-set", "display.mask_secrets", "false"]);

    // 照命令改回来、再跑一轮流水线：编号与处置不变，卡住期间来的也补上，之后来的照常。
    let args = command_args(&revert);
    let args: Vec<&str> = args[1..].iter().map(String::as_str).collect();
    sandbox.json_data(&args);
    run(&["pipeline", "run"]);
    let after = findings();
    assert_eq!(
        after.keys().collect::<Vec<_>>(),
        before.keys().collect::<Vec<_>>()
    );
    assert_eq!(after[&finding].0, before[&finding].0, "处置不变");
    assert_eq!(after[&finding].1, 3, "卡住期间来的那份补上了");
    let status = run(&["pipeline", "status"]);
    assert_eq!(status["caught_up"], true, "{status}");
    assert!(status.get("unpublished").is_none());
    import(&sandbox, &id, &[&peers[2]], &[], 1, 0);
    assert_eq!(findings()[&finding].1, 4);

    // 第一次就按表格读的：自己的风险出不来，但不连累别的资料。
    // 备注列四成的行有内容：按“最多的行有几列”去除会多给行数，照拆仍放不下。
    let header = "a\tb\tc\td\te\tf\tg\th\ti\tj\n";
    let rows: Vec<String> = (0..2_200)
        .map(|row| {
            let note = if row % 5 < 2 { "note" } else { "" };
            format!("{row}\t1\t2\t3\t4\t5\t6\t7\t8\t{note}\n")
        })
        .collect();
    let table = format!("{header}{}", rows.concat());
    let first = write_file(&sandbox.src(), "first.txt", table.as_bytes());
    let batch = sandbox.import_ok(
        &[&first],
        &["--project", &id, "--no-ocr", "--read-as", "table"],
    );
    assert_eq!(batch["read_as"]["over_limit"], 1);
    assert!(batch["read_as"].get("over_limit_holding").is_none());
    assert_eq!(
        batch["items"][0]["read_as"]["over_limit"],
        json!({"certain": true, "holds_others": false, "split": {"cells": 19_999, "columns": 9, "rows": 2_100}})
    );
    // 照说的行数真的拆开，每一份都放得下。
    for (n, part) in rows.chunks(2_100).enumerate() {
        let part = format!("{header}{}", part.concat());
        let part = write_file(&sandbox.src(), &format!("part{n}.txt"), part.as_bytes());
        let batch = sandbox.import_ok(
            &[&part],
            &["--project", &id, "--no-ocr", "--read-as", "table"],
        );
        assert!(batch["read_as"].get("over_limit").is_none(), "{batch}");
    }
    let status = run(&["pipeline", "status"]);
    assert_eq!(status["unpublished"]["total"], 1);
    assert_eq!(status["unpublished"]["waiting_risk"], 0);
    assert_eq!(status["caught_up"], false);
}

// REQ: ING-005、PRS-008（D201：先交 .tsv 的，指定不起作用；各处都这样说，不说成被替换或不是表格）
#[test]
fn ing_005_a_document_first_seen_as_tsv_says_the_choice_has_no_effect() {
    let Some(worker) = production_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("read-as-tsv-first", &worker);
    sandbox.init();
    let project = project(&sandbox, "先交表格");
    let tsv = write_file(&sandbox.src(), "a.tsv", b"name\tnote\nalpha\tone\n");
    let txt = write_file(&sandbox.src(), "a.txt", b"name\tnote\nalpha\tone\n");
    import(&sandbox, &project, &[&tsv], &[], 1, 0);
    import(&sandbox, &project, &[&txt], &["--read-as", "table"], 0, 1);
    let document = only_document(&sandbox, &project);
    let effect = "没有起作用：最早是以 .csv 或 .tsv 导入的，照旧按那个格式读";
    let show = ["doc", "show", document.as_str(), "--project", &project];
    let text = sandbox.run(&show).success().combined();
    assert!(text.contains(effect), "{text}");
    assert!(!text.contains("不是表格"), "{text}");
    let detail = sandbox.json_data(&show);
    assert_eq!(detail["read_as"]["choice"], "table");
    assert_eq!(detail["read_as"]["reason"], "table_by_file_name");
    assert_eq!(detail["parse"]["detected"], "tsv");

    let mut reparse = vec!["doc", "reparse", document.as_str(), "--read-as", "table"];
    reparse.extend(["--project", project.as_str()]);
    let text = sandbox.run(&reparse).success().combined();
    assert!(text.contains(effect), "{text}");
    assert!(!text.contains("后来又改了"), "{text}");
    let receipt = sandbox.json_data(&reparse);
    assert_eq!(receipt["read_as"]["reason"], "table_by_file_name");
    assert_eq!(receipt["read_as"]["detected"], "tsv");
}

// REQ: PRS-002（D201：“扩展名不符”看文件真实的扩展名，不看按表格读时换过的格式提示）
#[test]
fn prs_002_a_chosen_reading_never_changes_what_counts_as_a_mismatch() {
    let Some(worker) = production_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("read-as-mismatch", &worker);
    sandbox.init();
    // 没有成员的 ZIP：只有结尾记录。
    let mut zip = b"PK\x05\x06".to_vec();
    zip.resize(22, 0);
    let table = b"name\tnote\nalpha\tone\n";
    for (extension, content, detected, mismatch) in [
        ("zip", zip.as_slice(), "zip", false),
        ("pdf", table, "tsv", true),
        ("log", table, "tsv", false),
    ] {
        let project = project(&sandbox, extension);
        let first = write_file(&sandbox.src(), &format!("x.{extension}"), content);
        let second = write_file(&sandbox.src(), &format!("{extension}.txt"), content);
        import(&sandbox, &project, &[&first], &[], 1, 0);
        let document = only_document(&sandbox, &project);
        let parse = || {
            sandbox.json_data(&["doc", "show", &document, "--project", &project])["parse"].clone()
        };
        // 相符时不带这个字段。
        let differs = |parse: &serde_json::Value| parse["extension_mismatch"] == true;
        assert_eq!(differs(&parse()), mismatch, "{extension}");
        import(
            &sandbox,
            &project,
            &[&second],
            &["--read-as", "table"],
            0,
            1,
        );
        let chosen = parse();
        assert_eq!(chosen["generation"], 1, "{extension}");
        assert_eq!(chosen["declared_extension"], extension);
        assert_eq!(chosen["detected"], detected, "{extension}");
        assert_eq!(differs(&chosen), mismatch, "{extension}");
    }
}

// REQ: EXT-012（D201：改读法之后，按旧读法做的位置选择不再参与仲裁，改回去也不恢复；可以清除）
#[test]
fn ext_012_a_position_selection_ends_when_the_reading_changes() {
    let Some(worker) = production_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("read-as-selection", &worker);
    sandbox.init();
    let project = project(&sandbox, "位置选择");
    let path = write_file(
        &sandbox.src(),
        "hosts.txt",
        b"name\taddress\nalpha\t10.23.4.5\nbeta\t10.23.4.6\n",
    );
    import(&sandbox, &project, &[&path], &[], 1, 0);
    let document = only_document(&sandbox, &project);
    let first_ip = || {
        sandbox.json_data(&[
            "mention",
            "list",
            "--doc",
            &document,
            "--entity-type",
            "ip",
            "--project",
            &project,
        ])["items"][0]["id"]
            .as_str()
            .expect("IP 提及")
            .to_owned()
    };
    let old = first_ip();
    let chosen = sandbox.json_data(&["entity", "select-mention", &old, "--project", &project]);
    let operation = chosen["operation_id"].as_str().expect("操作 ID").to_owned();
    let selection = |mention: &str, operation: &str| {
        let mut args = vec![
            "entity",
            "selection",
            mention,
            "--project",
            project.as_str(),
        ];
        if !operation.is_empty() {
            args.extend(["--operation", operation]);
        }
        sandbox.json_data(&args)
    };
    assert_eq!(selection(&old, "")["state"], "selected");

    // 同读法重解析：选择照旧有效。
    let reparse = |extra: &[&str]| {
        let mut args = vec![
            "doc",
            "reparse",
            document.as_str(),
            // 选定过候选的资料，重新解析要先确认。
            "--invalidate-registered",
            "--project",
            project.as_str(),
        ];
        args.extend(extra);
        sandbox.json_data(&args)
    };
    reparse(&[]);
    assert_eq!(selection(&old, &operation)["state"], "selected");

    for read_as in ["table", "auto"] {
        let summary = reparse(&["--read-as", read_as]);
        assert_eq!(summary["read_as"]["applied"], true, "{read_as}");
        let state = selection(&old, &operation);
        assert_eq!(state["state"], "pending", "{read_as}");
        assert_eq!(state["inactive_reason"], "read_as_changed", "{read_as}");
        assert!(state["selected_mention_id"].is_null(), "{read_as}");
        let text = sandbox
            .run(&[
                "entity",
                "selection",
                &old,
                "--operation",
                &operation,
                "--project",
                &project,
            ])
            .success()
            .combined();
        assert!(text.contains("读法已变更，原位置选择已失效"), "{text}");
    }

    // 对当前的提及重新选择，照常生效。
    let new = first_ip();
    sandbox.json_data(&["entity", "select-mention", &new, "--project", &project]);
    assert_eq!(selection(&new, "")["state"], "selected");
}

// REQ: ING-001、PRS-008（D201：命令行的回执、`doc show` 与撤回；非法取值只提示允许值）
#[test]
fn ing_001_the_receipt_tells_what_happened_and_how_to_undo() {
    let Some(worker) = production_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("read-as-receipt", &worker);
    sandbox.init();
    let project = project(&sandbox, "回执");
    let config = write_file(
        &sandbox.src(),
        "app.txt",
        "db_user=svc\ndb_password=Example-Only-1\n".as_bytes(),
    );
    write_file(&sandbox.src(), "accounts.txt", SAMPLE);
    write_file(&sandbox.src(), "readme.md", b"# readme\n");
    let root = path_arg(&sandbox.src());
    let base = ["--recursive", "--no-ocr", "--project", project.as_str()];
    let mut args = vec!["import", root.as_str(), "--read-as", "table"];
    args.extend(base);
    let text = sandbox.run(&args).success().combined();
    let undo = text
        .lines()
        .find_map(|line| line.trim().strip_prefix("要整批改回："))
        .expect("撤回命令")
        .to_owned();
    for part in [
        "按表格读了 2 份",
        "不适用 1 份",
        "只有第一列有内容，口令、私钥可能认不出",
        "要整批改回：clairmap import",
        "--read-as auto",
    ] {
        assert!(text.contains(part), "缺“{part}”：{text}");
    }

    let again = sandbox.run(&args).success().combined();
    assert!(again.contains("没有变化 2 份"), "{again}");
    assert!(!again.contains("按表格读了"), "{again}");

    let report = sandbox.json_data(&["batch", "show", "@last", "--project", &project]);
    let id = |name: &str| {
        report["items"]
            .as_array()
            .expect("条目")
            .iter()
            .find(|item| {
                item["path"]
                    .as_str()
                    .is_some_and(|path| path.ends_with(name))
            })
            .and_then(|item| item["document_id"].as_str())
            .expect("资料")
            .to_owned()
    };
    let app = id("app.txt");
    let shown = sandbox
        .run(&["doc", "show", &app, "--project", &project])
        .success()
        .combined();
    assert!(shown.contains("读法：按用户指定读成表格"), "{shown}");
    assert!(
        shown.contains(&format!(
            "clairmap doc reparse {app} --read-as auto --project {project}"
        )),
        "{shown}"
    );

    let back = sandbox
        .run(&[
            "doc",
            "reparse",
            &app,
            "--read-as",
            "auto",
            "--project",
            &project,
        ])
        .success()
        .combined();
    assert!(back.contains("已改回原来的读法"), "{back}");
    let detail = sandbox.json_data(&["doc", "show", &app, "--project", &project]);
    assert_ne!(detail["parse"]["detected"], "tsv");
    assert_ne!(detail["read_as"]["applied"], true);

    for command in [&["import", "--help"][..], &["doc", "reparse", "--help"]] {
        let help = sandbox.run(command).success().combined();
        let help: String = help.split_whitespace().collect();
        assert!(help.contains("人工处理过的人员可能要重新登记"), "{help}");
    }

    let bad = sandbox.run(&["import", &path_arg(&config), "--read-as", "csv", "--json"]);
    assert_eq!(bad.code, 2, "{}", bad.combined());
    assert!(bad.combined().contains("table"), "{}", bad.combined());

    // 整批撤回：照抄回执给的命令，一字不改。
    assert!(undo.ends_with(" --no-ocr"), "接续选项照旧：{undo}");
    let undo = command_args(&undo);
    assert_eq!(undo[0], "clairmap");
    let undo: Vec<&str> = undo[1..].iter().map(String::as_str).collect();
    let undo = sandbox.json_data(&undo);
    assert_eq!(undo["read_as"]["registered"], 1, "app.txt 已经改回");
    assert_eq!(undo["read_as"]["unchanged"], 1);
    assert!(
        readings(&sandbox, &project)
            .values()
            .all(|detail| detail["parse"]["detected"] != "tsv")
    );
}

/// 手工对照用：把一个目录里每个 `.txt` 与无扩展名文件不带参数的读法写成“相对路径、格式、读法摘要”，
/// 在两个版本上各跑一遍再逐字节比较。
#[test]
#[ignore = "手工运行：设置 CLAIRMAP_TEST_READINGS_FROM（资料目录）与 CLAIRMAP_TEST_READINGS_OUT（输出文件）"]
fn prs_002_dump_unspecified_readings() {
    let worker = production_worker().expect("请设置 CLAIRMAP_TEST_PROD_WORKER_EXE");
    let from = std::env::var_os("CLAIRMAP_TEST_READINGS_FROM").expect("资料目录");
    let out = std::env::var_os("CLAIRMAP_TEST_READINGS_OUT").expect("输出文件");
    let sandbox = Sandbox::with_worker("read-as-dump", &worker);
    sandbox.init();
    let project = project(&sandbox, "读法对照");
    let files: Vec<_> = common::files_under(Path::new(&from))
        .into_iter()
        .filter(|path| {
            path.extension()
                .is_none_or(|extension| extension.eq_ignore_ascii_case("txt"))
        })
        .collect();
    assert!(!files.is_empty());
    // 同名文件很多，内容相同的又只登记一份：改成按内容摘要命名，保留扩展名。
    let mut names = BTreeMap::new();
    for path in &files {
        let bytes = std::fs::read(path).expect("读取资料");
        let digest = sha256_hex(&bytes);
        let bare = path.extension().is_none();
        let name = if bare {
            digest
        } else {
            format!("{digest}.txt")
        };
        let rel = path.strip_prefix(&from).expect("在资料目录里");
        write_file(&sandbox.src(), &name, &bytes);
        names
            .entry(name)
            .or_insert_with(|| rel.to_string_lossy().replace('\\', "/"));
    }
    sandbox.import_ok(&[&sandbox.src()], &["--project", &project, "--no-ocr"]);
    let lines: Vec<_> = readings(&sandbox, &project)
        .iter()
        .map(|(name, detail)| {
            let parse = &detail["parse"];
            let reading = json!([
                parse["state"],
                parse["parser_id"],
                parse["parser_version"],
                parse["detected"],
                parse["encoding"],
                parse["declared_extension"],
                parse["extension_mismatch"],
                parse["quality"],
                parse["blocks"],
                detail["content"]["blocks"],
            ]);
            let digest = sha256_hex(reading.to_string().as_bytes());
            // 容器成员不在原文件清单里，用它自己的名字。
            let shown = names.get(name).unwrap_or(name);
            format!("{shown}\t{}\t{digest}\n", parse["detected"])
        })
        .collect();
    std::fs::write(out, lines.concat()).expect("写出对照");
}
