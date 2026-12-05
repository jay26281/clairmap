//! 编码识别与流式解码（ING-010，ADR-0035 D52 第 3、4 点；M1 只认 UTF-8、UTF-16LE、UTF-16BE、GB18030）。
//!
//! 识别是确定性的规则，不用统计模型，顺序固定（第 2、3 步的次序与“少量不合法序列”的容许是主会话 2026-12-03 对 D52 第 3 点的裁决）：
//!
//! 1. BOM：`EF BB BF` → UTF-8；`FF FE` → UTF-16LE；`FE FF` → UTF-16BE（BOM 不进解码后的文本）；
//! 2. 没有 BOM 的 UTF-16：看前 64 KiB 里偶数位与奇数位上 NUL 的分布（LE：奇数位 NUL 多；BE：偶数位 NUL 多）；
//!    全 ASCII 的 UTF-16（`48 00 65 00 …`）也在这里认出；
//! 3. UTF-8：前 1 MiB 严格合法，或者不合法的序列只有少量（规则见下）；
//! 4. GB18030（GBK、GB2312 是它的子集）：同样严格合法或只有少量不合法；
//! 5. 都不成立：按二进制处理（调用方走字符串兜底），IR 里没有编码。
//!
//! 判定用输入的前 1 MiB（[`SNIFF_BYTES`]）；之后流式解码（[`Decoder`]）。不合法的字节序列一律换成 U+FFFD，文档标
//! `partial_failure`（由 [`Decoder::saw_invalid`] 告知调用方）。`encoding_rs` 在这里转码；其他模块不得引用它（R12 放行本 crate）。
//!
//! # 实现细节
//!
//! - 判定的前缀可能正好切在一个多字节序列中间（输入比 [`SNIFF_BYTES`] 长时）：末尾那一个不完整的序列不算不合法；
//! - 第 2 步的判定：NUL 多的那一侧至少 [`UTF16_MIN_NULS`] 个，且至少是另一侧的 [`UTF16_NUL_RATIO`]（32）倍。加密或压缩过的数据
//!   两侧的 NUL 数相近，不会被当成 UTF-16；倍数只有几倍的二进制（评测语料里 5 个 `.dat` / `.pfx` 是 4.1–4.8）也不会，而真实的
//!   无 BOM UTF-16 文本倍数都在几百倍以上（语料里 123 个样本 ≥391）；纯汉字、没有 ASCII 的无 BOM UTF-16 两侧都是 0，认不出，
//!   落到后面按 GB18030 解成乱码或按二进制处理（已知限制，写在 ADR-0035 的后果里）；
//! - 第 3、4 步的“少量不合法”：前 1 MiB 里不合法之处至多 [`LENIENT_MAX_INVALID`] 处（连续的坏字节算一处，一处至多
//!   [`LENIENT_SPOT_MAX_BYTES`] 个字节：一个多字节字符被打破后留下的几个孤立字节算一处），且 [`LENIENT_INVALID_PER_MILLE`] 个字节里平均不到一处（不合法处数 × 1000 < 前缀字节数）。这样现场常见的“混进一两个坏字节的日志或 GBK 文件”仍按文本解析
//!   （坏字节换成 U+FFFD，标 `partial_failure`），而加密、压缩、随机的数据（不合法处极多）仍是二进制。两种编码用同一条规则；
//! - 流式解码全部交给 `encoding_rs` 的解码器（不带 BOM 处理，BOM 由本文件核对后去掉），它报告是否替换过不合法的序列。

use clairmap_contracts::ir::TextEncoding;

/// 判定编码用的前缀长度：1 MiB（D52 第 4 点）。
pub(crate) const SNIFF_BYTES: usize = 1024 * 1024;

/// 没有 BOM 的 UTF-16 的 NUL 分布看的长度。
pub(crate) const UTF16_PROBE_BYTES: usize = 64 * 1024;

/// NUL 多的一侧至少要有这么多个 NUL 才算 UTF-16（没有 BOM 时）。
pub(crate) const UTF16_MIN_NULS: usize = 4;

/// NUL 多的一侧至少是另一侧的这么多倍（没有 BOM 时）。32：评测语料里 123 个真实的无 BOM UTF-16 样本倍数都 ≥391，而被误判的
/// 5 个二进制文件（`.dat`、`.pfx`）只有 4.1–4.8（主会话 2026-12-03 把 4 提到 32 的依据）。
pub(crate) const UTF16_NUL_RATIO: usize = 32;

/// 判定的前缀里至多容许这么多处不合法的序列（UTF-8 与 GB18030 同）。
pub(crate) const LENIENT_MAX_INVALID: usize = 8;

/// “少量”的占比：不合法处数 × 1000 要小于前缀的字节数（平均每一千字节不到一处）。
pub(crate) const LENIENT_INVALID_PER_MILLE: usize = 1000;

/// 识别结果：编码与 BOM 的有无。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Detected {
    pub(crate) encoding: TextEncoding,
    /// 输入开头有 BOM（已从解码后的文本里去掉）。
    pub(crate) bom: bool,
}

