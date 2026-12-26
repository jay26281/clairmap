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
    seed(
        db,
        AuditAction::RiskAnalyze,
        &[
            &format!(
                "UPDATE grf_doc_projection SET reason='stale_input', published_input='{input}',
                 pending_input='{input}', published_generation=1 WHERE document_id='{FILE_DOC}'"
            ),
            "UPDATE grf_projection_state SET phase='pending', reason='stale_input', policy_revision=3,
             scan_complete=1, target_documents=1, published_documents=1, pending_documents=1",
            &format!("INSERT INTO rsk_pending VALUES ('document','{FILE_DOC}','visibility',$HLC,NULL)"),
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
            ("doc.facets", json!({})),
            ("entity.list", json!({})),
            ("relation.list", json!({})),
            ("search.text", json!({"query": "报告"})),
            ("search.project-text", json!({"query": "报告"})),
            ("search.index-status", json!({})),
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
            let status = engine
                .run_command("pipeline.status", with(project, &json!({})))
                .unwrap_or_else(|error| panic!("{name} 之后看状态：{error:?}"));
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
            ("finding.marks", json!({"doc": [FILE_DOC]})),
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
        // 停在风险模块升到一半的地方。
        for risk in [1, 2, 5, 8] {
            let versions: Vec<_> = old
                .project
                .iter()
                .map(|&(module, version)| (module, if module == "rsk" { risk } else { version }))
                .collect();
            for name in ["pipeline.status", "pipeline.run", "finding.list"] {
                let copy = pristine(env);
                drop(open_at(&copy, project, &versions));
                copy.engine()
                    .run_command(name, with(project, &json!({})))
                    .unwrap_or_else(|error| panic!("停在 {risk} 后跑 {name}：{error:?}"));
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
            ("升级过的库", latest(), "rsk_doc_profile_indexed"),
        ] {
            let copy = pristine(env);
            let db = open_at(&copy, project, &versions);
            db.tamper_for_tests(&format!("DROP INDEX {index}")).unwrap();
            drop(db);
            damaged(&copy, project, what);
        }
    });
}
