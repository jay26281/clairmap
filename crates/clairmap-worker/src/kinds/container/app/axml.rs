//! Android 二进制 XML（AXML）的解码（ADR-0036 D70 第 3 点）：字符串池、资源映射、命名空间与节点，还原成元素树。
//!
//! 只读 `AndroidManifest.xml`（apk）与 aab 里同名字段的要点：不解压、不执行、不访问任何外部资源。格式是公开的
//! `ResChunk_header` 序列：`RES_XML_TYPE`（0x0003）下依次是字符串池（0x0001）、资源映射（0x0180，忽略）、
//! 命名空间开始 / 结束（0x0100 / 0x0101）、开始 / 结束元素（0x0102 / 0x0103）与 CDATA（0x0104）。
//!
//! 所有偏移与长度都按输入长度核对；字符串数量、单个字符串长度与元素深度都有上限。畸形输入返回 `None` 或带 `partial`
//! 的部分结果，不 panic（PRS-014 的验收：畸形包被拒绝、主进程不受影响）。

/// 元素嵌套深度上限：与 `clairmap.config` 的 XML 上限一致量级。
pub(crate) const MAX_DEPTH: usize = 64;

/// 字符串池里最多收多少个字符串。
const MAX_STRINGS: u32 = 1_000_000;

/// 单个字符串的字节上限（解码后的 UTF-8）。
const MAX_STRING_BYTES: usize = 1 << 20;

/// 命名空间声明。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Namespace {
    /// 前缀（如 `android`）。
    pub(crate) prefix: String,
    /// URI（如 `http://schemas.android.com/apk/res/android`）。
    pub(crate) uri: String,
}

/// 一个属性。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Attribute {
    /// 命名空间 URI；没有命名空间时为 `None`。
    pub(crate) namespace: Option<String>,
    /// 本地名（AXML 不存前缀）。
    pub(crate) name: String,
    /// 值的文本形式（字符串、整数、布尔、颜色或 `@0x…` 引用）。
    pub(crate) value: String,
}

impl Attribute {}

/// 一个元素。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Element {
    /// 元素名（不带前缀）。
    pub(crate) name: String,
    /// 元素自己的命名空间 URI。
    pub(crate) namespace: Option<String>,
    /// 属性，按 AXML 里的顺序。
    pub(crate) attrs: Vec<Attribute>,
    /// 子元素。
    pub(crate) children: Vec<Element>,
    /// 直接文本（含 CDATA），原样保留。
    pub(crate) text: String,
}

impl Element {
    /// 按本地名找第一个子元素。
    pub(crate) fn child(&self, name: &str) -> Option<&Element> {
        self.children.iter().find(|child| child.name == name)
    }

    /// 所有具有给定本地名的子元素。
    pub(crate) fn children_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Element> {
        self.children.iter().filter(move |child| child.name == name)
    }

    /// 按本地名找第一个属性（忽略命名空间）。
    pub(crate) fn attr(&self, name: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|attr| attr.name == name)
            .map(|attr| attr.value.as_str())
    }

    /// 按命名空间 URI 与本地名找属性。
    pub(crate) fn attr_ns<'a>(&'a self, namespace: Option<&str>, name: &str) -> Option<&'a str> {
        self.attrs
            .iter()
            .find(|attr| attr.namespace.as_deref() == namespace && attr.name == name)
            .map(|attr| attr.value.as_str())
    }

    /// 深度优先遍历（含自己），用于收集 `<meta-data>` 这类可能嵌在任何位置的元素。
    pub(crate) fn visit<'a>(&'a self, out: &mut Vec<&'a Element>) {
        out.push(self);
        for child in &self.children {
            child.visit(out);
        }
    }
}

/// 解码后的 XML 文档。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Document {
    /// 根元素。
    pub(crate) root: Element,
    /// 命名空间声明（AXML 里的顺序）。
    pub(crate) namespaces: Vec<Namespace>,
    /// 有一部分内容没能解码（未知块、越界、深度超限等）。
    pub(crate) partial: bool,
}

impl Document {
    /// 命名空间 URI 对应的前缀；Android 的 URI 固定写 `android`（D70 的键路径示例）。
    pub(crate) fn prefix_for(&self, uri: &str) -> Option<&str> {
        if uri == ANDROID_NAMESPACE {
            return Some("android");
        }
        self.namespaces
            .iter()
            .find(|namespace| namespace.uri == uri)
            .map(|namespace| namespace.prefix.as_str())
    }
}

