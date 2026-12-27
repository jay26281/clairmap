//! 失败页的游标、筛选及仅重新入队的入口。

use std::collections::BTreeSet;

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use clairmap_contracts::pipeline::*;
use serde::{Deserialize, Serialize};

use super::{
    CommandError, DbError, Engine, Query, SqlError, action, db_error, graph, jobs, kinds, parse,
    project, sch, search, table,
};
use crate::infra::db::{AuditDetail, OpSpec, rfc3339_utc_ms};
use crate::infra::ids::HmacIds;
use crate::infra::jobs::FailureRow;
use crate::modules::ingest;

#[derive(Serialize, Deserialize)]
struct Cursor {
    project: String,
    segment: PipelineSegment,
    reasons: Vec<String>,
    stamp: i64,
    id: String,
}

fn cursor_error() -> CommandError {
    CommandError::usage("游标无效或不属于该项目与流水线段")
}

fn encode_cursor(ids: &HmacIds, cursor: Cursor) -> Result<String, CommandError> {
    let mut value = serde_json::to_value(cursor).map_err(|_| cursor_error())?;
    value.sort_all_objects();
    let mut bytes = serde_json::to_vec(&value).map_err(|_| cursor_error())?;
    let tag = ids
        .labelled("pipeline-failures-v1", &[&bytes])
        .map_err(|_| cursor_error())?;
    bytes.extend_from_slice(&tag);
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn decode_cursor(ids: &HmacIds, text: &str) -> Result<Cursor, CommandError> {
    // 容纳 32 个最长的原因代码以及项目、段与排序键的签名信封。
    if text.len() > 4096 {
        return Err(cursor_error());
    }
    let bytes = URL_SAFE_NO_PAD.decode(text).map_err(|_| cursor_error())?;
    let (body, tag) = bytes
        .split_at_checked(bytes.len().checked_sub(32).ok_or_else(cursor_error)?)
        .ok_or_else(cursor_error)?;
    let expected = ids
        .labelled("pipeline-failures-v1", &[body])
        .map_err(|_| cursor_error())?;
    if crate::infra::crypto::keystore::Secret32::from_slice(tag)
        != Some(crate::infra::crypto::keystore::Secret32::new(expected))
    {
        return Err(cursor_error());
    }
    serde_json::from_slice(body).map_err(|_| cursor_error())
}

fn canonical_reasons(mut reasons: Vec<String>) -> Result<Vec<String>, CommandError> {
    if reasons.len() > 32
        || reasons.iter().any(|r| {
            r.is_empty()
                || r.len() > 64
                || !r.as_bytes()[0].is_ascii_lowercase()
                || !r
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        })
    {
        return Err(CommandError::usage("失败原因须为小写代码，最多选择 32 种"));
    }
    reasons.sort_unstable();
    reasons.dedup();
    Ok(reasons)
}

fn failure_rows(view: &Query<'_>, segment: PipelineSegment) -> Result<Vec<FailureRow>, SqlError> {
    match segment {
        PipelineSegment::Index => sch::pipeline_failures(view),
        PipelineSegment::Llm => super::llm::run::pipeline_failures(view),
        PipelineSegment::Risk if table(view, "rsk_pending")? => {
            super::rsk::pipeline::failures(view)
        }
        PipelineSegment::Graph if table(view, "grf_doc_projection")? => {
            graph::pipeline_failures(view)
        }
        _ => jobs::pipeline_failures(view, kinds(segment)),
    }
}

fn reason_text(reason: &str) -> &'static str {
    match reason {
        "input_unreadable" => "风险分析的输入不可读",
        "relation_limit" => "风险证据的平行关系超过读取上限",
        "source_unavailable" => "索引来源不可用",
        "ir_unreadable" => "解析结果不可读或不完整",
        "target_too_large" => "索引目标超过上限",
        "integrity" => "完整性检查失败",
        "timeout" => "处理超时",
        "crashed" => "处理进程异常退出",
        "locked" => "资料已加密，暂无法打开",
        "insufficient_space" => "存储空间不足",
        "memory_limit" => "超过内存上限",
        "output_limit" => "超过输出上限",
        "archive_limit" => "超过容器处理上限",
        "protocol_violation" => "处理进程违反通信协议",
        "schema_invalid" => "处理结果格式无效",
        "sandbox_violation" => "处理进程违反沙箱限制",
        "sandbox_unavailable" | "location_unprotected" | "worker_unavailable" => {
            "沙箱或处理进程不可用"
        }
        "parse_error" => "资料解析失败",
        "yara_compile" => "分类规则无法编译",
        "gate_online" => "在线模型不能处理项目资料",
        "configuration_changed" => "模型配置在处理期间变化",
        "no_config" => "模型配置不可用",
        "needs_tier" => "模型能力或资源不足以处理该任务",
        "not_parsed" => "资料还没有有效的解析结果",
        "stale_document" | "stale_extract" => "资料或抽取结果已更新",
        "document_block_limit" => "资料的解析块超过模型任务的处理上限",
        "no_eligible_blocks" => "资料没有可交给模型的内容块",
        "partial_output" => "模型有几块没答好",
        "invalid_output" => "模型答得不合规",
        "transient" => "和模型服务的连接中断",
        "connect" | "io" => "连不上模型服务",
        "http_status" => "模型服务报错",
        "tls" => "和模型服务的安全连接建立失败",
        "redirect" | "redirect_cross_host" => "模型服务地址不对，被转到别处",
        "protocol" | "too_large" | "output_too_large" | "protocol_malformed" => {
            "模型服务的响应读不懂或太大"
        }
        "protocol_incomplete" => "模型服务没答完就断开",
        "protocol_server_error" => "模型服务在响应里报错",
        "partial_parse" => "解析结果不完整，图谱无法发布",
        "truncated_extraction" => "抽取结果已截断，图谱无法发布",
        "budget_exceeded" => "内容太多，图谱放不下",
        "failed" => "图谱投影失败",
        "interrupted" => "处理已中断",
        _ => "内部处理错误",
    }
}