/// 四种编码对应的 `encoding_rs` 实现（解码用；识别不靠它们：BOM、严格 UTF-8、NUL 分布、严格 GB18030 由本文件按规则判）。
/// `utf-16le` / `utf-16be` 在 `encoding_rs` 里就是 UTF-16LE / UTF-16BE；GB18030 的解码器兼容 GBK 与 GB2312。
pub(crate) fn encoding_rs_for(encoding: TextEncoding) -> &'static encoding_rs::Encoding {
    match encoding {
        TextEncoding::Utf8 => encoding_rs::UTF_8,
        TextEncoding::Utf16Le => encoding_rs::UTF_16LE,
        TextEncoding::Utf16Be => encoding_rs::UTF_16BE,
        TextEncoding::Gb18030 => encoding_rs::GB18030,
    }
}

/// 严格解码 `bytes` 为 UTF-8 文本（不做替换）；不合法为 `None`。识别第 2 步用。
pub(crate) fn strict_utf8(bytes: &[u8]) -> Option<String> {
    encoding_rs_for(TextEncoding::Utf8)
        .decode_without_bom_handling_and_without_replacement(bytes)
        .map(|text| text.into_owned())
}

/// 严格解码 `bytes` 为 GB18030 文本（不合法的字节序列使整体失败）；M1 第 4 步用。
pub(crate) fn strict_gb18030(bytes: &[u8]) -> Option<String> {
    encoding_rs_for(TextEncoding::Gb18030)
        .decode_without_bom_handling_and_without_replacement(bytes)
        .map(|text| text.into_owned())
}

/// BOM 的字节数（没有为 0）。
fn bom_len(prefix: &[u8]) -> usize {
    if prefix.starts_with(b"\xEF\xBB\xBF")
        || prefix.starts_with(b"\xFF\xFE")
        || prefix.starts_with(b"\xFE\xFF")
    {
        if prefix[0] == 0xEF { 3 } else { 2 }
    } else {
        0
    }
}

/// 前 `UTF16_PROBE_BYTES` 个字节（取偶数长度）里偶数位与奇数位上的 NUL 个数。
fn nul_counts(prefix: &[u8]) -> (usize, usize) {
    let len = prefix.len().min(UTF16_PROBE_BYTES) & !1;
    let (mut even, mut odd) = (0, 0);
    for (i, &byte) in prefix[..len].iter().enumerate() {
        if byte == 0 {
            if i % 2 == 0 {
                even += 1;
            } else {
                odd += 1;
            }
        }
    }
    (even, odd)
}

/// 没有 BOM 的 UTF-16 的判定：NUL 的分布明显偏向一侧。
fn utf16_by_nuls(prefix: &[u8]) -> Option<TextEncoding> {
    let (even, odd) = nul_counts(prefix);
    let pick = |many: usize, few: usize| {
        many >= UTF16_MIN_NULS && many >= few.saturating_mul(UTF16_NUL_RATIO)
    };
    if pick(odd, even) {
        Some(TextEncoding::Utf16Le)
    } else if pick(even, odd) {
        Some(TextEncoding::Utf16Be)
    } else {
        None
    }
}

/// 不合法的序列算不算“少量”：至多 [`LENIENT_MAX_INVALID`] 处（口径见 [`utf8_invalid_count`]），且占比低于千分之一。
fn is_lenient(invalid: usize, prefix_len: usize) -> bool {
    invalid <= LENIENT_MAX_INVALID
        && invalid.saturating_mul(LENIENT_INVALID_PER_MILLE) < prefix_len.max(1)
}

/// 一“处”不合法至多含这么多个连续的坏字节：一个多字节字符被打破后留下的几个孤立字节算一处；更长的连续坏字节
/// 说明不是“混进几个坏字节”，按长度分开计。
pub(crate) const LENIENT_SPOT_MAX_BYTES: usize = 8;

/// 把一次不合法并入计数：`grown` 是这次之前有没有解出合法内容，`run_bytes` 是当前这一处已有的坏字节数
/// （初值取 `usize::MAX`，这样第一处总是新的）。
fn spot(count: &mut usize, run_bytes: &mut usize, grown: bool, bad: usize) {
    if grown || run_bytes.saturating_add(bad) > LENIENT_SPOT_MAX_BYTES {
        *count += 1;
        *run_bytes = bad;
    } else {
        *run_bytes += bad;
    }
}

/// `prefix` 里 UTF-8 不合法之处的个数（多于 [`LENIENT_MAX_INVALID`] 时提前返回，返回值只用于判定）。
/// `cut` 为真表示前缀可能切在多字节序列中间：末尾那一个不完整的序列不算。
fn utf8_invalid_count(prefix: &[u8], cut: bool) -> usize {
    let mut rest = prefix;
    // `run_bytes` 初值超过一处的大小：第一处总是新的
    let (mut count, mut run_bytes) = (0, usize::MAX);
    loop {
        match std::str::from_utf8(rest) {
            Ok(_) => return count,
            Err(error) => {
                let valid = error.valid_up_to();
                match error.error_len() {
                    Some(bad) => {
                        spot(&mut count, &mut run_bytes, valid > 0, bad);
                        if count > LENIENT_MAX_INVALID {
                            return count;
                        }
                        rest = &rest[valid + bad..];
                    }
                    None => {
                        // 末尾不完整的序列
                        if !cut {
                            spot(&mut count, &mut run_bytes, valid > 0, rest.len() - valid);
                        }
                        return count;
                    }
                }
            }
        }
    }
}

