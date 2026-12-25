//! 随手记：文本记录、重复提醒、编辑与版本、处理策略（NTE-*；设计见 ADR-0032）。
//!
//! 一条笔记的内容就是一个文档（UTF-8 文本，ing 模块的 `ing_document`），带一条 `method = note` 的出处；
//! 本模块的表（项目库，前缀 `nte_`）只记“有这么一条笔记”与它的各个版本，都是 S 类（可同步事实）：
//!
//! - `nte_note`：稳定的笔记 ID（UUIDv7），不存可变的“当前版本号”；
//! - `nte_note_version`：`(note_id, version_id)` 主键，`version_id` 是 UUIDv7，指向文档与出处；
//!   版本顺序按 `(created_hlc, created_by, version_id)`，编辑（切片 10）只追加新行。
//!
//! 本模块不引用 `ing_` 的表（ARC-005）：笔记内容的哈希、判重、加密存储、文档与出处都经 `modules::ingest` 的公开接口
//! （两段式：先 `prepare_bytes` 把对象写进对象存储，再在同一个写事务里 `record_content` 并写本模块的行）。
//! 存储实现在私有子模块 `store`，只放 SQL。
//!
//! # 子模块
//!
//! - `add`：[`add_note`]——校验输入、两段式写入、重复提醒（`append` 与 `remind`）、审计事件 `note_add`（NTE-001、NTE-002）；
//! - `error`：[`NoteError`]，变体不含路径与名称类型，不回显正文与来源（SEC-006、LOG-004）；
//! - `read`：显式读取笔记历史与认证原文，不进入活资料检索；
//! - `store`（私有）：`nte_` 表的 SQL。
//!
//! 命令层（`commands/note.rs`）负责读取正文：`--text`、标准输入（有界读取、转码）、剪贴板（`clairmap_platform::clipboard`）、
//! 终端里逐行输入；本模块只接收已经解码的文本。

mod add;
mod error;
mod lifecycle;
mod read;
mod store;
#[cfg(test)]
mod tests;

#[allow(unused_imports)]
pub(crate) use self::add::{NoteAdded, NoteOptions, SOURCE_MAX_CHARS, add_note};
#[allow(unused_imports)]
pub(crate) use self::error::NoteError;
pub(crate) use self::read::{
    HISTORY_DEFAULT, HISTORY_MAX, MAX_CURSOR, NoteIdentity, ReadError, WINDOW_DEFAULT, WINDOW_MAX,
    current_origin, document_notes, history, identity, show,
};

use crate::infra::db::{Migration, ModuleMigrations, TableClass, TableSpec};

/// 一条笔记正文的字节数上限（16 MiB）：`--text`、标准输入与剪贴板同一上限，超出提示“较大的文本请先存成文件再用 import”。
pub(crate) const NOTE_MAX_BYTES: usize = 16 * 1024 * 1024;

/// 本模块在项目库里的表。表还没发布，同步类别现在定死：两张都是 S 类。
const PROJECT_TABLES: &[TableSpec] = &[
    TableSpec::table("nte_note", TableClass::S),
    TableSpec::table("nte_note_version", TableClass::S),
];

/// 项目库里的随手记模块迁移（模块键 `nte`）。
pub(crate) static PROJECT_MIGRATIONS: ModuleMigrations = ModuleMigrations {
    module: "nte",
    tables: PROJECT_TABLES,
    steps: &[
        Migration {
            version: 1,
            name: "notes",
            sql: include_str!("migrations/0001_notes.sql"),
        },
        Migration {
            version: 2,
            name: "version_order",
            sql: include_str!("migrations/0002_version_order.sql"),
        },
    ],
};

/// 每条笔记当前版本的文档 ID（给语义分析选短笔记用；ARC-005：llm 模块不读 `nte_` 的表）。
pub(crate) fn note_documents(
    view: &crate::infra::db::Query<'_>,
    limit: u32,
) -> Result<Vec<String>, crate::infra::db::SqlError> {
    store::current_documents(view, limit)
}

/// 文档是不是某条笔记的内容（随手记）。
pub(crate) fn is_note_document(
    view: &crate::infra::db::Query<'_>,
    document_id: &str,
) -> Result<bool, crate::infra::db::SqlError> {
    Ok(search_version(view, document_id, None)?.is_some())
}

#[derive(PartialEq, Eq)]
pub(crate) struct SearchVersion {
    pub(crate) note_id: String,
    pub(crate) version_id: String,
    pub(crate) provenance_id: String,
}

pub(crate) fn search_version(
    view: &crate::infra::db::Query<'_>,
    document: &str,
    provenance: Option<&str>,
) -> Result<Option<SearchVersion>, crate::infra::db::SqlError> {
    // 按 note_id 键集分页跳过无活出处的版本，不因首个代表被删除而丢掉其它当前版本。
    let mut after = String::new();
    loop {
        let page = store::search_versions(view, document, provenance, &after, 32)?;
        if page.is_empty() {
            return Ok(None);
        }
        for version in page {
            after.clone_from(&version.note_id);
            if crate::modules::ingest::search_provenance(view, document, &version.provenance_id)?
                .is_some_and(|row| row.note)
            {
                return Ok(Some(version));
            }
        }
    }
}

/// 只接受仍有效的类型化笔记版本，至多读取笔记上限的认证对象，且核对 UTF-8。
pub(crate) fn search_text(
    view: &crate::infra::db::Query<'_>,
    session: &crate::modules::project::ProjectSession,
    document: &str,
    version: &SearchVersion,
) -> Result<zeroize::Zeroizing<Vec<u8>>, crate::infra::db::SqlError> {
    use crate::infra::db::SqlError;
    if search_version(view, document, Some(&version.provenance_id))?.as_ref() != Some(version) {
        return Err(SqlError::row_shape(0));
    }
    let input = crate::modules::ingest::parse_input(view, document)?
        .ok_or_else(|| SqlError::row_shape(0))?;
    let bytes = crate::infra::vault::Vault::read_existing(
        &session.dir,
        &session.keys,
        &input.object_id,
        NOTE_MAX_BYTES,
    )
    .map_err(|_| SqlError::row_shape(0))?;
    if bytes.len() as u64 != input.plain_len || std::str::from_utf8(&bytes).is_err() {
        return Err(SqlError::row_shape(0));
    }
    Ok(bytes)
}

/// 只返回笔记文档的已验证对象记录长度，供窗口片段判断尾部是否省略。
pub(crate) fn search_size(
    view: &crate::infra::db::Query<'_>,
    document: &str,
) -> Result<Option<u64>, crate::infra::db::SqlError> {
    Ok(crate::modules::ingest::parse_input(view, document)?.map(|input| input.plain_len))
}

/// 精确核对指定版本、文档及活笔记出处，不用同文档上的另一条笔记代替。第二项表示该版仍为当前。
pub(crate) fn location_version(
    view: &crate::infra::db::Query<'_>,
    document: &str,
    note_id: &str,
    version_id: &str,
) -> Result<Option<(SearchVersion, bool)>, crate::infra::db::SqlError> {
    let Some((version, current)) = store::location_version(view, document, note_id, version_id)?
    else {
        return Ok(None);
    };
    if !crate::modules::ingest::search_provenance(view, document, &version.provenance_id)?
        .is_some_and(|row| row.note)
    {
        return Ok(None);
    }
    Ok(Some((version, current)))
}

pub(crate) use lifecycle::{
    NoteRemoval, edit_note, note_removal, retained_version_ids, switch_model_source,
};
