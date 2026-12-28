//! 风险发现、局部重算和签名处置（ADR-0053）。

mod decision;
mod export;
pub(crate) mod pipeline;
mod read;
mod run;
mod store;
mod unpublished;

#[cfg(test)]
mod tests;

pub(crate) use decision::{decide, validate as validate_decision};
pub(crate) use export::write as write_export;
pub(crate) use read::{Filter, ReadContext};
pub(crate) use run::{RunOptions, run, snapshot_error};
pub(crate) use unpublished::Unread;

use crate::infra::db::{
    DbError, Migration, ModuleMigrations, OpError, SqlError, SqlErrorKind, TableClass, TableSpec,
    WriteError,
};

pub(crate) fn queued(view: &crate::infra::db::Query<'_>) -> Result<(u64, u64), SqlError> {
    let (pending, failed) = store::pending_counts(view)?;
    Ok((pending + u64::from(store::project_pii_due(view)?), failed))
}

pub(crate) static PROJECT_MIGRATIONS: ModuleMigrations = ModuleMigrations {
    module: "rsk",
    tables: &[
        TableSpec::table("rsk_finding", TableClass::D),
        TableSpec::table("rsk_finding_body", TableClass::D),
        TableSpec::table("rsk_finding_evidence", TableClass::D),
        TableSpec::table("rsk_finding_subject", TableClass::D),
        TableSpec::table("rsk_counted_value", TableClass::D),
        TableSpec::table("rsk_doc_profile", TableClass::X),
        TableSpec::table("rsk_input_scope", TableClass::X),
        TableSpec::table("rsk_exclusion_scope", TableClass::X),
        TableSpec::table("rsk_finding_totals", TableClass::X),
        TableSpec::table("rsk_project_exclusion_totals", TableClass::X),
        TableSpec::table("rsk_value_ref", TableClass::X),
        TableSpec::table("rsk_decision", TableClass::O),
        TableSpec::table("rsk_pending", TableClass::L),
        TableSpec::table("rsk_state", TableClass::L),
    ],
    steps: &[
        Migration {
            version: 1,
            name: "findings",
            sql: include_str!("migrations/0001_rsk.sql"),
        },
        Migration {
            version: 2,
            name: "input_scope",
            sql: include_str!("migrations/0002_input_scope.sql"),
        },
        Migration {
            version: 3,
            name: "publication",
            sql: include_str!("migrations/0003_publication.sql"),
        },
        Migration {
            version: 4,
            name: "active_evidence",
            sql: include_str!("migrations/0004_active_evidence.sql"),
        },
        Migration {
            version: 5,
            name: "finding_body",
            sql: include_str!("migrations/0005_finding_body.sql"),
        },
        Migration {
            version: 6,
            name: "finding_totals",
            sql: include_str!("migrations/0006_finding_totals.sql"),
        },
        Migration {
            version: 7,
            name: "project_pii_recheck",
            sql: include_str!("migrations/0007_project_pii_recheck.sql"),
        },
        Migration {
            version: 8,
            name: "upstream_wait",
            sql: include_str!("migrations/0008_upstream_wait.sql"),
        },
        Migration {
            version: 9,
            name: "document_rules",
            sql: include_str!("migrations/0009_document_rules.sql"),
        },
        Migration {
            version: 10,
            name: "counted_value",
            sql: include_str!("migrations/0010_counted_value.sql"),
        },
    ],
};

#[derive(Debug)]
pub(crate) enum Error {
    Usage,
    InvalidListCursor,
    ListCursorStalled,
    NotFound,
    Integrity,
    /// 项目库本身坏了：读到坏页，或该有的表、索引不在。
    Damaged,
    Busy,
    RelationLimit,
    /// 打不开、读写不了，带写死的原因。
    Unreadable(&'static str),
    Internal,
}

pub(crate) const INVALID_LIST_CURSOR_MESSAGE: &str = "风险发现列表游标无效，请从第一页重新翻";
pub(crate) const LIST_CURSOR_STALLED_MESSAGE: &str = "风险发现列表翻页未前进，请从第一页重新翻";

impl OpError for Error {
    fn error_class(&self) -> &'static str {
        match self {
            Self::Usage | Self::InvalidListCursor => "usage",
            Self::NotFound => "not_found",
            Self::Integrity | Self::Damaged => "integrity",
            Self::Busy => "busy",
            Self::RelationLimit => "relation_limit",
            Self::Internal | Self::ListCursorStalled | Self::Unreadable(_) => "internal",
        }
    }
}

impl From<SqlError> for Error {
    fn from(error: SqlError) -> Self {
        match error.kind() {
            SqlErrorKind::Busy => Self::Busy,
            _ if error.is_structural_damage() => Self::Damaged,
            _ => error.environment().map_or(Self::Internal, Self::Unreadable),
        }
    }
}

impl From<DbError> for Error {
    fn from(error: DbError) -> Self {
        match error {
            DbError::Busy { .. } | DbError::OpConflict => Self::Busy,
            DbError::Sql(error) => error.into(),
            DbError::Integrity { .. } => Self::Damaged,
            _ => error.environment().map_or(Self::Internal, Self::Unreadable),
        }
    }
}

