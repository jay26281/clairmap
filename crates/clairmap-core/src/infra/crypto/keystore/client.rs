//! 设备身份与客户端记录 `client.json`（PLT-005、PLT-006、SEC-001；ADR-0010，crypto.md 第 3、5 节）。
//!
//! - 客户端 ID：UUIDv7，不采集任何硬件信息。
//! - 两对密钥，各由 32 字节系统随机数构造：Ed25519（签名：审计检查点、操作日志、投递内容）与 X25519（接收被封装的项目密钥）。
//! - `client.json` 放在数据目录：公钥、指纹明文，两个私钥拼成 64 字节（Ed25519 种子 ‖ X25519 私钥），由 MK 包裹
//!   （用途 `client-keys`、项目 ID 空串、密钥 ID 为 MK 的 key_id）。
//! - 指纹：签名公钥的 SHA-256（十六进制）。
//! - 文件权限：`client.json` 用私有文件创建（Windows 只授当前用户的 DACL，Unix 0600），虽然内容只有公钥与密文，
//!   这是纵深防御，也与同目录的其他密钥文件一致。创建方式是“先写同目录临时文件，再用硬链接原子发布”，绝不覆盖。
//!
//! 包裹密文只认证私钥本身，不认证 `client_id` 与 `created_at`；公钥与指纹则由读取时的交叉校验保护
//! （私钥必须能推出同一对公钥，指纹必须是签名公钥的 SHA-256）。

use std::fmt;
use std::fs;
use std::path::Path;

use base64::prelude::{BASE64_STANDARD, Engine as _};
use clairmap_contracts::keystore::{
    CLIENT_RECORD_FORMAT, CipherSuite, ClientRecord, KEY_FILE_VERSION,
};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use x25519_dalek::{PublicKey as AgreementPublicKey, StaticSecret};
use zeroize::Zeroizing;

use super::derive::{Secret32, random_secret, sha256_hex};
use super::error::KeyError;
use super::files::{Home, parse_key_json, publish_new_private_file, read_key_file};
use super::master::MasterKey;
use super::time::now_rfc3339_millis;
use super::wrap::{WrapContext, purpose, unwrap_secret, wrap_secret};
use crate::infra::ids;

/// 数据目录中客户端记录的文件名。
pub(crate) const CLIENT_RECORD_FILE: &str = "client.json";

const CLIENT_RECORD_WHAT: &str = "客户端记录";

/// 公钥与私钥种子的长度。
const KEY_BYTES: usize = 32;
/// 包裹的明文：Ed25519 种子 ‖ X25519 私钥。
const SEALED_PLAINTEXT_LEN: usize = 2 * KEY_BYTES;

/// 设备身份：客户端 ID、两对密钥与指纹。私钥在释放时清零；`Debug` 只输出客户端 ID 与指纹。
pub(crate) struct ClientIdentity {
    client_id: String,
    created_at: String,
    signing: SigningKey,
    agreement: StaticSecret,
    signing_public: [u8; KEY_BYTES],
    agreement_public: [u8; KEY_BYTES],
    fingerprint: String,
}

impl ClientIdentity {
    /// 客户端 ID（UUIDv7）。
    pub(crate) fn client_id(&self) -> &str {
        &self.client_id
    }

    /// 创建时间（RFC 3339，UTC）。
    pub(crate) fn created_at(&self) -> &str {
        &self.created_at
    }

    /// 设备指纹：签名公钥的 SHA-256（64 位小写十六进制）。
    pub(crate) fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    /// Ed25519 签名公钥。
    pub(crate) fn signing_public_key(&self) -> [u8; KEY_BYTES] {
        self.signing_public
    }

    /// X25519 协商公钥。
    pub(crate) fn agreement_public_key(&self) -> [u8; KEY_BYTES] {
        self.agreement_public
    }

