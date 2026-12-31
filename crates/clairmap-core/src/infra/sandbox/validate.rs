//! 逐帧校验、身份字段与累计限额（docs/specs/sandbox.md 第 8.5、10、11 节；docs/specs/ir.md；切片 3 轨道 BR-1）。
//!
//! worker 发来的一切都不可信。本模块只做纯计算，不做 I/O：
//!
//! - **控制帧的解析入口只有 [`decode_control`]**：先按全部 `worker.*` 契约共有的形状做一遍字节级预检（根是对象、嵌套至多
//!   [`JSON_MAX_DEPTH`] 层、每个对象至多 [`JSON_MAX_KEYS`] 个键、数组只能是根对象的字段值），再交给契约类型的严格反序列化
//!   （`deny_unknown_fields`、重复字段报错）。预检挡住了“合法 JSON 但极深或极宽”的载荷，内部标签枚举（`BlockKind`）缓冲
//!   未知内容时也就分配不了多少内存。
//! - **IR 帧逐块流式处理**（[`IrChecker`]）：`ir-blocks` 与 `ir-refs` 的数组元素一个一个反序列化、校验、交给落库接口
//!   （[`IrSink`]），不在内存里拼整帧、更不拼整份 IR（规范第 8.8 节）。累计限额（块数、子文件引用数、外部引用数）在接受
//!   每个元素之前判断。核心自己只为每块保留嵌套深度（2 字节）与同定位序号表的一项（定位的 64 位摘要 → 计数），外部引用只计数：
//!   一份只含大量空引用的“合法”输出不会让核心内存随引用数增长（[`IrChecker::retained_bytes`]）。
//! - **身份字段以核心为准**（规范第 11.3 节）：`ir-head` 的 SHA-256 与长度必须等于库里的记录、解析器必须是核心登记里的某一个，
//!   不符是 `protocol_violation`；块 ID 只用核心可信的输入计算（库里的 SHA-256、登记的解析器 ID@版本、定位、核心按到达顺序计数的
//!   同定位序号，ir.md 第 5 节）；`parent` 与外部引用的 `block` 是到达序号，只能指向更早到达的块。
//! - **字符串**（规范第 11.5 节）：只校验不改写——合法 UTF-8（反序列化保证）、不含 NUL、长度在限额内；不做 Unicode 规范化。
//! - **`done`**：`stats` 与核心计数一致；报告有略去时 `quality` 必须含 `truncated`；`ok` 时子文件引用与 `child` 帧数量相等。
//!
//! 失败一律只给 [`Reason`] 或本模块的枚举，不带来自 worker 的任何字节（红线 1）；serde 的错误对象只用来分类，随即丢弃。

use std::collections::HashMap;
use std::fmt;
use std::mem;

use base64::prelude::{BASE64_STANDARD, Engine as _};
use clairmap_contracts::ir::{
    BBoxUnit, Block, BlockKind, ChildRef, Document, ExternalRef, ExternalRefKind, FormatInfo,
    HiddenReason, IR_VERSION, Locator, NAME_RAW_MAX_BYTES, ParserInfo, QualityFlag, TextEncoding,
    TextOrigin,
};
use clairmap_contracts::worker::{
    Done, DoneStats, DoneStatus, Hello, IrHead, NetCheck, Reason, SelfApplied, TaskLimits,
    WORKER_PROTOCOL_VERSION, WireBlock, WireExternalRef, WorkerKind,
};
use clairmap_platform::sandbox::Platform;
use serde::de::{self, DeserializeOwned, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};

use super::{IrSpill, IrSpillBackend, StagedBlocks, StagedIr, vault_reason};
use crate::infra::vault::VaultError;

// ======================================================================
// 控制帧的解析入口
// ======================================================================

/// 控制帧 JSON 的最大嵌套层数：根对象为第 1 层。全部 `worker.*` 契约里最深的是
/// `ir-blocks` → `blocks` → 块 → `locator` → `bbox`，共 5 层。
pub(crate) const JSON_MAX_DEPTH: usize = 5;

/// 控制帧 JSON 里单个对象的最大键数。契约里键最多的对象是 `task.limits`（13 个）。
pub(crate) const JSON_MAX_KEYS: u32 = 16;

/// 控制帧解析失败。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DecodeError {
    /// 不是合法的 UTF-8 JSON：语法错误、非法 UTF-8、载荷截断。
    Syntax,
    /// 是 JSON，但不合契约：未知字段、重复字段、缺字段、类型或取值不符、嵌套过深、对象键过多、数组出现在不该出现的位置。
    Contract,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax => f.write_str("控制帧不是合法的 JSON"),
            Self::Contract => f.write_str("控制帧不合契约"),
        }
    }
}

impl std::error::Error for DecodeError {}

/// 解析一个控制帧的载荷：先做形状预检（[`prescan`]），再按契约类型严格反序列化。这是核心解析 worker 控制帧的**唯一**入口；
/// 没有宽松的路径（契约类型都带 `deny_unknown_fields`，重复字段由 serde 报错）。
pub(crate) fn decode_control<T: DeserializeOwned>(payload: &[u8]) -> Result<T, DecodeError> {
    prescan(payload)?;
    serde_json::from_slice(payload).map_err(classify)
}

fn classify(error: serde_json::Error) -> DecodeError {
    match error.classify() {
        serde_json::error::Category::Data => DecodeError::Contract,
        _ => DecodeError::Syntax,
    }
}

/// 形状预检：不分配、线性扫描一遍字节，只认 JSON 的结构字符与字符串边界。
///
/// - 根必须是对象；数组只能是根对象的字段值（契约里的列表 `blocks`、`children`、`external_refs`、`self_applied`、
///   `quality`、`results` 都在这一层）；
/// - 嵌套不超过 [`JSON_MAX_DEPTH`] 层，单个对象不超过 [`JSON_MAX_KEYS`] 个键；
/// - 字符串没有闭合为语法错误。其余语法问题留给随后的严格反序列化。
pub(crate) fn prescan(bytes: &[u8]) -> Result<(), DecodeError> {
    prescan_shape(bytes, ControlShape::Ordinary)
}

#[derive(Clone, Copy)]
enum ControlShape {
    Ordinary,
    StructuredBlocks,
    IrHead,
}

/// 附加数组只在已知帧的固定路径通过预检。其余字段维持原深度与数组限制。
fn prescan_shape(bytes: &[u8], shape: ControlShape) -> Result<(), DecodeError> {
    const STRUCTURED_DEPTH: usize = JSON_MAX_DEPTH + 2;
    let mut depth = 0usize;
    let mut is_object = [false; STRUCTURED_DEPTH + 1];
    let mut keys = [0u32; STRUCTURED_DEPTH + 1];
    let mut field = [&[][..]; STRUCTURED_DEPTH + 1];
    let mut expect_key = false;
    let mut markdown_line_count = None;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                let is_key = depth > 0 && is_object[depth] && expect_key;
                i += 1;
                let start = i;
                loop {
                    match bytes.get(i) {
                        None => return Err(DecodeError::Syntax),
                        Some(b'\\') => i += 2,
                        Some(b'"') => break,
                        Some(_) => i += 1,
                    }
                }
                if is_key {
                    field[depth] = &bytes[start..i];
                    keys[depth] += 1;
                    if keys[depth] > JSON_MAX_KEYS {
                        return Err(DecodeError::Contract);
                    }
                    expect_key = false;
                }
            }
            open @ (b'{' | b'[') => {
                let object = open == b'{';
                let field_structure = matches!(shape, ControlShape::StructuredBlocks)
                    && depth >= 5
                    && field[1] == b"blocks"
                    && !is_object[2]
                    && is_object[3]
                    && field[3] == b"locator"
                    && is_object[4]
                    && field[4] == b"structure"
                    && is_object[5];
                let nested_structure = field_structure
                    && match (depth, object, field[5]) {
                        (5, false, b"path") | (5, true, b"record") => true,
                        (6, true, b"path") if !is_object[6] => {
                            keys[6] += 1;
                            keys[6] as usize <= clairmap_contracts::ir::FIELD_PATH_MAX_SEGMENTS
                        }
                        _ => false,
                    };
                let markdown_lines = matches!(shape, ControlShape::IrHead)
                    && !object
                    && depth == 3
                    && field[1] == b"format"
                    && is_object[2]
                    && field[2] == b"markdown_tables"
                    && is_object[3]
                    && field[3] == b"skipped_lines";
                if markdown_line_count.is_some()
                    || (depth == 0 && !object)
                    || (!object && depth != 1 && !nested_structure && !markdown_lines)
                {
                    return Err(DecodeError::Contract);
                }
                depth += 1;
                if depth > JSON_MAX_DEPTH && !nested_structure {
                    return Err(DecodeError::Contract);
                }
                is_object[depth] = object;
                keys[depth] = 0;
                field[depth] = &[];
                expect_key = object;
                if markdown_lines {
                    markdown_line_count = Some(1);
                }
            }
            b'}' | b']' => {
                markdown_line_count = None;
                if depth == 0 {
                    return Err(DecodeError::Syntax);
                }
                depth -= 1;
                expect_key = false;
            }
            b',' => {
                if let Some(count) = &mut markdown_line_count {
                    *count += 1;
                    if *count > clairmap_contracts::parse_cmd::MarkdownTableNotice::MAX_LINES {
                        return Err(DecodeError::Contract);
                    }
                }
                expect_key = depth > 0 && is_object[depth];
            }
            b':' => expect_key = false,
            _ => {}
        }
        i += 1;
    }
    Ok(())
}

