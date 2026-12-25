//! 内容记录：从“一段明文字节”到“库里有一份文档、一个对象、一条出处、一个解析任务”（ING-003、ING-005；NTE-001、NTE-002）。
//! 文件导入流水线与随手记共用这里的函数。
//!
//! # 两段式
//!
//! 1. **准备**（事务之外，会写对象文件）：算 SHA-256 与对象 ID，判断对象在盘上的状态（[`plan_object`]），需要写才写
//!    （[`prepare_bytes`]；流式读取的大文件走调用方自己的两遍读取，之后用 [`Prepared::new`] 汇合）；
//! 2. **记录**（同一个写事务里）：[`record_content`] 登记文档（判重以数据库的 `ON CONFLICT` 为最终裁决）、对象事实、出处与解析任务。
//!
//! 对象文件先于数据库行落盘（`Vault` 的发布协议），所以崩溃最多留下暂存文件与孤儿对象，不会留下“库里有行而对象不在”的状态
//! （断电除外，由续导复核与 `check` 兜底）。
//!
//! # 复用已有对象前必须校验（设计 4.3）
//!
//! - 库里有文档行：对象做便宜的检查（存在、头部合法、长度吻合）；通过才沿用，缺失或损坏则重写（`Replace`，记为 `repaired`）；
//! - 库里没有行而对象文件在（孤儿）：做完整校验（解密并认证每个块），通过才沿用，失败则重写；
//! - 对象文件被别的程序占用（Windows 共享冲突、锁冲突）不是损坏：不重写，该条目 `failed(locked)`，重跑即可（K6）。
//!
//! # 派生 ID（设计第 3 节）
//!
//! - `document_id` = `doc_` + hex(`object_id`)[0..32]，内容级，共享项目密钥的两端一致；
//! - `provenance_id` = `prv_` + hex(HMAC(项目 ID 密钥, "prov" 0x00 批次 ID 0x00 源文件绝对路径的编码字节))[0..32]，批内确定，续导幂等；
//!   笔记用 `"note" 0x00 笔记 ID` 代替路径；条目键 `item_key` 是同一个 32 位十六进制（不带 `prv_`）；
//! - `request_key` = hex(HMAC(项目 ID 密钥, "req" 0x00 规范化请求 JSON))[0..32]，判断“同一个导入请求”。
//!
//! 名称、路径、来源与内容不进错误信息与审计；这里的错误只含类别。缓冲里的明文由调用方用 `Zeroizing` 持有。

use std::fmt;

use clairmap_contracts::common::Hlc;
use clairmap_contracts::ingest::{DuplicateInfo, DuplicatePolicy, codes};
use sha2::{Digest, Sha256};

use super::error::IngestError;
use super::store::{
    self, Counts, NewBatch, NewDocument, NewItem, NewProvenance, NewRun, ProvenanceRow,
};
use crate::infra::crypto::object::{CHUNK_LOG2_V1, HEADER_LEN, KeyId, ObjectId, TAG_LEN};
use crate::infra::db::{Db, Query, SqlError, Tx, hex_lower, rfc3339_utc_ms};
use crate::infra::ids::{HmacIds, uuid_v7};
use crate::infra::jobs::{self, JobKind};
use crate::infra::vault::{Health, Mode, Stored, Vault, VaultError};
use crate::modules::project::ProjectSession;

/// 文档 ID 的前缀。
pub(crate) const DOCUMENT_ID_PREFIX: &str = "doc_";
/// 出处 ID 的前缀。
pub(crate) const PROVENANCE_ID_PREFIX: &str = "prv_";
/// 派生 ID 里十六进制部分的字符数（128 位）。
pub(super) const ID_HEX_CHARS: usize = 32;

/// 打包的 HLC 里的墙钟毫秒（出处与批次的“导入时间”）。
pub(crate) fn hlc_wall_ms(packed: i64) -> u64 {
    u64::try_from(packed).unwrap_or(0) >> Hlc::COUNTER_BITS
}

