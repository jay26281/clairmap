//! 容器展开出来的子文件成为文档（ADR-0036 D61 第 1–4 点）：成员出处、`expand` 批次与它们对消费循环的接口。
//!
//! - 子文件只以对象形式存在，从不写成磁盘上的文件；成员名（含 `../`、绝对路径、控制字符）只用于展示与按最后一段的扩展名分派；
//! - 成员出处的 ID 是确定的（[`member_provenance_id`]，D61 第 3 点），重新展开同一个容器不产生重复的出处；
//! - 一次消费运行第一次发布子文件时才建 `expand` 批次（[`ExpandBatch`]，D61 第 4 点），本次运行的成员出处都挂在它下面；
//! - 全部写入发生在调用方的写事务里（任务记 `done` 的同一个事务，D61 第 1 点），不写审计（审计由外层的长操作负责）。

use std::collections::{HashMap, HashSet};

use clairmap_contracts::ingest::{DocumentLocation, LocationStep};
use clairmap_contracts::ir::ChildRelation;

use super::codes;
use super::content::{
    ID_HEX_CHARS, PROVENANCE_ID_PREFIX, document_id_of, duplicate_policy_text, sha256_hex,
};
use super::error::IngestError;
use super::store::{self, Counts, DocumentRow, NewBatch, NewDocument, NewProvenance, NewRun};
use crate::infra::db::{Query, Tx, hex_lower};
use crate::infra::ids::{HmacIds, uuid_v7};
use crate::infra::jobs::{self, Claimed};
use crate::infra::vault::{Mode, StagedObject};

/// 成员出处的 ID（D61 第 3 点）：`prv_` + hex(HMAC(项目 ID 密钥, `"member"` ‖ 0x00 ‖ `parent_document_id` ‖ 0x00 ‖ `relation`
/// ‖ 0x00 ‖ 名称的无损字节 ‖ 0x00 ‖ 同名序号))[0..32]。
///
/// - `parent_document_id` 是所在容器的文档 ID；`relation` 是 [`codes::relation`] 的取值；
/// - `name_bytes` 是成员名的**无损**字节：有 `name_raw` 时用它（容器里存的字节，与解码规则无关），否则是解码后名称的 UTF-8 字节——
///   同一个名字不管用哪个版本的解码规则、哪个版本的解析器，算出来的 ID 一样（重新展开时出处仍然只有一条）；
/// - `ordinal` 是同名序号：同一个容器里名字相同的第几个成员（按容器里的顺序，从 0 起）；序号写成十进制文本参与计算。
///
/// 所以重新解析同一个压缩包（代次加一、解析器升级、补了口令）不会生出重复的出处；两台设备各自展开同一个压缩包得到相同的
/// 出处 ID，以后同步时自然合并。已存在的 ID 不重写（`insert_provenance` 的 `ON CONFLICT DO NOTHING`）。
///
/// 名称字节允许含 0x00（UTF-16 存的名称）：它后面只有不带前导零的十进制序号，切分是唯一的（见
/// [`HmacIds::labelled_with_nul_part`]）。`parent_document_id` 或 `relation` 含 0x00 时返回错误。
pub(crate) fn member_provenance_id(
    ids: &HmacIds,
    parent_document_id: &str,
    relation: &str,
    name_bytes: &[u8],
    ordinal: u32,
) -> Result<String, IngestError> {
    let digest = ids.labelled_with_nul_part(
        "member",
        &[
            parent_document_id.as_bytes(),
            relation.as_bytes(),
            name_bytes,
            ordinal.to_string().as_bytes(),
        ],
        2,
    )?;
    Ok(format!(
        "{PROVENANCE_ID_PREFIX}{}",
        &hex_lower(&digest)[..ID_HEX_CHARS]
    ))
}

/// [`ChildRelation`] 写进出处 `relation` 列的文本（与 `clairmap_contracts::ingest::codes::relation` 同值）。
fn relation_text(relation: ChildRelation) -> &'static str {
    match relation {
        ChildRelation::ArchiveMember => codes::relation::ARCHIVE_MEMBER,
        ChildRelation::Attachment => codes::relation::ATTACHMENT,
        ChildRelation::EmbeddedObject => codes::relation::EMBEDDED_OBJECT,
        ChildRelation::EmbeddedImage => codes::relation::EMBEDDED_IMAGE,
    }
}

