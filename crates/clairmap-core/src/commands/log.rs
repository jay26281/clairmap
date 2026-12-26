//! 日志命令：`log query`（LOG-007，ADR-0033 第 3 节，决策 D37）与 `log verify`（LOG-002，ADR-0033 第 4 节，决策 D38）；
//! 以及写命令收尾时给全局链补检查点的钩子（[`checkpoint_global_chain`]）。规则全文见 docs/specs/command-api.md 第 13 节。
//!
//! # 范围
//!
//! - `log query` 缺省只查当前项目的链（项目作用域命令，`--project` 缺省为当前项目，PRJ-003 的“默认不跨项目读取”）；
//!   `--global` 改查全局链，`--all` 查全局链加全部可读项目的链。三者互斥，同时给出是 `USAGE`。`--all` 时打不开的链
//!   列在 `skipped` 里，不让整个命令失败。
//! - `log verify` 校验本机全部审计链（全局链加全部状态为正常或已归档的项目），没有范围选项：它只读哈希与签名、只输出各链的结论，
//!   不读事件内容。任何一条链不完整或打不开，命令以 `INTEGRITY`（退出码 6）失败，结果数据照常给全。
//!
//! 两者都只读、不记审计事件：全局库与项目库都**只读打开**（不迁移、不做启动恢复、不写任何事件），旧库照样能查。
//! 枚举本机全部审计链的 [`local_chains`] 两者共用。
//!
//! # 时间
//!
//! `--since`（含）与 `--until`（不含）接受三种写法：RFC 3339（`Z` 或数字时区偏移，秒的小数部分可选）、日期 `YYYY-MM-DD`
//! （当天 UTC 零点）、相对写法 `<n>d`、`<n>h`、`<n>m`（多久之前）。内部统一成事件时间的存储形式（UTC、三位毫秒、`Z` 结尾）后
//! 按文本比较；比毫秒更细的部分向上取整（事件时间是整毫秒，这样 `since ≤ time < until` 仍然精确）。写错是 `USAGE`，
//! 错误信息不回显输入。
//!
//! # 排序与分页
//!
//! 缺省最新的在前，`--oldest-first` 反过来；跨链时按（时间，作用域，序号）排序。`--limit` 缺省 50、上限 1000，`--offset` 缺省 0，
//! 结果带 `total`。筛选与分页下推到 SQL：一条链直接 `LIMIT … OFFSET …`；跨链时每条链按需取若干页（键集分页）再归并，
//! 不把整条链读进内存。

use std::cmp::Ordering;
use std::collections::VecDeque;
use std::sync::OnceLock;

use clairmap_contracts::audit::AuditAction;
use clairmap_contracts::cli::{ErrorCode, ErrorInfo};
use clairmap_contracts::log_cmd::{
    BreakReason as ContractBreak, ChainBreakInfo, ChainIssue, ChainStatus, ChainVerification,
    LogEntry, LogQueryParams, LogQueryResult, LogRange, LogVerifyParams, LogVerifyReport,
    LogVerifySummary, SkippedChain,
};
use serde_json::Value;

use super::project::command_error as project_command_error;
use super::{
    ArgSpec, CommandError, CommandSpec, Effect, Example, Group, PROJECT_ARG, Reply, Scope,
};
use crate::Engine;
use crate::infra::crypto::keystore::{MasterKey, load_client};
use crate::infra::db::{
    DbError, Query, ReadOnlyDb, SqlError, SqlErrorKind, enum_text, now_unix_ms, parse_enum,
    rfc3339_utc_ms,
};
use crate::modules::audit::{
    self, BreakReason, DeviceKey, EventFilter, EventSummary, PageSpec, SignedVerdict,
};
use crate::modules::project::{self, ProjectError, ProjectState};
use crate::runtime::RuntimeError;

/// 命令组。
pub(super) const GROUPS: &[Group] = &[Group {
    name: "log",
    summary: "审计日志：查询本机的审计事件，校验哈希链与检查点签名",
}];

/// `--limit` 的缺省值与上限。
const DEFAULT_LIMIT: u32 = 50;
const MAX_LIMIT: u32 = 1000;

/// 跨链归并时每条链一次最多取的行数。
const MERGE_CHUNK: u64 = 500;

