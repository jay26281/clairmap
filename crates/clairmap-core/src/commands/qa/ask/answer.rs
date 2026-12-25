//! 只接收完整的行，逐段验形、验句柄、复核来源后发布。

use std::collections::BTreeSet;

use clairmap_contracts::{audit::Via, cli::CommandAdvice, qa_cmd::*};
use serde::Deserialize;
use serde_json::Value;

use super::{Events, Failure, Run, Source, context_bytes, in_scope, push_gap, visible};
use crate::{
    commands::qa_tools::input::bounded_object,
    modules::llm::qa::{ReadingWatch, Stream},
};

const MAX_OUTPUT: usize = 32 * 1024;
const MAX_LINE: usize = 4 * 1024;

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Frame {
    Segment {
        text: String,
        citation_ids: Vec<QaCitationId>,
    },
    End {
        kind: QaAnswerKind,
    },
    Insufficient {},
}

/// 作答响应原始字节的上限。
const MAX_STREAM: usize = 256 * 1024;

#[derive(Default)]
struct Frames {
    pending: String,
    bytes: usize,
    segments: Vec<QaSegment>,
    kind: Option<QaAnswerKind>,
    insufficient: bool,
    /// 因引用了选中范围外的原文而整段丢掉的段数。
    out_of_scope: usize,
}

impl Frames {
    /// `emit` 返回 `false` 表示这一段不能发布，整段丢掉并记证据不足。
    fn feed(
        &mut self,
        text: &str,
        emit: &mut dyn FnMut(&QaSegment) -> Result<bool, QaReason>,
    ) -> Result<(), QaReason> {
        self.bytes += text.len();
        if self.bytes > MAX_OUTPUT {
            return Err(QaReason::InvalidOutput);
        }
        self.pending.push_str(text);
        while let Some(end) = self.pending.find('\n') {
            let raw: String = self.pending.drain(..=end).collect();
            self.line(raw.trim_end_matches(['\n', '\r']), emit)?;
        }
        if self.pending.len() > MAX_LINE {
            return Err(QaReason::InvalidOutput);
        }
        Ok(())
    }

    fn line(
        &mut self,
        row: &str,
        emit: &mut dyn FnMut(&QaSegment) -> Result<bool, QaReason>,
    ) -> Result<(), QaReason> {
        if self.kind.is_some() {
            return Err(QaReason::InvalidOutput);
        }
        let fields =
            bounded_object(row.as_bytes(), MAX_LINE).map_err(|_| QaReason::InvalidOutput)?;
        let frame: Frame =
            serde_json::from_value(Value::Object(fields)).map_err(|_| QaReason::InvalidOutput)?;
        match frame {
            Frame::Segment { text, .. } if evidence_absence(&text) => {
                // 兼容模型仍把检索缺口写成事实段的情形，只保留固定缺口。
                self.insufficient = true;
            }
            Frame::Insufficient {} => self.insufficient = true,
            Frame::Segment { text, citation_ids } => {
                let mut ids = BTreeSet::new();
                if !visible(&text)
                    || citation_ids.is_empty()
                    || citation_ids.len() > 16
                    || !citation_ids.iter().all(|id| ids.insert(&id.0))
                {
                    return Err(QaReason::InvalidOutput);
                }
                let segment = QaSegment { text, citation_ids };
                if emit(&segment)? {
                    self.segments.push(segment);
                } else {
                    self.insufficient = true;
                    self.out_of_scope += 1;
                }
            }
            Frame::End { kind } => self.kind = Some(kind),
        }
        Ok(())
    }

    // 只有传输与模型协议都正常结束时，才验证末尾无换行的一帧。
    fn seal(
        &mut self,
        emit: &mut dyn FnMut(&QaSegment) -> Result<bool, QaReason>,
    ) -> Result<QaAnswerKind, QaReason> {
        if !self.pending.is_empty() {
            let last = std::mem::take(&mut self.pending);
            self.line(last.trim_end_matches('\r'), emit)?;
        }
        match self.kind {
            Some(kind)
                if self.segments.is_empty()
                    && (kind == QaAnswerKind::Insufficient || self.insufficient) =>
            {
                Ok(QaAnswerKind::Insufficient)
            }
            Some(kind @ (QaAnswerKind::Answered | QaAnswerKind::Limited))
                if !self.segments.is_empty() =>
            {
                Ok(kind)
            }
            _ => Err(QaReason::InvalidOutput),
        }
    }
}

