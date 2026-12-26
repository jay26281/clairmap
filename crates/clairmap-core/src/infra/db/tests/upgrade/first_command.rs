//! 换新版后头一条命令：旧库先升级再算，不管先跑哪一条；真坏了的照旧报完整性失败。
//!
//! 起点都是同一份旧库：图谱没发布完，又有风险待办在等。每条命令用它的一份拷贝，互不影响。

use super::*;
use clairmap_contracts::cli::ErrorCode;
use serde_json::{Value, json};

const OLD: &str = "graph_xref";

/// 图谱发布过一版、又在等重新发布；这份资料的风险也在排队。
fn half_published(
    db: &Db,
    _: &crate::infra::crypto::keystore::ProjectKeys,
    _: &crate::infra::crypto::keystore::ClientIdentity,
    project: &str,
) {
    let input = json!({
        "policy_revision": 3, "parse_generation": 1, "ruleset_fp": "", "task_id": "",
        "partial_parse": false, "truncated": false, "latest_done": false, "removed": false,
    });
    // 资料、解析与抽取结果：没有登记过的资料不算在等发布。
    seed(db, AuditAction::Import, PROJECT_SEED_SLICE_8, project);
    seed(
        db,
        AuditAction::RiskAnalyze,
        &[
            &format!(
                "INSERT INTO grf_doc_projection
                 (document_id, state, reason, published_input, pending_input, published_generation)
                 VALUES ('{NOTE_DOC}', 'pending', 'stale_input', '{input}', '{input}', 1)"
            ),
            "UPDATE grf_projection_state SET phase='pending', reason='stale_input', policy_revision=3,
             scan_complete=1, target_documents=2, published_documents=1, pending_documents=2",
            &format!("INSERT INTO rsk_pending VALUES ('document','{NOTE_DOC}','visibility',$HLC,NULL)"),
        ],
        project,
    );
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    clairmap_platform::ensure_private_dir(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn pristine(env: &Env) -> Env {
    let copy = Env::new();
    copy_dir(&env.data_dir(), &copy.data_dir());
    copy_dir(&env.key_dir(), &copy.key_dir());
    copy
}

fn project_dir(env: &Env, project: &str) -> std::path::PathBuf {
    project::project_dir(&env.data_dir(), project)
}

fn with(project: &str, params: &Value) -> Value {
    let mut params = params.clone();
    params["project"] = json!(project);
    params
}

/// 直接打开这份拷贝的项目库，各模块停在 `versions`。
fn open_at(env: &Env, project: &str, versions: &[(&str, u32)]) -> Db {
    let kind = DbKind::Project {
        project_id: project.into(),
    };
    let (master, client, global) = env.open_parts();
    drop(global);
    let dir = project_dir(env, project);
    let keys = crate::infra::crypto::keystore::open_project_keys(&master, &dir, project).unwrap();
    let modules: Vec<_> = current_project(&kind)
        .into_iter()
        .filter_map(|module| {
            let version = versions.iter().find(|(name, _)| *name == module.module)?.1;
            Some(ModuleMigrations {
                steps: &module.steps[..version as usize],
                ..*module
            })
        })
        .collect();
    Db::open(
        &dir.join(project::PROJECT_DB_FILE),
        &keys.db_key(),
        OpenOptions::new(kind, client.client_id()),
        Arc::new(SqlAuditor::new()),
        &modules.iter().collect::<Vec<_>>(),
    )
    .unwrap()
}

/// 备份文件名里的版本：模块按字母排，各带停在第几步。
fn version_text(versions: &[(&str, u32)]) -> String {
    let mut versions = versions.to_vec();
    versions.sort_unstable();
    versions
        .iter()
        .map(|(module, version)| format!("{module}-{version}"))
        .collect::<Vec<_>>()
        .join("_")
}

fn upgrade_message(engine: &crate::Engine) -> String {
    engine
        .take_advice()
        .into_iter()
        .find(|advice| advice.code == "project.upgraded")
        .map(|advice| advice.message)
        .unwrap_or_default()
}

/// 照真实的升级次序只做前 `steps` 步，各模块停在哪。
fn halfway(old: Versions, steps: u32) -> Vec<(&'static str, u32)> {
    let kind = DbKind::Project {
        project_id: OTHER_PROJECT.into(),
    };
    let mut left = steps;
    let versions = current_project(&kind)
        .into_iter()
        .map(|module| {
            let from = version_in(old, module.module);
            let taken = left.min(u32::try_from(module.steps.len()).unwrap() - from);
            left -= taken;
            (module.module, from + taken)
        })
        .filter(|(_, version)| *version > 0)
        .collect();
    assert_eq!(left, 0, "没有这么多步可做");
    versions
}

fn latest() -> Vec<(&'static str, u32)> {
    FREEZE_POINTS.last().unwrap().project.to_vec()
}

fn check(before_upgrade: fn(&Env, &str)) {
    run_point_with_legacy(OLD, Some(half_published), None, None, Some(before_upgrade));
}

#[test]
fn nfr_006_any_first_command_upgrades_an_old_project_first() {
    check(|env, project| {
        let commands = [
            ("pipeline.status", json!({})),
            ("pipeline.run", json!({})),
            ("pipeline.failures", json!({"segment": "graph"})),
            ("finding.run", json!({})),
            ("finding.list", json!({})),
            ("finding.stats", json!({})),
            ("extract.run", json!({"stale": true})),
            ("extract.status", json!({})),
            ("parse.status", json!({})),
            ("doc.list", json!({})),
            ("entity.list", json!({})),
            ("relation.list", json!({})),
            ("search.project-text", json!({"query": "报告"})),
            ("project.stats", json!({})),
        ];
        for (name, params) in commands {
            let copy = pristine(env);
            let engine = copy.engine();
            let reply = engine
                .run_command(name, with(project, &params))
                .unwrap_or_else(|error| panic!("头一条就跑 {name}：{error:?}"));
            assert!(reply.error.is_none(), "{name}：{:?}", reply.error);
            assert_eq!(
                backups(&project_dir(&copy, project), "project.db").len(),
                1,
                "{name}：走正常的升级，留一份备份"
            );
            let advice = engine.take_advice();
            let receipts: Vec<_> = advice
                .iter()
                .filter(|advice| advice.code == "project.upgraded")
                .collect();
            assert_eq!(receipts.len(), 1, "{name}：升级说一次：{advice:?}");
            let backup = backups(&project_dir(&copy, project), "project.db").remove(0);
            assert!(
                receipts[0].message.contains("旧版程序以后打不开")
                    && receipts[0].message.contains(&backup),
                "{name}：{}",
                receipts[0].message
            );
            assert_eq!(receipts[0].params["project"], project);
            let status = engine
                .run_command("pipeline.status", with(project, &json!({})))
                .unwrap_or_else(|error| panic!("{name} 之后看状态：{error:?}"));
            assert!(
                engine
                    .take_advice()
                    .iter()
                    .all(|advice| advice.code != "project.upgraded"),
                "{name}：不再说第二次"
            );
            assert_eq!(status.data["segments"][2]["segment"], "graph");
        }
    });
}

#[test]
fn nfr_006_gui_reads_leave_the_upgrade_to_the_opening_step() {
    check(|env, project| {
        let copy = pristine(env);
        let gui = copy.engine().with_via(Via::Gui);
        for (name, params) in [
            ("pipeline.status", json!({})),
            ("finding.marks", json!({"doc": [NOTE_DOC]})),
        ] {
            let error = gui.run_command(name, with(project, &params)).unwrap_err();
            assert_eq!(error.code, ErrorCode::Conflict, "{name}");
            assert!(error.hint.unwrap().contains("project stats"), "{name}");
        }
        assert!(backups(&project_dir(&copy, project), "project.db").is_empty());
        gui.run_command("project.stats", with(project, &json!({})))
            .unwrap();
        gui.run_command("pipeline.status", with(project, &json!({})))
            .unwrap();
    });
}

#[test]
fn nfr_006_first_command_finishes_an_interrupted_upgrade() {
    check(|env, project| {
        let old = FREEZE_POINTS
            .iter()
            .find(|point| point.name == OLD)
            .unwrap();
        for steps in [1, 4, 8, 12] {
            let versions = halfway(old.project, steps);
            for name in ["pipeline.status", "pipeline.run", "finding.list"] {
                let copy = pristine(env);
                let db = open_at(&copy, project, &versions);
                // 新版程序升级到一半被杀：目标记的是这一版，步骤只做了一部分。
                db.write(OpSpec::new(AuditAction::DbMigrate, Via::Cli), |tx| {
                    crate::infra::db::meta_set(
                        tx,
                        "migration_upgrade",
                        &format!("{}/", version_text(&latest())),
                    )
                })
                .unwrap();
                drop(db);
                let engine = copy.engine();
                engine
                    .run_command(name, with(project, &json!({})))
                    .unwrap_or_else(|error| panic!("做了 {steps} 步后跑 {name}：{error:?}"));
                // 退回旧版要用最初那份完整的，不是半路留的。
                let message = upgrade_message(&engine);
                assert!(
                    message.contains(&format!(".v{}.pre", version_text(old.project)))
                        && !message.contains("-partial"),
                    "做了 {steps} 步后跑 {name}：{message}"
                );
            }
        }
    });
}

#[test]
fn nfr_006_two_first_commands_at_once_both_succeed() {
    check(|env, project| {
        let copy = pristine(env);
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            for name in ["pipeline.status", "pipeline.run"] {
                let (copy, barrier) = (&copy, &barrier);
                scope.spawn(move || {
                    let engine = copy.engine();
                    barrier.wait();
                    engine
                        .run_command(name, with(project, &json!({})))
                        .unwrap_or_else(|error| panic!("{name}：{error:?}"));
                });
            }
        });
    });
}

