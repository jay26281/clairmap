//! 模型配置（LLM-001、LLM-002、LLM-006；ADR-0041 D107–D109）：加入、列出、查看、设默认、删除、写回测试结果。
//!
//! - 配置在全局库（本机、跨项目）；**API Key 只经标准输入或环境变量**交给核心（命令层取），存进加密的全局库，不进审计细节、
//!   日志、错误信息与命令输出（输出只有 `has_api_key`）；
//! - 去向类别（`kind`）没有声明时按 Base URL 现在解析到的地址推断：全是回环 → `local`；有私有地址、没有公网地址 → `self-hosted`；
//!   有公网地址 → 要求用 `--kind` 声明（`self-hosted` 或 `online`）。自托管配置不需要授权就能用（D107）；
//! - 档位：在线服务固定为 4 档；本地与自托管的档位由 `llm test` 的探测写入，也可以用 `--tier` 指定（来源记 `manual`）；
//! - 每次变更在全局链记一条 `llm_config_change`（`op`、`config`、`kind`；没有 Key 与 URL）。

use std::fmt;

use clairmap_contracts::audit::{AuditAction, Via};
use clairmap_contracts::cli::CommandAdvice;
use clairmap_contracts::llm_cmd::{
    AddressClass, LlmConfigAddParams, LlmConfigAddResult, LlmConfigChangeResult, LlmConfigDetail,
    LlmConfigList, LlmConfigView, LlmKind, LlmSpeed, LlmWarning, ResourceLevel, TIER_MAX,
    TierInput, TierSource,
};
use zeroize::Zeroizing;

use super::gate::{self, InferError};
use super::net::url::{self, Endpoint};
use super::store::global::{self as store, ConfigRow, NewConfig, TestOutcome};
use super::store::text;
use crate::infra::db::{AuditDetail, Db, DbError, OpError, OpSpec, Query, SqlError, WriteError};
use crate::infra::ids::uuid_v7;
use crate::modules::ingest::rfc3339_hlc;

/// 配置名的长度上限。
pub(crate) const NAME_MAX: usize = 64;
/// API Key 的字节上限。
pub(crate) const API_KEY_MAX: usize = 4096;

/// 本模块的失败（文字写死或只含配置名，不含 Key、URL 之外的秘密）。
#[derive(Debug)]
pub(crate) enum LlmError {
    /// 参数不合规：`USAGE`。
    Usage(String),
    /// 找不到配置、文档或任务：`NOT_FOUND`。
    NotFound(String),
    /// 冲突（同名配置已存在、ID 前缀含糊、队列正被别的进程消费）：`CONFLICT`。
    Conflict(String),
    /// 出机闸门拒绝：`DENIED`（审计结果 `denied`，`error_class` 是闸门的类别，如 `gate_online`）。
    Denied {
        class: &'static str,
        message: String,
    },
    /// 连不上或服务出错（`llm test`）：`UNAVAILABLE`。
    Unavailable(String),
    /// 库操作失败。带着原来的错误：坏页、读写不了、被占用的说法不同。
    Store(DbError),
    /// 审计写不成、取不到随机数等：`INTERNAL`。
    Db(String),
}

impl fmt::Display for LlmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Usage(text)
            | Self::NotFound(text)
            | Self::Conflict(text)
            | Self::Denied { message: text, .. }
            | Self::Unavailable(text)
            | Self::Db(text) => f.write_str(text),
            Self::Store(error) => write!(f, "库操作失败：{error}"),
        }
    }
}

impl std::error::Error for LlmError {}

impl From<SqlError> for LlmError {
    fn from(error: SqlError) -> Self {
        Self::Store(DbError::Sql(error))
    }
}

impl From<DbError> for LlmError {
    fn from(error: DbError) -> Self {
        Self::Store(error)
    }
}

impl From<WriteError<LlmError>> for LlmError {
    fn from(error: WriteError<LlmError>) -> Self {
        match error {
            WriteError::Op(error) | WriteError::OpAndAudit { op: error, .. } => error,
            WriteError::Audit(error) => Self::Db(format!("{error}；操作未生效")),
            WriteError::Db(error) => Self::Store(error),
        }
    }
}

impl OpError for LlmError {
    fn outcome(&self) -> clairmap_contracts::audit::Outcome {
        match self {
            Self::Denied { .. } => clairmap_contracts::audit::Outcome::Denied,
            _ => clairmap_contracts::audit::Outcome::Failure,
        }
    }

