//! 对象流式加解密（ADR-0025，docs/specs/crypto.md 第 6 节，SEC-004、SEC-009）。
//!
//! - 构造：STREAM（Hoang-Reyhanitabar-Rogaway-Vizár，CRYPTO 2015），由 `aead-stream` 的 `StreamBE32` 实现；
//!   AEAD 为 XChaCha20-Poly1305。每个块的 24 字节 nonce = 19 字节随机前缀 ‖ 4 字节大端块序号 ‖ 1 字节末块标志，
//!   所以丢掉末块、追加数据、重排、拼接都会在 AEAD 层认证失败，不依赖调用方记得检查什么标签。
//! - 块：明文 64 KiB（`chunk_size_log2 = 16`），密文块 = 明文 ‖ 16 字节标签；只有末块可以更短，不写块长度。
//! - 关联数据（每个块都带）：完整头部（39 字节，按文件中读到的原样字节）‖ 对象 ID（32 字节，不写入文件）。
//! - 内存：只持有一个约 64 KiB（至多 1 MiB，取决于头部的块大小）的缓冲区，与对象大小无关。
//!
//! # 流式接口的使用约束
//!
//! [`decrypt_stream`] 在每个块认证通过之后才把它写给输出，但“对象没有被截断”只有在函数返回 `Ok` 时才成立。
//! 返回 `Err` 时，调用方必须丢弃已经收到的全部输出：不得入库、导出、做统计，也不得宣布对象完整。
//! 需要“成功才拿到明文”的场景，用 [`decrypt_to_vec`]（解密到内存缓冲，成功才交出）；
//! 只想检查对象是否完好，用 [`verify_stream`]（不保留明文）。
//! 绝不要把明文解密到临时文件再决定要不要——那既违反安全红线（明文不得进入临时文件），也绕过了这条规则。
//!
//! # 按块随机访问
//!
//! [`open_ranged`] 与 [`RangedReader`]（子模块 `ranged`，切片 3）：打开时校验头部、由明文长度推出的文件长度与末块，
//! 之后按请求只解密需要的块，用 `aead-stream` 的按位置解密接口（`StreamPrimitive::decrypt_in_place`），不拼 nonce。
//! 交出的每一块都已认证，“没有被截断”在打开成功时就已成立（sandbox.md 第 9 节）。

mod ranged;

pub use self::ranged::{RangedReader, open_ranged};

use std::fmt;
use std::io::{self, Read, Write};

use aead_stream::{DecryptorBE32, EncryptorBE32, Key, Nonce, StreamBE32};
use chacha20poly1305::XChaCha20Poly1305;
use zeroize::{Zeroize, Zeroizing};

/// 魔数：PNG 风格，首字节非 ASCII，含 CR LF 与 0x1A，便于发现文本模式传输造成的损坏。不含产品名，改名不影响格式。
pub const MAGIC: [u8; 8] = [0x89, b'C', b'O', b'B', b'J', 0x0D, 0x0A, 0x1A];
/// 对象文件格式版本。
pub const FORMAT_VERSION: u8 = 1;
/// 套件 ID：`std-v1`（XChaCha20-Poly1305 + STREAM-BE32）。`2` 预留给 `gm-v1`，现在拒绝。
pub const SUITE_STD_V1: u8 = 1;
/// v1 写入的块大小指数：2^16 = 64 KiB。
pub const CHUNK_LOG2_V1: u8 = 16;
/// v1 读取时接受的块大小指数范围：4 KiB 至 1 MiB。
pub const CHUNK_LOG2_RANGE: std::ops::RangeInclusive<u8> = 12..=20;
/// 密钥 ID 长度：8 字节（ADR-0025；key_id 的产生方式随对象存储实现定稿，见 crypto.md 待决事项）。
pub const KEY_ID_LEN: usize = 8;
/// STREAM 的 nonce 前缀长度：24（XChaCha20 nonce）− 4（块序号）− 1（末块标志）。
pub const NONCE_PREFIX_LEN: usize = 19;
/// 头部长度。
pub const HEADER_LEN: usize = 8 + 1 + 1 + 1 + 1 + KEY_ID_LEN + NONCE_PREFIX_LEN;
/// 对象 ID 长度：HMAC-SHA256 输出。
pub const OBJECT_ID_LEN: usize = 32;
/// Poly1305 标签长度。
pub const TAG_LEN: usize = 16;

type Cipher = XChaCha20Poly1305;
type StreamNonce = Nonce<Cipher, StreamBE32<Cipher>>;