fn damaged(env: &Env, project: &str, what: &str) {
    for name in ["pipeline.status", "pipeline.run"] {
        let error = env
            .engine()
            .run_command(name, with(project, &json!({})))
            .err()
            .unwrap_or_else(|| panic!("{what}：{name} 不能当作正常"));
        assert_eq!(
            error.code,
            ErrorCode::Integrity,
            "{what}：{name}：{error:?}"
        );
    }
}

#[test]
fn nfr_006_a_damaged_page_is_still_reported() {
    check(|env, project| {
        let old = FREEZE_POINTS
            .iter()
            .find(|point| point.name == OLD)
            .unwrap();
        for (what, versions) in [("旧库", old.project.to_vec()), ("升级过的库", latest())] {
            let copy = pristine(env);
            let db = open_at(&copy, project, &versions);
            let (page, size) = db
                .read(|view| {
                    Ok((
                        view.query_i64(
                            "SELECT rootpage FROM sqlite_schema WHERE name='grf_doc_projection'",
                            &[],
                        )?,
                        view.query_i64("SELECT page_size FROM pragma_page_size", &[])
                            .unwrap_or(4096),
                    ))
                })
                .unwrap();
            drop(db);
            let path = project_dir(&copy, project).join(project::PROJECT_DB_FILE);
            let mut bytes = fs::read(&path).unwrap();
            let start = usize::try_from((page - 1) * size).unwrap();
            for byte in &mut bytes[start + 64..start + 128] {
                *byte ^= 0x5a;
            }
            fs::write(&path, bytes).unwrap();
            damaged(&copy, project, what);
        }
    });
}