const QUERY_ARGS: &[ArgSpec] = &[
    PROJECT_ARG,
    ArgSpec::flag(
        "global",
        "改查全局链（初始化、项目增删、配置、密钥等全局事件）；与 --project、--all 互斥",
    ),
    ArgSpec::flag(
        "all",
        "查全局链加全部可读项目的链（显式选择才跨项目）；打不开的链列在结果末尾，不让整个命令失败；与 --project、--global 互斥",
    ),
    ArgSpec::option(
        "action",
        "动作",
        "只列这些动作，可重复（取“或”），如 import、note_add、project_create、config_change、checkpoint；写错时列出全部动作",
    )
    .many(),
    ArgSpec::option("via", "入口", "只列这个入口的事件")
        .choices(&["cli", "gui", "mcp", "watch", "plugin", "sync", "api"]),
    ArgSpec::option("outcome", "结果", "只列这种结果的事件")
        .choices(&["success", "failure", "denied"]),
    ArgSpec::option(
        "since",
        "时间",
        "起点（含）：RFC 3339 时间如 2026-12-01T08:00:00Z 或 2026-12-01T16:00:00+08:00，日期如 2026-12-01（当天 UTC 零点），或相对写法 7d、12h、30m（多久之前）",
    ),
    ArgSpec::option("until", "时间", "终点（不含），写法同 --since"),
    ArgSpec::flag("oldest_first", "最早的在前；缺省最新的在前"),
    ArgSpec::option("limit", "个数", "最多列出的事件数；缺省 50，上限 1000").integer(),
    ArgSpec::option("offset", "个数", "跳过前面的若干条（分页）；缺省 0").integer(),
];

/// 日志命令的定义。
pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::engine(
            "log.query",
            "查询审计事件：缺省查当前项目，可按动作、入口、结果与时间筛选（--global 查全局链，--all 查全部）",
            |engine, params: LogQueryParams| query(engine, params).map(Reply::ok),
        )
        .args(QUERY_ARGS)
        .examples(&[
            Example {
                note: "列出当前项目最近的 50 条审计事件",
                command: "clairmap log query",
            },
            Example {
                note: "全局链上的项目新建与配置变更",
                command: "clairmap log query --global --action project_create --action config_change",
            },
            Example {
                note: "过去 7 天全部链上被拒绝的操作",
                command: "clairmap log query --all --outcome denied --since 7d",
            },
            Example {
                note: "指定项目在某一天（北京时间）里的事件，以 JSON 输出",
                command: "clairmap log query --project 临澜科技 --since 2026-12-01T00:00:00+08:00 --until 2026-12-02T00:00:00+08:00 --json",
            },
            Example {
                note: "最早的在前，每页 100 条，看第二页",
                command: "clairmap log query --oldest-first --limit 100 --offset 100",
            },
        ])
        .effect(Effect::ReadOnly)
        .scope(Scope::Project)
        .needs_state(),
        CommandSpec::engine(
            "log.verify",
            "校验本机全部审计链：重算哈希链并核对检查点签名，报告每条链的第一处断点（有断点或打不开时退出码 6）",
            |engine, _params: LogVerifyParams| verify(engine),
        )
        .examples(&[
            Example {
                note: "校验全部审计链（全局链与每个正常或已归档的项目）",
                command: "clairmap log verify",
            },
            Example {
                note: "以 JSON 输出各链的结论，便于脚本判断",
                command: "clairmap log verify --json",
            },
        ])
        .effect(Effect::ReadOnly)
        .needs_state(),
    ]
}

// ---------------------------------------------------------------------------------------------
// 写命令收尾：全局链的检查点
// ---------------------------------------------------------------------------------------------

/// 写命令收尾（命令层对每个非只读命令执行完之后调用，ADR-0033 第 4 节）：全局链自上一个检查点以来满 1000 条事件就补一个。
///
/// 只用已经加载的运行时：没有加载运行时的命令（诊断命令、不自动初始化的命令）不会因为这里而初始化。
/// 写检查点失败不影响已经完成的命令，错误被忽略，下一次写命令会再试。项目链在可写的项目会话结束时检查（`ProjectSession`）。
pub(crate) fn checkpoint_global_chain(engine: &Engine) {
    if let Some(runtime) = engine.loaded_runtime() {
        let signer = runtime.checkpoint_signer();
        let _ = audit::checkpoint_if_due(&runtime.global, signer.as_ref(), runtime.via);
    }
}

// ---------------------------------------------------------------------------------------------
// 本机的审计链
// ---------------------------------------------------------------------------------------------

/// 本机的一条审计链（还没有打开）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ChainRef {
    /// 全局链（global.db）。
    Global,
    /// 一个项目的链（该项目的 project.db）。
    Project(String),
}

