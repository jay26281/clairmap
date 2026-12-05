//! 项目注册表的存储：`prj_` 表的 SQL。本模块私有（ARC-005）。
//!
//! 写入只在调用方已开启的写事务里进行（`Tx`），这里不开事务、不提交；读取用 `Query`。
//! 项目状态的取值写在迁移的 CHECK 里：`creating`、`active`、`archived`、`deleting`。
//! 别名与标签是 R 类表：删除只置墓碑（`deleted = 1`），项目被销毁时才物理删除（storage.md 第 3 节）。

use std::collections::BTreeMap;

use super::lifecycle::Measure;
use super::names::NORM_VERSION;
use super::record::{Attrs, ProjectRecord};
use super::{DestroyedRecord, ProjectState, RegistryEntry};
use crate::infra::db::{Param, Query, Row, SqlError, Tx};

fn entry_from_row(row: &Row<'_>) -> Result<RegistryEntry, SqlError> {
    Ok(RegistryEntry {
        id: row.get_text(0)?,
        state: ProjectState::parse(&row.get_text(1)?),
        is_default: row.get_i64(2)? == 1,
    })
}

/// 注册表是否已建（库迁移到 prj v1 之前不存在）。
fn table_exists(view: &Query<'_>) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'prj_registry'",
        &[],
    )? == 1)
}

/// 全部登记的项目（按创建时间与 ID 排序）；注册表尚未建立时为 `None`。
pub(super) fn all_entries(view: &Query<'_>) -> Result<Option<Vec<RegistryEntry>>, SqlError> {
    if !table_exists(view)? {
        return Ok(None);
    }
    let entries = view.query_all(
        "SELECT id, state, is_default FROM prj_registry ORDER BY created_hlc, id",
        &[],
        entry_from_row,
    )?;
    Ok(Some(entries))
}

/// 一个项目的登记。
pub(super) fn find_entry(view: &Query<'_>, id: &str) -> Result<Option<RegistryEntry>, SqlError> {
    view.query_opt(
        "SELECT id, state, is_default FROM prj_registry WHERE id = ?1",
        &[Param::from(id)],
        entry_from_row,
    )
}

// ---------------------------------------------------------------------------------------------
// 完整记录
// ---------------------------------------------------------------------------------------------

const RECORD_COLUMNS: &str = "id, state, is_default, company_full_name, company_short_name, \
     company_english_name, uscc, project_name, project_type, period_start, period_end, \
     authorization_ref, remark, created_hlc, updated_hlc";

fn record_from_row(row: &Row<'_>) -> Result<ProjectRecord, SqlError> {
    Ok(ProjectRecord {
        id: row.get_text(0)?,
        state: ProjectState::parse(&row.get_text(1)?),
        is_default: row.get_i64(2)? == 1,
        attrs: Attrs {
            company_name: row.get_opt_text(3)?,
            short_name: row.get_opt_text(4)?,
            english_name: row.get_opt_text(5)?,
            uscc: row.get_opt_text(6)?,
            project_name: row.get_opt_text(7)?,
            project_type: row.get_opt_text(8)?,
            period_start: row.get_opt_text(9)?,
            period_end: row.get_opt_text(10)?,
            authorization: row.get_opt_text(11)?,
            remark: row.get_opt_text(12)?,
        },
        aliases: Vec::new(),
        tags: Vec::new(),
        created_hlc: row.get_i64(13)?,
        updated_hlc: row.get_opt_i64(14)?,
    })
}

/// 按项目 ID 分组的文本列表（别名或标签）。
fn grouped(
    view: &Query<'_>,
    sql: &str,
    only: Option<&str>,
) -> Result<BTreeMap<String, Vec<String>>, SqlError> {
    let params: Vec<Param<'_>> = only.map(Param::from).into_iter().collect();
    let rows = view.query_all(sql, &params, |row| Ok((row.get_text(0)?, row.get_text(1)?)))?;
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (project, text) in rows {
        out.entry(project).or_default().push(text);
    }
    for list in out.values_mut() {
        list.sort();
    }
    Ok(out)
}

