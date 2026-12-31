//! 用 ext@2 的表重放旧版收词和资料注销，再用当前项目会话升级。
use std::process::Command;
use std::time::{Duration, Instant};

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
const MIDDLE_DOC: &str = "doc_71000000000000000000000000000014";
const FIRST_DOC: &str = "doc_71000000000000000000000000000015";
const LIVE: &str = "春灯统筹部";
const DELETED: &str = "秦海澜";
const MISSING: &str = "黎袖云";
const AMBIGUOUS: &str = "岑静仪";
const MIDDLE: &str = "杜嘉玟";
const CONTROL: &str = "汤雨宁";
const PERSON: &str = "clairmap.model-dictionary.person";
const DEPARTMENT: &str = "clairmap.model-dictionary.department";
const SYSTEM: &str = "clairmap.model-dictionary.business-system";
const HEADER_ATTRIBUTES: &str = r#"[{"name":"source_partition","value":"header_map"},{"name":"model_column","value":"fixture"}]"#;
const CRASH_PROJECT: &str = "CLAIRMAP_TEST_MODEL_SOURCE_CRASH_PROJECT";
const CRASH_POINT: &str = "CLAIRMAP_TEST_MODEL_SOURCE_CRASH_POINT";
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
    parse::seed_stable_current_text(tx, document, &blocks)?;
    seed_parse_and_classification_evidence(tx, document)?;
    let head = parse::current_ir(&tx.query_view(), document)?.expect("夹具解析代");
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    for (index, raw) in words.iter().enumerate() {
        let block = tx.query_view().query_text(
            "SELECT block_id FROM prs_block WHERE document_id=?1 AND generation=?2 AND seq=?3",
            &[
                document.into(),
                head.generation.into(),
                ((index + 2) as i64).into(),
            ],
        )?;
        let mention = format!("men_{}", block.strip_prefix("blk_").expect("夹具块 ID"));
        tx.execute(
            "INSERT INTO ext_mention (mention_id,document_id,block_id,span_start,span_end,
              entity_type,raw,extractor_id,extractor_version,confidence,attributes,created_by,created_hlc)
             VALUES (?1,?2,?3,0,?4,?5,?6,'clairmap.llm','1',0.5,?7,?8,?9)
             ON CONFLICT(mention_id) DO UPDATE SET deleted=0,updated_by=?8,updated_hlc=?9",
            &[mention.as_str().into(), document.into(), block.as_str().into(), (raw.len() as i64).into(),
              kind.into(), (*raw).into(), HEADER_ATTRIBUTES.into(), client.as_str().into(), hlc.into()],
        )?;
    }
    let job = crate::infra::ids::uuid_v7().expect("夹具任务 ID");
    tx.execute(
        "INSERT INTO llm_job(run_id,task,document_id,priority,state,created_hlc,updated_hlc,header_generation)
         VALUES (?1,'header_map',?2,1,'done',?3,?3,?4)",
        &[job.as_str().into(), document.into(), hlc.into(), head.generation.into()],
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
         ON CONFLICT(dict_id) DO UPDATE SET digest=excluded.digest,source=excluded.source,deleted=0,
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
        for doc in [LIVE_DOC, DELETED_DOC, AMBIGUOUS_DOC, MIDDLE_DOC, FIRST_DOC] {
            seed_file(tx, doc)?;
        }
        Ok(())
    });
    write_fixture(db, AuditAction::LlmQueueChange, |tx| {
        old_header_publication(tx, FIRST_DOC, "person", &[CONTROL])?;
        old_dictionary(tx, PERSON, "person", PERSON_TITLE, &[MISSING, CONTROL])
    });
    write_fixture(db, AuditAction::LlmQueueChange, |tx| {
        old_header_publication(tx, AMBIGUOUS_DOC, "person", &[AMBIGUOUS])?;
        tx.execute(
            "UPDATE ext_mention SET created_by='other-fixture-client' WHERE document_id=?1",
            &[AMBIGUOUS_DOC.into()],
        )?;
        old_dictionary(
            tx,
            PERSON,
            "person",
            "模型收集的项目词典：姓名",
            &[MISSING, AMBIGUOUS, CONTROL],
        )
    });
    write_fixture(db, AuditAction::LlmQueueChange, |tx| {
        old_header_publication(tx, MIDDLE_DOC, "person", &[MIDDLE])?;
        old_dictionary(
            tx,
            PERSON,
            "person",
            PERSON_TITLE,
            &[MISSING, AMBIGUOUS, CONTROL, MIDDLE],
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
            &[MISSING, AMBIGUOUS, CONTROL, MIDDLE, DELETED],
        )
    });
    old_delete(db, DELETED_DOC);
    old_delete(db, MIDDLE_DOC);
}

fn command(engine: &Engine, name: &str, params: Value) -> Value {
    let reply = engine.run_command(name, params).expect("执行验收命令");
    assert!(reply.error.is_none(), "{name}：{:?}", reply.error);
    reply.data
}

