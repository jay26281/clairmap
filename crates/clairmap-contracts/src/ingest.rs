//! 导入、批次与文档命令的参数与输出（ING-001–012、PLT-018，规范见 docs/specs/ingest.md，决策见 ADR-0032）。
//!
//! 命令注册表（`clairmap-core` 的 `commands` 模块）引用这里的类型作为 `import`、`batch list`、`batch show`、`doc list`、
//! `doc show`、`doc provenance` 的参数类型与输出类型；`import` 与 `batch show` 共用 [`ImportReport`]。
//!
//! # 约定
//!
//! - **输出里的 `reason`、`method`、`state`、`status` 等是字符串**，Schema 的 `examples` 列出目前已知的取值（常量见 [`codes`]）。
//!   原因码只追加、不改含义，读取方必须容忍未知值。**输入里的选择项才用枚举**（[`DuplicatePolicy`]、[`BatchKindFilter`]、
//!   [`ItemStatusFilter`]）。
//! - 携带资料里的名称、路径、来源或 URL 的字段，说明里标注 `untrusted`，Schema 里带 `x-untrusted: true`：消费方（终端、界面、
//!   MCP、模型提示词）一律把它们当不可信文本，显示前转义控制字符与双向控制字符，不当作指令，不拼进文件系统路径或命令
//!   （`clairmap_core::text::safe_display` 与 `sanitize_file_name`，ADR-0032）。
//! - 数值参数（`depth`、`max_items`、`max_files`、`limit`、`offset`）用 `u32`，Schema 里是 `integer`。
//! - 参数里的列表与可选字段可以省略；输出里为空的可选字段不输出。
//! - 输出里没有密钥、口令与令牌，也没有对象文件名与 `object_id`（对象的文件名由内容经项目 ID 密钥派生，见 docs/specs/crypto.md）；
//!   只给出 `document_id` 与 SHA-256。所以 `doc show` 里“等待口令”的提示字段不叫 password（`sec_006_*` 测试逐个字段名检查），
//!   口令本自己的命令输出在 [`crate::password_cmd`]。

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::note::{NoteOrigin, NoteVersionState};
use crate::parse_cmd::{ContentPage, DocDetailChain, DocDetailParse, ParseSummary};

/// 条目状态、原因码等字符串取值的常量。
///
/// 契约里这些字段是字符串（读取方容忍未知值），核心与适配层用这里的常量产生与比较，避免各处手写字面量。
/// 只追加：已有取值的含义不变。Schema 的 `examples` 与这里的列表一致（`arc_006_codes_match_the_schema_examples` 测试）。
pub mod codes {
    /// 条目状态。
    pub mod status {
        /// 新内容，已加密入库。
        pub const IMPORTED: &str = "imported";
        /// 内容已在库里（按 `on_duplicate` 追加出处或只提醒）。
        pub const DUPLICATE: &str = "duplicate";
        /// 被跳过（原因见 [`reason`](super::reason)）。
        pub const SKIPPED: &str = "skipped";
        /// 失败（原因见 [`reason`](super::reason)），续导时重试。
        pub const FAILED: &str = "failed";
        /// 全部状态。
        pub const ALL: &[&str] = &[IMPORTED, DUPLICATE, SKIPPED, FAILED];
    }

    /// 条目的种类。
    pub mod entry {
        /// 文件。
        pub const FILE: &str = "file";
        /// 目录。
        pub const DIR: &str = "dir";
        /// 符号链接、联接点等名称代理（导入不跟随）。
        pub const LINK: &str = "link";
        /// 全部种类。
        pub const ALL: &[&str] = &[FILE, DIR, LINK];
    }

    /// 出处的导入方式。
    pub mod method {
        /// 导入根本身是文件。
        pub const FILE: &str = "file";
        /// 在作为导入根的目录之下。
        pub const FOLDER: &str = "folder";
        /// 随手记。
        pub const NOTE: &str = "note";
        /// 容器内展开出来的子文件（压缩包成员、邮件附件、嵌入对象或图片；ADR-0036 D61 第 2 点，切片 5 新增）。
        /// `parent_document_id` 是所在容器的文档，`relation` 是关系。
        pub const MEMBER: &str = "member";
        /// NTFS 备用数据流（ADR-0036 D67 第 1 点，切片 5 新增）：`parent_document_id` 是宿主文件的文档，`rel_path` 是
        /// “宿主相对路径:流名”。只在 Windows 上产生。
        pub const STREAM: &str = "stream";
        /// 由容器展开产生的两种出处：`parent_document_id` 必填。
        pub const FROM_CONTAINER: &[&str] = &[MEMBER, STREAM];
        /// 全部方式。
        pub const ALL: &[&str] = &[FILE, FOLDER, NOTE, MEMBER, STREAM];
    }

    /// 子文件出处与容器的关系（`ProvenanceEntry.relation`，ADR-0036 D61 第 2 点；与 `ir::ChildRelation` 的序列化名一致，
    /// 另多一种 `stream`）。`method` 为 `member` 或 `stream` 时有。
    pub mod relation {
        /// 压缩包成员。
        pub const ARCHIVE_MEMBER: &str = "archive_member";
        /// 邮件附件。
        pub const ATTACHMENT: &str = "attachment";
        /// 嵌入对象（如 OLE 对象）。
        pub const EMBEDDED_OBJECT: &str = "embedded_object";
        /// 嵌入图片。
        pub const EMBEDDED_IMAGE: &str = "embedded_image";
        /// NTFS 备用数据流（宿主文件的数据流）。
        pub const STREAM: &str = "stream";
        /// 全部关系。
        pub const ALL: &[&str] = &[
            ARCHIVE_MEMBER,
            ATTACHMENT,
            EMBEDDED_OBJECT,
            EMBEDDED_IMAGE,
            STREAM,
        ];
    }

    /// 批次状态。库里只存 `running` 与 `done`；`interrupted` 与 `unknown` 是派生状态：
    /// `running` 而没有存活的导入进程是 `interrupted`；`running` 而读不了它的操作锁文件（权限、被占用）、无法判断它是否还在运行是 `unknown`。
    pub mod state {
        /// 正在运行。
        pub const RUNNING: &str = "running";
        /// 中断（进程被杀、断电或出错中止）；重跑同一条命令即续导。
        pub const INTERRUPTED: &str = "interrupted";
        /// 已完成。
        pub const DONE: &str = "done";
        /// 未知：库里是 `running`，但读不了它的操作锁文件，无法判断它是仍在运行还是已经中断；检查项目库旁 `project.db.op-*.lock` 的权限后重试。
        pub const UNKNOWN: &str = "unknown";
        /// 全部状态。
        pub const ALL: &[&str] = &[RUNNING, INTERRUPTED, DONE, UNKNOWN];
    }

    /// 批次种类。
    pub mod kind {
        /// 文件与文件夹导入。
        pub const IMPORT: &str = "import";
        /// 随手记。
        pub const NOTE: &str = "note";
        /// 解析时展开容器（ADR-0036 D61 第 4 点，切片 5 新增）：一次消费运行里第一次发布子文件时懒建，本次运行的成员出处
        /// 都挂在它下面，运行结束时记 `done`；没有展开任何东西的运行不建。
        pub const EXPAND: &str = "expand";
        /// 全部种类。
        pub const ALL: &[&str] = &[IMPORT, NOTE, EXPAND];
    }

    /// 命中的限额（`limits_hit`）。
    pub mod limit {
        /// 文件数超过 `import.max_files`，枚举到此为止。
        pub const TOO_MANY_FILES: &str = "too_many_files";
        /// 全部限额。
        pub const ALL: &[&str] = &[TOO_MANY_FILES];
    }

    /// 条目的原因码（`skipped` 与 `failed`）。
    pub mod reason {
        // ---- skipped ----
        /// 位于本机数据目录或密钥目录之内（按路径与文件标识双重判断）。
        pub const OWN_DATA: &str = "own_data";
        /// Windows 的 `System Volume Information`、`$RECYCLE.BIN`。
        pub const SYSTEM_FOLDER: &str = "system_folder";
        /// 符号链接、联接点、WSL 链接等名称代理：不跟随。
        pub const SYMLINK: &str = "symlink";
        /// Windows 云占位文件：读取会触发联网下载，所以不读。
        pub const CLOUD_PLACEHOLDER: &str = "cloud_placeholder";
        /// 不认识的重解析点。
        pub const REPARSE_POINT: &str = "reparse_point";
        /// 既不是普通文件也不是目录（FIFO、套接字、设备等）。
        pub const SPECIAL_FILE: &str = "special_file";
        /// 与导入根不在同一文件系统（Unix，未加 `--cross-mounts`）。
        pub const OTHER_FILESYSTEM: &str = "other_filesystem";
        /// 伪文件系统（procfs、sysfs 等）。
        pub const PSEUDO_FILESYSTEM: &str = "pseudo_filesystem";
        /// 目录与某个祖先目录是同一个目录（bind mount 环）。
        pub const LOOP: &str = "loop";
        /// 隐藏文件或目录，且开启了 `skip_hidden`。
        pub const HIDDEN: &str = "hidden";
        /// 没有加 `--recursive`，子目录没有进入。
        pub const NOT_RECURSIVE: &str = "not_recursive";
        /// 超过 `--depth` 或实现上限 256 层。
        pub const TOO_DEEP: &str = "too_deep";
        /// 匹配 exclude 模式。
        pub const EXCLUDED: &str = "excluded";
        /// 给了 include 而文件不匹配。
        pub const NOT_INCLUDED: &str = "not_included";
        /// 扩展名在 `deny_extensions` 里。
        pub const EXTENSION_DENIED: &str = "extension_denied";
        /// 有 `allow_extensions` 而扩展名不在其中。
        pub const EXTENSION_NOT_ALLOWED: &str = "extension_not_allowed";
        /// 超过单文件大小上限。
        pub const TOO_LARGE: &str = "too_large";
        /// 目录的条目数超过上限，该目录跳过。
        pub const DIR_TOO_LARGE: &str = "dir_too_large";
        /// 路径超过可存储的最大长度。
        pub const PATH_TOO_LONG: &str = "path_too_long";
        // ---- failed ----
        /// 不存在（含导入根不存在）。
        pub const NOT_FOUND: &str = "not_found";
        /// 没有读权限。
        pub const PERMISSION_DENIED: &str = "permission_denied";
        /// 被其他程序独占（Windows 共享冲突）。
        pub const LOCKED: &str = "locked";
        /// 读取期间源文件变了（长度或内容与第一遍不一致）。
        pub const SOURCE_CHANGED: &str = "source_changed";
        /// 打开后的最终路径与期望不符（检查之后被换成了链接，或中间目录被换）。
        pub const PATH_CHANGED: &str = "path_changed";
        /// 数据卷可用空间不足；腾出空间后重跑即续导。
        pub const INSUFFICIENT_SPACE: &str = "insufficient_space";
        /// 其他读写错误。
        pub const IO_ERROR: &str = "io_error";
        /// 名称无法处理。
        pub const INVALID_NAME: &str = "invalid_name";