fn fill_lists(
    view: &Query<'_>,
    records: &mut [ProjectRecord],
    only: Option<&str>,
) -> Result<(), SqlError> {
    let (alias_sql, tag_sql) = if only.is_some() {
        (
            "SELECT project_id, alias FROM prj_alias WHERE deleted = 0 AND project_id = ?1",
            "SELECT project_id, tag FROM prj_tag WHERE deleted = 0 AND project_id = ?1",
        )
    } else {
        (
            "SELECT project_id, alias FROM prj_alias WHERE deleted = 0",
            "SELECT project_id, tag FROM prj_tag WHERE deleted = 0",
        )
    };
    let mut aliases = grouped(view, alias_sql, only)?;
    let mut tags = grouped(view, tag_sql, only)?;
    for record in records {
        record.aliases = aliases.remove(&record.id).unwrap_or_default();
        record.tags = tags.remove(&record.id).unwrap_or_default();
    }
    Ok(())
}

/// 全部项目的完整记录，按创建先后。
pub(super) fn all_records(view: &Query<'_>) -> Result<Vec<ProjectRecord>, SqlError> {
    let sql = format!("SELECT {RECORD_COLUMNS} FROM prj_registry ORDER BY created_hlc, id");
    let mut records = view.query_all(&sql, &[], record_from_row)?;
    fill_lists(view, &mut records, None)?;
    Ok(records)
}

/// 一个项目的完整记录。
pub(super) fn find_record(view: &Query<'_>, id: &str) -> Result<Option<ProjectRecord>, SqlError> {
    let sql = format!("SELECT {RECORD_COLUMNS} FROM prj_registry WHERE id = ?1");
    let Some(record) = view.query_opt(&sql, &[Param::from(id)], record_from_row)? else {
        return Ok(None);
    };
    let mut records = [record];
    fill_lists(view, &mut records, Some(id))?;
    let [record] = records;
    Ok(Some(record))
}

/// 另一个未在删除、同样“公司全称 + 项目名称”的正式项目的 ID（`except` 是要排除的自己）。
pub(super) fn find_identity(
    view: &Query<'_>,
    company_norm: &str,
    project_norm: &str,
    except: &str,
) -> Result<Option<String>, SqlError> {
    view.query_opt(
        "SELECT id FROM prj_registry WHERE is_default = 0 AND state <> 'deleting' \
         AND company_full_norm = ?1 AND project_name_norm = ?2 AND id <> ?3",
        &[
            Param::from(company_norm),
            Param::from(project_norm),
            Param::from(except),
        ],
        |row| row.get_text(0),
    )
}

/// 一个项目的公司全称与项目名称的比较键，默认项目尚未填写时为空。
pub(super) type NameNorms = (Option<String>, Option<String>);

/// 一个项目的公司全称与项目名称的比较键（销毁记录的名称摘要用）。
pub(super) fn name_norms(view: &Query<'_>, id: &str) -> Result<Option<NameNorms>, SqlError> {
    view.query_opt(
        "SELECT company_full_norm, project_name_norm FROM prj_registry WHERE id = ?1",
        &[Param::from(id)],
        |row| Ok((row.get_opt_text(0)?, row.get_opt_text(1)?)),
    )
}

// ---------------------------------------------------------------------------------------------
// 写：创建、修改、状态
// ---------------------------------------------------------------------------------------------