fn states(view: &Query<'_>) -> Result<Vec<(String, bool, Option<String>)>, SqlError> {
    // 此处只核对词条状态，提示的项目 ID 由命令端到端测试核对。
    let list: LlmModelDictionaryList = extract::model_dictionary_list(view, "fixture")?;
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
        (MIDDLE.to_owned(), false, Some("来源资料已注销".to_owned())),
        (CONTROL.to_owned(), true, None),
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
        [LIVE, DELETED, MISSING, AMBIGUOUS, CONTROL, MIDDLE]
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

#[test]
fn llm_006_nfr_006_plt_011_397_unknown_source_notice_after_upgrade() {
    super::run_point_with_legacy(
        OLD,
        Some(seed_all_cases),
        Some(|upgraded| {
            let engine = upgraded.env.engine();
            let list = command(
                &engine,
                "llm.dictionary-list",
                json!({"project":upgraded.project_id}),
            );
            let notice = &list["unknown_sources"];
            assert_eq!(notice["count"], 2);
            for word in [MISSING, AMBIGUOUS] {
                assert!(!notice.to_string().contains(word));
            }
            // 冻结点的当前项目是另一份归档，切到刚升级的项目再自检。
            command(
                &engine,
                "project.use",
                json!({"project":upgraded.project_id}),
            );
            let reply = engine
                .run_command("doctor", json!({}))
                .expect("运行 doctor");
            let finding = reply.data["findings"]
                .as_array()
                .unwrap()
                .iter()
                .find(|item| item["code"] == "MODEL_DICTIONARY_UNKNOWN_SOURCES")
                .expect("doctor 应提示当前项目的旧词条");
            assert_eq!(finding["message"], notice["message"]);
            assert_eq!(finding["fix"], notice["fix"]);
            assert!(finding.get("path").is_none());
        }),
        None,
        None,
    );
}

#[test]
fn llm_006_sec_011_plt_011_undo_upgrade_stop_is_confirmed_and_audited() {
    super::run_point_with_legacy(
        OLD,
        Some(seed_all_cases),
        Some(|upgraded| {
            let engine = upgraded.env.engine();
            let args = json!({"project":upgraded.project_id});
            let list = command(&engine, "llm.dictionary-list", args.clone());
            let notice = &list["upgrade"];
            assert_eq!(notice["stopped"], 2);
            assert_eq!(notice["restorable"], 2);
            assert!(
                notice["message"]
                    .as_str()
                    .unwrap()
                    .contains("已有的命中要 extract run --stale 后才退役")
            );
            for word in [DELETED, MIDDLE] {
                assert!(!notice.to_string().contains(word));
            }
            command(&engine, "project.use", args.clone());
            let doctor = engine.run_command("doctor", json!({})).unwrap();
            let finding = doctor.data["findings"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["code"] == "MODEL_DICTIONARY_UPGRADE_STOPPED")
                .unwrap();
            assert_eq!(finding["message"], notice["message"]);
            assert_eq!(finding["fix"], notice["fix"]);

            let action = "llm.dictionary-undo-upgrade";
            assert!(engine.run_command(action, args.clone()).is_err());
            let mut confirmation = engine.confirmation(action, args.clone()).unwrap().unwrap();
            assert_eq!(confirmation.params["project"], upgraded.project_id);
            assert!(confirmation.text.contains("预计最多恢复 2 条"));
            assert!(confirmation.text.contains("执行前"));
            assert!(!confirmation.text.contains(DELETED));
            confirmation.params["yes"] = json!(true);
            assert_eq!(command(&engine, action, confirmation.params)["restored"], 2);
            assert_eq!(
                command(
                    &engine,
                    action,
                    json!({"project":upgraded.project_id,"yes":true})
                )["restored"],
                0
            );
            let rows = upgraded.session.db.read(states).unwrap();
            for word in [DELETED, MIDDLE] {
                assert!(rows.contains(&(word.into(), true, Some("来源未知".into()))));
            }
            assert_hits(
                &engine,
                upgraded,
                &format!("{DELETED}\n{MIDDLE}\n{CONTROL}"),
                &[MIDDLE, CONTROL, DELETED],
            );
            let audit = command(
                &engine,
                "log.query",
                json!({"project":upgraded.project_id,"action":["rule_change"]}),
            );
            assert!(
                audit["events"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|row| row["detail"]["op"] == "model_dictionary_undo_upgrade"
                        && row["detail"]["restored"] == 2)
            );
            assert!(!audit.to_string().contains(DELETED));
            let listing = command(&engine, "llm.dictionary-list", args);
            assert_eq!(listing["upgrade"]["stopped"], 2);
            assert_eq!(listing["upgrade"]["restorable"], 0);
            assert_eq!(listing["upgrade"]["message"], "升级停用了 2 条词条。");
            let doctor = engine.run_command("doctor", json!({})).unwrap();
            let finding = doctor.data["findings"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["code"] == "MODEL_DICTIONARY_UPGRADE_STOPPED")
                .unwrap();
            assert_eq!(finding["message"], listing["upgrade"]["message"]);
        }),
        None,
        None,
    );
}

#[test]
fn llm_006_sec_011_upgrade_undo_confirmation_allows_a_smaller_set() {
    fn check(upgraded: &Upgraded, recollect_one: bool) {
        let engine = upgraded.env.engine();
        let other = upgraded.env.engine();
        let project = &upgraded.project_id;
        let action = "llm.dictionary-undo-upgrade";
        let mut confirmation = engine
            .confirmation(action, json!({"project":project}))
            .unwrap()
            .unwrap();
        assert!(confirmation.text.contains("预计最多恢复 2 条"));
        if recollect_one {
            write_fixture(&upgraded.session.db, AuditAction::LlmQueueChange, |tx| {
                extract::collect_model_dictionary_fixture(
                    tx,
                    LIVE_DOC,
                    [(clairmap_contracts::ontology::EntityType::Person, DELETED)],
                )?;
                Ok(())
            });
            let list = command(&other, "llm.dictionary-list", json!({"project":project}));
            assert_eq!(list["upgrade"]["restorable"], 1);
            assert!(
                list["upgrade"]["message"]
                    .as_str()
                    .unwrap()
                    .contains("仍停用 1 条")
            );
        } else {
            assert_eq!(
                command(&other, action, json!({"project":project,"yes":true}))["restored"],
                2
            );
        }
        confirmation.params["yes"] = json!(true);
        assert_eq!(
            command(&engine, action, confirmation.params)["restored"],
            u64::from(recollect_one)
        );
        let list = command(&other, "llm.dictionary-list", json!({"project":project}));
        assert_eq!(list["upgrade"]["message"], "升级停用了 2 条词条。");
    }
    let checks: [fn(&Upgraded); 2] = [
        |upgraded| check(upgraded, true),
        |upgraded| check(upgraded, false),
    ];
    for check in checks {
        super::run_point_with_legacy(OLD, Some(seed_all_cases), Some(check), None, None);
    }
}

#[test]
fn llm_006_upgrade_undo_preserves_the_existing_dictionary_at_capacity() {
    super::run_point_with_legacy(
        OLD,
        Some(seed_all_cases),
        Some(|upgraded| {
            use clairmap_contracts::ontology::EntityType;
            use std::collections::BTreeSet;

            let engine = upgraded.env.engine();
            let project = &upgraded.project_id;
            let args = json!({"project":project});
            let before = command(&engine, "llm.dictionary-list", args.clone());
            assert_eq!(before["upgrade"]["stopped"], 2);
            assert_eq!(before["upgrade"]["restorable"], 2);

            let words: Vec<_> = (0..124).map(|i| format!("name-{i:03}")).collect();
            write_fixture(&upgraded.session.db, AuditAction::LlmQueueChange, |tx| {
                assert_eq!(
                    extract::collect_model_dictionary_fixture(
                        tx,
                        LIVE_DOC,
                        words.iter().map(|word| (EntityType::Person, word.as_str())),
                    )?,
                    124
                );
                Ok(())
            });

            let full = command(&engine, "llm.dictionary-list", args.clone());
            let existing: BTreeSet<_> = full["items"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|row| row["kind"] == "person" && row["enabled"] == true)
                .map(|row| row["text"].as_str().unwrap())
                .collect();
            assert_eq!(existing.len(), 127);
            let result = command(
                &engine,
                "llm.dictionary-undo-upgrade",
                json!({"project":project,"yes":true}),
            );
            assert_eq!(result["restored"], 1, "两条中只能恢复一条");
            let after = command(&engine, "llm.dictionary-list", args);
            let enabled: BTreeSet<_> = after["items"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|row| row["kind"] == "person" && row["enabled"] == true)
                .map(|row| row["text"].as_str().unwrap())
                .collect();
            assert_eq!(enabled.len(), 128, "姓名词典须仍能完整读出");
            assert!(existing.is_subset(&enabled));
            let expected: Vec<_> = enabled.into_iter().collect();
            assert_hits(
                &engine,
                upgraded,
                &format!(
                    "{}\n{DELETED}\n{MIDDLE}",
                    existing.into_iter().collect::<Vec<_>>().join("\n")
                ),
                &expected,
            );
        }),
        None,
        None,
    );
}

#[test]
fn llm_006_upgrade_notice_keeps_stale_hint_when_dictionary_is_full() {
    super::run_point_with_legacy(
        OLD,
        Some(seed_screenshot_case),
        Some(|upgraded| {
            write_fixture(&upgraded.session.db, AuditAction::LlmQueueChange, |tx| {
                let words: Vec<_> = (0..128).map(|i| format!("name-{i:03}")).collect();
                let terms = words.iter().map(|word| {
                    (
                        clairmap_contracts::ontology::EntityType::Person,
                        word.as_str(),
                    )
                });
                assert_eq!(
                    extract::collect_model_dictionary_fixture(tx, LIVE_DOC, terms)?,
                    128
                );
                Ok(())
            });
            let list = command(
                &upgraded.env.engine(),
                "llm.dictionary-list",
                json!({"project":upgraded.project_id}),
            );
            assert_eq!(list["upgrade"]["restorable"], 0);
            let message = list["upgrade"]["message"].as_str().unwrap();
            assert!(message.contains("仍停用 1 条") && message.contains("extract run --stale"));
        }),
        None,
        None,
    );
}

#[test]
fn llm_006_undo_upgrade_stop_never_overrides_a_later_dictionary_revoke() {
    super::run_point_with_legacy(
        OLD,
        Some(seed_screenshot_case),
        Some(|upgraded| {
            let engine = upgraded.env.engine();
            let args = json!({"project":upgraded.project_id,"yes":true});
            command(&engine, "llm.dictionary-revoke", args.clone());
            command(
                &engine,
                "llm.dictionary-resume",
                json!({"project":upgraded.project_id}),
            );
            assert_eq!(
                command(&engine, "llm.dictionary-undo-upgrade", args)["restored"],
                0
            );
            assert!(upgraded.session.db.read(states).unwrap().is_empty());
        }),
        None,
        None,
    );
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
    let point = match std::env::var(CRASH_POINT).unwrap().as_str() {
        "backfill" => PausePoint::ModelSourcesBackfilled,
        "stop" => PausePoint::ModelDictionaryStopped,
        "commit" => PausePoint::BeforeCommit,
        _ => panic!("未知升级中断点"),
    };
    with_migration_pause(
        point,
        || std::process::exit(CRASH_EXIT),
        || {
            project::open_session_for_read(&runtime.project_env(), &project_id)
                .expect("升级应在提交前中断");
        },
    );
    panic!("升级未中断");
}

fn crash_during_upgrade(env: &Env, project_id: &str) {
    let mut original = None;
    for point in ["backfill", "stop", "commit"] {
        let backup = verify_interruption(env, project_id, point);
        let contents = std::fs::read(backup).unwrap();
        if let Some(original) = &original {
            assert!(contents == *original, "后续重试沿用原备份");
        } else {
            original = Some(contents);
        }
    }
}

fn verify_interruption(env: &Env, project_id: &str, point: &str) -> std::path::PathBuf {
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "infra::db::tests::upgrade::dictionary_sources::migration_model_dictionary_source_child"])
        .env(CRASH_PROJECT, project_id)
        .env(CRASH_POINT, point)
        .current_dir(env.root())
        .status().unwrap();
    assert_eq!(status.code(), Some(CRASH_EXIT), "{point}");

    let dir = project::project_dir(&env.data_dir(), project_id);
    // 续跑时库里已有部分步骤，另留一份带 `-partial` 的快照（storage.md 第 6.4 节），内容不变就沿用；起点的完整备份只有一份。
    let (partial, backup): (Vec<_>, Vec<_>) = backups(&dir, project::PROJECT_DB_FILE)
        .into_iter()
        .partition(|name| name.contains("-partial."));
    assert_eq!(backup.len(), 1, "起点的完整备份");
    assert_eq!(partial.len(), usize::from(point != "backfill"), "{point}");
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
        assert!(meta_get(view, "ext.model_dictionary_upgrade_stop")?.is_none());
        let applied = view.query_all(
            "SELECT module, version FROM sys_migration ORDER BY module, version",
            &[],
            |row| Ok((row.get_text(0)?, row.get_i64(1)?)),
        )?;
        Ok((meta_get(view, "migration_upgrade")?, states(view)?, applied))
    };
    let snapshot = dir.join("backups").join(&backup[0]);
    let (live, live_terms, live_steps) = read_old_project(env, &dir, project_id, &path, old);
    let (origin, origin_terms, mut origin_steps) =
        read_old_project(env, &dir, project_id, &snapshot, old);
    assert_eq!(live_terms, origin_terms, "词条补登随未提交事务回滚");
    // 每步迁移各自提交：`ing`、`prs` 的读法列、`ing` 的重新登记列和 `prs` 的读法号与回执已提交。
    // 升级起点随第一步登记，仍指向原备份。
    origin_steps.extend([
        ("ing".to_owned(), 5),
        ("ing".to_owned(), 6),
        ("prs".to_owned(), 4),
        ("prs".to_owned(), 5),
    ]);
    origin_steps.sort_unstable();
    assert_eq!(live_steps, origin_steps, "只多了排在前面的四步");
    let origin = origin.expect("备份里的版本登记");
    let origin = origin.strip_suffix('/').expect("备份取自升级之前");
    let mut target: Vec<_> = super::FREEZE_POINTS
        .last()
        .expect("冻结点清单")
        .project
        .iter()
        .map(|(module, version)| format!("{module}-{version}"))
        .collect();
    target.sort_unstable();
    assert_eq!(
        live.expect("升级登记"),
        format!("{}/{origin}", target.join("_")),
        "目标是这次升级的全部步骤，起点仍是原备份的版本"
    );
    snapshot
}

#[test]
fn llm_006_nfr_006_397_reopen_after_interrupted_source_backfill() {
    super::run_point_with_legacy(
        OLD,
        Some(seed_all_cases),
        Some(check_all_cases),
        None,
        Some(crash_during_upgrade),
    );
}

fn configure_model_dictionary_fixture(engine: &Engine) {
    command(
        engine,
        "llm.config-add",
        json!({
            "name":"fixture", "protocol":"openai", "base_url":"http://127.0.0.1:9/v1",
            "model":"fixture-4b", "tier":1
        }),
    );
}

fn assert_hits(engine: &Engine, upgraded: &Upgraded, words: &str, expected: &[&str]) -> String {
    configure_model_dictionary_fixture(engine);
    let path = upgraded.env.root().join("截图.bmp");
    std::fs::write(&path, "合成截图占位").unwrap();
    let imported = command(
        engine,
        "import",
        json!({
            "project":upgraded.project_id, "paths":[path], "no_parse":true
        }),
    );
    let doc = imported["items"][0]["document_id"].as_str().unwrap();
    write_fixture(&upgraded.session.db, AuditAction::Parse, |tx| {
        parse::seed_stable_current_text(tx, doc, &[("paragraph", None, words, None)])
    });
    assert_dictionary_hits(engine, upgraded, doc, expected);
    doc.to_owned()
}

