//! 资料分类命令。

use clairmap_contracts::{
    audit::AuditAction,
    classify::{ClassListParams, DocClassifyParams, DocClassifyResult, KeptGroup, KeptSource},
};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

use super::{
    ArgSpec, CommandError, CommandSpec, Effect, Example, Group, PROJECT_ARG, Reply, Scope, ingest,
    search,
};
use crate::Engine;
use crate::infra::db::{AuditDetail, OpSpec, SqlError, enum_text};
use crate::modules::ingest::kept_category as ingest_kept;
use crate::modules::{classify, navigation};

pub(super) const GROUPS: &[Group] = &[Group {
    name: "class",
    summary: "资料分类与敏感级别",
}];
pub(super) const CATEGORY_ARG: ArgSpec =
    ArgSpec::option("category", "类别", "人工设定类别，取值见 class list");
pub(super) const TAG_ARG: ArgSpec = ArgSpec::option("tag", "标签", "附加人工标签，可重复").many();
const ARGS: &[ArgSpec] = &[
    PROJECT_ARG,
    ArgSpec::positional("documents", "资料", "资料 ID 或前缀，可多个").many(),
    ArgSpec::option("batch", "批次", "整批分类，含容器子件"),
    CATEGORY_ARG,
    ArgSpec::flag("clear_category", "清除人工类别"),
    ArgSpec::option("sensitivity", "级别", "人工设定敏感级别").choices(&[
        "normal",
        "important",
        "core",
    ]),
    ArgSpec::flag("clear_sensitivity", "清除人工敏感级别"),
    TAG_ARG,
    ArgSpec::option("untag", "标签", "移除人工标签，可重复").many(),
    ArgSpec::option(
        "only_kept",
        "来源",
        "只改 --batch 里没改的那几份：导入时指定了类别、它们保留了原来的；manual 是手动归的，import 是以前导入时指定的。不带 --apply 只预告",
    )
    .choices(&["manual", "import"]),
    ArgSpec::flag("apply", "与 --only-kept 同用：真的改"),
];

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::engine(
            "class.list",
            "列出内置类别与敏感级别",
            |engine, params: ClassListParams| {
                search::read_target(engine, params.project.as_deref())?;
                Ok(Reply::ok(classify::list()))
            },
        )
        .args(&[PROJECT_ARG])
        .examples(&[Example {
            note: "查询内置类别和敏感级别",
            command: "clairmap class list",
        }])
        .scope(Scope::Project)
        .needs_state(),
        CommandSpec::engine(
            "doc.classify",
            "人工设置一份或多份资料的分类",
            |engine, params| apply(engine, params).map(Reply::ok),
        )
        .scope(Scope::Project)
        .args(ARGS)
        .examples(&[Example {
            note: "为一份资料设置类别并添加标签",
            command: "clairmap doc classify doc_0123456789abcdef0123456789abcdef --category config_code --tag 测试资料",
        }, Example {
            note: "先看这一批里手动归过、导入时没改的有几份；确认后加 --apply",
            command: "clairmap doc classify --batch @last --only-kept manual --category config_code",
        }])
        .effect(Effect::Write)
        .needs_state()
        .audit(&[AuditAction::DocClassify])
        .sample(|engine, scratch| {
            let doc = ingest::sample_doc(engine, scratch);
            json!({"documents":[doc["document"]], "category":"network_assets"})
        }),
    ]
}

