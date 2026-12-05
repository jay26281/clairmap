//! 项目密钥文件 `project.key` 与项目密钥集合（SEC-001；crypto.md 第 3、5 节，ADR-0019、ADR-0029）。
//!
//! 每个项目有两把相互独立的 256 位随机密钥：
//!
//! - **DEK**：由 MK 包裹（用途 `project-dek`，项目 ID 与 MK 的 key_id 入关联数据）。对象密钥、项目库密钥、索引密钥都由它经 HKDF 派生，
//!   DEK 轮换时这三把随之改变（SEC-010）。
//! - **项目 ID 密钥**：由 DEK 包裹（用途 `project-id-key`，项目 ID 与 DEK 的 key_id 入关联数据），专用于确定性 ID 的 HMAC。
//!   它独立于 DEK 生成，所以 DEK 轮换时只需重新包裹它，ID 保持不变；共享项目时随 DEK 一起分发。
//!
//! `project.key` 同时记录项目 ID、MK 的 key_id、DEK 的 key_id 与数据库引擎主版本（ADR-0029 第 4 条）。
//! 项目 ID 与 key_id 都在关联数据里，所以改文件里的这些字段、或把 `project.key` 挪到别的项目目录，都会被发现。

use std::fmt;
use std::fs;
use std::path::Path;

use clairmap_contracts::keystore::{
    CipherSuite, DatabaseEngine, DatabaseInfo, KEY_FILE_VERSION, PROJECT_KEY_FORMAT, ProjectKeyFile,
};

use super::derive::{
    KEY_ID_BYTES, Secret32, derive_subkey, is_key_id, key_id_bytes, key_id_of, label,
    random_secret, secret32_from_slice,
};
use super::error::KeyError;
use super::files::{Home, parse_key_json, publish_new_private_file, read_key_file};
use super::master::MasterKey;
use super::time::now_rfc3339_millis;
use super::wrap::{WrapContext, purpose, unwrap_secret, wrap_secret};
use crate::infra::ids;

/// 项目目录中项目密钥文件的文件名。
pub(crate) const PROJECT_KEY_FILE: &str = "project.key";

const PROJECT_KEY_WHAT: &str = "项目密钥文件";

/// 项目库引擎的主版本：SQLCipher 4（ADR-0029 第 4 条）。
const DATABASE_MAJOR: u32 = 4;

/// 一个项目的全部密钥。释放时清零；`Debug` 只输出项目 ID 与公开的密钥 ID。
pub(crate) struct ProjectKeys {
    project_id: String,
    dek: Secret32,
    dek_id: String,
    id_key: Secret32,
}

impl ProjectKeys {
    /// 项目 ID（UUIDv7）。
    // 暂无非测试调用方：目前只有测试读取。
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn project_id(&self) -> &str {
        &self.project_id
    }

    /// DEK 的密钥 ID（SHA-256(DEK) 前 16 位十六进制），写入对象头部的密钥 ID 字段（8 字节）。
    // 暂无非测试调用方：目前只有测试读取。
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn dek_id(&self) -> &str {
        &self.dek_id
    }

    /// 同 [`ProjectKeys::dek_id`]，但是对象头部里的 8 字节原始形态。
    pub(crate) fn dek_id_bytes(&self) -> [u8; KEY_ID_BYTES] {
        // dek_id 在构造时已经校验过形状，这里不会失败。
        key_id_bytes(&self.dek_id).unwrap_or([0; KEY_ID_BYTES])
    }

    /// 对象密钥 = HKDF(DEK, "clairmap/v1/object")。
    pub(crate) fn object_key(&self) -> Secret32 {
        derive_subkey(&self.dek, label::OBJECT)
    }

    /// 项目库密钥 = HKDF(DEK, "clairmap/v1/project-db")，作 SQLCipher 的 raw key。
    pub(crate) fn db_key(&self) -> Secret32 {
        derive_subkey(&self.dek, label::PROJECT_DB)
    }