// ======================================================================
// 小工具：十六进制、字符串
// ======================================================================

/// 小写十六进制。
pub(crate) fn hex_lower(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0F)]));
    }
    out
}

/// 解析 64 位小写十六进制的 SHA-256；大写、长度不符、非十六进制字符都返回 `None`。
pub(crate) fn parse_sha256(text: &str) -> Option<[u8; 32]> {
    let raw = text.as_bytes();
    if raw.len() != 64 {
        return None;
    }
    let nibble = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    let mut out = [0u8; 32];
    let (pairs, _) = raw.as_chunks::<2>();
    for (slot, [high, low]) in out.iter_mut().zip(pairs) {
        *slot = (nibble(*high)? << 4) | nibble(*low)?;
    }
    Some(out)
}

/// 字符串规则（规范第 11.5 节）：不含 NUL、字节数不超过 `max`。合法 UTF-8 由反序列化保证。
fn string_ok(text: &str, max: u32) -> bool {
    text.len() <= max as usize && !text.as_bytes().contains(&0)
}

fn opt_string_ok(text: Option<&String>, max: u32) -> bool {
    text.is_none_or(|text| string_ok(text, max))
}

// ======================================================================
// hello
// ======================================================================

/// 核心对 `hello` 的期望：启动的种类、随包版本与本机平台。
#[derive(Debug, Clone, Copy)]
pub(crate) struct HelloExpect<'a> {
    /// 核心启动的种类。
    pub(crate) kind: &'a WorkerKind,
    /// 随包的 worker 版本（与核心同一个产品版本）。
    pub(crate) version: &'a str,
    /// 本机平台：决定 `self_applied`、`landlock_abi` 与 `net_check` 可以取哪些值。
    pub(crate) platform: Platform,
}

/// `hello` 不合格的具体情形（都按 `worker_unavailable` 处理，规范第 8.9 节）。只有枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum HelloReject {
    /// 第一帧不是 `hello`、帧头或 JSON 不合格、不合契约。
    Malformed,
    /// 协议主版本不符（安装损坏，规范第 8.10 节）。
    Protocol,
    /// 种类不是核心启动的那一个。
    Kind,
    /// 版本不是随包版本。
    Version,
    /// `locked` 不为 `true`。
    NotLocked,
    /// `self_applied` 或 `landlock_abi` 自相矛盾、重复，或含本平台不存在的措施。
    SelfApplied,
    /// `net_check` 不是本平台可能的取值。
    NetCheck,
}

impl fmt::Display for HelloReject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Malformed => "hello 不合格",
            Self::Protocol => "hello 的协议版本不符",
            Self::Kind => "hello 的种类不符",
            Self::Version => "hello 的版本不符",
            Self::NotLocked => "hello 报告未锁死",
            Self::SelfApplied => "hello 的自施加措施不合理",
            Self::NetCheck => "hello 的网络自检结果不合理",
        })
    }
}

impl std::error::Error for HelloReject {}

/// 解析并校验 `hello`（规范第 8.5 节）：协议版本、种类、版本、`locked`，以及自施加上报的一致性：
///
/// - `self_applied` 不得重复；
/// - Landlock 系列与 seccomp 只在 Linux、Seatbelt 只在 macOS；`landlock_abi` 不是 Linux 时为 0；
/// - 报了 `landlock` 时 `landlock_abi` ≥ 1，没报时为 0（L1）；`landlock_net` 要求 `landlock` 且 ABI ≥ 4，`landlock_scope` 要求
///   `landlock` 且 ABI ≥ 6；
/// - `net_check`：Windows 只能是 `afd_endpoint_denied` 或 `afd_connect_denied`，Linux 只能是 `socket_denied`。
///
/// 这里只查自报是否自洽；自报与实际是否相符由外部读回判定（轨道 BR-2）。
pub(crate) fn check_hello(payload: &[u8], expect: &HelloExpect<'_>) -> Result<Hello, HelloReject> {
    let hello: Hello = decode_control(payload).map_err(|_| HelloReject::Malformed)?;
    if hello.protocol != WORKER_PROTOCOL_VERSION {
        return Err(HelloReject::Protocol);
    }
    if &hello.worker_kind != expect.kind {
        return Err(HelloReject::Kind);
    }
    if hello.worker_version != expect.version {
        return Err(HelloReject::Version);
    }
    if !hello.locked {
        return Err(HelloReject::NotLocked);
    }
    check_self_applied(&hello, expect.platform)?;
    let net_ok = match expect.platform {
        Platform::Windows => matches!(
            hello.net_check,
            NetCheck::AfdEndpointDenied | NetCheck::AfdConnectDenied
        ),
        Platform::Linux => hello.net_check == NetCheck::SocketDenied,
        // macOS 在 M2，其他 Unix 没有沙箱：不在这里多判。
        Platform::MacOs | Platform::Other => true,
    };
    if !net_ok {
        return Err(HelloReject::NetCheck);
    }
    Ok(hello)
}

fn check_self_applied(hello: &Hello, platform: Platform) -> Result<(), HelloReject> {
    let applied = &hello.self_applied;
    let has = |item: SelfApplied| applied.contains(&item);
    for (index, item) in applied.iter().enumerate() {
        if applied[..index].contains(item) {
            return Err(HelloReject::SelfApplied);
        }
        let platform_ok = match item {
            SelfApplied::Landlock
            | SelfApplied::LandlockNet
            | SelfApplied::LandlockScope
            | SelfApplied::Seccomp => platform == Platform::Linux,
            SelfApplied::Seatbelt => platform == Platform::MacOs,
            SelfApplied::NoDump => true,
        };
        if !platform_ok {
            return Err(HelloReject::SelfApplied);
        }
    }
    let abi = hello.landlock_abi;
    let consistent = if has(SelfApplied::Landlock) {
        abi >= 1
            && (!has(SelfApplied::LandlockNet) || abi >= 4)
            && (!has(SelfApplied::LandlockScope) || abi >= 6)
    } else {
        abi == 0 && !has(SelfApplied::LandlockNet) && !has(SelfApplied::LandlockScope)
    };
    if consistent {
        Ok(())
    } else {
        Err(HelloReject::SelfApplied)
    }
}

// ======================================================================
// 失败原因
// ======================================================================

/// IR 帧的解析失败映射到原因：不是合法 JSON 是帧层的 `protocol_violation`（规范第 8.9 节），合法 JSON 而不合契约是
/// IR 不合 Schema（`schema_invalid`，规范第 11.2 节）。
pub(crate) fn ir_decode_reason(error: DecodeError) -> Reason {
    match error {
        DecodeError::Syntax => Reason::ProtocolViolation,
        DecodeError::Contract => Reason::SchemaInvalid,
    }
}

// ======================================================================
// 落库接口与经过校验的 IR 片段
// ======================================================================

/// 校验通过的文档头：身份字段全部取自核心（库里的记录、解析器登记、声明扩展名），只有识别结果来自 worker。
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct AcceptedHead {
    pub(crate) markdown_tables: Option<clairmap_contracts::parse_cmd::MarkdownTableNotice>,
    /// 文档的 SHA-256（库里的记录，小写十六进制）。
    pub(crate) sha256: String,
    /// 文档字节数（库里的记录）。
    pub(crate) size: u64,
    /// 识别出的格式（worker 给出，已按字符串规则校验）。
    pub(crate) detected: String,
    /// 声明扩展名（核心填写）。
    pub(crate) declared_extension: Option<String>,
    /// 扩展名与识别结果是否不符（worker 给出）。
    pub(crate) extension_mismatch: bool,
    /// 文本类文档的编码（worker 给出，ING-010）；二进制为空。
    pub(crate) encoding: Option<TextEncoding>,
    /// 解析器（核心登记里的那一项）。
    pub(crate) parser: ParserInfo,
}

/// 校验通过的一块：块 ID 由核心计算，`parent` 仍是到达序号（落库时换成父块的 ID；父块一定已经交给过落库接口）。
///
/// 实现 `Serialize` / `Deserialize`：溢出到加密暂存文件时每块序列化成一行（[`StagingIrSink`]），落库时读回
/// （[`decode_staged_block`]）。只经加密文件，不经明文文件。不实现 `Debug`（文本是资料内容）。
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct AcceptedBlock {
    /// 到达序号，从 0 起。
    pub(crate) index: u32,
    /// 块 ID（ir.md 第 5 节）。
    pub(crate) id: String,
    /// 父块的到达序号（一定小于 `index`）。
    pub(crate) parent: Option<u32>,
    pub(crate) kind: BlockKind,
    pub(crate) text: String,
    pub(crate) locator: Locator,
    pub(crate) hidden: Option<HiddenReason>,
    pub(crate) origin: TextOrigin,
    pub(crate) confidence: Option<f32>,
}

