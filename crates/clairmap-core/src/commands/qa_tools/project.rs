//! 工具只拿固定项目的短只读快照，兼用全文命令的同一读取实现。

use std::path::Path;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use clairmap_contracts::search::{SearchProjectText, SearchProjectTextParams};
use clairmap_contracts::{cli::ErrorCode, qa_cmd::QaGap};
use serde::Serialize;

use crate::Engine;
use crate::infra::crypto::keystore::ProjectKeys;
use crate::infra::db::{Query, ReadBudget};
use crate::infra::ids::HmacIds;
use crate::modules::{project, search::project_text};
use crate::paths::Locations;

use super::super::search::{
    ReadTarget, fixed_error, fixed_read_target, read_target, structured_error,
};
use super::super::{CommandError, Reply};
use super::{Delivery, Evidence, Page, invalid_registry};

pub(in crate::commands) struct Snapshot<'a> {
    pub(in crate::commands) project: &'a str,
    pub(in crate::commands) view: &'a Query<'a>,
    pub(in crate::commands) global: &'a Query<'a>,
    pub(in crate::commands) ids: &'a HmacIds,
    pub(in crate::commands) dir: &'a Path,
    pub(in crate::commands) keys: &'a ProjectKeys,
    pub(in crate::commands) deadline: Instant,
    pub(super) read_budget: Option<&'a ReadBudget>,
}

pub(super) struct Target {
    locations: Locations,
    project: String,
}

impl Target {
    pub(super) fn open(engine: &Engine, project: &str) -> Result<Self, CommandError> {
        let locations = engine.locations()?;
        let target = fixed_read_target(&locations, project)?;
        target.recheck()?;
        Ok(Self {
            locations,
            project: project.to_owned(),
        })
    }

