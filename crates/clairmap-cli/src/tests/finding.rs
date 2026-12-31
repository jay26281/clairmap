//! 风险发现命令的 CLI 参数与覆盖输出。

use clairmap_contracts::finding::{FindingList, RiskCoverage};

use super::*;

#[test]
fn grf_007_finding_show_prints_decision_reason_and_until() {
    let time = serde_json::json!({
        "hlc": {"wall_ms": 0, "counter": 0}, "time": "1970-01-01T00:00:00Z"
    });
    let shown = render::text(
        "finding.show",
        &serde_json::json!({
            "finding": {
                "id": "finding", "type": "bulk_pii_exposure", "subkind": "low", "rule": "sample",
                "title": "样例", "severity": "low", "score": 1.0, "confidence": 0.9, "band": "high",
                "state": "accepted", "subject": {"kind": "project"}, "evidence_count": 1,
                "document_count": 1, "impact_count": 0, "first_seen": time, "last_seen": time,
                "model_only": false, "stale": false, "anchor": {"kind": "project", "key": "pii"},
                "calculation_state": "active",
                "severity_details": {"base": "low", "level": "low", "factors": []},
                "confidence_details": {
                    "version": "sample", "prior": 0.9, "score": 0.9, "band": "high", "signals": []
                },
                "score_details": {
                    "version": "sample", "score": 1.0, "severity_weight": 2.5, "confidence": 0.9,
                    "importance": 3, "importance_factor": 1.0, "importance_source": "default"
                },
                "remediation": "限制访问", "ruleset_fingerprint": "sample", "truncated": false
            },
            "impact": [], "non_client_impact": [], "evidence": [], "evidence_counts": [],
            "related": [],
            "decisions": [{
                "operation_id": "operation", "client_id": "client", "time": time,
                "payload": {
                    "kind": "set_disposition", "finding_id": "finding", "disposition": "accepted",
                    "reason": "business_need", "note": "样例备注", "until": "2026-12-18"
                }
            }]
        }),
    );
    let history = shown
        .lines()
        .find(|line| line.contains("样例备注"))
        .unwrap();
    assert!(history.contains("business_need"), "处置历史缺少原因代码");
    assert!(history.contains("2026-12-18"), "处置历史缺少期限");
}

#[test]
fn grf_002_arc_007_finding_list_reports_empty_coverage_and_validates_filters() {
    let temp = TempDir::new("finding-cli");
    let page = plain(
        &temp,
        &[
            "clairmap",
            "finding",
            "list",
            "--severity",
            "critical",
            "--severity",
            "high",
            "--state",
            "false-positive",
            "--json",
        ],
    );
    assert_eq!(page.code, 0);
    let page: FindingList = serde_json::from_value(data_of(&page)).expect("发现列表契约");
    assert!(page.items.is_empty());
    assert_eq!(page.coverage.expect("覆盖情况").risk, RiskCoverage::Current);

    for args in [
        &["list", "--reveal"][..],
        &["list", "--limit", "0"],
        &["list", "--cursor", "invalid-test-cursor"],
        &["run", "--all", "--stale"],
    ] {
        let mut argv = vec!["clairmap", "finding", "--json"];
        argv.extend_from_slice(args);
        let output = plain(&temp, &argv);
        assert_eq!(output.code, 2, "{args:?}");
        assert_eq!(json_of(&output)["error"]["code"], "USAGE");
        assert!(!output.stdout.contains("invalid-test-cursor"));
    }
}

fn run_with_unpublished() -> String {
    render::text(
        "finding.run",
        &serde_json::json!({
            "documents": 0, "findings_new": 0, "findings_changed": 0, "findings_gone": 0,
            "pending": 0, "failed": 0, "caught_up": false, "interrupted": false,
            "budget_reached": false, "yielded": false,
            "rules_changed": {"recalculating": false, "documents": 3},
            "unpublished": {"total": 1, "tables": 1, "waiting_risk": 0, "documents": [{
                "document_id": "doc_a", "reason": "budget_exceeded",
                "command": "clairmap doc reparse doc_a --read-as auto"
            }]}
        }),
    )
}