#[test]
fn nfr_006_a_missing_index_is_still_reported() {
    check(|env, project| {
        let old = FREEZE_POINTS
            .iter()
            .find(|point| point.name == OLD)
            .unwrap();
        for (what, versions, index) in [
            // 升级途中有一步要先删掉这个索引再重建。
            (
                "旧库",
                old.project.to_vec(),
                "rsk_finding_evidence_document",
            ),
            ("升级过的库", latest(), "rsk_doc_profile_rules"),
        ] {
            let copy = pristine(env);
            let db = open_at(&copy, project, &versions);
            db.tamper_for_tests(&format!("DROP INDEX {index}")).unwrap();
            drop(db);
            damaged(&copy, project, what);
        }
    });
}

fn database(env: &Env, project: &str) -> Vec<u8> {
    fs::read(project_dir(env, project).join(project::PROJECT_DB_FILE)).unwrap()
}

/// 自检、审计查询始终只读；不靠新表结构的检索在旧库上照样能用，也不为它升级。
#[test]
fn nfr_006_log_and_doctor_and_plain_search_never_upgrade() {
    check(|env, project| {
        for (name, params) in [
            ("doctor", json!({})),
            ("log.query", json!({"project": project})),
            ("log.verify", json!({})),
            ("search.text", json!({"project": project, "query": "报告"})),
            ("search.index-status", json!({"project": project})),
            ("doc.facets", json!({"project": project})),
        ] {
            let copy = pristine(env);
            // 自检看的是当前项目。
            copy.engine()
                .with_via(Via::Gui)
                .run_command("project.use", json!({"project": project}))
                .unwrap();
            let before = database(&copy, project);
            let engine = copy.engine();
            engine
                .run_command(name, params)
                .unwrap_or_else(|error| panic!("{name}：{error:?}"));
            assert!(database(&copy, project) == before, "{name} 不能改项目库");
            assert!(
                backups(&project_dir(&copy, project), "project.db").is_empty(),
                "{name}"
            );
            assert!(
                engine
                    .take_advice()
                    .iter()
                    .all(|advice| advice.code != "project.upgraded"),
                "{name}"
            );
        }
    });
}

