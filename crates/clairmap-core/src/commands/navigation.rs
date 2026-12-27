//! 资料导航，只读同一份项目快照。

use super::{
    ArgSpec, CommandError, CommandSpec, Example, Group, PROJECT_ARG, Reply, Scope, search,
};
use crate::modules::{ingest, navigation};
use clairmap_contracts::navigation::DocFacetsParams;
use clairmap_contracts::ontology::EntityCategory;
use std::sync::LazyLock;

pub(super) const GROUPS: &[Group] = &[];
pub(super) const FORMAT: ArgSpec = ArgSpec::option("format_group", "格式", "格式大类，可重复")
    .choices(&[
        "document",
        "spreadsheet",
        "config",
        "code",
        "log",
        "image",
        "archive",
        "email",
        "key_cert",
        "other",
        "note",
    ])
    .many();
pub(super) const DIR: ArgSpec = ArgSpec::option("dir", "目录", "只列该目录及子目录中的资料");
pub(super) const DIRECT: ArgSpec = ArgSpec::flag("dir_direct", "只列直接位于目录中的资料");
pub(super) static ENTITY_CATEGORY: LazyLock<ArgSpec> = LazyLock::new(|| {
    ArgSpec::option("entity_category", "大类", "按所含实体大类筛选，可重复")
        .choices(super::entity::type_choices(&EntityCategory::ALL))
        .many()
});
pub(super) const ENTITY_TYPE: ArgSpec =
    ArgSpec::option("entity_type", "类型", "按所含实体类型筛选，可重复")
        .choices(super::mention::ENTITY_TYPES)
        .many();
pub(super) const CATEGORY: ArgSpec =
    ArgSpec::option("category", "类别", "按生效类别筛选，可重复").many();
pub(super) const SENSITIVITY: ArgSpec =
    ArgSpec::option("sensitivity", "级别", "按生效敏感级别筛选，可重复")
        .choices(&["normal", "important", "core", "unjudged"])
        .many();