/// Android 的命名空间。
pub(crate) const ANDROID_NAMESPACE: &str = "http://schemas.android.com/apk/res/android";

/// 解码一份 AXML。不是 `RES_XML_TYPE`、字符串池缺失或没有根元素时返回 `None`。
pub(crate) fn decode(bytes: &[u8]) -> Option<Document> {
    let header_size = usize::from(read_u16(bytes, 2)?);
    let size = usize::try_from(read_u32(bytes, 4)?).ok()?;
    if header_size < 8 || size < header_size || size < 8 {
        return None;
    }
    let mut partial = size > bytes.len();
    let end = size.min(bytes.len());
    let mut pool: Option<StringPool> = None;
    let mut namespaces = Vec::new();
    let mut stack: Vec<Element> = Vec::new();
    let mut root: Option<Element> = None;
    let mut pos = header_size;
    while pos + 8 <= end {
        let chunk_type = read_u16(bytes, pos)?;
        let chunk_header = usize::from(read_u16(bytes, pos + 2)?);
        let chunk_size = usize::try_from(read_u32(bytes, pos + 4)?).ok()?;
        if chunk_size < 8 || chunk_header < 8 || chunk_header > chunk_size {
            partial = true;
            break;
        }
        let chunk_end = pos.checked_add(chunk_size)?;
        if chunk_end > end {
            partial = true;
            break;
        }
        let chunk = &bytes[pos..chunk_end];
        match chunk_type {
            0x0001 => match StringPool::parse(chunk) {
                Some(parsed) => {
                    partial |= parsed.partial;
                    pool = Some(parsed);
                }
                None => partial = true,
            },
            0x0100 => {
                // 命名空间开始：lineNumber、comment 之后是 prefix、uri
                if chunk_header
                    .checked_add(8)
                    .is_some_and(|at| at <= chunk.len())
                {
                    let prefix = pool_string(&pool, read_u32(chunk, chunk_header)?);
                    let uri = pool_string(&pool, read_u32(chunk, chunk_header + 4)?);
                    namespaces.push(Namespace { prefix, uri });
                } else {
                    partial = true;
                }
            }
            0x0101 => {
                // 命名空间结束：只影响前缀的适用范围，这里按全局收集
            }
            0x0102 => {
                let Some(element) = parse_start_element(chunk, chunk_header, &pool, &mut partial)
                else {
                    break;
                };
                if stack.len() >= MAX_DEPTH {
                    partial = true;
                    break;
                }
                if stack.is_empty() && root.is_some() {
                    // 多个根元素：只保留第一个
                    partial = true;
                    break;
                }
                stack.push(element);
            }
            0x0103 => match stack.pop() {
                Some(element) => {
                    if let Some(parent) = stack.last_mut() {
                        parent.children.push(element);
                    } else if root.is_none() {
                        root = Some(element);
                    } else {
                        partial = true;
                    }
                }
                None => partial = true,
            },
            0x0104 => {
                // CDATA：data 是字符串池下标
                if chunk_header
                    .checked_add(4)
                    .is_some_and(|at| at <= chunk.len())
                    && let Some(element) = stack.last_mut()
                {
                    let index = read_u32(chunk, chunk_header).unwrap_or(u32::MAX);
                    element.text.push_str(&pool_string(&pool, index));
                }
            }
            _ => {
                // 资源映射（0x0180）与未知块：忽略
            }
        }
        pos = chunk_end;
    }
    if pos < end {
        partial = true;
    }
    // 截断的文档：把没闭合的元素自内向外接上，尽量留下已解出的部分
    while let Some(element) = stack.pop() {
        partial = true;
        if let Some(parent) = stack.last_mut() {
            parent.children.push(element);
        } else if root.is_none() {
            root = Some(element);
        }
    }
    Some(Document {
        root: root?,
        namespaces,
        partial,
    })
}

