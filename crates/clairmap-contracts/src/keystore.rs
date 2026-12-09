//! 密钥文件、客户端记录与项目密钥文件（SEC-001、SEC-002、PLT-006，见 docs/specs/crypto.md 第 3–5 节）。

use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::audit::Via;

/// 密钥文件、客户端记录与项目密钥文件的格式版本。
pub const KEY_FILE_VERSION: u32 = 1;

/// `master.key` 的 `format` 字段取值。
pub const KEY_FILE_FORMAT: &str = "clairmap-key-file";

/// `project.key` 的 `format` 字段取值。
pub const PROJECT_KEY_FORMAT: &str = "clairmap-project-key";

/// `client.json` 的 `format` 字段取值。
pub const CLIENT_RECORD_FORMAT: &str = "clairmap-client-record";

/// 密钥目录中的主密钥文件 `master.key`。`Debug` 输出会遮挡主密钥。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeyFile {
    /// 固定为 `clairmap-key-file`。
    pub format: String,
    /// 文件格式版本。
    pub version: u32,
    /// 主密钥标识：SHA-256(MK) 的前 16 位十六进制。
    pub key_id: String,
    /// 算法套件。
    pub suite: CipherSuite,
    /// 保护方式（SEC-003）。
    pub protection: Protection,
    /// 创建时间（RFC 3339，UTC）。
    pub created_at: String,
    /// `protection = none` 时为 base64 编码的 32 字节主密钥；启用保护后为被包裹的密文。
    pub master_key: String,
}

impl fmt::Debug for KeyFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeyFile")
            .field("format", &self.format)
            .field("version", &self.version)
            .field("key_id", &self.key_id)
            .field("suite", &self.suite)
            .field("protection", &self.protection)
            .field("created_at", &self.created_at)
            .field("master_key", &"<redacted>")
            .finish()
    }
}

/// 主密钥的保护方式。v1 只用 `none`（D3），其余为预留的增强方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Protection {
    /// 不额外保护，靠密钥目录的文件权限与位置隔离。
    #[serde(rename = "none")]
    Plain,
    /// Windows DPAPI。
    Dpapi,
    /// 主口令。
    Passphrase,
    /// TPM。
    Tpm,
}

/// 算法套件（SEC-009）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum CipherSuite {
    /// XChaCha20-Poly1305、SHA-256、HMAC-SHA256、HKDF-SHA256、Ed25519、X25519。
    #[serde(rename = "std-v1")]
    StdV1,
    /// SM4-GCM、SM3、SM2（预留，M4 实现）。
    #[serde(rename = "gm-v1")]
    GmV1,
}

/// 数据目录中的客户端记录 `client.json`（PLT-006、D10）。被包裹的设备私钥在 `Debug` 输出中被遮挡。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClientRecord {
    /// 固定为 `clairmap-client-record`。
    pub format: String,
    /// 文件格式版本（SEC-009：所有格式带版本与套件）。
    pub version: u32,
    /// 客户端 ID（UUIDv7）。
    pub client_id: String,
    /// 创建时间（RFC 3339，UTC）。
    pub created_at: String,
    /// 算法套件。
    pub suite: CipherSuite,
    /// Ed25519 签名公钥（base64）。
    pub signing_public_key: String,
    /// X25519 密钥协商公钥（base64）。
    pub agreement_public_key: String,
    /// 设备指纹：签名公钥的 SHA-256（十六进制）。
    pub fingerprint: String,
    /// 由主密钥包裹的设备私钥（base64 密文）。
    pub sealed_private_keys: String,
}

impl fmt::Debug for ClientRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientRecord")
            .field("format", &self.format)
            .field("version", &self.version)
            .field("client_id", &self.client_id)
            .field("created_at", &self.created_at)
            .field("suite", &self.suite)
            .field("signing_public_key", &self.signing_public_key)
            .field("agreement_public_key", &self.agreement_public_key)
            .field("fingerprint", &self.fingerprint)
            .field("sealed_private_keys", &"<redacted>")
            .finish()
    }
}

