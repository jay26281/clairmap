use crate::infra::db::{Query, Row, SqlError};

use super::store;

pub(crate) fn search_document(view: &Query<'_>, document: &str) -> Result<bool, SqlError> {
    Ok(view
        .query_opt(
            "SELECT 1 FROM ing_document WHERE document_id = ?1 AND deleted = 0",
            &[document.into()],
            |row| row.get_i64(0),
        )?
        .is_some())
}

pub(crate) fn search_document_ids(
    view: &Query<'_>,
    after: &str,
    limit: u32,
) -> Result<Vec<String>, SqlError> {
    view.query_all("SELECT document_id FROM ing_document WHERE document_id > ?1 AND deleted = 0 ORDER BY document_id LIMIT ?2", &[after.into(), limit.into()], |row| row.get_text(0))
}

pub(crate) struct SearchProvenance {
    pub(crate) id: String,
    pub(crate) note: bool,
    pub(crate) file_name: Option<String>,
    pub(crate) member_path: Option<String>,
    pub(crate) source: Option<String>,
    pub(crate) origin_url: Option<String>,
    pub(crate) referrer_url: Option<String>,
}

const COLUMNS: &str = "provenance_id, method, file_name, CASE WHEN method = 'member' THEN rel_path END, source, origin_url, referrer_url";

fn provenance(row: &Row<'_>) -> Result<SearchProvenance, SqlError> {
    let method = row.get_text(1)?;
    Ok(SearchProvenance {
        id: row.get_text(0)?,
        note: method == "note",
        file_name: row.get_opt_text(2)?,
        member_path: row.get_opt_text(3)?,
        source: row.get_opt_text(4)?,
        origin_url: row.get_opt_text(5)?,
        referrer_url: row.get_opt_text(6)?,
    })
}

pub(crate) fn search_provenance_after(
    view: &Query<'_>,
    document: &str,
    after: &str,
    limit: u32,
) -> Result<Vec<SearchProvenance>, SqlError> {
    view.query_all(&format!("SELECT {COLUMNS} FROM ing_provenance WHERE document_id = ?1 AND deleted = 0 AND provenance_id > ?2 ORDER BY provenance_id LIMIT ?3"), &[document.into(), after.into(), limit.into()], provenance)
}

pub(crate) fn search_provenance(
    view: &Query<'_>,
    document: &str,
    id: &str,
) -> Result<Option<SearchProvenance>, SqlError> {
    view.query_opt(&format!("SELECT {COLUMNS} FROM ing_provenance WHERE document_id = ?1 AND provenance_id = ?2 AND deleted = 0"), &[document.into(), id.into()], provenance)
}

/// 只认同一容器内精确且唯一的活成员路径；多个出处即不猜。
pub(crate) fn search_has_unique_member(
    view: &Query<'_>,
    parent: &str,
    path: &str,
) -> Result<bool, SqlError> {
    let rows = view.query_all("SELECT document_id FROM ing_provenance WHERE parent_document_id = ?1 AND method = 'member' AND rel_path = ?2 AND deleted = 0 LIMIT 2", &[parent.into(), path.into()], |row| row.get_text(0))?;
    Ok(rows.len() == 1 && store::find_document(view, &rows[0])?.is_some())
}