/// 文档 ID：`doc_` + 对象 ID 十六进制的前 32 位。
pub(crate) fn document_id_of(object_id: &ObjectId) -> String {
    format!(
        "{DOCUMENT_ID_PREFIX}{}",
        &hex_lower(&object_id.0)[..ID_HEX_CHARS]
    )
}

/// 明文 SHA-256 的十六进制（展示与存库用；不进对象路径与文件名）。
pub(crate) fn sha256_hex(sha256: &[u8; 32]) -> String {
    hex_lower(sha256)
}

/// 一个批内条目的两个派生 ID：出处 ID 与条目键。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ItemIds {
    /// `prv_` + 32 位十六进制。
    pub(crate) provenance_id: String,
    /// 32 位十六进制（出处 ID 去掉前缀）。
    pub(crate) item_key: String,
}

impl ItemIds {
    fn from_digest(digest: [u8; 32]) -> Self {
        let item_key = hex_lower(&digest)[..ID_HEX_CHARS].to_string();
        Self {
            provenance_id: format!("{PROVENANCE_ID_PREFIX}{item_key}"),
            item_key,
        }
    }
}

/// 文件条目的出处 ID 与条目键：`path_bytes` 是源文件绝对路径的编码字节（`OsStr::as_encoded_bytes()`）。
/// 路径含 0x00 时返回错误（`HmacIds::labelled` 拒绝，不静默拼接）。
pub(crate) fn file_item_ids(
    ids: &HmacIds,
    batch_id: &str,
    path_bytes: &[u8],
) -> Result<ItemIds, IngestError> {
    let digest = ids.labelled("prov", &[batch_id.as_bytes(), path_bytes])?;
    Ok(ItemIds::from_digest(digest))
}

/// 笔记条目的出处 ID 与条目键：用 `"note" 0x00 笔记 ID` 代替路径。
pub(crate) fn note_item_ids(
    ids: &HmacIds,
    batch_id: &str,
    note_id: &str,
) -> Result<ItemIds, IngestError> {
    let digest = ids.labelled("prov", &[batch_id.as_bytes(), b"note", note_id.as_bytes()])?;
    Ok(ItemIds::from_digest(digest))
}

/// 备用数据流出处的 ID 与条目键（ADR-0036 D67 第 1 点，切片 5）：用“宿主文件绝对路径:流名”的字节代替普通文件的路径，
/// 其余同 [`file_item_ids`]（批内确定、续导幂等）。`host_path_bytes` 是宿主绝对路径的编码字节，`stream_name_bytes` 是流名的
/// 无损字节（UTF-16 转来的 WTF-8）；两者含 0x00 时返回错误。
pub(crate) fn stream_item_ids(
    ids: &HmacIds,
    batch_id: &str,
    host_path_bytes: &[u8],
    stream_name_bytes: &[u8],
) -> Result<ItemIds, IngestError> {
    let mut path = Vec::with_capacity(host_path_bytes.len() + 1 + stream_name_bytes.len());
    path.extend_from_slice(host_path_bytes);
    path.push(b':');
    path.extend_from_slice(stream_name_bytes);
    file_item_ids(ids, batch_id, &path)
}

/// 导入请求的键：规范化请求 JSON 的 HMAC 前 32 位十六进制。
pub(crate) fn request_key(ids: &HmacIds, canonical: &[u8]) -> Result<String, IngestError> {
    let digest = ids.labelled("req", &[canonical])?;
    Ok(hex_lower(&digest)[..ID_HEX_CHARS].to_string())
}

/// 同一明文长度的对象文件长度：39 字节头部，加上明文，加上每个 64 KiB 块一个 16 字节的认证标签（空对象也有一个标签）。
/// 沿用已有对象时用它推出 `stored_size`（与 `Vault` 写入时的密文长度一致，测试逐一比对）。
pub(crate) fn stored_len_for(size: u64) -> u64 {
    let block = 1u64 << CHUNK_LOG2_V1;
    let blocks = size.div_ceil(block).max(1);
    HEADER_LEN as u64 + size + blocks * TAG_LEN as u64
}

// ---------------------------------------------------------------------------------------------
// 对象的准备
// ---------------------------------------------------------------------------------------------

