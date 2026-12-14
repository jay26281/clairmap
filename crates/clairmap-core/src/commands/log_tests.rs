//! 日志命令的测试：`log query`（LOG-007）、检查点的写入时机与 `log verify`（LOG-002）。都经 `Engine::run_command` 执行；
//! 检查点的格式、签名与各种篡改的定位在 `modules/audit/tests/checkpoint.rs`。

use base64::prelude::{BASE64_STANDARD, Engine as _};
use clairmap_contracts::cli::ErrorCode;
use clairmap_contracts::log_cmd::{
    BreakReason, ChainIssue, ChainStatus, LogEntry, LogQueryResult, LogRange, LogVerifyReport,
};
use clairmap_contracts::project::ProjectDetail;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::log::{checkpoint_global_chain, normalize_time};
use super::*;
use crate::Engine;
use crate::modules::audit::checkpoint::{fail_next_checkpoint_for_tests, set_interval_for_tests};
use crate::modules::audit::test_support::{tamper_checkpoint_signature, tamper_event_outcome};
use crate::modules::audit::{EventSummary, list_events};
use crate::modules::project;
use crate::runtime::test_support::Env;

fn ok<T: DeserializeOwned>(engine: &Engine, name: &str, params: Value) -> T {
    let reply = engine
        .run_command(name, params)
        .unwrap_or_else(|error| panic!("{name} 应成功：{error}"));
    assert!(reply.error.is_none(), "{name}：{:?}", reply.error);
    serde_json::from_value(reply.data).expect("输出符合契约")
}

fn fail(engine: &Engine, name: &str, params: Value) -> CommandError {
    match engine.run_command(name, params) {
        Err(error) => error,
        Ok(reply) => panic!("{name} 应失败：{:?}", reply.data),
    }
}

fn query(engine: &Engine, params: Value) -> LogQueryResult {
    ok(engine, "log.query", params)
}

fn note(engine: &Engine, project: Option<&str>, text: &str) {
    // 这些用例数的是 `note_add` 事件：不接着解析（否则每次随手记之后还多一对 `parse` 的 begin / failed）。
    let mut params = json!({ "text": text, "no_parse": true });
    if let Some(project) = project {
        params["project"] = json!(project);
    }
    let _: Value = ok(engine, "note.add", params);
}

/// 切换一次 `import.on_duplicate`（每次都真的改变，所以每次都记一条 `config_change`）。
fn toggle_config(engine: &Engine, round: usize) {
    let value = if round.is_multiple_of(2) {
        "remind"
    } else {
        "append"
    };
    let _: Value = ok(
        engine,
        "config.set",
        json!({ "key": "import.on_duplicate", "value": value }),
    );
}

fn actions(result: &LogQueryResult) -> Vec<&str> {
    result
        .events
        .iter()
        .map(|event| event.action.as_str())
        .collect()
}

fn key(event: &LogEntry) -> (String, String, u64) {
    (event.time.clone(), event.scope.clone(), event.seq)
}

/// 一条链上的事件（经审计模块读取，不直接碰 `aud_` 表）。
fn chain_events(engine: &Engine, project_id: Option<&str>) -> Vec<EventSummary> {
    let runtime = engine.runtime().expect("状态");
    match project_id {
        None => list_events(&runtime.global).expect("读全局链"),
        Some(id) => {
            let db = project::open_project_db(&runtime.project_env(), id).expect("打开项目库");
            list_events(&db).expect("读项目链")
        }
    }
}

/// 每条链自上一个检查点以来的事件数（经 `log verify` 读取）：（作用域，事件数）。
fn pending_by_chain(engine: &Engine) -> Vec<(String, u64)> {
    let report: LogVerifyReport = ok(engine, "log.verify", json!({}));
    report
        .chains
        .into_iter()
        .map(|chain| (chain.scope, chain.events_after_checkpoint))
        .collect()
}

/// “只读命令不写检查点”的前提：全局链与每条项目链都有自上一个检查点以来的事件。阈值随后调到 1，
/// 只读命令只要跑一次补检查点的钩子（全局链的命令层钩子、项目链的可写会话）就会写下检查点，断言才会失败。
fn assert_every_chain_has_pending_events(engine: &Engine) {
    let pending = pending_by_chain(engine);
    assert!(pending.len() >= 2, "全局链与至少一条项目链：{pending:?}");
    assert!(
        pending.iter().all(|(_, count)| *count > 0),
        "每条链都要有未被检查点覆盖的事件，否则阈值调到 1 也测不出钩子跑没跑：{pending:?}"
    );
}

// ---------------------------------------------------------------------------------------------
// LOG-007：参数
// ---------------------------------------------------------------------------------------------

