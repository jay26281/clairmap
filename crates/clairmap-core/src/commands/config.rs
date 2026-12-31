//! 配置命令：`config get`、`config set`、`config unset`、`config list`
//! （ARC-013 的全局文件层与本机层面的读取、SEC-012、LOG-001；规则全文见 docs/specs/command-api.md 第 11 节）。
//!
//! 配置值只按本机层面计算（缺省、数据目录里的 `config.toml`、环境变量 `CLAIRMAP_…`），不需要主密钥与全局库
//! （所以不会触发初始化）；输出给出每个键的来源层。项目层的命令在 `commands/project.rs`（`project config-set` / `config-unset`）。
//! 写入要记审计事件，所以需要全局状态（`needs_state`）：
//!
//! - 修改 `display.mask_secrets`（遮挡模式，SEC-012）记 `mask_mode_change`，`detail = {key, enabled}`；
//! - 其他键记 `config_change`，`detail = {key}`——**只记键名，不记值**（值可能是路径或模式）；
//! - 例外：`sandbox.min_level` 与数据库内存保护记 `detail = {key, old, new}`（不敏感；没有设置时记 `unset`）。
//!
//! 数据库内存保护（D202）：命令认两个名字，文件只认老键，互为相反；把开着的关回去（`set` 与 `unset`、两个名字都算）
//! 要人亲自确认，取到锁以后按文件里当时的值再核对一次。
//!
//! `sandbox.min_level`（sandbox.md 第 5.5 节）：只认全局文件；把它设为 L0 的 `config set` 带“适配层不得代为确认”的标记
//! （[`CommandSpec::human_confirm`]），由引擎检查；环境里有不生效的 `CLAIRMAP_SANDBOX_MIN_LEVEL` 时，涉及这个键的命令与
//! `config list` 给一条提醒（一次性提示，不含变量的值）。
//!
//! 写入的顺序是**先审计后出效果**（ADR-0028 第 4 条）：
//!
//! 1. 取数据目录的生命周期锁（与项目命令同一把），直到文件替换完才放开：读-改-写与其他进程互相串行，
//!    不会拿手里的旧内容盖掉别人刚打开的保护；
//! 2. 读出文件、核对人工确认、改，把将要写入的字节按读取的规则重新解析一遍，再写进同目录的临时文件（`config::stage`，
//!    目标文件原样不动），然后提交审计事件。准备或审计失败时临时文件删除，配置没有任何变化（LOG-003）；
//! 3. 事件提交之后才原子地改名替换，再尽力同步父目录。替换失败则补记一条 `failure` 事件（`detail.error_class = "replace_failed"`）并报错。
//!
//! 所以不存在“配置已经变了而没有审计”的窗口；进程恰好在第 2、3 步之间被杀时，留下的是“有事件而没有效果”（对审计是安全的方向），
//! 重新执行同一条命令即可。

use clairmap_contracts::audit::{AuditAction, Via};
use clairmap_contracts::cli::ErrorCode;
use clairmap_contracts::config_cmd::{
    ConfigChangeResult, ConfigEntry, ConfigGetParams, ConfigList, ConfigListParams,
    ConfigSetParams, ConfigUnsetParams,
};
use serde_json::{Value, json};

use super::project::{LOCK_TIMEOUT, command_error as project_command_error};
use super::{
    ArgSpec, CommandError, CommandSpec, Confirmation, Consent, Effect, Example, Group, Reply,
};
use crate::Engine;
use crate::config::{self, ConfigError, KeyInfo, MASK_SECRETS_KEY, MIN_LEVEL_KEY, Resolved};
use crate::infra::db::{AuditDetail, OpSpec, WriteError};
use crate::modules::project::LifecycleLock;
use crate::runtime::Runtime;

pub(super) const MASK_SCOPE_NOTICE: &str =
    "查看受 display.mask_secrets 影响的命令：clairmap config set --help";

/// 命令组。
pub(super) const GROUPS: &[Group] = &[Group {
    name: "config",
    summary: "配置：查看与修改全局配置文件 config.toml 里的键",
}];

