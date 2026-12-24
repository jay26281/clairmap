//! 规划消息只消费协议工具调用，分派与交付各按本轮及会话限额记账。

use std::sync::Arc;
use std::time::{Duration, Instant};

use clairmap_contracts::{
    audit::AuditAction,
    cli::{CommandAdvice, ErrorCode},
    llm_cmd::LlmProtocol,
    qa_cmd::*,
};
use serde_json::{Value, json};

use super::{Events, Failure, Run, Source, context_bytes, elapsed, new_id, push_gap, storage};
use crate::{
    commands::qa_tools::input::bounded_object,
    infra::db::{AuditDetail, OpSpec, SqlError},
    modules::{llm::qa as protocol, qa},
};

const MAX_TOOLS: u32 = 8;
const MAX_READ: usize = 128 * 1024;
const MAX_SEND: usize = 32 * 1024;
const TOOL_SEND: usize = 8 * 1024;
const TOOL_READ: usize = 32 * 1024;
const PLAN_REQUESTS: u32 = 8;
/// 规划响应拼好后的上限。
const PLAN_RESPONSE: usize = 128 * 1024;
/// 流式规划原始字节的上限：心跳与进度行不算内容，但也不能无限地收。
const PLAN_STREAM: usize = 2 * 1024 * 1024;
const ERROR_PACKET: &str = r#"{"untrusted":true,"status":"tool_unavailable"}"#;

/// 忽略 `stream`、一次回整个 JSON 的服务照旧认；否则按分片拼。
fn planning_body(wire: LlmProtocol, response: &[u8]) -> Option<Value> {
    if response.trim_ascii_start().starts_with(b"{") {
        bounded_object(response, PLAN_RESPONSE)
            .ok()
            .map(Value::Object)
    } else if wire == LlmProtocol::Openai {
        protocol::assemble(response, PLAN_RESPONSE)
    } else {
        None
    }
}

