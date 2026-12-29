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
                        // 拿住的时间远超下面的上限：陪着等锁的话一定超。
                        let _ = released.recv_timeout(Duration::from_secs(60));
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
    assert!(took < Duration::from_secs(30), "{took:?}");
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
    loop {
        let before = command(&engine, "pipeline.status", json!({}));
        if before["caught_up"] == true {
            break;
        }
        let next = run();
        // 索引的一批可能只结清一条过时的登记，或只写进半份：有进展，份数是 0。它看的是最后推得完。
        let due = [2, 3]
            .iter()
            .any(|at| before["segments"][*at]["pending"] != 0);
        let moved = processed(&next, "graph") + processed(&next, "risk");
        runs += 1;
        assert!(moved > 0 || !due, "空跑一轮：{before} {next}");
        assert!(runs < 40, "{next}");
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

// 前台等着写的时候，后台算状态算到哪一步都能停下，一份也不做；接着再跑，照样做完。
#[test]
fn plt_019_status_gives_way_at_every_step_and_writes_nothing() {
    use std::cell::Cell;
    let env = Env::new();
    let engine = env.engine();
    queue_graph_documents(&engine, 6);
    let (_, session) = crate::commands::ingest::read_session(&engine, None).unwrap();
    let events = list_events(&session.db).unwrap().len();
    // 第 `at` 次问要不要让行时说要。返回一共问了几次，与有没有算完。
    let stop_at = |at: u32| {
        let asked = Cell::new(0);
        let stop = || {
            asked.set(asked.get() + 1);
            asked.get() == at
        };
        let (_, status) = snapshot(&engine, None, true, &stop, None).unwrap();
        (asked.get(), status.is_some())
    };
    let (steps, finished) = stop_at(0);
    assert!(finished);
    // 各段之前各问一次，几处大的查询之间再问。
    assert!(steps as usize > IMPLEMENTED_SEGMENTS.len() + 3, "{steps}");
    for at in 1..=steps {
        assert_eq!(stop_at(at), (at, false));
    }
    assert_eq!(list_events(&session.db).unwrap().len(), events);
}

#[test]
fn plt_019_yielding_run_skips_the_closing_status_and_resumes_to_the_same_result() {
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
    let opening = command(&env.engine(), "pipeline.status", json!({}));
    let run = || {
        signal.store(false, Ordering::Relaxed);
        command(&engine, "pipeline.run", json!({"segment":["graph","risk"]}))
    };
    let row = |report: &serde_json::Value, name: &str| {
        let segments = report["segments"].as_array().unwrap();
        segments
            .iter()
            .find(|row| row["segment"] == name)
            .unwrap()
            .clone()
    };
    let settled = TEST_SETTLED.get();
    let first = with_expired_slices(run);
    assert_eq!(first["yielded"], true);
    assert_eq!(first["caught_up"], false);
    assert_eq!(TEST_SETTLED.get() - settled, 1, "只有开头那一遍：{first}");
    // 做过的段报做完手上那一批时的数，没动过的段照开头的报。
    let graph = row(&first, "graph");
    assert_eq!(graph["processed"], 4, "{first}");
    assert_eq!(graph["remaining"], 2, "{first}");
    assert_eq!(graph["state"], "queued", "{first}");
    for name in ["parse", "extract", "graph", "risk", "index"] {
        let waiting = |report: &serde_json::Value| row(report, name).get("waiting").cloned();
        assert_eq!(waiting(&first), waiting(&opening), "{name} {first}");
    }
    assert_eq!(
        first["segments"].as_array().unwrap().len(),
        IMPLEMENTED_SEGMENTS.len()
    );
    // 前台连着点，后台一次也没做成；停手以后照样推完。
    signal.store(true, Ordering::Relaxed);
    let settled = TEST_SETTLED.get();
    for _ in 0..20 {
        let report = command(&engine, "pipeline.run", json!({"budget_secs":30}));
        assert_eq!(
            (&report["yielded"], processed(&report, "graph")),
            (&json!(true), 0)
        );
    }
    assert_eq!(TEST_SETTLED.get(), settled, "开头一问就让");
    for _ in 0..20 {
        let report = run();
        if report["yielded"] == false {
            break;
        }
        // 图谱刚做成几份，风险又有了活：没来得及数，也不报空闲。
        if processed(&report, "graph") > 0 && processed(&report, "risk") == 0 {
            assert_ne!(row(&report, "risk")["state"], "idle", "{report}");
        }
    }
    let settled = command(&env.engine(), "pipeline.status", json!({}));
    for name in ["graph", "risk"] {
        let done = row(&settled, name);
        assert_eq!(
            (&done["pending"], &done["done"]),
            (&json!(0), &json!(6)),
            "{settled}"
        );
    }
}

// 步与步之间不问，只靠打断正在跑的那条查询，也停得下来；没人要就照常算完。
#[test]
fn plt_019_status_gives_way_inside_a_query() {
    let env = Env::new();
    let engine = env.engine();
    queue_graph_documents(&engine, 6);
    for wanted in [true, false] {
        let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(wanted));
        let (_, status) = snapshot(&engine, None, true, &|| false, Some(&flag)).unwrap();
        assert_eq!(status.is_none(), wanted);
    }
}

