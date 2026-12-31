//! 文档中间表示（PRS-001，见 docs/specs/ir.md）。
//!
//! IR 由沙箱 worker 或解析器插件产出，属于不可信数据：反序列化时拒绝未知字段，
//! 核心还要重新计算块 ID、检查限额。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::common::Span;

/// 图谱发布一份资料允许的最大内容块数，worker 可据此提前选择读法。
pub const MAX_GRAPH_DOCUMENT_BLOCKS: u64 = 20_000;

/// IR 主版本。
pub const IR_VERSION: u32 = 1;

/// 一个文件解析后的中间表示。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Document {
    /// IR 主版本，当前为 1。
    pub ir_version: u32,
    /// 源文件内容的 SHA-256，小写十六进制。
    pub sha256: String,
    /// 源文件字节数。
    pub size: u64,
    /// 格式识别结果。
    pub format: FormatInfo,
    /// 产出本 IR 的解析器。
    pub parser: ParserInfo,
    /// 解析质量标记。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub quality: Vec<QualityFlag>,
    /// 块，按阅读顺序排列。
    pub blocks: Vec<Block>,
    /// 子文件：压缩包成员、邮件附件、嵌入对象与嵌入图片。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<ChildRef>,
    /// 外部引用：只记录，绝不访问（PRS-005）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub external_refs: Vec<ExternalRef>,
}

/// 格式识别结果（PRS-002）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FormatInfo {
    /// 按魔数与结构识别出的格式，如 `docx`、`pdf`、`unknown`。
    pub detected: String,
    /// 文件名中的扩展名（小写，不含点）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared_extension: Option<String>,
    /// 扩展名与识别结果不符。
    #[serde(default, skip_serializing_if = "crate::common::is_false")]
    pub extension_mismatch: bool,
    /// 文本类文档的字符编码（ING-010，ADR-0035 D52 第 5 点）；二进制没有这一项。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encoding: Option<TextEncoding>,
}

/// 文本类文档的字符编码（ING-010）。M1 只认这四种（ADR-0035 D52 第 8 点）：BOM、严格 UTF-8、无 BOM 的 UTF-16 按 NUL 分布、
/// 严格 GB18030，依次判定；都不成立按二进制处理（字符串兜底），IR 里没有这一项。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum TextEncoding {
    /// UTF-8（带或不带 BOM）。
    #[serde(rename = "utf-8")]
    Utf8,
    /// UTF-16 小端（带或不带 BOM）。
    #[serde(rename = "utf-16le")]
    Utf16Le,
    /// UTF-16 大端（带或不带 BOM）。
    #[serde(rename = "utf-16be")]
    Utf16Be,
    /// GB18030（GBK、GB2312 是它的子集）。
    #[serde(rename = "gb18030")]
    Gb18030,
}

impl TextEncoding {
    /// 全部取值，按判定顺序（ADR-0035 D52 第 3 点）。
    pub const ALL: [TextEncoding; 4] = [
        TextEncoding::Utf8,
        TextEncoding::Utf16Le,
        TextEncoding::Utf16Be,
        TextEncoding::Gb18030,
    ];

    /// 规范名（与序列化一致）：`utf-8`、`utf-16le`、`utf-16be`、`gb18030`。
    pub const fn as_str(self) -> &'static str {
        match self {
            TextEncoding::Utf8 => "utf-8",
            TextEncoding::Utf16Le => "utf-16le",
            TextEncoding::Utf16Be => "utf-16be",
            TextEncoding::Gb18030 => "gb18030",
        }
    }
}

/// 解析器标识（PRS-008）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ParserInfo {
    /// 解析器 ID。
    pub id: String,
    /// 解析器版本（语义化版本）。
    pub version: String,
}

