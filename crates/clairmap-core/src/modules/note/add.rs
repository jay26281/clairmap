//! 添加笔记（NTE-001、NTE-002；设计第 7 节）。
//!
//! 一条笔记就是一份 UTF-8 文本文档加一条 `method = note` 的出处，所以与导入的文件共用判重：同样的文本再作为文件导入，或同样的文件
//! 内容再记成笔记，都会被识别为重复。本函数是两段式：
//!
//! 1. **准备**（事务之外）：校验输入，`ingest::prepare_bytes` 算哈希与对象 ID，对象不在盘上才加密写入对象存储
//!    （盘上已有同一个 ID 的对象时，先做完整性校验，通过才沿用，损坏则重写——设计 4.3）；
//! 2. **记录**（同一个写事务里，审计事件 `note_add`，`target` 是笔记 ID）：`ingest::record_content` 建 `kind = note` 的批次
//!    （`done`）、一条条目、文档（若是新内容）、出处与解析任务；本模块写 `nte_note` 与第一个 `nte_note_version`。
//!
//! 对象先于数据库行落盘：准备之后、提交之前进程被杀，只留下一个孤儿对象，重新添加同一段文本得到同一个对象 ID，校验后沿用。
//!
//! 重复提醒（NTE-002）：
//!
//! - `append`（缺省）：仍新建一条笔记并追加出处，结果带 `duplicate`（内容第一次出现的时间、原文件名或笔记、批次、来源）；
//! - `remind`：内容已存在时不建新笔记、不追加出处、不建批次，只返回已有的笔记 ID（内容只作为文件导入过时没有笔记，为空）与 `duplicate`。
//!
//! 本模块不引用 `ing_` 的表（ARC-005），笔记的内容记录全部经 `modules::ingest` 的公开函数；正文只在内存里（调用方用 `Zeroizing`
//! 持有），不进错误信息、日志与审计：审计 `detail` 只有 `created_document`、`duplicate`、`bytes` 与重新登记时的 `restored`。剪贴板与标准输入的读取、
//! 转码在命令层，这里只接收已经解码的文本。

use std::fmt;

use clairmap_contracts::audit::AuditAction;
use clairmap_contracts::ingest::{DocumentNote, DuplicateInfo, DuplicatePolicy};
use clairmap_contracts::note::NoteAddResult;

use super::error::NoteError;
use super::{NOTE_MAX_BYTES, store};
use crate::infra::db::{AuditDetail, OpSpec, Tx};
use crate::infra::ids::{HmacIds, uuid_v7};
pub(crate) use crate::modules::ingest::SOURCE_MAX_CHARS;
use crate::modules::ingest::{
    ContentContext, IngestError, Prepared, ProvenanceKind, normalize_source, prepare_bytes,
    record_content,
};
use crate::modules::project::ProjectSession;
use crate::text;

/// 添加笔记的选项。
#[derive(Clone, Copy)]
pub(crate) struct NoteOptions<'a> {
    /// 同样内容已存在时的处理。命令层按“命令行选项、配置 `import.on_duplicate`、缺省 `append`”的次序取值。
    pub(crate) on_duplicate: DuplicatePolicy,
    /// 来源说明（如“客户 IT 口述”）：规则与导入的 `--source` 相同（`ingest::normalize_source`）：去首尾空白，最长
    /// [`SOURCE_MAX_CHARS`] 个字符，不含控制字符与不可见的格式字符；空串与只有空白按“没有填”处理。
    pub(crate) source: Option<&'a str>,
    pub(crate) category: Option<&'a str>,
    pub(crate) tags: &'a [String],
}

impl Default for NoteOptions<'_> {
    fn default() -> Self {
        Self {
            on_duplicate: DuplicatePolicy::Append,
            source: None,
            category: None,
            tags: &[],
        }
    }
}

/// 来源说明是用户填写的文本，`Debug` 只说有没有。
impl fmt::Debug for NoteOptions<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NoteOptions")
            .field("on_duplicate", &self.on_duplicate)
            .field("has_source", &self.source.is_some())
            .finish()
    }
}

/// 添加笔记的结果，字段与契约 [`NoteAddResult`] 一一对应（`From` 直接转换）。
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct NoteAdded {
    /// 笔记 ID（UUIDv7）。`remind` 且内容已存在时是已有的那条笔记；内容只作为文件导入过（没有对应笔记）时为空。
    pub(crate) note_id: Option<String>,
    /// 内容对应的文档 ID。
    pub(crate) document_id: String,
    /// 本次新建的批次（种类 `note`）；`remind` 且内容已存在时没有新建。
    pub(crate) batch_id: Option<String>,
    /// 本次追加的出处 ID；`remind` 且内容已存在时没有追加。
    pub(crate) provenance_id: Option<String>,
    /// 本次新建了笔记。
    pub(crate) created_note: bool,
    /// 记这一条之前已有的、正文相同的几条（当前版本），先记下的在前。
    pub(crate) existing_notes: Vec<DocumentNote>,
    /// 上面那几条一共有多少（含没有列出的）。
    pub(crate) existing_total: u64,
    /// 内容是第一次进库（本次新建了文档与加密对象）。
    pub(crate) created_document: bool,
    /// 注销过或只剩历史版本的资料重新登记了。
    pub(crate) restored: bool,
    /// 指定了类别而资料已有别的人工类别：保留的那个。
    pub(crate) kept_category: Option<clairmap_contracts::classify::KeptCategory>,
    /// 指定了类别，但只提醒、什么都没登记，类别没有用上。
    pub(crate) category_not_used: bool,
    /// 正文大小（UTF-8 字节数）。
    pub(crate) size: u64,
    /// 内容已存在时，它第一次出现的信息。
    pub(crate) duplicate: Option<DuplicateInfo>,
}

