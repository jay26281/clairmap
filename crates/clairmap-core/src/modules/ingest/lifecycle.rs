//! 资料生命周期的只读接缝（D162–D165）。仅历史可由版本入口读，不能当活证据。

use clairmap_contracts::{common::Hlc, location::EvidenceRevision};

use crate::infra::db::{Query, SqlError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DocumentVisibility {
    Current,
    History,
    Deleted,
}

fn installed(view: &Query<'_>) -> Result<bool, SqlError> {
    // 旧的只读 search text 路径可在 v3 库使用；缺表不是让新命令升级数据库的理由。
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='ing_doc_lifecycle')",
        &[],
    )? == 1)
}

/// 用在已经列出 `d` 别名的文档查询；表不存在时沿用旧库的可见性。
pub(super) fn current_clause(view: &Query<'_>) -> Result<&'static str, SqlError> {
    Ok(if installed(view)? {
        " AND NOT EXISTS (SELECT 1 FROM ing_doc_lifecycle l \
          WHERE l.document_id=d.document_id AND l.visibility<>'current')"
    } else {
        ""
    })
}

fn state(
    view: &Query<'_>,
    document: &str,
) -> Result<Option<(DocumentVisibility, Option<EvidenceRevision>)>, SqlError> {
    let sql = if installed(view)? {
        "SELECT d.deleted, coalesce(l.visibility,'current'), coalesce(l.epoch_hlc,d.updated_hlc,d.created_hlc), \
          coalesce(l.epoch_by,d.updated_by,d.created_by) FROM ing_document d \
          LEFT JOIN ing_doc_lifecycle l ON l.document_id=d.document_id WHERE d.document_id=?1"
    } else {
        "SELECT deleted,'current',coalesce(updated_hlc,created_hlc),coalesce(updated_by,created_by) \
          FROM ing_document WHERE document_id=?1"
    };
    view.query_opt(sql, &[document.into()], |row| {
        if row.get_i64(0)? != 0 {
            return Ok((DocumentVisibility::Deleted, None));
        }
        let visibility = match row.get_text(1)?.as_str() {
            "current" => DocumentVisibility::Current,
            "history" => DocumentVisibility::History,
            "deleted" => DocumentVisibility::Deleted,
            _ => return Err(SqlError::row_shape(1)),
        };
        let revision = if visibility == DocumentVisibility::Current {
            Some(EvidenceRevision {
                hlc: Hlc::unpack(row.get_i64(2)?).map_err(|_| SqlError::row_shape(2))?,
                client_id: row.get_text(3)?,
            })
        } else {
            None
        };
        Ok((visibility, revision))
    })
}

/// 缺文档为 `None`；事实墓碑始终优先于本机的物化状态。
pub(crate) fn document_visibility(
    view: &Query<'_>,
    document: &str,
) -> Result<Option<DocumentVisibility>, SqlError> {
    Ok(state(view, document)?.map(|(visibility, _)| visibility))
}

/// 问答引用边界只接受当前资料的 epoch。还须核项目、所用出处/版本、有效解析代及提及修订；
/// `doc locate` 的相应选择器复核这些字段，不得用显式 `note show --version` 的历史窗口作活上下文。
pub(super) fn current_epoch(
    view: &Query<'_>,
    document: &str,
) -> Result<Option<EvidenceRevision>, SqlError> {
    Ok(state(view, document)?.and_then(|(_, epoch)| epoch))
}

#[cfg(test)]
pub(crate) fn visibility_fixture(
    tx: &mut crate::infra::db::Tx<'_>,
    document: &str,
    visibility: DocumentVisibility,
) -> Result<(), SqlError> {
    let text = match visibility {
        DocumentVisibility::Current => "current",
        DocumentVisibility::History => "history",
        DocumentVisibility::Deleted => "deleted",
    };
    let client = tx.client_id().to_owned();
    let hlc = tx.hlc_packed();
    tx.execute(
        "INSERT INTO ing_doc_lifecycle(document_id,visibility,epoch_hlc,epoch_by) VALUES(?1,?2,?3,?4) \
         ON CONFLICT(document_id) DO UPDATE SET visibility=excluded.visibility,epoch_hlc=excluded.epoch_hlc,epoch_by=excluded.epoch_by",
        &[document.into(), text.into(), hlc.into(), (&client).into()],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modules::ingest::{
        self,
        test_support::{TestProject, write_tx},
    };
    use clairmap_contracts::cli::ErrorCode;
    use serde_json::json;

    #[test]
    fn log_003_unconnected_lifecycle_mutations_are_not_registered() {
        for name in ["note.edit", "note.delete", "doc.delete", "doc.gc"] {
            assert!(
                crate::commands::find(name).is_none(),
                "未接齐事务保护时不得登记 {name}"
            );
        }
    }

    #[test]
    fn nte_003_history_fails_live_reads_but_retains_object_and_epoch_is_reissued() {
        let p = TestProject::new();
        let engine = p.env.engine();
        let reply = engine
            .run_command(
                "note.add",
                json!({"text":"生命周期测试记录", "no_parse":true}),
            )
            .unwrap();
        let doc = reply.data["document_id"].as_str().unwrap();
        let loc = || {
            p.session
                .db
                .read(|view| ingest::location_document(view, doc))
                .unwrap()
        };
        let before = loc().unwrap();
        let prior = json!({"document": doc, "note": reply.data["note_id"],
            "version": p.session.db.read(|view| crate::modules::note::search_version(view, doc, None)).unwrap().unwrap().version_id,
            "expect_epoch": format!("{}:{}:{}", before.hlc.wall_ms, before.hlc.counter, before.client_id) });
        assert_eq!(
            engine
                .run_command("doc.locate", prior.clone())
                .unwrap()
                .data["state"],
            "exact"
        );
        write_tx(&p.session, |tx| {
            visibility_fixture(tx, doc, DocumentVisibility::History)
        });
        p.session
            .db
            .read(|view| {
                assert_eq!(
                    document_visibility(view, doc)?,
                    Some(DocumentVisibility::History)
                );
                assert!(!ingest::search_document(view, doc)?);
                assert!(ingest::parse_input(view, doc)?.is_none());
                assert!(ingest::retained_input(view, doc)?.is_some());
                assert!(
                    !ingest::search_document_ids(view, "", 100)?
                        .iter()
                        .any(|id| id == doc)
                );
                Ok(())
            })
            .unwrap();
        assert!(loc().is_none());
        for cmd in ["doc.show", "doc.provenance"] {
            let error = engine
                .run_command(cmd, json!({"document":doc}))
                .unwrap_err();
            assert_eq!(error.code, ErrorCode::NotFound);
        }
        let list = engine.run_command("doc.list", json!({})).unwrap();
        assert!(list.data["documents"].as_array().unwrap().is_empty());
        let filtered = engine
            .run_command("search.filter", json!({"kind":"note"}))
            .unwrap();
        assert!(filtered.data["documents"].as_array().unwrap().is_empty());
        write_tx(&p.session, |tx| {
            visibility_fixture(tx, doc, DocumentVisibility::Current)
        });
        let new = loc().unwrap();
        assert!(new.hlc > before.hlc, "不能复用旧的引用 epoch");
        let stale = engine.run_command("doc.locate", prior).unwrap();
        assert_eq!(stale.data["state"], "superseded");
        assert!(stale.data["windows"].as_array().unwrap().is_empty());
        write_tx(&p.session, |tx| {
            visibility_fixture(tx, doc, DocumentVisibility::Deleted)
        });
        assert!(loc().is_none());
        assert!(
            p.session
                .db
                .read(|view| ingest::retained_input(view, doc))
                .unwrap()
                .is_none()
        );
    }
}
