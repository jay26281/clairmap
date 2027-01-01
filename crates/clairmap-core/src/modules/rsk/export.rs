//! 直接写入用户指定的导出文件。CSV 字段统一防公式执行并按 RFC 4180 转义。

use std::{borrow::Cow, collections::HashMap, io::Write};

use clairmap_contracts::finding::*;

use super::{
    Error, Filter,
    read::{FindingPlaces, ReadContext},
    store,
};
use crate::{modules::ingest::ImportPlaceIndex, text::is_format_char};

const CSV_CELL_LIMIT: usize = 32_767;
const CSV_LINE_BREAK_LIMIT: usize = 253;
const JSON_PLACE_LIMIT: usize = 10_000;

pub(crate) fn write(
    context: &ReadContext<'_, '_, '_>,
    filter: &Filter,
    params: &FindingExportParams,
    writer: &mut impl Write,
) -> Result<u64, Error> {
    let csv = params.format == FindingExportFormat::Csv;
    let mut count = 0;
    if csv {
        let mut header = vec![
            "id",
            "type",
            "subkind",
            "severity",
            "score",
            "confidence",
            "state",
            "anchor_kind",
            "anchor_key",
            "evidence_count",
            "document_count",
            "example_only",
            "filename",
        ];
        if params.rows == FindingExportRows::Evidence {
            header.extend([
                "document_id",
                "block_id",
                "span_start",
                "span_end",
                "hidden",
                "reference",
            ]);
        }
        if !params.without_values {
            header.push("value");
        }
        header.extend(["disposition", "until", "acceptance_expired"]);
        if params.rows == FindingExportRows::Evidence {
            header.push("unavailable");
        }
        header.extend(["place_count", "places"]);
        csv_write(writer, header)?;
    } else {
        write!(writer, "[").map_err(|_| Error::Internal)?;
    }
    let mut after = None;
    let mut locations = FindingPlaces::default();
    loop {
        let (findings, next) = context.page(filter, FindingSort::Severity, after.as_ref(), 128)?;
        context.prime_finding_labels(findings.iter())?;
        let findings = findings
            .into_iter()
            .map(store::Finding::with_payload)
            .collect::<Result<Vec<_>, _>>()?;
        locations.reload(
            context.view(),
            findings.iter().map(|(row, payload)| (row, payload)),
            &[],
            true,
        )?;
        for (finding, payload) in findings {
            let (summary, until) =
                context.summary_with_until(&finding, &payload, None, Some(&locations.index))?;
            let value = (!params.without_values)
                .then(|| context.export_value(&finding, &summary.subject))
                .transpose()?;
            let filename = match summary.subject {
                FindingSubject::Document { filename, .. } => Some(filename),
                _ => None,
            };
            let mut row = FindingExportRow {
                id: summary.id,
                finding_type: summary.finding_type,
                subkind: summary.subkind,
                severity: summary.severity,
                score: summary.score,
                confidence: summary.confidence,
                state: summary.state,
                anchor: finding.anchor,
                evidence_count: summary.evidence_count,
                document_count: summary.document_count,
                example_only: summary.example_only,
                value,
                filename,
                evidence: None,
                disposition: summary.disposition.map(|summary| summary.disposition),
                until,
                acceptance_expired: summary.acceptance_expired,
                unavailable: None,
                place_count: Some(0),
                places: Vec::new(),
            };
            let incomplete = locations.incomplete(&row.id);
            if params.rows == FindingExportRows::Finding {
                (row.place_count, row.places) = export_places(
                    &locations.index,
                    locations.documents(&row.id),
                    context.project,
                    &row.id,
                    csv,
                    incomplete,
                );
                write_row(writer, params, &row, &mut count)?;
                continue;
            }
            let mut position = String::new();
            let mut unplaced = None;
            let mut location_document: Option<String> = None;
            let subject_value = row.value.clone();
            loop {
                let evidence =
                    store::evidence(context.graph.view, &row.id, &position, 512, finding.active)?;
                if evidence.is_empty() {
                    break;
                }
                let details = context.evidence_details(
                    evidence
                        .iter()
                        .map(|(_, evidence, _)| evidence)
                        .filter(|evidence| {
                            filter.doc.as_deref().is_none_or(|doc| {
                                store::evidence_document(&evidence.reference) == Some(doc)
                            })
                        }),
                )?;
                for (key, mut evidence, first) in evidence {
                    // 跳过的证据也推进游标，即使整页都没有符合条件的行。
                    position = key;
                    let document = store::evidence_document(&evidence.reference);
                    if filter
                        .doc
                        .as_deref()
                        .is_some_and(|doc| document != Some(doc))
                    {
                        continue;
                    }
                    if row.evidence.is_none() || location_document.as_deref() != document {
                        row.filename = document.map(|doc| locations.index.filename(doc).to_owned());
                        (row.place_count, row.places) = export_places(
                            &locations.index,
                            document.into_iter(),
                            context.project,
                            &row.id,
                            csv,
                            incomplete,
                        );
                        location_document = document.map(str::to_owned);
                    }
                    if !params.without_values {
                        row.value = context
                            .reference_label(&evidence.reference)?
                            .or_else(|| subject_value.clone());
                    }
                    context.verify_evidence(&mut evidence, first, &details)?;
                    if evidence.unplaced {
                        if unplaced.is_none() {
                            unplaced = Some(context.unplaced_documents(&row.id)?);
                        }
                        super::read::keep_unplaced(
                            &mut evidence,
                            unplaced.as_ref().unwrap_or(&Default::default()),
                        );
                    }
                    row.unavailable = Some(evidence.unavailable);
                    row.evidence = Some(evidence);
                    write_row(writer, params, &row, &mut count)?;
                }
            }
        }
        let Some(next) = next else { break };
        after = Some(next);
    }
    if !csv {
        writeln!(writer, "]").map_err(|_| Error::Internal)?;
    }
    Ok(count)
}

