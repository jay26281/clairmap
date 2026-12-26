use super::*;
use crate::infra::db::OpSpec;
use crate::modules::audit::list_events;
use crate::runtime::test_support::Env;

fn command(engine: &Engine, name: &str, params: serde_json::Value) -> serde_json::Value {
    let reply = engine.run_command(name, params).unwrap();
    assert!(reply.error.is_none());
    reply.data
}

#[test]
fn plt_019_stalled_graph_slices_are_counted_again_after_any_progress() {
    let mut stalled = Stalled::default();
    for _ in 0..2 {
        for _ in 0..MAX_STALLED_SLICES {
            assert!(stalled.go_on(false, true));
        }
        assert!(stalled.go_on(true, true), "写下过东西就重新数");
    }
    for _ in 0..MAX_STALLED_SLICES {
        assert!(stalled.go_on(false, true));
    }
    assert!(!stalled.go_on(false, true), "一直写不下就停");
    assert!(
        !Stalled::default().go_on(true, false),
        "没到点就是没有可做的了"
    );
}

#[test]
fn plt_019_parse_batch_size_follows_throughput_within_the_slice_limit() {
    let millis = Duration::from_millis;
    assert_eq!(parse_batch_size(64, 64, 6, millis(2700)), 2);
    assert_eq!(parse_batch_size(2, 64, 2, millis(20)), 4);
    assert_eq!(parse_batch_size(4, 4, 4, millis(20)), 4);
    assert_eq!(parse_batch_size(4, 4, 1, millis(3000)), 1);
    assert_eq!(parse_batch_size(2, 4, 0, millis(3000)), 2);
}

#[test]
fn plt_019_until_all_only_selects_steps_with_a_runner() {
    let followup = Followup {
        until: PipelineUntil::All,
        trigger: prs::Trigger::Manual,
        no_ocr: false,
        parse_limit: None,
    };
    assert_eq!(followup.segments(), &IMPLEMENTED_SEGMENTS);
    assert!(followup.segments().contains(&PipelineSegment::Risk));
    assert!(followup.segments().contains(&PipelineSegment::Llm));
}

#[test]
fn plt_019_idle_run_and_yield_do_not_start_an_operation() {
    let env = Env::new();
    let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let engine = env.engine().with_pipeline_yield(flag.clone());
    command(&engine, "init", json!({}));
    let (_, session) = crate::commands::ingest::read_session(&engine, None).unwrap();
    let before = list_events(&session.db).unwrap().len();
    let idle = command(&engine, "pipeline.run", json!({}));
    assert_eq!(idle["caught_up"], true);
    assert_eq!(list_events(&session.db).unwrap().len(), before);

    let source = env.root().join("synthetic.txt");
    std::fs::write(&source, "测试样本·虚拟数据").unwrap();
    command(&engine, "import", json!({"paths":[source], "until":"none"}));
    let before = list_events(&session.db).unwrap().len();
    flag.store(true, Ordering::Relaxed);
    let yielded = command(&engine, "pipeline.run", json!({"segment":["index"]}));
    assert_eq!(yielded["yielded"], true);
    assert_eq!(yielded["caught_up"], false);
    assert_eq!(list_events(&session.db).unwrap().len(), before);
}

#[test]
fn plt_019_pipeline_skips_an_index_reservation_without_auditing() {
    let env = Env::new();
    let engine = env.engine();
    let source = env.root().join("synthetic.txt");
    std::fs::write(&source, "测试样本·虚拟数据").unwrap();
    command(&engine, "import", json!({"paths":[source], "until":"none"}));
    let (runtime, session) = crate::commands::ingest::read_session(&engine, None).unwrap();
    let before = list_events(&session.db).unwrap().len();
    let reservation = project::try_reserve_pipeline_index(&runtime.project_env(), &session.id)
        .unwrap()
        .unwrap();
    let busy = command(&engine, "pipeline.run", json!({"segment":["index"]}));
    assert_eq!(busy["segments"][4]["state"], "waiting_lock");
    assert_eq!(busy["segments"][4]["remaining"], 1);
    assert_eq!(list_events(&session.db).unwrap().len(), before);

    drop(reservation);
    let resumed = command(&engine, "pipeline.run", json!({"segment":["index"]}));
    assert_eq!(resumed["segments"][4]["processed"], 1);
}

