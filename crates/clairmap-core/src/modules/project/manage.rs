//! 项目管理操作：选择与当前项目、新建、修改、归档、彻底删除（PRJ-001–PRJ-006、SEC-011）。
//!
//! 命令层（`commands/project.rs`）只调用这里的函数。写操作都经 `Db::write`，业务写入与审计事件同事务提交；
//! 会改变项目登记的操作要求调用方持有[生命周期锁](super::LifecycleLock)（创建、修改、归档、删除互相串行），
//! `project use` 只写本机的上下文，不需要。
//!
//! # 选择项目
//!
//! `--project`、`project use` 与 `project delete` 的项目参数是一段文本，按下面的顺序解析，第一个有结果的规则生效：
//!
//! 1. 完整的项目 ID（不区分大小写）；
//! 2. ID 前缀（8 位以上，只含十六进制字符与连字符），恰好匹配一个项目；
//! 3. 名称：规范化后（见 [`names`](super::names)）与某个项目的公司全称、公司简称、英文名称、项目名称或任一别名相等。
//!
//! 一个文本匹配到多个项目（同一公司的几个项目、不同公司的同名简称）时返回 [`ProjectError::Ambiguous`] 并列出它们的 ID，
//! 绝不替用户挑一个。只在 `active` 与 `archived` 的项目里选，创建中与删除中的项目按名称看不到；
//! 按完整 ID 或 ID 前缀指到它们时得到明确的 [`ProjectError::Pending`]（上次的创建或删除被中断、清理还没做完，
//! 下次运行时重试），而不是含糊的“找不到”。
//!
//! # 当前项目（PRJ-004）
//!
//! 优先级：命令级 `--project` > `project use` 设定的上下文（存在 global.db 的 `prj_context`，L 类本机状态）> 默认项目。
//! 上下文指向的项目已不存在时回退到默认项目。

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;

use clairmap_contracts::audit::{AuditAction, Via};

use super::error::ProjectError;
use super::lifecycle::{self, ProjectEnv};
use super::lock::LifecycleLock;
use super::names;
use super::record::{NewProject, Planned, ProjectPatch, ProjectRecord};
use super::{DestroyedRecord, ProjectState, RegistryEntry, project_dir, store};
use crate::infra::crypto::keystore::ProjectKeys;
use crate::infra::db::{
    AuditDetail, Db, OpSpec, Query, ReadOnlyDb, SqlError, now_unix_ms, rfc3339_utc_ms,
};
use crate::modules::audit::{self, CheckpointSigner};

/// 当前项目是怎么确定的。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CurrentSource {
    /// 命令级 `--project`。
    Argument,
    /// `project use` 设定的上下文。
    Context,
    /// 默认项目。
    Default,
}

/// 命令作用的项目与它的来源。
#[derive(Debug, Clone)]
pub(crate) struct Current {
    pub(crate) record: ProjectRecord,
    pub(crate) source: CurrentSource,
}

/// 一次修改的结果。
#[derive(Debug, Clone)]
pub(crate) struct Edited {
    /// 修改后的项目。
    pub(crate) record: ProjectRecord,
    /// 发生变化的属性名；空表示没有变化（没有写库、没有审计事件）。
    pub(crate) changed: Vec<&'static str>,
    /// 是否把默认项目转为了正式项目。
    pub(crate) promoted: bool,
    /// 转正后新建的默认项目的 ID。
    pub(crate) new_default_id: Option<String>,
}

// ---------------------------------------------------------------------------------------------
// 读取与选择
// ---------------------------------------------------------------------------------------------

/// 本机登记的全部项目（含别名与标签），按创建先后。
pub(crate) fn list_records(global: &Db) -> Result<Vec<ProjectRecord>, ProjectError> {
    Ok(global.read(store::all_records)?)
}

/// 一个项目的完整记录；没有这个项目为 [`ProjectError::NotFound`]。
pub(crate) fn get_record(global: &Db, id: &str) -> Result<ProjectRecord, ProjectError> {
    global
        .read(|view| store::find_record(view, id))?
        .ok_or(ProjectError::NotFound)
}

/// 销毁记录（LOG-008），按销毁先后。
pub(crate) fn destroyed_records(global: &Db) -> Result<Vec<DestroyedRecord>, ProjectError> {
    Ok(global.read(store::all_destroyed)?)
}

/// 可以被选择的项目：`active` 与 `archived`。
fn selectable(global: &Db) -> Result<Vec<ProjectRecord>, ProjectError> {
    Ok(list_records(global)?
        .into_iter()
        .filter(|record| matches!(record.state, ProjectState::Active | ProjectState::Archived))
        .collect())
}