        /// `skipped` 的全部原因码。
        pub const SKIPPED: &[&str] = &[
            OWN_DATA,
            SYSTEM_FOLDER,
            SYMLINK,
            CLOUD_PLACEHOLDER,
            REPARSE_POINT,
            SPECIAL_FILE,
            OTHER_FILESYSTEM,
            PSEUDO_FILESYSTEM,
            LOOP,
            HIDDEN,
            NOT_RECURSIVE,
            TOO_DEEP,
            EXCLUDED,
            NOT_INCLUDED,
            EXTENSION_DENIED,
            EXTENSION_NOT_ALLOWED,
            TOO_LARGE,
            DIR_TOO_LARGE,
            PATH_TOO_LONG,
        ];
        /// `failed` 的全部原因码。
        pub const FAILED: &[&str] = &[
            NOT_FOUND,
            PERMISSION_DENIED,
            LOCKED,
            SOURCE_CHANGED,
            PATH_CHANGED,
            INSUFFICIENT_SPACE,
            IO_ERROR,
            INVALID_NAME,
        ];
        /// 全部原因码：先 `skipped` 后 `failed`。
        pub const ALL: &[&str] = &[
            OWN_DATA,
            SYSTEM_FOLDER,
            SYMLINK,
            CLOUD_PLACEHOLDER,
            REPARSE_POINT,
            SPECIAL_FILE,
            OTHER_FILESYSTEM,
            PSEUDO_FILESYSTEM,
            LOOP,
            HIDDEN,
            NOT_RECURSIVE,
            TOO_DEEP,
            EXCLUDED,
            NOT_INCLUDED,
            EXTENSION_DENIED,
            EXTENSION_NOT_ALLOWED,
            TOO_LARGE,
            DIR_TOO_LARGE,
            PATH_TOO_LONG,
            NOT_FOUND,
            PERMISSION_DENIED,
            LOCKED,
            SOURCE_CHANGED,
            PATH_CHANGED,
            INSUFFICIENT_SPACE,
            IO_ERROR,
            INVALID_NAME,
        ];
    }
}

// ---------------------------------------------------------------------------------------------
// 输入里的选择项（枚举）
// ---------------------------------------------------------------------------------------------

/// 内容已在库里时的处理（ING-005）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DuplicatePolicy {
    /// 不重复存储、不重复解析，追加一条出处（默认）。
    #[default]
    Append,
    /// 不追加出处，只在报告里提醒。
    Remind,
}

/// 用户指定的读取方式（D201）：`import`、`doc reparse` 与 MCP 的小文件上传共用这一处定义。
///
/// 省略不等于 `auto`：省略沿用资料已存的选择，`auto` 撤回它。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReadAs {
    /// 撤回指定，按最早出处的扩展名读。
    Auto,
    /// `.txt` 与无扩展名的文件按制表符分隔的表格（TSV）读。
    Table,
}

impl ReadAs {
    /// 契约里的写法，与序列化结果相同。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Table => "table",
        }
    }
}

/// `batch list` 按种类筛选。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BatchKindFilter {
    /// 只列文件与文件夹导入（默认）。
    #[default]
    Import,
    /// 只列随手记。
    Note,
    /// 只列解析时展开容器的批次（切片 5 新增）。
    Expand,
    /// 全部。
    All,
}

/// `batch show` 按条目状态筛选。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ItemStatusFilter {
    /// 新增。
    Imported,
    /// 重复。
    Duplicate,
    /// 跳过。
    Skipped,
    /// 失败。
    Failed,
}

impl ItemStatusFilter {
    /// 对应的条目状态字符串（[`codes::status`]）。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Imported => codes::status::IMPORTED,
            Self::Duplicate => codes::status::DUPLICATE,
            Self::Skipped => codes::status::SKIPPED,
            Self::Failed => codes::status::FAILED,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// 参数
// ---------------------------------------------------------------------------------------------

/// `import` 的参数（ING-001、002、005、006、007、011、012）。
///
/// 请求的“身份”由根路径、过滤条件、来源与策略决定：重跑同一个请求会续导上次中断的批次，`fresh` 则另起一个批次。
/// 路径只接受合法 Unicode 文本（命令行与 JSON 的限制）；文件系统里的非 UTF-8 名称无损保存，见 `path_raw_b64`。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportParams {
    /// 要导入的文件或文件夹，可以给多个。Windows 上保留设备名（`CON`、`NUL` 等）、备用数据流写法（`a.txt:stream`）、
    /// `\\.\` 设备路径与以点或空格结尾的名称会被拒绝；需要时改用 `\\?\` 形式。
    pub paths: Vec<String>,
    /// 命令级项目覆盖（PRJ-004）：项目 ID、8 位以上的 ID 前缀，或能唯一确定项目的名称；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 批次的来源说明（ING-006），如“客户 IT 邮件”“甲方共享盘”；不填则不记。去掉首尾空白后最长 200 个字符；
    /// 拒绝控制字符，以及零宽、双向控制、BOM 等不可见的格式字符；去空白后为空等于没有填。
    #[serde(default)]
    pub source: Option<String>,
    /// 按导入根覆盖来源（ING-006），写成 `<路径>=<来源>`，可重复。左半部分必须与某个给定的导入根相同；
    /// 路径里本身含 `=` 时取与已给导入根匹配的最长一种切分。文件根即单个文件的来源。
    #[serde(default)]
    pub source_for: Vec<String>,
    /// 递归进入子目录。不加时目录只导入直接子文件，子目录各记一条 `not_recursive` 跳过。
    #[serde(default)]
    pub recursive: bool,
    /// 递归的最大深度（导入根为 0 层）；缺省不限，实现上限 256 层。
    #[serde(default)]
    pub depth: Option<u32>,
    /// 只导入匹配的文件（glob），可重复；目录始终进入。不含 `/` 的模式匹配任意深度的文件名，
    /// 含 `/` 的匹配相对导入根的路径，`**` 跨目录。Windows 与 macOS 不区分大小写，Linux 区分。
    #[serde(default)]
    pub include: Vec<String>,
    /// 排除匹配的文件与目录（glob），可重复，与配置 `import.exclude` 合并；模式规则同 `include`。
    #[serde(default)]
    pub exclude: Vec<String>,
    /// 单文件大小上限，如 `500M`、`2G`；单位 K/M/G/T 或 KB/MB/GB/TB，均按 1024 进制。缺省取配置 `import.max_file_size_mb`，
    /// 再缺省不设上限。超过上限的文件记 `too_large` 跳过。
    #[serde(default)]
    pub max_size: Option<String>,
    /// 一个批次最多枚举的文件数；缺省取配置 `import.max_files`。超出时停止枚举，报告 `limits_hit` 含 `too_many_files`。
    #[serde(default)]
    pub max_files: Option<u32>,
    /// 跳过隐藏文件与隐藏目录（Windows 的 HIDDEN 属性、Unix 的点文件）。与配置 `import.skip_hidden` 取“或”：
    /// 配置里为 `true` 时，单次运行关不掉。默认导入隐藏文件，因为口令与配置常放在 `.env` 一类的隐藏文件里。
    #[serde(default)]
    pub skip_hidden: bool,
    /// 允许跨文件系统（Unix）。默认不跨；伪文件系统（procfs、sysfs 等）无论如何都不进入。
    #[serde(default)]
    pub cross_mounts: bool,
    /// 内容已在库里时的处理；缺省取配置 `import.on_duplicate`，再缺省 `append`。
    #[serde(default)]
    pub on_duplicate: Option<DuplicatePolicy>,
    /// 不续导同一请求中断的批次，另起一个新批次。
    #[serde(default)]
    pub fresh: bool,
    /// 报告里每种状态最多列出的条目数；缺省 100，上限 10000。其余用 `batch show` 分页查看。
    #[serde(default)]
    pub max_items: Option<u32>,
    /// 导入提交之后不接着解析（ADR-0035 D55 第 1 点）。缺省接着消费本项目的解析队列，结果数据带 `parse`。
    #[serde(default)]
    pub no_parse: bool,
    /// 接着解析时不做 OCR（ADR-0037 D77 第 2 点，切片 6 新增）：图片照常解析，之后可用 `clairmap parse run --ocr-pending`
    /// 补做。与 `no_parse` 同用时不起作用。
    #[serde(default)]
    pub no_ocr: bool,
    /// 不收入 NTFS 备用数据流（ADR-0036 D67 第 1、2 点，切片 5 新增）。缺省（Windows 上）读到的每个普通文件都枚举它的命名
    /// 数据流，除 `Zone.Identifier` 外每个流成为一个文档（出处 `method = stream`）。非 Windows 上恒无数据流，开关无效果。
    #[serde(default)]
    pub no_streams: bool,
    /// 导入之后接着推进流水线跑到哪一段为止（含该段；ADR-0052 D174 第 7 点）：`none` 只登记不消费，缺省 `index`，`all` 再加模型段。
    /// 与 `no_parse` 同用是用法错误；界面调用时传 `none`，处理交给后台推进。
    #[serde(default)]
    pub until: Option<crate::pipeline::PipelineUntil>,
    /// 按批次给的人工类别（ING-017，ADR-0052 D177）：分类表里的 ID（`class list`）；压缩包展开出来的子文件继承。
    #[serde(default)]
    #[schemars(pattern(r"^[a-z][a-z0-9_]{0,63}$"))]
    pub category: Option<String>,
    /// 按批次给的人工标签（可重复）：去首尾空白后 1–64 个字符，不含控制字符与换行；子文件继承。
    #[serde(default)]
    #[schemars(length(max = 32), inner(length(min = 1, max = 64)))]
    pub tag: Vec<String>,
    /// 这次导入的 `.txt` 与无扩展名文件怎样读（D201）：`table` 按制表符分隔的表格读，`auto` 撤回指定；
    /// 省略时沿用资料已存的选择。其他扩展名、压缩包成员与备用数据流不受影响。
    #[serde(default)]
    pub read_as: Option<ReadAs>,
}

/// `batch list` 的参数。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BatchListParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 批次种类：`import`（缺省）、`note`、`expand`、`all`。
    #[serde(default)]
    pub kind: Option<BatchKindFilter>,
    /// 最多列出的批次数，按创建时间从新到旧；缺省 50。
    #[serde(default)]
    pub limit: Option<u32>,
}

/// `batch show` 的参数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BatchShowParams {
    /// 批次：完整 ID、ID 前缀、随机后缀（至少 8 个字符），或 `@last`（本项目最近一次导入）。
    /// 能匹配多个批次时以 `CONFLICT` 失败并列出候选。
    pub batch: String,
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 只列这种状态的条目。
    #[serde(default)]
    pub status: Option<ItemStatusFilter>,
    /// 最多列出的条目数；缺省 100，上限 10000。
    #[serde(default)]
    pub limit: Option<u32>,
    /// 跳过前面的若干条（分页）；条目按遍历顺序排列。
    #[serde(default)]
    pub offset: Option<u32>,
}