#[test]
fn sch_001_pipeline_lists_and_requeues_only_selected_index_failures() {
    let env = Env::new();
    let engine = env.engine();
    let source = env.root().join("synthetic.txt");
    std::fs::write(&source, "测试样本·虚拟数据").unwrap();
    let imported = command(&engine, "import", json!({"paths":[source], "until":"none"}));
    let document = imported["items"][0]["document_id"].as_str().unwrap();
    let (_, session) = crate::commands::ingest::read_session(&engine, None).unwrap();
    session
        .db
        .write(OpSpec::new(AuditAction::SearchIndex, session.via), |tx| {
            sch::fail_pipeline_fixture(tx, document)
        })
        .unwrap();
    let result = command(
        &engine,
        "pipeline.failures",
        json!({"segment":"index", "limit":1}),
    );
    assert_eq!(result["items"][0]["reason"], "source_unavailable");
    assert_eq!(result["items"][0]["file_name"], "synthetic.txt");
    let retry = command(
        &engine,
        "pipeline.retry",
        json!({"segment":"index","doc":[document]}),
    );
    assert_eq!(retry["requeued"], 1);
    let after = command(&engine, "search.index-status", json!({}));
    assert_eq!(after["pending"], 1);
    assert_eq!(after["failed"], 0);
    assert_eq!(
        command(
            &engine,
            "pipeline.retry",
            json!({"segment":"index","all":true})
        )["requeued"],
        0
    );
}

#[test]
fn plt_019_backfill_waits_for_explicit_user_action() {
    let env = Env::new();
    let engine = env.engine();
    command(&engine, "init", json!({}));
    let (_, session) = crate::commands::ingest::read_session(&engine, None).unwrap();
    session
        .db
        .write(OpSpec::new(AuditAction::GraphProject, session.via), |tx| {
            graph::backfill_pipeline_fixture(tx)
        })
        .unwrap();
    let before = list_events(&session.db).unwrap().len();
    let output = command(&engine, "pipeline.run", json!({"segment":["graph"]}));
    assert_eq!(output["segments"][2]["state"], "waiting");
    assert_eq!(
        output["segments"][2]["waiting"][0]["condition"],
        "backfill_required"
    );
    assert_eq!(list_events(&session.db).unwrap().len(), before);
}

#[test]
fn sch_001_pipeline_keeps_the_index_batch_committed_when_interrupted() {
    let env = Env::new();
    let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let signal = flag.clone();
    let engine = env
        .engine()
        .with_interrupt(flag)
        .with_progress(move |event| {
            if matches!(event.phase, ProgressPhase::Indexing { .. }) && event.completed != 0 {
                signal.store(true, Ordering::Relaxed);
            }
        });
    let source = env.root().join("synthetic.txt");
    std::fs::write(&source, "测试样本·虚拟数据").unwrap();
    command(&engine, "import", json!({"paths":[source], "until":"none"}));
    let result = command(&engine, "pipeline.run", json!({"segment":["index"]}));
    assert_eq!(result["interrupted"], true);
    assert_eq!(result["segments"][4]["processed"], 1);
    let status = command(&engine, "search.index-status", json!({}));
    assert_eq!(status["pending"], 0);
    assert_eq!(status["failed"], 0);
}

#[test]
fn sch_001_pipeline_finishes_an_index_scan_with_no_unregistered_targets() {
    let env = Env::new();
    let engine = env.engine();
    command(&engine, "init", json!({}));
    let (_, session) = crate::commands::ingest::read_session(&engine, None).unwrap();
    session
        .db
        .write(
            OpSpec::new(AuditAction::SearchIndex, session.via),
            sch::begin_empty_index_scan,
        )
        .unwrap();
    let before = command(&engine, "pipeline.status", json!({}));
    assert_eq!(before["segments"][4]["pending"], 0);
    assert_eq!(before["caught_up"], false);
    let run = command(&engine, "pipeline.run", json!({"segment":["index"]}));
    assert_eq!(run["caught_up"], true);
    assert_eq!(
        command(&engine, "search.index-status", json!({}))["state"],
        "ready"
    );
}