/// 项目目录中的项目密钥文件 `project.key`（SEC-001，crypto.md 第 3、5 节）。
///
/// 内含被主密钥包裹的项目密钥 DEK，以及被 DEK 包裹的项目 ID 密钥。包裹后的密文在 `Debug` 输出中被遮挡。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProjectKeyFile {
    /// 固定为 `clairmap-project-key`。
    pub format: String,
    /// 文件格式版本。
    pub version: u32,
    /// 项目 ID（UUIDv7），同时是包裹密文的关联数据之一，防止 `project.key` 被挪到别的项目目录。
    pub project_id: String,
    /// 算法套件。
    pub suite: CipherSuite,
    /// 包裹 DEK 的那把主密钥的标识（SHA-256(MK) 的前 16 位十六进制）。
    pub master_key_id: String,
    /// DEK 标识：SHA-256(DEK) 的前 16 位十六进制，同时写入对象头部的密钥 ID（8 字节）。
    pub dek_id: String,
    /// 被主密钥包裹的 DEK（base64；用途 `project-dek`）。
    pub wrapped_dek: String,
    /// 被 DEK 包裹的项目 ID 密钥（base64；用途 `project-id-key`）。
    pub wrapped_id_key: String,
    /// 项目库的引擎与主版本（ADR-0029 第 4 条）。
    pub database: DatabaseInfo,
    /// 创建时间（RFC 3339，UTC）。
    pub created_at: String,
}

impl fmt::Debug for ProjectKeyFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProjectKeyFile")
            .field("format", &self.format)
            .field("version", &self.version)
            .field("project_id", &self.project_id)
            .field("suite", &self.suite)
            .field("master_key_id", &self.master_key_id)
            .field("dek_id", &self.dek_id)
            .field("wrapped_dek", &"<redacted>")
            .field("wrapped_id_key", &"<redacted>")
            .field("database", &self.database)
            .field("created_at", &self.created_at)
            .finish()
    }
}

/// `key-import.pending` 的格式版本。
pub const KEY_IMPORT_PENDING_VERSION: u32 = 1;

/// 密钥目录中的主密钥导入待补记标记 `key-import.pending`（SEC-014，ADR-0033 第 5 节第 5 条）。
///
/// `key import` 先写它、后发布 `master.key`；导入的 `key_import` 审计事件记进全局链之后删除。
/// 数据目录里还没有可用的全局库时它一直留着，由此后第一个非只读命令补记。不含任何秘密。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeyImportPending {
    /// 格式版本。
    pub version: u32,
    /// 导入的主密钥的标识（SHA-256(MK) 的前 16 位十六进制）。
    pub key_id: String,
    /// 导入时间（RFC 3339，UTC，毫秒）；补记的事件带上它，也用它判断同一次导入是否已经记过。
    pub imported_at: String,
    /// 执行导入的入口（`cli`、`mcp`、`gui` 等）：延后补记的 `key_import` 事件以它作事件的入口（LOG-001），
    /// `log query --via` 才查得到经 MCP 或 GUI 做的导入。较早写下的标记没有这个字段，补记时取补记它的命令的入口。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<Via>,
}

/// 项目库的引擎与主版本，记入 `project.key`，使以后更换引擎或升级主版本时能识别旧项目（SEC-009）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DatabaseInfo {
    /// 数据库引擎。
    pub engine: DatabaseEngine,
    /// 引擎的主版本（SQLCipher 4 为 `4`）。
    pub major: u32,
}

/// 项目库引擎。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum DatabaseEngine {
    /// SQLCipher（社区版，raw key；ADR-0029）。
    #[serde(rename = "sqlcipher")]
    Sqlcipher,
}

