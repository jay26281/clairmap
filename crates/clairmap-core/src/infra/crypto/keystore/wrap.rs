//! 信封包裹：用一把 32 字节的密钥加密另一段秘密（crypto.md 第 3 节，SEC-001）。
//!
//! - 算法：XChaCha20-Poly1305（`std-v1`），每次包裹取 24 字节随机 nonce（192 位 nonce 下随机取值的碰撞概率可以忽略）。
//! - 关联数据：`用途 ‖ 0x00 ‖ 项目 ID ‖ 0x00 ‖ 密钥 ID`（UTF-8）。它把密文绑定到用途、项目与包裹密钥，
//!   所以 DEK 的密文不能当作设备私钥的密文用，A 项目的 DEK 密文不能挪给 B 项目，被另一把密钥包裹的密文也不会被误接受。
//!   不属于任何项目的对象（设备私钥）项目 ID 用空串。
//! - 序列化：`base64( 0x01 格式版本 ‖ 0x01 套件 std-v1 ‖ 24 字节 nonce ‖ 密文 ‖ 16 字节标签 )`，标准字母表、带填充。
//! - 解包失败（密钥不对、用途或上下文不符、被篡改、被截断、不是合法的 base64、版本或套件字节不符）
//!   一律返回同一个 [`KeyError::Integrity`]，不区分原因、不带任何部分内容：区分原因会给攻击者多一个判定口。

use base64::prelude::{BASE64_STANDARD, Engine as _};
use chacha20poly1305::aead::{Aead, Payload};
use chacha20poly1305::{Key, KeyInit, XChaCha20Poly1305, XNonce};
use zeroize::{Zeroize, Zeroizing};

use super::derive::KEY_LEN;
use super::error::KeyError;

/// 包裹用途：写进关联数据，防止密文被挪作他用。
pub(crate) mod purpose {
    /// 设备私钥（Ed25519 种子 ‖ X25519 私钥），由 MK 包裹。
    pub(crate) const CLIENT_KEYS: &str = "client-keys";
    /// 项目密钥 DEK，由 MK 包裹。
    pub(crate) const PROJECT_DEK: &str = "project-dek";
    /// 项目 ID 密钥，由 DEK 包裹。
    pub(crate) const PROJECT_ID_KEY: &str = "project-id-key";
}

/// 包裹密文的格式版本。
const FORMAT_VERSION: u8 = 1;
/// 套件 ID：`std-v1`。
const SUITE_STD_V1: u8 = 1;
/// XChaCha20 的 nonce 长度。
const NONCE_LEN: usize = 24;
/// Poly1305 标签长度。
const TAG_LEN: usize = 16;
/// 头部（格式版本、套件）长度。
const HEADER_LEN: usize = 2;

/// 包裹与解包要绑定的上下文，即关联数据的三个组成部分。三个值都不含 0x00 字节。
#[derive(Debug, Clone, Copy)]
pub(crate) struct WrapContext<'a> {
    /// 用途，取 [`purpose`] 里的常量。
    pub(crate) purpose: &'a str,
    /// 项目 ID；不属于项目的对象用空串。
    pub(crate) project_id: &'a str,
    /// 包裹密钥的 ID（MK 或 DEK 的 SHA-256 前 16 位十六进制）。
    pub(crate) key_id: &'a str,
}

impl WrapContext<'_> {
    /// 关联数据。不是秘密。
    fn associated_data(&self) -> Vec<u8> {
        debug_assert!(
            [self.purpose, self.project_id, self.key_id]
                .iter()
                .all(|part| !part.as_bytes().contains(&0)),
            "关联数据的组成部分不得含 0x00，否则边界会有歧义"
        );
        let mut aad =
            Vec::with_capacity(self.purpose.len() + self.project_id.len() + self.key_id.len() + 2);
        aad.extend_from_slice(self.purpose.as_bytes());
        aad.push(0);
        aad.extend_from_slice(self.project_id.as_bytes());
        aad.push(0);
        aad.extend_from_slice(self.key_id.as_bytes());
        aad
    }
}

/// 构造 AEAD 实例。临时的密钥副本用完即清零（实例自身在释放时也会清零它持有的那份）。
fn cipher_for(key: &[u8; KEY_LEN]) -> XChaCha20Poly1305 {
    let mut copy = Key::default();
    copy.copy_from_slice(key);
    let cipher = XChaCha20Poly1305::new(&copy);
    copy.as_mut_slice().zeroize();
    cipher
}

/// 用 `key` 包裹 `plaintext`，返回 base64 文本（密文不是秘密，可以写进文件）。
pub(crate) fn wrap_secret(
    key: &[u8; KEY_LEN],
    context: &WrapContext<'_>,
    plaintext: &[u8],
) -> Result<String, KeyError> {
    let mut nonce = [0u8; NONCE_LEN];
    getrandom::fill(&mut nonce).map_err(|_| KeyError::Random)?;
    wrap_with_nonce(key, context, plaintext, nonce)
}

/// 指定 nonce 的包裹。生产代码只经 [`wrap_secret`] 调用（nonce 必须是新鲜随机数）；
/// 单独拆出来是为了让测试能用固定 nonce 验证格式与关联数据的布局。
fn wrap_with_nonce(
    key: &[u8; KEY_LEN],
    context: &WrapContext<'_>,
    plaintext: &[u8],
    nonce: [u8; NONCE_LEN],
) -> Result<String, KeyError> {
    let aad = context.associated_data();
    let sealed = cipher_for(key)
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: plaintext,
                aad: &aad,
            },
        )
        // 只有明文或关联数据超出 AEAD 的长度上限才会失败；这里的输入都是几十字节。
        .map_err(|_| KeyError::integrity())?;
    let mut blob = Vec::with_capacity(HEADER_LEN + NONCE_LEN + sealed.len());
    blob.push(FORMAT_VERSION);
    blob.push(SUITE_STD_V1);
    blob.extend_from_slice(&nonce);
    blob.extend_from_slice(&sealed);
    Ok(BASE64_STANDARD.encode(blob))
}

/// 解包。任何失败都返回同一个 [`KeyError::Integrity`]（无出处，由调用方用 [`KeyError::at`] 补上文件）。
pub(crate) fn unwrap_secret(
    key: &[u8; KEY_LEN],
    context: &WrapContext<'_>,
    encoded: &str,
) -> Result<Zeroizing<Vec<u8>>, KeyError> {
    let blob = BASE64_STANDARD
        .decode(encoded)
        .map_err(|_| KeyError::integrity())?;
    if blob.len() < HEADER_LEN + NONCE_LEN + TAG_LEN
        || blob[0] != FORMAT_VERSION
        || blob[1] != SUITE_STD_V1
    {
        return Err(KeyError::integrity());
    }
    let nonce: [u8; NONCE_LEN] = blob[HEADER_LEN..HEADER_LEN + NONCE_LEN]
        .try_into()
        .map_err(|_| KeyError::integrity())?;
    let aad = context.associated_data();
    cipher_for(key)
        .decrypt(
            &XNonce::from(nonce),
            Payload {
                msg: &blob[HEADER_LEN + NONCE_LEN..],
                aad: &aad,
            },
        )
        .map(Zeroizing::new)
        .map_err(|_| KeyError::integrity())
}

#[cfg(test)]
pub(super) fn wrap_with_nonce_for_tests(
    key: &[u8; KEY_LEN],
    context: &WrapContext<'_>,
    plaintext: &[u8],
    nonce: [u8; NONCE_LEN],
) -> Result<String, KeyError> {
    wrap_with_nonce(key, context, plaintext, nonce)
}
