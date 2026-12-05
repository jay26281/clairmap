//! 对象存储与项目库的一致性检查（设计 4.4；NFR-005、ING-012）。
//!
//! [`consistency`] 把 `ing_document` 与 `objects/` 对账：
//!
//! - **缺失**（`missing`）：库里有文档而对象文件不在盘上——掉电可能丢掉最近一组的对象文件，续导只复核最近 2048 条，
//!   任何位置的缺失靠这里发现；
//! - **损坏**（`damaged`）：对象文件在，但头部不合法、长度与记录不符（`Quick`），或解密认证失败、明文长度或 SHA-256
//!   与库里的记录不符（`Deep`）；
//! - **孤儿**（`orphans`）：对象文件在盘上、库里没有对应文档——崩溃遗留，无害；续导遇到同内容时完整校验后沿用，
//!   不回收（尚无文档删除命令）。
//!
//! `Quick` 对每个文档只读一次元数据与 39 字节头部；`Deep` 逐个对象完整解密校验（流式，不保留明文，内存与对象大小无关）。
//! 文档按文档 ID 键集分页扫描，内存与文档总数无关。检查只读，不写库、不改对象存储；本切片只在测试与续导里使用，
//! 后续接入 `doctor`。
//!
//! 报告里只有文档 ID 与计数，没有路径与名称。

use super::content::{document_id_of, sha256_hex};
use super::error::IngestError;
use super::store::{self, CheckRow};
use super::{ConsistencyReport, Depth};
use crate::infra::crypto::object::ObjectId;
use crate::infra::db::hex_lower;
use crate::infra::vault::{Health, Vault, VaultError};
use crate::modules::project::ProjectSession;

/// 一页扫描的文档数。
const PAGE: u32 = 500;

/// 64 位十六进制文本转对象 ID；不是合法的十六进制或长度不对返回 `None`。
pub(super) fn object_id_from_hex(text: &str) -> Option<ObjectId> {
    if text.len() != 64 || !text.is_ascii() {
        return None;
    }
    let mut bytes = [0u8; 32];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(ObjectId(bytes))
}

/// 对账：逐个文档检查对象，再扫描盘上的对象找孤儿。
pub(super) fn consistency(
    session: &ProjectSession,
    depth: Depth,
) -> Result<ConsistencyReport, IngestError> {
    let vault = Vault::open(&session.dir, &session.keys)?;
    let mut report = ConsistencyReport::default();
    let mut after: Option<String> = None;
    loop {
        let rows = session
            .db
            .read(|view| store::documents_after(view, after.as_deref(), PAGE))?;
        let Some(last) = rows.last() else { break };
        after = Some(last.document_id.clone());
        for row in &rows {
            check_document(&vault, depth, row, &mut report)?;
        }
        report.documents += rows.len() as u64;
    }
    for id in vault.scan_ids() {
        let id = id.map_err(|error| IngestError::Vault(VaultError::from_io(&error)))?;
        let document_id = document_id_of(&id);
        let known = session
            .db
            .read(|view| store::find_document(view, &document_id))?;
        if !known.is_some_and(|row| row.object_id == hex_lower(&id.0)) {
            report.orphans += 1;
        }
    }
    Ok(report)
}

/// 检查一个文档的对象，把结果记进报告。读不了对象存储本身（项目目录不见等）才是错误。
fn check_document(
    vault: &Vault,
    depth: Depth,
    row: &CheckRow,
    report: &mut ConsistencyReport,
) -> Result<(), IngestError> {
    let Some(object_id) = object_id_from_hex(&row.object_id) else {
        report.damaged.push(row.document_id.clone());
        return Ok(());
    };
    match depth {
        Depth::Quick => match vault.check_cheap(&object_id, row.size) {
            Health::Ok(_) => {}
            Health::Missing => report.missing.push(row.document_id.clone()),
            // 被别的程序占用（Windows）暂时读不了：对账报告没有“未能检查”一栏，保守地按不健康记
            Health::Damaged | Health::Locked => report.damaged.push(row.document_id.clone()),
        },
        Depth::Deep => match vault.verify_digest(&object_id) {
            Ok((len, sha256)) => {
                if len != row.size || sha256_hex(&sha256) != row.sha256 {
                    report.damaged.push(row.document_id.clone());
                }
            }
            Err(VaultError::Missing) => report.missing.push(row.document_id.clone()),
            Err(VaultError::ProjectGone) => {
                return Err(IngestError::Vault(VaultError::ProjectGone));
            }
            // 完整性失败、读不了、超限：对象不健康。
            Err(_) => report.damaged.push(row.document_id.clone()),
        },
    }
    Ok(())
}