impl Run<'_> {
    pub(super) fn plan(
        &mut self,
        turn: &mut QaTurn,
        messages: &mut Vec<Value>,
        events: &mut Events<'_>,
    ) -> Result<(), Failure> {
        let tools: Vec<_> = self
            .tools
            .advertised()
            .map(serde_json::to_value)
            .collect::<Result<_, _>>()
            .map_err(|_| storage(SqlError::row_shape(0)))?;
        let mut retried = false;
        let mut shape = self.model.plan_shape();
        while turn.counts.model_attempts < PLAN_REQUESTS {
            self.checkpoint()?;
            let limit = context_bytes(&turn.model);
            let mut request = self.planning_request(messages, &tools, shape);
            // 超限时规划的请求从最早的轮次起略去历史。`messages` 不动：作答的请求不带工具说明，
            // 另按完整历史重建。
            while request.len() > limit && self.planning_skip < self.history.len() {
                self.planning_skip += 1;
                request = self.planning_request(messages, &tools, shape);
            }
            if request.len() > limit {
                push_gap(&mut self.gaps, QaGap::BudgetExceeded);
                if turn.counts.tool_attempts == 0 {
                    self.not_searched = true;
                    self.engine.push_advice(CommandAdvice::new(
                        "qa.not_searched",
                        "这一轮没有查资料：请求超过了模型的上下文上限。可缩短问题，或换用上下文更大的模型。",
                    ));
                }
                return Ok(());
            }
            // 略过的轮数只增不减，第一次发出的请求带的历史最多。
            self.planning_sent_skip.get_or_insert(self.planning_skip);
            turn.counts.model_attempts += 1;
            events.phase(QaPhase::Waiting, &turn.counts);
            let mut response = Vec::new();
            let mut watch = protocol::ReadingWatch::default();
            let raw = if shape == protocol::PlanShape::Whole {
                PLAN_RESPONSE
            } else {
                PLAN_STREAM
            };
            let (mut exchange, sent) = self.attempt(turn, &request, raw, &mut |chunk| {
                if response.len() + chunk.len() > raw {
                    return false;
                }
                response.extend_from_slice(chunk);
                watch.feed(chunk, &mut |reading| {
                    events.reading(QaPhase::Waiting, &turn.counts, reading);
                });
                true
            })?;
            turn.egress_attempted |= sent;
            let refused = exchange.bad_request;
            let own_words = exchange.own_words.take();
            let mut usage = protocol::Usage::default();
            let parsed = match exchange.reason {
                Some(reason) => Err(reason),
                None => planning_body(turn.model.protocol, &response)
                    .and_then(|body| {
                        usage.observe(turn.model.protocol, &body);
                        if usage.output.is_some_and(|count| {
                            count > u64::from(turn.model.parameters.max_output_tokens)
                        }) {
                            return None;
                        }
                        protocol::plan(turn.model.protocol, &body)
                    })
                    .ok_or(QaReason::InvalidOutput),
            };
            self.close_exchange(
                turn,
                exchange,
                parsed.as_ref().map(|_| None).map_err(|r| *r),
                usage,
            )?;
            if refused && let Some(next) = shape.fallback() {
                shape = next;
                continue;
            }
            let calls = match parsed {
                Ok(calls) => {
                    self.model.remember_plan_shape(shape);
                    calls
                }
                Err(QaReason::InvalidOutput) if !retried => {
                    retried = true;
                    continue;
                }
                Err(reason) => return Err(Failure::model(reason, own_words)),
            };
            if calls.is_empty() {
                return Ok(());
            }
            events.phase(QaPhase::Querying, &turn.counts);
            let mut group = Vec::new();
            let mut room = context_bytes(&turn.model).saturating_sub(
                // 按规划看到的历史算余量：新查到的结果优先于最早的历史。
                self.model
                    .request(&messages[self.planning_skip..], &[], true)
                    .to_string()
                    .len()
                    .saturating_add(512),
            );
            for call in calls {
                self.checkpoint()?;
                // 助手的协议参数也计入上下文，结果字符串的转义由执行后的实际编码复核。
                room = room.saturating_sub(call.input.len().saturating_mul(2).saturating_add(256));
                let result = if turn.counts.tool_attempts >= MAX_TOOLS || room < 256 {
                    push_gap(&mut self.gaps, QaGap::BudgetExceeded);
                    ERROR_PACKET.into()
                } else {
                    self.tool(turn, &call, (room / 2).min(TOOL_SEND))?
                };
                room = room.saturating_sub(
                    serde_json::to_string(&result).map_or(result.len(), |s| s.len()),
                );
                group.push((call, result));
            }
            protocol::tool_results(turn.model.protocol, messages, group);
            if turn.counts.tool_attempts >= MAX_TOOLS {
                return Ok(());
            }
        }
        push_gap(&mut self.gaps, QaGap::BudgetExceeded);
        Ok(())
    }

    fn planning_request(
        &self,
        messages: &[Value],
        tools: &[Value],
        shape: protocol::PlanShape,
    ) -> String {
        self.model
            .planning_request(&messages[self.planning_skip..], tools, shape)
            .to_string()
    }

    fn tool(
        &mut self,
        turn: &mut QaTurn,
        call: &protocol::Call,
        context_room: usize,
    ) -> Result<String, Failure> {
        let read = MAX_READ
            .saturating_sub(turn.counts.read_bytes as usize)
            .min(TOOL_READ);
        let send = MAX_SEND
            .saturating_sub(turn.counts.admitted_bytes as usize)
            .min(context_room);
        if read == 0 || send < 256 {
            push_gap(&mut self.gaps, QaGap::BudgetExceeded);
            return Ok(ERROR_PACKET.into());
        }
        let ordinal = turn.counts.tool_attempts + 1;
        let id = new_id().map_err(storage)?;
        let started = Instant::now();
        let time = self
            .deadline
            .saturating_duration_since(started)
            .min(Duration::from_secs(10));
        let registered = self.tools.registered_name(&call.name);
        let detail = || {
            let mut d = AuditDetail::new().count("ordinal", u64::from(ordinal));
            if let Some(name) = registered {
                d = d.id("tool", name);
            }
            d
        };
        let spec = || OpSpec::new(AuditAction::QaTool, self.session.via).target(&turn.turn_id);
        let reservation = self
            .session
            .db
            .write(spec().detail(detail().label("status", "reserve")), |tx| {
                if qa::cancel_state(&tx.query_view(), &turn.turn_id)?
                    != Some(QaCancelState::Requested)
                {
                    return Ok(None);
                }
                qa::reserve(
                    tx,
                    &turn.turn_id,
                    &turn.conversation_id,
                    id,
                    ordinal,
                    read,
                    time.as_millis() as u64,
                )
            })
            .map_err(storage)?;
        let Some(reservation) = reservation else {
            self.checkpoint()?;
            push_gap(&mut self.gaps, QaGap::BudgetExceeded);
            return Ok(ERROR_PACKET.into());
        };
        turn.counts.tool_attempts += 1;
        let result = self.tools.execute(
            &call.name,
            &call.input,
            self.deadline
                .min(started + Duration::from_millis(reservation.ms)),
            Arc::clone(&self.cancelled),
            reservation.bytes,
            send,
        );
        let missing = match result.as_ref().err().map(|error| error.code) {
            Some(ErrorCode::QaLimit | ErrorCode::QaTimeout) => Some(QaGap::BudgetExceeded),
            Some(
                ErrorCode::Usage | ErrorCode::NotFound | ErrorCode::Denied | ErrorCode::Conflict,
            ) => Some(QaGap::ToolUnavailable),
            Some(_) => Some(QaGap::ToolUnavailable),
            None => Some(QaGap::ResultsTruncated),
        };
        let tool_bytes = result.as_ref().map_or(0, |delivery| delivery.bytes_read);
        if let Ok(delivery) = result {
            let mut packet: Value = serde_json::from_slice(&delivery.json)
                .map_err(|_| storage(SqlError::row_shape(0)))?;
            let records = packet["records"]
                .as_array_mut()
                .ok_or_else(|| storage(SqlError::row_shape(0)))?;
            let mut delivered = Vec::new();
            for (record, evidence) in records.iter_mut().zip(delivery.evidence.iter()) {
                let citation = evidence.citable.then(|| {
                    super::citation_id(&turn.turn_id, self.sources.len() + delivered.len())
                });
                if let Some(id) = citation.as_ref() {
                    record["citation_id"] = json!(id);
                }
                delivered.push(Source {
                    citation,
                    proof: evidence.proof(),
                });
            }
            let output = packet.to_string();
            let admitted_bytes = serde_json::to_string(&output)
                .map_err(|_| storage(SqlError::row_shape(0)))?
                .len();
            if admitted_bytes <= send {
                let mut flags = delivery.truncated;
                for gap in delivery.gaps {
                    push_gap(&mut self.gaps, gap);
                }
                if flags {
                    push_gap(&mut self.gaps, QaGap::ResultsTruncated);
                }
                let checked = super::check(self.tools, &delivered, self.deadline, &self.cancelled);
                let valid = checked.is_ok();
                if !valid {
                    flags = true;
                }
                self.checkpoint()?;
                self.session
                    .db
                    .write(
                        spec().detail(
                            detail()
                                .label("status", if valid { "delivered" } else { "source_changed" })
                                .count("read_bytes", tool_bytes as u64)
                                .count(
                                    "admitted_bytes",
                                    if valid { admitted_bytes as u64 } else { 0 },
                                )
                                .flag("truncated", flags),
                        ),
                        |tx| {
                            qa::settle(
                                tx,
                                &reservation,
                                &turn.conversation_id,
                                tool_bytes,
                                elapsed(started),
                                if valid { admitted_bytes } else { 0 },
                            )
                        },
                    )
                    .map_err(storage)?;
                turn.counts.read_bytes += tool_bytes as u64;
                turn.counts.truncated |= flags;
                checked?;
                for notice in delivery.notices {
                    self.engine.push_advice(notice);
                }
                turn.counts.admitted_bytes += admitted_bytes as u64;
                turn.queries.push(QaQuerySummary {
                    tool: call.name.clone(),
                    conditions: bounded_object(&call.input, 16 * 1024)
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|(key, _)| key != "cursor")
                        .collect(),
                    result_count: delivered.len() as u64,
                    truncated: flags,
                });
                self.sources.extend(delivered);
                return Ok(output);
            }
        }
        let bytes = tool_bytes;
        self.session
            .db
            .write(
                spec().detail(
                    detail()
                        .label("status", "tool_unavailable")
                        .count("read_bytes", bytes as u64),
                ),
                |tx| {
                    qa::settle(
                        tx,
                        &reservation,
                        &turn.conversation_id,
                        bytes,
                        elapsed(started),
                        0,
                    )
                },
            )
            .map_err(storage)?;
        turn.counts.read_bytes += bytes as u64;
        if let Some(gap) = missing {
            push_gap(&mut self.gaps, gap);
        }
        self.checkpoint()?;
        Ok(ERROR_PACKET.into())
    }
}
