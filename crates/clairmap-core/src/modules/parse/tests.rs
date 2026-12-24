//! 消费循环的测试（SBX-004、SBX-005、SBX-007、NFR-005、LOG-003、LOG-004）。
//!
//! [`Dispatch`](crate::infra::sandbox::Dispatch) 与暂存的子文件要借用真的对象存储（按范围读取与暂存由轨道 B 实现），所以运行序列用
//! 脚本化的 [`FakeLane`] 驱动；[`DispatcherLane`](super::lane::DispatcherLane) 另用一个假的 `Dispatcher` 驱动 `prepare` 中止与打开输入
//! 失败两条路径。

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use clairmap_contracts::config::{SandboxConfig, SandboxLevel};
use clairmap_contracts::system::{LevelAssessment, MinLevelSource, ProductLocation};
use clairmap_contracts::worker::{
    AttemptResult, DoneWarnings, MagicFamily, Missing, NetBasis, Reason, TestKind, WorkerKind,
};
use serde_json::Value;

use super::estimate::DocMeta;
use super::estimate::{self, CostModel, Models};
use super::lane::{Lane, LaneDone, Published, task_limits, wall_clock};
use super::run::BusyPolicy;
use super::{
    InputSpec, Inputs, ParseError, ParseFault, ParseOutcome, ParseRequest, PasswordAdded,
    PasswordError, RemoveTarget, Trigger, add_password, document_hints, list_passwords,
    note_password_success, password_snapshot, remove_password, requeue_blocked, run_parse,
    task_candidates, wxapkg_appids,
};
use crate::commands::{
    LongTreeDecision, LongTreePrompt, NonInteractivePrompts, ParsePrompts, ScriptedPrompts,
};
use crate::infra::crypto::object::ObjectId;
use crate::infra::jobs::{self, Claimed, JobKind, TreeBudget};
use crate::infra::sandbox::{
    AbortCause, AttemptExit, AttemptOutcome, Busy, Completion, Dispatch, Dispatcher, ExitKind,
    LevelOutcome, Prepared, ProductPaths, RunAbort, RunContext, UnprotectedLocation,
};
use crate::modules::audit::list_events;
use crate::modules::ingest::test_support::{TestProject, ids_of, vault_of, write_tx};
use crate::modules::project::ProjectSession;
use clairmap_contracts::config::LongTreePolicy;
use clairmap_contracts::password_cmd::MASKED_VALUE;
use zeroize::Zeroizing;

// ---------------------------------------------------------------------------------------------
// 脚本化的假 broker
// ---------------------------------------------------------------------------------------------

/// 一个任务某次尝试的脚本。
#[derive(Debug, Clone, Copy)]
enum Step {
    /// 成功，带这么多个子文件（每个 10 字节）。
    Ok(u64),
    /// 失败。
    Fail(Reason),
    Unsupported,
    Blocked,
    /// 改派到魔数族。
    Redirect(MagicFamily),
}

/// [`FakeLane::on_next`]：取回一个任务的结果时按主体调用一次。
type OnNext = Box<dyn FnMut(&str)>;

/// 消费循环对 broker 的调用。
#[derive(Debug, Clone, PartialEq, Eq)]
enum Call {
    Prepare,
    Submit(String),
    Next,
    /// 提交（IR 落库与子文件发布）。
    Commit,
    /// 以 `unsupported` 结束时写结果行。
    CommitUnsupported,
    Shutdown,
}

struct FakeLane {
    prepare: Option<Result<Prepared, RunAbort>>,
    scripts: HashMap<String, VecDeque<Step>>,
    build_fail: HashMap<String, Reason>,
    redirect_known: bool,
    capacity: usize,
    running: VecDeque<(String, String)>,
    commit_fail: Option<Reason>,
    /// `unsupported` 结束时真的写一行没有块的结果行（经 `super::commit_unsupported`；声明的扩展名固定给 `docx`）。
    real_unsupported: bool,
    /// 成功的尝试真的入队 `Step::Ok(n)` 个子文件的任务（`jobs::enqueue_child`，主体 `<容器>/child-<i>`）并报告发布
    /// （耗时估算的用例）：与真实现一样，子文件的任务在同一写事务里入队。
    expand: bool,
    /// 成功的尝试记进尝试记录的耗时（毫秒）。
    duration_ms: u64,
    /// 按主体指定的耗时（毫秒；没有的用 `duration_ms`）。
    durations: HashMap<String, u64>,
    /// 注入的文档输入（长度与种类）：`doc_meta` 按它回答；没有的文档查不到。
    sizes: HashMap<String, DocMeta>,
    calls: Vec<Call>,
    /// 取回一个任务的结果时调用（按主体）：长树提醒等回答期间别的树照常处理的用例用它放行回答。
    on_next: Option<OnNext>,
    /// 提交成功的结果时（在写事务里）先等这么久：槽位时间含核心提交的用例用它。
    commit_delay: Duration,
}

impl FakeLane {
    fn new(scripts: &[(&str, &[Step])]) -> Self {
        Self {
            prepare: Some(Ok(prepared(SandboxLevel::L2, vec![Missing::Cgroup]))),
            scripts: scripts
                .iter()
                .map(|(subject, steps)| (subject.to_string(), steps.iter().copied().collect()))
                .collect(),
            build_fail: HashMap::new(),
            redirect_known: true,
            capacity: 2,
            running: VecDeque::new(),
            commit_fail: None,
            real_unsupported: false,
            expand: false,
            duration_ms: 3,
            durations: HashMap::new(),
            sizes: HashMap::new(),
            calls: Vec::new(),
            on_next: None,
            commit_delay: Duration::ZERO,
        }
    }

    fn count(&self, wanted: &Call) -> usize {
        self.calls.iter().filter(|call| *call == wanted).count()
    }
}

fn outcome_for(
    step: Step,
    duration_ms: u64,
    kind: WorkerKind,
) -> (AttemptOutcome, u64, Option<MagicFamily>) {
    let (result, reason, children, redirect) = match step {
        Step::Ok(children) => (AttemptResult::Done, None, children, None),
        Step::Fail(reason) => (AttemptResult::Failed, Some(reason), 0, None),
        Step::Unsupported => (AttemptResult::Unsupported, None, 0, None),
        Step::Blocked => (AttemptResult::Blocked, None, 0, None),
        Step::Redirect(family) => (AttemptResult::Redirected, None, 0, Some(family)),
    };
    let mut outcome = AttemptOutcome::bare(result, reason);
    if !reason.is_some_and(Reason::is_run_level) {
        outcome.level = Some(LevelAssessment {
            level: SandboxLevel::L2,
            missing: vec![Missing::Cgroup],
        });
        // 种类：注入了大小的文档按它的种类记（耗时估算按种类取样本），其余是测试种类。
        outcome.worker_kind = Some(kind);
        outcome.worker_version = Some("0.1.0".into());
        outcome.duration_ms = Some(duration_ms);
        outcome.exit = Some(AttemptExit {
            kind: ExitKind::Exited,
            code: Some(0),
        });
        outcome.warnings = Some(DoneWarnings {
            truncated: 0,
            nul_removed: 1,
            external_refs: 0,
            hidden_content: 0,
        });
    }
    outcome.children = children;
    outcome.child_bytes = children * 10;
    (outcome, children, redirect)
}

impl Lane for FakeLane {
    type Job = (String, String);
    type Staged = u64;

    fn prepare(&mut self) -> Result<Prepared, RunAbort> {
        assert!(self.calls.is_empty(), "prepare 是第一个调用");
        self.calls.push(Call::Prepare);
        self.prepare.take().expect("prepare 只调用一次")
    }

    fn build(&mut self, task: &Claimed) -> Result<(String, String), Reason> {
        match self.build_fail.get(&task.subject_id) {
            Some(reason) => Err(*reason),
            None => Ok((task.task_id.clone(), task.subject_id.clone())),
        }
    }

    fn rebuild(
        &mut self,
        task: &Claimed,
        _family: MagicFamily,
    ) -> Option<Result<(String, String), Reason>> {
        self.redirect_known
            .then(|| Ok((task.task_id.clone(), task.subject_id.clone())))
    }

    fn budget(&self, _task_id: &str) -> TreeBudget {
        TreeBudget::ABSOLUTE
    }

    fn submit(&mut self, job: (String, String)) -> Result<(), (String, String)> {
        assert!(
            !self.calls.contains(&Call::Shutdown),
            "shutdown 之后不再调用"
        );
        if self.running.len() >= self.capacity {
            return Err(job);
        }
        self.calls.push(Call::Submit(job.1.clone()));
        self.running.push_back(job);
        Ok(())
    }

    fn next(&mut self) -> Option<LaneDone<u64>> {
        assert!(!self.running.is_empty(), "next 只在有进行中的任务时调用");
        self.calls.push(Call::Next);
        let (task_id, subject) = self.running.pop_front()?;
        if let Some(hook) = &mut self.on_next {
            hook(&subject);
        }
        let step = self
            .scripts
            .get_mut(&subject)
            .and_then(VecDeque::pop_front)
            .unwrap_or(Step::Ok(0));
        // 注入了大小的文档按它的种类记尝试记录（耗时估算按种类取样本），其余是测试种类。
        let kind = match self.sizes.get(&subject) {
            Some(meta) if meta.container => WorkerKind::Container,
            Some(_) => WorkerKind::Text,
            None => WorkerKind::Test(TestKind::new("test_echo").unwrap()),
        };
        let (outcome, staged, redirect_to) = outcome_for(
            step,
            self.durations
                .get(&subject)
                .copied()
                .unwrap_or(self.duration_ms),
            kind,
        );
        Some(LaneDone {
            task_id,
            outcome,
            staged,
            redirect_to,
            password_index: None,
            net_basis: Some(if subject.contains("filter") {
                NetBasis::Filter
            } else {
                NetBasis::Driver
            }),
        })
    }

    fn doc_meta(&self, _view: &crate::infra::db::Query<'_>, subject_id: &str) -> Option<DocMeta> {
        self.sizes.get(subject_id).copied()
    }

    fn commit(
        &mut self,
        tx: &mut crate::infra::db::Tx<'_>,
        claimed: &Claimed,
        _outcome: &AttemptOutcome,
        staged: u64,
    ) -> Result<Published, Reason> {
        self.calls.push(Call::Commit);
        if let Some(reason) = self.commit_fail.take() {
            return Err(reason);
        }
        std::thread::sleep(self.commit_delay);
        let mut published = Published {
            count: staged,
            enqueued: Vec::new(),
        };
        if !self.expand {
            return Ok(published);
        }
        for index in 0..staged {
            let subject = child_subject(&claimed.subject_id, index);
            jobs::enqueue_child(tx, claimed, &subject, 0).map_err(|_| Reason::Internal)?;
            if let Some(meta) = self.sizes.get(&subject).copied() {
                published.enqueued.push((subject, meta));
            }
        }
        Ok(published)
    }

    fn commit_blocked(
        &mut self,
        _tx: &mut crate::infra::db::Tx<'_>,
        _claimed: &Claimed,
        _outcome: &AttemptOutcome,
        _staged: u64,
        _password_index: Option<u32>,
    ) -> Result<Published, Reason> {
        Ok(Published::default())
    }

    fn commit_unsupported(
        &mut self,
        tx: &mut crate::infra::db::Tx<'_>,
        claimed: &Claimed,
        outcome: &AttemptOutcome,
        redirect_to: Option<MagicFamily>,
    ) -> Result<(), Reason> {
        self.calls.push(Call::CommitUnsupported);
        if self.real_unsupported
            && let Some(family) = redirect_to
        {
            super::commit_unsupported(tx, claimed, outcome, family, Some("docx"))
                .map_err(|error| super::store_reason(&error))?;
        }
        Ok(())
    }

    fn forget(&mut self, _task_id: &str) {}

    fn shutdown(&mut self) {
        assert!(!self.calls.contains(&Call::Shutdown), "shutdown 只调用一次");
        self.calls.push(Call::Shutdown);
    }
}

/// 假实现入队的子文件主体：`<容器主体>/child-<i>`。
fn child_subject(parent: &str, index: u64) -> String {
    format!("{parent}/child-{index}")
}

fn level_outcome(level: SandboxLevel, missing: Vec<Missing>) -> LevelOutcome {
    LevelOutcome {
        level,
        missing,
        degraded: false,
        below_minimum: false,
        net_basis: None,
        readback_consistent: true,
    }
}

fn prepared(level: SandboxLevel, missing: Vec<Missing>) -> Prepared {
    Prepared {
        expected: level_outcome(level, missing),
        workers: 2,
        exposed_volumes: Vec::new(),
        unchecked_roots: 0,
        volume_list_truncated: false,
        wer_registered: false,
    }
}

// ---------------------------------------------------------------------------------------------
// 环境
// ---------------------------------------------------------------------------------------------

static CONFIG: std::sync::LazyLock<SandboxConfig> =
    std::sync::LazyLock::new(SandboxConfig::default);

fn run_context(project: &TestProject) -> RunContext<'_> {
    let root: &Path = project.session.dir.as_path();
    RunContext {
        paths: ProductPaths {
            program_dir: root,
            runtime_dir: root,
            data_dir: root,
            key_dir: root,
        },
        project_dir: root,
        config: &CONFIG,
        ocr: Default::default(),
    }
}

fn request<'a>(project: &'a TestProject, fault: Option<Arc<ParseFault>>) -> ParseRequest<'a> {
    ParseRequest {
        trigger: Trigger::Manual,
        limit: None,
        batch_time: None,
        run: run_context(project),
        min_level_source: MinLevelSource::Default,
        state_probe: None,
        progress: None,
        prompts: Arc::new(crate::commands::NonInteractivePrompts::new(
            Default::default(),
        )),
        confirm_minutes: 0,
        fault,
    }
}

fn enqueue(session: &ProjectSession, subjects: &[&str]) {
    for subject in subjects {
        let created = write_tx(session, |tx| {
            jobs::enqueue_once(tx, JobKind::Parse, subject, 0)
        });
        assert!(created);
    }
}

