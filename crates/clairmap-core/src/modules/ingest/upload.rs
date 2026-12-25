//! 从内存接收小文件。与本地路径导入共用对象准备、文档判重、解析入队与批次报告。

use clairmap_contracts::audit::AuditAction;
use clairmap_contracts::ingest::{DuplicatePolicy, ImportReport, ReadAs, codes};

use super::content::{self, ContentContext, FileOrigin, ProvenanceKind};
use super::report::{self, RunExtras};
use super::store::{self, Counts, NewBatch, NewItem, NewRun};
use super::{IngestError, normalize_source};
use crate::infra::db::{AuditDetail, OpSpec};
use crate::infra::ids::{HmacIds, uuid_v7};
use crate::modules::project::ProjectSession;

pub(crate) fn run_upload(
    session: &ProjectSession,
    name: &str,
    bytes: &[u8],
    source: Option<&str>,
    on_duplicate: DuplicatePolicy,
    read_as: Option<ReadAs>,
) -> Result<ImportReport, IngestError> {
    let source = source.map(normalize_source).transpose()?.flatten();
    let batch_id = uuid_v7()?;
    let path = format!("mcp-upload://{name}");
    let ids = HmacIds::new(session.keys.id_key());
    let item = content::file_item_ids(&ids, &batch_id, path.as_bytes())?;
    let prepared = content::prepare_bytes(session, bytes)?;
    let spec = OpSpec::new(AuditAction::Import, session.via).target(&batch_id);
    // 回执要拿明写的读法与实际派发的核对（D201）；没有明写时和从前一样不记请求。
    let request = read_as.map(|value| serde_json::json!({ "read_as": value.as_str() }).to_string());
    session.db.write(spec, |tx| -> Result<(), IngestError> {
        let now = i64::try_from(tx.hlc().wall_ms).unwrap_or(i64::MAX);
        store::insert_batch(
            tx,
            &NewBatch {
                batch_id: &batch_id,
                kind: codes::kind::IMPORT,
                source: source.as_deref(),
                on_duplicate: content::duplicate_policy_text(on_duplicate),
            },
        )?;
        let recorded = content::record_content(
            tx,
            &prepared,
            &ContentContext {
                on_duplicate,
                source: source.as_deref(),
                kind: ProvenanceKind::File {
                    batch_id: &batch_id,
                    ordinal: 0,
                    origin: FileOrigin {
                        provenance_id: &item.provenance_id,
                        method: codes::method::FILE,
                        parent_document_id: None,
                        relation: None,
                        abs_path: &path,
                        path_raw: None,
                        rel_path: None,
                        file_name: name,
                        size: Some(prepared.size),
                        modified_ms: None,
                        created_ms: None,
                        zone_raw: None,
                        origin_url: None,
                        referrer_url: None,
                        zone_id: None,
                    },
                },
            },
        )?;
        let (status, counts) = if recorded.new_document {
            (
                codes::status::IMPORTED,
                Counts {
                    imported: 1,
                    bytes_new: prepared.size,
                    ..Counts::default()
                },
            )
        } else {
            (
                codes::status::DUPLICATE,
                Counts {
                    duplicate: 1,
                    restored: u64::from(recorded.restored),
                    bytes_dup: prepared.size,
                    ..Counts::default()
                },
            )
        };
        let counts = Counts {
            files_seen: 1,
            repaired: u64::from(prepared.object.repaired),
            ..counts
        };
        store::upsert_item(
            tx,
            &NewItem {
                batch_id: &batch_id,
                item_key: &item.item_key,
                seq: 0,
                entry: codes::entry::FILE,
                status,
                reason: None,
                provenance_id: recorded.provenance_id.as_deref(),
                document_id: Some(&prepared.document_id),
                path: &path,
                path_raw: None,
                size: Some(prepared.size),
                finished_ms: now,
                restored: (!recorded.new_document).then_some(recorded.restored),
            },
        )?;
        let requested = read_as.filter(|_| super::read_as::supports_name(name));
        if let Some(requested) = requested {
            super::read_as::register_item(
                tx,
                &batch_id,
                &item.item_key,
                &prepared.document_id,
                requested,
                None,
            )?;
        }
        store::insert_run(
            tx,
            &NewRun {
                batch_id: &batch_id,
                state: codes::state::DONE,
                request: request.as_deref(),
                request_key: None,
                started_ms: now,
                finished_ms: Some(now),
                counts,
            },
        )?;
        let detail = AuditDetail::new()
            .label("method", "mcp_upload")
            .count("files", 1)
            .count("bytes", prepared.size);
        let detail = super::read_as::audit(&tx.query_view(), &batch_id, read_as, detail)?;
        tx.set_detail(detail);
        Ok(())
    })?;
    report::import_report(
        session,
        &batch_id,
        1,
        RunExtras {
            resumed: false,
            repaired_objects: u64::from(prepared.object.repaired),
            limits_hit: vec![],
            roots: vec![],
        },
    )
}