impl ChainRef {
    /// 作用域文本：`global` 或 `project:<项目 ID>`（与 `Db::scope` 相同，签名消息里用的也是它）。
    pub(super) fn scope(&self) -> String {
        match self {
            Self::Global => "global".to_string(),
            Self::Project(id) => format!("project:{id}"),
        }
    }
}

/// 枚举本机全部审计链：全局链在前，随后是注册表里状态为正常或已归档的项目，按项目 ID 排序。
/// 创建中与删除中的项目是两阶段操作的中间状态，不在其列。`log query --all` 与 `log verify` 共用。
fn local_chains(source: &Source) -> Result<Vec<ChainRef>, CommandError> {
    let entries = source
        .global
        .read(|view| Ok(project::registry_entries(view)?.unwrap_or_default()))
        .map_err(|error| project_command_error(ProjectError::Db(error)))?;
    let mut ids: Vec<String> = entries
        .into_iter()
        .filter(|entry| matches!(entry.state, ProjectState::Active | ProjectState::Archived))
        .map(|entry| entry.id)
        .collect();
    ids.sort();
    Ok(std::iter::once(ChainRef::Global)
        .chain(ids.into_iter().map(ChainRef::Project))
        .collect())
}

/// 查审计要的几样：主密钥、数据目录与只读打开的全局库。不加载运行时，那会迁移旧的全局库、做启动恢复。
struct Source {
    master: MasterKey,
    data_dir: std::path::PathBuf,
    global: ReadOnlyDb,
}

impl Source {
    fn open(engine: &Engine) -> Result<Self, CommandError> {
        let locations = engine.locations()?;
        let data_dir = locations.data_dir.path.clone();
        let open = || crate::runtime::open_search_registry(&locations);
        let opened = if data_dir.join(crate::runtime::GLOBAL_DB_FILE).exists() {
            match open() {
                // 密钥的问题由加载运行时的那一步说清（丢了、坏了各有办法）；它在碰全局库之前就停。
                Err(RuntimeError::Key(_)) => {
                    engine.runtime()?;
                    open()
                }
                opened => opened,
            }
        } else {
            // 全新环境照常自动初始化。
            engine.runtime()?;
            open()
        };
        let (master, global) = opened?;
        Ok(Self {
            master,
            data_dir,
            global,
        })
    }

    fn project(&self, id: &str) -> Result<ReadOnlyDb, ProjectError> {
        project::open_project_db_inspect(&self.master, &self.data_dir, id)
    }
}

/// 一条链的读取端。
enum ChainReader<'a> {
    Global(&'a ReadOnlyDb),
    Project(ReadOnlyDb),
}

impl ChainReader<'_> {
    fn read<R>(&self, f: impl FnOnce(&Query<'_>) -> Result<R, SqlError>) -> Result<R, DbError> {
        match self {
            Self::Global(db) => db.read(f),
            Self::Project(db) => db.read(f),
        }
    }
}

/// 打开一条链的读取端。
fn open_chain<'a>(source: &'a Source, chain: &ChainRef) -> Result<ChainReader<'a>, ProjectError> {
    match chain {
        ChainRef::Global => Ok(ChainReader::Global(&source.global)),
        ChainRef::Project(id) => source.project(id).map(ChainReader::Project),
    }
}

/// 读一条链：项目链临时只读打开，读完就关。
/// 打不开或读不了都归成原因类别（`log query --all` 把这条链列进 `skipped`）。
///
/// `log query --all` 的归并每次取页都经这里：项目再多也只同时开着一个项目库，不会在 Unix 上耗尽文件描述符、
/// 把多出来的链误报成打不开（键集分页本来就支持跨快照续读）。
fn read_chain<R>(
    source: &Source,
    chain: &ChainRef,
    f: impl FnOnce(&Query<'_>) -> Result<R, SqlError>,
) -> Result<R, ChainIssue> {
    #[cfg(test)]
    if test_hooks::take_read_failure(&chain.scope()) {
        return Err(ChainIssue::Integrity);
    }
    match chain {
        ChainRef::Global => source.global.read(f).map_err(|error| issue_of_db(&error)),
        ChainRef::Project(id) => {
            let db = source.project(id).map_err(|error| issue_of(&error))?;
            db.read(f).map_err(|error| issue_of_db(&error))
        }
    }
}

/// 打不开或读不了一条链的原因类别。
fn issue_of(error: &ProjectError) -> ChainIssue {
    match error {
        ProjectError::Key(_) => ChainIssue::KeyUnavailable,
        ProjectError::Db(db) => issue_of_db(db),
        _ => ChainIssue::Other,
    }
}

fn issue_of_db(error: &DbError) -> ChainIssue {
    match error {
        DbError::Integrity { .. } | DbError::WrongDatabase { .. } => ChainIssue::Integrity,
        DbError::Busy { .. } => ChainIssue::Busy,
        DbError::Sql(sql) if sql.kind() == SqlErrorKind::Busy => ChainIssue::Busy,
        DbError::CannotOpen { .. } | DbError::Storage { .. } | DbError::Io { .. } => {
            ChainIssue::CannotOpen
        }
        _ => ChainIssue::Other,
    }
}

// ---------------------------------------------------------------------------------------------
// 参数：时间、动作、分页
// ---------------------------------------------------------------------------------------------

/// 可表示的最晚时刻：9999-12-31T23:59:59.999Z。
const MAX_TIME_MS: i64 = 253_402_300_799_999;

/// 公历日期 → 自 1970-01-01 起的天数（Howard Hinnant 的 days_from_civil 算法）。
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month_index = i64::from((month + 9) % 12);
    let day_of_year = (153 * month_index + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        _ => 28,
    }
}