/// 校验通过的外部引用：`block` 是到达序号（一定小于已收到的块数）。
pub(crate) struct AcceptedExternalRef {
    pub(crate) kind: ExternalRefKind,
    pub(crate) target: String,
    pub(crate) block: Option<u32>,
}

/// 落库接口（规范第 8.8 节：切片 4 写进该代次的暂存，切片 3 由测试替身或 [`DocumentSink`] 接收）。
///
/// 会话按到达顺序调用；任何一步返回错误即终止会话，原因用返回的 [`Reason`]。会话以任何原因失败时，调用方丢弃已交给落库接口的
/// 全部内容（规范第 8.9 节：不尝试部分接收）；只有 `done.status = ok` 才调用 [`IrSink::finish`]。
pub(crate) trait IrSink {
    fn head(&mut self, head: AcceptedHead) -> Result<(), Reason>;
    fn block(&mut self, block: AcceptedBlock) -> Result<(), Reason>;
    fn child_ref(&mut self, child: ChildRef) -> Result<(), Reason>;
    fn external_ref(&mut self, reference: AcceptedExternalRef) -> Result<(), Reason>;
    /// `done.stats`（规范第 8.5 节；切片 4 起在 [`IrSink::finish`] 之前调用一次，只对 `ok`）：落库接口据此把略去量写进结果行。
    /// 缺省忽略（切片 3 的 [`DocumentSink`] 不需要它）。
    fn done_stats(&mut self, _stats: &DoneStats) -> Result<(), Reason> {
        Ok(())
    }
    fn finish(&mut self, quality: &[QualityFlag]) -> Result<(), Reason>;
}

/// 把校验过的片段拼成整份 [`Document`] 的落库接口（切片 3 的 `StagedResult::ir`；切片 4 换成 [`StagingIrSink`]）。
/// 现在只给测试用（`validate_tests`、`session_tests`），保留给需要整份 `Document` 的单元测试。
///
/// 整份 IR 在内存里，所以带一个按估算字节计的预算：超出即以 `output_limit` 终止（块 ID、父块 ID 与字符串都算在内）。
pub(crate) struct DocumentSink {
    budget: u64,
    used: u64,
    head: Option<AcceptedHead>,
    blocks: Vec<Block>,
    children: Vec<ChildRef>,
    external_refs: Vec<ExternalRef>,
    document: Option<Document>,
}

#[allow(
    dead_code,
    reason = "只给测试用：需要整份 Document 的单元测试；生产路径用 StagingIrSink"
)]
impl DocumentSink {
    /// `budget` 是整份 IR 在内存里的估算字节上限。
    pub(crate) fn new(budget: u64) -> Self {
        Self {
            budget,
            used: 0,
            head: None,
            blocks: Vec::new(),
            children: Vec::new(),
            external_refs: Vec::new(),
            document: None,
        }
    }

    /// 取出拼好的文档；只有 [`IrSink::finish`] 成功之后才有。
    pub(crate) fn take(&mut self) -> Option<Document> {
        self.document.take()
    }

    fn charge(&mut self, bytes: usize) -> Result<(), Reason> {
        self.used = self.used.saturating_add(bytes as u64);
        if self.used > self.budget {
            Err(Reason::OutputLimit)
        } else {
            Ok(())
        }
    }

    fn block_id(&self, index: u32) -> Result<String, Reason> {
        self.blocks
            .get(index as usize)
            .map(|block| block.id.clone())
            .ok_or(Reason::Internal)
    }
}

impl IrSink for DocumentSink {
    fn head(&mut self, head: AcceptedHead) -> Result<(), Reason> {
        self.charge(mem::size_of::<AcceptedHead>() + head.detected.len() + 128)?;
        self.head = Some(head);
        Ok(())
    }

    fn block(&mut self, block: AcceptedBlock) -> Result<(), Reason> {
        let parent = block.parent.map(|index| self.block_id(index)).transpose()?;
        let strings = block.text.len()
            + block.id.len()
            + parent.as_ref().map_or(0, String::len)
            + locator_strings(&block.locator)
            + kind_strings(&block.kind);
        self.charge(mem::size_of::<Block>() + strings)?;
        self.blocks.try_reserve(1).map_err(|_| Reason::Internal)?;
        self.blocks.push(Block {
            id: block.id,
            kind: block.kind,
            text: block.text,
            locator: block.locator,
            parent,
            hidden: block.hidden,
            origin: block.origin,
            confidence: block.confidence,
        });
        Ok(())
    }

    fn child_ref(&mut self, child: ChildRef) -> Result<(), Reason> {
        self.charge(mem::size_of::<ChildRef>() + child.name.len() + child.sha256.len())?;
        self.children.try_reserve(1).map_err(|_| Reason::Internal)?;
        self.children.push(child);
        Ok(())
    }

    fn external_ref(&mut self, reference: AcceptedExternalRef) -> Result<(), Reason> {
        let block_id = reference
            .block
            .map(|index| self.block_id(index))
            .transpose()?;
        self.charge(
            mem::size_of::<ExternalRef>()
                + reference.target.len()
                + block_id.as_ref().map_or(0, String::len),
        )?;
        self.external_refs
            .try_reserve(1)
            .map_err(|_| Reason::Internal)?;
        self.external_refs.push(ExternalRef {
            kind: reference.kind,
            target: reference.target,
            block_id,
        });
        Ok(())
    }