fn evidence_absence(text: &str) -> bool {
    const MARKERS: &[&str] = &[
        "未找到",
        "没找到",
        "没有找到",
        "未查到",
        "查不到",
        "未查见",
        "未检索到",
        "没有查到",
        "未发现",
        "未见明确",
        "资料不足",
        "证据不足",
        "无足够证据",
        "无法确认",
        "不能确认",
        "无法确定",
        "资料未提供",
        "资料未注明",
        "资料未记载",
        "无法从资料",
        "no evidence",
        "could not find",
        "not found",
        "insufficient evidence",
        "no record of",
    ];
    let normalized = text.to_ascii_lowercase();
    MARKERS.iter().any(|marker| normalized.contains(marker))
}

impl Run<'_> {
    pub(super) fn answer(
        &mut self,
        turn: &mut QaTurn,
        messages: &[Value],
        events: &mut Events<'_>,
    ) -> Result<(), Failure> {
        let request = self.answer_request(turn, messages)?;
        for round in 0..=1 {
            turn.counts.model_attempts += 1;
            events.phase(QaPhase::Generating, &turn.counts);
            let mut stream = Stream::default();
            let mut frames = Frames::default();
            let mut failure = None;
            let mut watch = ReadingWatch::default();
            let (mut exchange, admitted) =
                self.attempt(turn, &request, MAX_STREAM, &mut |chunk| {
                    watch.feed(chunk, &mut |reading| {
                        events.reading(QaPhase::Generating, &turn.counts, reading);
                    });
                    stream.feed(turn.model.protocol, chunk, &mut |delta| match frames
                        .feed(delta, &mut |segment| self.publish(segment, events))
                    {
                        Ok(()) => true,
                        Err(reason) => {
                            failure = Some(reason);
                            false
                        }
                    })
                })?;
            turn.egress_attempted |= admitted;
            let own_words = exchange.own_words.take();
            let verdict = failure.or(exchange.reason).map_or_else(
                || {
                    if stream.finished()
                        && stream.usage.output.is_none_or(|count| {
                            count <= u64::from(turn.model.parameters.max_output_tokens)
                        })
                    {
                        frames.seal(&mut |segment| self.publish(segment, events))
                    } else {
                        Err(QaReason::InvalidOutput)
                    }
                },
                Err,
            );
            let mut gaps = self.gaps.clone();
            if frames.insufficient || verdict == Ok(QaAnswerKind::Insufficient) {
                push_gap(&mut gaps, QaGap::InsufficientEvidence);
            }
            let answer = verdict.map(|kind| {
                let kind = if kind == QaAnswerKind::Insufficient {
                    kind
                } else if gaps.is_empty() {
                    QaAnswerKind::Answered
                } else {
                    QaAnswerKind::Limited
                };
                QaAnswer {
                    kind,
                    label: QaAnswer::label(kind, &gaps),
                    segments: frames.segments.clone(),
                    gaps,
                }
            });
            let stored = answer
                .as_ref()
                .ok()
                .and_then(|answer| serde_json::to_string(answer).ok());
            self.close_exchange(
                turn,
                exchange,
                answer
                    .as_ref()
                    .map(|_| stored.as_deref())
                    .map_err(|reason| *reason),
                stream.usage,
            )?;
            match answer {
                Ok(answer) => {
                    let cited: BTreeSet<_> = frames
                        .segments
                        .iter()
                        .flat_map(|seg| seg.citation_ids.iter().map(|id| &id.0))
                        .collect();
                    turn.citations = self
                        .sources
                        .iter()
                        .filter_map(|source| {
                            let id = source.citation.as_ref()?;
                            if !cited.contains(&id.0) {
                                return None;
                            }
                            Some(QaCitation::Exact {
                                citation_id: id.clone(),
                                source_type: source.proof.source_type,
                                object_id: source.proof.object_id.clone(),
                                location: Box::new(source.proof.location.clone()?),
                                window: None,
                                row_locations: source.proof.row_locations.clone(),
                                row_windows: Vec::new(),
                            })
                        })
                        .collect();
                    turn.counts.citation_count = turn.citations.len() as u32;
                    self.report_scope(&answer, frames.out_of_scope);
                    turn.answer = Some(answer);
                    return Ok(());
                }
                Err(QaReason::InvalidOutput) if round == 0 && frames.segments.is_empty() => {}
                Err(reason) => return Err(Failure::model(reason, own_words)),
            }
        }
        Err(QaReason::InvalidOutput.into())
    }

    /// 限定了资料而答不全时说明原因和绕法：缺口类型里只有“证据不足”，用提示带出。
    fn report_scope(&self, answer: &QaAnswer, segments: usize) {
        // 桌面上没有命令行参数可说。
        let about = if self.engine.via == Via::Gui {
            "“关于”"
        } else {
            "“关于”（命令行是 --about）"
        };
        if segments > 0 {
            self.engine.push_advice(
                CommandAdvice::new(
                    "qa.citation_out_of_scope",
                    format!(
                        "有 {segments} 段回答的引用不在选中的资料里，已整段去掉。要问别处，去掉{about}再问整个项目。"
                    ),
                )
                .with_param("segments", segments),
            );
        } else if self.scope.is_some()
            // 已经说了这一轮没有查资料，就不再说“只看了选中的资料”。
            && !self.not_searched
            && answer.gaps.contains(&QaGap::InsufficientEvidence)
        {
            self.engine.push_advice(CommandAdvice::new(
                "qa.scope_insufficient",
                format!("只看了选中的资料，要查别处请去掉{about}再问。"),
            ));
        }
    }

    /// 作答的请求带完整历史；超限时才从最早的轮次裁历史证据。裁掉的句柄作废，
    /// 规划也没带过的来源没有发给模型，不再算本轮的依赖。
    fn answer_request(&mut self, turn: &QaTurn, messages: &[Value]) -> Result<String, QaReason> {
        let limit = context_bytes(&turn.model);
        let mut skip = 0;
        let mut request = self.model.answer_request(messages).to_string();
        while request.len() > limit && skip < self.history.len() {
            skip += 1;
            request = self.model.answer_request(&messages[skip..]).to_string();
        }
        if request.len() > limit {
            return Err(QaReason::BudgetExceeded);
        }
        let unsent = self
            .planning_sent_skip
            .unwrap_or(self.history.len())
            .min(skip);
        for old in self.history.iter().take(skip) {
            for source in &mut self.sources[old.sources.clone()] {
                source.citation = None;
            }
        }
        // 历史从新到旧排进来源表，最早几轮的来源连在一起。删在它们后面的只有工具结果，
        // 按句柄查找，不按位置。
        if unsent > 0 {
            let from = self.history[unsent - 1].sources.start;
            let to = self.history[0].sources.end;
            self.sources.drain(from..to);
        }
        if skip > 0 {
            push_gap(&mut self.gaps, QaGap::ContextTruncated);
        }
        // 没带证据的轮不算进提示的数字。
        let (turns, records) = self
            .history
            .iter()
            .take(skip)
            .filter(|old| old.records > 0)
            .fold((0, 0), |(turns, records), old| {
                (turns + 1, records + old.records)
            });
        if turns > 0 {
            self.engine.push_advice(
                CommandAdvice::new(
                    "qa.history_trimmed",
                    format!(
                        "为放下本轮请求，去掉了较早 {turns} 轮对话的历史证据（共 {records} 条）。"
                    ),
                )
                .with_param("turns", turns)
                .with_param("records", records),
            );
        }
        Ok(request)
    }

    /// 句柄须本轮签发、原文仍有效、落在选中的资料里。范围外的返回 `false`，不发布。
    fn publish(&self, segment: &QaSegment, events: &mut Events<'_>) -> Result<bool, QaReason> {
        self.checkpoint()?;
        let selected: Vec<Source> = segment
            .citation_ids
            .iter()
            .map(|id| {
                self.sources
                    .iter()
                    .find(|source| source.citation.as_ref() == Some(id))
                    .cloned()
                    .ok_or(QaReason::InvalidOutput)
            })
            .collect::<Result<_, _>>()?;
        if !selected
            .iter()
            .all(|source| in_scope(self.scope.as_ref(), &source.proof))
        {
            return Ok(false);
        }
        super::check(self.tools, &selected, self.deadline, &self.cancelled)?;
        self.checkpoint()?;
        events.segment(segment, &self.session.db, &self.cancelled)?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn llm_007_qa_evidence_absence_never_publishes_a_citation() {
        let mut frames = Frames::default();
        let mut unexpected = |_: &QaSegment| panic!("证据不足不能发布为事实段");
        assert_eq!(
            frames.line(
                r#"{"type":"insufficient","citation_ids":["rtest_1"]}"#,
                &mut unexpected,
            ),
            Err(QaReason::InvalidOutput)
        );
        frames
            .line(
                r#"{"type":"segment","text":"资料中未找到端口。","citation_ids":["rtest_1"]}"#,
                &mut unexpected,
            )
            .unwrap();
        frames
            .feed(r#"{"type":"end","kind":"answered"}"#, &mut unexpected)
            .unwrap();
        assert_eq!(frames.seal(&mut unexpected), Ok(QaAnswerKind::Insufficient));
        assert!(frames.insufficient && frames.segments.is_empty());
    }

    #[test]
    fn llm_007_qa_persisted_cancel_blocks_the_next_preview_without_watcher() {
        use crate::modules::ingest::test_support::{TestProject, write_tx};
        use crate::modules::qa;
        use clairmap_contracts::llm_cmd::{LlmKind, LlmProtocol, StructuredMode};
        use std::sync::atomic::AtomicBool;

        let project = TestProject::new();
        let engine = project.env.engine();
        let turn = QaTurn {
            project_id: project.project_id.clone(),
            conversation_id: super::super::new_id().unwrap(),
            turn_id: super::super::new_id().unwrap(),
            retry_of: None,
            question: "虚构问题".into(),
            about: None,
            status: QaTurnStatus::Running,
            model: QaModel {
                config_id: "fixture".into(),
                config_name: "fixture".into(),
                protocol: LlmProtocol::Openai,
                model: "fixture".into(),
                destination: LlmKind::Local,
                structured: StructuredMode::StrictParse,
                template_version: "qa-5".into(),
                retrieval: None,
                parameters: QaModelParameters {
                    temperature: None,
                    top_p: None,
                    seed: None,
                    context_tokens: 8192,
                    max_output_tokens: 1024,
                },
            },
            egress_attempted: false,
            reason: None,
            elapsed_ms: 0,
            counts: QaCounts::default(),
            answer: None,
            citations: Vec::new(),
            queries: Vec::new(),
        };
        write_tx(&project.session, |tx| {
            qa::create(tx, &turn.conversation_id, "虚构对话")?;
            qa::start(tx, "fixture-op", &turn, 0, &[])
        });
        let segment = QaSegment {
            text: "虚构事实".into(),
            citation_ids: vec![QaCitationId("r_fixture".into())],
        };
        let mut emitted = Vec::new();
        let mut sink = |event| {
            emitted.push(event);
            let reply = engine
                .run_command("qa.cancel", serde_json::json!({"turn_id":turn.turn_id}))
                .unwrap();
            assert_eq!(reply.data["state"], "requested");
        };
        let mut events = Events::new(&turn, &mut sink);
        let cancelled = AtomicBool::new(false);
        assert_eq!(
            events.segment(&segment, &project.session.db, &cancelled),
            Ok(())
        );
        assert_eq!(
            events.segment(&segment, &project.session.db, &cancelled),
            Err(QaReason::Cancelled)
        );
        assert_eq!(events.seq, 1);
        assert_eq!(emitted.len(), 1);
    }
}
