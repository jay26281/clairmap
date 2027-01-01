//! 实体查询与人工决定。关系命令共用项目定位、游标认证及错误映射。

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{
    Arc, LazyLock,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use clairmap_contracts::{
    audit::{AuditAction, Via},
    cli::{CommandAdvice, ErrorCode},
    entity::*,
    graph::TypeFilter,
    ontology::{EntityCategory, EntityType},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{
    ArgSpec, CommandError, CommandSpec, Effect, Example, Group, PROJECT_ARG, Reply, Scope,
};
use crate::Engine;
use crate::infra::crypto::keystore::{
    ClientIdentity, KeyError, MasterKey, Secret32, load_client, open_project_keys,
};
use crate::infra::db::{DbError, DbKind, ReadOnlyDb, SqlError, SqlErrorKind};
use crate::infra::ids::{HmacIds, is_uuid_v7};
use crate::modules::{
    self, audit, graph,
    graph::{EntityDecisionError, EntityIntent},
    ingest, project,
    resolve::Recovery,
    resolve::{self, EntityFilter, EntityRanking, EvidenceFilter, Position, ReadError, Snapshot},
};
use crate::paths::Locations;

pub(super) const GROUPS: &[Group] = &[Group {
    name: "entity",
    summary: "查看实体、证据和统计，记录人工决定",
}];

pub(super) const DOC: ArgSpec = ArgSpec::option("doc", "文档 ID", "只看此文档提供证据的条目");
pub(super) const CATEGORY: ArgSpec = ArgSpec::option("category", "实体大类", "按本体实体大类筛选");
pub(super) const STATE: ArgSpec = ArgSpec::option("state", "状态", "按状态筛选（默认候选和确认）")
    .choices(&["candidate", "confirmed", "rejected"]);
pub(super) const RETIRED: ArgSpec = ArgSpec::flag("include_retired", "也列出历史条目");
pub(super) const LIMIT: ArgSpec =
    ArgSpec::option("limit", "条数", "最多返回的条数（缺省 50，上限 1000）").integer();
pub(super) const CURSOR: ArgSpec = ArgSpec::option("cursor", "游标", "从上一页的游标继续");

/// 从已注册的本体枚举生成选项。只在构建注册表时保存一份静态副本，不接受用户输入。
pub(super) fn type_choices<T: Serialize>(values: &[T]) -> &'static [&'static str] {
    values
        .iter()
        .map(|value| {
            let code = crate::infra::db::enum_text(value).expect("本体类型的线格式是字符串");
            &*Box::leak(code.into_boxed_str())
        })
        .collect::<Vec<_>>()
        .leak()
}

pub(super) fn selected_types<T: Copy + PartialEq>(
    filter: Option<TypeFilter<T>>,
    all: &[T],
) -> Vec<T> {
    let selected = filter.map(TypeFilter::into_types).unwrap_or_default();
    all.iter()
        .copied()
        .filter(|ty| selected.contains(ty))
        .collect()
}

pub(super) fn type_scope<T: Serialize>(types: &[T]) -> Value {
    match types {
        [] => Value::Null,
        [ty] => json!(ty),
        _ => json!(types),
    }
}

static LIST_ARGS: LazyLock<Vec<ArgSpec>> = LazyLock::new(|| {
    vec![
        PROJECT_ARG,
        ArgSpec::option("type", "实体类型", "按本体实体类型筛选，可重复")
            .many()
            .choices(type_choices(&EntityType::ALL)),
        CATEGORY.choices(type_choices(&EntityCategory::ALL)),
        DOC,
        ArgSpec::flag("descendants", "同时纳入文档的全部子件，与 --doc 一起使用"),
        ArgSpec::option(
            "query",
            "值片段",
            "搜索显示值或规范值，按大小写和全半角折叠",
        ),
        ArgSpec::option("sort", "次序", "按证据数、显示值、置信度或连接数排序")
            .choices(type_choices(&EntitySort::ALL)),
        ArgSpec::flag("include_related", "附上凭据关联的主机与账号摘要"),
        STATE,
        ArgSpec::option("band", "置信度档位", "按最终实体置信度档位筛选")
            .choices(&["high", "medium", "low"]),
        RETIRED,
        LIMIT,
        CURSOR,
    ]
});

const SHOW_ARGS: &[ArgSpec] = &[
    ArgSpec::positional("id", "实体 ID", "完整的实体 ID").required(),
    PROJECT_ARG,
    LIMIT,
    CURSOR,
];

const DECISION_ENTITY: ArgSpec = ArgSpec::positional("id", "实体 ID", "完整的实体 ID").required();
const DECISION_MENTION: ArgSpec =
    ArgSpec::positional("mention", "提及 ID", "完整的来源提及 ID").required();
const DECISION_OPERATION: ArgSpec =
    ArgSpec::option("operation", "选择操作 ID", "指定已有的选择操作以定位竞争槽");
pub(super) const CURRENT: ArgSpec =
    ArgSpec::flag("current", "拆分去向存疑时，确认按编号当前指向的一方执行");
const PAIR_ARGS: &[ArgSpec] = &[
    ArgSpec::positional("a", "实体 A", "第一个完整实体 ID").required(),
    ArgSpec::positional("b", "实体 B", "第二个完整实体 ID").required(),
    PROJECT_ARG,
    CURRENT,
];
const TARGET_ARGS: &[ArgSpec] = &[DECISION_ENTITY, PROJECT_ARG, CURRENT];

const SPLIT_ARGS: &[ArgSpec] = &[
    DECISION_ENTITY,
    ArgSpec::option("mention", "提及 ID", "移入新分区的提及，至少指定一个")
        .many()
        .required(),
    PROJECT_ARG,
    CURRENT,
];
const ALIAS_REMOVE_ARGS: &[ArgSpec] = &[
    DECISION_ENTITY,
    ArgSpec::positional("alias", "别名 ID", "完整的别名 ID").required(),
    PROJECT_ARG,
    CURRENT,
];
const SELECT_ARGS: &[ArgSpec] = &[
    DECISION_MENTION,
    ArgSpec::flag("clear", "清除选择，可用已退役提及定位"),
    DECISION_OPERATION,
    PROJECT_ARG,
];

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::engine("entity.list", "列出项目的活实体。问答中查询值是否复用或在哪些资料出现，先按大类或类型查实体和资料数，再用 entity_show 取各份资料的引用", list)
            .mcp("get_entities")
            .scope(Scope::Project)
            .needs_state()
            .args(&LIST_ARGS)
            .qa_view(super::qa_tools::ENTITY_LIST)
            .sample(|_, _| json!({}))
            .examples(&[Example {
                note: "查看当前项目的服务实体",
                command: "clairmap entity list --type service",
            }]),
        CommandSpec::engine("entity.stats", "按大类与类型统计本页已核实的活跃实体", stats)
            .scope(Scope::Project)
            .needs_state()
            .args(&[PROJECT_ARG, LIMIT, CURSOR])
            .sample(|_, _| json!({}))
            .examples(&[Example {
                note: "查看当前项目的实体统计首页",
                command: "clairmap entity stats --limit 50",
            }]),
        CommandSpec::engine("entity.show", "查看实体详情、证据、别名和基础成员", show)
            .scope(Scope::Project)
            .needs_state()
            .args(SHOW_ARGS)
            .sample(|_, _| json!({"id":"ent_0123456789abcdef0123456789abcdef"}))
            .qa_view(super::qa_tools::ENTITY_SHOW)
            .examples(&[Example {
                note: "按完整实体 ID 查看证据",
                command: "clairmap entity show ent_0123456789abcdef0123456789abcdef",
            }]),
        decision_command(
            "entity.create",
            "用候选提及登记有证软实体",
            &[DECISION_MENTION, PROJECT_ARG],
            |p: EntityCreateParams| (p.project, false, EntityIntent::Create { mention: p.mention }),
        )
        .sample(|engine, scratch| decision_sample(engine, scratch, "create"))
        .examples(&[Example {
            note: "从胜出的无强锚点软提及登记实体",
            command: "clairmap entity create men_0123456789abcdef0123456789abcdef",
        }]),
        decision_command("entity.merge", "合并两个同类型实体的等价类", PAIR_ARGS, |p: EntityPairParams| {
            (p.project, p.current, EntityIntent::Merge { a: p.a, b: p.b })
        })
        .sample(|engine, scratch| decision_sample(engine, scratch, "merge"))
        .examples(&[Example {
            note: "人工合并两个实体",
            command: "clairmap entity merge ent_0123456789abcdef0123456789abcdef ent_abcdef0123456789abcdef0123456789",
        }]),
        decision_command(
            "entity.split",
            "将指定提及的证据移入新的实体分区",
            SPLIT_ARGS,
            |p: EntitySplitParams| (p.project, p.current, EntityIntent::Split { id: p.id, mentions: p.mention }),
        )
        .sample(|engine, scratch| decision_sample(engine, scratch, "split"))
        .examples(&[Example {
            note: "拆出指定提及；重复 --mention 可指定多个提及",
            command: "clairmap entity split ent_0123456789abcdef0123456789abcdef --mention men_0123456789abcdef0123456789abcdef",
        }]),
        decision_command(
            "entity.cannot-link",
            "记录两个不同等价类不得自动合并",
            PAIR_ARGS,
            |p: EntityPairParams| (p.project, p.current, EntityIntent::CannotLink { a: p.a, b: p.b }),
        )
        .sample(|engine, scratch| decision_sample(engine, scratch, "cannot-link"))
        .examples(&[Example {
            note: "留下阻止自动合并的决定",
            command: "clairmap entity cannot-link ent_0123456789abcdef0123456789abcdef ent_abcdef0123456789abcdef0123456789",
        }]),
        decision_command("entity.confirm", "确认实体", TARGET_ARGS, |p: EntityTargetParams| {
            (p.project, p.current, EntityIntent::Confirm { id: p.id })
        })
        .sample(|engine, scratch| decision_sample(engine, scratch, "confirm"))
        .examples(&[Example {
            note: "确认指定实体",
            command: "clairmap entity confirm ent_0123456789abcdef0123456789abcdef",
        }]),
        decision_command("entity.reject", "驳回实体，保留证据和历史", TARGET_ARGS, |p: EntityTargetParams| {
            (p.project, p.current, EntityIntent::Reject { id: p.id })
        })
        .sample(|engine, scratch| decision_sample(engine, scratch, "reject"))
        .examples(&[Example {
            note: "驳回指定实体",
            command: "clairmap entity reject ent_0123456789abcdef0123456789abcdef",
        }]),
        decision_command(
            "entity.alias-add",
            "用来源提及为实体添加名称别名",
            &[DECISION_ENTITY, DECISION_MENTION, PROJECT_ARG, CURRENT],
            |p: EntityAliasAddParams| (p.project, p.current, EntityIntent::AliasAdd { id: p.id, mention: p.mention }),
        )
        .sample(|engine, scratch| decision_sample(engine, scratch, "alias-add"))
        .examples(&[Example {
            note: "添加有出处的别名，不手填名称",
            command: "clairmap entity alias-add ent_0123456789abcdef0123456789abcdef men_0123456789abcdef0123456789abcdef",
        }]),
        decision_command(
            "entity.alias-remove",
            "停用指定别名，保留其来源",
            ALIAS_REMOVE_ARGS,
            |p: EntityAliasRemoveParams| (p.project, p.current, EntityIntent::AliasRemove { id: p.id, alias: p.alias }),
        )
        .sample(|engine, scratch| decision_sample(engine, scratch, "alias-remove"))
        .examples(&[Example {
            note: "按别名 ID 停用别名",
            command: "clairmap entity alias-remove ent_0123456789abcdef0123456789abcdef als_0123456789abcdef0123456789abcdef",
        }]),
        decision_command(
            "entity.select-mention",
            "锁定提及解释或清除已有选择",
            SELECT_ARGS,
            |p: EntitySelectMentionParams| {
                (p.project, false, EntityIntent::SelectMention { mention: p.mention, clear: p.clear, operation: p.operation })
            },
        )
        .sample(|engine, scratch| decision_sample(engine, scratch, "select-mention"))
        .examples(&[
            Example {
                note: "锁定当前提及的解释，不等同于确认实体",
                command: "clairmap entity select-mention men_0123456789abcdef0123456789abcdef",
            },
            Example {
                note: "按操作 ID 精确清除已有选择",
                command: "clairmap entity select-mention men_0123456789abcdef0123456789abcdef --clear --operation 019ab632-4600-7000-8000-000000000002",
            },
        ]),
        CommandSpec::engine("entity.selection", "查看提及位置的选择状态", selection)
            .scope(Scope::Project)
            .needs_state()
            .args(&[DECISION_MENTION, DECISION_OPERATION, PROJECT_ARG])
            .sample(|engine, scratch| decision_sample(engine, scratch, "selection"))
            .examples(&[Example {
                note: "查看提及位置的选择状态，只显示标识与状态",
                command: "clairmap entity selection men_0123456789abcdef0123456789abcdef",
            }]),
    ]
}

