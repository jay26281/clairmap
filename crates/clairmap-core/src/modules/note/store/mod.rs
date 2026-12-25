//! 随手记的存储：`nte_` 表的 SQL。本模块私有（ARC-005），只放 SQL：不开事务、不提交、不做业务判断。
//!
//! 写入只在调用方已开启的写事务里进行（`Tx`）；读取用 `Query`。两张表都是 S 类（可同步事实）：元数据列由这里用事务的 HLC 与
//! 客户端 ID 写入，读取时只看 `deleted = 0` 的行。本模块不引用 `ing_` 的表：笔记内容的文档与出处由 `modules::ingest` 的公开接口写入，
//! 这里只存 ID（文本）。

use crate::infra::db::{Param, Query, SqlError, Tx};

/// 登记一条新笔记（稳定的笔记 ID；不存可变的“当前版本号”）。`note_id` 已存在则什么也不做，返回是否新建。
pub(crate) fn insert_note(tx: &mut Tx<'_>, note_id: &str) -> Result<bool, SqlError> {
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    let inserted = tx.execute(
        "INSERT INTO nte_note (note_id, created_by, created_hlc) VALUES (?1, ?2, ?3) \
         ON CONFLICT(note_id) DO NOTHING",
        &[Param::from(note_id), Param::from(&client), Param::from(hlc)],
    )?;
    Ok(inserted == 1)
}

/// 给笔记追加一个版本（追加行，不改旧行）。`(note_id, version_id)` 已存在则什么也不做，返回是否新写。
pub(crate) fn insert_version(
    tx: &mut Tx<'_>,
    note_id: &str,
    version_id: &str,
    document_id: &str,
    provenance_id: &str,
) -> Result<bool, SqlError> {
    let client = tx.client_id().to_string();
    let hlc = tx.hlc_packed();
    let inserted = tx.execute(
        "INSERT INTO nte_note_version (note_id, version_id, document_id, provenance_id, created_by, created_hlc) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT(note_id, version_id) DO NOTHING",
        &[
            Param::from(note_id),
            Param::from(version_id),
            Param::from(document_id),
            Param::from(provenance_id),
            Param::from(&client),
            Param::from(hlc),
        ],
    )?;
    Ok(inserted == 1)
}

/// 笔记是否存在且未被删除。
pub(super) fn note_exists(view: &Query<'_>, note_id: &str) -> Result<bool, SqlError> {
    Ok(view.query_i64(
        "SELECT count(*) FROM nte_note WHERE note_id = ?1 AND deleted = 0",
        &[Param::from(note_id)],
    )? == 1)
}

/// 活笔记的未删除版本事实。创建三元组也是从新到旧的稳定键集顺序。
pub(super) struct VersionFacts {
    pub(super) version_id: String,
    pub(super) document_id: String,
    pub(super) provenance_id: String,
    pub(super) created_hlc: i64,
    pub(super) created_by: String,
}

impl VersionFacts {
    pub(super) fn order_key(&self) -> (i64, &str, &str) {
        (self.created_hlc, &self.created_by, &self.version_id)
    }
}

fn version_facts(row: &crate::infra::db::Row<'_>) -> Result<VersionFacts, SqlError> {
    Ok(VersionFacts {
        version_id: row.get_text(0)?,
        document_id: row.get_text(1)?,
        provenance_id: row.get_text(2)?,
        created_hlc: row.get_i64(3)?,
        created_by: row.get_text(4)?,
    })
}

/// 当前版本；未来的编辑 CAS 在写事务的查询视图内用同一事实，不使用独立可变指针。
pub(super) fn current_version(
    view: &Query<'_>,
    note: &str,
) -> Result<Option<VersionFacts>, SqlError> {
    Ok(version_page(view, note, None, 1)?.pop())
}

/// 按完整笔记及版本 ID 取确切事实，不用同文档下的另一条笔记代替。
pub(super) fn version_by_id(
    view: &Query<'_>,
    note: &str,
    version: &str,
) -> Result<Option<VersionFacts>, SqlError> {
    view.query_opt(
        "SELECT v.version_id, v.document_id, v.provenance_id, v.created_hlc, v.created_by \
         FROM nte_note_version v JOIN nte_note n ON n.note_id = v.note_id AND n.deleted = 0 \
         WHERE v.note_id = ?1 AND v.version_id = ?2 AND v.deleted = 0",
        &[note.into(), version.into()],
        version_facts,
    )
}

