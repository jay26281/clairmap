//! PRV-003：单条提及的定位预算只影响它自己的发现证据。

mod common;

use std::path::Path;

use common::{Sandbox, path_arg};
use serde_json::Value;

fn verify_edges(edges: usize) {
    let Some(worker) = std::env::var_os("CLAIRMAP_TEST_PROD_WORKER_EXE") else {
        eprintln!("跳过：未设置 CLAIRMAP_TEST_PROD_WORKER_EXE");
        return;
    };
    let sandbox = Sandbox::with_worker("finding-evidence-budget", Path::new(&worker));
    sandbox.init();
    std::fs::write(
        sandbox.src().join("ledger.csv"),
        "账号,所在系统,账号类型,用途\nroot,reportdb,数据库应用账号,每日核对\n",
    )
    .expect("写虚构台账");
    for n in 0..edges {
        std::fs::write(
            sandbox.src().join(format!("memo-{n:02}.txt")),
            format!("reportdb 上给“每日核对”用的数据库应用账号口令改成了 Fiction#Case{n:02}"),
        )
        .expect("写虚构交接资料");
    }
    sandbox.json_data(&[
        "import",
        "--recursive",
        "--no-ocr",
        "--until",
        "graph",
        &path_arg(&sandbox.src()),
    ]);
    let relations = sandbox.json_data(&["relation", "list", "--basis", "cross_document"]);
    assert_eq!(
        relations["items"].as_array().expect("跨文档关系").len(),
        edges
    );
    sandbox.json_data(&["finding", "run", "--all"]);
    let list = sandbox.json_data(&["finding", "list", "--type", "privileged_account_exposure"]);
    let findings = list["items"].as_array().expect("发现清单");
    assert_eq!(findings.len(), 1);
    let finding = findings[0]["id"].as_str().expect("高权限发现 ID");
    let ledger = relations["items"][0]["cross_document"]["account_document_id"]
        .as_str()
        .expect("台账文档 ID");
    let mentions = sandbox.json_data(&[
        "mention",
        "list",
        "--doc",
        ledger,
        "--entity-type",
        "account",
    ]);
    let accounts = mentions["items"].as_array().expect("台账账号");
    assert_eq!(accounts.len(), 1);
    let mention = accounts[0]["id"].as_str().expect("台账提及 ID");
    let located = sandbox.run(&["doc", "locate", ledger, "--mention", mention, "--json"]);
    let over_budget = edges == 17;
    if over_budget {
        assert_eq!(located.error_code(), "CONFLICT");
    } else {
        let located = located.success().data();
        assert_eq!(located["state"], "exact");
        assert_eq!(located["windows"].as_array().expect("原文窗口").len(), 1);
    }

    let show = sandbox.run(&["finding", "show", finding, "--json"]);
    let mut outputs = Vec::new();
    for format in ["csv", "json"] {
        let out = sandbox.root().join(format!("evidence.{format}"));
        let result = sandbox.run(&[
            "finding",
            "export",
            "--rows",
            "evidence",
            "--without-values",
            "--format",
            format,
            "--out",
            &path_arg(&out),
            "--json",
        ]);
        outputs.push((format, out, result));
    }
    let status = |run: &common::Run| {
        if run.code == 0 {
            "OK".to_owned()
        } else {
            run.error_code()
        }
    };
    assert_eq!(
        [status(&show), status(&outputs[0].2), status(&outputs[1].2)],
        ["OK", "OK", "OK"],
        "详情、CSV 和 JSON 应保留其余证据"
    );
    let evidence = show.data()["evidence"]
        .as_array()
        .expect("详情证据")
        .clone();
    assert_eq!(evidence.len(), 1);
    assert_eq!(evidence[0]["reference"]["mention_id"], mention);
    assert_eq!(evidence[0]["unavailable"], over_budget);
    for (format, out, result) in outputs {
        assert_eq!(result.data()["items"], edges + 1);
        let output = std::fs::read_to_string(out).expect("读取无值导出");
        let expected_true = usize::from(over_budget);
        if format == "json" {
            let rows: Vec<Value> = serde_json::from_str(&output).expect("解析 JSON 导出");
            assert_eq!(rows.len(), edges + 1);
            assert!(rows.iter().all(|row| row["unavailable"].is_boolean()));
            let targets: Vec<_> = rows
                .iter()
                .filter(|row| row["unavailable"] == true)
                .collect();
            assert_eq!(targets.len(), expected_true);
            if let Some(row) = targets.first() {
                assert_eq!(row["evidence"]["reference"]["mention_id"], mention);
                assert_eq!(row["evidence"]["unavailable"], true);
            }
        } else {
            let mut rows = output.lines();
            assert!(
                rows.next()
                    .expect("CSV 表头")
                    .ends_with(",\"unavailable\",\"place_count\",\"places\"")
            );
            let rows: Vec<_> = rows
                .map(|row| row.rsplit_once(",\"1\",\"").expect("有一处导入位置").0)
                .collect();
            assert_eq!(rows.len(), edges + 1);
            assert!(
                rows.iter()
                    .all(|line| line.ends_with(",\"true\"") || line.ends_with(",\"false\""))
            );
            let targets: Vec<_> = rows
                .into_iter()
                .filter(|line| line.ends_with(",\"true\""))
                .collect();
            assert_eq!(targets.len(), expected_true);
            if let Some(line) = targets.first() {
                assert!(line.contains(mention));
                assert_eq!(
                    line.split(',').skip(14).take(3).collect::<Vec<_>>(),
                    ["\"\"", "\"\"", "\"\""]
                );
            }
        }
    }
}

#[test]
fn prv_003_finding_evidence_locates_with_sixteen_relations() {
    verify_edges(16);
}

#[test]
fn prv_003_finding_evidence_keeps_other_rows_when_one_exceeds_budget() {
    verify_edges(17);
}