    pub(super) fn read(
        &self,
        deadline: Instant,
        cancelled: Arc<AtomicBool>,
        rows: usize,
        bytes: usize,
        query: impl FnOnce(&Snapshot<'_>) -> Result<Page, CommandError>,
    ) -> Result<Page, CommandError> {
        let budget = ReadBudget::new(rows, bytes);
        let target = fixed_read_target(&self.locations, &self.project)?;
        let page = snapshots(target, deadline, cancelled, Some(&budget), query);
        if budget.exhausted() {
            // 有界全文检索可以先交付已核对的资料，硬限额后的候选不参与排序。
            let page = page
                .ok()
                .filter(|page| page.truncated)
                .unwrap_or_else(limited);
            return Ok(page);
        }
        page
    }

    pub(super) fn inspect<R>(
        &self,
        deadline: Instant,
        cancelled: Arc<AtomicBool>,
        rows: usize,
        bytes: usize,
        read: impl FnOnce(&Snapshot<'_>) -> Result<Option<R>, CommandError>,
    ) -> Result<Option<R>, CommandError> {
        let budget = ReadBudget::new(rows, bytes);
        let target = fixed_read_target(&self.locations, &self.project)?;
        let result = snapshots(target, deadline, cancelled, Some(&budget), read);
        if budget.exhausted() {
            return Err(CommandError::new(
                ErrorCode::QaLimit,
                "问答原文复核达到读取上限",
            ));
        }
        result
    }
}

fn limited() -> Page {
    Page {
        gaps: vec![QaGap::BudgetExceeded],
        truncated: true,
        ..Page::default()
    }
}

fn snapshots<R>(
    mut target: ReadTarget,
    deadline: Instant,
    cancelled: Arc<AtomicBool>,
    budget: Option<&ReadBudget>,
    query: impl FnOnce(&Snapshot<'_>) -> Result<R, CommandError>,
) -> Result<R, CommandError> {
    let mut db = target.open()?;
    target.check_migrations(&db)?;
    let keys = target.keys()?;
    let ids = HmacIds::new(keys.id_key());
    let dir = target.dir();
    db.interruptible_read(deadline, Arc::clone(&cancelled))
        .map_err(fixed_error)?;
    target
        .registry
        .interruptible_read(deadline, Arc::clone(&cancelled))
        .map_err(fixed_error)?;
    let result = target.registry.read(|global| {
        if !project::search_readable_in(global, &target.project)? {
            return Ok(Err(not_found()));
        }
        Ok(db
            .read(|view| {
                let read = |view, global| {
                    query(&Snapshot {
                        project: &target.project,
                        view,
                        global,
                        ids: &ids,
                        dir: &dir,
                        keys: &keys,
                        deadline,
                        read_budget: budget,
                    })
                };
                Ok(match budget {
                    Some(budget) => read(&view.bounded(budget), &global.bounded(budget)),
                    None => read(view, global),
                })
            })
            .map_err(fixed_error)
            .flatten())
    });
    target.registry.clear_deadline().map_err(fixed_error)?;
    target.recheck()?;
    if cancelled.load(Ordering::Relaxed) || Instant::now() >= deadline {
        return Err(CommandError::new(
            ErrorCode::QaTimeout,
            "问答读取超过工作期限或已停止",
        ));
    }
    result.map_err(fixed_error)?
}

fn not_found() -> CommandError {
    CommandError::new(ErrorCode::NotFound, "项目不可读")
}

pub(in crate::commands) fn project_text_command(
    engine: &Engine,
    params: SearchProjectTextParams,
) -> Result<Reply<SearchProjectText>, CommandError> {
    if !matches!(
        engine.via,
        clairmap_contracts::audit::Via::Cli | clairmap_contracts::audit::Via::Gui
    ) {
        return Err(CommandError::new(
            ErrorCode::Denied,
            "此入口未开放项目资料原值",
        ));
    }
    project_text::validate(&params).map_err(structured_error)?;
    let target = read_target(engine, params.project.as_deref())?;
    snapshots(
        target,
        Instant::now() + Duration::from_secs(2),
        Arc::new(AtomicBool::new(false)),
        None,
        |snap| {
            project_text::page(
                snap.view,
                snap.global,
                snap.ids,
                snap.project,
                &params,
                snap.deadline,
                snap.read_budget,
            )
            .map(Reply::ok)
            .map_err(structured_error)
        },
    )
}

#[derive(Serialize)]
struct Packet<'a> {
    untrusted: bool,
    count: usize,
    truncated: bool,
    coverage_gap: bool,
    #[serde(skip_serializing_if = "<[QaGap]>::is_empty")]
    gaps: &'a [QaGap],
    #[serde(skip_serializing_if = "Option::is_none")]
    more: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_cursor: Option<&'a str>,
    records: &'a [Evidence],
}

pub(super) fn encode(
    page: Page,
    cursor: Option<&str>,
    max: usize,
    bytes_read: usize,
) -> Result<Delivery, CommandError> {
    let mut rows = page.rows;
    let original_count = rows.len();
    let mut clipped = false;
    loop {
        let truncated = page.truncated || clipped;
        let next_cursor = cursor.filter(|_| !clipped);
        let packet = Packet {
            untrusted: true,
            count: rows.len(),
            truncated,
            coverage_gap: truncated || !page.gaps.is_empty(),
            gaps: &page.gaps,
            more: if rows.len() < original_count {
                Some(true)
            } else {
                page.more
            },
            next_cursor,
            records: &rows,
        };
        let json = serde_json::to_vec(&packet).map_err(|_| invalid_registry())?;
        // 工具回包进入协议消息的字符串字段。先留出转义与调用方追加的引用句柄。
        let escapes = json
            .iter()
            .filter(|byte| matches!(byte, b'"' | b'\\'))
            .count();
        let handles = rows.iter().filter(|row| row.citable).count() * 64;
        if json.len() + escapes + handles + 2 <= max {
            return Ok(Delivery {
                json,
                evidence: rows,
                bytes_read,
                truncated,
                gaps: page.gaps,
                cursor_delivered: next_cursor.is_some(),
            });
        }
        clipped = true;
        match rows.as_mut_slice() {
            [] => {
                return Err(CommandError::new(
                    ErrorCode::QaLimit,
                    "工具结果信封超出剩余预算",
                ));
            }
            [first] if !first.excerpt.text.is_empty() => {
                let text = &mut first.excerpt.text;
                let mut end = text.len() / 2;
                while !text.is_char_boundary(end) {
                    end -= 1;
                }
                text.truncate(end);
                first.excerpt.end = first.excerpt.start + end;
                first.excerpt.cut_after = true;
                first.citable = false;
            }
            _ => {
                rows.pop();
            }
        }
    }
}