#[test]
fn plt_019_status_distinguishes_queued_and_live_index_work() {
    let env = Env::new();
    let seen = std::sync::Arc::new(std::sync::Mutex::new(None));
    let engine = std::sync::Arc::new_cyclic(|weak: &std::sync::Weak<Engine>| {
        let weak = weak.clone();
        let seen = seen.clone();
        env.engine().with_progress(move |progress| {
            if matches!(progress.phase, ProgressPhase::Indexing { .. }) && progress.completed != 0 {
                let engine = weak.upgrade().unwrap();
                let status = command(&engine, "pipeline.status", json!({}));
                *seen.lock().unwrap() = Some(status["segments"][4]["state"].clone());
            }
        })
    });
    let source = env.root().join("synthetic.txt");
    std::fs::write(&source, "测试样本·虚拟资料").unwrap();
    command(&engine, "import", json!({"paths":[source], "until":"none"}));
    let (_, session) = crate::commands::ingest::read_session(&engine, None).unwrap();
    let index_state =
        || command(&engine, "pipeline.status", json!({}))["segments"][4]["state"].clone();
    assert_eq!(index_state(), "queued");

    let op = session
        .db
        .begin_op(
            OpSpec::new(AuditAction::SearchIndex, session.via)
                .target(&session.id)
                .exclusive(),
        )
        .unwrap();
    assert_eq!(index_state(), "running");
    op.finish(crate::infra::db::AuditDetail::new()).unwrap();

    assert_eq!(index_state(), "queued");
    command(&engine, "pipeline.run", json!({"segment":["index"]}));
    assert_eq!(*seen.lock().unwrap(), Some(json!("running")));
    assert_eq!(index_state(), "idle");
}

#[test]
fn plt_019_bounded_round_gives_index_a_slice_before_parse_and_honors_yield() {
    let env = Env::new();
    let signal = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let yield_now = signal.clone();
    let engine = env
        .engine()
        .with_pipeline_yield(signal)
        .with_progress(move |event| {
            if matches!(event.phase, ProgressPhase::Indexing { .. }) && event.completed > 0 {
                yield_now.store(true, Ordering::Relaxed);
            }
        });
    let source = env.root().join("synthetic.txt");
    std::fs::write(&source, "测试样本·虚拟资料").unwrap();
    command(&engine, "import", json!({"paths":[source], "until":"none"}));
    let result = command(&engine, "pipeline.run", json!({"budget_secs":5}));
    assert_eq!(result["segments"][4]["processed"], 1);
    assert_eq!(result["segments"][0]["processed"], 0);
    assert_eq!(result["yielded"], true);
}

#[test]
fn plt_019_grf_008_index_progresses_with_risk_backlog() {
    let env = Env::new();
    let signal = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let engine = env
        .engine()
        .with_pipeline_yield(signal.clone())
        .with_progress(move |event| {
            if matches!(event.phase, ProgressPhase::Indexing { .. }) && event.completed > 0 {
                signal.store(true, Ordering::Relaxed);
            }
        });
    let source = env.root().join("synthetic.txt");
    std::fs::write(&source, "测试样本·虚拟资料").unwrap();
    let imported = command(&engine, "import", json!({"paths":[source], "until":"none"}));
    let id = imported["items"][0]["document_id"].as_str().unwrap();
    let (_, session) = crate::commands::ingest::read_session(&engine, None).unwrap();
    session
        .db
        .write(OpSpec::new(AuditAction::GraphProject, session.via), |tx| {
            rsk::enqueue_document(tx, id, "projection")
        })
        .unwrap();
    let report = command(
        &engine,
        "pipeline.run",
        json!({"segment":["risk","index"],"budget_secs":5}),
    );
    let segments = report["segments"].as_array().unwrap();
    let segment = |name| segments.iter().find(|row| row["segment"] == name).unwrap();
    assert_eq!(segment("index")["processed"], 1);
    assert_eq!(segment("risk")["remaining"], 1);
    assert_eq!(report["yielded"], true);
}