/// 新建一个处于 `creating` 的项目（创建的第一阶段）。`is_default` 的项目属性可以全空；
/// 部分唯一索引保证至多一个未在删除的默认项目、且正式项目的“公司全称 + 项目名称”唯一。
pub(super) fn insert_creating(
    tx: &mut Tx<'_>,
    id: &str,
    is_default: bool,
    attrs: &Attrs,
) -> Result<(), SqlError> {
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    let company_norm = attrs.company_norm();
    let project_norm = attrs.project_norm();
    tx.execute(
        "INSERT INTO prj_registry (id, state, is_default, company_full_name, company_short_name, \
         company_english_name, uscc, project_name, project_type, period_start, period_end, \
         authorization_ref, remark, company_full_norm, project_name_norm, norm_version, \
         created_by, created_hlc) \
         VALUES (?1, 'creating', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
        &[
            Param::from(id),
            Param::from(is_default),
            Param::from(attrs.company_name.as_ref()),
            Param::from(attrs.short_name.as_ref()),
            Param::from(attrs.english_name.as_ref()),
            Param::from(attrs.uscc.as_ref()),
            Param::from(attrs.project_name.as_ref()),
            Param::from(attrs.project_type.as_ref()),
            Param::from(attrs.period_start.as_ref()),
            Param::from(attrs.period_end.as_ref()),
            Param::from(attrs.authorization.as_ref()),
            Param::from(attrs.remark.as_ref()),
            Param::from(company_norm.as_ref()),
            Param::from(project_norm.as_ref()),
            Param::from(NORM_VERSION),
            Param::from(&client),
            Param::from(hlc),
        ],
    )?;
    Ok(())
}

/// 修改属性与默认标记：只有项目当前状态等于 `expected` 才更新。返回是否更新了一行。
pub(super) fn update_attrs(
    tx: &mut Tx<'_>,
    id: &str,
    expected: ProjectState,
    is_default: bool,
    attrs: &Attrs,
) -> Result<bool, SqlError> {
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    let company_norm = attrs.company_norm();
    let project_norm = attrs.project_norm();
    let changed = tx.execute(
        "UPDATE prj_registry SET is_default = ?3, company_full_name = ?4, company_short_name = ?5, \
         company_english_name = ?6, uscc = ?7, project_name = ?8, project_type = ?9, \
         period_start = ?10, period_end = ?11, authorization_ref = ?12, remark = ?13, \
         company_full_norm = ?14, project_name_norm = ?15, norm_version = ?16, \
         updated_by = ?17, updated_hlc = ?18 \
         WHERE id = ?1 AND state = ?2",
        &[
            Param::from(id),
            Param::from(expected.as_str()),
            Param::from(is_default),
            Param::from(attrs.company_name.as_ref()),
            Param::from(attrs.short_name.as_ref()),
            Param::from(attrs.english_name.as_ref()),
            Param::from(attrs.uscc.as_ref()),
            Param::from(attrs.project_name.as_ref()),
            Param::from(attrs.project_type.as_ref()),
            Param::from(attrs.period_start.as_ref()),
            Param::from(attrs.period_end.as_ref()),
            Param::from(attrs.authorization.as_ref()),
            Param::from(attrs.remark.as_ref()),
            Param::from(company_norm.as_ref()),
            Param::from(project_norm.as_ref()),
            Param::from(NORM_VERSION),
            Param::from(&client),
            Param::from(hlc),
        ],
    )?;
    Ok(changed == 1)
}

/// 新增（或复活）一个别名。
pub(super) fn upsert_alias(
    tx: &mut Tx<'_>,
    project_id: &str,
    alias: &str,
    alias_norm: &str,
) -> Result<(), SqlError> {
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    tx.execute(
        "INSERT INTO prj_alias (project_id, alias_norm, alias, kind, created_by, created_hlc) \
         VALUES (?1, ?2, ?3, 'alias', ?4, ?5) \
         ON CONFLICT(project_id, alias_norm) DO UPDATE SET alias = excluded.alias, deleted = 0, \
         updated_by = excluded.created_by, updated_hlc = excluded.created_hlc",
        &[
            Param::from(project_id),
            Param::from(alias_norm),
            Param::from(alias),
            Param::from(&client),
            Param::from(hlc),
        ],
    )?;
    Ok(())
}

