//! 配置命令的测试（ARC-013、SEC-012、LOG-001、LOG-003）：键目录与契约一致、默认值与全局文件的优先级、
//! 按 Schema 校验、原子写入、只记键名的审计、先审计后出效果（审计失败时文件从头到尾没有动过，替换失败时补记失败事件）。
//! 文件层的单元测试在 `config.rs`。

use std::cell::RefCell;
use std::fs;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use clairmap_contracts::audit::Via;
use clairmap_contracts::cli::ErrorCode;
use clairmap_contracts::config::{Config, ParseConfig, SandboxConfig};
use clairmap_contracts::config_cmd::{
    ConfigChangeResult, ConfigEntry, ConfigList, ConfigSource, ConfigValueType,
    ProjectConfigChangeResult,
};
use clairmap_contracts::project::ProjectDetail;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::*;
use crate::Engine;
use crate::config::{self, Kind};
use crate::modules::audit::test_support::break_chain_head;
use crate::modules::audit::{ChainVerdict, EventSummary, list_events, verify_chain};
use crate::modules::project::{self, LifecycleLock};
use crate::runtime::test_support::Env;

fn ok<T: DeserializeOwned>(engine: &Engine, name: &str, params: Value) -> T {
    let reply = engine
        .run_command(name, params)
        .unwrap_or_else(|error| panic!("{name} 应成功：{error}"));
    assert!(reply.error.is_none());
    serde_json::from_value(reply.data).expect("输出符合契约")
}

fn fail(engine: &Engine, name: &str, params: Value) -> CommandError {
    match engine.run_command(name, params) {
        Err(error) => error,
        Ok(reply) => panic!("{name} 应失败：{:?}", reply.data),
    }
}

fn get(engine: &Engine, key: &str) -> ConfigEntry {
    ok(engine, "config.get", json!({ "key": key }))
}

fn set(engine: &Engine, key: &str, value: &str) -> ConfigChangeResult {
    ok(engine, "config.set", json!({ "key": key, "value": value }))
}

fn config_file(env: &Env) -> std::path::PathBuf {
    env.data_dir().join("config.toml")
}

/// 全局链上指定动作的事件。
fn events(engine: &Engine, action: &str) -> Vec<EventSummary> {
    let runtime = engine.runtime().expect("状态");
    list_events(&runtime.global)
        .expect("读事件")
        .into_iter()
        .filter(|event| event.action == action)
        .collect()
}

fn leftovers(env: &Env) -> Vec<String> {
    fs::read_dir(env.data_dir())
        .expect("读数据目录")
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".tmp"))
        .collect()
}

#[test]
fn arc_013_the_key_catalog_is_derived_from_the_config_contract() {
    let keys: Vec<(&str, &Kind)> = config::catalog()
        .iter()
        .map(|info| (info.path.as_str(), &info.kind))
        .collect();
    let paths: Vec<&str> = keys.iter().map(|(path, _)| *path).collect();
    assert_eq!(
        paths,
        [
            "data_dir",
            "display.mask_secrets",
            "extract.doc_timeout_secs",
            "extract.max_mentions_per_doc",
            "extract.threads",
            "extract.yara_max_mb",
            "import.allow_extensions",
            "import.deny_extensions",
            "import.exclude",
            "import.io_threads",
            "import.max_file_size_mb",
            "import.max_files",
            "import.on_duplicate",
            "import.skip_hidden",
            "key_dir",
            "log.hash_file_names",
            "log.level",
            "mcp.plaintext_confirmed",
            "ocr.enabled",
            "ocr.threads",
            "parse.confirm_minutes",
            "parse.on_long_tree",
            "performance.database_memory_protection",
            "pipeline.llm_auto",
            "sandbox.max_output_mb",
            "sandbox.memory_mb",
            "sandbox.min_level",
            "sandbox.timeout_secs",
            "sandbox.workers",
        ],
        "契约里的每个字段都有对应的键；加了字段而这里没跟上时测试会失败"
    );
    let kind = |path: &str| {
        keys.iter()
            .find(|(p, _)| *p == path)
            .map(|(_, kind)| (*kind).clone())
    };
    assert_eq!(kind("display.mask_secrets"), Some(Kind::Boolean));
    assert_eq!(kind("mcp.plaintext_confirmed"), Some(Kind::Boolean));
    assert_eq!(kind("ocr.enabled"), Some(Kind::Boolean));
    assert_eq!(kind("pipeline.llm_auto"), Some(Kind::Boolean));
    // 切片 8（ADR-0039 D101）：抽取的四个整数键，范围取自契约 Schema。
    assert_eq!(
        kind("extract.threads"),
        Some(Kind::Integer { min: 0, max: 16 })
    );
    assert_eq!(
        kind("extract.doc_timeout_secs"),
        Some(Kind::Integer { min: 30, max: 3600 })
    );
    assert_eq!(
        kind("extract.max_mentions_per_doc"),
        Some(Kind::Integer {
            min: 1000,
            max: 5_000_000
        })
    );
    assert_eq!(
        kind("extract.yara_max_mb"),
        Some(Kind::Integer { min: 1, max: 4096 })
    );
    assert_eq!(
        kind("ocr.threads"),
        Some(Kind::Integer { min: 0, max: 16 }),
        "切片 6：0 为自动"
    );
    assert_eq!(kind("import.exclude"), Some(Kind::TextList));
    assert_eq!(kind("import.allow_extensions"), Some(Kind::TextList));
    assert_eq!(kind("import.deny_extensions"), Some(Kind::TextList));
    assert_eq!(kind("import.skip_hidden"), Some(Kind::Boolean));
    assert_eq!(
        kind("import.on_duplicate"),
        Some(Kind::Choice(vec!["append".into(), "remind".into()]))
    );
    assert_eq!(
        kind("import.io_threads"),
        Some(Kind::Integer {
            min: 0,
            max: u64::from(u32::MAX)
        })
    );
    assert_eq!(
        kind("import.max_files"),
        Some(Kind::Integer {
            min: 0,
            max: u64::MAX >> 1
        })
    );
    assert_eq!(kind("data_dir"), Some(Kind::Text));
    assert_eq!(
        kind("sandbox.min_level"),
        Some(Kind::Choice(vec![
            "L0".into(),
            "L1".into(),
            "L2".into(),
            "L3".into()
        ]))
    );
    assert_eq!(
        kind("log.level"),
        Some(Kind::Choice(
            ["error", "warn", "info", "debug", "trace"]
                .map(String::from)
                .to_vec()
        ))
    );
    // 解析的两个键（ADR-0036 D62 第 3 点、D64）：范围与选项取自契约常量。
    assert_eq!(
        kind("parse.confirm_minutes"),
        Some(Kind::Integer {
            min: u64::from(ParseConfig::CONFIRM_MINUTES.min),
            max: u64::from(ParseConfig::CONFIRM_MINUTES.max),
        })
    );
    assert_eq!(
        kind("parse.on_long_tree"),
        Some(Kind::Choice(vec!["continue".into(), "hold".into()]))
    );
    // 沙箱的数值键：范围取自契约常量（规范 sandbox.md 第 6.1 节）。
    for (path, range) in [
        ("sandbox.workers", SandboxConfig::WORKERS),
        ("sandbox.memory_mb", SandboxConfig::MEMORY_MB),
        ("sandbox.timeout_secs", SandboxConfig::TIMEOUT_SECS),
        ("sandbox.max_output_mb", SandboxConfig::MAX_OUTPUT_MB),
    ] {
        assert_eq!(
            kind(path),
            Some(Kind::Integer {
                min: u64::from(range.min),
                max: u64::from(range.max),
            }),
            "{path}"
        );
    }
    assert_eq!(
        kind("import.max_file_size_mb"),
        Some(Kind::Integer {
            min: 0,
            max: u64::MAX >> 1
        })
    );
    // 每个键都有说明。
    assert!(
        config::catalog()
            .iter()
            .all(|info| !info.description.is_empty())
    );
    // 缺省值来自契约：永远输出的布尔键与带缺省值的键与 Config::default() 一致。
    let defaults = serde_json::to_value(Config::default()).expect("序列化");
    assert_eq!(defaults["display"]["mask_secrets"], false);
    assert_eq!(defaults["ocr"]["enabled"], true);
    assert_eq!(defaults["ocr"]["threads"], 0);
    assert_eq!(defaults["import"]["skip_hidden"], false, "缺省导入隐藏文件");
    assert_eq!(defaults["import"]["on_duplicate"], "append");
    assert_eq!(defaults["import"]["max_files"], 5_000_000);
    assert_eq!(defaults["parse"]["confirm_minutes"], 30);
    assert_eq!(defaults["parse"]["on_long_tree"], "continue");
}

#[test]
fn arc_013_defaults_apply_until_the_global_file_overrides_them() {
    let env = Env::new();
    let engine = env.engine();

    // 没有文件：全部是缺省值；读取不创建任何东西（config get/list 不需要状态）。
    let list: ConfigList = ok(&engine, "config.list", json!({}));
    assert!(!list.exists);
    assert!(list.path.ends_with("config.toml"));
    let listed_keys: Vec<_> = list
        .entries
        .iter()
        .map(|entry| entry.key.as_str())
        .collect();
    let catalog_keys: Vec<_> = config::catalog()
        .iter()
        .map(|info| info.path.as_str())
        .collect();
    assert_eq!(listed_keys, catalog_keys);
    assert!(list.entries.iter().all(|entry| !entry.is_set));
    assert!(!env.data_dir().exists(), "只读的配置命令不得创建数据目录");
    let mcp = get(&engine, "mcp.plaintext_confirmed");
    assert_eq!((mcp.value, mcp.is_set), (json!(false), false));
    assert_eq!(mcp.env_var, None);
    let ocr = get(&engine, "ocr.enabled");
    assert_eq!((ocr.value, ocr.is_set), (json!(true), false));
    let llm_auto = get(&engine, "pipeline.llm_auto");
    assert_eq!((llm_auto.value, llm_auto.env_var), (json!(false), None));
    let level = get(&engine, "sandbox.min_level");
    assert_eq!((level.value, level.is_set), (json!("L1"), false), "缺省 L1");
    assert_eq!(level.value_type, ConfigValueType::Choice);
    assert_eq!(level.choices, ["L0", "L1", "L2", "L3"]);
    assert_eq!(level.env_var, None, "只认全局文件，没有环境变量");
    // 沙箱的数值键：缺省值来自契约常量，可以用环境变量设置。
    for (key, range, var) in [
        (
            "sandbox.workers",
            SandboxConfig::WORKERS,
            "CLAIRMAP_SANDBOX_WORKERS",
        ),
        (
            "sandbox.memory_mb",
            SandboxConfig::MEMORY_MB,
            "CLAIRMAP_SANDBOX_MEMORY_MB",
        ),
        (
            "sandbox.timeout_secs",
            SandboxConfig::TIMEOUT_SECS,
            "CLAIRMAP_SANDBOX_TIMEOUT_SECS",
        ),
        (
            "sandbox.max_output_mb",
            SandboxConfig::MAX_OUTPUT_MB,
            "CLAIRMAP_SANDBOX_MAX_OUTPUT_MB",
        ),
    ] {
        let entry = get(&engine, key);
        assert_eq!(
            (entry.value, entry.is_set, entry.source),
            (json!(range.default), false, ConfigSource::Default),
            "{key}"
        );
        assert_eq!(entry.env_var.as_deref(), Some(var), "{key}");
    }
    assert!(
        get(&engine, "import.exclude")
            .value
            .as_array()
            .is_some_and(Vec::is_empty)
    );
    // 导入的缺省值（ING-005、ING-011、D30、D34）：没有设置过的键给出缺省值，不是 null（io_threads 与大小上限本来就没有缺省）。
    for (key, expected) in [
        ("import.on_duplicate", json!("append")),
        ("import.skip_hidden", json!(false)),
        ("import.max_files", json!(5_000_000)),
        ("import.io_threads", Value::Null),
        ("import.max_file_size_mb", Value::Null),
        ("import.allow_extensions", json!([])),
        ("import.deny_extensions", json!([])),
    ] {
        let entry = get(&engine, key);
        assert_eq!((entry.value, entry.is_set), (expected, false), "{key}");
    }
    assert_eq!(
        get(&engine, "import.on_duplicate").choices,
        ["append", "remind"]
    );

    // 全局文件覆盖缺省值：设置后立即生效，换一个引擎实例（下一次命令行调用）读到的也一样。
    let changed = set(&engine, "ocr.enabled", "false");
    assert!(changed.changed);
    assert_eq!(
        (changed.entry.value, changed.entry.is_set),
        (json!(false), true)
    );
    let text = fs::read_to_string(config_file(&env)).expect("读配置文件");
    assert!(
        text.contains("[ocr]") && text.contains("enabled = false"),
        "{text}"
    );
    let next = env.engine();
    assert_eq!(get(&next, "ocr.enabled").value, json!(false));
    let list: ConfigList = ok(&next, "config.list", json!({}));
    assert!(list.exists);
    assert_eq!(list.entries.iter().filter(|entry| entry.is_set).count(), 1);
    // 未设置的键不会被一并写进文件。
    assert!(
        !text.contains("mask_secrets") && !text.contains("sandbox"),
        "{text}"
    );

    // 删除设置恢复缺省值。
    let reverted: ConfigChangeResult = ok(&next, "config.unset", json!({ "key": "ocr.enabled" }));
    assert!(reverted.changed);
    assert_eq!(
        (reverted.entry.value, reverted.entry.is_set),
        (json!(true), false)
    );
    let text = fs::read_to_string(config_file(&env)).expect("读配置文件");
    assert!(!text.contains("enabled"), "空的 [ocr] 表一并删除：{text}");
    // 删除没有设置过的键：没有变化。
    let idle: ConfigChangeResult = ok(&next, "config.unset", json!({ "key": "ocr.enabled" }));
    assert!(!idle.changed);
}

