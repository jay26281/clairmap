//! 全局库的 `llm_config`。

use std::collections::BTreeSet;

use clairmap_contracts::llm_cmd::{
    LlmKind, LlmProtocol, ResourceLevel, StructuredMode, TierSource,
};
use zeroize::Zeroizing;

use super::super::protocol::Thinking;
use super::{from_text, text};
use crate::infra::db::{Param, Query, Row, SqlError, Tx, meta_get, meta_set};

/// 一条模型配置（不含 API Key；Key 用 [`api_key`] 单独取）。
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ConfigRow {
    pub(crate) config_id: String,
    pub(crate) name: String,
    pub(crate) protocol: LlmProtocol,
    pub(crate) base_url: String,
    pub(crate) model: String,
    pub(crate) kind: LlmKind,
    pub(crate) kind_declared: bool,
    pub(crate) tier: Option<u8>,
    pub(crate) resource_level: Option<ResourceLevel>,
    pub(crate) relations_admitted: Option<bool>,
    pub(crate) access_columns_admitted: bool,
    pub(crate) tier_source: Option<TierSource>,
    pub(crate) structured: Option<StructuredMode>,
    pub(crate) prompt_mtps: Option<i64>,
    pub(crate) generate_mtps: Option<i64>,
    pub(crate) context_tokens: Option<i64>,
    pub(crate) has_api_key: bool,
    pub(crate) is_default: bool,
    pub(crate) created_hlc: i64,
    pub(crate) tested_hlc: Option<i64>,
    pub(crate) thinking: Option<Thinking>,
    pub(crate) concurrency: Option<u8>,
    pub(crate) prefix_cache: Option<bool>,
}

const COLUMNS: &str = "config_id, name, protocol, base_url, model, kind, kind_declared, tier, tier_source, \
     structured, prompt_mtps, generate_mtps, context_tokens, api_key IS NOT NULL, is_default, created_hlc, tested_hlc, thinking, concurrency, prefix_cache, resource_level, relations_admitted";

fn row(row: &Row<'_>) -> Result<ConfigRow, SqlError> {
    Ok(ConfigRow {
        config_id: row.get_text(0)?,
        name: row.get_text(1)?,
        protocol: from_text(&row.get_text(2)?).ok_or(SqlError::row_shape(2))?,
        base_url: row.get_text(3)?,
        model: row.get_text(4)?,
        kind: from_text(&row.get_text(5)?).ok_or(SqlError::row_shape(5))?,
        kind_declared: row.get_i64(6)? != 0,
        tier: row.get_opt_i64(7)?.and_then(|tier| u8::try_from(tier).ok()),
        tier_source: row.get_opt_text(8)?.as_deref().and_then(from_text),
        structured: row.get_opt_text(9)?.as_deref().and_then(from_text),
        prompt_mtps: row.get_opt_i64(10)?,
        generate_mtps: row.get_opt_i64(11)?,
        context_tokens: row.get_opt_i64(12)?,
        has_api_key: row.get_i64(13)? != 0,
        is_default: row.get_i64(14)? != 0,
        created_hlc: row.get_i64(15)?,
        tested_hlc: row.get_opt_i64(16)?,
        thinking: row.get_opt_text(17)?.as_deref().and_then(from_text),
        concurrency: row.get_opt_i64(18)?.and_then(|n| u8::try_from(n).ok()),
        prefix_cache: row.get_opt_i64(19)?.map(|n| n != 0),
        resource_level: row.get_opt_text(20)?.as_deref().and_then(from_text),
        relations_admitted: row.get_opt_i64(21)?.map(|n| n != 0),
        access_columns_admitted: false,
    })
}

// 只存通过当前能力复测的配置 ID。配置删除时同步收回，旧库按未测处理。
const ACCESS_ADMISSION_KEY: &str = "llm:access_column_admissions:v1";