/// 成员路径的最后一段（出处的 `file_name`）。`/` 与 `\` 都算分隔符（Windows 上打的包两种都出现过）；末尾的分隔符先去掉；
/// 整个名字只有分隔符时原样返回。名称是不可信文本：这里只做字符串切分，不碰文件系统。
fn last_segment(name: &str) -> &str {
    let trimmed = name.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        return name;
    }
    trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed)
}

/// 一个展开出来的子文件，待发布、建文档、入队（[`record_children`] 的输入）。`Debug` 手写：不输出成员名与原始字节。
#[derive(Clone, Copy)]
pub(crate) struct ChildSpec<'a> {
    /// 成员路径或附件名（解码后的展示形式，untrusted）：进出处的 `rel_path`，最后一段进 `file_name`。
    pub(crate) name: &'a str,
    /// 名称的无损字节（至多 4 KiB，untrusted）：名称不是严格合法的 UTF-8 时都有（GBK、CP437、UTF-16 存的名称都带，
    /// 不只是解码有损时；契约 `ChildRef::name_raw` 的语义）。进出处的 `path_raw`，也是出处 ID 里的“名称的无损字节”。
    pub(crate) name_raw: Option<&'a [u8]>,
    /// 与容器的关系（出处的 `relation`）。
    pub(crate) relation: ChildRelation,
    /// 容器里记录的修改时间（Unix 毫秒，不可信，只作展示）：进出处的 `file_modified_ms`。
    pub(crate) modified: Option<i64>,
}

/// 一个暂存的子文件与它的出处信息（[`record_children`] 的输入项）。
pub(crate) struct ChildInput<'a, 'v> {
    /// 核心边收边加密的暂存对象：`record_children` 在调用方的写事务里发布它（与导入的写入协议相同）。
    pub(crate) staged: StagedObject<'v>,
    /// 核心重算的 SHA-256（`child` 帧的声明只做核对）。
    pub(crate) sha256: [u8; 32],
    /// 字节数。
    pub(crate) size: u64,
    /// 出处信息。
    pub(crate) spec: ChildSpec<'a>,
}

impl std::fmt::Debug for ChildSpec<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ChildSpec")
            .field("name_chars", &self.name.chars().count())
            .field("name_raw_bytes", &self.name_raw.map(<[u8]>::len))
            .field("relation", &self.relation)
            .field("modified", &self.modified)
            .finish()
    }
}

/// 一个子文件登记之后的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChildRecorded {
    /// 在本次回传中的位置；被抑制的成员没有登记结果。
    pub(crate) input_index: usize,
    /// 新排了解析任务，包括重新获得活出处的资料。
    pub(crate) enqueued: bool,
    /// 子文件对应的文档 ID（新建的或已有的）。
    pub(crate) document_id: String,
    /// 成员出处的 ID（确定的；见 [`member_provenance_id`]）。
    pub(crate) provenance_id: String,
    /// 内容是第一次入库：建了文档并入队了解析任务；为假时内容已在库里，只追加了一条出处，不入队。
    pub(crate) new_document: bool,
}

/// 一次消费运行里的 `expand` 批次（D61 第 4 点）。**懒建**：本次运行第一次发布子文件时，[`expand_batch_id`] 在那个写事务里
/// 建批次（种类 `expand`、没有来源、重复策略 `append`）与运行记录（`running`）；之后的子文件都用同一个批次 ID。
/// 一次运行没有发布任何子文件就不建，[`finish_expand_batch`] 也什么都不做。`batch show` 能看到这次解析展开了哪些成员。
#[derive(Debug, Default)]
pub(crate) struct ExpandBatch {
    /// 批次 ID（UUIDv7）；还没有建时为空。
    batch_id: Option<String>,
    /// 下一个成员出处的批内序号（`ordinal`，从 0 起，按发布的先后）。
    next_ordinal: u64,
    /// 累计的子文件数（新文档与重复各算一个），收尾时写进运行记录。
    published: u64,
    /// 其中新文档、已有内容各占的字节数。
    new_bytes: u64,
    duplicate_bytes: u64,
    /// 其中内容是第一次入库的（新文档）。
    new_documents: u64,
    /// 其中内容已在库里的（只追加了出处）。
    duplicates: u64,
    /// `duplicates` 里重新登记的。
    restored: u64,
    /// 其中库里有文档行而对象文件原先不在、这次补上的。
    repaired: u64,
}

