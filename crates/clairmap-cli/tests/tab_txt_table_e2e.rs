//! 用生产 worker 核对制表符文本的导入和重解析、Redis 配置读取以及工作簿发块顺序。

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

fn verify_sample(sandbox: &Sandbox, project: &str, document: &str, evidence: bool) -> Results {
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
    assert_eq!(blocks[0]["kind"]["rows"], 47);
    assert_eq!(blocks[0]["kind"]["columns"], 7);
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
    let original = original_text();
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
        assert_eq!(block["kind"]["type"], "table_cell");
        assert_eq!(block["kind"]["column"], 0);
        let line = block["locator"]["line_start"].as_u64().expect("原文行号");
        assert_eq!(block["kind"]["row"], line - 1);
        let source_span = &block["locator"]["source_span"];
        let start = source_span["start"].as_u64().expect("原文区间起点") as usize;
        let end = source_span["end"].as_u64().expect("原文区间终点") as usize;
        let raw = mention["raw"].as_str().expect("提及文本");
        assert!(original.get(start..end) == Some(raw), "区间应对回首列原文");
        assert!(
            rows[line as usize - 1].split('\t').next() == Some(raw),
            "提及应落在对应行的首列"
        );
        if (3..=14).contains(&line) {
            assert!(annotated_accounts.contains(raw), "提及应命中该行的账号标注");
            annotated_lines.insert(line);
        }
        if evidence {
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
    if evidence {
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

    let installed = sandbox
        .root()
        .join("install/runtime")
        .join(format!("clairmap-worker{}", std::env::consts::EXE_SUFFIX));
    std::fs::copy(worker, installed).expect("升级到待测 worker");
    sandbox.init();
    let result = sandbox.json_data(&["doc", "reparse", &doc, "--project", &project]);
    assert_eq!(result["done"], 1);
    assert_eq!(result["failed"], 0);
    assert_eq!(only_document(&sandbox, &project), doc);
    verify_sample(&sandbox, &project, &doc, false);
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
fn ext_006_redis_requirepass_from_nested_archive_is_a_credential() {
    let Some(worker) = production_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("redis-conf", &worker);
    sandbox.init();
    let project = project(&sandbox, "Redis 配置");
    // #310 使用 a5ca96cd 的银行语料 files[53]，当前仓库的原件与其逐字节相同。
    let archive = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/corpus/finance-bank/压缩包/网银版本发布包_v5.0.3.zip");
    import(&sandbox, &project, &[&archive], 1, 0);
    let result = sandbox.json_data(&["doc", "list", "--project", &project, "--limit", "1000"]);
    let redis = result["documents"]
        .as_array()
        .expect("文档清单")
        .iter()
        .find(|doc| {
            doc["size"] == 135
                && doc["first_file_name"]
                    .as_str()
                    .is_some_and(|name| name.ends_with(".conf"))
        })
        .expect("原样本的 Redis 配置");
    let doc = redis["document_id"].as_str().expect("文档 ID");
    let detail = sandbox.json_data(&["doc", "show", doc, "--project", &project]);
    assert_eq!(
        detail["parse"]["parser_id"], "clairmap.config",
        "Redis 指令应走配置解析"
    );
    assert_eq!(detail["parse"]["detected"], "ini");

    let result = sandbox.json_data(&[
        "mention",
        "list",
        "--doc",
        doc,
        "--entity-type",
        "credential",
        "--mask",
        "--project",
        &project,
    ]);
    let credentials = result["items"].as_array().expect("凭据提及");
    assert_eq!(credentials.len(), 1);
    sandbox.json_data(&["finding", "run", "--all", "--project", &project]);
    let result = sandbox.json_data(&[
        "finding",
        "list",
        "--doc",
        doc,
        "--type",
        "plaintext_credential",
        "--project",
        &project,
    ]);
    let findings = result["items"]
        .as_array()
        .expect("Redis 配置的明文凭据发现");
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0]["type"], "plaintext_credential");
    assert_eq!(findings[0]["severity"], "high");
}

#[test]
fn ext_006_redis_whitespace_preserves_credential_punctuation() {
    let Some(worker) = production_worker() else {
        return;
    };
    let sandbox = Sandbox::with_worker("redis-arguments", &worker);
    sandbox.init();
    let project = project(&sandbox, "Redis 指令参数");
    let cases: [(&str, &str, &[&str]); 3] = [
        (
            "colon.conf",
            "maxmemory 100mb\nappendonly yes\nrequirepass\tsample:value\n",
            &["sample:value"],
        ),
        (
            "equals.conf",
            "requirepass\tsample-a==\nmasterauth\tsample-b==\nappendonly\tyes\n",
            &["sample-a==", "sample-b=="],
        ),
        (
            "reference.conf",
            "Field reference only.\nrequirepass optional\nmaxmemory 100mb\nappendonly yes\nEnd of reference.\n",
            &[],
        ),
    ];
    let paths =
        cases.map(|(name, content, _)| write_file(&sandbox.src(), name, content.as_bytes()));
    let summary = sandbox.import_ok(
        &paths.each_ref().map(PathBuf::as_path),
        &["--project", &project, "--no-ocr", "--until", "extract"],
    );
    assert_eq!(summary["counts"]["imported"], 3);
    for (path, (name, _, values)) in paths.iter().zip(cases) {
        let doc = summary["items"]
            .as_array()
            .expect("导入条目")
            .iter()
            .find(|item| {
                item["path"]
                    .as_str()
                    .and_then(|path| Path::new(path).file_name())
                    == path.file_name()
            })
            .and_then(|item| item["document_id"].as_str())
            .expect("配置文档 ID");
        let result = sandbox.json_data(&[
            "mention",
            "list",
            "--doc",
            doc,
            "--entity-type",
            "credential",
            "--project",
            &project,
        ]);
        let items = result["items"].as_array().expect("凭据提及");
        assert_eq!(items.len(), values.len(), "{name}");
        for &value in values {
            assert!(
                items.iter().any(|item| item["raw"].as_str() == Some(value)),
                "{name} 应完整抽取配置值"
            );
        }
    }
}