fn assert_dictionary_hits(engine: &Engine, upgraded: &Upgraded, doc: &str, expected: &[&str]) {
    let run = command(
        engine,
        "extract.run",
        json!({"project":upgraded.project_id, "doc":doc}),
    );
    assert_eq!(run["documents"], 1, "确实抽取了截图");
    let mentions = command(
        engine,
        "mention.list",
        json!({
            "project":upgraded.project_id,"doc":doc,"entity_type":"person","limit":200
        }),
    );
    let mut model_hits: Vec<_> = mentions["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|term| term["rule"] == "dict/clairmap.model-dictionary.person")
        .filter_map(|term| term["raw"].as_str())
        .collect();
    model_hits.sort_unstable();
    assert_eq!(model_hits, expected);
}

fn check_new_screenshot(upgraded: &Upgraded) {
    assert_hits(
        &upgraded.env.engine(),
        upgraded,
        &format!("{DELETED}\n{CONTROL}"),
        &[CONTROL],
    );
    assert_eq!(
        upgraded.session.db.read(states).unwrap(),
        [
            (CONTROL.to_owned(), true, None),
            (DELETED.to_owned(), false, Some("来源资料已注销".to_owned())),
        ]
    );
}

fn seed_screenshot_with_control(db: &Db, keys: &ProjectKeys, client: &ClientIdentity, id: &str) {
    seed_screenshot_case(db, keys, client, id);
    write_fixture(db, AuditAction::Import, |tx| seed_file(tx, LIVE_DOC));
    write_fixture(db, AuditAction::LlmQueueChange, |tx| {
        old_header_publication(tx, LIVE_DOC, "person", &[CONTROL])?;
        old_dictionary(tx, PERSON, "person", PERSON_TITLE, &[DELETED, CONTROL])
    });
}

#[test]
fn llm_006_nfr_006_397_old_table_deleted_before_upgrade_does_not_match_screenshot() {
    super::run_point_with_legacy(
        OLD,
        Some(seed_screenshot_with_control),
        Some(check_new_screenshot),
        None,
        None,
    );
}

fn check_archived_dictionary_read(env: &Env, project_id: &str) {
    let engine = env.engine();
    command(&engine, "project.archive", json!({"project":project_id}));
    let list = command(
        &engine,
        "llm.dictionary-list",
        json!({"project":project_id}),
    );
    assert_eq!(list["items"][0]["text"], DELETED);
    assert_eq!(list["items"][0]["enabled"], true);
    assert_eq!(list["items"][0]["reason"], "来源未知");
    let dir = project::project_dir(&env.data_dir(), project_id);
    let path = dir.join(project::PROJECT_DB_FILE);
    assert!(!read_old_project(env, &dir, project_id, &path, |view| {
        has_migration(view, "ext", 3)
    }));
    assert!(backups(&dir, project::PROJECT_DB_FILE).is_empty());
    command(&engine, "project.unarchive", json!({"project":project_id}));
}

#[test]
fn llm_006_nfr_006_rework_archived_dictionary_list_leaves_old_project_read_only() {
    super::run_point_with_legacy(
        OLD,
        Some(seed_screenshot_case),
        None,
        None,
        Some(check_archived_dictionary_read),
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
    let elapsed = start.elapsed();
    println!(
        "旧项目库 1000 条词条升级（含备份）耗时 {:.3} 秒",
        elapsed.as_secs_f64()
    );
    assert!(elapsed < Duration::from_secs(30));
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

const PERSON_TITLE: &str = "模型收集的项目词典：姓名";
const REVOKED: &str = "clairmap.model-dictionary.revoked";

fn single_person(tx: &mut Tx<'_>) -> Result<(), SqlError> {
    old_dictionary(tx, PERSON, "person", PERSON_TITLE, &[DELETED])
}

fn old_reset(db: &Db) {
    write_fixture(db, AuditAction::RuleChange, |tx| {
        let client = tx.client_id().to_owned();
        let stamp = tx.hlc_packed();
        tx.execute(
            "UPDATE ext_project_dict SET deleted=1,updated_by=?1,updated_hlc=?2 WHERE dict_id=?3",
            &[client.as_str().into(), stamp.into(), PERSON.into()],
        )?;
        old_dictionary(tx, REVOKED, "person", "模型词典已撤销", &[])
    });
    write_fixture(db, AuditAction::RuleChange, |tx| {
        let client = tx.client_id().to_owned();
        let stamp = tx.hlc_packed();
        tx.execute(
            "UPDATE ext_project_dict SET deleted=1,updated_by=?1,updated_hlc=?2 WHERE dict_id=?3",
            &[client.as_str().into(), stamp.into(), REVOKED.into()],
        )?;
        Ok(())
    });
}

#[test]
fn llm_006_nfr_006_reset_ignores_previously_replaced_input() {
    super::run_point_with_legacy(
        OLD,
        Some(|db, _, _, _| {
            write_fixture(db, AuditAction::Import, |tx| {
                for doc in [LIVE_DOC, FIRST_DOC, MIDDLE_DOC, DELETED_DOC] {
                    seed_file(tx, doc)?;
                }
                Ok(())
            });
            for _ in 0..2 {
                write_fixture(db, AuditAction::Parse, |tx| {
                    parse::seed_stable_current_text(
                        tx,
                        LIVE_DOC,
                        &[("paragraph", None, "会议次序另行通知。", None)],
                    )?;
                    seed_parse_and_classification_evidence(tx, LIVE_DOC)
                });
            }
            old_reset(db);
            write_fixture(db, AuditAction::LlmQueueChange, |tx| {
                tx.execute(
                    "INSERT INTO llm_job(run_id,task,document_id,priority,state,created_hlc,updated_hlc,header_generation)
                     VALUES ('fixture-body-after-reset','block_extract',?1,1,'done',?2,?2,1)",
                    &[LIVE_DOC.into(), tx.hlc_packed().into()],
                )?;
                Ok(())
            });
            for (doc, words) in [
                (FIRST_DOC, &[MIDDLE][..]),
                (DELETED_DOC, &[MIDDLE, DELETED][..]),
                (MIDDLE_DOC, &[MIDDLE, DELETED, CONTROL][..]),
            ] {
                write_fixture(db, AuditAction::LlmQueueChange, |tx| {
                    old_header_publication(tx, doc, "person", &words[words.len() - 1..])?;
                    old_dictionary(tx, PERSON, "person", PERSON_TITLE, words)
                });
            }
            old_delete(db, DELETED_DOC);
        }),
        Some(|upgraded| {
            let engine = upgraded.env.engine();
            let list = command(
                &engine,
                "llm.dictionary-list",
                json!({"project":upgraded.project_id}),
            );
            assert_eq!(list["items"].as_array().unwrap().len(), 3);
            assert_eq!(
                list["unknown_sources"]["count"].as_u64().unwrap_or(0),
                0,
                "撤销前已被替代的输入不影响撤销后收录的词条"
            );
            assert_hits(
                &engine,
                upgraded,
                &format!("{DELETED}\n{CONTROL}"),
                &[CONTROL],
            );
        }),
        None,
        None,
    );
}

#[test]
fn llm_006_nfr_006_replay_checks_entire_table_and_column() {
    type Seed = fn(&Db, &ProjectKeys, &ClientIdentity, &str);
    for (shape, seed) in [
        ("横向合并表头", seed_unpublishable_table::<1, 2, 1> as Seed),
        ("纵向合并表头", seed_unpublishable_table::<2, 1, 1>),
        ("同表其他格合并", seed_unpublishable_table::<1, 1, 2>),
        ("同列缺少表头", seed_unpublishable_table::<0, 0, 1>),
    ] {
        eprintln!("复核表格布局：{shape}");
        super::run_point_with_legacy(OLD, Some(seed), Some(check_new_screenshot), None, None);
    }
}

fn seed_unpublishable_table<const ROW_SPAN: u32, const COL_SPAN: u32, const NEIGHBOR: u32>(
    db: &Db,
    keys: &ProjectKeys,
    client: &ClientIdentity,
    id: &str,
) {
    seed_screenshot_with_control(db, keys, client, id);
    write_fixture(db, AuditAction::LlmQueueChange, |tx| {
        // 在已发布对照词的表之后接一张同资料内的表，后表只有不具发布资格的目标词。
        let generation = parse::current_ir(&tx.query_view(), LIVE_DOC)?
            .expect("夹具解析代")
            .generation;
        let target_column = u32::from(ROW_SPAN == 0);
        let row_span = ROW_SPAN.max(1);
        let col_span = COL_SPAN.max(1);
        let other_row = row_span + 1;
        let shape = format!(r#"{{"rows":{},"columns":2}}"#, other_row + 1);
        let row0_attrs =
            format!(r#"{{"row":0,"column":0,"row_span":{row_span},"col_span":{col_span}}}"#);
        let target_attrs =
            format!(r#"{{"row":{row_span},"column":{target_column},"row_span":1,"col_span":1}}"#);
        let other_attrs =
            format!(r#"{{"row":{other_row},"column":0,"row_span":1,"col_span":{NEIGHBOR}}}"#);
        let cells = [
            (3_i64, "table", shape.as_str(), "", None::<i64>),
            (4, "table_cell", row0_attrs.as_str(), "人员", Some(3)),
            (5, "table_cell", target_attrs.as_str(), DELETED, Some(3)),
            (6, "table_cell", other_attrs.as_str(), "", Some(3)),
        ];
        let added = cells.len() as i64;
        for (seq, kind, attrs, text, parent) in cells {
            let id = format!("blk_{seq:032x}");
            tx.execute(
                "INSERT INTO prs_block (document_id,generation,seq,block_id,parent_seq,kind,attrs,text,origin)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,'native')",
                &[LIVE_DOC.into(), generation.into(), seq.into(), id.as_str().into(), parent.into(), kind.into(), attrs.into(), text.into()],
            )?;
        }
        tx.execute(
            "UPDATE prs_result SET blocks=blocks+?1 WHERE document_id=?2 AND generation=?3",
            &[added.into(), LIVE_DOC.into(), generation.into()],
        )?;
        Ok(())
    });
}

fn seed_republished_mention(db: &Db, keys: &ProjectKeys, client: &ClientIdentity, id: &str) {
    seed_screenshot_case(db, keys, client, id);
    write_fixture(db, AuditAction::Import, |tx| {
        let client = tx.client_id().to_owned();
        let stamp = tx.hlc_packed();
        tx.execute(
            "UPDATE ing_provenance SET deleted=0,updated_by=?2,updated_hlc=?3 WHERE document_id=?1",
            &[DELETED_DOC.into(), client.as_str().into(), stamp.into()],
        )?;
        tx.execute(
            "UPDATE ing_document SET deleted=0,updated_by=?2,updated_hlc=?3 WHERE document_id=?1",
            &[DELETED_DOC.into(), client.as_str().into(), stamp.into()],
        )?;
        tx.execute(
            "UPDATE ing_doc_lifecycle SET visibility='current',epoch_by=?2,epoch_hlc=?3
             WHERE document_id=?1",
            &[DELETED_DOC.into(), client.as_str().into(), stamp.into()],
        )?;
        tx.execute(
            "DELETE FROM ing_gc_pending WHERE document_id=?1",
            &[DELETED_DOC.into()],
        )?;
        Ok(())
    });
    write_fixture(db, AuditAction::LlmQueueChange, |tx| {
        old_header_publication(tx, DELETED_DOC, "person", &[DELETED])
    });
}

#[test]
fn llm_006_nfr_006_rework_republished_mention_stays_live() {
    super::run_point_with_legacy(
        OLD,
        Some(seed_republished_mention),
        Some(|upgraded| {
            assert_eq!(
                upgraded.session.db.read(states).unwrap(),
                [(DELETED.into(), true, None)]
            );
        }),
        None,
        None,
    );
}

fn seed_missing_first_publisher(db: &Db, _: &ProjectKeys, _: &ClientIdentity, _: &str) {
    write_fixture(db, AuditAction::Import, |tx| {
        seed_file(tx, LIVE_DOC)?;
        seed_file(tx, DELETED_DOC)
    });
    write_fixture(db, AuditAction::LlmQueueChange, |tx| {
        old_header_publication(tx, LIVE_DOC, "person", &[DELETED])?;
        single_person(tx)?;
        tx.execute(
            "DELETE FROM ext_mention WHERE document_id=?1",
            &[LIVE_DOC.into()],
        )?;
        Ok(())
    });
    write_fixture(db, AuditAction::LlmQueueChange, |tx| {
        old_header_publication(tx, DELETED_DOC, "person", &[DELETED])
    });
    old_delete(db, DELETED_DOC);
}

fn seed_missing_first_publisher_with_later_write(
    db: &Db,
    keys: &ProjectKeys,
    client: &ClientIdentity,
    id: &str,
) {
    seed_missing_first_publisher(db, keys, client, id);
    write_fixture(db, AuditAction::Import, |tx| seed_file(tx, MIDDLE_DOC));
    write_fixture(db, AuditAction::LlmQueueChange, |tx| {
        old_header_publication(tx, MIDDLE_DOC, "person", &[CONTROL])?;
        old_dictionary(tx, PERSON, "person", PERSON_TITLE, &[DELETED, CONTROL])
    });
}

#[test]
fn llm_006_nfr_006_rework_a_later_write_does_not_hide_the_missing_first_publication() {
    super::run_point_with_legacy(
        OLD,
        Some(seed_missing_first_publisher_with_later_write),
        Some(|upgraded| {
            let rows = upgraded.session.db.read(states).unwrap();
            assert!(rows.contains(&(DELETED.into(), true, Some("来源未知".into()))));
            assert!(
                rows.iter()
                    .any(|(word, enabled, _)| word == CONTROL && *enabled)
            );
        }),
        None,
        None,
    );
}

#[test]
fn llm_006_nfr_006_header_label_cannot_keep_an_old_term_enabled() {
    super::run_point_with_legacy(
        OLD,
        Some(|db, keys, client, id| {
            seed_screenshot_case(db, keys, client, id);
            write_fixture(db, AuditAction::Import, |tx| seed_file(tx, LIVE_DOC));
            write_fixture(db, AuditAction::LlmQueueChange, |tx| {
                old_header_publication(tx, LIVE_DOC, "person", &[CONTROL])?;
                assert_eq!(
                    tx.execute(
                        "UPDATE prs_block SET text=?1 WHERE document_id=?2 AND seq=1",
                        &[DELETED.into(), LIVE_DOC.into()],
                    )?,
                    1
                );
                old_dictionary(tx, PERSON, "person", PERSON_TITLE, &[DELETED, CONTROL])
            });
        }),
        Some(|upgraded| {
            let engine = upgraded.env.engine();
            let list = command(
                &engine,
                "llm.dictionary-list",
                json!({"project":upgraded.project_id}),
            );
            assert_eq!(
                list["unknown_sources"]["count"].as_u64().unwrap_or(0),
                0,
                "列名与词条同名时仍能确认来源"
            );
            let rows = upgraded.session.db.read(states).unwrap();
            assert!(rows.contains(&(DELETED.into(), false, Some("来源资料已注销".into()))));
            assert_hits(
                &engine,
                upgraded,
                &format!("{DELETED}\n{CONTROL}"),
                &[CONTROL],
            );
        }),
        None,
        None,
    );
}

#[test]
fn llm_006_nfr_006_missing_first_publication_and_job_keep_term_enabled() {
    super::run_point_with_legacy(
        OLD,
        Some(|db, keys, client, id| {
            seed_missing_first_publisher_with_later_write(db, keys, client, id);
            write_fixture(db, AuditAction::LlmQueueChange, |tx| {
                assert_eq!(
                    tx.execute(
                        "DELETE FROM llm_job WHERE document_id=?1",
                        &[LIVE_DOC.into()]
                    )?,
                    1
                );
                Ok(())
            });
        }),
        Some(|upgraded| {
            let engine = upgraded.env.engine();
            let list = command(
                &engine,
                "llm.dictionary-list",
                json!({"project":upgraded.project_id}),
            );
            assert_eq!(list["unknown_sources"]["count"], 2);
            assert!(
                list["unknown_sources"]["message"]
                    .as_str()
                    .unwrap()
                    .contains("收词任务 1 份")
            );
            assert_hits(&engine, upgraded, DELETED, &[DELETED]);
        }),
        None,
        None,
    );
}

#[derive(Clone, Copy)]
enum LegacyHistory {
    Blocked,
    BlockedOtherClient,
    BlockedWithGap,
    MissingFirst,
    MissingFirstAndMiddle,
    GapWithZeroCount,
    MissingAllSummaries,
}

fn seed_uncertain_history(
    db: &Db,
    keys: &ProjectKeys,
    client: &ClientIdentity,
    id: &str,
    history: LegacyHistory,
) {
    use LegacyHistory::*;
    old_reset(db);
    seed_missing_first_publisher_with_later_write(db, keys, client, id);
    write_fixture(db, AuditAction::Parse, |tx| {
        tx.execute(
            "DELETE FROM llm_job WHERE document_id=?1",
            &[LIVE_DOC.into()],
        )?;
        let writer = if matches!(history, BlockedOtherClient) {
            "cli_71000000000000000000000000000999".to_owned()
        } else {
            tx.client_id().to_owned()
        };
        let generation = if matches!(
            history,
            BlockedWithGap | MissingFirstAndMiddle | GapWithZeroCount
        ) {
            2_i64
        } else {
            1
        };
        if matches!(history, MissingAllSummaries) {
            tx.execute(
                "DELETE FROM prs_result WHERE document_id=?1",
                &[LIVE_DOC.into()],
            )?;
            return Ok(());
        }
        if matches!(history, Blocked | BlockedOtherClient | BlockedWithGap) {
            let stamp = tx.hlc_packed();
            tx.execute(
                r#"INSERT INTO prs_result(document_id,generation,state,task_id,parser_id,parser_version,quality,blocks,created_hlc,created_by)
                 VALUES(?1,?2,'current','test-blocked','test','0','["password_required"]',0,?3,?4)"#,
                &[LIVE_DOC.into(), generation.into(), stamp.into(), writer.as_str().into()],
            )?;
        } else {
            if generation == 2 {
                parse::seed_stable_current_text(
                    tx,
                    LIVE_DOC,
                    &[("paragraph", None, "旧例会通知", None)],
                )?;
            }
            parse::seed_stable_current_text(
                tx,
                LIVE_DOC,
                &[("paragraph", None, "例会通知", None)],
            )?;
            tx.execute("DELETE FROM prs_result WHERE document_id=?1 AND generation<?2 AND (generation<>0 OR ?3=0)",
                &[LIVE_DOC.into(), generation.into(), i64::from(matches!(history, GapWithZeroCount)).into()])?;
            if matches!(history, GapWithZeroCount) {
                tx.execute(
                    "UPDATE prs_result SET blocks=0 WHERE document_id=?1 AND generation=0",
                    &[LIVE_DOC.into()],
                )?;
            }
        }
        Ok(())
    });
}

fn check_uncertain_history(upgraded: &Upgraded) {
    let states = upgraded.session.db.read(states).unwrap();
    assert!(
        states.contains(&(DELETED.into(), true, Some("来源未知".into()))),
        "无法核实的旧输入仍可能提供目标词"
    );
    let mut expected = [DELETED, CONTROL];
    expected.sort_unstable();
    assert_hits(
        &upgraded.env.engine(),
        upgraded,
        &format!("{DELETED}\n{CONTROL}"),
        &expected,
    );
}

macro_rules! uncertain_history_test {
    ($name:ident, $history:ident) => {
        #[test]
        fn $name() {
            super::run_point_with_legacy(
                OLD,
                Some(|db, keys, client, id| {
                    seed_uncertain_history(db, keys, client, id, LegacyHistory::$history)
                }),
                Some(check_uncertain_history),
                None,
                None,
            );
        }
    };
}

uncertain_history_test!(llm_006_nfr_006_history_blocked_same_client, Blocked);
uncertain_history_test!(
    llm_006_nfr_006_history_blocked_other_client,
    BlockedOtherClient
);
uncertain_history_test!(llm_006_nfr_006_history_blocked_with_gap, BlockedWithGap);
uncertain_history_test!(llm_006_nfr_006_history_missing_first, MissingFirst);
uncertain_history_test!(
    llm_006_nfr_006_history_missing_first_and_middle,
    MissingFirstAndMiddle
);
uncertain_history_test!(
    llm_006_nfr_006_history_gap_with_zero_count,
    GapWithZeroCount
);

uncertain_history_test!(
    llm_006_nfr_006_history_missing_all_summaries,
    MissingAllSummaries
);

#[test]
fn llm_006_sec_011_revoke_unknown_only_keeps_known_and_collection() {
    super::run_point_with_legacy(
        OLD,
        Some(seed_all_cases),
        Some(|upgraded| {
            let engine = upgraded.env.engine();
            let args = json!({"project":upgraded.project_id, "unknown_only":true});
            let denied = engine
                .run_command("llm.dictionary-revoke", args.clone())
                .unwrap_err();
            assert_eq!(denied.code, clairmap_contracts::cli::ErrorCode::Usage);
            assert!(denied.message.contains("必须显式确认"));
            let mut confirmation = engine
                .confirmation("llm.dictionary-revoke", args)
                .unwrap()
                .unwrap();
            assert_eq!(confirmation.params["unknown_only"], true);
            assert!(
                confirmation.text.contains("清除 2 条")
                    && confirmation.text.contains("只停用 2 条")
            );
            assert!(confirmation.text.contains("恢复收集无法找回已清除的旧登记"));
            assert!(confirmation.text.contains("可能有仍在用的词"));
            assert!(confirmation.text.contains("--task header_map"));
            assert!(confirmation.text.contains("already_done"));
            assert!(!confirmation.text.contains(MISSING) && !confirmation.text.contains(AMBIGUOUS));
            confirmation.params["yes"] = json!(true);
            let result = command(
                &engine,
                "llm.dictionary-revoke",
                confirmation.params.clone(),
            );
            assert_eq!(result["revoked"], false);
            assert_eq!(result["stopped_unknown"], 2);
            let rows = upgraded.session.db.read(states).unwrap();
            assert!(rows.contains(&(LIVE.into(), true, None)));
            assert!(rows.contains(&(DELETED.into(), false, Some("来源资料已注销".into()))));
            assert!(rows.iter().all(|row| row.2.as_deref() != Some("来源未知")));
            assert_eq!(
                command(&engine, "llm.dictionary-revoke", confirmation.params)["stopped_unknown"],
                0
            );
            let audit = command(
                &engine,
                "log.query",
                json!({"project":upgraded.project_id,"action":["rule_change"]}),
            );
            let events = audit["events"].as_array().unwrap();
            assert!(events.iter().any(|event| event["detail"]["op"]
                == "model_dictionary_revoke_unknown"
                && event["detail"]["stopped"] == 2
                && !event.to_string().contains(MISSING)
                && !event.to_string().contains(AMBIGUOUS)));
        }),
        None,
        None,
    );
}

fn seed_candidate_history_gap(
    db: &Db,
    keys: &ProjectKeys,
    client: &ClientIdentity,
    id: &str,
    body: bool,
    missing_summary: bool,
    body_candidate: &str,
) {
    seed_missing_first_publisher_with_later_write(db, keys, client, id);
    write_fixture(db, AuditAction::LlmQueueChange, |tx| {
        assert_eq!(
            tx.execute(
                "DELETE FROM llm_job WHERE document_id=?1",
                &[LIVE_DOC.into()]
            )?,
            1
        );
        if body {
            tx.execute(
                "DELETE FROM prs_result WHERE document_id=?1",
                &[LIVE_DOC.into()],
            )?;
            let text = format!("{DELETED}\n{body_candidate}");
            parse::seed_stable_current_text(tx, LIVE_DOC, &[("paragraph", None, &text, None)])?;
        }
        let stamp = tx.hlc_packed();
        let writer = tx.client_id().to_owned();
        let (task, candidate_kind, value) = if body {
            ("block_extract", "entity", body_candidate)
        } else {
            ("header_map", "column", "0")
        };
        tx.execute(
            "INSERT INTO llm_candidate(candidate_id,run_id,call_id,document_id,task,kind,label,value,
                state,config_name,model,template,created_by,created_hlc)
             VALUES('fixture-candidate','fixture-job','fixture-call',?1,?2,?3,'person',?4,
                'accepted','fixture','fixture','fixture',?5,?6)",
            &[LIVE_DOC.into(), task.into(), candidate_kind.into(), value.into(), writer.as_str().into(), stamp.into()],
        )?;
        if missing_summary {
            assert_eq!(
                tx.execute(
                    "DELETE FROM prs_result WHERE document_id=?1",
                    &[LIVE_DOC.into()]
                )?,
                1
            );
        }
        Ok(())
    });
}

macro_rules! candidate_gap_test {
    ($name:ident, $body:literal, $missing_summary:literal, $body_candidate:expr) => {
        #[test]
        fn $name() {
            super::run_point_with_legacy(
                OLD,
                Some(|db, keys, client, id| {
                    seed_candidate_history_gap(
                        db,
                        keys,
                        client,
                        id,
                        $body,
                        $missing_summary,
                        $body_candidate,
                    )
                }),
                Some(check_uncertain_history),
                None,
                None,
            );
        }
    };
}

candidate_gap_test!(
    llm_006_nfr_006_candidate_body_without_classification,
    true,
    false,
    DELETED
);
candidate_gap_test!(
    llm_006_nfr_006_candidate_header_without_parse_history,
    false,
    true,
    DELETED
);
candidate_gap_test!(
    llm_006_nfr_006_candidate_body_without_parse_history,
    true,
    true,
    DELETED
);

candidate_gap_test!(
    llm_006_nfr_006_candidate_other_word_still_requires_body_check,
    true,
    false,
    CONTROL
);

#[test]
fn llm_006_nfr_006_mixed_proven_and_unknown_source_survives_revoke() {
    super::run_point_with_legacy(
        OLD,
        Some(|db, _, _, _| {
            write_fixture(db, AuditAction::Import, |tx| {
                seed_file(tx, LIVE_DOC)?;
                seed_file(tx, FIRST_DOC)
            });
            write_fixture(db, AuditAction::LlmQueueChange, |tx| {
                old_header_publication(tx, LIVE_DOC, "person", &[DELETED])?;
                single_person(tx)?;
                old_header_publication(tx, FIRST_DOC, "person", &[DELETED])?;
                tx.execute(
                    "DELETE FROM ext_mention WHERE document_id=?1",
                    &[FIRST_DOC.into()],
                )?;
                tx.execute(
                    "DELETE FROM llm_job WHERE document_id=?1",
                    &[FIRST_DOC.into()],
                )?;
                Ok(())
            });
        }),
        Some(|upgraded| {
            let engine = upgraded.env.engine();
            let args = json!({"project":upgraded.project_id,"unknown_only":true});
            let list = command(
                &engine,
                "llm.dictionary-list",
                json!({"project":upgraded.project_id}),
            );
            assert_eq!(list["unknown_sources"]["count"], 1);
            let mut confirmation = engine
                .confirmation("llm.dictionary-revoke", args)
                .unwrap()
                .unwrap();
            confirmation.params["yes"] = json!(true);
            let reply = command(&engine, "llm.dictionary-revoke", confirmation.params);
            assert_eq!(reply["stopped_unknown"], 0, "明确在用来源应保留");
            assert_eq!(reply["discarded_unknown"], 1);
            assert!(
                confirmation.text.contains("清除 1 条") && confirmation.text.contains("停用 0 条")
            );
            assert!(confirmation.text.contains("恢复收集") && !confirmation.text.contains(DELETED));
            assert_hits(&engine, upgraded, DELETED, &[DELETED]);
        }),
        None,
        None,
    );
}

fn seed_d200_missing_publication(db: &Db, missing_middle_batch: bool) {
    write_fixture(db, AuditAction::Import, |tx| {
        for doc in [LIVE_DOC, DELETED_DOC, MIDDLE_DOC] {
            seed_file(tx, doc)?;
        }
        if missing_middle_batch {
            seed_file(tx, FIRST_DOC)?;
        }
        Ok(())
    });
    if missing_middle_batch {
        write_fixture(db, AuditAction::LlmQueueChange, |tx| {
            old_header_publication(tx, FIRST_DOC, "person", &[CONTROL])?;
            old_dictionary(tx, PERSON, "person", PERSON_TITLE, &[CONTROL])
        });
    }
    write_fixture(db, AuditAction::LlmQueueChange, |tx| {
        let words: &[_] = if missing_middle_batch {
            &[DELETED]
        } else {
            &[CONTROL, DELETED]
        };
        old_header_publication(tx, LIVE_DOC, "person", words)?;
        old_dictionary(tx, PERSON, "person", PERSON_TITLE, &[CONTROL, DELETED])?;
        assert_eq!(
            tx.execute(
                "DELETE FROM ext_mention WHERE document_id=?1 AND raw=?2",
                &[LIVE_DOC.into(), DELETED.into()],
            )?,
            1
        );
        Ok(())
    });
    write_fixture(db, AuditAction::LlmQueueChange, |tx| {
        old_header_publication(tx, DELETED_DOC, "person", &[DELETED])
    });
    old_delete(db, DELETED_DOC);
    write_fixture(db, AuditAction::LlmQueueChange, |tx| {
        old_header_publication(tx, MIDDLE_DOC, "person", &[MIDDLE])?;
        old_dictionary(
            tx,
            PERSON,
            "person",
            PERSON_TITLE,
            &[CONTROL, DELETED, MIDDLE],
        )
    });
}

fn check_d200_missing_publication(upgraded: &Upgraded) {
    let engine = upgraded.env.engine();
    let list = command(
        &engine,
        "llm.dictionary-list",
        json!({"project":upgraded.project_id}),
    );
    assert_eq!(
        list["unknown_sources"]["count"].as_u64().unwrap_or(0),
        1,
        "缺少原始发布的词条来源未知",
    );
    assert!(upgraded.session.db.read(states).unwrap().contains(&(
        DELETED.into(),
        true,
        Some("来源未知".into()),
    )));
    assert_hits(&engine, upgraded, DELETED, &[DELETED]);
}

#[test]
fn llm_006_nfr_006_d200_missing_first_batch_term_stays_enabled() {
    super::run_point_with_legacy(
        OLD,
        Some(|db, _, _, _| seed_d200_missing_publication(db, false)),
        Some(check_d200_missing_publication),
        None,
        None,
    );
}

#[test]
fn llm_006_nfr_006_d200_missing_middle_batch_stays_enabled() {
    super::run_point_with_legacy(
        OLD,
        Some(|db, _, _, _| seed_d200_missing_publication(db, true)),
        Some(check_d200_missing_publication),
        None,
        None,
    );
}

#[test]
fn llm_006_plt_011_d200_revoke_hint_keeps_the_explicit_project() {
    super::run_point_with_legacy(
        OLD,
        Some(seed_all_cases),
        Some(|upgraded| {
            let engine = upgraded.env.engine();
            let other = command(
                &engine,
                "project.create",
                json!({"company_name":"另一家示例公司","short_name":"另一家"}),
            );
            let other_id = other["id"].as_str().expect("另一个项目 ID");
            command(&engine, "project.use", json!({"project":other_id}));
            let list = command(
                &engine,
                "llm.dictionary-list",
                json!({"project":upgraded.project_id}),
            );
            let fix = list["unknown_sources"]["fix"].as_str().unwrap();
            assert!(fix.split_whitespace().any(|word| word == "--unknown-only"));
            let selected = fix
                .split_whitespace()
                .skip_while(|word| *word != "--project")
                .nth(1);
            assert_eq!(
                selected,
                Some(upgraded.project_id.as_str()),
                "显式项目的撤销提示必须绑定该项目"
            );
            let receipt = command(
                &engine,
                "doc.delete",
                json!({"project":upgraded.project_id,"document":LIVE_DOC,"yes":true}),
            );
            assert_eq!(receipt["model_dictionary_notice"], list["unknown_sources"]);
            let mut confirmation = engine
                .confirmation(
                    "llm.dictionary-revoke",
                    json!({"project":selected,"unknown_only":true}),
                )
                .unwrap()
                .expect("撤销词表需要确认");
            assert_eq!(confirmation.params["project"], upgraded.project_id);
            confirmation.params["yes"] = json!(true);
            command(&engine, "llm.dictionary-revoke", confirmation.params);
            let selected_list = command(
                &engine,
                "llm.dictionary-list",
                json!({"project":upgraded.project_id}),
            );
            assert!(selected_list.get("unknown_sources").is_none());
            assert_eq!(selected_list["revoked"], false);
            let other_list = command(&engine, "llm.dictionary-list", json!({"project":other_id}));
            assert_eq!(other_list["revoked"], false);
            let projects = command(&engine, "project.list", json!({}));
            assert_eq!(projects["current_id"], other_id);
        }),
        None,
        None,
    );
}

fn check_unknown_person(upgraded: &Upgraded) {
    assert_eq!(
        upgraded.session.db.read(states).unwrap(),
        [(DELETED.into(), true, Some("来源未知".into()))]
    );
    let engine = upgraded.env.engine();
    assert_hits(&engine, upgraded, DELETED, &[DELETED]);
    let result = command(
        &engine,
        "doc.delete",
        json!({
            "project":upgraded.project_id,"document":LIVE_DOC,"yes":true
        }),
    );
    assert_eq!(result["model_dictionary_stopped"], 0);
    assert_eq!(result["model_dictionary_unknown"], 1);
    assert!(!result.to_string().contains(DELETED));
}

#[test]
fn llm_006_nfr_006_rework_missing_first_publisher_leaves_unknown() {
    super::run_point_with_legacy(
        OLD,
        Some(seed_missing_first_publisher),
        Some(check_unknown_person),
        None,
        None,
    );
}

fn seed_old_source_and_new_tombstone(db: &Db, _: &ProjectKeys, _: &ClientIdentity, _: &str) {
    write_fixture(db, AuditAction::Import, |tx| {
        seed_file(tx, LIVE_DOC)?;
        seed_file(tx, DELETED_DOC)
    });
    write_fixture(db, AuditAction::LlmQueueChange, |tx| {
        old_header_publication(tx, LIVE_DOC, "person", &[DELETED])?;
        single_person(tx)
    });
    old_reset(db);
    // A 重新分析。词条进了空词表，仍有效的相同提及没有改写其行。
    write_fixture(db, AuditAction::LlmQueueChange, single_person);
    write_fixture(db, AuditAction::LlmQueueChange, |tx| {
        old_header_publication(tx, DELETED_DOC, "person", &[DELETED])?;
        Ok(())
    });
    old_delete(db, DELETED_DOC);
}

#[test]
fn llm_006_nfr_006_rework_reset_does_not_drop_a_possible_live_publisher() {
    super::run_point_with_legacy(
        OLD,
        Some(seed_old_source_and_new_tombstone),
        Some(check_unknown_person),
        None,
        None,
    );
}

fn seed_mixed_publications(db: &Db, _: &ProjectKeys, _: &ClientIdentity, _: &str) {
    write_fixture(db, AuditAction::Import, |tx| {
        seed_file(tx, LIVE_DOC)?;
        seed_file(tx, DELETED_DOC)
    });
    write_fixture(db, AuditAction::LlmQueueChange, |tx| {
        old_header_publication(tx, LIVE_DOC, "person", &[DELETED])?;
        tx.execute(
            "UPDATE ext_mention SET created_by='other-fixture-client' WHERE document_id=?1",
            &[LIVE_DOC.into()],
        )?;
        single_person(tx)
    });
    old_reset(db);
    write_fixture(db, AuditAction::LlmQueueChange, |tx| {
        old_header_publication(tx, DELETED_DOC, "person", &[DELETED])?;
        single_person(tx)
    });
    old_delete(db, DELETED_DOC);
}

#[test]
fn llm_006_nfr_006_rework_mixed_unproven_and_deleted_sources_guard_against_continue() {
    super::run_point_with_legacy(
        OLD,
        Some(seed_mixed_publications),
        Some(check_unknown_person),
        None,
        None,
    );
}

fn seed_mixed_missing_document(db: &Db, _: &ProjectKeys, _: &ClientIdentity, _: &str) {
    write_fixture(db, AuditAction::Import, |tx| {
        seed_file(tx, LIVE_DOC)?;
        seed_file(tx, DELETED_DOC)
    });
    write_fixture(db, AuditAction::LlmQueueChange, |tx| {
        old_header_publication(tx, LIVE_DOC, "person", &[DELETED])?;
        single_person(tx)
    });
    write_fixture(db, AuditAction::LlmQueueChange, |tx| {
        old_header_publication(tx, DELETED_DOC, "person", &[DELETED])?;
        tx.execute(
            "DELETE FROM ing_document WHERE document_id=?1",
            &[LIVE_DOC.into()],
        )?;
        Ok(())
    });
    old_delete(db, DELETED_DOC);
}

#[test]
fn llm_006_nfr_006_rework_mixed_missing_document_and_deleted_source_guard_against_continue() {
    super::run_point_with_legacy(
        OLD,
        Some(seed_mixed_missing_document),
        Some(|upgraded| {
            assert_eq!(
                upgraded.session.db.read(states).unwrap(),
                [(DELETED.into(), true, Some("来源未知".into()))]
            );
        }),
        None,
        None,
    );
}

fn seed_parse_evidence(tx: &mut Tx<'_>, document: &str) -> Result<(), SqlError> {
    let generation = parse::current_ir(&tx.query_view(), document)?
        .expect("夹具解析摘要")
        .generation;
    let task = format!("parse-{document}-{generation}");
    let stamp = tx.hlc_packed();
    tx.execute(
        "INSERT OR IGNORE INTO job_task(task_id,kind,subject_id,generation,state,root_task_id,depth,created_hlc,updated_hlc)
         SELECT ?2,'parse',?1,generation,'done',?2,0,?3,?3 FROM prs_result
         WHERE document_id=?1 AND state='current'",
        &[document.into(), task.as_str().into(), stamp.into()],
    )?;
    tx.execute(
        "INSERT OR IGNORE INTO job_attempt(attempt_id,task_id,op_id,ordinal,started_hlc,ended_hlc,result)
         VALUES (?1,?1,'fixture-parse',1,?2,?2,'done')",
        &[task.as_str().into(), stamp.into()],
    )?;
    Ok(())
}

fn seed_parse_and_classification_evidence(tx: &mut Tx<'_>, document: &str) -> Result<(), SqlError> {
    seed_parse_evidence(tx, document)?;
    let candidate = format!("classify-{document}");
    let stamp = tx.hlc_packed();
    let client = tx.client_id().to_owned();
    tx.execute(
        "INSERT OR IGNORE INTO llm_candidate(candidate_id,run_id,call_id,document_id,task,kind,label,value,
                state,config_name,model,template,created_by,created_hlc)
         VALUES(?2,'fixture-job','fixture-call',?1,'classify','classification','category','other',
                'accepted','fixture','fixture','fixture',?3,?4)",
        &[document.into(), candidate.as_str().into(), client.as_str().into(), stamp.into()],
    )?;
    Ok(())
}

fn seed_evidence_gate(db: &Db, missing: &str) {
    let documents = [DELETED_DOC, LIVE_DOC, FIRST_DOC];
    if missing == "call_audit" {
        // 同次导入共用修订，只凭旧调用的任务 ID 无法断定是哪一份，三份都按正文路径。
        write_fixture(db, AuditAction::Import, |tx| {
            for document in documents {
                seed_file(tx, document)?;
            }
            Ok(())
        });
    } else {
        for document in documents {
            write_fixture(db, AuditAction::Import, |tx| seed_file(tx, document));
        }
    }
    write_fixture(db, AuditAction::LlmQueueChange, |tx| {
        old_header_publication(tx, DELETED_DOC, "person", &[DELETED])?;
        single_person(tx)
    });
    write_fixture(db, AuditAction::LlmQueueChange, |tx| {
        old_header_publication(tx, FIRST_DOC, "person", &[CONTROL])?;
        old_dictionary(tx, PERSON, "person", PERSON_TITLE, &[DELETED, CONTROL])
    });
    let evidence_action = if missing == "call_audit" {
        AuditAction::LlmCall
    } else {
        AuditAction::LlmQueueChange
    };
    write_fixture(db, evidence_action, |tx| {
        let body = matches!(
            missing,
            "body_tombstone" | "body_removed" | "body_candidate_only"
        );
        let audit_only = matches!(
            missing,
            "header_audit" | "unmatched_audit" | "call_audit" | "document_call_audit"
        );
        old_header_publication(
            tx,
            LIVE_DOC,
            "person",
            &[if body || audit_only { DELETED } else { LIVE }],
        )?;
        if matches!(
            missing,
            "header_complete"
                | "header_collection"
                | "mixed_classification"
                | "header_audit"
                | "unmatched_audit"
                | "body_mention"
                | "call_audit"
                | "document_call_audit"
        ) {
            tx.execute("DELETE FROM llm_candidate WHERE task='classify'", &[])?;
        }
        if matches!(missing, "classification" | "mixed_classification") {
            tx.execute(
                "INSERT INTO llm_job(run_id,task,document_id,priority,state,created_hlc,updated_hlc)
                 VALUES ('fixture-body-task','block_extract',?1,1,'failed',?2,?2)",
                &[LIVE_DOC.into(), tx.hlc_packed().into()],
            )?;
        }
        if missing == "body_mention" {
            tx.execute("UPDATE ext_mention SET attributes='[{\"name\":\"source_partition\",\"value\":\"block_extract\"}]' WHERE document_id=?1", &[LIVE_DOC.into()])?;
        }
        if body {
            // 与评审旧库一致：调用成功，敏感度还在，但分类的类别行不在。
            tx.execute(
                "INSERT INTO llm_job(run_id,task,document_id,priority,state,created_hlc,updated_hlc)
                 VALUES ('fixture-body-classify','classify',?1,1,'done',?2,?2)",
                &[LIVE_DOC.into(), tx.hlc_packed().into()],
            )?;
            tx.execute(
                r#"INSERT INTO llm_call(call_id,run_id,chunk,attempt,config_name,protocol,model,
                         kind,template,params,input_sha256,request,output,status,created_hlc)
                   VALUES ('fixture-body-call','fixture-body-classify',0,1,'fixture','openai','fixture',
                           'loopback','fixture','{}','','','{"category":"inventory","sensitivity":"internal"}','ok',?1)"#,
                &[tx.hlc_packed().into()],
            )?;
            tx.execute(
                "INSERT INTO llm_candidate(candidate_id,run_id,call_id,document_id,task,kind,label,value,
                         state,config_name,model,template,created_by,created_hlc)
                 SELECT 'fixture-sensitivity','fixture-body-classify','fixture-body-call',document_id,task,kind,
                        'sensitivity','internal',state,config_name,model,template,created_by,created_hlc
                 FROM llm_candidate WHERE document_id=?1 AND label='category'",
                &[LIVE_DOC.into()],
            )?;
            tx.execute("INSERT INTO llm_candidate(candidate_id,run_id,call_id,document_id,task,kind,label,value,state,config_name,model,template,created_by,created_hlc) SELECT 'body-evidence',run_id,call_id,document_id,'block_extract','entity','person',?2,state,config_name,model,template,created_by,created_hlc FROM llm_candidate WHERE document_id=?1 AND label='category'", &[LIVE_DOC.into(), DELETED.into()])?;
            tx.execute(
                "DELETE FROM ext_mention WHERE document_id=?1",
                &[LIVE_DOC.into()],
            )?;
            tx.execute(
                "UPDATE llm_candidate SET deleted=1 WHERE document_id=?1 AND task='block_extract'",
                &[LIVE_DOC.into()],
            )?;
            if missing == "body_removed" {
                tx.execute(
                    "DELETE FROM llm_candidate WHERE document_id=?1 AND task='block_extract'",
                    &[LIVE_DOC.into()],
                )?;
            }
            tx.execute("UPDATE prs_block SET kind='paragraph', attrs=NULL, parent_seq=NULL WHERE document_id=?1 AND seq=2", &[LIVE_DOC.into()])?;
            if missing == "body_candidate_only" {
                tx.execute(
                    "DELETE FROM llm_candidate WHERE document_id=?1 AND task='classify'",
                    &[LIVE_DOC.into()],
                )?;
                tx.execute(
                    "DELETE FROM llm_job WHERE document_id=?1 AND task='classify'",
                    &[LIVE_DOC.into()],
                )?;
            }
        }
        let remove = |tx: &mut Tx<'_>, table: &str, filter: &str| {
            tx.execute(
                &format!("DELETE FROM {table} WHERE {filter}"),
                &[LIVE_DOC.into()],
            )?;
            Ok::<_, SqlError>(())
        };
        match missing {
            "summary" => remove(tx, "prs_result", "document_id=?1")?,
            "parse_task" => remove(tx, "job_task", "subject_id=?1 AND kind='parse'")?,
            "classification" => remove(tx, "llm_candidate", "document_id=?1 AND label='category'")?,
            "collection" | "header_collection" => {
                remove(tx, "llm_job", "document_id=?1 AND task='header_map'")?
            }
            "document_call_audit" => {
                remove(tx, "llm_job", "document_id=?1")?;
                remove(tx, "ext_mention", "document_id=?1")?;
            }
            "header_audit" | "unmatched_audit" | "call_audit" => {
                let job = tx.query_view().query_text(
                    "SELECT run_id FROM llm_job WHERE document_id=?1",
                    &[LIVE_DOC.into()],
                )?;
                if missing != "unmatched_audit" {
                    let (hlc, client_id) = tx
                        .query_view()
                        .query_opt(
                            "SELECT created_hlc, created_by FROM ing_document WHERE document_id=?1",
                            &[LIVE_DOC.into()],
                            |r| Ok((r.get_i64(0)?, r.get_text(1)?)),
                        )?
                        .unwrap();
                    let hlc = clairmap_contracts::common::Hlc::unpack(hlc).unwrap();
                    crate::infra::db::meta_set(
                        tx,
                        &format!("llm_job_input_v1:{job}"),
                        &json!({"epoch":{"hlc":hlc,"client_id":client_id},"generation":0})
                            .to_string(),
                    )?;
                }
                let detail = crate::infra::db::AuditDetail::new().id("job_id", &job);
                tx.set_detail(if missing == "call_audit" {
                    detail.label("status", "ok")
                } else {
                    detail.label("op", "header_template_reuse")
                });
                remove(tx, "llm_job", "document_id=?1")?;
                remove(tx, "ext_mention", "document_id=?1")?;
            }
            "body_tombstone" | "body_removed" | "body_candidate_only" => {
                remove(tx, "llm_candidate", "document_id=?1 AND label='category'")?;
                remove(tx, "llm_job", "document_id=?1 AND task='header_map'")?;
            }
            _ => (),
        }
        Ok(())
    });
    if missing == "document_call_audit" {
        db.write(
            OpSpec::new(AuditAction::LlmCall, Via::Cli).target(LIVE_DOC),
            |_| Ok::<_, SqlError>(()),
        )
        .unwrap();
    }
    old_delete(db, DELETED_DOC);
    if missing == "unanalysed_missing_task" {
        write_fixture(db, AuditAction::Import, |tx| seed_file(tx, AMBIGUOUS_DOC));
        write_fixture(db, AuditAction::Parse, |tx| {
            parse::seed_stable_current_text(
                tx,
                AMBIGUOUS_DOC,
                &[("paragraph", None, "合成解析片段", None)],
            )
        });
    }

    if missing == "retired_attempt" {
        write_fixture(db, AuditAction::Parse, |tx| {
            assert_eq!(
                tx.execute(
                    "UPDATE job_attempt SET result='failed' WHERE task_id IN (
                 SELECT task_id FROM job_task WHERE subject_id=?1 AND state='retired')",
                    &[DELETED_DOC.into()],
                )?,
                1
            );
            Ok(())
        });
    }
}

fn check_evidence_gate(upgraded: &Upgraded, missing: &str) {
    let engine = upgraded.env.engine();
    let listing = command(
        &engine,
        "llm.dictionary-list",
        json!({"project": upgraded.project_id}),
    );
    let rows = upgraded.session.db.read(states).unwrap();
    let audit = command(
        &engine,
        "log.query",
        json!({"project": upgraded.project_id,"action":["db_migrate"]}),
    );
    let events = audit["events"].as_array().unwrap();
    let detail = &events
        .iter()
        .find(|row| row["detail"]["module"] == "ext" && row["detail"]["to_version"] == 3)
        .unwrap()["detail"];
    if matches!(
        missing,
        "none"
            | "header_complete"
            | "unmatched_audit"
            | "unanalysed_retired"
            | "candidate_header_audit"
    ) {
        assert_eq!(detail["model_dictionary_evidence"], "complete", "{missing}");
        assert!(detail.get("model_dictionary_notice").is_none());
        assert!(listing.get("unknown_sources").is_none());
        assert!(rows.contains(&(DELETED.into(), false, Some("来源资料已注销".into()))));
        let screenshot = assert_hits(
            &engine,
            upgraded,
            &format!("{DELETED}\n{CONTROL}"),
            &[CONTROL],
        );
        if missing == "unmatched_audit" {
            // 审计只剩无法关联的任务 ID，资料按未分析处理，目标词误停。
            // 只有人为删除非审计记录才会出现，已接受。重新分析同一份资料后走实际收词入口。
            write_fixture(&upgraded.session.db, AuditAction::LlmQueueChange, |tx| {
                extract::collect_model_dictionary_fixture(
                    tx,
                    LIVE_DOC,
                    [(clairmap_contracts::ontology::EntityType::Person, DELETED)],
                )?;
                Ok(())
            });
            assert_dictionary_hits(&engine, upgraded, &screenshot, &[CONTROL, DELETED]);
        }
        return;
    }
    assert_eq!(
        listing["unknown_sources"]["count"], 2,
        "缺证时整个项目保留：{missing}"
    );
    let message = listing["unknown_sources"]["message"].as_str().unwrap();
    assert!(message.contains("证据不全，按来源未知处理") && !message.contains(DELETED));
    assert_eq!(detail["model_dictionary_evidence"], "incomplete");
    assert_eq!(
        detail["model_dictionary_notice"],
        "证据不全，按来源未知处理"
    );
    let fields = [
        "missing_parse_summary",
        "missing_parse_task",
        "missing_classification",
        "missing_collection",
    ];
    let expected = match missing {
        "summary" => [1, 0, 0, 0],
        "unanalysed_current" => [1, 1, 0, 0],
        "parse_task" | "retired_attempt" | "unanalysed_missing_task" => [0, 1, 0, 0],
        "classification"
        | "mixed_classification"
        | "body_mention"
        | "unknown_candidate"
        | "candidate_audit"
        | "unconfirmed_header_candidate" => [0, 0, 1, 0],
        "collection" | "header_collection" | "header_audit" => [0, 0, 0, 1],
        "call_audit" => [0, 0, 3, 1],
        _ => [0, 0, 1, 1],
    };
    for (key, count) in fields.into_iter().zip(expected) {
        assert_eq!(detail[key], count, "{missing}：{key}");
    }
    let (path, label) = if matches!(missing, "header_collection" | "header_audit") {
        ("header", "表头路径")
    } else if matches!(missing, "unanalysed_missing_task" | "unanalysed_current") {
        ("unanalysed", "未走模型分析路径")
    } else {
        ("body", "正文路径")
    };
    assert!(message.contains(label), "{missing}：缺证提示没有路径");
    let counts = &detail[format!("missing_{path}")];
    assert_eq!(counts["parse_summary"], expected[0], "{missing}：{path}");
    assert_eq!(counts["parse_task"], expected[1], "{missing}：{path}");
    if path == "unanalysed" {
        assert!(counts.get("collection").is_none());
    } else {
        assert_eq!(counts["collection"], expected[3], "{missing}：{path}");
    }
    if path == "body" {
        assert_eq!(counts["classification"], expected[2], "{missing}：{path}");
    } else {
        assert!(counts.get("classification").is_none());
    }
    assert!(
        rows.iter()
            .all(|(_, enabled, reason)| *enabled && reason.as_deref() == Some("来源未知"))
    );
    assert_hits(
        &engine,
        upgraded,
        &format!("{DELETED}\n{CONTROL}"),
        &[CONTROL, DELETED],
    );
}

macro_rules! evidence_gate_test {
    ($name:ident, $missing:literal) => {
        #[test]
        fn $name() {
            super::run_point_with_legacy(
                OLD,
                Some(|db, _, _, _| seed_evidence_gate(db, $missing)),
                Some(|upgraded| check_evidence_gate(upgraded, $missing)),
                None,
                None,
            );
        }
    };
}

evidence_gate_test!(
    llm_006_nfr_006_evidence_gate_retired_attempt,
    "retired_attempt"
);
evidence_gate_test!(llm_006_nfr_006_evidence_gate_complete, "none");
evidence_gate_test!(llm_006_nfr_006_evidence_gate_missing_summary, "summary");
evidence_gate_test!(
    llm_006_nfr_006_evidence_gate_missing_parse_task,
    "parse_task"
);
evidence_gate_test!(
    llm_006_nfr_006_evidence_gate_missing_classification,
    "classification"
);
evidence_gate_test!(
    llm_006_nfr_006_evidence_gate_missing_collection,
    "collection"
);
evidence_gate_test!(
    llm_006_nfr_006_evidence_gate_body_tombstone,
    "body_tombstone"
);
evidence_gate_test!(llm_006_nfr_006_evidence_gate_body_removed, "body_removed");

evidence_gate_test!(
    llm_006_nfr_006_evidence_gate_header_complete,
    "header_complete"
);
evidence_gate_test!(
    llm_006_nfr_006_evidence_gate_header_missing_collection,
    "header_collection"
);
evidence_gate_test!(
    llm_006_nfr_006_evidence_gate_mixed_missing_classification,
    "mixed_classification"
);
evidence_gate_test!(
    llm_006_nfr_006_evidence_gate_body_mention_only,
    "body_mention"
);
evidence_gate_test!(
    llm_006_log_003_evidence_gate_header_audit_only,
    "header_audit"
);
evidence_gate_test!(
    llm_006_log_003_evidence_gate_unmatched_audit,
    "unmatched_audit"
);

evidence_gate_test!(
    llm_006_nfr_006_evidence_gate_body_candidate_only,
    "body_candidate_only"
);

evidence_gate_test!(
    llm_006_log_003_evidence_gate_call_audit_unknown_path,
    "call_audit"
);
evidence_gate_test!(
    llm_006_nfr_006_evidence_gate_unanalysed_missing_task,
    "unanalysed_missing_task"
);

evidence_gate_test!(
    llm_006_log_003_evidence_gate_document_call_audit_without_detail,
    "document_call_audit"
);

fn seed_conservative_path(db: &Db, case: &str) {
    seed_evidence_gate(db, "header_complete");
    if matches!(case, "unanalysed_current" | "unanalysed_retired") {
        write_fixture(db, AuditAction::Import, |tx| seed_file(tx, AMBIGUOUS_DOC));
        if case == "unanalysed_retired" {
            old_delete(db, AMBIGUOUS_DOC);
        }
        return;
    }
    if matches!(case, "joint_tombstone" | "joint_removed") {
        write_fixture(db, AuditAction::LlmCall, |tx| {
            tx.execute("INSERT INTO llm_job(run_id,task,document_id,priority,state,created_hlc,updated_hlc)
                        VALUES ('old-inventory','classify',?1,1,'done',?2,?2)",
                       &[LIVE_DOC.into(), tx.hlc_packed().into()])?;
            tx.execute(
                r#"INSERT INTO llm_call(call_id,run_id,chunk,attempt,config_name,protocol,model,
                         kind,template,params,input_sha256,request,output,status,created_hlc)
                   VALUES ('inventory-call','old-inventory',0,1,'fixture','openai','fixture',
                           'loopback','classify@1','{}','','','{"category":"inventory"}','ok',?1)"#,
                &[tx.hlc_packed().into()],
            )?;
            Ok(())
        });
        write_fixture(db, AuditAction::LlmQueueChange, |tx| {
            // 新一轮分类没有台账类别，目标词只留在旧正文里。
            seed_parse_and_classification_evidence(tx, LIVE_DOC)?;
            tx.execute(
                "UPDATE llm_candidate SET value='technical' WHERE document_id=?1",
                &[LIVE_DOC.into()],
            )?;
            tx.execute(
                "UPDATE prs_block SET kind='paragraph', attrs=NULL, parent_seq=NULL, text=?2
                        WHERE document_id=?1 AND seq=2",
                &[LIVE_DOC.into(), DELETED.into()],
            )?;
            tx.execute(
                "DELETE FROM ext_mention WHERE document_id=?1",
                &[LIVE_DOC.into()],
            )?;
            if case == "joint_tombstone" {
                old_analysis_candidate(tx, "block_extract", "entity", true)?;
            }
            Ok(())
        });
        return;
    }
    write_fixture(db, AuditAction::LlmQueueChange, |tx| {
        if !matches!(
            case,
            "unknown_candidate"
                | "candidate_audit"
                | "candidate_header_audit"
                | "unconfirmed_header_candidate"
        ) {
            tx.execute(
                "DELETE FROM llm_job WHERE document_id=?1",
                &[LIVE_DOC.into()],
            )?;
            tx.execute(
                "DELETE FROM ext_mention WHERE document_id=?1",
                &[LIVE_DOC.into()],
            )?;
        }
        match case {
            "queued_judgement" | "future_task" => {
                let task = if case == "queued_judgement" {
                    "hit_judge"
                } else {
                    "future_task"
                };
                tx.execute("INSERT INTO llm_job(run_id,task,document_id,priority,state,created_hlc,updated_hlc)
                            VALUES ('queued-analysis',?1,?2,1,'queued',?3,?3)",
                           &[task.into(), LIVE_DOC.into(), tx.hlc_packed().into()])?;
            }
            "partial_judgement" | "retained_judgement" => {
                old_analysis_candidate(tx, "hit_judge", "hit_judgement", false)?;
            }
            "unknown_candidate" => old_analysis_candidate(tx, "header_map", "future_kind", false)?,
            "candidate_audit" | "candidate_header_audit" | "unconfirmed_header_candidate" => {
                old_analysis_candidate(tx, "header_map", "column", false)?
            }
            _ => unreachable!("未知升级夹具"),
        }
        Ok(())
    });
    if matches!(
        case,
        "partial_judgement" | "retained_judgement" | "candidate_audit" | "candidate_header_audit"
    ) {
        write_fixture(db, AuditAction::LlmCall, |tx| {
            let detail = crate::infra::db::AuditDetail::new()
                .id("job_id", "orphan-analysis")
                .label("status", "ok");
            tx.set_detail(match case {
                "candidate_audit" => detail.label("task", "hit_judge"),
                "candidate_header_audit" => detail.label("task", "header_map"),
                _ => detail,
            });
            Ok(())
        });
    }
    if matches!(case, "partial_judgement" | "retained_judgement") {
        write_fixture(db, AuditAction::LlmCall, |tx| {
            // 旧审计只记任务 ID；第二批结果区分任务部分失败和完整成功。
            let status = if case == "partial_judgement" {
                "invalid_output"
            } else {
                "ok"
            };
            tx.set_detail(
                crate::infra::db::AuditDetail::new()
                    .id("job_id", "orphan-analysis")
                    .label("status", status),
            );
            Ok(())
        });
    }
}

