//! 整体加密的 OOXML 的密码学部分（[MS-OFFCRYPTO] 2.3.4.5–2.3.4.15，ECMA-376 第 2 部分）：读 `EncryptionInfo`、
//! 由口令派生密钥并核对校验值、在原地解开 `EncryptedPackage`、核对 Agile 加密的 dataIntegrity（HMAC）。
//!
//! - 只解密、不加密（测试里的加密在 `tests.rs`）；只用 RustCrypto 的成熟实现：AES 分组（`aes`）、CBC 模式（`cbc`）、
//!   SHA-1 / SHA-2（`sha1`、`sha2`）、HMAC（`hmac`）。Standard 加密用的 AES-ECB 没有单独的模式 crate：ECB 就是对每个
//!   16 字节分组各做一次 AES 分组解密，这里直接用 `aes` 的分组接口，没有别的构造。
//! - 这是读懂用户自己的文件格式，不是产品对数据的保护（ADR-0036 D63 第 7 点；红线 4 与 SEC-004 管的是后者）；这些 crate
//!   只能在 `kinds/container/` 下引用（`cargo xtask arch`）。
//! - 秘密（口令的 UTF-16LE 字节、迭代哈希、派生出的密钥、解出的包密钥与 HMAC 密钥）都放在 [`Zeroizing`] 里，用后清零；
//!   持有它们的类型不实现 `Debug`。错误只有类别，不带任何字节（红线 1）。
//! - 输入是不可信的：长度、个数、迭代次数先核对再用；不 panic、不按声明无界分配。

use aes::cipher::consts::U16;
use aes::cipher::{
    Array, BlockCipherDecrypt, BlockModeDecrypt, KeyInit, KeyIvInit, block_padding::NoPadding,
};
use base64::Engine as _;
use hmac::{Hmac, Mac};
use quick_xml::events::{BytesStart, Event};
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha384, Sha512};
use zeroize::{Zeroize, Zeroizing};

use crate::kinds::container::office;

/// Agile 加密的数据段长度：`EncryptedPackage` 的密文每 4096 字节一段，各段的 IV 由段号派生。
pub(crate) const SEGMENT: usize = 4096;
/// Agile 加密的口令迭代次数上限：[MS-OFFCRYPTO] 2.3.4.10 规定 `spinCount` 不超过 10,000,000。超出按畸形处理，
/// 避免一份文件让每个候选口令都算上很久。
pub(crate) const SPIN_COUNT_MAX: u32 = 10_000_000;
/// Standard 加密的口令迭代次数（固定值，2.3.4.7）。
const STANDARD_SPIN_COUNT: u32 = 50_000;
/// AES 的分组长度。
const BLOCK: usize = 16;
/// 盐的长度上限（规范是 1 到 65,536 字节）。
const SALT_MAX: usize = 65_536;
/// 加密字段（校验值、包密钥、HMAC 的密钥与值）的长度上限：都只有几十字节，上限防止畸形 XML 撑大内存。
const FIELD_MAX: usize = 1_024;

/// 各用途的 blockKey（2.3.4.11、2.3.4.14）。
const BLOCK_VERIFIER_INPUT: [u8; 8] = [0xfe, 0xa7, 0xd2, 0x76, 0x3b, 0x4b, 0x9e, 0x79];
const BLOCK_VERIFIER_VALUE: [u8; 8] = [0xd7, 0xaa, 0x0f, 0x6d, 0x30, 0x61, 0x34, 0x4e];
const BLOCK_KEY_VALUE: [u8; 8] = [0x14, 0x6e, 0x0b, 0xe7, 0xab, 0xac, 0xd0, 0xd6];
const BLOCK_HMAC_KEY: [u8; 8] = [0x5f, 0xb2, 0xad, 0x01, 0x0c, 0xb9, 0xe1, 0xf6];
const BLOCK_HMAC_VALUE: [u8; 8] = [0xa0, 0x67, 0x7f, 0x02, 0xb2, 0x2c, 0x84, 0x33];
/// 口令型密钥加密器的 URI（证书型的不处理）。
const PASSWORD_URI: &str = "http://schemas.microsoft.com/office/2006/keyEncryptor/password";