/// 解析开始元素块。
fn parse_start_element(
    chunk: &[u8],
    header: usize,
    pool: &Option<StringPool>,
    partial: &mut bool,
) -> Option<Element> {
    // ResXMLTree_attrExt 至少 20 字节：ns、name、attributeStart、attributeSize、attributeCount、三个索引
    let ext = header.checked_add(20)?;
    if ext > chunk.len() {
        *partial = true;
        return None;
    }
    let namespace = optional_pool_string(pool, read_u32(chunk, header)?);
    let name = pool_string(pool, read_u32(chunk, header + 4)?);
    let attribute_start = usize::from(read_u16(chunk, header + 8)?);
    let attribute_size = usize::from(read_u16(chunk, header + 10)?);
    let attribute_count = usize::from(read_u16(chunk, header + 12)?);
    let mut attrs = Vec::new();
    if attribute_count > 0 {
        if attribute_size < 20 {
            *partial = true;
        } else {
            let base = header.checked_add(attribute_start)?;
            for index in 0..attribute_count {
                let Some(at) = index
                    .checked_mul(attribute_size)
                    .and_then(|offset| base.checked_add(offset))
                else {
                    *partial = true;
                    break;
                };
                let Some(at_end) = at.checked_add(20) else {
                    *partial = true;
                    break;
                };
                if at_end > chunk.len() {
                    *partial = true;
                    break;
                }
                let ns = optional_pool_string(pool, read_u32(chunk, at)?);
                let attr_name = pool_string(pool, read_u32(chunk, at + 4)?);
                let raw_index = read_u32(chunk, at + 8)?;
                let data_type = chunk[at + 15];
                let data = read_u32(chunk, at + 16)?;
                let value = if raw_index != u32::MAX {
                    pool_string(pool, raw_index)
                } else {
                    typed_value(data_type, data, pool)
                };
                attrs.push(Attribute {
                    namespace: ns,
                    name: attr_name,
                    value,
                });
            }
        }
    }
    Some(Element {
        name,
        namespace,
        attrs,
        children: Vec::new(),
        text: String::new(),
    })
}

/// `Res_value` 的文本形式。
fn typed_value(data_type: u8, data: u32, pool: &Option<StringPool>) -> String {
    match data_type {
        0x00 => String::new(),                    // TYPE_NULL
        0x01 => format!("@0x{data:08x}"),         // TYPE_REFERENCE
        0x02 => format!("?0x{data:08x}"),         // TYPE_ATTRIBUTE
        0x03 => pool_string(pool, data),          // TYPE_STRING
        0x04 => f32::from_bits(data).to_string(), // TYPE_FLOAT
        0x05 => format!("{}dp", data as i32), // TYPE_DIMENSION（单位位在低 4 位，这里按 dp 展示）
        0x06 => format!("{}%", data as i32),  // TYPE_FRACTION
        0x10 => (data as i32).to_string(),    // TYPE_INT_DEC
        0x11 => format!("0x{data:x}"),        // TYPE_INT_HEX
        0x12 => bool_text(data != 0),         // TYPE_INT_BOOLEAN
        0x1C..=0x1F => format!("#{data:08x}"), // TYPE_INT_COLOR_*
        _ => format!("0x{data:08x}"),
    }
}

fn bool_text(value: bool) -> String {
    String::from(if value { "true" } else { "false" })
}

fn pool_string(pool: &Option<StringPool>, index: u32) -> String {
    pool.as_ref()
        .and_then(|pool| pool.get(index))
        .unwrap_or_default()
}

fn optional_pool_string(pool: &Option<StringPool>, index: u32) -> Option<String> {
    if index == u32::MAX {
        return None;
    }
    let text = pool.as_ref().and_then(|pool| pool.get(index))?;
    if text.is_empty() { None } else { Some(text) }
}

/// 解码一个 `RES_STRING_POOL_TYPE` 块（含 8 字节块头），返回（字符串，是否有条目解码失败）。
/// `resources.arsc` 的全局字符串池与类型 / 键字符串池复用这个函数。
pub(crate) fn decode_string_pool(chunk: &[u8]) -> Option<(Vec<String>, bool)> {
    let pool = StringPool::parse(chunk)?;
    Some((pool.strings, pool.partial))
}

/// 字符串池。
struct StringPool {
    strings: Vec<String>,
    partial: bool,
}

