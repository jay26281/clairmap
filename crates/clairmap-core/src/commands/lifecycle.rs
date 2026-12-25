//! 本机资料写命令的确认与事务编排。

use clairmap_contracts::{
    audit::{AuditAction, Via},
    cli::ErrorCode,
    ingest::{DeleteResult, DocDeleteParams, DocGcParams, DocGcResult},
    note::{NoteDeleteParams, NoteDeleteResult},
};
use serde_json::{Value, json};

use super::ingest::{ingest_error, write_session};
use super::registered::Stranded;
use super::search::fixed_error;
use super::{
    ArgSpec, CommandError, CommandSpec, Confirmation, Effect, Example, PROJECT_ARG, Reply, Scope,
    YES_ARG,
};
use crate::Engine;
use crate::infra::db::{AuditDetail, DbError, OpSpec, Query, SqlError, Tx, hex_lower};
use crate::infra::ids::{HmacIds, is_uuid_v7};
use crate::modules::{
    extract, graph, ingest, llm, note, parse,
    project::{self, LifecycleLock, ProjectError, ProjectSession, ProjectState},
    search,
};
use ingest::{DocumentVisibility, IngestError, RemovalPlan};

pub(super) const PLAN_ARG: ArgSpec =
    ArgSpec::option("if_plan", "计划戳", "要求删除范围仍与确认时一致");
const DOC_DELETE_ARGS: &[ArgSpec] = &[
    ArgSpec::positional("document", "文档", "文档 ID 或唯一前缀").required(),
    PROJECT_ARG,
    YES_ARG,
    PLAN_ARG,
];
const GC_ARGS: &[ArgSpec] = &[
    PROJECT_ARG,
    ArgSpec::option("limit", "数目", "候选上限（1–1000，缺省 100）").integer(),
    ArgSpec::flag("dry_run", "预览符合条件的回收待办"),
];

pub(super) fn doc_delete_spec() -> CommandSpec {
    CommandSpec::engine(
        "doc.delete",
        "注销文档的文件出处及失去活父链的子件",
        delete_document,
    )
    .args(DOC_DELETE_ARGS)
    .effect(Effect::Destructive)
    .scope(Scope::Project)
    .needs_state()
    .audit(&[AuditAction::DocumentDelete])
    .confirm(confirm_document)
    .sample(super::ingest::sample_doc_delete)
    .examples(&[Example {
        command: "clairmap doc delete doc_0192f3c17a2e7b108c3d5e4f60718293",
        note: "按确认范围撤下文件出处",
    }])
}

pub(super) fn gc_spec() -> CommandSpec {
    CommandSpec::engine("doc.gc", "预览已登记的对象回收候选", gc)
        .args(GC_ARGS)
        .effect(Effect::Write)
        .scope(Scope::Project)
        .needs_state()
        .audit(&[AuditAction::ObjectGc])
        .sample(|_, _| json!({"dry_run":true}))
        .examples(&[Example {
            command: "clairmap doc gc --dry-run --limit 100",
            note: "检查最多 100 个回收候选",
        }])
}

pub(super) fn local(engine: &Engine) -> Result<(), CommandError> {
    if !matches!(engine.via, Via::Cli | Via::Gui) {
        return Err(CommandError::new(ErrorCode::Denied, "此入口未开放资料变更"));
    }
    Ok(())
}

/// 与项目的归档、解归档、销毁串行。获取之后重新核验，避免在确认或准备期间变更项目状态。
pub(super) fn mutation_lock(
    engine: &Engine,
    session: &ProjectSession,
    action: AuditAction,
) -> Result<LifecycleLock, CommandError> {
    let runtime = engine.runtime()?;
    let env = runtime.project_env();
    let map_error = super::project::command_error;
    let lock = LifecycleLock::acquire(
        &runtime.locations.data_dir.path,
        super::project::LOCK_TIMEOUT,
    )
    .map_err(map_error)?;
    match project::registry_state(&env, &session.id).map_err(map_error)? {
        ProjectState::Active => Ok(lock),
        ProjectState::Archived => Err(map_error(project::record_denied(
            &env,
            action,
            &session.id,
            project::PROJECT_ARCHIVED_CLASS,
        ))),
        _ => Err(map_error(ProjectError::StateChanged)),
    }
}

fn plan_changed() -> IngestError {
    IngestError::Conflict {
        reason: "删除计划已变化，请重新预览后再确认",
    }
}

fn canonical(value: &impl serde::Serialize) -> Result<String, IngestError> {
    let mut value = serde_json::to_value(value).map_err(|_| SqlError::row_shape(0))?;
    value.sort_all_objects();
    Ok(value.to_string())
}

fn plan_stamp(
    session: &ProjectSession,
    action: &str,
    id: &str,
    plan: &impl serde::Serialize,
) -> Result<String, IngestError> {
    let ids = HmacIds::new(session.keys.id_key());
    let serialized = canonical(plan)?;
    Ok(hex_lower(&ids.labelled(
        "delete-plan",
        &[
            session.id.as_bytes(),
            action.as_bytes(),
            id.as_bytes(),
            serialized.as_bytes(),
        ],
    )?))
}

fn pinned_plan(provided: Option<&str>, actual: String) -> Result<String, IngestError> {
    if provided.is_some_and(|stamp| actual != stamp) {
        return Err(plan_changed());
    }
    Ok(actual)
}

/// 确认戳绑定资料注销范围和当时将停用的词条。只允许停用集合缩小。
/// 词条的匹配键是资料内容，戳里只放现有 ID 派生接口给出的不透明标识。
fn pinned_document_plan(
    session: &ProjectSession,
    id: &str,
    plan: &RemovalPlan,
    stranded: &Stranded,
    dictionary: &extract::ModelDictionaryDeletion,
    provided: Option<&str>,
) -> Result<String, IngestError> {
    pinned_model_term_plan(
        session,
        ("document", "doc-delete-model-term"),
        id,
        &(plan, stranded),
        dictionary.stopping(),
        provided,
    )
}

