//! 用 ext@2 的表重放旧版收词和资料注销，再用当前项目会话升级。
use std::process::Command;
use std::time::Instant;

use serde_json::{Value, json};

use super::{Db, DbKind, Env, OpSpec, Path, ReadOnlyDb, SqlError, Upgraded, Via, backups, project};
use crate::infra::crypto::keystore::{
    ClientIdentity, ProjectKeys, load_master_key, open_project_keys,
};
use crate::infra::db::tests::migration_backup::{PausePoint, with_migration_pause};
use crate::infra::db::{Query, Tx, has_migration, hex_lower, meta_get};
use crate::modules::{extract, ingest, llm, parse};
use crate::paths::PathOverrides;
use crate::{Engine, config::EnvSource};
use clairmap_contracts::audit::AuditAction;
use clairmap_contracts::llm_cmd::LlmModelDictionaryList;

const OLD: &str = "graph_xref_risk_upstream_wait";
const LIVE_DOC: &str = "doc_71000000000000000000000000000011";
const DELETED_DOC: &str = "doc_71000000000000000000000000000012";
const AMBIGUOUS_DOC: &str = "doc_71000000000000000000000000000013";
const LIVE: &str = "春灯统筹部";
const DELETED: &str = "秦海澜";
const MISSING: &str = "黎袖云";
const AMBIGUOUS: &str = "岑静仪";
const PERSON: &str = "clairmap.model-dictionary.person";
const DEPARTMENT: &str = "clairmap.model-dictionary.department";
const SYSTEM: &str = "clairmap.model-dictionary.business-system";
const HEADER_ATTRIBUTES: &str = r#"[{"name":"source_partition","value":"header_map"},{"name":"model_column","value":"fixture"}]"#;
const CRASH_PROJECT: &str = "CLAIRMAP_TEST_MODEL_SOURCE_CRASH_PROJECT";
const CRASH_EXIT: i32 = 47;

fn write_fixture(
    db: &Db,
    action: AuditAction,
    write: impl FnOnce(&mut Tx<'_>) -> Result<(), SqlError>,
) {
    db.write(OpSpec::new(action, Via::Cli), write)
        .expect("写旧库夹具");
}

fn seed_file(tx: &mut Tx<'_>, document: &str) -> Result<(), SqlError> {
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    let suffix = document.trim_start_matches("doc_");
    let object = format!("{suffix}{suffix}");
    let batch = crate::infra::ids::uuid_v7().expect("夹具批次 ID");
    let origin = format!("prv_{suffix}");
    tx.execute(
        "INSERT INTO ing_document (document_id, object_id, sha256, size, created_by, created_hlc)
         VALUES (?1,?2,?2,5,?3,?4)",
        &[
            document.into(),
            object.as_str().into(),
            client.as_str().into(),
            hlc.into(),
        ],
    )?;
    tx.execute(
        "INSERT INTO ing_batch (batch_id, kind, on_duplicate, created_by, created_hlc)
         VALUES (?1,'import','append',?2,?3)",
        &[batch.as_str().into(), client.as_str().into(), hlc.into()],
    )?;
    tx.execute(
        "INSERT INTO ing_provenance (provenance_id, batch_id, document_id, method, ordinal,
                                     file_name, size, created_by, created_hlc)
         VALUES (?1,?2,?3,'file',0,'成绩表.xlsx',5,?4,?5)",
        &[
            origin.as_str().into(),
            batch.as_str().into(),
            document.into(),
            client.as_str().into(),
            hlc.into(),
        ],
    )?;
    Ok(())
}