/// 解析质量标记（PRS-007）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QualityFlag {
    /// 没有文本层，如扫描件。
    NoTextLayer,
    /// 文本顺序可能有误。
    PossiblyOutOfOrder,
    /// 部分内容解析失败。
    PartialFailure,
    /// 未识别的格式，内容来自字符串提取。
    UnparsedFormat,
    /// 使用了 OCR。
    OcrApplied,
    /// 文件已加密，需要密码。
    PasswordRequired,
    /// 输出超出限额被截断。
    Truncated,
    /// 文档（或其中一部分）已加密，本版只识别、不解密（ADR-0036 D66 第 4、9 点）：KeePass 数据库、整体加密的 Office 文档、
    /// PGP 加密数据、PKCS#12 / JKS 里加密的条目、加密的应用包等。与 [`QualityFlag::PasswordRequired`] 的区别：
    /// 这个不等口令，任务照常 `done`，没有等待用户补口令的意思；有 `password_required` 时不必再标它。
    Encrypted,
    /// 分卷压缩包（`.z01`、`.7z.001` 等，ADR-0036 D65 第 5 点）：只列出了本卷能列出的成员，其余卷不在库里，
    /// 没有回传子文件。任务照常 `done`。
    MultiVolume,
    /// 文档里有图片因 OCR 被关闭或不可用（缺模型、哈希不符）而没有识别（ADR-0037 D77 第 2 点，切片 6 新增）：
    /// `parse run --ocr-pending` 按它把文档重新入队。
    OcrSkipped,
    /// PDF 的文本层不可信（ADR-0038 D84 第 1 点，切片 7 新增）：至少有一页映射不出 Unicode 的字形（U+FFFD 与私用区字符）
    /// 超过三成且不少于 8 个，这些页的文本层不输出，改按扫描页整页 OCR（D85）。只追加，不改已有取值。
    GarbledTextLayer,
}

/// 块：IR 中的最小结构单元。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Block {
    /// 块 ID，由核心按规则重新计算（见 docs/specs/ir.md 第 5 节）。
    pub id: String,
    /// 块类型及其属性。
    pub kind: BlockKind,
    /// 块的纯文本；表格容器没有文本，文本在单元格子块中。
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    /// 定位信息。
    #[serde(default)]
    pub locator: Locator,
    /// 父块 ID。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// 隐藏原因；缺省表示可见（PRS-004）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<HiddenReason>,
    /// 文本来源。
    #[serde(default)]
    pub origin: TextOrigin,
    /// OCR 置信度，0–1。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
}