    fn error_class(&self) -> &'static str {
        match self {
            Self::Usage(_) => "usage",
            Self::NotFound(_) => "not_found",
            Self::Conflict(_) => "conflict",
            Self::Denied { class, .. } => class,
            Self::Unavailable(_) => "unavailable",
            Self::Store(DbError::Sql(error)) => error.error_class(),
            Self::Store(_) | Self::Db(_) => "db_error",
        }
    }
}

/// 配置名合规：1–64 个 `[A-Za-z0-9._-]`，以字母或数字开头。
pub(crate) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= NAME_MAX
        && name.starts_with(|c: char| c.is_ascii_alphanumeric())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

fn check_name(name: &str) -> Result<(), LlmError> {
    if valid_name(name) {
        Ok(())
    } else {
        Err(LlmError::Usage(
            "配置名只能用字母、数字、点、下划线与连字符（1–64 个字符，以字母或数字开头）".into(),
        ))
    }
}

/// API Key 合规：1–4096 字节的可打印 ASCII，不含空白（它要放进请求头）。
pub(crate) fn check_api_key(key: &str) -> Result<(), LlmError> {
    if key.is_empty() || key.len() > API_KEY_MAX || !key.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return Err(LlmError::Usage(
            "API Key 必须是 1–4096 个可打印的 ASCII 字符，不含空白".into(),
        ));
    }
    Ok(())
}

/// 读取兼容的能力档整数或带资源后缀的档位名。
pub(crate) fn parse_tier(
    kind: LlmKind,
    input: Option<&TierInput>,
) -> Result<Option<(u8, Option<ResourceLevel>)>, LlmError> {
    let Some(input) = input else { return Ok(None) };
    let pair = match input {
        TierInput::Ability(tier) => Some((*tier, None)),
        TierInput::Label(label) => match label.as_bytes() {
            [tier @ b'0'..=b'4'] => Some((*tier - b'0', None)),
            [tier @ b'0'..=b'4', suffix] => {
                let level = match suffix {
                    b'A' => Some(ResourceLevel::A),
                    b'B' => Some(ResourceLevel::B),
                    b'C' => Some(ResourceLevel::C),
                    _ => None,
                };
                level.map(|level| (*tier - b'0', Some(level)))
            }
            _ => None,
        },
    };
    pair.filter(|(tier, resource)| {
        if kind == LlmKind::Online {
            *tier == TIER_MAX && resource.is_none()
        } else {
            (1..TIER_MAX).contains(tier)
        }
    })
    .map(Some)
    .ok_or_else(|| {
        LlmError::Usage(if kind == LlmKind::Online {
            "在线服务固定为 4 档，只能手动指定 4 档，也可以留空".into()
        } else {
            "本地与自托管只能指定 1–3 档，可附资源级 A、B 或 C（如 2B）".into()
        })
    })
}

/// 行 → 契约视图。
pub(crate) fn view(row: &ConfigRow) -> LlmConfigView {
    let speed = match (row.prompt_mtps, row.generate_mtps) {
        (Some(prompt), Some(generate)) => Some(LlmSpeed {
            prompt_tps: prompt as f64 / 1000.0,
            generate_tps: generate as f64 / 1000.0,
        }),
        _ => None,
    };
    LlmConfigView {
        config_id: Some(row.config_id.clone()),
        name: row.name.clone(),
        protocol: row.protocol,
        base_url: row.base_url.clone(),
        model: row.model.clone(),
        kind: row.kind,
        kind_declared: row.kind_declared,
        tier: row.tier,
        resource_level: row.resource_level,
        relations_admitted: row.relations_admitted,
        concurrency: row.concurrency,
        prefix_cache: row.prefix_cache,
        thinking: row.thinking.map(|value| text(&value)),
        tier_source: row.tier_source,
        structured: row.structured,
        speed,
        context_tokens: row
            .context_tokens
            .and_then(|tokens| u32::try_from(tokens).ok()),
        has_api_key: row.has_api_key,
        is_default: row.is_default,
        created_at: rfc3339_hlc(row.created_hlc),
        tested_at: row.tested_hlc.map(rfc3339_hlc),
    }
}

/// 配置的 Base URL（存的是规范化后的文本，重新解析一次）。
pub(crate) fn endpoint(row: &ConfigRow) -> Result<Endpoint, LlmError> {
    url::parse(&row.base_url).map_err(|error| LlmError::Usage(error.message().into()))
}

/// 现在解析到的第一个可连地址的类别（给提醒用；解析不了为 `None`）。
pub(crate) fn current_address(endpoint: &Endpoint) -> Option<AddressClass> {
    super::net::dest::resolve(endpoint)
        .ok()
        .and_then(|resolved| {
            resolved.into_iter().find_map(|(_, class)| match class {
                super::net::dest::Class::Reachable(class) => Some(class),
                super::net::dest::Class::Unusable => None,
            })
        })
}

