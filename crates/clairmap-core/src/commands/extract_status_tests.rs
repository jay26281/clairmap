//! 抽取状态的快路径与每次完整装配的对照。

use super::*;
use crate::infra::db::{Db, OpSpec, SqlError, Tx, meta_set};
use crate::modules::extract::RulesetOptions;
use crate::modules::project;
use clairmap_contracts::rulepack::RelaxLevel;
use zeroize::Zeroizing;

const PACK_ID: &str = "example.a4-e2e";
const MODEL_DICT: &str = "clairmap.model-dictionary.person";
const BLOCKED_DOC: &str = "doc_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const SOURCE_DICT: &str = r#"
format_version = 1
id = "example.status"
name = "虚构的状态测试词典"
version = "1.0.0"
kind = "keywords"
produces = "department"
[[entries]]
key = "综合事务组"
"#;

fn write<T>(db: &Db, f: impl FnOnce(&mut Tx<'_>) -> Result<T, SqlError>) -> T {
    db.write(OpSpec::new(AuditAction::RuleChange, Via::Cli), f)
        .expect("提交测试用的规则输入")
}

fn set_pack_source(db: &Db, source: &str) {
    // 保留登记摘要，复现快照实值变了、登记摘要仍相同的旧库。
    write(db, |tx| {
        tx.execute(
            // xtask-allow(R1): 造登记摘要与实际包不一致的旧库
            "UPDATE ext_rule_pack SET enabled=1, source=?1 WHERE pack_id=?2",
            &[source.into(), PACK_ID.into()],
        )
    });
}

fn set_dictionary(db: &Db, global: bool, source: &str) {
    let table = if global {
        "ext_dictionary"
    } else {
        "ext_project_dict"
    };
    write(db, |tx| {
        let client = tx.client_id().to_owned();
        tx.execute(
            &format!(
                "INSERT INTO {table}(dict_id, version, kind, digest, source, signed, enabled,
                created_by, created_hlc) VALUES ('example.status','1.0.0','keywords',
                ?1,?2,0,1,?3,?4)
                ON CONFLICT(dict_id) DO UPDATE SET source=excluded.source, enabled=1, deleted=0"
            ),
            &[
                "0".repeat(64).as_str().into(),
                source.into(),
                client.as_str().into(),
                tx.hlc_packed().into(),
            ],
        )
    });
}

fn compare(window: &Engine, id: &str, options: RulesetOptions, context: &str) {
    let runtime = window.runtime().expect("窗口运行时");
    let session = project::open_session_for_read(&runtime.project_env(), id).expect("项目会话");
    session
        .db
        .read(|project| {
            Ok(runtime.global.read(|global| {
                let fast = extract::status_configured(project, global, options, false);
                let full = extract::status_full_assembly(project, global, options, false);
                match (fast, full) {
                    (Ok(fast), Ok(full)) => {
                        let fast = serde_json::to_value(fast).expect("快路径状态");
                        let full = serde_json::to_value(full).expect("完整装配状态");
                        let fields = full.as_object().expect("状态对象");
                        let different: Vec<_> = fields
                            .keys()
                            .filter(|key| fast.get(*key) != full.get(*key))
                            .collect();
                        assert!(fast == full, "{context}，不一致字段 {different:?}");
                    }
                    (Err(fast), Err(full)) => {
                        assert!(
                            fast.kind() == full.kind() && fast.to_string() == full.to_string(),
                            "{context}，快路径和完整装配的错误不同"
                        );
                    }
                    _ => panic!("{context}，仅一条读取路径成功"),
                }
                Ok(())
            }))
        })
        .expect("读项目快照")
        .expect("读全局快照");
}

fn command(engine: &Engine, name: &str, params: Value) -> Value {
    ok(engine, name, params)
}

fn default_id(fixture: &Fixture) -> String {
    fixture
        .engine
        .runtime()
        .expect("运行时")
        .default_project_id
        .clone()
}

fn install_model_terms(session: &ProjectSession) {
    write(&session.db, |tx| {
        // 先撤回可能损坏的测试行，再经真实发布入口登记来源。
        tx.execute(
            // xtask-allow(R1): 清除测试故意损坏的模型词表
            "UPDATE ext_project_dict SET deleted=1 WHERE dict_id=?1",
            &[MODEL_DICT.into()],
        )?;
        extract::resume_model_dictionary(tx)?;
        extract::collect_model_dictionary_fixture(tx, DOC_A, [(EntityType::Person, "程予安")])
    });
}

