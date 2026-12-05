//! 按块随机访问的解密（docs/specs/sandbox.md 第 9 节，crypto.md 第 6.1 节，ADR-0025；SEC-004、SEC-006）。
//!
//! 对象文件布局 v1 的块长固定（除末块外每块恰为 `2^k + 16` 字节），所以块 i 的密文起点是 `39 + i × (2^k + 16)`，
//! 不必从头解密。每个块都用 `aead-stream` 的按位置接口 [`StreamPrimitive::decrypt_in_place`] 解密：
//! 传入块序号（`u32`，即 STREAM-BE32 nonce 里的 4 字节大端计数）与末块标志，nonce 由库按 ADR-0025 的布局拼出，
//! **这里不拼 nonce、不自造构造**。关联数据与顺序解密相同：头部原样 39 字节 ‖ 对象 ID。
//!
//! # 打开时的校验（[`open_ranged`]）
//!
//! 1. 头部五项结构检查（[`read_header`]：魔数、版本、套件、块大小、保留位），失败为 [`Error::Format`]；
//! 2. 由调用方给出的明文长度（库里的记录）与头部的块大小推出块数与密文长度，必须等于文件长度——截断、追加、
//!    换成另一长度的对象都在这里失败（[`Error::Integrity`]）；块数超过 STREAM-BE32 的计数上限同样失败；
//! 3. 按头部的密钥 ID 取密钥（取不到为 [`Error::KeyUnavailable`]）；
//! 4. **先认证末块**：按算出的序号、带末块标志解密。它通过，说明头部（关联数据）未被改动、对象 ID 与密钥相符、
//!    末块确实在库里的长度所指的位置——对象没有被截断在块边界上，也没有被追加。末块的明文随即清零，不进缓存。
//!
//! # 读取（[`RangedReader::read_at`]）
//!
//! 只解密覆盖请求范围的块；每块解密时都按它的位置与末块标志认证，认证通过才把字节复制给调用方。最近用过的两块
//! 明文留在缓存里（命中不再解密、不计费）。任何一块认证失败：调用方的输出缓冲清零，读取器作废（之后每次读取都返回
//! [`Error::Integrity`]），缓存清零。明文只在内存，缓存与输出缓冲用 `Zeroizing` 管理，复用前清零，不写临时文件。
//!
//! 读取器打开之后文件仍可能被别的程序改动：头部与 nonce 前缀用打开时读到的值，每块都重新认证，所以改动、截短、换文件
//! 都只会让之后的读取失败，不会交出未认证的字节。

use std::fmt;
use std::io::{self, Read, Seek, SeekFrom};

use aead_stream::{NewStream, StreamBE32, StreamPrimitive};
use zeroize::{Zeroize, Zeroizing};

use super::{
    Cipher, Error, HEADER_LEN, Header, OBJECT_ID_LEN, ObjectId, ObjectKey, StreamKey, StreamNonce,
    TAG_LEN, read_header,
};

/// 缓存的明文块数（规范第 9 节“缓存最近的一两块”）。
const CACHE_SLOTS: usize = 2;

/// 由明文长度与块大小指数推出块数：空对象 1 块（只有标签），否则 `ceil(明文长度 / 2^k)`（恰为整数块时末块是满块）。
fn block_count(plain_len: u64, chunk_log2: u8) -> u64 {
    if plain_len == 0 {
        1
    } else {
        plain_len.div_ceil(1u64 << chunk_log2)
    }
}

/// 由明文长度与块大小指数推出对象文件的长度：`39 + 明文长度 + 16 × 块数`。溢出返回 `None`。
fn ciphertext_len(plain_len: u64, chunk_log2: u8) -> Option<u64> {
    let tags = block_count(plain_len, chunk_log2).checked_mul(TAG_LEN as u64)?;
    (HEADER_LEN as u64)
        .checked_add(plain_len)?
        .checked_add(tags)
}

/// 一个缓存槽：已认证的明文块。
struct Slot {
    /// 槽里明文所属的块序号；`None` 为空槽。
    index: Option<u64>,
    /// 明文（解密前是密文 ‖ 标签）。容量在打开时一次给足（`2^k + 16`），之后不再分配，复用前清零。
    buf: Zeroizing<Vec<u8>>,
    /// 最近一次使用的时刻（单调计数），用来挑选被替换的槽。
    used: u64,
}

impl Slot {
    fn new(capacity: usize) -> Self {
        Self {
            index: None,
            buf: Zeroizing::new(Vec::with_capacity(capacity)),
            used: 0,
        }
    }