fn decision_command<P: DeserializeOwned + 'static>(
    name: &'static str,
    summary: &'static str,
    args: &'static [ArgSpec],
    intent: impl Fn(P) -> (Option<String>, bool, EntityIntent) + Send + Sync + 'static,
) -> CommandSpec {
    CommandSpec::engine(name, summary, move |engine, params| {
        let (project, current, intent) = intent(params);
        decide(engine, project.as_deref(), intent, current)
    })
    .scope(Scope::Project)
    .effect(Effect::Write)
    .needs_state()
    .args(args)
    .audit(&[AuditAction::EntityDecision])
}

fn decision_sample(_engine: &Engine, _scratch: &Path, _operation: &str) -> Value {
    #[cfg(any(test, feature = "test-support"))]
    {
        graph::sample_graph_command(_engine, _operation)
    }
    #[cfg(not(any(test, feature = "test-support")))]
    {
        Value::Null // 生产构建不保留或调用示例函数。
    }
}

fn list(engine: &Engine, p: EntityListParams) -> Result<Reply<EntityList>, CommandError> {
    let limit = page_limit(p.limit)?;
    if p.descendants && p.doc.is_none() {
        return Err(CommandError::usage("子件汇总需要指定文档"));
    }
    if p.query
        .as_ref()
        .is_some_and(|q| q.trim().is_empty() || q.len() > 1024 || q.contains('\0'))
    {
        return Err(CommandError::usage(
            "值搜索需要非空且不超过 1024 字节的查询",
        ));
    }
    let query = p.query.as_deref().map(resolve::fold_entity_query);
    let selected = selected_types(p.entity_type, &EntityType::ALL);
    let mut scope =
        json!({"type":type_scope(&selected), "state":p.state, "include_retired":p.include_retired});
    if let Some(band) = p.band {
        scope["band"] = json!(band);
    }
    if let Some(query) = &query {
        scope["query"] = json!(query);
    }
    if let Some(sort) = p.sort {
        scope["sort"] = json!(sort);
    }
    if p.descendants {
        scope["descendants"] = json!(true);
    }
    if p.include_related {
        scope["include_related"] = json!(true);
    }
    let types = if let Some(category) = p.category {
        scope["category"] = json!(category);
        EntityType::ALL
            .into_iter()
            .filter(|ty| {
                ty.category() == category && (selected.is_empty() || selected.contains(ty))
            })
            .collect::<Vec<_>>()
    } else {
        selected
    };
    let request = ReadCommand {
        name: "entity.list",
        list: true,
        project: p.project.as_deref(),
        cursor: p.cursor.as_deref(),
        scope,
    };
    let mut order_may_differ = false;
    read_with_documents(
        engine,
        request,
        p.doc.as_deref(),
        p.descendants,
        |snap, root, docs, start| {
            let filter = EntityFilter {
                types: &types,
                state: p.state,
                band: p.band,
                include_retired: p.include_retired,
                evidence: EvidenceFilter {
                    documents: docs,
                    document_tree: p.descendants,
                    root_document: root.filter(|_| p.descendants),
                    ..Default::default()
                },
                ..Default::default()
            };
            let enrich =
                |item: &mut EntitySummary| graph::enrich_entity_list(snap, item, p.include_related);
            let page = if p.category.is_some() && types.is_empty() {
                resolve::Page {
                    items: Vec::new(),
                    next: None,
                }
            } else if query.is_some() || p.sort.is_some() {
                let ranking = EntityRanking {
                    query: query.as_deref(),
                    sort: p.sort,
                };
                let (page, approximate) = resolve::ranked_entity_page(
                    snap,
                    &filter,
                    ranking,
                    start,
                    limit,
                    p.include_related,
                )?;
                order_may_differ = approximate;
                page
            } else {
                let batch_degrees =
                    p.category.is_some() && limit > 32 && !p.include_related && !p.include_retired;
                resolve::entity_page_with(snap, &filter, start, limit, batch_degrees, enrich)?
            };
            let document_count = p.descendants.then(|| {
                page.items
                    .iter()
                    .filter(|item| item.in_document == Some(true))
                    .count() as u64
            });
            Ok((
                Some(EntityList {
                    descendants_only_count: document_count
                        .map(|count| page.items.len() as u64 - count),
                    document_count,
                    items: page.items,
                    next_cursor: None,
                    projection: snap.projection(),
                }),
                page.next,
            ))
        },
    )
    .map(|(mut output, cursor, _)| {
        output.next_cursor = cursor;
        if order_may_differ {
            engine.push_advice(CommandAdvice::new(
                "graph.degree_order_pending",
                "图谱还在整理，次序可能有出入。",
            ));
        }
        Reply::ok(output)
    })
}

