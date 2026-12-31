//! 数据库内存保护的入口限制、配置兼容和独立进程的自检。

mod common;

use common::Sandbox;
use serde_json::Value;

const KEY: &str = "performance.database_memory_protection";
const LEGACY: &str = "performance.high_throughput";
const BAD_CONFIG: &str = "DATABASE_MEMORY_PROTECTION_CONFIG_UNREADABLE";

fn report(sandbox: &Sandbox) -> Value {
    let output = sandbox.run(&["doctor", "--json"]);
    let envelope: Value = serde_json::from_str(&output.stdout).unwrap();
    envelope["data"].clone()
}

#[test]
fn sec_007_database_memory_protection_requires_a_terminal_to_turn_it_off() {
    let sandbox = Sandbox::new("memory-protection");
    sandbox.init();
    let default = report(&sandbox);
    let status = &default["database_memory_protection"];
    assert_eq!(status["configured"], false);
    assert_eq!(status["source"], "default");
    assert_eq!(status["active"], false);
    assert_eq!(status["restart_required"], false);
    assert_eq!(default["high_throughput"]["active"], true);
    assert!(
        !default["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "HIGH_THROUGHPUT_ON")
    );

    sandbox
        .run(&["config", "set", KEY, "true", "--json"])
        .success();
    let enabled = report(&sandbox);
    assert_eq!(enabled["database_memory_protection"]["configured"], true);
    assert_eq!(enabled["database_memory_protection"]["source"], "global");
    assert_eq!(enabled["database_memory_protection"]["active"], true);
    assert_eq!(enabled["high_throughput"]["active"], false);
    let path = sandbox.data().join("config.toml");
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains("high_throughput = false"));
    assert!(!saved.contains("database_memory_protection"));
    for params in [
        &["config", "set", KEY, "false"][..],
        &["config", "set", LEGACY, "true"][..],
        &["config", "unset", KEY][..],
        &["config", "unset", LEGACY][..],
    ] {
        for options in [&["--json"][..], &["--json", "--yes"][..]] {
            let args = params.iter().chain(options).copied().collect::<Vec<_>>();
            assert_eq!(sandbox.run(&args).code, 2);
        }
    }
    assert_eq!(std::fs::read_to_string(&path).unwrap(), saved);
}

/// 关着是平常状态：没设过、写明了关，命令都不带提示。以前关着时每条命令都带 `HIGH_THROUGHPUT_ON`。
#[test]
fn sec_007_commands_say_nothing_while_the_protection_is_off() {
    let sandbox = Sandbox::new("memory-protection-quiet");
    sandbox.init();
    for text in ["", "[performance]\nhigh_throughput = true\n"] {
        std::fs::write(sandbox.data().join("config.toml"), text).unwrap();
        for command in [&["project", "list"][..], &["pipeline", "status"][..]] {
            let plain = sandbox.run(command).success();
            assert_eq!(plain.stderr, "", "{command:?} {text}");
            assert!(!plain.stdout.contains("内存保护"), "{command:?} {text}");
            let args = [command, &["--json"][..]].concat();
            let json = sandbox.run(&args).success();
            for code in ["HIGH_THROUGHPUT", "MEMORY_PROTECTION"] {
                assert!(!json.stdout.contains(code), "{command:?} {text}");
            }
        }
    }
}

/// 还没初始化的数据目录，只有一份配置文件。自检这时不用读规则，快得多；没有库可开，读回靠内存探针。
fn only_config(name: &str, text: &str) -> Sandbox {
    let sandbox = Sandbox::new(name);
    std::fs::create_dir_all(sandbox.data()).unwrap();
    std::fs::write(sandbox.data().join("config.toml"), text).unwrap();
    sandbox
}

