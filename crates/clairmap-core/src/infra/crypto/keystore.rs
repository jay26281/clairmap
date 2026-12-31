//! 密钥层级与密钥文件（SEC-001、SEC-002、SEC-009、PLT-005、PLT-006；docs/specs/crypto.md 第 3–5 节，ADR-0010、ADR-0026）。
//!
//! ```text
//! 主密钥 MK（master.key，密钥目录）
//! ├─ 客户端记录 client.json（数据目录）：Ed25519 + X25519 私钥，由 MK 包裹
//! ├─ 全局库密钥 = HKDF(MK, "clairmap/v1/global-db")
//! └─ 项目密钥 DEK（project.key，项目目录）：由 MK 包裹
//!    ├─ 对象密钥 / 项目库密钥 / 索引密钥 = HKDF(DEK, "clairmap/v1/{object,project-db,index}")
//!    └─ 项目 ID 密钥：独立随机，由 DEK 包裹，存于同一个 project.key
//! ```
//!
//! # 子模块
//!
//! - [`master`]：创建与读取 `master.key`，读取前按 ADR-0026 检查目录与文件权限（`Error` 级发现拒绝，`Warning` 级只提示）；
//!   已有密钥目录的权限问题由 `repair_key_dir_permissions` 只收紧、绝不放宽地修复（`clairmap init` 调用）。
//! - [`derive`]：HKDF-SHA256 子密钥派生与密钥 ID。
//! - [`wrap`]：XChaCha20-Poly1305 信封包裹，关联数据把密文绑定到用途、项目与包裹密钥。
//! - [`client`]：设备身份（客户端 ID、签名与协商密钥对）及其签名、验签、密钥协商。
//! - [`project`]：创建与打开 `project.key`，得到 [`ProjectKeys`]。
//! - [`transfer`]：主密钥的导出与导入（SEC-014）：导出文件的暂存与发布、导入的安装、待补记标记 `key-import.pending`。
//! - [`error`]：统一的 [`KeyError`]。`Display` 与 `Debug` 只含路径、类别与修复提示，不含密钥材料。
//! - `files`（私有）：限长读取、“先创建私有文件再写入”、不覆盖的原子发布（含崩溃残留的清理）、读取前的信封检查。
//! - `time`（私有）：密钥文件里的 RFC 3339 UTC 毫秒时间戳。
//!
//! 对外的类型与函数都是 `pub(crate)`，适配层不能直接调用（PLT-001）；常用项在这里再导出。
//!
//! # 安全约定
//!
//! - 秘密值（MK、DEK、派生子密钥、私钥）放在 `Zeroizing` 或自身清零的类型里，不实现会输出内容的 `Debug` / `Display`，
//!   也不实现 `Clone`。包裹后的密文、公钥与密钥 ID 不是秘密，可以出现在文件与错误信息里。
//! - 包裹密文的任何解包失败（密钥不对、被挪作他用、被篡改、截断）一律返回同一个 [`KeyError::Integrity`]，不区分原因。
//! - 本模块只在内存里处理密钥；写密钥文件一律“先创建私有文件再写入”（SEC-006）。`master.key`、`client.json`、`project.key`
//!   先写同目录的私有临时文件（`.xxxxxxxx.tmp`，只授当前用户，发布后立即删除，崩溃残留超过一小时由下次发布清理），
//!   再用硬链接原子发布，绝不覆盖已有文件。`master.key` 的临时文件含明文主密钥，与 `master.key` 同目录、同样受保护，
//!   存在的时间只有写入到发布之间的几毫秒。

pub(crate) mod client;
pub(crate) mod derive;
pub(crate) mod error;
mod files;
pub(crate) use files::sync_parent_dir;
pub(crate) mod master;
pub(crate) mod project;
mod time;
pub(crate) mod transfer;
pub(crate) mod wrap;

// 调用方（init、项目管理、对象存储、审计）在切片 1b 接入；接入后移除这些 allow。
#[allow(unused_imports)]
pub(crate) use client::{
    CLIENT_RECORD_FILE, ClientIdentity, create_client, load_client, verify_signature,
};
#[allow(unused_imports)]
pub(crate) use derive::{Secret32, derive_subkey, key_id_of, label};
#[allow(unused_imports)]
pub(crate) use error::KeyError;
#[allow(unused_imports)]
pub(crate) use master::{
    MASTER_KEY_FILE, MasterKey, create_master_key, create_master_key_tolerating, load_master_key,
    load_master_key_scoped, load_master_key_with_warnings, read_master_key_file,
    repair_key_dir_permissions,
};
#[allow(unused_imports)]
pub(crate) use project::{PROJECT_KEY_FILE, ProjectKeys, create_project_keys, open_project_keys};
#[allow(unused_imports)]
pub(crate) use transfer::{
    KEY_IMPORT_PENDING_FILE, StagedExport, install_master_key, read_import_marker,
    remove_import_marker, stage_export, write_import_marker,
};
#[allow(unused_imports)]
pub(crate) use wrap::{WrapContext, purpose, unwrap_secret, wrap_secret};

#[cfg(test)]
mod tests;
