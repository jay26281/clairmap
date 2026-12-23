//! 记录 ext@3 自动停用的词条修订，供升级提示和有审计的撤回操作共用。

use clairmap_contracts::dictionary::{DictEntry, Dictionary};
use clairmap_contracts::llm_cmd::LlmModelDictionaryUpgrade;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

use super::{
    MODEL_DICTIONARIES, MODEL_DICTIONARY_SOURCE_VERSION, MODEL_TERM_LIMIT, model_dictionary,
    model_dictionary_revoked, model_term_key, read_model_dictionary, store, write_model_dictionary,
};
use crate::infra::db::{AuditDetail, Query, SqlError, Tx, has_migration, meta_get, meta_set};

const KEY: &str = "ext.model_dictionary_upgrade_stop";

#[derive(Serialize, Deserialize)]
struct UpgradeStop {
    stopped: u64,
    revision: i64,
    client: String,
}

pub(super) fn record(tx: &mut Tx<'_>, stopped: u64) -> Result<(), SqlError> {
    if stopped > 0 {
        let value = serde_json::to_string(&UpgradeStop {
            stopped,
            revision: tx.hlc_packed(),
            client: tx.client_id().to_owned(),
        })
        .map_err(|_| SqlError::row_shape(0))?;
        meta_set(tx, KEY, &value)?;
        tx.merge_detail(AuditDetail::new().count("model_dictionary_stopped", stopped));
    }
    Ok(())
}

fn read(view: &Query<'_>) -> Result<Option<UpgradeStop>, SqlError> {
    if !has_migration(view, "ext", MODEL_DICTIONARY_SOURCE_VERSION)? {
        return Ok(None);
    }
    meta_get(view, KEY)?
        .map(|value| serde_json::from_str(&value).map_err(|_| SqlError::row_shape(0)))
        .transpose()
}

pub(crate) fn model_dictionary_upgrade_notice(
    view: &Query<'_>,
    project_id: &str,
) -> Result<Option<LlmModelDictionaryUpgrade>, SqlError> {
    let Some(stop) = read(view)? else {
        return Ok(None);
    };
    let plan = plan(view, &stop)?;
    let mut remaining = 0;
    for spec in MODEL_DICTIONARIES {
        let enabled: BTreeSet<_> = read_model_dictionary(view, spec)?
            .into_iter()
            .flat_map(|(dictionary, _)| dictionary.entries)
            .filter_map(|entry| model_term_key(&entry.key))
            .collect();
        remaining += store::upgrade_stop_notice_keys(view, spec.1, stop.revision, &stop.client)?
            .into_iter()
            .filter(|key| !enabled.contains(key))
            .count() as u64;
    }
    Ok(Some(LlmModelDictionaryUpgrade::new(
        stop.stopped,
        remaining,
        plan.restoring().count() as u64,
        project_id,
    )))
}

pub(crate) fn model_dictionary_upgrade_receipt(
    view: &Query<'_>,
    project_id: &str,
) -> Result<Option<clairmap_contracts::cli::CommandAdvice>, SqlError> {
    Ok(read(view)?.map(|stop| LlmModelDictionaryUpgrade::first_advice(stop.stopped, project_id)))
}

#[derive(Default)]
pub(crate) struct ModelDictionaryUpgradeUndo {
    dictionaries: Vec<RestoreDictionary>,
}

struct RestoreDictionary {
    dictionary: Dictionary,
    terms: Vec<(String, String)>,
}

impl ModelDictionaryUpgradeUndo {
    pub(crate) fn restoring(&self) -> impl Iterator<Item = (&str, &str)> {
        self.dictionaries.iter().flat_map(|item| {
            item.terms
                .iter()
                .map(|(key, _)| (item.dictionary.id.as_str(), key.as_str()))
        })
    }

    pub(crate) fn apply(self, tx: &mut Tx<'_>) -> Result<u64, SqlError> {
        super::require_project(tx)?;
        let restored = self.restoring().count() as u64;
        for mut item in self.dictionaries {
            for (key, text) in item.terms {
                store::upsert_model_source(tx, &item.dictionary.id, &key, &text, "", false)?;
                item.dictionary.entries.push(DictEntry {
                    key: text,
                    value: None,
                    attributes: Vec::new(),
                });
            }
            item.dictionary
                .entries
                .sort_by_cached_key(|entry| model_term_key(&entry.key));
            write_model_dictionary(tx, &item.dictionary)?;
        }
        Ok(restored)
    }
}

pub(crate) fn plan_model_dictionary_upgrade_undo(
    view: &Query<'_>,
) -> Result<ModelDictionaryUpgradeUndo, SqlError> {
    let Some(stop) = read(view)? else {
        return Ok(ModelDictionaryUpgradeUndo::default());
    };
    plan(view, &stop)
}

fn plan(view: &Query<'_>, stop: &UpgradeStop) -> Result<ModelDictionaryUpgradeUndo, SqlError> {
    let mut undo = ModelDictionaryUpgradeUndo::default();
    if model_dictionary_revoked(view)? {
        return Ok(undo);
    }
    for (kind, id, name) in MODEL_DICTIONARIES {
        let dictionary = read_model_dictionary(view, (kind, id, name))?.map_or_else(
            || model_dictionary(id, name, Some(kind), Vec::new()),
            |(dictionary, _)| dictionary,
        );
        // 不挤出升级后已在用的词条。
        let mut terms = store::upgrade_stopped_model_terms(
            view,
            id,
            stop.revision,
            &stop.client,
            MODEL_TERM_LIMIT - dictionary.entries.len(),
        )?;
        let active_keys: BTreeSet<_> = dictionary
            .entries
            .iter()
            .filter_map(|entry| model_term_key(&entry.key))
            .collect();
        terms.retain(|(key, text)| {
            !active_keys.contains(key) && model_term_key(text).as_deref() == Some(key.as_str())
        });
        if !terms.is_empty() {
            undo.dictionaries
                .push(RestoreDictionary { dictionary, terms });
        }
    }
    Ok(undo)
}