const GET_ARGS: &[ArgSpec] = &[ArgSpec::positional(
    "key",
    "键",
    "配置键，如 display.mask_secrets；config list 列出全部键",
)
.required()];

const SET_ARGS: &[ArgSpec] = &[
    ArgSpec::positional("key", "键", "配置键，如 display.mask_secrets").required(),
    ArgSpec::positional(
        "value",
        "值",
        "新的值：布尔写 true 或 false，整数写十进制数，枚举写可选值之一，列表写 TOML 数组",
    )
    .required(),
];

const UNSET_ARGS: &[ArgSpec] =
    &[ArgSpec::positional("key", "键", "要恢复为缺省值的配置键，如 sandbox.min_level").required()];

/// 配置命令的定义，顺序即完整帮助中的顺序。
pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::engine(
            "config.get",
            "查看一个配置键在本机层面的生效值，项目层用 project show 查看",
            |engine, params: ConfigGetParams| get(engine, &params).map(Reply::ok),
        )
        .args(GET_ARGS)
        .examples(&[
            Example {
                note: "查看本机层面的遮挡设置",
                command: "clairmap config get display.mask_secrets",
            },
            Example {
                note: "以 JSON 输出（含类型、是否显式设置与说明）",
                command: "clairmap config get sandbox.min_level --json",
            },
        ])
        .effect(Effect::ReadOnly)
        .sample(sample_get),
        CommandSpec::engine_with_consent(
            "config.set",
            "设置一个配置键的值（写入前按 Schema 校验，未知键报错）",
            |engine, params: ConfigSetParams, consent| set(engine, &params, consent).map(Reply::ok),
        )
        .args(SET_ARGS)
        .examples(&[
            Example {
                note: "在本机层面开启遮挡模式（切换会记入审计，覆盖范围见上方清单）",
                command: "clairmap config set display.mask_secrets true",
            },
            Example {
                note: "设置最低沙箱等级",
                command: "clairmap config set sandbox.min_level L2",
            },
            Example {
                note: "设置排除的文件模式（TOML 数组）",
                command: r#"clairmap config set import.exclude '["*.tmp", "~$*"]'"#,
            },
        ])
        .effect(Effect::Write)
        .audit(&[AuditAction::ConfigChange, AuditAction::MaskModeChange])
        .needs_state()
        .human_confirm(confirm_set)
        .sample(sample_set),
        CommandSpec::engine_with_consent(
            "config.unset",
            "删除一个配置键的设置，恢复缺省值",
            |engine, params: ConfigUnsetParams, consent| {
                unset(engine, &params, consent).map(Reply::ok)
            },
        )
        .args(UNSET_ARGS)
        .examples(&[Example {
            note: "恢复最低沙箱等级的缺省值",
            command: "clairmap config unset sandbox.min_level",
        }])
        .effect(Effect::Write)
        .audit(&[AuditAction::ConfigChange, AuditAction::MaskModeChange])
        .needs_state()
        .human_confirm(confirm_unset)
        .sample(sample_unset),
        CommandSpec::engine(
            "config.list",
            "列出本机层面的配置键、生效值与是否显式设置，项目层用 project show 查看",
            |engine, _: ConfigListParams| list(engine).map(Reply::ok),
        )
        .examples(&[
            Example {
                note: "列出全部配置",
                command: "clairmap config list",
            },
            Example {
                note: "以 JSON 输出",
                command: "clairmap config list --json",
            },
        ])
        .effect(Effect::ReadOnly),
    ]
}

// ---------------------------------------------------------------------------------------------
// 设为 L0 的人工确认（sandbox.md 第 5.5 节）
// ---------------------------------------------------------------------------------------------

