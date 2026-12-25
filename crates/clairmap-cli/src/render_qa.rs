//! 问答的终态、预览和安全输入。

use std::fmt::Write;

use clairmap_contracts::{cli::ErrorCode, qa_cmd::*};
use clairmap_core::{
    CommandError,
    text::{ReadLimitedError, safe_display},
};
use serde_json::{Value, json};

use crate::Terminal;

pub(super) const RENDERERS: &[(&str, super::Renderer)] = &[
    ("qa.create", conversation),
    ("qa.list", list),
    ("qa.show", show),
    ("qa.rename", conversation),
    ("qa.delete", delete),
    ("qa.ask", ask),
    ("qa.cancel", cancel),
    ("qa.cite", cite),
];

const MAX_QUESTION: usize = 8192;

pub(crate) fn prepare(params: &mut Value, terminal: &Terminal<'_>) -> Result<(), CommandError> {
    let invalid = || CommandError::usage("请从 --stdin 或交互终端输入 UTF-8 问题，最多 8 KiB");
    let object = params.as_object_mut().ok_or_else(invalid)?;
    let from_stdin = object
        .remove("stdin")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if let Some(retry) = object.remove("retry") {
        if from_stdin || object.contains_key("about") {
            return Err(CommandError::usage(
                "--retry 不可与 --stdin 或 --about 一起使用",
            ));
        }
        object.insert("retry_of".into(), retry);
        return Ok(());
    }
    if let Some(about) = object.get_mut("about") {
        let invalid = || CommandError::usage("--about 须为类型:完整ID 或选区 JSON 锚点");
        let value = about.as_str().ok_or_else(invalid)?.trim();
        *about = if value.starts_with('{') {
            serde_json::from_str(value).map_err(|_| invalid())?
        } else {
            let (kind, id) = value.split_once(':').ok_or_else(invalid)?;
            let kind = match kind {
                "doc" | "document" => "document",
                "mention" => "mention",
                "entity" => "entity",
                "relation" => "relation",
                _ => return Err(CommandError::usage("--about 的对象类型无效")),
            };
            json!({"type":kind,"id":id})
        };
    }
    let question = if from_stdin {
        if terminal.io.stdin_is_terminal() {
            return Err(CommandError::usage("--stdin 须从非终端输入读取问题"));
        }
        let bytes = terminal
            .io
            .read_stdin(MAX_QUESTION)
            .map_err(|error| match error {
                ReadLimitedError::TooLarge { .. } => invalid(),
                ReadLimitedError::Io { .. } => {
                    CommandError::new(ErrorCode::Internal, "读取问答输入失败")
                }
            })?;
        let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
        std::str::from_utf8(bytes)
            .map_err(|_| invalid())?
            .to_owned()
    } else if terminal.console.interactive() {
        terminal
            .console
            .ask_secret("输入问题（无回显，回车提交）：")
            .map_err(|_| CommandError::new(ErrorCode::Internal, "读取问答输入失败"))?
            .ok_or_else(invalid)?
            .to_string()
    } else {
        return Err(invalid());
    };
    if question.len() > MAX_QUESTION {
        return Err(invalid());
    }
    object.insert("question".into(), Value::String(question));
    Ok(())
}

pub(crate) fn preview(event: &QaStreamEvent, started: &mut bool) -> Option<String> {
    match event {
        QaStreamEvent::Started { turn_id, .. } => {
            Some(format!("问答轮 {}。\n", safe_display(turn_id)))
        }
        QaStreamEvent::Segment { segment, .. } => {
            let text = segment_line(segment);
            if std::mem::replace(started, true) {
                Some(text)
            } else {
                Some(format!("以下为未提交预览。\n{text}"))
            }
        }
        _ => None,
    }
}

pub(crate) fn progress(event: &QaStreamEvent) -> Option<String> {
    let QaStreamEvent::Phase {
        phase,
        counts,
        reading,
        ..
    } = event
    else {
        return None;
    };
    let phase = match (reading, phase) {
        (Some(reading), _) => match reading.percent {
            Some(percent) => format!("模型在读资料（{percent}%）"),
            None => "模型在读资料".into(),
        },
        (None, QaPhase::Waiting) => "等模型许可".into(),
        (None, QaPhase::Querying) => "查询证据".into(),
        (None, QaPhase::Generating) => "生成回答".into(),
    };
    Some(format!(
        "{phase}，模型请求 {} 次，查询 {} 次",
        counts.model_attempts, counts.tool_attempts
    ))
}

fn segment_line(segment: &QaSegment) -> String {
    let refs: Vec<_> = segment
        .citation_ids
        .iter()
        .map(|id| safe_display(&id.0))
        .collect();
    format!("{} [{}]\n", safe_display(&segment.text), refs.join("，"))
}

fn conversation_line(item: &QaConversation) -> String {
    format!(
        "{}  {}（{} 轮）\n",
        safe_display(&item.conversation_id),
        safe_display(&item.title),
        item.turn_count
    )
}