#[test]
fn log_007_time_forms_normalize_to_the_stored_form() {
    // 2027-01-15T08:00:00.123Z
    let now = 1_800_000_000_123;
    let cases = [
        ("2026-12-01T08:00:00Z", "2026-12-01T08:00:00.000Z"),
        ("2026-12-01T16:00:00+08:00", "2026-12-01T08:00:00.000Z"),
        ("2026-12-01T02:30:00-05:30", "2026-12-01T08:00:00.000Z"),
        ("2026-12-01t08:00:00.5z", "2026-12-01T08:00:00.500Z"),
        ("2026-12-01T08:00:00.123Z", "2026-12-01T08:00:00.123Z"),
        // 比毫秒更细的部分向上取整：事件时间是整毫秒，since ≤ time < until 仍然精确
        ("2026-12-01T08:00:00.0001Z", "2026-12-01T08:00:00.001Z"),
        ("2026-12-01T08:00:59.9999Z", "2026-12-01T08:01:00.000Z"),
        ("2026-12-01T08:00:00.120000000Z", "2026-12-01T08:00:00.120Z"),
        ("2026-12-01", "2026-12-01T00:00:00.000Z"),
        ("2024-02-29", "2024-02-29T00:00:00.000Z"),
        ("2000-01-01T00:00:00+14:00", "1999-12-31T10:00:00.000Z"),
        ("1d", "2027-01-14T08:00:00.123Z"),
        ("2h", "2027-01-15T06:00:00.123Z"),
        ("30m", "2027-01-15T07:30:00.123Z"),
        ("0m", "2027-01-15T08:00:00.123Z"),
        // 早于 1970 年按 1970 年处理：不会有事件落在那之前
        ("1900-01-01", "1970-01-01T00:00:00.000Z"),
        ("999999999d", "1970-01-01T00:00:00.000Z"),
    ];
    for (text, expected) in cases {
        assert_eq!(
            normalize_time(text, now).as_deref(),
            Some(expected),
            "{text}"
        );
    }
    for bad in [
        "",
        "7",
        "d",
        "7x",
        "-1d",
        "1D",
        "1.5d",
        "1e3d",
        "１d",
        "1日",
        "日",
        "日d",
        "２０２６-12-01",
        "1234567890d",
        "yesterday",
        "2026-13-01",
        "2025-02-29",
        "2026-12-1",
        "2026-12-01T24:00:00Z",
        "2026-12-01T08:60:00Z",
        "2026-12-01T08:00:60Z",
        "2026-12-01T08:00:00",
        "2026-12-01 08:00:00Z",
        "2026-12-01T08:00Z",
        "2026-12-01T08:00:00+0800",
        "2026-12-01T08:00:00+24:00",
        "2026-12-01T08:00:00.Z",
        "2026-12-01T08:00:00.1234567890Z",
        "2026-12-01T08:00:00ZZ",
    ] {
        assert_eq!(normalize_time(bad, now), None, "{bad:?} 应被拒绝");
    }
}

#[test]
fn log_007_usage_errors_do_not_echo_input_and_do_not_initialize() {
    let env = Env::new();
    let engine = env.engine();
    for (params, needle) in [
        (json!({ "since": "hunter2-secret" }), "--since"),
        (json!({ "until": "2026-12-01Thunter2" }), "--until"),
        (
            json!({ "action": ["import", "hunter2_secret"] }),
            "--action",
        ),
        (json!({ "global": true, "all": true }), "--global"),
        (json!({ "project": "hunter2", "global": true }), "--project"),
        (json!({ "project": "hunter2", "all": true }), "--all"),
        (json!({ "limit": 0 }), "--limit"),
        (json!({ "limit": 1001 }), "--limit"),
    ] {
        let error = fail(&engine, "log.query", params.clone());
        assert_eq!(error.code, ErrorCode::Usage, "{params}");
        assert!(
            error.message.contains(needle),
            "{params}：{}",
            error.message
        );
        let text = format!("{} {}", error.message, error.hint.unwrap_or_default());
        assert!(!text.contains("hunter2"), "错误信息不回显输入：{text}");
    }
    // 写错的动作：列出全部动作
    let error = fail(
        &engine,
        "log.query",
        json!({ "action": ["no_such_action"] }),
    );
    let hint = error.hint.expect("有提示");
    for action in [
        "import",
        "note_add",
        "project_create",
        "checkpoint",
        "key_import",
        "project_use",
    ] {
        assert!(hint.contains(action), "提示里应列出 {action}：{hint}");
    }
    assert!(
        !env.key_dir().exists() && !env.data_dir().exists(),
        "用法错误在加载运行时之前报出，不触发初始化"
    );
}

// ---------------------------------------------------------------------------------------------
// LOG-007：范围、筛选、排序与分页
// ---------------------------------------------------------------------------------------------

#[test]
fn log_007_query_defaults_to_the_current_project_and_each_range_reads_only_its_chains() {
    let env = Env::new();
    let engine = env.engine();
    let other: ProjectDetail = ok(
        &engine,
        "project.create",
        json!({ "company_name": "临澜示例科技有限公司", "short_name": "临澜科技" }),
    );
    let default_id = engine.runtime().expect("状态").default_project_id.clone();
    note(&engine, None, "第一条");
    note(&engine, None, "第二条");
    note(&engine, Some(&other.id), "另一个项目里的一条");
    toggle_config(&engine, 0);

    // 缺省：当前项目（默认项目）的链
    let mine = query(&engine, json!({}));
    assert_eq!(mine.range, LogRange::Project);
    assert_eq!(mine.project_id.as_deref(), Some(default_id.as_str()));
    let scope = format!("project:{default_id}");
    assert!(
        mine.events.iter().all(|event| event.scope == scope),
        "只有当前项目的链"
    );
    assert!(
        mine.events
            .iter()
            .all(|event| event.project_id.as_deref() == Some(default_id.as_str()))
    );
    assert_eq!(
        actions(&mine).iter().filter(|a| **a == "note_add").count(),
        2
    );
    assert!(!actions(&mine).contains(&"config_change"), "不含全局事件");
    assert_eq!(
        mine.total,
        chain_events(&engine, Some(&default_id)).len() as u64
    );

    // --project 另一个项目
    let theirs = query(&engine, json!({ "project": other.id }));
    assert_eq!(theirs.project_id.as_deref(), Some(other.id.as_str()));
    assert_eq!(
        actions(&theirs)
            .iter()
            .filter(|a| **a == "note_add")
            .count(),
        1
    );

    // --global：全局链
    let global = query(&engine, json!({ "global": true }));
    assert_eq!(global.range, LogRange::Global);
    assert_eq!(global.project_id, None);
    assert!(global.events.iter().all(|event| event.scope == "global"));
    for action in ["init", "project_create", "config_change"] {
        assert!(actions(&global).contains(&action), "全局链有 {action}");
    }
    assert!(!actions(&global).contains(&"note_add"));
    assert_eq!(global.total, chain_events(&engine, None).len() as u64);

    // --all：三条链的总和
    let all = query(&engine, json!({ "all": true, "limit": 1000 }));
    assert_eq!(all.range, LogRange::All);
    assert!(all.skipped.is_empty());
    assert_eq!(all.total, mine.total + theirs.total + global.total);
    assert_eq!(all.events.len() as u64, all.total);
    let mut scopes: Vec<&str> = all
        .events
        .iter()
        .map(|event| event.scope.as_str())
        .collect();
    scopes.sort_unstable();
    scopes.dedup();
    assert_eq!(scopes.len(), 3);
}

