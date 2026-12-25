//! 项目库的 `llm_queue`、`llm_job`、`llm_call`、`llm_candidate`。

use clairmap_contracts::llm_cmd::LlmTask;

use super::super::lifecycle::LegacyDictionaryJob;
use super::{from_text, text};
use crate::infra::db::{Param, Query, Row, SqlError, Tx};

// ---------------------------------------------------------------------------------------------
// 队列开关
// ---------------------------------------------------------------------------------------------

pub(crate) fn paused(view: &Query<'_>) -> Result<bool, SqlError> {
    Ok(view
        .query_opt(
            "SELECT paused FROM llm_queue WHERE queue_id = 'queue'",
            &[],
            |row| row.get_i64(0),
        )?
        .is_some_and(|paused| paused != 0))
}

pub(crate) fn set_paused(tx: &mut Tx<'_>, paused: bool) -> Result<(), SqlError> {
    let hlc = tx.hlc_packed();
    tx.execute(
        "INSERT INTO llm_queue (queue_id, paused, updated_hlc) VALUES ('queue', ?1, ?2) \
         ON CONFLICT(queue_id) DO UPDATE SET paused = excluded.paused, updated_hlc = excluded.updated_hlc",
        &[Param::from(paused), Param::from(hlc)],
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// 任务
// ---------------------------------------------------------------------------------------------

pub(crate) const QUEUED: &str = "queued";
pub(crate) const RUNNING: &str = "running";
pub(crate) const DONE: &str = "done";
pub(crate) const FAILED: &str = "failed";
/// 命中判断判好了一部分，已生效；旧版程序不认得，原样显示。
pub(crate) const PARTIAL: &str = "partial";
pub(crate) const CANCELLED: &str = "cancelled";

/// 一行任务。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct JobRow {
    pub(crate) job_id: String,
    pub(crate) task: LlmTask,
    pub(crate) document_id: String,
    pub(crate) priority: i64,
    pub(crate) state: String,
    pub(crate) pinned_config: Option<String>,
    pub(crate) config_name: Option<String>,
    pub(crate) model: Option<String>,
    pub(crate) template: Option<String>,
    pub(crate) chunks_total: i64,
    pub(crate) chunks_done: i64,
    pub(crate) est_tokens: i64,
    pub(crate) error_class: Option<String>,
    pub(crate) created_hlc: i64,
    pub(crate) relation_eval: bool,
    pub(crate) bulk_scope: bool,
    pub(crate) compact_eval: bool,
    pub(crate) updated_hlc: i64,
}

const JOB_COLUMNS: &str = "run_id, task, document_id, priority, state, pinned_config, config_name, model, template, \
     chunks_total, chunks_done, est_tokens, error_class, created_hlc, relation_eval, bulk_scope, compact_eval, updated_hlc";

fn job_row(row: &Row<'_>) -> Result<JobRow, SqlError> {
    Ok(JobRow {
        job_id: row.get_text(0)?,
        task: from_text(&row.get_text(1)?).ok_or(SqlError::row_shape(1))?,
        document_id: row.get_text(2)?,
        priority: row.get_i64(3)?,
        state: row.get_text(4)?,
        pinned_config: row.get_opt_text(5)?,
        config_name: row.get_opt_text(6)?,
        model: row.get_opt_text(7)?,
        template: row.get_opt_text(8)?,
        chunks_total: row.get_i64(9)?,
        chunks_done: row.get_i64(10)?,
        est_tokens: row.get_i64(11)?,
        error_class: row.get_opt_text(12)?,
        created_hlc: row.get_i64(13)?,
        relation_eval: row.get_i64(14)? != 0,
        bulk_scope: row.get_i64(15)? != 0,
        compact_eval: row.get_i64(16)? != 0,
        updated_hlc: row.get_i64(17)?,
    })
}

pub(crate) fn insert_job(
    tx: &mut Tx<'_>,
    job_id: &str,
    task: LlmTask,
    document_id: &str,
    priority: i64,
    pinned_config: Option<&str>,
) -> Result<(), SqlError> {
    let hlc = tx.hlc_packed();
    let task = text(&task);
    tx.execute(
        "INSERT INTO llm_job (run_id, task, document_id, priority, state, pinned_config, created_hlc, updated_hlc) \
         VALUES (?1, ?2, ?3, ?4, 'queued', ?5, ?6, ?6)",
        &[
            Param::from(job_id),
            Param::from(task.as_str()),
            Param::from(document_id),
            Param::from(priority),
            Param::from(pinned_config),
            Param::from(hlc),
        ],
    )?;
    Ok(())
}

pub(crate) fn job(view: &Query<'_>, job_id: &str) -> Result<Option<JobRow>, SqlError> {
    view.query_opt(
        &format!("SELECT {JOB_COLUMNS} FROM llm_job WHERE run_id = ?1"),
        &[Param::from(job_id)],
        job_row,
    )
}

/// 没结束的任务（排队与运行中），按执行顺序。
pub(crate) fn open_jobs(view: &Query<'_>) -> Result<Vec<JobRow>, SqlError> {
    view.query_all(
        &format!(
            "SELECT {JOB_COLUMNS} FROM llm_job WHERE state IN ('queued', 'running') \
             ORDER BY state = 'running' DESC, priority DESC, work_value DESC, created_hlc, run_id"
        ),
        &[],
        job_row,
    )
}

pub(crate) fn job_is_open(view: &Query<'_>, doc: &str, task: LlmTask) -> Result<bool, SqlError> {
    view.query_opt("SELECT 1 FROM llm_job WHERE document_id = ?1 AND task = ?2 AND state IN ('queued', 'running') LIMIT 1",
        &[Param::from(doc), Param::from(task.as_str())], |row| row.get_i64(0)).map(|row| row.is_some())
}

pub(crate) fn completed_for_generation(
    view: &Query<'_>,
    job: &str,
    generation: u32,
) -> Result<bool, SqlError> {
    view.query_opt(
        "SELECT COALESCE(j.header_generation,
            (SELECT json_extract(c.params, '$.parse_generation') FROM llm_call c
             WHERE c.run_id = j.run_id AND c.status = 'ok' ORDER BY c.chunk, c.attempt LIMIT 1))
         FROM llm_job j WHERE j.run_id = ?1",
        &[Param::from(job)],
        |row| row.get_opt_i64(0),
    )
    .map(|row| row.flatten() == Some(i64::from(generation)))
}