/// 对象在盘上的最终状态，登记进 `ing_object`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ObjectState {
    /// 密文文件长度。
    pub(crate) stored_size: u64,
    /// 对象头部里的密钥 ID。
    pub(crate) key_id: KeyId,
    /// 本次准备里新发布了对象文件。
    pub(crate) written: bool,
    /// 重写了缺失或损坏的对象（计入批次的 `repaired`）。
    pub(crate) repaired: bool,
}

impl ObjectState {
    /// 沿用了盘上已有的健康对象。
    pub(crate) fn reused(key_id: KeyId, size: u64) -> Self {
        Self {
            stored_size: stored_len_for(size),
            key_id,
            written: false,
            repaired: false,
        }
    }

    /// 由写入结果得到：`repaired` 表示这次写入是对缺失或损坏对象的重写。
    pub(crate) fn from_stored(stored: Stored, repaired: bool) -> Self {
        Self {
            stored_size: stored.stored_len,
            key_id: stored.key_id,
            // 另一个线程或进程先发布了同一个对象时 `existed`，本次的暂存文件已丢弃。
            written: !stored.existed,
            repaired,
        }
    }
}

/// 对盘上对象的处理决定。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ObjectPlan {
    /// 对象已在盘上且通过校验：沿用，不写。
    Reuse(ObjectState),
    /// 需要写：`Mode::Normal`（对象不存在，永不覆盖）或 `Mode::Replace`（先删缺失或损坏的对象再发布，`repair` 为真）。
    Write { mode: Mode, repair: bool },
}

/// 决定要不要写、怎么写（设计 4.3 与 6.4）。读库只读一行（文档是否已登记）；`size` 是明文字节数。
///
/// 库里的文档大小与 `size` 不符（同一个文档 ID 对应不同长度的内容）是库损坏，返回 [`IngestError::Integrity`]，不改任何东西。
///
/// 盘上的对象文件被别的程序占用（Windows 的共享冲突与锁冲突，重试后仍冲突，[`Health::Locked`]、[`VaultError::Locked`]）
/// **既不当作损坏，也不重写**：返回 `Err(IngestError::Vault(VaultError::Locked))`。这是**条目级**失败而不是致命错误，
/// 调用方（导入的 `process_file`）把它记为该条目 `failed(locked)`，重跑即可；随手记则把它当作一般的失败返回。
pub(crate) fn plan_object(
    db: &Db,
    vault: &Vault,
    object_id: &ObjectId,
    document_id: &str,
    size: u64,
) -> Result<ObjectPlan, IngestError> {
    let known = db.read(|view| store::find_document(view, document_id))?;
    let reuse_or_repair = |vault: &Vault| match vault.check_cheap(object_id, size) {
        Health::Ok(key_id) => Ok(ObjectPlan::Reuse(ObjectState::reused(key_id, size))),
        Health::Missing | Health::Damaged => Ok(ObjectPlan::Write {
            mode: Mode::Replace,
            repair: true,
        }),
        Health::Locked => Err(IngestError::Vault(VaultError::Locked)),
    };
    match known {
        Some(row) if row.size != size => Err(IngestError::Integrity {
            reason: "文档记录的大小与内容不符",
        }),
        // 库里有行：便宜的检查；缺失或损坏就重写；被占用则不动它。
        Some(_) => reuse_or_repair(vault),
        // 库里没有行：对象文件不在就新写；在（崩溃遗留的孤儿）则完整校验，通过才沿用，失败则重写；被占用则不动它。
        None => match vault.verify(object_id) {
            Ok(len) if len == size => reuse_or_repair(vault),
            Err(VaultError::Missing) => Ok(ObjectPlan::Write {
                mode: Mode::Normal,
                repair: false,
            }),
            Err(VaultError::Locked) => Err(IngestError::Vault(VaultError::Locked)),
            Ok(_) | Err(_) => Ok(ObjectPlan::Write {
                mode: Mode::Replace,
                repair: true,
            }),
        },
    }
}

