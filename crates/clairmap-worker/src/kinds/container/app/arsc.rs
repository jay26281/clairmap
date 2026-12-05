//! `resources.arsc` 的字符串资源读取（ADR-0036 D70 第 3 点）：自写 `ResTable` 的最小解码，只取字符串部分。
//!
//! 结构：文件头（`RES_TABLE_TYPE`，0x0002）之后是全局字符串池（0x0001）、若干包（0x0200）；包内有类型字符串池、
//! 键字符串池与若干类型块（0x0201）。每个类型块带一份配置（默认、`zh`、`zh-rCN` 等），条目值是全局字符串池的下标。
//!
//! 输出（D70）：字符串资源一个 `key_value`，键 `res/string/<名>`；默认配置之外，`zh` 系配置里与默认不同的值另按
//! `res/string/<名>@zh` 输出（同一份键带语言后缀，避免同一键出现两个块）。清单里的 `@string/…` 与 `@0x7f…` 引用据此还原。
//!
//! 所有计数、偏移按输入长度核对；畸形输入返回已解出的部分，`partial` 为真，不 panic。

use std::collections::{BTreeMap, HashMap};

use super::axml;

/// 解析结果。
#[derive(Default)]
pub(crate) struct Resources {
    /// 默认配置下的字符串资源：名 → 值。
    pub(crate) strings: BTreeMap<String, String>,
    /// `zh` 系配置里与默认不同的值：（名，语言，值）。
    pub(crate) zh_variants: Vec<(String, String, String)>,
    /// 资源 ID → 默认配置下的字符串值（`@0x7f…` 引用用）。
    by_id: HashMap<u32, String>,
    /// 有一部分内容没能解码。
    pub(crate) partial: bool,
}

impl Resources {
    /// 能不能解析这个引用；不是字符串引用或查不到时返回 `None`（调用方保留原文）。
    pub(crate) fn resolve(&self, value: &str) -> Option<String> {
        let rest = value.strip_prefix('@')?;
        if let Some(name) = rest.strip_prefix("string/") {
            return self.strings.get(name).cloned();
        }
        if let Some(hex) = rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X")) {
            let id = u32::from_str_radix(hex, 16).ok()?;
            return self.by_id.get(&id).cloned();
        }
        None
    }
}

/// 解析一份 `resources.arsc`。
pub(crate) fn parse(bytes: &[u8]) -> Resources {
    let mut resources = Resources::default();
    let Some(header) = read_u16(bytes, 2) else {
        resources.partial = true;
        return resources;
    };
    let header = usize::from(header);
    let Some(size) = read_u32(bytes, 4).and_then(|value| usize::try_from(value).ok()) else {
        resources.partial = true;
        return resources;
    };
    if header < 12 || size < header {
        resources.partial = true;
        return resources;
    }
    let end = size.min(bytes.len());
    if size > bytes.len() {
        resources.partial = true;
    }
    let mut pos = header;
    let mut global: Option<Vec<String>> = None;
    let mut packages = Vec::new();
    while let Some(chunk_end) = chunk_end(bytes, pos, end) {
        let chunk_type = read_u16(bytes, pos).unwrap_or(0);
        let chunk = &bytes[pos..chunk_end];
        match chunk_type {
            0x0001 => match axml::decode_string_pool(chunk) {
                Some((strings, partial)) => {
                    resources.partial |= partial;
                    global = Some(strings);
                }
                None => resources.partial = true,
            },
            0x0200 => packages.push((pos, chunk_end)),
            _ => {}
        }
        pos = chunk_end;
    }
    let Some(global) = global else {
        resources.partial = true;
        return resources;
    };
    for (start, end) in packages {
        parse_package(bytes, start, end, &global, &mut resources);
    }
    // 类型块的出现顺序不保证缺省配置在前：收尾时去掉与缺省值相同的 zh 项
    resources
        .zh_variants
        .retain(|(name, _, value)| resources.strings.get(name) != Some(value));
    resources
}