/// 一个项目的全部名称的比较键：公司全称、公司简称、英文名称、项目名称与别名。
fn name_keys(record: &ProjectRecord) -> Vec<String> {
    let attrs = &record.attrs;
    [
        &attrs.company_name,
        &attrs.short_name,
        &attrs.english_name,
        &attrs.project_name,
    ]
    .into_iter()
    .flatten()
    .map(|text| names::normalize(text))
    .chain(record.aliases.iter().map(|alias| names::normalize(alias)))
    .collect()
}

/// 在给定的项目里按选择文本挑出唯一的一个（规则见模块文档）。
pub(super) fn pick<'a>(
    records: &'a [ProjectRecord],
    selector: &str,
) -> Result<&'a ProjectRecord, ProjectError> {
    let text = selector.trim();
    if text.is_empty() {
        return Err(ProjectError::Invalid {
            field: "project",
            reason: "不能为空",
        });
    }
    let lower = text.to_ascii_lowercase();
    if let Some(record) = records.iter().find(|record| record.id == lower) {
        return Ok(record);
    }
    let one_of = |hits: Vec<&'a ProjectRecord>| match hits.as_slice() {
        [] => Ok(None),
        [only] => Ok(Some(*only)),
        _ => Err(ProjectError::Ambiguous {
            ids: hits.iter().map(|record| record.id.clone()).collect(),
        }),
    };
    if lower.len() >= 8 && lower.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
        let hits = records
            .iter()
            .filter(|record| record.id.starts_with(&lower))
            .collect();
        if let Some(record) = one_of(hits)? {
            return Ok(record);
        }
    }
    let key = names::normalize(text);
    let hits = records
        .iter()
        .filter(|record| name_keys(record).contains(&key))
        .collect();
    one_of(hits)?.ok_or(ProjectError::NotFound)
}

/// 选择文本按完整 ID 或 8 位以上的 ID 前缀指到的、停在 `creating` / `deleting` 的项目。
fn pending_matches(entries: Vec<RegistryEntry>, selector: &str) -> Vec<RegistryEntry> {
    let lower = selector.trim().to_ascii_lowercase();
    let by_prefix = lower.len() >= 8 && lower.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-');
    entries
        .into_iter()
        .filter(|entry| entry.state.is_pending())
        .filter(|entry| entry.id == lower || (by_prefix && entry.id.starts_with(&lower)))
        .collect()
}

/// [`pick`]，但把停在中间状态的项目也算进候选：
///
/// - “找不到”时，若选择文本指到了一个停在 `creating` / `deleting` 的项目，报 [`ProjectError::Pending`]，而不是含糊的“找不到”；
/// - ID 前缀同时匹配一个可用项目和一个停在中间状态的项目（UUIDv7 的前几位是时间，相近时间创建的项目共用前缀）时报
///   [`ProjectError::Ambiguous`]：不能因为其中一个暂时不可选，就悄悄把用户的选择落到另一个上（删除不可恢复）。
fn pick_or_pending<'a>(
    entries: Vec<RegistryEntry>,
    records: &'a [ProjectRecord],
    selector: &str,
) -> Result<&'a ProjectRecord, ProjectError> {
    let picked = pick(records, selector);
    let pending = pending_matches(entries, selector);
    match picked {
        Ok(record) if !pending.is_empty() => {
            let mut ids = vec![record.id.clone()];
            ids.extend(pending.into_iter().map(|entry| entry.id));
            Err(ProjectError::Ambiguous { ids })
        }
        // 已经含糊了：把停在中间状态、同样匹配的项目也列进候选。
        Err(ProjectError::Ambiguous { mut ids }) if !pending.is_empty() => {
            ids.extend(pending.into_iter().map(|entry| entry.id));
            Err(ProjectError::Ambiguous { ids })
        }
        Err(ProjectError::NotFound) => Err(match pending.as_slice() {
            [] => ProjectError::NotFound,
            [only] => ProjectError::Pending {
                id: only.id.clone(),
                deleting: only.state == ProjectState::Deleting,
            },
            _ => ProjectError::Ambiguous {
                ids: pending.into_iter().map(|entry| entry.id).collect(),
            },
        }),
        other => other,
    }
}

/// 按选择文本找项目（ID、ID 前缀或名称）。
pub(crate) fn select(global: &Db, selector: &str) -> Result<ProjectRecord, ProjectError> {
    let records = selectable(global)?;
    pick_or_pending(
        global.read(store::all_entries)?.unwrap_or_default(),
        &records,
        selector,
    )
    .cloned()
}