impl ExpandBatch {
    /// 运行开始时构造（空）。
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// 本次运行有没有建批次。
    #[cfg(test)]
    pub(crate) fn is_open(&self) -> bool {
        self.batch_id.is_some()
    }

    /// 已经发布的子文件数。
    pub(crate) fn published(&self) -> u64 {
        self.published
    }

    /// 下一个成员出处的批内序号。
    fn next_ordinal(&self) -> u64 {
        self.next_ordinal
    }

    /// 记一个已发布的子文件。
    fn advance(&mut self, size: u64, new_document: bool, restored: bool, repaired: bool) {
        self.next_ordinal = self.next_ordinal.saturating_add(1);
        self.published = self.published.saturating_add(1);
        if new_document {
            self.new_documents = self.new_documents.saturating_add(1);
            self.new_bytes = self.new_bytes.saturating_add(size);
        } else {
            self.duplicates = self.duplicates.saturating_add(1);
            self.restored = self.restored.saturating_add(u64::from(restored));
            self.duplicate_bytes = self.duplicate_bytes.saturating_add(size);
        }
        if repaired {
            self.repaired = self.repaired.saturating_add(1);
        }
    }

    /// 收尾写进运行记录的计数：每个子文件算一个“扫描到的文件”，新文档算 `imported`、已有内容算 `duplicate`。
    fn counts(&self) -> Counts {
        Counts {
            files_seen: self.published,
            imported: self.new_documents,
            duplicate: self.duplicates,
            restored: self.restored,
            bytes_new: self.new_bytes,
            bytes_dup: self.duplicate_bytes,
            repaired: self.repaired,
            ..Counts::default()
        }
    }
}

/// 在写事务里取 `expand` 批次的 ID：还没有建时建批次与运行记录（`running`）。同一个 [`ExpandBatch`] 在一次运行里只用一个。
pub(crate) fn expand_batch_id<'s>(
    tx: &mut Tx<'_>,
    ids: &HmacIds,
    state: &'s mut ExpandBatch,
) -> Result<&'s str, IngestError> {
    let _ = ids;
    if state.batch_id.is_none() {
        let batch_id = uuid_v7()?;
        store::insert_batch(
            tx,
            &NewBatch {
                batch_id: &batch_id,
                kind: codes::kind::EXPAND,
                source: None,
                on_duplicate: duplicate_policy_text(
                    clairmap_contracts::ingest::DuplicatePolicy::Append,
                ),
            },
        )?;
        let now_ms = i64::try_from(tx.hlc().wall_ms).unwrap_or(i64::MAX);
        store::insert_run(
            tx,
            &NewRun {
                batch_id: &batch_id,
                state: codes::state::RUNNING,
                request: None,
                request_key: None,
                started_ms: now_ms,
                finished_ms: None,
                counts: Counts::default(),
            },
        )?;
        state.batch_id = Some(batch_id);
    }
    Ok(state
        .batch_id
        .as_deref()
        .expect("批次 ID 刚刚建好或早已建好"))
}

/// 运行结束的收尾：批次建了就记 `done`（计数覆盖为累计值）；没建什么也不做。在结束长操作的那个写事务里调用；
/// 运行以任何方式中止（含冲突、沙箱不可用）也要调用，否则批次留在 `running`，`batch list` 显示为 `interrupted`。
pub(crate) fn finish_expand_batch(tx: &mut Tx<'_>, state: &ExpandBatch) -> Result<(), IngestError> {
    let Some(batch_id) = state.batch_id.as_deref() else {
        return Ok(());
    };
    let now_ms = i64::try_from(tx.hlc().wall_ms).unwrap_or(i64::MAX);
    store::finish_run(tx, batch_id, now_ms, &state.counts())?;
    Ok(())
}

