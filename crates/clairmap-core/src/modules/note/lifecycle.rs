//! 追加版本与删除笔记的事务边界。

use clairmap_contracts::audit::AuditAction;
use clairmap_contracts::ingest::DuplicatePolicy;
use clairmap_contracts::note::NoteEditResult;

use crate::infra::db::{AuditDetail, OpSpec, Query, SqlError, Tx};
use crate::infra::ids::{HmacIds, uuid_v7};
use crate::infra::jobs::{self, JobKind};
use crate::modules::ingest::{self, ContentContext, IngestError, ProvenanceKind, RemovalPlan};
use crate::modules::{parse, project::ProjectSession, search};

use super::{NoteError, store};

type Retire = fn(&mut Tx<'_>, &RemovalPlan) -> Result<(), SqlError>;

pub(crate) fn edit_note(
    session: &ProjectSession,
    note: &str,
    base: &str,
    text: &str,
    retire: Retire,
) -> Result<NoteEditResult, NoteError> {
    super::add::validate_body(text)?;
    let ids = HmacIds::new(session.keys.id_key());
    let initial = session.db.read(|view| Ok(current(view, note)))??;
    if initial.version_id != base {
        return Err(stale_base().into());
    }
    let prepared = ingest::prepare_bytes(session, text.as_bytes())?;
    let hash = ingest::sha256_hex(&prepared.sha256);
    let result = session.db.write(
        OpSpec::new(AuditAction::NoteEdit, session.via).target(note),
        |tx| -> Result<_, NoteError> {
            let view = tx.query_view();
            let prior = current(&view, note)?;
            if prior.version_id != base {
                return Err(stale_base().into());
            }
            let origin =
                ingest::search_provenance(&view, &prior.document_id, &prior.provenance_id)?
                    .filter(|origin| origin.note)
                    .ok_or_else(|| SqlError::row_shape(0))?;
            let unchanged = prepared.document_id == prior.document_id;
            let version_id = if unchanged {
                prior.version_id.clone()
            } else {
                let had_note = super::is_note_document(&view, &prepared.document_id)?;
                let recorded = ingest::record_content(
                    tx,
                    &prepared,
                    &ContentContext {
                        on_duplicate: DuplicatePolicy::Append,
                        source: origin.source.as_deref(),
                        kind: ProvenanceKind::Note {
                            note_id: note,
                            ids: &ids,
                        },
                    },
                )?;
                let provenance = recorded
                    .provenance_id
                    .ok_or_else(|| SqlError::row_shape(0))?;
                let version = uuid_v7()?;
                store::insert_version(tx, note, &version, &prepared.document_id, &provenance)?;
                let plan = ingest::removal_plan(
                    &tx.query_view(),
                    [prior.document_id.clone()].into(),
                    [prior.provenance_id].into(),
                    None,
                )?;
                retire(tx, &plan)?;
                if !had_note {
                    switch_model_source(tx, &prepared.document_id, true)?;
                }
                if parse::current_ir(&tx.query_view(), &prepared.document_id)?.is_some() {
                    jobs::enqueue_next(tx, JobKind::Extract, &prepared.document_id)?;
                }
                search::invalidate(tx, &prepared.document_id, &[search::Channel::Note])?;
                version
            };
            tx.set_detail(
                AuditDetail::new()
                    .id("previous_version_id", base)
                    .id("current_version_id", &version_id)
                    .flag("unchanged", unchanged),
            );
            Ok(NoteEditResult {
                note_id: note.to_owned(),
                previous_version_id: base.to_owned(),
                current_version_id: version_id,
                document_id: prepared.document_id.clone(),
                content_sha256: hash,
                unchanged,
                origin: super::read::current_origin(&tx.query_view(), note)?,
                parse: None,
            })
        },
    )?;
    Ok(result)
}

fn stale_base() -> IngestError {
    IngestError::Conflict {
        reason: "笔记已被修改，请基于最新版本编辑",
    }
}

fn current(view: &Query<'_>, note: &str) -> Result<store::VersionFacts, IngestError> {
    store::current_version(view, note)?.ok_or(IngestError::NotFound { what: "笔记" })
}

#[derive(serde::Serialize)]
pub(crate) struct NoteRemoval {
    versions: Vec<(String, String, String)>,
    pub(crate) plan: RemovalPlan,
}

impl NoteRemoval {
    pub(crate) fn versions(&self) -> usize {
        self.versions.len()
    }

    pub(crate) fn retire(&self, tx: &mut Tx<'_>, note: &str) -> Result<(), SqlError> {
        store::retire_note(tx, note)
    }
}

pub(crate) fn note_removal(view: &Query<'_>, note: &str) -> Result<NoteRemoval, IngestError> {
    current(view, note)?;
    const MAX_VERSIONS: u32 = 50_000;
    let versions = store::version_page(view, note, None, MAX_VERSIONS + 1)?;
    if versions.len() > MAX_VERSIONS as usize {
        return Err(IngestError::Conflict {
            reason: "笔记的版本数超出单次删除上限",
        });
    }
    let versions: Vec<_> = versions
        .into_iter()
        .map(|version| {
            (
                version.version_id,
                version.document_id,
                version.provenance_id,
            )
        })
        .collect();
    let plan = ingest::removal_plan(
        view,
        versions.iter().map(|(_, doc, _)| doc.clone()).collect(),
        versions
            .iter()
            .map(|(_, _, origin)| origin.clone())
            .collect(),
        Some(note),
    )?;
    Ok(NoteRemoval { versions, plan })
}

pub(crate) fn retained_version_ids(
    view: &Query<'_>,
    document: &str,
    except: Option<&str>,
    limit: u32,
) -> Result<Vec<String>, SqlError> {
    store::retained_version_ids(view, document, except, limit)
}

/// 同一内容在文件与当前笔记之间切换，旧模型结果须重新证明归属。
pub(crate) fn switch_model_source(
    tx: &mut Tx<'_>,
    document: &str,
    is_note: bool,
) -> Result<(), SqlError> {
    use crate::modules::{extract, graph, llm};
    extract::plan_model_dictionary_deletion(&tx.query_view(), std::iter::once(document))?
        .apply(tx)?;
    ingest::advance_epoch(tx, document)?;
    llm::cancel_document(tx, document)?;
    if extract::retire_previous_model_source(tx, document, is_note)? {
        graph::invalidate_source_change(tx, document)?;
    }
    Ok(())
}