/// 块类型。来自 worker 与插件，属于不可信数据：各变体都拒绝未知字段（SBX-006）。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum BlockKind {
    /// 段落。
    Paragraph,
    /// 标题。
    Heading {
        /// 标题级别，从 1 开始。
        level: u8,
    },
    /// 列表项。
    ListItem {
        /// 嵌套层级，从 0 开始。
        level: u8,
    },
    /// 表格容器，文本在单元格子块中。
    Table {
        /// 行数。
        rows: u32,
        /// 列数。
        columns: u32,
    },
    /// 表格单元格。
    TableCell {
        /// 行号，从 0 开始。
        row: u32,
        /// 列号，从 0 开始。
        column: u32,
        /// 跨行数。
        row_span: u32,
        /// 跨列数。
        col_span: u32,
    },
    /// 代码。
    Code {
        /// 语言。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        language: Option<String>,
    },
    /// 配置项，`text` 为值。
    KeyValue {
        /// 完整键路径，如 `spring.datasource.password`。
        key: String,
    },
    /// 图片占位，OCR 结果作为其子块（`text_line`，`origin = ocr`）。多帧 GIF、多页 TIFF 每帧 / 每页一块（`locator.page`）。
    Image {
        /// 宽度（像素）。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<u32>,
        /// 高度（像素）。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height: Option<u32>,
        /// 这张图的 OCR 做了没有、为什么没做（ADR-0037 D76 第 1 点，切片 6 新增）。没有经过 OCR 流程的图片块（如容器解析器
        /// 产出的占位块）省略。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ocr: Option<OcrState>,
        /// OCR 配置标识（模型与参数的版本，如 `ppocrv6s-1`；ADR-0037 D73 第 4 点）。只在 `ocr = done` 时有。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ocr_profile: Option<String>,
        /// 这张图作为子文件回传时，子文件内容的 SHA-256（64 位小写十六进制）：父文档里的占位块经它找到子文档
        /// （ADR-0037 D78 第 2 点，切片 6 新增）。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        child_sha256: Option<String>,
        /// OCR 缓存键（ADR-0038 D86 第 3 点，切片 7 新增）：送进 OCR 的像素（宽、高与 RGB 字节）的 SHA-256，64 位小写十六进制。
        /// 只在 `ocr = done` 时有；核心在任务提交时按它把这张图的 OCR 行写进本文档的缓存。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ocr_key: Option<String>,
        /// 这张图的 OCR 行取自缓存、本次没有重新识别（ADR-0038 D86 第 4 点，切片 7 新增）。
        #[serde(default, skip_serializing_if = "crate::common::is_false")]
        ocr_cached: bool,
    },
    /// 一行文字：OCR 行或日志行。
    TextLine,
    /// 批注。
    Comment {
        /// 批注作者。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        author: Option<String>,
    },
    /// 修订。
    Revision {
        /// 修订类型。
        change: RevisionChange,
        /// 修订作者。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        author: Option<String>,
        /// 修订时间（ADR-0038 D83 第 1 点，切片 7 新增的可选属性）：文件里记录的原文（如 docx 的 `w:date`，ISO 8601），
        /// 不可信，只作展示；没有记录时省略。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        date: Option<String>,
    },
    /// 演讲者备注。
    Notes,
    /// 文档属性，`text` 为属性值。
    Metadata {
        /// 属性名，如 `author`、`company`、`last_modified_by`。
        name: String,
    },
    /// 容器的一个条目（压缩包成员、邮件附件、嵌入对象；ADR-0036 D61 第 5 点，切片 5 新增）。`text` 是成员路径或附件名
    /// （解码后的展示形式，untrusted），`locator.member` 同值；按条目在容器里的顺序排列，与 `children` 里回传了内容的
    /// 子文件按名字对应。目录、符号链接、被跳过与被截断的条目也各有一块（成员名本身就是线索），所以 `member` 块数通常多于
    /// `children` 的个数。除 `entry` 外的属性都是可选的：容器没有记录时省略。
    Member {
        /// 条目种类。
        entry: MemberEntry,
        /// 解压后的字节数（容器声明的值，untrusted；流式格式可能没有）。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<u64>,
        /// 在容器里占用的字节数（压缩后的大小；未压缩的格式等于 `size` 或省略）。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        packed_size: Option<u64>,
        /// 修改时间（Unix 时间，毫秒；负数表示 1970 年之前）。容器里记录的值，不可信，只作展示。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        modified: Option<i64>,
        /// 条目是否加密；容器看不出来时省略。为 `true` 的条目没有回传内容时，容器整体以 `password_required` 结束。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        encrypted: Option<bool>,
    },
    /// 图片里解出的二维码（ADR-0037 D76 第 3 点，切片 6 新增；PRS-014）：`text` 是解码出的内容（untrusted，原样），
    /// `locator.bbox` 是码在图上的位置（`px`），`parent` 是所在的 `image` 块。
    QrCode,
}

/// 图片块的 OCR 状态（[`BlockKind::Image`] 的 `ocr`，ADR-0037 D75、D76）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OcrState {
    /// 已识别（识别出零行也是这个）。
    Done,
    /// 小图标，不做 OCR（短边小于 24 像素或面积小于 4,096 像素，D75 第 2 点）。
    SkippedSmall,
    /// OCR 被关闭（`ocr.enabled = false` 或 `--no-ocr`，D77 第 2 点）；之后可用 `parse run --ocr-pending` 补做。
    SkippedDisabled,
    /// 时间预算用完，没来得及识别（D75 第 3 点）。
    SkippedBudget,
    /// OCR 组件不可用（运行时目录里没有模型文件，或哈希不符；`doctor` 报出）。
    SkippedUnavailable,
}

/// 容器条目的种类（[`BlockKind::Member`] 的 `entry`）。与导入条目的 `file` / `dir` / `link` 同名同义，多一种“其他”
/// （设备、FIFO 等不常见的条目，以及格式里归不了类的项）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemberEntry {
    /// 普通文件。
    File,
    /// 目录。
    Dir,
    /// 符号链接、硬链接等名称代理：只列名，不跟随、不回传内容（链接目标在 `text` 里）。
    Link,
    /// 其他。
    Other,
}

