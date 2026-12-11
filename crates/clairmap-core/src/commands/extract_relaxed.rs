//! D122：只读查询尚未成为正式提及的候选。

use crate::{
    Engine,
    commands::{
        ArgSpec, CommandError, CommandSpec, Effect, Example, PROJECT_ARG, Reply, Scope,
        ingest::read_session, parse::resolve_document,
    },
    modules::extract,
};
use clairmap_contracts::extract_cmd::{RelaxedList, RelaxedListParams, RelaxedView};

const ARGS: &[ArgSpec] = &[
    PROJECT_ARG,
    ArgSpec::positional("document", "文档", "文档 ID 或前缀").required(),
    ArgSpec::option("state", "状态", "uncertain（默认）或 false").choices(&["uncertain", "false"]),
    ArgSpec::flag("history", "和 --state false 一起用，包括已退役的判假记录"),
    ArgSpec::option("limit", "数量", "每页条数（1–100，缺省 50）").integer(),
    ArgSpec::option("cursor", "游标", "上一页返回的 next_cursor"),
];

pub(super) fn spec() -> CommandSpec {
    CommandSpec::engine(
        "extract.relaxed-list",
        "查看放宽规则中待判断或拿不准的低置信候选，或显式查询判假的记录",
        |engine, params: RelaxedListParams| list(engine, &params).map(Reply::ok),
    )
    .args(ARGS)
    .examples(&[Example {
        note: "显式查看被模型判断为假的候选",
        command: "clairmap extract relaxed-list doc_0190aaaa --state false",
    }])
    .scope(Scope::Project)
    .effect(Effect::ReadOnly)
    .needs_state()
    .sample(crate::commands::ingest::sample_doc)
}

fn is_mention(id: &str) -> bool {
    id.len() == 36
        && id.strip_prefix("men_").is_some_and(|s| {
            s.bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        })
}

fn list(engine: &Engine, params: &RelaxedListParams) -> Result<RelaxedList, CommandError> {
    let limit = params.limit.unwrap_or(50);
    if !(1..=100).contains(&limit) {
        return Err(CommandError::usage("--limit 必须为 1–100"));
    }
    if params.history && params.state != RelaxedView::False {
        return Err(CommandError::usage("--history 只可与 --state false 同用"));
    }
    let (task, after) = match params.cursor.as_deref() {
        None => ("", ""),
        Some(cursor) if !params.history && is_mention(cursor) => ("", cursor),
        Some(cursor) if params.history => cursor
            .split_once(':')
            .filter(|(task, id)| crate::infra::ids::is_uuid_v7(task) && is_mention(id))
            .ok_or_else(|| CommandError::usage("--cursor 必须使用上一页返回的游标"))?,
        Some(_) => return Err(CommandError::usage("--cursor 必须使用上一页返回的游标")),
    };
    let (_runtime, session) = read_session(engine, params.project.as_deref())?;
    let doc = resolve_document(&session, &params.document)?;
    session
        .db
        .read(|view| {
            if params.history {
                extract::relaxed_false_history(view, &doc, task, after, limit)
            } else {
                extract::list_relaxed(view, &doc, params.state, after, limit)
            }
        })
        .map_err(|_| {
            CommandError::new(
                clairmap_contracts::cli::ErrorCode::Internal,
                "无法读取放宽候选",
            )
        })
}