/// `EncryptionInfo` 读不懂的原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InfoError {
    /// 格式合法，但本版不解：Extensible 加密、RC4 CryptoAPI、非 AES 的算法、非 CBC 的链接方式、只有证书型的密钥加密器等。
    Unsupported,
    /// 截断、字段缺失或取值不合规范（含未知的版本号）。
    Malformed,
}

/// 解密 `EncryptedPackage` 失败的原因（口令已经核对通过）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PackageError {
    /// 流比 8 字节的长度字段还短，或声明的明文长度超过密文。
    Truncated,
}

/// Agile 加密的数据完整性（dataIntegrity，2.3.4.14）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Integrity {
    /// HMAC 对得上。
    Verified,
    /// HMAC 对不上：密文被改过或损坏（明文照常交给解析器，调用方标 `partial_failure`）。
    Mismatch,
    /// 没有可核对的 HMAC（Standard 加密没有这一项；Agile 的 `dataIntegrity` 缺失或解不出来）。
    Absent,
}

impl Integrity {
    /// `office.encryption.integrity` 元数据的取值。
    pub(crate) fn name(self) -> &'static str {
        match self {
            Integrity::Verified => "verified",
            Integrity::Mismatch => "mismatch",
            Integrity::Absent => "absent",
        }
    }
}

/// 解开的包：明文在调用方缓冲区的 `[8, 8 + len)`（原地解密，前 8 字节是长度字段）。
pub(crate) struct Package {
    pub(crate) len: usize,
    pub(crate) integrity: Integrity,
}

/// 由口令解出的包密钥（Agile 的 `encryptedKeyValue` 解出的随机密钥，或 Standard 由口令直接派生的密钥）。
/// 不实现 `Debug`；释放时清零。
pub(crate) struct Secret(Zeroizing<Vec<u8>>);

/// 哈希算法（Agile 的 `hashAlgorithm`；Standard 固定 SHA-1）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hash {
    Sha1,
    Sha256,
    Sha384,
    Sha512,
}

impl Hash {
    /// `SHA1` / `SHA-1` / `SHA256` / `SHA384` / `SHA512`（大小写与连字符不敏感）；其余（MD5、RIPEMD 等）不支持。
    fn from_name(name: &str) -> Option<Self> {
        let normalized: String = name
            .chars()
            .filter(|ch| *ch != '-')
            .map(|ch| ch.to_ascii_uppercase())
            .collect();
        match normalized.as_str() {
            "SHA1" => Some(Hash::Sha1),
            "SHA256" => Some(Hash::Sha256),
            "SHA384" => Some(Hash::Sha384),
            "SHA512" => Some(Hash::Sha512),
            _ => None,
        }
    }

    fn size(self) -> usize {
        match self {
            Hash::Sha1 => 20,
            Hash::Sha256 => 32,
            Hash::Sha384 => 48,
            Hash::Sha512 => 64,
        }
    }

    /// 各段依次哈希。
    fn digest(self, parts: &[&[u8]]) -> Zeroizing<Vec<u8>> {
        match self {
            Hash::Sha1 => digest_parts::<Sha1>(parts),
            Hash::Sha256 => digest_parts::<Sha256>(parts),
            Hash::Sha384 => digest_parts::<Sha384>(parts),
            Hash::Sha512 => digest_parts::<Sha512>(parts),
        }
    }

    /// 口令迭代（2.3.4.7 与 2.3.4.11 相同）：`H0 = H(salt + 口令)`，`Hn = H(LE32(n - 1) + Hn-1)`，共 `count` 次。
    fn spin(self, salt: &[u8], password: &[u8], count: u32) -> Zeroizing<Vec<u8>> {
        match self {
            Hash::Sha1 => spin_with::<Sha1>(salt, password, count),
            Hash::Sha256 => spin_with::<Sha256>(salt, password, count),
            Hash::Sha384 => spin_with::<Sha384>(salt, password, count),
            Hash::Sha512 => spin_with::<Sha512>(salt, password, count),
        }
    }
}