    /// 索引密钥 = HKDF(DEK, "clairmap/v1/index")。
    // 暂无非测试调用方：索引密钥随检索切片接入。
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn index_key(&self) -> Secret32 {
        derive_subkey(&self.dek, label::INDEX)
    }

    /// 项目 ID 密钥本身（用于确定性 ID 的 HMAC）。
    pub(crate) fn id_key(&self) -> Secret32 {
        Secret32::new(*self.id_key)
    }

    /// DEK 的原始字节，只供测试检查它们不会出现在输出里。
    #[cfg(test)]
    pub(super) fn dek_for_tests(&self) -> &[u8; 32] {
        &self.dek
    }
}

impl fmt::Debug for ProjectKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProjectKeys")
            .field("project_id", &self.project_id)
            .field("dek_id", &self.dek_id)
            .finish_non_exhaustive()
    }
}

/// 包裹 DEK 的上下文：项目 ID 与包裹它的 MK 的 key_id。
fn dek_context<'a>(master: &'a MasterKey, project_id: &'a str) -> WrapContext<'a> {
    WrapContext {
        purpose: purpose::PROJECT_DEK,
        project_id,
        key_id: master.key_id(),
    }
}

/// 包裹项目 ID 密钥的上下文：项目 ID 与包裹它的 DEK 的 key_id。
fn id_key_context<'a>(project_id: &'a str, dek_id: &'a str) -> WrapContext<'a> {
    WrapContext {
        purpose: purpose::PROJECT_ID_KEY,
        project_id,
        key_id: dek_id,
    }
}

/// 创建项目密钥：生成互相独立的 DEK 与项目 ID 密钥，写入 `project_dir/project.key`（原子，不覆盖），返回内存中的密钥集合。
///
/// `project_dir` 不存在则创建。`project_id` 必须是 UUIDv7。`project.key` 已存在时返回 [`KeyError::AlreadyExists`]，文件原样保留。
pub(crate) fn create_project_keys(
    master: &MasterKey,
    project_dir: &Path,
    project_id: &str,
) -> Result<ProjectKeys, KeyError> {
    let path = project_dir.join(PROJECT_KEY_FILE);
    if !ids::is_uuid_v7(project_id) {
        return Err(KeyError::format(&path, "项目 ID 不是合法的 UUIDv7"));
    }
    fs::create_dir_all(project_dir).map_err(|error| KeyError::io(project_dir, error))?;
    if fs::symlink_metadata(&path).is_ok() {
        return Err(KeyError::already_exists(&path, PROJECT_KEY_WHAT));
    }

    let dek = random_secret()?;
    let id_key = random_secret()?;
    let dek_id = key_id_of(&dek);

    let file = ProjectKeyFile {
        format: PROJECT_KEY_FORMAT.to_string(),
        version: KEY_FILE_VERSION,
        project_id: project_id.to_string(),
        suite: CipherSuite::StdV1,
        master_key_id: master.key_id().to_string(),
        dek_id: dek_id.clone(),
        wrapped_dek: wrap_secret(
            master.secret(),
            &dek_context(master, project_id),
            dek.as_slice(),
        )?,
        wrapped_id_key: wrap_secret(
            &dek,
            &id_key_context(project_id, &dek_id),
            id_key.as_slice(),
        )?,
        database: DatabaseInfo {
            engine: DatabaseEngine::Sqlcipher,
            major: DATABASE_MAJOR,
        },
        created_at: now_rfc3339_millis(),
    };
    let mut bytes =
        serde_json::to_vec_pretty(&file).map_err(|_| KeyError::format(&path, "序列化失败"))?;
    bytes.push(b'\n');
    // 数据目录里的文件：尽力只授当前用户（DEK 与 ID 密钥已由主密钥包裹，见 files.rs 的 Home::DataDir）。
    publish_new_private_file(&path, &bytes, PROJECT_KEY_WHAT, Home::DataDir)?;

    Ok(ProjectKeys {
        project_id: project_id.to_string(),
        dek,
        dek_id,
        id_key,
    })
}