/// 固定位数的十进制数字。
fn digits(bytes: &[u8]) -> Option<u32> {
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    bytes.iter().try_fold(0u32, |acc, b| {
        acc.checked_mul(10)?.checked_add(u32::from(b - b'0'))
    })
}

/// `YYYY-MM-DD` → 天数；日期不存在时 `None`。
fn parse_date(bytes: &[u8]) -> Option<i64> {
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year = i64::from(digits(&bytes[0..4])?);
    let month = digits(&bytes[5..7])?;
    let day = digits(&bytes[8..10])?;
    if !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) {
        return None;
    }
    Some(days_from_civil(year, month, day))
}

/// RFC 3339 → Unix 毫秒（比毫秒更细的部分向上取整）。只认 `T`/`t` 分隔、`Z`/`z` 或 `±HH:MM` 时区。
fn parse_rfc3339(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if bytes.len() < 20 || !matches!(bytes[10], b'T' | b't') {
        return None;
    }
    let days = parse_date(&bytes[0..10])?;
    if bytes[13] != b':' || bytes[16] != b':' {
        return None;
    }
    let hour = digits(&bytes[11..13])?;
    let minute = digits(&bytes[14..16])?;
    let second = digits(&bytes[17..19])?;
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let mut rest = &bytes[19..];
    let mut millis: i64 = 0;
    if let Some(fraction) = rest.strip_prefix(b".") {
        let len = fraction.iter().take_while(|b| b.is_ascii_digit()).count();
        if len == 0 || len > 9 {
            return None;
        }
        let (whole, finer) = fraction[..len].split_at(len.min(3));
        let mut value = i64::from(digits(whole)?);
        for _ in whole.len()..3 {
            value *= 10;
        }
        if finer.iter().any(|b| *b != b'0') {
            value += 1; // 向上取整到毫秒
        }
        millis = value;
        rest = &fraction[len..];
    }
    let offset_minutes: i64 = match rest {
        [b'Z' | b'z'] => 0,
        [sign @ (b'+' | b'-'), h1, h2, b':', m1, m2] => {
            let hours = digits(&[*h1, *h2])?;
            let minutes = digits(&[*m1, *m2])?;
            if hours > 23 || minutes > 59 {
                return None;
            }
            let total = i64::from(hours * 60 + minutes);
            if *sign == b'+' { total } else { -total }
        }
        _ => return None,
    };
    let seconds = days * 86_400 + i64::from(hour * 3600 + minute * 60 + second);
    Some(seconds * 1000 + millis - offset_minutes * 60_000)
}

/// 相对写法 `<n>d`、`<n>h`、`<n>m` → 多久之前的 Unix 毫秒。
fn parse_relative(text: &str, now_ms: i64) -> Option<i64> {
    let unit_ms: i64 = match text.as_bytes().last()? {
        b'd' => 86_400_000,
        b'h' => 3_600_000,
        b'm' => 60_000,
        _ => return None,
    };
    // 最后一个字节是 ASCII，去掉它仍在字符边界上
    let number = &text[..text.len() - 1];
    if number.is_empty() || number.len() > 9 {
        return None;
    }
    let count = i64::from(digits(number.as_bytes())?);
    Some(now_ms.saturating_sub(count.checked_mul(unit_ms)?))
}

