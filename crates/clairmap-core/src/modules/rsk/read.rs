//! 风险读命令共用同一资料与结论快照，显示时按引用读取原值。

use std::collections::{BTreeMap, BTreeSet, HashMap};

use base64::prelude::{BASE64_URL_SAFE_NO_PAD, Engine as _};
use clairmap_contracts::{
    common::Severity, finding::*, ontology::EntityType, pipeline::UnpublishedHint,
};
use serde::{Serialize, de::DeserializeOwned};

use super::{Error, decision, run::snapshot_error, store};
use crate::{
    infra::{
        crypto::keystore::{ClientIdentity, Secret32},
        db::{Query, SqlError},
        ids::HmacIds,
    },
    modules::{
        extract, ingest, parse, project,
        resolve::{ReadError, Snapshot},
        search::location::MentionAvailability,
    },
    risk_read,
};

#[derive(Clone, Default, Serialize)]
pub(crate) struct Filter {
    pub types: Vec<FindingType>,
    pub severity: Vec<i64>,
    pub band: Vec<clairmap_contracts::extract_cmd::ConfidenceBand>,
    pub state: Vec<FindingState>,
    pub doc: Option<String>,
    pub entity: Option<String>,
    pub rule: Option<String>,
    pub model_only: bool,
    pub examples: FindingExamples,
    pub include_gone: bool,
}

/// 库里的标记说明写结果时分不清；当前处置之后没有新增的，不再提示。详情与导出同一口径。
pub(super) fn keep_unplaced(item: &mut FindingEvidence, documents: &BTreeSet<String>) {
    item.unplaced &=
        store::evidence_document(&item.reference).is_some_and(|doc| documents.contains(doc));
    if item.unplaced {
        item.first_seen = None;
    }
}

impl Filter {
    pub fn normalize(&mut self) {
        self.types.sort_unstable();
        self.types.dedup();
        self.severity.sort_unstable();
        self.severity.dedup();
        self.band.sort_unstable_by_key(|band| *band as u8);
        self.band.dedup();
        self.state.sort_unstable();
        self.state.dedup();
    }
}

fn display_entity_label(entity: Option<clairmap_contracts::relation::RelationEndpoint>) -> String {
    entity.map_or_else(String::new, |entity| {
        if entity.entity_type == EntityType::PrivateKey {
            String::new()
        } else {
            entity.label
        }
    })
}

pub(crate) struct ReadContext<'a, 'view, 'db> {
    pub graph: &'a Snapshot<'view, 'db>,
    pub global: &'a Query<'a>,
    mention_availability: MentionAvailability<'a, 'view, 'db>,
    pub ids: &'a HmacIds,
    pub project: &'a str,
    pub fingerprint: &'a str,
    pub signer: &'a ClientIdentity,
    today: String,
}

#[derive(Default)]
pub(super) struct FindingPlaces {
    documents: HashMap<String, BTreeSet<String>>,
    incomplete: BTreeSet<String>,
    pub(super) index: ingest::ImportPlaceIndex,
}