/// 旧版生产任务可收词的分区。注销和重跑保留已完成的任务行。
pub(crate) fn legacy_dictionary_jobs(
    view: &Query<'_>,
    after: i64,
) -> Result<Vec<LegacyDictionaryJob>, SqlError> {
    view.query_all(
        "SELECT run_id, document_id, updated_hlc, task = 'header_map', header_generation
         FROM llm_job
         WHERE state = 'done' AND updated_hlc > ?1 AND relation_eval = 0 AND compact_eval = 0
           AND task IN ('header_map', 'block_extract', 'note_extract')",
        &[after.into()],
        |row| {
            Ok(LegacyDictionaryJob {
                id: row.get_text(0)?,
                document: row.get_text(1)?,
                completed_hlc: row.get_i64(2)?,
                header: row.get_i64(3)? != 0,
                generation: row
                    .get_opt_i64(4)?
                    .and_then(|value| u32::try_from(value).ok()),
            })
        },
    )
}

pub(crate) struct LegacyAnalysisTrace {
    pub(crate) document: String,
    pub(crate) run: String,
    pub(crate) task: String,
    pub(crate) template: Option<String>,
    pub(crate) candidate: Option<String>,
    pub(crate) classified: bool,
}

/// 按任务汇集历史痕迹。候选墓碑、未成功的任务和不认识的类型都参与核对。
pub(crate) fn legacy_analysis_traces(
    view: &Query<'_>,
) -> Result<Vec<LegacyAnalysisTrace>, SqlError> {
    view.query_all(
        "SELECT document_id, run_id, task, NULL, NULL, 0 FROM llm_job
         UNION
         SELECT j.document_id, c.run_id, j.task, c.template, NULL, 0
           FROM llm_call c JOIN llm_job j ON j.run_id = c.run_id
         UNION
         SELECT document_id, run_id, task, NULL, kind,
                task='classify' AND kind='classification' AND label='category' AND state='accepted'
           FROM llm_candidate",
        &[],
        |row| {
            Ok(LegacyAnalysisTrace {
                document: row.get_text(0)?,
                run: row.get_text(1)?,
                task: row.get_text(2)?,
                template: row.get_opt_text(3)?,
                candidate: row.get_opt_text(4)?,
                classified: row.get_i64(5)? != 0,
            })
        },
    )
}