#[test]
fn arc_013_values_are_parsed_by_key_type_and_validated_against_the_contract() {
    let env = Env::new();
    let engine = env.engine();
    ok::<ConfigChangeResult>(
        &engine,
        "config.set",
        json!({ "key": "sandbox.workers", "value": "4" }),
    );
    set(&engine, "sandbox.min_level", "L2");
    set(&engine, "log.level", "debug");
    set(&engine, "import.max_file_size_mb", " 512 ");
    set(&engine, "import.exclude", r#"["*.tmp", "~$*"]"#);
    set(&engine, "log.hash_file_names", "true");
    set(&engine, "import.on_duplicate", "remind");
    set(&engine, "import.io_threads", "8");
    set(&engine, "import.skip_hidden", "true");
    set(&engine, "import.max_files", " 1000 ");
    set(&engine, "import.allow_extensions", r#"["docx", "xlsx"]"#);
    set(&engine, "import.deny_extensions", r#"["tmp"]"#);
    let next = env.engine();
    assert_eq!(get(&next, "sandbox.workers").value, json!(4));
    assert_eq!(get(&next, "sandbox.min_level").value, json!("L2"));
    assert_eq!(get(&next, "log.level").value, json!("debug"));
    assert_eq!(get(&next, "import.max_file_size_mb").value, json!(512));
    assert_eq!(get(&next, "import.exclude").value, json!(["*.tmp", "~$*"]));
    assert_eq!(get(&next, "log.hash_file_names").value, json!(true));
    assert_eq!(get(&next, "import.on_duplicate").value, json!("remind"));
    assert_eq!(get(&next, "import.io_threads").value, json!(8));
    assert_eq!(get(&next, "import.skip_hidden").value, json!(true));
    assert_eq!(get(&next, "import.max_files").value, json!(1000));
    assert_eq!(
        get(&next, "import.allow_extensions").value,
        json!(["docx", "xlsx"])
    );
    assert_eq!(get(&next, "import.deny_extensions").value, json!(["tmp"]));
    // 写出的文件是合法的 Config。
    let text = fs::read_to_string(config_file(&env)).expect("读配置文件");
    let table: toml::Table = text.parse().expect("TOML");
    let json = serde_json::to_value(&table).expect("转 JSON");
    let parsed: Config = serde_json::from_value(json).expect("符合 Config");
    assert_eq!(parsed.sandbox.workers, 4);
    assert_eq!(parsed.import.exclude, ["*.tmp", "~$*"]);
    assert_eq!(
        parsed.import.on_duplicate,
        clairmap_contracts::ingest::DuplicatePolicy::Remind
    );
    assert_eq!(parsed.import.io_threads, Some(8));
    assert!(parsed.import.skip_hidden);
    assert_eq!(parsed.import.max_files, 1000);
    assert_eq!(parsed.import.allow_extensions, ["docx", "xlsx"]);
    assert_eq!(parsed.import.deny_extensions, ["tmp"]);
    assert!(text.starts_with("# clairmap 全局配置"), "{text}");
    assert!(
        leftovers(&env).is_empty(),
        "不留临时文件：{:?}",
        leftovers(&env)
    );
}

#[test]
fn arc_013_invalid_keys_and_values_are_rejected_and_nothing_is_written_or_audited() {
    let env = Env::new();
    let engine = env.engine();
    engine.run_command("init", Value::Null).expect("初始化");
    let events_before = engine.runtime().expect("状态").audit_event_total();

    // 未知键：给出最接近的候选；一组配置的名字：列出其中的键。
    let unknown = fail(
        &engine,
        "config.set",
        json!({ "key": "display.mask_secret", "value": "true" }),
    );
    assert_eq!(unknown.code, ErrorCode::Usage);
    assert!(
        unknown.message.contains("display.mask_secrets"),
        "{}",
        unknown.message
    );
    let nonsense = fail(&engine, "config.get", json!({ "key": "nonsense.key" }));
    assert_eq!(nonsense.code, ErrorCode::Usage);
    assert!(nonsense.message.contains("未知的配置键"));
    let section = fail(&engine, "config.get", json!({ "key": "display" }));
    assert!(
        section.message.contains("display.mask_secrets"),
        "{}",
        section.message
    );
    assert_eq!(
        fail(&engine, "config.unset", json!({ "key": "sandbox" })).code,
        ErrorCode::Usage
    );

    // 值不符合类型。
    for (key, value) in [
        ("display.mask_secrets", "yes"),
        ("display.mask_secrets", "TRUE"),
        ("sandbox.workers", "-1"),
        ("sandbox.workers", "4294967296"),
        ("sandbox.workers", "many"),
        ("sandbox.workers", "65"),
        ("sandbox.memory_mb", "255"),
        ("sandbox.memory_mb", "65537"),
        ("sandbox.timeout_secs", "4"),
        ("sandbox.timeout_secs", "14401"),
        ("sandbox.max_output_mb", "0"),
        ("sandbox.max_output_mb", "65537"),
        ("import.max_file_size_mb", "9223372036854775808"),
        ("sandbox.min_level", "L9"),
        ("sandbox.min_level", "l2"),
        ("log.level", "verbose"),
        ("import.exclude", "*.tmp"),
        ("import.exclude", "[1, 2]"),
        ("import.exclude", "[\"a\", [\"b\"]]"),
        ("import.on_duplicate", "skip"),
        ("import.on_duplicate", "Append"),
        ("import.io_threads", "-1"),
        ("import.io_threads", "4294967296"),
        ("import.io_threads", "auto"),
        ("import.max_files", "many"),
        ("import.max_files", "-5"),
        ("import.skip_hidden", "yes"),
        ("import.allow_extensions", ".docx"),
        ("import.deny_extensions", "[1]"),
    ] {
        let error = fail(&engine, "config.set", json!({ "key": key, "value": value }));
        assert_eq!(error.code, ErrorCode::Usage, "{key} = {value}");
        assert!(error.message.contains(key), "{}", error.message);
        assert!(error.hint.is_some());
    }
    let level = fail(
        &engine,
        "config.set",
        json!({ "key": "sandbox.min_level", "value": "L9" }),
    );
    assert!(
        level.message.contains("L0、L1、L2、L3"),
        "可选值要列出来：{}",
        level.message
    );
    // 数据目录与密钥目录决定配置文件自己的位置：拒绝。
    for key in ["data_dir", "key_dir"] {
        let reserved = fail(
            &engine,
            "config.set",
            json!({ "key": key, "value": "D:/x" }),
        );
        assert_eq!(reserved.code, ErrorCode::Usage);
        assert!(
            reserved.message.contains("决定配置文件自己所在的位置"),
            "{}",
            reserved.message
        );
    }

    assert!(!config_file(&env).exists(), "失败的修改不写文件");
    assert_eq!(
        engine.runtime().expect("状态").audit_event_total(),
        events_before,
        "校验失败发生在写入之前：不记事件"
    );
}

#[test]
fn arc_013_a_hand_edited_file_is_validated_not_silently_ignored() {
    let env = Env::new();
    let engine = env.engine();
    fs::create_dir_all(env.data_dir()).expect("数据目录");
    let path = config_file(&env);

    // 未知键。
    fs::write(&path, "[display]\nmask_secret = true\n").expect("写文件");
    let error = fail(
        &engine,
        "config.get",
        json!({ "key": "display.mask_secrets" }),
    );
    assert_eq!(error.code, ErrorCode::Usage);
    assert!(error.message.contains("mask_secret"), "{}", error.message);
    assert!(error.message.contains("config.toml"), "{}", error.message);
    assert_eq!(
        fail(&engine, "config.list", json!({})).code,
        ErrorCode::Usage
    );
    // 类型不符。
    fs::write(&path, "[ocr]\nenabled = \"yes\"\n").expect("写文件");
    assert_eq!(
        fail(&engine, "config.get", json!({ "key": "ocr.enabled" })).code,
        ErrorCode::Usage
    );
    // TOML 语法错误：带行号。
    fs::write(&path, "[ocr]\nenabled = true\n[broken\n").expect("写文件");
    let syntax = fail(&engine, "config.get", json!({ "key": "ocr.enabled" }));
    assert!(syntax.message.contains("第 3 行"), "{}", syntax.message);
    // 不是 UTF-8。
    fs::write(&path, [0xff, 0xfe, 0x00]).expect("写文件");
    assert_eq!(
        fail(&engine, "config.list", json!({})).code,
        ErrorCode::Usage
    );

    // 无效的文件不会被 set 悄悄覆盖。
    fs::write(&path, "[display]\nmask_secret = true\n").expect("写文件");
    let refused = fail(
        &engine,
        "config.set",
        json!({ "key": "ocr.enabled", "value": "false" }),
    );
    assert_eq!(refused.code, ErrorCode::Usage);
    assert_eq!(
        fs::read_to_string(&path).expect("读"),
        "[display]\nmask_secret = true\n",
        "无效的文件原样保留，由用户处理"
    );
    // 移走无效的文件后恢复缺省。
    fs::remove_file(&path).expect("移走");
    assert_eq!(get(&engine, "display.mask_secrets").value, json!(false));
    // 太大的文件被拒绝。
    fs::write(&path, vec![b'#'; (1 << 20) + 10]).expect("写文件");
    let big = fail(&engine, "config.list", json!({}));
    assert!(big.message.contains("太大"), "{}", big.message);
}

#[test]
fn arc_013_config_changes_are_audited_with_key_names_only() {
    let env = Env::new();
    let engine = env.engine();
    set(
        &engine,
        "import.exclude",
        r#"["secret-*.docx", "D:/客户资料/**"]"#,
    );
    set(&engine, "log.level", "debug");
    set(&engine, "log.level", "debug"); // 值没变：不写、不记
    ok::<ConfigChangeResult>(&engine, "config.unset", json!({ "key": "log.level" }));

    let changes = events(&engine, "config_change");
    assert_eq!(changes.len(), 3, "两次设置与一次删除；重复的设置不记事件");
    let keys: Vec<&str> = changes
        .iter()
        .map(|event| {
            event.detail.as_ref().expect("有 detail")["key"]
                .as_str()
                .expect("key")
        })
        .collect();
    assert_eq!(keys, ["import.exclude", "log.level", "log.level"]);
    for event in &changes {
        assert_eq!(event.outcome, "success");
        let detail = event.detail.as_ref().expect("有 detail");
        assert_eq!(
            detail.as_object().map(serde_json::Map::len),
            Some(1),
            "只有键名"
        );
        assert!(event.target.is_none());
    }
    // 值（路径、模式、日志级别）不进审计链；最低沙箱等级是唯一的例外（见 sbx_004 的审计测试）。
    let dump = format!("{:?}", changes);
    for value in ["secret-", "客户资料", "debug"] {
        assert!(!dump.contains(value), "审计事件不得含配置值：{value}");
    }
    assert!(events(&engine, "mask_mode_change").is_empty());
}

#[test]
fn sec_012_switching_the_mask_mode_is_audited_as_mask_mode_change() {
    let env = Env::new();
    let engine = env.engine();
    assert_eq!(
        get(&engine, "display.mask_secrets").value,
        json!(false),
        "默认不遮挡（D17）"
    );
    assert!(set(&engine, "display.mask_secrets", "true").changed);
    assert!(
        !set(&engine, "display.mask_secrets", "true").changed,
        "没有切换，不记事件"
    );
    assert!(set(&engine, "display.mask_secrets", "false").changed);
    ok::<ConfigChangeResult>(
        &engine,
        "config.set",
        json!({ "key": "display.mask_secrets", "value": "true" }),
    );
    ok::<ConfigChangeResult>(
        &engine,
        "config.unset",
        json!({ "key": "display.mask_secrets" }),
    );

    let switches = events(&engine, "mask_mode_change");
    let states: Vec<bool> = switches
        .iter()
        .map(|event| {
            event.detail.as_ref().expect("有 detail")["enabled"]
                .as_bool()
                .expect("enabled")
        })
        .collect();
    assert_eq!(
        states,
        [true, false, true, false],
        "每次切换都记，含 unset 回到缺省的关闭"
    );
    for event in &switches {
        let detail = event.detail.as_ref().expect("有 detail");
        assert_eq!(detail["key"], "display.mask_secrets");
        assert_eq!(event.outcome, "success");
    }
    assert!(
        events(&engine, "config_change").is_empty(),
        "遮挡模式不另记 config_change"
    );
}

#[test]
fn log_003_a_failed_audit_write_fails_the_change_and_the_file_is_never_touched() {
    let env = Env::new();
    let engine = env.engine();
    set(&engine, "sandbox.min_level", "L1");
    let before = fs::read(config_file(&env)).expect("读配置文件");

    // 弄坏审计链头：之后追加事件会失败。
    let runtime = engine.runtime().expect("状态");
    break_chain_head(&runtime.global);

    let error = fail(
        &engine,
        "config.set",
        json!({ "key": "sandbox.min_level", "value": "L3" }),
    );
    assert_eq!(error.code, ErrorCode::Internal);
    assert!(error.message.contains("配置没有改变"), "{}", error.message);
    assert_eq!(
        fs::read(config_file(&env)).expect("读配置文件"),
        before,
        "审计失败即操作失败：新文件只是临时文件，目标从头到尾没有动过"
    );
    assert_eq!(get(&engine, "sandbox.min_level").value, json!("L1"));
    assert!(leftovers(&env).is_empty());

    // 原来没有文件时，失败的修改不留下文件。
    let fresh = Env::new();
    let other = fresh.engine();
    other.run_command("init", Value::Null).expect("初始化");
    break_chain_head(&other.runtime().expect("状态").global);
    assert_eq!(
        fail(
            &other,
            "config.set",
            json!({ "key": "ocr.enabled", "value": "false" })
        )
        .code,
        ErrorCode::Internal
    );
    assert!(!config_file(&fresh).exists(), "原来不存在的文件仍然不存在");
    assert!(leftovers(&fresh).is_empty(), "临时文件已清理");
}

/// 配置类（`config_change` 与 `mask_mode_change`）事件的结果与 detail，按先后。
fn outcomes(engine: &Engine, action: &str) -> Vec<(String, Value)> {
    events(engine, action)
        .into_iter()
        .map(|event| (event.outcome, event.detail.unwrap_or(Value::Null)))
        .collect()
}

/// 替换文件那一刻看到的：已提交的成功事件个数、目标文件的内容。
type Seen = (usize, Vec<u8>);

#[test]
fn log_003_the_file_is_replaced_only_after_the_audit_event_is_committed() {
    // 先审计后出效果（ADR-0028 第 4 条）：替换文件的那一刻，这次修改的事件已经提交，而目标文件还是旧的。
    let env = Env::new();
    let engine = env.engine();
    set(&engine, "sandbox.min_level", "L1");
    let before = fs::read(config_file(&env)).expect("读配置文件");
    let runtime = engine.runtime().expect("状态");

    let seen: Rc<RefCell<Option<Seen>>> = Rc::new(RefCell::new(None));
    {
        let seen = Rc::clone(&seen);
        let runtime = Arc::clone(&runtime);
        let path = config_file(&env);
        config::test_hooks::on_next_commit(move || {
            let committed = list_events(&runtime.global)
                .expect("读事件")
                .iter()
                .filter(|event| event.action == "config_change" && event.outcome == "success")
                .count();
            *seen.borrow_mut() = Some((committed, fs::read(&path).expect("读配置文件")));
            Ok(())
        });
    }
    assert!(set(&engine, "sandbox.min_level", "L3").changed);

    let (committed, content_then) = seen.borrow_mut().take().expect("替换之前挂钩运行过");
    assert_eq!(committed, 2, "第一次设置一条、这次一条：替换之前事件已提交");
    assert_eq!(content_then, before, "替换之前目标文件还是旧的");
    assert_ne!(fs::read(config_file(&env)).expect("读配置文件"), before);
    assert_eq!(get(&engine, "sandbox.min_level").value, json!("L3"));
    assert!(leftovers(&env).is_empty());
}

#[test]
fn log_003_a_failed_replacement_is_recorded_as_a_failure_and_leaves_the_file_alone() {
    let env = Env::new();
    let engine = env.engine();
    set(&engine, "log.level", "info");
    let before = fs::read(config_file(&env)).expect("读配置文件");

    config::test_hooks::on_next_commit(|| {
        Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            "测试注入的替换失败",
        ))
    });
    let error = fail(
        &engine,
        "config.set",
        json!({ "key": "log.level", "value": "debug" }),
    );
    assert_eq!(error.code, ErrorCode::Internal);
    assert!(error.message.contains("没能替换"), "{}", error.message);
    assert!(error.message.contains("配置没有改变"), "{}", error.message);
    assert!(error.message.contains("补记"), "{}", error.message);
    assert!(error.hint.is_some());
    assert_eq!(
        fs::read(config_file(&env)).expect("读配置文件"),
        before,
        "替换失败：目标文件原样"
    );
    assert!(leftovers(&env).is_empty(), "临时文件已清理");
    assert_eq!(get(&engine, "log.level").value, json!("info"));

    // 审计里：第一次设置成功；这次的事件已经提交，随后补记了失败事件（同一个键，error_class 说明失败在替换这一步）。
    let recorded = outcomes(&engine, "config_change");
    let results: Vec<&str> = recorded
        .iter()
        .map(|(outcome, _)| outcome.as_str())
        .collect();
    assert_eq!(results, ["success", "success", "failure"], "{recorded:?}");
    assert_eq!(recorded[2].1["key"], "log.level");
    assert_eq!(recorded[2].1["error_class"], "replace_failed");
    assert!(
        !format!("{recorded:?}").contains("debug"),
        "审计里没有配置值"
    );
    let runtime = engine.runtime().expect("状态");
    assert!(matches!(
        verify_chain(&runtime.global).expect("校验"),
        ChainVerdict::Intact { .. }
    ));

    // 重新运行同一条命令即可：文件换成新内容。
    assert!(set(&engine, "log.level", "debug").changed);
    assert_eq!(get(&engine, "log.level").value, json!("debug"));
}

#[test]
fn sec_012_a_failed_mask_mode_replacement_is_audited_as_a_mask_mode_failure() {
    let env = Env::new();
    let engine = env.engine();
    config::test_hooks::on_next_commit(|| Err(std::io::Error::other("测试注入的替换失败")));
    let error = fail(
        &engine,
        "config.set",
        json!({ "key": "display.mask_secrets", "value": "true" }),
    );
    assert_eq!(error.code, ErrorCode::Internal);
    assert_eq!(
        get(&engine, "display.mask_secrets").value,
        json!(false),
        "没有替换成功：遮挡模式没有开启"
    );
    let recorded = outcomes(&engine, "mask_mode_change");
    let results: Vec<&str> = recorded
        .iter()
        .map(|(outcome, _)| outcome.as_str())
        .collect();
    assert_eq!(results, ["success", "failure"], "{recorded:?}");
    assert_eq!(recorded[1].1["error_class"], "replace_failed");
    assert!(events(&engine, "config_change").is_empty());
}

#[test]
fn arc_013_config_changes_wait_for_the_lifecycle_lock_so_read_modify_write_is_serialized() {
    // 读-改-写与其他进程互相串行：别人持有生命周期锁时，修改等着，放开之后才读文件、改、换。
    let env = Env::new();
    let engine = Arc::new(env.engine());
    set(&engine, "sandbox.min_level", "L1");
    let held = LifecycleLock::acquire(&env.data_dir(), Duration::from_secs(5)).expect("取锁");

    let worker = {
        let engine = Arc::clone(&engine);
        std::thread::spawn(move || {
            engine.run_command(
                "config.set",
                json!({ "key": "sandbox.min_level", "value": "L3" }),
            )
        })
    };
    std::thread::sleep(Duration::from_millis(400));
    assert!(!worker.is_finished(), "锁还被占着，修改应当在等");
    assert_eq!(get(&engine, "sandbox.min_level").value, json!("L1"));

    drop(held);
    worker
        .join()
        .expect("线程正常结束")
        .expect("放开之后修改成功");
    assert_eq!(get(&engine, "sandbox.min_level").value, json!("L3"));
}

#[test]
fn arc_013_config_commands_are_declared_with_audit_and_state_requirements() {
    for name in ["config.get", "config.list"] {
        let spec = find(name).expect("已登记");
        assert_eq!(spec.effect, Effect::ReadOnly);
        assert!(!spec.needs_state, "{name} 只读文件，不触发初始化");
    }
    for name in ["config.set", "config.unset"] {
        let spec = find(name).expect("已登记");
        assert_eq!(spec.effect, Effect::Write);
        assert!(spec.needs_state, "{name} 要写审计事件");
        assert_eq!(
            spec.audit,
            [AuditAction::ConfigChange, AuditAction::MaskModeChange]
        );
    }
    assert_eq!(
        find("config.set").expect("已登记").mcp_tool().as_deref(),
        Some("config_set")
    );
    assert!(group_summary("config").is_some() && group_summary("project").is_some());
    // 命令组的先后：只断言 config 自己的位置。完整的相对先后由注册表的测试
    // `arc_007_published_groups_keep_their_relative_order` 看住；这里不抄全表，免得每加一个组都要改到同一行。
    let at = |name: &str| {
        groups()
            .iter()
            .position(|group| group.name == name)
            .unwrap_or_else(|| panic!("{name} 组已声明"))
    };
    assert!(at("project") < at("config") && at("config") < at("log"));
}

// ---------------------------------------------------------------------------------------------
// 环境变量层与项目层（ARC-013、ADR-0033 第 6 节）
// ---------------------------------------------------------------------------------------------

fn project_set(engine: &Engine, key: &str, value: &str) -> ProjectConfigChangeResult {
    ok(
        engine,
        "project.config-set",
        json!({ "key": key, "value": value }),
    )
}

fn project_detail(engine: &Engine, project: Option<&str>) -> ProjectDetail {
    let params = project.map_or_else(|| json!({}), |project| json!({ "project": project }));
    ok(engine, "project.show", params)
}

#[test]
fn arc_013_config_get_and_list_report_the_environment_layer_without_needing_state() {
    let env = Env::new();
    let plain = env.engine();
    set(&plain, "import.on_duplicate", "remind");
    set(&plain, "sandbox.workers", "2");

    let engine = env.engine_with_env(&[
        ("CLAIRMAP_IMPORT_ON_DUPLICATE", "append"),
        ("CLAIRMAP_OCR_ENABLED", "false"),
    ]);
    let duplicate = get(&engine, "import.on_duplicate");
    assert_eq!(duplicate.value, json!("append"), "环境变量盖过全局文件");
    assert_eq!(duplicate.source, ConfigSource::Environment);
    assert!(duplicate.is_set, "文件里仍然设置着");
    assert_eq!(
        duplicate.env_var.as_deref(),
        Some("CLAIRMAP_IMPORT_ON_DUPLICATE")
    );
    assert_eq!(
        get(&engine, "ocr.enabled").source,
        ConfigSource::Environment
    );
    assert_eq!(get(&engine, "sandbox.workers").source, ConfigSource::Global);
    assert_eq!(get(&engine, "log.level").source, ConfigSource::Default);
    assert!(get(&engine, "data_dir").env_var.is_none(), "保留键没有变量");
    let list: ConfigList = ok(&engine, "config.list", json!({}));
    assert!(
        list.entries
            .iter()
            .all(|entry| entry.source != ConfigSource::Project),
        "config list 只看本机层面"
    );

    // 全新环境里也不需要状态：只有环境变量时不初始化。
    let fresh = Env::new();
    let engine = fresh.engine_with_env(&[
        ("CLAIRMAP_SANDBOX_MEMORY_MB", "4096"),
        ("CLAIRMAP_SANDBOX_MIN_LEVEL", "L2"),
    ]);
    let memory = get(&engine, "sandbox.memory_mb");
    assert_eq!(
        (memory.value, memory.source),
        (json!(4096), ConfigSource::Environment)
    );
    // `sandbox.min_level` 只认全局文件（规范 sandbox.md 第 5.5 节）：环境变量不生效。
    let level = get(&engine, "sandbox.min_level");
    assert_eq!(
        (level.value, level.source),
        (json!("L1"), ConfigSource::Default)
    );
    assert!(!fresh.data_dir().exists() && !fresh.key_dir().exists());
}

#[test]
fn arc_013_invalid_environment_values_are_usage_errors_naming_the_variable_not_the_value() {
    let env = Env::new();
    for (var, value) in [
        ("CLAIRMAP_IMPORT_ON_DUPLICATE", "zzleak-value"),
        ("CLAIRMAP_IMPORT_ON_DUPLICATE", ""),
        ("CLAIRMAP_SANDBOX_WORKERS", "zzleak-value"),
    ] {
        let engine = env.engine_with_env(&[(var, value)]);
        for (name, params) in [
            ("config.get", json!({ "key": "ocr.enabled" })),
            ("config.list", json!({})),
            (
                "config.set",
                json!({ "key": "ocr.enabled", "value": "false" }),
            ),
        ] {
            let error = fail(&engine, name, params);
            assert_eq!(error.code, ErrorCode::Usage, "{name} {var}");
            assert!(error.message.contains(var), "{}", error.message);
            assert!(!error.message.contains("zzleak"), "{}", error.message);
            assert!(error.hint.is_some());
        }
    }
    assert!(
        !config_file(&env).exists(),
        "环境变量不合规时 config set 在写入之前失败"
    );
    // 导入同样经解析器：不合规的环境变量让导入以 USAGE 失败，不静默忽略。
    let engine = env.engine_with_env(&[("CLAIRMAP_IMPORT_SKIP_HIDDEN", "yes")]);
    let source = env.root().join("source");
    fs::create_dir_all(&source).expect("源目录");
    let error = fail(
        &engine,
        "import",
        json!({ "paths": [source.display().to_string()] }),
    );
    assert_eq!(error.code, ErrorCode::Usage);
    assert!(
        error.message.contains("CLAIRMAP_IMPORT_SKIP_HIDDEN"),
        "{}",
        error.message
    );
}

#[test]
fn arc_013_doctor_warns_about_unknown_clairmap_variables_only() {
    let env = Env::new();
    let engine = env.engine_with_env(&[
        ("CLAIRMAP_IMPORT_ON_DUPLICATES", "x"),
        ("CLAIRMAP_IMPORT_ON_DUPLICATE", "remind"),
        ("CLAIRMAP_DATA_DIR", "ignored-because-overridden"),
        ("CLAIRMAP_KEY_DIR", "ignored-because-overridden"),
        ("NOT_CLAIRMAP", "x"),
    ]);
    let report = engine.doctor().expect("自检");
    let unknown: Vec<_> = report
        .findings
        .iter()
        .filter(|finding| finding.code == crate::doctor::codes::CONFIG_ENV_UNKNOWN)
        .collect();
    assert_eq!(unknown.len(), 1, "{unknown:?}");
    assert!(unknown[0].message.contains("CLAIRMAP_IMPORT_ON_DUPLICATES"));
    assert_eq!(
        unknown[0].level,
        clairmap_contracts::system::FindingLevel::Warning
    );
    assert!(unknown[0].fix.is_some());
    assert!(report.summary.warnings >= 1);
    // 普通命令不管不认识的变量。
    assert_eq!(get(&engine, "import.on_duplicate").value, json!("remind"));
    assert!(!env.key_dir().exists(), "doctor 不初始化");
}

/// 变量名的大小写按平台：Windows 上不区分（与系统读取一致：大小写混写的变量确实生效，doctor 不得说它“不会生效”）；
/// 其他平台区分（大小写不对的变量不生效，doctor 要报，前缀也不区分大小写地筛选，小写写错的变量同样报）。
#[test]
fn arc_013_environment_variable_names_follow_the_platform_case_rules() {
    let env = Env::new();
    let engine = env.engine_with_env(&[
        ("CLAIRMAP_Import_On_Duplicate", "remind"),
        ("clairmap_import_on_duplicates", "x"),
    ]);
    let report = engine.doctor().expect("自检");
    let unknown: Vec<&str> = report
        .findings
        .iter()
        .filter(|finding| finding.code == crate::doctor::codes::CONFIG_ENV_UNKNOWN)
        .map(|finding| finding.message.as_str())
        .collect();
    assert!(
        unknown
            .iter()
            .any(|message| message.contains("clairmap_import_on_duplicates")),
        "小写写错的变量也报：{unknown:?}"
    );
    let entry = get(&engine, "import.on_duplicate");
    if cfg!(windows) {
        assert_eq!(unknown.len(), 1, "{unknown:?}");
        assert_eq!(
            entry.value,
            json!("remind"),
            "Windows 上大小写混写的变量生效"
        );
        assert_eq!(entry.source, ConfigSource::Environment);
    } else {
        assert_eq!(unknown.len(), 2, "{unknown:?}");
        assert!(
            unknown
                .iter()
                .any(|message| message.contains("CLAIRMAP_Import_On_Duplicate"))
        );
        assert_eq!(
            entry.value,
            json!("append"),
            "其他平台上大小写不对的变量不生效"
        );
        assert_eq!(entry.source, ConfigSource::Default);
    }
}

#[test]
fn arc_013_project_config_set_overrides_the_global_file_for_that_project_only() {
    let env = Env::new();
    let engine = env.engine();
    set(&engine, "import.exclude", r#"["global-*"]"#);
    let other = ok::<ProjectDetail>(
        &engine,
        "project.create",
        json!({ "company_name": "另一家示例有限公司", "short_name": "另一家" }),
    );

    let result = project_set(&engine, "import.exclude", r#"["project-*"]"#);
    assert!(result.changed);
    assert_eq!(result.project_value, Some(json!(["project-*"])));
    assert_eq!(
        result.entry.as_ref().expect("生效值").value,
        json!(["project-*"]),
        "按键整体覆盖，不合并"
    );
    assert_eq!(
        result.entry.as_ref().expect("生效值").source,
        ConfigSource::Project
    );
    assert!(
        !project_set(&engine, "import.exclude", r#"["project-*"]"#).changed,
        "值没变"
    );
    project_set(&engine, "import.on_duplicate", "remind");

    // 导入读到的配置：当前项目有项目层，另一个项目没有。
    let runtime = engine.runtime().expect("状态");
    let current = project_detail(&engine, None);
    let import = super::ingest::import_config(&engine, &runtime, &current.id).expect("当前项目");
    assert_eq!(import.exclude, ["project-*"]);
    assert_eq!(
        import.on_duplicate,
        clairmap_contracts::ingest::DuplicatePolicy::Remind
    );
    let import = super::ingest::import_config(&engine, &runtime, &other.id).expect("另一个项目");
    assert_eq!(import.exclude, ["global-*"]);
    assert_eq!(
        import.on_duplicate,
        clairmap_contracts::ingest::DuplicatePolicy::Append
    );
    // 环境变量再盖过项目层。
    let with_env = env.engine_with_env(&[("CLAIRMAP_IMPORT_EXCLUDE", r#"["env-*"]"#)]);
    let import = super::ingest::import_config(&with_env, &runtime, &current.id).expect("环境变量");
    assert_eq!(import.exclude, ["env-*"]);

    // project show 列出设置过的键；config get 仍是本机层面的值。
    let detail = project_detail(&engine, None);
    let keys: Vec<&str> = detail.config.iter().map(|item| item.key.as_str()).collect();
    assert_eq!(keys, ["import.exclude", "import.on_duplicate"]);
    assert_eq!(detail.config[1].value, json!("remind"));
    assert!(project_detail(&engine, Some(&other.id)).config.is_empty());
    assert_eq!(get(&engine, "import.exclude").value, json!(["global-*"]));
    assert_eq!(get(&engine, "import.exclude").source, ConfigSource::Global);

    // 删除：墓碑；再设置时复活。删除一个没有设置过的键：没有变化。
    let removed: ProjectConfigChangeResult = ok(
        &engine,
        "project.config-unset",
        json!({ "key": "import.exclude" }),
    );
    assert!(removed.changed);
    assert!(removed.project_value.is_none());
    assert_eq!(
        removed.entry.as_ref().expect("生效值").value,
        json!(["global-*"])
    );
    assert_eq!(
        removed.entry.as_ref().expect("生效值").source,
        ConfigSource::Global
    );
    let idle: ProjectConfigChangeResult = ok(
        &engine,
        "project.config-unset",
        json!({ "key": "import.exclude" }),
    );
    assert!(!idle.changed);
    assert!(project_set(&engine, "import.exclude", r#"["again"]"#).changed);
    assert_eq!(
        project::config_values(&runtime.global, &current.id).expect("读"),
        [
            ("import.exclude".to_string(), r#"["again"]"#.to_string()),
            ("import.on_duplicate".to_string(), "remind".to_string()),
        ]
    );

    // --project 指定另一个项目。
    let targeted: ProjectConfigChangeResult = ok(
        &engine,
        "project.config-set",
        json!({ "key": "import.skip_hidden", "value": "true", "project": other.id }),
    );
    assert_eq!(targeted.project_id, other.id);
    assert_eq!(project_detail(&engine, Some(&other.id)).config.len(), 1);
}

#[test]
fn arc_013_keys_outside_the_project_scope_are_rejected_with_a_reason() {
    let env = Env::new();
    let engine = env.engine();
    engine.run_command("init", Value::Null).expect("初始化");
    let before = engine.runtime().expect("状态").audit_event_total();
    for key in [
        "sandbox.workers",
        "sandbox.min_level",
        "sandbox.memory_mb",
        "sandbox.timeout_secs",
        "sandbox.max_output_mb",
        "import.max_files",
        "import.io_threads",
        "log.level",
        "log.hash_file_names",
        "ocr.enabled",
        "data_dir",
        "key_dir",
    ] {
        let error = fail(
            &engine,
            "project.config-set",
            json!({ "key": key, "value": "1" }),
        );
        assert_eq!(error.code, ErrorCode::Usage, "{key}");
        assert!(
            error.message.contains(key) && error.message.contains("不能在项目层设置"),
            "{}",
            error.message
        );
        assert!(error.hint.is_some());
        assert_eq!(
            fail(&engine, "project.config-unset", json!({ "key": key })).code,
            ErrorCode::Usage
        );
    }
    // 未知键与不合规的值：与 config set 一样。
    assert_eq!(
        fail(
            &engine,
            "project.config-set",
            json!({ "key": "import.on_duplicat", "value": "remind" })
        )
        .code,
        ErrorCode::Usage
    );
    let bad = fail(
        &engine,
        "project.config-set",
        json!({ "key": "import.on_duplicate", "value": "skip" }),
    );
    assert_eq!(bad.code, ErrorCode::Usage);
    assert!(bad.message.contains("append、remind"), "{}", bad.message);
    assert_eq!(
        engine.runtime().expect("状态").audit_event_total(),
        before,
        "被拒绝的键与值不写库、不记事件"
    );
}

/// 项目层里读不回来的行（更新版本写入的不认识的键、以后移出白名单的键、不符合类型的值）会让该项目的导入与随手记以 USAGE 失败；
/// 错误提示给的补救办法 `project config-unset <键>` 必须真的走得通，而且几条坏行不会互相挡住。
#[test]
fn arc_013_unreadable_project_rows_can_be_removed_with_config_unset_and_imports_recover() {
    let env = Env::new();
    let engine = env.engine();
    engine.run_command("init", Value::Null).expect("初始化");
    let runtime = engine.runtime().expect("状态");
    let id = project_detail(&engine, None).id;
    for (key, value) in [
        ("sandbox.workers", "2"),
        ("foo.bar", "1"),
        ("import.on_duplicate", "skip"),
    ] {
        project::store_config_row_for_tests(&runtime.global, &id, key, value).expect("种坏行");
    }
    let source = env.root().join("source");
    fs::create_dir_all(&source).expect("源目录");
    fs::write(source.join("a.txt"), "资料").expect("写资料");
    let import = json!({ "paths": [source.display().to_string()] });

    // 卡住：导入、随手记、改别的键都以 USAGE 失败，提示用 config-unset 删除。
    let error = fail(&engine, "import", import.clone());
    assert_eq!(error.code, ErrorCode::Usage, "{}", error.message);
    assert!(
        error
            .hint
            .as_deref()
            .is_some_and(|hint| hint.contains("project config-unset")),
        "{error:?}"
    );
    assert_eq!(
        fail(&engine, "note.add", json!({ "text": "一条" })).code,
        ErrorCode::Usage
    );
    assert_eq!(
        fail(
            &engine,
            "project.config-set",
            json!({ "key": "import.skip_hidden", "value": "true" })
        )
        .code,
        ErrorCode::Usage,
        "设置别的键之前要先清掉坏行"
    );
    assert_eq!(
        project_detail(&engine, None).config.len(),
        3,
        "show 照常列出原文"
    );

    // 照提示逐个删除：不允许的键、不认识的键、不合规的值都删得掉，别的坏行不挡。
    let removed: ProjectConfigChangeResult = ok(
        &engine,
        "project.config-unset",
        json!({ "key": "sandbox.workers" }),
    );
    assert!(removed.changed);
    assert_eq!(removed.key, "sandbox.workers");
    assert!(removed.project_value.is_none());
    assert_eq!(
        removed.entry.as_ref().expect("认识的键有生效值").source,
        ConfigSource::Default
    );
    let notices = engine.take_notices();
    assert!(
        notices
            .iter()
            .any(|notice| notice.contains("foo.bar") && notice.contains("import.on_duplicate")),
        "提示还剩哪些读不回来的行：{notices:?}"
    );
    let unknown: ProjectConfigChangeResult =
        ok(&engine, "project.config-unset", json!({ "key": "foo.bar" }));
    assert!(unknown.changed);
    assert_eq!(unknown.key, "foo.bar");
    assert!(unknown.entry.is_none(), "不认识的键没有生效值");
    let bad_value: ProjectConfigChangeResult = ok(
        &engine,
        "project.config-unset",
        json!({ "key": "import.on_duplicate" }),
    );
    assert!(bad_value.changed);
    assert!(
        project::config_values(&runtime.global, &id)
            .expect("读")
            .is_empty()
    );

    // 导入与随手记恢复正常；删除都记了 config_change（target 是项目 ID，只记键名）。
    let _: Value = ok(&engine, "import", import);
    let _: Value = ok(&engine, "note.add", json!({ "text": "一条" }));
    let mut keys: Vec<String> = events(&engine, "config_change")
        .iter()
        .filter(|event| event.target.as_deref() == Some(id.as_str()))
        .filter_map(|event| event.detail.as_ref()?["key"].as_str().map(str::to_string))
        .filter(|key| key != "unrecognized")
        .collect();
    keys.sort();
    assert_eq!(keys, ["foo.bar", "import.on_duplicate", "sandbox.workers"]);

    // 库里没有这一行时，键不合规仍是 USAGE，什么也不写。
    let before = engine.runtime().expect("状态").audit_event_total();
    for key in ["foo.bar", "sandbox.workers"] {
        assert_eq!(
            fail(&engine, "project.config-unset", json!({ "key": key })).code,
            ErrorCode::Usage
        );
    }
    assert_eq!(engine.runtime().expect("状态").audit_event_total(), before);
}

/// 键合规（去掉首尾空白后是允许的键），而库里存的是带首尾空白的原文键（只可能由别的版本或直接改库写入；读取按原文比对，
/// 读不回来，会卡住导入）：用同样的原文 `config-unset` 删得掉它——库里没有规范键时回落到按原文删除，而不是删规范键、
/// 报“没有变化”后把坏行留在原处。规范键也在时先删规范键（合规的那一行），坏行留到下一次。
#[test]
fn arc_013_config_unset_removes_a_stored_row_whose_key_only_differs_by_surrounding_whitespace() {
    let env = Env::new();
    let engine = env.engine();
    engine.run_command("init", Value::Null).expect("初始化");
    let runtime = engine.runtime().expect("状态");
    let id = project_detail(&engine, None).id;
    let raw = " import.skip_hidden ";
    project::store_config_row_for_tests(&runtime.global, &id, raw, "true").expect("种坏行");
    let source = env.root().join("source");
    fs::create_dir_all(&source).expect("源目录");
    fs::write(source.join("a.txt"), "资料").expect("写资料");
    let import = json!({ "paths": [source.display().to_string()] });
    assert_eq!(
        fail(&engine, "import", import.clone()).code,
        ErrorCode::Usage,
        "坏行卡住导入"
    );

    let removed: ProjectConfigChangeResult =
        ok(&engine, "project.config-unset", json!({ "key": raw }));
    assert!(removed.changed, "按原文删掉了那一行");
    assert_eq!(removed.key, raw);
    assert!(removed.project_value.is_none());
    assert_eq!(
        removed.entry.as_ref().expect("规范键有生效值").source,
        ConfigSource::Default
    );
    assert!(
        project::config_values(&runtime.global, &id)
            .expect("读")
            .is_empty()
    );
    let _: Value = ok(&engine, "import", import);
    // 删除照常记 config_change（target 是项目 ID；原文不是合法的标识字符，键名记 unrecognized）。
    assert!(
        events(&engine, "config_change")
            .iter()
            .filter(|event| event.target.as_deref() == Some(id.as_str()))
            .any(|event| event
                .detail
                .as_ref()
                .is_some_and(|detail| detail["key"] == "unrecognized")),
    );

    // 规范键与原文键都在：先删规范键，再来一次删掉原文键。
    project::store_config_row_for_tests(&runtime.global, &id, "import.skip_hidden", "true")
        .expect("规范行");
    project::store_config_row_for_tests(&runtime.global, &id, raw, "true").expect("种坏行");
    let first: ProjectConfigChangeResult =
        ok(&engine, "project.config-unset", json!({ "key": raw }));
    assert!(first.changed);
    assert_eq!(first.key, "import.skip_hidden");
    let stored = project::config_values(&runtime.global, &id).expect("读");
    assert_eq!(
        stored
            .iter()
            .map(|(key, _)| key.as_str())
            .collect::<Vec<_>>(),
        [raw]
    );
    let second: ProjectConfigChangeResult =
        ok(&engine, "project.config-unset", json!({ "key": raw }));
    assert!(second.changed);
    assert_eq!(second.key, raw);
    assert!(
        project::config_values(&runtime.global, &id)
            .expect("读")
            .is_empty()
    );
    // 规范键的写法照常：库里什么都没有时是“没有变化”，不记事件。
    let before = engine.runtime().expect("状态").audit_event_total();
    let nothing: ProjectConfigChangeResult = ok(
        &engine,
        "project.config-unset",
        json!({ "key": "import.skip_hidden" }),
    );
    assert!(!nothing.changed);
    assert_eq!(engine.runtime().expect("状态").audit_event_total(), before);
}

/// 白名单与值的校验下沉到项目层唯一的写入口：绕过命令层直接调用 `set_config` 也写不进不允许的键、不认识的键与不合规的值；
/// 删除不校验（坏行只能靠删除清掉）。
#[test]
fn arc_013_the_project_config_write_entrance_validates_keys_and_values_itself() {
    let env = Env::new();
    let engine = env.engine();
    engine.run_command("init", Value::Null).expect("初始化");
    let runtime = engine.runtime().expect("状态");
    let id = project_detail(&engine, None).id;
    let lock = LifecycleLock::acquire(&env.data_dir(), Duration::from_secs(10)).expect("锁");
    let write = |key: &str, value: Option<&str>| {
        project::set_config(
            &runtime.project_env(),
            &lock,
            &id,
            key,
            value,
            clairmap_contracts::audit::AuditAction::ConfigChange,
            crate::infra::db::AuditDetail::new().label("key", "unrecognized"),
        )
    };
    let before = runtime.audit_event_total();
    for (key, value) in [
        ("sandbox.min_level", "L0"),
        ("sandbox.workers", "64"),
        ("data_dir", "/tmp"),
        ("foo.bar", "1"),
        ("import.on_duplicate", "skip"),
        (" import.on_duplicate", "remind"),
    ] {
        let error = write(key, Some(value)).expect_err(key);
        assert!(
            matches!(error, project::ProjectError::Config(_)),
            "{key}：{error:?}"
        );
        assert!(!error.to_string().contains(value), "不回显值：{error}");
    }
    assert!(
        project::config_values(&runtime.global, &id)
            .expect("读")
            .is_empty()
    );
    assert_eq!(runtime.audit_event_total(), before, "被拒绝的写入不记事件");

    assert!(write("import.on_duplicate", Some("remind")).expect("合规的写入"));
    project::store_config_row_for_tests(&runtime.global, &id, "sandbox.workers", "2")
        .expect("种坏行");
    assert!(write("sandbox.workers", None).expect("删除不校验"));
    assert_eq!(
        project::config_values(&runtime.global, &id).expect("读"),
        [("import.on_duplicate".to_string(), "remind".to_string())]
    );
}

#[test]
fn sec_012_the_project_layer_cannot_turn_off_a_mask_mode_enabled_on_this_machine() {
    let env = Env::new();
    let engine = env.engine();
    set(&engine, "display.mask_secrets", "true");

    // 项目层设为 false：等于没有设置，遮挡照旧开启，来源仍是全局文件；并提示这一点。
    let result = project_set(&engine, "display.mask_secrets", "false");
    assert!(result.changed);
    assert_eq!(result.project_value, Some(json!(false)));
    assert_eq!(
        result.entry.as_ref().expect("生效值").value,
        json!(true),
        "项目层关不掉本机已开启的遮挡"
    );
    assert_eq!(
        result.entry.as_ref().expect("生效值").source,
        ConfigSource::Global
    );
    assert!(
        engine
            .take_notices()
            .iter()
            .any(|notice| notice.contains("只能打开遮挡")),
        "提示项目层的 false 不生效"
    );
    // 环境变量开启时同样关不掉。
    config_unset(&engine, "display.mask_secrets");
    let with_env = env.engine_with_env(&[("CLAIRMAP_DISPLAY_MASK_SECRETS", "true")]);
    let runtime = with_env.runtime().expect("状态");
    let id = project_detail(&with_env, None).id;
    let stored = project::config_values(&runtime.global, &id).expect("读");
    let resolved = config::resolve(&env.data_dir(), with_env.env(), Some(&stored)).expect("合成");
    assert!(resolved.config.display.mask_secrets);
    assert_eq!(
        resolved.source(config::find_key("display.mask_secrets").expect("键")),
        ConfigSource::Environment
    );

    // 本机关闭时，项目层可以给这个项目打开（收紧）。
    let opened = project_set(&engine, "display.mask_secrets", "true");
    assert_eq!(opened.entry.as_ref().expect("生效值").value, json!(true));
    assert_eq!(
        opened.entry.as_ref().expect("生效值").source,
        ConfigSource::Project
    );
    assert_eq!(
        get(&engine, "display.mask_secrets").value,
        json!(false),
        "config get 显示本机层面的值"
    );

    // 审计：项目层的遮挡切换记 mask_mode_change，target 是项目 ID，enabled 是项目层的值。
    let switches = events(&engine, "mask_mode_change");
    let project_switches: Vec<&EventSummary> = switches
        .iter()
        .filter(|event| event.target.as_deref() == Some(id.as_str()))
        .collect();
    let states: Vec<bool> = project_switches
        .iter()
        .map(|event| event.detail.as_ref().expect("detail")["enabled"] == json!(true))
        .collect();
    assert_eq!(states, [false, true]);
    assert!(
        events(&engine, "config_change")
            .iter()
            .all(|event| event.target.is_none()),
        "遮挡模式不记 config_change"
    );
}

fn config_unset(engine: &Engine, key: &str) -> ConfigChangeResult {
    ok(engine, "config.unset", json!({ "key": key }))
}

#[test]
fn arc_013_project_config_changes_are_audited_on_the_global_chain_with_key_names_only() {
    let env = Env::new();
    let engine = env.engine();
    project_set(&engine, "import.exclude", r#"["D:/客户资料/secret-*"]"#);
    project_set(&engine, "import.max_file_size_mb", "512");
    project_set(&engine, "import.max_file_size_mb", "512"); // 值没变：不写、不记
    ok::<ProjectConfigChangeResult>(
        &engine,
        "project.config-unset",
        json!({ "key": "import.max_file_size_mb" }),
    );
    let id = project_detail(&engine, None).id;
    let changes = events(&engine, "config_change");
    assert_eq!(changes.len(), 3, "{changes:?}");
    for event in &changes {
        assert_eq!(event.target.as_deref(), Some(id.as_str()));
        assert_eq!(event.outcome, "success");
        let detail = event.detail.as_ref().expect("detail");
        assert_eq!(
            detail.as_object().map(serde_json::Map::len),
            Some(1),
            "只有键名"
        );
    }
    // 只看 detail：事件的标识、时间戳与链哈希是随机的数字串，碰巧含 "512" 不算泄露（曾因此偶发失败）。
    let dump: String = changes
        .iter()
        .map(|event| format!("{:?}", event.detail))
        .collect();
    for value in ["客户资料", "secret-", "512"] {
        assert!(!dump.contains(value), "审计事件不得含配置值：{value}");
    }
    let runtime = engine.runtime().expect("状态");
    assert!(matches!(
        verify_chain(&runtime.global).expect("校验"),
        ChainVerdict::Intact { .. }
    ));
}

#[test]
fn prj_006_archived_projects_refuse_project_config_changes_with_a_denied_event() {
    let env = Env::new();
    let engine = env.engine();
    let created = ok::<ProjectDetail>(
        &engine,
        "project.create",
        json!({ "company_name": "归档示例有限公司", "short_name": "归档示例" }),
    );
    ok::<Value>(&engine, "project.archive", json!({ "project": created.id }));
    let error = fail(
        &engine,
        "project.config-set",
        json!({ "key": "import.on_duplicate", "value": "remind", "project": created.id }),
    );
    assert_eq!(error.code, ErrorCode::Denied);
    let denied: Vec<EventSummary> = events(&engine, "config_change")
        .into_iter()
        .filter(|event| event.outcome == "denied")
        .collect();
    assert_eq!(denied.len(), 1);
    assert_eq!(denied[0].target.as_deref(), Some(created.id.as_str()));
    let runtime = engine.runtime().expect("状态");
    assert!(
        project::config_values(&runtime.global, &created.id)
            .expect("读")
            .is_empty()
    );
    // 归档项目可读：project show 照常。
    assert!(project_detail(&engine, Some(&created.id)).config.is_empty());
}

#[test]
fn arc_013_project_config_is_destroyed_with_the_project() {
    let env = Env::new();
    let engine = env.engine();
    let created = ok::<ProjectDetail>(
        &engine,
        "project.create",
        json!({ "company_name": "待删除示例有限公司", "short_name": "待删除" }),
    );
    ok::<ProjectConfigChangeResult>(
        &engine,
        "project.config-set",
        json!({ "key": "import.on_duplicate", "value": "remind", "project": created.id }),
    );
    ok::<ProjectConfigChangeResult>(
        &engine,
        "project.config-set",
        json!({ "key": "import.exclude", "value": "[]", "project": created.id }),
    );
    ok::<ProjectConfigChangeResult>(
        &engine,
        "project.config-unset",
        json!({ "key": "import.exclude", "project": created.id }),
    );
    ok::<Value>(
        &engine,
        "project.delete",
        json!({ "project": created.id, "yes": true }),
    );
    let runtime = engine.runtime().expect("状态");
    let left = project::config_rows_with_tombstones(&runtime.global, &created.id).expect("查表");
    assert_eq!(left, 0, "墓碑也一并物理删除");
}

// ---------------------------------------------------------------------------------------------
// 沙箱的配置键（SBX-004、SBX-005；sandbox.md 第 5.5、6.1 节）
// ---------------------------------------------------------------------------------------------

/// `sandbox.min_level` 的 `config_change` 记设置前后的值（枚举值，不敏感；没有设置时记 `unset`，command-api.md 第 11.5 节）。
#[test]
fn sbx_004_min_level_changes_are_audited_with_the_old_and_new_level() {
    let env = Env::new();
    let engine = env.engine();
    set(&engine, "sandbox.min_level", "L3");
    set(&engine, "sandbox.min_level", "L3"); // 没有变化：不记
    set(&engine, "sandbox.min_level", "L2");
    ok::<ConfigChangeResult>(
        &engine,
        "config.unset",
        json!({ "key": "sandbox.min_level" }),
    );
    let details: Vec<Value> = events(&engine, "config_change")
        .into_iter()
        .map(|event| {
            assert_eq!(event.outcome, "success");
            assert!(event.target.is_none());
            event.detail.expect("有 detail")
        })
        .collect();
    assert_eq!(
        details,
        [
            json!({ "key": "sandbox.min_level", "old": "unset", "new": "L3" }),
            json!({ "key": "sandbox.min_level", "old": "L3", "new": "L2" }),
            json!({ "key": "sandbox.min_level", "old": "L2", "new": "unset" }),
        ]
    );
}

/// 设为 L0 要人确认（sandbox.md 第 5.5 节）：标记在命令定义上，由引擎检查——没有人的确认时，CLI 与 GUI 入口以 `USAGE` 失败，
/// MCP 与本地 API 等一律 `DENIED`（经“人已确认”的入口也不行）；CLI 或 GUI 带着人的确认才生效。设为 L1–L3、`unset`、
/// 其他键都不需要确认。
#[test]
fn sbx_004_setting_l0_requires_a_human_confirmation_checked_by_the_engine() {
    use clairmap_contracts::audit::Via;

    let spec = find("config.set").expect("已登记");
    assert!(spec.human_confirm.is_some(), "标记在命令定义上");
    for name in ["config.get", "config.list"] {
        assert!(
            find(name).expect("已登记").human_confirm.is_none(),
            "{name}"
        );
    }

    let env = Env::new();
    let engine = env.engine();
    let l0 = json!({ "key": "sandbox.min_level", "value": "L0" });

    // 只有 L0 需要人确认；写法上的空白不改变结论，确认参数是规范化之后的。
    let confirmation = engine
        .human_confirmation(
            "config.set",
            &json!({ "key": " sandbox.min_level ", "value": " L0 " }),
        )
        .expect("判断")
        .expect("L0 要人确认");
    assert_eq!(confirmation.params, l0);
    assert_eq!(confirmation.text, super::config::MIN_LEVEL_L0_CONFIRM_TEXT);
    for text in ["L0", "读隔离", "转储", "网络隔离不受影响", "改回不需要确认"] {
        assert!(
            confirmation.text.contains(text),
            "说明将失去哪些保护：{text}"
        );
    }
    for params in [
        json!({ "key": "sandbox.min_level", "value": "L1" }),
        json!({ "key": "sandbox.min_level", "value": "L3" }),
        json!({ "key": "sandbox.min_level", "value": "l0" }),
        json!({ "key": "sandbox.workers", "value": "0" }),
        json!({ "key": "display.mask_secrets", "value": "true" }),
        json!({ "nonsense": true }),
    ] {
        assert!(
            engine
                .human_confirmation("config.set", &params)
                .expect("判断")
                .is_none(),
            "{params}"
        );
    }
    assert!(
        engine
            .human_confirmation("config.get", &l0)
            .expect("判断")
            .is_none()
    );

    // CLI 入口没有人的确认：USAGE，什么都没做。
    let error = fail(&engine, "config.set", l0.clone());
    assert_eq!(error.code, ErrorCode::Usage);
    assert!(
        error.message.contains("--yes 不能代答"),
        "{}",
        error.message
    );
    assert!(error.hint.is_some());
    assert!(!config_file(&env).exists(), "什么都没有写");

    // MCP、本地 API 与其他非交互入口：一律 DENIED，经“人已确认”的入口也不行。
    for via in [Via::Mcp, Via::Api, Via::Watch, Via::Plugin, Via::Sync] {
        let other = env.engine().with_via(via);
        for result in [
            other.run_command("config.set", l0.clone()),
            other.run_command_confirmed_by_human("config.set", l0.clone()),
        ] {
            let error = result.expect_err("不得执行");
            assert_eq!(error.code, ErrorCode::Denied, "{via:?}");
            assert!(
                error.message.contains("适配层不得代为确认"),
                "{}",
                error.message
            );
        }
        // 不需要人确认的设置照常执行。
        ok::<ConfigChangeResult>(
            &other,
            "config.set",
            json!({ "key": "sandbox.min_level", "value": "L2" }),
        );
        ok::<ConfigChangeResult>(
            &other,
            "config.unset",
            json!({ "key": "sandbox.min_level" }),
        );
    }
    assert_eq!(get(&engine, "sandbox.min_level").value, json!("L1"));
    let to_l0 = events(&engine, "config_change")
        .iter()
        .filter(|event| {
            event
                .detail
                .as_ref()
                .is_some_and(|detail| detail["new"] == "L0")
        })
        .count();
    assert_eq!(to_l0, 0, "被拒绝的 L0 没有生效，也没有成功事件");

    // CLI 与 GUI 带着人的确认：生效，审计记旧值与新值。
    for via in [Via::Cli, Via::Gui] {
        let human = env.engine().with_via(via);
        let reply = human
            .run_command_confirmed_by_human("config.set", confirmation.params.clone())
            .expect("人确认后生效");
        let result: ConfigChangeResult = serde_json::from_value(reply.data).expect("契约");
        assert_eq!(result.entry.value, json!("L0"));
        let last = events(&human, "config_change").pop().expect("事件");
        assert_eq!(last.detail.expect("detail")["new"], "L0");
        assert_eq!(last.via, format!("{via:?}").to_lowercase());
        // 从 L0 改回更高等级不需要确认。
        assert!(set(&human, "sandbox.min_level", "L1").changed);
    }
    // 经“人已确认”的入口执行不需要确认的命令，与普通入口没有区别。
    assert!(
        engine
            .run_command_confirmed_by_human("config.get", json!({ "key": "sandbox.min_level" }))
            .is_ok()
    );
}

/// 命令定义的一致性检查：只读命令不得带“适配层不得代为确认”的标记。
#[test]
fn arc_007_read_only_commands_cannot_be_marked_as_needing_a_human_confirmation() {
    let mut spec = CommandSpec::engine(
        "config.get",
        "查看",
        |_engine: &Engine, _params: clairmap_contracts::config_cmd::ConfigGetParams| {
            Ok(Reply::ok(json!({})))
        },
    );
    spec.examples = &[Example {
        note: "查看",
        command: "clairmap config get x",
    }];
    spec.human_confirm = Some(|_, _| Ok(None));
    let text = validate(&[spec], &[]).join("\n");
    assert!(text.contains("不应标为“适配层不得代为确认”"), "{text}");
}

/// 命令行层：没有任何命令有设置最低等级的参数（sandbox.md 第 5.5 节：没有命令参数）。
#[test]
fn sbx_004_no_command_takes_a_minimum_level_argument() {
    for spec in registry() {
        for arg in spec.args {
            assert!(
                !arg.name.contains("level"),
                "{} 的参数 {}",
                spec.name,
                arg.name
            );
        }
    }
    for arg in GLOBAL_OPTIONS {
        assert!(!arg.name.contains("level"), "{}", arg.name);
    }
}

/// 环境变量 `CLAIRMAP_SANDBOX_MIN_LEVEL`：不生效、不报错，涉及这个键的命令与 `config list` 给一条专门的提醒（不含变量的值）；
/// 不涉及这个键的命令不提醒。
#[test]
fn sbx_004_the_min_level_environment_variable_is_ignored_and_the_config_commands_remind() {
    let env = Env::new();
    set(&env.engine(), "sandbox.min_level", "L2");
    let engine = env.engine_with_env(&[("CLAIRMAP_SANDBOX_MIN_LEVEL", "zzleak-L0")]);

    let reminders = |engine: &Engine| -> Vec<String> {
        engine
            .take_notices()
            .into_iter()
            .filter(|notice| notice.contains("CLAIRMAP_SANDBOX_MIN_LEVEL"))
            .collect()
    };

    let level = get(&engine, "sandbox.min_level");
    assert_eq!(
        (level.value, level.source),
        (json!("L2"), ConfigSource::Global),
        "按全局文件执行"
    );
    let found = reminders(&engine);
    assert_eq!(found.len(), 1, "{found:?}");
    let notice = &found[0];
    assert!(notice.contains("不生效"), "{notice}");
    assert!(
        notice.contains("最低沙箱等级只能在全局配置文件里设置"),
        "{notice}"
    );
    assert!(notice.contains("L2（来自全局配置文件）"), "{notice}");
    assert!(!notice.contains("zzleak"), "不含变量的值：{notice}");

    ok::<ConfigList>(&engine, "config.list", json!({}));
    assert_eq!(reminders(&engine).len(), 1, "config list 提醒一次");
    set(&engine, "sandbox.min_level", "L3");
    assert_eq!(reminders(&engine).len(), 1, "config set 这个键时提醒一次");
    get(&engine, "import.on_duplicate");
    set(&engine, "import.on_duplicate", "remind");
    assert!(reminders(&engine).is_empty(), "不涉及这个键的命令不提醒");
}

/// 四个数值键（sandbox.md 第 6.1 节）经命令：`config get` 的缺省值与类型，`config set` 的范围边界（最小、最大、越界、非整数）
/// 与报错文字，`config list` 里的来源层（缺省、全局文件、环境变量）。
#[test]
fn sbx_005_sandbox_numeric_keys_through_the_config_commands() {
    use clairmap_contracts::config::IntRange;

    let keys: [(&str, IntRange, &str); 4] = [
        (
            "sandbox.workers",
            SandboxConfig::WORKERS,
            "CLAIRMAP_SANDBOX_WORKERS",
        ),
        (
            "sandbox.memory_mb",
            SandboxConfig::MEMORY_MB,
            "CLAIRMAP_SANDBOX_MEMORY_MB",
        ),
        (
            "sandbox.timeout_secs",
            SandboxConfig::TIMEOUT_SECS,
            "CLAIRMAP_SANDBOX_TIMEOUT_SECS",
        ),
        (
            "sandbox.max_output_mb",
            SandboxConfig::MAX_OUTPUT_MB,
            "CLAIRMAP_SANDBOX_MAX_OUTPUT_MB",
        ),
    ];
    let env = Env::new();
    let engine = env.engine();
    for (key, range, var) in keys {
        let entry = get(&engine, key);
        assert_eq!(entry.value, json!(range.default), "{key} 的缺省值");
        assert_eq!(entry.source, ConfigSource::Default);
        assert_eq!(entry.value_type, ConfigValueType::Integer);
        assert_eq!(entry.env_var.as_deref(), Some(var));
        assert!(!entry.description.is_empty(), "{key} 有说明");

        for inside in [range.min, range.max] {
            let changed = set(&engine, key, &inside.to_string());
            assert_eq!(changed.entry.value, json!(inside), "{key}");
            assert_eq!(changed.entry.source, ConfigSource::Global);
        }
        let range_text = if range.min == 0 {
            format!("不能超过 {}", range.max)
        } else {
            format!("应在 {} 到 {} 之间", range.min, range.max)
        };
        let mut outside = vec![u64::from(range.max) + 1];
        if range.min > 0 {
            outside.push(u64::from(range.min) - 1);
        }
        for value in outside {
            let error = fail(
                &engine,
                "config.set",
                json!({ "key": key, "value": value.to_string() }),
            );
            assert_eq!(error.code, ErrorCode::Usage, "{key} {value}");
            assert!(error.message.contains(key), "{}", error.message);
            assert!(error.message.contains(&range_text), "{}", error.message);
        }
        for junk in ["-1", "1.5", "abc", ""] {
            let error = fail(&engine, "config.set", json!({ "key": key, "value": junk }));
            assert_eq!(error.code, ErrorCode::Usage, "{key} {junk:?}");
            assert!(error.message.contains("应为非负整数"), "{}", error.message);
        }
        assert_eq!(
            get(&engine, key).value,
            json!(range.max),
            "越界的设置没有生效"
        );
        ok::<ConfigChangeResult>(&engine, "config.unset", json!({ "key": key }));
        assert_eq!(get(&engine, key).source, ConfigSource::Default);
    }

    // 来源层：全局文件与环境变量。
    set(&engine, "sandbox.memory_mb", "4096");
    set(&engine, "sandbox.timeout_secs", "600");
    let layered = env.engine_with_env(&[("CLAIRMAP_SANDBOX_MEMORY_MB", "1024")]);
    let list: ConfigList = ok(&layered, "config.list", json!({}));
    let source_of = |key: &str| {
        let entry = list
            .entries
            .iter()
            .find(|entry| entry.key == key)
            .expect("列出");
        (entry.value.clone(), entry.source, entry.is_set)
    };
    assert_eq!(
        source_of("sandbox.memory_mb"),
        (json!(1024), ConfigSource::Environment, true)
    );
    assert_eq!(
        source_of("sandbox.timeout_secs"),
        (json!(600), ConfigSource::Global, true)
    );
    assert_eq!(
        source_of("sandbox.max_output_mb"),
        (json!(256), ConfigSource::Default, false)
    );
    assert_eq!(
        source_of("sandbox.workers"),
        (json!(0), ConfigSource::Default, false)
    );
}

/// 打开不用人确认，确认那一关拦不住：别的入口照样不许改，两个名字、没设和开着时都一样。
#[test]
fn sec_007_only_the_command_line_and_the_window_may_turn_memory_protection_on() {
    let env = Env::new();
    let (key, old_key) = (
        config::DATABASE_MEMORY_PROTECTION_KEY,
        config::HIGH_THROUGHPUT_KEY,
    );
    let engine = env.engine();
    for on in [false, true] {
        if on {
            assert!(set(&engine, key, "true").changed);
        }
        for via in [Via::Api, Via::Mcp, Via::Watch, Via::Plugin, Via::Sync] {
            let other = env.engine().with_via(via);
            for (name, value) in [(key, "true"), (old_key, "false")] {
                let params = json!({ "key": name, "value": value });
                let error = fail(&other, "config.set", params);
                assert_eq!(error.code, ErrorCode::Denied, "{via:?} {name}");
                assert!(error.message.contains("只能在本机"), "{}", error.message);
            }
        }
        assert_eq!(get(&engine, key).value, on);
    }
}

#[test]
fn sec_007_memory_protection_is_local_audited_and_requires_human_confirmation() {
    let env = Env::new();
    let old_key = config::HIGH_THROUGHPUT_KEY;
    let key = config::DATABASE_MEMORY_PROTECTION_KEY;
    let off = json!({"key": old_key, "value": "true"});
    let engine = env.engine().with_env(config::EnvSource::fixed([(
        config::HIGH_THROUGHPUT_ENV,
        "false",
    )]));
    assert_eq!(get(&engine, old_key).value, true);
    assert_eq!(get(&engine, key).env_var, None);
    assert!(
        engine
            .doctor()
            .unwrap()
            .findings
            .iter()
            .any(|finding| finding.code == "HIGH_THROUGHPUT_ENV")
    );

    assert!(set(&engine, old_key, "false").changed);
    assert_eq!(get(&engine, key).value, true);
    let unset = json!({"key": key});
    assert_eq!(
        fail(&engine, "config.set", off.clone()).code,
        ErrorCode::Usage
    );
    for via in [Via::Api, Via::Mcp, Via::Watch, Via::Plugin, Via::Sync] {
        let other = env.engine().with_via(via);
        assert_eq!(
            fail(&other, "config.set", off.clone()).code,
            ErrorCode::Denied
        );
        assert_eq!(
            fail(&other, "config.unset", unset.clone()).code,
            ErrorCode::Denied
        );
    }
    for name in [key, old_key] {
        assert_eq!(
            fail(
                &engine,
                "project.config-set",
                json!({"key":name,"value":"true"})
            )
            .code,
            ErrorCode::Usage
        );
    }
    let prompt = engine
        .human_confirmation("config.set", &off)
        .unwrap()
        .unwrap();
    assert!(prompt.text.contains("恢复出密钥"));
    engine
        .run_command_confirmed_by_human("config.set", prompt.params)
        .unwrap();
    assert!(
        engine
            .human_confirmation("config.set", &off)
            .unwrap()
            .is_none(),
        "已关时没有降低保护"
    );
    ok::<ConfigChangeResult>(&engine, "config.unset", unset);
    let details: Vec<_> = events(&engine, "config_change")
        .into_iter()
        .filter_map(|event| event.detail)
        .collect();
    assert_eq!(
        details,
        [
            json!({"key": key,"old":"unset","new":true}),
            json!({"key": key,"old":true,"new":false}),
            json!({"key": key,"old":false,"new":"unset"}),
        ]
    );
}

#[test]
fn sec_007_memory_protection_names_states_and_audit() {
    let env = Env::new();
    let engine = env.engine();
    let key = "performance.database_memory_protection";
    let old_key = "performance.high_throughput";
    // 两个名字方向相反，来源与“有没有设置”相同。
    let shown = |protection: bool, is_set: bool| {
        let source = if is_set {
            ConfigSource::Global
        } else {
            ConfigSource::Default
        };
        for (name, value) in [(key, protection), (old_key, !protection)] {
            let entry = get(&engine, name);
            assert_eq!(entry.key, name);
            assert_eq!(entry.value, json!(value), "{name}");
            assert_eq!((entry.source, entry.is_set), (source, is_set), "{name}");
        }
    };
    let file = || fs::read_to_string(config_file(&env)).unwrap_or_default();
    let count = || events(&engine, "config_change").len();
    let human = |command: &str, params: Value| {
        let answer = engine
            .human_confirmation(command, &params)
            .unwrap()
            .expect("开着的关回去要人确认");
        let reply = engine
            .run_command_confirmed_by_human(command, answer.params)
            .unwrap();
        serde_json::from_value::<ConfigChangeResult>(reply.data).unwrap()
    };

    // 没设过。删掉一个没设过的，不写不记。
    shown(false, false);
    let result: ConfigChangeResult = ok(&engine, "config.unset", json!({ "key": old_key }));
    assert!(!result.changed);
    assert_eq!((result.entry.value, count()), (json!(true), 0));

    // 没设 → 明写关：有效值没变也要写、要记；再设一次同样的不写不记。
    assert!(set(&engine, key, "false").changed);
    assert!(file().contains("high_throughput = true"));
    assert!(
        !file().contains("database_memory_protection"),
        "文件里只写老键"
    );
    shown(false, true);
    let saved = file();
    assert!(!set(&engine, key, "false").changed);
    assert!(!set(&engine, old_key, "true").changed);
    assert_eq!((file(), count()), (saved, 1));

    // 明写关 → 没设：也要写、要记，不用确认。
    let result: ConfigChangeResult = ok(&engine, "config.unset", json!({ "key": key }));
    assert!(result.changed && !result.entry.is_set);
    assert_eq!(result.entry.value, json!(false));
    assert!(!file().contains("high_throughput"));
    shown(false, false);

    // 打开不用确认。这时还没重启、眼下其实还关着，再关回去照样要确认：按文件里的设置判断。
    // 两个名字、改值与删除，四种写法都拦；没有确认时文件和审计都不动。
    let ways = [
        ("config.set", json!({ "key": key, "value": "false" })),
        ("config.set", json!({ "key": old_key, "value": "true" })),
        ("config.unset", json!({ "key": key })),
        ("config.unset", json!({ "key": old_key })),
    ];
    for (command, params) in ways {
        assert!(set(&engine, key, "true").changed);
        assert!(file().contains("high_throughput = false"));
        shown(true, true);
        let (before, events) = (file(), count());
        assert_eq!(
            fail(&engine, command, params.clone()).code,
            ErrorCode::Usage
        );
        for via in [Via::Api, Via::Mcp, Via::Watch, Via::Plugin, Via::Sync] {
            let other = env.engine().with_via(via);
            assert_eq!(
                fail(&other, command, params.clone()).code,
                ErrorCode::Denied
            );
        }
        assert_eq!((file(), count()), (before, events), "{command} {params}");

        assert!(human(command, params.clone()).changed);
        shown(false, command == "config.set");
        ok::<ConfigChangeResult>(&engine, "config.unset", json!({ "key": key }));
    }

    // 审计一律记新名字和正向的值，不管用哪个名字改。
    let details: Vec<Value> = outcomes(&engine, "config_change")
        .into_iter()
        .map(|(_, detail)| detail)
        .collect();
    let event = |old: Value, new: Value| json!({ "key": key, "old": old, "new": new });
    let mut expected = vec![
        event(json!("unset"), json!(false)),
        event(json!(false), json!("unset")),
    ];
    for _ in 0..2 {
        expected.extend([
            event(json!("unset"), json!(true)),
            event(json!(true), json!(false)),
            event(json!(false), json!("unset")),
        ]);
    }
    for _ in 0..2 {
        expected.extend([
            event(json!("unset"), json!(true)),
            event(json!(true), json!("unset")),
        ]);
    }
    assert_eq!(details, expected);
}

#[test]
fn sec_007_a_paused_write_cannot_overwrite_protection_another_process_just_turned_on() {
    // 甲改别的设置，停在审计提交和改名之间；乙这时去打开保护。锁提前放开的话，甲手里的旧内容会盖掉乙刚写的。
    let env = Env::new();
    let first = env.engine();
    first.runtime().unwrap();
    let second = env.engine();
    second.runtime().unwrap();
    let (done, finished) = std::sync::mpsc::channel();
    let writer: Rc<RefCell<Option<std::thread::JoinHandle<()>>>> = Rc::default();
    let slot = Rc::clone(&writer);
    config::test_hooks::on_next_commit(move || {
        *slot.borrow_mut() = Some(std::thread::spawn(move || {
            set(&second, config::DATABASE_MEMORY_PROTECTION_KEY, "true");
            let _ = done.send(());
        }));
        let early = finished.recv_timeout(Duration::from_secs(2)).is_ok();
        assert!(!early, "甲还没换完文件，乙不该写得进去");
        Ok(())
    });
    assert!(set(&first, "log.level", "debug").changed);
    writer
        .borrow_mut()
        .take()
        .expect("乙已经起了")
        .join()
        .unwrap();

    let file = config::load(&env.data_dir()).unwrap();
    assert_eq!(
        file.config.performance.database_memory_protection(),
        Some(true),
        "乙打开的保护还在"
    );
    assert_eq!(get(&first, "log.level").value, json!("debug"));
}

#[test]
fn sec_007_oversized_rewrite_does_not_change_the_file_or_audit() {
    let env = Env::new();
    let engine = env.engine();
    let prefix = "[import]\nexclude = [\"";
    let suffix = "\"]\n";
    let text = format!(
        "{prefix}{}{suffix}",
        "a".repeat((1 << 20) - prefix.len() - suffix.len())
    );
    fs::create_dir_all(env.data_dir()).unwrap();
    fs::write(config_file(&env), &text).unwrap();
    assert!(config::load(&env.data_dir()).is_ok());
    let error = fail(
        &engine,
        "config.set",
        json!({"key":"log.level", "value":"debug"}),
    );
    assert_eq!(error.code, ErrorCode::Usage);
    assert!(
        fs::read_to_string(config_file(&env)).unwrap() == text,
        "超限写入不得替换配置文件"
    );
    assert!(
        events(&engine, "config_change").is_empty(),
        "超限写入不得记配置变更"
    );
    assert!(leftovers(&env).is_empty());
    // 现有的文件是好的，不能叫人移走它。
    assert!(!error.hint.unwrap_or_default().contains("移走"));
}

/// 走真的修改入口：要写的内容和应有的保护设置对不上时，文件一个字节不变，审计也不多一条。
#[test]
fn sec_007_a_mismatched_rewrite_stops_before_the_audit_and_the_file() {
    let env = Env::new();
    let engine = env.engine();
    assert!(set(&engine, config::DATABASE_MEMORY_PROTECTION_KEY, "true").changed);
    let before = fs::read(config_file(&env)).unwrap();
    super::config::DROP_PROTECTION_BEFORE_WRITE.set(true);
    let error = fail(
        &engine,
        "config.set",
        json!({ "key": "log.level", "value": "debug" }),
    );
    super::config::DROP_PROTECTION_BEFORE_WRITE.set(false);
    assert_eq!(error.code, ErrorCode::Internal);
    assert_eq!(fs::read(config_file(&env)).unwrap(), before);
    assert_eq!(events(&engine, "config_change").len(), 1);
    assert!(leftovers(&env).is_empty());
}

/// 读不出来的配置：每种都不能当成“没设过”。
const BAD_FILES: &[(&str, &str)] = &[
    ("syntax", "[performance\n"),
    ("type", "[performance]\nhigh_throughput = []\n"),
    ("section", "performance = []\n"),
    // 转 JSON 会变成 null，不拦就成了“没设过”。
    ("nan", "[performance]\nhigh_throughput = nan\n"),
    ("inf", "[performance]\nhigh_throughput = inf\n"),
    ("minus-inf", "[performance]\nhigh_throughput = -inf\n"),
    (
        "nan-in-another-key",
        "[performance]\nhigh_throughput = true\n[import]\nio_threads = nan\n",
    ),
    (
        "command-name",
        "[performance]\ndatabase_memory_protection = true\n",
    ),
    (
        "valid-off-with-another-error",
        "[performance]\nhigh_throughput = true\n[log]\nlevel = 3\n",
    ),
];

#[test]
fn sec_007_a_bad_file_is_never_rewritten_or_taken_as_unset() {
    let env = Env::new();
    let engine = env.engine();
    engine.runtime().unwrap();
    let oversized = format!("# {}\n", "a".repeat(1 << 20));
    let files = BAD_FILES
        .iter()
        .copied()
        .chain([("oversized", &*oversized)]);
    for (name, text) in files {
        fs::write(config_file(&env), text).unwrap();
        for (command, params) in [
            ("config.list", json!({})),
            (
                "config.get",
                json!({ "key": config::DATABASE_MEMORY_PROTECTION_KEY }),
            ),
            (
                "config.set",
                json!({ "key": config::DATABASE_MEMORY_PROTECTION_KEY, "value": "true" }),
            ),
            (
                "config.set",
                json!({ "key": "log.level", "value": "debug" }),
            ),
            (
                "config.unset",
                json!({ "key": config::HIGH_THROUGHPUT_KEY }),
            ),
        ] {
            let error = fail(&engine, command, params);
            assert_eq!(error.code, ErrorCode::Usage, "{name} {command}");
            assert_eq!(
                error
                    .message
                    .contains("写作 performance.high_throughput，true 是关、false 是开"),
                name == "command-name",
                "把命令里的名字写进了文件，要说清文件里怎么写：{}",
                error.message
            );
            assert!(
                error
                    .hint
                    .unwrap_or_default()
                    .contains("数据库内存保护也会回到默认的关"),
                "{name} {command}：要说明移走文件的后果"
            );
        }
        assert!(
            fs::read_to_string(config_file(&env)).unwrap() == text,
            "{name} 原样留着"
        );
    }
    assert!(events(&engine, "config_change").is_empty());
}

#[test]
fn sec_007_every_table_section_rejects_an_array() {
    // serde 会把数组当成按顺序给字段的结构体：`performance = []` 不拦就成了“没设过”。
    let dir = tempfile::tempdir().unwrap();
    let schema = clairmap_contracts::find_contract("config")
        .unwrap()
        .schema();
    let mut sections = 0;
    for (name, field) in schema["properties"].as_object().unwrap() {
        let table = field.get("$ref").is_some()
            || field["type"] == "object"
            || field.get("allOf").is_some();
        if !table {
            continue;
        }
        sections += 1;
        fs::write(dir.path().join("config.toml"), format!("{name} = []\n")).unwrap();
        assert!(config::load(dir.path()).is_err(), "{name} 写成数组");
        fs::write(dir.path().join("config.toml"), format!("[{name}]\n")).unwrap();
        assert!(config::load(dir.path()).is_ok(), "{name} 是空表");
    }
    assert!(sections >= 8, "只查到 {sections} 个段");
    fs::write(
        dir.path().join("config.toml"),
        "[mcp.clients]\nfixture = []\n",
    )
    .unwrap();
    assert!(config::load(dir.path()).is_err(), "按名字组织的表也要查");
}

/// 每种情形另起一个进程：保护在一个进程里只定一次。父测试核对子进程真的跑到了最后。
fn run_child(test: &str, vars: &[(&str, &std::ffi::OsStr)]) {
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture"])
        .envs(vars.iter().copied())
        .env(crate::infra::db::REAL_CHOICE_VAR, "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains(CHILD_DONE),
        "{vars:?}\n{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// 同一个进程里的用例互不影响：哪条先用坏配置开了库，后面的命令也不带提示，保护照默认关着。
#[test]
fn sec_007_a_bad_config_in_one_test_does_not_leak_into_the_others() {
    let bad = Env::new();
    fs::create_dir_all(bad.data_dir()).unwrap();
    fs::write(config_file(&bad), "[performance").unwrap();
    let engine = bad.engine();
    engine.run_command("project.list", json!({})).unwrap();
    assert!(engine.take_advice().is_empty());
    assert!(!crate::infra::db::memory_protection_fell_back());
    assert_eq!(crate::infra::db::memory_protection_requested(), Some(false));
}

const CHILD_DONE: &str = "独立进程的用例跑完了";
const CASE_VAR: &str = "CLAIRMAP_TEST_MEMORY_PROTECTION_CASE";

#[test]
fn sec_007_process_configuration() {
    let mut cases = vec!["default", "empty", "other-keys", "legacy-on", "legacy-off"];
    cases.extend(BAD_FILES.iter().map(|(name, _)| *name));
    #[cfg(unix)]
    cases.push("dangling");
    #[cfg(windows)]
    cases.push("occupied");
    // 一个一个跑：开着保护的几个进程一起跑会互相拖慢。
    for case in cases {
        run_child(
            "commands::config_tests::sec_007_process_configuration_child",
            &[(CASE_VAR, case.as_ref())],
        );
    }
}

#[test]
fn sec_007_process_configuration_child() {
    let Ok(case) = std::env::var(CASE_VAR) else {
        return;
    };
    const UNREADABLE: &str = "DATABASE_MEMORY_PROTECTION_CONFIG_UNREADABLE";
    let env = Env::new();
    fs::create_dir_all(env.data_dir()).unwrap();
    let bad = BAD_FILES.iter().find(|(name, _)| *name == case);
    let text = match case.as_str() {
        "empty" => Some(""),
        "other-keys" => Some("[log]\nlevel = \"info\"\n"),
        "legacy-on" | "occupied" => Some("[performance]\nhigh_throughput = false\n"),
        "legacy-off" => Some("[performance]\nhigh_throughput = true\n"),
        _ => bad.map(|(_, text)| *text),
    };
    if let Some(text) = text {
        fs::write(config_file(&env), text).unwrap();
    }
    #[cfg(unix)]
    if case == "dangling" {
        std::os::unix::fs::symlink(env.data_dir().join("missing"), config_file(&env)).unwrap();
    }
    #[cfg(windows)]
    let occupied = (case == "occupied").then(|| {
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(config_file(&env))
            .unwrap()
    });
    let unreadable = bad.is_some() || matches!(case.as_str(), "dangling" | "occupied");
    let on = unreadable || case == "legacy-on";

    let engine = env.engine();
    engine.run_command("project.list", json!({})).unwrap();
    let runtime = engine.runtime().unwrap();
    assert_eq!(
        runtime
            .global
            .reader_pragma_for_tests("cipher_memory_security"),
        if on { "1" } else { "0" },
        "{case} 实际读回"
    );
    assert_eq!(
        config::load(&env.data_dir()).is_err(),
        unreadable,
        "{case} 的文件校验"
    );
    let expected = if on { "1" } else { "0" };
    // 整组测试平时按缺省（关）跑。建项目（建库、迁移）、写入、另开会话读回，在这里开着、关着各走一遍。
    if matches!(case.as_str(), "legacy-on" | "legacy-off") {
        let created: ProjectDetail = ok(
            &engine,
            "project.create",
            json!({ "company_name": "临澜示例科技有限公司", "short_name": "临澜科技" }),
        );
        let db = project::open_project_db(&runtime.project_env(), &created.id).unwrap();
        assert_eq!(
            db.writer_pragma_for_tests("cipher_memory_security"),
            expected
        );
        assert_eq!(
            db.reader_pragma_for_tests("cipher_memory_security"),
            expected
        );
        drop(db);
        ok::<Value>(
            &engine,
            "note.add",
            json!({ "text": "虚构资料", "no_parse": true }),
        );
        let listed: Value = ok(&env.engine(), "doc.list", json!({}));
        assert_eq!(listed["documents"].as_array().map(Vec::len), Some(1));
        let runtime = engine.runtime().unwrap();
        assert!(matches!(
            verify_chain(&runtime.global).unwrap(),
            ChainVerdict::Intact { .. }
        ));
    }
    let advice = |engine: &Engine| {
        engine
            .take_advice()
            .into_iter()
            .filter(|item| item.code == UNREADABLE)
            .collect::<Vec<_>>()
    };
    let told = advice(&engine);
    assert_eq!(told.len(), usize::from(unreadable), "{case} 提醒几次");
    // 直接查自检里的这一段。整个自检在调试版里一次要十几秒，由首开入口与命令行的测试各走几次。
    let state = || {
        let (state, warning) = crate::doctor::memory_protection_status(&env.data_dir());
        (
            (
                state.configured,
                state.source.map(|source| json!(source)),
                state.active,
                state.restart_required,
            ),
            warning,
        )
    };

    if unreadable {
        assert!(told[0].message.contains("这次先按打开运行"));
        // 没用到库的命令不带这句。MCP 一律不带（工具调用见 mcp.rs，这里直接查发提醒的那一处）。
        engine.run_command("version", json!({})).unwrap();
        assert!(advice(&engine).is_empty());
        let mcp = env.engine().with_via(Via::Mcp);
        mcp.remind_memory_protection_fallback();
        assert!(advice(&mcp).is_empty());

        let (now, warning) = state();
        assert_eq!(now, (None, None, Some(true), None));
        assert!(warning.unwrap().contains("这次先按打开运行"));

        // 文件改好了：这个进程不变，说明重启后按设置来。
        #[cfg(windows)]
        drop(occupied);
        let _ = fs::remove_file(config_file(&env));
        fs::write(config_file(&env), "").unwrap();
        let (now, warning) = state();
        assert_eq!(
            now,
            (Some(false), Some(json!("default")), Some(true), Some(true))
        );
        assert!(warning.unwrap().contains("现在读得出了"));
        engine.run_command("project.list", json!({})).unwrap();
        assert!(advice(&engine)[0].message.contains("现在读得出了"));
    } else {
        let explicit = case.starts_with("legacy");
        let source = json!(if explicit { "global" } else { "default" });
        let (now, warning) = state();
        assert_eq!(now, (Some(on), Some(source), Some(on), Some(false)));
        assert_eq!(warning, None, "平常状态没有警告");

        // 正常启动以后文件才坏：命令不提醒，只由自检报。
        fs::write(config_file(&env), "[performance").unwrap();
        engine.run_command("project.list", json!({})).unwrap();
        assert!(advice(&engine).is_empty());
        let (now, warning) = state();
        assert_eq!(now, (None, None, Some(on), None));
        assert!(warning.unwrap().starts_with("现在的配置文件读不出来"));

        // 用命令改了设置还没重启：文件变了，本进程不变，新开的连接也不变，写的是真的状态。
        fs::write(
            config_file(&env),
            format!("[performance]\nhigh_throughput = {}\n", !on),
        )
        .unwrap();
        let key = config::DATABASE_MEMORY_PROTECTION_KEY;
        let change = json!({ "key": key, "value": (!on).to_string() });
        engine
            .run_command_confirmed_by_human("config.set", change)
            .unwrap();
        assert!(
            fs::read_to_string(config_file(&env))
                .unwrap()
                .contains(&format!("high_throughput = {on}"))
        );
        let again = env.engine();
        assert_eq!(
            again
                .runtime()
                .unwrap()
                .global
                .reader_pragma_for_tests("cipher_memory_security"),
            expected,
            "{case} 改设置以后新开的连接"
        );
        let (now, _) = state();
        assert_eq!(
            now,
            (Some(!on), Some(json!("global")), Some(on), Some(true))
        );
    }
    println!("{CHILD_DONE}");
}

/// 每个入口都可能是进程里第一个开库的。`expected` 是用默认配置时读回的值。
const FIRST_OPEN_ROUTES: &[&str] = &[
    "registry",
    "mask",
    "doctor",
    "doctor-without-any-database",
    "doctor-backup",
    "init",
    "desktop",
    "pipeline",
    "mcp",
    "verify-key",
    "usable-global",
    "recorded-import",
];

#[test]
fn sec_007_first_open_routes_use_the_process_configuration() {
    for route in FIRST_OPEN_ROUTES {
        // 关和坏配置各走一遍：只测默认的话，一个写死成关的入口也能过。
        for config in ["", "[performance"] {
            let env = Env::new();
            match *route {
                "doctor-without-any-database" | "init" | "desktop" => {}
                _ => drop(env.init()),
            }
            fs::create_dir_all(env.data_dir()).unwrap();
            // MCP 的授权也在这份文件里，坏了直接拒绝，走不到开库。
            let mcp = "[mcp]\nplaintext_confirmed = true\n[mcp.clients.fixture]\nprojects = []\n";
            match (*route, config) {
                ("mcp", "") => fs::write(config_file(&env), mcp).unwrap(),
                // 已有全局库的自检很慢（调试版里要编一遍规则），只走默认那一种；坏配置由另两条自检入口走。
                ("mcp" | "doctor", "[performance") => continue,
                _ => fs::write(config_file(&env), config).unwrap(),
            }
            if *route == "doctor-backup" {
                let root = env.data_dir().join("projects");
                let project = fs::read_dir(root).unwrap().next().unwrap().unwrap().path();
                let backup = project.join("backups");
                fs::create_dir_all(&backup).unwrap();
                fs::copy(
                    project.join("project.db"),
                    backup.join("project.db.20261230T000000Z.vaud-1.pre-migrate.bak"),
                )
                .unwrap();
                fs::rename(
                    env.data_dir().join("global.db"),
                    env.data_dir().join("global.saved"),
                )
                .unwrap();
            } else if *route == "verify-key" {
                fs::rename(
                    env.data_dir().join("client.json"),
                    env.data_dir().join("client.saved"),
                )
                .unwrap();
            }
            run_child(
                "commands::config_tests::sec_007_first_open_route_child",
                &[
                    ("CLAIRMAP_TEST_FIRST_DB_ROUTE", route.as_ref()),
                    (
                        "CLAIRMAP_TEST_FIRST_DB_ACTIVE",
                        if config.is_empty() { "0" } else { "1" }.as_ref(),
                    ),
                    ("CLAIRMAP_TEST_FIRST_DB_DATA", env.data_dir().as_os_str()),
                    ("CLAIRMAP_TEST_FIRST_DB_KEYS", env.key_dir().as_os_str()),
                ],
            );
        }
    }
}

#[test]
fn sec_007_first_open_route_child() {
    let Ok(route) = std::env::var("CLAIRMAP_TEST_FIRST_DB_ROUTE") else {
        return;
    };
    let engine = Engine::with_overrides(crate::paths::PathOverrides {
        data_dir: std::env::var_os("CLAIRMAP_TEST_FIRST_DB_DATA").map(Into::into),
        key_dir: std::env::var_os("CLAIRMAP_TEST_FIRST_DB_KEYS").map(Into::into),
    })
    .with_env(config::EnvSource::fixed([]));
    let locations = engine.locations().unwrap();
    let on = std::env::var("CLAIRMAP_TEST_FIRST_DB_ACTIVE").unwrap() == "1";
    assert_eq!(
        crate::infra::db::memory_protection_active(),
        None,
        "开库之前没有预热"
    );
    match route.as_str() {
        "registry" => drop(crate::runtime::open_search_registry(&locations).unwrap()),
        "mask" => assert!(!engine.current_project_has_mask_setting()),
        "doctor" | "doctor-without-any-database" => drop(engine.doctor().unwrap()),
        "doctor-backup" => {
            // 只有打开了现有的项目库、读过它的升级记录，才会说“起点未记录”；打不开时是另一句。
            let report = engine.doctor().unwrap();
            let backup = report
                .findings
                .iter()
                .find(|finding| finding.code == "MIGRATION_BACKUP")
                .unwrap();
            assert!(
                backup.fix.as_deref().unwrap().starts_with("起点未记录"),
                "要真的打开现有的项目库"
            );
        }
        "init" => drop(engine.run_command("init", json!({})).unwrap()),
        "desktop" => drop(
            engine
                .with_via(Via::Gui)
                .run_command("project.list", json!({}))
                .unwrap(),
        ),
        // 坏配置时命令本身按原来的规矩失败，库照样已经开过（下面的读回只有真的开了库才有）。
        "pipeline" => {
            let result = engine
                .with_via(Via::Gui)
                .run_command("pipeline.status", json!({}));
            assert_eq!(
                result
                    .map(|reply| reply.error.is_none())
                    .map_err(|e| e.code),
                if on { Err(ErrorCode::Usage) } else { Ok(true) }
            );
        }
        "mcp" => drop(crate::mcp::list_projects_for_tests(&engine, "fixture")),
        other => crate::runtime::first_key_import_open_for_tests(&locations, other),
    }
    assert_eq!(
        crate::infra::db::memory_protection_active(),
        Some(on),
        "{route} 实际读回"
    );
    println!("{CHILD_DONE}");
}