// 开工前读人工决定时要让行：什么也不做，各段照开头的状态报。
#[test]
fn plt_019_run_gives_way_while_reading_registered_decisions() {
    use std::cell::Cell;
    let env = Env::new();
    let engine = env.engine();
    let params = graph::sample_graph_command(&engine, "create");
    command(&engine, "entity.create", params);
    let (_, session) = crate::commands::ingest::read_session(&engine, None).unwrap();
    let read = |at: u32| {
        let asked = Cell::new(0);
        let before = crate::commands::registered::Before::read_unless(&session, &|| {
            asked.set(asked.get() + 1);
            asked.get() == at
        })
        .unwrap();
        (asked.get(), before.is_some())
    };
    let (steps, finished) = read(0);
    assert!(finished && steps >= 4, "{steps}");
    for at in 1..=steps {
        assert_eq!(read(at), (at, false));
    }
}

// 动过的段做完了手上的，还有在等的：照实写在等，不写成空闲。
#[test]
fn plt_019_yielded_rows_keep_what_they_are_waiting_for() {
    let env = Env::new();
    let engine = env.engine();
    queue_graph_documents(&engine, 1);
    let opening = || {
        let (_, status) = snapshot(&engine, None, true, &|| false, None).unwrap();
        let mut rows = status.unwrap().status.segments;
        for row in &mut rows {
            row.waiting = vec![WaitCount {
                condition: WaitCondition::RulesChanged,
                count: 3,
            }];
        }
        rows
    };
    let settle = |processed, remaining, state| {
        let mut rows = IMPLEMENTED_SEGMENTS.map(|segment| SegmentRun {
            processed,
            remaining,
            state,
            ..untouched(segment)
        });
        carry(&mut rows, opening());
        let row = rows
            .into_iter()
            .find(|row| row.segment == PipelineSegment::Graph)
            .unwrap();
        assert_eq!(row.waiting.len(), 1);
        (row.remaining, row.state)
    };
    use SegmentState::{Idle, Queued, Waiting, WaitingLock};
    assert_eq!(settle(4, 0, Idle), (0, Waiting));
    assert_eq!(settle(4, 2, Idle), (2, Queued));
    assert_eq!(settle(0, 0, Idle), (1, Queued));
    assert_eq!(settle(0, 0, WaitingLock), (1, WaitingLock));

    // 图谱做成了 4 份，没动过的风险不照开头的报空闲；图谱没动过，就照开头的报。
    for (processed, expected) in [(4, Queued), (0, Idle)] {
        let mut before = opening();
        let mut rows = IMPLEMENTED_SEGMENTS.map(|segment| SegmentRun {
            state: Idle,
            ..untouched(segment)
        });
        for (row, before) in rows.iter_mut().zip(&mut before) {
            before.waiting.clear();
            before.pending = 0;
            before.state = Idle;
            if row.segment == PipelineSegment::Graph {
                row.processed = processed;
            }
        }
        carry(&mut rows, before);
        assert_eq!(rows[3].segment, PipelineSegment::Risk);
        assert_eq!(rows[3].state, expected);
    }
}