/// 准备好的内容：哈希、ID 与对象状态。明文哈希只存在于加密库里，所以 `Debug` 不输出它。
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Prepared {
    pub(crate) document_id: String,
    pub(crate) object_id: ObjectId,
    /// 明文 SHA-256。
    pub(crate) sha256: [u8; 32],
    /// 明文字节数。
    pub(crate) size: u64,
    pub(crate) object: ObjectState,
}

impl Prepared {
    /// 由对象 ID、明文哈希、大小与对象状态汇合（`document_id` 由对象 ID 派生）。
    pub(crate) fn new(
        object_id: ObjectId,
        sha256: [u8; 32],
        size: u64,
        object: ObjectState,
    ) -> Self {
        Self {
            document_id: document_id_of(&object_id),
            object_id,
            sha256,
            size,
            object,
        }
    }
}

impl fmt::Debug for Prepared {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Prepared")
            .field("document_id", &self.document_id)
            .field("size", &self.size)
            .field("object", &self.object)
            .finish_non_exhaustive()
    }
}

/// 把内存里的明文（笔记等小内容）准备好：算哈希与对象 ID，按 [`plan_object`] 的决定写入对象存储。
/// 之后在写事务里调用 [`record_content`]。`bytes` 由调用方用 `Zeroizing` 持有。
pub(crate) fn prepare_bytes(
    session: &ProjectSession,
    bytes: &[u8],
) -> Result<Prepared, IngestError> {
    let vault = Vault::open(&session.dir, &session.keys)?;
    let ids = HmacIds::new(session.keys.id_key());
    prepare_bytes_with(&session.db, &vault, &ids, bytes)
}

/// 同 [`prepare_bytes`]，用调用方已有的对象存储与 ID 计算器（导入流水线持有它们，不必每次重开）。
pub(crate) fn prepare_bytes_with(
    db: &Db,
    vault: &Vault,
    ids: &HmacIds,
    bytes: &[u8],
) -> Result<Prepared, IngestError> {
    let sha256: [u8; 32] = Sha256::digest(bytes).into();
    let object_id = ids.object_id(&sha256);
    let document_id = document_id_of(&object_id);
    let size = bytes.len() as u64;
    let object = match plan_object(db, vault, &object_id, &document_id, size)? {
        ObjectPlan::Reuse(state) => state,
        ObjectPlan::Write { mode, repair } => {
            let stored = vault.store_bytes(&object_id, bytes, mode)?;
            ObjectState::from_stored(stored, repair)
        }
    };
    Ok(Prepared::new(object_id, sha256, size, object))
}

// ---------------------------------------------------------------------------------------------
// 在事务里记录
// ---------------------------------------------------------------------------------------------

/// 文件条目的出处信息。名称、路径、来源、URL 都是资料里的文本（不可信），只存进加密库。
///
/// `Debug` 手写：只输出 ID、方法码、数值与各字段的长度或有无，**不输出路径、名称、URL、原始字节**（红线 1、ADR-0032 第 2 条；
/// `{:?}`、`dbg!`、断言失败信息都会带出 `Debug`）。
#[derive(Clone, Copy)]
pub(crate) struct FileOrigin<'a> {
    /// 出处 ID（`file_item_ids` 的结果）。
    pub(crate) provenance_id: &'a str,
    /// `codes::method::FILE`（导入根本身是文件）、`codes::method::FOLDER`（在目录根之下）或 `codes::method::STREAM`
    /// （NTFS 备用数据流，ADR-0036 D67 第 1 点，切片 5 起；只在 Windows 上产生）。
    pub(crate) method: &'a str,
    /// 宿主文件的文档：`method` 为 `stream` 时必填（流是宿主文件的“子文件”），其余为空。
    pub(crate) parent_document_id: Option<&'a str>,
    /// 与宿主文件的关系：`method` 为 `stream` 时是 [`codes::relation::STREAM`]，其余为空。
    pub(crate) relation: Option<&'a str>,
    /// 绝对路径的展示形式（有损转换）。备用数据流写成“宿主绝对路径:流名”。
    pub(crate) abs_path: &'a str,
    /// 路径有损时的无损字节。
    pub(crate) path_raw: Option<&'a [u8]>,
    /// 相对导入根的路径（`/` 分隔）。
    pub(crate) rel_path: Option<&'a str>,
    /// 文件名（展示形式）。
    pub(crate) file_name: &'a str,
    /// 读取到的字节数。
    pub(crate) size: Option<u64>,
    pub(crate) modified_ms: Option<i64>,
    pub(crate) created_ms: Option<i64>,
    /// `Zone.Identifier` 流的原始字节（至多 4096 字节，原样保存作为证据）。
    pub(crate) zone_raw: Option<&'a [u8]>,
    /// 从 `Zone.Identifier` 解析出的 `HostUrl`（D31）。URL 可能含令牌，只进加密库。笔记与没有数据流、格式异常的文件为空。
    pub(crate) origin_url: Option<&'a str>,
    /// 从 `Zone.Identifier` 解析出的 `ReferrerUrl`，处理同 `origin_url`。
    pub(crate) referrer_url: Option<&'a str>,
    /// 从 `Zone.Identifier` 解析出的 `ZoneId`。
    pub(crate) zone_id: Option<u32>,
}

