//! `classes*.dex` 的字符串表读取（ADR-0036 D70 第 3 点）：只读 DEX 的 `string_ids` 与 MUTF-8 字符串数据，不解析指令、
//! 不反编译。字符串去重后供 `origin = strings` 的 4 KiB 段；类名只留包名前缀（三层以内、去重），供以后识别集成了哪些 SDK。
//!
//! DEX 头（小端）：magic `dex\n0xx\0`、`file_size` 在 0x20、`header_size` 在 0x24、`endian_tag` 在 0x28（0x12345678）、
//! `string_ids_size` 在 0x38、`string_ids_off` 在 0x3C。每个 `string_id_item` 是 u32 偏移，指向 `string_data_item`：
//! 先 uleb128 的 UTF-16 长度，再是 MUTF-8 字节与 NUL（U+0000 编码为 `C0 80`，增补字符按代理对的两个三字节序列）。
//!
//! 所有偏移按输入长度核对；字符串数与单串长度有上限；畸形输入返回 `None` 或带 `partial` 的部分结果，不 panic。

use std::collections::HashSet;

use super::{MAX_STRING_ITEMS, STRING_SEGMENT_MAX};

/// 读取结果。
pub(crate) struct DexStrings {
    /// 去重后的字符串（保持原顺序）。
    pub(crate) strings: Vec<String>,
    /// 有一部分字符串没能解出。
    pub(crate) partial: bool,
}

/// 一个 DEX 文件最多读这么多字符串。
const MAX_STRINGS: u32 = 1_000_000;

/// 单个字符串的字节上限。
const MAX_STRING_BYTES: usize = 1 << 20;

/// 解析一个 DEX 的字符串表。魔数、头、字符串表越界时返回 `None`。
pub(crate) fn parse(bytes: &[u8]) -> Option<DexStrings> {
    if bytes.len() < 0x70 || &bytes[..4] != b"dex\n" || bytes[7] != 0 {
        return None;
    }
    let file_size = usize::try_from(read_u32(bytes, 0x20)?).ok()?;
    let header_size = usize::try_from(read_u32(bytes, 0x24)?).ok()?;
    if header_size < 0x70 || header_size > bytes.len() {
        return None;
    }
    if read_u32(bytes, 0x28)? != 0x1234_5678 {
        return None;
    }
    if file_size > bytes.len() {
        // 声明比实际大：按实际可读的部分解析，标 partial
    }
    let file_end = file_size.min(bytes.len());
    let declared_count = read_u32(bytes, 0x38)?;
    let count = declared_count.min(MAX_STRINGS);
    let ids_off = usize::try_from(read_u32(bytes, 0x3C)?).ok()?;
    let ids_len = usize::try_from(count).ok()?.checked_mul(4)?;
    let ids_end = ids_off.checked_add(ids_len)?;
    if ids_end > file_end {
        return None;
    }
    let mut strings = Vec::new();
    let mut seen = HashSet::new();
    let mut partial = file_size > bytes.len() || declared_count > MAX_STRINGS;
    for index in 0..count {
        let Some(offset) = read_u32(bytes, ids_off + index as usize * 4) else {
            partial = true;
            break;
        };
        let Some(at) = usize::try_from(offset).ok() else {
            partial = true;
            continue;
        };
        if at >= file_end {
            partial = true;
            continue;
        }
        let (text, consumed) = match decode_string_data(&bytes[at..file_end]) {
            Some(decoded) => decoded,
            None => {
                partial = true;
                continue;
            }
        };
        let _ = consumed;
        if strings.len() >= MAX_STRING_ITEMS as usize {
            partial = true;
            break;
        }
        if seen.insert(text.clone()) {
            strings.push(text);
        }
    }
    Some(DexStrings { strings, partial })
}

/// 解码一个 `string_data_item`：uleb128 长度 + MUTF-8 + NUL。返回（文本，消费的字节数）。
fn decode_string_data(data: &[u8]) -> Option<(String, usize)> {
    let mut at = 0_usize;
    let _utf16_len = read_uleb128(data, &mut at)?;
    let rest = data.get(at..)?;
    let (text, consumed) = decode_mutf8(rest)?;
    Some((text, at + consumed))
}