/// 修订类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RevisionChange {
    /// 插入。
    Inserted,
    /// 删除。
    Deleted,
}

/// 隐藏原因（PRS-004）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HiddenReason {
    /// 隐藏的工作表。
    Sheet,
    /// 深度隐藏的工作表（界面中无法取消隐藏）。
    VeryHiddenSheet,
    /// 隐藏行。
    Row,
    /// 隐藏列。
    Column,
    /// 隐藏的幻灯片。
    Slide,
    /// 隐藏文字（如 Word 隐藏格式、白色或极小字号）。
    Text,
    /// 其他。
    Other,
    /// 修订里被删除的文字（Word 的 `w:del` / `w:moveFrom`，ADR-0038 D83 第 1 点，切片 7 新增）：不在现行正文里，但仍是线索
    /// （如改掉的旧口令）。只追加，不改已有取值。
    Revision,
}

/// 文本来源。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TextOrigin {
    /// 文件自带的文本。
    #[default]
    Native,
    /// OCR 识别结果。
    Ocr,
    /// 从二进制中提取的可见字符串（PRS-011）。
    Strings,
}

/// 定位信息（见 docs/specs/ir.md 第 4 节）。
#[derive(Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Locator {
    /// 页码，从 1 开始。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<u32>,
    /// 坐标框。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bbox: Option<BBox>,
    /// 工作表名。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet: Option<String>,
    /// 单元格，A1 表示法；合并单元格写区域，如 `B3:C4`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cell: Option<String>,
    /// 幻灯片序号，从 1 开始。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slide: Option<u32>,
    /// 起始行号，从 1 开始。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_start: Option<u32>,
    /// 结束行号（含）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_end: Option<u32>,
    /// 容器内路径或附件名。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member: Option<String>,
    /// 块在源文件解码后文本中的字节区间。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_span: Option<Span>,
    /// 记录号（从 1 开始）：Windows 事件日志（`.evtx`）的事件记录号 `EventRecordID`（ADR-0036 D66 第 7 点，切片 5 新增）。
    /// 核心计算块 ID 时 locator 按 JCS 序列化，键的次序是字典序，与本结构体里字段的先后无关。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record: Option<u64>,
    /// 解析得到的字段与记录证据。块 ID 的定位摘要不包含结构证据。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structure: Option<FieldStructure>,
}

pub const FIELD_STRUCTURE_VERSION: u8 = 1;
pub const FIELD_PATH_MAX_SEGMENTS: usize = 64;
pub const FIELD_PATH_MAX_BYTES: usize = 4096;