fn access_admissions(view: &Query<'_>) -> Result<BTreeSet<String>, SqlError> {
    Ok(meta_get(view, ACCESS_ADMISSION_KEY)?
        .as_deref()
        .and_then(|value| serde_json::from_str(value).ok())
        .unwrap_or_default())
}

fn record_access_admission(tx: &mut Tx<'_>, config: &str, admitted: bool) -> Result<(), SqlError> {
    let mut admissions = access_admissions(&tx.query_view())?;
    let changed = if admitted {
        admissions.insert(config.to_owned())
    } else {
        admissions.remove(config)
    };
    if changed {
        let encoded = serde_json::to_string(&admissions).map_err(|_| SqlError::row_shape(0))?;
        meta_set(tx, ACCESS_ADMISSION_KEY, &encoded)?;
    }
    Ok(())
}

/// 全部配置，默认的在前，其余按名字。
pub(crate) fn list(view: &Query<'_>) -> Result<Vec<ConfigRow>, SqlError> {
    let admissions = access_admissions(view)?;
    view.query_all(
        &format!("SELECT {COLUMNS} FROM llm_config ORDER BY is_default DESC, name_key"),
        &[],
        |r| {
            let mut cfg = row(r)?;
            cfg.access_columns_admitted = admissions.contains(&cfg.config_id);
            Ok(cfg)
        },
    )
}

/// 按名字（不分大小写）取一条。
pub(crate) fn by_name(view: &Query<'_>, name: &str) -> Result<Option<ConfigRow>, SqlError> {
    let result = view.query_opt(
        &format!("SELECT {COLUMNS} FROM llm_config WHERE name_key = ?1"),
        &[Param::from(name.to_lowercase().as_str())],
        row,
    )?;
    if let Some(mut cfg) = result {
        cfg.access_columns_admitted = access_admissions(view)?.contains(&cfg.config_id);
        Ok(Some(cfg))
    } else {
        Ok(None)
    }
}

/// 一条配置的 API Key。
pub(crate) fn api_key(
    view: &Query<'_>,
    config_id: &str,
) -> Result<Option<Zeroizing<String>>, SqlError> {
    let bytes = view.query_opt(
        "SELECT api_key FROM llm_config WHERE config_id = ?1 AND api_key IS NOT NULL",
        &[Param::from(config_id)],
        |row| row.get_blob(0).map(Zeroizing::new),
    )?;
    Ok(bytes.and_then(|bytes| String::from_utf8(bytes.to_vec()).ok().map(Zeroizing::new)))
}

/// 新加一条配置。
pub(crate) struct NewConfig<'a> {
    pub(crate) config_id: &'a str,
    pub(crate) name: &'a str,
    pub(crate) protocol: LlmProtocol,
    pub(crate) base_url: &'a str,
    pub(crate) model: &'a str,
    pub(crate) kind: LlmKind,
    pub(crate) kind_declared: bool,
    pub(crate) tier: Option<u8>,
    pub(crate) resource_level: Option<ResourceLevel>,
    pub(crate) relations_admitted: Option<bool>,
    pub(crate) tier_source: Option<TierSource>,
    pub(crate) api_key: Option<&'a [u8]>,
}

pub(crate) fn insert(tx: &mut Tx<'_>, config: &NewConfig<'_>) -> Result<(), SqlError> {
    let hlc = tx.hlc_packed();
    let protocol = text(&config.protocol);
    let kind = text(&config.kind);
    let tier_source = config.tier_source.map(|source| text(&source));
    let resource_level = config.resource_level.map(|level| text(&level));
    let name_key = config.name.to_lowercase();
    tx.execute(
        "INSERT INTO llm_config (config_id, name, name_key, protocol, base_url, model, kind, kind_declared, \
         tier, tier_source, api_key, is_default, created_hlc, resource_level, relations_admitted) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, 0, ?12, ?13, ?14)",
        &[
            Param::from(config.config_id),
            Param::from(config.name),
            Param::from(name_key.as_str()),
            Param::from(protocol.as_str()),
            Param::from(config.base_url),
            Param::from(config.model),
            Param::from(kind.as_str()),
            Param::from(config.kind_declared),
            Param::from(config.tier.map(i64::from)),
            Param::from(tier_source.as_deref()),
            config.api_key.map_or(Param::Absent, Param::Blob),
            Param::from(hlc),
            Param::from(resource_level.as_deref()),
            Param::from(config.relations_admitted.map(i64::from)),
        ],
    )?;
    Ok(())
}