#[test]
fn log_007_filters_by_action_via_outcome_and_time() {
    let env = Env::new();
    let engine = env.engine();
    note(&engine, None, "命令行记的");
    let project = &engine
        .runtime()
        .expect("默认项目已初始化")
        .default_project_id;
    let mut mcp = env.engine().with_via(clairmap_contracts::audit::Via::Mcp);
    mcp.mcp_access = Some(std::sync::Arc::new(
        clairmap_contracts::mcp::McpClientConfig {
            projects: vec![project.clone()],
            ..Default::default()
        },
    ));
    note(&mcp, Some(project), "经 MCP 记的");
    // 归档的项目拒绝写入：全局链记一条 denied
    let archived: ProjectDetail = ok(
        &engine,
        "project.create",
        json!({ "company_name": "临澜示例科技有限公司", "short_name": "临澜科技" }),
    );
    let _: Value = ok(
        &engine,
        "project.archive",
        json!({ "project": archived.id }),
    );
    let denied = fail(
        &engine,
        "note.add",
        json!({ "text": "写不进去", "project": archived.id }),
    );
    assert_eq!(denied.code, ErrorCode::Denied);

    let by_action = query(&engine, json!({ "action": ["note_add"] }));
    assert_eq!(by_action.total, 2);
    assert!(
        actions(&by_action)
            .iter()
            .all(|action| *action == "note_add")
    );
    let either = query(
        &engine,
        json!({ "action": ["note_add", "db_migrate", "note_add"] }),
    );
    assert!(either.total > 2, "动作之间取“或”，重复的只算一次");
    assert!(
        actions(&either)
            .iter()
            .all(|action| *action == "note_add" || *action == "db_migrate")
    );

    let by_via = query(&engine, json!({ "via": "mcp" }));
    assert!(by_via.events.iter().all(|event| event.via == "mcp"));
    // 经 MCP 加的随手记只有一条 `note_add`；它触发的自动索引维护（`search_index` 的开始与结束）也记在同一入口下。
    assert_eq!(
        by_via
            .events
            .iter()
            .filter(|event| event.action == "note_add")
            .count(),
        1
    );
    assert!(
        by_via
            .events
            .iter()
            .all(|event| event.action == "note_add" || event.action == "search_index")
    );

    let by_outcome = query(&engine, json!({ "global": true, "outcome": "denied" }));
    assert_eq!(by_outcome.total, 1);
    assert_eq!(by_outcome.events[0].outcome, "denied");
    assert_eq!(
        by_outcome.events[0].target.as_deref(),
        Some(archived.id.as_str())
    );
    assert_eq!(
        by_outcome.events[0].detail["error_class"],
        json!("project_archived")
    );
    let none = query(&engine, json!({ "outcome": "denied", "via": "mcp" }));
    assert_eq!(none.total, 0);

    // 时间：区间是 since ≤ time < until
    let all = query(&engine, json!({ "limit": 1000 }));
    let future = query(&engine, json!({ "since": "9999-01-01" }));
    assert_eq!(future.total, 0);
    let past = query(&engine, json!({ "until": "2000-01-01T00:00:00Z" }));
    assert_eq!(past.total, 0);
    let recent = query(&engine, json!({ "since": "1d", "limit": 1000 }));
    assert_eq!(recent.total, all.total);
    let newest = all.events.first().expect("有事件").time.clone();
    let oldest = all.events.last().expect("有事件").time.clone();
    let from_newest = query(&engine, json!({ "since": newest.clone(), "limit": 1000 }));
    assert!(from_newest.events.iter().all(|event| event.time >= newest));
    assert!(from_newest.total >= 1, "since 含边界");
    let before_newest = query(&engine, json!({ "until": newest.clone(), "limit": 1000 }));
    assert!(
        before_newest.events.iter().all(|event| event.time < newest),
        "until 不含边界"
    );
    assert_eq!(before_newest.total + from_newest.total, all.total);
    let before_oldest = query(&engine, json!({ "until": oldest }));
    assert_eq!(before_oldest.total, 0);
}

#[test]
fn slow_ci_log_007_ordering_and_pagination_within_one_chain_and_across_chains() {
    let env = Env::new();
    let engine = env.engine();
    let other: ProjectDetail = ok(
        &engine,
        "project.create",
        json!({ "company_name": "临澜示例科技有限公司", "short_name": "临澜科技" }),
    );
    for round in 0..4 {
        note(&engine, None, &format!("默认项目 {round}"));
        note(&engine, Some(&other.id), &format!("另一个项目 {round}"));
        toggle_config(&engine, round);
    }

    for range in [json!({}), json!({ "all": true })] {
        let mut full_params = range.clone();
        full_params["limit"] = json!(1000);
        let full = query(&engine, full_params.clone());
        assert_eq!(full.events.len() as u64, full.total);
        // 缺省最新的在前：按（时间，作用域，序号）降序
        let keys: Vec<_> = full.events.iter().map(key).collect();
        let mut sorted = keys.clone();
        sorted.sort();
        sorted.reverse();
        assert_eq!(keys, sorted, "{range}：最新的在前");

        let mut oldest_params = full_params.clone();
        oldest_params["oldest_first"] = json!(true);
        let oldest = query(&engine, oldest_params);
        assert!(oldest.oldest_first);
        let mut reversed = keys.clone();
        reversed.reverse();
        assert_eq!(oldest.events.iter().map(key).collect::<Vec<_>>(), reversed);

        // 逐页翻完，与一次取全的结果一致；每页的 total 不变
        for page_size in [1u64, 3, 7] {
            let mut paged = Vec::new();
            let mut offset = 0;
            while offset < full.total {
                let mut params = range.clone();
                params["limit"] = json!(page_size);
                params["offset"] = json!(offset);
                let page = query(&engine, params);
                assert_eq!(page.total, full.total);
                assert_eq!(page.offset as u64, offset);
                assert!(page.events.len() as u64 <= page_size);
                paged.extend(page.events.iter().map(key));
                offset += page_size;
            }
            assert_eq!(paged, keys, "{range}：每页 {page_size} 条");
        }
        let mut beyond = range.clone();
        beyond["offset"] = json!(full.total + 5);
        let empty = query(&engine, beyond);
        assert!(empty.events.is_empty());
        assert_eq!(empty.total, full.total);
    }
    // 缺省每页 50 条
    let default_page = query(&engine, json!({ "all": true }));
    assert_eq!(default_page.limit, 50);
    assert_eq!(default_page.offset, 0);
}