/// 重复信息里有原文件名与来源（资料里的文本），`Debug` 不输出它们。
impl fmt::Debug for NoteAdded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NoteAdded")
            .field("note_id", &self.note_id)
            .field("document_id", &self.document_id)
            .field("batch_id", &self.batch_id)
            .field("provenance_id", &self.provenance_id)
            .field("created_note", &self.created_note)
            .field("existing_notes", &self.existing_total)
            .field("created_document", &self.created_document)
            .field("restored", &self.restored)
            .field("kept_category", &self.kept_category)
            .field("category_not_used", &self.category_not_used)
            .field("size", &self.size)
            .field("duplicate", &self.duplicate.is_some())
            .finish()
    }
}

impl From<NoteAdded> for NoteAddResult {
    fn from(added: NoteAdded) -> Self {
        Self {
            note_id: added.note_id,
            document_id: added.document_id,
            batch_id: added.batch_id,
            provenance_id: added.provenance_id,
            created_note: added.created_note,
            existing_notes: added.existing_notes,
            existing_notes_total: (added.existing_total > 0).then_some(added.existing_total),
            created_document: added.created_document,
            restored: added.restored,
            kept_category: added.kept_category,
            category_not_used: added.category_not_used,
            // 命令带项目 ID，由命令层填
            classify_command: None,
            size: added.size,
            // 自动消费的结果由命令层（轨道 C）填
            parse: None,
            duplicate: added.duplicate,
        }
    }
}

/// 校验来源说明：与导入的 `--source` 共用 [`normalize_source`]（ING-006），规则只有一份：去首尾空白，空串与只有空白当作没填；
/// 超长，或含控制字符与不可见的格式字符（零宽、双向控制等）被拒。错误信息不回显输入。
fn checked_source(source: Option<&str>) -> Result<Option<String>, NoteError> {
    let Some(text) = source else {
        return Ok(None);
    };
    match normalize_source(text) {
        Ok(value) => Ok(value),
        Err(IngestError::Usage { reason }) => Err(NoteError::InvalidSource { reason }),
        Err(other) => Err(NoteError::Ingest(other)),
    }
}

/// 审计事件的 `target`：笔记 ID。`remind` 且内容已经是某条笔记时，这次操作不会新建笔记，`target` 取那条已有的笔记，
/// 其余情形取这次预先生成的新笔记 ID（内容只作为文件导入过的 `remind` 也是如此：没有对应的笔记，新 ID 不会入库）。
fn audit_target(
    session: &ProjectSession,
    prepared: &Prepared,
    policy: DuplicatePolicy,
    fresh_note_id: &str,
) -> Result<String, NoteError> {
    if policy == DuplicatePolicy::Remind
        && let Some(existing) = session
            .db
            .read(|view| store::note_of_document(view, &prepared.document_id))?
    {
        return Ok(existing);
    }
    Ok(fresh_note_id.to_string())
}