/// 删除一个别名（墓碑）。
pub(super) fn tombstone_alias(
    tx: &mut Tx<'_>,
    project_id: &str,
    alias_norm: &str,
) -> Result<(), SqlError> {
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    tx.execute(
        "UPDATE prj_alias SET deleted = 1, updated_by = ?3, updated_hlc = ?4 \
         WHERE project_id = ?1 AND alias_norm = ?2 AND deleted = 0",
        &[
            Param::from(project_id),
            Param::from(alias_norm),
            Param::from(&client),
            Param::from(hlc),
        ],
    )?;
    Ok(())
}

/// 新增（或复活）一个标签。
pub(super) fn upsert_tag(tx: &mut Tx<'_>, project_id: &str, tag: &str) -> Result<(), SqlError> {
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    tx.execute(
        "INSERT INTO prj_tag (project_id, tag, created_by, created_hlc) VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT(project_id, tag) DO UPDATE SET deleted = 0, \
         updated_by = excluded.created_by, updated_hlc = excluded.created_hlc",
        &[
            Param::from(project_id),
            Param::from(tag),
            Param::from(&client),
            Param::from(hlc),
        ],
    )?;
    Ok(())
}

/// 删除一个标签（墓碑）。
pub(super) fn tombstone_tag(tx: &mut Tx<'_>, project_id: &str, tag: &str) -> Result<(), SqlError> {
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    tx.execute(
        "UPDATE prj_tag SET deleted = 1, updated_by = ?3, updated_hlc = ?4 \
         WHERE project_id = ?1 AND tag = ?2 AND deleted = 0",
        &[
            Param::from(project_id),
            Param::from(tag),
            Param::from(&client),
            Param::from(hlc),
        ],
    )?;
    Ok(())
}

/// 状态迁移：只有当前状态等于 `from` 才更新。返回是否更新了一行。
pub(super) fn transition(
    tx: &mut Tx<'_>,
    id: &str,
    from: ProjectState,
    to: ProjectState,
) -> Result<bool, SqlError> {
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    let changed = tx.execute(
        "UPDATE prj_registry SET state = ?3, updated_by = ?4, updated_hlc = ?5 \
         WHERE id = ?1 AND state = ?2",
        &[
            Param::from(id),
            Param::from(from.as_str()),
            Param::from(to.as_str()),
            Param::from(&client),
            Param::from(hlc),
        ],
    )?;
    Ok(changed == 1)
}

/// 创建的第二阶段：`creating → active`。它是创建的一部分，不算对项目的修改，所以不更新 `updated_*`
/// （新建的项目 `updated_at` 为空，之后的第一次修改才有）。返回是否更新了一行。
pub(super) fn activate(tx: &mut Tx<'_>, id: &str) -> Result<bool, SqlError> {
    let changed = tx.execute(
        "UPDATE prj_registry SET state = 'active' WHERE id = ?1 AND state = 'creating'",
        &[Param::from(id)],
    )?;
    Ok(changed == 1)
}

/// 删除的第一阶段：`active` 或 `archived` 的项目置为 `deleting`，同时存下删除之前测得的规模与清单摘要
/// （第二阶段被中断后由恢复重做时直接取用，不在已经残缺的目录上重新测量）。返回是否更新了一行。
pub(super) fn begin_delete(
    tx: &mut Tx<'_>,
    id: &str,
    measured: &Measure,
) -> Result<bool, SqlError> {
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    let count = |value: u64| i64::try_from(value).unwrap_or(i64::MAX);
    let changed = tx.execute(
        "UPDATE prj_registry SET state = 'deleting', updated_by = ?2, updated_hlc = ?3,          delete_object_count = ?4, delete_file_count = ?5, delete_byte_count = ?6,          delete_manifest_digest = ?7          WHERE id = ?1 AND state IN ('active', 'archived')",
        &[
            Param::from(id),
            Param::from(&client),
            Param::from(hlc),
            Param::from(count(measured.objects)),
            Param::from(count(measured.files)),
            Param::from(count(measured.bytes)),
            Param::from(&measured.manifest_digest),
        ],
    )?;
    Ok(changed == 1)
}