impl FindingPlaces {
    pub(super) fn load<'a>(
        view: &Query<'_>,
        rows: impl IntoIterator<Item = (&'a store::Finding, &'a store::Payload)>,
        extra: &[&str],
        with_paths: bool,
    ) -> Result<Self, SqlError> {
        let mut places = Self::default();
        places.reload(view, rows, extra, with_paths)?;
        Ok(places)
    }

    pub(super) fn reload<'a>(
        &mut self,
        view: &Query<'_>,
        rows: impl IntoIterator<Item = (&'a store::Finding, &'a store::Payload)>,
        extra: &[&str],
        with_paths: bool,
    ) -> Result<(), SqlError> {
        let rows: Vec<_> = rows.into_iter().collect();
        let ids: Vec<_> = rows.iter().map(|(row, _)| row.id.as_str()).collect();
        let mut documents = store::evidence_documents(view, &ids)?;
        let mut incomplete = BTreeSet::new();
        for (row, payload) in rows {
            let supporting = payload
                .evidence_counts
                .iter()
                .map(|count| count.document_id.as_str())
                .chain(
                    payload
                        .impact
                        .iter()
                        .filter(|item| item.role == ImpactRole::Document)
                        .map(|item| item.id.as_str()),
                );
            let known = documents.entry(row.id.clone()).or_default();
            known.extend(supporting.map(str::to_owned));
            if payload.truncated && (!row.active || known.len() as u64 != payload.document_count) {
                incomplete.insert(row.id.clone());
            }
            if row.anchor.kind == AnchorKind::Document {
                known.insert(row.anchor.key.clone());
            }
        }
        self.index.reload(
            view,
            documents
                .values()
                .flatten()
                .map(String::as_str)
                .chain(extra.iter().copied()),
            with_paths,
        )?;
        self.documents = documents;
        self.incomplete = incomplete;
        Ok(())
    }

    pub(super) fn incomplete(&self, finding: &str) -> bool {
        self.incomplete.contains(finding)
            || self.documents(finding).any(|doc| self.index.count(doc).1)
    }

    pub(super) fn documents(&self, finding: &str) -> impl Iterator<Item = &str> {
        self.documents
            .get(finding)
            .into_iter()
            .flatten()
            .map(String::as_str)
    }

    pub(super) fn multiple(
        &self,
        finding: &str,
        project: &str,
        incomplete: bool,
    ) -> Vec<FindingDocumentPlaces> {
        self.documents(finding)
            .filter_map(|document| {
                let (place_count, limited) = self.index.count(document);
                (limited || place_count > 1 || incomplete && place_count > 0).then(|| {
                    FindingDocumentPlaces {
                        document_id: document.to_owned(),
                        project_id: project.to_owned(),
                        filename: self.index.filename(document).to_owned(),
                        place_count,
                    }
                })
            })
            .collect()
    }
}