fn old_analysis_candidate(
    tx: &mut Tx<'_>,
    task: &str,
    kind: &str,
    tombstone: bool,
) -> Result<(), SqlError> {
    let stamp = tx.hlc_packed();
    let client = tx.client_id().to_owned();
    tx.execute(
        "INSERT INTO llm_candidate(candidate_id,run_id,call_id,document_id,task,kind,label,value,
                 state,config_name,model,template,created_by,created_hlc,deleted)
         VALUES('analysis-evidence','orphan-analysis','fixture-call',?1,?2,?3,'person',?4,
                'accepted','fixture','fixture','fixture',?5,?6,?7)",
        &[
            LIVE_DOC.into(),
            task.into(),
            kind.into(),
            DELETED.into(),
            client.as_str().into(),
            stamp.into(),
            tombstone.into(),
        ],
    )?;
    Ok(())
}

fn check_conservative_path(upgraded: &Upgraded, case: &str) {
    if matches!(case, "joint_tombstone" | "joint_removed") {
        let engine = upgraded.env.engine();
        let audit = command(
            &engine,
            "log.query",
            json!({"project":upgraded.project_id,"action":["db_migrate"]}),
        );
        let ext = audit["events"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["detail"]["module"] == "ext" && row["detail"]["to_version"] == 3)
            .unwrap();
        assert_eq!(ext["detail"]["model_dictionary_evidence"], "complete");
        let rows = upgraded.session.db.read(states).unwrap();
        assert!(
            rows.contains(&(DELETED.into(), true, Some("来源未知".into()))),
            "逐词重放必须核对曾经分析过的正文：{case}"
        );
        assert_hits(
            &engine,
            upgraded,
            &format!("{DELETED}\n{CONTROL}"),
            &[CONTROL, DELETED],
        );
    } else {
        check_evidence_gate(upgraded, case);
    }
}

