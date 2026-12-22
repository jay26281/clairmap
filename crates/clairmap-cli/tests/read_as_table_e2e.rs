//! 用户指定才按表格读（D201）：用生产 worker 核对指定后与同内容的 `.tsv` 一致，不指定时仍是原来的读法。

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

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
    let path = sandbox.root().join("evidence.json");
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
#[ignore = "读取方式还没有接到解析，接通后去掉"]
fn prs_008_specified_text_matches_the_same_tsv_in_every_order() {
    let worker = production_worker().expect("请设置 CLAIRMAP_TEST_PROD_WORKER_EXE");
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
            format!("{}\t{}\t{digest}\n", names[name], parse["detected"])
        })
        .collect();
    std::fs::write(out, lines.concat()).expect("写出对照");
}