fn retryable(segment: PipelineSegment, reason: &str) -> bool {
    !(segment == PipelineSegment::Graph
        && matches!(
            reason,
            "partial_parse" | "truncated_extraction" | "budget_exceeded"
        ))
}

/// 图谱放不下或没读全的，光重排没有用，写真能做的事；别的失败没有。只插值编号与项目。
fn next_step(
    view: &Query<'_>,
    segment: PipelineSegment,
    row: &FailureRow,
    project: &str,
) -> Result<Option<String>, SqlError> {
    if segment != PipelineSegment::Graph || retryable(segment, &row.reason) {
        return Ok(None);
    }
    let document = &row.document;
    let reparse = format!("clairmap doc reparse {document}");
    let retry = format!(
        "clairmap pipeline retry --segment graph --reason budget_exceeded --project {project}"
    );
    // 指定过按表格读、撤回真的起作用的才劝。
    let revert = if ingest::revertible(view, std::slice::from_ref(document))?.is_empty() {
        String::new()
    } else {
        format!("；也可以改回原来的读法：{reparse} --read-as auto --project {project}")
    };
    let split =
        format!("拆成几份再导入，表格怎么拆见 clairmap doc show {document} --project {project}");
    let mentions = format!(
        "提及上限（extract.max_mentions_per_doc）调低过的，调高后重抽：clairmap extract run --doc {document} --project {project}；没有调低过的，{split}{revert}"
    );
    Ok(Some(match row.reason.as_str() {
        "partial_parse" => format!(
            "调高输出上限（sandbox.max_output_mb）后重新解析：{reparse} --project {project}；读全以后内容块超过 20,000 的仍放不下，要{split}{revert}"
        ),
        "truncated_extraction" => mentions,
        _ => match graph::limit_cause(view, document)? {
            Some(graph::LimitCause::TooLarge) => format!("{split}{revert}"),
            Some(graph::LimitCause::MentionsDropped) => mentions,
            Some(graph::LimitCause::ValueInDocument) => {
                "这一份自己就有一个值超过 4,096 处，单独放进别的项目也放不下：拆成几份，每份不超过 4,096 处，分别导入不同的项目".into()
            }
            Some(graph::LimitCause::ValueInProject) => format!(
                "几份资料加起来，同一个值超过 4,096 处：把这一份导入另一个项目；或者注销一些写着这个值的资料，再重来一次：{retry}"
            ),
            Some(graph::LimitCause::Other) => format!("内容太多，例如关系太多：{split}{revert}"),
            None => "登记它的旧版没有记下具体原因，升级后重抽一次就会写明".into(),
        },
    }))
}