fn block_document(session: &ProjectSession, generation: u32) {
    write_tx(session, |tx| {
        seed_document(tx, BLOCKED_DOC)?;
        jobs::enqueue_once(tx, JobKind::Parse, BLOCKED_DOC, generation)?;
        let claimed =
            jobs::claim_next_excluding(tx, PARSE_OP, &[JobKind::Parse], &BTreeSet::new(), &[])?
                .expect("待解析的加密资料");
        jobs::finish_with_budget(
            tx,
            &claimed,
            &AttemptOutcome::bare(AttemptResult::Blocked, None),
            TreeBudget::ABSOLUTE,
        )?;
        Ok::<_, SqlError>(())
    });
}

struct Backup {
    global: PathBuf,
    project: PathBuf,
    saved_global: PathBuf,
    saved_project: PathBuf,
}

impl Backup {
    fn capture(fixture: &Fixture) -> Self {
        let runtime = fixture.engine.runtime().expect("备份时打开全局库");
        let session = fixture.session();
        runtime.global.checkpoint_truncate().expect("检查点");
        session.db.checkpoint_truncate().expect("检查点");
        let backup = Self {
            global: fixture.env.data_dir().join(crate::runtime::GLOBAL_DB_FILE),
            project: session.dir.join(project::PROJECT_DB_FILE),
            saved_global: fixture.root().join("global-backup.db"),
            saved_project: fixture.root().join("project-backup.db"),
        };
        std::fs::copy(&backup.global, &backup.saved_global).expect("备份密文全局库");
        std::fs::copy(&backup.project, &backup.saved_project).expect("备份密文项目库");
        backup
    }

    fn restore(&self, fixture: &mut Fixture, window: &mut Engine, global: bool) {
        drop(std::mem::replace(&mut fixture.engine, fixture.env.engine()));
        drop(std::mem::replace(
            window,
            fixture.env.engine().with_via(Via::Gui),
        ));
        let (saved, live) = if global {
            (&self.saved_global, &self.global)
        } else {
            (&self.saved_project, &self.project)
        };
        std::fs::copy(saved, live).expect("恢复已关闭的库");
    }
}

fn imported_fixture() -> Fixture {
    let fixture = Fixture::new();
    import_test_pack(&fixture);
    let session = fixture.session();
    commit_ir(
        &session,
        DOC_A,
        0,
        &["地址 192.0.2.55，系统编号 ZTA4SYS-0001"],
    );
    drop(session);
    extract_direct(&fixture, ExtractScope::Queued);
    fixture
}

#[test]
fn ext_002_status_detects_changed_rule_content_with_same_saved_digest() {
    let fixture = imported_fixture();
    let window = fixture.env.engine().with_via(Via::Gui);
    let project = default_id(&fixture);
    compare(&window, &project, RulesetOptions::default(), "原规则包");
    let runtime = fixture.engine.runtime().expect("命令行运行时");
    set_pack_source(&runtime.global, &TEST_PACK.replace("{4}", "{5}"));
    compare(&window, &project, RulesetOptions::default(), "规则实值变了");
}

#[test]
fn llm_006_status_rechecks_unreadable_model_dictionary() {
    let fixture = imported_fixture();
    let window = fixture.env.engine().with_via(Via::Gui);
    let session = fixture.session();
    let options = RulesetOptions {
        model_dictionary: true,
        ..RulesetOptions::default()
    };
    install_model_terms(&session);
    compare(&window, &session.id, options, "词表已加载");
    write(&session.db, |tx| {
        tx.execute(
            // xtask-allow(R1): 造无法读取的旧词表
            "UPDATE ext_project_dict SET source='损坏' WHERE dict_id=?1",
            &[MODEL_DICT.into()],
        )
    });
    compare(&window, &session.id, options, "词表实值损坏但登记未变");
}