    /// 用设备签名私钥对消息签名（Ed25519，确定性签名）。审计检查点经 `modules::audit::CheckpointSigner` 使用它
    /// （LOG-002）：调用方只拿到签名结果，私钥不出本模块。
    pub(crate) fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.signing.sign(message).to_bytes()
    }

    /// X25519 密钥协商，得到原始共享秘密。对方公钥是低阶点（共享秘密全零）时返回 `None`。
    ///
    /// 原始共享秘密不能直接当密钥用，调用方必须再经 HKDF 并绑定双方公钥（封装方案见同步 ADR，M2 之前确定）。
    // 暂无非测试调用方：设备密钥协商随同步切片接入。
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn agree(&self, peer_public: &[u8; KEY_BYTES]) -> Option<Secret32> {
        let shared = self
            .agreement
            .diffie_hellman(&AgreementPublicKey::from(*peer_public));
        if !shared.was_contributory() {
            return None;
        }
        Some(Secret32::new(shared.to_bytes()))
    }

    /// 两个私钥的原始字节（Ed25519 种子 ‖ X25519 私钥），只供测试检查它们不会出现在输出里。
    #[cfg(test)]
    pub(crate) fn private_key_bytes_for_tests(&self) -> Zeroizing<[u8; SEALED_PLAINTEXT_LEN]> {
        let mut out = Zeroizing::new([0u8; SEALED_PLAINTEXT_LEN]);
        out[..KEY_BYTES].copy_from_slice(&self.signing.to_bytes());
        out[KEY_BYTES..].copy_from_slice(&self.agreement.to_bytes());
        out
    }

    /// 测试：由给定的两个 32 字节私钥种子构造身份（固定向量测试用，如 RFC 8032 的测试密钥）。
    #[cfg(test)]
    pub(crate) fn from_seeds_for_tests(
        client_id: &str,
        signing_seed: &[u8; KEY_BYTES],
        agreement_secret: &[u8; KEY_BYTES],
    ) -> Self {
        let mut private = Zeroizing::new([0u8; SEALED_PLAINTEXT_LEN]);
        private[..KEY_BYTES].copy_from_slice(signing_seed);
        private[KEY_BYTES..].copy_from_slice(agreement_secret);
        Self::from_private(
            client_id.to_string(),
            "2026-12-01T00:00:00.000Z".to_string(),
            &private,
        )
    }

    /// 由 64 字节私钥材料构造身份（公钥由私钥推出）。
    fn from_private(
        client_id: String,
        created_at: String,
        private: &[u8; SEALED_PLAINTEXT_LEN],
    ) -> Self {
        let mut seed = Zeroizing::new([0u8; KEY_BYTES]);
        seed.copy_from_slice(&private[..KEY_BYTES]);
        let mut agreement_bytes = Zeroizing::new([0u8; KEY_BYTES]);
        agreement_bytes.copy_from_slice(&private[KEY_BYTES..]);

        let signing = SigningKey::from_bytes(&seed);
        let agreement = StaticSecret::from(*agreement_bytes);
        let signing_public = signing.verifying_key().to_bytes();
        let agreement_public = AgreementPublicKey::from(&agreement).to_bytes();
        let fingerprint = sha256_hex(&signing_public);
        Self {
            client_id,
            created_at,
            signing,
            agreement,
            signing_public,
            agreement_public,
            fingerprint,
        }
    }
}

impl fmt::Debug for ClientIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientIdentity")
            .field("client_id", &self.client_id)
            .field("fingerprint", &self.fingerprint)
            .finish_non_exhaustive()
    }
}

/// 用公钥验证 Ed25519 签名（严格模式：拒绝弱公钥与不规范的签名编码）。公钥不合法或签名不符都返回 `false`。
/// `log verify` 用它校验审计检查点（LOG-002）。
pub(crate) fn verify_signature(
    public_key: &[u8; KEY_BYTES],
    message: &[u8],
    signature: &[u8; 64],
) -> bool {
    let Ok(key) = VerifyingKey::from_bytes(public_key) else {
        return false;
    };
    key.verify_strict(message, &Signature::from_bytes(signature))
        .is_ok()
}

/// 包裹设备私钥时的上下文：不属于项目，项目 ID 为空串；密钥 ID 是包裹它的 MK 的 key_id。
fn client_keys_context(master: &MasterKey) -> WrapContext<'_> {
    WrapContext {
        purpose: purpose::CLIENT_KEYS,
        project_id: "",
        key_id: master.key_id(),
    }
}