fn export_places<'a>(
    index: &ImportPlaceIndex,
    documents: impl Iterator<Item = &'a str>,
    project: &str,
    finding: &str,
    csv: bool,
    mut incomplete: bool,
) -> (Option<u64>, Vec<String>) {
    let documents: Vec<_> = documents
        .filter_map(|doc| {
            let (count, limited) = index.count(doc);
            incomplete |= limited;
            (count > 0).then_some((doc, count))
        })
        .collect();
    let mut count = 0u64;
    for &(_, places) in &documents {
        if let Some(total) = count.checked_add(places) {
            count = total;
        } else {
            incomplete = true;
        }
    }
    let mut places = Vec::new();
    let mut cell_len = 0;
    let mut used = HashMap::new();
    'documents: for &(doc, _) in &documents {
        for path in index.paths_from(doc, 0) {
            let path = if csv {
                if places.len() > CSV_LINE_BREAK_LIMIT {
                    break 'documents;
                }
                let path = csv_path(path, &mut used);
                let separator = if places.is_empty() {
                    formula_prefix(&path).len()
                } else {
                    1
                };
                let len = path.encode_utf16().count() + separator;
                if cell_len + len > CSV_CELL_LIMIT {
                    break 'documents;
                }
                cell_len += len;
                path
            } else if places.len() == JSON_PLACE_LIMIT {
                break 'documents;
            } else {
                path
            };
            places.push(path);
        }
    }
    if incomplete || count > places.len() as u64 {
        let command = if incomplete {
            "可在同一项目的搜索页按原值搜索。".to_owned()
        } else if let [(document, _)] = documents.as_slice() {
            format!("clairmap doc show {document} --project {project} --places")
        } else {
            format!(
                "clairmap finding show {finding} --project {project} --json，沿 next_cursor 用 --cursor 翻完所有页，再按资料编号运行 clairmap doc show <资料编号> --places --project {project}"
            )
        };
        loop {
            let remaining = count.saturating_sub(places.len() as u64);
            let remaining = if remaining == 0 {
                String::new()
            } else if incomplete {
                format!("还有 {remaining} 处已核到的位置没有列在这里。")
            } else {
                format!("还有 {remaining} 处没有列在这里。")
            };
            let message = if incomplete {
                format!("位置没有核全，至少 {count} 处。{remaining}{command}")
            } else {
                format!("{remaining}查看：{command}")
            };
            if !csv
                || (places.len() <= CSV_LINE_BREAK_LIMIT
                    && cell_len + usize::from(!places.is_empty()) + message.encode_utf16().count()
                        <= CSV_CELL_LIMIT)
            {
                places.push(message);
                break;
            }
            let Some(last) = places.pop() else { break };
            let separator = if places.is_empty() {
                formula_prefix(&last).len()
            } else {
                1
            };
            cell_len -= separator + last.encode_utf16().count();
        }
    }
    ((!incomplete).then_some(count), places)
}

/// 单元格内的换行只用来分隔出处。清理后同名的不同路径以可见序号区分，同一路径的重复登记仍显示同名。
fn csv_path(path: String, used: &mut HashMap<String, String>) -> String {
    let clean: String = path
        .chars()
        .filter(|&c| !c.is_control() && !is_format_char(c) && !matches!(c, '\u{2028}' | '\u{2029}'))
        .collect();
    let mut display = clean.clone();
    let mut suffix = 2;
    while let Some(previous) = used.get(&display) {
        if previous == &path {
            return display;
        }
        display = format!("{clean}［{suffix}］");
        suffix += 1;
    }
    used.insert(display.clone(), path);
    display
}

fn write_row(
    writer: &mut impl Write,
    params: &FindingExportParams,
    row: &FindingExportRow,
    count: &mut u64,
) -> Result<(), Error> {
    if params.format == FindingExportFormat::Csv {
        let mut fields = vec![
            row.id.clone(),
            row.finding_type.as_str().into(),
            row.subkind.clone(),
            store::enum_code(&row.severity)?,
            row.score.to_string(),
            row.confidence.to_string(),
            row.state.as_str().into(),
            row.anchor.kind.as_str().into(),
            row.anchor.key.clone(),
            row.evidence_count.to_string(),
            row.document_count.to_string(),
            row.example_only.to_string(),
            row.filename.clone().unwrap_or_default(),
        ];
        if let Some(evidence) = &row.evidence {
            let (block, start, end) = match &evidence.reference {
                EvidenceRef::Mention { block_id, span, .. } if !evidence.unavailable => (
                    block_id.clone(),
                    span.start.to_string(),
                    span.end.to_string(),
                ),
                EvidenceRef::ExternalReference { block_id, .. } if !evidence.unavailable => (
                    block_id.clone().unwrap_or_default(),
                    String::new(),
                    String::new(),
                ),
                _ => (String::new(), String::new(), String::new()),
            };
            fields.extend([
                store::evidence_document(&evidence.reference)
                    .unwrap_or_default()
                    .into(),
                block,
                start,
                end,
                evidence
                    .hidden
                    .as_ref()
                    .map(store::enum_code)
                    .transpose()?
                    .unwrap_or_default(),
                store::encode(&evidence.reference)?,
            ]);
        }
        if !params.without_values {
            fields.push(row.value.clone().unwrap_or_default());
        }
        fields.extend([
            row.disposition.map_or("", Disposition::as_str).into(),
            row.until.clone().unwrap_or_default(),
            row.acceptance_expired.to_string(),
        ]);
        if let Some(unavailable) = row.unavailable {
            fields.push(unavailable.to_string());
        }
        fields.extend([
            row.place_count
                .map_or_else(String::new, |count| count.to_string()),
            row.places.join("\n"),
        ]);
        csv_write(writer, fields.iter().map(String::as_str))?;
    } else {
        if *count > 0 {
            write!(writer, ",").map_err(|_| Error::Internal)?;
        }
        serde_json::to_writer(writer, row).map_err(|_| Error::Internal)?;
    }
    *count += 1;
    Ok(())
}

