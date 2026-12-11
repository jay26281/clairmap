//! 只接收完整的行，逐段验形、验句柄、复核来源后发布。

use std::collections::BTreeSet;

use clairmap_contracts::qa_cmd::*;
use serde::Deserialize;
use serde_json::Value;

use super::{Events, Failure, Run, Source, context_bytes, push_gap, visible};
use crate::{commands::qa_tools::input::bounded_object, modules::llm::qa::Stream};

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
}

#[derive(Default)]
struct Frames {
    pending: String,
    bytes: usize,
    segments: Vec<QaSegment>,
    kind: Option<QaAnswerKind>,
}

impl Frames {
    fn feed(
        &mut self,
        text: &str,
        emit: &mut dyn FnMut(&QaSegment) -> Result<(), QaReason>,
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
        emit: &mut dyn FnMut(&QaSegment) -> Result<(), QaReason>,
    ) -> Result<(), QaReason> {
        if self.kind.is_some() {
            return Err(QaReason::InvalidOutput);
        }
        let fields =
            bounded_object(row.as_bytes(), MAX_LINE).map_err(|_| QaReason::InvalidOutput)?;
        let frame: Frame =
            serde_json::from_value(Value::Object(fields)).map_err(|_| QaReason::InvalidOutput)?;
        match frame {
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
                emit(&segment)?;
                self.segments.push(segment);
            }
            Frame::End { kind } => self.kind = Some(kind),
        }
        Ok(())
    }

    // 只有传输与模型协议都正常结束时，才验证末尾无换行的一帧。
    fn seal(
        &mut self,
        emit: &mut dyn FnMut(&QaSegment) -> Result<(), QaReason>,
    ) -> Result<QaAnswerKind, QaReason> {
        if !self.pending.is_empty() {
            let last = std::mem::take(&mut self.pending);
            self.line(last.trim_end_matches('\r'), emit)?;
        }
        match self.kind {
            Some(QaAnswerKind::Insufficient) if self.segments.is_empty() => {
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

impl Run<'_> {
    pub(super) fn answer(
        &mut self,
        turn: &mut QaTurn,
        messages: &[Value],
        events: &mut Events<'_>,
    ) -> Result<(), Failure> {
        let request = self.model.request(messages, &[], true).to_string();
        if request.len() > context_bytes(&turn.model) {
            return Err(QaReason::BudgetExceeded.into());
        }
        for round in 0..=1 {
            turn.counts.model_attempts += 1;
            events.phase(QaPhase::Generating, &turn.counts);
            let mut stream = Stream::default();
            let mut frames = Frames::default();
            let mut failure = None;
            let (exchange, admitted) = self.attempt(turn, &request, &mut |chunk| {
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
            let stored = verdict.as_ref().ok().and_then(|kind| {
                serde_json::to_string(&QaAnswer {
                    kind: *kind,
                    segments: frames.segments.clone(),
                    gaps: self.gaps.clone(),
                })
                .ok()
            });
            self.close_exchange(
                turn,
                exchange,
                verdict.as_ref().map(|_| stored.as_deref()).map_err(|r| *r),
                stream.usage,
            )?;
            match verdict {
                Ok(kind) => {
                    let kind = match kind {
                        QaAnswerKind::Insufficient => {
                            push_gap(&mut self.gaps, QaGap::InsufficientEvidence);
                            kind
                        }
                        QaAnswerKind::Answered if !self.gaps.is_empty() => QaAnswerKind::Limited,
                        _ => kind,
                    };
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
                            })
                        })
                        .collect();
                    turn.counts.citation_count = turn.citations.len() as u32;
                    turn.answer = Some(QaAnswer {
                        kind,
                        segments: frames.segments,
                        gaps: self.gaps.clone(),
                    });
                    return Ok(());
                }
                Err(QaReason::InvalidOutput) if round == 0 && frames.segments.is_empty() => {}
                Err(reason) => return Err(reason.into()),
            }
        }
        Err(QaReason::InvalidOutput.into())
    }

    fn publish(&self, segment: &QaSegment, events: &mut Events<'_>) -> Result<(), QaReason> {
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
        if !super::check(self.tools, &selected, self.deadline, &self.cancelled) {
            return Err(QaReason::SourceChanged);
        }
        self.checkpoint()?;
        events.segment(segment)
    }
}