fn stats(engine: &Engine, p: EntityStatsParams) -> Result<Reply<EntityStats>, CommandError> {
    let limit = page_limit(p.limit)?;
    let request = ReadCommand {
        name: "entity.stats",
        list: true,
        project: p.project.as_deref(),
        cursor: p.cursor.as_deref(),
        scope: json!({}),
    };
    read(engine, request, None, |snap, _, start| {
        let page =
            resolve::entity_stats_page(snap, start, limit, &EvidenceFilter::default(), None)?;
        let page_count = page.items.len() as u64;
        let (by_type, by_category) = entity_counts(page.items);
        Ok((
            Some(EntityStats {
                page_count,
                by_type,
                by_category,
                next_cursor: None,
                projection: snap.projection(),
            }),
            page.next,
        ))
    })
    .map(|(mut output, cursor, _)| {
        output.next_cursor = cursor;
        Reply::ok(output)
    })
}

pub(super) fn entity_counts(
    items: Vec<EntityType>,
) -> (Vec<EntityTypeCount>, Vec<EntityCategoryCount>) {
    let mut types = BTreeMap::<_, u64>::new();
    let mut categories = BTreeMap::<_, u64>::new();
    for entity_type in items {
        *types.entry(entity_type).or_default() += 1;
        *categories.entry(entity_type.category()).or_default() += 1;
    }
    let by_type = EntityType::ALL
        .into_iter()
        .filter_map(|entity_type| {
            let count = *types.get(&entity_type)?;
            Some(EntityTypeCount { entity_type, count })
        })
        .collect();
    let by_category = EntityCategory::ALL
        .into_iter()
        .filter_map(|category| {
            let count = *categories.get(&category)?;
            Some(EntityCategoryCount { category, count })
        })
        .collect();
    (by_type, by_category)
}

fn show(engine: &Engine, p: EntityShowParams) -> Result<Reply<EntityShow>, CommandError> {
    check_id(&p.id, "ent_")?;
    let limit = page_limit(p.limit)?;
    let (target, loc, master) = open_read_with_registry(engine, p.project.as_deref())?;
    let project = target.project.clone();
    let request = ReadCommand {
        name: "entity.show",
        list: false,
        project: p.project.as_deref(),
        cursor: p.cursor.as_deref(),
        scope: json!({"id":p.id}),
    };
    let reply = read_target_detail(
        engine,
        target,
        request,
        |snap, ids, start| {
            if let Some(split) =
                snap.split_id(&p.id, ids, &project, || read_split_signer(&loc, &master))?
            {
                if split.read_redirect() {
                    return Ok(Some((Err(split_id_error(split)), None)));
                }
                engine.push_advice(split_notice(&split, &project));
            }
            let Some((mut item, next)) = resolve::entity_detail(snap, &p.id, start, limit)? else {
                return Ok(None);
            };
            item.entity.degree = Some(graph::degree(snap, &item.entity)?);
            item.projection = snap.projection();
            let recoveries = resolve::retired_recoveries(snap, &item.entity.id, &project, || {
                read_split_signer(&loc, &master)
            })?;
            if !recoveries.is_empty() {
                let mut steps: Vec<_> = recoveries
                    .iter()
                    .map(super::registered::next_step)
                    .collect();
                // 能连同以前的决定找回的写在最前。
                steps.sort_by_key(|step| {
                    step.action != clairmap_contracts::registered::RecoveryAction::Reextract
                });
                item.recovery = steps;
                item.recovery_project = Some(project.clone());
            }
            Ok(Some((Ok(item), next)))
        },
        |output, cursor| {
            if let Ok(item) = output {
                item.next_cursor = cursor;
            }
        },
    )?;
    Ok(Reply {
        data: reply.data.transpose()?,
        error: reply.error,
        projection: reply.projection,
        qa_terminal: reply.qa_terminal,
    })
}

pub(super) fn split_id_error(split: resolve::SplitId) -> CommandError {
    split_failure(split, SplitConfirmation::Direct)
}

pub(super) fn split_request_error(
    split: resolve::SplitId,
    confirmation: Option<super::split_confirmation::Issued>,
) -> CommandError {
    split_failure(split, SplitConfirmation::Bound(confirmation))
}

pub(super) fn expired_split_confirmation(
    split: resolve::SplitId,
    confirmation: super::split_confirmation::Issued,
) -> CommandError {
    let split = split_request_error(split, Some(confirmation));
    let mut expired = super::split_confirmation::Rejection::Expired.error();
    expired.message = "确认已过期，请重新确认".into();
    if let (Some(advice), Some(split_advice)) = (&mut expired.advice, split.advice) {
        advice.params.extend(split_advice.params);
    }
    expired.with_hint(split.message)
}

enum SplitConfirmation {
    Direct,
    Bound(Option<super::split_confirmation::Issued>),
}

fn split_failure(split: resolve::SplitId, confirmation: SplitConfirmation) -> CommandError {
    let former = split.former.iter().cloned().collect::<Vec<_>>().join("、");
    let mut destinations = split.former.clone();
    let advice = if split.read_redirect() {
        CommandAdvice::new("entity.use_split_successor", "可打开新编号的详情核对证据。")
            .with_param("requested_entity_id", split.requested.as_str())
    } else {
        destinations.extend(split.current.iter().cloned());
        let mut advice = split_notice(&split, "");
        if split.can_confirm_current() {
            match confirmation {
                SplitConfirmation::Direct => {
                    advice
                        .message
                        .push_str("确认指的是当前这一方时，加 --current 再执行。");
                    advice = advice.with_param("can_confirm_current", true);
                }
                SplitConfirmation::Bound(Some(issued)) => {
                    advice
                        .message
                        .push_str("确认指的是当前这一方时，请在本窗口或本次交互命令中确认重试。");
                    advice = advice
                        .with_param("can_confirm_current", true)
                        .with_param(super::split_confirmation::FIELD, issued.credential)
                        .with_param(
                            super::split_confirmation::DEADLINE_FIELD,
                            issued.deadline_ms,
                        );
                }
                SplitConfirmation::Bound(None) => {}
            }
        }
        advice
    };
    let message = if split.read_redirect() {
        format!("这个编号已经拆分，请用 {former}")
    } else {
        format!("这个编号已经拆分。{}", advice.message)
    };
    CommandError::new(ErrorCode::EntityIdSplit, message)
        .with_advice(advice.with_param("successor_entity_ids", json!(destinations)))
}