    /// 清零并置空（`Vec` 的 `zeroize` 清零整个容量并把长度置 0，不释放）。
    fn wipe(&mut self) {
        self.buf.zeroize();
        self.index = None;
    }
}

/// 已打开、末块已认证的对象，可按明文偏移随机读取。不可 `Clone`；`Debug` 只输出长度与块大小。
pub struct RangedReader<R> {
    input: R,
    /// STREAM-BE32 原语（持有 AEAD 密钥，释放时由 `chacha20poly1305` 的 `zeroize` 特性清零）。
    stream: StreamBE32<Cipher>,
    /// 每个块的关联数据：打开时读到的头部原样字节 ‖ 对象 ID。
    aad: [u8; HEADER_LEN + OBJECT_ID_LEN],
    chunk_log2: u8,
    plain_len: u64,
    /// 块数（≥ 1，≤ 2^32）。
    blocks: u64,
    slots: [Slot; CACHE_SLOTS],
    clock: u64,
    /// 某块认证失败之后为真：之后的读取一律失败。
    poisoned: bool,
}

impl<R> fmt::Debug for RangedReader<R> {
    /// 不输出密钥、明文、对象 ID 与头部。
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RangedReader")
            .field("plain_len", &self.plain_len)
            .field("chunk_log2", &self.chunk_log2)
            .finish_non_exhaustive()
    }
}

/// 打开对象供按范围读取：校验头部、文件长度与末块（步骤见模块文档）。
///
/// - `input` 从对象文件开头读起（这里先定位到偏移 0）；`file_len` 是文件的长度（元数据）；
/// - `plain_len` 是库里记录的明文长度：越界检查与末块序号都以它为准；
/// - `key_for` 由头部（含密钥 ID）返回密钥，返回 `None` 即缺密钥。
///
/// 读底层流失败为 [`Error::Io`]；末块读不全（打开期间文件被截短）为 [`Error::Integrity`]。
pub fn open_ranged<R: Read + Seek>(
    mut input: R,
    file_len: u64,
    plain_len: u64,
    key_for: impl FnOnce(&Header) -> Option<ObjectKey>,
    object_id: &ObjectId,
) -> Result<RangedReader<R>, Error> {
    input.seek(SeekFrom::Start(0))?;
    let header = read_header(&mut input)?;
    let chunk_log2 = header.chunk_log2();
    let blocks = block_count(plain_len, chunk_log2);
    // 末块序号必须放得进 STREAM-BE32 的 32 位计数；加密端写不出更多的块
    if blocks - 1 > u64::from(u32::MAX) {
        return Err(Error::Integrity);
    }
    if ciphertext_len(plain_len, chunk_log2) != Some(file_len) {
        return Err(Error::Integrity);
    }
    let key = key_for(&header).ok_or(Error::KeyUnavailable)?;
    let k = StreamKey::new(&key);
    let stream = <StreamBE32<Cipher> as NewStream<Cipher>>::new(
        &k.0,
        &StreamNonce::from(header.nonce_prefix()),
    );
    drop(k);
    drop(key);

    let capacity = header.chunk_len() + TAG_LEN;
    let mut reader = RangedReader {
        input,
        stream,
        aad: header.aad(object_id),
        chunk_log2,
        plain_len,
        blocks,
        slots: [Slot::new(capacity), Slot::new(capacity)],
        clock: 0,
        poisoned: false,
    };
    // 先认证末块；明文随即清零，不进缓存（取数计费只算 read_at 里解密的块）
    let last = reader.decrypt_into(0, blocks - 1);
    reader.slots[0].wipe();
    last?;
    Ok(reader)
}

impl<R: Read + Seek> RangedReader<R> {
    /// 块大小指数（取自头部，12–20）。
    pub fn chunk_log2(&self) -> u8 {
        self.chunk_log2
    }

    /// 打开时给出的明文长度。
    pub fn plain_len(&self) -> u64 {
        self.plain_len
    }