/// 把一个容器任务成功回传的子文件登记成文档（D61 第 1 点；**在把任务记 `done` 的同一个写事务里**调用）。对每个子文件，
/// 按给出的顺序：
///
/// 1. **发布对象**：把暂存的子文件对象移入对象存储（[`StagedObject::publish`]，`Mode::Normal`；同导入的写入协议：对象文件先于
///    数据库行落盘，崩溃最多留下孤儿对象）。发布失败（磁盘空间不足等）整个事务回滚，任务以该原因重新提交；
/// 2. **登记文档**：`ing_document` 判重（`ON CONFLICT DO NOTHING`，数据库的唯一约束是最终裁决）。内容是新的：建文档、登记对象事实，
///    并用 `jobs::enqueue_child` 入队一个解析任务——`root_task_id` 继承 `parent` 的根，`depth` 为 `parent.depth + 1`，代次 0
///    （与 `enqueue_once` 同样“已有就什么也不做”；不调用 `enqueue_once`，那是根任务的入队）。内容已在库里：不重复存储、不入队；
///    库里有文档行而对象文件原先不在（缺失）时这次发布把它补上，对象事实随之更新（计为 `repaired`）；
/// 3. **写成员出处**：批次是本次运行的 `expand` 批次（[`expand_batch_id`]，懒建），`method = member`，`parent_document_id` 是
///    `parent.subject_id`（容器的文档），`relation`、`rel_path`（成员路径的展示形式）、`path_raw`（名称的无损字节，有就写）、
///    `file_name`（路径最后一段）、`size`、`file_modified_ms`（容器里记录的修改时间）取自输入；`abs_path` 为空；出处 ID 由
///    [`member_provenance_id`] 派生，同名序号按本次调用里出现的先后数。重复内容也写出处（同导入的 `append` 策略）；
///    `ON CONFLICT DO NOTHING`，重新展开时不重复。
///
/// 返回每个子文件的结果，顺序同输入。`parent` 是容器任务（要它的文档 ID、`root_task_id` 与 `depth`）；`ids` 是本项目的
/// 确定性 ID 计算器（对象 ID 与出处 ID 由它派生）。
pub(crate) fn record_children(
    tx: &mut Tx<'_>,
    ids: &HmacIds,
    parent: &Claimed,
    batch: &mut ExpandBatch,
    children: Vec<ChildInput<'_, '_>>,
) -> Result<Vec<ChildRecorded>, IngestError> {
    let mut recorded = Vec::with_capacity(children.len());
    // 同名序号：同一个容器里（关系，名称的无损字节）相同的第几个成员，按本次调用里出现的先后。
    let mut same_name: HashMap<(&'static str, Vec<u8>), u32> =
        HashMap::with_capacity(children.len());
    for (input_index, child) in children.into_iter().enumerate() {
        let ChildInput {
            staged,
            sha256,
            size,
            spec,
        } = child;

        let object_id = ids.object_id(&sha256);
        let document_id = document_id_of(&object_id);
        // 同一稳定边被显式撤下时，重新展开不得发布这份内容。
        let relation = relation_text(spec.relation);
        let name_bytes: &[u8] = spec.name_raw.unwrap_or(spec.name.as_bytes());
        let ordinal = same_name
            .entry((relation, name_bytes.to_vec()))
            .or_insert(0);
        let provenance_id =
            member_provenance_id(ids, &parent.subject_id, relation, name_bytes, *ordinal)?;
        *ordinal = ordinal.saturating_add(1);
        let provenance_id = if store::lifecycle::origin_document(&tx.query_view(), &provenance_id)?
            .is_some_and(|previous| previous != document_id)
        {
            // 同一位置被重新识别为不同内容，保留原出处的身份与墓碑。
            let digest = ids.labelled(
                "member-content",
                &[provenance_id.as_bytes(), document_id.as_bytes()],
            )?;
            format!(
                "prv_{}",
                &hex_lower(&digest)[..super::content::ID_HEX_CHARS]
            )
        } else {
            provenance_id
        };
        if store::lifecycle::member_suppressed(
            &tx.query_view(),
            &parent.subject_id,
            relation,
            &provenance_id,
            &document_id,
        )? {
            continue;
        }

        // 1. 发布对象（已有同 ID 的对象就沿用，暂存文件丢弃）。
        let stored = staged.publish(Mode::Normal)?;

        // 2. 登记文档（判重以数据库的 `ON CONFLICT` 为最终裁决）。
        let object_hex = hex_lower(&object_id.0);
        let new_document = store::insert_document(
            tx,
            &NewDocument {
                document_id: &document_id,
                object_id: &object_hex,
                sha256: &sha256_hex(&sha256),
                size,
            },
        )?;
        // 库里已有文档行而盘上没有对象（`existed` 为假）：这次发布补上了缺失的对象。
        let repaired = !new_document && !stored.existed;
        if !new_document {
            let known = store::find_document_including_deleted(&tx.query_view(), &document_id)?
                .ok_or(IngestError::Integrity {
                    reason: "文档记录在同一个事务里不见了",
                })?;
            if known.size != size {
                return Err(IngestError::Integrity {
                    reason: "文档记录的大小与内容不符",
                });
            }
        }
        if new_document || repaired {
            store::upsert_object(
                tx,
                &object_hex,
                &document_id,
                &hex_lower(&stored.key_id.0),
                stored.stored_len,
                true,
            )?;
        }
        if new_document {
            jobs::enqueue_child(tx, parent, &document_id, 0)?;
        }

        let batch_ordinal = batch.next_ordinal();
        let batch_id = expand_batch_id(tx, ids, batch)?;
        let (inserted, restored) = store::insert_provenance(
            tx,
            &NewProvenance {
                provenance_id: &provenance_id,
                batch_id,
                document_id: &document_id,
                method: codes::method::MEMBER,
                parent_document_id: Some(&parent.subject_id),
                relation: Some(relation),
                ordinal: batch_ordinal,
                rel_path: Some(spec.name),
                abs_path: None,
                path_raw: spec.name_raw,
                file_name: Some(last_segment(spec.name)),
                size: Some(size),
                file_modified_ms: spec.modified,
                file_created_ms: None,
                source: None,
                origin_url: None,
                referrer_url: None,
                zone_id: None,
                zone_raw: None,
            },
        )?;
        let mut enqueued = new_document;
        if inserted
            && !new_document
            && let Some(task) = jobs::latest_task(&tx.query_view(), &document_id)?
            && task.state == jobs::TaskState::Retired
        {
            let generation = task
                .generation
                .checked_add(1)
                .ok_or_else(|| crate::infra::db::SqlError::row_shape(0))?;
            enqueued = jobs::enqueue_child(tx, parent, &document_id, generation)?;
            if enqueued {
                crate::modules::navigation::refresh(tx, &document_id, false)?;
            }
        }
        batch.advance(size, new_document, restored, repaired);
        recorded.push(ChildRecorded {
            input_index,
            enqueued,
            document_id,
            provenance_id,
            new_document,
        });
    }
    Ok(recorded)
}

/// 一个容器的直接子文件数（“已展开数”，`doc show` 的条目计数，D61 第 7 点）：出处指向它的文档（去重）。
/// `include_streams` 为假时不把备用数据流算作子文件。
pub(crate) fn count_children(
    view: &Query<'_>,
    parent_document_id: &str,
    include_streams: bool,
) -> Result<u64, IngestError> {
    Ok(super::store::count_children(
        view,
        parent_document_id,
        !include_streams,
    )?)
}

/// 文档的“所在位置”（`doc show`，D61 第 7 点）：从最早一条成员出处往上回溯到磁盘上的文件。
/// 备用数据流直接用登记的路径。`containers` 从外到内，第一项是磁盘上的文件（名称取它最早一条出处的文件名，`method` 是
/// `file` / `folder` / `note`），最后一项是本文档的直接容器；`member_name` 是本文档在直接容器里的成员路径。
/// 同一内容出现在多处时（同一个压缩包导入两次、同一个成员出现在两个压缩包里）取最早一条成员出处，
/// 其余的处数记在 `other_occurrences`。磁盘上导入的文件与随手记（没有任何成员出处）返回 `Ok(None)`。
/// 只读；链上的文档不存在（库损坏）返回 [`IngestError::Integrity`]。
pub(crate) fn document_location(
    view: &Query<'_>,
    document_id: &str,
) -> Result<Option<DocumentLocation>, IngestError> {
    let Some(first) = store::earliest_container_provenance(view, document_id)? else {
        return Ok(None);
    };
    let other_occurrences = store::count_container_provenance(view, document_id)?.saturating_sub(1);
    if first.method == codes::method::STREAM {
        return Ok(first.abs_path.map(|member_name| DocumentLocation {
            containers: Vec::new(),
            member_name,
            other_occurrences,
        }));
    }
    let member_name = first
        .rel_path
        .clone()
        .or_else(|| first.file_name.clone())
        .unwrap_or_default();
    // 从本文档的直接容器往上走；`inner` 暂存从内到外的各层，最后反过来。
    let mut inner: Vec<LocationStep> = Vec::new();
    let mut current = first.parent_document_id.clone();
    let mut seen = HashSet::from([document_id.to_owned()]);
    loop {
        let Some(container) = current else {
            return Err(IngestError::Integrity {
                reason: "成员出处没有指向容器",
            });
        };
        if seen.len() > super::places::WALK_LIMIT || !seen.insert(container.clone()) {
            return Ok(None);
        }
        if store::find_document(view, &container)?.is_none() {
            return Err(IngestError::Integrity {
                reason: "容器链上的文档不存在",
            });
        }
        match store::earliest_container_provenance(view, &container)? {
            // 这一层自己也是从容器里展开出来的：再往上走。
            Some(outer) if outer.method == codes::method::MEMBER => {
                inner.push(LocationStep {
                    document_id: container,
                    name: outer
                        .rel_path
                        .clone()
                        .or_else(|| outer.file_name.clone())
                        .unwrap_or_default(),
                    method: outer.method,
                    relation: outer.relation,
                });
                current = outer.parent_document_id;
            }
            Some(stream) => {
                let Some(name) = stream.abs_path else {
                    return Ok(None);
                };
                inner.push(LocationStep {
                    document_id: container,
                    name,
                    method: stream.method,
                    relation: None,
                });
                break;
            }
            // 磁盘上的文件或随手记：链的起点。
            None => {
                let origin = store::first_provenance(view, &container, None)?;
                inner.push(LocationStep {
                    document_id: container,
                    name: origin
                        .as_ref()
                        .and_then(|row| row.file_name.clone().or_else(|| row.abs_path.clone()))
                        .unwrap_or_default(),
                    method: origin
                        .as_ref()
                        .map(|row| row.method.clone())
                        .unwrap_or_else(|| codes::method::FILE.to_string()),
                    relation: None,
                });
                break;
            }
        }
    }
    inner.reverse();
    Ok(Some(DocumentLocation {
        containers: inner,
        member_name,
        other_occurrences,
    }))
}

/// 某个容器的直接子文件（`doc list --parent`，D61 第 7 点）：出处指向它的文档（去重，备用数据流也算），按各自最早一条
/// 这种出处的先后排列，分页；同时给出总数。只读。
pub(crate) fn list_children(
    view: &Query<'_>,
    parent_document_id: &str,
    limit: u32,
    offset: u32,
) -> Result<(Vec<DocumentRow>, u64), IngestError> {
    let ids = store::child_documents(view, parent_document_id, false, limit, offset)?;
    let mut rows = Vec::with_capacity(ids.len());
    for id in ids {
        // `child_documents` 已经按存在的文档筛过；这里再取一次行只为摘要，缺失的行（并发删除）跳过。
        if let Some(row) = store::find_document(view, &id)? {
            rows.push(row);
        }
    }
    let total = store::count_children(view, parent_document_id, false)?;
    Ok((rows, total))
}

/// 一个文档的各条出处所在的路径（展示形式，按“首次出现”的顺序，至多 [`PROVENANCE_PATHS_MAX`] 条出处）：每条出处给相对
/// 导入根的路径（成员出处是成员路径）与绝对路径（成员出处没有），没有的略去。路径是不可信文本（成员名、文件名），调用方
/// 只用来取线索（wxapkg 的 AppID 候选，ADR-0036 D70 第 6 点），不当文件系统路径用。只读。
pub(crate) fn provenance_paths(
    view: &Query<'_>,
    document_id: &str,
) -> Result<Vec<String>, IngestError> {
    let rows = store::list_provenance(view, document_id, PROVENANCE_PATHS_MAX, 0)?;
    let mut paths = Vec::with_capacity(rows.len() * 2);
    for row in rows {
        paths.extend(row.rel_path);
        paths.extend(row.abs_path);
    }
    Ok(paths)
}

/// [`provenance_paths`] 至多看的出处条数。
const PROVENANCE_PATHS_MAX: u32 = 16;