/// 打开项目密钥：读取 `project_dir/project.key`，核对项目与主密钥，解包 DEK 与项目 ID 密钥。
///
/// - 文件记录的项目 ID 与 `expected_project_id` 不一致：[`KeyError::ProjectMismatch`]（文件被挪到了别的项目目录）；
/// - 文件记录的主密钥 ID 与 `master` 不一致：[`KeyError::WrongMasterKey`]，提示该项目由另一个主密钥加密；
/// - 解包失败、或解出的 DEK 与记录的 `dek_id` 不符：统一的 [`KeyError::Integrity`]，不区分原因。
pub(crate) fn open_project_keys(
    master: &MasterKey,
    project_dir: &Path,
    expected_project_id: &str,
) -> Result<ProjectKeys, KeyError> {
    let path = project_dir.join(PROJECT_KEY_FILE);
    if !ids::is_uuid_v7(expected_project_id) {
        return Err(KeyError::format(&path, "项目 ID 不是合法的 UUIDv7"));
    }
    let bytes = read_key_file(
        &path,
        PROJECT_KEY_WHAT,
        "项目目录里没有 project.key：项目可能已被销毁，或目录不完整，请从备份恢复",
    )?;
    let file: ProjectKeyFile = parse_key_json(&path, &bytes, PROJECT_KEY_FORMAT)?;

    // parse_key_json 已拒绝其他版本与套件；这里再核对一次类型化的结果（纵深防御）。
    if file.version != KEY_FILE_VERSION {
        return Err(KeyError::unsupported(
            &path,
            "文件版本",
            file.version.to_string(),
        ));
    }
    if file.suite != CipherSuite::StdV1 {
        return Err(KeyError::unsupported(&path, "算法套件", "gm-v1"));
    }
    if file.database.major != DATABASE_MAJOR {
        return Err(KeyError::unsupported(
            &path,
            "数据库引擎主版本",
            file.database.major.to_string(),
        ));
    }
    if file.project_id != expected_project_id {
        return Err(KeyError::ProjectMismatch { path });
    }
    if !is_key_id(&file.master_key_id) || !is_key_id(&file.dek_id) {
        return Err(KeyError::format(
            &path,
            "master_key_id 或 dek_id 不是 16 位小写十六进制",
        ));
    }
    if file.master_key_id != master.key_id() {
        return Err(KeyError::WrongMasterKey {
            path,
            file_key_id: file.master_key_id,
            current_key_id: master.key_id().to_string(),
        });
    }

    let dek = unwrap_secret(
        master.secret(),
        &WrapContext {
            purpose: purpose::PROJECT_DEK,
            project_id: &file.project_id,
            key_id: &file.master_key_id,
        },
        &file.wrapped_dek,
    )
    .map_err(|error| error.at(&path))?;
    let dek = secret32_from_slice(&dek)
        .ok_or_else(|| KeyError::format(&path, "wrapped_dek 解开后不是 32 字节"))?;
    // 记录的 dek_id 不在 DEK 密文的认证范围内，但它是项目 ID 密钥的关联数据，也写进对象头部：必须与 DEK 对得上。
    if key_id_of(&dek) != file.dek_id {
        return Err(KeyError::integrity().at(&path));
    }

    let id_key = unwrap_secret(
        &dek,
        &id_key_context(&file.project_id, &file.dek_id),
        &file.wrapped_id_key,
    )
    .map_err(|error| error.at(&path))?;
    let id_key = secret32_from_slice(&id_key)
        .ok_or_else(|| KeyError::format(&path, "wrapped_id_key 解开后不是 32 字节"))?;

    Ok(ProjectKeys {
        project_id: file.project_id,
        dek,
        dek_id: file.dek_id,
        id_key,
    })
}
