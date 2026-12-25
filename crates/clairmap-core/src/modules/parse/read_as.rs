//! 用户指定的读法在解析一侧的事实（D201）：某个任务实际按什么读、读成了什么。导入回执、`doc reparse` 与 `doc show` 共用。
//!
//! 依据是任务状态与代次摘要（`prs_result` 的三列），不看资料现在存着的选择：排队期间选择可能又被改过。

use std::collections::BTreeMap;

use clairmap_contracts::ir::QualityFlag;
use clairmap_contracts::read_as::TableContent;

use super::store;
use crate::infra::db::{Query, SqlError};
use crate::infra::jobs::{self, LatestTask, TaskState};

/// 一代成功结果的读法摘要。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Published {
    pub(crate) generation: u32,
    /// 认领之后派发的是用户指定的表格读法。
    pub(crate) table: bool,
    /// 识别出的格式。
    pub(crate) detected: Option<String>,
    pub(crate) content: Option<TableContent>,
    /// 结果被截断或部分失败。
    pub(crate) partial: bool,
}

impl Published {
    /// 用户指定了表格，而且确实读成了 TSV。
    pub(crate) fn is_table(&self) -> bool {
        self.table && self.detected.as_deref() == Some("tsv")
    }
}

/// 一个解析任务的读法事实。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TaskReading {
    pub(crate) generation: u32,
    pub(crate) state: TaskState,
    /// 任务成功时它的结果；等口令、失败的尝试没有。
    pub(crate) published: Option<Published>,
}

/// 旧库还没有这几列（只读打开、没有升级）时，各处一律不给读法。
pub(crate) fn recorded(view: &Query<'_>) -> Result<bool, SqlError> {
    crate::infra::db::has_migration(view, "prs", 4)
}

/// 各任务的读法事实，按任务 ID。不认识的任务不在结果里。
pub(crate) fn of_tasks(
    view: &Query<'_>,
    tasks: &[String],
) -> Result<BTreeMap<String, TaskReading>, SqlError> {
    let found = jobs::parse_tasks(view, tasks)?;
    readings(view, found)
}

/// 资料某一代任务的读法事实。
pub(crate) fn of_generation(
    view: &Query<'_>,
    document: &str,
    generation: u32,
) -> Result<Option<TaskReading>, SqlError> {
    let Some(task) = jobs::parse_task_of(view, document, generation)? else {
        return Ok(None);
    };
    Ok(readings(view, vec![task])?.into_values().next())
}

/// 资料最近一代任务的读法事实。
pub(crate) fn latest(view: &Query<'_>, document: &str) -> Result<Option<TaskReading>, SqlError> {
    let Some(task) = jobs::latest_task(view, document)? else {
        return Ok(None);
    };
    Ok(readings(view, vec![task])?.into_values().next())
}

/// 多份资料各自最近一代任务的读法事实，按资料 ID；没有任务的不在结果里。
pub(crate) fn latest_of(
    view: &Query<'_>,
    documents: &[String],
) -> Result<BTreeMap<String, TaskReading>, SqlError> {
    let tasks = jobs::latest_tasks(view, documents)?;
    let subjects: Vec<(String, String)> = tasks
        .iter()
        .map(|task| (task.subject_id.clone(), task.task_id.clone()))
        .collect();
    let mut found = readings(view, tasks)?;
    Ok(subjects
        .into_iter()
        .filter_map(|(document, task)| Some((document, found.remove(&task)?)))
        .collect())
}

/// 资料当前生效（最近一次成功）的结果的读法摘要。
pub(crate) fn current(view: &Query<'_>, document: &str) -> Result<Option<Published>, SqlError> {
    store::current_reading(view, document)
}

/// 这一代派发时是不是按用户指定的表格读的；没有记录的算不是。
pub(crate) fn was_table(
    view: &Query<'_>,
    document: &str,
    generation: u32,
) -> Result<bool, SqlError> {
    Ok(store::published_readings(view, &[(document, generation)])?
        .into_values()
        .next()
        .is_some_and(|reading| reading.table))
}

/// 一次解析运行里按用户指定读成表格的份数（审计用）。
pub(super) fn tables_read_by(view: &Query<'_>, op_id: &str) -> Result<u64, SqlError> {
    let done = jobs::tasks_done_by(view, op_id)?;
    if done.is_empty() {
        return Ok(0);
    }
    Ok(of_tasks(view, &done)?
        .values()
        .filter(|reading| reading.published.as_ref().is_some_and(Published::is_table))
        .count() as u64)
}

/// 当前读法的起始代次（storage.md 第 6.3.5 节）：证据早于它的位置选择不再有效。没有切换过读法、旧结果与旧库都为空。
pub(crate) fn boundary(view: &Query<'_>, document: &str) -> Result<Option<u32>, SqlError> {
    if !recorded(view)? {
        return Ok(None);
    }
    store::current_read_as_from(view, document)
}

fn readings(
    view: &Query<'_>,
    tasks: Vec<LatestTask>,
) -> Result<BTreeMap<String, TaskReading>, SqlError> {
    let done: Vec<(&str, u32)> = tasks
        .iter()
        .filter(|task| task.state == TaskState::Done)
        .map(|task| (task.subject_id.as_str(), task.generation))
        .collect();
    let mut published = store::published_readings(view, &done)?;
    Ok(tasks
        .into_iter()
        .map(|task| {
            let found = published.remove(&(task.subject_id, task.generation));
            (
                task.task_id,
                TaskReading {
                    generation: task.generation,
                    state: task.state,
                    published: found,
                },
            )
        })
        .collect())
}

/// 库里存的单元格情况 → 契约枚举；不认识的值当作没有。
pub(super) fn content_of(text: Option<String>) -> Option<TableContent> {
    text.and_then(|text| serde_json::from_value(serde_json::Value::String(text)).ok())
}

/// 结果是不是只覆盖了资料的一部分。
pub(super) fn is_partial(quality: Option<&str>, omitted_blocks: i64) -> bool {
    omitted_blocks > 0
        || store::quality_from_json(quality)
            .iter()
            .any(|flag| matches!(flag, QualityFlag::Truncated | QualityFlag::PartialFailure))
}

/// 测试用：不经 worker 发布一代结果，读法摘要按给定的写。
#[cfg(test)]
pub(crate) fn seed_published(
    tx: &mut crate::infra::db::Tx<'_>,
    claimed: &jobs::Claimed,
    detected: &str,
    table: bool,
    content: Option<&str>,
) -> Result<(), SqlError> {
    use crate::infra::db::Param;
    tx.execute(
        "UPDATE prs_result SET state = 'superseded' WHERE document_id = ?1",
        &[claimed.subject_id.as_str().into()],
    )?;
    let (hlc, client) = (tx.hlc_packed(), tx.client_id().to_string());
    tx.execute(
        "INSERT INTO prs_result (document_id, generation, state, task_id, parser_id, \
         parser_version, detected, read_as, read_as_from_generation, read_as_table_content, \
         created_hlc, created_by) \
         VALUES (?1, ?2, 'current', ?3, 'clairmap.table', '1', ?4, ?5, ?2, ?6, ?7, ?8)",
        &[
            claimed.subject_id.as_str().into(),
            Param::from(i64::from(claimed.generation)),
            claimed.task_id.as_str().into(),
            detected.into(),
            Param::from(table.then_some("table")),
            Param::from(content),
            hlc.into(),
            client.as_str().into(),
        ],
    )?;
    Ok(())
}