pub(super) fn failures(
    engine: &Engine,
    params: PipelineFailuresParams,
) -> Result<PipelineFailures, CommandError> {
    let limit = params.limit.unwrap_or(50) as usize;
    if !(1..=500).contains(&limit) {
        return Err(CommandError::usage("--limit 必须在 1–500 之间"));
    }
    let reasons = canonical_reasons(params.reason)?;
    let segment = params.segment;
    let target = search::read_target_with_init(engine, params.project.as_deref(), false)?;
    let ids = HmacIds::new(target.keys()?.id_key());
    let cursor = params
        .cursor
        .as_deref()
        .map(|text| decode_cursor(&ids, text))
        .transpose()?;
    if cursor.as_ref().is_some_and(|c| {
        c.project != target.project || c.segment != segment || c.reasons != reasons
    }) {
        return Err(cursor_error());
    }
    let db = target.open_current(engine, search::upgrades_on_read(engine))?;
    target.check_migrations(&db)?;
    let (items, next) = db
        .read(|view| {
            let mut rows = failure_rows(view, segment)?;
            rows.retain(|r| {
                (reasons.is_empty() || reasons.contains(&r.reason))
                    && cursor
                        .as_ref()
                        .is_none_or(|c| (r.stamp, &r.id) < (c.stamp, &c.id))
            });
            rows.sort_unstable_by(|a, b| (b.stamp, &b.id).cmp(&(a.stamp, &a.id)));
            let next =
                (rows.len() > limit).then(|| (rows[limit - 1].stamp, rows[limit - 1].id.clone()));
            let items = rows
                .into_iter()
                .take(limit)
                .map(|r| {
                    let next_step = next_step(view, segment, &r, &target.project)?;
                    // 模型任务另记了坏了几块、为什么。
                    let gaps = if segment == PipelineSegment::Llm {
                        super::llm::run::failure_gaps(view, &r.id)?
                    } else {
                        None
                    };
                    Ok(PipelineFailure {
                        file_name: if segment == PipelineSegment::Risk {
                            None
                        } else {
                            ingest::pipeline_file_name(view, &r.document)?
                        },
                        job_id: (segment == PipelineSegment::Llm || r.document.is_empty())
                            .then_some(r.id),
                        last_attempt_at: u64::try_from(r.stamp >> 16)
                            .ok()
                            .filter(|millis| *millis != 0)
                            .map(rfc3339_utc_ms),
                        attempts: (r.attempts != 0).then_some(r.attempts),
                        retryable: retryable(segment, &r.reason),
                        reason_text: match gaps {
                            Some(gaps) => gaps.message,
                            None => reason_text(&r.reason).to_string(),
                        },
                        next_step,
                        reason: r.reason,
                        document_id: r.document,
                        channel: r.channel,
                    })
                })
                .collect::<Result<Vec<_>, SqlError>>()?;
            Ok((items, next))
        })
        .map_err(db_error)?;
    let next_cursor = next
        .map(|(stamp, id)| {
            encode_cursor(
                &ids,
                Cursor {
                    project: target.project,
                    segment,
                    reasons,
                    stamp,
                    id,
                },
            )
        })
        .transpose()?;
    Ok(PipelineFailures {
        segment,
        items,
        next_cursor,
    })
}