fn conversation(value: &Value) -> Option<String> {
    Some(conversation_line(
        &serde_json::from_value(value.clone()).ok()?,
    ))
}

fn list(value: &Value) -> Option<String> {
    let list: QaList = serde_json::from_value(value.clone()).ok()?;
    let mut out: String = list.conversations.iter().map(conversation_line).collect();
    if let Some(cursor) = list.next_cursor {
        let _ = writeln!(out, "下一页游标 {}", safe_display(&cursor));
    }
    Some(out)
}

fn show(value: &Value) -> Option<String> {
    let show: QaShow = serde_json::from_value(value.clone()).ok()?;
    let mut out = conversation_line(&show.conversation);
    for turn in show.turns.iter().rev() {
        let _ = writeln!(
            out,
            "{}  {}",
            safe_display(&turn.turn_id),
            safe_display(&turn.question)
        );
        out.push_str(&turn_status(turn));
        if let Some(answer) = &turn.answer {
            for segment in &answer.segments {
                out.push_str(&segment_line(segment));
            }
        }
    }
    if let Some(cursor) = show.next_cursor {
        let _ = writeln!(out, "下一页游标 {}", safe_display(&cursor));
    }
    Some(out)
}

fn turn_status(turn: &QaTurn) -> String {
    let status = match turn.status {
        QaTurnStatus::Running => "进行中",
        QaTurnStatus::Completed => match turn.answer.as_ref().and_then(|answer| answer.label) {
            Some(QaAnswerLabel::Insufficient) => "已提交，证据不足",
            Some(QaAnswerLabel::Limited) => "已提交有限回答",
            None => "已提交",
        },
        QaTurnStatus::Cancelled => "已停止，预览未提交",
        QaTurnStatus::TimedOut => "已超时，预览未提交",
        QaTurnStatus::Interrupted => "已中断，预览未提交",
        QaTurnStatus::Failed => "问答失败，预览未提交",
    };
    let mut out = format!("{status}（轮 {}）。\n", safe_display(&turn.turn_id));
    if let Some(answer) = &turn.answer {
        for gap in &answer.gaps {
            let reason = match gap {
                QaGap::InsufficientEvidence => "资料不足以支持部分或全部问题",
                QaGap::IndexIncomplete => "全文索引尚未就绪或还有待处理项",
                QaGap::ProjectionIncomplete => "图谱覆盖不完整",
                QaGap::SourceUnparsed => "指定资料没有有效解析结果",
                QaGap::QueryIncomplete => "查询缺少可信观测数据",
                QaGap::ToolUnavailable => "有工具查询未能完成",
                QaGap::SourceUnavailable => "指定原文来源已不可用",
                QaGap::ResultsTruncated => "部分查询结果被截断",
                QaGap::ContextTruncated => "部分历史或上下文未纳入",
                QaGap::BudgetExceeded => "达到问答预算上限",
            };
            let _ = writeln!(out, "缺口：{reason}。");
        }
    }
    out
}

fn ask(value: &Value) -> Option<String> {
    if let Ok(turn) = serde_json::from_value::<QaTurn>(value.clone()) {
        return Some(turn_status(&turn));
    }
    let terminal: QaTerminal = serde_json::from_value(value.clone()).ok()?;
    Some(format!(
        "本轮未提交回答（轮 {}）。\n",
        safe_display(&terminal.turn_id)
    ))
}

fn delete(value: &Value) -> Option<String> {
    let data: QaDelete = serde_json::from_value(value.clone()).ok()?;
    Some(format!(
        "已删除会话 {}。\n",
        safe_display(&data.conversation_id)
    ))
}

fn cancel(value: &Value) -> Option<String> {
    let data: QaCancel = serde_json::from_value(value.clone()).ok()?;
    let text = match data.state {
        QaCancelState::Requested => "取消请求已登记",
        QaCancelState::AlreadyRequested => "取消请求此前已登记",
        QaCancelState::Finished => "本轮已结束",
    };
    Some(format!("{text}（轮 {}）。\n", safe_display(&data.turn_id)))
}

fn cite(value: &Value) -> Option<String> {
    let data: QaCitation = serde_json::from_value(value.clone()).ok()?;
    match data {
        QaCitation::Exact {
            citation_id,
            object_id,
            location,
            window,
            row_windows,
            ..
        } => {
            let mut out = format!(
                "{}  来源 {}\n",
                safe_display(&citation_id.0),
                safe_display(&object_id)
            );
            let (_, label) = super::doc::location_label(&location);
            let _ = writeln!(out, "  {label}");
            if row_windows.is_empty() {
                if let Some(window) = window {
                    super::doc::render_locate_window(&mut out, &window)?;
                }
            } else {
                for cell in row_windows {
                    super::doc::render_locate_window(&mut out, &cell)?;
                }
            }
            Some(out)
        }
        QaCitation::Unavailable { citation_id, .. } => Some(format!(
            "{}  来源已不可用。\n",
            safe_display(&citation_id.0)
        )),
    }
}
