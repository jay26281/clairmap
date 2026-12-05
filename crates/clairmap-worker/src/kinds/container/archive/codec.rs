//! 各格式共用的判定与小工具：炸弹特征（[`BombGuard`]）、流式读取、ZIP 传统加密的口令字节形式。
//!
//! 各格式的解码器由 `zip`、`sevenz-rust2`、`flate2`、`bzip2`、`lzma-rust2` 提供；本模块只保留跨格式的判定。
//! 所有读取都不缓冲整份内容：按块读出，内存占用与成员大小无关（sandbox.md 第 8.6 节、ADR-0034 第 7 节）。

use std::io::{self, Read};

use clairmap_contracts::ir::TextEncoding;

/// 单个成员的炸弹阈值：已解出的字节超过 64 MiB **且**超过其压缩后字节的 1,000 倍（D62 第 2 点）。
pub(crate) const MEMBER_BOMB_BYTES: u64 = 64 * 1024 * 1024;

/// 炸弹判定里的压缩比（D62 第 2 点）。
pub(crate) const BOMB_RATIO: u64 = 1000;

/// 解码器的内存上限（KiB）：LZMA / LZMA2 的字典与 xz 的块解码不超过它。超过的成员标 `partial_failure`，
/// 由沙箱的 `memory_limit` 兜底（worker 默认 2048 MiB，见 sandbox.md 第 6.1 节）。
pub(crate) const DECODER_MEMORY_LIMIT_KB: u32 = 512 * 1024;

/// 一次读出的块（字节）：与单次取数上限无关，解码器的缓冲。
const READ_CHUNK: usize = 64 * 1024;

/// 炸弹判定：`decoded` 是已解出的字节，`packed` 是压缩后的字节（未知时给 0，只按 64 MiB 兜底）。
pub(crate) fn is_bomb(decoded: u64, packed: u64) -> bool {
    decoded > MEMBER_BOMB_BYTES && decoded > packed.saturating_mul(BOMB_RATIO)
}

/// 边读边算的炸弹判定（D62 第 2 点：越线立即停）。
pub(crate) struct BombGuard {
    decoded: u64,
    packed: u64,
}

impl BombGuard {
    /// `packed` 是该成员（或所在文件夹）的压缩后字节；没有记录时为 0。
    pub(crate) fn new(packed: u64) -> Self {
        Self { decoded: 0, packed }
    }

    /// 记一次输出；返回是否越过炸弹阈值（调用方应立刻停止解码）。
    pub(crate) fn observe(&mut self, bytes: usize) -> bool {
        self.decoded = self.decoded.saturating_add(bytes as u64);
        is_bomb(self.decoded, self.packed)
    }

    /// 已解出的字节数。
    pub(crate) fn decoded(&self) -> u64 {
        self.decoded
    }
}

/// 读满 `out` 或到 EOF；返回读到的字节数（短读表示流结束了）。
pub(crate) fn read_upto<R: Read + ?Sized>(reader: &mut R, out: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < out.len() {
        match reader.read(&mut out[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(filled)
}

/// 把解码器读到 EOF：只计数，不保留内容。`guard` 越线时立即返回 `Ok(true)`（炸弹）。
/// `crc` 给出时按读到的字节更新它。
pub(crate) fn drain<R: Read + ?Sized>(
    reader: &mut R,
    guard: &mut BombGuard,
    crc: Option<&mut super::name::Crc32>,
) -> io::Result<bool> {
    let mut crc = crc;
    let mut buf = [0_u8; READ_CHUNK];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => return Ok(false),
            Ok(read) => {
                if let Some(crc) = crc.as_deref_mut() {
                    crc.update(&buf[..read]);
                }
                if guard.observe(read) {
                    return Ok(true);
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
}

/// ZIP 传统加密的口令形式：先 UTF-8 的字节；含非 ASCII 时再给 GB18030 的字节（与 UTF-8 相同时不重复）。
/// GB18030 的编码经 `kinds::text::encoding` 的编码器（`encoding_rs` 只在该文件里出现，R12）。
pub(crate) fn zip_traditional_forms(password: &str) -> Vec<Vec<u8>> {
    let mut forms = vec![password.as_bytes().to_vec()];
    if password.bytes().any(|byte| byte >= 0x80) {
        let encoding = crate::kinds::text::encoding::encoding_rs_for(TextEncoding::Gb18030);
        let (bytes, _, _) = encoding.encode(password);
        if bytes.as_ref() != forms[0].as_slice() {
            forms.push(bytes.into_owned());
        }
    }
    forms
}

#[cfg(test)]
mod tests {
    use super::*;

    // REQ: SBX-005（炸弹判定：超过 64 MiB 且超过压缩后字节的 1,000 倍，D62 第 2 点）
    #[test]
    fn sbx_005_bomb_threshold_needs_both_the_size_and_the_ratio() {
        assert!(!is_bomb(0, 0));
        assert!(!is_bomb(MEMBER_BOMB_BYTES, 100));
        assert!(!is_bomb(MEMBER_BOMB_BYTES + 1, 1 << 20), "比例不够 1000 倍");
        assert!(is_bomb(MEMBER_BOMB_BYTES + 1, 1), "两个条件都满足");
        assert!(is_bomb(MEMBER_BOMB_BYTES * 2, 1));
        // 压缩后为 0（格式没有记录）时只看 64 MiB
        assert!(!is_bomb(MEMBER_BOMB_BYTES, 0));
        assert!(is_bomb(MEMBER_BOMB_BYTES + 1, 0));
        let mut guard = BombGuard::new(2);
        let mut tripped = false;
        for _ in 0..4096 {
            if guard.observe(32 * 1024) {
                tripped = true;
                break;
            }
        }
        assert!(tripped, "64 MiB 之后、比例越线时立即停");
        assert!(guard.decoded() > MEMBER_BOMB_BYTES);
    }

    // REQ: ING-009（传统加密的口令形式：UTF-8 再 GB18030）
    #[test]
    fn ing_009_zip_traditional_password_forms() {
        assert_eq!(zip_traditional_forms("secret"), vec![b"secret".to_vec()]);
        let forms = zip_traditional_forms("报告");
        assert_eq!(forms.len(), 2);
        assert_eq!(forms[0], "报告".as_bytes());
        assert_eq!(forms[1], [0xB1, 0xA8, 0xB8, 0xE6]);
    }
}