macro_rules! conservative_path_test {
    ($name:ident, $case:literal) => {
        #[test]
        fn $name() {
            super::run_point_with_legacy(
                OLD,
                Some(|db, _, _, _| seed_conservative_path(db, $case)),
                Some(|upgraded| check_conservative_path(upgraded, $case)),
                None,
                None,
            );
        }
    };
}

conservative_path_test!(llm_006_conservative_path_joint_tombstone, "joint_tombstone");
conservative_path_test!(llm_006_conservative_path_joint_removed, "joint_removed");
conservative_path_test!(
    llm_006_conservative_path_partial_judgement,
    "partial_judgement"
);
conservative_path_test!(
    llm_006_conservative_path_retained_judgement,
    "retained_judgement"
);
conservative_path_test!(
    llm_006_conservative_path_queued_judgement,
    "queued_judgement"
);
conservative_path_test!(llm_006_conservative_path_future_task, "future_task");
conservative_path_test!(
    llm_006_conservative_path_unknown_candidate,
    "unknown_candidate"
);
conservative_path_test!(
    llm_006_log_003_conservative_path_candidate_audit,
    "candidate_audit"
);
conservative_path_test!(
    llm_006_log_003_conservative_path_candidate_header_audit,
    "candidate_header_audit"
);
conservative_path_test!(
    llm_006_conservative_path_unconfirmed_header_candidate,
    "unconfirmed_header_candidate"
);
conservative_path_test!(
    llm_006_conservative_path_unanalysed_current,
    "unanalysed_current"
);
conservative_path_test!(
    llm_006_conservative_path_unanalysed_retired,
    "unanalysed_retired"
);