/// 字段的原始结构。键里的点或方括号属于该键本身。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FieldStructure {
    #[schemars(range(min = 1, max = 1))]
    pub version: u8,
    #[schemars(length(min = 1, max = 64))]
    pub path: Vec<FieldPathSegment>,
    /// 配对模式从原文确定的标签。普通字段直接取路径末段。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1, max = 256))]
    pub label: Option<String>,
    pub record: FieldRecord,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum FieldPathSegment {
    Key {
        #[schemars(length(min = 1, max = 4096))]
        name: String,
    },
    Index {
        index: u32,
    },
    Element {
        #[schemars(length(min = 1, max = 4096))]
        name: String,
        occurrence: u32,
    },
    Attribute {
        #[schemars(length(min = 1, max = 4096))]
        name: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FieldRecord {
    pub kind: FieldRecordKind,
    /// 记录起点在解码后的 UTF-8 文本中的字节偏移。
    pub start: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FieldRecordKind {
    Object,
    ArrayElement,
    Section,
    Element,
    Dictionary,
}

impl FieldStructure {
    pub fn field_label(&self) -> Option<&str> {
        self.label.as_deref().or_else(|| match self.path.last()? {
            FieldPathSegment::Key { name }
            | FieldPathSegment::Element { name, .. }
            | FieldPathSegment::Attribute { name } => Some(name),
            FieldPathSegment::Index { .. } => None,
        })
    }

    /// 供规则尝试具有确定分段的键路径。含有路径分隔符的字面键只能整段匹配。
    pub fn rule_path(&self) -> Option<String> {
        let mut path = String::new();
        for (i, part) in self.path.iter().enumerate() {
            match part {
                FieldPathSegment::Key { name }
                | FieldPathSegment::Element { name, .. }
                | FieldPathSegment::Attribute { name } => {
                    let name = if i + 1 == self.path.len() {
                        self.label.as_deref().unwrap_or(name)
                    } else {
                        name
                    };
                    if name.is_empty() || name.contains(['.', '[', ']', '@', '/', ':', '\\']) {
                        return None;
                    }
                    if !path.is_empty() {
                        path.push('.');
                    }
                    path.push_str(name);
                }
                FieldPathSegment::Index { index } => {
                    use std::fmt::Write;
                    let _ = write!(path, "[{index}]");
                }
            }
        }
        Some(path)
    }

    /// 仅校验证据自身的上限与字符串形状，记录锚点由帧校验器核对。
    pub fn bounded(&self, max_string: usize) -> bool {
        let valid =
            |name: &str| !name.is_empty() && name.len() <= max_string && !name.contains('\0');
        self.version == FIELD_STRUCTURE_VERSION
            && self.path.len() <= FIELD_PATH_MAX_SEGMENTS
            && !self.path.is_empty()
            && self.label.as_ref().is_none_or(|label| label.len() <= 256)
            && self.label.as_deref().is_none_or(valid)
            && self.path.iter().all(|part| match part {
                FieldPathSegment::Key { name }
                | FieldPathSegment::Element { name, .. }
                | FieldPathSegment::Attribute { name } => valid(name),
                FieldPathSegment::Index { .. } => true,
            })
            && self
                .path
                .iter()
                .fold(self.label.as_ref().map_or(0, String::len), |sum, part| {
                    sum.saturating_add(match part {
                        FieldPathSegment::Key { name } | FieldPathSegment::Attribute { name } => {
                            name.len() + 2
                        }
                        FieldPathSegment::Element { name, .. } => name.len() + 13,
                        FieldPathSegment::Index { .. } => 12,
                    })
                })
                <= FIELD_PATH_MAX_BYTES
    }
}

/// 坐标框，原点在左上角。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BBox {
    /// 左上角横坐标。
    pub x: f32,
    /// 左上角纵坐标。
    pub y: f32,
    /// 宽度。
    pub width: f32,
    /// 高度。
    pub height: f32,
    /// 坐标单位。
    pub unit: BBoxUnit,
}

/// 坐标单位。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BBoxUnit {
    /// 点（PDF）。
    Pt,
    /// 像素（图片）。
    Px,
}

/// 子文件。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChildRef {
    /// 子文件名：压缩包内路径、附件名或嵌入对象名。解码后的展示形式（untrusted）：原样保留，含 `../`、绝对路径、盘符、
    /// 控制字符；只用于展示与按最后一段的扩展名分派，从不当作文件系统路径（ADR-0036 D61 第 6 点）。解码有损时另带 `name_raw`。
    pub name: String,
    /// 子文件内容的 SHA-256，64 位小写十六进制。**总是有值**：`child` 帧可以不带哈希（流式格式的大成员，发送前算不出来；
    /// 规范第 8.5、8.7 节），但 worker 发送数据时边发边算，所以 `ir-refs` 里的这一项照常必填。核心不采信它：一律以自己边收边算的
    /// 值为准（派生对象 ID、落库），帧里的值只做一致性核对，不符是协议违规。
    pub sha256: String,
    /// 子文件字节数。
    pub size: u64,
    /// 与父文件的关系。
    pub relation: ChildRelation,
    /// 名称的无损原始字节（Base64；解码后至多 [`NAME_RAW_MAX_BYTES`] 字节，untrusted）。名称不是严格合法的 UTF-8 时带：
    /// 展示形式 `name` 由它按 `name_encoding` 解码而来；名称本来就是 UTF-8 时不带。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub name_raw: Option<String>,
    /// `name_raw` 解码成 `name` 时用的编码（ADR-0036 D64）。只认这四种；Big5、Shift-JIS 等解成乱码的也按 CP437 标。没有 `name_raw` 时不带。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name_encoding: Option<NameEncoding>,
    /// 容器里记录的修改时间（Unix 毫秒，untrusted，只作展示）；进成员出处的 `file_modified_ms`。容器没有记录时不带。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified: Option<i64>,
}