/// `prefix` 里 GB18030 不合法之处的个数（口径同 [`utf8_invalid_count`]）。
fn gb18030_invalid_count(prefix: &[u8], cut: bool) -> usize {
    let mut decoder = encoding_rs_for(TextEncoding::Gb18030).new_decoder_without_bom_handling();
    let mut out = String::with_capacity(prefix.len().saturating_mul(3) + 16);
    let mut rest = prefix;
    let (mut count, mut run_bytes) = (0, usize::MAX);
    loop {
        let before = out.len();
        let (result, read) = decoder.decode_to_string_without_replacement(rest, &mut out, !cut);
        match result {
            encoding_rs::DecoderResult::InputEmpty => return count,
            encoding_rs::DecoderResult::Malformed(_, _) => {
                spot(&mut count, &mut run_bytes, out.len() > before, read);
                if count > LENIENT_MAX_INVALID || read >= rest.len() {
                    return count;
                }
                rest = &rest[read..];
            }
            encoding_rs::DecoderResult::OutputFull => {
                out.reserve(OUTPUT_SLACK.max(1));
            }
        }
    }
}

/// 一次解码完全部字节的文本：[`Decoder`] 的便捷包装（整份输入已在内存里、不再流式的调用方用，如 `clairmap.config`）。
/// 与流式路径同一套规则：核对后去掉开头的 BOM，不合法的序列换成 U+FFFD；`invalid` 为真表示换过，调用方标 `partial_failure`。
pub(crate) struct Decoded {
    pub(crate) text: String,
    pub(crate) invalid: bool,
}

/// 把整份输入按 `encoding` 解码（见 [`Decoded`]）。
pub(crate) fn decode_all(raw: &[u8], encoding: TextEncoding) -> Decoded {
    let mut decoder = Decoder::new(Detected {
        encoding,
        bom: true,
    });
    let mut text = String::new();
    decoder.decode(raw, true, &mut text);
    Decoded {
        text,
        invalid: decoder.saw_invalid(),
    }
}

/// 按字符集标签解码一段字节的结果（[`decode_labeled`] 的产出）。
pub(crate) struct LabelDecoded {
    /// 解码后的文本（不合法序列已换成 U+FFFD）。
    pub(crate) text: String,
    /// 严格解码不成功（声明与实际不符，或字节有损）：调用方据此退回 D52 的识别、或标 `partial_failure`。
    pub(crate) invalid: bool,
    /// 标签对应的 D52 编码（`utf-8`、`utf-16le`、`utf-16be`、`gb18030`）；其他 WHATWG 编码（如 `windows-1252`）为 `None`。
    pub(crate) encoding: Option<TextEncoding>,
}

/// 按字符集标签解码（ADR-0036 D66 第 2、3 点：邮件的 `charset` 与 HTML 的 `<meta charset>` 按声明的标签解码，
/// `gb2312`、`gbk` 按 GB18030）。标签经 WHATWG 的标签表解析（大小写不敏感，去掉首尾空白与成对的引号），认不出时返回 `None`。
///
/// 先严格解码；不合法时再按替换解码，`invalid` 置真——调用方据此退回 D52 的识别（「声明不对」）或标 `partial_failure`。
/// 标签映射到 D52 的四种编码时走本文件的 [`decode_all`]，与文本路径的规则一致（去 BOM、不合法换 U+FFFD）。
pub(crate) fn decode_labeled(bytes: &[u8], label: &str) -> Option<LabelDecoded> {
    let label = label.trim();
    let label = label.strip_prefix('"').unwrap_or(label);
    let label = label.strip_suffix('"').unwrap_or(label);
    let label = label.trim();
    if label.is_empty() {
        return None;
    }
    let encoding = encoding_rs::Encoding::for_label(label.as_bytes())?;
    let mapped = match encoding.name() {
        "UTF-8" => Some(TextEncoding::Utf8),
        "UTF-16LE" => Some(TextEncoding::Utf16Le),
        "UTF-16BE" => Some(TextEncoding::Utf16Be),
        // encoding_rs 把 GBK（gbk / gb2312 等标签）与 GB18030 分成两个 Encoding，名称分别是 "GBK" 与 "gb18030"；
        // 两者在 D52 里都是 GB18030（GBK、GB2312 是它的子集）。
        "gb18030" | "GBK" => Some(TextEncoding::Gb18030),
        _ => None,
    };
    if let Some(mapped) = mapped {
        let decoded = decode_all(bytes, mapped);
        return Some(LabelDecoded {
            text: decoded.text,
            invalid: decoded.invalid,
            encoding: Some(mapped),
        });
    }
    match encoding.decode_without_bom_handling_and_without_replacement(bytes) {
        Some(text) => Some(LabelDecoded {
            text: text.into_owned(),
            invalid: false,
            encoding: None,
        }),
        None => {
            let (text, had_errors) = encoding.decode_without_bom_handling(bytes);
            Some(LabelDecoded {
                text: text.into_owned(),
                invalid: had_errors,
                encoding: None,
            })
        }
    }
}