// 查询模块的参数保持原样；命令参数共用同一组字段，另加只影响展示的开关。
// 分别派生严格反序列化和 Schema，不把 `flatten` 与 `deny_unknown_fields` 混用。
macro_rules! doc_params {
    (
        $(#[$meta:meta])* $query:ident, $display:ident {
            $($(#[$field_meta:meta])* pub $field:ident: $ty:ty,)*
        }
        $(display { $($(#[$display_meta:meta])* pub $extra:ident: $extra_ty:ty,)* })?
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
        #[serde(deny_unknown_fields)]
        pub struct $query {
            $($(#[$field_meta])* pub $field: $ty,)*
        }

        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
        #[serde(deny_unknown_fields)]
        pub struct $display {
            $($(#[$field_meta])* pub $field: $ty,)*
            /// 仅本次开启遮挡；不会关闭配置中已开启的遮挡。
            #[serde(default)]
            pub mask: bool,
            $($($(#[$display_meta])* pub $extra: $extra_ty,)*)?
        }

        impl $display {
            /// 分开查询参数和临时遮挡开关。
            pub fn into_parts(self) -> ($query, bool) {
                ($query { $($field: self.$field,)* }, self.mask)
            }
        }
    };
}

doc_params! {
/// `doc list` 的参数。
#[derive(Default)]
DocListParams, DocListDisplayParams {
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 只列某个批次出现过的文档（批次的指定方式同 `batch show`）。
    #[serde(default)]
    pub batch: Option<String>,
    /// 最多列出的文档数；缺省 100，上限 10000。
    #[serde(default)]
    pub limit: Option<u32>,
    /// 跳过前面的若干条（分页）；文档按首次导入时间排列。
    #[serde(default)]
    pub offset: Option<u32>,
    /// 只列某个容器的直接子文件（ADR-0036 D61 第 7 点，切片 5 新增）：文档 ID 或前缀，规则同 `doc show`。
    /// 列出的是 `parent_document_id` 指向它的出处所对应的文档（去重），按成员出处记下的先后排列；`batch` 与它同时给出时取交集。
    /// 给了它就不能再给下面的筛选与排序（ADR-0043 D136 新增的几项）：子文件按成员的先后列，不另排序。
    #[serde(default)]
    pub parent: Option<String>,
    /// 只列这种种类的文档（ADR-0043 D136）：`file`（导入的文件与展开出来的子文件）或 `note`（随手记）；按首次出处的导入方式判断。
    #[serde(default)]
    pub kind: Option<DocKindFilter>,
    /// 只列这些解析状态的文档（D136，可重复，取并集）：取值同摘要的 `parse_status`，另有 `none`（还没有解析任务）。
    #[serde(default)]
    pub status: Vec<DocParseStateFilter>,
    /// 只列这些文件类型的文档（D136，可重复，取并集）：首次文件名的扩展名，不带点、不分大小写（如 `pdf`、`docx`）；
    /// 写 `-` 表示没有扩展名的文档（含随手记）。
    #[serde(default)]
    pub r#type: Vec<String>,
    /// 只列来源包含这段文字的文档（D136，不分大小写）：看全部还在用的出处，任一条对得上就列，与 `doc facets` 的来源计数同一口径；
    /// 每条出处的来源取用户填的，没有时取下载地址。
    #[serde(default)]
    pub source: Option<String>,
    /// 只列首次文件名包含这段文字的文档（D136，按名查找，不分大小写）；随手记没有文件名，给了它就不会列出随手记。
    #[serde(default)]
    pub name: Option<String>,
    /// 排序键（D136）：`imported`（缺省，首次导入时间）、`name`（首次文件名）、`size`（大小）、`type`（扩展名，再按文件名）。
    /// 键相同的按首次导入时间与文档 ID 排列，翻页稳定。
    #[serde(default)]
    pub sort: Option<DocSort>,
    /// 倒序（D136）：如按导入时间从新到旧。
    #[serde(default)]
    pub desc: bool,
    /// 只列这些格式大类的资料（ADR-0052 D177，可重复，取并集）：依据是识别出的格式，没有解析结果时按首次文件名的扩展名；
    /// `note` 选随手记。
    #[serde(default)]
    pub format_group: Vec<crate::navigation::FormatGroup>,
    /// 只列在这个目录下有活出处的资料（D177）：目录 ID 由 `doc facets` 给出，不接受原始路径；含子目录。
    #[serde(default)]
    pub dir: Option<String>,
    /// 与 `dir` 同用：只列直接位于该目录的资料。
    #[serde(default)]
    pub dir_direct: bool,
    /// 只列含这些本体大类的活提及的资料（D177，可重复，取并集）；依据是提及，不依赖图谱投影。
    #[serde(default)]
    pub entity_category: Vec<crate::ontology::EntityCategory>,
    /// 只列含这些实体类型的活提及的资料（D177，可重复，取并集）；与 `entity_category` 同给时取并集。
    #[serde(default)]
    pub entity_type: Vec<crate::ontology::EntityType>,
    /// 只列带这些标签的资料（D177，可重复，取并集）：按文字匹配，含规则、YARA 与人工标签。
    #[serde(default)]
    pub tag: Vec<String>,
    /// 只列这些类别的资料（ING-017，可重复，取并集）：类别 ID，`uncategorized` 选未分类；分类能力没接通时显式使用是 `CONFLICT`。
    #[serde(default)]
    pub category: Vec<String>,
    /// 只列这些敏感级别的资料（ING-017，可重复，取并集）；规则同 `category`。
    #[serde(default)]
    pub sensitivity: Vec<crate::classify::SensitivityFilter>,
}
}

/// `doc list` 按种类筛选（ADR-0043 D136）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DocKindFilter {
    /// 文件：首次出处是导入的文件、文件夹里的文件、展开出来的子文件或备用数据流。
    File,
    /// 随手记：首次出处是 `note add`。
    Note,
}

/// `doc list` 按解析状态筛选（ADR-0043 D136）：与摘要的 `parse_status` 一一对应，另加 `none`。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DocParseStateFilter {
    /// 没有结果：没入过队，或最新一代在排队、运行中。
    Pending,
    /// 最新一代成功。
    Parsed,
    /// 最新一代失败。
    Failed,
    /// 暂不支持的格式。
    Unsupported,
    /// 被阻塞（如等待口令）。
    Blocked,
    /// 已暂缓（等 `parse run --resume-held`）。
    Held,
    /// 还没有解析任务（摘要里没有 `parse_status`）。
    None,
}

impl DocParseStateFilter {
    /// 摘要里 `parse_status` 的文本；`None` 没有对应的文本。
    #[must_use]
    pub fn as_status(self) -> Option<&'static str> {
        match self {
            Self::Pending => Some("pending"),
            Self::Parsed => Some("parsed"),
            Self::Failed => Some("failed"),
            Self::Unsupported => Some("unsupported"),
            Self::Blocked => Some("blocked"),
            Self::Held => Some("held"),
            Self::None => None,
        }
    }
}

/// `doc list` 的排序键（ADR-0043 D136）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DocSort {
    /// 首次导入时间（缺省）。
    #[default]
    Imported,
    /// 首次文件名。
    Name,
    /// 明文大小。
    Size,
    /// 扩展名，再按文件名。
    Type,
}

doc_params! {
/// `doc show` 的参数。
DocShowParams, DocShowDisplayParams {
    /// 文档 ID（`doc_` 加 32 位十六进制）；也可只给能唯一确定文档的前缀（含 `doc_` 至少 8 个字符），含糊时以 `CONFLICT` 失败并列出候选。
    pub document: String,
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 按 IR 渲染内容（PRV-001，ADR-0035 D55 第 5 点）：输出里带 `content`（一页块）。缺省只有元数据、解析摘要与处理链。
    #[serde(default)]
    pub content: bool,
    /// 每页最多的块数；缺省 200，上限 10000。只与 `content` 一起有意义。
    #[serde(default)]
    pub limit: Option<u32>,
    /// 跳过前面的若干块（分页）。只与 `content` 一起有意义。
    #[serde(default)]
    pub offset: Option<u32>,
}
display {
    /// 列出导入时的位置，包含多层容器。
    #[serde(default)]
    pub places: bool,
    /// 跳过前面的若干处导入位置，只与 `places` 一起使用。
    #[serde(default)]
    pub place_offset: Option<u64>,
}
}

doc_params! {
/// `doc provenance` 的参数。
DocProvenanceParams, DocProvenanceDisplayParams {
    /// 文档 ID 或前缀，规则同 `doc show`。
    pub document: String,
    /// 命令级项目覆盖；缺省为当前项目。
    #[serde(default)]
    pub project: Option<String>,
    /// 最多列出的出处数；缺省 100，上限 10000。
    #[serde(default)]
    pub limit: Option<u32>,
    /// 跳过前面的若干条（分页）；出处按导入时间排列。
    #[serde(default)]
    pub offset: Option<u32>,
}
}

// ---------------------------------------------------------------------------------------------
// 共享的输出类型
// ---------------------------------------------------------------------------------------------

/// 分页信息。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PageInfo {
    /// 跳过的条数。
    pub offset: u32,
    /// 本页最多的条数（`import` 里是每种状态的上限）。
    pub limit: u32,
    /// 符合条件的总条数（含没有列出的）。
    pub total: u64,
}

/// 一个批次的身份与状态（ING-004）。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BatchInfo {
    /// 批次 ID（UUIDv7）。文本输出里显示完整 ID，便于复制。
    pub batch_id: String,
    /// 批次种类。
    #[schemars(extend("examples" = ["import", "note", "expand"]))]
    pub kind: String,
    /// 批次状态；`interrupted` 与 `unknown` 是派生状态（见 [`codes::state`]）：`interrupted` 重跑同一条命令即续导；
    /// `unknown` 是读不了该批次的操作锁文件、无法判断它是否还在运行，其余批次照常显示。
    #[schemars(extend("examples" = ["running", "interrupted", "done", "unknown"]))]
    pub state: String,
    /// 批次来源说明（untrusted：用户或自动化填写的文本，显示前须转义）；没有填写为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub source: Option<String>,
    /// 重复处理策略。
    #[schemars(extend("examples" = ["append", "remind"]))]
    pub on_duplicate: String,
    /// 创建时间（RFC 3339，UTC）。
    pub created_at: String,
    /// 最近一次运行的结束时间；还没有结束过时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<String>,
    /// 运行次数；续导每次加 1。
    pub runs: u32,
    /// 创建批次的客户端 ID（PLT-006）。
    pub client_id: String,
    /// 导入根（untrusted：用户给的绝对路径，显示前须转义），按给定顺序；随手记批次没有。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(extend("x-untrusted" = true))]
    pub roots: Vec<String>,
}

/// 一个批次的计数（ING-004）。`files_seen` 等于 `imported + duplicate + skipped（文件） + failed`。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BatchCounts {
    /// 枚举到的文件数（含被跳过与失败的）。
    pub files_seen: u64,
    /// 新增的文件数（内容第一次进库）。
    pub imported: u64,
    /// 内容已在库里登记过的文件数，含 `restored`。
    pub duplicate: u64,
    /// `duplicate` 里重新登记的份数：资料以前注销过，或只剩历史版本，这次交回后又能查到了。它是 `duplicate` 的一部分，
    /// 不要再加一次；真正只是重复的是 `duplicate - restored`，命令行与桌面显示的“重复”就是这个数。为 0 时不输出。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub restored: u64,
    /// 这一批有重复项是旧版程序记下的，其中有没有重新登记的没有记录：没有 `restored` 不等于 0。
    #[serde(default, skip_serializing_if = "is_false")]
    pub restored_unknown: bool,
    /// 被跳过的文件数。
    pub skipped: u64,
    /// 失败的文件数；续导时重试。
    pub failed: u64,
    /// 整棵跳过的目录数（符号链接目录、排除的目录、没有递归的子目录等）。
    pub dirs_skipped: u64,
    /// `dirs_skipped` 里因为没有加 `--recursive` 而没有进入的子目录数（原因码 `not_recursive`）；被省略不落库的跳过条目也计入，
    /// 所以不依赖报告里列出了哪些条目。为 0 时不输出。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub dirs_not_recursive: u64,
    /// 新增内容的字节数（明文大小）。
    pub bytes_new: u64,
    /// 重复内容的字节数。
    pub bytes_dup: u64,
    /// 因对象缺失或损坏而重写的已有对象数（自愈）。
    pub repaired: u64,
    /// 因条目上限（5 万条）没有逐条记录的跳过数；这些跳过只计数，续导时重新判定。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub omitted_skipped: u64,
    /// 其中读到内容并登记的 NTFS 备用数据流的个数（ADR-0036 D67）：新增与重复都算，跳过与失败的不算。流已经计入
    /// `files_seen`、`imported` 等各项，这里只是单独报出来；只在 Windows 上可能非 0。为 0 时不输出。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub streams: u64,
}

/// 一次导入里的一个条目（文件、目录或链接）的结果（ING-004）。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImportItem {
    /// 状态。
    #[schemars(extend("examples" = ["imported", "duplicate", "skipped", "failed"]))]
    pub status: String,
    /// 种类。
    #[schemars(extend("examples" = ["file", "dir", "link"]))]
    pub entry: String,
    /// 跳过或失败的原因码；`imported` 与 `duplicate` 没有。原因码只追加，读取方容忍未知值。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("examples" = [
        "own_data", "system_folder", "symlink", "cloud_placeholder", "reparse_point", "special_file",
        "other_filesystem", "pseudo_filesystem", "loop", "hidden", "not_recursive", "too_deep", "excluded",
        "not_included", "extension_denied", "extension_not_allowed", "too_large", "dir_too_large",
        "path_too_long", "not_found", "permission_denied", "locked", "source_changed", "path_changed",
        "insufficient_space", "io_error", "invalid_name"
    ]))]
    pub reason: Option<String>,
    /// 路径，展示形式（untrusted：来自资料，显示前须转义控制字符与双向控制字符）。
    #[schemars(extend("x-untrusted" = true))]
    pub path: String,
    /// 路径不是合法 Unicode，展示形式有损；无损的字节在 `path_raw_b64`。
    #[serde(default, skip_serializing_if = "is_false")]
    pub path_lossy: bool,
    /// 有损路径的原始字节（Base64；Unix 是文件系统字节，Windows 是 WTF-8），untrusted。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub path_raw_b64: Option<String>,
    /// 文件大小（字节）；取不到时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// 文档 ID（`imported`、`duplicate`）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_id: Option<String>,
    /// 出处 ID（`imported`；`duplicate` 在策略为 `append` 时有）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance_id: Option<String>,
    /// 这一条把注销过或只剩历史版本的资料重新登记了（只有 `duplicate` 会有）。批次的 `counts.restored_unknown` 为真时，
    /// 没有这一项不等于没有重新登记。
    #[serde(default, skip_serializing_if = "is_false")]
    pub restored: bool,
    /// 重复项的首次出现（`duplicate`）：首次导入时间、原文件名、批次与来源。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duplicate_of: Option<DuplicateInfo>,
    /// 本次指定了类别，这份资料已有人工类别，保留原来的没有改。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept_category: Option<crate::classify::KeptCategory>,
    /// 读法回执（D201）：明写了读法时每份资料都有；没有写时只有“内容已在库、读法不同”的有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_as: Option<crate::read_as::ItemReadAs>,
}

/// 内容已在库里时，它第一次是什么时候、以什么名字、从哪里进来的（ING-004、NTE-002）。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DuplicateInfo {
    /// 已存在的文档 ID。
    pub document_id: String,
    /// 首次出现的批次。
    pub first_batch_id: String,
    /// 首次导入时间（RFC 3339，UTC）。
    pub first_imported_at: String,
    /// 首次出现时的文件名（untrusted）；首次是随手记时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub first_file_name: Option<String>,
    /// 首次出现时的来源（untrusted）：用户填写的来源；没有填而首次出处有下载地址（Zone.Identifier 的 `HostUrl`）时取下载地址，
    /// 并把 `first_source_auto` 置为 `true`（与 `ProvenanceEntry.source`、`DocumentSummary.first_source` 同一规则）；
    /// 自动取得的来源同样可能含令牌，按敏感值对待。都没有时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub first_source: Option<String>,
    /// `first_source` 是自动取得的（来自下载地址），不是用户填写的；用户填了来源或没有来源时为 `false`（不输出）。
    #[serde(default, skip_serializing_if = "is_false")]
    pub first_source_auto: bool,
    /// 首次出现的导入方式。
    #[schemars(extend("examples" = ["file", "folder", "note", "member", "stream"]))]
    pub first_method: String,
}