/// 冻结停用词条集合。戳经项目密钥绑定命令和目标，确认后只接受原集合的子集。
pub(super) fn pinned_model_term_plan<'a>(
    session: &ProjectSession,
    (action, term_label): (&str, &str),
    id: &str,
    plan: &impl serde::Serialize,
    stopping: impl Iterator<Item = (&'a str, &'a str)>,
    provided: Option<&str>,
) -> Result<String, IngestError> {
    use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
    use std::collections::BTreeSet;

    let ids = HmacIds::new(session.keys.id_key());
    let current: BTreeSet<_> = stopping
        .map(|(kind, key)| {
            ids.labelled(
                term_label,
                &[id.as_bytes(), kind.as_bytes(), key.as_bytes()],
            )
        })
        .collect::<Result<_, _>>()?;

    if let Some(stamp) = provided {
        let (tag, encoded) = stamp.split_once('.').ok_or_else(plan_changed)?;
        if encoded.len() > extract::MODEL_DICTIONARY_STOP_LIMIT * 44
            || plan_stamp(session, action, id, &(plan, encoded))? != tag
        {
            return Err(plan_changed());
        }
        let bytes = URL_SAFE_NO_PAD
            .decode(encoded)
            .map_err(|_| plan_changed())?;
        let (approved, remainder) = bytes.as_chunks::<32>();
        if !remainder.is_empty()
            || current
                .iter()
                .any(|key| approved.binary_search(key).is_err())
        {
            return Err(plan_changed());
        }
        return Ok(stamp.to_owned());
    }
    let encoded = URL_SAFE_NO_PAD.encode(current.into_iter().flatten().collect::<Vec<_>>());
    let tag = plan_stamp(session, action, id, &(plan, &encoded))?;
    Ok(format!("{tag}.{encoded}"))
}

fn parse_confirmation<T: serde::de::DeserializeOwned>(params: &Value) -> Result<T, CommandError> {
    serde_json::from_value(params.clone()).map_err(|_| CommandError::usage("删除命令参数无效"))
}

fn confirm_document(engine: &Engine, params: &Value) -> Result<Confirmation, CommandError> {
    let mut params: DocDeleteParams = parse_confirmation(params)?;
    local(engine)?;
    let (_, session) = write_session(
        engine,
        params.project.as_deref(),
        AuditAction::DocumentDelete,
    )?;
    let (id, plan, stranded, dictionary) =
        document_plan(&session, &params.document, params.if_plan.is_some())
            .map_err(ingest_error)?;
    params.if_plan = Some(
        pinned_document_plan(
            &session,
            &id,
            &plan,
            &stranded,
            &dictionary,
            params.if_plan.as_deref(),
        )
        .map_err(ingest_error)?,
    );
    let text = format!(
        "将注销文档 {id} 的文件出处。涉及 {} 份资料，其中 {} 份有保留引用。\n         从这份资料收进模型词表的 {} 条词条将停用。\n         注销后无法从产品恢复。外部原文件及父容器内的字节保留。{}",
        plan.documents(),
        plan.retained(),
        dictionary.stopped(),
        stranded.text(),
    );
    params.document = id;
    params.project = Some(session.id.clone());
    Ok(Confirmation {
        text,
        params: serde_json::to_value(params).map_err(|_| confirmation_error())?,
    })
}

fn document_plan(
    session: &ProjectSession,
    selector: &str,
    pinned: bool,
) -> Result<
    (
        String,
        RemovalPlan,
        Stranded,
        extract::ModelDictionaryDeletion,
    ),
    IngestError,
> {
    session.db.read(|view| {
        let result = (|| {
            let id = ingest::search_resolve_document(view, selector)?;
            let plan = ingest::file_removal(view, &id)?;
            let dictionary = dictionary_deletion(view, &plan)?;
            let stranded = stranded(view, &plan)?;
            Ok((id, plan, stranded, dictionary))
        })();
        Ok(current_plan(result, pinned))
    })?
}

fn dictionary_deletion(
    view: &Query<'_>,
    plan: &RemovalPlan,
) -> Result<extract::ModelDictionaryDeletion, SqlError> {
    extract::plan_model_dictionary_deletion(
        view,
        plan.dispositions()
            .filter(|(_, visibility, _)| *visibility != DocumentVisibility::Current)
            .map(|(document, _, _)| document),
    )
}

fn stranded(view: &Query<'_>, plan: &RemovalPlan) -> Result<Stranded, SqlError> {
    let leaving = plan
        .dispositions()
        .filter(|(_, visibility, _)| *visibility != DocumentVisibility::Current)
        .map(|(document, _, _)| document.to_owned())
        .collect();
    Stranded::read(view, &leaving)
}

fn current_plan<T>(result: Result<T, IngestError>, pinned: bool) -> Result<T, IngestError> {
    match result {
        Err(
            IngestError::NotFound { .. }
            | IngestError::Usage { .. }
            | IngestError::Ambiguous { .. },
        ) if pinned => Err(plan_changed()),
        result => result,
    }
}

