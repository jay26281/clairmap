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

fn host_table_with_rule_takeover(engine: &Engine) -> (String, LlmRunReport) {
    use clairmap_contracts::extract_cmd::MentionDetail;

    let server = FakeServer::start(|_, _| {
        openai_stream(r#"{"columns":[{"index":0,"type":"host"},{"index":1,"type":"department"}]}"#)
    });
    add_config(engine, "map", &server.base_url(), json!({"tier":"1A"}));
    let document = note_with_text(engine, "主机列表");
    seed_text(
        engine,
        &document,
        &[
            ("table", Some(r#"{"rows":2,"columns":2}"#), "", None),
            (
                "table_cell",
                Some(r#"{"row":0,"column":0,"row_span":1,"col_span":1}"#),
                "主机名",
                Some(0),
            ),
            (
                "table_cell",
                Some(r#"{"row":0,"column":1,"row_span":1,"col_span":1}"#),
                "部门",
                Some(0),
            ),
            (
                "table_cell",
                Some(r#"{"row":1,"column":0,"row_span":1,"col_span":1}"#),
                "fixture-host-01",
                Some(0),
            ),
            (
                "table_cell",
                Some(r#"{"row":1,"column":1,"row_span":1,"col_span":1}"#),
                "研发部",
                Some(0),
            ),
        ],
    );
    let report = run(engine, &document, "map");
    let template_params = params(&document, &report);
    let before: Value = ok(engine, PREVIEW, template_params);
    assert_eq!(before["columns"], 2);
    let _: Value = ok(engine, "extract.run", json!({"all":true}));
    let hosts: MentionList = ok(
        engine,
        "mention.list",
        json!({"doc":document,"entity_type":"host","include_retired":true}),
    );
    assert_eq!(hosts.items.len(), 2);
    let model = hosts
        .items
        .iter()
        .find(|item| item.retired)
        .expect("模型主机退役");
    assert_eq!(model.rule.as_deref(), Some("header_map"));
    let rule = hosts
        .items
        .iter()
        .find(|item| !item.retired)
        .expect("规则接管主机");
    assert_eq!(model.block_id, rule.block_id);
    assert!(rule.rule.as_deref().is_some_and(|name| name.contains('/')));
    let detail: MentionDetail = ok(engine, "mention.show", json!({"id":rule.id}));
    assert!(
        detail
            .mention
            .attributes
            .iter()
            .any(|attr| attr.name == "_clairmap_column_score_v1")
    );
    (document, report)
}

#[test]
fn llm_006_template_drop_review_b1_rule_takeover_keeps_host_column() {
    let (_env, engine) = env_and_engine();
    let (document, report) = host_table_with_rule_takeover(&engine);
    let preview: Value = ok(&engine, PREVIEW, params(&document, &report));
    assert_eq!(preview["removed_columns"], json!([]));
    assert_eq!(preview["columns"], 2);
}

#[test]
fn llm_006_template_drop_review_b1_legacy_rule_takeover_keeps_host_column() {
    let (env, engine) = env_and_engine();
    // 旧版初次发布和规则接管只写提及，不留下撤销记号。重开库后按旧版证据读取。
    let (document, report) = host_table_with_rule_takeover(&engine);
    let key = revocation_key(&engine, &document, &report, "host");
    assert!(
        project_db(&engine)
            .read(|view| crate::infra::db::meta_get(view, &key))
            .expect("读取旧库中的记号")
            .is_none()
    );
    drop(engine);
    let engine = env.engine();
    let preview: Value = ok(&engine, PREVIEW, params(&document, &report));
    assert_eq!(preview["removed_columns"], json!([]));
    assert_eq!(preview["columns"], 2);
}

#[test]
fn llm_006_template_drop_ignores_tombstones_from_mapping_publication() {
    let (_env, engine) = env_and_engine();
    let different = FakeServer::start(|_, _| {
        openai_stream(
            r#"{"columns":[{"index":2,"type":"business_system"},{"index":4,"type":"department"}]}"#,
        )
    });
    add_config(
        &engine,
        "different",
        &different.base_url(),
        json!({"tier":"1A"}),
    );
    let _server = server(&engine);
    let document = table(&engine, "原表");
    let original = run(&engine, &document, "different");
    let revised = run(&engine, &document, "map");
    assert_eq!(
        candidate(&original, "business_system").block_id,
        candidate(&revised, "domain").block_id
    );
    let superseded: MentionList = ok(
        &engine,
        "mention.list",
        json!({
            "doc":document,"entity_type":"business_system","include_retired":true
        }),
    );
    assert_eq!(superseded.items.len(), 1);
    assert!(superseded.items[0].retired);
    let preview: Value = ok(&engine, PREVIEW, params(&document, &revised));
    assert_eq!(preview["removed_columns"], json!([]));
    assert_eq!(preview["columns"], 4);
}

fn revocation_key(engine: &Engine, document: &str, report: &LlmRunReport, label: &str) -> String {
    let db = project_db(engine);
    let generation = db
        .read(|view| crate::modules::parse::current_ir(view, document))
        .expect("读取当前解析")
        .expect("当前解析")
        .generation;
    let header = candidate(report, label)
        .block_id
        .as_deref()
        .expect("列表头");
    format!("llm:header_revocation_v1:{document}:{generation}:{header}")
}

fn project_db(engine: &Engine) -> crate::infra::db::Db {
    let runtime = engine.runtime().expect("状态");
    project::open_project_db(&runtime.project_env(), &runtime.default_project_id).expect("项目库")
}

fn revocation_marker(db: &crate::infra::db::Db, key: &str) -> String {
    db.read(|view| crate::infra::db::meta_get(view, key))
        .expect("读记号")
        .expect("有撤销或重新应用记号")
}

#[test]
fn llm_006_template_drop_review_b2_legacy_reapplication_supersedes_revocation() {
    use crate::infra::db::meta_set;

    let (_env, engine) = env_and_engine();
    let server = server(&engine);
    let document = table(&engine, "原表");
    let original = run(&engine, &document, "map");
    assert_eq!(
        revoke(&engine, &document, &original, "person")["retired"],
        1
    );
    assert_eq!(revoke(&engine, &document, &original, "url")["retired"], 0);
    let person_key = revocation_key(&engine, &document, &original, "person");
    let url_key = revocation_key(&engine, &document, &original, "url");
    let db = project_db(&engine);
    let person_marker = revocation_marker(&db, &person_key);
    let url_marker = revocation_marker(&db, &url_key);
    add_config(&engine, "legacy", &server.base_url(), json!({"tier":"1A"}));
    let reapplied = run(&engine, &document, "legacy");
    assert_eq!(reapplied.results[0].job.state, "done");
    assert_eq!(reapplied.results[0].calls, 1);
    // 模型调用与发布走正常入口。旧版发布没有更新记号，恢复发布前的记号模拟该写入语义。
    db.write(
        OpSpec::new(AuditAction::LlmQueueChange, Via::Cli),
        |tx| -> Result<(), crate::infra::db::SqlError> {
            meta_set(tx, &person_key, &person_marker)?;
            meta_set(tx, &url_key, &url_marker)?;
            Ok(())
        },
    )
    .expect("保留旧记号");
    let preview: Value = ok(&engine, PREVIEW, params(&document, &reapplied));
    assert_eq!(
        preview["removed_columns"],
        json!([]),
        "旧版重跑 done、calls=1"
    );
    assert_eq!(preview["columns"], 4);
}

#[test]
fn llm_006_template_drop_review_b2_legacy_revocation_supersedes_reapplication() {
    let (_env, engine) = env_and_engine();
    let server = server(&engine);
    let document = table(&engine, "原表");
    let original = run(&engine, &document, "map");
    assert_eq!(
        revoke(&engine, &document, &original, "person")["retired"],
        1
    );
    add_config(&engine, "rerun", &server.base_url(), json!({"tier":"1A"}));
    let reapplied = run(&engine, &document, "rerun");
    assert_eq!(reapplied.results[0].job.state, "done");
    assert_eq!(reapplied.results[0].calls, 1);
    let header = candidate(&reapplied, "person")
        .block_id
        .as_deref()
        .expect("人员表头");
    let retired = project_db(&engine)
        .write(OpSpec::new(AuditAction::LlmQueueChange, Via::Cli), |tx| {
            crate::modules::extract::revoke_model_column(tx, &document, header, None)
        })
        .expect("旧版只退役提及");
    assert_eq!(retired, 1);
    let preview: Value = ok(&engine, PREVIEW, params(&document, &reapplied));
    assert_eq!(
        preview["removed_columns"],
        json!([{"column":4,"label":"person"}]),
        "旧版撤销 retired=1"
    );
}

#[test]
fn llm_006_template_drop_review_b3_requires_reselection_after_preview_changes() {
    let (_env, engine) = env_and_engine();
    let engine = engine.with_via(Via::Gui);
    let _server = server(&engine);
    let document = table(&engine, "原表");
    let report = run(&engine, &document, "map");
    let mut save_params = params(&document, &report);
    let preview: Value = ok(&engine, PREVIEW, save_params.clone());
    assert_eq!(preview["columns"], 4);
    save_params["if_columns"] = preview["if_columns"].clone();
    save_params["keep_column"] = json!([]);
    save_params["drop_column"] = json!([]);
    assert_eq!(revoke(&engine, &document, &report, "person")["retired"], 1);
    match engine.human_confirmation(SAVE, &save_params) {
        Err(error) => assert_eq!(error.info().code, ErrorCode::Conflict),
        Ok(Some(confirm)) => panic!(
            "页面勾选了 4 列却进入原生确认，确认排除了第 4 列：{}",
            confirm.text.contains("第 4 列（人员，本表已撤销）")
        ),
        Ok(None) => panic!("旧预览未报冲突"),
    }

    let fresh: Value = ok(&engine, PREVIEW, params(&document, &report));
    save_params["if_columns"] = json!(fresh["if_columns"].as_str().expect("预览范围"));
    save_params["keep_column"] = json!(["4"]);
    save_params["drop_column"] = json!(["2"]);
    let confirm = confirmation(&engine, &save_params);
    assert!(
        confirm
            .text
            .contains("第 3 列：domain；第 4 列：person；第 5 列：department")
    );
    assert!(confirm.text.contains("去掉了：第 2 列（网址，手动排除）"));
    assert!(confirm.text.contains("加回了：第 4 列（人员）"));
    let result = engine
        .run_command_confirmed_by_human(SAVE, confirm.params)
        .expect("按新勾选保存");
    assert!(result.error.is_none());
    assert_eq!(result.data["columns"], 3);
    assert_eq!(
        result.data["removed_columns"],
        json!([{"column":2,"label":"url","user_excluded":true}])
    );
    assert_eq!(
        result.data["restored_columns"],
        json!([{"column":4,"label":"person"}])
    );
}

#[test]
fn llm_006_template_drop_preserves_revocation_on_failed_or_queued_mapping() {
    let (_env, engine) = env_and_engine();
    let _server = server(&engine);
    let document = table(&engine, "原表");
    let initial = run(&engine, &document, "map");
    revoke(&engine, &document, &initial, "person");
    let template_params = params(&document, &initial);
    let before: Value = ok(&engine, PREVIEW, template_params.clone());
    assert_eq!(
        before["removed_columns"],
        json!([{"column":4,"label":"person"}])
    );
    let key = revocation_key(&engine, &document, &initial, "person");
    let db = project_db(&engine);
    let marker = revocation_marker(&db, &key);

    let invalid = FakeServer::start(|_, _| openai_stream("invalid"));
    add_config(
        &engine,
        "invalid",
        &invalid.base_url(),
        json!({"tier":"1A"}),
    );
    let failed = run(&engine, &document, "invalid");
    assert_eq!(failed.results[0].job.state, "failed");
    assert_eq!(revocation_marker(&db, &key), marker);
    assert_eq!(
        ok::<Value>(&engine, PREVIEW, template_params.clone()),
        before
    );

    add_config(&engine, "queued", &invalid.base_url(), json!({"tier":"1A"}));
    let queued: LlmRunReport = ok(
        &engine,
        "llm.run",
        json!({
            "document":document,"task":"header_map","config":"queued","enqueue_only":true
        }),
    );
    assert_eq!(queued.enqueued, 1);
    assert!(queued.results.is_empty());
    assert_eq!(revocation_marker(&db, &key), marker);
    assert_eq!(ok::<Value>(&engine, PREVIEW, template_params), before);
}

#[test]
fn llm_006_template_drop_reuse_only_clears_markers_for_applied_columns() {
    let (_env, engine) = env_and_engine();
    let server = server(&engine);
    let document = table(&engine, "原表");
    let initial = run(&engine, &document, "map");
    revoke(&engine, &document, &initial, "person");
    revoke(&engine, &document, &initial, "url");
    let person_key = revocation_key(&engine, &document, &initial, "person");
    let url_key = revocation_key(&engine, &document, &initial, "url");
    let db = project_db(&engine);
    let person_marker = revocation_marker(&db, &person_key);
    let url_marker = revocation_marker(&db, &url_key);
    let mut selected = params(&document, &initial);
    selected["keep_column"] = json!(["2"]);
    assert_eq!(save(&engine, &selected)["columns"], 3);

    add_config(&engine, "reuse", &server.base_url(), json!({"tier":"1A"}));
    let reused = run(&engine, &document, "reuse");
    assert_eq!(reused.results[0].job.state, "done");
    assert_eq!(reused.results[0].calls, 0);
    assert_eq!(reused.results[0].accepted, 3);
    assert_eq!(candidate(&reused, "url").template, "header_template@1");
    assert_eq!(revocation_marker(&db, &person_key), person_marker);
    let updated_url = revocation_marker(&db, &url_key);
    let revision = |marker: &str| {
        marker
            .split_once(':')
            .and_then(|(_, value)| value.parse::<i64>().ok())
            .expect("记号修订")
    };
    assert!(updated_url.starts_with("applied:"));
    assert!(revision(&updated_url) > revision(&url_marker));
}

#[test]
fn llm_006_template_drop_rejects_empty_save_but_can_preview_and_restore_all_revoked() {
    let (_env, engine) = env_and_engine();
    let _server = server(&engine);
    let document = table(&engine, "原表");
    let report = run(&engine, &document, "map");
    let template_params = params(&document, &report);
    assert_eq!(save(&engine, &template_params)["columns"], 4);

    let mut empty = template_params.clone();
    empty["drop_column"] = json!(["2", "3", "4", "5"]);
    let rejected = engine
        .human_confirmation(SAVE, &empty)
        .expect_err("不能保存零列");
    assert_eq!(rejected.info().code, ErrorCode::Usage);
    verify_reuse(&engine, true);

    for label in ["url", "domain", "person", "department"] {
        revoke(&engine, &document, &report, label);
    }
    let preview: Value = ok(&engine, PREVIEW, template_params.clone());
    assert_eq!(preview["columns"], 0);
    assert_eq!(preview["included_columns"], json!([]));
    assert_eq!(
        preview["removed_columns"]
            .as_array()
            .expect("排除清单")
            .len(),
        4
    );
    let mut restore = template_params;
    restore["if_columns"] = preview["if_columns"].clone();
    restore["keep_column"] = json!(["4"]);
    let saved = save(&engine, &restore);
    assert_eq!(saved["columns"], 1);
    assert_eq!(
        saved["restored_columns"],
        json!([{"column":4,"label":"person"}])
    );
}

#[test]
fn log_003_llm_006_template_drop_audit_write_failure_preserves_saved_mapping() {
    let (_env, engine) = env_and_engine();
    let _server = server(&engine);
    let document = table(&engine, "原表");
    let report = run(&engine, &document, "map");
    let template_params = params(&document, &report);
    assert_eq!(save(&engine, &template_params)["columns"], 4);
    revoke(&engine, &document, &report, "person");
    let confirm = confirmation(&engine, &template_params);
    let db = project_db(&engine);
    db.tamper_for_tests(
        // xtask-allow(R1): 测试库触发器模拟保存模板后的审计写入失败。
        "CREATE TRIGGER llm_test_fail_template_save BEFORE INSERT ON aud_event
         WHEN NEW.action = 'llm_queue_change'
         BEGIN SELECT RAISE(ABORT, '测试审计故障'); END;",
    )
    .expect("模拟审计写入失败");
    let failed = engine.run_command_confirmed_by_human(SAVE, confirm.params);
    assert!(failed.is_err() || failed.is_ok_and(|reply| reply.error.is_some()));
    db.tamper_for_tests("DROP TRIGGER llm_test_fail_template_save")
        .expect("恢复审计写入");
    verify_reuse(&engine, true);
}
