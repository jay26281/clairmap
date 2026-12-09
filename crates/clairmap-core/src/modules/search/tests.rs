use crate::modules::project;
use crate::{Engine, runtime::test_support::Env};
use serde_json::{Value, json};

fn ok(engine: &Engine, name: &str, params: Value) -> Value {
    let reply = engine
        .run_command(name, params)
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    assert!(reply.error.is_none(), "{name}: {:?}", reply.error);
    reply.data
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
