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
        csv_write(writer, header)?;
    } else {
        write!(writer, "[").map_err(|_| Error::Internal)?;
    }
    let mut after = None;
    loop {
        let (findings, next) = context.page(filter, FindingSort::Severity, after.as_ref(), 128)?;
        for finding in findings {
            let summary = context.summary(&finding, None)?;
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
            };
            if params.rows == FindingExportRows::Finding {
                write_row(writer, params, &row, &mut count)?;
                continue;
            }
            let mut position = String::new();
            let subject_value = row.value.clone();
            loop {
                let evidence =
                    store::evidence(context.graph.view, &row.id, &position, 512, finding.active)?;
                if evidence.is_empty() {
                    break;
                }
                for (key, mut evidence, first) in evidence {
                    position = key;
                    if let Some(doc) = store::evidence_document(&evidence.reference) {
                        row.filename = Some(context.filename(doc)?);
                    } else {
                        row.filename = None;
                    }
                    if !params.without_values {
                        row.value = context
                            .reference_label(&evidence.reference)?
                            .or_else(|| subject_value.clone());
                    }
                    context.verify_evidence(&mut evidence, first)?;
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
                EvidenceRef::Mention { block_id, span, .. } => (
                    block_id.clone(),
                    span.start.to_string(),
                    span.end.to_string(),
                ),
                EvidenceRef::ExternalReference { block_id, .. } => (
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
    use super::*;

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