/// 创建设备身份并写入 `data_dir/client.json`：生成客户端 ID 与两对密钥，私钥由 `master` 包裹。
///
/// `data_dir` 不存在则创建。`client.json` 已存在时返回 [`KeyError::AlreadyExists`]，文件原样保留。
pub(crate) fn create_client(
    data_dir: &Path,
    master: &MasterKey,
) -> Result<ClientIdentity, KeyError> {
    let path = data_dir.join(CLIENT_RECORD_FILE);
    fs::create_dir_all(data_dir).map_err(|error| KeyError::io(data_dir, error))?;
    if fs::symlink_metadata(&path).is_ok() {
        return Err(KeyError::already_exists(&path, CLIENT_RECORD_WHAT));
    }

    let client_id = ids::uuid_v7().map_err(|_| KeyError::Random)?;
    let mut private = Zeroizing::new([0u8; SEALED_PLAINTEXT_LEN]);
    private[..KEY_BYTES].copy_from_slice(&*random_secret()?);
    private[KEY_BYTES..].copy_from_slice(&*random_secret()?);
    let identity = ClientIdentity::from_private(client_id, now_rfc3339_millis(), &private);

    let record = ClientRecord {
        format: CLIENT_RECORD_FORMAT.to_string(),
        version: KEY_FILE_VERSION,
        client_id: identity.client_id.clone(),
        created_at: identity.created_at.clone(),
        suite: CipherSuite::StdV1,
        signing_public_key: BASE64_STANDARD.encode(identity.signing_public),
        agreement_public_key: BASE64_STANDARD.encode(identity.agreement_public),
        fingerprint: identity.fingerprint.clone(),
        sealed_private_keys: wrap_secret(master.secret(), &client_keys_context(master), &*private)?,
    };
    let mut bytes =
        serde_json::to_vec_pretty(&record).map_err(|_| KeyError::format(&path, "序列化失败"))?;
    bytes.push(b'\n');
    // 数据目录里的文件：尽力只授当前用户（设备私钥已由主密钥包裹，见 files.rs 的 Home::DataDir）。
    publish_new_private_file(&path, &bytes, CLIENT_RECORD_WHAT, Home::DataDir)?;
    Ok(identity)
}

/// 读取并校验 `data_dir/client.json`，用 `master` 解开设备私钥。
///
/// 逐项校验：格式、版本、套件；客户端 ID 是 UUIDv7；公钥是 32 字节；指纹是签名公钥的 SHA-256；
/// 包裹的私钥能解开且能推出同一对公钥。任何不一致都拒绝（被改过公钥或指纹、被换成别的客户端的记录、主密钥不对）。
pub(crate) fn load_client(data_dir: &Path, master: &MasterKey) -> Result<ClientIdentity, KeyError> {
    let path = data_dir.join(CLIENT_RECORD_FILE);
    let bytes = read_key_file(
        &path,
        CLIENT_RECORD_WHAT,
        "若这是已有数据的环境，请从备份恢复 client.json 与密钥目录；全新环境会在首次运行时自动初始化",
    )?;
    let record: ClientRecord = parse_key_json(&path, &bytes, CLIENT_RECORD_FORMAT)?;

    if !ids::is_uuid_v7(&record.client_id) {
        return Err(KeyError::format(&path, "client_id 不是合法的 UUIDv7"));
    }
    let signing_public = decode_public_key(&path, &record.signing_public_key)?;
    let agreement_public = decode_public_key(&path, &record.agreement_public_key)?;
    if record.fingerprint != sha256_hex(&signing_public) {
        return Err(KeyError::format(&path, "fingerprint 与签名公钥不一致"));
    }

    let private = unwrap_secret(
        master.secret(),
        &client_keys_context(master),
        &record.sealed_private_keys,
    )
    .map_err(|error| error.at(&path))?;
    let private: &[u8; SEALED_PLAINTEXT_LEN] = private
        .as_slice()
        .try_into()
        .map_err(|_| KeyError::format(&path, "sealed_private_keys 解开后长度不符"))?;
    let identity = ClientIdentity::from_private(record.client_id, record.created_at, private);

    // 私钥是经认证的，公钥字段不是：二者对不上说明记录被改过或是别的客户端的。
    if identity.signing_public != signing_public || identity.agreement_public != agreement_public {
        return Err(KeyError::integrity().at(&path));
    }
    Ok(identity)
}

/// base64 公钥 → 32 字节（公钥不是秘密，不需要清零）。
fn decode_public_key(path: &Path, encoded: &str) -> Result<[u8; KEY_BYTES], KeyError> {
    let decoded = BASE64_STANDARD
        .decode(encoded)
        .map_err(|_| KeyError::format(path, "公钥不是合法的 base64"))?;
    <[u8; KEY_BYTES]>::try_from(decoded.as_slice())
        .map_err(|_| KeyError::format(path, "公钥不是 32 字节"))
}