pub(super) fn split_notice(split: &resolve::SplitId, project: &str) -> CommandAdvice {
    let requested = &split.requested;
    let former = split.former.iter().cloned().collect::<Vec<_>>().join("、");
    let mut message = if split.retained && split.moved_count == 0 {
        format!("编号 {requested} 涉及拆分，支持都在当前这一方。")
    } else if split.retained {
        format!("编号 {requested} 拆出过 {} 条支持。", split.moved_count)
    } else if split.redirected {
        format!("编号 {requested} 在拆分时换了指向，原先那一方现在是 {former}。")
    } else if let Some(withdrawn) = &split.withdrawn {
        let document = if withdrawn.received {
            "有一份划入的资料已注销"
        } else {
            "拆分时用到的一份资料已注销"
        };
        let mut message = format!(
            "编号 {requested} 涉及拆分，{document}，这次拆分不再生效。\
             重新导入同一份资料后，这个编号可能恢复，也可能另成一个编号，请到实体清单里按名称找。"
        );
        if !withdrawn.remaining.is_empty() {
            let remaining = withdrawn.remaining.iter().cloned().collect::<Vec<_>>();
            let target = match remaining.as_slice() {
                [only] => only.as_str(),
                _ => "<编号>",
            };
            message.push_str(&format!(
                "留下的支持现在归 {}，若和另一方合在了一起，可在那个编号上再拆一次：\
                 clairmap entity split {target} --mention <提及 ID>（多条就重复 --mention）。\
                 再拆后请改用新拆出的编号。",
                remaining.join("、")
            ));
        }
        message
    } else if split.no_support {
        let restore = if split.restorable {
            "；找不到，用 entity show 看这个编号怎么找回"
        } else {
            ""
        };
        format!(
            "编号 {requested} 涉及拆分，这个编号已经没有有效证据，请到实体清单里按名称找{restore}。"
        )
    } else {
        format!("编号 {requested} 涉及拆分，去向无法确认，请按 entity show 的提示选。")
    };
    let mut advice = CommandAdvice::new(resolve::REASSIGNED_ID_ADVICE, "");
    if let Some(current) = &split.current {
        if !split.retained {
            message.push_str(&format!("当前投影指向 {current}。"));
        }
        advice = advice.with_param("current_entity_id", current.as_str());
    }
    if !split.retained && !split.redirected && !former.is_empty() {
        message.push_str(&format!("另核实了 {former}。"));
    }
    advice.message = message;
    advice = advice.with_param("requested_entity_id", requested.as_str());
    if !project.is_empty() {
        advice = advice.with_param("project", project);
    }
    advice
}

pub(super) fn notice_reassigned_ids<'id, S: std::borrow::Borrow<ClientIdentity>>(
    engine: &Engine,
    snap: &Snapshot<'_, '_>,
    requested: impl IntoIterator<Item = &'id str>,
    ids: &HmacIds,
    project: &str,
    signer: impl FnOnce() -> resolve::ReadResult<S>,
) -> resolve::ReadResult<()> {
    for split in snap.split_ids(requested, ids, project, signer)? {
        engine.push_advice(split_notice(&split, project));
    }
    Ok(())
}

pub(super) fn read_split_signer(
    loc: &Locations,
    master: &MasterKey,
) -> resolve::ReadResult<ClientIdentity> {
    load_client(&loc.data_dir.path, master).map_err(|error| {
        match error {
            KeyError::Io { source, .. } => SqlError::reading_file(source.kind()),
            KeyError::Permission { .. } => {
                SqlError::reading_file(std::io::ErrorKind::PermissionDenied)
            }
            _ => SqlError::row_shape(0),
        }
        .into()
    })
}

pub(super) fn decision_error(error: EntityDecisionError) -> CommandError {
    let reason = match error {
        EntityDecisionError::SplitId(split) => return split_id_error(split),
        EntityDecisionError::Sql(ref sql) => sql.environment(),
        EntityDecisionError::Db(
            ref db @ (DbError::UpgradeWait { .. }
            | DbError::UpgradeLockStorage { .. }
            | DbError::InvalidUpgradeLock { .. }),
        ) => return crate::runtime::database_error(db, "项目库"),
        EntityDecisionError::Db(ref db) => db.environment(),
        _ => None,
    };
    if let Some(reason) = reason {
        return crate::runtime::unreadable("项目库", reason);
    }
    let mut out = CommandError::new(error.code(), error.to_string());
    // 建议的文字与错误相同；命令行按参数补上能照抄的命令。
    let advice = |code| CommandAdvice::new(code, error.to_string());
    let advice = match &error {
        EntityDecisionError::AlreadyRegistered(found) => {
            advice("entity.already_registered").with_param("entity_id", found.entity.as_str())
        }
        EntityDecisionError::Retired(found) => {
            retired_advice(&found.entity, &found.next, error.to_string())
        }
        EntityDecisionError::MentionGone { document } => {
            advice("entity.mention_gone").with_param("document_id", document.as_str())
        }
        EntityDecisionError::Unsettled { document, needs } => {
            let advice =
                advice("entity.document_unsettled").with_param("document_id", document.as_str());
            match needs {
                Some(needs) => advice.with_param("needs", *needs),
                None => advice,
            }
        }
        _ => return out,
    };
    out = out.with_advice(advice);
    out
}

/// 失效的实体怎么接回来；只带标识与 `next` 代号。
pub(super) fn retired_advice(entity: &str, next: &Recovery, message: String) -> CommandAdvice {
    let mut advice = CommandAdvice::new("entity.retired", message)
        .with_param("entity_id", entity)
        .with_param("next", next.code());
    if let Some(document) = next.document() {
        advice = advice.with_param("document_id", document);
    }
    if let Recovery::Register { mention, .. } = next {
        advice = advice.with_param("mention_id", mention.as_str());
    }
    advice
}

fn decision_project_error(error: project::ProjectError) -> CommandError {
    match error {
        project::ProjectError::Db(db) => decision_error(db.into()),
        project::ProjectError::Sql(sql) => decision_error(sql.into()),
        project::ProjectError::Audit(audit) => decision_error(DbError::Audit(audit).into()),
        other => super::project::command_error(other),
    }
}

fn check_operation(operation: Option<&str>) -> Result<(), CommandError> {
    if operation.is_some_and(|id| !is_uuid_v7(id)) {
        return Err(CommandError::usage("请提供完整的选择操作 ID"));
    }
    Ok(())
}

fn decide(
    engine: &Engine,
    explicit: Option<&str>,
    intent: EntityIntent,
    confirm_current: bool,
) -> Result<Reply<EntityDecisionResult>, CommandError> {
    if !matches!(engine.via, Via::Cli | Via::Gui) {
        return Err(CommandError::new(
            ErrorCode::Denied,
            "人工实体决定仅支持命令行和图形界面入口",
        ));
    }
    validate_intent(&intent)?;
    let runtime = engine.runtime()?;
    let env = runtime.project_env();
    // 同一生命周期锁保护归档和删除，不能在打开可写会话后与这两种操作交错。
    let _lock = project::LifecycleLock::acquire(env.data_dir, Duration::from_secs(30))
        .map_err(decision_project_error)?;
    let current = project::current(&runtime.global, explicit).map_err(decision_project_error)?;
    let session =
        project::open_session_for_write_as(&env, &current.record.id, AuditAction::EntityDecision)
            .map_err(decision_project_error)?;
    let (result, notices) =
        graph::apply_entity_decision(&session, &runtime, intent, confirm_current)
            .map_err(decision_error)?;
    if let Some(old) = &notices.superseded {
        engine.push_advice(
            CommandAdvice::new(
                "entity.superseded_registration",
                format!(
                    "原来登记的 {old} 本来还能找回，连同确认；现在登记的是新的一个。\
                     以后以新的为准，再重抽这份资料，原来的也不会回来，这一处不会出现两个实体。"
                ),
            )
            .with_param("entity_id", old.as_str()),
        );
    }
    for notice in &notices.splits {
        engine.push_advice(split_notice(notice, &session.id));
    }
    Ok(Reply::ok(result))
}

