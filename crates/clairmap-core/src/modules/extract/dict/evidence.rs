//! 根据旧库留下的模型痕迹决定每份资料需要哪套证据。只要有一份缺证，升级不自动停词。

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Bound::{Excluded, Unbounded},
};

use clairmap_contracts::llm_cmd::MODEL_DICTIONARY_EVIDENCE_INCOMPLETE;
use serde::{Deserialize, Serialize};

use super::store;
use crate::{
    infra::db::{AuditDetail, Query, SqlError, Tx, meta_get, meta_set},
    modules::{
        ingest,
        llm::{self, LegacyAnalysisPath},
        parse,
    },
};

const EVIDENCE_KEY: &str = "ext.model_dictionary_missing_evidence";

#[derive(Default, Serialize, Deserialize)]
struct Missing {
    parse_summary: usize,
    parse_task: usize,
    classification: usize,
    collection: usize,
}

impl Missing {
    fn complete(&self) -> bool {
        self.parse_summary == 0
            && self.parse_task == 0
            && self.classification == 0
            && self.collection == 0
    }

    fn audit_counts(&self, model: bool, body: bool) -> Vec<(&'static str, usize)> {
        let mut counts = vec![
            ("parse_summary", self.parse_summary),
            ("parse_task", self.parse_task),
        ];
        if body {
            counts.push(("classification", self.classification));
        }
        if model {
            counts.push(("collection", self.collection));
        }
        counts
    }

    fn message(&self, model: bool, body: bool) -> String {
        let mut message = format!(
            "缺解析摘要 {} 份、解析任务 {} 份",
            self.parse_summary, self.parse_task
        );
        if body {
            message.push_str(&format!("、分类结果 {} 份", self.classification));
        }
        if model {
            message.push_str(&format!("、收词任务 {} 份", self.collection));
        }
        message
    }
}

#[derive(Default, Serialize, Deserialize)]
struct MissingByPath {
    body: Missing,
    header: Missing,
    unanalysed: Missing,
}

impl MissingByPath {
    fn paths(&self) -> [(&'static str, &'static str, &Missing, bool, bool); 3] {
        [
            ("missing_body", "正文路径", &self.body, true, true),
            ("missing_header", "表头路径", &self.header, true, false),
            (
                "missing_unanalysed",
                "未走模型分析路径",
                &self.unanalysed,
                false,
                false,
            ),
        ]
    }

    fn audit(&self, mut detail: AuditDetail) -> AuditDetail {
        for (key, _, missing, model, body) in self.paths() {
            if !missing.complete() {
                detail = detail.counts(key, &missing.audit_counts(model, body));
            }
        }
        detail
            .count(
                "missing_parse_summary",
                (self.body.parse_summary
                    + self.header.parse_summary
                    + self.unanalysed.parse_summary) as u64,
            )
            .count(
                "missing_parse_task",
                (self.body.parse_task + self.header.parse_task + self.unanalysed.parse_task) as u64,
            )
            .count("missing_classification", self.body.classification as u64)
            .count(
                "missing_collection",
                (self.body.collection + self.header.collection) as u64,
            )
    }