fn digest_parts<D: Digest>(parts: &[&[u8]]) -> Zeroizing<Vec<u8>> {
    let mut hasher = D::new();
    for part in parts {
        hasher.update(part);
    }
    let mut output = hasher.finalize();
    let bytes = Zeroizing::new(output.to_vec());
    output.as_mut_slice().zeroize();
    bytes
}

fn spin_with<D: Digest>(salt: &[u8], password: &[u8], count: u32) -> Zeroizing<Vec<u8>> {
    let mut hash = D::new()
        .chain_update(salt)
        .chain_update(password)
        .finalize();
    for iterator in 0..count {
        let next = D::new()
            .chain_update(iterator.to_le_bytes())
            .chain_update(&hash)
            .finalize();
        hash.as_mut_slice().zeroize();
        hash = next;
    }
    let bytes = Zeroizing::new(hash.to_vec());
    hash.as_mut_slice().zeroize();
    bytes
}

/// 截到 `len` 字节；不够时用 `0x36` 补足（2.3.4.11 派生密钥与 IV 的规则）。
fn fit(bytes: &[u8], len: usize) -> Zeroizing<Vec<u8>> {
    let mut out = Zeroizing::new(vec![0x36_u8; len]);
    let take = len.min(bytes.len());
    out[..take].copy_from_slice(&bytes[..take]);
    out
}