fn change(via: Via, op: &'static str, row_id: &str, name: &str, kind: LlmKind) -> OpSpec {
    OpSpec::new(AuditAction::LlmConfigChange, via)
        .target(row_id.to_string())
        .detail(
            AuditDetail::new()
                .label("op", op)
                .id("config", name)
                .label("kind", kind_label(kind)),
        )
}

/// 去向类别的审计标签。
pub(crate) fn kind_label(kind: LlmKind) -> &'static str {
    // 审计细节的枚举值只能是小写字母、数字与下划线，所以这里是 `self_hosted`（命令与 JSON 里是 `self-hosted`）。
    match kind {
        LlmKind::Local => "local",
        LlmKind::SelfHosted => "self_hosted",
        LlmKind::Online => "online",
    }
}

/// 两套精确率须同时给出，按基点比较，避免展示舍入影响门槛。
pub(crate) fn relation_admission(
    kind: LlmKind,
    main: Option<u16>,
    holdout: Option<u16>,
) -> Result<Option<bool>, LlmError> {
    match (main, holdout) {
        (None, None) => Ok(None),
        (Some(main), Some(holdout))
            if main <= 10_000 && holdout <= 10_000 && kind != LlmKind::Online =>
        {
            Ok(Some(main >= 9_000 && holdout >= 9_000))
        }
        _ => Err(LlmError::Usage(
            "关系精确率必须成对提供，范围为 0–10000 基点，只用于本地或自托管配置".into(),
        )),
    }
}

/// `llm config-add`。
pub(crate) fn add(
    global: &Db,
    via: Via,
    params: &LlmConfigAddParams,
    api_key: Option<Zeroizing<String>>,
) -> Result<LlmConfigAddResult, LlmError> {
    check_name(&params.name)?;
    let model = params.model.trim();
    if model.is_empty() || model.chars().count() > 256 || model.chars().any(char::is_control) {
        return Err(LlmError::Usage(
            "模型名不能为空、不超过 256 个字符、不含控制字符".into(),
        ));
    }
    let endpoint = url::parse(params.base_url.trim())
        .map_err(|error| LlmError::Usage(error.message().into()))?;
    if let Some(key) = &api_key {
        check_api_key(key)?;
    }
    // 去向类别：声明的为准；没有声明时按地址推断。
    let mut warnings = Vec::new();
    let (kind, address) = match params.kind {
        Some(kind) => {
            let address = current_address(&endpoint);
            if kind == LlmKind::Local
                && address.is_some_and(|class| class != AddressClass::Loopback)
            {
                return Err(LlmError::Usage(
                    "本机服务的 Base URL 必须解析到回环地址。局域网或自己的服务器请选择自托管"
                        .into(),
                ));
            }
            if address.is_none() {
                warnings.push(LlmWarning {
                    advice: None,
                    code: "unresolved".into(),
                    message: "现在解析不了 Base URL 的主机；调用时会重新解析并按去向判定".into(),
                });
            }
            (kind, address)
        }
        None => match gate::infer(&endpoint) {
            Ok((kind, address)) => (kind, Some(address)),
            Err(InferError::Public) => {
                return Err(LlmError::Usage(
                    "Base URL 解析到公网地址：请选择去向（自己的服务器选自托管，在线服务选在线）"
                        .into(),
                ));
            }
            Err(InferError::Resolve) => {
                return Err(LlmError::Usage(
                    "解析不了 Base URL 的主机：请检查地址或明确选择去向".into(),
                ));
            }
            Err(InferError::Unusable) => {
                return Err(LlmError::Usage(
                    "Base URL 的主机只解析到不可连接的地址（未指定、组播或广播）".into(),
                ));
            }
        },
    };
    let relations_admitted = relation_admission(
        kind,
        params.relation_precision_main,
        params.relation_precision_holdout,
    )?;
    let requested = parse_tier(kind, params.tier.as_ref())?;
    let tier = if kind == LlmKind::Online {
        Some((TIER_MAX, TierSource::Online))
    } else {
        requested.map(|(tier, _)| (tier, TierSource::Manual))
    };
    warnings.extend(gate::warnings(kind, address, endpoint.secure));
    if tier.is_none() {
        let advice = CommandAdvice::new(
            "llm.test_needed",
            "还没有档位。请测试模型或手动指定档位，配置才会参与自动选择。",
        )
        .with_param("config", params.name.as_str());
        warnings.push(LlmWarning {
            message: advice.message.clone(),
            code: "no_tier".into(),
            advice: Some(Box::new(advice)),
        });
    }
    let config_id = uuid_v7().map_err(|error| LlmError::Db(error.to_string()))?;
    let base_url = endpoint.to_url();
    let replaced = global.write(
        change(via, "add", &config_id, &params.name, kind),
        |tx| -> Result<bool, LlmError> {
            let existing = store::by_name(&tx.query_view(), &params.name)?;
            let was_default = existing.as_ref().is_some_and(|row| row.is_default);
            if let Some(existing) = &existing {
                if !params.replace {
                    return Err(LlmError::Conflict(format!(
                        "已有名为 {} 的模型配置：请换个名字或选择覆盖",
                        existing.name
                    )));
                }
                store::delete(tx, &existing.config_id)?;
            }
            store::insert(
                tx,
                &NewConfig {
                    config_id: &config_id,
                    name: &params.name,
                    protocol: params.protocol,
                    base_url: &base_url,
                    model,
                    kind,
                    kind_declared: params.kind.is_some(),
                    tier: tier.map(|(tier, _)| tier),
                    tier_source: tier.map(|(_, source)| source),
                    resource_level: requested.and_then(|(_, level)| level),
                    relations_admitted,
                    api_key: api_key.as_ref().map(|key| key.as_bytes()),
                },
            )?;
            let has_default = store::list(&tx.query_view())?
                .iter()
                .any(|row| row.is_default);
            if params.default || was_default || !has_default {
                store::set_default(tx, &config_id)?;
            }
            tx.set_detail(
                AuditDetail::new()
                    .label("op", "add")
                    .id("config", &params.name)
                    .label("kind", kind_label(kind))
                    .flag("replaced", existing.is_some())
                    .flag("has_api_key", api_key.is_some()),
            );
            Ok(existing.is_some())
        },
    )?;
    drop(api_key);
    let row = global
        .read(|view| store::by_name(view, &params.name))?
        .ok_or_else(|| LlmError::NotFound("刚加入的配置读不到".into()))?;
    Ok(LlmConfigAddResult {
        config: view(&row),
        replaced,
        warnings,
    })
}