/// `--since` / `--until` 的文本 → 事件时间的存储形式（UTC、三位毫秒、`Z` 结尾）。写法不认识时 `None`。
/// 早于 1970 年的时刻按 1970-01-01 处理，晚于 9999 年末的按 9999 年末处理（不会有事件落在这之外）。
pub(super) fn normalize_time(text: &str, now_ms: u64) -> Option<String> {
    let now_ms = i64::try_from(now_ms).unwrap_or(MAX_TIME_MS);
    let unix_ms = if let Some(relative) = parse_relative(text, now_ms) {
        relative
    } else if text.len() == 10 {
        parse_date(text.as_bytes())? * 86_400_000
    } else {
        parse_rfc3339(text)?
    };
    let clamped = u64::try_from(unix_ms.clamp(0, MAX_TIME_MS)).unwrap_or(0);
    Some(rfc3339_utc_ms(clamped))
}

const TIME_HINT: &str = "时间支持三种写法：RFC 3339（如 2026-12-01T08:00:00Z、2026-12-01T16:00:00+08:00）、\
                         日期 YYYY-MM-DD（当天 UTC 零点）、相对写法 7d、12h、30m（多久之前）";

fn time_param(
    option: &str,
    text: Option<&str>,
    now_ms: u64,
) -> Result<Option<String>, CommandError> {
    text.map(|text| {
        // 不回显输入：写错的时间里可能是任意文本
        normalize_time(text.trim(), now_ms).ok_or_else(|| {
            CommandError::usage(format!("{option} 的时间写法无法识别")).with_hint(TIME_HINT)
        })
    })
    .transpose()
}

/// 审计动作的全部名称，按契约里的声明顺序（取自 `log.audit-event` 的 Schema，新增动作自动包括在内）。
fn action_names() -> &'static [String] {
    static NAMES: OnceLock<Vec<String>> = OnceLock::new();
    NAMES.get_or_init(|| {
        let Some(contract) = clairmap_contracts::find_contract("log.audit-event") else {
            return Vec::new();
        };
        let schema = contract.schema();
        let Some(variants) = schema
            .pointer("/$defs/AuditAction/oneOf")
            .and_then(Value::as_array)
        else {
            return Vec::new();
        };
        variants
            .iter()
            .filter_map(|variant| variant.get("const").and_then(Value::as_str))
            .map(str::to_string)
            .collect()
    })
}

/// 校验 `--action`：每个值都必须是审计动作名；去重，保持给出的顺序。不认识的值是 `USAGE`，列出全部动作（不回显输入）。
fn action_param(actions: &[String]) -> Result<Vec<String>, CommandError> {
    let mut out: Vec<String> = Vec::new();
    for action in actions {
        let known = parse_enum::<AuditAction>(action.trim()).and_then(|parsed| enum_text(&parsed));
        let Some(name) = known else {
            return Err(CommandError::usage("--action 的值不是审计动作名")
                .with_hint(format!("可选的动作：{}", action_names().join("、"))));
        };
        if !out.contains(&name) {
            out.push(name);
        }
    }
    Ok(out)
}

/// 校验过的查询条件。
struct QueryPlan {
    actions: Vec<String>,
    via: Option<String>,
    outcome: Option<String>,
    since: Option<String>,
    until: Option<String>,
    newest_first: bool,
    limit: u32,
    offset: u32,
}

impl QueryPlan {
    fn filter(&self) -> EventFilter<'_> {
        EventFilter {
            actions: &self.actions,
            via: self.via.as_deref(),
            outcome: self.outcome.as_deref(),
            since: self.since.as_deref(),
            until: self.until.as_deref(),
        }
    }
}

/// 校验参数（在加载运行时之前：用法错误不触发初始化）。
fn plan_of(params: &LogQueryParams, now_ms: u64) -> Result<(LogRange, QueryPlan), CommandError> {
    let chosen = [params.project.is_some(), params.global, params.all]
        .iter()
        .filter(|chosen| **chosen)
        .count();
    if chosen > 1 {
        return Err(CommandError::usage(
            "--project、--global、--all 只能给一个：分别查一个项目的链、全局链、全部链",
        ));
    }
    let range = if params.all {
        LogRange::All
    } else if params.global {
        LogRange::Global
    } else {
        LogRange::Project
    };
    let limit = params.limit.unwrap_or(DEFAULT_LIMIT);
    if !(1..=MAX_LIMIT).contains(&limit) {
        return Err(CommandError::usage(format!(
            "--limit 取 1 至 {MAX_LIMIT}（缺省 {DEFAULT_LIMIT}）"
        )));
    }
    let plan = QueryPlan {
        actions: action_param(&params.action)?,
        via: params.via.as_ref().and_then(enum_text),
        outcome: params.outcome.as_ref().and_then(enum_text),
        since: time_param("--since", params.since.as_deref(), now_ms)?,
        until: time_param("--until", params.until.as_deref(), now_ms)?,
        newest_first: !params.oldest_first,
        limit,
        offset: params.offset.unwrap_or(0),
    };
    Ok((range, plan))
}