/// 命令作用的项目（PRJ-004）：`explicit`（`--project`）> `project use` 的上下文 > 默认项目。
pub(crate) fn current(global: &Db, explicit: Option<&str>) -> Result<Current, ProjectError> {
    let records = selectable(global)?;
    if let Some(selector) = explicit {
        return Ok(Current {
            record: pick_or_pending(
                global.read(store::all_entries)?.unwrap_or_default(),
                &records,
                selector,
            )?
            .clone(),
            source: CurrentSource::Argument,
        });
    }
    if let Some(id) = global.read(store::current_context)?
        && let Some(record) = records.iter().find(|record| record.id == id)
    {
        return Ok(Current {
            record: record.clone(),
            source: CurrentSource::Context,
        });
    }
    records
        .iter()
        .find(|record| record.is_default)
        .map(|record| Current {
            record: record.clone(),
            source: CurrentSource::Default,
        })
        .ok_or(ProjectError::NoCurrent)
}

/// 检索从只读注册表快照取得项目与项目层配置，不触发迁移或中间生命周期恢复。
pub(crate) struct SearchProjectConfig {
    pub(crate) id: String,
    pub(crate) values: Vec<(String, String)>,
    pub(crate) state: ProjectState,
}

pub(crate) fn search_current(
    global: &ReadOnlyDb,
    explicit: Option<&str>,
) -> Result<SearchProjectConfig, ProjectError> {
    let (id, state) = readable_current(global, explicit)?;
    Ok(SearchProjectConfig {
        values: global.read(|view| store::config_values(view, &id))?,
        id,
        state,
    })
}

/// 选中的项目。只读登记表，最早的旧库上也能用。
pub(crate) fn readable_current(
    global: &ReadOnlyDb,
    explicit: Option<&str>,
) -> Result<(String, ProjectState), ProjectError> {
    global.read(|view| {
        let records: Vec<_> = store::all_records(view)?
            .into_iter()
            .filter(|r| matches!(r.state, ProjectState::Active | ProjectState::Archived))
            .collect();
        let selected = if let Some(selector) = explicit {
            pick_or_pending(
                store::all_entries(view)?.unwrap_or_default(),
                &records,
                selector,
            )
        } else {
            let current = store::current_context(view)?;
            current
                .as_ref()
                .and_then(|id| records.iter().find(|r| r.id == *id))
                .or_else(|| records.iter().find(|r| r.is_default))
                .ok_or(ProjectError::NoCurrent)
        };
        Ok(selected.map(|record| (record.id.clone(), record.state)))
    })?
}

pub(crate) fn search_readable(global: &ReadOnlyDb, id: &str) -> Result<bool, ProjectError> {
    Ok(global.read(|view| search_readable_in(view, id))?)
}

pub(crate) fn search_readable_in(view: &Query<'_>, id: &str) -> Result<bool, SqlError> {
    Ok(store::find_entry(view, id)?
        .is_some_and(|entry| matches!(entry.state, ProjectState::Active | ProjectState::Archived)))
}

pub(crate) fn archived_in(view: &Query<'_>, id: &str) -> Result<bool, SqlError> {
    Ok(store::find_entry(view, id)?.is_some_and(|entry| entry.state == ProjectState::Archived))
}

// ---------------------------------------------------------------------------------------------
// 新建
// ---------------------------------------------------------------------------------------------

/// 新建项目（PRJ-002）：校验并规范化输入，按两阶段创建，返回新项目的完整记录。
pub(crate) fn create(
    env: &ProjectEnv<'_>,
    lock: &LifecycleLock,
    input: &NewProject,
) -> Result<ProjectRecord, ProjectError> {
    let valid = input.validate()?;
    let id = lifecycle::create_project(env, lock, Some(&valid))?;
    get_record(env.global, &id)
}

// ---------------------------------------------------------------------------------------------
// 修改
// ---------------------------------------------------------------------------------------------

/// 归档项目的写入被拒绝时的错误类别（审计事件的 `error_class`）。
pub(crate) const PROJECT_ARCHIVED_CLASS: &str = "project_archived";