/// 删除的第一阶段存下的测量值；没有（旧数据，或只是把状态改成了 `deleting`）为 `None`。
pub(super) fn saved_measure(view: &Query<'_>, id: &str) -> Result<Option<Measure>, SqlError> {
    let row = view.query_opt(
        "SELECT delete_object_count, delete_file_count, delete_byte_count, delete_manifest_digest          FROM prj_registry WHERE id = ?1",
        &[Param::from(id)],
        |row| {
            Ok((
                row.get_opt_i64(0)?,
                row.get_opt_i64(1)?,
                row.get_opt_i64(2)?,
                row.get_opt_text(3)?,
            ))
        },
    )?;
    let count = |value: i64| u64::try_from(value).unwrap_or(0);
    Ok(match row {
        Some((Some(objects), Some(files), Some(bytes), Some(manifest_digest))) => Some(Measure {
            objects: count(objects),
            files: count(files),
            bytes: count(bytes),
            manifest_digest,
        }),
        _ => None,
    })
}

/// 物理删除一个项目的全部登记（注册表、别名、标签、当前上下文）。
/// 注册表是 R 类“本机注册”表，销毁时物理删除（storage.md 第 3 节）。
pub(super) fn delete_project_rows(tx: &mut Tx<'_>, id: &str) -> Result<(), SqlError> {
    for sql in [
        "DELETE FROM prj_context WHERE project_id = ?1",
        "DELETE FROM prj_config WHERE project_id = ?1",
        "DELETE FROM prj_alias WHERE project_id = ?1",
        "DELETE FROM prj_tag WHERE project_id = ?1",
        "DELETE FROM prj_registry WHERE id = ?1",
    ] {
        tx.execute(sql, &[Param::from(id)])?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// 项目层配置（ARC-013，迁移 v4）
// ---------------------------------------------------------------------------------------------

/// 一个项目在项目层设置过的（键，值文本），按键排序；墓碑不算。
pub(super) fn config_values(view: &Query<'_>, id: &str) -> Result<Vec<(String, String)>, SqlError> {
    view.query_all(
        "SELECT key, value FROM prj_config WHERE project_id = ?1 AND deleted = 0 ORDER BY key",
        &[Param::from(id)],
        |row| Ok((row.get_text(0)?, row.get_text(1)?)),
    )
}

/// 设置（或复活）项目层的一个键。
pub(super) fn upsert_config(
    tx: &mut Tx<'_>,
    project_id: &str,
    key: &str,
    value: &str,
) -> Result<(), SqlError> {
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    tx.execute(
        "INSERT INTO prj_config (project_id, key, value, created_by, created_hlc) \
         VALUES (?1, ?2, ?3, ?4, ?5) \
         ON CONFLICT(project_id, key) DO UPDATE SET value = excluded.value, deleted = 0, \
         updated_by = excluded.created_by, updated_hlc = excluded.created_hlc",
        &[
            Param::from(project_id),
            Param::from(key),
            Param::from(value),
            Param::from(&client),
            Param::from(hlc),
        ],
    )?;
    Ok(())
}

/// 测试：一个项目在 `prj_config` 里的行数，含墓碑。
#[cfg(test)]
pub(super) fn config_rows_with_tombstones(view: &Query<'_>, id: &str) -> Result<i64, SqlError> {
    view.query_i64(
        "SELECT count(*) FROM prj_config WHERE project_id = ?1",
        &[Param::from(id)],
    )
}

/// 删除项目层的一个键（墓碑）。
pub(super) fn tombstone_config(
    tx: &mut Tx<'_>,
    project_id: &str,
    key: &str,
) -> Result<(), SqlError> {
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    tx.execute(
        "UPDATE prj_config SET deleted = 1, updated_by = ?3, updated_hlc = ?4 \
         WHERE project_id = ?1 AND key = ?2 AND deleted = 0",
        &[
            Param::from(project_id),
            Param::from(key),
            Param::from(&client),
            Param::from(hlc),
        ],
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// 当前项目上下文（L 类，本机状态）
// ---------------------------------------------------------------------------------------------

/// `project use` 设定的当前项目；没有设定过为 `None`。
pub(super) fn current_context(view: &Query<'_>) -> Result<Option<String>, SqlError> {
    view.query_opt(
        "SELECT project_id FROM prj_context WHERE name = 'current'",
        &[],
        |row| row.get_text(0),
    )
}

/// 设定当前项目，返回之前设定的项目 ID。
pub(super) fn set_context(
    tx: &mut Tx<'_>,
    id: &str,
    updated_at: &str,
) -> Result<Option<String>, SqlError> {
    let previous = current_context(&tx.query_view())?;
    tx.execute(
        "INSERT INTO prj_context (name, project_id, updated_at) VALUES ('current', ?1, ?2) \
         ON CONFLICT(name) DO UPDATE SET project_id = excluded.project_id, \
         updated_at = excluded.updated_at",
        &[Param::from(id), Param::from(updated_at)],
    )?;
    Ok(previous)
}

// ---------------------------------------------------------------------------------------------
// 销毁记录
// ---------------------------------------------------------------------------------------------

/// 写销毁记录：只含项目 ID、时间、计数与摘要，不含任何名称（LOG-008、PRJ-009）。已有记录时保持原样（重试幂等）。
pub(super) fn insert_destroyed(tx: &mut Tx<'_>, record: &DestroyedRecord) -> Result<(), SqlError> {
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    tx.execute(
        "INSERT INTO prj_destroyed (project_id, destroyed_at, object_count, file_count, byte_count, \
         manifest_digest, name_digest, created_by, created_hlc) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9) ON CONFLICT(project_id) DO NOTHING",
        &[
            Param::from(&record.project_id),
            Param::from(&record.destroyed_at),
            Param::from(record.object_count),
            Param::from(record.file_count),
            Param::from(record.byte_count),
            Param::from(record.manifest_digest.as_ref()),
            Param::from(record.name_digest.as_ref()),
            Param::from(&client),
            Param::from(hlc),
        ],
    )?;
    Ok(())
}

/// 全部销毁记录，按销毁先后。
pub(super) fn all_destroyed(view: &Query<'_>) -> Result<Vec<DestroyedRecord>, SqlError> {
    view.query_all(
        "SELECT project_id, destroyed_at, object_count, file_count, byte_count, \
         manifest_digest, name_digest FROM prj_destroyed WHERE deleted = 0 \
         ORDER BY destroyed_at, project_id",
        &[],
        |row| {
            Ok(DestroyedRecord {
                project_id: row.get_text(0)?,
                destroyed_at: row.get_text(1)?,
                object_count: row.get_i64(2)?,
                file_count: row.get_i64(3)?,
                byte_count: row.get_i64(4)?,
                manifest_digest: row.get_opt_text(5)?,
                name_digest: row.get_opt_text(6)?,
            })
        },
    )
}

/// 销毁记录的条数（测试与 `doctor` 用）。
// 只有测试使用（经 `project::destroyed_count`）
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn destroyed_count(view: &Query<'_>) -> Result<i64, SqlError> {
    view.query_i64("SELECT count(*) FROM prj_destroyed", &[])
}

/// 测试：把一个项目直接置为某个状态（模拟另一个命令做了第一阶段）。
#[cfg(test)]
pub(super) fn force_state(tx: &mut Tx<'_>, id: &str, state: ProjectState) -> Result<(), SqlError> {
    tx.execute(
        "UPDATE prj_registry SET state = ?2 WHERE id = ?1",
        &[Param::from(id), Param::from(state.as_str())],
    )?;
    Ok(())
}