/// 留不下备份（盘满、不能写）就停下说清，库一个字节不动；腾出地方再跑就好。
#[test]
fn nfr_006_an_impossible_upgrade_explains_itself_and_changes_nothing() {
    check(|env, project| {
        for name in [
            "pipeline.status",
            "pipeline.run",
            "finding.list",
            "entity.list",
        ] {
            let copy = pristine(env);
            let before = database(&copy, project);
            let blocker = project_dir(&copy, project).join("backups");
            fs::write(&blocker, "占住备份目录的名字").unwrap();
            let error = copy
                .engine()
                .run_command(name, with(project, &json!({})))
                .unwrap_err();
            assert_eq!(error.code, ErrorCode::Internal, "{name}：{error:?}");
            assert!(
                !error.message.contains("完整性"),
                "{name}：{}",
                error.message
            );
            let hint = error.hint.unwrap();
            assert!(
                hint.contains("项目库没有改动") && hint.contains("备份"),
                "{name}：{hint}"
            );
            assert!(database(&copy, project) == before, "{name}");
            fs::remove_file(&blocker).unwrap();
            copy.engine()
                .run_command(name, with(project, &json!({})))
                .unwrap_or_else(|error| panic!("{name} 重来：{error:?}"));
        }
    });
}

#[cfg(unix)]
#[test]
fn nfr_006_a_read_only_project_directory_is_not_called_damage() {
    use std::os::unix::fs::PermissionsExt as _;

    check(|env, project| {
        let copy = pristine(env);
        let dir = project_dir(&copy, project);
        let before = database(&copy, project);
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o500)).unwrap();
        if fs::write(dir.join("probe"), "").is_ok() {
            fs::remove_file(dir.join("probe")).unwrap();
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
            println!("跳过：这个账号不受目录权限限制");
            return;
        }
        let results: Vec<_> = ["pipeline.status", "finding.list"]
            .into_iter()
            .map(|name| {
                copy.engine()
                    .run_command(name, with(project, &json!({})))
                    .unwrap_err()
            })
            .collect();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        for error in results {
            assert_ne!(error.code, ErrorCode::Integrity, "{error:?}");
            assert!(!error.message.contains("完整性"), "{error:?}");
        }
        assert!(database(&copy, project) == before);
    });
}

/// 别的程序正在写这个项目：说明正忙，不改库，等它用完就好。
#[test]
fn nfr_006_a_busy_old_project_is_reported_as_busy() {
    check(|env, project| {
        let copy = pristine(env);
        let old = FREEZE_POINTS
            .iter()
            .find(|point| point.name == OLD)
            .unwrap();
        let other = open_at(&copy, project, old.project);
        let error = other
            .write(OpSpec::new(AuditAction::Import, Via::Cli), |_| {
                Ok::<_, SqlError>(
                    copy.engine()
                        .run_command("pipeline.status", with(project, &json!({})))
                        .unwrap_err(),
                )
            })
            .unwrap();
        assert_eq!(error.code, ErrorCode::Conflict, "{error:?}");
        assert!(!error.message.contains("完整性"), "{error:?}");
        assert!(
            error
                .hint
                .as_deref()
                .is_some_and(|hint| hint.contains("没有改动")),
            "{error:?}"
        );
        drop(other);
        assert!(backups(&project_dir(&copy, project), "project.db").is_empty());
        copy.engine()
            .run_command("pipeline.status", with(project, &json!({})))
            .unwrap();
    });
}

/// 只升这条命令要读的项目，别的旧项目原样不动。
#[test]
fn nfr_006_only_the_requested_project_is_upgraded() {
    check(|env, project| {
        let copy = pristine(env);
        let created = copy
            .engine()
            .run_command(
                "project.create",
                json!({"company_name": "临澜示例科技有限公司", "short_name": "临澜科技"}),
            )
            .unwrap();
        let other = created.data["id"].as_str().unwrap();
        // 另一个项目也换成旧结构的库。
        for suffix in ["", "-wal", "-shm"] {
            let path =
                project_dir(&copy, other).join(format!("{}{suffix}", project::PROJECT_DB_FILE));
            if path.exists() {
                fs::remove_file(path).unwrap();
            }
        }
        let old = FREEZE_POINTS
            .iter()
            .find(|point| point.name == OLD)
            .unwrap();
        drop(open_at(&copy, other, old.project));
        let before = database(&copy, other);
        for name in ["pipeline.status", "finding.list", "entity.list"] {
            copy.engine()
                .run_command(name, with(project, &json!({})))
                .unwrap();
        }
        assert_eq!(backups(&project_dir(&copy, project), "project.db").len(), 1);
        assert!(database(&copy, other) == before, "别的项目不动");
        assert!(backups(&project_dir(&copy, other), "project.db").is_empty());
    });
}