fn recheck_restored_database(global: bool) {
    let mut fixture = imported_fixture();
    let mut window = fixture.env.engine().with_via(Via::Gui);
    let project = default_id(&fixture);
    let options = RulesetOptions::default();
    let backup = Backup::capture(&fixture);

    for ending in ["甲", "乙"] {
        backup.restore(&mut fixture, &mut window, global);
        let runtime = fixture.engine.runtime().expect("恢复后的运行时");
        let session = fixture.session();
        let db = if global { &runtime.global } else { &session.db };
        set_dictionary(
            db,
            global,
            &SOURCE_DICT.replace("综合事务组", &format!("虚构{ending}组")),
        );
        // 两条恢复后的写入支线复用同样的登记时间、摘要和审计次数。
        let table = if global {
            "ext_dictionary"
        } else {
            "ext_project_dict"
        };
        write(db, |tx| {
            tx.execute(
                &format!("UPDATE {table} SET created_hlc=0 WHERE dict_id='example.status'"),
                &[],
            )
        });
        compare(
            &window,
            &project,
            options,
            if global {
                "恢复全局库后改词"
            } else {
                "恢复项目库后改词"
            },
        );
    }
    backup.restore(&mut fixture, &mut window, global);
}

#[test]
fn ext_002_status_rechecks_restored_global_database() {
    recheck_restored_database(true);
}

#[test]
fn ext_002_status_rechecks_restored_project_database() {
    recheck_restored_database(false);
}

#[test]
fn ext_002_status_uses_a_committed_snapshot_while_rules_are_being_written() {
    use std::sync::mpsc;

    let fixture = imported_fixture();
    let window = fixture.env.engine().with_via(Via::Gui);
    let id = default_id(&fixture);
    let status = || ok::<ExtractStatus>(&window, "extract.status", json!({"project":id}));
    let before = status();
    let runtime = fixture.engine.runtime().expect("写入运行时");
    let (staged, wait_staged) = mpsc::channel();
    let (commit, wait_commit) = mpsc::channel();
    std::thread::scope(|scope| {
        let global = &runtime.global;
        let writer = scope.spawn(move || {
            write(global, |tx| {
                tx.execute(
                    // xtask-allow(R1): 在测试连接上暂停规则变更的提交
                    "UPDATE ext_rule_pack SET enabled=0 WHERE pack_id=?1",
                    &[PACK_ID.into()],
                )?;
                staged.send(()).expect("待提交");
                wait_commit
                    .recv_timeout(Duration::from_secs(20))
                    .expect("等待读取完成");
                Ok(())
            });
        });
        wait_staged
            .recv_timeout(Duration::from_secs(20))
            .expect("规则正在写入");
        let during = status();
        commit.send(()).expect("确认提交");
        writer.join().expect("提交");
        assert!(during == before, "写事务尚未提交时须读到同一份已提交状态");
    });
    let after = status();
    assert!(
        after.ruleset != before.ruleset && after.documents_stale == 1,
        "另一个连接提交后窗口首次读须见到变化"
    );
}

fn shuffle(order: &mut [usize], state: &mut u64) {
    for end in (1..order.len()).rev() {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        order.swap(end, (*state % (end as u64 + 1)) as usize);
    }
}