    fn finish(&mut self, quality: &[QualityFlag]) -> Result<(), Reason> {
        let head = self.head.take().ok_or(Reason::Internal)?;
        self.document = Some(Document {
            ir_version: IR_VERSION,
            sha256: head.sha256,
            size: head.size,
            format: FormatInfo {
                detected: head.detected,
                declared_extension: head.declared_extension,
                extension_mismatch: head.extension_mismatch,
                encoding: head.encoding,
            },
            parser: head.parser,
            quality: quality.to_vec(),
            blocks: mem::take(&mut self.blocks),
            children: mem::take(&mut self.children),
            external_refs: mem::take(&mut self.external_refs),
        });
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// 切片 4 的落库接口：内存加可溢出到加密暂存文件（ADR-0035 D54 第 3 点）
// ---------------------------------------------------------------------------

/// 一块在内存里的估算字节数（与 `DocumentSink` 的计法一致：结构体加全部字符串）。
fn accepted_block_bytes(block: &AcceptedBlock) -> usize {
    mem::size_of::<AcceptedBlock>()
        + block.text.len()
        + block.id.len()
        + locator_strings(&block.locator)
        + kind_strings(&block.kind)
}

/// 暂存文件的行（一块一行 JSON）的上限：块文本至多 1 MiB，加上定位与类型的字符串至多几十 KiB；超过它的行不可能是校验过的块。
pub(crate) const STAGED_LINE_MAX: usize = 2 * 1024 * 1024;

/// 暂存文件里的一行反序列化回 [`AcceptedBlock`]（[`StagingIrSink`] 写入时的形态）。不合形态为 `None`（调用方按 `integrity` 放弃结果）。
pub(crate) fn decode_staged_block(line: &[u8]) -> Option<AcceptedBlock> {
    if line.len() > STAGED_LINE_MAX {
        return None;
    }
    let block: AcceptedBlock = serde_json::from_slice(line).ok()?;
    (!block.text.contains('\0')).then_some(block)
}

/// [`IrSink`] 的新实现（规范第 8.8 节；D54 第 3 点）：在 broker 的会话线程上接收校验过的片段并暂存。
///
/// - **小文档留在内存**：估算字节数（结构体加字符串）不超过 `memory_budget`（调用方给 8 MiB）时全部在内存里；
/// - **超过就溢出**：第一次超出时经调用方给的溢出工厂开一个加密暂存文件（会话线程里是 `worker::IrSpillProxy`，经事件通道
///   让 broker 用对象存储打开 `Vault::open_ir_staging`：每次运行一把只在内存里的随机密钥，crypto.md 已列的分块 AEAD），
///   把内存里的块逐个序列化成行写进去，之后的块直接追加；内存里不再保留块；
/// - 任何一步失败返回 [`Reason`]（空间不足 `insufficient_space`，其余读写错误 `internal`），会话随即终止，调用方丢弃一切；
/// - [`IrSink::finish`] 之后 [`StagingIrSink::into_ir`] 取出 [`StagedIr`]；没有 `finish` 过（失败）为 `None`。
///   暂存文件随 [`StagedIr`] 的丢弃而删除（`IrSpill` 的 `Drop`）。
///
/// 不实现 `Debug`：块文本是资料内容（LOG-004）。
pub(crate) struct StagingIrSink {
    /// 溢出时开暂存文件的后端（只调用一次；失败给出对象存储的错误）。会话线程里给的是 `'static` 的代理。
    spill_factory: Box<dyn FnMut() -> Result<Box<dyn IrSpillBackend + 'static>, VaultError> + Send>,
    memory_budget: u64,
    head: Option<AcceptedHead>,
    /// 还没溢出时的块；溢出后清空。
    memory: Vec<AcceptedBlock>,
    /// 溢出后的暂存文件。
    spilled: Option<IrSpill<'static>>,
    children: Vec<ChildRef>,
    external_refs: Vec<AcceptedExternalRef>,
    /// 已估算的字节数（块合计，不含头部与引用）。
    estimated: u64,
    quality: Option<Vec<QualityFlag>>,
    /// `done.stats`（`done_stats` 交来；没有为缺省）。
    stats: DoneStats,
}

impl StagingIrSink {
    /// `memory_budget` 是留在内存里的估算字节上限；`spill_factory` 在溢出时开加密暂存文件的后端（会话线程里是代理）。
    pub(crate) fn new(
        memory_budget: u64,
        spill_factory: Box<
            dyn FnMut() -> Result<Box<dyn IrSpillBackend + 'static>, VaultError> + Send,
        >,
    ) -> Self {
        Self {
            spill_factory,
            memory_budget,
            head: None,
            memory: Vec::new(),
            spilled: None,
            children: Vec::new(),
            external_refs: Vec::new(),
            estimated: 0,
            quality: None,
            stats: DoneStats::default(),
        }
    }

    /// 一个空的、丢弃一切的接收器（把已有接收器换出来时用：溢出工厂永远失败，不会有块）。
    pub(crate) fn discarded() -> Self {
        Self::new(
            0,
            Box::new(|| {
                Err(VaultError::Io {
                    kind: std::io::ErrorKind::Other,
                    os_code: None,
                })
            }),
        )
    }

    /// 已暂存的块数。
    #[cfg_attr(not(test), allow(dead_code, reason = "测试核对块数与是否溢出"))]
    pub(crate) fn block_count(&self) -> u32 {
        self.memory.len() as u32 + self.spilled.as_ref().map_or(0, IrSpill::count)
    }

    /// 是否已溢出到暂存文件。
    #[cfg_attr(not(test), allow(dead_code, reason = "测试核对是否溢出"))]
    pub(crate) fn spilled(&self) -> bool {
        self.spilled.is_some()
    }

    /// 取出暂存的 IR；只有 [`IrSink::finish`] 成功之后才有。暂存文件（若有）随它走，丢弃即删除。
    pub(crate) fn into_ir(self) -> Option<StagedIr<'static>> {
        let head = self.head?;
        let quality = self.quality?;
        let blocks = match self.spilled {
            Some(spill) => StagedBlocks::Spilled(spill),
            None => StagedBlocks::Memory(self.memory),
        };
        Some(StagedIr {
            head,
            quality,
            stats: self.stats,
            blocks,
            children: self.children,
            external_refs: self.external_refs,
        })
    }

    /// 溢出：开暂存文件并把内存里的块全部写进去。之后的块直接追加。
    fn spill(&mut self) -> Result<(), Reason> {
        let inner = (self.spill_factory)().map_err(|error| vault_reason(&error))?;
        let mut spill = IrSpill {
            vault: std::marker::PhantomData,
            inner,
            count: 0,
        };
        for block in self.memory.drain(..) {
            append_block(&mut spill, &block)?;
        }
        self.spilled = Some(spill);
        Ok(())
    }
}

/// 把一块序列化成一行写进暂存文件。序列化不会失败（纯数据）；写失败按空间或内部错误。这一行是明文：用后清零（SEC-007）。
fn append_block(spill: &mut IrSpill<'_>, block: &AcceptedBlock) -> Result<(), Reason> {
    let mut line =
        zeroize::Zeroizing::new(serde_json::to_vec(block).map_err(|_| Reason::Internal)?);
    line.push(b'\n');
    spill
        .inner
        .append(&line)
        .map_err(|error| vault_reason(&error))?;
    spill.count = spill.count.saturating_add(1);
    Ok(())
}

impl IrSink for StagingIrSink {
    fn head(&mut self, head: AcceptedHead) -> Result<(), Reason> {
        if self.head.is_some() {
            return Err(Reason::ProtocolViolation);
        }
        self.head = Some(head);
        Ok(())
    }

    fn block(&mut self, block: AcceptedBlock) -> Result<(), Reason> {
        self.estimated = self
            .estimated
            .saturating_add(accepted_block_bytes(&block) as u64);
        if let Some(spill) = self.spilled.as_mut() {
            return append_block(spill, &block);
        }
        if self.estimated > self.memory_budget {
            self.spill()?;
            let spill = self.spilled.as_mut().expect("刚溢出");
            return append_block(spill, &block);
        }
        self.memory.try_reserve(1).map_err(|_| Reason::Internal)?;
        self.memory.push(block);
        Ok(())
    }

    fn child_ref(&mut self, child: ChildRef) -> Result<(), Reason> {
        self.children.try_reserve(1).map_err(|_| Reason::Internal)?;
        self.children.push(child);
        Ok(())
    }

    fn external_ref(&mut self, reference: AcceptedExternalRef) -> Result<(), Reason> {
        self.external_refs
            .try_reserve(1)
            .map_err(|_| Reason::Internal)?;
        self.external_refs.push(reference);
        Ok(())
    }

    fn done_stats(&mut self, stats: &DoneStats) -> Result<(), Reason> {
        self.stats = *stats;
        Ok(())
    }

    fn finish(&mut self, quality: &[QualityFlag]) -> Result<(), Reason> {
        if self.head.is_none() || self.quality.is_some() {
            return Err(Reason::ProtocolViolation);
        }
        if let Some(spill) = self.spilled.as_mut() {
            spill.inner.seal().map_err(|error| vault_reason(&error))?;
        }
        self.quality = Some(quality.to_vec());
        Ok(())
    }
}

fn locator_strings(locator: &Locator) -> usize {
    let position: usize = [&locator.sheet, &locator.cell, &locator.member]
        .iter()
        .map(|text| text.as_ref().map_or(0, String::len))
        .sum();
    position
        + locator.structure.as_ref().map_or(0, |field| {
            use clairmap_contracts::ir::FieldPathSegment;
            field.path.capacity() * mem::size_of::<FieldPathSegment>()
                + field.label.as_ref().map_or(0, String::capacity)
                + field
                    .path
                    .iter()
                    .map(|part| match part {
                        FieldPathSegment::Key { name }
                        | FieldPathSegment::Element { name, .. }
                        | FieldPathSegment::Attribute { name } => name.capacity(),
                        FieldPathSegment::Index { .. } => 0,
                    })
                    .sum::<usize>()
        })
}

fn kind_strings(kind: &BlockKind) -> usize {
    kind_string_fields(kind)
        .iter()
        .map(|text| text.map_or(0, String::len))
        .sum()
}

/// `BlockKind` 里的非正文字符串字段（每个变体至多三个；图片块是 OCR 档案标识、内嵌图片的摘要与 OCR 缓存键，ADR-0037
/// D76/D78、ADR-0038 D86；修订块是作者与时间，ADR-0038 D83）。
fn kind_string_fields(kind: &BlockKind) -> [Option<&String>; 3] {
    match kind {
        BlockKind::Code { language } => [language.as_ref(), None, None],
        BlockKind::KeyValue { key } => [Some(key), None, None],
        BlockKind::Comment { author } => [author.as_ref(), None, None],
        BlockKind::Revision { author, date, .. } => [author.as_ref(), date.as_ref(), None],
        BlockKind::Metadata { name } => [Some(name), None, None],
        BlockKind::Image {
            ocr_profile,
            child_sha256,
            ocr_key,
            ..
        } => [
            ocr_profile.as_ref(),
            child_sha256.as_ref(),
            ocr_key.as_ref(),
        ],
        // 容器的条目（切片 5）：成员路径在 `text` 与 `locator.member` 里，属性只有枚举与数字。
        BlockKind::Member { .. } => [None, None, None],
        BlockKind::Paragraph
        | BlockKind::Heading { .. }
        | BlockKind::ListItem { .. }
        | BlockKind::Table { .. }
        | BlockKind::TableCell { .. }
        | BlockKind::TextLine
        | BlockKind::QrCode
        | BlockKind::Notes => [None, None, None],
    }
}

/// 图片块的两个字符串属性只能是固定形状（ADR-0037 D76/D78）：OCR 档案标识是 1–32 个小写字母、数字、`-`、`.`；
/// 内嵌图片的摘要是 64 个小写十六进制字符。其它块没有这两个属性。OCR 缓存键（ADR-0038 D86）同样是 64 个小写十六进制
/// 字符，只在 `ocr = done` 时有；`ocr_cached` 只在有缓存键时为真。
fn image_attrs_ok(kind: &BlockKind) -> bool {
    let BlockKind::Image {
        ocr,
        ocr_profile,
        child_sha256,
        ocr_key,
        ocr_cached,
        ..
    } = kind
    else {
        return true;
    };
    let is_hex64 = |sha: &String| {
        sha.len() == 64
            && sha
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    };
    let done = *ocr == Some(clairmap_contracts::ir::OcrState::Done);
    let key_ok = ocr_key.as_ref().is_none_or(|key| done && is_hex64(key));
    let cached_ok = !*ocr_cached || ocr_key.is_some();
    let profile_ok = ocr_profile.as_ref().is_none_or(|profile| {
        (1..=32).contains(&profile.len())
            && profile
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.')
    });
    let sha_ok = child_sha256.as_ref().is_none_or(|sha| {
        sha.len() == 64
            && sha
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    });
    // 做过 OCR 的块必须写明用的是哪个档案（结果随模型变化，复核时要能区分）。
    let done_has_profile =
        *ocr != Some(clairmap_contracts::ir::OcrState::Done) || ocr_profile.is_some();
    profile_ok && sha_ok && done_has_profile && key_ok && cached_ok
}

// ======================================================================
// IR 的逐帧校验与累计限额
// ======================================================================

/// 核心对这份文档的记录（身份字段的唯一来源，规范第 11.3 节）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Identity<'a> {
    /// 文档明文的 SHA-256（库里的记录）。
    pub(crate) sha256: [u8; 32],
    /// 文档明文的字节数（库里的记录）。
    pub(crate) size: u64,
    /// 该 worker 种类登记的解析器及其版本。
    pub(crate) parsers: &'a [ParserInfo],
    /// 声明扩展名（核心按文件名规范化过的真实扩展名）。
    pub(crate) declared_extension: Option<&'a str>,
}