fn delete_document(
    engine: &Engine,
    params: DocDeleteParams,
) -> Result<Reply<DeleteResult>, CommandError> {
    local(engine)?;
    let (runtime, session) = write_session(
        engine,
        params.project.as_deref(),
        AuditAction::DocumentDelete,
    )?;
    let lock = mutation_lock(engine, &session, AuditAction::DocumentDelete)?;
    let run = || -> Result<_, IngestError> {
        let (id, plan, people, dictionary) =
            document_plan(&session, &params.document, params.if_plan.is_some())?;
        let stamp = pinned_document_plan(
            &session,
            &id,
            &plan,
            &people,
            &dictionary,
            params.if_plan.as_deref(),
        )?;
        let result = session.db.write(
            OpSpec::new(AuditAction::DocumentDelete, session.via).target(&id),
            |tx| {
                let view = tx.query_view();
                let plan = current_plan(ingest::file_removal(&view, &id), true)?;
                let dictionary = dictionary_deletion(&view, &plan)?;
                let people = stranded(&view, &plan)?;
                pinned_document_plan(&session, &id, &plan, &people, &dictionary, Some(&stamp))?;
                let mut result = apply(tx, &plan, true, &dictionary)?;
                result.document_id = Some(id.clone());
                (result.stranded, result.stranded_omitted) =
                    people.into_result(&tx.query_view())?;
                result.model_dictionary_stopped = Some(dictionary.stopped());
                result.model_dictionary_unknown = Some(dictionary.unknown);
                result.model_dictionary_notice =
                    extract::model_dictionary_unknown_sources(&tx.query_view(), &session.id)?;
                tx.set_detail(delete_detail(&result));
                Ok::<_, IngestError>(result)
            },
        )?;
        Ok(result)
    };
    let result = run().map_err(ingest_error)?;
    drop(lock);
    super::extract::maintain_graph(engine, &session, &runtime, false, None, None);
    Ok(Reply::ok(result))
}

pub(super) fn confirm_note(engine: &Engine, params: &Value) -> Result<Confirmation, CommandError> {
    let mut params: NoteDeleteParams = parse_confirmation(params)?;
    check_note(engine, &params.note)?;
    let (_, session) = write_session(engine, params.project.as_deref(), AuditAction::NoteDelete)?;
    let (plan, identity, people) = note_prompt(&session, &params).map_err(ingest_error)?;
    let stamp =
        plan_stamp(&session, "note", &params.note, &(&plan, &people)).map_err(ingest_error)?;
    params.if_plan = Some(pinned_plan(params.if_plan.as_deref(), stamp).map_err(ingest_error)?);
    let text = format!(
        "将注销笔记 {} 及其 {} 个版本。涉及 {} 份资料，其中 {} 份有其他保留引用。\n{}注销后无法从产品恢复。{}",
        params.note,
        plan.versions(),
        plan.plan.documents(),
        plan.plan.retained(),
        describe_note(&identity),
        people.text(),
    );
    params.project = Some(session.id.clone());
    Ok(Confirmation {
        text,
        params: serde_json::to_value(params).map_err(|_| confirmation_error())?,
    })
}

/// 计划与说明取自同一个读快照：确认文字写的就是计划戳固定下来的那一条。
fn note_prompt(
    session: &ProjectSession,
    params: &NoteDeleteParams,
) -> Result<(note::NoteRemoval, note::NoteIdentity, Stranded), IngestError> {
    session.db.read(|view| {
        let plan = note::note_removal(view, &params.note);
        Ok(match current_plan(plan, params.if_plan.is_some()) {
            Ok(plan) => {
                let people = stranded(view, &plan.plan)?;
                Ok((plan, note::identity(view, &params.note)?, people))
            }
            Err(error) => Err(error),
        })
    })?
}

/// 确认文字里说明是哪一条笔记（来源是不可信文本，转义后再写）。
fn describe_note(identity: &note::NoteIdentity) -> String {
    let mut text = String::new();
    if let Some(origin) = &identity.origin {
        let source = origin.source.as_deref().map_or_else(
            || "没有写来源".to_owned(),
            |source| format!("来源“{}”", crate::text::safe_display(source)),
        );
        text.push_str(&format!(
            "这一条：{source}，记于 {}，当前是第 {} 版。\n",
            // 命令行的回执写 UTC：写明是哪种时间，免得在不可恢复的一步上对不上。
            identity.local_time.as_deref().map_or_else(
                || format!("{}（UTC）", origin.recorded_at),
                |time| format!("{time}（本地时间）")
            ),
            origin.version,
        ));
    }
    if identity.same_body > 0 {
        text.push_str(&format!(
            "另有 {} 条正文相同的随手记不受影响。\n",
            identity.same_body
        ));
    }
    text
}

fn check_note(engine: &Engine, id: &str) -> Result<(), CommandError> {
    local(engine)?;
    if !is_uuid_v7(id) || id.len() != 36 {
        return Err(CommandError::usage("须提供完整的笔记 UUID"));
    }
    Ok(())
}

fn confirmation_error() -> CommandError {
    CommandError::new(ErrorCode::Internal, "确认参数无法序列化")
}

fn load_note_plan(
    session: &ProjectSession,
    params: &NoteDeleteParams,
) -> Result<(note::NoteRemoval, Stranded), IngestError> {
    session.db.read(|view| {
        let plan = current_plan(
            note::note_removal(view, &params.note),
            params.if_plan.is_some(),
        );
        Ok(match plan {
            Ok(plan) => {
                let people = stranded(view, &plan.plan)?;
                Ok((plan, people))
            }
            Err(error) => Err(error),
        })
    })?
}