// ---------------------------------------------------------------------------------------------
// log query
// ---------------------------------------------------------------------------------------------

fn entry_of(scope: &str, event: EventSummary) -> LogEntry {
    LogEntry {
        scope: scope.to_string(),
        seq: event.seq,
        time: event.time,
        client_id: event.client_id,
        project_id: event.project_id,
        via: event.via,
        action: event.action,
        outcome: event.outcome,
        target: event.target,
        detail: event.detail.unwrap_or(Value::Null),
    }
}

fn db_failure(error: DbError) -> CommandError {
    project_command_error(ProjectError::Db(error))
}

fn query(engine: &Engine, params: LogQueryParams) -> Result<LogQueryResult, CommandError> {
    let (range, plan) = plan_of(&params, now_unix_ms())?;
    let source = Source::open(engine)?;
    let filter = plan.filter();
    let mut skipped = Vec::new();
    let mut project_id = None;
    let (total, events) = match range {
        // 指定的一条链（当前项目或 --project 指定的项目、或全局链）：打不开、读不了都让命令失败，不静默返回空。
        LogRange::Project | LogRange::Global => {
            let chain = if range == LogRange::Global {
                ChainRef::Global
            } else {
                let (id, _) = project::readable_current(&source.global, params.project.as_deref())
                    .map_err(project_command_error)?;
                project_id = Some(id.clone());
                ChainRef::Project(id)
            };
            let reader = open_chain(&source, &chain).map_err(project_command_error)?;
            // 一条链：计数与本页在同一个快照里，分页直接下推
            let page = PageSpec {
                newest_first: plan.newest_first,
                after: None,
                limit: plan.limit,
                offset: u64::from(plan.offset),
            };
            let (total, rows) = reader
                .read(|view| {
                    let total = audit::count_events(view, &filter)?;
                    let rows = audit::page_events(view, &filter, &page)?;
                    Ok((total, rows))
                })
                .map_err(db_failure)?;
            let scope = chain.scope();
            let events = rows.into_iter().map(|row| entry_of(&scope, row)).collect();
            (total, events)
        }
        // 全部链：打不开、计数或取页时读不了的链都列进 skipped，其余照常（ADR-0033 第 3 节第 5 条）；只剩一条也一样。
        LogRange::All => {
            let mut total = 0;
            let mut cursors = Vec::new();
            for chain in local_chains(&source)? {
                match read_chain(&source, &chain, |view| audit::count_events(view, &filter)) {
                    Ok(count) => {
                        total += count;
                        cursors.push(Cursor::new(chain, count));
                    }
                    Err(reason) => skipped.push(SkippedChain {
                        scope: chain.scope(),
                        reason,
                    }),
                }
            }
            // 归并途中某条链读失败：把它移出归并、列进 skipped、从 total 里减去它的计数，然后从头重新归并其余的链，
            // 这一页里就不会混进那条链的事件。
            let events = loop {
                match merge_page(&source, &mut cursors, &filter, &plan) {
                    Ok(events) => break events,
                    Err((index, reason)) => {
                        let failed = cursors.remove(index);
                        total -= failed.count;
                        skipped.push(SkippedChain {
                            scope: failed.scope,
                            reason,
                        });
                        cursors.iter_mut().for_each(Cursor::rewind);
                    }
                }
            };
            skipped.sort_by(|a, b| a.scope.cmp(&b.scope));
            (total, events)
        }
    };

    Ok(LogQueryResult {
        range,
        project_id,
        total,
        offset: plan.offset,
        limit: plan.limit,
        oldest_first: !plan.newest_first,
        events,
        skipped,
    })
}

/// 跨链归并时一条链的游标：按需取页（每次取页都经 [`read_chain`] 临时打开，读完就关），缓冲里是已经取到、还没有输出的行。
struct Cursor {
    chain: ChainRef,
    scope: String,
    /// 这条链上符合条件的事件数（计入 `total`）。
    count: u64,
    buffer: VecDeque<EventSummary>,
    /// 已经取到的最后一行的 `(time, seq)`：下一页从它之后开始。
    last: Option<(String, u64)>,
    /// 这条链已经取完。
    done: bool,
}

