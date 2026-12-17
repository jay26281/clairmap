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