/// 口令的 UTF-16LE 字节（Office 的口令一律按它哈希）。容量一次给足，不在扩容时留下副本。
fn utf16le(password: &str) -> Zeroizing<Vec<u8>> {
    let mut out = Zeroizing::new(Vec::with_capacity(password.len().saturating_mul(2)));
    for unit in password.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

/// 定长比较（不因第一个不同的字节提前返回）。
fn same(left: &[u8], right: &[u8]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .fold(0_u8, |acc, (a, b)| acc | (a ^ b))
            == 0
}

/// AES-CBC 原地解密（无填充）。密钥长度不是 16 / 24 / 32、IV 不是 16 字节、数据不是整分组时为 `None`。
fn cbc_decrypt(key: &[u8], iv: &[u8], buf: &mut [u8]) -> Option<()> {
    if !buf.len().is_multiple_of(BLOCK) {
        return None;
    }
    match key.len() {
        16 => {
            cbc::Decryptor::<aes::Aes128>::new_from_slices(key, iv)
                .ok()?
                .decrypt_padded::<NoPadding>(buf)
                .ok()?;
        }
        24 => {
            cbc::Decryptor::<aes::Aes192>::new_from_slices(key, iv)
                .ok()?
                .decrypt_padded::<NoPadding>(buf)
                .ok()?;
        }
        32 => {
            cbc::Decryptor::<aes::Aes256>::new_from_slices(key, iv)
                .ok()?
                .decrypt_padded::<NoPadding>(buf)
                .ok()?;
        }
        _ => return None,
    }
    Some(())
}

/// AES-ECB 原地解密：每个 16 字节分组各做一次分组解密（Standard 加密，2.3.4.9）。
fn ecb_decrypt(key: &[u8], buf: &mut [u8]) -> Option<()> {
    let (blocks, rest): (&mut [Array<u8, U16>], &mut [u8]) = Array::slice_as_chunks_mut(buf);
    if !rest.is_empty() {
        return None;
    }
    match key.len() {
        16 => aes::Aes128::new_from_slice(key)
            .ok()?
            .decrypt_blocks(blocks),
        24 => aes::Aes192::new_from_slice(key)
            .ok()?
            .decrypt_blocks(blocks),
        32 => aes::Aes256::new_from_slice(key)
            .ok()?
            .decrypt_blocks(blocks),
        _ => return None,
    }
    Some(())
}

/// 按 Agile 的哈希算法核对 dataIntegrity 的 HMAC（2.3.4.14）。
enum IntegrityMac {
    Sha1(Hmac<Sha1>),
    Sha256(Hmac<Sha256>),
    Sha384(Hmac<Sha384>),
    Sha512(Hmac<Sha512>),
}

impl IntegrityMac {
    fn new(hash: Hash, key: &[u8]) -> Option<Self> {
        Some(match hash {
            Hash::Sha1 => IntegrityMac::Sha1(<Hmac<Sha1> as KeyInit>::new_from_slice(key).ok()?),
            Hash::Sha256 => {
                IntegrityMac::Sha256(<Hmac<Sha256> as KeyInit>::new_from_slice(key).ok()?)
            }
            Hash::Sha384 => {
                IntegrityMac::Sha384(<Hmac<Sha384> as KeyInit>::new_from_slice(key).ok()?)
            }
            Hash::Sha512 => {
                IntegrityMac::Sha512(<Hmac<Sha512> as KeyInit>::new_from_slice(key).ok()?)
            }
        })
    }

    fn update(&mut self, data: &[u8]) {
        match self {
            IntegrityMac::Sha1(mac) => mac.update(data),
            IntegrityMac::Sha256(mac) => mac.update(data),
            IntegrityMac::Sha384(mac) => mac.update(data),
            IntegrityMac::Sha512(mac) => mac.update(data),
        }
    }

    /// 定长比较（`verify_slice`）。
    fn verify(self, tag: &[u8]) -> bool {
        match self {
            IntegrityMac::Sha1(mac) => mac.verify_slice(tag).is_ok(),
            IntegrityMac::Sha256(mac) => mac.verify_slice(tag).is_ok(),
            IntegrityMac::Sha384(mac) => mac.verify_slice(tag).is_ok(),
            IntegrityMac::Sha512(mac) => mac.verify_slice(tag).is_ok(),
        }
    }
}

/// 一组加密参数（Agile 的 `keyData` 或口令型 `encryptedKey` 的公共属性）。
struct Params {
    /// 密钥字节数（`keyBits / 8`：16、24 或 32）。
    key_len: usize,
    hash: Hash,
    salt: Vec<u8>,
}

/// Agile 加密（版本 4.4，2.3.4.10）。
struct Agile {
    data: Params,
    /// dataIntegrity 的 `encryptedHmacKey` 与 `encryptedHmacValue`（没有或解不出时为 `None`）。
    integrity: Option<(Vec<u8>, Vec<u8>)>,
    password: Params,
    spin: u32,
    verifier_input: Vec<u8>,
    verifier_hash: Vec<u8>,
    key_value: Vec<u8>,
}

/// Standard 加密（版本 2.2、3.2、4.2，AES；2.3.4.5、2.3.4.6）。
struct Standard {
    key_len: usize,
    salt: Vec<u8>,
    encrypted_verifier: Vec<u8>,
    encrypted_verifier_hash: Vec<u8>,
}

/// 读懂的 `EncryptionInfo`：本版能解的两种加密。
pub(crate) struct Scheme(SchemeKind);

enum SchemeKind {
    Agile(Box<Agile>),
    Standard(Standard),
}

impl Scheme {
    /// 读 `EncryptionInfo` 流的全部字节。版本：4.4 是 Agile；2.2、3.2、4.2 是 Standard；3.3、4.3（Extensible）不支持；
    /// 其余版本按畸形处理。
    pub(crate) fn parse(info: &[u8]) -> Result<Self, InfoError> {
        let (Some(major), Some(minor)) = (le16(info, 0), le16(info, 2)) else {
            return Err(InfoError::Malformed);
        };
        match (major, minor) {
            (4, 4) => Ok(Scheme(SchemeKind::Agile(Box::new(parse_agile(info)?)))),
            (2..=4, 2) => Ok(Scheme(SchemeKind::Standard(parse_standard(info)?))),
            (3 | 4, 3) => Err(InfoError::Unsupported),
            _ => Err(InfoError::Malformed),
        }
    }

    /// 用一个候选口令解出包密钥；口令不对（校验值对不上）为 `None`。
    pub(crate) fn unlock(&self, password: &str) -> Option<Secret> {
        let password = utf16le(password);
        match &self.0 {
            SchemeKind::Agile(agile) => agile.unlock(&password),
            SchemeKind::Standard(standard) => standard.unlock(&password),
        }
    }

    /// 原地解开 `EncryptedPackage` 流（`stream` 是整个流：8 字节明文长度 + 密文）。Agile 加密同时核对 HMAC。
    pub(crate) fn decrypt_package(
        &self,
        key: &Secret,
        stream: &mut [u8],
    ) -> Result<Package, PackageError> {
        let declared = le64(stream, 0).ok_or(PackageError::Truncated)?;
        let body = stream.len() - 8;
        // 密文按整分组解；流末尾不足一个分组的零头不解（只计入 HMAC）。
        let aligned = body - body % BLOCK;
        if declared > aligned as u64 {
            return Err(PackageError::Truncated);
        }
        let len = usize::try_from(declared).map_err(|_| PackageError::Truncated)?;
        match &self.0 {
            SchemeKind::Agile(agile) => {
                let integrity = agile.decrypt(&key.0, stream, aligned)?;
                Ok(Package { len, integrity })
            }
            SchemeKind::Standard(_) => {
                ecb_decrypt(&key.0, &mut stream[8..8 + aligned]).ok_or(PackageError::Truncated)?;
                Ok(Package {
                    len,
                    integrity: Integrity::Absent,
                })
            }
        }
    }
}

impl Agile {
    fn unlock(&self, password: &[u8]) -> Option<Secret> {
        let params = &self.password;
        let spun = params.hash.spin(&params.salt, password, self.spin);
        let key_for = |block_key: &[u8]| -> Zeroizing<Vec<u8>> {
            let hashed = params.hash.digest(&[&spun, block_key]);
            fit(&hashed, params.key_len)
        };
        let iv = fit(&params.salt, BLOCK);
        let mut input = Zeroizing::new(self.verifier_input.clone());
        cbc_decrypt(&key_for(&BLOCK_VERIFIER_INPUT), &iv, &mut input)?;
        let mut value = Zeroizing::new(self.verifier_hash.clone());
        cbc_decrypt(&key_for(&BLOCK_VERIFIER_VALUE), &iv, &mut value)?;
        let expected = params.hash.digest(&[input.get(..params.salt.len())?]);
        if !same(&expected, value.get(..params.hash.size())?) {
            return None;
        }
        let mut key = Zeroizing::new(self.key_value.clone());
        cbc_decrypt(&key_for(&BLOCK_KEY_VALUE), &iv, &mut key)?;
        // 截断：`Zeroizing<Vec>` 清零时连同多余的容量一起清。
        key.truncate(self.data.key_len);
        Some(Secret(key))
    }

    /// 逐段先计入 HMAC、再原地解密（2.3.4.15）。`aligned` 是要解的密文长度（整分组）。
    fn decrypt(
        &self,
        key: &[u8],
        stream: &mut [u8],
        aligned: usize,
    ) -> Result<Integrity, PackageError> {
        let data = &self.data;
        let mut mac = self.integrity_mac(key);
        if let Some((mac, _)) = &mut mac {
            mac.update(&stream[..8]);
        }
        for (index, segment) in stream[8..8 + aligned].chunks_mut(SEGMENT).enumerate() {
            if let Some((mac, _)) = &mut mac {
                mac.update(segment);
            }
            let index = u32::try_from(index).map_err(|_| PackageError::Truncated)?;
            let iv = fit(
                &data.hash.digest(&[&data.salt, &index.to_le_bytes()]),
                BLOCK,
            );
            cbc_decrypt(key, &iv, segment).ok_or(PackageError::Truncated)?;
        }
        Ok(match mac {
            Some((mut mac, tag)) => {
                mac.update(&stream[8 + aligned..]);
                if mac.verify(&tag) {
                    Integrity::Verified
                } else {
                    Integrity::Mismatch
                }
            }
            None => Integrity::Absent,
        })
    }

    /// 解出 HMAC 的密钥与期望值（各取哈希长度），建好 HMAC。没有 dataIntegrity 或解不出来为 `None`。
    fn integrity_mac(&self, key: &[u8]) -> Option<(IntegrityMac, Zeroizing<Vec<u8>>)> {
        let (encrypted_key, encrypted_value) = self.integrity.as_ref()?;
        let data = &self.data;
        let size = data.hash.size();
        let iv_key = fit(&data.hash.digest(&[&data.salt, &BLOCK_HMAC_KEY]), BLOCK);
        let mut hmac_key = Zeroizing::new(encrypted_key.clone());
        cbc_decrypt(key, &iv_key, &mut hmac_key)?;
        let iv_value = fit(&data.hash.digest(&[&data.salt, &BLOCK_HMAC_VALUE]), BLOCK);
        let mut hmac_value = Zeroizing::new(encrypted_value.clone());
        cbc_decrypt(key, &iv_value, &mut hmac_value)?;
        let mac = IntegrityMac::new(data.hash, hmac_key.get(..size)?)?;
        let tag = Zeroizing::new(hmac_value.get(..size)?.to_vec());
        Some((mac, tag))
    }
}

impl Standard {
    /// 2.3.4.7：SHA-1 迭代 50,000 次，再与块号 0 哈希，经 0x36 / 0x5C 两次派生拼出密钥；2.3.4.8 核对校验值。
    fn unlock(&self, password: &[u8]) -> Option<Secret> {
        let spun = Hash::Sha1.spin(&self.salt, password, STANDARD_SPIN_COUNT);
        let last = Hash::Sha1.digest(&[&spun, &0_u32.to_le_bytes()]);
        let mut inner = Zeroizing::new([0x36_u8; 64]);
        let mut outer = Zeroizing::new([0x5c_u8; 64]);
        for (index, byte) in last.iter().enumerate() {
            inner[index] ^= byte;
            outer[index] ^= byte;
        }
        let first = Hash::Sha1.digest(&[&inner[..]]);
        let second = Hash::Sha1.digest(&[&outer[..]]);
        let mut key = Zeroizing::new(Vec::with_capacity(first.len() + second.len()));
        key.extend_from_slice(&first);
        key.extend_from_slice(&second);
        key.truncate(self.key_len);
        let mut verifier = Zeroizing::new(self.encrypted_verifier.clone());
        ecb_decrypt(&key, &mut verifier)?;
        let mut hash = Zeroizing::new(self.encrypted_verifier_hash.clone());
        ecb_decrypt(&key, &mut hash)?;
        let expected = Hash::Sha1.digest(&[&verifier]);
        if !same(&expected, hash.get(..expected.len())?) {
            return None;
        }
        Some(Secret(key))
    }
}

// ---------------------------------------------------------------------------
// EncryptionInfo 的读取
// ---------------------------------------------------------------------------

/// Standard：版本 4 字节、标志 4 字节、头长 4 字节、EncryptionHeader（头长字节）、EncryptionVerifier。
fn parse_standard(info: &[u8]) -> Result<Standard, InfoError> {
    const F_CRYPTO_API: u32 = 0x04;
    const F_EXTERNAL: u32 = 0x10;
    const F_AES: u32 = 0x20;
    const ALG_AES_128: u32 = 0x660E;
    const ALG_AES_192: u32 = 0x660F;
    const ALG_AES_256: u32 = 0x6610;
    const ALG_HASH_SHA1: u32 = 0x8004;
    let malformed = InfoError::Malformed;
    let flags = le32(info, 4).ok_or(malformed)?;
    if flags & F_EXTERNAL != 0 {
        return Err(InfoError::Unsupported);
    }
    let header_len = usize::try_from(le32(info, 8).ok_or(malformed)?).map_err(|_| malformed)?;
    let header_flags = le32(info, 12).ok_or(malformed)?;
    let algorithm = le32(info, 20).ok_or(malformed)?;
    let hash_algorithm = le32(info, 24).ok_or(malformed)?;
    let key_bits = le32(info, 28).ok_or(malformed)?;
    // 不是 CryptoAPI 加 AES（RC4 CryptoAPI 等）：本版不解。
    if (flags | header_flags) & F_CRYPTO_API == 0 || (flags | header_flags) & F_AES == 0 {
        return Err(InfoError::Unsupported);
    }
    let key_len = match (algorithm, key_bits) {
        (ALG_AES_128 | 0, 128) => 16,
        (ALG_AES_192, 192) => 24,
        (ALG_AES_256, 256) => 32,
        (ALG_AES_128 | ALG_AES_192 | ALG_AES_256 | 0, _) => return Err(malformed),
        _ => return Err(InfoError::Unsupported),
    };
    if hash_algorithm != 0 && hash_algorithm != ALG_HASH_SHA1 {
        return Err(InfoError::Unsupported);
    }
    let verifier = 12_usize.checked_add(header_len).ok_or(malformed)?;
    let salt_len = le32(info, verifier).ok_or(malformed)?;
    if salt_len != 16 {
        return Err(malformed);
    }
    let salt = slice(info, verifier + 4, 16).ok_or(malformed)?;
    let encrypted_verifier = slice(info, verifier + 20, 16).ok_or(malformed)?;
    let hash_len = le32(info, verifier + 36).ok_or(malformed)?;
    if hash_len != 20 {
        return Err(malformed);
    }
    // AES 时校验值的哈希（20 字节）补成 32 字节加密。
    let encrypted_verifier_hash = slice(info, verifier + 40, 32).ok_or(malformed)?;
    Ok(Standard {
        key_len,
        salt: salt.to_vec(),
        encrypted_verifier: encrypted_verifier.to_vec(),
        encrypted_verifier_hash: encrypted_verifier_hash.to_vec(),
    })
}

/// Agile：版本 4 字节、保留 4 字节，之后是 XML（`keyData`、`dataIntegrity`、`keyEncryptors`）。XML 不展开实体、
/// 不读外部 DTD（[`office::reader`]）。
fn parse_agile(info: &[u8]) -> Result<Agile, InfoError> {
    let xml = info.get(8..).ok_or(InfoError::Malformed)?;
    let text = std::str::from_utf8(xml).map_err(|_| InfoError::Malformed)?;
    let text = text.trim_start_matches('\u{feff}');
    let mut reader = office::reader(text);
    let mut data = None;
    let mut integrity = None;
    let mut password = None;
    // 当前所在的 `keyEncryptor` 是不是口令型。
    let mut in_password = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(element)) => {
                visit(
                    &element,
                    &mut in_password,
                    &mut data,
                    &mut integrity,
                    &mut password,
                )?;
            }
            Ok(Event::Empty(element)) => {
                visit(
                    &element,
                    &mut in_password,
                    &mut data,
                    &mut integrity,
                    &mut password,
                )?;
                if office::local(element.name().as_ref()) == b"keyEncryptor" {
                    in_password = false;
                }
            }
            Ok(Event::End(element)) => {
                if office::local(element.name().as_ref()) == b"keyEncryptor" {
                    in_password = false;
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => return Err(InfoError::Malformed),
        }
    }
    let data = data.ok_or(InfoError::Malformed)?;
    // 只有证书型的密钥加密器：没有口令可试。
    let (password, spin, verifier_input, verifier_hash, key_value) =
        password.ok_or(InfoError::Unsupported)?;
    if key_value.len() < data.key_len
        || verifier_input.len() < password.salt.len()
        || verifier_hash.len() < password.hash.size()
    {
        return Err(InfoError::Malformed);
    }
    Ok(Agile {
        data,
        integrity,
        password,
        spin,
        verifier_input,
        verifier_hash,
        key_value,
    })
}