#[test]
fn log_007_output_has_no_hashes_and_the_query_records_nothing() {
    let env = Env::new();
    let engine = env.engine();
    {
        // 准备阶段不补检查点（阈值很大），留下未覆盖的事件；查询时才把阈值调到 1。
        let _large = set_interval_for_tests(u64::MAX);
        note(&engine, None, "一条");
        assert_every_chain_has_pending_events(&engine);
    }
    let _interval = set_interval_for_tests(1);
    let before = engine.runtime().expect("状态").audit_chain_counts();
    for params in [
        json!({}),
        json!({ "global": true }),
        json!({ "all": true, "action": ["note_add"], "since": "1d" }),
    ] {
        let reply = engine.run_command("log.query", params).expect("查询");
        let text = serde_json::to_string(&reply.data).expect("序列化");
        for field in ["\"hash\"", "\"prev_hash\"", "\"id\""] {
            assert!(!text.contains(field), "输出不含 {field}：{text}");
        }
    }
    let after = engine.runtime().expect("状态").audit_chain_counts();
    assert_eq!(before, after, "只读：不记事件，阈值调到 1 也不写检查点");
}

#[test]
fn log_007_all_lists_chains_it_cannot_open_and_verify_fails_with_the_full_report() {
    let env = Env::new();
    let engine = env.engine();
    let broken: ProjectDetail = ok(
        &engine,
        "project.create",
        json!({ "company_name": "临澜示例科技有限公司", "short_name": "临澜科技" }),
    );
    let key_file = project::project_dir(&env.data_dir(), &broken.id).join("project.key");
    std::fs::remove_file(&key_file).expect("删掉项目密钥文件");

    let all = query(&engine, json!({ "all": true }));
    assert_eq!(all.skipped.len(), 1);
    assert_eq!(all.skipped[0].scope, format!("project:{}", broken.id));
    assert_eq!(all.skipped[0].reason, ChainIssue::KeyUnavailable);
    assert!(all.total > 0, "其余的链照常查询");

    // 单独查这个项目：失败，不静默返回空
    let error = fail(&engine, "log.query", json!({ "project": broken.id }));
    assert_ne!(error.code, ErrorCode::Usage);

    let reply = engine.run_command("log.verify", json!({})).expect("有结果");
    let error = reply.error.expect("打不开的链让校验失败");
    assert_eq!(error.code, ErrorCode::Integrity);
    assert_eq!(error.code.exit_code(), 6);
    let report: LogVerifyReport = serde_json::from_value(reply.data).expect("结果给全");
    let chain = report
        .chains
        .iter()
        .find(|chain| chain.scope == format!("project:{}", broken.id))
        .expect("列出打不开的链");
    assert_eq!(chain.status, ChainStatus::Unreadable);
    assert_eq!(chain.issue, Some(ChainIssue::KeyUnavailable));
    assert_eq!(report.summary.unreadable, 1);
    assert_eq!(report.summary.intact, report.summary.chains - 1);
}

// ---------------------------------------------------------------------------------------------
// LOG-002：检查点的写入时机
// ---------------------------------------------------------------------------------------------

fn checkpoints_of(events: &[EventSummary]) -> Vec<&EventSummary> {
    events
        .iter()
        .filter(|event| event.action == "checkpoint")
        .collect()
}

#[test]
fn log_002_write_commands_add_a_global_checkpoint_once_the_interval_is_reached() {
    let _interval = set_interval_for_tests(6);
    let env = Env::new();
    let engine = env.engine();
    // init 自己就是写命令：初始化已经写下不少事件，收尾时补第一个检查点
    let _: Value = ok(&engine, "init", json!({}));
    let runtime = engine.runtime().expect("状态");
    let fingerprint = runtime.client.fingerprint().to_string();
    let first = list_events(&runtime.global).expect("读全局链");
    let checkpoints = checkpoints_of(&first);
    assert_eq!(
        checkpoints.len(),
        1,
        "{:?}",
        first.iter().map(|e| &e.action).collect::<Vec<_>>()
    );
    assert_eq!(
        first.last().expect("有事件").action,
        "checkpoint",
        "在命令收尾时补"
    );

    for round in 0..5 {
        toggle_config(&engine, round);
        let events = list_events(&runtime.global).expect("读全局链");
        assert_eq!(
            checkpoints_of(&events).len(),
            1,
            "不足 6 条不补（第 {round} 轮）"
        );
    }
    toggle_config(&engine, 5);
    let events = list_events(&runtime.global).expect("读全局链");
    let checkpoints = checkpoints_of(&events);
    assert_eq!(checkpoints.len(), 2, "满 6 条补第二个");
    for checkpoint in checkpoints {
        assert_eq!(checkpoint.outcome, "success");
        assert_eq!(checkpoint.via, "cli");
        let detail = checkpoint.detail.as_ref().expect("有 detail");
        assert_eq!(detail.as_object().expect("对象").len(), 3);
        assert_eq!(detail["upto_seq"], json!(checkpoint.seq - 1));
        assert_eq!(detail["key_id"], json!(fingerprint));
        let signature = BASE64_STANDARD
            .decode(detail["signature"].as_str().expect("文本"))
            .expect("base64");
        assert_eq!(signature.len(), 64);
    }

    let report: LogVerifyReport = ok(&engine, "log.verify", json!({}));
    let global = &report.chains[0];
    assert_eq!(global.scope, "global");
    assert_eq!(global.status, ChainStatus::Intact);
    assert_eq!(global.checkpoints, 2);
    assert_eq!(global.events_after_checkpoint, 0);
    assert_eq!(report.device_key_id, fingerprint);
}