#[test]
fn grf_008_changed_rules_name_a_command_that_clears_the_prompt() {
    let run = |change: serde_json::Value| {
        let mut data = serde_json::json!({
            "documents": 0, "findings_new": 0, "findings_changed": 0, "findings_gone": 0,
            "pending": 0, "failed": 0, "caught_up": false, "interrupted": false,
            "budget_reached": false, "yielded": false
        });
        if !change.is_null() {
            data["rules_changed"] = change;
        }
        render::text("finding.run", &data)
    };
    assert!(
        !run(serde_json::Value::Null).contains("规则已变"),
        "旧回执照常读取"
    );
    let prompt = run(serde_json::json!({"recalculating": false, "documents": 3}));
    assert!(prompt.contains("还差 3 份资料 · clairmap finding run --all"));
    assert!(!prompt.contains("--stale"));
    // 只差项目级的那一步时写明是哪一步，不写“还差 0 份”。
    let resume = run(serde_json::json!({"recalculating": true, "documents": 0}));
    assert!(resume.contains("还差汇总整个项目的大量个人信息 · clairmap finding run\n"));
    assert!(!resume.contains("还差 0"));

    let list = render::text(
        "finding.list",
        &serde_json::json!({"items": [], "coverage": {
            "projection": "current", "risk": "rules_changed", "pending_documents": 0,
            "stale_findings": 0, "failed": 2, "rules_changed": {"recalculating": false, "documents": 3}
        }}),
    );
    assert!(list.contains("clairmap finding run --all"));
    // 失败的与规则变化分开写，各给各的命令。
    assert!(list.contains("有 2 项风险分析失败"));
    assert!(list.contains("clairmap finding run --retry-failed"));

    // 图谱放不下的资料另有原因，两样同时在时都写。
    let both = run_with_unpublished();
    assert!(both.contains("还差 3 份资料 · clairmap finding run --all"));
    assert!(both.contains("clairmap doc reparse doc_a --read-as auto"));

    let status = |count: u64, failed: u64| {
        render::text(
            "pipeline.status",
            &serde_json::json!({"caught_up": true, "segments": [{
                "segment": "risk", "unit": "document", "state": "waiting", "total": count + failed,
                "done": 0, "running": 0, "pending": 0, "failed": failed,
                "waiting": if failed == 0 {
                    serde_json::json!([{"condition": "rules_changed", "count": count}])
                } else {
                    serde_json::json!([])
                }
            }]}),
        )
    };
    let waiting = status(5, 0);
    assert!(waiting.contains("5 份资料") && waiting.contains("clairmap finding run --all"));
    assert!(!waiting.contains("已追平"));
    let failed = status(0, 1);
    assert!(failed.contains("clairmap finding run --retry-failed"));
    assert!(!failed.contains("--all"), "再跑全部重算不会重试失败的");

    let pipeline = |remaining: u64| {
        render::text(
            "pipeline.run",
            &serde_json::json!({"caught_up": true, "segments": [{
                "segment": "risk", "processed": 0, "failed": 0, "remaining": remaining,
                "state": "waiting", "waiting": [{"condition": "rules_changed", "count": 0}]
            }]}),
        )
    };
    assert!(pipeline(3).contains("重算还没做完，接着做 · clairmap finding run --all"));
    assert!(pipeline(0).contains("还差汇总整个项目的大量个人信息 · clairmap finding run\n"));
}

#[test]
fn grf_008_finding_run_lists_risk_changes_with_a_total() {
    let text = render::text(
        "finding.run",
        &serde_json::json!({
            "documents": 1, "findings_new": 0, "findings_changed": 1, "findings_gone": 1,
            "pending": 0, "failed": 0, "caught_up": true, "interrupted": false,
            "budget_reached": false, "yielded": false,
            "risk_changes_total": 2,
            "risk_changes": [{
                "id": "fnd_00000000000000000000000000000001",
                "title": "高权限账号暴露",
                "from": "高 5.30",
                "to": "已消失"
            }]
        }),
    );
    assert!(text.contains("2 条风险发生变化"), "{text}");
    assert!(
        text.contains("fnd_00000000000000000000000000000001"),
        "{text}"
    );
    assert!(text.contains("高 5.30 → 已消失"), "{text}");
}

#[test]
fn grf_008_finding_run_labels_changed_gone_and_reappeared_findings_individually() {
    let text = render::text(
        "finding.run",
        &serde_json::json!({
            "documents": 3, "findings_new": 1, "findings_changed": 1, "findings_gone": 1,
            "pending": 0, "failed": 0, "caught_up": true, "interrupted": false,
            "budget_reached": false, "yielded": false,
            "risk_changes_total": 3,
            "risk_changes": [
                {"id":"fnd_00000000000000000000000000000001", "title":"大量个人信息暴露", "from":"中 2.00", "to":"高 4.00"},
                {"id":"fnd_00000000000000000000000000000002", "title":"高权限账号暴露", "from":"高 5.30", "to":"已消失"},
                {"id":"fnd_00000000000000000000000000000003", "title":"凭据集中存放", "from":"新增", "to":"高 5.30"}
            ]
        }),
    );
    assert!(
        text.contains("大量个人信息暴露  中 2.00 → 高 4.00"),
        "{text}"
    );
    assert!(text.contains("高权限账号暴露  高 5.30 → 已消失"), "{text}");
    assert!(text.contains("凭据集中存放  新增 → 高 5.30"), "{text}");
}

#[test]
fn grf_008_finding_run_marks_an_incomplete_receipt() {
    let text = render::text(
        "finding.run",
        &serde_json::json!({
            "documents": 1, "findings_new": 0, "findings_changed": 1, "findings_gone": 0,
            "pending": 1, "failed": 0, "caught_up": false, "interrupted": true,
            "budget_reached": false, "yielded": false,
            "risk_changes_total": 2,
            "risk_changes": [{
                "id":"fnd_00000000000000000000000000000001",
                "title":"高权限账号暴露", "from":"高 5.30", "to":"已消失"
            }]
        }),
    );
    assert!(
        text.contains("还没算完，到现在为止有 2 条风险变了，列出 1 条"),
        "{text}"
    );
    assert!(
        text.contains("其余变化请用 clairmap finding list --include-gone 查看"),
        "{text}"
    );
}