    /// 从明文偏移 `offset` 起读满 `out`，返回本次实际解密并认证的块数（命中缓存的块不计）。
    ///
    /// - `offset + out.len()` 溢出或超过明文长度：[`Error::Io`]（`InvalidInput`），什么也不读；
    /// - `out` 为空（且偏移不越界）：不读，返回 0；
    /// - 任何块认证失败或读不全：[`Error::Integrity`]，`out` 清零，读取器作废（之后的读取同样返回它并清零 `out`）；
    /// - 读底层流失败：[`Error::Io`]，`out` 清零（读取器不作废，可以重试）。
    pub fn read_at(&mut self, offset: u64, out: &mut [u8]) -> Result<u32, Error> {
        if self.poisoned {
            out.zeroize();
            return Err(Error::Integrity);
        }
        let end = u64::try_from(out.len())
            .ok()
            .and_then(|len| offset.checked_add(len))
            .filter(|end| *end <= self.plain_len)
            .ok_or_else(|| {
                Error::Io(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "读取范围超出对象长度",
                ))
            })?;
        if out.is_empty() {
            return Ok(0);
        }
        let result = self.copy_range(offset, end, out);
        if result.is_err() {
            out.zeroize();
        }
        result
    }

    /// 逐块把 `[offset, end)` 的明文复制到 `out`（`end > offset`，已做越界检查）。
    fn copy_range(&mut self, offset: u64, end: u64, out: &mut [u8]) -> Result<u32, Error> {
        let first = offset >> self.chunk_log2;
        let last = (end - 1) >> self.chunk_log2;
        let mut decrypted: u32 = 0;
        let mut written = 0usize;
        for index in first..=last {
            let (slot, fresh) = self.block(index)?;
            if fresh {
                decrypted = decrypted.saturating_add(1);
            }
            let block_start = index << self.chunk_log2;
            let from = offset.max(block_start) - block_start;
            let to = end.min(block_start + (1u64 << self.chunk_log2)) - block_start;
            // 块内偏移小于块长（至多 2^20），转换不会失败
            let (from, to) = (from as usize, to as usize);
            let plain = &self.slots[slot].buf[from..to];
            out[written..written + plain.len()].copy_from_slice(plain);
            written += plain.len();
        }
        debug_assert_eq!(written, out.len());
        Ok(decrypted)
    }

    /// 取第 `index` 块已认证的明文所在的槽；返回（槽号，是否本次新解密）。
    fn block(&mut self, index: u64) -> Result<(usize, bool), Error> {
        self.clock += 1;
        if let Some(slot) = self.slots.iter().position(|s| s.index == Some(index)) {
            self.slots[slot].used = self.clock;
            return Ok((slot, false));
        }
        // 替换空槽或最久未用的槽
        let slot = (0..CACHE_SLOTS)
            .min_by_key(|&i| (self.slots[i].index.is_some(), self.slots[i].used))
            .unwrap_or(0);
        match self.decrypt_into(slot, index) {
            Ok(()) => {
                self.slots[slot].index = Some(index);
                self.slots[slot].used = self.clock;
                Ok((slot, true))
            }
            Err(error) => {
                if matches!(error, Error::Integrity) {
                    self.poison();
                }
                Err(error)
            }
        }
    }

    /// 读出第 `index` 块的密文到槽 `slot`，按位置与末块标志解密认证。失败时槽已清零、置空。
    fn decrypt_into(&mut self, slot: usize, index: u64) -> Result<(), Error> {
        let chunk = 1u64 << self.chunk_log2;
        let is_last = index + 1 == self.blocks;
        let plain_in_block = if is_last {
            self.plain_len - index * chunk
        } else {
            chunk
        };
        // 块序号已在打开时确认放得进 u32（index < blocks ≤ 2^32）
        let position = u32::try_from(index).map_err(|_| Error::Integrity)?;
        let start = (HEADER_LEN as u64) + index * (chunk + TAG_LEN as u64);
        // 至多 2^20 + 16，转换不会失败
        let cipher_len = (plain_in_block + TAG_LEN as u64) as usize;

        let target = &mut self.slots[slot];
        target.wipe();
        target.buf.resize(cipher_len, 0);
        let read = self
            .input
            .seek(SeekFrom::Start(start))
            .and_then(|_| self.input.read_exact(&mut target.buf));
        if let Err(error) = read {
            target.wipe();
            // 文件在打开之后被截短：与认证失败同等对待
            return Err(if error.kind() == io::ErrorKind::UnexpectedEof {
                Error::Integrity
            } else {
                Error::Io(error)
            });
        }
        let opened = self
            .stream
            .decrypt_in_place(position, is_last, &self.aad, &mut *target.buf);
        if opened.is_err() || target.buf.len() as u64 != plain_in_block {
            target.wipe();
            return Err(Error::Integrity);
        }
        Ok(())
    }

    /// 认证失败之后作废：清空缓存，之后的读取一律失败。
    fn poison(&mut self) {
        self.poisoned = true;
        for slot in &mut self.slots {
            slot.wipe();
        }
    }
}

#[cfg(test)]
mod tests;