/// 一个包的解析。
fn parse_package(
    bytes: &[u8],
    start: usize,
    end: usize,
    global: &[String],
    resources: &mut Resources,
) {
    let Some(chunk) = bytes.get(start..end) else {
        resources.partial = true;
        return;
    };
    let Some(header) = read_u16(chunk, 2).map(usize::from) else {
        resources.partial = true;
        return;
    };
    if header < 284 || header > chunk.len() {
        resources.partial = true;
        return;
    }
    let Some(package_id) = read_u32(chunk, 8) else {
        resources.partial = true;
        return;
    };
    let (Some(type_strings), Some(key_strings)) = (
        read_u32(chunk, 268).and_then(|offset| usize::try_from(offset).ok()),
        read_u32(chunk, 276).and_then(|offset| usize::try_from(offset).ok()),
    ) else {
        resources.partial = true;
        return;
    };
    let type_pool = chunk
        .get(type_strings..)
        .and_then(|rest| chunk_from_start(rest, type_strings))
        .and_then(|pool| axml::decode_string_pool(pool).map(|(strings, _)| strings));
    let key_pool = chunk
        .get(key_strings..)
        .and_then(|rest| chunk_from_start(rest, key_strings))
        .and_then(|pool| axml::decode_string_pool(pool).map(|(strings, _)| strings));
    let (Some(type_pool), Some(key_pool)) = (type_pool, key_pool) else {
        resources.partial = true;
        return;
    };
    // 类型块是包的子块，从包头的 headerSize 开始
    let mut pos = header;
    while let Some(chunk_end) = chunk_end(chunk, pos, chunk.len()) {
        let chunk_type = read_u16(chunk, pos).unwrap_or(0);
        if chunk_type == 0x0201 {
            parse_type_chunk(
                &chunk[pos..chunk_end],
                package_id,
                &type_pool,
                &key_pool,
                global,
                resources,
            );
        }
        pos = chunk_end;
    }
}

/// 从一个偏移处取后续的字符串池块：先读块大小，再切出完整块。
fn chunk_from_start(rest: &[u8], _offset: usize) -> Option<&[u8]> {
    let size = usize::try_from(read_u32(rest, 4)?).ok()?;
    if size < 8 {
        return None;
    }
    rest.get(..size)
}

/// 一个类型块（一种资源类型的一份配置）。
fn parse_type_chunk(
    chunk: &[u8],
    package_id: u32,
    type_pool: &[String],
    key_pool: &[String],
    global: &[String],
    resources: &mut Resources,
) {
    let Some(header) = read_u16(chunk, 2).map(usize::from) else {
        resources.partial = true;
        return;
    };
    let Some(type_id) = chunk.get(8).copied() else {
        resources.partial = true;
        return;
    };
    let (Some(entry_count), Some(entries_start)) = (
        read_u32(chunk, 12),
        read_u32(chunk, 16).and_then(|value| usize::try_from(value).ok()),
    ) else {
        resources.partial = true;
        return;
    };
    if header < 24 || header > chunk.len() {
        resources.partial = true;
        return;
    }
    let type_name = usize::from(type_id)
        .checked_sub(1)
        .and_then(|index| type_pool.get(index))
        .map(String::as_str)
        .unwrap_or("");
    if type_name != "string" {
        return;
    }
    let language = config_language(chunk, 20);
    let offsets_at = header;
    for index in 0..entry_count {
        let Some(offset) = read_u32(
            chunk,
            offsets_at.saturating_add(
                usize::try_from(index)
                    .unwrap_or(usize::MAX)
                    .saturating_mul(4),
            ),
        ) else {
            resources.partial = true;
            break;
        };
        if offset == u32::MAX {
            continue;
        }
        let Some(entry_at) =
            entries_start.checked_add(usize::try_from(offset).unwrap_or(usize::MAX))
        else {
            resources.partial = true;
            continue;
        };
        let Some(entry) = chunk.get(entry_at..) else {
            resources.partial = true;
            continue;
        };
        let Some(entry_size) = read_u16(entry, 0) else {
            resources.partial = true;
            continue;
        };
        let Some(flags) = read_u16(entry, 2) else {
            resources.partial = true;
            continue;
        };
        if flags & 0x0001 != 0 {
            // 复杂条目（bag / 样式），字符串资源不会是
            continue;
        }
        let Some(key_index) = read_u32(entry, 4) else {
            resources.partial = true;
            continue;
        };
        let value_at = usize::from(entry_size.max(8));
        let (Some(data_type), Some(data)) = (
            entry.get(value_at + 3).copied(),
            read_u32(entry, value_at + 4),
        ) else {
            resources.partial = true;
            continue;
        };
        if data_type != 0x03 {
            continue;
        }
        let Some(value) = global.get(usize::try_from(data).unwrap_or(usize::MAX)) else {
            continue;
        };
        let Some(name) = key_pool.get(usize::try_from(key_index).unwrap_or(usize::MAX)) else {
            continue;
        };
        let resource_id = (package_id << 24) | (u32::from(type_id) << 16) | index;
        if language.is_empty() {
            resources
                .strings
                .entry(name.clone())
                .or_insert_with(|| value.clone());
            resources
                .by_id
                .entry(resource_id)
                .or_insert_with(|| value.clone());
        } else if language.starts_with("zh") {
            let default = resources.strings.get(name);
            if default != Some(value) {
                resources
                    .zh_variants
                    .push((name.clone(), language.clone(), value.clone()));
            }
        }
    }
}

