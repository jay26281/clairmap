//! 逐项目读取；排序只比较项目内名次与授权范围中的项目 ID 次序。

use std::collections::BTreeMap;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use clairmap_contracts::{
    audit::{AuditAction, Via},
    search::*,
    search_filter::{SearchFilter, SearchFilterHit, SearchFilterProject},
};

use crate::config::EnvSource;
use crate::infra::{
    crypto::keystore::KeyError,
    db::{AuditDetail, DbError, OpSpec, SqlErrorKind},
};
use crate::modules::project::{self, ProjectEnv, ProjectError, ProjectState};

use super::filter::{self, Selectors};
use super::query::{self, MAX_OUTPUT, Request, ResultPage, WorkBudget};

const MAX_PROJECTS: u32 = 256;
// 给至多 256 个固定形状的项目状态及信封留空间；命中按 JSON 实际字节计。
const HIT_BYTES: usize = MAX_OUTPUT - 128 * 1024;

pub(crate) fn run(
    env: &ProjectEnv<'_>,
    config: &EnvSource,
    query: &str,
    limit: usize,
    mask: bool,
    budget: &mut WorkBudget,
) -> Result<(SearchText, bool), DbError> {
    if !matches!(env.via, Via::Cli | Via::Gui) {
        return Err(DbError::InvalidOptions("此入口未开放跨项目检索"));
    }
    audited(env, || {
        let (ids, total) = env
            .global
            .read(|view| project::search_scope(view, MAX_PROJECTS))?;
        let (data, counts) = search_scope(env, config, query, limit, mask, budget, ids, total);
        let partial = counts.completed != u64::from(total) || data.truncated;
        let summary = AuditSummary {
            counts,
            not_visited: data.not_visited_projects,
            truncated: data.truncated,
            hits: data.hits.len(),
            partial,
        };
        Ok((data, summary))
    })
}

/// 先提交登记再进入查询。逐库读取不持全局写事务，收尾提交前只在内存中保留结果。
struct AuditSummary {
    counts: Counts,
    not_visited: u32,
    truncated: bool,
    hits: usize,
    partial: bool,
}

fn audited<T>(
    env: &ProjectEnv<'_>,
    search: impl FnOnce() -> Result<(T, AuditSummary), DbError>,
) -> Result<(T, bool), DbError> {
    let mut op = env
        .global
        .begin_op(OpSpec::new(AuditAction::SearchAll, env.via))?;
    let (data, summary) = match search() {
        Ok(result) => result,
        Err(error) => {
            op.abort(db_failure(&error))?;
            return Err(error);
        }
    };
    let counts = summary.counts;
    let detail = AuditDetail::new()
        .count("attempted", u64::from(counts.attempted))
        .count("completed", counts.completed)
        .count("not_visited", u64::from(summary.not_visited))
        .count("incomplete", u64::from(counts.attempted) - counts.completed)
        .count("hits", summary.hits as u64)
        .flag("truncated", summary.truncated);
    if let Err(error) = op.finish_by_ref(detail) {
        // 能写失败事件就明确记录原因；若连失败事件也写不了，留给启动恢复。
        op.abort(db_failure(&error))?;
        return Err(error);
    }
    Ok((data, summary.partial))
}

fn db_failure(error: &DbError) -> &'static str {
    match error {
        DbError::Audit(_) => "audit_error",
        DbError::Busy { .. } => "db_busy",
        DbError::Sql(sql) if sql.kind() == SqlErrorKind::Busy => "db_busy",
        _ => "db_error",
    }
}

#[derive(Default)]
struct Counts {
    attempted: u32,
    completed: u64,
}