fn validate_intent(intent: &EntityIntent) -> Result<(), CommandError> {
    match intent {
        EntityIntent::Create { mention } => check_id(mention, "men_"),
        EntityIntent::Merge { a, b } | EntityIntent::CannotLink { a, b } => {
            check_id(a, "ent_")?;
            check_id(b, "ent_")
        }
        EntityIntent::Split { id, mentions } => {
            check_id(id, "ent_")?;
            if mentions.is_empty() {
                return Err(CommandError::usage("拆分至少需要一个 --mention"));
            }
            for mention in mentions {
                check_id(mention, "men_")?;
            }
            Ok(())
        }
        EntityIntent::Confirm { id } | EntityIntent::Reject { id } => check_id(id, "ent_"),
        EntityIntent::AliasAdd { id, mention } => {
            check_id(id, "ent_")?;
            check_id(mention, "men_")
        }
        EntityIntent::AliasRemove { id, alias } => {
            check_id(id, "ent_")?;
            check_id(alias, "als_")
        }
        EntityIntent::SelectMention {
            mention,
            clear,
            operation,
        } => {
            check_id(mention, "men_")?;
            if operation.is_some() && !clear {
                return Err(CommandError::usage("--operation 只能与 --clear 一起使用"));
            }
            check_operation(operation.as_deref())
        }
    }
}

fn selection(
    engine: &Engine,
    p: EntitySelectionParams,
) -> Result<Reply<EntitySelection>, CommandError> {
    check_id(&p.mention, "men_")?;
    check_operation(p.operation.as_deref())?;
    // 结果不含原值，因而不受实体和关系原值读命令的入口限制。不回填；旧库先升级。
    let (loc, master, global) = inspect_registry(engine)?;
    let ReadTarget {
        mut db,
        project,
        ids,
        global,
        ..
    } = inspect_target(engine, &loc, &master, global, p.project.as_deref())?;
    let signer =
        load_client(&loc.data_dir.path, &master).map_err(|e| decision_project_error(e.into()))?;
    let deadline = Instant::now() + Duration::from_secs(15);
    let budget = Arc::new(AtomicBool::new(false));
    db.deadline(deadline, Arc::clone(&budget))
        .map_err(|e| decision_error(e.into()))?;
    let result = db.read(|view| {
        Ok(graph::entity_selection(
            view,
            &project,
            &signer,
            &ids,
            &p.mention,
            p.operation.as_deref(),
        ))
    });
    db.clear_deadline().map_err(|e| decision_error(e.into()))?;
    if budget.load(Ordering::Relaxed) || Instant::now() > deadline {
        return Err(decision_error(EntityDecisionError::Budget));
    }
    if !project::search_readable(&global, &project).map_err(decision_project_error)? {
        return Err(CommandError::new(ErrorCode::Conflict, "项目状态已变化"));
    }
    result
        .map_err(|e| decision_error(e.into()))?
        .map(Reply::ok)
        .map_err(decision_error)
}

pub(super) fn check_id(id: &str, prefix: &str) -> Result<(), CommandError> {
    if !id.strip_prefix(prefix).is_some_and(|tail| {
        tail.len() == 32
            && tail
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }) {
        return Err(CommandError::usage(match prefix {
            "men_" => "请提供完整的提及 ID",
            "als_" => "请提供完整的别名 ID",
            _ => "请提供完整的实体或关系 ID",
        }));
    }
    Ok(())
}

pub(super) fn page_limit(limit: Option<u32>) -> Result<u32, CommandError> {
    match limit {
        Some(0) => Err(CommandError::usage("--limit 必须为正整数")),
        _ => Ok(limit.unwrap_or(50).min(1000)),
    }
}

pub(super) struct ReadCommand<'a> {
    pub(super) name: &'static str,
    pub(super) project: Option<&'a str>,
    pub(super) cursor: Option<&'a str>,
    pub(super) scope: Value,
    pub(super) list: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cursor {
    v: u8,
    scope: String,
    graph: u64,
    project_revision: u64,
    global_revision: u64,
    position: Position,
}

impl Cursor {
    fn bytes(&self) -> Result<Vec<u8>, CommandError> {
        let mut value = serde_json::to_value(self).map_err(|_| graph_error())?;
        value.sort_all_objects();
        serde_json::to_vec(&value).map_err(|_| graph_error())
    }
}

const MAX_CURSOR: usize = 1536;

fn cursor_error() -> CommandError {
    CommandError::usage("游标无效或不属于此查询；请从首页开始")
}
fn graph_error() -> CommandError {
    CommandError::new(ErrorCode::Internal, "无法完成图谱查询")
}
fn restart() -> CommandError {
    CommandError::new(ErrorCode::Conflict, "图谱或其输入已变化，请从首页开始")
}

fn mac(ids: &HmacIds, bytes: &[u8]) -> Result<[u8; 32], CommandError> {
    ids.labelled("graph-page-v1", &[bytes])
        .map_err(|_| cursor_error())
}

fn decode(ids: &HmacIds, text: &str) -> Result<Cursor, CommandError> {
    if text.len() > MAX_CURSOR {
        return Err(cursor_error());
    }
    let bytes = URL_SAFE_NO_PAD.decode(text).map_err(|_| cursor_error())?;
    let (body, tag) = bytes
        .split_at_checked(bytes.len().saturating_sub(32))
        .ok_or_else(cursor_error)?;
    let Some(tag) = Secret32::from_slice(tag) else {
        return Err(cursor_error());
    };
    if Secret32::new(mac(ids, body)?) != tag {
        return Err(cursor_error());
    }
    let cursor: Cursor = serde_json::from_slice(body).map_err(|_| cursor_error())?;
    if cursor.v != 1 {
        return Err(cursor_error());
    }
    Ok(cursor)
}

fn encode(ids: &HmacIds, cursor: &Cursor) -> Result<String, CommandError> {
    let mut bytes = cursor.bytes()?;
    bytes.extend_from_slice(&mac(ids, &bytes)?);
    let encoded = URL_SAFE_NO_PAD.encode(bytes);
    if encoded.len() > MAX_CURSOR {
        return Err(graph_error());
    }
    Ok(encoded)
}

fn scope_of(
    mut selector: Value,
    name: &'static str,
    project: &str,
    docs: &[String],
) -> Result<String, CommandError> {
    selector["command"] = json!(name);
    selector["project"] = json!(project);
    selector["documents"] = json!(docs);
    selector.sort_all_objects();
    let bytes = serde_json::to_vec(&selector).map_err(|_| graph_error())?;
    Ok(crate::infra::db::hex_lower(&Sha256::digest(bytes)))
}

pub(super) fn fixed_error(error: DbError) -> CommandError {
    match error {
        DbError::Busy { .. } | DbError::OpConflict => {
            CommandError::new(ErrorCode::Conflict, "项目库正忙，稍后重试")
        }
        DbError::Sql(e) if e.kind() == SqlErrorKind::Busy => {
            CommandError::new(ErrorCode::Conflict, "项目库正忙，稍后重试")
        }
        error => crate::runtime::fixed_database_error(
            &error,
            "项目或图谱的完整性检查失败",
            "无法完成图谱查询",
        ),
    }
}

fn degree_sort_budget_error() -> CommandError {
    CommandError::new(
        ErrorCode::Conflict,
        "资料太多，这种排法算不完，先换一种排法",
    )
}