/// uleb128（最多 5 字节）。
fn read_uleb128(data: &[u8], at: &mut usize) -> Option<u32> {
    let mut value = 0_u32;
    for shift in (0..35).step_by(7) {
        let byte = *data.get(*at)?;
        *at += 1;
        value |= u32::from(byte & 0x7F) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

/// 解码 MUTF-8 直到 NUL，返回（UTF-8 文本，消费的字节数含 NUL）。
fn decode_mutf8(data: &[u8]) -> Option<(String, usize)> {
    let mut units: Vec<u16> = Vec::new();
    let mut at = 0_usize;
    loop {
        let first = *data.get(at)?;
        if first == 0 {
            at += 1;
            break;
        }
        let (unit, consumed) = if first < 0x80 {
            (u16::from(first), 1)
        } else if first & 0xE0 == 0xC0 {
            let second = *data.get(at + 1)?;
            if second & 0xC0 != 0x80 {
                return None;
            }
            ((u16::from(first & 0x1F) << 6) | u16::from(second & 0x3F), 2)
        } else if first & 0xF0 == 0xE0 {
            let second = *data.get(at + 1)?;
            let third = *data.get(at + 2)?;
            if second & 0xC0 != 0x80 || third & 0xC0 != 0x80 {
                return None;
            }
            (
                (u16::from(first & 0x0F) << 12)
                    | (u16::from(second & 0x3F) << 6)
                    | u16::from(third & 0x3F),
                3,
            )
        } else {
            return None;
        };
        if units.len() >= MAX_STRING_BYTES / 2 {
            return None;
        }
        units.push(unit);
        at += consumed;
    }
    let text = String::from_utf16_lossy(&units);
    if text.len() > MAX_STRING_BYTES {
        return None;
    }
    Some((text, at))
}

/// 字符串表里的类名（`L…;`）只留包名前缀：去掉 `L` 与 `;`、丢掉最后的类名，取前三层包路径，用 `.` 连接。
pub(crate) fn class_prefixes(strings: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut prefixes = Vec::new();
    for text in strings {
        let Some(inner) = text
            .strip_prefix('L')
            .and_then(|rest| rest.strip_suffix(';'))
        else {
            continue;
        };
        let mut segments: Vec<&str> = inner.split('/').collect();
        if segments.len() < 2 {
            continue;
        }
        segments.pop(); // 类名本身
        if !segments.iter().all(|segment| {
            !segment.is_empty()
                && segment
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$')
        }) {
            continue;
        }
        segments.truncate(3);
        let prefix = segments.join(".");
        if seen.insert(prefix.clone()) {
            prefixes.push(prefix);
        }
    }
    prefixes
}

/// 把去重后的字符串凑成至多 [`STRING_SEGMENT_MAX`] 字节的一段（按字符边界截断），返回（文本，略去的字节数）。
pub(crate) fn strings_segment(strings: &[String]) -> (String, u64) {
    let mut text = String::new();
    let mut omitted = 0_u64;
    let mut seen = HashSet::new();
    for item in strings {
        if item.is_empty() || !seen.insert(item.as_str()) {
            continue;
        }
        let separator = usize::from(!text.is_empty());
        let needed = separator + item.len();
        if text.len() + needed > STRING_SEGMENT_MAX {
            // 放不下的部分计入略去量
            omitted = omitted.saturating_add(needed as u64);
            continue;
        }
        if separator == 1 {
            text.push('\n');
        }
        text.push_str(item);
    }
    (text, omitted)
}

fn read_u32(data: &[u8], at: usize) -> Option<u32> {
    let bytes = data.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// MUTF-8 编码（测试构造用）。
    fn mutf8(text: &str) -> Vec<u8> {
        let mut out = Vec::new();
        for ch in text.chars() {
            let code = ch as u32;
            if code == 0 {
                out.extend_from_slice(&[0xC0, 0x80]);
            } else if code < 0x80 {
                out.push(code as u8);
            } else if code < 0x800 {
                out.push(0xC0 | (code >> 6) as u8);
                out.push(0x80 | (code & 0x3F) as u8);
            } else if code < 0x10000 {
                out.push(0xE0 | (code >> 12) as u8);
                out.push(0x80 | ((code >> 6) & 0x3F) as u8);
                out.push(0x80 | (code & 0x3F) as u8);
            } else {
                let value = code - 0x10000;
                let high = 0xD800 + (value >> 10);
                let low = 0xDC00 + (value & 0x3FF);
                for unit in [high, low] {
                    out.push(0xE0 | (unit >> 12) as u8);
                    out.push(0x80 | ((unit >> 6) & 0x3F) as u8);
                    out.push(0x80 | (unit & 0x3F) as u8);
                }
            }
        }
        out
    }

    fn uleb128(mut value: u32) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            let mut byte = (value & 0x7F) as u8;
            value >>= 7;
            if value != 0 {
                byte |= 0x80;
            }
            out.push(byte);
            if value == 0 {
                break;
            }
        }
        out
    }

    /// 构造一个只有头与字符串表的 DEX。
    pub(crate) fn build(strings: &[&str]) -> Vec<u8> {
        let mut data = vec![0_u8; 0x70];
        data[..8].copy_from_slice(b"dex\n035\0");
        let ids_off = 0x70usize;
        let ids_len = strings.len() * 4;
        let mut string_data = Vec::new();
        let mut offsets = Vec::new();
        for text in strings {
            offsets.push((ids_off + ids_len + string_data.len()) as u32);
            let encoded = mutf8(text);
            string_data.extend_from_slice(&uleb128(text.encode_utf16().count() as u32));
            string_data.extend_from_slice(&encoded);
            string_data.push(0);
        }
        let file_size = ids_off + ids_len + string_data.len();
        data[0x20..0x24].copy_from_slice(&(file_size as u32).to_le_bytes());
        data[0x24..0x28].copy_from_slice(&0x70_u32.to_le_bytes());
        data[0x28..0x2C].copy_from_slice(&0x1234_5678_u32.to_le_bytes());
        data[0x38..0x3C].copy_from_slice(&(strings.len() as u32).to_le_bytes());
        data[0x3C..0x40].copy_from_slice(&(ids_off as u32).to_le_bytes());
        data.resize(file_size, 0);
        for (index, offset) in offsets.iter().enumerate() {
            let at = ids_off + index * 4;
            data[at..at + 4].copy_from_slice(&offset.to_le_bytes());
        }
        let data_start = ids_off + ids_len;
        data[data_start..data_start + string_data.len()].copy_from_slice(&string_data);
        data
    }

    // REQ: PRS-014（DEX 字符串表：MUTF-8、代理对、去重与类名前缀）
    #[test]
    fn prs_014_dex_string_table_reads_mutf8_and_class_prefixes() {
        let dex = build(&[
            "hello",
            "示例",
            "Lcom/example/sdk/Foo;",
            "Lcom/example/sdk/Bar;",
            "Landroid/app/Activity;",
            "Ljava/lang/String;",
            "emoji \u{1F600}",
            "hello",
        ]);
        let parsed = parse(&dex).expect("DEX");
        assert!(!parsed.partial);
        assert_eq!(
            parsed.strings,
            vec![
                "hello",
                "示例",
                "Lcom/example/sdk/Foo;",
                "Lcom/example/sdk/Bar;",
                "Landroid/app/Activity;",
                "Ljava/lang/String;",
                "emoji \u{1F600}",
            ]
        );
        assert_eq!(
            class_prefixes(&parsed.strings),
            vec![
                "com.example.sdk".to_owned(),
                "android.app".to_owned(),
                "java.lang".to_owned(),
            ]
        );
    }

    // REQ: PRS-014（字符串段至多 4 KiB）
    #[test]
    fn prs_014_dex_string_segment_is_capped() {
        let strings: Vec<String> = (0..1000)
            .map(|index| format!("string-{index:04}-{}", "x".repeat(20)))
            .collect();
        let (text, omitted) = strings_segment(&strings);
        assert!(text.len() <= STRING_SEGMENT_MAX);
        assert!(omitted > 0);
        // 去重后的重复项只出现一次
        let (text, _) = strings_segment(&["a".to_owned(), "a".to_owned(), "b".to_owned()]);
        assert_eq!(text, "a\nb");
    }

    // REQ: PRS-014（畸形与截断的 DEX 不 panic）
    #[test]
    fn prs_014_malformed_dex_is_rejected_without_panicking() {
        let good = build(&["hello", "Lcom/example/Foo;"]);
        for cut in 0..good.len() {
            let _ = parse(&good[..cut]);
        }
        for index in 0..good.len().min(200) {
            let mut broken = good.clone();
            broken[index] ^= 0xFF;
            let _ = parse(&broken);
        }
        assert!(parse(b"not a dex").is_none());
    }
}