#[test]
fn log_002_a_writable_project_session_adds_a_project_checkpoint_when_it_ends() {
    let _interval = set_interval_for_tests(4);
    let env = Env::new();
    let engine = env.engine();
    let default_id = engine.runtime().expect("状态").default_project_id.clone();
    let mut written = 0;
    for round in 0..6 {
        note(&engine, None, &format!("第 {round} 条"));
        let events = chain_events(&engine, Some(&default_id));
        let checkpoints = checkpoints_of(&events);
        assert!(checkpoints.len() >= written, "检查点只增不减");
        written = checkpoints.len();
        if let Some(last) = checkpoints.last() {
            let detail = last.detail.as_ref().expect("有 detail");
            assert_eq!(detail["upto_seq"], json!(last.seq - 1));
            assert_eq!(last.project_id.as_deref(), Some(default_id.as_str()));
        }
    }
    assert!(
        written >= 2,
        "6 次写入、阈值 4，项目链至少补两个检查点：{written}"
    );

    // 只读的会话（batch list）不写检查点
    let before = chain_events(&engine, Some(&default_id)).len();
    let _interval_one = set_interval_for_tests(1);
    let _: Value = ok(&engine, "batch.list", json!({ "kind": "all" }));
    let _: Value = ok(&engine, "doc.list", json!({}));
    assert_eq!(chain_events(&engine, Some(&default_id)).len(), before);

    let report: LogVerifyReport = ok(&engine, "log.verify", json!({}));
    assert!(
        report
            .chains
            .iter()
            .all(|chain| chain.status == ChainStatus::Intact)
    );
    let project_chain = report
        .chains
        .iter()
        .find(|chain| chain.scope == format!("project:{default_id}"))
        .expect("默认项目的链");
    assert_eq!(project_chain.checkpoints as usize, written);
}

#[test]
fn slow_ci_log_002_read_only_commands_never_write_checkpoints() {
    let env = Env::new();
    let engine = env.engine();
    // 准备阶段用很大的阈值：准备用的写命令（init、随手记、示例参数的生成函数）都不顺手补检查点，于是只读命令执行之前，
    // 全局链与每条项目链都有未被检查点覆盖的事件（下面先断言这一点）。之后才把阈值调到 1：只读命令只要跑一次补检查点的
    // 钩子就会写下检查点，计数随之改变——这条测试因此真的守着“只读命令不写”（把命令层的 `if writes` 改成 `if true`，
    // 或让只读会话也带签名能力，它都会失败）。
    let (runtime, read_only) = {
        let _large = set_interval_for_tests(u64::MAX);
        let _: Value = ok(&engine, "init", json!({}));
        note(&engine, None, "一条");
        let runtime = engine.runtime().expect("状态");
        // 先生成全部示例参数（有的示例会经写命令准备状态），再记下各链的事件数
        let scratch = env.root().join("scratch");
        std::fs::create_dir_all(&scratch).expect("建示例目录");
        let read_only: Vec<(&str, Value)> = registry()
            .iter()
            .filter(|spec| spec.is_engine() && spec.effect == Effect::ReadOnly)
            .map(|spec| {
                // 条件读命令的样例用于执行写分支；普通读分支另由各命令测试指定参数。
                let params = if spec.conditional_audit().is_empty() {
                    spec.sample
                        .map_or(Value::Null, |sample| sample(&engine, &scratch))
                } else {
                    Value::Null
                };
                (spec.name, params)
            })
            .collect();
        assert_every_chain_has_pending_events(&engine);
        (runtime, read_only)
    };
    assert!(read_only.iter().any(|(name, _)| *name == "log.query"));
    assert!(read_only.iter().any(|(name, _)| *name == "doc.list"));
    let _interval = set_interval_for_tests(1);
    let before = runtime.audit_chain_counts();
    for (name, params) in read_only {
        let _ = engine.run_command(name, params);
    }
    assert_eq!(
        runtime.audit_chain_counts(),
        before,
        "阈值调到 1，只读命令也一条检查点都不写（由命令定义的副作用驱动）"
    );
    // 写命令照常补：全局链多了 config_change 与检查点
    toggle_config(&engine, 0);
    let events = list_events(&runtime.global).expect("读全局链");
    let tail: Vec<&str> = events
        .iter()
        .rev()
        .take(2)
        .map(|event| event.action.as_str())
        .collect();
    assert_eq!(tail, ["checkpoint", "config_change"]);
}