/// 配置的语言代码：`ResTable_config` 的 language 在配置块偏移 8 的两个字节。`zh` 是 ASCII，三字母代码的打包形式不认。
fn config_language(chunk: &[u8], config_at: usize) -> String {
    let Some(language) = chunk.get(config_at + 8..config_at + 10) else {
        return String::new();
    };
    if language == [0, 0] {
        return String::new();
    }
    let bytes = if language[0] & 0x80 != 0 {
        // 三字母语言代码的打包形式（如 "fil"）：不当作 zh，返回空
        return String::new();
    } else {
        language
    };
    String::from_utf8_lossy(bytes)
        .trim_end_matches('\0')
        .to_ascii_lowercase()
}

/// 从 `pos` 起读一个块的长度；块头不完整、长度越界时返回 `None`。
fn chunk_end(bytes: &[u8], pos: usize, end: usize) -> Option<usize> {
    if pos.checked_add(8)? > end {
        return None;
    }
    let header = usize::from(read_u16(bytes, pos + 2)?);
    let size = usize::try_from(read_u32(bytes, pos + 4)?).ok()?;
    if size < 8 || header < 8 || header > size {
        return None;
    }
    let chunk_end = pos.checked_add(size)?;
    if chunk_end > end {
        return None;
    }
    Some(chunk_end)
}