fn seed_screenshot_before_upgrade(db: &Db, retain: bool) {
    write_fixture(db, AuditAction::Import, |tx| seed_file(tx, DELETED_DOC));
    write_fixture(db, AuditAction::LlmQueueChange, |tx| {
        old_header_publication(tx, DELETED_DOC, "person", &[DELETED])?;
        tx.execute("DELETE FROM llm_candidate WHERE task='classify'", &[])?;
        single_person(tx)
    });
    if !retain {
        old_delete(db, DELETED_DOC);
    }
    write_fixture(db, AuditAction::Import, |tx| seed_file(tx, LIVE_DOC));
    write_fixture(db, AuditAction::Parse, |tx| {
        // 用已存的文字识别结果复核升级前已导入、从未进行模型分析的截图。
        parse::seed_stable_current_text(tx, LIVE_DOC, &[("paragraph", None, DELETED, None)])?;
        seed_parse_evidence(tx, LIVE_DOC)
    });
}

fn check_screenshot_before_upgrade(upgraded: &Upgraded, retain: bool) {
    let engine = upgraded.env.engine();
    configure_model_dictionary_fixture(&engine);
    let listing = command(
        &engine,
        "llm.dictionary-list",
        json!({"project":upgraded.project_id}),
    );
    assert!(
        listing.get("unknown_sources").is_none(),
        "未分析的截图已具备解析证据"
    );
    let expected: &[_] = if retain { &[DELETED] } else { &[] };
    assert_dictionary_hits(&engine, upgraded, LIVE_DOC, expected);
}