/// 口令型密钥加密器的内容：参数、迭代次数、三个加密字段。
type PasswordEncryptor = (Params, u32, Vec<u8>, Vec<u8>, Vec<u8>);

fn visit(
    element: &BytesStart<'_>,
    in_password: &mut bool,
    data: &mut Option<Params>,
    integrity: &mut Option<(Vec<u8>, Vec<u8>)>,
    password: &mut Option<PasswordEncryptor>,
) -> Result<(), InfoError> {
    match office::local(element.name().as_ref()) {
        b"keyData" if data.is_none() => *data = Some(params(element)?),
        b"dataIntegrity" if integrity.is_none() => {
            // 解不出来只是不能核对完整性，不妨碍解密。
            *integrity = match (
                field(element, b"encryptedHmacKey"),
                field(element, b"encryptedHmacValue"),
            ) {
                (Ok(key), Ok(value)) => Some((key, value)),
                _ => None,
            };
        }
        b"keyEncryptor" => {
            *in_password = office::attr(element, b"uri").as_deref() == Some(PASSWORD_URI);
        }
        b"encryptedKey" if *in_password && password.is_none() => {
            let params = params(element)?;
            let spin: u32 = number(element, b"spinCount")?;
            if spin > SPIN_COUNT_MAX {
                return Err(InfoError::Malformed);
            }
            *password = Some((
                params,
                spin,
                field(element, b"encryptedVerifierHashInput")?,
                field(element, b"encryptedVerifierHashValue")?,
                field(element, b"encryptedKeyValue")?,
            ));
        }
        _ => {}
    }
    Ok(())
}