    fn message(&self) -> String {
        let mut message = format!("{MODEL_DICTIONARY_EVIDENCE_INCOMPLETE}。");
        for (_, label, missing, model, body) in self.paths() {
            if !missing.complete() {
                message.push_str(label);
                message.push_str(&missing.message(model, body));
                message.push('。');
            }
        }
        message
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum StoredMissing {
    ByPath(MissingByPath),
    BeforePathSplit(Missing),
}

pub(super) fn notice(view: &Query<'_>) -> Result<Option<String>, SqlError> {
    let Some(value) = meta_get(view, EVIDENCE_KEY)? else {
        return Ok(None);
    };
    let stored = serde_json::from_str(&value).map_err(|_| SqlError::row_shape(0))?;
    Ok(Some(match stored {
        StoredMissing::ByPath(missing) => missing.message(),
        StoredMissing::BeforePathSplit(missing) => format!(
            "{MODEL_DICTIONARY_EVIDENCE_INCOMPLETE}。{}。",
            missing.message(true, true),
        ),
    }))
}

pub(super) struct LegacyEvidence {
    model_paths: BTreeMap<String, LegacyAnalysisPath>,
    missing: MissingByPath,
}

impl LegacyEvidence {
    pub(super) fn complete(&self) -> bool {
        self.missing
            .paths()
            .iter()
            .all(|(_, _, count, _, _)| count.complete())
    }

    pub(super) fn path(&self, document: &str) -> Option<LegacyAnalysisPath> {
        self.model_paths.get(document).copied()
    }

    pub(super) fn modelled_documents_after(&self, after: &str) -> impl Iterator<Item = &String> {
        self.model_paths
            .range::<str, _>((Excluded(after), Unbounded))
            .map(|(document, _)| document)
    }

    pub(super) fn record(&self, tx: &mut Tx<'_>) -> Result<(), SqlError> {
        let complete = self.complete();
        let mut detail = AuditDetail::new().label(
            "model_dictionary_evidence",
            if complete { "complete" } else { "incomplete" },
        );
        if !complete {
            let value = serde_json::to_string(&self.missing).map_err(|_| SqlError::row_shape(0))?;
            meta_set(tx, EVIDENCE_KEY, &value)?;
            detail = self
                .missing
                .audit(detail.model_dictionary_evidence_incomplete());
        }
        tx.merge_detail(detail);
        Ok(())
    }
}

/// 一次核对整个项目。保留正文优先级，三条路径都独立核实解析产物和完成记录。
pub(super) fn legacy_evidence_gate(view: &Query<'_>) -> Result<LegacyEvidence, SqlError> {
    use LegacyAnalysisPath::{Body, Header};

    let analysis = llm::legacy_dictionary_analysis(view)?;
    let mut model_paths: BTreeMap<_, _> = analysis
        .iter()
        .map(|(doc, entry)| (doc.clone(), entry.path))
        .collect();
    let collected: BTreeSet<_> = llm::legacy_dictionary_jobs(view, 0)?
        .into_iter()
        .map(|job| job.document)
        .collect();
    for (document, body) in store::legacy_model_publication_paths(view)? {
        let path = if body { Body } else { Header };
        model_paths
            .entry(document)
            .and_modify(|old| *old = (*old).max(path))
            .or_insert(path);
    }
    for document in store::legacy_dictionary_source_documents(view)? {
        model_paths.entry(document).or_insert(Header);
    }
    let mut missing = MissingByPath::default();
    let mut after = String::new();
    const PAGE: u32 = 256;
    loop {
        let mut documents: BTreeSet<_> = ingest::search_document_ids(view, &after, PAGE)?
            .into_iter()
            .collect();
        documents.extend(
            model_paths
                .range::<String, _>((Excluded(&after), Unbounded))
                .take(PAGE as usize)
                .map(|(document, _)| document.clone()),
        );
        let page: Vec<_> = documents.into_iter().take(PAGE as usize).collect();
        let Some(last) = page.last() else { break };
        after.clone_from(last);
        for document in page {
            let path = model_paths.get(&document).copied();
            let counts = match path {
                Some(Body) => &mut missing.body,
                Some(Header) => &mut missing.header,
                None => &mut missing.unanalysed,
            };
            let (summary, task) = parse::legacy_dictionary_parse_evidence(view, &document)?;
            counts.parse_summary += usize::from(!summary);
            counts.parse_task += usize::from(!task);
            counts.classification += usize::from(
                path == Some(Body)
                    && !analysis
                        .get(&document)
                        .is_some_and(|entry| entry.classified),
            );
            counts.collection += usize::from(path.is_some() && !collected.contains(&document));
        }
    }
    Ok(LegacyEvidence {
        model_paths,
        missing,
    })
}