#[allow(clippy::too_many_arguments)]
fn search_scope(
    env: &ProjectEnv<'_>,
    config: &EnvSource,
    query: &str,
    limit: usize,
    mask: bool,
    budget: &mut WorkBudget,
    ids: Vec<String>,
    total: u32,
) -> (SearchText, Counts) {
    let mut ranked = Ranked::new(limit);
    let mut visited = Vec::new();
    let mut counts = Counts::default();
    for (order, id) in ids.into_iter().enumerate() {
        if budget.exhausted() {
            break;
        }
        counts.attempted += 1;
        if !readable(env, &id) {
            continue;
        }
        // 以后项目的 ID 较大，同一名次不能挤掉目前最末的命中。
        let slots = ranked.slots();
        let mut rank = 0;
        let mut has_more = false;
        let status = match read_project(
            env,
            config,
            &id,
            query,
            mask,
            slots,
            !ranked.has_more(),
            budget,
            |hit, size| {
                let accepted = ranked.insert((rank, order), hit, size);
                rank += 1;
                accepted
            },
        ) {
            Ok(mut page) => {
                has_more = page.more == Some(true);
                page.projects.pop().expect("每个快照只查询一个项目")
            }
            Err(failure) => {
                ranked.remove(order);
                failure.status(&id)
            }
        };
        visited.push((order, status, has_more));
    }
    let not_visited = total - counts.attempted;
    let mut truncated = not_visited != 0 || ranked.byte_limited;
    let mut more = false;
    let mut projects = Vec::with_capacity(visited.len());
    for (order, mut status, has_more) in visited {
        // 只交付再次确认可读的项目；包括未命中、未建索引和打开失败的项目状态。
        if !readable(env, &status.project_id) {
            ranked.remove(order);
            continue;
        }
        // 读取期间若配置收紧，不能交付此前已取得的明文。无法确认配置则丢掉命中。
        if !status.masked && status.index.is_some() {
            match project::effective_mask(env, config, &status.project_id) {
                Ok(false) => {}
                Ok(true) => {
                    status.masked = true;
                    ranked.mask(order);
                }
                Err(_) => {
                    ranked.remove(order);
                    status.state = SearchProjectState::Unavailable;
                    status.reason = Some(SearchProjectReason::MaskUnavailable);
                    status.masked = true;
                }
            }
        }
        if status.state == SearchProjectState::Searched && !status.budget {
            counts.completed += 1;
        }
        truncated |= status.budget;
        more |= has_more;
        projects.push(status);
    }
    more |= ranked.has_more();
    let complete = counts.completed == u64::from(total) && !truncated;
    let hits = ranked
        .hits
        .into_values()
        .take(limit)
        .map(|(hit, _)| hit)
        .collect();
    (
        SearchText {
            scope: SearchScope::AllProjects,
            hits,
            projects,
            not_visited_projects: not_visited,
            truncated,
            more: if more {
                Some(true)
            } else {
                complete.then_some(false)
            },
        },
        counts,
    )
}

fn readable(env: &ProjectEnv<'_>, id: &str) -> bool {
    matches!(
        project::registry_state(env, id),
        Ok(ProjectState::Active | ProjectState::Archived)
    )
}

#[allow(clippy::too_many_arguments)]
fn read_project(
    env: &ProjectEnv<'_>,
    config: &EnvSource,
    id: &str,
    query: &str,
    mask: bool,
    limit: usize,
    probe_more: bool,
    budget: &mut WorkBudget,
    accept: impl FnMut(SearchHit, usize) -> bool,
) -> Result<SearchText, Failure> {
    let masked = project::effective_mask(env, config, id)
        .map_err(|_| Failure::Unavailable(SearchProjectReason::MaskUnavailable))?
        || mask;
    if budget.exhausted() {
        return Err(Failure::Budget);
    }
    let mut db = project::open_project_db_read_only(env, id).map_err(Failure::open)?;
    let exhausted = Arc::new(AtomicBool::new(false));
    if let Some(deadline) = budget.deadline {
        db.deadline(deadline, Arc::clone(&exhausted))
            .map_err(Failure::database)?;
    }
    let mut output = None;
    let read = db.read(|view| {
        let index = super::status(view)?;
        let request = Request {
            project: id,
            doc: None,
            query,
            limit,
            masked,
            include_context: true,
            probe_more,
        };
        let page = output.insert(ResultPage::new(&request, index, None));
        query::visit(view, &request, page, budget, accept)
    });
    if exhausted.load(Ordering::Relaxed) {
        output.as_mut().ok_or(Failure::Budget)?.truncate();
    } else {
        read.map_err(Failure::database)?;
    }
    Ok(output.ok_or(Failure::Budget)?.data)
}

enum Failure {
    Budget,
    CategoryUnavailable,
    Unavailable(SearchProjectReason),
}

impl Failure {
    fn open(error: ProjectError) -> Self {
        use KeyError::*;
        match error {
            ProjectError::Db(error) => Self::database(error),
            ProjectError::Key(NotFound { .. } | WrongMasterKey { .. } | Permission { .. }) => {
                Self::Unavailable(SearchProjectReason::Locked)
            }
            ProjectError::Key(Integrity { .. } | ProjectMismatch { .. } | Format { .. }) => {
                Self::Unavailable(SearchProjectReason::Integrity)
            }
            _ => Self::Unavailable(SearchProjectReason::CannotOpen),
        }
    }

    fn database(error: DbError) -> Self {
        use SearchProjectReason::*;
        Self::Unavailable(match error {
            DbError::Busy { .. } | DbError::OpConflict => Locked,
            DbError::Sql(ref err) if err.kind() == SqlErrorKind::Busy => Locked,
            _ if crate::runtime::database_damaged(&error) => Integrity,
            _ => CannotOpen,
        })
    }