fn formula_prefix(cell: &str) -> &'static str {
    if cell.starts_with(['=', '+', '-', '@', '\t', '\r']) {
        "'"
    } else {
        ""
    }
}

fn csv_write<'a>(
    writer: &mut impl Write,
    cells: impl IntoIterator<Item = &'a str>,
) -> Result<(), Error> {
    for (index, cell) in cells.into_iter().enumerate() {
        if index != 0 {
            write!(writer, ",").map_err(|_| Error::Internal)?;
        }
        let prefix = formula_prefix(cell);
        let cell = if cell.contains('"') {
            Cow::Owned(cell.replace('"', "\"\""))
        } else {
            Cow::Borrowed(cell)
        };
        write!(writer, "\"{prefix}{cell}\"").map_err(|_| Error::Internal)?;
    }
    writer.write_all(b"\r\n").map_err(|_| Error::Internal)
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, path::Path};

    use clairmap_contracts::{
        audit::AuditAction,
        common::{Hlc, Severity, Span},
        extract_cmd::ConfidenceBand,
        location::EvidenceRevision,
    };
    use clairmap_rules::risk::FindingDraft;
    use serde_json::{Value, json};

    use super::super::decision;
    use super::*;
    use crate::{Engine, infra::db::OpSpec, modules::project, runtime::test_support::Env};

    fn document_id(index: usize) -> String {
        format!("doc_{index:032x}")
    }

    fn seed_project_finding(engine: &Engine, documents: &[String]) -> String {
        seed_project_finding_with_missing_documents(engine, documents, 0)
    }

    fn seed_project_finding_with_missing_documents(
        engine: &Engine,
        documents: &[String],
        missing: u64,
    ) -> String {
        let runtime = engine.runtime().unwrap();
        let session =
            project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
                .unwrap();
        let draft = place_fixture(documents, missing, runtime.client.client_id());
        session
            .db
            .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
                store::persist(tx, &draft, "test")
            })
            .unwrap();
        draft.id
    }

    fn place_fixture(documents: &[String], missing: u64, client: &str) -> FindingDraft {
        FindingDraft {
            id: "fnd_f0000000000000000000000000000000".into(),
            aliases: Vec::new(),
            alias_anchors: Default::default(),
            canonical_entity: None,
            anchor: FindingAnchor {
                kind: AnchorKind::Project,
                key: "pii".into(),
            },
            finding_type: FindingType::BulkPiiExposure,
            subkind: "low".into(),
            rule: "clairmap.risk/bulk-pii-exposure".into(),
            severity: SeverityDetails {
                base: Severity::Low,
                level: Severity::Low,
                factors: Vec::new(),
            },
            confidence: FindingConfidence {
                version: "finding-confidence-v1".into(),
                prior: 0.9,
                score: 0.9,
                band: ConfidenceBand::High,
                signals: Vec::new(),
            },
            score: RiskScore {
                version: "risk-score-v1".into(),
                score: 2.25,
                severity_weight: 2.5,
                confidence: 0.9,
                importance: 3,
                importance_factor: 1.0,
                importance_source: ImportanceSource::Default,
            },
            title: "大量个人信息暴露".into(),
            remediation: "限制访问".into(),
            impact: Vec::new(),
            evidence: documents
                .iter()
                .enumerate()
                .map(|(index, document)| FindingEvidence {
                    role: EvidenceRole::Location,
                    reference: EvidenceRef::Mention {
                        mention_id: format!("mnt_{index:032x}"),
                        document_id: document.clone(),
                        block_id: "block".into(),
                        span: Span { start: 0, end: 1 },
                        revision: EvidenceRevision {
                            hlc: Hlc {
                                wall_ms: 0,
                                counter: 0,
                            },
                            client_id: client.into(),
                        },
                    },
                    hidden: None,
                    block_kind: None,
                    subkind: None,
                    source: None,
                    origin: None,
                    band: None,
                    first_seen: None,
                    retired: false,
                    unavailable: false,
                    unplaced: false,
                })
                .collect(),
            documents: documents.iter().cloned().collect(),
            evidence_counts: Vec::new(),
            evidence_count: documents.len() as u64 + missing,
            document_count: documents
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len() as u64
                + missing,
            impact_count: 0,
            truncated: missing > 0,
            model_only: false,
            example_only: false,
        }
    }

    #[test]
    fn grf_002_rpt_001_truncated_finding_reports_unverified_places() {
        let env = Env::new();
        let engine = env.engine();
        let doc = import_file(
            &engine,
            &env.root().join("only-known.ini"),
            b"synthetic content",
        );
        let another = import_file(
            &engine,
            &env.root().join("another-known.ini"),
            b"other synthetic content",
        );
        let finding = seed_project_finding_with_missing_documents(
            &engine,
            &[doc.clone(), doc, another.clone()],
            1,
        );
        let runtime = engine.runtime().unwrap();
        let session =
            project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
                .unwrap();
        let mut second = place_fixture(&[another], 1, runtime.client.client_id());
        second.id = "fnd_e0000000000000000000000000000000".into();
        session
            .db
            .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
                store::persist(tx, &second, "test")
            })
            .unwrap();
        let list = command(&engine, "finding.list", json!({}));
        assert_eq!(list["items"][0]["places_incomplete"], true);
        let shown = command(&engine, "finding.show", json!({"id":finding}));
        assert_eq!(shown["finding"]["places_incomplete"], true);
        assert_eq!(shown["finding"]["document_places"][0]["place_count"], 1);
        for mode in ["finding", "evidence"] {
            let expected = if mode == "finding" { 2 } else { 4 };
            let (_, output) = export(
                &engine,
                &env.root().join(format!("partial-{mode}.json")),
                json!({"format":"json", "rows":mode}),
            );
            let rows: Vec<Value> = serde_json::from_str(&output).unwrap();
            assert_eq!(rows.len(), expected);
            for row in &rows {
                assert_eq!(row.get("place_count"), Some(&Value::Null));
                let hint = row["places"]
                    .as_array()
                    .unwrap()
                    .last()
                    .unwrap()
                    .as_str()
                    .unwrap();
                let count = if mode == "finding" && row["id"] == finding {
                    2
                } else {
                    1
                };
                assert!(hint.contains(&format!("位置没有核全，至少 {count} 处")));
                assert!(hint.contains("搜索页按原值搜索"));
                assert!(!hint.contains("--stdin") && !hint.contains("翻完所有页"));
            }
            let (_, output) = export(
                &engine,
                &env.root().join(format!("partial-{mode}.csv")),
                json!({"rows":mode}),
            );
            let rows = csv_fixture_records(&output);
            let id = rows[0].iter().position(|cell| cell == "id").unwrap();
            let place_count = rows[0]
                .iter()
                .position(|cell| cell == "place_count")
                .unwrap();
            assert_eq!(rows.len(), expected + 1);
            for row in &rows[1..] {
                assert_eq!(row[place_count], "");
                let count = if mode == "finding" && row[id] == finding {
                    2
                } else {
                    1
                };
                let hint = row[place_count + 1].lines().last().unwrap();
                assert!(
                    hint.starts_with(&format!("位置没有核全，至少 {count} 处。")),
                    "{mode} CSV 应提示至少 {count} 处，实际为 {hint:?}"
                );
            }
        }
        let decided = command(
            &engine,
            "finding.decide",
            json!({"id":[finding],"as":"fixed","reason":"removed"}),
        );
        assert_eq!(decided["items"][0]["state"], "fixed");
        assert_eq!(decided["place_check_incomplete"], true);
    }

    #[test]
    fn grf_002_truncated_finding_with_matching_documents_requires_active_evidence() {
        let env = Env::new();
        let engine = env.engine();
        let doc = import_file(&engine, &env.root().join("known.ini"), b"synthetic content");
        let finding = seed_project_finding(&engine, &[doc]);
        let runtime = engine.runtime().unwrap();
        let session =
            project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
                .unwrap();
        session.db.write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
            tx.execute("UPDATE rsk_finding_body SET payload=json_set(payload,'$.truncated',json('true')) WHERE finding_id=?1", &[finding.as_str().into()])
        }).unwrap();
        let shown = || command(&engine, "finding.show", json!({"id":finding}));
        assert!(shown()["finding"].get("places_incomplete").is_none());
        session
            .db
            .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
                store::retire(tx, &finding)
            })
            .unwrap();
        let old = shown();
        assert_eq!(old["finding"]["state"], "gone");
        assert_eq!(old["finding"]["places_incomplete"], true);
        session.db.write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
            tx.execute("UPDATE rsk_finding_body SET payload=json_set(payload,'$.truncated',json('false')) WHERE finding_id=?1", &[finding.as_str().into()])
        }).unwrap();
        let complete = shown();
        assert_eq!(complete["finding"]["state"], "gone");
        assert!(complete["finding"].get("places_incomplete").is_none());
    }

    #[test]
    fn grf_007_mixed_removed_decisions_keep_each_places_warning() {
        let env = Env::new();
        let engine = env.engine();
        let (exact, _) = three_places(&env, &engine);
        let partial = import_file(&engine, &env.root().join("partial.ini"), b"other evidence");
        let incomplete =
            seed_project_finding_with_missing_documents(&engine, std::slice::from_ref(&partial), 1);
        let runtime = engine.runtime().unwrap();
        let session =
            project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
                .unwrap();
        let mut complete =
            place_fixture(std::slice::from_ref(&exact), 0, runtime.client.client_id());
        complete.id = "fnd_e0000000000000000000000000000000".into();
        complete.anchor = FindingAnchor {
            kind: AnchorKind::Document,
            key: exact.clone(),
        };
        session
            .db
            .write(OpSpec::new(AuditAction::RiskAnalyze, session.via), |tx| {
                store::persist(tx, &complete, "test")
            })
            .unwrap();
        let receipt = command(
            &engine,
            "finding.decide",
            json!({"id":[incomplete,complete.id],"as":"fixed","reason":"removed"}),
        );
        assert_eq!(receipt["place_check_incomplete"], true);
        let warnings = receipt["remaining_places"].as_array().unwrap();
        assert_eq!(warnings.len(), 2);
        let warning = |doc: &str| {
            warnings
                .iter()
                .find(|row| row["document"]["document_id"] == doc)
                .unwrap()
        };
        assert_eq!(warning(&partial)["places_incomplete"], true);
        assert_eq!(warning(&exact)["places_incomplete"], false);
        assert_eq!(warning(&exact)["document"]["place_count"], 3);
    }

    #[test]
    #[ignore = "共用大容器的开发机计时"]
    fn grf_002_rpt_001_many_findings_share_an_over_limit_container() {
        use crate::modules::ingest::test_support::{TestProject, seed_shared_container_places};
        use std::time::{Duration, Instant};
        for nested in [false, true] {
            let project = TestProject::new();
            let engine = project.env.engine();
            let members: Vec<_> = (1..=1000).map(document_id).collect();
            seed_shared_container_places(&project.session, &members, nested);
            project
                .session
                .db
                .write(
                    OpSpec::new(AuditAction::RiskAnalyze, project.session.via),
                    |tx| {
                        for (index, member) in members.iter().enumerate() {
                            let mut draft = place_fixture(
                                std::slice::from_ref(member),
                                0,
                                project.runtime.client.client_id(),
                            );
                            draft.id = format!("fnd_{index:032x}");
                            draft.anchor = FindingAnchor {
                                kind: AnchorKind::Document,
                                key: member.clone(),
                            };
                            store::persist(tx, &draft, "test")?;
                        }
                        Ok::<_, super::super::Error>(())
                    },
                )
                .unwrap();
            let start = Instant::now();
            let list = command(&engine, "finding.list", json!({"limit":1000}));
            let list_time = start.elapsed();
            let start = Instant::now();
            let (_, output) = export(
                &engine,
                &project.env.root().join("places.json"),
                json!({"format":"json"}),
            );
            let export_time = start.elapsed();
            eprintln!("嵌套={nested}，清单 {list_time:.3?}，按发现导出 {export_time:.3?}");
            let items = list["items"].as_array().unwrap();
            assert_eq!(items.len(), 1000);
            assert!(items.iter().all(|item| item["places_incomplete"] == true));
            let rows: Vec<Value> = serde_json::from_str(&output).unwrap();
            assert_eq!(rows.len(), 1000);
            assert!(
                rows.iter()
                    .all(|row| row.get("place_count") == Some(&Value::Null))
            );
            assert!(list_time <= Duration::from_secs(2) && export_time <= Duration::from_secs(2));
        }
    }

    #[test]
    fn rpt_001_csv_places_fit_excel_line_break_limit() {
        let doc = "doc_example";
        let index =
            ImportPlaceIndex::file_places_fixture(doc, (0..500).map(|n| format!("/a/{n:03}.ini")));
        let (total, paths) =
            export_places(&index, [doc].into_iter(), "project", "finding", true, false);
        assert_eq!(total, Some(500));
        let cell = paths.join("\n");
        assert_eq!(cell.lines().count() - 1, 253);
        assert!(paths[253].contains("还有 247 处没有列在这里"));
    }

    #[test]
    fn rpt_001_csv_place_cleanup_distinguishes_different_paths() {
        let mut used = HashMap::new();
        assert_eq!(csv_path("/a\u{2028}\u{2029}\tb".into(), &mut used), "/ab");
        assert_eq!(csv_path("/ab".into(), &mut used), "/ab［2］");
        assert_eq!(csv_path("/a\u{2028}\u{2029}\tb".into(), &mut used), "/ab");
        assert_eq!(csv_path("/ab［2］".into(), &mut used), "/ab［2］［2］");
    }

    fn command(engine: &Engine, name: &str, params: Value) -> Value {
        let reply = engine.run_command(name, params).unwrap();
        assert!(reply.error.is_none());
        reply.data
    }

    fn export(engine: &Engine, out: &Path, mut params: Value) -> (Value, String) {
        params["out"] = json!(out);
        let result = command(engine, "finding.export", params);
        (result, std::fs::read_to_string(out).unwrap())
    }

    fn import_file(engine: &Engine, path: &Path, bytes: &[u8]) -> String {
        std::fs::write(path, bytes).unwrap();
        let result = command(
            engine,
            "import",
            json!({"paths":[path],"no_parse":true,"on_duplicate":"append"}),
        );
        let batch = command(
            engine,
            "batch.show",
            json!({"batch": result["batch"]["batch_id"]}),
        );
        batch["items"][0]["document_id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn three_places(env: &Env, engine: &Engine) -> (String, String) {
        let bytes = b"synthetic document";
        let document = import_file(engine, &env.root().join("first.txt"), bytes);
        assert_eq!(
            import_file(engine, &env.root().join("second.txt"), bytes),
            document
        );
        let archive = import_file(
            engine,
            &env.root().join("archive.zip"),
            b"synthetic archive",
        );
        let runtime = engine.runtime().unwrap();
        let session =
            project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
                .unwrap();
        let member = crate::modules::ingest::test_support::expand_member(
            &session,
            &archive,
            "old/handoff.txt",
            bytes,
        );
        assert_eq!(member, document);
        let finding = seed_project_finding(engine, std::slice::from_ref(&document));
        (document, finding)
    }

    #[test]
    fn grf_002_ing_009_finding_views_list_multiple_places() {
        let env = Env::new();
        let engine = env.engine();
        let (document, finding) = three_places(&env, &engine);
        let list = command(&engine, "finding.list", json!({}));
        let show = command(&engine, "finding.show", json!({"id": finding}));
        for item in [&list["items"][0], &show["finding"]] {
            assert_eq!(item["document_count"], 1);
            assert_eq!(item["document_places"][0]["document_id"], document);
            assert_eq!(item["document_places"][0]["place_count"], 3);
        }
    }

    #[test]
    fn grf_007_ing_009_removed_decision_lists_imported_places() {
        let env = Env::new();
        let engine = env.engine();
        let (_, finding) = three_places(&env, &engine);
        let receipt = command(
            &engine,
            "finding.decide",
            json!({"id":[finding],"as":"fixed","reason":"removed"}),
        );
        assert_eq!(receipt["items"][0]["state"], "fixed");
        assert_eq!(receipt["remaining_places"][0]["document"]["place_count"], 3);
        assert_eq!(
            receipt["remaining_places"][0]["places"]
                .as_array()
                .unwrap()
                .len(),
            3
        );
    }

    #[test]
    fn ing_009_rpt_001_notes_have_no_file_places() {
        let env = Env::new();
        let engine = env.engine();
        let note = command(
            &engine,
            "note.add",
            json!({"text":"合成随手记","no_parse":true}),
        );
        let doc = note["document_id"].as_str().unwrap();
        seed_project_finding(&engine, &[doc.to_owned()]);
        let list = command(&engine, "finding.list", json!({}));
        assert!(list["items"][0].get("document_places").is_none());
        let shown = command(&engine, "doc.show", json!({"document":doc,"places":true}));
        assert_eq!(shown["import_places"]["place_count"], 0);
        assert_eq!(shown["import_places"]["places"], json!([]));
        let (_, exported) = export(
            &engine,
            &env.root().join("notes.json"),
            json!({"format":"json","without_values":true}),
        );
        let rows: Value = serde_json::from_str(&exported).unwrap();
        assert_eq!(rows[0]["place_count"], 0);
        assert_eq!(rows[0]["places"], json!([]));
    }

    #[test]
    fn rpt_001_place_export_reports_both_format_limits() {
        let doc = "doc_example";
        let index = ImportPlaceIndex::file_places_fixture(
            doc,
            [
                "\u{0001}=a\n".into(),
                "😀".repeat(CSV_CELL_LIMIT / 2),
                "third".into(),
            ],
        );
        let (total, paths) =
            export_places(&index, [doc].into_iter(), "project", "finding", true, false);
        assert_eq!(total, Some(3));
        assert_eq!(paths[0], "=a");
        assert_eq!(paths.len(), 2);
        assert!(paths[1].contains("还有 2 处没有列在这里"));
        assert!(paths[1].contains("clairmap doc show doc_example --project project --places"));
        let mut output = Vec::new();
        let cell = paths.join("\n");
        csv_write(&mut output, [cell.as_str()]).unwrap();
        assert!(output.starts_with(b"\"'=a\n"));
        assert!(cell.encode_utf16().count() < CSV_CELL_LIMIT);

        let index = ImportPlaceIndex::file_places_fixture(
            doc,
            (0..=JSON_PLACE_LIMIT).map(|n| format!("path-{n}")),
        );
        let (total, paths) = export_places(
            &index,
            [doc].into_iter(),
            "project",
            "finding",
            false,
            false,
        );
        assert_eq!(total, Some(10_001));
        assert_eq!(paths.len(), 10_001);
        assert_eq!(paths[9_999], "path-9999");
        assert!(paths[10_000].contains("还有 1 处没有列在这里"));
    }

    #[test]
    fn rpt_001_ing_009_export_lists_places_without_adding_rows() {
        let env = Env::new();
        let engine = env.engine();
        let (first, _) = three_places(&env, &engine);
        let second = import_file(
            &engine,
            &env.root().join("other.txt"),
            b"synthetic other document",
        );
        seed_project_finding(&engine, &[first.clone(), second.clone()]);
        let expected_paths = |doc: Option<&str>| {
            let mut names = Vec::new();
            if doc.is_none_or(|doc| doc == first) {
                names.extend(["first.txt", "second.txt", "archive.zip › old/handoff.txt"]);
            }
            if doc.is_none_or(|doc| doc == second) {
                names.push("other.txt");
            }
            names
        };
        let check = |doc: Option<&str>, count: u64, paths: Vec<&str>| {
            let names = expected_paths(doc);
            assert_eq!(count, names.len() as u64);
            assert_eq!(paths.len(), names.len());
            for name in names {
                assert!(paths.iter().any(|path| path.ends_with(name)), "{name}");
            }
        };
        for format in ["csv", "json"] {
            for rows in ["finding", "evidence"] {
                for without_values in [false, true] {
                    let out = env.root().join(format!("{rows}-{without_values}.{format}"));
                    let (result, output) = export(
                        &engine,
                        &out,
                        json!({"format":format,"rows":rows,"without_values":without_values}),
                    );
                    let expected_rows = if rows == "finding" { 1 } else { 2 };
                    assert_eq!(result["items"], expected_rows);
                    if format == "csv" {
                        let records = csv_fixture_records(&output);
                        let header = &records[0];
                        let last = header.len() - 2;
                        assert_eq!(&header[last..], ["place_count", "places"]);
                        assert_eq!(header.iter().any(|field| field == "value"), !without_values);
                        let doc_column = header.iter().position(|field| field == "document_id");
                        assert_eq!(records.len() - 1, expected_rows);
                        for record in &records[1..] {
                            assert_eq!(record.len(), header.len());
                            check(
                                doc_column.map(|column| record[column].as_str()),
                                record[last].parse().unwrap(),
                                record[last + 1].lines().collect(),
                            );
                        }
                    } else {
                        let rows: Vec<Value> = serde_json::from_str(&output).unwrap();
                        assert_eq!(rows.len(), expected_rows);
                        for row in rows {
                            assert_eq!(row.get("value").is_some(), !without_values);
                            check(
                                row["evidence"]["reference"]["document_id"].as_str(),
                                row["place_count"].as_u64().unwrap(),
                                row["places"]
                                    .as_array()
                                    .unwrap()
                                    .iter()
                                    .map(|path| path.as_str().unwrap())
                                    .collect(),
                            );
                        }
                    }
                }
            }
        }
    }

    /// 导出夹具里的字段都带引号；按记录辨认格内换行与转义引号。
    fn csv_fixture_records(output: &str) -> Vec<Vec<String>> {
        let mut records = Vec::new();
        let mut record = Vec::new();
        let mut field = String::new();
        let mut quoted = false;
        let mut bytes = output.chars().peekable();
        while let Some(character) = bytes.next() {
            if character == '"' {
                if quoted && bytes.next_if_eq(&'"').is_some() {
                    field.push('"');
                } else {
                    quoted = !quoted;
                }
            } else if !quoted && character == ',' {
                record.push(std::mem::take(&mut field));
            } else if !quoted && character == '\r' {
                assert_eq!(bytes.next(), Some('\n'));
                record.push(std::mem::take(&mut field));
                records.push(std::mem::take(&mut record));
            } else {
                assert!(quoted);
                field.push(character);
            }
        }
        assert!(!quoted && field.is_empty() && record.is_empty());
        records
    }
    fn document_distribution(
        format: &str,
        output: &str,
        with_values: bool,
    ) -> BTreeMap<String, usize> {
        let mut counts = BTreeMap::new();
        if format == "json" {
            let rows: Vec<Value> = serde_json::from_str(output).unwrap();
            for row in rows {
                assert_eq!(row["evidence_count"], 286);
                assert_eq!(row["document_count"], 28);
                assert_eq!(row.get("value").is_some(), with_values);
                assert_eq!(row["unavailable"], true);
                let document = row["evidence"]["reference"]["document_id"]
                    .as_str()
                    .unwrap();
                *counts.entry(document.to_owned()).or_default() += 1;
            }
        } else {
            let mut lines = output.lines();
            let fields: Vec<_> = lines.next().unwrap().split(',').collect();
            assert_eq!(fields.contains(&"\"value\""), with_values);
            assert_eq!(fields[9..=10], ["\"evidence_count\"", "\"document_count\""]);
            assert_eq!(fields[13], "\"document_id\"");
            assert_eq!(
                fields[fields.len() - 3..],
                ["\"unavailable\"", "\"place_count\"", "\"places\""]
            );
            for line in lines {
                // 测试资料的这些列只含固定标识、计数与空值，含逗号的引用 JSON 在后面。
                let fields: Vec<_> = line.splitn(15, ',').collect();
                assert_eq!(fields[9..=10], ["\"286\"", "\"28\""]);
                let old_fields = line
                    .strip_suffix(",\"\",\"\",\"false\",\"true\",\"0\",\"\"")
                    .unwrap();
                assert_eq!(old_fields.ends_with(",\"\""), with_values);
                *counts
                    .entry(fields[13].trim_matches('"').to_owned())
                    .or_default() += 1;
            }
        }
        counts
    }

    #[test]
    fn grf_007_rpt_001_export_appends_disposition_fields_to_both_row_types() {
        let env = Env::new();
        let engine = env.engine();
        let finding = seed_project_finding(&engine, &[document_id(0)]);
        let until = "2099-12-18";
        command(
            &engine,
            "finding.decide",
            json!({"id": [finding], "as": "accepted", "reason": "business_need", "until": until}),
        );
        let old_header = [
            "id",
            "type",
            "subkind",
            "severity",
            "score",
            "confidence",
            "state",
            "anchor_kind",
            "anchor_key",
            "evidence_count",
            "document_count",
            "example_only",
            "filename",
        ];
        for rows in ["finding", "evidence"] {
            for without_values in [false, true] {
                let mut expected_header = old_header.to_vec();
                if rows == "evidence" {
                    expected_header.extend([
                        "document_id",
                        "block_id",
                        "span_start",
                        "span_end",
                        "hidden",
                        "reference",
                    ]);
                }
                if !without_values {
                    expected_header.push("value");
                }
                expected_header.extend(["disposition", "until", "acceptance_expired"]);
                if rows == "evidence" {
                    expected_header.push("unavailable");
                }
                expected_header.extend(["place_count", "places"]);
                let expected_header = expected_header
                    .iter()
                    .map(|field| format!("\"{field}\""))
                    .collect::<Vec<_>>()
                    .join(",");
                let mut params =
                    json!({"rows": rows, "format": "csv", "without_values": without_values});
                let (_, output) = export(
                    &engine,
                    &env.root().join(format!("{rows}-{without_values}.csv")),
                    params.clone(),
                );
                let mut lines = output.lines();
                assert_eq!(
                    lines.next(),
                    Some(expected_header.as_str()),
                    "原有列顺序固定，在末尾追加导入位置"
                );
                let availability = if rows == "evidence" { ",\"true\"" } else { "" };
                assert!(lines.next().unwrap().ends_with(&format!(
                    ",\"accepted\",\"{until}\",\"false\"{availability},\"0\",\"\""
                )));

                params["format"] = json!("json");
                let (_, output) = export(
                    &engine,
                    &env.root().join(format!("{rows}-{without_values}.json")),
                    params,
                );
                let exported: Vec<Value> = serde_json::from_str(&output).unwrap();
                assert_eq!(exported.len(), 1);
                let row = &exported[0];
                assert_eq!(row["id"], finding);
                assert_eq!(row["state"], "accepted");
                assert_eq!(row.get("value").is_some(), !without_values);
                assert_eq!(row.get("evidence").is_some(), rows == "evidence");
                assert_eq!(row["disposition"], "accepted");
                assert_eq!(row["until"], until);
                assert_eq!(row["acceptance_expired"], false);
                assert_eq!(
                    row.get("unavailable"),
                    (rows == "evidence").then_some(&Value::Bool(true))
                );

                let mut legacy = row.as_object().unwrap().clone();
                for field in [
                    "disposition",
                    "until",
                    "acceptance_expired",
                    "unavailable",
                    "place_count",
                    "places",
                ] {
                    legacy.remove(field);
                }
                let legacy: FindingExportRow =
                    serde_json::from_value(Value::Object(legacy)).unwrap();
                assert_eq!(legacy.id, finding);
                assert_eq!(legacy.disposition, None);
                assert_eq!(legacy.until, None);
                assert!(!legacy.acceptance_expired);
                assert_eq!(legacy.unavailable, None);
            }
        }
    }

    #[test]
    fn grf_007_rpt_001_export_keeps_the_latest_disposition_after_expiry() {
        let env = Env::new();
        let engine = env.engine();
        let finding = seed_project_finding(&engine, &[document_id(0)]);
        let runtime = engine.runtime().unwrap();
        let session =
            project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
                .unwrap();
        let until = "2000-02-01";
        decision::decide_with_clock(
            &session,
            &runtime.client,
            serde_json::from_value(
                json!({"id": [finding], "as": "accepted", "reason": "business_need", "until": until}),
            )
            .unwrap(),
            || 946_684_800_000,
        )
        .unwrap();

        let (_, output) = export(
            &engine,
            &env.root().join("expired.json"),
            json!({"format": "json", "state": ["new"]}),
        );
        let rows: Vec<FindingExportRow> = serde_json::from_str(&output).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].state, FindingState::New);
        assert_eq!(rows[0].disposition, Some(Disposition::Accepted));
        assert_eq!(rows[0].until.as_deref(), Some(until));
        assert!(rows[0].acceptance_expired);
    }

    #[test]
    fn grf_002_rpt_001_rpt_002_export_evidence_by_document() {
        let env = Env::new();
        let engine = env.engine();
        let a = document_id(0);
        let b = document_id(1);
        // 复现同一项目级发现由 28 份文档共 286 处证据支撑的情形。
        let all: BTreeMap<_, _> = (0..28)
            .map(|index| {
                (
                    document_id(index),
                    match index {
                        0 => 2,
                        1 => 1,
                        2..=24 => 11,
                        _ => 10,
                    },
                )
            })
            .collect();
        let documents: Vec<_> = all
            .iter()
            .flat_map(|(id, count)| std::iter::repeat_n(id.clone(), *count))
            .collect();
        let finding = seed_project_finding(&engine, &documents);

        for doc in [&a, &b] {
            let list = command(&engine, "finding.list", json!({"doc": doc}));
            assert_eq!(list["items"].as_array().unwrap().len(), 1);
            assert_eq!(list["items"][0]["id"], finding);
        }

        for format in ["csv", "json"] {
            let mut results = Vec::new();
            for (tag, doc, with_values) in [
                ("all", None, true),
                ("a", Some(&a), false),
                ("b", Some(&b), false),
            ] {
                let out = env.root().join(format!("{tag}.{format}"));
                let (result, output) = export(
                    &engine,
                    &out,
                    json!({
                        "doc": doc, "type": ["bulk_pii_exposure"], "rows": "evidence", "format": format, "without_values": !with_values
                    }),
                );
                let distribution = document_distribution(format, &output, with_values);
                assert_eq!(result["items"], distribution.values().sum::<usize>());
                assert_eq!(result["with_values"], with_values);

                let log = command(
                    &engine,
                    "log.query",
                    json!({"action": ["export"], "limit": 1}),
                );
                let event = &log["events"][0];
                assert_eq!(event["outcome"], "success");
                assert_eq!(event["detail"]["scope"], "findings");
                assert_eq!(event["detail"]["rows"], "evidence");
                for field in ["format", "items", "with_values"] {
                    assert_eq!(event["detail"][field], result[field]);
                }
                assert_eq!(
                    event["detail"]["filters"]["doc"],
                    usize::from(doc.is_some())
                );
                results.push(distribution);
            }
            let rows: Vec<_> = results
                .iter()
                .map(|docs| docs.values().sum::<usize>())
                .collect();
            assert_eq!(
                rows,
                [286, 2, 1],
                "{format} 无文档筛选、筛选 A、筛选 B 的行数"
            );
            assert_eq!(
                results,
                [
                    all.clone(),
                    BTreeMap::from([(a.clone(), 2)]),
                    BTreeMap::from([(b.clone(), 1)])
                ]
            );
        }
    }

    #[test]
    fn grf_002_rpt_001_export_evidence_advances_past_pages_without_matches() {
        let env = Env::new();
        let engine = env.engine();
        let a = document_id(0);
        let b = document_id(1);
        // 提及 ID 按编号排序：前两页全是 A，B 分别在第三、第四页。
        let mut documents = vec![a.clone(); 1537];
        documents[1024] = b.clone();
        documents[1536] = b.clone();
        seed_project_finding(&engine, &documents);

        let (result, output) = export(
            &engine,
            &env.root().join("later.json"),
            json!({
                "doc": b, "rows": "evidence", "format": "json", "without_values": true
            }),
        );
        assert_eq!(result["items"], 2, "前两页过滤为空后仍应继续读取");
        let rows: Vec<FindingExportRow> = serde_json::from_str(&output).unwrap();
        let matching: Vec<_> = rows
            .into_iter()
            .map(|row| match row.evidence.unwrap().reference {
                EvidenceRef::Mention {
                    document_id,
                    mention_id,
                    ..
                } => (document_id, mention_id),
                _ => panic!("应导出提及证据"),
            })
            .collect();
        assert_eq!(
            matching,
            [
                (b.clone(), format!("mnt_{:032x}", 1024)),
                (b, format!("mnt_{:032x}", 1536))
            ]
        );
    }

    #[test]
    fn rpt_001_unavailable_external_reference_clears_csv_navigation() {
        let document = document_id(0);
        let block = "blk_00000000000000000000000000000001";
        let row: FindingExportRow = serde_json::from_value(json!({
            "id": "fnd_00000000000000000000000000000001",
            "type": "external_reference_honeytoken", "subkind": "hyperlink",
            "severity": "medium", "score": 1.0, "confidence": 0.8, "state": "new",
            "anchor": {"kind": "document", "key": document},
            "evidence_count": 1, "document_count": 1, "unavailable": true, "place_count": 0,
            "evidence": {
                "role": "location", "hidden": "text", "unavailable": true,
                "reference": {"kind": "external_reference", "document_id": document,
                    "ref_kind": "hyperlink", "target_key": "fixture-target", "block_id": block}
            }
        }))
        .unwrap();
        let params = serde_json::from_value(json!({
            "out": "evidence.csv", "rows": "evidence", "without_values": true
        }))
        .unwrap();
        let mut output = Vec::new();
        write_row(&mut output, &params, &row, &mut 0).unwrap();
        let output = String::from_utf8(output).unwrap();
        assert_eq!(
            output.split(',').skip(14).take(4).collect::<Vec<_>>(),
            ["\"\"", "\"\"", "\"\"", "\"text\""]
        );
        assert!(output.contains(&format!("\"\"block_id\"\":\"\"{block}\"\"")));
        assert!(output.ends_with(",\"true\",\"0\",\"\"\r\n"));
    }

    #[test]
    fn grf_002_rpt_001_csv_neutralizes_formula_prefixes_and_quotes_fields() {
        let mut output = Vec::new();
        csv_write(&mut output, ["=a", "+b", "-c", "@d", "\te", "\rf", "a,\"b"]).unwrap();
        assert_eq!(
            output,
            b"\"'=a\",\"'+b\",\"'-c\",\"'@d\",\"'\te\",\"'\rf\",\"a,\"\"b\"\r\n"
        );
    }
}