#[test]
fn log_002_a_failed_checkpoint_write_does_not_affect_the_command_and_the_next_write_retries() {
    let _interval = set_interval_for_tests(1);
    let env = Env::new();
    let engine = env.engine();
    let _: Value = ok(&engine, "init", json!({}));
    let runtime = engine.runtime().expect("状态");
    let checkpoints = || checkpoints_of(&list_events(&runtime.global).expect("读")).len();
    let before = checkpoints();

    fail_next_checkpoint_for_tests();
    let reply = engine
        .run_command(
            "config.set",
            json!({ "key": "import.on_duplicate", "value": "remind" }),
        )
        .expect("命令照常成功");
    assert!(reply.error.is_none());
    assert_eq!(reply.data["changed"], json!(true));
    assert_eq!(checkpoints(), before, "这一次没有写成");
    let last = list_events(&runtime.global).expect("读");
    assert_eq!(
        last.last().expect("有事件").action,
        "config_change",
        "命令自己的事件已提交"
    );

    toggle_config(&engine, 1);
    assert_eq!(checkpoints(), before + 1, "下一次写命令再试");
}

#[test]
fn log_002_the_checkpoint_hook_never_initializes() {
    let _interval = set_interval_for_tests(1);
    let env = Env::new();
    let engine = env.engine();
    checkpoint_global_chain(&engine);
    assert!(
        !env.key_dir().exists() && !env.data_dir().exists(),
        "没有加载运行时就什么也不做"
    );
    // 诊断命令（不自动初始化）之后也一样
    for name in ["doctor", "key.path", "version", "config.list"] {
        let _ = engine.run_command(name, Value::Null);
    }
    checkpoint_global_chain(&engine);
    assert!(!env.key_dir().exists() && !env.data_dir().exists());
    assert!(engine.loaded_runtime().is_none());
}

/// 可写的项目会话在 panic 展开途中被释放：不补检查点（那时再开写事务可能等满 busy_timeout、再 panic 就是 double panic）；
/// 正常结束的会话照常补。
#[test]
fn log_002_a_writable_session_dropped_while_panicking_writes_no_checkpoint() {
    let env = Env::new();
    let engine = env.engine();
    note(&engine, None, "一条");
    let runtime = engine.runtime().expect("状态");
    let id = runtime.default_project_id.clone();
    let before = chain_events(&engine, Some(&id));
    assert!(checkpoints_of(&before).is_empty());
    let _interval = set_interval_for_tests(1);

    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _session =
            project::open_session_for_write(&runtime.project_env(), &id).expect("可写会话");
        panic!("测试注入的 panic");
    }));
    assert!(unwound.is_err());
    assert_eq!(
        chain_events(&engine, Some(&id)).len(),
        before.len(),
        "panic 展开途中不写检查点"
    );

    drop(project::open_session_for_write(&runtime.project_env(), &id).expect("可写会话"));
    let after = chain_events(&engine, Some(&id));
    assert_eq!(after.len(), before.len() + 1);
    assert_eq!(
        after.last().expect("有事件").action,
        "checkpoint",
        "正常结束照常补"
    );
}

/// `log query`（当前项目与 `--all`）与 `log verify` 只读打开项目库：不迁移、不做启动恢复、不记任何事件。
/// 项目库里留一条崩溃遗留的长操作登记：以读写方式打开（`open_project_db`）会把它补记成失败并清掉；这几条命令之后它必须还在。
#[test]
fn log_007_query_and_verify_open_project_chains_read_only_without_recovery() {
    use clairmap_contracts::audit::{AuditAction, Via};

    use crate::infra::db::{OpSpec, ReadOnlyDb};
    use crate::modules::audit::EventFilter;

    let env = Env::new();
    let engine = env.engine();
    note(&engine, None, "一条");
    let runtime = engine.runtime().expect("状态");
    let id = runtime.default_project_id.clone();
    {
        let db = project::open_project_db(&runtime.project_env(), &id).expect("项目库");
        let op = db
            .begin_op(OpSpec::new(AuditAction::Import, Via::Cli).target("batch-crashed"))
            .expect("开始长操作");
        op.simulate_crash();
    }
    let dir = project::project_dir(&env.data_dir(), &id);
    let read_only_count = || {
        let db: ReadOnlyDb =
            project::open_project_db_read_only(&runtime.project_env(), &id).expect("只读打开");
        db.read(|view| crate::modules::audit::count_events(view, &EventFilter::default()))
            .expect("计数")
    };
    let backups = || {
        std::fs::read_dir(dir.join("backups"))
            .map(|entries| entries.count())
            .unwrap_or(0)
    };
    let bytes_before = std::fs::read(dir.join("project.db")).expect("读库文件");
    let events_before = read_only_count();
    let backups_before = backups();

    let _ = query(&engine, json!({}));
    let _ = query(&engine, json!({ "all": true }));
    let reply = engine.run_command("log.verify", json!({})).expect("校验");
    assert!(reply.error.is_none(), "{:?}", reply.error);

    assert_eq!(
        read_only_count(),
        events_before,
        "没有补记启动恢复的失败事件"
    );
    assert_eq!(
        std::fs::read(dir.join("project.db")).expect("读库文件"),
        bytes_before,
        "库文件一个字节都没变"
    );
    assert_eq!(backups(), backups_before, "没有迁移前备份");

    // 以读写方式打开才做启动恢复：登记一直还在，此刻才补记那条失败事件。
    let db = project::open_project_db(&runtime.project_env(), &id).expect("项目库");
    let events = list_events(&db).expect("读项目链");
    assert_eq!(events.len() as u64, events_before + 1);
    let recovered = events.last().expect("有事件");
    assert_eq!(recovered.action, "import");
    assert_eq!(recovered.outcome, "failure");
}