/// 出处的种类：导入的文件，或随手记。`Debug` 手写，不输出路径、名称与 URL（见 [`FileOrigin`]）。
#[derive(Clone, Copy)]
#[allow(
    clippy::large_enum_variant,
    reason = "FileOrigin 随 ContentContext 一次性构造、不放进容器里；boxing 会波及全部调用点，收益只是栈上的几十字节"
)]
pub(crate) enum ProvenanceKind<'a> {
    /// 导入流水线：批次行已存在，批内序号 `ordinal` 与出处信息由调用方给定。
    File {
        batch_id: &'a str,
        ordinal: u64,
        origin: FileOrigin<'a>,
    },
    /// 随手记：[`record_content`] 新建一个 `kind = note` 的批次（`done`）、一个条目与一条 `method = note` 的出处；
    /// `ids` 用来派生出处 ID。
    Note { note_id: &'a str, ids: &'a HmacIds },
}

/// [`record_content`] 的上下文。`Debug` 手写：不输出来源说明与出处里的路径、名称、URL（见 [`FileOrigin`]）。
#[derive(Clone, Copy)]
pub(crate) struct ContentContext<'a> {
    /// 内容已在库里时的处理（`append` 追加出处，`remind` 只提醒）。
    pub(crate) on_duplicate: DuplicatePolicy,
    /// 这条出处的来源（批次来源按根覆盖后的有效值）；`None` 表示没有填。
    pub(crate) source: Option<&'a str>,
    pub(crate) kind: ProvenanceKind<'a>,
}

/// 字段有没有、有多长：脱敏的 `Debug` 输出里代替内容。
fn text_len(text: Option<&str>) -> Option<usize> {
    text.map(|text| text.chars().count())
}

impl fmt::Debug for FileOrigin<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileOrigin")
            .field("provenance_id", &self.provenance_id)
            .field("method", &self.method)
            .field("parent_document_id", &self.parent_document_id)
            .field("relation", &self.relation)
            .field("abs_path_chars", &self.abs_path.chars().count())
            .field("path_raw_bytes", &self.path_raw.map(<[u8]>::len))
            .field("rel_path_chars", &text_len(self.rel_path))
            .field("file_name_chars", &self.file_name.chars().count())
            .field("size", &self.size)
            .field("modified_ms", &self.modified_ms)
            .field("created_ms", &self.created_ms)
            .field("zone_raw_bytes", &self.zone_raw.map(<[u8]>::len))
            .field("origin_url_chars", &text_len(self.origin_url))
            .field("referrer_url_chars", &text_len(self.referrer_url))
            .field("zone_id", &self.zone_id)
            .finish()
    }
}

impl fmt::Debug for ProvenanceKind<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File {
                batch_id,
                ordinal,
                origin,
            } => f
                .debug_struct("File")
                .field("batch_id", batch_id)
                .field("ordinal", ordinal)
                .field("origin", origin)
                .finish(),
            // `ids` 是项目 ID 密钥的包装，不输出
            Self::Note { note_id, .. } => f
                .debug_struct("Note")
                .field("note_id", note_id)
                .finish_non_exhaustive(),
        }
    }
}