/// `keyData` / `encryptedKey` 的公共属性。只支持 AES-CBC、16 字节分组、SHA-1 / SHA-2。
fn params(element: &BytesStart<'_>) -> Result<Params, InfoError> {
    let text = |name: &[u8]| office::attr(element, name).ok_or(InfoError::Malformed);
    if !text(b"cipherAlgorithm")?.eq_ignore_ascii_case("AES") {
        return Err(InfoError::Unsupported);
    }
    if text(b"cipherChaining")? != "ChainingModeCBC" {
        return Err(InfoError::Unsupported);
    }
    let hash = Hash::from_name(&text(b"hashAlgorithm")?).ok_or(InfoError::Unsupported)?;
    let key_len = match number::<u32>(element, b"keyBits")? {
        128 => 16,
        192 => 24,
        256 => 32,
        _ => return Err(InfoError::Malformed),
    };
    if number::<usize>(element, b"blockSize")? != BLOCK {
        return Err(InfoError::Malformed);
    }
    if number::<usize>(element, b"hashSize")? != hash.size() {
        return Err(InfoError::Malformed);
    }
    let salt = base64_value(element, b"saltValue", SALT_MAX)?;
    if salt.is_empty() || number::<usize>(element, b"saltSize")? != salt.len() {
        return Err(InfoError::Malformed);
    }
    Ok(Params {
        key_len,
        hash,
        salt,
    })
}