pub(super) fn delete_note(
    engine: &Engine,
    params: NoteDeleteParams,
) -> Result<Reply<NoteDeleteResult>, CommandError> {
    check_note(engine, &params.note)?;
    let (runtime, session) =
        write_session(engine, params.project.as_deref(), AuditAction::NoteDelete)?;
    let lock = mutation_lock(engine, &session, AuditAction::NoteDelete)?;
    let run = || -> Result<_, IngestError> {
        let id = &params.note;
        let (plan, people) = load_note_plan(&session, &params)?;
        let stamp = pinned_plan(
            params.if_plan.as_deref(),
            plan_stamp(&session, "note", id, &(&plan, &people))?,
        )?;
        let deleted = session.db.write(
            OpSpec::new(AuditAction::NoteDelete, session.via).target(id),
            |tx| {
                let plan = current_plan(note::note_removal(&tx.query_view(), id), true)?;
                let people = stranded(&tx.query_view(), &plan.plan)?;
                let now = plan_stamp(&session, "note", id, &(&plan, &people))?;
                pinned_plan(Some(&stamp), now)?;
                let origin = note::current_origin(&tx.query_view(), id)?;
                let dictionary = dictionary_deletion(&tx.query_view(), &plan.plan)?;
                plan.retire(tx, id)?;
                let mut result = apply(tx, &plan.plan, false, &dictionary)?;
                result.note_id = Some(id.clone());
                (result.stranded, result.stranded_omitted) =
                    people.into_result(&tx.query_view())?;
                result.versions = plan.versions() as u64;
                tx.set_detail(delete_detail(&result));
                Ok::<_, IngestError>(NoteDeleteResult { result, origin })
            },
        )?;
        Ok(deleted)
    };
    let result = run().map_err(ingest_error)?;
    drop(lock);
    super::extract::maintain_graph(engine, &session, &runtime, false, None, None);
    Ok(Reply::ok(result))
}

fn delete_detail(result: &DeleteResult) -> AuditDetail {
    let detail = AuditDetail::new()
        .count("versions", result.versions)
        .count("provenances", result.provenances)
        .count("deleted", result.deleted)
        .count("retained", result.retained)
        .count("retained_for_note", result.retained_for_note)
        .count("gc_pending", result.gc_pending);
    if let (Some(stopped), Some(unknown)) = (
        result.model_dictionary_stopped,
        result.model_dictionary_unknown,
    ) {
        detail
            .count("model_dictionary_stopped", stopped)
            .count("model_dictionary_unknown", unknown)
    } else {
        detail
    }
}

pub(super) fn retire_for_edit(tx: &mut Tx<'_>, plan: &RemovalPlan) -> Result<(), SqlError> {
    let dictionary = dictionary_deletion(&tx.query_view(), plan)?;
    apply(tx, plan, false, &dictionary).map(|_| ())
}

fn apply(
    tx: &mut Tx<'_>,
    plan: &RemovalPlan,
    suppress_members: bool,
    dictionary: &extract::ModelDictionaryDeletion,
) -> Result<DeleteResult, SqlError> {
    dictionary.apply(tx)?;
    let mut result = DeleteResult {
        note_id: None,
        document_id: None,
        versions: 0,
        provenances: plan.apply(tx, suppress_members)?,
        deleted: 0,
        retained: 0,
        retained_for_note: 0,
        gc_pending: 0,
        model_dictionary_stopped: None,
        model_dictionary_unknown: None,
        model_dictionary_notice: None,
        stranded: Vec::new(),
        stranded_omitted: 0,
    };
    let removed_notes = plan.removed_note_origins();
    for (document, visibility, retained_for_note) in plan.dispositions() {
        result.retained_for_note += u64::from(retained_for_note);
        if visibility == DocumentVisibility::Current {
            result.retained += 1;
            let removed_note = removed_notes.contains(document);
            if removed_note && !note::is_note_document(&tx.query_view(), document)? {
                note::switch_model_source(tx, document, false)?;
            }
            let channels = if removed_note {
                &[search::Channel::Metadata, search::Channel::Note][..]
            } else {
                &[search::Channel::Metadata][..]
            };
            search::invalidate(tx, document, channels)?;
            crate::modules::navigation::refresh(tx, document, false)?;
            continue;
        }
        let was = ingest::document_visibility(&tx.query_view(), document)?;
        result.gc_pending += ingest::retire_visibility(tx, document, visibility)?;
        crate::modules::navigation::refresh(tx, document, false)?;
        if was == Some(DocumentVisibility::Current) {
            parse::retire_document(tx, document)?;
            search::invalidate(tx, document, &search::Channel::ALL)?;
            let scope = match visibility {
                DocumentVisibility::History => extract::RetirementScope::History,
                _ => extract::RetirementScope::Deleted,
            };
            extract::retire_document(tx, document, scope, &on_retirement)?;
        } else if visibility == DocumentVisibility::Deleted {
            graph::invalidate_removed_document(tx, document)?;
        }
        if visibility == DocumentVisibility::Deleted {
            result.deleted += 1;
        } else {
            result.retained += 1;
        }
    }
    Ok(result)
}

fn on_retirement(tx: &mut Tx<'_>, change: extract::FactChange<'_>) -> Result<(), SqlError> {
    match change {
        extract::FactChange::Published(event) => graph::invalidate_document(tx, event),
        extract::FactChange::Retired(event) => {
            llm::cancel_document(tx, event.document)?;
            match event.scope {
                extract::RetirementScope::History => {
                    graph::invalidate_historical_document(tx, event.document)
                }
                extract::RetirementScope::Deleted => {
                    graph::invalidate_removed_document(tx, event.document)
                }
                extract::RetirementScope::ParseGeneration(_) => Err(SqlError::row_shape(0)),
            }
        }
    }
}