/// 取文档对应的存活版本及各自笔记的当前版本 ID，后者可能指向另一份文档。
pub(super) fn versions_for_document(
    view: &Query<'_>,
    document: &str,
) -> Result<Vec<(String, VersionFacts, String)>, SqlError> {
    view.query_all(
        "SELECT v.version_id, v.document_id, v.provenance_id, v.created_hlc, v.created_by, v.note_id, \
         (SELECT c.version_id FROM nte_note_version c WHERE c.note_id = v.note_id AND c.deleted = 0 \
          ORDER BY c.created_hlc DESC, c.created_by DESC, c.version_id DESC LIMIT 1) \
         FROM nte_note_version v JOIN nte_note n ON n.note_id = v.note_id AND n.deleted = 0 \
         WHERE v.document_id = ?1 AND v.deleted = 0 ORDER BY v.note_id, v.version_id",
        &[document.into()],
        |row| Ok((row.get_text(5)?, version_facts(row)?, row.get_text(6)?)),
    )
}

/// 在三元组之后继续（降序、排除该三元组）。由调用方设置页上限。
pub(super) fn version_page(
    view: &Query<'_>,
    note: &str,
    after: Option<(i64, &str, &str)>,
    limit: u32,
) -> Result<Vec<VersionFacts>, SqlError> {
    // UUID 以 ASCII 开头，哨兵在所有有效客户端 ID 之后；首页也走同一个三元组索引范围。
    let (hlc, by, id) = after.unwrap_or((i64::MAX, "~", ""));
    view.query_all(
        "SELECT v.version_id, v.document_id, v.provenance_id, v.created_hlc, v.created_by \
         FROM nte_note_version v JOIN nte_note n ON n.note_id = v.note_id AND n.deleted = 0 \
         WHERE v.note_id = ?1 AND v.deleted = 0 \
           AND (v.created_hlc, v.created_by, v.version_id) < (?2, ?3, ?4) \
         ORDER BY v.created_hlc DESC, v.created_by DESC, v.version_id DESC LIMIT ?5",
        &[note.into(), hlc.into(), by.into(), id.into(), limit.into()],
        version_facts,
    )
}

/// 内容（文档）已经是哪条笔记的当前版本：取最早的一条笔记。
/// 内容只作为文件导入过时没有笔记，返回 `None`。
pub(crate) fn note_of_document(
    view: &Query<'_>,
    document_id: &str,
) -> Result<Option<String>, SqlError> {
    view.query_opt(
        "SELECT v.note_id FROM nte_note_version v JOIN nte_note n ON n.note_id = v.note_id \
         WHERE v.document_id = ?1 AND v.deleted = 0 AND n.deleted = 0 \
         AND v.version_id=(SELECT c.version_id FROM nte_note_version c WHERE c.note_id=v.note_id AND c.deleted=0 \
                          ORDER BY c.created_hlc DESC,c.created_by DESC,c.version_id DESC LIMIT 1) \
         ORDER BY v.created_hlc, v.created_by, v.note_id, v.version_id LIMIT 1",
        &[Param::from(document_id)],
        |row| row.get_text(0),
    )
}

/// 一条笔记的版本，按（登记时间，版本 ID）升序：最后一个是当前版本。每项是（版本 ID，文档 ID，出处 ID）。
// 只有测试使用；笔记的编辑与版本（NTE-003、NTE-004，切片 10）接入时使用
#[cfg(test)]
pub(crate) fn versions_of(
    view: &Query<'_>,
    note_id: &str,
) -> Result<Vec<(String, String, String)>, SqlError> {
    view.query_all(
        "SELECT version_id, document_id, provenance_id FROM nte_note_version \
         WHERE note_id = ?1 AND deleted = 0 ORDER BY created_hlc, created_by, version_id",
        &[Param::from(note_id)],
        |row| Ok((row.get_text(0)?, row.get_text(1)?, row.get_text(2)?)),
    )
}

/// 每条笔记的当前版本的文档 ID，按笔记的登记时间（给语义分析选短笔记用，ADR-0041 D112）。至多 `limit` 条。
pub(crate) fn current_documents(view: &Query<'_>, limit: u32) -> Result<Vec<String>, SqlError> {
    view.query_all(
        "SELECT (SELECT v.document_id FROM nte_note_version v \
                 WHERE v.note_id = n.note_id AND v.deleted = 0 \
                 ORDER BY v.created_hlc DESC, v.created_by DESC, v.version_id DESC LIMIT 1) \
         FROM nte_note n WHERE n.deleted = 0 \
         ORDER BY n.created_hlc, n.created_by, n.note_id LIMIT ?1",
        &[Param::from(limit)],
        |row| row.get_opt_text(0),
    )
    .map(|documents| documents.into_iter().flatten().collect())
}

/// 某个版本是这条笔记的第几版、共几版（只数未删除的，次序同 [`current_version`]）。
pub(super) fn version_position(
    view: &Query<'_>,
    note: &str,
    (hlc, by, version): (i64, &str, &str),
) -> Result<(u64, u64), SqlError> {
    let count = |value: i64| u64::try_from(value).map_err(|_| SqlError::row_shape(0));
    let (position, total) = view
        .query_opt(
            "SELECT count(*) FILTER (WHERE (created_hlc, created_by, version_id) <= (?2, ?3, ?4)), count(*) \
             FROM nte_note_version WHERE note_id = ?1 AND deleted = 0",
            &[note.into(), hlc.into(), by.into(), version.into()],
            |row| Ok((row.get_i64(0)?, row.get_i64(1)?)),
        )?
        .ok_or_else(|| SqlError::row_shape(0))?;
    Ok((count(position)?, count(total)?))
}