impl fmt::Debug for ContentContext<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ContentContext")
            .field("on_duplicate", &self.on_duplicate)
            .field("source_chars", &text_len(self.source))
            .field("kind", &self.kind)
            .finish()
    }
}

/// [`record_content`] 的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Recorded {
    /// 这份内容是第一次入库（新文档、新对象、已入队解析任务）。
    pub(crate) new_document: bool,
    /// 写入的出处 ID；`remind` 且内容已存在时没有写出处。
    pub(crate) provenance_id: Option<String>,
    /// 出处所属的批次：文件是调用方给的批次；笔记是新建的批次，`remind` 且内容已存在时没有。
    pub(crate) batch_id: Option<String>,
    /// 内容已存在时，首次出处的信息（首次导入时间、原文件名、批次、来源）。
    pub(crate) duplicate_of: Option<DuplicateInfo>,
    /// 这条出处让注销过或只剩历史版本的资料重新登记了。
    pub(crate) restored: bool,
}

/// 首次出处的摘要。`exclude` 是要排除的出处 ID（刚写的自己）。
fn duplicate_info(
    view: &Query<'_>,
    document_id: &str,
    exclude: Option<&str>,
) -> Result<Option<DuplicateInfo>, SqlError> {
    let Some(first) = store::first_provenance(view, document_id, exclude)? else {
        return Ok(None);
    };
    Ok(Some(duplicate_of_row(document_id, &first)))
}

/// 来源的有效取值（ING-008、D31）：用户填了来源就是它（`auto = false`）；没填而有下载地址（`Zone.Identifier` 的 `HostUrl`）时取下载地址
/// （`auto = true`）；都没有为空。库里的来源仍是 NULL，这里只是展示时的取值；出处条目、文档摘要的首次出处与“与谁重复”共用这一条规则。
pub(crate) fn effective_source(
    source: Option<&str>,
    origin_url: Option<&str>,
) -> (Option<String>, bool) {
    match (source, origin_url) {
        (Some(source), _) => (Some(source.to_string()), false),
        (None, Some(url)) => (Some(url.to_string()), true),
        (None, None) => (None, false),
    }
}

/// 把一条出处行转成“与谁重复”的契约类型。首次出处没有用户填的来源而有下载地址时，`first_source` 取下载地址并置
/// `first_source_auto`（与出处条目、文档摘要同一规则，[`effective_source`]）。
pub(crate) fn duplicate_of_row(document_id: &str, first: &ProvenanceRow) -> DuplicateInfo {
    let (first_source, first_source_auto) =
        effective_source(first.source.as_deref(), first.origin_url.as_deref());
    DuplicateInfo {
        document_id: document_id.to_string(),
        first_batch_id: first.batch_id.clone(),
        first_imported_at: rfc3339_utc_ms(hlc_wall_ms(first.created_hlc)),
        first_file_name: first.file_name.clone(),
        first_source,
        first_source_auto,
        first_method: first.method.clone(),
    }
}

/// 在调用方的写事务里记录一份内容（设计 6.5、6.6、第 7 节）：
///
/// 1. 登记文档：`ON CONFLICT DO NOTHING` 判重，数据库的唯一约束是最终裁决（另一个进程同时导入同内容也安全）；
///    新文档同事务里登记对象事实并入队一个解析任务（重复内容不入队，ING-005）；已存在的文档只在对象被重写过时更新对象事实；
/// 2. 出处：`append` 对新内容与重复内容都追加一条（`ON CONFLICT DO NOTHING`，续导幂等），`remind` 只对新内容写；
/// 3. 随手记另外建一个 `kind = note` 的批次（`done`）与它的条目；`remind` 且内容已存在时什么也不建，只返回“与谁重复”。
///
/// 文件条目的 `ing_item` 与批次计数由流水线自己写（同一个组事务里）。不写审计：审计由外层的写入口或长操作负责。
pub(crate) fn record_content(
    tx: &mut Tx<'_>,
    prepared: &Prepared,
    ctx: &ContentContext<'_>,
) -> Result<Recorded, IngestError> {
    record(tx, prepared, ctx, None)
}