static ARGS: LazyLock<Vec<ArgSpec>> = LazyLock::new(|| {
    vec![
        PROJECT_ARG,
        FORMAT,
        DIR,
        DIRECT,
        *ENTITY_CATEGORY,
        ENTITY_TYPE,
        super::classify::TAG_ARG,
        CATEGORY,
        SENSITIVITY,
        ArgSpec::option("facet", "分面", "只计算指定分面，可重复")
            .choices(&[
                "format",
                "dir",
                "source",
                "batch",
                "entity",
                "tag",
                "status",
                "category",
                "sensitivity",
            ])
            .many(),
        ArgSpec::option("batch", "批次", "只列该批次的资料"),
        ArgSpec::option("kind", "种类", "文件或随手记").choices(&["file", "note"]),
        ArgSpec::option("status", "状态", "按解析状态筛选，可重复")
            .choices(&[
                "none",
                "pending",
                "parsed",
                "failed",
                "unsupported",
                "blocked",
                "held",
            ])
            .many(),
        ArgSpec::option("type", "扩展名", "按首次文件名扩展名筛选，可重复").many(),
        ArgSpec::option("source", "文字", "任一条还在用的出处的来源包含该文字"),
        ArgSpec::option("name", "文字", "首次文件名包含该文字"),
    ]
});

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::engine(
            "doc.facets",
            "统计符合资料筛选条件的各分面",
            |engine, mut params: DocFacetsParams| {
                if params.dir_direct && params.dir.is_none() {
                    return Err(CommandError::usage("--dir-direct 需要同时指定 --dir"));
                }
                if params
                    .dir
                    .as_deref()
                    .is_some_and(|id| !navigation::valid_directory(id))
                {
                    return Err(CommandError::usage("须给出 doc facets 返回的目录 ID"));
                }
                let target = search::read_target(engine, params.project.as_deref())?;
                let db = target.open_current(engine, search::upgrades_on_read(engine))?;
                let result = db
                    .read(|view| {
                        if let Some(batch) = &params.batch {
                            match ingest::resolve_navigation_batch(view, batch) {
                                Ok(batch) => params.batch = Some(batch),
                                Err(error) => return Ok(Err(super::ingest::ingest_error(error))),
                            }
                        }
                        Ok(navigation::facets(view, &params)
                            .map_err(|error| search::fixed_error(error.into())))
                    })
                    .map_err(search::fixed_error)??;
                Ok(Reply::ok(result))
            },
        )
        .scope(Scope::Project)
        .args(&ARGS)
        .examples(&[Example {
            note: "按配置格式筛选并查看目录和标签的计数",
            command: "clairmap doc facets --format-group config --facet dir --facet tag",
        }])
        .needs_state(),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::fs;

    fn run(engine: &crate::Engine, name: &str, input: Value) -> Value {
        let result = engine.run_command(name, input).unwrap();
        assert!(result.error.is_none());
        result.data
    }

    #[test]
    fn sch_004_doc_list_orders_import_time_ties_by_filename_before_paging() {
        use crate::modules::ingest::test_support::{seed_document_import_hlc, write_tx};
        use clairmap_contracts::common::Hlc;

        let env = crate::runtime::test_support::Env::new();
        let engine = env.engine();
        let files = ["f.txt", "C.txt", "a.txt", "e.txt", "d.txt", "b.txt"];
        let paths = files.map(|name| {
            let path = env.root().join(name);
            fs::write(&path, format!("测试样本·虚拟资料 {name}")).unwrap();
            path
        });
        run(&engine, "import", json!({"paths":paths,"until":"none"}));
        let documents = run(&engine, "doc.list", json!({}));
        let (_, session) = super::super::ingest::read_session(&engine, None).unwrap();
        write_tx(&session, |tx| {
            let wall_ms = tx.hlc().wall_ms;
            for row in documents["documents"].as_array().unwrap() {
                let id = row["document_id"].as_str().unwrap();
                let name = row["first_file_name"].as_str().unwrap();
                // 时间戳的计数器按输入顺序，文件名顺序与它不同。
                let counter = files.iter().position(|file| *file == name).unwrap() as u32;
                seed_document_import_hlc(tx, id, Hlc { wall_ms, counter })?;
                navigation::refresh(tx, id, false)?;
            }
            Ok::<(), crate::infra::db::SqlError>(())
        });

        for filter in [json!([]), json!(["document"])] {
            let list = |desc, limit, offset| {
                run(
                    &engine,
                    "doc.list",
                    json!({"format_group":filter,"desc":desc,"limit":limit,"offset":offset}),
                )
            };
            let names = |reply: Value| {
                reply["documents"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|row| row["first_file_name"].as_str().unwrap().to_owned())
                    .collect::<Vec<_>>()
            };
            let all = list(false, 10, 0);
            assert!(
                all["documents"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .all(|row| row["created_at"] == all["documents"][0]["created_at"])
            );
            assert_eq!(
                names(all),
                ["a.txt", "b.txt", "C.txt", "d.txt", "e.txt", "f.txt"]
            );
            assert_eq!(names(list(true, 2, 2)), ["d.txt", "C.txt"]);
        }
    }

    #[test]
    fn sch_004_facets_deduplicate_live_origins_and_exclude_their_own_filters() {
        let env = crate::runtime::test_support::Env::new();
        let engine = env.engine();
        let root = env.root().join("synthetic");
        fs::create_dir_all(root.join("leaf")).unwrap();
        fs::write(root.join("a.toml"), "synthetic_value = 1").unwrap();
        fs::write(root.join("leaf").join("b.toml"), "synthetic_value = 1").unwrap();
        fs::write(root.join("leaf").join("c.log"), "synthetic log").unwrap();
        let imported = run(
            &engine,
            "import",
            json!({"paths":[root],"recursive":true,"until":"none","source":"虚构来源"}),
        );
        let facets = run(
            &engine,
            "doc.facets",
            json!({"facet":["dir","source","format","batch"]}),
        );
        assert_eq!(facets["total"], 2);
        assert_eq!(facets["facets"][0]["values"][0]["count"], 2);
        assert_eq!(facets["facets"][1]["values"][0]["count"], 2);
        let root = facets["facets"][0]["values"][0]["value"].clone();
        let children = run(&engine, "doc.facets", json!({"facet":["dir"],"dir":root}));
        assert_eq!(children["facets"][0]["values"][0]["label"], "leaf");
        assert_eq!(children["facets"][0]["values"][0]["count"], 2);
        let direct = run(&engine, "doc.list", json!({"dir":root,"dir_direct":true}));
        assert_eq!(direct["page"]["total"], 1);
        let filtered = run(
            &engine,
            "doc.facets",
            json!({"format_group":["log"],"facet":["format","batch"]}),
        );
        assert_eq!(filtered["total"], 1);
        assert_eq!(filtered["facets"][0]["values"].as_array().unwrap().len(), 2);
        assert_eq!(
            filtered["facets"][1]["values"][0]["value"],
            imported["batch"]["batch_id"]
        );
        assert_eq!(filtered["facets"][1]["values"][0]["count"], 1);

        let direct = run(&engine, "doc.list", json!({"dir":root,"dir_direct":true}));
        let doc = &direct["documents"][0]["document_id"];
        run(
            &engine,
            "doc.classify",
            json!({"documents":[doc],"tag":["合成"]}),
        );
        let combined = run(
            &engine,
            "doc.facets",
            json!({"format_group":["log"],"tag":["合成"],"facet":["format","tag","batch"]}),
        );
        assert_eq!(combined["total"], 0);
        assert_eq!(combined["facets"][0]["values"][0]["value"], "config");
        assert_eq!(combined["facets"][0]["values"][0]["count"], 1);
        assert_eq!(combined["facets"][1]["values"], json!([]));
        assert_eq!(combined["facets"][2]["values"], json!([]));

        let page = run(
            &engine,
            "doc.list",
            json!({
                "format_group":["config","log"],"status":["pending"],"sort":"name","limit":1,"offset":1
            }),
        );
        assert_eq!(page["page"]["total"], 2);
        assert_eq!(page["documents"][0]["first_file_name"], "c.log");
        assert_eq!(page["documents"][0]["parse_status"], "pending");

        let deleted = run(&engine, "doc.delete", json!({"document":doc,"yes":true}));
        assert!(deleted.is_object());
        let live = run(
            &engine,
            "doc.facets",
            json!({"facet":["format","tag","dir"]}),
        );
        assert_eq!(live["total"], 1);
        assert_eq!(live["facets"][0]["values"][0]["value"], "log");
        assert_eq!(live["facets"][1]["values"], json!([]));
        assert_eq!(live["facets"][2]["values"][0]["count"], 1);
    }

    #[test]
    fn sch_004_facet_labels_share_classification_names_and_batch_time() {
        let env = crate::runtime::test_support::Env::new();
        let engine = env.engine();
        let paths = [0, 1, 2, 3].map(|index| {
            let path = env.root().join(format!("sample-{index}.txt"));
            fs::write(&path, format!("测试样本·虚拟资料 {index}")).unwrap();
            path
        });
        let imported = run(&engine, "import", json!({"paths":paths,"until":"none"}));
        let classes = run(&engine, "class.list", json!({}));
        for (item, level) in imported["items"]
            .as_array()
            .unwrap()
            .iter()
            .zip(classes["sensitivities"].as_array().unwrap())
        {
            run(
                &engine,
                "doc.classify",
                json!({"documents":[item["document_id"]],
                "category":"plans_designs", "sensitivity":level["id"]}),
            );
        }
        let facets = run(
            &engine,
            "doc.facets",
            json!({"facet":["category","sensitivity","batch"]}),
        );
        let label = |facet: usize, id: &Value| {
            facets["facets"][facet]["values"]
                .as_array()
                .unwrap()
                .iter()
                .find(|value| value["value"] == *id)
                .unwrap()["label"]
                .clone()
        };
        assert_eq!(label(0, &json!("uncategorized")), "未分类");
        let category = classes["categories"]
            .as_array()
            .unwrap()
            .iter()
            .find(|category| category["id"] == "plans_designs")
            .unwrap();
        assert_eq!(label(0, &category["id"]), category["name"]);
        assert_eq!(label(1, &json!("unjudged")), "未判断");
        for level in classes["sensitivities"].as_array().unwrap() {
            assert_eq!(label(1, &level["id"]), level["name"]);
        }
        let started = imported["batch"]["created_at"].as_str().unwrap();
        assert_eq!(
            label(2, &imported["batch"]["batch_id"]),
            format!("导入于 {started}")
        );
    }

    #[test]
    fn sch_004_entity_facets_use_live_extraction_and_union_category_with_type() {
        let env = crate::runtime::test_support::Env::new();
        let engine = env.engine();
        let text = "虚构资产记录：测试服务器 IP 为 10.4.2.170。";
        let note = run(&engine, "note.add", json!({"text":text,"no_parse":true}));
        let doc = note["document_id"].as_str().unwrap();
        let (_, session) = super::super::ingest::read_session(&engine, None).unwrap();
        session
            .db
            .write(
                crate::infra::db::OpSpec::new(
                    clairmap_contracts::audit::AuditAction::Parse,
                    session.via,
                ),
                |tx| {
                    crate::modules::parse::seed_current_text(
                        tx,
                        doc,
                        &[("paragraph", None, text, None)],
                    )
                },
            )
            .unwrap();
        run(&engine, "extract.run", json!({"all":true}));

        let matches = run(
            &engine,
            "doc.list",
            json!({"entity_category":["identity"],"entity_type":["ip"]}),
        );
        assert_eq!(matches["page"]["total"], 1);
        assert_eq!(matches["documents"][0]["document_id"], doc);
        let facets = run(&engine, "doc.facets", json!({"facet":["entity"]}));
        let groups = facets["facets"][0]["values"].as_array().unwrap();
        let network = groups
            .iter()
            .find(|group| group["value"] == "network")
            .unwrap();
        assert_eq!(network["count"], 1);
        assert!(
            network["types"]
                .as_array()
                .unwrap()
                .iter()
                .any(|kind| { kind["value"] == "ip" && kind["count"] == 1 })
        );
    }

    #[test]
    fn ing_017_classification_merges_human_rules_and_removable_tags() {
        let env = crate::runtime::test_support::Env::new();
        let engine = env.engine();
        let note = run(
            &engine,
            "note.add",
            json!({"text":"测试样本·虚拟资料","category":"plans_designs","tag":["合成"],"no_parse":true}),
        );
        let doc = note["document_id"].clone();
        let detail = run(&engine, "doc.show", json!({"document":doc}));
        assert_eq!(detail["document"]["category"]["value"], "plans_designs");
        assert_eq!(detail["document"]["tags"][0]["source"], "human");
        let changed = run(
            &engine,
            "doc.classify",
            json!({"documents":[doc],"sensitivity":"core","untag":["合成"]}),
        );
        assert_eq!(changed["tags_removed"], 1);
        assert_eq!(changed["sensitivity_changed"], 1);
        let (_, session) = super::super::ingest::read_session(&engine, None).unwrap();
        session
            .db
            .write(
                crate::infra::db::OpSpec::new(
                    clairmap_contracts::audit::AuditAction::Extract,
                    session.via,
                ),
                |tx| navigation::refresh(tx, doc.as_str().unwrap(), true),
            )
            .unwrap();
        let protected = run(&engine, "doc.show", json!({"document":doc}));
        assert_eq!(protected["document"]["category"]["value"], "plans_designs");
        assert_eq!(protected["document"]["sensitivity"]["value"], "core");
        let _ = run(
            &engine,
            "doc.classify",
            json!({"documents":[doc],"clear_category":true,"clear_sensitivity":true}),
        );
        let inherited = run(&engine, "doc.show", json!({"document":doc}));
        assert_eq!(
            inherited["document"]["category"]["value"],
            "interviews_notes"
        );
        assert_eq!(inherited["document"]["category"]["source"], "rule");
        let labels = [
            "审计样本一",
            "审计样本二",
            "审计样本三",
            "审计样本四",
            "审计样本五",
        ];
        run(
            &engine,
            "doc.classify",
            json!({"documents":[doc], "tag":labels}),
        );
        let audit = run(&engine, "log.query", json!({"action":["doc_classify"]}));
        let detail = &audit["events"][0]["detail"];
        assert_eq!(detail["tag_ids"].as_array().unwrap().len(), labels.len());
        assert!(!audit.to_string().contains("审计样本"));
    }
}