impl From<WriteError<Self>> for Error {
    fn from(error: WriteError<Self>) -> Self {
        match error {
            WriteError::Op(error) => error,
            WriteError::Db(error) => error.into(),
            _ => Self::Internal,
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn seed_sample(
    session: &crate::modules::project::ProjectSession,
) -> Result<String, Error> {
    use crate::infra::{db::OpSpec, ids::HmacIds};
    use clairmap_contracts::{
        audit::AuditAction, common::Severity, extract_cmd::ConfidenceBand, finding::*,
    };
    use clairmap_rules::risk::{FindingDraft, stable_finding_id};

    let ids = HmacIds::new(session.keys.id_key());
    let doc = "doc_0123456789abcdef0123456789abcdef".to_owned();
    let kind = FindingType::BulkCredentialExposure;
    let id = stable_finding_id(
        &|label, parts| ids.labelled(label, parts),
        kind,
        AnchorKind::Document,
        &doc,
    )
    .map_err(|_| Error::Internal)?;
    let draft = FindingDraft {
        id: id.clone(),
        aliases: Vec::new(),
        alias_anchors: Default::default(),
        canonical_entity: None,
        anchor: FindingAnchor {
            kind: AnchorKind::Document,
            key: doc.clone(),
        },
        finding_type: kind,
        subkind: "credential_inventory".into(),
        rule: "clairmap.risk/bulk-credential-exposure".into(),
        severity: SeverityDetails {
            base: Severity::Medium,
            level: Severity::Medium,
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
            score: 4.5,
            severity_weight: 5.0,
            confidence: 0.9,
            importance: 3,
            importance_factor: 1.0,
            importance_source: ImportanceSource::Default,
        },
        title: "凭据集中存放".into(),
        remediation: "移至口令库".into(),
        impact: Vec::new(),
        evidence: Vec::new(),
        evidence_counts: Vec::new(),
        documents: Default::default(),
        evidence_count: 0,
        document_count: 1,
        impact_count: 0,
        truncated: false,
        model_only: false,
        example_only: false,
    };
    session.db.write(
        OpSpec::new(AuditAction::RiskAnalyze, session.via).target(&session.id),
        |tx| {
            store::persist(tx, &draft, "sample")?;
            store::enqueue(tx, "document", &doc, "sample")?;
            Ok::<_, Error>(())
        },
    )?;
    Ok(id)
}

/// 上游发布、失效或实体决定在自己的事务内登记受影响范围。
pub(crate) fn enqueue(
    tx: &mut crate::infra::db::Tx<'_>,
    documents: &[String],
    entities: &[String],
    reason: &'static str,
) -> Result<(), SqlError> {
    for id in documents {
        enqueue_document(tx, id, reason)?;
    }
    for id in entities {
        store::enqueue(tx, "entity", id, reason)?;
    }
    Ok(())
}

pub(crate) fn enqueue_document(
    tx: &mut crate::infra::db::Tx<'_>,
    document: &str,
    reason: &'static str,
) -> Result<(), SqlError> {
    store::enqueue(tx, "document", document, reason)
}

/// 旧版里注销、当时没给风险登记待办的资料。在写锁外面找，找到了再交给 [`enqueue_left_behind`]。
pub(crate) fn left_behind(
    view: &crate::infra::db::Query<'_>,
    fingerprint: &str,
) -> Result<Vec<String>, SqlError> {
    store::left_behind(view, fingerprint)
}

/// 用户点了重抽时，把 [`left_behind`] 找到的那几份补登记上，返回份数。登记以前在同一事务里只对这几份再核一遍。
///
/// 重抽、图谱与按资料更新风险都只管在用的资料。不补登记，这些资料留下的旧记录与旧发现没有人算，
/// 项目级的复核也一直等着它们，用户还得再点一次全部重算。
pub(crate) fn enqueue_left_behind(
    tx: &mut crate::infra::db::Tx<'_>,
    fingerprint: &str,
    found: &[String],
) -> Result<u64, SqlError> {
    let documents = store::still_left_behind(&tx.query_view(), fingerprint, found)?;
    for document in &documents {
        store::enqueue(tx, "document", document, "visibility")?;
    }
    Ok(documents.len() as u64)
}

/// 资料注销或随手记改掉时，同一事务里记下它离开过，再回来按新增算。
pub(crate) fn forget_document(
    tx: &mut crate::infra::db::Tx<'_>,
    document: &str,
) -> Result<(), SqlError> {
    if crate::infra::db::has_migration(&tx.query_view(), "rsk", 10)? {
        store::forget_document(tx, document)?;
    }
    Ok(())
}

/// 同一次发布直接交付已仲裁的引用，风险段无须为它重读块正文。
pub(crate) fn enqueue_projection(
    tx: &mut crate::infra::db::Tx<'_>,
    document: &str,
    winners: &[String],
) -> Result<(), SqlError> {
    store::save_publication(tx, document, winners)?;
    enqueue_document(tx, document, "projection")
}

pub(crate) fn publication_winners(
    view: &crate::infra::db::Query<'_>,
    document: &str,
) -> Result<Option<std::collections::BTreeSet<String>>, SqlError> {
    store::publication_winners(view, document)
}