/// 一个 `child` 帧经暂存核对后的摘要：IR 的子文件引用要按顺序与它一一对应。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ChildDigest {
    pub(crate) sha256: [u8; 32],
    pub(crate) size: u64,
}

/// 一个任务的 IR 校验状态：跨帧的累计计数与块 ID 所需的最少信息。
pub(crate) struct IrChecker<'a> {
    identity: Identity<'a>,
    limits: TaskLimits,
    structure: bool,
    /// `ir-head` 通过之后：核心登记里匹配的解析器。
    parser: Option<ParserInfo>,
    /// 块 ID 公式里的“解析器 ID@版本”。
    parser_tag: String,
    /// 块 ID 公式里的“源文件 SHA-256”（库里的记录，小写十六进制）。
    sha_hex: String,
    /// 已接受的块数（也是下一块的到达序号）。
    blocks: u32,
    /// 每块的嵌套深度（根块为 1），按到达序号。
    depths: Vec<u16>,
    /// 同定位序号：定位的 JCS 的 SHA-256 前 8 字节 → 已出现次数。
    ordinals: HashMap<u64, u32>,
    child_refs: u32,
    external_refs: u32,
}

impl<'a> IrChecker<'a> {
    pub(crate) fn new(identity: Identity<'a>, limits: TaskLimits) -> Self {
        Self {
            sha_hex: hex_lower(&identity.sha256),
            identity,
            limits,
            structure: false,
            parser: None,
            parser_tag: String::new(),
            blocks: 0,
            depths: Vec::new(),
            ordinals: HashMap::new(),
            child_refs: 0,
            external_refs: 0,
        }
    }

    pub(crate) fn with_structure(mut self, allowed: bool) -> Self {
        self.structure = allowed;
        self
    }

    /// 已接受的块数（测试用）。
    #[cfg(test)]
    pub(crate) fn blocks(&self) -> u32 {
        self.blocks
    }

    /// 已接受的子文件引用数（测试用）。
    #[cfg(test)]
    pub(crate) fn child_refs(&self) -> u32 {
        self.child_refs
    }

    /// 已接受的外部引用数（测试用）。
    #[cfg(test)]
    pub(crate) fn external_refs(&self) -> u32 {
        self.external_refs
    }

    /// `ir-head` 通过之后核心登记里匹配的解析器。
    pub(crate) fn parser(&self) -> Option<&ParserInfo> {
        self.parser.as_ref()
    }

    /// 本结构为这个任务保留的内存（估算字节）：每块的深度与同定位序号表，与外部引用数无关（测试据此断言）。
    #[cfg(test)]
    pub(crate) fn retained_bytes(&self) -> usize {
        self.depths.capacity() * mem::size_of::<u16>()
            + self.ordinals.capacity() * (mem::size_of::<(u64, u32)>() + 1)
            + self.sha_hex.capacity()
            + self.parser_tag.capacity()
    }

    /// `ir-head`（规范第 8.5、11.3 节）：版本、身份字段、解析器登记、识别结果的字符串规则。
    pub(crate) fn head<S: IrSink + ?Sized>(
        &mut self,
        payload: &[u8],
        sink: &mut S,
    ) -> Result<(), Reason> {
        prescan_shape(payload, ControlShape::IrHead).map_err(ir_decode_reason)?;
        let head: IrHead =
            serde_json::from_slice(payload).map_err(|error| ir_decode_reason(classify(error)))?;
        if head.ir_version != IR_VERSION {
            return Err(Reason::SchemaInvalid);
        }
        // 身份字段：只做一致性核对，不一致是协议违规（规范第 11.3 节）。
        if parse_sha256(&head.sha256) != Some(self.identity.sha256)
            || head.size != self.identity.size
        {
            return Err(Reason::ProtocolViolation);
        }
        let parser = self
            .identity
            .parsers
            .iter()
            .find(|known| **known == head.parser)
            .cloned()
            .ok_or(Reason::ProtocolViolation)?;
        let detected = &head.format.detected;
        if detected.is_empty()
            || detected.chars().count() > 64
            || !string_ok(detected, self.limits.max_string)
        {
            return Err(Reason::SchemaInvalid);
        }
        if head.format.markdown_tables.as_ref().is_some_and(|notice| {
            parser.id != "clairmap.text"
                || detected != "md"
                || !notice.valid()
                || u64::from(notice.skipped_line_count) > head.size.saturating_add(1)
                || notice
                    .skipped_lines
                    .last()
                    .is_some_and(|line| u64::from(*line) > head.size.saturating_add(1))
        }) {
            return Err(Reason::SchemaInvalid);
        }
        self.parser_tag = format!("{}@{}", parser.id, parser.version);
        self.parser = Some(parser.clone());
        sink.head(AcceptedHead {
            markdown_tables: head.format.markdown_tables,
            sha256: self.sha_hex.clone(),
            size: self.identity.size,
            detected: head.format.detected,
            declared_extension: self.identity.declared_extension.map(str::to_string),
            extension_mismatch: head.format.extension_mismatch,
            encoding: head.format.encoding,
            parser,
        })
    }

    /// `ir-blocks`：逐块流式反序列化、校验并交给落库接口。`first` 必须等于此前已收到的块数。
    pub(crate) fn blocks_frame<S: IrSink + ?Sized>(
        &mut self,
        payload: &[u8],
        sink: &mut S,
    ) -> Result<(), Reason> {
        let shape = if self.structure {
            ControlShape::StructuredBlocks
        } else {
            ControlShape::Ordinary
        };
        prescan_shape(payload, shape).map_err(ir_decode_reason)?;
        let start = self.blocks;
        let mut frame = BlocksFrame {
            checker: self,
            sink,
            start,
            fault: None,
        };
        let mut de = serde_json::Deserializer::from_slice(payload);
        let parsed = (&mut frame).deserialize(&mut de).and_then(|()| de.end());
        finish_stream(parsed, frame.fault)
    }

    /// `ir-refs`：逐项流式反序列化。子文件引用按顺序与 `children`（已收到并核对的 `child` 帧）一一对应。
    pub(crate) fn refs_frame<S: IrSink + ?Sized>(
        &mut self,
        payload: &[u8],
        children: &[ChildDigest],
        sink: &mut S,
    ) -> Result<(), Reason> {
        prescan(payload).map_err(ir_decode_reason)?;
        let mut frame = RefsFrame {
            checker: self,
            sink,
            children,
            fault: None,
        };
        let mut de = serde_json::Deserializer::from_slice(payload);
        let parsed = (&mut frame).deserialize(&mut de).and_then(|()| de.end());
        finish_stream(parsed, frame.fault)
    }