impl<'a, 'view, 'db> ReadContext<'a, 'view, 'db> {
    pub fn view(&self) -> &Query<'db> {
        self.graph.view
    }

    pub fn new(
        graph: &'a Snapshot<'view, 'db>,
        global: &'a Query<'a>,
        ids: &'a HmacIds,
        project: &'a str,
        fingerprint: &'a str,
        signer: &'a ClientIdentity,
    ) -> Result<Self, Error> {
        Ok(Self {
            graph,
            global,
            mention_availability: MentionAvailability::new(graph, global),
            ids,
            project,
            fingerprint,
            signer,
            today: decision::today(graph.view)?,
        })
    }

    pub fn coverage(&self) -> Result<FindingCoverage, Error> {
        self.coverage_with(&parse::flagged(self.graph.view)?)
    }

    fn coverage_with(&self, flagged: &parse::Flagged) -> Result<FindingCoverage, Error> {
        let view = self.graph.view;
        let projection = self.graph.projection().state;
        let state = store::state(view)?;
        let approved = state.approved(self.fingerprint);
        let (_, failed) = store::pending_counts(view)?;
        let due = store::due(view, approved)?;
        let work = if due {
            super::pipeline::pending_work(view, self.global, approved, self.fingerprint)?
        } else {
            Default::default()
        };
        let upstream = work.waiting_document_count();
        let stale_findings = store::stale(view, self.fingerprint)?;
        let old = store::documents_by_other_rules(view, self.fingerprint, stale_findings)?;
        let rules_changed =
            super::pipeline::OtherRules::load(view, approved, self.fingerprint, &old)?
                .changed(&work);
        let archived = project::archived_in(self.global, self.project)?;
        let unread = super::Unread::with(view, self.project, archived, flagged)?;
        let oversized = unread
            .unpublished
            .as_ref()
            .is_some_and(UnpublishedHint::unsettled);
        let unfinished = super::pipeline::unfinished(view, &work.ready)?;
        let risk = if due || failed != 0 {
            RiskCoverage::Pending
        } else {
            // 图谱已追平且无可运行资料时，失效的资料已经过风险随动。
            // 图谱正在换版时仍逐份核对，旧摘要可能尚未撤下。
            let backfill = if projection == clairmap_contracts::entity::ProjectionState::Current {
                crate::modules::graph::published_risk_count(view)? > store::indexed_count(view)?
            } else {
                super::pipeline::status_for(view, self.fingerprint, &old)?.backfill != 0
            };
            if backfill || state.project_pii_recheck {
                RiskCoverage::BackfillRequired
            } else if rules_changed.is_some() {
                RiskCoverage::RulesChanged
            } else if oversized || unfinished.any() {
                RiskCoverage::Pending
            } else {
                RiskCoverage::Current
            }
        };
        // 归档项目不能重算，也不能重试：不提示做不了的事，风险段的状态照实给。
        Ok(FindingCoverage {
            projection,
            risk,
            pending_documents: work.ready_documents,
            unfinished: unfinished.count().filter(|_| !archived),
            cleaning: unfinished.cleaning && !archived,
            // 这两样要看沙箱与抽取段，由命令补上。
            unfinished_sandbox: None,
            caveats: None,
            waiting_upstream: (upstream != 0 && !archived).then_some(upstream),
            stale_findings,
            count_only: store::count_only_notice(view)?.into_keys().collect(),
            failed: (failed != 0 && !archived).then_some(failed),
            rules_changed: rules_changed.filter(|_| !archived),
            unpublished: unread.unpublished,
            ocr_skipped: unread.ocr_skipped,
            partly_read: unread.partly_read,
            not_read: unread.not_read,
            // 要看抽取段，由命令补上。
            reextract_first: None,
            reextracting: None,
            upstream_failed: None,
            shared_pending: work.shared_only() && !archived,
            archived,
        })
    }

    fn mac(&self, scope: &str, data: &[u8]) -> Result<[u8; 32], Error> {
        // 编码后的 JSON 不含 NUL；标签与序列化形式固定，且不绑定图或风险代次。
        self.ids
            .labelled(
                "finding",
                &[
                    b"cursor-v1",
                    self.project.as_bytes(),
                    scope.as_bytes(),
                    data,
                ],
            )
            .map_err(|_| Error::Usage)
    }

    fn cursor<T: DeserializeOwned>(
        &self,
        scope: &str,
        cursor: Option<&str>,
    ) -> Result<Option<T>, Error> {
        let Some(cursor) = cursor else {
            return Ok(None);
        };
        if cursor.len() > 2048 {
            return Err(Error::Usage);
        }
        let raw = BASE64_URL_SAFE_NO_PAD
            .decode(cursor)
            .map_err(|_| Error::Usage)?;
        let (data, tag) = raw
            .split_at_checked(raw.len().saturating_sub(32))
            .ok_or(Error::Usage)?;
        let tag = Secret32::from_slice(tag).ok_or(Error::Usage)?;
        if Secret32::new(self.mac(scope, data)?) != tag {
            return Err(Error::Usage);
        }
        Ok(Some(
            serde_json::from_slice(data).map_err(|_| Error::Usage)?,
        ))
    }

    fn next(&self, scope: &str, data: &impl Serialize) -> Result<String, Error> {
        let mut bytes = store::encode(data)?.into_bytes();
        bytes.extend(self.mac(scope, &bytes)?);
        Ok(BASE64_URL_SAFE_NO_PAD.encode(bytes))
    }

    pub fn list(
        &self,
        filter: &Filter,
        sort: FindingSort,
        limit: u32,
        cursor: Option<&str>,
        include_places: bool,
    ) -> Result<FindingList, Error> {
        let scope = store::encode(&("finding.list", filter, sort))?;
        let start = self
            .cursor(&scope, cursor)
            .map_err(|_| Error::InvalidListCursor)?;
        let (rows, next) = self.page(filter, sort, start.as_ref(), limit)?;
        let next_cursor = next.map(|bound| self.next(&scope, &bound)).transpose()?;
        if next_cursor.is_some() && next_cursor.as_deref() == cursor {
            return Err(Error::ListCursorStalled);
        }
        self.prime_finding_labels(rows.iter())?;
        let rows = rows
            .into_iter()
            .map(store::Finding::with_payload)
            .collect::<Result<Vec<_>, _>>()?;
        let places = include_places
            .then(|| {
                FindingPlaces::load(
                    self.graph.view,
                    rows.iter().map(|(row, payload)| (row, payload)),
                    &[],
                    false,
                )
            })
            .transpose()?;
        let items = rows
            .iter()
            .map(|(row, payload)| self.summary(row, payload, None, places.as_ref()))
            .collect::<Result<_, _>>()?;
        let view = self.graph.view;
        let flagged = parse::flagged(view)?;
        let gap = match &filter.doc {
            Some(document) => parse::document_gap(view, &flagged, document)?,
            None => None,
        };
        Ok(FindingList {
            items,
            next_cursor,
            coverage: Some(self.coverage_with(&flagged)?),
            document_not_read: gap == Some(parse::DocumentGap::NotRead),
            document_processing: gap == Some(parse::DocumentGap::Processing),
        })
    }

    pub(super) fn page(
        &self,
        filter: &Filter,
        sort: FindingSort,
        start: Option<&store::Boundary>,
        limit: u32,
    ) -> Result<(Vec<store::Finding>, Option<store::Boundary>), Error> {
        let mut rows = store::page(self.graph.view, filter, &self.today, sort, start, limit + 1)?;
        let next = if rows.len() > limit as usize {
            rows.pop();
            rows.last()
                .map(|row| {
                    let payload = row.payload()?;
                    Ok::<_, Error>(store::Boundary {
                        severity: payload.severity.level as i64,
                        score_bits: payload.score.score.to_bits(),
                        id: row.id.clone(),
                        last: row.last,
                    })
                })
                .transpose()?
        } else {
            None
        };
        Ok((rows, next))
    }

    fn entity_label(
        &self,
        id: &str,
    ) -> Result<Option<clairmap_contracts::relation::RelationEndpoint>, Error> {
        risk_read::entity_label(self.graph, id).map_err(snapshot_error)
    }

    pub(super) fn prime_finding_labels<'finding>(
        &self,
        rows: impl Iterator<Item = &'finding store::Finding>,
    ) -> Result<(), Error> {
        let ids: Vec<_> = rows
            .filter(|row| row.anchor.kind == AnchorKind::Entity)
            .map(|row| row.anchor.key.as_str())
            .collect();
        crate::modules::resolve::prime_risk_labels(self.graph, &ids).map_err(snapshot_error)
    }

    fn summary(
        &self,
        row: &store::Finding,
        payload: &store::Payload,
        history: Option<&[FindingDecisionHistory]>,
        places: Option<&FindingPlaces>,
    ) -> Result<FindingItem, Error> {
        let (mut item, _) =
            self.summary_with_until(row, payload, history, places.map(|places| &places.index))?;
        if let Some(places) = places {
            item.places_incomplete = places.incomplete(&row.id);
            item.document_places = places.multiple(&row.id, self.project, item.places_incomplete);
        }
        Ok(item)
    }

    pub(super) fn summary_with_until(
        &self,
        row: &store::Finding,
        payload: &store::Payload,
        history: Option<&[FindingDecisionHistory]>,
        places: Option<&ingest::ImportPlaceIndex>,
    ) -> Result<(FindingItem, Option<String>), Error> {
        let owned;
        let latest = match history {
            Some(history) => history.first(),
            None if row.has_decision => {
                owned = decision::latest(self.graph.view, self.project, &row.id, self.signer)?;
                owned.as_ref()
            }
            None => None,
        };
        let states = decision::display(self.graph.view, &row.id, row.active, latest, &self.today)?;
        let subject = match row.anchor.kind {
            AnchorKind::Entity => {
                let entity = self.entity_label(&row.anchor.key)?;
                let kind = entity
                    .as_ref()
                    .map(|e| e.entity_type)
                    .or_else(|| {
                        payload
                            .impact
                            .iter()
                            .find(|e| e.id == row.anchor.key)
                            .and_then(|e| e.entity_type)
                    })
                    .or_else(|| subject_type(row.kind, &payload.subkind))
                    .ok_or(Error::Integrity)?;
                FindingSubject::Entity {
                    entity_id: entity
                        .as_ref()
                        .map_or_else(|| row.anchor.key.clone(), |e| e.id.clone()),
                    entity_type: kind,
                    label: display_entity_label(entity),
                }
            }
            AnchorKind::Document => FindingSubject::Document {
                document_id: row.anchor.key.clone(),
                filename: self.filename(&row.anchor.key, places)?,
            },
            AnchorKind::Mention => FindingSubject::Mention {
                mention_id: row.anchor.key.clone(),
                label: extract::graph_mention(self.graph.view, &row.anchor.key)?
                    .filter(|m| !m.retired && m.entity_type != EntityType::PrivateKey)
                    .map(|m| m.raw),
            },
            AnchorKind::Project => FindingSubject::Project,
            AnchorKind::Target => FindingSubject::Target {
                target_key: row.anchor.key.clone(),
                label: self.target_label(row)?,
            },
        };
        let item = FindingItem {
            id: row.id.clone(),
            finding_type: row.kind,
            subkind: payload.subkind.clone(),
            rule: row.rule.clone(),
            title: payload.title.clone(),
            severity: payload.severity.level,
            score: payload.score.score,
            confidence: payload.confidence.score,
            band: payload.confidence.band,
            state: states.state,
            disposition: states.disposition,
            subject,
            evidence_count: payload.evidence_count,
            document_count: payload.document_count,
            document_places: Vec::new(),
            places_incomplete: false,
            impact_count: payload.impact_count,
            first_seen: decision::time(row.first)?,
            last_seen: decision::time(row.last)?,
            model_only: row.model_only,
            example_only: payload.example_only,
            stale: row.fingerprint != self.fingerprint,
            new_evidence_since_decision: states.new_evidence,
            acceptance_expired: states.expired,
        };
        Ok((item, states.until))
    }

    fn filename(
        &self,
        doc: &str,
        places: Option<&ingest::ImportPlaceIndex>,
    ) -> Result<String, Error> {
        if let Some(places) = places {
            Ok(places.filename(doc).to_owned())
        } else {
            Ok(ingest::pipeline_file_name(self.graph.view, doc)?.unwrap_or_default())
        }
    }

    fn target_label(&self, row: &store::Finding) -> Result<String, Error> {
        for (_, evidence, _) in store::evidence(self.graph.view, &row.id, "", 48, row.active)? {
            if let Some(label) = self.reference_label(&evidence.reference)? {
                return Ok(label);
            }
        }
        Ok(String::new())
    }

    pub(super) fn reference_label(&self, reference: &EvidenceRef) -> Result<Option<String>, Error> {
        let view = self.graph.view;
        match reference {
            EvidenceRef::Mention {
                mention_id,
                revision,
                ..
            } => {
                let packed = revision.hlc.pack().map_err(|_| Error::Integrity)?;
                Ok(extract::graph_mention(view, mention_id)?
                    .filter(|m| {
                        !m.retired && m.revision == packed && m.revision_by == revision.client_id
                    })
                    .map(|mention| mention.raw))
            }
            EvidenceRef::ExternalReference {
                document_id,
                ref_kind,
                target_key,
                block_id,
            } => {
                let Some(head) = parse::extraction_ir(view, document_id)? else {
                    return Ok(None);
                };
                let block = block_id
                    .as_ref()
                    .map(|id| parse::location_block(view, document_id, head.generation, id))
                    .transpose()?
                    .flatten()
                    .map(|block| block.seq);
                let hmac = |label: &str, parts: &[&[u8]]| self.ids.labelled(label, parts);
                for entry in parse::ir_external_refs(view, document_id, head.generation)? {
                    if entry.kind == *ref_kind
                        && entry.block_seq == block
                        && clairmap_rules::risk::external_reference_key(
                            &hmac,
                            *ref_kind,
                            &entry.target,
                        )
                        .map_err(|_| Error::Integrity)?
                            == *target_key
                    {
                        return Ok(Some(entry.target));
                    }
                }
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    pub(super) fn evidence_details<'e>(
        &self,
        evidence: impl Iterator<Item = &'e FindingEvidence>,
    ) -> Result<extract::MentionDetailPage<'view, 'db>, Error> {
        let mut ids = evidence
            .filter(|evidence| !evidence.unavailable && !evidence.retired)
            .filter_map(|evidence| match &evidence.reference {
                EvidenceRef::Mention { mention_id, .. } => Some(mention_id.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>();
        ids.sort_unstable();
        ids.dedup();
        Ok(extract::MentionDetailPage::new(self.graph.view, &ids)?)
    }

    pub(super) fn verify_evidence(
        &self,
        evidence: &mut FindingEvidence,
        created: i64,
        details: &extract::MentionDetailPage<'_, '_>,
    ) -> Result<(), Error> {
        evidence.first_seen = Some(decision::time(created)?);
        let view = self.graph.view;
        evidence.unavailable |= match &evidence.reference {
            EvidenceRef::Mention {
                mention_id,
                document_id,
                block_id,
                span,
                revision,
            } => {
                let packed = revision.hlc.pack().map_err(|_| Error::Integrity)?;
                let location = self.graph.mention(mention_id).map_err(snapshot_error)?;
                if let Some(loc) = location.as_ref().filter(|loc| {
                    i64::try_from(loc.revision).ok() == Some(packed)
                        && loc.revision_by == revision.client_id
                }) {
                    if loc.document_id != *document_id
                        || loc.block_id != *block_id
                        || loc.span != *span
                    {
                        return Err(Error::Integrity);
                    }
                    evidence.retired |= loc.retired;
                    if evidence.retired || evidence.unavailable {
                        true
                    } else {
                        match self.mention_availability.check(mention_id, loc, details) {
                            Ok(available) => !available,
                            // 定位预算属单条证据，超限时保留同一批的其余证据。
                            Err(ReadError::Budget) => true,
                            Err(ReadError::Sql(sql)) if sql == SqlError::row_shape(0) => {
                                return Err(Error::Integrity);
                            }
                            Err(error) => return Err(snapshot_error(error)),
                        }
                    }
                } else {
                    true
                }
            }
            EvidenceRef::ExternalReference { .. } => {
                self.reference_label(&evidence.reference)?.is_none()
            }
            EvidenceRef::Document { document_id } => !ingest::search_document(view, document_id)?,
            EvidenceRef::Relation { .. } => false,
        };
        Ok(())
    }

    /// 当前处置之后还有分不清哪一处是新增的资料。
    pub(super) fn unplaced_documents(&self, id: &str) -> Result<BTreeSet<String>, Error> {
        let view = self.graph.view;
        let decisions = decision::history(view, self.project, id, self.signer)?;
        Ok(match decision::decided_at(&decisions)? {
            Some(time) => store::unplaced(view, id, time)?
                .into_iter()
                .map(|item| item.document_id)
                .collect(),
            None => BTreeSet::new(),
        })
    }

    pub fn show(
        &self,
        id: &str,
        limit: u32,
        cursor: Option<&str>,
        include_places: bool,
    ) -> Result<FindingShow, Error> {
        let view = self.graph.view;
        let row = store::finding(view, id)?.ok_or(Error::NotFound)?;
        let requested_id = (row.canonical != row.id).then(|| row.id.clone());
        let row = if requested_id.is_some() {
            store::finding(view, &row.canonical)?.ok_or(Error::Integrity)?
        } else {
            row
        };
        let scope = store::encode(&("finding.show", id, &row.id))?;
        let after: Option<String> = self.cursor(&scope, cursor)?;
        let mut page = store::evidence(
            view,
            &row.id,
            after.as_deref().unwrap_or(""),
            limit + 1,
            row.active,
        )?;
        let next_cursor = if page.len() > limit as usize {
            page.pop();
            page.last()
                .map(|(key, ..)| self.next(&scope, key))
                .transpose()?
        } else {
            None
        };
        let details = self.evidence_details(page.iter().map(|(_, evidence, _)| evidence))?;
        let decisions = decision::history(view, self.project, &row.id, self.signer)?;
        let unplaced_evidence = match decision::decided_at(&decisions)? {
            Some(time) => store::unplaced(view, &row.id, time)?,
            None => Vec::new(),
        };
        let unplaced = unplaced_evidence
            .iter()
            .map(|item| item.document_id.clone())
            .collect();
        let evidence = page
            .into_iter()
            .map(|(_, mut item, first)| {
                self.verify_evidence(&mut item, first, &details)?;
                keep_unplaced(&mut item, &unplaced);
                Ok(item)
            })
            .collect::<Result<_, Error>>()?;
        let payload = row.payload()?;
        let related = store::related(view, &row)?
            .into_iter()
            .map(store::Finding::with_payload)
            .collect::<Result<Vec<_>, _>>()?;
        let places = include_places
            .then(|| {
                FindingPlaces::load(
                    view,
                    std::iter::once((&row, &payload))
                        .chain(related.iter().map(|(row, payload)| (row, payload))),
                    &payload
                        .impact
                        .iter()
                        .filter(|item| item.entity_type.is_none())
                        .map(|item| item.id.as_str())
                        .collect::<Vec<_>>(),
                    false,
                )
            })
            .transpose()?;
        let labels: Vec<_> = std::iter::once(&row)
            .chain(related.iter().map(|(row, _)| row))
            .filter(|item| item.anchor.kind == AnchorKind::Entity)
            .map(|item| item.anchor.key.as_str())
            .chain(
                payload
                    .impact
                    .iter()
                    .filter(|item| item.entity_type.is_some())
                    .map(|item| item.id.as_str()),
            )
            .collect();
        crate::modules::resolve::prime_risk_labels(self.graph, &labels).map_err(snapshot_error)?;
        let mut impact = Vec::new();
        let mut non_client_impact = Vec::new();
        for reference in &payload.impact {
            let label = if reference.entity_type.is_some() {
                display_entity_label(self.entity_label(&reference.id)?)
            } else {
                self.filename(&reference.id, places.as_ref().map(|places| &places.index))?
            };
            let items = if reference.client_asset {
                &mut impact
            } else {
                &mut non_client_impact
            };
            items.push(ImpactItem {
                reference: reference.clone(),
                label,
            });
        }
        let summary = self.summary(&row, &payload, Some(&decisions), places.as_ref())?;
        let related = related
            .iter()
            .map(|(row, payload)| self.summary(row, payload, None, places.as_ref()))
            .collect::<Result<_, _>>()?;
        Ok(FindingShow {
            finding: FindingDetails {
                summary,
                anchor: row.anchor,
                calculation_state: if row.active {
                    CalculationState::Active
                } else {
                    CalculationState::Gone
                },
                severity_details: payload.severity,
                confidence_details: payload.confidence,
                score_details: payload.score,
                remediation: payload.remediation,
                ruleset_fingerprint: row.fingerprint,
                truncated: payload.truncated,
            },
            impact,
            non_client_impact,
            evidence,
            evidence_counts: payload.evidence_counts,
            unplaced_evidence,
            decisions,
            related,
            requested_id,
            next_cursor,
        })
    }

    pub fn stats(&self, filter: &Filter) -> Result<FindingStats, Error> {
        let counts = store::counts(self.graph.view, filter, &self.today)?;
        let by_band = [
            clairmap_contracts::extract_cmd::ConfidenceBand::High,
            clairmap_contracts::extract_cmd::ConfidenceBand::Medium,
            clairmap_contracts::extract_cmd::ConfidenceBand::Low,
        ]
        .into_iter()
        .filter_map(|band| {
            let count = counts
                .iter()
                .filter(|row| row.band == band)
                .map(|row| row.count)
                .sum();
            (count > 0).then_some(FindingCount { code: band, count })
        })
        .collect();
        let complete = !store::state(self.graph.view)?.project_pii_recheck;
        let excluded = if complete {
            store::exclusions(
                self.graph.view,
                filter.doc.as_deref(),
                filter.entity.as_deref(),
            )?
            .into_iter()
            .map(|(code, count)| FindingCount { code, count })
            .collect()
        } else {
            Vec::new()
        };
        Ok(FindingStats {
            by_type: group(&counts, |row| row.kind),
            by_severity: group(&counts, |row| severity(row.severity)),
            by_band,
            by_state: group(&counts, |row| row.state),
            excluded,
            exclusions_complete: (!complete).then_some(false),
            coverage: self.coverage()?,
        })
    }

    pub fn marks(view: &Query<'_>, ids: &[String], document: bool) -> Result<FindingMarks, Error> {
        let mut by_id: BTreeMap<String, Vec<_>> = BTreeMap::new();
        for (id, level, count) in store::marks(view, ids, document)? {
            by_id.entry(id).or_default().push(FindingCount {
                code: severity(level),
                count,
            });
        }
        let items = ids
            .iter()
            .map(|id| {
                let by_severity = by_id.get(id).cloned().unwrap_or_default();
                FindingMark {
                    id: id.clone(),
                    highest: by_severity.iter().map(|row| row.code).max(),
                    by_severity,
                }
            })
            .collect();
        Ok(FindingMarks { items })
    }

    pub fn entity_marks(&self, ids: &[String]) -> Result<FindingMarks, Error> {
        Self::marks(self.graph.view, ids, false)
    }

    pub fn document_id(&self, id: &str) -> Result<String, Error> {
        if crate::modules::resolve::full_id(id, "doc_") {
            return Ok(id.to_owned());
        }
        ingest::search_resolve_document(self.graph.view, id).map_err(|_| Error::NotFound)
    }

    pub fn canonical_entity(&self, id: &str) -> Result<String, Error> {
        Ok(crate::modules::resolve::canonical_id(self.graph, id)
            .map_err(snapshot_error)?
            .unwrap_or_else(|| id.to_owned()))
    }
}

fn group<K: Ord>(rows: &[store::Count], key: impl Fn(&store::Count) -> K) -> Vec<FindingCount<K>> {
    let mut counts = BTreeMap::new();
    for row in rows {
        *counts.entry(key(row)).or_default() += row.count;
    }
    counts
        .into_iter()
        .map(|(code, count)| FindingCount { code, count })
        .collect()
}

fn severity(level: i64) -> Severity {
    match level {
        4 => Severity::Critical,
        3 => Severity::High,
        2 => Severity::Medium,
        1 => Severity::Low,
        _ => Severity::Info,
    }
}

fn subject_type(
    kind: FindingType,
    subkind: &str,
) -> Option<clairmap_contracts::ontology::EntityType> {
    use clairmap_contracts::ontology::EntityType::*;
    Some(match kind {
        FindingType::PrivilegedAccountExposure => Account,
        FindingType::PasswordHashExposure => PasswordHash,
        FindingType::PasswordReuse | FindingType::DefaultOrWeakPassword => Credential,
        FindingType::PlaintextCredential => match subkind {
            "private_key" => PrivateKey,
            "access_key_pair" | "access_key_id" => AccessKey,
            "connection_string" => ConnectionString,
            "webhook" => Webhook,
            _ => Credential,
        },
        _ => return None,
    })
}

impl ReadContext<'_, '_, '_> {
    pub(super) fn export_value(
        &self,
        row: &store::Finding,
        subject: &FindingSubject,
    ) -> Result<String, Error> {
        let view: &Query<'_> = self.graph.view;
        Ok(match subject {
            FindingSubject::Entity {
                entity_type: EntityType::PrivateKey,
                ..
            } => self
                .entity_label(&row.anchor.key)?
                .map_or_else(String::new, |e| e.label),
            FindingSubject::Mention {
                mention_id,
                label: None,
            } => extract::graph_mention(view, mention_id)?
                .filter(|mention| !mention.retired)
                .map_or_else(String::new, |mention| mention.raw),
            FindingSubject::Entity { label, .. }
            | FindingSubject::Target { label, .. }
            | FindingSubject::Mention {
                label: Some(label), ..
            } => label.clone(),
            FindingSubject::Document { .. } | FindingSubject::Project => String::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        modules::{graph, project, rsk::tests::cursor_findings},
        runtime::test_support::Env,
    };

    #[test]
    fn grf_002_finding_list_cursor_crosses_tied_scores() {
        let env = Env::new();
        let runtime = env.init();
        let session =
            project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
                .unwrap();
        let ids = cursor_findings(&session);
        let hmac_ids = HmacIds::new(session.keys.id_key());
        // 静态夹具复用同一读快照，以免每页重新打开加密库。
        runtime
            .global
            .read(|global| {
                session
                    .db
                    .read(|view| {
                        graph::with_snapshot(view, global, |graph| {
                            let mut ctx = ReadContext::new(
                                graph,
                                global,
                                &hmac_ids,
                                &session.id,
                                "test",
                                &runtime.client,
                            )
                            .unwrap();
                            ctx.today = "2026-01-01".into();
                            assert_cursor_pages(&ctx, &ids);
                            Ok(())
                        })
                        .expect("图谱快照");
                        Ok(())
                    })
                    .expect("读取项目库");
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn grf_002_private_key_entity_label_is_hidden_from_finding_display() {
        let endpoint = clairmap_contracts::relation::RelationEndpoint {
            id: "ent_private".into(),
            entity_type: EntityType::PrivateKey,
            label: "-----BEGIN OPENSSH PRIVATE KEY-----".into(),
            normalized: None,
        };
        assert_eq!(display_entity_label(Some(endpoint)), "");

        let endpoint = clairmap_contracts::relation::RelationEndpoint {
            id: "ent_credential".into(),
            entity_type: EntityType::Credential,
            label: "ordinary-value".into(),
            normalized: None,
        };
        assert_eq!(display_entity_label(Some(endpoint)), "ordinary-value");
    }

    fn assert_cursor_pages(ctx: &ReadContext<'_, '_, '_>, ids: &[String]) {
        let filter = Filter::default();
        for sort in [
            FindingSort::Severity,
            FindingSort::Score,
            FindingSort::Recent,
        ] {
            for limit in 1..=33 {
                let mut cursor = None;
                let mut seen = Vec::new();
                loop {
                    let page = ctx
                        .list(&filter, sort, limit, cursor.as_deref(), true)
                        .unwrap();
                    assert!(!page.items.is_empty());
                    seen.extend(page.items.into_iter().map(|item| item.id));
                    let Some(next) = page.next_cursor else { break };
                    assert!(
                        cursor.as_ref() != Some(&next),
                        "{sort:?} 每页 {limit} 条时，续页游标重复"
                    );
                    assert!(seen.len() < ids.len(), "超过预期条数仍有下一页");
                    cursor = Some(next);
                }
                assert_eq!(seen, ids, "{sort:?} 每页 {limit} 条时的发现 ID 与顺序");
            }
        }
    }
}