#[test]
fn sec_007_database_memory_protection_ignores_environment() {
    const OLD: &str = "CLAIRMAP_PERFORMANCE_HIGH_THROUGHPUT";
    const NEW: &str = "CLAIRMAP_PERFORMANCE_DATABASE_MEMORY_PROTECTION";
    for on in [true, false] {
        let sandbox = only_config(
            "memory-protection-environment",
            &format!("[performance]\nhigh_throughput = {}\n", !on),
        );
        // 环境变量都写成和文件相反的意思。
        let opposite = |name: &str| {
            let wanted = !on;
            (if name == OLD { !wanted } else { wanted }).to_string()
        };
        for names in [&[OLD][..], &[NEW][..], &[OLD, NEW][..]] {
            let mut command = sandbox.command(&["doctor", "--json"]);
            for name in names {
                command.env(name, opposite(name));
            }
            let output = command.output().unwrap();
            let data: Value = serde_json::from_slice(&output.stdout).unwrap();
            let state = &data["data"]["database_memory_protection"];
            assert_eq!(state["active"], on);
            assert_eq!(state["configured"], on);
            let findings = data["data"]["findings"].as_array().unwrap();
            let told: Vec<&str> = findings
                .iter()
                .filter(|finding| finding["code"] == "HIGH_THROUGHPUT_ENV")
                .map(|finding| finding["message"].as_str().unwrap())
                .collect();
            assert_eq!(told.len(), 1);
            for name in [OLD, NEW] {
                assert_eq!(
                    told[0].contains(name),
                    names.contains(&name),
                    "只列出现的变量"
                );
            }
            assert!(
                !findings
                    .iter()
                    .any(|finding| finding["code"] == "CONFIG_ENV_UNKNOWN")
            );
        }
    }
    let sandbox = Sandbox::new("memory-protection-environment-text");
    sandbox.init();
    let output = sandbox
        .command(&["pipeline", "status"])
        .env(OLD, "ignored-test-value")
        .output()
        .unwrap();
    assert!(output.status.success());
    let text = String::from_utf8(output.stderr).unwrap();
    assert!(text.contains(OLD));
    assert!(!text.contains("ignored-test-value"));

    // 普通命令：重定向时屏幕上不说，JSON 里恰好一条。
    let run = |args: &[&str]| {
        let mut command = sandbox.command(args);
        let output = command.env(OLD, "false").env(NEW, "true").output().unwrap();
        assert!(output.status.success());
        output
    };
    let text = run(&["project", "list"]);
    assert_eq!(String::from_utf8(text.stderr).unwrap(), "");
    let json = run(&["project", "list", "--json"]);
    assert_eq!(String::from_utf8(json.stderr).unwrap(), "");
    let data: Value = serde_json::from_slice(&json.stdout).unwrap();
    let advice = data["advice"].as_array().unwrap();
    let told = advice
        .iter()
        .filter(|item| item["code"] == "HIGH_THROUGHPUT_ENV")
        .count();
    assert_eq!(told, 1);
}

#[test]
fn sec_007_doctor_prints_one_plain_line_for_the_actual_state() {
    for (text, line) in [
        ("", "数据库内存保护：关\n"),
        (
            "[performance]\nhigh_throughput = true\n",
            "数据库内存保护：关\n",
        ),
        (
            "[performance]\nhigh_throughput = false\n",
            "数据库内存保护：开\n",
        ),
        ("[performance", "数据库内存保护：开\n"),
    ] {
        let sandbox = only_config("memory-protection-line", text);
        let output = sandbox.run(&["doctor"]).stdout.replace("\r\n", "\n");
        assert_eq!(output.matches("数据库内存保护：").count(), 1, "{text}");
        assert!(output.contains(line), "{text}");
        assert!(!output.contains("高吞吐"));
        assert_eq!(output.contains("这次先按打开运行"), text == "[performance");
    }
}

#[test]
fn sec_007_bad_config_fallback_is_reported_only_where_it_applies() {
    let sandbox = Sandbox::new("memory-protection-invalid");
    sandbox.init();
    let path = sandbox.data().join("config.toml");
    for content in ["[performance", "[performance]\nhigh_throughput = []"] {
        let data = report(&only_config("memory-protection-invalid-report", content));
        let state = &data["database_memory_protection"];
        assert_eq!(state["active"], true);
        assert_eq!(state["configured"], Value::Null);
        assert_eq!(state["source"], Value::Null);
        assert_eq!(state["restart_required"], Value::Null);
        assert!(
            data["findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|finding| finding["code"] == BAD_CONFIG)
        );

        std::fs::write(&path, content).unwrap();
        // --quiet 和重定向都不省略这一句，而且只说一次。
        let text = sandbox.run(&["project", "list", "--quiet"]).success();
        assert_eq!(text.stderr.matches("这次先按打开运行").count(), 1);
        let json = sandbox.run(&["project", "list", "--json"]).success();
        assert_eq!(json.stdout.matches(BAD_CONFIG).count(), 1);
        assert!(!json.stderr.contains("这次先按打开运行"));
        // 本来就要读配置的命令照原来的错误失败，不附“继续运行”的话。
        let rejected = sandbox.run(&["config", "list", "--json"]);
        assert_eq!(rejected.code, 2);
        assert!(!rejected.stdout.contains(BAD_CONFIG));
        // 不开库的命令不提。
        assert!(
            !sandbox
                .run(&["key", "path"])
                .stderr
                .contains("这次先按打开运行")
        );
    }
}

#[test]
fn sec_007_the_new_command_key_is_rejected_in_the_file() {
    let sandbox = only_config(
        "memory-protection-unknown-file-key",
        "[performance]\ndatabase_memory_protection = false\n",
    );
    let rejected = sandbox.run(&["config", "list"]);
    assert_eq!(rejected.code, 2);
    assert!(
        rejected
            .stderr
            .contains("这一项在配置文件里写作 performance.high_throughput，true 是关、false 是开")
    );
    assert_eq!(
        report(&sandbox)["database_memory_protection"]["active"],
        true
    );
}