    /// `done` 的内容校验（规范第 8.5、11.2 节）。`children` 是已收到并暂存的 `child` 帧数。
    /// 状态机方面的要求（`ok` 与 `password_required` 要求已收到 `ir-head`、`redirect` 只在发出任何 `child` 或 IR 帧之前、
    /// `password_index` 不越界）由会话检查。
    pub(crate) fn check_done(&self, done: &Done, children: u32) -> Result<(), Reason> {
        // 契约之外的形状：`quality` 至多 16 项；`redirect_to` 在 `redirect` 时必带，`unsupported` 时可选（容器内细分后认出的族，
        // ADR-0036 D60 第 5 点），其余状态不带。
        let family_ok = match done.status {
            DoneStatus::Redirect => done.redirect_to.is_some(),
            DoneStatus::Unsupported => true,
            DoneStatus::Ok
            | DoneStatus::PasswordRequired
            | DoneStatus::Failed
            | DoneStatus::ArchiveLimit => done.redirect_to.is_none(),
        };
        // `password_index` 只在 `ok` 与 `password_required` 下出现（下标是否越界由会话按 `task.passwords` 查）。
        let index_ok = done.password_index.is_none()
            || matches!(done.status, DoneStatus::Ok | DoneStatus::PasswordRequired);
        if done.quality.len() > 16 || !family_ok || !index_ok {
            return Err(Reason::ProtocolViolation);
        }
        let stats = &done.stats;
        if stats.blocks != self.blocks
            || stats.children != children
            || stats.external_refs != self.external_refs
        {
            return Err(Reason::ProtocolViolation);
        }
        let omitted = stats.omitted_blocks > 0
            || stats.omitted_children > 0
            || stats.omitted_bytes > 0
            || stats.truncated_texts > 0;
        if omitted && !done.quality.contains(&QualityFlag::Truncated) {
            return Err(Reason::SchemaInvalid);
        }
        // 带 IR 的两种结束方式（`ok`、`password_required`）都要求 `ir-refs` 里的子文件引用与 `child` 帧一一对应（D63 第 3 点）。
        if matches!(done.status, DoneStatus::Ok | DoneStatus::PasswordRequired)
            && self.child_refs != children
        {
            return Err(Reason::SchemaInvalid);
        }
        Ok(())
    }

    /// 校验一块并算出块 ID（规范第 11.2、11.3 节；ir.md 第 3–7 节）。
    fn accept_block(&mut self, wire: WireBlock) -> Result<AcceptedBlock, Reason> {
        let index = self.blocks;
        if index >= self.limits.max_blocks {
            return Err(Reason::SchemaInvalid);
        }
        let max_string = self.limits.max_string;
        let strings_ok = string_ok(&wire.text, self.limits.max_block_text)
            && kind_string_fields(&wire.kind)
                .iter()
                .all(|text| opt_string_ok(*text, max_string))
            && image_attrs_ok(&wire.kind)
            && opt_string_ok(wire.locator.sheet.as_ref(), max_string)
            && opt_string_ok(wire.locator.cell.as_ref(), max_string)
            && opt_string_ok(wire.locator.member.as_ref(), max_string);
        if !strings_ok {
            return Err(Reason::SchemaInvalid);
        }
        let numbers_ok = wire
            .confidence
            .is_none_or(|value| value.is_finite() && (0.0..=1.0).contains(&value))
            && wire.locator.bbox.is_none_or(|bbox| {
                [bbox.x, bbox.y, bbox.width, bbox.height]
                    .iter()
                    .all(|value| value.is_finite())
            })
            && wire
                .locator
                .source_span
                .is_none_or(|span| span.start <= span.end);
        if !numbers_ok {
            return Err(Reason::SchemaInvalid);
        }
        if let Some(field) = &wire.locator.structure
            && !self.valid_structure(&wire, field)
        {
            return Err(Reason::SchemaInvalid);
        }
        let depth = match wire.parent {
            None => 1u32,
            Some(parent) if parent < index => self
                .depths
                .get(parent as usize)
                .map(|depth| u32::from(*depth) + 1)
                .ok_or(Reason::Internal)?,
            // 前向引用或指向自己。
            Some(_) => return Err(Reason::SchemaInvalid),
        };
        if depth > self.limits.max_depth {
            return Err(Reason::SchemaInvalid);
        }
        let canonical = locator_jcs(&wire.locator);
        let digest = Sha256::digest(canonical.as_bytes());
        let mut key = [0u8; 8];
        key.copy_from_slice(&digest[..8]);
        let key = u64::from_le_bytes(key);
        self.depths.try_reserve(1).map_err(|_| Reason::Internal)?;
        self.ordinals.try_reserve(1).map_err(|_| Reason::Internal)?;
        let ordinal = self.ordinals.entry(key).or_insert(0);
        let id = block_id(&self.sha_hex, &self.parser_tag, &canonical, *ordinal);
        *ordinal = ordinal.saturating_add(1);
        self.depths.push(u16::try_from(depth).unwrap_or(u16::MAX));
        self.blocks += 1;
        Ok(AcceptedBlock {
            index,
            id,
            parent: wire.parent,
            kind: wire.kind,
            text: wire.text,
            locator: wire.locator,
            hidden: wire.hidden,
            origin: wire.origin,
            confidence: wire.confidence,
        })
    }

    fn valid_structure(
        &self,
        wire: &WireBlock,
        field: &clairmap_contracts::ir::FieldStructure,
    ) -> bool {
        use clairmap_contracts::ir::{FieldPathSegment as Part, FieldRecordKind as Record};
        let decoded_limit = self.identity.size.saturating_mul(4);
        let xml = matches!(field.record.kind, Record::Element | Record::Dictionary);
        self.structure
            && self
                .parser
                .as_ref()
                .is_some_and(|parser| parser.id == "clairmap.config")
            && matches!(wire.kind, BlockKind::KeyValue { .. })
            && wire.parent.is_none()
            && wire.origin == TextOrigin::Native
            && field.bounded(self.limits.max_string as usize)
            && wire.locator.source_span.is_some_and(|span| {
                field.record.start <= span.start && u64::from(span.end) <= decoded_limit
            })
            && field.label.as_ref().is_none_or(|label| {
                let paired_value = field.record.kind == Record::Object
                    && matches!(field.path.last(), Some(Part::Key { name }) if name == "value");
                (xml || paired_value)
                    && label.len() <= 256
                    && !label.contains(['\r', '\n'])
                    && !label.trim().is_empty()
            })
            && field.path.iter().enumerate().all(|(i, part)| match part {
                Part::Key { .. } => !xml,
                Part::Index { index } => !xml && u64::from(*index) <= decoded_limit,
                Part::Element { occurrence, .. } => xml && u64::from(*occurrence) <= decoded_limit,
                Part::Attribute { .. } => xml && i != 0 && i + 1 == field.path.len(),
            })
    }

    fn accept_child_ref(
        &mut self,
        child: &ChildRef,
        children: &[ChildDigest],
    ) -> Result<(), Reason> {
        let index = self.child_refs;
        if index >= self.limits.max_child_refs {
            return Err(Reason::SchemaInvalid);
        }
        let frame = children.get(index as usize).ok_or(Reason::SchemaInvalid)?;
        // 切片 5 的新字段（ADR-0036 D61 第 6 点、D64）：`name_raw` 是 Base64，解码后至多 4 KiB；带了它就得带 `name_encoding`。
        let raw_ok = child.name_raw.as_deref().is_none_or(|raw| {
            child.name_encoding.is_some()
                && BASE64_STANDARD
                    .decode(raw)
                    .is_ok_and(|bytes| bytes.len() <= NAME_RAW_MAX_BYTES)
        });
        if parse_sha256(&child.sha256) != Some(frame.sha256)
            || child.size != frame.size
            || !string_ok(&child.name, self.limits.max_string)
            || !raw_ok
        {
            return Err(Reason::SchemaInvalid);
        }
        self.child_refs += 1;
        Ok(())
    }

    fn accept_external_ref(
        &mut self,
        wire: WireExternalRef,
    ) -> Result<AcceptedExternalRef, Reason> {
        if self.external_refs >= self.limits.max_external_refs {
            return Err(Reason::SchemaInvalid);
        }
        if !string_ok(&wire.target, self.limits.max_string)
            || wire.block.is_some_and(|block| block >= self.blocks)
        {
            return Err(Reason::SchemaInvalid);
        }
        self.external_refs += 1;
        Ok(AcceptedExternalRef {
            kind: wire.kind,
            target: wire.target,
            block: wire.block,
        })
    }
}

/// 流式反序列化的收尾：元素校验失败时以记下的原因为准，否则按 serde 错误的类别映射。
fn finish_stream(
    parsed: Result<(), serde_json::Error>,
    fault: Option<Reason>,
) -> Result<(), Reason> {
    match (fault, parsed) {
        (Some(reason), _) => Err(reason),
        (None, Ok(())) => Ok(()),
        (None, Err(error)) => Err(ir_decode_reason(classify(error))),
    }
}

/// 元素被拒时用来中止反序列化的错误；文字固定，不含任何输入。
fn rejected<E: de::Error>() -> E {
    E::custom("rejected")
}

// ---------------------------------------------------------------------------
// ir-blocks 的流式反序列化：与契约类型 `IrBlocks` 的字段、`deny_unknown_fields` 与重复字段规则一致
// （测试逐条对比两者对同一载荷的接受与拒绝）。
// ---------------------------------------------------------------------------