fn read_u16(data: &[u8], at: usize) -> Option<u16> {
    let bytes = data.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn read_u32(data: &[u8], at: usize) -> Option<u32> {
    let bytes = data.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// 构造一份最小的 `resources.arsc`：全局池、一个包、`string` 类型的默认与 zh 两份配置。
    pub(crate) fn build() -> Vec<u8> {
        // 全局字符串池
        let global = pool(&["app_name", "示例应用", "备用名"]);
        // 类型池与键池
        let type_pool = pool(&["string"]);
        let key_pool = pool(&["app_name"]);
        let mut package = Vec::new();
        let header_size = 288usize;
        let type_offset = header_size;
        let key_offset = header_size + type_pool.len();
        let type_chunk_default = type_chunk("", 1);
        let type_chunk_zh = type_chunk("zh", 2);
        let package_size = header_size
            + type_pool.len()
            + key_pool.len()
            + type_chunk_default.len()
            + type_chunk_zh.len();
        package.extend_from_slice(&0x0200_u16.to_le_bytes());
        package.extend_from_slice(&(header_size as u16).to_le_bytes());
        package.extend_from_slice(&(package_size as u32).to_le_bytes());
        package.extend_from_slice(&0x7F_u32.to_le_bytes()); // package id
        let mut name = [0_u8; 256];
        for (index, unit) in "com.example".encode_utf16().enumerate() {
            name[index * 2..index * 2 + 2].copy_from_slice(&unit.to_le_bytes());
        }
        package.extend_from_slice(&name);
        package.extend_from_slice(&(type_offset as u32).to_le_bytes());
        package.extend_from_slice(&0_u32.to_le_bytes()); // lastPublicType
        package.extend_from_slice(&(key_offset as u32).to_le_bytes());
        package.extend_from_slice(&0_u32.to_le_bytes()); // lastPublicKey
        package.extend_from_slice(&0_u32.to_le_bytes()); // typeIdOffset
        assert_eq!(package.len(), header_size);
        package.extend_from_slice(&type_pool);
        package.extend_from_slice(&key_pool);
        package.extend_from_slice(&type_chunk_default);
        package.extend_from_slice(&type_chunk_zh);
        let mut out = Vec::new();
        out.extend_from_slice(&0x0002_u16.to_le_bytes());
        out.extend_from_slice(&12_u16.to_le_bytes());
        out.extend_from_slice(&((12 + global.len() + package.len()) as u32).to_le_bytes());
        out.extend_from_slice(&1_u32.to_le_bytes()); // packageCount
        out.extend_from_slice(&global);
        out.extend_from_slice(&package);
        out
    }

    /// 一个类型块：一个 `string` 条目，值是全局池的 `value_index`。
    fn type_chunk(language: &str, value_index: u32) -> Vec<u8> {
        let config_size = 64usize;
        let header_size = 20 + config_size;
        let entry_count = 1u32;
        let entries_start = header_size + 4; // 一个偏移
        let entry = {
            let mut entry = Vec::new();
            entry.extend_from_slice(&8_u16.to_le_bytes()); // size
            entry.extend_from_slice(&0_u16.to_le_bytes()); // flags
            entry.extend_from_slice(&0_u32.to_le_bytes()); // key = app_name
            entry.extend_from_slice(&8_u16.to_le_bytes()); // Res_value size
            entry.push(0);
            entry.push(0x03); // TYPE_STRING
            entry.extend_from_slice(&value_index.to_le_bytes());
            entry
        };
        let size = entries_start + entry.len();
        let mut chunk = Vec::with_capacity(size);
        chunk.extend_from_slice(&0x0201_u16.to_le_bytes());
        chunk.extend_from_slice(&(header_size as u16).to_le_bytes());
        chunk.extend_from_slice(&(size as u32).to_le_bytes());
        chunk.push(1); // type id（string）
        chunk.push(0); // flags
        chunk.extend_from_slice(&0_u16.to_le_bytes());
        chunk.extend_from_slice(&entry_count.to_le_bytes());
        chunk.extend_from_slice(&(entries_start as u32).to_le_bytes());
        let mut config = vec![0_u8; config_size];
        config[0..4].copy_from_slice(&(config_size as u32).to_le_bytes());
        if !language.is_empty() {
            config[8..10].copy_from_slice(language.as_bytes());
        }
        chunk.extend_from_slice(&config);
        assert_eq!(chunk.len(), header_size);
        chunk.extend_from_slice(&0_u32.to_le_bytes()); // entry offset
        chunk.extend_from_slice(&entry);
        chunk
    }

    /// UTF-8 字符串池块（测试构造用）。
    fn pool(values: &[&str]) -> Vec<u8> {
        let mut data = Vec::new();
        let mut offsets = Vec::new();
        for text in values {
            offsets.push(data.len() as u32);
            data.push(text.len() as u8);
            data.push(text.len() as u8);
            data.extend_from_slice(text.as_bytes());
            data.push(0);
        }
        while data.len() % 4 != 0 {
            data.push(0);
        }
        let header = 28usize;
        let strings_start = header + offsets.len() * 4;
        let size = strings_start + data.len();
        let mut out = Vec::new();
        out.extend_from_slice(&0x0001_u16.to_le_bytes());
        out.extend_from_slice(&(header as u16).to_le_bytes());
        out.extend_from_slice(&(size as u32).to_le_bytes());
        out.extend_from_slice(&(offsets.len() as u32).to_le_bytes());
        out.extend_from_slice(&0_u32.to_le_bytes());
        out.extend_from_slice(&0x100_u32.to_le_bytes());
        out.extend_from_slice(&(strings_start as u32).to_le_bytes());
        out.extend_from_slice(&0_u32.to_le_bytes());
        for offset in offsets {
            out.extend_from_slice(&offset.to_le_bytes());
        }
        out.extend_from_slice(&data);
        out
    }

    // REQ: PRS-014（resources.arsc：默认与 zh 配置的字符串资源、@string 引用还原）
    #[test]
    fn prs_014_arsc_reads_default_and_zh_string_resources() {
        let resources = parse(&build());
        assert!(!resources.partial);
        assert_eq!(
            resources.strings.get("app_name").map(String::as_str),
            Some("示例应用")
        );
        assert_eq!(
            resources.resolve("@string/app_name").as_deref(),
            Some("示例应用")
        );
        assert_eq!(
            resources.resolve("@0x7f010000").as_deref(),
            Some("示例应用")
        );
        assert_eq!(
            resources.zh_variants,
            vec![("app_name".to_owned(), "zh".to_owned(), "备用名".to_owned())]
        );
    }

    // REQ: PRS-014（畸形的 arsc 不 panic）
    #[test]
    fn prs_014_malformed_arsc_is_rejected_without_panicking() {
        let good = build();
        for cut in 0..good.len() {
            let resources = parse(&good[..cut]);
            assert!(resources.strings.is_empty() || resources.partial);
        }
        for index in [0, 4, 8, 12, 60, 300, good.len() / 2] {
            let mut broken = good.clone();
            broken[index] ^= 0xFF;
            let resources = parse(&broken);
            let _ = resources.resolve("@string/app_name");
        }
    }
}
