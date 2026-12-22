//! 用生产 worker 核对制表符文本的导入和重解析、配置反例以及工作簿发块顺序。

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use common::{Sandbox, path_arg, write_file};
use serde_json::Value;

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

fn import(sandbox: &Sandbox, project: &str, paths: &[&Path], imported: u64, duplicate: u64) {
    let result = sandbox.import_ok(paths, &["--project", project, "--no-ocr"]);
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

fn verify_sample(
    sandbox: &Sandbox,
    project: &str,
    document: &str,
    sniffed_layout: bool,
) -> Results {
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
    if sniffed_layout {
        let header_offset = original.find('\n').expect("前言行结束符") + 1;
        assert_eq!(blocks[0]["kind"]["type"], "paragraph");
        assert!(blocks[0]["text"].as_str() == original.get(..header_offset));
        assert_eq!(blocks[0]["locator"]["line_start"], 1);
        assert_eq!(blocks[0]["locator"]["line_end"], 1);
        assert_eq!(blocks[0]["locator"]["source_span"]["start"], 0);
        assert_eq!(blocks[0]["locator"]["source_span"]["end"], header_offset);
        assert_eq!(blocks[1]["kind"]["type"], "table");
        assert_eq!(blocks[1]["kind"]["rows"], 46);
        assert_eq!(blocks[1]["kind"]["columns"], 7);
        assert_eq!(blocks[1]["locator"]["line_start"], 2);
        assert_eq!(blocks[1]["locator"]["source_span"]["start"], header_offset);
    }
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
        if sniffed_layout {
            assert_eq!(block["kind"]["type"], "table_cell");
            assert_eq!(block["kind"]["column"], 0);
            assert_eq!(block["kind"]["row"], line - 2);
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
    if sniffed_layout {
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
    }
    Results {
        account_count,
        annotated_lines,
        findings,
    }
}

#[test]
fn prs_002_tab_txt_matches_explicit_tsv_for_all_import_orders() {
    let Some(worker) = production_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("tab-txt", &worker);
    sandbox.init();
    let txt = write_file(&sandbox.src(), "accounts.txt", SAMPLE);
    let tsv = write_file(&sandbox.src(), "accounts.tsv", SAMPLE);

    let txt_project = project(&sandbox, "只导 TXT");
    import(&sandbox, &txt_project, &[&txt], 1, 0);
    let doc = only_document(&sandbox, &txt_project);
    let expected = verify_sample(&sandbox, &txt_project, &doc, true);
    assert_eq!(
        expected.findings,
        vec![("bulk_pii_exposure".into(), "low".into())]
    );

    let tsv_project = project(&sandbox, "只导 TSV");
    import(&sandbox, &tsv_project, &[&tsv], 1, 0);
    let doc = only_document(&sandbox, &tsv_project);
    assert_eq!(verify_sample(&sandbox, &tsv_project, &doc, false), expected);

    let batch_project = project(&sandbox, "同批导入");
    import(&sandbox, &batch_project, &[&txt, &tsv], 1, 1);
    let doc = only_document(&sandbox, &batch_project);
    assert_eq!(
        verify_sample(&sandbox, &batch_project, &doc, false),
        expected
    );

    for (name, first, second) in [("先 TXT", &txt, &tsv), ("先 TSV", &tsv, &txt)] {
        let project = project(&sandbox, name);
        import(&sandbox, &project, &[first], 1, 0);
        import(&sandbox, &project, &[second], 0, 1);
        let doc = only_document(&sandbox, &project);
        assert_eq!(verify_sample(&sandbox, &project, &doc, false), expected);
    }
}

#[test]
fn prs_002_account_mentions_follow_the_table_admission_rules() {
    let Some(worker) = production_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("account-table-admission", &worker);
    sandbox.init();
    let two_columns = b"Account\tDepartment\nuser.one\tSales\nuser.two\tHR\n".as_slice();
    let quoted_headers = "\"账号\"\t姓名\t部门\nuser.one\t甲\tSales\nuser.two\t乙\tHR\n".to_owned()
        + &"\t\tSales\n".repeat(8);
    let three_columns = "账号\t姓名\t状态\nuser.one\t甲\tactive\nuser.two\t\tinactive\nuser.three\t\tactive\nuser.four\t\tactive\n".to_owned()
        + &"\t\tactive\n".repeat(6);
    for (name, bytes, detected, count) in [
        ("accounts.txt", two_columns, "text", 0),
        ("accounts.tsv", two_columns, "tsv", 2),
        ("quoted.txt", quoted_headers.as_bytes(), "text", 0),
        ("quoted.tsv", quoted_headers.as_bytes(), "tsv", 2),
        ("three-columns.txt", three_columns.as_bytes(), "tsv", 4),
    ] {
        let project = project(&sandbox, name);
        let path = write_file(&sandbox.src(), name, bytes);
        import(&sandbox, &project, &[&path], 1, 0);
        let doc = only_document(&sandbox, &project);
        let detail = sandbox.json_data(&["doc", "show", &doc, "--project", &project]);
        assert_eq!(detail["parse"]["detected"], detected);
        let mentions = sandbox.json_data(&[
            "mention",
            "list",
            "--doc",
            &doc,
            "--entity-type",
            "account",
            "--project",
            &project,
        ]);
        assert_eq!(mentions["items"].as_array().expect("账号提及").len(), count);
    }
}

#[test]
#[ignore = "手工运行：设置 CLAIRMAP_TEST_PROD_WORKER_EXE 和 CLAIRMAP_TEST_LEGACY_WORKER_EXE（ec7bd111）"]
fn prs_008_old_tab_txt_is_recognised_on_reparse() {
    let worker = production_worker().expect("请设置 CLAIRMAP_TEST_PROD_WORKER_EXE");
    let old = std::env::var_os("CLAIRMAP_TEST_LEGACY_WORKER_EXE")
        .expect("请设置 CLAIRMAP_TEST_LEGACY_WORKER_EXE（ec7bd111 的生产 worker）");
    let sandbox = Sandbox::with_worker("tab-txt-reparse", Path::new(&old));
    sandbox.init();
    let project = project(&sandbox, "旧 TXT 升级");
    let txt = write_file(&sandbox.src(), "accounts.txt", SAMPLE);
    import(&sandbox, &project, &[&txt], 1, 0);
    let doc = only_document(&sandbox, &project);
    let before = sandbox.json_data(&["doc", "show", &doc, "--project", &project]);
    assert_eq!(before["parse"]["detected"], "text");
    assert_eq!(before["parse"]["blocks"], 1);

    upgrade_worker(&sandbox, &worker);
    let result = sandbox.json_data(&["doc", "reparse", &doc, "--project", &project]);
    assert_eq!(result["done"], 1);
    assert_eq!(result["failed"], 0);
    assert_eq!(only_document(&sandbox, &project), doc);
    verify_sample(&sandbox, &project, &doc, true);
}

fn upgrade_worker(sandbox: &Sandbox, worker: &Path) {
    let installed = sandbox
        .root()
        .join("install/runtime")
        .join(format!("clairmap-worker{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(worker, installed).expect("升级到待测 worker");
    sandbox.init();
}

#[test]
#[ignore = "手工运行：设置 CLAIRMAP_TEST_PROD_WORKER_EXE 和 CLAIRMAP_TEST_LEGACY_WORKER_EXE（ec7bd111）"]
fn prs_008_explicit_tsv_keeps_legacy_blocks_and_mention_ids() {
    let worker = production_worker().expect("请设置 CLAIRMAP_TEST_PROD_WORKER_EXE");
    let old = std::env::var_os("CLAIRMAP_TEST_LEGACY_WORKER_EXE")
        .expect("请设置 CLAIRMAP_TEST_LEGACY_WORKER_EXE（ec7bd111 的生产 worker）");
    let sandbox = Sandbox::with_worker("explicit-tsv-reparse", Path::new(&old));
    sandbox.init();
    let project = project(&sandbox, "显式 TSV 升级");
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/corpus/securities");
    let input = corpus.join("信息技术部/营业部柜台终端准入MAC清单.tsv");
    import(&sandbox, &project, &[&input], 1, 0);
    let doc = only_document(&sandbox, &project);
    let content = || {
        let detail = sandbox.json_data(&[
            "doc",
            "show",
            &doc,
            "--project",
            &project,
            "--content",
            "--limit",
            "1000",
        ]);
        assert_eq!(detail["parse"]["detected"], "tsv");
        let blocks = detail["content"]["blocks"].as_array().expect("TSV 块");
        assert_eq!(
            blocks.len() as u64,
            detail["parse"]["blocks"].as_u64().unwrap()
        );
        blocks.clone()
    };
    let before = content();
    let preface_blocks: BTreeSet<_> = before
        .iter()
        .filter(|block| block["kind"]["type"] == "table_cell")
        .filter(|block| matches!(block["locator"]["line_start"].as_u64(), Some(1 | 2)))
        .map(|block| block["id"].as_str().expect("前言单元格 ID"))
        .collect();
    let mentions = sandbox.json_data(&[
        "mention",
        "list",
        "--doc",
        &doc,
        "--project",
        &project,
        "--limit",
        "1000",
    ]);
    let preface_mentions: Vec<_> = mentions["items"]
        .as_array()
        .expect("提及清单")
        .iter()
        .filter(|mention| preface_blocks.contains(mention["block_id"].as_str().expect("提及块 ID")))
        .collect();
    assert!(!preface_mentions.is_empty(), "须覆盖前言单元格里的旧提及");
    let verify_legacy_ids = || {
        for mention in &preface_mentions {
            let id = mention["id"].as_str().expect("升级前的提及 ID");
            let located = sandbox.json_data(&[
                "doc",
                "locate",
                &doc,
                "--mention",
                id,
                "--project",
                &project,
            ]);
            assert_eq!(located["state"], "exact", "沿用升级前的提及 ID");
            assert_eq!(
                located["windows"][0]["location"]["block_id"],
                mention["block_id"]
            );
            assert_eq!(located["windows"][0]["ranges"][0], mention["span"]);
        }
    };
    verify_legacy_ids();

    upgrade_worker(&sandbox, &worker);
    let result = sandbox.json_data(&["doc", "reparse", &doc, "--project", &project]);
    assert_eq!(result["done"], 1);
    assert_eq!(result["failed"], 0);
    verify_legacy_ids();
    assert!(
        content() == before,
        "显式 TSV 的块、ID 和定位应与升级前一致"
    );
}

#[test]
fn prs_001_workbook_custom_properties_keep_block_order_on_reparse() {
    let Some(worker) = production_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("workbook-block-order", &worker);
    sandbox.init();
    let project = project(&sandbox, "工作簿发块次序");
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/corpus/government");
    for (extension, sample) in [
        (
            "xlsx",
            "数据共享/政务数据共享目录与接口调用清单_2026版.xlsx",
        ),
        ("ods", "数据开放/数据开放目录统计.ods"),
    ] {
        let imported = sandbox.import_ok(
            &[&corpus.join(sample)],
            &["--project", &project, "--until", "parse"],
        );
        let doc = imported["items"][0]["document_id"]
            .as_str()
            .expect("文档 ID");
        let blocks = || {
            let detail = sandbox.json_data(&[
                "doc",
                "show",
                doc,
                "--project",
                &project,
                "--content",
                "--limit",
                "10000",
            ]);
            let blocks = detail["content"]["blocks"].as_array().expect("工作簿块");
            assert_eq!(
                blocks.len() as u64,
                detail["parse"]["blocks"].as_u64().unwrap()
            );
            let keys: Vec<_> = blocks
                .iter()
                .filter_map(|block| block["kind"]["name"].as_str()?.strip_prefix("custom."))
                .collect();
            assert_eq!(keys.len(), 3, "{extension} 的自定义属性块数");
            assert!(keys.is_sorted(), "{extension} 的自定义属性块应按键排序");
            detail["content"]["blocks"].clone()
        };
        let first = blocks();
        let reparsed = sandbox.json_data(&[
            "doc",
            "reparse",
            doc,
            "--project",
            &project,
            "--until",
            "parse",
        ]);
        assert_eq!(reparsed["done"], 1);
        let second = blocks();
        // 内容页按块序号排列，逐项核对也覆盖 ID、内容和定位。
        assert!(first == second, "{extension} 两次解析的块应逐项一致");
    }
}

#[test]
fn ext_006_configuration_reference_keeps_text_without_credentials() {
    let Some(worker) = production_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("directive-reference", &worker);
    sandbox.init();
    let project = project(&sandbox, "配置说明反例");
    let cases = [
        (
            "reference.conf",
            "# Option support matrix (documentation only)\nrequirepass optional\nmasterauth optional\nrename-command not supported\n",
        ),
        (
            "placeholder.conf",
            "# Option support matrix (documentation only)\nrequirepass optional\nmasterauth optional\nrename-command --- unsupported\n",
        ),
        (
            "replica.conf",
            "requirepass optional\nmaxmemory 100mb\nreplicaof ... 6379\n",
        ),
        (
            "size.conf",
            "requirepass optional\nmaxmemory 18446744073709551615gb\nappendonly yes\n",
        ),
        (
            "deprecated.conf",
            "# Option support matrix (documentation only)\nrequirepass optional\nmasterauth optional\nrename-command is deprecated\n",
        ),
    ];
    let paths = cases.map(|(name, content)| write_file(&sandbox.src(), name, content.as_bytes()));
    import(
        &sandbox,
        &project,
        &paths.each_ref().map(PathBuf::as_path),
        paths.len() as u64,
        0,
    );
    let listing = sandbox.json_data(&["doc", "list", "--project", &project]);
    let docs = listing["documents"].as_array().expect("配置说明文档");
    assert_eq!(docs.len(), cases.len());
    for doc in docs {
        let name = doc["first_file_name"].as_str().expect("文件名");
        let id = doc["document_id"].as_str().expect("文档 ID");
        let detail = sandbox.json_data(&["doc", "show", id, "--project", &project]);
        assert_eq!(detail["parse"]["detected"], "text", "{name}");
        let mentions = sandbox.json_data(&[
            "mention",
            "list",
            "--doc",
            id,
            "--entity-type",
            "credential",
            "--project",
            &project,
        ]);
        assert!(
            mentions["items"].as_array().expect("凭据提及").is_empty(),
            "{name}"
        );
    }
    sandbox.json_data(&["finding", "run", "--all", "--project", &project]);
    let findings = sandbox.json_data(&[
        "finding",
        "list",
        "--type",
        "plaintext_credential",
        "--project",
        &project,
    ]);
    assert!(
        findings["items"]
            .as_array()
            .expect("明文凭据发现")
            .is_empty()
    );
}

#[test]
fn ext_006_tab_separated_directives_and_logs_keep_text_mentions() {
    let Some(worker) = production_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("tab-separated-directives-and-logs", &worker);
    sandbox.init();
    let project = project(&sandbox, "制表符指令和日志");
    let cases = [
        (
            "access.txt",
            "host\tapp\tall\t192.0.2.0/24\tpassword\rhostnossl\tapp\tall\t198.51.100.0/24\treject\rhostssl\tapp\tall\t203.0.113.0/24\tscram-sha-256\r",
        ),
        (
            "environment",
            "SetEnv\tHOST\tmail\r\nSetEnv\tPORT\t25\r\nSetEnv\tMODE\tprod\r\n",
        ),
        (
            "web-directives.txt",
            "SetEnv\tUSER\tservice\nAddType\ttext/plain\t.txt\nAddLanguage\ten\t.en\n",
        ),
        (
            "events",
            "INFO\t1710000000.100\tmail\tlogin\nWARN\t1710000001.200\tmail\tretry\nERROR\t1710000003.001\tmail\tfailed\n",
        ),
    ];
    let paths = cases.map(|(name, content)| write_file(&sandbox.src(), name, content.as_bytes()));
    import(
        &sandbox,
        &project,
        &paths.each_ref().map(PathBuf::as_path),
        paths.len() as u64,
        0,
    );
    let listing = sandbox.json_data(&["doc", "list", "--project", &project]);
    let docs = listing["documents"].as_array().expect("文档清单");
    assert_eq!(docs.len(), cases.len());
    for doc in docs {
        let name = doc["first_file_name"].as_str().expect("文件名");
        let id = doc["document_id"].as_str().expect("文档 ID");
        let detail = sandbox.json_data(&["doc", "show", id, "--project", &project]);
        assert_eq!(detail["parse"]["detected"], "text", "{name}");
        for entity_type in ["credential", "host", "account"] {
            let mentions = sandbox.json_data(&[
                "mention",
                "list",
                "--doc",
                id,
                "--entity-type",
                entity_type,
                "--project",
                &project,
            ]);
            assert!(
                mentions["items"].as_array().expect("提及清单").is_empty(),
                "{name} 不应出现 {entity_type} 提及"
            );
        }
    }
}