/// 文档的摘要（`doc list`、`doc show`）。文档是内容级的：同一内容只有一个文档，每次导入是它的一条出处。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DocumentSummary {
    /// 文档 ID（`doc_` 加 32 位十六进制，由内容派生，共享项目密钥的两端一致）。
    pub document_id: String,
    /// 明文 SHA-256（64 位小写十六进制）；只存在加密库里。
    pub sha256: String,
    /// 明文大小（字节）。
    pub size: u64,
    /// 首次入库时间（RFC 3339，UTC）。
    pub created_at: String,
    /// 出处条数。
    pub provenance_count: u64,
    /// 首次出现的批次。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_batch_id: Option<String>,
    /// `first_batch_id`、`first_source` 等几项所取的那条出处的时间（RFC 3339，UTC）。它们都取最早一条还在用的出处；更早的出处已撤下时
    /// 比 `created_at` 晚，展示来源时配这一个时间。没有还在用的出处时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_imported_at: Option<String>,
    /// 首次出现时的文件名（untrusted）；首次是随手记时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub first_file_name: Option<String>,
    /// 首次出现时的来源（untrusted）：用户填写的来源；没有填而首次出处有下载地址（Zone.Identifier 的 `HostUrl`）时取下载地址，
    /// 并把 `first_source_auto` 置为 `true`（与 `ProvenanceEntry.source` 同一规则）；自动取得的来源同样可能含令牌，按敏感值对待。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub first_source: Option<String>,
    /// `first_source` 是自动取得的（来自下载地址），不是用户填写的；用户填了来源或没有来源时为 `false`（不输出）。
    #[serde(default, skip_serializing_if = "is_false")]
    pub first_source_auto: bool,
    /// 首次出现的导入方式。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("examples" = ["file", "folder", "note", "member", "stream"]))]
    pub first_method: Option<String>,
    /// 解析状态（ADR-0035 D55 第 6 点，派生）：`pending`（没有结果，或最新一代在排队 / 运行）、`parsed`、`failed`、`unsupported`、
    /// `blocked`、`held`（最新一代被暂缓，等 `parse run --resume-held`，切片 5 新增）。本项目从没解析过（没有任务）时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("examples" = ["pending", "parsed", "failed", "unsupported", "blocked", "held"]))]
    pub parse_status: Option<String>,
    /// 生效类别及来源（ING-017）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<crate::classify::Classified<String>>,
    /// 生效敏感级别及来源（ING-017）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sensitivity: Option<crate::classify::Classified<crate::classify::Sensitivity>>,
    /// 生效标签及来源（ING-017）。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<crate::classify::Classified<String>>,
    /// 还没补做文字识别，因为重新解析会让这份资料上这么多个人工处理过的实体失效，等用户确认；没有则省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reparse_waiting: Option<u64>,
}

/// 文档的加密对象信息（本机事实，不同步）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ObjectInfo {
    /// 加密后的对象大小（字节）。
    pub stored_size: u64,
    /// 加密对象所用密钥的 ID（十六进制），用于密钥轮换对账；不是密钥。
    pub key_id: String,
}

/// 一条出处：这个内容在哪一次、从哪里、以什么名字进来的（ING-006、007、008）。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProvenanceEntry {
    /// 出处 ID（`prv_` 加 32 位十六进制；批内由源路径确定，续导幂等）。
    pub provenance_id: String,
    /// 所属批次。
    pub batch_id: String,
    /// 导入方式。
    #[schemars(extend("examples" = ["file", "folder", "note", "member", "stream"]))]
    pub method: String,
    /// 所在容器的文档（`method` 为 `member` 或 `stream` 时有；ADR-0036 D61 第 2 点、D67 第 1 点）：展开出来的子文件是容器文档的
    /// `parent_document_id`，备用数据流是宿主文件的文档。从它再用它自己的出处往上回溯，能一直回溯到磁盘上的文件（`doc show` 的“所在位置”）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_document_id: Option<String>,
    /// 与容器的关系（`method` 为 `member` 或 `stream` 时有）：[`codes::relation`] 的取值，`stream` 出处恒为 `stream`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("examples" = ["archive_member", "attachment", "embedded_object", "embedded_image", "stream"]))]
    pub relation: Option<String>,
    /// 原路径，展示形式（untrusted）；随手记没有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub path: Option<String>,
    /// 原路径不是合法 Unicode，展示形式有损。
    #[serde(default, skip_serializing_if = "is_false")]
    pub path_lossy: bool,
    /// 有损路径的原始字节（Base64；Unix 是文件系统字节，Windows 是 WTF-8），untrusted。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub path_raw_b64: Option<String>,
    /// 相对导入根的路径（untrusted）；根本身是文件时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub rel_path: Option<String>,
    /// 文件名（untrusted）；随手记没有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub file_name: Option<String>,
    /// 导入时读到的大小（字节）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
    /// 源文件的修改时间（RFC 3339，UTC）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_modified_at: Option<String>,
    /// 源文件的创建时间（RFC 3339，UTC）；取不到时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_created_at: Option<String>,
    /// 来源说明（untrusted）：用户填写的来源；没有时取 `origin_url`（Zone.Identifier 的 `HostUrl`）并把 `source_auto` 置为 `true`（ING-008）。
    /// 库里的来源仍是空值，这里只是展示时的取值；`origin_url` 可能含令牌，所以自动取得的来源同样按敏感值对待。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub source: Option<String>,
    /// `source` 是自动取得的（来自 Zone.Identifier 的 `HostUrl`），不是用户填写的；用户填了来源时恒为 `false`。
    #[serde(default, skip_serializing_if = "is_false")]
    pub source_auto: bool,
    /// 下载地址（untrusted，Windows 的 Zone.Identifier `HostUrl`）。常带签名参数，按可能含令牌的敏感值对待：
    /// 只存在加密库与命令结果里，不进审计与日志，不渲染成可点击的链接，不得访问；导入时已限长（2048 个字符）并剔除控制、
    /// 双向控制与零宽字符。数据流缺失或格式异常（整体忽略）时没有（D31，ADR-0032）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub origin_url: Option<String>,
    /// 引用页地址（untrusted，Zone.Identifier `ReferrerUrl`），限长、清洗与敏感值处理同 `origin_url`。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub referrer_url: Option<String>,
    /// 安全区域（Zone.Identifier `ZoneId`，非负整数）：0 本机、1 本地内网、2 受信任站点、3 互联网、4 受限站点；其余值含义不明，原样给出。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone_id: Option<u32>,
    /// Zone.Identifier 备用数据流的原始字节（Base64，至多 4096 字节，untrusted），原样保存作为证据，即使解析整体忽略（格式异常）
    /// 也在。内容由任何程序都能写，可能含带令牌的 URL，按敏感值对待；`zone_id`、`origin_url`、`referrer_url` 由它解析而来。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("x-untrusted" = true))]
    pub zone_raw_b64: Option<String>,
    /// 导入这条出处的客户端 ID（PLT-006）。
    pub client_id: String,
    /// 导入时间（RFC 3339，UTC）。
    pub imported_at: String,
    /// 这条出处是内容重复时追加的（不是该文档的首次出现）。
    #[serde(default, skip_serializing_if = "is_false")]
    pub appended_duplicate: bool,
}

// ---------------------------------------------------------------------------------------------
// 输出
// ---------------------------------------------------------------------------------------------

/// `import` 与 `batch show` 的输出：批次的导入报告（ING-004）。
///
/// `import` 成功且没有失败条目、没有命中限额时 `ok`；有失败或命中限额时结果集为 `PARTIAL`（退出码 10），`data` 仍是完整报告。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImportReport {
    /// 批次。
    pub batch: BatchInfo,
    /// 计数。
    pub counts: BatchCounts,
    /// 条目。`import` 里每种状态最多列 `max_items` 条；`batch show` 按筛选与分页列出。
    pub items: Vec<ImportItem>,
    /// 因 `max_items` 或分页没有列出的条目数。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub omitted: u64,
    /// 分页信息。
    pub page: PageInfo,
    /// 本次运行续接了上次中断的批次（只有 `import` 的结果有）。
    #[serde(default, skip_serializing_if = "is_false")]
    pub resumed: bool,
    /// 本次运行里因对象缺失或损坏而重写的已有对象数（自愈；批次累计值见 `counts.repaired`，只有 `import` 的结果有）。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub repaired_objects: u64,
    /// 本次运行命中的限额（只有 `import` 的结果有），如 `too_many_files`。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[schemars(extend("examples" = [["too_many_files"]]))]
    pub limits_hit: Vec<String>,
    /// 导入提交之后接着解析的结果（ADR-0035 D55 第 1 点；sandbox.md 第 14.6 节）。`--no-parse`、队列里没有任务（没有东西
    /// 可消费）或解析因其他错误没有完成时没有；只有 `import` 的结果有（`batch show` 不带）。自动消费遇到冲突或被沙箱拒绝时
    /// 仍有，对应的标志为真、计数为 0。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parse: Option<ParseSummary>,
    /// 本次命令接续流水线的各段摘要。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pipeline: Option<crate::pipeline::PipelineRun>,
    /// 指定了类别、而有资料保留了原来的人工类别时的说明（ING-017）；`batch show` 也有，不受筛选与分页影响。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<crate::classify::CategoryReceipt>,
    /// 本批的读法汇总（D201）；`batch show` 也有，不受筛选与分页影响。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_as: Option<crate::read_as::ReadAsSummary>,
    /// 改读法的资料上有人工处理过的实体、留着没做的资料（`held`），连同接续解析弄没的；没有留下的则省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registered_loss: Option<crate::registered::RegisteredLoss>,
}