/// 同类型候选的原值可逐词排疑。其他类型只说明正文曾有已接受候选。
pub(crate) fn legacy_dictionary_body_candidates(
    view: &Query<'_>,
    document: &str,
    label: &str,
) -> Result<Vec<Option<String>>, SqlError> {
    view.query_all(
        "SELECT DISTINCT CASE WHEN label = ?2 THEN value END FROM llm_candidate
         WHERE document_id = ?1 AND deleted = 0 AND state = 'accepted'
           AND kind = 'entity' AND task IN ('block_extract', 'note_extract')",
        &[document.into(), label.into()],
        |row| row.get_opt_text(0),
    )
}

/// 最近的任务（含已结束的），至多 `limit` 条，新的在前。
pub(crate) fn recent_jobs(view: &Query<'_>, limit: u32) -> Result<Vec<JobRow>, SqlError> {
    view.query_all(
        &format!(
            "SELECT {JOB_COLUMNS} FROM llm_job ORDER BY created_hlc DESC, run_id DESC LIMIT ?1"
        ),
        &[Param::from(limit)],
        job_row,
    )
}

/// 设置自动排序分数，不改变调用方指定的优先级。
pub(crate) fn set_work_value(
    tx: &mut Tx<'_>,
    job_id: &str,
    value: i64,
    relation_eval: bool,
    bulk_scope: bool,
    compact_eval: bool,
) -> Result<(), SqlError> {
    tx.execute(
        "UPDATE llm_job SET work_value = ?2, relation_eval = ?3, bulk_scope = ?4, compact_eval = ?5 WHERE run_id = ?1",
        &[
            Param::from(job_id),
            Param::from(value),
            Param::from(relation_eval),
            Param::from(bulk_scope),
            Param::from(compact_eval),
        ],
    )?;
    Ok(())
}

/// 按消费顺序取下一组待运行任务。
pub(crate) fn next_queued(view: &Query<'_>) -> Result<Vec<JobRow>, SqlError> {
    view.query_all(
        &format!("SELECT {JOB_COLUMNS} FROM llm_job WHERE state = 'queued' ORDER BY priority DESC, work_value DESC, created_hlc, run_id LIMIT 4"),
        &[], job_row,
    )
}

/// 同一文档、同一任务的最近一个任务；`only_done` 时只看结果已生效的（完成，或命中判断的部分完成），
/// 否则不论状态。`exclude` 是要跳过的任务 ID。
pub(crate) fn latest_job_for(
    view: &Query<'_>,
    document_id: &str,
    task: LlmTask,
    exclude: Option<&str>,
    only_done: bool,
) -> Result<Option<JobRow>, SqlError> {
    let task = text(&task);
    view.query_opt(
        &format!(
            "SELECT {JOB_COLUMNS} FROM llm_job WHERE document_id = ?1 AND task = ?2 \
             AND run_id IS NOT ?3 AND (?4 = 0 OR (state IN ('done', 'partial') AND relation_eval = 0 AND compact_eval = 0)) \
             ORDER BY created_hlc DESC, run_id DESC LIMIT 1"
        ),
        &[
            Param::from(document_id),
            Param::from(task.as_str()),
            Param::from(exclude),
            Param::from(only_done),
        ],
        job_row,
    )
}

/// 这一个之前、紧挨着的一串只判好一部分的命中判断，从新到旧。
pub(in crate::modules::llm) fn partial_jobs_before(
    view: &Query<'_>,
    job: &JobRow,
) -> Result<Vec<JobRow>, SqlError> {
    let earlier = view.query_all(
        &format!(
            "SELECT {JOB_COLUMNS} FROM llm_job WHERE document_id = ?1 AND task = 'hit_judge' \
             AND state IN ('done', 'partial') AND (created_hlc, run_id) < (?2, ?3) \
             ORDER BY created_hlc DESC, run_id DESC"
        ),
        &[
            Param::from(job.document_id.as_str()),
            Param::from(job.created_hlc),
            Param::from(job.job_id.as_str()),
        ],
        job_row,
    )?;
    Ok(earlier
        .into_iter()
        .take_while(|job| job.state == PARTIAL)
        .collect())
}