/// 错误。`Display` 与 `Debug` 都不含密钥、明文或对象 ID。
///
/// 命令行上 [`Error::Format`] 与 [`Error::Integrity`] 都映射到 `INTEGRITY`（ADR-0025 第 4 条）。
#[derive(Debug)]
pub enum Error {
    /// 头部结构不合法：魔数、版本、套件、块大小、保留位不符，或文件短于头部。发生在认证之前。
    Format(&'static str),
    /// 完整性检查失败：篡改、截断、重排、拼接、对象 ID 或密钥不符，统一返回，不区分原因。
    Integrity,
    /// 调用方没有提供头部所指的密钥。
    KeyUnavailable,
    /// 读写底层流失败。系统随机数不可用、对象超过块序号上限（`ErrorKind::FileTooLarge`）、
    /// [`decrypt_to_vec`] 的明文超过调用方给的上限（同样是 `FileTooLarge`）也归在这一类。
    Io(io::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Format(why) => write!(f, "对象文件格式错误：{why}"),
            Error::Integrity => f.write_str("完整性检查失败"),
            Error::KeyUnavailable => f.write_str("缺少解密所需的密钥"),
            Error::Io(e) => write!(f, "读写失败：{e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

/// 对象密钥（256 位）。释放时清零，`Debug` 不输出内容，不实现 `Clone`。
pub struct ObjectKey(Zeroizing<[u8; 32]>);

impl ObjectKey {
    /// 从 32 字节原始密钥构造。调用方栈上的原数组不受本类型管理，用完应自行清零。
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(Zeroizing::new(bytes))
    }
}

impl fmt::Debug for ObjectKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ObjectKey(<redacted>)")
    }
}

/// 对象 ID：HMAC-SHA256(项目 ID 密钥, SHA-256(明文)) 的原始 32 字节（文件名里是它的十六进制）。
/// 它不写入对象文件，只作为关联数据绑定密文与对象路径；`Debug` 不输出内容。
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ObjectId(pub [u8; OBJECT_ID_LEN]);

impl fmt::Debug for ObjectId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ObjectId(..)")
    }
}

/// 密钥 ID：标识加密该对象的项目密钥代次，明文写在头部。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct KeyId(pub [u8; KEY_ID_LEN]);

/// 已解析的对象头部（39 字节）。头部本身未经认证，认证在解密第一块时随关联数据完成。
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Header {
    raw: [u8; HEADER_LEN],
}

impl Header {
    fn new(key_id: KeyId, chunk_log2: u8, nonce_prefix: [u8; NONCE_PREFIX_LEN]) -> Self {
        let mut raw = [0u8; HEADER_LEN];
        raw[0..8].copy_from_slice(&MAGIC);
        raw[8] = FORMAT_VERSION;
        raw[9] = SUITE_STD_V1;
        raw[10] = chunk_log2;
        raw[11] = 0; // flags：v1 必须为 0
        raw[12..20].copy_from_slice(&key_id.0);
        raw[20..39].copy_from_slice(&nonce_prefix);
        Header { raw }
    }

    /// 严格解析：任何偏离 v1 规定的取值都拒绝。
    fn parse(raw: [u8; HEADER_LEN]) -> Result<Self, Error> {
        if raw[0..8] != MAGIC {
            return Err(Error::Format("魔数不符"));
        }
        if raw[8] != FORMAT_VERSION {
            return Err(Error::Format("不支持的格式版本"));
        }
        if raw[9] != SUITE_STD_V1 {
            return Err(Error::Format("不支持的算法套件"));
        }
        if !CHUNK_LOG2_RANGE.contains(&raw[10]) {
            return Err(Error::Format("块大小超出允许范围"));
        }
        if raw[11] != 0 {
            return Err(Error::Format("保留标志位非零"));
        }
        Ok(Header { raw })
    }

    /// 头部的原始字节（即关联数据的前 39 字节）。
    pub fn as_bytes(&self) -> &[u8; HEADER_LEN] {
        &self.raw
    }

    /// 算法套件 ID（现在只有 [`SUITE_STD_V1`]）。
    // 暂无非测试调用方：目前只有测试读取套件 ID。
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn suite(&self) -> u8 {
        self.raw[9]
    }

    /// 块大小指数：明文块长 = 2^指数。
    pub fn chunk_log2(&self) -> u8 {
        self.raw[10]
    }

    /// 加密该对象的项目密钥代次。
    pub fn key_id(&self) -> KeyId {
        let mut id = [0u8; KEY_ID_LEN];
        id.copy_from_slice(&self.raw[12..20]);
        KeyId(id)
    }

    fn nonce_prefix(&self) -> [u8; NONCE_PREFIX_LEN] {
        let mut prefix = [0u8; NONCE_PREFIX_LEN];
        prefix.copy_from_slice(&self.raw[20..39]);
        prefix
    }

