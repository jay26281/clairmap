//! 计算出处退出的有界闭包。保留性由仍可达的出处与活笔记引用分别决定。

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::infra::db::{Query, SqlError, Tx};
use crate::modules::{note, search};

use super::store::lifecycle::{self as store, Origin};
use super::{DocumentVisibility, IngestError};

const MAX_DOCUMENTS: usize = 10_000;
const MAX_ORIGINS: usize = 50_000;

fn oversize() -> IngestError {
    IngestError::Conflict {
        reason: "受影响的资料或出处超出单次删除上限",
    }
}

#[derive(serde::Serialize)]
pub(crate) struct RemovalPlan {
    origins: BTreeMap<String, Origin>,
    explicit: BTreeSet<String>,
    /// 计划戳也绑定保留出处的修订与笔记版本集合。
    inputs: BTreeMap<String, Vec<Origin>>,
    documents: BTreeMap<String, (bool, Vec<String>)>,
}

impl RemovalPlan {
    pub(crate) fn documents(&self) -> usize {
        self.documents.len()
    }

    pub(crate) fn retained(&self) -> usize {
        self.documents
            .values()
            .filter(|(live, versions)| *live || !versions.is_empty())
            .count()
    }

    pub(crate) fn removed_note_origins(&self) -> BTreeSet<&str> {
        self.origins
            .values()
            .filter(|origin| origin.method == "note")
            .map(|origin| origin.document.as_str())
            .collect()
    }

    pub(crate) fn apply(&self, tx: &mut Tx<'_>, suppress: bool) -> Result<u64, SqlError> {
        let mut count = 0;
        for origin in self.origins.values() {
            if suppress && self.explicit.contains(&origin.id) && origin.method == "member" {
                store::suppress_member(tx, origin)?;
            }
            count += u64::from(store::retire_origin(tx, &origin.id)?);
            if origin.method == "member"
                && let Some(parent) = &origin.parent
            {
                search::invalidate(tx, parent, &[search::Channel::Ir])?;
            }
        }
        Ok(count)
    }

    pub(crate) fn dispositions(&self) -> impl Iterator<Item = (&str, DocumentVisibility, bool)> {
        self.documents.iter().map(|(document, (live, versions))| {
            let retained = !versions.is_empty();
            let state = if *live {
                DocumentVisibility::Current
            } else if retained {
                DocumentVisibility::History
            } else {
                DocumentVisibility::Deleted
            };
            (document.as_str(), state, retained)
        })
    }
}

/// 对显式选择的文件出处，先冻结根的全部活文件出处，再求下级闭包。
pub(crate) fn file_removal(view: &Query<'_>, root: &str) -> Result<RemovalPlan, IngestError> {
    let origins = store::origins(view, root, false, (MAX_ORIGINS + 1) as u32)?;
    if origins.len() > MAX_ORIGINS {
        return Err(oversize());
    }
    let explicit: BTreeSet<_> = origins
        .into_iter()
        .filter(|o| o.method != "note")
        .map(|o| o.id)
        .collect();
    if explicit.is_empty() {
        return Err(IngestError::Usage {
            reason: "文档没有活文件出处，笔记请用 note delete",
        });
    }
    removal_plan(view, [root.to_owned()].into(), explicit, None)
}

