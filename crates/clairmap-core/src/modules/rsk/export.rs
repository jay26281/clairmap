//! 直接写入用户指定的导出文件。CSV 字段统一防公式执行并按 RFC 4180 转义。

use std::io::Write;

use clairmap_contracts::finding::*;

use super::{
    Error, Filter,
    read::{ReadContext, SubjectValues},
    store,
};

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
        csv_write(writer, header)?;
    } else {
        write!(writer, "[").map_err(|_| Error::Internal)?;
    }
    let mut after = None;
    let mut last_filename: Option<(String, String)> = None;
    loop {
        let (findings, next) = context.page(filter, FindingSort::Severity, after.as_ref(), 128)?;
        for finding in findings {
            let (summary, until) = context.summary_with_until(&finding, None)?;
            let (value, filename) = if params.without_values {
                let filename = match summary.subject {
                    FindingSubject::Document { filename, .. } => Some(filename),
                    _ => None,
                };
                (None, filename)
            } else {
                match context.values(&finding)? {
                    SubjectValues::Value(value) => (Some(value), None),
                    SubjectValues::Filename(name) => (Some(String::new()), Some(name)),
                    SubjectValues::None => (Some(String::new()), None),
                }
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
            };
            if params.rows == FindingExportRows::Finding {
                write_row(writer, params, &row, &mut count)?;
                continue;
            }
            let mut position = String::new();
            let mut unplaced = None;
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
                    row.filename = if let Some(doc) = document {
                        if last_filename.as_ref().is_none_or(|(id, _)| id != doc) {
                            last_filename = Some((doc.to_owned(), context.filename(doc)?));
                        }
                        last_filename.as_ref().map(|(_, filename)| filename.clone())
                    } else {
                        None
                    };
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

fn csv_write<'a>(
    writer: &mut impl Write,
    cells: impl IntoIterator<Item = &'a str>,
) -> Result<(), Error> {
    for (index, cell) in cells.into_iter().enumerate() {
        if index != 0 {
            write!(writer, ",").map_err(|_| Error::Internal)?;
        }
        let prefix = if cell.starts_with(['=', '+', '-', '@', '\t', '\r']) {
            "'"
        } else {
            ""
        };
        write!(writer, "\"{prefix}{}\"", cell.replace('"', "\"\"")).map_err(|_| Error::Internal)?;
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
        let runtime = engine.runtime().unwrap();
        let session =
            project::open_session_for_read(&runtime.project_env(), &runtime.default_project_id)
                .unwrap();
        let draft = FindingDraft {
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
                            client_id: runtime.client.client_id().into(),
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
            evidence_count: documents.len() as u64,
            document_count: documents
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len() as u64,
            impact_count: 0,
            truncated: false,
            model_only: false,
            example_only: false,
        };
        session
            .db
            .write(
                OpSpec::new(AuditAction::RiskAnalyze, session.via).target(&session.id),
                |tx| store::persist(tx, &draft, "test"),
            )
            .unwrap();
        draft.id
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
            assert_eq!(fields.last().copied(), Some("\"unavailable\""));
            for line in lines {
                // 测试资料的这些列只含固定标识、计数与空值，含逗号的引用 JSON 在后面。
                let fields: Vec<_> = line.splitn(15, ',').collect();
                assert_eq!(fields[9..=10], ["\"286\"", "\"28\""]);
                let old_fields = line.strip_suffix(",\"\",\"\",\"false\",\"true\"").unwrap();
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
                    "处置列顺序固定，证据可用性列追加在末尾"
                );
                let availability = if rows == "evidence" { ",\"true\"" } else { "" };
                assert!(lines.next().unwrap().ends_with(&format!(
                    ",\"accepted\",\"{until}\",\"false\"{availability}"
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
                for field in ["disposition", "until", "acceptance_expired", "unavailable"] {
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
            "evidence_count": 1, "document_count": 1, "unavailable": true,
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
        assert!(output.ends_with(",\"true\"\r\n"));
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