/// 记一次被策略拒绝的操作：在全局链记一条 `denied` 事件（`target` 是项目 ID，`error_class` 是写死的短标识），返回应抛出的错误。
///
/// `error_class` 为 [`PROJECT_ARCHIVED_CLASS`] 时返回 [`ProjectError::Archived`]（对归档项目的写入，PRJ-006），
/// 其余返回 [`ProjectError::Denied`]（例如导入根落在本机自己的数据目录里，`own_data`）。
/// 记账本身失败时返回记账的错误：审计失败即操作失败（LOG-003）。
pub(crate) fn record_denied(
    env: &ProjectEnv<'_>,
    action: AuditAction,
    id: &str,
    error_class: &'static str,
) -> ProjectError {
    lifecycle::record_refusal(env, action, id, || {
        if error_class == PROJECT_ARCHIVED_CLASS {
            ProjectError::Archived { id: id.to_string() }
        } else {
            ProjectError::Denied { error_class }
        }
    })
}

/// 修改事件的 detail：哪些属性变了（只有属性名与个数，没有值）。
fn changed_detail(plan: &Planned) -> AuditDetail {
    let mut detail = AuditDetail::new().count(
        "fields",
        u64::try_from(plan.changed.len()).unwrap_or(u64::MAX),
    );
    for name in &plan.changed {
        detail = detail.flag(name, true);
    }
    if plan.promoted {
        detail = detail.flag("promoted", true);
    }
    detail
}

/// 修改项目属性（PRJ-005），含默认项目转正（PRJ-001）。
///
/// - 归档的项目拒绝修改（PRJ-006）：记 `denied` 事件，返回 [`ProjectError::Archived`]；
/// - 没有任何变化时不写库、不记事件；
/// - 审计动作：转正为 `project_promote`，修改公司全称、简称或项目名称为 `project_rename`，其余为 `project_edit`；
/// - 正式项目的“公司全称 + 项目名称”与另一个项目重复时返回 [`ProjectError::Duplicate`]；
/// - 转正后系统随即新建一个空的默认项目：先在一个事务里改完属性，再按两阶段创建新的默认项目。
///   两步之间崩溃时本机暂时没有默认项目，下次运行任何需要数据的命令会自动补建（`ensure_default_project`）。
pub(crate) fn edit(
    env: &ProjectEnv<'_>,
    lock: &LifecycleLock,
    id: &str,
    patch: &ProjectPatch,
) -> Result<Edited, ProjectError> {
    let record = get_record(env.global, id)?;
    match record.state {
        ProjectState::Active => {}
        ProjectState::Archived => {
            return Err(record_denied(
                env,
                AuditAction::ProjectEdit,
                id,
                PROJECT_ARCHIVED_CLASS,
            ));
        }
        _ => return Err(ProjectError::StateChanged),
    }
    let plan = record.plan(patch)?;
    if plan.changed.is_empty() && !plan.promoted {
        return Ok(Edited {
            record,
            changed: Vec::new(),
            promoted: false,
            new_default_id: None,
        });
    }
    if !plan.is_default
        && let (Some(company), Some(project)) =
            (plan.attrs.company_norm(), plan.attrs.project_norm())
        && let Some(existing_id) = env
            .global
            .read(|view| store::find_identity(view, &company, &project, id))?
    {
        return Err(ProjectError::Duplicate { existing_id });
    }

    let action = if plan.promoted {
        AuditAction::ProjectPromote
    } else if plan.renames() {
        AuditAction::ProjectRename
    } else {
        AuditAction::ProjectEdit
    };
    env.global.write(
        OpSpec::new(action, env.via)
            .target(id)
            .detail(changed_detail(&plan)),
        |tx| {
            if !store::update_attrs(tx, id, ProjectState::Active, plan.is_default, &plan.attrs)? {
                return Err(ProjectError::StateChanged);
            }
            for key in &plan.alias_remove {
                store::tombstone_alias(tx, id, key)?;
            }
            for (alias, key) in &plan.alias_add {
                store::upsert_alias(tx, id, alias, key)?;
            }
            for tag in &plan.tag_remove {
                store::tombstone_tag(tx, id, tag)?;
            }
            for tag in &plan.tag_add {
                store::upsert_tag(tx, id, tag)?;
            }
            Ok(())
        },
    )?;

    let new_default_id = if plan.promoted {
        let created = lifecycle::create_default_project(env, lock).map_err(|source| {
            ProjectError::PromotedWithoutDefault {
                source: Box::new(source),
            }
        })?;
        Some(created)
    } else {
        None
    };
    Ok(Edited {
        record: get_record(env.global, id)?,
        changed: plan.changed,
        promoted: plan.promoted,
        new_default_id,
    })
}

// ---------------------------------------------------------------------------------------------
// 归档与恢复
// ---------------------------------------------------------------------------------------------

