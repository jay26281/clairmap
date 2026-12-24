//! 关系只读命令，使用与实体相同的快照、输入验证和游标认证。

use std::sync::LazyLock;

use clairmap_contracts::ontology::{EntityCategory, RelationType};
use clairmap_contracts::relation::*;
use serde_json::json;

use super::entity::{
    CATEGORY, CURSOR, DOC, LIMIT, RETIRED, ReadCommand, STATE, check_id, page_limit, read_detail,
    read_for_entities, selected_types, type_choices, type_scope,
};
use super::{ArgSpec, CommandError, CommandSpec, Example, Group, PROJECT_ARG, Reply, Scope};
use crate::Engine;
use crate::modules::{
    graph::{self, RelationFilter},
    resolve::EvidenceFilter,
};

pub(super) const GROUPS: &[Group] = &[Group {
    name: "relation",
    summary: "查看项目关系及其证据",
}];

static LIST_ARGS: LazyLock<Vec<ArgSpec>> = LazyLock::new(|| {
    vec![
        PROJECT_ARG,
        ArgSpec::option("type", "关系类型", "按本体关系类型筛选，可重复")
            .many()
            .choices(type_choices(&RelationType::ALL)),
        CATEGORY.choices(type_choices(&EntityCategory::ALL)),
        ArgSpec::option("entity", "实体 ID", "只看任一端为此实体的关系"),
        DOC,
        STATE,
        ArgSpec::option("basis", "关系依据", "按单份资料的证据或跨文件推断筛选")
            .choices(&["local", "cross_document"]),
        RETIRED,
        LIMIT,
        CURSOR,
    ]
});

const SHOW_ARGS: &[ArgSpec] = &[
    ArgSpec::positional("id", "关系 ID", "完整的关系 ID").required(),
    PROJECT_ARG,
    LIMIT,
    CURSOR,
];

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::engine("relation.list", "列出项目的关系", list)
            .mcp("get_relations")
            .scope(Scope::Project)
            .needs_state()
            .args(&LIST_ARGS)
            .sample(|_, _| json!({}))
            .qa_view(super::qa_tools::RELATION_LIST)
            .examples(&[Example {
                note: "查看实体任一端的关系",
                command: "clairmap relation list --entity ent_0123456789abcdef0123456789abcdef",
            }]),
        CommandSpec::engine("relation.show", "查看关系、端点和证据", show)
            .scope(Scope::Project)
            .needs_state()
            .args(SHOW_ARGS)
            .sample(|_, _| json!({"id":"rel_0123456789abcdef0123456789abcdef"}))
            .qa_view(super::qa_tools::RELATION_SHOW)
            .examples(&[Example {
                note: "按完整关系 ID 查看证据",
                command: "clairmap relation show rel_0123456789abcdef0123456789abcdef",
            }]),
    ]
}

fn list(engine: &Engine, p: RelationListParams) -> Result<Reply<RelationList>, CommandError> {
    if let Some(id) = p.entity.as_deref() {
        check_id(id, "ent_")?;
    }
    let limit = page_limit(p.limit)?;
    let types = selected_types(p.relation_type, &RelationType::ALL);
    let mut scope = json!({"view":"aggregate_v1","type":type_scope(&types),"state":p.state,"include_retired":p.include_retired,"entity":p.entity});
    if let Some(category) = p.category {
        scope["category"] = json!(category);
    }
    if let Some(basis) = p.basis {
        scope["basis"] = json!(basis);
    }
    let request = ReadCommand {
        name: "relation.list",
        list: true,
        project: p.project.as_deref(),
        cursor: p.cursor.as_deref(),
        scope,
    };
    read_for_entities(
        engine,
        request,
        p.doc.as_deref(),
        p.entity.as_slice(),
        |snap, docs, start| {
            let filter = RelationFilter {
                types: &types,
                category: p.category,
                basis: p.basis,
                state: p.state,
                include_retired: p.include_retired,
                entity: p.entity.as_deref(),
                evidence: EvidenceFilter {
                    documents: docs,
                    ..Default::default()
                },
                ..Default::default()
            };
            let page = if !docs.is_empty() {
                graph::relations_for_documents(snap, &filter, start, limit)?
            } else if filter.entity.is_some() {
                graph::incident_relations(snap, &filter, start, limit)?
            } else {
                graph::relation_page(snap, &filter, start, limit)?
            };
            Ok((
                Some(RelationList {
                    items: page.items,
                    skipped_entity_ids: snap.skipped_entities(),
                    next_cursor: None,
                    projection: snap.projection(),
                }),
                page.next,
            ))
        },
    )
    .map(|(mut output, cursor, _)| {
        output.next_cursor = cursor;
        Reply::ok(output)
    })
}

fn show(engine: &Engine, p: RelationShowParams) -> Result<Reply<RelationShow>, CommandError> {
    check_id(&p.id, "rel_")?;
    let limit = page_limit(p.limit)?;
    let request = ReadCommand {
        name: "relation.show",
        list: false,
        project: p.project.as_deref(),
        cursor: p.cursor.as_deref(),
        scope: json!({"view":"aggregate_v1","id":p.id}),
    };
    read_detail(
        engine,
        request,
        &[],
        |snap, start| graph::relation_detail(snap, &p.id, start, limit),
        |output, cursor| output.next_cursor = cursor,
    )
}