/// `ChildRef.name_raw` 解码后的字节上限（ADR-0036 D61 第 6 点：同导入的 `path_raw`，至多 4 KiB）。核心复核，超出拒收。
pub const NAME_RAW_MAX_BYTES: usize = 4096;

/// 成员名的编码（[`ChildRef::name_encoding`]，ADR-0036 D64）：只认 UTF-8、GB18030、UTF-16、CP437，与文本类文档的判定
/// （D52 第 8 点）一致。ZIP 条目名：标志位 11 或 Info-ZIP Unicode Path 扩展字段 → `utf-8`；严格合法且含非 ASCII → `utf-8`；
/// 严格 GB18030 → `gb18030`；否则 `cp437`。tar 同 ZIP 的后三步，PAX 头 → `utf-8`；7z 与 msg → `utf-16`；RAR5 → `utf-8`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum NameEncoding {
    /// UTF-8。
    #[serde(rename = "utf-8")]
    Utf8,
    /// GB18030（GBK、GB2312 是它的子集）。
    #[serde(rename = "gb18030")]
    Gb18030,
    /// UTF-16（小端或大端，由 BOM 或 NUL 分布定）。
    #[serde(rename = "utf-16")]
    Utf16,
    /// CP437（DOS 的旧代码页；认不出别的编码时的兜底）。
    #[serde(rename = "cp437")]
    Cp437,
}

impl NameEncoding {
    /// 全部取值，按判定的先后。
    pub const ALL: [NameEncoding; 4] = [
        NameEncoding::Utf8,
        NameEncoding::Gb18030,
        NameEncoding::Utf16,
        NameEncoding::Cp437,
    ];

    /// 规范名（与序列化一致）。
    pub const fn as_str(self) -> &'static str {
        match self {
            NameEncoding::Utf8 => "utf-8",
            NameEncoding::Gb18030 => "gb18030",
            NameEncoding::Utf16 => "utf-16",
            NameEncoding::Cp437 => "cp437",
        }
    }
}

/// 子文件与父文件的关系（ING-009）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ChildRelation {
    /// 压缩包成员。
    ArchiveMember,
    /// 邮件附件。
    Attachment,
    /// 嵌入对象（如 OLE 对象）。
    EmbeddedObject,
    /// 嵌入图片。
    EmbeddedImage,
}

/// 外部引用（PRS-005）。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExternalRef {
    /// 引用类型。
    pub kind: ExternalRefKind,
    /// 引用目标（URL、UNC 路径等），原样记录。
    pub target: String,
    /// 出现该引用的块。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub block_id: Option<String>,
}

/// 外部引用类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExternalRefKind {
    /// 远程模板。
    RemoteTemplate,
    /// 外链图片。
    ExternalImage,
    /// UNC 路径。
    UncPath,
    /// 超链接。
    Hyperlink,
    /// PDF URI 动作。
    PdfUri,
    /// PDF Launch 动作。
    PdfLaunch,
    /// 其他。
    Other,
}

