//! 协作调用在独立的只读快照里装配规则，提交前照常核对装配证明。

use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};

use clairmap_contracts::cli::ErrorCode;

use super::{CommandError, DriveContext, db_error};
use crate::modules::{extract, project};
use crate::runtime::Runtime;

type RulesResult = Result<extract::PreparedRules, CommandError>;

enum Preparation {
    Loading(Receiver<RulesResult>),
    Ready(Arc<extract::PreparedRules>),
}

struct Slot {
    project: String,
    preparation: Preparation,
}

/// 一个引擎只保留一份规则装配，切换项目后再复用此槽。装配线程不持有项目写会话。
#[derive(Default)]
pub(super) struct Cache(Mutex<Option<Slot>>);

impl Cache {
    pub(super) fn ready(
        &self,
        context: &DriveContext<'_>,
    ) -> Result<Option<Arc<extract::PreparedRules>>, CommandError> {
        let mut slot = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(entry) = slot.as_mut()
            && let Preparation::Loading(channel) = &entry.preparation
        {
            let result = match channel.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return Ok(None),
                Err(TryRecvError::Disconnected) => Err(spawn_error()),
            };
            match result {
                Ok(rules) => entry.preparation = Preparation::Ready(Arc::new(rules)),
                Err(error) => {
                    let same_project = entry.project == context.session.id;
                    *slot = None;
                    if same_project {
                        return Err(error);
                    }
                }
            }
        }
        if let Some(entry) = slot.as_ref()
            && entry.project == context.session.id
            && let Preparation::Ready(rules) = &entry.preparation
        {
            let current = context
                .runtime
                .global
                .read(|global| {
                    Ok(context
                        .session
                        .db
                        .read(|project| rules.proof.matches(global, project)))
                })
                .map_err(db_error)?
                .map_err(db_error)?;
            if current {
                return Ok(Some(rules.clone()));
            }
        }
        let runtime = context.engine.runtime()?;
        let id = context.session.id.clone();
        let (sender, channel) = mpsc::channel();
        let project = id.clone();
        std::thread::Builder::new()
            .spawn(move || {
                let _ = sender.send(prepare(&runtime, &project));
            })
            .map_err(|_| spawn_error())?;
        *slot = Some(Slot {
            project: id,
            preparation: Preparation::Loading(channel),
        });
        Ok(None)
    }
}

fn spawn_error() -> CommandError {
    CommandError::new(ErrorCode::Internal, "无法准备抽取规则")
}

fn prepare(runtime: &Runtime, id: &str) -> RulesResult {
    let (master, global) = crate::runtime::open_search_registry(&runtime.locations)?;
    let project = project::open_project_db_inspect(&master, &runtime.locations.data_dir.path, id)
        .map_err(super::super::project::command_error)?;
    global
        .read(|global| {
            Ok(project.read(|project| {
                extract::PreparedRules::prepare(global, project, Default::default())
            }))
        })
        .map_err(db_error)?
        .map_err(db_error)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use clairmap_contracts::pipeline::{PipelineSegment, PipelineUntil, SegmentState};
    use serde_json::json;

    use super::*;
    use crate::commands::pipeline::{Followup, drive};
    use crate::modules::{audit, graph, ingest::test_support::TestProject, parse};

    #[test]
    fn plt_019_pending_rules_do_not_hold_the_pipeline_past_its_budget() {
        let project = TestProject::new();
        let engine = project.env.engine();
        let note = engine
            .run_command(
                "note.add",
                json!({"text":"测试样本·虚拟数据", "no_parse":true}),
            )
            .unwrap();
        let document = note.data["document_id"].as_str().unwrap();
        graph::stage_paragraphs(&project.session, document, 1, false, &["测试样本·虚拟数据"]);
        let (sender, receiver) = mpsc::channel();
        *engine.pipeline_rates.preparation.0.lock().unwrap() = Some(Slot {
            project: project.session.id.clone(),
            preparation: Preparation::Loading(receiver),
        });
        let before = audit::list_events(&project.session.db).unwrap().len();
        let started = Instant::now();
        let result = drive(
            &engine,
            &project.runtime,
            &project.session,
            &[PipelineSegment::Extract],
            &Followup {
                until: PipelineUntil::Extract,
                trigger: parse::Trigger::Manual,
                no_ocr: false,
                parse_limit: None,
            },
            Some(started + Duration::from_millis(200)),
            true,
        )
        .unwrap()
        .run;
        assert!(result.budget_reached);
        assert_eq!(result.segments[1].state, SegmentState::Queued);
        assert_eq!(result.segments[1].processed, 0);
        assert_eq!(
            audit::list_events(&project.session.db).unwrap().len(),
            before
        );
        assert!(started.elapsed() < Duration::from_secs(5));
        drop(sender);
    }
}