/// 识别 `prefix`（输入的开头，至多 [`SNIFF_BYTES`] 字节；不足说明输入就这么长）的编码。
///
/// 返回 `None` 表示四种编码都不成立——输入是二进制（或 M1 不认的传统编码，D52 第 8 点：按二进制处理，走字符串兜底）。
/// `prefix` 为空（空文件）按 UTF-8 无 BOM 处理（空文本也是文本）。
pub(crate) fn detect(prefix: &[u8]) -> Option<Detected> {
    if prefix.is_empty() {
        return Some(Detected {
            encoding: TextEncoding::Utf8,
            bom: false,
        });
    }
    // 1. BOM
    let bom = bom_len(prefix);
    if bom > 0 {
        let encoding = match prefix[0] {
            0xEF => TextEncoding::Utf8,
            0xFF => TextEncoding::Utf16Le,
            _ => TextEncoding::Utf16Be,
        };
        return Some(Detected {
            encoding,
            bom: true,
        });
    }
    // 2. 没有 BOM 的 UTF-16
    if let Some(encoding) = utf16_by_nuls(prefix) {
        return Some(Detected {
            encoding,
            bom: false,
        });
    }
    let cut = prefix.len() >= SNIFF_BYTES;
    // 3. UTF-8：严格合法，或只有少量不合法的序列
    if is_lenient(utf8_invalid_count(prefix, cut), prefix.len()) {
        return Some(Detected {
            encoding: TextEncoding::Utf8,
            bom: false,
        });
    }
    // 4. GB18030：同一条规则
    if is_lenient(gb18030_invalid_count(prefix, cut), prefix.len()) {
        return Some(Detected {
            encoding: TextEncoding::Gb18030,
            bom: false,
        });
    }
    // 5. 都不成立：二进制
    None
}

/// 流式解码器：按 [`detect`] 的结果把字节流解码成文本。跨段的不完整序列（UTF-8 的半个字符、UTF-16 的代理对、GB18030 的
/// 多字节序列）先留着等下一段；`last` 为真时剩下的不完整序列换成 U+FFFD。
///
/// 不 panic、不无界分配：内部缓冲至多 3 个待定字节（UTF-8）/ 1 个待定单元（UTF-16）/ 3 个待定字节（GB18030）。
pub(crate) struct Decoder {
    encoding: TextEncoding,
    inner: encoding_rs::Decoder,
    /// 还要去掉的 BOM：`detected.bom` 为真时是该编码的 BOM 字节，核对后去掉；核对不上（不应发生）就不丢字节。
    /// 去掉或核对之后变成空切片。所以调用方可以一律按“有 BOM”构造：没有 BOM 时什么都不丢。
    bom: &'static [u8],
    /// BOM 还没凑齐时先攒着的字节（至多 3 个）。
    stash: Vec<u8>,
    /// 遇到过不合法的字节序列（文档标 `partial_failure`）。
    invalid: bool,
}

/// 每个输入字节最坏产出 3 个 UTF-8 字节（一个 U+FFFD），再给解码器的未完成序列留一点余量。
const OUTPUT_PER_BYTE: usize = 3;
const OUTPUT_SLACK: usize = 16;