    /// 明文块长（字节）。
    fn chunk_len(&self) -> usize {
        1usize << self.chunk_log2()
    }

    /// 每个块使用的关联数据：头部原样字节 ‖ 对象 ID。
    fn aad(&self, id: &ObjectId) -> [u8; HEADER_LEN + OBJECT_ID_LEN] {
        let mut aad = [0u8; HEADER_LEN + OBJECT_ID_LEN];
        aad[..HEADER_LEN].copy_from_slice(&self.raw);
        aad[HEADER_LEN..].copy_from_slice(&id.0);
        aad
    }
}

/// 把 `buf` 补到 `target` 字节，读到 EOF 则提前停下（此时 `buf.len() < target`）。
///
/// `buf` 的容量必须已经不小于 `target`，这里不会重新分配（重新分配会把明文留在释放后的堆上）。
fn fill_to<R: Read>(input: &mut R, buf: &mut Vec<u8>, target: usize) -> io::Result<()> {
    let mut filled = buf.len();
    buf.resize(target, 0);
    let result = loop {
        if filled == target {
            break Ok(());
        }
        match input.read(&mut buf[filled..]) {
            Ok(0) => break Ok(()),
            Ok(n) => filled += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => break Err(e),
        }
    };
    buf.truncate(filled);
    result
}

/// STREAM 构造函数需要 `Key` 类型的引用；这里放一份临时副本，释放时清零
/// （`aead` 的 `Key` 没有实现 `Zeroize`，不能直接套 `Zeroizing`）。
struct StreamKey(Key<Cipher>);

impl StreamKey {
    fn new(key: &ObjectKey) -> Self {
        let mut k = Key::<Cipher>::default();
        k.copy_from_slice(&key.0[..]);
        Self(k)
    }
}

impl Drop for StreamKey {
    fn drop(&mut self) {
        self.0.as_mut_slice().zeroize();
    }
}

/// 每个对象一个新的 nonce 前缀，来自系统随机数发生器；取不到就失败，不降级。
fn random_nonce_prefix() -> Result<[u8; NONCE_PREFIX_LEN], Error> {
    let mut prefix = [0u8; NONCE_PREFIX_LEN];
    getrandom::fill(&mut prefix).map_err(|_| Error::Io(io::Error::other("系统随机数不可用")))?;
    Ok(prefix)
}

fn too_large() -> Error {
    Error::Io(io::Error::new(
        io::ErrorKind::FileTooLarge,
        "对象超过块序号上限",
    ))
}

/// 流式加密：先写头部，再逐块写密文，返回明文字节数。
///
/// - nonce 前缀由系统随机数生成，每个对象独立；块大小固定为 2^16。
/// - `object_id` 必须在加密前已知（先流式算 SHA-256 与对象 ID，再加密；ADR-0025 第 3 条）。
/// - 内存只用一个约 64 KiB 的缓冲区，用完清零。
/// - 返回 `Err` 时 `output` 里已有的内容是不完整的，调用方必须丢弃（存储层写临时文件，成功后才 fsync 并原子改名）。
pub fn encrypt_stream<R: Read, W: Write>(
    input: R,
    output: W,
    key: &ObjectKey,
    key_id: KeyId,
    object_id: &ObjectId,
) -> Result<u64, Error> {
    encrypt_impl(
        input,
        output,
        key,
        key_id,
        object_id,
        CHUNK_LOG2_V1,
        random_nonce_prefix()?,
    )
}

/// 同 [`encrypt_stream`]，可指定块大小指数。只用于测试：生产写入固定为 [`CHUNK_LOG2_V1`]。
#[cfg(test)]
fn encrypt_stream_with<R: Read, W: Write>(
    input: R,
    output: W,
    key: &ObjectKey,
    key_id: KeyId,
    object_id: &ObjectId,
    chunk_log2: u8,
) -> Result<u64, Error> {
    encrypt_impl(
        input,
        output,
        key,
        key_id,
        object_id,
        chunk_log2,
        random_nonce_prefix()?,
    )
}

/// 指定 nonce 前缀的加密。只在测试中存在（已知答案向量、故意构造前缀碰撞）：
/// 在生产里重复使用前缀会破坏机密性，所以这个接口不进入非测试构建。
#[cfg(test)]
fn encrypt_with_prefix<R: Read, W: Write>(
    input: R,
    output: W,
    key: &ObjectKey,
    key_id: KeyId,
    object_id: &ObjectId,
    chunk_log2: u8,
    nonce_prefix: [u8; NONCE_PREFIX_LEN],
) -> Result<u64, Error> {
    encrypt_impl(
        input,
        output,
        key,
        key_id,
        object_id,
        chunk_log2,
        nonce_prefix,
    )
}