/// 一个加密字段：base64，解出后非空、是整分组、不超过 [`FIELD_MAX`]。
fn field(element: &BytesStart<'_>, name: &[u8]) -> Result<Vec<u8>, InfoError> {
    let bytes = base64_value(element, name, FIELD_MAX)?;
    if bytes.is_empty() || bytes.len() % BLOCK != 0 {
        return Err(InfoError::Malformed);
    }
    Ok(bytes)
}

fn base64_value(element: &BytesStart<'_>, name: &[u8], max: usize) -> Result<Vec<u8>, InfoError> {
    let value = office::attr(element, name).ok_or(InfoError::Malformed)?;
    let trimmed: String = value.chars().filter(|ch| !ch.is_whitespace()).collect();
    // base64 每 4 个字符 3 字节：先按长度挡住过大的值，再解码。
    if trimmed.len() / 4 * 3 > max + 3 {
        return Err(InfoError::Malformed);
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(trimmed.as_bytes())
        .map_err(|_| InfoError::Malformed)?;
    if bytes.len() > max {
        return Err(InfoError::Malformed);
    }
    Ok(bytes)
}

fn number<T: std::str::FromStr>(element: &BytesStart<'_>, name: &[u8]) -> Result<T, InfoError> {
    office::attr(element, name)
        .and_then(|value| value.trim().parse().ok())
        .ok_or(InfoError::Malformed)
}

fn slice(bytes: &[u8], at: usize, len: usize) -> Option<&[u8]> {
    bytes.get(at..at.checked_add(len)?)
}

fn le16(bytes: &[u8], at: usize) -> Option<u16> {
    slice(bytes, at, 2).map(|value| u16::from_le_bytes([value[0], value[1]]))
}

fn le32(bytes: &[u8], at: usize) -> Option<u32> {
    slice(bytes, at, 4).map(|value| u32::from_le_bytes([value[0], value[1], value[2], value[3]]))
}

fn le64(bytes: &[u8], at: usize) -> Option<u64> {
    let mut value = [0_u8; 8];
    value.copy_from_slice(slice(bytes, at, 8)?);
    Some(u64::from_le_bytes(value))
}