    fn status(self, id: &str) -> SearchProject {
        let (state, reason, budget) = match self {
            Self::Budget => (SearchProjectState::Budget, None, true),
            Self::CategoryUnavailable => (SearchProjectState::Incompatible, None, false),
            Self::Unavailable(reason) => (SearchProjectState::Unavailable, Some(reason), false),
        };
        SearchProject {
            project_id: id.to_owned(),
            state,
            index: None,
            reason,
            masked: true,
            budget,
            no_effective_ir: None,
        }
    }
}

/// 保留全局最好的 K+1 条，而不是每项目保留 K 条。末位被替换后可进一步收紧后续项目的查询。
struct Ranked<H> {
    hits: BTreeMap<(usize, usize), (H, usize)>,
    limit: usize,
    bytes: usize,
    byte_limited: bool,
}

impl<H> Ranked<H> {
    fn new(limit: usize) -> Self {
        Self {
            hits: BTreeMap::new(),
            limit,
            bytes: 0,
            byte_limited: false,
        }
    }

    fn has_more(&self) -> bool {
        self.hits.len() > self.limit
    }

    fn slots(&self) -> usize {
        if self.has_more() {
            self.hits.last_key_value().expect("有命中").0.0
        } else {
            self.limit + 1
        }
    }

    fn insert(&mut self, key: (usize, usize), hit: H, size: usize) -> bool {
        self.hits.insert(key, (hit, size));
        self.bytes += size;
        if self.hits.len() > self.limit + 1 {
            self.pop_last();
        }
        let mut complete = true;
        while self.bytes > HIT_BYTES {
            self.pop_last();
            self.byte_limited = true;
            complete = false;
        }
        complete
    }

    fn pop_last(&mut self) {
        self.bytes -= self.hits.pop_last().expect("有命中").1.1;
    }

    fn remove(&mut self, order: usize) {
        self.hits.retain(|key, (_, size)| {
            if key.1 == order {
                self.bytes -= *size;
                false
            } else {
                true
            }
        });
    }
}

impl Ranked<SearchHit> {
    fn mask(&mut self, order: usize) {
        for (_, (hit, _)) in self.hits.iter_mut().filter(|(key, _)| key.1 == order) {
            hit.masked = true;
            hit.locator = None;
            hit.excerpt = None;
            hit.matched = None;
        }
    }
}

pub(crate) fn filter_all(
    env: &ProjectEnv<'_>,
    query: &str,
    limit: usize,
    selectors: &Selectors,
    budget: &mut WorkBudget,
) -> Result<(SearchFilter, bool), DbError> {
    if !matches!(env.via, Via::Cli | Via::Gui) {
        return Err(DbError::InvalidOptions("此入口未开放跨项目检索"));
    }
    audited(env, || {
        let (ids, total) = env
            .global
            .read(|view| project::search_scope(view, MAX_PROJECTS))?;
        let mut ranked = Ranked::new(limit);
        let mut visited = Vec::new();
        let mut counts = Counts::default();
        for (order, id) in ids.into_iter().enumerate() {
            if budget.exhausted() {
                break;
            }
            counts.attempted += 1;
            if !readable(env, &id) {
                continue;
            }
            let request = Request {
                project: &id,
                doc: None,
                query,
                limit: ranked.slots(),
                masked: false,
                include_context: false,
                probe_more: !ranked.has_more(),
            };
            let mut rank = 0;
            let result = read_filtered(env, &request, selectors, budget, |hit, size| {
                let accepted = ranked.insert((rank, order), hit, size);
                rank += 1;
                accepted
            });
            let (status, more) = match result {
                Ok(page) => page,
                Err(failure) => {
                    ranked.remove(order);
                    let base = failure.status(&id);
                    (
                        SearchFilterProject {
                            project_id: base.project_id,
                            state: base.state,
                            index: None,
                            projection: None,
                            reason: base.reason,
                            budget: base.budget,
                            no_effective_ir: None,
                            parse_tasks_incomplete: None,
                            category_available: false,
                        },
                        false,
                    )
                }
            };
            visited.push((order, status, more));
        }
        let not_visited = total - counts.attempted;
        let mut truncated = not_visited != 0 || ranked.byte_limited;
        let mut more = false;
        let mut projects = Vec::with_capacity(visited.len());
        for (order, status, has_more) in visited {
            if !readable(env, &status.project_id) {
                ranked.remove(order);
                continue;
            }
            counts.completed += u64::from(filter::complete(&status));
            truncated |= status.budget;
            more |= has_more;
            projects.push(status);
        }
        more |= ranked.has_more();
        let partial = counts.completed != u64::from(total) || truncated;
        let hits: Vec<_> = ranked
            .hits
            .into_values()
            .take(limit)
            .map(|(hit, _)| hit)
            .collect();
        let summary = AuditSummary {
            counts,
            not_visited,
            truncated,
            hits: hits.len(),
            partial,
        };
        Ok((
            SearchFilter::Text {
                scope: SearchScope::AllProjects,
                hits,
                projects,
                not_visited_projects: not_visited,
                truncated,
                more: if more {
                    Some(true)
                } else {
                    (!partial).then_some(false)
                },
            },
            summary,
        ))
    })
}

