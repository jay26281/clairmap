use super::literal::*;

#[test]
fn sch_001_literal_tokens_and_overlapping_utf8_windows() {
    let query = "密碼 AND *";
    assert!(valid(query));
    assert!(!valid("\r\n"));
    assert!(!valid(&"密".repeat(257)));
    assert_eq!(phrase("A *"), "\"u000061 u000020 u00002a\"");
    let text = format!("{}Ab中文", "字".repeat(8191));
    let (end, next) = window(&text);
    assert!(find(&text[..end], "aB中文").is_none());
    let next = next.unwrap();
    let found = find(&text[next..], "aB中文").unwrap();
    assert_eq!(&text[next + found.start..next + found.end], "Ab中文");
}

use crate::modules::project;
use crate::{Engine, runtime::test_support::Env};
use serde_json::{Value, json};
use std::time::Duration;

fn ok(engine: &Engine, name: &str, params: Value) -> Value {
    let reply = engine
        .run_command(name, params)
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    assert!(reply.error.is_none(), "{name}: {:?}", reply.error);
    reply.data
}

/// 自动维护只尽力跑一小段；验证命中前显式结清夹具产生的待办。
fn complete_index(engine: &Engine, params: Value) {
    let run = ok(engine, "search.index-run", params);
    assert_eq!(run["index"]["state"], "ready");
    assert_eq!(run["remaining"], 0, "测试夹具的索引待办尚未结清");
}

#[test]
fn sch_001_project_searches_metadata_and_note_without_parsing_and_masks() {
    let env = Env::new();
    let engine = env.engine();
    assert_eq!(
        ok(&engine, "search.index-status", json!({}))["state"],
        "ready"
    );
    let file = env.root().join("两字_A.B_资料.txt");
    let body = "秘密 `A.B` **笔记**";
    std::fs::write(&file, body).unwrap();
    ok(
        &engine,
        "import",
        json!({"paths": [file], "source": "现场两字", "no_parse": true}),
    );
    ok(
        &engine,
        "import",
        json!({"paths": [file], "source": "现场两字", "no_parse": true}),
    );
    let added = ok(
        &engine,
        "note.add",
        json!({"text": body, "source": "访谈两字", "no_parse": true}),
    );
    complete_index(&engine, json!({}));
    let data = ok(&engine, "search.text", json!({"query": "两字"}));
    assert_eq!(data["projects"][0]["state"], "searched");
    assert_eq!(data["hits"].as_array().unwrap().len(), 3);
    let data = ok(
        &engine,
        "search.text",
        json!({"query": "a.b", "doc": added["document_id"], "limit": 1}),
    );
    assert_eq!(data["more"], true);
    assert_eq!(data["projects"][0]["no_effective_ir"], true);
    let data = ok(
        &engine,
        "search.text",
        json!({"query": "`a.b`", "mask": true}),
    );
    let hits = data["hits"].as_array().unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0]["kind"], "note_text");
    for key in ["match", "excerpt", "locator"] {
        assert!(hits[0].get(key).is_none());
    }
    let no_match = ok(&engine, "search.text", json!({"query": "A*B"}));
    assert!(no_match["hits"].as_array().unwrap().is_empty());
    assert_eq!(no_match["more"], false);
}