/// 同一份输入在这份文档的命中判断里，有几轮答得不合规。换了更高档、对方却没答上来的那一轮不算。
pub(in crate::modules::llm) fn invalid_rounds(
    view: &Query<'_>,
    document_id: &str,
    input_sha256: &str,
) -> Result<u32, SqlError> {
    view.query_row(
        "SELECT count(DISTINCT c.run_id) FROM llm_job j JOIN llm_call c ON c.run_id = j.run_id \
         WHERE j.document_id = ?1 AND j.task = 'hit_judge' AND c.input_sha256 = ?2 \
         AND c.status = 'invalid_output' AND NOT EXISTS (SELECT 1 FROM llm_call n \
           WHERE n.run_id = c.run_id AND n.chunk = c.chunk AND n.attempt > c.attempt \
           AND n.status <> 'invalid_output')",
        &[Param::from(document_id), Param::from(input_sha256)],
        |row| row.get_i64(0),
    )
    .map(|count| u32::try_from(count).unwrap_or(u32::MAX))
}

/// 同一文档、同一任务最近一次以 `error_class` 失败的正式任务。
pub(in crate::modules::llm) fn latest_failed_job(
    view: &Query<'_>,
    document_id: &str,
    task: LlmTask,
    error_class: &str,
) -> Result<Option<String>, SqlError> {
    view.query_opt(
        "SELECT run_id FROM llm_job WHERE document_id = ?1 AND task = ?2 AND state = 'failed' \
         AND error_class = ?3 AND relation_eval = 0 AND compact_eval = 0 \
         ORDER BY created_hlc DESC, run_id DESC LIMIT 1",
        &[
            Param::from(document_id),
            Param::from(task.as_str()),
            Param::from(error_class),
        ],
        |row| row.get_text(0),
    )
}

/// 短笔记和按文件处理的长笔记写同一分区；较旧的另一任务不能覆盖较新的发布。
pub(crate) fn newer_publication_exists(
    view: &Query<'_>,
    job: &JobRow,
    note: bool,
) -> Result<bool, SqlError> {
    view.query_opt(
        "SELECT 1 FROM llm_job WHERE document_id = ?1 AND (task = ?2 OR (?3 AND task IN ('block_extract', 'note_extract'))) \
         AND state = 'done' AND relation_eval = 0 AND compact_eval = 0 AND (created_hlc, run_id) > (?4, ?5) LIMIT 1",
        &[Param::from(job.document_id.as_str()), Param::from(job.task.as_str()), Param::from(note), Param::from(job.created_hlc), Param::from(job.job_id.as_str())],
        |row| row.get_i64(0),
    ).map(|row| row.is_some())
}

/// 开始执行：写入配置、模型、模板与分块数。
pub(crate) fn start_job(
    tx: &mut Tx<'_>,
    job_id: &str,
    config_name: &str,
    model: &str,
    template: &str,
    chunks_total: i64,
    est_tokens: i64,
) -> Result<bool, SqlError> {
    let hlc = tx.hlc_packed();
    let started = tx.execute(
        "UPDATE llm_job SET state = 'running', config_name = ?2, model = ?3, template = ?4, \
         chunks_total = ?5, chunks_done = 0, est_tokens = ?6, error_class = NULL, updated_hlc = ?7 \
         WHERE run_id = ?1 AND state IN ('queued', 'running')",
        &[
            Param::from(job_id),
            Param::from(config_name),
            Param::from(model),
            Param::from(template),
            Param::from(chunks_total),
            Param::from(est_tokens),
            Param::from(hlc),
        ],
    )? > 0;
    if started {
        retire_job_candidates(tx, job_id)?;
    }
    Ok(started)
}

/// 表头任务记录当前规划所用的解析代。
pub(crate) fn set_header_generation(
    tx: &mut Tx<'_>,
    job_id: &str,
    generation: u32,
) -> Result<(), SqlError> {
    tx.execute(
        "UPDATE llm_job SET header_generation = ?2 WHERE run_id = ?1",
        &[Param::from(job_id), Param::from(i64::from(generation))],
    )?;
    Ok(())
}

/// 同一任务从头重做时退役上一轮候选，保留各轮调用。
fn retire_job_candidates(tx: &mut Tx<'_>, job_id: &str) -> Result<(), SqlError> {
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    tx.execute(
        "UPDATE llm_candidate SET deleted = 1, updated_by = ?2, updated_hlc = ?3 \
         WHERE run_id = ?1 AND deleted = 0",
        &[
            Param::from(job_id),
            Param::from(client.as_str()),
            Param::from(hlc),
        ],
    )?;
    Ok(())
}

pub(crate) fn advance_job(tx: &mut Tx<'_>, job_id: &str, chunks_done: i64) -> Result<(), SqlError> {
    let hlc = tx.hlc_packed();
    tx.execute(
        "UPDATE llm_job SET chunks_done = ?2, updated_hlc = ?3 WHERE run_id = ?1",
        &[
            Param::from(job_id),
            Param::from(chunks_done),
            Param::from(hlc),
        ],
    )?;
    Ok(())
}

