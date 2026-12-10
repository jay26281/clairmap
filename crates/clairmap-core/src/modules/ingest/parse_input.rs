//! 解析模块要的两个只读查询（ADR-0035 D54 第 7 点）：文档的输入对象与文档的来源。
//!
//! `modules::parse` 不读 `ing_` 表（ARC-005），经这里取数：
//!
//! - [`parse_input`]：文档 `document_id` 的输入对象 ID、明文长度与 SHA-256（库里的记录），以及声明扩展名——取**最早一条出处**
//!   的文件名的扩展名（规范 sandbox.md 第 7.5 节），规范化为小写 ASCII 字母与数字、至多 16 个字符；随手记与没有扩展名时为空。
//!   文档不存在（或已墓碑）为 `Ok(None)`。
//! - [`document_origin`]：文档是不是随手记（最早一条出处的 `method` 为 `note`）。调用方据此给笔记的 `format_hint` 填 `md`
//!   （D52 第 9 点：worker 照常识别，不为笔记开旁路）。文档不存在为 `Ok(None)`。
//!
//! 只读：用 `Query`，不开事务；只含 ID、长度、哈希与扩展名，不含名称与路径（扩展名是从文件名切出来的一小段 ASCII）。

use crate::infra::crypto::object::ObjectId;
use crate::infra::db::{Query, SqlError};
use crate::infra::sandbox::validate::parse_sha256;

use super::store;

/// 一个文档的输入（消费循环构造派发要的全部身份字段）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParseInput {
    /// 输入对象 ID（`ing_document.object_id`）。
    pub(crate) object_id: ObjectId,
    /// 明文字节数（库里的记录）。
    pub(crate) plain_len: u64,
    /// 明文 SHA-256（库里的记录）。
    pub(crate) sha256: [u8; 32],
    /// 声明的扩展名：最早一条出处的文件名的扩展名，小写 ASCII 字母与数字、1–16 个字符；没有为 `None`。
    pub(crate) format_hint: Option<String>,
}

/// 文档的来源。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DocumentOrigin {
    /// 最早一条出处是随手记。
    Note,
    /// 最早一条出处是导入的文件或文件夹。
    File,
}

/// 文档 `document_id` 的输入对象与声明扩展名。文档不存在为 `Ok(None)`。
pub(crate) fn parse_input(
    view: &Query<'_>,
    document_id: &str,
) -> Result<Option<ParseInput>, SqlError> {
    if !super::search_document(view, document_id)? {
        return Ok(None);
    }
    input(view, document_id, true)
}

/// 仅供已核验笔记/版本所属关系的显式历史读取；不向解析任务派发历史内容。
pub(crate) fn retained_input(
    view: &Query<'_>,
    document_id: &str,
) -> Result<Option<ParseInput>, SqlError> {
    if !matches!(
        super::document_visibility(view, document_id)?,
        Some(super::DocumentVisibility::Current | super::DocumentVisibility::History)
    ) {
        return Ok(None);
    }
    input(view, document_id, false)
}

fn input(
    view: &Query<'_>,
    document_id: &str,
    with_format: bool,
) -> Result<Option<ParseInput>, SqlError> {
    let Some(document) = store::find_document(view, document_id)? else {
        return Ok(None);
    };
    let format_hint = if with_format {
        store::first_provenance(view, document_id, None)?
            .and_then(|first| first.file_name)
            .and_then(|name| hint_of(&name))
    } else {
        None
    };
    let object_id = parse_object_id(&document.object_id);
    let sha256 = parse_sha256(&document.sha256);
    let Some((object_id, sha256)) = object_id.zip(sha256) else {
        // 库里的记录坏了（ID 或哈希不是 64 位十六进制）：按文档不存在处理，消费循环记 `integrity`
        return Ok(None);
    };
    Ok(Some(ParseInput {
        object_id,
        plain_len: document.size,
        sha256,
        format_hint,
    }))
}

/// 文档是不是随手记。文档不存在为 `Ok(None)`。
pub(crate) fn document_origin(
    view: &Query<'_>,
    document_id: &str,
) -> Result<Option<DocumentOrigin>, SqlError> {
    if !super::search_document(view, document_id)? {
        return Ok(None);
    }
    let origin = store::first_provenance(view, document_id, None)?
        .filter(|first| first.method == super::codes::method::NOTE)
        .map(|_| DocumentOrigin::Note)
        .unwrap_or(DocumentOrigin::File);
    Ok(Some(origin))
}

/// 文件名 → 规范化的扩展名（小写 ASCII 字母与数字、1–16 个字符；不合格为 `None`）。与 `parse::kinds::normalize_extension`
/// 同一规则，两处各写一份是为了不让 ingest 依赖 parse（ARC-005 的方向：parse 调用 ingest）。
///
/// 公开给解析模块的 [`extension_of`]：子文件刚登记、还没写出处时，消费循环按成员名算它的 worker 种类（耗时估算）。
pub(crate) fn hint_of(file_name: &str) -> Option<String> {
    let base = file_name.rsplit(['/', '\\']).next().unwrap_or(file_name);
    let (stem, extension) = base.rsplit_once('.')?;
    if stem.is_empty() || extension.is_empty() || extension.len() > 16 {
        return None;
    }
    let lowered = extension.to_ascii_lowercase();
    lowered
        .bytes()
        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        .then_some(lowered)
}

/// 64 位十六进制 → 对象 ID。
fn parse_object_id(hex: &str) -> Option<ObjectId> {
    let mut id = [0u8; 32];
    for (slot, pair) in id.iter_mut().zip(hex.as_bytes().as_chunks::<2>().0) {
        let nibble = |c: u8| match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            _ => None,
        };
        *slot = (nibble(pair[0])? << 4) | nibble(pair[1])?;
    }
    (hex.len() == 64).then_some(ObjectId(id))
}

/// 文件名的扩展名（规范化后的小写 ASCII 字母与数字）：解析模块在登记子文件的同一个写事务里按成员名算种类用（没有扩展名为 `None`）。
pub(crate) fn extension_of(file_name: &str) -> Option<String> {
    hint_of(file_name)
}

#[cfg(test)]
mod tests {
    use super::*;

    // REQ: ING-012（解析的输入来自导入的记录）
    #[test]
    fn ing_012_hint_and_object_id_follow_the_wire_rules() {
        assert_eq!(hint_of("报告.txt").as_deref(), Some("txt"));
        assert_eq!(hint_of("A.JSON").as_deref(), Some("json"));
        assert_eq!(hint_of(".env"), None);
        assert_eq!(hint_of(&format!("a.{}", "x".repeat(17))), None);
        assert_eq!(hint_of("a.t×t"), None);
        let id = parse_object_id(&"ab".repeat(32)).expect("合法");
        assert_eq!(id.0[0], 0xab);
        assert!(parse_object_id(&"AB".repeat(32)).is_none(), "大写不合格");
        assert!(parse_object_id(&"ab".repeat(31)).is_none(), "长度不符");
        assert!(parse_object_id(&"zz".repeat(32)).is_none());
    }
}
