//! D178 的入口限制与跨进程状态提示。

mod common;

use common::Sandbox;

#[test]
fn sec_007_high_throughput_requires_terminal_and_reports_the_active_mode() {
    let sandbox = Sandbox::new("high-throughput");
    sandbox.init();
    let params = ["config", "set", "performance.high_throughput", "true"];
    for options in [&["--json"][..], &["--json", "--yes"][..]] {
        let args = params.iter().chain(options).copied().collect::<Vec<_>>();
        assert_eq!(sandbox.run(&args).code, 2);
    }
    std::fs::write(
        sandbox.data().join("config.toml"),
        "[performance]\nhigh_throughput = true\n",
    )
    .unwrap();
    let status = sandbox.run(&["pipeline", "status", "--json"]).success();
    let envelope: serde_json::Value = serde_json::from_str(&status.stdout).unwrap();
    assert!(
        envelope["advice"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["code"] == "HIGH_THROUGHPUT_ON")
    );
    let status = sandbox.run(&["pipeline", "status"]).success();
    assert!(
        status
            .stdout
            .contains("高吞吐模式：开（数据库内存保护已关闭）")
    );
    let doctor = sandbox.run(&["doctor", "--json"]);
    let envelope: serde_json::Value = serde_json::from_str(&doctor.stdout).unwrap();
    let data = &envelope["data"];
    assert_eq!(data["high_throughput"]["active"], true);
    assert!(
        data["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "HIGH_THROUGHPUT_ON")
    );
}