fn gc(engine: &Engine, params: DocGcParams) -> Result<Reply<DocGcResult>, CommandError> {
    local(engine)?;
    if !params.dry_run {
        return Err(CommandError::usage("对象回收目前只支持 doc gc --dry-run"));
    }
    let limit = params.limit.unwrap_or(100);
    if !(1..=1000).contains(&limit) {
        return Err(CommandError::usage("--limit 必须在 1–1000 之间"));
    }
    let (_, session) = write_session(engine, params.project.as_deref(), AuditAction::ObjectGc)?;
    let _lock = mutation_lock(engine, &session, AuditAction::ObjectGc)?;
    let preview = || -> Result<_, DbError> {
        let op = session.db.begin_op(
            OpSpec::new(AuditAction::ObjectGc, session.via)
                .target(&session.id)
                .detail(AuditDetail::new().flag("dry_run", true)),
        )?;
        let counts = session.db.read(|view| {
            let candidates = ingest::gc_candidates(view, limit + 1)?;
            let mut reclaimable = 0;
            for document in candidates.iter().take(limit as usize) {
                if note::retained_version_ids(view, document, None, 1)?.is_empty() {
                    reclaimable += 1;
                }
            }
            Ok((
                candidates.len().min(limit as usize) as u64,
                reclaimable,
                candidates.len() > limit as usize,
            ))
        });
        let (scanned, reclaimable, more) = match counts {
            Ok(counts) => counts,
            Err(error) => {
                op.abort("gc_preview_failed")?;
                return Err(error);
            }
        };
        let op_id = op.id().to_owned();
        op.finish(
            AuditDetail::new()
                .flag("dry_run", true)
                .count("scanned", scanned)
                .count("reclaimable", reclaimable)
                .flag("more", more),
        )?;
        Ok(DocGcResult {
            op_id,
            dry_run: true,
            scanned,
            reclaimable,
            removed: 0,
            bytes_reclaimed: 0,
            skipped_busy: 0,
            failed: 0,
            more,
        })
    };
    preview().map(Reply::ok).map_err(fixed_error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::ingest::test_support::TestProject;

    fn ok(engine: &Engine, name: &str, params: Value) -> Value {
        let reply = engine
            .run_command(name, params)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(reply.error.is_none());
        reply.data
    }

    #[test]
    fn nte_003_log_003_edit_cas_reuses_content_and_gc_checks_retention() {
        let p = TestProject::new();
        let engine = p.env.engine();
        let original = "历史版本的资料";
        let added = ok(
            &engine,
            "note.add",
            json!({"text":original,"no_parse":true}),
        );
        let note = &added["note_id"];
        let doc = &added["document_id"];
        let versions = ok(&engine, "note.history", json!({"note":note}));
        let base = &versions["versions"][0]["version_id"];
        let edit = |base: &Value, text| json!({"note":note,"base_version":base,"text":text,"no_parse":true});
        assert_eq!(
            ok(&engine, "note.edit", edit(base, original))["unchanged"],
            true
        );
        let changed = ok(&engine, "note.edit", edit(base, "替代版本"));
        assert_ne!(changed["current_version_id"], *base);
        let stale = engine
            .run_command("note.edit", edit(base, "远端并发编辑"))
            .unwrap_err();
        assert_eq!(stale.code, ErrorCode::Conflict);
        assert_eq!(stale.message, "笔记已被修改，请基于最新版本编辑");
        assert!(stale.hint.is_none());
        assert_eq!(
            ok(&engine, "note.show", json!({"note":note,"version":base}))["window"]["text"],
            original
        );
        assert_eq!(
            engine
                .run_command("doc.show", json!({"document":doc}))
                .unwrap_err()
                .code,
            ErrorCode::NotFound
        );
        assert_eq!(
            ok(&engine, "doc.gc", json!({"dry_run":true}))["reclaimable"],
            0
        );
        let restored = ok(
            &engine,
            "note.edit",
            edit(&changed["current_version_id"], original),
        );
        assert_eq!(restored["document_id"], *doc);
        assert_ne!(restored["current_version_id"], *base);
        assert_eq!(
            ok(&engine, "doc.show", json!({"document":doc}))["document"]["document_id"],
            *doc
        );
        let deleted = ok(&engine, "note.delete", json!({"note":note,"yes":true}));
        assert_eq!(deleted["versions"], 3);
        assert_eq!(deleted["gc_pending"], 2);
        assert_eq!(
            engine
                .run_command("note.show", json!({"note":note,"version":base}))
                .unwrap_err()
                .code,
            ErrorCode::NotFound
        );
        let gc = ok(&engine, "doc.gc", json!({"dry_run":true,"limit":1}));
        assert_eq!(gc["reclaimable"], 1);
        assert_eq!(gc["more"], true);
        assert_eq!(gc["removed"], 0);
        let audit = crate::modules::audit::list_events(&p.session.db).unwrap();
        assert!(
            audit
                .iter()
                .any(|event| event.action == "note_edit" && event.outcome == "success")
        );
        assert!(
            audit
                .iter()
                .any(|event| event.action == "note_delete" && event.outcome == "success")
        );
    }

    /// 正文一字不差的几条随手记：各自的编号、来源与时间，按给的先后。
    fn same_body(engine: &Engine, sources: &[&str]) -> Vec<Value> {
        sources
            .iter()
            .map(|source| {
                ok(
                    engine,
                    "note.add",
                    json!({"text":"同样的交接正文","source":source,"on_duplicate":"append","no_parse":true}),
                )
            })
            .collect()
    }

    fn delete_prompt(engine: &Engine, note: &Value) -> Confirmation {
        let mut prompt = super::super::confirmation(engine, "note.delete", &json!({"note":note}))
            .unwrap()
            .unwrap();
        prompt.params["yes"] = json!(true);
        prompt
    }

    // 试用反馈 #356、#365：同一份资料下的每条笔记都带自己的批次、来源、时间与版本，回执也带。
    #[test]
    fn nte_003_every_note_of_a_document_carries_its_own_origin() {
        let p = TestProject::new();
        let engine = p.env.engine();
        let added = same_body(&engine, &["早班交接", "夜班交接", "夜班补记"]);
        let doc = &added[0]["document_id"];
        let shown = ok(&engine, "doc.show", json!({"document":doc}));
        let notes = shown["notes"].as_array().unwrap();
        assert_eq!(notes.len(), 3);
        let provenance = ok(&engine, "doc.provenance", json!({"document":doc}));
        for (item, source) in added.iter().zip(["早班交接", "夜班交接", "夜班补记"]) {
            let note = notes
                .iter()
                .find(|note| note["note_id"] == item["note_id"])
                .unwrap();
            let entry = provenance["provenance"]
                .as_array()
                .unwrap()
                .iter()
                .find(|entry| entry["provenance_id"] == item["provenance_id"])
                .unwrap();
            let origin = &note["origin"];
            assert_eq!(origin["source"], source);
            assert_eq!(origin["batch_id"], item["batch_id"]);
            assert_eq!(origin["recorded_at"], entry["imported_at"]);
            assert_eq!(origin["version"], 1);
            assert_eq!(origin["versions"], 1);
        }

        let night = &added[1]["note_id"];
        let base = &notes.iter().find(|note| note["note_id"] == *night).unwrap()["version_id"];
        let edited = ok(
            &engine,
            "note.edit",
            json!({"note":night,"base_version":base,"text":"夜班改过的正文","no_parse":true}),
        );
        assert_eq!(edited["origin"]["source"], "夜班交接");
        assert_eq!(edited["origin"]["version"], 2);
        assert_eq!(edited["origin"]["versions"], 2);
        let deleted = ok(&engine, "note.delete", json!({"note":night,"yes":true}));
        assert_eq!(deleted["origin"]["source"], "夜班交接");
        assert_eq!(
            deleted["origin"]["recorded_at"],
            edited["origin"]["recorded_at"]
        );
        assert_eq!(
            ok(&engine, "doc.show", json!({"document":doc}))["notes"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
    }

    // 试用反馈 #365：确认框写明是哪一条；确认之后别处改了就停下，不换成另一条。
    #[test]
    fn nte_003_sec_011_delete_prompt_names_the_note_and_stops_when_it_changed() {
        let p = TestProject::new();
        let engine = p.env.engine();
        let added = same_body(&engine, &["早班交接", "夜班交接"]);
        let night = &added[1]["note_id"];
        let prompt = delete_prompt(&engine, night);
        assert!(prompt.text.contains("夜班交接"), "{}", prompt.text);
        assert!(!prompt.text.contains("早班交接"), "{}", prompt.text);
        assert!(prompt.text.contains("第 1 版"), "{}", prompt.text);
        assert!(prompt.text.contains("（本地时间）"), "{}", prompt.text);
        assert!(
            prompt.text.contains("另有 1 条正文相同的随手记不受影响"),
            "{}",
            prompt.text
        );

        // 命令行又加了一条同正文的。
        same_body(&engine, &["夜班补记"]);
        let stale = engine
            .run_command("note.delete", prompt.params)
            .unwrap_err();
        assert_eq!(stale.code, ErrorCode::Conflict);

        // 那一条先被别处删了：不落到另一条上。
        let prompt = delete_prompt(&engine, night);
        ok(&engine, "note.delete", json!({"note":night,"yes":true}));
        assert!(engine.run_command("note.delete", prompt.params).is_err());
        let left = ok(
            &engine,
            "doc.show",
            json!({"document":added[0]["document_id"]}),
        );
        assert_eq!(left["notes"].as_array().unwrap().len(), 2);
    }

    // 重复提醒与“只提醒”：已有的每一条都列出来，没有新建就照实说，不让人把最早那条当成自己刚记的。
    #[test]
    fn nte_002_duplicate_reply_lists_every_existing_note() {
        let p = TestProject::new();
        let engine = p.env.engine();
        let added = same_body(&engine, &["早班交接", "夜班交接"]);
        assert!(added[0].get("existing_notes").is_none(), "头一条没有重复");
        let sources = |reply: &Value| -> Vec<(Value, Value)> {
            reply["existing_notes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|note| (note["note_id"].clone(), note["origin"]["source"].clone()))
                .collect()
        };
        assert_eq!(added[1]["created_note"], true);
        assert_eq!(
            sources(&added[1]),
            [(added[0]["note_id"].clone(), json!("早班交接"))],
            "不把刚记下的这条算进已有的"
        );
        let reminded = ok(
            &engine,
            "note.add",
            json!({"text":"同样的交接正文","source":"夜班补记","on_duplicate":"remind","no_parse":true}),
        );
        assert_eq!(reminded["created_note"], false);
        assert!(reminded.get("batch_id").is_none());
        assert_eq!(
            sources(&reminded),
            [
                (added[0]["note_id"].clone(), json!("早班交接")),
                (added[1]["note_id"].clone(), json!("夜班交接")),
            ]
        );
        assert_eq!(reminded["existing_notes_total"], 2);
        for note in reminded["existing_notes"].as_array().unwrap() {
            assert_eq!(note["state"], "current");
            assert!(note["origin"]["recorded_at"].is_string());
        }
    }

    // 注销过的正文再记一条：写明重新登记，删掉的那条不算“已有同样内容”的。
    #[test]
    fn nte_002_restored_note_does_not_list_the_retired_one() {
        for command in ["note.delete", "doc.delete"] {
            let p = TestProject::new();
            let engine = p.env.engine();
            let first = same_body(&engine, &["早班交接"]).remove(0);
            let target = if command == "note.delete" {
                json!({"note":first["note_id"],"yes":true})
            } else {
                json!({"document":first["document_id"],"yes":true})
            };
            ok(&engine, command, target);
            let again = same_body(&engine, &["夜班交接"]).remove(0);
            assert_eq!(again["created_note"], true, "{command}");
            assert_eq!(again["restored"], true, "{command}");
            assert!(again.get("existing_notes").is_none(), "{command}：{again}");
            assert!(again.get("existing_notes_total").is_none(), "{command}");
        }
    }

    // 同样的内容记过很多条：只列前 20 条，另给总数。
    #[test]
    fn nte_002_duplicate_reply_caps_the_list_and_reports_the_total() {
        let p = TestProject::new();
        let engine = p.env.engine();
        let sources: Vec<_> = (1..=22).map(|index| format!("第{index}班")).collect();
        let names: Vec<_> = sources.iter().map(String::as_str).collect();
        let added = same_body(&engine, &names);
        let last = added.last().unwrap();
        assert_eq!(last["existing_notes_total"], 21);
        let listed = last["existing_notes"].as_array().unwrap();
        assert_eq!(listed.len(), 20);
        for (note, source) in listed.iter().zip(&sources) {
            assert_eq!(note["origin"]["source"], source.as_str(), "先记下的在前");
        }
    }

    // 试用反馈 #357：侧栏的来源按全部还在用的出处计数，点进去的列表也要按同样的口径筛。
    #[test]
    fn sch_004_source_filter_matches_every_live_origin_like_the_facet() {
        let p = TestProject::new();
        let engine = p.env.engine();
        let added = same_body(&engine, &["早班交接", "夜班交接"]);
        let doc = &added[0]["document_id"];
        let total = |params: Value| ok(&engine, "doc.list", params)["page"]["total"].clone();
        ok(
            &engine,
            "doc.classify",
            json!({"documents":[doc],"tag":["合成"]}),
        );
        for source in ["早班交接", "夜班交接"] {
            // 两条查询路径：只有资料筛选的，与带导航筛选（标签）的。
            assert_eq!(total(json!({"source":source})), 1, "{source}");
            assert_eq!(
                total(json!({"source":source,"tag":["合成"]})),
                1,
                "{source}"
            );
            let facets = ok(
                &engine,
                "doc.facets",
                json!({"source":source,"facet":["source","format"]}),
            );
            assert_eq!(facets["total"], 1, "{source}");
            let values = facets["facets"][0]["values"].as_array().unwrap();
            assert_eq!(values.len(), 2, "来源分面不受自己的筛选影响");
            assert!(values.iter().all(|value| value["count"] == 1));
        }
        assert_eq!(total(json!({"source":"交接"})), 1, "两条都对得上也只列一次");
        assert_eq!(total(json!({"source":"午班"})), 0);
        ok(
            &engine,
            "note.delete",
            json!({"note":added[1]["note_id"],"yes":true}),
        );
        assert_eq!(total(json!({"source":"夜班"})), 0, "撤下的出处不再算");
        assert_eq!(total(json!({"source":"夜班","tag":["合成"]})), 0);
        assert_eq!(total(json!({"source":"早班"})), 1);
    }

    // 检索给的笔记编号只是同正文几条里的一条代表，不说明用户要的是哪条：界面不能拿它当选定的。
    #[test]
    fn nte_003_a_search_hit_represents_all_notes_with_the_same_body() {
        let p = TestProject::new();
        let engine = p.env.engine();
        let added = same_body(&engine, &["早班交接", "夜班交接"]);
        ok(&engine, "search.index-run", json!({}));
        let found = ok(&engine, "search.text", json!({"query":"交接正文"}));
        let hits: Vec<_> = found["hits"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|hit| hit["kind"] == "note_text")
            .collect();
        assert_eq!(hits.len(), 1, "两条笔记合成一处命中");
        assert_eq!(hits[0]["location"]["note_id"], added[0]["note_id"]);
        let shown = ok(
            &engine,
            "doc.show",
            json!({"document":hits[0]["document_id"]}),
        );
        assert_eq!(shown["notes"].as_array().unwrap().len(), 2);
    }

    // 试用反馈 #369：早班那条删了以后，资料的来源与时间都取还在用的那条。
    #[test]
    fn ing_006_first_source_and_time_come_from_the_same_live_origin() {
        let p = TestProject::new();
        let engine = p.env.engine();
        let added = same_body(&engine, &["早班交接", "夜班交接"]);
        let doc = &added[0]["document_id"];
        ok(
            &engine,
            "note.delete",
            json!({"note":added[0]["note_id"],"yes":true}),
        );
        let provenance = ok(&engine, "doc.provenance", json!({"document":doc}));
        let live = &provenance["provenance"][0];
        assert_eq!(live["source"], "夜班交接");
        for summary in [
            &ok(&engine, "doc.show", json!({"document":doc}))["document"],
            &ok(&engine, "doc.list", json!({}))["documents"][0],
        ] {
            assert_eq!(summary["first_source"], "夜班交接");
            assert_eq!(summary["first_imported_at"], live["imported_at"]);
        }
    }

    #[test]
    fn sec_011_doc_delete_revalidates_origins_and_keeps_a_shared_note() {
        let p = TestProject::new();
        let engine = p.env.engine();
        let body = "由文件和笔记共享的资料";
        let note = ok(&engine, "note.add", json!({"text":body,"no_parse":true}));
        let doc = &note["document_id"];
        let file = p.env.root().join("原始资料.txt");
        std::fs::write(&file, body).unwrap();
        let import = || {
            ok(
                &engine,
                "import",
                json!({"paths":[file],"no_parse":true,"on_duplicate":"append"}),
            )
        };
        let imported = import();
        let mut confirmation =
            super::super::confirmation(&engine, "doc.delete", &json!({"document":doc}))
                .unwrap()
                .unwrap();
        confirmation.params["yes"] = json!(true);
        import();
        let stale = engine
            .run_command("doc.delete", confirmation.params)
            .unwrap_err();
        assert_eq!(stale.code, ErrorCode::Conflict);
        assert_eq!(stale.message, "删除计划已变化，请重新预览后再确认");
        assert!(stale.hint.is_none());
        let result = ok(&engine, "doc.delete", json!({"document":doc,"yes":true}));
        assert_eq!(result["retained_for_note"], 1);
        assert_eq!(result["deleted"], 0);
        assert_eq!(result["gc_pending"], 0);
        assert_eq!(
            ok(&engine, "note.show", json!({"note":note["note_id"]}))["window"]["text"],
            body
        );
        assert_eq!(std::fs::read_to_string(file).unwrap(), body);
        let batch = ok(
            &engine,
            "batch.show",
            json!({"batch":imported["batch"]["batch_id"]}),
        );
        assert!(batch["batch"].get("roots").is_none());
        assert_eq!(batch["items"][0]["path"], "");

        assert_eq!(
            ok(&engine, "doc.gc", json!({"dry_run":true}))["reclaimable"],
            0
        );
    }

    #[test]
    fn grf_001_nte_003_lifecycle_commands_advance_projection_and_pending_reads_hide_evidence() {
        use std::time::Duration;

        use crate::modules::ingest::test_support::ids_of;
        use clairmap_contracts::entity::ProjectionState;
        use clairmap_contracts::ontology::EntityType;

        let p = TestProject::new();
        let engine = p.env.engine();
        let ids = ids_of(&p.session);
        let ip_id = |text| ids.entity_id(EntityType::Ip, 1, text).unwrap();
        let write = |name, params, budget| {
            graph::with_test_run_budget(budget, || ok(&engine, name, params))
        };
        let read = |name, params, via| {
            crate::commands::with_test_read_budget(None, || {
                p.env.engine().with_via(via).run_command(name, params)
            })
        };
        let old_ip = "198.51.100.42";
        let new_ip = "198.51.100.43";
        let note = ok(&engine, "note.add", json!({"text":old_ip,"no_parse":true}));
        let note_id = &note["note_id"];
        let history = ok(&engine, "note.history", json!({"note":note_id}));
        graph::stage_paragraphs(
            &p.session,
            note["document_id"].as_str().unwrap(),
            1,
            false,
            &[old_ip],
        );
        write("extract.run", json!({}), Duration::MAX);
        let old_id = ip_id(old_ip);
        assert_eq!(
            read("entity.show", json!({"id":old_id}), Via::Cli)
                .unwrap()
                .data["entity"]["id"],
            old_id
        );
        let edited = write(
            "note.edit",
            json!({
                "note":note_id,"base_version":history["versions"][0]["version_id"],
                "text":new_ip,"no_parse":true
            }),
            Duration::MAX,
        );
        let retired = read("entity.show", json!({"id":old_id}), Via::Cli).unwrap();
        assert_eq!(retired.data["projection"]["state"], "current");
        assert_eq!(retired.data["entity"]["retired"], true);

        graph::stage_paragraphs(
            &p.session,
            edited["document_id"].as_str().unwrap(),
            1,
            false,
            &[new_ip],
        );
        let import = |name, ip| {
            let file = p.env.root().join(name);
            std::fs::write(&file, ip).unwrap();
            let report = ok(&engine, "import", json!({"paths":[file],"no_parse":true}));
            let document = report["items"][0]["document_id"].as_str().unwrap();
            graph::stage_paragraphs(&p.session, document, 1, false, &[ip]);
            document.to_owned()
        };
        let file_ip = "198.51.100.44";
        let next_ip = "198.51.100.45";
        let file_doc = import("图谱测试.txt", file_ip);
        let next_doc = import("另一份图谱测试.txt", next_ip);
        write("extract.run", json!({}), Duration::MAX);
        let file_id = ip_id(file_ip);
        for id in [&file_id, &ip_id(new_ip), &ip_id(next_ip)] {
            assert!(
                read("entity.show", json!({"id":id}), Via::Cli)
                    .unwrap()
                    .data
                    .is_object()
            );
        }
        write(
            "note.delete",
            json!({"note":note_id,"yes":true}),
            Duration::MAX,
        );
        for id in [&old_id, &ip_id(new_ip)] {
            let absent = read("entity.show", json!({"id":id}), Via::Cli).unwrap_err();
            assert_eq!(absent.code, ErrorCode::NotFound);
        }

        write(
            "doc.delete",
            json!({"document":file_doc,"yes":true}),
            Duration::ZERO,
        );
        for (name, id, via) in [
            ("entity.show", file_id.as_str(), Via::Cli),
            ("entity.show", file_id.as_str(), Via::Gui),
            (
                "relation.show",
                "rel_0123456789abcdef0123456789abcdef",
                Via::Cli,
            ),
        ] {
            let pending = read(name, json!({"id":id}), via).unwrap();
            assert!(pending.error.is_none() && pending.data.is_null());
            assert_eq!(pending.projection.unwrap().state, ProjectionState::Pending);
        }

        // 下一份文件删除的维护也会收尾预算为零时留下的待办。
        write(
            "doc.delete",
            json!({"document":next_doc,"yes":true}),
            Duration::MAX,
        );
        for id in [&file_id, &ip_id(next_ip)] {
            let absent = read("entity.show", json!({"id":id}), Via::Cli).unwrap_err();
            assert_eq!(absent.code, ErrorCode::NotFound);
        }
    }
}
