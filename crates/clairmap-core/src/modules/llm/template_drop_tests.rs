use clairmap_contracts::extract_cmd::MentionList;
use clairmap_contracts::ontology::EntityType;

use super::{
    AuditAction, AuditDetail, Engine, ErrorCode, FakeServer, LlmRunReport, OpSpec, Value, Via,
    add_config, detail, env_and_engine, error_code, json, note_with_text, ok, openai_stream,
    project, project_events, seed_text,
};

const SAVE: &str = "llm.template-save";
const PREVIEW: &str = "llm.template-preview";

fn server(engine: &Engine) -> FakeServer {
    let server = FakeServer::start(|_, _| {
        openai_stream(
            r#"{"columns":[{"index":0,"type":"other"},{"index":1,"type":"url"},{"index":2,"type":"domain"},{"index":3,"type":"person"},{"index":4,"type":"department"}]}"#,
        )
    });
    add_config(engine, "map", &server.base_url(), json!({"tier": "1A"}));
    server
}

fn table(engine: &Engine, name: &str) -> String {
    table_with_url(engine, name, "https://example.com")
}

fn table_with_url(engine: &Engine, name: &str, url: &str) -> String {
    let document = note_with_text(engine, name);
    let rows = [
        ["序号", "网址", "域名", "姓名", "部门"],
        ["10", url, "example.com", "王小明", "研发部"],
    ];
    let coordinates: Vec<_> = rows
        .iter()
        .enumerate()
        .flat_map(|(row, values)| {
            (0..values.len()).map(move |column| {
                json!({"row": row, "column": column, "row_span": 1, "col_span": 1}).to_string()
            })
        })
        .collect();
    let mut blocks = vec![("table", Some(r#"{"rows":2,"columns":5}"#), "", None)];
    blocks.extend(
        rows.into_iter()
            .flatten()
            .zip(&coordinates)
            .map(|(text, attrs)| ("table_cell", Some(attrs.as_str()), text, Some(0))),
    );
    seed_text(engine, &document, &blocks);
    document
}

fn run(engine: &Engine, document: &str, config: &str) -> LlmRunReport {
    ok(
        engine,
        "llm.run",
        json!({"document": document, "task": "header_map", "config": config}),
    )
}

fn candidate<'a>(
    report: &'a LlmRunReport,
    label: &str,
) -> &'a clairmap_contracts::llm_cmd::LlmCandidate {
    report.results[0]
        .candidates
        .iter()
        .find(|row| row.label == label && row.reason.is_none())
        .expect("通过核对的列候选")
}

fn revoke(engine: &Engine, document: &str, report: &LlmRunReport, label: &str) -> Value {
    ok(
        engine,
        "llm.column-revoke",
        json!({"document": document, "header": candidate(report, label).block_id}),
    )
}

fn params(document: &str, report: &LlmRunReport) -> Value {
    json!({"document": document, "candidate": candidate(report, "department").candidate_id})
}

fn confirmation(engine: &Engine, params: &Value) -> crate::commands::Confirmation {
    engine
        .human_confirmation(SAVE, params)
        .expect("确认请求")
        .expect("需要本人确认")
}

fn save(engine: &Engine, params: &Value) -> Value {
    let reply = engine
        .run_command_confirmed_by_human(SAVE, confirmation(engine, params).params)
        .expect("本人确认后保存");
    assert!(reply.error.is_none());
    reply.data
}

fn verify_reuse(engine: &Engine, person: bool) {
    let copy = table(engine, "模板套用");
    let report = run(engine, &copy, "map");
    assert_eq!(report.results[0].calls, 0);
    assert_eq!(
        candidate(&report, "department").template,
        "header_template@1"
    );
    let mentions: MentionList = ok(engine, "mention.list", json!({"doc": copy}));
    let from_template = |entity_type| {
        mentions.items.iter().any(|item| {
            item.rule.as_deref() == Some("header_template") && item.entity_type == entity_type
        })
    };
    assert_eq!(from_template(EntityType::Person), person);
    assert!(from_template(EntityType::Department));
}

#[test]
fn llm_006_template_drop_excludes_revoked_columns_even_without_model_mentions() {
    let (_env, engine) = env_and_engine();
    let _server = server(&engine);
    let document = table(&engine, "原表");
    let report = run(&engine, &document, "map");
    assert_eq!(revoke(&engine, &document, &report, "person")["retired"], 1);
    assert_eq!(revoke(&engine, &document, &report, "url")["retired"], 0);
    let params = params(&document, &report);
    let confirm = confirmation(&engine, &params);
    assert!(confirm.text.contains("去掉了：第 4 列（人员，本表已撤销）"));
    let result = save(&engine, &params);
    let removed = json!([{"column": 2, "label": "url"}, {"column": 4, "label": "person"}]);
    assert_eq!(result["removed_columns"], removed);
    assert_eq!(result["restored_columns"], json!([]));
    assert_eq!(result["columns"], 2);
    let audit = project_events(&engine)
        .into_iter()
        .find(|event| {
            event.action == "llm_queue_change" && detail(event, "op") == "header_template_save"
        })
        .expect("保存审计");
    assert_eq!(
        *detail(&audit, "removed_columns"),
        json!(["2:url", "4:person"])
    );
    assert!(
        !audit
            .detail
            .expect("审计明细")
            .to_string()
            .contains("王小明")
    );
    verify_reuse(&engine, false);
}

#[test]
fn llm_006_template_drop_previews_and_restores_selected_columns() {
    let (_env, engine) = env_and_engine();
    let _server = server(&engine);
    let document = table(&engine, "原表");
    let report = run(&engine, &document, "map");
    revoke(&engine, &document, &report, "person");
    revoke(&engine, &document, &report, "url");
    let mut params = params(&document, &report);
    let preview: Value = ok(&engine, PREVIEW, params.clone());
    assert_eq!(
        preview["removed_columns"],
        json!([{"column": 2, "label": "url"}, {"column": 4, "label": "person"}])
    );
    assert_eq!(preview["columns"], 2);
    params["keep_column"] = json!(["4"]);
    let confirm = confirmation(&engine, &params);
    assert!(confirm.text.contains("加回了：第 4 列（人员）"));
    let result = save(&engine, &params);
    assert_eq!(
        result["removed_columns"],
        json!([{"column": 2, "label": "url"}])
    );
    assert_eq!(
        result["restored_columns"],
        json!([{"column": 4, "label": "person"}])
    );
    assert_eq!(result["columns"], 3);
    verify_reuse(&engine, true);
}

#[test]
fn llm_006_template_drop_reapplication_clears_the_column_revocation() {
    let (_env, engine) = env_and_engine();
    let server = server(&engine);
    add_config(&engine, "rerun", &server.base_url(), json!({"tier": "1A"}));
    let document = table(&engine, "原表");
    let report = run(&engine, &document, "map");
    revoke(&engine, &document, &report, "person");
    revoke(&engine, &document, &report, "url");
    assert_eq!(
        confirmation(&engine, &params(&document, &report))
            .text
            .matches("本表已撤销")
            .count(),
        2
    );
    let reapplied = run(&engine, &document, "rerun");
    assert_eq!(reapplied.results[0].calls, 1);
    let result = save(&engine, &params(&document, &reapplied));
    assert_eq!(result["removed_columns"], json!([]));
    assert_eq!(result["columns"], 4);
    verify_reuse(&engine, true);
}

#[test]
fn llm_006_template_drop_recognizes_legacy_tombstones() {
    let (_env, engine) = env_and_engine();
    let _server = server(&engine);
    let document = table(&engine, "旧版原表");
    let report = run(&engine, &document, "map");
    let header = candidate(&report, "person")
        .block_id
        .as_deref()
        .expect("人员列表头");
    let url_header = candidate(&report, "url")
        .block_id
        .as_deref()
        .expect("网址列表头");
    let runtime = engine.runtime().expect("状态");
    let db = project::open_project_db(&runtime.project_env(), &runtime.default_project_id)
        .expect("项目库");
    let retired = db
        .write(
            OpSpec::new(AuditAction::LlmQueueChange, Via::Cli)
                .target(runtime.default_project_id.clone()),
            |tx| {
                let person =
                    crate::modules::extract::revoke_model_column(tx, &document, header, None)?;
                let url =
                    crate::modules::extract::revoke_model_column(tx, &document, url_header, None)?;
                Ok::<_, crate::infra::db::SqlError>((person, url))
            },
        )
        .expect("旧版路径仅退役提及");
    assert_eq!(retired, (1, 0));
    let result = save(&engine, &params(&document, &report));
    assert_eq!(
        result["removed_columns"],
        json!([{"column": 4, "label": "person"}])
    );
    verify_reuse(&engine, false);
}

#[test]
fn llm_006_template_drop_manually_excludes_a_legacy_score_only_column() {
    let (_env, engine) = env_and_engine();
    let _server = server(&engine);
    let document = table_with_url(
        &engine,
        "旧版仅调评分的表",
        "https://portal.linlan.edu.cn/login",
    );
    let _: Value = ok(&engine, "extract.run", json!({"all": true}));
    let url_confidence = || {
        let urls: MentionList = ok(
            &engine,
            "mention.list",
            json!({"doc": document, "entity_type": "url", "include_retired": true}),
        );
        assert_eq!(urls.items.len(), 1);
        let url = &urls.items[0];
        assert!(!url.retired);
        assert!(url.rule.as_deref().is_some_and(|rule| rule.contains('/')));
        url.confidence
    };
    let base = url_confidence();
    let report = run(&engine, &document, "map");
    assert!(url_confidence() > base, "表头映射应提高网址规则提及的评分");

    let header = candidate(&report, "url")
        .block_id
        .as_deref()
        .expect("网址列表头");
    let runtime = engine.runtime().expect("状态");
    let db = project::open_project_db(&runtime.project_env(), &runtime.default_project_id)
        .expect("项目库");
    let revoke_detail = || AuditDetail::new().label("op", "column_revoke");
    let mut op = db
        .begin_op(
            OpSpec::new(AuditAction::LlmQueueChange, Via::Cli)
                .target(runtime.default_project_id.clone())
                .detail(revoke_detail())
                .exclusive(),
        )
        .expect("旧版撤销开始");
    let mut retired = 0;
    op.finish_by_ref_with(revoke_detail(), |tx| {
        retired = crate::modules::extract::revoke_model_column(tx, &document, header, None)?;
        Ok::<_, crate::infra::db::SqlError>(())
    })
    .expect("旧版撤销完成");
    assert_eq!(retired, 0);
    assert!((url_confidence() - base).abs() < f32::EPSILON);

    let mut params = params(&document, &report);
    let preview: Value = ok(&engine, PREVIEW, params.clone());
    assert_eq!(preview["removed_columns"], json!([]));
    assert_eq!(
        preview["included_columns"],
        json!([
            {"column": 2, "label": "url"}, {"column": 3, "label": "domain"},
            {"column": 4, "label": "person"}, {"column": 5, "label": "department"},
        ])
    );
    assert!(confirmation(&engine, &params).text.contains("第 2 列：url"));
    params["drop_column"] = json!(["2"]);
    assert!(
        confirmation(&engine, &params)
            .text
            .contains("去掉了：第 2 列（网址，手动排除）")
    );
    let result = save(&engine, &params);
    assert_eq!(
        result["removed_columns"],
        json!([{"column": 2, "label": "url", "user_excluded": true}])
    );
    assert_eq!(result["columns"], 3);
    let audit = project_events(&engine)
        .into_iter()
        .find(|event| {
            event.action == "llm_queue_change" && detail(event, "op") == "header_template_save"
        })
        .expect("手动排除的审计");
    assert_eq!(*detail(&audit, "removed_columns"), json!(["2:url"]));
    let copy = table_with_url(
        &engine,
        "网址列已手动排除的副本",
        "https://portal.linlan.edu.cn/login",
    );
    let reused = run(&engine, &copy, "map");
    assert_eq!(reused.results[0].calls, 0);
    assert!(
        !reused.results[0]
            .candidates
            .iter()
            .any(|row| row.label == "url")
    );
    assert_eq!(
        candidate(&reused, "department").template,
        "header_template@1"
    );
}

#[test]
fn llm_006_template_drop_preserves_a_preexisting_template() {
    let (_env, engine) = env_and_engine();
    let _server = server(&engine);
    let document = table(&engine, "旧模板来源");
    let report = run(&engine, &document, "map");
    assert_eq!(save(&engine, &params(&document, &report))["columns"], 4);
    revoke(&engine, &document, &report, "person");
    verify_reuse(&engine, true);
}

#[test]
fn llm_006_template_drop_rejects_invalid_columns_and_stale_confirmation() {
    let (_env, engine) = env_and_engine();
    let _server = server(&engine);
    let document = table(&engine, "原表");
    let report = run(&engine, &document, "map");
    let mut params = params(&document, &report);
    let before = confirmation(&engine, &params);
    revoke(&engine, &document, &report, "person");
    assert_eq!(
        engine
            .run_command_confirmed_by_human(SAVE, before.params)
            .expect_err("变化后要重新确认")
            .code,
        ErrorCode::Conflict
    );
    for invalid in ["0", "部门", "5", "42"] {
        params["keep_column"] = json!([invalid]);
        assert_eq!(
            error_code(&engine, SAVE, params.clone()),
            Some(ErrorCode::Usage)
        );
    }
    params["keep_column"] = json!(["4"]);
    for invalid in ["0", "网址", "1", "4", "42"] {
        params["drop_column"] = json!([invalid]);
        assert_eq!(
            error_code(&engine, SAVE, params.clone()),
            Some(ErrorCode::Usage)
        );
    }
}