#[test]
fn plt_019_grf_008_catchup_flushes_risk_tail_after_index_advances() {
    let env = Env::new();
    let progress = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let observed = std::sync::Arc::clone(&progress);
    let engine = env.engine().with_progress(move |event| {
        if event.completed == 0 {
            return;
        }
        let phase = match event.phase {
            ProgressPhase::AssessingRisk { .. } => "risk",
            ProgressPhase::Indexing { .. } => "index",
            _ => return,
        };
        observed.lock().unwrap().push(phase);
    });
    let source = env.root().join("synthetic.txt");
    let body = "测试样本·虚拟资料。巡检地址 192.0.2.23:8443/tcp";
    std::fs::write(&source, body).unwrap();
    let imported = command(&engine, "import", json!({"paths":[source], "until":"none"}));
    let id = imported["items"][0]["document_id"].as_str().unwrap();
    let (_, session) = crate::commands::ingest::read_session(&engine, None).unwrap();
    graph::stage_paragraphs(&session, id, 0, false, &[body]);
    let report = command(
        &engine,
        "pipeline.run",
        json!({"segment":["extract","graph","risk","index"]}),
    );
    let segments = report["segments"].as_array().unwrap();
    let segment = |name| segments.iter().find(|row| row["segment"] == name).unwrap();
    assert_eq!(segment("graph")["processed"], 1);
    assert_eq!(segment("risk")["processed"], 1);
    assert_eq!(segment("risk")["remaining"], 0);
    let progress = progress.lock().unwrap();
    assert_eq!(progress.first(), Some(&"index"));
    assert!(progress.contains(&"risk"));
}

#[test]
fn plt_019_cooperative_resume_takes_the_next_stage_after_yield() {
    let env = Env::new();
    let signal = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let yield_now = signal.clone();
    let engine = env.engine().with_pipeline_yield(yield_now).with_progress({
        let signal = signal.clone();
        move |event| {
            if matches!(
                event.phase,
                ProgressPhase::Indexing { .. } | ProgressPhase::Projecting { .. }
            ) && event.completed > 0
            {
                signal.store(true, Ordering::Relaxed);
            }
        }
    });
    let source = env.root().join("first.txt");
    let body = "测试样本·虚拟资料。节点 192.0.2.23 端口 8443/tcp";
    std::fs::write(&source, body).unwrap();
    let imported = command(&engine, "import", json!({"paths":[source], "until":"none"}));
    let document = imported["items"][0]["document_id"].as_str().unwrap();
    let (_, session) = crate::commands::ingest::read_session(&engine, None).unwrap();
    graph::stage_paragraphs(&session, document, 0, false, &[body]);
    command(&engine, "pipeline.run", json!({"segment":["extract"]}));

    let selected = json!({"segment":["graph","index"]});
    let first = command(&engine, "pipeline.run", selected.clone());
    assert_eq!(first["yielded"], true);
    assert_eq!(first["segments"][2]["processed"], 0);
    assert!(first["segments"][4]["processed"].as_u64().unwrap() > 0);

    let source = env.root().join("second.txt");
    std::fs::write(&source, "测试样本·另有索引待办").unwrap();
    command(&engine, "import", json!({"paths":[source], "until":"none"}));
    signal.store(false, Ordering::Relaxed);
    let second = command(&engine, "pipeline.run", selected);
    assert_eq!(second["yielded"], true);
    assert_eq!(second["segments"][2]["processed"], 1);
    assert_eq!(second["segments"][4]["processed"], 0);
    assert!(second["segments"][4]["remaining"].as_u64().unwrap() > 0);
}

#[test]
fn plt_019_budgeted_pipeline_yields_to_a_database_writer() {
    let env = Env::new();
    let engine = env.engine();
    let source = env.root().join("synthetic.txt");
    std::fs::write(&source, "测试样本·虚拟资料").unwrap();
    command(&engine, "import", json!({"paths":[source], "until":"none"}));
    let (_, session) = crate::commands::ingest::read_session(&engine, None).unwrap();
    let (locked, wait) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel();
    let (result, took) = std::thread::scope(|scope| {
        scope.spawn(|| {
            session
                .db
                .write(
                    OpSpec::new(AuditAction::SearchIndex, session.via),
                    move |_| {
                        locked.send(()).unwrap();
                        let _ = released.recv_timeout(Duration::from_secs(10));
                        Ok::<_, SqlError>(())
                    },
                )
                .unwrap();
        });
        wait.recv_timeout(Duration::from_secs(10)).unwrap();
        let started = Instant::now();
        let result =
            engine.run_command("pipeline.run", json!({"segment":["index"],"budget_secs":3}));
        let took = started.elapsed();
        let _ = release.send(());
        (result, took)
    });
    let result = result.unwrap().data;
    assert_eq!(result["segments"][4]["state"], "waiting_lock");
    assert_eq!(result["segments"][4]["processed"], 0);
    assert!(took < Duration::from_secs(5), "{took:?}");
}