impl Cursor {
    fn new(chain: ChainRef, count: u64) -> Self {
        Self {
            scope: chain.scope(),
            chain,
            count,
            buffer: VecDeque::new(),
            last: None,
            done: false,
        }
    }

    /// 回到开头（别的链被移出归并之后从头重新归并）。
    fn rewind(&mut self) {
        self.buffer.clear();
        self.last = None;
        self.done = false;
    }

    /// 缓冲空了就再取一页。
    fn refill(
        &mut self,
        source: &Source,
        filter: &EventFilter<'_>,
        newest_first: bool,
        chunk: u32,
    ) -> Result<(), ChainIssue> {
        if !self.buffer.is_empty() || self.done {
            return Ok(());
        }
        let page = PageSpec {
            newest_first,
            after: self.last.as_ref().map(|(time, seq)| (time.as_str(), *seq)),
            limit: chunk,
            offset: 0,
        };
        let rows = read_chain(source, &self.chain, |view| {
            audit::page_events(view, filter, &page)
        })?;
        if rows.len() < chunk as usize {
            self.done = true;
        }
        if let Some(row) = rows.last() {
            self.last = Some((row.time.clone(), row.seq));
        }
        self.buffer.extend(rows);
        Ok(())
    }
}

/// 归并排序键：（时间，作用域，序号）；最新的在前时整体倒过来。
fn order(a: (&str, &str, u64), b: (&str, &str, u64), newest_first: bool) -> Ordering {
    let ascending = a.cmp(&b);
    if newest_first {
        ascending.reverse()
    } else {
        ascending
    }
}

