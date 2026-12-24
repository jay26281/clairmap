//! 笔记版本读取（ADR-0048 D162）。只有显式的笔记入口可读历史原文。

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use clairmap_contracts::common::Hlc;
use clairmap_contracts::ingest::DocumentNote;
use clairmap_contracts::note::{
    NoteHistory, NoteOrigin, NoteVersion, NoteVersionInfo, NoteVersionState, NoteWindow,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{NOTE_MAX_BYTES, store};
use crate::infra::crypto::keystore::{ProjectKeys, Secret32};
use crate::infra::db::{Query, SqlError};
use crate::infra::ids::{HmacIds, is_uuid_v7};
use crate::infra::vault::VaultError;
use crate::modules::{audit, ingest};

pub(crate) const HISTORY_DEFAULT: u32 = 50;
pub(crate) const HISTORY_MAX: u32 = 200;
pub(crate) const MAX_CURSOR: usize = 1024;
pub(crate) const WINDOW_DEFAULT: u32 = 4096;
pub(crate) const WINDOW_MAX: u32 = 16384;
const CURSOR_LABEL: &str = "note-history-page-v1";
const CURSOR_USAGE: ReadError = ReadError::Usage("笔记历史游标无效");

pub(crate) enum ReadError {
    Usage(&'static str),
    NotFound,
    StaleCursor,
    Integrity,
    Internal,
    ObjectBusy,
    Sql(SqlError),
}

impl From<SqlError> for ReadError {
    fn from(error: SqlError) -> Self {
        Self::Sql(error)
    }
}

impl From<VaultError> for ReadError {
    fn from(error: VaultError) -> Self {
        match error {
            VaultError::Integrity | VaultError::Missing | VaultError::TooLarge => Self::Integrity,
            VaultError::Locked => Self::ObjectBusy,
            _ => Self::Internal,
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Cursor {
    project: String,
    note: String,
    revisions: (u64, u64),
    after: (i64, String, String),
}

impl Cursor {
    fn tag(ids: &HmacIds, bytes: &[u8]) -> Result<Secret32, crate::infra::ids::IdError> {
        ids.labelled(CURSOR_LABEL, &[bytes]).map(Secret32::new)
    }

    fn encode(&self, ids: &HmacIds) -> Result<String, ReadError> {
        let mut value = serde_json::to_value(self).map_err(|_| ReadError::Internal)?;
        value.sort_all_objects();
        let mut bytes = serde_json::to_vec(&value).map_err(|_| ReadError::Internal)?;
        let tag = Self::tag(ids, &bytes).map_err(|_| ReadError::Internal)?;
        bytes.extend_from_slice(&*tag);
        let encoded = URL_SAFE_NO_PAD.encode(bytes);
        if encoded.len() > MAX_CURSOR {
            return Err(ReadError::Internal);
        }
        Ok(encoded)
    }

    fn decode(text: &str, ids: &HmacIds, project: &str, note: &str) -> Result<Self, ReadError> {
        if text.is_empty() || text.len() > MAX_CURSOR {
            return Err(CURSOR_USAGE);
        }
        let bytes = URL_SAFE_NO_PAD.decode(text).map_err(|_| CURSOR_USAGE)?;
        let split = bytes.len().checked_sub(32).ok_or(CURSOR_USAGE)?;
        let (body, tag) = bytes.split_at(split);
        let tag = Secret32::from_slice(tag).ok_or(CURSOR_USAGE)?;
        if Self::tag(ids, body).map_err(|_| CURSOR_USAGE)? != tag {
            return Err(CURSOR_USAGE);
        }
        let token: Self = serde_json::from_slice(body).map_err(|_| CURSOR_USAGE)?;
        if token.project != project || token.note != note {
            return Err(CURSOR_USAGE);
        }
        Ok(token)
    }
}

fn current(view: &Query<'_>, note: &str) -> Result<store::VersionFacts, ReadError> {
    if !store::note_exists(view, note)? {
        return Err(ReadError::NotFound);
    }
    store::current_version(view, note)?.ok_or(ReadError::Integrity)
}

/// 笔记和版本行先证明版本归属，再访问对应文档及其确切的笔记出处；不使用普通文档的可见性或代表出处。
fn verified_facts(
    view: &Query<'_>,
    ids: &HmacIds,
    note: &str,
    version: store::VersionFacts,
    current_id: &str,
) -> Result<Option<(NoteVersionInfo, ingest::ParseInput)>, SqlError> {
    let Ok(created_hlc) = Hlc::unpack(version.created_hlc) else {
        return Ok(None);
    };
    if !is_uuid_v7(&version.version_id)
        || !is_uuid_v7(&version.created_by)
        || version.created_hlc <= 0
    {
        return Ok(None);
    }
    let Some(input) = ingest::retained_input(view, &version.document_id)? else {
        return Ok(None);
    };
    let Some(batch) =
        ingest::retained_note_provenance(view, &version.document_id, &version.provenance_id)?
    else {
        return Ok(None);
    };
    let Ok(provenance) = ingest::note_item_ids(ids, &batch, note) else {
        return Ok(None);
    };
    if input.plain_len == 0
        || input.plain_len > NOTE_MAX_BYTES as u64
        || ids.object_id(&input.sha256) != input.object_id
        || ingest::document_id_of(&input.object_id) != version.document_id
        || provenance.provenance_id != version.provenance_id
    {
        return Ok(None);
    }
    let state = if current_id == version.version_id {
        if !ingest::search_document(view, &version.document_id)?
            || ingest::search_provenance(view, &version.document_id, &version.provenance_id)?
                .is_none_or(|origin| !origin.note)
        {
            return Ok(None);
        }
        NoteVersionState::Current
    } else {
        NoteVersionState::Superseded
    };
    Ok(Some((
        NoteVersionInfo {
            note_id: note.to_owned(),
            version_id: version.version_id,
            document_id: version.document_id,
            content_sha256: ingest::sha256_hex(&input.sha256),
            created_hlc,
            state,
        },
        input,
    )))
}

/// 一个版本自己的来源、时间与第几版；它的出处已撤下时没有，不用同一份资料的别的出处代替。
fn origin(
    view: &Query<'_>,
    note: &str,
    version: &store::VersionFacts,
) -> Result<Option<NoteOrigin>, SqlError> {
    let Some(row) =
        ingest::live_note_provenance(view, &version.document_id, &version.provenance_id)?
    else {
        return Ok(None);
    };
    let (position, versions) = store::version_position(view, note, version.order_key())?;
    Ok(Some(NoteOrigin {
        batch_id: row.batch_id,
        source: row.source,
        source_auto: row.source_auto,
        recorded_at: ingest::rfc3339_hlc(row.created_hlc),
        version: position,
        versions,
    }))
}

/// 正文相同的已有笔记至多列几条。
pub(crate) const EXISTING_LISTED: usize = 20;

/// 一份资料下当前版本的几条笔记（`except` 除外），先记下的在前：至多 [`EXISTING_LISTED`] 条的说明与总数。
/// 在写事务里调用，只逐条核对要列出的几条。
pub(super) fn existing_notes(
    view: &Query<'_>,
    ids: &HmacIds,
    document: &str,
    except: &str,
) -> Result<(Vec<DocumentNote>, u64), SqlError> {
    let mut rows: Vec<_> = store::versions_for_document(view, document)?
        .into_iter()
        .filter(|(note, version, current)| note != except && version.version_id == *current)
        .collect();
    rows.sort_by(|(_, a, _), (_, b, _)| a.order_key().cmp(&b.order_key()));
    let total = rows.len() as u64;
    let mut notes = Vec::new();
    for (note, version, current_id) in rows.into_iter().take(EXISTING_LISTED) {
        let origin = origin(view, &note, &version)?;
        if let Some((info, _)) = verified_facts(view, ids, &note, version, &current_id)? {
            notes.push(DocumentNote {
                note_id: info.note_id,
                version_id: info.version_id,
                state: info.state,
                origin,
            });
        }
    }
    Ok((notes, total))
}

/// 笔记当前版本的来源、时间与第几版。
pub(crate) fn current_origin(view: &Query<'_>, note: &str) -> Result<Option<NoteOrigin>, SqlError> {
    match store::current_version(view, note)? {
        Some(version) => origin(view, note, &version),
        None => Ok(None),
    }
}

/// 给人确认时说明是哪一条笔记：当前版本的来源、本地时间、第几版，以及另有几条正文相同的笔记。
pub(crate) struct NoteIdentity {
    pub(crate) origin: Option<NoteOrigin>,
    pub(crate) local_time: Option<String>,
    pub(crate) same_body: usize,
}

pub(crate) fn identity(view: &Query<'_>, note: &str) -> Result<NoteIdentity, SqlError> {
    let Some(version) = store::current_version(view, note)? else {
        return Ok(NoteIdentity {
            origin: None,
            local_time: None,
            same_body: 0,
        });
    };
    let same_body = store::versions_for_document(view, &version.document_id)?
        .into_iter()
        .filter(|(other, row, current)| other != note && row.version_id == *current)
        .count();
    let local_time = store::local_time(view, ingest::hlc_wall_ms(version.created_hlc))?;
    Ok(NoteIdentity {
        origin: origin(view, note, &version)?,
        local_time,
        same_body,
    })
}

/// 在文档已通过普通读入口可见性检查的同一快照里，核对各版本及其确切出处。
pub(crate) fn document_notes(
    view: &Query<'_>,
    ids: &HmacIds,
    document: &str,
) -> Result<Vec<DocumentNote>, SqlError> {
    let mut notes = Vec::new();
    for (note, version, current_id) in store::versions_for_document(view, document)? {
        let origin = origin(view, &note, &version)?;
        if is_uuid_v7(&note)
            && let Some((info, _)) = verified_facts(view, ids, &note, version, &current_id)?
        {
            notes.push(DocumentNote {
                note_id: info.note_id,
                version_id: info.version_id,
                state: info.state,
                origin,
            });
        }
    }
    Ok(notes)
}

/// 全局链绑定项目权限变动，项目链绑定版本及其引用的事实变动。
fn revision(view: &Query<'_>) -> Result<u64, SqlError> {
    audit::count_events(view, &audit::EventFilter::default())
}

/// 历史只返回元数据，不开对象，不把历史视为活资料。
pub(crate) fn history(
    view: &Query<'_>,
    global: &Query<'_>,
    ids: &HmacIds,
    project: &str,
    note: &str,
    limit: u32,
    cursor: Option<&str>,
) -> Result<NoteHistory, ReadError> {
    let previous = cursor
        .map(|text| Cursor::decode(text, ids, project, note))
        .transpose()?;
    let revisions = (revision(global)?, revision(view)?);
    if previous.as_ref().is_some_and(|p| p.revisions != revisions) {
        return Err(ReadError::StaleCursor);
    }
    let current_id = current(view, note)?.version_id;
    let after = previous
        .as_ref()
        .map(|p| (p.after.0, p.after.1.as_str(), p.after.2.as_str()));
    let mut page = store::version_page(view, note, after, limit + 1)?;
    let next_cursor = if page.len() > limit as usize {
        page.pop();
        let (hlc, by, version) = page.last().ok_or(ReadError::Internal)?.order_key();
        Some(
            Cursor {
                project: project.to_owned(),
                note: note.to_owned(),
                revisions,
                after: (hlc, by.to_owned(), version.to_owned()),
            }
            .encode(ids)?,
        )
    } else {
        None
    };
    let versions = page
        .into_iter()
        .map(|row| {
            verified_facts(view, ids, note, row, &current_id)?
                .map(|(info, _)| info)
                .ok_or(ReadError::Integrity)
        })
        .collect::<Result<_, _>>()?;
    Ok(NoteHistory {
        project_id: project.to_owned(),
        note_id: note.to_owned(),
        versions,
        next_cursor,
    })
}

/// 在同一项目快照选定版本并读认证原文；只有全文长度、哈希和 UTF-8 都匹配才交出窗口。
pub(crate) fn show(
    view: &Query<'_>,
    keys: &ProjectKeys,
    note: &str,
    version: Option<&str>,
    offset: u32,
    limit: u32,
    read_object: impl FnOnce(&ingest::ParseInput) -> Result<zeroize::Zeroizing<Vec<u8>>, VaultError>,
) -> Result<NoteVersion, ReadError> {
    let current = current(view, note)?;
    let current_id = current.version_id.clone();
    let selected = if let Some(version) = version {
        if version == current_id {
            current
        } else {
            store::version_by_id(view, note, version)?.ok_or(ReadError::NotFound)?
        }
    } else {
        current
    };
    let ids = HmacIds::new(keys.id_key());
    let (version, input) =
        verified_facts(view, &ids, note, selected, &current_id)?.ok_or(ReadError::Integrity)?;
    if u64::from(offset) > input.plain_len {
        return Err(ReadError::Usage("原文字节偏移超出正文"));
    }
    let bytes = read_object(&input)?;
    if bytes.len() as u64 != input.plain_len
        || <[u8; 32]>::from(Sha256::digest(&*bytes)) != input.sha256
    {
        return Err(ReadError::Integrity);
    }
    let text = std::str::from_utf8(&bytes).map_err(|_| ReadError::Integrity)?;
    let start = offset as usize;
    if !text.is_char_boundary(start) {
        return Err(ReadError::Usage("原文字节偏移须位于 UTF-8 字符边界"));
    }
    let mut end = (start + limit as usize).min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    if end == start && start < text.len() {
        return Err(ReadError::Usage(
            "窗口放不下下一个完整 UTF-8 字符；请增大 --limit",
        ));
    }
    Ok(NoteVersion {
        project_id: keys.project_id().to_owned(),
        version,
        window: NoteWindow {
            text: text[start..end].to_owned(),
            offset,
            end: end as u32,
            total_bytes: text.len() as u32,
            next_offset: (end < text.len()).then_some(end as u32),
        },
    })
}