/// 批次列表里的一行：批次与它的计数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BatchSummary {
    /// 批次。
    pub batch: BatchInfo,
    /// 计数；运行中的批次是实时进度。
    pub counts: BatchCounts,
}

/// `batch list` 的输出。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BatchList {
    /// 批次，按创建时间从新到旧。
    pub batches: Vec<BatchSummary>,
    /// 符合条件的批次总数（含没有列出的）。
    pub total: u64,
}

/// `doc list` 的输出。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DocumentList {
    /// 文档，按首次导入时间排列。
    pub documents: Vec<DocumentSummary>,
    /// 分页信息。
    pub page: PageInfo,
}

/// `doc show` 的输出：文档的元数据、解析摘要与处理链；`--content` 时另带一页内容块（ADR-0035 D55 第 5 点）。
///
/// 不实现 `Debug`：`--content` 的块文本是资料内容（LOG-004）。
#[derive(Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DocumentDetail {
    /// 摘要。
    pub document: DocumentSummary,
    /// 加密对象信息；本机没有对象记录时为空（例如只同步到了元数据）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object: Option<ObjectInfo>,
    /// 首次出处。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_provenance: Option<ProvenanceEntry>,
    /// 最新一代的解析摘要（状态、解析器与版本、识别出的格式与编码、是否与扩展名不符、质量标记、块数）；没有结果行为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parse: Option<DocDetailParse>,
    /// 处理链（LOG-005）：导入时间与各代次各次尝试；文档从没入过队为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chain: Option<DocDetailChain>,
    /// `--content`：一页内容块（按 IR）；没有解析结果（`unsupported`、失败、还没解析）为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<ContentPage>,
    /// 所在位置（ADR-0036 D61 第 7 点，切片 5 新增）：本文档是从容器里展开出来的子文件时才有；磁盘上导入的文件与随手记没有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<DocumentLocation>,
    /// 请求 `--places` 时给出一页导入位置。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub import_places: Option<ImportPlaces>,
    /// 给用户的提示（切片 5 新增）：等待口令（D63 第 5 点）或已暂缓（D62 第 3 点）；都没有时不出现。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hints: Option<DocumentHints>,
    /// 抽取一节（ADR-0039 D99 第 1 点，切片 8 新增）：状态、按类型的提及数、文档标签；文档从没排过抽取任务时为空。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extraction: Option<crate::extract_cmd::DocExtraction>,
    /// 仍可见、引用此文档的笔记版本，按笔记 ID、版本 ID 升序排列。没有时省略。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(length(min = 1))]
    pub notes: Option<Vec<DocumentNote>>,
    /// 用户指定的读法（D201）：能否指定、已存的选择与当前生效的读法。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_as: Option<crate::read_as::DocReadAs>,
}

/// 一页仍保留的文件出处，路径记录于导入时。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ImportPlaces {
    /// 未核全时为已核到的处数下界。
    pub place_count: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub places_incomplete: bool,
    #[schemars(extend("x-untrusted" = true))]
    pub places: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<u64>,
}

/// `doc show` 中引用此文档的一个笔记版本。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DocumentNote {
    /// 完整笔记 UUID。
    pub note_id: String,
    /// 完整版本 UUID。
    pub version_id: String,
    /// 此版本相对于所属笔记当前版本的状态。
    pub state: NoteVersionState,
    /// 此版本的来源、时间与第几版，取自它自己的出处；那条出处已撤下（版本已被替代）时省略，不用别的出处代替。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<NoteOrigin>,
}

/// `doc show` 的“所在位置”（ADR-0036 D61 第 7 点）：从磁盘上的文件到本文档的容器链。
///
/// 展示写成 `外层.zip › a/内层.rar › b/c.txt`：`containers` 从外到内，最后一项之后是本文档自己的 `member_name`。
/// 已登记的容器链可跨批次。备用数据流的登记路径直接放在 `member_name`，容器链为空。同一个内容出现在多处时（同一个压缩包导入两次、或同一个成员
/// 出现在两个压缩包里）取最早一条成员出处，其余的处数记在 `other_occurrences`。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DocumentLocation {
    /// 容器链，从外到内：第一项是磁盘上的文件，最后一项是本文档的直接容器。
    pub containers: Vec<LocationStep>,
    /// 本文档在直接容器里的名字（成员路径或流名，untrusted：来自资料，显示前须转义）；只给展示形式。
    pub member_name: String,
    /// 同一内容还出现在别的位置的处数（不含这里显示的一处）。
    pub other_occurrences: u64,
}

/// 容器链上的一层。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LocationStep {
    /// 这一层容器的文档 ID（`doc_` 加 32 位十六进制）。
    pub document_id: String,
    /// 名称（untrusted：来自资料，显示前须转义）：第一层是磁盘上的文件名（取自它最早一条出处），其余是这一层在它上一层里的成员路径。
    #[schemars(extend("x-untrusted" = true))]
    pub name: String,
    /// 这一层自己是怎么进库的：第一层是 `file`、`folder` 或 `note`；更内层是 `member` 或 `stream`（[`codes::method`]）。
    #[schemars(extend("examples" = ["file", "folder", "note", "member", "stream"]))]
    pub method: String,
    /// 更内层与它上一层的关系（[`codes::relation`]）；第一层没有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(extend("examples" = ["archive_member", "attachment", "embedded_object", "embedded_image", "stream"]))]
    pub relation: Option<String>,
}

/// `doc show` 的提示（ADR-0036 D62 第 3 点、D63 第 5 点）。没有可提示的整个对象不出现，为 0 的项也不出现。
/// 字段名里没有 password：`DocumentDetail` 的字段名受 `sec_006_*` 测试约束。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocumentHints {
    /// 等待口令：本文档自己的任务在等口令时是 1；本文档是容器时是它展开出的子文件里在等口令的任务数。
    /// 补上口令（`clairmap password add`）后这些任务以新代次重试。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub awaiting_credentials: Option<u64>,
    /// 已暂缓：本文档所在的树里被暂缓（`held`）的任务数，含本文档自己的。`clairmap parse run --resume-held [<文档>]` 接着处理。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_tasks: Option<u64>,
}

/// `doc provenance` 的输出：一个文档的全部出处。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DocumentProvenance {
    /// 文档 ID。
    pub document_id: String,
    /// 出处，按导入时间排列（首次在前）。
    pub provenance: Vec<ProvenanceEntry>,
    /// 分页信息。
    pub page: PageInfo,
}

pub(crate) fn is_zero(value: &u64) -> bool {
    *value == 0
}

fn is_false(value: &bool) -> bool {
    !*value
}

// 派生报告可能带未遮挡的来源 URL 或路径。Debug 只显示非内容字段，与实际展示模式无关（LOG-004）。
macro_rules! safe_report_debug {
    ($name:ident $(, $field:ident)*) => {
        impl std::fmt::Debug for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.debug_struct(stringify!($name))$(.field(stringify!($field), &self.$field))*
                    .finish_non_exhaustive()
            }
        }
    };
}
safe_report_debug!(BatchInfo, batch_id);
safe_report_debug!(ImportItem, document_id);
safe_report_debug!(DuplicateInfo, document_id);
safe_report_debug!(DocumentSummary, document_id);
safe_report_debug!(ProvenanceEntry, provenance_id);
safe_report_debug!(DocumentLocation);
safe_report_debug!(LocationStep);

/// 注销文档的文件出处及失去活父链的下级出处。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocDeleteParams {
    pub document: String,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub yes: bool,
    /// 核心确认时冻结的计划戳。
    #[serde(default)]
    pub if_plan: Option<String>,
}

/// 已提交的资料删除统计。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DeleteResult {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub document_id: Option<String>,
    pub versions: u64,
    pub provenances: u64,
    pub deleted: u64,
    pub retained: u64,
    pub retained_for_note: u64,
    pub gc_pending: u64,
    /// 本次注销使多少条模型词条失去最后一个来源。笔记命令不返回这一项。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_dictionary_stopped: Option<u64>,
    /// 项目里仍生效、来源无法从旧库确认的模型词条数。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_dictionary_unknown: Option<u64>,
    /// 来源未知时给出与词表列表、自检相同的提示。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_dictionary_notice: Option<crate::llm_cmd::LlmModelDictionaryUnknownSources>,
    /// 人工处理过的实体里，本来只靠这里注销的资料撑着、其余的证据都在等着重新解析的资料上的：重新解析做完就整个失效。
    /// 前若干个；没有则省略。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stranded: Vec<crate::registered::RegisteredImpact>,
    /// 上面没有列出的个数。
    #[serde(default, skip_serializing_if = "is_zero")]
    pub stranded_omitted: u64,
}

/// 回收候选的有界检查。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DocGcParams {
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub limit: Option<u32>,
    #[serde(default)]
    pub dry_run: bool,
}

/// 回收预览只交付计数。
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DocGcResult {
    pub op_id: String,
    pub dry_run: bool,
    pub scanned: u64,
    pub reclaimable: u64,
    pub removed: u64,
    pub bytes_reclaimed: u64,
    pub skipped_busy: u64,
    pub failed: u64,
    pub more: bool,
}