/// 跨链的一页：每条链按同一个键排序，逐条取最前的那个，先跳过 `offset` 条，再收 `limit` 条。
/// 某条链取页失败时返回（它在 `cursors` 里的下标，原因），由调用方把它移出归并后重来。
fn merge_page(
    source: &Source,
    cursors: &mut [Cursor],
    filter: &EventFilter<'_>,
    plan: &QueryPlan,
) -> Result<Vec<LogEntry>, (usize, ChainIssue)> {
    let wanted = u64::from(plan.offset) + u64::from(plan.limit);
    let chunk = u32::try_from(wanted.clamp(1, MERGE_CHUNK)).unwrap_or(1);
    let mut skipped: u64 = 0;
    let mut out = Vec::new();
    while out.len() < plan.limit as usize {
        for (index, cursor) in cursors.iter_mut().enumerate() {
            cursor
                .refill(source, filter, plan.newest_first, chunk)
                .map_err(|reason| (index, reason))?;
        }
        let best = cursors
            .iter()
            .enumerate()
            .filter_map(|(index, cursor)| cursor.buffer.front().map(|row| (index, cursor, row)))
            .min_by(|(_, a_cursor, a), (_, b_cursor, b)| {
                order(
                    (&a.time, &a_cursor.scope, a.seq),
                    (&b.time, &b_cursor.scope, b.seq),
                    plan.newest_first,
                )
            })
            .map(|(index, _, _)| index);
        let Some(index) = best else {
            break;
        };
        let cursor = &mut cursors[index];
        let Some(row) = cursor.buffer.pop_front() else {
            break;
        };
        if skipped < u64::from(plan.offset) {
            skipped += 1;
            continue;
        }
        out.push(entry_of(&cursor.scope, row));
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// log verify
// ---------------------------------------------------------------------------------------------

fn break_of(reason: BreakReason) -> ContractBreak {
    match reason {
        BreakReason::SeqGap => ContractBreak::SeqGap,
        BreakReason::PrevHashMismatch => ContractBreak::PrevHashMismatch,
        BreakReason::HashMismatch => ContractBreak::HashMismatch,
        BreakReason::MalformedRow => ContractBreak::MalformedRow,
        BreakReason::HeadMismatch => ContractBreak::HeadMismatch,
        BreakReason::CheckpointMismatch => ContractBreak::HeadCheckpointMismatch,
        BreakReason::CheckpointMalformed => ContractBreak::CheckpointMalformed,
        BreakReason::CheckpointRange => ContractBreak::CheckpointRange,
        BreakReason::CheckpointForeignKey => ContractBreak::CheckpointForeignKey,
        BreakReason::CheckpointBadSignature => ContractBreak::CheckpointBadSignature,
    }
}

fn verified(scope: String, verdict: SignedVerdict) -> ChainVerification {
    ChainVerification {
        scope,
        status: if verdict.first_break.is_some() {
            ChainStatus::Broken
        } else {
            ChainStatus::Intact
        },
        events: verdict.events,
        checkpoints: verdict.checkpoints,
        events_after_checkpoint: verdict.events_after_checkpoint,
        first_break: verdict.first_break.map(|found| ChainBreakInfo {
            seq: found.seq,
            reason: break_of(found.reason),
        }),
        issue: None,
    }
}

fn unreadable(scope: String, issue: ChainIssue) -> ChainVerification {
    ChainVerification {
        scope,
        status: ChainStatus::Unreadable,
        events: 0,
        checkpoints: 0,
        events_after_checkpoint: 0,
        first_break: None,
        issue: Some(issue),
    }
}

fn verify(engine: &Engine) -> Result<Reply<LogVerifyReport>, CommandError> {
    let source = Source::open(engine)?;
    // 客户端记录丢了、坏了，同样由加载运行时的那一步说清，它在碰全局库之前就停。
    let load = || load_client(&source.data_dir, &source.master);
    let client = load().or_else(|_| {
        engine.runtime()?;
        load().map_err(|error| CommandError::from(RuntimeError::from(error)))
    })?;
    let public_key = client.signing_public_key();
    let device = DeviceKey {
        key_id: client.fingerprint(),
        public_key: &public_key,
    };
    let mut chains = Vec::new();
    // 一条一条打开、校验、关闭：项目再多也只同时开着一个项目库
    for chain in local_chains(&source)? {
        let scope = chain.scope();
        let result = match open_chain(&source, &chain) {
            Err(error) => unreadable(scope, issue_of(&error)),
            Ok(reader) => match reader.read(|view| audit::verify_signed(view, &scope, &device)) {
                Ok(verdict) => verified(scope, verdict),
                Err(error) => unreadable(scope, issue_of_db(&error)),
            },
        };
        chains.push(result);
    }
    let mut summary = LogVerifySummary {
        chains: u32::try_from(chains.len()).unwrap_or(u32::MAX),
        ..LogVerifySummary::default()
    };
    for chain in &chains {
        match chain.status {
            ChainStatus::Intact => {
                summary.intact += 1;
                if chain.checkpoints == 0 {
                    summary.without_checkpoint += 1;
                }
            }
            ChainStatus::Broken => summary.broken += 1,
            ChainStatus::Unreadable => summary.unreadable += 1,
        }
    }
    let report = LogVerifyReport {
        device_key_id: client.fingerprint().to_string(),
        chains,
        summary,
    };
    if summary.broken == 0 && summary.unreadable == 0 {
        return Ok(Reply::ok(report));
    }
    let error = ErrorInfo {
        advice: None,
        code: ErrorCode::Integrity,
        message: format!(
            "审计链校验未通过：{} 条链有断点，{} 条链打不开（共 {} 条）",
            summary.broken, summary.unreadable, summary.chains
        ),
        hint: Some(
            "结果里列出了每条链的第一处断点（序号与原因）：从未经篡改的备份恢复对应的库，或保留现场交给负责审计的人核查；\
             打不开的链运行 clairmap doctor 查看详情"
                .to_string(),
        ),
    };
    Ok(Reply::failed(report, error))
}

/// 测试挂钩（每个线程各一个）：让某条链的第几次读取失败。同时开着的项目库个数在数据库层统计（`infra::db::live`），
/// 不在这里：只在 [`read_chain`] 里计数，测不到它之外同时打开的库。
#[cfg(test)]
pub(super) mod test_hooks {
    use std::cell::RefCell;

    thread_local! {
        static FAIL_READ: RefCell<Vec<(String, u32)>> = const { RefCell::new(Vec::new()) };
    }

    /// 从现在起，作用域为 `scope` 的链的第 `nth` 次读取（从 1 起）失败（原因为完整性错误），只生效一次。可以同时安排几条链。
    pub(in crate::commands) fn fail_read_of(scope: &str, nth: u32) {
        FAIL_READ.with(|slots| slots.borrow_mut().push((scope.to_string(), nth)));
    }

    pub(super) fn take_read_failure(scope: &str) -> bool {
        FAIL_READ.with(|slots| {
            let mut slots = slots.borrow_mut();
            let Some(index) = slots.iter().position(|(wanted, _)| wanted == scope) else {
                return false;
            };
            slots[index].1 = slots[index].1.saturating_sub(1);
            let hit = slots[index].1 == 0;
            if hit {
                slots.remove(index);
            }
            hit
        })
    }
}
