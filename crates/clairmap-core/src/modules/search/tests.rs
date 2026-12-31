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
        Duration::from_secs(10),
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
        batch_time: None,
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
fn sch_001_prv_003_search_keeps_success_across_blocked_and_replaces_on_empty_success() {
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
        ir::{BlockKind, HiddenReason, Locator, ParserInfo, TextOrigin},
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
                markdown_tables: None,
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
    let mut hit = block(format!("{}中英文：Ab.C", "字".repeat(8191)));
    hit.index = 1;
    hit.hidden = Some(HiddenReason::Revision);
    let neighbor = |index, text: &str| AcceptedBlock {
        index,
        id: format!("blk_{index:032x}"),
        kind: BlockKind::Paragraph,
        hidden: Some(HiddenReason::Revision),
        ..block(text.to_owned())
    };
    publish(
        0,
        AttemptResult::Done,
        vec![neighbor(0, "修订前段"), hit, neighbor(2, "修订后段")],
    );
    complete_index(&engine, json!({}));
    let search = |q: &str| ok(&engine, "search.text", json!({"query": q}));
    assert_eq!(search("中英文：ab.c")["hits"].as_array().unwrap().len(), 1);
    let deleted = search("中英文");
    assert_eq!(deleted["hits"][0]["hidden"], "revision");
    assert_eq!(
        deleted["hits"][0]["context"],
        json!({"before":"修订前段","after":"修订后段"})
    );
    assert_eq!(search("app.user")["hits"][0]["field"], "key");
    let key_query = json!({"document":id,"generation":0,"block":format!("blk_{}", "a".repeat(32)),
                           "field":"key_value_key","start":4,"end":8});
    let locate_key = || ok(&engine, "doc.locate", key_query.clone());
    let key = locate_key();
    assert_eq!(key["state"], "exact");
    assert_eq!(key["windows"][0]["excerpt"]["text"], "app.user");
    assert_eq!(key["windows"][0]["ranges"][0], json!({"start":4,"end":8}));
    let body_query = json!({"document":id,"generation":0,"block":format!("blk_{}", "a".repeat(32)),
                            "field":"text","start":8191*3,"end":8191*3+9});
    let mut invalid = body_query.clone();
    invalid["start"] = json!(8191 * 3 + 1);
    assert!(
        engine
            .run_command("doc.locate", invalid)
            .is_err_and(|e| e.code == clairmap_contracts::cli::ErrorCode::Usage)
    );
    let masked = ok(
        &engine,
        "search.text",
        json!({"query": "中英文", "mask": true}),
    );
    assert_eq!(masked["hits"][0]["location"]["line_start"], 7);
    assert!(masked["hits"][0].get("context").is_none());
    assert!(!masked.to_string().contains("fixture-sheet"));
    publish(
        1,
        AttemptResult::Blocked,
        vec![block("阻塞没有替换".into())],
    );
    assert_eq!(search("中英文")["hits"].as_array().unwrap().len(), 1);
    assert!(search("阻塞")["hits"].as_array().unwrap().is_empty());
    assert_eq!(locate_key()["state"], "exact");
    let body = ok(&engine, "doc.locate", body_query);
    assert_eq!(body["location"]["generation"], 0);
    assert_eq!(body["state"], "exact");
    assert_eq!(body["projection"]["state"], "pending");
    publish(2, AttemptResult::Done, vec![]);
    let old = locate_key();
    assert_eq!(old["state"], "superseded");
    assert_eq!(old["windows"], json!([]));
    let stale = search("中英文");
    assert_eq!(stale["projects"][0]["state"], "lagging");
    assert!(stale["hits"].as_array().unwrap().is_empty());
    complete_index(&engine, json!({}));
    assert_eq!(search("随手记")["hits"][0]["kind"], "note_text");
    assert!(search("中英文")["hits"].as_array().unwrap().is_empty());
}