/// 归档（`archive = true`）或恢复归档（`false`）一个项目（PRJ-006）。项目本来就在目标状态时不写库、不记事件，
/// 返回的布尔值表示状态是否发生了变化。
pub(crate) fn set_archived(
    env: &ProjectEnv<'_>,
    id: &str,
    archive: bool,
) -> Result<(ProjectRecord, bool), ProjectError> {
    let record = get_record(env.global, id)?;
    let (from, to) = if archive {
        (ProjectState::Active, ProjectState::Archived)
    } else {
        (ProjectState::Archived, ProjectState::Active)
    };
    if record.state == to {
        return Ok((record, false));
    }
    if record.state != from {
        return Err(ProjectError::StateChanged);
    }
    let dir = project_dir(env.data_dir, id);
    if crate::infra::db::IndexReservation::live(&dir.join(super::PROJECT_DB_FILE))? {
        return Err(lifecycle::record_refusal(
            env,
            AuditAction::ProjectArchive,
            id,
            || ProjectError::Db(crate::infra::db::DbError::OpConflict),
        ));
    }
    if archive {
        lifecycle::ensure_no_live_ops(env, AuditAction::ProjectArchive, id, &dir)?;
    }
    env.global.write(
        OpSpec::new(AuditAction::ProjectArchive, env.via)
            .target(id)
            .detail(AuditDetail::new().label("state", to.as_str())),
        |tx| {
            if store::transition(tx, id, from, to)? {
                Ok(())
            } else {
                Err(ProjectError::StateChanged)
            }
        },
    )?;
    Ok((get_record(env.global, id)?, true))
}

// ---------------------------------------------------------------------------------------------
// 项目层配置（ARC-013、ADR-0033 第 6 节）
// ---------------------------------------------------------------------------------------------

/// 一个项目在项目层设置过的（键，值文本），按键排序。读出的是库里的原文：更新版本的程序写入的、本程序读不回来的行也在其中，
/// 由调用方（`crate::config`）解释。
pub(crate) fn config_values(global: &Db, id: &str) -> Result<Vec<(String, String)>, ProjectError> {
    Ok(global.read(|view| store::config_values(view, id))?)
}

/// 测试：一个项目在项目层配置表里的行数，含墓碑（核对“随项目销毁物理删除”）。
#[cfg(test)]
pub(crate) fn config_rows_with_tombstones(global: &Db, id: &str) -> Result<i64, ProjectError> {
    Ok(global.read(|view| store::config_rows_with_tombstones(view, id))?)
}

/// 测试：绕过写入口的校验，直接在项目层存一行（模拟更新版本的程序写入、本程序读不回来的行，或以后移出白名单的键）。
#[cfg(test)]
pub(crate) fn store_config_row_for_tests(
    global: &Db,
    id: &str,
    key: &str,
    value: &str,
) -> Result<(), ProjectError> {
    global.write(
        OpSpec::new(AuditAction::ConfigChange, Via::Cli)
            .target(id)
            .detail(AuditDetail::new().label("key", "unrecognized")),
        |tx| Ok::<(), ProjectError>(store::upsert_config(tx, id, key, value)?),
    )?;
    Ok(())
}

/// 设置（`value` 为 `Some`）或删除（`None`）项目层的一个键，返回项目层是否发生了变化。调用方须持有[生命周期锁](super::LifecycleLock)
/// （与删除、归档互相串行）。
///
/// - 这里是项目层唯一的写入口，**设置时自己校验键与值**（[`crate::config::check_project_entry`]：键认识、在项目层白名单里、
///   值符合类型），不合规返回 [`ProjectError::Config`]，什么也不写、不记事件。白名单因此不只靠命令层把关：以后的内部调用方
///   （如同步落地远端的行）同样写不进放宽本机安全设置的键（ADR-0033 第 6 节第 4 条）。删除不校验：库里读不回来的行只能靠删除清掉；
/// - 只有 `active` 的项目可以修改；归档的项目在全局链为 `action` 记一条 `denied`，返回 [`ProjectError::Archived`]（PRJ-006）；
/// - 值本来就是这样（含删除一个没有设置过的键）时不写库、不记事件；
/// - 业务写入与审计事件同事务提交（`target` 是项目 ID，`detail` 由调用方给：`config_change` 只有键名）。
pub(crate) fn set_config(
    env: &ProjectEnv<'_>,
    _lock: &LifecycleLock,
    id: &str,
    key: &str,
    value: Option<&str>,
    action: AuditAction,
    detail: AuditDetail,
) -> Result<bool, ProjectError> {
    if let Some(text) = value {
        crate::config::check_project_entry(key, text).map_err(ProjectError::Config)?;
    }
    let entry = env
        .global
        .read(|view| store::find_entry(view, id))?
        .ok_or(ProjectError::NotFound)?;
    match entry.state {
        ProjectState::Active => {}
        ProjectState::Archived => {
            return Err(record_denied(env, action, id, PROJECT_ARCHIVED_CLASS));
        }
        _ => return Err(ProjectError::StateChanged),
    }
    let current = config_values(env.global, id)?
        .into_iter()
        .find(|(stored, _)| stored == key)
        .map(|(_, text)| text);
    if current.as_deref() == value {
        return Ok(false);
    }
    env.global.write(
        OpSpec::new(action, env.via).target(id).detail(detail),
        |tx| {
            // 事务里再确认一次：别的进程可能刚把它归档或删了。
            match store::find_entry(&tx.query_view(), id)? {
                Some(entry) if entry.state == ProjectState::Active => {}
                _ => return Err(ProjectError::StateChanged),
            }
            match value {
                Some(text) => store::upsert_config(tx, id, key, text)?,
                None => store::tombstone_config(tx, id, key)?,
            }
            Ok(())
        },
    )?;
    Ok(true)
}