/// 删一条（按 ID）。返回是否删到了。
pub(crate) fn delete(tx: &mut Tx<'_>, config_id: &str) -> Result<bool, SqlError> {
    record_access_admission(tx, config_id, false)?;
    Ok(tx.execute(
        "DELETE FROM llm_config WHERE config_id = ?1",
        &[Param::from(config_id)],
    )? > 0)
}

/// 设默认（先清掉原来的默认）。
pub(crate) fn set_default(tx: &mut Tx<'_>, config_id: &str) -> Result<(), SqlError> {
    tx.execute(
        "UPDATE llm_config SET is_default = 0 WHERE is_default = 1",
        &[],
    )?;
    tx.execute(
        "UPDATE llm_config SET is_default = 1 WHERE config_id = ?1",
        &[Param::from(config_id)],
    )?;
    Ok(())
}

/// 写回测试结果（`llm test`）：结构化方式、速度、上下文；`tier` 为 `Some` 时一并写档位与来源。
pub(crate) struct TestOutcome {
    pub(crate) structured: Option<StructuredMode>,
    pub(crate) prompt_mtps: Option<i64>,
    pub(crate) generate_mtps: Option<i64>,
    pub(crate) context_tokens: Option<i64>,
    pub(crate) tier: Option<(u8, TierSource)>,
    pub(crate) resource_level: Option<ResourceLevel>,
    pub(crate) thinking: Thinking,
    pub(crate) relations_admitted: Option<bool>,
    pub(crate) access_columns_admitted: Option<bool>,
    pub(crate) concurrency: Option<u8>,
    pub(crate) prefix_cache: Option<bool>,
}

pub(crate) fn record_test(
    tx: &mut Tx<'_>,
    config_id: &str,
    outcome: &TestOutcome,
) -> Result<(), SqlError> {
    let hlc = tx.hlc_packed();
    let structured = outcome.structured.map(|mode| text(&mode));
    let thinking = text(&outcome.thinking);
    let resource_level = outcome.resource_level.map(|level| text(&level));
    tx.execute(
        "UPDATE llm_config SET structured = ?2, prompt_mtps = ?3, generate_mtps = ?4, context_tokens = ?5, \
         tested_hlc = ?6, thinking = ?7, concurrency = COALESCE(?8, concurrency), \
         prefix_cache = COALESCE(?9, prefix_cache), resource_level = COALESCE(?10, resource_level), relations_admitted = COALESCE(?11, relations_admitted) WHERE config_id = ?1",
        &[
            Param::from(config_id),
            Param::from(structured.as_deref()),
            Param::from(outcome.prompt_mtps),
            Param::from(outcome.generate_mtps),
            Param::from(outcome.context_tokens),
            Param::from(hlc),
            Param::from(thinking.as_str()),
            Param::from(outcome.concurrency.map(i64::from)),
            Param::from(outcome.prefix_cache.map(i64::from)),
            Param::from(resource_level.as_deref()),
            Param::from(outcome.relations_admitted.map(i64::from)),
        ],
    )?;
    if let Some(admitted) = outcome.access_columns_admitted {
        record_access_admission(tx, config_id, admitted)?;
    }
    if let Some((tier, source)) = outcome.tier {
        let source = text(&source);
        tx.execute(
            "UPDATE llm_config SET tier = ?2, tier_source = ?3 WHERE config_id = ?1",
            &[
                Param::from(config_id),
                Param::from(i64::from(tier)),
                Param::from(source.as_str()),
            ],
        )?;
    }
    Ok(())
}