/// （文档 ID，状态，尝试次数，error_class）。
fn states(session: &ProjectSession) -> Vec<(String, String, i64, Option<String>)> {
    session
        .db
        .read(|view| jobs::tasks_for_tests(view, jobs::JobKind::Parse))
        .unwrap()
        .into_iter()
        .map(|(subject, state, attempts, class, op)| {
            assert_eq!(op.is_some(), state == "running");
            (subject, state, attempts, class)
        })
        .collect()
}

fn state(
    subject: &str,
    state: &str,
    attempts: i64,
    class: Option<&str>,
) -> (String, String, i64, Option<String>) {
    (
        subject.into(),
        state.into(),
        attempts,
        class.map(str::to_string),
    )
}

/// 文档的尝试记录：（结果，原因）。
fn attempts(session: &ProjectSession, subject: &str) -> Vec<(Option<String>, Option<String>)> {
    session
        .db
        .read(|view| jobs::attempts_for_tests(view, subject))
        .unwrap()
        .into_iter()
        .map(|(_, result, reason, _)| (result, reason))
        .collect()
}

fn ended(result: &str, reason: Option<&str>) -> (Option<String>, Option<String>) {
    (Some(result.into()), reason.map(str::to_string))
}

/// 项目链上 `parse` 事件的（结果，detail）。
fn parse_events(session: &ProjectSession) -> Vec<(String, Value)> {
    list_events(&session.db)
        .expect("事件")
        .into_iter()
        .filter(|event| event.action == "parse")
        .map(|event| (event.outcome, event.detail.unwrap_or(Value::Null)))
        .collect()
}