// ---------------------------------------------------------------------------------------------
// 当前项目
// ---------------------------------------------------------------------------------------------

/// 设定本机的当前项目（PRJ-004），返回该项目与之前上下文所指的项目 ID。
pub(crate) fn use_project(
    env: &ProjectEnv<'_>,
    id: &str,
) -> Result<(ProjectRecord, Option<String>), ProjectError> {
    let record = get_record(env.global, id)?;
    let now = rfc3339_utc_ms(now_unix_ms());
    let previous = env.global.write(
        OpSpec::new(AuditAction::ProjectUse, env.via).target(id),
        |tx| {
            // 事务里再确认一次：别的进程可能刚把它删了。
            match store::find_entry(&tx.query_view(), id)? {
                Some(entry)
                    if matches!(entry.state, ProjectState::Active | ProjectState::Archived) => {}
                _ => return Err(ProjectError::NotFound),
            }
            Ok(store::set_context(tx, id, &now)?)
        },
    )?;
    Ok((record, previous))
}

// ---------------------------------------------------------------------------------------------
// 打开项目库
// ---------------------------------------------------------------------------------------------

/// 为写入打开项目库（PRJ-006）：只有 `active` 的项目可以；归档的项目返回 [`ProjectError::Archived`]。
/// 后续的内容模块（导入、随手记等）写项目数据前必须经过这里。
// 只有测试使用：生产代码经项目会话（`open_session_for_write_as`）打开项目库
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn open_project_for_write(env: &ProjectEnv<'_>, id: &str) -> Result<Db, ProjectError> {
    let entry = env
        .global
        .read(|view| store::find_entry(view, id))?
        .ok_or(ProjectError::NotFound)?;
    match entry.state {
        ProjectState::Active => lifecycle::open_project_db(env, id),
        ProjectState::Archived => Err(ProjectError::Archived { id: id.to_string() }),
        _ => Err(ProjectError::StateChanged),
    }
}

/// 为读取打开项目库：`active` 与 `archived` 的项目都可以。
// 只有测试使用：生产代码经项目会话（`open_session_for_read`）打开项目库
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn open_project_for_read(env: &ProjectEnv<'_>, id: &str) -> Result<Db, ProjectError> {
    let entry = env
        .global
        .read(|view| store::find_entry(view, id))?
        .ok_or(ProjectError::NotFound)?;
    match entry.state {
        ProjectState::Active | ProjectState::Archived => lifecycle::open_project_db(env, id),
        _ => Err(ProjectError::StateChanged),
    }
}

// ---------------------------------------------------------------------------------------------
// 项目会话
// ---------------------------------------------------------------------------------------------

/// 一个已打开的项目：项目库、项目密钥与本机身份，导入、随手记等内容模块用它读写项目数据。
///
/// 不 `Clone`，不跨线程复制；工作线程只借用其中派生出的对象存储与 ID 计算器。
/// 项目密钥在会话释放时清零（`Secret32` 自带）；`Debug` 不输出密钥与路径，只有项目 ID、客户端 ID 与入口。
pub(crate) struct ProjectSession {
    /// 项目 ID（UUIDv7）。
    pub(crate) id: String,
    /// 项目目录：`<数据目录>/projects/<项目 ID>`。
    pub(crate) dir: PathBuf,
    /// 项目库（已迁移、已做长操作的启动恢复）。
    pub(crate) db: Db,
    /// 项目密钥集合：对象密钥、项目 ID 密钥等由它派生。
    pub(crate) keys: ProjectKeys,
    /// 本机的客户端 ID。
    pub(crate) client_id: String,
    /// 事件的入口。
    pub(crate) via: Via,
    /// 可写会话带上的检查点签名能力（LOG-002）；只读会话与没有签名能力的环境为 `None`。见 [`Drop`] 实现。
    checkpoint: Option<Arc<dyn CheckpointSigner>>,
}

