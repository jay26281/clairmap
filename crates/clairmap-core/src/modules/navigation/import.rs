//! 在导入组提交前批量维护摘要。已登记的出处与派生数据一起提交。

use std::collections::{BTreeMap, HashSet};

use clairmap_contracts::navigation::FormatGroup;

use super::{available, code, file_extension, origin_facets, refresh, store};
use crate::infra::db::{SqlError, Tx};
use crate::infra::jobs::{self, TaskState};
use crate::modules::ingest;

#[derive(Default)]
struct Change {
    new_document: bool,
    rebuild: bool,
}

/// 只收集确实写入了出处的文档，同一组内一份文档只处理一次。
pub(crate) struct ImportOrigins {
    classified_batch: bool,
    documents: BTreeMap<String, Change>,
}

impl ImportOrigins {
    pub(crate) fn new(classified_batch: bool) -> Self {
        Self {
            classified_batch,
            documents: BTreeMap::new(),
        }
    }

    pub(crate) fn classified_batch(&self) -> bool {
        self.classified_batch
    }

    pub(crate) fn record(&mut self, document: &str, new_document: bool, rebuild: bool) {
        let change = self.documents.entry(document.to_owned()).or_default();
        change.new_document |= new_document;
        change.rebuild |= rebuild || self.classified_batch;
    }

    pub(crate) fn refresh(self, tx: &mut Tx<'_>) -> Result<(), SqlError> {
        let view = tx.query_view();
        if self.documents.is_empty() || !available(&view)? {
            return Ok(());
        }
        #[cfg(test)]
        super::IMPORT_REFRESHES.with(|count| count.set(count.get() + 1));
        let pristine = store::pristine(&view)?;
        let ids: Vec<_> = self
            .documents
            .iter()
            .filter(|(_, change)| !change.rebuild)
            .map(|(id, _)| id.clone())
            .collect();
        let selection = store::import_json(&ids)?;
        let mut documents = ingest::navigation_import_documents(&view, &selection)?;
        let existing = store::import_summaries(&view, &selection)?;
        let unprocessed: HashSet<_> = jobs::latest_tasks(&view, &ids)?
            .into_iter()
            .filter(|task| {
                task.generation == 0 && task.attempts == 0 && task.state == TaskState::Queued
            })
            .map(|task| task.subject_id)
            .collect();
        let project = tx.project_id().unwrap_or_default().to_owned();
        let mut summaries = Vec::new();
        let mut directories = BTreeMap::new();
        let mut terms = BTreeMap::new();
        let mut existing_terms = Vec::new();
        for (id, change) in self.documents {
            let Some(document) = documents.remove(&id).filter(|_| unprocessed.contains(&id)) else {
                refresh(tx, &id, false)?;
                continue;
            };
            let first = &document.origins[0];
            let name = first.name.as_deref().unwrap_or_default();
            let source = first.source.as_deref().unwrap_or_default();
            let note = first.method == "note";
            let kind = if note { "note" } else { "file" };
            match existing.get(&id) {
                None if change.new_document => {
                    // 新文档刚入初代队列，且本组没有应用批次分类。
                    let extension = file_extension(name);
                    let format = if note {
                        FormatGroup::Note
                    } else {
                        FormatGroup::of_extension(if extension.is_empty() {
                            name
                        } else {
                            &extension
                        })
                    };
                    summaries.push(store::ImportSummary {
                        document: id.clone(),
                        created_hlc: document.created_hlc,
                        size: document.size,
                        kind,
                        format: code(format),
                        extension,
                        name: name.to_owned(),
                        source: source.to_owned(),
                    });
                }
                Some(summary) if !change.new_document && summary.matches(kind, name, source) => {
                    // 首次出处展示字段不变，这次只需要更新从所有活出处得出的分面。
                    existing_terms.push(id.clone());
                }
                _ => {
                    refresh(tx, &id, false)?;
                    continue;
                }
            }
            let (found, origin_terms) = origin_facets(&project, document.origins);
            for directory in found {
                directories.entry(directory.id.clone()).or_insert(directory);
            }
            terms.insert(id, origin_terms);
        }
        store::write_import_docs(tx, &summaries)?;
        store::write_import_directories(tx, directories.values())?;
        store::write_import_terms(tx, terms, &existing_terms)?;
        if pristine
            && store::count(&tx.query_view())?
                == ingest::search_document_count_after(&tx.query_view(), "")?
        {
            store::advance(tx, "", true)?;
        }
        Ok(())
    }
}