#[test]
fn slow_ci_ext_002_status_matches_full_assembly_after_200_shuffled_changes() {
    const NAMES: [&str; 24] = [
        "切换规则包",
        "替换规则内容",
        "损坏规则包",
        "全局词典",
        "项目词典",
        "停用词典",
        "收模型词",
        "损坏模型词表",
        "撤销模型词表",
        "写模型配置",
        "删模型配置",
        "放宽级别和模型词表选项",
        "恢复项目库",
        "恢复全局库",
        "重抽",
        "注销带词的资料",
        "等口令",
        "补口令",
        "抽取失败",
        "旧模型判断与写库回滚",
        "开关内置规则包",
        "开关单条内置规则",
        "只改词典签名登记",
        "只改词典类别登记",
    ];
    let seed = std::env::var("CLAIRMAP_TEST_STATUS_SEED")
        .ok()
        .map(|value| u64::from_str_radix(&value, 16).expect("十六进制随机种子"))
        .unwrap_or(0x87_71_39_ea);
    let mut state = seed.max(1);
    let mut fixture = imported_fixture();
    let id = default_id(&fixture);
    let other: Value = command(
        &fixture.engine,
        "project.create",
        json!({"company_name":"虚构第二项目","short_name":"第二项目"}),
    );
    let other = other["id"].as_str().expect("第二项目 ID");
    let backup = Backup::capture(&fixture);
    let mut window = fixture.env.engine().with_via(Via::Gui);
    let mut options = RulesetOptions::default();
    for block in 0..200_usize.div_ceil(NAMES.len()) {
        let mut order = std::array::from_fn::<_, { NAMES.len() }, _>(|i| i);
        shuffle(&mut order, &mut state);
        for (offset, action) in order
            .into_iter()
            .take(200 - block * NAMES.len())
            .enumerate()
        {
            let step = block * NAMES.len() + offset + 1;
            let context = format!("种子 {seed:x} 第 {step} 步 {}", NAMES[action]);
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if matches!(action, 12 | 13) {
                    backup.restore(&mut fixture, &mut window, action == 13);
                } else {
                    let runtime = fixture.engine.runtime().expect("运行时");
                    let session = fixture.session();
                    let global = &runtime.global;
                    match action {
                        0 => {
                            write(global, |tx| {
                                tx.execute(
                                    // xtask-allow(R1): 用测试事务切换包启用状态
                                    "UPDATE ext_rule_pack SET enabled=1-enabled WHERE pack_id=?1",
                                    &[PACK_ID.into()],
                                )
                            });
                        }
                        1 => set_pack_source(
                            global,
                            &TEST_PACK.replace("{4}", &format!("{{{}}}", step % 3 + 3)),
                        ),
                        2 => set_pack_source(global, "损坏的虚构规则包"),
                        3 => set_dictionary(
                            global,
                            true,
                            &SOURCE_DICT.replace("综合事务组", &format!("虚构全局{step}组")),
                        ),
                        4 => set_dictionary(
                            &session.db,
                            false,
                            &SOURCE_DICT.replace("综合事务组", &format!("虚构项目{step}组")),
                        ),
                        5 => {
                            for (db, table) in [
                                (global, "ext_dictionary"),
                                (&session.db, "ext_project_dict"),
                            ] {
                                write(db, |tx| {
                                    tx.execute(
                                &format!("UPDATE {table} SET enabled=0 WHERE dict_id='example.status'"), &[],
                            )
                                });
                            }
                        }
                        6 => install_model_terms(&session),
                        7 => {
                            install_model_terms(&session);
                            write(&session.db, |tx| {
                                tx.execute(
                                    // xtask-allow(R1): 造无法读取的旧词表
                                    "UPDATE ext_project_dict SET source='损坏' WHERE dict_id=?1",
                                    &[MODEL_DICT.into()],
                                )
                            });
                        }
                        8 => {
                            write(&session.db, extract::revoke_model_dictionary);
                        }
                        9 => {
                            command(
                                &fixture.engine,
                                "llm.config-add",
                                json!({
                                    "name":"fixture","protocol":"openai","base_url":"http://127.0.0.1:1/v1",
                                    "model":format!("fixture-{step}"),"kind":"local","replace":true
                                }),
                            );
                        }
                        10 => {
                            let listed = command(&fixture.engine, "llm.config-list", json!({}));
                            if listed["configs"]
                                .as_array()
                                .expect("配置")
                                .iter()
                                .any(|config| config["name"] == "fixture")
                            {
                                command(
                                    &fixture.engine,
                                    "llm.config-remove",
                                    json!({"name":"fixture","yes":true}),
                                );
                            }
                        }
                        11 => {
                            options = RulesetOptions {
                                model_dictionary: !options.model_dictionary,
                                relax_level: [RelaxLevel::L0, RelaxLevel::L1, RelaxLevel::L2]
                                    [block % 3],
                            };
                        }
                        14 => {
                            extract_direct(&fixture, ExtractScope::All);
                        }
                        15 => {
                            let note = command(
                                &fixture.engine,
                                "note.add",
                                json!({
                                    "text":format!("虚构笔记第 {step} 份"), "project":id, "no_parse":true
                                }),
                            );
                            let doc = note["document_id"].as_str().expect("笔记文档");
                            install_model_terms(&session);
                            write(&session.db, |tx| {
                                extract::collect_model_dictionary_fixture(
                                    tx,
                                    doc,
                                    [(EntityType::Person, "林予宁")],
                                )
                            });
                            command(
                                &fixture.engine,
                                "note.delete",
                                json!({"note":note["note_id"],"project":id,"yes":true}),
                            );
                        }
                        16 => block_document(&session, 1000 + 2 * step as u32),
                        17 => {
                            let password = Zeroizing::new(format!("fixture-input-{step}"));
                            let reply = fixture
                                .engine
                                .run_command_with_password(
                                    "password.add",
                                    json!({"project":id,"until":"none"}),
                                    password,
                                )
                                .expect("重排等口令的任务");
                            assert!(reply.error.is_none(), "{context}");
                        }
                        18 => write_tx(&session, |tx| {
                            jobs::fail_latest_for_test(tx, JobKind::Extract, DOC_A)
                        }),
                        19 => {
                            write(&session.db, |tx| {
                                meta_set(
                                    tx,
                                    &format!("ext_hit_judgement_cache_v1:{DOC_A}"),
                                    r#"{"key":{"revision":0}}"#,
                                )
                            });
                            let result = global.write(
                                OpSpec::new(AuditAction::RuleChange, Via::Cli),
                                |tx| -> Result<(), SqlError> {
                                    tx.execute(
                                    // xtask-allow(R1): 用测试事务切换包启用状态
                                    "UPDATE ext_rule_pack SET enabled=1-enabled WHERE pack_id=?1",
                                    &[PACK_ID.into()],
                                )?;
                                    Err(SqlError::invalid_input("测试回滚"))
                                },
                            );
                            assert!(result.is_err(), "{context}");
                        }
                        20 | 21 => {
                            let target = if action == 20 {
                                "clairmap.finance"
                            } else {
                                "clairmap.network/net.ipv4-public"
                            };
                            let command_name = if block % 2 == 0 {
                                "rule.disable"
                            } else {
                                "rule.enable"
                            };
                            command(&fixture.engine, command_name, json!({"target":target}));
                        }
                        22 | 23 => {
                            let update = if action == 22 {
                                // xtask-allow(R1): 只改测试词典的签名登记
                                "UPDATE ext_dictionary SET signed=1-signed WHERE dict_id='example.status'"
                            } else {
                                // xtask-allow(R1): 只改测试词典的类别登记
                                "UPDATE ext_dictionary SET kind=CASE kind WHEN 'keywords' THEN 'region' ELSE 'keywords' END WHERE dict_id='example.status'"
                            };
                            write(global, |tx| tx.execute(update, &[]));
                        }
                        _ => unreachable!(),
                    }
                }
                compare(&window, &id, options, &context);
                if offset % 4 == 0 {
                    compare(&window, other, options, &context);
                }
            }));
            if let Err(error) = result {
                eprintln!("{context}");
                std::panic::resume_unwind(error);
            }
        }
    }
    println!("抽取状态对照通过，种子 {seed:x}，200 步，两个项目");
}