/// 本文件登记的契约（ARC-006）。新增对外类型时在这里加一行，再运行 `cargo xtask schema`。
pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::contract;
    vec![contract::<Document>("ir.document", IR_VERSION)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Document {
        Document {
            ir_version: IR_VERSION,
            sha256: "0".repeat(64),
            size: 42,
            format: FormatInfo {
                detected: "properties".into(),
                declared_extension: Some("properties".into()),
                extension_mismatch: false,
                encoding: Some(TextEncoding::Utf8),
            },
            parser: ParserInfo {
                id: "clairmap.config".into(),
                version: "0.1.0".into(),
            },
            quality: Vec::new(),
            blocks: vec![Block {
                id: "blk_00000000000000000000000000000000".into(),
                kind: BlockKind::KeyValue {
                    key: "spring.datasource.password".into(),
                },
                text: "Admin@123".into(),
                locator: Locator {
                    line_start: Some(3),
                    line_end: Some(3),
                    ..Locator::default()
                },
                parent: None,
                hidden: None,
                origin: TextOrigin::Native,
                confidence: None,
            }],
            children: Vec::new(),
            external_refs: Vec::new(),
        }
    }

    #[test]
    fn prs_001_document_roundtrips_through_json() {
        let document = sample();
        let json = serde_json::to_string(&document).expect("序列化");
        let back: Document = serde_json::from_str(&json).expect("反序列化");
        assert!(document == back);
    }

    #[test]
    fn prs_001_unknown_fields_are_rejected() {
        let mut value = serde_json::to_value(sample()).expect("序列化");
        value["unexpected"] = serde_json::json!(true);
        assert!(serde_json::from_value::<Document>(value).is_err());
    }

    // REQ: ING-010
    #[test]
    fn ing_010_encoding_is_an_optional_field_with_the_four_m1_encodings() {
        // 新增的可选字段：没有它也能读（切片 4 之前的 IR），二进制文档不输出它。
        let mut value = serde_json::to_value(sample()).expect("序列化");
        assert_eq!(value["format"]["encoding"], serde_json::json!("utf-8"));
        value["format"]
            .as_object_mut()
            .expect("对象")
            .remove("encoding");
        let back: Document = serde_json::from_value(value.clone()).expect("没有 encoding 也能读");
        assert!(back.format.encoding.is_none());
        let binary = serde_json::to_value(&back).expect("序列化");
        assert!(binary["format"].get("encoding").is_none(), "None 不输出");
        let names: Vec<&str> = TextEncoding::ALL.iter().map(|e| e.as_str()).collect();
        assert_eq!(names, ["utf-8", "utf-16le", "utf-16be", "gb18030"]);
        for encoding in TextEncoding::ALL {
            let literal = serde_json::to_value(encoding).expect("序列化");
            assert_eq!(literal, serde_json::json!(encoding.as_str()));
            assert_eq!(
                serde_json::from_value::<TextEncoding>(literal).expect("反序列化"),
                encoding
            );
        }
        assert!(serde_json::from_value::<TextEncoding>(serde_json::json!("shift-jis")).is_err());
        value["format"]["encoding"] = serde_json::json!("big5");
        assert!(
            serde_json::from_value::<Document>(value).is_err(),
            "M1 只认四种"
        );
    }

    // REQ: PRS-004（encrypted 与 record，ADR-0036 D66）；成员块与子文件引用的新字段（D61 第 5、6 点）由函数名归 ING-009
    #[test]
    fn ing_009_member_blocks_and_child_reference_extensions_roundtrip_and_stay_optional() {
        let mut document = sample();
        document.blocks.push(Block {
            id: "blk_00000000000000000000000000000001".into(),
            kind: BlockKind::Member {
                entry: MemberEntry::File,
                size: Some(12),
                packed_size: Some(5),
                modified: Some(1_700_000_000_000),
                encrypted: Some(true),
            },
            text: "a/b/c.txt".into(),
            locator: Locator {
                member: Some("a/b/c.txt".into()),
                record: Some(42),
                ..Locator::default()
            },
            parent: None,
            hidden: None,
            origin: TextOrigin::Native,
            confidence: None,
        });
        // 目录条目：除 entry 外都省略。
        document.blocks.push(Block {
            id: "blk_00000000000000000000000000000002".into(),
            kind: BlockKind::Member {
                entry: MemberEntry::Dir,
                size: None,
                packed_size: None,
                modified: None,
                encrypted: None,
            },
            text: "a/".into(),
            locator: Locator {
                member: Some("a/".into()),
                ..Locator::default()
            },
            parent: None,
            hidden: None,
            origin: TextOrigin::Native,
            confidence: None,
        });
        document.quality.push(QualityFlag::Encrypted);
        document.children.push(ChildRef {
            name: "中文.txt".into(),
            sha256: "ab".repeat(32),
            size: 12,
            relation: ChildRelation::ArchiveMember,
            name_raw: Some("5Lit5paHLnR4dA==".into()),
            name_encoding: Some(NameEncoding::Gb18030),
            modified: Some(1_700_000_000_000),
        });
        let value = serde_json::to_value(&document).expect("序列化");
        let member = &value["blocks"][1];
        assert_eq!(member["kind"]["type"], "member");
        assert_eq!(
            member["kind"],
            serde_json::json!({
                "type": "member", "entry": "file", "size": 12, "packed_size": 5,
                "modified": 1_700_000_000_000_i64, "encrypted": true
            })
        );
        assert_eq!(member["locator"]["record"], 42);
        assert_eq!(member["locator"]["member"], "a/b/c.txt");
        assert_eq!(
            value["blocks"][2]["kind"],
            serde_json::json!({ "type": "member", "entry": "dir" }),
            "没有记录的属性不输出"
        );
        assert_eq!(value["quality"], serde_json::json!(["encrypted"]));
        let child = &value["children"][0];
        assert_eq!(child["name_raw"], "5Lit5paHLnR4dA==");
        assert_eq!(child["name_encoding"], "gb18030");
        assert_eq!(child["modified"], 1_700_000_000_000_i64);
        assert_eq!(child["sha256"], "ab".repeat(32));
        assert!(document == serde_json::from_value::<Document>(value).expect("反序列化"));

        // 切片 5 之前的输出没有这些字段，照样读得回来；新的可选字段为空时不输出。
        let mut old = serde_json::to_value(sample()).expect("序列化");
        old["blocks"][0]["locator"]["record"] = serde_json::json!(7);
        let back: Document = serde_json::from_value(old.clone()).expect("旧输出可读");
        assert_eq!(back.blocks[0].locator.record, Some(7));
        assert!(back.quality.is_empty() && back.children.is_empty());
        let none = Locator::default();
        assert!(
            serde_json::to_value(none)
                .expect("序列化")
                .get("record")
                .is_none()
        );

        // 条目种类与编码的取值固定；不认识的值被拒绝。
        for (entry, text) in [
            (MemberEntry::File, "file"),
            (MemberEntry::Dir, "dir"),
            (MemberEntry::Link, "link"),
            (MemberEntry::Other, "other"),
        ] {
            assert_eq!(
                serde_json::to_value(entry).expect("序列化"),
                serde_json::json!(text)
            );
        }
        let names: Vec<&str> = NameEncoding::ALL.iter().map(|e| e.as_str()).collect();
        assert_eq!(names, ["utf-8", "gb18030", "utf-16", "cp437"]);
        for encoding in NameEncoding::ALL {
            let literal = serde_json::to_value(encoding).expect("序列化");
            assert_eq!(literal, serde_json::json!(encoding.as_str()));
            assert_eq!(
                serde_json::from_value::<NameEncoding>(literal).expect("反序列化"),
                encoding
            );
        }
        assert!(serde_json::from_value::<NameEncoding>(serde_json::json!("shift-jis")).is_err());
        let mut bad = serde_json::to_value(document.clone()).expect("序列化");
        bad["blocks"][1]["kind"]["entry"] = serde_json::json!("symlink");
        assert!(serde_json::from_value::<Document>(bad).is_err());
        let mut bad = serde_json::to_value(document.clone()).expect("序列化");
        bad["blocks"][1]["kind"]["compressed"] = serde_json::json!(5);
        assert!(
            serde_json::from_value::<Document>(bad).is_err(),
            "条目里的未知字段"
        );
        let mut bad = serde_json::to_value(document.clone()).expect("序列化");
        bad["children"][0]["name_raw_b64"] = serde_json::json!("AA==");
        assert!(
            serde_json::from_value::<Document>(bad).is_err(),
            "成员原始字节只有一种写法"
        );
        assert_eq!(NAME_RAW_MAX_BYTES, 4096);
        let lit = |flag: QualityFlag| serde_json::to_value(flag).expect("序列化");
        assert_eq!(lit(QualityFlag::Encrypted), "encrypted");
        assert_eq!(lit(QualityFlag::PasswordRequired), "password_required");
        assert_eq!(lit(QualityFlag::MultiVolume), "multi_volume");
    }
}
