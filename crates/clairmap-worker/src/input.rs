//! 按范围取输入（规范第 8.6 节）：worker 只经 `read` 帧向核心要字节，按 `TaskLimits` 自己先算好范围与配额，
//! 不发会被核心判违规的请求。
//!
//! - 每次至多 `min(max_read, 1 MiB)` 字节；块大小不超过它时按块的整数倍取、从 0 起顺序取，每块只计费一次；
//! - `offset + len` 用不溢出的加法算，不超过 `input_len`；
//! - 配额按“覆盖的块数 × 块大小”保守估计（不假设核心的块缓存），下一次会超配额就不再取：调用方把没读的字节计为略去，
//!   标 `truncated`（内容层的义务，不让核心判违规）；
//! - 边读边算 SHA-256；读完全部输入后与 `task.input_sha256` 核对（规范第 8.5 节“供 worker 自查”）。

use clairmap_contracts::worker::{MAX_READ_BYTES, Task};
use sha2::{Digest, Sha256};

/// 取数计划：纯计算，不做 I/O。
#[derive(Debug, Clone)]
pub(crate) struct ReadPlan {
    input_len: u64,
    block: u64,
    chunk: u32,
    quota: u64,
    charged: u64,
    offset: u64,
}

/// 下一步。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Next {
    /// 取 `[offset, offset + len)`。
    Read { offset: u64, len: u32 },
    /// 全部读完。
    End,
    /// 配额不够再取一次；还有这么多字节没读。
    QuotaExhausted { unread: u64 },
}

impl ReadPlan {
    pub(crate) fn new(task: &Task) -> Self {
        let max_read = task.limits.max_read.clamp(1, MAX_READ_BYTES);
        let block = task.read_block.max(1);
        // 块不大于单次上限时取块的整数倍，顺序读就不会两次计费同一块
        let chunk = if block <= max_read {
            max_read - max_read % block
        } else {
            max_read
        };
        Self {
            input_len: task.input_len,
            block: u64::from(block),
            chunk,
            quota: task.limits.read_quota,
            charged: 0,
            offset: 0,
        }
    }

    /// 本计划已经计费的字节数（重开输入源时由调用方接着累计）。
    pub(crate) fn charged(&self) -> u64 {
        self.charged
    }

    /// 以已有的累计计费构造（配置退回时从头再读一遍：核心按任务会话累计取数配额，不是按源）。
    pub(crate) fn resume(task: &Task, charged: u64) -> Self {
        let mut plan = Self::new(task);
        plan.charged = charged;
        plan
    }

    /// `[offset, offset + len)` 覆盖的块数乘块大小。
    fn cost(&self, offset: u64, len: u32) -> u64 {
        let last = offset.saturating_add(u64::from(len)).saturating_sub(1);
        let blocks = last / self.block - offset / self.block + 1;
        blocks.saturating_mul(self.block)
    }

    /// 算出下一次取数；返回 [`Next::Read`] 时已把它计入配额与进度。
    pub(crate) fn next(&mut self) -> Next {
        let remaining = self.input_len.saturating_sub(self.offset);
        if remaining == 0 {
            return Next::End;
        }
        let len = u32::try_from(remaining.min(u64::from(self.chunk))).unwrap_or(self.chunk);
        let cost = self.cost(self.offset, len);
        if self.charged.saturating_add(cost) > self.quota {
            return Next::QuotaExhausted { unread: remaining };
        }
        let offset = self.offset;
        self.charged += cost;
        self.offset += u64::from(len);
        Next::Read { offset, len }
    }

    #[cfg(test)]
    pub(crate) fn chunk(&self) -> u32 {
        self.chunk
    }
}

/// 输入的 SHA-256 自查。
#[derive(Default)]
pub(crate) struct InputDigest {
    hasher: Sha256,
}

impl InputDigest {
    pub(crate) fn update(&mut self, bytes: &[u8]) {
        self.hasher.update(bytes);
    }