pub(super) fn read_error(error: ReadError) -> CommandError {
    match error {
        ReadError::Usage => CommandError::usage("图谱选择器无效"),
        ReadError::Budget => CommandError::new(ErrorCode::Conflict, "图谱超过单次读取预算"),
        ReadError::Sql(e) => fixed_error(DbError::Sql(e)),
        ReadError::StaleCursor => restart(),
    }
}

fn project_error(error: project::ProjectError) -> CommandError {
    match error {
        project::ProjectError::Db(db) => fixed_error(db),
        other => super::project::command_error(other),
    }
}

struct ReadTarget {
    db: ReadOnlyDb,
    global: ReadOnlyDb,
    project: String,
    ids: HmacIds,
}

fn open_read(engine: &Engine, explicit: Option<&str>) -> Result<ReadTarget, CommandError> {
    open_read_with_registry(engine, explicit).map(|(target, _, _)| target)
}

fn open_read_with_registry(
    engine: &Engine,
    explicit: Option<&str>,
) -> Result<(ReadTarget, Locations, MasterKey), CommandError> {
    if !matches!(engine.via, Via::Cli | Via::Gui) && engine.mcp_access.is_none() {
        return Err(CommandError::new(
            ErrorCode::Denied,
            "此入口未开放实体和关系的资料原值",
        ));
    }
    let (loc, master, global) = inspect_registry(engine)?;
    let target = inspect_target(engine, &loc, &master, global, explicit)?;
    Ok((target, loc, master))
}

fn inspect_registry(engine: &Engine) -> Result<(Locations, MasterKey, ReadOnlyDb), CommandError> {
    let loc = engine.locations()?;
    if !crate::runtime::data_present(&loc.data_dir.path) {
        engine.runtime()?;
    }
    let (master, global) = super::search::open_registry(engine, &loc, |error| match error {
        crate::runtime::RuntimeError::Db(db) => fixed_error(db),
        other => other.into(),
    })?;
    Ok((loc, master, global))
}

fn inspect_target(
    engine: &Engine,
    loc: &Locations,
    master: &MasterKey,
    global: ReadOnlyDb,
    explicit: Option<&str>,
) -> Result<ReadTarget, CommandError> {
    let project = project::search_current(&global, explicit)
        .map_err(project_error)?
        .id;
    // 打开时可能升级，先核对这个入口能不能碰这个项目。
    engine.check_mcp_project(explicit, &project)?;
    let db = super::search::open_upgraded(
        engine,
        &project,
        super::search::upgrades_on_read(engine),
        || {
            project::open_project_db_inspect(master, &loc.data_dir.path, &project)
                .map_err(project_error)
        },
        |db| db,
    )?;
    let dir = project::project_dir(&loc.data_dir.path, &project);
    let keys = open_project_keys(master, &dir, &project).map_err(|e| project_error(e.into()))?;
    let modules = modules::project_db_modules(&DbKind::Project {
        project_id: project.clone(),
    });
    let migration = db.migration_status(&modules).map_err(fixed_error)?;
    if let Some(problem) = super::search::project_version_problem(&migration, &project) {
        return Err(problem);
    }
    Ok(ReadTarget {
        db,
        global,
        project,
        ids: HmacIds::new(keys.id_key()),
    })
}

const GRAPH_READ_TIME: Duration = Duration::from_secs(15);
const PAGE_RESERVE: Duration = Duration::from_millis(200);