/// `llm config-list`。
pub(crate) fn list(global: &Db) -> Result<LlmConfigList, LlmError> {
    let rows = global.read(store::list)?;
    Ok(LlmConfigList {
        default: rows
            .iter()
            .find(|row| row.is_default)
            .map(|row| row.name.clone()),
        configs: rows.iter().map(view).collect(),
    })
}

/// 按名字取配置；没有给名字时取默认配置。
pub(crate) fn find(global: &Db, name: Option<&str>) -> Result<ConfigRow, LlmError> {
    let rows = global.read(store::list)?;
    let found = match name {
        Some(name) => rows
            .into_iter()
            .find(|row| row.name.eq_ignore_ascii_case(name)),
        None => rows.into_iter().find(|row| row.is_default),
    };
    found.ok_or_else(|| match name {
        Some(name) => LlmError::NotFound(format!("没有名为 {name} 的模型配置")),
        None => LlmError::NotFound("还没有模型配置".into()),
    })
}

/// 按稳定的配置 ID 取配置。
pub(crate) fn find_by_id(global: &Db, id: &str) -> Result<ConfigRow, LlmError> {
    global
        .read(store::list)?
        .into_iter()
        .find(|row| row.config_id == id)
        .ok_or_else(|| LlmError::NotFound("模型配置已不可用".into()))
}

/// 配置的 API Key。
pub(crate) fn api_key(global: &Db, row: &ConfigRow) -> Result<Option<Zeroizing<String>>, LlmError> {
    if !row.has_api_key {
        return Ok(None);
    }
    Ok(global.read(|view| store::api_key(view, &row.config_id))?)
}

/// `llm config-show`：配置与现在解析到的地址类别、提醒（`doctor` 也用它的提醒）。
pub(crate) fn show(global: &Db, name: &str) -> Result<LlmConfigDetail, LlmError> {
    let row = find(global, Some(name))?;
    Ok(detail(&row))
}

/// 一条配置的详情。
pub(crate) fn detail(row: &ConfigRow) -> LlmConfigDetail {
    let endpoint = endpoint(row).ok();
    let address = endpoint.as_ref().and_then(current_address);
    LlmConfigDetail {
        config: view(row),
        address,
        warnings: gate::warnings(
            row.kind,
            address,
            endpoint.as_ref().is_some_and(|e| e.secure),
        ),
    }
}