/// 把最低沙箱等级设为 L0 前给人看的说明：将失去哪些保护、网络隔离不受影响、怎么改回。
pub(crate) const MIN_LEVEL_L0_CONFIRM_TEXT: &str = "将把最低沙箱等级 sandbox.min_level 设为 L0（缺省 L1）。\n\
     设为 L0 后，本机的沙箱缺少必备能力、或完全没有读隔离时，解析不再被拒绝，而是在降级的沙箱里照常运行，可能失去：\n\
     \x20 - 读隔离：解析不可信文件的进程可能读到本机的其他文件；\n\
     \x20 - 写、进程、回收、资源与启动卫生这些必备隔离里本机缺的那几项；\n\
     \x20 - 崩溃转储的防护：解析进程崩溃时留下的转储可能含明文。\n\
     网络隔离不受影响：网络自检不通过时，设为 L0 也不会解析。实际施加的仍是本机拿得到的最高等级；\
     等级低于 L2 时每次解析都会警告，clairmap doctor 也会报告。\n\
     随时可以用 clairmap config set sandbox.min_level L1 改回，改回不需要确认。";

const MEMORY_PROTECTION_CONFIRM_TEXT: &str = "关闭以后，处理资料会变快，但解密后的内容和打开数据库的密钥，可能被系统写到硬盘上（交换文件、休眠文件、程序崩溃时的记录）。数据库文件照旧加密存放，但拿到这块硬盘的人要是恢复出密钥，就能打开整个数据库。建议打开系统盘加密，并关闭休眠。下一条命令或重启界面后生效。";

fn confirm_set(engine: &Engine, raw: &Value) -> Result<Option<Confirmation>, CommandError> {
    let Ok(params) = serde_json::from_value::<ConfigSetParams>(raw.clone()) else {
        return Ok(None);
    };
    let Ok(info) = config::find_key(&params.key) else {
        return Ok(None);
    };
    let parsed = config::parse_value(info, &params.value);
    if info.is_database_memory_protection() {
        check_local_human_entry(engine, info)?;
        let Ok(value) = parsed else { return Ok(None) };
        return confirm_memory_protection(engine, &Change::set(info, value), raw);
    }
    match (info.path.as_str(), parsed) {
        (config::MCP_PLAINTEXT_KEY, Ok(toml::Value::Boolean(true))) => {
            if engine.via != Via::Cli {
                return Err(CommandError::new(ErrorCode::Denied, "请在本机终端启用 MCP"));
            }
            Ok(Some(Confirmation {
                text: "数据将以明文提供给所连接的客户端。若客户端使用云端模型，客户端可能将明文发往云端。".into(),
                params: json!({ "key": config::MCP_PLAINTEXT_KEY, "value": "true" }),
            }))
        }
        (MIN_LEVEL_KEY, Ok(toml::Value::String(level))) if level == "L0" => {
            Ok(Some(Confirmation {
                text: MIN_LEVEL_L0_CONFIRM_TEXT.to_string(),
                params: json!({ "key": MIN_LEVEL_KEY, "value": "L0" }),
            }))
        }
        _ => Ok(None),
    }
}

fn confirm_unset(engine: &Engine, raw: &Value) -> Result<Option<Confirmation>, CommandError> {
    let Ok(params) = serde_json::from_value::<ConfigUnsetParams>(raw.clone()) else {
        return Ok(None);
    };
    let Ok(info) = config::find_key(&params.key) else {
        return Ok(None);
    };
    if !info.is_database_memory_protection() {
        return Ok(None);
    }
    check_local_human_entry(engine, info)?;
    confirm_memory_protection(engine, &Change::Unset, raw)
}

fn confirm_memory_protection(
    engine: &Engine,
    change: &Change,
    params: &Value,
) -> Result<Option<Confirmation>, CommandError> {
    let file =
        config::load(&engine.locations()?.data_dir.path).map_err(|error| command_error(&error))?;
    Ok(change.turns_protection_off(&file).then(|| Confirmation {
        text: MEMORY_PROTECTION_CONFIRM_TEXT.to_string(),
        params: params.clone(),
    }))
}

/// 环境里有不生效的 `CLAIRMAP_SANDBOX_MIN_LEVEL` 时，把提醒放进引擎的一次性提示队列（sandbox.md 第 5.5 节）。
fn remind_min_level_env(engine: &Engine, resolved: &Resolved) {
    if let Some(notice) = resolved.min_level_env_notice() {
        engine.push_notices(vec![notice]);
    }
}