const BLOCKS_FIELDS: &[&str] = &["first", "blocks"];

enum BlocksField {
    First,
    Blocks,
}

impl<'de> Deserialize<'de> for BlocksField {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct FieldVisitor;
        impl Visitor<'_> for FieldVisitor {
            type Value = BlocksField;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("ir-blocks 的字段名")
            }
            fn visit_str<E: de::Error>(self, value: &str) -> Result<BlocksField, E> {
                match value {
                    "first" => Ok(BlocksField::First),
                    "blocks" => Ok(BlocksField::Blocks),
                    other => Err(E::unknown_field(other, BLOCKS_FIELDS)),
                }
            }
        }
        deserializer.deserialize_identifier(FieldVisitor)
    }
}

struct BlocksFrame<'c, 'a, S: ?Sized> {
    checker: &'c mut IrChecker<'a>,
    sink: &'c mut S,
    start: u32,
    fault: Option<Reason>,
}

impl<S: IrSink + ?Sized> BlocksFrame<'_, '_, S> {
    fn check_first<E: de::Error>(&mut self, first: u32) -> Result<(), E> {
        if first == self.start {
            Ok(())
        } else {
            self.fault = Some(Reason::SchemaInvalid);
            Err(rejected())
        }
    }
}

impl<'de, S: IrSink + ?Sized> DeserializeSeed<'de> for &mut BlocksFrame<'_, '_, S> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_struct("IrBlocks", BLOCKS_FIELDS, self)
    }
}

impl<'de, S: IrSink + ?Sized> Visitor<'de> for &mut BlocksFrame<'_, '_, S> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ir-blocks")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let mut first_seen = false;
        let mut blocks_seen = false;
        while let Some(field) = map.next_key::<BlocksField>()? {
            match field {
                BlocksField::First => {
                    if first_seen {
                        return Err(de::Error::duplicate_field("first"));
                    }
                    first_seen = true;
                    let first: u32 = map.next_value()?;
                    self.check_first(first)?;
                }
                BlocksField::Blocks => {
                    if blocks_seen {
                        return Err(de::Error::duplicate_field("blocks"));
                    }
                    blocks_seen = true;
                    map.next_value_seed(BlockSeq { frame: &mut *self })?;
                }
            }
        }
        if !first_seen {
            return Err(de::Error::missing_field("first"));
        }
        if !blocks_seen {
            return Err(de::Error::missing_field("blocks"));
        }
        Ok(())
    }
}

struct BlockSeq<'f, 'c, 'a, S: ?Sized> {
    frame: &'f mut BlocksFrame<'c, 'a, S>,
}

impl<'de, S: IrSink + ?Sized> DeserializeSeed<'de> for BlockSeq<'_, '_, '_, S> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_seq(self)
    }
}

impl<'de, S: IrSink + ?Sized> Visitor<'de> for BlockSeq<'_, '_, '_, S> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("块的数组")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        while let Some(StrictWireBlock(wire)) = seq.next_element::<StrictWireBlock>()? {
            let frame = &mut *self.frame;
            let accepted = frame
                .checker
                .accept_block(wire)
                .and_then(|block| frame.sink.block(block));
            if let Err(reason) = accepted {
                frame.fault = Some(reason);
                return Err(rejected());
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// 块的严格反序列化：契约类型 `WireBlock` 的字段与缺省规则原样照搬，只有 `kind` 更严。
//
// `BlockKind` 是内部标签枚举（`tag = "type"`），serde 对它的**单元变体**（paragraph、text_line、notes）不执行
// `deny_unknown_fields`：`{"type":"paragraph","x":1}` 会被契约类型静默接受。这里先把 `kind` 读成小对象（键数与深度已由
// 预检限住），检查重复键，交给契约类型解析，再对单元变体要求只有 `type` 一个键。
// 构造 `WireBlock` 用不带 `..` 的结构体字面量：契约给 `WireBlock` 加字段时这里编译不过，逼着同步。
// ---------------------------------------------------------------------------

const WIRE_BLOCK_FIELDS: &[&str] = &[
    "kind",
    "text",
    "locator",
    "parent",
    "hidden",
    "origin",
    "confidence",
];

enum WireBlockField {
    Kind,
    Text,
    Locator,
    Parent,
    Hidden,
    Origin,
    Confidence,
}

impl<'de> Deserialize<'de> for WireBlockField {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct FieldVisitor;
        impl Visitor<'_> for FieldVisitor {
            type Value = WireBlockField;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("块的字段名")
            }
            fn visit_str<E: de::Error>(self, value: &str) -> Result<WireBlockField, E> {
                Ok(match value {
                    "kind" => WireBlockField::Kind,
                    "text" => WireBlockField::Text,
                    "locator" => WireBlockField::Locator,
                    "parent" => WireBlockField::Parent,
                    "hidden" => WireBlockField::Hidden,
                    "origin" => WireBlockField::Origin,
                    "confidence" => WireBlockField::Confidence,
                    other => return Err(E::unknown_field(other, WIRE_BLOCK_FIELDS)),
                })
            }
        }
        deserializer.deserialize_identifier(FieldVisitor)
    }
}

/// 严格解析的块（见上）。
struct StrictWireBlock(WireBlock);

impl<'de> Deserialize<'de> for StrictWireBlock {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_struct("WireBlock", WIRE_BLOCK_FIELDS, WireBlockVisitor)
    }
}

struct WireBlockVisitor;

/// 字段只能出现一次。
fn once<T, E: de::Error>(slot: &mut Option<T>, value: T, name: &'static str) -> Result<(), E> {
    if slot.is_some() {
        return Err(E::duplicate_field(name));
    }
    *slot = Some(value);
    Ok(())
}

impl<'de> Visitor<'de> for WireBlockVisitor {
    type Value = StrictWireBlock;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("块")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<StrictWireBlock, A::Error> {
        let mut kind = None;
        let mut text = None;
        let mut locator = None;
        let mut parent = None;
        let mut hidden = None;
        let mut origin = None;
        let mut confidence = None;
        while let Some(field) = map.next_key::<WireBlockField>()? {
            match field {
                WireBlockField::Kind => {
                    let StrictKind(value) = map.next_value()?;
                    once(&mut kind, value, "kind")?;
                }
                WireBlockField::Text => once(&mut text, map.next_value()?, "text")?,
                WireBlockField::Locator => once(&mut locator, map.next_value()?, "locator")?,
                WireBlockField::Parent => once(&mut parent, map.next_value()?, "parent")?,
                WireBlockField::Hidden => once(&mut hidden, map.next_value()?, "hidden")?,
                WireBlockField::Origin => once(&mut origin, map.next_value()?, "origin")?,
                WireBlockField::Confidence => {
                    once(&mut confidence, map.next_value()?, "confidence")?;
                }
            }
        }
        Ok(StrictWireBlock(WireBlock {
            kind: kind.ok_or_else(|| de::Error::missing_field("kind"))?,
            text: text.unwrap_or_default(),
            locator: locator.unwrap_or_default(),
            parent: parent.unwrap_or(None),
            hidden: hidden.unwrap_or(None),
            origin: origin.unwrap_or_default(),
            confidence: confidence.unwrap_or(None),
        }))
    }
}

/// 严格解析的 `kind`（见上）。
struct StrictKind(BlockKind);

impl<'de> Deserialize<'de> for StrictKind {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(KindVisitor)
    }
}

struct KindVisitor;

impl<'de> Visitor<'de> for KindVisitor {
    type Value = StrictKind;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("块类型")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<StrictKind, A::Error> {
        let mut entries = serde_json::Map::new();
        while let Some(key) = map.next_key::<String>()? {
            if entries.contains_key(&key) {
                return Err(rejected());
            }
            let value: serde_json::Value = map.next_value()?;
            entries.insert(key, value);
        }
        let keys = entries.len();
        let kind =
            BlockKind::deserialize(serde_json::Value::Object(entries)).map_err(|_| rejected())?;
        if is_unit_kind(&kind) && keys != 1 {
            return Err(rejected());
        }
        Ok(StrictKind(kind))
    }
}

/// `BlockKind` 的单元变体。穷尽匹配、不用通配：契约新增变体时这里编译不过，逼着判断它是不是单元变体。
fn is_unit_kind(kind: &BlockKind) -> bool {
    match kind {
        BlockKind::Paragraph | BlockKind::TextLine | BlockKind::Notes | BlockKind::QrCode => true,
        BlockKind::Heading { .. }
        | BlockKind::ListItem { .. }
        | BlockKind::Table { .. }
        | BlockKind::TableCell { .. }
        | BlockKind::Code { .. }
        | BlockKind::KeyValue { .. }
        | BlockKind::Image { .. }
        | BlockKind::Comment { .. }
        | BlockKind::Revision { .. }
        | BlockKind::Metadata { .. }
        | BlockKind::Member { .. } => false,
    }
}