/// 登记时间按操作系统时区写成 `2026-12-20 14:03:05`，与界面列表的写法一致，只用在给人看的确认文字里。
pub(super) fn local_time(view: &Query<'_>, wall_ms: u64) -> Result<Option<String>, SqlError> {
    let seconds = i64::try_from(wall_ms / 1000).map_err(|_| SqlError::row_shape(0))?;
    view.query_opt(
        "SELECT strftime('%Y-%m-%d %H:%M:%S', ?1, 'unixepoch', 'localtime')",
        &[seconds.into()],
        |row| row.get_opt_text(0),
    )
    .map(Option::flatten)
}

/// 笔记总数。
// 只有测试使用；笔记列表与计数（切片 10）接入时使用
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn count_notes(view: &Query<'_>) -> Result<u64, SqlError> {
    Ok(
        u64::try_from(view.query_i64("SELECT count(*) FROM nte_note WHERE deleted = 0", &[])?)
            .unwrap_or(0),
    )
}

#[cfg(test)]
mod tests;

/// 按出处取活笔记的当前版本，可按出处再收紧。版本次序只由登记元数据决定。
pub(super) fn search_versions(
    view: &Query<'_>,
    document: &str,
    provenance: Option<&str>,
    after: &str,
    limit: u32,
) -> Result<Vec<super::SearchVersion>, SqlError> {
    view.query_all(
        "SELECT v.note_id, v.version_id, v.provenance_id FROM nte_note_version v \
         JOIN nte_note n ON n.note_id = v.note_id AND n.deleted = 0 \
         WHERE v.document_id = ?1 AND (?2 IS NULL OR v.provenance_id = ?2) AND v.deleted = 0 AND v.note_id > ?3 \
         AND v.version_id = (SELECT c.version_id FROM nte_note_version c WHERE c.note_id = v.note_id AND c.deleted = 0 \
         ORDER BY c.created_hlc DESC, c.created_by DESC, c.version_id DESC LIMIT 1) \
         ORDER BY v.note_id, v.version_id LIMIT ?4",
        &[document.into(), provenance.into(), after.into(), limit.into()],
        |row| Ok(super::SearchVersion { note_id: row.get_text(0)?, version_id: row.get_text(1)?, provenance_id: row.get_text(2)? }),
    )
}

pub(super) fn location_version(
    view: &Query<'_>,
    document: &str,
    note_id: &str,
    version_id: &str,
) -> Result<Option<(super::SearchVersion, bool)>, SqlError> {
    view.query_opt(
        "SELECT v.provenance_id, v.version_id = (SELECT c.version_id FROM nte_note_version c \
         WHERE c.note_id = v.note_id AND c.deleted = 0 \
         ORDER BY c.created_hlc DESC, c.created_by DESC, c.version_id DESC LIMIT 1) \
         FROM nte_note_version v JOIN nte_note n ON n.note_id = v.note_id AND n.deleted = 0 \
         WHERE v.note_id = ?1 AND v.version_id = ?2 AND v.document_id = ?3 AND v.deleted = 0",
        &[note_id.into(), version_id.into(), document.into()],
        |row| {
            Ok((
                super::SearchVersion {
                    note_id: note_id.to_owned(),
                    version_id: version_id.to_owned(),
                    provenance_id: row.get_text(0)?,
                },
                row.get_i64(1)? != 0,
            ))
        },
    )
}

pub(super) fn retained_version_ids(
    view: &Query<'_>,
    document: &str,
    except: Option<&str>,
    limit: u32,
) -> Result<Vec<String>, SqlError> {
    view.query_all(
        "SELECT v.version_id FROM nte_note_version v JOIN nte_note n ON n.note_id=v.note_id \
         WHERE v.document_id=?1 AND v.deleted=0 AND n.deleted=0 AND (?2 IS NULL OR v.note_id<>?2) \
         ORDER BY v.version_id LIMIT ?3",
        &[document.into(), except.into(), limit.into()],
        |row| row.get_text(0),
    )
}

pub(super) fn retire_note(tx: &mut Tx<'_>, note: &str) -> Result<(), SqlError> {
    let client = tx.client_id().to_owned();
    let params = [note.into(), tx.hlc_packed().into(), client.as_str().into()];
    tx.execute("UPDATE nte_note SET deleted=1, updated_hlc=?2,updated_by=?3 WHERE note_id=?1 AND deleted=0", &params)?;
    tx.execute("UPDATE nte_note_version SET deleted=1, updated_hlc=?2,updated_by=?3 WHERE note_id=?1 AND deleted=0", &params)?;
    Ok(())
}
