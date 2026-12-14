//! 风险发现命令的 CLI 参数与覆盖输出。

use clairmap_contracts::finding::{FindingList, RiskCoverage};

use super::*;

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