fn old_header_publication(
    tx: &mut Tx<'_>,
    document: &str,
    kind: &str,
    words: &[&str],
) -> Result<(), SqlError> {
    let shape = format!(r#"{{"rows":{},"columns":1}}"#, words.len() + 1);
    let mut blocks = vec![
        ("table", Some(shape.as_str()), "", None),
        (
            "table_cell",
            Some(r#"{"row":0,"column":0,"row_span":1,"col_span":1}"#),
            "名单",
            Some(0),
        ),
    ];
    let cells: Vec<_> = (1..=words.len())
        .map(|n| format!(r#"{{"row":{n},"column":0,"row_span":1,"col_span":1}}"#))
        .collect();
    blocks.extend(
        cells
            .iter()
            .zip(words)
            .map(|(attrs, word)| ("table_cell", Some(attrs.as_str()), *word, Some(0))),
    );
    parse::seed_current_text(tx, document, &blocks)?;
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    for (index, raw) in words.iter().enumerate() {
        let block = tx.query_view().query_text(
            "SELECT block_id FROM prs_block WHERE document_id=?1 AND generation=0 AND seq=?2",
            &[document.into(), ((index + 2) as i64).into()],
        )?;
        let mention = format!("men_{}", block.replace('-', "").to_ascii_lowercase());
        tx.execute(
            "INSERT INTO ext_mention (mention_id,document_id,block_id,span_start,span_end,
              entity_type,raw,extractor_id,extractor_version,confidence,attributes,created_by,created_hlc)
             VALUES (?1,?2,?3,0,?4,?5,?6,'clairmap.llm','1',0.5,?7,?8,?9)",
            &[mention.as_str().into(), document.into(), block.as_str().into(), (raw.len() as i64).into(),
              kind.into(), (*raw).into(), HEADER_ATTRIBUTES.into(), client.as_str().into(), hlc.into()],
        )?;
    }
    let job = crate::infra::ids::uuid_v7().expect("夹具任务 ID");
    tx.execute(
        "INSERT INTO llm_job(run_id,task,document_id,priority,state,created_hlc,updated_hlc)
         VALUES (?1,'header_map',?2,1,'done',?3,?3)",
        &[job.as_str().into(), document.into(), hlc.into()],
    )?;
    Ok(())
}

fn old_dictionary(
    tx: &mut Tx<'_>,
    id: &str,
    kind: &str,
    name: &str,
    words: &[&str],
) -> Result<(), SqlError> {
    let mut source = format!(
        "format_version = 1\nid = \"{id}\"\nname = \"{name}\"\nversion = \"1.0.0\"\nkind = \"keywords\"\nproduces = \"{kind}\"\ncase_insensitive = true\nwhole_word = true\n"
    );
    let mut words = words.to_vec();
    words.sort_unstable();
    for word in words {
        source.push_str(&format!("\n[[entries]]\nkey = \"{word}\"\n"));
    }
    let digest = hex_lower(&clairmap_rules::pack::text_digest(&source));
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    tx.execute(
        "INSERT INTO ext_project_dict (dict_id,version,kind,digest,source,signed,enabled,created_by,created_hlc)
         VALUES (?1,'1.0.0','keywords',?2,?3,0,1,?4,?5)
         ON CONFLICT(dict_id) DO UPDATE SET digest=excluded.digest,source=excluded.source,
                                          updated_by=?4,updated_hlc=?5",
        &[id.into(), digest.as_str().into(), source.as_str().into(), client.as_str().into(), hlc.into()],
    )?;
    Ok(())
}

fn old_delete(db: &Db, document: &str) {
    let plan = db
        .read(|view| Ok(ingest::file_removal(view, document)))
        .expect("旧库删除计划")
        .expect("资料可注销");
    write_fixture(db, AuditAction::DocumentDelete, |tx| {
        assert_eq!(plan.apply(tx, true)?, 1);
        ingest::retire_visibility(tx, document, ingest::DocumentVisibility::Deleted)?;
        parse::retire_document(tx, document)?;
        extract::retire_document(tx, document, extract::RetirementScope::Deleted, &|tx, _| {
            llm::cancel_document(tx, document)?;
            Ok(())
        })?;
        Ok(())
    });
}

fn seed_screenshot_case(db: &Db, _: &ProjectKeys, _: &ClientIdentity, _: &str) {
    write_fixture(db, AuditAction::Import, |tx| seed_file(tx, DELETED_DOC));
    write_fixture(db, AuditAction::LlmQueueChange, |tx| {
        old_header_publication(tx, DELETED_DOC, "person", &[DELETED])?;
        old_dictionary(tx, PERSON, "person", "模型收集的项目词典：姓名", &[DELETED])
    });
    old_delete(db, DELETED_DOC);
}

fn seed_all_cases(db: &Db, _: &ProjectKeys, _: &ClientIdentity, _: &str) {
    write_fixture(db, AuditAction::Import, |tx| {
        for doc in [LIVE_DOC, DELETED_DOC, AMBIGUOUS_DOC] {
            seed_file(tx, doc)?;
        }
        Ok(())
    });
    write_fixture(db, AuditAction::LlmQueueChange, |tx| {
        old_dictionary(tx, PERSON, "person", "模型收集的项目词典：姓名", &[MISSING])
    });
    write_fixture(db, AuditAction::LlmQueueChange, |tx| {
        old_header_publication(tx, AMBIGUOUS_DOC, "person", &[AMBIGUOUS])?;
        old_dictionary(
            tx,
            PERSON,
            "person",
            "模型收集的项目词典：姓名",
            &[MISSING, AMBIGUOUS],
        )
    });
    write_fixture(db, AuditAction::LlmQueueChange, |tx| {
        old_header_publication(tx, LIVE_DOC, "department", &[LIVE])?;
        old_dictionary(
            tx,
            DEPARTMENT,
            "department",
            "模型收集的项目词典：部门",
            &[LIVE],
        )
    });
    write_fixture(db, AuditAction::LlmQueueChange, |tx| {
        old_header_publication(tx, DELETED_DOC, "person", &[DELETED])?;
        old_dictionary(
            tx,
            PERSON,
            "person",
            "模型收集的项目词典：姓名",
            &[MISSING, AMBIGUOUS, DELETED],
        )
    });
    old_delete(db, DELETED_DOC);
}

fn command(engine: &Engine, name: &str, params: Value) -> Value {
    let reply = engine.run_command(name, params).expect("执行验收命令");
    assert!(reply.error.is_none(), "{name}：{:?}", reply.error);
    reply.data
}

fn states(view: &Query<'_>) -> Result<Vec<(String, bool, Option<String>)>, SqlError> {
    let list: LlmModelDictionaryList = extract::model_dictionary_list(view)?;
    let mut rows: Vec<_> = list
        .items
        .into_iter()
        .map(|term| (term.text, term.enabled, term.reason))
        .collect();
    rows.sort();
    Ok(rows)
}

fn check_all_cases(upgraded: &Upgraded) {
    let mut expected = [
        (LIVE.to_owned(), true, None),
        (DELETED.to_owned(), false, Some("来源资料已注销".to_owned())),
        (MISSING.to_owned(), true, Some("来源未知".to_owned())),
        (AMBIGUOUS.to_owned(), true, Some("来源未知".to_owned())),
    ];
    expected.sort();
    assert_eq!(upgraded.session.db.read(states).unwrap(), expected);

    let engine = upgraded.env.engine();
    let result = command(
        &engine,
        "doc.delete",
        json!({"project":upgraded.project_id,"document":LIVE_DOC,"yes":true}),
    );
    assert_eq!(result["model_dictionary_stopped"], 1);
    assert_eq!(result["model_dictionary_unknown"], 2);
    let receipt = result.to_string();
    assert!(
        [LIVE, DELETED, MISSING, AMBIGUOUS]
            .iter()
            .all(|word| !receipt.contains(word))
    );
    let now = upgraded.session.db.read(states).unwrap();
    assert!(
        now.iter()
            .any(|(text, enabled, _)| text == LIVE && !enabled)
    );
    assert_eq!(
        now.iter()
            .filter(|(_, enabled, reason)| {
                *enabled && reason.as_deref() == Some("来源未知")
            })
            .count(),
        2
    );
}

#[test]
fn llm_006_nfr_006_397_upgrades_proven_deleted_and_unknown_sources() {
    super::run_point_with_legacy(OLD, Some(seed_all_cases), Some(check_all_cases), None, None);
}

fn read_old_project<T>(
    env: &Env,
    dir: &Path,
    project_id: &str,
    path: &Path,
    read: impl FnOnce(&Query<'_>) -> Result<T, SqlError>,
) -> T {
    let master = load_master_key(&env.key_dir()).unwrap();
    let keys = open_project_keys(&master, dir, project_id).unwrap();
    ReadOnlyDb::open(
        path,
        &keys.db_key(),
        DbKind::Project {
            project_id: project_id.into(),
        },
    )
    .unwrap()
    .read(read)
    .unwrap()
}

// REQ: NFR-006
#[test]
fn migration_model_dictionary_source_child() {
    let Ok(project_id) = std::env::var(CRASH_PROJECT) else {
        return;
    };
    let root = std::env::current_dir().unwrap();
    let engine = Engine::with_overrides(PathOverrides {
        key_dir: Some(root.join("keys")),
        data_dir: Some(root.join("data")),
    })
    .with_env(EnvSource::fixed([]));
    let runtime = engine.runtime().unwrap();
    with_migration_pause(
        PausePoint::BeforeCommit,
        || std::process::exit(CRASH_EXIT),
        || {
            project::open_session_for_read(&runtime.project_env(), &project_id)
                .expect("升级应在提交前中断");
        },
    );
    panic!("升级未中断");
}

fn crash_before_commit(env: &Env, project_id: &str) {
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "infra::db::tests::upgrade::dictionary_sources::migration_model_dictionary_source_child"])
        .env(CRASH_PROJECT, project_id)
        .current_dir(env.root())
        .status().unwrap();
    assert_eq!(status.code(), Some(CRASH_EXIT));

    let dir = project::project_dir(&env.data_dir(), project_id);
    let backup = backups(&dir, project::PROJECT_DB_FILE);
    assert_eq!(backup.len(), 1);
    let path = dir.join(project::PROJECT_DB_FILE);
    let old = |view: &Query<'_>| -> Result<_, SqlError> {
        assert!(!has_migration(view, "ext", 3)?);
        assert_eq!(
            view.query_i64(
                "SELECT count(*) FROM sqlite_schema WHERE name='ext_model_dict_source'",
                &[]
            )?,
            0
        );
        meta_get(view, "migration_upgrade")
    };
    let snapshot = env.root().join("restored-fixture.db");
    std::fs::copy(dir.join("backups").join(&backup[0]), &snapshot).unwrap();
    assert_eq!(
        read_old_project(env, &dir, project_id, &path, old),
        read_old_project(env, &dir, project_id, &snapshot, old),
        "词条补登与升级起点均随未提交事务回滚"
    );
}

#[test]
fn llm_006_nfr_006_397_reopen_after_interrupted_source_backfill() {
    super::run_point_with_legacy(
        OLD,
        Some(seed_all_cases),
        Some(check_all_cases),
        None,
        Some(crash_before_commit),
    );
}

fn check_new_screenshot(upgraded: &Upgraded) {
    let engine = upgraded.env.engine();
    command(
        &engine,
        "llm.config-add",
        json!({
            "name":"fixture", "protocol":"openai", "base_url":"http://127.0.0.1:9/v1",
            "model":"fixture-4b", "tier":1
        }),
    );
    let path = upgraded.env.root().join("截图.bmp");
    std::fs::write(&path, "合成截图占位").unwrap();
    let imported = command(
        &engine,
        "import",
        json!({
            "project":upgraded.project_id, "paths":[path], "no_parse":true
        }),
    );
    let doc = imported["items"][0]["document_id"].as_str().unwrap();
    write_fixture(&upgraded.session.db, AuditAction::Parse, |tx| {
        parse::seed_current_text(tx, doc, &[("paragraph", None, "成绩登记：秦海澜", None)])
    });
    let run = command(
        &engine,
        "extract.run",
        json!({"project":upgraded.project_id, "doc":doc}),
    );
    assert_eq!(run["documents"], 1, "确实抽取了截图");
    let mentions = command(
        &engine,
        "mention.list",
        json!({
            "project":upgraded.project_id,"doc":doc,"entity_type":"person"
        }),
    );
    let model_hits = mentions["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|term| term["rule"] == "dict/clairmap.model-dictionary.person")
        .count();
    assert_eq!(model_hits, 0);
    assert_eq!(
        upgraded.session.db.read(states).unwrap(),
        vec![(DELETED.to_owned(), false, Some("来源资料已注销".to_owned()))]
    );
}

#[test]
fn llm_006_nfr_006_397_old_table_deleted_before_upgrade_does_not_match_screenshot() {
    super::run_point_with_legacy(
        OLD,
        Some(seed_screenshot_case),
        Some(check_new_screenshot),
        None,
        None,
    );
}

fn seed_thousand_terms(db: &Db, _: &ProjectKeys, _: &ClientIdentity, _: &str) {
    let specs = [
        (LIVE_DOC, PERSON, "person", "模型收集的项目词典：姓名"),
        (
            DELETED_DOC,
            DEPARTMENT,
            "department",
            "模型收集的项目词典：部门",
        ),
        (
            AMBIGUOUS_DOC,
            SYSTEM,
            "business_system",
            "模型收集的项目词典：系统",
        ),
    ];
    write_fixture(db, AuditAction::Import, |tx| {
        for (doc, _, _, _) in specs {
            seed_file(tx, doc)?;
        }
        Ok(())
    });
    // 旧版模型词典每类最多 128 条。其余 616 条放在普通项目词典，
    // 用一份旧库计时并核对普通词典没有被模型来源补登影响。
    for (doc, id, kind, name) in specs {
        let words: Vec<_> = (0..128).map(|i| format!("{kind}-fixture-{i:03}")).collect();
        let words: Vec<_> = words.iter().map(String::as_str).collect();
        write_fixture(db, AuditAction::LlmQueueChange, |tx| {
            old_header_publication(tx, doc, kind, &words)?;
            old_dictionary(tx, id, kind, name, &words)
        });
    }
    // 再重放 616 条共同来源。旧版收词遇到同词不会改写词典，升级仍须补登。
    let people: Vec<_> = (0..128).map(|i| format!("person-fixture-{i:03}")).collect();
    for (index, count) in [128, 128, 128, 128, 104].into_iter().enumerate() {
        let doc = format!("doc_{:032x}", index + 200);
        let words: Vec<_> = people[..count].iter().map(String::as_str).collect();
        write_fixture(db, AuditAction::Import, |tx| seed_file(tx, &doc));
        write_fixture(db, AuditAction::LlmQueueChange, |tx| {
            old_header_publication(tx, &doc, "person", &words)
        });
    }
    let words: Vec<_> = (0..616)
        .map(|i| format!("personal-fixture-{i:03}"))
        .collect();
    let words: Vec<_> = words.iter().map(String::as_str).collect();
    write_fixture(db, AuditAction::RuleChange, |tx| {
        old_dictionary(
            tx,
            "example.upgrade-fixture",
            "person",
            "补登评测夹具",
            &words,
        )
    });
}

fn time_upgrade(env: &Env, project_id: &str) {
    let (runtime, _) = env.open().unwrap();
    let start = Instant::now();
    let session = project::open_session_for_read(&runtime.project_env(), project_id).unwrap();
    println!(
        "旧项目库 1000 条词条升级（含备份）耗时 {:.3} 秒",
        start.elapsed().as_secs_f64()
    );
    drop(session);
}

fn check_thousand_terms(upgraded: &Upgraded) {
    upgraded
        .session
        .db
        .read(|view| {
            let model = states(view)?;
            assert_eq!(model.len(), 384);
            assert_eq!(
                view.query_i64(
                    "SELECT count(*) FROM ext_model_dict_source WHERE deleted=0",
                    &[]
                )?,
                1000
            );
            assert!(
                model
                    .iter()
                    .all(|(_, enabled, reason)| *enabled && reason.is_none())
            );
            let summary = upgraded
                .runtime
                .global
                .read(|global| extract::dict_list(global, Some(view)))
                .expect("查询普通项目词典");
            let ordinary = summary
                .items
                .iter()
                .find(|row| row.id == "example.upgrade-fixture")
                .unwrap();
            assert_eq!(ordinary.entries, 616);
            Ok(())
        })
        .unwrap();
}

#[test]
fn llm_006_nfr_006_397_upgrade_times_a_thousand_old_terms() {
    super::run_point_with_legacy(
        OLD,
        Some(seed_thousand_terms),
        Some(check_thousand_terms),
        None,
        Some(time_upgrade),
    );
}