/// 图谱里排着 `count` 份资料，抽取都做完了。
fn queue_graph_documents(engine: &Engine, count: u32) {
    let (_, session) = crate::commands::ingest::read_session(engine, None).unwrap();
    for n in 0..count {
        let body = format!("测试样本·虚拟数据 {n}。巡检地址 192.0.2.{n}:8443/tcp");
        let note = command(engine, "note.add", json!({"text":body, "no_parse":true}));
        let id = note["document_id"].as_str().unwrap();
        graph::stage_paragraphs(&session, id, 1, false, &[&body]);
    }
    command(engine, "pipeline.run", json!({"segment":["extract"]}));
}

fn processed(report: &serde_json::Value, name: &str) -> u64 {
    let segments = report["segments"].as_array().unwrap();
    let row = segments.iter().find(|row| row["segment"] == name).unwrap();
    row["processed"].as_u64().unwrap()
}

// 桌面后台每轮 30 秒，旧项目上光算一遍状态就能超过 30 秒。
#[test]
fn plt_019_slow_opening_does_not_eat_the_budget() {
    let env = Env::new();
    let engine = env.engine();
    queue_graph_documents(&engine, 6);
    let report = with_slow_opening(Duration::from_millis(1200), || {
        command(
            &engine,
            "pipeline.run",
            json!({"segment":["graph","risk"],"budget_secs":1}),
        )
    });
    assert!(processed(&report, "graph") > 0, "{report}");
}

// 机器忙到什么都来不及做，每轮也要往前走一批，多跑几轮就能做完。
#[test]
fn plt_019_grf_008_every_budgeted_run_finishes_at_least_one_batch() {
    let env = Env::new();
    let engine = env.engine();
    queue_graph_documents(&engine, 6);
    let run = || {
        with_test_budget(|| {
            end_test_budget();
            with_expired_slices(|| command(&engine, "pipeline.run", json!({"budget_secs":3600})))
        })
    };
    let first = run();
    assert_eq!(
        processed(&first, "graph"),
        4,
        "一批 4 份，做完就停：{first}"
    );
    assert_eq!(first["budget_reached"], true);
    let mut runs = 1;
    while command(&engine, "pipeline.status", json!({}))["caught_up"] != true {
        let next = run();
        let moved: u64 = ["graph", "risk", "index"]
            .iter()
            .map(|name| processed(&next, name))
            .sum();
        runs += 1;
        assert!(moved > 0 || next["caught_up"] == true, "空跑一轮：{next}");
        assert!(runs < 20, "{next}");
    }
}

#[test]
fn plt_019_stop_and_yield_do_not_wait_for_the_guaranteed_batch() {
    // 开头还没算完就叫停或要让行：一批也不做。
    for stop in [true, false] {
        let env = Env::new();
        queue_graph_documents(&env.engine(), 6);
        let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let engine = if stop {
            env.engine().with_interrupt(flag)
        } else {
            env.engine().with_pipeline_yield(flag)
        };
        let report = with_slow_opening(Duration::from_millis(1200), || {
            command(&engine, "pipeline.run", json!({"budget_secs":1}))
        });
        for name in ["graph", "risk", "index"] {
            assert_eq!(processed(&report, name), 0, "{report}");
        }
        assert_eq!(report[if stop { "interrupted" } else { "yielded" }], true);
    }
    // 预算已经到点，保底的一批做到一半要让行：做完手上这一批就停，不接着做后面的段。
    let env = Env::new();
    let signal = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let raise = signal.clone();
    let engine = env
        .engine()
        .with_pipeline_yield(signal.clone())
        .with_progress(move |event| {
            if matches!(event.phase, ProgressPhase::Projecting { .. }) && event.completed > 0 {
                raise.store(true, Ordering::Relaxed);
            }
        });
    queue_graph_documents(&engine, 6);
    signal.store(false, Ordering::Relaxed);
    let report = with_test_budget(|| {
        end_test_budget();
        with_expired_slices(|| {
            command(
                &engine,
                "pipeline.run",
                json!({"segment":["graph","risk"],"budget_secs":3600}),
            )
        })
    });
    assert_eq!(processed(&report, "graph"), 4, "{report}");
    assert_eq!(processed(&report, "risk"), 0, "{report}");
    assert_eq!(report["yielded"], true);
}