/// 可写的项目会话结束时检查项目链（ADR-0033 第 4 节）：自上一个检查点以来满 1000 条事件就补一个。
/// 写入失败不影响已经完成的操作（错误被忽略，下一次写命令会再试）；只读会话什么也不做。
///
/// panic 展开途中不写：那时再开写事务，可能在另一个进程占着写锁时等满 busy_timeout、拖住 panic 的传播，
/// 写入路径里再 panic 一次就成了 double panic，进程直接 abort、原有的清理也跳过了（做法同 `ingest/pipeline.rs`）。
/// 没补上的检查点由下一次正常结束的写命令补。
impl Drop for ProjectSession {
    fn drop(&mut self) {
        let signer = self.checkpoint.take();
        if std::thread::panicking() {
            return;
        }
        if let Some(signer) = signer {
            let _ = audit::checkpoint_if_due(&self.db, signer.as_ref(), self.via);
        }
    }
}

impl fmt::Debug for ProjectSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProjectSession")
            .field("id", &self.id)
            .field("client_id", &self.client_id)
            .field("via", &self.via)
            .finish_non_exhaustive()
    }
}

/// 打开项目会话；`writable` 的会话带上环境里的检查点签名能力。
fn open_session(
    env: &ProjectEnv<'_>,
    id: &str,
    writable: bool,
    busy_timeout: Option<std::time::Duration>,
) -> Result<ProjectSession, ProjectError> {
    let (dir, keys, db) = match busy_timeout {
        Some(timeout) => lifecycle::open_project_parts_with_busy_timeout(env, id, timeout)?,
        None => lifecycle::open_project_parts(env, id)?,
    };
    Ok(ProjectSession {
        id: id.to_string(),
        dir,
        db,
        keys,
        client_id: env.client_id.to_string(),
        via: env.via,
        checkpoint: if writable { env.signer.clone() } else { None },
    })
}

/// 为写入打开项目会话（PRJ-006）：只有 `active` 的项目可以；归档的项目返回 [`ProjectError::Archived`]，
/// **不记账**——调用方（命令层）按自己的动作调用 [`record_denied`]，或直接用 [`open_session_for_write_as`]。
pub(crate) fn open_session_for_write(
    env: &ProjectEnv<'_>,
    id: &str,
) -> Result<ProjectSession, ProjectError> {
    let entry = env
        .global
        .read(|view| store::find_entry(view, id))?
        .ok_or(ProjectError::NotFound)?;
    match entry.state {
        ProjectState::Active => open_session(env, id, true, None),
        ProjectState::Archived => Err(ProjectError::Archived { id: id.to_string() }),
        _ => Err(ProjectError::StateChanged),
    }
}

/// 同 [`open_session_for_write`]，归档项目的写入被拒绝时在全局链为 `action` 记一条 `denied` 事件
/// （`error_class = project_archived`，`target` 是项目 ID）。导入与随手记用它取会话。
pub(crate) fn open_session_for_write_as(
    env: &ProjectEnv<'_>,
    id: &str,
    action: AuditAction,
) -> Result<ProjectSession, ProjectError> {
    match open_session_for_write(env, id) {
        Err(ProjectError::Archived { .. }) => {
            Err(record_denied(env, action, id, PROJECT_ARCHIVED_CLASS))
        }
        other => other,
    }
}

/// 测试：同 [`open_session_for_write`]，但项目库等待写锁的最长时间由调用方给（“数据库忙”的测试不必等满缺省的 5 秒）。
#[cfg(test)]
pub(crate) fn open_session_for_write_with_busy_timeout(
    env: &ProjectEnv<'_>,
    id: &str,
    busy_timeout: std::time::Duration,
) -> Result<ProjectSession, ProjectError> {
    open_session(env, id, true, Some(busy_timeout))
}