#[test]
fn ext_002_status_propagates_legacy_revision_read_failure() {
    let fixture = imported_fixture();
    let runtime = fixture.engine.runtime().expect("运行时");
    let session = fixture.session();
    install_model_terms(&session);
    set_dictionary(&session.db, false, SOURCE_DICT);
    let counts = [("0".repeat(64), 1)];
    let current = "1".repeat(64);
    let stale_reasons = || {
        session
            .db
            .read(|project| {
                Ok(runtime
                    .global
                    .read(|global| extract::stale_reasons(project, global, &counts, &current)))
            })
            .expect("读项目库")
    };
    assert!(stale_reasons().expect("旧指纹没有证明").is_some());
    write(&session.db, |tx| {
        tx.execute(
            // xtask-allow(R1): 只损坏旧指纹核对用的词典登记者
            "UPDATE ext_project_dict SET updated_by=CAST(x'80' AS TEXT) WHERE dict_id='example.status'",
            &[],
        )
    });
    assert!(stale_reasons().is_err());
}

#[test]
fn llm_006_status_reports_unreadable_global_configuration() {
    let fixture = imported_fixture();
    command(
        &fixture.engine,
        "llm.config-add",
        json!({
            "name":"fixture", "protocol":"openai", "base_url":"http://127.0.0.1:1/v1",
            "model":"fixture", "kind":"local"
        }),
    );
    let runtime = fixture.engine.runtime().expect("运行时");
    write(&runtime.global, |tx| {
        tx.execute(
            // xtask-allow(R1): 模拟全局模型配置行读不出来
            "UPDATE llm_config SET protocol=CAST(x'80' AS TEXT) WHERE name_key='fixture'",
            &[],
        )
    });
    let error = fixture
        .engine
        .run_command("extract.status", json!({}))
        .err()
        .expect("全局库错误");
    assert!(error.message.contains("全局库"));
}

