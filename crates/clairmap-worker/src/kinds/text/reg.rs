//! `clairmap.reg`：注册表导出文件（ADR-0036 D66 第 8 点），`REGEDIT4`（ANSI）与
//! `Windows Registry Editor Version 5.00`（UTF-16LE 或 ANSI，编码由 `encoding.rs` 判定）。
//!
//! - 每个值一个 `key_value`，键路径是 `HKEY_…\子键\值名`，默认值写作 `@`；
//! - `hex(2)`（REG_EXPAND_SZ）与 `hex(7)`（REG_MULTI_SZ）按 UTF-16LE 解成字符串（后者多个字符串用换行连）；
//!   其余十六进制（`hex:`、`hex(b):`、`hex(4):`……）原样保留；
//! - 行尾 `\` 是续行：下一行接上（十六进制值常这样折行）；
//! - 删除键（`[-HKEY…]`）与删除值（`"值"=-`）各记一条 metadata，不当作普通值；
//! - 拼不对的行标 `partial_failure` 后继续。

use clairmap_contracts::ir::{Locator, QualityFlag, TextEncoding};
use clairmap_contracts::worker::Task;

use super::blocks::BlockEmitter;
use super::keys::{self, Acc, Lines, emit_key_value, emit_metadata};
use super::plain::TextOutcome;
use super::source::Source;
use crate::frame::{ConnError, IrSink};

/// 入口：从 `source` 读输入（文本类编码由 `encoding` 给出，二进制类为 `None`），产出块。见模块文档。
pub(crate) fn parse<S: Source, Sink: IrSink>(
    source: &mut S,
    encoding: Option<TextEncoding>,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    _task: &Task,
) -> Result<TextOutcome, ConnError> {
    let raw = keys::read_all(source)?;
    let mut acc = Acc::default();
    let Some(encoding) = encoding else {
        emit_metadata(
            emitter,
            sink,
            "format",
            "unknown",
            Locator::default(),
            None,
            &mut acc,
        )?;
        acc.flag(QualityFlag::UnparsedFormat);
        return Ok(acc.outcome());
    };
    let decoded = keys::decode_text(&raw, encoding);
    if decoded.invalid {
        acc.flag(QualityFlag::PartialFailure);
    }
    parse_text(&decoded.text, emitter, sink, &mut acc)?;
    Ok(acc.outcome())
}

/// 解析解码后的注册表文本。
fn parse_text<Sink: IrSink>(
    text: &str,
    emitter: &mut BlockEmitter<'_, Sink>,
    sink: &mut Sink,
    acc: &mut Acc,
) -> Result<(), ConnError> {
    let lines = Lines::new(text);
    let count = lines.count();
    let mut index = 0usize;
    // 头部：REGEDIT4 或 Windows Registry Editor Version 5.00
    let mut format = None;
    while index < count {
        let line = lines.line(index).trim();
        if line.is_empty() {
            index += 1;
            continue;
        }
        if line.eq_ignore_ascii_case("REGEDIT4") {
            format = Some("regedit4");
        } else if line.eq_ignore_ascii_case("Windows Registry Editor Version 5.00") {
            format = Some("regedit5");
        } else {
            // 没有头部：照常解析，标 partial_failure
            acc.flag(QualityFlag::PartialFailure);
        }
        index += 1;
        break;
    }
    if let Some(format) = format {
        emit_metadata(
            emitter,
            sink,
            "reg.format",
            format,
            Locator::default(),
            None,
            acc,
        )?;
    }
    let mut current: Option<String> = None;
    while index < count {
        let (start, end) = lines.range(index);
        let mut line = text[start..end].trim().to_string();
        if line.is_empty() || line.starts_with(';') {
            index += 1;
            continue;
        }
        // 续行：行尾 `\` 把下一行接上来
        while line.ends_with('\\') && index.saturating_add(1) < count {
            line.pop();
            index += 1;
            line.push_str(lines.line(index).trim());
        }
        let (_, last_end) = lines.range(index);
        let locator = lines.locator(start, last_end.max(start));
        index += 1;
        if let Some(inner) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            let inner = inner.trim();
            if let Some(deleted) = inner.strip_prefix('-') {
                let path = deleted.trim();
                emit_metadata(emitter, sink, "reg.delete_key", path, locator, None, acc)?;
                // 删除的键之后不会再有它的值
                current = None;
            } else {
                current = Some(inner.to_string());
            }
            continue;
        }
        let Some(key) = current.as_deref() else {
            acc.flag(QualityFlag::PartialFailure);
            continue;
        };
        let Some((name, data)) = split_value(&line) else {
            acc.flag(QualityFlag::PartialFailure);
            continue;
        };
        let path = format!("{key}\\{name}");
        if data == "-" {
            emit_metadata(emitter, sink, "reg.delete_value", path, locator, None, acc)?;
            continue;
        }
        match render_data(data) {
            Some(value) => {
                emit_key_value(emitter, sink, path, value, locator, None, acc)?;
            }
            None => {
                // 解不出来时原样保留数据的文本，并标 partial_failure
                emit_key_value(emitter, sink, path, data, locator, None, acc)?;
                acc.flag(QualityFlag::PartialFailure);
            }
        }
    }
    keys::skip_after_line_cap(&lines, text, emitter, acc);
    Ok(())
}