/// 项目在全局注册表里的当前状态；没有这个项目是 [`ProjectError::NotFound`]。
///
/// 导入在 `begin_op` 登记长操作之后用它复核项目没有被并发归档或删除（命令层包成 `ingest::StateProbe` 交给导入请求）：
/// 归档先看“有没有存活的导入”再提交，导入先读状态再登记，两边各自检查之间有一个短窗口，登记之后再读一次就补上了导入这一侧。
// 命令层接入（包成导入请求的状态探针）之前只有测试使用
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn registry_state(env: &ProjectEnv<'_>, id: &str) -> Result<ProjectState, ProjectError> {
    env.global
        .read(|view| store::find_entry(view, id))?
        .map(|entry| entry.state)
        .ok_or(ProjectError::NotFound)
}

/// 为读取打开项目会话：`active` 与 `archived` 的项目都可以。
pub(crate) fn open_session_for_read(
    env: &ProjectEnv<'_>,
    id: &str,
) -> Result<ProjectSession, ProjectError> {
    open_read_session(env, id, None)
}

/// 协作流水线遇到其他写者占库时快速返回，让调度器继续下一段。
pub(crate) fn open_session_for_pipeline(
    env: &ProjectEnv<'_>,
    id: &str,
) -> Result<ProjectSession, ProjectError> {
    open_read_session(env, id, Some(std::time::Duration::from_millis(100)))
}

fn open_read_session(
    env: &ProjectEnv<'_>,
    id: &str,
    busy_timeout: Option<std::time::Duration>,
) -> Result<ProjectSession, ProjectError> {
    match registry_state(env, id)? {
        ProjectState::Active | ProjectState::Archived => open_session(env, id, false, busy_timeout),
        _ => Err(ProjectError::StateChanged),
    }
}

/// 先在生命周期锁内保留索引维护，再开项目库。锁文件存活域与归档、解归档、删除相同。
pub(crate) fn reserve_search_index(
    env: &ProjectEnv<'_>,
    id: &str,
    _lock: &LifecycleLock,
) -> Result<(ProjectState, crate::infra::db::IndexReservation), ProjectError> {
    use crate::infra::db::{DbError, IndexReservation};
    let state = registry_state(env, id)?;
    if !matches!(state, ProjectState::Active | ProjectState::Archived) {
        return Err(lifecycle::record_refusal(
            env,
            AuditAction::SearchIndex,
            id,
            || ProjectError::StateChanged,
        ));
    }
    let path = project_dir(env.data_dir, id).join(super::PROJECT_DB_FILE);
    match IndexReservation::acquire(&path) {
        Ok(token) => Ok((state, token)),
        Err(DbError::OpConflict) => Err(lifecycle::record_refusal(
            env,
            AuditAction::SearchIndex,
            id,
            || ProjectError::Db(DbError::OpConflict),
        )),
        Err(error) => Err(error.into()),
    }
}

/// 流水线跳过忙锁。段消费开始前的锁竞争没有发生实际索引写操作。
pub(crate) fn try_reserve_pipeline_index(
    env: &ProjectEnv<'_>,
    id: &str,
) -> Result<Option<(ProjectState, crate::infra::db::IndexReservation)>, ProjectError> {
    let Some(_lock) = LifecycleLock::try_acquire(env.data_dir)? else {
        return Ok(None);
    };
    let state = registry_state(env, id)?;
    if !matches!(state, ProjectState::Active | ProjectState::Archived) {
        return Err(ProjectError::StateChanged);
    }
    let path = project_dir(env.data_dir, id).join(super::PROJECT_DB_FILE);
    match crate::infra::db::IndexReservation::acquire(&path) {
        Ok(token) => Ok(Some((state, token))),
        Err(crate::infra::db::DbError::OpConflict) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

/// 已保留的归档例外只调用索引维护，不把可写会话交给适配层或资料命令。
pub(crate) fn maintain_search_index(
    env: &ProjectEnv<'_>,
    id: &str,
    lock: LifecycleLock,
    mode: clairmap_contracts::search::IndexMode,
    budget: std::time::Duration,
    interrupt: Option<&std::sync::atomic::AtomicBool>,
) -> Result<clairmap_contracts::search::IndexRun, ProjectError> {
    let (state, _reservation) = reserve_search_index(env, id, &lock)?;
    drop(lock);
    let (dir, keys, db) = lifecycle::open_search_parts(env, id)?;
    let session = ProjectSession {
        id: id.to_string(),
        dir,
        keys,
        db,
        client_id: env.client_id.to_string(),
        via: env.via,
        checkpoint: env.signer.clone(),
    };
    Ok(crate::modules::search::index_run(
        &session,
        mode,
        state == ProjectState::Archived,
        budget,
        interrupt,
    )?)
}