/// detail 只含常量键（小写字母、数字、下划线）与布尔、整数、合规的枚举值与 ID；不含文档 ID（资料的标识）与路径。
fn assert_detail_is_clean(detail: &Value, forbidden: &[&str]) {
    let object = detail.as_object().expect("detail 是对象");
    for (key, value) in object {
        assert!(
            key.bytes()
                .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_')),
            "键 {key}"
        );
        match value {
            Value::Bool(_) | Value::Number(_) => {}
            Value::String(text) => {
                assert!(
                    text.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')),
                    "{key} = {text}"
                );
                assert!(
                    !forbidden.iter().any(|word| text.contains(word)),
                    "{key} = {text}"
                );
            }
            other => panic!("{key} 不是标量：{other}"),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 运行序列
// ---------------------------------------------------------------------------------------------

/// 完整的一轮：成功、带子文件、重试后成功、不可重试的失败、重试两次后失败、unsupported、blocked、改派后成功、二次改派、目标未登记、
/// 打开输入失败；尝试记录带等级（SBX-004），失败的原因可重试且有记录（SBX-005），审计 begin / done 配对（LOG-003）。
#[test]
fn sbx_005_a_full_round_settles_every_outcome_and_pairs_the_audit_events() {
    let project = TestProject::new();
    let session = &project.session;
    let subjects = [
        "a_ok",
        "b_children",
        "c_crash_then_ok",
        "d_timeout",
        "e_crash_twice",
        "f_unsupported",
        "g_blocked",
        "h_redirect_ok",
        "i_redirect_twice",
        "j_open_fails",
        "k_filter",
    ];
    enqueue(session, &subjects);
    let mut lane = FakeLane::new(&[
        ("b_children", &[Step::Ok(3)]),
        (
            "c_crash_then_ok",
            &[Step::Fail(Reason::Crashed), Step::Ok(0)],
        ),
        ("d_timeout", &[Step::Fail(Reason::Timeout)]),
        (
            "e_crash_twice",
            &[Step::Fail(Reason::Crashed), Step::Fail(Reason::Crashed)],
        ),
        ("f_unsupported", &[Step::Unsupported]),
        ("g_blocked", &[Step::Blocked]),
        (
            "h_redirect_ok",
            &[Step::Redirect(MagicFamily::Zip), Step::Ok(0)],
        ),
        (
            "i_redirect_twice",
            &[
                Step::Redirect(MagicFamily::Zip),
                Step::Redirect(MagicFamily::Pdf),
            ],
        ),
    ]);
    lane.build_fail
        .insert("j_open_fails".into(), Reason::Integrity);
    let outcome = super::run::execute(session, &request(&project, None), &mut lane).expect("运行");

    assert_eq!(
        states(session),
        [
            state("a_ok", "done", 1, None),
            state("b_children", "done", 1, None),
            state("c_crash_then_ok", "done", 2, None),
            state("d_timeout", "failed", 1, Some("timeout")),
            state("e_crash_twice", "failed", 2, Some("crashed")),
            state("f_unsupported", "unsupported", 1, None),
            state("g_blocked", "blocked", 1, None),
            state("h_redirect_ok", "done", 1, None),
            state("i_redirect_twice", "unsupported", 1, None),
            state("j_open_fails", "failed", 1, Some("integrity")),
            state("k_filter", "done", 1, None),
        ]
    );
    assert_eq!(
        attempts(session, "c_crash_then_ok"),
        [ended("failed", Some("crashed")), ended("done", None)]
    );
    assert_eq!(
        attempts(session, "h_redirect_ok"),
        [ended("redirected", None), ended("done", None)]
    );
    assert_eq!(
        attempts(session, "i_redirect_twice"),
        [ended("redirected", None), ended("unsupported", None)]
    );

    // 调用约定：prepare 第一、shutdown 最后各一次；每个提交为 done 的结果发布一次（没有子文件的暂存为空，也走发布）。
    assert_eq!(lane.calls.first(), Some(&Call::Prepare));
    assert_eq!(lane.calls.last(), Some(&Call::Shutdown));
    assert_eq!(lane.count(&Call::Shutdown), 1);
    assert_eq!(lane.count(&Call::Commit), 5);
    // 重试排在全部其他任务之后：两个崩溃的任务的第二次提交在 k_filter 的第一次提交之后。
    let position = |wanted: &str, nth: usize| {
        lane.calls
            .iter()
            .enumerate()
            .filter(|(_, call)| **call == Call::Submit(wanted.into()))
            .nth(nth)
            .map(|(index, _)| index)
            .expect("提交过")
    };
    assert!(position("c_crash_then_ok", 1) > position("k_filter", 0));
    assert!(position("e_crash_twice", 1) > position("k_filter", 0));

    // 结果数据（第 14.6 节）。
    assert_eq!(outcome.counts.taken, 11);
    assert_eq!(outcome.counts.done, 5);
    assert_eq!(outcome.counts.failed, 3);
    assert_eq!(outcome.counts.retried, 2);
    assert_eq!(outcome.counts.redirected, 2);
    assert_eq!(outcome.sandbox_level, SandboxLevel::L2);
    assert_eq!(outcome.missing, [Missing::Cgroup]);
    assert_eq!(outcome.net_basis, Some(NetBasis::Filter), "取最弱的");
    assert!(!outcome.limit_reached);

    // 审计：begin 与 done 两条，detail 只有常量键、枚举与有界整数，不含文档 ID。
    let events = parse_events(session);
    assert_eq!(events.len(), 2, "{events:?}");
    let (begin, done) = (&events[0], &events[1]);
    assert_eq!((begin.0.as_str(), done.0.as_str()), ("success", "success"));
    assert_eq!(begin.1["phase"], "begin");
    assert_eq!(begin.1["trigger"], "manual");
    assert_eq!(begin.1["min_level"], "l1");
    assert_eq!(begin.1["min_level_source"], "default");
    assert_eq!(begin.1["expected_level"], "l2");
    assert_eq!(begin.1["missing_cgroup"], true);
    assert_eq!(done.1["phase"], "done");
    assert_eq!(done.1["op_id"], begin.1["op_id"]);
    assert_eq!(done.1["op_id"], outcome.op_id.as_str());
    for (key, value) in [
        ("taken", 11),
        ("done", 5),
        ("failed", 3),
        ("retried", 2),
        ("redirected", 2),
        ("unsupported", 2),
        ("blocked", 1),
        ("reason_crashed", 3),
        ("reason_timeout", 1),
        ("reason_integrity", 1),
        ("exposed_volumes", 0),
    ] {
        assert_eq!(done.1[key], value, "{key}：{}", done.1);
    }
    assert_eq!(done.1["sandbox_level"], "l2");
    assert_eq!(done.1["below_l2"], false);
    assert_eq!(done.1["net_basis"], "filter");
    assert_eq!(done.1["degraded"], outcome.degraded);
    for (_, detail) in &events {
        assert_detail_is_clean(detail, &subjects);
    }
}

/// `prepare` 中止（等级不够、位置在挡不住的卷上）：不取任何任务，记 begin 与 failed，failed 带最低等级与预计等级；
/// `location_unprotected` 另带四个位置标志，不带路径（SBX-007、LOG-003、LOG-004）。
#[test]
fn sbx_007_a_prepare_abort_takes_no_task_and_records_a_failure() {
    let project = TestProject::new();
    let session = &project.session;
    enqueue(session, &["a_waiting"]);
    let secret_dir = project.session.dir.join("密钥目录");
    for (reason, cause, unprotected) in [
        (
            Reason::SandboxUnavailable,
            AbortCause::BelowMinimum,
            Vec::new(),
        ),
        (
            Reason::LocationUnprotected,
            AbortCause::LocationUnprotected,
            vec![UnprotectedLocation {
                location: ProductLocation::Key,
                path: secret_dir.clone(),
                volume_root: "E:\\".into(),
                file_system: Some("FAT32".into()),
            }],
        ),
    ] {
        let mut lane = FakeLane::new(&[]);
        lane.prepare = Some(Err(RunAbort {
            reason,
            cause,
            expected: Some(level_outcome(SandboxLevel::L0, vec![Missing::N])),
            unprotected,
        }));
        let error =
            super::run::execute(session, &request(&project, None), &mut lane).expect_err("中止");
        assert!(matches!(&error, ParseError::Unavailable { abort } if abort.reason == reason));
        assert_eq!(error.class(), jobs::reason_class(reason));
        assert_eq!(lane.calls, [Call::Prepare, Call::Shutdown]);
        assert_eq!(states(session), [state("a_waiting", "queued", 0, None)]);
        assert!(attempts(session, "a_waiting").is_empty());
        let events = parse_events(session);
        let (begin, failed) = (&events[events.len() - 2], &events[events.len() - 1]);
        assert_eq!(begin.1["phase"], "begin");
        assert_eq!(begin.1["expected_level"], "l0");
        assert_eq!(failed.0, "failure");
        assert_eq!(failed.1["error_class"], jobs::reason_class(reason));
        assert_eq!(failed.1["min_level"], "l1");
        assert_eq!(failed.1["sandbox_level"], "l0");
        assert_eq!(failed.1["missing_n"], true);
        if reason == Reason::LocationUnprotected {
            assert_eq!(failed.1["loc_key"], true);
            assert_eq!(failed.1["loc_data"], false);
        } else {
            assert!(failed.1.get("loc_key").is_none());
        }
        assert_detail_is_clean(&failed.1, &["密钥", "FAT32", "E:"]);
        assert!(!failed.1.to_string().contains("FAT32"));
    }
}

/// 运行中途 worker 起不来（运行级原因）：该任务不算尝试、回到队列；不再取新任务，进行中的照常完成，然后以该原因中止（第 14.2 节末条）。
#[test]
fn sbx_005_a_run_level_failure_mid_run_releases_the_task_and_stops_taking_new_ones() {
    let project = TestProject::new();
    let session = &project.session;
    enqueue(session, &["a_ok", "b_no_worker", "c_inflight", "d_claimed"]);
    let mut lane = FakeLane::new(&[("b_no_worker", &[Step::Fail(Reason::WorkerUnavailable)])]);
    let error =
        super::run::execute(session, &request(&project, None), &mut lane).expect_err("中止");
    let ParseError::Stopped { reason, partial } = &error else {
        panic!("{error:?}");
    };
    assert_eq!(*reason, Reason::WorkerUnavailable);
    // 并发数 2：a、b 先派出；a 结束后 c 派出、d 已认领未派出；b 报运行级原因时 c 仍在进行（照常完成），d 放回队列。
    assert_eq!(partial.counts.done, 2);
    assert_eq!(
        states(session),
        [
            state("a_ok", "done", 1, None),
            state("b_no_worker", "queued", 0, None),
            state("c_inflight", "done", 1, None),
            state("d_claimed", "queued", 0, None),
        ]
    );
    assert!(
        attempts(session, "b_no_worker").is_empty(),
        "运行级原因不记尝试"
    );
    assert!(
        attempts(session, "d_claimed").is_empty(),
        "已认领未派出的任务放回队列"
    );
    assert_eq!(lane.count(&Call::Submit("d_claimed".into())), 0);
    assert_eq!(lane.calls.last(), Some(&Call::Shutdown));
    let events = parse_events(session);
    assert_eq!(events.len(), 2);
    assert_eq!(events[1].0, "failure");
    assert_eq!(events[1].1["error_class"], "worker_unavailable");
    assert_eq!(events[1].1["done"], 2);
}

/// 进程在运行中途被杀（第 14.4 节）：重开项目后，在途任务回到 queued、尝试记 interrupted，补记的失败事件带计数（NFR-005）。
#[test]
fn nfr_005_a_consumer_killed_mid_run_leaves_tasks_for_startup_recovery() {
    let project = TestProject::new();
    let session = &project.session;
    enqueue(session, &["a_first", "b_inflight", "c_waiting"]);
    let mut fault = ParseFault::new();
    fault.crash_after = Some(1);
    let mut lane = FakeLane::new(&[]);
    let error = super::run::execute(
        session,
        &request(&project, Some(Arc::new(fault))),
        &mut lane,
    )
    .expect_err("模拟崩溃");
    assert!(matches!(error, ParseError::Crashed));
    // 崩溃时（并发数 2）：a 已提交；b 已派出未取回；c 已认领、等空位。b、c 都还是 running。
    assert_eq!(parse_events(session).len(), 1, "只有 begin");
    assert_eq!(states(session)[1].1, "running");
    assert_eq!(states(session)[2].1, "running");

    let reopened = project.open_session();
    assert_eq!(
        states(&reopened),
        [
            state("a_first", "done", 1, None),
            state("b_inflight", "queued", 0, None),
            state("c_waiting", "queued", 0, None),
        ]
    );
    for subject in ["b_inflight", "c_waiting"] {
        assert_eq!(
            attempts(&reopened, subject),
            [ended("interrupted", Some("interrupted"))]
        );
    }
    let events = parse_events(&reopened);
    assert_eq!(events.len(), 2);
    assert_eq!(events[1].0, "failure");
    assert_eq!(events[1].1["error_class"], "interrupted");
    assert_eq!(events[1].1["taken"], 3);
    assert_eq!(events[1].1["done"], 1);
    assert_eq!(events[1].1["reason_interrupted"], 2);
    assert_detail_is_clean(&events[1].1, &["a_first", "b_inflight"]);
}

/// 数据库忙到期限：shutdown，在途任务回到队列，以 `db_busy` 中止（第 12.7 节末条）。
#[test]
fn nfr_005_a_database_busy_past_the_deadline_aborts_and_requeues_inflight_tasks() {
    let project = TestProject::new();
    let session = &project.session;
    enqueue(session, &["a_first", "b_second", "c_third"]);
    let mut fault = ParseFault::new();
    // 第 1、2 个写事务认领 a、b；之后的提交一律忙。
    fault.busy_from = Some(3);
    fault.busy = Some(BusyPolicy {
        deadline: Duration::from_millis(50),
        start_ms: 5,
        cap_ms: 10,
    });
    let mut lane = FakeLane::new(&[]);
    let error = super::run::execute(
        session,
        &request(&project, Some(Arc::new(fault))),
        &mut lane,
    )
    .expect_err("忙");
    assert!(matches!(error, ParseError::Busy));
    assert_eq!(error.class(), "db_busy");
    assert_eq!(lane.calls.last(), Some(&Call::Shutdown));
    assert_eq!(
        states(session),
        [
            state("a_first", "queued", 0, None),
            state("b_second", "queued", 0, None),
            state("c_third", "queued", 0, None),
        ]
    );
    assert_eq!(
        attempts(session, "a_first"),
        [ended("interrupted", Some("interrupted"))]
    );
    let events = parse_events(session);
    assert_eq!(events.len(), 2);
    assert_eq!(events[1].1["error_class"], "db_busy");
}

/// 提交时发布子文件失败（磁盘满）：放弃这次结果，本次尝试以 insufficient_space 结束并重试（第 12.4 节）。
#[test]
fn sbx_005_a_commit_failure_abandons_the_result_and_retries() {
    let project = TestProject::new();
    let session = &project.session;
    enqueue(session, &["a_children"]);
    let mut lane = FakeLane::new(&[("a_children", &[Step::Ok(2), Step::Ok(2)])]);
    lane.commit_fail = Some(Reason::InsufficientSpace);
    super::run::execute(session, &request(&project, None), &mut lane).expect("运行");
    assert_eq!(states(session), [state("a_children", "done", 2, None)]);
    assert_eq!(
        attempts(session, "a_children"),
        [
            ended("failed", Some("insufficient_space")),
            ended("done", None)
        ]
    );
    assert_eq!(lane.count(&Call::Commit), 2);
}

/// 数量限制：只认领给定个数的任务，其余留在队列；改派与 broker 没有空位时的交还照常（Busy）。
#[test]
fn sbx_005_the_limit_caps_new_tasks_and_busy_jobs_are_resubmitted() {
    let project = TestProject::new();
    let session = &project.session;
    enqueue(session, &["a", "b", "c", "d"]);
    let mut lane = FakeLane::new(&[]);
    lane.capacity = 1;
    let mut req = request(&project, None);
    req.limit = Some(3);
    let outcome = super::run::execute(session, &req, &mut lane).expect("运行");
    assert!(outcome.limit_reached);
    assert_eq!(outcome.counts.taken, 3);
    assert_eq!(
        states(session),
        [
            state("a", "done", 1, None),
            state("b", "done", 1, None),
            state("c", "done", 1, None),
            state("d", "queued", 0, None),
        ]
    );
    let events = parse_events(session);
    assert_eq!(events[1].1["taken"], 3);
}

/// 另一个消费运行存活时冲突：不取任务，shutdown，`begin_op` 记 op_conflict。
#[test]
fn sbx_005_a_second_consumer_conflicts_without_taking_tasks() {
    let project = TestProject::new();
    let session = &project.session;
    enqueue(session, &["a"]);
    let live = session
        .db
        .begin_op(
            crate::infra::db::OpSpec::new(
                clairmap_contracts::audit::AuditAction::Parse,
                session.via,
            )
            .target(session.id.clone())
            .exclusive(),
        )
        .expect("先到的运行");
    let other = project.open_session();
    let mut lane = FakeLane::new(&[]);
    let error = super::run::execute(&other, &request(&project, None), &mut lane).expect_err("冲突");
    assert!(matches!(error, ParseError::Conflict));
    assert_eq!(lane.calls, [Call::Prepare, Call::Shutdown]);
    assert_eq!(states(session), [state("a", "queued", 0, None)]);
    live.finish(crate::infra::db::AuditDetail::new())
        .expect("收尾");
}

// ---------------------------------------------------------------------------------------------
// 数量限制与进度（D55 第 2、7 点）
// ---------------------------------------------------------------------------------------------

/// 数量限制只管新任务：达到限制之后，本次运行里待重试的任务照常取回（重试不另算）；队列里确实还有任务时才报 `limit_reached`。
#[test]
fn sbx_005_retries_do_not_count_against_the_limit_and_limit_reached_needs_a_leftover() {
    let project = TestProject::new();
    let session = &project.session;
    enqueue(session, &["a_crash_then_ok", "b_waiting"]);
    let mut lane = FakeLane::new(&[(
        "a_crash_then_ok",
        &[Step::Fail(Reason::Crashed), Step::Ok(0)],
    )]);
    let mut req = request(&project, None);
    req.limit = Some(1);
    let outcome = super::run::execute(session, &req, &mut lane).expect("运行");
    assert!(outcome.limit_reached, "b 还在队列里");
    assert_eq!(outcome.counts.taken, 1);
    assert_eq!(outcome.counts.done, 1);
    assert_eq!(outcome.counts.retried, 1);
    assert_eq!(
        states(session),
        [
            state("a_crash_then_ok", "done", 2, None),
            state("b_waiting", "queued", 0, None),
        ]
    );
    assert_eq!(lane.count(&Call::Submit("a_crash_then_ok".into())), 2);
    assert_eq!(lane.count(&Call::Submit("b_waiting".into())), 0);
    // 审计的 done 事件照常记这次运行（重试计 1）。
    let events = parse_events(session);
    assert_eq!(events.len(), 2);
    assert_eq!(events[1].1["taken"], 1);
    assert_eq!(events[1].1["retried"], 1);
}

/// 恰好处理完队列里的全部任务：数目到了 `--limit`，但队列已空，不报 `limit_reached`（不必“再运行一次继续”）。
#[test]
fn sbx_005_limit_reached_is_false_when_the_queue_is_exactly_drained() {
    let project = TestProject::new();
    let session = &project.session;
    enqueue(session, &["a", "b"]);
    let mut lane = FakeLane::new(&[]);
    let mut req = request(&project, None);
    req.limit = Some(2);
    let outcome = super::run::execute(session, &req, &mut lane).expect("运行");
    assert!(!outcome.limit_reached);
    assert_eq!(outcome.counts.taken, 2);
    let events = parse_events(session);
    assert_eq!(events[1].1["taken"], 2);
}

/// 进度事件（D55 第 7 点）：每个任务结束后一次，`total` 是已知总数（开始时队列里的任务数；重试、放回的任务不重复算，
/// 展开入队的子文件累加上去，D68 第 6 点），`completed` 递增；没有回调时不查队列。
#[test]
fn mcp_007_progress_events_count_completed_tasks_over_the_initial_queue_length() {
    let project = TestProject::new();
    let session = &project.session;
    enqueue(session, &["a", "b", "c"]);
    let seen = std::sync::Mutex::new(Vec::new());
    let progress = |event: super::ParseProgress| seen.lock().unwrap().push(event);
    let mut req = request(&project, None);
    req.progress = Some(&progress);
    let mut lane = FakeLane::new(&[("b", &[Step::Fail(Reason::Crashed), Step::Ok(0)])]);
    super::run::execute(session, &req, &mut lane).expect("运行");
    let seen = seen.into_inner().unwrap();
    assert_eq!(
        seen.iter().map(|event| event.completed).collect::<Vec<_>>(),
        [1, 2, 3, 4],
        "重试结束的任务也各报一次"
    );
    assert!(
        seen.iter()
            .all(|event| event.taken <= 3 && event.total == 3)
    );
}

// ---------------------------------------------------------------------------------------------
// 重新入队（规范第 12.8 节；D51 第 6 点、D55 第 2、4 点）
// ---------------------------------------------------------------------------------------------

/// `doc reparse` 的代次加一：最新一代在排队或运行时不新建；已结束（done、failed、unsupported、blocked）时新建下一代；
/// 文档没有任何任务时入队第 0 代。
#[test]
fn prs_008_reparse_enqueues_the_next_generation_only_once_the_latest_task_has_settled() {
    let project = TestProject::new();
    let session = &project.session;
    let reparse = |session: &ProjectSession, subject: &str| {
        write_tx(session, |tx| super::requeue_document(tx, subject))
    };
    // 没有任务：第 0 代。
    assert_eq!(reparse(session, "fresh"), Some(0));
    assert_eq!(states(session), [state("fresh", "queued", 0, None)]);
    // 最新一代仍在排队：不新建。
    assert_eq!(reparse(session, "fresh"), None);
    assert_eq!(states(session).len(), 1);

    enqueue(
        session,
        &[
            "a_done",
            "b_failed",
            "c_unsupported",
            "d_blocked",
            "e_running",
        ],
    );
    // e_running：另一个消费运行认领着它（任务表里是 `running`，没有存活的操作也没关系：消费运行只认领 `queued` 的任务）。
    write_tx(session, |tx| {
        jobs::claim(
            tx,
            &jobs::latest_task(&tx.query_view(), "e_running")
                .unwrap()
                .unwrap()
                .task_id,
            "another-run",
        )
    });
    let mut lane = FakeLane::new(&[
        ("b_failed", &[Step::Fail(Reason::Timeout)]),
        ("c_unsupported", &[Step::Unsupported]),
        ("d_blocked", &[Step::Blocked]),
    ]);
    lane.capacity = 4;
    let mut req = request(&project, None);
    req.limit = Some(5);
    super::run::execute(session, &req, &mut lane).expect("运行");
    assert_eq!(
        states(session),
        [
            state("a_done", "done", 1, None),
            state("b_failed", "failed", 1, Some("timeout")),
            state("c_unsupported", "unsupported", 1, None),
            state("d_blocked", "blocked", 1, None),
            state("e_running", "running", 0, None),
            state("fresh", "done", 1, None),
        ]
    );
    // 已结束的各代：新建下一代；仍在运行的：不新建。
    for (subject, generation) in [
        ("a_done", 1),
        ("b_failed", 1),
        ("c_unsupported", 1),
        ("d_blocked", 1),
    ] {
        assert_eq!(reparse(session, subject), Some(generation), "{subject}");
    }
    assert_eq!(reparse(session, "e_running"), None);
    let generation_of = |subject: &str| {
        session
            .db
            .read(|view| jobs::latest_task(view, subject))
            .unwrap()
            .unwrap()
            .generation
    };
    for subject in ["a_done", "b_failed", "c_unsupported", "d_blocked"] {
        assert_eq!(generation_of(subject), 1, "{subject}");
    }
    assert_eq!(generation_of("e_running"), 0);
    // 再来一次：刚入队的那一代还在排队，不新建。
    assert_eq!(reparse(session, "a_done"), None);
    // 旧一代的任务行保留（done 行留着；旧代次的尝试记录是处理链的一部分）。
    assert_eq!(
        session
            .db
            .read(|view| jobs::tasks_for_tests(view, jobs::JobKind::Parse))
            .unwrap()
            .len(),
        10
    );
}

/// `unsupported` 的自动重排（D51 第 6 点）：识别出的族有了种类时，该族最新一代是 `unsupported` 的文档各以代次加一重新入队；
/// 族还没有种类时什么都不做；最新一代已是别的结果（被重新解析过）的不动；`limit` 限制个数。用注入的“有没有种类”验证。
#[test]
fn prs_008_unsupported_documents_are_requeued_once_their_family_has_a_kind() {
    let project = TestProject::new();
    let session = &project.session;
    enqueue(session, &["x_docx", "y_docx", "z_text"]);
    let mut lane = FakeLane::new(&[
        ("x_docx", &[Step::Redirect(MagicFamily::Zip)]),
        ("y_docx", &[Step::Redirect(MagicFamily::Zip)]),
    ]);
    lane.redirect_known = false;
    lane.real_unsupported = true;
    super::run::execute(session, &request(&project, None), &mut lane).expect("运行");
    assert_eq!(
        states(session),
        [
            state("x_docx", "unsupported", 1, None),
            state("y_docx", "unsupported", 1, None),
            state("z_text", "done", 1, None),
        ]
    );
    assert_eq!(lane.count(&Call::CommitUnsupported), 2);
    let rows = |session: &ProjectSession| {
        write_tx(session, |tx| {
            super::store::unsupported_with_family(&tx.query_view(), "zip", 100)
        })
    };
    let rows = rows(session);
    assert_eq!(rows.len(), 2, "两行没有块的 unsupported 结果行");
    assert_eq!(rows[0].1, 0);

    let requeue = |session: &ProjectSession, limit: u64, has_kind: fn(MagicFamily) -> bool| {
        write_tx(session, |tx| {
            super::requeue_unsupported_where(tx, MagicFamily::Zip, limit, has_kind, |_, _| Ok(true))
        })
    };
    // 族还没有种类：什么都不做。
    assert_eq!(requeue(session, u64::MAX, |_| false), 0);
    assert_eq!(
        requeue(session, u64::MAX, |family| family == MagicFamily::Pdf),
        0
    );
    assert_eq!(
        states(session),
        [
            state("x_docx", "unsupported", 1, None),
            state("y_docx", "unsupported", 1, None),
            state("z_text", "done", 1, None),
        ]
    );
    // 有了种类：各以代次加一重新入队；`limit` 限制个数。
    assert_eq!(requeue(session, 1, |_, _| Ok(true)), 1);
    assert_eq!(
        session
            .db
            .read(|view| jobs::latest_task(view, "x_docx"))
            .unwrap()
            .unwrap()
            .generation,
        1
    );
    assert_eq!(
        session
            .db
            .read(|view| jobs::latest_task(view, "y_docx"))
            .unwrap()
            .unwrap()
            .generation,
        0
    );
    // 幂等：x 刚入队的那一代还在排队，它的最新一代已不是 unsupported 行那一代，不再重排；只剩 y 一个。
    assert_eq!(
        requeue(session, u64::MAX, |_, _| Ok(true)),
        1,
        "只剩 y 一个"
    );
    assert_eq!(requeue(session, u64::MAX, |_, _| Ok(true)), 0, "都重排过了");
    assert_eq!(
        states(session),
        [
            state("x_docx", "unsupported", 1, None),
            state("x_docx", "queued", 0, None),
            state("y_docx", "unsupported", 1, None),
            state("y_docx", "queued", 0, None),
            state("z_text", "done", 1, None),
        ]
    );

    // 消费新一代：x 仍失败（failed），y 成功（done，旧一代的 unsupported 行让位被删）。两者的最新一代都不是 unsupported 行，
    // 不再自动重排；x 失败的那一代留给 `parse run --retry-failed`。
    let mut lane = FakeLane::new(&[("x_docx", &[Step::Fail(Reason::Timeout)])]);
    super::run::execute(session, &request(&project, None), &mut lane).expect("运行");
    assert_eq!(
        states(session),
        [
            state("x_docx", "unsupported", 1, None),
            state("x_docx", "failed", 1, Some("timeout")),
            state("y_docx", "unsupported", 1, None),
            state("y_docx", "done", 1, None),
            state("z_text", "done", 1, None),
        ]
    );
    assert_eq!(requeue(session, u64::MAX, |_, _| Ok(true)), 0);
    assert_eq!(
        requeue(session, 0, |_, _| Ok(true)),
        0,
        "limit 为 0：一个也不动"
    );

    // 切片 5 起容器类的族登记了 `container` 种类，`parse run` 开始前的自动重排可能做事；这里两个文档的最新一代都不是
    // unsupported 行那一代，所以什么都不做。
    assert!(super::unsupported_requeue_possible());
    assert_eq!(
        write_tx(session, |tx| super::requeue_all_unsupported(
            tx,
            u64::MAX,
            |_| true
        )),
        0
    );
    // 经公开入口（按登记的种类判断）同样什么都不做。
    assert_eq!(
        write_tx(session, |tx| super::requeue_unsupported(
            tx,
            MagicFamily::Zip,
            u64::MAX,
            |_| true
        )),
        0
    );
}

/// 切片 7（ADR-0038 D87 第 2 点）：此前因“PDF 还没有种类”记 `unsupported` 的文档，在 `pdf` 种类登记之后经公开入口
/// （按核心登记的种类判断，不注入）自动重新入队，代次加一；再调用一次不再重复入队。
#[test]
fn prs_008_unsupported_pdfs_are_requeued_now_that_the_pdf_kind_exists() {
    let project = TestProject::new();
    let session = &project.session;
    enqueue(session, &["p_pdf", "r_rtf"]);
    let mut lane = FakeLane::new(&[
        ("p_pdf", &[Step::Redirect(MagicFamily::Pdf)]),
        ("r_rtf", &[Step::Redirect(MagicFamily::Rtf)]),
    ]);
    lane.redirect_known = false;
    lane.real_unsupported = true;
    super::run::execute(session, &request(&project, None), &mut lane).expect("运行");
    assert_eq!(
        states(session),
        [
            state("p_pdf", "unsupported", 1, None),
            state("r_rtf", "unsupported", 1, None),
        ]
    );
    assert!(super::unsupported_requeue_possible());
    assert_eq!(
        write_tx(session, |tx| super::requeue_unsupported(
            tx,
            MagicFamily::Pdf,
            u64::MAX,
            |_| true
        )),
        1
    );
    // RTF 仍没有种类：不动；PDF 已经重新排上，不再重复入队。
    assert_eq!(
        write_tx(session, |tx| super::requeue_all_unsupported(
            tx,
            u64::MAX,
            |_| true
        )),
        0
    );
    let latest = |subject: &str| {
        session
            .db
            .read(|view| jobs::latest_task(view, subject))
            .unwrap()
            .unwrap()
    };
    assert_eq!(latest("p_pdf").generation, 1);
    assert_eq!(latest("r_rtf").generation, 0);
}

// ---------------------------------------------------------------------------------------------
// 输入查询（D54 第 7 点、D52 第 9 点）
// ---------------------------------------------------------------------------------------------

/// `SessionInputs`：扩展名取最早一条出处的文件名（规范化为小写）、种类按扩展名分派（文本类是 `text`、非容器；容器类的
/// 扩展名直接派给 `container`，切片 5 起）；随手记的 `format_hint` 固定给 `md`（D52 第 9 点）；文档不存在为 `None`；
/// 族 → 种类与核心的分派表一致。
#[test]
fn prs_002_session_inputs_take_the_extension_from_the_first_provenance_and_give_notes_md() {
    let project = TestProject::new();
    let session = &project.session;
    let root = project.env.root().join("资料");
    std::fs::create_dir_all(&root).expect("建目录");
    std::fs::write(root.join("报告.TXT"), "正文").expect("写文件");
    let request = crate::modules::ingest::ImportRequest::new(
        clairmap_contracts::ingest::ImportParams {
            paths: vec![root.display().to_string()],
            ..Default::default()
        },
        clairmap_contracts::config::ImportConfig::default(),
    );
    let imported = crate::modules::ingest::run_import(session, &request, &|_| {}).expect("导入");
    let document_id = imported.report.items[0]
        .document_id
        .clone()
        .expect("导入的文件有文档");
    let inputs = super::SessionInputs::new(&session.db);
    let spec = inputs
        .spec_of(&document_id)
        .expect("查得到")
        .expect("有输入");
    assert_eq!(spec.format_hint.as_deref(), Some("txt"));
    assert_eq!(spec.worker_kind, WorkerKind::Text);
    assert!(!spec.container, "text 不是容器类");
    assert_eq!(spec.plain_len, "正文".len() as u64);
    assert_eq!(
        inputs.input(&document_id).unwrap().unwrap().format_hint,
        Some("txt".into())
    );

    // 随手记：没有文件名，`format_hint` 固定给 `md`。
    let note = crate::modules::note::add_note(
        session,
        "笔记正文",
        &crate::modules::note::NoteOptions::default(),
    )
    .expect("记笔记");
    let spec = inputs
        .spec_of(&note.document_id)
        .expect("查得到")
        .expect("有输入");
    assert_eq!(spec.format_hint.as_deref(), Some("md"));
    assert_eq!(spec.worker_kind, WorkerKind::Text);
    assert_eq!(spec.plain_len, "笔记正文".len() as u64);

    // 容器类的扩展名（切片 5，D60 第 4 点）：直接派给 `container`，省一次改派启动。
    let root2 = project.env.root().join("资料2");
    std::fs::create_dir_all(&root2).expect("建目录");
    std::fs::write(root2.join("样本.docx"), "x").expect("写文件");
    let request = crate::modules::ingest::ImportRequest::new(
        clairmap_contracts::ingest::ImportParams {
            paths: vec![root2.display().to_string()],
            ..Default::default()
        },
        clairmap_contracts::config::ImportConfig::default(),
    );
    let imported = crate::modules::ingest::run_import(session, &request, &|_| {}).expect("导入");
    let docx = imported.report.items[0]
        .document_id
        .clone()
        .expect("导入的文件有文档");
    let spec = inputs.spec_of(&docx).expect("查得到").expect("有输入");
    assert_eq!(spec.format_hint.as_deref(), Some("docx"));
    assert_eq!(spec.worker_kind, WorkerKind::Container);
    assert!(spec.container, "docx 是容器类");

    // 文档不存在为 `None`；族 → 种类与核心的分派表一致：容器类的族登记了 `container`，PDF 登记了 `pdf`（切片 7），
    // RTF 这类族还没有。
    assert!(inputs.input("doc_missing").unwrap().is_none());
    for family in super::ALL_FAMILIES {
        assert_eq!(
            inputs.kind_for(*family),
            super::kinds::kind_for_family(*family),
            "{family:?}"
        );
    }
    assert_eq!(
        inputs.kind_for(MagicFamily::Zip),
        Some((WorkerKind::Container, true))
    );
    assert_eq!(
        inputs.kind_for(MagicFamily::Pdf),
        Some((WorkerKind::Pdf, true))
    );
    assert_eq!(inputs.kind_for(MagicFamily::Rtf), None);
}

// ---------------------------------------------------------------------------------------------
// 真的 DispatcherLane + 假的 Dispatcher
// ---------------------------------------------------------------------------------------------

struct FakeDispatcher {
    prepare: Option<Result<Prepared, RunAbort>>,
    calls: Vec<&'static str>,
}

impl<'v> Dispatcher<'v> for FakeDispatcher {
    fn prepare(&mut self, run: &RunContext<'_>) -> Result<Prepared, RunAbort> {
        assert_eq!(run.config.min_level, SandboxLevel::L1);
        self.calls.push("prepare");
        self.prepare.take().expect("一次")
    }

    fn submit(&mut self, job: Dispatch<'v>) -> Result<(), Busy<'v>> {
        self.calls.push("submit");
        Err(Busy(Box::new(job)))
    }

    fn next(&mut self) -> Option<Completion<'v>> {
        self.calls.push("next");
        None
    }

    fn shutdown(&mut self) {
        self.calls.push("shutdown");
    }
}

struct FakeInputs;

impl Inputs for FakeInputs {
    fn input_in(
        &self,
        _view: &crate::infra::db::Query<'_>,
        subject_id: &str,
    ) -> Result<Option<InputSpec>, Reason> {
        self.input(subject_id)
    }

    fn input(&self, subject_id: &str) -> Result<Option<InputSpec>, Reason> {
        if subject_id == "missing" {
            return Ok(None);
        }
        Ok(Some(InputSpec {
            object_id: ObjectId([7; 32]),
            plain_len: 10,
            sha256: [1; 32],
            format_hint: Some("txt".into()),
            declared_extension: Some("txt".into()),
            read_as_table: false,
            worker_kind: WorkerKind::Test(TestKind::new("test_echo").unwrap()),
            container: false,
        }))
    }

    fn kind_for(&self, _family: MagicFamily) -> Option<(WorkerKind, bool)> {
        None
    }
}

/// 真的适配层：`prepare` 中止时只调用 prepare 与 shutdown；输入打不开（对象缺失、或尚未实现的按范围读取）时任务按原因失败，
/// 从不 submit，也不调用 next。
#[test]
fn sbx_007_the_dispatcher_lane_never_submits_a_task_whose_input_cannot_be_opened() {
    let project = TestProject::new();
    let session = &project.session;
    enqueue(session, &["missing", "present"]);
    let vault = vault_of(session);
    let ids = ids_of(session);
    let req = request(&project, None);

    let mut aborting = FakeDispatcher {
        prepare: Some(Err(RunAbort {
            reason: Reason::SandboxUnavailable,
            cause: AbortCause::Unsupported,
            expected: None,
            unprotected: Vec::new(),
        })),
        calls: Vec::new(),
    };
    let error =
        run_parse(session, &req, &vault, &ids, &FakeInputs, &mut aborting).expect_err("中止");
    assert!(matches!(error, ParseError::Unavailable { .. }));
    assert_eq!(aborting.calls, ["prepare", "shutdown"]);

    let mut dispatcher = FakeDispatcher {
        prepare: Some(Ok(prepared(SandboxLevel::L3, Vec::new()))),
        calls: Vec::new(),
    };
    let outcome: ParseOutcome =
        run_parse(session, &req, &vault, &ids, &FakeInputs, &mut dispatcher).expect("运行");
    assert_eq!(dispatcher.calls, ["prepare", "shutdown"]);
    let rows = states(session);
    assert_eq!(rows[0], state("missing", "failed", 1, Some("integrity")));
    assert_eq!(rows[1].1, "failed");
    assert!(
        matches!(rows[1].3.as_deref(), Some("internal" | "integrity")),
        "{rows:?}"
    );
    assert_eq!(outcome.counts.taken, 2);
    // 没有 worker 结束：等级取预计等级。
    assert_eq!(outcome.sandbox_level, SandboxLevel::L3);
}

/// 运行开始、登记长操作之后清掉上一次运行崩溃遗留的子文件暂存（规范第 10、12.7 节）；`prepare` 中止的运行不清。
#[test]
fn sbx_006_a_parse_run_sweeps_leftover_child_staging_once_it_holds_the_project() {
    let project = TestProject::new();
    let session = &project.session;
    let vault = vault_of(session);
    let ids = ids_of(session);
    let req = request(&project, None);
    let leak = |vault: &crate::infra::vault::Vault| {
        let bytes = [0x5a_u8; 3000];
        let expect = crate::infra::vault::Expect {
            sha256: <sha2::Sha256 as sha2::Digest>::digest(bytes).into(),
            len: bytes.len() as u64,
        };
        let staged = vault
            .stage_stream(&ObjectId([9; 32]), &bytes[..], expect)
            .expect("暂存");
        // 模拟崩溃：不走 Drop，暂存文件留在磁盘上。
        std::mem::forget(staged);
    };

    leak(&vault);
    let mut aborting = FakeDispatcher {
        prepare: Some(Err(RunAbort {
            reason: Reason::SandboxUnavailable,
            cause: AbortCause::Unsupported,
            expected: None,
            unprotected: Vec::new(),
        })),
        calls: Vec::new(),
    };
    run_parse(session, &req, &vault, &ids, &FakeInputs, &mut aborting).expect_err("中止");
    assert_eq!(
        vault.sweep_child_staging().expect("清扫"),
        1,
        "中止的运行不清"
    );

    leak(&vault);
    let mut dispatcher = FakeDispatcher {
        prepare: Some(Ok(prepared(SandboxLevel::L3, Vec::new()))),
        calls: Vec::new(),
    };
    run_parse(session, &req, &vault, &ids, &FakeInputs, &mut dispatcher).expect("运行");
    assert_eq!(
        vault.sweep_child_staging().expect("清扫"),
        0,
        "运行开始时已清"
    );
}

/// 限额（第 6.2、10 节）：子文件额度按整棵树的剩余算，非容器类与第 8 层为 0；墙钟时限按输入大小加长、有总上限。
#[test]
fn sbx_005_task_limits_follow_the_fixed_values_and_the_tree_budget() {
    let mut claimed = Claimed {
        task_id: "t".into(),
        op_id: "o".into(),
        attempt_id: "a".into(),
        ordinal: 1,
        started_hlc: 1,
        kind: JobKind::Parse,
        subject_id: "s".into(),
        generation: 0,
        attempts: 0,
        root_task_id: "t".into(),
        depth: 0,
        tree_children: 9_990,
        tree_child_bytes: 1_000,
    };
    // 切片 5 定稿（规范第 10 节）：单任务 200,000 个、整棵树 1,000,000 个、字节 `max(根长度 × 1000, 1 GiB)`；
    // `task.limits` 按剩余额度给。
    let budget = TreeBudget::for_root_len(100);
    assert_eq!(
        budget.max_child_bytes,
        1024 * 1024 * 1024,
        "根很小时是 1 GiB 的下限"
    );
    assert_eq!(
        TreeBudget::for_root_len(4 << 20).max_child_bytes,
        (4 << 20) * 1000
    );
    assert_eq!(TreeBudget::ABSOLUTE.max_child_bytes, 1024 * 1024 * 1024);
    assert_eq!(TreeBudget::ABSOLUTE.max_children, 1_000_000);
    let limits = task_limits(256, 100, true, &claimed, budget);
    assert_eq!(limits.max_children, 200_000, "单任务的上限先到");
    assert_eq!(limits.max_child_refs, 200_000);
    assert_eq!(limits.max_child_bytes, 1024 * 1024 * 1024 - 1_000);
    assert_eq!(limits.max_output, 256 * 1024 * 1024);
    assert_eq!(limits.output_stop, limits.max_output / 10 * 9);
    assert_eq!(limits.read_quota, 64 * 1024 * 1024);
    assert_eq!(limits.max_read, 1024 * 1024);
    assert_eq!(
        task_limits(256, 100, false, &claimed, budget).max_children,
        0
    );
    // 整棵树的剩余个数比单任务的上限少时按剩余给。
    claimed.tree_children = 999_990;
    let remaining = task_limits(256, 100, true, &claimed, budget);
    assert_eq!((remaining.max_children, remaining.max_child_refs), (10, 10));
    claimed.tree_children = 9_990;
    claimed.depth = 8;
    let deepest = task_limits(256, 100, true, &claimed, budget);
    assert_eq!((deepest.max_children, deepest.max_child_bytes), (0, 0));
    assert_eq!(
        task_limits(256, 1 << 30, true, &claimed, budget).read_quota,
        16 << 30
    );
    assert_eq!(wall_clock(300, 0), Duration::from_secs(300));
    assert_eq!(wall_clock(300, 1), Duration::from_secs(301));
    assert_eq!(wall_clock(300, 3 * 1024 * 1024), Duration::from_secs(303));
    assert_eq!(wall_clock(14_400, u64::MAX), Duration::from_secs(4 * 3600));
    // begin 事件的 trigger 取值（第 14.5 节）。
    let triggers = [
        Trigger::Import,
        Trigger::Note,
        Trigger::Manual,
        Trigger::Reparse,
    ]
    .map(Trigger::as_str);
    assert_eq!(triggers, ["import", "note", "manual", "reparse"]);
}

// ---------------------------------------------------------------------------------------------
// 口令本（ING-009、SEC-012、LOG-005；ADR-0036 D63 第 4 点）
// ---------------------------------------------------------------------------------------------

fn add(session: &ProjectSession, secret: &str) -> Result<PasswordAdded, PasswordError> {
    let ids = ids_of(session);
    let secret = Zeroizing::new(secret.to_string());
    try_write(session, |tx| add_password(tx, &ids, &secret))
}

/// 写事务但不吞掉业务错误（测试要断言口令本的错误）：数据库与审计层的失败直接让测试失败。
fn try_write<T, E: crate::infra::db::OpError + std::fmt::Debug>(
    session: &ProjectSession,
    body: impl FnOnce(&mut crate::infra::db::Tx<'_>) -> Result<T, E>,
) -> Result<T, E> {
    session
        .db
        .write(
            crate::infra::db::OpSpec::new(
                clairmap_contracts::audit::AuditAction::Import,
                clairmap_contracts::audit::Via::Cli,
            ),
            body,
        )
        .map_err(|error| match error {
            crate::infra::db::WriteError::Op(error)
            | crate::infra::db::WriteError::OpAndAudit { op: error, .. } => error,
            other => panic!("写事务失败：{other:?}"),
        })
}

fn entries(session: &ProjectSession, masked: bool) -> Vec<(u32, String, String, u64)> {
    session
        .db
        .read(|view| list_passwords(view, masked))
        .expect("列出")
        .entries
        .into_iter()
        .map(|entry| (entry.index, entry.id, entry.value, entry.success_count))
        .collect()
}

/// 认领 `subject` 最新一代的任务（队列里还有别的主体时也认得准）。
fn claim_subject(tx: &mut crate::infra::db::Tx<'_>, subject: &str, op: &str) -> Claimed {
    let task_id = jobs::latest_task(&tx.query_view(), subject)
        .expect("读")
        .expect("有任务")
        .task_id;
    jobs::claim(tx, &task_id, op)
        .expect("认领")
        .expect("任务在排队")
}

/// 入队 `subject` 的第 `generation` 代并把它记成 `blocked`。
fn block(session: &ProjectSession, subject: &str, generation: u32) {
    write_tx(session, |tx| {
        jobs::enqueue_once(tx, JobKind::Parse, subject, generation)?;
        let claimed = claim_subject(tx, subject, "op-block");
        let outcome = AttemptOutcome::bare(AttemptResult::Blocked, None);
        jobs::finish_with_budget(tx, &claimed, &outcome, TreeBudget::ABSOLUTE)
    });
}

// REQ: ING-009（口令本的加入、判重、列表顺序、记成功与删除；ADR-0036 D63 第 4 点）；REQ: SEC-012（遮挡模式下只给固定的遮挡串）
#[test]
fn ing_009_password_book_adds_deduplicates_lists_marks_success_and_removes() {
    let project = TestProject::new();
    let session = &project.session;
    // 加入：没用过的按加入时间从新到旧。
    let first = add(session, "first").expect("加入");
    assert!(first.added);
    assert_eq!((first.index, first.requeued), (1, 0));
    let second = add(session, "second").expect("加入");
    assert_eq!((second.index, second.added), (1, true));
    let shown = entries(session, false);
    assert_eq!(
        shown
            .iter()
            .map(|entry| entry.2.as_str())
            .collect::<Vec<_>>(),
        ["second", "first"]
    );
    assert_eq!(shown[0].0, 1);
    // 遮挡模式：每一项都是固定的遮挡串，长度不随口令变。
    let masked = entries(session, true);
    assert!(masked.iter().all(|entry| entry.2 == MASKED_VALUE));
    assert!(
        session
            .db
            .read(|view| list_passwords(view, true))
            .expect("列出")
            .masked
    );
    assert!(
        !session
            .db
            .read(|view| list_passwords(view, false))
            .expect("列出")
            .masked
    );

    // 判重：已有同一个口令时不重复存、不重新入队，只把它当作刚用过（排到最前，成功次数不变）。
    let again = add(session, "first").expect("判重");
    assert_eq!((again.index, again.added, again.requeued), (1, false, 0));
    let shown = entries(session, false);
    assert_eq!(shown.len(), 2);
    assert_eq!(shown[0].2, "first");
    assert_eq!(shown[0].3, 0);
    let listed = session
        .db
        .read(|view| list_passwords(view, false))
        .expect("列出");
    assert!(listed.entries[0].last_success_at.is_some());

    // 记成功：按条目 ID；成功的那条排到最前，成功次数加一。
    let second_id = shown[1].1.clone();
    try_write(session, |tx| note_password_success(tx, &second_id)).expect("写");
    let shown = entries(session, false);
    assert_eq!(shown[0].1, second_id);
    assert_eq!(shown[0].3, 1);
    // 条目在运行中被删掉之后记成功：什么也不做。
    try_write(session, |tx| {
        note_password_success(tx, "00000000-0000-7000-8000-000000000000")
    })
    .expect("写");

    // 删除：按序号、按条目 ID 的前缀（至少 8 个字符）、全部。
    assert_eq!(
        try_write(session, |tx| remove_password(tx, RemoveTarget::Ordinal(2))).expect("写"),
        1
    );
    assert!(matches!(
        try_write(session, |tx| remove_password(tx, RemoveTarget::Ordinal(2))),
        Err(PasswordError::NotFound { .. })
    ));
    assert!(matches!(
        try_write(session, |tx| remove_password(tx, RemoveTarget::Ordinal(0))),
        Err(PasswordError::Usage { .. })
    ));
    let left = entries(session, false);
    assert_eq!(left.len(), 1);
    let prefix: String = left[0].1.chars().take(8).collect();
    assert!(matches!(
        try_write(session, |tx| remove_password(
            tx,
            RemoveTarget::Id("abc".into())
        )),
        Err(PasswordError::Usage { .. })
    ));
    assert!(matches!(
        try_write(session, |tx| remove_password(
            tx,
            RemoveTarget::Id("zzzzzzzz".into())
        )),
        Err(PasswordError::NotFound { .. })
    ));
    assert_eq!(
        try_write(session, |tx| remove_password(tx, RemoveTarget::Id(prefix))).expect("写"),
        1
    );
    assert!(entries(session, false).is_empty());
    add(session, "a").expect("加入");
    add(session, "b").expect("加入");
    assert_eq!(
        try_write(session, |tx| remove_password(tx, RemoveTarget::All)).expect("写"),
        2
    );
    assert!(entries(session, false).is_empty());

    // 校验：空口令与超过 256 字节是用法错误（错误文字不含口令）。
    assert!(matches!(add(session, ""), Err(PasswordError::Usage { .. })));
    let long = "x".repeat(257);
    let error = add(session, &long).expect_err("超长");
    assert!(!error.to_string().contains(&long));
}

// REQ: ING-009（口令本至多 32 条；前缀含糊时列出候选）
#[test]
fn ing_009_password_book_is_capped_at_32_and_ambiguous_prefixes_are_rejected() {
    let project = TestProject::new();
    let session = &project.session;
    for index in 0..32 {
        assert!(
            add(session, &format!("secret-{index}"))
                .expect("加入")
                .added
        );
    }
    assert!(matches!(add(session, "one more"), Err(PasswordError::Full)));
    // 两个条目 ID 有相同的前缀：按前缀删是含糊的，列出候选。
    write_tx(session, |tx| {
        super::store::insert_password(tx, "aaaaaaaa-0000-7000-8000-000000000001", b"x")?;
        super::store::insert_password(tx, "aaaaaaaa-0000-7000-8000-000000000002", b"y")
    });
    let ids = ids_of(session);
    let secret = Zeroizing::new("x".to_string());
    let duplicate = write_tx(session, |tx| add_password(tx, &ids, &secret));
    assert!(!duplicate.added, "已满时已有的口令仍判重而不是报满");
    assert!(matches!(
        try_write(session, |tx| remove_password(tx, RemoveTarget::Id("aaaaaaaa".into()))),
        Err(PasswordError::Ambiguous { ids }) if ids.len() == 2
    ));
}

// REQ: ING-009（候选口令的快照把下标换成条目 ID：口令本在任务进行中改了也不会记错条目；ADR-0036 D63 第 1 点）
#[test]
fn ing_009_password_snapshot_maps_the_worker_index_to_the_entry_id() {
    let project = TestProject::new();
    let session = &project.session;
    add(session, "alpha").expect("加入");
    add(session, "beta").expect("加入");
    let snapshot = session.db.read(password_snapshot).expect("快照");
    assert_eq!(
        snapshot
            .iter()
            .map(|(_, secret)| secret.as_str())
            .collect::<Vec<_>>(),
        ["beta", "alpha"]
    );
    let beta_id = snapshot[0].0.clone();
    let alpha_id = snapshot[1].0.clone();
    // 任务进行中：下标 1 指向 alpha；随后口令本被改（beta 删掉、gamma 加进来），再按快照记成功——记到的仍是 alpha。
    try_write(session, |tx| {
        remove_password(tx, RemoveTarget::Id(beta_id.clone()))
    })
    .expect("写");
    add(session, "gamma").expect("加入");
    try_write(session, |tx| note_password_success(tx, &alpha_id)).expect("写");
    let shown = entries(session, false);
    let alpha = shown
        .iter()
        .find(|entry| entry.1 == alpha_id)
        .expect("alpha 还在");
    assert_eq!(alpha.3, 1);
    assert_eq!(shown[0].2, "alpha", "刚成功的排到最前");
    assert_eq!(shown.len(), 2);
}

// REQ: PRS-014（wxapkg 的 AppID 候选：出处路径里形如 wx 加 16 位十六进制的目录名，去重，排在口令本候选之前，
//       总数不超 32；不是口令本条目的候选没有条目 ID；ADR-0036 D70 第 6 点）
#[test]
fn prs_014_wxapkg_appids_from_provenance_paths_lead_the_candidates() {
    let paths = [
        "WeChat Files/Applet/wx1234567890abcdef/12/__APP__.wxapkg",
        // 同一个 AppID 再出现（反斜杠分隔）不重复；十六进制不分大小写
        "wx1234567890abcdef\\__APP__.wxapkg",
        "wxABCDEF0123456789/pkg",
        // 15 位、17 位、非十六进制、不是目录名的一部分都不算
        "wx1234567890abcde/pkg",
        "wx1234567890abcdef0/pkg",
        "awx1234567890abcdef/x",
        "wx1234567890abcdeg/x",
        "no-appid/here.txt",
    ]
    .map(String::from);
    let appids = wxapkg_appids(&paths);
    assert_eq!(appids, ["wx1234567890abcdef", "wxABCDEF0123456789"]);
    // 口令本满员（32 条）时 AppID 仍在前，口令本只放得下剩下的名额。
    let snapshot: Vec<(String, zeroize::Zeroizing<String>)> = (0..32)
        .map(|index| {
            (
                format!("pw_{index}"),
                zeroize::Zeroizing::new(format!("secret{index}")),
            )
        })
        .collect();
    let candidates = task_candidates(appids, snapshot);
    assert_eq!(candidates.passwords.len(), 32);
    assert_eq!(candidates.entry_ids.len(), 32);
    assert_eq!(candidates.passwords[0].as_str(), "wx1234567890abcdef");
    assert_eq!(candidates.entry_ids[0], None);
    assert_eq!(candidates.entry_ids[1], None);
    assert_eq!(candidates.entry_ids[2], Some("pw_0".to_string()));
    assert_eq!(candidates.passwords[31].as_str(), "secret29");
    // 没有 AppID 时口令本候选原样；没有候选时两者都空（task 不带 passwords）。
    let plain = task_candidates(
        Vec::new(),
        vec![("id".to_string(), zeroize::Zeroizing::new("s".to_string()))],
    );
    assert_eq!(plain.entry_ids, [Some("id".to_string())]);
    assert!(task_candidates(Vec::new(), Vec::new()).passwords.is_empty());
}

// REQ: ING-009（补上口令后 blocked 的任务以新代次重新入队；ADR-0036 D63 第 4 点）
#[test]
fn ing_009_adding_a_password_requeues_the_latest_blocked_generation_only() {
    let project = TestProject::new();
    let session = &project.session;
    block(session, "doc_a", 0);
    block(session, "doc_b", 0);
    // 入队之后、解除之前 doc_b 已被重新解析过：最新一代在排队，不重排。
    write_tx(session, |tx| jobs::requeue(tx, "doc_b", 1));
    let requeued = add(session, "the password").expect("加入");
    assert_eq!((requeued.added, requeued.requeued), (true, 1));
    // 旧的 blocked 行原样留着（历史），新的一代行是 `queued`。
    assert_eq!(
        states(session),
        [
            state("doc_a", "blocked", 1, None),
            state("doc_a", "queued", 0, None),
            state("doc_b", "blocked", 1, None),
            state("doc_b", "queued", 0, None),
        ]
    );
    assert_eq!(
        session
            .db
            .read(|view| jobs::latest_task(view, "doc_a"))
            .expect("读")
            .expect("任务")
            .generation,
        1
    );
    // 没有新的 blocked：不重排；已有的口令不触发重排。
    let again = add(session, "the password").expect("判重");
    assert_eq!((again.added, again.requeued), (false, 0));
    assert_eq!(
        try_write(session, |tx| requeue_blocked(tx, Some("doc_a"), u64::MAX)).expect("写"),
        0
    );
    // 只重排指定的文档：先把 doc_a 记成 blocked（最新一代），再只重排它。
    block(session, "doc_a", 1);
    block(session, "doc_c", 0);
    assert_eq!(
        try_write(session, |tx| requeue_blocked(tx, Some("doc_a"), u64::MAX)).expect("写"),
        1
    );
    assert_eq!(
        states(session)
            .into_iter()
            .find(|(subject, ..)| subject == "doc_c")
            .expect("doc_c")
            .1,
        "blocked"
    );
}

// REQ: ING-009（doc show 的提示：等待口令的任务数与已暂缓的任务数；ADR-0036 D62 第 3 点、D63 第 5 点）
#[test]
fn ing_009_document_hints_count_blocked_tasks_in_the_subtree_and_held_tasks_in_the_tree() {
    let project = TestProject::new();
    let session = &project.session;
    // 没有提示时整个对象不出现。
    enqueue(session, &["plain"]);
    assert!(
        session
            .db
            .read(|view| document_hints(view, "plain"))
            .expect("读")
            .is_none()
    );
    // 自己的任务在等口令：1。
    block(session, "locked", 0);
    let hints = session
        .db
        .read(|view| document_hints(view, "locked"))
        .expect("读")
        .expect("有提示");
    assert_eq!(hints.awaiting_credentials, Some(1));
    assert_eq!(hints.held_tasks, None);
    // 所在树里被暂缓的任务：含本文档自己的。
    enqueue(session, &["held_root"]);
    let root = session
        .db
        .read(|view| jobs::latest_task(view, "held_root"))
        .expect("读")
        .expect("任务")
        .task_id;
    assert_eq!(write_tx(session, |tx| super::hold_tree(tx, &root)), 1);
    let hints = session
        .db
        .read(|view| document_hints(view, "held_root"))
        .expect("读")
        .expect("有提示");
    assert_eq!(hints.awaiting_credentials, None);
    assert_eq!(hints.held_tasks, Some(1));
    // 容器：展开出的子文件里在等口令的任务数（嵌套的也算）。
    let ids = ids_of(session);
    let vault = vault_of(session);
    let outer = crate::modules::ingest::prepare_bytes(session, b"outer container").expect("准备");
    let inner = crate::modules::ingest::prepare_bytes(session, b"inner container").expect("准备");
    let outer_task = write_tx(session, |tx| {
        jobs::enqueue_once(tx, JobKind::Parse, &outer.document_id, 0)?;
        Ok::<_, crate::infra::db::SqlError>(claim_subject(tx, &outer.document_id, "op-hints"))
    });
    assert_eq!(outer_task.subject_id, outer.document_id);
    let sha256: [u8; 32] = <sha2::Sha256 as sha2::Digest>::digest(b"inner container").into();
    let staged = vault
        .stage_stream(
            &ids.object_id(&sha256),
            &b"inner container"[..],
            crate::infra::vault::Expect {
                sha256,
                len: b"inner container".len() as u64,
            },
        )
        .expect("暂存");
    let mut batch = crate::modules::ingest::ExpandBatch::new();
    write_tx(session, |tx| {
        crate::modules::ingest::record_children(
            tx,
            &ids,
            &outer_task,
            &mut batch,
            vec![crate::modules::ingest::ChildInput {
                staged,
                sha256,
                size: b"inner container".len() as u64,
                spec: crate::modules::ingest::ChildSpec {
                    name: "a/inner.zip",
                    name_raw: None,
                    relation: clairmap_contracts::ir::ChildRelation::ArchiveMember,
                    modified: None,
                },
            }],
        )
    });
    let inner_task = write_tx(session, |tx| {
        Ok::<_, crate::infra::db::SqlError>(claim_subject(tx, &inner.document_id, "op-hints"))
    });
    assert_eq!(inner_task.subject_id, inner.document_id);
    write_tx(session, |tx| {
        let outcome = AttemptOutcome::bare(AttemptResult::Blocked, None);
        jobs::finish_with_budget(tx, &inner_task, &outcome, TreeBudget::ABSOLUTE)
    });
    let hints = session
        .db
        .read(|view| document_hints(view, &outer.document_id))
        .expect("读")
        .expect("有提示");
    assert_eq!(hints.awaiting_credentials, Some(1));
    let hints = session
        .db
        .read(|view| document_hints(view, &inner.document_id))
        .expect("读")
        .expect("有提示");
    assert_eq!(hints.awaiting_credentials, Some(1), "自己的任务在等口令");
}

// ---------------------------------------------------------------------------------------------
// 耗时估算与长树提醒（ING-009；ADR-0036 D62 第 3 点、D68 第 6 点）
// ---------------------------------------------------------------------------------------------

const MIB: u64 = 1 << 20;

/// 文本种类的随包模型下预计耗时不超过 `millis` 的最大整 MiB 输入：测试据此造出“够长”的树，不依赖常量的具体数值。
fn text_bytes_for(millis: u64) -> u64 {
    let model = estimate::builtin::TEXT;
    millis
        .saturating_sub(model.per_doc_ms)
        .div_ceil(model.per_mib_ms.max(1))
        .saturating_mul(MIB)
}

fn text_meta(millis: u64) -> DocMeta {
    DocMeta {
        bytes: text_bytes_for(millis),
        container: false,
        image: false,
        pdf: false,
    }
}

/// 一个“约 `millis` 毫秒”的文本文档在随包模型下的预计耗时（毫秒）。
fn text_unit(millis: u64) -> u64 {
    Models::builtin().millis_for(text_meta(millis))
}

/// `millis` 毫秒的任务合计在 `workers` 个并发下的墙钟秒数。
fn wall_secs(millis: u64, workers: u64) -> u64 {
    millis.div_ceil(workers).div_ceil(1000)
}

/// 测试替身被问过的长树确认次数。
fn asked_len(prompts: &Arc<ScriptedPrompts>) -> usize {
    prompts.prompts().len()
}

/// `parse` 事件里运行收尾的那一条（`phase = done`）。
fn done_event(session: &ProjectSession) -> Value {
    let events = parse_events(session);
    events
        .iter()
        .find(|(_, detail)| detail["phase"] == "done")
        .map(|(_, detail)| detail.clone())
        .unwrap_or_else(|| panic!("done 事件：{events:?}"))
}

const SMALL_CONTAINER: DocMeta = DocMeta {
    bytes: 100,
    container: true,
    image: false,
    pdf: false,
};

/// 带长树提醒的一次运行（`confirm_minutes` 与交互钩子由用例给）。
fn run_long(
    project: &TestProject,
    lane: &mut FakeLane,
    prompts: Arc<dyn ParsePrompts>,
    confirm_minutes: u32,
    progress: Option<&(dyn Fn(super::ParseProgress) + Send + Sync)>,
) -> ParseOutcome {
    let mut req = request(project, None);
    req.prompts = prompts;
    req.confirm_minutes = confirm_minutes;
    req.progress = progress;
    super::run::execute(&project.session, &req, lane).expect("运行")
}

/// 一棵树：根 `zip`（容器）展开出 `count` 个文本子文件，每个的预计耗时约 `millis` 毫秒；它们自己不再展开。
fn tree_lane(count: u64, millis: u64) -> FakeLane {
    let mut lane = FakeLane::new(&[("zip", &[Step::Ok(count)])]);
    lane.expand = true;
    lane.sizes.insert("zip".into(), SMALL_CONTAINER);
    for index in 0..count {
        lane.sizes
            .insert(child_subject("zip", index), text_meta(millis));
    }
    lane
}

fn root_of(session: &ProjectSession, subject: &str) -> String {
    session
        .db
        .read(|view| jobs::root_task_of(view, subject))
        .expect("读")
        .expect("文档有任务")
}

/// 一棵树里还排着的任务的估算（随包模型；`workers` 个并发；阈值 `confirm_minutes`）。
fn estimate_of(
    session: &ProjectSession,
    lane: &FakeLane,
    root: Option<&str>,
    workers: u32,
    confirm_minutes: u32,
) -> estimate::Estimate {
    session
        .db
        .read(|view| {
            estimate::estimate_tree(
                view,
                root,
                workers,
                confirm_minutes,
                &Models::builtin(),
                &mut |subject| lane.doc_meta(view, subject),
            )
        })
        .expect("估算")
}

// REQ: ING-009（树的剩余耗时：还排着的任务（含暂缓的）按文档大小与种类的模型求和、除以并发数；`None` 是整个队列；
//       阈值 0 从不提醒；ADR-0036 D62 第 3 点）
#[test]
fn ing_009_estimate_tree_sums_pending_tasks_and_divides_by_workers() {
    let project = TestProject::new();
    let session = &project.session;
    let mut lane = tree_lane(2, 100_000);
    enqueue(session, &["zip"]);
    // 只处理根（数量限制 1）：两个子文件留在队列里。
    let mut req = request(&project, None);
    req.limit = Some(1);
    super::run::execute(session, &req, &mut lane).expect("运行");
    let root = root_of(session, "zip");
    let unit = Models::builtin().millis_for(text_meta(100_000));
    let est = estimate_of(session, &lane, Some(&root), 2, 1);
    assert_eq!(est.documents, 2);
    assert_eq!(est.millis, 2 * unit);
    assert_eq!(est.remaining_secs, (2 * unit).div_ceil(2).div_ceil(1000));
    assert_eq!(est.bytes, 2 * text_bytes_for(100_000));
    assert_eq!(
        (est.confirm_minutes, est.basis, est.long_trees),
        (1, "builtin", 0)
    );
    assert!(est.exceeds(), "约 100 秒，超过 1 分钟");
    // 并发数 1：墙钟时间是两倍。
    assert_eq!(
        estimate_of(session, &lane, Some(&root), 1, 1).remaining_secs,
        (2 * unit).div_ceil(1000)
    );
    // 整个队列：另有一棵树（文本、0 字节）。
    enqueue(session, &["other"]);
    lane.sizes.insert(
        "other".into(),
        DocMeta {
            bytes: 0,
            container: false,
            image: false,
            pdf: false,
        },
    );
    let all = estimate_of(session, &lane, None, 4, 30);
    assert_eq!(all.documents, 3);
    assert_eq!(all.millis, 2 * unit + estimate::builtin::TEXT.per_doc_ms);
    assert_eq!(all.remaining_secs, all.millis.div_ceil(4).div_ceil(1000));
    assert!(!all.exceeds(), "阈值 30 分钟：不到");
    assert_eq!(all.confirm_minutes, 30);
    // 暂缓的任务照样算在“还排着的”里面。
    write_tx(session, |tx| super::hold_tree(tx, &root));
    assert_eq!(estimate_of(session, &lane, Some(&root), 2, 1).documents, 2);
    // 阈值 0：从不提醒。
    let never = estimate_of(session, &lane, Some(&root), 2, 0);
    assert_eq!(never.confirm_minutes, 0);
    assert!(!never.exceeds());
}

// REQ: ING-009（耗时模型：样本不到 20 个用随包初值；够 20 个按最小二乘拟合；拟合退化时固定开销取样本的平均值、
//       每 MiB 的耗时取初值；样本的输入字节数按文档查；ADR-0036 D62 第 3 点）
#[test]
fn ing_009_model_for_fits_from_recorded_attempts_or_falls_back_to_builtin() {
    let project = TestProject::new();
    let session = &project.session;
    let lane = FakeLane::new(&[]);
    // 空项目：随包初值。
    let (model, basis) = session
        .db
        .read(|view| estimate::model_for(view, WorkerKind::Text, &mut |s| lane.doc_meta(view, s)))
        .expect("模型");
    assert_eq!((model, basis), (estimate::builtin::TEXT, "builtin"));
    // 30 个文本文档：输入 i × 512 KiB、槽位时间 100 + 25 × i 毫秒 → 固定开销 100、每 MiB 50。尝试耗时另给（10 + i 毫秒）：
    // 有槽位时间的样本不看它。
    let subjects: Vec<String> = (1..=30).map(|index| format!("t{index}")).collect();
    enqueue(
        session,
        &subjects.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    let mut lane = FakeLane::new(&[]);
    for (index, subject) in subjects.iter().enumerate() {
        let i = index as u64 + 1;
        lane.sizes.insert(
            subject.clone(),
            DocMeta {
                bytes: i * 512 * 1024,
                container: false,
                image: false,
                pdf: false,
            },
        );
        lane.durations.insert(subject.clone(), 10 + i);
    }
    super::run::execute(session, &request(&project, None), &mut lane).expect("运行");
    for (index, subject) in subjects.iter().enumerate() {
        set_slot(session, subject, 100 + 25 * (index as u64 + 1));
    }
    let (text, text_basis) = session
        .db
        .read(|view| estimate::model_for(view, WorkerKind::Text, &mut |s| lane.doc_meta(view, s)))
        .expect("模型");
    assert_eq!(
        (text, text_basis),
        (
            CostModel {
                per_doc_ms: 100,
                per_mib_ms: 50
            },
            "measured"
        )
    );
    // 容器类没有样本。
    let (container, container_basis) = session
        .db
        .read(|view| {
            estimate::model_for(view, WorkerKind::Container, &mut |s| lane.doc_meta(view, s))
        })
        .expect("模型");
    assert_eq!(
        (container, container_basis),
        (estimate::builtin::CONTAINER, "builtin")
    );
    let models = session
        .db
        .read(|view| Models::fit(view, &mut |s| lane.doc_meta(view, s)))
        .expect("拟合");
    assert_eq!(models.basis(), "builtin", "两种类不都是实测的");
    // 文本类是实测的（固定开销 100），容器类仍是初值。
    assert_eq!(models.text.0.per_doc_ms, 100);
    assert_eq!(models.container.0, estimate::builtin::CONTAINER);

    // 退化：30 个文档输入一样大（斜率无从拟合），槽位时间 40 与 60 交替 → 固定开销取平均值 50，每 MiB 取初值的。
    let project = TestProject::new();
    let session = &project.session;
    let subjects: Vec<String> = (1..=30).map(|index| format!("s{index}")).collect();
    enqueue(
        session,
        &subjects.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    let mut lane = FakeLane::new(&[]);
    for subject in &subjects {
        lane.sizes.insert(
            subject.clone(),
            DocMeta {
                bytes: 1000,
                container: false,
                image: false,
                pdf: false,
            },
        );
    }
    super::run::execute(session, &request(&project, None), &mut lane).expect("运行");
    for (index, subject) in subjects.iter().enumerate() {
        set_slot(session, subject, if index % 2 == 0 { 40 } else { 60 });
    }
    let (text, basis) = session
        .db
        .read(|view| estimate::model_for(view, WorkerKind::Text, &mut |s| lane.doc_meta(view, s)))
        .expect("模型");
    assert_eq!(
        (text, basis),
        (
            CostModel {
                per_doc_ms: 50,
                per_mib_ms: estimate::builtin::TEXT.per_mib_ms
            },
            "measured"
        )
    );
}

/// 把文档 `subject` 的成功尝试的槽位时间改成 `millis`：消费循环记的是真实的墙钟时间，拟合的用例要确定的值。
fn set_slot(session: &ProjectSession, subject: &str, millis: u64) {
    let attempts = session
        .db
        .read(|view| jobs::slots_for_tests(view, subject))
        .expect("尝试记录");
    for (attempt_id, result, ..) in attempts {
        if result.as_deref() == Some("done") {
            write_tx(session, |tx| jobs::record_slot(tx, &attempt_id, millis));
        }
    }
}

// REQ: ING-009（耗时样本取槽位时间：消费循环在提交结果的写事务里记下从认领到提交的时间，含核心提交，所以不短于尝试本身；
//       成功与失败的尝试都记；ADR-0036 D62 第 3 点，切片 5 修复）
#[test]
fn ing_009_consumer_records_slot_time_from_claim_to_commit() {
    let project = TestProject::new();
    let session = &project.session;
    enqueue(session, &["a", "b", "bad"]);
    let mut lane = FakeLane::new(&[("bad", &[Step::Fail(Reason::ParseError)])]);
    lane.duration_ms = 1;
    lane.commit_delay = Duration::from_millis(60);
    super::run::execute(session, &request(&project, None), &mut lane).expect("运行");
    for subject in ["a", "b"] {
        let attempts = session
            .db
            .read(|view| jobs::slots_for_tests(view, subject))
            .expect("尝试记录");
        assert_eq!(attempts.len(), 1, "{subject}");
        let (_, result, duration, slot) = &attempts[0];
        assert_eq!((result.as_deref(), *duration), (Some("done"), Some(1)));
        let slot = slot.expect("提交时记下了槽位时间");
        assert!(
            slot >= 60,
            "{subject}：槽位时间含提交里的 60 毫秒，实为 {slot}"
        );
    }
    let failed = session
        .db
        .read(|view| jobs::slots_for_tests(view, "bad"))
        .expect("尝试记录");
    assert_eq!(failed.len(), 1);
    assert_eq!(failed[0].1.as_deref(), Some("failed"));
    assert!(failed[0].3.is_some(), "失败的尝试同样记槽位时间");
}

// REQ: ING-009（旧的尝试记录没有槽位时间：样本退回尝试耗时加随包初值的固定开销；ADR-0036 D62 第 3 点，切片 5 修复）
#[test]
fn ing_009_samples_without_slot_time_fall_back_to_duration_plus_builtin_overhead() {
    let builtin = estimate::builtin::TEXT;
    let sample = |duration_ms: Option<u64>, slot_ms: Option<u64>| jobs::AttemptSample {
        subject_id: "doc".into(),
        bytes_read: 0,
        duration_ms,
        slot_ms,
    };
    assert_eq!(
        estimate::sample_millis(&sample(Some(20), Some(330)), builtin),
        Some(330),
        "有槽位时间就用它"
    );
    assert_eq!(
        estimate::sample_millis(&sample(Some(20), None), builtin),
        Some(20 + builtin.per_doc_ms),
        "旧行：尝试耗时加固定开销"
    );
    assert_eq!(estimate::sample_millis(&sample(None, None), builtin), None);

    // 30 个文本文档的成功尝试直接经任务接口结束（不经消费循环，所以没有槽位时间，同升级前的旧行）：输入 i × 512 KiB、
    // 尝试耗时 20 + 10 × i → 拟合出固定开销 20 加随包的固定开销、每 MiB 20。
    let project = TestProject::new();
    let session = &project.session;
    let subjects: Vec<String> = (1..=30).map(|index| format!("old{index}")).collect();
    enqueue(
        session,
        &subjects.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    let mut lane = FakeLane::new(&[]);
    for (index, subject) in subjects.iter().enumerate() {
        let i = index as u64 + 1;
        lane.sizes.insert(
            subject.clone(),
            DocMeta {
                bytes: i * 512 * 1024,
                container: false,
                image: false,
                pdf: false,
            },
        );
        let claimed = write_tx(session, |tx| {
            jobs::claim_next(tx, OLD_OP, &Default::default())
        })
        .expect("认领");
        let (outcome, ..) = outcome_for(Step::Ok(0), 20 + 10 * i, WorkerKind::Text);
        let claimed_subject = claimed.subject_id.clone();
        assert_eq!(claimed_subject, *subject);
        write_tx(session, |tx| {
            jobs::finish_with_budget(tx, &claimed, &outcome, TreeBudget::ABSOLUTE)
        });
    }
    let (model, basis) = session
        .db
        .read(|view| estimate::model_for(view, WorkerKind::Text, &mut |s| lane.doc_meta(view, s)))
        .expect("模型");
    assert_eq!(
        (model, basis),
        (
            CostModel {
                per_doc_ms: 20 + builtin.per_doc_ms,
                per_mib_ms: 20
            },
            "measured"
        )
    );
}

/// 直接经任务接口认领的用例用的操作 ID（不经消费循环，没有登记长操作）。
const OLD_OP: &str = "0190bbbb-0000-7000-8000-00000000c0de";

// REQ: ING-009（长树提醒：容器任务提交子文件之后估算这棵树，超过阈值问一次；“继续”后同一棵树的阈值翻一倍、
//       预计耗时再翻一倍才再问；“本次都继续”之后不再问（照常计入超过阈值的树数）；提示里只有文档 ID 与计数；ADR-0036 D62 第 3 点）
#[test]
fn ing_009_long_tree_prompts_double_the_threshold_on_continue_and_stop_on_continue_all() {
    let project = TestProject::new();
    let session = &project.session;
    let prompts = Arc::new(ScriptedPrompts::new(
        &[LongTreeDecision::Continue, LongTreeDecision::ContinueAll],
        &[],
    ));
    enqueue(session, &["zip"]);
    // 根展开出容器 c；c 展开出两个文本（各约 100 秒）与容器 g；g 展开出五个文本与容器 h；h 展开出五个文本。
    let c = "zip/child-0";
    let g = "zip/child-0/child-2";
    let h = "zip/child-0/child-2/child-5";
    let mut lane = FakeLane::new(&[
        ("zip", &[Step::Ok(1)]),
        (c, &[Step::Ok(3)]),
        (g, &[Step::Ok(6)]),
        (h, &[Step::Ok(5)]),
    ]);
    lane.expand = true;
    for container in ["zip", c, g, h] {
        lane.sizes.insert(container.into(), SMALL_CONTAINER);
    }
    for (parent, count) in [(c, 2), (g, 5), (h, 5)] {
        for index in 0..count {
            lane.sizes
                .insert(format!("{parent}/child-{index}"), text_meta(100_000));
        }
    }
    let unit = text_unit(100_000);
    let outcome = run_long(&project, &mut lane, prompts.clone(), 1, None);
    assert_eq!(outcome.counts.taken, 16, "全部处理了");
    assert_eq!(outcome.counts.done, 16);
    assert_eq!(outcome.held, 0);
    assert_eq!(outcome.children_published, 15);
    let asked = prompts.prompts();
    assert_eq!(asked.len(), 2, "{asked:?}");
    // 第一次：c 展开后三个子文件（两个文本加一个容器）约 200 秒，并发 2 → 100 秒，超过 1 分钟。
    assert_eq!(asked[0].document_id, "zip", "提示给的是树根的文档");
    let first = 2 * unit + estimate::builtin::CONTAINER.per_doc_ms;
    assert_eq!(
        (
            asked[0].children,
            asked[0].estimated_secs,
            asked[0].confirm_minutes,
            asked[0].doubled
        ),
        (3, wall_secs(first, 2), 1, false)
    );
    assert!(asked[0].bytes > 0);
    // 第二次：g 展开后六个子文件约 500 秒，并发 2 → 250 秒，超过翻倍后的 2 分钟才再问。
    let second = 5 * unit + estimate::builtin::CONTAINER.per_doc_ms;
    assert_eq!(
        (
            asked[1].children,
            asked[1].estimated_secs,
            asked[1].confirm_minutes,
            asked[1].doubled
        ),
        (6, wall_secs(second, 2), 2, true)
    );
    // “本次都继续”之后：h 展开后约 250 秒也超过了，不再问，但计入超过阈值的树数。
    let estimate = outcome.estimate.expect("有估算");
    assert_eq!((estimate.long_trees, estimate.basis), (1, "builtin"));
    assert_eq!(estimate.remaining_secs, 0, "队列已空");
    assert_eq!(estimate.confirm_minutes, 1);
    // done 事件带本次发布的子文件数与暂缓数。
    let done = done_event(session);
    assert_eq!(
        (done["children_published"].as_u64(), done["held"].as_u64()),
        (Some(15), Some(0))
    );
}

// REQ: ING-009（“暂缓这个压缩包”：这棵树还排着的任务进 held、本次运行不再处理它们，别的树照常处理；held 的任务消费时
//       跳过；parse run --resume-held 按树或全部放回队列接着处理；ADR-0036 D62 第 3 点、D68 第 5 点）
#[test]
fn ing_009_hold_keeps_the_trees_queued_tasks_held_and_resume_held_puts_them_back() {
    let project = TestProject::new();
    let session = &project.session;
    enqueue(session, &["zip", "other"]);
    let mut lane = tree_lane(3, 100_000);
    lane.sizes.insert(
        "other".into(),
        DocMeta {
            bytes: 10,
            container: false,
            image: false,
            pdf: false,
        },
    );
    let prompts = Arc::new(ScriptedPrompts::new(&[LongTreeDecision::Hold], &[]));
    let outcome = run_long(&project, &mut lane, prompts.clone(), 1, None);
    assert_eq!(outcome.held, 3);
    assert_eq!(outcome.counts.done, 2, "根与另一棵树照常处理");
    let rows = states(session);
    for index in 0..3 {
        assert!(
            rows.contains(&state(&child_subject("zip", index), "held", 0, None)),
            "{rows:?}"
        );
    }
    assert!(rows.contains(&state("other", "done", 1, None)));
    let asked = prompts.prompts();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!(asked[0].document_id, "zip");
    let pending = 3 * text_unit(100_000);
    assert_eq!(
        (asked[0].children, asked[0].estimated_secs),
        (3, wall_secs(pending, 2))
    );
    let estimate = outcome.estimate.expect("有估算");
    // 整个队列里还排着的（含暂缓的）三个子文件约 300 秒，并发 2 → 150 秒。
    assert_eq!(
        (estimate.long_trees, estimate.remaining_secs),
        (1, wall_secs(pending, 2))
    );
    // done 事件带暂缓数。
    let done = done_event(session);
    assert_eq!(
        (done["held"].as_u64(), done["children_published"].as_u64()),
        (Some(3), Some(3))
    );

    // held 的任务消费时跳过：再运行一次什么都不取。
    let mut lane = tree_lane(0, 0);
    let outcome = run_long(
        &project,
        &mut lane,
        Arc::new(NonInteractivePrompts::new(LongTreePolicy::Continue)),
        0,
        None,
    );
    assert_eq!(outcome.counts.taken, 0);
    assert_eq!(outcome.estimate, None, "没有容器提交子文件就没有估算");
    assert_eq!(
        session
            .db
            .read(|view| jobs::held_count(view, None))
            .unwrap(),
        3
    );

    // 按树放回：三个子文件回到队列，接着处理；另一棵树不受影响。
    let root = root_of(session, "zip");
    assert_eq!(
        write_tx(session, |tx| super::resume_held(tx, Some(&root))),
        3
    );
    let mut lane = tree_lane(0, 0);
    let mut req = request(&project, None);
    req.trigger = Trigger::Resume;
    super::run::execute(session, &req, &mut lane).expect("运行");
    let rows = states(session);
    for index in 0..3 {
        assert!(
            rows.contains(&state(&child_subject("zip", index), "done", 1, None)),
            "{rows:?}"
        );
    }
    assert_eq!(
        session
            .db
            .read(|view| jobs::held_count(view, None))
            .unwrap(),
        0
    );
}

// REQ: ING-009（“暂缓这个压缩包”时同棵树里还有容器在进行：它结束后发布出的子文件在提交的同一个事务里跟着暂缓，不再问；
//       ADR-0036 D62 第 3 点）
#[test]
fn ing_009_children_of_an_inflight_container_join_the_held_tree() {
    let project = TestProject::new();
    let session = &project.session;
    enqueue(session, &["zip"]);
    let c1 = "zip/child-0";
    let c2 = "zip/child-1";
    let mut lane = FakeLane::new(&[
        ("zip", &[Step::Ok(2)]),
        (c1, &[Step::Ok(3)]),
        (c2, &[Step::Ok(2)]),
    ]);
    lane.expand = true;
    for container in ["zip", c1, c2] {
        lane.sizes.insert(container.into(), SMALL_CONTAINER);
    }
    for (parent, count) in [(c1, 3), (c2, 2)] {
        for index in 0..count {
            lane.sizes
                .insert(format!("{parent}/child-{index}"), text_meta(100_000));
        }
    }
    // 并发 2：c1 与 c2 同时进行；c1 先结束、展开出三个长文件 → 问一次，回答“暂缓”；c2 后结束，它的两个子文件跟着暂缓。
    let prompts = Arc::new(ScriptedPrompts::new(&[LongTreeDecision::Hold], &[]));
    let outcome = run_long(&project, &mut lane, prompts.clone(), 1, None);
    assert_eq!(asked_len(&prompts), 1, "只在 c1 展开后问一次");
    assert_eq!(
        (outcome.counts.taken, outcome.counts.done),
        (3, 3),
        "根与两个容器都处理了"
    );
    let rows = states(session);
    assert_eq!(
        (outcome.held, outcome.children_published),
        (5, 7),
        "{rows:?} {:?}",
        prompts.prompts()
    );
    for (parent, count) in [(c1, 3), (c2, 2)] {
        for index in 0..count {
            let subject = format!("{parent}/child-{index}");
            assert!(
                rows.contains(&state(&subject, "held", 0, None)),
                "{subject} 应已暂缓：{rows:?}"
            );
        }
    }
    assert_eq!(
        session
            .db
            .read(|view| jobs::held_count(view, None))
            .unwrap(),
        5
    );
    assert_eq!(
        outcome.estimate.expect("有估算").remaining_secs,
        wall_secs(5 * text_unit(100_000), 2)
    );
    let done = done_event(session);
    assert_eq!(
        (done["held"].as_u64(), done["children_published"].as_u64()),
        (Some(5), Some(7))
    );
    // 放回全部：五个子文件回到队列。
    assert_eq!(write_tx(session, |tx| super::resume_held(tx, None)), 5);
}

/// 等放行的长树钩子：问到时发信号，然后阻塞到测试放行并给出决定。
struct GatedPrompts {
    asked: std::sync::mpsc::Sender<LongTreePrompt>,
    release: std::sync::Mutex<std::sync::mpsc::Receiver<LongTreeDecision>>,
}

impl ParsePrompts for GatedPrompts {
    fn confirm_long_tree(&self, prompt: &LongTreePrompt) -> LongTreeDecision {
        self.asked.send(prompt.clone()).ok();
        self.release
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(30))
            .unwrap_or(LongTreeDecision::Continue)
    }

    fn ask_password(&self, _waiting: u64) -> Option<Zeroizing<String>> {
        None
    }
}

// REQ: ING-009（提醒在别的线程上等回答：期间别的树照常取任务、提交、报进度，只有这棵树的任务不取；回答到了按整棵树生效；
//       ADR-0036 D62 第 3 点）
#[test]
fn ing_009_other_trees_keep_processing_while_a_long_tree_prompt_waits() {
    let project = TestProject::new();
    let session = &project.session;
    enqueue(session, &["zip", "t1", "t2", "t3"]);
    let mut lane = tree_lane(3, 100_000);
    for subject in ["t1", "t2", "t3"] {
        lane.sizes.insert(subject.into(), text_meta(1_000));
    }
    let (asked, asked_rx) = std::sync::mpsc::channel();
    let (release, release_rx) = std::sync::mpsc::channel();
    let release = std::sync::Mutex::new(Some(release));
    // 最后一个别的树的任务（t3）结果取回时才放行、回答“暂缓”：放行之前消费循环必须已经处理完别的树，否则一直等到超时按继续。
    lane.on_next = Some(Box::new(move |subject: &str| {
        if subject == "t3"
            && let Some(release) = release.lock().unwrap().take()
        {
            let _ = release.send(LongTreeDecision::Hold);
        }
    }));
    let mut req = request(&project, None);
    req.prompts = Arc::new(GatedPrompts {
        asked,
        release: std::sync::Mutex::new(release_rx),
    });
    req.confirm_minutes = 1;
    let progress = std::sync::Mutex::new(Vec::new());
    let on_progress = |event: super::ParseProgress| progress.lock().unwrap().push(event.completed);
    req.progress = Some(&on_progress);
    super::run::execute(session, &req, &mut lane).expect("运行");
    let progress = progress.into_inner().unwrap();
    let prompt = asked_rx
        .recv_timeout(Duration::from_secs(1))
        .expect("问了一次");
    assert_eq!(prompt.document_id, "zip");
    // 别的树都处理了、报了进度；这棵树的子文件没有被派出过，回答之后整棵树暂缓。
    assert_eq!(progress, [1, 2, 3, 4]);
    assert!(
        lane.calls
            .iter()
            .all(|call| !matches!(call, Call::Submit(subject) if subject.starts_with("zip/"))),
        "{:?}",
        lane.calls
    );
    let rows = states(session);
    for subject in ["t1", "t2", "t3"] {
        assert!(rows.contains(&state(subject, "done", 1, None)), "{rows:?}");
    }
    for index in 0..3 {
        assert!(
            rows.contains(&state(&child_subject("zip", index), "held", 0, None)),
            "{rows:?}"
        );
    }
}

// REQ: ING-009（resume_held：不带文档放回本项目的全部；暂缓期间被重新解析过的文档，旧一代的 held 行不放回）
#[test]
fn ing_009_resume_held_resumes_all_latest_generation_held_tasks_only() {
    let project = TestProject::new();
    let session = &project.session;
    enqueue(session, &["a", "b"]);
    let (root_a, root_b) = (root_of(session, "a"), root_of(session, "b"));
    assert_eq!(write_tx(session, |tx| super::hold_tree(tx, &root_a)), 1);
    assert_eq!(write_tx(session, |tx| super::hold_tree(tx, &root_b)), 1);
    // a 在暂缓期间被重新解析（代次加一，模拟 `doc reparse`）。
    assert!(write_tx(session, |tx| jobs::requeue(tx, "a", 1)));
    // 全部放回：只有 b 的；a 的第 0 代不是最新一代，留在 held。
    assert_eq!(write_tx(session, |tx| super::resume_held(tx, None)), 1);
    let rows = states(session);
    assert!(rows.contains(&state("a", "held", 0, None)), "{rows:?}");
    assert!(rows.contains(&state("a", "queued", 0, None)), "{rows:?}");
    assert!(rows.contains(&state("b", "queued", 0, None)));
    assert_eq!(
        write_tx(session, |tx| super::resume_held(tx, Some(&root_a))),
        0
    );
    assert_eq!(
        session
            .db
            .read(|view| jobs::held_count(view, Some(&root_a)))
            .unwrap(),
        1
    );
}

// REQ: ING-009（非交互：parse.on_long_tree = continue 照常处理、结果里给出预计耗时；hold 直接暂缓、结果里计数；
//       都不问；confirm_minutes = 0 从不提醒也不估算；ADR-0036 D62 第 3 点）
#[test]
fn ing_009_non_interactive_prompts_continue_or_hold_by_the_configured_policy() {
    for (policy, held) in [(LongTreePolicy::Continue, 0), (LongTreePolicy::Hold, 3)] {
        let project = TestProject::new();
        let session = &project.session;
        enqueue(session, &["zip"]);
        let mut lane = tree_lane(3, 100_000);
        let outcome = run_long(
            &project,
            &mut lane,
            Arc::new(NonInteractivePrompts::new(policy)),
            1,
            None,
        );
        assert_eq!(outcome.held, held, "{policy:?}");
        assert_eq!(outcome.counts.done, 4 - held, "{policy:?}");
        let estimate = outcome.estimate.expect("有估算");
        assert_eq!((estimate.long_trees, estimate.basis), (1, "builtin"));
        // continue：全部处理完，队列为空；hold：三个子文件还排着（已暂缓），约 150 秒。
        let pending = 3 * text_unit(100_000);
        assert_eq!(
            estimate.remaining_secs,
            if held == 0 { 0 } else { wall_secs(pending, 2) }
        );
        assert_eq!(
            session
                .db
                .read(|view| jobs::held_count(view, None))
                .unwrap(),
            held
        );
    }
    // 从不提醒：不问、不暂缓、没有估算。
    let project = TestProject::new();
    enqueue(&project.session, &["zip"]);
    let mut lane = tree_lane(3, 100_000);
    let outcome = run_long(
        &project,
        &mut lane,
        Arc::new(NonInteractivePrompts::new(LongTreePolicy::Hold)),
        0,
        None,
    );
    assert_eq!((outcome.held, outcome.counts.done), (0, 4));
    assert_eq!(outcome.estimate, None);
}

// REQ: ING-009（进度：已知总数随展开增长、只增不减；剩余时间按本机速度估算、随处理减少；D68 第 6 点）
#[test]
fn ing_009_progress_total_grows_with_expansion_and_remaining_time_shrinks() {
    let project = TestProject::new();
    enqueue(&project.session, &["zip"]);
    let mut lane = tree_lane(2, 100_000);
    let seen = std::sync::Mutex::new(Vec::new());
    let progress = |event: super::ParseProgress| seen.lock().unwrap().push(event);
    run_long(
        &project,
        &mut lane,
        Arc::new(NonInteractivePrompts::new(LongTreePolicy::Continue)),
        0,
        Some(&progress),
    );
    let seen = seen.into_inner().unwrap();
    assert_eq!(
        seen.iter().map(|event| event.completed).collect::<Vec<_>>(),
        [1, 2, 3]
    );
    let totals = seen.iter().map(|event| event.total).collect::<Vec<_>>();
    assert_eq!(totals, [3, 3, 3], "根结束时两个子文件已入队");
    let unit = Models::builtin().millis_for(text_meta(100_000));
    let remaining = |tasks: u64| (tasks * unit).div_ceil(2).div_ceil(1000);
    assert_eq!(
        seen.iter()
            .map(|event| event.remaining_secs)
            .collect::<Vec<_>>(),
        [remaining(2), remaining(1), 0]
    );
}

#[test]
fn plt_019_parse_yields_between_documents_and_settles_the_current_one() {
    let project = TestProject::new();
    let session = &project.session;
    enqueue(session, &["a", "b", "c", "d", "e", "f", "g", "h"]);
    let signal = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let yield_now = Arc::clone(&signal);
    let mut lane = FakeLane::new(&[]);
    lane.capacity = 1;
    lane.on_next = Some(Box::new(move |_| {
        yield_now.store(true, std::sync::atomic::Ordering::Relaxed);
    }));
    let stop = || signal.load(std::sync::atomic::Ordering::Relaxed);
    let mut request = request(&project, None);
    request.batch_time = Some(super::ParseSlice {
        time: std::time::Duration::from_secs(1),
        stop: Some(&stop),
    });
    super::run::execute(session, &request, &mut lane).unwrap();
    let rows = states(session);
    assert_eq!(rows.iter().filter(|row| row.1 == "done").count(), 1);
    assert_eq!(rows.iter().filter(|row| row.1 == "queued").count(), 7);
}