pub(super) fn record_import_content(
    tx: &mut Tx<'_>,
    prepared: &Prepared,
    ctx: &ContentContext<'_>,
    group: &mut ImportGroup,
) -> Result<Recorded, IngestError> {
    record(tx, prepared, ctx, Some(group))
}

pub(super) struct ImportGroup {
    navigation: crate::modules::navigation::ImportOrigins,
    parse: jobs::ParseEnqueue,
}

impl ImportGroup {
    pub(super) fn new(classified: bool) -> Self {
        Self {
            navigation: crate::modules::navigation::ImportOrigins::new(classified),
            parse: jobs::ParseEnqueue::default(),
        }
    }

    /// 本组还没写进库的初代解析任务。
    pub(super) fn pending_parse(&self) -> &jobs::ParseEnqueue {
        &self.parse
    }

    pub(super) fn finish(mut self, tx: &mut Tx<'_>) -> Result<(), SqlError> {
        self.parse.flush(tx)?;
        self.navigation.refresh(tx)
    }
}

fn record(
    tx: &mut Tx<'_>,
    prepared: &Prepared,
    ctx: &ContentContext<'_>,
    mut group: Option<&mut ImportGroup>,
) -> Result<Recorded, IngestError> {
    let object_hex = hex_lower(&prepared.object_id.0);
    let key_hex = hex_lower(&prepared.object.key_id.0);
    let new_document = store::insert_document(
        tx,
        &NewDocument {
            document_id: &prepared.document_id,
            object_id: &object_hex,
            sha256: &sha256_hex(&prepared.sha256),
            size: prepared.size,
        },
    )?;
    store::upsert_object(
        tx,
        &object_hex,
        &prepared.document_id,
        &key_hex,
        prepared.object.stored_size,
        new_document || prepared.object.repaired,
    )?;
    if new_document {
        if let Some(group) = &mut group {
            group.parse.add(&prepared.document_id)?;
        } else {
            jobs::enqueue_once(tx, JobKind::Parse, &prepared.document_id, 0)?;
        }
    }
    let writes_provenance = new_document
        || ctx.on_duplicate == DuplicatePolicy::Append
        || !super::search_document(&tx.query_view(), &prepared.document_id)?;
    let grouped = group.is_some();

    match ctx.kind {
        ProvenanceKind::File {
            batch_id,
            ordinal,
            origin,
        } => {
            let mut restored = false;
            let provenance_id = if writes_provenance {
                let new_origin = NewProvenance {
                    provenance_id: origin.provenance_id,
                    batch_id,
                    document_id: &prepared.document_id,
                    method: origin.method,
                    parent_document_id: origin.parent_document_id,
                    relation: origin.relation,
                    ordinal,
                    rel_path: origin.rel_path,
                    abs_path: Some(origin.abs_path),
                    path_raw: origin.path_raw,
                    file_name: Some(origin.file_name),
                    size: origin.size,
                    file_modified_ms: origin.modified_ms,
                    file_created_ms: origin.created_ms,
                    source: ctx.source,
                    origin_url: origin.origin_url,
                    referrer_url: origin.referrer_url,
                    zone_id: origin.zone_id,
                    zone_raw: origin.zone_raw,
                };
                let inserted = if let Some(group) = group {
                    let inserted;
                    (inserted, restored) = store::insert_import_provenance(
                        tx,
                        &new_origin,
                        group.navigation.classified_batch(),
                        &mut group.parse,
                    )?;
                    if inserted {
                        group.navigation.record(
                            &prepared.document_id,
                            new_document,
                            restored || origin.parent_document_id.is_some(),
                        );
                    }
                    inserted
                } else {
                    let inserted;
                    (inserted, restored) = store::insert_provenance(tx, &new_origin)?;
                    inserted
                };
                (inserted
                    || super::search_provenance(
                        &tx.query_view(),
                        &prepared.document_id,
                        origin.provenance_id,
                    )?
                    .is_some())
                .then(|| origin.provenance_id.to_string())
            } else {
                None
            };
            // 文件导入的报告只为实际展示的重复条目补齐首次出处。
            let duplicate_of = if new_document || grouped {
                None
            } else {
                duplicate_info(
                    &tx.query_view(),
                    &prepared.document_id,
                    provenance_id.as_deref(),
                )?
            };
            Ok(Recorded {
                new_document,
                provenance_id,
                batch_id: Some(batch_id.to_string()),
                duplicate_of,
                restored,
            })
        }
        ProvenanceKind::Note { note_id, ids } => {
            if !writes_provenance {
                // remind 且内容已存在：不建批次、不写出处，只告诉调用方与谁重复。
                let duplicate_of = duplicate_info(&tx.query_view(), &prepared.document_id, None)?;
                return Ok(Recorded {
                    new_document: false,
                    provenance_id: None,
                    batch_id: None,
                    duplicate_of,
                    restored: false,
                });
            }
            let batch_id = uuid_v7()?;
            let item = note_item_ids(ids, &batch_id, note_id)?;
            let now_ms = i64::try_from(tx.hlc().wall_ms).unwrap_or(i64::MAX);
            let status = if new_document {
                codes::status::IMPORTED
            } else {
                codes::status::DUPLICATE
            };
            let mut counts = Counts {
                files_seen: 1,
                repaired: u64::from(prepared.object.repaired),
                ..Counts::default()
            };
            if new_document {
                counts.imported = 1;
                counts.bytes_new = prepared.size;
            } else {
                counts.duplicate = 1;
                counts.bytes_dup = prepared.size;
            }
            store::insert_batch(
                tx,
                &NewBatch {
                    batch_id: &batch_id,
                    kind: codes::kind::NOTE,
                    source: ctx.source,
                    on_duplicate: duplicate_policy_text(ctx.on_duplicate),
                },
            )?;
            let (_, restored) = store::insert_provenance(
                tx,
                &NewProvenance {
                    provenance_id: &item.provenance_id,
                    batch_id: &batch_id,
                    document_id: &prepared.document_id,
                    method: codes::method::NOTE,
                    parent_document_id: None,
                    relation: None,
                    ordinal: 0,
                    rel_path: None,
                    abs_path: None,
                    path_raw: None,
                    file_name: None,
                    size: Some(prepared.size),
                    file_modified_ms: None,
                    file_created_ms: None,
                    source: ctx.source,
                    origin_url: None,
                    referrer_url: None,
                    zone_id: None,
                    zone_raw: None,
                },
            )?;
            counts.restored = u64::from(restored);
            store::insert_run(
                tx,
                &NewRun {
                    batch_id: &batch_id,
                    state: codes::state::DONE,
                    request: None,
                    request_key: None,
                    started_ms: now_ms,
                    finished_ms: Some(now_ms),
                    counts,
                },
            )?;
            store::upsert_item(
                tx,
                &NewItem {
                    batch_id: &batch_id,
                    item_key: &item.item_key,
                    seq: 0,
                    entry: codes::entry::FILE,
                    status,
                    reason: None,
                    provenance_id: Some(&item.provenance_id),
                    document_id: Some(&prepared.document_id),
                    path: "",
                    path_raw: None,
                    size: Some(prepared.size),
                    finished_ms: now_ms,
                    restored: (!new_document).then_some(restored),
                },
            )?;
            let duplicate_of = if new_document {
                None
            } else {
                duplicate_info(
                    &tx.query_view(),
                    &prepared.document_id,
                    Some(&item.provenance_id),
                )?
            };
            Ok(Recorded {
                new_document,
                provenance_id: Some(item.provenance_id),
                batch_id: Some(batch_id),
                duplicate_of,
                restored,
            })
        }
    }
}

/// 重复策略存进 `ing_batch.on_duplicate` 的文本。
pub(crate) fn duplicate_policy_text(policy: DuplicatePolicy) -> &'static str {
    match policy {
        DuplicatePolicy::Append => "append",
        DuplicatePolicy::Remind => "remind",
    }
}