/// 拆 `"名称"=数据` 或 `@=数据`；名称里的 `\"`、`\\` 反转义。
fn split_value(line: &str) -> Option<(String, &str)> {
    if let Some(rest) = line.strip_prefix('@') {
        let rest = rest.trim_start();
        let data = rest.strip_prefix('=')?;
        return Some(("@".to_string(), data.trim_start()));
    }
    let rest = line.strip_prefix('"')?;
    let close = closing_quote(rest)?;
    let name = unescape(&rest[..close]);
    let after = rest.get(close + 1..)?.trim_start();
    let data = after.strip_prefix('=')?;
    Some((name, data.trim_start()))
}

/// 字符串里第一个未转义的 `"`（`rest` 是不含起始引号的剩余部分）。
fn closing_quote(rest: &str) -> Option<usize> {
    let bytes = rest.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'"' => return Some(i),
            _ => i += 1,
        }
    }
    None
}

/// `\"` → `"`、`\\` → `\`；其余保持原样。
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// 值的文本形式：字符串反转义；`hex(2)` / `hex(7)` 解成字符串；其余原样。解不出来返回 `None`。
fn render_data(data: &str) -> Option<String> {
    if let Some(rest) = data.strip_prefix('"') {
        let close = closing_quote(rest)?;
        let tail = rest.get(close + 1..)?.trim();
        if !tail.is_empty() {
            // 引号后面还有内容：不是合法的字符串值
            return None;
        }
        return Some(unescape(&rest[..close]));
    }
    let lower = data.to_ascii_lowercase();
    if let Some(payload) = lower.strip_prefix("hex(2):") {
        let start = data.len() - payload.len();
        let bytes = parse_hex_bytes(&data[start..])?;
        return Some(utf16le_string(&bytes));
    }
    if let Some(payload) = lower.strip_prefix("hex(7):") {
        let start = data.len() - payload.len();
        let bytes = parse_hex_bytes(&data[start..])?;
        return Some(utf16le_multi(&bytes));
    }
    Some(data.to_string())
}

/// 逗号分隔的十六进制字节（`01,2a,FF`）。空项（末尾的逗号）跳过。
fn parse_hex_bytes(payload: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for part in payload.split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if part.len() > 2 || !part.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        out.push(u8::from_str_radix(part, 16).ok()?);
    }
    (!out.is_empty()).then_some(out)
}

