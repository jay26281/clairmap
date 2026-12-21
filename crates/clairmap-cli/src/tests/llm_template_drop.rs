use super::super::*;

#[test]
fn llm_006_cli_template_drop_parses_repeated_keep_column() {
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
        ])
        .expect("注册表派生的重复选项");
    let (name, leaf) = tree::selected(&matches);
    let spec = clairmap_core::commands::find(&name).expect("保存命令");
    assert_eq!(
        tree::params_of(spec, leaf)["keep_column"],
        serde_json::json!(["4", "6"])
    );
}

#[test]
fn llm_006_cli_template_drop_prints_removed_and_restored_columns() {
    let result = serde_json::json!({
        "columns": 2,
        "changed": true,
        "removed_columns": [{"column": 2, "label": "url"}],
        "restored_columns": [{"column": 4, "label": "person"}],
    });
    let text = render::text("llm.template-save", &result);
    assert!(text.contains("去掉了：第 2 列（网址，本表已撤销）"));
    assert!(text.contains("加回了：第 4 列（人员）"));
}