/// `doctor` 的提醒（只读，经只读连接）：每套配置按现在解析到的地址给出 [`gate::warnings`]，返回（配置名，提醒）。
/// 全局库里还没有本模块的表（迁移没执行）时没有提醒。解析只查 DNS、不连接。
pub(crate) fn doctor_warnings(view: &Query<'_>) -> Result<Vec<(String, LlmWarning)>, SqlError> {
    let has_table = view
        .query_opt(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'llm_config'",
            &[],
            |row| row.get_i64(0),
        )?
        .is_some();
    if !has_table {
        return Ok(Vec::new());
    }
    Ok(store::list(view)?
        .iter()
        .flat_map(|row| {
            let name = row.name.clone();
            detail(row)
                .warnings
                .into_iter()
                .map(move |warning| (name.clone(), warning))
        })
        .collect())
}

/// `llm config-default`。
pub(crate) fn set_default(
    global: &Db,
    via: Via,
    name: &str,
) -> Result<LlmConfigChangeResult, LlmError> {
    let row = find(global, Some(name))?;
    let changed = !row.is_default;
    if changed {
        global.write(
            change(via, "default", &row.config_id, &row.name, row.kind),
            |tx| -> Result<(), LlmError> {
                store::set_default(tx, &row.config_id)?;
                Ok(())
            },
        )?;
    }
    Ok(LlmConfigChangeResult {
        name: row.name,
        changed,
        default: list(global)?.default,
    })
}

fn removal_changed() -> LlmError {
    LlmError::Conflict("模型配置已变化，请重新确认删除".into())
}

pub(crate) fn removal_target(
    global: &Db,
    name: &str,
    expected: Option<&str>,
) -> Result<ConfigRow, LlmError> {
    if !valid_name(name) {
        return Err(LlmError::Usage("模型配置名无效".into()));
    }
    let row = find(global, Some(name))?;
    if expected.is_some_and(|id| id != row.config_id) {
        return Err(removal_changed());
    }
    Ok(row)
}

/// `llm config-remove`。删掉默认配置后，剩下的第一条（按名字）成为默认。
pub(crate) fn remove(
    global: &Db,
    via: Via,
    name: &str,
    expected: Option<&str>,
) -> Result<LlmConfigChangeResult, LlmError> {
    let row = removal_target(global, name, expected)?;
    global.write(
        change(via, "remove", &row.config_id, &row.name, row.kind),
        |tx| -> Result<(), LlmError> {
            let current = store::by_name(&tx.query_view(), &row.name)?
                .filter(|current| current.config_id == row.config_id)
                .ok_or_else(removal_changed)?;
            store::delete(tx, &current.config_id)?;
            if current.is_default
                && let Some(next) = store::list(&tx.query_view())?.first()
            {
                store::set_default(tx, &next.config_id)?;
            }
            Ok(())
        },
    )?;
    Ok(LlmConfigChangeResult {
        name: row.name,
        changed: true,
        default: list(global)?.default,
    })
}

/// 写回 `llm test` 的结果（档位变化时 `op=tier`，否则 `op=test`）。
pub(crate) fn record_test(
    global: &Db,
    via: Via,
    row: &ConfigRow,
    outcome: &TestOutcome,
) -> Result<(), LlmError> {
    let op = if outcome.tier.is_some() {
        "tier"
    } else {
        "test"
    };
    let mut detail = AuditDetail::new()
        .label("op", op)
        .id("config", &row.name)
        .label("kind", kind_label(row.kind));
    if let Some((tier, _)) = outcome.tier {
        detail = detail.count("tier", u64::from(tier));
    }
    if let Some(admitted) = outcome.relations_admitted {
        detail = detail.flag("relations_admitted", admitted);
    }
    if let Some(admitted) = outcome.access_columns_admitted {
        detail = detail.flag("access_columns_admitted", admitted);
    }
    global.write(
        OpSpec::new(AuditAction::LlmConfigChange, via)
            .target(row.config_id.clone())
            .detail(detail),
        |tx| -> Result<(), LlmError> {
            store::record_test(tx, &row.config_id, outcome)?;
            Ok(())
        },
    )?;
    Ok(())
}

/// 枚举的列文本（给调用记录用）。
pub(crate) fn protocol_text(row: &ConfigRow) -> String {
    text(&row.protocol)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn llm_001_config_names_and_keys_are_checked() {
        assert!(valid_name("qwen3.5-4b"));
        assert!(valid_name("A_1.b"));
        assert!(!valid_name(""));
        assert!(!valid_name("-x"));
        assert!(!valid_name("名字"));
        assert!(!valid_name(&"a".repeat(65)));
        assert!(check_api_key("sk-abc_123").is_ok());
        assert!(check_api_key("sk abc").is_err());
        assert!(check_api_key("sk\r\nX-Injected: 1").is_err());
        assert!(check_api_key("").is_err());
    }
}