/// 结束一个任务（done / partial / failed / cancelled）；只改还没结束的。
pub(crate) fn end_job(
    tx: &mut Tx<'_>,
    job_id: &str,
    state: &str,
    error_class: Option<&str>,
) -> Result<bool, SqlError> {
    let hlc = tx.hlc_packed();
    Ok(tx.execute(
        "UPDATE llm_job SET state = ?2, error_class = ?3, updated_hlc = ?4 \
         WHERE run_id = ?1 AND state IN ('queued', 'running')",
        &[
            Param::from(job_id),
            Param::from(state),
            Param::from(error_class),
            Param::from(hlc),
        ],
    )? > 0)
}

/// 入队时写入估算的分块数与输入 token（给 `llm queue` 估剩余时间）。
pub(crate) fn estimate_job(
    tx: &mut Tx<'_>,
    job_id: &str,
    chunks_total: i64,
    est_tokens: i64,
) -> Result<(), SqlError> {
    tx.execute(
        "UPDATE llm_job SET chunks_total = ?2, est_tokens = ?3 WHERE run_id = ?1",
        &[
            Param::from(job_id),
            Param::from(chunks_total),
            Param::from(est_tokens),
        ],
    )?;
    Ok(())
}

/// 运行中的一个任务改回排队（暂停时）。
pub(crate) fn requeue_job(tx: &mut Tx<'_>, job_id: &str) -> Result<(), SqlError> {
    let hlc = tx.hlc_packed();
    tx.execute(
        "UPDATE llm_job SET state = 'queued', updated_hlc = ?2 WHERE run_id = ?1 AND state = 'running'",
        &[Param::from(job_id), Param::from(hlc)],
    )?;
    Ok(())
}

/// 只取消这一份资料尚未结束的任务，保留已完成的审计标识。
pub(crate) fn cancel_document_jobs(tx: &mut Tx<'_>, document: &str) -> Result<u64, SqlError> {
    let hlc = tx.hlc_packed();
    Ok(tx.execute(
        "UPDATE llm_job SET state = 'cancelled', error_class = 'stale_document', updated_hlc = ?2 \
         WHERE document_id = ?1 AND state IN ('queued', 'running')",
        &[document.into(), hlc.into()],
    )? as u64)
}

pub(crate) fn retire_document_candidates(tx: &mut Tx<'_>, document: &str) -> Result<(), SqlError> {
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    tx.execute(
        "UPDATE llm_candidate SET deleted = 1, updated_by = ?2, updated_hlc = ?3 \
         WHERE document_id = ?1 AND deleted = 0",
        &[document.into(), client.as_str().into(), hlc.into()],
    )?;
    Ok(())
}

/// 取消全部没结束的任务，返回个数。
pub(crate) fn cancel_all(tx: &mut Tx<'_>) -> Result<u64, SqlError> {
    let hlc = tx.hlc_packed();
    let changed = tx.execute(
        "UPDATE llm_job SET state = 'cancelled', updated_hlc = ?1 WHERE state IN ('queued', 'running')",
        &[Param::from(hlc)],
    )?;
    Ok(u64::try_from(changed).unwrap_or(0))
}

/// 中断遗留的运行中任务改回排队（下次消费时从头再做这个任务）。
pub(crate) fn requeue_running(tx: &mut Tx<'_>) -> Result<u64, SqlError> {
    let hlc = tx.hlc_packed();
    let changed = tx.execute(
        "UPDATE llm_job SET state = 'queued', chunks_done = 0, updated_hlc = ?1 WHERE state = 'running'",
        &[Param::from(hlc)],
    )?;
    Ok(u64::try_from(changed).unwrap_or(0))
}

/// 按 ID 或前缀（至少 8 个字符）找任务。
pub(crate) fn jobs_by_prefix(view: &Query<'_>, prefix: &str) -> Result<Vec<String>, SqlError> {
    view.query_all(
        "SELECT run_id FROM llm_job WHERE substr(run_id, 1, length(?1)) = ?1 ORDER BY run_id LIMIT 10",
        &[Param::from(prefix)],
        |row| row.get_text(0),
    )
}

// ---------------------------------------------------------------------------------------------
// 调用记录
// ---------------------------------------------------------------------------------------------