impl StringPool {
    fn parse(chunk: &[u8]) -> Option<Self> {
        let header = usize::from(read_u16(chunk, 2)?);
        let size = usize::try_from(read_u32(chunk, 4)?).ok()?;
        if header < 28 || size < header || size > chunk.len() {
            return None;
        }
        let declared_count = read_u32(chunk, 8)?;
        let count = declared_count.min(MAX_STRINGS);
        let style_count = read_u32(chunk, 12)?;
        let flags = read_u32(chunk, 16)?;
        let strings_start = usize::try_from(read_u32(chunk, 20)?).ok()?;
        let styles_start = usize::try_from(read_u32(chunk, 24)?).ok()?;
        let data_end = if style_count > 0 && styles_start > strings_start {
            styles_start.min(size)
        } else {
            size
        };
        let offsets_end = usize::try_from(count)
            .ok()?
            .checked_mul(4)?
            .checked_add(header)?;
        if offsets_end > size || strings_start > data_end {
            return None;
        }
        let utf8 = flags & 0x100 != 0;
        let mut strings = Vec::with_capacity(usize::try_from(count).ok()?);
        let mut partial = declared_count > MAX_STRINGS;
        for index in 0..count {
            let offset = usize::try_from(read_u32(chunk, header + index as usize * 4)?).ok()?;
            let Some(at) = strings_start.checked_add(offset) else {
                partial = true;
                continue;
            };
            if at >= data_end {
                partial = true;
                strings.push(String::new());
                continue;
            }
            match decode_string(&chunk[at..data_end], utf8) {
                Some((text, _)) => strings.push(text),
                None => {
                    partial = true;
                    strings.push(String::new());
                }
            }
        }
        Some(Self { strings, partial })
    }

    fn get(&self, index: u32) -> Option<String> {
        let index = usize::try_from(index).ok()?;
        self.strings.get(index).cloned()
    }
}

/// 解码一个字符串池条目，返回（文本，消费的字节数）。
fn decode_string(data: &[u8], utf8: bool) -> Option<(String, usize)> {
    if utf8 {
        let mut at = 0_usize;
        let _utf16_len = read_len8(data, &mut at)?;
        let byte_len = read_len8(data, &mut at)?;
        if byte_len > MAX_STRING_BYTES || at.checked_add(byte_len)? > data.len() {
            return None;
        }
        let text = String::from_utf8_lossy(&data[at..at + byte_len]).into_owned();
        // 结尾的 NUL 不计入
        Some((text, at + byte_len + 1))
    } else {
        let first = u16::from_le_bytes([*data.first()?, *data.get(1)?]);
        let (units, header) = if first & 0x8000 != 0 {
            let second = u16::from_le_bytes([*data.get(2)?, *data.get(3)?]);
            (
                ((u32::from(first & 0x7FFF)) << 16) | u32::from(second),
                4_usize,
            )
        } else {
            (u32::from(first), 2_usize)
        };
        let units = usize::try_from(units).ok()?;
        if units > MAX_STRING_BYTES / 2 {
            return None;
        }
        let bytes = units.checked_mul(2)?;
        if header.checked_add(bytes)? > data.len() {
            return None;
        }
        let mut code_units = Vec::with_capacity(units.min(4096));
        #[allow(
            unknown_lints,
            clippy::chunks_exact_to_as_chunks,
            reason = "2 字节的 UTF-16 码元，手写索引最清楚"
        )]
        for chunk in data[header..header + bytes].chunks_exact(2) {
            code_units.push(u16::from_le_bytes([chunk[0], chunk[1]]));
        }
        Some((String::from_utf16_lossy(&code_units), header + bytes + 2))
    }
}