#[cfg(test)]
thread_local! {
    static TEST_READ_BUDGET: std::cell::Cell<Option<Option<usize>>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub(crate) fn with_test_read_budget<T>(rows: Option<usize>, f: impl FnOnce() -> T) -> T {
    struct Reset(Option<Option<usize>>);
    impl Drop for Reset {
        fn drop(&mut self) {
            TEST_READ_BUDGET.set(self.0);
        }
    }
    let _reset = Reset(TEST_READ_BUDGET.replace(Some(rows)));
    f()
}

pub(super) fn read<T>(
    engine: &Engine,
    request: ReadCommand<'_>,
    doc: Option<&str>,
    query: impl FnOnce(
        &Snapshot<'_, '_>,
        &[String],
        &Position,
    ) -> resolve::ReadResult<(Option<T>, Option<Position>)>,
) -> Result<(T, Option<String>, String), CommandError> {
    read_with_documents(engine, request, doc, false, |snap, _, docs, start| {
        query(snap, docs, start)
    })
}

pub(super) fn read_for_entities<T>(
    engine: &Engine,
    request: ReadCommand<'_>,
    doc: Option<&str>,
    entity_ids: &[String],
    query: impl FnOnce(
        &Snapshot<'_, '_>,
        &[String],
        &Position,
    ) -> resolve::ReadResult<(Option<T>, Option<Position>)>,
) -> Result<(T, Option<String>, String), CommandError> {
    let (target, loc, master) = open_read_with_registry(engine, request.project)?;
    let project = target.project.clone();
    read_target_with_documents(
        engine,
        target,
        request,
        doc,
        false,
        |snap, ids, _, docs, start| {
            notice_reassigned_ids(
                engine,
                snap,
                entity_ids.iter().map(String::as_str),
                ids,
                &project,
                || read_split_signer(&loc, &master),
            )?;
            query(snap, docs, start)
        },
    )
}

fn read_with_documents<T>(
    engine: &Engine,
    request: ReadCommand<'_>,
    doc: Option<&str>,
    descendants: bool,
    query: impl FnOnce(
        &Snapshot<'_, '_>,
        Option<&str>,
        &[String],
        &Position,
    ) -> resolve::ReadResult<(Option<T>, Option<Position>)>,
) -> Result<(T, Option<String>, String), CommandError> {
    let target = open_read(engine, request.project)?;
    read_target_with_documents(
        engine,
        target,
        request,
        doc,
        descendants,
        |snap, _, root, docs, start| query(snap, root, docs, start),
    )
}

fn read_target_with_documents<T>(
    engine: &Engine,
    target: ReadTarget,
    request: ReadCommand<'_>,
    doc: Option<&str>,
    descendants: bool,
    query: impl FnOnce(
        &Snapshot<'_, '_>,
        &HmacIds,
        Option<&str>,
        &[String],
        &Position,
    ) -> resolve::ReadResult<(Option<T>, Option<Position>)>,
) -> Result<(T, Option<String>, String), CommandError> {
    let ReadTarget {
        mut db,
        mut global,
        project,
        ids,
    } = target;
    let previous = request.cursor.map(|text| decode(&ids, text)).transpose()?;
    let degree_sort = request.name == "entity.list"
        && matches!(
            request.scope.get("sort").and_then(Value::as_str),
            Some("degree_asc" | "degree_desc"),
        );
    let deadline = Some(Instant::now() + GRAPH_READ_TIME);
    #[cfg(test)]
    let injected = TEST_READ_BUDGET.get();
    #[cfg(test)]
    let deadline = deadline.filter(|_| injected.is_none());
    let soft_deadline = deadline.map(|at| at - PAGE_RESERVE);
    let budget = Arc::new(AtomicBool::new(false));
    let exhausted = || {
        #[cfg(test)]
        if let Some(Some(rows)) = TEST_READ_BUDGET.get() {
            TEST_READ_BUDGET.set(Some(Some(rows.saturating_sub(1))));
            return rows == 0;
        }
        soft_deadline.is_some_and(|at| Instant::now() >= at)
    };
    let sql_interrupted = || budget.load(Ordering::Relaxed);
    let page_budget = resolve::PageBudget {
        exhausted: &exhausted,
        sql_interrupted: &sql_interrupted,
    };
    if let Some(deadline) = deadline {
        db.deadline(deadline, Arc::clone(&budget))
            .map_err(fixed_error)?;
        global
            .deadline(deadline, Arc::clone(&budget))
            .map_err(fixed_error)?;
    }
    let result = global.read(|global_view| {
        let global_revision = audit::graph_data_revision(global_view)?;
        Ok(db.read(|view| {
            let project_revision = audit::graph_data_revision(view)?;
            let root = match doc
                .map(|d| ingest::search_resolve_document(view, d))
                .transpose()
            {
                Ok(doc) => doc,
                Err(e) => return Ok(Err(super::ingest::ingest_error(e))),
            };
            let docs = match root.as_deref() {
                Some(doc) if descendants => ingest::document_tree(view, doc)?,
                doc => doc.into_iter().map(str::to_owned).collect(),
            };
            let result = (|| {
                let mut selector = request.scope;
                if descendants {
                    selector["root_document"] = json!(root);
                }
                if let Some(query) = selector.get("query").and_then(Value::as_str) {
                    let binding = ids
                        .labelled("entity-list-query-v1", &[query.as_bytes()])
                        .map_err(|_| graph_error())?;
                    selector["query"] = json!(crate::infra::db::hex_lower(&binding));
                }
                let scope = scope_of(selector, request.name, &project, &docs)?;
                if previous.as_ref().is_some_and(|p| p.scope != scope) {
                    return Err(cursor_error());
                }
                let ((data, next), graph, complete, old_rules) = graph::with_page_budget(
                    view,
                    global_view,
                    request.list.then_some(&page_budget),
                    |snap| {
                        if previous.as_ref().is_some_and(|p| {
                            p.graph != snap.generation
                                || p.project_revision != project_revision
                                || p.global_revision != global_revision
                        }) {
                            return Err(ReadError::StaleCursor);
                        }
                        let position = previous
                            .as_ref()
                            .map_or_else(Position::default, |p| p.position.clone());
                        let result = query(snap, &ids, root.as_deref(), &docs, &position)?;
                        Ok((
                            result,
                            snap.generation,
                            snap.projection().state == ProjectionState::Current,
                            snap.uses_old_rules(),
                        ))
                    },
                )
                .map_err(|error| match error {
                    ReadError::Budget if degree_sort => degree_sort_budget_error(),
                    other => read_error(other),
                })?;
                let Some(data) = data else {
                    return Err(if complete {
                        CommandError::new(ErrorCode::NotFound, "没有此图谱条目")
                    } else {
                        CommandError::new(ErrorCode::Conflict, "图谱未完成，暂不能确定条目是否存在")
                    });
                };
                let next = next
                    .map(|position| {
                        encode(
                            &ids,
                            &Cursor {
                                v: 1,
                                scope,
                                graph,
                                project_revision,
                                global_revision,
                                position,
                            },
                        )
                    })
                    .transpose()?;
                Ok((data, next, old_rules))
            })();
            Ok(result)
        }))
    });
    db.clear_deadline().map_err(fixed_error)?;
    global.clear_deadline().map_err(fixed_error)?;
    let completed_list = request.list && matches!(&result, Ok(Ok(Ok(_))));
    #[cfg(test)]
    let force_show_timeout = !request.list && injected == Some(Some(0));
    #[cfg(not(test))]
    let force_show_timeout = false;
    if !completed_list
        && (force_show_timeout
            || budget.load(Ordering::Relaxed)
            || deadline.is_some_and(|at| Instant::now() > at))
    {
        if degree_sort {
            return Err(degree_sort_budget_error());
        }
        return Err(CommandError::new(
            ErrorCode::Conflict,
            "图谱读取超过单次工作预算，稍后重试",
        ));
    }
    let output = result.map_err(fixed_error)?.map_err(fixed_error)??;
    if !project::search_readable(&global, &project).map_err(project_error)? {
        return Err(CommandError::new(ErrorCode::Conflict, "项目状态已变化"));
    }
    if output.2 {
        engine.push_advice(CommandAdvice::new(
            "graph.previous_rules",
            "部分结果基于上次发布的规则，待新图谱发布后更新。",
        ));
    }
    Ok((output.0, output.1, project))
}

pub(super) fn read_detail<T>(
    engine: &Engine,
    request: ReadCommand<'_>,
    entity_ids: &[String],
    query: impl FnOnce(
        &Snapshot<'_, '_>,
        &Position,
    ) -> resolve::ReadResult<Option<(T, Option<Position>)>>,
    set_cursor: impl FnOnce(&mut T, Option<String>),
) -> Result<Reply<T>, CommandError> {
    let (target, loc, master) = open_read_with_registry(engine, request.project)?;
    let project = target.project.clone();
    read_target_detail(
        engine,
        target,
        request,
        |snap, ids, start| {
            notice_reassigned_ids(
                engine,
                snap,
                entity_ids.iter().map(String::as_str),
                ids,
                &project,
                || read_split_signer(&loc, &master),
            )?;
            query(snap, start)
        },
        set_cursor,
    )
}

fn read_target_detail<T>(
    engine: &Engine,
    target: ReadTarget,
    request: ReadCommand<'_>,
    query: impl FnOnce(
        &Snapshot<'_, '_>,
        &HmacIds,
        &Position,
    ) -> resolve::ReadResult<Option<(T, Option<Position>)>>,
    set_cursor: impl FnOnce(&mut T, Option<String>),
) -> Result<Reply<T>, CommandError> {
    let ((item, projection), cursor, project) = read_target_with_documents(
        engine,
        target,
        request,
        None,
        false,
        |snap, ids, _, _, start| {
            let (item, next) =
                query(snap, ids, start)?.map_or((None, None), |(item, next)| (Some(item), next));
            Ok((Some((item, snap.projection())), next))
        },
    )?;
    if let Some(mut item) = item {
        set_cursor(&mut item, cursor);
        return Ok(Reply::ok(item));
    }
    let (code, message) = match projection.state {
        ProjectionState::Current => {
            return Err(CommandError::new(ErrorCode::NotFound, "没有此图谱条目"));
        }
        ProjectionState::BackfillRequired => {
            ("graph.backfill", "图谱投影待回填，暂不能确定条目是否存在。")
        }
        ProjectionState::Pending => (
            "graph.republish_stale",
            "图谱投影待更新，暂不能确定条目是否存在。",
        ),
        ProjectionState::Failed => (
            "graph.projection_failed",
            "图谱有资料处理失败，暂不能确定条目是否存在。可用 pipeline failures --segment graph 查看原因。",
        ),
    };
    engine.push_advice(CommandAdvice::new(code, message).with_param("project", project));
    Ok(Reply::pending(projection))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::test_support::Env;

    #[test]
    fn ers_005_entity_writes_are_local_and_invalid_requests_do_not_initialize() {
        let env = Env::new();
        let id = "ent_0123456789abcdef0123456789abcdef";
        let engine = env.engine().with_via(Via::Mcp);
        let denied = engine.run_command("entity.confirm", json!({"id": id}));
        assert_eq!(denied.unwrap_err().code, ErrorCode::Denied);

        let engine = env.engine();
        let empty = engine.run_command("entity.split", json!({"id": id, "mention": []}));
        assert_eq!(empty.unwrap_err().code, ErrorCode::Usage);
        assert!(!env.data_dir().exists());
    }

    fn run_stats(engine: &Engine, params: Value) -> EntityStats {
        let reply = with_test_read_budget(None, || engine.run_command("entity.stats", params))
            .expect("运行实体统计");
        assert!(reply.error.is_none());
        serde_json::from_value(reply.data).expect("实体统计契约")
    }

    #[test]
    fn ers_002_entity_list_sorts_by_live_evidence_in_both_directions() {
        let env = Env::new();
        let engine = env.engine();
        let sample = graph::sample_graph_command(&engine, "merge");
        for (sort, id, count) in [
            ("evidence_asc", &sample["b"], 1),
            ("evidence_desc", &sample["a"], 2),
        ] {
            let reply = engine
                .run_command("entity.list", json!({"sort":sort, "limit":1}))
                .unwrap();
            let item = &reply.data["items"][0];
            assert_eq!(&item["id"], id);
            assert_eq!(item["evidence_count"], count);
        }
    }

    #[test]
    fn ers_002_degree_sort_budget_suggests_another_sort() {
        let env = Env::new();
        let engine = env.engine();
        graph::sample_graph_command(&engine, "merge");
        for sort in ["degree_asc", "degree_desc"] {
            let result = with_test_read_budget(Some(0), || {
                engine.run_command("entity.list", json!({"sort":sort}))
            });
            let error = result.expect_err("预算已用完");
            assert_eq!(error.code, ErrorCode::Conflict);
            assert_eq!(error.message, "资料太多，这种排法算不完，先换一种排法");
        }
        let ordinary = with_test_read_budget(Some(0), || {
            engine.run_command("entity.list", json!({"sort":"value_asc"}))
        });
        let error = ordinary.expect_err("预算已用完");
        assert_eq!(error.message, "图谱超过单次读取预算");
    }

    #[test]
    fn ers_002_entity_list_rechecks_the_normalized_value_after_merging() {
        let env = Env::new();
        let engine = env.engine();
        let sample = graph::sample_graph_command(&engine, "merge");
        let merged = engine.run_command("entity.merge", sample).unwrap();
        assert!(merged.error.is_none());
        let all = engine
            .run_command("entity.list", json!({"sort":"value_asc"}))
            .unwrap();
        let row = &all.data["items"][0];
        assert!(row.get("normalized").is_none());
        let label = row["label"].as_str().unwrap();
        let alternate = ["198.51.100.23", "198.51.100.24"]
            .into_iter()
            .find(|value| *value != label)
            .unwrap();
        let found = engine
            .run_command("entity.list", json!({"query":alternate}))
            .unwrap();
        assert_eq!(found.data["items"], json!([]));
    }

    #[test]
    fn ers_002_entity_stats_counts_canonical_classes_and_authenticates_pages() {
        let env = Env::new();
        let engine = env.engine();
        let merge = graph::sample_graph_command(&engine, "merge");
        let runtime = engine.runtime().expect("图谱示例已初始化");
        let session =
            project::open_session_for_write(&runtime.project_env(), &runtime.default_project_id)
                .expect("打开示例项目");
        let before = audit::list_events(&session.db).unwrap().len();

        // 两个规范 IP，其中一个有两条提及；每页仍只按规范类计数。
        let first = run_stats(&engine, json!({"limit":1}));
        assert_eq!(first.page_count, 1);
        assert_eq!(first.projection.state, ProjectionState::Current);
        assert_eq!(
            first.by_type,
            [EntityTypeCount {
                entity_type: EntityType::Ip,
                count: 1
            }]
        );
        assert_eq!(
            first.by_category,
            [EntityCategoryCount {
                category: EntityCategory::Network,
                count: 1
            }]
        );
        let cursor = first.next_cursor.as_deref().expect("统计续页");
        let last = run_stats(&engine, json!({"cursor":cursor}));
        assert_eq!(last.page_count, 1);
        assert_eq!(last.by_type, first.by_type);
        assert_eq!(last.by_category, first.by_category);
        assert!(last.next_cursor.is_none());
        assert_eq!(audit::list_events(&session.db).unwrap().len(), before);

        let yielded =
            with_test_read_budget(Some(1), || engine.run_command("entity.stats", json!({})))
                .expect("工作预算内的统计部分页");
        assert_eq!(yielded.data["page_count"], 1);
        assert_eq!(yielded.data["projection"]["reason"], "budget_exceeded");
        let resumed = run_stats(&engine, json!({"cursor":yielded.data["next_cursor"]}));
        assert_eq!(resumed, last);
        for (command, value) in [
            ("entity.list", cursor.to_owned()),
            ("entity.stats", format!("{cursor}A")),
        ] {
            let result = with_test_read_budget(None, || {
                engine.run_command(command, json!({"cursor":value}))
            });
            assert!(result.is_err_and(|e| e.code == ErrorCode::Usage));
        }

        let merged = engine
            .run_command("entity.merge", merge)
            .expect("合并图谱示例");
        let stale = with_test_read_budget(None, || {
            engine.run_command("entity.stats", json!({"cursor":cursor}))
        });
        assert!(stale.is_err_and(|e| e.code == ErrorCode::Conflict));
        let after_merge = run_stats(&engine, json!({}));
        assert_eq!(after_merge.page_count, 1);
        assert_eq!(after_merge.by_type, first.by_type);
        assert!(after_merge.next_cursor.is_none());

        let canonical = &merged.data["canonical_entity_ids"][0];
        engine
            .run_command("entity.confirm", json!({"id":canonical}))
            .expect("确认图谱示例");
        assert_eq!(run_stats(&engine, json!({})).page_count, 1);
        engine
            .run_command("entity.reject", json!({"id":canonical}))
            .expect("驳回图谱示例");
        let rejected = run_stats(&engine, json!({}));
        assert_eq!(rejected.page_count, 0);
        assert!(rejected.by_type.is_empty() && rejected.by_category.is_empty());
    }

    #[test]
    fn grf_001_entity_stats_groups_types_and_checks_document_authority() {
        use crate::infra::db::OpSpec;
        use crate::modules::ingest::test_support::TestProject;

        let p = TestProject::new();
        let engine = p.env.engine();
        let empty = run_stats(&engine, json!({}));
        assert_eq!(empty.page_count, 0);
        assert_eq!(empty.projection.state, ProjectionState::Current);
        let note = engine
            .run_command("note.add", json!({"text":"实体统计测试", "no_parse":true}))
            .expect("建立测试资料");
        let doc = note.data["document_id"].as_str().expect("测试资料 ID");
        graph::stage_paragraphs(
            &p.session,
            doc,
            1,
            false,
            &["节点 198.51.100.42 端口 8443/tcp"],
        );
        graph::with_test_run_budget(Duration::from_secs(600), || {
            engine.run_command("extract.run", json!({}))
        })
        .expect("抽取并发布图谱");
        let current = run_stats(&engine, json!({}));
        assert_eq!(current.projection.state, ProjectionState::Current);
        assert_eq!(current.page_count, 2);
        assert_eq!(
            current.by_type,
            [
                EntityTypeCount {
                    entity_type: EntityType::Ip,
                    count: 1
                },
                EntityTypeCount {
                    entity_type: EntityType::Service,
                    count: 1
                },
            ]
        );
        assert_eq!(
            current.by_category,
            [EntityCategoryCount {
                category: EntityCategory::Network,
                count: 2
            }]
        );

        // 只标记权威文档，故意留下旧投影：不能仅凭派生的活跃标记计数。
        ingest::search_tombstone_fixture(
            &p.session.db,
            OpSpec::new(AuditAction::Import, Via::Cli),
            doc,
        )
        .expect("测试文档墓碑");
        let stale = run_stats(&engine, json!({}));
        assert_eq!(stale.page_count, 0);
        assert!(stale.by_type.is_empty() && stale.by_category.is_empty());
        assert_eq!(stale.projection.state, ProjectionState::Pending);
    }

    #[test]
    fn ers_002_cursor_is_authenticated_and_scope_is_canonical() {
        let ids = HmacIds::new(Secret32::new([1; 32]));
        let other = HmacIds::new(Secret32::new([2; 32]));
        let scope = scope_of(
            json!({"nested":{"b":true,"a":false}}),
            "entity.list",
            "project",
            &[],
        )
        .unwrap();
        assert_eq!(
            scope,
            scope_of(
                json!({"nested":{"a":false,"b":true}}),
                "entity.list",
                "project",
                &[]
            )
            .unwrap()
        );
        let c = Cursor {
            v: 1,
            scope,
            graph: 1,
            project_revision: 2,
            global_revision: 3,
            position: Position::default(),
        };
        let encoded = encode(&ids, &c).unwrap();
        assert!(decode(&other, &encoded).is_err());
        assert!(decode(&ids, &format!("{encoded}A")).is_err());
        assert_eq!(decode(&ids, &encoded).unwrap().graph, 1);
    }
}