pub(super) fn retry(
    engine: &Engine,
    params: PipelineRetryParams,
) -> Result<super::Reply<PipelineRetryResult>, CommandError> {
    let segment = params.segment;
    let reasons = canonical_reasons(params.reason)?;
    if [params.all, !params.doc.is_empty(), !reasons.is_empty()]
        .into_iter()
        .filter(|v| *v)
        .count()
        != 1
        || params.doc.len() > 1000
    {
        return Err(CommandError::usage(
            "请选择 --all、--reason 或 --doc 中的一个，--doc 最多给 1000 项",
        ));
    }
    let (runtime, session) = if segment == PipelineSegment::Index {
        crate::commands::ingest::read_session(engine, params.project.as_deref())?
    } else {
        crate::commands::ingest::write_session(engine, params.project.as_deref(), action(segment))?
    };
    let documents = params
        .doc
        .iter()
        .map(|doc| parse::resolve_document(&session, doc))
        .collect::<Result<BTreeSet<_>, _>>()?;
    // 超限的重来还是超，不混在“全部重试”里；点名要重来的照办，例如换过版本。
    let named = |r: &FailureRow| {
        segment == PipelineSegment::Graph && !params.all && r.reason == "budget_exceeded"
    };
    let matches = |r: &FailureRow| {
        (retryable(segment, &r.reason) || named(r))
            && (reasons.is_empty() || reasons.contains(&r.reason))
            && (documents.is_empty() || documents.contains(&r.document))
    };
    if !session
        .db
        .read(|v| Ok(failure_rows(v, segment)?.iter().any(&matches)))
        .map_err(db_error)?
    {
        return Ok(super::Reply::ok(PipelineRetryResult {
            segment,
            requeued: 0,
            registered_loss: None,
        }));
    }
    let _index = if segment == PipelineSegment::Index {
        Some(
            project::try_reserve_pipeline_index(&runtime.project_env(), &session.id)
                .map_err(crate::commands::project::command_error)?
                .ok_or_else(|| db_error(DbError::OpConflict))?,
        )
    } else {
        None
    };
    let mut spec = OpSpec::new(action(segment), session.via).target(&session.id);
    if matches!(segment, PipelineSegment::Index | PipelineSegment::Risk) {
        spec = spec.detail(AuditDetail::new().label("mode", "retry_failed"));
    }
    let ocr = super::parse::ocr_ready(
        super::parse::ocr_config(engine, &runtime).enabled,
        &runtime.locations,
        true,
    );
    let mut held = None;
    let requeued = session
        .db
        .write(spec, |tx| {
            let mut changed = 0;
            let candidates = jobs::unsuccessful_parses(&tx.query_view())?
                .into_iter()
                .collect();
            let mut gate =
                super::super::registered::Gate::new(&tx.query_view(), &candidates, None, ocr)?;
            for row in failure_rows(&tx.query_view(), segment)?
                .into_iter()
                .filter(&matches)
            {
                changed += u64::from(match segment {
                    PipelineSegment::Parse => {
                        // 重试成功会换掉还在用的旧一代，和重新解析同一道关口。
                        let requeued =
                            gate.admit(&row.document) && jobs::retry_pipeline_task(tx, &row.id)?;
                        if requeued {
                            crate::modules::navigation::refresh(tx, &row.document, false)?;
                        }
                        requeued
                    }
                    PipelineSegment::Extract => jobs::retry_pipeline_task(tx, &row.id)?,
                    PipelineSegment::Graph => graph::retry_pipeline_document(tx, &row.document)?,
                    PipelineSegment::Risk => super::rsk::pipeline::retry_failure(tx, &row)?,
                    PipelineSegment::Index => sch::retry_target(tx, &row)?,
                    PipelineSegment::Llm => super::llm::run::retry_pipeline(tx, &row.id)?,
                    _ => false,
                });
            }
            held = gate.hold(&tx.query_view(), super::super::registered::Batch::None)?;
            let mut detail = AuditDetail::new().count("requeued", changed);
            if matches!(segment, PipelineSegment::Index | PipelineSegment::Risk) {
                detail = detail.label("mode", "retry_failed");
            }
            tx.set_detail(detail);
            Ok::<_, SqlError>(changed)
        })
        .map_err(|e| db_error(e.into()))?;
    let error = held.as_ref().map(super::super::registered::partial);
    let mut registered_loss = super::super::registered::with_hold(None, held, &session.id);
    if let Some(loss) = &mut registered_loss {
        super::super::registered::redact(engine, loss);
    }
    let result = PipelineRetryResult {
        segment,
        requeued,
        registered_loss,
    };
    Ok(match error {
        Some(error) => super::Reply::failed(result, error),
        None => super::Reply::ok(result),
    })
}