/// 显式撤下部分出处后，从独立出处正向求可达。向上核验闭包外父链，环不能靠环内的互指自保。
pub(crate) fn removal_plan(
    view: &Query<'_>,
    mut affected: BTreeSet<String>,
    explicit: BTreeSet<String>,
    removed_note: Option<&str>,
) -> Result<RemovalPlan, IngestError> {
    let mut work: VecDeque<_> = affected.iter().cloned().collect();
    let mut edges = 0;
    while let Some(parent) = work.pop_front() {
        for origin in page(view, &parent, true, &mut edges)? {
            if affected.insert(origin.document.clone()) {
                work.push_back(origin.document);
            }
        }
        if affected.len() > MAX_DOCUMENTS {
            return Err(oversize());
        }
    }

    let mut inputs = BTreeMap::new();
    let mut scanned = affected.clone();
    let mut work: VecDeque<_> = affected.iter().cloned().collect();
    let mut next: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut live = BTreeSet::new();
    while let Some(document) = work.pop_front() {
        let origins = page(view, &document, false, &mut edges)?;
        for origin in &origins {
            if explicit.contains(&origin.id) {
                continue;
            }
            if let Some(parent) = &origin.parent {
                if scanned.insert(parent.clone()) {
                    work.push_back(parent.clone());
                }
                next.entry(parent.clone())
                    .or_default()
                    .push(document.clone());
            } else {
                live.insert(document.clone());
            }
        }
        inputs.insert(document, origins);
        if scanned.len() > MAX_DOCUMENTS {
            return Err(oversize());
        }
    }

    let mut work: VecDeque<_> = live.iter().cloned().collect();
    while let Some(parent) = work.pop_front() {
        for child in next.remove(&parent).into_iter().flatten() {
            if live.insert(child.clone()) {
                work.push_back(child);
            }
        }
    }
    let mut origins = BTreeMap::new();
    let mut documents = BTreeMap::new();
    for document in affected {
        let mut touched = false;
        for origin in &inputs[&document] {
            if explicit.contains(&origin.id)
                || origin
                    .parent
                    .as_ref()
                    .is_some_and(|parent| !live.contains(parent))
            {
                touched = true;
                origins.insert(origin.id.clone(), origin.clone());
            }
        }
        // 已退役的笔记版本没有活出处，仍可能是对象的最后一个保留引用。
        if touched || removed_note.is_some() {
            let retained = note::retained_version_ids(
                view,
                &document,
                removed_note,
                (MAX_ORIGINS - edges + 1) as u32,
            )?;
            edges += retained.len();
            if edges > MAX_ORIGINS {
                return Err(oversize());
            }
            documents.insert(document.clone(), (live.contains(&document), retained));
        }
    }
    Ok(RemovalPlan {
        origins,
        explicit,
        inputs,
        documents,
    })
}

fn page(
    view: &Query<'_>,
    document: &str,
    children: bool,
    edges: &mut usize,
) -> Result<Vec<Origin>, IngestError> {
    let rows = store::origins(view, document, children, (MAX_ORIGINS - *edges + 1) as u32)?;
    *edges += rows.len();
    if *edges > MAX_ORIGINS {
        return Err(oversize());
    }
    Ok(rows)
}

/// 先写入资料事实，再由编排层撤下依赖这些事实的派生。
pub(crate) fn retire_visibility(
    tx: &mut Tx<'_>,
    document: &str,
    visibility: DocumentVisibility,
) -> Result<u64, SqlError> {
    store::set_visibility(tx, document, visibility)?;
    crate::modules::rsk::enqueue_document(tx, document, "visibility")?;
    // 注销与改掉随手记都算用户让这份内容离开。
    crate::modules::rsk::forget_document(tx, document)?;
    if visibility == DocumentVisibility::Deleted {
        store::set_deleted(tx, document, true)?;
        return store::queue_gc(tx, document);
    }
    Ok(0)
}

pub(crate) fn restore_on_new_origin(tx: &mut Tx<'_>, doc: &str) -> Result<bool, SqlError> {
    if !matches!(
        super::document_visibility(&tx.query_view(), doc)?,
        Some(DocumentVisibility::History | DocumentVisibility::Deleted)
    ) {
        return Ok(false);
    }
    store::set_deleted(tx, doc, false)?;
    store::set_visibility(tx, doc, DocumentVisibility::Current)?;
    store::cancel_gc(tx, doc)?;
    crate::modules::graph::restore_historical_document(tx, doc)?;
    search::invalidate(tx, doc, &search::Channel::ALL)?;
    Ok(true)
}

pub(crate) fn gc_candidates(view: &Query<'_>, limit: u32) -> Result<Vec<String>, SqlError> {
    store::gc_candidates(view, limit)
}

pub(crate) fn quota_document_len(
    view: &Query<'_>,
    document: &str,
) -> Result<Option<u64>, SqlError> {
    store::quota_document_len(view, document)
}

pub(crate) fn advance_epoch(tx: &mut Tx<'_>, document: &str) -> Result<(), SqlError> {
    store::set_visibility(tx, document, DocumentVisibility::Current)
}