/// `--all` 时某条链计数成功、归并取页时读失败（数据页损坏、读时遇到忙）：这条链移出结果、列进 skipped，total 减去它的计数，
/// 其余链照常给出，命令成功。只剩一条可读的链时也一样（不再走“一条链”的路径而让整个命令失败）。
#[test]
fn log_007_all_skips_a_chain_whose_page_read_fails_and_keeps_the_rest() {
    use super::log::test_hooks::fail_read_of;

    let env = Env::new();
    let engine = env.engine();
    let other: ProjectDetail = ok(
        &engine,
        "project.create",
        json!({ "company_name": "临澜示例科技有限公司", "short_name": "临澜科技" }),
    );
    for round in 0..3 {
        note(&engine, None, &format!("默认项目 {round}"));
        note(&engine, Some(&other.id), &format!("另一个项目 {round}"));
    }
    let other_scope = format!("project:{}", other.id);
    let all = json!({ "all": true, "limit": 1000 });
    let full = query(&engine, all.clone());
    let other_count = full
        .events
        .iter()
        .filter(|event| event.scope == other_scope)
        .count() as u64;
    assert!(other_count > 0);

    // 第 1 次读是计数，第 2 次是归并时取第一页。
    fail_read_of(&other_scope, 2);
    let partial = query(&engine, all.clone());
    assert_eq!(partial.skipped.len(), 1, "{:?}", partial.skipped);
    assert_eq!(partial.skipped[0].scope, other_scope);
    assert_eq!(partial.skipped[0].reason, ChainIssue::Integrity);
    assert_eq!(partial.total, full.total - other_count);
    assert_eq!(partial.events.len() as u64, partial.total);
    assert!(
        partial
            .events
            .iter()
            .all(|event| event.scope != other_scope)
    );
    let expected: Vec<_> = full
        .events
        .iter()
        .filter(|event| event.scope != other_scope)
        .map(key)
        .collect();
    assert_eq!(partial.events.iter().map(key).collect::<Vec<_>>(), expected);

    // 分页：offset 与 limit 按剩下的链计算，页里不混进那条链的事件。
    let mut paged = all.clone();
    paged["limit"] = json!(2);
    paged["offset"] = json!(3);
    fail_read_of(&other_scope, 2);
    let page = query(&engine, paged);
    assert_eq!(page.skipped.len(), 1);
    assert_eq!(page.total, partial.total);
    assert_eq!(
        page.events.iter().map(key).collect::<Vec<_>>(),
        expected[3..5].to_vec()
    );

    // 只剩一条可读的链（全局链计数就读不了），而它取页时又失败：命令照样成功，两条都列进 skipped，结果为空。
    let lone = Env::new();
    let lone_engine = lone.engine();
    note(&lone_engine, None, "一条");
    let default_scope = format!(
        "project:{}",
        lone_engine.runtime().expect("状态").default_project_id
    );
    fail_read_of("global", 1);
    fail_read_of(&default_scope, 2);
    let none = query(&lone_engine, json!({ "all": true }));
    let skipped: Vec<&str> = none
        .skipped
        .iter()
        .map(|chain| chain.scope.as_str())
        .collect();
    assert_eq!(skipped, ["global", default_scope.as_str()]);
    assert_eq!(none.total, 0);
    assert!(none.events.is_empty());
    // 只有全局链读不了：其余照常。
    fail_read_of("global", 1);
    let only = query(&lone_engine, json!({ "all": true }));
    assert_eq!(only.skipped.len(), 1);
    assert_eq!(only.skipped[0].scope, "global");
    assert!(only.total > 0);
    assert!(only.events.iter().all(|event| event.scope == default_scope));
}

/// `--all` 的归并每次取页都临时打开、读完就关：项目再多也只同时开着一个项目库（Unix 上不会因为同时开着几百个库耗尽文件描述符，
/// 把多出来的链误报成打不开）。计数在数据库层：任何项目库句柄（读写的或只读的，经哪个接口打开都一样）从打开到关闭都算，
/// 所以在 `read_chain` 之外多开着的库同样数得到（例如先把全部链打开、归并完再关）。
#[test]
fn log_007_all_keeps_at_most_one_project_database_open_at_a_time() {
    use crate::infra::db::live::take_max_open_project_dbs;

    let env = Env::new();
    let engine = env.engine();
    for index in 0..3 {
        let project: ProjectDetail = ok(
            &engine,
            "project.create",
            json!({ "company_name": format!("示例{index}有限公司"), "short_name": format!("示例{index}") }),
        );
        note(&engine, Some(&project.id), "一条");
    }
    let _ = take_max_open_project_dbs();
    assert_eq!(
        take_max_open_project_dbs(),
        0,
        "准备阶段打开的项目库都已关闭"
    );
    let full = query(&engine, json!({ "all": true, "limit": 1000 }));
    assert!(full.skipped.is_empty());
    assert_eq!(
        full.events
            .iter()
            .map(|event| event.scope.as_str())
            .filter(|scope| scope.starts_with("project:"))
            .collect::<std::collections::BTreeSet<_>>()
            .len(),
        4,
        "四条项目链都查到了"
    );
    assert_eq!(take_max_open_project_dbs(), 1, "同时只开着一个项目库");
    let _ = query(&engine, json!({ "all": true, "limit": 2, "offset": 5 }));
    assert_eq!(take_max_open_project_dbs(), 1);
}

// ---------------------------------------------------------------------------------------------
// LOG-002：log verify
// ---------------------------------------------------------------------------------------------