#[test]
fn sec_005_sec_006_search_encrypted_pages_wal_and_shadow_tables() {
    use crate::infra::db::{AuditDetail, OpSpec};
    use clairmap_contracts::audit::AuditAction;
    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let id = project::current(&runtime.global, None).unwrap().record.id;
    let session = project::open_session_for_write(&runtime.project_env(), &id).unwrap();
    let canary = "fixture-plaintext-83102-KEY";
    crate::modules::note::add_note(&session, canary, &Default::default()).unwrap();
    super::index_run(
        &session,
        clairmap_contracts::search::IndexMode::Auto,
        false,
        std::time::Instant::now() + Duration::from_secs(10),
        None,
    )
    .unwrap();
    let tokens = encode(canary);
    let paid = ok(&engine, "search.text", json!({"query": canary}));
    assert_eq!(paid["hits"].as_array().unwrap().len(), 1);
    assert!(
        session
            .db
            .read(
                |v| v.query_opt("SELECT literal FROM sch_fts LIMIT 1", &[], |r| r
                    .get_opt_text(0))
            )
            .unwrap()
            .unwrap()
            .is_none()
    );
    let wal = session.dir.join("project.db-wal");
    assert!(std::fs::metadata(&wal).unwrap().len() > 0);
    let check = |path| {
        let bytes = std::fs::read(path).unwrap();
        assert!(!bytes.windows(canary.len()).any(|w| w == canary.as_bytes()));
        assert!(!bytes.windows(tokens.len()).any(|w| w == tokens.as_bytes()));
        assert!(!bytes.starts_with(b"SQLite format 3\0"));
    };
    check(wal);
    session.db.checkpoint_truncate().unwrap();
    check(session.dir.join("project.db"));
    let log = ok(&engine, "log.query", json!({"project": id}));
    assert!(!log.to_string().contains(canary));
    let before = crate::modules::audit::list_events(&session.db)
        .unwrap()
        .len();
    ok(&engine, "search.text", json!({"query": canary}));
    assert_eq!(
        crate::modules::audit::list_events(&session.db)
            .unwrap()
            .len(),
        before
    );
    // 解析前亦可搜；文档墓碑是权威，不能被旧发布的窗口覆盖。
    let doc = paid["hits"][0]["document_id"].as_str().unwrap();
    crate::modules::ingest::search_tombstone_fixture(
        &session.db,
        OpSpec::new(AuditAction::Import, session.via).detail(AuditDetail::new()),
        doc,
    )
    .unwrap();
    assert!(
        ok(&engine, "search.text", json!({"query": canary}))["hits"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn sch_001_prj_006_archive_maintenance_reserves_before_open_and_can_resume() {
    let env = Env::new();
    let engine = env.engine();
    let created = ok(
        &engine,
        "project.create",
        json!({"company_name": "星河测试公司", "short_name": "星河测试"}),
    );
    let id = created["id"].as_str().unwrap();
    ok(
        &engine,
        "note.add",
        json!({"text": "归档以上", "project": id, "no_parse": true}),
    );
    let runtime = engine.runtime().unwrap();
    let lock = project::LifecycleLock::acquire(&env.data_dir(), Duration::from_secs(1)).unwrap();
    let (_, reservation) =
        project::reserve_search_index(&runtime.project_env(), id, &lock).unwrap();
    drop(lock);
    let error = engine
        .run_command("project.archive", json!({"project": id}))
        .unwrap_err();
    assert_eq!(error.code, clairmap_contracts::cli::ErrorCode::Conflict);
    drop(reservation);
    ok(&engine, "project.archive", json!({"project": id}));
    let lock = project::LifecycleLock::acquire(&env.data_dir(), Duration::from_secs(1)).unwrap();
    let (_, reservation) =
        project::reserve_search_index(&runtime.project_env(), id, &lock).unwrap();
    drop(lock);
    let error = engine
        .run_command("project.unarchive", json!({"project": id}))
        .unwrap_err();
    assert_eq!(error.code, clairmap_contracts::cli::ErrorCode::Conflict);
    drop(reservation);
    complete_index(&engine, json!({"project": id, "rebuild": true}));
    let text = ok(
        &engine,
        "search.text",
        json!({"query": "归档", "project": id}),
    );
    assert_eq!(text["hits"].as_array().unwrap().len(), 1);
}

#[test]
fn sch_001_ing_001_nte_001_prs_011_search_real_worker_text_and_binary_strings() {
    let Some(worker) = std::env::var_os("CLAIRMAP_TEST_WORKER_EXE")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_file())
    else {
        eprintln!("跳过：没有设置 CLAIRMAP_TEST_WORKER_EXE");
        return;
    };
    real_worker(worker, None);
}

#[test]
fn sch_001_prs_010_search_real_worker_ocr_text() {
    let (Some(worker), Some(models)) = (
        std::env::var_os("CLAIRMAP_TEST_WORKER_EXE")
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_file()),
        std::env::var_os("CLAIRMAP_OCR_MODELS").map(std::path::PathBuf::from),
    ) else {
        eprintln!("跳过：没有真实 worker 或 OCR 模型");
        return;
    };
    real_worker(worker, Some(&models));
}

fn real_worker(worker: std::path::PathBuf, models: Option<&std::path::Path>) {
    use crate::infra::sandbox::{
        self, OcrRun,
        pool::{Broker, BrokerOptions},
    };
    use crate::modules::{
        ingest::test_support::{ids_of, vault_of},
        parse,
    };
    use clairmap_contracts::{
        config::{SandboxConfig, SandboxLevel},
        system::MinLevelSource,
    };
    let env = Env::new();
    let engine = env.engine();
    let install = tempfile::tempdir().unwrap();
    let runtime_dir = install.path().join("runtime");
    std::fs::create_dir(&runtime_dir).unwrap();
    std::fs::copy(worker, sandbox::worker_exe(&runtime_dir)).unwrap();
    if let Some(models) = models {
        let target = runtime_dir.join(clairmap_contracts::ocr::MODEL_DIR);
        std::fs::create_dir(&target).unwrap();
        for model in clairmap_contracts::ocr::MODELS {
            std::fs::copy(models.join(model.file), target.join(model.file)).unwrap();
        }
    }
    clairmap_platform::sandbox::grant_runtime_dir(&runtime_dir, sandbox::RUNTIME_CAPABILITY)
        .unwrap();
    let txt = env.root().join("report.txt");
    let bin = env.root().join("payload.bin");
    std::fs::write(&txt, "测试两字成词").unwrap();
    let mut unknown = vec![0, 0x13, 0x37, 0, 0xff, 1];
    unknown.extend_from_slice(b"synthetic binary marker QZ1048");
    unknown.extend_from_slice(&[0, 0x7f, 1, 2]);
    std::fs::write(&bin, unknown).unwrap();
    let mut paths = vec![txt, bin];
    if models.is_some() {
        let png = env.root().join("capture.png");
        std::fs::write(
            &png,
            include_bytes!("../../../../clairmap-worker/tests/data/image/ocr-lines.png"),
        )
        .unwrap();
        paths.push(png);
    }
    ok(&engine, "import", json!({"paths": paths, "no_parse": true}));
    ok(
        &engine,
        "note.add",
        json!({"text": "原笔记 **模板**", "no_parse": true}),
    );
    let runtime = engine.runtime().unwrap();
    let id = project::current(&runtime.global, None).unwrap().record.id;
    let session = project::open_session_for_write(&runtime.project_env(), &id).unwrap();
    let dirs = sandbox::InstallDirs {
        program_dir: install.path().to_path_buf(),
        runtime_dir,
    };
    let config = SandboxConfig {
        min_level: SandboxLevel::L0,
        workers: 2,
        memory_mb: 512,
        timeout_secs: 120,
        max_output_mb: 16,
    };
    let data_dir = env.data_dir();
    let key_dir = env.key_dir();
    let request = parse::ParseRequest {
        trigger: parse::Trigger::Manual,
        limit: None,
        run: sandbox::RunContext {
            paths: dirs.paths(&data_dir, &key_dir),
            project_dir: &session.dir,
            config: &config,
            ocr: OcrRun {
                enabled: models.is_some(),
                threads: 2,
            },
        },
        min_level_source: MinLevelSource::Default,
        state_probe: None,
        progress: None,
        prompts: engine.parse_prompts(Default::default()),
        confirm_minutes: 0,
        fault: None,
    };
    let vault = vault_of(&session);
    let ids = ids_of(&session);
    let inputs = parse::SessionInputs::new(&session.db);
    std::thread::scope(|scope| {
        let mut broker = Broker::with_options(
            scope,
            BrokerOptions {
                auto_register_wer: false,
                ..Default::default()
            },
        );
        parse::run_parse(&session, &request, &vault, &ids, &inputs, &mut broker).expect("真实解析");
    });
    complete_index(&engine, json!({}));
    let body = |q| {
        ok(&engine, "search.text", json!({"query": q}))["hits"]
            .as_array()
            .unwrap()
            .iter()
            .any(|hit| hit["kind"] == "body")
    };
    assert!(body("两字"));
    assert!(body("QZ1048"));
    assert!(body("模板"));
    if models.is_some() {
        assert!(body("FICTIONAL"));
    }
}

/// 使用真实发布事务的窄回归：只替换 worker 的输入，不绕过任务条件提交或 IR 存储。
#[test]
fn sch_001_search_keeps_success_across_blocked_and_replaces_on_empty_success() {
    use crate::infra::{
        db::{OpSpec, SqlError},
        jobs::{self, JobKind},
        sandbox::{
            AttemptOutcome, StagedBlocks, StagedIr,
            validate::{AcceptedBlock, AcceptedHead},
        },
    };
    use crate::modules::parse;
    use clairmap_contracts::{
        audit::AuditAction,
        ir::{BlockKind, Locator, ParserInfo, TextOrigin},
        worker::{AttemptResult, DoneStats},
    };
    let env = Env::new();
    let engine = env.engine();
    let note = ok(
        &engine,
        "note.add",
        json!({"text": "两字随手记", "no_parse": true}),
    );
    let id = note["document_id"].as_str().unwrap();
    let runtime = engine.runtime().unwrap();
    let project_id = project::current(&runtime.global, None).unwrap().record.id;
    let session = project::open_session_for_write(&runtime.project_env(), &project_id).unwrap();
    let publish = |generation, result, blocks: Vec<AcceptedBlock>| {
        let mut ir = StagedIr {
            head: AcceptedHead {
                sha256: "00".repeat(32),
                size: 10,
                detected: "text".into(),
                declared_extension: None,
                extension_mismatch: false,
                encoding: None,
                parser: ParserInfo {
                    id: "clairmap.text".into(),
                    version: "1".into(),
                },
            },
            stats: DoneStats {
                blocks: blocks.len() as u32,
                ..Default::default()
            },
            quality: vec![],
            blocks: StagedBlocks::Memory(blocks),
            children: vec![],
            external_refs: vec![],
        };
        let outcome = AttemptOutcome::bare(result, None);
        session
            .db
            .write(OpSpec::new(AuditAction::Parse, session.via), |tx| {
                if generation > 0 {
                    jobs::enqueue_once(tx, JobKind::Parse, id, generation)?;
                }
                let task = jobs::claim_next(
                    tx,
                    "0190aaaa-0000-7000-8000-000000000002",
                    &Default::default(),
                )?
                .ok_or_else(|| SqlError::row_shape(0))?;
                jobs::finish(tx, &task, &outcome)?;
                if result == AttemptResult::Done {
                    parse::commit_staged(tx, &task, &outcome, &mut ir)
                } else {
                    parse::commit_blocked(tx, &task, &outcome, &mut ir)
                }
            })
            .unwrap();
    };
    let block = |text| AcceptedBlock {
        index: 0,
        id: format!("blk_{}", "a".repeat(32)),
        parent: None,
        kind: BlockKind::KeyValue {
            key: "app.user".into(),
        },
        text,
        locator: Locator {
            line_start: Some(7),
            sheet: Some("fixture-sheet".into()),
            ..Default::default()
        },
        hidden: None,
        origin: TextOrigin::Native,
        confidence: None,
    };
    publish(
        0,
        AttemptResult::Done,
        vec![block(format!("{}中英文：Ab.C", "字".repeat(8191)))],
    );
    complete_index(&engine, json!({}));
    let search = |q: &str| ok(&engine, "search.text", json!({"query": q}));
    assert_eq!(search("中英文：ab.c")["hits"].as_array().unwrap().len(), 1);
    assert_eq!(search("app.user")["hits"][0]["field"], "key");
    let masked = ok(
        &engine,
        "search.text",
        json!({"query": "中英文", "mask": true}),
    );
    assert_eq!(masked["hits"][0]["location"]["line_start"], 7);
    assert!(!masked.to_string().contains("fixture-sheet"));
    publish(
        1,
        AttemptResult::Blocked,
        vec![block("阻塞没有替换".into())],
    );
    assert_eq!(search("中英文")["hits"].as_array().unwrap().len(), 1);
    assert!(search("阻塞")["hits"].as_array().unwrap().is_empty());
    publish(2, AttemptResult::Done, vec![]);
    let stale = search("中英文");
    assert_eq!(stale["projects"][0]["state"], "lagging");
    assert!(stale["hits"].as_array().unwrap().is_empty());
    complete_index(&engine, json!({}));
    assert_eq!(search("随手记")["hits"][0]["kind"], "note_text");
    assert!(search("中英文")["hits"].as_array().unwrap().is_empty());
}

#[test]
fn sch_001_search_crash_requeues_and_never_exposes_an_unpublished_window() {
    use super::store::{self, Progress, Window};
    use crate::infra::{
        db::{OpSpec, SqlError},
        jobs::{self, JobKind},
    };
    use clairmap_contracts::{
        audit::AuditAction,
        search::{IndexMode, SearchField},
    };
    let project = crate::modules::ingest::test_support::TestProject::new();
    let session = &project.session;
    let added =
        crate::modules::note::add_note(session, "测试恢复索引", &Default::default()).unwrap();
    let op = session
        .db
        .begin_op(
            OpSpec::new(AuditAction::SearchIndex, session.via)
                .target(&project.project_id)
                .exclusive(),
        )
        .unwrap();
    let task = op
        .write(|tx| {
            jobs::claim_next_excluding(tx, op.id(), &[JobKind::Index], &Default::default(), &[])
        })
        .unwrap()
        .unwrap();
    let target = session
        .db
        .read(|view| store::target(view, &task))
        .unwrap()
        .unwrap();
    assert_eq!(task.subject_id, added.document_id);
    op.write(|tx| {
        let build = store::id()?;
        store::insert(
            tx,
            &target,
            &build,
            &Window {
                field: SearchField::FileName,
                source: "fixture".into(),
                version: String::new(),
                ordinal: 0,
                start: 0,
                end: 9,
                note: None,
                tokens: encode("不可见"),
            },
        )?;
        store::update(
            tx,
            &target,
            Some(&build),
            Some(&Progress {
                proof: "obsolete-fixture".into(),
                wrote: true,
                ..Default::default()
            }),
            "pending",
        )?;
        Ok::<_, SqlError>(())
    })
    .unwrap();
    let engine = project.env.engine();
    let hits = || {
        ok(&engine, "search.text", json!({"query": "不可见"}))["hits"]
            .as_array()
            .unwrap()
            .len()
    };
    assert_eq!(hits(), 0);
    op.simulate_crash();
    let fresh = project.open_session();
    let result = super::index_run(
        &fresh,
        IndexMode::Continue,
        false,
        std::time::Instant::now() + Duration::from_secs(10),
        None,
    )
    .unwrap();
    assert_eq!(result.remaining, 0);
    assert_eq!(hits(), 0);
    assert_eq!(
        ok(&engine, "search.text", json!({"query": "恢复"}))["hits"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn sch_001_prj_006_search_maintenance_consumes_pending_note_in_an_archived_project() {
    let env = Env::new();
    let engine = env.engine();
    let made = ok(
        &engine,
        "project.create",
        json!({
            "company_name": "合成测试公司", "short_name": "合成搜索"
        }),
    );
    let id = made["id"].as_str().expect("项目 ID");
    let runtime = engine.runtime().expect("打开运行时");
    let session = project::open_session_for_write(&runtime.project_env(), id).expect("打开项目");
    crate::modules::note::add_note(&session, "索引测试", &Default::default()).expect("随手记");
    assert!(session.db.read(super::status).expect("覆盖状态").pending > 0);
    drop(session);
    ok(&engine, "project.archive", json!({"project": id}));
    let result = ok(&engine, "search.index-run", json!({"project": id}));
    assert_eq!(result["remaining"], 0);
    assert_eq!(result["indexed"], 1);
    let session = project::open_session_for_read(&runtime.project_env(), id).expect("读取项目");
    let hits = session
        .db
        .read(|view| {
            view.query_i64(
                "SELECT count(*) FROM sch_fts WHERE sch_fts MATCH ?1",
                &["\"u007d22 u005f15\"".into()],
            )
        })
        .expect("词元计数");
    assert_eq!(hits, 1);
}

fn new_search_project(engine: &Engine, name: &str) -> String {
    ok(
        engine,
        "project.create",
        json!({"company_name": name, "short_name": name}),
    )["id"]
        .as_str()
        .expect("项目 ID")
        .to_owned()
}

#[test]
fn prj_010_sch_001_search_all_merges_project_ranks_and_checks_each_mask() {
    use crate::modules::audit::list_events;
    use clairmap_contracts::audit::Via;
    let env = Env::new();
    let engine = env.engine();
    let first = new_search_project(&engine, "合成甲项目");
    let second = new_search_project(&engine, "合成乙项目");
    let mut projects = [first, second];
    projects.sort();
    let [first, second] = projects;
    let query = "合成词九八七";
    for (id, texts) in [
        (&first, ["合成词九八七甲一", "合成词九八七甲二"]),
        (&second, ["合成词九八七乙一", "合成词九八七乙二"]),
    ] {
        for text in texts {
            ok(
                &engine,
                "note.add",
                json!({"project": id, "text": text, "no_parse": true}),
            );
        }
        complete_index(&engine, json!({"project": id}));
    }
    ok(
        &engine,
        "project.config-set",
        json!({"project": second, "key": "display.mask_secrets", "value": "true"}),
    );
    ok(&engine, "project.archive", json!({"project": second}));
    ok(&engine, "project.use", json!({"project": first}));
    let runtime = engine.runtime().unwrap();
    let before = list_events(&runtime.global).unwrap().len();
    let local = ok(
        &engine,
        "search.text",
        json!({"query": query, "all_projects": false}),
    );
    let local_hits = local["hits"].as_array().unwrap();
    assert_eq!(local_hits.len(), 2);
    assert_eq!(local_hits[0]["project_id"], first);
    let denied = env
        .engine()
        .with_via(Via::Mcp)
        .run_command("search.text", json!({"query": query, "all_projects": true}))
        .unwrap_err();
    assert_eq!(denied.code, clairmap_contracts::cli::ErrorCode::Denied);
    assert_eq!(list_events(&runtime.global).unwrap().len(), before);
    // 界面的跨项目开关（M3，用户 2026-12-09 定）与 CLI 一样可用。
    let from_gui = env
        .engine()
        .with_via(Via::Gui)
        .run_command("search.text", json!({"query": query, "all_projects": true}));
    if let Err(error) = &from_gui {
        assert_ne!(
            error.code,
            clairmap_contracts::cli::ErrorCode::Denied,
            "界面入口不应被拒绝"
        );
    }
    let before = list_events(&runtime.global).unwrap().len();

    let result = ok(
        &engine,
        "search.text",
        json!({"query": query, "all_projects": true, "limit": 3}),
    );
    assert_eq!(result["scope"], "all_projects");
    assert_eq!(result["projects"].as_array().unwrap().len(), 3);
    let hits = result["hits"].as_array().unwrap();
    assert_eq!(hits.len(), 3);
    assert_eq!(hits[0]["document_id"], local_hits[0]["document_id"]);
    assert_eq!(hits[1]["project_id"], second);
    assert_eq!(hits[2]["document_id"], local_hits[1]["document_id"]);
    assert!(hits[0].get("excerpt").is_some());
    assert_eq!(hits[1]["masked"], true);
    for key in ["excerpt", "match", "locator"] {
        assert!(hits[1].get(key).is_none());
    }
    assert_eq!(result["more"], true);
    assert_eq!(
        project::current(&runtime.global, None).unwrap().record.id,
        first
    );

    let events = list_events(&runtime.global).unwrap();
    let search_events: Vec<_> = events[before..]
        .iter()
        .filter(|e| e.action == "search_all")
        .collect();
    assert_eq!(search_events.len(), 2);
    let [begin, done] = search_events.as_slice() else {
        unreachable!()
    };
    assert!(begin.target.is_none() && done.target.is_none());
    let begin = begin.detail.as_ref().unwrap();
    let done = done.detail.as_ref().unwrap();
    assert_eq!(begin, &json!({"phase": "begin", "op_id": done["op_id"]}));
    assert!(begin["op_id"].as_str().is_some());
    assert_eq!(
        done,
        &json!({"phase": "done", "op_id": begin["op_id"],
        "attempted": 3, "completed": 3, "not_visited": 0, "incomplete": 0,
        "hits": 3, "truncated": false})
    );
    assert!(!begin.to_string().contains(query) && !done.to_string().contains(query));
    let logs = ok(
        &engine,
        "log.query",
        json!({"project": second, "action": ["reveal", "search_all"]}),
    );
    assert_eq!(logs["total"], 0);
}

#[test]
fn prj_010_search_all_reports_locked_unopenable_and_unbuilt_projects() {
    let env = Env::new();
    let engine = env.engine();
    let locked = new_search_project(&engine, "锁定夹具");
    let broken = new_search_project(&engine, "无法打开夹具");
    let unbuilt = new_search_project(&engine, "未补建夹具");
    let excluded = new_search_project(&engine, "未授权夹具");
    let runtime = engine.runtime().unwrap();
    for (id, file) in [
        (&locked, "project.key"),
        (&broken, project::PROJECT_DB_FILE),
    ] {
        let dir = project::project_dir(&env.data_dir(), id);
        std::fs::rename(dir.join(file), dir.join("fixture-withheld")).unwrap();
    }
    {
        let session = project::open_session_for_write(&runtime.project_env(), &unbuilt).unwrap();
        session
            .db
            .write(
                crate::infra::db::OpSpec::new(
                    clairmap_contracts::audit::AuditAction::SearchIndex,
                    session.via,
                ),
                |tx| {
                    tx.execute(
                        "UPDATE sch_state SET phase = 'unbuilt' WHERE key = 'index'",
                        &[],
                    )?;
                    Ok::<_, crate::infra::db::SqlError>(())
                },
            )
            .unwrap();
    }
    project::set_state_for_tests(&runtime.global, &excluded, project::ProjectState::Creating)
        .unwrap();
    let reply = engine
        .run_command(
            "search.text",
            json!({"query": "缺口", "all_projects": true}),
        )
        .unwrap();
    assert_eq!(
        reply.error.unwrap().code,
        clairmap_contracts::cli::ErrorCode::Partial
    );
    let projects = reply.data["projects"].as_array().unwrap();
    let row = |id: &str| projects.iter().find(|p| p["project_id"] == id).unwrap();
    assert_eq!(row(&locked)["state"], "unavailable");
    assert_eq!(row(&locked)["reason"], "locked");
    assert_eq!(row(&broken)["reason"], "cannot_open");
    assert_eq!(row(&unbuilt)["state"], "unbuilt");
    assert!(projects.iter().all(|p| p["project_id"] != excluded));
    assert!(reply.data.get("more").is_none());
    assert_eq!(reply.data["not_visited_projects"], 0);
    assert_eq!(
        ok(&engine, "search.index-status", json!({"project": unbuilt}))["state"],
        "unbuilt"
    );
}

#[test]
fn prj_010_search_all_does_not_release_data_if_audit_cannot_finish() {
    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    ok(
        &engine,
        "note.add",
        json!({"text":"合成测试内容", "no_parse": true}),
    );
    complete_index(&engine, json!({}));
    assert_eq!(
        ok(&engine, "search.text", json!({"query":"合成测试内容"}))["hits"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    // xtask-allow(R1): 仅在测试库对成功收尾注入审计故障，不读取审计表。
    runtime.global.tamper_for_tests("CREATE TRIGGER sch_test_audit_fail BEFORE INSERT ON aud_event WHEN NEW.action = 'search_all' AND json_extract(NEW.detail, '$.phase') = 'done' BEGIN SELECT RAISE(ABORT, 'test audit failure'); END;").unwrap();
    let error = engine
        .run_command(
            "search.text",
            json!({"query": "合成测试内容", "all_projects": true}),
        )
        .unwrap_err();
    assert_eq!(error.code, clairmap_contracts::cli::ErrorCode::Internal);
    assert!(!error.message.contains("合成测试内容"));
    let events: Vec<_> = crate::modules::audit::list_events(&runtime.global)
        .unwrap()
        .into_iter()
        .filter(|e| e.action == "search_all")
        .collect();
    assert_eq!(events.len(), 2);
    let begin = events[0].detail.as_ref().unwrap();
    let failed = events[1].detail.as_ref().unwrap();
    assert_eq!(begin["phase"], "begin");
    assert_eq!(failed["phase"], "failed");
    assert_eq!(failed["op_id"], begin["op_id"]);
    assert_eq!(failed["error_class"], "audit_error");
}

#[test]
fn prj_010_search_all_counts_projects_not_visited_when_budget_is_spent() {
    let env = Env::new();
    let engine = env.engine();
    new_search_project(&engine, "预算夹具");
    let runtime = engine.runtime().unwrap();
    let mut budget = super::WorkBudget::new(std::time::Instant::now());
    let (data, partial) = super::search_all(
        &runtime.project_env(),
        engine.env(),
        "样例",
        50,
        false,
        &mut budget,
    )
    .unwrap();
    assert!(partial && data.truncated);
    assert_eq!(data.not_visited_projects, 2);
    assert!(data.projects.is_empty() && data.hits.is_empty());
    assert_eq!(data.more, None);
}