/// 发出前登记的一次调用。
pub(crate) struct NewCall<'a> {
    pub(crate) call_id: &'a str,
    pub(crate) job_id: &'a str,
    pub(crate) chunk: i64,
    pub(crate) attempt: i64,
    pub(crate) config_name: &'a str,
    pub(crate) protocol: &'a str,
    pub(crate) model: &'a str,
    pub(crate) kind: &'a str,
    pub(crate) template: &'a str,
    pub(crate) params: &'a str,
    pub(crate) input_sha256: &'a str,
    pub(crate) request: &'a str,
}

pub(crate) fn insert_call(tx: &mut Tx<'_>, call: &NewCall<'_>) -> Result<(), SqlError> {
    let hlc = tx.hlc_packed();
    tx.execute(
        "INSERT INTO llm_call (call_id, run_id, chunk, attempt, config_name, protocol, model, kind, template, \
         params, input_sha256, request, status, created_hlc) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 'sending', ?13)",
        &[
            Param::from(call.call_id),
            Param::from(call.job_id),
            Param::from(call.chunk),
            Param::from(call.attempt),
            Param::from(call.config_name),
            Param::from(call.protocol),
            Param::from(call.model),
            Param::from(call.kind),
            Param::from(call.template),
            Param::from(call.params),
            Param::from(call.input_sha256),
            Param::from(call.request),
            Param::from(hlc),
        ],
    )?;
    Ok(())
}

/// 调用的终态。
pub(crate) struct CallEnd<'a> {
    pub(crate) status: &'a str,
    pub(crate) address_class: Option<&'a str>,
    pub(crate) output: Option<&'a str>,
    pub(crate) error_class: Option<&'a str>,
    pub(crate) prompt_tokens: Option<i64>,
    pub(crate) output_tokens: Option<i64>,
    pub(crate) duration_ms: i64,
}

pub(crate) fn finish_call(
    tx: &mut Tx<'_>,
    call_id: &str,
    end: &CallEnd<'_>,
) -> Result<(), SqlError> {
    tx.execute(
        "UPDATE llm_call SET status = ?2, address_class = ?3, output = ?4, error_class = ?5, prompt_tokens = ?6, \
         output_tokens = ?7, duration_ms = ?8 WHERE call_id = ?1",
        &[
            Param::from(call_id),
            Param::from(end.status),
            Param::from(end.address_class),
            Param::from(end.output),
            Param::from(end.error_class),
            Param::from(end.prompt_tokens),
            Param::from(end.output_tokens),
            Param::from(end.duration_ms),
        ],
    )?;
    Ok(())
}

/// 中断遗留的 `sending` 调用记为 `cancelled`。
pub(crate) fn close_sending(tx: &mut Tx<'_>) -> Result<u64, SqlError> {
    let changed = tx.execute(
        "UPDATE llm_call SET status = 'cancelled', error_class = 'interrupted' WHERE status = 'sending'",
        &[],
    )?;
    Ok(u64::try_from(changed).unwrap_or(0))
}

/// 一个任务的调用次数。
pub(crate) fn call_totals(view: &Query<'_>, job_id: &str) -> Result<(u64, Option<u64>), SqlError> {
    view.query_opt(
        "SELECT count(*), CASE WHEN count(output) = count(output_tokens) THEN sum(output_tokens) END FROM llm_call WHERE run_id = ?1",
        &[Param::from(job_id)],
        |row| Ok((row.get_i64(0)? as u64, row.get_opt_i64(1)?.and_then(|n| u64::try_from(n).ok()))),
    ).map(Option::unwrap_or_default)
}

/// 调用记录的摘要：（状态，错误类别，地址类别）。
pub(crate) type CallSummary = (String, Option<String>, Option<String>);

/// 调用记录的摘要（测试与评测用）。
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn calls_of(view: &Query<'_>, job_id: &str) -> Result<Vec<CallSummary>, SqlError> {
    view.query_all(
        "SELECT status, error_class, address_class FROM llm_call WHERE run_id = ?1 ORDER BY chunk, attempt",
        &[Param::from(job_id)],
        |row| Ok((row.get_text(0)?, row.get_opt_text(1)?, row.get_opt_text(2)?)),
    )
}

// ---------------------------------------------------------------------------------------------
// 候选
// ---------------------------------------------------------------------------------------------

