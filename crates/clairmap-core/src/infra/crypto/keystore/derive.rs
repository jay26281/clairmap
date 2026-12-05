//! 子密钥派生与密钥 ID（crypto.md 第 3 节，SEC-001）。
//!
//! - 派生：HKDF-SHA256（RFC 5869）。`ikm` 是父密钥（MK 或 DEK，32 字节随机，已是均匀的密钥材料）；
//!   盐为空，即 RFC 5869 规定的 HashLen 个全零字节；`info` 是下面的用途标签；输出 32 字节。
//!   不同用途的标签互不为前缀，派生结果相互独立；标签带 `v1`，以后换派生方案时改版本。
//! - 密钥 ID：SHA-256(密钥) 的前 8 字节，写成 16 个小写十六进制字符。它是公开的标识，不是秘密
//!   （从 64 位哈希前缀无法反推 256 位随机密钥）；对象头部的密钥 ID（ADR-0025，8 字节）就是 DEK 的这个值。

use std::fmt;
use std::ops::Deref;

use hkdf::Hkdf;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::error::KeyError;

/// 密钥与密钥 ID 的长度。
pub(crate) const KEY_LEN: usize = 32;

/// 32 字节秘密值（MK 以外的 DEK、派生子密钥、项目 ID 密钥等）：离开作用域时清零；`Debug` 不输出内容；不实现 `Clone`。
///
/// 不直接用 `Zeroizing<[u8; 32]>`：它的 `Debug` 会输出全部字节，一次无心的 `{:?}` 就会把密钥写进日志（SEC-006、LOG-004）。
/// 通过 `Deref` 读取字节，比较用不提前退出的方式。
pub(crate) struct Secret32(Zeroizing<[u8; KEY_LEN]>);

impl Secret32 {
    /// 接管 32 字节。调用方栈上的原数组不受本类型管理，用完应自行清零。
    pub(crate) fn new(bytes: [u8; KEY_LEN]) -> Self {
        Self(Zeroizing::new(bytes))
    }

    /// 把恰好 32 字节的切片复制进来；长度不符返回 `None`。
    pub(crate) fn from_slice(bytes: &[u8]) -> Option<Self> {
        let array: &[u8; KEY_LEN] = bytes.try_into().ok()?;
        Some(Self::new(*array))
    }
}

impl Deref for Secret32 {
    type Target = [u8; KEY_LEN];

    fn deref(&self) -> &[u8; KEY_LEN] {
        &self.0
    }
}

impl PartialEq for Secret32 {
    fn eq(&self, other: &Self) -> bool {
        self.0
            .iter()
            .zip(other.0.iter())
            .fold(0u8, |difference, (a, b)| difference | (a ^ b))
            == 0
    }
}

impl Eq for Secret32 {}

impl fmt::Debug for Secret32 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret32(<redacted>)")
    }
}
/// 密钥 ID 的字节数与十六进制字符数。
pub(crate) const KEY_ID_BYTES: usize = 8;
pub(crate) const KEY_ID_HEX_LEN: usize = KEY_ID_BYTES * 2;

/// HKDF 用途标签（`info`）。
pub(crate) mod label {
    /// 全局库密钥，由 MK 派生。
    pub(crate) const GLOBAL_DB: &str = "clairmap/v1/global-db";
    /// 对象密钥，由 DEK 派生。
    pub(crate) const OBJECT: &str = "clairmap/v1/object";
    /// 项目库密钥（SQLCipher raw key），由 DEK 派生。
    pub(crate) const PROJECT_DB: &str = "clairmap/v1/project-db";
    /// 索引密钥，由 DEK 派生。
    // 暂无非测试调用方：索引密钥随检索切片接入。
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) const INDEX: &str = "clairmap/v1/index";
}

/// 取 32 字节系统随机数作为新的秘密值（MK、DEK、项目 ID 密钥、设备私钥种子）。取不到就失败，不降级到别的来源。
pub(crate) fn random_secret() -> Result<Secret32, KeyError> {
    let mut bytes = Zeroizing::new([0u8; KEY_LEN]);
    getrandom::fill(&mut *bytes).map_err(|_| KeyError::Random)?;
    Ok(Secret32::new(*bytes))
}

/// 把恰好 32 字节的切片复制进 [`Secret32`]；长度不符返回 `None`。
pub(crate) fn secret32_from_slice(bytes: &[u8]) -> Option<Secret32> {
    Secret32::from_slice(bytes)
}

/// 由父密钥派生 32 字节子密钥：HKDF-SHA256，空盐，`info` = 用途标签。
pub(crate) fn derive_subkey(parent: &[u8; KEY_LEN], info: &str) -> Secret32 {
    hkdf_sha256(parent, info.as_bytes())
}

/// HKDF-SHA256 的一次提取与展开，输出 32 字节（= 一个哈希块，RFC 5869 的 T(1)）。
pub(super) fn hkdf_sha256(ikm: &[u8], info: &[u8]) -> Secret32 {
    let hkdf = Hkdf::<Sha256>::new(None, ikm);
    let mut okm = Zeroizing::new([0u8; KEY_LEN]);
    // 32 字节远小于 HKDF-SHA256 的上限（255 × 32），展开不会失败。
    hkdf.expand(info, &mut *okm)
        .expect("HKDF-SHA256 输出 32 字节不会超过长度上限");
    Secret32::new(*okm)
}

/// SHA-256 的小写十六进制（64 个字符）。
pub(crate) fn sha256_hex(data: &[u8]) -> String {
    hex_encode(&Sha256::digest(data))
}

/// 密钥 ID：SHA-256(密钥) 前 8 字节的小写十六进制（16 个字符）。
pub(crate) fn key_id_of(key: &[u8; KEY_LEN]) -> String {
    hex_encode(&Sha256::digest(key)[..KEY_ID_BYTES])
}

/// 密钥 ID 文本转回 8 字节（对象头部的密钥 ID）。不是 16 位小写十六进制则返回 `None`。
pub(crate) fn key_id_bytes(id: &str) -> Option<[u8; KEY_ID_BYTES]> {
    if !is_key_id(id) {
        return None;
    }
    let digits = id.as_bytes();
    let mut out = [0u8; KEY_ID_BYTES];
    for (index, byte) in out.iter_mut().enumerate() {
        *byte = (hex_value(digits[2 * index])? << 4) | hex_value(digits[2 * index + 1])?;
    }
    Some(out)
}

/// 文本是否是密钥 ID 的形状：恰好 16 个小写十六进制字符。
pub(crate) fn is_key_id(text: &str) -> bool {
    text.len() == KEY_ID_HEX_LEN && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn hex_value(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        _ => None,
    }
}

/// 小写十六进制编码。
pub(crate) fn hex_encode(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    out
}