#[test]
fn llm_006_nfr_006_evidence_gate_screenshot_imported_before_upgrade() {
    super::run_point_with_legacy(
        OLD,
        Some(|db, _, _, _| seed_screenshot_before_upgrade(db, false)),
        Some(|upgraded| check_screenshot_before_upgrade(upgraded, false)),
        None,
        None,
    );
    super::run_point_with_legacy(
        OLD,
        Some(|db, _, _, _| seed_screenshot_before_upgrade(db, true)),
        Some(|upgraded| check_screenshot_before_upgrade(upgraded, true)),
        None,
        None,
    );
}

fn check_unknown_confirmation_race(upgraded: &Upgraded, swap: bool) {
    let engine = upgraded.env.engine();
    let term = |tx: &mut Tx<'_>, document, word| {
        extract::collect_model_dictionary_fixture(
            tx,
            document,
            [(clairmap_contracts::ontology::EntityType::Person, word)],
        )?;
        Ok(())
    };
    write_fixture(&upgraded.session.db, AuditAction::LlmQueueChange, |tx| {
        term(tx, LIVE_DOC, AMBIGUOUS)
    });
    let args = json!({"project":upgraded.project_id, "unknown_only":true});
    let mut confirmation = engine
        .confirmation("llm.dictionary-revoke", args.clone())
        .unwrap()
        .unwrap();
    assert!(confirmation.text.contains("1 条旧词条"));
    assert!(!confirmation.params.to_string().contains(AMBIGUOUS));
    if swap {
        write_fixture(&upgraded.session.db, AuditAction::LlmQueueChange, |tx| {
            term(tx, FIRST_DOC, MISSING)
        });
    }
    command(
        &engine,
        "doc.delete",
        json!({"project":upgraded.project_id,"document":LIVE_DOC,"yes":true}),
    );
    let before = upgraded.session.db.read(states).unwrap();
    confirmation.params["yes"] = json!(true);
    let result = engine.run_command("llm.dictionary-revoke", confirmation.params);
    assert_eq!(
        result.err().map(|error| error.code),
        Some(clairmap_contracts::cli::ErrorCode::Conflict)
    );
    assert_eq!(upgraded.session.db.read(states).unwrap(), before);
    let mut fresh = engine
        .confirmation("llm.dictionary-revoke", args)
        .unwrap()
        .unwrap();
    fresh.params["yes"] = json!(true);
    let result = command(&engine, "llm.dictionary-revoke", fresh.params);
    assert_eq!(result["stopped_unknown"], if swap { 1 } else { 2 });
}

#[test]
fn llm_006_sec_011_unknown_confirmation_rejects_added_stop() {
    super::run_point_with_legacy(
        OLD,
        Some(seed_all_cases),
        Some(|upgraded| check_unknown_confirmation_race(upgraded, false)),
        None,
        None,
    );
}

#[test]
fn llm_006_sec_011_unknown_confirmation_rejects_swapped_stop() {
    super::run_point_with_legacy(
        OLD,
        Some(seed_all_cases),
        Some(|upgraded| check_unknown_confirmation_race(upgraded, true)),
        None,
        None,
    );
}