/// 一条候选（行）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CandidateRow {
    pub(crate) candidate_id: String,
    pub(crate) job_id: String,
    pub(crate) call_id: String,
    pub(crate) document_id: String,
    pub(crate) task: LlmTask,
    pub(crate) kind: String,
    pub(crate) label: String,
    pub(crate) value: String,
    pub(crate) block_id: Option<String>,
    pub(crate) offset: Option<i64>,
    pub(crate) length: Option<i64>,
    pub(crate) evidence: Option<String>,
    pub(crate) from_text: Option<String>,
    pub(crate) to_text: Option<String>,
    pub(crate) state: String,
    pub(crate) reason: Option<String>,
    pub(crate) config_name: String,
    pub(crate) model: String,
    pub(crate) template: String,
}

const CANDIDATE_COLUMNS: &str = "candidate_id, run_id, call_id, document_id, task, kind, label, value, block_id, \
     char_offset, char_length, evidence, from_text, to_text, state, reason, config_name, model, template";

fn candidate_row(row: &Row<'_>) -> Result<CandidateRow, SqlError> {
    Ok(CandidateRow {
        candidate_id: row.get_text(0)?,
        job_id: row.get_text(1)?,
        call_id: row.get_text(2)?,
        document_id: row.get_text(3)?,
        task: from_text(&row.get_text(4)?).ok_or(SqlError::row_shape(4))?,
        kind: row.get_text(5)?,
        label: row.get_text(6)?,
        value: row.get_text(7)?,
        block_id: row.get_opt_text(8)?,
        offset: row.get_opt_i64(9)?,
        length: row.get_opt_i64(10)?,
        evidence: row.get_opt_text(11)?,
        from_text: row.get_opt_text(12)?,
        to_text: row.get_opt_text(13)?,
        state: row.get_text(14)?,
        reason: row.get_opt_text(15)?,
        config_name: row.get_text(16)?,
        model: row.get_text(17)?,
        template: row.get_text(18)?,
    })
}

pub(crate) fn insert_candidate(tx: &mut Tx<'_>, candidate: &CandidateRow) -> Result<(), SqlError> {
    let hlc = tx.hlc_packed();
    let client = tx.client_id().to_string();
    let task = text(&candidate.task);
    tx.execute(
        &format!(
            "INSERT INTO llm_candidate ({CANDIDATE_COLUMNS}, created_by, created_hlc) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21)"
        ),
        &[
            Param::from(&candidate.candidate_id),
            Param::from(&candidate.job_id),
            Param::from(&candidate.call_id),
            Param::from(&candidate.document_id),
            Param::from(task.as_str()),
            Param::from(&candidate.kind),
            Param::from(&candidate.label),
            Param::from(&candidate.value),
            Param::from(candidate.block_id.as_ref()),
            Param::from(candidate.offset),
            Param::from(candidate.length),
            Param::from(candidate.evidence.as_ref()),
            Param::from(candidate.from_text.as_ref()),
            Param::from(candidate.to_text.as_ref()),
            Param::from(&candidate.state),
            Param::from(candidate.reason.as_ref()),
            Param::from(&candidate.config_name),
            Param::from(&candidate.model),
            Param::from(&candidate.template),
            Param::from(client.as_str()),
            Param::from(hlc),
        ],
    )?;
    Ok(())
}

pub(crate) fn candidates_of_job(
    view: &Query<'_>,
    job_id: &str,
) -> Result<Vec<CandidateRow>, SqlError> {
    view.query_all(
        &format!(
            "SELECT {CANDIDATE_COLUMNS} FROM llm_candidate WHERE run_id = ?1 AND deleted = 0 \
             ORDER BY created_hlc, candidate_id"
        ),
        &[Param::from(job_id)],
        candidate_row,
    )
}

/// 从同一真实调用读取表头候选。本地复用没有调用 ID，不会被再次当作模型结果确认。
pub(crate) fn confirmable_header_call(
    view: &Query<'_>,
    job_id: &str,
    candidate_id: &str,
    generation: u32,
) -> Result<Vec<CandidateRow>, SqlError> {
    view.query_all(
        &format!(
            "SELECT {CANDIDATE_COLUMNS} FROM llm_candidate c WHERE c.run_id = ?1 \
             AND c.kind = 'column' AND c.deleted = 0 AND c.call_id = (\
               SELECT a.call_id FROM llm_candidate a JOIN llm_call l ON a.call_id = l.call_id \
               WHERE a.candidate_id = ?2 AND a.run_id = ?1 AND l.run_id = ?1 \
                 AND a.kind = 'column' AND a.state = 'accepted' AND a.deleted = 0 AND l.status = 'ok' \
                 AND json_extract(l.params, '$.parse_generation') = ?3)"
        ),
        &[
            Param::from(job_id),
            Param::from(candidate_id),
            Param::from(i64::from(generation)),
        ],
        candidate_row,
    )
}