/// 本文件登记的契约（ARC-006）。新增对外类型时在这里加一行，再运行 `cargo xtask schema`。
pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::contract;
    vec![
        contract::<KeyImportPending>("keystore.key-import-pending", KEY_IMPORT_PENDING_VERSION),
        contract::<ClientRecord>("keystore.client-record", KEY_FILE_VERSION),
        contract::<KeyFile>("keystore.key-file", KEY_FILE_VERSION),
        contract::<ProjectKeyFile>("keystore.project-key", KEY_FILE_VERSION),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    // REQ: LOG-004
    #[test]
    fn key_file_debug_redacts_master_key() {
        let file = KeyFile {
            format: "clairmap-key-file".into(),
            version: KEY_FILE_VERSION,
            key_id: "0123456789abcdef".into(),
            suite: CipherSuite::StdV1,
            protection: Protection::Plain,
            created_at: "2026-11-28T00:00:00.000Z".into(),
            master_key: "c2VjcmV0LWtleS1tYXRlcmlhbA==".into(),
        };
        let text = format!("{file:?}");
        assert!(!text.contains("c2VjcmV0"));
        assert!(text.contains("<redacted>"));
    }

    #[test]
    fn sec_001_project_key_file_debug_redacts_wrapped_keys() {
        let file = ProjectKeyFile {
            format: PROJECT_KEY_FORMAT.into(),
            version: KEY_FILE_VERSION,
            project_id: "01900000-0000-7000-8000-000000000000".into(),
            suite: CipherSuite::StdV1,
            master_key_id: "0123456789abcdef".into(),
            dek_id: "fedcba9876543210".into(),
            wrapped_dek: "AQHd3JhdmVkLWRlay1jaXBoZXJ0ZXh0".into(),
            wrapped_id_key: "AQFpZC1rZXktY2lwaGVydGV4dC1ibG9i".into(),
            database: DatabaseInfo {
                engine: DatabaseEngine::Sqlcipher,
                major: 4,
            },
            created_at: "2026-11-29T00:00:00.000Z".into(),
        };
        let text = format!("{file:?}");
        assert!(!text.contains("AQHd3Jh") && !text.contains("AQFpZC1"));
        assert_eq!(text.matches("<redacted>").count(), 2);
        assert!(text.contains("fedcba9876543210"), "dek_id 不是秘密");
        let json = serde_json::to_value(&file).expect("序列化");
        assert_eq!(json["database"]["engine"], "sqlcipher");
        assert_eq!(json["database"]["major"], 4);
        assert_eq!(json["suite"], "std-v1");
    }

    #[test]
    fn sec_001_project_key_file_rejects_unknown_fields() {
        let json = serde_json::json!({
            "format": PROJECT_KEY_FORMAT,
            "version": 1,
            "project_id": "01900000-0000-7000-8000-000000000000",
            "suite": "std-v1",
            "master_key_id": "0123456789abcdef",
            "dek_id": "fedcba9876543210",
            "wrapped_dek": "AQE=",
            "wrapped_id_key": "AQE=",
            "database": { "engine": "sqlcipher", "major": 4 },
            "created_at": "2026-11-29T00:00:00.000Z",
            "extra": true,
        });
        assert!(serde_json::from_value::<ProjectKeyFile>(json).is_err());
    }

    #[test]
    fn plt_006_client_record_debug_redacts_sealed_keys_and_rejects_unknown_fields() {
        let record = ClientRecord {
            format: CLIENT_RECORD_FORMAT.into(),
            version: KEY_FILE_VERSION,
            client_id: "01900000-0000-7000-8000-000000000000".into(),
            created_at: "2026-11-29T00:00:00.000Z".into(),
            suite: CipherSuite::StdV1,
            signing_public_key: "c2lnbmluZy1wdWJsaWM=".into(),
            agreement_public_key: "YWdyZWVtZW50LXB1YmxpYw==".into(),
            fingerprint: "00".repeat(32),
            sealed_private_keys: "AQFzZWFsZWQtcHJpdmF0ZS1rZXlz".into(),
        };
        let text = format!("{record:?}");
        assert!(!text.contains("AQFzZWFs"), "{text}");
        assert!(text.contains("<redacted>"));
        assert!(text.contains("c2lnbmluZy1wdWJsaWM="), "公钥不是秘密");
        let mut json = serde_json::to_value(&record).expect("序列化");
        assert_eq!(json["format"], "clairmap-client-record");
        assert_eq!(json["version"], 1);
        json["extra"] = serde_json::json!(true);
        assert!(serde_json::from_value::<ClientRecord>(json).is_err());
    }

    // REQ: SEC-002
    #[test]
    fn protection_and_suite_use_documented_names() {
        assert_eq!(
            serde_json::to_value(Protection::Plain).expect("序列化"),
            "none"
        );
        assert_eq!(
            serde_json::to_value(CipherSuite::StdV1).expect("序列化"),
            "std-v1"
        );
    }
}