// ---------------------------------------------------------------------------
// ir-refs 的流式反序列化：与契约类型 `IrRefs` 一致（两个字段都可缺省）。
// ---------------------------------------------------------------------------

const REFS_FIELDS: &[&str] = &["children", "external_refs"];

enum RefsField {
    Children,
    ExternalRefs,
}

impl<'de> Deserialize<'de> for RefsField {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct FieldVisitor;
        impl Visitor<'_> for FieldVisitor {
            type Value = RefsField;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("ir-refs 的字段名")
            }
            fn visit_str<E: de::Error>(self, value: &str) -> Result<RefsField, E> {
                match value {
                    "children" => Ok(RefsField::Children),
                    "external_refs" => Ok(RefsField::ExternalRefs),
                    other => Err(E::unknown_field(other, REFS_FIELDS)),
                }
            }
        }
        deserializer.deserialize_identifier(FieldVisitor)
    }
}

struct RefsFrame<'c, 'a, S: ?Sized> {
    checker: &'c mut IrChecker<'a>,
    sink: &'c mut S,
    children: &'c [ChildDigest],
    fault: Option<Reason>,
}

impl<'de, S: IrSink + ?Sized> DeserializeSeed<'de> for &mut RefsFrame<'_, '_, S> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_struct("IrRefs", REFS_FIELDS, self)
    }
}

impl<'de, S: IrSink + ?Sized> Visitor<'de> for &mut RefsFrame<'_, '_, S> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ir-refs")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let mut children_seen = false;
        let mut external_seen = false;
        while let Some(field) = map.next_key::<RefsField>()? {
            let (seen, name, which) = match field {
                RefsField::Children => (&mut children_seen, "children", RefList::Children),
                RefsField::ExternalRefs => (&mut external_seen, "external_refs", RefList::External),
            };
            if *seen {
                return Err(de::Error::duplicate_field(name));
            }
            *seen = true;
            map.next_value_seed(RefSeq {
                frame: &mut *self,
                which,
            })?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum RefList {
    Children,
    External,
}

struct RefSeq<'f, 'c, 'a, S: ?Sized> {
    frame: &'f mut RefsFrame<'c, 'a, S>,
    which: RefList,
}

impl<'de, S: IrSink + ?Sized> DeserializeSeed<'de> for RefSeq<'_, '_, '_, S> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_seq(self)
    }
}

impl<'de, S: IrSink + ?Sized> Visitor<'de> for RefSeq<'_, '_, '_, S> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("引用的数组")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        let frame = self.frame;
        loop {
            let accepted = match self.which {
                RefList::Children => match seq.next_element::<ChildRef>()? {
                    None => return Ok(()),
                    Some(child) => frame
                        .checker
                        .accept_child_ref(&child, frame.children)
                        .and_then(|()| frame.sink.child_ref(child)),
                },
                RefList::External => match seq.next_element::<WireExternalRef>()? {
                    None => return Ok(()),
                    Some(wire) => frame
                        .checker
                        .accept_external_ref(wire)
                        .and_then(|reference| frame.sink.external_ref(reference)),
                },
            };
            if let Err(reason) = accepted {
                frame.fault = Some(reason);
                return Err(rejected());
            }
        }
    }
}

// ======================================================================
// 块 ID（ir.md 第 5 节）
// ======================================================================

/// `blk_` + hex(SHA-256(源文件 SHA-256 ‖ 0x00 ‖ 解析器 ID@版本 ‖ 0x00 ‖ JCS(locator) ‖ 0x00 ‖ 同定位序号))[0..32]。
///
/// 编码：源文件 SHA-256 取 64 个小写十六进制 ASCII 字符（与审计链的 `prev_hash` 写法一致）；同定位序号取十进制 ASCII，从 0 起。
pub(crate) fn block_id(sha_hex: &str, parser_tag: &str, locator_jcs: &str, ordinal: u32) -> String {
    let mut hasher = Sha256::new();
    hasher.update(sha_hex.as_bytes());
    hasher.update([0u8]);
    hasher.update(parser_tag.as_bytes());
    hasher.update([0u8]);
    hasher.update(locator_jcs.as_bytes());
    hasher.update([0u8]);
    hasher.update(ordinal.to_string().as_bytes());
    let digest = hasher.finalize();
    format!("blk_{}", hex_lower(&digest[..16]))
}

/// 定位的 JCS（RFC 8785）文本：只含出现的字段，键按 UTF-16 码元排序（这里全是 ASCII），无空白。
///
/// 浮点数（`bbox`）按 ECMAScript 的 `Number::toString` 写出；取值是 f32 的最短往返十进制，也就是把 IR 序列化成 JSON
/// 后再按双精度读回时 JCS 会写出的数字。
pub(crate) fn locator_jcs(locator: &Locator) -> String {
    let mut out = String::from("{");
    let mut object = JcsObject::default();
    if let Some(bbox) = &locator.bbox {
        object.key(&mut out, "bbox");
        out.push('{');
        let mut inner = JcsObject::default();
        inner.key(&mut out, "height");
        push_f32(&mut out, bbox.height);
        inner.key(&mut out, "unit");
        push_jcs_string(
            &mut out,
            match bbox.unit {
                BBoxUnit::Pt => "pt",
                BBoxUnit::Px => "px",
            },
        );
        inner.key(&mut out, "width");
        push_f32(&mut out, bbox.width);
        inner.key(&mut out, "x");
        push_f32(&mut out, bbox.x);
        inner.key(&mut out, "y");
        push_f32(&mut out, bbox.y);
        out.push('}');
    }
    if let Some(cell) = &locator.cell {
        object.key(&mut out, "cell");
        push_jcs_string(&mut out, cell);
    }
    if let Some(line_end) = locator.line_end {
        object.key(&mut out, "line_end");
        out.push_str(&line_end.to_string());
    }
    if let Some(line_start) = locator.line_start {
        object.key(&mut out, "line_start");
        out.push_str(&line_start.to_string());
    }
    if let Some(member) = &locator.member {
        object.key(&mut out, "member");
        push_jcs_string(&mut out, member);
    }
    if let Some(page) = locator.page {
        object.key(&mut out, "page");
        out.push_str(&page.to_string());
    }
    // 键按字典序：record 在 page 与 sheet 之间（切片 5）。
    if let Some(record) = locator.record {
        object.key(&mut out, "record");
        out.push_str(&record.to_string());
    }
    if let Some(sheet) = &locator.sheet {
        object.key(&mut out, "sheet");
        push_jcs_string(&mut out, sheet);
    }
    if let Some(slide) = locator.slide {
        object.key(&mut out, "slide");
        out.push_str(&slide.to_string());
    }
    if let Some(span) = &locator.source_span {
        object.key(&mut out, "source_span");
        out.push_str(&format!(
            "{{\"end\":{},\"start\":{}}}",
            span.end, span.start
        ));
    }
    out.push('}');
    out
}

#[derive(Default)]
struct JcsObject {
    started: bool,
}

impl JcsObject {
    fn key(&mut self, out: &mut String, name: &str) {
        if self.started {
            out.push(',');
        }
        self.started = true;
        push_jcs_string(out, name);
        out.push(':');
    }
}

/// RFC 8785 的字符串转义：`"`、`\`、`\b`、`\t`、`\n`、`\f`、`\r` 用短转义，其余小于 0x20 的用 `\u00xx`（小写），其他原样。
fn push_jcs_string(out: &mut String, text: &str) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{0C}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            c if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// ECMAScript `Number::toString`（RFC 8785 第 3.2.2.3 节）作用于 f32 的最短往返十进制。非有限值不会出现（已拒收），写 `null` 兜底。
fn push_f32(out: &mut String, value: f32) {
    if !value.is_finite() {
        out.push_str("null");
        return;
    }
    if value == 0.0 {
        out.push('0');
        return;
    }
    if value < 0.0 {
        out.push('-');
    }
    // `{:e}` 给出最短往返的有效数字与十进制指数，如 1.5e0、1e-7、3.4028235e38。
    let scientific = format!("{:e}", value.abs());
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let k = digits.len() as i32;
    let n = exponent + 1;
    if k <= n && n <= 21 {
        out.push_str(&digits);
        out.extend(std::iter::repeat_n('0', (n - k) as usize));
    } else if 0 < n && n <= 21 {
        out.push_str(&digits[..n as usize]);
        out.push('.');
        out.push_str(&digits[n as usize..]);
    } else if -6 < n && n <= 0 {
        out.push_str("0.");
        out.extend(std::iter::repeat_n('0', (-n) as usize));
        out.push_str(&digits);
    } else {
        out.push_str(&digits[..1]);
        if k > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push('e');
        out.push(if n - 1 < 0 { '-' } else { '+' });
        out.push_str(&(n - 1).abs().to_string());
    }
}

#[cfg(test)]
#[path = "validate_tests.rs"]
mod tests;