pub(crate) fn header_template(
    view: &Query<'_>,
    fingerprint: &[u8],
) -> Result<Option<String>, SqlError> {
    view.query_opt(
        "SELECT mapping FROM llm_header_template WHERE fingerprint = ?1 AND deleted = 0",
        &[Param::from(fingerprint)],
        |row| row.get_text(0),
    )
}

pub(crate) fn save_header_template(
    tx: &mut Tx<'_>,
    fingerprint: &[u8],
    mapping: &str,
) -> Result<bool, SqlError> {
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    Ok(tx.execute(
        "INSERT INTO llm_header_template (fingerprint, mapping, created_by, created_hlc) \
         VALUES (?1, ?2, ?3, ?4) ON CONFLICT(fingerprint) DO UPDATE SET mapping = excluded.mapping, \
           updated_by = excluded.created_by, updated_hlc = excluded.created_hlc, deleted = 0 \
         WHERE mapping <> excluded.mapping OR deleted <> 0",
        &[
            Param::from(fingerprint),
            Param::from(mapping),
            Param::from(client.as_str()),
            Param::from(hlc),
        ],
    )? > 0)
}

pub(in crate::modules::llm) fn automatic_queued(
    view: &Query<'_>,
    model: &str,
) -> Result<Vec<JobRow>, SqlError> {
    view.query_all(
        &format!(
            "SELECT {JOB_COLUMNS} FROM llm_job WHERE state='queued'
        AND (pinned_config IS NULL OR pinned_config=?1)
        ORDER BY  priority DESC,work_value DESC,created_hlc,run_id LIMIT 1"
        ),
        &[model.into()],
        job_row,
    )
}

/// 最近一次已生效的命中判断只判好一部分的资料，每份一行。
pub(in crate::modules::llm) fn partial_documents(
    view: &Query<'_>,
) -> Result<Vec<String>, SqlError> {
    view.query_all(
        "SELECT j.document_id FROM llm_job j WHERE j.state = 'partial' AND NOT EXISTS (
         SELECT 1 FROM llm_job n WHERE n.document_id = j.document_id AND n.task = j.task
         AND n.state IN ('done', 'partial')
         AND (n.created_hlc, n.run_id) > (j.created_hlc, j.run_id))",
        &[],
        |row| row.get_text(0),
    )
}

pub(in crate::modules::llm) fn pipeline_counts(
    view: &Query<'_>,
    model: Option<&str>,
) -> Result<Vec<(String, Option<String>, u64)>, SqlError> {
    view.query_all(
        "SELECT CASE WHEN state='queued' AND pinned_config IS NOT NULL AND ?1 IS NOT NULL
        AND pinned_config<>?1 THEN 'unavailable'
        WHEN state='partial' THEN 'done'
        ELSE state END,
        CASE WHEN state='failed' THEN error_class END,count(*)
        FROM llm_job j GROUP BY 1,2",
        &[model.into()],
        |r| Ok((r.get_text(0)?, r.get_opt_text(1)?, r.get_i64(2)? as u64)),
    )
}

pub(in crate::modules::llm) fn pipeline_failures(
    view: &Query<'_>,
) -> Result<Vec<crate::infra::jobs::FailureRow>, SqlError> {
    view.query_all(
        "SELECT document_id,run_id,coalesce(error_class,'internal'),updated_hlc
        FROM llm_job WHERE state='failed'",
        &[],
        |r| {
            Ok(crate::infra::jobs::FailureRow {
                document: r.get_text(0)?,
                id: r.get_text(1)?,
                reason: r.get_text(2)?,
                stamp: r.get_i64(3)?,
                attempts: 1,
                channel: None,
            })
        },
    )
}

pub(in crate::modules::llm) fn retry_pipeline(
    tx: &mut Tx<'_>,
    job: &str,
) -> Result<bool, SqlError> {
    let stamp = tx.hlc_packed();
    Ok(tx.execute(
        "UPDATE llm_job SET state='queued',error_class=NULL,chunks_done=0,updated_hlc=?2
        WHERE run_id=?1 AND state='failed'",
        &[job.into(), stamp.into()],
    )? == 1)
}