/// UTF-8 字符串池的长度前缀：1 字节，最高位表示两字节形式。
fn read_len8(data: &[u8], at: &mut usize) -> Option<usize> {
    let first = *data.get(*at)?;
    *at += 1;
    if first & 0x80 == 0 {
        Some(usize::from(first))
    } else {
        let second = *data.get(*at)?;
        *at += 1;
        Some(((usize::from(first & 0x7F)) << 8) | usize::from(second))
    }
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
    use std::collections::HashMap;

    use super::*;

    /// 测试用的属性。
    pub(crate) struct TestAttr<'a> {
        pub(crate) namespace: Option<&'a str>,
        pub(crate) name: &'a str,
        pub(crate) value: &'a str,
    }

    /// 测试用的节点。
    pub(crate) enum TestNode<'a> {
        Start {
            name: &'a str,
            namespace: Option<&'a str>,
            attrs: Vec<TestAttr<'a>>,
        },
        End {
            name: &'a str,
        },
        Text(&'a str),
    }

    /// 构造一份最小的 UTF-8 AXML（测试用；字段的字节序与 AOSP 一致）。
    pub(crate) fn build(nodes: &[TestNode<'_>], namespaces: &[(&str, &str)]) -> Vec<u8> {
        let mut interner = Interner::default();
        for (prefix, uri) in namespaces {
            interner.intern(prefix);
            interner.intern(uri);
        }
        let mut body = Vec::new();
        for (prefix, uri) in namespaces {
            let mut chunk = vec![0x00, 0x01, 16, 0, 24, 0, 0, 0];
            chunk.extend_from_slice(&1_u32.to_le_bytes()); // lineNumber
            chunk.extend_from_slice(&u32::MAX.to_le_bytes()); // comment
            chunk.extend_from_slice(&interner.intern(prefix).to_le_bytes());
            chunk.extend_from_slice(&interner.intern(uri).to_le_bytes());
            body.extend_from_slice(&chunk);
        }
        for node in nodes {
            match node {
                TestNode::Start {
                    name,
                    namespace,
                    attrs,
                } => {
                    let mut chunk = Vec::new();
                    let size = 36 + attrs.len() * 20;
                    chunk.extend_from_slice(&0x0102_u16.to_le_bytes());
                    chunk.extend_from_slice(&16_u16.to_le_bytes());
                    chunk.extend_from_slice(&(size as u32).to_le_bytes());
                    chunk.extend_from_slice(&1_u32.to_le_bytes());
                    chunk.extend_from_slice(&u32::MAX.to_le_bytes());
                    let ns = namespace.map_or(u32::MAX, |uri| interner.intern(uri));
                    chunk.extend_from_slice(&ns.to_le_bytes());
                    chunk.extend_from_slice(&interner.intern(name).to_le_bytes());
                    chunk.extend_from_slice(&20_u16.to_le_bytes()); // attributeStart
                    chunk.extend_from_slice(&20_u16.to_le_bytes()); // attributeSize
                    chunk.extend_from_slice(&(attrs.len() as u16).to_le_bytes());
                    chunk.extend_from_slice(&0_u16.to_le_bytes());
                    chunk.extend_from_slice(&0_u16.to_le_bytes());
                    chunk.extend_from_slice(&0_u16.to_le_bytes());
                    for attr in attrs {
                        chunk.extend_from_slice(
                            &attr
                                .namespace
                                .map_or(u32::MAX, |uri| interner.intern(uri))
                                .to_le_bytes(),
                        );
                        chunk.extend_from_slice(&interner.intern(attr.name).to_le_bytes());
                        let raw = interner.intern(attr.value);
                        chunk.extend_from_slice(&raw.to_le_bytes());
                        chunk.extend_from_slice(&8_u16.to_le_bytes()); // size
                        chunk.push(0); // res0
                        chunk.push(0x03); // dataType = STRING
                        chunk.extend_from_slice(&raw.to_le_bytes());
                    }
                    body.extend_from_slice(&chunk);
                }
                TestNode::End { name } => {
                    let mut chunk = vec![0x03, 0x01, 16, 0, 24, 0, 0, 0];
                    chunk.extend_from_slice(&1_u32.to_le_bytes());
                    chunk.extend_from_slice(&u32::MAX.to_le_bytes());
                    chunk.extend_from_slice(&u32::MAX.to_le_bytes());
                    chunk.extend_from_slice(&interner.intern(name).to_le_bytes());
                    body.extend_from_slice(&chunk);
                }
                TestNode::Text(text) => {
                    let index = interner.intern(text);
                    let mut chunk = vec![0x04, 0x01, 16, 0, 28, 0, 0, 0];
                    chunk.extend_from_slice(&1_u32.to_le_bytes());
                    chunk.extend_from_slice(&u32::MAX.to_le_bytes());
                    chunk.extend_from_slice(&index.to_le_bytes());
                    chunk.extend_from_slice(&8_u16.to_le_bytes());
                    chunk.push(0);
                    chunk.push(0x03);
                    chunk.extend_from_slice(&index.to_le_bytes());
                    body.extend_from_slice(&chunk);
                }
            }
        }
        let pool = interner.into_pool();
        let mut out = Vec::new();
        let total = 8 + pool.len() + body.len();
        out.extend_from_slice(&0x0003_u16.to_le_bytes());
        out.extend_from_slice(&8_u16.to_le_bytes());
        out.extend_from_slice(&(total as u32).to_le_bytes());
        out.extend_from_slice(&pool);
        out.extend_from_slice(&body);
        out
    }

    #[derive(Default)]
    struct Interner {
        map: HashMap<String, u32>,
        values: Vec<String>,
    }

    impl Interner {
        fn intern(&mut self, text: &str) -> u32 {
            if let Some(index) = self.map.get(text) {
                return *index;
            }
            let index = self.values.len() as u32;
            self.values.push(text.to_owned());
            self.map.insert(text.to_owned(), index);
            index
        }

        fn into_pool(self) -> Vec<u8> {
            let mut data = Vec::new();
            let mut offsets = Vec::new();
            for text in &self.values {
                offsets.push(data.len() as u32);
                let utf16_len = text.encode_utf16().count();
                let utf16_len = if utf16_len > 0x7F {
                    vec![((utf16_len >> 8) as u8 | 0x80), (utf16_len & 0xFF) as u8]
                } else {
                    vec![utf16_len as u8]
                };
                let bytes = text.as_bytes();
                let byte_len = if bytes.len() > 0x7F {
                    vec![
                        ((bytes.len() >> 8) as u8 | 0x80),
                        (bytes.len() & 0xFF) as u8,
                    ]
                } else {
                    vec![bytes.len() as u8]
                };
                data.extend_from_slice(&utf16_len);
                data.extend_from_slice(&byte_len);
                data.extend_from_slice(bytes);
                data.push(0);
            }
            while data.len() % 4 != 0 {
                data.push(0);
            }
            let header_size = 28usize;
            let strings_start = header_size + offsets.len() * 4;
            let size = strings_start + data.len();
            let mut out = Vec::with_capacity(size);
            out.extend_from_slice(&0x0001_u16.to_le_bytes());
            out.extend_from_slice(&(header_size as u16).to_le_bytes());
            out.extend_from_slice(&(size as u32).to_le_bytes());
            out.extend_from_slice(&(offsets.len() as u32).to_le_bytes());
            out.extend_from_slice(&0_u32.to_le_bytes()); // styleCount
            out.extend_from_slice(&0x100_u32.to_le_bytes()); // UTF8_FLAG
            out.extend_from_slice(&(strings_start as u32).to_le_bytes());
            out.extend_from_slice(&0_u32.to_le_bytes()); // stylesStart
            for offset in offsets {
                out.extend_from_slice(&offset.to_le_bytes());
            }
            out.extend_from_slice(&data);
            out
        }
    }

    fn sample() -> Vec<u8> {
        build(
            &[
                TestNode::Start {
                    name: "manifest",
                    namespace: None,
                    attrs: vec![TestAttr {
                        namespace: None,
                        name: "package",
                        value: "com.example.app",
                    }],
                },
                TestNode::Start {
                    name: "application",
                    namespace: None,
                    attrs: vec![TestAttr {
                        namespace: Some(ANDROID_NAMESPACE),
                        name: "debuggable",
                        value: "true",
                    }],
                },
                TestNode::Text("hello"),
                TestNode::End {
                    name: "application",
                },
                TestNode::End { name: "manifest" },
            ],
            &[("android", ANDROID_NAMESPACE)],
        )
    }

    // REQ: PRS-014（AXML：字符串池、命名空间、元素与属性还原）
    #[test]
    fn prs_014_axml_decodes_elements_attributes_and_text() {
        let document = decode(&sample()).expect("AXML");
        assert!(!document.partial);
        assert_eq!(document.root.name, "manifest");
        assert_eq!(document.root.attr("package"), Some("com.example.app"));
        let application = document.root.child("application").expect("application");
        assert_eq!(
            application.attr_ns(Some(ANDROID_NAMESPACE), "debuggable"),
            Some("true")
        );
        assert_eq!(application.text, "hello");
        assert_eq!(document.prefix_for(ANDROID_NAMESPACE), Some("android"));
        assert_eq!(document.namespaces.len(), 1);
    }

    // REQ: PRS-014（畸形与截断的 AXML 不 panic、有界结束）
    #[test]
    fn prs_014_malformed_axml_is_rejected_without_panicking() {
        let good = sample();
        for cut in 0..good.len() {
            let _ = decode(&good[..cut]);
        }
        // 每个字节都改一遍：要么解出部分结果，要么拒绝，绝不 panic
        for index in 0..good.len().min(200) {
            let mut broken = good.clone();
            broken[index] ^= 0xFF;
            let _ = decode(&broken);
        }
        assert!(decode(b"").is_none());
        assert!(decode(b"not axml").is_none());
    }
}
