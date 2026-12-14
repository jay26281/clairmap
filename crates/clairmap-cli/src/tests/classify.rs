use super::*;

#[test]
fn ing_017_sch_004_batch_classification_is_visible_in_list_and_facets() {
    let temp = TempDir::new("batch-classification");
    let root = corpus(&temp);
    let output = plain(
        &temp,
        &[
            "clairmap",
            "import",
            &root,
            "--recursive",
            "--until",
            "none",
            "--category",
            "plans_designs",
            "--tag",
            "虚构资料",
            "--json",
        ],
    );
    assert_eq!(output.code, 0);
    let data = data_of(&output);
    let batch = data["batch"]["batch_id"].as_str().unwrap();
    let changed = plain(
        &temp,
        &[
            "clairmap",
            "doc",
            "classify",
            "--batch",
            batch,
            "--sensitivity",
            "core",
            "--json",
        ],
    );
    assert_eq!(changed.code, 0);
    let count = data_of(&changed)["sensitivity_changed"].as_u64().unwrap();
    assert!(count > 0);
    let listed = plain(
        &temp,
        &[
            "clairmap",
            "doc",
            "list",
            "--tag",
            "虚构资料",
            "--category",
            "plans_designs",
            "--sensitivity",
            "core",
            "--json",
        ],
    );
    assert_eq!(listed.code, 0);
    let list = data_of(&listed);
    assert_eq!(list["page"]["total"], count);
    assert_eq!(list["documents"][0]["sensitivity"]["source"], "human");
    let facets = plain(
        &temp,
        &[
            "clairmap",
            "doc",
            "facets",
            "--facet",
            "tag",
            "--category",
            "plans_designs",
            "--json",
        ],
    );
    assert_eq!(facets.code, 0);
    let data = data_of(&facets);
    assert_eq!(data["facets"][0]["values"][0]["value"], "虚构资料");
    assert_eq!(data["facets"][0]["values"][0]["count"], count);
}