// ---------------------------------------------------------------------------------------------
// 一致性测试用的示例参数
// ---------------------------------------------------------------------------------------------

fn sample_get(_engine: &Engine, _scratch: &std::path::Path) -> Value {
    json!({ "key": MASK_SECRETS_KEY })
}

fn sample_set(_engine: &Engine, _scratch: &std::path::Path) -> Value {
    json!({ "key": MASK_SECRETS_KEY, "value": "true" })
}

/// 先设置再删除：删除一个没有设置过的键不改变任何东西，也就没有事件。
fn sample_unset(engine: &Engine, _scratch: &std::path::Path) -> Value {
    let _ = engine.run_command(
        "config.set",
        json!({ "key": "sandbox.min_level", "value": "L2" }),
    );
    json!({ "key": "sandbox.min_level" })
}

// ---------------------------------------------------------------------------------------------
// 错误
// ---------------------------------------------------------------------------------------------

pub(super) fn command_error(error: &ConfigError) -> CommandError {
    let (code, hint) = match error {
        ConfigError::UnknownKey { .. } | ConfigError::NotALeaf { .. } => {
            (ErrorCode::Usage, "运行 clairmap config list 查看全部配置键")
        }
        ConfigError::Reserved { .. } => (
            ErrorCode::Usage,
            "用 --key-dir、--data-dir 或环境变量 CLAIRMAP_KEY_DIR、CLAIRMAP_DATA_DIR 指定",
        ),
        ConfigError::InvalidValue { .. } => (
            ErrorCode::Usage,
            "运行 clairmap config get <键> --json 查看该键的类型与可选值",
        ),
        ConfigError::BadFile { .. } => (
            ErrorCode::Usage,
            "按提示修正该文件，或把它移走后重新运行（移走会恢复全部缺省值，数据库内存保护也会回到默认的关）",
        ),
        ConfigError::Io { .. } => (ErrorCode::Internal, "检查数据目录的权限与磁盘空间"),
        ConfigError::InvalidEnv { .. } => (
            ErrorCode::Usage,
            "按配置键的类型改正这个环境变量，或删除它（clairmap config get <键> --json 查看类型与可选值）",
        ),
        ConfigError::NotProjectKey { .. } => (
            ErrorCode::Usage,
            "本机的设置用 clairmap config set <键> <值>；clairmap project show 查看项目层已设置的键",
        ),
        ConfigError::BadProjectValue { .. } => (
            ErrorCode::Usage,
            "用 clairmap project config-unset <键> 删除这个项目层设置，或升级程序",
        ),
    };
    CommandError::new(code, error.to_string()).with_hint(hint)
}

/// 写事务的失败转为命令错误：业务错误按配置错误处理；审计写入失败说明操作未生效。
pub(super) fn write_failure(error: WriteError<ConfigError>) -> CommandError {
    match error {
        WriteError::Op(op) => command_error(&op),
        WriteError::OpAndAudit { op, .. } => command_error(&op),
        WriteError::Audit(audit) => {
            CommandError::new(ErrorCode::Internal, format!("{audit}；配置没有改变"))
                .with_hint("运行 clairmap doctor 检查全局库")
        }
        WriteError::Db(db) => crate::runtime::database_error(&db, "全局库"),
    }
}

// ---------------------------------------------------------------------------------------------
// 命令实现
// ---------------------------------------------------------------------------------------------

/// 本机层面的配置（缺省 → 全局文件 → 环境变量）：不读全局库，所以不需要状态。
fn local(engine: &Engine, data_dir: &std::path::Path) -> Result<Resolved, CommandError> {
    config::resolve(data_dir, engine.env(), None).map_err(|error| command_error(&error))
}

fn get(engine: &Engine, params: &ConfigGetParams) -> Result<ConfigEntry, CommandError> {
    let info = config::find_key(&params.key).map_err(|error| command_error(&error))?;
    let locations = engine.locations()?;
    let resolved = local(engine, &locations.data_dir.path)?;
    if info.path == MIN_LEVEL_KEY {
        remind_min_level_env(engine, &resolved);
    }
    Ok(resolved.entry(info))
}