#[test]
fn ext_002_status_ignores_a_killed_rule_writer() {
    let fixture = imported_fixture();
    let window = fixture.env.engine().with_via(Via::Gui);
    let id = default_id(&fixture);
    let read = || ok::<ExtractStatus>(&window, "extract.status", json!({"project":id}));
    let before = read();
    let mut child = std::process::Command::new(std::env::current_exe().expect("测试程序"))
        .args([
            "--exact",
            "commands::extract_tests::status_tests::ext_002_rule_writer_child",
        ])
        .env("CLAIRMAP_TEST_RULE_WRITER_HOME", fixture.root())
        .stdin(std::process::Stdio::piped())
        .spawn()
        .expect("独立的写进程");
    let ready = fixture.root().join("rule-writer-ready");
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while !ready.exists() && std::time::Instant::now() < deadline {
        if child.try_wait().expect("写进程状态").is_some() {
            panic!("写进程在提交前退出");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    child.kill().expect("在提交前终止");
    child.wait().expect("已停止写进程");
    assert!(ready.exists(), "写进程须先写入尚未提交的变更");
    assert!(read() == before, "窗口首次读须仍见到已提交的规则");
}

#[test]
fn ext_002_rule_writer_child() {
    use std::io::Read;

    let Some(home) = std::env::var_os("CLAIRMAP_TEST_RULE_WRITER_HOME") else {
        return;
    };
    let home = PathBuf::from(home);
    let engine = Engine::with_overrides(crate::PathOverrides {
        data_dir: Some(home.join("data")),
        key_dir: Some(home.join("keys")),
    })
    .without_clairmap_env();
    let runtime = engine.runtime().expect("独立的全局连接");
    let result = runtime.global.write(
        OpSpec::new(AuditAction::RuleChange, Via::Cli),
        |tx| -> Result<(), SqlError> {
            tx.execute(
                // xtask-allow(R1): 在测试连接上暂停规则变更的提交
                "UPDATE ext_rule_pack SET enabled=0 WHERE pack_id=?1",
                &[PACK_ID.into()],
            )?;
            std::fs::write(home.join("rule-writer-ready"), []).expect("表明尚未提交");
            let _ = std::io::stdin().read(&mut [0; 1]);
            Err(SqlError::invalid_input("测试写进程关闭"))
        },
    );
    assert!(result.is_err());
}

#[test]
fn ext_002_status_two_windows_observe_only_their_current_rules() {
    let fixture = imported_fixture();
    let first = default_id(&fixture);
    let second = command(
        &fixture.engine,
        "project.create",
        json!({"company_name":"虚构第二项目","short_name":"第二项目"}),
    );
    let second = second["id"].as_str().expect("第二项目");
    let a = fixture.env.engine().with_via(Via::Gui);
    let b = fixture.env.engine().with_via(Via::Gui);
    let read = |window: &Engine, id: &str| {
        ok::<ExtractStatus>(window, "extract.status", json!({"project":id}))
    };
    let before_a = read(&a, &first);
    let before_b = read(&b, second);
    let session = fixture.session();
    set_dictionary(&session.db, false, SOURCE_DICT);
    let local_a = read(&a, &first);
    let local_b = read(&b, second);
    assert!(
        local_a.ruleset != before_a.ruleset && local_b == before_b,
        "项目词典只影响其所属项目"
    );
    command(&fixture.engine, "rule.disable", json!({"target":PACK_ID}));
    let global_b = read(&b, second);
    let global_a = read(&a, &first);
    assert!(
        global_b.ruleset != local_b.ruleset && global_a.ruleset != local_a.ruleset,
        "全局规则影响两个项目，且下一次读取便须生效"
    );
}
