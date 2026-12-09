//! 实体只读命令。关系命令共用项目定位、游标认证及错误映射。

use std::path::PathBuf;
use std::sync::{
    Arc, LazyLock,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use clairmap_contracts::{audit::Via, cli::ErrorCode, entity::*, ontology::EntityType};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{ArgSpec, CommandError, CommandSpec, Example, Group, PROJECT_ARG, Reply, Scope};
use crate::Engine;
use crate::infra::crypto::keystore::{Secret32, open_project_keys};
use crate::infra::db::{DbError, DbKind, ReadOnlyDb, SqlError, SqlErrorKind, project_has_live_ops};
use crate::infra::ids::HmacIds;
use crate::modules::{
    self, audit, graph, ingest, project,
    resolve::{self, EntityFilter, EvidenceFilter, Position, ReadError, Snapshot},
};

pub(super) const GROUPS: &[Group] = &[Group {
    name: "entity",
    summary: "查看实体及其证据",
}];

pub(super) const DOC: ArgSpec = ArgSpec::option("doc", "文档 ID", "只看此文档提供证据的条目");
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

static LIST_ARGS: LazyLock<Vec<ArgSpec>> = LazyLock::new(|| {
    vec![
        PROJECT_ARG,
        ArgSpec::option("type", "实体类型", "按本体实体类型筛选")
            .choices(type_choices(&EntityType::ALL)),
        DOC,
        STATE,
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

pub(super) fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::engine("entity.list", "列出项目的实体", list)
            .scope(Scope::Project)
            .needs_state()
            .args(&LIST_ARGS)
            .sample(|_, _| json!({}))
            .examples(&[Example {
                note: "查看当前项目的服务实体",
                command: "clairmap entity list --type service",
            }]),
        CommandSpec::engine("entity.show", "查看实体详情、证据、别名和基础成员", show)
            .scope(Scope::Project)
            .needs_state()
            .args(SHOW_ARGS)
            .sample(|_, _| json!({"id":"ent_0123456789abcdef0123456789abcdef"}))
            .examples(&[Example {
                note: "按完整实体 ID 查看证据",
                command: "clairmap entity show ent_0123456789abcdef0123456789abcdef",
            }]),
    ]
}

fn list(engine: &Engine, p: EntityListParams) -> Result<Reply<EntityList>, CommandError> {
    let limit = page_limit(p.limit)?;
    let request = ReadCommand {
        name: "entity.list",
        project: p.project.as_deref(),
        cursor: p.cursor.as_deref(),
        scope: json!({"type":p.entity_type, "state":p.state, "include_retired":p.include_retired}),
    };
    read(engine, request, p.doc.as_deref(), |snap, docs, start| {
        let filter = EntityFilter {
            entity_type: p.entity_type,
            state: p.state,
            include_retired: p.include_retired,
            evidence: EvidenceFilter {
                documents: docs,
                ..Default::default()
            },
        };
        let page = if docs.is_empty() {
            resolve::entity_page(snap, &filter, start, limit)?
        } else {
            resolve::entities_for_documents(snap, &filter, start, limit)?
        };
        Ok((
            Some(EntityList {
                items: page.items,
                next_cursor: None,
                projection: snap.projection(),
            }),
            page.next,
        ))
    })
    .map(|(mut output, cursor)| {
        output.next_cursor = cursor;
        Reply::ok(output)
    })
}

fn show(engine: &Engine, p: EntityShowParams) -> Result<Reply<EntityShow>, CommandError> {
    check_id(&p.id, "ent_")?;
    let limit = page_limit(p.limit)?;
    let request = ReadCommand {
        name: "entity.show",
        project: p.project.as_deref(),
        cursor: p.cursor.as_deref(),
        scope: json!({"id":p.id}),
    };
    read(engine, request, None, |snap, _, start| {
        Ok(match resolve::entity_detail(snap, &p.id, start, limit)? {
            Some((item, next)) => (Some(item), next),
            None => (None, None),
        })
    })
    .map(|(mut output, cursor)| {
        output.next_cursor = cursor;
        Reply::ok(output)
    })
}

pub(super) fn check_id(id: &str, prefix: &str) -> Result<(), CommandError> {
    if !id.strip_prefix(prefix).is_some_and(|tail| {
        tail.len() == 32
            && tail
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }) {
        return Err(CommandError::usage("请提供完整的实体或关系 ID"));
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

fn fixed_error(error: DbError) -> CommandError {
    match error {
        DbError::Busy { .. } | DbError::OpConflict => {
            CommandError::new(ErrorCode::Conflict, "项目库正忙，稍后重试")
        }
        DbError::Sql(e) if e.kind() == SqlErrorKind::Busy => {
            CommandError::new(ErrorCode::Conflict, "项目库正忙，稍后重试")
        }
        DbError::Io { .. } => graph_error(),
        _ => CommandError::new(ErrorCode::Integrity, "项目或图谱的完整性检查失败"),
    }
}

fn read_error(error: ReadError) -> CommandError {
    match error {
        ReadError::Usage => CommandError::usage("图谱选择器无效"),
        ReadError::Budget => CommandError::new(ErrorCode::Conflict, "图谱的证据超过单次读取预算"),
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
    project_path: PathBuf,
    global_path: PathBuf,
}

fn live_operation(project: &std::path::Path, global: &std::path::Path) -> bool {
    // 无法证明没有进行中的长操作时，不发跨请求游标；单快照查询仍可完成。
    project_has_live_ops(project).unwrap_or(true) || project_has_live_ops(global).unwrap_or(true)
}

fn open_read(engine: &Engine, explicit: Option<&str>) -> Result<ReadTarget, CommandError> {
    if !matches!(engine.via, Via::Cli | Via::Gui) {
        return Err(CommandError::new(
            ErrorCode::Denied,
            "此入口未开放实体和关系的资料原值",
        ));
    }
    let loc = engine.locations()?;
    if !crate::runtime::data_present(&loc.data_dir.path) {
        engine.runtime()?;
    }
    let (master, global) = crate::runtime::open_search_registry(&loc).map_err(|e| match e {
        crate::runtime::RuntimeError::Db(db) => fixed_error(db),
        other => other.into(),
    })?;
    let project = project::search_current(&global, explicit)
        .map_err(project_error)?
        .id;
    let db = project::open_project_db_inspect(&master, &loc.data_dir.path, &project)
        .map_err(project_error)?;
    let dir = project::project_dir(&loc.data_dir.path, &project);
    let keys = open_project_keys(&master, &dir, &project).map_err(|e| project_error(e.into()))?;
    let modules = modules::project_db_modules(&DbKind::Project {
        project_id: project.clone(),
    });
    let migration = db.migration_status(&modules).map_err(fixed_error)?;
    if !migration.checksum_mismatch.is_empty() {
        return Err(CommandError::new(ErrorCode::Integrity, "项目迁移校验失败"));
    }
    if !migration.is_clean() {
        return Err(CommandError::new(
            ErrorCode::Conflict,
            "项目库版本不匹配；升级程序或通过正常写入升级旧库，浏览不写库",
        ));
    }
    Ok(ReadTarget {
        db,
        global,
        project,
        ids: HmacIds::new(keys.id_key()),
        project_path: dir.join(project::PROJECT_DB_FILE),
        global_path: loc.data_dir.path.join(crate::runtime::GLOBAL_DB_FILE),
    })
}

fn revision(view: &crate::infra::db::Query<'_>) -> Result<u64, SqlError> {
    // 正常提交或长操作的首尾都会推进审计链。中间批次不逐批记账，下面在有存活操作时不发或接受游标。
    audit::count_events(view, &audit::EventFilter::default())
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
) -> Result<(T, Option<String>), CommandError> {
    let ReadTarget {
        mut db,
        mut global,
        project,
        ids,
        project_path,
        global_path,
    } = open_read(engine, request.project)?;
    let writing = live_operation(&project_path, &global_path);
    let previous = request.cursor.map(|text| decode(&ids, text)).transpose()?;
    let deadline = Instant::now() + Duration::from_secs(15);
    let budget = Arc::new(AtomicBool::new(false));
    db.deadline(deadline, Arc::clone(&budget))
        .map_err(fixed_error)?;
    global
        .deadline(deadline, Arc::clone(&budget))
        .map_err(fixed_error)?;
    let result = global.read(|global_view| {
        let global_revision = revision(global_view)?;
        Ok(db.read(|view| {
            let project_revision = revision(view)?;
            let docs = match doc
                .map(|d| ingest::search_resolve_document(view, d))
                .transpose()
            {
                Ok(doc) => doc.into_iter().collect::<Vec<_>>(),
                Err(e) => return Ok(Err(super::ingest::ingest_error(e))),
            };
            let result = (|| {
                let scope = scope_of(request.scope, request.name, &project, &docs)?;
                if previous.as_ref().is_some_and(|p| p.scope != scope) {
                    return Err(cursor_error());
                }
                let ((data, next), graph, complete) =
                    graph::with_snapshot(view, global_view, |snap| {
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
                        let result = query(snap, &docs, &position)?;
                        Ok((
                            result,
                            snap.generation,
                            snap.projection().state == ProjectionState::Current,
                        ))
                    })
                    .map_err(read_error)?;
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
                Ok((data, next))
            })();
            Ok(result)
        }))
    });
    db.clear_deadline().map_err(fixed_error)?;
    global.clear_deadline().map_err(fixed_error)?;
    if budget.load(Ordering::Relaxed) || Instant::now() > deadline {
        return Err(CommandError::new(
            ErrorCode::Conflict,
            "图谱读取超过单次工作预算，稍后重试",
        ));
    }
    let output = result.map_err(fixed_error)?.map_err(fixed_error)??;
    if (previous.is_some() || output.1.is_some())
        && (writing || live_operation(&project_path, &global_path))
    {
        return Err(CommandError::new(
            ErrorCode::Conflict,
            "有长操作尚未收尾；结束后从图谱首页开始",
        ));
    }
    if !project::search_readable(&global, &project).map_err(project_error)? {
        return Err(CommandError::new(ErrorCode::Conflict, "项目状态已变化"));
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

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