fn read_filtered(
    env: &ProjectEnv<'_>,
    request: &Request<'_>,
    selectors: &Selectors,
    budget: &mut WorkBudget,
    accept: impl FnMut(SearchFilterHit, usize) -> bool,
) -> Result<(SearchFilterProject, bool), Failure> {
    let mut db = project::open_project_db_read_only(env, request.project).map_err(Failure::open)?;
    let exhausted = Arc::new(AtomicBool::new(false));
    if let Some(deadline) = budget.deadline {
        db.deadline(deadline, Arc::clone(&exhausted))
            .map_err(Failure::database)?;
    }
    let mut output = None;
    let mut projection = None;
    let mut parse_coverage = None;
    let mut category_available = false;
    let read = env.global.read(|global| {
        Ok(db.read(|view| {
            category_available = crate::modules::navigation::category_available(view)?;
            if selectors.selects_category() && !category_available {
                return Ok(());
            }
            let page = output.insert(ResultPage::new(request, super::status(view)?, None));
            filter::text_snapshot(
                view,
                global,
                request,
                selectors,
                page,
                &mut projection,
                budget,
                accept,
            )?;
            parse_coverage = filter::parse_coverage(view, page, budget)?;
            Ok(())
        }))
    });
    if exhausted.load(Ordering::Relaxed) {
        output.as_mut().ok_or(Failure::Budget)?.truncate();
    } else {
        read.map_err(Failure::database)?
            .map_err(Failure::database)?;
    }
    if selectors.selects_category() && !category_available {
        return Err(Failure::CategoryUnavailable);
    }
    let output = output.ok_or(Failure::Budget)?;
    Ok((
        filter::coverage(&output, projection, parse_coverage, category_available),
        output.data.more == Some(true),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::audit::list_events;
    use crate::runtime::test_support::Env;

    /// 跨项目检索里读不了的项目写“打不开”，真坏了的才写完整性失败。
    #[test]
    fn sec_005_an_unreadable_project_is_not_listed_as_damaged() {
        use crate::infra::db::failures_for_tests::{DAMAGE, ENVIRONMENT, open, query};

        let reason = |error| match Failure::database(error) {
            Failure::Unavailable(reason) => reason,
            _ => panic!("库出错都写原因"),
        };
        for (code, _) in ENVIRONMENT {
            for error in [open(code), query(code).into()] {
                assert!(matches!(reason(error), SearchProjectReason::CannotOpen));
            }
        }
        for code in DAMAGE {
            for error in [open(code), query(code).into()] {
                assert!(matches!(reason(error), SearchProjectReason::Integrity));
            }
        }
    }

    #[test]
    fn prj_010_search_all_begin_failure_never_enters_query() {
        let env = Env::new();
        let runtime = env.engine().runtime().unwrap();
        // xtask-allow(R1): 仅在测试库注入审计登记失败。
        runtime.global.tamper_for_tests("CREATE TRIGGER sch_test_begin_fail BEFORE INSERT ON aud_event WHEN NEW.action = 'search_all' BEGIN SELECT RAISE(ABORT, 'test audit failure'); END;").unwrap();
        let result =
            audited::<SearchText>(&runtime.project_env(), || panic!("登记失败不得开始查询"));
        assert!(matches!(result, Err(DbError::Audit(_))));
        assert!(
            list_events(&runtime.global)
                .unwrap()
                .iter()
                .all(|e| e.action != "search_all")
        );
    }

    #[test]
    fn prj_010_search_all_records_fixed_class_on_run_level_abort() {
        let env = Env::new();
        let runtime = env.engine().runtime().unwrap();
        let result = audited::<SearchText>(&runtime.project_env(), || {
            Err(DbError::Sql(crate::infra::db::SqlError::row_shape(0)))
        });
        assert!(matches!(result, Err(DbError::Sql(_))));
        let events: Vec<_> = list_events(&runtime.global)
            .unwrap()
            .into_iter()
            .filter(|e| e.action == "search_all")
            .collect();
        assert_eq!(events.len(), 2);
        let begin = events[0].detail.as_ref().unwrap();
        let failure = events[1].detail.as_ref().unwrap();
        assert_eq!(begin["op_id"], failure["op_id"]);
        assert_eq!(failure["phase"], "failed");
        assert_eq!(failure["error_class"], "db_error");
    }
}