fn encrypt_impl<R: Read, W: Write>(
    mut input: R,
    mut output: W,
    key: &ObjectKey,
    key_id: KeyId,
    object_id: &ObjectId,
    chunk_log2: u8,
    nonce_prefix: [u8; NONCE_PREFIX_LEN],
) -> Result<u64, Error> {
    if !CHUNK_LOG2_RANGE.contains(&chunk_log2) {
        return Err(Error::Format("块大小超出允许范围"));
    }
    let header = Header::new(key_id, chunk_log2, nonce_prefix);
    let aad = header.aad(object_id);
    let chunk = header.chunk_len();

    let k = StreamKey::new(key);
    let mut enc = EncryptorBE32::<Cipher>::new(&k.0, &StreamNonce::from(nonce_prefix));
    drop(k);

    output.write_all(header.as_bytes())?;

    // 多读 1 字节作前瞻：缓冲区里超过一整块，说明后面还有数据，当前块不是末块。
    // 容量一次给足（明文块 + 前瞻字节 + 标签），之后不会再分配。
    let mut buf: Zeroizing<Vec<u8>> = Zeroizing::new(Vec::with_capacity(chunk + 1 + TAG_LEN));
    fill_to(&mut input, &mut buf, chunk + 1)?;
    let mut total: u64 = 0;
    while buf.len() > chunk {
        let carry = buf[chunk];
        buf.truncate(chunk);
        total += chunk as u64;
        enc.encrypt_next_in_place(&aad, &mut *buf)
            .map_err(|_| too_large())?;
        output.write_all(&buf)?;
        buf.clear();
        buf.push(carry);
        fill_to(&mut input, &mut buf, chunk + 1)?;
    }
    total += buf.len() as u64;
    enc.encrypt_last_in_place(&aad, &mut *buf)
        .map_err(|_| too_large())?;
    output.write_all(&buf)?;
    output.flush()?;
    Ok(total)
}

/// 读取并解析头部（未认证；认证在解密第一块时完成）。
///
/// 只做结构检查：魔数、版本、套件、块大小、保留位。文件短于头部也是格式错误。
pub fn read_header<R: Read>(input: &mut R) -> Result<Header, Error> {
    let mut raw = [0u8; HEADER_LEN];
    let mut got = 0;
    while got < HEADER_LEN {
        match input.read(&mut raw[got..]) {
            Ok(0) => return Err(Error::Format("文件短于头部")),
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(Error::Io(e)),
        }
    }
    Header::parse(raw)
}

/// 流式解密，返回明文字节数。`key_for` 根据头部（含密钥 ID）返回密钥，返回 `None` 即缺密钥。
///
/// **返回 `Err` 时，此前写给 `output` 的内容必须全部丢弃。**
/// 每个块在输出前已经认证，所以被篡改的块不会输出；但对象可能被截断在块边界上，
/// 前半部分的块都是真的，只有读到末块（并且它认证通过）函数才返回 `Ok`。
/// 因此：
///
/// - 不得把 `Err` 之前收到的输出入库、导出、计入统计，也不得宣布对象完整。
/// - 写到临时文件也不行：明文不得落盘。需要“成功才交出”时用 [`decrypt_to_vec`]。
/// - 预览只取前若干块是允许的：让 `output` 在达到上限后自己返回 `Err`，并只把收到的内容当作“对象开头的一段”展示，
///   不要把它当作对象完整性的证据。
///
/// 内存只用一个约 `2^chunk_log2 + 17` 字节的缓冲区，与对象大小无关。
pub fn decrypt_stream<R: Read, W: Write>(
    mut input: R,
    mut output: W,
    key_for: impl FnOnce(&Header) -> Option<ObjectKey>,
    object_id: &ObjectId,
) -> Result<u64, Error> {
    let header = read_header(&mut input)?;
    let key = key_for(&header).ok_or(Error::KeyUnavailable)?;
    let aad = header.aad(object_id);
    let chunk = header.chunk_len();
    let block = chunk + TAG_LEN;

    let k = StreamKey::new(&key);
    let mut dec = DecryptorBE32::<Cipher>::new(&k.0, &StreamNonce::from(header.nonce_prefix()));
    drop(k);
    drop(key);

    // 同样多读 1 字节作前瞻，判断当前块是不是末块。
    let mut buf: Zeroizing<Vec<u8>> = Zeroizing::new(Vec::with_capacity(block + 1));
    fill_to(&mut input, &mut buf, block + 1)?;
    let mut total: u64 = 0;
    while buf.len() > block {
        let carry = buf[block];
        buf.truncate(block);
        dec.decrypt_next_in_place(&aad, &mut *buf)
            .map_err(|_| Error::Integrity)?;
        total += buf.len() as u64;
        output.write_all(&buf)?;
        buf.clear();
        buf.push(carry);
        fill_to(&mut input, &mut buf, block + 1)?;
    }
    if buf.len() < TAG_LEN {
        // 头部之后没有数据，或末块短于标签：被截断
        return Err(Error::Integrity);
    }
    dec.decrypt_last_in_place(&aad, &mut *buf)
        .map_err(|_| Error::Integrity)?;
    // 规范性：空的末块只允许出现在整个对象为空时（与 age 的规则一致）；加密端永远不会产生这种输出。
    if buf.is_empty() && total != 0 {
        return Err(Error::Integrity);
    }
    total += buf.len() as u64;
    output.write_all(&buf)?;
    output.flush()?;
    Ok(total)
}

