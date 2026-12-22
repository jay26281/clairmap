use super::super::*;

#[test]
fn llm_006_cli_template_drop_parses_repeated_keep_and_drop_columns() {
    let matches = tree::build()
        .try_get_matches_from([
            "clairmap",
            "llm",
            "template-save",
            "doc_00000000",
            "candidate",
            "--keep-column",
            "4",
            "--keep-column",
            "6",
            "--drop-column",
            "2",
            "--drop-column",
            "5",
        ])
        .expect("注册表派生的重复选项");
    let (name, leaf) = tree::selected(&matches);
    let spec = clairmap_core::commands::find(&name).expect("保存命令");
    let params = tree::params_of(spec, leaf);
    assert_eq!(params["keep_column"], serde_json::json!(["4", "6"]));
    assert_eq!(params["drop_column"], serde_json::json!(["2", "5"]));
}

#[test]
fn llm_006_cli_template_drop_prints_removed_and_restored_columns() {
    let result = serde_json::json!({
        "columns": 2,
        "changed": true,
        "removed_columns": [{"column": 2, "label": "url"}, {"column": 3, "label": "domain", "user_excluded":true}],
        "restored_columns": [{"column": 4, "label": "person"}],
    });
    let text = render::text("llm.template-save", &result);
    assert!(text.contains("去掉了：第 2 列（网址，本表已撤销）"));
    assert!(text.contains("去掉了：第 3 列（域名，手动排除）"));
    assert!(text.contains("加回了：第 4 列（人员）"));
}