impl Decoder {
    /// 按 [`Detected`] 构造。`detected.bom` 为真时第一个段开头的 BOM 被去掉。
    pub(crate) fn new(detected: Detected) -> Self {
        let bom: &'static [u8] = match (detected.bom, detected.encoding) {
            (true, TextEncoding::Utf8) => b"\xEF\xBB\xBF",
            (true, TextEncoding::Utf16Le) => b"\xFF\xFE",
            (true, TextEncoding::Utf16Be) => b"\xFE\xFF",
            _ => b"",
        };
        Self {
            encoding: detected.encoding,
            inner: encoding_rs_for(detected.encoding).new_decoder_without_bom_handling(),
            bom,
            stash: Vec::new(),
            invalid: false,
        }
    }

    /// 解码一段。输出追加到 `out`（追加用 `String`，这里要的是能 `push_str` 的缓冲）；返回追加的字节数（UTF-8 字节）。
    #[allow(clippy::ptr_arg, reason = "要的是能 push_str 的 String 缓冲，不是切片")]
    pub(crate) fn decode(&mut self, bytes: &[u8], last: bool, out: &mut String) -> usize {
        let owned: Vec<u8>;
        let mut rest: &[u8] = bytes;
        if !self.bom.is_empty() {
            if self.stash.is_empty() && bytes.len() >= self.bom.len() {
                if bytes.starts_with(self.bom) {
                    rest = &bytes[self.bom.len()..];
                }
                self.bom = b"";
            } else {
                self.stash.extend_from_slice(bytes);
                if self.stash.len() < self.bom.len() && !last {
                    return 0;
                }
                let stash = std::mem::take(&mut self.stash);
                owned = if stash.starts_with(self.bom) {
                    stash[self.bom.len()..].to_vec()
                } else {
                    stash
                };
                self.bom = b"";
                rest = &owned;
            }
        }
        let before = out.len();
        let mut replaced = false;
        loop {
            let need = rest.len().saturating_mul(OUTPUT_PER_BYTE) + OUTPUT_SLACK;
            if out.capacity() - out.len() < need {
                out.reserve(need - (out.capacity() - out.len()));
            }
            let (result, read, done) = self.inner.decode_to_string(rest, out, last);
            replaced |= done;
            match result {
                encoding_rs::CoderResult::InputEmpty => break,
                // 预留的空间不够（不应发生）：多留一些，从没读的地方继续
                encoding_rs::CoderResult::OutputFull => {
                    if read == 0 {
                        out.reserve(OUTPUT_SLACK);
                    }
                    rest = &rest[read..];
                    if rest.is_empty() && read > 0 {
                        break;
                    }
                }
            }
        }
        if replaced {
            self.invalid = true;
        }
        out.len() - before
    }

    /// 解码中是否遇到过不合法的字节序列（调用方据此标 `partial_failure`）。
    pub(crate) fn saw_invalid(&self) -> bool {
        self.invalid
    }

    /// 编码。
    pub(crate) fn encoding(&self) -> TextEncoding {
        self.encoding
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf8_bom(text: &str) -> Vec<u8> {
        let mut bytes = b"\xEF\xBB\xBF".to_vec();
        bytes.extend_from_slice(text.as_bytes());
        bytes
    }

    /// UTF-16 的字节（`big` 为大端，`bom` 带上 BOM）。
    fn utf16(text: &str, big: bool, bom: bool) -> Vec<u8> {
        let mut bytes = Vec::new();
        if bom {
            bytes.extend_from_slice(if big { b"\xFE\xFF" } else { b"\xFF\xFE" });
        }
        for unit in text.encode_utf16() {
            if big {
                bytes.extend_from_slice(&unit.to_be_bytes());
            } else {
                bytes.extend_from_slice(&unit.to_le_bytes());
            }
        }
        bytes
    }

    /// GBK 两字节编码的字节常量（Python 的 gb18030 编解码器算出）：`安全服务项目资料\n密码 password = 123456\n`。
    const GBK_SAMPLE: &[u8] = b"\xB0\xB2\xC8\xAB\xB7\xFE\xCE\xF1\xCF\xEE\xC4\xBF\xD7\xCA\xC1\xCF\n\xC3\xDC\xC2\xEB password = 123456\n";
    const GBK_SAMPLE_TEXT: &str = "安全服务项目资料\n密码 password = 123456\n";

    fn detected(encoding: TextEncoding, bom: bool) -> Option<Detected> {
        Some(Detected { encoding, bom })
    }

    fn decode_all(bytes: &[u8], step: usize) -> (String, bool, TextEncoding) {
        let mut decoder = Decoder::new(detect(bytes).expect("应识别为文本"));
        let mut out = String::new();
        for piece in bytes.chunks(step.max(1)) {
            decoder.decode(piece, false, &mut out);
        }
        decoder.decode(&[], true, &mut out);
        (out, decoder.saw_invalid(), decoder.encoding())
    }

    const CN: &str = "安全服务项目资料：口令与连接串。\n第二行 English mixed 123.\n";

    // REQ: ING-010
    #[test]
    fn ing_010_empty_input_is_utf8_without_bom() {
        assert_eq!(
            detect(b""),
            Some(Detected {
                encoding: TextEncoding::Utf8,
                bom: false
            })
        );
        let decoder = Decoder::new(Detected {
            encoding: TextEncoding::Utf8,
            bom: false,
        });
        assert_eq!(decoder.encoding(), TextEncoding::Utf8);
        assert!(!decoder.saw_invalid());
    }

    // REQ: ING-010
    #[test]
    fn ing_010_utf8_with_and_without_bom_decodes_chinese_content() {
        let plain = CN.as_bytes().to_vec();
        assert_eq!(detect(&plain), detected(TextEncoding::Utf8, false));
        for step in [1, 2, 3, 7, 10_000] {
            let (text, invalid, _) = decode_all(&plain, step);
            assert_eq!(text, CN, "分段 {step}");
            assert!(!invalid);
        }
        let with_bom = utf8_bom(CN);
        assert_eq!(detect(&with_bom), detected(TextEncoding::Utf8, true));
        for step in [1, 2, 3, 4, 5, 10_000] {
            let (text, invalid, _) = decode_all(&with_bom, step);
            assert_eq!(text, CN, "分段 {step}");
            assert!(!invalid, "分段 {step}");
        }
    }

    // REQ: ING-010
    #[test]
    fn ing_010_utf16_le_and_be_with_bom_decode_chinese_content() {
        for big in [false, true] {
            let encoding = if big {
                TextEncoding::Utf16Be
            } else {
                TextEncoding::Utf16Le
            };
            let bytes = utf16(CN, big, true);
            assert_eq!(detect(&bytes), detected(encoding, true), "big={big}");
            for step in [1, 2, 3, 5, 8, 10_000] {
                let (text, invalid, enc) = decode_all(&bytes, step);
                assert_eq!(text, CN, "big={big} 分段 {step}");
                assert!(!invalid, "big={big} 分段 {step}");
                assert_eq!(enc, encoding);
            }
        }
    }

    // REQ: ING-010
    #[test]
    fn ing_010_utf16_le_and_be_without_bom_are_told_apart_by_nul_distribution() {
        for big in [false, true] {
            let encoding = if big {
                TextEncoding::Utf16Be
            } else {
                TextEncoding::Utf16Le
            };
            let bytes = utf16(CN, big, false);
            assert_eq!(detect(&bytes), detected(encoding, false), "big={big}");
            for step in [1, 2, 3, 5, 8, 10_000] {
                let (text, invalid, _) = decode_all(&bytes, step);
                assert_eq!(text, CN, "big={big} 分段 {step}");
                assert!(!invalid, "big={big} 分段 {step}");
            }
        }
    }

    // REQ: ING-010
    #[test]
    fn ing_010_gbk_and_gb18030_four_byte_decode_chinese_content() {
        assert_eq!(detect(GBK_SAMPLE), detected(TextEncoding::Gb18030, false));
        for step in [1, 2, 3, 7, 10_000] {
            let (text, invalid, _) = decode_all(GBK_SAMPLE, step);
            assert_eq!(text, GBK_SAMPLE_TEXT, "分段 {step}");
            assert!(!invalid, "分段 {step}");
        }
        // 四字节区：U+3400（扩展 A）是 81 39 EE 39，U+20000（扩展 B）是 95 32 82 36，U+1F600 是 94 39 FC 36；
        // 两字节的 `汉字` 是 BA BA D7 D6
        let four: &[u8] = b"\x81\x39\xEE\x39\xBA\xBA\xD7\xD6\x95\x32\x82\x36\n\x94\x39\xFC\x36";
        assert_eq!(detect(four), detected(TextEncoding::Gb18030, false));
        for step in [1, 2, 3, 4, 5, 10_000] {
            let (text, invalid, _) = decode_all(four, step);
            assert_eq!(text, "\u{3400}汉字\u{20000}\n\u{1F600}", "分段 {step}");
            assert!(!invalid, "分段 {step}");
        }
    }

    // REQ: ING-010
    #[test]
    fn ing_010_unknown_bytes_are_binary_and_random_bytes_are_not_utf16() {
        assert_eq!(detect(&[0xFF; 64]), None);
        assert_eq!(
            detect(&[0xFE, 0xFD, 0xFF]),
            None,
            "0xFF 不是 GB18030 的合法首字节"
        );
        assert_eq!(
            detect(b"abc\xFFdef"),
            None,
            "0xFF 不是 GB18030 的合法首字节"
        );
        assert_eq!(
            detect(b"\x80"),
            detected(TextEncoding::Gb18030, false),
            "0x80 在 GB18030 里是欧元符号"
        );
        // 随机字节两侧的 NUL 相近：不是 UTF-16
        let mut lcg = 0x1234_5678_u32;
        let mut random = Vec::new();
        for _ in 0..200_000 {
            lcg = lcg.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            random.push((lcg >> 24) as u8);
        }
        assert_eq!(detect(&random), None);
    }

    // REQ: ING-010
    #[test]
    fn ing_010_invalid_sequences_after_the_prefix_become_replacement_and_flag_partial_failure() {
        // 前 1 MiB 合法、之后出现切开的“入”（E4 BA）：判定是 UTF-8，流式解码把它换成 U+FFFD
        let mut bytes = "测".repeat(SNIFF_BYTES / 3).into_bytes();
        bytes.extend_from_slice(b"\xE4\xBA");
        assert_eq!(
            detect(&bytes[..SNIFF_BYTES]),
            detected(TextEncoding::Utf8, false)
        );
        let mut decoder = Decoder::new(detect(&bytes[..SNIFF_BYTES]).expect("前 1 MiB 合法"));
        let mut out = String::new();
        decoder.decode(&bytes[..SNIFF_BYTES - 5], false, &mut out);
        decoder.decode(&bytes[SNIFF_BYTES - 5..], true, &mut out);
        assert_eq!(out, format!("{}\u{FFFD}", "测".repeat(SNIFF_BYTES / 3)));
        assert!(decoder.saw_invalid());

        // 中间的非法字节：一个 U+FFFD，后面的内容照常
        let mut middle = CN.as_bytes().to_vec();
        middle.extend_from_slice(b"\xFF");
        middle.extend_from_slice("尾巴".as_bytes());
        let mut decoder = Decoder::new(Detected {
            encoding: TextEncoding::Utf8,
            bom: false,
        });
        let mut out = String::new();
        decoder.decode(&middle, true, &mut out);
        assert_eq!(out, format!("{CN}\u{FFFD}尾巴"));
        assert!(decoder.saw_invalid());

        // UTF-16 的孤代理与落单字节
        let mut bad16 = utf16("甲乙", false, false);
        bad16.extend_from_slice(&[0x00, 0xD8, 0x3D]); // 孤高代理，再一个落单字节
        let mut decoder = Decoder::new(Detected {
            encoding: TextEncoding::Utf16Le,
            bom: false,
        });
        let mut out = String::new();
        decoder.decode(&bad16, true, &mut out);
        assert!(
            out.starts_with("甲乙") && out.contains('\u{FFFD}'),
            "孤代理换成 U+FFFD"
        );
        assert!(decoder.saw_invalid());

        // GB18030：合法文件里混进 0xFF（不是合法首字节）与末尾切开的四字节序列
        let mut bad_gb = b"\xBA\xBA\xD7\xD6".to_vec();
        bad_gb.extend_from_slice(&[0xFF, 0x81, 0x30, 0x81]);
        let mut decoder = Decoder::new(Detected {
            encoding: TextEncoding::Gb18030,
            bom: false,
        });
        let mut out = String::new();
        decoder.decode(&bad_gb, true, &mut out);
        assert_eq!(out, "汉字\u{FFFD}\u{FFFD}");
        assert!(decoder.saw_invalid());
    }

    // REQ: ING-010
    #[test]
    fn ing_010_prefix_cut_inside_a_multibyte_sequence_still_detects_the_encoding() {
        // 正好 1 MiB，最后一个字被切开
        let fill = "测".repeat(SNIFF_BYTES / 3 + 1);
        let cut = fill.as_bytes()[..SNIFF_BYTES].to_vec();
        assert_eq!(detect(&cut), detected(TextEncoding::Utf8, false));
        // 不切开的同样内容（不足 1 MiB 的前缀是整个输入）
        assert_eq!(
            detect(&fill.as_bytes()[..SNIFF_BYTES - 1]),
            detected(TextEncoding::Utf8, false)
        );
        // GB18030 同理：两字节一个字（`字` 是 D7 D6）
        let gb = b"\xD7\xD6".repeat(SNIFF_BYTES / 2 + 1);
        let cut = gb[..SNIFF_BYTES].to_vec();
        assert_eq!(detect(&cut), detected(TextEncoding::Gb18030, false));
        // 不合法的序列多了就不是文本（这里 9 处，超过容许的 8 处）
        let mut bad = b"\xD7\xD6".repeat(SNIFF_BYTES / 2);
        for i in 0..9 {
            bad[1000 + i * 2000] = 0xFF;
        }
        assert_eq!(detect(&bad), None);
    }

    // REQ: ING-010
    #[test]
    fn ing_010_a_few_invalid_sequences_still_count_as_text_but_many_do_not() {
        // 100 KiB 的 UTF-8 日志里混进 1 个坏字节：仍是 UTF-8
        let mut log = String::new();
        while log.len() < 100 * 1024 {
            log.push_str("2026-12-02 10:00:00 用户 root 登录成功\n");
        }
        let mut one_bad = log.into_bytes();
        one_bad[50_000] = 0xFF;
        assert_eq!(detect(&one_bad), detected(TextEncoding::Utf8, false));
        let (text, invalid, _) = decode_all(&one_bad, 4096);
        assert!(text.contains("\u{FFFD}"));
        assert!(text.ends_with("登录成功\n"));
        assert!(invalid);
        // 8 处：仍按 UTF-8；9 处：二进制
        let mut eight = log_repeat(100 * 1024);
        for i in 0..8 {
            eight[1000 + i * 10_000] = 0xFF;
        }
        assert_eq!(detect(&eight), detected(TextEncoding::Utf8, false));
        eight[90_000] = 0xFF;
        assert_eq!(detect(&eight), None);
        // 占比太高也不行：1 KiB 里 2 处（平均每千字节 2 处）
        let mut dense = log_repeat(1024);
        dense[100] = 0xFF;
        dense[600] = 0xFF;
        assert_eq!(detect(&dense), None);
        let mut sparse = log_repeat(3000);
        sparse[100] = 0xFF;
        assert_eq!(detect(&sparse), detected(TextEncoding::Utf8, false));
        // GBK 同理：一个坏字节仍是 GB18030；9 处是二进制
        let mut gbk = GBK_SAMPLE.repeat(2000);
        gbk[3000] = 0xFF;
        assert_eq!(detect(&gbk), detected(TextEncoding::Gb18030, false));
        let mut decoder = Decoder::new(Detected {
            encoding: TextEncoding::Gb18030,
            bom: false,
        });
        let mut out = String::new();
        decoder.decode(&gbk, true, &mut out);
        assert!(out.contains('\u{FFFD}') && decoder.saw_invalid());
        for i in 0..9 {
            gbk[3000 + i * 2000] = 0xFF;
        }
        assert_eq!(detect(&gbk), None);
    }

    fn log_repeat(bytes: usize) -> Vec<u8> {
        let line = "2026-12-02 10:00:00 用户 root 登录成功\n";
        let mut out = Vec::new();
        while out.len() < bytes {
            out.extend_from_slice(line.as_bytes());
        }
        out
    }

    /// 一个确定性的伪随机字节发生器（与 `ing_010_unknown_bytes_are_binary_and_random_bytes_are_not_utf16` 同一递推）。
    struct Lcg(u32);

    impl Lcg {
        fn next_byte(&mut self) -> u8 {
            self.0 = self.0.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (self.0 >> 24) as u8
        }
    }

    /// 一个“像 UTF-16LE 的二进制”：前 64 KiB 里奇数位的 NUL 大约是偶数位的 5 倍（评测语料里被误判的 5 个 `.dat` / `.pfx`
    /// 文件的倍数在 4.1–4.8），但字节既不是合法的 UTF-8 也不是合法的 GB18030（每隔几十个字节一个 `0xFF`，GB18030 没有以它
    /// 开头的序列；`0xFF` 也不是合法的 UTF-8）。固定种子，倍数稳定在 5 左右。
    fn binary_with_nul_skew(bytes: usize) -> Vec<u8> {
        let mut lcg = Lcg(0x2026_1203);
        let mut out = Vec::with_capacity(bytes);
        let mut even = 0;
        let mut odd = 0;
        while out.len() < bytes {
            // 一对字节：偶数位的 NUL 五次里扔掉四次，奇数位的留着
            let mut pair = [lcg.next_byte(), lcg.next_byte()];
            if pair[0] == 0 && !lcg.next_byte().is_multiple_of(5) {
                pair[0] = 0x80;
            }
            even += usize::from(pair[0] == 0);
            odd += usize::from(pair[1] == 0);
            out.extend_from_slice(&pair);
        }
        for index in (37..out.len()).step_by(53) {
            out[index] = 0xFF;
        }
        let _ = (even, odd);
        out
    }

    // REQ: ING-010
    #[test]
    fn ing_010_binary_with_a_mild_nul_skew_is_not_mistaken_for_utf16() {
        // 主会话 2026-12-03 的裁决：没有 BOM 的 UTF-16 要求 NUL 多的一侧至少是另一侧的 32 倍（评测语料里 123 个真实的
        // 无 BOM UTF-16 样本倍数都 ≥391，被误判的 5 个二进制文件只有 4.1–4.8）。
        let bytes = binary_with_nul_skew(UTF16_PROBE_BYTES);
        let (even, odd) = nul_counts(&bytes);
        assert!(
            odd >= 4 && odd < even.saturating_mul(32),
            "样本的倍数应在 4 到 32 之间：偶数位 {even}、奇数位 {odd}"
        );
        assert_eq!(detect(&bytes), None, "倍数不到 32 的二进制不是 UTF-16");
        // 真实的无 BOM UTF-16 仍认得：汉字为主的文本（多数一侧的 NUL 数比另一侧多几百倍）与全 ASCII 的文本。
        let text = "二〇二六年十月值班交接记录：机房巡检正常，核心交换机端口无告警。\nNext: check backup tape.\n";
        for big in [false, true] {
            let bytes = utf16(text, big, false);
            let (even, odd) = nul_counts(&bytes);
            let (many, few) = if big { (even, odd) } else { (odd, even) };
            assert!(
                many >= few.saturating_mul(32) && many >= 4,
                "big={big}：{many} 对 {few}"
            );
            assert_eq!(
                detect(&bytes),
                detected(
                    if big {
                        TextEncoding::Utf16Be
                    } else {
                        TextEncoding::Utf16Le
                    },
                    false
                ),
                "big={big}"
            );
        }
        let bytes = utf16("Hello world\n", false, false);
        assert_eq!(detect(&bytes), detected(TextEncoding::Utf16Le, false));
    }

    // REQ: ING-010
    #[test]
    fn ing_010_ascii_only_utf16_without_bom_is_recognised_by_nul_skew_and_bom_only_files_are_empty_text()
     {
        // 全 ASCII 的无 BOM UTF-16：两侧的 NUL 明显偏向一侧，先于 UTF-8 认出
        for big in [false, true] {
            let encoding = if big {
                TextEncoding::Utf16Be
            } else {
                TextEncoding::Utf16Le
            };
            let bytes = utf16("Hello world\n", big, false);
            assert_eq!(detect(&bytes), detected(encoding, false), "big={big}");
            for step in [1, 2, 3, 5] {
                let (text, invalid, _) = decode_all(&bytes, step);
                assert_eq!(text, "Hello world\n", "big={big} 分段 {step}");
                assert!(!invalid);
            }
        }
        // UTF-8 文本里的 NUL 两侧相近或太少：仍是 UTF-8
        assert_eq!(
            detect(b"a\0\0b\0\0c\0\0"),
            detected(TextEncoding::Utf8, false)
        );
        assert_eq!(
            detect(b"a\0b\0c"),
            detected(TextEncoding::Utf8, false),
            "NUL 太少"
        );
        for bom in [
            b"\xFF\xFE".to_vec(),
            b"\xFE\xFF".to_vec(),
            b"\xEF\xBB\xBF".to_vec(),
        ] {
            let (text, invalid, _) = decode_all(&bom, 1);
            assert_eq!(text, "");
            assert!(!invalid);
        }
        // 按“有 BOM”构造而解码器核对后没有 BOM：不丢字节（clairmap.text 一律这样构造）
        let mut decoder = Decoder::new(Detected {
            encoding: TextEncoding::Utf8,
            bom: true,
        });
        let mut out = String::new();
        decoder.decode(b"\x0E", false, &mut out);
        decoder.decode(b"Fx", false, &mut out);
        decoder.decode(b"", true, &mut out);
        assert_eq!(out, "\u{e}Fx");
        let mut decoder = Decoder::new(Detected {
            encoding: TextEncoding::Utf16Le,
            bom: true,
        });
        let mut out = String::new();
        decoder.decode(&[0xFF], false, &mut out);
        decoder.decode(&[], true, &mut out);
        assert_eq!(out, "\u{FFFD}", "只剩一个落单的字节：换成 U+FFFD");
        assert!(decoder.saw_invalid());
    }
}