/// UTF-16LE 字节 → 字符串，到第一个 NUL 为止。
fn utf16le_string(bytes: &[u8]) -> String {
    let (pairs, _) = bytes.as_chunks::<2>();
    let units: Vec<u16> = pairs.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
    let end = units
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

/// UTF-16LE 的多个字符串（NUL 分隔、双 NUL 结束）：用换行连起来。
fn utf16le_multi(bytes: &[u8]) -> String {
    let (pairs, _) = bytes.as_chunks::<2>();
    let units: Vec<u16> = pairs.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
    let mut parts: Vec<String> = Vec::new();
    let mut current: Vec<u16> = Vec::new();
    for unit in units {
        if unit == 0 {
            if !current.is_empty() {
                parts.push(String::from_utf16_lossy(&current));
                current.clear();
            }
        } else {
            current.push(unit);
        }
    }
    if !current.is_empty() {
        parts.push(String::from_utf16_lossy(&current));
    }
    parts.join("\n")
}

#[cfg(test)]
mod tests {
    use clairmap_contracts::ir::BlockKind;
    use clairmap_contracts::worker::WireBlock;

    use super::*;
    use crate::emit::IrEmitter;
    use crate::emit::tests::{MemorySink, decode_blocks};

    fn run(input: &[u8], encoding: Option<TextEncoding>) -> (Vec<WireBlock>, Acc) {
        let task = crate::kinds::text::keys::tests::task_for(input, Some("reg"));
        let mut source = crate::kinds::text::source::tests::VecSource::chunked(input.to_vec(), 0);
        let mut sink = MemorySink {
            max_frame: task.limits.max_frame as usize,
            ..MemorySink::default()
        };
        let mut emitter = IrEmitter::new(&task.limits);
        let outcome = {
            let mut blocks = BlockEmitter::new(&mut emitter);
            parse(&mut source, encoding, &mut blocks, &mut sink, &task).expect("parse")
        };
        let _ = emitter.finish(&mut sink);
        (
            decode_blocks(&sink.frames),
            Acc {
                blocks: outcome.stats.blocks,
                quality: outcome.quality,
            },
        )
    }

    fn value<'a>(blocks: &'a [WireBlock], key: &str) -> Option<&'a str> {
        blocks.iter().find_map(|block| match &block.kind {
            BlockKind::KeyValue { key: field } if field == key => Some(block.text.as_str()),
            _ => None,
        })
    }

    fn metadata<'a>(blocks: &'a [WireBlock], name: &str) -> Option<&'a str> {
        blocks.iter().find_map(|block| match &block.kind {
            BlockKind::Metadata { name: field } if field == name => Some(block.text.as_str()),
            _ => None,
        })
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_regedit4_values_continuations_and_deletions() {
        let text = "REGEDIT4\r\n\
                    \r\n\
                    [HKEY_LOCAL_MACHINE\\SOFTWARE\\Test]\r\n\
                    \"String\"=\"value\"\r\n\
                    \"Default\"=-\r\n\
                    @=\"default value\"\r\n\
                    \"Dword\"=dword:00000001\r\n\
                    \"Multi\"=hex(7):41,00,00,00,42,00,00,00,00,00\r\n\
                    \"Expand\"=hex(2):25,00,53,00,79,00,73,00,74,00,65,00,6d,00,52,00,6f,00,6f,00,74,00,25,00,00,00\r\n\
                    \"Binary\"=hex:01,02,\\\r\n\
                    \x20 03,04\r\n\
                    [-HKEY_LOCAL_MACHINE\\SOFTWARE\\Gone]\r\n\
                    [HKEY_CURRENT_USER\\X]\r\n\
                    \"Name\"=\"a\\\\b\\\"c\"\r\n";
        let (blocks, acc) = run(text.as_bytes(), Some(TextEncoding::Utf8));
        assert!(!acc.quality.contains(&QualityFlag::PartialFailure));
        assert_eq!(metadata(&blocks, "reg.format"), Some("regedit4"));
        assert_eq!(
            value(&blocks, "HKEY_LOCAL_MACHINE\\SOFTWARE\\Test\\String"),
            Some("value")
        );
        assert_eq!(
            value(&blocks, "HKEY_LOCAL_MACHINE\\SOFTWARE\\Test\\@"),
            Some("default value")
        );
        assert_eq!(
            value(&blocks, "HKEY_LOCAL_MACHINE\\SOFTWARE\\Test\\Dword"),
            Some("dword:00000001")
        );
        // hex(7)：多个字符串用换行连
        assert_eq!(
            value(&blocks, "HKEY_LOCAL_MACHINE\\SOFTWARE\\Test\\Multi"),
            Some("A\nB")
        );
        // hex(2)：UTF-16LE 解成字符串
        assert_eq!(
            value(&blocks, "HKEY_LOCAL_MACHINE\\SOFTWARE\\Test\\Expand"),
            Some("%SystemRoot%")
        );
        // 续行拼起来；其余十六进制原样保留
        assert_eq!(
            value(&blocks, "HKEY_LOCAL_MACHINE\\SOFTWARE\\Test\\Binary"),
            Some("hex:01,02,03,04")
        );
        // 删除值、删除键
        assert_eq!(
            metadata(&blocks, "reg.delete_value"),
            Some("HKEY_LOCAL_MACHINE\\SOFTWARE\\Test\\Default")
        );
        assert_eq!(
            metadata(&blocks, "reg.delete_key"),
            Some("HKEY_LOCAL_MACHINE\\SOFTWARE\\Gone")
        );
        // 转义
        assert_eq!(
            value(&blocks, "HKEY_CURRENT_USER\\X\\Name"),
            Some("a\\b\"c")
        );
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_regedit5_utf16le_export() {
        let text = "Windows Registry Editor Version 5.00\r\n\
                    \r\n\
                    [HKEY_CURRENT_USER\\Software\\RDP]\r\n\
                    \"Password\"=hex:01,02\r\n";
        let input: Vec<u8> = std::iter::once(0xFFu8)
            .chain(std::iter::once(0xFE))
            .chain(text.encode_utf16().flat_map(u16::to_le_bytes))
            .collect();
        let (blocks, acc) = run(&input, Some(TextEncoding::Utf16Le));
        assert!(!acc.quality.contains(&QualityFlag::PartialFailure));
        assert_eq!(metadata(&blocks, "reg.format"), Some("regedit5"));
        assert_eq!(
            value(&blocks, "HKEY_CURRENT_USER\\Software\\RDP\\Password"),
            Some("hex:01,02")
        );
    }

    // REQ: PRS-003
    #[test]
    fn prs_003_malformed_reg_does_not_panic() {
        for input in [
            &b"no header here\nvalue\n"[..],
            &b"REGEDIT4\n\"unterminated=1\n"[..],
            &b"REGEDIT4\n[HKEY_X]\n\"a\"=hex(2):zz\n"[..],
            &b"[HKEY_X]\n\"a\"=1\n"[..],
            &b"REGEDIT4\n[HKEY_X\n"[..],
            &[0u8; 2][..],
        ] {
            let _ = run(input, Some(TextEncoding::Utf8));
            let _ = run(input, None);
        }
        let (_, acc) = run(
            b"REGEDIT4\n[HKEY_X]\n\"a\"=hex(2):zz\n",
            Some(TextEncoding::Utf8),
        );
        assert!(acc.quality.contains(&QualityFlag::PartialFailure));
    }
}