impl Engine {
    /// 人读提示使用的项目层信息。只查已有的注册表，打不开时仍可照常显示本机配置。
    pub fn current_project_has_mask_setting(&self) -> bool {
        let (mask, used_db) = crate::infra::db::capture_database_access(|| {
            self.locations()
                .ok()
                .and_then(|locations| crate::runtime::open_search_registry(&locations).ok())
                .and_then(|(_, registry)| {
                    crate::modules::project::search_current(&registry, None).ok()
                })
                .is_some_and(|project| {
                    project
                        .values
                        .iter()
                        .any(|(key, _)| key == MASK_SECRETS_KEY)
                })
        });
        if used_db {
            self.remind_memory_protection_fallback();
        }
        mask
    }
}

fn list(engine: &Engine) -> Result<ConfigList, CommandError> {
    let locations = engine.locations()?;
    let resolved = local(engine, &locations.data_dir.path)?;
    remind_min_level_env(engine, &resolved);
    Ok(ConfigList {
        path: resolved.file.path.display().to_string(),
        exists: resolved.file.exists(),
        entries: config::catalog()
            .iter()
            .map(|info| resolved.entry(info))
            .collect(),
    })
}

#[cfg(test)]
thread_local! {
    /// 测试：写之前把保护那一项弄丢，看核对拦不拦得住。
    pub(super) static DROP_PROTECTION_BEFORE_WRITE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// 先按读取的规则核对将要写入的内容：写出一份自己读不回来的文件，下次启动就不知道该开还是该关。
/// `protection` 是改完以后应有的数据库内存保护设置（没设过是 `None`），对不上就不写。
fn prepare(
    path: std::path::PathBuf,
    table: &toml::Table,
    protection: Option<bool>,
) -> Result<config::Loaded, CommandError> {
    let text = config::render(table);
    let prepared = config::decode_file(path, Some(text.into_bytes())).map_err(|error| {
        CommandError::usage(format!("改完以后的配置不能用（{error}）；没有改动配置"))
            .with_hint("把这一项的值改小，或先删掉不用的设置，再重新运行")
    })?;
    if prepared.config.performance.database_memory_protection() != protection {
        return Err(CommandError::new(
            ErrorCode::Internal,
            "配置写入前的数据库内存保护核对失败，配置没有改变",
        ));
    }
    Ok(prepared)
}

/// 要对配置表做的修改。
enum Change {
    Set(toml::Value),
    Unset,
}

impl Change {
    fn set(info: &KeyInfo, value: toml::Value) -> Self {
        let value = match (info.path.as_str(), value) {
            (config::DATABASE_MEMORY_PROTECTION_KEY, toml::Value::Boolean(enabled)) => {
                toml::Value::Boolean(!enabled)
            }
            (_, value) => value,
        };
        Self::Set(value)
    }

    fn memory_protection(&self) -> Option<bool> {
        match self {
            Self::Set(value) => value.as_bool().map(|disabled| !disabled),
            Self::Unset => None,
        }
    }

    fn turns_protection_off(&self, file: &config::Loaded) -> bool {
        file.config.performance.database_memory_protection() == Some(true)
            && self.memory_protection() != Some(true)
    }
}

fn set(
    engine: &Engine,
    params: &ConfigSetParams,
    consent: Consent,
) -> Result<ConfigChangeResult, CommandError> {
    let info = config::find_key(&params.key).map_err(|error| command_error(&error))?;
    if info.is_reserved() {
        return Err(command_error(&ConfigError::Reserved {
            key: info.path.clone(),
        }));
    }
    let value = config::parse_value(info, &params.value).map_err(|error| command_error(&error))?;
    let result = change(engine, info, &Change::set(info, value), consent)?;
    if info.path == MASK_SECRETS_KEY && engine.via == Via::Cli {
        engine.push_notices(vec![MASK_SCOPE_NOTICE.to_string()]);
    }
    Ok(result)
}

fn check_local_human_entry(engine: &Engine, info: &KeyInfo) -> Result<(), CommandError> {
    if info.path == config::MCP_PLAINTEXT_KEY && engine.via != Via::Cli {
        return Err(CommandError::new(
            ErrorCode::Denied,
            "MCP 确认状态只能在本机终端修改",
        ));
    }
    if info.is_database_memory_protection() && !matches!(engine.via, Via::Cli | Via::Gui) {
        return Err(CommandError::new(
            ErrorCode::Denied,
            "数据库内存保护只能在本机命令行或界面的设置中修改",
        ));
    }
    Ok(())
}

fn unset(
    engine: &Engine,
    params: &ConfigUnsetParams,
    consent: Consent,
) -> Result<ConfigChangeResult, CommandError> {
    let info = config::find_key(&params.key).map_err(|error| command_error(&error))?;
    change(engine, info, &Change::Unset, consent)
}

/// 全局文件里最低沙箱等级的值（`L0`–`L3`），没有设置时为 `unset`（审计用；表已按契约校验，只可能是这几个值）。
fn level_text(table: &toml::Table, info: &KeyInfo) -> String {
    config::layer_value(table, info)
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_else(|| "unset".to_string())
}

/// 审计以正向值记录显式的设置，没设为 unset。
fn memory_protection_detail(
    detail: AuditDetail,
    key: &'static str,
    enabled: Option<bool>,
) -> AuditDetail {
    match enabled {
        Some(enabled) => detail.flag(key, enabled),
        None => detail.label(key, "unset"),
    }
}

fn apply(table: &mut toml::Table, info: &KeyInfo, change: &Change) -> bool {
    match change {
        Change::Set(value) => config::apply_set(table, info, value.clone()),
        Change::Unset => config::apply_unset(table, info),
    }
}

/// 文件替换失败后补记的失败事件：与成功事件同一个动作与键，`error_class` 说明失败在哪一步。记不上时返回 `false`。
fn record_replace_failure(runtime: &Runtime, action: AuditAction, key: &str) -> bool {
    let spec = OpSpec::new(action, runtime.via).detail(
        AuditDetail::new()
            .id("key", key)
            .label("error_class", "replace_failed"),
    );
    runtime
        .global
        .write_recording_failure(spec, |_tx| Ok::<(), ConfigError>(()))
        .is_ok()
}

/// 写入一个键的修改（`set` 与 `unset` 共用）：没有变化时不写文件、不记审计事件。顺序见模块文档：先审计后出效果。
fn change(
    engine: &Engine,
    info: &KeyInfo,
    change: &Change,
    consent: Consent,
) -> Result<ConfigChangeResult, CommandError> {
    check_local_human_entry(engine, info)?;
    let runtime = engine.runtime()?;
    let data_dir = &runtime.locations.data_dir.path;
    // 一直拿到函数返回（文件已经替换完）才放开，见模块文档第 1 步。
    let _lock = LifecycleLock::acquire(data_dir, LOCK_TIMEOUT).map_err(project_command_error)?;
    let resolved = local(engine, data_dir)?;
    if info.path == MIN_LEVEL_KEY {
        remind_min_level_env(engine, &resolved);
    }

    let protection = info.is_database_memory_protection();
    if protection && change.turns_protection_off(&resolved.file) && consent != Consent::Human {
        return Err(
            CommandError::usage("关闭数据库内存保护须由人亲自确认；没有改动配置")
                .with_hint("请重试并确认关闭"),
        );
    }
    let mut table = resolved.file.table.clone();
    if !apply(&mut table, info, change) {
        return Ok(ConfigChangeResult {
            entry: resolved.entry(info),
            changed: false,
        });
    }

    let old_protection = resolved
        .file
        .config
        .performance
        .database_memory_protection();
    let expected_protection = if protection {
        change.memory_protection()
    } else {
        old_protection
    };
    let path = resolved.file.path.clone();
    #[cfg(test)]
    if DROP_PROTECTION_BEFORE_WRITE.get() {
        table.remove("performance");
    }
    let prepared = prepare(path.clone(), &table, expected_protection)?;
    let after = config::resolve_file(prepared, engine.env(), None)
        .map_err(|error| command_error(&error))?;
    let staged = config::stage(
        &path,
        after.file.original.as_deref().expect("已校验写入内容"),
    )
    .map_err(|source| {
        command_error(&ConfigError::Io {
            path: path.clone(),
            source,
        })
    })?;

    let action = if info.path == MASK_SECRETS_KEY {
        AuditAction::MaskModeChange
    } else {
        AuditAction::ConfigChange
    };
    let key = if protection {
        config::DATABASE_MEMORY_PROTECTION_KEY
    } else {
        &info.path
    };
    let mut detail = AuditDetail::new().id("key", key);
    if info.path == MASK_SECRETS_KEY {
        detail = detail.flag("enabled", after.file.config.display.mask_secrets);
    } else if info.path == MIN_LEVEL_KEY {
        detail = detail
            .id("old", &level_text(&resolved.file.table, info))
            .id("new", &level_text(&after.file.table, info));
    } else if protection {
        detail = memory_protection_detail(detail, "old", old_protection);
        detail = memory_protection_detail(detail, "new", expected_protection);
    }
    runtime
        .global
        .write(OpSpec::new(action, runtime.via).detail(detail), |_| {
            Ok::<(), ConfigError>(())
        })
        .map_err(write_failure)?;

    // 事件已经提交：现在才让修改生效。
    if let Err(source) = staged.commit() {
        let recorded = record_replace_failure(&runtime, action, key);
        return Err(CommandError::new(
            ErrorCode::Internal,
            format!(
                "配置文件 {} 没能替换：{source}；配置没有改变{}",
                path.display(),
                if recorded {
                    "，审计里已补记这次失败"
                } else {
                    "，且补记失败事件也没有成功（审计里这条事件的结果不可信）"
                }
            ),
        )
        .with_hint(
            "检查该文件的权限，以及是否被其他程序占用（杀毒软件、编辑器），然后重新运行同一条命令",
        ));
    }
    Ok(ConfigChangeResult {
        entry: after.entry(info),
        changed: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::test_support::Env;

    /// 要写的内容和应有的保护设置对不上：三种设置两两之间都要认得出，尤其“没设过”和“关”。
    #[test]
    fn sec_007_a_rewrite_that_changes_the_protection_setting_by_accident_is_refused() {
        let states = [
            (None, ""),
            (Some(true), "[performance]\nhigh_throughput = false\n"),
            (Some(false), "[performance]\nhigh_throughput = true\n"),
        ];
        for (written, text) in states {
            let table: toml::Table = text.parse().unwrap();
            for (expected, _) in states {
                let result = prepare("config.toml".into(), &table, expected);
                if written == expected {
                    assert!(result.is_ok(), "{expected:?}");
                } else {
                    let error = result.unwrap_err();
                    assert_eq!(error.code, ErrorCode::Internal, "{written:?} {expected:?}");
                    assert!(error.message.contains("配置没有改变"));
                }
            }
        }
    }

    #[test]
    fn sec_007_the_locked_change_rechecks_consent_after_another_writer_enables_protection() {
        let env = Env::new();
        let key = config::DATABASE_MEMORY_PROTECTION_KEY;
        let engine = env.engine();
        let unset = json!({"key": key});
        assert!(
            engine
                .human_confirmation("config.unset", &unset)
                .unwrap()
                .is_none()
        );
        env.engine()
            .run_command("config.set", json!({"key": key, "value": "true"}))
            .unwrap();

        // 直接进入已经过适配层预检的处理函数，模拟另一写入夹在预检和取锁之间。
        let info = config::find_key(key).unwrap();
        let result = change(&engine, info, &Change::Unset, Consent::None);
        assert_eq!(result.unwrap_err().code, ErrorCode::Usage);
        let file = config::load(&env.data_dir()).unwrap();
        assert_eq!(
            file.config.performance.database_memory_protection(),
            Some(true)
        );
        let changes =
            crate::modules::audit::list_events(&engine.runtime().unwrap().global).unwrap();
        assert_eq!(
            changes
                .iter()
                .filter(|event| event.action == "config_change")
                .count(),
            1
        );
    }
}