/// 校验整个对象而不保留明文，返回明文字节数。认证失败、截断、对象 ID 或密钥不符都返回错误。
pub fn verify_stream<R: Read>(
    input: R,
    key_for: impl FnOnce(&Header) -> Option<ObjectKey>,
    object_id: &ObjectId,
) -> Result<u64, Error> {
    decrypt_stream(input, io::sink(), key_for, object_id)
}

/// 解密到内存缓冲，整个对象认证通过才交出明文；任何错误都不会交出部分明文，已解密的部分在丢弃时清零。
///
/// `max_len` 是明文长度上限（字节）：对象明文超过它时立即停止并返回 `Error::Io`（`ErrorKind::FileTooLarge`），
/// 此时尚未校验完整个对象。上限由调用方按用途给出（元数据、小文件预览等），不要用它读大对象；大对象用 [`decrypt_stream`]。
/// 缓冲随明文增长，扩容时旧缓冲先清零再释放，明文不会留在释放后的堆上。
pub fn decrypt_to_vec<R: Read>(
    input: R,
    key_for: impl FnOnce(&Header) -> Option<ObjectKey>,
    object_id: &ObjectId,
    max_len: usize,
) -> Result<Zeroizing<Vec<u8>>, Error> {
    let mut sink = BoundedSink::new(max_len);
    decrypt_stream(input, &mut sink, key_for, object_id)?;
    Ok(sink.buf)
}

/// 有上限、扩容时清零旧缓冲的内存输出，供 [`decrypt_to_vec`] 使用。
struct BoundedSink {
    buf: Zeroizing<Vec<u8>>,
    limit: usize,
}

impl BoundedSink {
    fn new(limit: usize) -> Self {
        Self {
            buf: Zeroizing::new(Vec::with_capacity(limit.min(1 << CHUNK_LOG2_V1))),
            limit,
        }
    }

    /// 保证还能再放 `extra` 字节而不触发 `Vec` 自己的扩容；需要扩容时换一个新缓冲，旧的在赋值时清零。
    fn reserve_zeroizing(&mut self, extra: usize) {
        let need = self.buf.len() + extra;
        if need <= self.buf.capacity() {
            return;
        }
        let capacity = need
            .max(self.buf.capacity().saturating_mul(2))
            .min(self.limit);
        let mut next = Zeroizing::new(Vec::with_capacity(capacity));
        next.extend_from_slice(&self.buf);
        self.buf = next;
    }
}

impl Write for BoundedSink {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if data.len() > self.limit - self.buf.len() {
            return Err(io::Error::new(
                io::ErrorKind::FileTooLarge,
                "明文超过调用方给定的内存上限",
            ));
        }
        self.reserve_zeroizing(data.len());
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// 由密文文件长度推出明文长度（未认证，仅作提示，如列表显示大小）。文件长度不可能的取值返回 `None`。
pub fn plaintext_len_hint(file_len: u64, chunk_log2: u8) -> Option<u64> {
    if !CHUNK_LOG2_RANGE.contains(&chunk_log2) {
        return None;
    }
    let body = file_len.checked_sub(HEADER_LEN as u64)?;
    let block = (1u64 << chunk_log2) + TAG_LEN as u64;
    // 末块至少有一个标签（空对象只有一个标签）。
    let tail = body % block;
    if body < TAG_LEN as u64 || (tail != 0 && tail < TAG_LEN as u64) {
        return None;
    }
    let blocks = body.div_ceil(block);
    Some(body - blocks * TAG_LEN as u64)
}

#[cfg(test)]
mod tests;