/// 本文件登记的契约（ARC-006）。新增对外类型时在这里加一行，再运行 `cargo xtask schema`。
pub(crate) fn contracts() -> Vec<crate::Contract> {
    use crate::cli::ENVELOPE_VERSION;
    use crate::contract;
    vec![
        contract::<BatchList>("cli.batch-list", ENVELOPE_VERSION),
        contract::<BatchListParams>("cli.batch-list-params", ENVELOPE_VERSION),
        contract::<BatchShowParams>("cli.batch-show-params", ENVELOPE_VERSION),
        contract::<DocDeleteParams>("cli.doc-delete-params", ENVELOPE_VERSION),
        contract::<DeleteResult>("cli.doc-delete-result", ENVELOPE_VERSION),
        contract::<DocGcParams>("cli.doc-gc-params", ENVELOPE_VERSION),
        contract::<DocGcResult>("cli.doc-gc-result", ENVELOPE_VERSION),
        contract::<DocListDisplayParams>("cli.doc-list-display-params", ENVELOPE_VERSION),
        contract::<DocListParams>("cli.doc-list-params", ENVELOPE_VERSION),
        contract::<DocProvenanceDisplayParams>(
            "cli.doc-provenance-display-params",
            ENVELOPE_VERSION,
        ),
        contract::<DocProvenanceParams>("cli.doc-provenance-params", ENVELOPE_VERSION),
        contract::<DocShowDisplayParams>("cli.doc-show-display-params", ENVELOPE_VERSION),
        contract::<DocShowParams>("cli.doc-show-params", ENVELOPE_VERSION),
        contract::<DocumentDetail>("cli.doc-detail", ENVELOPE_VERSION),
        contract::<DocumentList>("cli.doc-list", ENVELOPE_VERSION),
        contract::<DocumentProvenance>("cli.doc-provenance", ENVELOPE_VERSION),
        contract::<ImportParams>("cli.import-params", ENVELOPE_VERSION),
        contract::<ImportReport>("cli.import-report", ENVELOPE_VERSION),
    ]
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn schema_of<T: JsonSchema>() -> Value {
        serde_json::to_value(schemars::schema_for!(T)).expect("Schema 可序列化")
    }

    /// 取 Schema 里某个类型（根或 `$defs`）的某个属性。
    fn property<'a>(schema: &'a Value, type_name: Option<&str>, field: &str) -> &'a Value {
        let node = match type_name {
            Some(name) => &schema["$defs"][name],
            None => schema,
        };
        node["properties"]
            .get(field)
            .unwrap_or_else(|| panic!("{type_name:?} 没有属性 {field}"))
    }

    fn examples(property: &Value) -> Vec<&str> {
        property["examples"]
            .as_array()
            .expect("有 examples")
            .iter()
            .map(|value| value.as_str().expect("字符串"))
            .collect()
    }

    fn sample_info() -> BatchInfo {
        BatchInfo {
            batch_id: "01900000-0000-7000-8000-000000000001".into(),
            kind: codes::kind::IMPORT.into(),
            state: codes::state::DONE.into(),
            source: None,
            on_duplicate: "append".into(),
            created_at: "2026-11-30T08:00:00.000Z".into(),
            finished_at: Some("2026-11-30T08:00:05.000Z".into()),
            runs: 1,
            client_id: "client-a".into(),
            roots: vec!["D:\\客户资料".into()],
        }
    }

    fn sample_item(status: &str) -> ImportItem {
        ImportItem {
            restored: false,
            status: status.into(),
            entry: codes::entry::FILE.into(),
            reason: None,
            path: "D:\\客户资料\\a.txt".into(),
            path_lossy: false,
            path_raw_b64: None,
            size: Some(12),
            document_id: Some(format!("doc_{}", "ab".repeat(16))),
            provenance_id: Some(format!("prv_{}", "cd".repeat(16))),
            duplicate_of: None,
            read_as: None,
            kept_category: None,
        }
    }

    // REQ: ARC-006
    #[test]
    fn arc_006_codes_match_the_schema_examples() {
        let item = schema_of::<ImportItem>();
        assert_eq!(
            examples(property(&item, None, "status")),
            codes::status::ALL
        );
        assert_eq!(examples(property(&item, None, "entry")), codes::entry::ALL);
        assert_eq!(
            examples(property(&item, None, "reason")),
            codes::reason::ALL,
            "reason 的 examples 与常量一致"
        );
        let info = schema_of::<BatchInfo>();
        assert_eq!(examples(property(&info, None, "kind")), codes::kind::ALL);
        assert_eq!(examples(property(&info, None, "state")), codes::state::ALL);
        assert_eq!(
            examples(property(&info, None, "on_duplicate")),
            ["append", "remind"]
        );
        for schema in [schema_of::<DuplicateInfo>(), schema_of::<ProvenanceEntry>()] {
            let field = if schema["properties"].get("method").is_some() {
                "method"
            } else {
                "first_method"
            };
            assert_eq!(examples(property(&schema, None, field)), codes::method::ALL);
        }
        let relation = schema_of::<ProvenanceEntry>();
        assert_eq!(
            examples(property(&relation, None, "relation")),
            codes::relation::ALL
        );
        let location = schema_of::<LocationStep>();
        assert_eq!(
            examples(property(&location, None, "relation")),
            codes::relation::ALL
        );
        let report = schema_of::<ImportReport>();
        assert_eq!(
            property(&report, None, "limits_hit")["examples"],
            json!([codes::limit::ALL])
        );

        // 原因码清单：skipped 与 failed 合起来就是 ALL，且互不重复。
        let mut joined: Vec<&str> = codes::reason::SKIPPED.to_vec();
        joined.extend_from_slice(codes::reason::FAILED);
        assert_eq!(joined, codes::reason::ALL);
        let mut sorted = joined.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), joined.len(), "原因码不重复");
        assert!(
            joined
                .iter()
                .all(|code| code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')),
            "原因码是小写字母与下划线"
        );
    }

    // REQ: ING-004
    #[test]
    fn ing_004_the_documented_reason_codes_exist() {
        // 设计与需求里点名的原因码：少一个，续导与报告的下游就会漂移。
        for code in [
            "other_filesystem",
            "pseudo_filesystem",
            "loop",
            "path_too_long",
            "dir_too_large",
            "path_changed",
            "insufficient_space",
            "invalid_name",
            "cloud_placeholder",
            "own_data",
            "source_changed",
        ] {
            assert!(codes::reason::ALL.contains(&code), "缺少原因码 {code}");
        }
        assert_eq!(codes::limit::TOO_MANY_FILES, "too_many_files");
    }

    // REQ: ARC-007
    #[test]
    fn arc_007_doc_display_parameters_are_flat_optional_and_strict() {
        let old = json!({"document": "doc_12345678", "content": true, "limit": 20});
        let params: DocShowDisplayParams = serde_json::from_value(old.clone()).expect("旧参数可读");
        let (query, mask) = params.into_parts();
        assert_eq!(
            query,
            serde_json::from_value::<DocShowParams>(old).expect("查询参数")
        );
        assert!(!mask);
        let (_, mask) = serde_json::from_value::<DocListDisplayParams>(json!({"mask": true}))
            .expect("开关可单独传入")
            .into_parts();
        assert!(mask);
        assert!(
            serde_json::from_value::<DocProvenanceDisplayParams>(json!({"mask": true})).is_err()
        );
        assert!(serde_json::from_value::<DocListDisplayParams>(json!({"mask": "true"})).is_err());
        assert!(serde_json::from_value::<DocListDisplayParams>(json!({"unknown": true})).is_err());
        for schema in [
            schema_of::<DocListDisplayParams>(),
            schema_of::<DocShowDisplayParams>(),
            schema_of::<DocProvenanceDisplayParams>(),
        ] {
            assert_eq!(schema["additionalProperties"], false);
            assert_eq!(property(&schema, None, "mask")["type"], "boolean");
            assert_eq!(property(&schema, None, "mask")["default"], false);
            assert!(
                !schema["required"]
                    .as_array()
                    .is_some_and(|keys| keys.contains(&json!("mask")))
            );
        }
    }

    // REQ: ING-001
    #[test]
    fn ing_001_import_params_require_paths_and_reject_unknown_fields() {
        assert!(
            serde_json::from_value::<ImportParams>(json!({})).is_err(),
            "路径必填"
        );
        assert!(
            serde_json::from_value::<ImportParams>(json!({ "paths": ["a"], "path": "b" })).is_err(),
            "拒绝未知字段"
        );
        let params: ImportParams =
            serde_json::from_value(json!({ "paths": ["D:\\资料", "E:\\更多"] }))
                .expect("只有必填项");
        assert_eq!(params.paths.len(), 2);
        assert!(!params.recursive && !params.skip_hidden && !params.cross_mounts && !params.fresh);
        assert!(!params.no_streams, "缺省收入备用数据流（D67）");
        assert!(params.depth.is_none() && params.max_items.is_none() && params.max_files.is_none());
        assert!(params.on_duplicate.is_none(), "缺省交给配置决定");
        assert!(
            params.include.is_empty() && params.exclude.is_empty() && params.source_for.is_empty()
        );
        assert_eq!(
            params,
            ImportParams {
                paths: vec!["D:\\资料".into(), "E:\\更多".into()],
                ..ImportParams::default()
            }
        );
    }

    // REQ: ARC-007（读取方式只有一处定义，三个入口的参数都引用它）
    #[test]
    fn arc_007_read_as_is_one_enum_shared_by_every_entry() {
        let schemas = [
            schema_of::<ImportParams>(),
            schema_of::<crate::parse_cmd::DocReparseParams>(),
            schema_of::<crate::mcp::McpUpload>(),
        ];
        for schema in &schemas {
            assert_eq!(schema["$defs"]["ReadAs"], schemas[0]["$defs"]["ReadAs"]);
            assert!(
                property(schema, None, "read_as")
                    .to_string()
                    .contains("#/$defs/ReadAs")
            );
        }
        for value in [ReadAs::Auto, ReadAs::Table] {
            let params: ImportParams =
                serde_json::from_value(json!({ "paths": ["a"], "read_as": value.as_str() }))
                    .expect("合法取值");
            assert_eq!(params.read_as, Some(value));
        }
        let omitted: ImportParams =
            serde_json::from_value(json!({ "paths": ["a"] })).expect("可省略");
        assert_eq!(omitted.read_as, None, "省略不等于 auto");
        for bad in ["tsv", "Table", ""] {
            assert!(
                serde_json::from_value::<ImportParams>(json!({ "paths": ["a"], "read_as": bad }))
                    .is_err(),
                "{bad}"
            );
            assert!(
                serde_json::from_value::<crate::parse_cmd::DocReparseParams>(
                    json!({ "document": "doc_1", "read_as": bad })
                )
                .is_err(),
                "{bad}"
            );
        }
    }

    // REQ: ING-002
    #[test]
    fn ing_002_numeric_options_are_integers_in_the_schema() {
        let params = schema_of::<ImportParams>();
        for field in ["depth", "max_items", "max_files"] {
            let property = property(&params, None, field);
            let types = property["type"].to_string();
            assert!(types.contains("integer"), "{field}：{types}");
            assert!(!types.contains("string"), "{field}：{types}");
        }
        for (schema, fields) in [
            (schema_of::<BatchListParams>(), vec!["limit"]),
            (schema_of::<BatchShowParams>(), vec!["limit", "offset"]),
            (schema_of::<DocListParams>(), vec!["limit", "offset"]),
            (schema_of::<DocProvenanceParams>(), vec!["limit", "offset"]),
        ] {
            for field in fields {
                let types = property(&schema, None, field)["type"].to_string();
                assert!(types.contains("integer"), "{field}：{types}");
            }
        }
        // 大小是文本（带单位），不是整数。
        assert!(
            property(&params, None, "max_size")["type"]
                .to_string()
                .contains("string")
        );
        assert!(
            serde_json::from_value::<ImportParams>(json!({ "paths": ["a"], "depth": -1 })).is_err(),
            "负数被拒绝"
        );
        assert!(
            serde_json::from_value::<ImportParams>(json!({ "paths": ["a"], "depth": "3" }))
                .is_err(),
            "数字不能写成字符串"
        );
    }

    // REQ: ING-005
    #[test]
    fn ing_005_duplicate_policy_is_an_input_enum_defaulting_to_append() {
        assert_eq!(DuplicatePolicy::default(), DuplicatePolicy::Append);
        assert_eq!(
            serde_json::to_value(DuplicatePolicy::Remind).expect("序列化"),
            json!("remind")
        );
        let params: ImportParams =
            serde_json::from_value(json!({ "paths": ["a"], "on_duplicate": "remind" }))
                .expect("解析");
        assert_eq!(params.on_duplicate, Some(DuplicatePolicy::Remind));
        assert!(
            serde_json::from_value::<ImportParams>(
                json!({ "paths": ["a"], "on_duplicate": "skip" })
            )
            .is_err(),
            "输入里的选择项用枚举：不认识的值被拒绝"
        );
        // 输出里同样的概念是字符串：读取方容忍未知值。
        let mut info = serde_json::to_value(sample_info()).expect("序列化");
        info["on_duplicate"] = json!("a_future_policy");
        assert!(serde_json::from_value::<BatchInfo>(info).is_ok());
        let mut item = serde_json::to_value(sample_item("skipped")).expect("序列化");
        item["reason"] = json!("a_reason_added_later");
        item["status"] = json!("a_status_added_later");
        assert!(
            serde_json::from_value::<ImportItem>(item).is_ok(),
            "未知原因码与状态可读"
        );
    }

    // REQ: ING-004
    #[test]
    fn ing_004_batch_filters_use_snake_case_enums() {
        assert_eq!(BatchKindFilter::default(), BatchKindFilter::Import);
        for (kind, text) in [
            (BatchKindFilter::Import, "import"),
            (BatchKindFilter::Note, "note"),
            (BatchKindFilter::All, "all"),
        ] {
            assert_eq!(serde_json::to_value(kind).expect("序列化"), json!(text));
        }
        for (status, text) in [
            (ItemStatusFilter::Imported, "imported"),
            (ItemStatusFilter::Duplicate, "duplicate"),
            (ItemStatusFilter::Skipped, "skipped"),
            (ItemStatusFilter::Failed, "failed"),
        ] {
            assert_eq!(serde_json::to_value(status).expect("序列化"), json!(text));
            assert_eq!(status.as_str(), text);
            assert!(codes::status::ALL.contains(&status.as_str()));
        }
        let params: BatchShowParams =
            serde_json::from_value(json!({ "batch": "@last", "status": "failed", "limit": 20 }))
                .expect("解析");
        assert_eq!(params.status, Some(ItemStatusFilter::Failed));
        assert!(
            serde_json::from_value::<BatchShowParams>(json!({})).is_err(),
            "批次必填"
        );
        assert!(
            serde_json::from_value::<DocShowParams>(json!({})).is_err(),
            "文档必填"
        );
        assert!(
            serde_json::from_value::<DocProvenanceParams>(json!({})).is_err(),
            "文档必填"
        );
        assert_eq!(
            serde_json::from_value::<BatchListParams>(json!({})).expect("全部可省略"),
            BatchListParams::default()
        );
        assert_eq!(
            serde_json::from_value::<DocListParams>(json!({})).expect("全部可省略"),
            DocListParams::default()
        );
    }

    // REQ: PRS-001（触发方式与 `--no-parse`，ADR-0035 D55 第 1、5 点）
    #[test]
    fn prs_001_no_parse_and_doc_show_paging_are_optional_and_the_parse_objects_stay_optional() {
        // `--no-parse` 缺省为假：import 默认接着解析。
        let params: ImportParams = serde_json::from_value(json!({ "paths": ["a"] })).expect("解析");
        assert!(!params.no_parse);
        let params: ImportParams =
            serde_json::from_value(json!({ "paths": ["a"], "no_parse": true })).expect("解析");
        assert!(params.no_parse);
        // `doc show` 的 `--content`、`--limit`、`--offset` 都可省略。
        let show: DocShowParams =
            serde_json::from_value(json!({ "document": "doc_0192f3c1" })).expect("解析");
        assert!(!show.content && show.limit.is_none() && show.offset.is_none());
        let show: DocShowParams = serde_json::from_value(json!({
            "document": "doc_0192f3c1", "content": true, "limit": 50, "offset": 100
        }))
        .expect("解析");
        assert!(show.content && show.limit == Some(50) && show.offset == Some(100));
        // 切片 4 之前的 `import` 输出没有 `parse`，照样读得回来；`doc show` 的三个新字段同理。
        let old = json!({
            "batch": { "batch_id": "01900000-0000-7000-8000-000000000001", "kind": "import",
                       "state": "done", "on_duplicate": "append", "created_at": "2026-11-30T08:00:00.000Z",
                       "runs": 1, "client_id": "client-a" },
            "counts": { "files_seen": 0, "imported": 0, "duplicate": 0, "skipped": 0, "failed": 0,
                        "dirs_skipped": 0, "bytes_new": 0, "bytes_dup": 0, "repaired": 0 },
            "items": [], "page": { "offset": 0, "limit": 100, "total": 0 }
        });
        let report: ImportReport = serde_json::from_value(old).expect("旧输出可读");
        assert!(report.parse.is_none());
        let mut old_detail = json!({
            "document": { "document_id": "doc_00000000000000000000000000000000", "sha256": "0".repeat(64),
                          "size": 1, "created_at": "2026-11-30T08:00:00.000Z", "provenance_count": 1 }
        });
        let detail: DocumentDetail =
            serde_json::from_value(old_detail.clone()).expect("旧输出可读");
        assert!(detail.parse.is_none() && detail.chain.is_none() && detail.content.is_none());
        assert!(detail.notes.is_none());
        old_detail["document"]["parse_status"] = json!("pending");
        let detail: DocumentDetail = serde_json::from_value(old_detail).expect("解析状态可读");
        assert_eq!(detail.document.parse_status.as_deref(), Some("pending"));
        let mut list = json!({ "documents": [{
            "document_id": "doc_00000000000000000000000000000000", "sha256": "0".repeat(64),
            "size": 1, "created_at": "2026-11-30T08:00:00.000Z", "provenance_count": 1,
            "parse_status": "a_status_added_later" }], "page": { "offset": 0, "limit": 100, "total": 1 } });
        let _list: DocumentList = serde_json::from_value(list.clone()).expect("未知解析状态可读");
        list["documents"][0]["parse_status"] = json!(5);
        assert!(
            serde_json::from_value::<DocumentList>(list).is_err(),
            "状态是字符串"
        );
    }

    // REQ: ING-004
    #[test]
    fn ing_004_import_report_round_trips_and_omits_empty_fields() {
        let mut skipped = sample_item("skipped");
        skipped.reason = Some(codes::reason::SYMLINK.into());
        skipped.entry = codes::entry::LINK.into();
        skipped.document_id = None;
        skipped.provenance_id = None;
        skipped.size = None;
        let mut duplicate = sample_item("duplicate");
        duplicate.duplicate_of = Some(DuplicateInfo {
            document_id: format!("doc_{}", "ab".repeat(16)),
            first_batch_id: "01900000-0000-7000-8000-000000000000".into(),
            first_imported_at: "2026-11-29T08:00:00.000Z".into(),
            first_file_name: Some("原始名.txt".into()),
            first_source: None,
            first_source_auto: false,
            first_method: codes::method::FILE.into(),
        });
        let report = ImportReport {
            batch: sample_info(),
            counts: BatchCounts {
                files_seen: 3,
                imported: 1,
                duplicate: 1,
                skipped: 1,
                bytes_new: 12,
                bytes_dup: 12,
                ..BatchCounts::default()
            },
            items: vec![sample_item("imported"), duplicate, skipped],
            omitted: 0,
            page: PageInfo {
                offset: 0,
                limit: 100,
                total: 3,
            },
            resumed: false,
            repaired_objects: 0,
            limits_hit: Vec::new(),
            parse: None,
            pipeline: None,
            read_as: None,
            registered_loss: None,
            category: None,
        };
        let value = serde_json::to_value(&report).expect("序列化");
        let object = value.as_object().expect("对象");
        for absent in [
            "omitted",
            "resumed",
            "repaired_objects",
            "limits_hit",
            "parse",
        ] {
            assert!(!object.contains_key(absent), "{absent} 为空时不输出");
        }
        assert!(value["counts"].get("omitted_skipped").is_none());
        assert!(value["counts"].get("dirs_not_recursive").is_none());
        assert!(value["batch"].get("source").is_none(), "没有来源时不输出");
        assert!(value["items"][0].get("reason").is_none());
        assert!(value["items"][0].get("path_lossy").is_none());
        assert_eq!(value["items"][1]["duplicate_of"]["first_method"], "file");
        assert_eq!(value["items"][2]["reason"], "symlink");
        assert_eq!(
            serde_json::from_value::<ImportReport>(value).expect("反序列化"),
            report
        );

        // 有值时输出，且往返不变。
        let mut full = report.clone();
        full.omitted = 7;
        full.resumed = true;
        full.repaired_objects = 2;
        full.limits_hit = vec![codes::limit::TOO_MANY_FILES.into()];
        full.counts.omitted_skipped = 5;
        full.counts.dirs_not_recursive = 3;
        let value = serde_json::to_value(&full).expect("序列化");
        assert_eq!(value["omitted"], 7);
        assert_eq!(value["resumed"], true);
        assert_eq!(value["limits_hit"], json!(["too_many_files"]));
        assert_eq!(value["counts"]["omitted_skipped"], 5);
        assert_eq!(value["counts"]["dirs_not_recursive"], 3);
        assert_eq!(
            serde_json::from_value::<ImportReport>(value).expect("反序列化"),
            full
        );
    }

    // REQ: ING-010
    #[test]
    fn ing_010_lossy_paths_carry_their_raw_bytes() {
        let mut item = sample_item("imported");
        item.path = "D:\\资料\\\u{FFFD}.txt".into();
        item.path_lossy = true;
        item.path_raw_b64 = Some("RDpcXOi1hOaWmVxc8A".into());
        let value = serde_json::to_value(&item).expect("序列化");
        assert_eq!(value["path_lossy"], true);
        assert_eq!(value["path_raw_b64"], "RDpcXOi1hOaWmVxc8A");
        assert_eq!(
            serde_json::from_value::<ImportItem>(value).expect("反序列化"),
            item
        );
    }

    // REQ: ING-008
    #[test]
    fn ing_008_provenance_entry_round_trips_and_marks_automatic_sources() {
        let entry = ProvenanceEntry {
            provenance_id: format!("prv_{}", "ef".repeat(16)),
            batch_id: "01900000-0000-7000-8000-000000000001".into(),
            method: codes::method::FOLDER.into(),
            parent_document_id: None,
            relation: None,
            path: Some("D:\\客户资料\\a.txt".into()),
            path_lossy: false,
            path_raw_b64: None,
            rel_path: Some("a.txt".into()),
            file_name: Some("a.txt".into()),
            size: Some(12),
            file_modified_at: Some("2026-11-01T01:02:03.000Z".into()),
            file_created_at: None,
            source: Some("https://example.com/download".into()),
            source_auto: true,
            origin_url: Some("https://example.com/download".into()),
            referrer_url: None,
            zone_id: Some(3),
            zone_raw_b64: None,
            client_id: "client-a".into(),
            imported_at: "2026-11-30T08:00:00.000Z".into(),
            appended_duplicate: false,
        };
        let value = serde_json::to_value(&entry).expect("序列化");
        assert_eq!(value["source_auto"], true);
        assert_eq!(value["zone_id"], 3);
        assert!(value.get("appended_duplicate").is_none());
        assert!(value.get("path_lossy").is_none());
        assert!(value.get("zone_raw_b64").is_none());
        assert_eq!(
            serde_json::from_value::<ProvenanceEntry>(value).expect("反序列化"),
            entry
        );

        // 数据流格式异常（整体忽略）：只有原始字节，解析出的来源、下载地址与区域值都留空；原始字节仍保存。
        let mut raw = entry.clone();
        raw.source = None;
        raw.source_auto = false;
        raw.origin_url = None;
        raw.zone_id = None;
        raw.zone_raw_b64 = Some("W1pvbmVUcmFuc2Zlcl0NClpvbmVJZD0z".into());
        let value = serde_json::to_value(&raw).expect("序列化");
        assert!(value.get("source_auto").is_none() && value.get("zone_id").is_none());
        assert_eq!(
            serde_json::from_value::<ProvenanceEntry>(value).expect("反序列化"),
            raw
        );
    }

    // REQ: ING-004
    #[test]
    fn ing_004_list_outputs_round_trip() {
        let summary = DocumentSummary {
            document_id: format!("doc_{}", "ab".repeat(16)),
            sha256: "0".repeat(64),
            size: 12,
            created_at: "2026-11-30T08:00:00.000Z".into(),
            provenance_count: 2,
            first_batch_id: Some("01900000-0000-7000-8000-000000000001".into()),
            first_imported_at: Some("2026-11-30T08:00:00.000Z".into()),
            first_file_name: Some("a.txt".into()),
            first_source: None,
            first_source_auto: false,
            first_method: Some(codes::method::FILE.into()),
            parse_status: None,
            category: None,
            sensitivity: None,
            tags: Vec::new(),
            reparse_waiting: None,
        };
        let list = DocumentList {
            documents: vec![summary.clone()],
            page: PageInfo {
                offset: 0,
                limit: 100,
                total: 1,
            },
        };
        let value = serde_json::to_value(&list).expect("序列化");
        assert!(value["documents"][0].get("first_source").is_none());
        assert!(value["documents"][0].get("first_source_auto").is_none());
        assert_eq!(
            serde_json::from_value::<DocumentList>(value).expect("反序列化"),
            list
        );

        let detail = DocumentDetail {
            document: summary,
            object: Some(ObjectInfo {
                stored_size: 100,
                key_id: "00ff".into(),
            }),
            first_provenance: None,
            parse: None,
            chain: None,
            content: None,
            location: None,
            import_places: None,
            hints: None,
            extraction: None,
            notes: None,
            read_as: None,
        };
        let value = serde_json::to_value(&detail).expect("序列化");
        assert!(value.get("first_provenance").is_none());
        assert!(value.get("parse").is_none() && value.get("chain").is_none());
        assert!(value.get("content").is_none());
        assert!(value.get("location").is_none() && value.get("hints").is_none());
        assert!(value.get("extraction").is_none());
        assert!(value.get("notes").is_none());
        assert_eq!(value["object"]["stored_size"], 100);
        // `DocumentDetail` 不实现 Debug（`--content` 的块文本是资料内容），所以用 `==` 比较
        assert!(
            serde_json::from_value::<DocumentDetail>(value).expect("反序列化") == detail,
            "详情往返一致"
        );

        let batches = BatchList {
            batches: vec![BatchSummary {
                batch: sample_info(),
                counts: BatchCounts::default(),
            }],
            total: 1,
        };
        let value = serde_json::to_value(&batches).expect("序列化");
        assert_eq!(
            serde_json::from_value::<BatchList>(value).expect("反序列化"),
            batches
        );

        let provenance = DocumentProvenance {
            document_id: format!("doc_{}", "ab".repeat(16)),
            provenance: Vec::new(),
            page: PageInfo {
                offset: 0,
                limit: 100,
                total: 0,
            },
        };
        let value = serde_json::to_value(&provenance).expect("序列化");
        assert_eq!(
            serde_json::from_value::<DocumentProvenance>(value).expect("反序列化"),
            provenance
        );
    }

    // REQ: ING-009（成员出处与所在位置，ADR-0036 D61 第 2、7 点）；REQ: ING-012（--no-streams、--parent，D67）
    #[test]
    fn ing_009_member_provenance_and_location_round_trip_and_new_params_default_off() {
        let entry = ProvenanceEntry {
            provenance_id: format!("prv_{}", "11".repeat(16)),
            batch_id: "01900000-0000-7000-8000-000000000002".into(),
            method: codes::method::MEMBER.into(),
            parent_document_id: Some(format!("doc_{}", "22".repeat(16))),
            relation: Some(codes::relation::ATTACHMENT.into()),
            path: None,
            path_lossy: true,
            path_raw_b64: Some("5Lit5paH5py6LnR4dA==".into()),
            rel_path: Some("中文附件.txt".into()),
            file_name: Some("中文附件.txt".into()),
            size: Some(12),
            file_modified_at: Some("2026-11-01T01:02:03.000Z".into()),
            file_created_at: None,
            source: None,
            source_auto: false,
            origin_url: None,
            referrer_url: None,
            zone_id: None,
            zone_raw_b64: None,
            client_id: "client-a".into(),
            imported_at: "2026-12-04T08:00:00.000Z".into(),
            appended_duplicate: false,
        };
        let value = serde_json::to_value(&entry).expect("序列化");
        assert_eq!(value["method"], "member");
        assert_eq!(value["relation"], "attachment");
        assert_eq!(
            value["parent_document_id"],
            format!("doc_{}", "22".repeat(16))
        );
        assert_eq!(value["path_lossy"], true);
        assert!(serde_json::from_value::<ProvenanceEntry>(value).expect("反序列化") == entry);
        // 备用数据流的出处：宿主相对路径:流名。
        let stream = ProvenanceEntry {
            method: codes::method::STREAM.into(),
            relation: Some(codes::relation::STREAM.into()),
            rel_path: Some("报表.xlsx:隐藏配置.txt".into()),
            ..entry.clone()
        };
        let value = serde_json::to_value(&stream).expect("序列化");
        assert_eq!(value["rel_path"], "报表.xlsx:隐藏配置.txt");
        // 切片 5 之前的出处没有这两项，照样可读。
        let mut old = serde_json::to_value(&entry).expect("序列化");
        old.as_object_mut()
            .expect("对象")
            .remove("parent_document_id");
        old.as_object_mut().expect("对象").remove("relation");
        let back: ProvenanceEntry = serde_json::from_value(old).expect("旧输出可读");
        assert!(back.parent_document_id.is_none() && back.relation.is_none());
        // 两种新出处的常量。
        assert_eq!(codes::method::MEMBER, "member");
        assert_eq!(codes::method::STREAM, "stream");
        assert_eq!(codes::method::FROM_CONTAINER, ["member", "stream"]);
        assert_eq!(codes::kind::EXPAND, "expand");
        assert_eq!(codes::relation::ALL.len(), 5);
        for (variant, text) in [
            (BatchKindFilter::Import, "import"),
            (BatchKindFilter::Note, "note"),
            (BatchKindFilter::Expand, "expand"),
            (BatchKindFilter::All, "all"),
        ] {
            assert_eq!(serde_json::to_value(variant).expect("序列化"), json!(text));
        }

        // 所在位置：外层.zip › a/内层.rar › b/c.txt，另有 2 处。
        let location = DocumentLocation {
            containers: vec![
                LocationStep {
                    document_id: format!("doc_{}", "01".repeat(16)),
                    name: "外层.zip".into(),
                    method: codes::method::FILE.into(),
                    relation: None,
                },
                LocationStep {
                    document_id: format!("doc_{}", "02".repeat(16)),
                    name: "a/内层.rar".into(),
                    method: codes::method::MEMBER.into(),
                    relation: Some(codes::relation::ARCHIVE_MEMBER.into()),
                },
            ],
            member_name: "b/c.txt".into(),
            other_occurrences: 2,
        };
        let value = serde_json::to_value(&location).expect("序列化");
        assert_eq!(value["containers"][1]["relation"], "archive_member");
        assert!(value["containers"][0].get("relation").is_none());
        assert_eq!(
            serde_json::from_value::<DocumentLocation>(value).expect("反序列化"),
            location
        );
        let hints = DocumentHints {
            awaiting_credentials: Some(3),
            held_tasks: None,
        };
        let value = serde_json::to_value(hints).expect("序列化");
        assert_eq!(value, json!({ "awaiting_credentials": 3 }));
        assert_eq!(
            serde_json::from_value::<DocumentHints>(value).expect("反序列化"),
            hints
        );
        assert!(
            serde_json::from_value::<DocumentHints>(
                json!({ "awaiting_credentials": 1, "password": "x" })
            )
            .is_err()
        );

        // --no-streams 与 doc list --parent 都是可选的。
        let params: ImportParams =
            serde_json::from_value(json!({ "paths": ["a"], "no_streams": true })).expect("解析");
        assert!(params.no_streams);
        let list: DocListParams =
            serde_json::from_value(json!({ "parent": "doc_0192f3c1" })).expect("解析");
        assert_eq!(list.parent.as_deref(), Some("doc_0192f3c1"));
        assert!(DocListParams::default().parent.is_none());
        assert!(
            serde_json::from_value::<DocListParams>(json!({ "parents": "x" })).is_err(),
            "拒绝未知字段"
        );
    }

    // 检查的是契约自己的标注一致性（说明里的 untrusted 与 Schema 的 x-untrusted 一一对应），不是 LLM-004 的验收内容
    // （构造的幻觉输出被全部拦截属于 M2），所以不写需求编号：免得追溯矩阵把 LLM-004 算作已覆盖。
    #[test]
    fn untrusted_marks_in_descriptions_match_the_schema_flags() {
        fn walk(schema: &Value, owner: &str, problems: &mut Vec<String>, marked: &mut usize) {
            let Some(properties) = schema["properties"].as_object() else {
                return;
            };
            for (name, property) in properties {
                let described = property["description"]
                    .as_str()
                    .is_some_and(|text| text.contains("untrusted"));
                let flagged = property["x-untrusted"] == json!(true);
                if described != flagged {
                    problems.push(format!(
                        "{owner}.{name}：说明含 untrusted = {described}，x-untrusted = {flagged}"
                    ));
                }
                if flagged {
                    *marked += 1;
                }
            }
        }
        let mut problems = Vec::new();
        let mut marked = 0;
        let mut seen_fields = Vec::new();
        for (owner, schema) in [
            ("BatchInfo", schema_of::<BatchInfo>()),
            ("ImportItem", schema_of::<ImportItem>()),
            ("DuplicateInfo", schema_of::<DuplicateInfo>()),
            ("DocumentSummary", schema_of::<DocumentSummary>()),
            ("ProvenanceEntry", schema_of::<ProvenanceEntry>()),
            ("LocationStep", schema_of::<LocationStep>()),
        ] {
            walk(&schema, owner, &mut problems, &mut marked);
            for (name, property) in schema["properties"].as_object().expect("属性") {
                if property["x-untrusted"] == json!(true) {
                    seen_fields.push(format!("{owner}.{name}"));
                }
            }
        }
        assert!(problems.is_empty(), "{problems:#?}");
        // 携带名称、路径、来源、URL 的字段一个不能漏标。
        for expected in [
            "BatchInfo.source",
            "BatchInfo.roots",
            "ImportItem.path",
            "ImportItem.path_raw_b64",
            "DuplicateInfo.first_file_name",
            "DuplicateInfo.first_source",
            "DocumentSummary.first_file_name",
            "DocumentSummary.first_source",
            "ProvenanceEntry.path",
            "ProvenanceEntry.path_raw_b64",
            "ProvenanceEntry.rel_path",
            "ProvenanceEntry.file_name",
            "ProvenanceEntry.source",
            "ProvenanceEntry.origin_url",
            "ProvenanceEntry.referrer_url",
            "ProvenanceEntry.zone_raw_b64",
            "LocationStep.name",
        ] {
            assert!(
                seen_fields.iter().any(|field| field == expected),
                "{expected} 没有标 untrusted：{seen_fields:?}"
            );
        }
        assert!(marked >= 16);
    }

    // REQ: SEC-006
    #[test]
    fn sec_006_output_types_have_no_secret_or_object_name_fields() {
        let forbidden = [
            "secret",
            "password",
            "passphrase",
            "token",
            "api_key",
            "master_key",
            "private_key",
            "dek",
            "object_id",
            "object_name",
        ];
        for (name, schema) in [
            ("ImportReport", schema_of::<ImportReport>()),
            ("BatchList", schema_of::<BatchList>()),
            ("DocumentList", schema_of::<DocumentList>()),
            ("DocumentDetail", schema_of::<DocumentDetail>()),
            ("DocumentProvenance", schema_of::<DocumentProvenance>()),
        ] {
            let text = schema.to_string();
            let mut names = Vec::new();
            collect_property_names(&schema, &mut names);
            // `awaiting_password` 是等口令的份数，不是口令。
            for field in names.iter().filter(|field| *field != "awaiting_password") {
                let lower = field.to_ascii_lowercase();
                assert!(
                    !forbidden.iter().any(|word| lower.contains(word)),
                    "{name} 的字段 {field} 像是密钥或对象名"
                );
            }
            assert!(!names.is_empty(), "{name}：{text}");
        }
    }

    fn collect_property_names(node: &Value, out: &mut Vec<String>) {
        match node {
            Value::Object(map) => {
                if let Some(properties) = map.get("properties").and_then(Value::as_object) {
                    out.extend(properties.keys().cloned());
                }
                for value in map.values() {
                    collect_property_names(value, out);
                }
            }
            Value::Array(items) => items
                .iter()
                .for_each(|item| collect_property_names(item, out)),
            _ => {}
        }
    }
}