/// 经 MCP 与 `doc.list` 一样升级；提示交给这次请求，不带本机路径。没授权的项目碰不到。
#[test]
fn nfr_006_mcp_upgrades_like_doc_list_and_only_when_allowed() {
    check(|env, project| {
        let engine = |copy: &Env, allowed: &str| {
            let mut engine = copy.engine().with_via(Via::Mcp);
            engine.mcp_access = Some(Arc::new(clairmap_contracts::mcp::McpClientConfig {
                projects: vec![allowed.into()],
                ..Default::default()
            }));
            engine
        };
        for name in ["doc.list", "pipeline.status", "finding.list", "entity.list"] {
            let copy = pristine(env);
            let (reply, advice) = project::capture_upgrade_advice(|| {
                engine(&copy, project).run_command(name, with(project, &json!({})))
            });
            reply.unwrap_or_else(|error| panic!("{name}：{error:?}"));
            assert_eq!(advice.len(), 1, "{name}：{advice:?}");
            assert_eq!(advice[0].params["project"], project);
            assert!(advice[0].message.contains("旧版程序以后打不开"), "{name}");
            let root = copy.root().display().to_string();
            assert!(!advice[0].message.contains(&root), "{name}：不给本机路径");

            let copy = pristine(env);
            let before = database(&copy, project);
            engine(&copy, "01900000-0000-7000-8000-000000000001")
                .run_command(name, with(project, &json!({})))
                .unwrap_err();
            assert!(
                database(&copy, project) == before,
                "{name}：没授权的项目不动"
            );
        }
    });
}

/// 备份目录里还有别的版本留下的更新的备份：提示指这次升级前的那份，不是最新的一份。
#[test]
fn nfr_006_the_upgrade_notice_names_the_matching_backup() {
    check(|env, project| {
        let copy = pristine(env);
        let old = FREEZE_POINTS
            .iter()
            .find(|point| point.name == OLD)
            .unwrap();
        let dir = project_dir(&copy, project).join("backups");
        fs::create_dir_all(&dir).unwrap();
        clairmap_platform::ensure_private_dir(&dir).unwrap();
        let decoy = "project.db.29990101T000000Z.vaud-2_rsk-9.pre-migrate.bak";
        fs::write(dir.join(decoy), "别的版本留下的").unwrap();
        let engine = copy.engine();
        engine
            .run_command("pipeline.status", with(project, &json!({})))
            .unwrap();
        let message = upgrade_message(&engine);
        assert!(
            message.contains(&format!(".v{}.pre", version_text(old.project))),
            "{message}"
        );
        assert!(!message.contains(decoy), "{message}");
    });
}

/// 库比程序新：请用户升级程序，不叫他去升级项目库，库不动。
#[test]
fn nfr_006_a_newer_project_asks_for_a_newer_program() {
    check(|env, project| {
        let copy = pristine(env);
        let db = open_at(&copy, project, &latest());
        db.tamper_for_tests("UPDATE sys_migration SET version=99 WHERE module='rsk' AND version=(SELECT max(version) FROM sys_migration WHERE module='rsk')")
            .unwrap();
        drop(db);
        let before = database(&copy, project);
        for name in [
            "pipeline.status",
            "pipeline.run",
            "finding.list",
            "entity.list",
        ] {
            let error = copy
                .engine()
                .run_command(name, with(project, &json!({})))
                .unwrap_err();
            assert_eq!(error.code, ErrorCode::Conflict, "{name}：{error:?}");
            assert!(error.message.contains("升级程序"), "{name}：{error:?}");
            assert!(error.hint.is_none(), "{name}：{error:?}");
        }
        assert!(database(&copy, project) == before);
    });
}

/// 不管旧到哪一版，头一条就看状态都正常。
#[test]
fn nfr_006_the_first_command_works_from_every_frozen_version() {
    for point in FREEZE_POINTS {
        println!("{}", point.name);
        run_point_with_legacy(
            point.name,
            None,
            None,
            None,
            Some(|env, project| {
                let copy = pristine(env);
                let reply = copy
                    .engine()
                    .run_command("pipeline.status", with(project, &json!({})))
                    .unwrap_or_else(|error| panic!("{error:?}"));
                assert_eq!(reply.data["segments"][0]["segment"], "parse");
            }),
        );
    }
}
