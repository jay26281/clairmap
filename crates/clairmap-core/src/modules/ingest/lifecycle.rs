//! 资料生命周期的只读接缝（D162–D165）。仅历史可由版本入口读，不能当活证据。

use std::collections::{BTreeMap, BTreeSet};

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

/// 里面 [`document_visibility`] 为现行的那些，一条语句查完。资料多时不要逐份查：语句每换一次绑定值就重新编译，
/// 内存保护开着时每次编译又要锁几十次页，几千份就要几秒。
pub(crate) fn current_documents(
    view: &Query<'_>,
    documents: &[String],
) -> Result<BTreeSet<String>, SqlError> {
    if documents.is_empty() {
        return Ok(BTreeSet::new());
    }
    let ids = serde_json::to_string(documents).map_err(|_| SqlError::row_shape(0))?;
    let current = current_clause(view)?;
    Ok(view
        .query_all(
            &format!(
                "SELECT d.document_id FROM json_each(?1) j CROSS JOIN ing_document d ON d.document_id=j.value
                 WHERE d.deleted=0{current}"
            ),
            &[ids.as_str().into()],
            |row| row.get_text(0),
        )?
        .into_iter()
        .collect())
}

/// 这一时刻是不是这份资料的某个出处被撤下的事务。注销资料时，提及与出处在同一事务里打墓碑；
/// 重新解析、重新抽取都不动出处，所以两个时刻相同就是因注销而退役的。
pub(crate) fn origin_retired_at(
    view: &Query<'_>,
    document: &str,
    at: i64,
) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM ing_provenance
           WHERE document_id=?1 AND deleted=1 AND updated_hlc=?2)",
        &[document.into(), at.into()],
    )? != 0)
}

/// 这一时刻起，这份资料有没有出处被撤下过。
pub(crate) fn origin_retired_since(
    view: &Query<'_>,
    document: &str,
    at: i64,
) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT EXISTS(SELECT 1 FROM ing_provenance
           WHERE document_id=?1 AND deleted=1 AND updated_hlc>=?2)",
        &[document.into(), at.into()],
    )? != 0)
}

/// 资料当前仍在用的出处中，最早一次放进项目的时间。
#[allow(dead_code)]
pub(crate) fn document_arrival_hlc(
    view: &Query<'_>,
    document: &str,
) -> Result<Option<i64>, SqlError> {
    Ok(view
        .query_opt(
            "SELECT min(coalesce(updated_hlc,created_hlc)) FROM ing_provenance
             WHERE document_id=?1 AND deleted=0",
            &[document.into()],
            |row| row.get_opt_i64(0),
        )?
        .flatten())
}

/// 多份资料各自当前仍在用的出处中，分别取最早一次放进项目的时间。
pub(crate) fn document_arrival_hlcs(
    view: &Query<'_>,
    documents: &BTreeSet<String>,
) -> Result<BTreeMap<String, i64>, SqlError> {
    if documents.is_empty() {
        return Ok(BTreeMap::new());
    }
    let documents = serde_json::to_string(documents).map_err(|_| SqlError::row_shape(0))?;
    view.query_all(
        "SELECT p.document_id, min(coalesce(p.updated_hlc,p.created_hlc))
         FROM json_each(?1) j JOIN ing_provenance p ON p.document_id=j.value
         WHERE p.deleted=0 GROUP BY p.document_id",
        &[documents.as_str().into()],
        |row| Ok((row.get_text(0)?, row.get_i64(1)?)),
    )
    .map(|rows| rows.into_iter().collect())
}

/// 问答引用边界只接受当前资料的 epoch。还须核项目、所用出处/版本、有效解析代及提及修订；
/// `doc locate` 的相应选择器复核这些字段，不得用显式 `note show --version` 的历史窗口作活上下文。
pub(super) fn current_epoch(
    view: &Query<'_>,
    document: &str,
) -> Result<Option<EvidenceRevision>, SqlError> {
    Ok(state(view, document)?.and_then(|(_, epoch)| epoch))
}

/// 从旧模型输入证明反查可能的资料。一次入库可共用修订，须保留所有匹配者。
pub(crate) fn legacy_model_revision_documents(
    view: &Query<'_>,
    revision: &EvidenceRevision,
) -> Result<Vec<String>, SqlError> {
    let hlc = revision.hlc.pack().map_err(|_| SqlError::row_shape(0))?;
    super::store::lifecycle::documents_matching_revision(
        view,
        hlc,
        &revision.client_id,
        installed(view)?,
    )
}

#[cfg(test)]
pub(crate) fn visibility_fixture(
    tx: &mut crate::infra::db::Tx<'_>,
    document: &str,
    visibility: DocumentVisibility,
) -> Result<(), SqlError> {
    super::store::lifecycle::set_visibility(tx, document, visibility)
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