    /// 与 64 位小写十六进制的期望值比较。
    pub(crate) fn matches(self, expected: &str) -> bool {
        hex(&self.hasher.finalize()) == expected
    }
}

/// 小写十六进制。
pub(crate) fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0F)]));
    }
    out
}

/// 一段字节的 SHA-256，64 位小写十六进制（子文件的 `sha256`）。
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::worker::{TaskKind, TaskLimits};

    use super::*;
    use crate::emit::tests::limits;

    fn task(input_len: u64, read_block: u32, max_read: u32, quota: u64) -> Task {
        Task {
            ocr: None,
            task_id: "t".into(),
            task_kind: TaskKind::Parse,
            input_len,
            input_sha256: "0".repeat(64),
            format_hint: None,
            read_block,
            limits: TaskLimits {
                max_read,
                read_quota: quota,
                ..limits()
            },
            passwords: None,
            yara: None,
        }
    }

    fn drain(plan: &mut ReadPlan) -> (Vec<(u64, u32)>, Next) {
        let mut reads = Vec::new();
        loop {
            match plan.next() {
                Next::Read { offset, len } => reads.push((offset, len)),
                other => return (reads, other),
            }
        }
    }

    #[test]
    fn sbx_005_reads_cover_the_input_in_block_aligned_chunks_within_limits() {
        for (input_len, block, max_read) in [
            (0, 65_536, MAX_READ_BYTES),
            (1, 65_536, MAX_READ_BYTES),
            (65_536, 65_536, MAX_READ_BYTES),
            (65_537, 65_536, MAX_READ_BYTES),
            (3 * 1024 * 1024 + 5, 65_536, MAX_READ_BYTES),
            (1000, 300, 1000),
            (5000, 4096, 1000),
            (10, 1, u32::MAX),
        ] {
            let mut plan = ReadPlan::new(&task(input_len, block, max_read, u64::MAX));
            let (reads, end) = drain(&mut plan);
            assert_eq!(end, Next::End);
            let mut expected_offset = 0;
            for &(offset, len) in &reads {
                assert_eq!(offset, expected_offset);
                assert!(len >= 1 && len <= max_read.min(MAX_READ_BYTES));
                assert!(offset + u64::from(len) <= input_len);
                expected_offset += u64::from(len);
            }
            assert_eq!(expected_offset, input_len);
            if block <= max_read {
                // 除最后一次外都按块对齐
                for &(offset, _) in &reads {
                    assert_eq!(offset % u64::from(block), 0);
                }
            }
        }
    }

    #[test]
    fn sbx_005_quota_stops_reading_before_the_core_would_refuse() {
        // 10 块的输入、配额只够 4 块：读到 4 块就停，报告没读的字节
        let block = 1000;
        let mut plan = ReadPlan::new(&task(10_000, block, block, 4 * u64::from(block)));
        let (reads, end) = drain(&mut plan);
        assert_eq!(reads.len(), 4);
        assert_eq!(end, Next::QuotaExhausted { unread: 6_000 });
        // 块比单次上限大：同一块的每次读取都按整块计费（不假设核心的缓存）
        let mut plan = ReadPlan::new(&task(4096, 4096, 1024, 8192));
        let (reads, end) = drain(&mut plan);
        assert_eq!(reads.len(), 2);
        assert_eq!(end, Next::QuotaExhausted { unread: 2048 });
        // 跨块的一次读取计两块
        let plan = ReadPlan::new(&task(10_000, 1000, 1000, u64::MAX));
        assert_eq!(plan.cost(999, 2), 2000);
        assert_eq!(plan.cost(1000, 1000), 1000);
        assert_eq!(plan.chunk(), 1000);
    }

    #[test]
    fn sbx_006_digest_and_hex_match_known_vectors() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let mut digest = InputDigest::default();
        digest.update(b"a");
        digest.update(b"bc");
        assert!(digest.matches("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"));
        assert_eq!(hex(&[0x00, 0x0f, 0xf0, 0xff]), "000ff0ff");
    }
}