#[test]
fn log_002_verify_reports_every_chain_and_chains_without_checkpoints_are_not_failures() {
    let env = Env::new();
    let engine = env.engine();
    let other: ProjectDetail = ok(
        &engine,
        "project.create",
        json!({ "company_name": "临澜示例科技有限公司", "short_name": "临澜科技" }),
    );
    let _: Value = ok(&engine, "project.archive", json!({ "project": other.id }));
    let reply = engine.run_command("log.verify", json!({})).expect("校验");
    assert!(reply.error.is_none(), "{:?}", reply.error);
    let report: LogVerifyReport = serde_json::from_value(reply.data).expect("契约");
    let runtime = engine.runtime().expect("状态");
    assert_eq!(report.device_key_id, runtime.client.fingerprint());
    assert_eq!(report.device_key_id.len(), 64);
    let mut ids = [runtime.default_project_id.clone(), other.id.clone()];
    ids.sort();
    let expected: Vec<String> = std::iter::once("global".to_string())
        .chain(ids.iter().map(|id| format!("project:{id}")))
        .collect();
    let scopes: Vec<String> = report
        .chains
        .iter()
        .map(|chain| chain.scope.clone())
        .collect();
    assert_eq!(
        scopes, expected,
        "全局链在前，项目按 ID 排序，已归档的也在内"
    );
    for chain in &report.chains {
        assert_eq!(chain.status, ChainStatus::Intact);
        assert_eq!(chain.checkpoints, 0);
        assert_eq!(chain.events_after_checkpoint, chain.events);
        assert!(chain.events > 0);
        assert!(chain.first_break.is_none() && chain.issue.is_none());
    }
    assert_eq!(report.summary.chains, 3);
    assert_eq!(report.summary.without_checkpoint, 3);
    // 只读：不记事件
    let before = runtime.audit_chain_counts();
    let _: LogVerifyReport = ok(&engine, "log.verify", json!({}));
    assert_eq!(runtime.audit_chain_counts(), before);
}

#[test]
fn log_002_verify_fails_with_integrity_and_locates_a_tampered_event() {
    let env = Env::new();
    let engine = env.engine();
    note(&engine, None, "一条");
    let runtime = engine.runtime().expect("状态");
    let default_id = runtime.default_project_id.clone();
    let db = project::open_project_db(&runtime.project_env(), &default_id).expect("打开项目库");
    tamper_event_outcome(&db, 2);
    drop(db);

    let reply = engine.run_command("log.verify", json!({})).expect("有结果");
    let error = reply.error.expect("校验失败");
    assert_eq!(error.code, ErrorCode::Integrity);
    let report: LogVerifyReport = serde_json::from_value(reply.data).expect("结果给全");
    assert_eq!(report.summary.broken, 1);
    let chain = report
        .chains
        .iter()
        .find(|chain| chain.status == ChainStatus::Broken)
        .expect("有断点的链");
    assert_eq!(chain.scope, format!("project:{default_id}"));
    let found = chain.first_break.expect("断点");
    assert_eq!((found.seq, found.reason), (2, BreakReason::HashMismatch));
    assert_eq!(
        report.chains[0].status,
        ChainStatus::Intact,
        "全局链不受影响"
    );
}

#[test]
fn log_002_verify_through_the_command_finds_a_swapped_checkpoint_signature() {
    let _interval = set_interval_for_tests(3);
    let env = Env::new();
    let engine = env.engine();
    let _: Value = ok(&engine, "init", json!({}));
    let runtime = engine.runtime().expect("状态");
    let events = list_events(&runtime.global).expect("读");
    let checkpoint = checkpoints_of(&events)[0].seq;
    // 换签名：一个格式合法、但不是对这段消息的签名；不重算哈希时先被哈希链发现
    let forged = BASE64_STANDARD.encode([9u8; 64]);
    tamper_checkpoint_signature(&runtime.global, checkpoint, &forged);
    let reply = engine.run_command("log.verify", json!({})).expect("有结果");
    assert_eq!(
        reply.error.map(|error| error.code),
        Some(ErrorCode::Integrity)
    );
    let report: LogVerifyReport = serde_json::from_value(reply.data).expect("契约");
    let found = report.chains[0].first_break.expect("断点");
    assert_eq!(found.seq, checkpoint);
    assert_eq!(found.reason, BreakReason::HashMismatch);
}

#[test]
fn log_002_outputs_and_errors_never_contain_private_key_material() {
    let _interval = set_interval_for_tests(2);
    let env = Env::new();
    let engine = env.engine();
    note(&engine, None, "一条");
    toggle_config(&engine, 0);
    let runtime = engine.runtime().expect("状态");
    let private = runtime.client.private_key_bytes_for_tests();
    let seed = &private[..32];
    let seed_hex: String = seed.iter().map(|b| format!("{b:02x}")).collect();
    let seed_b64 = BASE64_STANDARD.encode(seed);
    let private_hex: String = private.iter().map(|b| format!("{b:02x}")).collect();
    let master_b64 = String::from_utf8(env.master_key_bytes()).expect("文本");
    let master_value: Value = serde_json::from_str(&master_b64).expect("JSON");
    let master_secret = master_value["master_key"]
        .as_str()
        .expect("主密钥")
        .to_string();

    let mut texts = Vec::new();
    for (name, params) in [
        ("log.query", json!({ "all": true, "limit": 1000 })),
        (
            "log.query",
            json!({ "global": true, "action": ["checkpoint"] }),
        ),
        ("log.verify", json!({})),
    ] {
        let reply = engine.run_command(name, params).expect("有结果");
        texts.push(serde_json::to_string(&reply.data).expect("序列化"));
        texts.push(format!("{:?}", reply.error));
    }
    for params in [json!({ "since": "bad" }), json!({ "action": ["bad"] })] {
        let error = fail(&engine, "log.query", params);
        texts.push(format!("{error:?}"));
    }
    // 篡改之后的失败结果
    tamper_event_outcome(&runtime.global, 1);
    let reply = engine.run_command("log.verify", json!({})).expect("有结果");
    texts.push(serde_json::to_string(&reply.data).expect("序列化"));
    texts.push(format!("{:?}", reply.error));
    assert!(
        texts.iter().any(|text| text.contains("checkpoint")),
        "确实查到了检查点"
    );
    for text in &texts {
        for secret in [&seed_hex, &seed_b64, &private_hex, &master_secret] {
            assert!(
                !text.contains(secret.as_str()),
                "输出里出现了私钥材料：{text}"
            );
        }
    }
    // 检查点事件本身也只有序号、公钥指纹与签名
    let events = list_events(&runtime.global).expect("读");
    let text = format!("{events:?}");
    for secret in [&seed_hex, &seed_b64, &private_hex, &master_secret] {
        assert!(!text.contains(secret.as_str()));
    }
}