#[test]
fn sch_001_project_text_context_stays_in_the_table_row_and_bounds_utf8() {
    use crate::modules::ingest::test_support::TestProject;
    use clairmap_contracts::ir::BlockKind;
    let project = TestProject::new();
    let engine = project.env.engine();
    let doc = ok(
        &engine,
        "note.add",
        json!({"text":"表格检索夹具","no_parse":true}),
    )["document_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let long = "字".repeat(100);
    let cell = |row, column, text| {
        (
            Some(0),
            BlockKind::TableCell {
                row,
                column,
                row_span: 1,
                col_span: 1,
            },
            text,
        )
    };
    crate::modules::graph::stage_model_blocks(
        &project.session,
        &doc,
        1,
        false,
        &[
            (
                None,
                BlockKind::Table {
                    rows: 2,
                    columns: 3,
                },
                "",
            ),
            cell(0, 0, long.as_str()),
            cell(0, 1, "同一行命中"),
            cell(0, 2, "同一行右侧"),
            cell(1, 0, "另一行"),
        ],
    );
    complete_index(&engine, json!({}));
    let result = crate::test_support::ReadDeadline::Unbounded.with(|| {
        ok(
            &engine,
            "search.project-text",
            json!({"document":doc, "query":"行命中"}),
        )
    });
    let context = &result["hits"][0]["context"];
    assert_eq!(context["before"].as_str().unwrap().len(), 255);
    assert_eq!(context["after"], "同一行右侧");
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
        Duration::from_secs(10),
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
fn prj_010_sch_002_equal_content_ids_keep_each_projects_search_and_graph_evidence() {
    use crate::modules::graph;
    use crate::test_support::without_cross_project_search_deadline;
    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let projects = ["同内容甲项目", "同内容乙项目"].map(|name| new_search_project(&engine, name));
    let path = env.root().join("同内容夹具.txt");
    let body = "跨库同内容定位节点 192.0.2.42";
    std::fs::write(&path, body).unwrap();
    let fixture = projects.each_ref().map(|id| {
        let imported = ok(&engine, "import", json!({"project":id,"paths":[path],"no_parse":true}));
        let doc = imported["items"][0]["document_id"].as_str().unwrap().to_owned();
        let session = project::open_session_for_write(&runtime.project_env(), id).unwrap();
        graph::stage_paragraphs(&session, &doc, 0, false, &[body]);
        graph::with_test_run_budget(Duration::from_secs(600), || {
            ok(&engine, "extract.run", json!({"project":id}));
        });
        complete_index(&engine, json!({"project":id}));
        let mentions = ok(&engine, "mention.list", json!({"project":id,"doc":doc,"entity_type":"ip"}));
        assert_eq!(mentions["items"].as_array().unwrap().len(), 1);
        let mention = &mentions["items"][0];
        let located = ok(&engine, "doc.locate", json!({
            "project":id,"document":doc,"generation":0,"block":mention["block_id"],"field":"text","limit":8
        }));
        assert_eq!(located["state"], "exact");
        assert_eq!(located["location"]["project_id"], *id);
        assert_eq!(located["location"]["block_id"], mention["block_id"]);
        assert_eq!(located["mentions"][0]["mention_id"], mention["id"]);
        assert_eq!(located["entities"].as_array().unwrap().len(), 1);
        (doc, mention["block_id"].clone(), mention["id"].clone(), located["entities"][0]["id"].clone())
    });
    assert_eq!(fixture[0].1, fixture[1].1);
    assert_eq!(fixture[0].2, fixture[1].2);
    assert_ne!(fixture[0].3, fixture[1].3);

    for command in ["search.text", "search.filter"] {
        let reply = without_cross_project_search_deadline(|| {
            ok(
                &engine,
                command,
                json!({"query":"跨库同内容定位节点","all_projects":true}),
            )
        });
        let hits = reply["hits"].as_array().unwrap();
        assert_eq!(hits.len(), 2);
        for (project, (doc, _, _, _)) in projects.iter().zip(&fixture) {
            assert_eq!(
                hits.iter()
                    .filter(|hit| hit["project_id"] == *project
                        && hit["document_id"] == *doc
                        && hit["location"]["type"] == "block")
                    .count(),
                1
            );
        }
    }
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

    // 负载高时时间预算会让跨项目检索只完成一部分；这里只验证合并与遮挡。
    let result = crate::test_support::without_cross_project_search_deadline(|| {
        ok(
            &engine,
            "search.text",
            json!({"query": query, "all_projects": true, "limit": 3}),
        )
    });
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

#[test]
fn sch_002_filter_checks_more_than_top_k_and_preserves_exact_origin() {
    use crate::test_support::ReadDeadline;

    let env = Env::new();
    let engine = env.engine();
    let good = ok(
        &engine,
        "note.add",
        json!({"text": "首测🔎常见词", "source": "允许来源", "no_parse": true}),
    );
    for n in 0..25 {
        ok(
            &engine,
            "note.add",
            json!({"text": format!("常见词：{n}"), "source": "其它来源", "no_parse": true}),
        );
    }
    complete_index(&engine, json!({}));
    let output = ReadDeadline::Unbounded.with(|| {
        ok(
            &engine,
            "search.filter",
            json!({"query": "常见词", "source": "允许来源", "limit": 1}),
        )
    });
    assert_eq!(output["hits"].as_array().unwrap().len(), 1);
    let hit = &output["hits"][0];
    assert_eq!(hit["document_id"], good["document_id"]);
    assert_eq!(hit["match"], json!({"start": 10, "end": 19}));
    assert_eq!(hit["location"]["range"], hit["match"]);
    assert_eq!(hit["location"]["type"], "note");
    assert_eq!(output["more"], false);

    let file = env.root().join("原文.txt");
    std::fs::write(&file, "虚构文件").unwrap();
    for source in ["符合来源", "其它常见词来源"] {
        ok(
            &engine,
            "import",
            json!({"paths": [file], "source": source, "no_parse": true}),
        );
    }
    complete_index(&engine, json!({}));
    let output = ReadDeadline::Unbounded.with(|| {
        ok(
            &engine,
            "search.filter",
            json!({"query": "常见词", "source": "符合来源"}),
        )
    });
    assert!(output["hits"].as_array().unwrap().is_empty());
    assert_eq!(output["more"], false);
}

#[test]
fn sch_002_document_cursor_binds_filters_project_and_revisions() {
    use clairmap_contracts::cli::ErrorCode;
    let env = Env::new();
    let engine = env.engine();
    for n in 0..3 {
        ok(
            &engine,
            "note.add",
            json!({"text": format!("虚构夹具 {n}"), "source": "Lab", "category": "business_data", "no_parse": true}),
        );
    }
    let p = json!({"kind": "note", "source": "LAB", "category": "business_data", "limit": 1, "file_type": ["-"], "parse_state": ["pending"]});
    let first = ok(&engine, "search.filter", p.clone());
    let cursor = first["next_cursor"].as_str().unwrap();
    let mut p2 = p.clone();
    p2["cursor"] = json!(cursor);
    p2["source"] = json!("lab");
    let second = ok(&engine, "search.filter", p2.clone());
    assert!(
        first["documents"][0]["document_id"].as_str()
            < second["documents"][0]["document_id"].as_str()
    );
    assert!(first["projects"][0].get("index").is_none());
    assert_eq!(first["projects"][0]["category_available"], true);
    let code = |params| {
        engine
            .run_command("search.filter", params)
            .unwrap_err()
            .code
    };
    let mut bad = p2.clone();
    bad["source"] = json!("elsewhere");
    assert_eq!(code(bad), ErrorCode::Usage);
    let mut bad = p2.clone();
    bad["category"] = json!("uncategorized");
    assert_eq!(code(bad), ErrorCode::Usage);
    let mut bad = p2.clone();
    bad["cursor"] = json!(format!("A{cursor}"));
    assert_eq!(code(bad), ErrorCode::Usage);
    ok(
        &engine,
        "note.add",
        json!({"text": "新事实", "no_parse": true}),
    );
    assert_eq!(code(p2), ErrorCode::Conflict);
}

#[test]
fn sch_002_filter_source_and_import_time_are_one_active_provenance() {
    use crate::infra::db::{OpSpec, SqlError};
    use clairmap_contracts::audit::AuditAction;
    let env = Env::new();
    let engine = env.engine();
    let file = env.root().join("假资料.CSV");
    std::fs::write(&file, "虚构夹具").unwrap();
    for source in ["early fixture", "late fixture"] {
        ok(
            &engine,
            "import",
            json!({"paths": [file], "source": source, "no_parse": true}),
        );
    }
    let runtime = engine.runtime().unwrap();
    let project = project::current(&runtime.global, None).unwrap().record.id;
    let session = project::open_session_for_write(&runtime.project_env(), &project).unwrap();
    // xtask-allow(R1): 测试夹具固定两个已导入出处的创建时间，避免计时竞争。
    session.db.write(OpSpec::new(AuditAction::Import, runtime.project_env().via), |tx| {
        // xtask-allow(R1): 仅给隔离测试库写入合成事实，不是产品读路径。
        tx.execute("UPDATE ing_provenance SET created_hlc = CASE WHEN source = 'early fixture' THEN 65536000 ELSE 131072000 END", &[])?;
        Ok::<_, SqlError>(())
    }).unwrap();
    let base = json!({"file_type": [".CSV"], "imported_from": "1970-01-01T00:00:02Z", "imported_until": "1970-01-01T00:00:03Z"});
    let mut params = base.clone();
    params["source"] = json!("Early Fixture");
    let data = ok(&engine, "search.filter", params);
    assert!(data["documents"].as_array().unwrap().is_empty());
    let mut params = base.clone();
    params["source"] = json!("LATE fixture");
    let data = ok(&engine, "search.filter", params);
    assert_eq!(data["documents"][0]["imported_ms"], 2_000);
    let mut params = base;
    params["imported_from"] = json!("1970-01-01T00:00:01Z");
    params["imported_until"] = json!("1970-01-01T00:00:02Z");
    params["source"] = json!("late fixture");
    assert!(
        ok(&engine, "search.filter", params)["documents"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn sch_002_prj_010_cross_project_filter_returns_full_hits_only_after_global_audit() {
    use crate::test_support::without_cross_project_search_deadline;
    use clairmap_contracts::{audit::Via, cli::ErrorCode};
    let env = Env::new();
    let engine = env.engine();
    let archive = new_search_project(&engine, "组合检索归档");
    let current = new_search_project(&engine, "组合检索当前");
    ok(
        &engine,
        "note.add",
        json!({"project": archive, "text":"合成跨库匹配", "source":"演示输入", "category":"business_data", "no_parse":true}),
    );
    ok(
        &engine,
        "note.add",
        json!({"project": current, "text":"合成跨库排除", "category":"config_code", "no_parse":true}),
    );
    complete_index(&engine, json!({"project": archive}));
    complete_index(&engine, json!({"project": current}));
    ok(&engine, "project.archive", json!({"project": archive}));
    let params = json!({"query": "合成跨库", "all_projects": true, "kind": "note", "category": "business_data"});
    let gui = env.engine().with_via(Via::Gui);
    let data = without_cross_project_search_deadline(|| ok(&gui, "search.filter", params.clone()));
    assert_eq!(data["scope"], "all_projects");
    assert_eq!(data["hits"].as_array().unwrap().len(), 1);
    assert!(data["projects"].as_array().unwrap().iter().any(|project| {
        project["project_id"] == current && project["category_available"] == true
    }));
    assert_eq!(data["hits"][0]["project_id"], archive);
    assert_eq!(data["hits"][0]["location"]["type"], "note");
    assert_eq!(data["hits"][0]["excerpt"]["text"], "合成跨库匹配");
    assert_eq!(
        env.engine()
            .with_via(Via::Mcp)
            .run_command("search.filter", params.clone())
            .unwrap_err()
            .code,
        ErrorCode::Denied
    );
    let runtime = engine.runtime().unwrap();
    // xtask-allow(R1): 在测试库注入全局审计收尾故障。
    runtime.global.tamper_for_tests("CREATE TRIGGER sch_filter_audit_fail BEFORE INSERT ON aud_event WHEN NEW.action = 'search_all' AND json_extract(NEW.detail, '$.phase') = 'done' BEGIN SELECT RAISE(ABORT, 'fixture'); END;").unwrap();
    let failure =
        without_cross_project_search_deadline(|| engine.run_command("search.filter", params))
            .unwrap_err();
    assert_eq!(failure.code, ErrorCode::Internal);
    assert!(!failure.message.contains("合成跨库"));
}

/// 仅测密文 SQLCipher 元数据和核心分页，不生成对象、任务或图夹具。
#[test]
#[ignore = "规模试验：显式运行，不作延迟门槛"]
fn sch_002_bench_sparse_document_filter_100k() {
    use crate::infra::db::{OpSpec, SqlError};
    use clairmap_contracts::audit::AuditAction;
    use std::time::Instant;

    const NUMBERS: &str = "WITH digit(n) AS (VALUES(0),(1),(2),(3),(4),(5),(6),(7),(8),(9)), nums(i) AS \
        (SELECT a.n + 10*b.n + 100*c.n + 1000*d.n + 10000*e.n FROM digit a,digit b,digit c,digit d,digit e)";
    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let project = project::current(&runtime.global, None).unwrap().record.id;
    let session = project::open_session_for_write(&runtime.project_env(), &project).unwrap();
    let start = Instant::now();
    // xtask-allow(R1): 只在测试库批量装入等形的虚构资料与出处；只测纯读分页。
    session.db.write(OpSpec::new(AuditAction::Import, session.via), |tx| {
        let client = tx.client_id().to_owned();
        // xtask-allow(R1): 仅给隔离测试库写入合成事实，不是产品读路径。
        tx.execute(&format!("{NUMBERS} INSERT INTO ing_document(document_id,object_id,sha256,size,created_by,created_hlc) \
           SELECT printf('doc_%032x',i),printf('%064x',i),printf('%064x',i),0,?1,65536 FROM nums"), &[(&client).into()])?;
        // xtask-allow(R1): 仅给隔离测试库写入合成事实，不是产品读路径。
        tx.execute(&format!("{NUMBERS} INSERT INTO ing_provenance(provenance_id,batch_id,document_id,method,ordinal,file_name,source,created_by,created_hlc) \
           SELECT printf('prv_%032x',i),'fixture',printf('doc_%032x',i),'file',i,'fixture.csv',\
           case when i%10000=0 then 'eligible' else 'other' end,?1,65536 FROM nums"), &[(&client).into()])?;
        Ok::<_, SqlError>(())
    }).unwrap();
    let setup_ms = start.elapsed().as_millis();
    let mut params = json!({"source":"eligible", "file_type":["csv"], "limit":50});
    let mut durations = Vec::new();
    let mut hits = 0;
    let mut empty = 0;
    loop {
        let start = Instant::now();
        let data = ok(&engine, "search.filter", params.clone());
        durations.push(start.elapsed().as_millis());
        let rows = data["documents"].as_array().unwrap();
        empty += usize::from(rows.is_empty());
        hits += rows.len();
        if data["next_cursor"].is_null() {
            break;
        }
        assert!(durations.len() < 150, "分页没有推进");
        params["cursor"] = data["next_cursor"].clone();
    }
    assert_eq!(hits, 10);
    assert!(empty > 0);
    durations.sort_unstable();
    println!(
        "setup_ms={setup_ms} rows=100000 hits={hits} pages={} empty_pages={empty} total_ms={} p50_ms={} p95_ms={} max_ms={}",
        durations.len(),
        durations.iter().sum::<u128>(),
        durations[durations.len() / 2],
        durations[(durations.len() * 95).div_ceil(100) - 1],
        durations.last().unwrap()
    );
}

#[test]
fn prv_004_locates_late_block_and_reads_first_page_of_large_document() {
    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let id = project::current(&runtime.global, None).unwrap().record.id;
    let session = project::open_session_for_write(&runtime.project_env(), &id).unwrap();
    let path = env.root().join("合成大日志.txt");
    std::fs::write(&path, "固定测试输入").unwrap();
    let imported = ok(&engine, "import", json!({"paths":[path],"no_parse":true}));
    let document = imported["items"][0]["document_id"].as_str().unwrap();
    let block = "合成测试日志 ".repeat(100);
    let mut rows = vec![block.as_str(); 12_500];
    rows[12_000] = "靠后的定位块";
    crate::modules::graph::stage_paragraphs(&session, document, 0, false, &rows);

    let detail = ok(&engine, "doc.show", json!({"document":document}));
    assert_eq!(detail["parse"]["blocks"], 12_500);
    assert!(detail.get("content").is_none());
    let first = ok(
        &engine,
        "doc.show",
        json!({"document":document,"content":true,"limit":2}),
    );
    assert_eq!(first["content"]["page"]["total"], 12_500);
    assert_eq!(first["content"]["blocks"].as_array().unwrap().len(), 2);

    let last = ok(
        &engine,
        "doc.show",
        json!({"document":document,"content":true,"offset":12_000,"limit":1}),
    );
    let located = ok(
        &engine,
        "doc.locate",
        json!({
            "document":document,"block":last["content"]["blocks"][0]["id"],"generation":0,"field":"text"
        }),
    );
    assert_eq!(located["location"]["block_seq"], 12_000);
    assert_eq!(located["state"], "exact");
    assert!(located["windows"][0]["excerpt"]["text"] == "靠后的定位块");
}

#[test]
fn sch_001_project_text_uses_rare_group_before_common_noise() {
    use crate::test_support::ReadDeadline;
    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let id = project::current(&runtime.global, None).unwrap().record.id;
    let session = project::open_session_for_write(&runtime.project_env(), &id).unwrap();
    let publish = |name: &str, blocks: &[&str]| {
        let path = env.root().join(name);
        std::fs::write(&path, name).unwrap();
        let imported = ok(&engine, "import", json!({"paths":[path],"no_parse":true}));
        let document = imported["items"][0]["document_id"].as_str().unwrap();
        crate::modules::graph::stage_paragraphs(&session, document, 0, false, blocks);
        complete_index(&engine, json!({}));
        document.to_owned()
    };
    let target = publish("目标.txt", &["QA4rare 用于记录", "密码示例"]);
    let bounded = publish("单份上限.txt", &["有限窗口 虚构文本"; 9]);
    let single = ReadDeadline::Unbounded.with(|| {
        ok(
            &engine,
            "search.project-text",
            json!({"query":"有限窗口","document":bounded}),
        )
    });
    assert_eq!(single["hits"].as_array().unwrap().len(), 8);
    assert_eq!(single["truncated"], true);
    assert_eq!(
        single["truncation_reasons"],
        json!(["per_document_window_limit"])
    );
    assert!(single.get("next_cursor").is_none());
    // 较新的普通词命中会占满原先按 OR 倒序读取的候选额度。
    publish("普通.txt", &["password 合成示例"; 240]);
    let result = ReadDeadline::Unbounded.with(|| {
        ok(
            &engine,
            "search.project-text",
            json!({"query":"口令 QA4rare"}),
        )
    });
    let hits = result["hits"].as_array().unwrap();
    assert!(!hits.is_empty());
    assert!(
        hits.iter()
            .all(|hit| hit["location"]["document_id"] == target)
    );
    assert_eq!(result["coverage"]["budget"], false);
    let partial = ReadDeadline::Unbounded.with(|| {
        ok(
            &engine,
            "search.project-text",
            json!({"query":"口令","limit":1}),
        )
    });
    assert_eq!(partial["coverage"]["budget"], true);
    assert_eq!(partial["truncated"], true);
    assert_eq!(
        partial["truncation_reasons"],
        json!(["per_document_window_limit", "total_limit"])
    );
    assert_eq!(partial["hits"].as_array().unwrap().len(), 1);
    assert!(partial["next_cursor"].is_string());
}

#[test]
fn sch_002_filter_cursor_survives_idle_operation_but_not_intermediate_commit() {
    use crate::infra::db::{OpSpec, SqlError};
    use clairmap_contracts::{audit::AuditAction, cli::ErrorCode};
    let env = Env::new();
    let engine = env.engine();
    let runtime = engine.runtime().unwrap();
    let id = project::current(&runtime.global, None).unwrap().record.id;
    let session = project::open_session_for_write(&runtime.project_env(), &id).unwrap();
    for text in ["分页样本甲", "分页样本乙", "分页样本丙"] {
        ok(&engine, "note.add", json!({"text":text,"no_parse":true}));
    }
    let operation = session
        .db
        .begin_op(OpSpec::new(AuditAction::SearchIndex, session.via))
        .unwrap();
    let first = ok(&engine, "search.filter", json!({"kind":"note","limit":1}));
    assert!(first["next_cursor"].is_string());
    let next = json!({"kind":"note","limit":1,"cursor":first["next_cursor"]});
    let second = ok(&engine, "search.filter", next.clone());
    assert_ne!(
        first["documents"][0]["document_id"],
        second["documents"][0]["document_id"]
    );
    let limited = crate::test_support::ReadDeadline::Expired
        .with(|| ok(&engine, "search.filter", next.clone()));
    assert_eq!(limited["projects"][0]["budget"], true);
    assert_eq!(limited["truncated"], true);
    assert_eq!(limited["next_cursor"], next["cursor"]);
    // 长操作中间提交不追加审计事件，但会推进写事务修订。
    operation.write(|_| Ok::<_, SqlError>(())).unwrap();
    let error = engine
        .run_command("search.filter", next)
        .expect_err("写入后游标应失效");
    assert_eq!(error.code, ErrorCode::Conflict);
}