fn apply(
    engine: &Engine,
    mut params: DocClassifyParams,
) -> Result<DocClassifyResult, CommandError> {
    if params.documents.is_empty() == params.batch.is_none() || params.documents.len() > 10_000 {
        return Err(CommandError::usage(
            "请选择文档或 --batch，文档最多 10000 份",
        ));
    }
    if params.only_kept.is_some()
        && (params.batch.is_none()
            || params.category.is_none()
            || params.sensitivity.is_some()
            || params.clear_sensitivity
            || !params.tag.is_empty()
            || !params.untag.is_empty())
    {
        return Err(CommandError::usage(
            "--only-kept 与 --batch、--category 同用，不能同时改别的",
        ));
    }
    if params.apply && params.only_kept.is_none() {
        return Err(CommandError::usage("--apply 只与 --only-kept 同用"));
    }
    if (params.clear_category && params.category.is_some())
        || (params.clear_sensitivity && params.sensitivity.is_some())
        || (params.category.is_none()
            && !params.clear_category
            && params.sensitivity.is_none()
            && !params.clear_sensitivity
            && params.tag.is_empty()
            && params.untag.is_empty())
    {
        return Err(CommandError::usage(
            "至少改一项，且同一维度不能同时设值与清除",
        ));
    }
    params.tag =
        classify::validate(params.category.as_deref(), &params.tag).map_err(CommandError::usage)?;
    params.untag = classify::validate(None, &params.untag).map_err(CommandError::usage)?;
    if params.tag.iter().any(|tag| params.untag.contains(tag)) {
        return Err(CommandError::usage("不能同时添加与移除同一个标签"));
    }
    let (_, session) =
        ingest::write_session(engine, params.project.as_deref(), AuditAction::DocClassify)?;
    let mut kept = Vec::new();
    let mut kept_in = None;
    let docs = session
        .db
        .read(|view| {
            let result = if let Some(batch) = &params.batch {
                crate::modules::ingest::resolve_navigation_batch(view, batch).and_then(|batch| {
                    let Some(source) = params.only_kept else {
                        return crate::modules::ingest::classification_documents(view, &batch)
                            .map_err(Into::into);
                    };
                    kept = ingest_kept::kept(view, &batch, source)?;
                    kept_in = Some((batch, source));
                    Ok(Vec::new())
                })
            } else {
                params
                    .documents
                    .iter()
                    .map(|doc| crate::modules::ingest::search_resolve_document(view, doc))
                    .collect()
            };
            Ok(result.map(|docs: Vec<String>| docs.into_iter().collect::<BTreeSet<_>>()))
        })
        .map_err(search::fixed_error)?
        .map_err(ingest::ingest_error)?;
    if let Some(source) = params.only_kept.filter(|_| !params.apply) {
        return Ok(preview(source, &kept));
    }
    let basis = enum_text(&session.via).unwrap_or_default();
    let ids = crate::infra::ids::HmacIds::new(session.keys.id_key());
    session
        .db
        .write(
            OpSpec::new(AuditAction::DocClassify, session.via).target(&session.id),
            |tx| {
                let mut result = DocClassifyResult {
                    documents: 0,
                    category_changed: 0,
                    sensitivity_changed: 0,
                    tags_added: 0,
                    tags_removed: 0,
                    preview: None,
                };
                // 名单和改在同一个写事务里：刚被别处改过的不算没改，不去盖它。
                let kept: BTreeSet<String> = match &kept_in {
                    Some((batch, source)) => ingest_kept::kept(&tx.query_view(), batch, *source)?
                        .into_iter()
                        .map(|row| row.document)
                        .collect(),
                    None => BTreeSet::new(),
                };
                let mut changes = classify::Changes::default();
                let mut old_categories = BTreeSet::new();
                let mut old_levels = BTreeSet::new();
                let mut new_categories = BTreeSet::new();
                let mut new_levels = BTreeSet::new();
                for doc in docs.iter().chain(&kept) {
                    if !crate::modules::ingest::search_document(&tx.query_view(), doc)? {
                        continue;
                    }
                    let old = classify::values(&tx.query_view(), doc, Vec::new())?;
                    let changed = classify::apply(tx, doc, &params, &basis)?;
                    result.documents += 1;
                    result.category_changed += u64::from(changed.category);
                    result.sensitivity_changed += u64::from(changed.sensitivity);
                    result.tags_added += u64::from(changed.added);
                    result.tags_removed += u64::from(changed.removed);
                    if changed.category {
                        old_categories.insert(old.category.map_or("unset".into(), |v| v.value));
                    }
                    if changed.sensitivity {
                        old_levels.insert(old.sensitivity.map_or("unset".into(), |v| v.value));
                    }
                    if changed.category || changed.sensitivity {
                        let new = classify::values(&tx.query_view(), doc, Vec::new())?;
                        if changed.category {
                            new_categories.insert(new.category.map_or("unset".into(), |v| v.value));
                        }
                        if changed.sensitivity {
                            new_levels.insert(new.sensitivity.map_or("unset".into(), |v| v.value));
                        }
                    }
                    changes.category |= changed.category;
                    changes.sensitivity |= changed.sensitivity;
                    changes.added |= changed.added;
                    changes.removed |= changed.removed;
                    changes.tags.extend(changed.tags);
                    if changed.category || changed.sensitivity || changed.added || changed.removed {
                        navigation::refresh(tx, doc, false)?;
                    }
                }
                let code = |values: &BTreeSet<String>| {
                    if values.len() == 1 {
                        values.first().cloned().unwrap_or_default()
                    } else {
                        "mixed".into()
                    }
                };
                let mut detail = AuditDetail::new()
                    .count("documents", result.documents)
                    .merge(classify::audit(None, None, &changes, &ids)?);
                if changes.category {
                    detail = detail
                        .id("old_category", &code(&old_categories))
                        .id("new_category", &code(&new_categories));
                }
                if changes.sensitivity {
                    detail = detail
                        .id("old_sensitivity", &code(&old_levels))
                        .id("new_sensitivity", &code(&new_levels));
                }
                tx.set_detail(detail);
                Ok::<_, SqlError>(result)
            },
        )
        .map_err(|error| search::fixed_error(error.into()))
}

/// 会改哪些、现在是什么类别；什么都不改。
fn preview(source: KeptSource, kept: &[ingest_kept::Kept]) -> DocClassifyResult {
    let mut groups: BTreeMap<&str, u64> = BTreeMap::new();
    for row in kept {
        *groups.entry(&row.kept.category).or_default() += 1;
    }
    DocClassifyResult {
        documents: kept.len() as u64,
        category_changed: 0,
        sensitivity_changed: 0,
        tags_added: 0,
        tags_removed: 0,
        preview: Some(
            groups
                .into_iter()
                .map(|(category, count)| KeptGroup {
                    category: category.to_owned(),
                    source,
                    count,
                })
                .collect(),
        ),
    }
}