/// 添加一条笔记：`text` 是已经解码的正文（UTF-8，原样保存，不改写换行，不去首尾空白），`opts` 是来源与重复策略。
///
/// 失败：正文没有任何可见字符（只有空白、控制字符与零宽等格式字符，[`NoteError::Empty`]）、超过 [`NOTE_MAX_BYTES`]（[`NoteError::TooLarge`]）、来源说明不合规，
/// 以及对象存储与数据库的失败；输入不合规时不写对象、不记审计事件。笔记属于会话的项目；归档项目由取会话的一步拒绝，不在这里判断。
pub(crate) fn add_note(
    session: &ProjectSession,
    text: &str,
    opts: &NoteOptions<'_>,
) -> Result<NoteAdded, NoteError> {
    validate_body(text)?;
    let source = checked_source(opts.source)?;

    // 第一段：对象先于数据库行落盘。
    let prepared = prepare_bytes(session, text.as_bytes())?;

    // 第二段：同一个写事务里记录内容、笔记与审计事件。
    let ids = HmacIds::new(session.keys.id_key());
    let note_id = uuid_v7()?;
    let version_id = uuid_v7()?;
    let target = audit_target(session, &prepared, opts.on_duplicate, &note_id)?;
    let ctx = ContentContext {
        on_duplicate: opts.on_duplicate,
        source: source.as_deref(),
        kind: ProvenanceKind::Note {
            note_id: &note_id,
            ids: &ids,
        },
    };
    let added = session.db.write(
        OpSpec::new(AuditAction::NoteAdd, session.via).target(target),
        |tx| {
            let mut added = record(tx, &prepared, &ctx, &ids, &note_id, &version_id)?;
            if !added.created_note && opts.category.is_some() {
                let current =
                    crate::modules::classify::human_category(&tx.query_view(), &added.document_id)?;
                added.category_not_used =
                    current.as_ref().map(|now| now.category.as_str()) != opts.category;
            }
            if added.created_note && (opts.category.is_some() || !opts.tags.is_empty()) {
                // 已有人工类别的不改（与重复导入同一条规矩）；值相同的不算没改。
                let current = opts
                    .category
                    .map(|_| {
                        crate::modules::classify::human_category(
                            &tx.query_view(),
                            &added.document_id,
                        )
                    })
                    .transpose()?
                    .flatten();
                let category = opts.category.filter(|_| current.is_none());
                added.kept_category =
                    current.filter(|kept| Some(kept.category.as_str()) != opts.category);
                let changes = crate::modules::classify::apply(
                    tx,
                    &added.document_id,
                    &clairmap_contracts::classify::DocClassifyParams {
                        category: category.map(str::to_owned),
                        tag: opts.tags.to_vec(),
                        ..Default::default()
                    },
                    "note_add",
                )?;
                tx.merge_detail(crate::modules::classify::audit(
                    category, None, &changes, &ids,
                )?);
                crate::modules::navigation::refresh(tx, &added.document_id, false)?;
            }
            Ok::<_, NoteError>(added)
        },
    )?;
    Ok(added)
}

/// 事务里的记录：内容记录（文档、出处、批次、任务），再写笔记与第一个版本；`remind` 且内容已存在时什么也不建。
fn record(
    tx: &mut Tx<'_>,
    prepared: &Prepared,
    ctx: &ContentContext<'_>,
    ids: &HmacIds,
    note_id: &str,
    version_id: &str,
) -> Result<NoteAdded, NoteError> {
    let was_note = super::is_note_document(&tx.query_view(), &prepared.document_id)?;
    let recorded = record_content(tx, prepared, ctx)?;
    let created_note = match (&recorded.provenance_id, &recorded.batch_id) {
        (Some(provenance_id), Some(_)) => {
            store::insert_note(tx, note_id)?;
            store::insert_version(
                tx,
                note_id,
                version_id,
                &prepared.document_id,
                provenance_id,
            )?;
            if !was_note && !recorded.new_document {
                super::switch_model_source(tx, &prepared.document_id, true)?;
            }
            crate::modules::search::invalidate(
                tx,
                &prepared.document_id,
                &[crate::modules::search::Channel::Note],
            )?;
            true
        }
        // `remind` 且内容已存在：没有批次也没有出处。
        (None, None) => false,
        _ => {
            return Err(NoteError::Integrity {
                reason: "内容记录的结果不自洽",
            });
        }
    };
    // 本次新建了文档就没有已有的；否则列出除本次新建之外的几条与总数，不只报最早那条。
    let (existing_notes, existing_total) = if recorded.new_document {
        (Vec::new(), 0)
    } else {
        super::read::existing_notes(&tx.query_view(), ids, &prepared.document_id, note_id)?
    };
    let note_id = if created_note {
        Some(note_id.to_string())
    } else {
        // 没有新建：内容已经是哪条笔记，就报哪一条（只作为文件导入过时没有）。
        store::note_of_document(&tx.query_view(), &prepared.document_id)?
    };
    let detail = AuditDetail::new()
        .flag("created_document", recorded.new_document)
        .flag("duplicate", !recorded.new_document)
        .count("bytes", prepared.size);
    tx.set_detail(if recorded.restored {
        detail.flag("restored", true)
    } else {
        detail
    });
    Ok(NoteAdded {
        note_id,
        document_id: prepared.document_id.clone(),
        batch_id: recorded.batch_id,
        provenance_id: recorded.provenance_id,
        created_note,
        existing_notes,
        existing_total,
        created_document: recorded.new_document,
        restored: recorded.restored,
        kept_category: None,
        category_not_used: false,
        size: prepared.size,
        duplicate: recorded.duplicate_of,
    })
}

pub(super) fn validate_body(text: &str) -> Result<(), NoteError> {
    if text.len() > NOTE_MAX_BYTES {
        return Err(NoteError::TooLarge);
    }
    // 没有任何可见字符（只有空白、控制字符与零宽、双向控制、BOM 等格式字符）按空处理：这样的“笔记”在屏幕上什么也看不到。
    // 正文有可见字符时原样保存，不去掉开头与结尾的不可见字符。
    if !text::has_visible_char(text) {
        return Err(NoteError::Empty);
    }
    Ok(())
}
